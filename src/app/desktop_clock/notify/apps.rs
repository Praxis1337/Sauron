//! Finding and running the app a notification came from: its desktop
//! entry, its actions on the bus, and the processes behind it.
use super::{Action, Notice, BUS_NAME_MOST};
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
pub(super) fn desktop_name(app_id: &str) -> Option<String> {
    let file = format!("{app_id}.desktop");
    app_dirs().iter().find_map(|d| {
        let text = std::fs::read_to_string(d.join(&file)).ok()?;
        desktop_entry_name(&text)
    })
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

/// The desktop entry of the app a notification came from: the one it
/// names, else one whose file or name is the app's ("discord.desktop",
/// "com.discordapp.Discord.desktop", "zen-browser.desktop" or
/// "Name=Discord"). Only apps that can be started, and ones shown in the
/// app grid first: a hidden entry ("NoDisplay") is often a stale copy, or
/// one the person put aside for another.
fn desktop_file_for(n: &Notice, dirs: &[PathBuf]) -> Option<PathBuf> {
    // The entry, if it can be started, and whether it's shown.
    let startable = |path: &Path| {
        let text = std::fs::read_to_string(path).ok()?;
        let app = desktop_key(&text, "Type").as_deref() == Some("Application")
            && desktop_key(&text, "Hidden").as_deref() != Some("true")
            && desktop_key(&text, "Exec").is_some();
        let shown = desktop_key(&text, "NoDisplay").as_deref() != Some("true");
        app.then_some((text, shown))
    };
    // The one the notification names: taken if shown, else kept as a last
    // resort.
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
                Some((_, false)) if hidden.is_none() => hidden = Some(path),
                _ => (),
            }
        }
    }
    let want = plain_name(&n.app);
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
            if near.is_none()
                && (starts
                    || desktop_entry_name(&text).is_some_and(|name| plain_name(&name) == want))
            {
                near = Some(path);
            }
        }
    }
    near.or(hidden)
}

/// Start the app a notification came from, from its desktop entry, as
/// GNOME does when a click finds it closed. False when there's no entry to
/// start it from (a notification sent from a terminal). Runs on a thread
/// of its own. `time` is the X server's, read for the click: carried in the
/// startup id, it lets the app's window come to the front, not behind.
pub fn launch(n: &Notice, time: u32) -> bool {
    let Some(file) = desktop_file_for(n, &app_dirs()) else {
        return false;
    };
    if cfg!(test) {
        return true;
    }
    std::thread::Builder::new()
        .name("notification-launch".into())
        .spawn(move || {
            let _ = std::process::Command::new("gio")
                .arg("launch")
                .arg(&file)
                .env("DESKTOP_STARTUP_ID", startup_id(time))
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        })
        .is_ok()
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

/// Whether `s` can be a well-known bus name, as GTK app ids are.
fn bus_name(s: &str) -> bool {
    s.len() <= BUS_NAME_MOST
        && s.split('.').count() >= 2
        && s.split('.').all(|p| {
            !p.is_empty()
                && !p.starts_with(|c: char| c.is_ascii_digit())
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
}

/// Run what a click on `n`, or on its button `button`, runs, as GNOME
/// does: the app's action, or the app brought up (started, if it isn't
/// running). `time` is the click's, so the app may take the focus. Only a
/// GTK app's notification says; false for the others. Runs on a thread of
/// its own.
pub fn activate(n: &Notice, button: Option<usize>, time: u32) -> bool {
    let Some(g) = n.gtk.as_ref().filter(|g| bus_name(&g.app_id)) else {
        return false;
    };
    let act = match button {
        Some(i) => match g.buttons.get(i) {
            Some((_, a)) => a.clone(),
            None => return false,
        },
        None => g.default.clone(),
    };
    let app = g.app_id.clone();
    if cfg!(test) {
        return true;
    }
    std::thread::Builder::new()
        .name("notification-action".into())
        .spawn(move || {
            let ran = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .is_ok_and(|rt| rt.block_on(run_action(&app, &act, time)));
            // Not on the bus and not started by it: started as its
            // launcher would.
            if !ran && act.name.is_none() {
                let _ = std::process::Command::new("gtk-launch")
                    .arg(&app)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
            }
        })
        .is_ok()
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
pub(super) fn lineage(pid: u32) -> Vec<u32> {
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
        // it's used only when the notification names it.
        assert_eq!(found(&Notice::example("Team Chat", "hi", "")), None);
        let mut named = Notice::example("Whatever", "hi", "");
        named.entry = Some("org.example.Chat".into());
        assert_eq!(
            found(&named).as_deref(),
            Some("own/org.example.Chat.desktop")
        );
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
}
