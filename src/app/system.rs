//! Talking to the desktop: GNOME's theme and motion settings, desktop
//! notifications, and showing or hiding Sauron's window.

use super::{off_runtime, Msg};
use iced::Task;
use sauron::config::ThemeMode;

/// GNOME's light or dark look, read once (at start). Later changes come
/// from [`desktop_look_watch`].
pub(super) fn system_theme() -> ThemeMode {
    let mut keys = LookKeys::default();
    keys.read_theme();
    keys.look().theme
}

/// Whether GNOME has animations turned off. Unreadable means motion stays on.
pub(super) fn system_calm() -> bool {
    let mut keys = LookKeys::default();
    keys.read_calm();
    keys.look().calm
}

/// What GNOME's appearance settings ask of Sauron when the person left
/// Theme on System; its animations setting always counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DesktopLook {
    pub theme: ThemeMode,
    /// Animations turned off.
    pub calm: bool,
}

/// The `org.gnome.desktop.interface` keys the look comes from, as
/// `gsettings` prints them (`'prefer-dark'`, `false`).
#[derive(Debug, Default, Clone)]
struct LookKeys {
    color_scheme: String,
    gtk_theme: String,
    animations: String,
}

/// The settings schema the look's keys are in.
const INTERFACE: &str = "org.gnome.desktop.interface";

impl LookKeys {
    fn read_theme(&mut self) {
        self.color_scheme = read_key("color-scheme");
        // `GTK_THEME` wins over the setting: there's no need to read it.
        if std::env::var_os("GTK_THEME").is_none() {
            self.gtk_theme = read_key("gtk-theme");
        }
    }

    fn read_calm(&mut self) {
        self.animations = read_key("enable-animations");
    }

    /// Takes in one line of `gsettings monitor` (`key: value`). Whether it
    /// was one of the look's keys.
    fn apply(&mut self, line: &str) -> bool {
        let Some((key, value)) = line.split_once(": ") else {
            return false;
        };
        let slot = match key.trim() {
            "color-scheme" => &mut self.color_scheme,
            "gtk-theme" => &mut self.gtk_theme,
            "enable-animations" => &mut self.animations,
            _ => return false,
        };
        *slot = value.trim().to_string();
        true
    }

    fn look(&self) -> DesktopLook {
        let plain = |v: &str| v.trim().trim_matches('\'').to_lowercase();
        let dark = match plain(&self.color_scheme).as_str() {
            "prefer-dark" => true,
            "prefer-light" => false,
            _ => std::env::var("GTK_THEME")
                .unwrap_or_else(|_| plain(&self.gtk_theme))
                .to_lowercase()
                .contains("dark"),
        };
        DesktopLook {
            theme: if dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            },
            calm: plain(&self.animations) == "false",
        }
    }
}

/// One key of GNOME's interface settings, as `gsettings` prints it; empty
/// when it can't be read within two seconds.
fn read_key(key: &str) -> String {
    super::desktop_clock::gsettings(&["get", INTERFACE, key])
        .ok()
        .unwrap_or_default()
}

/// GNOME's look, followed while Sauron runs, hidden or not, so the theme
/// and Reduce motion (the window's and the island's) change with it. The
/// window never waits on `gsettings`: it all happens on a thread of its own.
pub(super) fn desktop_look_watch() -> iced::Subscription<Msg> {
    use iced::futures::SinkExt;
    iced::Subscription::run(|| {
        iced::stream::channel(8, async move |mut output| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            // Blocked reading `gsettings monitor` most of the time: a thread,
            // not Tokio's blocking pool, so it never holds up quitting.
            let started = std::thread::Builder::new()
                .name(sauron::THREAD_NAME.into())
                .spawn(move || watch_look(move |look| tx.send(look).is_ok()));
            if started.is_ok() {
                while let Some(look) = rx.recv().await {
                    if output.send(Msg::DesktopLook(look)).await.is_err() {
                        break;
                    }
                }
            }
            std::future::pending::<()>().await;
        })
    })
}

/// How long to wait before watching again after `gsettings monitor` ended
/// (the settings service restarted, or isn't there).
const WATCH_AGAIN: std::time::Duration = std::time::Duration::from_secs(30);

/// Sends the look now and each time it changes, until `send` says no one
/// listens or `gsettings` isn't installed.
fn watch_look(mut send: impl FnMut(DesktopLook) -> bool) {
    let mut last = None;
    loop {
        let mut child = match monitor().spawn() {
            Ok(child) => child,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(_) => {
                std::thread::sleep(WATCH_AGAIN);
                continue;
            }
        };
        // Read after the monitor started, so no change falls in between.
        let mut keys = LookKeys::default();
        keys.read_theme();
        keys.read_calm();
        let listening = match child.stdout.take() {
            Some(out) => follow(std::io::BufReader::new(out), keys, &mut last, &mut send),
            None => true,
        };
        let _ = child.kill();
        let _ = child.wait();
        if !listening {
            return;
        }
        std::thread::sleep(WATCH_AGAIN);
    }
}

/// Sends the look from `keys`, then again each time `lines` (what
/// `gsettings monitor` prints) changes it. `false` once `send` says no one
/// listens any more.
fn follow(
    lines: impl std::io::BufRead,
    mut keys: LookKeys,
    last: &mut Option<DesktopLook>,
    send: &mut impl FnMut(DesktopLook) -> bool,
) -> bool {
    let mut changed = true;
    let mut lines = lines.lines();
    loop {
        let look = keys.look();
        if changed && *last != Some(look) {
            if !send(look) {
                return false;
            }
            *last = Some(look);
        }
        match lines.next() {
            Some(Ok(line)) => changed = keys.apply(&line),
            _ => return true,
        }
    }
}

/// `gsettings monitor` on the interface settings: one `key: value` line
/// for each change. It ends with Sauron, even if Sauron is killed.
fn monitor() -> std::process::Command {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    let mut cmd = sauron::tools::command("gsettings");
    cmd.args(["monitor", INTERFACE])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // SAFETY: prctl is async-signal-safe. The signal comes when the thread
    // that started it ends, which is the watching thread: it lives as long
    // as Sauron does.
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    cmd
}

pub(super) fn notify(notifications: Vec<String>) -> Task<Msg> {
    notify_with(notifications, None)
}

/// The same, for what can't wait until the island is free: a critical one,
/// whose banner GNOME shows itself.
pub(super) fn notify_urgent(notifications: Vec<String>) -> Task<Msg> {
    notify_with(notifications, Some("--urgency=critical".into()))
}

/// The same, of something the island tells in a `moment` of its own: the
/// hint lets it keep this off the pill, on its list only.
pub(super) fn notify_told(notifications: Vec<String>, moment: Option<u64>) -> Task<Msg> {
    let hint = moment.map(|id| {
        let name = super::desktop_clock::MOMENT_HINT;
        format!("--hint=string:{name}:{id}")
    });
    notify_with(notifications, hint)
}

/// `notify-send`, with `option` if any.
fn notify_with(notifications: Vec<String>, option: Option<String>) -> Task<Msg> {
    if notifications.is_empty() {
        return Task::none();
    }
    // GNOME reads notification text as markup: show names as written.
    let body = notifications
        .join("\n")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    Task::perform(
        off_runtime("notification", move || {
            sauron::tools::command("notify-send")
                .args(option)
                .args(["--", "Sauron", &body])
                .status()
                .map(|status| !status.success())
                .unwrap_or(true)
        }),
        |result| Msg::NotificationFailed(result.unwrap_or(true)),
    )
}

/// Act on Sauron's window (its only one).
pub(super) fn on_window(f: impl Fn(iced::window::Id) -> Task<Msg> + Send + 'static) -> Task<Msg> {
    iced::window::oldest().and_then(f)
}

thread_local! {
    /// The window was just asked to hide (`true`) or show (`false`). Many
    /// handlers show the window, each by returning [`show_window`]'s task;
    /// `App::update` picks this up right after, so the page is back in
    /// place before that task maps the window (iced builds the view first).
    /// Per thread, like the app itself, so parallel tests stay apart.
    static ASKED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether the window was last asked to hide (`Some(true)`) or show, since
/// the last call.
pub(super) fn take_window_ask() -> Option<bool> {
    ASKED.take()
}

/// Put Sauron's window away completely, off the taskbar and dock. Sauron
/// keeps running in the background: monitoring, Log time, Share and the
/// vault carry on, and alerts still pop up in their own windows.
///
/// The page goes empty only after the window is gone: `Msg::WindowHidden`
/// travels the same way to the window as the hide, so it arrives after it.
/// Emptied sooner, a blank frame would be the last one shown and GNOME's
/// close animation would have nothing to play on.
pub(super) fn hide_window() -> Task<Msg> {
    ASKED.set(Some(true));
    on_window(|id| iced::window::set_mode(id, iced::window::Mode::Hidden))
        .chain(Task::done(Msg::WindowHidden))
}

/// Bring Sauron's window back, hidden or minimized, and give it focus.
pub(super) fn show_window() -> Task<Msg> {
    ASKED.set(Some(false));
    Task::batch([
        on_window(|id| iced::window::set_mode(id, iced::window::Mode::Windowed)),
        on_window(|id| iced::window::minimize(id, false)),
        on_window(iced::window::gain_focus),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(lines: &[&str]) -> LookKeys {
        let mut keys = LookKeys::default();
        for line in lines {
            keys.apply(line);
        }
        keys
    }

    #[test]
    fn the_look_comes_from_gnome_s_interface_keys() {
        // GTK_THEME would win over gtk-theme.
        if std::env::var_os("GTK_THEME").is_some() {
            return;
        }
        let look = keys(&["color-scheme: 'prefer-dark'", "enable-animations: false"]).look();
        assert_eq!(
            look,
            DesktopLook {
                theme: ThemeMode::Dark,
                calm: true
            }
        );
        let look = keys(&["color-scheme: 'default'", "gtk-theme: 'Adwaita-dark'"]).look();
        assert_eq!(look.theme, ThemeMode::Dark, "no preference: the GTK theme");
        assert!(!look.calm, "unreadable: motion stays on");
        let look = keys(&["color-scheme: 'prefer-light'", "gtk-theme: 'Adwaita-dark'"]).look();
        assert_eq!(look.theme, ThemeMode::Light);
        let mut k = LookKeys::default();
        assert!(!k.apply("clock-format: '24h'"), "another key");
        assert!(!k.apply("not a setting line"));
        assert!(k.apply("enable-animations: true"));
        assert!(!k.look().calm);
    }

    #[test]
    fn the_watch_sends_the_look_then_each_change_once() {
        let mut keys = LookKeys::default();
        keys.apply("enable-animations: true");
        let lines = "clock-format: '12h'\nenable-animations: false\nenable-animations: false\ncursor-size: 32\nenable-animations: true\n";
        let mut sent = Vec::new();
        let mut last = None;
        let listening = follow(lines.as_bytes(), keys, &mut last, &mut |look| {
            sent.push(look.calm);
            true
        });
        assert!(listening, "the monitor ended, not the app");
        assert_eq!(sent, [false, true, false]);
        // Started again after the monitor ended: nothing new, nothing sent.
        let mut again = Vec::new();
        follow(
            "".as_bytes(),
            keys_with_motion(),
            &mut last,
            &mut |look: DesktopLook| {
                again.push(look.calm);
                true
            },
        );
        assert!(again.is_empty());
        // No one listening any more: it stops.
        let mut last = None;
        assert!(!follow(
            "enable-animations: false\n".as_bytes(),
            keys_with_motion(),
            &mut last,
            &mut |_| false
        ));
    }

    fn keys_with_motion() -> LookKeys {
        keys(&["enable-animations: true"])
    }
}
