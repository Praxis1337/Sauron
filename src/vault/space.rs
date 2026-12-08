// Estimate a full copy on the destination, including block rounding, directory
// entries and a reserve for encryption headers, long names and filesystem metadata.
use super::*;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Estimate {
    pub(super) bytes: u64,
    inodes: u64,
    /// The files' own sizes, before encryption and block rounding.
    pub(super) plain: u64,
    pub(super) reclaimable: u64,
}

impl Estimate {
    fn include(&mut self, source: &Path, block: u64, dst_dev: u64, ignore_eio: bool) -> Result<()> {
        let mut pending = vec![source.to_owned()];
        let mut links = HashMap::new();
        while let Some(path) = pending.pop() {
            let m = match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(e) if ignore_eio && e.raw_os_error() == Some(libc::EIO) => continue,
                Err(e) => return Err(err(e)),
            };
            self.bytes = self.bytes.saturating_add(block);
            self.inodes = self.inodes.saturating_add(2);
            if m.is_dir() {
                let entries = match fs::read_dir(&path) {
                    Ok(rd) => rd,
                    Err(e) if ignore_eio && e.raw_os_error() == Some(libc::EIO) => continue,
                    Err(e) => return Err(err(e)),
                };
                for child in entries {
                    match child {
                        Ok(c) => pending.push(c.path()),
                        Err(e) if ignore_eio && e.raw_os_error() == Some(libc::EIO) => continue,
                        Err(e) => return Err(err(e)),
                    }
                }
            } else {
                let seen = if m.nlink() > 1 {
                    let count = links.entry((m.dev(), m.ino())).or_insert(0u64);
                    *count += 1;
                    *count
                } else {
                    1
                };
                // A link outside this folder keeps the inode allocated.
                if m.dev() == dst_dev && seen == m.nlink() {
                    self.reclaimable = self
                        .reclaimable
                        .saturating_add(m.blocks().saturating_mul(512));
                }
                if seen > 1 {
                    continue;
                }
                self.plain = self.plain.saturating_add(m.len());
                let blocks = m.len().div_ceil(4096);
                let size = m
                    .len()
                    .saturating_add(blocks.saturating_mul(32))
                    .saturating_add(18);
                self.bytes = self
                    .bytes
                    .saturating_add(size.div_ceil(block).saturating_mul(block));
            }
        }
        self.bytes = self.bytes.saturating_add(1024 * 1024);
        Ok(())
    }

    fn check(&self, path: &Path, free: u64, inodes: Option<u64>) -> Result<()> {
        if self.bytes > free {
            return Err(format!(
                "Insufficient storage at {}. Estimated need {} MiB, available {} MiB.",
                path.display(),
                self.bytes.div_ceil(1 << 20),
                free >> 20
            ));
        }
        if let Some(available) = inodes.filter(|n| self.inodes > *n) {
            return Err(format!(
                "Insufficient free file entries at {}. Estimated need {}, available {}.",
                path.display(),
                self.inodes,
                available
            ));
        }
        Ok(())
    }
}

/// Free bytes for this account at `dst`.
pub(super) fn free_bytes(dst: &Path) -> Result<u64> {
    let stat = filesystem_space(dst)?;
    Ok(stat.f_bavail.saturating_mul(stat.f_frsize))
}

fn filesystem_space(dst: &Path) -> Result<libc::statvfs> {
    let path = CString::new(dst.as_os_str().as_bytes()).map_err(err)?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return Err(err(io::Error::last_os_error()));
    }
    Ok(unsafe { stat.assume_init() })
}

/// Estimate each folder independently, since imports run one at a time.
pub(super) fn sizes(source: &Path, dst: &Path) -> Result<Estimate> {
    let stat = filesystem_space(dst)?;
    let mut estimate = Estimate::default();
    estimate.include(
        source,
        stat.f_frsize.max(1),
        fs::metadata(dst).map_err(err)?.dev(),
        false,
    )?;
    Ok(estimate)
}

/// Estimate destination space for restoring plaintext, skipping entries that
/// fail with `EIO` (e.g. a damaged encrypted file or corrupt directory IV
/// during recovery) so `rsync` can run and surface the exact damaged paths for
/// user-confirmed recovery.
pub(super) fn check_copy_ignoring_eio<'a>(
    sources: impl Iterator<Item = &'a Path>,
    dst: &Path,
) -> Result<()> {
    let stat = filesystem_space(dst)?;
    let dev = fs::metadata(dst).map_err(err)?.dev();
    let mut estimate = Estimate::default();
    for source in sources {
        estimate.include(source, stat.f_frsize.max(1), dev, true)?;
    }
    estimate.check(
        dst,
        stat.f_bavail.saturating_mul(stat.f_frsize),
        (stat.f_files > 0).then_some(stat.f_favail),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_sparse_files_only_credits_blocks_that_can_be_freed() {
        let temp = Temp::new(&std::env::temp_dir()).unwrap();
        let file = temp.0.join("sparse");
        File::create(&file).unwrap().set_len(64 << 20).unwrap();
        let m = fs::metadata(&file).unwrap();
        let estimate = sizes(&temp.0, &temp.0).unwrap();
        assert_eq!(estimate.plain, m.len());
        assert_eq!(estimate.reclaimable, m.blocks() * 512);
        let outside = Temp::new(&std::env::temp_dir()).unwrap();
        fs::write(&file, b"allocated data").unwrap();
        fs::hard_link(&file, outside.0.join("alias")).unwrap();
        assert_eq!(sizes(&temp.0, &temp.0).unwrap().reclaimable, 0);
    }

    #[test]
    fn sums_directories_and_checks_bytes_and_file_entries() {
        let temp = Temp::new(&std::env::temp_dir()).unwrap();
        fs::write(temp.0.join("note"), vec![0; 8192]).unwrap();
        std::os::unix::fs::symlink("/", temp.0.join("link")).unwrap();
        let mut estimate = Estimate::default();
        estimate.include(&temp.0, 4096, 0, false).unwrap();
        let first = estimate.bytes;
        estimate.include(&temp.0, 4096, 0, false).unwrap();
        assert_eq!(estimate.bytes, 2 * first);
        assert!(estimate.check(&temp.0, first, None).is_err());
        assert!(estimate.check(&temp.0, estimate.bytes, Some(1)).is_err());
        assert!(estimate
            .check(&temp.0, estimate.bytes, Some(estimate.inodes))
            .is_ok());
    }
}
