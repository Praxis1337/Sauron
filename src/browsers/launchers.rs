use super::{user_apps, Browser, BROWSERS, SYSTEM_APPS};
use std::{
    fs,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

/// Marks app menu entries Sauron wrote, so it only ever removes its own.
pub(super) const OURS: &str = "X-Sauron-Launcher=true";
const LEGACY_OURS: &str = "X-BeauCold-Launcher=true";

/// Whether `entry` was written by Sauron (or pre-rename BeauCold).
pub(super) fn is_ours(entry: &str) -> bool {
    has_line(entry, OURS) || has_line(entry, LEGACY_OURS)
}

/// An app menu entry's text: a plain file of reasonable size only (never a
/// pipe or device, which could block reading forever).
pub(super) fn read_entry(path: &Path) -> Option<String> {
    let m = fs::metadata(path).ok()?;
    if !m.is_file() || m.len() > 1 << 20 {
        return None;
    }
    fs::read_to_string(path).ok()
}

/// Whether `entry` has exactly `line` (a key Sauron added), not merely
/// the text somewhere, in a comment say.
pub(super) fn has_line(entry: &str, line: &str) -> bool {
    entry.lines().any(|l| l.trim_end() == line)
}

/// Whether `entry` was changed in place by Sauron or pre-rename BeauCold (for `id`, if given).
fn wrapped_for(entry: &str, id: Option<&str>) -> bool {
    entry.lines().any(|l| {
        l.strip_prefix(WRAPPED)
            .or_else(|| l.strip_prefix(LEGACY_WRAPPED))
            .is_some_and(|got| id.is_none_or(|id| got.trim_end() == id))
    })
}

/// Programs that only start another one (`env VAR=x browser`, `flatpak run
/// …`): too common to say which app an entry belongs to.
const LAUNCHERS: &[&str] = &[
    "env",
    "sh",
    "bash",
    "dash",
    "zsh",
    "flatpak",
    "snap",
    "gtk-launch",
    "xdg-open",
    "exec",
    "nice",
    "sudo",
    "pkexec",
];

/// Where a program named in an entry really is, to tell that two names mean
/// the same one: a bare name is looked up in the `PATH`, links are
/// followed. One leading to a program that starts many others (snap's all
/// do) keeps its own name.
fn real_program(program: &str) -> PathBuf {
    let path = if program.contains('/') {
        PathBuf::from(program)
    } else {
        std::env::var_os("PATH")
            .and_then(|dirs| {
                std::env::split_paths(&dirs)
                    .map(|dir| dir.join(program))
                    .find(|path| path.is_file())
            })
            .unwrap_or_else(|| program.into())
    };
    fs::canonicalize(&path)
        .ok()
        .filter(|real| {
            let name = real.file_name().and_then(|n| n.to_str());
            !name.is_some_and(|n| LAUNCHERS.contains(&n))
        })
        .unwrap_or_else(|| program.into())
}

/// An argument for an app menu entry's `Exec=` line. Only quoted when the
/// path contains whitespace or desktop-entry reserved characters, so GLib's
/// `GDesktopAppInfo.get_executable()` sees the plain path without literal
/// quotes.
fn exec_argument(text: &str) -> String {
    let needs_quotes = text.is_empty()
        || text.chars().any(|c| {
            matches!(
                c,
                ' ' | '\t'
                    | '\n'
                    | '"'
                    | '\''
                    | '\\'
                    | '>'
                    | '<'
                    | '~'
                    | '|'
                    | '&'
                    | ';'
                    | '$'
                    | '*'
                    | '?'
                    | '#'
                    | '('
                    | ')'
                    | '`'
            )
        });
    if !needs_quotes {
        return text.replace('%', "%%");
    }
    let quoted: String = text
        .chars()
        .flat_map(|c| {
            if matches!(c, '\\' | '"' | '$' | '`') {
                vec!['\\', c]
            } else {
                vec![c]
            }
        })
        .collect();
    format!("\"{}\"", quoted.replace('\\', "\\\\").replace('%', "%%"))
}

/// An `Exec=` value split into its program (as written, quotes included)
/// and the rest of its arguments.
pub(super) fn split_exec(command: &str) -> (&str, &str) {
    let command = command.trim_start();
    let end = if let Some(quoted) = command.strip_prefix('"') {
        let mut escaped = false;
        let mut end = command.len();
        for (i, c) in quoted.char_indices() {
            match c {
                '\\' if !escaped => escaped = true,
                '"' if !escaped => {
                    end = i + 2;
                    break;
                }
                _ => escaped = false,
            }
        }
        end
    } else {
        command.find(' ').unwrap_or(command.len())
    };
    (&command[..end], command[end..].trim_start())
}

/// An `Exec=` value going through BeauCold (`program`): it starts the
/// original program with the original arguments once the profile is open.
fn exec_through(command: &str, program: &Path, id: &str) -> String {
    let (original, rest) = split_exec(command);
    let rest = if rest.is_empty() {
        String::new()
    } else {
        format!(" {rest}")
    };
    format!(
        "{} --browser {id} --program {original}{rest}",
        exec_argument(&program.to_string_lossy())
    )
}

/// The browser's app menu entry, changed so opening it goes through
/// BeauCold (`program`), which unlocks the profile first when it's locked.
/// Every `Exec=` keeps its program and arguments; D-Bus activation, which
/// would skip `Exec=`, is turned off.
pub fn launcher_through(system_entry: &str, program: &Path, id: &str) -> String {
    let mut out = String::new();
    let mut marked = false;
    for line in system_entry.lines() {
        if line.starts_with("DBusActivatable=") {
            continue;
        }
        if let Some(command) = line.strip_prefix("Exec=") {
            out.push_str(&format!("Exec={}\n", exec_through(command, program, id)));
            continue;
        }
        out.push_str(line);
        out.push('\n');
        if line.trim() == "[Desktop Entry]" && !marked {
            out.push_str(OURS);
            out.push('\n');
            marked = true;
        }
    }
    out
}

/// Marks a person's own entry that Sauron changed, with the browser's id.
const WRAPPED: &str = "X-Sauron-Wrapped=";
const LEGACY_WRAPPED: &str = "X-BeauCold-Wrapped=";
/// The original `Exec=` (or `DBusActivatable=`) value, kept to put back.
const ORIGINAL_EXEC: &str = "X-Sauron-Original-Exec=";
const LEGACY_ORIGINAL_EXEC: &str = "X-BeauCold-Original-Exec=";
const ORIGINAL_DBUS: &str = "X-Sauron-Original-DBusActivatable=";
const LEGACY_ORIGINAL_DBUS: &str = "X-BeauCold-Original-DBusActivatable=";

/// The person's own app menu entry changed in place to go through
/// Sauron; the original lines are kept beside it, to put back later.
pub fn wrap_entry(entry: &str, program: &Path, id: &str) -> String {
    if wrapped_for(entry, None) {
        return entry.to_owned();
    }
    let mut out = String::new();
    let mut marked = false;
    for line in entry.lines() {
        if let Some(value) = line.strip_prefix("DBusActivatable=") {
            out.push_str(&format!("{ORIGINAL_DBUS}{value}\n"));
            continue;
        }
        if let Some(command) = line.strip_prefix("Exec=") {
            out.push_str(&format!("Exec={}\n", exec_through(command, program, id)));
            out.push_str(&format!("{ORIGINAL_EXEC}{command}\n"));
            continue;
        }
        out.push_str(line);
        out.push('\n');
        if line.trim() == "[Desktop Entry]" && !marked {
            out.push_str(&format!("{WRAPPED}{id}\n"));
            marked = true;
        }
    }
    out
}

/// An entry changed by [`wrap_entry`] (or pre-rename BeauCold), exactly as it was before.
pub fn unwrap_entry(entry: &str) -> String {
    let mut out = String::new();
    for group in split_groups(entry) {
        let had_original = group
            .iter()
            .any(|l| l.starts_with(ORIGINAL_EXEC) || l.starts_with(LEGACY_ORIGINAL_EXEC));
        for line in group {
            if line.starts_with(WRAPPED)
                || line.starts_with(LEGACY_WRAPPED)
                || (had_original && line.starts_with("Exec="))
            {
                continue;
            }
            if let Some(value) = line
                .strip_prefix(ORIGINAL_EXEC)
                .or_else(|| line.strip_prefix(LEGACY_ORIGINAL_EXEC))
            {
                out.push_str(&format!("Exec={value}\n"));
            } else if let Some(value) = line
                .strip_prefix(ORIGINAL_DBUS)
                .or_else(|| line.strip_prefix(LEGACY_ORIGINAL_DBUS))
            {
                out.push_str(&format!("DBusActivatable={value}\n"));
            } else {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    out
}

/// The lines of an entry, grouped by `[Section]`.
fn split_groups(entry: &str) -> Vec<Vec<&str>> {
    let mut groups: Vec<Vec<&str>> = vec![Vec::new()];
    for line in entry.lines() {
        if line.starts_with('[') && !groups.last().is_some_and(|g| g.is_empty()) {
            groups.push(Vec::new());
        }
        groups.last_mut().expect("one group").push(line);
    }
    groups
}

impl Browser {
    /// The program its app menu entry starts (the first word of `Exec=`,
    /// as it was before BeauCold changed it).
    pub fn program(&self, home: &Path) -> Option<String> {
        let entry = read_entry(&self.launcher(home)?)?;
        let entry = unwrap_entry(&entry);
        let command = entry.lines().find_map(|l| l.strip_prefix("Exec="))?;
        let (program, _) = split_exec(command);
        Some(program.trim_matches('"').to_owned())
    }

    /// Start the browser with `args`, on its own (it outlives BeauCold).
    /// `--program <path>` first names the program an entry started, when it
    /// isn't the browser's usual one (a wrapper script, a web app).
    /// The programs this browser's app menu entries start: the one
    /// installed for everyone, the person's own, and those BeauCold wrapped.
    /// `--program` may only name one of these.
    pub fn programs(&self, home: &Path) -> Vec<String> {
        let first_words = |entry: &str| -> Vec<String> {
            entry
                .lines()
                .filter_map(|l| l.strip_prefix("Exec="))
                .map(|command| split_exec(command).0.trim_matches('"').to_owned())
                .filter(|program| !program.is_empty())
                .collect()
        };
        let mut out = Vec::new();
        out.extend(
            self.system_launcher()
                .and_then(|p| read_entry(&p))
                .map(|e| first_words(&e))
                .unwrap_or_default(),
        );
        out.extend(
            self.launcher(home)
                .and_then(|p| read_entry(&p))
                .map(|e| first_words(&unwrap_entry(&e)))
                .unwrap_or_default(),
        );
        for entry in fs::read_dir(user_apps(home))
            .into_iter()
            .flatten()
            .flatten()
        {
            if let Some(text) = read_entry(&entry.path()) {
                if wrapped_for(&text, Some(self.id)) {
                    out.extend(first_words(&unwrap_entry(&text)));
                }
            }
        }
        out
    }

    pub fn launch(&self, home: &Path, args: &[String]) -> Result<(), String> {
        use std::os::unix::process::CommandExt;
        let (program, args) = match args {
            [flag, program, rest @ ..] if flag == "--program" => {
                // Never any program a request names: only this browser's.
                if !self.programs(home).contains(program) {
                    return Err(format!(
                        "{} wasn't opened: {program} isn't one of its programs.",
                        self.name
                    ));
                }
                (program.clone(), rest)
            }
            _ => (
                self.program(home)
                    .ok_or_else(|| format!("{} isn't installed.", self.name))?,
                args,
            ),
        };
        // A lock left here by a browser that's gone would stop it opening.
        // One naming a computer off the cluster stays: the app asks first
        // (see `Browser::locked_elsewhere`).
        self.clear_stale_lock(home);
        let mut cmd = std::process::Command::new(program);
        cmd.args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        // SAFETY: setsid is async-signal-safe; the browser gets its own session.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Couldn't open {}: {e}", self.name))?;
        // Waited for: a closed browser nobody waits for keeps its process
        // number, and a lock it left then looks as if it still ran.
        let _ = std::thread::Builder::new()
            .name(crate::THREAD_NAME.into())
            .spawn(move || child.wait());
        Ok(())
    }
}

/// Keep this account's app menu entries in step: protected browsers open
/// through BeauCold (`program`), the others as installed.
///
/// - A browser installed for everyone gets BeauCold's own copy of its entry
///   (same name, so it takes the place of the system one).
/// - A browser installed in the home folder (its entry is the person's own,
///   like Zen's) has that entry changed in place, reversibly; so do entries
///   that open a profile inside it (web apps).
///
/// When a browser isn't protected any more, everything is put back.
pub fn sync_launchers(home: &Path, program: &Path, protected: impl Fn(&Browser) -> bool) {
    let apps = user_apps(home);
    // Only a real folder of this account's, and a program path that can go
    // in an entry as it is.
    if fs::symlink_metadata(&apps).is_ok_and(|m| !m.is_dir())
        || program
            .as_os_str()
            .as_bytes()
            .iter()
            .any(|b| b.is_ascii_control())
    {
        return;
    }
    let write = |path: &Path, text: &str| {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let _ = fs::create_dir_all(&apps);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // A new file of our own (never following a link someone left in
        // its place), then renamed over the entry.
        let temporary = apps.join(format!(".{name}.{}.sauron", std::process::id()));
        let _ = fs::remove_file(&temporary);
        let written = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&temporary)
            .and_then(|mut f| f.write_all(text.as_bytes()).and_then(|_| f.sync_all()));
        if written.is_ok() {
            if fs::rename(&temporary, path).is_err() {
                let _ = fs::remove_file(&temporary);
            }
        } else {
            let _ = fs::remove_file(&temporary);
        }
    };
    let entries: Vec<PathBuf> = fs::read_dir(&apps)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "desktop"))
        .collect();
    // The person's own entries, as they were before any change by BeauCold.
    let own: Vec<(PathBuf, String, String)> = entries
        .iter()
        .filter_map(|path| {
            let text = read_entry(path)?;
            (!is_ours(&text)).then(|| {
                let original = unwrap_entry(&text);
                (path.clone(), text, original)
            })
        })
        .collect();
    let programs_of = |original: &str| -> Vec<PathBuf> {
        original
            .lines()
            .filter_map(|l| l.strip_prefix("Exec="))
            .map(|command| split_exec(command).0.trim_matches('"').to_owned())
            // `env`, `flatpak`…: they don't say which app it is.
            .filter(|program| {
                let name = Path::new(program)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(program);
                !LAUNCHERS.contains(&name)
            })
            .map(|program| real_program(&program))
            .collect()
    };
    for browser in BROWSERS {
        let on = protected(browser);
        let profile = browser.profile_dir(home);
        let profile_text = format!("{}/", profile.to_string_lossy());
        // Its entries: by name, or opening a profile inside it (web apps)...
        let named = |path: &Path, original: &str| {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            browser.launchers.contains(&name)
                || original
                    .lines()
                    .filter_map(|l| l.strip_prefix("Exec="))
                    .any(|command| command.contains(&profile_text))
        };
        // ...or starting the same program as those (hidden "open with"
        // entries, which links from other apps go through).
        let mut programs: Vec<PathBuf> = own
            .iter()
            .filter(|(path, _, original)| named(path, original))
            .flat_map(|(_, _, original)| programs_of(original))
            .collect();
        programs.extend(
            browser
                .system_launcher()
                .and_then(|_| browser.program(home))
                .map(|program| real_program(&program)),
        );
        for (path, text, original) in &own {
            let wrapped_here = wrapped_for(text, Some(browser.id));
            let belongs =
                named(path, original) || programs_of(original).iter().any(|p| programs.contains(p));
            // Wrapped again when BeauCold's own path changed (updated or
            // moved); never one wrapped for another browser.
            if on && belongs && (wrapped_here || !wrapped_for(text, None)) {
                let wanted = wrap_entry(original, program, browser.id);
                if wanted != *text {
                    write(path, &wanted);
                }
            } else if !on && wrapped_here {
                write(path, &unwrap_entry(text));
            }
        }
        // BeauCold's copies of entries installed for everyone.
        for name in browser.launchers {
            let mine = apps.join(name);
            let text = read_entry(&mine);
            let ours = text.as_deref().is_some_and(is_ours);
            let theirs = text.is_some() && !ours;
            let system = SYSTEM_APPS
                .iter()
                .map(|dir| Path::new(dir).join(name))
                .find(|p| p.is_file());
            match system {
                Some(system) if on && !theirs => {
                    let Some(entry) = read_entry(&system) else {
                        continue;
                    };
                    let copy = launcher_through(&entry, program, browser.id);
                    if text.as_deref() != Some(copy.as_str()) {
                        write(&mine, &copy);
                    }
                }
                _ if ours && !on => {
                    let _ = fs::remove_file(&mine);
                }
                _ => (),
            }
        }
    }
}
