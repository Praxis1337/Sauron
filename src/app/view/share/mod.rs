//! The Share page: a room with everybody near sitting round you, each a
//! light. What you hold is in the middle; press who gets it.
//!
//! - [`lights`]: the soft pictures, the threads, and the widgets under them.
//! - [`under`]: what's under your light, and the menus.
//! - [`lists`]: Everyone and Transfers, one press away.

mod lights;
mod lists;
mod under;

use super::{widgets::*, El};
use crate::{
    app::{
        glass,
        room::{Below, Card, Curve, Form, Menu, Now, Placed, Room, FOOT, HEAD},
        update::share::{room::Says, ShareState},
        App, Msg,
    },
    icons::{icon, Icon},
    layers::clean_canvas,
    theme::{alpha, boxed, link_paint, pad, ui_font, Btn, Colors},
};
use iced::{
    alignment,
    font::Weight,
    widget::{
        button, canvas, column, container, mouse_area, row, text::Wrapping, tooltip, Space, Stack,
    },
    Alignment, Length, Point, Size, Theme,
};
pub(super) use lists::WIDTH as LISTS_WIDTH;

use lights::{lit, Board, Core, Lamp, Mine, Thread, Threads};
use sauron::share::{crypto::format_pin, format_eta, PeerInfo, TransferState};
use std::time::Instant;

/// The page's one solid button: what comes next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    /// The text is written.
    Text,
    /// Send to who's picked.
    Send,
    /// Take this offer.
    Accept(u64),
    /// Choose what to send.
    Choose,
}

/// What comes next, if one thing does: a code sends by itself, and anybody
/// can be pressed.
fn next(share: &ShareState) -> Option<Next> {
    if share.room.menu == Some(Menu::Text) {
        return Some(Next::Text);
    }
    match (share.card(), share.below()) {
        (Some(Card::Send), _) => Some(Next::Send),
        (Some(_), _) => None,
        (None, Below::Offer(id)) => Some(Next::Accept(id)),
        (None, Below::Choose) => Some(Next::Choose),
        _ => None,
    }
}

/// Somebody's name, or their post when they hide it.
fn named(peer: &PeerInfo) -> &str {
    if peer.user.trim().is_empty() {
        &peer.host
    } else {
        &peer.user
    }
}

/// `names`, as one says them: three at most.
fn all_of(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_string(),
        [one, two] => format!("{one} and {two}"),
        [one, two, three] => format!("{one}, {two} and {three}"),
        [one, two, rest @ ..] => format!("{one}, {two} and {} more", rest.len()),
    }
}

fn pencil(k: Colors, much: f32) -> iced::Color {
    alpha(k.text, much)
}

impl App {
    /// Who somebody of `ip` is, wherever they're still known from.
    fn who(&self, ip: std::net::IpAddr) -> &str {
        let share = &self.share;
        let near = share.peers.iter().find(|p| p.ip == ip);
        near.or(share.pin_target.as_ref().filter(|p| p.ip == ip))
            .map_or("them", named)
    }

    /// The look of the button that does `what`: solid when that's next.
    fn share_btn(&self, what: Next) -> Btn {
        if next(&self.share) == Some(what) {
            Btn::Primary
        } else {
            Btn::Push
        }
    }

    pub(in crate::app::view) fn share(&self, k: Colors) -> El<'_> {
        let form = self.share_form();
        // Not followed yet (a page drawn before any message): they're there.
        let mut fresh = Room::new();
        let room = if self.share.room.is(form) {
            &self.share.room
        } else {
            let to = Now {
                form,
                own: &self.share.local_host,
                peers: &self.share.peers,
                must: &|p| self.share.says(p).is_some(),
                receiving: self.share.receiving,
                card: self.share.card(),
                below: self.share.below(),
                still: true,
            };
            fresh.follow(&to, Instant::now());
            &fresh
        };
        let now = Instant::now();
        let gap = if form.height < 420. { 12. } else { 18. };
        let page = column![
            self.share_header(k, form),
            Space::new().height(gap),
            self.share_room(k, room, form, now),
            Space::new().height(if form.small { 9. } else { 12. }),
            self.share_receive(k, form),
        ];
        // Pressed beside them, what's open closes.
        let open = self.share.room.menu.is_some() || self.share.room.looking.is_some();
        let page = mouse_area(container(page).width(form.width));
        let page = if open {
            page.on_press(Msg::ShareMenu(None))
        } else {
            page
        };
        container(page).width(Length::Fill).into()
    }

    fn share_header(&self, k: Colors, form: Form) -> El<'_> {
        let share = &self.share;
        // What the room shows already isn't said twice.
        let waits = share.waiting_text();
        let read = match share.card() {
            Some(Card::Failed(id)) => match share.transfer(id).map(|t| &t.state) {
                Some(TransferState::Failed(why)) => share.banner_is(why),
                _ => false,
            },
            Some(Card::Code(_)) => share.pin_error.as_ref().is_some_and(|e| share.banner_is(e)),
            _ => false,
        };
        let said = share.banner.as_ref().filter(|(text, bad)| {
            if *bad {
                !read
            } else {
                Some(text.as_str()) != waits
            }
        });
        let sub: El = match said {
            Some((text, bad)) => {
                let ink = if *bad { k.danger } else { k.secondary };
                let whose = share.failure_said(text).filter(|_| *bad);
                let text = whose.unwrap_or_else(|| text.clone());
                let line = row![
                    one_line_then(&text, 14., ink),
                    icon_btn(k, Icon::X, 11, Some(Msg::ShareHush)),
                ]
                .spacing(6)
                .align_y(Alignment::Center);
                // Cut short in a narrow window: whole when pointed at.
                let whole = container(label(&text, 12, k.tooltip_text))
                    .padding([6, 10])
                    .max_width(420)
                    .style(boxed(k.tooltip, k.tooltip_edge, 1., 8.));
                tooltip(line, whole, tooltip::Position::Bottom)
                    .gap(4)
                    .into()
            }
            None => label(
                "Straight to someone near you. Only they can open it.",
                14,
                k.secondary,
            )
            .wrapping(Wrapping::None)
            .into(),
        };
        let small = form.height < 420.;
        let words = column![
            serif("Share", if small { 34. } else { 40. }, k.text),
            container(sub)
                .height(20)
                .padding(pad(0., 4., 0., 1.))
                .clip(true),
        ];
        let mut links = row![].spacing(6).align_y(Alignment::Center);
        if !share.transfers.is_empty() {
            let going = share.transfers.iter().filter(|t| {
                matches!(
                    t.state,
                    TransferState::Connecting
                        | TransferState::WaitingAccept
                        | TransferState::Active { .. }
                )
            });
            links = links.push(quiet_link(k, "Transfers", Some(Msg::ShareTransfers)));
            match going.count() {
                0 => (),
                n => links = links.push(count_pill(k, n)),
            }
        }
        if !share.peers.is_empty() {
            let everyone = btn(
                k,
                Btn::Plain,
                Some(Icon::List),
                "Everyone",
                Some(Msg::ShareEveryone),
            )
            .padding([5, 4])
            .style(link_paint(k, true));
            links = links.push(everyone);
        }
        row![container(words).width(Length::Fill), links]
            .spacing(16)
            .align_y(Alignment::End)
            .into()
    }

    fn share_room(&self, k: Colors, room: &Room, form: Form, now: Instant) -> El<'_> {
        let (light, lift) = (room.light(now), room.lift(now));
        let you = form.you();
        let more = light.max(lift);
        let mut behind = vec![
            Lamp::room(k, form, false, 1.),
            Lamp::room(k, form, true, more),
        ];
        if let Some(t) = room.ripple(now) {
            let wide = 0.08 + 1.17 * (1. - (1. - t).powi(2));
            let reach = if form.small {
                (720., 520.)
            } else {
                (900., 700.)
            };
            let size = Size::new(reach.0 * wide, reach.1 * wide);
            behind.push(Lamp::ring(k, you, size, 0.95 * (1. - t)));
        }
        let backdrop = Board::new(form, behind).view();

        let threads = canvas(Threads {
            all: self.share_threads(room, form, now),
            dark: k.dark,
        })
        .width(form.width)
        .height(form.height);

        let mut board = Board::new(form, Vec::new());
        for placed in &room.placed {
            let at = placed.at(now);
            let corner = Point::new(at.x - form.person() / 2., at.y - HEAD);
            board.put(corner, self.share_person(k, room, placed, form, now));
        }
        if room.more > 0 {
            let at = form.rest();
            let corner = Point::new(at.x - form.person() / 2., at.y - HEAD);
            board.put(corner, the_rest(k, room.more, form));
        }
        let mine = self.put_you(&mut board, k, room, form, now);

        let mut layers = Stack::new()
            .push(backdrop)
            .push(clean_canvas(threads))
            .push(board.view())
            // Apart from the people: who comes or goes changes nothing for
            // the hand that holds it.
            .push(mine)
            .push(self.share_under(k, room, form, now));
        // Always as many layers, so the field with the cursor keeps it.
        layers = layers.push(if self.share.peers.is_empty() {
            self.share_nobody(k, form)
        } else {
            Space::new().into()
        });
        layers = layers.push(self.share_menu(k, room, form, now));
        glass::panel(k, 20., None, layers)
    }

    /// A thread to everybody picked, and to who something goes to or comes
    /// from; and the one being pulled.
    fn share_threads(&self, room: &Room, form: Form, now: Instant) -> Vec<Thread> {
        let picks = self.share.picks();
        let seats: Vec<Point> = room
            .placed
            .iter()
            .filter(|p| !p.leaving())
            .map(|p| p.at(now))
            .chain((room.more > 0).then(|| form.rest()))
            .collect();
        let to = |at: Point, here: bool| -> Curve {
            let others: Vec<Point> = seats
                .iter()
                .copied()
                .filter(|s| s.distance(at) > 1.)
                .collect();
            crate::app::room::thread(&form, at, &others, here)
        };
        let mut all = Vec::new();
        for p in &room.placed {
            let says = self.share.says(&p.peer);
            let (far, moves, here) = match says {
                Some(Says::Going { part, here, .. }) => (part.unwrap_or(0.), part.is_some(), here),
                Some(Says::Offers(_)) => (0., false, true),
                Some(Says::Sent { .. }) => (1., false, false),
                _ if picks.contains(&p.peer.ip) => (0., false, false),
                _ => continue,
            };
            all.push(Thread {
                curve: to(p.at(now), here),
                far,
                moves,
                level: p.there(now),
            });
        }
        if let Some(pull) = room.pull {
            let seat = |ip| room.placed.iter().find(|p| p.peer.ip == ip);
            let at = pull.to.and_then(seat).map_or(pull.at, |p| p.seat);
            if at.distance(form.you()) > form.disc() {
                all.push(Thread {
                    curve: crate::app::room::thread(&form, at, &[], false),
                    far: 0.,
                    moves: false,
                    level: 1.,
                });
            }
        }
        all
    }

    /// One person: a light, with their name and what goes on over it.
    fn share_person(
        &self,
        k: Colors,
        room: &Room,
        placed: &Placed,
        form: Form,
        now: Instant,
    ) -> El<'static> {
        let (share, peer) = (&self.share, &placed.peer);
        let says = share.says(peer);
        let picked = share.picks().contains(&peer.ip);
        let aimed = room.pull.is_some_and(|pull| pull.to == Some(peer.ip));
        let (zone, _) = crate::app::room::nearness(&share.local_host, &peer.host);
        // Asked about somebody: the others step back.
        let asked = matches!(share.card(), Some(Card::Code(_) | Card::Send));
        let back = asked && !picked && !matches!(says, Some(Says::Going { .. } | Says::Failed(_)));
        let there = placed.there(now) * if back { 0.7 } else { 1. };
        let k = k.faded(there);

        // As much as fits beside the others.
        let most = if form.small { 19 } else { 22 };
        let (words, loud, short) = says_of(share, peer, says, zone, most);
        let bad = matches!(says, Some(Says::Failed(_)));
        let dim = if peer.receiving { 1. } else { 0.8 };
        let name = truncate_tail(named(peer), if form.small { 15 } else { 17 });
        let cut = short || name != named(peer);
        let mut top = row![iced::widget::text(name)
            .size(13.5)
            .line_height(1.3)
            .font(ui_font(if peer.receiving {
                Weight::Semibold
            } else {
                Weight::Medium
            }))
            .color(pencil(k, dim))
            .wrapping(Wrapping::None)]
        .spacing(4)
        .align_y(Alignment::Center);
        if share.verified_pins.contains_key(&peer.ip) {
            top = top.push(icon(Icon::Key, 11).color(pencil(k, 0.7)));
        }
        let under = iced::widget::text(words)
            .size(12)
            .line_height(1.3)
            .font(ui_font(if loud {
                Weight::Semibold
            } else {
                Weight::Normal
            }))
            .color(if bad {
                k.danger
            } else if loud {
                k.text
            } else {
                pencil(k, if peer.receiving { 0.74 } else { 0.66 })
            })
            .wrapping(Wrapping::None);
        let middle = |one: El<'static>| container(one).center_x(Length::Fill).clip(true);
        let sent = matches!(says, Some(Says::Sent { .. }));
        let tick: El = if picked || sent {
            icon(Icon::Check, 15)
                .color(alpha(lights::ON_LIGHT, there))
                .into()
        } else {
            Space::new().into()
        };
        let body = column![
            middle(top.into()).height(18),
            middle(under.into()).height(17),
            container(tick)
                .center_x(Length::Fill)
                .align_y(alignment::Vertical::Center)
                .height(2. * (HEAD + FOOT - 3. - 35. - FOOT)),
        ]
        .padding(pad(3., 0., 0., 0.));
        let face = button(body)
            .padding(0)
            .width(form.person())
            .height(HEAD + FOOT)
            .on_press_maybe((!placed.leaving()).then_some(Msg::SharePress(peer.ip)))
            .style(|_: &Theme, _| button::Style::default());

        let at = Point::new(form.person() / 2., HEAD);
        let mut lamps = Vec::new();
        if peer.receiving || says.is_some() {
            let (scale, level) = match says {
                Some(Says::Going { part, .. }) => {
                    let part = part.unwrap_or(0.);
                    (0.9 + 0.35 * part, 0.45 + 0.55 * part)
                }
                Some(Says::Sent { id, .. }) => match room.bloom(id, now) {
                    // It opens as the last of it arrives, and rests.
                    Some(t) if t < 0.3 => (1.2 + 2.7 * t, 1.),
                    Some(t) => (2. - (t - 0.3) / 0.7, 1. - 0.38 * (t - 0.3) / 0.7),
                    None => (1., 0.62),
                },
                _ if picked || aimed => (1.05, 1.),
                _ => (1., 0.62),
            };
            lamps
                .push(Lamp::halo(k, zone, at, scale, level * there).pointed(level.max(1.) * there));
        }
        let core = if picked || aimed {
            Core::Picked
        } else if peer.receiving || says.is_some() {
            Core::Lit
        } else {
            Core::Off
        };
        lamps.push(Lamp::core(k, core, zone, at, there));
        let face = lit(face, lamps);
        if !cut || placed.leaving() {
            return face;
        }
        let all = if peer.user.trim().is_empty() {
            format!("{} · {}", peer.host, peer.relation)
        } else {
            format!("{} · {} · {}", named(peer), peer.host, peer.relation)
        };
        let whole = container(label(all, 12, k.tooltip_text))
            .padding([5, 9])
            .style(boxed(k.tooltip, k.tooltip_edge, 1., 8.));
        tooltip(face, whole, tooltip::Position::Top).gap(2).into()
    }

    /// Your light: how much you hold, or an arrow. And what's pressed and
    /// pulled there.
    fn put_you<'a>(
        &'a self,
        board: &mut Board<'a>,
        k: Colors,
        room: &Room,
        form: Form,
        now: Instant,
    ) -> El<'a> {
        let (you, wide) = (form.you(), form.disc());
        let light = room.light(now);
        let bright = light.max(room.lift(now));
        let area = Size::new(wide, wide);
        let at = Point::new(you.x - wide / 2., you.y - wide / 2.);
        let middle = Point::new(wide / 2., wide / 2.);
        let share = &self.share;
        let mut lamps = vec![
            Lamp::glow(k, middle, wide + 180., 0.45 + 0.55 * bright).pointed(1.),
            Lamp::you(k, false, middle, wide, 1.),
            Lamp::you(k, true, middle, wide, light),
        ];
        if let Some(t) = room.arrival(now) {
            // Something has just arrived.
            let level = if t < 0.25 { t * 4. } else { (1. - t) / 0.75 };
            lamps.push(Lamp::glow(k, middle, 308. * (0.4 + t), 1.3 * level));
        }
        let holds = share.has_ready_payload();
        let inside: El = if holds && share.text_mode {
            icon(Icon::FileText, 24).color(lights::ON_LIGHT).into()
        } else if holds {
            serif(
                share.staged.len(),
                if form.small { 23. } else { 27. },
                lights::ON_LIGHT,
            )
            .into()
        } else {
            lamps.push(Lamp::arrow(k, middle, if form.small { 22. } else { 26. }));
            Space::new().into()
        };
        let face = container(inside).center(area.width);
        board.put(at, lit(face, lamps));
        let mine = Mine {
            you,
            wide,
            tap: if holds {
                Msg::ShareMenu(Some(Menu::Held))
            } else {
                Msg::ShareChooseFiles
            },
        };
        let mut hand = Board::new(form, Vec::new());
        hand.put(at, mine.view());
        hand.view()
    }

    /// Nobody is there yet.
    fn share_nobody(&self, k: Colors, form: Form) -> El<'_> {
        let look = share_check(self, k, Btn::Push);
        let words = column![
            serif(
                "Nobody near you yet",
                if form.small { 25. } else { 30. },
                k.text
            ),
            label(
                "People show up here when Share is open on their post.",
                14,
                pencil(k, 0.8),
            ),
            container(
                row![
                    look,
                    btn(k, Btn::Push, None, "Find a post", Some(Msg::ShareEveryone)),
                ]
                .spacing(8)
            )
            .padding(pad(if form.small { 5. } else { 12. }, 0., 0., 0.)),
        ]
        .spacing(4)
        .align_x(Alignment::Center);
        container(words)
            .center_x(Length::Fill)
            .padding(pad(if form.small { 22. } else { 70. }, 0., 0., 0.))
            .into()
    }

    /// Receiving: its switch, your code, and where files go.
    fn share_receive(&self, k: Colors, form: Form) -> El<'_> {
        let share = &self.share;
        let on = share.receiving;
        let mut line = row![
            switch(
                k,
                on,
                22,
                self.flip("share_receive"),
                Msg::ShareToggleReceive
            ),
            column![
                strong("Receive", 14, k.text),
                one_line(
                    if on {
                        "Turns off after 15 idle minutes"
                    } else {
                        "Off, so nobody can send to you"
                    },
                    12.5,
                    pencil(k, 0.74),
                    None,
                ),
            ]
            .width(Length::Fill),
        ]
        .spacing(if form.small { 12 } else { 14 })
        .align_y(Alignment::Center);
        if on {
            let copied = share
                .pin_copied_at
                .is_some_and(|at| at.elapsed().as_secs_f32() < 1.8);
            let code = |copied: bool| -> El<'_> {
                if copied {
                    strong("Copied", 14, k.success).into()
                } else {
                    serif(format_pin(&share.pin), 25., k.text)
                        .line_height(1.2)
                        .into()
                }
            };
            let code = button(steady(code(copied), [code(!copied)]))
                .padding([2, 10])
                .on_press(Msg::ShareCopyPin)
                .style(crate::theme::icon_paint(k));
            line = line.push(
                row![
                    label("Your code", 13, pencil(k, 0.78)),
                    code,
                    icon_btn(k, Icon::Refresh, 13, Some(Msg::ShareRotatePin)),
                ]
                .spacing(2)
                .align_y(Alignment::Center),
            );
        }
        // It always opens: another place can be chosen when the Vault can't
        // be opened.
        let place = {
            let locked = self.share_vault_locked();
            let vault = self.share_uses_vault();
            let dir = self.share_effective_save_dir();
            let folder = dir
                .file_name()
                .map_or_else(|| dir.display().to_string(), |n| n.to_string_lossy().into());
            let name = if locked {
                "Vault locked".to_string()
            } else if vault {
                "Your Vault".to_string()
            } else {
                truncate_middle(&folder, if form.small { 16 } else { 22 })
            };
            button(
                row![
                    icon(
                        if locked {
                            Icon::Lock
                        } else if vault {
                            Icon::ShieldLock
                        } else {
                            Icon::Folder
                        },
                        13
                    ),
                    iced::widget::text(name)
                        .size(13)
                        .font(ui_font(Weight::Semibold)),
                    mini_glyph(MiniKind::Chevron(1.), 12., k.secondary),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([7, 8])
            .on_press(Msg::ShareMenu(Some(Menu::Save)))
            .style(link_paint(k, true))
        };
        let line = line.push(place);
        let light = container(line)
            .align_y(alignment::Vertical::Center)
            .width(Length::Fill)
            .height(if form.small { 52 } else { 62 })
            .padding(pad(
                0.,
                if form.small { 8. } else { 12. },
                0.,
                if form.small { 16. } else { 20. },
            ));
        glass::panel(k, 18., None, light)
    }
}

/// "Check again", off while it does.
fn share_check<'a>(app: &App, k: Colors, kind: Btn) -> button::Button<'a, Msg> {
    let looks = app
        .share
        .last_refresh
        .is_some_and(|at| at.elapsed().as_secs_f32() < 1.2);
    btn_steady(
        k,
        kind,
        Some(Icon::Refresh),
        if looks { "Checking…" } else { "Check again" },
        &["Check again", "Checking…"],
        (!looks).then_some(Msg::ShareRefreshPeers),
    )
}

/// What's said under somebody's name, whether it's news, and whether some of
/// it is missing.
fn says_of(
    share: &ShareState,
    peer: &PeerInfo,
    says: Option<Says>,
    zone: u8,
    most: usize,
) -> (String, bool, bool) {
    let state = |id| share.transfer(id).map(|t| &t.state);
    let news = match says {
        Some(Says::Offers(_)) => "wants to send".into(),
        Some(Says::Failed(id)) => match share.transfer(id) {
            Some(t) if t.direction == sauron::share::TransferDirection::Receive => "stopped".into(),
            _ => "not sent".into(),
        },
        Some(Says::Sent { left: 0, .. }) => "sent".into(),
        Some(Says::Sent { left, .. }) => format!("sent, {left} left out"),
        Some(Says::LeftOut(id)) => {
            let left = share.transfer(id).map_or(0, |t| t.left_out.len());
            format!("sent, {left} left out")
        }
        Some(Says::Going { id, part, here }) => match (state(id), part) {
            (Some(TransferState::WaitingAccept), _) => "waiting for a yes".into(),
            (_, None) if here => "getting ready".into(),
            (_, None) => "checking the code".into(),
            (_, Some(part)) => {
                let much = format!("{}%", (part * 100.).floor());
                if here {
                    format!("to you · {much}")
                } else {
                    let left = share.transfer(id).and_then(time_left);
                    left.map_or(much.clone(), |left| format!("{much} · {left}"))
                }
            }
        },
        None if !peer.receiving => return ("not receiving".into(), false, false),
        // Hidden: the post is their name already.
        None if peer.user.trim().is_empty() => return (peer.relation.clone(), false, false),
        None if zone == 1 => return (peer.host.clone(), false, false),
        None => {
            let both = format!("{} · {}", peer.host, peer.relation);
            if both.chars().count() <= most {
                return (both, false, false);
            }
            // The post tells two people of the same name apart.
            return (truncate_tail(&peer.host, most), false, true);
        }
    };
    (news, true, false)
}

/// How long a transfer still takes, shortly.
fn time_left(t: &crate::app::update::share::ShareTransfer) -> Option<String> {
    let TransferState::Active {
        done_bytes,
        bytes_per_sec,
    } = t.state
    else {
        return None;
    };
    let left = format_eta(t.total_bytes.saturating_sub(done_bytes), bytes_per_sec);
    let left = left.trim_start_matches("about ");
    (!left.is_empty()).then(|| left.to_string())
}

/// Those there's no room for: a few small lights, and how many.
fn the_rest(k: Colors, more: usize, form: Form) -> El<'static> {
    let body = column![
        strong(format!("{more} more"), 13, k.text),
        label("open the list", 12, pencil(k, 0.74)),
    ]
    .align_x(Alignment::Center);
    let face = button(container(body).center_x(Length::Fill))
        .padding(pad(3., 0., 0., 0.))
        .width(form.person())
        .height(HEAD + FOOT)
        .on_press(Msg::ShareEveryone)
        .style(|_: &Theme, _| button::Style::default());
    let at = Point::new(form.person() / 2., HEAD);
    let mut lamps = vec![Lamp::halo(k, 1, at, 1., 0.4).pointed(0.9)];
    for (x, y, wide) in [
        (-10., -6., 8.),
        (8., -8., 10.),
        (1.5, 7.5, 11.),
        (15., 3., 6.),
        (-18., 7., 6.),
    ] {
        let spot = Point::new(at.x + x, at.y + y);
        lamps.push(Lamp::halo(k, 1, spot, wide / 60., 1.));
        lamps.push(Lamp::halo(k, 1, spot, wide / 90., 1.));
    }
    lit(face, lamps)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::update::share::ShareTransfer;
    use sauron::share::TransferDirection;

    #[test]
    fn one_button_at_most_is_solid() {
        let mut share = ShareState::new(std::path::Path::new("/home/me"), &Default::default());
        assert_eq!(next(&share), Some(Next::Choose));
        // Somebody picked, but nothing to send them yet.
        let post = PeerInfo {
            host: "c1r2p3".into(),
            user: "someone".into(),
            ip: std::net::Ipv4Addr::new(10, 11, 2, 3).into(),
            tcp_port: 4242,
            relation: "cluster 1".into(),
            receiving: true,
        };
        share.peers.push(post.clone());
        share.selected_peers.insert(post.ip);
        assert_eq!(next(&share), Some(Next::Choose));

        share.text_mode = true;
        share.room.open(Some(Menu::Text));
        assert_eq!(next(&share), Some(Next::Text));
        share.set_text("ls -l".into());
        share.room.open(None);
        assert_eq!(next(&share), Some(Next::Send));
        share.selected_peers.clear();
        assert_eq!(next(&share), None, "anybody can be next");

        share.selected_peers.insert(post.ip);
        share.pin_target = Some(post);
        assert_eq!(next(&share), None, "the sixth number sends");

        // An offer waits for that, then the oldest is first.
        for id in [4, 2] {
            share.transfers.push(ShareTransfer {
                id,
                direction: TransferDirection::Receive,
                peer_host: "c1r2p3".into(),
                peer_ip: None,
                name: "notes.txt".into(),
                is_dir: false,
                is_text: false,
                file_count: 1,
                total_bytes: 10,
                left_out: Vec::new(),
                state: TransferState::PendingAccept,
            });
        }
        assert_eq!(next(&share), None);
        share.pin_target = None;
        share.selected_peers.clear();
        assert_eq!(next(&share), Some(Next::Accept(2)));
        share.transfers[1].state = TransferState::Connecting;
        assert_eq!(next(&share), Some(Next::Accept(4)));
    }

    #[test]
    fn names_are_said_as_one_says_them() {
        assert_eq!(all_of(&["Ines"]), "Ines");
        assert_eq!(all_of(&["Ines", "Sami"]), "Ines and Sami");
        assert_eq!(all_of(&["Ines", "Sami", "Noor"]), "Ines, Sami and Noor");
        assert_eq!(all_of(&["a", "b", "c", "d"]), "a, b and 2 more");
    }
}
