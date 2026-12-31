//! Protected browsers and the browser-protection setup (Guide).

use super::super::vault_state::browser_title;
use super::super::{
    notify, off_runtime, off_runtime_result, running_browsers, App, Guide, Modal, Msg,
};
use super::PASS_FIELD;
use iced::Task;
use sauron::vault::{self, Mode};
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How long browsers asked to close have before they can be asked again: one
/// may be waiting for an answer about its tabs.
const CLOSING: Duration = Duration::from_secs(6);

impl App {
    /// Adds a folder to the setup, or first asks about it when encrypting
    /// it could hide apps or break tools while it's locked.
    fn guide_add(&mut self, folder: PathBuf) {
        let warnings = vault::path_warnings(&self.p, &folder);
        if warnings.is_empty() {
            self.guide_folders.push(folder);
        } else {
            self.open(Modal::WarnAddFolder(folder, warnings));
        }
    }

    /// The guided setup: what to protect, then a password. Folders and
    /// browsers already on the list but not encrypted yet come chosen.
    pub(in crate::app) fn open_guide(&mut self, picked: Option<&'static str>) {
        self.refresh_vault();
        self.guide_picked = picked.into_iter().collect();
        self.guide_folders.clear();
        let home = self.p.home_dir.clone();
        let mut waiting = self.c.encrypt_dirs.clone();
        for left in self.unfinished.iter().filter(|left| left.here) {
            let Some(dir) = left.folder.clone() else {
                continue;
            };
            // Deleted since, looking empty: its files go back there.
            let _ = std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&dir);
            if !waiting.contains(&dir) {
                waiting.push(dir);
            }
        }
        for dir in waiting {
            if vault::managed(&self.p, &dir) {
                continue;
            }
            match sauron::browsers::BROWSERS
                .iter()
                .find(|b| b.profile_dir(&home) == dir)
            {
                Some(b) => {
                    self.guide_picked.insert(b.id);
                }
                None => self.guide_folders.push(dir),
            }
        }
        self.guide_plan = None;
        self.guide_notes.clear();
        // The explanation the first time; once the setup was finished,
        // straight to choosing.
        self.open(Modal::BrowserSetup(if self.c.browser_intro_seen {
            Guide::Choose
        } else {
            Guide::Intro
        }));
    }

    /// The question to ask before opening `browser` when its Chromium lock
    /// names another computer, where it may still be open: removing that
    /// lock is the person's choice, never automatic.
    pub(in crate::app) fn lock_prompt(
        &self,
        browser: &sauron::browsers::Browser,
        args: &[String],
    ) -> Option<Modal> {
        let host = browser.locked_elsewhere(&self.p.home_dir)?;
        Some(Modal::BrowserLockedElsewhere(
            browser.id.to_owned(),
            args.to_vec(),
            host,
        ))
    }

    /// Ask the question of [`App::lock_prompt`] now, or once the popup on
    /// screen closes: it never replaces one (an alert, an update prompt, a
    /// phone unlock running in it). The same question already on screen is
    /// simply asked again in its place, so a second launcher click never
    /// queues a copy that comes back after it's answered.
    pub(in crate::app) fn ask_about_lock(&mut self, ask: Modal) {
        if matches!(self.modal, None | Some(Modal::BrowserLockedElsewhere(..))) {
            // Asked now: a copy waiting for this browser is no longer needed.
            if same_browser(self.pending_lock_ask.as_ref(), &ask) {
                self.pending_lock_ask = None;
            }
            self.open(ask);
        } else {
            self.pending_lock_ask = Some(ask);
        }
    }

    /// The waiting question, asked again from scratch: dropped when its lock
    /// no longer names another computer (removed, or the browser closed
    /// there), so a question never shows long after it stopped being true.
    pub(in crate::app) fn still_locked_elsewhere(&self, ask: Modal) -> Option<Modal> {
        let Modal::BrowserLockedElsewhere(id, args, _) = ask else {
            return None;
        };
        let browser = sauron::browsers::BROWSERS.iter().find(|b| b.id == id)?;
        self.lock_prompt(browser, &args)
    }

    /// Nothing is encrypted yet, or folders on the list still wait to be:
    /// protecting them goes through the guided setup.
    pub(in crate::app) fn vault_setup_needed(&self) -> bool {
        self.c.encrypt_dirs.is_empty()
            || self
                .c
                .encrypt_dirs
                .iter()
                .any(|d| !vault::managed(&self.p, d))
    }

    /// After every message: a browser asked for while Sauron was busy is
    /// asked for again, once nothing runs and no popup is on screen.
    pub(super) fn open_waiting_browser(&mut self) -> Option<Task<Msg>> {
        if self.busy || self.modal.is_some() {
            return None;
        }
        let (id, args) = self.waiting_browser.pop_front()?;
        Some(self.update(Msg::OpenBrowser(id, args)))
    }

    pub(super) fn handle_browsers(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::GuideAddTyped => {
                if self.busy || self.dir.trim().is_empty() {
                    return Task::none();
                }
                let mut taken = self.c.encrypt_dirs.clone();
                taken.extend(self.guide_profiles());
                taken.extend(self.guide_folders.iter().cloned());
                match vault::add_path(&self.p, &self.dir, &taken) {
                    Ok(folder) => {
                        self.dir.clear();
                        self.dir_error.clear();
                        self.error.clear();
                        self.guide_add(folder);
                    }
                    Err(e) => self.error = e,
                }
            }
            Msg::ConfirmAddFolder(folder) => {
                if !self.guide_folders.contains(&folder) {
                    self.guide_folders.push(folder);
                }
                self.open(Modal::BrowserSetup(Guide::Choose));
            }
            Msg::SkipAddFolder => self.open(Modal::BrowserSetup(Guide::Choose)),
            Msg::OpenBrowser(id, args) => {
                let Some(browser) = sauron::browsers::BROWSERS.iter().find(|b| b.id == id) else {
                    return Task::none();
                };
                self.refresh_vault();
                // Its data: the whole profile, or parts of it encrypted by hand.
                let folders = match vault::browser_folders(&self.p, browser) {
                    Ok(folders) => folders,
                    Err(e) => {
                        self.notice = format!(
                            "{} wasn't opened: your encrypted folders can't be read ({e}).",
                            browser.name
                        );
                        return Task::none();
                    }
                };
                // Its data is being locked, or the vault is busy with
                // something else: opened once that ends (see
                // `App::open_waiting_browser`).
                if self.busy {
                    let asked = (id, args);
                    // Clicked twice: its unlock already runs, once is enough.
                    if self.unlock_only.is_some() && self.pending_browser.as_ref() == Some(&asked) {
                        self.focused = true;
                        return crate::app::show_window();
                    }
                    self.notice = if self.locking.iter().any(|f| folders.contains(f)) {
                        format!("{} opens once its data is locked.", browser.name)
                    } else {
                        format!(
                            "{} opens once Sauron has finished what it's doing.",
                            browser.name
                        )
                    };
                    // One request for each browser, the newest.
                    self.waiting_browser.retain(|(id, _)| *id != asked.0);
                    self.waiting_browser.push_back(asked);
                    self.focused = true;
                    return crate::app::show_window();
                }
                // Its encrypted data was deleted: it can't start on the closed
                // folder that's left, so offer to start fresh.
                let orphans = self.orphans(&vault::browser_folders_in(
                    &self.c.encrypt_dirs,
                    &self.p.home_dir,
                    browser,
                ));
                if !orphans.is_empty() {
                    self.open(Modal::StartFresh(
                        browser_title(browser).to_string(),
                        orphans,
                    ));
                    self.focused = true;
                    return crate::app::show_window();
                }
                if folders.iter().all(|f| self.open_dirs.contains(f)) {
                    if let Some(ask) = self.lock_prompt(browser, &args) {
                        self.ask_about_lock(ask);
                        self.focused = true;
                        return crate::app::show_window();
                    }
                    if let Err(e) = browser.launch(&self.p.home_dir, &args) {
                        self.notice = e;
                    }
                    return Task::none();
                }
                // Locked: unlock only this browser's folders first, then it opens by itself.
                self.pending_browser = Some((id, args));
                self.focused = true;
                let title = browser_title(browser);
                let task = self.unlock_scoped(title.to_string(), folders, Msg::Open(Mode::Decrypt));
                return Task::batch([crate::app::show_window(), task]);
            }
            Msg::OpenBrowserAnyway(id, args) => {
                let Some(browser) = sauron::browsers::BROWSERS.iter().find(|b| b.id == id) else {
                    return Task::none();
                };
                self.refresh_vault();
                // Only with its profile open: the lock is inside it.
                let open = vault::browser_folders(&self.p, browser)
                    .is_ok_and(|folders| folders.iter().all(|f| self.open_dirs.contains(f)));
                if open {
                    browser.remove_lock_elsewhere(&self.p.home_dir);
                }
                self.next();
                return self.update(Msg::OpenBrowser(id, args));
            }
            Msg::CloseUsers => {
                let pids = std::mem::take(&mut self.close_pids);
                sauron::browsers::close(&pids);
                self.error.clear();
                self.ask.note = if pids.len() == 1 {
                    "Closing it… Try again in a moment.".into()
                } else {
                    "Closing them… Try again in a moment.".into()
                };
            }
            Msg::BrowserClosed(path) => {
                self.browsers_to_lock.remove(&path);
                if !self.open_dirs.contains(&path) {
                    return Task::none();
                }
                // Busy with something else: try again shortly, never drop it.
                // An update waits for it too: the new copy wouldn't know this
                // browser was ever open.
                if self.busy || self.update_door.taken() {
                    self.browsers_to_lock.insert(path.clone());
                    return Task::perform(tokio::time::sleep(Duration::from_secs(2)), move |_| {
                        Msg::BrowserClosed(path.clone())
                    });
                }
                // Busy while it locks: opening the browser again, or another
                // vault action, waits rather than races its cache cleanup.
                self.busy = true;
                self.locking = vec![path.clone()];
                let paths = self.p.clone();
                let folder = path.clone();
                return Task::perform(
                    off_runtime_result("lock browser", move || vault::lock_folder(&paths, &folder)),
                    move |result| Msg::BrowserLocked(path.clone(), result),
                );
            }
            // Opened again before it was locked: it stays open, and is
            // locked when it closes next.
            Msg::BrowserLocked(path, Err(e))
                if e == vault::STILL_OPEN
                    || vault::is_busy_error(&e)
                        && !self.users_in(std::slice::from_ref(&path)).is_empty() =>
            {
                self.busy = false;
                self.locking.clear();
                self.refresh_vault();
            }
            Msg::BrowserLocked(path, result) => {
                self.busy = false;
                self.locking.clear();
                self.refresh_vault();
                let name = sauron::browsers::for_profile(&self.p.home_dir, &path)
                    .map_or("The browser", |b| b.name);
                let note = match &result {
                    Ok(()) => {
                        format!("{name} closed, so its data is locked again and its cache cleared.")
                    }
                    Err(e) => format!("{name} closed, but its data couldn't be locked: {e}"),
                };
                self.entry(note.clone());
                self.log("browser_locked", &note);
                // Left unlocked: say so where it's seen, with a way to retry,
                // and on the desktop when Sauron's window isn't in front.
                if let Err(e) = result {
                    self.say(
                        false,
                        format!("{name} closed, but its data couldn't be locked"),
                        format!("{e} It stays unlocked until it's locked."),
                        Some(Msg::LockItem(name.to_string(), vec![path])),
                    );
                    if !self.focused {
                        return notify(vec![format!(
                            "{name} closed, but its data couldn't be locked. Open Sauron's Vault to try again."
                        )]);
                    }
                }
            }
            Msg::ProtectBrowser(id) => return self.update(Msg::BrowserGuide(Some(id))),
            Msg::BrowsersMeasured(found) => self.browsers = found,
            Msg::BrowserGuide(picked) => {
                let measure = self.refresh_browsers();
                self.open_guide(picked);
                // Setting up: bring gocryptfs up to date while they choose.
                let helper = self.auto_update_gocryptfs();
                return Task::batch([measure, helper]);
            }
            Msg::GuideChooseFolder => {
                if self.choosing_folder || self.busy {
                    return Task::none();
                }
                self.choosing_folder = true;
                self.error.clear();
                let home = self.p.home_dir.clone();
                return Task::perform(
                    off_runtime_result("folder picker", move || {
                        crate::picker::choose_folder(&home)
                    }),
                    Msg::GuideFolderChosen,
                );
            }
            Msg::GuideFolderChosen(result) => {
                self.choosing_folder = false;
                // Its window is the system's: the setup may have gone on, or
                // closed, without it.
                if self.busy || !matches!(self.modal, Some(Modal::BrowserSetup(Guide::Choose))) {
                    return Task::none();
                }
                match result {
                    // Checked as any added folder is, against everything chosen so far.
                    Ok(Some(path)) => {
                        let mut taken = self.c.encrypt_dirs.clone();
                        taken.extend(self.guide_profiles());
                        taken.extend(self.guide_folders.iter().cloned());
                        match vault::add_path(&self.p, &path, &taken) {
                            Ok(folder) => self.guide_add(folder),
                            Err(e) => self.error = e,
                        }
                    }
                    Ok(None) => (),
                    Err(e) => self.error = e,
                }
            }
            Msg::GuideDropFolder(i) => {
                if i < self.guide_folders.len() {
                    self.guide_folders.remove(i);
                }
            }
            Msg::GuidePick(id, on) => {
                self.flipped = Some((id.to_string(), Instant::now()));
                if on {
                    self.guide_picked.insert(id);
                } else {
                    self.guide_picked.remove(id);
                }
            }
            Msg::GuideChecked(plan, open) => {
                if matches!(self.modal, Some(Modal::BrowserSetup(Guide::Check))) {
                    self.guide_plan = Some(plan);
                    self.guide_open = open;
                }
            }
            Msg::GuideRecheck => return self.guide_recheck(),
            Msg::GuideRunning(open) => {
                self.guide_open = open;
                let closed = self.guide_open.is_empty() && self.error.starts_with("Clos");
                let gave_up = self.error.starts_with("Closing")
                    && self.guide_closing.is_none_or(|at| at.elapsed() >= CLOSING);
                if closed || gave_up {
                    self.error.clear();
                }
            }
            Msg::GuideCloseBrowsers => {
                // Looked up again now, so only the browsers running at this
                // moment are asked to close.
                let picked: Vec<_> = self.guide_browsers().collect();
                for (_, pids) in running_browsers(&self.p.home_dir, &picked) {
                    sauron::browsers::close(&pids);
                }
                self.error = "Closing them…".into();
                self.guide_closing = Some(Instant::now());
                return self.guide_recheck();
            }
            Msg::GuideBack => {
                if let Some(Modal::BrowserSetup(step)) = self.modal {
                    let back = match step {
                        Guide::Choose => Guide::Intro,
                        Guide::Check => Guide::Choose,
                        Guide::Password => Guide::Check,
                        other => other,
                    };
                    self.error.clear();
                    self.modal = Some(Modal::BrowserSetup(back));
                }
            }
            Msg::GuideNext => {
                let Some(Modal::BrowserSetup(step)) = self.modal else {
                    return Task::none();
                };
                // Whatever the folder chooser is still asked for counts too.
                if self.busy || (step == Guide::Choose && self.choosing_folder) {
                    return Task::none();
                }
                self.error.clear();
                let next = match step {
                    Guide::Intro => Guide::Choose,
                    Guide::Choose => {
                        if self.guide_picked.is_empty() && self.guide_folders.is_empty() {
                            return Task::none();
                        }
                        // Sizing folders and looking through running
                        // programs takes a while: in the background.
                        self.guide_plan = None;
                        self.guide_open.clear();
                        self.modal = Some(Modal::BrowserSetup(Guide::Check));
                        let (p, targets) = (self.p.clone(), self.guide_targets());
                        let picked: Vec<_> = self.guide_browsers().collect();
                        return Task::perform(
                            off_runtime("setup check", move || {
                                let open = running_browsers(&p.home_dir, &picked);
                                (vault::space_plan(&p, &targets, false), open)
                            }),
                            |checked| match checked {
                                Ok((plan, open)) => Msg::GuideChecked(plan, open),
                                Err(e) => Msg::GuideChecked(Err(e), Vec::new()),
                            },
                        );
                    }
                    Guide::Check => {
                        // No backup possible: only a typed DELETE goes on.
                        let no_backup =
                            matches!(&self.guide_plan, Some(Err(e)) if e == vault::NO_BACKUP);
                        if no_backup && self.erase_confirm.trim() != "DELETE" {
                            self.error = "Type DELETE to go on without a backup.".into();
                            return Task::none();
                        }
                        if self.guide_plan.is_none()
                            || matches!(&self.guide_plan, Some(Err(e)) if !no_backup || e.is_empty())
                        {
                            return Task::none();
                        }
                        if !self.guide_open.is_empty() {
                            // Its button closes them instead.
                            return Task::none();
                        }
                        if self.has_encrypted_folders() {
                            if let Some(cached) = self.cached_pass() {
                                return self.guide_run_with_pass(cached);
                            }
                        }
                        Guide::Password
                    }
                    Guide::Password => return self.guide_run(),
                    Guide::Working | Guide::Done => return Task::none(),
                };
                self.modal = Some(Modal::BrowserSetup(next));
                if next == Guide::Password {
                    return iced::widget::operation::focus(PASS_FIELD);
                }
            }
            Msg::GuideDone(result) => {
                self.busy = false;
                // Whatever got encrypted, even part way, is in the list now.
                let mut added = false;
                for folder in vault::registered_folders(&self.p).unwrap_or_default() {
                    if !self.c.encrypt_dirs.contains(&folder) {
                        self.c.encrypt_dirs.push(folder);
                        added = true;
                    }
                }
                if added {
                    self.save();
                }
                self.refresh_vault();
                self.sync_launchers();
                let measure = self.refresh_browsers();
                match result {
                    Ok(outcome) => {
                        self.commit_pending_grace();
                        if !outcome.warnings.is_empty() {
                            self.notice = outcome.warnings.join(" | ");
                        }
                        self.guide_notes = outcome.warnings;
                        let names = self.guide_names().join(" and ");
                        self.log("browsers_protected", &format!("Protected {names}."));
                        if !self.c.browser_intro_seen {
                            self.c.browser_intro_seen = true;
                            self.save();
                        }
                        self.modal = Some(Modal::BrowserSetup(Guide::Done));
                    }
                    Err(e) => {
                        self.clear_pending_grace();
                        self.log("vault_error", &e);
                        self.error = e;
                        self.modal = Some(Modal::BrowserSetup(Guide::Password));
                    }
                }
                return measure;
            }
            Msg::BackupReminder => {
                let due = self
                    .backup_reminded
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(24 * 3600));
                let backups = self.c.encrypt_dirs.iter().filter_map(|dir| {
                    vault::retained_backup(&self.p, dir)
                        .filter(|_| !self.is_unfinished(dir))
                        .map(|b| vault::backup_reminder(dir, &b))
                });
                let unfinished = self.unfinished.iter().map(vault::Unfinished::says);
                let notes: Vec<String> = unfinished.chain(backups).collect();
                if due && !notes.is_empty() {
                    self.backup_reminded = Some(Instant::now());
                    for note in &notes {
                        self.entry(note.clone());
                    }
                    return notify(notes);
                }
            }
            _ => unreachable!(),
        }
        Task::none()
    }
}

/// Both are the lock question for the same browser.
fn same_browser(waiting: Option<&Modal>, ask: &Modal) -> bool {
    match (waiting, ask) {
        (Some(Modal::BrowserLockedElsewhere(a, ..)), Modal::BrowserLockedElsewhere(b, ..)) => {
            a == b
        }
        _ => false,
    }
}
