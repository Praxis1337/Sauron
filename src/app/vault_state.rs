//! Vault state as the app sees it: reading it from disk, the item and
//! folder labels, scoped unlocks, the "in use" checks and the banner.

use super::{helpers::Worker, App, Modal, Msg, VaultPick, VaultState};
use iced::Task;
use sauron::{
    cli::Tab,
    vault::{self, Mode},
};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// How often the "in use" sheet looks again at what keeps an item open.
pub(super) const LOCK_BUSY_RECHECK: Duration = Duration::from_millis(700);
/// How long programs asked to close get before the sheet says they didn't.
pub(super) const LOCK_BUSY_WAIT: Duration = Duration::from_secs(15);

/// The thread that reads the vault's state in the background, every few
/// seconds. One reading at a time (`App::vault_reading`), so one thread.
static VAULT_READER: Worker = Worker::new();

/// A browser's name as Sauron shows it.
pub(super) fn browser_title(b: &sauron::browsers::Browser) -> &'static str {
    if b.id == "zen" {
        "Zen"
    } else {
        b.name
    }
}

/// Whether the browser itself runs, among the programs using its data
/// (pid, name): not only a terminal or a backup reading its folder.
pub(super) fn browser_itself(b: &sauron::browsers::Browser, users: &[(u32, String)]) -> bool {
    users.iter().any(|(_, name)| browser_own(b, name))
}

/// Whether the program `name`, using the browser's data, is the browser or
/// one of its parts.
pub(super) fn browser_own(b: &sauron::browsers::Browser, name: &str) -> bool {
    /// What browsers' own processes are called when it isn't their name.
    const PARTS: &[&str] = &[
        "web content",
        "isolated web",
        "isolated servic",
        "webextensions",
        "privileged cont",
        "socket process",
        "rdd process",
        "utility process",
        "forkserver",
        "geckomain",
        "mainthread",
        "file:// content",
        "crashhelper",
        "chrome_crashpad",
    ];
    let names: &[&str] = match b.id {
        "edge" => &["edge"],
        "chromium" => &["chromium", "chrome"],
        id => &[id],
    };
    let name = name.to_lowercase();
    names.iter().any(|n| name.contains(n)) || PARTS.iter().any(|p| name.starts_with(p))
}

/// A folder's own name, or its whole path when it has none (like `/`).
pub(super) fn path_label(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

impl App {
    /// Read the vault's state now, after something changed it.
    pub(super) fn refresh_vault(&mut self) {
        // A reading still on its way is older than this one.
        self.vault_reads = self.vault_reads.wrapping_add(1);
        let state = read_vault(&self.p, &self.c.encrypt_dirs, !self.busy);
        self.apply_vault(state);
    }
    /// The same, every few seconds, away from the window: a slow home
    /// folder or a stuck mount never freezes Sauron.
    pub(super) fn refresh_vault_in_background(&mut self) -> Task<Msg> {
        if self.vault_reading {
            return Task::none();
        }
        self.vault_reading = true;
        let (paths, dirs, heal) = (self.p.clone(), self.c.encrypt_dirs.clone(), !self.busy);
        let read = self.vault_reads;
        Task::perform(
            VAULT_READER.run(move || read_vault(&paths, &dirs, heal)),
            move |state| Msg::VaultRead(read, state.ok().map(Box::new)),
        )
    }
    /// A background reading came back; kept unless a newer one was made.
    pub(super) fn vault_read(&mut self, read: u64, state: Option<Box<VaultState>>) {
        self.vault_reading = false;
        if let Some(state) = state.filter(|_| read == self.vault_reads) {
            self.apply_vault(*state);
        }
    }
    /// Recreate protected folders that were deleted while locked, and say so.
    fn apply_vault(&mut self, state: VaultState) {
        for path in state.healed {
            let detail = format!(
                "{} was deleted while locked, so Sauron put it back. Your encrypted files are safe; unlock to open them.",
                path.display()
            );
            self.entry(detail.clone());
            self.log("folder_restored", &detail);
            self.notice = detail;
        }
        self.count = state.count;
        self.legacy_vault = state.legacy;
        self.phone_enrolled = state.phone;
        // Not readable just now: they're as they were.
        if let Some(open) = state.open_dirs {
            let shown = |f: &Path| self.shows_open(f);
            let now_open = |f: &Path| open.contains(f) || state.moved_open.contains(f);
            let known = self.open_dirs.iter().chain(&self.moved_open);
            let changed = super::glow::differences(
                shown,
                now_open,
                known.chain(&open).chain(&state.moved_open),
            );
            self.vault_lights.changed(changed, Instant::now());
            for f in open.difference(&self.open_dirs) {
                // Opened outside this window: how isn't known.
                match self.unlock_pending_how {
                    Some(how) => self.opened_how.insert(f.clone(), how),
                    None => self.opened_how.remove(f),
                };
            }
            self.open_dirs = open;
            self.moved_open = state.moved_open;
        }
        self.in_plain = state.in_plain;
        sauron::updates::unlocked_now(&self.open_dirs);
        if let Some(unfinished) = state.unfinished {
            self.unfinished = unfinished;
        }
        // One whose encryption didn't finish says where it is itself.
        let backups = state.backups.into_iter();
        self.backups = backups
            .filter(|(dir, _)| !self.is_unfinished(dir))
            .collect();
    }
    /// Whether `dir` was moved to the local disk and never encrypted.
    pub(super) fn is_unfinished(&self, dir: &Path) -> bool {
        self.unfinished
            .iter()
            .any(|left| left.folder.as_deref() == Some(dir))
    }
    /// Whether any folder is open, so there's something to lock: at its own
    /// path, or moved away while open.
    pub(crate) fn something_open(&self) -> bool {
        self.open_count() > 0
    }
    pub(crate) fn open_count(&self) -> usize {
        self.open_dirs.union(&self.moved_open).count()
    }
    /// Whether a folder shows as open. To use its files, ask `open_dirs`: one
    /// moved away isn't at its path.
    pub(crate) fn shows_open(&self, dir: &Path) -> bool {
        self.open_dirs.contains(dir) || self.moved_open.contains(dir)
    }
    /// Why the files of any of `folders` can be read though none is open:
    /// they aren't locked.
    pub(crate) fn plain_in(&self, folders: &[PathBuf]) -> Option<vault::Plain> {
        folders.iter().find_map(|f| self.in_plain.get(f).copied())
    }
    /// "1 not encrypted", while a folder of the vault is in plain sight.
    pub(super) fn vault_plain_label(&self) -> Option<String> {
        let n = self.in_plain.len();
        (n > 0).then(|| format!("{n} not encrypted"))
    }
    /// True when at least one encrypted folder exists (locked or unlocked),
    /// or when the vault state could not be read.
    pub(crate) fn has_encrypted_folders(&self) -> bool {
        self.count != Ok(0)
            || self.something_open()
            || self
                .c
                .encrypt_dirs
                .iter()
                .any(|d| vault::managed(&self.p, d))
    }
    /// Show the Vault page's banner: a success (fades) or a failure (stays,
    /// with "Try again" when `retry` is given).
    pub(super) fn say(
        &mut self,
        ok: bool,
        title: impl Into<String>,
        text: impl Into<String>,
        retry: Option<Msg>,
    ) {
        self.banner = Some(super::Banner {
            ok,
            title: title.into(),
            text: text.into(),
            retry,
            at: Instant::now(),
        });
    }
    /// The programs using any of `folders` (pid, name), each once.
    pub(super) fn users_in(&self, folders: &[PathBuf]) -> Vec<(u32, String)> {
        let mut users: Vec<(u32, String)> = vault::in_use_in(&self.p, folders)
            .unwrap_or_default()
            .into_iter()
            .flat_map(|(_, users)| users)
            .collect();
        users.sort();
        users.dedup_by_key(|(pid, _)| *pid);
        users
    }
    /// The "in use" sheet for an item that can't be locked yet. It looks
    /// again every moment, and locks the item as soon as nothing uses it.
    pub(super) fn open_lock_busy(
        &mut self,
        name: String,
        folders: Vec<PathBuf>,
        users: Vec<(u32, String)>,
    ) -> Task<Msg> {
        self.open(Modal::LockBusy(name, folders));
        self.lock_busy_users = users;
        self.watch_lock_busy()
    }
    /// The same for everything at once.
    pub(super) fn open_lock_all(&mut self, busy: Vec<(PathBuf, Vec<(u32, String)>)>) -> Task<Msg> {
        self.open(Modal::LockAll);
        self.ask.users = busy;
        self.watch_lock_busy()
    }
    fn watch_lock_busy(&mut self) -> Task<Msg> {
        self.lock_busy_closing = None;
        self.lock_busy_gen = self.lock_busy_gen.wrapping_add(1);
        let generation = self.lock_busy_gen;
        Task::perform(tokio::time::sleep(LOCK_BUSY_RECHECK), move |_| {
            Msg::LockBusyCheck(generation)
        })
    }
    /// The ways set up to unlock `folders`, the one to offer first at the
    /// front: what opened them last, else the phone, the face, and always the
    /// password.
    pub(super) fn unlock_ways(&self, folders: &[PathBuf]) -> Vec<super::UnlockHow> {
        let mut ways = Vec::new();
        if self.phone_enrolled {
            ways.push(super::UnlockHow::Phone);
        }
        if self.face_enrolled {
            ways.push(super::UnlockHow::Face);
        }
        ways.push(super::UnlockHow::Password);
        let last = folders.iter().find_map(|f| self.opened_how.get(f).copied());
        if let Some(at) = last
            .or(self.last_opened_how)
            .and_then(|last| ways.iter().position(|w| *w == last))
        {
            ways[..=at].rotate_right(1);
        }
        ways
    }
    /// Start an unlock scoped only to `folders`, reusing the 3-minute password
    /// session or opening the password sheet titled "Unlock <name>".
    pub(super) fn unlock_scoped(
        &mut self,
        name: String,
        folders: Vec<PathBuf>,
        next: Msg,
    ) -> Task<Msg> {
        // Set first: the 3-minute password session unlocks at once.
        self.unlock_only = Some((name, folders));
        self.unlock_item_starting = true;
        let task = self.update(next);
        self.unlock_item_starting = false;
        // Nothing started (phone or face not set up yet): forget it.
        if !self.busy && !matches!(self.modal, Some(Modal::Pass(m)) if m.decrypting()) {
            self.unlock_only = None;
        }
        task
    }
    /// Short human label for an encrypted folder (its browser name when it is
    /// a browser profile, otherwise its directory name).
    pub(super) fn folder_display_name(&self, path: &Path) -> String {
        sauron::browsers::for_profile(&self.p.home_dir, path)
            .map(|b| browser_title(b).to_string())
            .unwrap_or_else(|| path_label(path))
    }
    /// Away from the window: the desktop's keyring can take a while.
    #[cfg(not(test))]
    pub(super) fn forget_face_after_password_change(&mut self) -> Task<Msg> {
        // Settings looks whether it's on only once this is done.
        self.face_reading = true;
        let p = self.p.clone();
        Task::perform(
            super::off_runtime_result("forget the face password", move || {
                vault::face::forget_after_password_change(&p)
            }),
            Msg::FacePasswordForgotten,
        )
    }
    #[cfg(test)]
    pub(super) fn forget_face_after_password_change(&mut self) -> Task<Msg> {
        let done = self.face_forget_override.clone().unwrap_or(Ok(()));
        self.update(Msg::FacePasswordForgotten(done))
    }
    /// After a job on `folders`: something saved meanwhile (the window's
    /// size, say) wrote the ones it was done with back in the list.
    pub(super) fn unlist_unencrypted(&mut self, folders: &[PathBuf]) {
        let listed = self.c.encrypt_dirs.len();
        let p = &self.p;
        let done = |dir: &PathBuf| folders.contains(dir) && !vault::managed(p, dir);
        self.c.encrypt_dirs.retain(|dir| !done(dir));
        if self.c.encrypt_dirs.len() != listed {
            self.save();
        }
    }
    /// True when an active Share receive or outgoing send is using any folder in `folders`.
    pub(super) fn share_transfer_uses(&self, folders: &[PathBuf]) -> bool {
        // Where each one goes was settled when it was accepted.
        let receiving = self.share.transfers.iter().filter(|t| {
            use sauron::share::{TransferDirection, TransferState};
            t.direction == TransferDirection::Receive
                && matches!(
                    t.state,
                    TransferState::Connecting | TransferState::Active { .. }
                )
        });
        for t in receiving {
            let into = self.share.receiving_into.get(&t.id).cloned();
            let into = into.unwrap_or_else(|| self.share_effective_save_dir());
            if folders.iter().any(|f| into.starts_with(f)) {
                return true;
            }
        }
        self.share.has_active_send_in(folders)
    }
    /// Compact "X of N open" label for Home and Monitor when any vault folder is open.
    pub(super) fn vault_open_label(&self) -> Option<String> {
        let open = self.open_count();
        if open == 0 {
            return None;
        }
        let managed = self
            .c
            .encrypt_dirs
            .iter()
            .filter(|d| vault::managed(&self.p, d))
            .count();
        let total = self
            .count
            .as_ref()
            .ok()
            .map_or(managed, |locked| open + locked)
            .max(managed)
            .max(open);
        Some(format!("{open} of {total} open"))
    }
    pub(super) fn directory_setup(&mut self) {
        self.tab = Tab::Vault;
        if self.legacy_vault {
            self.open(Modal::Pass(Mode::Decrypt));
        } else if self.vault_setup_needed() {
            self.open_guide(None);
        } else {
            self.notice = "Your encrypted directories are already set up.".into();
        }
    }
    /// The folders among `dirs` whose encrypted data was deleted by hand.
    pub(super) fn orphans(&self, dirs: &[PathBuf]) -> Vec<PathBuf> {
        dirs.iter()
            .filter(|d| vault::orphaned(&self.p, d))
            .cloned()
            .collect()
    }
    /// Programs use folders that must be closed first: say which, and
    /// remember them for "Close it for me".
    pub(super) fn set_in_use_error(&mut self, busy: &[(PathBuf, Vec<(u32, String)>)]) {
        let names = self.in_use_names(busy);
        let browsers = busy.iter().all(|(folder, users)| {
            sauron::browsers::for_profile(&self.p.home_dir, folder)
                .is_some_and(|b| users.iter().all(|(_, name)| browser_own(b, name)))
        });
        let who = super::view::ask::list(&names);
        self.close_pids = busy
            .iter()
            .flat_map(|(_, users)| users.iter().map(|(pid, _)| *pid))
            .collect();
        self.error = match (browsers, names.len() == 1) {
            (true, true) => format!("Close {who} first: it's still open."),
            (true, false) => format!("Close {who} first: they're still open."),
            (false, true) => format!("Close {who} first, and save your work in it."),
            (false, false) => format!("Close {who} first, and save your work in them."),
        };
    }

    /// Protected browsers and standalone encrypted folders that can have their
    /// encryption removed independently.
    pub(super) fn protected_items(&self) -> Vec<(VaultPick, String, Vec<PathBuf>)> {
        let mut items = Vec::new();
        let mut covered = Vec::<PathBuf>::new();
        for b in sauron::browsers::BROWSERS {
            let measured = self.browsers.iter().find(|info| info.browser.id == b.id);
            let folders: Vec<PathBuf> = match measured {
                Some(info) if !info.folders.is_empty() => info.folders.clone(),
                _ => vault::browser_folders_in(&self.c.encrypt_dirs, &self.p.home_dir, b),
            }
            .into_iter()
            .filter(|d| vault::managed(&self.p, d))
            .collect();
            if !folders.is_empty() {
                let name = browser_title(b).to_string();
                covered.extend(folders.iter().cloned());
                items.push((VaultPick::Browser(b.id), name, folders));
            }
        }
        for dir in &self.c.encrypt_dirs {
            if !vault::managed(&self.p, dir)
                || covered.contains(dir)
                || sauron::browsers::for_profile(&self.p.home_dir, dir).is_some()
            {
                continue;
            }
            let name = path_label(dir);
            items.push((VaultPick::Folder(dir.clone()), name, vec![dir.clone()]));
        }
        items
    }

    /// Stable animation key for switches in the selective encryption-removal picker.
    pub(super) fn remove_flip_key(pick: &VaultPick) -> String {
        match pick {
            VaultPick::Browser(id) => format!("rm-b-{id}"),
            VaultPick::Folder(path) => format!("rm-f-{}", path.display()),
        }
    }
}

pub(super) fn moved_open(p: &sauron::config::AppPaths) -> std::collections::BTreeSet<PathBuf> {
    let moved = vault::open_elsewhere(p).into_iter();
    moved.map(|(folder, _)| folder).collect()
}

/// What the vault looks like on disk. `heal`: put back folders deleted
/// while locked, and close those left open to programs (never during
/// another vault job).
fn read_vault(p: &sauron::config::AppPaths, dirs: &[PathBuf], heal: bool) -> VaultState {
    if heal {
        vault::seal_left_open(p);
    }
    VaultState {
        healed: if heal {
            vault::heal_missing(p).unwrap_or_default()
        } else {
            Vec::new()
        },
        count: vault::count(p),
        legacy: vault::legacy_vault(p),
        phone: vault::phone::enrolled(p),
        open_dirs: vault::unlocked_dirs(p).ok(),
        moved_open: moved_open(p),
        in_plain: vault::in_plain_sight(p),
        backups: dirs
            .iter()
            .filter_map(|dir| vault::retained_backup(p, dir).map(|b| (dir.clone(), b)))
            .collect(),
        unfinished: heal.then(|| vault::unfinished_moves(p, dirs)),
    }
}

#[cfg(test)]
mod light_tests {
    use super::*;
    use crate::app::glow::Opened;

    fn state(app: &App, open: Option<&[&PathBuf]>) -> VaultState {
        VaultState {
            open_dirs: open.map(|o| o.iter().map(|p| (*p).clone()).collect()),
            moved_open: Default::default(),
            ..read_vault(&app.p, &[], false)
        }
    }

    #[test]
    fn a_row_lights_up_when_its_folder_really_opens_and_is_seen() {
        let home = std::env::temp_dir().join(format!("sg-vault-light-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let paths = sauron::config::AppPaths::from_home(home.clone());
        let (mut app, _) = App::new((paths, Default::default(), Tab::Vault));
        (app.welcome, app.modal, app.focused) = (None, None, true);
        app.system_calm = false;
        let (a, b) = (home.join("A"), home.join("B"));
        app.c.encrypt_dirs = vec![a.clone(), b.clone()];
        let now = Instant::now();
        let moving = |app: &App| app.vault_lights.moving(Instant::now());
        app.apply_vault(state(&app, Some(&[])));
        app.follow_vault_lights(now);
        assert!(!moving(&app), "nothing changed");
        // Opened under its sheet: once that's gone.
        app.modal = Some(Modal::Pass(Mode::Decrypt));
        app.apply_vault(state(&app, Some(&[&a])));
        app.follow_vault_lights(now);
        assert!(!moving(&app));
        app.modal = None;
        app.follow_vault_lights(Instant::now());
        assert!(moving(&app));
        let both = [a.clone(), b.clone()];
        assert_eq!(app.opened(&both), Opened::Some);
        assert_eq!(app.opened(&both[..1]), Opened::All);
        app.vault_lights.settle();
        // Not readable for a moment: as it was, and no light.
        app.apply_vault(state(&app, None));
        app.follow_vault_lights(Instant::now());
        assert!(app.shows_open(&a) && !moving(&app));
        // On another page it's dropped, not kept for later.
        app.tab = Tab::Home;
        app.apply_vault(state(&app, Some(&[])));
        app.follow_vault_lights(Instant::now());
        app.tab = Tab::Vault;
        app.follow_vault_lights(Instant::now());
        assert!(!app.shows_open(&a) && !moving(&app));
        std::fs::remove_dir_all(home).unwrap();
    }
}
