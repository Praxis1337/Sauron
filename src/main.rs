mod app;
mod eye_popup;
mod glass_card;
mod icons;
mod layers;
mod picker;
mod popup;
mod sessions;
mod theme;
mod update_card;
mod wheel;
use sauron::audit::AuditLogger;
use sauron::cli::{parse_cli_args, version_text, CliAction, Tab};
use sauron::config::{AppPaths, Config};
use std::{process::ExitCode, time::Duration};

fn main() -> ExitCode {
    // Folder passwords pass through this process: no core dumps or crash
    // reports of its memory, and other programs of this account can't attach
    // to read it. Started programs (gocryptfs, the alert window) reset this.
    // SAFETY: plain system call with constant arguments.
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) };
    // Large buffers (a decoded wallpaper) go straight back to the system when
    // freed. Left alone, glibc raises this limit up to 32 MB after the first
    // one, and may keep the later ones for good. What a face check uses for
    // each picture is smaller, and stays quick to get.
    // SAFETY: only sets two of malloc's limits, before any thread starts.
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 8 << 20);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 8 << 20);
    }
    // Always report the process name as "sauron" in ps / top / System Monitor,
    // even when launched from a pre-rename `beaucold` or `screenguard` binary.
    // SAFETY: `PR_SET_NAME` reads a NUL-terminated string (at most 16 bytes
    // including NUL); `c"sauron"` is a static NUL-terminated C string literal.
    let name = c"sauron".as_ptr();
    unsafe { libc::prctl(libc::PR_SET_NAME, name, 0, 0, 0) };
    // Crashes are written to Sauron's folder, for the bug report.
    if let Ok(paths) = AppPaths::from_env() {
        sauron::report::record_crashes(paths.data_dir);
    }
    // Internal: the always-on-top alert window the running app opens.
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // Started from a terminal, Sauron carries on in the background unless
    // asked to stay (`--foreground`, for watching its output).
    // (A browser's own arguments are passed on untouched.)
    let foreground = args.first().map(String::as_str) != Some("--browser")
        && args.iter().any(|a| a == "--foreground");
    if foreground {
        args.retain(|a| a != "--foreground");
    }
    // A protected browser's app menu entry: `--browser <id> [arguments]`.
    if args.first().map(String::as_str) == Some("--browser") {
        match open_browser(&args[1..]) {
            Some(code) => return code,
            // Locked, and Sauron isn't running: start it to unlock.
            None => return run_gui(Tab::Home, foreground),
        }
    }
    match &args[..] {
        [flag, mode] if flag == "--alert" => return popup::run(mode, ""),
        [flag, mode, kind] if flag == "--alert" => return popup::run(mode, kind),
        // An older Sauron, still running after an update, names its button.
        [flag, mode, _, kind] if flag == "--alert" => return popup::run(mode, kind),
        [flag, mode] if flag == "--eye-break" => return eye_popup::run(mode, true),
        [flag, mode, phase] if flag == "--eye-break" && phase == "warn" => {
            return eye_popup::run_warning(mode)
        }
        [flag, mode, phase] if flag == "--eye-break" && phase == "once" => {
            return eye_popup::run(mode, false)
        }
        [flag] if flag == sauron::eye_comfort::gamma::GUARD_FLAG => {
            return sauron::eye_comfort::gamma::guard()
        }
        [flag, mode] if flag == "--update-card" => return update_card::run(mode),
        _ => (),
    }
    match parse_cli_args(args) {
        Ok(CliAction::PrintHelp) => {
            println!("{}", sauron::cli::usage_text());
            ExitCode::SUCCESS
        }
        Ok(CliAction::PrintVersion) => {
            println!("{}", version_text());
            ExitCode::SUCCESS
        }
        Ok(CliAction::RunGui { initial_tab }) => run_gui(initial_tab, foreground),
        Err(err) => {
            eprintln!("Error: {err}");
            ExitCode::from(2)
        }
    }
}

/// Start the window, unless another copy is already running for this account.
fn run_gui(initial_tab: Tab, foreground: bool) -> ExitCode {
    // One Sauron per account. After an update, the new copy starts
    // while the old one is still closing: wait for it, as long as its
    // slowest exit. At login, leave a running copy alone; otherwise show
    // it.
    let restarting = std::env::var_os("SAURON_RESTART").is_some()
        || std::env::var_os("BEAUCOLD_RESTART").is_some();
    // Only this start is a restart: what Sauron starts later (a browser,
    // which may start Sauron again) must not wait for a copy that isn't
    // closing. Still the only thread, so the environment can change.
    std::env::remove_var("SAURON_RESTART");
    std::env::remove_var("BEAUCOLD_RESTART");
    sauron::updates::hear_updated();
    if let Ok(open) = std::env::var(sauron::screenshots::HANDOVER) {
        std::env::remove_var(sauron::screenshots::HANDOVER);
        if restarting {
            sauron::screenshots::take_over(&open);
        }
    }
    let login = sauron::cli::started_at_login();
    let wait = if restarting {
        sauron::shutdown::RESTART_WAIT
    } else {
        Duration::ZERO
    };
    let claim = if !login && initial_tab == Tab::Settings {
        sauron::instance::claim_settings(wait)
    } else {
        sauron::instance::claim(wait, !login)
    };
    match claim {
        Ok(sauron::instance::Start::First) => (),
        Ok(sauron::instance::Start::Running { asked_to_show }) => {
            if asked_to_show {
                eprintln!("Sauron is already running; its window was brought forward.");
            } else {
                eprintln!("Sauron is already running.");
            }
            return ExitCode::SUCCESS;
        }
        // Running matters more than being the only copy.
        Err(e) => eprintln!("Warning: {e}; not checking for other running copies"),
    }
    // Started from a terminal: give it back at once and keep running on our
    // own, so closing the terminal doesn't stop Sauron. Done right after the
    // one-copy check (the child keeps its lock) and before any thread starts.
    if !foreground && from_terminal() {
        match detach() {
            Ok(()) => (),
            Err(e) => eprintln!("Warning: couldn't move to the background ({e}); staying here"),
        }
    }
    // However Sauron stops from here on (quitting, the session ending,
    // `pkill`, the display going away), what it changed outside itself is
    // put back. Armed after the fork above: it runs a thread that waits
    // for the stop signals. Leaving this function, by a return or a panic
    // in the window's loop (Quit, an update's restart, a crash, or the
    // display going away at a logout), drops `_undo`: the undoing for any
    // exit, and the logout's flushes too when the display is gone.
    let _undo = app::arm_shutdown();
    let (paths, moved) = match AppPaths::from_env() {
        Ok(p) => p.migrate_legacy(),
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    // Show Sauron's icon for its program file in Files; off the
    // main thread, since it starts a program and may write a file.
    {
        let paths = paths.clone();
        let _ = std::thread::Builder::new()
            .name(sauron::THREAD_NAME.into())
            .spawn(move || {
                sauron::desktop::show_icon_in_files(&paths.home_dir);
                // So can be deleting a big unencrypted copy.
                sauron::vault::clear_cut_short(&paths);
            });
    }
    // Copies an interrupted write left in Sauron's data folder.
    sauron::vault::remove_stale_data_temps(&paths);
    for note in &moved {
        eprintln!("{note}");
        let _ = AuditLogger::new(paths.audit_log.clone()).log_event("FOLDER_MIGRATION", note);
    }
    let config = match Config::load_at_start(&paths) {
        Ok((c, warnings, channel_migrated)) => {
            if !warnings.is_empty() {
                for w in &warnings {
                    eprintln!("Config warning: {w}");
                }
                let _ = AuditLogger::new(paths.audit_log.clone())
                    .log_event("CONFIG_WARNING", &warnings.join("; "));
            }
            if channel_migrated {
                match c.save_atomic(&paths) {
                    Ok(()) => {
                        let _ = AuditLogger::new(paths.audit_log.clone()).log_event(
                            "CHANNEL_MIGRATION",
                            "Moved update channel from dev to beta after update",
                        );
                    }
                    Err(e) => eprintln!("Warning: couldn't save migrated update channel: {e}"),
                }
            }
            c
        }
        Err(e) => {
            eprintln!("Warning: {e}; using default configuration");
            let _ = AuditLogger::new(paths.audit_log.clone())
                .log_event("CONFIG_WARNING", &e.to_string());
            Config::default()
        }
    };
    let (win_w, win_h) = config.ui.clamped_window_size();
    let window = iced::window::Settings {
        size: iced::Size::new(win_w, win_h),
        min_size: Some(iced::Size::new(
            sauron::config::MIN_WINDOW_WIDTH as f32,
            sauron::config::MIN_WINDOW_HEIGHT as f32,
        )),
        // Sauron draws its own macOS-style title bar.
        decorations: false,
        // See-through, so the window can have rounded corners like on macOS.
        transparent: true,
        position: iced::window::Position::Centered,
        // 128×128 RGBA, rendered from assets/sauron.png.
        icon: iced::window::icon::from_rgba(
            include_bytes!("../assets/sauron-128.rgba").to_vec(),
            128,
            128,
        )
        .ok(),
        // Lets the desktop match this window to sauron.desktop and its icon.
        platform_specific: iced::window::settings::PlatformSpecific {
            application_id: "sauron".into(),
            ..Default::default()
        },
        exit_on_close_request: false,
        // Started at login: run in the background from the first frame, with
        // no window flashing up. Opening Sauron again brings the window out.
        visible: !login,
        ..Default::default()
    };
    let settings = iced::Settings {
        fonts: vec![std::borrow::Cow::Borrowed(icons::FONT_BYTES)],
        default_font: iced::Font::with_name(theme::choose_fonts()),
        default_text_size: iced::Pixels(13.),
        ..Default::default()
    };
    // Started once; the state moves into the app.
    let start = std::sync::Mutex::new(Some((paths, config, initial_tab)));
    let run = iced::application(
        move || {
            let flags = start
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
                .expect("Sauron starts once");
            app::App::new(flags)
        },
        app::App::update,
        app::App::view,
    )
    .title(app::App::title)
    .theme(app::App::theme)
    // Nothing behind the backdrop, which rounds the window's corners.
    .style(|_, theme: &iced::Theme| iced::theme::Style {
        background_color: iced::Color::TRANSPARENT,
        text_color: theme.palette().text,
    })
    .subscription(app::App::subscription)
    .settings(settings)
    .window(window)
    .run();
    match run {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Whether this copy was started from a terminal.
fn from_terminal() -> bool {
    // SAFETY: isatty only inspects the given descriptors.
    (0..=2).any(|fd| unsafe { libc::isatty(fd) } == 1)
}

/// Carry on in a new background process, detached from the terminal: the
/// one started from the terminal says so and exits. Output goes to
/// /dev/null from then on (crashes still reach `crash.log`).
fn detach() -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    let null = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/null")?;
    // SAFETY: only this thread exists yet, so the child is a complete copy.
    match unsafe { libc::fork() } {
        -1 => Err(std::io::Error::last_os_error()),
        0 => {
            // SAFETY: plain system calls on descriptors this process owns.
            unsafe {
                libc::setsid();
                for fd in 0..=2 {
                    libc::dup2(null.as_raw_fd(), fd);
                }
            }
            Ok(())
        }
        child => {
            println!("Sauron is running in the background (pid {child}).");
            std::process::exit(0)
        }
    }
}

/// A protected browser's app menu entry (`--browser <id> [arguments]`): open
/// the browser if its profile is unlocked (or not protected); if it's
/// locked, ask the running Sauron to unlock it and open the browser.
/// `None` when Sauron isn't running: it has to start, to do just that.
fn open_browser(args: &[String]) -> Option<ExitCode> {
    let Some((id, rest)) = args.split_first() else {
        eprintln!("--browser needs a browser name, like --browser firefox.");
        return Some(ExitCode::from(2));
    };
    let Some(browser) = sauron::browsers::BROWSERS.iter().find(|b| b.id == id) else {
        eprintln!("Unknown browser: {id}");
        return Some(ExitCode::from(2));
    };
    let paths = match AppPaths::from_env() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            return Some(ExitCode::FAILURE);
        }
    };
    let opened = open_browser_with(&paths, browser, rest, || {
        sauron::instance::ask_to_open_browser(id, rest)
    });
    if opened.is_none() {
        std::env::set_var(
            "SAURON_OPEN_BROWSER",
            sauron::instance::encode_browser(id, rest),
        );
    }
    opened
}

/// [`open_browser`] for one browser; `ask` hands it to the running Sauron,
/// and is false when there is none.
fn open_browser_with(
    paths: &AppPaths,
    browser: &sauron::browsers::Browser,
    rest: &[String],
    ask: impl Fn() -> bool,
) -> Option<ExitCode> {
    // Its data: the whole profile, or parts of it encrypted by hand.
    // Unreadable: never take the browser for unprotected; Sauron handles
    // it (and says what's wrong).
    let folders = sauron::vault::browser_folders(paths, browser);
    // The vault is at work, maybe locking this browser's data: it never
    // starts meanwhile. The running Sauron opens it once that's done; with
    // none to ask (it's closing), this waits for it.
    let protected = folders.as_ref().is_ok_and(|f| !f.is_empty());
    let at_work = || protected && sauron::vault::at_work(paths);
    if at_work() {
        if ask() {
            return Some(ExitCode::SUCCESS);
        }
        let until = std::time::Instant::now() + Duration::from_secs(10);
        while at_work() && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let open = match &folders {
        Ok(folders) => {
            folders.is_empty()
                || sauron::vault::unlocked_dirs(paths)
                    .is_ok_and(|dirs| folders.iter().all(|f| dirs.contains(f)))
        }
        Err(_) => false,
    };
    // A lock naming another computer: Sauron asks before opening it.
    // One whose encrypted data was deleted can't start: Sauron says so.
    let orphaned = sauron::vault::orphaned(paths, &browser.profile_dir(&paths.home_dir));
    if open && !at_work() && !orphaned && browser.locked_elsewhere(&paths.home_dir).is_none() {
        return Some(match browser.launch(&paths.home_dir, rest) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        });
    }
    ask().then_some(ExitCode::SUCCESS)
}
