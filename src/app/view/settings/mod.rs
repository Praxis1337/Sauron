//! The Settings page: the section list (or tabs, when narrow) and the
//! chosen section, built as groups of rows under captions.
//!
//! Each section has its own `*_settings` builder, which writes out its groups
//! in the order they show. Only the open one is built. Most have a file of
//! their own; Focus and Notes, and Keyboard, are short and stay here.

mod encryption;
mod general;
mod island;
mod log_time;
mod protection;
mod share;

use super::super::{glass, types::section, App, Msg, Switch};
use super::{widgets::*, El, SETTINGS_NAV};
use crate::{
    icons::{icon, Icon},
    theme::{alpha, button_paint, fill, pad, ui_font, Btn, Colors},
};
use iced::{
    alignment,
    font::Weight,
    widget::{button, column, container, row, text, Column, Row, Space},
    Alignment, Color, Length,
};

/// The Settings sections in order (`settings_section` is an index into
/// this): icon, title, and the short name on a tab.
const SECTIONS: [(Icon, &str, &str); 8] = [
    (Icon::Settings, "General", "General"),
    (Icon::Shield, "Protection", "Protection"),
    (Icon::Lock, "Encryption", "Encryption"),
    (Icon::Download, "Share", "Share"),
    (Icon::Clock, "Log time", "Log time"),
    (Icon::Desktop, "Island", "Island"),
    (Icon::Target, "Focus and Notes", "Focus"),
    (Icon::Keyboard, "Keyboard", "Keys"),
];

/// The Settings sections with something this version added: their new rows
/// carry a "New" mark until the section has been seen once.
const NEW_IN: [usize; 3] = {
    use crate::app::types::section::{ENCRYPTION, ISLAND, LOG_TIME};
    [ENCRYPTION, LOG_TIME, ISLAND]
};
/// The dot on a section (and on Settings in the sidebar) with new marks.
pub(super) const NEW_DOT: f32 = 7.;

/// A section's groups: each one's caption, and the rows under it.
type Groups<'a> = Vec<(&'static str, Vec<El<'a>>)>;

impl App {
    /// Whether Settings section `section` still has "New" marks to show:
    /// not seen yet, or seen during this visit. Island's are on rows shown
    /// only while the island is on.
    pub(in crate::app) fn new_marks_in(&self, section: usize) -> bool {
        use crate::app::types::section::ISLAND;
        let now = sauron::config::new_marks_bit(section)
            .is_some_and(|bit| self.marks_seen_now & bit != 0);
        NEW_IN.contains(&section)
            && (section != ISLAND || self.c.desktop_clock.enabled)
            && (now || self.c.new_marks_unseen(section))
    }

    /// Whether any section still has: the dot on Settings in the sidebar.
    pub(in crate::app) fn new_marks_anywhere(&self) -> bool {
        NEW_IN.into_iter().any(|s| self.new_marks_in(s))
    }

    /// How long the section on screen has been open (seconds), while its
    /// marks still glint: for a little while after it opens, and never
    /// with Reduce motion. The glint keeps time from there, so it starts
    /// as the section opens and ends at rest.
    fn new_marks_glint(&self) -> Option<f32> {
        let open_for = self.tab_changed.max(self.section_changed).elapsed();
        (!self.calm() && self.new_marks_in(self.settings_section) && open_for < GLINT_FOR)
            .then_some(open_for.as_secs_f32())
    }

    /// Whether the marks on screen are still glinting.
    pub(in crate::app) fn new_marks_glinting(&self) -> bool {
        self.new_marks_glint().is_some()
    }

    /// The "New" mark for a row of `section`, while that section's marks
    /// haven't been seen.
    fn new_mark(&self, k: Colors, section: usize) -> Option<El<'_>> {
        self.new_marks_in(section)
            .then(|| new_chip(k, self.new_marks_glint()))
    }

    /// A setting row with an on/off switch for `key`, which slides when
    /// flipped.
    fn toggle_row(&self, k: Colors, title: &str, sub: String, on: bool, key: Switch) -> El<'_> {
        setting(
            k,
            title,
            Some(sub),
            switch(k, on, 18, self.flip_setting(key), move |v| {
                Msg::Toggle(key, v)
            }),
        )
    }

    /// The chosen Settings section: its title, then its groups of rows.
    pub(super) fn settings(&self, k: Colors) -> El<'_> {
        let (open, groups) = match self.settings_section {
            section::GENERAL => (section::GENERAL, self.general_settings(k)),
            section::ENCRYPTION => (section::ENCRYPTION, self.encryption_settings(k)),
            section::SHARE => (section::SHARE, self.share_settings(k)),
            section::LOG_TIME => (section::LOG_TIME, self.log_time_settings(k)),
            section::ISLAND => (section::ISLAND, self.island_settings(k)),
            section::FOCUS_NOTES => (section::FOCUS_NOTES, self.focus_settings(k)),
            section::KEYBOARD => (section::KEYBOARD, self.keyboard_settings(k)),
            // PROTECTION, and any number that isn't a section.
            _ => (section::PROTECTION, self.protection_settings(k)),
        };
        let title = section_title(k, SECTIONS[open].1);
        let mut page = Column::new();
        if open == section::ENCRYPTION {
            let how = button(strong("How it works", 13, k.accent))
                .padding([4, 2])
                .on_press(Msg::ShowHowKept)
                .style(button_paint(k, Btn::Plain));
            page = page.push(row![title, fill_w(), how].align_y(Alignment::Center));
            // The program that encrypts shows only when it needs something.
            if let Some(notice) = self.program_notice(k, true) {
                page = page.push(container(notice).padding(pad(14., 0., 0., 0.)));
            }
        } else {
            page = page.push(title);
        }
        for (cap, rows) in groups {
            page = page
                .push(container(caption(k, cap)).padding(pad(16., 0., 6., 0.)))
                .push(group(k, rows));
        }
        page.into()
    }

    /// Settings › Focus and Notes: the timer's lengths and where notes live.
    fn focus_settings(&self, k: Colors) -> Groups<'_> {
        use crate::app::update::focus::FocusMsg;
        let sprint = self.c.focus_sprint_min;
        let presets = crate::app::focus::SPRINT_PRESETS;
        let lengths = segmented(
            k,
            vec![
                (
                    "25",
                    Msg::Flow(FocusMsg::Sprint(presets[0])),
                    sprint == presets[0],
                ),
                (
                    "45",
                    Msg::Flow(FocusMsg::Sprint(presets[1])),
                    sprint == presets[1],
                ),
                (
                    "60",
                    Msg::Flow(FocusMsg::Sprint(presets[2])),
                    sprint == presets[2],
                ),
                (
                    "90",
                    Msg::Flow(FocusMsg::Sprint(presets[3])),
                    sprint == presets[3],
                ),
            ],
            None,
            Some(200.),
        );
        let fo = &self.focus;
        let folder = fo.dir.display().to_string();
        let trash = match fo.trash.len() {
            0 => "Empty".to_string(),
            1 => "1 note".to_string(),
            n => format!("{n} notes"),
        };
        vec![
            (
                "Timer",
                vec![
                    setting(
                        k,
                        "Sprint length",
                        Some(format!(
                            "Minutes in one sprint{}.",
                            if presets.contains(&sprint) {
                                String::new()
                            } else {
                                format!(" (now {sprint}, set on the Focus page)")
                            }
                        )),
                        lengths,
                    ),
                    setting(
                        k,
                        "Pomodoro",
                        Some("Work and break, changed on the Focus page's Timer tab.".into()),
                        label(
                            format!(
                                "{} / {} min",
                                self.c.focus_pomo_work_min, self.c.focus_pomo_break_min
                            ),
                            12,
                            k.secondary,
                        )
                        .into(),
                    ),
                ],
            ),
            (
                "Notes",
                vec![
                    setting(
                        k,
                        "Notes folder",
                        Some(folder),
                        label("Markdown, opens in Obsidian", 12, k.secondary).into(),
                    ),
                    setting(
                        k,
                        "Trash",
                        Some(
                            "Deleted notes wait in the folder's .trash until you empty it.".into(),
                        ),
                        label(trash, 12, k.secondary).into(),
                    ),
                ],
            ),
        ]
    }

    /// Settings › Keyboard: every shortcut, in one list.
    fn keyboard_settings(&self, k: Colors) -> Groups<'_> {
        let key = |keys: &'static str| -> El<'_> { super::widgets::keycap(k, keys) };
        let row_of = |what: &str, keys: &'static str| setting(k, what, None, key(keys));
        vec![
            (
                "Everywhere",
                vec![
                    row_of("Search pages, commands and notes", "Ctrl P"),
                    row_of("Go to page 1 to 9", "Ctrl 1–9"),
                    row_of("Back and forward", "Alt ← →"),
                    row_of("These shortcuts", "Ctrl /"),
                    row_of("Close a sheet or menu", "Esc"),
                ],
            ),
            (
                "Notes",
                vec![
                    row_of("New note", "Ctrl N"),
                    row_of("New folder", "Ctrl Shift N"),
                    row_of("Edit and Read", "Ctrl E"),
                    row_of("Rename the open note", "F2"),
                ],
            ),
        ]
    }

    /// Settings: the section list on the left, the chosen section on the right.
    pub(super) fn settings_split(&self, k: Colors) -> El<'_> {
        let mut nav = Column::new().spacing(2);
        for (i, (glyph, name, _)) in SECTIONS.into_iter().enumerate() {
            let on = self.settings_section == i;
            let fg = if on && k.dark { Color::WHITE } else { k.text };
            let glyph_fg = match (on, k.dark) {
                (true, true) => Color::WHITE,
                (true, false) => k.accent,
                _ => k.secondary,
            };
            nav = nav.push(
                button(
                    row![
                        icon(glyph, 16).color(glyph_fg),
                        text(name)
                            .size(13)
                            .color(fg)
                            .font(ui_font(if on { Weight::Semibold } else { Weight::Medium }))
                            .width(Length::Fill),
                    ]
                    .push(self.new_marks_in(i).then(|| dot(k.accent, NEW_DOT)))
                    .spacing(11)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([10, 12])
                .on_press(Msg::SettingsSection(i))
                .style(button_paint(k, Btn::Nav(on))),
            );
        }
        // The chosen section fades in, like a page does.
        let come = since(self.section_changed, crate::app::view::FADES);
        // The island's preview sits on top of its rows, in view while they
        // scroll.
        let preview = (self.settings_section == crate::app::types::section::ISLAND)
            .then(|| self.island_preview(k));
        let panel = self.sheet_panel(k, come, preview, self.settings(k));
        if self.settings_tabs() {
            // Narrow: the sections become tabs across the top.
            let mut tabs = Row::new().spacing(2);
            for (i, (_, _, name)) in SECTIONS.into_iter().enumerate() {
                let on = self.settings_section == i;
                let name = text(name)
                    .size(12)
                    .color(if on { k.text } else { k.secondary })
                    .font(ui_font(if on { Weight::Semibold } else { Weight::Medium }))
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center);
                // Its new marks' dot sits in the tab's corner, as a long
                // name fills the tab.
                let tab = iced::widget::Stack::new()
                    .push(container(name).padding([7, 4]))
                    .push(self.new_marks_in(i).then(|| {
                        container(dot(k.accent, NEW_DOT - 2.))
                            .width(Length::Fill)
                            .align_x(alignment::Horizontal::Right)
                            .padding([4, 4])
                    }));
                tabs = tabs.push(
                    button(tab)
                        .width(Length::Fill)
                        .padding(0)
                        .on_press(Msg::SettingsSection(i))
                        .style(button_paint(k, Btn::Nav(on))),
                );
            }
            return column![
                glass::title(k, "Settings"),
                container(
                    container(tabs)
                        .padding(3)
                        .style(fill(alpha(k.track, 0.7), 10.))
                )
                .padding(pad(14., 0., 12., 0.)),
                panel,
            ]
            .height(Length::Fill)
            .into();
        }
        let left = column![
            page_intro(
                k,
                "Settings",
                "How Sauron watches your post and protects your files.",
            ),
            container(nav).padding(pad(14., 0., 0., 0.)),
            Space::new().height(Length::Fill),
            container(label(
                format!("Sauron {}", sauron::updates::installed()),
                11,
                k.secondary
            ))
            .padding(pad(0., 0., 8., 12.)),
        ]
        .width(SETTINGS_NAV)
        .height(Length::Fill);
        row![left, panel].spacing(18).height(Length::Fill).into()
    }
}
