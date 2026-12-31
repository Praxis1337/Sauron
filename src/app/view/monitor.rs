//! The Monitor page: how the post is, in its own light, with the one thing
//! to do; one button per watched area; and the everyday actions.
//! The popup an area opens is a question (`ask::watch`).

use super::{ask::small_sign, widgets::*, El};
use crate::{
    app::{
        halo,
        signs::{self, Glow, Light, Sign},
        App, Msg, Switch,
    },
    icons::{icon, Icon},
    theme::{alpha, button_paint, fill, pad, rail, slim, Btn, Colors},
};
use iced::{
    advanced::{
        image::{Image as Picture, Renderer as _},
        layout::{Limits, Node},
        renderer,
        widget::Tree,
        Layout, Widget,
    },
    mouse,
    widget::{button, column, container, image, row, scrollable, text, Column, Row, Space, Stack},
    Alignment, Border, Color, Length, Point, Rectangle, Renderer, Size, Theme,
};
use sauron::{cli::Tab, vault};

/// The top card's sign, and the square it's drawn in with its ring.
const SIGN: u16 = 42;
const RING_BOX: f32 = 104.;
/// The top card's edges round that square, and its corners.
const LEFT: f32 = 18.;
const TOP: f32 = 13.;
const CORNER: f32 = 16.;
/// The light behind the sign: a picture with its middle on the sign's.
const PLACE: halo::Place = halo::Place {
    width: 240.,
    height: TOP + RING_BOX / 2. + 121.,
    cy: TOP + RING_BOX / 2.,
    spread: 1.,
};
/// The light comes in for this long as the page opens. Shorter than the
/// page's own transition, so it needs no frames of its own.
const ARRIVES: f32 = 0.25;
/// The most events the top card lists: the areas and the log have the rest.
const LISTED: usize = 3;

/// Each area's sign, as in its popup.
const SIGNS: [Sign; 3] = [Sign::Screen, Sign::App, Sign::Camera];

/// How the post is, as the top card says it.
struct Standing {
    sign: Sign,
    light: Light,
    title: String,
    line: String,
    /// The one thing to do about it.
    action: Option<(Btn, &'static str, Msg)>,
}

/// The areas Monitor watches, in their order (an area is an index into
/// this): icon, name, short name for small widgets, and what it covers.
pub(in crate::app::view) const AREAS: [(Icon, &str, &str, &str); 3] = [
    (
        Icon::Desktop,
        "Remote access",
        "Remote",
        "Someone reaching your session from another computer",
    ),
    (
        Icon::AlertTriangle,
        "Suspicious actions",
        "Actions",
        "Programs doing things you didn't ask for",
    ),
    (
        Icon::Eye,
        "Camera & screen",
        "Camera",
        "Your camera, microphone or screen being used",
    ),
];

impl App {
    /// Whether an area's checks are on.
    pub(in crate::app::view) fn area_on(&self, area: usize) -> bool {
        let c = &self.c;
        c.monitoring
            && match area {
                0 => c.watch_vnc || c.watch_ssh || c.watch_tools || c.watch_sessions,
                1 => c.watch_processes,
                _ => c.device_alerts || c.screenshot_alerts,
            }
    }

    /// How an area is in a few words, and the colour of its dot.
    pub(in crate::app::view) fn area_words(&self, area: usize) -> (String, Light) {
        let n = self.review[area];
        if n > 0 {
            return (format!("{n} to review"), Light::Amber);
        }
        if !self.c.monitoring {
            return ("Paused".into(), Light::Quiet);
        }
        if !self.area_on(area) {
            return ("Off".into(), Light::Quiet);
        }
        if area == 2 && (self.camera_in_use || self.microphone_in_use) {
            let what = match (self.camera_in_use, self.microphone_in_use) {
                (true, true) => "Camera and mic in use",
                (true, false) => "Camera in use",
                _ => "Microphone in use",
            };
            return (what.into(), Light::Amber);
        }
        if self.still_there(area) {
            let what = match area {
                0 => "Someone is connected",
                _ => "A sharing program is running",
            };
            return (what.into(), Light::Amber);
        }
        if self.limited_area(area) {
            return ("Some checks can’t run".into(), Light::Amber);
        }
        let calm = match area {
            0 => "No one is connected",
            1 => "Nothing unusual",
            _ => "Not in use",
        };
        (calm.into(), Light::Green)
    }

    /// An area's state for its button: words, dot colour, whether it needs a
    /// look, and whether its checks are on.
    pub(in crate::app::view) fn area_state(
        &self,
        k: Colors,
        area: usize,
    ) -> (String, Color, bool, bool) {
        let (words, light) = self.area_words(area);
        let alert = self.review[area] > 0;
        let color = if alert { k.accent } else { tone(k, light) };
        (words, color, alert, self.area_on(area))
    }

    /// Seen already, and still so: its area, and how to say it.
    pub(in crate::app::view) fn still_going_on(
        &self,
    ) -> Option<(usize, &'static str, &'static str)> {
        let on = |area| self.area_on(area) && self.still_there(area);
        if on(0) {
            Some((
                0,
                "Someone is still connected",
                "It shows here until they leave.",
            ))
        } else if on(1) {
            Some((
                1,
                "A sharing program is still running",
                "It shows here until it stops.",
            ))
        } else {
            None
        }
    }

    /// How the post is now: the first of these that's so.
    fn standing(&self) -> Standing {
        let say = |sign, light, title: &str, line: &str| Standing {
            sign,
            light,
            title: title.into(),
            line: line.into(),
            action: None,
        };
        if !self.c.monitoring {
            return Standing {
                action: Some((Btn::Primary, "Resume checks", Msg::ResumeChecks)),
                ..say(
                    Sign::Pause,
                    Light::Quiet,
                    "Checks are paused",
                    "Resume them to hear about anything unusual.",
                )
            };
        }
        let n = self.to_review();
        if n > 0 {
            let title = if n == 1 {
                "1 thing to review".into()
            } else {
                format!("{n} things to review")
            };
            return Standing {
                action: Some((Btn::Primary, "Mark as seen", Msg::Ack)),
                ..say(Sign::Stop, Light::Amber, &title, &self.where_to_review())
            };
        }
        if !self.active() {
            return say(
                Sign::Pause,
                Light::Quiet,
                "Nothing is being checked",
                "Every check is off. Open one to turn it on.",
            );
        }
        let used = match (self.camera_in_use, self.microphone_in_use) {
            _ if !self.area_on(2) => None,
            (true, true) => Some((Sign::Camera, "Your camera and microphone are on")),
            (true, false) => Some((Sign::Camera, "Your camera is on")),
            (false, true) => Some((Sign::Mic, "Your microphone is on")),
            (false, false) => None,
        };
        if let Some((sign, title)) = used {
            return Standing {
                action: Some((Btn::Push, "See more", Msg::Status(Some(2)))),
                ..say(sign, Light::Amber, title, "A program is using it now.")
            };
        }
        if let Some((area, title, line)) = self.still_going_on() {
            return Standing {
                action: Some((Btn::Push, "See more", Msg::Status(Some(area)))),
                ..say(Sign::Stop, Light::Amber, title, line)
            };
        }
        if self.limited_coverage() {
            return say(
                Sign::Shield,
                Light::Amber,
                "All good, as far as Sauron can see",
                "Some checks can’t run here, so a few things may go unnoticed.",
            );
        }
        say(
            Sign::Shield,
            Light::Green,
            "All good on this post",
            "Nothing unusual right now.",
        )
    }

    /// The areas with something to review: "Remote access, today."
    fn where_to_review(&self) -> String {
        let marked: Vec<usize> = (0..3).filter(|area| self.review[*area] > 0).collect();
        if let [area] = marked[..] {
            let since = self.areas[area].last().map_or_else(String::new, |at| {
                if at.date_naive() == chrono::Local::now().date_naive() {
                    ", today".into()
                } else {
                    at.format(", last on %-d %B").to_string()
                }
            });
            return format!("{}{since}.", AREAS[area].1);
        }
        let names: Vec<&str> = marked.iter().map(|area| AREAS[*area].1).collect();
        format!("{}.", names.join(", "))
    }

    /// The top card: how the post is, what to do about it, and the newest
    /// things that happened while they wait to be reviewed.
    fn standing_card(&self, k: Colors, narrow: bool) -> El<'_> {
        let now = self.standing();
        // Without the focus no frame is drawn as it comes in: it's at rest.
        let come = if self.focused {
            since(self.tab_changed, ARRIVES)
        } else {
            1.
        };
        let lit = if come < 1. {
            let glow = Glow {
                light: now.light,
                working: false,
                // Its turn is over as it has come in.
                since: 3. * come,
                level: signs::STEADY * ease_out(come),
                calm: false,
                reach: 1.,
                down: 0.,
            };
            signs::light(PLACE, &[glow], None, 0., k.dark)
        } else {
            signs::still(PLACE, now.light, k.dark)
        };
        let mut words = column![
            serif(now.title, 25., k.text),
            label(now.line, 14, k.secondary),
        ]
        .spacing(5)
        .width(Length::Fill);
        // As tall as the sign at least, so the words sit beside its middle.
        let mut beside = Row::new()
            .spacing(20)
            .align_y(Alignment::Center)
            .push(Space::new().height(RING_BOX));
        match now.action {
            Some((kind, name, msg)) => {
                let act = btn(k, kind, None, name, Some(msg));
                if narrow {
                    words = words.push(container(act).padding(pad(9., 0., 0., 0.)));
                    beside = beside.push(words);
                } else {
                    beside = beside.push(words).push(act);
                }
            }
            None => beside = beside.push(words),
        }
        let mut body = column![row![ringed(k, now.sign, now.light, come), beside]]
            .width(Length::Fill)
            .padding(pad(TOP, 20., TOP, LEFT));
        if self.c.monitoring && !self.happened.is_empty() {
            body = body.push(self.newest(k));
        }
        let card = Stack::new()
            .push(body)
            .push_under(El::new(Lit { light: lit }));
        crate::app::glass::panel(k, CORNER, None, container(card).padding(1))
    }

    /// The newest things to review, each opening its area.
    fn newest(&self, k: Colors) -> El<'_> {
        let mut list = Column::new()
            .spacing(8)
            .width(Length::Fill)
            .padding(pad(4., 0., 6., 0.));
        for h in self.happened.iter().rev().take(LISTED) {
            let inside = row![
                small_sign(h.sign, 20, k.accent),
                column![
                    strong(&h.title, 14, k.text),
                    label(&h.says, 13, k.secondary).wrapping(text::Wrapping::WordOrGlyph),
                ]
                .spacing(2)
                .width(Length::Fill),
                icon(Icon::ChevronRight, 14).color(k.tertiary),
            ]
            .spacing(13)
            .align_y(Alignment::Center);
            list = list.push(
                button(inside)
                    .width(Length::Fill)
                    .padding([9, 14])
                    .on_press(Msg::Status(Some(h.area)))
                    .style(move |_: &Theme, status| {
                        let veil = match status {
                            button::Status::Hovered | button::Status::Pressed => 0.09,
                            _ => 0.05,
                        };
                        button::Style {
                            background: Some(alpha(k.text, veil).into()),
                            text_color: k.text,
                            border: Border {
                                color: alpha(k.text, 0.08),
                                width: 1.,
                                radius: 14.into(),
                            },
                            ..Default::default()
                        }
                    }),
            );
        }
        let listed = self.happened.len().min(LISTED);
        let more = match (self.to_review() as usize).saturating_sub(listed) {
            0 => return list.into(),
            1 => "1 more is in the activity log.".to_owned(),
            n => format!("{n} more are in the activity log."),
        };
        list.push(container(label(more, 12, k.secondary)).padding(pad(0., 0., 0., 4.)))
            .into()
    }

    /// The four buttons: the areas, and your files.
    fn area_tiles(&self, k: Colors, narrow: bool) -> El<'_> {
        let mut tiles: Vec<El> = (0..3)
            .map(|area| {
                let (state, light) = self.area_words(area);
                tile(
                    k,
                    SIGNS[area],
                    AREAS[area].1,
                    (state, light),
                    self.review[area] > 0,
                    Msg::Status(Some(area)),
                )
            })
            .collect();
        let managed = self
            .c
            .encrypt_dirs
            .iter()
            .any(|d| vault::managed(&self.p, d));
        let files = if let Some(open) = self.vault_open_label() {
            (open, Light::Amber)
        } else if let Some(plain) = self.vault_plain_label() {
            (plain, Light::Amber)
        } else if managed {
            ("All locked".to_owned(), Light::Green)
        } else {
            ("Nothing protected yet".to_owned(), Light::Quiet)
        };
        tiles.push(tile(
            k,
            Sign::Lock,
            "Your files",
            files,
            false,
            Msg::Tab(Tab::Vault),
        ));
        grid_of(tiles, if narrow { 1 } else { 2 })
    }

    /// Monitor: how the post is, each area one click from its popup, and the
    /// everyday actions. The details stay in the log.
    pub(in crate::app::view) fn monitor(&self, k: Colors) -> El<'_> {
        let narrow = self.content_width() < 600.;
        let mut actions = Row::new().spacing(16).align_y(Alignment::Center);
        if self.something_open() {
            actions = actions.push(btn(
                k,
                Btn::Push,
                Some(Icon::Lock),
                "Lock everything",
                (!self.busy).then_some(Msg::LockAll),
            ));
        }
        actions = actions.push(link(k, "Activity log", Some(Msg::OpenAuditLog)));
        // The card has the way back on: what waits can still be cleared.
        if !self.c.monitoring && self.to_review() > 0 {
            actions = actions.push(quiet_link(k, "Mark as seen", Some(Msg::Ack)));
        }
        if self.active() {
            let pause = Msg::Toggle(Switch::Monitoring, false);
            actions = actions.push(quiet_link(k, "Pause checks", Some(pause)));
        }
        let page = column![
            page_intro(k, "Monitor", "What Sauron keeps an eye on for you."),
            Space::new().height(24),
            self.standing_card(k, narrow),
            Space::new().height(12),
            self.area_tiles(k, narrow),
            Space::new().height(14),
            actions,
        ];
        // The scrollbar has its own room at the right.
        scrollable(
            container(page)
                .max_width(774)
                .padding(pad(0., 14., 24., 0.)),
        )
        .id(super::page_scroll())
        .height(Length::Fill)
        .direction(slim())
        .style(rail(k))
        .into()
    }
}

/// The colour of a dot in this light.
fn tone(k: Colors, light: Light) -> Color {
    match light {
        Light::Amber => k.warning,
        Light::Quiet => k.tertiary,
        _ => k.success,
    }
}

/// One of the big buttons: its sign, its name and how it is. One with
/// something to review is softly amber.
fn tile<'a>(
    k: Colors,
    sign: Sign,
    name: &'static str,
    (state, light): (String, Light),
    alert: bool,
    msg: Msg,
) -> El<'a> {
    let well = if alert {
        alpha(k.warning, 0.16)
    } else {
        k.chip
    };
    let inside = row![
        container(small_sign(sign, 20, k.text))
            .center(40)
            .style(fill(well, 12.)),
        column![
            strong(name, 14, k.text),
            row![dot(tone(k, light), 7.), label(state, 12, k.secondary)]
                .spacing(7)
                .align_y(Alignment::Center),
        ]
        .spacing(4)
        .width(Length::Fill),
        icon(Icon::ChevronRight, 14).color(k.tertiary),
    ]
    .spacing(14)
    .align_y(Alignment::Center);
    // A marked tile leans to the accent it's given: here, amber.
    let amber = Colors {
        accent: k.warning,
        ..k
    };
    button(inside)
        .width(Length::Fill)
        .padding(18)
        .on_press(msg)
        .style(button_paint(amber, Btn::Tile(alert)))
        .into()
}

/// The sign in its ring, coming into focus (`t` of the way).
fn ringed<'a>(k: Colors, sign: Sign, light: Light, t: f32) -> El<'a> {
    let circle = halo::Circle {
        radius: signs::RING,
        done: 0.,
        k: k.faded(0.6),
    };
    let ring = 2. * signs::RING + 6.;
    let side = signs::room(SIGN);
    let blur = 9. * (1. - t).powi(2);
    let shown = image(signs::picture(sign, SIGN, blur, light.ink(k.dark)))
        .width(side)
        .height(side)
        .opacity(ease_out(t));
    Stack::new()
        .push(
            container(crate::layers::clean_canvas(
                iced::widget::canvas(circle).width(ring).height(ring),
            ))
            .center(RING_BOX),
        )
        .push(container(shown).center(RING_BOX))
        .into()
}

/// The top card's light, cut at the card's edges and round corners however
/// tall the card is.
struct Lit {
    light: image::Handle,
}

impl Widget<Msg, Theme, Renderer> for Lit {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &Limits) -> Node {
        Node::new(limits.max())
    }

    fn draw(
        &self,
        _: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let card = layout.bounds();
        let Some(seen) = inside(card).intersection(viewport) else {
            return;
        };
        let left = card.x + LEFT + (RING_BOX - PLACE.width) / 2.;
        use iced::advanced::Renderer as _;
        // In a layer of its own: not every renderer cuts a picture by itself.
        renderer.with_layer(seen, |renderer| {
            renderer.draw_image(
                Picture {
                    border_radius: (CORNER - 1.).into(),
                    snap: true,
                    ..Picture::new(self.light.clone())
                },
                Rectangle::new(
                    Point::new(left, card.y),
                    Size::new(PLACE.width, PLACE.height),
                ),
                card,
            );
        });
    }
}
