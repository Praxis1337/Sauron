//! A browser's volume: its level in the sound mixer, not the one it gives
//! over MPRIS, which only repeats what it was last told (see
//! `sauron::devices::playing_now`).
use sauron::devices::Playback;
use std::collections::{HashMap, HashSet};

/// The browsers, by the start of their name on the bus.
const BROWSERS: &[&str] = &[
    "firefox",
    "zen",
    "librewolf",
    "waterfox",
    "chromium",
    "chrome",
    "google-chrome",
    "brave",
    "vivaldi",
    "opera",
    "edge",
    "msedge",
];

/// Whether a player is a browser, by its name on the bus without the part
/// every player has ("firefox.instance_1_123").
pub(super) fn is_browser(player: &str) -> bool {
    let first = player.split('.').next().unwrap_or(player);
    BROWSERS.iter().any(|b| first.eq_ignore_ascii_case(b))
}

/// One browser's level.
#[derive(Debug, Default)]
struct Level {
    /// The last one set or seen, kept while it plays nothing.
    level: Option<f64>,
    muted: bool,
    /// What it plays, or has on hold.
    streams: Vec<Playback>,
    /// All it has been seen playing, by index.
    seen: HashSet<u32>,
}

/// Every browser's level, by its name on the bus.
#[derive(Debug, Default)]
pub(super) struct Levels(HashMap<String, Level>);

/// Something played to be set to a level.
pub(super) type Set = (Playback, f64);

impl Levels {
    /// What `player` plays now, only its own. A new one takes the level it
    /// had: returns what is to be set for that.
    pub(super) fn look(&mut self, player: &str, streams: Vec<Playback>) -> Vec<Set> {
        let l = self.0.entry(player.to_owned()).or_default();
        let mut set = Vec::new();
        let mut now = streams;
        if let Some(level) = l.level {
            for s in now.iter_mut().filter(|s| !l.seen.contains(&s.index)) {
                if !s.muted && (s.level - level).abs() >= 0.01 {
                    set.push((s.clone(), level));
                    s.level = level;
                }
            }
        }
        // What's heard counts before what's on hold.
        if let Some(s) = now.iter().find(|s| !s.corked).or(now.first()) {
            l.level = Some(s.level);
            l.muted = s.muted;
        }
        l.seen = now.iter().map(|s| s.index).collect();
        l.streams = now;
        set
    }

    /// The level shown, from 0 to 1. None until it has played something.
    pub(super) fn level(&self, player: &str) -> Option<f64> {
        let l = self.0.get(player)?;
        l.level.map(|v| if l.muted { 0. } else { v.min(1.) })
    }

    /// A new level for all `player` plays, now and next: returns what is to
    /// be set. None when it isn't known here.
    pub(super) fn set(&mut self, player: &str, level: f64) -> Option<Vec<Set>> {
        let l = self.0.get_mut(player).filter(|l| l.level.is_some())?;
        l.level = Some(level);
        l.muted &= level <= 0.;
        Some(l.streams.iter().map(|s| (s.clone(), level)).collect())
    }

    /// Only the browsers still there are kept.
    pub(super) fn keep(&mut self, there: impl Fn(&str) -> bool) {
        self.0.retain(|name, _| there(name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(index: u32, level: f64) -> Playback {
        Playback {
            index,
            pid: Some(1),
            level,
            ..Playback::default()
        }
    }

    #[test]
    fn browsers_are_told_from_other_players() {
        for name in [
            "firefox.instance_1_123",
            "chromium.instance714",
            "brave.instance3",
        ] {
            assert!(is_browser(name), "{name}");
        }
        for name in ["spotify", "vlc", "firefoxy", "plasma-browser-integration"] {
            assert!(!is_browser(name), "{name}");
        }
    }

    #[test]
    fn a_browser_keeps_its_level_from_one_track_to_the_next() {
        let mut l = Levels::default();
        assert!(l.look("zen", vec![]).is_empty());
        assert_eq!(l.level("zen"), None, "nothing played yet");
        assert!(l.set("zen", 0.5).is_none());
        // The first is taken as it is.
        assert!(l.look("zen", vec![one(1, 0.8)]).is_empty());
        assert_eq!(l.level("zen"), Some(0.8));
        assert_eq!(l.set("zen", 0.4), Some(vec![(one(1, 0.8), 0.4)]));
        // Changed in the sound settings: that counts.
        assert!(l.look("zen", vec![one(1, 0.3)]).is_empty());
        assert_eq!(l.level("zen"), Some(0.3));
        // Another track, played anew at its loudest: brought to the level.
        let set = l.look("zen", vec![one(2, 1.)]);
        assert_eq!(set, [(one(2, 1.), 0.3)]);
        assert_eq!(l.level("zen"), Some(0.3));
        assert!(l.look("zen", vec![one(2, 0.3)]).is_empty());
        // Nothing playing: still known, and still set for what comes.
        l.look("zen", vec![]);
        assert_eq!(l.set("zen", 0.6), Some(vec![]));
        assert_eq!(l.level("zen"), Some(0.6));
        assert_eq!(l.look("zen", vec![one(3, 0.3)]), [(one(3, 0.3), 0.6)]);
        l.keep(|n| n != "zen");
        assert_eq!(l.level("zen"), None);
    }

    #[test]
    fn what_is_heard_counts_before_what_is_on_hold_and_mute_is_zero() {
        let mut l = Levels::default();
        let held = Playback {
            corked: true,
            ..one(1, 0.9)
        };
        l.look("zen", vec![held, one(2, 0.5)]);
        assert_eq!(l.level("zen"), Some(0.5));
        let muted = Playback {
            muted: true,
            ..one(2, 0.5)
        };
        l.look("zen", vec![muted.clone()]);
        assert_eq!(l.level("zen"), Some(0.));
        assert_eq!(l.set("zen", 0.2), Some(vec![(muted, 0.2)]));
        assert_eq!(l.level("zen"), Some(0.2));
        // Over 100% in the sound settings: the slider's end.
        l.look("zen", vec![one(2, 1.3)]);
        assert_eq!(l.level("zen"), Some(1.));
    }
}
