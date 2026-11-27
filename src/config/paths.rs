use super::ConfigError;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub home_dir: PathBuf,
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub vault_dir: PathBuf,
    pub settings_file: PathBuf,
    pub audit_log: PathBuf,
    pub manifest_file: PathBuf,
    /// Face-unlock environment, models and profile.
    pub face_dir: PathBuf,
    /// This computer's own disk (`/goinfre/<user>` on 42 posts), for
    /// unencrypted backups and copies that don't fit in the home folder.
    pub local_disk: PathBuf,
}

/// Folder names used before the BeauCold rename, moved on first start.
pub(super) const LEGACY_CONFIG: &str = ".config/screenguard";
pub(super) const LEGACY_DATA: &str = ".local/share/screenguard";
pub(super) const LEGACY_FACE: &str = ".local/share/screenguard-face";

impl AppPaths {
    pub fn from_home(home: PathBuf) -> Self {
        Self::with_dirs(
            home.clone(),
            home.join(".config").join("beaucold"),
            home.join(".local").join("share").join("beaucold"),
            home.join(".local").join("share").join("beaucold-face"),
        )
    }

    fn with_dirs(home: PathBuf, config_dir: PathBuf, data_dir: PathBuf, face_dir: PathBuf) -> Self {
        let vault_dir = data_dir.join("vault");
        let user = home.file_name().map(PathBuf::from).unwrap_or_default();
        Self {
            local_disk: Path::new("/goinfre").join(user),
            home_dir: home,
            settings_file: config_dir.join("settings.ini"),
            audit_log: data_dir.join("audit.log"),
            manifest_file: vault_dir.join("manifest.ini"),
            config_dir,
            data_dir,
            vault_dir,
            face_dir,
        }
    }

    pub fn from_env() -> Result<Self, ConfigError> {
        let Some(home_os) = std::env::var_os("HOME") else {
            return Err(ConfigError::MissingHome);
        };
        if home_os.is_empty() {
            return Err(ConfigError::MissingHome);
        }
        let home = PathBuf::from(home_os);
        if !home.is_absolute() {
            return Err(ConfigError::InvalidHome(home));
        }
        Ok(Self::from_home(home))
    }

    /// Move ScreenGuard-era folders to their BeauCold names.
    ///
    /// Each folder is renamed within its own parent, so inodes, permissions and
    /// the vault's recorded identities are unchanged. While an encrypted folder
    /// is unlocked the move is postponed and this run keeps the old folders.
    /// Returns the paths to use and messages for the user.
    pub fn migrate_legacy(self) -> (Self, Vec<String>) {
        let mounts = fs::read_to_string("/proc/self/mountinfo").ok();
        self.migrate_with(mounts.as_deref())
    }

    pub(super) fn migrate_with(self, mountinfo: Option<&str>) -> (Self, Vec<String>) {
        let mut notes = Vec::new();
        // Unknown mount state counts as busy: never move storage that may be in use.
        let busy = mountinfo.is_none_or(vault_mounted);
        let home = self.home_dir.clone();
        let mut pick = |legacy: &str, new: PathBuf| -> PathBuf {
            let old = home.join(legacy);
            let old_is_dir = fs::symlink_metadata(&old)
                .map(|m| m.is_dir())
                .unwrap_or(false);
            if !old_is_dir {
                return new;
            }
            if fs::symlink_metadata(&new).is_ok() {
                notes.push(format!(
                    "Old ScreenGuard folder left in place: {}. BeauCold uses {}.",
                    old.display(),
                    new.display()
                ));
                return new;
            }
            if busy {
                notes.push(format!(
                    "Encrypted folders are unlocked, so {} keeps its old name until a later start.",
                    old.display()
                ));
                return old;
            }
            match fs::rename(&old, &new) {
                Ok(()) => {
                    notes.push(format!("Moved {} to {}.", old.display(), new.display()));
                    new
                }
                Err(e) => {
                    notes.push(format!(
                        "Could not move {} ({e}); using it for now.",
                        old.display()
                    ));
                    old
                }
            }
        };
        let config_dir = pick(LEGACY_CONFIG, self.config_dir);
        let data_dir = pick(LEGACY_DATA, self.data_dir);
        let face_dir = pick(LEGACY_FACE, self.face_dir);
        (Self::with_dirs(home, config_dir, data_dir, face_dir), notes)
    }
}

/// True when any BeauCold gocryptfs view (tagged `sg-…`) is mounted.
fn vault_mounted(mountinfo: &str) -> bool {
    mountinfo.lines().any(|line| {
        let Some((_, tail)) = line.split_once(" - ") else {
            return false;
        };
        let mut fields = tail.split_whitespace();
        fields.next() == Some("fuse.gocryptfs")
            && fields
                .next()
                .is_some_and(|source| source.starts_with("sg-"))
    })
}
