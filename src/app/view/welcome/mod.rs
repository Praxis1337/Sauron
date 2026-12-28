//! The tours: the warm washes, and on them either the intro (Sauron's story
//! step by step: beta, community, the tools, what's coming, the closing
//! notice) or What's new after a big update; and the blur they leave
//! through. The canvas pictures they show are in [`demo`], the island in
//! [`island`].

mod demo;
mod island;

use super::super::{
    welcome::{self, Step},
    App, Msg,
};
use super::{widgets::*, El, WINDOW_RADIUS};
use crate::{
    icons::{icon, Icon},
    layers::clean_canvas,
    theme::{bar_paint, fill, pad, ui_font},
};
use demo::{IdeaGlyph, ToolDemo};
use iced::{
    alignment,
    font::Weight,
    widget::{
        button, canvas, column, container, image, progress_bar, row, text, Column, Row, Space,
    },
    Alignment, Color, Length, Theme,
};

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

/// The words beside a panel's picture: small capitals, a title, a line.
fn words(step: Step) -> [&'static str; 3] {
    match step {
        Step::NewIsland => [
            "THE ISLAND",
            "Meet the island.",
            "The time and your hours, in the top bar. Click it for your month.",
        ],
        Step::NewMessages => [
            "IN THE ISLAND",
            "Messages and music, right there.",
            "Notifications now come out of the island instead of GNOME. Your music pauses by itself during calls.",
        ],
        Step::NewAttendo => [
            "LOG TIME",
            "Your week, as Attendo counts it.",
            "Sign in to Attendo. Sauron then follows your counted days and your goal.",
        ],
        Step::Island => [
            "ISLAND",
            "It all happens up here.",
            "The time, your messages and your music, in the top bar. Click it for your month.",
        ],
        Step::LogTime => [
            "LOG TIME",
            "Know your log time.",
            "Counted on your post; locked time never counts. Sign in to Attendo to follow your counted days.",
        ],
        Step::Share => [
            "CLUSTER SHARE",
            "Send files straight to another post.",
            "Files, folders and text across the campus network. Encrypted, no cloud.",
        ],
        Step::Monitor => [
            "MONITOR",
            "Know what touches your session.",
            "A heads-up when your screen, mic or camera is used, or someone connects remotely.",
        ],
        Step::Vault => [
            "VAULT",
            "Lock your folders and browser.",
            "Encrypted with gocryptfs. Unlock with your password, your phone or your face.",
        ],
        Step::Beta | Step::Community | Step::Coming | Step::Notice => ["", "", ""],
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
            button(
                text("Skip")
                    .size(13)
                    .font(ui_font(Weight::Medium))
                    .color(rgba(INTRO_KICK, chrome)),
            )
            .padding([6, 8])
            .on_press_maybe(can_act.then_some(Msg::WelcomeDone))
            .style(|_: &Theme, _| button::Style::default())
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
    /// Each line fades and rises into place a moment after the one above.
    fn intro_step(
        &self,
        w: &welcome::Welcome,
        step: Step,
        lt: f32,
        alpha: f32,
        first: bool,
    ) -> El<'_> {
        let serif = crate::theme::serif_font();
        let sans = ui_font(Weight::Medium);
        let rise = |delay: f32, dur: f32| ease_out((lt - delay) / dur);
        let line = |content: El<'static>, p: f32| -> El<'static> {
            container(content)
                .padding(pad((1. - p) * 16., 0., 0., 0.))
                .into()
        };
        let col = move |c: (u8, u8, u8), p: f32| rgba(c, p * alpha);
        let narrow = self.window_size.width < 900.;
        let centred = |items: Vec<El<'static>>| -> El<'static> {
            container(
                Column::with_children(items)
                    .spacing(16)
                    .align_x(Alignment::Center)
                    .max_width(820),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .into()
        };
        let para = |s: &'static str, size: f32, p: f32| -> El<'static> {
            line(
                text(s)
                    .size(size)
                    .font(sans)
                    .line_height(1.5)
                    .align_x(alignment::Horizontal::Center)
                    .color(col(INTRO_SUB, p))
                    .into(),
                p,
            )
        };
        match step {
            Step::Beta => {
                let (a, b, c) = if first {
                    (rise(0.5, 0.9), rise(0.8, 1.2), rise(1.8, 0.9))
                } else {
                    (rise(0.05, 0.9), rise(0.15, 0.9), rise(0.5, 0.9))
                };
                let version = sauron::updates::installed().to_uppercase();
                let pill = container(
                    text(version)
                        .size(12)
                        .font(ui_font(Weight::Semibold))
                        .color(col(INTRO_PEACH, a)),
                )
                .padding([6, 14])
                .style(move |_: &Theme| container::Style {
                    background: Some(Color::from_rgba(1., 1., 1., 0.06 * a * alpha).into()),
                    border: iced::Border {
                        color: rgba(INTRO_PEACH, 0.35 * a * alpha),
                        width: 1.,
                        radius: 999.into(),
                    },
                    ..Default::default()
                });
                centred(vec![
                    line(pill.into(), a),
                    line(
                        text("Welcome to Sauron.")
                            .size(if narrow { 60. } else { 76. })
                            .font(serif)
                            .color(col(INTRO_TEXT, b))
                            .into(),
                        b,
                    ),
                    para(
                        "One app for your post at 1337 Rabat, made by its students.",
                        19.,
                        c,
                    ),
                ])
            }
            Step::Community => {
                let (a, b, c) = (rise(0.1, 0.9), rise(0.25, 1.0), rise(0.9, 0.9));
                centred(vec![
                    line(
                        text("FROM 1337 RABAT · TO 1337 RABAT")
                            .size(13)
                            .font(ui_font(Weight::Semibold))
                            .color(col(INTRO_KICK, a))
                            .into(),
                        a,
                    ),
                    line(
                        text("Built by the community,\nfor the community.")
                            .size(if narrow { 44. } else { 54. })
                            .font(serif)
                            .line_height(1.1)
                            .align_x(alignment::Horizontal::Center)
                            .color(col(INTRO_TEXT, b))
                            .into(),
                        b,
                    ),
                    container(para(
                        "Made by PRAXIS Club. Every feature in Sauron started with someone on the cluster asking for it.",
                        18.,
                        c,
                    ))
                    .max_width(620)
                    .into(),
                ])
            }
            Step::Coming => {
                // What's coming next: a few ideas, and room for yours.
                const TODAY: [&str; 8] = [
                    "Log time", "Island", "Focus", "Notes", "Share", "Monitor", "Vault", "Eyes",
                ];
                // (name, stage, what it is, glyph, colour)
                type Idea = (&'static str, &'static str, &'static str, u8, (u8, u8, u8));
                const IDEAS: [Idea; 2] = [
                    (
                        "Team projects",
                        "EXPLORING",
                        "Split one big project into smaller ones on a kanban board, with tips on tackling big projects and keeping everything organized.",
                        0,
                        (0x8f, 0xb0, 0xff),
                    ),
                    (
                        "Prayer & time planner",
                        "PLANNED",
                        "Prayer times built into your day, with gentle reminders and your work planned around them.",
                        1,
                        (0x8f, 0xd1, 0x9c),
                    ),
                ];
                let (a, b, c) = (rise(0., 0.7), rise(0.15, 0.7), rise(0.3, 0.7));
                let mut chips = Row::new().spacing(8);
                for name in TODAY {
                    chips = chips.push(
                        container(
                            row![
                                container(Space::new().width(6).height(6))
                                    .style(fill(col((0x8f, 0xd1, 0x9c), c), 3.)),
                                text(name)
                                    .size(13)
                                    .font(sans)
                                    .color(col((0xe9, 0xe2, 0xd6), c)),
                            ]
                            .spacing(7)
                            .align_y(Alignment::Center),
                        )
                        .padding([6, 12])
                        .style(move |_: &Theme| container::Style {
                            background: Some(Color::from_rgba(1., 1., 1., 0.07 * c * alpha).into()),
                            border: iced::Border {
                                color: Color::from_rgba(1., 1., 1., 0.12 * c * alpha),
                                width: 1.,
                                radius: 999.into(),
                            },
                            ..Default::default()
                        }),
                    );
                }
                let words = column![
                    text("MORE ON THE WAY")
                        .size(13)
                        .font(ui_font(Weight::Semibold))
                        .color(col(INTRO_ACCENT, 1.)),
                    line(
                        text("This is just the start.")
                            .size(if narrow { 34. } else { 42. })
                            .font(serif)
                            .line_height(1.1)
                            .color(col(INTRO_TEXT, a))
                            .into(),
                        a,
                    ),
                    line(
                        text("Sauron is in beta and keeps growing. Here's some of what we're thinking about next, and room for your ideas.")
                            .size(15)
                            .font(sans)
                            .line_height(1.5)
                            .color(col(INTRO_SUB, b))
                            .into(),
                        b,
                    ),
                    line(
                        column![
                            text("IN SAURON TODAY")
                                .size(11)
                                .font(ui_font(Weight::Semibold))
                                .color(col(INTRO_KICK, c)),
                            chips.wrap().vertical_spacing(8),
                        ]
                        .spacing(10)
                        .into(),
                        c,
                    ),
                ]
                .spacing(14)
                .max_width(if narrow { 320 } else { 420 });

                let card = |content: El<'static>, p: f32, dashed: bool| -> El<'static> {
                    line(
                        container(content)
                            .padding([14, 16])
                            .width(Length::Fill)
                            .style(move |_: &Theme| container::Style {
                                background: Some(
                                    Color::from_rgba(
                                        1.,
                                        1.,
                                        1.,
                                        if dashed { 0.03 } else { 0.06 } * p * alpha,
                                    )
                                    .into(),
                                ),
                                border: iced::Border {
                                    color: Color::from_rgba(
                                        1.,
                                        1.,
                                        1.,
                                        if dashed { 0.2 } else { 0.12 } * p * alpha,
                                    ),
                                    width: 1.,
                                    radius: 16.into(),
                                },
                                ..Default::default()
                            })
                            .into(),
                        p,
                    )
                };
                let mut ideas = Column::new().spacing(12);
                for (i, (name, stage, what, glyph, tone)) in IDEAS.into_iter().enumerate() {
                    let p = rise(0.3 + 0.12 * i as f32, 0.7);
                    let planned = stage == "PLANNED";
                    let pill_tone = if planned {
                        (0x9e, 0xd8, 0xa9)
                    } else {
                        (0xec, 0xc9, 0x8a)
                    };
                    let tile = container(clean_canvas(
                        canvas::Canvas::new(IdeaGlyph {
                            kind: glyph,
                            color: col(tone, p),
                        })
                        .width(22)
                        .height(22),
                    ))
                    .width(42)
                    .height(42)
                    .align_x(alignment::Horizontal::Center)
                    .align_y(alignment::Vertical::Center)
                    .style(fill(col(tone, 0.14 * p), 13.));
                    let pill = container(
                        text(stage)
                            .size(10)
                            .font(ui_font(Weight::Semibold))
                            .color(col(pill_tone, p)),
                    )
                    .padding([3, 7])
                    .style(fill(col(pill_tone, 0.14 * p), 999.));
                    ideas = ideas.push(card(
                        row![
                            tile,
                            column![
                                row![
                                    text(name)
                                        .size(15)
                                        .font(ui_font(Weight::Semibold))
                                        .color(col(INTRO_TEXT, p)),
                                    pill,
                                ]
                                .spacing(8)
                                .align_y(Alignment::Center),
                                text(what)
                                    .size(13)
                                    .font(sans)
                                    .line_height(1.45)
                                    .color(col(INTRO_SUB, p)),
                            ]
                            .spacing(4)
                            .width(Length::Fill),
                        ]
                        .spacing(14)
                        .into(),
                        p,
                        false,
                    ));
                }
                let p = rise(0.7, 0.7);
                let yours = text("Your idea here")
                    .size(15)
                    .font(ui_font(Weight::Semibold))
                    .color(col(INTRO_TEXT, p));
                let suggest = intro_ghost(
                    "Suggest a feature",
                    p * alpha,
                    (p > 0.5).then_some(Msg::OpenUrl(super::super::DISCORD_INVITE)),
                );
                let yours = if narrow {
                    // No room for more beside the button.
                    row![container(yours).width(Length::Fill), suggest]
                } else {
                    row![
                        container(icon(Icon::Plus, 18).color(col(INTRO_ACCENT, p)))
                            .width(42)
                            .height(42)
                            .align_x(alignment::Horizontal::Center)
                            .align_y(alignment::Vertical::Center)
                            .style(fill(col(INTRO_ACCENT, 0.14 * p), 13.)),
                        column![
                            yours,
                            text("What would help your days at the post? Tell us on the PRAXIS Discord.")
                                .size(13)
                                .font(sans)
                                .color(col(INTRO_SUB, p)),
                        ]
                        .spacing(3)
                        .width(Length::Fill),
                        suggest,
                    ]
                };
                ideas = ideas.push(card(
                    yours.spacing(14).align_y(Alignment::Center).into(),
                    p,
                    true,
                ));
                ideas = ideas.push(
                    text("Ideas, not promises: what we build next depends on what you tell us.")
                        .size(12)
                        .color(col((0x9d, 0x92, 0x85), p)),
                );
                container(
                    row![
                        words,
                        container(ideas).width(if narrow { 380 } else { 480 })
                    ]
                    .spacing(if narrow { 32 } else { 56 })
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .into()
            }
            Step::Notice => {
                let (a, b, c) = (rise(0.2, 1.1), rise(0.9, 0.9), rise(1.4, 0.9));
                let can = c > 0.5;
                let agreed = w.agreed;
                // The notice: Get started waits until it is ticked.
                let tick_box = container(if agreed {
                    El::from(icon(Icon::Check, 12).color(rgba(INTRO_INK, c * alpha)))
                } else {
                    Space::new().width(12).height(12).into()
                })
                .width(18)
                .height(18)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(move |_: &Theme| container::Style {
                    background: agreed.then(|| col(INTRO_PEACH, c).into()),
                    border: iced::Border {
                        color: col(INTRO_PEACH, if agreed { c } else { 0.55 * c }),
                        width: 1.5,
                        radius: 4.into(),
                    },
                    ..Default::default()
                });
                let tick = button(
                    row![
                        tick_box,
                        text("I understand, and I use Sauron as it is, at my own responsibility.")
                            .size(14)
                            .font(ui_font(Weight::Medium))
                            .color(col(INTRO_TEXT, c)),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .padding(pad(4., 0., 0., 0.))
                .on_press_maybe(can.then_some(Msg::WelcomeAgree))
                .style(|_: &Theme, _| button::Style::default());
                let notice = container(
                    column![
                        row![
                            icon(Icon::AlertTriangle, 16).color(col((0xe3, 0xb4, 0x7a), c)),
                            text("Before you start")
                                .size(13)
                                .font(ui_font(Weight::Semibold))
                                .color(col(INTRO_PEACH, c)),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                        text(
                            "Sauron is an application with tools the community requested. Some of those tools need to be used carefully. For example, the Vault encrypts the data you choose using gocryptfs: if you lose your password, we won't be able to help you. So you are using the application on your own responsibility. If you have questions, you can ask the team or check the source code."
                        )
                        .size(14)
                        .line_height(1.5)
                        .font(sans)
                        .color(col((0xd6, 0xcc, 0xbe), c)),
                        tick,
                    ]
                    .spacing(10),
                )
                .padding([16, 18])
                .max_width(620)
                // The island's glass, as popups have.
                .style(move |_: &Theme| container::Style {
                    background: Some(Color::from_rgba8(31, 27, 25, 0.62 * c * alpha).into()),
                    border: iced::Border {
                        color: Color::from_rgba(1., 1., 1., 0.13 * c * alpha),
                        width: 1.,
                        radius: 16.into(),
                    },
                    ..Default::default()
                });
                let buttons = row![
                    intro_primary(
                        "Get started",
                        false,
                        c * alpha * if agreed { 1. } else { 0.4 },
                        (can && agreed).then_some(Msg::WelcomeDone)
                    ),
                    intro_ghost(
                        "Request a feature",
                        c * alpha,
                        can.then_some(Msg::OpenUrl(super::super::DISCORD_INVITE)),
                    ),
                ]
                .spacing(12);
                centred(vec![
                    line(
                        text("You shape what's next.")
                            .size(if narrow { 52. } else { 66. })
                            .font(serif)
                            .color(col(INTRO_TEXT, a))
                            .into(),
                        a,
                    ),
                    container(para(
                        "Tell us about a tool you need. If the community wants it, PRAXIS will build it.",
                        18.,
                        b,
                    ))
                    .max_width(680)
                    .into(),
                    container(line(notice.into(), c))
                        .padding(pad(6., 0., 0., 0.))
                        .into(),
                    container(line(buttons.into(), c))
                        .padding(pad(6., 0., 0., 0.))
                        .into(),
                    text(if agreed {
                        ""
                    } else {
                        "Tick the box above to get started."
                    })
                    .size(12)
                    .color(col((0xa3, 0x9a, 0x8d), c))
                    .into(),
                ])
            }
            _ => self.intro_panel(w, step, lt, alpha),
        }
    }
}

impl App {
    /// A step of the panel the tools share: words on the left, and what
    /// they're about on the right (the island itself, or a little picture).
    fn intro_panel(&self, w: &welcome::Welcome, step: Step, lt: f32, alpha: f32) -> El<'_> {
        let rise = |delay: f32, dur: f32| ease_out((lt - delay) / dur);
        let col = move |c: (u8, u8, u8), p: f32| rgba(c, p * alpha);
        let line = |content: El<'static>, p: f32| -> El<'static> {
            container(content)
                .padding(pad((1. - p) * 16., 0., 0., 0.))
                .into()
        };
        let narrow = self.window_size.width < 900.;
        let [kicker, title, sub] = words(step);
        let (a, b, c) = (rise(0., 0.7), rise(0.15, 0.7), rise(0.05, 0.6));
        let mut said = column![
            text(kicker)
                .size(13)
                .font(ui_font(Weight::Semibold))
                .color(col(INTRO_ACCENT, 1.)),
            line(
                text(title)
                    .size(if narrow { 34. } else { 42. })
                    .font(crate::theme::serif_font())
                    .line_height(1.1)
                    .color(col(INTRO_TEXT, a))
                    .into(),
                a,
            ),
            line(
                text(sub)
                    .size(15)
                    .font(ui_font(Weight::Medium))
                    .line_height(1.5)
                    .color(col(INTRO_SUB, b))
                    .into(),
                b,
            ),
        ]
        .spacing(14)
        .max_width(if narrow { 320 } else { 400 });
        if step.is_tool() {
            // Where this one is among the tools.
            let mut dots = Row::new().spacing(8).align_y(Alignment::Center);
            for tool in w.steps.iter().filter(|s| s.is_tool()) {
                let on = *tool == step;
                let tone = if on {
                    col(INTRO_ACCENT, 1.)
                } else {
                    Color::from_rgba(1., 1., 1., 0.25 * alpha)
                };
                dots = dots.push(
                    container(Space::new().width(if on { 26 } else { 6 }).height(6))
                        .style(fill(tone, 3.)),
                );
            }
            said = said.push(container(dots).padding(pad(8., 0., 0., 0.)));
        } else if matches!(step, Step::NewIsland | Step::NewMessages) {
            let can = w.leaving.is_none() && b * alpha > 0.5;
            let settings = intro_ghost(
                "Island settings",
                b * alpha,
                can.then_some(Msg::WelcomeIsland),
            );
            said = said.push(container(settings).padding(pad(6., 0., 0., 0.)));
        }
        let tool = match step {
            Step::Share => Some(1),
            Step::Monitor => Some(2),
            Step::Vault => Some(3),
            // Without the island, the week filling in.
            Step::LogTime | Step::NewAttendo if !w.island => Some(0),
            _ => None,
        };
        let shown: El<'_> = match tool {
            Some(tool) => {
                let (dw, dh) = if narrow { (300., 230.) } else { (380., 290.) };
                let demo = clean_canvas(
                    canvas::Canvas::new(ToolDemo {
                        tool,
                        lt,
                        alpha: c * alpha,
                    })
                    .width(Length::Fixed(dw))
                    .height(Length::Fixed(dh)),
                );
                container(demo)
                    .padding(pad((1. - c) * 16., 0., 0., 0.))
                    .into()
            }
            None => self.intro_island(step, lt, alpha),
        };
        container(
            row![said, shown]
                .spacing(if narrow { 32 } else { 56 })
                .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(alignment::Horizontal::Center)
        .align_y(alignment::Vertical::Center)
        .into()
    }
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
                if status == button::Status::Hovered {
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
            .font(ui_font(Weight::Medium))
            .color(rgba(INTRO_TEXT, a)),
    )
    .padding([11, 22])
    .on_press_maybe(msg)
    .style(move |_: &Theme, status| {
        let hover = status == button::Status::Hovered;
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
