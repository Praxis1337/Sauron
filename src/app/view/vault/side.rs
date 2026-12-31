//! The Vault page's right side: the picked browser or folder in its own
//! light, one sentence about how it is, and what can be done with it. The
//! rest (where it is, removing its encryption) is behind "More".

use super::super::super::{
    glow::Opened,
    halo,
    signs::{self, Glow, Light, Sign},
    App, Msg, UnlockHow, VaultPick,
};
use super::super::{ask, modals::face::over_light, widgets::*, El};
use crate::theme::{button_paint, pad, ui_font, Btn, Colors};
use iced::{
    font::Weight,
    widget::{button, column, container, image, row, text, Column, Row, Space, Stack},
    Alignment, Length, Theme,
};
use sauron::vault::{self, Mode};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

/// The sign's size, the room it has at the top, and how far the light goes.
const SIGN: u16 = 42;
const TOP: f32 = 96.;
const EDGE: f32 = 26.;
const LIT: f32 = 260.;
/// The light is at rest this long after what it shows changed.
const SETTLES: f32 = 1.6;

/// How the picked item is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Holds {
    /// Nothing is protected yet, and nothing is there to pick.
    Nothing,
    /// A browser that isn't protected.
    Bare,
    /// A folder on the list that isn't encrypted yet.
    Added,
    Locked,
    Open,
    /// Some of a browser's folders are open, some locked.
    Part,
    /// The folder itself was deleted while locked; its files are safe.
    Missing,
    /// Its encrypted files were deleted.
    Gone,
    /// Encrypting it stopped part way: its files are still in plain sight.
    Unfinished,
    /// Its files are back, but removing its encryption stopped after that.
    Back,
}

/// One item as the side shows it.
struct Item {
    holds: Holds,
    name: String,
    folders: Vec<PathBuf>,
    place: String,
    browser: Option<&'static sauron::browsers::Browser>,
    /// All of a browser's profile is protected, not only a part.
    whole: bool,
    /// A browser that has a profile to protect.
    has_data: bool,
    /// Its place on the list, for a folder.
    listed: Option<usize>,
}

impl App {
    /// How folders that aren't open are.
    fn closed(&self, folders: &[PathBuf]) -> Holds {
        match self.plain_in(folders) {
            Some(vault::Plain::NotYet) => Holds::Unfinished,
            Some(vault::Plain::Back) => Holds::Back,
            None => Holds::Locked,
        }
    }

    /// What the side shows: the picked item, and how it is.
    fn vault_item(&self) -> Item {
        let (browsers, folders) = self.vault_lists();
        let active = self.active_vault_pick(&browsers, &folders);
        let place = |path: &std::path::Path| tilde_path(&self.p.home_dir, path);
        match active {
            Some(VaultPick::Browser(id)) => {
                let found = browsers.into_iter().find(|(b, ..)| b.id == id);
                if let Some((browser, folders, whole, protected, size)) = found {
                    let holds = if !protected {
                        Holds::Bare
                    } else if !self.orphans(&folders).is_empty() {
                        Holds::Gone
                    } else {
                        match self.opened(&folders) {
                            Opened::All => Holds::Open,
                            Opened::Some => Holds::Part,
                            Opened::None => self.closed(&folders),
                        }
                    };
                    return Item {
                        holds,
                        name: browser_title(browser).to_owned(),
                        place: place(&browser.profile_dir(&self.p.home_dir)),
                        folders,
                        browser: Some(browser),
                        whole,
                        has_data: size.is_some(),
                        listed: None,
                    };
                }
            }
            Some(VaultPick::Folder(dir)) => {
                let holds = if vault::orphaned(&self.p, &dir) {
                    Holds::Gone
                } else if !vault::managed(&self.p, &dir) {
                    Holds::Added
                } else if self.shows_open(&dir) {
                    Holds::Open
                } else if !dir.exists() {
                    Holds::Missing
                } else {
                    self.closed(std::slice::from_ref(&dir))
                };
                return Item {
                    holds,
                    name: dir
                        .file_name()
                        .map_or_else(|| place(&dir), |name| name.to_string_lossy().into_owned()),
                    place: place(&dir),
                    browser: None,
                    whole: true,
                    has_data: true,
                    listed: folders.iter().find(|(_, p)| *p == dir).map(|(i, _)| *i),
                    folders: vec![dir],
                };
            }
            None => (),
        }
        Item {
            holds: Holds::Nothing,
            name: "Nothing protected yet".into(),
            folders: Vec::new(),
            place: String::new(),
            browser: None,
            whole: true,
            has_data: false,
            listed: None,
        }
    }

    /// After every message: another item, or another state, comes in with
    /// its light.
    pub(in crate::app) fn follow_vault_side(&mut self, now: Instant) {
        if self.tab != sauron::cli::Tab::Vault || self.hidden {
            self.vault_look = None;
            return;
        }
        let item = self.vault_item();
        let look = (item.name, item.holds);
        // Without the focus nothing is redrawn as it moves: it's at rest.
        let rest = Duration::from_secs_f32(SETTLES);
        let since = if self.focused {
            now
        } else {
            now.checked_sub(rest).unwrap_or(now)
        };
        if !self.focused || self.vault_look.as_ref().is_none_or(|(was, _)| *was != look) {
            self.vault_look = Some((look, since));
        }
    }

    /// The side's light still moves.
    pub(in crate::app) fn vault_side_moving(&self) -> bool {
        self.vault_look
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed().as_secs_f32() < SETTLES)
    }

    /// The Vault's right side, `width` wide.
    pub(in crate::app::view) fn vault_inspector<'a>(&'a self, k: Colors, width: f32) -> El<'a> {
        let item = self.vault_item();
        let (light, sign) = match (item.holds, item.browser) {
            (Holds::Locked, _) => (Light::Green, Sign::Lock),
            (Holds::Open | Holds::Part | Holds::Unfinished | Holds::Back, _) => {
                (Light::Amber, Sign::Open)
            }
            (Holds::Missing, _) => (Light::Amber, Sign::Folder),
            (Holds::Gone, _) => (Light::Quiet, Sign::Gone),
            (Holds::Nothing, _) => (Light::Quiet, Sign::Shield),
            (_, Some(_)) => (Light::Quiet, Sign::Globe),
            (_, None) => (Light::Quiet, Sign::Folder),
        };
        let since = self
            .vault_look
            .as_ref()
            .filter(|_| !self.calm())
            .map_or(SETTLES, |(_, at)| at.elapsed().as_secs_f32());
        let place = halo::Place {
            width,
            height: LIT,
            cy: EDGE + TOP / 2.,
            spread: 1.,
        };
        let glow = Glow {
            light,
            working: false,
            since,
            level: signs::STEADY * ease_out(since / 0.5),
            calm: false,
            reach: 1.,
            down: 0.,
        };
        let lit = if since < SETTLES {
            signs::light(place, &[glow], None, 0., k.dark)
        } else {
            signs::still(place, light, k.dark)
        };
        let top = sign_top(k, sign, light, since / 0.42);
        // About how many letters fit on a line.
        let letters = |each: f32| ((width - 44.) / each) as usize;
        // A long name takes two lines, never more. Capitals are wide.
        let caps = item.name.chars().filter(|c| c.is_uppercase()).count();
        let wide = 2 * caps > item.name.chars().count();
        let line = letters(if wide { 17. } else { 11. });
        let title = truncate_middle(&item.name, 2 * line);
        let mut inside = column![
            top,
            Space::new().height(14),
            ask::centred(&title, line, 0., |s| serif(s, 25., k.text)
                .wrapping(iced::widget::text::Wrapping::WordOrGlyph)),
            Space::new().height(6),
            ask::centred(&self.item_says(&item), letters(7.2), 2., |s| label(
                s,
                14,
                k.secondary
            )),
            Space::new().height(20),
        ]
        .width(Length::Fill);
        for button in self.item_buttons(k, &item) {
            inside = inside.push(button);
        }
        let mut side =
            column![
                iced::widget::scrollable(container(inside).padding(pad(EDGE, 22., 8., 22.)))
                    .direction(crate::theme::slim())
                    .style(crate::theme::rail(k))
                    .height(Length::Fill)
            ];
        if let Some(more) = self.item_more(k, &item) {
            side = side.push(container(more).padding(pad(0., 22., 14., 22.)));
        }
        over_light(lit, place, 1., side.height(Length::Fill))
    }

    /// One sentence about how it is.
    fn item_says(&self, item: &Item) -> String {
        let browser = item.browser.is_some();
        match item.holds {
            Holds::Nothing => "Protect a browser or a folder so nobody else can read it.",
            Holds::Bare if !item.has_data => "Open it once first, so there is something to protect.",
            Holds::Bare => {
                "Not protected. Anyone who can open your home folder can read its passwords, history and cookies."
            }
            Holds::Added => "It’s on your list, but not encrypted yet.",
            Holds::Locked if !item.whole => "Only part of its data is protected. That part is locked.",
            Holds::Open if !item.whole => "Only part of its data is protected. That part is open.",
            Holds::Locked if browser => {
                "Locked. Nobody can read its passwords, history and cookies without you."
            }
            Holds::Locked => "Locked. Nobody can read it without you.",
            Holds::Open if browser => "Open. It locks by itself when you close it.",
            Holds::Open => "Open until you lock it or log out.",
            Holds::Part => "Part of it is still open.",
            Holds::Missing => {
                "The folder was deleted while it was locked. Your files are safe: unlock it to bring it back."
            }
            Holds::Gone => "Its encrypted files were deleted, so it can’t be unlocked.",
            Holds::Unfinished => {
                "Not encrypted yet: that stopped part way. Anyone who can open your home folder can read it."
            }
            Holds::Back => {
                "Its files are back to normal, but removing its encryption didn’t quite finish."
            }
        }
        .into()
    }

    /// The solid button, and what else can be done, from the likeliest.
    fn item_buttons<'a>(&self, k: Colors, item: &Item) -> Vec<El<'a>> {
        let idle = !self.busy;
        let on = |msg: Msg| idle.then_some(msg);
        let named = |msg: fn(String, Vec<PathBuf>) -> Msg| {
            idle.then(|| msg(item.name.clone(), item.folders.clone()))
        };
        // While the program that encrypts has to be installed, its notice has
        // the page's solid button. Unlock can still be pressed: it looks for
        // the program itself, which may be fine by then.
        let install = self.install_first();
        let unlock = |how: UnlockHow| {
            idle.then(|| Msg::UnlockItem(item.name.clone(), item.folders.clone(), how))
        };
        let locking = item.folders.iter().any(|f| self.locking.contains(f));
        let lock = |words: &str| {
            let words = if locking { "Locking…" } else { words };
            (words.to_owned(), named(Msg::LockItem))
        };
        let big = |glyph: Option<Sign>, (words, msg): (String, Option<Msg>)| -> El<'a> {
            let kind = if install { Btn::Push } else { Btn::Primary };
            pill(k, kind, glyph, words, msg)
        };
        let small = |(words, msg): (String, Option<Msg>)| -> El<'a> {
            container(pill(k, Btn::Push, None, words, msg))
                .padding(pad(8., 0., 0., 0.))
                .into()
        };
        match item.holds {
            Holds::Nothing => vec![big(None, ("Protect…".into(), on(Msg::BrowserGuide(None))))],
            Holds::Bare => {
                let id = item.browser.filter(|_| item.has_data).map(|b| b.id);
                vec![
                    big(
                        Some(Sign::Shield),
                        (
                            format!("Protect {}", item.name),
                            id.and_then(|id| on(Msg::ProtectBrowser(id))),
                        ),
                    ),
                    small(("Choose several…".into(), on(Msg::BrowserGuide(None)))),
                ]
            }
            Holds::Added => vec![
                big(
                    Some(Sign::Lock),
                    ("Encrypt…".into(), on(Msg::Open(Mode::Encrypt))),
                ),
                small((
                    "Remove from list".into(),
                    item.listed.and_then(|i| on(Msg::Remove(i))),
                )),
            ],
            // Only the ways that are set up, the likeliest one big.
            Holds::Locked | Holds::Missing => {
                let ways = self.unlock_ways(&item.folders);
                let name = |how: &UnlockHow| match how {
                    UnlockHow::Phone => ("phone", Sign::Phone),
                    UnlockHow::Face => ("face", Sign::Face),
                    UnlockHow::Password => ("password", Sign::Key),
                };
                let (way, glyph) = name(&ways[0]);
                // The only way: it goes without saying.
                let words = if ways.len() > 1 {
                    format!("Unlock with {way}")
                } else {
                    "Unlock".into()
                };
                let mut all = vec![big(Some(glyph), (words, unlock(ways[0])))];
                if ways.len() > 1 {
                    let others = ways[1..].iter().map(|how| -> El<'a> {
                        link(k, &format!("Use {}", name(how).0), unlock(*how)).into()
                    });
                    all.push(
                        container(Row::with_children(others).spacing(14))
                            .center_x(Length::Fill)
                            .padding(pad(6., 0., 0., 0.))
                            .into(),
                    );
                }
                all
            }
            Holds::Part => vec![
                big(Some(Sign::Lock), lock("Lock now")),
                small((
                    "Unlock the rest".into(),
                    unlock(self.unlock_ways(&item.folders)[0]),
                )),
            ],
            Holds::Open => match item.browser {
                Some(b) => vec![
                    big(
                        None,
                        (
                            format!("Open {}", item.name),
                            on(Msg::OpenBrowser(b.id.to_owned(), Vec::new())),
                        ),
                    ),
                    small(lock("Lock now")),
                ],
                None => {
                    // Not at its path when it was moved while open.
                    let here = item.folders.first().filter(|d| self.open_dirs.contains(*d));
                    vec![
                        big(Some(Sign::Lock), lock("Lock")),
                        small((
                            "Show in Files".into(),
                            here.map(|d| Msg::OpenFolder(d.clone())),
                        )),
                    ]
                }
            },
            // Unlocking it finishes what stopped, and it's open then.
            Holds::Unfinished => vec![big(
                Some(Sign::Lock),
                (
                    "Finish encrypting".into(),
                    unlock(self.unlock_ways(&item.folders)[0]),
                ),
            )],
            Holds::Back => vec![big(
                None,
                ("Finish removing…".into(), named(Msg::UnprotectItem)),
            )],
            // Nothing left to unlock: the only way on is to start fresh.
            Holds::Gone => {
                let lost = self.orphans(&item.folders);
                vec![big(
                    None,
                    (
                        "Start fresh…".into(),
                        idle.then(|| Msg::UnprotectItem(item.name.clone(), lost)),
                    ),
                )]
            }
        }
    }

    /// "More": where it is, how it was opened, and removing its encryption.
    fn item_more<'a>(&self, k: Colors, item: &Item) -> Option<El<'a>> {
        let open = matches!(item.holds, Holds::Open | Holds::Part);
        if !open && !matches!(item.holds, Holds::Locked | Holds::Missing) {
            return None;
        }
        let mut all = Column::new().width(Length::Fill).align_x(Alignment::Center);
        if self.vault_more {
            let fact = |name: &'static str, value: String| -> El<'a> {
                column![
                    hline(k),
                    row![
                        label(name, 13, k.secondary),
                        container(
                            strong(value, 13, k.text)
                                .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
                                .align_x(iced::alignment::Horizontal::Right)
                        )
                        .align_right(Length::Fill),
                    ]
                    .spacing(12)
                    .padding([10, 0])
                ]
                .into()
            };
            all = all.push(fact("Where", item.place.clone()));
            let how = item.folders.iter().find_map(|f| self.opened_how.get(f));
            if let Some(how) = how.filter(|_| open) {
                let how = match how {
                    UnlockHow::Phone => "Your phone",
                    UnlockHow::Face => "Your face",
                    UnlockHow::Password => "Your password",
                };
                all = all.push(fact("Opened with", how.into()));
            }
            let remove =
                (!self.busy).then(|| Msg::UnprotectItem(item.name.clone(), item.folders.clone()));
            all = all
                .push(hline(k))
                .push(link(k, "Remove encryption…", remove));
        }
        let words = if self.vault_more { "Less" } else { "More" };
        Some(all.push(quiet_link(k, words, Some(Msg::VaultMore))).into())
    }
}

/// The sign in its ring, coming into focus (`t` of the way).
fn sign_top<'a>(k: Colors, sign: Sign, light: Light, t: f32) -> El<'a> {
    let t = t.clamp(0., 1.);
    let circle = halo::Circle {
        radius: signs::RING,
        done: 0.,
        k: k.faded(0.6),
    };
    let ring = 2. * signs::RING + 6.;
    let side = signs::room(SIGN);
    let shown = image(signs::picture(
        sign,
        SIGN,
        9. * (1. - t).powi(2),
        light.ink(k.dark),
    ))
    .width(side)
    .height(side)
    .opacity(ease_out(t));
    Stack::new()
        .width(Length::Fill)
        .height(TOP)
        .push(
            container(crate::layers::clean_canvas(
                iced::widget::canvas(circle).width(ring).height(ring),
            ))
            .center(Length::Fill),
        )
        .push(container(shown).center(Length::Fill))
        .into()
}

/// A round button as wide as the side.
fn pill<'a>(k: Colors, kind: Btn, glyph: Option<Sign>, words: String, msg: Option<Msg>) -> El<'a> {
    // Its sign is a picture, so it's told the words' colour.
    let status = if msg.is_some() {
        button::Status::Active
    } else {
        button::Status::Disabled
    };
    let ink = button_paint(k, kind)(&Theme::Dark, status).text_color;
    let mut inside = Row::new().spacing(7).align_y(Alignment::Center);
    if let Some(glyph) = glyph {
        inside = inside.push(ask::small_sign(glyph, 18, ink));
    }
    inside = inside.push(
        text(words)
            .size(14)
            .font(ui_font(Weight::Semibold))
            .wrapping(iced::widget::text::Wrapping::None),
    );
    button(container(inside).center_x(Length::Fill))
        .width(Length::Fill)
        .padding([11, 16])
        .on_press_maybe(msg)
        .style(button_paint(k, kind))
        .into()
}
