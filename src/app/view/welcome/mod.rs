//! The tours: the warm washes, and on them either the intro (Sauron's story
//! step by step: beta, community, the tools, what's coming, the closing
//! notice) or What's new after a big update; and the blur they leave
//! through. The steps that fill the window are in [`steps`], the ones with a
//! picture beside their words in [`panel`]; the canvas pictures are in
//! [`demo`], the island in [`island`].

mod demo;
mod island;
mod panel;
mod steps;

use super::super::{
    welcome::{self, Step},
    App, Msg,
};
use super::{widgets::*, El, WINDOW_RADIUS};
use crate::{
    icons::{icon, Icon},
    theme::{bar_paint, pad, ui_font},
};
use iced::{
    font::Weight,
    widget::{button, column, container, image, progress_bar, row, text, Row, Space},
    Alignment, Color, Length, Theme,
};
use steps::{beta_step, coming_step, community_step, notice_step};

/// The intro's colours: headings, body text, small capitals, the accent,
/// the version pill's peach, and the dark ink on light buttons.
const INTRO_TEXT: (u8, u8, u8) = (245, 240, 230);
const INTRO_SUB: (u8, u8, u8) = (200, 190, 176);
const INTRO_KICK: (u8, u8, u8) = (190, 172, 150);
const INTRO_ACCENT: (u8, u8, u8) = (0xe8, 0x96, 0x7a);
const INTRO_PEACH: (u8, u8, u8) = (240, 217, 196);
const INTRO_INK: (u8, u8, u8) = (0x22, 0x21, 0x1f);

/// What the counter calls each step.
fn name(step: Step) -> &'static str {
    match step {
        Step::Beta | Step::Notice => "Welcome",
        Step::Community => "The community",
        Step::Island | Step::NewIsland => "Island",
        Step::LogTime | Step::NewAttendo => "Log time",
        Step::Share => "Cluster Share",
        Step::Monitor => "Monitor",
        Step::Vault => "Vault",
        Step::Coming => "More on the way",
        Step::NewMessages => "Messages and music",
    }
}

/// "0.8.0 BETA" for version "0.8.0-beta", "0.8.0 DEV" for "0.8.0-dev.118".
fn release(version: &str) -> String {
    let (number, channel) = version.split_once('-').unwrap_or((version, ""));
    let channel = channel.split('.').next().unwrap_or("");
    format!("{number} {}", channel.to_uppercase())
        .trim_end()
        .to_owned()
}

/// One of the intro's colours at opacity `a`.
fn rgba(c: (u8, u8, u8), a: f32) -> Color {
    Color::from_rgba8(c.0, c.1, c.2, a)
}

/// What every step is drawn with: the seconds since it appeared, its opacity,
/// and whether the window is narrow. Each line of a step fades and rises into
/// place a moment after the one above.
#[derive(Clone, Copy)]
struct Pen {
    lt: f32,
    alpha: f32,
    narrow: bool,
}

impl Pen {
    /// How far something has arrived (0 to 1), when it starts `delay` seconds
    /// in and takes `dur`.
    fn rise(self, delay: f32, dur: f32) -> f32 {
        ease_out((self.lt - delay) / dur)
    }

    /// One of the intro's colours, on something `p` of the way into place.
    fn colour(self, c: (u8, u8, u8), p: f32) -> Color {
        rgba(c, p * self.alpha)
    }
}

/// `content`, `p` of the way into place: it rises the last few pixels.
fn line(content: El<'static>, p: f32) -> El<'static> {
    container(content)
        .padding(pad((1. - p) * 16., 0., 0., 0.))
        .into()
}

impl App {
    /// The welcome screen leaving: its snapshot melts into a blurred copy
    /// while everything fades away and drifts slightly closer.
    pub(super) fn welcome_blur<'a>(
        &self,
        w: &welcome::Welcome,
        (sharp, soft): &(iced::widget::image::Handle, iced::widget::image::Handle),
    ) -> El<'a> {
        let t = w
            .leaving
            .map_or(0., |at| at.elapsed().as_secs_f32() / welcome::LEAVE);
        // Blurs quickly, then fades.
        let blur = ease_out(t / 0.45);
        let gone = ease_out((t - 0.15) / 0.85);
        let zoom = 1. + 0.04 * ease_out(t);
        let layer = |handle: &iced::widget::image::Handle, opacity: f32| -> El<'a> {
            image(handle.clone())
                .width(Length::Fill)
                .height(Length::Fill)
                .content_fit(iced::ContentFit::Fill)
                .opacity(opacity)
                .scale(zoom)
                .into()
        };
        iced::widget::Stack::new()
            .push(layer(soft, 1. - gone))
            .push(layer(sharp, (1. - blur) * (1. - gone)))
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    /// A tour: warm washes drifting in, then its steps. It only moves on
    /// when the person presses Next. The intro ends on its notice, which
    /// Skip leads to; What's new closes from any step.
    pub(super) fn welcome_view(&self, w: &welcome::Welcome) -> El<'_> {
        // Reduce motion: everything already in place, on a still picture.
        let calm = self.calm();
        let t = if calm {
            3.
        } else {
            w.start.elapsed().as_secs_f32()
        };
        let lt = if calm {
            10.
        } else {
            w.step_at.elapsed().as_secs_f32()
        };
        let appear = ease_out(t / welcome::ARRIVE);
        let leave = w.leaving.map_or(0., |at| {
            ease_out(at.elapsed().as_secs_f32() / welcome::LEAVE)
        });
        let shown = appear * (1. - leave);
        let picture = image(if calm {
            welcome::still()
        } else {
            welcome::frame(t)
        })
        .content_fit(iced::ContentFit::Cover)
        .width(Length::Fill)
        .height(Length::Fill)
        .opacity(shown)
        // Settles from slightly zoomed in; drifts on a little as it leaves.
        .scale(1.06 - 0.06 * appear + 0.03 * leave)
        .border_radius(WINDOW_RADIUS);

        let first = w.step == 0 && w.prev.is_none();
        // The words left were all in place; a picture goes on moving.
        let left = match w.prev {
            Some(prev) if w.at(prev).on_panel() => w.prev_lt + lt,
            _ => 10.,
        };
        // Steps drawn the same way: the tools share one panel.
        let panel = |s: u8| (!w.at(s).on_panel()).then_some(s);
        let (pn, ppn) = (panel(w.step), w.prev.map(panel));
        // The step on screen fades in, the one just left fades out; moving
        // between tools keeps their panel up and only swaps what's in it.
        let current_alpha = if ppn == Some(pn) {
            1.
        } else {
            ease_out(lt / 0.45)
        };
        let mut stage = iced::widget::Stack::new()
            .width(Length::Fill)
            .height(Length::Fill);
        if let Some(prev) = w.prev.filter(|_| ppn != Some(pn) && lt < 0.4) {
            let out = (1. - ease_out(lt / 0.35)) * shown;
            stage = stage.push(self.intro_step(w, w.at(prev), left, out, false));
        }
        stage = stage.push(self.intro_step(w, w.at(w.step), lt, current_alpha * shown, first));

        // Top: the name, how far along the story is, and Skip.
        let chrome = ease_out((t - 0.3) / 0.8) * shown;
        let mut progress = Row::new().spacing(6).width(Length::Fill);
        // One part per step the counter below names ("1 of 8"); the closing
        // step has no counter, and every part is full by then.
        for c in 0..w.counted() {
            let filled = if c <= w.step { 1. } else { 0. };
            progress = progress.push(
                progress_bar(0.0..=1.0, filled)
                    .girth(3)
                    .length(Length::Fill)
                    .style(bar_paint(
                        Color::from_rgba(1., 1., 1., 0.14 * chrome),
                        rgba(INTRO_PEACH, chrome),
                    )),
            );
        }
        let can_act = w.leaving.is_none();
        let last = w.step >= w.last();
        let skip: El<'_> = if w.news || !last {
            button(text("Skip").size(13).font(ui_font(Weight::Semibold)))
                .padding([6, 8])
                .on_press_maybe(can_act.then_some(Msg::WelcomeDone))
                .style(move |_: &Theme, status| {
                    let ink = if pointed(status) {
                        INTRO_TEXT
                    } else {
                        INTRO_KICK
                    };
                    button::Style {
                        text_color: rgba(ink, chrome),
                        ..Default::default()
                    }
                })
                .into()
        } else {
            Space::new().width(40).into()
        };
        let top = row![
            text(if w.news {
                let version = release(sauron::updates::installed());
                format!("WHAT'S NEW · {version}")
            } else {
                "SAURON · BY PRAXIS CLUB".to_owned()
            })
            .size(12)
            .font(ui_font(Weight::Semibold))
            .color(rgba(INTRO_KICK, chrome)),
            progress,
            skip,
        ]
        .spacing(18)
        .align_y(Alignment::Center);

        // Bottom: where you are, Back and Next. The last step has its own
        // buttons instead.
        let nav: El<'_> = if w.news || !last {
            let nav_in = if first && !w.news {
                ease_out((t - 2.2) / 0.6)
            } else {
                ease_out((lt - 0.5) / 0.6)
            } * shown;
            let (next_label, next) = match w.at(w.step) {
                _ if w.news && last => ("Done", Msg::WelcomeDone),
                Step::Beta => ("Let's go", Msg::WelcomeNext),
                Step::Coming => ("One more thing", Msg::WelcomeNext),
                _ => ("Next", Msg::WelcomeNext),
            };
            let mut nav = row![
                text(format!(
                    "{} of {} · {}",
                    w.step + 1,
                    w.counted(),
                    name(w.at(w.step))
                ))
                .size(13)
                .color(rgba(INTRO_KICK, nav_in)),
                Space::new().width(Length::Fill),
            ]
            .spacing(12)
            .align_y(Alignment::Center);
            if w.step > 0 {
                nav = nav.push(intro_ghost(
                    "Back",
                    nav_in,
                    (can_act && nav_in > 0.5).then_some(Msg::WelcomeBack),
                ));
            }
            nav.push(intro_primary(
                next_label,
                !(w.news && last),
                nav_in,
                (can_act && nav_in > 0.5).then_some(next),
            ))
            .into()
        } else {
            Space::new().height(44).into()
        };

        iced::widget::Stack::new()
            .push(picture)
            .push(
                column![
                    top,
                    container(stage).width(Length::Fill).height(Length::Fill),
                    nav,
                ]
                .padding(pad(26., 40., 30., 40.))
                .width(Length::Fill)
                .height(Length::Fill),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    /// One step of the intro at `alpha`, `lt` seconds after it appeared.
    fn intro_step(
        &self,
        w: &welcome::Welcome,
        step: Step,
        lt: f32,
        alpha: f32,
        first: bool,
    ) -> El<'_> {
        let pen = Pen {
            lt,
            alpha,
            narrow: self.window_size.width < 900.,
        };
        match step {
            Step::Beta => beta_step(pen, first),
            Step::Community => community_step(pen),
            Step::Coming => coming_step(pen),
            Step::Notice => notice_step(pen, w.agreed),
            // The ones `Step::on_panel` names.
            Step::Island
            | Step::LogTime
            | Step::Share
            | Step::Monitor
            | Step::Vault
            | Step::NewIsland
            | Step::NewMessages
            | Step::NewAttendo => self.intro_panel(w, step, pen),
        }
    }
}

/// Whether a button is under the pointer, held down or not.
fn pointed(status: button::Status) -> bool {
    matches!(status, button::Status::Hovered | button::Status::Pressed)
}

/// The intro's solid warm-white pill button, with an arrow when it moves on.
fn intro_primary(label: &'static str, arrow: bool, a: f32, msg: Option<Msg>) -> El<'static> {
    let dark = rgba(INTRO_INK, a);
    let mut content = Row::new().spacing(8).align_y(Alignment::Center).push(
        text(label)
            .size(14)
            .font(ui_font(Weight::Semibold))
            .color(dark),
    );
    if arrow {
        content = content.push(icon(Icon::ChevronRight, 14).color(dark));
    }
    button(content)
        .padding([12, 24])
        .on_press_maybe(msg)
        .style(move |_: &Theme, status| button::Style {
            background: Some(
                if pointed(status) {
                    Color::from_rgba(1., 1., 1., a)
                } else {
                    rgba(INTRO_TEXT, a)
                }
                .into(),
            ),
            border: iced::Border {
                radius: 999.into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .into()
}

/// The intro's see-through outlined pill button.
fn intro_ghost(label: &'static str, a: f32, msg: Option<Msg>) -> El<'static> {
    button(
        text(label)
            .size(14)
            .font(ui_font(Weight::Semibold))
            .color(rgba(INTRO_TEXT, a)),
    )
    .padding([12, 24])
    .on_press_maybe(msg)
    .style(move |_: &Theme, status| {
        let hover = pointed(status);
        button::Style {
            background: Some(
                Color::from_rgba(1., 1., 1., if hover { 0.12 } else { 0.06 } * a).into(),
            ),
            border: iced::Border {
                color: Color::from_rgba(1., 1., 1., if hover { 0.35 } else { 0.22 } * a),
                width: 1.,
                radius: 999.into(),
            },
            ..Default::default()
        }
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::release;

    #[test]
    fn the_release_is_said_without_its_build() {
        assert_eq!(release("0.8.0-beta"), "0.8.0 BETA");
        assert_eq!(release("0.8.0-dev.118"), "0.8.0 DEV");
        assert_eq!(release("1.0.0"), "1.0.0");
    }
}
