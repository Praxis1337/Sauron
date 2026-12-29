//! Bloom in the main window: light that runs across a row or a board when
//! something on it really changed (a folder opened or locked, a task was
//! ticked), and the faint glow an open folder keeps.
//!
//! The light is a soft gradient mixed into a surface's own colour, so it
//! stays under the words and inside the rounded corners with any renderer.
//! It only moves with the window in front and Reduce motion off.

use super::App;
use crate::theme::{mix, Colors};
use iced::{gradient::Linear, Background, Color, Radians};
use sauron::cli::Tab;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// The light's strongest while it moves, and what an open folder keeps.
/// Words on it are lifted with `lifted`, so they stay readable.
const PEAK: f32 = 0.28;
const REST: f32 = 0.08;

const COMES: Duration = Duration::from_millis(1500);
const GOES: Duration = Duration::from_millis(850);
/// Lock all: each row starts a little after the one above.
const STEP: Duration = Duration::from_millis(100);
/// A folder that opened under a sheet lights up once the sheet has gone,
/// if that's soon.
const WAITS: Duration = Duration::from_secs(2);

/// Where the light starts, as a part of the surface's width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Side {
    Left,
    Right,
}

/// The light on one surface, at one moment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Light {
    /// How far it reaches: 1 is the whole width.
    pub reach: f32,
    /// How strong it is where it starts.
    pub level: f32,
}

impl Light {
    /// What an open folder keeps.
    pub const OPEN: Self = Self {
        reach: 1.,
        level: REST,
    };

    /// Its strength at `x` (0 to 1) across the surface.
    fn at(self, x: f32, from: Side) -> f32 {
        let d = match from {
            Side::Left => x - 0.04,
            Side::Right => 0.94 - x,
        };
        let u = d.max(0.) / (self.reach * 1.1).max(0.01);
        if u >= 1. {
            0.
        } else {
            self.level * (1. - u * u).powi(2)
        }
    }

    /// `base` with this light on it.
    pub fn on(self, base: Color, tint: Color, from: Side) -> Background {
        if self.level <= 0.002 {
            return base.into();
        }
        let mut stops: Vec<f32> = vec![0., 1.];
        // Close together where the light is, so its edge is soft at any reach.
        for i in 0..6 {
            let d = self.reach * 1.1 * i as f32 / 5.;
            let x = match from {
                Side::Left => 0.04 + d,
                Side::Right => 0.94 - d,
            };
            if x > 0.005 && x < 0.995 {
                stops.push(x);
            }
        }
        stops.sort_by(f32::total_cmp);
        let mut g = Linear::new(Radians(std::f32::consts::FRAC_PI_2));
        for x in stops {
            g = g.add_stop(x, mix(base, tint, self.at(x, from)));
        }
        g.into()
    }

    /// The colours for words on it: the quieter ones come forward.
    pub fn lifted(self, k: Colors) -> Colors {
        let by = (self.level / PEAK).clamp(0., 1.) * 0.7;
        Colors {
            secondary: mix(k.secondary, k.text, by),
            tertiary: mix(k.tertiary, k.text, by),
            ..k
        }
    }
}

/// Light that runs across once, from when it began.
#[derive(Clone, Copy, Debug)]
pub(super) struct Sweep {
    at: Instant,
    /// When its words changed: before it begins, for a row that waits.
    said: Instant,
    /// Drawn back to where it starts, rather than spreading.
    out: bool,
    /// What stays once it's over.
    rest: f32,
}

impl Sweep {
    pub fn spread(at: Instant, rest: f32) -> Self {
        Self {
            at,
            said: at,
            out: false,
            rest,
        }
    }

    fn lasts(&self) -> Duration {
        if self.out {
            GOES
        } else {
            COMES
        }
    }

    pub fn over(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.at) >= self.lasts()
    }

    /// It hasn't begun yet.
    pub fn waits(&self, now: Instant) -> bool {
        now < self.at
    }

    pub fn light(&self, now: Instant) -> Light {
        let smooth = |x: f32| {
            let x = x.clamp(0., 1.);
            x * x * (3. - 2. * x)
        };
        if now < self.at {
            return if self.out {
                Light::OPEN
            } else {
                Light::default()
            };
        }
        let t = (now - self.at).as_secs_f32();
        let part = |from: f32, to: f32| smooth((t - from) / (to - from));
        if self.out {
            Light {
                reach: 1. - 0.92 * part(0.05, 0.7),
                level: (REST + (PEAK * 0.8 - REST) * part(0., 0.25)) * (1. - part(0.45, 0.85)),
            }
        } else {
            Light {
                reach: 0.08 + 0.92 * (1. - (1. - (t / 0.85).min(1.)).powi(3)),
                level: PEAK * part(0., 0.18) * (1. - part(0.6, 1.5)) + self.rest * part(0.6, 1.5),
            }
        }
    }

    /// The same for the surface `n` further along, a little later.
    pub fn light_after(&self, now: Instant, n: usize) -> Light {
        let later = Self {
            at: self.at + STEP * n as u32,
            ..*self
        };
        later.light(now)
    }

    /// How far the words that change with it have come in.
    pub fn words(&self, now: Instant) -> f32 {
        (now.saturating_duration_since(self.said).as_secs_f32() / 0.35).min(1.)
    }
}

/// The lights of the Vault page's folders.
#[derive(Debug, Default)]
pub(super) struct VaultLights {
    sweeps: HashMap<PathBuf, Sweep>,
    /// Folders that opened (`true`) or locked, not shown yet, and since when.
    waiting: Option<(Instant, Vec<(PathBuf, bool)>)>,
}

impl VaultLights {
    pub fn moving(&self, now: Instant) -> bool {
        self.sweeps.values().any(|s| !s.over(now))
    }

    /// No light moves any more: each folder shows as it is.
    pub fn settle(&mut self) {
        self.sweeps.clear();
        self.waiting = None;
    }

    pub fn changed(&mut self, folders: Vec<(PathBuf, bool)>, now: Instant) {
        if folders.is_empty() {
            return;
        }
        let (at, list) = self.waiting.get_or_insert_with(|| (now, Vec::new()));
        *at = now;
        list.retain(|(p, _)| !folders.iter().any(|(q, _)| p == q));
        list.extend(folders);
    }

    /// Light the folders that wait, in the order of `rows`; those that
    /// opened or locked together go one row after the other.
    fn start(&mut self, rows: &[Vec<PathBuf>], now: Instant) {
        let Some((_, list)) = self.waiting.take() else {
            return;
        };
        self.sweeps.retain(|_, s| !s.over(now));
        let mut before = 0;
        for row in rows {
            let mut any = false;
            for (path, open) in list.iter().filter(|(p, _)| row.contains(p)) {
                any = true;
                let at = now + STEP * before;
                self.sweeps.insert(
                    path.clone(),
                    Sweep {
                        at,
                        said: now,
                        out: !open,
                        rest: REST,
                    },
                );
            }
            before += u32::from(any);
        }
    }

    /// The light moving on a row of these folders.
    fn sweep(&self, folders: &[PathBuf], now: Instant) -> Option<Sweep> {
        folders
            .iter()
            .filter_map(|f| self.sweeps.get(f))
            .filter(|s| !s.over(now))
            .max_by_key(|s| s.at)
            .copied()
    }
}

/// How many of a row's folders are open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Opened {
    All,
    Some,
    None,
}

impl App {
    pub(super) fn opened(&self, folders: &[PathBuf]) -> Opened {
        let open = |f: &PathBuf| self.shows_open(f);
        if !folders.is_empty() && folders.iter().all(open) {
            Opened::All
        } else if folders.iter().any(open) {
            Opened::Some
        } else {
            Opened::None
        }
    }

    /// A Vault row's light, and how far its state's words have come in.
    pub(super) fn vault_light(&self, folders: &[PathBuf], now: Instant) -> (Light, f32) {
        let opened = self.opened(folders);
        let still = if opened == Opened::None {
            Light::default()
        } else {
            Light::OPEN
        };
        match self.vault_lights.sweep(folders, now) {
            // Part of it stays open: its glow isn't drawn back.
            Some(s) if s.out && opened != Opened::None => (still, s.words(now)),
            // Not open any more since the light began.
            Some(s) if !s.out && opened == Opened::None => (still, 1.),
            Some(s) => (s.light(now), s.words(now)),
            None => (still, 1.),
        }
    }

    /// Whether light may move on this page now.
    fn lights_on(&self, tab: Tab) -> bool {
        self.tab == tab && self.focused && !self.hidden && !self.calm()
    }

    /// After every message: folders that changed light up once the Vault
    /// page shows with nothing over it.
    pub(super) fn follow_vault_lights(&mut self, now: Instant) {
        let Some((since, _)) = &self.vault_lights.waiting else {
            return;
        };
        if !self.lights_on(Tab::Vault) || now.saturating_duration_since(*since) > WAITS {
            self.vault_lights.waiting = None;
        } else if self.modal.is_none()
            && self.welcome.is_none()
            // A face unlock's sheet is still in front of it.
            && self.face_done.as_ref().is_none_or(|d| d.going(now))
            && self.ask.going(now)
        {
            let (browsers, folders) = self.vault_lists();
            let rows: Vec<Vec<PathBuf>> = browsers
                .into_iter()
                .map(|(_, folders, ..)| folders)
                .chain(folders.into_iter().map(|(_, f)| vec![f]))
                .collect();
            self.vault_lights.start(&rows, now);
        }
    }

    /// The last task to do is done: the board lights up, once a day.
    pub(super) fn board_done(&mut self, at: Instant, today: chrono::NaiveDate) {
        if !self.lights_on(Tab::Focus) {
            return;
        }
        let file = self.p.data_dir.join(BOARD_DAY);
        let today = today.to_string();
        if std::fs::read_to_string(&file).is_ok_and(|day| day.trim() == today) {
            return;
        }
        // Not kept, it could light up again after a restart: no harm.
        let _ = std::fs::write(&file, &today);
        self.focus.board_light = Some(Sweep::spread(at, 0.));
    }
}

/// The day the task board last lit up.
const BOARD_DAY: &str = "board-done-day";

/// The board isn't done after all: it may still light up today.
pub(super) fn forget_board_day(data_dir: &Path) {
    let _ = std::fs::remove_file(data_dir.join(BOARD_DAY));
}

/// Folders whose state differs between two readings, and whether they're
/// open now.
pub(super) fn differences<'a>(
    before: impl Fn(&Path) -> bool,
    after: impl Fn(&Path) -> bool,
    folders: impl Iterator<Item = &'a PathBuf>,
) -> Vec<(PathBuf, bool)> {
    let mut all: Vec<(PathBuf, bool)> = folders
        .filter(|f| before(f) != after(f))
        .map(|f| (f.clone(), after(f)))
        .collect();
    all.sort();
    all.dedup();
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{accent_colors, rgb};
    use sauron::config::{Accent, ThemeMode};

    const fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn contrast(a: Color, b: Color) -> f32 {
        let l = |c: Color| {
            let [r, g, b, _] = c.into_linear();
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        let (a, b) = (l(a), l(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn words_stay_readable_on_the_light_with_every_accent() {
        let t = Instant::now();
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            for accent in Accent::ALL {
                let k = Colors::new(mode);
                let (dark, light) = accent_colors(accent);
                let tint = rgb(if k.dark { dark } else { light });
                let mut cards = vec![k.card];
                if k.dark {
                    cards.push(k.nav_selected);
                }
                for out in [false, true] {
                    let s = Sweep {
                        at: t,
                        said: t,
                        out,
                        rest: REST,
                    };
                    for i in 0..40 {
                        let l = s.light(t + ms(i * 40));
                        assert!(l.level <= PEAK && l.reach <= 1.001, "{l:?}");
                        let words = l.lifted(k);
                        for card in &cards {
                            for n in 0..=20 {
                                for from in [Side::Left, Side::Right] {
                                    let under = mix(*card, tint, l.at(n as f32 / 20., from));
                                    for ink in [words.text, words.secondary] {
                                        let c = contrast(ink, under);
                                        assert!(c >= 4.5, "{mode:?} {accent:?} {out} {i}: {c}");
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn it_spreads_to_a_faint_glow_and_draws_back_to_nothing() {
        let t = Instant::now();
        let comes = Sweep::spread(t, REST);
        assert_eq!(comes.light(t).level, 0.);
        assert!(comes.light(t + ms(300)).level > 0.2);
        assert!(comes.over(t + COMES));
        let end = comes.light(t + COMES);
        assert!((end.level - REST).abs() < 0.001 && end.reach > 0.99);
        let goes = Sweep { out: true, ..comes };
        assert_eq!(goes.light(t - ms(1)), Light::OPEN);
        assert!((goes.light(t).level - REST).abs() < 0.001, "from its glow");
        assert!(goes.light(t + GOES).level < 0.001);
    }

    #[test]
    fn folders_locked_together_go_one_row_after_the_other() {
        let t = Instant::now();
        let p = |s: &str| PathBuf::from(s);
        let rows = [
            vec![p("/zen"), p("/zen-cache")],
            vec![p("/a")],
            vec![p("/b")],
        ];
        let mut v = VaultLights::default();
        let all = ["/b", "/zen-cache", "/zen", "/a"];
        v.changed(all.iter().map(|s| (p(s), false)).collect(), t);
        v.start(&rows, t);
        let at = |s: &str| v.sweeps[&p(s)].at - t;
        assert_eq!(at("/zen"), at("/zen-cache"), "one row, one light");
        assert_eq!([at("/zen"), at("/a"), at("/b")], [ms(0), STEP, STEP * 2]);
        assert!(v.moving(t + STEP * 2 + GOES - ms(1)));
        assert!(!v.moving(t + STEP * 2 + GOES), "then nothing moves");
        let words = v.sweep(&rows[2], t + STEP).unwrap().words(t + STEP);
        assert!(words > 0.2, "a row that waits says so already: {words}");
        // Those that open together do the same.
        v.settle();
        v.changed(vec![(p("/a"), true), (p("/b"), true)], t);
        v.start(&rows, t);
        assert_eq!(v.sweeps[&p("/a")].at - t, ms(0));
        assert_eq!(v.sweeps[&p("/b")].at - t, STEP);
        // One that opens again before the others were shown.
        v.changed(vec![(p("/a"), true)], t);
        v.changed(vec![(p("/a"), false)], t);
        assert_eq!(v.waiting.as_ref().unwrap().1, [(p("/a"), false)]);
        v.settle();
        assert!(!v.moving(t) && v.waiting.is_none());
    }
}
