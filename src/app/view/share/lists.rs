//! What's one press away: everybody on Share, to look for and pick; and
//! what was sent and received.

use super::{lights, named, share_check, under};
use crate::{
    app::{
        update::share::{
            room::{Says, FIND_FIELD},
            ShareTransfer,
        },
        view::{widgets::*, El, BAR},
        App, Msg,
    },
    icons::{icon, Icon},
    theme::{alpha, boxed, fill, link_paint, pad, rail, slim, ui_font, Btn, Colors},
};
use iced::{
    font::Weight,
    widget::{button, column, container, row, scrollable, text::Wrapping, Column, Space},
    Alignment, Color, Length, Theme,
};
use sauron::share::{
    format_bytes, left_out_text, parse_post_coords, PeerInfo, TransferDirection, TransferState,
};

/// How wide both are.
pub(in crate::app::view) const WIDTH: f32 = 520.;

impl App {
    /// How tall the rows can be in this window, with `around` them.
    fn share_rows_height(&self, around: f32) -> f32 {
        (self.window_size.height - BAR - 24. - 20. - around).clamp(120., 380.)
    }

    /// The top of both: a title, something about it, and the way out.
    fn share_list_head(
        &self,
        k: Colors,
        title: &'static str,
        more: Option<El<'static>>,
    ) -> El<'static> {
        let mut head = row![serif(title, 27., k.text), fill_w()]
            .spacing(8)
            .align_y(Alignment::Center);
        if let Some(more) = more {
            head = head.push(more);
        }
        head.push(icon_btn(k, Icon::X, 13, Some(Msg::Close))).into()
    }

    pub(in crate::app::view) fn share_everyone(&self, k: Colors) -> El<'_> {
        let share = &self.share;
        let asked = share.add_host.trim().to_lowercase();
        let own = &share.local_host;
        let mut hits: Vec<(u8, u32, &PeerInfo)> = share
            .peers
            .iter()
            .filter(|p| {
                asked.is_empty()
                    || p.user.to_lowercase().contains(&asked)
                    || p.host.to_lowercase().contains(&asked)
            })
            .map(|p| {
                let (zone, far) = crate::app::room::nearness(own, &p.host);
                (zone, far, p)
            })
            .collect();
        hits.sort_by_key(|(_, far, p)| (!p.receiving, *far, p.ip));
        let cluster = parse_post_coords(own).map(|(c, _, _)| format!("Cluster {c}"));
        let groups = [
            (0, "Same row".to_string()),
            (1, cluster.unwrap_or_else(|| "Same cluster".into())),
            (2, "Other clusters".to_string()),
        ];
        let picks = share.picks();
        let mut rows = Column::new();
        if hits.is_empty() {
            rows = rows.push(Space::new().height(8));
        }
        for (zone, name) in groups {
            let mut there = hits.iter().filter(|(z, _, _)| *z == zone).peekable();
            if there.peek().is_none() {
                continue;
            }
            rows =
                rows.push(container(strong(name, 12, k.secondary)).padding(pad(12., 10., 3., 10.)));
            for (_, _, peer) in there {
                rows = rows.push(self.share_row(k, peer, zone, picks.contains(&peer.ip)));
            }
        }
        // A post nobody showed yet, in another cluster say: asked for.
        let known = asked == own.to_lowercase()
            || share
                .peers
                .iter()
                .any(|p| p.host.eq_ignore_ascii_case(&asked));
        // Only something shaped like one, or like an address.
        let shaped = parse_post_coords(&asked).is_some() || asked.contains(['.', ':']);
        let post = !known && shaped;
        let looking = share.looking_host.as_deref();
        if post || looking.is_some() {
            let (name, sub) = match looking {
                Some(host) => (format!("Looking for {host}…"), "It can take a moment"),
                None => (
                    format!("Look for {}", truncate_tail(&asked, 30)),
                    "Asks that post, even in another cluster",
                ),
            };
            let look = looking.is_none().then_some(Msg::ShareAddHostSubmit);
            rows = rows.push(share_line(k, 2, true, name, sub.into(), None, look));
        }
        let hint = if asked == own.to_lowercase() && !asked.is_empty() {
            Some("That is this post.")
        } else if hits.is_empty() && !post && looking.is_none() {
            Some(if asked.is_empty() {
                "Nobody near you yet. To reach another cluster, type the post, like c1r6p2."
            } else {
                "Nobody by that name here. To reach another cluster, type the post, like c1r6p2."
            })
        } else if asked.is_empty() {
            Some("Someone in another cluster? Type their post above, like c1r6p2.")
        } else {
            None
        };
        if let Some(hint) = hint {
            rows = rows.push(container(label(hint, 13, k.secondary)).padding([10, 10]));
        }

        let again = share_check(self, k, Btn::Plain)
            .padding([5, 4])
            .style(link_paint(k, true));
        let mut find = field(k, "Name or post, like c1r6p2", &share.add_host)
            .id(FIND_FIELD)
            .on_input(Msg::ShareAddHostChanged)
            .size(14)
            .padding([10, 13]);
        if post {
            find = find.on_submit(Msg::ShareAddHostSubmit);
        }
        let n = picks.len();
        let count = match n {
            0 => "Press people to pick them.".to_string(),
            1 => "1 person picked".to_string(),
            n => format!("{n} people picked"),
        };
        let mut foot = row![label(count, 13, k.secondary).width(Length::Fill)]
            .spacing(8)
            .align_y(Alignment::Center);
        if n > 0 {
            foot = foot.push(quiet_link(k, "Clear", Some(Msg::ShareClearPeerSelection)));
        }
        let ready = share.has_ready_payload() || share.pin_target.is_some();
        foot = foot.push(btn(
            k,
            if n > 0 { Btn::Primary } else { Btn::Push },
            None,
            if n > 0 && ready { "Next" } else { "Done" },
            Some(Msg::Close),
        ));
        // The post wasn't found.
        let wrong: El = match &share.look_error {
            Some(text) => container(label(text, 13, k.danger))
                .padding(pad(8., 0., 0., 2.))
                .into(),
            None => Space::new().into(),
        };
        column![
            self.share_list_head(k, "Everyone", Some(again.into())),
            container(find).padding(pad(10., 0., 0., 0.)),
            wrong,
            // As tall whatever is typed: the buttons stay in place.
            scrollable(container(rows).padding(pad(0., 14., 0., 0.)))
                .height(self.share_rows_height(230.))
                .direction(slim())
                .style(rail(k)),
            container(foot).padding(pad(10., 0., 0., 0.)),
        ]
        .into()
    }

    fn share_row(&self, k: Colors, peer: &PeerInfo, zone: u8, picked: bool) -> El<'static> {
        let share = &self.share;
        let busy = matches!(share.says(peer), Some(Says::Going { .. }));
        let state = if !peer.receiving {
            "not receiving"
        } else if busy {
            "busy"
        } else if share.verified_pins.contains_key(&peer.ip) {
            "code saved"
        } else {
            ""
        };
        let can = peer.receiving && !busy;
        let sub = if peer.user.trim().is_empty() {
            peer.relation.clone()
        } else {
            peer.host.clone()
        };
        let end = row![
            label(state, 12, k.secondary),
            if can {
                tick(k, picked)
            } else {
                Space::new().into()
            },
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        share_line(
            k,
            zone,
            can,
            named(peer).to_string(),
            sub,
            Some(end.into()),
            can.then_some(Msg::ShareTogglePeerSelect(peer.ip)),
        )
    }

    pub(in crate::app::view) fn share_transfers(&self, k: Colors) -> El<'_> {
        let share = &self.share;
        let clear = share
            .has_done()
            .then(|| quiet_link(k, "Clear done", Some(Msg::ShareClearDone)).into());
        let mut rows = Column::new();
        for (i, t) in share.transfers.iter().enumerate() {
            if i > 0 {
                rows = rows.push(hline(k));
            }
            rows = rows.push(container(self.share_transfer(k, t)).padding([11, 2]));
        }
        if share.transfers.is_empty() {
            rows = rows.push(container(label("Nothing yet.", 13, k.secondary)).padding([10, 2]));
        }
        // Why an Accept here did nothing, say: the page's own line is behind.
        // A failed one says it itself.
        let failed = |text: &str| {
            let mut all = share.transfers.iter().map(|t| &t.state);
            all.any(|state| matches!(state, TransferState::Failed(why) if why == text))
        };
        let wrong = share.banner.as_ref();
        let wrong = wrong.filter(|(text, bad)| *bad && !failed(text));
        let taken = if wrong.is_some() { 160. } else { 110. };
        let wrong: El = match wrong {
            Some((text, _)) => container(label(text, 13, k.danger))
                .padding(pad(8., 0., 0., 2.))
                .into(),
            None => Space::new().into(),
        };
        column![
            self.share_list_head(k, "Transfers", clear),
            wrong,
            container(
                scrollable(container(rows).padding(pad(4., 14., 0., 0.)))
                    .direction(slim())
                    .style(rail(k)),
            )
            .max_height(self.share_rows_height(taken)),
        ]
        .into()
    }

    fn share_transfer(&self, k: Colors, t: &ShareTransfer) -> El<'_> {
        let who = self.share_with(t);
        let out = t.direction == TransferDirection::Send;
        let glyph = match (t.is_text, t.is_dir) {
            (false, true) => Icon::Folder,
            _ => Icon::FileText,
        };
        let head = row![
            icon(glyph, 13).color(k.secondary),
            one_line(
                truncate_middle(&t.name, 40),
                14.,
                k.text,
                Some(ui_font(Weight::Semibold))
            ),
            label(
                format!(
                    "{} {}",
                    if out { "to" } else { "from" },
                    truncate_tail(who, 24)
                ),
                13,
                k.secondary
            ),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        let said = |words: String, ink: Color| {
            label(words, 13, ink)
                .wrapping(Wrapping::WordOrGlyph)
                .width(Length::Fill)
        };
        let below = |words: El<'static>, end: Option<El<'static>>| -> El<'static> {
            row![words]
                .extend(end)
                .spacing(12)
                .align_y(Alignment::Center)
                .into()
        };
        let rest: El = match &t.state {
            TransferState::Connecting
            | TransferState::WaitingAccept
            | TransferState::Active { .. } => {
                let stop = quiet_link(k, "Cancel", Some(Msg::ShareCancel(t.id)));
                column![
                    thin_bar(k, under::how_far(t), k.accent, 5.),
                    below(
                        said(under::how_it_goes(t, who), k.secondary).into(),
                        Some(stop.into())
                    ),
                ]
                .spacing(2)
                .into()
            }
            TransferState::PendingAccept => {
                let answer = row![
                    btn(k, Btn::Push, None, "Decline", Some(Msg::ShareDecline(t.id))),
                    btn(k, Btn::Push, None, "Accept", Some(Msg::ShareAccept(t.id))),
                ]
                .spacing(8);
                let size = format_bytes(t.total_bytes);
                below(
                    said(format!("{size}, waiting for your answer"), k.secondary).into(),
                    Some(answer.into()),
                )
            }
            TransferState::Failed(why) => {
                below(said(why.clone(), k.danger).into(), self.share_again(k, t))
            }
            TransferState::Cancelled => below(
                said("Cancelled".into(), k.secondary).into(),
                self.share_again(k, t),
            ),
            TransferState::Done {
                received_text: Some(text),
                ..
            } => {
                let copied = share_copied(self, t.id);
                let start: Vec<&str> = text.trim().lines().take(3).collect();
                let words = container(
                    mono(truncate_tail(&start.join("\n"), 180), k.text).wrapping(Wrapping::None),
                )
                .width(Length::Fill)
                .clip(true);
                let copy = btn_steady(
                    k,
                    Btn::Push,
                    None,
                    if copied { "Copied" } else { "Copy" },
                    &["Copy", "Copied"],
                    Some(Msg::ShareCopyText(t.id)),
                );
                below(words.into(), Some(copy.into()))
            }
            TransferState::Done { saved_to, .. } => {
                let size = format_bytes(t.total_bytes);
                let done = if out { "Sent" } else { "Saved" };
                let open = saved_to.as_ref().map(|to| {
                    let dir = if to.is_dir() {
                        to.clone()
                    } else {
                        to.parent().unwrap_or(to).to_path_buf()
                    };
                    btn(
                        k,
                        Btn::Push,
                        None,
                        "Open folder",
                        Some(Msg::OpenFolder(dir)),
                    )
                    .into()
                });
                // Never only "sent" when some of the folder wasn't.
                match left_out_text(&t.left_out) {
                    Some(left) => below(
                        said(format!("{done}, {size}. {left}"), k.warning).into(),
                        open,
                    ),
                    None => below(said(format!("{done}, {size}"), k.secondary).into(), open),
                }
            }
        };
        column![head, rest].spacing(6).into()
    }
}

fn share_copied(app: &App, id: u64) -> bool {
    app.share.is_text_copied(id)
}

/// A circle, ticked for who's picked.
fn tick(k: Colors, on: bool) -> El<'static> {
    let inside: El = if on {
        icon(Icon::Check, 12).color(Color::WHITE).into()
    } else {
        Space::new().into()
    };
    let (body, edge) = if on {
        (k.accent, k.accent)
    } else {
        (Color::TRANSPARENT, k.control_edge)
    };
    container(inside)
        .center(22)
        .style(boxed(body, edge, 1.5, 11.))
        .into()
}

/// One line of Everyone: a light, two words about them, and what's at the end.
fn share_line(
    k: Colors,
    zone: u8,
    on: bool,
    name: String,
    sub: String,
    end: Option<El<'static>>,
    msg: Option<Msg>,
) -> El<'static> {
    let c = if on {
        lights::hue(k.dark, zone)
    } else {
        k.tertiary
    };
    let c = alpha(c, k.window.a);
    let light = container(dot(c, 13.))
        .center(23)
        .style(fill(alpha(c, if on { 0.17 } else { 0. }), 11.5));
    let ink = if on { k.text } else { k.secondary };
    let words = column![
        one_line(name, 14., ink, Some(ui_font(Weight::Semibold))),
        label(sub, 12, k.secondary),
    ]
    .width(Length::Fill);
    let mut line = row![light, words].spacing(12).align_y(Alignment::Center);
    if let Some(end) = end {
        line = line.push(end);
    }
    button(line)
        .padding([4, 10])
        .width(Length::Fill)
        .on_press_maybe(msg)
        .style(move |_: &Theme, status| {
            let much = match status {
                button::Status::Hovered => 0.07,
                button::Status::Pressed => 0.12,
                _ => 0.,
            };
            button::Style {
                background: Some(alpha(k.text, much).into()),
                border: iced::Border {
                    radius: 12.into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        })
        .into()
}
