//! Vault page actions: lock/unlock items, removal, backups, and the
//! Confirm/Done flow of the password sheet.

use super::super::vault_state::{LOCK_BUSY_RECHECK, LOCK_BUSY_WAIT};
use super::super::view::ask::{Pairing, Step};
use super::super::{
    halo, off_runtime, off_runtime_result, App, FaceCheck, Modal, Msg, PhoneStep, Setup, UnlockHow,
};
use iced::Task;
use sauron::{
    cli::Tab,
    config::Config,
    vault::{self, Mode},
};
use std::{path::PathBuf, time::Instant};
use zeroize::{Zeroize, Zeroizing};

impl App {
    pub(super) fn handle_vault(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::ClearPassGrace => {
                self.clear_pass_grace();
                self.notice = "Sauron forgot your password.".into();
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
                if self.share_transfer_uses(&vault_dirs) {
                    self.notice =
                        "Wait for the active encrypted Share transfer to finish (or cancel it) before locking your Vault."
                            .into();
                    // Behind the question, the status line isn't seen.
                    if matches!(self.modal, Some(Modal::FaceChanged)) {
                        self.ask.note = "A file is still being shared. Lock once it’s done.".into();
                    }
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
                    self.notice = match self.in_plain.keys().next() {
                        Some(dir) => format!(
                            "{} can’t be locked: its files aren’t encrypted now.",
                            self.folder_display_name(dir)
                        ),
                        None => "All protected items are already locked.".into(),
                    };
                    return Task::none();
                }
                let busy = vault::in_use(&self.p).unwrap_or_default();
                if !busy.is_empty() {
                    // Closes them, then locks: the same question looks again
                    // until nothing uses them.
                    return self.open_lock_all(busy);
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
                if generation != self.lock_busy_gen {
                    return Task::none();
                }
                // Closed (by Sauron or by you): lock now. Not while another
                // job runs (a browser that just closed locks by itself): the
                // question stays, and looks again after it.
                let free = !self.busy && !self.update_blocks();
                let mut open = true;
                match &self.modal {
                    Some(Modal::LockBusy(name, folders)) => {
                        let (name, folders) = (name.clone(), folders.clone());
                        let users = self.users_in(&folders);
                        open = !users.is_empty();
                        if open {
                            self.lock_busy_users = users;
                        } else if free {
                            self.next();
                            return self.update(Msg::LockItem(name, folders));
                        }
                    }
                    Some(Modal::LockAll) => {
                        // Unreadable just now: they may still be open.
                        match vault::in_use(&self.p) {
                            Ok(busy) if !busy.is_empty() => self.ask.users = busy,
                            Ok(_) if free => return self.lock_all_now(),
                            Ok(_) => open = false,
                            Err(_) => (),
                        }
                    }
                    _ => return Task::none(),
                }
                if open
                    && self
                        .lock_busy_closing
                        .is_some_and(|since| since.elapsed() >= LOCK_BUSY_WAIT)
                {
                    self.lock_busy_closing = None;
                    self.ask.stuck = true;
                }
                return Task::perform(tokio::time::sleep(LOCK_BUSY_RECHECK), move |_| {
                    Msg::LockBusyCheck(generation)
                });
            }
            Msg::DismissBanner => self.banner = None,
            Msg::UnlockItem(name, folders, how) => {
                if self.busy || self.update_blocks() || folders.is_empty() {
                    return Task::none();
                }
                // Its files are back from the trash: that question is over.
                if matches!(self.modal, Some(Modal::StartFresh(..))) {
                    self.close_question();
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
                        self.banner = None;
                        self.notice = if browser {
                            format!("{name} is locked, and its cache was cleared.")
                        } else {
                            format!("{name} is locked.")
                        };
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
                    // Behind a question, the status line isn't seen.
                    if self.modal.is_some() {
                        self.ask.note = error.clone();
                    }
                    self.notice = error;
                }
            }
            Msg::EncryptionRemoved(folders, result) => {
                self.busy = false;
                if let Ok(saved) = Config::load(&self.p) {
                    self.c.encrypt_dirs = saved.encrypt_dirs;
                }
                self.unlist_unencrypted(&folders);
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
                            self.forget_damage_done();
                        }
                        let mut left = Vec::new();
                        if let Some(Modal::RemoveEncryption(_, remaining)) = &mut self.modal {
                            remaining.retain(|f| vault::managed(&self.p, f));
                            left = remaining.clone();
                        }
                        let left: Vec<String> =
                            left.iter().map(|f| self.folder_display_name(f)).collect();
                        self.name_restored(&left);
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
                    self.error = "Enter your folder password.".into();
                    return Task::none();
                }
                if matches!(self.modal, Some(Modal::RemoveAll)) {
                    return self.start_remove_all(vec![(damaged.folder, damaged.files)]);
                }
                return self.start_remove_encryption(vec![(damaged.folder, damaged.files)]);
            }
            // Protecting a folder always goes through the guided setup.
            Msg::Open(Mode::Encrypt) => {
                if self.busy || self.update_blocks() {
                    return Task::none();
                }
                self.tab = Tab::Vault;
                return self.update(Msg::BrowserGuide(None));
            }
            Msg::Open(m) => {
                if !self.busy && !self.update_blocks() {
                    if let Some(cached) = self.cached_pass() {
                        // Reuse the 3-minute in-memory password session without re-prompting.
                        self.busy = true;
                        self.unlock_pending_how = Some(UnlockHow::Password);
                        self.error.clear();
                        return self.start_unlock(m, cached);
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
                        if matches!(self.modal, Some(Modal::ChangePassword)) {
                            self.ask.worked = Some("");
                        }
                        // It may be off now: read again when it's next shown.
                        self.ask.face = None;
                        self.notice = "Folder password changed.".into();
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
                        let mut forget = Task::none();
                        if let Some(change) = self.face_changed {
                            // Off already; whatever is left of it goes.
                            if !change.cleared {
                                forget = self.forget_face_after_password_change();
                            }
                            self.face_pass_changed = true;
                        } else if self.face_enrolled || vault::face::enrolled(&self.p) {
                            forget = self.forget_face_after_password_change();
                        }
                        self.next();
                        // On to the second step: a new face.
                        if self.face_changed.is_some() && self.modal.is_none() {
                            self.open_face_steps();
                        }
                        return forget;
                    }
                    Err(e) => self.error = e,
                }
            }
            Msg::FacePasswordForgotten(result) => {
                self.face_reading = false;
                self.ask.face = None;
                // With another face in the profile, it's off already.
                if self.face_changed.is_some() {
                    return Task::none();
                }
                const CHANGED: &str = "Folder password changed.";
                if !self.notice.starts_with(CHANGED) {
                    self.notice = CHANGED.into();
                }
                self.notice.push_str(&match result {
                    Ok(()) => {
                        " Face unlock's saved password was cleared: set it up again in Settings."
                            .into()
                    }
                    Err(e) => format!(" Face unlock's saved password could not be cleared: {e}"),
                });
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
                // Face unlock is off now, or may be.
                self.ask.face = None;
                self.refresh_vault();
                // Both operations rewrite the folder list on disk, even when they stop part-way.
                if let Ok(saved) = Config::load(&self.p) {
                    self.c.encrypt_dirs = saved.encrypt_dirs;
                }
                let removed = std::mem::take(&mut self.removing_all);
                self.unlist_unencrypted(&removed);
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
                            self.forget_damage_done();
                        }
                        if matches!(self.modal, Some(Modal::RemoveAll)) {
                            let left: Vec<String> = self
                                .protected_items()
                                .into_iter()
                                .map(|(_, name, _)| name)
                                .collect();
                            self.name_restored(&left);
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
                let closing: Option<Vec<u32>> = match self.modal {
                    Some(Modal::LockBusy(..)) => {
                        Some(self.lock_busy_users.iter().map(|(pid, _)| *pid).collect())
                    }
                    Some(Modal::LockAll) => {
                        let users = self.ask.users.iter().flat_map(|(_, users)| users);
                        Some(users.map(|(pid, _)| *pid).collect())
                    }
                    _ => None,
                };
                if let Some(pids) = closing {
                    if self.lock_busy_closing.is_none() {
                        sauron::browsers::close(&pids);
                        self.lock_busy_closing = Some(Instant::now());
                        self.ask.stuck = false;
                        self.error.clear();
                    }
                    return Task::none();
                }
                if matches!(self.modal, Some(Modal::AttendoDisconnect)) {
                    return self.attendo_disconnect(self.ask.erase_days);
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
                    // Checked before the phone is asked: with a wrong
                    // password, its new passkey would open nothing.
                    self.busy = true;
                    self.ask.pairing = Some(Pairing::Checking);
                    self.error.clear();
                    let (paths, pass) = (self.p.clone(), self.pass.clone());
                    return Task::perform(
                        off_runtime_result("phone password check", move || {
                            vault::phone::check_password(&paths, &pass)
                        }),
                        Msg::PhonePassChecked,
                    );
                }
                if matches!(self.modal, Some(Modal::PhoneForget)) && !self.busy {
                    if self.has_encrypted_folders() && self.pass.is_empty() {
                        self.error = "Enter your folder password.".into();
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
                    // Only its second page resets anything.
                    if self.busy || self.ask.step != Step::KeyringReset {
                        return Task::none();
                    }
                    if self.has_encrypted_folders() && self.pass.is_empty() {
                        self.error = "Enter your folder password.".into();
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
                        self.error = "Enter your folder password.".into();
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
                        self.error = if self.face_changed.is_some() {
                            vault::face::FACE_CHANGED.into()
                        } else {
                            "Choose Enroll face first.".into()
                        };
                        return Task::none();
                    }
                    if self.busy {
                        return Task::none();
                    }
                    if self.ask.step == Step::FaceOff {
                        return self.update(Msg::FaceForget);
                    }
                    if self.pass.is_empty() {
                        self.error = "Enter your folder password.".into();
                        return Task::none();
                    }
                    let paths = self.p.clone();
                    let pass = std::mem::take(&mut self.pass);
                    self.start_looking("Look at your infrared camera.", FaceCheck::Enable);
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
                        self.error = "Enter your folder password.".into();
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
                    if self.pass.is_empty() && self.has_encrypted_folders() {
                        self.error = "Enter your folder password.".into();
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
                        || self.again.is_empty()
                    {
                        self.error = "Fill in all three first.".into();
                        return Task::none();
                    }
                    if self.pass != self.again {
                        self.error = "The two new passwords aren't the same.".into();
                        return Task::none();
                    }
                    self.busy = true;
                    self.error.clear();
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
                    // Not in the vault yet, so asked of the system itself.
                    let users = sauron::browsers::users_of(std::path::Path::new("/proc"), &target);
                    let names = super::super::view::ask::once(users.iter().filter_map(|pid| {
                        let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
                        Some(name.trim().to_string())
                    }));
                    if !names.is_empty() {
                        let has = if names.len() == 1 {
                            "it has"
                        } else {
                            "they have"
                        };
                        self.error = format!(
                            "Close {} first: {has} files open in this folder.",
                            super::super::view::ask::list(&names)
                        );
                        return Task::none();
                    }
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
                    if self.pass.is_empty() {
                        self.error = "Enter your folder password.".into();
                        return Task::none();
                    }
                    self.busy = true;
                    if self.unlock_pending_how.is_none() {
                        self.unlock_pending_how = Some(UnlockHow::Password);
                    }
                    self.error.clear();
                    let pass = std::mem::take(&mut self.pass);
                    self.pending_grace_pass = Some(Zeroizing::new((*pass).clone()));
                    return self.start_unlock(mode, pass);
                }
            }
            Msg::Done(result) => {
                self.busy = false;
                self.locking.clear();
                // Before its method is taken: each folder it opened keeps it.
                self.refresh_vault();
                self.read_face_change();
                if matches!(&result, Err(e) if e == vault::face::FACE_CHANGED)
                    && matches!(self.modal, Some(Modal::Pass(_)))
                    && !self.face_stopping
                {
                    // The popup says it itself. With something open, the
                    // warning still follows: it offers to lock that.
                    self.face_told = !self.something_open();
                    self.face_notified |= self.focused && !self.hidden;
                }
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
                self.sync_launchers();
                let measure = self.refresh_browsers();
                match result {
                    Ok(outcome) => {
                        self.commit_pending_grace();
                        // Only the question that asked for it gets the tick.
                        if outcome.decrypted && matches!(self.modal, Some(Modal::Pass(_))) {
                            self.ask.worked = Some("");
                        }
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
                            format!("{name} is open.")
                        } else if outcome.decrypted {
                            "Your folders are open.".into()
                        } else if outcome.encrypted {
                            "Everything is locked.".into()
                        } else {
                            "Done.".into()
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
                        if outcome.decrypted && outcome.warnings.is_empty() {
                            self.face_opened(seen, opened_item);
                        }
                        return Task::batch([measure, share_accept]);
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
                            // password session) so "Delete them…" is one click away.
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
                                self.pending_browser = None;
                            }
                            let alone = self.modal.is_none();
                            if alone {
                                self.notice = e.clone();
                                self.clear_pass_grace();
                                // What waited for this job to end shows now.
                                self.next();
                            }
                            self.log("vault_error", &e);
                            // Never on a popup that isn't about it.
                            if !alone || self.modal.is_none() {
                                self.error = e;
                                self.halo_failed();
                            }
                        }
                    }
                }
                return measure;
            }
            _ => unreachable!(),
        }
        Task::none()
    }

    /// Unlock everything, or only the item asked for, with `pass`.
    fn start_unlock(&mut self, mode: Mode, pass: Zeroizing<String>) -> Task<Msg> {
        let p = self.p.clone();
        let dirs = self.c.encrypt_dirs.clone();
        let audit = self.audit.clone();
        let only = self
            .unlock_only
            .as_ref()
            .map(|(_, folders)| folders.clone());
        Task::perform(
            off_runtime_result("unlock", move || match only {
                Some(only) => vault::unlock_only(&p, &only, pass, Some(&audit)),
                None => vault::execute_with(&p, mode, &dirs, pass, Some(&audit), false),
            }),
            Msg::Done,
        )
    }

    /// Removing encryption stopped halfway: which items are done, by name,
    /// with `left` still encrypted.
    fn name_restored(&mut self, left: &[String]) {
        let done = self.ask.items.iter().filter(|name| !left.contains(name));
        self.ask.restored = done.cloned().collect();
    }

    /// Its damaged files were left out and that folder is back to normal:
    /// what stopped after it is about the others.
    fn forget_damage_done(&mut self) {
        let done = |d: &vault::DamagedFiles| !vault::managed(&self.p, &d.folder);
        if self.remove_damaged.as_ref().is_some_and(done) {
            self.remove_damaged = None;
        }
    }

    /// Close the open question to go straight on with what it was about:
    /// what waited behind it (an alert, another question) isn't shown yet,
    /// and still is once that's done.
    fn close_question(&mut self) {
        let waiting = std::mem::take(&mut self.pending);
        let ask = self.pending_lock_ask.take();
        let setup = std::mem::take(&mut self.setup_pending);
        self.next();
        self.setup_pending = setup;
        self.pending = waiting;
        self.pending_lock_ask = ask;
    }

    /// Nothing is in the way of "Lock everything" any more.
    fn lock_all_now(&mut self) -> Task<Msg> {
        self.close_question();
        let task = self.update(Msg::LockAll);
        if !self.busy && self.modal.is_none() {
            self.next();
        }
        task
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
            self.set_in_use_error(&busy);
            return Task::none();
        }
        if self.pass.is_empty() {
            self.error = "Enter your folder password.".into();
            return Task::none();
        }
        if self.ask.items.is_empty() {
            self.ask.items =
                super::super::view::ask::once(folders.iter().map(|f| self.folder_display_name(f)));
            self.ask.had_phone = self.phone_enrolled;
        }
        let paths = self.p.clone();
        let pass = std::mem::take(&mut self.pass);
        self.busy = true;
        self.close_pids.clear();
        self.error.clear();
        self.ask.note.clear();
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
        let busy = vault::in_use(&self.p).unwrap_or_default();
        if !busy.is_empty() {
            self.set_in_use_error(&busy);
            return Task::none();
        }
        if self.pass.is_empty() {
            self.error = "Enter your folder password.".into();
            return Task::none();
        }
        if self.ask.items.is_empty() {
            let items = self.protected_items().into_iter();
            self.ask.items = items.map(|(_, name, _)| name).collect();
            self.ask.had_phone = self.phone_enrolled;
        }
        self.busy = true;
        self.close_pids.clear();
        self.error.clear();
        self.ask.note.clear();
        self.removing_all = vault::registered_folders(&self.p).unwrap_or_default();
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
