//! Eyes Comfort: screen dimming, gentle color tints, and the
//! 20-20-20 eye-break reminder timer.
//!
//! - [`gamma`]: the dimming, through the screen's colour tables, and the
//!   helper that puts them back should Sauron crash.
//! - [`overlay`]: the thread that dims the screen, and the click-through X11
//!   window that does it where the tables can't.

pub mod gamma;
pub mod overlay;

use std::time::{Duration, Instant};

/// White is never dimmed below this share of the screen's full brightness,
/// the tint and Night Light counted in. The school's computers log out a
/// session whose screen is too dark, and everything stays readable.
pub const LEAST_BRIGHT: f64 = 0.55;

/// The dimming to turn on when there's none to come back to.
pub const DIM_AT_FIRST: u8 = 40;

/// How strong a colour is until it's changed.
pub const TINT_AT_FIRST: u8 = 35;

/// Maximum effective opacity contributed by the black dimming coat alone:
/// all the way down to [`LEAST_BRIGHT`].
pub const MAX_DIM_ALPHA: f32 = 0.45;

/// Maximum effective opacity contributed by the color tint coat alone.
pub const MAX_TINT_ALPHA: f32 = 0.30;

/// Duration of each 20-20-20 eye break in seconds.
pub const BREAK_DURATION_SECS: u32 = 20;

/// A small note shows this long before a break starts, so it never appears
/// out of nowhere in the middle of something.
pub const WARNING_SECS: u32 = 30;

/// Supported eye-break intervals in minutes.
pub const INTERVAL_OPTIONS: [u16; 3] = [20, 30, 40];

/// Color tint presets for the Eyes Comfort overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EyeTint {
    #[default]
    Neutral,
    WarmAmber,
    Candle,
    CoolBlue,
    SoftSage,
    MutedRose,
}

impl EyeTint {
    pub const ALL: [EyeTint; 6] = [
        EyeTint::Neutral,
        EyeTint::WarmAmber,
        EyeTint::Candle,
        EyeTint::CoolBlue,
        EyeTint::SoftSage,
        EyeTint::MutedRose,
    ];

    pub fn as_ini_str(self) -> &'static str {
        match self {
            EyeTint::Neutral => "neutral",
            EyeTint::WarmAmber => "warm_amber",
            EyeTint::Candle => "candle",
            EyeTint::CoolBlue => "cool_blue",
            EyeTint::SoftSage => "soft_sage",
            EyeTint::MutedRose => "muted_rose",
        }
    }

    pub fn from_name(name: &str) -> Option<EyeTint> {
        let lower = name.trim().to_ascii_lowercase();
        EyeTint::ALL.into_iter().find(|t| t.as_ini_str() == lower)
    }

    pub fn label(self) -> &'static str {
        match self {
            EyeTint::Neutral => "Neutral",
            EyeTint::WarmAmber => "Warm",
            EyeTint::Candle => "Candle",
            EyeTint::CoolBlue => "Cool blue",
            EyeTint::SoftSage => "Soft sage",
            EyeTint::MutedRose => "Rose",
        }
    }

    /// Base RGB color of the tint coat (`Neutral` is pure black dimming).
    pub fn rgb(self) -> (u8, u8, u8) {
        match self {
            EyeTint::Neutral => (0x00, 0x00, 0x00),
            EyeTint::WarmAmber => (0xff, 0xb3, 0x47),
            EyeTint::Candle => (0xff, 0x8c, 0x24),
            EyeTint::CoolBlue => (0x4a, 0x90, 0xe2),
            EyeTint::SoftSage => (0x5c, 0xb8, 0x74),
            EyeTint::MutedRose => (0xc0, 0x6c, 0x84),
        }
    }

    /// UI swatch preview hex color.
    pub fn swatch_hex(self) -> u32 {
        match self {
            EyeTint::Neutral => 0x525252,
            EyeTint::WarmAmber => 0xffb347,
            EyeTint::Candle => 0xff8c24,
            EyeTint::CoolBlue => 0x4a90e2,
            EyeTint::SoftSage => 0x5cb874,
            EyeTint::MutedRose => 0xc06c84,
        }
    }
}

/// Persisted Eyes Comfort preferences (`settings.ini`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EyeComfortConfig {
    /// Whether the dimming/tint screen coat is currently active.
    pub dim_enabled: bool,
    /// Dimming intensity slider (`0..=100`), mapped to `0.0..=MAX_DIM_ALPHA`.
    pub dim_level: u8,
    /// Selected color tint preset.
    pub tint: EyeTint,
    /// Color tint strength slider (`0..=100`), mapped to `0.0..=MAX_TINT_ALPHA`.
    pub tint_strength: u8,
    /// Whether the 20-20-20 eye-break reminder is active.
    pub reminder_enabled: bool,
    /// Break interval in minutes (`20`, `30`, or `40`).
    pub interval_mins: u16,
}

impl Default for EyeComfortConfig {
    fn default() -> Self {
        Self {
            dim_enabled: false,
            dim_level: DIM_AT_FIRST,
            tint: EyeTint::default(),
            tint_strength: TINT_AT_FIRST,
            reminder_enabled: false,
            interval_mins: 20,
        }
    }
}

impl EyeComfortConfig {
    /// Clamp numeric fields to valid ranges (useful after INI parsing).
    pub fn normalize(&mut self) {
        self.dim_level = self.dim_level.min(100);
        self.tint_strength = self.tint_strength.min(100);
        self.interval_mins = normalize_interval(self.interval_mins);
    }

    /// Compute the effective premultiplied 32-bit ARGB pixel for the X11
    /// overlay, or `None` when disabled / transparent.
    ///
    /// Blends the tint layer over the black dimming layer using Porter-Duff
    /// `source-over` compositing, then keeps white at [`LEAST_BRIGHT`].
    pub fn overlay_argb(&self) -> Option<u32> {
        if !self.dim_enabled {
            return None;
        }
        let dim_a = (self.dim_level.min(100) as f32 / 100.0) * MAX_DIM_ALPHA;
        let tint_a = if self.tint == EyeTint::Neutral {
            0.0
        } else {
            (self.tint_strength.min(100) as f32 / 100.0) * MAX_TINT_ALPHA
        };
        let raw_a = tint_a + dim_a * (1.0 - tint_a);
        if raw_a < 0.004 {
            return None;
        }
        // Black dimming contributes (0, 0, 0) to premultiplied RGB; only the
        // tint contributes non-zero color channels.
        let (tr, tg, tb) = self.tint.rgb();
        let a_u8 = (raw_a * 255.0).round().clamp(0.0, 255.0) as u32;
        let pre = |c: u8| (f32::from(c) * tint_a).round().clamp(0.0, a_u8 as f32) as u32;
        let argb = (a_u8 << 24) | (pre(tr) << 16) | (pre(tg) << 8) | pre(tb);
        Some(bright_enough([1.; 3], argb))
    }

    /// Effective total screen coat opacity as a whole percentage (`0..=60`).
    pub fn effective_opacity_pct(&self) -> u8 {
        match self.overlay_argb() {
            Some(argb) => {
                let a = ((argb >> 24) & 0xff) as f32 / 255.0;
                (a * 100.0).round() as u8
            }
            None => 0,
        }
    }
}

/// How bright a colour looks, each part from 0 to 1.
fn brightness([r, g, b]: [f64; 3]) -> f64 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// The coat `argb`, thinner if need be: a screen whose white is `white`
/// before it (Night Light takes some of it) stays at [`LEAST_BRIGHT`]. The
/// more was taken already, the less each step of the slider dims, so its end is
/// always the darkest there is. Nothing is left of it on a screen that's
/// darker than that by itself.
fn bright_enough(white: [f64; 3], argb: u32) -> u32 {
    let part = |shift: u32| f64::from((argb >> shift) & 0xff);
    let (alpha, tint) = (part(24), [part(16), part(8), part(0)]);
    let whole = brightness(white);
    if whole <= LEAST_BRIGHT {
        return 0;
    }
    let spare = whole - LEAST_BRIGHT;
    let taken = brightness([0, 1, 2].map(|i| white[i] * (alpha - tint[i]) / 255.));
    let mut share = spare / (whole * (1. - LEAST_BRIGHT));
    // A tint can take more than black does, of colours Night Light left.
    if taken > 0. {
        share = share.min(spare / taken);
    }
    if share >= 1. {
        return argb;
    }
    // Rounded to the brighter side.
    let alpha = (alpha * share).floor();
    let [r, g, b] = tint.map(|c| (c * share).ceil().min(alpha) as u32);
    ((alpha as u32) << 24) | (r << 16) | (g << 8) | b
}

/// A level saved when the slider went on to 75% black, for the one that ends
/// at [`LEAST_BRIGHT`]: the screen looks the same, or as dark as it now gets.
pub fn level_from_before(level: u8) -> u8 {
    ((u32::from(level) * 5 + 1) / 3).min(100) as u8
}

/// Normalize an interval in minutes to the nearest supported option (`20`, `30`, `40`).
pub fn normalize_interval(mins: u16) -> u16 {
    match mins {
        ..=25 => 20,
        26..=35 => 30,
        _ => 40,
    }
}

/// Pure 20-20-20 eye-break countdown state machine.
#[derive(Debug, Clone)]
pub struct BreakTimer {
    interval_mins: u16,
    remaining_secs: u32,
    /// How long the current countdown is: the interval, or a postpone's
    /// length (which can be longer), so progress starts from 0 either way.
    total_secs: u32,
    last_tick: Instant,
    paused_by_lock: bool,
    locked_since: Option<Instant>,
    /// The note before this countdown's break was shown.
    warned: bool,
    /// True while a break reminder popup is open or waiting.
    pub break_active: bool,
}

impl BreakTimer {
    pub fn new(interval_mins: u16, now: Instant) -> Self {
        let mins = normalize_interval(interval_mins);
        Self {
            interval_mins: mins,
            remaining_secs: u32::from(mins) * 60,
            total_secs: u32::from(mins) * 60,
            last_tick: now,
            paused_by_lock: false,
            locked_since: None,
            warned: false,
            break_active: false,
        }
    }

    pub fn interval_mins(&self) -> u16 {
        self.interval_mins
    }

    pub fn remaining_secs(&self) -> u32 {
        self.remaining_secs
    }

    /// Whether to show the note before the break now: once per countdown,
    /// [`WARNING_SECS`] before it ends.
    pub fn warning_due(&mut self) -> bool {
        if self.warned || self.break_active || self.remaining_secs > WARNING_SECS {
            return false;
        }
        self.warned = true;
        true
    }

    /// Progress fraction (`0.0` = just started, `1.0` = break due).
    pub fn progress(&self) -> f32 {
        let total = self.total_secs.max(1) as f32;
        (1.0 - (self.remaining_secs as f32 / total)).clamp(0.0, 1.0)
    }

    pub fn set_interval(&mut self, mins: u16, now: Instant) {
        self.interval_mins = normalize_interval(mins);
        self.remaining_secs = u32::from(self.interval_mins) * 60;
        self.total_secs = self.remaining_secs;
        self.last_tick = now;
        self.warned = false;
        self.break_active = false;
    }

    pub fn reset(&mut self, now: Instant) {
        self.remaining_secs = u32::from(self.interval_mins) * 60;
        self.total_secs = self.remaining_secs;
        self.last_tick = now;
        self.warned = false;
        self.break_active = false;
    }

    /// The break itself begins: whatever was left of the countdown is over.
    pub fn start_break(&mut self) {
        self.break_active = true;
        self.remaining_secs = 0;
    }

    /// Postpone the next break by `mins` minutes (e.g., 5, 10, 30, or 40 min).
    pub fn postpone_mins(&mut self, mins: u16, now: Instant) {
        let clamped = mins.clamp(1, 60);
        self.remaining_secs = u32::from(clamped) * 60;
        self.total_secs = self.remaining_secs;
        self.last_tick = now;
        self.warned = false;
        self.break_active = false;
    }

    /// Advance the timer to `now`. Returns `true` on the tick when a break
    /// becomes due.
    pub fn advance(&mut self, now: Instant, enabled: bool, screen_locked: bool) -> bool {
        if !enabled {
            self.last_tick = now;
            self.paused_by_lock = false;
            self.locked_since = None;
            return false;
        }
        if screen_locked {
            if !self.paused_by_lock {
                self.paused_by_lock = true;
                self.locked_since = Some(now);
            }
            self.last_tick = now;
            return false;
        }
        if self.paused_by_lock {
            self.paused_by_lock = false;
            let rested_long_enough = self.locked_since.take().is_some_and(|at| {
                now.saturating_duration_since(at)
                    >= Duration::from_secs(u64::from(BREAK_DURATION_SECS))
            });
            if rested_long_enough {
                self.reset(now);
            } else {
                self.last_tick = now;
            }
            return false;
        }
        if self.break_active {
            self.last_tick = now;
            return false;
        }
        let elapsed = now.saturating_duration_since(self.last_tick).as_secs();
        if elapsed == 0 {
            return false;
        }
        // Move on by whole seconds only, keeping the fraction for the next
        // tick: setting it to `now` would drop it every time, and the
        // countdown would fall behind the clock.
        self.last_tick += Duration::from_secs(elapsed);
        self.remaining_secs = self
            .remaining_secs
            .saturating_sub(u32::try_from(elapsed).unwrap_or(u32::MAX));
        if self.remaining_secs == 0 {
            self.break_active = true;
            return true;
        }
        false
    }
}

/// Format seconds cleanly as `MM:SS` (e.g. `19:42`).
pub fn format_countdown(secs: u32) -> String {
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_stays_bright_enough_whatever_is_chosen() {
        // No Night Light, a warm one, its warmest, and a screen it's too
        // dark on already.
        let whites = [[1.; 3], [1., 0.714, 0.418], [1., 0.42, 0.], [0.5; 3]];
        for (n, white) in whites.into_iter().enumerate() {
            let whole = brightness(white);
            for tint in EyeTint::ALL {
                for strength in [0, 1, 35, 100] {
                    let mut last = f64::MAX;
                    for level in 0..=100 {
                        let cfg = EyeComfortConfig {
                            dim_enabled: true,
                            dim_level: level,
                            tint,
                            tint_strength: strength,
                            ..Default::default()
                        };
                        let Some(argb) = cfg.overlay_argb() else {
                            continue;
                        };
                        let argb = bright_enough(white, argb);
                        let part = |shift: u32| f64::from((argb >> shift) & 0xff) / 255.;
                        let a = part(24);
                        let tints = [part(16), part(8), part(0)];
                        assert!(tints.iter().all(|c| *c <= a), "premultiplied");
                        let left = brightness([0, 1, 2].map(|i| white[i] * (1. - a + tints[i])));
                        let what = format!("{n} {tint:?} {strength} at {level}: {left}");
                        assert!(left >= LEAST_BRIGHT.min(whole) - 1e-9, "{what}");
                        // Turning it further never brightens the screen, but
                        // for the rounding.
                        assert!(left <= last + 0.009, "{what} after {last}");
                        last = left;
                    }
                    // Its end is the darkest there is, but for a tint that
                    // gives light.
                    if tint == EyeTint::Neutral && whole > LEAST_BRIGHT {
                        assert!(last < LEAST_BRIGHT + 0.005, "{n}: {last}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_slider_ends_where_60_was_and_saved_levels_look_the_same() {
        let black = |level: f32, most: f32| level / 100. * most;
        for old in 0..=60 {
            let now = f32::from(level_from_before(old));
            assert!((black(now, MAX_DIM_ALPHA) - black(f32::from(old), 0.75)).abs() < 0.004);
        }
        for old in 60..=100 {
            assert_eq!(level_from_before(old), 100);
        }
        assert_eq!((level_from_before(0), level_from_before(1)), (0, 2));
        assert_eq!(level_from_before(u8::MAX), 100);
    }

    #[test]
    fn disabled_or_zero_overlay_returns_none() {
        let mut cfg = EyeComfortConfig::default();
        assert_eq!(cfg.overlay_argb(), None);

        cfg.dim_enabled = true;
        cfg.dim_level = 0;
        cfg.tint = EyeTint::Neutral;
        assert_eq!(cfg.overlay_argb(), None);
    }

    #[test]
    fn cool_blue_tint_has_stronger_blue_channel() {
        let cfg = EyeComfortConfig {
            dim_enabled: true,
            dim_level: 20,
            tint: EyeTint::CoolBlue,
            tint_strength: 60,
            ..Default::default()
        };
        let argb = cfg.overlay_argb().unwrap();
        let r = (argb >> 16) & 0xff;
        let b = argb & 0xff;
        assert!(b > r, "CoolBlue should have b > r (got r={r}, b={b})");
    }

    #[test]
    fn break_timer_counts_down_and_resets_after_long_lock() {
        let t0 = Instant::now();
        let mut timer = BreakTimer::new(20, t0);
        assert_eq!(timer.remaining_secs(), 1200);

        // 5 minutes pass -> 900s left
        assert!(!timer.advance(t0 + Duration::from_secs(300), true, false));
        assert_eq!(timer.remaining_secs(), 900);

        // Lock screen for 30s -> pauses, then resets to 1200s on unlock
        assert!(!timer.advance(t0 + Duration::from_secs(301), true, true));
        assert!(timer.paused_by_lock);
        assert!(!timer.advance(t0 + Duration::from_secs(331), true, false));
        assert!(!timer.paused_by_lock);
        assert_eq!(timer.remaining_secs(), 1200);

        // Postpone to 30 min -> 1800s
        timer.postpone_mins(30, t0 + Duration::from_secs(331));
        assert_eq!(timer.remaining_secs(), 1800);

        // Advance 1800s -> break becomes due
        assert!(timer.advance(t0 + Duration::from_secs(2131), true, false));
        assert!(timer.break_active);
        assert_eq!(timer.remaining_secs(), 0);
    }

    #[test]
    fn break_timer_keeps_up_with_the_clock_between_uneven_ticks() {
        // Ticks a little late each time must not lose the fractions.
        let t0 = Instant::now();
        let mut timer = BreakTimer::new(20, t0);
        for i in 1..=10u64 {
            timer.advance(t0 + Duration::from_millis(1050 * i), true, false);
        }
        // 10.5 s have passed: 10 whole seconds counted, none lost.
        assert_eq!(timer.remaining_secs(), 1190);
        // A tick a hair early (0.999 s later) still counts its second next time.
        let mut timer = BreakTimer::new(20, t0);
        timer.advance(t0 + Duration::from_millis(999), true, false);
        timer.advance(t0 + Duration::from_millis(2000), true, false);
        assert_eq!(timer.remaining_secs(), 1198);
    }

    #[test]
    fn the_note_comes_once_30_s_before_each_break() {
        let t0 = Instant::now();
        let mut timer = BreakTimer::new(20, t0);
        assert!(!timer.warning_due());
        timer.advance(t0 + Duration::from_secs(1169), true, false);
        assert_eq!(timer.remaining_secs(), 31);
        assert!(!timer.warning_due());
        timer.advance(t0 + Duration::from_secs(1170), true, false);
        assert!(timer.warning_due());
        assert!(!timer.warning_due());
        // A postpone gives the next break its own note.
        timer.postpone_mins(1, t0 + Duration::from_secs(1170));
        timer.advance(t0 + Duration::from_secs(1200), true, false);
        assert!(timer.warning_due());
    }

    #[test]
    fn progress_starts_from_zero_after_a_postpone_longer_than_the_interval() {
        let t0 = Instant::now();
        let mut timer = BreakTimer::new(20, t0);
        timer.postpone_mins(40, t0);
        assert_eq!(timer.progress(), 0.0);
        // A minute into the 40: the bar moves at once, not after 20 minutes.
        timer.advance(t0 + Duration::from_secs(60), true, false);
        assert!((timer.progress() - 1. / 40.).abs() < 1e-4);
        // Back to the interval after a reset.
        timer.reset(t0 + Duration::from_secs(60));
        assert_eq!(timer.progress(), 0.0);
        timer.advance(t0 + Duration::from_secs(120), true, false);
        assert!((timer.progress() - 1. / 20.).abs() < 1e-4);
    }

    #[test]
    fn interval_normalization_picks_20_30_or_40() {
        assert_eq!(normalize_interval(15), 20);
        assert_eq!(normalize_interval(20), 20);
        assert_eq!(normalize_interval(30), 30);
        assert_eq!(normalize_interval(40), 40);
        assert_eq!(normalize_interval(55), 40);
    }
}
