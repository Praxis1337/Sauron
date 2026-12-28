//! Where the island sits and what it has to sit on, for the bug report: the
//! monitors, GNOME's work areas, and whether the island is on the top bar
//! or why not. Kept in memory; nothing here moves the island.
use super::{
    desktop::{bar_heights, cardinals, text_dpi},
    Result,
};
use std::sync::{Mutex, PoisonError};
use x11rb::{
    connection::Connection,
    protocol::{randr, xproto::ConnectionExt as _},
    rust_connection::RustConnection,
};

/// Where the island last placed itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum Placed {
    TopBar,
    /// Off the top bar; with why, when it can't sit there.
    Floating(Option<String>),
}

static LAST: Mutex<Option<Placed>> = Mutex::new(None);

pub(super) fn placed(at: Placed) {
    *LAST.lock().unwrap_or_else(PoisonError::into_inner) = Some(at);
}

/// Where the island last placed itself since Sauron started.
pub(in crate::app) fn last_placed() -> Option<Placed> {
    LAST.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Why a bar isn't one to dock on; `top` is where the work area starts, from
/// the main monitor's top, and `scale` the size of its text.
pub(super) fn no_bar(top: Option<i32>, scale: f32) -> String {
    let (least, most) = bar_heights(scale).into_inner();
    match top {
        None => "the desktop gives no work area".into(),
        Some(top) => format!(
            "the work area starts {top} px from the main screen's top; a top bar is {least} to {most} px"
        ),
    }
}

/// The monitors, the work areas and the text's DPI, one line each. Asks the
/// X server: not for the interface's thread.
pub(in crate::app) fn screens() -> Vec<String> {
    read().unwrap_or_else(|e| vec![format!("Screens: couldn't be read: {e}")])
}

fn read() -> Result<Vec<String>> {
    let (c, n) = RustConnection::connect(None)?;
    let root = c.setup().roots[n].root;
    let mut monitors = Vec::new();
    for m in randr::get_monitors(&c, root, true)?.reply()?.monitors {
        let name = c.get_atom_name(m.name)?.reply()?.name;
        monitors.push(format!(
            "{} {}x{}+{}+{}{}",
            String::from_utf8_lossy(&name),
            m.width,
            m.height,
            m.x,
            m.y,
            if m.primary { " (main)" } else { "" }
        ));
    }
    // One for each workspace, all alike.
    let mut whole = cardinals(&c, root, "_NET_WORKAREA")?;
    whole.truncate(4);
    let each = cardinals(&c, root, "_GTK_WORKAREAS_D0")?;
    Ok(vec![
        format!("Screens: {}", or_none(monitors.join(", "))),
        format!("Work area, all screens: {}", rects(&whole)),
        format!("Work area, each screen: {}", rects(&each)),
        format!(
            "Text DPI: {}",
            or_none(text_dpi(&c, root)?.unwrap_or_default())
        ),
    ])
}

fn or_none(s: String) -> String {
    if s.is_empty() {
        "(none)".into()
    } else {
        s
    }
}

/// x, y, width, height, four by four, written as the monitors are.
fn rects(v: &[u32]) -> String {
    let all: Vec<_> = v
        .as_chunks::<4>()
        .0
        .iter()
        .map(|r| format!("{}x{}+{}+{}", r[2], r[3], r[0], r[1]))
        .collect();
    or_none(all.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_read_as_the_monitors_do() {
        assert_eq!(rects(&[0, 27, 1920, 1053]), "1920x1053+0+27");
        assert_eq!(
            rects(&[0, 0, 1920, 1080, 0, 1107, 1920, 1053]),
            "1920x1080+0+0, 1920x1053+0+1107"
        );
        assert_eq!(rects(&[]), "(none)");
    }

    #[test]
    fn a_bar_that_isn_t_one_says_what_was_found() {
        assert!(no_bar(Some(0), 1.).contains("starts 0 px"));
        assert!(no_bar(Some(68), 1.).ends_with("24 to 56 px"));
        assert!(no_bar(None, 1.).contains("no work area"));
    }
}
