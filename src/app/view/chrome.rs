use super::super::{App, Msg};
use super::{widgets::*, El};
use crate::{
    app::update::sidebar::{
        dragged_pins, Hit, SideAction, FOCUS_IN, FOCUS_OUT, FOLD, HOVER, MOVE, POP, RESULT,
        SEARCH_FIELD, STAGGER,
    },
    icons::{icon, Icon},
    theme::{alpha, button_paint, entry_paint, fill, mix, pad, rgb, ui_font, Btn, Colors},
};
use iced::{
    alignment,
    font::Weight,
    mouse,
    widget::{
        button, column, container, mouse_area, rich_text, row, scrollable, span, text, text_input,
        tooltip, Column, Space, Stack,
    },
    Alignment, Color, Length, Theme,
};
use sauron::{
    cli::Tab,
    sidebar::{self, Section},
};
use std::time::Instant;

/// A page's glyph in the sidebar.
pub(super) fn tab_icon(tab: Tab) -> Icon {
    match tab {
        Tab::Home => Icon::Desktop,
        Tab::Monitor => Icon::Radar,
        Tab::LogTime => Icon::Activity,
        Tab::Focus => Icon::Play,
        Tab::Notes => Icon::FileText,
        Tab::Vault => Icon::Lock,
        Tab::Share => Icon::Download,
        Tab::Eyes => Icon::Eye,
        Tab::Settings => Icon::Settings,
    }
}

/// A page's name beside the folded sidebar, in the chart tooltip's colours.
fn side_tip<'a>(k: Colors, name: impl ToString) -> El<'a> {
    container(strong(name.to_string(), 11, rgb(0xf5f4ef)))
        .padding([4, 8])
        .style(crate::theme::boxed(
            if k.dark { rgb(0x1f1e1c) } else { rgb(0x26241f) },
            if k.dark { rgb(0x4a4945) } else { rgb(0x3a3834) },
            1.,
            8.,
        ))
        .into()
}

/// The search popover's width when the sidebar is folded to icons.
const POPOVER: f32 = 248.;

/// A page's height in the expanded sidebar.
const ROW: f32 = 36.;

/// How far along a motion is that started at `at`, `delay` seconds late;
/// done when it never ran.
fn prog(at: Option<Instant>, delay: f32, span: f32) -> f32 {
    at.map_or(1., |t| {
        ((t.elapsed().as_secs_f32() - delay) / span).clamp(0., 1.)
    })
}

/// `k` with its text and accent faded to `a` of their strength.
fn faded(k: Colors, a: f32) -> Colors {
    if a >= 1. {
        return k;
    }
    let f = |c: Color| alpha(c, c.a * a.max(0.));
    Colors {
        text: f(k.text),
        secondary: f(k.secondary),
        tertiary: f(k.tertiary),
        accent: f(k.accent),
        success: f(k.success),
        ..k
    }
}

/// A page growing to its full height (`e` = 1) or shrinking away (0).
fn grow(row: El<'_>, e: f32) -> El<'_> {
    if e >= 1. {
        return row;
    }
    container(row).height(ROW * e).clip(true).into()
}

/// A count in an accent pill; `pop` grows it in from 60% (1 = settled).
fn badge<'a>(k: Colors, n: usize, pop: f32) -> El<'a> {
    let s = 0.6 + 0.4 * pop;
    container(
        text(n.min(99))
            .size(10. * s)
            .color(alpha(Color::WHITE, pop * k.accent.a))
            .font(ui_font(Weight::Semibold)),
    )
    .padding([s, 6. * s])
    .style(fill(alpha(k.accent, k.accent.a * pop), 999.))
    .into()
}

/// The selected page's fill at `sel` strength, so it hands over from one
/// page to the next instead of jumping.
fn nav_paint(
    k: Colors,
    sel: f32,
) -> impl Fn(&Theme, iced::widget::button::Status) -> iced::widget::button::Style + Copy {
    move |t, status| {
        if sel <= 0. || sel >= 1. {
            return button_paint(k, Btn::Nav(sel >= 1.))(t, status);
        }
        let mut on = button_paint(k, Btn::Nav(true))(t, status);
        if let Some(iced::Background::Color(c)) = on.background {
            on.background = Some(alpha(c, c.a * sel).into());
        }
        on
    }
}

/// A thin clay bar at the left of the selected page.
fn sel_bar<'a>(k: Colors, sel: f32) -> El<'a> {
    container(Space::new().width(3).height(16))
        .style(fill(alpha(k.accent, k.accent.a * sel.clamp(0., 1.)), 2.))
        .into()
}

/// A page's number on a key cap, while Ctrl is held.
fn keycap<'a>(k: Colors, n: usize) -> El<'a> {
    container(strong(n, 10, k.text))
        .padding([1, 5])
        .style(crate::theme::boxed(
            if k.dark { rgb(0x30302e) } else { Color::WHITE },
            if k.dark { rgb(0x4a4945) } else { rgb(0xd8d3c6) },
            1.,
            5.,
        ))
        .into()
}

/// Hours and minutes, short: `3h 12m`, or `12m` under an hour.
fn short_hm(secs: u64) -> String {
    let (h, m) = (secs / 3600, secs / 60 % 60);
    if h > 0 {
        format!("{h}h {m:02}m")
    } else {
        format!("{m}m")
    }
}

/// A page or action name, the letters search matched in bold.
pub(super) fn name_text<'a>(
    name: &str,
    hit: Option<std::ops::Range<usize>>,
    fg: Color,
    bold: Color,
    weight: Weight,
) -> El<'a> {
    use iced::widget::text::Wrapping;
    let Some(r) = hit else {
        return text(name.to_owned())
            .size(13)
            .color(fg)
            .font(ui_font(weight))
            .wrapping(Wrapping::None)
            .into();
    };
    let part = |s: &str, c: Color, w: Weight| {
        span::<(), iced::Font>(s.to_owned())
            .color(c)
            .font(ui_font(w))
    };
    let spans = vec![
        part(&name[..r.start], fg, weight),
        part(&name[r.clone()], bold, Weight::Bold),
        part(&name[r.end..], fg, weight),
    ];
    let rich: iced::widget::text::Rich<'a, (), Msg> = rich_text(spans);
    rich.size(13).wrapping(Wrapping::None).into()
}

/// The fill behind a page: the selection's at `sel`, the pointer's, or
/// lifted off the list while it's dragged.
fn row_paint(
    k: Colors,
    sel: f32,
    hover: bool,
    lifted: bool,
) -> impl Fn(&Theme) -> container::Style + Copy {
    move |_| {
        let on = if k.dark { rgb(0x3a3936) } else { rgb(0xe3dfd2) };
        let shade = if k.dark { Color::WHITE } else { Color::BLACK };
        let hover_fill = alpha(shade, if k.dark { 0.05 } else { 0.04 });
        let background = if lifted {
            Some(if k.dark { rgb(0x30302e) } else { Color::WHITE })
        } else if sel > 0. {
            let c = alpha(on, sel);
            Some(if hover {
                mix(c, shade, if k.dark { 0.02 } else { 0.015 })
            } else {
                c
            })
        } else if hover {
            Some(hover_fill)
        } else {
            None
        };
        container::Style {
            background: background.map(Into::into),
            border: iced::Border {
                radius: 9.into(),
                ..Default::default()
            },
            shadow: if lifted {
                iced::Shadow {
                    color: alpha(Color::BLACK, if k.dark { 0.4 } else { 0.16 }),
                    offset: iced::Vector::new(0., 6.),
                    blur_radius: 16.,
                }
            } else {
                iced::Shadow::default()
            },
            ..Default::default()
        }
    }
}

/// How a page row is drawn.
#[derive(Clone, Copy, Default)]
struct RowOpts {
    /// In the search panel: the selection is the highlighted row, not the
    /// page you're on, and the typed letters show in bold.
    result: bool,
    /// The highlighted search row (Enter opens it).
    cursor: bool,
    /// Held up by the mouse while it's dragged.
    lifted: bool,
    /// Its number while Ctrl is held.
    number: Option<usize>,
}

/// An action's glyph in the search panel.
fn action_icon(app: &App, a: SideAction) -> Icon {
    match a {
        SideAction::Focus if app.focus.timer.running => Icon::Pause,
        SideAction::Focus => Icon::Play,
        SideAction::Lock => Icon::Lock,
        SideAction::Checks if app.c.monitoring => Icon::Pause,
        SideAction::Checks => Icon::Radar,
        SideAction::Updates => Icon::Refresh,
    }
}

impl App {
    /// How much the search field shows that it has the cursor (0 to 1).
    fn side_focus(&self) -> f32 {
        let m = &self.side;
        let span = if m.focused { FOCUS_IN } else { FOCUS_OUT };
        let p = ease_out(prog(m.focus_at, 0., span));
        if m.focused {
            p
        } else {
            1. - p
        }
    }

    /// How selected `tab` looks (0 to 1), while the selection hands over.
    fn side_sel(&self, tab: Tab) -> f32 {
        let e = ease_in_out(since(self.tab_changed, FOLD));
        if self.tab == tab {
            e
        } else if self.side.tab_from == Some(tab) {
            1. - e
        } else {
            0.
        }
    }

    /// How settled a count is: it pops in when an alert lands on Monitor.
    fn side_pop(&self, tab: Tab) -> f32 {
        if tab != Tab::Monitor {
            return 1.;
        }
        ease_out(prog(self.flash.as_ref().map(|f| f.1), 0., POP))
    }

    /// What a page is up to, in a few words, for the folded sidebar's
    /// names: `2 to review`, `18:42 left`, `3h 12m today`.
    fn side_state(&self, tab: Tab) -> Option<String> {
        match tab {
            Tab::Monitor if self.unseen > 0 => Some(format!("{} to review", self.unseen)),
            Tab::Share if self.share.pending_offers() > 0 => {
                Some(format!("{} offered", self.share.pending_offers()))
            }
            Tab::Focus if self.focus.timer.running => {
                let s = self.focus.timer.shown();
                Some(match self.focus.timer.length() {
                    Some(_) => format!("{}:{:02} left", s / 60, s % 60),
                    None => format!("{}:{:02} in flow", s / 60, s % 60),
                })
            }
            Tab::LogTime if self.logtime.snap.today_secs >= 60 => {
                Some(format!("{} today", short_hm(self.logtime.snap.today_secs)))
            }
            Tab::Notes if !self.focus.notes.is_empty() => {
                Some(format!("{} notes", self.focus.notes.len()))
            }
            _ => None,
        }
    }

    /// Live state at a page's right end: Focus's clock and ring while a
    /// session is on, Log time's hours today.
    fn side_live(&self, k: Colors, tab: Tab) -> Option<El<'_>> {
        match tab {
            Tab::Focus => {
                let t = &self.focus.timer;
                if !t.running && (t.elapsed <= 0. || t.finished) {
                    return None;
                }
                let s = t.shown();
                let color = if t.running { k.accent } else { k.tertiary };
                let track = alpha(k.secondary, 0.25 * k.secondary.a);
                Some(
                    row![
                        label(format!("{}:{:02}", s / 60, s % 60), 11, color),
                        mini_glyph(MiniKind::Ring(t.progress(), track), 13., color),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center)
                    .into(),
                )
            }
            Tab::LogTime if self.logtime.snap.today_secs >= 60 => {
                Some(label(short_hm(self.logtime.snap.today_secs), 11, k.tertiary).into())
            }
            Tab::Notes if !self.focus.notes.is_empty() => {
                Some(label(self.focus.notes.len().to_string(), 11, k.tertiary).into())
            }
            _ => None,
        }
    }

    /// The sidebar: the name, search, Home, pinned pages, the sections, and
    /// Settings with the state of monitoring at the bottom. Only the pages
    /// scroll.
    pub(super) fn sidebar(&self, k: Colors) -> El<'_> {
        if !crate::app::NEW_SIDEBAR {
            return self.classic_sidebar(k);
        }
        let compact = self.compact();
        let side_bg = if k.dark { rgb(0x1f1e1d) } else { rgb(0xefece3) };
        let edge = if k.dark { rgb(0x33322f) } else { rgb(0xe3dfd3) };
        let brand: El = if compact {
            container(icon(Icon::Shield, 18).color(k.accent))
                .width(Length::Fill)
                .align_x(alignment::Horizontal::Center)
                .into()
        } else {
            row![
                icon(Icon::Shield, 18).color(k.accent),
                text("Sauron")
                    .size(21)
                    .color(k.text)
                    .font(crate::theme::serif_font()),
                fill_w(),
                tooltip(
                    button(label("«", 15, k.tertiary))
                        .padding([0, 6])
                        .on_press(Msg::SideIcons(true))
                        .style(button_paint(k, Btn::Plain)),
                    side_tip(k, "Show icons only"),
                    tooltip::Position::Bottom,
                )
                .gap(6),
            ]
            .spacing(9)
            .align_y(Alignment::Center)
            .into()
        };
        let search: El = if compact {
            tooltip(
                button(
                    container(mini_glyph(MiniKind::Search, 16., k.secondary))
                        .width(Length::Fill)
                        .align_x(alignment::Horizontal::Center),
                )
                .width(Length::Fill)
                .padding([9, 0])
                .on_press(Msg::PaletteOpen)
                .style(button_paint(k, Btn::Nav(self.palette.is_some()))),
                side_tip(k, "Search  Ctrl P"),
                tooltip::Position::Right,
            )
            .gap(10)
            .into()
        } else {
            container(self.side_search_trigger(k))
                .padding(pad(0., 0., 8., 0.))
                .into()
        };
        let pages: El = if compact {
            self.side_icons(k)
        } else {
            self.side_list(k)
        };
        let sep = container(Space::new().width(Length::Fill).height(1)).style(fill(edge, 0.));
        let divider = container(sep).padding(pad(4., 4., 4., 4.));
        let mut footer = column![
            self.side_item(k, Tab::Settings, RowOpts::default()),
            self.discord_line(k, side_bg),
            divider,
            self.quiet_line(k),
        ]
        .spacing(2);
        // Folded by choice with room to spare: one click brings the names back.
        if compact && self.c.ui.sidebar_icons && self.roomy() {
            footer = footer.push(
                tooltip(
                    button(
                        container(label("»", 15, k.tertiary))
                            .width(Length::Fill)
                            .align_x(alignment::Horizontal::Center),
                    )
                    .width(Length::Fill)
                    .padding([4, 0])
                    .on_press(Msg::SideIcons(false))
                    .style(button_paint(k, Btn::Plain)),
                    side_tip(k, "Show names"),
                    tooltip::Position::Right,
                )
                .gap(10),
            );
        }
        let edge_pad = if compact { 10. } else { 12. };
        let column = column![
            container(brand).padding(pad(8., 6., 14., if compact { 0. } else { 6. })),
            search,
            scrollable(container(pages).padding(pad(0., 4., 8., 0.)))
                .height(Length::Fill)
                .style(crate::theme::rail(k)),
            container(footer).padding(pad(6., 0., 0., 0.)),
        ]
        .height(Length::Fill)
        .padding(pad(10., edge_pad, 14., edge_pad));
        let side = container(column)
            .width(self.side_width())
            .height(Length::Fill)
            .style(move |_: &Theme| container::Style {
                background: Some(side_bg.into()),
                // Rounded where it meets the window's own corners.
                border: iced::Border {
                    radius: iced::border::Radius {
                        top_left: 12.,
                        top_right: 0.,
                        bottom_right: 0.,
                        bottom_left: 12.,
                    },
                    ..Default::default()
                },
                ..Default::default()
            });
        let line = container(Space::new().width(1).height(Length::Fill)).style(fill(edge, 0.));
        mouse_area(row![side, line])
            .on_press(Msg::TitlePress)
            .into()
    }

    /// The sidebar's search trigger: opens the unified Ctrl+P command palette.
    fn side_search_trigger(&self, k: Colors) -> El<'_> {
        let content = row![
            mini_glyph(MiniKind::Search, 14., k.tertiary),
            label("Search…", 13, k.tertiary),
            fill_w(),
            container(label("Ctrl P", 10, k.tertiary))
                .padding([1, 5])
                .style(crate::theme::boxed(
                    Color::TRANSPARENT,
                    alpha(k.secondary, 0.28 * k.secondary.a),
                    1.,
                    4.,
                )),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let bg = if k.dark {
            alpha(Color::WHITE, 0.04)
        } else {
            alpha(Color::BLACK, 0.035)
        };
        let bg_hover = if k.dark {
            alpha(Color::WHITE, 0.075)
        } else {
            alpha(Color::BLACK, 0.06)
        };
        let edge = k.field_edge;
        button(content)
            .width(Length::Fill)
            .padding(pad(6., 8., 6., 10.))
            .on_press(Msg::PaletteOpen)
            .style(move |_, status| {
                let hover = matches!(status, button::Status::Hovered | button::Status::Pressed);
                button::Style {
                    background: Some(if hover { bg_hover } else { bg }.into()),
                    border: iced::Border {
                        color: edge,
                        width: 0.5,
                        radius: 8.into(),
                    },
                    ..Default::default()
                }
            })
            .into()
    }

    /// The search box: a magnifier and the field. Having the cursor, it
    /// takes the accent border and a soft halo.
    fn side_search_field(&self, k: Colors) -> El<'_> {
        let f = self.side_focus();
        let paint = entry_paint(k);
        let field = text_input("Search", &self.side_query)
            .id(SEARCH_FIELD)
            .on_input(Msg::SideQuery)
            .on_submit(Msg::SideSubmit)
            .size(13)
            .padding(pad(6., 8., 6., 30.))
            .style(move |t, status| {
                let mut a = paint(t, status);
                a.border.color = mix(k.field_edge, alpha(k.accent, 0.65), f);
                a.border.width = 0.5 + f;
                a
            });
        let over = row![mini_glyph(MiniKind::Search, 14., k.tertiary), fill_w()]
            .align_y(Alignment::Center)
            .padding(pad(0., 3., 0., 9.));
        // The field sets the size; the glyph sits over it and lets clicks
        // through.
        let stack = Stack::new().push(field).push(
            container(over)
                .height(Length::Fill)
                .align_y(alignment::Vertical::Center),
        );
        container(stack)
            .padding(3)
            .style(crate::theme::boxed(
                Color::TRANSPARENT,
                alpha(k.accent, 0.18 * f),
                3.,
                9.,
            ))
            .into()
    }

    /// A page's count: alerts to review, files offered.
    fn side_count(&self, tab: Tab) -> usize {
        match tab {
            Tab::Monitor => self.unseen,
            Tab::Share => self.share.pending_offers(),
            _ => 0,
        }
    }

    /// One page. At its right end, by priority: its number while Ctrl is
    /// held, its pin while the pointer is on it, its count, or what it's
    /// up to.
    fn side_item(&self, k: Colors, tab: Tab, opts: RowOpts) -> El<'_> {
        let page = sidebar::page(tab);
        let news = sidebar::unseen_news(&self.c.ui.sidebar_seen).contains(&tab);
        let count = self.side_count(tab);
        if self.compact() && !opts.result {
            let sel = self.side_sel(tab);
            let fg = mix(k.secondary, k.text, sel);
            let mut glyph = row![icon(tab_icon(tab), 17).color(fg)]
                .spacing(3)
                .align_y(Alignment::Start);
            if count > 0 || news {
                glyph = glyph.push(dot(k.accent, 6.));
            }
            let tip = match self.side_state(tab) {
                Some(state) => format!("{} · {state}", page.name),
                None => page.name.to_owned(),
            };
            return row![
                sel_bar(k, sel),
                tooltip(
                    button(
                        container(glyph)
                            .width(Length::Fill)
                            .align_x(alignment::Horizontal::Center),
                    )
                    .width(Length::Fill)
                    .padding([10, 0])
                    .on_press(Msg::Tab(tab))
                    .style(nav_paint(k, sel)),
                    side_tip(k, tip),
                    tooltip::Position::Right,
                )
                .gap(10),
            ]
            .spacing(1)
            .align_y(Alignment::Center)
            .into();
        }
        let sel = match (opts.result, opts.cursor) {
            (true, true) => 1.,
            (true, false) => 0.,
            _ => self.side_sel(tab),
        };
        let hover = self.side_hover == Some(tab) && self.side.drag.is_none();
        let fg = mix(k.secondary, k.text, sel);
        let weight = if sel > 0.5 && !opts.result {
            Weight::Semibold
        } else {
            Weight::Medium
        };
        let bold = opts
            .result
            .then(|| sidebar::matched(&self.side_query, page.name))
            .flatten();
        let mut inner = row![
            icon(tab_icon(tab), 16).color(fg),
            name_text(page.name, bold, fg, k.text, weight),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        if news {
            inner = inner.push(container(dot(k.accent, 6.)).padding(pad(0., 0., 8., 0.)));
        }
        inner = inner.push(fill_w());
        let pinned = self.c.ui.pins().contains(&tab);
        if let Some(n) = opts.number {
            inner = inner.push(keycap(k, n));
        } else if hover && sidebar::pinnable(tab) && !opts.result {
            // The pin fades up and slides the last 4px into place.
            let hp = ease_out(prog(self.side.hover_at, 0., HOVER));
            let pin_color = if pinned { k.accent } else { k.tertiary };
            let pin_color = alpha(pin_color, pin_color.a * hp);
            inner = inner
                .push(
                    tooltip(
                        button(mini_glyph(MiniKind::Pin(pinned), 14., pin_color))
                            .padding(2)
                            .on_press(Msg::SidePin(tab))
                            .style(button_paint(k, Btn::Plain)),
                        side_tip(k, if pinned { "Unpin" } else { "Pin to the top" }),
                        tooltip::Position::Right,
                    )
                    .gap(8),
                )
                .push(Space::new().width(4. * (1. - hp)));
        } else if count > 0 {
            inner = inner.push(badge(k, count, self.side_pop(tab)));
        } else if let Some(live) = self.side_live(k, tab) {
            inner = inner.push(live);
        }
        let item = row![sel_bar(k, sel), Space::new().width(7), inner.height(18)]
            .align_y(Alignment::Center);
        let body = container(item)
            .width(Length::Fill)
            .padding(pad(9., 10., 9., 0.))
            .style(row_paint(k, sel, hover, opts.lifted));
        // A pinned page can be dragged; a press on it waits to see which.
        let press = if pinned && !opts.result {
            Msg::SideDragStart(tab)
        } else {
            Msg::Tab(tab)
        };
        let area = mouse_area(body)
            .on_press(press)
            .on_enter(Msg::SideHover(tab, true))
            .on_exit(Msg::SideHover(tab, false))
            .interaction(mouse::Interaction::Pointer);
        area.into()
    }

    /// A section's heading: its name, the counts inside while it's folded,
    /// and a chevron.
    fn side_heading<'a>(
        &'a self,
        k: Colors,
        name: &'static str,
        fold: Option<(Section, bool)>,
    ) -> El<'a> {
        let mut head = row![strong(name.to_uppercase(), 11, k.secondary)]
            .spacing(6)
            .align_y(Alignment::Center);
        let Some((section, folded)) = fold else {
            return container(head).padding(pad(12., 10., 4., 10.)).into();
        };
        let at = self
            .side
            .fold
            .filter(|(s, _)| *s == section)
            .map(|(_, at)| at);
        if folded {
            let tabs = sidebar::section_pages(section, &self.c.ui.pins());
            let total: usize = tabs.iter().map(|&t| self.side_count(t)).sum();
            if total > 0 {
                // The counts inside pop in once the pages are away.
                let pop = tabs
                    .iter()
                    .map(|&t| self.side_pop(t))
                    .fold(ease_out(prog(at, FOLD, POP)), f32::min);
                head = head.push(badge(k, total, pop));
            }
        }
        // The chevron turns as the pages go or come.
        let e = ease_in_out(prog(at, 0., FOLD));
        let turn = if folded { 1. - e } else { e };
        head = head
            .push(fill_w())
            .push(mini_glyph(MiniKind::Chevron(turn), 10., k.tertiary));
        container(
            button(head)
                .width(Length::Fill)
                .padding(pad(4., 10., 4., 10.))
                .on_press(Msg::SideSection(section))
                .style(button_paint(k, Btn::Plain)),
        )
        .padding(pad(8., 0., 0., 0.))
        .into()
    }

    /// Home, the pinned pages, and each section with its pages. A page
    /// pinned or unpinned shrinks away from where it was as it grows in
    /// where it goes; a folding section's pages shrink away together, and
    /// opening brings them back one after another. A held pin shows where
    /// it would land, under a clay line.
    fn side_list<'a>(&'a self, k: Colors) -> El<'a> {
        let m = &self.side;
        let pins = self.c.ui.pins();
        let listed = if self.side_numbers() {
            self.side_listed()
        } else {
            Vec::new()
        };
        let number = |tab: Tab| {
            listed
                .iter()
                .position(|t| *t == tab)
                .filter(|i| *i < 9)
                .map(|i| i + 1)
        };
        let opts = |tab: Tab| RowOpts {
            number: number(tab),
            ..RowOpts::default()
        };
        let (before, move_e) = match &m.moved {
            Some((_, before, at)) if prog(Some(*at), 0., MOVE) < 1. => {
                (before.clone(), ease_in_out(prog(Some(*at), 0., MOVE)))
            }
            _ => (pins.clone(), 1.),
        };
        let row = |tab: Tab, e: f32| grow(self.side_item(faded(k, e), tab, opts(tab)), e);
        // A section's pages, under its heading if it has one.
        let shown = sidebar::section_pages;
        let section_rows = |mut list: Column<'a, Msg>, section: Section| {
            let now = shown(section, &pins);
            let was = shown(section, &before);
            if now.is_empty() && was.is_empty() {
                return list;
            }
            let folded = section.headed() && self.c.ui.sidebar_collapsed.contains(&section);
            let fold_at = m.fold.filter(|(s, _)| *s == section).map(|(_, at)| at);
            if section.headed() {
                list = list.push(self.side_heading(k, section.name(), Some((section, folded))));
            }
            let pages = sidebar::section_pages(section, &[])
                .into_iter()
                .filter(|t| now.contains(t) || was.contains(t));
            for (i, tab) in pages.enumerate() {
                let moved = match (now.contains(&tab), was.contains(&tab)) {
                    (true, true) => 1.,
                    (true, false) => move_e,
                    _ => 1. - move_e,
                };
                let fold = match (folded, fold_at) {
                    // The page you're on stays when its section folds.
                    _ if tab == self.tab => 1.,
                    (true, None) => 0.,
                    (true, Some(at)) => 1. - ease_in_out(prog(Some(at), 0., FOLD)),
                    (false, at) => ease_in_out(prog(at, STAGGER * i as f32, FOLD)),
                };
                let e = moved * fold;
                if e > 0. {
                    list = list.push(row(tab, e));
                }
            }
            list
        };
        let mut list = Column::new()
            .spacing(2)
            .push(self.side_item(k, Tab::Home, opts(Tab::Home)));
        // Today's pages sit right under Home, without a heading.
        for section in Section::ALL.into_iter().filter(|s| !s.headed()) {
            list = section_rows(list, section);
        }
        if !pins.is_empty() || !before.is_empty() {
            list = list.push(self.side_heading(k, "Pinned", None));
            if let Some(drag) = m.drag.filter(|d| d.lifted()) {
                for tab in dragged_pins(&pins, &drag) {
                    if tab == drag.tab {
                        let line = container(Space::new().width(Length::Fill).height(2))
                            .style(fill(k.accent, 2.));
                        let lifted = self.side_item(
                            k,
                            tab,
                            RowOpts {
                                lifted: true,
                                ..RowOpts::default()
                            },
                        );
                        list = list.push(column![line, lifted].spacing(2));
                    } else {
                        list = list.push(self.side_item(k, tab, opts(tab)));
                    }
                }
            } else {
                for &tab in &before {
                    let e = if pins.contains(&tab) { 1. } else { 1. - move_e };
                    if e > 0. {
                        list = list.push(row(tab, e));
                    }
                }
                for &tab in pins.iter().filter(|t| !before.contains(t)) {
                    if move_e > 0. {
                        list = list.push(row(tab, move_e));
                    }
                }
            }
        }
        for section in Section::ALL.into_iter().filter(|s| s.headed()) {
            list = section_rows(list, section);
        }
        list.into()
    }

    /// One action in the search panel.
    fn side_action_row(&self, k: Colors, a: SideAction, cursor: bool) -> El<'_> {
        let sel = if cursor { 1. } else { 0. };
        let fg = mix(k.secondary, k.text, sel);
        let name = self.side_action_name(a);
        let weight = Weight::Medium;
        let inner = row![
            icon(action_icon(self, a), 16).color(fg),
            name_text(
                name,
                sidebar::matched(&self.side_query, name),
                fg,
                k.text,
                weight
            ),
            fill_w(),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .height(18);
        button(row![sel_bar(k, sel), Space::new().width(7), inner].align_y(Alignment::Center))
            .width(Length::Fill)
            .padding(pad(9., 10., 9., 0.))
            .on_press(Msg::SideRun(a))
            .style(nav_paint(k, sel))
            .into()
    }

    /// The search panel. With nothing typed: the recent pages and every
    /// action. Typing: the pages and actions that match, the typed letters
    /// in bold. Up and Down move the highlight; Enter runs it.
    fn side_results(&self, k: Colors) -> El<'_> {
        let hits = self.side_hits();
        let query = self.side_query.trim();
        if hits.is_empty() {
            return container(label(format!("Nothing called “{query}”."), 12, k.secondary))
                .padding([12, 10])
                .into();
        }
        // Each row rises 2px into place, 30ms after the one above.
        let at = self.side.results_at;
        let cursor = self.side.cursor.min(hits.len() - 1);
        let mut list = Column::new();
        let mut group = "";
        let mut last = 1.;
        for (i, hit) in hits.iter().enumerate() {
            let heading = match hit {
                Hit::Page(_) if query.is_empty() => "Recent",
                Hit::Page(_) => "Pages",
                Hit::Action(_) => "Actions",
            };
            if heading != group {
                list = list.push(self.side_heading(k, heading, None));
                group = heading;
            }
            let p = ease_out(prog(at, STAGGER * i as f32, RESULT));
            last = p;
            let row = match *hit {
                Hit::Page(tab) => self.side_item(
                    faded(k, p),
                    tab,
                    RowOpts {
                        result: true,
                        cursor: i == cursor,
                        ..RowOpts::default()
                    },
                ),
                Hit::Action(a) => self.side_action_row(faded(k, p), a, i == cursor),
            };
            list = list.push(container(row).padding(pad(2. * (1. - p), 0., 2. * p, 0.)));
        }
        let hint = alpha(k.tertiary, k.tertiary.a * last);
        list.push(
            container(
                label("↑↓ move · Enter open · Esc close", 11, hint)
                    .wrapping(iced::widget::text::Wrapping::None),
            )
            .padding(pad(8., 10., 0., 10.)),
        )
        .into()
    }

    /// The folded sidebar: icons in groups (Home with Today's pages,
    /// pinned, each section),
    /// hairlines between them.
    fn side_icons(&self, k: Colors) -> El<'_> {
        let pins = self.c.ui.pins();
        let mut home = vec![Tab::Home];
        for section in Section::ALL.into_iter().filter(|s| !s.headed()) {
            home.extend(sidebar::section_pages(section, &pins));
        }
        let mut groups: Vec<Vec<Tab>> = vec![home];
        if !pins.is_empty() {
            groups.push(pins.clone());
        }
        for section in Section::ALL.into_iter().filter(|s| s.headed()) {
            let tabs = sidebar::section_pages(section, &pins);
            if !tabs.is_empty() {
                groups.push(tabs);
            }
        }
        let mut list = Column::new().spacing(2);
        for (i, group) in groups.into_iter().enumerate() {
            if i > 0 {
                list = list.push(container(hline(k)).padding([6, 6]));
            }
            for tab in group {
                list = list.push(self.side_item(k, tab, RowOpts::default()));
            }
        }
        list.into()
    }

    /// The folded sidebar's search, floating beside it.
    pub(super) fn side_popover(&self, k: Colors) -> El<'_> {
        // It slides 8px out from the rail as it fades in.
        let p = ease_out(prog(self.side.open_at, 0., FOLD));
        let k = faded(k, p);
        let panel = container(
            column![self.side_search_field(k), self.side_results(k)]
                .spacing(6)
                .width(POPOVER),
        )
        .padding(8)
        .style(crate::theme::boxed(
            alpha(if k.dark { rgb(0x30302e) } else { Color::WHITE }, p),
            alpha(if k.dark { rgb(0x3a3936) } else { rgb(0xe8e3d7) }, p),
            1.,
            12.,
        ));
        Stack::new()
            // A click anywhere else closes it.
            .push(
                mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
                    .on_press(Msg::SideSearchClose),
            )
            .push(container(iced::widget::opaque(panel)).padding(pad(
                52.,
                0.,
                0.,
                super::SIDEBAR_COMPACT + 8. * p,
            )))
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    /// Classic flat sidebar used when the `new-sidebar` feature is disabled.
    fn classic_sidebar(&self, k: Colors) -> El<'_> {
        let mut nav = Column::new().spacing(2);
        for (tab, glyph, name) in [
            (Tab::Home, Icon::Desktop, "Home"),
            (Tab::LogTime, Icon::Activity, "Log time"),
            (Tab::Focus, Icon::Play, "Focus"),
            (Tab::Notes, Icon::FileText, "Notes"),
            (Tab::Vault, Icon::Lock, "Vault"),
            (Tab::Share, Icon::Download, "Share"),
            (Tab::Settings, Icon::Settings, "Settings"),
        ] {
            let on = self.tab == tab;
            if self.compact() {
                // Icons only; a dot marks pending Share offers.
                let mut glyph_row =
                    row![icon(glyph, 17).color(if on { k.text } else { k.secondary })]
                        .spacing(3)
                        .align_y(Alignment::Start);
                if tab == Tab::Share && self.share.pending_offers() > 0 {
                    glyph_row = glyph_row.push(dot(k.accent, 6.));
                }
                nav = nav.push(
                    button(
                        container(glyph_row)
                            .width(Length::Fill)
                            .align_x(alignment::Horizontal::Center),
                    )
                    .width(Length::Fill)
                    .padding([10, 0])
                    .on_press(Msg::Tab(tab))
                    .style(button_paint(k, Btn::Nav(on))),
                );
                continue;
            }
            let mut item = row![
                icon(glyph, 16).color(if on { k.text } else { k.secondary }),
                text(name)
                    .size(13)
                    .color(if on { k.text } else { k.secondary })
                    .font(ui_font(if on { Weight::Semibold } else { Weight::Medium })),
                fill_w(),
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            if tab == Tab::Share && self.share.pending_offers() > 0 {
                item = item.push(
                    container(strong(
                        self.share.pending_offers().min(99),
                        10,
                        Color::WHITE,
                    ))
                    .padding([1, 6])
                    .style(fill(k.accent, 999.)),
                );
            }
            nav = nav.push(
                button(item)
                    .width(Length::Fill)
                    .padding([9, 10])
                    .on_press(Msg::Tab(tab))
                    .style(button_paint(k, Btn::Nav(on))),
            );
        }
        let compact = self.compact();
        let brand: El = if compact {
            container(icon(Icon::Shield, 18).color(k.accent))
                .width(Length::Fill)
                .align_x(alignment::Horizontal::Center)
                .into()
        } else {
            row![
                icon(Icon::Shield, 18).color(k.accent),
                text("Sauron")
                    .size(21)
                    .color(k.text)
                    .font(crate::theme::serif_font()),
            ]
            .spacing(9)
            .align_y(Alignment::Center)
            .into()
        };
        let edge_pad = if compact { 10. } else { 12. };
        let side_bg = if k.dark { rgb(0x1f1e1d) } else { rgb(0xefece3) };
        let edge = if k.dark { rgb(0x33322f) } else { rgb(0xe3dfd3) };
        let sep = container(Space::new().width(Length::Fill).height(1)).style(fill(edge, 0.));
        let divider = container(sep).padding(pad(4., 4., 4., 4.));
        let column = column![
            container(brand).padding(pad(8., 6., 18., if compact { 0. } else { 6. })),
            nav,
            Space::new().height(Length::Fill),
            self.discord_line(k, side_bg),
            divider,
            self.quiet_line(k),
        ]
        .height(Length::Fill)
        .padding(pad(10., edge_pad, 14., edge_pad));
        let side = container(column)
            .width(self.side_width())
            .height(Length::Fill)
            .style(move |_: &Theme| container::Style {
                background: Some(side_bg.into()),
                // Rounded where it meets the window's own corners.
                border: iced::Border {
                    radius: iced::border::Radius {
                        top_left: 12.,
                        top_right: 0.,
                        bottom_right: 0.,
                        bottom_left: 12.,
                    },
                    ..Default::default()
                },
                ..Default::default()
            });
        let line = container(Space::new().width(1).height(Length::Fill)).style(fill(edge, 0.));
        mouse_area(row![side, line])
            .on_press(Msg::TitlePress)
            .into()
    }

    /// Quiet sidebar row right above the status line for contributing, feature
    /// requests, and bug reports on the PRAXIS club Discord.
    pub(super) fn discord_line(&self, k: Colors, side_bg: Color) -> El<'_> {
        let discord = if k.dark { rgb(0x7280ff) } else { rgb(0x5865f2) };
        let content: El = if self.compact() {
            container(mini_glyph(MiniKind::Discord(side_bg), 16., discord))
                .width(Length::Fill)
                .align_x(alignment::Horizontal::Center)
                .into()
        } else {
            row![
                mini_glyph(MiniKind::Discord(side_bg), 15., discord),
                text("Contribute & bugs")
                    .size(12)
                    .color(k.secondary)
                    .font(ui_font(Weight::Medium)),
                fill_w(),
                icon(Icon::ExternalLink, 11).color(k.tertiary),
            ]
            .spacing(9)
            .align_y(Alignment::Center)
            .into()
        };
        button(content)
            .width(Length::Fill)
            .padding([8, 10])
            .on_press(Msg::ShowDiscord)
            .style(button_paint(k, Btn::Nav(false)))
            .into()
    }

    /// One quiet line at the bottom of the sidebar: is everything fine on
    /// this post? Opens the session's status.
    pub(super) fn quiet_line(&self, k: Colors) -> El<'_> {
        let (color, state) = if !self.active() {
            (k.tertiary, "Checks are paused".to_string())
        } else if self.unseen > 0 {
            (
                k.accent,
                format!(
                    "{} thing{} to review",
                    self.unseen,
                    if self.unseen == 1 { "" } else { "s" }
                ),
            )
        } else if crate::app::NEW_SIDEBAR {
            let secs = self.side.watch_since.map_or(0, |t| t.elapsed().as_secs());
            let span = if secs < 60 {
                "just started".to_string()
            } else {
                short_hm(secs)
            };
            (k.success, format!("Watching · {span}"))
        } else {
            (k.success, "All good on this post".to_string())
        };
        let content: El = if self.compact() {
            container(dot(color, 9.))
                .width(Length::Fill)
                .align_x(alignment::Horizontal::Center)
                .into()
        } else {
            row![dot(color, 7.), label(state, 12, k.secondary)]
                .spacing(8)
                .align_y(Alignment::Center)
                .into()
        };
        button(content)
            .width(Length::Fill)
            .padding([8, 10])
            .on_press(Msg::Status(None))
            .style(button_paint(k, Btn::Nav(false)))
            .into()
    }

    pub(super) fn traffic_lights(&self, k: Colors) -> El<'_> {
        let light = |color: u32, glyph: Icon, msg: Msg| -> El<'_> {
            let mark: El = if self.traffic_hover {
                icon(glyph, 9).color(alpha(Color::BLACK, 0.6)).into()
            } else {
                Space::new().width(0).height(0).into()
            };
            button(
                container(mark)
                    .width(12)
                    .height(12)
                    .align_x(iced::alignment::Horizontal::Center)
                    .align_y(iced::alignment::Vertical::Center),
            )
            .padding(0)
            .width(12)
            .height(12)
            .on_press(msg)
            .style(button_paint(k, Btn::Light(crate::theme::rgb(color))))
            .into()
        };
        mouse_area(
            // Linux order: minimize, maximize, then close at the edge.
            row![
                light(0xfebc2e, Icon::Minus, Msg::Minimize),
                light(0x28c840, Icon::Plus, Msg::ToggleMaximize),
                light(0xff5f57, Icon::X, Msg::Background),
            ]
            .spacing(8),
        )
        .on_enter(Msg::TrafficHover(true))
        .on_exit(Msg::TrafficHover(false))
        .into()
    }

    pub(super) fn status_bar(&self, k: Colors) -> El<'_> {
        let note: El = if self.notice.is_empty() {
            Space::new().width(0).height(0).into()
        } else {
            row![
                icon(Icon::InfoCircle, 12).color(k.secondary),
                label(&self.notice, 11, k.secondary)
            ]
            .spacing(5)
            .align_y(Alignment::Center)
            .into()
        };
        let grip = mouse_area(container(icon(Icon::Resize, 12).color(k.tertiary)).padding([4, 6]))
            .on_press(Msg::StartResize)
            .interaction(mouse::Interaction::Grab);
        container(row![note, fill_w(), grip].align_y(Alignment::Center))
            .width(Length::Fill)
            .padding(pad(2., 4., 2., 16.))
            .into()
    }

    /// An indeterminate bar while a lock or unlock is running.
    pub(super) fn working_bar(&self, k: Colors) -> El<'_> {
        let p = (self.t() / 1.3).fract();
        let lead = (ease_out(p) * 75.) as u16 + 1;
        let tail = 100u16.saturating_sub(lead + 24).max(1);
        container(row![
            Space::new().width(Length::FillPortion(lead)).height(4),
            container(Space::new().width(Length::Fill).height(4))
                .width(Length::FillPortion(24))
                .style(fill(k.accent, 2.)),
            Space::new().width(Length::FillPortion(tail)).height(4),
        ])
        .style(fill(k.separator, 2.))
        .into()
    }
}
