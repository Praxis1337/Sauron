//! What only the setups draw: how far along they are, what they're about,
//! the code for the phone, and a week.

use super::{draw::Pen, App, Msg, Sign};
use crate::app::{qr, view::widgets::*, view::El};
use crate::theme::{alpha, fill, mix, pad, Colors};
use iced::{
    alignment::{Horizontal, Vertical},
    mouse,
    widget::{canvas, column, container, row, Column, Row, Space, Stack},
    Alignment, Color, Length, Rectangle, Renderer, Theme,
};
use sauron::logtime::WEEKDAY_NAMES;
use std::f32::consts::{FRAC_PI_2, TAU};

/// The height the dots take, with the room under them.
pub(super) const DOTS: f32 = 23.;
/// The phone's code.
const CODE: f32 = 204.;
/// The week's bars: a day's hours, more or less, from Monday.
const HOURS: [f32; 7] = [86., 68., 92., 56., 74., 32., 20.];

impl Pen {
    /// Signs down the left, each beside a few words and what they mean.
    pub(super) fn about<'a>(&self, facts: &[(Sign, &'static str, String)]) -> El<'a> {
        let k = self.part();
        let mut all = Column::new().spacing(12).width(Length::Fill);
        for (sign, name, says) in facts {
            all = all.push(
                row![
                    super::small_sign(*sign, 22, k.accent),
                    column![strong(name, 14, k.text), label(says, 13, k.secondary)]
                        .spacing(1)
                        .width(Length::Fill),
                ]
                .spacing(12)
                .align_y(Alignment::Start),
            );
        }
        all.into()
    }
}

impl App {
    /// Small dots: done in the accent, the page's long and lit, the rest
    /// grey. The long one goes from the page before to this one.
    pub(super) fn ask_dots<'a>(&self, pen: &Pen, dots: Option<(u8, u8)>) -> El<'a> {
        let Some((at, of)) = dots else {
            return Space::new().height(0).into();
        };
        let (was, come) = match &self.ask.shown {
            Some(s) => (s.dot_from, ease_out(since(s.dot_at, 0.4))),
            None => (None, 1.),
        };
        let was = was.unwrap_or(at);
        let k = pen.k;
        let grey = alpha(k.text, 0.2);
        let lit = mix(k.accent, Color::WHITE, if k.dark { 0.25 } else { 0. });
        let mut all = Row::new().spacing(7);
        for i in 0..of {
            // How much of a long one it is, and how much of a done one.
            let long = f32::from(i == was) * (1. - come) + f32::from(i == at) * come;
            let done = f32::from(i < was) * (1. - come) + f32::from(i < at) * come;
            let ink = mix(mix(grey, k.accent, done), lit, long);
            let (ink, glow) = (alpha(ink, pen.left), 0.6 * long * pen.left);
            all = all.push(
                container(Space::new().width(7. + 21. * long).height(7)).style(move |_| {
                    container::Style {
                        background: Some(ink.into()),
                        border: iced::border::rounded(3.5),
                        shadow: iced::Shadow {
                            color: alpha(lit, glow),
                            offset: iced::Vector::ZERO,
                            blur_radius: 10.,
                        },
                        ..Default::default()
                    }
                }),
            );
        }
        container(all)
            .center_x(Length::Fill)
            .padding(pad(0., 0., DOTS - 7., 0.))
            .into()
    }

    /// Seven bars from the day the week starts on, up to today. They move
    /// to their new places when it changes.
    pub(super) fn week_shape<'a>(&self, k: Colors) -> El<'a> {
        let today = self.logtime.snap.today_weekday % 7;
        let t = ease_out(since(self.logtime.week_changed_at, 0.5));
        // The day a bar is, how high it is, and whether it's past.
        let bar = |start: u8, i: u8| {
            let ahead = i > (today + 7 - start % 7) % 7;
            let day = usize::from((start + i) % 7);
            (day, if ahead { 7. } else { HOURS[day] }, !ahead)
        };
        let mut all = Row::new().spacing(22).align_y(Vertical::Bottom);
        for i in 0..7 {
            let (_, before, _) = bar(self.logtime.week_from, i);
            let (day, high, past) = bar(self.c.week_start, i);
            let is_today = day == usize::from(today);
            let ink = match (past, is_today) {
                (_, true) => k.accent,
                (true, _) => alpha(k.accent, 0.62 * k.accent.a),
                _ => alpha(k.text, 0.16 * k.text.a),
            };
            let name = if is_today {
                strong(WEEKDAY_NAMES[day], 12, k.text)
            } else {
                label(WEEKDAY_NAMES[day], 12, k.secondary)
            };
            let high = before + (high - before) * t;
            all = all.push(
                column![
                    container(Space::new().width(26).height(high)).style(fill(ink, 7.)),
                    name.width(30).align_x(Horizontal::Center),
                ]
                .spacing(7)
                .align_x(Alignment::Center),
            );
        }
        container(all)
            .height(Length::Fill)
            .align_y(Vertical::Bottom)
            .padding(pad(0., 0., 14., 0.))
            .into()
    }
}

/// The code for the phone, `level` of it there.
pub(super) fn code<'a>(width: usize, modules: &[bool], level: f32) -> El<'a> {
    let code = qr::Qr {
        width,
        modules: modules.to_vec(),
        level,
    };
    crate::layers::clean_canvas(canvas(code).width(CODE).height(CODE))
}

/// How many of the 7 days are counted, one arc each, filled one after the
/// other from the time it came (`age` seconds ago).
pub(super) fn days<'a>(k: Colors, counted: u8, age: f32) -> El<'a> {
    let side = 144.;
    // Reduce motion: they're all there at once.
    let age = if crate::app::view::calm() {
        f32::MAX
    } else {
        age
    };
    let arcs =
        crate::layers::clean_canvas(canvas(Arcs { counted, age, k }).width(side).height(side));
    let number = column![
        serif(counted, 40., k.text),
        label("of 7 days", 12, k.secondary),
    ]
    .align_x(Alignment::Center);
    Stack::new()
        .push(arcs)
        .push(container(number).center(side))
        .into()
}

struct Arcs {
    counted: u8,
    age: f32,
    k: Colors,
}

impl canvas::Program<Msg> for Arcs {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        use canvas::{path::Arc, stroke::LineCap, Frame, Path, Stroke};
        let mut frame = Frame::new(renderer, bounds.size());
        let (center, step) = (frame.center(), TAU / 7.);
        let mut arc = |from: f32, long: f32, ink: Color| {
            let path = Path::new(|b| {
                b.arc(Arc {
                    center,
                    radius: bounds.width / 2. - 4.,
                    start_angle: iced::Radians(from),
                    end_angle: iced::Radians(from + long),
                });
            });
            let pen = Stroke::default()
                .with_color(ink)
                .with_width(6.)
                .with_line_cap(LineCap::Round);
            frame.stroke(&path, pen);
        };
        for i in 0..7u8 {
            let from = -FRAC_PI_2 + f32::from(i) * step + 0.08;
            let long = step - 0.16;
            arc(from, long, alpha(self.k.text, 0.16 * self.k.text.a));
            let done = ((self.age - 0.2 - f32::from(i) * 0.12) * 2.6).clamp(0., 1.);
            if i < self.counted && done > 0. {
                arc(from, long * done, self.k.success);
            }
        }
        vec![frame.into_geometry()]
    }
}
