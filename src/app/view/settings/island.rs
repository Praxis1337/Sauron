//! Settings › Island: the pill over the top bar and what it shows. Its
//! preview, above the rows, is in `island_preview.rs`.

use super::Groups;
use crate::{
    app::{
        view::{widgets::*, El},
        App, Msg,
    },
    theme::{Btn, Colors},
};

impl App {
    /// Settings › Island: the pill over the top bar, its timer, and the
    /// notifications it shows.
    pub(super) fn island_settings<'a>(&'a self, k: Colors) -> Groups<'a> {
        use crate::app::desktop_clock::Change;
        use crate::app::types::IslandRow;
        use sauron::config::TimerShows;
        let p = self.c.desktop_clock;
        let on = |v: bool, change: fn(bool) -> Change| {
            let t = self.flip_clock(change(v));
            switch(k, v, 18, t, move |v| Msg::Clock(change(v)))
        };
        // Each row tells the preview above when the pointer comes over it.
        let shows = |row: IslandRow, el: El<'a>| -> El<'a> {
            iced::widget::mouse_area(el)
                .on_enter(Msg::IslandPreview(row))
                .into()
        };
        let mut bar = vec![shows(
            IslandRow::Show,
            setting(
                k,
                "Show the island",
                Some(self.clock_status()),
                on(p.enabled, Change::Enable),
            ),
        )];
        if !p.enabled {
            return vec![("In the top bar", bar)];
        }
        bar.push(shows(
            IslandRow::Dock,
            setting(
                k,
                "Sit in the top bar",
                Some("Floats under it when the bar has no room.".into()),
                switch(k, p.docked, 18, self.flip_clock(Change::Dock), |_| {
                    Msg::Clock(Change::Dock)
                }),
            ),
        ));
        bar.push(shows(
            IslandRow::Dock,
            setting(
                k,
                "Placement",
                Some("Drag the island to move it.".into()),
                btn(k, Btn::Push, None, "Reset", Some(Msg::Clock(Change::Reset))).into(),
            ),
        ));
        let choices = TimerShows::ALL
            .into_iter()
            .map(|v| (v.label(), Msg::Clock(Change::Shows(v)), p.shows == v))
            .collect();
        let timer = vec![
            shows(
                IslandRow::Timer,
                setting_wide(
                    k,
                    "Timer shows",
                    Some(
                        match p.shows {
                            TimerShows::Today => "Today's time so far.",
                            TimerShows::ToGo => "What's left of today's target.",
                            TimerShows::Week => "The week's total so far.",
                        }
                        .into(),
                    ),
                    segmented(k, choices, self.slid("clock.shows"), None),
                    self.stack(segmented_width(&["Today", "To go", "Week"])),
                ),
            ),
            shows(
                IslandRow::Swap,
                setting(
                    k,
                    "Swap the total and today's hours",
                    Some(
                        if p.timer_first {
                            "The timer is on the island. Point at it for the total."
                        } else {
                            "The total is on the island. Point at it for the timer."
                        }
                        .into(),
                    ),
                    on(p.timer_first, Change::TimerFirst),
                ),
            ),
            shows(
                IslandRow::Seconds,
                setting(
                    k,
                    "Show seconds",
                    None,
                    switch(k, p.seconds, 18, self.flip_clock(Change::Seconds), |_| {
                        Msg::Clock(Change::Seconds)
                    }),
                ),
            ),
        ];
        let mark = || self.new_mark(k, crate::app::types::section::ISLAND);
        let mut notes = vec![shows(
            IslandRow::Notifications,
            setting_marked(
                k,
                "Show notifications in the island",
                mark(),
                Some(
                    "Banners come from the island instead of GNOME, and wait in its list. Apps muted in GNOME stay muted."
                        .into(),
                ),
                on(p.notifications, Change::Notifications),
            ),
        )];
        if p.notifications {
            notes.push(shows(
                IslandRow::Dnd,
                setting_marked(
                    k,
                    "Do not disturb",
                    mark(),
                    Some(
                        "Banners wait in the list. The same switch as the moon in the island's list."
                            .into(),
                    ),
                    on(p.dnd, Change::Dnd),
                ),
            ));
        }
        let music = vec![
            shows(
                IslandRow::Calls,
                setting_marked(
                    k,
                    "Pause during calls",
                    mark(),
                    Some("While an app uses your microphone. Your music resumes after.".into()),
                    on(p.pause_in_calls, Change::PauseInCalls),
                ),
            ),
            shows(
                IslandRow::OneAtATime,
                setting_marked(
                    k,
                    "One at a time",
                    mark(),
                    Some("Starting something new pauses what was playing, until it ends.".into()),
                    on(p.one_at_a_time, Change::OneAtATime),
                ),
            ),
        ];
        use crate::app::desktop_clock::Tool;
        let tool = |name: &'static str, about: &'static str, t: Tool, v: bool| {
            let row = IslandRow::of(Change::Tool(t, v)).unwrap_or(IslandRow::Show);
            shows(
                row,
                setting_marked(
                    k,
                    name,
                    mark(),
                    Some(about.into()),
                    switch(k, v, 18, self.flip_clock(Change::Tool(t, v)), move |v| {
                        Msg::Clock(Change::Tool(t, v))
                    }),
                ),
            )
        };
        let tools = p.tools;
        let also = vec![
            tool(
                "Focus timer",
                "Its countdown on the island while it runs.",
                Tool::Focus,
                tools.focus,
            ),
            tool(
                "Eye breaks",
                "The 30-second warning, with Start now and Snooze.",
                Tool::Breaks,
                tools.breaks,
            ),
            tool(
                "Camera and screen in use",
                "A small sign while an app uses them.",
                Tool::Privacy,
                tools.privacy,
            ),
            tool(
                "Monitor alerts",
                "Sauron's alert window still opens when the island can't be seen.",
                Tool::Alerts,
                tools.alerts,
            ),
            tool(
                "Share requests",
                "Accept or decline files without opening Sauron.",
                Tool::Share,
                tools.share,
            ),
        ];
        vec![
            ("In the top bar", bar),
            ("Timer", timer),
            ("Notifications", notes),
            ("Music", music),
            ("Also in the island", also),
        ]
    }
}
