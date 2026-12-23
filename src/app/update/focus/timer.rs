//! The Focus timer: sprints, Pomodoro rounds, attaching a task, and the
//! chime and notification when a phase ends.

use super::{FocusMsg, SPRINT_FIELD};
use crate::app::{
    focus::{Mode, TimerEvent, ROUNDS, SPRINT_PRESETS},
    App, Msg,
};
use iced::Task as Cmd;
use sauron::focus::{self as files, Section};
use std::time::Instant;

/// Plain-word desktop notification for a timer phase transition.
pub(in crate::app) fn timer_alert_text(event: TimerEvent, attached: Option<&str>) -> String {
    match event {
        TimerEvent::SprintFinished => match attached {
            Some(title) => format!("Sprint done — {title}."),
            None => "Sprint done — time for a quick break.".into(),
        },
        TimerEvent::BreakStarted { break_min, round } => {
            format!("Round {round} done — take a {break_min} min break.")
        }
        TimerEvent::BreakEnded { round } => {
            format!("Break's over — round {round} of {ROUNDS}.")
        }
        TimerEvent::PomodoroFinished => format!("All {ROUNDS} rounds done — nice work."),
    }
}

/// Plays a gentle system sound off the UI runtime if one is available.
pub(super) fn play_soft_chime() -> Cmd<Msg> {
    #[cfg(test)]
    {
        Cmd::none()
    }
    #[cfg(not(test))]
    {
        Cmd::perform(
            crate::app::off_runtime("timer chime", || {
                let sound = [
                    "/usr/share/sounds/freedesktop/stereo/complete.oga",
                    "/usr/share/sounds/freedesktop/stereo/message.oga",
                    "/usr/share/sounds/gnome/default/alerts/glass.ogg",
                    "/usr/share/sounds/freedesktop/stereo/bell.oga",
                ]
                .into_iter()
                .find(|p| std::path::Path::new(p).is_file());
                let Some(path) = sound else {
                    return;
                };
                for player in ["paplay", "pw-play"] {
                    if sauron::tools::command(player)
                        .arg(path)
                        .status()
                        .is_ok_and(|s| s.success())
                    {
                        break;
                    }
                }
            }),
            |_| Msg::Nothing,
        )
    }
}

impl App {
    /// Timer messages, routed here by `handle_focus`.
    pub(super) fn focus_timer_msg(&mut self, msg: FocusMsg) -> Cmd<Msg> {
        match msg {
            FocusMsg::Toggle => {
                let f = &mut self.focus;
                if f.timer.finished {
                    f.timer.reset();
                }
                f.timer.running = !f.timer.running;
                f.last_tick = Some(Instant::now());
            }
            FocusMsg::Reset => self.focus.timer.reset(),
            FocusMsg::Mode(m) => {
                let t = &mut self.focus.timer;
                if t.mode != m {
                    t.mode = m;
                    t.reset();
                }
            }
            FocusMsg::Sprint(min) => {
                let clamped = files::clamp_sprint_min(min);
                let f = &mut self.focus;
                f.timer.mode = Mode::Sprint;
                f.timer.sprint_min = clamped;
                f.timer.reset();
                f.sprint_draft = clamped.to_string();
                f.sprint_custom = !SPRINT_PRESETS.contains(&clamped);
                self.c.focus_sprint_min = clamped;
                self.save();
            }
            FocusMsg::SprintCustomToggle => {
                let f = &mut self.focus;
                f.sprint_custom = !f.sprint_custom;
                if f.sprint_custom {
                    f.sprint_draft = f.timer.sprint_min.to_string();
                    return iced::widget::operation::focus(SPRINT_FIELD);
                }
            }
            FocusMsg::SprintDraft(s) => {
                self.focus.sprint_draft = s.chars().filter(char::is_ascii_digit).take(3).collect();
            }
            FocusMsg::SprintApply => {
                let Ok(val) = self.focus.sprint_draft.trim().parse::<u32>() else {
                    self.focus.sprint_draft = self.focus.timer.sprint_min.to_string();
                    return Cmd::none();
                };
                let clamped = files::clamp_sprint_min(val);
                let f = &mut self.focus;
                f.timer.mode = Mode::Sprint;
                f.timer.sprint_min = clamped;
                f.timer.reset();
                f.sprint_draft = clamped.to_string();
                f.sprint_custom = !SPRINT_PRESETS.contains(&clamped);
                self.c.focus_sprint_min = clamped;
                self.save();
            }
            FocusMsg::PomoWorkDraft(s) => {
                self.focus.pomo_work_draft =
                    s.chars().filter(char::is_ascii_digit).take(3).collect();
            }
            FocusMsg::PomoBreakDraft(s) => {
                self.focus.pomo_break_draft =
                    s.chars().filter(char::is_ascii_digit).take(2).collect();
            }
            FocusMsg::PomoStep { work, delta } => {
                let f = &mut self.focus;
                if work {
                    let next = (f.timer.work_min as i32 + delta).max(1) as u32;
                    let clamped = files::clamp_pomo_work_min(next);
                    f.timer.work_min = clamped;
                    f.pomo_work_draft = clamped.to_string();
                    self.c.focus_pomo_work_min = clamped;
                } else {
                    let next = (f.timer.break_min as i32 + delta).max(1) as u32;
                    let clamped = files::clamp_pomo_break_min(next);
                    f.timer.break_min = clamped;
                    f.pomo_break_draft = clamped.to_string();
                    self.c.focus_pomo_break_min = clamped;
                }
                self.focus.timer.mode = Mode::Pomodoro;
                self.focus.timer.reset();
                self.save();
            }
            FocusMsg::PomoApply => {
                let work = self
                    .focus
                    .pomo_work_draft
                    .trim()
                    .parse::<u32>()
                    .map(files::clamp_pomo_work_min)
                    .unwrap_or(self.focus.timer.work_min);
                let brk = self
                    .focus
                    .pomo_break_draft
                    .trim()
                    .parse::<u32>()
                    .map(files::clamp_pomo_break_min)
                    .unwrap_or(self.focus.timer.break_min);
                let f = &mut self.focus;
                f.timer.mode = Mode::Pomodoro;
                f.timer.work_min = work;
                f.timer.break_min = brk;
                f.timer.reset();
                f.pomo_work_draft = work.to_string();
                f.pomo_break_draft = brk.to_string();
                self.c.focus_pomo_work_min = work;
                self.c.focus_pomo_break_min = brk;
                self.save();
            }
            FocusMsg::Attach(id) => {
                let f = &mut self.focus;
                if f.task(id).is_some_and(|t| t.section != Section::Done) {
                    f.attached = if f.attached == Some(id) {
                        None
                    } else {
                        Some(id)
                    };
                }
                f.task_picker = false;
            }
            FocusMsg::Detach => {
                self.focus.attached = None;
                self.focus.task_picker = false;
            }
            FocusMsg::TaskPicker(open) => {
                self.focus.task_picker = open;
            }
            _ => unreachable!(),
        }
        Cmd::none()
    }
}
