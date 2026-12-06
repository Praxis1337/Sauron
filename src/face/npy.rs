//! Reading and writing the NumPy `.npy` face profiles that the Python version saved,
//! so existing enrollments keep working.
use std::{fs, path::Path};

const MAGIC: &[u8] = b"\x93NUMPY";

/// Read a 1-D float vector saved with `np.save` (`<f4` or `<f8`, C order).
pub fn read_vector(bytes: &[u8]) -> Result<Vec<f32>, String> {
    let bad = || "Invalid face profile. Run forget and enroll again.".to_string();
    if bytes.len() < 10 || &bytes[..6] != MAGIC {
        return Err(bad());
    }
    let (header_len, start) = match bytes[6] {
        1 => (u16::from_le_bytes([bytes[8], bytes[9]]) as usize, 10),
        2 | 3 if bytes.len() >= 12 => (
            u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize,
            12,
        ),
        _ => return Err(bad()),
    };
    let header_end = usize::checked_add(start, header_len).ok_or_else(bad)?;
    let header =
        std::str::from_utf8(bytes.get(start..header_end).ok_or_else(bad)?).map_err(|_| bad())?;
    let field = |key: &str| -> Option<&str> {
        let rest = &header[header.find(&format!("'{key}':"))? + key.len() + 3..];
        Some(rest.trim_start())
    };
    let descr = field("descr").ok_or_else(bad)?;
    let width = if descr.starts_with("'<f4'") {
        4
    } else if descr.starts_with("'<f8'") {
        8
    } else {
        return Err(bad());
    };
    if !field("fortran_order").ok_or_else(bad)?.starts_with("False") {
        return Err(bad());
    }
    let shape = field("shape").ok_or_else(bad)?;
    let dims: Vec<usize> = shape
        .strip_prefix('(')
        .and_then(|s| s.split(')').next())
        .ok_or_else(bad)?
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().map_err(|_| bad()))
        .collect::<Result<_, _>>()?;
    let [n] = dims[..] else { return Err(bad()) };
    let data = &bytes[header_end..];
    if n.checked_mul(width) != Some(data.len()) {
        return Err(bad());
    }
    Ok(data
        .chunks_exact(width)
        .map(|c| {
            if width == 4 {
                f32::from_le_bytes([c[0], c[1], c[2], c[3]])
            } else {
                f64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]) as f32
            }
        })
        .collect())
}

/// Write a float32 vector in the same layout `np.save` uses (format 1.0).
pub fn encode_vector(values: &[f32]) -> Vec<u8> {
    let mut header = format!(
        "{{'descr': '<f4', 'fortran_order': False, 'shape': ({},), }}",
        values.len()
    );
    // Pad with spaces so the data starts on a 64-byte boundary, ending in '\n'.
    while (10 + header.len() + 1) % 64 != 0 {
        header.push(' ');
    }
    header.push('\n');
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&[1, 0]);
    out.extend_from_slice(&(header.len() as u16).to_le_bytes());
    out.extend_from_slice(header.as_bytes());
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

pub fn read_profile(path: &Path) -> Result<Vec<f32>, String> {
    let bytes = fs::read(path).map_err(|_| "Run enroll once before verifying.".to_string())?;
    read_vector(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/face");
        fs::read(dir.join(name)).unwrap()
    }

    #[test]
    fn reads_numpy_float32_and_float64_vectors() {
        // Written by `np.save` from NumPy 2.0: np.arange(4) / 8 as float32 and float64.
        let expected = vec![0., 0.125, 0.25, 0.375];
        assert_eq!(read_vector(&fixture("vector-f4.npy")).unwrap(), expected);
        assert_eq!(read_vector(&fixture("vector-f8.npy")).unwrap(), expected);
    }

    #[test]
    fn writes_what_numpy_writes() {
        assert_eq!(
            encode_vector(&[0., 0.125, 0.25, 0.375]),
            fixture("vector-f4.npy")
        );
        let v: Vec<f32> = (0..128).map(|i| i as f32 / 128.).collect();
        assert_eq!(read_vector(&encode_vector(&v)).unwrap(), v);
    }

    #[test]
    fn rejects_other_layouts() {
        let good = encode_vector(&[1., 2.]);
        // Replace bytes in the text header only; the float data is not text.
        let swap = |from: &str, to: &str| {
            assert_eq!(from.len(), to.len());
            let mut bytes = good.clone();
            let at = bytes
                .windows(from.len())
                .position(|w| w == from.as_bytes())
                .unwrap();
            bytes[at..at + to.len()].copy_from_slice(to.as_bytes());
            bytes
        };
        assert!(read_vector(&swap("<f4", "<i4")).is_err());
        assert!(read_vector(&swap("False", "True ")).is_err());
        assert!(
            read_vector(&good[..good.len() - 1]).is_err(),
            "truncated data"
        );
        assert!(read_vector(b"not numpy").is_err());
    }
}
