//! Controls: buttons, the on/off switch, text fields and segmented controls.

use super::super::El;
use super::ease_in_out;
use crate::{
    app::Msg,
    icons::{icon, Icon},
    theme::{alpha, button_paint, entry_paint, fill, rgb, slide_paint, ui_font, Btn, Colors},
};
use iced::{
    alignment,
    font::Weight,
    widget::{button, container, row, text, text_input, Row, Space},
    Alignment, Color, Length, Theme,
};

pub(in crate::app::view) fn btn<'a>(
    k: Colors,
    kind: Btn,
    glyph: Option<Icon>,
    s: &str,
    msg: Option<Msg>,
) -> iced::widget::Button<'a, Msg> {
    button(btn_words(k, kind, glyph, s, msg.is_some()))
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
) -> iced::widget::Button<'a, Msg> {
    let words = btn_words(k, kind, glyph, s, msg.is_some());
    button(container(words).center_x(Length::Fill))
        .on_press_maybe(msg)
        .padding([7, 16])
        .style(button_paint(k, kind))
}

/// A button's icon and name. One that can't be pressed (`on` is false) fades
/// whole: its style fades the name, so the icon has to fade here.
fn btn_words<'a>(k: Colors, kind: Btn, glyph: Option<Icon>, s: &str, on: bool) -> Row<'a, Msg> {
    let fg = match kind {
        Btn::Primary | Btn::Destructive => alpha(Color::WHITE, k.window.a),
        _ => k.text,
    };
    let mut content = Row::new().spacing(5).align_y(Alignment::Center);
    if let Some(g) = glyph {
        content = content.push(icon(g, 13).color(if on { fg } else { alpha(fg, 0.4) }));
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
                color: Color::from_rgba(0., 0., 0., 0.30),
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
                    .color(if on { k.text } else { k.secondary })
                    .font(ui_font(if on { Weight::Semibold } else { Weight::Medium }))
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
            )
            .width(seg)
            .padding([5, 0])
            .on_press(msg)
            .style(|_: &Theme, _| button::Style::default()),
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
