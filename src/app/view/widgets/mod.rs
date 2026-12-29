//! The view's shared building blocks: easing, text styles, grouped
//! settings rows, small layout pieces and the message bar.
//!
//! - `controls`: buttons, switches, text fields, segmented controls.
//! - `glyphs`: canvas glyphs, the spinner.
//! - `one_line`: text that ends in "…" when it doesn't fit.

mod controls;
mod glyphs;
mod one_line;

pub(super) use controls::*;
pub(super) use glyphs::*;
pub(super) use one_line::one_line;

use super::super::{glass, types::Switch, Msg};
use super::El;
use crate::{
    icons::{icon, Icon},
    theme::{alpha, boxed, button_paint, fill, pad, rgb, ui_font, Btn, Colors},
};
use iced::{
    font::Weight,
    widget::{button, column, container, row, text, Column, Row, Space},
    Alignment, Color, Length,
};
use std::{path::Path, time::Instant};

pub(super) fn ease_out(x: f32) -> f32 {
    1. - (1. - x.clamp(0., 1.)).powi(3)
}

/// Starts and ends gently (smootherstep): for things that move across,
/// like a switch's knob.
pub(super) fn ease_in_out(x: f32) -> f32 {
    let x = x.clamp(0., 1.);
    x * x * x * (x * (x * 6. - 15.) + 10.)
}

pub(super) fn since(t: Instant, span: f32) -> f32 {
    // Reduce motion: every transition is already over.
    if super::calm() {
        return 1.;
    }
    (t.elapsed().as_secs_f32() / span).min(1.)
}

pub(super) fn label<'a>(s: impl ToString, size: u16, color: Color) -> iced::widget::Text<'a> {
    text(s.to_string()).size(f32::from(size)).color(color)
}

pub(super) fn strong<'a>(s: impl ToString, size: u16, color: Color) -> iced::widget::Text<'a> {
    label(s, size, color).font(ui_font(Weight::Semibold))
}

/// Tail-truncate a string to at most `max_chars` characters (`prefix…`).
pub(super) fn truncate_tail(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars || max_chars < 2 {
        return s.to_owned();
    }
    let prefix: String = s.chars().take(max_chars - 1).collect();
    format!("{prefix}…")
}

/// Middle-truncate a filename (`4aab188a5418…bf8483.jpg`) so the extension stays visible.
pub(super) fn truncate_middle(name: &str, max_chars: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= max_chars {
        return name.to_owned();
    }
    let tail = (max_chars / 3).max(6).min(max_chars.saturating_sub(2));
    let head = max_chars.saturating_sub(tail + 1);
    let prefix: String = chars[..head].iter().collect();
    let suffix: String = chars[chars.len() - tail..].iter().collect();
    format!("{prefix}…{suffix}")
}

/// The one page heading: the page's name in serif 40, then one subtitle
/// line in 14, 2 px under it. Every page starts with it.
pub(super) fn page_intro<'a>(k: Colors, title: &'static str, sub: impl ToString) -> El<'a> {
    page_intro_sized(k, title, sub, 40.)
}

/// [`page_intro`] at another title size, only for a window too short for
/// 40 (Log time shrinks it to fit).
pub(super) fn page_intro_sized<'a>(
    k: Colors,
    title: &'static str,
    sub: impl ToString,
    size: f32,
) -> El<'a> {
    let sub = sub.to_string();
    let mut col = column![serif(title, size, k.text)].spacing(0);
    if !sub.is_empty() {
        col = col.push(container(label(sub, 14, k.secondary)).padding(pad(2., 4., 0., 1.)));
    }
    col.into()
}

/// A title inside a page (a Settings section, a Vault pane, a card, an
/// empty state): the page title's serif, smaller. One size everywhere.
pub(super) fn section_title<'a>(k: Colors, s: impl ToString) -> iced::widget::Text<'a> {
    serif(s, 22., k.text)
}

/// Text in the serif face that page and section titles use.
pub(super) fn serif<'a>(s: impl ToString, size: f32, color: Color) -> iced::widget::Text<'a> {
    text(s.to_string())
        .size(size)
        .color(color)
        .font(crate::theme::serif_font())
}

/// The whole points inside `bounds`: a layer cut there shows no part of one.
pub(super) fn inside(bounds: iced::Rectangle) -> iced::Rectangle {
    let (x, y) = (bounds.x.ceil(), bounds.y.ceil());
    let (right, bottom) = (bounds.x + bounds.width, bounds.y + bounds.height);
    iced::Rectangle {
        x,
        y,
        width: (right.floor() - x).max(0.),
        height: (bottom.floor() - y).max(0.),
    }
}

/// The title inside a form popup (semibold 15).
pub(super) fn sheet_title<'a>(k: Colors, s: impl ToString) -> iced::widget::Text<'a> {
    strong(s, 15, k.text)
}

pub(super) fn mono<'a>(s: impl ToString, color: Color) -> iced::widget::Text<'a> {
    text(s.to_string())
        .size(12)
        .color(color)
        .font(iced::Font::with_name("DejaVu Sans Mono"))
}

pub(super) fn fill_w() -> Space {
    Space::new().width(Length::Fill)
}

pub(super) fn hline(k: Colors) -> El<'static> {
    container(Space::new().width(Length::Fill).height(1))
        .style(fill(k.separator, 0.))
        .into()
}

/// The one capitals caption (11, semibold): group headings, widget
/// headings, column names. Secondary colour, or a status colour.
pub(in crate::app::view) fn caps<'a>(s: &str, color: Color) -> iced::widget::Text<'a> {
    strong(s.to_uppercase(), 11, color)
}

/// Section caption above a grouped list (uppercase, Apple inspector style).
pub(super) fn caption<'a>(k: Colors, s: &str) -> El<'a> {
    container(caps(s, k.secondary))
        .padding(pad(0., 2., 0., 2.))
        .into()
}

/// A key on a key cap: Ctrl P, F2, a page's number. One look everywhere
/// (sidebar, palette, menus, Settings › Keyboard).
pub(in crate::app::view) fn keycap<'a>(k: Colors, keys: impl ToString) -> El<'a> {
    container(
        text(keys.to_string())
            .size(10)
            .color(k.secondary)
            .font(crate::theme::ui_font(iced::font::Weight::Semibold)),
    )
    .padding([1, 5])
    .style(boxed(k.chip, k.control_edge, 1., 4.))
    .into()
}

/// A small count in a chip-coloured pill, beside a caption or a name.
pub(in crate::app::view) fn count_pill<'a>(k: Colors, n: impl ToString) -> El<'a> {
    container(
        text(n.to_string())
            .size(10)
            .color(k.secondary)
            .font(crate::theme::ui_font(iced::font::Weight::Semibold)),
    )
    .padding([1, 6])
    .style(crate::theme::fill(k.chip, 999.))
    .into()
}

/// The setting behind `switch`. Every switch is listed, so a new one that
/// is left out doesn't compile.
pub(super) fn switch_value(c: &sauron::config::Config, switch: Switch) -> bool {
    match switch {
        Switch::Monitoring => c.monitoring,
        Switch::Sessions => c.watch_sessions,
        Switch::Vnc => c.watch_vnc,
        Switch::AskPorts => c.vnc_ask_ports,
        Switch::Ssh => c.watch_ssh,
        Switch::GitHubSsh => c.allow_github_ssh,
        Switch::CrcTelemetry => c.allow_crc_telemetry,
        Switch::Bocal => c.allow_bocal,
        Switch::Tools => c.watch_tools,
        Switch::Processes => c.watch_processes,
        Switch::Alerts => c.auto_alert_modal,
        Switch::Screenshots => c.screenshot_alerts,
        Switch::Devices => c.device_alerts,
        Switch::ShareHideUser => c.share_hide_user,
        Switch::ShareAutoAccept => c.share_auto_accept,
        Switch::StartAtLogin => c.start_at_login,
        Switch::DevBuilds => c.update_channel == sauron::updates::Channel::Dev,
    }
}

/// Shorten a path inside `home` to `~/...`.
pub(super) fn tilde_path(home: &Path, path: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rel) if !rel.as_os_str().is_empty() => format!("~/{}", rel.display()),
        _ => path.display().to_string(),
    }
}

/// Clean short name for Vault browser cards (`Zen Browser` -> `Zen`).
pub(super) fn browser_title(b: &sauron::browsers::Browser) -> &'static str {
    match b.id {
        "zen" => "Zen",
        _ => b.name,
    }
}

pub(super) fn folder_palette(k: Colors) -> (Color, Color) {
    if k.dark {
        (Color::from_rgba(1., 1., 1., 0.10), k.secondary)
    } else {
        (rgb(0xefe6dc), rgb(0x5c5249))
    }
}

/// A rounded grouped list, with hairlines between rows.
pub(super) fn group<'a>(k: Colors, rows: Vec<El<'a>>) -> El<'a> {
    let mut col = Column::new();
    let n = rows.len();
    for (i, r) in rows.into_iter().enumerate() {
        col = col.push(r);
        if i + 1 < n {
            col = col.push(hline(k));
        }
    }
    container(col)
        .width(Length::Fill)
        .style(glass::card(k, 14., None))
        .into()
}

/// A setting's name, with the mark that goes beside it (a "New" chip).
fn named<'a>(k: Colors, name: &str, mark: Option<El<'a>>) -> El<'a> {
    match mark {
        Some(mark) => row![strong(name, 13, k.text), mark]
            .spacing(8)
            .align_y(Alignment::Center)
            .into(),
        None => strong(name, 13, k.text).into(),
    }
}

/// One setting row: its name and detail on the left, its control on the
/// right.
pub(super) fn setting<'a>(
    k: Colors,
    name: &str,
    detail: Option<String>,
    control: El<'a>,
) -> El<'a> {
    setting_marked(k, name, None, detail, control)
}

/// [`setting`] with a mark beside its name.
pub(super) fn setting_marked<'a>(
    k: Colors,
    name: &str,
    mark: Option<El<'a>>,
    detail: Option<String>,
    control: El<'a>,
) -> El<'a> {
    let mut left = Column::new().spacing(2).push(named(k, name, mark));
    if let Some(d) = detail {
        left = left.push(label(d, 12, k.secondary));
    }
    row![left.width(Length::Fill), control]
        .spacing(12)
        .align_y(Alignment::Center)
        .padding([10, 14])
        .into()
}

/// A setting with a wide control: beside its text when there's room,
/// below it (full width) when there isn't.
pub(super) fn setting_wide<'a>(
    k: Colors,
    name: &str,
    detail: Option<String>,
    control: El<'a>,
    stacked: bool,
) -> El<'a> {
    setting_wide_marked(k, name, None, detail, control, stacked)
}

/// [`setting_wide`] with a mark beside its name.
pub(super) fn setting_wide_marked<'a>(
    k: Colors,
    name: &str,
    mark: Option<El<'a>>,
    detail: Option<String>,
    control: El<'a>,
    stacked: bool,
) -> El<'a> {
    if !stacked {
        return setting_marked(k, name, mark, detail, control);
    }
    let mut col = Column::new().spacing(2).push(named(k, name, mark));
    if let Some(d) = detail {
        col = col.push(label(d, 12, k.secondary));
    }
    col.push(container(control).padding(pad(8., 0., 0., 0.)))
        .padding([10, 14])
        .width(Length::Fill)
        .into()
}

/// Lay `items` out `per_row` to a row, rows filled with equal widths.
pub(super) fn grid_of<'a>(items: Vec<El<'a>>, per_row: usize) -> El<'a> {
    let per_row = per_row.max(1);
    let mut grid = Column::new().spacing(12);
    let mut line = Row::new().spacing(12);
    let mut in_line = 0;
    for item in items {
        line = line.push(container(item).width(Length::FillPortion(1)));
        in_line += 1;
        if in_line == per_row {
            grid = grid.push(line);
            line = Row::new().spacing(12);
            in_line = 0;
        }
    }
    if in_line > 0 {
        for _ in in_line..per_row {
            line = line.push(Space::new().width(Length::FillPortion(1)));
        }
        grid = grid.push(line);
    }
    grid.into()
}

pub(super) fn dot(c: Color, size: f32) -> El<'static> {
    container(Space::new().width(size).height(size))
        .style(fill(c, size / 2.))
        .into()
}

/// A thin progress bar, `frac` of it filled with `color`.
pub(super) fn thin_bar<'a>(k: Colors, frac: f32, color: Color, height: f32) -> El<'a> {
    let p = (frac.clamp(0., 1.) * 1000.).round() as u16;
    let inner: El<'a> = match p {
        0 => Space::new().width(Length::Fill).height(height).into(),
        1000.. => container(Space::new().width(Length::Fill).height(height))
            .style(fill(color, 2.))
            .into(),
        _ => row![
            container(Space::new().height(height))
                .width(Length::FillPortion(p))
                .style(fill(color, 2.)),
            Space::new()
                .width(Length::FillPortion(1000 - p))
                .height(height),
        ]
        .into(),
    };
    container(inner)
        .width(Length::Fill)
        .style(fill(k.track, 2.))
        .into()
}

/// What a message is about, which sets its colour and icon.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app::view) enum Tone {
    Info,
    Success,
    Warning,
    Danger,
}

/// The one message bar every page uses: a soft tint of its tone behind
/// the words, a 1px edge of the same tone, 12 px corners. An optional bold
/// title, an action (Undo, Try again) and a close button.
pub(in crate::app::view) fn message_bar<'a>(
    k: Colors,
    tone: Tone,
    title: Option<&str>,
    text_line: impl ToString,
    action: Option<(&str, Msg)>,
    dismiss: Option<Msg>,
) -> El<'a> {
    let (color, glyph) = match tone {
        Tone::Info => (k.accent, Icon::InfoCircle),
        Tone::Success => (k.success, Icon::Check),
        Tone::Warning => (k.warning, Icon::AlertTriangle),
        Tone::Danger => (k.danger, Icon::AlertCircle),
    };
    let words: El<'a> = match title {
        Some(t) => column![
            strong(t.to_string(), 13, k.text),
            label(text_line.to_string(), 12, k.secondary)
                .wrapping(iced::widget::text::Wrapping::WordOrGlyph),
        ]
        .spacing(1)
        .width(Length::Fill)
        .into(),
        None => label(text_line.to_string(), 12, k.text)
            .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
            .width(Length::Fill)
            .into(),
    };
    let mut line = row![icon(glyph, 14).color(color), words]
        .spacing(8)
        .align_y(Alignment::Center);
    if let Some((name, msg)) = action {
        line = line.push(
            button(strong(name.to_string(), 13, color))
                .padding([2, 4])
                .on_press(msg)
                .style(button_paint(k, Btn::Plain)),
        );
    }
    if let Some(msg) = dismiss {
        line = line.push(
            button(icon(Icon::X, 12).color(k.tertiary))
                .padding([4, 6])
                .on_press(msg)
                .style(button_paint(k, Btn::Plain)),
        );
    }
    container(line)
        .width(Length::Fill)
        .padding([9, 14])
        .style(boxed(alpha(color, 0.10), alpha(color, 0.28), 1., 12.))
        .into()
}
