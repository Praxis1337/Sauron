//! How loud each program plays, in the audio server's own mixer (`pactl`):
//! the level the desktop's sound settings show for it. A browser is set
//! here. What it says of its volume over MPRIS is only the last value it
//! was given, whatever the page it plays has done since; the mixer's level
//! is its own, and no page moves it.
use super::audio::pactl;

/// One thing being played.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playback {
    pub index: u32,
    pub pid: Option<u32>,
    /// On hold: paused.
    pub corked: bool,
    pub muted: bool,
    /// From 0 to 1 (louder, up to 1.5 and more, when raised over 100%).
    pub level: f64,
}

/// Everything played (`pactl list sink-inputs`), by index.
pub fn playbacks(list: &str) -> Vec<Playback> {
    let mut found: Vec<Playback> = Vec::new();
    for line in list.lines() {
        let line = line.trim();
        if let Some(index) = line.strip_prefix("Sink Input #") {
            if let Ok(index) = index.trim().parse() {
                found.push(Playback {
                    index,
                    ..Playback::default()
                });
            }
            continue;
        }
        let Some(p) = found.last_mut() else { continue };
        if let Some(v) = line.strip_prefix("Corked:") {
            p.corked = v.trim() == "yes";
        } else if let Some(v) = line.strip_prefix("Mute:") {
            p.muted = v.trim() == "yes";
        } else if let Some(v) = line.strip_prefix("Volume:") {
            // "front-left: 65536 / 100% / 0.00 dB, …": the loudest side.
            let sides = v.split_whitespace().filter_map(|w| w.strip_suffix('%'));
            let most = sides.filter_map(|w| w.parse::<u32>().ok()).max();
            p.level = f64::from(most.unwrap_or(0)) / 100.;
        } else if let Some((key, v)) = line.split_once('=') {
            if key.trim() == "application.process.id" {
                p.pid = v.trim().trim_matches('"').parse().ok();
            }
        }
    }
    found
}

/// Everything played now. None when the audio server doesn't answer.
pub fn playing_now() -> Option<Vec<Playback>> {
    pactl(&["list", "sink-inputs"]).map(|l| playbacks(&l))
}

/// Set one's level (from 0 to 1), and its sound back on if it was muted.
pub fn set_level(p: &Playback, level: f64) {
    let index = p.index.to_string();
    let percent = format!("{}%", (level.clamp(0., 1.) * 100.).round());
    pactl(&["set-sink-input-volume", &index, &percent]);
    if p.muted && level > 0. {
        pactl(&["set-sink-input-mute", &index, "0"]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_plays_is_read_with_its_level() {
        let list = "Sink Input #38\n\tDriver: protocol-native.c\n\tCorked: no\n\tMute: no\n\
            \tVolume: front-left: 26214 /  40% / -23.88 dB,   front-right: 29491 /  45% / -20.81 dB\n\
            \t        balance 0.00\n\tProperties:\n\
            \t\tmedia.name = \"Volume: 3% = x\"\n\
            \t\tapplication.process.id = \"71486\"\n\
            \t\tapplication.process.id_x = \"9\"\n\n\
            Sink Input #40\n\tCorked: yes\n\tMute: yes\n\
            \tVolume: mono: 98304 / 150% / 10.57 dB\n";
        let found = playbacks(list);
        assert_eq!(
            found[0],
            Playback {
                index: 38,
                pid: Some(71486),
                corked: false,
                muted: false,
                level: 0.45,
            }
        );
        let other = &found[1];
        assert_eq!((other.index, other.pid, other.level), (40, None, 1.5));
        assert!(other.corked && other.muted);
        assert!(playbacks("").is_empty());
    }
}
