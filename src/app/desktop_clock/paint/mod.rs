//! Software drawing shared by the clock's small ARGB windows.
//!
//! Each part of the island is drawn in its own file below; this one keeps
//! the colours and small helpers they share, and re-exports what the X11
//! worker uses.
mod banner;
#[cfg(test)]
mod bench;
mod bloom;
pub use bloom::Lights;
mod calendar;
mod canvas;
mod compose;
mod eyes;
mod focus_card;
mod glyphs;
mod grown;
mod idle;
mod kept;
mod list;
mod list_draw;
mod look;
mod media_card;
mod pill;
mod tabs;

#[cfg(test)]
pub use banner::ask_button_at;
pub use banner::{ask_hit, banner_hit, BannerHit};
pub use calendar::{cal_height, cal_hit, on_list, picked_at, today_counted, CalHit, Calendar};
pub use canvas::Fonts;
pub(crate) use compose::lay_part;
pub use focus_card::{focus_hit, FocusHit};
pub use grown::{grown, Cards, Notes, Sparks};
pub use idle::{notice, Notice};
pub use list::{list_layout, notes_hit, Laid, List, NoteHit, LIST_SHIFT};
pub use look::{look, now_text, Marks};
pub use media_card::{bar_at, bar_px, media_hit, Bar, MediaHit, MediaUi, BUTTONS};
pub use pill::{pill, Zone, Zones};
pub use tabs::{page_top, tab_hit};

use super::{
    island::{Shape, GROWN_W},
    model::{Clock, Totals},
};
use crate::theme::Colors;
use iced::Color;
use sauron::config::ThemeMode;
use std::time::SystemTime;

/// The window colours for the current light or dark theme.
fn palette(m: &Clock) -> Colors {
    Colors::new(if m.frame.light {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    })
}

/// Today's share of what the weekly goal still needs, when it's shown.
fn need(m: &Clock, t: &Totals) -> Option<u64> {
    let p = m.frame.prefs;
    p.show_need
        .then(|| {
            t.week
                .today_need(m.frame.weekly_goal_secs(), p.need_weekdays)
        })
        .flatten()
}

/// The island's colours. On the top bar, which is dark whatever the theme,
/// it's always dark, like the bar.
fn island_palette(m: &Clock, docked: bool) -> Colors {
    if docked {
        Colors::new(ThemeMode::Dark)
    } else {
        palette(m)
    }
}

/// The colours on the pill: its glass is dark, whatever the theme.
fn capsule_palette() -> Colors {
    Colors::new(ThemeMode::Dark)
}

/// The island's glass and its hairline edge.
fn glass(k: &Colors) -> (Color, Color) {
    if k.dark {
        (
            Color::from_rgb8(31, 27, 25),
            Color {
                a: 0.13,
                ..Color::WHITE
            },
        )
    } else {
        (
            Color::from_rgb8(249, 246, 242),
            Color {
                a: 0.1,
                ..Color::BLACK
            },
        )
    }
}

/// A file on its way, and the Share offer, are warm.
const SHARE_TONE: [u8; 3] = [243, 192, 172];

/// White at alpha `a`, for fills on dark glass.
fn faint(a: f32) -> Color {
    Color { a, ..Color::WHITE }
}

/// The same on glass either way: black on light glass, where white
/// wouldn't show.
fn veil(k: &Colors, a: f32) -> Color {
    let of = if k.dark { Color::WHITE } else { Color::BLACK };
    Color { a, ..of }
}

/// A colour from its red, green and blue bytes.
fn rgb([r, g, b]: [u8; 3]) -> Color {
    Color::from_rgb8(r, g, b)
}

/// A card `w` wide in the grown window: under the capsule's middle, kept
/// inside the window a pixel from its sides, as the shape round it is (by
/// a monitor's side the capsule is far off the window's middle).
fn card_left(capsule: Shape, w: f32) -> f32 {
    (GROWN_W as f32 / 2. + capsule.x - w / 2.).clamp(1., GROWN_W as f32 - 1. - w)
}

/// How long ago, shortly: "now", "5m", "2h", "3d".
fn ago(at: SystemTime, now: SystemTime) -> String {
    let s = now.duration_since(at).unwrap_or_default().as_secs();
    match s {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86_400),
    }
}
