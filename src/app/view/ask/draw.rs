//! Drawing a [`Question`]: one layout for all of them.

use super::{App, AskMsg, Msg};
use super::{
    Choice, DayRow, End, Gone, Light, Line, Look, Mark, Names, Part, Question, Ring, Shown, Typed,
};
use crate::app::view::{modals::face, widgets::*, El};
use crate::app::{
    halo,
    signs::{self, Glow, Sign},
};
use crate::popup::balanced;
use crate::theme::{
    alpha, boxed, button_paint, choose_fonts, entry_paint, fill, link_paint, mix, pad, rail, slim,
    ui_font, Btn, Colors,
};
use iced::{
    alignment::Horizontal,
    font::Weight,
    widget::{
        button, container, image, row, scrollable, text, text_input, Column, Row, Space, Stack,
    },
    Alignment, Background, Color, Length, Theme,
};
use std::time::Instant;

/// How wide a question is, and its padding.
pub(in crate::app::view) const WIDTH: f32 = 470.;
const SIDE: f32 = 28.;
const EDGE: f32 = 22.;
/// The room its sign has, or the running face check.
const TOP: f32 = 114.;
const TOP_CHECK: f32 = 150.;
/// How far down the light reaches.
const LIT: f32 = 270.;
const SIGN: u16 = 52;
/// The camera's picture.
const PHOTO: f32 = 108.;
/// The most letters on a line, by text size. (iced only centres single
/// lines, so longer text is wrapped here.)
const TITLE: usize = 34;
const WORDS: usize = 56;
const SMALL: usize = 60;
/// A fact and its value up to this long share a line.
const PAIR: usize = 52;
/// The notes scroll past this height.
const NOTES: f32 = 200.;
/// How soft a sign is as it comes and goes.
const SOFT: f32 = 10.;
/// How much of the words' colour is behind a row that's pointed at.
const POINTED: f32 = 0.07;

/// Lines centred under one another.
pub(in crate::app::view) fn centred<'a>(
    text: &str,
    wide: usize,
    gap: f32,
    line: impl Fn(String) -> iced::widget::Text<'a>,
) -> El<'a> {
    let mut lines = Column::new().spacing(gap).width(Length::Fill);
    for words in balanced(text, wide) {
        lines = lines.push(line(words).width(Length::Fill).align_x(Horizontal::Center));
    }
    lines.into()
}

pub(in crate::app::view) fn small_sign<'a>(sign: Sign, size: u16, ink: Color) -> El<'a> {
    let side = signs::room(size);
    image(signs::picture(sign, size, 0., Color { a: 1., ..ink }))
        .width(side)
        .height(side)
        .opacity(ink.a)
        .into()
}

fn faded(c: Color, left: f32) -> Color {
    alpha(c, left)
}

/// How a question shows at one moment.
struct Pen {
    k: Colors,
    /// How much of the whole is there.
    left: f32,
    /// Its words, and its fields and buttons.
    words: f32,
    parts: f32,
    /// Its fields and buttons can be used.
    live: bool,
}

impl Pen {
    fn text(&self) -> Colors {
        self.k.faded(self.words)
    }

    fn part(&self) -> Colors {
        self.k.faded(self.parts)
    }

    /// A round button, with room for the `other` name it has at times.
    fn button<'a>(&self, kind: Btn, choice: &Choice, other: Option<&str>, side: u16) -> El<'a> {
        let (k, left) = (self.k, self.parts);
        // On its way out it can't be pressed, but it fades in its own colour.
        let leaving = !self.live && choice.msg.is_some();
        let words = |name: &str| -> El<'a> {
            text(truncate_tail(name, 34))
                .size(14)
                .font(ui_font(Weight::Semibold))
                .wrapping(iced::widget::text::Wrapping::None)
                .into()
        };
        button(steady(words(&choice.name), other.map(words)))
            .on_press_maybe(choice.msg.clone().filter(|_| self.live))
            .padding([9, side])
            .style(move |theme: &Theme, status| {
                let status = if leaving {
                    button::Status::Active
                } else {
                    status
                };
                let mut style = button_paint(k, kind)(theme, status);
                if let Some(Background::Color(c)) = style.background {
                    style.background = Some(faded(c, left).into());
                }
                style.text_color = faded(style.text_color, left);
                style.border.color = faded(style.border.color, left);
                style.border.radius = 18.into();
                style
            })
            .into()
    }

    /// A link: only its words.
    fn link<'a>(&self, name: &str, msg: Option<Msg>) -> El<'a> {
        button(
            text(name.to_owned())
                .size(14)
                .font(ui_font(Weight::Semibold)),
        )
        .on_press_maybe(msg.filter(|_| self.live))
        .padding([9, 0])
        .style(link_paint(self.part(), false))
        .into()
    }

    /// One of the rows of a list.
    fn line<'a>(&self, line: &Line, flip: impl Fn(&str) -> f32) -> El<'a> {
        let k = self.part();
        let mark: El = match line.mark {
            Mark::Sign(sign) => small_sign(sign, 22, if line.red { k.danger } else { k.accent }),
            Mark::Number(n) => container(label(n, 12, k.text).font(ui_font(Weight::Semibold)))
                .center(22)
                .style(fill(k.control_fill, 11.))
                .into(),
        };
        let mut words = Column::new().spacing(2).width(Length::Fill).push(strong(
            truncate_tail(&line.title, 44),
            14,
            if line.red { k.danger } else { k.text },
        ));
        if !line.detail.is_empty() {
            // Only a path is shortened: a sentence goes on below.
            let detail = if line.detail.contains('/') {
                truncate_middle(&line.detail, 48)
            } else {
                line.detail.clone()
            };
            let detail = label(detail, 13, k.secondary);
            words = match line.dot {
                Some(light) => words.push(
                    row![dot(self.tone(light), 7.), detail]
                        .spacing(7)
                        .align_y(Alignment::Center),
                ),
                None => words.push(detail),
            };
        }
        let mut inside = row![mark, words].spacing(12).align_y(Alignment::Center);
        let press = match &line.end {
            End::Nothing => None,
            End::Value(value) => {
                inside = inside.push(serif(value, 21., k.text));
                None
            }
            End::Step(less, value, more) => {
                let step = |name: &str, msg: &Msg| {
                    let choice = Choice {
                        name: name.into(),
                        msg: Some(msg.clone()),
                    };
                    self.button(Btn::Push, &choice, None, 13)
                };
                inside = inside.push(
                    row![
                        step("−", less),
                        container(serif(value, 19., k.text)).center_x(84),
                        step("+", more),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                );
                None
            }
            End::Go(msg) => {
                let ink = faded(k.secondary, if msg.is_some() { 1. } else { 0.4 });
                inside = inside.push(small_sign(Sign::Next, 18, ink));
                Some(msg.clone())
            }
            End::Switch(on, key, msg) => {
                let send = msg.clone();
                inside = inside.push(switch(k, *on, 18, flip(key), move |_| send.clone()));
                Some(Some(msg.clone()))
            }
            End::Radio(on, msg) => {
                let dot = if *on { 8. } else { 0. };
                let edge = if *on { k.accent } else { k.tertiary };
                inside = inside.push(
                    container(
                        container(Space::new().width(dot).height(dot)).style(fill(k.accent, 4.)),
                    )
                    .center(18)
                    .style(boxed(Color::TRANSPARENT, edge, 1.5, 9.)),
                );
                Some(msg.clone())
            }
        };
        let inside = container(inside)
            .width(Length::Fill)
            .align_y(Alignment::Center)
            .padding([7, 14]);
        let plain = boxed(k.card_inset, k.card_edge, 1., 14.);
        let pointed = mix(k.card_inset, k.text, POINTED);
        let Some(msg) = press else {
            return inside.style(plain).into();
        };
        button(inside)
            .padding(0)
            .width(Length::Fill)
            .on_press_maybe(msg.filter(|_| self.live))
            .style(move |theme: &Theme, status| {
                let still = plain(theme);
                button::Style {
                    background: match status {
                        button::Status::Hovered | button::Status::Pressed => Some(pointed.into()),
                        _ => still.background,
                    },
                    border: still.border,
                    text_color: k.text,
                    ..Default::default()
                }
            })
            .into()
    }

    /// The colour of a dot, or of a word that says how something is.
    fn tone(&self, light: Light) -> Color {
        let k = self.part();
        match light {
            Light::Green => k.success,
            Light::Amber => k.warning,
            Light::Rose => k.danger,
            Light::Quiet => k.tertiary,
            _ => k.accent,
        }
    }

    /// One of Attendo's days.
    fn day<'a>(&self, day: &DayRow) -> El<'a> {
        let k = self.part();
        let inside = row![
            label(&day.name, 13, k.secondary).width(104),
            strong(&day.time, 13, k.text),
            fill_w(),
            label(day.status, 13, self.tone(day.light)),
            small_sign(Sign::Next, 16, k.tertiary),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        button(inside)
            .padding([7, 12])
            .width(Length::Fill)
            .on_press_maybe(self.live.then(|| day.msg.clone()))
            .style(move |_: &Theme, status| button::Style {
                background: matches!(status, button::Status::Hovered | button::Status::Pressed)
                    .then_some(alpha(k.text, POINTED).into()),
                border: iced::border::rounded(10),
                text_color: k.text,
                ..Default::default()
            })
            .into()
    }

    /// Small choices side by side under `name`, on a card.
    fn pick<'a>(&self, name: &str, names: &Names) -> El<'a> {
        let k = self.part();
        let mut all = Row::new().spacing(4);
        for (word, msg, on) in names {
            let on = *on;
            let ink = if on {
                faded(Color::WHITE, self.parts)
            } else {
                k.text
            };
            let face = container(strong(word, 12, ink)).center_x(Length::Fill);
            all = all.push(
                button(face)
                    .padding([6, 0])
                    .width(Length::Fill)
                    .on_press_maybe(self.live.then(|| msg.clone()))
                    .style(move |_: &Theme, status| button::Style {
                        background: match status {
                            _ if on => Some(k.accent.into()),
                            button::Status::Hovered | button::Status::Pressed => {
                                Some(alpha(k.text, POINTED).into())
                            }
                            _ => None,
                        },
                        border: iced::border::rounded(12),
                        text_color: k.text,
                        ..Default::default()
                    }),
            );
        }
        container(
            iced::widget::column![strong(name, 14, k.text), all]
                .spacing(8)
                .width(Length::Fill),
        )
        .padding([10, 14])
        .style(boxed(k.card_inset, k.card_edge, 1., 14.))
        .into()
    }

    /// The facts behind "Details": each value beside its name, or under it
    /// when it's long.
    fn facts<'a>(&self, facts: &[(String, String)]) -> El<'a> {
        let k = self.part();
        let mut all = Column::new().spacing(6).width(Length::Fill);
        for (name, value) in facts {
            let name_shown = label(name, 13, k.secondary);
            if name.chars().count() + value.chars().count() <= PAIR {
                all = all.push(row![name_shown, fill_w(), label(value, 13, k.text)]);
            } else {
                all = all.push(name_shown);
                for line in crate::popup::wrap(value, SMALL - 4) {
                    all = all.push(label(line, 13, k.text));
                }
            }
        }
        all.into()
    }

    /// Notes under their names, scrolled when there are many.
    fn notes<'a>(&self, notes: &[(String, String)]) -> El<'a> {
        let k = self.part();
        let mut all = Column::new()
            .spacing(10)
            .width(Length::Fill)
            .padding(pad(0., 12., 0., 0.));
        for (name, says) in notes {
            let mut words = Column::new().spacing(2).width(Length::Fill);
            if !name.is_empty() {
                words = words.push(strong(name, 13, k.text));
            }
            all = all.push(words.push(label(says, 13, k.secondary)));
        }
        let list = scrollable(all).direction(slim()).style(rail(k));
        container(list).max_height(NOTES).into()
    }
}

/// How far something begun at `at` has come in.
fn come(at: Instant, span: f32) -> f32 {
    ease_out(since(at, span))
}

impl App {
    /// The open popup's question as it shows now, when it is one.
    pub(in crate::app::view) fn asks(&self) -> Option<Question> {
        let m = self.modal.as_ref()?;
        match &self.ask.shown {
            Some(s) if s.of == std::mem::discriminant(m) => Some(s.now.clone()),
            // Not followed yet: this popup opened with this very message.
            _ => self.question(),
        }
    }

    /// The question on screen came straight from another: only what's in
    /// the panel changes.
    pub(in crate::app::view) fn ask_melts(&self) -> bool {
        let shown = self.ask.shown.as_ref();
        shown.is_some_and(|s| s.since < s.page_at)
    }

    /// The open question, `left` of its panel there.
    pub(in crate::app::view) fn ask_body<'a>(&self, k: Colors, q: &Question, left: f32) -> El<'a> {
        let still = Instant::now();
        let (words, parts) = match &self.ask.shown {
            Some(s) => (come(s.words_at, 0.4), come(s.page_at, 0.45)),
            None => (1., 1.),
        };
        let pen = Pen {
            k,
            left,
            words: words * left,
            parts: parts * left,
            live: true,
        };
        let (look_at, from) = match &self.ask.shown {
            Some(Shown { look_at, from, .. }) => (*look_at, *from),
            None => (still, None),
        };
        self.ask_draw(&pen, q, look_at, from, None)
    }

    fn ask_draw<'a>(
        &self,
        pen: &Pen,
        q: &Question,
        look_at: Instant,
        from: Option<(Look, f32)>,
        burst: Option<f32>,
    ) -> El<'a> {
        let check = (q.ring == Ring::Check)
            .then(|| self.face_now(pen.k.faded(pen.left)))
            .flatten();
        let top = if check.is_some() { TOP_CHECK } else { TOP };
        let place = halo::Place {
            width: WIDTH,
            height: LIT,
            cy: EDGE + top / 2.,
            spread: 1.,
        };
        let (light, ring) = match &check {
            Some(f) => (f.light(place, None), face::face_icons(f, top, 1.)),
            None => self.ask_top(pen, q, place, look_at, from, burst),
        };
        let k = pen.text();
        let mut body =
            Column::new()
                .width(Length::Fill)
                .push(ring)
                .push(centred(&q.title, TITLE, 0., |s| serif(s, 25., k.text)));
        if !q.detail.is_empty() {
            body = body
                .push(Space::new().height(6))
                .push(centred(&q.detail, WORDS, 2., |s| label(s, 14, k.secondary)));
        }
        if let Some(warn) = &q.warn {
            body = body
                .push(Space::new().height(9))
                .push(centred(warn, WORDS - 4, 2., |s| strong(s, 14, k.danger)));
        }
        for part in &q.parts {
            body = body.push(self.ask_part(pen, q, part));
        }
        let k = pen.part();
        if let Some(error) = &q.error {
            body = body
                .push(Space::new().height(11))
                .push(centred(error, WORDS, 2., |s| label(s, 14, k.danger)));
        }
        if let Some(help) = &q.help {
            body = body.push(
                container(pen.button(Btn::Push, help, None, 13))
                    .center_x(Length::Fill)
                    .padding(pad(9., 0., 0., 0.)),
            );
        }
        for part in &q.after {
            body = body.push(self.ask_part(pen, q, part));
        }
        if self.ask.more {
            for (some, shown) in [
                (!q.facts.is_empty(), pen.facts(&q.facts)),
                (!q.notes.is_empty(), pen.notes(&q.notes)),
            ] {
                if some {
                    body = body.push(container(shown).padding(pad(14., 0., 0., 0.)));
                }
            }
            for line in &q.more {
                body = body
                    .push(Space::new().height(9))
                    .push(centred(line, SMALL, 2., |s| label(s, 13, k.secondary)));
            }
        }
        if q.no.is_some() || q.mid.is_some() || q.yes.is_some() {
            body = body
                .push(Space::new().height(18))
                .push(self.ask_buttons(pen, q));
        }
        let body = body.padding(pad(EDGE, SIDE, EDGE, SIDE));
        face::over_light(light, place, pen.left, body)
    }

    /// The light and the sign over it: what the top showed before goes out
    /// of focus while what it shows now comes into it.
    fn ask_top<'a>(
        &self,
        pen: &Pen,
        q: &Question,
        place: halo::Place,
        look_at: Instant,
        from: Option<(Look, f32)>,
        burst: Option<f32>,
    ) -> (image::Handle, El<'a>) {
        let calm = self.calm();
        let now = q.look();
        let age = look_at.elapsed().as_secs_f32();
        let x = since(look_at, 0.5);
        let glow = |look: Look, since, level| Glow {
            light: look.light,
            working: look.working,
            since,
            level,
            calm,
        };
        let mut glows = vec![glow(now, age, ease_out(x))];
        if let Some((was, lasted)) = from.filter(|_| x < 1.) {
            glows.push(glow(was, lasted + age, 1. - ease_out(x)));
        }
        let light = signs::light(place, &glows, burst, self.t(), pen.k.dark);

        let mut top = Stack::new().width(Length::Fill).height(TOP);
        let circle = halo::Circle {
            radius: signs::RING,
            done: 0.,
            k: pen.k.faded(0.6 * pen.left),
        };
        let side = 2. * signs::RING + 6.;
        top = top.push(
            container(crate::layers::clean_canvas(
                iced::widget::canvas(circle).width(side).height(side),
            ))
            .center(Length::Fill),
        );
        let dark = pen.k.dark;
        let mut put = |look: Look, ink: Color, blur: f32, level: f32| {
            let shown: El = match (look.ring, &self.look_picture) {
                (Ring::Photo, Some(photo)) => image(photo.clone())
                    .width(PHOTO)
                    .height(PHOTO)
                    .opacity(level * pen.left)
                    .into(),
                _ => {
                    let side = signs::room(SIGN);
                    image(signs::picture(look.sign, SIGN, blur, ink))
                        .width(side)
                        .height(side)
                        .opacity(level * pen.left)
                        .into()
                }
            };
            let old = std::mem::replace(&mut top, Stack::new());
            top = old.push(container(shown).center(Length::Fill));
        };
        let ink = now.ink.ink(dark);
        let y = since(look_at, 0.42);
        match from.map(|(was, _)| was) {
            // The same sign: at most its colour changes.
            Some(was) if was.sign == now.sign && was.ring == now.ring => {
                put(now, mix(was.ink.ink(dark), ink, y), 0., 1.);
            }
            was => {
                if let Some(was) = was.filter(|_| y < 1.) {
                    put(was, was.ink.ink(dark), SOFT * y, 1. - ease_out(y));
                }
                put(now, ink, SOFT * (1. - y).powi(2), ease_out(y));
            }
        }
        (light, top.into())
    }

    fn ask_part<'a>(&self, pen: &Pen, q: &Question, part: &Part) -> El<'a> {
        let k = pen.part();
        let (gap, shown): (f32, El) = match part {
            Part::Field(typed) => (12., self.ask_field(pen, q, *typed)),
            Part::Paths(sign, paths) => {
                let chip = |path: &String| -> El<'a> {
                    container(
                        row![
                            small_sign(*sign, 16, k.secondary),
                            label(truncate_middle(path, 50), 13, k.text),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    )
                    .padding(pad(4., 12., 4., 8.))
                    .style(boxed(k.card_inset, k.card_edge, 1., 14.))
                    .into()
                };
                let chips = Row::with_children(paths.iter().map(chip))
                    .spacing(6)
                    .wrap()
                    .vertical_spacing(6)
                    .align_x(Horizontal::Center);
                (11., container(chips).center_x(Length::Fill).into())
            }
            Part::Lines(lines) => {
                let rows = lines
                    .iter()
                    .map(|line| pen.line(line, |key| self.flip(key)));
                (14., Column::with_children(rows).spacing(7).into())
            }
            Part::Note(None, says) => {
                (10., centred(says, SMALL, 2., |s| label(s, 13, k.secondary)))
            }
            Part::Note(Some(sign), says) => {
                let mut lines = Column::new().spacing(2);
                for line in balanced(says, SMALL - 4) {
                    lines = lines.push(label(line, 13, k.secondary));
                }
                let note = row![small_sign(*sign, 16, k.secondary), lines]
                    .spacing(7)
                    .align_y(Alignment::Center);
                (10., container(note).center_x(Length::Fill).into())
            }
            Part::Lost(says) => (
                10.,
                centred(says, WORDS - 4, 2., |s| strong(s, 14, k.danger)),
            ),
            Part::Segments(key, names) => {
                let names = names.clone();
                let views = chart_segments(k, names, self.slid(key), 260.);
                (14., container(views).center_x(Length::Fill).into())
            }
            Part::Timeline(timeline) => (14., timeline.show(k)),
            Part::Days(days) => {
                let rows = days.iter().map(|day| pen.day(day));
                (8., Column::with_children(rows).spacing(1).into())
            }
            Part::Pick(name, names) => (7., pen.pick(name, names)),
            Part::Download => {
                let bar = container(self.install_bar(k)).width(260);
                (16., container(bar).center_x(Length::Fill).into())
            }
        };
        container(shown)
            .width(Length::Fill)
            .padding(pad(gap, 0., 0., 0.))
            .into()
    }

    /// A field; the phone's button sits inside it, at the right.
    fn ask_field<'a>(&self, pen: &Pen, q: &Question, typed: Typed) -> El<'a> {
        let (k, left) = (pen.k, pen.parts);
        let (value, send): (&str, fn(String) -> Msg) = match typed {
            Typed::Password | Typed::New => (&self.pass, Msg::Pass),
            Typed::Current => (&self.current_password, Msg::CurrentPassword),
            Typed::NewAgain => (&self.again, Msg::Again),
            Typed::Word => (&self.erase_confirm, Msg::EraseText),
        };
        let value = if pen.live { value } else { "" };
        let free = pen.live && !q.working && (!self.busy || self.password_can_wait());
        let phone = typed
            .fill()
            .filter(|_| self.phone_enrolled && self.has_encrypted_folders());
        let mut input = text_input(typed.name(), value)
            .size(14)
            .secure(typed != Typed::Word)
            .line_height(iced::widget::text::LineHeight::Absolute(20.into()))
            .padding(pad(11., if phone.is_some() { 122. } else { 14. }, 11., 14.))
            .style(move |theme: &Theme, status| {
                let mut style = entry_paint(k)(theme, status);
                if let Background::Color(c) = style.background {
                    style.background = faded(c, left).into();
                }
                style.border.radius = 12.into();
                style.border.width = style.border.width.max(1.);
                style.border.color = faded(style.border.color, left);
                style.placeholder = faded(style.placeholder, left);
                style.value = faded(style.value, left);
                style
            });
        if matches!(typed, Typed::Password | Typed::Current) {
            input = input.id(crate::app::update::PASS_FIELD);
        }
        if free {
            input = input
                .on_input(send)
                .on_submit_maybe(q.yes.as_ref().and_then(|yes| yes.msg.clone()));
        }
        let Some(fill) = phone else {
            return input.into();
        };
        let p = pen.part();
        let ready = free && !self.busy;
        let ink = faded(p.text, if ready { 1. } else { 0.4 });
        let ask = button(
            row![
                small_sign(Sign::Phone, 17, ink),
                text("Use phone").size(13).font(ui_font(Weight::Semibold)),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .on_press_maybe(ready.then_some(Msg::PhoneUse(fill)))
        .height(32)
        .padding(pad(5., 11., 5., 7.))
        .style(move |theme: &Theme, status| {
            let mut style = button_paint(k, Btn::Push)(theme, status);
            if let Some(Background::Color(c)) = style.background {
                style.background = Some(faded(c, left).into());
            }
            style.text_color = ink;
            style.border.width = 0.;
            style.border.radius = 9.into();
            style
        });
        Stack::new()
            .push(input)
            .push(
                container(ask)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(Horizontal::Right)
                    .align_y(Alignment::Center)
                    .padding([0, 5]),
            )
            .into()
    }

    fn ask_buttons<'a>(&self, pen: &Pen, q: &Question) -> El<'a> {
        let link = match (&q.link, !q.has_more()) {
            (Some(link), _) => Some(pen.link(&link.name, link.msg.clone())),
            (None, false) => Some(pen.link(
                if self.ask.more {
                    "Show less"
                } else {
                    q.more_name
                },
                Some(Msg::Ask(AskMsg::More)),
            )),
            (None, true) => None,
        };
        let mut buttons = Row::new().spacing(8).align_y(Alignment::Center);
        let solid = if q.red {
            Btn::Destructive
        } else {
            Btn::Primary
        };
        // A link and three buttons only just fit: with the widest letters,
        // there's less room around their names.
        let full = link.is_some() && q.mid.is_some();
        let side = if full && choose_fonts() == "DejaVu Sans" {
            9
        } else {
            13
        };
        for (choice, other, kind) in [
            (&q.no, None, Btn::Push),
            (&q.mid, q.mid_else, Btn::Push),
            (&q.yes, None, solid),
        ] {
            if let Some(choice) = choice {
                buttons = buttons.push(pen.button(kind, choice, other, side));
            }
        }
        match link {
            Some(link) => row![link, fill_w(), buttons]
                .align_y(Alignment::Center)
                .into(),
            None => container(buttons).center_x(Length::Fill).into(),
        }
    }

    /// The question that just closed, on its way out: after a green tick if
    /// it worked, its words go, then its panel, as the page behind comes
    /// back into focus. A click sends it off at once.
    pub(in crate::app::view) fn ask_leaving(&self, k: Colors) -> Option<El<'_>> {
        let gone: &Gone = self.ask.gone.as_ref()?;
        let left = gone.left(Instant::now());
        // With a tick, new words come in where the old ones were.
        let words = if gone.worked { come(gone.at, 0.3) } else { 1. };
        let pen = Pen {
            k,
            left,
            words: words * left.powi(3),
            parts: left.powi(3)
                * if gone.worked {
                    1. - 0.65 * come(gone.at, 0.3)
                } else {
                    1.
                },
            live: false,
        };
        let from = gone.worked.then_some(gone.from);
        let at = if gone.worked {
            gone.at
        } else {
            // Its sign was in focus already: it stays so.
            gone.at - std::time::Duration::from_secs(5)
        };
        let burst = gone.worked.then(|| gone.at.elapsed().as_secs_f32());
        let body = self.ask_draw(&pen, &gone.was, at, from, burst);
        // As it was while open: one taller than the window isn't squeezed,
        // and stays scrolled where it was (iced keeps that by its place).
        // One that worked starts again from its top, where its tick is.
        let body = scrollable(body)
            .direction(slim())
            .style(rail(k.faded(left)));
        let body: El = if gone.worked {
            Column::new().push(body).into()
        } else {
            body.into()
        };
        Some(self.leaving_panel(k, left, WIDTH, body))
    }
}
