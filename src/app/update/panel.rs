//! Top-bar GNOME Shell extension bridge: live `panel.json` syncing,
//! installer/enable actions, and incoming socket commands from the extension.

use crate::app::{
    focus::Mode, off_runtime, off_runtime_result, show_window, update::focus::FocusMsg, App, Msg,
};
use iced::Task;
use sauron::{
    cli::Tab,
    instance::Request,
    panel_ext::{
        self, LogTimePanel, PanelState, TimerPanel, MAX_DAILY_GOAL_MINS, MAX_WEEKLY_GOAL_MINS,
        MIN_DAILY_GOAL_MINS, MIN_WEEKLY_GOAL_MINS,
    },
};
use std::time::{Duration, Instant};

impl App {
    /// Build and atomically write `$XDG_RUNTIME_DIR/sauron/panel.json`.
    /// Deduplicates identical snapshots unless `force` or 15s heartbeat elapsed.
    pub(in crate::app) fn sync_panel_json(&mut self, force: bool) {
        if cfg!(test) {
            return;
        }
        let now_inst = Instant::now();
        let snap = &self.logtime.snap;
        let week = snap.week_for(self.c.week_start);
        let daily_goal_secs = u64::from(self.c.panel.daily_goal_mins) * 60;
        let weekly_goal_secs = u64::from(self.c.panel.weekly_goal_mins) * 60;
        let daily_left_secs = daily_goal_secs.saturating_sub(snap.today_secs);

        let t = &self.focus.timer;
        let mode_str = match t.mode {
            Mode::Flow => "flow",
            Mode::Sprint => "sprint",
            Mode::Pomodoro => "pomodoro",
        };
        let task_title = self
            .focus
            .attached_task()
            .or_else(|| self.focus.now().next())
            .map(|task| task.title.clone())
            .unwrap_or_default();

        let state = PanelState {
            updated_at: chrono::Utc::now().timestamp(),
            prefs: self.c.panel.clone(),
            logtime: LogTimePanel {
                today_secs: snap.today_secs,
                daily_goal_secs,
                daily_left_secs,
                week_secs: week.total_secs,
                weekly_goal_secs,
                locked: snap.currently_locked,
            },
            timer: TimerPanel {
                mode: mode_str,
                running: t.running,
                shown_secs: t.shown(),
                finished: t.finished,
                task_title,
            },
            prayer: None,
        };

        // Compare payload excluding `updated_at` so unchanged idle state only
        // writes once every 15s (keeping the extension's freshness heartbeat alive).
        let json = state.to_json();
        let body_key = json
            .split_once("\"prefs\":")
            .map(|(_, rest)| rest)
            .unwrap_or(&json);
        let heartbeat_due = self
            .panel_last_push
            .is_none_or(|at| now_inst.duration_since(at) >= Duration::from_secs(15));
        if !force && !heartbeat_due && self.panel_last_json == body_key {
            return;
        }
        self.panel_last_json = body_key.to_string();
        self.panel_last_push = Some(now_inst);
        let _ = panel_ext::write_state(&state);
    }

    /// Ensure the standalone GTK 3 floating bar matches `self.c.panel.enabled`.
    pub(in crate::app) fn sync_floating_bar(&mut self) {
        if cfg!(test) {
            return;
        }
        // Reap if the child exited on its own.
        if let Some(child) = self.panel_bar_child.as_mut() {
            if let Ok(Some(_)) = child.try_wait() {
                self.panel_bar_child = None;
            }
        }
        if self.c.panel.enabled {
            if self.panel_bar_child.is_none() {
                match panel_ext::spawn_floating_bar() {
                    Ok(child) => {
                        self.panel_bar_child = Some(child);
                        self.panel_ext_error = None;
                    }
                    Err(e) => {
                        self.c.panel.enabled = false;
                        self.panel_ext_error = Some(e);
                    }
                }
            }
        } else {
            panel_ext::stop_floating_bar(&mut self.panel_bar_child);
        }
    }

    pub(in crate::app) fn refresh_panel_ext_status(&self) -> Task<Msg> {
        if cfg!(test) {
            return Task::none();
        }
        let home = self.p.home_dir.clone();
        Task::perform(
            off_runtime("panel extension status", move || panel_ext::status(&home)),
            |res| Msg::PanelExtStatus(res.unwrap_or(panel_ext::ExtensionStatus::Unavailable)),
        )
    }

    pub(super) fn handle_panel(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::PanelBarToggle(on) => {
                self.flipped = Some(("panel_bar".into(), Instant::now()));
                self.c.panel.enabled = on;
                self.panel_ext_error = None;
                self.save();
                self.sync_panel_json(true);
                self.sync_floating_bar();
            }
            Msg::PanelExtRefresh => return self.refresh_panel_ext_status(),
            Msg::PanelExtStatus(st) => {
                self.panel_ext_status = st;
            }
            Msg::PanelExtInstall => {
                if self.panel_ext_busy {
                    return Task::none();
                }
                self.panel_ext_busy = true;
                self.panel_ext_error = None;
                let home = self.p.home_dir.clone();
                return Task::perform(
                    off_runtime_result("install panel extension", move || {
                        panel_ext::install(&home)
                    }),
                    Msg::PanelExtDone,
                );
            }
            Msg::PanelExtToggle(on) => {
                if self.panel_ext_busy {
                    return Task::none();
                }
                self.panel_ext_busy = true;
                self.panel_ext_error = None;
                let home = self.p.home_dir.clone();
                return Task::perform(
                    off_runtime_result("toggle panel extension", move || {
                        panel_ext::set_enabled(on)?;
                        Ok(panel_ext::status(&home))
                    }),
                    Msg::PanelExtDone,
                );
            }
            Msg::PanelExtDone(res) => {
                self.panel_ext_busy = false;
                match res {
                    Ok(st) => {
                        self.panel_ext_status = st;
                        self.panel_ext_error = None;
                        self.sync_panel_json(true);
                    }
                    Err(e) => {
                        self.panel_ext_error = Some(e);
                    }
                }
            }
            Msg::PanelPos(pos) => {
                if self.c.panel.position != pos {
                    self.c.panel.position = pos;
                    self.save();
                    self.sync_panel_json(true);
                }
            }
            Msg::PanelShowLogTime(on) => {
                self.flipped = Some(("panel_logtime".into(), Instant::now()));
                self.c.panel.show_logtime = on;
                self.save();
                self.sync_panel_json(true);
            }
            Msg::PanelLogTimeMode(mode) => {
                if self.c.panel.logtime_mode != mode {
                    self.c.panel.logtime_mode = mode;
                    self.save();
                    self.sync_panel_json(true);
                }
            }
            Msg::PanelShowTimer(on) => {
                self.flipped = Some(("panel_timer".into(), Instant::now()));
                self.c.panel.show_timer = on;
                self.save();
                self.sync_panel_json(true);
            }
            Msg::PanelTimerMode(mode) => {
                if self.c.panel.timer_mode != mode {
                    self.c.panel.timer_mode = mode;
                    self.save();
                    self.sync_panel_json(true);
                }
            }
            Msg::PanelMoveWidget(widget, up) => {
                if self.c.panel.move_widget(widget, up) {
                    self.save();
                    self.sync_panel_json(true);
                }
            }
            Msg::PanelDailyGoalDelta(delta_mins) => {
                let next = (self.c.panel.daily_goal_mins as i32 + delta_mins)
                    .clamp(MIN_DAILY_GOAL_MINS as i32, MAX_DAILY_GOAL_MINS as i32)
                    as u32;
                if self.c.panel.daily_goal_mins != next {
                    self.c.panel.daily_goal_mins = next;
                    self.save();
                    self.sync_panel_json(true);
                }
            }
            Msg::PanelWeeklyGoalDelta(delta_mins) => {
                let next = (self.c.panel.weekly_goal_mins as i32 + delta_mins)
                    .clamp(MIN_WEEKLY_GOAL_MINS as i32, MAX_WEEKLY_GOAL_MINS as i32)
                    as u32;
                if self.c.panel.weekly_goal_mins != next {
                    self.c.panel.weekly_goal_mins = next;
                    self.save();
                    self.sync_panel_json(true);
                }
            }
            Msg::PanelRemote(req) => match req {
                Request::OpenTab(name) => {
                    let tab = match name.as_str() {
                        "logtime" => Tab::LogTime,
                        "focus" => Tab::Focus,
                        "settings" => {
                            self.settings_section = 4; // Top bar section
                            Tab::Settings
                        }
                        _ => Tab::Home,
                    };
                    self.focused = true;
                    let t = self.update(Msg::Tab(tab));
                    return Task::batch([show_window(), t]);
                }
                Request::TimerToggle => {
                    let t = self.update(Msg::Flow(FocusMsg::Toggle));
                    self.sync_panel_json(true);
                    return t;
                }
                Request::TimerReset => {
                    let t = self.update(Msg::Flow(FocusMsg::Reset));
                    self.sync_panel_json(true);
                    return t;
                }
                Request::TimerMode(m) => {
                    let mode = match m.as_str() {
                        "flow" => Mode::Flow,
                        "pomodoro" => Mode::Pomodoro,
                        _ => Mode::Sprint,
                    };
                    let t = self.update(Msg::Flow(FocusMsg::Mode(mode)));
                    self.sync_panel_json(true);
                    return t;
                }
                Request::PanelSet(k, v) => {
                    if self.c.panel.apply_kv(&k, &v) {
                        self.save();
                        self.sync_panel_json(true);
                        if k == "enabled" {
                            self.sync_floating_bar();
                        }
                    }
                }
                Request::Show | Request::Browser(..) => {}
            },
            _ => unreachable!(),
        }
        Task::none()
    }
}
