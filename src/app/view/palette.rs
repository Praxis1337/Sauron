//! The unified command palette (Ctrl+P): a panel that drops in at the top of
//! the window over a faint scrim, finding commands, pages, notes, and
//! headings.

use super::{
    chrome::{name_text, tab_icon},
    widgets::{ease_out, fill_w, label, mini_glyph, since, MiniKind},
    El,
};
use crate::{
    app::{
        update::palette::{
            Command, Palette, PaletteHit, PaletteRowSnap, CLOSE_SECS, MOVE_SECS, PALETTE_FIELD,
            ROW_SECS, STAGGER_SECS,
        },
        App, Msg,
    },
    icons::{icon, Icon},
    theme::{alpha, entry_paint, pad, Colors},
};
use iced::{
    alignment,
    font::Weight,
    widget::{button, column, container, mouse_area, row, text, text_input, Column, Space, Stack},
    Alignment, Color, Length,
};
use sauron::sidebar;

/// The panel's width.
const WIDTH: f32 = 500.;

/// How a palette row looks right now.
#[derive(Clone, Copy)]
struct RowLook {
    /// The row Enter runs.
    on: bool,
    /// How lit its highlight is, 0 to 1 (it fades between rows).
    lit: f32,
    /// How far right it still sits while arriving.
    nudge: f32,
    /// False for the copy fading out after closing: no clicks.
    live: bool,
}

impl App {
    /// Whether the palette (or the copy fading out after it closed) shows.
    pub(in crate::app) fn palette_showing(&self) -> bool {
        self.palette.is_some()
            || self
                .palette_closing
                .as_ref()
                .is_some_and(|(_, at)| since(*at, CLOSE_SECS) < 1.)
    }

    pub(super) fn palette_view(&self, k: Colors) -> El<'_> {
        if let Some(p) = &self.palette {
            return self.palette_panel(k, p, true, 1.);
        }
        match &self.palette_closing {
            Some((p, at)) if since(*at, CLOSE_SECS) < 1. => {
                let left = 1. - ease_out(since(*at, CLOSE_SECS));
                self.palette_panel(k.faded(left), p, false, left)
            }
            _ => Space::new().into(),
        }
    }

    /// The palette. `live` false: the copy fading out after it closed,
    /// which takes no clicks or keys; `left` is how much of it is left.
    fn palette_panel(&self, k: Colors, p: &Palette, live: bool, left: f32) -> El<'_> {
        // Drops in on open; rises a little as it fades out.
        // Over the blurred page: it shows once the page's picture is taken.
        let behind = self.backdrop_fade(p.at);
        let e = if live { behind } else { 1. };
        let lift = if live {
            8. * (1. - e)
        } else {
            6. * (1. - left)
        };
        let field = text_input("Search commands, pages, or notes…", &p.query)
            .id(PALETTE_FIELD)
            .on_input_maybe(live.then_some(Msg::PaletteQuery))
            .on_submit_maybe(live.then_some(Msg::PaletteSubmit))
            .size(14)
            .padding(pad(9., 64., 9., 34.))
            .style(entry_paint(k));
        let over = row![
            mini_glyph(MiniKind::Search, 15., k.tertiary),
            fill_w(),
            super::widgets::keycap(k, "Ctrl P"),
        ]
        .align_y(Alignment::Center)
        .padding(pad(0., 10., 0., 11.));
        let field = Stack::new().push(field).push(
            container(over)
                .height(Length::Fill)
                .align_y(alignment::Vertical::Center),
        );

        let rows: Vec<PaletteRowSnap> = if live {
            self.palette_hits_for(p)
                .into_iter()
                .map(|hit| self.palette_row_snap(&hit))
                .collect()
        } else {
            p.closing_rows.clone()
        };
        let mut list = Column::new().spacing(1);
        // The highlight fades from the row it left to the new one.
        let moved = ease_out(since(p.moved_at, MOVE_SECS));
        for (i, row_snap) in rows.iter().enumerate() {
            let lit = if i == p.cursor {
                moved
            } else if i == p.moved_from && moved < 1. {
                1. - moved
            } else {
                0.
            };
            // Rows arrive one after another when it opens (typing doesn't
            // replay this: it follows the opening time only).
            let arrive = if live && !self.calm() {
                let delay = STAGGER_SECS * i.min(8) as f32;
                let t = (p.at.elapsed().as_secs_f32() - delay).max(0.) / ROW_SECS;
                ease_out(t.min(1.))
            } else {
                1.
            };
            list = list.push(self.palette_row(
                k.faded(arrive),
                &p.query,
                row_snap,
                i,
                RowLook {
                    on: i == p.cursor,
                    lit,
                    nudge: 4. * (1. - arrive),
                    live,
                },
            ));
        }
        if rows.is_empty() {
            list = list
                .push(container(label("Nothing matches that.", 12, k.secondary)).padding([10, 10]));
        }
        let foot =
            label("↑↓ move · Enter run · Esc close", 11, k.tertiary).wrapping(text::Wrapping::None);
        // The island's glass, as popups have; `k` is already faded while it
        // closes.
        let panel = container(
            column![field, list, container(foot).padding(pad(4., 6., 0., 6.))]
                .spacing(8)
                .width(WIDTH),
        )
        .padding(8)
        .style(crate::app::glass::float_style(
            k,
            16.,
            None,
            self.backdrop.image.is_some(),
        ));
        let tint = if self.backdrop.image.is_some() {
            0.3
        } else {
            0.12
        };
        let scrim = container(Space::new().width(Length::Fill).height(Length::Fill)).style(
            crate::theme::fill(alpha(Color::BLACK, tint * behind * left), 0.),
        );
        let scrim: El = match self.backdrop_image(behind * left) {
            Some(image) => Stack::new().push(image).push(scrim).into(),
            None => scrim.into(),
        };
        let top = pad(56. - lift, 0., 0., 0.);
        if !live {
            // Fading out: clicks go through to the page under it.
            return Stack::new()
                .push(scrim)
                .push(
                    container(panel)
                        .width(Length::Fill)
                        .align_x(alignment::Horizontal::Center)
                        .padding(top),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .into();
        }
        // Waiting on the page's picture, the panel gets no height, so the
        // picture doesn't catch it. It is still built, in the same place:
        // Ctrl+P focuses its field at once, and that focus has to find the
        // field now and keep it when the panel shows. (A fixed 0 height
        // would make the stack leave it out.)
        let max_height = if e <= 0. { 0. } else { f32::INFINITY };
        Stack::new()
            // A click anywhere else closes it.
            .push(mouse_area(scrim).on_press(Msg::PaletteClose))
            .push(
                container(iced::widget::opaque(panel))
                    .width(Length::Fill)
                    .max_height(max_height)
                    .align_x(alignment::Horizontal::Center)
                    .padding(top),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn palette_command_icon(&self, c: Command) -> Icon {
        match c {
            Command::NewNote | Command::NewTask => Icon::Plus,
            Command::NewFolder | Command::ShowFolder | Command::FoldAll | Command::UnfoldAll => {
                Icon::Folder
            }
            Command::Rename | Command::Edit => Icon::FileText,
            Command::Notes => Icon::Notebook,
            Command::Read => Icon::Eye,
            Command::Graph => Icon::Graph,
            Command::Tasks => Icon::Check,
            Command::FocusTimer if self.focus.timer.running => Icon::Pause,
            Command::FocusTimer => Icon::Play,
            Command::FocusReset | Command::CheckUpdates => Icon::Refresh,
            Command::LockVault => Icon::Lock,
            Command::UnlockVault => Icon::LockOpen,
            Command::Monitoring if self.c.monitoring => Icon::Pause,
            Command::Monitoring => Icon::Radar,
            Command::ClearPassGrace => Icon::Key,
            Command::EyeDim | Command::EyeBreak => Icon::Eye,
            Command::CustomizeHome => Icon::Desktop,
            Command::SidebarCompact => Icon::List,
            Command::ThemeLight | Command::ThemeDark | Command::ThemeSystem => Icon::Settings,
            Command::SettingsSection(_) => Icon::Settings,
            Command::OpenAuditLog | Command::BugReport => Icon::FileText,
            Command::Background => Icon::Minus,
        }
    }

    /// Computes display fields for one palette hit so live rendering and the
    /// closing fade snapshot share the exact same appearance.
    pub(in crate::app) fn palette_row_snap(&self, hit: &PaletteHit) -> PaletteRowSnap {
        let notes = &self.focus.notes;
        let (glyph, title, aside): (Icon, String, String) = match hit {
            PaletteHit::Page(tab) => (
                tab_icon(*tab),
                sidebar::page(*tab).name.into(),
                "Page".into(),
            ),
            PaletteHit::Jump(j) => match notes.get(j.note) {
                Some(n) => match &j.heading {
                    Some(h) => (Icon::List, format!("{} › {h}", n.name), "heading".into()),
                    None => (
                        Icon::FileText,
                        n.name.clone(),
                        if n.folder.is_empty() {
                            "Note".into()
                        } else {
                            n.folder.clone()
                        },
                    ),
                },
                None => (Icon::FileText, String::new(), "Note".into()),
            },
            PaletteHit::Create(name) => (Icon::Plus, format!("Create “{name}”"), "New note".into()),
            PaletteHit::Command(c) => (
                self.palette_command_icon(*c),
                self.palette_command_name(*c).into(),
                c.area().into(),
            ),
        };
        PaletteRowSnap {
            hit: hit.clone(),
            glyph,
            title,
            aside,
            accent: matches!(hit, PaletteHit::Create(_)),
        }
    }

    fn palette_row(
        &self,
        k: Colors,
        query: &str,
        row_snap: &PaletteRowSnap,
        i: usize,
        look: RowLook,
    ) -> El<'_> {
        let RowLook {
            on,
            lit,
            nudge,
            live,
        } = look;
        let fg = crate::theme::mix(
            k.secondary,
            k.text,
            if on { lit.max(0.5) } else { lit * 0.5 },
        );
        let glyph = row_snap.glyph;
        let title = &row_snap.title;
        let aside = &row_snap.aside;
        let accent = row_snap.accent;
        let color = if accent { k.accent } else { fg };
        let label_el = if accent {
            text(title.clone())
                .size(13)
                .color(color)
                .wrapping(text::Wrapping::None)
                .into()
        } else {
            name_text(
                title,
                sidebar::matched(query, title),
                color,
                k.text,
                Weight::Normal,
            )
        };
        let mut inner = row![
            icon(glyph, 14).color(color),
            container(label_el).width(Length::Fill).clip(true),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        if !aside.is_empty() {
            inner = inner.push(label(aside.clone(), 11, k.tertiary).wrapping(text::Wrapping::None));
        }
        let shade = if k.dark { Color::WHITE } else { Color::BLACK };
        button(container(inner).clip(true))
            .width(Length::Fill)
            .padding(pad(8., 10., 8., 10. + nudge))
            .on_press_maybe(live.then_some(Msg::PalettePick(i)))
            .style(move |_, status| {
                let hover = live && matches!(status, button::Status::Hovered);
                let a = (0.07 * lit).max(if hover { 0.04 } else { 0. });
                button::Style {
                    background: (a > 0.).then(|| alpha(shade, a).into()),
                    border: iced::Border {
                        radius: 8.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }
            })
            .into()
    }
}
