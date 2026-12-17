//! Find gocryptfs, and install the pinned, verified official release for this account.
use super::*;

/// Minimum gocryptfs version Sauron recommends (`-passfile /dev/stdin`,
/// `-fsname`, `-passwd`, `-kernel_cache` and modern crypto defaults).
/// Older copies are replaced by the pinned release for anyone who uses the
/// vault, and still work meanwhile, without the options they lack.
pub const MIN_VERSION: (u32, u32, u32) = (2, 0, 0);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct GocryptfsVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl GocryptfsVersion {
    pub fn is_supported(self) -> bool {
        (self.major, self.minor, self.patch) >= MIN_VERSION
    }
}

impl std::fmt::Display for GocryptfsVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GocryptfsStatus {
    /// Installed and meets `MIN_VERSION` (with the pinned release offered if newer).
    Ready {
        path: PathBuf,
        version: Option<GocryptfsVersion>,
        update_available: Option<GocryptfsVersion>,
    },
    /// Installed, but older than `MIN_VERSION`.
    Outdated {
        path: PathBuf,
        version: GocryptfsVersion,
        update_available: Option<GocryptfsVersion>,
    },
    /// Installed, but `gocryptfs -version` couldn't be run or understood,
    /// so whether it is current is unknown.
    Unreadable {
        path: PathBuf,
        error: String,
        update_available: Option<GocryptfsVersion>,
    },
    /// A local copy exists but was refused: its owner, permissions or folder
    /// are unsafe (it receives your folder password), possibly tampered with.
    Refused { reason: String, can_install: bool },
    /// Not installed.
    Missing { reason: String, can_install: bool },
}

fn bin_dir(p: &AppPaths) -> PathBuf {
    p.data_dir.join("bin")
}

// This executable receives vault passphrases, so nobody else may be able to
// swap it or a folder on the way to it. Every folder from HOME down to it must
// be a real folder owned by this account. One that other people could write to
// is still safe once a folder above it keeps them out (no way in for group and
// others, like a `drwx------` home); otherwise the install tightens it (it is
// this account's own folder) and the check refuses it.
fn check_tree(p: &AppPaths, create: bool) -> Result<()> {
    let uid = unsafe { libc::geteuid() };
    let unsafe_dir =
        |path: &Path, why: &str| format!("Unsafe vault helper directory: {} {why}", path.display());
    let mut dir = p.home_dir.clone();
    let home = fs::metadata(&dir).map_err(err)?;
    let mut sealed = home.uid() == uid && home.mode() & 0o011 == 0;
    for component in bin_dir(p)
        .strip_prefix(&p.home_dir)
        .map_err(err)?
        .components()
    {
        dir.push(component);
        if create {
            match fs::DirBuilder::new().mode(0o700).create(&dir) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(err(e)),
            }
        }
        let m = fs::symlink_metadata(&dir).map_err(err)?;
        if !m.is_dir() {
            return Err(unsafe_dir(
                &dir,
                "is a link, not a folder. Replace it with a real folder.",
            ));
        }
        if m.uid() != uid {
            return Err(unsafe_dir(&dir, "belongs to another account."));
        }
        let mut mode = m.mode() & 0o7777;
        if mode & 0o022 != 0 && !sealed {
            if !create {
                return Err(unsafe_dir(
                    &dir,
                    &format!("can be changed by other people. Run `chmod go-w {}`, or install gocryptfs again from Settings.", dir.display()),
                ));
            }
            mode &= !0o022;
            fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).map_err(err)?;
        }
        sealed |= mode & 0o011 == 0;
    }
    Ok(())
}

pub fn executable(p: &AppPaths) -> Result<PathBuf> {
    let local = bin_dir(p).join("gocryptfs");
    match fs::symlink_metadata(&local) {
        Ok(m) => {
            check_tree(p, false)?;
            if !m.is_file()
                || m.uid() != unsafe { libc::geteuid() }
                || m.mode() & 0o022 != 0
                || m.mode() & 0o100 == 0
            {
                return Err(format!("Unsafe vault executable: {}", local.display()));
            }
            Ok(local)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let system = crate::tools::path("gocryptfs");
            if system.is_file() {
                Ok(system)
            } else {
                Err("Install gocryptfs from Settings, or with your distribution's package manager, to use encrypted directories.".into())
            }
        }
        Err(e) => Err(err(e)),
    }
}

/// The gocryptfs release Sauron installs: the official static build, whose
/// tarball's GPG signature was checked before it was pinned in
/// `assets/gocryptfs.tsv`. The executable inside is pinned too.
pub const PINNED: GocryptfsVersion = GocryptfsVersion {
    major: 2,
    minor: 7,
    patch: 0,
};
const LIST: &str = include_str!("../../assets/gocryptfs.tsv");
const BINARY_SHA256: &str = "4c0fd01fe8f79bfb5e719a280efbd71493a46d01dabfeefb6b79a8022bba3d92";
const BINARY_SIZE: u64 = 8_683_062;

/// Only the x86-64 build is pinned.
fn can_install() -> bool {
    cfg!(target_arch = "x86_64")
}

pub fn install_gocryptfs(p: &AppPaths) -> Result<String> {
    if !can_install() {
        return Err("Automatic installation is only available on x86-64. Install gocryptfs with your distribution's package manager instead.".into());
    }
    let spec = crate::face::models::parse_list(LIST, "tools")
        .into_iter()
        .next()
        .ok_or("Sauron has no gocryptfs release pinned")?;
    check_tree(p, true)?;
    let bin = bin_dir(p);
    let work = Temp::new(&bin)?;
    // Downloaded from Sauron's mirror or the official release, and accepted
    // only if it is byte for byte the pinned tarball.
    crate::face::models::obtain_with(&work.0, &spec, crate::face::models::curl)?;
    let staged = work.0.join("gocryptfs");
    let out = private_file(&staged)?;
    let tar = crate::tools::command("tar")
        .arg("-xzOf")
        .arg(work.0.join(spec.file))
        .args(["--", "gocryptfs"])
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Unpack gocryptfs: {e}"))?;
    if !tar.status.success() {
        return Err(format!(
            "Unpack gocryptfs ({}): {}",
            tar.status,
            String::from_utf8_lossy(&tar.stderr).trim()
        ));
    }
    let bytes = fs::read(&staged).map_err(err)?;
    if bytes.len() as u64 != BINARY_SIZE || format!("{:x}", Sha256::digest(&bytes)) != BINARY_SHA256
    {
        return Err(
            "The unpacked gocryptfs is not the pinned executable. Nothing was installed.".into(),
        );
    }
    drop(bytes);
    fs::set_permissions(&staged, fs::Permissions::from_mode(0o700)).map_err(err)?;
    let version = probe_version(&staged).map_err(|e| {
        format!("The downloaded gocryptfs didn't start: {e}. Nothing was installed.")
    })?;
    if version != PINNED {
        return Err(format!(
            "The downloaded gocryptfs reports {version}, not {PINNED}. Nothing was installed."
        ));
    }
    fs::File::open(&staged)
        .and_then(|f| f.sync_all())
        .map_err(err)?;
    // A rename replaces an older copy atomically. Folders it has mounted keep
    // running on the old executable until they are locked.
    let dest = bin.join("gocryptfs");
    fs::rename(&staged, &dest).map_err(err)?;
    Ok(format!(
        "Installed gocryptfs {version} at {}",
        dest.display()
    ))
}

fn parse_semver(raw: &str) -> Option<GocryptfsVersion> {
    let token = raw.trim().trim_start_matches('v');
    let mut parts = token.split('.');
    let digits = |s: &str| -> Option<u32> {
        let len = s.bytes().take_while(|b| b.is_ascii_digit()).count();
        if len == 0 {
            return None;
        }
        s[..len].parse().ok()
    };
    let major = digits(parts.next()?)?;
    let minor = digits(parts.next()?)?;
    let patch = parts.next().and_then(digits).unwrap_or(0);
    Some(GocryptfsVersion {
        major,
        minor,
        patch,
    })
}

/// Parse `gocryptfs -version` output, e.g.
/// `gocryptfs 1.8.0; go-fuse 2.0.3; ...` or `gocryptfs v2.4.0; ...`.
pub fn parse_gocryptfs_version(output: &str) -> Option<GocryptfsVersion> {
    let first = output.lines().next()?.trim();
    let rest = first.strip_prefix("gocryptfs ")?;
    let token = rest
        .split(|c: char| c == ';' || c.is_ascii_whitespace())
        .next()?;
    parse_semver(token)
}

/// Run `gocryptfs -version`. A program another process is still writing
/// can't be run for a moment ("Text file busy"), so that is retried briefly.
fn probe_version(program: &Path) -> Result<GocryptfsVersion> {
    let mut tries = 0;
    let out = loop {
        match crate::tools::hardened(program)
            .arg("-version")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        {
            Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) && tries < 50 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => return Err(format!("couldn't run it: {e}")),
            Ok(out) => break out,
        }
    };
    if !out.status.success() {
        return Err(format!("it exited with {}", out.status));
    }
    parse_gocryptfs_version(&String::from_utf8_lossy(&out.stdout))
        .ok_or_else(|| "its version output wasn't recognised".to_string())
}

/// Whether `program` takes `-kernel_cache`, which gocryptfs 2.0 added: 1.8
/// (Ubuntu 22.04's) stops with a usage error on it. An unknown version is
/// treated as an old one, so unlocking never depends on the option.
pub(in crate::vault) fn supports_kernel_cache(program: &Path) -> bool {
    version_of(program).is_some_and(|v| v.major >= 2)
}

/// The version of `program`, asked once per executable: a new copy (another
/// file, or the same one rewritten) is asked again.
fn version_of(program: &Path) -> Option<GocryptfsVersion> {
    type Key = (u64, u64, i64, i64);
    static SEEN: std::sync::Mutex<Option<(Key, GocryptfsVersion)>> = std::sync::Mutex::new(None);
    let m = fs::metadata(program).ok()?;
    let key = (m.dev(), m.ino(), m.mtime(), m.mtime_nsec());
    if let Some((seen, version)) = *SEEN.lock().ok()? {
        if seen == key {
            return Some(version);
        }
    }
    let version = probe_version(program).ok()?;
    if let Ok(mut seen) = SEEN.lock() {
        *seen = Some((key, version));
    }
    Some(version)
}

/// The pinned release, when it is newer than `installed` and can be installed.
fn offered(installed: Option<GocryptfsVersion>) -> Option<GocryptfsVersion> {
    (can_install() && installed.is_none_or(|v| v < PINNED)).then_some(PINNED)
}

/// Check whether `gocryptfs` is installed, what version it is, and whether it
/// is outdated or older than the release Sauron can install.
pub fn check_gocryptfs(p: &AppPaths) -> GocryptfsStatus {
    let path = match executable(p) {
        Ok(path) => path,
        // A local copy that is there but unsafe is a warning, not "missing".
        Err(reason) if reason.starts_with("Unsafe vault") => {
            return GocryptfsStatus::Refused {
                reason,
                can_install: can_install(),
            };
        }
        Err(reason) => {
            return GocryptfsStatus::Missing {
                reason,
                can_install: can_install(),
            };
        }
    };
    let version = probe_version(&path);
    match version {
        Ok(v) if !v.is_supported() => GocryptfsStatus::Outdated {
            path,
            version: v,
            update_available: offered(Some(v)),
        },
        Ok(v) => GocryptfsStatus::Ready {
            path,
            version: Some(v),
            update_available: offered(Some(v)),
        },
        // Unknown version: still offer the pinned release.
        Err(error) => GocryptfsStatus::Unreadable {
            path,
            error,
            update_available: offered(None),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gocryptfs_version_outputs() {
        assert_eq!(
            parse_gocryptfs_version(
                "gocryptfs 1.8.0; go-fuse 2.0.3; 2024-11-18 go1.18.1 linux/amd64\n"
            ),
            Some(GocryptfsVersion {
                major: 1,
                minor: 8,
                patch: 0,
            })
        );
        assert_eq!(
            parse_gocryptfs_version("gocryptfs v2.4.0; go-fuse v2.4.2; 2023-07-07\n"),
            Some(GocryptfsVersion {
                major: 2,
                minor: 4,
                patch: 0,
            })
        );
        assert_eq!(
            parse_gocryptfs_version("gocryptfs v2.5.4-1-gabcdef; go-fuse v2.5.1\n"),
            Some(GocryptfsVersion {
                major: 2,
                minor: 5,
                patch: 4,
            })
        );
        assert_eq!(
            parse_gocryptfs_version(
                "gocryptfs v2.7.0 without_openssl; go-fuse v2.12.1-0.20261018182834-2d50fff207d7; 2026-11-11 go1.27.3 linux/amd64\n"
            ),
            Some(PINNED)
        );
        assert_eq!(parse_gocryptfs_version(""), None);
        assert_eq!(parse_gocryptfs_version("something else 1.8.0"), None);
    }

    #[test]
    fn pins_one_release_and_offers_it_to_older_copies() {
        let specs = crate::face::models::parse_list(LIST, "tools");
        assert_eq!(specs.len(), 1);
        assert!(specs[0]
            .file
            .contains(&format!("v{PINNED}_linux-static_amd64")));
        assert_eq!(specs[0].size, 8_429_840);
        let v = |major, minor, patch| GocryptfsVersion {
            major,
            minor,
            patch,
        };
        if can_install() {
            assert_eq!(offered(Some(v(1, 8, 0))), Some(PINNED));
            assert_eq!(offered(Some(v(2, 6, 9))), Some(PINNED));
            assert_eq!(offered(None), Some(PINNED));
        }
        assert_eq!(offered(Some(PINNED)), None);
        assert_eq!(offered(Some(v(2, 8, 0))), None);
    }

    #[test]
    fn checks_minimum_supported_version() {
        let old = GocryptfsVersion {
            major: 1,
            minor: 7,
            patch: 9,
        };
        let ubuntu_22_04 = GocryptfsVersion {
            major: 1,
            minor: 8,
            patch: 0,
        };
        let min = GocryptfsVersion {
            major: 2,
            minor: 0,
            patch: 0,
        };
        let newer = GocryptfsVersion {
            major: 2,
            minor: 4,
            patch: 0,
        };
        assert!(!old.is_supported());
        assert!(!ubuntu_22_04.is_supported());
        assert!(min.is_supported());
        assert!(newer.is_supported());
    }

    #[test]
    fn helper_folders_others_can_change_are_safe_only_behind_a_closed_home() {
        let home = std::env::temp_dir().join(format!(
            "bc-gocryptfs-tree-{}-{}",
            std::process::id(),
            unique()
        ));
        let local = home.join(".local");
        fs::create_dir_all(&local).unwrap();
        let p = AppPaths::from_home(home.clone());
        let mode = |d: &Path| fs::metadata(d).unwrap().mode() & 0o777;
        let set = |d: &Path, m| fs::set_permissions(d, fs::Permissions::from_mode(m)).unwrap();
        // A wide-open ~/.local under a closed home: nobody else can get in.
        set(&home, 0o700);
        set(&local, 0o777);
        check_tree(&p, true).unwrap();
        check_tree(&p, false).unwrap();
        assert_eq!(mode(&local), 0o777, "left as the user set it");
        // Under a home others can enter, checking refuses it, installing fixes it.
        set(&home, 0o711);
        let refused = check_tree(&p, false).unwrap_err();
        assert!(refused.starts_with("Unsafe vault helper directory"));
        assert!(refused.contains("chmod go-w"), "{refused}");
        check_tree(&p, true).unwrap();
        assert_eq!(mode(&local), 0o755);
        check_tree(&p, false).unwrap();
        // A link is never accepted, even to a folder of ours.
        let real = home.join("real-local");
        fs::rename(&local, &real).unwrap();
        std::os::unix::fs::symlink(&real, &local).unwrap();
        let link = check_tree(&p, true).unwrap_err();
        assert!(link.contains("is a link"), "{link}");
        set(&home, 0o700);
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn check_gocryptfs_flags_old_versions_and_accepts_current_ones() {
        let home = std::env::temp_dir().join(format!(
            "bc-gocryptfs-check-{}-{}",
            std::process::id(),
            unique()
        ));
        fs::create_dir_all(&home).unwrap();
        let p = AppPaths::from_home(home.clone());
        let bin = bin_dir(&p);
        check_tree(&p, true).unwrap();
        let exe = bin.join("gocryptfs");
        fs::write(
            &exe,
            "#!/bin/sh\necho 'gocryptfs v1.7.1; go-fuse v1.0.0; 2019-09-09'\n",
        )
        .unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
        match check_gocryptfs(&p) {
            GocryptfsStatus::Outdated {
                version,
                update_available,
                ..
            } => {
                assert_eq!(version.to_string(), "1.7.1");
                assert_eq!(update_available, offered(Some(version)));
            }
            other => panic!("expected Outdated, got {other:?}"),
        }
        fs::write(
            &exe,
            "#!/bin/sh\necho 'gocryptfs v99.0.0; go-fuse v2.5.0; 2026-01-01'\n",
        )
        .unwrap();
        match check_gocryptfs(&p) {
            GocryptfsStatus::Ready {
                version,
                update_available,
                ..
            } => {
                assert_eq!(version.map(|v| v.to_string()).as_deref(), Some("99.0.0"));
                assert_eq!(update_available, None);
            }
            other => panic!("expected Ready, got {other:?}"),
        }
        // A copy that runs but says something else: version unknown, not fine.
        fs::write(&exe, "#!/bin/sh\necho 'not gocryptfs'\n").unwrap();
        assert!(matches!(
            check_gocryptfs(&p),
            GocryptfsStatus::Unreadable { ref error, .. } if error.contains("recognised")
        ));
        // A copy others could have written to is refused, not called missing.
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o722)).unwrap();
        assert!(matches!(
            check_gocryptfs(&p),
            GocryptfsStatus::Refused { ref reason, .. } if reason.contains("Unsafe")
        ));
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn kernel_cache_is_used_only_by_gocryptfs_2() {
        let home = std::env::temp_dir().join(format!(
            "bc-gocryptfs-kcache-{}-{}",
            std::process::id(),
            unique()
        ));
        fs::create_dir_all(&home).unwrap();
        // Each copy is a new file, as an install's rename makes it.
        let copy = |name: &str, version: &str| {
            let exe = home.join(name);
            fs::write(&exe, format!("#!/bin/sh\necho '{version}'\n")).unwrap();
            fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
            let dest = home.join("gocryptfs");
            fs::rename(&exe, &dest).unwrap();
            dest
        };
        let exe = copy(
            "a",
            "gocryptfs 1.8.0; go-fuse 2.0.3; 2024-11-18 go1.18.1 linux/amd64",
        );
        assert!(!supports_kernel_cache(&exe), "1.8.0 rejects -kernel_cache");
        let exe = copy(
            "b",
            "gocryptfs v2.7.0 without_openssl; go-fuse v2.12.1; 2026-11-11",
        );
        assert!(
            supports_kernel_cache(&exe),
            "a newly installed copy is asked again"
        );
        let exe = copy("c", "not gocryptfs");
        assert!(
            !supports_kernel_cache(&exe),
            "an unknown version gets no new options"
        );
        assert!(!supports_kernel_cache(&home.join("missing")));
        fs::remove_dir_all(&home).unwrap();
    }
}
