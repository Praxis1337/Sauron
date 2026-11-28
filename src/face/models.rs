//! The YuNet and SFace models, downloaded once and accepted only if they match
//! the SHA-256 built into Sauron. The hashes are part of the signed release,
//! so a changed or tampered download is refused just like a tampered update.
//!
//! Sources, in order: Sauron's own mirror on R2, then OpenCV's model zoo at a
//! pinned commit. Both are listed in `assets/face-models.tsv`, which the
//! publish workflow also reads to keep the mirror filled.
use super::session::Models;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
};

const LIST: &str = include_str!("../../assets/face-models.tsv");
pub const DETECTOR: &str = "face_detection_yunet_2023mar.onnx";
pub const RECOGNIZER: &str = "face_recognition_sface_2021dec.onnx";

/// One pinned download: Sauron accepts only these exact bytes.
#[derive(Debug, PartialEq, Eq)]
pub struct Spec {
    pub file: &'static str,
    sha256: &'static str,
    pub size: u64,
    origin: &'static str,
    /// Folder on Sauron's mirror (`models` or `tools`).
    folder: &'static str,
}

impl Spec {
    /// Where to look, most preferred first.
    fn sources(&self) -> [String; 2] {
        [
            format!(
                "{}/{}/{}/{}",
                crate::updates::HOST,
                self.folder,
                self.sha256,
                self.file
            ),
            self.origin.to_string(),
        ]
    }
}

fn parse(list: &'static str) -> Vec<Spec> {
    parse_list(list, "models")
}

/// Read a tab-separated download list (file, SHA-256, size, origin) whose
/// files are mirrored under `folder`.
pub(crate) fn parse_list(list: &'static str, folder: &'static str) -> Vec<Spec> {
    list.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let mut f = l.split('\t');
            let spec = Spec {
                file: f.next()?,
                sha256: f.next()?,
                size: f.next()?.parse().ok()?,
                origin: f.next()?,
                folder,
            };
            f.next().is_none().then_some(spec)
        })
        .collect()
}

fn spec(file: &str) -> Result<Spec, String> {
    parse(LIST)
        .into_iter()
        .find(|s| s.file == file)
        .ok_or_else(|| format!("No checksum is known for {file}."))
}

/// Megabytes still to download (0 when both models are in place).
pub fn missing_mb(dir: &Path) -> u64 {
    parse(LIST)
        .iter()
        .filter(|s| fs::metadata(dir.join(s.file)).map_or(true, |m| m.len() != s.size))
        .map(|s| s.size.div_ceil(1 << 20))
        .sum()
}

/// Bytes of the models in place so far, and in all. A model being
/// downloaded counts with what has arrived, so this can drive a progress bar
/// while another thread downloads.
pub fn progress(dir: &Path) -> (u64, u64) {
    let specs = parse(LIST);
    let total = specs.iter().map(|s| s.size).sum();
    let done = specs
        .iter()
        .map(|s| match fs::metadata(dir.join(s.file)) {
            Ok(m) if m.len() == s.size => s.size,
            _ => partial(dir, s.file).min(s.size),
        })
        .sum::<u64>();
    (done.min(total), total)
}

/// Size of the largest download in progress for `file`.
fn partial(dir: &Path, file: &str) -> u64 {
    let prefix = format!(".download-{file}-");
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .max()
        .unwrap_or(0)
}

fn verified(spec: &Spec, bytes: &[u8]) -> bool {
    bytes.len() as u64 == spec.size && format!("{:x}", Sha256::digest(bytes)) == spec.sha256
}

/// Download `url` into a new private file at `out` with curl (HTTPS only).
pub(crate) fn curl(url: &str, out: &Path, limit: u64) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(out)
        .map_err(|e| e.to_string())?;
    crate::tools::download_capped(
        crate::tools::command("curl")
            .args([
                "--disable",
                "--fail",
                "--silent",
                "--show-error",
                "--location",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--connect-timeout",
                "15",
                "--max-time",
                "600",
                "--max-filesize",
            ])
            .arg(limit.to_string())
            .arg(url),
        &mut file,
        limit,
    )
}

/// Read a pinned file from `dir`, or fetch it from the first source that
/// serves exactly the right bytes.
pub(crate) fn obtain_with(
    dir: &Path,
    spec: &Spec,
    fetch: impl Fn(&str, &Path, u64) -> Result<(), String>,
) -> Result<Vec<u8>, String> {
    let path = dir.join(spec.file);
    if let Ok(bytes) = fs::read(&path) {
        if verified(spec, &bytes) {
            return Ok(bytes);
        }
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    let temporary = dir.join(format!(".download-{}-{}", spec.file, std::process::id()));
    let mut problem = String::new();
    for url in spec.sources() {
        let _ = fs::remove_file(&temporary);
        let fetched = fetch(&url, &temporary, spec.size)
            .and_then(|_| fs::read(&temporary).map_err(|e| e.to_string()));
        match fetched {
            Ok(bytes) if verified(spec, &bytes) => {
                let synced = fs::File::open(&temporary).and_then(|f| f.sync_all());
                let placed = synced.and_then(|_| fs::rename(&temporary, &path));
                if let Err(e) = placed {
                    let _ = fs::remove_file(&temporary);
                    return Err(e.to_string());
                }
                return Ok(bytes);
            }
            Ok(_) => {
                problem = format!(
                    "The downloaded {} did not match its checksum and was discarded.",
                    spec.file
                )
            }
            Err(e) if problem.is_empty() => {
                problem = format!("Could not download {}: {e}", spec.file)
            }
            Err(_) => (),
        }
    }
    let _ = fs::remove_file(&temporary);
    Err(problem)
}

/// Both models, verified, from `dir` (usually `<face folder>/models`).
pub fn load(dir: &Path) -> Result<Models, String> {
    Ok(Models {
        detector: obtain_with(dir, &spec(DETECTOR)?, curl)?,
        recognizer: obtain_with(dir, &spec(RECOGNIZER)?, curl)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const HELLO_SHA: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    fn hello() -> Spec {
        Spec {
            file: "m.onnx",
            sha256: HELLO_SHA,
            size: 5,
            origin: "https://example.invalid/origin/m.onnx",
            folder: "models",
        }
    }

    fn temp(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("bc-models-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_shared_list_names_both_models_with_mirror_first() {
        let specs = parse(LIST);
        assert_eq!(specs.len(), 2);
        let d = spec(DETECTOR).unwrap();
        assert_eq!((d.size, d.sha256.len()), (232_589, 64));
        let r = spec(RECOGNIZER).unwrap();
        assert_eq!(r.size, 38_696_353);
        let [mirror, origin] = r.sources();
        assert_eq!(
            mirror,
            format!(
                "{}/models/{}/{}",
                crate::updates::HOST,
                r.sha256,
                RECOGNIZER
            )
        );
        assert!(origin
            .starts_with("https://media.githubusercontent.com/media/opencv/opencv_zoo/48b10fa5"));
    }

    #[test]
    fn progress_counts_finished_models_and_downloads_in_progress() {
        let dir = temp("progress");
        let (done, total) = progress(&dir);
        assert_eq!(done, 0);
        assert_eq!(total, 232_589 + 38_696_353);
        fs::create_dir_all(&dir).unwrap();
        // The small model is in place; the large one is a third downloaded.
        fs::File::create(dir.join(DETECTOR))
            .unwrap()
            .set_len(232_589)
            .unwrap();
        fs::File::create(dir.join(format!(".download-{RECOGNIZER}-77")))
            .unwrap()
            .set_len(12_000_000)
            .unwrap();
        assert_eq!(progress(&dir), (232_589 + 12_000_000, total));
        // A model of the wrong size doesn't count as finished.
        fs::File::create(dir.join(RECOGNIZER))
            .unwrap()
            .set_len(5)
            .unwrap();
        assert_eq!(progress(&dir).0, 232_589 + 12_000_000);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_model_must_match_both_size_and_hash() {
        assert!(verified(&hello(), b"hello"));
        assert!(!verified(&hello(), b"hellO"));
        assert!(!verified(&hello(), b"hello!"));
    }

    #[test]
    fn a_correct_local_copy_is_used_without_downloading() {
        let dir = temp("local");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("m.onnx"), b"hello").unwrap();
        let never = |_: &str, _: &Path, _: u64| -> Result<(), String> { panic!("downloaded") };
        assert_eq!(obtain_with(&dir, &hello(), never).unwrap(), b"hello");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn falls_back_when_the_mirror_is_missing_or_wrong() {
        for mirror_serves in [None, Some(&b"tampered"[..])] {
            let dir = temp("fallback");
            let tried = RefCell::new(Vec::new());
            let fetch = |url: &str, out: &Path, _: u64| {
                tried.borrow_mut().push(url.to_string());
                if url.contains("/models/") {
                    match mirror_serves {
                        None => Err("404".to_string()),
                        Some(bytes) => fs::write(out, bytes).map_err(|e| e.to_string()),
                    }
                } else {
                    fs::write(out, b"hello").map_err(|e| e.to_string())
                }
            };
            assert_eq!(obtain_with(&dir, &hello(), fetch).unwrap(), b"hello");
            assert_eq!(tried.borrow().len(), 2, "mirror first, then origin");
            assert_eq!(fs::read(dir.join("m.onnx")).unwrap(), b"hello");
            assert_eq!(
                fs::read_dir(&dir).unwrap().count(),
                1,
                "no temporary files left"
            );
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn the_mirror_is_enough_when_it_is_right() {
        let dir = temp("mirror");
        let tried = RefCell::new(0);
        let fetch = |_: &str, out: &Path, _: u64| {
            *tried.borrow_mut() += 1;
            fs::write(out, b"hello").map_err(|e| e.to_string())
        };
        obtain_with(&dir, &hello(), fetch).unwrap();
        assert_eq!(*tried.borrow(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn nothing_is_kept_when_every_source_fails() {
        let dir = temp("fail");
        let wrong =
            |_: &str, out: &Path, _: u64| fs::write(out, b"nope!").map_err(|e| e.to_string());
        let e = obtain_with(&dir, &hello(), wrong).unwrap_err();
        assert!(e.contains("checksum"), "{e}");
        let offline = |_: &str, _: &Path, _: u64| Err("Could not resolve host".to_string());
        let e = obtain_with(&dir, &hello(), offline).unwrap_err();
        assert!(e.contains("Could not resolve host"), "{e}");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reports_what_is_left_to_download() {
        let dir = temp("mb");
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(missing_mb(&dir), 1 + 37);
        fs::remove_dir_all(&dir).unwrap();
    }
}
