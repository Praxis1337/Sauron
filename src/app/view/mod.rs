//! The macOS-style interface: title bar, sidebar, Monitor, Vault, Settings and sheets.
//!
//! Animations are pure functions of time: each frame reads `App::clock` (or an
//! event's own timestamp) and derives sizes, colors and offsets from it.

pub(super) mod ask;
mod browser_setup;
mod chrome;
mod credits;
mod dormant;
mod eyes;
mod face_setup;
mod focus;
mod home;
mod island_preview;
mod logtime;
mod modals;
mod monitor;
mod palette;
mod phone_setup;
mod settings;
mod share;
mod slide;
mod updates;
mod vault;
mod welcome;
mod widgets;

pub(in crate::app) use vault::side::Holds;

use super::{glass, types::Switch, App, Msg};
use crate::{
    layers::Layers,
    theme::{pad, rail, slim, Colors},
};
use iced::{
    alignment,
    widget::{column, container, mouse_area, row, scrollable, Space},
    Element, Length, Theme,
};
use sauron::cli::Tab;
use widgets::{ease_in_out, ease_out, since, switch_value};

pub(super) type El<'a> = Element<'a, Msg>;

thread_local! {
    /// Reduce motion, for the free motion helpers (`since` and friends).
    /// Per thread, so parallel tests don't see each other's; iced runs
    /// update and view on one thread.
    static CALM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Set by `render` and `App::update` from `App::calm`.
pub(in crate::app) fn set_calm(v: bool) {
    CALM.with(|c| c.set(v));
}

/// Whether motion should jump to its end.
pub(in crate::app) fn calm() -> bool {
    CALM.with(|c| c.get())
}

/// The window's corner radius.
pub(super) const WINDOW_RADIUS: f32 = 12.;

/// Width of the inspector panel on the right (narrower in small windows).
pub(super) const INSPECTOR: f32 = 340.;
pub(super) const INSPECTOR_NARROW: f32 = 280.;
/// The sidebar, full and folded to icons.
pub(super) const SIDEBAR: f32 = 208.;
pub(super) const SIDEBAR_COMPACT: f32 = 72.;
/// The Settings section list.
pub(super) const SETTINGS_NAV: f32 = 200.;
/// Pages stop growing past this, so lines stay readable when maximised.
pub(super) const MAX_CONTENT: f32 = 1000.;
/// Focus & Flow's limit: its columns and inspector use more.
pub(super) const MAX_CONTENT_WIDE: f32 = 1320.;
pub(super) const BAR: f32 = 40.;

/// How long a page, or a Settings section, takes to fade in.
pub(super) const FADES: f32 = 0.3;

/// `page` fading in, `t` of the way, on a plain `ground`: a veil of the
/// ground's own colour clears over it. Always the same widgets, so nothing
/// typed or scrolled in the page is lost as it ends.
fn veiled<'a>(page: impl Into<El<'a>>, ground: iced::Color, t: f32) -> El<'a> {
    let left = 1. - ease_out(t);
    let veil = container(Space::new().width(Length::Fill).height(Length::Fill))
        .style(crate::theme::fill(crate::theme::alpha(ground, left), 0.));
    iced::widget::Stack::new().push(page).push(veil).into()
}

/// Which tile an alert belongs to, so that tile can flash.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Detector {
    Programs,
    Vnc,
    Tools,
    Sessions,
    Ssh,
    Custom,
    Screenshots,
    Devices,
}

impl Detector {
    /// Which Monitor button counts this detector's alerts.
    pub fn review_slot(self) -> usize {
        match self {
            Detector::Programs => 1,
            Detector::Screenshots | Detector::Devices => 2,
            _ => 0,
        }
    }

    pub fn for_protocol(protocol: &str) -> Self {
        match protocol {
            "VNC" | "Reverse VNC" | sauron::net_watch::POSSIBLE_VNC => Detector::Vnc,
            "SSH" => Detector::Ssh,
            "Custom TCP" => Detector::Custom,
            _ => Detector::Tools,
        }
    }
}

/// The scroller of a page that is one: the pages share it, so another one
/// opens where the last was left, unless it's sent to its top.
pub(super) fn page_scroll() -> iced::widget::Id {
    iced::widget::Id::new("page")
}

/// The scroller of a Settings section: another one opens at its top.
pub(super) fn settings_scroll() -> iced::widget::Id {
    iced::widget::Id::new("settings")
}

impl App {
    pub(super) fn k(&self) -> Colors {
        Colors::new(self.appearance())
    }

    // ------------------------------------------------------------ Layout

    /// Narrow window: the sidebar folds to icons.
    pub(super) fn compact(&self) -> bool {
        self.window_size.width < 860. || (crate::app::NEW_SIDEBAR && self.c.ui.sidebar_icons)
    }

    /// The window has room for the sidebar's names.
    pub(in crate::app) fn roomy(&self) -> bool {
        self.window_size.width >= 860.
    }

    pub(super) fn side_width(&self) -> f32 {
        if self.compact() {
            SIDEBAR_COMPACT
        } else {
            SIDEBAR
        }
    }

    /// The width pages get, inside the main area's margins.
    pub(super) fn content_width(&self) -> f32 {
        (self.window_size.width - self.side_width() - 1. - 72.).clamp(200., MAX_CONTENT)
    }

    /// Settings sections as tabs across the top instead of a column.
    pub(super) fn settings_tabs(&self) -> bool {
        self.window_size.width < 920.
    }

    /// The width of a settings row's content.
    pub(super) fn settings_row_width(&self) -> f32 {
        let nav = if self.settings_tabs() {
            0.
        } else {
            SETTINGS_NAV + 18.
        };
        self.content_width() - nav - 44. - 26.
    }

    /// Whether a control this wide should drop under its text.
    pub(super) fn stack(&self, control: f32) -> bool {
        self.settings_row_width() < control + 180.
    }

    /// How far the switch `id` has slid since it was last flipped (1 when
    /// it isn't moving).
    pub(super) fn flip(&self, id: &str) -> f32 {
        match &self.flipped {
            Some((key, at)) if key == id => ease_in_out(since(*at, 0.2)),
            _ => 1.,
        }
    }

    /// The same for the switch of a setting. A security level flips several
    /// at once: each one it changed slides.
    pub(super) fn flip_setting(&self, switch: Switch) -> f32 {
        // Its flip key is the `Switch`'s name (`Msg::Toggle`).
        let id = format!("{switch:?}");
        if self.flipped.as_ref().is_some_and(|(key, _)| *key == id) {
            return self.flip(&id);
        }
        match &self.preset_changed {
            Some((before, at)) if switch_value(before, switch) != switch_value(&self.c, switch) => {
                ease_in_out(since(*at, 0.2))
            }
            _ => 1.,
        }
    }

    /// The same for one of the island's own settings.
    pub(super) fn flip_clock(&self, change: crate::app::desktop_clock::Change) -> f32 {
        change.switch().map_or(1., |id| self.flip(id))
    }

    /// Where a segmented control's pill was before its last change, and how
    /// far the slide has played.
    pub(super) fn slid(&self, id: &str) -> Option<(usize, f32)> {
        match &self.segment_moved {
            Some((key, before, at)) if *key == id => Some((*before, since(*at, 0.22))),
            _ => None,
        }
    }

    pub(super) fn t(&self) -> f32 {
        self.clock.elapsed().as_secs_f32()
    }

    /// The window's background: a plain rounded box, so the see-through
    /// window gets rounded corners. (Not a shader: a shader here was drawn
    /// over dialogs that iced folded into its layer.)
    pub(super) fn backdrop(&self, k: Colors) -> El<'_> {
        let bg = k.window;
        container(Space::new().width(Length::Fill).height(Length::Fill))
            .style(move |_: &Theme| container::Style {
                background: Some(bg.into()),
                border: iced::Border {
                    radius: WINDOW_RADIUS.into(),
                    ..Default::default()
                },
                ..Default::default()
            })
            .into()
    }

    /// The window's content: the page, or nothing at all while the window
    /// is hidden (see [`dormant`]). The wheel glides in all of it.
    pub(super) fn render(&self) -> El<'_> {
        set_calm(self.calm());
        let page = dormant::Dormant::new((!self.hidden).then(|| self.page()));
        crate::wheel::glide(page, self.calm())
    }

    /// Everything in the window: sidebar, page, popups and the intro.
    fn page(&self) -> El<'_> {
        let k = self.k();
        let body: El = match self.tab {
            Tab::Home => self.home(k),
            Tab::Monitor => self.monitor(k),
            Tab::LogTime => self.log_time(k),
            Tab::Vault => self.split(k, self.vault(k), |w| self.vault_inspector(k, w)),
            Tab::Share => self.share(k),
            Tab::Eyes => self.eyes(k),
            Tab::Focus => self.focus_page(k),
            Tab::Notes => self.notes_page(k),
            Tab::Settings => self.settings_split(k),
        };
        // The empty strip along the top moves the window, like a title bar;
        // the window buttons sit at its right end, as on Linux desktops.
        let drag =
            mouse_area(Space::new().width(Length::Fill).height(36)).on_press(Msg::TitlePress);
        let title = row![
            drag,
            container(self.traffic_lights(k)).padding(pad(0., 14., 0., 8.)),
        ]
        .height(36)
        .align_y(alignment::Vertical::Center);
        let main = column![
            title,
            container(
                // Home's widgets use the whole window; other pages stop
                // growing so lines stay readable.
                container(veiled(body, k.window, since(self.tab_changed, FADES)))
                    .max_width(match self.tab {
                        Tab::Home => f32::INFINITY,
                        // Focus columns and Notes vault/graph need room.
                        Tab::Focus | Tab::Notes => MAX_CONTENT_WIDE,
                        _ => MAX_CONTENT,
                    })
                    .width(Length::Fill)
                    .height(Length::Fill)
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(alignment::Horizontal::Center)
            .padding(pad(0., 36., 0., 36.)),
            self.status_bar(k),
        ]
        .width(Length::Fill)
        .height(Length::Fill);
        let content = row![self.sidebar(k), main]
            .width(Length::Fill)
            .height(Length::Fill);
        let mut base = iced::widget::Stack::new()
            .push(self.backdrop(k))
            .push(content)
            .width(Length::Fill)
            .height(Length::Fill);
        if crate::app::NEW_SIDEBAR && self.compact() && self.side_search_open {
            base = base.push(self.side_popover(k));
        }
        if self.palette_showing() && self.modal.is_none() {
            base = base.push(self.palette_view(k));
        }
        base = base.push(self.said_bar(k));
        let base: El = base.into();
        let dialog = match &self.modal {
            Some(m) => Some(self.sheet(k, m)),
            // Unlocked with a face: its sheet is on its way out.
            None => match &self.face_done {
                Some(leaving) => Some(self.face_leaving(k, leaving)),
                // Answered: its question is on its way out.
                None => self.ask_leaving(k),
            },
        };
        // The same widgets with a popup or without: the page keeps where it
        // was scrolled, and the field with the cursor.
        let page = Element::new(Layers { base, dialog });
        match &self.welcome {
            // What's new arrives over the page it opens on.
            Some(w)
                if w.news
                    && w.leaving.is_none()
                    && w.start.elapsed().as_secs_f32() < super::welcome::ARRIVE =>
            {
                Element::new(Layers {
                    base: page,
                    dialog: Some(iced::widget::opaque(self.welcome_view(w))),
                })
            }
            // Arriving: only the welcome screen, so the see-through window
            // itself fades in from nothing instead of appearing at once.
            Some(w) if w.leaving.is_none() => iced::widget::opaque(self.welcome_view(w)),
            // Leaving: it blurs out over the app, which can't be clicked yet.
            Some(w) => Element::new(Layers {
                base: page,
                dialog: Some(iced::widget::opaque(match &w.snapshot {
                    Some(shot) => self.welcome_blur(w, shot),
                    None => self.welcome_view(w),
                })),
            }),
            None => page,
        }
    }

    /// The message at the bottom of the page: what was just done, or what
    /// went wrong. It covers nothing being read, and goes by itself.
    fn said_bar(&self, k: Colors) -> El<'_> {
        let level = self
            .said
            .as_ref()
            .map_or(0., |said| said.level(self.calm()));
        let bar: El = match &self.said {
            Some(said) if level > 0. => {
                let tone = if said.bad {
                    widgets::Tone::Danger
                } else {
                    widgets::Tone::Success
                };
                let k = k.faded(level);
                // What's under it can't be pressed through it.
                iced::widget::opaque(
                    container(widgets::message_bar(
                        k,
                        tone,
                        None,
                        &said.text,
                        None,
                        Some(Msg::SaidSeen),
                    ))
                    .max_width(560)
                    .style(move |_: &Theme| container::Style {
                        // Solid under its tint: the page never shows through.
                        background: Some(k.card.into()),
                        border: iced::Border {
                            radius: 14.into(),
                            ..Default::default()
                        },
                        shadow: iced::Shadow {
                            color: crate::theme::alpha(
                                iced::Color::BLACK,
                                if k.dark { 0.4 } else { 0.14 } * level,
                            ),
                            offset: iced::Vector::new(0., 8.),
                            blur_radius: 26.,
                        },
                        ..Default::default()
                    }),
                )
            }
            _ => Space::new().into(),
        };
        container(bar)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Bottom)
            .padding(pad(0., 36., 30., self.side_width() + 36.))
            .into()
    }

    /// The page on the left (scrolling) and the inspector card on the right.
    pub(super) fn split<'a>(
        &'a self,
        k: Colors,
        page: El<'a>,
        inspector: impl FnOnce(f32) -> El<'a>,
    ) -> El<'a> {
        let left = scrollable(
            container(page)
                .width(Length::Fill)
                .padding(pad(0., 6., 12., 0.)),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .direction(slim())
        .style(rail(k));
        let width = if self.content_width() < 720. {
            INSPECTOR_NARROW
        } else {
            INSPECTOR
        };
        // It pads itself: its light goes to the card's edges.
        let right = container(glass::panel(
            k,
            16.,
            None,
            container(inspector(width - 2.))
                .padding(1)
                .width(Length::Fill)
                .height(Length::Fill),
        ))
        .padding(pad(0., 0., 8., 0.))
        .width(width)
        .height(Length::Fill);
        row![left, right].spacing(18).height(Length::Fill).into()
    }

    /// A page on its own card, scrolling inside it, under `top` (which
    /// stays in view while the page scrolls).
    /// `come` is how far the page has faded in.
    pub(super) fn sheet_panel<'a>(
        &'a self,
        k: Colors,
        come: f32,
        top: Option<El<'a>>,
        page: El<'a>,
    ) -> El<'a> {
        // The rows end a little before the card does: its round corners stay
        // clear of the scrollbar.
        let rows = scrollable(
            container(page)
                .width(Length::Fill)
                .padding(pad(14., 22., 14., 22.)),
        )
        .id(settings_scroll())
        .height(Length::Fill)
        .direction(slim())
        .style(rail(k));
        let rows = container(veiled(rows, k.card, come)).padding([8, 0]);
        let inside = match top {
            Some(top) => column![container(top).padding(pad(22., 22., 0., 22.)), rows].into(),
            None => El::from(rows),
        };
        container(glass::panel(k, 16., None, inside))
            .padding(pad(0., 0., 8., 0.))
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }
}
