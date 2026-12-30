//! Controls: buttons, the on/off switch, text fields and segmented controls.

use super::super::El;
use super::{ease_in_out, steady::steady};
use crate::{
    app::Msg,
    icons::{icon, Icon},
    theme::{
        alpha, button_paint, entry_paint, fill, icon_paint, link_paint, rgb, slide_paint, ui_font,
        Btn, Colors,
    },
};
use iced::{
    alignment,
    font::Weight,
    widget::{button, container, row, text, text_input, Button, Row, Space},
    Alignment, Color, Length, Theme,
};

/// The room round the words of a small button, for tight rows. Every other
/// button keeps [`btn`]'s own.
pub(in crate::app::view) const SMALL: [u16; 2] = [4, 12];

/// The app's one button: round, its words semibold.
pub(in crate::app::view) fn btn<'a>(
    k: Colors,
    kind: Btn,
    glyph: Option<Icon>,
    s: &str,
    msg: Option<Msg>,
) -> Button<'a, Msg> {
    button(btn_words(glyph, s))
        .on_press_maybe(msg)
        .padding([7, 16])
        .style(button_paint(k, kind))
}

/// [`btn`] as wide as there's room for, its words in the middle.
pub(in crate::app::view) fn btn_wide<'a>(
    k: Colors,
    kind: Btn,
    glyph: Option<Icon>,
    s: &str,
    msg: Option<Msg>,
) -> Button<'a, Msg> {
    button(container(btn_words(glyph, s)).center_x(Length::Fill))
        .on_press_maybe(msg)
        .padding([7, 16])
        .style(button_paint(k, kind))
}

/// [`btn`] for a name that changes: always as wide as the widest of `s` and
/// `others`, so it and what's beside it stay where they are.
pub(in crate::app::view) fn btn_steady<'a>(
    k: Colors,
    kind: Btn,
    glyph: Option<Icon>,
    s: &str,
    others: &[&str],
    msg: Option<Msg>,
) -> Button<'a, Msg> {
    let others = others.iter().map(|s| btn_words(glyph, s).into());
    button(steady(btn_words(glyph, s), others))
        .on_press_maybe(msg)
        .padding([7, 16])
        .style(button_paint(k, kind))
}

/// A button's icon and name. They have no colour of their own: it comes from
/// the button's style, so they change with it when it's pointed at or can't
/// be pressed.
fn btn_words<'a>(glyph: Option<Icon>, s: &str) -> Row<'a, Msg> {
    let mut content = Row::new().spacing(5).align_y(Alignment::Center);
    if let Some(g) = glyph {
        content = content.push(icon(g, 13));
    }
    if !s.is_empty() {
        content = content.push(
            text(s.to_owned())
                .size(13)
                .font(ui_font(Weight::Semibold))
                .wrapping(iced::widget::text::Wrapping::None),
        );
    }
    content
}

/// Only words, to press.
pub(in crate::app::view) fn link<'a>(k: Colors, s: &str, msg: Option<Msg>) -> Button<'a, Msg> {
    button(btn_words(None, s))
        .on_press_maybe(msg)
        .padding([5, 4])
        .style(link_paint(k, false))
}

/// [`link`] for what matters less: grey until it's pointed at.
pub(in crate::app::view) fn quiet_link<'a>(
    k: Colors,
    s: &str,
    msg: Option<Msg>,
) -> Button<'a, Msg> {
    link(k, s, msg).style(link_paint(k, true))
}

/// Only an icon, to press. However small it's drawn, there's room to hit it.
pub(in crate::app::view) fn icon_btn<'a>(
    k: Colors,
    glyph: Icon,
    size: u16,
    msg: Option<Msg>,
) -> Button<'a, Msg> {
    button(container(icon(glyph, size)).center(Length::Fill))
        .on_press_maybe(msg)
        .width(24)
        .height(24)
        .padding(0)
        .style(icon_paint(k))
}

/// An on/off switch whose knob slides and whose colour blends to the
/// accent. `t` is how far the last flip has played (0 just flipped, 1 done).
pub(in crate::app::view) fn switch<'a>(
    k: Colors,
    on: bool,
    size: u16,
    t: f32,
    f: impl Fn(bool) -> Msg + 'a,
) -> El<'a> {
    let h = f32::from(size) + 4.;
    let w = h * 1.75;
    let knob = h - 4.;
    // 0 is off, 1 is on.
    let pos = if on { t } else { 1. - t };
    let left = k.window.a;
    let off_track = if k.dark {
        alpha(rgb(0x464440), left)
    } else {
        k.track
    };
    let track = crate::theme::mix(off_track, k.accent, pos);
    let edge = crate::theme::mix(
        alpha(k.text, if k.dark { 0.24 } else { 0.20 }),
        k.accent,
        pos,
    );
    let knob_color = crate::theme::mix(
        if k.dark { rgb(0xd4d0ca) } else { Color::WHITE },
        Color::WHITE,
        pos,
    );
    let knob_color = alpha(knob_color, left);
    let knob_view =
        container(Space::new().width(knob).height(knob)).style(move |_: &Theme| container::Style {
            background: Some(knob_color.into()),
            border: iced::Border {
                radius: 999.into(),
                ..Default::default()
            },
            shadow: iced::Shadow {
                color: Color::from_rgba(0., 0., 0., 0.30 * left),
                offset: iced::Vector::new(0., 1.),
                blur_radius: 3.,
            },
            ..Default::default()
        });
    let inner = row![Space::new().width((w - h) * pos), knob_view];
    button(
        container(inner)
            .width(w)
            .height(h)
            .padding(2)
            .style(crate::theme::boxed(track, edge, 1., h / 2.)),
    )
    .padding(0)
    .on_press(f(!on))
    .style(|_: &Theme, _| button::Style::default())
    .into()
}

pub(in crate::app::view) fn field<'a>(
    k: Colors,
    placeholder: &str,
    value: &str,
) -> text_input::TextInput<'a, Msg> {
    text_input(placeholder, value)
        .size(13)
        .padding([5, 8])
        .style(entry_paint(k))
}

/// A segmented control whose highlighted pill slides to the chosen option.
/// `from` is where the pill was before the last change and how far the
/// slide has played (0 just changed, 1 done).
pub(in crate::app::view) fn segmented<'a>(
    k: Colors,
    options: Vec<(&'static str, Msg, bool)>,
    from: Option<(usize, f32)>,
    width: Option<f32>,
) -> El<'a> {
    segment_control(k, options, from, width, true)
}

// On the software renderer the shadow can cover the label when a chart
// animates beneath the control. Keep the sliding selection, without the shadow.
pub(in crate::app::view) fn chart_segments<'a>(
    k: Colors,
    options: Vec<(&'static str, Msg, bool)>,
    from: Option<(usize, f32)>,
    width: f32,
) -> El<'a> {
    segment_control(k, options, from, Some(width), false)
}

fn segment_control<'a>(
    k: Colors,
    options: Vec<(&'static str, Msg, bool)>,
    from: Option<(usize, f32)>,
    width: Option<f32>,
    shadow: bool,
) -> El<'a> {
    // Equal widths, so the pill's place is just a multiple of one. Given a
    // width, the options share it.
    let names: Vec<&str> = options.iter().map(|o| o.0).collect();
    let n = options.len().max(1) as f32;
    let seg = match width {
        Some(w) => ((w - 6.) / n).max(40.),
        None => (segmented_width(&names) - 6.) / n,
    };
    let chosen = options.iter().position(|o| o.2);
    let mut labels = Row::new();
    for (name, msg, on) in options {
        labels = labels.push(
            button(
                text(name)
                    .size(12)
                    .font(ui_font(if on { Weight::Semibold } else { Weight::Medium }))
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
            )
            .width(seg)
            .padding([5, 0])
            .on_press(msg)
            .style(move |_: &Theme, status| button::Style {
                text_color: match status {
                    button::Status::Hovered | button::Status::Pressed => k.text,
                    _ if on => k.text,
                    _ => k.secondary,
                },
                ..Default::default()
            }),
        );
    }
    // The labels set the size; the pill slides underneath them when one is
    // chosen. (A stack takes its size from its first layer, and the pill has
    // none of its own.)
    let mut stack = iced::widget::Stack::new().push(labels);
    if let Some(chosen) = chosen {
        let chosen = chosen as f32;
        let at = match from {
            Some((before, t)) => {
                let e = ease_in_out(t);
                before as f32 + (chosen - before as f32) * e
            }
            None => chosen,
        };
        let pill_bg = k.segment_pill;
        let pill =
            container(Space::new().width(seg).height(Length::Fill)).style(move |_: &Theme| {
                container::Style {
                    background: Some(pill_bg.into()),
                    border: iced::Border {
                        radius: 8.into(),
                        ..Default::default()
                    },
                    shadow: if shadow {
                        iced::Shadow {
                            color: Color::from_rgba(0., 0., 0., if k.dark { 0.3 } else { 0.08 }),
                            offset: iced::Vector::new(0., 1.),
                            blur_radius: 3.,
                        }
                    } else {
                        iced::Shadow::default()
                    },
                    ..Default::default()
                }
            });
        let under = row![Space::new().width(at * seg), pill].height(Length::Fill);
        stack = stack.push_under(under);
    }
    container(stack)
        .padding(3)
        .style(fill(alpha(k.track, 0.7), 10.))
        .into()
}

/// The width a segmented control with these options takes.
pub(in crate::app::view) fn segmented_width(names: &[&str]) -> f32 {
    let longest = names.iter().map(|n| n.chars().count()).max().unwrap_or(4);
    (longest as f32 * 7. + 30.) * names.len() as f32 + 6.
}

/// A slider from 0 to 100.
pub(in crate::app::view) fn slide<'a>(k: Colors, at: u8, msg: fn(u8) -> Msg) -> El<'a> {
    iced::widget::slider(0..=100, at, msg)
        .width(Length::Fill)
        .height(22)
        .step(1u8)
        .style(slide_paint(k))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass_card::tests::renderer;
    use iced::advanced::{layout::Limits, widget::Tree};
    use iced::Size;
    use sauron::config::ThemeMode;

    fn size<'a>(one: impl Into<El<'a>>) -> Size {
        let mut one = one.into();
        let mut tree = Tree::new(&one);
        let room = Limits::new(Size::ZERO, Size::new(600., 200.));
        let node = one.as_widget_mut().layout(&mut tree, &renderer(), &room);
        node.size()
    }

    #[test]
    fn a_name_that_changes_never_changes_the_button() {
        let k = Colors::new(ThemeMode::Dark);
        let names = ["Check", "Checking for a new version…", "Stop"];
        let one = |s: &str| btn_steady(k, Btn::Push, Some(Icon::Check), s, &names, None);
        let all = names.map(|s| size(one(s)));
        assert!(all.iter().all(|s| *s == all[0]), "{all:?}");
        // No wider than the longest needs, and as tall as any other.
        assert_eq!(
            all[0],
            size(btn(k, Btn::Push, Some(Icon::Check), names[1], None))
        );
    }

    #[test]
    fn small_ones_have_room_to_be_hit() {
        let k = Colors::new(ThemeMode::Dark);
        assert_eq!(size(icon_btn(k, Icon::X, 9, None)), Size::new(24., 24.));
        assert!(size(link(k, "Clear", None)).height >= 24.);
        assert!(size(btn(k, Btn::Push, None, "Add", None).padding(SMALL)).height >= 24.);
    }
}
