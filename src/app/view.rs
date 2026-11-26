//! The macOS-style interface: title bar, sidebar, Monitor, Vault, Settings and sheets.
//!
//! Animations are pure functions of time: each frame reads `App::clock` (or an
//! event's own timestamp) and derives sizes, colors and offsets from it.
use super::{
    glass, halo, qr, story, App, FaceCheck, Guide, Modal, Msg, PhoneFill, PhoneRun, PhoneStep,
    Setup, Switch, UnlockHow, VaultPick,
};
use crate::{
    icons::{icon, Icon},
    layers::Layers,
    theme::{
        alpha, bar_paint, boxed, button_paint, entry_paint, fill, pad, rail, rgb, ui_font, Btn,
        Colors,
    },
};
use beaucold::{
    cli::Tab,
    config::{SecurityPreset, ThemeMode},
    vault::{self, Mode},
};
use iced::{
    alignment,
    font::Weight,
    mouse,
    widget::{
        button, canvas, column, container, image, mouse_area, progress_bar, row, scrollable, text,
        text_input, Column, Row, Space,
    },
    Alignment, Color, Element, Length, Point, Rectangle, Renderer, Theme,
};
use std::{path::Path, path::PathBuf, time::Instant};

type El<'a> = Element<'a, Msg>;

/// Width of the inspector panel on the right (narrower in small windows).
const INSPECTOR: f32 = 340.;
const INSPECTOR_NARROW: f32 = 280.;
/// The sidebar, full and folded to icons.
const SIDEBAR: f32 = 208.;
const SIDEBAR_COMPACT: f32 = 72.;
/// The Settings section list.
const SETTINGS_NAV: f32 = 200.;
/// Pages stop growing past this, so lines stay readable when maximised.
const MAX_CONTENT: f32 = 1000.;
const BAR: f32 = 40.;

/// Which tile an alert belongs to, so that tile can flash.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Detector {
    Programs,
    Vnc,
    Tools,
    Sessions,
    Ssh,
    Rdp,
    Custom,
    Screenshots,
    Devices,
}

impl Detector {
    /// Which Monitor button counts this detector's alerts.
    pub fn review_slot(self) -> usize {
        match self {
            Detector::Programs => 1,
            Detector::Screenshots | Detector::Devices => 2,
            _ => 0,
        }
    }

    pub fn for_protocol(protocol: &str) -> Self {
        match protocol {
            "VNC" | "Reverse VNC" => Detector::Vnc,
            "SSH" => Detector::Ssh,
            "RDP" => Detector::Rdp,
            "Custom TCP" => Detector::Custom,
            _ => Detector::Tools,
        }
    }
}

fn ease_out(x: f32) -> f32 {
    1. - (1. - x.clamp(0., 1.)).powi(3)
}

/// Starts and ends gently (smootherstep): for things that move across,
/// like a switch's knob.
fn ease_in_out(x: f32) -> f32 {
    let x = x.clamp(0., 1.);
    x * x * x * (x * (x * 6. - 15.) + 10.)
}

fn since(t: Instant, span: f32) -> f32 {
    (t.elapsed().as_secs_f32() / span).min(1.)
}

fn label<'a>(s: impl ToString, size: u16, color: Color) -> iced::widget::Text<'a> {
    text(s.to_string()).size(f32::from(size)).color(color)
}

fn strong<'a>(s: impl ToString, size: u16, color: Color) -> iced::widget::Text<'a> {
    label(s, size, color).font(ui_font(Weight::Semibold))
}

fn bold<'a>(s: impl ToString, size: u16, color: Color) -> iced::widget::Text<'a> {
    label(s, size, color).font(ui_font(Weight::Bold))
}

/// Crisp vector glyphs drawn directly on canvas (smartphone & Zen rings).
#[derive(Clone, Copy)]
enum MiniKind {
    Phone,
    ZenRing,
}

struct MiniGlyph {
    kind: MiniKind,
    color: Color,
}

impl canvas::Program<Msg> for MiniGlyph {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        use canvas::{stroke::LineCap, Frame, Path, Stroke};
        let mut frame = Frame::new(renderer, bounds.size());
        let s = bounds.width.min(bounds.height);
        let cx = bounds.width * 0.5;
        let cy = bounds.height * 0.5;
        let stroke = |w: f32| {
            Stroke::default()
                .with_color(self.color)
                .with_width(w)
                .with_line_cap(LineCap::Round)
        };
        match self.kind {
            MiniKind::Phone => {
                let w = s * 0.44;
                let h = s * 0.80;
                let x = cx - w * 0.5;
                let y = cy - h * 0.5;
                let r = (s * 0.11).min(w * 0.4);
                let body = Path::new(|b| {
                    b.move_to(Point::new(x + r, y));
                    b.line_to(Point::new(x + w - r, y));
                    b.arc_to(Point::new(x + w, y), Point::new(x + w, y + r), r);
                    b.line_to(Point::new(x + w, y + h - r));
                    b.arc_to(Point::new(x + w, y + h), Point::new(x + w - r, y + h), r);
                    b.line_to(Point::new(x + r, y + h));
                    b.arc_to(Point::new(x, y + h), Point::new(x, y + h - r), r);
                    b.line_to(Point::new(x, y + r));
                    b.arc_to(Point::new(x, y), Point::new(x + r, y), r);
                    b.close();
                });
                frame.stroke(&body, stroke((s * 0.10).max(1.5)));
                let bar_y = y + h - s * 0.15;
                let bar = Path::line(
                    Point::new(cx - w * 0.16, bar_y),
                    Point::new(cx + w * 0.16, bar_y),
                );
                frame.stroke(&bar, stroke((s * 0.09).max(1.4)));
            }
            MiniKind::ZenRing => {
                let sw = (s * 0.085).max(1.6);
                let outer = Path::circle(Point::new(cx, cy), s * 0.37);
                let inner = Path::circle(Point::new(cx, cy), s * 0.13);
                frame.stroke(&outer, stroke(sw));
                frame.stroke(&inner, stroke(sw));
            }
        }
        vec![frame.into_geometry()]
    }
}

fn mini_glyph<'a>(kind: MiniKind, size: f32, color: Color) -> El<'a> {
    canvas(MiniGlyph { kind, color })
        .width(size)
        .height(size)
        .into()
}

/// Page heading (serif) and its subtitle.
fn page_intro<'a>(k: Colors, title: &'static str, sub: &str) -> El<'a> {
    column![
        glass::title(k, title),
        container(label(sub, 14, k.secondary)).padding(pad(2., 4., 0., 1.)),
    ]
    .spacing(0)
    .into()
}

fn mono<'a>(s: impl ToString, color: Color) -> iced::widget::Text<'a> {
    text(s.to_string())
        .size(12)
        .color(color)
        .font(iced::Font::with_name("DejaVu Sans Mono"))
}

fn fill_w() -> Space {
    Space::new().width(Length::Fill)
}

fn hline(k: Colors) -> El<'static> {
    container(Space::new().width(Length::Fill).height(1))
        .style(fill(k.separator, 0.))
        .into()
}

fn btn<'a>(
    k: Colors,
    kind: Btn,
    glyph: Option<Icon>,
    s: &str,
    msg: Option<Msg>,
) -> iced::widget::Button<'a, Msg> {
    let fg = match kind {
        Btn::Primary | Btn::Destructive => Color::WHITE,
        _ => k.text,
    };
    let mut content = Row::new().spacing(5).align_y(Alignment::Center);
    if let Some(g) = glyph {
        content = content.push(icon(g, 13).color(fg));
    }
    if !s.is_empty() {
        content = content.push(text(s.to_owned()).size(13));
    }
    button(content)
        .on_press_maybe(msg)
        .padding([6, 16])
        .style(button_paint(k, kind))
}

/// An on/off switch whose knob slides and whose colour blends to the
/// accent. `t` is how far the last flip has played (0 just flipped, 1 done).
fn switch<'a>(k: Colors, on: bool, size: u16, t: f32, f: impl Fn(bool) -> Msg + 'a) -> El<'a> {
    let h = f32::from(size) + 4.;
    let w = h * 1.75;
    let knob = h - 4.;
    // 0 is off, 1 is on.
    let pos = if on { t } else { 1. - t };
    let track = crate::theme::mix(k.track, k.accent, pos);
    let knob_view =
        container(Space::new().width(knob).height(knob)).style(|_: &Theme| container::Style {
            background: Some(Color::WHITE.into()),
            border: iced::Border {
                radius: 999.into(),
                ..Default::default()
            },
            shadow: iced::Shadow {
                color: Color::from_rgba(0., 0., 0., 0.25),
                offset: iced::Vector::new(0., 1.),
                blur_radius: 3.,
            },
            ..Default::default()
        });
    let inner = row![Space::new().width((w - h) * pos), knob_view];
    button(
        container(inner)
            .width(w)
            .height(h)
            .padding(2)
            .style(fill(track, h / 2.)),
    )
    .padding(0)
    .on_press(f(!on))
    .style(|_: &Theme, _| button::Style::default())
    .into()
}

fn field<'a>(k: Colors, placeholder: &str, value: &str) -> text_input::TextInput<'a, Msg> {
    text_input(placeholder, value)
        .size(13)
        .padding([5, 8])
        .style(entry_paint(k))
}

/// A segmented control whose highlighted pill slides to the chosen option.
/// `from` is where the pill was before the last change and how far the
/// slide has played (0 just changed, 1 done).
fn segmented<'a>(
    k: Colors,
    options: Vec<(&'static str, Msg, bool)>,
    from: Option<(usize, f32)>,
    width: Option<f32>,
) -> El<'a> {
    // Equal widths, so the pill's place is just a multiple of one. Given a
    // width, the options share it.
    let names: Vec<&str> = options.iter().map(|o| o.0).collect();
    let n = options.len().max(1) as f32;
    let seg = match width {
        Some(w) => ((w - 6.) / n).max(40.),
        None => (segmented_width(&names) - 6.) / n,
    };
    let chosen = options.iter().position(|o| o.2).unwrap_or(0) as f32;
    let at = match from {
        Some((before, t)) => {
            let e = ease_in_out(t);
            before as f32 + (chosen - before as f32) * e
        }
        None => chosen,
    };
    let pill_bg = if k.dark { rgb(0x4a4945) } else { Color::WHITE };
    let pill = container(Space::new().width(seg).height(Length::Fill)).style(move |_: &Theme| {
        container::Style {
            background: Some(pill_bg.into()),
            border: iced::Border {
                radius: 8.into(),
                ..Default::default()
            },
            shadow: iced::Shadow {
                color: Color::from_rgba(0., 0., 0., if k.dark { 0.3 } else { 0.08 }),
                offset: iced::Vector::new(0., 1.),
                blur_radius: 3.,
            },
            ..Default::default()
        }
    });
    let under = row![Space::new().width(at * seg), pill].height(Length::Fill);
    let mut labels = Row::new();
    for (name, msg, on) in options {
        labels = labels.push(
            button(
                text(name)
                    .size(12)
                    .color(if on { k.text } else { k.secondary })
                    .font(ui_font(if on { Weight::Semibold } else { Weight::Medium }))
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
            )
            .width(seg)
            .padding([5, 0])
            .on_press(msg)
            .style(|_: &Theme, _| button::Style::default()),
        );
    }
    // The labels set the size; the pill slides underneath them. (A stack
    // takes its size from its first layer, and the pill has none of its own.)
    container(iced::widget::Stack::new().push(labels).push_under(under))
        .padding(3)
        .style(fill(alpha(k.track, 0.7), 10.))
        .into()
}

/// Section caption above a grouped list (uppercase, Apple inspector style).
fn caption<'a>(k: Colors, s: &str) -> El<'a> {
    container(strong(s.to_uppercase(), 11, k.secondary))
        .padding(pad(0., 2., 0., 2.))
        .into()
}

/// A selectable card row, outlined in the accent colour while selected.
fn glass_card_button<'a>(
    k: Colors,
    selected: bool,
    pad_xy: [u16; 2],
    content: impl Into<El<'a>>,
    msg: Option<Msg>,
) -> El<'a> {
    button(content)
        .width(Length::Fill)
        .padding(pad_xy)
        .on_press_maybe(msg)
        .style(button_paint(k, Btn::Card(selected)))
        .into()
}

/// The setting behind the switch named `id` (a `Switch`'s name).
fn switch_value(c: &beaucold::config::Config, id: &str) -> Option<bool> {
    Some(match id {
        "Monitoring" => c.monitoring,
        "Sessions" => c.watch_sessions,
        "Vnc" => c.watch_vnc,
        "Ssh" => c.watch_ssh,
        "GitHubSsh" => c.allow_github_ssh,
        "Rdp" => c.watch_rdp,
        "Tools" => c.watch_tools,
        "Processes" => c.watch_processes,
        "Alerts" => c.auto_alert_modal,
        "Screenshots" => c.screenshot_alerts,
        "Devices" => c.device_alerts,
        _ => return None,
    })
}

/// Shorten a path inside `home` to `~/...`.
fn tilde_path(home: &Path, path: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rel) if !rel.as_os_str().is_empty() => format!("~/{}", rel.display()),
        _ => path.display().to_string(),
    }
}

/// Clean short name for Vault browser cards (`Zen Browser` -> `Zen`).
fn browser_title(b: &beaucold::browsers::Browser) -> &'static str {
    match b.id {
        "zen" => "Zen",
        _ => b.name,
    }
}

/// Pastel icon badge background & glyph colour for a browser.
fn browser_palette(id: &str, dark: bool) -> (Color, Color) {
    match id {
        "firefox" | "brave" | "opera" | "vivaldi" => {
            if dark {
                (Color::from_rgba8(251, 146, 60, 0.22), rgb(0xfdba74))
            } else {
                (rgb(0xffe2cc), rgb(0xc2410c))
            }
        }
        "librewolf" | "floorp" => {
            if dark {
                (Color::from_rgba8(167, 139, 250, 0.22), rgb(0xc4b5fd))
            } else {
                (rgb(0xe9defc), rgb(0x6d28d9))
            }
        }
        _ => {
            if dark {
                (Color::from_rgba8(96, 165, 250, 0.22), rgb(0x93c5fd))
            } else {
                (rgb(0xdde8ff), rgb(0x1d4ed8))
            }
        }
    }
}

fn folder_palette(k: Colors) -> (Color, Color) {
    if k.dark {
        (Color::from_rgba(1., 1., 1., 0.10), k.secondary)
    } else {
        (rgb(0xefe6dc), rgb(0x5c5249))
    }
}

#[derive(Clone, Copy)]
enum BadgeState {
    Locked,
    Unlocked,
    Neutral,
}

fn vault_badge<'a>(k: Colors, state: BadgeState, label_str: &str) -> El<'a> {
    let (fg, bg) = match state {
        BadgeState::Locked => {
            if k.dark {
                (rgb(0xffd479), Color::from_rgba8(255, 185, 70, 0.22))
            } else {
                (rgb(0x8a4b00), Color::from_rgba8(255, 200, 120, 0.48))
            }
        }
        BadgeState::Unlocked => {
            if k.dark {
                (rgb(0x6ee7b7), Color::from_rgba8(74, 222, 128, 0.22))
            } else {
                (rgb(0x0f5b33), Color::from_rgba8(120, 220, 160, 0.48))
            }
        }
        BadgeState::Neutral => (k.secondary, alpha(k.secondary, 0.14)),
    };
    container(strong(label_str, 11, fg))
        .padding([3, 9])
        .style(fill(bg, 999.))
        .into()
}

/// A rounded grouped list, with hairlines between rows.
fn group<'a>(k: Colors, rows: Vec<El<'a>>) -> El<'a> {
    let mut col = Column::new();
    let n = rows.len();
    for (i, r) in rows.into_iter().enumerate() {
        col = col.push(r);
        if i + 1 < n {
            col = col.push(container(hline(k)).padding(pad(0., 0., 0., 12.)));
        }
    }
    container(col)
        .width(Length::Fill)
        .style(glass::card(k, 12., None))
        .into()
}

fn setting<'a>(k: Colors, name: &str, detail: Option<String>, control: El<'a>) -> El<'a> {
    let mut left = Column::new().spacing(2).push(label(name, 13, k.text));
    if let Some(d) = detail {
        left = left.push(label(d, 11, k.secondary));
    }
    row![left.width(Length::Fill), control]
        .spacing(10)
        .align_y(Alignment::Center)
        .padding([8, 12])
        .into()
}

/// A setting with a wide control: beside its text when there's room,
/// below it (full width) when there isn't.
fn setting_wide<'a>(
    k: Colors,
    name: &str,
    detail: Option<String>,
    control: El<'a>,
    stacked: bool,
) -> El<'a> {
    if !stacked {
        return setting(k, name, detail, control);
    }
    let mut col = Column::new().spacing(2).push(label(name, 13, k.text));
    if let Some(d) = detail {
        col = col.push(label(d, 11, k.secondary));
    }
    col.push(container(control).padding(pad(8., 0., 0., 0.)))
        .padding([10, 12])
        .width(Length::Fill)
        .into()
}

/// Lay `items` out `per_row` to a row, rows filled with equal widths.
fn grid_of<'a>(items: Vec<El<'a>>, per_row: usize) -> El<'a> {
    let per_row = per_row.max(1);
    let mut grid = Column::new().spacing(12);
    let mut line = Row::new().spacing(12);
    let mut in_line = 0;
    for item in items {
        line = line.push(container(item).width(Length::FillPortion(1)));
        in_line += 1;
        if in_line == per_row {
            grid = grid.push(line);
            line = Row::new().spacing(12);
            in_line = 0;
        }
    }
    if in_line > 0 {
        for _ in in_line..per_row {
            line = line.push(Space::new().width(Length::FillPortion(1)));
        }
        grid = grid.push(line);
    }
    grid.into()
}

/// The width a segmented control with these options takes.
fn segmented_width(names: &[&str]) -> f32 {
    let longest = names.iter().map(|n| n.chars().count()).max().unwrap_or(4);
    (longest as f32 * 7. + 30.) * names.len() as f32 + 6.
}

fn dot(c: Color, size: f32) -> El<'static> {
    container(Space::new().width(size).height(size))
        .style(fill(c, size / 2.))
        .into()
}

/// Bundled maintainer GitHub avatar, decoded once and masked to an
/// anti-aliased 2x HiDPI circle.
fn solarian_avatar() -> Option<image::Handle> {
    static CACHE: std::sync::OnceLock<Option<image::Handle>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            const SIZE: u32 = 76;
            let img =
                ::image::load_from_memory(include_bytes!("../../assets/solarian.jpg")).ok()?;
            let mut rgba = img
                .resize_to_fill(SIZE, SIZE, ::image::imageops::FilterType::Lanczos3)
                .to_rgba8();
            let center = SIZE as f32 * 0.5;
            let radius = center - 0.5;
            for y in 0..SIZE {
                let dy = y as f32 + 0.5 - center;
                for x in 0..SIZE {
                    let dx = x as f32 + 0.5 - center;
                    let cov = (radius + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0., 1.);
                    let p = rgba.get_pixel_mut(x, y);
                    p[3] = (f32::from(p[3]) * cov).round() as u8;
                }
            }
            Some(image::Handle::from_rgba(SIZE, SIZE, rgba.into_raw()))
        })
        .clone()
}

/// One browser row in the Vault split view: `(browser, folders, whole, protected, size)`.
type VaultBrowserSpec = (
    &'static beaucold::browsers::Browser,
    Vec<PathBuf>,
    bool,
    bool,
    Option<u64>,
);

impl App {
    fn k(&self) -> Colors {
        Colors::new(self.appearance())
    }

    // ------------------------------------------------------------ Layout

    /// Narrow window: the sidebar folds to icons.
    fn compact(&self) -> bool {
        self.window_size.width < 860.
    }

    fn side_width(&self) -> f32 {
        if self.compact() {
            SIDEBAR_COMPACT
        } else {
            SIDEBAR
        }
    }

    /// The width pages get, inside the main area's margins.
    fn content_width(&self) -> f32 {
        (self.window_size.width - self.side_width() - 1. - 72.).clamp(200., MAX_CONTENT)
    }

    /// Settings sections as tabs across the top instead of a column.
    fn settings_tabs(&self) -> bool {
        self.window_size.width < 920.
    }

    /// The width of a settings row's content.
    fn settings_row_width(&self) -> f32 {
        let nav = if self.settings_tabs() {
            0.
        } else {
            SETTINGS_NAV + 18.
        };
        self.content_width() - nav - 44. - 26.
    }

    /// Whether a control this wide should drop under its text.
    fn stack(&self, control: f32) -> bool {
        self.settings_row_width() < control + 180.
    }

    /// How far the switch `id` has slid since it was last flipped (1 when
    /// it isn't moving).
    fn flip(&self, id: &str) -> f32 {
        if let Some((key, at)) = &self.flipped {
            if key == id {
                return ease_in_out(since(*at, 0.2));
            }
        }
        // A security level flips several switches at once: slide each one
        // it changed.
        if let Some((before, at)) = &self.preset_changed {
            if switch_value(before, id) != switch_value(&self.c, id) {
                return ease_in_out(since(*at, 0.2));
            }
        }
        1.
    }

    /// Where a segmented control's pill was before its last change, and how
    /// far the slide has played.
    fn slid(&self, id: &str) -> Option<(usize, f32)> {
        match &self.segment_moved {
            Some((key, before, at)) if *key == id => Some((*before, since(*at, 0.22))),
            _ => None,
        }
    }

    fn t(&self) -> f32 {
        self.clock.elapsed().as_secs_f32()
    }

    /// The backdrop for the current look.
    fn backdrop(&self, k: Colors) -> El<'_> {
        glass::backdrop(&self.backdrops[usize::from(k.dark)])
    }

    pub(super) fn render(&self) -> El<'_> {
        let k = self.k();
        let slide = (1. - ease_out(since(self.tab_changed, 0.22))) * 8.;
        let body: El = match self.tab {
            Tab::Home => self.home(k),
            Tab::Monitor => self.monitor(k),
            Tab::LogTime => self.log_time(k),
            Tab::Vault => self.split(k, self.vault(k), self.vault_inspector(k)),
            Tab::Share => self.share(k),
            Tab::Settings => self.settings_split(k),
        };
        // The empty strip along the top moves the window, like a title bar.
        let drag =
            mouse_area(Space::new().width(Length::Fill).height(36)).on_press(Msg::TitlePress);
        let main = column![
            drag,
            container(
                container(body)
                    .max_width(MAX_CONTENT)
                    .width(Length::Fill)
                    .height(Length::Fill)
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(alignment::Horizontal::Center)
            .padding(pad(slide, 36., 0., 36.)),
            self.status_bar(k),
        ]
        .width(Length::Fill)
        .height(Length::Fill);
        let content = row![self.sidebar(k), main]
            .width(Length::Fill)
            .height(Length::Fill);
        let base: El = iced::widget::Stack::new()
            .push(self.backdrop(k))
            .push(content)
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
        match &self.modal {
            Some(m) => Element::new(Layers {
                base,
                dialog: self.sheet(k, m),
            }),
            None => base,
        }
    }

    /// The page on the left (scrolling) and the inspector card on the right.
    fn split<'a>(&'a self, k: Colors, page: El<'a>, inspector: El<'a>) -> El<'a> {
        let left = scrollable(
            container(page)
                .width(Length::Fill)
                .padding(pad(0., 6., 12., 0.)),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(rail(k));
        let right = container(glass::panel(
            k,
            16.,
            None,
            container(inspector)
                .padding(20)
                .width(Length::Fill)
                .height(Length::Fill),
        ))
        .padding(pad(0., 0., 8., 0.))
        .width(if self.content_width() < 720. {
            INSPECTOR_NARROW
        } else {
            INSPECTOR
        })
        .height(Length::Fill);
        row![left, right].spacing(18).height(Length::Fill).into()
    }

    /// A page on its own card, scrolling inside it.
    fn sheet_panel<'a>(&'a self, k: Colors, page: El<'a>) -> El<'a> {
        container(glass::panel(
            k,
            16.,
            None,
            scrollable(container(page).width(Length::Fill).padding(22))
                .height(Length::Fill)
                .style(rail(k)),
        ))
        .padding(pad(0., 0., 8., 0.))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    /// The sidebar: window controls, the name, the pages, and the state of
    /// monitoring at the bottom.
    fn sidebar(&self, k: Colors) -> El<'_> {
        let mut nav = Column::new().spacing(2);
        for (tab, glyph, name) in [
            (Tab::Home, Icon::Desktop, "Home"),
            (Tab::Monitor, Icon::Radar, "Monitor"),
            (Tab::LogTime, Icon::Activity, "Log time"),
            (Tab::Vault, Icon::Lock, "Vault"),
            (Tab::Share, Icon::Download, "Share"),
            (Tab::Settings, Icon::Settings, "Settings"),
        ] {
            let on = self.tab == tab;
            if self.compact() {
                // Icons only; a dot marks unseen alerts.
                let mut glyph_row =
                    row![icon(glyph, 17).color(if on { k.text } else { k.secondary })]
                        .spacing(3)
                        .align_y(Alignment::Start);
                if tab == Tab::Monitor && self.unseen > 0 {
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
            if tab == Tab::Monitor && self.unseen > 0 {
                item = item.push(
                    container(strong(self.unseen.min(99), 10, Color::WHITE))
                        .padding([1, 6])
                        .style(fill(k.accent, 999.)),
                );
            }
            if matches!(tab, Tab::Share | Tab::LogTime) {
                item = item.push(
                    container(strong("Soon", 10, k.accent))
                        .padding([2, 7])
                        .style(fill(alpha(k.accent, 0.14), 999.)),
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
        let brand = row![
            icon(Icon::Shield, 18).color(k.accent),
            text("BeauCold")
                .size(21)
                .color(k.text)
                .font(crate::theme::serif_font()),
        ]
        .spacing(9)
        .align_y(Alignment::Center);
        let compact = self.compact();
        let brand: El = if compact {
            container(icon(Icon::Shield, 18).color(k.accent))
                .width(Length::Fill)
                .align_x(alignment::Horizontal::Center)
                .into()
        } else {
            brand.into()
        };
        let edge_pad = if compact { 10. } else { 12. };
        let column = column![
            container(self.traffic_lights(k)).padding(pad(
                4.,
                if compact { 0. } else { 4. },
                20.,
                if compact { 0. } else { 4. }
            )),
            container(brand).padding(pad(0., 6., 18., if compact { 0. } else { 6. })),
            nav,
            Space::new().height(Length::Fill),
            self.quiet_line(k),
        ]
        .height(Length::Fill)
        .padding(pad(10., edge_pad, 14., edge_pad));
        let side_bg = if k.dark { rgb(0x1f1e1d) } else { rgb(0xefece3) };
        let edge = if k.dark { rgb(0x33322f) } else { rgb(0xe3dfd3) };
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

    /// One quiet line at the bottom of the sidebar: is everything fine on
    /// this post? Opens the session's status.
    fn quiet_line(&self, k: Colors) -> El<'_> {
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

    fn traffic_lights(&self, k: Colors) -> El<'_> {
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
            row![
                light(0xff5f57, Icon::X, Msg::Background),
                light(0xfebc2e, Icon::Minus, Msg::Minimize),
                light(0x28c840, Icon::Plus, Msg::ToggleMaximize),
            ]
            .spacing(8),
        )
        .on_enter(Msg::TrafficHover(true))
        .on_exit(Msg::TrafficHover(false))
        .into()
    }

    fn status_bar(&self, k: Colors) -> El<'_> {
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

    // ------------------------------------------------------------------- Home

    /// An area's state for its button and popup: words, dot colour,
    /// whether it needs a look, and whether its checks are on.
    fn area_state(&self, k: Colors, area: usize) -> (String, Color, bool, bool) {
        let c = &self.c;
        let on = c.monitoring
            && match area {
                0 => c.watch_vnc || c.watch_rdp || c.watch_ssh || c.watch_tools || c.watch_sessions,
                1 => c.watch_processes,
                _ => c.device_alerts || c.screenshot_alerts,
            };
        let n = self.review[area];
        if n > 0 {
            return (format!("{n} to review"), k.accent, true, on);
        }
        if !c.monitoring {
            return ("Paused".into(), k.tertiary, false, on);
        }
        if !on {
            return ("Off".into(), k.tertiary, false, on);
        }
        if area == 2 && (self.camera_in_use || self.microphone_in_use) {
            let what = match (self.camera_in_use, self.microphone_in_use) {
                (true, true) => "Camera and mic in use",
                (true, false) => "Camera in use",
                _ => "Microphone in use",
            };
            return (what.into(), k.warning, false, on);
        }
        let calm = match area {
            0 => "No one is connected",
            1 => "Nothing unusual",
            _ => "Not in use",
        };
        (calm.into(), k.success, false, on)
    }

    /// Monitor: how each area is, as four big buttons that open their status
    /// popup, and the everyday actions. The details stay in the log.
    fn monitor(&self, k: Colors) -> El<'_> {
        let to_review: u32 = self.review.iter().sum();
        let (heading, sub) = if !self.active() {
            (
                "Checks are paused.".to_string(),
                "Resume them to hear about anything unusual.",
            )
        } else if self.unseen > 0 {
            let n = to_review.max(1);
            (
                if n == 1 {
                    "One thing to review.".to_string()
                } else {
                    format!("{n} things to review.")
                },
                "Open an area to see how it is.",
            )
        } else {
            (
                "Your post is quiet.".to_string(),
                "Nothing unusual right now.",
            )
        };
        let managed = self
            .c
            .encrypt_dirs
            .iter()
            .any(|d| vault::managed(&self.p, d));
        let open = self.open_dirs.len();
        let files = if open > 0 {
            (format!("{open} open"), k.warning)
        } else if managed {
            ("All locked".to_string(), k.success)
        } else {
            ("Nothing protected yet".to_string(), k.tertiary)
        };
        let card = |glyph: Icon,
                    name: &'static str,
                    state: String,
                    color: Color,
                    alert: bool,
                    msg: Msg|
         -> El<'_> {
            let glyph_box = container(icon(glyph, 18).color(if alert { k.accent } else { k.text }))
                .width(40)
                .height(40)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(fill(
                    if alert {
                        alpha(k.accent, 0.16)
                    } else if k.dark {
                        rgb(0x3a3936)
                    } else {
                        rgb(0xf3efe5)
                    },
                    12.,
                ));
            button(
                row![
                    glyph_box,
                    column![
                        strong(name, 14, k.text),
                        row![dot(color, 7.), label(state, 12, k.secondary)]
                            .spacing(7)
                            .align_y(Alignment::Center),
                    ]
                    .spacing(4)
                    .width(Length::Fill),
                    icon(Icon::ChevronRight, 14).color(k.tertiary),
                ]
                .spacing(14)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(18)
            .on_press(msg)
            .style(button_paint(k, Btn::Tile(alert)))
            .into()
        };
        let area = |i: usize, glyph: Icon, name: &'static str| -> El<'_> {
            let (state, color, alert, _) = self.area_state(k, i);
            card(glyph, name, state, color, alert, Msg::Status(Some(i)))
        };
        let cards = vec![
            area(0, Icon::Desktop, "Remote access"),
            area(1, Icon::AlertTriangle, "Suspicious actions"),
            area(2, Icon::Eye, "Camera & screen"),
            card(
                Icon::Lock,
                "Your files",
                files.0,
                files.1,
                false,
                Msg::Tab(Tab::Vault),
            ),
        ];
        // Two columns, or one when the window is narrow.
        let per_row = if self.content_width() < 600. { 1 } else { 2 };
        let grid = grid_of(cards, per_row);
        let mut actions = Row::new().spacing(10);
        if self.unseen > 0 {
            actions = actions.push(btn(
                k,
                Btn::Primary,
                Some(Icon::Check),
                "Mark as seen",
                Some(Msg::Ack),
            ));
        }
        actions = actions
            .push(btn(
                k,
                if self.unseen > 0 {
                    Btn::Push
                } else {
                    Btn::Primary
                },
                Some(Icon::Lock),
                "Lock everything",
                (open > 0 && !self.busy).then_some(Msg::LockAll),
            ))
            .push(if self.c.monitoring {
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::Pause),
                    "Pause checks",
                    Some(Msg::Toggle(Switch::Monitoring, false)),
                )
            } else {
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::Play),
                    "Resume checks",
                    Some(Msg::Toggle(Switch::Monitoring, true)),
                )
            });
        let checked = match self.last_check.map(|t| t.elapsed().as_secs()) {
            Some(s) if s < 5 => "Last checked just now".to_string(),
            Some(s) => format!("Last checked {s}s ago"),
            None => String::new(),
        };
        column![
            text(heading)
                .size(40)
                .color(k.text)
                .font(crate::theme::serif_font()),
            container(label(sub, 14, k.secondary)).padding(pad(6., 0., 0., 1.)),
            container(grid).padding(pad(30., 0., 0., 0.)),
            container(actions).padding(pad(20., 0., 0., 0.)),
            Space::new().height(Length::Fill),
            label(checked, 12, k.tertiary),
        ]
        .max_width(760)
        .height(Length::Fill)
        .padding(pad(28., 20., 8., 20.))
        .into()
    }

    /// Home: a greeting, log time (planned), and the tools of this post.
    fn home(&self, k: Colors) -> El<'_> {
        use chrono::Timelike;
        let greeting = match chrono::Local::now().hour() {
            5..=11 => "Good morning.",
            12..=17 => "Good afternoon.",
            _ => "Good evening.",
        };
        let sub = if self.unseen > 0 {
            "Something on your session needs a look."
        } else {
            "Here's your post today."
        };
        // Log time: planned, so its card shows the layout without numbers.
        let figure = |value: &'static str, name: &'static str, size: f32| -> El<'_> {
            column![
                text(value)
                    .size(size)
                    .color(k.tertiary)
                    .font(crate::theme::serif_font()),
                label(name, 12, k.tertiary),
            ]
            .spacing(4)
            .into()
        };
        let mut bars = Row::new().spacing(7).align_y(Alignment::End);
        let mut days = Row::new().spacing(7);
        for d in ["M", "T", "W", "T", "F", "S", "S"] {
            bars = bars.push(container(Space::new().width(16).height(6)).style(fill(k.track, 4.)));
            days = days.push(
                container(label(d, 10, k.tertiary))
                    .width(16)
                    .align_x(alignment::Horizontal::Center),
            );
        }
        let log_card = button(
            row![
                figure("–h –m", "Logged today", 40.),
                container(Space::new().width(1).height(44)).style(fill(k.separator, 0.)),
                figure("–h –m", "This week", 26.),
                fill_w(),
                column![
                    container(strong("Soon", 10, k.accent))
                        .padding([2, 7])
                        .style(fill(alpha(k.accent, 0.14), 999.)),
                    if self.content_width() < 600. {
                        Element::from(Space::new())
                    } else {
                        container(column![bars, days].spacing(6))
                            .padding(pad(8., 0., 0., 0.))
                            .into()
                    },
                ]
                .align_x(Alignment::End),
            ]
            .spacing(24)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([20, 24])
        .on_press(Msg::Tab(Tab::LogTime))
        .style(button_paint(k, Btn::Tile(false)));

        let managed = self
            .c
            .encrypt_dirs
            .iter()
            .any(|d| vault::managed(&self.p, d));
        let open = self.open_dirs.len();
        let vault_state = if open > 0 {
            (format!("{open} open"), k.warning)
        } else if managed {
            ("All locked".to_string(), k.success)
        } else {
            ("Not set up".to_string(), k.tertiary)
        };
        let review: u32 = self.review.iter().sum();
        let session_state = if review > 0 || self.unseen > 0 {
            (format!("{} to review", review.max(1)), k.accent, true)
        } else if !self.active() {
            ("Paused".to_string(), k.tertiary, false)
        } else {
            ("All good".to_string(), k.success, false)
        };
        let tool = |glyph: Icon,
                    name: &'static str,
                    state: String,
                    color: Option<Color>,
                    alert: bool,
                    msg: Msg|
         -> El<'_> {
            let badge = container(icon(glyph, 17).color(if alert { k.accent } else { k.text }))
                .width(36)
                .height(36)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(fill(
                    if alert {
                        alpha(k.accent, 0.16)
                    } else if k.dark {
                        rgb(0x3a3936)
                    } else {
                        rgb(0xf3efe5)
                    },
                    11.,
                ));
            let mut line = Row::new().spacing(6).align_y(Alignment::Center);
            if let Some(c) = color {
                line = line.push(dot(c, 7.));
            }
            line = line.push(label(state, 12, k.secondary));
            button(column![badge, column![strong(name, 14, k.text), line].spacing(3)].spacing(12))
                .width(Length::Fill)
                .padding(16)
                .on_press(msg)
                .style(button_paint(k, Btn::Tile(alert)))
                .into()
        };
        let tools = vec![
            tool(
                Icon::Lock,
                "Vault",
                vault_state.0,
                Some(vault_state.1),
                false,
                Msg::Tab(Tab::Vault),
            ),
            tool(
                Icon::Download,
                "Share",
                "Coming soon".into(),
                None,
                false,
                Msg::Tab(Tab::Share),
            ),
            tool(
                Icon::Shield,
                "Session",
                session_state.0,
                Some(session_state.1),
                session_state.2,
                Msg::Status(None),
            ),
        ];
        let per_row = if self.content_width() < 520. {
            1
        } else if self.content_width() < 680. {
            2
        } else {
            3
        };
        let tools = grid_of(tools, per_row);
        column![
            text(greeting)
                .size(40)
                .color(k.text)
                .font(crate::theme::serif_font()),
            container(label(sub, 14, k.secondary)).padding(pad(6., 0., 0., 1.)),
            container(log_card).padding(pad(28., 0., 0., 0.)),
            container(tools).padding(pad(14., 0., 0., 0.)),
        ]
        .max_width(760)
        .padding(pad(28., 20., 8., 20.))
        .into()
    }

    /// Log time: planned. The page shows what it will hold, without numbers.
    fn log_time(&self, k: Colors) -> El<'_> {
        let soon = row![
            container(icon(Icon::Activity, 20).color(k.accent))
                .width(44)
                .height(44)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(fill(alpha(k.accent, 0.14), 12.)),
            column![
                strong("Coming in a future version", 15, k.text),
                label(
                    "BeauCold will count the time your session is in use on this post, without the time it's locked.",
                    12,
                    k.secondary
                ),
            ]
            .spacing(4)
            .width(Length::Fill),
        ]
        .spacing(16)
        .align_y(Alignment::Center);
        let stat = |name: &'static str| -> El<'_> {
            glass::panel(
                k,
                16.,
                None,
                container(
                    column![
                        text("–h –m")
                            .size(30)
                            .color(k.tertiary)
                            .font(crate::theme::serif_font()),
                        label(name, 12, k.tertiary),
                    ]
                    .spacing(6),
                )
                .padding([16, 18])
                .width(Length::Fill),
            )
        };
        let mut week = Row::new().spacing(14).align_y(Alignment::End);
        for d in ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"] {
            week = week.push(
                column![
                    container(Space::new().width(Length::Fill).height(6)).style(fill(k.track, 5.)),
                    label(d, 11, k.tertiary),
                ]
                .spacing(6)
                .align_x(Alignment::Center)
                .width(Length::Fill),
            );
        }
        let week_card = glass::panel(
            k,
            16.,
            None,
            container(column![
                caption(k, "This week"),
                container(week).padding(pad(40., 0., 0., 0.))
            ])
            .padding([16, 18])
            .width(Length::Fill),
        );
        column![
            text("Log time.")
                .size(40)
                .color(k.text)
                .font(crate::theme::serif_font()),
            container(label(
                "Time your session was in use. Locked time doesn't count.",
                14,
                k.secondary
            ))
            .padding(pad(6., 0., 0., 1.)),
            container(glass::panel(
                k,
                16.,
                None,
                container(soon).padding([20, 22])
            ))
            .padding(pad(26., 0., 0., 0.)),
            container(row![stat("Today"), stat("This week"), stat("This month")].spacing(12))
                .padding(pad(12., 0., 0., 0.)),
            container(week_card).padding(pad(12., 0., 0., 0.)),
        ]
        .max_width(760)
        .padding(pad(28., 20., 8., 20.))
        .into()
    }

    /// The status popup: one area in detail, or the three areas to pick from.
    fn status_sheet(&self, k: Colors, area: Option<usize>) -> El<'_> {
        const AREAS: [(Icon, &str, &str); 3] = [
            (
                Icon::Desktop,
                "Remote access",
                "Someone reaching your session from another computer",
            ),
            (
                Icon::AlertTriangle,
                "Suspicious actions",
                "Programs doing things you didn't ask for",
            ),
            (
                Icon::Eye,
                "Camera & screen",
                "Your camera, microphone or screen being used",
            ),
        ];
        let close = button(icon(Icon::X, 14).color(k.tertiary))
            .padding(8)
            .on_press(Msg::Close)
            .style(button_paint(k, Btn::Plain));
        let glyph_box = |glyph: Icon, alert: bool| -> El<'_> {
            container(icon(glyph, 18).color(if alert { k.accent } else { k.text }))
                .width(40)
                .height(40)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(fill(
                    if alert {
                        alpha(k.accent, 0.16)
                    } else if k.dark {
                        rgb(0x3a3936)
                    } else {
                        rgb(0xf3efe5)
                    },
                    12.,
                ))
                .into()
        };
        let Some(area) = area else {
            // All three areas, each opening its own popup.
            let mut rows = Column::new().spacing(8);
            for (i, (glyph, name, _)) in AREAS.into_iter().enumerate() {
                let (state, color, alert, _) = self.area_state(k, i);
                rows = rows.push(
                    button(
                        row![
                            glyph_box(glyph, alert),
                            column![
                                strong(name, 14, k.text),
                                row![dot(color, 7.), label(state, 12, k.secondary)]
                                    .spacing(7)
                                    .align_y(Alignment::Center),
                            ]
                            .spacing(3)
                            .width(Length::Fill),
                            icon(Icon::ChevronRight, 14).color(k.tertiary),
                        ]
                        .spacing(12)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding(12)
                    .on_press(Msg::Status(Some(i)))
                    .style(button_paint(k, Btn::Tile(alert))),
                );
            }
            let mut note = Column::new();
            if self.limited_coverage() {
                note = note.push(
                    container(label(
                        "Some checks can't run on this post, so a few things may go unnoticed.",
                        12,
                        k.warning,
                    ))
                    .padding(pad(12., 0., 0., 0.)),
                );
            }
            return column![
                row![
                    column![
                        strong("Your session", 15, k.text),
                        label("What BeauCold keeps an eye on for you.", 12, k.secondary),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    close,
                ]
                .align_y(Alignment::Center),
                container(rows).padding(pad(16., 0., 0., 0.)),
                note,
            ]
            .into();
        };
        let area = area.min(2);
        let (glyph, name, about) = AREAS[area];
        let (state, color, alert, on) = self.area_state(k, area);
        let stats = self.areas[area];
        let today = stats.today();
        let last = stats.last().map(|t| {
            if t.date_naive() == chrono::Local::now().date_naive() {
                t.format("%H:%M").to_string()
            } else {
                t.format("%-d %b").to_string()
            }
        });
        let context = if alert {
            format!("Last at {}.", last.clone().unwrap_or_default())
        } else if !self.c.monitoring {
            "Checks are paused. Turn them back on in Settings.".to_string()
        } else if !on {
            "This check is turned off.".to_string()
        } else {
            "Checked just now. You'll get an alert the moment that changes.".to_string()
        };
        let fact = |name: &'static str, value: String| -> El<'_> {
            container(column![label(name, 11, k.tertiary), strong(value, 14, k.text)].spacing(3))
                .width(Length::Fill)
                .padding([10, 12])
                .style(glass::card(k, 12., None))
                .into()
        };
        let facts = row![
            fact(
                "Today",
                match today {
                    0 => "Nothing".to_string(),
                    1 => "1 time".to_string(),
                    n => format!("{n} times"),
                }
            ),
            fact("Last time", last.unwrap_or_else(|| "Never".into())),
            fact(
                "Checks",
                if !self.c.monitoring {
                    "Paused"
                } else if on {
                    "On"
                } else {
                    "Off"
                }
                .to_string()
            ),
        ]
        .spacing(8);
        let settings_link = button(
            row![
                label("Settings", 13, k.accent),
                icon(Icon::ChevronRight, 12).color(k.accent)
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding([8, 4])
        .on_press(Msg::StatusSettings)
        .style(button_paint(k, Btn::Plain));
        let lock = btn(
            k,
            Btn::Push,
            Some(Icon::Lock),
            "Lock everything",
            (!self.open_dirs.is_empty() && !self.busy).then_some(Msg::LockAll),
        );
        let buttons = if alert {
            row![
                btn(k, Btn::Primary, None, "Mark as seen", Some(Msg::Ack)),
                lock,
                fill_w(),
                settings_link
            ]
        } else {
            row![
                btn(k, Btn::Push, None, "Close", Some(Msg::Close)),
                fill_w(),
                settings_link
            ]
        }
        .spacing(8)
        .align_y(Alignment::Center);
        column![
            row![
                glyph_box(glyph, alert),
                column![strong(name, 15, k.text), label(about, 12, k.secondary)]
                    .spacing(2)
                    .width(Length::Fill),
                close,
            ]
            .spacing(12)
            .align_y(Alignment::Center),
            container(
                row![
                    dot(color, 10.),
                    text(state)
                        .size(28)
                        .color(k.text)
                        .font(crate::theme::serif_font())
                ]
                .spacing(10)
                .align_y(Alignment::Center)
            )
            .padding(pad(18., 0., 0., 0.)),
            container(label(context, 13, k.secondary)).padding(pad(4., 0., 0., 0.)),
            container(facts).padding(pad(18., 0., 0., 0.)),
            container(buttons).padding(pad(20., 0., 0., 0.)),
        ]
        .into()
    }

    /// Sharing files with other posts over the cluster's network: planned,
    /// so this page says what it will do.
    fn share(&self, k: Colors) -> El<'_> {
        let soon = row![
            container(icon(Icon::Download, 20).color(k.accent))
                .width(44)
                .height(44)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(fill(alpha(k.accent, 0.14), 12.)),
            column![
                strong("Coming in a future version", 15, k.text),
                label(
                    "Drop files or folders, pick a post, and they go straight there at local network speed.",
                    12,
                    k.secondary
                ),
            ]
            .spacing(4)
            .width(Length::Fill),
            btn(k, Btn::Primary, None, "Choose files…", None),
        ]
        .spacing(16)
        .align_y(Alignment::Center);
        let point = |title: &'static str, detail: &'static str| -> El<'_> {
            row![
                dot(k.accent, 7.),
                column![strong(title, 13, k.text), label(detail, 12, k.secondary)].spacing(2),
            ]
            .spacing(12)
            .align_y(Alignment::Center)
            .into()
        };
        let plan = column![
            point(
                "Fast",
                "Files go post to post over the cluster's network, not the internet."
            ),
            point("Private", "Nothing leaves the cluster."),
            point(
                "Only when you want",
                "Nobody can send you anything until you turn receiving on, and you accept each transfer."
            ),
        ]
        .spacing(16);
        column![
            text("Share on the cluster.")
                .size(40)
                .color(k.text)
                .font(crate::theme::serif_font()),
            container(label(
                "Send big files straight to another post.",
                14,
                k.secondary
            ))
            .padding(pad(6., 0., 0., 1.)),
            container(glass::panel(
                k,
                16.,
                None,
                container(soon).padding([20, 22])
            ))
            .padding(pad(30., 0., 0., 0.)),
            container(glass::panel(
                k,
                16.,
                None,
                container(plan).padding([20, 22])
            ))
            .padding(pad(14., 0., 0., 0.)),
        ]
        .max_width(760)
        .padding(pad(28., 20., 8., 20.))
        .into()
    }

    // ------------------------------------------------------------------ Vault

    /// Browsers and standalone folders shown on the Vault split view.
    fn vault_lists(&self) -> (Vec<VaultBrowserSpec>, Vec<(usize, PathBuf)>) {
        let mut browsers = Vec::new();
        for b in beaucold::browsers::BROWSERS {
            let measured = self.browsers.iter().find(|info| info.browser.id == b.id);
            let folders: Vec<PathBuf> = match measured {
                Some(info) if !info.folders.is_empty() => info.folders.clone(),
                _ => vault::browser_folders_in(&self.c.encrypt_dirs, &self.p.home_dir, b),
            };
            if !folders.is_empty() {
                let whole = vault::covers_profile(&folders, &self.p.home_dir, b);
                let size = measured.and_then(|info| info.size);
                browsers.push((b, folders, whole, true, size));
            }
        }
        let folders: Vec<(usize, PathBuf)> = self
            .c
            .encrypt_dirs
            .iter()
            .enumerate()
            .filter(|(_, d)| beaucold::browsers::for_profile(&self.p.home_dir, d).is_none())
            .map(|(i, d)| (i, d.clone()))
            .collect();

        // Nothing protected yet: surface installed browsers so the person can
        // inspect and protect one right away.
        if browsers.is_empty() && folders.is_empty() {
            for info in &self.browsers {
                browsers.push((info.browser, Vec::new(), false, false, info.size));
            }
        }
        (browsers, folders)
    }

    fn active_vault_pick(
        &self,
        browsers: &[VaultBrowserSpec],
        folders: &[(usize, PathBuf)],
    ) -> Option<VaultPick> {
        if let Some(current) = &self.vault_selected {
            let valid = match current {
                VaultPick::Browser(id) => browsers.iter().any(|(b, ..)| b.id == *id),
                VaultPick::Folder(path) => folders.iter().any(|(_, p)| p == path),
            };
            if valid {
                return Some(current.clone());
            }
        }
        browsers
            .first()
            .map(|(b, ..)| VaultPick::Browser(b.id))
            .or_else(|| folders.first().map(|(_, p)| VaultPick::Folder(p.clone())))
    }

    /// One round swatch per accent colour; the chosen one has a ring.
    fn accent_swatches<'a>(&self, k: Colors) -> El<'a> {
        let mut swatches = Row::new().spacing(8).align_y(Alignment::Center);
        for accent in beaucold::config::Accent::ALL {
            let (d, l) = crate::theme::accent_colors(accent);
            let color = rgb(if k.dark { d } else { l });
            let on = self.c.accent == accent;
            swatches = swatches.push(
                button(Space::new().width(18).height(18))
                    .padding(0)
                    .on_press(Msg::SetAccent(accent))
                    .style(move |_: &Theme, status| button::Style {
                        background: Some(color.into()),
                        border: iced::Border {
                            color: if on {
                                k.text
                            } else if status == button::Status::Hovered {
                                alpha(k.text, 0.35)
                            } else {
                                Color::TRANSPARENT
                            },
                            width: if on { 2.5 } else { 2. },
                            radius: 999.into(),
                        },
                        ..Default::default()
                    }),
            );
        }
        swatches.into()
    }

    /// The browser's own app icon, or our glyph on a tinted square when the
    /// desktop has none we can draw.
    fn browser_badge<'a>(
        &self,
        k: Colors,
        browser: &beaucold::browsers::Browser,
        size: f32,
        glyph: f32,
        radius: f32,
    ) -> El<'a> {
        if let Some(handle) = super::appicon::browser_icon(&self.p.home_dir, browser) {
            return container(image(handle).width(size * 0.9).height(size * 0.9))
                .width(size)
                .height(size)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .into();
        }
        let (badge_bg, badge_fg) = browser_palette(browser.id, k.dark);
        let glyph_el: El = if browser.id == "zen" {
            mini_glyph(MiniKind::ZenRing, glyph, badge_fg)
        } else {
            icon(Icon::World, glyph as u16).color(badge_fg).into()
        };
        container(glyph_el)
            .width(size)
            .height(size)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .style(fill(badge_bg, radius))
            .into()
    }

    fn vault(&self, k: Colors) -> El<'_> {
        let (browsers, folders) = self.vault_lists();
        let active = self.active_vault_pick(&browsers, &folders);
        let op = match &self.modal {
            Some(Modal::Pass(m)) if self.busy => Some(*m),
            _ => None,
        };

        let lock_all = btn(
            k,
            Btn::Push,
            Some(Icon::Lock),
            "Lock all",
            (!self.open_dirs.is_empty() && !self.busy).then_some(Msg::LockAll),
        );
        let mut page = Column::new().spacing(10).push(
            row![
                container(page_intro(
                    k,
                    "Vault",
                    "Encrypted folders and browsers. Locked items can't be read without you.",
                ))
                .width(Length::Fill),
                lock_all,
            ]
            .align_y(Alignment::Start),
        );

        if !browsers.is_empty() {
            page = page.push(container(caption(k, "Browsers")).padding(pad(10., 0., 0., 0.)));
            for (browser, b_folders, whole, protected, size) in &browsers {
                let selected = active.as_ref() == Some(&VaultPick::Browser(browser.id));
                let open = *protected
                    && !b_folders.is_empty()
                    && b_folders.iter().all(|f| self.open_dirs.contains(f));
                let icon_box = self.browser_badge(k, browser, 40., 20., 12.);

                let sub = if !protected {
                    match size {
                        Some(bytes) => {
                            format!("Not protected · {:.0} MB", *bytes as f64 / 1_048_576.0)
                        }
                        None => "Open it once to create its profile".to_string(),
                    }
                } else if !whole {
                    "Partly protected · only part of its profile is encrypted".to_string()
                } else if open {
                    "Open now".to_string()
                } else {
                    "Locks when you close it".to_string()
                };

                let (pill_state, pill_text) = match op {
                    Some(Mode::Encrypt) if *protected => (BadgeState::Locked, "Locking…"),
                    Some(Mode::Decrypt | Mode::Startup) if *protected => {
                        (BadgeState::Unlocked, "Unlocking…")
                    }
                    _ if !protected => (BadgeState::Neutral, "Unprotected"),
                    _ if open => (BadgeState::Unlocked, "Unlocked"),
                    _ => (BadgeState::Locked, "Locked"),
                };

                let content = row![
                    icon_box,
                    column![
                        strong(browser_title(browser), 15, k.text),
                        label(sub, 12, k.secondary),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    vault_badge(k, pill_state, pill_text),
                ]
                .spacing(14)
                .align_y(Alignment::Center);

                page = page.push(glass_card_button(
                    k,
                    selected,
                    [13, 16],
                    content,
                    Some(Msg::SelectVault(VaultPick::Browser(browser.id))),
                ));
            }
        }

        if !folders.is_empty() {
            page = page.push(container(caption(k, "Folders")).padding(pad(10., 0., 0., 0.)));
            for (_, dir) in &folders {
                let selected = active.as_ref() == Some(&VaultPick::Folder(dir.clone()));
                let is_managed = vault::managed(&self.p, dir);
                let open = self.open_dirs.contains(dir);
                let missing = is_managed && !open && !dir.exists();
                let (badge_bg, badge_fg) = folder_palette(k);
                let icon_box = container(
                    icon(
                        if missing {
                            Icon::AlertCircle
                        } else {
                            Icon::Folder
                        },
                        20,
                    )
                    .color(if missing { k.warning } else { badge_fg }),
                )
                .width(40)
                .height(40)
                .align_x(alignment::Horizontal::Center)
                .align_y(alignment::Vertical::Center)
                .style(fill(badge_bg, 12.));

                let title_str = dir.file_name().map_or_else(
                    || tilde_path(&self.p.home_dir, dir),
                    |n| n.to_string_lossy().into_owned(),
                );
                let sub_el: El = if missing {
                    label("Deleted while locked · unlock to restore", 12, k.warning).into()
                } else {
                    mono(tilde_path(&self.p.home_dir, dir), k.secondary).into()
                };

                let (pill_state, pill_text) = match op {
                    Some(Mode::Encrypt) => (BadgeState::Locked, "Locking…"),
                    Some(Mode::Decrypt | Mode::Startup) if is_managed => {
                        (BadgeState::Unlocked, "Unlocking…")
                    }
                    _ if !is_managed => (BadgeState::Neutral, "Not encrypted"),
                    _ if open => (BadgeState::Unlocked, "Unlocked"),
                    _ => (BadgeState::Locked, "Locked"),
                };

                let content = row![
                    icon_box,
                    column![strong(title_str, 15, k.text), sub_el]
                        .spacing(2)
                        .width(Length::Fill),
                    vault_badge(k, pill_state, pill_text),
                ]
                .spacing(14)
                .align_y(Alignment::Center);

                page = page.push(glass_card_button(
                    k,
                    selected,
                    [13, 16],
                    content,
                    Some(Msg::SelectVault(VaultPick::Folder(dir.clone()))),
                ));
            }
        }

        if browsers.is_empty() && folders.is_empty() {
            page = page.push(glass::tile(
                k,
                16.,
                None,
                container(label(
                    "Nothing protected yet. Protect a browser profile or any folder inside your home folder below.",
                    13,
                    k.secondary,
                ))
                .padding([16, 18])
                .width(Length::Fill),
            ));
        }

        let add_row = glass::tile(
            k,
            16.,
            Some(if k.dark {
                Color::from_rgba8(42, 43, 51, 0.70)
            } else {
                Color::from_rgba(1., 1., 1., 0.50)
            }),
            button(
                container(
                    row![
                        icon(Icon::Plus, 15).color(k.text),
                        label("Protect a browser or folder", 14, k.text)
                            .font(ui_font(Weight::Medium)),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .align_x(alignment::Horizontal::Center),
            )
            .width(Length::Fill)
            .padding([12, 16])
            .on_press_maybe((!self.busy).then_some(Msg::BrowserGuide(None)))
            .style(button_paint(k, Btn::AddRow)),
        );
        page = page.push(add_row);

        if !self.dir_error.is_empty() {
            page = page.push(label(&self.dir_error, 12, k.danger));
        }

        if let (Some(reason), false) = (&self.helper_refused, self.installing_helper) {
            let mut banner = row![
                icon(Icon::AlertTriangle, 18).color(k.danger),
                column![
                    strong("BeauCold refused your gocryptfs copy", 13, k.text),
                    label(
                        format!("{reason}. It receives your folder password, so it must belong to you and be writable only by you. Installing replaces it with a fresh copy."),
                        12,
                        k.secondary,
                    ),
                ]
                .spacing(3)
                .width(Length::Fill),
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            if self.helper_can_install {
                banner = banner.push(btn(
                    k,
                    Btn::Primary,
                    Some(Icon::Download),
                    "Install",
                    Some(Msg::InstallGocryptfs),
                ));
            }
            page = page.push(glass::tile(
                k,
                16.,
                Some(k.tint(k.danger)),
                container(banner).padding(14).width(Length::Fill),
            ));
        } else if !self.helper_ready && !self.installing_helper {
            let mut banner = row![
                icon(Icon::AlertCircle, 18).color(k.warning),
                column![
                    strong("gocryptfs is not installed", 13, k.text),
                    label(
                        "Encrypted folders need gocryptfs. Install the verified official release here, or use your package manager.",
                        12,
                        k.secondary,
                    ),
                ]
                .spacing(3)
                .width(Length::Fill),
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            if self.helper_can_install {
                banner = banner.push(btn(
                    k,
                    Btn::Primary,
                    Some(Icon::Download),
                    "Install",
                    Some(Msg::InstallGocryptfs),
                ));
            }
            page = page.push(glass::tile(
                k,
                16.,
                Some(k.tint(k.warning)),
                container(banner).padding(14).width(Length::Fill),
            ));
        } else if self.helper_outdated {
            let ver = self
                .helper_version
                .map(|v| v.to_string())
                .unwrap_or_default();
            let (a, b, c) = vault::MIN_GOCRYPTFS_VERSION;
            let detail = match self.helper_update {
                Some(next) => format!(
                    "BeauCold recommends gocryptfs {a}.{b}.{c} or newer. Version {next} is available."
                ),
                None => format!(
                    "BeauCold recommends gocryptfs {a}.{b}.{c} or newer. Update it with your package manager."
                ),
            };
            let mut banner = row![
                icon(Icon::AlertTriangle, 18).color(k.warning),
                column![
                    strong(format!("gocryptfs {ver} is outdated"), 13, k.text),
                    label(detail, 12, k.secondary),
                ]
                .spacing(3)
                .width(Length::Fill),
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            if self.helper_update.is_some() {
                let label_text = if self.installing_helper {
                    "Updating…"
                } else {
                    "Update"
                };
                banner = banner.push(btn(
                    k,
                    Btn::Primary,
                    Some(Icon::Download),
                    label_text,
                    (!self.installing_helper && !self.busy).then_some(Msg::UpdateGocryptfs),
                ));
            }
            page = page.push(glass::tile(
                k,
                16.,
                Some(k.tint(k.warning)),
                container(banner).padding(14).width(Length::Fill),
            ));
        }

        for (dir, backup) in &self.backups {
            page = page.push(glass::tile(
                k,
                16.,
                Some(k.tint(k.warning)),
                container(
                    row![
                        icon(Icon::AlertCircle, 18).color(k.warning),
                        column![
                            strong(
                                format!(
                                    "Unencrypted backup of {} still exists",
                                    tilde_path(&self.p.home_dir, dir)
                                ),
                                13,
                                k.text
                            ),
                            label(
                                if backup.starts_with(&self.p.local_disk) {
                                    "It's only on this computer's local disk: the school may clear it, and administrators can read it. Upload it somewhere safe, then delete it."
                                } else {
                                    "This unencrypted copy from setup is not protected: anyone who can read your home folder, including the school's administrators, can open it. Check your unlocked files, then delete it."
                                },
                                12,
                                k.secondary,
                            ),
                            mono(backup.display(), k.secondary),
                        ]
                        .spacing(3)
                        .width(Length::Fill),
                        column![
                            btn(
                                k,
                                Btn::Push,
                                Some(Icon::ExternalLink),
                                "Show in Files",
                                Some(Msg::ReviewBackup(dir.clone())),
                            ),
                            btn(
                                k,
                                Btn::Destructive,
                                None,
                                "Delete backup",
                                Some(Msg::DeleteBackup(dir.clone())),
                            ),
                        ]
                        .spacing(6),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .padding(14)
                .width(Length::Fill),
            ));
        }
        page.into()
    }

    /// The Vault's right-hand inspector: details for the selected browser or
    /// folder, 2×2 metadata cards, and phone / face / password actions.
    fn vault_inspector<'a>(&'a self, k: Colors) -> El<'a> {
        let (browsers, folders) = self.vault_lists();
        let active = self.active_vault_pick(&browsers, &folders);

        let meta_tile = |title_str: &'static str, value_str: String| -> El<'a> {
            container(
                column![
                    label(title_str, 12, k.secondary),
                    strong(value_str, 15, k.text)
                ]
                .spacing(4),
            )
            .width(Length::FillPortion(1))
            .height(Length::Fill)
            .padding([12, 13])
            .style(glass::card(k, 14., None))
            .into()
        };

        let last_opened = |open: bool| -> String {
            match self.last_opened_how {
                Some(UnlockHow::Phone) => "With your phone".into(),
                Some(UnlockHow::Face) => "With your face".into(),
                Some(UnlockHow::Password) => "With password".into(),
                None if open => "Open now".into(),
                None => "Not yet".into(),
            }
        };

        let primary_pill = |glyph: Option<El<'a>>, txt: String, msg: Option<Msg>| -> El<'a> {
            let mut inner = Row::new().spacing(8).align_y(Alignment::Center);
            if let Some(g) = glyph {
                inner = inner.push(g);
            }
            inner = inner.push(strong(txt, 15, Color::WHITE));
            button(
                container(inner)
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
            )
            .width(Length::Fill)
            .padding([12, 18])
            .on_press_maybe(msg)
            .style(button_paint(k, Btn::Primary))
            .into()
        };

        let secondary_pair = |l_txt: &'static str,
                              l_msg: Option<Msg>,
                              r_txt: &'static str,
                              r_msg: Option<Msg>|
         -> El<'a> {
            let pill = |txt: &'static str, m: Option<Msg>| -> El<'a> {
                button(
                    container(label(txt, 14, k.text).font(ui_font(Weight::Medium)))
                        .width(Length::Fill)
                        .align_x(alignment::Horizontal::Center),
                )
                .width(Length::FillPortion(1))
                .padding([10, 12])
                .on_press_maybe(m)
                .style(button_paint(k, Btn::Push))
                .into()
            };
            row![pill(l_txt, l_msg), pill(r_txt, r_msg)]
                .spacing(10)
                .into()
        };

        let locked_actions = || -> El<'a> {
            let face_msg = (!self.busy).then_some(if self.face_enrolled {
                Msg::QuickFace
            } else {
                Msg::FaceSetup
            });
            column![
                primary_pill(
                    Some(mini_glyph(MiniKind::Phone, 18., Color::WHITE)),
                    "Unlock with phone".into(),
                    (!self.busy).then_some(Msg::QuickPhone),
                ),
                secondary_pair(
                    "Use face",
                    face_msg,
                    "Use password",
                    (!self.busy).then_some(Msg::Open(Mode::Decrypt)),
                ),
            ]
            .spacing(10)
            .into()
        };

        match active {
            Some(VaultPick::Browser(id)) => {
                let Some((browser, b_folders, whole, protected, size)) =
                    browsers.into_iter().find(|(b, ..)| b.id == id)
                else {
                    return Space::new().into();
                };
                let open = protected
                    && !b_folders.is_empty()
                    && b_folders.iter().all(|f| self.open_dirs.contains(f));
                let header = row![
                    self.browser_badge(k, browser, 52., 26., 16.),
                    column![
                        bold(browser_title(browser), 20, k.text),
                        label("Passwords, history and cookies", 13, k.secondary),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                ]
                .spacing(14)
                .align_y(Alignment::Center);

                let status_val = if !protected {
                    "Unprotected".to_string()
                } else if !whole {
                    if open {
                        "Partly open".into()
                    } else {
                        "Partly locked".into()
                    }
                } else if open {
                    "Unlocked".into()
                } else {
                    "Locked".into()
                };
                let profile_str = format!("~/{}", browser.profile);
                let grid = column![
                    row![
                        meta_tile("Status", status_val),
                        meta_tile("Profile", profile_str),
                    ]
                    .spacing(12)
                    .height(64),
                    row![
                        meta_tile(
                            "Last opened",
                            if protected {
                                last_opened(open)
                            } else {
                                "Not protected".into()
                            }
                        ),
                        meta_tile("On close", "Lock + clear cache".into()),
                    ]
                    .spacing(12)
                    .height(82),
                ]
                .spacing(12);

                let remove_idx = b_folders.first().and_then(|first| {
                    self.c.encrypt_dirs.iter().position(|d| d == first)
                });
                let bottom: El = if !protected {
                    column![
                        primary_pill(
                            Some(icon(Icon::ShieldLock, 16).color(Color::WHITE).into()),
                            format!("Protect {}", browser_title(browser)),
                            (!self.busy && size.is_some())
                                .then_some(Msg::ProtectBrowser(browser.id)),
                        ),
                        button(
                            container(
                                label("Choose multiple…", 14, k.text)
                                    .font(ui_font(Weight::Medium))
                            )
                            .width(Length::Fill)
                            .align_x(alignment::Horizontal::Center),
                        )
                        .width(Length::Fill)
                        .padding([10, 14])
                        .on_press_maybe((!self.busy).then_some(Msg::BrowserGuide(None)))
                        .style(button_paint(k, Btn::Push)),
                    ]
                    .spacing(10)
                    .into()
                } else if open {
                    column![
                        primary_pill(
                            Some(icon(Icon::ExternalLink, 16).color(Color::WHITE).into()),
                            format!("Open {}", browser_title(browser)),
                            (!self.busy)
                                .then_some(Msg::OpenBrowser(browser.id.to_owned(), Vec::new())),
                        ),
                        secondary_pair(
                            "Lock now",
                            (!self.busy).then_some(Msg::LockItem(
                                browser_title(browser).to_owned(),
                                b_folders,
                            )),
                            "Unprotect…",
                            (!self.busy).then_some(()).and(remove_idx.map(Msg::Remove)),
                        ),
                    ]
                    .spacing(10)
                    .into()
                } else {
                    locked_actions()
                };

                column![header, grid, Space::new().height(Length::Fill), bottom]
                    .spacing(16)
                    .height(Length::Fill)
                    .into()
            }
            Some(VaultPick::Folder(dir)) => {
                let idx = folders
                    .iter()
                    .find(|(_, p)| p == &dir)
                    .map(|(i, _)| *i);
                let is_managed = vault::managed(&self.p, &dir);
                let open = self.open_dirs.contains(&dir);
                let missing = is_managed && !open && !dir.exists();
                let (badge_bg, badge_fg) = folder_palette(k);
                let title_str = dir.file_name().map_or_else(
                    || tilde_path(&self.p.home_dir, &dir),
                    |n| n.to_string_lossy().into_owned(),
                );
                let sub_str = if !is_managed {
                    "Added · encrypt to protect its files"
                } else if missing {
                    "Folder deleted while locked · files safe"
                } else {
                    "Encrypted folder"
                };

                let header = row![
                    container(icon(Icon::Folder, 26).color(badge_fg))
                        .width(52)
                        .height(52)
                        .align_x(alignment::Horizontal::Center)
                        .align_y(alignment::Vertical::Center)
                        .style(fill(badge_bg, 16.)),
                    column![
                        bold(&title_str, 20, k.text),
                        label(sub_str, 13, k.secondary),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                ]
                .spacing(14)
                .align_y(Alignment::Center);

                let status_val = if !is_managed {
                    "Not encrypted".to_string()
                } else if open {
                    "Unlocked".into()
                } else {
                    "Locked".into()
                };
                let grid = column![
                    row![
                        meta_tile("Status", status_val),
                        meta_tile("Folder", tilde_path(&self.p.home_dir, &dir)),
                    ]
                    .spacing(12)
                    .height(64),
                    row![
                        meta_tile(
                            "Last opened",
                            if is_managed {
                                last_opened(open)
                            } else {
                                "Not yet".into()
                            }
                        ),
                        meta_tile("On close", "When you lock all".into()),
                    ]
                    .spacing(12)
                    .height(82),
                ]
                .spacing(12);

                let bottom: El = if !is_managed {
                    column![
                        primary_pill(
                            Some(icon(Icon::Lock, 16).color(Color::WHITE).into()),
                            "Encrypt folder…".into(),
                            (!self.busy).then_some(Msg::Open(Mode::Encrypt)),
                        ),
                        button(
                            container(
                                label("Remove from list", 14, k.text)
                                    .font(ui_font(Weight::Medium))
                            )
                            .width(Length::Fill)
                            .align_x(alignment::Horizontal::Center),
                        )
                        .width(Length::Fill)
                        .padding([10, 14])
                        .on_press_maybe((!self.busy).then_some(()).and(idx.map(Msg::Remove)))
                        .style(button_paint(k, Btn::Push)),
                    ]
                    .spacing(10)
                    .into()
                } else if open {
                    column![
                        primary_pill(
                            Some(icon(Icon::Lock, 16).color(Color::WHITE).into()),
                            format!("Lock {title_str}"),
                            (!self.busy).then_some(Msg::LockItem(
                                title_str.clone(),
                                vec![dir.clone()],
                            )),
                        ),
                        secondary_pair(
                            "Show in Files",
                            Some(Msg::OpenFolder(dir)),
                            "Unprotect…",
                            (!self.busy).then_some(()).and(idx.map(Msg::Remove)),
                        ),
                    ]
                    .spacing(10)
                    .into()
                } else {
                    locked_actions()
                };

                column![header, grid, Space::new().height(Length::Fill), bottom]
                    .spacing(16)
                    .height(Length::Fill)
                    .into()
            }
            None => column![
                container(icon(Icon::Shield, 26).color(k.accent))
                    .width(52)
                    .height(52)
                    .align_x(alignment::Horizontal::Center)
                    .align_y(alignment::Vertical::Center)
                    .style(fill(k.tint(k.accent), 16.)),
                bold("Nothing protected yet", 20, k.text),
                label(
                    "Protect a browser profile or any folder in your home directory so nobody can read your cookies, sessions or private files while locked.",
                    13,
                    k.secondary,
                ),
                Space::new().height(Length::Fill),
                primary_pill(
                    Some(icon(Icon::Plus, 16).color(Color::WHITE).into()),
                    "Protect a browser or folder".into(),
                    (!self.busy).then_some(Msg::BrowserGuide(None)),
                ),
            ]
            .spacing(12)
            .height(Length::Fill)
            .into(),
        }
    }

    /// An indeterminate bar while a lock or unlock is running.
    fn working_bar(&self, k: Colors) -> El<'_> {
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

    // --------------------------------------------------------------- Settings

    fn settings(&self, k: Colors) -> El<'_> {
        let preset_text = match self.c.preset {
            SecurityPreset::Relaxed => "Watches everything; activity feed only, no alert dialogs.",
            SecurityPreset::Normal => {
                "Alerts for SSH, VNC, RDP, remote tools, logins and other accounts."
            }
            SecurityPreset::Strict => "The same as Normal: every detector, with alert dialogs.",
            SecurityPreset::Custom => "Your own mix of detectors.",
        };
        let stack_preset = self.stack(segmented_width(&["Relaxed", "Normal", "Strict", "Custom"]));
        let preset = segmented(
            k,
            [
                ("Relaxed", SecurityPreset::Relaxed),
                ("Normal", SecurityPreset::Normal),
                ("Strict", SecurityPreset::Strict),
                ("Custom", SecurityPreset::Custom),
            ]
            .into_iter()
            .map(|(n, p)| (n, Msg::Preset(p), self.c.preset == p))
            .collect(),
            self.slid("preset"),
            stack_preset.then_some(self.settings_row_width()),
        );
        let protection: Vec<El> = vec![
                setting_wide(
                    k,
                    "Security level",
                    Some(preset_text.into()),
                    preset,
                    stack_preset,
                ),
                setting(
                    k,
                    "Monitoring",
                    Some("Watch for remote access while BeauCold runs.".into()),
                    switch(k, self.c.monitoring, 18, self.flip("Monitoring"), |v| {
                        Msg::Toggle(Switch::Monitoring, v)
                    }),
                ),
                setting(
                    k,
                    "Show alert dialogs",
                    Some("Open a dialog for each new sign of being watched.".into()),
                    switch(k, self.c.auto_alert_modal, 18, self.flip("Alerts"), |v| {
                        Msg::Toggle(Switch::Alerts, v)
                    }),
                ),
                setting(
                    k,
                    "Allow GitHub SSH",
                    Some("Ignore outgoing port 22 to GitHub (git push/pull).".into()),
                    switch(k, self.c.allow_github_ssh, 18, self.flip("GitHubSsh"), |v| {
                        Msg::Toggle(Switch::GitHubSsh, v)
                    }),
                ),
                setting(
                    k,
                    "Camera and microphone alerts",
                    Some("Warn when the camera or microphone turns on, even if its light stays off. You can leave it running.".into()),
                    switch(k, self.c.device_alerts, 18, self.flip("Devices"), |v| {
                        Msg::Toggle(Switch::Devices, v)
                    }),
                ),
                setting(
                    k,
                    "Screenshot alerts",
                    Some(if self.screenshots_unavailable {
                        "Not available on this desktop (needs X11 with RECORD).".into()
                    } else {
                        "Warn when a program takes a picture of your screen. X11 can't block screenshots, so BeauCold tells you instead.".into()
                    }),
                    switch(k, self.c.screenshot_alerts, 18, self.flip("Screenshots"), |v| {
                        Msg::Toggle(Switch::Screenshots, v)
                    }),
                ),
            ];

        let mut port_rows: Vec<El> = Vec::new();
        for (port, name) in &self.c.custom_ports {
            port_rows.push(setting(
                k,
                &format!("Port {port}"),
                Some(name.clone()),
                btn(k, Btn::Plain, Some(Icon::X), "", Some(Msg::DropRule(*port)))
                    .padding([2, 4])
                    .into(),
            ));
        }
        port_rows.push(
            row![
                field(k, "Port", &self.rule_port)
                    .on_input(Msg::RulePort)
                    .on_submit(Msg::SaveRule)
                    .width(80),
                field(k, "Label, like Lab display", &self.rule_label)
                    .on_input(Msg::RuleLabel)
                    .on_submit(Msg::SaveRule),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::Plus),
                    "Add port",
                    Some(Msg::SaveRule)
                ),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .padding([8, 12])
            .into(),
        );

        let any_managed = self
            .c
            .encrypt_dirs
            .iter()
            .any(|d| vault::managed(&self.p, d));
        let helper_controls: El = if self.installing_helper {
            let text = if self.helper_updating {
                "Updating…"
            } else {
                "Installing…"
            };
            btn(k, Btn::Push, None, text, None).into()
        } else if !self.helper_ready {
            btn(k, Btn::Push, None, "Install", Some(Msg::InstallGocryptfs)).into()
        } else if self.helper_update.is_some() {
            let kind = if self.helper_outdated {
                Btn::Primary
            } else {
                Btn::Push
            };
            let update_btn = btn(
                k,
                kind,
                Some(Icon::Download),
                "Update",
                (!self.busy).then_some(Msg::UpdateGocryptfs),
            );
            let setup_btn = btn(
                k,
                Btn::Push,
                None,
                "Set up folders",
                Some(Msg::InstallGocryptfs),
            );
            row![update_btn, setup_btn].spacing(6).into()
        } else {
            btn(
                k,
                Btn::Push,
                None,
                "Set up folders",
                Some(Msg::InstallGocryptfs),
            )
            .into()
        };
        let helper_sub = if self.helper_ready
            || self.installing_helper
            || self.helper_refused.is_some()
            || self.helper_status.starts_with("Installation failed")
            || self.helper_status.starts_with("Update failed")
        {
            self.helper_status.clone()
        } else {
            "Not installed. Encrypted folders need it.".into()
        };
        let encryption: Vec<El> = vec![
            setting(k, "gocryptfs", Some(helper_sub), helper_controls),
            setting(
                k,
                "Face unlock",
                Some(if self.face_enrolled {
                    "Face enrolled".into()
                } else {
                    "Not set up".into()
                }),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::FaceId),
                    if self.face_enrolled {
                        "Manage…"
                    } else {
                        "Set up…"
                    },
                    (!self.busy).then_some(if self.face_enrolled {
                        Msg::FaceSettings
                    } else {
                        Msg::FaceSetup
                    }),
                )
                .into(),
            ),
            setting(
                k,
                "Phone unlock",
                Some(if self.phone_enrolled {
                    "On: approve on your phone instead of typing your password".into()
                } else {
                    "Use your phone as a security key".into()
                }),
                if self.phone_enrolled {
                    btn(
                        k,
                        Btn::Push,
                        Some(Icon::Key),
                        "Turn off…",
                        (!self.busy).then_some(Msg::PhoneRemove),
                    )
                } else {
                    btn(
                        k,
                        Btn::Push,
                        Some(Icon::Key),
                        "Set up…",
                        (!self.busy).then_some(Msg::PhoneSetup),
                    )
                }
                .into(),
            ),
            setting(
                k,
                "Folder password",
                Some("Changes the password for every encrypted folder.".into()),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::Key),
                    "Change…",
                    (self.helper_ready && any_managed && !self.installing_helper)
                        .then_some(Msg::ChangePassword),
                )
                .into(),
            ),
            setting(
                k,
                "Remove all encryption",
                Some(
                    "Turns every encrypted folder back into normal files. Needs your password."
                        .into(),
                ),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::LockOpen),
                    "Remove all…",
                    (any_managed && self.helper_ready && !self.busy)
                        .then_some(Msg::RemoveAllPrompt),
                )
                .into(),
            ),
            setting(
                k,
                "Erase vault",
                Some("Forgot your password? Deletes all encrypted files for good.".into()),
                btn(
                    k,
                    Btn::Destructive,
                    Some(Icon::Trash),
                    "Erase…",
                    ((any_managed || self.count != Ok(0)) && !self.busy)
                        .then_some(Msg::ErasePrompt),
                )
                .into(),
            ),
        ];

        let stack_theme = self.stack(segmented_width(&["Auto", "Light", "Dark"]));
        let appearance = segmented(
            k,
            [
                ("Auto", ThemeMode::System),
                ("Light", ThemeMode::Light),
                ("Dark", ThemeMode::Dark),
            ]
            .into_iter()
            .map(|(n, m)| (n, Msg::SetTheme(m), self.c.theme == m))
            .collect(),
            self.slid("theme"),
            stack_theme.then_some(self.settings_row_width()),
        );
        // The details (versions, notes, progress) are in the pop-up, where
        // long version numbers have room.
        let (update_text, update_style) = if self.update_release.is_some() {
            ("A new version is ready", Btn::Primary)
        } else {
            ("Signed releases only", Btn::Push)
        };
        let update_buttons = btn(
            k,
            update_style,
            Some(Icon::Refresh),
            "Updates…",
            Some(Msg::ShowUpdates),
        );
        let general: Vec<El> = vec![
                setting_wide(k, "Appearance", None, appearance, stack_theme),
                setting_wide(
                    k,
                    "Accent colour",
                    None,
                    self.accent_swatches(k),
                    self.stack(6. * 18. + 5. * 8.),
                ),
                setting(
                    k,
                    "Software update",
                    Some(update_text.into()),
                    update_buttons.into(),
                ),
                setting(
                    k,
                    "Detailed log",
                    Some("Everything BeauCold noticed, in detail. Needs your folder password.".into()),
                    btn(
                        k,
                        Btn::Push,
                        Some(Icon::List),
                        "Open…",
                        Some(Msg::ShowLog),
                    )
                    .into(),
                ),
                setting(
                    k,
                    "Test an alert",
                    Some("Shows a sample alert, to check that alerts reach you.".into()),
                    btn(k, Btn::Push, None, "Test", Some(Msg::Simulate)).into(),
                ),
                setting(
                    k,
                    "Logs for a bug report",
                    Some("Saves BeauCold's version, system details and all its activity to a file in Downloads, and opens it in your text editor.".into()),
                    btn(k, Btn::Push, Some(Icon::Download), "Save…", Some(Msg::BugReport)).into(),
                ),
                setting(
                    k,
                    "Quit BeauCold",
                    Some("Monitoring stops until you open it again.".into()),
                    btn(
                        k,
                        Btn::Push,
                        Some(Icon::Power),
                        "Quit",
                        (!self.busy).then_some(Msg::Quit),
                    )
                    .into(),
                ),
            ];
        let detector = |name: &str, detail: &str, on: bool, key: Switch| {
            setting(
                k,
                name,
                Some(detail.into()),
                switch(k, on, 18, self.flip(&format!("{key:?}")), move |v| {
                    Msg::Toggle(key, v)
                }),
            )
        };
        let detectors = vec![
            detector(
                "Remote desktop (VNC)",
                "Ports 5900–5999 and reverse 5500.",
                self.c.watch_vnc,
                Switch::Vnc,
            ),
            detector("RDP", "Port 3389.", self.c.watch_rdp, Switch::Rdp),
            detector(
                "SSH",
                "Port 22, for remote shells.",
                self.c.watch_ssh,
                Switch::Ssh,
            ),
            detector(
                "Remote tools",
                "Classroom tools like Veyon and Epoptes.",
                self.c.watch_tools,
                Switch::Tools,
            ),
            detector(
                "Sessions",
                "Remote logins and other accounts on this post.",
                self.c.watch_sessions,
                Switch::Sessions,
            ),
            detector(
                "Programs",
                "Screen-sharing and other suspicious programs.",
                self.c.watch_processes,
                Switch::Processes,
            ),
        ];
        let (name, groups): (&str, Vec<(&str, Vec<El>)>) = match self.settings_section {
            1 => {
                let mut rows = encryption.into_iter();
                let mut take = |n: usize| (&mut rows).take(n).collect::<Vec<El>>();
                // gocryptfs, face, phone, password, remove all, erase.
                let engine = take(1);
                let mut face = take(1);
                let phone = take(1);
                let password = take(1);
                let danger = take(2);
                let mut unlock = phone;
                unlock.append(&mut face);
                unlock.extend(password);
                (
                    "Encryption",
                    vec![
                        ("Engine", engine),
                        ("Unlock with", unlock),
                        ("Danger zone", danger),
                    ],
                )
            }
            2 => {
                let mut rows = general.into_iter();
                let look = (&mut rows).take(2).collect();
                let updates = (&mut rows).take(1).collect();
                let help = rows.collect();
                let avatar: El = match solarian_avatar() {
                    Some(handle) => container(
                        image(handle)
                            .width(36)
                            .height(36)
                            .content_fit(iced::ContentFit::Cover),
                    )
                    .padding(1)
                    .style(boxed(Color::TRANSPARENT, k.control_edge, 1., 999.))
                    .into(),
                    None => container(icon(Icon::Users, 16).color(k.secondary))
                        .width(38)
                        .height(38)
                        .center_x(Length::Fill)
                        .center_y(Length::Fill)
                        .style(boxed(k.track, k.control_edge, 1., 999.))
                        .into(),
                };
                // Always blue regardless of the active accent colour.
                let (badge_fg, badge_bg, badge_edge) = if k.dark {
                    (
                        rgb(0x74b0ff),
                        alpha(rgb(0x4a8cf0), 0.18),
                        alpha(rgb(0x4a8cf0), 0.38),
                    )
                } else {
                    (
                        rgb(0x1f5fc4),
                        alpha(rgb(0x2f6fd6), 0.12),
                        alpha(rgb(0x2f6fd6), 0.30),
                    )
                };
                let role_badge = container(strong("Maintainer", 11, badge_fg))
                    .padding([2, 8])
                    .style(boxed(badge_bg, badge_edge, 1., 999.));
                let identity = column![
                    row![strong("Solarian", 13, k.text), role_badge]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    label("@SolarianDuck · github.com/SolarianDuck", 11, k.secondary),
                ]
                .spacing(2)
                .width(Length::Fill);
                let profile_btn = btn(
                    k,
                    Btn::Push,
                    Some(Icon::ExternalLink),
                    "GitHub",
                    Some(Msg::OpenUrl("https://github.com/SolarianDuck")),
                );
                let thanks: El = if self.stack(110.) {
                    column![
                        row![avatar, identity]
                            .spacing(12)
                            .align_y(Alignment::Center)
                            .width(Length::Fill),
                        container(profile_btn).padding(pad(8., 0., 0., 0.)),
                    ]
                    .padding([10, 12])
                    .width(Length::Fill)
                    .into()
                } else {
                    row![avatar, identity, profile_btn]
                        .spacing(12)
                        .align_y(Alignment::Center)
                        .padding([10, 12])
                        .into()
                };
                (
                    "General",
                    vec![
                        ("Look", look),
                        ("Updates", updates),
                        ("Help", help),
                        ("Thanks to", vec![thanks]),
                    ],
                )
            }
            _ => {
                let mut rows = protection.into_iter();
                let level = (&mut rows).take(1).collect();
                let watching = rows.collect();
                (
                    "Protection",
                    vec![
                        ("Security level", level),
                        ("Detectors", detectors),
                        ("Custom TCP ports", port_rows),
                        ("Alerts", watching),
                    ],
                )
            }
        };
        let mut page = Column::new().push(bold(name, 20, k.text));
        for (cap, rows) in groups {
            page = page
                .push(container(caption(k, cap)).padding(pad(16., 0., 6., 0.)))
                .push(group(k, rows));
        }
        page.into()
    }

    /// Settings: the section list on the left, the chosen section on the right.
    fn settings_split(&self, k: Colors) -> El<'_> {
        let mut nav = Column::new().spacing(2);
        for (i, (glyph, name)) in [
            (Icon::Shield, "Protection"),
            (Icon::Lock, "Encryption"),
            (Icon::Settings, "General"),
        ]
        .into_iter()
        .enumerate()
        {
            let on = self.settings_section == i;
            let fg = if on && k.dark { Color::WHITE } else { k.text };
            let glyph_fg = match (on, k.dark) {
                (true, true) => Color::WHITE,
                (true, false) => k.accent,
                _ => k.secondary,
            };
            nav = nav.push(
                button(
                    row![
                        icon(glyph, 16).color(glyph_fg),
                        text(name).size(13).color(fg).font(ui_font(if on {
                            Weight::Semibold
                        } else {
                            Weight::Medium
                        })),
                    ]
                    .spacing(11)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([10, 12])
                .on_press(Msg::SettingsSection(i))
                .style(button_paint(k, Btn::Nav(on))),
            );
        }
        // The chosen section slides in, like a page does.
        let slide = (1. - ease_out(since(self.section_changed, 0.22))) * 8.;
        if self.settings_tabs() {
            // Narrow: the sections become tabs across the top.
            let mut tabs = Row::new().spacing(2);
            for (i, name) in ["Protection", "Encryption", "General"]
                .into_iter()
                .enumerate()
            {
                let on = self.settings_section == i;
                tabs = tabs.push(
                    button(
                        text(name)
                            .size(12)
                            .color(if on { k.text } else { k.secondary })
                            .font(ui_font(if on { Weight::Semibold } else { Weight::Medium }))
                            .width(Length::Fill)
                            .align_x(alignment::Horizontal::Center),
                    )
                    .width(Length::Fill)
                    .padding([7, 4])
                    .on_press(Msg::SettingsSection(i))
                    .style(button_paint(k, Btn::Nav(on))),
                );
            }
            return column![
                glass::title(k, "Settings"),
                container(
                    container(tabs)
                        .padding(3)
                        .style(fill(alpha(k.track, 0.7), 10.))
                )
                .padding(pad(14., 0., 12., 0.)),
                container(self.sheet_panel(k, self.settings(k))).padding(pad(slide, 0., 0., 0.)),
            ]
            .height(Length::Fill)
            .into();
        }
        let left = column![
            page_intro(
                k,
                "Settings",
                "How BeauCold watches your post and protects your files.",
            ),
            container(nav).padding(pad(14., 0., 0., 0.)),
            Space::new().height(Length::Fill),
            container(label(
                format!("BeauCold {}", env!("CARGO_PKG_VERSION")),
                11,
                k.secondary
            ))
            .padding(pad(0., 0., 8., 12.)),
        ]
        .width(SETTINGS_NAV)
        .height(Length::Fill);
        let panel =
            container(self.sheet_panel(k, self.settings(k))).padding(pad(slide, 0., 0., 0.));
        row![left, panel].spacing(18).height(Length::Fill).into()
    }

    // ----------------------------------------------------------------- Sheets

    fn sheet(&self, k: Colors, m: &Modal) -> El<'_> {
        let alert = Self::is_alert(Some(m));
        let update = matches!(m, Modal::Update);
        let status = matches!(m, Modal::Status(_));
        let log = matches!(m, Modal::DetailedLog | Modal::BrowserSetup(_));
        let phone_sheet = matches!(m, Modal::PhoneSetup(_));
        let body = match (&self.phone, m) {
            (Some(run), _) => self.phone_panel(k, run),
            (None, m) => match m {
                Modal::Threat(..)
                | Modal::Session(_)
                | Modal::Foreign(_)
                | Modal::Program(_)
                | Modal::Screenshot(_)
                | Modal::Device(..)
                | Modal::Recording(_) => {
                    let (title, detail) = self.alert_text(m).unwrap_or_default();
                    self.alert_body(k, &title, detail, Self::alert_button(m))
                }
                Modal::Update => self.update_sheet(k),
                Modal::Status(area) => self.status_sheet(k, *area),
                _ => self.form(k, m),
            },
        };
        let width = if alert {
            320
        } else if update || status {
            440
        } else if log {
            580
        } else if phone_sheet {
            500
        } else {
            460
        };
        let pad = if alert {
            20
        } else if update {
            0
        } else {
            22
        };
        let panel = container(glass::panel(
            k,
            18.,
            alert.then_some(alpha(k.danger, 0.18)),
            container(scrollable(body).style(rail(k))).padding(pad),
        ))
        .max_width(width);
        let e = ease_out(since(self.opened, 0.22));
        container(panel)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(iced::alignment::Horizontal::Center)
            .padding(crate::theme::pad(BAR + 24. + (1. - e) * 24., 20., 20., 20.))
            .style(fill(alpha(Color::BLACK, 0.35 * e), 0.))
            .into()
    }

    /// The guided face unlock setup: what it is and stores, then download,
    /// enroll and turn on, one step at a time.
    /// The browser protection setup: explanations with little animations,
    /// the choice of browsers, the space check, the password, the work and
    /// the result.
    fn browser_setup(&self, k: Colors, step: Guide) -> El<'_> {
        let title = |s: &str| strong(s, 17, k.text);
        let para = |s: &str| label(s, 12, k.secondary);
        let current = match step {
            Guide::Vault | Guide::Browsers => 0,
            Guide::Choose => 1,
            Guide::Check => 2,
            Guide::Password | Guide::Working => 3,
            Guide::Done => 4,
        };
        let mut bar = Row::new().spacing(6).align_y(Alignment::Center);
        for (i, name) in ["Learn", "Choose", "Check", "Protect"]
            .into_iter()
            .enumerate()
        {
            let color = match i.cmp(&current) {
                std::cmp::Ordering::Less => k.success,
                std::cmp::Ordering::Equal => k.accent,
                std::cmp::Ordering::Greater => k.secondary,
            };
            let mark: El = if i < current {
                icon(Icon::Check, 12).color(color).into()
            } else {
                strong(i + 1, 11, color).into()
            };
            if i > 0 {
                bar = bar.push(
                    container(Space::new().width(Length::Fill).height(1))
                        .width(Length::Fill)
                        .style(fill(if i <= current { k.success } else { k.separator }, 0.)),
                );
            }
            bar = bar.push(
                row![
                    container(mark)
                        .width(20)
                        .height(20)
                        .align_x(iced::alignment::Horizontal::Center)
                        .align_y(iced::alignment::Vertical::Center)
                        .style(boxed(k.tint(color), color, 1., 10.)),
                    strong(name, 12, color),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }
        let story = |scene: story::Scene| -> El {
            container(
                iced::widget::canvas(story::Story {
                    scene,
                    t: self.t(),
                    k,
                })
                .width(Length::Fill)
                .height(story::HEIGHT),
            )
            .style(boxed(k.window, k.separator, 0.5, 10.))
            .into()
        };
        let fact = |glyph: Icon, heading: &str, text: String| -> El {
            row![
                icon(glyph, 18).color(k.accent),
                column![strong(heading, 13, k.text), label(text, 12, k.secondary)]
                    .spacing(2)
                    .width(Length::Fill)
            ]
            .spacing(10)
            .into()
        };
        let idle = !self.busy;
        let back = btn(k, Btn::Push, None, "Back", idle.then_some(Msg::GuideBack));
        let cancel = btn(k, Btn::Push, None, "Cancel", idle.then_some(Msg::Close));
        let next = |label: &'static str, ready: bool| {
            btn(
                k,
                Btn::Primary,
                None,
                label,
                (ready && idle).then_some(Msg::GuideNext),
            )
        };
        let mut body = Column::new()
            .spacing(12)
            .push(
                row![
                    icon(Icon::ShieldLock, 22).color(k.accent),
                    title("Protect browsers & folders")
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .push(bar)
            .push(hline(k));
        let disk = self
            .p
            .local_disk
            .join("beaucold-backups")
            .display()
            .to_string();
        match step {
            Guide::Vault => {
                body = body
                    .push(story(story::Scene::Vault))
                    .push(strong("How encrypted folders work", 14, k.text))
                    .push(fact(Icon::Lock, "Locked", "Your files are stored scrambled with your password. Without it they're unreadable, to other students, to anyone with a copy of your home folder, and to the school's backups.".into()))
                    .push(fact(Icon::LockOpen, "Unlocked", "Enter your password (or use face unlock) and the files are back at their usual place, readable as normal, for as long as you need them.".into()))
                    .push(fact(Icon::Key, "Your password", "It's never saved anywhere unless you turn on face unlock. Forget it and the files can't be recovered, so choose one you'll remember.".into()))
                    .push(row![fill_w(), cancel, next("Next", true)].spacing(8));
            }
            Guide::Browsers => {
                body = body
                    .push(story(story::Scene::Browser))
                    .push(strong("Why protect your browser", 14, k.text))
                    .push(fact(Icon::Key, "What's inside", "Your saved passwords, logged-in sessions (cookies), history and autofill all live in the browser's profile folder. Whoever copies it can be you on every site.".into()))
                    .push(fact(Icon::World, "Using it", "Open the browser as usual. If its profile is locked, BeauCold asks for your password or face first, then opens it. When you close the browser, its profile locks again and its cache is cleared.".into()))
                    .push(fact(Icon::Trash, "Caches stay out", "Cached pages are left out of the encrypted copy (the browser rebuilds them), which keeps it small and fast, and they're deleted every time it locks.".into()))
                    .push(row![fill_w(), back, next("Next", true)].spacing(8));
            }
            Guide::Choose => {
                let locked = self.count != Ok(0);
                body = body.push(para(
                    "Choose the browsers to protect. Close them before going on.",
                ));
                if locked {
                    body = body.push(label("Your encrypted folders are locked. Unlock them first, then start this setup again.", 12, k.warning))
                        .push(btn(k, Btn::Push, Some(Icon::LockOpen), "Unlock folders", Some(Msg::Open(Mode::Decrypt))));
                }
                let mut list: Vec<El> = Vec::new();
                for info in &self.browsers {
                    let (browser, size) = (info.browser, &info.size);
                    let protected = !info.folders.is_empty();
                    let picked = self.guide_picked.contains(browser.id);
                    let (status, usable) = match (protected, size) {
                        (true, _) if !info.whole => (
                            "Partly protected by hand: remove that encryption first to protect all of it".to_string(),
                            false,
                        ),
                        (true, _) => ("Already protected".to_string(), false),
                        (false, Some(bytes)) => (
                            format!("{:.0} MB of browser data", *bytes as f64 / 1_048_576.0),
                            !locked,
                        ),
                        (false, None) => (
                            "Open it once first, so it creates its profile".to_string(),
                            false,
                        ),
                    };
                    let id = browser.id;
                    let toggle: El = if usable {
                        switch(k, picked, 16, self.flip(id), move |on| {
                            Msg::GuidePick(id, on)
                        })
                    } else if protected {
                        icon(Icon::Check, 16).color(k.success).into()
                    } else {
                        Space::new().width(0).height(0).into()
                    };
                    // The browser's own icon, when the system has one.
                    let badge: El = match &info.icon {
                        Some(file) => {
                            iced::widget::image(iced::widget::image::Handle::from_path(file))
                                .width(30)
                                .height(30)
                                .into()
                        }
                        None => icon(Icon::World, 22)
                            .color(if usable { k.accent } else { k.tertiary })
                            .into(),
                    };
                    list.push(
                        container(
                            row![
                                badge,
                                column![
                                    strong(browser.name, 13, k.text),
                                    label(status, 12, k.secondary)
                                ]
                                .spacing(2)
                                .width(Length::Fill),
                                toggle,
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                        )
                        .padding([8, 12])
                        .into(),
                    );
                }
                if list.is_empty() {
                    list.push(
                        container(para("No supported browser is installed."))
                            .padding([8, 12])
                            .into(),
                    );
                }
                // Folders chosen by hand: any other browser, or anything else.
                for (i, folder) in self.guide_folders.iter().enumerate() {
                    list.push(
                        container(
                            row![
                                container(icon(Icon::Folder, 22).color(k.accent))
                                    .width(30)
                                    .align_x(iced::alignment::Horizontal::Center),
                                column![
                                    strong(
                                        folder.file_name().map_or_else(
                                            || folder.display().to_string(),
                                            |n| n.to_string_lossy().into_owned()
                                        ),
                                        13,
                                        k.text
                                    ),
                                    mono(folder.display(), k.secondary).size(11),
                                ]
                                .spacing(2)
                                .width(Length::Fill),
                                btn(
                                    k,
                                    Btn::Plain,
                                    Some(Icon::X),
                                    "",
                                    idle.then_some(Msg::GuideDropFolder(i))
                                )
                                .padding([2, 4]),
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                        )
                        .padding([8, 12])
                        .into(),
                    );
                }
                let mut typed = field(k, "~/Private", &self.dir);
                if idle && !locked {
                    typed = typed.on_input(Msg::Path).on_submit(Msg::GuideAddTyped);
                }
                list.push(
                    container(
                        column![
                            row![
                                container(icon(Icon::FolderOpen, 22).color(k.secondary))
                                    .width(30)
                                    .align_x(iced::alignment::Horizontal::Center),
                                column![
                                    strong("Protect a folder", 13, k.text),
                                    label(
                                        "Any folder in your home, or another browser's profile",
                                        12,
                                        k.secondary
                                    ),
                                ]
                                .spacing(2)
                                .width(Length::Fill),
                                btn(
                                    k,
                                    Btn::Push,
                                    Some(Icon::Folder),
                                    "Choose…",
                                    (idle && !locked && !self.choosing_folder)
                                        .then_some(Msg::GuideChooseFolder)
                                ),
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                            row![
                                typed,
                                btn(
                                    k,
                                    Btn::Push,
                                    Some(Icon::Plus),
                                    "Add",
                                    (idle && !locked && !self.dir.trim().is_empty())
                                        .then_some(Msg::GuideAddTyped)
                                ),
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center),
                        ]
                        .spacing(8),
                    )
                    .padding([8, 12])
                    .into(),
                );
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                let any = !self.guide_picked.is_empty() || !self.guide_folders.is_empty();
                body = body
                    .push(group(k, list))
                    .push(row![fill_w(), back, next("Next", any && !locked)].spacing(8));
            }
            Guide::Check => {
                let names = self.guide_names().join(" and ");
                let running: Vec<&str> = self
                    .guide_open
                    .iter()
                    .filter_map(|(id, _)| {
                        beaucold::browsers::BROWSERS
                            .iter()
                            .find(|b| b.id == *id)
                            .map(|b| b.name)
                    })
                    .collect();
                let (glyph, heading, text, ok) = match &self.guide_plan {
                    None => (
                        Icon::Refresh,
                        "Checking the space…",
                        format!("Measuring {names} and the free space at home and on this computer's local disk."),
                        false,
                    ),
                    Some(Ok(vault::SpacePlan::BackupAfter)) => (
                        Icon::Download,
                        "There's room for everything",
                        format!("{names} will be encrypted in your home folder. The unencrypted original then moves to this computer's local disk as a backup, in {disk}. That backup is only on this computer, the school may clear it, and administrators can read it: upload it somewhere safe, then delete it. BeauCold reminds you until you do."),
                        true,
                    ),
                    Some(Ok(vault::SpacePlan::MoveFirst)) => (
                        Icon::Download,
                        "Your home folder is short of space",
                        format!("{names}'s data first moves to this computer's local disk ({disk}), then is encrypted from there into your home folder. The copy on the local disk stays as your backup: upload it somewhere safe, then delete it."),
                        true,
                    ),
                    Some(Ok(vault::SpacePlan::NoBackup)) => (
                        Icon::AlertTriangle,
                        "No backup",
                        "The originals will be deleted once the encrypted copy is checked.".into(),
                        true,
                    ),
                    Some(Err(e)) if e == vault::NO_BACKUP => (
                        Icon::AlertTriangle,
                        "No room for a backup",
                        e.to_string(),
                        true,
                    ),
                    Some(Err(e)) => (Icon::AlertTriangle, "Can't go on", e.clone(), false),
                };
                body = body.push(fact(glyph, heading, text));
                if matches!(&self.guide_plan, Some(Err(e)) if e == vault::NO_BACKUP) {
                    let mut word = field(
                        k,
                        "Type DELETE to go on without a backup",
                        &self.erase_confirm,
                    );
                    if idle {
                        word = word.on_input(Msg::EraseText).on_submit(Msg::GuideNext);
                    }
                    body = body.push(word);
                }
                if !running.is_empty() {
                    body = body
                        .push(label(
                            format!("Close {} first: it's running.", running.join(" and ")),
                            12,
                            k.warning,
                        ))
                        .push(btn(
                            k,
                            Btn::Push,
                            Some(Icon::X),
                            "Close it for me",
                            Some(Msg::GuideCloseBrowsers),
                        ));
                }
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                body = body.push(row![fill_w(), back, next("Next", ok)].spacing(8));
            }
            Guide::Password => {
                let first_time = !self.has_encrypted_folders();
                body = body.push(para(if first_time {
                    "Choose your folder password. You'll use it (or your face) to open your protected browsers and folders."
                } else {
                    "Enter your folder password, the one you already use for your encrypted folders."
                }));
                body = body.push(self.secret(k, "Folder password", &self.pass, Msg::Pass));
                if first_time {
                    body = body.push(self.secret(k, "Confirm password", &self.again, Msg::Again));
                }
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                body = body.push(row![fill_w(), back, next("Protect", true)].spacing(8));
            }
            Guide::Working => {
                body = body
                    .push(story(story::Scene::Working))
                    .push(strong(format!("Protecting {}…", self.guide_names().join(" and ")), 14, k.text))
                    .push(para("Copying the browser data into encrypted storage, checking every byte, then putting the original in the backup. Don't open the browsers until this finishes."))
                    .push(self.working_bar(k));
            }
            Guide::Done => {
                let names = self.guide_names().join(" and ");
                body = body
                    .push(story(story::Scene::Done))
                    .push(strong(format!("{names} protected"), 14, k.text))
                    .push(fact(Icon::World, "Open them as usual", "From the dock, the app menu or a link. When a protected browser's data is locked, BeauCold asks for your password or face first.".into()))
                    .push(fact(Icon::Lock, "Closing locks them", "When you close the browser, its data locks again and its cache is cleared.".into()));
                for note in &self.guide_notes {
                    body = body.push(fact(Icon::AlertCircle, "Your backup", note.clone()));
                }
                body = body.push(
                    row![
                        fill_w(),
                        btn(k, Btn::Primary, None, "Done", Some(Msg::Close))
                    ]
                    .spacing(8),
                );
            }
        }
        body.into()
    }

    fn face_setup(&self, k: Colors, step: Setup) -> El<'_> {
        let title = |s: &str| strong(s, 17, k.text);
        let para = |s: &str| label(s, 12, k.secondary);
        let current = match step {
            Setup::Intro => 0,
            Setup::Download => 1,
            Setup::Enroll => 2,
            Setup::Password => 3,
            Setup::Done => 4,
        };
        // Step bar: done in green, current in blue, still to come in grey.
        let mut bar = Row::new().spacing(6).align_y(Alignment::Center);
        for (i, name) in ["About", "Download", "Enroll", "Turn on"]
            .into_iter()
            .enumerate()
        {
            let color = match i.cmp(&current) {
                std::cmp::Ordering::Less => k.success,
                std::cmp::Ordering::Equal => k.accent,
                std::cmp::Ordering::Greater => k.secondary,
            };
            let mark: El = if i < current {
                icon(Icon::Check, 12).color(color).into()
            } else {
                strong(i + 1, 11, color).into()
            };
            if i > 0 {
                bar = bar.push(
                    container(Space::new().width(Length::Fill).height(1))
                        .width(Length::Fill)
                        .style(fill(if i <= current { k.success } else { k.separator }, 0.)),
                );
            }
            bar = bar.push(
                row![
                    container(mark)
                        .width(20)
                        .height(20)
                        .align_x(iced::alignment::Horizontal::Center)
                        .align_y(iced::alignment::Vertical::Center)
                        .style(boxed(k.tint(color), color, 1., 10.)),
                    strong(name, 12, color),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }
        let mut body = Column::new().spacing(12).push(
            row![
                icon(Icon::FaceId, 22).color(k.accent),
                title("Set up face unlock")
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
        body = body.push(bar).push(hline(k));
        let fact = |glyph: Icon, heading: &str, text: String, place: Option<String>| -> El {
            let mut words = Column::new()
                .spacing(2)
                .push(strong(heading, 13, k.text))
                .push(label(text, 12, k.secondary));
            if let Some(place) = place {
                words = words.push(mono(place, k.text));
            }
            row![icon(glyph, 18).color(k.accent), words.width(Length::Fill)]
                .spacing(10)
                .into()
        };
        let face_dir = self.p.face_dir.display().to_string();
        let idle = !self.busy;
        let next = |label: &'static str, ready: bool| {
            btn(
                k,
                Btn::Primary,
                None,
                label,
                (ready && idle).then_some(Msg::SetupNext),
            )
        };
        let cancel = btn(k, Btn::Push, None, "Cancel", idle.then_some(Msg::Close));
        let actions = |primary| -> El { row![fill_w(), cancel, primary].spacing(8).into() };
        match step {
            Setup::Intro => {
                let mb = vault::face::download_mb(&self.p);
                body = body
                    .push(para("Face unlock opens your encrypted folders when your infrared camera recognises you, instead of you typing your folder password."))
                    .push(fact(
                        Icon::Download,
                        "Face recognition models",
                        if mb > 0 {
                            format!("Two public models from OpenCV (about {mb} MB) are downloaded once. Each must match a checksum built into BeauCold.")
                        } else {
                            "Two public models from OpenCV, already downloaded and checked.".into()
                        },
                        Some(format!("{face_dir}/models")),
                    ))
                    .push(fact(
                        Icon::FaceId,
                        "Your face profile",
                        "128 numbers that describe your face, not a photo. Kept encrypted in BeauCold's own keyring with the password. Camera pictures are never saved.".into(),
                        None,
                    ))
                    .push(fact(
                        Icon::Key,
                        "Your folder password",
                        "Saved in BeauCold's own keyring, which stays locked except for the moment BeauCold reads it. Its key is kept in your login keyring. The password is tied to this exact face profile and these folders: if either is replaced, face unlock refuses to use it.".into(),
                        None,
                    ))
                    .push(fact(
                        Icon::AlertCircle,
                        "Lock your screen when you step away",
                        "With face unlock on, anyone who uses your session while it is unlocked can read your folder password from the keyring (for example in Passwords and Keys), even while your folders are locked. Run ft_lock every time you leave your seat; the campus only locks by itself after 5 idle minutes.".into(),
                        None,
                    ))
                    .push(fact(
                        Icon::InfoCircle,
                        "Good to know",
                        "Face unlock is a convenience, not extra security. Programs running as you can read the keyring too. After 5 failed face checks in a row it pauses until you unlock once with your password, which always keeps working.".into(),
                        None,
                    ))
                    .push(actions(next("Continue", true)));
            }
            Setup::Download => {
                let (done, total) = vault::face::download_progress(&self.p);
                let mb = |b: u64| b as f32 / 1_048_576.;
                let share = if total == 0 {
                    0.
                } else {
                    done as f32 / total as f32
                };
                body = body
                    .push(title("Downloading the face models"))
                    .push(para("From BeauCold's mirror, or OpenCV's model zoo if the mirror is unavailable. This happens once."))
                    .push(
                        progress_bar(0.0..=1.0, share)
                            .girth(6)
                            .style(bar_paint(
                                k.separator,
                                k.accent,
                            )),
                    )
                    .push(
                        row![
                            label(format!("{:.1} of {:.1} MB", mb(done), mb(total)), 12, k.secondary),
                            fill_w(),
                            label(format!("{:.0}%", share * 100.), 12, k.secondary),
                        ]
                        .spacing(8),
                    );
                if !self.busy && !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                body = body.push(actions(next("Try again", !self.error.is_empty())));
            }
            Setup::Enroll => {
                let matched = matches!(self.halo, Some((halo::Kind::Matched, ..)));
                if let Some(ring) = self.halo_block(k) {
                    body = body.push(ring);
                } else {
                    body = body
                        .push(title("Enroll your face"))
                        .push(para("Sit in front of the screen, look straight at the infrared camera and hold still for a few seconds. Good light helps; glasses are fine."));
                    if !self.camera_on {
                        body = body.push(self.camera_warning(k));
                    }
                }
                let primary = if matched {
                    next("Continue", true)
                } else {
                    let again = matches!(self.halo, Some((halo::Kind::Failed, ..)));
                    btn(
                        k,
                        Btn::Primary,
                        Some(Icon::FaceId),
                        if again { "Try again" } else { "Start" },
                        (idle && self.camera_on).then_some(Msg::FaceEnroll),
                    )
                };
                body = body.push(actions(primary));
            }
            Setup::Password if !self.has_encrypted_folders() => {
                body = body
                    .push(title("Set up encrypted folders first"))
                    .push(para("Your face is saved. Face unlock opens encrypted folders, and none are set up yet. Set up folders in Settings, then choose Face unlock › Manage… to turn it on."))
                    .push(
                        row![
                            fill_w(),
                            btn(k, Btn::Primary, None, "Finish later", Some(Msg::Close))
                        ]
                        .spacing(8),
                    );
            }
            Setup::Password => {
                if let Some(ring) = self.halo_block(k) {
                    body = body.push(ring);
                } else {
                    body = body
                        .push(title("Turn on face unlock"))
                        .push(para("Enter your folder password. BeauCold checks it, takes one quick look to confirm it's you, then saves it in your keyring."));
                    if !self.error.is_empty() {
                        body = body.push(label(&self.error, 12, k.danger));
                    }
                }
                let failed = matches!(self.halo, Some((halo::Kind::Failed, ..)));
                if self.halo.is_none() || failed {
                    body = body.push(self.secret(k, "Folder password", &self.pass, Msg::Pass));
                }
                body = body.push(actions(btn(
                    k,
                    Btn::Primary,
                    Some(Icon::FaceId),
                    if failed {
                        "Try again"
                    } else {
                        "Turn on face unlock"
                    },
                    (idle && self.camera_on).then_some(Msg::Confirm),
                )));
            }
            Setup::Done => {
                let ring = iced::widget::canvas(halo::Halo {
                    kind: halo::Kind::Matched,
                    t: self.t(),
                    since: self.opened.elapsed().as_secs_f32(),
                    k,
                })
                .width(halo::SIZE)
                .height(halo::SIZE);
                body = body
                    .push(container(ring).width(Length::Fill).align_x(iced::alignment::Horizontal::Center))
                    .push(
                        strong("Face unlock is ready", 16, k.text)
                            .width(Length::Fill)
                            .align_x(alignment::Horizontal::Center),
                    )
                    .push(
                        label("Next time, choose Unlock with face. Your folder password still works too.", 12, k.secondary)
                            .width(Length::Fill)
                            .align_x(alignment::Horizontal::Center),
                    )
                    .push(
                        row![fill_w(), btn(k, Btn::Primary, None, "Done", Some(Msg::Close))]
                            .spacing(8),
                    );
            }
        }
        body.into()
    }

    /// The Halo ring with its status line, title and explanation, while a
    /// face check runs or has just finished.
    fn halo_block<'a>(&self, k: Colors) -> Option<El<'a>> {
        let (kind, since, purpose) = self.halo?;
        let ring = iced::widget::canvas(halo::Halo {
            kind,
            t: self.t(),
            since: since.elapsed().as_secs_f32(),
            k,
        })
        .width(halo::SIZE)
        .height(halo::SIZE);
        let downloading = self.error.starts_with("Downloading");
        let (status, title, detail): (Option<(&str, Color)>, &str, String) = match kind {
            halo::Kind::Looking => (
                None,
                "Look at the camera",
                if downloading {
                    self.error.clone()
                } else {
                    match purpose {
                        FaceCheck::Unlock => "Keep your face in view and hold still.",
                        FaceCheck::Enroll => {
                            "Look straight at the camera and hold still while BeauCold learns your face."
                        }
                        FaceCheck::Enable | FaceCheck::Confirm => {
                            "One quick look to confirm it's you."
                        }
                    }
                    .into()
                },
            ),
            halo::Kind::Hidden => (
                Some(("Waiting for your camera", k.warning)),
                "Your camera is hidden",
                "Pop it up or open its cover. BeauCold carries on by itself.".into(),
            ),
            halo::Kind::Matched => (
                Some(("Face enrolled", k.success)),
                "Your face is saved",
                "Next, turn on face unlock with your folder password.".into(),
            ),
            halo::Kind::Failed => (
                Some(("Stopped", k.danger)),
                match purpose {
                    FaceCheck::Unlock => "Face unlock didn't work",
                    FaceCheck::Enroll => "Couldn't enroll your face",
                    FaceCheck::Enable => "Face unlock wasn't turned on",
                    FaceCheck::Confirm => "Couldn't confirm it's you",
                },
                self.error.clone(),
            ),
        };
        let mut block = Column::new()
            .spacing(6)
            .align_x(Alignment::Center)
            .width(Length::Fill)
            .push(ring);
        if let Some((text, color)) = status {
            block = block.push(strong(text, 12, color));
        }
        // iced only centres single lines, so longer text is wrapped here.
        for line in crate::popup::wrap(title, 40) {
            block = block.push(
                strong(line, 16, k.text)
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
            );
        }
        for line in crate::popup::wrap(&detail, 58) {
            block = block.push(
                label(line, 12, k.secondary)
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
            );
        }
        Some(container(block).padding(pad(4., 0., 8., 0.)).into())
    }

    /// Shown in face sheets while the infrared camera is switched off.
    fn camera_warning<'a>(&self, k: Colors) -> El<'a> {
        let message = if self.camera_hidden {
            vault::face::CAMERA_HIDDEN
        } else {
            "Your camera is turned off. Turn it on with your camera key or privacy switch to use face unlock."
        };
        container(
            row![
                icon(Icon::AlertTriangle, 16).color(k.warning),
                label(message, 12, k.text).width(Length::Fill),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([8, 10])
        .width(Length::Fill)
        .style(boxed(k.tint(k.warning), alpha(k.warning, 0.35), 0.5, 8.))
        .into()
    }

    fn alert_body<'a>(&self, k: Colors, title: &str, detail: String, button: &str) -> El<'a> {
        // Centred text needs the full width, or it is laid out past the left
        // edge; iced only centres single lines, so the text is wrapped here.
        let mut lines = Column::new().spacing(2);
        for line in crate::popup::wrap(title, 34) {
            lines = lines.push(
                strong(line, 14, k.text)
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
            );
        }
        lines = lines.push(Space::new().height(4));
        for line in crate::popup::wrap(&detail, 42) {
            lines = lines.push(
                label(line, 12, k.secondary)
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
            );
        }
        column![
            icon(Icon::AlertTriangle, 34).color(k.danger),
            lines,
            Space::new().height(4),
            btn(k, Btn::Primary, None, button, Some(Msg::Close)).width(Length::Fill),
            btn(
                k,
                Btn::Push,
                Some(Icon::List),
                "Show activity",
                Some(Msg::ShowActivity)
            )
            .width(Length::Fill),
        ]
        .spacing(8)
        .align_x(Alignment::Center)
        .into()
    }

    fn secret<'a>(
        &self,
        k: Colors,
        placeholder: &str,
        value: &str,
        msg: fn(String) -> Msg,
    ) -> El<'a> {
        let input = field(k, placeholder, value).secure(true).padding([7, 9]);
        let input: El<'a> = if self.busy {
            input
        } else {
            input.on_input(msg).on_submit(Msg::Confirm)
        }
        .into();
        // Fields asking for the password you already have can be filled by
        // the phone (never a new or confirmed one, nor while pairing).
        let fill = match placeholder {
            "Folder password" | "Current folder password" | "Password" => Some(PhoneFill::Pass),
            "Current password" => Some(PhoneFill::Current),
            _ => None,
        };
        let pairing = matches!(self.modal, Some(Modal::PhoneSetup(_)));
        match fill {
            Some(fill) if self.phone_enrolled && self.has_encrypted_folders() && !pairing => row![
                container(input).width(Length::Fill),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::Key),
                    "Use phone",
                    (!self.busy).then_some(Msg::PhoneUse(fill)),
                ),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .into(),
            _ => input,
        }
    }

    /// iOS-style header + 5-segment progress track for the phone passkey menu.
    fn phone_header<'a>(&self, k: Colors, title_text: &str, step_index: Option<usize>) -> El<'a> {
        let badge = container(icon(Icon::Key, 14).color(k.accent))
            .width(26)
            .height(26)
            .align_x(iced::alignment::Horizontal::Center)
            .align_y(iced::alignment::Vertical::Center)
            .style(fill(k.tint(k.accent), 7.));
        let mut head = row![badge, strong(title_text, 16, k.text), fill_w()]
            .spacing(8)
            .align_y(Alignment::Center);
        if let Some(idx) = step_index {
            head = head.push(label(format!("Step {} of 5", idx + 1), 12, k.tertiary));
        }
        let mut col = Column::new().spacing(10).push(head);
        if let Some(idx) = step_index {
            let mut segs = Row::new().spacing(6);
            for i in 0..5 {
                let color = if i < idx {
                    k.success
                } else if i == idx {
                    if idx == 4 {
                        k.success
                    } else {
                        k.accent
                    }
                } else {
                    k.separator
                };
                segs = segs.push(
                    container(Space::new().width(Length::Fill).height(4))
                        .width(Length::FillPortion(1))
                        .style(fill(color, 2.)),
                );
            }
            col = col.push(segs);
        }
        col.into()
    }

    /// Soft iOS tinted squircle icon badge + bold title + explanation line.
    fn phone_fact<'a>(
        &self,
        k: Colors,
        glyph: Icon,
        color: Color,
        heading: &str,
        text: &str,
    ) -> El<'a> {
        let badge = container(icon(glyph, 16).color(color))
            .width(30)
            .height(30)
            .align_x(iced::alignment::Horizontal::Center)
            .align_y(iced::alignment::Vertical::Center)
            .style(fill(k.tint(color), 8.));
        row![
            badge,
            column![strong(heading, 13, k.text), label(text, 12, k.secondary)]
                .spacing(2)
                .width(Length::Fill),
        ]
        .spacing(10)
        .align_y(Alignment::Start)
        .into()
    }

    /// Framed iOS story stage for phone passkey scenes.
    fn phone_stage<'a>(&self, k: Colors, scene: story::Scene) -> El<'a> {
        container(
            iced::widget::canvas(story::Story {
                scene,
                t: self.t(),
                k,
            })
            .width(Length::Fill)
            .height(story::HEIGHT),
        )
        .style(boxed(k.window, k.separator, 0.5, 14.))
        .into()
    }

    /// Guided iOS-style Phone Passkey Unlock menu: explains how the passkey
    /// protects the folder password and connects over QR + Bluetooth before
    /// verifying the password and pairing the phone.
    fn phone_setup(&self, k: Colors, step: PhoneStep) -> El<'_> {
        let idle = !self.busy;
        let idx = match step {
            PhoneStep::Security => 0,
            PhoneStep::HowItWorks => 1,
            PhoneStep::Password => 2,
            PhoneStep::Done => 4,
        };
        let mut body =
            Column::new()
                .spacing(12)
                .push(self.phone_header(k, "Phone Passkey Unlock", Some(idx)));

        match step {
            PhoneStep::Security => {
                body = body
                    .push(self.phone_stage(k, story::Scene::PhoneSecurity))
                    .push(self.phone_fact(
                        k,
                        Icon::ShieldLock,
                        k.accent,
                        "Nothing usable stays on this computer",
                        "Your folder password is sealed with AES-256-GCM under a key only your phone produces, so nothing on this computer can open your folders without it.",
                    ))
                    .push(self.phone_fact(
                        k,
                        Icon::Verified,
                        k.success,
                        "Requires your fingerprint, face or screen lock",
                        "Your phone saves a BeauCold passkey and releases its secret only after you approve on the phone itself.",
                    ))
                    .push(self.phone_fact(
                        k,
                        Icon::Key,
                        k.warning,
                        "Your folder password always keeps working",
                        "Works with recent Android phones and iPhones with iOS 18 or later. Changing your folder password resets phone unlock until you pair again.",
                    ))
                    .push(self.buttons(
                        k,
                        ("Cancel", Msg::Close),
                        ("Continue", Btn::Primary, Msg::PhoneStepNext),
                    ));
            }
            PhoneStep::HowItWorks => {
                body = body
                    .push(self.phone_stage(k, story::Scene::PhoneConnect))
                    .push(self.phone_fact(
                        k,
                        Icon::Desktop,
                        k.accent,
                        "1. Scan the QR code with your camera",
                        "Point your phone's camera at the code BeauCold shows and tap the passkey prompt.",
                    ))
                    .push(self.phone_fact(
                        k,
                        Icon::Radar,
                        k.success,
                        "2. Bluetooth checks your phone is nearby",
                        "Keep Bluetooth on and stay near this computer: they confirm physical proximity, then talk over an end-to-end encrypted tunnel.",
                    ))
                    .push(self.phone_fact(
                        k,
                        Icon::Headset,
                        k.warning,
                        "Tip: Bluetooth headphones",
                        "Music playing on Bluetooth headphones connected to this computer keeps its Bluetooth busy, so it barely hears your phone. Pause or disconnect them if connecting feels slow.",
                    ))
                    .push(self.buttons(
                        k,
                        ("Back", Msg::PhoneStepBack),
                        ("Continue", Btn::Primary, Msg::PhoneStepNext),
                    ));
            }
            PhoneStep::Password => {
                body = body.push(self.phone_stage(k, story::Scene::PhonePassword));
                if !self.has_encrypted_folders() {
                    body = body
                        .push(self.phone_fact(
                            k,
                            Icon::AlertTriangle,
                            k.warning,
                            "Set up encrypted folders first",
                            "Phone unlock opens your encrypted folders, and none are set up yet. Encrypt a folder in the Vault tab, then come back here.",
                        ))
                        .push(
                            row![
                                fill_w(),
                                btn(k, Btn::Push, None, "Back", idle.then_some(Msg::PhoneStepBack)),
                                btn(k, Btn::Primary, None, "Close", idle.then_some(Msg::Close)),
                            ]
                            .spacing(8),
                        );
                } else {
                    body = body
                        .push(label(
                            "Enter your current folder password. BeauCold checks it against every encrypted folder, then seals it with the key your phone gives back.",
                            12,
                            k.secondary,
                        ))
                        .push(self.secret(k, "Current folder password", &self.pass, Msg::Pass));
                    if !self.error.is_empty() {
                        body = body.push(label(&self.error, 12, k.danger));
                    }
                    body = body.push(self.buttons(
                        k,
                        ("Back", Msg::PhoneStepBack),
                        (
                            if self.busy { "Saving…" } else { "Pair phone" },
                            Btn::Primary,
                            Msg::Confirm,
                        ),
                    ));
                }
            }
            PhoneStep::Done => {
                body = body
                    .push(self.phone_stage(k, story::Scene::PhoneDone))
                    .push(self.phone_fact(
                        k,
                        Icon::Key,
                        k.success,
                        "Tap \"Use phone\" on any password prompt",
                        "Unlocking folders, opening protected browsers, or changing settings now offers a Use phone button next to the password field.",
                    ))
                    .push(self.phone_fact(
                        k,
                        Icon::ShieldLock,
                        k.accent,
                        "Saved as \"BeauCold\" on your phone",
                        "If you ever turn phone unlock off in Settings, delete the BeauCold passkey from your phone's passwords too.",
                    ))
                    .push(
                        row![
                            fill_w(),
                            btn(k, Btn::Primary, None, "Done", Some(Msg::Close)),
                        ]
                        .spacing(8),
                    );
            }
        }
        body.into()
    }

    /// Waiting for the phone: animated QR viewfinder while scanning, then
    /// Bluetooth proximity radar and phone approval ring as the handshake moves on.
    fn phone_panel<'a>(&self, k: Colors, run: &PhoneRun) -> El<'a> {
        use beaucold::phone::Stage;
        let in_setup = matches!(self.modal, Some(Modal::PhoneSetup(_)));
        let header = if in_setup {
            self.phone_header(k, "Phone Passkey Unlock", Some(3))
        } else {
            self.phone_header(k, "Use your phone", None)
        };
        let stage: El<'a> = match run.stage {
            Stage::Qr => match &run.qr {
                Some((width, modules)) => container(
                    iced::widget::canvas(qr::Qr {
                        width: *width,
                        modules: modules.clone(),
                        t: self.t(),
                        k,
                    })
                    .width(236)
                    .height(236),
                )
                .width(Length::Fill)
                .padding([8, 0])
                .align_x(iced::alignment::Horizontal::Center)
                .style(boxed(k.window, k.separator, 0.5, 14.))
                .into(),
                None => self.phone_stage(k, story::Scene::PhoneConnecting),
            },
            Stage::Preparing | Stage::Connecting => {
                self.phone_stage(k, story::Scene::PhoneConnecting)
            }
            Stage::Approve => self.phone_stage(k, story::Scene::PhoneApprove),
            Stage::Error => container(
                column![
                    icon(Icon::AlertTriangle, 32).color(k.danger),
                    strong("Couldn't reach your phone", 14, k.text),
                ]
                .spacing(8)
                .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .height(story::HEIGHT)
            .align_x(iced::alignment::Horizontal::Center)
            .align_y(iced::alignment::Vertical::Center)
            .style(boxed(k.window, k.separator, 0.5, 14.))
            .into(),
        };
        let status_card = container(
            column![
                strong(&run.status, 13, k.text),
                label(
                    "Slow, or stuck on \"Connecting\"? Pause music on Bluetooth headphones connected to this computer, or disconnect them: they keep its Bluetooth busy, so it barely hears your phone.",
                    12,
                    k.secondary,
                ),
            ]
            .spacing(4),
        )
        .width(Length::Fill)
        .padding([10, 12])
        .style(boxed(k.window, k.separator, 0.5, 10.));
        column![
            header,
            stage,
            status_card,
            row![
                fill_w(),
                btn(k, Btn::Push, None, "Cancel", Some(Msg::PhoneCancel)),
            ],
        ]
        .spacing(12)
        .into()
    }

    fn buttons<'a>(&self, k: Colors, cancel: (&str, Msg), confirm: (&str, Btn, Msg)) -> El<'a> {
        row![
            fill_w(),
            btn(
                k,
                Btn::Push,
                None,
                cancel.0,
                (!self.busy).then_some(cancel.1)
            ),
            btn(
                k,
                confirm.1,
                None,
                confirm.0,
                (!self.busy).then_some(confirm.2)
            ),
        ]
        .spacing(8)
        .into()
    }

    fn form(&self, k: Colors, m: &Modal) -> El<'_> {
        let mut body = Column::new().spacing(12);
        let title = |s: &str| strong(s, 17, k.text);
        let para = |s: &str| label(s, 12, k.secondary);
        match m {
            Modal::PhoneSetup(step) => return self.phone_setup(k, *step),
            Modal::PhoneForget => {
                body = body
                    .push(title("Turn phone unlock off?"))
                    .push(para("BeauCold forgets the password your phone unlocks. Afterwards, delete the BeauCold passkey from your phone's passwords too."));
                if self.has_encrypted_folders() {
                    body = body
                        .push(para("Enter your folder password to confirm it's you."))
                        .push(self.secret(k, "Folder password", &self.pass, Msg::Pass));
                }
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                return body
                    .push(self.buttons(
                        k,
                        ("Cancel", Msg::Close),
                        (
                            if self.busy {
                                "Turning off…"
                            } else {
                                "Turn off"
                            },
                            Btn::Destructive,
                            Msg::Confirm,
                        ),
                    ))
                    .into();
            }
            Modal::RemoveEncryption(path) => {
                body = body
                    .push(title("Remove encryption?"))
                    .push(mono(path.display(), k.text))
                    .push(para("Close apps using this folder. BeauCold checks free space, restores your latest files here as ordinary unencrypted files, verifies the copy, then deletes this folder's encrypted storage."))
                    .push(para("Any original backup from setup stays in its own folder."))
                    .push(self.secret(k, "Current folder password", &self.pass, Msg::Pass))
                    .push(self.buttons(k, ("Cancel", Msg::Close), (if self.busy { "Restoring…" } else { "Remove encryption" }, Btn::Destructive, Msg::Confirm)));
            }
            Modal::DetailedLog => {
                let file = self.p.data_dir.join(beaucold::manik::FILE);
                body = body
                    .push(
                        row![icon(Icon::Lock, 22).color(k.accent), title("Detailed log")]
                            .spacing(8)
                            .align_y(Alignment::Center),
                    )
                    .push(mono(file.display(), k.secondary));
                match &self.log_report {
                    None => {
                        body = body.push(para("Everything BeauCold noticed on your post, in detail: what happened, when, and which program, account or address was involved."));
                        if self.has_encrypted_folders() {
                            if self.face_enrolled {
                                if let Some(ring) = self.halo_block(k) {
                                    body = body.push(ring);
                                } else if !self.camera_on {
                                    body = body.push(self.camera_warning(k));
                                }
                                if !self.busy || self.halo.is_none() {
                                    let again = matches!(self.halo, Some((halo::Kind::Failed, ..)));
                                    body = body.push(btn(
                                        k,
                                        Btn::Push,
                                        Some(Icon::FaceId),
                                        if again {
                                            "Try again"
                                        } else {
                                            "Use face unlock"
                                        },
                                        (!self.busy && self.camera_on).then_some(Msg::LogFace),
                                    ));
                                }
                                body = body.push(para("Or enter your folder password:"));
                            }
                            body =
                                body.push(self.secret(k, "Folder password", &self.pass, Msg::Pass));
                        }
                        // While the camera looks, the ring shows what's happening.
                        if !self.error.is_empty() && self.halo.is_none() {
                            body = body.push(label(&self.error, 12, k.danger));
                        }
                        let (confirm, style) = if !self.has_encrypted_folders() {
                            body = body.push(para(beaucold::vault::log::NEEDS_VAULT));
                            ("Set up encrypted folders", Btn::Primary)
                        } else if self.busy {
                            ("Opening…", Btn::Primary)
                        } else {
                            ("Show log", Btn::Primary)
                        };
                        body = body.push(self.buttons(
                            k,
                            ("Cancel", Msg::Close),
                            (confirm, style, Msg::Confirm),
                        ));
                    }
                    Some(report) => {
                        let status: El = if report.problems.is_empty() {
                            container(
                                row![
                                    icon(Icon::ShieldLock, 16).color(k.success),
                                    label(
                                        if report.starts_at > 0 {
                                            format!(
                                                "Intact: {} entries, none removed or changed. Entries before #{} were cleared to save space.",
                                                report.entries.len(),
                                                report.starts_at
                                            )
                                        } else {
                                            format!(
                                                "Intact: {} entries, none removed or changed.",
                                                report.entries.len()
                                            )
                                        },
                                        12,
                                        k.text
                                    ),
                                ]
                                .spacing(8)
                                .align_y(Alignment::Center),
                            )
                            .padding([8, 12])
                            .width(Length::Fill)
                            .style(fill(k.tint(k.success), 8.))
                            .into()
                        } else {
                            let mut list = Column::new().spacing(4).push(strong(
                                "Someone changed this log",
                                13,
                                k.danger,
                            ));
                            for problem in report.problems.iter().take(12) {
                                list = list.push(label(format!("• {problem}"), 12, k.text));
                            }
                            if report.problems.len() > 12 {
                                list = list.push(label(
                                    format!("…and {} more.", report.problems.len() - 12),
                                    12,
                                    k.secondary,
                                ));
                            }
                            container(list)
                                .padding([8, 12])
                                .width(Length::Fill)
                                .style(fill(k.tint(k.danger), 8.))
                                .into()
                        };
                        let mut entries = Column::new().spacing(8);
                        if report.entries.is_empty() {
                            entries = entries.push(label("No entries yet.", 12, k.secondary));
                        }
                        // Newest first; the most recent 400.
                        for e in report.entries.iter().rev().take(400) {
                            entries = entries.push(
                                column![
                                    row![
                                        strong(&e.kind, 11, k.text),
                                        fill_w(),
                                        mono(format!("#{} · {}", e.seq, e.time), k.tertiary)
                                            .size(10),
                                    ]
                                    .align_y(Alignment::Center),
                                    label(&e.detail, 12, k.secondary),
                                ]
                                .spacing(2),
                            );
                        }
                        let list = container(
                            scrollable(container(entries).padding([10, 12])).style(rail(k)),
                        )
                        .height(300)
                        .style(boxed(k.window, k.separator, 0.5, 8.));
                        body = body.push(status).push(list);
                        if !self.error.is_empty() {
                            body = body.push(label(&self.error, 12, k.danger));
                        }
                        if self.log_confirm_clear {
                            body = body
                                .push(strong("Clear the detailed log?", 13, k.danger))
                                .push(para(
                                    "Every entry is deleted for good and a new, empty log starts.",
                                ))
                                .push(self.buttons(
                                    k,
                                    ("Keep it", Msg::ClearLogCancel),
                                    (
                                        if self.busy {
                                            "Clearing…"
                                        } else {
                                            "Clear log"
                                        },
                                        Btn::Destructive,
                                        Msg::ClearLog,
                                    ),
                                ));
                            return body.into();
                        }
                        body = body.push(para("Open in text editor shows every entry in full. That copy is deleted when BeauCold quits.")).push(
                            row![
                                fill_w(),
                                btn(k, Btn::Destructive, Some(Icon::Trash), "Clear log…", (!self.busy).then_some(Msg::ClearLogAsk)),
                                btn(k, Btn::Push, Some(Icon::ExternalLink), "Open in text editor", Some(Msg::LogInEditor)),
                                btn(k, Btn::Primary, None, "Close", Some(Msg::Close)),
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center),
                        );
                    }
                }
            }
            Modal::DeleteBackup(path) => {
                body = body
                    .push(title("Delete the original backup?"))
                    .push(mono(path.display(), k.text))
                    .push(para("This permanently deletes the unencrypted copy BeauCold kept when you set up encryption. Your encrypted folder is not touched. Unlock it first and check your files are all there."))
                    .push(para("Files deleted from a shared disk can sometimes still be recovered, and copies made before encryption may remain in your school's server backups."))
                    .push(self.secret(k, "Current folder password", &self.pass, Msg::Pass));
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                body = body.push(self.buttons(
                    k,
                    ("Cancel", Msg::Close),
                    (
                        if self.busy {
                            "Deleting…"
                        } else {
                            "Delete backup"
                        },
                        Btn::Destructive,
                        Msg::Confirm,
                    ),
                ));
            }
            Modal::ForgetFace => {
                body = body
                    .push(title("Forget your enrolled face?"))
                    .push(para("This deletes your face profile and clears the saved face-unlock password from your keyring. Use your folder password until you set face unlock up again."));
                if self.has_encrypted_folders() {
                    // Only you may remove your face: otherwise someone at your
                    // unlocked desk could swap in theirs.
                    body = body
                        .push(para("Enter your folder password to confirm it's you."))
                        .push(self.secret(k, "Folder password", &self.pass, Msg::Pass));
                }
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                let confirm = if self.busy {
                    "Forgetting…"
                } else {
                    "Forget face"
                };
                return body
                    .push(self.buttons(
                        k,
                        ("Cancel", Msg::FaceSettings),
                        (confirm, Btn::Destructive, Msg::Confirm),
                    ))
                    .into();
            }
            Modal::FaceSettings => {
                body = body
                    .push(
                        row![icon(Icon::FaceId, 22).color(k.accent), title("Face unlock")]
                            .spacing(8)
                            .align_y(Alignment::Center),
                    )
                    .push(para(if self.face_enrolled {
                        "A face is enrolled on this computer."
                    } else {
                        "Enroll your face with the infrared camera first."
                    }));
                if let Some(ring) = self.halo_block(k) {
                    body = body.push(ring);
                } else if !self.camera_on {
                    body = body.push(self.camera_warning(k));
                }
                body = body
                    .push(row![
                        btn(k, Btn::Push, None, "Enroll face", (!self.busy && !self.face_enrolled && self.camera_on).then_some(Msg::FaceEnroll)),
                        btn(k, Btn::Push, None, "Forget face", (!self.busy && self.face_enrolled).then_some(Msg::ForgetFacePrompt)),
                        btn(k, Btn::Push, None, "Forget saved password", (!self.busy).then_some(Msg::FaceForget)),
                    ].spacing(8))
                    .push(para("Saves your folder password in the desktop keyring so the camera can unlock your folders. Anyone using your unlocked session, and any program running as you, can read it from there: lock your screen with ft_lock whenever you step away."))
                    .push(self.secret(k, "Current folder password", &self.pass, Msg::Pass));
                if !self.error.is_empty() && self.halo.is_none() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                return body
                    .push(self.buttons(
                        k,
                        ("Close", Msg::Close),
                        ("Enable face unlock", Btn::Primary, Msg::Confirm),
                    ))
                    .into();
            }
            Modal::ChangePassword => {
                body = body
                    .push(title("Change folder password"))
                    .push(para("Uses your current password to change the password for every encrypted folder."))
                    .push(para("Your files keep the same encryption key; only the password that opens it changes. If someone may know your old password and could have a copy of your files from before (for example a server backup), choose Remove all encryption and set the folders up again instead: that gives them a new key."))
                    .push(self.secret(k, "Current password", &self.current_password, Msg::CurrentPassword))
                    .push(self.secret(k, "New password", &self.pass, Msg::Pass))
                    .push(self.secret(k, "Confirm new password", &self.again, Msg::Again));
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                return body
                    .push(self.buttons(
                        k,
                        ("Cancel", Msg::Close),
                        ("Change password", Btn::Primary, Msg::Confirm),
                    ))
                    .into();
            }
            Modal::Pass(mode) => {
                let setup = *mode == Mode::Encrypt
                    && (self.c.encrypt_dirs.is_empty()
                        || self
                            .c
                            .encrypt_dirs
                            .iter()
                            .any(|d| !vault::managed(&self.p, d)));
                let (glyph, heading, explanation) = match mode {
                    Mode::Startup => (Icon::LockOpen, "Unlock your encrypted folders", "Opens your protected folders at their usual paths, or recovers an older archive."),
                    Mode::Decrypt => (Icon::LockOpen, "Unlock encrypted folders", "Enter your folder password to open your folders."),
                    Mode::Encrypt if setup => (Icon::ShieldLock, "Set up folder encryption", "Choose folders and a password. Use your current password when adding to an existing set. Close apps using these folders first. The unencrypted originals go to this computer's local disk (/goinfre) as a backup, to upload somewhere safe or delete."),
                    Mode::Encrypt => (Icon::Lock, "Lock folders", "Close apps using these folders before they're locked."),
                };
                body = body
                    .push(
                        row![icon(glyph, 22).color(k.accent), title(heading)]
                            .spacing(8)
                            .align_y(Alignment::Center),
                    )
                    .push(para(explanation));
                if mode.decrypting() && self.face_enrolled {
                    if let Some(ring) = self.halo_block(k) {
                        body = body.push(ring);
                    } else if !self.camera_on {
                        body = body.push(self.camera_warning(k));
                    }
                    // While the camera looks, the ring says it all.
                    if self.error == vault::face::PASSWORD_NOT_SAVED {
                        // Retrying can't help; finishing setup can.
                        body = body.push(btn(
                            k,
                            Btn::Primary,
                            Some(Icon::FaceId),
                            "Finish setup",
                            (!self.busy).then_some(Msg::FinishFaceSetup),
                        ));
                    } else if !self.busy || self.halo.is_none() {
                        let again = matches!(self.halo, Some((halo::Kind::Failed, ..)));
                        body = body.push(btn(
                            k,
                            Btn::Push,
                            Some(Icon::FaceId),
                            if again {
                                "Try again"
                            } else {
                                "Unlock with face"
                            },
                            (!self.busy && self.camera_on).then_some(Msg::FaceUnlock),
                        ));
                    }
                }
                if mode.decrypting() {
                    body = body.push(
                        btn(
                            k,
                            Btn::Plain,
                            None,
                            "Forgot your password?",
                            (!self.busy).then_some(Msg::ErasePrompt),
                        )
                        .padding([0, 0]),
                    );
                }
                if *mode == Mode::Encrypt
                    && (self.c.encrypt_dirs.is_empty() || self.needs_passphrase(*mode))
                {
                    for dir in &self.c.encrypt_dirs {
                        body = body.push(
                            row![
                                icon(Icon::Folder, 14).color(k.secondary),
                                mono(dir.display(), k.text)
                            ]
                            .spacing(6),
                        );
                    }
                    if !self.busy {
                        body = body.push(
                            row![
                                field(k, "~/Private", &self.dir)
                                    .on_input(Msg::Path)
                                    .on_submit(Msg::Add),
                                btn(
                                    k,
                                    Btn::Push,
                                    Some(Icon::Folder),
                                    "Choose…",
                                    (!self.choosing_folder).then_some(Msg::ChooseFolder)
                                ),
                                btn(k, Btn::Push, Some(Icon::Plus), "Add folder", Some(Msg::Add)),
                            ]
                            .spacing(8),
                        );
                        if !self.dir_error.is_empty() {
                            body = body.push(label(&self.dir_error, 12, k.danger));
                        }
                    }
                }
                if self.needs_passphrase(*mode)
                    || (*mode == Mode::Encrypt && self.c.encrypt_dirs.is_empty())
                {
                    body = body.push(self.secret(k, "Password", &self.pass, Msg::Pass));
                    if !mode.decrypting() {
                        body =
                            body.push(self.secret(k, "Confirm password", &self.again, Msg::Again));
                    }
                }
                if self.busy {
                    body = body.push(
                        row![
                            container(self.working_bar(k)).width(Length::Fill),
                            label(
                                if mode.decrypting() {
                                    "Opening folders…"
                                } else {
                                    "Locking folders…"
                                },
                                12,
                                k.secondary
                            ),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    );
                }
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                // Programs keep folders from locking: offer to close them.
                if !self.close_pids.is_empty() && self.error.starts_with("Close ") {
                    body = body.push(btn(
                        k,
                        Btn::Push,
                        Some(Icon::X),
                        "Close them for me",
                        Some(Msg::CloseUsers),
                    ));
                }
                // No room for a backup: only a typed DELETE goes ahead.
                if self.no_backup_asked && *mode == Mode::Encrypt {
                    let mut word = field(
                        k,
                        "Type DELETE to encrypt without a backup",
                        &self.erase_confirm,
                    );
                    if !self.busy {
                        word = word.on_input(Msg::EraseText).on_submit(Msg::Confirm);
                    }
                    body = body.push(word);
                }
                let confirm = match mode {
                    Mode::Startup | Mode::Decrypt => "Unlock",
                    Mode::Encrypt if setup => "Protect",
                    Mode::Encrypt => "Lock",
                };
                return body
                    .push(self.buttons(
                        k,
                        (
                            if *mode == Mode::Startup {
                                "Not now"
                            } else {
                                "Cancel"
                            },
                            Msg::Close,
                        ),
                        (confirm, Btn::Primary, Msg::Confirm),
                    ))
                    .into();
            }
            Modal::RemoveAll => {
                let folders = self
                    .c
                    .encrypt_dirs
                    .iter()
                    .filter(|d| vault::managed(&self.p, d))
                    .count();
                body = body
                    .push(row![icon(Icon::LockOpen, 22).color(k.accent), title("Remove all encryption?")]
                        .spacing(8)
                        .align_y(Alignment::Center))
                    .push(para(&format!(
                        "BeauCold restores {} as normal, unencrypted files at {} usual place, checks every copy, then deletes the encrypted storage and clears your folder list and saved face-unlock password.",
                        if folders == 1 { "your encrypted folder".to_string() } else { format!("all {folders} encrypted folders") },
                        if folders == 1 { "its" } else { "their" },
                    )))
                    .push(para("Close apps using these folders first. There has to be enough free space for a full copy. Original backups from setup stay where they are."))
                    .push(self.secret(k, "Folder password", &self.pass, Msg::Pass));
                if self.busy {
                    body = body.push(
                        row![
                            container(self.working_bar(k)).width(Length::Fill),
                            label("Restoring your files…", 12, k.secondary),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    );
                }
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                return body
                    .push(self.buttons(
                        k,
                        ("Cancel", Msg::Close),
                        ("Remove all encryption", Btn::Destructive, Msg::Confirm),
                    ))
                    .into();
            }
            Modal::EraseVault => {
                let mut confirm = field(k, "Type ERASE to confirm", &self.erase_confirm);
                if !self.busy {
                    confirm = confirm.on_input(Msg::EraseText).on_submit(Msg::Confirm);
                }
                body = body
                    .push(row![icon(Icon::AlertTriangle, 22).color(k.danger), title("Erase the vault?")]
                        .spacing(8)
                        .align_y(Alignment::Center))
                    .push(label("This permanently deletes every encrypted file. Nobody can get them back, not even with the password.", 13, k.danger))
                    .push(para("Use this only if you forgot your password. Your folders stay in place but become empty, and your folder list and saved face-unlock password are cleared. Original backups from setup are kept."))
                    .push(para("If a folder is unlocked right now, copy its files somewhere else first. BeauCold won't erase while a folder is open."))
                    .push(confirm);
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                let ready = self.erase_confirm.trim() == "ERASE" && !self.busy;
                return body
                    .push(
                        row![
                            fill_w(),
                            btn(
                                k,
                                Btn::Push,
                                None,
                                "Cancel",
                                (!self.busy).then_some(Msg::Close)
                            ),
                            btn(
                                k,
                                Btn::Destructive,
                                Some(Icon::Trash),
                                if self.busy {
                                    "Erasing…"
                                } else {
                                    "Erase vault"
                                },
                                ready.then_some(Msg::Confirm)
                            ),
                        ]
                        .spacing(8),
                    )
                    .into();
            }
            Modal::FaceSetup(step) => return self.face_setup(k, *step),
            Modal::BrowserSetup(step) => return self.browser_setup(k, *step),
            Modal::Update
            | Modal::Status(_)
            | Modal::Threat(..)
            | Modal::Session(_)
            | Modal::Foreign(_)
            | Modal::Program(_)
            | Modal::Screenshot(_)
            | Modal::Device(..)
            | Modal::Recording(_) => {}
        }
        if !self.error.is_empty() && self.halo.is_none() {
            body = body.push(label(&self.error, 12, k.danger));
        }
        body.into()
    }

    /// The update pop-up while no newer release is known: the installed
    /// version and a way to check.
    fn update_check_sheet(&self, k: Colors) -> El<'_> {
        let emblem = container(icon(Icon::Snowflake, 26).color(k.accent))
            .width(50)
            .height(50)
            .align_x(iced::alignment::Horizontal::Center)
            .align_y(iced::alignment::Vertical::Center)
            .style(boxed(k.tint(k.accent), alpha(k.accent, 0.35), 0.75, 14.));
        let status = if self.update_status.is_empty() {
            "BeauCold only installs releases signed by its maintainers."
        } else {
            self.update_status.as_str()
        };
        let mut content = column![
            emblem,
            strong("Software update", 16, k.text),
            mono(
                format!("BeauCold {}", beaucold::updates::installed()),
                k.secondary
            )
            .size(12),
        ]
        .spacing(8)
        .width(Length::Fill)
        .align_x(Alignment::Center);
        if self.update_checking {
            content = content.push(
                container(column![label(status, 12, k.text), self.working_bar(k)].spacing(8))
                    .width(Length::Fill)
                    .padding([10, 12])
                    .style(boxed(k.window, k.separator, 0.5, 8.)),
            );
        } else {
            content = content.push(
                label(status, 12, k.secondary)
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
            );
        }
        let actions = row![
            fill_w(),
            btn(k, Btn::Push, None, "Close", Some(Msg::Close)),
            btn(
                k,
                Btn::Primary,
                Some(Icon::Refresh),
                "Check for updates",
                (!self.update_busy && !self.update_checking).then_some(Msg::CheckUpdates),
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        container(column![content, actions].spacing(16))
            .padding(pad(22., 22., 20., 22.))
            .into()
    }

    /// Style A update popup: full-bleed hero banner from R2 when available,
    /// falling back to a centered Snowflake hero, above a grouped changelog.
    fn update_sheet(&self, k: Colors) -> El<'_> {
        if self.update_release.is_none() {
            return self.update_check_sheet(k);
        }
        let (version, build, notes) = self
            .update_release
            .as_ref()
            .map(|r| (r.version.as_str(), r.build, r.notes.as_slice()))
            .unwrap_or_default();
        let installed = beaucold::updates::installed();
        let version_pill = container(
            row![
                mono(installed, k.secondary).size(11),
                label("→", 11, k.accent),
                mono(version, k.text).size(11),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([3, 10])
        .style(boxed(k.window, k.separator, 0.5, 999.));
        let signed_pill = |text_label: &str| {
            container(
                row![
                    icon(Icon::Verified, 12).color(k.success),
                    label(text_label, 11, k.success).font(ui_font(Weight::Medium)),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([3, 9])
            .style(fill(k.tint(k.success), 999.))
        };

        let mut root = Column::new().width(Length::Fill);
        let mut content = Column::new().spacing(14).width(Length::Fill);

        if let Some(handle) = &self.update_banner {
            let hero = image(handle.clone())
                .width(Length::Fill)
                .height(Length::Fixed(126.))
                .content_fit(iced::ContentFit::Cover);
            root = root.push(hero).push(hline(k));
            let header = row![
                row![
                    strong(format!("BeauCold {version}"), 16, k.text),
                    signed_pill("Signed"),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                fill_w(),
                version_pill,
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            content = content.push(header);
        } else {
            let emblem = container(icon(Icon::Snowflake, 26).color(k.accent))
                .width(50)
                .height(50)
                .align_x(iced::alignment::Horizontal::Center)
                .align_y(iced::alignment::Vertical::Center)
                .style(boxed(k.tint(k.accent), alpha(k.accent, 0.35), 0.75, 14.));
            let badges = row![version_pill, signed_pill("Signed release")]
                .spacing(8)
                .align_y(Alignment::Center);
            let fallback_hero = column![
                emblem,
                strong(format!("BeauCold {version}"), 16, k.text),
                badges,
            ]
            .spacing(8)
            .width(Length::Fill)
            .align_x(Alignment::Center);
            content = content.push(container(fallback_hero).padding(pad(6., 0., 2., 0.)));
        }

        let mut changes = Column::new().spacing(7).width(Length::Fill);
        if notes.is_empty() {
            let empty = "Signed release ready to install. No release notes for this build.";
            changes = changes.push(
                label(empty, 12, k.secondary)
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
            );
        } else {
            for note in notes {
                changes = changes.push(
                    row![label("•", 13, k.accent), label(note, 12, k.text)]
                        .spacing(8)
                        .align_y(Alignment::Start),
                );
            }
        }
        let notes_header = row![
            strong("What's new", 12, k.secondary),
            fill_w(),
            mono(format!("build #{build}"), k.tertiary).size(11),
        ]
        .align_y(Alignment::Center);
        let notes_list = container(scrollable(container(changes).padding([10, 12])).style(rail(k)))
            .max_height(170.);
        let notes_card = container(column![
            container(notes_header).padding([8, 12]),
            hline(k),
            notes_list,
        ])
        .width(Length::Fill)
        .style(boxed(k.window, k.separator, 0.5, 10.));
        content = content.push(notes_card);

        if self.update_busy || self.update_checking {
            let progress = container(
                column![label(&self.update_status, 12, k.text), self.working_bar(k)].spacing(8),
            )
            .width(Length::Fill)
            .padding([10, 12])
            .style(boxed(k.window, k.separator, 0.5, 8.));
            content = content.push(progress);
        } else if self.update_release.is_some()
            && !self.update_status.is_empty()
            && !self.update_status.starts_with("Version ")
        {
            let err_box = container(
                row![
                    icon(Icon::AlertTriangle, 14).color(k.danger),
                    label(&self.update_status, 12, k.danger),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([8, 12])
            .style(fill(k.tint(k.danger), 8.));
            content = content.push(err_box);
        }

        let idle =
            !self.busy && !self.installing_helper && !self.update_busy && !self.update_checking;
        let install_label = if self.update_busy {
            "Installing…"
        } else {
            "Install and restart"
        };
        let actions = row![
            fill_w(),
            btn(
                k,
                Btn::Push,
                None,
                "Later",
                idle.then_some(Msg::UpdateLater),
            ),
            btn(
                k,
                Btn::Primary,
                Some(Icon::Download),
                install_label,
                idle.then_some(Msg::DownloadUpdate),
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        content = content.push(actions);

        root.push(container(content).padding(pad(16., 22., 20., 22.)))
            .into()
    }
}
