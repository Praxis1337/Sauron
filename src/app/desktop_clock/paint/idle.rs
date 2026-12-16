//! The idle-reminder window.
use super::super::model::Clock;
use super::{
    canvas::{Canvas, Fonts},
    palette,
};
use crate::{icons::Icon, theme::mix};
use tiny_skia::Pixmap;

/// The idle-reminder window's picture: the seconds left before the lock,
/// and how to dismiss it.
pub fn notice(fonts: &mut Fonts, remaining: u64, testing: bool, m: &Clock) -> Pixmap {
    let k = palette(m);
    let mut g = Canvas::new(fonts, 328, 80);
    g.rect(0., 0., 328., 80., 21., mix(k.window, k.danger, 0.5));
    g.rect(1., 1., 326., 78., 20., mix(k.window, k.danger, 0.08));
    g.rect(16., 18., 44., 44., 22., k.tint(k.danger));
    g.icon(Icon::AlertCircle, 38, 40, 22, k.danger);
    g.text(&format!("Idle reminder · {remaining}s"), 76, 28, 17, k.text);
    g.text(
        if testing {
            "Test only. No lock scheduled."
        } else {
            "Move the pointer to dismiss."
        },
        76,
        53,
        13,
        k.secondary,
    );
    g.img
}
