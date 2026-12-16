//! Talking to the desktop: GNOME's theme and motion settings, desktop
//! notifications, and showing or hiding Sauron's window.

use super::{off_runtime, Msg};
use iced::Task;
use sauron::config::ThemeMode;

pub(super) fn system_theme() -> ThemeMode {
    let setting = |key: &str| {
        sauron::tools::command("gsettings")
            .args(["get", "org.gnome.desktop.interface", key])
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| {
                String::from_utf8_lossy(&out.stdout)
                    .trim()
                    .trim_matches('\'')
                    .to_lowercase()
            })
            .unwrap_or_default()
    };
    let dark = match setting("color-scheme").as_str() {
        "prefer-dark" => true,
        "prefer-light" => false,
        _ => std::env::var("GTK_THEME")
            .unwrap_or_else(|_| setting("gtk-theme"))
            .to_lowercase()
            .contains("dark"),
    };
    if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    }
}

/// Whether GNOME has animations turned off. Unreadable means motion stays on.
pub(super) fn system_calm() -> bool {
    super::desktop_clock::gsettings(&["get", "org.gnome.desktop.interface", "enable-animations"])
        .ok()
        .is_some_and(|v| v.trim() == "false")
}

pub(super) fn notify(notifications: Vec<String>) -> Task<Msg> {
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

/// Put Sauron's window away completely, off the taskbar and dock. Sauron
/// keeps running in the background: monitoring, Log time, Share and the
/// vault carry on, and alerts still pop up in their own windows.
pub(super) fn hide_window() -> Task<Msg> {
    on_window(|id| iced::window::set_mode(id, iced::window::Mode::Hidden))
}

/// Bring Sauron's window back, hidden or minimized, and give it focus.
pub(super) fn show_window() -> Task<Msg> {
    Task::batch([
        on_window(|id| iced::window::set_mode(id, iced::window::Mode::Windowed)),
        on_window(|id| iced::window::minimize(id, false)),
        on_window(iced::window::gain_focus),
    ])
}
