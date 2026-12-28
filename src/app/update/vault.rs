//! Vault page actions: lock/unlock items, removal, backups, and the
//! Confirm/Done flow of the password sheet.

use super::super::vault_state::{browser_title, LOCK_BUSY_RECHECK};
use super::super::{
    halo, off_runtime, off_runtime_result, App, FaceCheck, Modal, Msg, PhoneStep, Setup, UnlockHow,
};
use iced::Task;
use sauron::{
    cli::Tab,
    config::Config,
    vault::{self, Mode},
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use zeroize::{Zeroize, Zeroizing};

impl App {
    pub(super) fn handle_vault(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::ClearPassGrace => {
                self.clear_pass_grace();
                self.notice = "Password session cleared.".into();
            }
            Msg::LockAll => {
                if self.busy || self.update_blocks() {
                    return Task::none();
                }
                // Explicitly locking everything immediately ends the 3-minute
                // password grace window so stepping away re-arms prompts.
                self.clear_pass_grace();
                let vault_dirs: Vec<PathBuf> = self
                    .open_dirs
                    .iter()
                    .chain(self.c.encrypt_dirs.iter())
                    .cloned()
                    .collect();
                if (self.share.has_active_receive() && self.share_uses_vault())
                    || self.share.has_active_send_in(&vault_dirs)
                {
                    self.notice =
                        "Wait for the active encrypted Share transfer to finish (or cancel it) before locking your Vault."
                            .into();
                    return Task::none();
                }
                self.refresh_vault();
                if self.c.encrypt_dirs.is_empty() {
                    self.tab = Tab::Vault;
                    return self.update(Msg::BrowserGuide(None));
                }
                // Nothing encrypted yet, only folders waiting to be: the
                // guided setup does that. Else Lock all locks what's
                // encrypted and leaves the waiting folders be.
                if !self.has_encrypted_folders() {
                    self.tab = Tab::Vault;
                    return self.update(Msg::BrowserGuide(None));
                }
                if !self.something_open() {
                    self.notice = "All protected items are already locked.".into();
                    return Task::none();
                }
                let busy = vault::in_use(&self.p).unwrap_or_default();
                if !busy.is_empty() {
                    self.open(Modal::Pass(Mode::Encrypt));
                    let names: Vec<String> = busy
                        .iter()
                        .map(|(folder, users)| {
                            match sauron::browsers::for_profile(&self.p.home_dir, folder) {
                                Some(b) => b.name.to_string(),
                                None => {
                                    let mut programs: Vec<&str> =
                                        users.iter().map(|(_, n)| n.as_str()).collect();
                                    programs.dedup();
                                    format!("{} (in {})", programs.join(", "), folder.display())
                                }
                            }
                        })
                        .collect();
                    self.close_pids = busy
                        .iter()
                        .flat_map(|(_, users)| users.iter().map(|(pid, _)| *pid))
                        .collect();
                    self.error = format!(
                        "Close {} first: it still has files open.",
                        names.join(" and ")
                    );
                    return Task::none();
                }
                self.busy = true;
                self.locking = self.open_dirs.union(&self.moved_open).cloned().collect();
                let p = self.p.clone();
                let dirs: Vec<PathBuf> = self
                    .c
                    .encrypt_dirs
                    .iter()
                    .filter(|d| vault::managed(&self.p, d))
                    .cloned()
                    .collect();
                let audit = self.audit.clone();
                return Task::perform(
                    off_runtime_result("lock all", move || {
                        vault::execute(&p, Mode::Encrypt, &dirs, Zeroizing::default(), Some(&audit))
                    }),
                    Msg::Done,
                );
            }
            Msg::LockItem(name, folders) => {
                if self.busy || self.update_blocks() || folders.is_empty() {
                    return Task::none();
                }
                if self.share_transfer_uses(&folders) {
                    self.say(
                        false,
                        format!("Can't lock {name} yet"),
                        "A Share transfer is using it. Let it finish (or cancel it), then lock it.",
                        None,
                    );
                    return Task::none();
                }
                // Programs still using it: say which, and offer to close them.
                let users = self.users_in(&folders);
                if !users.is_empty() {
                    return self.open_lock_busy(name, folders, users);
                }
                self.busy = true;
                self.locking = folders.clone();
                let paths = self.p.clone();
                return Task::perform(
                    off_runtime_result("lock item", {
                        let folders = folders.clone();
                        move || {
                            for folder in &folders {
                                vault::lock_folder(&paths, folder)?;
                            }
                            Ok(())
                        }
                    }),
                    move |res| Msg::ItemLocked(name.clone(), folders.clone(), res),
                );
            }
            Msg::LockBusyCheck(generation) => {
                let Some(Modal::LockBusy(name, folders)) = &self.modal else {
                    return Task::none();
                };
                if generation != self.lock_busy_gen {
                    return Task::none();
                }
                let (name, folders) = (name.clone(), folders.clone());
                let users = self.users_in(&folders);
                if users.is_empty() {
                    // Closed (by Sauron or by you): lock it now.
                    self.next();
                    return self.update(Msg::LockItem(name, folders));
                }
                if self
                    .lock_busy_closing
                    .is_some_and(|since| since.elapsed() >= Duration::from_secs(15))
                {
                    self.lock_busy_closing = None;
                    self.error = format!(
                        "{} didn't close. Close it yourself (save your work first), or try again.",
                        lock_busy_who(&self.p, &folders, &users)
                    );
                }
                self.lock_busy_users = users;
                return Task::perform(tokio::time::sleep(LOCK_BUSY_RECHECK), move |_| {
                    Msg::LockBusyCheck(generation)
                });
            }
            Msg::DismissBanner => self.banner = None,
            Msg::UnlockItem(name, folders, how) => {
                if self.busy || self.update_blocks() || folders.is_empty() {
                    return Task::none();
                }
                let next = match how {
                    UnlockHow::Phone => Msg::QuickPhone,
                    UnlockHow::Face => Msg::QuickFace,
                    UnlockHow::Password => Msg::Open(Mode::Decrypt),
                };
                return self.unlock_scoped(name, folders, next);
            }
            Msg::UnprotectItem(name, folders) => {
                if self.busy || self.update_blocks() || folders.is_empty() {
                    return Task::none();
                }
                let orphans = self.orphans(&folders);
                let mut managed = Vec::new();
                for folder in folders {
                    if vault::managed(&self.p, &folder) && !managed.contains(&folder) {
                        managed.push(folder);
                    }
                }
                if !managed.is_empty() {
                    self.open(Modal::RemoveEncryption(name, managed));
                } else if !orphans.is_empty() {
                    self.open(Modal::StartFresh(name, orphans));
                }
            }
            Msg::StartedFresh(name, folders, result) => {
                self.busy = false;
                match result {
                    Ok(()) => {
                        self.c.encrypt_dirs.retain(|dir| !folders.contains(dir));
                        self.save();
                        self.next();
                        self.notice = format!(
                            "{name} starts fresh and isn't encrypted any more. Protect it again when you're ready."
                        );
                        self.log("folder_started_fresh", &self.notice.clone());
                    }
                    Err(e) => self.error = e,
                }
                self.refresh_vault();
                self.sync_launchers();
                return self.refresh_browsers();
            }
            Msg::RemoveSelectPrompt => {
                if !self.busy && !self.update_blocks() {
                    self.refresh_vault();
                    self.remove_picked.clear();
                    self.open(Modal::RemoveSelect);
                    return self.refresh_browsers();
                }
            }
            Msg::RemoveSelectToggle(pick, on) => {
                self.flipped = Some((Self::remove_flip_key(&pick), Instant::now()));
                self.error.clear();
                if on {
                    self.remove_picked.insert(pick);
                } else {
                    self.remove_picked.remove(&pick);
                }
            }
            Msg::RemoveSelectConfirm => {
                if self.busy || self.update_blocks() {
                    return Task::none();
                }
                let mut names = Vec::new();
                let mut folders = Vec::new();
                for (pick, name, item_folders) in self.protected_items() {
                    if !self.remove_picked.contains(&pick) {
                        continue;
                    }
                    names.push(name);
                    for folder in item_folders {
                        if !folders.contains(&folder) {
                            folders.push(folder);
                        }
                    }
                }
                if folders.is_empty() {
                    self.error = "Choose at least one browser or folder first.".into();
                    return Task::none();
                }
                let title = match names.as_slice() {
                    [only] => only.clone(),
                    [a, b] => format!("{a} and {b}"),
                    many => format!("{} items", many.len()),
                };
                self.open(Modal::RemoveEncryption(title, folders));
            }
            Msg::ItemLocked(name, folders, result) => {
                self.busy = false;
                self.locking.clear();
                self.refresh_vault();
                let measure = self.refresh_browsers();
                match result {
                    Ok(()) => {
                        let note = format!("{name} locked.");
                        let browser = folders
                            .first()
                            .and_then(|f| sauron::browsers::for_profile(&self.p.home_dir, f))
                            .is_some();
                        self.say(
                            true,
                            format!("{name} locked"),
                            if browser {
                                "Its data is encrypted again and its cache was cleared."
                            } else {
                                "Its files are encrypted again."
                            },
                            None,
                        );
                        self.log("folder_locked", &note);
                    }
                    // Opened again meanwhile: who has it, and an offer to close them.
                    Err(e) if e == vault::STILL_OPEN || vault::is_busy_error(&e) => {
                        let users = self.users_in(&folders);
                        if !users.is_empty() {
                            return Task::batch([
                                measure,
                                self.open_lock_busy(name, folders, users),
                            ]);
                        }
                        self.say(
                            false,
                            format!("Couldn't lock {name}"),
                            "Something still had a file open in it. Close it and try again.",
                            Some(Msg::LockItem(name.clone(), folders)),
                        );
                    }
                    Err(e) => {
                        self.say(
                            false,
                            format!("Couldn't lock {name}"),
                            format!("{e} It stays unlocked."),
                            Some(Msg::LockItem(name.clone(), folders)),
                        );
                    }
                }
                return measure;
            }
            Msg::OpenFolder(path) => {
                return Task::perform(
                    off_runtime_result("open folder", move || {
                        let status = sauron::tools::command("xdg-open")
                            .arg(&path)
                            .status()
                            .map_err(|e| format!("Could not open {}: {e}", path.display()))?;
                        if status.success() {
                            Ok(())
                        } else {
                            Err(format!("Open {} in your file manager.", path.display()))
                        }
                    }),
                    Msg::BackupOpened,
                );
            }
            Msg::Path(s) => {
                self.dir_error.clear();
                self.dir = s;
            }
            Msg::Remove(i) => {
                if let Some(path) = self.c.encrypt_dirs.get(i).cloned() {
                    if vault::managed(&self.p, &path) {
                        let name = self.folder_display_name(&path);
                        self.open(Modal::RemoveEncryption(name, vec![path]));
                    } else if vault::orphaned(&self.p, &path) {
                        // Off the list, nothing would open it again.
                        let name = self.folder_display_name(&path);
                        self.open(Modal::StartFresh(name, vec![path]));
                    } else if !self.legacy_vault {
                        self.c.encrypt_dirs.remove(i);
                        self.save();
                    }
                }
            }
            Msg::ReviewBackup(dir) => {
                if let Some(path) = vault::retained_backup(&self.p, &dir) {
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                let status = sauron::tools::command("xdg-open")
                                    .arg(&path)
                                    .status()
                                    .map_err(|e| {
                                        format!("Could not open {}: {e}", path.display())
                                    })?;
                                if status.success() {
                                    Ok(())
                                } else {
                                    Err(format!("Open {} in your file manager.", path.display()))
                                }
                            })
                            .await
                            .map_err(|e| e.to_string())?
                        },
                        Msg::BackupOpened,
                    );
                }
                self.notice = "The original backup is no longer at the recorded path.".into();
            }
            Msg::DeleteBackup(dir) => {
                if vault::retained_backup(&self.p, &dir).is_some() {
                    self.open(Modal::DeleteBackup(dir));
                } else {
                    self.notice = "The original backup is no longer at the recorded path.".into();
                }
            }
            Msg::ClearFolderAsk(path) => {
                let count = vault::occupied_entries(&path);
                self.error.clear();
                self.open(Modal::ClearFolder(path, count));
            }
            Msg::FolderCleared(path, result) => {
                self.busy = false;
                match result {
                    Ok(count) => {
                        self.commit_pending_grace();
                        self.next();
                        let name = self.folder_display_name(&path);
                        let notice = format!(
                            "Deleted {count} item{} from {}. You can unlock it now.",
                            if count == 1 { "" } else { "s" },
                            path.display()
                        );
                        let task = self.unlock_scoped(name, vec![path], Msg::Open(Mode::Decrypt));
                        self.notice = notice;
                        return task;
                    }
                    Err(error) => {
                        self.clear_pending_grace();
                        self.error = error;
                    }
                }
            }
            Msg::BackupDeleted(result) => {
                self.busy = false;
                match result {
                    Ok(message) => {
                        self.notice = message;
                        self.next();
                    }
                    Err(error) => self.error = error,
                }
            }
            Msg::BackupOpened(result) => {
                if let Err(error) = result {
                    self.notice = error;
                }
            }
            Msg::EncryptionRemoved(folders, result) => {
                self.busy = false;
                if let Ok(saved) = Config::load(&self.p) {
                    self.c.encrypt_dirs = saved.encrypt_dirs;
                }
                self.refresh_vault();
                self.sync_launchers();
                let measure = self.refresh_browsers();
                match result {
                    Ok(message) => {
                        self.remove_damaged = None;
                        self.c.encrypt_dirs.retain(|dir| !folders.contains(dir));
                        if !self.has_encrypted_folders() {
                            self.clear_pass_grace();
                        }
                        if self.c.share_encrypt_vault
                            && (!self.share_vault_enabled()
                                || self.vault_mount_for(&self.share_vault_dir()).is_none())
                        {
                            self.c.share_encrypt_vault = false;
                            self.sync_share_save_dir();
                            self.save();
                        }
                        self.log("encryption_removed", &message);
                        self.notice = message;
                        self.next();
                    }
                    Err(err) => {
                        self.log("vault_error", &err.message);
                        if let Some(damaged) = err.damaged {
                            self.remove_damaged = Some(damaged);
                            self.error.clear();
                        } else {
                            self.error = err.message;
                        }
                        if let Some(Modal::RemoveEncryption(_, remaining)) = &mut self.modal {
                            remaining.retain(|f| vault::managed(&self.p, f));
                        }
                    }
                }
                return measure;
            }
            Msg::RemoveSkippingDamaged => {
                if self.busy {
                    return Task::none();
                }
                let Some(damaged) = self.remove_damaged.clone() else {
                    return Task::none();
                };
                if self.pass.is_empty() {
                    self.error =
                        "Enter your current directory password to confirm skipping damaged files."
                            .into();
                    return Task::none();
                }
                if matches!(self.modal, Some(Modal::RemoveAll)) {
                    return self.start_remove_all(vec![(damaged.folder, damaged.files)]);
                }
                return self.start_remove_encryption(vec![(damaged.folder, damaged.files)]);
            }
            // Setting up goes through the guided setup, never the old
            // folder-and-password sheet.
            Msg::Open(Mode::Encrypt) if self.vault_setup_needed() && !self.busy => {
                self.tab = Tab::Vault;
                return self.update(Msg::BrowserGuide(None));
            }
            Msg::Open(m) => {
                let grace_eligible = !self.busy
                    && !self.update_blocks()
                    && (m.decrypting()
                        || (m == Mode::Encrypt
                            && self.has_encrypted_folders()
                            && self.needs_passphrase(m)));
                if grace_eligible {
                    if let Some(cached) = self.cached_pass() {
                        let add = if m == Mode::Encrypt {
                            self.folders_to_add()
                        } else {
                            Vec::new()
                        };
                        if !add.is_empty() {
                            let busy = Self::paths_in_use(&add);
                            if !busy.is_empty() {
                                self.open(Modal::Pass(Mode::Encrypt));
                                self.set_in_use_error(&busy);
                                return Task::none();
                            }
                        }
                        // Reuse the 3-minute in-memory password session without re-prompting.
                        self.busy = true;
                        if m.decrypting() {
                            self.unlock_pending_how = Some(UnlockHow::Password);
                        }
                        self.error.clear();
                        let p = self.p.clone();
                        let dirs = self.c.encrypt_dirs.clone();
                        let audit = self.audit.clone();
                        let only = self
                            .unlock_only
                            .as_ref()
                            .filter(|_| m.decrypting())
                            .map(|(_, folders)| folders.clone());
                        return Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || match (only, add.is_empty()) {
                                    (Some(only), _) => {
                                        vault::unlock_only(&p, &only, cached, Some(&audit))
                                    }
                                    (None, false) => {
                                        vault::add_folders(&p, &add, cached, Some(&audit), false)
                                    }
                                    (None, true) => vault::execute_with(
                                        &p,
                                        m,
                                        &dirs,
                                        cached,
                                        Some(&audit),
                                        false,
                                    ),
                                })
                                .await
                                .map_err(|e| e.to_string())?
                            },
                            Msg::Done,
                        );
                    }
                }
                self.open(Modal::Pass(m));
            }
            // Wipe each previous value: assigning drops the old text unwiped.
            Msg::Pass(s) => {
                self.confirm_waiting = false;
                self.pass.zeroize();
                *self.pass = s;
            }
            Msg::Again(s) => {
                self.again.zeroize();
                *self.again = s;
            }
            Msg::ChangePassword => {
                if !self.busy {
                    self.open(Modal::ChangePassword);
                }
            }
            Msg::CurrentPassword(value) => {
                self.current_password.zeroize();
                *self.current_password = value;
            }
            Msg::PasswordChanged(result) => {
                self.busy = false;
                match result {
                    Ok(()) => {
                        self.clear_pass_grace();
                        self.notice = "Directory password changed.".into();
                        // The phone's record holds the old password: it
                        // can't be updated without the phone, so it goes.
                        if self.phone_enrolled
                            && vault::phone::forget_after_password_change(&self.p).is_ok()
                        {
                            self.phone_enrolled = false;
                            self.notice.push_str(
                                " Phone unlock was turned off: set it up again in Settings.",
                            );
                        }
                        // Face unlock's saved keyring password is also stale now.
                        if self.face_enrolled || vault::face::enrolled(&self.p) {
                            match self.forget_face_after_password_change() {
                                Ok(()) => self.notice.push_str(
                                    " Face unlock's saved password was cleared: set it up again in Settings.",
                                ),
                                Err(e) => self.notice.push_str(&format!(
                                    " Face unlock's saved password could not be cleared: {e}"
                                )),
                            }
                        }
                        self.next();
                    }
                    Err(e) => self.error = e,
                }
            }
            Msg::RemoveAllPrompt => {
                if !self.busy {
                    self.open(Modal::RemoveAll);
                }
            }
            Msg::ErasePrompt => {
                if !self.busy {
                    self.erase_confirm.clear();
                    self.open(Modal::EraseVault);
                }
            }
            Msg::EraseText(v) => self.erase_confirm = v,
            Msg::Reset(result) => {
                self.busy = false;
                self.refresh_vault();
                // Both operations rewrite the folder list on disk, even when they stop part-way.
                if let Ok(saved) = Config::load(&self.p) {
                    self.c.encrypt_dirs = saved.encrypt_dirs;
                }
                // Browsers that were protected open as installed again.
                self.sync_launchers();
                let measure = self.refresh_browsers();
                match result {
                    Ok(message) => {
                        self.remove_damaged = None;
                        self.clear_pass_grace();
                        if self.c.share_encrypt_vault && !self.share_vault_enabled() {
                            self.c.share_encrypt_vault = false;
                            self.sync_share_save_dir();
                            self.save();
                        }
                        self.log("vault_reset", &message);
                        self.notice = message;
                        self.erase_confirm.clear();
                        self.next();
                    }
                    Err(err) => {
                        self.log("vault_error", &err.message);
                        if let Some(damaged) = err.damaged {
                            self.remove_damaged = Some(damaged);
                            self.error.clear();
                        } else {
                            self.error = err.message;
                        }
                    }
                }
                return measure;
            }
            Msg::Confirm => {
                if self.update_blocks() {
                    return Task::none();
                }
                // "Close … and lock": the sheet keeps looking, and locks once
                // they're gone.
                if matches!(self.modal, Some(Modal::LockBusy(..))) {
                    if self.lock_busy_closing.is_none() {
                        let pids: Vec<u32> = self.lock_busy_users.iter().map(|(p, _)| *p).collect();
                        sauron::browsers::close(&pids);
                        self.lock_busy_closing = Some(Instant::now());
                        self.error.clear();
                    }
                    return Task::none();
                }
                if matches!(self.modal, Some(Modal::RemoveAll)) && !self.busy {
                    self.remove_damaged = None;
                    return self.start_remove_all(Vec::new());
                }
                if matches!(self.modal, Some(Modal::EraseVault)) && !self.busy {
                    if self.erase_confirm.trim() != "ERASE" {
                        self.error = "Type ERASE in capitals to confirm.".into();
                        return Task::none();
                    }
                    self.busy = true;
                    self.error.clear();
                    let paths = self.p.clone();
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                vault::erase(&paths).map_err(vault::RemoveError::plain)
                            })
                            .await
                            .map_err(|e| vault::RemoveError::plain(e.to_string()))?
                        },
                        Msg::Reset,
                    );
                }
                if matches!(self.modal, Some(Modal::PhoneSetup(PhoneStep::Password))) && !self.busy
                {
                    if !self.has_encrypted_folders() {
                        self.error =
                            "Set up encrypted folders first: phone unlock opens them.".into();
                        return Task::none();
                    }
                    if self.pass.is_empty() {
                        self.error = "Enter your folder password.".into();
                        return Task::none();
                    }
                    match vault::phone::new_salt() {
                        Ok(salt) => {
                            self.error.clear();
                            let user = self.user_name.clone();
                            self.start_phone(sauron::phone::Job::Pair { salt, user }, None, salt);
                        }
                        Err(e) => self.error = e,
                    }
                    return Task::none();
                }
                if matches!(self.modal, Some(Modal::PhoneForget)) && !self.busy {
                    if self.has_encrypted_folders() && self.pass.is_empty() {
                        self.error = "Enter your folder password to turn phone unlock off.".into();
                        return Task::none();
                    }
                    self.busy = true;
                    self.error.clear();
                    let pass = std::mem::take(&mut self.pass);
                    let paths = self.p.clone();
                    return Task::perform(
                        off_runtime_result("phone forget", move || {
                            vault::phone::forget(&paths, &pass)
                        }),
                        Msg::PhoneForgotten,
                    );
                }
                if matches!(self.modal, Some(Modal::KeyringReset(..))) {
                    return self.update(Msg::ResetKeyringBack);
                }
                if matches!(self.modal, Some(Modal::ResetKeyring(..))) {
                    if self.busy {
                        return Task::none();
                    }
                    if self.has_encrypted_folders() && self.pass.is_empty() {
                        self.error = "Enter your folder password to reset the keyring.".into();
                        return Task::none();
                    }
                    self.busy = true;
                    self.error.clear();
                    let pass = std::mem::take(&mut self.pass);
                    let paths = self.p.clone();
                    return Task::perform(
                        off_runtime_result("keyring reset", move || {
                            vault::face::reset_login_keyring(&paths, &pass)
                        }),
                        Msg::KeyringReset,
                    );
                }
                if matches!(self.modal, Some(Modal::ForgetFace | Modal::ResetFace)) && !self.busy {
                    let reset = matches!(self.modal, Some(Modal::ResetFace));
                    if self.has_encrypted_folders() && self.pass.is_empty() {
                        self.error = if reset {
                            "Enter your folder password to reset face unlock."
                        } else {
                            "Enter your folder password to forget your face."
                        }
                        .into();
                        return Task::none();
                    }
                    // Enrolling again: the face that works is kept until
                    // the camera can take the new one.
                    if self.face_again && !reset && !vault::face::camera_on() {
                        self.error = vault::face::CAMERA_OFF.into();
                        return Task::none();
                    }
                    self.busy = true;
                    self.error.clear();
                    let pass = std::mem::take(&mut self.pass);
                    let paths = self.p.clone();
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                if reset {
                                    vault::face::reset_face(&paths, &pass)
                                } else {
                                    vault::face::forget_face(&paths, &pass)
                                }
                            })
                            .await
                            .map_err(|e| e.to_string())?
                        },
                        Msg::FaceProfileChanged,
                    );
                }
                if matches!(
                    self.modal,
                    Some(Modal::FaceSettings | Modal::FaceSetup(Setup::Password))
                ) {
                    if !self.face_enrolled {
                        self.error = "Choose Enroll face first.".into();
                        return Task::none();
                    }
                    if self.busy {
                        return Task::none();
                    }
                    if self.pass.is_empty() {
                        self.error = "Enter your current directory password.".into();
                        return Task::none();
                    }
                    let paths = self.p.clone();
                    let pass = std::mem::take(&mut self.pass);
                    self.busy = true;
                    self.error = self.camera_prompt("Look at your infrared camera.");
                    vault::face::allow_looking();
                    self.set_halo(halo::Kind::Looking, FaceCheck::Enable);
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || vault::face::enable(&paths, &pass))
                                .await
                                .map_err(|e| e.to_string())?
                                .map(|_| "Face unlock enabled.".into())
                        },
                        Msg::FaceConfigured,
                    );
                }
                if let Some(Modal::ClearFolder(path, _)) = &self.modal {
                    if self.busy {
                        return Task::none();
                    }
                    let path = path.clone();
                    // Deleting can't be undone, so it always takes the typed
                    // password: an open 3-minute session isn't enough.
                    if self.pass.is_empty() {
                        self.error = "Enter your current folder password.".into();
                        return Task::none();
                    }
                    let pass = std::mem::take(&mut self.pass);
                    self.pending_grace_pass = Some(Zeroizing::new((*pass).clone()));
                    let paths = self.p.clone();
                    self.busy = true;
                    self.error.clear();
                    // Every check runs again now, just before deleting.
                    return Task::perform(
                        async move {
                            let shown = path.clone();
                            let result = tokio::task::spawn_blocking(move || {
                                vault::clear_locked_folder(&paths, &path, &pass)
                            })
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|r| r);
                            (shown, result)
                        },
                        |(path, result)| Msg::FolderCleared(path, result),
                    );
                }
                if let Some(Modal::DeleteBackup(path)) = &self.modal {
                    if self.busy {
                        return Task::none();
                    }
                    if self.pass.is_empty() {
                        self.error = "Enter your current folder password.".into();
                        return Task::none();
                    }
                    let path = path.clone();
                    let paths = self.p.clone();
                    let pass = std::mem::take(&mut self.pass);
                    self.busy = true;
                    self.error.clear();
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                vault::delete_backup(&paths, &path, &pass)
                            })
                            .await
                            .map_err(|e| e.to_string())?
                        },
                        Msg::BackupDeleted,
                    );
                }
                if let Some(Modal::StartFresh(name, folders)) = &self.modal {
                    if self.busy {
                        return Task::none();
                    }
                    let (name, folders) = (name.clone(), folders.clone());
                    let paths = self.p.clone();
                    self.busy = true;
                    self.error.clear();
                    return Task::perform(
                        async move {
                            let dirs = folders.clone();
                            let result = tokio::task::spawn_blocking(move || {
                                vault::start_fresh(&paths, &dirs)
                            })
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|r| r);
                            (name, folders, result)
                        },
                        |(name, folders, result)| Msg::StartedFresh(name, folders, result),
                    );
                }
                if matches!(self.modal, Some(Modal::RemoveEncryption(..))) {
                    self.remove_damaged = None;
                    return self.start_remove_encryption(Vec::new());
                }
                if matches!(self.modal, Some(Modal::ChangePassword)) && !self.busy {
                    if self.current_password.is_empty()
                        || self.pass.is_empty()
                        || self.pass != self.again
                    {
                        self.error =
                            "Enter the current password and confirm the new password.".into();
                        return Task::none();
                    }
                    self.busy = true;
                    let paths = self.p.clone();
                    let old = std::mem::take(&mut self.current_password);
                    let new = std::mem::take(&mut self.pass);
                    self.again.zeroize();
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                vault::change_password(&paths, &old, &new)
                            })
                            .await
                            .map_err(|e| e.to_string())?
                        },
                        Msg::PasswordChanged,
                    );
                }
                if let Some(Modal::ShareVaultEnroll(target)) = &self.modal {
                    if self.busy {
                        return Task::none();
                    }
                    if self.pass.is_empty() {
                        self.error = "Enter your folder password.".into();
                        return Task::none();
                    }
                    let target = target.clone();
                    let paths = self.p.clone();
                    let pass = std::mem::take(&mut self.pass);
                    self.pending_grace_pass = Some(Zeroizing::new((*pass).clone()));
                    let audit = self.audit.clone();
                    self.busy = true;
                    self.error.clear();
                    return Task::perform(
                        async move {
                            let dir = target.clone();
                            let result = tokio::task::spawn_blocking(move || {
                                vault::enroll_and_unlock_folder(&paths, &dir, pass, Some(&audit))
                            })
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|r| r);
                            (target, result)
                        },
                        |(path, result)| Msg::ShareVaultEnrolled(path, result),
                    );
                }
                if let Some(Modal::Pass(mode)) = self.modal {
                    if self.busy {
                        // Sent while the camera given up for it winds down:
                        // it goes ahead once that's done.
                        self.confirm_waiting = self.password_can_wait();
                        return Task::none();
                    }
                    // Another way in: a face check that failed is over.
                    self.halo = None;
                    let add = if mode == Mode::Encrypt {
                        self.folders_to_add()
                    } else {
                        Vec::new()
                    };
                    // Programs with files open in a folder keep it from locking
                    // or being imported: when adding beside an existing vault,
                    // check only the new folders so already-open items stay open.
                    if !add.is_empty() {
                        let busy = Self::paths_in_use(&add);
                        if !busy.is_empty() {
                            self.set_in_use_error(&busy);
                            return Task::none();
                        }
                    } else if mode == Mode::Encrypt && self.something_open() {
                        let busy = vault::in_use(&self.p).unwrap_or_default();
                        if !busy.is_empty() {
                            self.set_in_use_error(&busy);
                            return Task::none();
                        }
                    }
                    if mode == Mode::Encrypt && self.c.encrypt_dirs.is_empty() {
                        self.error = "Add a directory before confirming.".into();
                        return Task::none();
                    }
                    let needs_pass = self.needs_passphrase(mode);
                    let allow_no_backup = self.no_backup_asked && mode == Mode::Encrypt;
                    if needs_pass && self.pass.is_empty() {
                        self.error = "Enter a passphrase.".into()
                    } else if needs_pass && !mode.decrypting() && self.pass != self.again {
                        self.error = "The passphrases do not match.".into()
                    } else if allow_no_backup && self.erase_confirm.trim() != "DELETE" {
                        self.error = "Type DELETE to encrypt without a backup.".into()
                    } else {
                        self.erase_confirm.clear();
                        self.busy = true;
                        if mode.decrypting() && self.unlock_pending_how.is_none() {
                            self.unlock_pending_how = Some(UnlockHow::Password);
                        }
                        self.error.clear();
                        let p = self.p.clone();
                        let dirs = self.c.encrypt_dirs.clone();
                        let pass = std::mem::take(&mut self.pass);
                        if needs_pass && !pass.is_empty() {
                            self.pending_grace_pass = Some(Zeroizing::new((*pass).clone()));
                        }
                        let audit = self.audit.clone();
                        self.again.zeroize();
                        let only = self
                            .unlock_only
                            .as_ref()
                            .filter(|_| mode.decrypting())
                            .map(|(_, folders)| folders.clone());
                        return Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || match (only, add.is_empty()) {
                                    (Some(only), _) => {
                                        vault::unlock_only(&p, &only, pass, Some(&audit))
                                    }
                                    (None, false) => vault::add_folders(
                                        &p,
                                        &add,
                                        pass,
                                        Some(&audit),
                                        allow_no_backup,
                                    ),
                                    (None, true) => vault::execute_with(
                                        &p,
                                        mode,
                                        &dirs,
                                        pass,
                                        Some(&audit),
                                        allow_no_backup,
                                    ),
                                })
                                .await
                                .map_err(|e| e.to_string())?
                            },
                            Msg::Done,
                        );
                    }
                }
            }
            Msg::Done(result) => {
                self.busy = false;
                self.locking.clear();
                let attempted_how = self.unlock_pending_how.take();
                let given_up = std::mem::take(&mut self.face_stopping);
                let seen = self
                    .halo
                    .filter(|(kind, _, purpose)| {
                        attempted_how == Some(UnlockHow::Face)
                            && *purpose == FaceCheck::Unlock
                            && *kind != halo::Kind::Failed
                    })
                    .map(|(kind, since, _)| (kind, since));
                self.refresh_vault();
                self.sync_launchers();
                let measure = self.refresh_browsers();
                match result {
                    Ok(outcome) => {
                        self.commit_pending_grace();
                        let mut launch_error = None;
                        let mut lock_prompt = None;
                        let mut share_accept = Task::none();
                        if outcome.decrypted {
                            self.last_opened_how = attempted_how.or(Some(UnlockHow::Password));
                            // A browser waiting to open opens only once its
                            // own folders are: another item may have been the
                            // one unlocked.
                            let ready = self.pending_browser.as_ref().and_then(|(id, _)| {
                                let b = sauron::browsers::BROWSERS.iter().find(|b| b.id == *id)?;
                                let folders = vault::browser_folders(&self.p, b).ok()?;
                                Some(folders.iter().all(|f| self.open_dirs.contains(f)))
                            });
                            // Only when its folders are known to be open:
                            // an error reading them is not a yes.
                            if ready == Some(true) {
                                if let Some((id, args)) = self.pending_browser.take() {
                                    if let Some(b) =
                                        sauron::browsers::BROWSERS.iter().find(|b| b.id == id)
                                    {
                                        lock_prompt = self.lock_prompt(b, &args);
                                        if lock_prompt.is_none() {
                                            launch_error = b.launch(&self.p.home_dir, &args).err();
                                        }
                                    }
                                }
                            }
                            self.sync_share_save_dir();
                            // Likewise a Share offer waiting for the vault.
                            if !self.share_vault_locked() {
                                if let Some(pending_id) = self.share.pending_vault_accept.take() {
                                    share_accept = self.update(Msg::ShareAccept(pending_id));
                                }
                            }
                        }
                        if outcome.encrypted && !outcome.warnings.is_empty() {
                            self.tab = Tab::Vault;
                        }
                        let one = self.unlock_only.take().filter(|_| outcome.decrypted);
                        let opened_item = one.as_ref().map(|(name, _)| name.clone());
                        self.notice = if !outcome.warnings.is_empty() {
                            outcome.warnings.join(" | ")
                        } else if let Some((name, _)) = one {
                            format!("{name} unlocked. Your other items stay locked.")
                        } else {
                            "Directory operation completed.".into()
                        };
                        // Shown rather than covered by the line above.
                        if let Some(e) = launch_error {
                            self.notice = e;
                        }
                        // Its lock names another computer: ask first, once
                        // nothing else waiting to show is on screen.
                        if let Some(ask) = lock_prompt {
                            self.pending_lock_ask = Some(ask);
                        }
                        self.next();
                        // A browser asked for while something else was
                        // running, and still locked: ask for it now, scoped to
                        // that browser's folders alone.
                        let mut browser_unlock = Task::none();
                        if self.modal.is_none() {
                            if let Some((id, _)) = &self.pending_browser {
                                if let Some(b) =
                                    sauron::browsers::BROWSERS.iter().find(|b| b.id == *id)
                                {
                                    let folders =
                                        vault::browser_folders(&self.p, b).unwrap_or_default();
                                    let title = browser_title(b);
                                    if !folders.is_empty() {
                                        browser_unlock = self.unlock_scoped(
                                            title.to_string(),
                                            folders,
                                            Msg::Open(Mode::Decrypt),
                                        );
                                        if !self.busy {
                                            self.notice = format!("Unlock to open {}.", b.name);
                                        }
                                    } else {
                                        self.notice = format!("Unlock to open {}.", b.name);
                                        self.open(Modal::Pass(Mode::Decrypt));
                                    }
                                } else {
                                    self.notice = "Unlock to open the browser.".into();
                                    self.open(Modal::Pass(Mode::Decrypt));
                                }
                            }
                        }
                        if outcome.decrypted && outcome.warnings.is_empty() {
                            self.face_opened(seen, opened_item);
                        }
                        return Task::batch([measure, share_accept, browser_unlock]);
                    }
                    // Given up for the password, which is being typed.
                    Err(e) if given_up => {
                        if e.ends_with(vault::face::PAUSED) {
                            self.error = vault::face::PAUSED.into();
                        }
                        return Task::batch([measure, self.send_waiting()]);
                    }
                    Err(e) => {
                        self.clear_pending_grace();
                        if self.modal.is_none() && vault::occupied_path(&e).is_some() {
                            // A 3-minute-session unlock hit stray files: open the
                            // password sheet keeping `unlock_only` (and the valid
                            // password session) so "Clear folder…" is one click away.
                            self.unlock_item_starting = true;
                            self.open(Modal::Pass(Mode::Decrypt));
                            self.unlock_item_starting = false;
                            self.log("vault_error", &e);
                            self.error = e;
                            self.halo_failed();
                        } else {
                            // No sheet to try again in: the next unlock is a new
                            // one, the error shows in the status line, and a
                            // remembered password that failed is forgotten.
                            if !matches!(self.modal, Some(Modal::Pass(_))) {
                                self.unlock_only = None;
                            }
                            if self.modal.is_none() {
                                self.notice = e.clone();
                                self.clear_pass_grace();
                            }
                            self.log("vault_error", &e);
                            // Ask for a typed DELETE before going on without a backup.
                            self.no_backup_asked = e == vault::NO_BACKUP;
                            self.error = e;
                            self.halo_failed();
                        }
                    }
                }
                return measure;
            }
            _ => unreachable!(),
        }
        Task::none()
    }

    fn start_remove_encryption(&mut self, skip_damaged: Vec<(PathBuf, Vec<String>)>) -> Task<Msg> {
        let Some(Modal::RemoveEncryption(_, folders)) = &self.modal else {
            return Task::none();
        };
        if self.busy {
            return Task::none();
        }
        let folders: Vec<PathBuf> = folders
            .iter()
            .filter(|f| vault::managed(&self.p, f))
            .cloned()
            .collect();
        if folders.is_empty() {
            self.next();
            return Task::none();
        }
        if self.share_transfer_uses(&folders) {
            self.error = "Wait for the active Share transfer to finish (or cancel it) before removing encryption from this folder.".into();
            return Task::none();
        }
        let busy = vault::in_use_in(&self.p, &folders).unwrap_or_default();
        if !busy.is_empty() {
            let names: Vec<String> = busy
                .iter()
                .map(|(folder, users)| {
                    match sauron::browsers::for_profile(&self.p.home_dir, folder) {
                        Some(b) => b.name.to_string(),
                        None => {
                            let mut programs: Vec<&str> =
                                users.iter().map(|(_, n)| n.as_str()).collect();
                            programs.dedup();
                            format!("{} (in {})", programs.join(", "), folder.display())
                        }
                    }
                })
                .collect();
            self.close_pids = busy
                .iter()
                .flat_map(|(_, users)| users.iter().map(|(pid, _)| *pid))
                .collect();
            self.error = format!(
                "Close {} first: it still has files open.",
                names.join(" and ")
            );
            return Task::none();
        }
        if self.pass.is_empty() {
            self.error = "Enter your current directory password.".into();
            return Task::none();
        }
        let paths = self.p.clone();
        let pass = std::mem::take(&mut self.pass);
        self.busy = true;
        self.close_pids.clear();
        self.error.clear();
        Task::perform(
            async move {
                let selected = folders.clone();
                let result = off_runtime("remove encryption", move || {
                    vault::remove_items_with_skip(&paths, &selected, &pass, &skip_damaged)
                })
                .await
                .unwrap_or_else(|e| Err(vault::RemoveError::plain(e)));
                (folders, result)
            },
            |(folders, result)| Msg::EncryptionRemoved(folders, result),
        )
    }

    fn start_remove_all(&mut self, skip_damaged: Vec<(PathBuf, Vec<String>)>) -> Task<Msg> {
        if self.busy {
            return Task::none();
        }
        if self.pass.is_empty() {
            self.error = "Enter your folder password.".into();
            return Task::none();
        }
        self.busy = true;
        self.error.clear();
        let paths = self.p.clone();
        let pass = std::mem::take(&mut self.pass);
        Task::perform(
            async move {
                off_runtime("remove all encryption", move || {
                    vault::remove_all_with_skip(&paths, &pass, &skip_damaged)
                })
                .await
                .unwrap_or_else(|e| Err(vault::RemoveError::plain(e)))
            },
            Msg::Reset,
        )
    }
}

/// Who uses an item, in words: its browser's name for a browser profile,
/// otherwise the programs' names.
pub(in crate::app) fn lock_busy_who(
    p: &sauron::config::AppPaths,
    folders: &[PathBuf],
    users: &[(u32, String)],
) -> String {
    if let Some(b) = folders
        .first()
        .and_then(|f| sauron::browsers::for_profile(&p.home_dir, f))
    {
        return b.name.to_string();
    }
    let mut names: Vec<&str> = users.iter().map(|(_, n)| n.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    match names.as_slice() {
        [] => "It".into(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}
