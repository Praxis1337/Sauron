# Bugs

Last updated: 2026-12-16 · 47 open bugs (P0: 2, P1: 4, P2: 16, P3: 25)

## Island & notifications

### [P0] A malformed notification picture stops all notifications
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** A notification whose `image-data` hint has a negative row stride (e.g. stride −1, height 2) makes the notifications thread panic. The island then gets no more notifications, and GNOME's own banners stay switched off, so the user silently sees no notifications at all until Sauron restarts.
- **Expected:** A bad picture is ignored; the notification still shows, with the app's tile.
- **Steps:** 1. Turn on the desktop clock with island notifications. 2. From any program allowed to send notifications (a Flatpak app with notification access too), send a Notify call with `image-data` = (w 1, h 2, stride −1, …). 3. Send any other notification: nothing appears, from the island or GNOME.
- **Environment:** dev `ede8101` (the picture code is new there); found in pre-merge review, panic reproduced in a test and in a release build
- **Notes:** `src/app/desktop_clock/picture.rs:75-82` casts the stride to `usize` with no sign check, so the length check wraps and the slice panics. Nothing catches the panic, so `listening` stays true (`notify.rs:975-991`) and `x11.rs:1915` keeps GNOME's banners hidden. Suggested fix: reject `stride <= 0`, use checked arithmetic, and reset `listening` from a guard that also runs on panic (or `catch_unwind` each message). Merge blocker. Related: [P0] FIFO freeze below.
- **Code now:** src/app/desktop_clock/picture.rs:75-86; src/app/desktop_clock/notify/listen.rs:225-236 (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P0] A notification pointing at a FIFO freezes the notification thread
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** Reading a notification can block forever when a path it names is a FIFO. Same result as the entry above: no notifications from the island or GNOME. Turning the clock off then waits forever for that thread.
- **Expected:** Only regular files are read, without blocking; anything else is ignored.
- **Steps:** 1. Make a FIFO, e.g. `/tmp/x.desktop` (or any FIFO for the picture case). 2. Send a GTK notification (`org.gtk.Notifications.AddNotification`) with app id `../../../tmp/x`, or (on `ede8101`) a plain notification whose icon or `image-path` is the FIFO. 3. The notifications thread never returns.
- **Environment:** dev `885e65c` (app id path) and `ede8101` (also picture path); found in pre-merge review, hang reproduced in tests on both
- **Notes:** `notify.rs:270` only length-checks the GTK app id, then `:401-406` reads `{app_id}.desktop` from it. `picture.rs:126-128` opens the file before checking it is a regular file. Suggested fix: validate the app id with the existing `bus_name()`; open files with `O_NONBLOCK|O_NOFOLLOW`, require a regular file via `fstat`, cap the read. Merge blocker.
- **Code now:** src/app/desktop_clock/notify/parse.rs:121-123 + notify/apps.rs:33-39 (GTK app id); src/app/desktop_clock/picture.rs:126-133 (image-path/icon); listen.rs:256-262 (join on stop) (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P1] GNOME's banners stay off after logout, `pkill` or SIGTERM
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** While the island shows notifications, Sauron sets GNOME's `show-banners=false`. If Sauron is ended by logout, `pkill` or SIGTERM, it exits without putting the setting back. At the next login GNOME shows Do Not Disturb as on and hides banners until Sauron runs again; if autostart is off or Sauron is uninstalled, it stays that way.
- **Expected:** GNOME's banner setting is restored whenever Sauron stops.
- **Steps:** 1. Enable the island notifications. 2. Log out (or `pkill sauron`). 3. Log back in with Sauron not starting: GNOME's DND shows on.
- **Environment:** dev `885e65c`/`ede8101`; found by reading the code, not tried on a real logout
- **Ask:** Confirm on a real GNOME logout with autostart off.
- **Notes:** `src/logtime/watcher.rs:225-228` and `:236-239` call `std::process::exit(0)`, which skips `GnomeBanners::drop` and the restore. Suggested fix: restore before `exit(0)` through a shutdown hook. Merge blocker (or ship notification takeover off by default, see next entry).
- **Code now:** src/logtime/watcher.rs:202-217 (exit paths); src/app/desktop_clock/notify/banners.rs:12-18,197-209; src/app/mod.rs:324 (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P1] A large byte array in a notification or a media reply can use gigabytes of memory and abort the whole app
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** Before any of Sauron's own size checks, the D-Bus library decodes every byte of an array into its own value (about 150 bytes each). A 2048x2048 notification picture (16 MiB, a size `picture.rs` accepts) peaks around 5 GB; a bogus 64 MiB hint asks for about 10 GB. If the allocation fails, Rust aborts the process: window, vault handling, monitoring and island all die together.
- **Expected:** Oversized hints are rejected before they are decoded, and a bad notification never takes the app down.
- **Steps:** 1. Island notifications on. 2. From any program on the session bus, send a Notify whose hints hold a large `ay` (e.g. `image-data` 2048x2048 RGBA, or any hint name with 64 MiB of bytes), or a GTK AddNotification with a big `('bytes', ay)` icon. 3. Watch memory; on a small machine Sauron is killed.
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code and confirmed by a second reviewer; not tried live
- **Notes:** `src/app/desktop_clock/notify/listen.rs:338`, `:346` decode the whole body into `HashMap<String, OwnedValue>` (`notify/parse.rs:17-26`); zbus 4.4.0 / zvariant 4.2.0 `visit_array` builds one `Value` per byte. MPRIS replies in `media.rs` go through the same path. Suggested fix: check the message body size first and skip messages over a few MB, or decode hints without `OwnedValue` for byte arrays. Different from the [P2] 0.5 GB entry above, which is the image decoder after this step. Two finders reported this separately.

### [P2] Notification takeover is on by default for users upgrading from main
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** `main` has no desktop clock. After upgrading, every X11 GNOME user gets, without being asked: a session-bus monitor that reads every notification's text, `show-banners=false` written to GNOME, and GNOME showing Do Not Disturb as on. Update 2026-12-16: Settings → Island now has its own "Show notifications in the island" switch, so the timer can stay with notifications off. Still open: it defaults to on for everyone, with no first-run question, and the session-bus monitor keeps running with the switch off.
- **Expected:** ? (product decision): ask before taking over notifications, or default it off for existing configs.
- **Steps:** 1. Upgrade from `main` to `dev` on GNOME X11. 2. Start Sauron.
- **Environment:** dev; `src/config/clock.rs:60` (`enabled: true`)
- **Notes:** A separate "notifications on the island" toggle would also make the logout entry above much less serious. Listed under Requests too.
- **Code now:** src/app/view/settings.rs:95-114; src/config/clock.rs:87-89,99,114,174,199; src/app/desktop_clock/x11/mod.rs:71; x11/serve.rs:834-861 (files moved in the 2026-12-16 refactor; status: partly-fixed as of the 2026-12-16 check)

### [P2] Turning off Do Not Disturb in GNOME shows every notification twice
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** While the island shows banners, GNOME's panel shows DND as on. If the user switches it off there, both GNOME's banners and the island's appear for every notification, until the next lock or fullscreen change.
- **Expected:** Switching DND off in GNOME is treated as turning off the island's DND (or the two stay in step).
- **Steps:** 1. Island notifications on. 2. Open GNOME's notification panel and turn DND off. 3. Send a notification: it appears twice.
- **Environment:** dev; found by reading the code
- **Notes:** `GnomeBanners::sync` in `notify.rs` does not re-read the setting while hiding, and returns early on its stale value. The code comments acknowledge this.
- **Code now:** src/app/desktop_clock/notify/banners.rs:362-404 (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P2] Notifications shown twice on KDE or Xfce
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** On non-GNOME X11 desktops with a compositor, nothing hides the native popups, but the island still shows its banners, so each notification appears twice.
- **Expected:** The island shows banners only where the desktop's own can be hidden.
- **Steps:** 1. Run Sauron with the clock on KDE or Xfce (X11). 2. Send a notification.
- **Environment:** dev; found by reading the code, not tried on KDE/Xfce
- **Ask:** Confirm on a real KDE or Xfce session.
- **Notes:** `Handling::Never` (`notify.rs:1254`, `:1354`) vs banners still shown in `x11.rs:1915-1924`, `:1979`.
- **Code now:** src/app/desktop_clock/notify/banners.rs:270-281,330-339,365; x11/serve.rs:834-839,867-875 (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P2] A notification picture can make Sauron allocate about 0.5 GB
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** Notification pictures sent as image bytes or files (up to 8 MB) are decoded with the image library's default limits, and their size is only checked after decoding. A small, highly compressed image can make the notifications thread allocate up to about 0.5 GB and decode for seconds.
- **Expected:** Image dimensions are checked before decoding, with a memory limit.
- **Steps:** 1. Send a notification whose picture is a tiny PNG declaring a huge size.
- **Environment:** dev `ede8101`; found by reading the code
- **Notes:** `picture.rs:92-93` (`image::load_from_memory`). `media.rs` `cover()` already does it right (reads dimensions first, sets a 64 MB limit); copy that.
- **Code now:** src/app/desktop_clock/picture.rs:92-98 (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P2] Clicking a notification from a closed app can freeze the island
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** To start a closed app, the click scans up to 4,000 desktop entries and reads each candidate whole, on the island's drawing thread, with no size limit or regular-file check. A FIFO or huge file named like an app in `~/.local/share/applications` freezes the island on that click.
- **Expected:** The lookup runs off the drawing thread and only reads small regular files.
- **Steps:** 1. Put a FIFO named like the app (e.g. `discord.desktop`) in `~/.local/share/applications`. 2. Click a Discord notification while Discord is closed.
- **Environment:** dev `ede8101`; found by reading the code
- **Notes:** `desktop_file_for` in `notify.rs` (~460-540), called from `open_notice` in `x11.rs`. Needs a same-user program to plant the file. Suggested fix: do the lookup on the launch thread; check the file type and cap reads as in the FIFO entry above.
- **Code now:** src/app/desktop_clock/notify/apps.rs:77-173,180-183; src/app/desktop_clock/x11/apps.rs:148-156; called from x11/serve.rs:302,326,536 (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P2] With Reduce motion on, switching between the island's Focus and Media tabs leaves both pages drawn
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** With a Focus timer and music both on, the Now card has Focus and Media tabs. With Reduce motion on, clicking the other tab draws the new page over the old one at full opacity, and they stay overlapped until the card closes. The old page's buttons are visible but do nothing.
- **Expected:** The new page replaces the old one at once.
- **Steps:** 1. Settings → General → Reduce motion on. 2. Start a Focus timer and play music. 3. Open the Now card and click Media (or Focus).
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code and confirmed by a second reviewer; not tried live
- **Notes:** `src/app/desktop_clock/island.rs:302-304` `slide()` returns full opacity for every page when motion is off, and `row()` (`:416-420`) returns 1 for the previous page while `switching()` stays true; `paint/grown.rs:261-268` then draws both. The existing test only checks the new page. Suggested fix: with motion off, `slide()` gives 0 for any card other than the current one.

### [P2] Near the left or right edge, the floating island's Today card and wide alerts are cut off
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** The Today card (calendar plus notifications) is 644 px wide and centred on the pill. With the floating pill near a side edge, up to about 84 px of it falls off the monitor (or onto the next one): at the right edge both month arrows and the last two weekday columns, at the left edge the start of the notification list. Alerts up to 672 px wide lose about 100 px the same way.
- **Expected:** The card and banners stay on the monitor that holds the pill.
- **Steps:** 1. Undock the island (or use a desktop without a top bar). 2. Drag the pill to the right edge. 3. Click it to open the Today card with notifications on.
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code and confirmed by a second reviewer; not tried live
- **Notes:** `src/app/desktop_clock/x11/serve.rs:1056`: `gx = x + PILL_W/2 - grown_w/2` is never clamped to the monitor; `card_left` (`paint/mod.rs:112-114`) only clamps inside the 680 px window. Suggested fix: clamp `gx` to the monitor and pass the offset into the capsule x used by `grown()` and every `*_hit`, so drawing and clicks stay in step. Two finders reported this.

### [P2] With the floating pill low on the screen, banners and cards open far above it and the pill vanishes
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** If the floating pill sits in the bottom ~440 px of the monitor, a banner, an alert or a card opens up to ~390 px higher, in the middle of the screen, while the pill is drawn empty. On 1080p a banner shows at y=640 for a pill at y=1032. Moving the pointer up to a Media or Focus card leaves the held area, so the card can close on the way.
- **Expected:** Banners and cards grow from the pill where it is (upwards when there is no room below).
- **Steps:** 1. Undock the island and drag the pill near the bottom of the screen. 2. Receive a notification, get an alert, or click the Now zone.
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code and confirmed by a second reviewer; not tried live
- **Notes:** `x11/serve.rs:1056` `gy = y.min(d.h - grown_h)` with GROWN_H 440, while `paint/grown.rs:142` always draws the shape at the top of the grown window. `Desktop::place` (`x11/desktop.rs:208-218`) lets the pill go down to `d.h - 48`. Same fix area as the edge entry above.

### [P2] A dead or disconnected island still counts as on screen, so security alerts and eye-break warnings are swallowed
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** If the island's thread panics, hangs, or loses its X connection (GNOME Shell restart), the app keeps believing the island is showing. Monitor alerts, eye-break warnings and Share offers are handed to it and never appear; later alerts queue behind them. Nothing tells the user. After a panic this lasts until Sauron restarts.
- **Expected:** When the island stops drawing, alerts fall back to their own windows at once.
- **Steps:** 1. Island shown. 2. Make its thread stop: restart GNOME Shell (Alt+F2, r), or trigger the known freeze (click a notification of a closed app with a FIFO `.desktop` file). 3. Trigger a Monitor alert (e.g. a remote login).
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code and confirmed by a second reviewer; not tried live
- **Notes:** Panics on the island thread are not caught and only end the event stream; `Event::Failed` is sent only when `run()` returns Err (`desktop_clock/mod.rs:115-118`). On a lost connection `x11/mod.rs:99-115` waits to reconnect without sending `Shown(false)`. `island_shows()` (`desktop_clock/tools.rs:53-57`) then routes alerts in `src/app/alerts.rs:155-172`. Suggested fix: send `Shown(false)` before reconnecting, catch panics (or treat a closed stream as Failed), and give asks a heartbeat. Makes the existing island-freeze entries worse. Two finders reported this.

### [P3] A notification click can start a different installed app
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** The desktop entry to start is matched loosely from the app name the notification gives, or from its `desktop-entry` hint (hidden entries included). Any notification sender can make a click start any installed app, plainly, with no arguments.
- **Expected:** ? Match only entries clearly tied to the sender.
- **Environment:** dev `ede8101`; found by reading the code
- **Notes:** `desktop_file_for` / `launch` in `notify.rs`. Small impact.
- **Code now:** src/app/desktop_clock/notify/apps.rs:86-173; notify/parse.rs:75-84 (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P3] `gtk-launch` and `gio` are started through the user's PATH
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** Both are started with `std::process::Command::new`, not `sauron::tools::command`, against the repo's own rule (`src/tools.rs`: the user's PATH is never used). There is also no `--` before the app id, and `bus_name()` accepts a leading `-`.
- **Expected:** Use `sauron::tools::command` and pass `--`.
- **Environment:** dev `ede8101`: `notify.rs:555` (`gio`), `:621` (`gtk-launch`)
- **Code now:** src/app/desktop_clock/notify/apps.rs:190 (gio), :256 (gtk-launch), :215-224 (bus_name) (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P3] The island runs `gsettings get` every 3 seconds
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** Whenever the island isn't hiding banners (e.g. all night while the screen is locked), `GnomeBanners::sync` starts a `gsettings` process every 3 s on the drawing thread: about 28k processes a day, each able to stall drawing up to 2 s. `GnomeClock::read` also runs 4 every minute.
- **Expected:** Watch the setting (dconf over D-Bus or `gsettings monitor`) instead of polling.
- **Environment:** dev; `notify.rs:1206`, `:1358-1363`
- **Code now:** src/app/desktop_clock/notify/banners.rs:221,373-385; x11/serve.rs:835-839,972-975; x11/desktop.rs:246-259 (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P3] A notification click waits on the X server with no timeout
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** Each click opens a new X connection to read the server's time and waits for a reply with no timeout, on the drawing thread. In practice the reply is instant, but a stuck X server would freeze the island.
- **Environment:** dev `ede8101`; `server_time()` in `x11.rs:750-776`
- **Code now:** src/app/desktop_clock/x11/apps.rs:97-129, called at :150 (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P3] The wallpaper is decoded again on every display change
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** Every RandR or `_NET_WORKAREA` change rebuilds the island right away, and each rebuild starts a thread that decodes the full wallpaper for the frosted glass (each lives up to 30 s). There is no throttle.
- **Ask:** How often does mutter rewrite `_NET_WORKAREA` in practice?
- **Environment:** dev; `x11.rs:1146`, `:1414-1419`; `behind.rs:74-77`, `:403-435`
- **Code now:** src/app/desktop_clock/x11/serve.rs:132,235-243; x11/mod.rs:96-99; behind.rs:70-90,435-467 (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P3] "Clear all" also deletes notifications that arrive during its slide-out
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** With motion on, Clear all slides the list out for about 320 ms and only then empties the tray. A notification that arrives in that window joins the list, slides out and is removed. Banners are quiet while the card is open, so it is never seen.
- **Expected:** Clear all removes only what was in the list when it was clicked.
- **Steps:** 1. Open the Today card with notifications. 2. Click Clear all. 3. A notification arrives within ~0.3 s.
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code and confirmed by a second reviewer; not tried live
- **Notes:** `x11/serve.rs:357-361` records the leaving group; `x11/list.rs:147-153` later calls `tray.dismiss_app("")`, and for the empty app `notify/tray.rs:249` removes everything. Suggested fix: snapshot the keys at the click and remove only those.

### [P3] An island alert can lose its "Dismiss all" button when the labels are too wide
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** Alert buttons that do not fit the banner are dropped, not shrunk. A camera or microphone alert ("Leave it running") with others waiting shows only "Leave it running" and "Show activity"; "Dismiss all" is neither drawn nor clickable, so each queued alert must be answered one by one.
- **Expected:** All buttons fit, or the last one is kept by shortening the others.
- **Steps:** 1. Fallback UI font (DejaVu Sans; no Inter, Cantarell, Liberation Sans). 2. A camera alert while another alert waits.
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code and confirmed by a second reviewer; not tried live
- **Ask:** Which UI font do the cluster machines have installed?
- **Notes:** `paint/banner.rs:221-234` `ask_buttons` breaks at the first button past 386 px; `ask_hit` uses the same list. Measured: about 393 px with DejaVu Sans at 12 px.

### [P3] Fullscreen detection is wrong with two monitors
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** Only the focused window is checked. (a) A fullscreen video on the primary monitor gets the island back on top as soon as focus moves to a window on the other monitor. (b) A fullscreen game on the secondary monitor hides the primary monitor's island, and alerts fall back to their own windows.
- **Expected:** The island hides only when a fullscreen window covers its own monitor.
- **Steps:** 1. Two monitors. 2. Fullscreen video on the primary, then click a window on the secondary (or the reverse).
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code and confirmed by a second reviewer; not tried live
- **Ask:** Is anyone using Sauron with two monitors?
- **Notes:** `x11/desktop.rs:148-167` reads `_NET_ACTIVE_WINDOW` only and ignores which monitor the window is on.

### [P3] Critical notifications show twice, and low-urgency ones get a banner GNOME would not show
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** GNOME still shows critical banners (battery critically low, `notify-send -u critical`) even with banners off, so the island's banner appears at the same time. Low-urgency notifications get an island banner although GNOME never banners them.
- **Expected:** Critical ones show once; low-urgency ones go to the list without a banner, as in GNOME.
- **Steps:** 1. Island notifications on. 2. `notify-send -u critical test`, then `notify-send -u low test`.
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code and confirmed by a second reviewer; not tried live
- **Notes:** `notify/parse.rs:72` does not use the urgency. Checked against GNOME Shell 42.9 `messageTray.js`, which skips LOW and always shows CRITICAL.

### [P3] Notifications that arrive while the island shows an alert never get a banner
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** While an alert, eye-break note or Share offer is on the island, new notifications go only to the list with a dot. After the alert is answered they are not shown either; GNOME's banners stay off. A security alert stays until answered, so a whole afternoon of messages can be missed.
- **Expected:** They wait and peek out once the alert is answered.
- **Steps:** 1. Get a Monitor alert and leave it. 2. Receive chat messages. 3. Answer the alert.
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code and confirmed by a second reviewer; not tried live
- **Notes:** `x11/serve.rs:831` sets `quiet` when an ask shows, and `notify/tray.rs:68` returns before queueing a quiet notification.

### [P3] Notifications closed by their app, or in GNOME's list, stay on the island as unseen
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** When an app withdraws a notification (e.g. a chat read on another device) or the user dismisses it in GNOME's list, the island keeps it and the dot stays lit. Only GTK apps' withdrawals are followed.
- **Expected:** The island removes notifications that are closed elsewhere.
- **Steps:** 1. A freedesktop-notification app calls CloseNotification (or close it in GNOME's list). 2. Look at the island.
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code and confirmed by a second reviewer; not tried live
- **Notes:** `notify/listen.rs:28-33`: no rule for `CloseNotification` or the `NotificationClosed` signal; `Heard::Gone` only comes from GTK RemoveNotification.

### [P3] GNOME Shell's own notifications disappear while the island hides GNOME's banners
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** Notifications GNOME Shell makes itself (Screenshot captured, "X is ready") never go over D-Bus, so the island never hears them, and GNOME's banner is hidden. The user sees nothing.
- **Expected:** These still show, either from GNOME or on the island.
- **Steps:** 1. Island notifications on. 2. Press PrtSc.
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code and confirmed by a second reviewer; not tried live
- **Ask:** Is losing the screenshot banner acceptable, or should the island read GNOME's list too?
- **Notes:** Checked against GNOME Shell 42.9 `screenshot.js`, which calls `source.showNotification` inside the shell. Related: `notify/banners.rs:215`. Fix is a design question (e.g. leave banners on for the shell's own sources is not possible through `show-banners`).

### [P3] The island shows notifications sent to any bus name, even ones GNOME never received
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** Any program can send a Notify (or GTK AddNotification) to some other bus name, even its own; the desktop rejects it, but the island shows a banner with whatever app name, picture and click target the caller chose. A sandboxed app without notification permission can put banners on screen this way.
- **Expected:** The island shows only notifications the notification server accepted.
- **Steps:** 1. Send `org.freedesktop.Notifications.Notify` to `org.freedesktop.DBus` or your own unique name. 2. The island shows it.
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code and confirmed by a second reviewer; not tried live
- **Notes:** `notify/listen.rs:28-33` match rules have no `destination=`; the loop (`:404-454`) checks only interface and member. Suggested fix: add the destination to the rules, or show a notification only after the server's method return.

### [P3] Stopping the island or quitting can freeze the window for several seconds
- **Area:** Island & notifications
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** The lock for GNOME's banner setting is held while `gsettings` runs (up to 2 s per call). If gsettings is slow, turning the island off, Turn off Sauron, or an island failure blocks the window for up to about 10-16 s.
- **Expected:** The window never waits on gsettings.
- **Steps:** 1. Island hiding GNOME's banners. 2. Slow dconf (busy or a slow home at login). 3. Turn the island off in Settings.
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code and confirmed by a second reviewer; not tried live
- **Notes:** `notify/banners.rs:395` keeps the lock through `apply()`; `restore_gnome_banners()` (`:204-214`) runs on the UI thread. Related: [P3] gsettings every 3 seconds.

## Log time & Attendo

### [P2] Attendo sign-in or refresh may fail on pages with embedded frames
- **Area:** Log time & Attendo
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** The sign-in window's site allow-list is applied to every navigation, including iframes. If the 42 sign-in page embeds a third-party frame (a captcha, `about:blank`), sign-in would be impossible; the same on the profile page would end every refresh as "blocked".
- **Expected:** Only main-frame navigations are restricted; blocked frames are ignored, not fatal.
- **Steps:** ? (depends on the live site)
- **Environment:** dev; `src/app/attendo/profile.py:340-363`; not checked against the live site
- **Ask:** Has anyone signed in to Attendo through Sauron recently? Does the 42 sign-in page show a captcha or other embedded frame?
- **Notes:** Would be P1 if confirmed. A related hardening note: the response policy does not cancel downloads (`profile.py:344-348`).
- **Code now:** src/app/attendo/profile.py:376-399 (policy), :247-252 (navigation_allowed) (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P2] An unreadable `settings.ini` signs you out of Attendo
- **Area:** Log time & Attendo
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** If `settings.ini` can't be read (I/O error, symlink, wrong permissions) or `clock_attendo_linked` is invalid, Sauron starts with default settings, sees Attendo as "not linked", and deletes the whole saved Attendo sign-in folder. The user has to sign in again; saved hours (`attendo-days.tsv`) survive.
- **Expected:** The sign-in is only deleted when Sauron knows a first sign-in was left unfinished.
- **Steps:** 1. Link Attendo. 2. Make `settings.ini` unreadable. 3. Start Sauron.
- **Environment:** dev; found by reading the code
- **Notes:** `src/main.rs:152-157` falls back to `Config::default()`; `src/app/attendo/mod.rs:390-394` runs the orphan cleanup. Suggested fix: clean up only when the config loaded cleanly, or mark an unfinished first sign-in with a file.
- **Code now:** src/main.rs:152-157; src/app/attendo/mod.rs:56-60; attendo/helper.rs:137-139 (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P2] "Erase hours" / "Keep hours" on the Disconnect sheet do nothing during a sync
- **Area:** Log time & Attendo
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** If a background refresh starts while the Disconnect sheet is open, clicking Erase or Keep closes the sheet but nothing happens, with no feedback, and a stale `erase_days = true` is left behind.
- **Expected:** The buttons are disabled while syncing, or the sheet waits.
- **Steps:** 1. Open the Disconnect sheet. 2. Wait for a background refresh to start. 3. Click Erase hours.
- **Environment:** dev; reproduced with a test (normal erase path works)
- **Notes:** `src/app/update/mod.rs:658-662`, `src/app/attendo/mod.rs:688-696`, `src/app/view/modals.rs:1348-1372`.
- **Code now:** src/app/update/mod.rs:682-686; src/app/attendo/mod.rs:105-112,192-198; src/app/view/modals/forms.rs:476-503 (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P3] The Home Log time card can show a different week total than the Log time page
- **Area:** Log time & Attendo
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** Home uses its own way of mixing Attendo's hours with the local log: it takes Attendo's number even when it is lower, and ignores the hours kept after Disconnect > Keep hours. So Home can show a different "this week" total and bars than the Log time page, Settings and the island.
- **Expected:** Every place shows the same totals.
- **Steps:** 1. Attendo linked, with a day Attendo counts lower than the local log; or Settings > Log time > Disconnect > Keep hours. 2. Compare Home with the Log time page.
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code; a second reviewer found it likely but could not trace every step
- **Ask:** Does anyone see different week totals on Home and on Log time?
- **Notes:** `src/app/view/home/cards.rs:156`, `cards_big.rs:97` use `log_hours()` / `resolve_as`, unlike the Log time page.

### [P3] If the Log time store cannot be opened, SIGTERM and SIGHUP are ignored for the whole run
- **Area:** Log time & Attendo
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** The signal handler is installed before the Log time store opens. If opening fails (wrong owner or mode on the data folder, a full home on first run), the thread that reacts to the signal never starts, so `pkill` does nothing and the logout cleanup (vault flush and unmount) never runs.
- **Expected:** Signals still end Sauron cleanly when Log time can't start.
- **Steps:** 1. Make `~/.local/share/sauron/logtime` unusable (e.g. a file in its place). 2. Start Sauron. 3. `pkill sauron`.
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code and confirmed by a second reviewer; not tried live
- **Notes:** `src/logtime/watcher.rs:113-115`: `install_signal_hooks()` then `Store::open(..)?` returns before the reader thread starts. Related: [P1] GNOME's banners stay off after logout.

## Face unlock & unlock methods

### [P2] Learned looks and single-picture unlock widen who face unlock accepts
- **Area:** Face unlock & unlock methods
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** With the new ArcFace setup, one camera picture at 0.60 or above unlocks, matched against up to 16 stored looks. A learned look may sit at 0.38 from the enrolled face, below the 0.40 threshold, so learning stretches what is accepted. The "Was this you?" prompt shows no picture. Example: a sibling almost matches; the owner types the password within 120 s and clicks Yes; the sibling's look now unlocks the vault. No liveness check.
- **Expected:** ? (security decision)
- **Environment:** dev; `src/face/mod.rs` (`anchor_floor`, `threshold`, `strong`), `src/face/session.rs:454-482`. Users upgrading with an old face setup keep main's rules.
- **Ask:** Product decision: keep, tighten, or document these rules?
- **Notes:** Options: raise `anchor_floor` to at least `threshold`; exclude learned looks from the single-picture match; show the near-miss picture (in memory only) in the prompt. `docs/unlock-methods.md` says nothing about thresholds, single-picture unlock or learning.
- **Code now:** src/face/mod.rs:117-155,225-249; src/face/session/verify.rs:57-61; src/app/view/modals/forms.rs:560-583 (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P2] The face model download can't be cancelled, and a stalled one waits up to 40 minutes
- **Area:** Face unlock & unlock methods
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** curl has `--max-time 600` but no stall detection, and there can be 4 attempts (mirror, restart, origin, restart). The setup dialog stays busy the whole time and can't be closed.
- **Expected:** A stalled download fails fast, or the user can cancel.
- **Steps:** 1. Start face setup on a very slow or stalled connection.
- **Environment:** dev; `src/face/models.rs:268-289`, `src/app/update/mod.rs:370`; not tried on a real network
- **Notes:** Suggested fix: `--speed-limit 1024 --speed-time 30`, and/or a Cancel action.
- **Code now:** src/face/models.rs:268-310 (curl args), :321-370 (attempt loop); src/tools.rs:78-105; src/app/view/face_setup.rs:93 (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P3] The camera preview panics on very small frames
- **Area:** Face unlock & unlock methods
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** `f32::clamp(32., largest)` panics when the frame's smaller side is under 32 px. The panic is swallowed in the colour preview thread and turns into a failed step in the infrared path; Sauron itself doesn't crash.
- **Environment:** dev; `src/face/preview.rs:72`; needs a camera that negotiates a tiny format
- **Notes:** Fix: `clamp(32f32.min(largest), largest)`.
- **Code now:** src/face/preview.rs:72 (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P3] A busy camera or a model download/load error counts as a failed face check
- **Area:** Face unlock & unlock methods
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** Errors that happen before any face is looked at (camera used by another app, models missing while offline, a model that fails to load) still count as failed checks. Each writes "Face check failed" to the audit log, and after five the user is told face unlock is paused after 5 failed tries.
- **Expected:** Only real face mismatches count; other errors say what went wrong.
- **Steps:** 1. Open another app that holds the IR camera. 2. Try face unlock five times.
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code and confirmed by a second reviewer; not tried live
- **Notes:** `src/vault/face.rs:894-919` skips the count only for the four exact strings in `camera_problem` (`:165-173`). Predates dev, but dev adds more such errors.

## Keyring & logins

### [P3] Old secrets stay in the login keyring until the next save, and a keyring test is out of date
- **Area:** Keyring & logins
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** On `dev`, only a save creates Sauron's own keyring. A user whose secrets are still in the always-unlocked login keyring keeps them there until something is saved; `main` moved them on first read. The skipped integration test `secrets_live_in_saurons_own_keyring_locked_between_uses` still expects the old behaviour and fails in a throwaway keyring session. No secret is lost: moves are copy, verify, then delete.
- **Expected:** ? Either update the test, or have an interactive read create Sauron's keyring and move the secret.
- **Environment:** dev; `src/face/keyring.rs:506`, `tests/integration/m1_vault.rs:834`; reproduced in a throwaway GNOME Keyring session
- **Notes:** The in-memory fake keyring has no concept of separate keyrings, which is why the unit tests didn't catch this.

## Vault (encrypted files, browsers/Chromium vaults, recovery, trash)
- **Code now:** src/face/keyring.rs:458-496; tests/integration/m1_vault.rs:857-900 (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P2] Browser caches are left unencrypted after logout
- **Area:** Vault
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** Chromium vault caches now live outside the vault in `~/.cache/<browser>/sauron/`. Logout unmounts the vault but never clears them, so unencrypted Code Cache and GPUCache (keyed by visited URLs) stay until the next unlock or lock. On shared machines where `~/.cache` points to a per-machine disk, the vault can be left with links to cache folders that no longer exist.
- **Expected:** Logout clears the moved caches, as locking does.
- **Steps:** 1. Open a protected Chromium browser. 2. Log out. 3. Look in `~/.cache/<browser>/sauron/`.
- **Environment:** dev; `src/vault.rs:967-1013` (`flush_on_logout`); found by reading the code
- **Notes:** Suggested fix: call `clear_caches` per mount in `flush_on_logout`, and have `unlink_caches` remove links to missing `*/sauron/` targets.
- **Code now:** src/vault.rs:968-1013 (flush_on_logout); src/browsers/mod.rs:372-377 (unlink_caches), :449+ (clear_caches) (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P3] Clearing a stale Chromium lock can race a browser that is starting
- **Area:** Vault
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** `clear_stale_lock` checks then deletes with no lock. If Chromium starts in between, Sauron can delete the new instance's `SingletonLock`/`SingletonSocket`, and a second launch could open a second instance on the same profile.
- **Environment:** dev; `src/browsers/mod.rs:413-422`, called from `refresh_browsers` (`helpers.rs:328`); small window, found by reading the code
- **Notes:** Fix: clear only in `launch()`, or re-read the link right before removing it.
- **Code now:** src/browsers/mod.rs:413-422, remove_lock :595-602; callers src/app/browser_guide.rs:171 (refresh_browsers, moved from helpers.rs) and src/browsers/launchers.rs:327 (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P3] The "browser is open on another computer" question replaces whatever popup is open
- **Area:** Vault (encrypted files, browsers/Chromium vaults, recovery, trash)
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** When a browser whose lock names another computer is launched, Sauron opens that question over anything, even mid-operation. A queued alert is lost, an update prompt is consumed until the next check, a phone unlock in progress is cancelled.
- **Expected:** It waits until the current popup closes, like the other prompts.
- **Steps:** 1. A protected Chromium browser last used on another cluster machine. 2. While another popup is open (or a phone unlock runs), click the browser's launcher.
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code and confirmed by a second reviewer; not tried live
- **Notes:** `src/app/update/browsers.rs:125-130` opens `Modal::BrowserLockedElsewhere` without checking `busy` or `modal`; the locked path just below does check. New on dev.

## Notes & tasks

### [P1] A task edit is lost and task editing stays paused until restart after Tasks.md was unreadable
- **Area:** Notes & tasks
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** If Tasks.md becomes unreadable (non-UTF-8, over 4 MiB, a symlink, chmod 000) and the user edits through the still-open task popup, the popup closes as if it saved but the edit is dropped. After the file is fixed, Sauron never reloads it, and the "Task editing is paused" banner stays until restart.
- **Expected:** The popup says editing is paused; once the file is readable again, tasks reload.
- **Steps:** 1. Open a task popup. 2. Make Tasks.md unreadable (e.g. `chmod 000`). 3. Edit the task's title or description and save. 4. Restore the file.
- **Environment:** dev; reproduced with a test
- **Notes:** `src/app/update/focus.rs:331` returns `Ok` without clearing `tasks_dirty`; `:578` reloads only when it is empty. The guard at `focus.rs:723` covers only some task messages. One edit lost in an edge case, so P1 rather than P0.
- **Code now:** src/app/update/focus/mod.rs:292-296 (save), :507-530 (tick/reload), :646-659 (guard) (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P2] A task title ending in `#word` turns into a list after save
- **Area:** Notes & tasks
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** A task titled "Fix issue #bug" with no list comes back after save and reload as title "Fix issue" in list `bug`.
- **Expected:** The title is kept as typed.
- **Steps:** 1. Create a task titled `Fix issue #bug` with no list. 2. Restart Sauron or reload.
- **Environment:** dev (on `main` any `#tag` anywhere did this); reproduced with a test
- **Notes:** `src/focus.rs:289-298` and `format_task_lines`. Fix: escape a trailing `#` when there is no list, or always write the list marker.
- **Code now:** src/focus/tasks.rs:245-255 (parse), :287-295 (format_task_lines) (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

### [P3] With an unreadable Tasks.md, the running Focus timer disappears from the Focus page and Home
- **Area:** Notes & tasks
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** If Tasks.md becomes unreadable while a Sprint or Pomodoro runs, the Focus page and Home card show only the "can't read Tasks.md" message. The timer keeps running and alerting, but its Pause and Reset buttons are gone; only the palette or the island can stop it.
- **Expected:** The timer stays visible and controllable; only task editing pauses.
- **Steps:** 1. Start a Sprint. 2. Make Tasks.md unreadable (e.g. invalid UTF-8). 3. Open Focus or Home.
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code and confirmed by a second reviewer; not tried live
- **Notes:** `src/app/view/focus.rs:589` and the Home Focus card return early on `Revision::Unreadable`. Related: [P1] task edit lost after Tasks.md was unreadable.

### [P3] A new task card with no title is still saved; after a reload its description lands on another task
- **Area:** Notes & tasks
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** Clicking + in a column creates an untitled task. If a description, step or list is added before a title, the save writes lines with no title. On reload they attach to the last task of the section above, or a phantom task named after the list appears.
- **Expected:** An untitled task is not written, or is written so it reloads as itself.
- **Steps:** 1. In Focus, click + in In Progress. 2. Type a description (no title) and wait a second. 3. Reload or restart.
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code and confirmed by a second reviewer; not tried live
- **Notes:** `src/app/update/focus/tasks.rs:294-334` (CreateTask) and `src/focus/tasks.rs:291` (format_task_lines). Related: [P2] title ending in `#word`.

## UI & sidebar

### [P1] The Ctrl+P palette opens without keyboard focus: typing and Enter do nothing
- **Area:** UI & sidebar (popups, blur, theme, command palette, dock setting, small displays)
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** Since the popup backdrop got its 50 ms hold, the palette's search field does not exist yet when Ctrl+P asks to focus it. Typed letters go nowhere and Enter runs nothing; only the arrows and Esc work. The focus request also takes focus away from what had it, e.g. the note editor. The user has to click the field. Regression from main.
- **Expected:** Ctrl+P opens with the cursor in the search field.
- **Steps:** 1. Any page, no popup open. 2. Press Ctrl+P. 3. Type a word and press Enter.
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code and confirmed by a second reviewer; not tried live
- **Notes:** `src/app/update/palette.rs:470` returns `operation::focus(PALETTE_FIELD)` in the same update where `sync_backdrop` (`update/mod.rs:48-78`) starts the hold; `src/app/view/palette.rs:186-189` draws only the scrim while the hold lasts, so the field is not in the tree. Suggested fix: send the focus task after the hold (e.g. on the first frame the field is drawn), or always build the field.

### [P3] Every window focus runs `gsettings` on the UI thread, and Reduce motion does not follow GNOME while the window is in the background
- **Area:** UI & sidebar (popups, blur, theme, command palette, dock setting, small displays)
- **Reports:** 1 (first seen 2026-12-16)
- **What happens:** Each time the window gains focus, the theme (no time limit) and GNOME's animation setting (2 s limit) are read by starting `gsettings` and waiting. A hung gsettings freezes the window. And while Sauron stays hidden, changing animations in GNOME does not reach Reduce motion (window or island) until the window is focused again.
- **Expected:** These settings are watched in the background, without blocking the window.
- **Steps:** 1. Leave Reduce motion at its default. 2. Keep Sauron hidden and change GNOME Settings > Accessibility > animations. 3. The island keeps the old behaviour.
- **Environment:** dev (uncommitted, 2026-12-16); found in the pre-push bug hunt by reading the code; a second reviewer found it likely but could not trace every step
- **Notes:** `src/app/update/mod.rs:184-189`; `src/app/system.rs:8-36` uses `.output()` with no timeout. Suggested fix: `gsettings monitor` or the settings portal on a thread. Two findings merged.

## Other / unclear

### [P3] The logging docs describe the wrong order for deleting the old detailed log
- **Area:** Other / unclear
- **Reports:** 1 (first seen 2026-12-15)
- **What happens:** `docs/logging-and-auditing.md:24` says the key goes first and the files stay while the keyring is locked. The code (`src/vault/old_log.rs:57-74`) deletes the files first, even while locked, and its own test asserts that.
- **Expected:** The docs match the code (the code's order is the safer one).
- **Environment:** dev
- **Code now:** docs/logging-and-auditing.md:24; src/vault/old_log.rs:25-75 (files moved in the 2026-12-16 refactor; still open as of the 2026-12-16 check)

## Requests & questions
- **Island notifications for upgraders:** the separate switch now exists (Settings → Island). Still to decide: should upgraders get the takeover on by default, or be asked? See the [P2] notification-takeover entry.
- **Model licence:** the InsightFace face models (det_500m, w600k_r50) are shared for non-commercial use and are mirrored by Sauron's release storage; `docs/unlock-methods.md` now credits InsightFace; the README credits still don't. Confirm redistribution is fine.
- **Missing tests:**
  - the notification listening loop, crash resilience, and path checks on notification data;
  - restoring GNOME's banners on SIGTERM;
  - Attendo `run_helper`: timeout and kill, output over 4 KiB, a process holding the pipe open;
  - the Disconnect-sheet erase path;
  - the WebKit navigation policy (needs a display).
