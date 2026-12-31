//! Who plays when: music pauses while the person is on a call, or when
//! something else starts, and comes back once that's over. Pure rules and
//! timing, apart from D-Bus, so they can be tested: the media thread tells
//! it how each player is, and does what it answers.
//!
//! - Only what Sauron paused comes back. A player the person starts, or
//!   had paused themselves, is theirs.
//! - A player paused for another waits for that one; when that one is
//!   itself paused for a third, they wait in line.
//! - Something started by hand during a call is left alone.
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// How long a player has to do what it was asked: until then, what it
/// says may be from before.
const ANSWER: Duration = Duration::from_secs(2);
/// How long after something ends the music it had paused comes back: a
/// player between two tracks, or paused for a moment, isn't over.
const BACK: Duration = Duration::from_millis(1800);
/// How long the microphone is in use before it's a call (a program only
/// trying it isn't), and free before the call is over.
const CALL_IN: Duration = Duration::from_millis(400);
const CALL_OUT: Duration = Duration::from_secs(2);

/// The two switches in Settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    /// Pause what's playing while on a call.
    pub calls: bool,
    /// Starting something pauses what was playing.
    pub single: bool,
}

/// Why Sauron keeps a player paused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum By {
    Call,
    /// For this player, by its name on the bus.
    Player(String),
}

/// A player as it is now.
pub struct Seen<'a> {
    pub name: &'a str,
    /// Playing or not; None when it didn't answer.
    pub playing: Option<bool>,
    pub can_pause: bool,
}

/// What to ask of a player.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Do {
    Pause(String),
    Play(String),
}

/// What Sauron did, for the island to say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    ForCall,
    AfterCall,
    Paused(Vec<String>),
    Resumed(String),
}

/// What a look at the players comes to.
#[derive(Debug, Default, PartialEq)]
pub struct Turn {
    pub acts: Vec<Do>,
    pub said: Option<Said>,
    /// The player just started, to show.
    pub started: Option<String>,
}

#[derive(Debug)]
struct Hold {
    by: By,
    /// When it was paused.
    since: Instant,
    /// It had only just begun itself, as a second name of the other would.
    fresh: bool,
    /// Its other one stopped since: looked at once.
    judged: bool,
    /// What it waited for ended: when it plays again.
    back: Option<Instant>,
}

#[derive(Debug)]
struct Known {
    playing: bool,
    can_pause: bool,
    /// What it was asked to be (playing or not), and when.
    asked: Option<(bool, Instant)>,
    /// When it last began, by itself or asked to.
    began: Option<Instant>,
    /// Since when it's gone from the bus.
    gone: Option<Instant>,
}

impl Known {
    /// Playing, or about to be.
    fn plays(&self) -> bool {
        self.asked.map_or(self.playing, |(want, _)| want)
    }
}

#[derive(Debug, Default)]
pub struct Turns {
    known: HashMap<String, Known>,
    holds: HashMap<String, Hold>,
    /// How often in a row two began together and one stopped by itself as
    /// soon as the other was paused for it: twice, and they're one player
    /// under two names.
    echoes: HashMap<(String, String), u8>,
    /// The first look only learns what's there.
    looked: bool,
    /// The microphone in use, as last heard, and since when it differs
    /// from `call`.
    mic: Option<bool>,
    turning: Option<Instant>,
    call: bool,
}

impl Turns {
    /// Why Sauron keeps `name` paused, if it does.
    pub fn held(&self, name: &str) -> Option<&By> {
        self.holds.get(name).map(|h| &h.by)
    }

    /// The microphone is in use, or free. The first word only says how
    /// things are: a call already on pauses nothing.
    pub fn mic(&mut self, on: bool, now: Instant) {
        if self.mic.replace(on).is_none() {
            self.call = on;
        }
        self.turning = (on != self.call).then(|| self.turning.unwrap_or(now));
    }

    /// Calls are no longer listened for: any is over.
    pub fn deaf(&mut self) {
        self.mic = None;
        self.turning = None;
    }

    /// When to look again at the latest, if before long.
    pub fn next(&self) -> Option<Instant> {
        let wait = if self.call { CALL_OUT } else { CALL_IN };
        self.holds
            .values()
            .filter_map(|h| h.back)
            .chain(self.turning.map(|t| t + wait))
            .min()
    }

    fn ask(&mut self, name: &str, play: bool, now: Instant, turn: &mut Turn) {
        if let Some(k) = self.known.get_mut(name) {
            k.asked = Some((play, now));
            if play {
                k.began = Some(now);
            }
        }
        turn.acts.push(if play {
            Do::Play(name.to_owned())
        } else {
            Do::Pause(name.to_owned())
        });
    }

    /// Pause everything playing but `but`, for `by`; who was.
    fn pause_all(
        &mut self,
        by: &By,
        but: Option<&str>,
        now: Instant,
        turn: &mut Turn,
    ) -> Vec<String> {
        let mut names: Vec<String> = self
            .known
            .iter()
            .filter(|(n, k)| k.plays() && k.can_pause && Some(n.as_str()) != but)
            .filter(|(n, _)| but.is_none_or(|but| !self.one_player(n, but)))
            .map(|(n, _)| n.clone())
            .collect();
        names.sort();
        for n in &names {
            self.ask(n, false, now, turn);
            let by = by.clone();
            let began = self.known.get(n).and_then(|k| k.began);
            let hold = Hold {
                by,
                since: now,
                fresh: began.is_some_and(|at| now.saturating_duration_since(at) < ANSWER),
                judged: false,
                back: None,
            };
            self.holds.insert(n.clone(), hold);
        }
        names
    }

    /// Whether two names were seen to be one player.
    fn one_player(&self, a: &str, b: &str) -> bool {
        [(a, b), (b, a)].iter().any(|(a, b)| {
            let pair = ((*a).to_owned(), (*b).to_owned());
            self.echoes.get(&pair).is_some_and(|n| *n >= 2)
        })
    }

    /// Those waiting for `name`.
    fn waiting(&mut self, name: &str) -> impl Iterator<Item = &mut Hold> {
        let by = By::Player(name.to_owned());
        self.holds.values_mut().filter(move |h| h.by == by)
    }

    /// A look at the players: who started, who ended, who comes back.
    pub fn look(&mut self, rules: Rules, seen: &[Seen], now: Instant) -> Turn {
        let mut turn = Turn::default();
        let (mut started, mut ended) = (Vec::new(), Vec::new());
        for s in seen {
            let Some(playing) = s.playing else {
                // No answer: as it last was.
                if let Some(k) = self.known.get_mut(s.name) {
                    k.gone = None;
                }
                continue;
            };
            let Some(k) = self.known.get_mut(s.name) else {
                self.known.insert(
                    s.name.to_owned(),
                    Known {
                        playing,
                        can_pause: s.can_pause,
                        asked: None,
                        began: (playing && self.looked).then_some(now),
                        gone: None,
                    },
                );
                if playing && self.looked {
                    started.push(s.name.to_owned());
                }
                continue;
            };
            k.gone = None;
            k.can_pause = s.can_pause;
            let was = k.playing;
            match k.asked {
                Some((want, _)) if want == playing => {
                    k.asked = None;
                    k.playing = playing;
                }
                Some((_, at)) if now.saturating_duration_since(at) < ANSWER => {}
                // It wouldn't: it stays as it is, and nobody's.
                Some((want, _)) => {
                    k.asked = None;
                    k.playing = playing;
                    if want {
                        ended.push(s.name.to_owned());
                    } else {
                        self.holds.remove(s.name);
                    }
                }
                None => {
                    k.playing = playing;
                    match (was, playing) {
                        (false, true) => {
                            k.began = Some(now);
                            started.push(s.name.to_owned());
                        }
                        (true, false) => ended.push(s.name.to_owned()),
                        _ => {}
                    }
                }
            }
        }
        // Gone from the bus: over, and forgotten after a moment. Those
        // waiting for one that was waiting itself take its place in line.
        for (name, k) in &mut self.known {
            if seen.iter().any(|s| s.name == name) {
                continue;
            }
            if k.gone.is_none() {
                k.gone = Some(now);
                if std::mem::take(&mut k.playing) && k.asked.is_none() {
                    ended.push(name.clone());
                }
                k.asked = None;
            }
        }
        let gone: Vec<String> = self
            .known
            .iter()
            .filter(|(_, k)| {
                k.gone
                    .is_some_and(|at| now.saturating_duration_since(at) >= BACK)
            })
            .map(|(n, _)| n.clone())
            .collect();
        for name in gone {
            self.known.remove(&name);
            self.echoes.retain(|(a, b), _| *a != name && *b != name);
            let place = self.holds.remove(&name).map(|h| h.by);
            for h in self.waiting(&name) {
                match &place {
                    Some(by) => (h.by, h.back) = (by.clone(), None),
                    None => h.back = Some(h.back.unwrap_or(now)),
                }
            }
        }
        self.looked = true;

        // A call begins, or ends.
        if !rules.calls {
            self.deaf();
        }
        let wait = if self.call { CALL_OUT } else { CALL_IN };
        let turned = self
            .turning
            .is_some_and(|t| now.saturating_duration_since(t) >= wait);
        if turned || self.call && self.mic.is_none() {
            self.call = !self.call;
            self.turning = None;
            if self.call {
                if !self.pause_all(&By::Call, None, now, &mut turn).is_empty() {
                    turn.said = Some(Said::ForCall);
                }
            } else {
                for h in self.holds.values_mut().filter(|h| h.by == By::Call) {
                    h.back = Some(now);
                }
            }
        }

        for name in &ended {
            let by = By::Player(name.clone());
            for (held, h) in self.holds.iter_mut().filter(|(_, h)| h.by == by) {
                h.back = Some(now + BACK);
                if std::mem::replace(&mut h.judged, true) {
                    continue;
                }
                let echoes = self.echoes.entry((name.clone(), held.clone()));
                let echoes = echoes.or_default();
                if h.fresh && now.saturating_duration_since(h.since) < ANSWER {
                    *echoes = echoes.saturating_add(1);
                } else if *echoes < 2 {
                    *echoes = 0;
                }
            }
        }
        for name in started {
            // Paused again at once by the call that began this very moment.
            if self.known.get(&name).is_some_and(|k| !k.plays()) {
                continue;
            }
            self.holds.remove(&name);
            for h in self.waiting(&name) {
                h.back = None;
            }
            if rules.single {
                let by = By::Player(name.clone());
                let paused = self.pause_all(&by, Some(&name), now, &mut turn);
                if !paused.is_empty() {
                    turn.said = Some(Said::Paused(paused));
                }
            }
            turn.started = Some(name);
        }

        // What waited long enough plays again, one at a time if that's
        // the rule.
        let mut due: Vec<String> = self
            .holds
            .iter()
            .filter(|(_, h)| h.back.is_some_and(|t| now >= t))
            .map(|(n, _)| n.clone())
            .collect();
        due.sort();
        for name in due {
            let other = self
                .known
                .iter()
                .filter(|(n, k)| k.plays() && **n != name)
                .map(|(n, _)| n.clone())
                .min();
            let after_call = {
                let Some(h) = self.holds.get_mut(&name) else {
                    continue;
                };
                h.back = None;
                let was = h.by == By::Call;
                if self.call {
                    h.by = By::Call;
                    continue;
                }
                if let Some(other) = other.filter(|_| rules.single) {
                    h.by = By::Player(other);
                    continue;
                }
                was
            };
            self.holds.remove(&name);
            self.ask(&name, true, now, &mut turn);
            turn.said = Some(if after_call {
                Said::AfterCall
            } else {
                Said::Resumed(name)
            });
        }
        turn
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: Rules = Rules {
        calls: true,
        single: true,
    };
    const TOGETHER: Rules = Rules {
        calls: true,
        single: false,
    };

    /// Players that do as they're asked, by the next look.
    struct Desk {
        turns: Turns,
        rules: Rules,
        now: Instant,
        players: Vec<(&'static str, bool)>,
    }

    impl Desk {
        fn new(rules: Rules, players: &[(&'static str, bool)]) -> Self {
            let mut d = Self {
                turns: Turns::default(),
                rules,
                now: Instant::now(),
                players: players.to_vec(),
            };
            d.turns.mic(false, d.now);
            assert_eq!(d.look(0), Turn::default(), "the first look only learns");
            d
        }
        fn set(&mut self, name: &'static str, playing: bool) {
            match self.players.iter_mut().find(|p| p.0 == name) {
                Some(p) => p.1 = playing,
                None => self.players.push((name, playing)),
            }
        }
        fn quit(&mut self, name: &str) {
            self.players.retain(|p| p.0 != name);
        }
        fn look(&mut self, ms: u64) -> Turn {
            self.now += Duration::from_millis(ms);
            let seen: Vec<Seen> = self
                .players
                .iter()
                .map(|(name, playing)| Seen {
                    name,
                    playing: Some(*playing),
                    can_pause: true,
                })
                .collect();
            let turn = self.turns.look(self.rules, &seen, self.now);
            for act in &turn.acts {
                let (name, playing) = match act {
                    Do::Pause(n) => (n, false),
                    Do::Play(n) => (n, true),
                };
                self.players.iter_mut().find(|p| p.0 == name).unwrap().1 = playing;
            }
            turn
        }
        /// Look every half second for 6 seconds; everything said.
        fn settle(&mut self) -> Vec<Said> {
            (0..12).filter_map(|_| self.look(500).said).collect()
        }
        fn mic(&mut self, on: bool) {
            self.turns.mic(on, self.now);
        }
        fn playing(&self) -> Vec<&str> {
            self.players.iter().filter(|p| p.1).map(|p| p.0).collect()
        }
    }

    #[test]
    fn music_pauses_for_a_call_and_comes_back() {
        let mut d = Desk::new(ON, &[("spotify", true), ("vlc", false)]);
        d.mic(true);
        assert_eq!(d.look(100), Turn::default(), "a program only trying it");
        assert_eq!(d.settle(), [Said::ForCall]);
        assert!(d.playing().is_empty());
        assert_eq!(d.turns.held("spotify"), Some(&By::Call));
        assert_eq!(d.turns.held("vlc"), None, "it was paused already");
        // The microphone let go of for a moment isn't the end.
        d.mic(false);
        assert_eq!(d.look(1000), Turn::default());
        d.mic(true);
        assert!(d.settle().is_empty());
        d.mic(false);
        assert_eq!(d.settle(), [Said::AfterCall]);
        assert_eq!(d.playing(), ["spotify"]);
        assert_eq!(d.turns.held("spotify"), None);
    }

    #[test]
    fn what_the_person_does_in_a_call_stands() {
        // Played by hand during the call: left playing, and after.
        let mut d = Desk::new(ON, &[("spotify", true)]);
        d.mic(true);
        d.settle();
        d.set("spotify", true);
        assert!(d.settle().is_empty());
        assert_eq!(d.playing(), ["spotify"]);
        d.mic(false);
        assert!(d.settle().is_empty());
        assert_eq!(d.playing(), ["spotify"]);
        // Paused by hand before the call: it stays paused after.
        d.set("spotify", false);
        d.look(500);
        d.mic(true);
        d.settle();
        d.mic(false);
        assert!(d.settle().is_empty() && d.playing().is_empty());
    }

    #[test]
    fn a_call_already_on_pauses_nothing() {
        let mut turns = Turns::default();
        let now = Instant::now();
        turns.mic(true, now);
        for ms in [0, 1000, 5000] {
            let seen = [Seen {
                name: "spotify",
                playing: Some(true),
                can_pause: true,
            }];
            let turn = turns.look(ON, &seen, now + Duration::from_millis(ms));
            assert_eq!(turn, Turn::default());
        }
    }

    #[test]
    fn starting_something_pauses_what_played_until_it_ends() {
        let mut d = Desk::new(ON, &[("spotify", true)]);
        d.set("zen", true);
        let turn = d.look(500);
        assert_eq!(turn.started.as_deref(), Some("zen"));
        assert_eq!(turn.said, Some(Said::Paused(vec!["spotify".into()])));
        assert!(d.settle().is_empty());
        assert_eq!(d.playing(), ["zen"]);
        // Between two videos: not over yet.
        d.set("zen", false);
        d.look(500);
        d.set("zen", true);
        assert!(d.settle().is_empty());
        assert_eq!(d.playing(), ["zen"]);
        // Over, whether it's paused or its page closed.
        d.set("zen", false);
        assert_eq!(d.settle(), [Said::Resumed("spotify".into())]);
        d.set("zen", true);
        d.settle();
        d.quit("zen");
        assert_eq!(d.settle(), [Said::Resumed("spotify".into())]);
        assert_eq!(d.playing(), ["spotify"]);
    }

    #[test]
    fn four_wait_in_line() {
        let mut d = Desk::new(ON, &[("spotify", true)]);
        for name in ["zen", "vlc", "chrome"] {
            d.set(name, true);
            d.settle();
            assert_eq!(d.playing(), [name]);
        }
        // One in the middle goes: the one behind it takes its place.
        d.quit("zen");
        assert!(d.settle().is_empty());
        assert_eq!(d.turns.held("spotify"), Some(&By::Player("vlc".into())));
        d.quit("chrome");
        assert_eq!(d.settle(), [Said::Resumed("vlc".into())]);
        d.set("vlc", false);
        assert_eq!(d.settle(), [Said::Resumed("spotify".into())]);
        // The first started again by hand: the others wait for it.
        d.set("vlc", true);
        d.settle();
        d.set("spotify", true);
        assert_eq!(d.settle(), [Said::Paused(vec!["vlc".into()])]);
        assert_eq!(d.playing(), ["spotify"]);
    }

    #[test]
    fn a_call_in_the_middle_of_a_video() {
        let mut d = Desk::new(ON, &[("spotify", true)]);
        d.set("zen", true);
        d.settle();
        d.mic(true);
        assert_eq!(d.settle(), [Said::ForCall]);
        assert!(d.playing().is_empty());
        // The video's page closed meanwhile: the music waits for the call.
        d.quit("zen");
        assert!(d.settle().is_empty());
        assert_eq!(d.turns.held("spotify"), Some(&By::Call));
        d.mic(false);
        assert_eq!(d.settle(), [Said::AfterCall]);
        assert_eq!(d.playing(), ["spotify"]);
        // Something started in the call and still on after it: the music
        // waits for that.
        d.mic(true);
        d.settle();
        d.set("vlc", true);
        d.settle();
        d.mic(false);
        assert!(d.settle().is_empty());
        assert_eq!(d.playing(), ["vlc"]);
        d.quit("vlc");
        assert_eq!(d.settle(), [Said::Resumed("spotify".into())]);
    }

    #[test]
    fn with_the_switches_off_things_play_together() {
        let mut d = Desk::new(TOGETHER, &[("spotify", true)]);
        for name in ["zen", "vlc", "chrome"] {
            d.set(name, true);
            assert_eq!(d.look(500).started.as_deref(), Some(name));
        }
        assert_eq!(d.playing().len(), 4);
        // A call pauses all four, and all four come back.
        d.mic(true);
        assert_eq!(d.settle(), [Said::ForCall]);
        assert!(d.playing().is_empty());
        d.mic(false);
        d.settle();
        assert_eq!(d.playing().len(), 4);
        // Turned off in the middle of a call: the music comes back.
        d.mic(true);
        d.settle();
        d.rules.calls = false;
        d.settle();
        assert_eq!(d.playing().len(), 4);
        d.mic(true);
        assert!(d.settle().is_empty());
    }

    #[test]
    fn a_slow_or_stubborn_player_isn_t_taken_for_the_person() {
        let mut turns = Turns::default();
        let start = Instant::now();
        let mut look = |playing: Option<bool>, can_pause: bool, mic: bool, ms: u64| {
            let now = start + Duration::from_millis(ms);
            turns.mic(mic, now);
            let seen = [Seen {
                name: "radio",
                playing,
                can_pause,
            }];
            let turn = turns.look(ON, &seen, now);
            (turn.acts.len(), turns.held("radio").is_some())
        };
        // One that can't pause isn't asked.
        assert_eq!(look(Some(true), false, false, 0), (0, false));
        look(Some(true), false, true, 100);
        assert_eq!(look(Some(true), false, true, 1000), (0, false));
        look(Some(true), true, false, 2000);
        look(Some(true), true, false, 5000);
        look(Some(true), true, true, 6000);
        assert_eq!(look(Some(true), true, true, 7000), (1, true));
        // It still says it plays: from before. It doesn't answer: as it was.
        assert_eq!(look(Some(true), true, true, 7200), (0, true));
        assert_eq!(look(None, true, true, 8000), (0, true));
        // It never paused: it isn't held, nor asked to play after.
        assert_eq!(look(Some(true), true, true, 9500), (0, false));
        look(Some(true), true, false, 10_000);
        assert_eq!(look(Some(true), true, false, 14_000), (0, false));
    }

    #[test]
    fn one_player_under_two_names_plays_on() {
        let mut d = Desk::new(ON, &[("playerctld", false), ("spotify", false)]);
        d.set("spotify", true);
        let (mut acts, mut at) = (Vec::new(), 0);
        for _ in 0..40 {
            // They are one player: what's done to either is done to both.
            let plays = d.players.iter().find(|p| p.0 == "spotify").unwrap().1;
            d.set("playerctld", plays);
            at += 500;
            for act in d.look(500).acts {
                let (name, plays) = match &act {
                    Do::Pause(n) => (n.clone(), false),
                    Do::Play(n) => (n.clone(), true),
                };
                d.set("spotify", plays);
                d.set("playerctld", plays);
                acts.push(format!(
                    "{at} ms: {} {name}",
                    if plays { "play" } else { "pause" }
                ));
            }
        }
        let pauses = acts.iter().filter(|a| a.contains("pause")).count();
        assert!(pauses <= 2, "paused {pauses} times in 20 s");
    }

    #[test]
    fn two_players_stay_two_whatever_is_stopped_at_once() {
        let mut d = Desk::new(ON, &[("spotify", false), ("zen", false)]);
        d.look(100);
        d.set("spotify", true);
        d.look(100);
        for again in 0..4 {
            d.look(10_000);
            // A wrong video, stopped within the second.
            d.set("zen", true);
            assert_eq!(d.look(100).acts, [Do::Pause("spotify".into())], "{again}");
            d.set("spotify", false);
            d.look(100);
            d.set("zen", false);
            d.look(700);
            assert_eq!(d.look(2_000).acts, [Do::Play("spotify".into())], "{again}");
            d.set("spotify", true);
            d.look(100);
        }
    }
}
