//! Vault (`gocryptfs`) integration and destination folder management for Cluster Share.

use crate::app::{App, Modal, Msg};
use iced::Task;
use sauron::{
    config::Config,
    share::transfer::{default_save_dir, vault_share_dir},
    vault::{self, VaultOutcome},
};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

/// Files are never saved through a link: the folder it leads to.
pub(in crate::app) fn not_a_link(dir: PathBuf) -> PathBuf {
    if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_symlink()) {
        return std::fs::canonicalize(&dir).unwrap_or(dir);
    }
    dir
}

impl App {
    /// True when Sauron's Vault (`gocryptfs`) is set up and turned on, gating
    /// the Vault encryption setting for Cluster Share.
    pub(in crate::app) fn share_vault_enabled(&self) -> bool {
        self.has_encrypted_folders() && self.helper_ready
    }

    /// Return the Vault-managed mountpoint containing `dir`, if any.
    pub(in crate::app) fn vault_mount_for(&self, dir: &Path) -> Option<PathBuf> {
        self.c
            .encrypt_dirs
            .iter()
            .find(|m| dir.starts_with(m) && vault::managed(&self.p, m))
            .cloned()
    }

    /// Folder used when Vault encryption for Share is enabled: reuses a
    /// user-chosen Vault folder if set, otherwise `~/Sauron-Share`.
    pub(in crate::app) fn share_vault_dir(&self) -> PathBuf {
        if let Some(custom) = &self.c.share_save_dir {
            if self.vault_mount_for(custom).is_some() {
                return custom.clone();
            }
        }
        vault_share_dir(&self.p.home_dir)
    }

    /// Active destination directory for received Share files.
    pub(in crate::app) fn share_effective_save_dir(&self) -> PathBuf {
        if self.c.share_encrypt_vault {
            self.share_vault_dir()
        } else {
            self.c
                .share_save_dir
                .clone()
                .unwrap_or_else(|| default_save_dir(&self.p.home_dir))
        }
    }

    /// True when the active Share save folder requires an unlocked Vault mount
    /// that is currently locked (or not yet mounted).
    pub(in crate::app) fn share_vault_locked(&self) -> bool {
        let dir = self.share_effective_save_dir();
        if self.c.share_encrypt_vault {
            // A missing helper must never redirect a protected receive to ordinary storage.
            if !self.share_vault_enabled() {
                return true;
            }
            let Some(mount) = self.vault_mount_for(&dir) else {
                return true;
            };
            !self.open_dirs.contains(&mount)
        } else if let Some(mount) = self.vault_mount_for(&dir) {
            !self.open_dirs.contains(&mount)
        } else {
            false
        }
    }

    /// True when incoming files require a Vault-managed destination.
    pub(in crate::app) fn share_uses_vault(&self) -> bool {
        let dir = self.share_effective_save_dir();
        self.c.share_encrypt_vault || self.vault_mount_for(&dir).is_some()
    }

    pub(in crate::app) fn sync_share_save_dir(&mut self) {
        self.share.save_dir = self.share_effective_save_dir();
    }

    pub(super) fn share_vault_blocked_message(&self) -> &'static str {
        if self.c.share_encrypt_vault && !self.share_vault_enabled() {
            "Vault unavailable. Restore Vault access or choose another save location before accepting files."
        } else {
            "Unlock your Vault to save incoming encrypted files."
        }
    }

    /// Unlock only the Vault mount backing the active Share save folder.
    pub(super) fn unlock_share_vault(&mut self) -> Task<Msg> {
        if self.c.share_encrypt_vault && !self.share_vault_enabled() {
            self.share.pending_vault_accept = None;
            self.share.banner = Some((self.share_vault_blocked_message().into(), true));
            return Task::none();
        }
        let save_dir = self.share_effective_save_dir();
        if let Some(mount) = self.vault_mount_for(&save_dir) {
            let name = self.folder_display_name(&mount);
            return self.unlock_scoped(name, vec![mount], Msg::Open(vault::Mode::Decrypt));
        }
        self.update(Msg::Open(vault::Mode::Decrypt))
    }

    pub(super) fn handle_share_save_dir_chosen(&mut self, res: Result<Option<String>, String>) {
        self.share.choosing = false;
        match res {
            Ok(Some(path)) if Config::valid_abs_path(&path).is_err() => {
                self.share.banner = Some((
                    "Sauron can't use this folder: its path ends with a space or holds a character it can't save. Rename it, or choose another."
                        .into(),
                    true,
                ));
            }
            Ok(Some(path)) => {
                let chosen = not_a_link(PathBuf::from(path));
                use std::os::unix::fs::MetadataExt;
                let foreign = |m: std::fs::Metadata| m.uid() != unsafe { libc::geteuid() };
                if std::fs::symlink_metadata(&chosen).is_ok_and(foreign) {
                    self.share.banner = Some((
                        format!(
                            "{} belongs to another account. Choose a folder of your own.",
                            chosen.display()
                        ),
                        true,
                    ));
                    return;
                }
                let inside_vault = self.vault_mount_for(&chosen).is_some();
                self.c.share_save_dir = Some(chosen);
                self.share.pending_vault_accept = None;
                self.c.share_encrypt_vault = inside_vault;
                self.sync_share_save_dir();
                self.save();
                self.share.banner = None;
            }
            Ok(None) => (),
            Err(e) => self.share.banner = Some((e, true)),
        }
    }

    pub(super) fn handle_share_toggle_vault_encrypt(&mut self, on: bool) -> Task<Msg> {
        if on && !self.share_vault_enabled() {
            return Task::none();
        }
        self.flipped = Some(("share_vault_encrypt".into(), Instant::now()));
        if !on {
            self.share.pending_vault_accept = None;
            self.c.share_encrypt_vault = false;
            // A chosen folder inside the vault would keep files encrypted:
            // off means back to the normal save folder.
            if self
                .c
                .share_save_dir
                .as_deref()
                .is_some_and(|d| self.vault_mount_for(d).is_some())
            {
                self.c.share_save_dir = None;
            }
            self.sync_share_save_dir();
            self.save();
            return Task::none();
        }
        let target = self.share_vault_dir();
        if self.vault_mount_for(&target).is_some() {
            self.c.share_encrypt_vault = true;
            self.sync_share_save_dir();
            self.save();
            if self.share_vault_locked() {
                self.notice =
                    "Vault encryption on for Share. Unlock your Vault to receive files.".into();
            }
            Task::none()
        } else if !self.busy {
            if let Some(cached) = self.cached_pass() {
                let paths = self.p.clone();
                let audit = self.audit.clone();
                self.busy = true;
                self.error.clear();
                return Task::perform(
                    async move {
                        let dir = target.clone();
                        let result = tokio::task::spawn_blocking(move || {
                            vault::enroll_and_unlock_folder(&paths, &dir, cached, Some(&audit))
                        })
                        .await
                        .map_err(|e| e.to_string())
                        .and_then(|r| r);
                        (target, result)
                    },
                    |(path, result)| Msg::ShareVaultEnrolled(path, result),
                );
            }
            self.open(Modal::ShareVaultEnroll(target));
            Task::none()
        } else {
            Task::none()
        }
    }

    pub(super) fn handle_share_vault_enrolled(
        &mut self,
        path: PathBuf,
        result: Result<VaultOutcome, String>,
    ) -> Task<Msg> {
        self.busy = false;
        self.refresh_vault();
        let measure = self.refresh_browsers();
        match result {
            Ok(outcome) => {
                self.commit_pending_grace();
                if matches!(self.modal, Some(Modal::ShareVaultEnroll(_))) {
                    self.ask.worked = Some("");
                }
                if !self.c.encrypt_dirs.contains(&path) {
                    self.c.encrypt_dirs.push(path);
                }
                self.c.share_encrypt_vault = true;
                self.sync_share_save_dir();
                self.save();
                self.notice = if outcome.warnings.is_empty() {
                    "Received Share files will now be encrypted with Vault (gocryptfs).".into()
                } else {
                    outcome.warnings.join(" | ")
                };
                self.next();
            }
            Err(e) => {
                self.clear_pending_grace();
                self.log("vault_error", &e);
                // Started from the switch with the 3-minute password, no sheet
                // is open to show the error: put it on the Share page.
                if self.modal.is_none() {
                    self.share.banner = Some((e, true));
                } else {
                    self.error = e;
                }
            }
        }
        measure
    }
}
