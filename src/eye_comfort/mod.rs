//! Eyes Comfort: non-gamma screen dimming, gentle color tints, and the
//! 20-20-20 eye-break reminder timer.
//!
//! - [`overlay`]: lightweight X11 click-through 32-bit ARGB overlay window
//!   (no hardware gamma changes; automatically destroyed if Sauron exits).

pub mod idle;
pub mod overlay;

use std::time::{Duration, Instant};

/// Hard maximum effective opacity for the combined dim + tint coat.
/// Keeps the desktop readable even if both sliders are at 100%.
pub const MAX_COMBINED_ALPHA: f32 = 0.78;

/// Maximum effective opacity contributed by the black dimming coat alone.
pub const MAX_DIM_ALPHA: f32 = 0.75;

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
    Neutral,
    #[default]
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
            dim_level: 25,
            tint: EyeTint::WarmAmber,
            tint_strength: 35,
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
    /// `source-over` compositing, then clamps total alpha to
    /// [`MAX_COMBINED_ALPHA`] so the screen never becomes unreadable.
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
        let clamped_a = raw_a.min(MAX_COMBINED_ALPHA);
        let scale = if raw_a > MAX_COMBINED_ALPHA {
            MAX_COMBINED_ALPHA / raw_a
        } else {
            1.0
        };
        // Black dimming contributes (0, 0, 0) to premultiplied RGB; only the
        // tint contributes non-zero color channels.
        let (tr, tg, tb) = self.tint.rgb();
        let eff_tint_a = tint_a * scale;
        let a_u8 = (clamped_a * 255.0).round().clamp(0.0, 255.0) as u32;
        let r_pre = ((tr as f32) * eff_tint_a).round().clamp(0.0, a_u8 as f32) as u32;
        let g_pre = ((tg as f32) * eff_tint_a).round().clamp(0.0, a_u8 as f32) as u32;
        let b_pre = ((tb as f32) * eff_tint_a).round().clamp(0.0, a_u8 as f32) as u32;
        Some((a_u8 << 24) | (r_pre << 16) | (g_pre << 8) | b_pre)
    }

    /// Effective total screen coat opacity as a whole percentage (`0..=78`).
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
    /// Away from the keyboard and mouse long enough: that counts as a break.
    away: bool,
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
            away: false,
            break_active: false,
        }
    }

    pub fn interval_mins(&self) -> u16 {
        self.interval_mins
    }

    pub fn remaining_secs(&self) -> u32 {
        self.remaining_secs
    }

    pub fn paused_by_lock(&self) -> bool {
        self.paused_by_lock
    }

    /// Away from the keyboard and mouse long enough to count as a break.
    pub fn away(&self) -> bool {
        self.away
    }

    /// No keyboard or mouse input for `idle`: 20 seconds or more of it was
    /// a 20-20-20 break already, so the countdown starts again (and stays
    /// full while you're away). Returns whether it counted as a break.
    pub fn note_idle(&mut self, idle: Duration, now: Instant) -> bool {
        let rested = idle >= Duration::from_secs(u64::from(BREAK_DURATION_SECS));
        if !rested || self.break_active {
            self.away = false;
            return false;
        }
        self.away = true;
        self.reset(now);
        true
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
    fn overlay_respects_hard_readability_safety_cap() {
        let cfg = EyeComfortConfig {
            dim_enabled: true,
            dim_level: 100,
            tint: EyeTint::WarmAmber,
            tint_strength: 100,
            reminder_enabled: false,
            interval_mins: 20,
        };
        let argb = cfg.overlay_argb().expect("overlay should be active");
        let a = ((argb >> 24) & 0xff) as f32 / 255.0;
        let r = (argb >> 16) & 0xff;
        let g = (argb >> 8) & 0xff;
        let b = argb & 0xff;
        assert!(
            a <= MAX_COMBINED_ALPHA + 0.005,
            "combined alpha {a} exceeded safety cap {MAX_COMBINED_ALPHA}"
        );
        // Premultiplied invariant: no channel may exceed alpha.
        let a_u8 = (argb >> 24) & 0xff;
        assert!(r <= a_u8 && g <= a_u8 && b <= a_u8);
        assert!(r > b, "WarmAmber should remain warm (r > b)");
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
        assert!(timer.paused_by_lock());
        assert!(!timer.advance(t0 + Duration::from_secs(331), true, false));
        assert!(!timer.paused_by_lock());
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
    fn being_away_counts_as_a_break_and_the_note_comes_30_s_before() {
        let t0 = Instant::now();
        let mut timer = BreakTimer::new(20, t0);
        timer.advance(t0 + Duration::from_secs(600), true, false);
        assert_eq!(timer.remaining_secs(), 600);
        // A short pause (typing slowly, reading) isn't a break.
        assert!(!timer.note_idle(Duration::from_secs(19), t0 + Duration::from_secs(600)));
        assert!(!timer.away());
        assert_eq!(timer.remaining_secs(), 600);
        // 20 s with no keyboard or mouse was one: the countdown starts over,
        // and stays full while you're away.
        assert!(timer.note_idle(Duration::from_secs(20), t0 + Duration::from_secs(601)));
        assert!(timer.away());
        assert_eq!(timer.remaining_secs(), 1200);
        timer.advance(t0 + Duration::from_secs(700), true, false);
        assert!(timer.note_idle(Duration::from_secs(119), t0 + Duration::from_secs(700)));
        assert_eq!(timer.remaining_secs(), 1200);
        // Back at the keyboard: it counts down again from there.
        assert!(!timer.note_idle(Duration::ZERO, t0 + Duration::from_secs(700)));
        assert!(!timer.away());
        timer.advance(t0 + Duration::from_secs(1700), true, false);
        assert_eq!(timer.remaining_secs(), 200);

        // The note: once, 30 s before the break, not again after that.
        assert!(!timer.warning_due());
        timer.advance(t0 + Duration::from_secs(1869), true, false);
        assert_eq!(timer.remaining_secs(), 31);
        assert!(!timer.warning_due());
        timer.advance(t0 + Duration::from_secs(1870), true, false);
        assert!(timer.warning_due());
        assert!(!timer.warning_due());
        // A postpone gives the next break its own note.
        timer.postpone_mins(1, t0 + Duration::from_secs(1870));
        timer.advance(t0 + Duration::from_secs(1900), true, false);
        assert!(timer.warning_due());
        // While a break window is up, being away changes nothing.
        timer.break_active = true;
        assert!(!timer.note_idle(Duration::from_secs(60), t0 + Duration::from_secs(1900)));
        assert!(timer.break_active);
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
