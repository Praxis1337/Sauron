//! The browser-protection setup (Guide): which browsers and folders it
//! covers, running it, and measuring the installed browsers.

use super::vault_state::path_label;
use super::{
    off_runtime, off_runtime_result, running_browsers, App, BrowserInfo, Guide, Modal, Msg,
};
use iced::Task;
use sauron::vault::{self, Mode};
use std::path::PathBuf;
use zeroize::{Zeroize, Zeroizing};

impl App {
    /// Protected browsers open through Sauron from the app menu (so a
    /// locked profile is unlocked first); the others open as installed.
    pub(super) fn sync_launchers(&self) {
        let Ok(program) = std::fs::read_link(super::SELF_EXE) else {
            return;
        };
        // Replaced on disk while running ("… (deleted)"): entries would
        // point at nothing.
        if !program.is_file() {
            return;
        }
        let home = &self.p.home_dir;
        // Unreadable: leave every entry as it is rather than unwrap one
        // whose browser is protected.
        let Ok(registered) = vault::registered_folders(&self.p) else {
            return;
        };
        sauron::browsers::sync_launchers(home, &program, |b| {
            !vault::browser_folders_in(&registered, home, b).is_empty()
        });
    }
    /// The chosen browsers' profile folders.
    pub(super) fn guide_profiles(&self) -> Vec<PathBuf> {
        self.guide_browsers()
            .map(|b| b.profile_dir(&self.p.home_dir))
            .collect()
    }
    /// Everything the setup will protect: the browsers' profiles and the
    /// folders chosen by hand.
    pub(super) fn guide_targets(&self) -> Vec<PathBuf> {
        let mut all = self.guide_profiles();
        all.extend(self.guide_folders.iter().cloned());
        all
    }
    pub(super) fn guide_browsers(
        &self,
    ) -> impl Iterator<Item = &'static sauron::browsers::Browser> + '_ {
        sauron::browsers::BROWSERS
            .iter()
            .filter(|b| self.guide_picked.contains(b.id))
    }
    pub(super) fn guide_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.guide_browsers().map(|b| b.name.to_string()).collect();
        names.extend(self.guide_folders.iter().map(|f| path_label(f)));
        names
    }
    /// Look for the chosen browsers running, in the background.
    pub(super) fn guide_recheck(&self) -> Task<Msg> {
        let home = self.p.home_dir.clone();
        let picked: Vec<_> = self.guide_browsers().collect();
        Task::perform(
            off_runtime("running browsers", move || running_browsers(&home, &picked)),
            |found| Msg::GuideRunning(found.unwrap_or_default()),
        )
    }
    /// Encrypt the chosen browsers (with any folders already set up), then
    /// open everything again with the same password, so the browsers work
    /// straight away.
    pub(super) fn guide_run(&mut self) -> Task<Msg> {
        let first_time = !self.has_encrypted_folders();
        if self.pass.is_empty() {
            self.error = "Enter your folder password.".into();
            return Task::none();
        }
        if first_time && self.pass != self.again {
            self.error = "The passwords don't match.".into();
            return Task::none();
        }
        let pass = std::mem::take(&mut self.pass);
        self.again.zeroize();
        self.guide_run_with_pass(pass)
    }

    pub(super) fn guide_run_with_pass(&mut self, pass: Zeroizing<String>) -> Task<Msg> {
        // Checked here, but added to the saved folder list only once they're
        // really encrypted (in GuideDone): a failed or cancelled setup leaves
        // nothing behind for a later Lock to encrypt.
        let mut targets: Vec<PathBuf> = Vec::new();
        for profile in self.guide_targets() {
            if self.c.encrypt_dirs.contains(&profile) {
                targets.push(profile);
                continue;
            }
            let mut taken = self.c.encrypt_dirs.clone();
            taken.extend(targets.iter().cloned());
            match vault::add_path(&self.p, &profile.to_string_lossy(), &taken) {
                Ok(path) => targets.push(path),
                Err(e) => {
                    self.error = e;
                    return Task::none();
                }
            }
        }
        let allow_no_backup = matches!(&self.guide_plan, Some(Err(e)) if e == vault::NO_BACKUP)
            && self.erase_confirm.trim() == "DELETE";
        // Only what the setup showed (and sized, and asked DELETE for), with
        // the folders already encrypted; never other folders waiting in the
        // list.
        let mut dirs = match vault::registered_folders(&self.p) {
            Ok(dirs) => dirs,
            Err(e) => {
                self.error = e;
                return Task::none();
            }
        };
        // Folders already encrypted: add the new ones beside them and open
        // only those, leaving the others as they are. Locking everything to
        // add one would fail on a folder in use, like an open browser's.
        let adding = !dirs.is_empty();
        let chosen = targets.clone();
        for target in targets {
            if !dirs.contains(&target) {
                dirs.push(target);
            }
        }
        let (p, audit) = (self.p.clone(), self.audit.clone());
        self.pending_grace_pass = Some(Zeroizing::new((*pass).clone()));
        self.busy = true;
        self.modal = Some(Modal::BrowserSetup(Guide::Working));
        self.ask.had_phone = self.phone_enrolled;
        Task::perform(
            off_runtime_result("browser setup", move || {
                if adding {
                    return vault::add_folders(&p, &chosen, pass, Some(&audit), allow_no_backup);
                }
                let again = Zeroizing::new(pass.to_string());
                let mut outcome = vault::execute_with(
                    &p,
                    Mode::Encrypt,
                    &dirs,
                    pass,
                    Some(&audit),
                    allow_no_backup,
                )?;
                let opened = vault::execute(&p, Mode::Decrypt, &[], again, Some(&audit))?;
                outcome.warnings.extend(opened.warnings);
                Ok(outcome)
            }),
            Msg::GuideDone,
        )
    }
    /// Work out the installed browsers in the background; the screen keeps
    /// showing the last result meanwhile.
    pub(super) fn refresh_browsers(&mut self) -> Task<Msg> {
        let p = self.p.clone();
        Task::perform(
            off_runtime("browsers", move || {
                let home = &p.home_dir;
                let registered = vault::registered_folders(&p)?;
                Ok::<Vec<BrowserInfo>, String>(
                    sauron::browsers::BROWSERS
                        .iter()
                        .filter(|b| b.installed(home))
                        .map(|browser| {
                            // A Chromium lock left here by a browser
                            // that's gone would stop it opening, launched
                            // by Sauron or not. One naming another
                            // computer stays: Sauron asks at launch.
                            browser.clear_stale_lock(home);
                            let profile = browser.profile_dir(home);
                            let folders = vault::browser_folders_in(&registered, home, browser);
                            BrowserInfo {
                                browser,
                                size: profile.is_dir().then(|| sauron::browsers::size(&profile)),
                                whole: vault::covers_profile(&folders, home, browser),
                                folders,
                                icon: browser.icon_file(home),
                            }
                        })
                        .collect(),
                )
            }),
            // The encrypted folder list unreadable: keep what's shown.
            |found| match found {
                Ok(Ok(list)) => Msg::BrowsersMeasured(list),
                _ => Msg::Nothing,
            },
        )
    }
}
