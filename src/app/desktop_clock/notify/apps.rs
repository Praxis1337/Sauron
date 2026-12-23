//! Finding and running the app a notification came from: its desktop
//! entry, its actions on the bus, and the processes behind it.
use super::{files::read_plain, Action, Notice, BUS_NAME_MOST};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::Duration,
};
use zbus::zvariant::Value;

/// The folders apps' desktop entries are in, the person's own first.
fn app_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .into_iter()
        .collect();
    let system = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.extend(
        system
            .split(':')
            .filter(|d| !d.is_empty())
            .map(PathBuf::from),
    );
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share"));
    dirs.into_iter().map(|d| d.join("applications")).collect()
}

/// An app's name, from its desktop entry ("Name=" in "[Desktop Entry]").
/// Only for an app id that can't be a path.
pub(super) fn desktop_name(app_id: &str) -> Option<String> {
    if !bus_name(app_id) {
        return None;
    }
    let file = format!("{app_id}.desktop");
    app_dirs()
        .iter()
        .find_map(|d| desktop_entry_name(&read_desktop(&d.join(&file))?))
}

/// The largest desktop file read: the biggest, with all their
/// translations, are tens of KB.
const DESKTOP_FILE_MOST: u64 = 1 << 20;

/// A desktop file's text. Only a plain file is read, never waited on (a
/// FIFO named "x.desktop" would stop the notifications); a link is
/// followed, as Flatpak's and Nix's entries are links.
fn read_desktop(path: &Path) -> Option<String> {
    String::from_utf8(read_plain(path, DESKTOP_FILE_MOST)?).ok()
}

/// How many lines of a desktop file are read, at most.
const DESKTOP_LINES_MOST: usize = 400;

/// A key of a desktop file's main group ("Name", "Type", "Hidden").
fn desktop_key(text: &str, key: &str) -> Option<String> {
    let mut main = false;
    for line in text.lines().take(DESKTOP_LINES_MOST) {
        let line = line.trim();
        if line.starts_with('[') {
            main = line == "[Desktop Entry]";
        } else if main {
            let value = line
                .strip_prefix(key)
                .and_then(|rest| rest.trim_start().strip_prefix('='));
            if let Some(v) = value {
                return Some(v.trim().to_owned()).filter(|v| !v.is_empty());
            }
        }
    }
    None
}

/// The "Name=" of a desktop file's main group.
fn desktop_entry_name(text: &str) -> Option<String> {
    desktop_key(text, "Name")
}

/// Letters and digits only, lowercase: "Google-Chrome" and "google chrome"
/// read the same.
fn plain_name(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// How many desktop entries are looked through for an app, at most.
const ENTRIES_MOST: usize = 4000;

/// The programs an entry starts: the file name of its Exec's first word
/// ("zen" for "Exec=/opt/zen/zen %u"), past an `env VAR=value` before it,
/// and for a Flatpak app the last part of its id.
fn programs(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(exec) = desktop_key(text, "Exec") {
        let mut words = exec_words(&exec).into_iter();
        let mut first = words.next();
        if first
            .as_deref()
            .is_some_and(|w| Path::new(w).file_name() == Some("env".as_ref()))
        {
            first = words.find(|w| !w.contains('='));
        }
        if let Some(name) = first
            .as_deref()
            .and_then(|w| Path::new(w).file_name())
            .and_then(|f| f.to_str())
        {
            out.push(name.to_owned());
        }
    }
    if let Some(id) = desktop_key(text, "X-Flatpak") {
        out.extend(id.rsplit('.').next().map(str::to_owned));
    }
    out
}

/// An Exec line's words: split at spaces, except inside double quotes
/// ("/opt/My App/run" is one word).
fn exec_words(exec: &str) -> Vec<String> {
    let (mut words, mut word, mut quoted) = (Vec::new(), String::new(), false);
    for c in exec.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            c => word.push(c),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// Whether an entry's program is the app called `want` (plain): "zen", or
/// "zen-bin", for "Zen".
fn runs(text: &str, want: &str) -> bool {
    programs(text).iter().any(|p| {
        plain_name(p) == want
            || p.split(['-', '_'])
                .next()
                .is_some_and(|f| plain_name(f) == want)
    })
}

/// Whether the entry in file `stem` is the app called `want` (plain) by
/// its id, its id's last part, its name or its program: a notification's
/// name and the entry it names agree.
fn agrees(text: &str, stem: &str, want: &str) -> bool {
    want.len() >= 3
        && (plain_name(stem) == want
            || stem
                .rsplit('.')
                .next()
                .is_some_and(|l| plain_name(l) == want)
            || desktop_entry_name(text).is_some_and(|name| plain_name(&name) == want)
            || runs(text, want))
}

/// The desktop entry of the app a notification came from. The sender says
/// who it is, so only an entry clearly its own is taken, never one merely
/// near it: a sender could otherwise make a click start any installed app.
/// In order: the entry it names ("desktop-entry"), as GNOME takes it; one
/// whose file is the app's ("discord.desktop", "com.discordapp.Discord.desktop");
/// one that both starts with or is called the app and runs the app's
/// program ("zen-browser.desktop", running "zen", for "Zen"). Only apps
/// that can be started, and shown in the app grid: a hidden entry
/// ("NoDisplay") is often a stale copy, one the person put aside, or a
/// helper; it's taken only when the notification names it and its name
/// agrees.
fn desktop_file_for(n: &Notice, dirs: &[PathBuf]) -> Option<PathBuf> {
    // The entry, if it can be started, and whether it's shown.
    let startable = |path: &Path| {
        let text = read_desktop(path)?;
        let app = desktop_key(&text, "Type").as_deref() == Some("Application")
            && desktop_key(&text, "Hidden").as_deref() != Some("true")
            && desktop_key(&text, "Exec").is_some();
        let shown = desktop_key(&text, "NoDisplay").as_deref() != Some("true");
        app.then_some((text, shown))
    };
    let want = plain_name(&n.app);
    // The one the notification names: taken if shown, else kept as a last
    // resort when its name agrees.
    let mut hidden = None;
    if let Some(entry) = n.entry.as_deref().filter(|e| !e.contains('/')) {
        for file in [
            format!("{entry}.desktop"),
            format!("{}.desktop", entry.to_lowercase()),
        ] {
            // The first folder that has it decides: the person's own copy
            // overrides the system's, hidden or not.
            let Some(path) = dirs.iter().map(|d| d.join(&file)).find(|p| p.is_file()) else {
                continue;
            };
            match startable(&path) {
                Some((_, true)) => return Some(path),
                Some((text, false)) if hidden.is_none() && agrees(&text, entry, &want) => {
                    hidden = Some(path)
                }
                _ => (),
            }
        }
    }
    if want.len() < 3 {
        return hidden;
    }
    let mut near = None;
    let mut seen = 0;
    // Entries already found in an earlier folder, which override later ones.
    let mut taken = HashSet::new();
    'dirs: for d in dirs {
        let Ok(list) = std::fs::read_dir(d) else {
            continue;
        };
        for e in list.flatten() {
            seen += 1;
            if seen > ENTRIES_MOST {
                break 'dirs;
            }
            let path = e.path();
            let Some(stem) = path
                .file_name()
                .and_then(|f| f.to_str())
                .and_then(|f| f.strip_suffix(".desktop"))
            else {
                continue;
            };
            if !taken.insert(stem.to_owned()) {
                continue;
            }
            // "discord", or the last part of "com.discordapp.Discord".
            let same = plain_name(stem) == want
                || stem
                    .rsplit('.')
                    .next()
                    .is_some_and(|l| plain_name(l) == want);
            // "zen-browser" for "Zen".
            let starts = stem
                .split(['-', '_'])
                .next()
                .is_some_and(|f| plain_name(f) == want);
            if !same && near.is_some() {
                continue;
            }
            let Some((text, true)) = startable(&path) else {
                continue;
            };
            if same {
                return Some(path);
            }
            // Near it only by name: it must run the app's program too.
            if near.is_none()
                && (starts
                    || desktop_entry_name(&text).is_some_and(|name| plain_name(&name) == want))
                && runs(&text, &want)
            {
                near = Some(path);
            }
        }
    }
    near.or(hidden)
}

/// A desktop tool the island starts, found only in the system's folders
/// (`sauron::tools`). The app it starts is the person's own, so it keeps
/// the session's search path, as an app GNOME starts does: an app whose
/// entry names its program only by name ("Exec=code") is still found.
fn launcher(name: &str) -> std::process::Command {
    let mut cmd = sauron::tools::command(name);
    if let Some(path) = std::env::var_os("PATH") {
        cmd.env("PATH", path);
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    cmd
}

/// The desktop entry to start the app a notification came from, as GNOME
/// does when a click finds it closed. None when there's none (a
/// notification sent from a terminal). It looks through the app folders,
/// so it runs on a thread of its own, never the island's.
pub fn entry_for(n: &Notice) -> Option<PathBuf> {
    desktop_file_for(n, &app_dirs())
}

/// Start the app in desktop entry `file` (from [`entry_for`]). `time` is
/// the X server's, read for the click: carried in the startup id, it lets
/// the app's window come to the front, not behind. It waits for `gio`, so
/// it runs on a thread of its own.
pub fn start_entry(file: &Path, time: u32) {
    if cfg!(test) {
        return;
    }
    let _ = launcher("gio")
        .arg("launch")
        .arg("--")
        .arg(file)
        .env("DESKTOP_STARTUP_ID", startup_id(time))
        .status();
}

/// A startup id carrying the X server's `time`, as GNOME's launches do: the
/// window manager reads the "_TIME" part.
fn startup_id(time: u32) -> String {
    format!("sauron-{}-notification_TIME{time}", std::process::id())
}

/// The bus path GApplication exports for an app id: "org.gnome.Nautilus"
/// is "/org/gnome/Nautilus", a dash is an underscore.
fn app_path(app_id: &str) -> String {
    format!("/{}", app_id.replace('.', "/").replace('-', "_"))
}

/// Whether `s` can be a well-known bus name, as GTK app ids are. Never one
/// that starts with a dash, which a program would read as an option.
pub(super) fn bus_name(s: &str) -> bool {
    s.len() <= BUS_NAME_MOST
        && !s.starts_with('-')
        && s.split('.').count() >= 2
        && s.split('.').all(|p| {
            !p.is_empty()
                && !p.starts_with(|c: char| c.is_ascii_digit())
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
}

/// What a click on `n`, or on its button `button`, runs, as GNOME does:
/// the GTK app's id and its action (or, without one, the app brought up).
/// Only a GTK app's notification says; None for the others.
pub fn gtk_action(n: &Notice, button: Option<usize>) -> Option<(String, Action)> {
    let g = n.gtk.as_ref().filter(|g| bus_name(&g.app_id))?;
    let act = match button {
        Some(i) => g.buttons.get(i)?.1.clone(),
        None => g.default.clone(),
    };
    Some((g.app_id.clone(), act))
}

/// Run a GTK app's action (from [`gtk_action`]): the app itself is asked,
/// and if it isn't on the bus and the click only brings it up, it's
/// started as its launcher would. `time` is the click's, so the app may
/// take the focus. It waits on the app, so it runs on a thread of its own.
pub fn run_gtk(app: &str, act: &Action, time: u32) {
    if cfg!(test) {
        return;
    }
    let ran = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .is_ok_and(|rt| rt.block_on(run_action(app, act, time)));
    if !ran && act.name.is_none() {
        let _ = launcher("gtk-launch").arg("--").arg(app).status();
    }
}

/// How long an app may take to answer an action.
const ACTION_WAIT: Duration = Duration::from_secs(5);

/// Ask the app itself, through org.freedesktop.Application: true once it
/// answered.
async fn run_action(app: &str, act: &Action, time: u32) -> bool {
    let Ok(bus) = zbus::Connection::session().await else {
        return false;
    };
    let path = app_path(app);
    let mut platform: HashMap<&str, Value> = HashMap::new();
    if time != 0 {
        platform.insert("desktop-startup-id", Value::from(format!("_TIME{time}")));
    }
    let call = async {
        match &act.name {
            Some(name) => {
                let target: Vec<Value> = act
                    .target
                    .iter()
                    .filter_map(|t| t.try_clone().ok())
                    .map(Value::from)
                    .collect();
                bus.call_method(
                    Some(app),
                    path.as_str(),
                    Some("org.freedesktop.Application"),
                    "ActivateAction",
                    &(name.as_str(), target, &platform),
                )
                .await
            }
            None => {
                bus.call_method(
                    Some(app),
                    path.as_str(),
                    Some("org.freedesktop.Application"),
                    "Activate",
                    &(&platform,),
                )
                .await
            }
        }
    };
    matches!(tokio::time::timeout(ACTION_WAIT, call).await, Ok(Ok(_)))
}

/// How many processes a notification's lineage holds, at most.
const LINEAGE_MOST: usize = 5;

/// `pid`, then its parents, nearest first: a few, never init.
pub(in super::super) fn lineage(pid: u32) -> Vec<u32> {
    let mut out = Vec::new();
    let mut at = pid;
    while at > 1 && out.len() < LINEAGE_MOST {
        out.push(at);
        at = match parent(at) {
            Some(p) => p,
            None => break,
        };
    }
    out
}

/// A process's parent, from /proc. The name, in brackets, may hold spaces
/// and brackets: the fields come after its last ')'.
fn parent(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_s_lineage_goes_up_to_its_parents() {
        let me = std::process::id();
        let up = lineage(me);
        assert_eq!(up.first(), Some(&me));
        assert_eq!(up.get(1).copied(), parent(me));
        assert!(!up.contains(&1) && up.len() <= 5);
        assert!(lineage(1).is_empty());
    }

    #[test]
    fn an_app_s_bus_path_and_desktop_name() {
        assert_eq!(app_path("org.gnome.Nautilus"), "/org/gnome/Nautilus");
        assert_eq!(app_path("com.example.my-app"), "/com/example/my_app");
        assert!(bus_name("org.gnome.Software") && bus_name("com.example.my-app"));
        assert!(
            !bus_name("discord") && !bus_name("a..b") && !bus_name("org.1x") && !bus_name("a b.c")
        );
        let entry = "[Desktop Entry]\nType=Application\nName[fr]=Fichiers\nName=Files\n\
                     [Desktop Action new]\nName=New Window\n";
        assert_eq!(desktop_entry_name(entry).as_deref(), Some("Files"));
        assert_eq!(desktop_entry_name("[Other]\nName=No\n"), None);
    }

    #[test]
    fn a_started_app_s_window_comes_to_the_front() {
        // The window manager reads the time after "_TIME".
        let id = startup_id(2073756908);
        assert!(id.ends_with("_TIME2073756908"), "{id}");
        assert!(!id.contains(' '));
    }

    #[test]
    fn a_closed_app_is_started_from_its_desktop_entry() {
        let dir = std::env::temp_dir().join(format!("sauron-entries-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let entry = |name: &str, body: &str| std::fs::write(dir.join(name), body).unwrap();
        entry(
            "com.discordapp.Discord.desktop",
            "[Desktop Entry]\nType=Application\nName=Discord\nExec=discord\n",
        );
        entry(
            "org.example.Chat.desktop",
            "[Desktop Entry]\nType=Application\nName=Team Chat\nExec=chat\n",
        );
        entry(
            "gone.desktop",
            "[Desktop Entry]\nType=Application\nName=Gone\nHidden=true\nExec=gone\n",
        );
        entry(
            "link.desktop",
            "[Desktop Entry]\nType=Link\nName=Link\nURL=x\n",
        );
        entry(
            "userapp-Zen-0MO4Y3.desktop",
            "[Desktop Entry]\nType=Application\nName=Zen\nNoDisplay=true\nExec=old\n",
        );
        entry(
            "zen-browser.desktop",
            "[Desktop Entry]\nType=Application\nName=Zen Browser\nExec=zen\n",
        );
        entry(
            "org.example.Aside.desktop",
            "[Desktop Entry]\nType=Application\nName=Aside\nNoDisplay=true\nExec=aside\n",
        );
        // The person's own copy, hidden, overrides the system's.
        let own = dir.join("own");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(
            own.join("org.example.Chat.desktop"),
            "[Desktop Entry]\nType=Application\nName=Team Chat\nNoDisplay=true\nExec=chat\n",
        )
        .unwrap();
        let dirs = [own.clone(), dir.clone()];
        let found = |n: &Notice| {
            desktop_file_for(n, &dirs).map(|p| {
                let p = p.strip_prefix(&dir).unwrap();
                p.to_string_lossy().into_owned()
            })
        };
        // By the file's last part, or by its name.
        assert_eq!(
            found(&Notice::example("discord", "hi", "")).as_deref(),
            Some("com.discordapp.Discord.desktop")
        );
        assert_eq!(
            found(&Notice::example("Discord", "hi", "")).as_deref(),
            Some("com.discordapp.Discord.desktop")
        );
        // The person's own copy of an entry overrides the system's: hidden,
        // it's used only when the notification names it, and its name
        // agrees.
        assert_eq!(found(&Notice::example("Team Chat", "hi", "")), None);
        let mut named = Notice::example("Team Chat", "hi", "");
        named.entry = Some("org.example.Chat".into());
        assert_eq!(
            found(&named).as_deref(),
            Some("own/org.example.Chat.desktop")
        );
        named.app = "Whatever".into();
        assert_eq!(found(&named), None, "a hidden entry another app names");
        // A shown entry before a hidden one of the same name.
        assert_eq!(
            found(&Notice::example("Zen", "hi", "")).as_deref(),
            Some("zen-browser.desktop")
        );
        // A hidden entry the notification names: only when nothing shown is
        // the app's.
        let mut aside = Notice::example("Discord", "hi", "");
        aside.entry = Some("org.example.Aside".into());
        assert_eq!(
            found(&aside).as_deref(),
            Some("com.discordapp.Discord.desktop")
        );
        aside.app = "Aside".into();
        assert_eq!(found(&aside).as_deref(), Some("org.example.Aside.desktop"));
        // Hidden, not an app, unknown, or too short a name to tell: none.
        for app in ["Gone", "Link", "notify-send", "x"] {
            assert_eq!(found(&Notice::example(app, "hi", "")), None, "{app}");
        }
        let mut odd = Notice::example("Unknown", "hi", "");
        odd.entry = Some("../applications/org.example.Chat".into());
        assert_eq!(found(&odd), None, "an entry is a name, not a path");
        assert_eq!(
            desktop_key("[Desktop Entry]\nType = Application\n", "Type").as_deref(),
            Some("Application")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_click_starts_only_an_app_clearly_the_sender_s() {
        let dir = std::env::temp_dir().join(format!("sauron-own-entries-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let entry = |name: &str, body: &str| std::fs::write(dir.join(name), body).unwrap();
        entry(
            "org.gnome.Nautilus.desktop",
            "[Desktop Entry]\nType=Application\nName=Files\nExec=nautilus --new-window\n",
        );
        entry(
            "org.example.Handler.desktop",
            "[Desktop Entry]\nType=Application\nName=Handler\nNoDisplay=true\nExec=handler %u\n",
        );
        entry(
            "slack-desktop.desktop",
            "[Desktop Entry]\nType=Application\nName=Slack\nExec=env GDK_SCALE=1 /usr/bin/slack %U\n",
        );
        entry(
            "app.zen_browser.zen.desktop",
            "[Desktop Entry]\nType=Application\nName=Zen\n\
             Exec=/usr/bin/flatpak run app.zen_browser.zen\nX-Flatpak=app.zen_browser.zen\n",
        );
        let dirs = [dir.clone()];
        let found = |n: &Notice| {
            desktop_file_for(n, &dirs)
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        };
        // Called like an app in another language ("Files" is Nautilus):
        // not the sender's own, never started.
        assert_eq!(found(&Notice::example("Files", "hi", "")), None);
        // A hidden helper any sender could name: only when its name agrees.
        let mut odd = Notice::example("Mail", "hi", "");
        odd.entry = Some("org.example.Handler".into());
        assert_eq!(found(&odd), None);
        odd.app = "Handler".into();
        assert_eq!(found(&odd).as_deref(), Some("org.example.Handler.desktop"));
        // Its program, past `env`, or its Flatpak id: the app's own.
        assert_eq!(
            found(&Notice::example("Slack", "hi", "")).as_deref(),
            Some("slack-desktop.desktop")
        );
        assert_eq!(
            found(&Notice::example("zen", "hi", "")).as_deref(),
            Some("app.zen_browser.zen.desktop")
        );
        assert_eq!(
            programs("[Desktop Entry]\nExec=\"/opt/My App/run\" %u\n"),
            ["run"],
            "a quoted path is one word"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn gio_and_gtk_launch_are_the_system_s_own() {
        for name in ["gio", "gtk-launch"] {
            let cmd = launcher(name);
            // A full path in a system folder, never one found on PATH.
            let program = Path::new(cmd.get_program());
            assert!(program.is_absolute(), "{program:?}");
            assert!(
                program.starts_with("/usr") || program.starts_with("/bin"),
                "{program:?}"
            );
            // The app it starts keeps the session's search path.
            let path = cmd
                .get_envs()
                .find(|(k, _)| *k == "PATH")
                .and_then(|(_, v)| v);
            assert_eq!(path, std::env::var_os("PATH").as_deref());
        }
    }

    #[test]
    fn an_app_id_never_reads_as_an_option() {
        assert!(!bus_name("-org.example.App") && !bus_name("--help.x"));
        assert!(bus_name("org.example.my-app"));
    }

    #[test]
    fn a_fifo_among_the_entries_is_never_waited_on() {
        let dir = std::env::temp_dir().join(format!("sauron-fifo-entries-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["chat.desktop", "org.example.Chat.desktop"] {
            let c = std::ffi::CString::new(dir.join(name).to_str().unwrap()).unwrap();
            assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        }
        // Looked up on a thread of its own: were it to wait, the test fails
        // instead of hanging.
        let (tx, rx) = std::sync::mpsc::channel();
        let dirs = [dir.clone()];
        std::thread::spawn(move || {
            let mut n = Notice::example("Chat", "hi", "");
            let by_name = desktop_file_for(&n, &dirs);
            n.entry = Some("org.example.Chat".into());
            let _ = tx.send((by_name, desktop_file_for(&n, &dirs)));
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5))
                .expect("never waits"),
            (None, None)
        );
        // An app id is a name, never a path: nothing is read for one.
        assert_eq!(desktop_name("../../../tmp/x"), None);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
