//! Programs asking GNOME, over the session bus, to take a screenshot or
//! record the screen for them.
use super::{program, Event, Shot};
use std::{fs, path::Path};

/// Requests that make GNOME take a screenshot for the caller.
pub(super) const SCREENSHOT_CALLS: [&str; 8] = [
    "type='method_call',interface='org.freedesktop.portal.Screenshot',member='Screenshot'",
    // Only the calls that take a picture, not those that pick an area, say.
    "type='method_call',interface='org.gnome.Shell.Screenshot',member='Screenshot'",
    "type='method_call',interface='org.gnome.Shell.Screenshot',member='ScreenshotArea'",
    "type='method_call',interface='org.gnome.Shell.Screenshot',member='ScreenshotWindow'",
    "type='method_call',interface='org.gnome.Shell.Screenshot',member='InteractiveScreenshot'",
    // Screen recordings: GNOME's own (which can save anywhere, not only to
    // the Videos folder watched for new files), and the portal's. Starting
    // one, not stopping it.
    "type='method_call',interface='org.gnome.Shell.Screencast',member='Screencast'",
    "type='method_call',interface='org.gnome.Shell.Screencast',member='ScreencastArea'",
    "type='method_call',interface='org.freedesktop.portal.ScreenCast',member='Start'",
];

/// Whether a watched call asks to record the screen rather than take a
/// picture of it.
fn records(interface: Option<&str>) -> bool {
    matches!(
        interface,
        Some("org.gnome.Shell.Screencast" | "org.freedesktop.portal.ScreenCast")
    )
}

/// The desktop portal's backends, which pass portal requests on to GNOME Shell.
const PORTAL_BACKENDS: [&str; 2] = [
    "/usr/libexec/xdg-desktop-portal-gnome",
    "/usr/libexec/xdg-desktop-portal-gtk",
];

/// Whether a request should alert. The portal's backend passes each portal
/// request on to GNOME Shell's own screenshot service; that relay is the same
/// screenshot, already reported when the program asked the portal. The relay
/// is recognized by its program file (`exe`, a link in `/proc`), never by its
/// process name, which any program can set to anything.
pub fn reportable_caller(exe: Option<&Path>, interface: Option<&str>) -> bool {
    let relay = interface == Some("org.gnome.Shell.Screenshot")
        && exe.is_some_and(|exe| PORTAL_BACKENDS.iter().any(|b| exe == Path::new(b)));
    !relay
}

/// Watch the session bus for programs asking GNOME for a screenshot, until
/// the future is dropped. Reports through `send` like [`watch`].
pub async fn watch_dbus(send: impl Fn(Event)) {
    use iced::futures::StreamExt;
    let unavailable = |e: zbus::Error| {
        Event::Notice(format!(
            "Screenshots taken through GNOME's screenshot service can't be watched: {e}"
        ))
    };
    let start = async {
        let monitor = zbus::Connection::session().await?;
        let lookup = zbus::Connection::session().await?;
        let rules = SCREENSHOT_CALLS
            .iter()
            .map(|r| zbus::MatchRule::try_from(*r))
            .collect::<Result<Vec<_>, _>>()?;
        zbus::fdo::MonitoringProxy::new(&monitor)
            .await?
            .become_monitor(&rules, 0)
            .await?;
        let names = zbus::fdo::DBusProxy::new(&lookup).await?;
        Ok::<_, zbus::Error>((monitor, names))
    };
    let (monitor, names) = match start.await {
        Ok(started) => started,
        Err(e) => return send(unavailable(e)),
    };
    let mut calls = zbus::MessageStream::from(&monitor);
    while let Some(message) = calls.next().await {
        let Ok(message) = message else { continue };
        let header = message.header();
        if header.message_type() != zbus::message::Type::MethodCall {
            continue;
        }
        let Some(sender) = header.sender() else {
            continue;
        };
        let pid = names
            .get_connection_unix_process_id(zbus::names::BusName::Unique(sender.to_owned()))
            .await
            .ok();
        let (program, uid) = match pid {
            Some(pid) => program(pid),
            None => ("A program".into(), None),
        };
        let exe = pid.and_then(|pid| fs::read_link(format!("/proc/{pid}/exe")).ok());
        let interface = header.interface().map(|i| i.as_str());
        if pid == Some(std::process::id()) || !reportable_caller(exe.as_deref(), interface) {
            continue;
        }
        let shot = Shot {
            pid,
            uid,
            program,
            width: 0,
            height: 0,
        };
        send(if records(interface) {
            Event::RecordingAsked(shot)
        } else {
            Event::Shot(shot)
        });
    }
}
