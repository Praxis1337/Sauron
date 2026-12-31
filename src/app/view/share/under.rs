//! What's under your light: what you can do next, what's asked, what
//! arrived; and the menus over it.

use super::{all_of, lights, named, time_left, Next};
use crate::{
    app::{
        glass,
        room::{Below, Card, Form, Menu, Room},
        update::share::{
            room::{CODE_FIELD, TEXT_FIELD},
            ShareTransfer,
        },
        view::{widgets::*, El},
        App, Msg, Switch,
    },
    icons::{icon, Icon},
    theme::{alpha, boxed, entry_paint, mix, pad, rail, slim, ui_font, Btn, Colors},
};
use iced::{
    alignment,
    font::Weight,
    widget::{
        button, column, container, opaque, row, scrollable, text_editor, text_input, Column, Row,
        Space,
    },
    Alignment, Length, Theme,
};
use sauron::share::{format_bytes, transfer::free_space_bytes, TransferDirection, TransferState};
use std::time::Instant;

/// A card in the room: what's said under your light sits on one.
fn slab<'a>(k: Colors, round: f32, inside: impl Into<El<'a>>) -> container::Container<'a, Msg> {
    let near = lights::near(k);
    let body = mix(k.group, alpha(near, k.window.a), 0.1);
    container(inside).style(boxed(body, alpha(near, 0.45 * k.window.a), 1., round))
}

/// A line beside or under something.
fn line<'a>(k: Colors, words: impl ToString) -> iced::widget::Text<'a> {
    label(words, 13, alpha(k.text, 0.84))
}

/// The snippet's field, painted like the one-line ones.
fn snippet_paint(k: Colors) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
    move |theme, status| {
        let status = match status {
            text_editor::Status::Focused { is_hovered } => {
                text_input::Status::Focused { is_hovered }
            }
            _ => text_input::Status::Active,
        };
        let entry = entry_paint(k)(theme, status);
        text_editor::Style {
            background: entry.background,
            border: entry.border,
            placeholder: entry.placeholder,
            value: entry.value,
            selection: entry.selection,
        }
    }
}

/// How a transfer goes, in a line.
pub(super) fn how_it_goes(t: &ShareTransfer, who: &str) -> String {
    match &t.state {
        TransferState::Connecting if t.direction == TransferDirection::Send => {
            "Checking the code".into()
        }
        TransferState::Connecting => "Getting ready".into(),
        TransferState::WaitingAccept if t.total_bytes > 0 => format!(
            "{}, waiting for {who} to say yes",
            format_bytes(t.total_bytes)
        ),
        TransferState::WaitingAccept => format!("Waiting for {who} to say yes"),
        TransferState::Active {
            done_bytes,
            bytes_per_sec,
        } => {
            let mut said = format!(
                "{} of {}",
                format_bytes(*done_bytes),
                format_bytes(t.total_bytes)
            );
            if *bytes_per_sec > 0 {
                said += &format!(" · {}/s", format_bytes(*bytes_per_sec));
            }
            if let Some(left) = time_left(t) {
                said += &format!(" · {left}");
            }
            said
        }
        _ => String::new(),
    }
}

/// What a send left out, short enough for the card. Transfers has all of it.
fn few_left_out(names: &[String]) -> String {
    let short = |name: &String| truncate_middle(name, 34);
    let said = match names {
        [] => return "The rest arrived.".into(),
        [one] => short(one),
        [one, two] => format!("{} and {}", short(one), short(two)),
        [one, rest @ ..] => format!("{} and {} more", short(one), rest.len()),
    };
    format!("{} left out: {said}. The rest arrived.", names.len())
}

/// How far it is, from 0 to 1.
pub(super) fn how_far(t: &ShareTransfer) -> f32 {
    match t.state {
        TransferState::Active { done_bytes, .. } if t.total_bytes > 0 => {
            (done_bytes as f32 / t.total_bytes as f32).clamp(0., 1.)
        }
        _ => 0.,
    }
}

impl App {
    /// Who a transfer is with.
    pub(super) fn share_with<'a>(&'a self, t: &'a ShareTransfer) -> &'a str {
        let peer = self.share.peers.iter().find(|p| match t.peer_ip {
            Some(ip) => ip == p.ip,
            None => p.host == t.peer_host,
        });
        peer.map_or(&t.peer_host, named)
    }

    /// Everybody picked, by name, the one asked about first.
    fn share_picked(&self) -> Vec<&str> {
        let asked = self.share.pin_target.as_ref().map(|p| p.ip);
        let others = self.share.picks();
        let others = others.into_iter().filter(|ip| Some(*ip) != asked);
        asked
            .into_iter()
            .chain(others)
            .map(|ip| self.who(ip))
            .collect()
    }

    /// What you hold, and how much of it.
    fn share_held(&self) -> (String, String) {
        let share = &self.share;
        if share.text_mode {
            let lines = share.text_input.trim().lines().count();
            let lines = format!("{lines} line{}", if lines == 1 { "" } else { "s" });
            return ("Your text".into(), lines);
        }
        let Some(first) = share.staged.first() else {
            return Default::default();
        };
        let name = truncate_middle(&first.name, 28);
        let name = match share.staged.len() {
            1 => name,
            n => format!("{name} and {} more", n - 1),
        };
        // A folder's size isn't known until it's sent: it's said apart.
        let size = share.staged.iter().filter_map(|s| s.size).sum::<u64>();
        let folders = share.staged.iter().filter(|s| s.is_dir).count();
        let size = match folders {
            0 => format_bytes(size),
            1 if share.staged.len() == 1 => "folder".into(),
            n if share.staged.len() == n => format!("{n} folders"),
            1 => format!("{} and a folder", format_bytes(size)),
            n => format!("{} and {n} folders", format_bytes(size)),
        };
        (name, size)
    }

    pub(super) fn share_under(&self, k: Colors, room: &Room, form: Form, now: Instant) -> El<'_> {
        // The text's menu is over all of this.
        if self.share.room.menu == Some(Menu::Text) {
            return Space::new().into();
        }
        let card = self.share.card();
        let below = self.share.below();
        let small = form.small;
        let mut all = Column::new()
            .align_x(Alignment::Center)
            .width(Length::Fill)
            .spacing(if small { 5 } else { 8 });
        let from_you = |big: f32, less: f32| form.you().y + if small { less } else { big };
        // Dropped or pulled right now: only that is said.
        let shown = card.filter(|_| below == Below::Asked);
        let top = if let Some(card) = shown {
            let k = k.faded(room.card_in(now));
            all = all.push(self.share_card(k, card, form));
            if matches!(card, Card::Code(_) | Card::Send) {
                all = all.push(line(k, self.share_hint()));
            }
            from_you(48., 36.)
        } else {
            let own = if self.c.share_hide_user {
                format!("{} · name hidden", self.share.local_host)
            } else {
                self.share.local_host.clone()
            };
            let you = row![
                strong("You", 13, k.text),
                label(own, 13, alpha(k.text, 0.8)),
            ]
            .spacing(6);
            all = all.push(container(you).height(if small { 18 } else { 22 }));
            let k = k.faded(room.below_in(now));
            all = all.push(self.share_place(k, below, form));
            from_you(43., 34.)
        };
        column![Space::new().height(top), all].into()
    }

    /// What the card doesn't say: who else, and what they get.
    fn share_hint(&self) -> String {
        let names = self.share_picked();
        let who = all_of(&names);
        if self.share.sends_its_own() {
            // Not to whoever else is picked by now.
            let to = self.share.gets_the_same();
            let to: Vec<&str> = to.into_iter().map(|ip| self.who(ip)).collect();
            let who = all_of(&to);
            let what = self.share.asked_payload_name().unwrap_or_default();
            return format!("{} goes to {who}.", truncate_middle(&what, 36));
        }
        if names.len() > 1 {
            format!("For {who}.")
        } else {
            "Press someone else to add them.".into()
        }
    }

    fn share_place(&self, k: Colors, below: Below, form: Form) -> El<'_> {
        let share = &self.share;
        let gap = if form.small { 4 } else { 8 };
        let with = |thing: El<'static>, said: String| -> El<'static> {
            column![thing, line(k, said)]
                .spacing(gap)
                .align_x(Alignment::Center)
                .into()
        };
        match below {
            Below::Asked => Space::new().into(),
            Below::Drop => container(line(k, "Let go anywhere."))
                .padding([9, 0])
                .into(),
            Below::Pull => {
                let to = share.room.pull.and_then(|pull| pull.to);
                let said = to.map_or("Pull it to a person.".to_string(), |ip| {
                    format!("Let go to pick {}.", self.who(ip))
                });
                container(line(k, said)).padding([9, 0]).into()
            }
            Below::Offer(id) => match share.transfer(id) {
                Some(t) => self.share_offer(k, t, form),
                None => Space::new().into(),
            },
            Below::Note(id) => match share.transfer(id) {
                Some(t) => self.share_note(k, t, form),
                None => Space::new().into(),
            },
            Below::Held => {
                let (name, size) = self.share_held();
                let glyph = match share.staged.first() {
                    Some(first) if !share.text_mode && first.is_dir => Icon::Folder,
                    _ => Icon::FileText,
                };
                let open = button(
                    row![
                        icon(glyph, 13).color(k.accent),
                        strong(name, 13, k.text),
                        label(size, 13, alpha(k.text, 0.78)),
                        mini_glyph(MiniKind::Chevron(1.), 12., k.secondary),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding([5, 11])
                .on_press(Msg::ShareMenu(Some(Menu::Held)))
                .style(crate::theme::icon_paint(k));
                let pill = slab(
                    k,
                    19.,
                    row![open, icon_btn(k, Icon::X, 12, Some(Msg::ShareClearStaged))]
                        .align_y(Alignment::Center),
                )
                .padding(pad(4., 7., 4., 4.));
                let said = if share.peers.is_empty() {
                    "It waits here until someone shows up."
                } else {
                    "Now press who gets it."
                };
                with(pill.into(), said.into())
            }
            Below::Choose => {
                let free = !share.choosing;
                let ways = row![
                    btn(
                        k,
                        Btn::Push,
                        Some(Icon::FileText),
                        "Text",
                        Some(Msg::ShareToggleTextMode(true))
                    ),
                    btn(
                        k,
                        Btn::Push,
                        Some(Icon::Folder),
                        "Folder",
                        free.then_some(Msg::ShareChooseFolder)
                    ),
                    btn(
                        k,
                        self.share_btn(Next::Choose),
                        None,
                        "Choose files",
                        free.then_some(Msg::ShareChooseFiles)
                    ),
                ]
                .spacing(8);
                let names = self.share_picked();
                let said = if names.is_empty() {
                    "Or drop something anywhere in the room.".into()
                } else {
                    format!("Choose what to send to {}.", all_of(&names))
                };
                with(ways.into(), said)
            }
        }
    }

    /// Two lines, and what can be done about them.
    fn share_slab<'a>(&self, k: Colors, form: Form, words: El<'a>, buttons: Vec<El<'a>>) -> El<'a> {
        let words = container(words).width(Length::Fill).clip(true);
        let small = form.small;
        let buttons = Row::with_children(buttons)
            .spacing(8)
            .align_y(Alignment::Center);
        let inside = row![words, buttons]
            .spacing(if small { 14 } else { 18 })
            .align_y(Alignment::Center);
        let inside = if small {
            container(inside).padding(pad(8., 12., 8., 18.))
        } else {
            container(inside).padding(pad(11., 16., 11., 22.))
        };
        // Pressed, it isn't what's beside it.
        let card =
            slab(k, 22., inside).width((form.width - 24.).min(if small { 504. } else { 580. }));
        opaque(card)
    }

    fn share_title(&self, k: Colors, form: Form, words: String) -> El<'static> {
        let size = if form.small { 18. } else { 19. };
        one_line(words, size, k.text, Some(crate::theme::serif_font()))
    }

    fn share_offer(&self, k: Colors, t: &ShareTransfer, form: Form) -> El<'_> {
        let kind = match (t.is_text, t.is_dir) {
            (true, _) => "some text",
            (_, true) => "a folder",
            _ => "a file",
        };
        let title = format!("{} wants to send you {kind}", self.share_with(t));
        let size = format_bytes(t.total_bytes);
        let what = if t.is_text {
            size
        } else if t.is_dir {
            let files = if t.file_count == 1 { "file" } else { "files" };
            format!("{} · {} {files} · {size}", t.name, t.file_count)
        } else {
            format!("{} · {size}", t.name)
        };
        let waiting = self.share.pending_offers();
        let what = if waiting > 1 {
            format!("1 of {waiting} · {what}")
        } else {
            what
        };
        let words = column![
            self.share_title(k, form, title),
            one_line(what, 13., alpha(k.text, 0.84), None),
        ]
        .spacing(1);
        let decline = btn(
            k,
            Btn::Push,
            None,
            "Decline",
            Some(Msg::ShareAnswer(t.id, false)),
        );
        let accept = btn(
            k,
            self.share_btn(Next::Accept(t.id)),
            None,
            "Accept",
            Some(Msg::ShareAnswer(t.id, true)),
        );
        self.share_slab(k, form, words.into(), vec![decline.into(), accept.into()])
    }

    /// Something arrived.
    fn share_note(&self, k: Colors, t: &ShareTransfer, form: Form) -> El<'_> {
        let who = self.share_with(t);
        let away = icon_btn(k, Icon::X, 12, Some(Msg::ShareSeen(t.id)));
        let TransferState::Done {
            saved_to,
            received_text,
        } = &t.state
        else {
            return Space::new().into();
        };
        if let Some(text) = received_text {
            let copied = self.share.is_text_copied(t.id);
            let start: Vec<&str> = text.trim().lines().take(2).collect();
            let words = column![
                self.share_title(k, form, format!("From {who}")),
                mono(truncate_tail(&start.join("\n"), 160), k.text)
                    .wrapping(iced::widget::text::Wrapping::None),
            ]
            .spacing(2);
            let copy = btn_steady(
                k,
                Btn::Push,
                None,
                if copied { "Copied" } else { "Copy" },
                &["Copy", "Copied"],
                Some(Msg::ShareCopyText(t.id)),
            );
            return self.share_slab(k, form, words.into(), vec![copy.into(), away.into()]);
        }
        let dir = saved_to.as_ref().map(|to| {
            if to.is_dir() {
                to.clone()
            } else {
                to.parent().unwrap_or(to).to_path_buf()
            }
        });
        let place = dir.as_ref().and_then(|d| d.file_name()).map(|name| {
            if dir
                .as_ref()
                .is_some_and(|d| self.vault_mount_for(d).is_some())
            {
                " · in your Vault".to_string()
            } else {
                format!(" · in {}", name.to_string_lossy())
            }
        });
        let words = column![
            self.share_title(k, form, format!("{} is here", truncate_middle(&t.name, 28))),
            one_line(
                format!(
                    "From {who} · {}{}",
                    format_bytes(t.total_bytes),
                    place.unwrap_or_default()
                ),
                13.,
                alpha(k.text, 0.84),
                None
            ),
        ]
        .spacing(1);
        let mut buttons: Vec<El> = Vec::new();
        if let Some(dir) = dir {
            buttons.push(
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::FolderOpen),
                    "Open folder",
                    Some(Msg::OpenFolder(dir)),
                )
                .into(),
            );
        }
        buttons.push(away.into());
        self.share_slab(k, form, words.into(), buttons)
    }

    /// The card under your light.
    fn share_card(&self, k: Colors, card: Card, form: Form) -> El<'_> {
        let share = &self.share;
        let said = |s: String| one_line(s, 13., alpha(k.text, 0.84), None);
        let title = |s: String| self.share_title(k, form, s);
        let cancel = quiet_link(k, "Cancel", Some(Msg::ShareClearPeerSelection));
        let two = |a: El<'static>, b: El<'static>| -> El<'static> {
            column![a, b].spacing(1).width(Length::Fill).into()
        };
        match card {
            Card::Code(ip) => {
                let under: El = match &share.pin_error {
                    Some(wrong) => label(wrong, 13, k.danger).into(),
                    None => said("The 6 numbers on their Share page.".into()),
                };
                let (wide, high, size) = if form.small {
                    (148., 38., 21.)
                } else {
                    (172., 42., 23.)
                };
                let wrong = share.pin_error.is_some();
                let paint = entry_paint(k);
                let field = text_input("000 000", &share.pin_input)
                    .id(CODE_FIELD)
                    .on_input(Msg::ShareCodeTyped)
                    // The sixth number has sent it already: Enter after it
                    // isn't an empty code for the next person.
                    .on_submit_maybe((!share.pin_input.is_empty()).then_some(Msg::ShareConfirmSend))
                    .align_x(alignment::Horizontal::Center)
                    .size(size)
                    .line_height(1.)
                    .padding(pad((high - size) / 2., 12., (high - size) / 2., 12.))
                    .width(wide)
                    .style(move |theme: &Theme, status| {
                        let mut look = paint(theme, status);
                        look.border.radius = (high / 2.).into();
                        if wrong {
                            look.border.color = k.danger;
                        }
                        look
                    });
                let words = two(title(format!("{}’s code", self.who(ip))), under);
                self.share_slab(k, form, words, vec![field.into(), cancel.into()])
            }
            Card::Send => {
                let picked: Vec<_> = share.selected_peers.iter().collect();
                let one = match picked[..] {
                    [ip] => share.peers.iter().find(|p| p.ip == *ip),
                    _ => None,
                };
                let (to, send) = match one {
                    Some(peer) => (named(peer).to_string(), Msg::ShareAskSend(peer.clone())),
                    None => (format!("{} people", picked.len()), Msg::ShareSendSelected),
                };
                let (name, size) = self.share_held();
                let words = two(
                    title(format!("Send to {to}")),
                    said(format!("{name}, {size}")),
                );
                let send = btn(k, self.share_btn(Next::Send), None, "Send", Some(send));
                self.share_slab(k, form, words, vec![cancel.into(), send.into()])
            }
            Card::Off(ip) => {
                let words = two(
                    title(format!("{} can’t receive yet", self.who(ip))),
                    said("Ask them to turn on Receive on their Share page.".into()),
                );
                let ok = btn(k, Btn::Push, None, "OK", Some(Msg::ShareMenu(None)));
                self.share_slab(k, form, words, vec![ok.into()])
            }
            Card::Going(id) => {
                let Some(t) = share.transfer(id) else {
                    return Space::new().into();
                };
                let words = column![
                    title(truncate_middle(&t.name, 34)),
                    said(how_it_goes(t, self.share_with(t))),
                    thin_bar(k, how_far(t), k.accent, 5.),
                ]
                .spacing(3);
                let stop = btn(k, Btn::Push, None, "Cancel", Some(Msg::ShareCancel(id)));
                self.share_slab(k, form, words.into(), vec![stop.into()])
            }
            Card::Failed(id) => {
                let Some(t) = share.transfer(id) else {
                    return Space::new().into();
                };
                let why = match &t.state {
                    TransferState::Failed(why) => why.as_str(),
                    _ => "",
                };
                let words = two(
                    title(truncate_middle(&t.name, 30)),
                    label(truncate_tail(why, 180), 13, k.danger)
                        .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
                        .into(),
                );
                let mut buttons: Vec<El> =
                    vec![quiet_link(k, "Close", Some(Msg::ShareSeen(id))).into()];
                buttons.extend(self.share_again(k, t));
                self.share_slab(k, form, words, buttons)
            }
            Card::LeftOut(id) => {
                let left = share.transfer(id).map_or(&[][..], |t| &t.left_out);
                let words = two(
                    title("Not everything was sent".into()),
                    label(few_left_out(left), 13, alpha(k.text, 0.84))
                        .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
                        .into(),
                );
                let ok = btn(k, Btn::Push, None, "OK", Some(Msg::ShareSeen(id)));
                self.share_slab(k, form, words, vec![ok.into()])
            }
        }
    }

    /// The button that sends something again, when it can be.
    pub(super) fn share_again(&self, k: Colors, t: &ShareTransfer) -> Option<El<'static>> {
        self.share.can_retry(t.id).then(|| {
            let goes_on = self.share.is_resumable(t.id) && !t.is_text;
            btn(
                k,
                Btn::Push,
                Some(Icon::Refresh),
                if goes_on { "Continue" } else { "Try again" },
                Some(Msg::ShareRetry(t.id)),
            )
            .into()
        })
    }

    /// The menu that's open, over the room.
    pub(super) fn share_menu(&self, k: Colors, room: &Room, form: Form, now: Instant) -> El<'_> {
        let Some(menu) = self.share.room.menu else {
            return Space::new().into();
        };
        let k = k.faded(room.menu_in(now));
        // From the bottom of the room up to over the pill.
        let over = match (self.share.card().is_some(), form.small) {
            // Or over the card, which starts higher.
            (true, true) => 28.,
            (true, false) => 40.,
            (false, true) => 48.,
            (false, false) => 64.,
        };
        let pill = form.height - form.you().y - over;
        let (body, wide, side, under) = match menu {
            Menu::Held => (
                self.share_held_menu(k, form.height - pill - 24.),
                330.,
                alignment::Horizontal::Center,
                pill,
            ),
            Menu::Text => (
                self.share_text_menu(k, form),
                420.,
                alignment::Horizontal::Center,
                14.,
            ),
            Menu::Save => (
                self.share_save_menu(k),
                356.,
                alignment::Horizontal::Right,
                8.,
            ),
        };
        let menu = glass::float(k, 16., None, false, container(body).width(wide));
        container(opaque(menu))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(side)
            .align_y(alignment::Vertical::Bottom)
            .padding(pad(8., 8., under, 8.))
            .into()
    }

    /// One thing to do in a menu.
    fn share_item(&self, k: Colors, glyph: Icon, name: &str, msg: Option<Msg>) -> El<'static> {
        button(
            row![
                icon(glyph, 13),
                iced::widget::text(name.to_string())
                    .size(13)
                    .font(ui_font(Weight::Medium)),
            ]
            .spacing(11)
            .align_y(Alignment::Center),
        )
        .padding([8, 10])
        .width(Length::Fill)
        .on_press_maybe(msg)
        .style(move |theme: &Theme, status| {
            let mut look = crate::theme::icon_paint(k)(theme, status);
            look.border.radius = 10.into();
            look
        })
        .into()
    }

    fn share_held_menu(&self, k: Colors, tall: f32) -> El<'_> {
        let share = &self.share;
        let mut menu = Column::new().padding(6);
        if share.text_mode {
            let start: Vec<&str> = share.text_input.trim().lines().take(4).collect();
            menu = menu
                .push(
                    container(
                        mono(truncate_tail(&start.join("\n"), 240), k.text)
                            .wrapping(iced::widget::text::Wrapping::None),
                    )
                    .width(Length::Fill)
                    .clip(true)
                    .padding([8, 10]),
                )
                .push(hline(k))
                .push(self.share_item(
                    k,
                    Icon::FileText,
                    "Change the text",
                    Some(Msg::ShareToggleTextMode(true)),
                ))
                // The text is held again once they're sent.
                .push(self.share_item(
                    k,
                    Icon::Folder,
                    "Send some files first",
                    (!share.choosing).then_some(Msg::ShareChooseFiles),
                ));
            return menu.into();
        }
        let mut rows = Column::new();
        for (i, item) in share.staged.iter().enumerate() {
            let glyph = if item.is_dir {
                Icon::Folder
            } else {
                Icon::FileText
            };
            let size = item.size.map(format_bytes).unwrap_or_default();
            rows = rows.push(
                row![
                    icon(glyph, 13).color(k.secondary),
                    one_line(&item.name, 13., k.text, None),
                    label(size, 12, k.secondary),
                    icon_btn(k, Icon::X, 11, Some(Msg::ShareRemoveStaged(i))),
                ]
                .spacing(10)
                .height(34)
                .align_y(Alignment::Center)
                .padding(pad(0., 8., 0., 10.)),
            );
        }
        let free = !share.choosing;
        menu.push(
            container(
                scrollable(rows)
                    .width(Length::Fill)
                    .direction(slim())
                    .style(rail(k)),
            )
            .max_height((tall - 124.).clamp(68., 238.)),
        )
        .push(hline(k))
        .push(self.share_item(
            k,
            Icon::Plus,
            "Add files",
            free.then_some(Msg::ShareChooseFiles),
        ))
        .push(self.share_item(
            k,
            Icon::Folder,
            "Add a folder",
            free.then_some(Msg::ShareChooseFolder),
        ))
        // And so are they, once it's sent.
        .push(self.share_item(
            k,
            Icon::FileText,
            "Send some text first",
            Some(Msg::ShareToggleTextMode(true)),
        ))
        .into()
    }

    fn share_text_menu(&self, k: Colors, form: Form) -> El<'_> {
        let written = !self.share.text_input.trim().is_empty();
        let field = crate::wheel::by_lines(
            text_editor(&self.share.text_editor)
                .id(TEXT_FIELD)
                .placeholder("A command, a link, a note")
                .on_action(Msg::ShareTextEdit)
                .size(13)
                .padding([9, 12])
                .height(Length::Fixed(if form.small { 76. } else { 92. }))
                .style(snippet_paint(k)),
        );
        column![
            serif("Send some text", 20., k.text),
            container(field).padding(pad(8., 0., 12., 0.)),
            row![
                label("It is not saved as a file.", 13, k.secondary).width(Length::Fill),
                quiet_link(k, "Cancel", Some(Msg::ShareToggleTextMode(false))),
                btn(
                    k,
                    self.share_btn(Next::Text),
                    None,
                    "Next",
                    written.then_some(Msg::ShareTextDone)
                ),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .padding(16)
        .into()
    }

    /// Where files go, and who may send them.
    fn share_save_menu(&self, k: Colors) -> El<'_> {
        let dir = self.share_effective_save_dir();
        let line = |title: &str, sub: String, control: El<'static>| -> El<'static> {
            row![
                column![
                    strong(title, 13, k.text),
                    label(sub, 12, k.secondary).wrapping(iced::widget::text::Wrapping::WordOrGlyph),
                ]
                .width(Length::Fill),
                control,
            ]
            .spacing(14)
            .align_y(Alignment::Center)
            .padding([6, 10])
            .into()
        };
        let locked = self.share_vault_locked();
        // Locked, it would be that of the disk under it.
        let free = free_space_bytes(&dir)
            .filter(|_| !locked)
            .map(|b| format!(" · {} free", format_bytes(b)))
            .unwrap_or_default();
        let place = tilde_path(&self.p.home_dir, &dir);
        let place = if locked && !self.share_vault_enabled() {
            "Your Vault can’t be opened now: choose another folder.".into()
        } else if locked {
            format!("{place}, in your Vault, locked")
        } else if self.share_uses_vault() {
            format!("{place}, in your Vault{free}")
        } else {
            format!("{place}{free}")
        };
        let mut menu = column![line(
            "Files go into",
            place,
            btn(
                k,
                Btn::Push,
                None,
                "Change",
                (!self.share.choosing).then_some(Msg::ShareChooseSaveDir)
            )
            .into(),
        )]
        .padding(8);
        if locked && self.share_vault_enabled() {
            menu = menu.push(line(
                "Your Vault is locked",
                "Files can only arrive once it's open".into(),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::Lock),
                    "Unlock",
                    (!self.busy).then_some(Msg::ShareUnlockVault),
                )
                .into(),
            ));
        }
        // An earlier choice shows even when the Vault can't be used now.
        if self.c.share_encrypt_vault || self.share_vault_enabled() {
            menu = menu.push(line(
                "Keep them in the Vault",
                "Locked away, even on this post".into(),
                switch(
                    k,
                    self.c.share_encrypt_vault,
                    18,
                    self.flip("share_vault_encrypt"),
                    Msg::ShareToggleVaultEncrypt,
                ),
            ));
        }
        let own = &self.share.local_host;
        let flip = |on: bool, key: Switch| -> El<'static> {
            switch(k, on, 18, self.flip_setting(key), move |v| {
                Msg::Toggle(key, v)
            })
        };
        menu.push(line(
            "Accept from people I know",
            "Those who used your code before".into(),
            flip(self.c.share_auto_accept, Switch::ShareAutoAccept),
        ))
        .push(line(
            "Hide my name",
            format!("Others see only {own}"),
            flip(self.c.share_hide_user, Switch::ShareHideUser),
        ))
        .into()
    }
}
