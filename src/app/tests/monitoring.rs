//! Monitoring: alerts from sessions, logins, programs, screenshots,
//! devices and connections, and the rules that ignore some of them.

use super::*;
use std::fs;

#[test]
fn camera_and_microphone_alerts_can_be_left_running() {
    use sauron::devices::{Device, Event, User};
    let home = std::env::temp_dir().join(format!("sg-devices-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Monitor));
    app.c.auto_alert_modal = true;
    let user = |pid, program: &str| User {
        pid,
        uid: Some(1000),
        program: program.into(),
    };
    let on = |device, users, stopped| {
        Msg::Devices(Event::On {
            device,
            users,
            stopped,
        })
    };
    // Sauron's own face check is not news, on or off.
    let _ = app.update(on(
        Device::Camera,
        vec![user(std::process::id(), "sauron")],
        false,
    ));
    assert!(app.alert.is_none() && app.camera_in_use);
    let _ = app.update(Msg::Devices(Event::Off(Device::Camera)));
    assert!(app.feed.is_empty() && !app.camera_in_use);
    // A recorder turning the microphone on raises an alert.
    let _ = app.update(on(Device::Microphone, vec![user(42, "parec")], false));
    let Some(alert) = &app.alert else {
        panic!("no alert")
    };
    let told = app.alert_told(alert).unwrap();
    assert_eq!(told.title, "Your microphone turned on");
    assert_eq!(told.says, "parec is using it.");
    assert!(told.facts[0].1.starts_with("process 42, run by"));
    // The log keeps the raw line.
    assert!(app.feed[0].text.contains("pid 42, uid 1000"));
    assert!(app.microphone_in_use);
    let _ = app.update(Msg::Devices(Event::Off(Device::Microphone)));
    assert!(app.feed[0].text.contains("microphone turned off"));
    // Nobody visible, and a use too short to name: both still reported.
    let _ = app.update(Msg::AlertClosed(Ok((crate::popup::Choice::Ok, None))));
    let _ = app.update(on(Device::Camera, vec![], false));
    assert!(matches!(&app.alert, Some(Modal::Device(_, d)) if d.says.contains("can’t see")));
    let _ = app.update(Msg::AlertClosed(Ok((crate::popup::Choice::Ok, None))));
    let _ = app.update(on(Device::Microphone, vec![], true));
    assert!(matches!(&app.alert, Some(Modal::Device(_, d)) if d.says.contains("for a moment")));
    // Switched off: no more alerts, and the choice is saved.
    let _ = app.update(Msg::AlertClosed(Ok((crate::popup::Choice::Ok, None))));
    let _ = app.update(Msg::Toggle(Switch::Devices, false));
    let _ = app.update(on(Device::Microphone, vec![user(43, "arecord")], false));
    assert!(app.alert.is_none());
    assert!(!Config::load(&app.p).unwrap().device_alerts);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn screenshots_alert_once_and_respect_the_setting() {
    use sauron::screenshots::{Event, Shot};
    let home = std::env::temp_dir().join(format!("sg-shots-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Monitor));
    app.c.auto_alert_modal = true;
    let shot = |pid| {
        Msg::Screenshot(Event::Shot(Shot {
            pid: Some(pid),
            uid: Some(1000),
            program: "xwd".into(),
            width: 1920,
            height: 1080,
        }))
    };
    let _ = app.update(shot(41));
    assert!(matches!(&app.alert, Some(Modal::Screenshot(d)) if d.says.contains("xwd")));
    assert_eq!(app.unseen, 1);
    // The running-program scan finding the same program adds no window.
    let _ = app.update(Msg::AlertClosed(Ok((crate::popup::Choice::Ok, None))));
    let sharer = Sharer {
        pid: 41,
        uid: 1000,
        program: "xwd".into(),
        tool: "Screen capture",
    };
    let _ = app.update(Msg::Processes(
        app.process_generation,
        Ok(sauron::procs::Scan {
            found: vec![sharer],
            hidden: false,
        }),
    ));
    assert!(app.alert.is_none() && app.pending.is_empty());
    // ...and a screenshot by a program already reported adds none either.
    let _ = app.update(shot(41));
    assert!(app.alert.is_none());
    // Unavailable is reported once and counts as limited coverage.
    let _ = app.update(Msg::Screenshot(Event::Unavailable("no X11".into())));
    assert!(app.limited_coverage());
    // Switched off: nothing alerts, and the choice is saved.
    let _ = app.update(Msg::Toggle(Switch::Screenshots, false));
    let _ = app.update(shot(99));
    assert!(app.alert.is_none());
    assert!(!Config::load(&app.p).unwrap().screenshot_alerts);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn alerts_open_one_window_at_a_time_and_fall_back_to_the_sheet() {
    let home = std::env::temp_dir().join(format!("sg-alerts-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Monitor));
    app.c.auto_alert_modal = true;
    let _ = app.update(Msg::Simulate);
    let _ = app.update(Msg::Sessions(0, Ok(BTreeSet::from(["c1".into()]))));
    // The first alert has the window; the second waits, and the app stays usable.
    assert!(matches!(app.alert, Some(Modal::Threat(..))));
    assert_eq!(app.pending.len(), 1);
    assert!(app.modal.is_none());
    let _ = app.update(Msg::AlertClosed(Ok((crate::popup::Choice::Ok, None))));
    assert!(matches!(app.alert, Some(Modal::Session(_))));
    assert!(app.pending.is_empty() && app.unseen > 0);
    // See activity goes to Monitor, on the area it's about.
    app.tab = Tab::Settings;
    let _ = app.update(Msg::AlertClosed(Ok((crate::popup::Choice::Activity, None))));
    assert!(app.alert.is_none() && app.tab == Tab::Monitor && app.unseen == 0);
    assert!(matches!(app.modal, Some(Modal::Status(Some(0)))));
    let _ = app.update(Msg::Close);
    // Two in the window, OK on the first, then See activity on the second:
    // its area opens, and only the first is seen.
    let camera = Modal::Device(sauron::devices::Device::Camera, "x is using it.".into());
    let login = Modal::Session("From c1, at 10:00.".into());
    app.all_seen();
    for (m, detector) in [(&camera, Detector::Devices), (&login, Detector::Sessions)] {
        let told = app.alert_told(m).unwrap();
        app.alert("raw".into(), detector, &told);
    }
    app.alert = Some(camera);
    app.alert_sent.push_back(login);
    let _ = app.update(Msg::AlertClosed(Ok((
        crate::popup::Choice::Activity,
        Some(vec![0, 1]),
    ))));
    assert!(matches!(app.modal, Some(Modal::Status(Some(0)))));
    assert_eq!((app.review, app.happened.len()), ([1, 0, 0], 1));
    let _ = app.update(Msg::Close);
    app.all_seen();
    // Alerts sent to the window that it closed without dealing with wait
    // their turn again; Dismiss all drops them.
    app.c.auto_alert_modal = false;
    app.alert = Some(Modal::Session("a".into()));
    app.alert_sent.push_back(Modal::Session("b".into()));
    app.alert_sent.push_back(Modal::Session("c".into()));
    let _ = app.update(Msg::AlertClosed(Ok((
        crate::popup::Choice::Ok,
        Some(vec![0, 2]),
    ))));
    assert!(app.alert_sent.is_empty());
    assert!(matches!(&app.pending.front(), Some(Modal::Session(s)) if s.says == "b"));
    assert_eq!(app.pending.len(), 1);
    app.alert = Some(Modal::Session("c".into()));
    app.alert_sent.push_back(Modal::Session("d".into()));
    let _ = app.update(Msg::AlertClosed(Ok((
        crate::popup::Choice::DismissAll,
        Some(vec![0, 1]),
    ))));
    assert!(app.pending.is_empty() && app.alert_sent.is_empty());
    app.c.auto_alert_modal = true;
    // If the window can't open, the alert appears inside Sauron instead.
    let _ = app.update(Msg::Simulate);
    let _ = app.update(Msg::AlertClosed(Err("no display".into())));
    assert!(app.alert_window_failed && matches!(app.modal, Some(Modal::Threat(..))));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn another_accounts_shell_alerts_and_the_log_keeps_the_whole_command() {
    let home = std::env::temp_dir().join(format!("sg-foreign-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Monitor));
    app.c.auto_alert_modal = false;
    app.c.allow_bocal = false;
    let hash = "f".repeat(64);
    let activity = sauron::foreign::Activity {
        user: "bocal".into(),
        uid: 1500,
        pid: 4242,
        tty: "pts/0".into(),
        command: format!("bash -c curl {hash}"),
        reason: sauron::foreign::Reason::Terminal,
        maybe_normal: None,
        parents: Vec::new(),
    };
    let before = app.unseen;
    let _ = app.update(Msg::Foreign(activity));
    assert_eq!(app.unseen, before + 1);
    let alert = app.last_alert.clone().unwrap();
    assert!(alert.contains("bocal is active on terminal pts/0"));
    assert!(!alert.contains(&hash), "the alert stays readable");
    let plain = std::fs::read_to_string(&app.p.audit_log).unwrap_or_default();
    assert!(plain.contains("bocal"), "{plain}");
    assert!(
        plain.contains("curl") && plain.contains(&hash),
        "audit.log keeps the full executed command: {plain}"
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn console_activity_only_reaches_the_audit_log() {
    let home = std::env::temp_dir().join(format!("sg-console-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Monitor));
    let (unseen, feed) = (app.unseen, app.feed.len());
    let xorg = sauron::foreign::Activity {
        user: "root".into(),
        uid: 0,
        pid: 3049762,
        tty: "tty7".into(),
        command: "/usr/lib/xorg/Xorg -core :0 vt7".into(),
        reason: sauron::foreign::Reason::Terminal,
        maybe_normal: Some("the desktop's display server"),
        parents: Vec::new(),
    };
    let _ = app.update(Msg::Foreign(xorg));
    assert_eq!(
        (app.unseen, app.feed.len()),
        (unseen, feed),
        "no alert, no feed line"
    );
    assert!(app.alert.is_none() && app.modal.is_none());
    let audit = std::fs::read_to_string(&app.p.audit_log).unwrap();
    assert!(
        audit.contains("foreign_activity") && audit.contains("tty=tty7"),
        "{audit}"
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_login_already_over_still_alerts_once() {
    let home = std::env::temp_dir().join(format!("sg-wtmp-login-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Monitor));
    app.c.auto_alert_modal = false;
    app.c.allow_bocal = false;
    app.user_name = "me".into();
    let login = sauron::logins::Login {
        user: "bocal".into(),
        line: "pts/0".into(),
        host: "10.23.1.3".into(),
        time: 1_795_000_000,
        here: false,
        own_tmux: false,
    };
    let before = app.unseen;
    let _ = app.update(Msg::Login(login.clone()));
    assert_eq!(app.unseen, before + 1);
    // logind saw the same login: one alert, not two.
    let _ = app.update(Msg::Sessions(
        0,
        Ok(BTreeSet::from([
            "bocal (uid 1500) from 10.23.1.3, session 7".into(),
        ])),
    ));
    assert_eq!(app.unseen, before + 1);
    // A login from somewhere else is its own alert.
    let other = sauron::logins::Login {
        host: "10.23.1.9".into(),
        ..login.clone()
    };
    let _ = app.update(Msg::Login(other));
    assert_eq!(app.unseen, before + 2);
    // One on a second display of this computer is still told, but isn't
    // recorded as a remote one.
    let _ = app.update(Msg::Login(sauron::logins::Login {
        user: "me".into(),
        host: ":3".into(),
        here: true,
        ..login.clone()
    }));
    assert_eq!(app.unseen, before + 3);
    let log = std::fs::read_to_string(&app.p.audit_log).unwrap();
    let last = log.lines().last().unwrap();
    assert!(last.contains("local_login: your account"), "{last}");
    // A pane of one's own tmux is only logged.
    let _ = app.update(Msg::Login(sauron::logins::Login {
        user: "me".into(),
        host: "tmux(1234).%0".into(),
        own_tmux: true,
        ..login
    }));
    assert_eq!(app.unseen, before + 3);
    let log = std::fs::read_to_string(&app.p.audit_log).unwrap();
    let last = log.lines().last().unwrap();
    assert!(
        last.contains("local_login: your account signed in from tmux(1234).%0"),
        "{last}"
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn login_warning_survives_outage_without_repeating_or_acting_on_stale_results() {
    let home = std::env::temp_dir().join(format!("sg-sessions-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Monitor));
    app.c.auto_alert_modal = true;
    let sample = Msg::Sessions(0, Ok(BTreeSet::from(["c42".into()])));
    let _ = app.update(sample.clone());
    assert!(matches!(app.alert, Some(Modal::Session(_))));
    let _ = app.update(Msg::AlertClosed(Ok((crate::popup::Choice::Ok, None))));
    let _ = app.update(Msg::Sessions(0, Err(())));
    assert!(app.limited_coverage());
    let _ = app.update(sample.clone());
    assert!(!app.limited_coverage());
    assert!(app.alert.is_none() && app.modal.is_none());
    let _ = app.update(Msg::Toggle(Switch::Sessions, false));
    app.save();
    assert!(!Config::load(&app.p).unwrap().watch_sessions);
    let _ = app.update(Msg::Toggle(Switch::Sessions, true));
    let _ = app.update(sample);
    assert!(app.alert.is_none() && app.modal.is_none());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn master_switch_keeps_selected_detectors_and_vault_preferences() {
    let home = std::env::temp_dir().join(format!(
        "sg-switch-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Monitor));
    let _ = app.update(Msg::Toggle(Switch::Monitoring, false));
    assert!(!app.active());
    assert!(app.c.watch_vnc && !app.c.auto_alert_modal);
    let _ = app.update(Msg::Background);
    assert!(!app.focused);
    let _ = app.update(Msg::Toggle(Switch::Monitoring, true));
    assert!(app.active());
    assert!(Config::load(&app.p).unwrap().monitoring);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn ignored_connections_log_silently_without_popups_notifications_or_badges() {
    let home = std::env::temp_dir().join(format!(
        "sauron-ignore-silent-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths.clone(), Config::default(), Tab::Settings));

    // Add a custom school server IP via the Settings ignore form.
    let _ = app.update(Msg::IgnoreHost("10.23.1.3".into()));
    let _ = app.update(Msg::IgnoreLabel("School SSH".into()));
    let _ = app.update(Msg::SaveIgnoreRule);
    assert_eq!(
        app.c.ignored_hosts.get("10.23.1.3").map(String::as_str),
        Some("School SSH")
    );
    assert_eq!(
        Config::load(&paths)
            .unwrap()
            .ignored_hosts
            .get("10.23.1.3")
            .map(String::as_str),
        Some("School SSH")
    );

    let ignored_peer = sauron::net_watch::Peer {
        protocol: "SSH",
        ip: std::net::IpAddr::V4(std::net::Ipv4Addr::new(10, 23, 1, 3)),
        remote: 41538,
        local_ip: std::net::IpAddr::V4(std::net::Ipv4Addr::new(10, 12, 8, 2)),
        local: 22,
        outbound: false,
        state: "ESTAB",
        owner: None,
    };

    let _ = app.update(Msg::Network {
        previous: [false, false],
        peers: Vec::new(),
        closed: Vec::new(),
        ignored: vec![(ignored_peer, "School SSH".into())],
        vnc_events: Vec::new(),
    });

    // Zero popups, zero alerts, zero review counts!
    assert_eq!(app.unseen, 0);
    assert_eq!(app.review, [0, 0, 0]);
    assert!(app.alert.is_none());
    assert!(app.modal.is_none());
    assert!(app.pending.is_empty());

    // Counted, not written one by one: nothing in audit.log yet.
    let audit_txt = std::fs::read_to_string(&paths.audit_log).unwrap_or_default();
    assert!(!audit_txt.contains("ignored_connection"), "{audit_txt}");
    // An hour on, the next tick writes one line for the hour.
    app.ignored.backdate(super::update::SUMMARY_EVERY);
    let _ = app.update(Msg::Tick);
    let audit_txt = std::fs::read_to_string(&paths.audit_log).unwrap();
    let line = format!(
        "{}: [ignored: School SSH] 1 connection in the last ",
        super::update::SUMMARY_EVENT
    );
    assert_eq!(audit_txt.matches(&line).count(), 1, "{audit_txt}");
    let _ = app.update(Msg::Tick);
    let again = std::fs::read_to_string(&paths.audit_log).unwrap();
    assert_eq!(again.matches(&line).count(), 1, "counting starts afresh");
    // Like the lines it replaced, it stays out of bug reports.
    let report = sauron::report::save(&paths, &[]).unwrap();
    assert!(!std::fs::read_to_string(report)
        .unwrap()
        .contains("ignored_connections"));

    // Removing the rule updates Config cleanly.
    let _ = app.update(Msg::DropIgnoreRule("10.23.1.3".into()));
    assert!(!app.c.ignored_hosts.contains_key("10.23.1.3"));

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn bocal_subnet_is_ignored_by_default_and_can_be_re_enabled_in_settings() {
    let home = std::env::temp_dir().join(format!(
        "sauron-bocal-ignore-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths.clone(), Config::default(), Tab::Monitor));
    assert!(app.c.allow_bocal);
    assert!(app.c.allow_crc_telemetry);

    // By default, Bocal sessions from 10.23.1.3 and routine Bocal/MOTD SSH commands stay silent.
    let mut sessions = BTreeSet::new();
    sessions.insert("bocal (uid 1000) from 10.23.1.3, session 734".into());
    let _ = app.update(Msg::Sessions(app.session_generation, Ok(sessions)));
    let _ = app.update(Msg::Foreign(sauron::foreign::Activity {
        user: "bocal".into(),
        uid: 1000,
        pid: 4242,
        tty: "?".into(),
        command: "iperf3 -c 10.23.1.3 -p 5242".into(),
        reason: sauron::foreign::Reason::Ssh,
        maybe_normal: None,
        parents: Vec::new(),
    }));
    let _ = app.update(Msg::Foreign(sauron::foreign::Activity {
        user: "root".into(),
        uid: 0,
        pid: 4243,
        tty: "?".into(),
        command: "run-parts --lsbsysinit /etc/update-motd.d".into(),
        reason: sauron::foreign::Reason::Ssh,
        maybe_normal: None,
        parents: Vec::new(),
    }));
    // Commands on Bocal's own SSH terminal, and root's under its sudo
    // (Ansible's become), stay silent too.
    let _ = app.update(Msg::Foreign(sauron::foreign::Activity {
        user: "bocal".into(),
        uid: 1000,
        pid: 4244,
        tty: "pts/4".into(),
        command: "-bash".into(),
        reason: sauron::foreign::Reason::Terminal,
        maybe_normal: None,
        parents: Vec::new(),
    }));
    let _ = app.update(Msg::Foreign(sauron::foreign::Activity {
        user: "root".into(),
        uid: 0,
        pid: 4245,
        tty: "pts/4".into(),
        command: "journalctl -n 50 --no-pager".into(),
        reason: sauron::foreign::Reason::Terminal,
        maybe_normal: None,
        parents: vec!["root".into(), "bocal".into()],
    }));
    assert_eq!(app.unseen, 0);
    let audit_txt = std::fs::read_to_string(&paths.audit_log).unwrap();
    assert!(audit_txt.contains("ignored_remote_session: [ignored: Bocal (10.23.0.0/16)]"));
    assert!(audit_txt.contains("ignored_foreign_activity: [ignored: Bocal (10.23.0.0/16)]"));

    // Turning off the Bocal ignore toggle in Settings persists and re-enables alerts.
    let _ = app.update(Msg::Toggle(Switch::Bocal, false));
    assert!(!app.c.allow_bocal);
    assert!(!Config::load(&paths).unwrap().allow_bocal);

    let mut sessions2 = app.sessions.clone();
    sessions2.insert("bocal (uid 1000) from 10.23.1.3, session 735".into());
    let _ = app.update(Msg::Sessions(app.session_generation, Ok(sessions2)));
    assert_eq!(app.unseen, 1);

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_port_is_kept_as_typed_and_checked_when_saved() {
    let home = std::env::temp_dir().join(format!("sg-port-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let paths = AppPaths::from_home(home.clone());
    let (mut app, _) = App::new((paths, Config::default(), Tab::Settings));
    app.c.custom_ports.clear();
    let _ = app.update(Msg::RuleLabel("Web".into()));
    for typed in ["80a", "70000", "0", "-5", "8.5", "+80", ""] {
        let _ = app.update(Msg::RulePort(typed.into()));
        assert_eq!(app.rule_port, typed, "never changed while typed");
        let _ = app.update(Msg::SaveRule);
        assert_eq!(app.rule_port, typed, "the draft stays to be corrected");
        assert_eq!(
            app.notice, "The port must be a whole number from 1 to 65535.",
            "{typed}"
        );
        assert!(app.c.custom_ports.is_empty(), "{typed}");
    }
    let _ = app.update(Msg::RulePort(" 80 ".into()));
    let _ = app.update(Msg::SaveRule);
    assert_eq!(app.c.custom_ports.get(&80).map(String::as_str), Some("Web"));
    assert!(app.rule_port.is_empty());
    // The same number however it's written.
    let _ = app.update(Msg::RuleLabel("Again".into()));
    let _ = app.update(Msg::RulePort("0080".into()));
    let _ = app.update(Msg::SaveRule);
    assert_eq!(app.notice, "Port 80 already exists.");
    assert_eq!(app.rule_port, "0080");
    assert_eq!(app.c.custom_ports.len(), 1);
    let _ = app.update(Msg::RulePort("65535".into()));
    let _ = app.update(Msg::SaveRule);
    assert!(app.c.custom_ports.contains_key(&65535));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn ignored_connections_counted_so_far_are_written_before_exit() {
    let (mut app, home) = home_app("ignored-exit");
    let peer = sauron::net_watch::Peer {
        protocol: "Tools",
        ip: std::net::IpAddr::V4(std::net::Ipv4Addr::new(10, 51, 1, 253)),
        remote: 443,
        local_ip: std::net::IpAddr::V4(std::net::Ipv4Addr::new(10, 12, 8, 2)),
        local: 50000,
        outbound: true,
        state: "ESTAB",
        owner: None,
    };
    let network = |n: usize| Msg::Network {
        previous: [false, false],
        peers: Vec::new(),
        closed: Vec::new(),
        ignored: vec![(peer.clone(), "42-CRC telemetry".into()); n],
        vnc_events: Vec::new(),
    };
    let _ = app.update(network(2));
    let _ = app.update(network(1));
    app.flush_before_exit();
    let audit_txt = std::fs::read_to_string(&app.p.audit_log).unwrap();
    assert!(
        audit_txt.contains(
            "ignored_connections: [ignored: 42-CRC telemetry] 3 connections in the last 1 min"
        ),
        "{audit_txt}"
    );
    std::fs::remove_dir_all(home).unwrap();
}

/// `Watch` on fake connection tables and an x11vnc log, its news handed to
/// the app as `network_watch` does.
struct VncDesk {
    app: App,
    home: PathBuf,
    watch: sauron::net_watch::Watch,
    now: Instant,
}

impl VncDesk {
    fn new(name: &str) -> Self {
        let (app, home) = home_app(name);
        let mut desk = Self {
            app,
            home,
            watch: Default::default(),
            now: Instant::now(),
        };
        desk.rows("");
        desk.poll();
        desk
    }

    fn rows(&self, row: &str) {
        let head = "sl  local_address rem_address   st\n";
        std::fs::write(self.home.join("tcp"), format!("{head}{row}\n")).unwrap();
        std::fs::write(self.home.join("tcp6"), head).unwrap();
    }

    /// Add to the log, and look half a second after the last time.
    fn log(&mut self, text: &str) {
        use std::io::Write;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.home.join("x11vnc.log"))
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
        self.poll();
    }

    fn poll(&mut self) {
        self.now += Duration::from_millis(500);
        let previous = self.watch.unavailable;
        let peers = self.watch.poll_paths(
            &self.app.c,
            &self.home.join("tcp"),
            &self.home.join("tcp6"),
            &self.home.join("x11vnc.log"),
            self.now,
        );
        let _ = self.app.update(Msg::Network {
            previous,
            peers,
            closed: std::mem::take(&mut self.watch.closed),
            ignored: std::mem::take(&mut self.watch.ignored),
            vnc_events: std::mem::take(&mut self.watch.vnc_events),
        });
    }

    fn audit(&self) -> String {
        std::fs::read_to_string(&self.app.p.audit_log).unwrap_or_default()
    }
}

#[test]
fn x11vnc_starting_is_not_viewer_activity() {
    let mut desk = VncDesk::new("vnc-start");
    // The end of what x11vnc writes when it starts.
    desk.log(
        "18/11/2026 21:07:53 screen setup finished.\n\n\
         The VNC desktop is:      c2r3p13:0\n\n\
         The scheme stores pixel data offscreen on the VNC viewer side for faster\n\
         retrieval.  It should work with any VNC viewer.  Try it by running:\n\n\
         \x20   x11vnc -ncache 10 ...\n",
    );
    assert_eq!(desk.app.unseen, 0, "{:?}", desk.app.last_alert);
    desk.log("18/11/2026 21:09:00 Client 203.0.113.9 gone\n");
    assert_eq!(desk.app.unseen, 1, "a viewer leaving is told");
    std::fs::remove_dir_all(&desk.home).unwrap();
}

/// 10.23.1.3 (Bocal) connected to port 5900 here.
const BOCAL_VNC: &str = "0: 0500000A:170C 0301170A:C738 01";

#[test]
fn an_ignored_viewer_leaves_in_silence_but_a_wrong_password_alerts() {
    let mut desk = VncDesk::new("vnc-ignored");
    assert!(desk.app.c.allow_bocal, "the default");
    desk.app
        .c
        .ignored_hosts
        .insert("192.0.2.7".into(), "my laptop".into());
    desk.rows(BOCAL_VNC);
    desk.log("22/11/2026 10:00:00 Got connection from client 10.23.1.3\n");
    desk.rows("");
    desk.log("22/11/2026 10:00:10 Client 10.23.1.3 gone\n");
    desk.log("22/11/2026 10:00:20 Got connection from client 192.0.2.7\n");
    desk.log("22/11/2026 10:00:30 Client 192.0.2.7 gone\n");
    assert_eq!((desk.app.unseen, desk.app.feed.len()), (0, 0));
    assert!(desk
        .audit()
        .contains("x11vnc: 22/11/2026 10:00:10 Client 10.23.1.3 gone"));
    // The Bocal range is the whole campus network: guessing at the password
    // from it is news.
    desk.log(
        "22/11/2026 10:01:00 authProcessClientMessage: authentication failed from 10.23.1.3\n",
    );
    assert_eq!(desk.app.unseen, 1);
    // Only the plain line is passed over, and only for ignored addresses.
    desk.log("22/11/2026 10:02:00 x: Client 10.23.1.3 gone\n");
    desk.log("22/11/2026 10:02:01 Client 10.23.1.3 gone wrong\n");
    desk.log("22/11/2026 10:02:02 Client 203.0.113.9 gone\n");
    assert_eq!(desk.app.unseen, 4);
    std::fs::remove_dir_all(&desk.home).unwrap();
}

#[test]
fn an_ignored_viewer_counts_once() {
    let mut desk = VncDesk::new("vnc-count");
    let connected = "22/11/2026 10:00:00 Got connection from client 10.23.1.3\n";
    // Its socket and its log line together, then the line first, then the
    // socket first.
    desk.rows(BOCAL_VNC);
    desk.log(connected);
    desk.rows("");
    desk.log(connected);
    desk.rows("0: 0500000A:170C 0301170A:C739 01");
    desk.poll();
    desk.rows("0: 0500000A:170C 0301170A:C73A 01");
    desk.poll();
    desk.log(connected);
    desk.app.ignored.write(&desk.app.audit).unwrap();
    let audit = desk.audit();
    assert!(
        audit.contains("[ignored: Bocal (10.23.0.0/16)] 3 connections"),
        "{audit}"
    );
    std::fs::remove_dir_all(&desk.home).unwrap();
}

#[test]
fn sudo_in_your_own_terminal_is_logged_without_an_alert() {
    let (mut app, home) = home_app("own-sudo");
    app.c.auto_alert_modal = true;
    let sudo = sauron::foreign::Activity {
        user: "root".into(),
        uid: 0,
        pid: 4242,
        tty: "pts/0".into(),
        command: "sudo apt install vim".into(),
        reason: sauron::foreign::Reason::Terminal,
        maybe_normal: Some(sauron::foreign::OWN_TERMINAL),
        parents: vec![app.user_name.clone()],
    };
    let _ = app.update(Msg::Foreign(sudo.clone()));
    assert!(app.unseen == 0 && app.feed.is_empty() && app.alert.is_none());
    let audit = std::fs::read_to_string(&app.p.audit_log).unwrap();
    assert!(
        audit.contains("foreign_activity: process on a terminal; user=root")
            && audit.contains("cmd='sudo apt install vim'"),
        "{audit}"
    );
    // From anywhere else it alerts.
    let _ = app.update(Msg::Foreign(sauron::foreign::Activity {
        maybe_normal: None,
        ..sudo
    }));
    assert!(app.unseen == 1 && matches!(app.alert, Some(Modal::Foreign(_))));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn monitor_counts_screenshot_and_device_checks_independently() {
    let (mut app, home) = home_app("monitor-state");
    for key in [
        Switch::Vnc,
        Switch::Ssh,
        Switch::Tools,
        Switch::Sessions,
        Switch::Processes,
    ] {
        let _ = app.update(Msg::Toggle(key, false));
    }
    let _ = app.update(Msg::Toggle(Switch::Screenshots, false));
    assert!(app.active());
    let _ = app.update(Msg::Toggle(Switch::Devices, false));
    assert!(!app.active());
    let _ = app.update(Msg::Toggle(Switch::Screenshots, true));
    assert!(app.active());
    let _ = app.update(Msg::Toggle(Switch::Monitoring, false));
    assert!(!app.active());
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn your_own_web_page_is_not_someone_watching() {
    let mut desk = VncDesk::new("web");
    // The browser's three connections to 127.0.0.1:5500, each from both
    // ends, as the kernel lists them; then three others on a reload.
    let load = |from: u16| {
        (from..from + 3)
            .flat_map(|at| {
                [
                    format!("0: 0100007F:{at:04X} 0100007F:157C 01"),
                    format!("0: 0100007F:157C 0100007F:{at:04X} 01"),
                ]
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    for from in [0xBBD0, 0xBBE0] {
        desk.rows(&load(from));
        desk.poll();
    }
    let count = desk.app.to_review();
    std::fs::remove_dir_all(&desk.home).unwrap();
    assert_eq!(count, 0);
}

#[test]
fn the_log_never_says_an_ignored_connection_closed_while_it_is_open() {
    let mut desk = VncDesk::new("ignored-later");
    // SSH from 192.0.2.42, alerted.
    desk.rows("0: 0500000A:0016 2A0200C0:C738 01");
    desk.poll();
    assert_eq!(desk.app.unseen, 1);
    // Added to the ignored addresses in Settings, still connected.
    desk.app
        .c
        .ignored_hosts
        .insert("192.0.2.42".into(), "laptop".into());
    desk.poll();
    let audit = desk.audit();
    std::fs::remove_dir_all(&desk.home).unwrap();
    assert!(!audit.contains("connection_closed"), "{audit}");
}

#[test]
fn one_dead_alert_window_does_not_end_them_all() {
    let (mut app, home) = home_app("dead-window");
    app.welcome = None;
    app.modal = None;
    app.c.auto_alert_modal = true;
    // Closed to the background: no window of its own on screen.
    app.hidden = true;
    let _ = app.update(Msg::Simulate);
    assert!(app.alert.is_some());
    // The window's program dies without an answer.
    let alert = crate::popup::Alert {
        title: "t",
        says: "s",
        facts: &[],
        kind: "remote",
    };
    let died = crate::popup::show(
        std::path::Path::new("/bin/false"),
        true,
        true,
        &alert,
        &Default::default(),
    );
    assert!(died.is_err());
    let _ = app.update(Msg::AlertClosed(died));
    // Sauron is opened, the alert answered, Sauron closed again.
    let _ = app.update(Msg::Close);
    // A minute later.
    app.alert_window_retry = Some(Instant::now());
    let mut lost = Vec::new();
    for n in 1..=3 {
        let id = format!("root (uid 0) from 203.0.113.{n}, session {n}");
        let _ = app.update(Msg::Sessions(0, Ok(BTreeSet::from([id.clone()]))));
        if app.alert.is_none() {
            lost.push(id);
        }
    }
    std::fs::remove_dir_all(home).unwrap();
    assert!(lost.is_empty(), "never shown: {lost:?}");
}

#[test]
fn a_second_account_from_the_same_place_is_told() {
    let (mut app, home) = home_app("second-account");
    app.user_name = "me".into();
    let login = |user: &str, line: &str| sauron::logins::Login {
        user: user.into(),
        line: line.into(),
        host: "203.0.113.9".into(),
        time: 1_798_000_000,
        here: false,
        own_tmux: false,
    };
    let before = app.unseen;
    let mine = "your account from 203.0.113.9, session 7".to_owned();
    let root = "root (uid 0) from 203.0.113.9, session 8".to_owned();
    let _ = app.update(Msg::Login(login("me", "pts/1")));
    let _ = app.update(Msg::Sessions(0, Ok(BTreeSet::from([mine.clone()]))));
    assert_eq!(app.unseen, before + 1, "one login, one alert");
    let _ = app.update(Msg::Login(login("root", "pts/2")));
    let _ = app.update(Msg::Sessions(0, Ok(BTreeSet::from([mine, root]))));
    let told = app.unseen - before;
    std::fs::remove_dir_all(home).unwrap();
    assert_eq!(told, 2);
}

#[test]
fn the_camera_s_since_is_from_this_time() {
    use sauron::devices::{Device, Event, User};
    let on = || {
        Msg::Devices(Event::On {
            device: Device::Camera,
            users: vec![User {
                pid: 42,
                uid: Some(1000),
                program: "zoom".into(),
            }],
            stopped: false,
        })
    };
    for key in [Switch::Devices, Switch::Monitoring] {
        let (mut app, home) = home_app(&format!("since-{key:?}"));
        let _ = app.update(on());
        // That was at 01:02.
        app.desktop_clock.camera.as_mut().unwrap().1 = "99:99".into();
        let _ = app.update(Msg::Toggle(key, false));
        assert!(app.island_privacy().camera.is_none());
        // The call ends; hours later the checks are on again, and another.
        let _ = app.update(Msg::Toggle(key, true));
        let _ = app.update(on());
        let since = app.island_privacy().camera.unwrap().1;
        std::fs::remove_dir_all(home).unwrap();
        assert_ne!(since, "99:99", "{key:?}");
    }
}
