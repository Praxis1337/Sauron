use super::{off_runtime, App, Guide, Modal, Msg};
use iced::Subscription;
use sauron::{config::Config, net_watch::Watch, procs::Scan};
use std::{path::PathBuf, time::Duration};

/// How often the remote-connection and program checks look again. Half a
/// second keeps alerts prompt (each also takes about a second to reach the
/// screen) while letting Sauron sleep between looks.
const SCAN_EVERY: Duration = Duration::from_millis(500);

impl App {
    pub fn subscription(&self) -> Subscription<Msg> {
        Subscription::batch([
            self.clock_subscription(),
            iced::system::theme_changes().map(Msg::SystemThemeChanged),
            super::system::desktop_look_watch(),
            // The keyring was locked when the old face profile was to move.
            if self.profile_deferred {
                iced::time::every(Duration::from_secs(60)).map(|_| Msg::ProfileRetry)
            } else {
                Subscription::none()
            },
            // A protected browser closing locks its folder.
            Subscription::batch(
                self.open_dirs
                    .iter()
                    .filter(|d| sauron::browsers::for_profile(&self.p.home_dir, d).is_some())
                    .cloned()
                    .map(browser_watch),
            ),
            // The setup waits for chosen browsers to close.
            if matches!(self.modal, Some(Modal::BrowserSetup(Guide::Check)))
                && !self.guide_open.is_empty()
            {
                iced::time::every(Duration::from_secs(2)).map(|_| Msg::GuideRecheck)
            } else {
                Subscription::none()
            },
            // Talking to the phone, while a request is under way.
            match &self.phone {
                Some(run) if run.failed.is_none() => phone_watch(run.id, run.job.clone()),
                _ => Subscription::none(),
            },
            // Unencrypted backups: a reminder at most once a day.
            iced::time::every(Duration::from_secs(3600)).map(|_| Msg::BackupReminder),
            // Another launch of Sauron asking this copy to show itself. The
            // wait never ends on its own, so it runs on its own thread: on
            // Tokio's blocking pool it would hold up quitting forever.
            Subscription::run(|| {
                iced::futures::stream::unfold((), |()| async {
                    use sauron::instance::Request;
                    match off_runtime("other copies", sauron::instance::wait_for_request).await {
                        Ok(Some(Request::Show)) => Some((Msg::ShowWindow, ())),
                        Ok(Some(Request::Settings)) => Some((Msg::ShowSettings, ())),
                        Ok(Some(Request::Browser(id, args))) => {
                            Some((Msg::OpenBrowser(id, args), ()))
                        }
                        // Not listening: never produce anything.
                        _ => std::future::pending().await,
                    }
                })
            }),
            face_watch(self.p.clone()),
            if self.c.monitoring && self.c.watch_sessions {
                Subscription::batch([
                    session_watch(self.session_generation),
                    login_watch(self.user_name.clone()),
                    foreign_watch(),
                ])
            } else {
                Subscription::none()
            },
            if self.c.monitoring && self.c.watch_processes {
                // A fast scan every 500 ms (about 0.2 ms each, a full one
                // every 2 s); the app hears only about changes.
                Subscription::run_with(
                    ("screen-sharing programs", self.process_generation),
                    |&(_, generation)| {
                        iced::futures::stream::unfold(
                            (sauron::procs::Scanner::default(), None::<Result<Scan, ()>>),
                            move |(mut scanner, mut last)| async move {
                                loop {
                                    let joined = tokio::task::spawn_blocking(move || {
                                        let result = scanner.scan();
                                        (scanner, result)
                                    })
                                    .await;
                                    let result;
                                    (scanner, result) =
                                        joined.unwrap_or_else(|_| (Default::default(), Err(())));
                                    if last.as_ref() != Some(&result) {
                                        last = Some(result.clone());
                                        return Some((
                                            Msg::Processes(generation, result),
                                            (scanner, last),
                                        ));
                                    }
                                    tokio::time::sleep(SCAN_EVERY).await;
                                }
                            },
                        )
                    },
                )
            } else {
                Subscription::none()
            },
            if self.c.monitoring && self.c.screenshot_alerts {
                screenshot_watch(self.p.home_dir.clone())
            } else {
                Subscription::none()
            },
            if self.c.monitoring && self.c.device_alerts {
                device_watch()
            } else {
                Subscription::none()
            },
            if self.c.monitoring && self.tcp_enabled() {
                network_watch(std::sync::Arc::clone(&self.watch), self.c.clone())
            } else {
                Subscription::none()
            },
            if !cfg!(test) {
                Subscription::batch([
                    share_watch(),
                    logtime_watch(self.p.clone(), self.user_name.clone()),
                ])
            } else {
                Subscription::none()
            },
            iced::time::every(Duration::from_secs(1)).map(|_| Msg::Tick),
            iced::time::every(Duration::from_secs(30 * 60)).map(|_| Msg::AutoCheckUpdates),
            // Only noted, so a moving pointer redraws nothing.
            iced::event::listen_with(|e, _, _| {
                if matches!(e, iced::Event::Keyboard(_) | iced::Event::Mouse(_)) {
                    crate::app::update::updates::used();
                }
                None
            }),
            iced::event::listen_with(|e, _, _| match e {
                iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Tab),
                    modifiers,
                    ..
                }) => Some(Msg::Focus(modifiers.shift())),
                // Ctrl+P opens the unified command palette (commands, pages, notes).
                iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key: iced::keyboard::Key::Character(c),
                    modifiers,
                    ..
                }) if modifiers.control()
                    && !modifiers.shift()
                    && !modifiers.alt()
                    && !modifiers.logo()
                    && c.as_str().eq_ignore_ascii_case("p") =>
                {
                    Some(Msg::PaletteOpen)
                }
                // Ctrl+/ shows every shortcut (Settings › Keyboard).
                iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key: iced::keyboard::Key::Character(c),
                    modifiers,
                    ..
                }) if modifiers.control()
                    && !modifiers.alt()
                    && !modifiers.logo()
                    && c.as_str() == "/" =>
                {
                    Some(Msg::ShowShortcuts)
                }
                // The sidebar's search shows when it has the cursor.
                iced::Event::Mouse(iced::mouse::Event::ButtonPressed(
                    iced::mouse::Button::Left,
                )) if crate::app::NEW_SIDEBAR => Some(Msg::SideProbe),
                iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
                    iced::mouse::Button::Left,
                )) if crate::app::NEW_SIDEBAR => Some(Msg::SideRelease),
                // The mouse's side buttons go back and forward between pages.
                iced::Event::Mouse(iced::mouse::Event::ButtonPressed(
                    iced::mouse::Button::Back,
                )) => Some(Msg::SideBack),
                iced::Event::Mouse(iced::mouse::Event::ButtonPressed(
                    iced::mouse::Button::Forward,
                )) => Some(Msg::SideForward),
                iced::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(m))
                    if crate::app::NEW_SIDEBAR =>
                {
                    Some(Msg::SideCtrl(m.control()))
                }
                iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key: iced::keyboard::Key::Character(c),
                    modifiers,
                    ..
                }) if crate::app::NEW_SIDEBAR
                    && modifiers.control()
                    && c.len() == 1
                    && c.as_str() >= "1"
                    && c.as_str() <= "9" =>
                {
                    c.parse().ok().map(Msg::SideJump)
                }
                iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key: iced::keyboard::Key::Named(named),
                    modifiers,
                    ..
                }) if named != iced::keyboard::key::Named::Escape => match named {
                    iced::keyboard::key::Named::ArrowUp => Some(Msg::SideArrow(-1)),
                    iced::keyboard::key::Named::ArrowDown => Some(Msg::SideArrow(1)),
                    iced::keyboard::key::Named::ArrowLeft if modifiers.alt() => Some(Msg::SideBack),
                    iced::keyboard::key::Named::ArrowRight if modifiers.alt() => {
                        Some(Msg::SideForward)
                    }
                    _ => None,
                },
                iced::Event::Window(iced::window::Event::CloseRequested) => Some(Msg::Background),
                iced::Event::Window(iced::window::Event::Focused) => Some(Msg::WindowFocus(true)),
                iced::Event::Window(iced::window::Event::Unfocused) => {
                    Some(Msg::WindowFocus(false))
                }
                iced::Event::Window(iced::window::Event::Resized(size)) => Some(Msg::Resized(size)),
                iced::Event::Window(iced::window::Event::FileHovered(_)) => {
                    Some(Msg::ShareFileHovered(true))
                }
                iced::Event::Window(iced::window::Event::FilesHoveredLeft) => {
                    Some(Msg::ShareFileHovered(false))
                }
                iced::Event::Window(iced::window::Event::FileDropped(path)) => {
                    Some(Msg::ShareFileDropped(path))
                }
                iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                    ..
                }) => Some(Msg::Close),
                _ => None,
            }),
            // Home: a held widget lets go wherever the button comes up,
            // even outside the grid.
            if self.home.press.is_some() || self.home.drag.is_some() {
                iced::event::listen_with(|e, _, _| match e {
                    iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
                        iced::mouse::Button::Left,
                    )) => Some(Msg::HomeRelease),
                    _ => None,
                })
            } else {
                Subscription::none()
            },
            // Sidebar: a held pin follows the pointer until the button comes up.
            if self.side.drag.is_some() {
                iced::event::listen_with(|e, _, _| match e {
                    iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
                        Some(Msg::SideDragMove(position.y))
                    }
                    iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
                        iced::mouse::Button::Left,
                    )) => Some(Msg::SideDragEnd),
                    _ => None,
                })
            } else {
                Subscription::none()
            },
            // Focus: a pressed task card lets go wherever the button comes
            // up, even outside the columns.
            if self.focus.drag.is_some() {
                iced::event::listen_with(|e, _, _| match e {
                    iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
                        iced::mouse::Button::Left,
                    )) => Some(Msg::Flow(crate::app::update::focus::FocusMsg::CardRelease)),
                    _ => None,
                })
            } else {
                Subscription::none()
            },
            // Notes: Ctrl+N starts a new note (as shown in the New menu).
            if self.tab == sauron::cli::Tab::Notes
                && self.modal.is_none()
                && self.welcome.is_none()
                && self.palette.is_none()
            {
                iced::event::listen_with(|e, status, _| {
                    use crate::app::update::focus::FocusMsg;
                    use iced::keyboard::{key::Named, Key};
                    let iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                        key,
                        modifiers,
                        ..
                    }) = e
                    else {
                        return None;
                    };
                    let plain = !modifiers.alt() && !modifiers.logo();
                    match key {
                        // Ctrl+N a note, Ctrl+Shift+N a folder.
                        Key::Character(c)
                            if plain && modifiers.control() && c.eq_ignore_ascii_case("n") =>
                        {
                            Some(Msg::Flow(if modifiers.shift() {
                                FocusMsg::NewFolderIn(String::new())
                            } else {
                                FocusMsg::NewNote
                            }))
                        }
                        // Ctrl+E: Edit and Read, back and forth.
                        Key::Character(c)
                            if plain
                                && modifiers.control()
                                && !modifiers.shift()
                                && c.eq_ignore_ascii_case("e") =>
                        {
                            Some(Msg::Flow(FocusMsg::ToggleRead))
                        }
                        // F2 renames the open note, unless a field took it.
                        Key::Named(Named::F2)
                            if plain
                                && !modifiers.control()
                                && !modifiers.shift()
                                && status == iced::event::Status::Ignored =>
                        {
                            Some(Msg::Flow(FocusMsg::RenameOpen))
                        }
                        _ => None,
                    }
                })
            } else {
                Subscription::none()
            },
            // Notes: a pressed note lets go wherever the button comes up.
            if self.focus.note_drag.is_some() {
                iced::event::listen_with(|e, _, _| match e {
                    iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
                        iced::mouse::Button::Left,
                    )) => Some(Msg::Flow(crate::app::update::focus::FocusMsg::NoteRelease)),
                    _ => None,
                })
            } else {
                Subscription::none()
            },
            if self.animating() {
                // A frame each time the screen refreshes, only while something
                // moves: in step with the display, so motion doesn't stutter.
                iced::window::frames().map(|_| Msg::Frame)
            } else {
                Subscription::none()
            },
        ])
    }
}

/// Cluster LAN Share background service: UDP discovery + encrypted TCP listener.
fn share_watch() -> Subscription<Msg> {
    use iced::futures::SinkExt;
    Subscription::run(|| {
        iced::stream::channel(64, async move |mut output| {
            let (cmd_tx, mut ev_rx) = sauron::share::spawn_service(sauron::share::DEFAULT_PORT);
            let _ = output
                .send(Msg::ShareService(std::sync::Arc::new(cmd_tx)))
                .await;
            while let Some(ev) = ev_rx.recv().await {
                if output.send(Msg::ShareEvent(ev)).await.is_err() {
                    break;
                }
            }
        })
    })
}

/// How often Log time tries again when it couldn't start (a full disk).
const LOGTIME_RETRY: Duration = if cfg!(test) {
    Duration::from_millis(100)
} else {
    Duration::from_secs(30)
};

pub(super) fn logtime_watch(paths: sauron::config::AppPaths, user: String) -> Subscription<Msg> {
    use iced::futures::SinkExt;
    Subscription::run_with(
        Keyed(
            ("logtime watch", paths.data_dir.clone(), user.clone()),
            (paths, user),
        ),
        |Keyed(_, (paths, user))| {
            let paths = paths.clone();
            let user = user.clone();
            iced::stream::channel(32, async move |mut output| {
                let (_watcher, mut rx) = loop {
                    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
                    let send = move |snap, handle| {
                        let _ = tx.send((snap, handle));
                    };
                    // One that failed leaves no thread behind, and the next
                    // takes the place of its shutdown hook.
                    match sauron::logtime::watcher::watch(paths.clone(), user.clone(), send) {
                        Ok(watcher) => break (watcher, rx),
                        Err(_) => {
                            let _ = output.send(Msg::LogTimeNotKept).await;
                            tokio::time::sleep(LOGTIME_RETRY).await;
                        }
                    }
                };
                loop {
                    match rx.recv().await {
                        Some((snap, handle)) => {
                            if output
                                .send(Msg::LogTimeUpdated(Box::new(snap), handle))
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                        None => std::future::pending::<()>().await,
                    }
                }
            })
        },
    )
}

/// Screenshot alerts while subscribed: the X watcher on its own thread, and
/// the D-Bus watcher (screenshots GNOME takes for a program) as a task. Both
/// stop when the subscription ends (setting or monitoring turned off).
fn screenshot_watch(home: PathBuf) -> Subscription<Msg> {
    use iced::futures::SinkExt;
    use sauron::screenshots::{self, Event};
    /// Stops the D-Bus task with the subscription.
    struct AbortOnDrop(tokio::task::JoinHandle<()>);
    impl Drop for AbortOnDrop {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    Subscription::run_with(Keyed("screenshot watch", home), |keyed| {
        let home = keyed.1.clone();
        iced::stream::channel(64, async move |mut output| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let bus = tx.clone();
            let _dbus = AbortOnDrop(tokio::spawn(screenshots::watch_dbus(move |event| {
                let _ = bus.send(event);
            })));
            // GNOME's own screenshots and recordings, seen as their files appear.
            let files = tx.clone();
            let _saved = screenshots::watch_saved(&home, move |event| {
                let _ = files.send(event);
            });
            let _watcher = match screenshots::watch(move |event| {
                let _ = tx.send(event);
            }) {
                Ok(watcher) => Some(watcher),
                Err(why) => {
                    let _ = output.send(Msg::Screenshot(Event::Unavailable(why))).await;
                    None
                }
            };
            loop {
                match rx.recv().await {
                    Some(event) => {
                        let _ = output.send(Msg::Screenshot(event)).await;
                    }
                    // The watcher ended; stay subscribed without spinning.
                    None => std::future::pending::<()>().await,
                }
            }
        })
    })
}

/// Remote connections, checked every 500 ms in the background (reading two
/// small kernel tables); the app hears only about new connections and the
/// tables becoming unreadable or readable. Restarts when the watched ports
/// or log change.
fn network_watch(
    watch: std::sync::Arc<std::sync::Mutex<Watch>>,
    config: Config,
) -> Subscription<Msg> {
    let key = config.net_watch_key();
    Subscription::run_with(
        Keyed(("remote connections", key), (watch, config)),
        |keyed| {
            let (watch, config) = (std::sync::Arc::clone(&keyed.1 .0), keyed.1 .1.clone());
            iced::futures::stream::unfold((), move |()| {
                let (watch, config) = (std::sync::Arc::clone(&watch), config.clone());
                async move {
                    loop {
                        let (watch, config) = (std::sync::Arc::clone(&watch), config.clone());
                        let found = tokio::task::spawn_blocking(move || {
                            let shared = watch;
                            let mut watch = shared.lock().unwrap_or_else(|e| e.into_inner());
                            let previous = watch.unavailable;
                            let connected = watch.someone_connected();
                            let peers = watch.poll(&config);
                            let closed = std::mem::take(&mut watch.closed);
                            let ignored = std::mem::take(&mut watch.ignored);
                            let vnc_events = std::mem::take(&mut watch.vnc_events);
                            // Ignored connections closing need no word to
                            // the app: only their opening is counted.
                            let news = (previous != watch.unavailable
                                || connected != watch.someone_connected()
                                || !peers.is_empty()
                                || !closed.is_empty()
                                || !ignored.is_empty()
                                || !vnc_events.is_empty())
                            .then_some(Msg::Network {
                                previous,
                                peers,
                                closed,
                                ignored,
                                vnc_events,
                            });
                            // Asking a port what it is takes a moment: with
                            // the watch unlocked, so the app never waits.
                            let ask = watch.take_ask();
                            drop(watch);
                            if let Some(ask) = ask {
                                let answered = ask.run();
                                shared
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .answered(answered);
                            }
                            news
                        })
                        .await
                        .ok()
                        .flatten();
                        if let Some(news) = found {
                            return Some((news, ()));
                        }
                        tokio::time::sleep(SCAN_EVERY).await;
                    }
                }
            })
        },
    )
}

/// Camera and microphone changes while subscribed, from the watcher's own
/// thread; it stops when the subscription ends (setting or monitoring off).
fn device_watch() -> Subscription<Msg> {
    use iced::futures::SinkExt;
    Subscription::run(|| {
        iced::stream::channel(64, async move |mut output| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let _watcher = sauron::devices::watch(move |event| {
                let _ = tx.send(event);
            });
            loop {
                match rx.recv().await {
                    Some(event) => {
                        let _ = output.send(Msg::Devices(event)).await;
                    }
                    // The watcher couldn't start or ended; stay without spinning.
                    None => std::future::pending::<()>().await,
                }
            }
        })
    })
}

/// Remote user sessions while subscribed, watched on their own thread so a
/// long wait never stalls shutdown (dropping the Tokio runtime waits for every
/// `spawn_blocking` task to finish).
fn session_watch(generation: u64) -> Subscription<Msg> {
    use iced::futures::SinkExt;
    Subscription::run_with(("remote sessions", generation), |&(_, generation)| {
        iced::stream::channel(16, async move |mut output| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let _watcher = match crate::sessions::watch(move |result| {
                let _ = tx.send(result);
            }) {
                Ok(watcher) => Some(watcher),
                Err(_) => {
                    let _ = output.send(Msg::Sessions(generation, Err(()))).await;
                    None
                }
            };
            loop {
                match rx.recv().await {
                    Some(result) => {
                        let _ = output.send(Msg::Sessions(generation, result)).await;
                    }
                    // The watcher couldn't start or ended; stay without spinning.
                    None => std::future::pending::<()>().await,
                }
            }
        })
    })
}

/// Other accounts on a terminal or running watching tools, from the
/// watcher's own thread.
fn foreign_watch() -> Subscription<Msg> {
    use iced::futures::SinkExt;
    Subscription::run(|| {
        iced::stream::channel(64, async move |mut output| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let _watcher = sauron::foreign::watch(move |activity| {
                let _ = tx.send(activity);
            })
            .ok();
            loop {
                match rx.recv().await {
                    Some(activity) => {
                        let _ = output.send(Msg::Foreign(activity)).await;
                    }
                    None => std::future::pending::<()>().await,
                }
            }
        })
    })
}

/// One request to the phone, run on its own thread: its progress and result
/// come back as [`Msg::PhoneEvent`].
fn phone_watch(id: u64, job: sauron::phone::Job) -> Subscription<Msg> {
    use iced::futures::SinkExt;
    Subscription::run_with(Keyed(("phone", id), job), |keyed| {
        let (id, job) = (keyed.0 .1, keyed.1.clone());
        iced::stream::channel(16, async move |mut out| {
            let (send, mut events) = tokio::sync::mpsc::unbounded_channel();
            // Dropped with this stream, on Cancel: that ends the request.
            let _running = sauron::phone::start(job, move |event| {
                let _ = send.send(event);
            });
            while let Some(event) = events.recv().await {
                let _ = out.send(Msg::PhoneEvent(id, event)).await;
            }
            std::future::pending::<()>().await;
        })
    })
}

/// Which of `browsers` are running (have files open in their profile), with
/// their processes.
pub(super) fn running_browsers(
    home: &std::path::Path,
    browsers: &[&'static sauron::browsers::Browser],
) -> Vec<(&'static str, Vec<u32>)> {
    browsers
        .iter()
        .filter_map(|b| {
            let pids =
                sauron::browsers::users_of(std::path::Path::new("/proc"), &b.profile_dir(home));
            (!pids.is_empty()).then_some((b.id, pids))
        })
        .collect()
}

/// The thread that looks, every two seconds, whether protected browsers
/// still run. Each look only reads `/proc`, so the profiles share it.
static BROWSER_LOOKS: super::helpers::Worker = super::helpers::Worker::new();

/// Keep each profile's last observation while other profiles lock or unlock.
pub(super) fn browser_watch(profile: PathBuf) -> Subscription<Msg> {
    Subscription::run_with(("open browser", profile), |(_, profile)| {
        let profile = profile.clone();
        // It may have closed as an update restarted Sauron.
        let ran = sauron::updates::browser_ran(&profile);
        iced::futures::stream::unfold(ran, move |mut was_running| {
            let profile = profile.clone();
            async move {
                loop {
                    let checked = profile.clone();
                    if let Ok(running) = BROWSER_LOOKS
                        .run(move || {
                            !sauron::browsers::users_of(std::path::Path::new("/proc"), &checked)
                                .is_empty()
                        })
                        .await
                    {
                        if was_running && !running {
                            return Some((Msg::BrowserClosed(profile), false));
                        }
                        if running {
                            sauron::updates::browser_runs(&profile);
                        }
                        was_running = running;
                    }
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        })
    })
}

/// Logins recorded in /var/log/wtmp, the moment they're recorded.
fn login_watch(user: String) -> Subscription<Msg> {
    use iced::futures::SinkExt;
    Subscription::run_with(("wtmp logins", user), |(_, user)| {
        let user = user.clone();
        iced::stream::channel(16, async move |mut output| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let _watcher = sauron::logins::watch(user, move |login| {
                let _ = tx.send(login);
            })
            .ok();
            loop {
                match rx.recv().await {
                    Some(login) => {
                        let _ = output.send(Msg::Login(login)).await;
                    }
                    None => std::future::pending::<()>().await,
                }
            }
        })
    })
}

/// Writes to Sauron's own keyring file, by Sauron or by anything else. The
/// thread only ever waits, and ends with the subscription or with Sauron.
fn face_watch(p: sauron::config::AppPaths) -> Subscription<Msg> {
    use iced::futures::SinkExt;
    Subscription::run_with(Keyed("saved face", p), |keyed| {
        let mut watch = sauron::vault::face::Watch::new(&keyed.1);
        iced::stream::channel(4, async move |mut output| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let started = std::thread::Builder::new()
                .name("saved face".into())
                .spawn(move || {
                    while !tx.is_closed() {
                        if watch.wait(Duration::from_secs(60)) {
                            let _ = tx.send(());
                        }
                    }
                });
            if let Err(e) = started {
                eprintln!("Warning: the saved face is only checked once a minute ({e}).");
                loop {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    let _ = output.send(Msg::FaceTouched).await;
                }
            }
            while rx.recv().await.is_some() {
                let _ = output.send(Msg::FaceTouched).await;
            }
            std::future::pending::<()>().await
        })
    })
}

/// Subscription data identified by its key alone (`0`), carrying a value
/// (`1`) the watcher needs but that isn't part of its identity.
struct Keyed<K, T>(K, T);

impl<K: std::hash::Hash, T> std::hash::Hash for Keyed<K, T> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}
