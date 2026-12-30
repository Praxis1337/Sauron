use super::*;
use std::collections::HashSet;

/// Use the camera or microphone while this runs:
/// `cargo test --lib live_device_watch -- --ignored --nocapture`
#[test]
#[ignore = "watches this machine's camera and microphone"]
fn live_device_watch() {
    let secs: u64 = std::env::var("BC_WATCH_SECS").map_or(10, |s| s.parse().unwrap());
    let start = Instant::now();
    let watcher =
        watch(move |event| println!("{:5.2}s {event:?}", start.elapsed().as_secs_f32())).unwrap();
    std::thread::sleep(Duration::from_secs(secs));
    drop(watcher);
}

#[test]
fn streaming_is_an_interface_leaving_alternate_setting_zero() {
    let sys = std::env::temp_dir().join(format!("bc-sys-{}", std::process::id()));
    let _ = fs::remove_dir_all(&sys);
    let usb = sys.join("devices/usb1/1-7");
    for iface in ["1-7:1.0", "1-7:1.1", "1-7:1.3"] {
        fs::create_dir_all(usb.join(iface)).unwrap();
        fs::write(usb.join(iface).join("bAlternateSetting"), " 0\n").unwrap();
    }
    let video = usb.join("1-7:1.2/video4linux/video2");
    fs::create_dir_all(&video).unwrap();
    // A video device's "device" is its interface; the USB device is above.
    std::os::unix::fs::symlink(usb.join("1-7:1.2"), video.join("device")).unwrap();
    fs::create_dir_all(usb.join("power")).unwrap();
    fs::write(usb.join("power/runtime_status"), "active\n").unwrap();
    fs::create_dir_all(sys.join("class/video4linux")).unwrap();
    std::os::unix::fs::symlink(&video, sys.join("class/video4linux/video2")).unwrap();
    // Awake because something checked it, but not streaming.
    assert!(camera_awake(&sys));
    assert!(!camera_streaming(&sys));
    // The infrared stream switched its interface to setting 7 (measured).
    fs::write(usb.join("1-7:1.3/bAlternateSetting"), " 7\n").unwrap();
    assert!(camera_streaming(&sys));
    fs::remove_dir_all(&sys).unwrap();
}

#[test]
fn capture_status_names_its_owner_only_while_open() {
    let running = "state: RUNNING\nowner_pid   : 1246297\ntrigger_time: 1.0\n";
    assert_eq!(capture_owner(running), Some(1246297));
    assert_eq!(capture_owner("closed\n"), None);
    assert_eq!(
        capture_owner("state: SETUP\nowner_pid   : 5\n"),
        None,
        "set up but not capturing"
    );
}

#[test]
fn reads_capture_streams_from_a_proc_tree() {
    let root = std::env::temp_dir().join(format!("bc-asound-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    for (pcm, status) in [
        ("card0/pcm0c/sub0", "state: RUNNING\nowner_pid   : 42\n"),
        ("card0/pcm0p/sub0", "state: RUNNING\nowner_pid   : 7\n"), // playback
        ("card1/pcm1c/sub0", "closed\n"),
    ] {
        fs::create_dir_all(root.join(pcm)).unwrap();
        fs::write(root.join(pcm).join("status"), status).unwrap();
    }
    assert_eq!(capture_owners(&root), [42]);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn reads_recording_streams_and_tells_microphone_from_speakers() {
    let short = "0\talsa_output.pci-0000_00_1f.3.analog-stereo.monitor\tmodule-alsa-card.c\ts16le 2ch 44100Hz\tSUSPENDED\n1\talsa_input.pci-0000_00_1f.3.analog-stereo\tmodule-alsa-card.c\ts16le 2ch 44100Hz\tRUNNING\n";
    let monitors = monitor_sources(short);
    assert_eq!(monitors, HashSet::from([0]));
    let outputs = "Source Output #2\n\tDriver: protocol-native.c\n\tSource: 1\n\tProperties:\n\t\tapplication.name = \"parec\"\n\t\tapplication.process.id = \"1355986\"\n\t\tapplication.process.binary = \"pacat\"\nSource Output #3\n\tSource: 0\n\tProperties:\n\t\tapplication.process.id = \"77\"\n\t\tapplication.process.binary = \"obs\"\n";
    let streams = recordings(outputs);
    assert_eq!(
        streams[0],
        Recording {
            index: 2,
            source: 1,
            pid: Some(1355986),
            binary: Some("pacat".into())
        }
    );
    let microphone: Vec<u32> = streams
        .iter()
        .filter(|r| !monitors.contains(&r.source))
        .map(|r| r.index)
        .collect();
    assert_eq!(
        microphone,
        [2],
        "the speaker recording is not the microphone"
    );
    assert!(recordings("").is_empty());
}

#[test]
fn a_stream_cannot_hide_its_process_id() {
    // An extra key starting with the same name doesn't replace the real one.
    let outputs = "Source Output #4\n\tSource: 1\n\tProperties:\n\t\tapplication.process.id = \"4242\"\n\t\tapplication.process.id_x = \"foo\"\n\t\tapplication.process.binary = \"spy\"\nSource Output #5\n\tSource: 1\n\tProperties:\n\t\tapplication.name = \"quiet\"\n";
    let streams = recordings(outputs);
    assert_eq!(streams[0].pid, Some(4242));
    assert_eq!(streams[0].binary.as_deref(), Some("spy"));
    // A stream with no process ID is still a recording, reported as pid 0.
    assert_eq!(streams[1].pid, None);
    let user = recording_user(&streams[1]);
    assert_eq!((user.pid, user.uid), (0, None));
    assert!(user.program.contains("didn't say"), "{}", user.program);
}

#[test]
fn sound_servers_are_known_by_their_program_file_not_their_name() {
    let proc = std::env::temp_dir().join(format!("bc-sound-{}", std::process::id()));
    for (pid, exe) in [
        ("10", "/usr/bin/pulseaudio"),
        ("11", "/usr/bin/pipewire"),
        ("12", "/home/user/.local/bin/pulseaudio"),
        ("13", "/usr/bin/arecord"),
    ] {
        fs::create_dir_all(proc.join(pid)).unwrap();
        std::os::unix::fs::symlink(exe, proc.join(pid).join("exe")).unwrap();
    }
    fs::create_dir_all(proc.join("14")).unwrap(); // unreadable program file
    assert!(sound_server(&proc, 10));
    assert!(sound_server(&proc, 11));
    assert!(!sound_server(&proc, 12), "a copy in a user folder");
    assert!(!sound_server(&proc, 13));
    assert!(!sound_server(&proc, 14));
    fs::remove_dir_all(&proc).unwrap();
}

#[test]
fn reads_pulseaudio_announcements() {
    assert_eq!(
        stream_event("Event 'new' on source-output #2"),
        Some((true, 2))
    );
    assert_eq!(
        stream_event("Event 'remove' on source-output #12\n"),
        Some((false, 12))
    );
    assert_eq!(stream_event("Event 'change' on source-output #2"), None);
    assert_eq!(stream_event("Event 'new' on sink-input #5"), None);
    assert_eq!(stream_event("garbage"), None);
}

#[test]
fn names_camera_and_capture_device_files() {
    assert!(is_camera_node("video0") && is_camera_node("video12"));
    assert!(!is_camera_node("video") && !is_camera_node("vhost-net"));
    assert!(is_capture_node("pcmC0D0c") && !is_capture_node("pcmC0D0p"));
    assert!(!is_capture_node("controlC0"));
}

#[test]
fn each_program_that_records_is_reported_once() {
    let user = |pid, program: &str| User {
        pid,
        uid: Some(1000),
        program: program.into(),
    };
    let mut microphone = State::default();
    let start = Instant::now();
    // Who is news when `users` record, `secs` after the start.
    let mut news = |users: &[User], secs| -> Vec<String> {
        let new = microphone.newcomers(users, start + Duration::from_secs(secs));
        new.into_iter().map(|u| u.program).collect()
    };
    let call = [user(41, "Discord")];
    let both = [user(41, "Discord"), user(42, "parec")];
    assert_eq!(news(&call, 0), ["Discord"]);
    // Another joins: only that one is news, and only once.
    assert_eq!(news(&both, 1), ["parec"]);
    assert!(news(&both, 2).is_empty());
    // After a short gap it's the same recording, after a long one a new one.
    for secs in 3..8 {
        assert!(news(&call, secs).is_empty());
    }
    assert!(news(&both, 8).is_empty());
    for secs in 9..20 {
        assert!(news(&call, secs).is_empty());
    }
    assert_eq!(news(&both, 20), ["parec"]);
    // Those that give no process ID are told apart by name.
    assert_eq!(news(&[user(0, "a")], 21), ["a"]);
    assert_eq!(news(&[user(0, "a"), user(0, "b")], 22), ["b"]);
}

/// What `pactl list source-outputs` said of a recorder renamed Discord, run
/// with a list of processes of its own (as Flatpak does) on a real
/// PulseAudio server with a null microphone.
const SANDBOXED: &str = "Source Output #0\n\tDriver: protocol-native.c\n\tOwner Module: 1\n\tClient: 0\n\tSource: 0\n\tCorked: no\n\tProperties:\n\t\tapplication.name = \"Discord\"\n\t\tapplication.process.id = \"2\"\n\t\tapplication.process.user = \"me\"\n\t\tapplication.process.binary = \"Discord\"\n";

#[test]
fn a_sandboxed_recorder_is_named_and_not_a_system_process() {
    let users: Vec<User> = recordings(SANDBOXED).iter().map(recording_user).collect();
    assert_eq!(users.len(), 1);
    assert!(users[0].program.contains("Discord"), "{users:?}");
    assert_ne!(users[0].uid, Some(0), "{users:?}");
}

#[test]
fn a_second_sandboxed_recorder_with_the_same_number_is_new() {
    let now = Instant::now();
    let mut state = State::default();
    let first = recordings(SANDBOXED);
    let users = |streams: &[Recording]| streams.iter().map(recording_user).collect::<Vec<_>>();
    assert_eq!(state.newcomers(&users(&first), now).len(), 1);
    let second = SANDBOXED
        .replace("Output #0", "Output #1")
        .replace("Discord", "zoom");
    let both = recordings(&format!("{SANDBOXED}{second}"));
    assert_eq!(both.len(), 2);
    let new = state.newcomers(&users(&both), now + Duration::from_secs(1));
    assert_eq!(new.len(), 1, "the second program is not told");
}

#[test]
fn a_recorder_outside_a_sandbox_keeps_its_number() {
    let me = std::process::id();
    let exe = std::env::current_exe().unwrap();
    let binary = exe.file_name().unwrap().to_string_lossy().into_owned();
    let user = recording_user(&Recording {
        index: 4,
        source: 1,
        pid: Some(me),
        binary: Some(binary),
    });
    assert_eq!(user.pid, me);
}
