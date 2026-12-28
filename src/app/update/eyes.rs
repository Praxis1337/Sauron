//! Eyes Comfort state and update handlers (dimming coat, color tint, 20-20-20 timer).

use crate::{
    app::{notify, off_runtime_result, App, Modal, Msg},
    eye_popup::{self, EyeBreakChoice, WarningChoice},
    theme::Colors,
};
use iced::Task;
use sauron::eye_comfort::{overlay::OverlayHandle, BreakTimer, EyeComfortConfig};
use std::time::Instant;

pub struct EyesState {
    pub overlay: OverlayHandle,
    pub timer: BreakTimer,
    /// A break window (or the note before it) is open: never open a second
    /// one (postponing or turning reminders off while it's up doesn't close it).
    pub popup_open: bool,
}

impl EyesState {
    pub fn new(cfg: &EyeComfortConfig) -> Self {
        let mut overlay = OverlayHandle::new();
        overlay.apply(cfg.overlay_argb());
        Self {
            overlay,
            timer: BreakTimer::new(cfg.interval_mins, Instant::now()),
            popup_open: false,
        }
    }
}

impl App {
    pub(super) fn sync_eye_overlay(&mut self) {
        // "On" but drawing nothing (say, dimming at 0 and the tint at 0)
        // would show the switch on next to an "Off" badge: it's off.
        let ec = &mut self.c.eye_comfort;
        if ec.dim_enabled && ec.overlay_argb().is_none() {
            ec.dim_enabled = false;
        }
        self.eyes.overlay.apply(self.c.eye_comfort.overlay_argb());
    }

    pub(in crate::app) fn tick_eye_break(&mut self) -> Task<Msg> {
        let now = Instant::now();
        let enabled = self.c.eye_comfort.reminder_enabled;
        let locked = self.logtime.snap.currently_locked;
        // Count down continuously regardless of active tab or keyboard/mouse
        // pauses (reading/watching still strains eyes); only screen lock
        // pauses and resets the break timer.
        // The note in the island: the break starts once its 30 seconds are
        // up, unless it was answered (or reminders went off, or the screen
        // locked) first.
        if let Some((_, until)) = self.desktop_clock.note {
            if now >= until || !enabled || locked || !self.eyes.timer.break_active {
                self.desktop_clock.note = None;
                return self.update(Msg::EyeWarningClosed(Ok(WarningChoice::Start)));
            }
            return Task::none();
        }
        let due = self.eyes.timer.advance(now, enabled, locked);
        if due {
            return self.launch_eye_break_popup();
        }
        if enabled && !locked && self.eyes.timer.warning_due() {
            return self.launch_eye_warning();
        }
        Task::none()
    }

    /// The small note 30 seconds before a break. The countdown waits on it:
    /// when it closes the break starts, or is snoozed.
    pub(in crate::app) fn launch_eye_warning(&mut self) -> Task<Msg> {
        if self.eyes.popup_open || self.desktop_clock.note.is_some() {
            return Task::none();
        }
        self.eyes.timer.break_active = true;
        // The island asks, when it can be seen and no alert has it; else the
        // note's own window.
        if self.island_note() {
            return Task::none();
        }
        self.eyes.popup_open = true;
        if cfg!(test) {
            return Task::none();
        }
        let (dark, calm) = (Colors::new(self.appearance()).dark, self.calm());
        Task::perform(
            off_runtime_result("eye break note", move || {
                let program = std::path::PathBuf::from(crate::app::SELF_EXE);
                eye_popup::show_warning(&program, dark, calm)
            }),
            Msg::EyeWarningClosed,
        )
    }

    fn launch_eye_break_popup(&mut self) -> Task<Msg> {
        self.eyes.timer.break_active = true;
        self.desktop_clock.note = None;
        // One break window at a time.
        if self.eyes.popup_open {
            return Task::none();
        }
        self.eyes.popup_open = true;
        if cfg!(test) {
            return Task::none();
        }
        let (dark, calm) = (Colors::new(self.appearance()).dark, self.calm());
        Task::perform(
            off_runtime_result("eye break window", move || {
                let program = std::path::PathBuf::from(crate::app::SELF_EXE);
                eye_popup::show(&program, dark, calm)
            }),
            Msg::EyeBreakClosed,
        )
    }

    pub(super) fn handle_eyes(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::EyeDimToggle(on) => {
                self.flipped = Some(("eye_dim".into(), Instant::now()));
                self.c.eye_comfort.dim_enabled = on;
                if on && self.c.eye_comfort.dim_level == 0 {
                    self.c.eye_comfort.dim_level = 25;
                }
                self.sync_eye_overlay();
                self.ui_dirty_at = Some(Instant::now());
            }
            Msg::EyeDimLevel(level) => {
                let clamped = level.min(100);
                self.c.eye_comfort.dim_level = clamped;
                // Sliding up from 0 turns the coat on; sliding all the way to
                // 0 turns it off, tint and all (Home's slider shows 0 then).
                self.c.eye_comfort.dim_enabled = clamped > 0;
                self.sync_eye_overlay();
                self.ui_dirty_at = Some(Instant::now());
            }
            Msg::EyeTint(tint) => {
                self.c.eye_comfort.tint = tint;
                self.sync_eye_overlay();
                self.ui_dirty_at = Some(Instant::now());
            }
            Msg::EyeTintStrength(strength) => {
                self.c.eye_comfort.tint_strength = strength.min(100);
                self.sync_eye_overlay();
                self.ui_dirty_at = Some(Instant::now());
            }
            Msg::EyeReminderToggle(on) => {
                self.flipped = Some(("eye_reminder".into(), Instant::now()));
                self.c.eye_comfort.reminder_enabled = on;
                if on {
                    self.eyes.timer.reset(Instant::now());
                } else {
                    self.eyes.timer.break_active = false;
                }
                self.save();
            }
            Msg::EyeInterval(mins) => {
                let norm = sauron::eye_comfort::normalize_interval(mins);
                let prev = match self.c.eye_comfort.interval_mins {
                    20 => 0,
                    30 => 1,
                    _ => 2,
                };
                if self.c.eye_comfort.interval_mins != norm {
                    self.segment_moved = Some(("eye_interval", prev, Instant::now()));
                    self.c.eye_comfort.interval_mins = norm;
                    self.eyes.timer.set_interval(norm, Instant::now());
                    self.save();
                }
            }
            Msg::EyePostpone(mins) => {
                self.eyes.timer.postpone_mins(mins, Instant::now());
                self.notice = format!("Next eye break postponed to {mins} min.");
            }
            Msg::EyeResetTimer => {
                self.eyes.timer.reset(Instant::now());
            }
            Msg::EyeTakeBreakNow => {
                if !self.eyes.popup_open {
                    return self.launch_eye_break_popup();
                }
            }
            Msg::EyeBreakClosed(res) => {
                self.eyes.popup_open = false;
                return self.eye_break_closed(res);
            }
            Msg::EyeWarningClosed(res) => {
                self.eyes.popup_open = false;
                let now = Instant::now();
                // Reminders turned off meanwhile: no break after all.
                if !self.c.eye_comfort.reminder_enabled {
                    self.eyes.timer.reset(now);
                    return Task::none();
                }
                // Postponed or reset from the main window while the note was
                // up: that choice wins.
                if !self.eyes.timer.break_active {
                    return Task::none();
                }
                // Screen locked meanwhile: that is a break, no popup behind it.
                if self.logtime.snap.currently_locked {
                    self.eyes.timer.reset(now);
                    return Task::none();
                }
                match res {
                    Ok(WarningChoice::Snooze(mins)) => {
                        self.eyes.timer.postpone_mins(mins, now);
                    }
                    // Time's up or "Start now" (or the note couldn't show):
                    // the break itself.
                    Ok(WarningChoice::Start) | Err(_) => return self.launch_eye_break_popup(),
                }
            }
            Msg::EyeShowInfo => {
                self.open(Modal::EyeRuleInfo);
            }
            _ => unreachable!(),
        }
        Task::none()
    }

    /// The break window closed with the person's choice.
    fn eye_break_closed(&mut self, res: Result<EyeBreakChoice, String>) -> Task<Msg> {
        // Postponed from the main window during the break: that choice wins,
        // unless the window itself was asked for a later one.
        if self.eyes.timer.break_active && !matches!(res, Ok(EyeBreakChoice::Postpone(_))) {
            self.eyes.timer.reset(Instant::now());
        }
        match res {
            Ok(EyeBreakChoice::Done) => {}
            Ok(EyeBreakChoice::Postpone(mins)) => {
                self.eyes.timer.postpone_mins(mins, Instant::now());
            }
            Err(_) => {
                return notify(vec![
                    "20-20-20 Eye Break: look at something ~20 feet away for 20 seconds.".into(),
                ]);
            }
        }
        Task::none()
    }
}
