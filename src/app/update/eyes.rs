//! Eyes Comfort state and update handlers (dimming coat, color tint, 20-20-20 timer).

use crate::{
    app::{notify, off_runtime_result, App, Modal, Msg},
    eye_popup::{self, EyeBreakChoice},
    theme::Colors,
};
use iced::Task;
use sauron::eye_comfort::{overlay::OverlayHandle, BreakTimer, EyeComfortConfig};
use std::time::Instant;

pub struct EyesState {
    pub overlay: OverlayHandle,
    pub timer: BreakTimer,
    /// A break window is open: never open a second one (postponing or
    /// turning reminders off while it's up doesn't close it).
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

    pub(super) fn tick_eye_break(&mut self) -> Task<Msg> {
        let due = self.eyes.timer.advance(
            Instant::now(),
            self.c.eye_comfort.reminder_enabled,
            self.logtime.snap.currently_locked,
        );
        if due {
            return self.launch_eye_break_popup();
        }
        Task::none()
    }

    fn launch_eye_break_popup(&mut self) -> Task<Msg> {
        self.eyes.timer.break_active = true;
        // One break window at a time.
        if self.eyes.popup_open {
            return Task::none();
        }
        self.eyes.popup_open = true;
        if cfg!(test) {
            return Task::none();
        }
        let dark = Colors::new(self.appearance()).dark;
        Task::perform(
            off_runtime_result("eye break window", move || {
                let program = std::path::PathBuf::from("/proc/self/exe");
                eye_popup::show(&program, dark)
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
            Msg::EyeShowInfo => {
                self.open(Modal::EyeRuleInfo);
            }
            _ => unreachable!(),
        }
        Task::none()
    }

    /// The break window closed with the person's choice.
    fn eye_break_closed(&mut self, res: Result<EyeBreakChoice, String>) -> Task<Msg> {
        match res {
            Ok(EyeBreakChoice::Done) => {
                self.eyes.timer.reset(Instant::now());
            }
            Ok(EyeBreakChoice::Postpone(mins)) => {
                self.eyes.timer.postpone_mins(mins, Instant::now());
            }
            Err(_) => {
                self.eyes.timer.reset(Instant::now());
                return notify(vec![
                    "20-20-20 Eye Break: look at something ~20 feet away for 20 seconds.".into(),
                ]);
            }
        }
        Task::none()
    }
}
