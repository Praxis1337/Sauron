use super::super::{App, Msg};
use super::{widgets::*, El};
use crate::{
    app::update::sidebar::{
        FOCUS_IN, FOCUS_OUT, FOLD, HOVER, MOVE, POP, RESULT, SEARCH_FIELD, STAGGER,
    },
    icons::{icon, Icon},
    theme::{alpha, button_paint, entry_paint, fill, mix, pad, rgb, ui_font, Btn, Colors},
};
use iced::{
    alignment,
    font::Weight,
    mouse,
    widget::{
        button, column, container, mouse_area, row, scrollable, text, text_input, tooltip, Column,
        Space, Stack,
    },
    Alignment, Color, Length, Theme,
};
use sauron::{
    cli::Tab,
    sidebar::{self, Section},
};
use std::time::Instant;

/// A page's glyph in the sidebar.
fn tab_icon(tab: Tab) -> Icon {
    match tab {
        Tab::Home => Icon::Desktop,
        Tab::Monitor => Icon::Radar,
        Tab::LogTime => Icon::Activity,
        Tab::Focus => Icon::Play,
        Tab::Vault => Icon::Lock,
        Tab::Share => Icon::Download,
        Tab::Eyes => Icon::Eye,
        Tab::Settings => Icon::Settings,
    }
}

/// A page's name beside the folded sidebar, in the chart tooltip's colours.
fn side_tip<'a>(k: Colors, name: &'a str) -> El<'a> {
    container(strong(name, 11, rgb(0xf5f4ef)))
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

impl App {
    /// How much the search field shows that it has the cursor (0 to 1).
    fn side_focus(&self) -> f32 {
        let m = &self.side_motion;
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
        } else if self.side_motion.tab_from == Some(tab) {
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
                .on_press(Msg::SideSearch)
                .style(button_paint(k, Btn::Nav(self.side_search_open))),
                side_tip(k, "Search  Ctrl K"),
                tooltip::Position::Right,
            )
            .gap(10)
            .into()
        } else {
            // The halo's ring takes 3px of the gap below.
            container(self.side_search_field(k))
                .padding(pad(0., 0., 3., 0.))
                .into()
        };
        let pages: El = if compact {
            self.side_icons(k)
        } else if self.side_query.trim().is_empty() {
            self.side_list(k)
        } else {
            self.side_results(k)
        };
        let sep = container(Space::new().width(Length::Fill).height(1)).style(fill(edge, 0.));
        let divider = container(sep).padding(pad(4., 4., 4., 4.));
        let footer = column![
            self.side_item(k, Tab::Settings, None, false),
            self.discord_line(k, side_bg),
            divider,
            self.quiet_line(k),
        ]
        .spacing(2);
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

    /// The search box: a magnifier, the field, and the shortcut while empty.
    /// Having the cursor, it takes the accent border and a soft halo, and
    /// the shortcut slides out.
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
        let mut over = row![mini_glyph(MiniKind::Search, 14., k.tertiary), fill_w()]
            .align_y(Alignment::Center)
            .padding(pad(0., 3., 0., 9.));
        if self.side_query.is_empty() && f < 1. {
            let hint = alpha(k.tertiary, k.tertiary.a * (1. - f));
            over = over
                .push(container(label("Ctrl K", 10, hint)).padding([0, 4]).style(
                    crate::theme::boxed(
                        Color::TRANSPARENT,
                        alpha(k.secondary, 0.3 * (1. - f) * k.secondary.a),
                        1.,
                        4.,
                    ),
                ))
                .push(Space::new().width(4. * (1. - f)));
        }
        // The field sets the size; the glyph and hint sit over it and let
        // clicks through.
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

    /// What a page shows at its right end: its count, or its pin while the
    /// pointer is on it.
    fn side_count(&self, tab: Tab) -> usize {
        match tab {
            Tab::Monitor => self.unseen,
            Tab::Share => self.share.pending_offers(),
            _ => 0,
        }
    }

    /// One page in the expanded sidebar. `name` replaces the page's own
    /// (search shows it with its section); `first` marks the page Enter opens.
    fn side_item<'a>(&'a self, k: Colors, tab: Tab, name: Option<String>, first: bool) -> El<'a> {
        let page = sidebar::page(tab);
        let on = self.tab == tab || first;
        let sel = if first { 1. } else { self.side_sel(tab) };
        let fg = mix(k.secondary, k.text, sel);
        if self.compact() {
            let mut glyph = row![icon(tab_icon(tab), 17).color(fg)]
                .spacing(3)
                .align_y(Alignment::Start);
            if self.side_count(tab) > 0 {
                glyph = glyph.push(dot(k.accent, 6.));
            }
            return tooltip(
                button(
                    container(glyph)
                        .width(Length::Fill)
                        .align_x(alignment::Horizontal::Center),
                )
                .width(Length::Fill)
                .padding([10, 0])
                .on_press(Msg::Tab(tab))
                .style(nav_paint(k, self.side_sel(tab))),
                side_tip(k, page.name),
                tooltip::Position::Right,
            )
            .gap(10)
            .into();
        }
        let mut item = row![
            icon(tab_icon(tab), 16).color(fg),
            text(name.unwrap_or_else(|| page.name.to_owned()))
                .size(13)
                .color(fg)
                .font(ui_font(if on { Weight::Semibold } else { Weight::Medium })),
            fill_w(),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .height(18);
        let pinned = self.c.ui.pins().contains(&tab);
        let count = self.side_count(tab);
        if self.side_hover == Some(tab) && sidebar::pinnable(tab) && self.side_query.is_empty() {
            // The pin fades up and slides the last 4px into place.
            let hp = ease_out(prog(self.side_motion.hover_at, 0., HOVER));
            let pin_color = if pinned { k.accent } else { k.tertiary };
            let pin_color = alpha(pin_color, pin_color.a * hp);
            item = item.push(
                tooltip(
                    button(mini_glyph(MiniKind::Pin(pinned), 14., pin_color))
                        .padding(2)
                        .on_press(Msg::SidePin(tab))
                        .style(button_paint(k, Btn::Plain)),
                    side_tip(k, if pinned { "Unpin" } else { "Pin to the top" }),
                    tooltip::Position::Right,
                )
                .gap(8),
            );
            item = item.push(Space::new().width(4. * (1. - hp)));
        } else if count > 0 {
            item = item.push(badge(k, count, self.side_pop(tab)));
        }
        mouse_area(
            button(item)
                .width(Length::Fill)
                .padding([9, 10])
                .on_press(Msg::Tab(tab))
                .style(nav_paint(k, sel)),
        )
        .on_enter(Msg::SideHover(tab, true))
        .on_exit(Msg::SideHover(tab, false))
        .into()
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
            .side_motion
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
    /// opening brings them back one after another.
    fn side_list(&self, k: Colors) -> El<'_> {
        let m = &self.side_motion;
        let pins = self.c.ui.pins();
        // While the search has the cursor, the list steps back.
        let k = faded(k, 1. - 0.55 * self.side_focus());
        let (before, move_e) = match &m.moved {
            Some((_, before, at)) if prog(Some(*at), 0., MOVE) < 1. => {
                (before.clone(), ease_in_out(prog(Some(*at), 0., MOVE)))
            }
            _ => (pins.clone(), 1.),
        };
        let row = |tab: Tab, e: f32| grow(self.side_item(faded(k, e), tab, None, false), e);
        let mut list = Column::new()
            .spacing(2)
            .push(self.side_item(k, Tab::Home, None, false));
        if !pins.is_empty() || !before.is_empty() {
            list = list.push(self.side_heading(k, "Pinned", None));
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
        for section in Section::ALL {
            let now = sidebar::section_pages(section, &pins);
            let was = sidebar::section_pages(section, &before);
            if now.is_empty() && was.is_empty() {
                continue;
            }
            // The page you're on never hides inside a folded section.
            let holds_current = now.contains(&self.tab);
            let folded = self.c.ui.sidebar_collapsed.contains(&section) && !holds_current;
            let fold_at = m
                .fold
                .filter(|(s, _)| *s == section && !holds_current)
                .map(|(_, at)| at);
            list = list.push(self.side_heading(k, section.name(), Some((section, folded))));
            let shown = sidebar::section_pages(section, &[])
                .into_iter()
                .filter(|t| now.contains(t) || was.contains(t));
            for (i, tab) in shown.enumerate() {
                let moved = match (now.contains(&tab), was.contains(&tab)) {
                    (true, true) => 1.,
                    (true, false) => move_e,
                    _ => 1. - move_e,
                };
                let fold = match (folded, fold_at) {
                    (true, None) => 0.,
                    (true, Some(at)) => 1. - ease_in_out(prog(Some(at), 0., FOLD)),
                    (false, at) => ease_in_out(prog(at, STAGGER * i as f32, FOLD)),
                };
                let e = moved * fold;
                if e > 0. {
                    list = list.push(row(tab, e));
                }
            }
        }
        list.into()
    }

    /// The pages the search finds, the one Enter opens highlighted.
    fn side_results(&self, k: Colors) -> El<'_> {
        let hits = sidebar::search(&self.side_query);
        if hits.is_empty() {
            return container(label(
                format!("No page called “{}”.", self.side_query.trim()),
                12,
                k.secondary,
            ))
            .padding([12, 10])
            .into();
        }
        // Each result rises 2px into place, 30ms after the one above.
        let at = self.side_motion.results_at;
        let mut list = Column::new();
        let mut last = 1.;
        for (i, &tab) in hits.iter().enumerate() {
            let p = ease_out(prog(at, STAGGER * i as f32, RESULT));
            last = p;
            list = list.push(
                container(self.side_item(faded(k, p), tab, None, i == 0)).padding(pad(
                    2. * (1. - p),
                    0.,
                    2. * p,
                    0.,
                )),
            );
        }
        let hint = alpha(k.tertiary, k.tertiary.a * last);
        list.push(
            container(label("Enter to open · Esc to clear", 11, hint))
                .padding(pad(4., 10., 0., 36.)),
        )
        .into()
    }

    /// The folded sidebar: icons in groups (Home, pinned, each section),
    /// hairlines between them.
    fn side_icons(&self, k: Colors) -> El<'_> {
        let pins = self.c.ui.pins();
        let mut groups: Vec<Vec<Tab>> = vec![vec![Tab::Home]];
        if !pins.is_empty() {
            groups.push(pins.clone());
        }
        for section in Section::ALL {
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
                list = list.push(self.side_item(k, tab, None, false));
            }
        }
        list.into()
    }

    /// The folded sidebar's search, floating beside it.
    pub(super) fn side_popover(&self, k: Colors) -> El<'_> {
        // It slides 8px out from the rail as it fades in.
        let p = ease_out(prog(self.side_motion.open_at, 0., FOLD));
        let k = faded(k, p);
        let results: El = if self.side_query.trim().is_empty() {
            container(label(
                "Type a page's name, or what it does.",
                12,
                k.secondary,
            ))
            .padding([8, 10])
            .into()
        } else {
            let hits = sidebar::search(&self.side_query);
            if hits.is_empty() {
                container(label(
                    format!("No page called “{}”.", self.side_query.trim()),
                    12,
                    k.secondary,
                ))
                .padding([8, 10])
                .into()
            } else {
                let mut list = Column::new().spacing(2);
                for (i, &tab) in hits.iter().enumerate() {
                    let on = i == 0;
                    let fg = if on { k.text } else { k.secondary };
                    list = list.push(
                        button(
                            row![
                                icon(tab_icon(tab), 16).color(fg),
                                text(sidebar::page(tab).name)
                                    .size(13)
                                    .color(fg)
                                    .font(ui_font(if on {
                                        Weight::Semibold
                                    } else {
                                        Weight::Medium
                                    })),
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                        )
                        .width(Length::Fill)
                        .padding([9, 10])
                        .on_press(Msg::Tab(tab))
                        .style(button_paint(k, Btn::Nav(on))),
                    );
                }
                list.into()
            }
        };
        let panel = container(
            column![self.side_search_field(k), results]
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
