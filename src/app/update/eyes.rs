//! Eyes Comfort state and update handlers (dimming coat, color tint, 20-20-20 timer).

use crate::{
    app::{
        desktop_clock::{Eyes, EyesCmd, NextBreak},
        notify, off_runtime_result,
        settle::{Look, Settling},
        App, Modal, Msg,
    },
    eye_popup::{self, EyeBreakChoice, WarningChoice},
    theme::Colors,
};
use iced::Task;
use sauron::cli::Tab;
use sauron::eye_comfort::{
    overlay::OverlayHandle, BreakTimer, EyeComfortConfig, EyeTint, TINT_AT_FIRST,
};
use std::time::Instant;

pub struct EyesState {
    pub overlay: OverlayHandle,
    pub timer: BreakTimer,
    /// The last tick, by the clock that stops while the computer sleeps and
    /// by the one that doesn't.
    pub ticked: Option<(Instant, std::time::Duration)>,
    /// A break window (or the note before it) is open: never open a second
    /// one (postponing or turning reminders off while it's up doesn't close it).
    pub popup_open: bool,
    /// How the page looks, on its way or at rest.
    pub looks: Settling,
    /// Its light is in the person's hand.
    pub held: bool,
    /// The colours to choose from show.
    pub colours: bool,
    /// What else there is about breaks shows, under their line.
    pub more: bool,
    /// How long to put the break off shows, there.
    pub later: bool,
    /// When the island was last asked to show its slider.
    pub taught: Option<Instant>,
    /// The page is on screen.
    pub on_page: bool,
}

impl EyesState {
    pub fn new(cfg: &EyeComfortConfig) -> Self {
        let mut overlay = if cfg!(test) {
            OverlayHandle::idle()
        } else {
            OverlayHandle::new()
        };
        overlay.apply(cfg.overlay_argb());
        Self {
            overlay,
            timer: BreakTimer::new(cfg.interval_mins, Instant::now()),
            ticked: None,
            popup_open: false,
            // How it looks is known once the page opens.
            looks: Settling::new(Look::default()),
            held: false,
            colours: false,
            more: false,
            later: false,
            taught: None,
            on_page: false,
        }
    }

    /// What was open on the page closes.
    fn close(&mut self) {
        (self.colours, self.more, self.later) = (false, false, false);
    }
}

impl App {
    /// After every message: the Eyes page goes where it should be. Left, or
    /// hidden, it forgets what was open.
    pub(super) fn follow_eyes(&mut self, now: Instant) {
        let on_page = self.tab == Tab::Eyes && !self.hidden;
        let opens = on_page && !self.eyes.on_page;
        if !on_page {
            if std::mem::replace(&mut self.eyes.on_page, false) {
                self.eyes.held = false;
                self.eyes.close();
            }
            return;
        }
        self.eyes.on_page = true;
        let look = self.eyes_look();
        // A break is on, or something is in front: nothing is held any more.
        if look.rest > 0. || self.modal.is_some() {
            self.eyes.held = false;
        }
        // Out of focus nothing is drawn on the way, so it's there at once.
        let still = opens || self.calm() || !self.focused;
        self.eyes.looks.go(look, now, self.eyes.held, still);
    }

    /// Eyes as the island's pill shows it.
    pub(in crate::app) fn island_eyes(&self) -> Eyes {
        let ec = &self.c.eye_comfort;
        let timer = &self.eyes.timer;
        Eyes {
            dim: ec.dim_enabled,
            level: ec.dim_level,
            tint: (ec.tint != EyeTint::Neutral).then(|| ec.tint.rgb()),
            next: ec.reminder_enabled.then(|| NextBreak {
                mins: timer.remaining_secs().div_ceil(60).clamp(1, 60) as u8,
                done: (timer.progress() * 100.) as u8,
            }),
        }
    }

    /// The island's pill was slid, or a word of Eyes on it clicked.
    pub(in crate::app) fn eyes_from_island(&mut self, cmd: EyesCmd) -> Task<Msg> {
        self.know_slider();
        match cmd {
            EyesCmd::Dim { on, level } => {
                let was = self.c.eye_comfort.dim_enabled;
                let ec = &mut self.c.eye_comfort;
                ec.dim_enabled = on;
                ec.dim_level = level.clamp(1, 100);
                self.eyes.held = false;
                self.sync_eye_overlay();
                if self.c.eye_comfort.dim_enabled != was {
                    self.flipped = Some(("eye_dim".into(), Instant::now()));
                }
                self.ui_dirty_at = Some(Instant::now());
                Task::none()
            }
            // Asked for twice, the countdown doesn't start over.
            EyesCmd::Breaks(on) if on == self.c.eye_comfort.reminder_enabled => Task::none(),
            EyesCmd::Breaks(on) => self.handle_eyes(Msg::EyeReminderToggle(on)),
            EyesCmd::Known => Task::none(),
        }
    }

    pub(in crate::app) fn sync_eye_overlay(&mut self) {
        // "On" but drawing nothing (say, dimming at 0 and the tint at 0)
        // would show the switch on next to an "Off" badge: it's off.
        let ec = &mut self.c.eye_comfort;
        if ec.dim_enabled && ec.overlay_argb().is_none() {
            ec.dim_enabled = false;
        }
        if !ec.dim_enabled {
            self.eyes.colours = false;
        }
        self.eyes.overlay.apply(self.c.eye_comfort.overlay_argb());
    }

    pub(in crate::app) fn tick_eye_break(&mut self) -> Task<Msg> {
        self.teach_slider_once();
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
                if now >= until && enabled && !locked {
                    self.break_moment(true);
                }
                return self.update(Msg::EyeWarningClosed(Ok(WarningChoice::Start)));
            }
            return Task::none();
        }
        // Asleep a while, the eyes had their rest: it starts over.
        let booted = sauron::face::session::since_boot();
        let last = self.eyes.ticked.replace((now, booted));
        let slept = last.is_some_and(|(at, was)| {
            let away = booted.saturating_sub(was);
            let asleep = away.saturating_sub(now.saturating_duration_since(at));
            asleep.as_secs() >= u64::from(sauron::eye_comfort::BREAK_DURATION_SECS)
        });
        if slept && !self.eyes.timer.break_active {
            self.eyes.timer.reset(now);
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
        self.eyes.timer.start_break();
        self.eyes.close();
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
        // With breaks off nothing counts down, so "Later" would never come.
        let later = self.c.eye_comfort.reminder_enabled;
        Task::perform(
            off_runtime_result("eye break window", move || {
                let program = std::path::PathBuf::from(crate::app::SELF_EXE);
                eye_popup::show(&program, dark, calm, later)
            }),
            Msg::EyeBreakClosed,
        )
    }

    pub(super) fn handle_eyes(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::EyeDimToggle(on) => {
                self.flipped = Some(("eye_dim".into(), Instant::now()));
                self.eyes.held = false;
                self.c.eye_comfort.dim_enabled = on;
                if on && self.c.eye_comfort.dim_level == 0 {
                    self.c.eye_comfort.dim_level = sauron::eye_comfort::DIM_AT_FIRST;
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
            Msg::EyePull(level) => {
                let was = self.c.eye_comfort.dim_enabled;
                self.eyes.held = true;
                self.eyes.colours = false;
                let _ = self.handle_eyes(Msg::EyeDimLevel(level));
                if self.c.eye_comfort.dim_enabled != was {
                    self.flipped = Some(("eye_dim".into(), Instant::now()));
                }
            }
            Msg::EyeLetGo => self.eyes.held = false,
            Msg::EyeLater(on) => self.eyes.later = on,
            Msg::EyeMore(on) => (self.eyes.more, self.eyes.later) = (on, false),
            Msg::EyeColours(on) => self.eyes.colours = on,
            Msg::EyeTint(tint) => {
                self.eyes.colours = false;
                self.c.eye_comfort.tint = tint;
                // A strength saved at nothing would leave the colour out.
                if self.c.eye_comfort.tint_strength == 0 {
                    self.c.eye_comfort.tint_strength = TINT_AT_FIRST;
                }
                self.sync_eye_overlay();
                self.ui_dirty_at = Some(Instant::now());
            }
            Msg::EyeReminderToggle(on) => {
                self.eyes.later = false;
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
                if self.c.eye_comfort.interval_mins != norm {
                    let before = sauron::eye_comfort::INTERVAL_OPTIONS
                        .iter()
                        .position(|m| *m == self.c.eye_comfort.interval_mins);
                    self.segment_moved = Some(("eye-every", before.unwrap_or(0), Instant::now()));
                    self.c.eye_comfort.interval_mins = norm;
                    self.eyes.timer.set_interval(norm, Instant::now());
                    self.save();
                }
            }
            Msg::EyePostpone(mins) => {
                self.eyes.later = false;
                self.eyes.timer.postpone_mins(mins, Instant::now());
                self.notice = format!("Next eye break postponed to {mins} min.");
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
                        self.eyes.later = false;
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
