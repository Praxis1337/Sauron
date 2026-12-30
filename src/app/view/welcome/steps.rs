//! The intro's steps that fill the window: beta, the community, what's coming
//! next, and the closing notice. One function each; the tools' steps are in
//! [`super::panel`].

use super::super::El;
use super::{
    demo::{Idea, IdeaGlyph},
    intro_ghost, intro_primary, line, pointed, rgba, Pen, INTRO_ACCENT, INTRO_INK, INTRO_KICK,
    INTRO_PEACH, INTRO_SUB, INTRO_TEXT,
};
use crate::{
    app::{Msg, DISCORD_INVITE},
    icons::{icon, Icon},
    layers::clean_canvas,
    theme::{fill, pad, serif_font, ui_font},
};
use iced::{
    alignment,
    font::Weight,
    widget::{button, canvas, column, container, row, text, Column, Row, Space},
    Alignment, Color, Length, Theme,
};

/// `items` under each other, in the middle of the window.
fn centred(items: Vec<El<'static>>) -> El<'static> {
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
}

/// A line of body text, `p` (0 to 1) of the way into place.
fn para(pen: Pen, s: &'static str, size: f32, p: f32) -> El<'static> {
    line(
        text(s)
            .size(size)
            .font(ui_font(Weight::Medium))
            .line_height(1.5)
            .align_x(alignment::Horizontal::Center)
            .color(pen.colour(INTRO_SUB, p))
            .into(),
        p,
    )
}

/// Welcome. On the very `first` screen the words wait for the background.
pub(super) fn beta_step(pen: Pen, first: bool) -> El<'static> {
    let (a, b, c) = if first {
        (pen.rise(0.5, 0.9), pen.rise(0.8, 1.2), pen.rise(1.8, 0.9))
    } else {
        (pen.rise(0.05, 0.9), pen.rise(0.15, 0.9), pen.rise(0.5, 0.9))
    };
    let version = sauron::updates::installed().to_uppercase();
    let pill = container(
        text(version)
            .size(12)
            .font(ui_font(Weight::Semibold))
            .color(pen.colour(INTRO_PEACH, a)),
    )
    .padding([6, 14])
    .style(move |_: &Theme| container::Style {
        background: Some(Color::from_rgba(1., 1., 1., 0.06 * a * pen.alpha).into()),
        border: iced::Border {
            color: rgba(INTRO_PEACH, 0.35 * a * pen.alpha),
            width: 1.,
            radius: 999.into(),
        },
        ..Default::default()
    });
    centred(vec![
        line(pill.into(), a),
        line(
            text("Welcome to Sauron.")
                .size(if pen.narrow { 60. } else { 76. })
                .font(serif_font())
                .color(pen.colour(INTRO_TEXT, b))
                .into(),
            b,
        ),
        para(
            pen,
            "One app for your post at 1337 Rabat, made by its students.",
            19.,
            c,
        ),
    ])
}

/// Who Sauron is made by, and for.
pub(super) fn community_step(pen: Pen) -> El<'static> {
    let (a, b, c) = (pen.rise(0.1, 0.9), pen.rise(0.25, 1.0), pen.rise(0.9, 0.9));
    centred(vec![
        line(
            text("FROM 1337 RABAT · TO 1337 RABAT")
                .size(13)
                .font(ui_font(Weight::Semibold))
                .color(pen.colour(INTRO_KICK, a))
                .into(),
            a,
        ),
        line(
            text("Built by the community,\nfor the community.")
                .size(if pen.narrow { 44. } else { 54. })
                .font(serif_font())
                .line_height(1.1)
                .align_x(alignment::Horizontal::Center)
                .color(pen.colour(INTRO_TEXT, b))
                .into(),
            b,
        ),
        container(para(
            pen,
            "Made by PRAXIS Club. Every feature in Sauron started with someone on the cluster asking for it.",
            18.,
            c,
        ))
        .max_width(620)
        .into(),
    ])
}

/// How far an idea has got.
#[derive(Clone, Copy)]
enum Stage {
    Exploring,
    Planned,
}

impl Stage {
    /// Its pill's word and colour.
    fn pill(self) -> (&'static str, (u8, u8, u8)) {
        match self {
            Self::Exploring => ("EXPLORING", (0xec, 0xc9, 0x8a)),
            Self::Planned => ("PLANNED", (0x9e, 0xd8, 0xa9)),
        }
    }
}

/// What's coming next: a few ideas, and room for yours.
pub(super) fn coming_step(pen: Pen) -> El<'static> {
    const TODAY: [&str; 8] = [
        "Log time", "Island", "Focus", "Notes", "Share", "Monitor", "Vault", "Eyes",
    ];
    // (its picture, name, stage, what it is, colour)
    type Card = (Idea, &'static str, Stage, &'static str, (u8, u8, u8));
    const IDEAS: [Card; 2] = [
        (
            Idea::Projects,
            "Team projects",
            Stage::Exploring,
            "Split one big project into smaller ones on a kanban board, with tips on tackling big projects and keeping everything organized.",
            (0x8f, 0xb0, 0xff),
        ),
        (
            Idea::Planner,
            "Prayer & time planner",
            Stage::Planned,
            "Prayer times built into your day, with gentle reminders and your work planned around them.",
            (0x8f, 0xd1, 0x9c),
        ),
    ];
    let (a, b, c) = (pen.rise(0., 0.7), pen.rise(0.15, 0.7), pen.rise(0.3, 0.7));
    let mut chips = Row::new().spacing(8);
    for name in TODAY {
        chips = chips.push(
            container(
                row![
                    container(Space::new().width(6).height(6))
                        .style(fill(pen.colour((0x8f, 0xd1, 0x9c), c), 3.)),
                    text(name)
                        .size(13)
                        .font(ui_font(Weight::Medium))
                        .color(pen.colour((0xe9, 0xe2, 0xd6), c)),
                ]
                .spacing(7)
                .align_y(Alignment::Center),
            )
            .padding([6, 12])
            .style(move |_: &Theme| container::Style {
                background: Some(Color::from_rgba(1., 1., 1., 0.07 * c * pen.alpha).into()),
                border: iced::Border {
                    color: Color::from_rgba(1., 1., 1., 0.12 * c * pen.alpha),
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
            .color(pen.colour(INTRO_ACCENT, 1.)),
        line(
            text("This is just the start.")
                .size(if pen.narrow { 34. } else { 42. })
                .font(serif_font())
                .line_height(1.1)
                .color(pen.colour(INTRO_TEXT, a))
                .into(),
            a,
        ),
        line(
            text("Sauron is in beta and keeps growing. Here's some of what we're thinking about next, and room for your ideas.")
                .size(15)
                .font(ui_font(Weight::Medium))
                .line_height(1.5)
                .color(pen.colour(INTRO_SUB, b))
                .into(),
            b,
        ),
        line(
            column![
                text("IN SAURON TODAY")
                    .size(11)
                    .font(ui_font(Weight::Semibold))
                    .color(pen.colour(INTRO_KICK, c)),
                chips.wrap().vertical_spacing(8),
            ]
            .spacing(10)
            .into(),
            c,
        ),
    ]
    .spacing(14)
    .max_width(if pen.narrow { 320 } else { 420 });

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
                            if dashed { 0.03 } else { 0.06 } * p * pen.alpha,
                        )
                        .into(),
                    ),
                    border: iced::Border {
                        color: Color::from_rgba(
                            1.,
                            1.,
                            1.,
                            if dashed { 0.2 } else { 0.12 } * p * pen.alpha,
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
    for (i, (idea, name, stage, what, tone)) in IDEAS.into_iter().enumerate() {
        let p = pen.rise(0.3 + 0.12 * i as f32, 0.7);
        let (stage, pill_tone) = stage.pill();
        let tile = container(clean_canvas(
            canvas::Canvas::new(IdeaGlyph {
                idea,
                color: pen.colour(tone, p),
            })
            .width(22)
            .height(22),
        ))
        .width(42)
        .height(42)
        .align_x(alignment::Horizontal::Center)
        .align_y(alignment::Vertical::Center)
        .style(fill(pen.colour(tone, 0.14 * p), 13.));
        let pill = container(
            text(stage)
                .size(10)
                .font(ui_font(Weight::Semibold))
                .color(pen.colour(pill_tone, p)),
        )
        .padding([3, 7])
        .style(fill(pen.colour(pill_tone, 0.14 * p), 999.));
        ideas = ideas.push(card(
            row![
                tile,
                column![
                    row![
                        text(name)
                            .size(15)
                            .font(ui_font(Weight::Semibold))
                            .color(pen.colour(INTRO_TEXT, p)),
                        pill,
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    text(what)
                        .size(13)
                        .font(ui_font(Weight::Medium))
                        .line_height(1.45)
                        .color(pen.colour(INTRO_SUB, p)),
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
    let p = pen.rise(0.7, 0.7);
    let yours = text("Your idea here")
        .size(15)
        .font(ui_font(Weight::Semibold))
        .color(pen.colour(INTRO_TEXT, p));
    let suggest = intro_ghost(
        "Suggest a feature",
        p * pen.alpha,
        (p > 0.5).then_some(Msg::OpenUrl(DISCORD_INVITE)),
    );
    let yours = if pen.narrow {
        // No room for more beside the button.
        row![container(yours).width(Length::Fill), suggest]
    } else {
        row![
            container(icon(Icon::Plus, 18).color(pen.colour(INTRO_ACCENT, p)))
                .width(42)
                .height(42)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(fill(pen.colour(INTRO_ACCENT, 0.14 * p), 13.)),
            column![
                yours,
                text("What would help your days at the post? Tell us on the PRAXIS Discord.")
                    .size(13)
                    .font(ui_font(Weight::Medium))
                    .color(pen.colour(INTRO_SUB, p)),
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
            .color(pen.colour((0x9d, 0x92, 0x85), p)),
    );
    container(
        row![
            words,
            container(ideas).width(if pen.narrow { 380 } else { 480 })
        ]
        .spacing(if pen.narrow { 32 } else { 56 })
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .align_x(alignment::Horizontal::Center)
    .align_y(alignment::Vertical::Center)
    .into()
}

/// The closing invite, and the notice: Get started waits until it is ticked.
pub(super) fn notice_step(pen: Pen, agreed: bool) -> El<'static> {
    let (a, b, c) = (pen.rise(0.2, 1.1), pen.rise(0.9, 0.9), pen.rise(1.4, 0.9));
    let can = c > 0.5;
    let tick_box = container(if agreed {
        El::from(icon(Icon::Check, 12).color(rgba(INTRO_INK, c * pen.alpha)))
    } else {
        Space::new().width(12).height(12).into()
    })
    .width(18)
    .height(18)
    .align_x(alignment::Horizontal::Center)
    .align_y(alignment::Vertical::Center)
    .style(move |_: &Theme| container::Style {
        background: agreed.then(|| pen.colour(INTRO_PEACH, c).into()),
        border: iced::Border {
            color: pen.colour(INTRO_PEACH, if agreed { c } else { 0.55 * c }),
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
                .color(pen.colour(INTRO_TEXT, c)),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding([5, 8])
    .on_press_maybe(can.then_some(Msg::WelcomeAgree))
    .style(move |_: &Theme, status| button::Style {
        background: pointed(status)
            .then(|| Color::from_rgba(1., 1., 1., 0.06 * c * pen.alpha).into()),
        border: iced::border::rounded(10),
        ..Default::default()
    });
    // The tick's row has its own room at the sides, for its light: the words
    // over it start where its box does.
    let says = column![
        row![
            icon(Icon::AlertTriangle, 16).color(pen.colour((0xe3, 0xb4, 0x7a), c)),
            text("Before you start")
                .size(13)
                .font(ui_font(Weight::Semibold))
                .color(pen.colour(INTRO_PEACH, c)),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        text(
            "Sauron is an application with tools the community requested. Some of those tools need to be used carefully. For example, the Vault encrypts the data you choose using gocryptfs: if you lose your password, we won't be able to help you. So you are using the application on your own responsibility. If you have questions, you can ask the team or check the source code."
        )
        .size(14)
        .line_height(1.5)
        .font(ui_font(Weight::Medium))
        .color(pen.colour((0xd6, 0xcc, 0xbe), c)),
    ]
    .spacing(10)
    .padding([0, 8]);
    let notice = container(column![says, tick].spacing(10))
        .padding(pad(16., 10., 10., 10.))
        .max_width(620)
        // The island's glass, as popups have.
        .style(move |_: &Theme| container::Style {
            background: Some(Color::from_rgba8(31, 27, 25, 0.62 * c * pen.alpha).into()),
            border: iced::Border {
                color: Color::from_rgba(1., 1., 1., 0.13 * c * pen.alpha),
                width: 1.,
                radius: 16.into(),
            },
            ..Default::default()
        });
    let buttons = row![
        intro_ghost(
            "Request a feature",
            c * pen.alpha,
            can.then_some(Msg::OpenUrl(DISCORD_INVITE)),
        ),
        intro_primary(
            "Get started",
            false,
            c * pen.alpha * if agreed { 1. } else { 0.4 },
            (can && agreed).then_some(Msg::WelcomeDone)
        ),
    ]
    .spacing(12);
    centred(vec![
        line(
            text("You shape what's next.")
                .size(if pen.narrow { 52. } else { 66. })
                .font(serif_font())
                .color(pen.colour(INTRO_TEXT, a))
                .into(),
            a,
        ),
        container(para(
            pen,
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
        .color(pen.colour((0xa3, 0x9a, 0x8d), c))
        .into(),
    ])
}
