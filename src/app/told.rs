//! What an alert says, in the same words in its window, on the island, in
//! Sauron's own popup and on Monitor: a title, a sentence with who and when,
//! and the facts (ports, numbers) behind "Details". The log keeps the raw
//! line.

use super::signs::Sign;
use sauron::{
    foreign::{Activity, Reason},
    logins::Login,
    net_watch::{Peer, POSSIBLE_VNC},
    procs::Sharer,
    screenshots::{Saved, Shot},
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct Told {
    /// Empty: its kind's usual title (`App::alert_told`).
    pub title: String,
    pub says: String,
    pub facts: Vec<(String, String)>,
    /// The Monitor area it counts in, when it isn't its kind's usual one.
    pub area: Option<usize>,
    /// Its sign in Monitor's list, when it isn't its area's usual one.
    pub sign: Option<Sign>,
}

/// A sentence alone, under its kind's usual title.
impl From<&str> for Told {
    fn from(says: &str) -> Self {
        Self::new("", says)
    }
}

/// "14:05", now.
fn now() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}

/// Whose program it is.
fn run_by(uid: u32) -> String {
    // SAFETY: getuid has no failure mode.
    if uid == unsafe { libc::getuid() } {
        "you".into()
    } else if uid == 0 {
        "the system (root)".into()
    } else {
        format!("account {uid}")
    }
}

impl Told {
    fn new(title: &str, says: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            says: says.into(),
            ..Self::default()
        }
    }

    fn fact(mut self, name: &str, value: impl ToString) -> Self {
        self.facts.push((name.into(), value.to_string()));
        self
    }

    /// The program behind it.
    fn program(self, pid: Option<u32>, uid: Option<u32>) -> Self {
        let told = match pid {
            Some(pid) => self.fact("Process number", pid),
            None => self.fact("Connected", "over the network"),
        };
        match uid {
            Some(uid) => told.fact("Run by", run_by(uid)),
            None => told,
        }
    }

    /// A connection, seen at `time` ("2026-12-29  14:05:12"). `label` is the
    /// person's own name for the port.
    pub fn peer(peer: &Peer, label: Option<&str>, time: &str) -> Self {
        let clock = time.rsplit(' ').next().unwrap_or(time);
        let at = clock.get(..5).unwrap_or(clock);
        // One look at the kernel's tables: the connection may be over already,
        // or still opening. That one is told only once, so what's said of it
        // must stay true whether it opens or not.
        let over = matches!(
            peer.state,
            "ENDED" | "TIME-WAIT" | "CLOSE" | "CLOSING" | "LAST-ACK" | "FIN-WAIT-1" | "FIN-WAIT-2"
        );
        let opening = matches!(peer.state, "SYN-SENT" | "SYN-RECV");
        let title = match (peer.outbound, opening, over) {
            (true, true, _) => "Your computer is connecting to another one",
            (false, true, _) => "Someone is connecting to your computer",
            (true, _, true) => "Your computer was connected to another one",
            (true, _, false) => "Your computer connected to another one",
            (false, _, true) => "Someone was connected to your computer",
            (false, _, false) => "Someone is connected to your computer",
        };
        let way = if peer.outbound { "To" } else { "From" };
        // Going out, only a reverse one shows this screen: the others show
        // the other computer's here.
        let screen = if peer.outbound {
            peer.protocol == "Reverse VNC"
        } else {
            peer.protocol.contains("VNC") || peer.protocol == POSSIBLE_VNC
        };
        let sees = match (screen, over) {
            (false, _) => "",
            (true, true) => " They may have seen your screen.",
            (true, false) => " They may see your screen.",
        };
        let mut told = Self::new(title, format!("{way} {}, at {at}.{sees}", peer.ip))
            .fact("How", peer.protocol);
        if let Some(label) = label {
            told = told.fact("Your name for it", label);
        }
        if !peer.from_log() {
            told = told
                .fact("Port here", peer.local)
                .fact("Port there", peer.remote)
                .fact("State", peer.state);
        }
        if let Some(owner) = &peer.owner {
            told = told.fact("Program here", owner.text());
        }
        let seen: Vec<&str> = time.split_whitespace().collect();
        told.fact("Seen", seen.join(" "))
    }

    /// Someone in the list of remote sessions: `id` names them and where
    /// they come from.
    pub fn session(id: &str) -> Self {
        let from = id
            .split_once(" from ")
            .and_then(|(_, rest)| rest.split([',', ' ']).next())
            .filter(|place| !place.is_empty());
        let says = match from {
            Some(place) => format!("From {place}, at {}.", now()),
            None => format!("At {}.", now()),
        };
        Self::new("Someone signed in remotely", says).fact("Session", id)
    }

    /// A line of the login records.
    pub fn login(login: &Login, own: &str) -> Self {
        use chrono::TimeZone;
        let at = chrono::Local
            .timestamp_opt(login.time, 0)
            .single()
            .map_or_else(now, |time| time.format("%H:%M").to_string());
        let (title, says) = if login.host.is_empty() {
            (
                "Someone signed in on this computer",
                format!("On terminal {}, at {at}.", login.line),
            )
        } else if login.here {
            (
                "Someone signed in on another display",
                format!("On this computer, at {at}."),
            )
        } else {
            (
                "Someone signed in remotely",
                format!("From {}, at {at}.", login.host),
            )
        };
        let who = if login.user == own {
            "yours"
        } else {
            &login.user
        };
        Self::new(title, says)
            .fact("Account", who)
            .fact("Terminal", &login.line)
            .fact("Still there", "Not sure: this is from the login records")
    }

    /// Another account at work here.
    pub fn foreign(activity: &Activity) -> Self {
        let did = match &activity.reason {
            Reason::Terminal => "is using a terminal here".to_owned(),
            Reason::Ssh => "ran a command over SSH".to_owned(),
            Reason::Tool(tool) => format!("is running {tool}"),
        };
        let normal = activity
            .maybe_normal
            .map(|why| format!(" It may be normal: {why}."))
            .unwrap_or_default();
        let says = format!("{} {did}, at {}.{normal}", activity.user, now());
        Self::new("Someone else is active on your computer", says)
            .fact("Command", sauron::foreign::readable(&activity.command))
            .fact("Terminal", &activity.tty)
            .fact("Process number", activity.pid)
    }

    /// A program known to share or watch the screen.
    pub fn sharer(sharer: &Sharer) -> Self {
        // Its name says nothing of a browser that shares the screen.
        let says = if sharer.tool.to_lowercase().contains("capture") {
            format!("{} is capturing it.", sharer.program)
        } else {
            format!(
                "{} ({}) is running on this computer.",
                sharer.program, sharer.tool
            )
        };
        Self::new("Someone may be able to see your screen", says)
            .fact("Kind", sharer.tool)
            .program(Some(sharer.pid), Some(sharer.uid))
    }

    /// A line of x11vnc's own log about a viewer or a password.
    pub fn viewer(line: &str) -> Self {
        // Whoever left may never have got in: a wrong password ends so too.
        let (title, did) = if line.contains("authentication failed") {
            ("Someone tried to see your screen", "typed a wrong password")
        } else {
            ("Someone left your screen sharing", "disconnected")
        };
        let from = line
            .split(|c: char| c.is_whitespace() || "[](),;".contains(c))
            .find_map(|word| word.parse::<std::net::IpAddr>().ok());
        let who = match from {
            Some(ip) => ip.to_canonical().to_string(),
            None => "They".into(),
        };
        Self {
            area: Some(0),
            ..Self::new(title, format!("{who} {did}, at {}.", now()))
        }
        .fact("Program", "x11vnc")
        .fact("It said", line)
    }

    /// A program read the whole screen.
    pub fn shot(shot: &Shot) -> Self {
        Self::new(
            "A program took a picture of your screen",
            format!("It was {}, at {}.", shot.program, now()),
        )
        .program(shot.pid, shot.uid)
    }

    /// A program asked to record the screen.
    pub fn recorder(shot: &Shot) -> Self {
        Self::new(
            "Your screen is being recorded",
            format!("{} asked for it, at {}.", shot.program, now()),
        )
        .program(shot.pid, shot.uid)
    }

    /// GNOME saved a picture, or began saving a recording.
    pub fn saved(saved: &Saved) -> Self {
        let file = saved.path.file_name().map_or_else(
            || "a file".into(),
            |name| name.to_string_lossy().into_owned(),
        );
        let (title, keys) = if saved.recording {
            ("Your screen is being recorded", "Ctrl+Shift+Alt+R")
        } else {
            ("A picture of your screen was taken", "The PrintScreen key")
        };
        Self::new(
            title,
            format!(
                "GNOME did it, at {}. If it wasn’t you, a program pressed the key.",
                now()
            ),
        )
        .fact("Saved as", file)
        .fact("The key", keys)
    }

    /// The camera or microphone turned on. `users` are the programs using
    /// it, with their process number and account when they're known.
    pub fn device(name: &str, users: &[(String, u32, Option<u32>)], stopped: bool) -> Self {
        let mut names: Vec<String> = users.iter().map(|u| u.0.clone()).collect();
        names.dedup();
        let says = match (names.as_slice(), stopped) {
            ([], true) => "A program used it for a moment, then stopped.".into(),
            ([], false) => "A program Sauron can’t see is using it.".into(),
            ([one], _) => format!("{one} is using it."),
            (many, _) => format!("{} are using it.", super::view::ask::list(many)),
        };
        let mut told = Self::new(&format!("Your {name} turned on"), says);
        told.sign = (name == "microphone").then_some(Sign::Mic);
        for (program, pid, uid) in users {
            let mut who = match pid {
                0 => "no process number".into(),
                pid => format!("process {pid}"),
            };
            if let Some(uid) = uid {
                who = format!("{who}, run by {}", run_by(*uid));
            }
            told = told.fact(program, who);
        }
        told.fact("Since", now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(protocol: &'static str, outbound: bool, state: &'static str) -> Peer {
        Peer {
            protocol,
            ip: [192, 0, 2, 42].into(),
            remote: 51920,
            local_ip: [127, 0, 0, 1].into(),
            local: 5900,
            outbound,
            state,
            owner: None,
        }
    }

    #[test]
    fn a_connection_says_who_and_when_and_keeps_its_ports_for_details() {
        let told = Told::peer(&peer("VNC", false, "ESTAB"), None, "2026-12-29  14:05:12");
        assert_eq!(told.title, "Someone is connected to your computer");
        assert_eq!(
            told.says,
            "From 192.0.2.42, at 14:05. They may see your screen."
        );
        let fact = |name: &str| told.facts.iter().find(|f| f.0 == name).map(|f| &*f.1);
        assert_eq!(
            (fact("Port here"), fact("Port there")),
            (Some("5900"), Some("51920"))
        );
        assert_eq!(fact("Seen"), Some("2026-12-29 14:05:12"));
        let out = Told::peer(&peer("SSH", true, "ESTAB"), Some("lab"), "14:05:12");
        assert_eq!(out.says, "To 192.0.2.42, at 14:05.");
        assert!(out
            .facts
            .contains(&("Your name for it".into(), "lab".into())));
        // Watching another computer's screen shows nothing of this one.
        let watching = Told::peer(&peer("VNC", true, "ESTAB"), None, "14:05:12");
        assert!(!watching.says.contains("screen"));
        let reverse = Told::peer(&peer("Reverse VNC", true, "ESTAB"), None, "14:05:12");
        assert!(reverse.says.ends_with("They may see your screen."));
        // Over already.
        // Still opening: it's told once, so the warning is there already.
        let opening = Told::peer(&peer("SSH", true, "SYN-SENT"), None, "14:05:12");
        assert!(opening.title.contains("is connecting"));
        let opening = Told::peer(&peer("VNC", false, "SYN-RECV"), None, "14:05:12");
        assert!(opening.says.ends_with("They may see your screen."));
        let brief = Told::peer(&peer("VNC", false, "TIME-WAIT"), None, "14:05:12");
        assert!(brief.title.contains("was connected"));
        let gone = Told::peer(&peer("VNC", false, "ENDED"), None, "14:05:12");
        assert!(gone.title.contains("was connected") && gone.says.contains("may have seen"));
    }

    #[test]
    fn a_login_says_where_it_came_from() {
        let mut login = Login {
            user: "bocal".into(),
            line: "pts/3".into(),
            host: "c2r3p13".into(),
            time: 1_798_000_000,
            here: false,
            own_tmux: false,
        };
        let told = Told::login(&login, "me");
        assert!(told.says.starts_with("From c2r3p13, at "), "{}", told.says);
        assert!(told.title.ends_with("remotely"));
        login.host.clear();
        let told = Told::login(&login, "bocal");
        assert!(told.says.starts_with("On terminal pts/3") && !told.title.contains("remotely"));
        assert_eq!(told.facts[0].1, "yours");
        let told = Told::session("your account from 10.1.2.3, session c1");
        assert!(told.says.starts_with("From 10.1.2.3, at "));
        assert!(Told::session("someone").says.starts_with("At "));
    }

    #[test]
    fn a_device_names_its_programs() {
        let user = |name: &str, pid| (name.to_owned(), pid, Some(0));
        let one = Told::device("camera", &[user("cheese", 42)], false);
        assert_eq!(
            (&*one.title, &*one.says),
            ("Your camera turned on", "cheese is using it.")
        );
        assert!(one.facts[0].1.contains("process 42, run by the system"));
        let two = Told::device("camera", &[user("cheese", 42), user("zoom", 43)], false);
        assert_eq!(two.says, "cheese and zoom are using it.");
        assert!(Told::device("camera", &[], false)
            .says
            .contains("can’t see"));
        assert!(Told::device("camera", &[], true)
            .says
            .contains("for a moment"));
    }

    #[test]
    fn whoever_shares_or_leaves_the_screen_is_named_and_never_accused() {
        let sharer = |program: &str, tool| {
            Told::sharer(&Sharer {
                pid: 42,
                uid: 0,
                program: program.into(),
                tool,
            })
        };
        assert_eq!(
            sharer("chrome", "Screen capture").says,
            "chrome is capturing it."
        );
        assert!(sharer("x11vnc", "VNC server")
            .says
            .contains("(VNC server) is running"));
        let left = Told::viewer("17/12/2026 09:05:00 Client ::ffff:10.23.1.3 gone");
        assert!(
            left.says.starts_with("10.23.1.3 disconnected, at "),
            "{}",
            left.says
        );
        assert!(!left.title.contains("watching"));
        let wrong =
            Told::viewer("rfbAuthProcessClientMessage: authentication failed from 10.0.0.9");
        assert!(wrong.says.starts_with("10.0.0.9 typed a wrong password"));
        assert_eq!(wrong.area, Some(0));
        assert_eq!(Told::device("microphone", &[], false).sign, Some(Sign::Mic));
    }
}
