//! The macOS-style interface: title bar, sidebar, Monitor, Vault, Settings and sheets.
//!
//! Animations are pure functions of time: each frame reads `App::clock` (or an
//! event's own timestamp) and derives sizes, colors and offsets from it.

mod browser_setup;
mod chrome;
mod eyes;
mod face_setup;
mod focus;
mod home;
mod logtime;
mod modals;
mod palette;
mod phone_setup;
mod settings;
mod share;
mod updates;
mod vault;
mod welcome;
mod widgets;

use super::{glass, App, Msg};
use crate::{
    layers::Layers,
    theme::{pad, rail, Colors},
};
use iced::{
    alignment,
    widget::{column, container, mouse_area, row, scrollable, Space},
    Element, Length, Theme,
};
use sauron::cli::Tab;
use widgets::{ease_in_out, ease_out, since, switch_value};

pub(super) type El<'a> = Element<'a, Msg>;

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
            "VNC" | "Reverse VNC" => Detector::Vnc,
            "SSH" => Detector::Ssh,
            "Custom TCP" => Detector::Custom,
            _ => Detector::Tools,
        }
    }
}

impl App {
    pub(super) fn k(&self) -> Colors {
        let k = Colors::new(self.appearance());
        if self.glass_shown() {
            k.acrylic(self.c.ui.glass_strength)
        } else {
            k
        }
    }

    /// The colours with every surface solid: popups, the palette and the
    /// sidebar's search float over the page, so the page mustn't show
    /// through them.
    pub(super) fn k_solid(&self) -> Colors {
        Colors::new(self.appearance())
    }

    /// The acrylic glass is on and has a picture of the desktop to show.
    pub(super) fn glass_shown(&self) -> bool {
        self.c.ui.glass && self.acrylic.is_some()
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
        if let Some((key, at)) = &self.flipped {
            if key == id {
                return ease_in_out(since(*at, 0.2));
            }
        }
        // A security level flips several switches at once: slide each one
        // it changed.
        if let Some((before, at)) = &self.preset_changed {
            if switch_value(before, id) != switch_value(&self.c, id) {
                return ease_in_out(since(*at, 0.2));
            }
        }
        1.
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
        if let Some(glass) = self.acrylic.as_ref().filter(|_| self.glass_shown()) {
            return self.acrylic_backdrop(k, glass);
        }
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

    /// Acrylic glass, bottom to top: the desktop behind, frosted (made a
    /// third of full size; the GPU smooths it as it stretches it back); the
    /// window colour over it, so text reads on any wallpaper; a fine grain;
    /// a thin edge.
    fn acrylic_backdrop(&self, k: Colors, glass: &super::acrylic::Glass) -> El<'_> {
        use iced::widget::image::{FilterMethod, Image};
        let tint = crate::theme::alpha(
            k.window,
            super::acrylic::adapted(k.dark, self.c.ui.glass_strength, glass.luma, glass.spread),
        );
        let edge = if k.dark {
            iced::Color::from_rgba(1., 1., 1., 0.08)
        } else {
            crate::theme::alpha(k.card_edge, 0.9)
        };
        let full = || Space::new().width(Length::Fill).height(Length::Fill);
        iced::widget::Stack::new()
            .push(
                Image::new(glass.image.clone())
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .content_fit(iced::ContentFit::Fill)
                    .filter_method(FilterMethod::Linear)
                    .border_radius(WINDOW_RADIUS),
            )
            .push(container(full()).style(move |_: &Theme| container::Style {
                background: Some(tint.into()),
                border: iced::Border {
                    radius: WINDOW_RADIUS.into(),
                    ..Default::default()
                },
                ..Default::default()
            }))
            .push(
                Image::new(super::acrylic::grain())
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .content_fit(iced::ContentFit::Cover)
                    .filter_method(FilterMethod::Nearest)
                    .border_radius(WINDOW_RADIUS),
            )
            .push(container(full()).style(move |_: &Theme| container::Style {
                border: iced::Border {
                    color: edge,
                    width: 1.,
                    radius: WINDOW_RADIUS.into(),
                },
                ..Default::default()
            }))
            .into()
    }

    pub(super) fn render(&self) -> El<'_> {
        let k = self.k();
        let solid = self.k_solid();
        let slide = (1. - ease_out(since(self.tab_changed, 0.22))) * 8.;
        let body: El = match self.tab {
            Tab::Home => self.home(k),
            Tab::Monitor => self.monitor(k),
            Tab::LogTime => self.log_time(k),
            Tab::Vault => self.split(k, self.vault(k), self.vault_inspector(k)),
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
                container(body)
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
            .padding(pad(slide, 36., 0., 36.)),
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
            base = base.push(self.side_popover(solid));
        }
        if self.palette_showing() && self.modal.is_none() {
            base = base.push(self.palette_view(solid));
        }
        let base: El = base.into();
        let page = match &self.modal {
            Some(m) => Element::new(Layers {
                base,
                dialog: self.sheet(solid, m),
            }),
            None => base,
        };
        match &self.welcome {
            // Arriving: only the welcome screen, so the see-through window
            // itself fades in from nothing instead of appearing at once.
            Some(w) if w.leaving.is_none() => iced::widget::opaque(self.welcome_view(w)),
            // Leaving: it blurs out over the app, which can't be clicked yet.
            Some(w) => Element::new(Layers {
                base: page,
                dialog: iced::widget::opaque(match &w.snapshot {
                    Some(shot) => self.welcome_blur(w, shot),
                    None => self.welcome_view(w),
                }),
            }),
            None => page,
        }
    }

    /// The page on the left (scrolling) and the inspector card on the right.
    pub(super) fn split<'a>(&'a self, k: Colors, page: El<'a>, inspector: El<'a>) -> El<'a> {
        let left = scrollable(
            container(page)
                .width(Length::Fill)
                .padding(pad(0., 6., 12., 0.)),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(rail(k));
        let right = container(glass::panel(
            k,
            16.,
            None,
            container(inspector)
                .padding(20)
                .width(Length::Fill)
                .height(Length::Fill),
        ))
        .padding(pad(0., 0., 8., 0.))
        .width(if self.content_width() < 720. {
            INSPECTOR_NARROW
        } else {
            INSPECTOR
        })
        .height(Length::Fill);
        row![left, right].spacing(18).height(Length::Fill).into()
    }

    /// A page on its own card, scrolling inside it.
    pub(super) fn sheet_panel<'a>(&'a self, k: Colors, page: El<'a>) -> El<'a> {
        container(glass::panel(
            k,
            16.,
            None,
            scrollable(container(page).width(Length::Fill).padding(22))
                .height(Length::Fill)
                .style(rail(k)),
        ))
        .padding(pad(0., 0., 8., 0.))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }
}
