use super::*;
use std::{fs, path::Path};

/// A request as a client sends it; `swapped` for a client whose byte
/// order is the opposite of this machine's.
fn sent(opcode: u8, minor: u8, drawable: u32, w: u16, h: u16, swapped: bool) -> Vec<u8> {
    let s16 = |v: u16| if swapped { v.swap_bytes() } else { v }.to_ne_bytes();
    let s32 = |v: u32| if swapped { v.swap_bytes() } else { v }.to_ne_bytes();
    let mut r = vec![opcode, minor];
    r.extend_from_slice(&s16(5)); // 5 units = 20 bytes
    r.extend_from_slice(&s32(drawable));
    r.extend_from_slice(&[0; 4]); // x, y
    r.extend_from_slice(&s16(w));
    r.extend_from_slice(&s16(h));
    r.extend_from_slice(&s32(u32::MAX));
    r
}

fn request(opcode: u8, minor: u8, drawable: u32, w: u16, h: u16) -> Vec<u8> {
    sent(opcode, minor, drawable, w, h, false)
}

#[test]
fn finds_core_and_shm_screen_reads() {
    let mut data = request(GET_IMAGE, 2, 0x1e5, 1920, 1080);
    data.extend(request(130, SHM_GET_IMAGE, 0x1e5, 800, 600));
    data.extend(request(130, 3, 0x1e5, 10, 10)); // ShmPutImage: not a read
    let shm = Majors {
        shm: Some(130),
        ..Majors::default()
    };
    assert_eq!(
        image_reads(&data, false, shm),
        [
            Read {
                drawable: 0x1e5,
                width: 1920,
                height: 1080
            },
            Read {
                drawable: 0x1e5,
                width: 800,
                height: 600
            },
        ]
    );
    // Without MIT-SHM only the core request counts.
    assert_eq!(image_reads(&data, false, Majors::default()).len(), 1);
    // Truncated or nonsense data is ignored rather than misread.
    assert!(image_reads(&data[..10], false, shm).is_empty());
    assert!(image_reads(&[GET_IMAGE, 0, 0, 0], false, Majors::default()).is_empty());
}

/// A request with 32-bit `words` after its 4-byte header.
fn raw(opcode: u8, minor: u8, words: &[u32]) -> Vec<u8> {
    let mut r = vec![opcode, minor];
    r.extend_from_slice(&(1 + words.len() as u16).to_ne_bytes());
    for w in words {
        r.extend_from_slice(&w.to_ne_bytes());
    }
    r
}

#[test]
fn finds_copies_and_window_captures() {
    let majors = Majors {
        shm: Some(130),
        composite: Some(142),
        render: Some(139),
    };
    // CopyArea src=0x600001 dst=0x400002 gc, src x/y, dst x/y, 640x480.
    let copy = raw(
        COPY_AREA,
        0,
        &[
            0x600001,
            0x400002,
            0x400003,
            0,
            0,
            u32::from_ne_bytes({
                let mut b = [0; 4];
                b[..2].copy_from_slice(&640u16.to_ne_bytes());
                b[2..].copy_from_slice(&480u16.to_ne_bytes());
                b
            }),
        ],
    );
    let mut data = copy.clone();
    data.extend(raw(
        COPY_PLANE,
        0,
        &[0x600001, 0x400002, 0x400003, 0, 0, 0, 1],
    ));
    data.extend(raw(142, NAME_WINDOW_PIXMAP, &[0x600001, 0x400004]));
    data.extend(raw(142, 7, &[0x600001])); // another Composite request
    data.extend(raw(139, CREATE_PICTURE, &[0x400005, 0x600001, 0x21, 0]));
    data.extend(raw(139, 8, &[0, 0, 0, 0])); // a RENDER drawing request
    let reads = image_reads(&data, false, majors);
    assert_eq!(reads.len(), 4, "{reads:?}");
    assert!(reads.iter().all(|r| r.drawable == 0x600001), "{reads:?}");
    assert_eq!((reads[0].width, reads[0].height), (640, 480));
    // Without the extensions only the core copies count.
    assert_eq!(image_reads(&data, false, Majors::default()).len(), 2);
}

#[test]
fn only_other_programs_pixels_count() {
    let mask = 0x001f_ffff;
    let reader = 0x0060_0000;
    // Its own windows and pixmaps are its own business.
    assert!(!foreign(0x0060_0001, reader, mask));
    assert!(!foreign(0x0060_1234, reader, mask));
    // The root window (made by the server) and another program's window aren't.
    assert!(foreign(0x0000_03d6, reader, mask));
    assert!(foreign(0x0480_000b, reader, mask));
}

#[test]
fn reads_byte_swapped_clients() {
    let r = sent(GET_IMAGE, 2, 0x1e5, 1920, 1080, true);
    assert_eq!(
        image_reads(&r, true, Majors::default()),
        [Read {
            drawable: 0x1e5,
            width: 1920,
            height: 1080
        }]
    );
}

#[test]
fn one_alert_per_capture_not_per_frame() {
    let t = Instant::now();
    let mut throttle = Throttle::default();
    assert!(throttle.fresh(7, t));
    // A VNC server or screen share reading every frame stays one alert.
    for i in 1..100 {
        assert!(!throttle.fresh(7, t + Duration::from_millis(33 * i)));
    }
    // Another program is its own capture.
    assert!(throttle.fresh(8, t + Duration::from_secs(1)));
    // After a quiet spell, a new screenshot alerts again.
    assert!(throttle.fresh(7, t + Duration::from_secs(20)));
    // A program that quits hands its id to the next one: that's new too.
    throttle.forget(7);
    assert!(throttle.fresh(7, t + Duration::from_secs(21)));
}

/// Take screenshots while this runs to check detection on real hardware:
/// `cargo test --lib live_screenshot_watch -- --ignored --nocapture`
#[test]
#[ignore = "watches this machine's X display"]
fn live_screenshot_watch() {
    let watcher = watch(|event| println!("{event:?}")).unwrap();
    std::thread::sleep(Duration::from_secs(
        std::env::var("BC_WATCH_SECS").map_or(20, |s| s.parse().unwrap()),
    ));
    drop(watcher);
    std::thread::sleep(Duration::from_millis(200));
}

#[test]
fn the_portal_relay_is_not_a_second_screenshot() {
    let shell = Some("org.gnome.Shell.Screenshot");
    let portal = Path::new("/usr/libexec/xdg-desktop-portal-gnome");
    assert!(!reportable_caller(Some(portal), shell));
    // A program that renamed itself is still a different program file.
    assert!(reportable_caller(
        Some(Path::new("/tmp/xdg-desktop-portal-gnome")),
        shell
    ));
    assert!(reportable_caller(
        Some(Path::new("/usr/bin/python3")),
        shell
    ));
    assert!(reportable_caller(None, shell));
    // Only its relay to GNOME Shell is skipped, not portal calls it makes.
    assert!(reportable_caller(
        Some(portal),
        Some("org.freedesktop.portal.Screenshot")
    ));
}

#[test]
fn only_calls_that_start_a_capture_are_watched() {
    let watched = |interface: &str, member: &str| {
        let call = zbus::Message::method_call("/", member)
            .and_then(|m| m.interface(interface.to_owned()))
            .and_then(|m| m.build(&()))
            .unwrap();
        SCREENSHOT_CALLS.iter().any(|rule| {
            let rule = zbus::MatchRule::try_from(*rule).unwrap();
            rule.matches(&call).unwrap()
        })
    };
    let (shot, cast) = ("org.gnome.Shell.Screenshot", "org.gnome.Shell.Screencast");
    for member in [
        "Screenshot",
        "ScreenshotArea",
        "ScreenshotWindow",
        "InteractiveScreenshot",
    ] {
        assert!(watched(shot, member), "{member}");
    }
    assert!(watched(cast, "Screencast") && watched(cast, "ScreencastArea"));
    assert!(!watched(cast, "StopScreencast"), "stopping isn't recording");
    assert!(!watched(shot, "SelectArea") && !watched(shot, "FlashArea"));
    assert!(watched("org.freedesktop.portal.Screenshot", "Screenshot"));
    assert!(watched("org.freedesktop.portal.ScreenCast", "Start"));
}

/// Runs a bus of the test's own at `address`, never the desktop's. None
/// where dbus-daemon isn't installed.
fn own_bus(dir: &Path, address: &str) -> Option<std::process::Child> {
    let socket = dir.join("bus");
    let _ = fs::remove_file(&socket);
    let daemon = crate::tools::command("dbus-daemon")
        .args(["--session", "--nofork", "--nopidfile"])
        .arg(format!("--address={address}"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    while !socket.exists() && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(5));
    }
    Some(daemon)
}

#[test]
fn the_bus_is_watched_again_after_it_cuts_sauron_off() {
    let dir = std::env::temp_dir().join(format!("sauron-shot-bus-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let address = format!("unix:path={}", dir.join("bus").display());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let heard = std::cell::RefCell::new(Vec::new());
    // Asks for a screenshot until the watcher hears one. The asker is a
    // program of its own (dbus-send): Sauron's own requests don't count.
    let asked = || async {
        heard.borrow_mut().clear();
        let start = Instant::now();
        while heard.borrow().is_empty() && start.elapsed() < Duration::from_secs(10) {
            let _ = crate::tools::command("dbus-send")
                .arg(format!("--bus={address}"))
                .args([
                    "--type=method_call",
                    "--dest=org.gnome.Shell.Screenshot",
                    "/",
                ])
                .arg("org.gnome.Shell.Screenshot.Screenshot")
                .stderr(std::process::Stdio::null())
                .status();
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let heard = heard.borrow();
        matches!(heard.first(), Some(Event::Shot(_)))
    };
    let Some(mut bus) = own_bus(&dir, &address) else {
        eprintln!("no dbus-daemon here: skipped");
        let _ = fs::remove_dir_all(&dir);
        return;
    };
    let (before, after) = runtime.block_on(async {
        let watch = watch_bus(Some(&address), |e| heard.borrow_mut().push(e));
        let test = async {
            let before = asked().await;
            // The bus goes, and Sauron's connection with it.
            let _ = bus.kill();
            let _ = bus.wait();
            let again = own_bus(&dir, &address);
            let after = asked().await;
            if let Some(mut again) = again {
                let _ = again.kill();
                let _ = again.wait();
            }
            (before, after)
        };
        tokio::select! {
            _ = watch => unreachable!("it watches until dropped"),
            both = test => both,
        }
    });
    let _ = fs::remove_dir_all(&dir);
    assert!(before, "a request is heard");
    assert!(after, "and one after the bus came back");
}

/// Ask GNOME for screenshots while this runs:
/// `cargo test --lib live_dbus_watch -- --ignored --nocapture`
#[test]
#[ignore = "watches this machine's session bus"]
fn live_dbus_watch() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let secs = std::env::var("BC_WATCH_SECS").map_or(20, |s| s.parse().unwrap());
    runtime.block_on(async {
        let _ = tokio::time::timeout(
            Duration::from_secs(secs),
            watch_dbus(|event| println!("{event:?}")),
        )
        .await;
    });
}

/// Take a screenshot with PrintScreen while this runs:
/// `cargo test --lib live_saved_watch -- --ignored --nocapture`
#[test]
#[ignore = "watches this account's Pictures and Videos folders"]
fn live_saved_watch() {
    let secs: u64 = std::env::var("BC_WATCH_SECS").map_or(30, |s| s.parse().unwrap());
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
    let start = Instant::now();
    let watcher = watch_saved(&home, move |event| {
        println!("{:5.2}s {event:?}", start.elapsed().as_secs_f32())
    })
    .unwrap();
    std::thread::sleep(Duration::from_secs(secs));
    drop(watcher);
}

#[test]
fn recognises_gnomes_screenshots_and_recordings() {
    assert_eq!(
        gnome_capture("Screenshot from 2026-11-21 20-10-03.png"),
        Some(false)
    );
    assert_eq!(gnome_capture("Screenshot_20261121_201003.png"), Some(false));
    assert_eq!(
        gnome_capture("Screencast from 2026-11-21 20-10-03.webm"),
        Some(true)
    );
    assert_eq!(gnome_capture("holiday.jpg"), None);
    assert_eq!(gnome_capture(".Screenshot-tmp"), None);
    let home = std::env::temp_dir().join(format!("bc-dirs-{}", std::process::id()));
    fs::create_dir_all(home.join(".config")).unwrap();
    fs::write(
        home.join(".config/user-dirs.dirs"),
        "XDG_PICTURES_DIR=\"$HOME/Bilder\"\n",
    )
    .unwrap();
    let folders = CaptureFolders::of(&home);
    assert_eq!(folders.screenshots, home.join("Bilder/Screenshots"));
    let fallback = home.join("Videos/Screencasts");
    assert_eq!(folders.screencasts, fallback);
    // A new folder in Pictures may be "Screenshots" in another language;
    // recordings are only noticed in GNOME's own folder.
    let watched = |parent: &str, name: &str| {
        let parent = home.join(parent);
        folders.may_hold(&parent, &parent.join(name))
    };
    assert!(watched("Bilder", "Bildschirmfotos") && watched("Videos", "Screencasts"));
    assert!(!watched("Bilder", ".hidden") && !watched("Videos", "Holidays"));
    assert!(!watched("Bilder/Holidays", "Beach"));
    fs::remove_dir_all(&home).unwrap();
    let saved = Saved {
        path: "/h/Pictures/Screenshots/Screenshot from x.png".into(),
        recording: false,
    };
    assert!(saved
        .detail()
        .contains("saved as Screenshot from x.png. That is the PrintScreen key"));
    let recording = Saved {
        path: "/h/Videos/Screencasts/Screencast from x.webm".into(),
        recording: true,
    };
    assert!(recording
        .detail()
        .contains("screen recorder (Ctrl+Shift+Alt+R)"));
}

#[test]
fn describes_the_program() {
    let shot = Shot {
        pid: Some(42),
        uid: Some(1000),
        program: "xwd".into(),
        width: 1920,
        height: 1080,
    };
    assert_eq!(
        shot.detail(),
        "xwd took a picture of your screen (pid 42, uid 1000)"
    );
}

#[test]
fn only_installed_compositors_are_trusted_with_the_compositor_selection() {
    assert!(is_trusted_compositor_exe(Path::new("/usr/bin/gnome-shell")));
    assert!(is_trusted_compositor_exe(Path::new("/usr/bin/picom")));
    // Any client can grab _NET_WM_CM_S0: a lookalike name elsewhere isn't trusted.
    assert!(!is_trusted_compositor_exe(Path::new("/tmp/gnome-shell")));
    assert!(!is_trusted_compositor_exe(Path::new(
        "/home/u/.local/bin/picom"
    )));
    assert!(!is_trusted_compositor_exe(Path::new("/usr/bin/python3")));
}

#[test]
fn only_cards_sauron_opened_are_its_own() {
    use std::process::Command;
    let start = || Command::new("sleep").arg("30").spawn().unwrap();
    let (mut card, mut other) = (start(), start());
    let own = own_card(&card);
    assert!(is_own_card(card.id()));
    // The same program, not opened as a card: still reported.
    assert!(!is_own_card(other.id()));
    // An update's new copy is told, and forgets what was used again.
    let open = hand_over();
    assert!(open
        .split(',')
        .any(|c| c.starts_with(&format!("{}:", card.id()))));
    drop(own);
    assert!(!is_own_card(card.id()));
    take_over(&open);
    assert!(is_own_card(card.id()));
    take_over(&format!("{}:1,nonsense,:,", other.id()));
    assert!(!is_own_card(other.id()));
    for child in [&mut card, &mut other] {
        child.kill().unwrap();
        child.wait().unwrap();
    }
    assert!(!is_own_card(card.id()));
}

#[test]
fn gnomes_time_stamp_is_recognised_in_any_language() {
    let now = chrono::NaiveDate::from_ymd_opt(2026, 12, 27)
        .and_then(|d| d.and_hms_opt(10, 0, 5))
        .unwrap();
    let counts = |name: &str| stamped_capture(name, now);
    assert!(counts("Снимок экрана от 2026-12-27 10-00-00.png"));
    assert!(counts("스크린샷 2026-12-27 10-00-00.png"));
    assert!(counts("Screenshot from 2026-12-27 10-00-00-1.png"));
    assert!(counts("2026-12-27 10-00-00 のスクリーンショット.png"));
    for ordinary in [
        "holiday.png",
        "2026-12-27 10-00-00.png",
        "Photo 2026-12-27.png",
        "IMG_20261227_100000.png",
        "WhatsApp 2026-12-27 at 10.00.00.png",
        "Photo 2026-12-27 10-00-00.jpg",
        "Photo 2026-13-27 10-00-00.png",
        // An old screenshot, copied somewhere.
        "Снимок экрана от 2025-12-27 10-00-00.png",
        ".Снимок экрана от 2026-12-27 10-00-00.png",
    ] {
        assert!(!counts(ordinary), "{ordinary}");
    }
}

/// A home with a Pictures folder, watched, and what the watcher finds.
fn watched_home(
    name: &str,
) -> (
    std::path::PathBuf,
    SavedWatcher,
    std::sync::mpsc::Receiver<std::path::PathBuf>,
) {
    let home = std::env::temp_dir().join(format!("sauron-saved-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(home.join("Pictures")).unwrap();
    let (tx, found) = std::sync::mpsc::channel();
    let watcher = watch_saved(&home, move |event| {
        if let Event::Saved(saved) = event {
            let _ = tx.send(saved.path);
        }
    })
    .unwrap();
    (home, watcher, found)
}

const SOON: Duration = Duration::from_secs(20);

#[test]
fn a_screenshot_that_makes_its_folder_is_reported_once() {
    let (home, watcher, found) = watched_home("first");
    let folder = home.join("Pictures/Screenshots");
    // As GNOME does it: the folder, then the file straight after. Twice,
    // the folder deleted in between.
    for n in 1..=2 {
        fs::create_dir_all(&folder).unwrap();
        let day = chrono::Local::now().format("%Y-%m-%d %H-%M");
        let shot = |m: u32| folder.join(format!("Screenshot from {day}-{n}{m}.png"));
        fs::write(shot(1), b"png").unwrap();
        assert_eq!(found.recv_timeout(SOON).unwrap(), shot(1));
        fs::write(shot(2), b"png").unwrap();
        assert_eq!(found.recv_timeout(SOON).unwrap(), shot(2), "only once");
        fs::remove_dir_all(&folder).unwrap();
    }
    drop(watcher);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn screenshots_are_noticed_in_other_languages_but_ordinary_pictures_are_not() {
    let (home, watcher, found) = watched_home("languages");
    let stamp = chrono::Local::now().format("%Y-%m-%d %H-%M-%S");
    // The names in GNOME Shell's own translations.
    for (folder, words) in [
        ("Снимки экрана", "Снимок экрана от"),
        ("스크린샷", "스크린샷"),
        ("スクリーンショット", "Screenshot from"),
    ] {
        let folder = home.join("Pictures").join(folder);
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("holiday.png"), b"png").unwrap();
        fs::write(
            folder.join("Screenshot from 2020-01-01 10-00-00.png"),
            b"png",
        )
        .unwrap();
        let shot = folder.join(format!("{words} {stamp}.png"));
        fs::write(&shot, b"png").unwrap();
        assert_eq!(found.recv_timeout(SOON).unwrap(), shot);
        // One moved there isn't new, once the folder has been looked through.
        std::thread::sleep(Duration::from_millis(200));
        let elsewhere = home.join(format!("{words} {stamp}-1.png"));
        fs::write(&elsewhere, b"png").unwrap();
        fs::rename(&elsewhere, folder.join(elsewhere.file_name().unwrap())).unwrap();
        let next = folder.join(format!("{words} {stamp}-2.png"));
        fs::write(&next, b"png").unwrap();
        assert_eq!(found.recv_timeout(SOON).unwrap(), next);
    }
    drop(watcher);
    fs::remove_dir_all(home).unwrap();
}

/// Everything the watcher says until it reports `last`.
fn until(
    found: &std::sync::mpsc::Receiver<std::path::PathBuf>,
    last: &Path,
) -> Vec<std::path::PathBuf> {
    let mut before = Vec::new();
    loop {
        let path = found.recv_timeout(SOON).unwrap();
        if path == last {
            return before;
        }
        before.push(path);
    }
}

#[test]
fn an_old_screenshot_renamed_copied_or_edited_is_not_a_new_one() {
    let (home, watcher, found) = watched_home("old");
    let folder = home.join("Pictures/Screenshots");
    let away = home.join("elsewhere");
    for dir in [&folder, &away] {
        fs::create_dir_all(dir).unwrap();
    }
    let stamp = chrono::Local::now().format("%Y-%m-%d %H-%M-%S");
    let shot = |n: u32| folder.join(format!("Screenshot from {stamp}-{n}.png"));
    let pause = || std::thread::sleep(Duration::from_millis(300));
    fs::write(shot(1), b"png").unwrap();
    assert_eq!(found.recv_timeout(SOON).unwrap(), shot(1), "a real one");
    let mut wrong = Vec::new();
    let mut check = |what: &str, n: u32| {
        pause();
        fs::write(shot(n), b"png").unwrap();
        for path in until(&found, &shot(n)) {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            wrong.push(format!("{what}: {name}"));
        }
    };
    pause();
    fs::rename(shot(1), folder.join("Screenshot of the bug.png")).unwrap();
    check("renamed", 2);
    let old = away.join("Screenshot from 2026-11-21 20-10-03.png");
    fs::write(&old, b"png").unwrap();
    fs::copy(&old, folder.join(old.file_name().unwrap())).unwrap();
    check("an old one copied in", 3);
    fs::rename(&old, home.join("Pictures").join(old.file_name().unwrap())).unwrap();
    check("an old one moved in", 4);
    // An image viewer saves beside it, then puts it in its place.
    let draft = folder.join(".goutputstream-X1Y2Z3");
    fs::write(&draft, b"png").unwrap();
    fs::rename(&draft, shot(2)).unwrap();
    check("today's, cropped and saved", 5);
    drop(watcher);
    fs::remove_dir_all(home).unwrap();
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn a_folder_put_back_in_place_does_not_tell_its_old_screenshots() {
    let (home, watcher, found) = watched_home("swapped");
    let pictures = home.join("Pictures");
    let folder = pictures.join("Screenshots");
    fs::create_dir_all(&folder).unwrap();
    let old: Vec<String> = (10..15)
        .map(|n| format!("Screenshot from 2026-11-{n} 20-10-03.png"))
        .collect();
    let stamp = chrono::Local::now().format("%Y-%m-%d %H-%M-%S");
    let shot = |n: u32| folder.join(format!("Screenshot from {stamp}-{n}.png"));
    fs::write(shot(1), b"png").unwrap();
    assert_eq!(found.recv_timeout(SOON).unwrap(), shot(1));
    // A copy of it, just made, takes its place.
    let copy = home.join("copy");
    fs::create_dir(&copy).unwrap();
    for name in &old {
        fs::write(copy.join(name), b"png").unwrap();
    }
    fs::rename(&folder, home.join("before")).unwrap();
    fs::rename(&copy, &folder).unwrap();
    std::thread::sleep(Duration::from_millis(1200));
    fs::write(shot(2), b"png").unwrap();
    let wrong = until(&found, &shot(2));
    drop(watcher);
    fs::remove_dir_all(home).unwrap();
    assert!(wrong.is_empty());
}
