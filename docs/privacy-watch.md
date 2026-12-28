# Privacy Watch (Detectors & Alerts)

> Back to [Documentation Index](README.md)

Privacy Watch continuously monitors the user's Linux session for signs that someone else is viewing, recording, or connecting to the workstation. All detectors run as a normal user (no root/admin rights) and never kill or modify other tools — they only observe and alert.

---

## 1. Security Presets

Detectors can be toggled individually or configured via presets in [`src/config/mod.rs`](../src/config/mod.rs):

- **Relaxed** *(default)* — No alert windows: what is found goes to the activity feed, the unseen count and the audit log.
- **Normal** — The same, and each alert opens an alert window (or shows in the island).
- **Strict** — The same as Normal today.
- **Custom** — Automatically selected when an individual detector toggle diverges from a preset.

All three presets turn on the same detectors (SSH, VNC, remote-support tools and screen-sharing programs); they differ only in the alert windows. Logins and other accounts, screenshots, and the camera and microphone have their own switches, which a preset leaves as they are.

---

## 2. Detector Modules

### Remote Connections (`src/net_watch/`)
Polls `/proc/net/tcp` and `/proc/net/tcp6` every 500 ms on a background thread (via [`src/app/subscriptions.rs`](../src/app/subscriptions.rs)) and tails `x11vnc`'s log file:
- Detects inbound and outbound connections on **VNC**, **SSH**, **remote-support tools**, and **user-defined custom ports**.
- Normalizes IPv6 and IPv4-mapped addresses, deduplicates active peers, and pairs `x11vnc` log events within a 1-second window, so a connection counts once, ignored ones too.
- **The `x11vnc` log**: a viewer leaving and a wrong password alert as well. For an ignored address (Bocal, or one from your ignore list) a viewer that connects or leaves raises no alert and is only logged, but a **wrong password still alerts**: the ignored Bocal range is the whole campus network, so anyone on it could be guessing.
- **VNC on another port** ([`src/net_watch/vnc_ports.rs`](../src/net_watch/vnc_ports.rs)): VNC is expected on 5900–5999, but the port is also learned from the running server (looked up every 2 s): its command line (`-rfbport 6001`, an Xvnc display such as `:105`; counted once something has listened on that port), the time-stamped "Listening for VNC connections on TCP port …" lines of the `x11vnc` log (counted only while a server runs and something listens there), and its open sockets matched against the listening sockets of `/proc/net/tcp` (readable for our own processes only). When a server has run for a few seconds and none of these names its port, and its account listens on nothing in 5900–5999, connections from other machines to any non-loopback port that account listens on are reported as **Possible VNC**. A connection keeps the name it was first reported under until it closes.
- **GitHub SSH allowlist** ([`src/net_watch/github.rs`](../src/net_watch/github.rs)): When `allow_github_ssh` is enabled, outbound port-22 connections to GitHub's official `git` CIDR ranges are skipped, while inbound port 22 always alerts. DNS is never asked: whoever controls it could make any address look like GitHub.

### Remote Sessions & Login Records (`src/sessions.rs`, `src/logins.rs`, `src/foreign.rs`)
- **Active sessions** ([`src/sessions.rs`](../src/sessions.rs)): Watches systemd/logind session directories on its own thread to detect remote logins (for any account).
- **Login records** ([`src/logins.rs`](../src/logins.rs)): Watches `/var/log/wtmp` so even brief logins that ended before a poll still trigger an alert once. A sign-in on another display of this computer (a second or nested desktop) is alerted as such and logged as `local_login`; one on a VNC or xrdp display, or on one Sauron isn't sure of, stays a `remote_login`. tmux records each new window or pane as a login too: one of your own account, from a tmux you are running at that moment, is logged as `local_login` without an alert. If that tmux has already ended, Sauron can't check it, and alerts.
- **Foreign accounts** ([`src/foreign.rs`](../src/foreign.rs)): Watches for other accounts attached to a terminal or running monitoring/watching tools. What root runs because you typed `sudo`, `su` or `passwd` in your own terminal is logged without an alert, unless it's a watching tool. That holds only when the nearest process that isn't root's is yours and on a terminal, with no SSH login or other account anywhere above it.

### Screen-Sharing & Watching Processes (`src/procs.rs`)
- Runs a fast `/proc` scanner every 500 ms (with periodic full scans) and only emits updates to the GUI when the set of detected screen-sharing or remote-control programs changes.

### Screenshots & Screen Recording (`src/screenshots/`)
Three complementary watchers run together under `screenshot_watch`:
- **X11 watcher** ([`src/screenshots/x11.rs`](../src/screenshots/x11.rs)): Uses the X11 `RECORD`, `MIT-SHM`, and `X-Resource` extensions to detect `GetImage`, `ShmGetImage`, `CopyArea`, `CopyPlane`, `CreatePicture`, and `NameWindowPixmap` calls targeting the root window or another client's window (ignoring self-reads, the compositor, and the cards Sauron opened itself, which read the screen for their live glass and are told apart by process, never by name: [`src/screenshots/own.rs`](../src/screenshots/own.rs)). Throttles continuous capture (`QUIET = 10s`) so it alerts once per capture session.
- **D-Bus watcher** ([`src/screenshots/dbus_saved.rs`](../src/screenshots/dbus_saved.rs)): Listens on the session D-Bus for `org.freedesktop.portal.Screenshot`, `org.freedesktop.portal.ScreenCast`, `org.gnome.Shell.Screenshot`, and `org.gnome.Shell.Screencast` calls that start a capture (not the one that stops a recording), filtering out internal portal relays.
- **Saved-file watcher** ([`src/screenshots/dbus_saved.rs`](../src/screenshots/dbus_saved.rs)): Watches GNOME's screenshot/screencast output folders so native GNOME Shell captures are noticed as soon as files appear. A folder that appears in Pictures is watched at once, and what was just saved in it is reported, so the first screenshot counts too. GNOME translates the names of the folder and the file, but never the file's time stamp: a new `.png` in any folder of Pictures whose name has words and GNOME's time stamp, from within a day of now, counts as a screenshot in every language. Recordings in other languages are noticed by the D-Bus watcher.

### Camera & Microphone (`src/devices/`)
- **Camera** ([`src/devices/mod.rs`](../src/devices/mod.rs), [`src/devices/opens.rs`](../src/devices/opens.rs)): Watches `/dev/video*` opens via `inotify` and polls USB streaming alternate settings in sysfs every 20 ms (`FAST`) while open — catching even root-owned processes and single-frame grabs. Cameras that don't toggle alternate settings still trigger after being held open for 2 s (`HELD`).
- **Microphone** ([`src/devices/audio.rs`](../src/devices/audio.rs), [`src/devices/opens.rs`](../src/devices/opens.rs)): Subscribes to PulseAudio / PipeWire announcements (`pactl`), distinguishes real microphone recording streams from speaker monitor sources, and watches direct ALSA `/dev/snd` capture opens via `/proc/asound`. Each program that starts recording is reported once, also while another one already records; one that comes back after more than 10 seconds is reported again. One that records for only a moment while another records can still be missed.

---

## 3. Alert Delivery & Popups

When a detector fires:
1. [`src/app/update/monitoring/`](../src/app/update/monitoring/) updates per-area statistics (`AreaStats`), logs to the audit log, and calls `App::raise`.
2. [`src/app/alerts.rs`](../src/app/alerts.rs) shows the alert, one at a time:
   - **In the island** while it can be seen ([`src/app/desktop_clock/tools.rs`](../src/app/desktop_clock/tools.rs)): the pill turns red and the alert offers **OK**, **Show activity**, and **Dismiss all** when more wait. A screenshot alert hides by itself after 10 seconds (not while the pointer is on it); the others stay until answered. Turn this off under **Settings → Island → Also in the island → Monitor alerts**. An island that stops drawing (stuck, its X connection lost, or crashed) hands the alert to its own window within a few seconds, and later ones go there too until it draws again.
   - **Otherwise** in an always-on-top alert window (`sauron --alert ...` handled by [`src/popup.rs`](../src/popup.rs)), falling back to an in-app sheet if the window fails, and optionally a desktop notification (`notify-send`). The window has the kind of alert across its coloured top. Alerts that come while it's open wait their turn there as round buttons, with a dot until they're read: **OK** takes the one shown away and shows the next, and **Dismiss all** clears them. It never takes the keyboard, and dragging it moves it.

---

## Code Map

| File | Responsibility |
| --- | --- |
| [`src/net_watch/mod.rs`](../src/net_watch/mod.rs) | `Watch`, `Peer`, `/proc/net/tcp{,6}` parser, `x11vnc` log tailer, deduplication |
| [`src/net_watch/vnc_ports.rs`](../src/net_watch/vnc_ports.rs) | Finds the port of a VNC server moved off 5900–5999: command line, log, sockets, then its account's listening ports |
| [`src/net_watch/github.rs`](../src/net_watch/github.rs) | GitHub `git` SSH IPv4/IPv6 CIDR tables |
| [`src/net_watch/tests.rs`](../src/net_watch/tests.rs) | Network watcher unit tests |
| [`src/sessions.rs`](../src/sessions.rs) | Active remote session watcher |
| [`src/logins.rs`](../src/logins.rs) | `/var/log/wtmp` login record watcher |
| [`src/foreign.rs`](../src/foreign.rs) | Other-account terminal & watching-tool detector |
| [`src/procs.rs`](../src/procs.rs) | Fast `/proc` scanner for screen-sharing and remote-control programs |
| [`src/screenshots/mod.rs`](../src/screenshots/mod.rs) | `Shot`, `Event`, `Saved`, `Throttle`, process naming |
| [`src/screenshots/x11.rs`](../src/screenshots/x11.rs) | X11 RECORD / MIT-SHM / X-Resource screenshot detector |
| [`src/screenshots/dbus_saved.rs`](../src/screenshots/dbus_saved.rs) | D-Bus portal/GNOME Shell and saved-capture file watchers |
| [`src/screenshots/tests.rs`](../src/screenshots/tests.rs) | Screenshot detector unit tests |
| [`src/devices/mod.rs`](../src/devices/mod.rs) | `Device`, `User`, `Event`, `Watcher`, USB camera sysfs streaming checks |
| [`src/devices/audio.rs`](../src/devices/audio.rs) | PulseAudio/PipeWire recording stream & ALSA capture owner detection |
| [`src/devices/opens.rs`](../src/devices/opens.rs) | `inotify` watcher for `/dev/video*` and `/dev/snd` opens |
| [`src/devices/tests.rs`](../src/devices/tests.rs) | Camera and microphone detector unit tests |
| [`src/popup.rs`](../src/popup.rs) | Always-on-top alert popup window (`--alert`), on the glass card of [`src/glass_card/`](../src/glass_card/) |
| [`src/app/subscriptions.rs`](../src/app/subscriptions.rs) | Wires all detector threads into Iced subscriptions |
| [`src/app/update/monitoring/`](../src/app/update/monitoring/) | Handles detector messages, deduplication, and alert raising |
| [`src/app/view/monitor.rs`](../src/app/view/monitor.rs) | Monitor dashboard tiles and area status sheet |
| [`tests/integration/m1_net_watch.rs`](../tests/integration/m1_net_watch.rs) | Network watcher integration tests |
