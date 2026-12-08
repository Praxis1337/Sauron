use super::super::{welcome, App, Msg};
use super::{widgets::*, El, WINDOW_RADIUS};
use crate::{
    icons::{icon, Icon},
    layers::clean_canvas,
    theme::{bar_paint, fill, pad, ui_font},
};
use iced::{
    alignment,
    font::Weight,
    mouse,
    widget::{
        button, canvas, column, container, image, progress_bar, row, text, Column, Row, Space,
    },
    Alignment, Color, Length, Point, Rectangle, Renderer, Theme,
};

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

    /// The beta intro: warm washes drifting in, then Sauron's story in
    /// seven steps (beta, community, four tools, the closing invite). It
    /// only moves on when the person presses Next; Skip or Get started
    /// fades it out.
    pub(super) fn welcome_view(&self, w: &welcome::Welcome) -> El<'_> {
        let t = w.start.elapsed().as_secs_f32();
        let lt = w.step_at.elapsed().as_secs_f32();
        let appear = ease_out(t / 0.8);
        let leave = w.leaving.map_or(0., |at| {
            ease_out(at.elapsed().as_secs_f32() / welcome::LEAVE)
        });
        let shown = appear * (1. - leave);
        let picture = image(welcome::frame(t))
            .content_fit(iced::ContentFit::Cover)
            .width(Length::Fill)
            .height(Length::Fill)
            .opacity(shown)
            // Settles from slightly zoomed in; drifts on a little as it leaves.
            .scale(1.06 - 0.06 * appear + 0.03 * leave)
            .border_radius(WINDOW_RADIUS);

        let first = w.step == 0 && w.prev.is_none();
        // The progress bar's four parts: welcome, community, the features
        // (the four tools and what's coming), and the close.
        let chapter = |s: u8| match s {
            0 | 1 => s,
            2..=welcome::COMING_STEP => 2,
            _ => 3,
        };
        // Steps drawn the same way: the tools share one panel.
        let panel = |s: u8| match s {
            2..=5 => 2,
            _ => s + 10,
        };
        let ch = chapter(w.step);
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
            stage = stage.push(self.intro_step(prev, 10., out, false));
        }
        stage = stage.push(self.intro_step(w.step, lt, current_alpha * shown, first));

        // Top: the name, how far along the story is, and Skip.
        let chrome = ease_out((t - 0.3) / 0.8) * shown;
        let mut progress = Row::new().spacing(6).width(Length::Fill);
        for c in 0..4u8 {
            let filled = match c.cmp(&ch) {
                std::cmp::Ordering::Less => 1.,
                std::cmp::Ordering::Greater => 0.,
                std::cmp::Ordering::Equal if c == 2 => {
                    f32::from(w.step - 1) / f32::from(welcome::COMING_STEP - 1)
                }
                std::cmp::Ordering::Equal => 1.,
            };
            progress = progress.push(
                progress_bar(0.0..=1.0, filled)
                    .girth(3)
                    .length(Length::Fill)
                    .style(bar_paint(
                        Color::from_rgba(1., 1., 1., 0.14 * chrome),
                        Color::from_rgba8(240, 217, 196, chrome),
                    )),
            );
        }
        let can_act = w.leaving.is_none();
        let skip: El<'_> = if w.step < welcome::LAST_STEP {
            button(
                text("Skip")
                    .size(13)
                    .font(ui_font(Weight::Medium))
                    .color(Color::from_rgba8(190, 172, 150, chrome)),
            )
            .padding([6, 8])
            .on_press_maybe(can_act.then_some(Msg::WelcomeDone))
            .style(|_: &Theme, _| button::Style::default())
            .into()
        } else {
            Space::new().width(40).into()
        };
        let top = row![
            text("SAURON · BY PRAXIS CLUB")
                .size(12)
                .font(ui_font(Weight::Semibold))
                .color(Color::from_rgba8(190, 172, 150, chrome)),
            progress,
            skip,
        ]
        .spacing(18)
        .align_y(Alignment::Center);

        // Bottom: where you are, Back and Next. The last step has its own
        // buttons instead.
        const NAMES: [&str; 7] = [
            "Welcome",
            "The community",
            "Log time",
            "Cluster Share",
            "Monitor",
            "Vault",
            "More on the way",
        ];
        let nav: El<'_> = if w.step < welcome::LAST_STEP {
            let nav_in = if first {
                ease_out((t - 2.2) / 0.6)
            } else {
                ease_out((lt - 0.5) / 0.6)
            } * shown;
            let next_label = match w.step {
                0 => "Let's go",
                welcome::COMING_STEP => "One more thing",
                _ => "Next",
            };
            let mut nav = row![
                text(format!(
                    "{} of {} · {}",
                    w.step + 1,
                    welcome::LAST_STEP,
                    NAMES[w.step as usize]
                ))
                .size(13)
                .color(Color::from_rgba8(190, 172, 150, nav_in)),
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
                true,
                nav_in,
                (can_act && nav_in > 0.5).then_some(Msg::WelcomeNext),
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
    fn intro_step(&self, step: u8, lt: f32, alpha: f32, first: bool) -> El<'_> {
        let serif = crate::theme::serif_font();
        let sans = ui_font(Weight::Medium);
        let rise = |delay: f32, dur: f32| ease_out((lt - delay) / dur);
        let line = |content: El<'static>, p: f32| -> El<'static> {
            container(content)
                .padding(pad((1. - p) * 16., 0., 0., 0.))
                .into()
        };
        let col = move |c: (u8, u8, u8), p: f32| Color::from_rgba8(c.0, c.1, c.2, p * alpha);
        const TEXT: (u8, u8, u8) = (245, 240, 230);
        const SUB: (u8, u8, u8) = (200, 190, 176);
        const KICK: (u8, u8, u8) = (190, 172, 150);
        const ACCENT: (u8, u8, u8) = (0xe8, 0x96, 0x7a);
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
                    .color(col(SUB, p))
                    .into(),
                p,
            )
        };
        match step {
            0 => {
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
                        .color(col((240, 217, 196), a)),
                )
                .padding([6, 14])
                .style(move |_: &Theme| container::Style {
                    background: Some(Color::from_rgba(1., 1., 1., 0.06 * a * alpha).into()),
                    border: iced::Border {
                        color: Color::from_rgba8(240, 217, 196, 0.35 * a * alpha),
                        width: 1.,
                        radius: 999.into(),
                    },
                    ..Default::default()
                });
                centred(vec![
                    line(pill.into(), a),
                    line(
                        text("Sauron is in beta.")
                            .size(if narrow { 60. } else { 76. })
                            .font(serif)
                            .color(col(TEXT, b))
                            .into(),
                        b,
                    ),
                    para("One app for your post at 1337 Rabat.", 19., c),
                ])
            }
            1 => {
                let (a, b, c) = (rise(0.1, 0.9), rise(0.25, 1.0), rise(0.9, 0.9));
                centred(vec![
                    line(
                        text("FROM 1337 RABAT · TO 1337 RABAT")
                            .size(13)
                            .font(ui_font(Weight::Semibold))
                            .color(col(KICK, a))
                            .into(),
                        a,
                    ),
                    line(
                        text("Built by the community,\nfor the community.")
                            .size(if narrow { 44. } else { 54. })
                            .font(serif)
                            .line_height(1.1)
                            .align_x(alignment::Horizontal::Center)
                            .color(col(TEXT, b))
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
            2..=5 => {
                const TOOLS: [(&str, &str, &str); 4] = [
                    (
                        "LOG TIME",
                        "Know your log time.",
                        "Today, this week and this month, counted on your post. Locked time never counts.",
                    ),
                    (
                        "CLUSTER SHARE",
                        "Send files straight to another post.",
                        "Files, folders and text across the campus network. Encrypted, no cloud.",
                    ),
                    (
                        "MONITOR",
                        "Know what touches your session.",
                        "A heads-up when your screen, mic or camera is used, or someone connects remotely.",
                    ),
                    (
                        "VAULT",
                        "Lock your folders and browser.",
                        "Encrypted with gocryptfs. Unlock with your password, your phone or your face.",
                    ),
                ];
                let i = (step - 2) as usize;
                let (kicker, title, sub) = TOOLS[i];
                let (a, b, c) = (rise(0., 0.7), rise(0.15, 0.7), rise(0.05, 0.6));
                let mut dots = Row::new().spacing(8).align_y(Alignment::Center);
                for d in 0..4 {
                    let on = d == i;
                    dots = dots.push(
                        container(Space::new().width(if on { 26 } else { 6 }).height(6)).style(
                            fill(
                                if on {
                                    col(ACCENT, 1.)
                                } else {
                                    Color::from_rgba(1., 1., 1., 0.25 * alpha)
                                },
                                3.,
                            ),
                        ),
                    );
                }
                let words = column![
                    text(kicker)
                        .size(13)
                        .font(ui_font(Weight::Semibold))
                        .color(col(ACCENT, 1.)),
                    line(
                        text(title)
                            .size(if narrow { 34. } else { 42. })
                            .font(serif)
                            .line_height(1.1)
                            .color(col(TEXT, a))
                            .into(),
                        a,
                    ),
                    line(
                        text(sub)
                            .size(15)
                            .font(sans)
                            .line_height(1.5)
                            .color(col(SUB, b))
                            .into(),
                        b,
                    ),
                    container(dots).padding(pad(8., 0., 0., 0.)),
                ]
                .spacing(14)
                .max_width(420);
                let (dw, dh) = if narrow { (300., 230.) } else { (380., 290.) };
                let demo = container(clean_canvas(
                    canvas::Canvas::new(ToolDemo {
                        tool: i as u8,
                        lt,
                        alpha: c * alpha,
                    })
                    .width(Length::Fixed(dw))
                    .height(Length::Fixed(dh)),
                ))
                .padding(pad((1. - c) * 16., 0., 0., 0.));
                container(
                    row![words, demo]
                        .spacing(if narrow { 32 } else { 56 })
                        .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .into()
            }
            welcome::COMING_STEP => {
                // What's coming next: a few ideas, and room for yours.
                const TODAY: [&str; 6] = [
                    "Monitor",
                    "Vault",
                    "Log time",
                    "Focus & Flow",
                    "Share",
                    "Eyes Comfort",
                ];
                // (name, stage, what it is, glyph, colour)
                type Idea = (&'static str, &'static str, &'static str, u8, (u8, u8, u8));
                const IDEAS: [Idea; 3] = [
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
                    (
                        "Daily hours goal",
                        "PLANNED",
                        "Set how many hours you will spend today; Log time shows how close you are and keeps you on pace.",
                        2,
                        (0xe8, 0xc2, 0x7a),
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
                        .color(col(ACCENT, 1.)),
                    line(
                        text("This is just the start.")
                            .size(if narrow { 34. } else { 42. })
                            .font(serif)
                            .line_height(1.1)
                            .color(col(TEXT, a))
                            .into(),
                        a,
                    ),
                    line(
                        text("Sauron is in beta and keeps growing. Here's some of what we're thinking about next, and room for your ideas.")
                            .size(15)
                            .font(sans)
                            .line_height(1.5)
                            .color(col(SUB, b))
                            .into(),
                        b,
                    ),
                    line(
                        column![
                            text("IN SAURON TODAY")
                                .size(11)
                                .font(ui_font(Weight::Semibold))
                                .color(col(KICK, c)),
                            chips.wrap().vertical_spacing(8),
                        ]
                        .spacing(10)
                        .into(),
                        c,
                    ),
                ]
                .spacing(14)
                .max_width(420);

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
                                        .color(col(TEXT, p)),
                                    pill,
                                ]
                                .spacing(8)
                                .align_y(Alignment::Center),
                                text(what)
                                    .size(13)
                                    .font(sans)
                                    .line_height(1.45)
                                    .color(col(SUB, p)),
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
                ideas = ideas.push(card(
                    row![
                        container(icon(Icon::Plus, 18).color(col(ACCENT, p)))
                            .width(42)
                            .height(42)
                            .align_x(alignment::Horizontal::Center)
                            .align_y(alignment::Vertical::Center)
                            .style(fill(col(ACCENT, 0.14 * p), 13.)),
                        column![
                            text("Your idea here")
                                .size(15)
                                .font(ui_font(Weight::Semibold))
                                .color(col(TEXT, p)),
                            text("What would help your days at the post? Tell us on the PRAXIS Discord.")
                                .size(13)
                                .font(sans)
                                .color(col(SUB, p)),
                        ]
                        .spacing(3)
                        .width(Length::Fill),
                        intro_ghost(
                            "Suggest a feature",
                            p * alpha,
                            (p > 0.5).then_some(Msg::OpenUrl(super::super::DISCORD_INVITE)),
                        ),
                    ]
                    .spacing(14)
                    .align_y(Alignment::Center)
                    .into(),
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
            _ => {
                let (a, b, c) = (rise(0.2, 1.1), rise(0.9, 0.9), rise(1.4, 0.9));
                let can = c > 0.5;
                let agreed = self.welcome.as_ref().is_some_and(|w| w.agreed);
                // The notice: Get started waits until it is ticked.
                let peach = (240, 217, 196);
                let tick_box = container(if agreed {
                    El::from(icon(Icon::Check, 12).color(Color::from_rgba8(
                        0x22,
                        0x21,
                        0x1f,
                        c * alpha,
                    )))
                } else {
                    Space::new().width(12).height(12).into()
                })
                .width(18)
                .height(18)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(move |_: &Theme| container::Style {
                    background: agreed.then(|| col(peach, c).into()),
                    border: iced::Border {
                        color: col(peach, if agreed { c } else { 0.55 * c }),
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
                            .color(col(TEXT, c)),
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
                                .color(col(peach, c)),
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
                .style(move |_: &Theme| container::Style {
                    background: Some(Color::from_rgba8(20, 19, 18, 0.55 * c * alpha).into()),
                    border: iced::Border {
                        color: Color::from_rgba8(240, 217, 196, 0.22 * c * alpha),
                        width: 1.,
                        radius: 14.into(),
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
                            .color(col(TEXT, a))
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
        }
    }
}

/// The intro's solid warm-white pill button, with an arrow when it moves on.
fn intro_primary(label: &'static str, arrow: bool, a: f32, msg: Option<Msg>) -> El<'static> {
    let dark = Color::from_rgba8(0x22, 0x21, 0x1f, a);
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
                    Color::from_rgba8(245, 240, 230, a)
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
            .color(Color::from_rgba8(245, 240, 230, a)),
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

/// The little moving picture beside each tool: Log time's week filling in,
/// a file crossing to a teammate's post, Monitor's sensors pulsing, and a
/// folder's padlock clicking shut. Each plays once, then holds (Monitor
/// keeps pulsing).
struct ToolDemo {
    tool: u8,
    lt: f32,
    alpha: f32,
}

impl canvas::Program<Msg> for ToolDemo {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        use canvas::{Frame, Path, Stroke};
        let mut f = Frame::new(renderer, bounds.size());
        let (w, h) = (bounds.width, bounds.height);
        let a = self.alpha;
        let lt = self.lt;
        let rgba = |r: u8, g: u8, b: u8, o: f32| Color::from_rgba8(r, g, b, o * a);
        let white = |o: f32| Color::from_rgba(1., 1., 1., o * a);
        let peach = |o: f32| rgba(240, 217, 196, o);
        let accent = |o: f32| rgba(0xe8, 0x96, 0x7a, o);
        let label = |f: &mut Frame, s: &str, at: Point, size: f32, c: Color| {
            f.fill_text(canvas::Text {
                content: s.into(),
                position: at,
                color: c,
                size: size.into(),
                font: ui_font(Weight::Medium),
                align_x: iced::widget::text::Alignment::Center,
                align_y: alignment::Vertical::Center,
                ..canvas::Text::default()
            });
        };
        let glyph = |f: &mut Frame, g: Icon, at: Point, size: f32, c: Color| {
            f.fill_text(canvas::Text {
                content: g.glyph().to_string(),
                position: at,
                color: c,
                size: size.into(),
                font: crate::icons::FONT,
                align_x: iced::widget::text::Alignment::Center,
                align_y: alignment::Vertical::Center,
                ..canvas::Text::default()
            });
        };
        let card = Path::rounded_rectangle(
            Point::new(0.5, 0.5),
            iced::Size::new(w - 1., h - 1.),
            18.0.into(),
        );
        f.fill(&card, white(0.06));
        f.stroke(
            &card,
            Stroke::default().with_color(white(0.12)).with_width(1.),
        );
        let k = w / 380.;
        match self.tool {
            // Log time: the week's bars grow and today's counter ticks up.
            0 => {
                let grow = ease_out((lt - 0.2) / 1.0);
                let mins = (104. * grow).round() as u32;
                f.fill_text(canvas::Text {
                    content: format!("{}h {:02}m", mins / 60, mins % 60),
                    position: Point::new(30. * k, 44. * k),
                    color: Color::from_rgba8(245, 240, 230, a),
                    size: (34. * k).into(),
                    font: crate::theme::serif_font(),
                    align_y: alignment::Vertical::Center,
                    ..canvas::Text::default()
                });
                label(
                    &mut f,
                    "today",
                    Point::new(w - 50. * k, 48. * k),
                    12. * k,
                    rgba(190, 172, 150, 1.),
                );
                let (top, base) = (84. * k, h - 50. * k);
                let left = 30. * k;
                let slot = (w - 2. * left) / 7.;
                const H: [f32; 7] = [0.45, 0.7, 0.35, 0.9, 0.6, 0.8, 0.5];
                const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
                for (i, hh) in H.iter().enumerate() {
                    let p = ease_out((lt - 0.15 - i as f32 * 0.06) / 0.7);
                    let bh = (base - top) * hh * p;
                    let x = left + slot * i as f32 + slot * 0.15;
                    if bh > 0.5 {
                        f.fill(
                            &Path::rounded_rectangle(
                                Point::new(x, base - bh),
                                iced::Size::new(slot * 0.7, bh),
                                (5. * k).min(bh / 2.).into(),
                            ),
                            if i == 6 { accent(1.) } else { peach(0.45) },
                        );
                    }
                    label(
                        &mut f,
                        DAYS[i],
                        Point::new(x + slot * 0.35, base + 20. * k),
                        11. * k,
                        rgba(190, 172, 150, 1.),
                    );
                }
                f.fill(
                    &Path::rectangle(
                        Point::new(left, base + 1.),
                        iced::Size::new(w - 2. * left, 1.),
                    ),
                    white(0.14),
                );
            }
            // Cluster Share: a file slides from your post to a teammate's.
            1 => {
                let cy = h * 0.45;
                let bx = 92. * k;
                let post = |f: &mut Frame, cx: f32, name: &str, lit: bool| {
                    let r = Path::rounded_rectangle(
                        Point::new(cx - bx / 2., cy - bx / 2.),
                        iced::Size::new(bx, bx),
                        (16. * k).into(),
                    );
                    f.fill(&r, if lit { accent(0.22) } else { white(0.08) });
                    f.stroke(&r, Stroke::default().with_color(white(0.16)).with_width(1.));
                    glyph(
                        f,
                        Icon::Desktop,
                        Point::new(cx, cy - 10. * k),
                        30. * k,
                        peach(1.),
                    );
                    label(
                        f,
                        name,
                        Point::new(cx, cy + 26. * k),
                        11. * k,
                        rgba(200, 190, 176, 1.),
                    );
                };
                let (x0, x1) = (40. * k + bx / 2., w - 40. * k - bx / 2.);
                let arrived = lt > 1.45;
                post(&mut f, x0, "Your post", false);
                post(&mut f, x1, "Teammate", arrived);
                let mut x = x0 + bx / 2. + 8.;
                while x < x1 - bx / 2. - 8. {
                    f.fill(
                        &Path::rectangle(Point::new(x, cy - 1.), iced::Size::new(6., 2.)),
                        peach(0.35),
                    );
                    x += 12.;
                }
                if lt > 0.2 && !arrived {
                    let p = ease_out((lt - 0.35) / 1.1);
                    let fx = x0 + bx / 2. + 20. * k + (x1 - x0 - bx - 40. * k) * p;
                    let s = 36. * k;
                    f.fill(
                        &Path::rounded_rectangle(
                            Point::new(fx - s / 2., cy - s / 2.),
                            iced::Size::new(s, s),
                            (9. * k).into(),
                        ),
                        accent(1.),
                    );
                    glyph(
                        &mut f,
                        Icon::FileText,
                        Point::new(fx, cy),
                        18. * k,
                        rgba(0x22, 0x21, 0x1f, 1.),
                    );
                }
                label(
                    &mut f,
                    if arrived {
                        "Received · project.zip"
                    } else {
                        "Sending project.zip…"
                    },
                    Point::new(w / 2., h - 40. * k),
                    13. * k,
                    rgba(190, 172, 150, 1.),
                );
            }
            // Monitor: screen, mic and camera light up and keep pulsing.
            2 => {
                let cy = h * 0.46;
                const SENSORS: [(Icon, &str); 3] = [
                    (Icon::ScreenShare, "Screen"),
                    (Icon::Headset, "Mic"),
                    (Icon::Eye, "Camera"),
                ];
                for (i, (g, name)) in SENSORS.iter().enumerate() {
                    let cx = w * (0.22 + 0.28 * i as f32);
                    let since = lt - 0.3 - i as f32 * 0.35;
                    let on = since > 0.;
                    let r = 30. * k;
                    if on {
                        let ph = since.rem_euclid(1.4) / 1.4;
                        f.stroke(
                            &Path::circle(Point::new(cx, cy), r * (1.15 + 0.5 * ph)),
                            Stroke::default()
                                .with_color(accent(0.9 * (1. - ph)))
                                .with_width(2.),
                        );
                    }
                    f.fill(
                        &Path::circle(Point::new(cx, cy), r),
                        if on { accent(0.28) } else { white(0.08) },
                    );
                    glyph(
                        &mut f,
                        *g,
                        Point::new(cx, cy),
                        26. * k,
                        rgba(245, 240, 230, 1.),
                    );
                    label(
                        &mut f,
                        name,
                        Point::new(cx, cy + r + 24. * k),
                        12. * k,
                        rgba(200, 190, 176, 1.),
                    );
                }
            }
            // Vault: the folder's padlock drops shut.
            _ => {
                let lock = ease_out((lt - 0.5) / 0.5);
                let (cx, cy) = (w / 2., h * 0.44);
                glyph(
                    &mut f,
                    Icon::Folder,
                    Point::new(cx, cy),
                    150. * k,
                    peach(0.9),
                );
                let (lw, lh) = (40. * k, 30. * k);
                let ly = cy + 6. * k;
                let shackle_y = ly - 10. * k * (1. - lock);
                let sr = 12. * k;
                f.stroke(
                    &Path::new(|b| {
                        b.move_to(Point::new(cx - sr, shackle_y + 4.));
                        b.line_to(Point::new(cx - sr, shackle_y - 4. * k));
                        b.arc(canvas::path::Arc {
                            center: Point::new(cx, shackle_y - 4. * k),
                            radius: sr,
                            start_angle: iced::Radians(std::f32::consts::PI),
                            end_angle: iced::Radians(2. * std::f32::consts::PI),
                        });
                        b.line_to(Point::new(cx + sr, shackle_y + 4.));
                    }),
                    Stroke::default().with_color(accent(1.)).with_width(4. * k),
                );
                f.fill(
                    &Path::rounded_rectangle(
                        Point::new(cx - lw / 2., ly),
                        iced::Size::new(lw, lh),
                        (6. * k).into(),
                    ),
                    accent(1.),
                );
                let done = lock > 0.95;
                label(
                    &mut f,
                    if done { "Locked" } else { "Locking…" },
                    Point::new(cx, h - 40. * k),
                    14. * k,
                    if done {
                        accent(1.)
                    } else {
                        rgba(200, 190, 176, 1.)
                    },
                );
            }
        }
        vec![f.into_geometry()]
    }
}

/// The small picture on an idea's card: a kanban board, a clock or a target.
struct IdeaGlyph {
    kind: u8,
    color: Color,
}

impl canvas::Program<Msg> for IdeaGlyph {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        use canvas::{Frame, Path, Stroke};
        let mut f = Frame::new(renderer, bounds.size());
        let s = bounds.width / 22.;
        let pen = Stroke::default()
            .with_color(self.color)
            .with_width(1.8 * s)
            .with_line_cap(canvas::LineCap::Round)
            .with_line_join(canvas::LineJoin::Round);
        let at = |x: f32, y: f32| Point::new(x * s, y * s);
        match self.kind {
            // Three columns of cards.
            0 => {
                for (x, h) in [(3., 16.), (9.5, 11.), (16., 7.)] {
                    f.stroke(
                        &Path::rounded_rectangle(
                            at(x, 3.),
                            iced::Size::new(3.5 * s, h * s),
                            (1.2 * s).into(),
                        ),
                        pen,
                    );
                }
            }
            // A clock: the day, planned.
            1 => {
                f.stroke(&Path::circle(at(11., 11.), 8. * s), pen);
                f.stroke(
                    &Path::new(|b| {
                        b.move_to(at(11., 6.5));
                        b.line_to(at(11., 11.));
                        b.line_to(at(14.5, 13.));
                    }),
                    pen,
                );
            }
            // A target: today's hours.
            _ => {
                f.stroke(&Path::circle(at(11., 11.), 8. * s), pen);
                f.stroke(&Path::circle(at(11., 11.), 4.5 * s), pen);
                f.fill(&Path::circle(at(11., 11.), 1.4 * s), self.color);
            }
        }
        vec![f.into_geometry()]
    }
}
