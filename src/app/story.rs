//! Small looping animations for the browser and vault setup, in the soft
//! style of iOS: rounded tiles with gentle gradients and shadows, a padlock
//! whose shackle springs shut, code typing itself in, capsule labels, an
//! activity spinner and a check mark that draws itself. Each frame is a pure
//! function of time, redrawn while the setup is open.
use super::Msg;
use crate::{
    icons::{self, Icon},
    theme::{alpha, Colors},
};
use iced::{
    alignment, mouse,
    widget::canvas::{self, gradient, path::Arc, stroke, Frame, Geometry, Path, Stroke, Text},
    Color, Pixels, Point, Radians, Rectangle, Renderer, Size, Theme, Vector,
};
use std::f32::consts::{PI, TAU};

/// Height of every scene; the width fills the sheet.
pub const HEIGHT: f32 = 150.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scene {
    /// A document goes into the padlock and comes out encrypted; unlocked,
    /// it comes back readable.
    Vault,
    /// A browser's passwords, history and cookies float into the padlock.
    Browser,
    /// Working: an activity spinner around the padlock.
    Working,
    /// Finished: a check mark draws itself in a green circle.
    Done,
    /// Phone passkey security: sealed `phone-key` on PC, approved key flying
    /// from the phone into the padlock.
    PhoneSecurity,
    /// Phone passkey connection: QR scan cone, Bluetooth proximity waves, and
    /// an end-to-end encrypted tunnel badge.
    PhoneConnect,
    /// Verifying the current folder password against the vault before pairing.
    PhonePassword,
    /// Live Bluetooth proximity radar while connecting to the phone.
    PhoneConnecting,
    /// Live approval prompt: pulsing phone device inside a sweeping Halo ring.
    PhoneApprove,
    /// Phone passkey paired and ready.
    PhoneDone,
    /// Log time Step 1: live session timeline filling, pausing on lock, and resuming.
    LogTimeTrack,
    /// Log time Step 2: 7-day strip illustrating untracked days before install.
    LogTimeLimits,
    /// Log time Step 3: interactive 7-day chart morphing live to the chosen week start.
    LogTimeWeek {
        week_start: u8,
        today_weekday: u8,
        since_change_ms: u32,
    },
}

impl Scene {
    /// For Reduce motion: the moment that tells the scene's story as one
    /// still picture. None for scenes that mean "busy" or "waiting", which
    /// keep moving.
    pub fn still(self) -> Option<f32> {
        match self {
            // Locked, the code tile out.
            Scene::Vault => Some(3.9),
            // Every secret in the lock.
            Scene::Browser => Some(5.5),
            // The check drawn.
            Scene::Done | Scene::PhoneDone => Some(3.9),
            // The key landed and the lock open.
            Scene::PhoneSecurity => Some(5.0),
            // The tunnel up.
            Scene::PhoneConnect => Some(5.5),
            // Every dot typed and checked.
            Scene::PhonePassword => Some(4.2),
            // The session back on after the lock.
            Scene::LogTimeTrack => Some(7.0),
            // The first tracked day grown.
            Scene::LogTimeLimits => Some(5.0),
            // Ignores the time; its own change time is set by the caller.
            Scene::LogTimeWeek { .. } => Some(0.),
            Scene::Working | Scene::PhoneConnecting | Scene::PhoneApprove => None,
        }
    }
}

pub struct Story {
    pub scene: Scene,
    /// Seconds on the app's clock.
    pub t: f32,
    pub k: Colors,
}

// ------------------------------------------------------------- Motion curves

/// 0 → 1, easing in and out.
fn ease(x: f32) -> f32 {
    let x = x.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

/// 0 → 1 with a small overshoot that settles, like an iOS spring.
fn spring(x: f32) -> f32 {
    if x <= 0. {
        return 0.;
    }
    1. - (-7. * x).exp() * (11. * x).cos()
}

/// Where `t` sits between `from` and `to`, as 0..1.
fn span(t: f32, from: f32, to: f32) -> f32 {
    ((t - from) / (to - from)).clamp(0., 1.)
}

fn mix(a: Color, b: Color, x: f32) -> Color {
    Color {
        r: a.r + (b.r - a.r) * x,
        g: a.g + (b.g - a.g) * x,
        b: a.b + (b.b - a.b) * x,
        a: a.a + (b.a - a.a) * x,
    }
}

fn lighter(c: Color, x: f32) -> Color {
    mix(c, Color::WHITE, x)
}

fn darker(c: Color, x: f32) -> Color {
    mix(c, Color::BLACK, x)
}

// ----------------------------------------------------------------- Drawing

/// A rounded rectangle centred on `c`.
fn rounded(c: Point, size: Size, r: f32) -> Path {
    let (x, y) = (c.x - size.width / 2., c.y - size.height / 2.);
    let (w, h) = (size.width, size.height);
    let r = r.min(w / 2.).min(h / 2.);
    Path::new(|b| {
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
    })
}

/// A soft drop shadow under a rounded shape: a few faint, growing layers.
fn shadow(frame: &mut Frame, c: Point, size: Size, r: f32, k: Colors, strength: f32) {
    let base = if k.dark { 0.35 } else { 0.10 };
    for i in 1..=4 {
        let grow = i as f32 * 2.;
        frame.fill(
            &rounded(
                c + Vector::new(0., 3. + i as f32),
                Size::new(size.width + grow, size.height + grow),
                r + grow / 2.,
            ),
            alpha(Color::BLACK, base * strength / i as f32),
        );
    }
}

/// A tile with a top-to-bottom gradient, a shadow and a thin edge.
fn tile(frame: &mut Frame, c: Point, size: Size, r: f32, top: Color, bottom: Color, k: Colors) {
    shadow(frame, c, size, r, k, 1.);
    let shape = rounded(c, size, r);
    let fill = gradient::Linear::new(
        Point::new(c.x, c.y - size.height / 2.),
        Point::new(c.x, c.y + size.height / 2.),
    )
    .add_stop(0., top)
    .add_stop(1., bottom);
    frame.fill(&shape, fill);
    frame.stroke(
        &shape,
        Stroke::default()
            .with_color(alpha(Color::WHITE, if k.dark { 0.10 } else { 0.55 }))
            .with_width(1.),
    );
}

fn glyph(frame: &mut Frame, icon: Icon, at: Point, size: f32, color: Color) {
    frame.fill_text(Text {
        content: icon.glyph().to_string(),
        position: at,
        color,
        size: Pixels(size),
        line_height: iced::widget::text::LineHeight::Relative(1.0),
        font: icons::FONT,
        align_x: iced::widget::text::Alignment::Center,
        max_width: f32::INFINITY,
        align_y: alignment::Vertical::Center,
        shaping: iced::widget::text::Shaping::Basic,
    });
}

fn words(frame: &mut Frame, text: &str, at: Point, size: f32, color: Color, font: iced::Font) {
    frame.fill_text(Text {
        content: text.into(),
        position: at,
        color,
        size: Pixels(size),
        line_height: iced::widget::text::LineHeight::Relative(1.0),
        font,
        align_x: iced::widget::text::Alignment::Center,
        max_width: f32::INFINITY,
        align_y: alignment::Vertical::Center,
        shaping: iced::widget::text::Shaping::Basic,
    });
}

/// A capsule label with a coloured dot, like an iOS status pill.
fn capsule(frame: &mut Frame, c: Point, text: &str, color: Color, k: Colors) {
    let width = 22. + text.chars().count() as f32 * 6.6;
    let shape = rounded(c, Size::new(width, 22.), 11.);
    frame.fill(&shape, alpha(color, if k.dark { 0.18 } else { 0.12 }));
    frame.fill(
        &Path::circle(Point::new(c.x - width / 2. + 11., c.y), 3.5),
        color,
    );
    words(
        frame,
        text,
        c + Vector::new(5., -0.5),
        11.5,
        color,
        iced::Font::DEFAULT,
    );
}

/// The padlock: a gradient body and a shackle lifted by `open` (0 shut, 1 open).
fn padlock(frame: &mut Frame, c: Point, scale: f32, open: f32, color: Color, k: Colors) {
    let body = Size::new(44. * scale, 36. * scale);
    let body_c = c + Vector::new(0., 9. * scale);
    // Shackle: an arch whose legs drop into the body; it lifts when open.
    let lift = open * 9. * scale;
    let sw = 6. * scale;
    let radius = 12. * scale;
    let top = body_c.y - body.height / 2. - 2. * scale - lift;
    let shackle = Path::new(|b| {
        b.move_to(Point::new(
            c.x - radius,
            body_c.y - body.height / 2. + 2. - lift * 0.2,
        ));
        b.line_to(Point::new(c.x - radius, top));
        b.arc(Arc {
            center: Point::new(c.x, top),
            radius,
            start_angle: Radians(PI),
            end_angle: Radians(TAU),
        });
        // Shut, the right leg goes into the body; open, it hangs clear of it.
        let body_top = body_c.y - body.height / 2.;
        let shut_end = body_top + 4. * scale;
        let open_end = top + 7. * scale;
        let open = open.clamp(0., 1.2);
        b.line_to(Point::new(
            c.x + radius,
            shut_end + (open_end - shut_end) * open,
        ));
    });
    frame.stroke(
        &shackle,
        Stroke::default()
            .with_color(if k.dark {
                lighter(k.secondary, 0.35)
            } else {
                darker(k.secondary, 0.1)
            })
            .with_width(sw)
            .with_line_cap(stroke::LineCap::Round),
    );
    tile(
        frame,
        body_c,
        body,
        9. * scale,
        lighter(color, 0.25),
        darker(color, 0.15),
        k,
    );
    // Keyhole.
    frame.fill(
        &Path::circle(body_c + Vector::new(0., -3. * scale), 4. * scale),
        alpha(Color::WHITE, 0.9),
    );
    frame.fill(
        &rounded(
            body_c + Vector::new(0., 4. * scale),
            Size::new(3.5 * scale, 9. * scale),
            1.7 * scale,
        ),
        alpha(Color::WHITE, 0.9),
    );
}

/// A readable document tile: a header bar and text lines.
fn document(frame: &mut Frame, c: Point, scale: f32, k: Colors, fade: f32) {
    let size = Size::new(58. * scale, 72. * scale);
    let paper = if k.dark {
        Color::from_rgb8(0x3a, 0x3a, 0x3c)
    } else {
        Color::WHITE
    };
    tile(
        frame,
        c,
        size,
        12. * scale,
        alpha(lighter(paper, 0.06), fade),
        alpha(paper, fade),
        k,
    );
    let left = c.x - size.width / 2. + 10. * scale;
    frame.fill(
        &rounded(
            Point::new(c.x, c.y - 22. * scale),
            Size::new(38. * scale, 6. * scale),
            3. * scale,
        ),
        alpha(k.accent, 0.85 * fade),
    );
    for (i, w) in [36., 30., 36., 22.].iter().enumerate() {
        let y = c.y - 8. * scale + i as f32 * 9. * scale;
        frame.fill(
            &rounded(
                Point::new(left + w * scale / 2., y),
                Size::new(w * scale, 4. * scale),
                2. * scale,
            ),
            alpha(k.secondary, 0.55 * fade),
        );
    }
}

/// An encrypted tile: code typing itself in, `shown` characters so far.
fn ciphertext(frame: &mut Frame, c: Point, scale: f32, k: Colors, shown: usize, fade: f32) {
    let size = Size::new(58. * scale, 72. * scale);
    tile(
        frame,
        c,
        size,
        12. * scale,
        alpha(lighter(k.accent, 0.15), fade),
        alpha(darker(k.accent, 0.25), fade),
        k,
    );
    let rows = ["7f3a9c", "c0e15b", "d82a4e", "19bf07"];
    let mut left = shown;
    for (i, row) in rows.iter().enumerate() {
        let take = left.min(row.len());
        left -= take;
        if take == 0 {
            break;
        }
        words(
            frame,
            &row[..take],
            Point::new(
                c.x - (row.len() - take) as f32 * 2.9 * scale,
                c.y - 19. * scale + i as f32 * 12. * scale,
            ),
            10. * scale,
            alpha(Color::WHITE, 0.95 * fade),
            iced::Font::MONOSPACE,
        );
    }
}

/// A browser window: traffic lights, a tab and an address bar.
fn browser_window(frame: &mut Frame, c: Point, k: Colors) {
    let size = Size::new(110., 80.);
    let paper = if k.dark {
        Color::from_rgb8(0x3a, 0x3a, 0x3c)
    } else {
        Color::WHITE
    };
    tile(frame, c, size, 12., lighter(paper, 0.05), paper, k);
    let top = c.y - size.height / 2.;
    for (i, color) in [k.danger, k.warning, k.success].into_iter().enumerate() {
        frame.fill(
            &Path::circle(Point::new(c.x - 43. + i as f32 * 9., top + 10.), 3.),
            color,
        );
    }
    frame.fill(
        &rounded(Point::new(c.x + 6., top + 24.), Size::new(84., 12.), 6.),
        alpha(k.secondary, 0.25),
    );
    glyph(
        frame,
        Icon::Lock,
        Point::new(c.x - 28., top + 24.),
        9.,
        k.secondary,
    );
    for (i, w) in [70., 56., 64.].iter().enumerate() {
        frame.fill(
            &rounded(
                Point::new(c.x - 45. + w / 2., top + 44. + i as f32 * 9.),
                Size::new(*w, 4.),
                2.,
            ),
            alpha(k.secondary, 0.4),
        );
    }
}

/// An expanding, fading ring: the moment something locks.
fn ripple(frame: &mut Frame, c: Point, age: f32, color: Color) {
    if !(0. ..1.).contains(&age) {
        return;
    }
    frame.stroke(
        // Stays inside the panel at its largest.
        &Path::circle(c, 34. + 16. * ease(age)),
        Stroke::default()
            .with_color(alpha(color, 0.45 * (1. - age)))
            .with_width(3.),
    );
}

/// An iOS-style phone tile with a screen inset, Dynamic Island pill, and
/// a passkey or check circle in the middle.
fn phone_device(
    frame: &mut Frame,
    c: Point,
    scale: f32,
    ring_color: Color,
    approved: bool,
    k: Colors,
) {
    let body = Size::new(46. * scale, 76. * scale);
    let (top, bottom) = if k.dark {
        (
            Color::from_rgb8(0x3c, 0x3c, 0x40),
            Color::from_rgb8(0x2c, 0x2c, 0x2f),
        )
    } else {
        (Color::WHITE, Color::from_rgb8(0xf2, 0xf2, 0xf7))
    };
    tile(frame, c, body, 10. * scale, top, bottom, k);
    let screen = Size::new(body.width - 7. * scale, body.height - 8. * scale);
    frame.fill(
        &rounded(c, screen, 7. * scale),
        if k.dark {
            Color::from_rgb8(0x16, 0x16, 0x18)
        } else {
            Color::from_rgb8(0xe5, 0xe5, 0xea)
        },
    );
    // Dynamic Island pill.
    frame.fill(
        &rounded(
            Point::new(c.x, c.y - screen.height / 2. + 5. * scale),
            Size::new(14. * scale, 3.6 * scale),
            1.8 * scale,
        ),
        Color::BLACK,
    );
    let badge = c + Vector::new(0., 2. * scale);
    frame.stroke(
        &Path::circle(badge, 10.5 * scale),
        Stroke::default()
            .with_color(ring_color)
            .with_width(2. * scale),
    );
    glyph(
        frame,
        if approved { Icon::Check } else { Icon::Key },
        badge,
        11. * scale,
        ring_color,
    );
}

/// A workstation tile showing a crisp mini QR code.
fn mini_qr_card(frame: &mut Frame, c: Point, k: Colors) {
    let (top, bottom) = if k.dark {
        (
            Color::from_rgb8(0x3a, 0x3a, 0x3e),
            Color::from_rgb8(0x2a, 0x2a, 0x2d),
        )
    } else {
        (Color::WHITE, Color::from_rgb8(0xf2, 0xf2, 0xf7))
    };
    tile(frame, c, Size::new(76., 64.), 11., top, bottom, k);
    frame.fill(&rounded(c, Size::new(40., 40.), 6.), Color::WHITE);
    let cell = 3.2;
    let ox = c.x - 4.5 * cell;
    let oy = c.y - 4.5 * cell;
    let pattern = Path::new(|b| {
        for y in 0..9usize {
            for x in 0..9usize {
                let finder = (x < 3 && y < 3) || (x >= 6 && y < 3) || (x < 3 && y >= 6);
                let finder_on =
                    finder && matches!((x % 6, y % 6), (0 | 2, _) | (_, 0 | 2) | (1, 1));
                let data_on = !finder && (x * 7 + y * 11 + x * y) % 3 == 0;
                if finder_on || data_on {
                    b.rectangle(
                        Point::new(ox + x as f32 * cell, oy + y as f32 * cell),
                        Size::new(cell - 0.5, cell - 0.5),
                    );
                }
            }
        }
    });
    frame.fill(&pattern, Color::from_rgb8(0x14, 0x14, 0x16));
}

/// Crisp vector Bluetooth symbol centered on `c`.
fn bluetooth_rune(frame: &mut Frame, c: Point, scale: f32, color: Color) {
    let p = |x: f32, y: f32| Point::new(c.x + x * scale, c.y + y * scale);
    let rune = Path::new(|b| {
        b.move_to(p(-5., -5.));
        b.line_to(p(5., 5.));
        b.line_to(p(0., 10.));
        b.line_to(p(0., -10.));
        b.line_to(p(5., -5.));
        b.line_to(p(-5., 5.));
    });
    frame.stroke(
        &rune,
        Stroke::default()
            .with_color(color)
            .with_width(2.2 * scale)
            .with_line_cap(stroke::LineCap::Round)
            .with_line_join(stroke::LineJoin::Round),
    );
}

/// Spring green circle, self-drawing white check, sparkle burst, and capsule.
fn done_celebration(frame: &mut Frame, c: Point, t: f32, label: &str, k: Colors) {
    let grow = spring(span(t, 0., 0.7));
    let r = 34. * grow;
    if r > 0.5 {
        shadow(frame, c, Size::new(2. * r, 2. * r), r, k, grow.min(1.));
        let fill = gradient::Linear::new(Point::new(c.x, c.y - r), Point::new(c.x, c.y + r))
            .add_stop(0., lighter(k.success, 0.2))
            .add_stop(1., darker(k.success, 0.15));
        frame.fill(&Path::circle(c, r), fill);
    }
    let drawn = ease(span(t, 0.35, 0.95));
    let a = c + Vector::new(-14., 1.);
    let b = c + Vector::new(-4., 11.);
    let d = c + Vector::new(15., -10.);
    let first = (b - a).x.hypot((b - a).y);
    let second = (d - b).x.hypot((d - b).y);
    let length = drawn * (first + second);
    if length > 0. {
        let check = Path::new(|p| {
            p.move_to(a);
            if length <= first {
                p.line_to(a + (b - a) * (length / first));
            } else {
                p.line_to(b);
                p.line_to(b + (d - b) * ((length - first) / second));
            }
        });
        frame.stroke(
            &check,
            Stroke::default()
                .with_color(Color::WHITE)
                .with_width(5.)
                .with_line_cap(stroke::LineCap::Round)
                .with_line_join(stroke::LineJoin::Round),
        );
    }
    let burst = span(t, 0.8, 1.6);
    if burst > 0. && burst < 1. {
        for i in 0..8 {
            let angle = i as f32 * TAU / 8. + 0.3;
            let dist = 44. + 22. * ease(burst);
            let at = c + Vector::new(angle.cos() * dist, angle.sin() * dist);
            let color = if i % 2 == 0 { k.success } else { k.accent };
            frame.fill(
                &Path::circle(at, 3. * (1. - burst)),
                alpha(color, 1. - burst),
            );
        }
    }
    capsule(frame, Point::new(c.x, c.y + 58.), label, k.success, k);
}

impl canvas::Program<Msg> for Story {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let k = self.k;
        let c = frame.center() + Vector::new(0., -8.);
        match self.scene {
            Scene::Vault => {
                // An 8-second story: lock (0–4 s), then unlock (4–8 s).
                let t = self.t % 8.;
                let left = Point::new(c.x - 130., c.y);
                let right = Point::new(c.x + 130., c.y);
                let locking = t < 4.;
                let (open, slide, emerge, typing, snap) = if locking {
                    (
                        1. - spring(span(t, 1.6, 2.6)),
                        ease(span(t, 0.6, 1.6)),
                        ease(span(t, 1.9, 2.9)),
                        span(t, 2.4, 3.6),
                        t - 1.6,
                    )
                } else {
                    let u = t - 4.;
                    (
                        spring(span(u, 0.4, 1.4)),
                        1. - ease(span(u, 1.9, 2.9)),
                        1. - ease(span(u, 0.8, 1.8)),
                        1. - span(u, 0.8, 1.4),
                        -1.,
                    )
                };
                // Locking: the document slides from the left into the lock,
                // then the code tile comes out on the right. Unlocking
                // reverses it.
                if slide < 1. {
                    let at = Point::new(left.x + (c.x - left.x) * slide, c.y);
                    let fade = 1. - span(slide, 0.75, 1.);
                    document(&mut frame, at, 1. - 0.15 * slide, k, fade);
                }
                if emerge > 0. {
                    let at = Point::new(c.x + (right.x - c.x) * emerge, c.y);
                    let fade = span(emerge, 0., 0.25);
                    ciphertext(
                        &mut frame,
                        at,
                        0.85 + 0.15 * emerge,
                        k,
                        (typing * 24.) as usize,
                        fade,
                    );
                }
                ripple(&mut frame, c, snap / 0.9, k.success);
                let lock_color = mix(k.accent, k.success, 1. - open.clamp(0., 1.));
                padlock(&mut frame, c, 1., open, lock_color, k);
                let shut = open < 0.5;
                capsule(
                    &mut frame,
                    Point::new(c.x, c.y + 58.),
                    if shut { "Locked" } else { "Unlocked" },
                    if shut { k.success } else { k.warning },
                    k,
                );
                words(
                    &mut frame,
                    "your files",
                    Point::new(left.x, c.y + 58.),
                    11.,
                    k.secondary,
                    iced::Font::DEFAULT,
                );
                words(
                    &mut frame,
                    "encrypted",
                    Point::new(right.x, c.y + 58.),
                    11.,
                    k.secondary,
                    iced::Font::DEFAULT,
                );
            }
            Scene::Browser => {
                let t = self.t % 6.;
                let window = Point::new(c.x - 120., c.y);
                let lock = Point::new(c.x + 130., c.y);
                browser_window(&mut frame, window, k);
                // Each secret lifts out of the window, floats over and lands
                // in the lock, which bounces a little.
                let secrets = [
                    (Icon::Key, "Passwords", 0.4),
                    (Icon::List, "History", 1.6),
                    (Icon::FileText, "Cookies", 2.8),
                ];
                let mut bounce: f32 = 0.;
                for (icon, name, start) in secrets {
                    let p = span(t, start, start + 1.6);
                    let landed = t - (start + 1.6);
                    if (0. ..0.6).contains(&landed) {
                        bounce = bounce.max((landed / 0.6 * PI).sin());
                    }
                    if p <= 0. || p >= 1. {
                        continue;
                    }
                    let x = window.x + (lock.x - window.x) * ease(p);
                    let y = c.y - (p * PI).sin() * 42.;
                    // In from the window; out (shrinking) just before the lock.
                    let fade = span(p, 0., 0.15) * (1. - span(p, 0.55, 0.72));
                    if fade <= 0. {
                        continue;
                    }
                    let shrink = 1. - 0.35 * span(p, 0.5, 0.72);
                    let width = (30. + name.len() as f32 * 6.4) * shrink;
                    let chip = Point::new(x, y);
                    shadow(
                        &mut frame,
                        chip,
                        Size::new(width, 24. * shrink),
                        12. * shrink,
                        k,
                        0.6 * fade,
                    );
                    frame.fill(
                        &rounded(chip, Size::new(width, 24. * shrink), 12. * shrink),
                        alpha(
                            if k.dark {
                                Color::from_rgb8(0x48, 0x48, 0x4a)
                            } else {
                                Color::WHITE
                            },
                            fade,
                        ),
                    );
                    glyph(
                        &mut frame,
                        icon,
                        chip + Vector::new(-width / 2. + 13., 0.),
                        12.,
                        alpha(k.accent, fade),
                    );
                    words(
                        &mut frame,
                        name,
                        chip + Vector::new(8., 0.5),
                        11.,
                        alpha(k.text, fade),
                        iced::Font::DEFAULT,
                    );
                }
                padlock(
                    &mut frame,
                    lock + Vector::new(0., -4. * bounce),
                    1. + 0.06 * bounce,
                    0.,
                    k.success,
                    k,
                );
                words(
                    &mut frame,
                    "your browser",
                    Point::new(window.x, c.y + 58.),
                    11.,
                    k.secondary,
                    iced::Font::DEFAULT,
                );
                capsule(
                    &mut frame,
                    Point::new(lock.x, c.y + 58.),
                    "Encrypted",
                    k.success,
                    k,
                );
            }
            Scene::Working => {
                let t = self.t;
                // iOS activity indicator: 12 rounded spokes, the brightest
                // one turning.
                let breathe = 1. + 0.03 * (t * TAU / 2.).sin();
                padlock(&mut frame, c, 0.9 * breathe, 0., k.accent, k);
                let step = (t * 12.).floor();
                for i in 0..12 {
                    let angle = i as f32 * TAU / 12. - PI / 2.;
                    let age = ((step - i as f32).rem_euclid(12.)) / 12.;
                    let (inner, outer) = (48., 60.);
                    let spoke = Path::new(|b| {
                        b.move_to(c + Vector::new(angle.cos() * inner, angle.sin() * inner));
                        b.line_to(c + Vector::new(angle.cos() * outer, angle.sin() * outer));
                    });
                    frame.stroke(
                        &spoke,
                        Stroke::default()
                            .with_color(alpha(k.secondary, 1. - 0.85 * age))
                            .with_width(4.)
                            .with_line_cap(stroke::LineCap::Round),
                    );
                }
            }
            Scene::Done => {
                done_celebration(&mut frame, c, self.t % 4., "Protected", k);
            }
            Scene::PhoneSecurity => {
                let t = self.t % 6.4;
                let left = Point::new(c.x - 122., c.y);
                let right = Point::new(c.x + 122., c.y);

                // Left: sealed phone-key file on this workstation.
                let (top, bottom) = if k.dark {
                    (
                        Color::from_rgb8(0x3a, 0x3a, 0x3e),
                        Color::from_rgb8(0x2a, 0x2a, 0x2d),
                    )
                } else {
                    (Color::WHITE, Color::from_rgb8(0xf4, 0xf4, 0xf8))
                };
                tile(&mut frame, left, Size::new(80., 66.), 12., top, bottom, k);
                words(
                    &mut frame,
                    "phone-key",
                    left + Vector::new(0., -18.),
                    9.5,
                    k.secondary,
                    iced::Font::MONOSPACE,
                );
                for (i, line) in ["9f2c..e81b", "44a0..7c3d", "AES-256"].iter().enumerate() {
                    words(
                        &mut frame,
                        line,
                        left + Vector::new(0., -3. + i as f32 * 11.),
                        9.,
                        k.accent,
                        iced::Font::MONOSPACE,
                    );
                }

                // Center: Sauron padlock that springs open when the key lands.
                let open = if t < 3.3 {
                    0.
                } else if t < 5.4 {
                    spring(span(t, 3.3, 4.1))
                } else {
                    1. - ease(span(t, 5.4, 6.2))
                };
                let unlocked = open > 0.55;
                ripple(&mut frame, c, (t - 3.35) / 0.85, k.success);
                let lock_color = mix(k.accent, k.success, open.clamp(0., 1.));
                padlock(&mut frame, c, 0.96, open, lock_color, k);

                // Right: iOS phone tile approving with passkey.
                let approved = (1.5..5.5).contains(&t);
                phone_device(
                    &mut frame,
                    right,
                    0.94,
                    if approved { k.success } else { k.accent },
                    approved,
                    k,
                );

                // Arcing PRF key chip from phone -> padlock.
                let fly = span(t, 1.75, 3.35);
                if fly > 0. && fly < 1. {
                    let e = ease(fly);
                    let x = (right.x - 26.) + (c.x - (right.x - 26.)) * e;
                    let y = c.y - (fly * PI).sin() * 34.;
                    let fade = span(fly, 0., 0.15) * (1. - span(fly, 0.82, 1.));
                    let chip = Point::new(x, y);
                    let chip_size = Size::new(66., 22.);
                    shadow(&mut frame, chip, chip_size, 11., k, 0.5 * fade);
                    frame.fill(&rounded(chip, chip_size, 11.), alpha(k.accent, fade));
                    glyph(
                        &mut frame,
                        Icon::Key,
                        chip + Vector::new(-21., 0.),
                        11.,
                        alpha(Color::WHITE, fade),
                    );
                    words(
                        &mut frame,
                        "PRF key",
                        chip + Vector::new(7., 0.5),
                        10.5,
                        alpha(Color::WHITE, fade),
                        iced::Font::DEFAULT,
                    );
                }

                let label = if t < 1.5 {
                    "Sealed on PC · unreadable alone"
                } else if t < 3.35 {
                    "Approved on phone -> 256-bit key"
                } else {
                    "Decrypted once in memory & wiped"
                };
                capsule(
                    &mut frame,
                    Point::new(c.x, c.y + 58.),
                    label,
                    if unlocked { k.success } else { k.accent },
                    k,
                );
            }
            Scene::PhoneConnect => {
                let t = self.t % 6.;
                let pc = Point::new(c.x - 122., c.y);
                let phone = Point::new(c.x + 122., c.y);

                mini_qr_card(&mut frame, pc, k);
                phone_device(
                    &mut frame,
                    phone,
                    0.94,
                    if t > 2. { k.success } else { k.accent },
                    t > 3.8,
                    k,
                );

                // Phase 1: camera scan cone.
                if t < 2.1 {
                    let a = (span(t, 0., 2.1) * PI).sin() * 0.22;
                    let cone = Path::new(|b| {
                        b.move_to(Point::new(phone.x - 24., c.y - 8.));
                        b.line_to(Point::new(pc.x + 26., c.y - 24.));
                        b.line_to(Point::new(pc.x + 26., c.y + 24.));
                        b.line_to(Point::new(phone.x - 24., c.y + 8.));
                        b.close();
                    });
                    frame.fill(&cone, alpha(k.accent, a));
                }

                // Phase 2: Bluetooth proximity waves + E2EE tunnel badge.
                if t >= 1.5 {
                    for i in 0..3 {
                        let wv = ((t - 1.5) * 0.9 - i as f32 * 0.3).rem_euclid(1.);
                        let wx = phone.x - 32. - wv * (phone.x - pc.x - 70.);
                        let wave = Path::new(|b| {
                            b.arc(Arc {
                                center: Point::new(wx + 8., c.y),
                                radius: 9. + i as f32 * 3.,
                                start_angle: Radians(PI - 0.6),
                                end_angle: Radians(PI + 0.6),
                            });
                        });
                        frame.stroke(
                            &wave,
                            Stroke::default()
                                .with_color(alpha(k.accent, (wv * PI).sin() * 0.72))
                                .with_width(2.)
                                .with_line_cap(stroke::LineCap::Round),
                        );
                    }
                    let pop = spring(span(t, 1.8, 2.6)).clamp(0., 1.15);
                    if pop > 0.08 {
                        let secured = t > 3.8;
                        let badge_size = Size::new(92. * pop, 28. * pop);
                        let (top, bottom) = if k.dark {
                            (
                                Color::from_rgb8(0x36, 0x36, 0x3a),
                                Color::from_rgb8(0x28, 0x28, 0x2c),
                            )
                        } else {
                            (Color::WHITE, Color::from_rgb8(0xf2, 0xf2, 0xf7))
                        };
                        tile(&mut frame, c, badge_size, 14. * pop, top, bottom, k);
                        let col = if secured { k.success } else { k.accent };
                        glyph(
                            &mut frame,
                            if secured {
                                Icon::ShieldLock
                            } else {
                                Icon::Radar
                            },
                            c + Vector::new(-31. * pop, 0.),
                            12. * pop,
                            col,
                        );
                        words(
                            &mut frame,
                            if secured { "E2EE Tunnel" } else { "Nearby OK" },
                            c + Vector::new(7. * pop, 0.5),
                            10.5 * pop,
                            col,
                            iced::Font::DEFAULT,
                        );
                    }
                }

                let label = if t < 1.8 {
                    "1. Camera scans QR"
                } else if t < 3.8 {
                    "2. Bluetooth checks proximity"
                } else {
                    "3. End-to-end encrypted tunnel"
                };
                capsule(
                    &mut frame,
                    Point::new(c.x, c.y + 58.),
                    label,
                    if t > 3.8 { k.success } else { k.accent },
                    k,
                );
            }
            Scene::PhonePassword => {
                let t = self.t % 4.5;
                let dots = (span(t, 0.2, 1.8) * 9.) as usize;
                let checked = t > 2.;
                let field_c = Point::new(c.x - 62., c.y);
                let lock_c = Point::new(c.x + 84., c.y);

                let (top, bottom) = if k.dark {
                    (
                        Color::from_rgb8(0x38, 0x38, 0x3c),
                        Color::from_rgb8(0x2a, 0x2a, 0x2d),
                    )
                } else {
                    (Color::WHITE, Color::from_rgb8(0xf4, 0xf4, 0xf8))
                };
                tile(
                    &mut frame,
                    field_c,
                    Size::new(142., 42.),
                    12.,
                    top,
                    bottom,
                    k,
                );
                for i in 0..8 {
                    let filled = i < dots;
                    let col = if filled {
                        if checked {
                            k.success
                        } else {
                            k.accent
                        }
                    } else {
                        alpha(k.secondary, 0.28)
                    };
                    frame.fill(
                        &Path::circle(Point::new(field_c.x - 49. + i as f32 * 14., c.y), 3.8),
                        col,
                    );
                }

                // Dashed link between field and padlock.
                let link_col = if checked { k.success } else { k.separator };
                for i in 0..5 {
                    let x0 = field_c.x + 76. + i as f32 * 11.;
                    let dash = Path::new(|b| {
                        b.move_to(Point::new(x0, c.y));
                        b.line_to(Point::new(x0 + 6., c.y));
                    });
                    frame.stroke(
                        &dash,
                        Stroke::default()
                            .with_color(link_col)
                            .with_width(2.)
                            .with_line_cap(stroke::LineCap::Round),
                    );
                }

                let bounce = if checked {
                    (span(t, 2., 2.5) * PI).sin() * 4.
                } else {
                    0.
                };
                padlock(
                    &mut frame,
                    lock_c + Vector::new(0., -bounce),
                    0.94,
                    0.,
                    if checked { k.success } else { k.accent },
                    k,
                );
                capsule(
                    &mut frame,
                    Point::new(c.x, c.y + 58.),
                    if checked {
                        "Verified against your folders"
                    } else {
                        "Checking folder password…"
                    },
                    if checked { k.success } else { k.accent },
                    k,
                );
            }
            Scene::PhoneConnecting => {
                let t = self.t;
                for i in 0..3 {
                    let p = (t * 0.65 + i as f32 / 3.).fract();
                    frame.stroke(
                        &Path::circle(c, 18. + p * 44.),
                        Stroke::default()
                            .with_color(alpha(k.accent, (1. - p) * 0.55))
                            .with_width(2.),
                    );
                }
                let r = 24.;
                shadow(&mut frame, c, Size::new(r * 2., r * 2.), r, k, 0.8);
                let fill =
                    gradient::Linear::new(Point::new(c.x, c.y - r), Point::new(c.x, c.y + r))
                        .add_stop(0., lighter(k.accent, 0.2))
                        .add_stop(1., darker(k.accent, 0.15));
                frame.fill(&Path::circle(c, r), fill);
                bluetooth_rune(&mut frame, c, 1.05, Color::WHITE);
                capsule(
                    &mut frame,
                    Point::new(c.x, c.y + 58.),
                    "Bluetooth nearby",
                    k.accent,
                    k,
                );
            }
            Scene::PhoneApprove => {
                let t = self.t;
                let r = 48.;
                frame.stroke(
                    &Path::circle(c, r),
                    Stroke::default().with_color(k.separator).with_width(3.5),
                );
                let head = t * TAU / 1.8;
                let span_arc = PI * 1.25;
                let steps = 28;
                for i in 0..steps {
                    let p = (i + 1) as f32 / steps as f32;
                    let from = head - span_arc + span_arc * i as f32 / steps as f32;
                    let to = from + span_arc / steps as f32 + 0.03;
                    let seg = Path::new(|b| {
                        b.arc(Arc {
                            center: c,
                            radius: r,
                            start_angle: Radians(from),
                            end_angle: Radians(to),
                        });
                    });
                    frame.stroke(
                        &seg,
                        Stroke::default()
                            .with_color(alpha(k.success, p * p))
                            .with_width(4.5),
                    );
                }
                let pulse = 0.94 + 0.045 * (t * 4.2).sin();
                phone_device(&mut frame, c, pulse, k.success, (t % 2.4) > 1.2, k);
                capsule(
                    &mut frame,
                    Point::new(c.x, c.y + 58.),
                    "Approve on your phone",
                    k.success,
                    k,
                );
            }
            Scene::PhoneDone => {
                done_celebration(&mut frame, c, self.t % 4., "Phone passkey ready", k);
            }
            Scene::LogTimeTrack => {
                let cycle = (self.t % 7.5) / 7.5;
                let p1 = ease(span(cycle, 0.0, 0.32));
                let p_lock = ease(span(cycle, 0.34, 0.62));
                let p2 = ease(span(cycle, 0.64, 0.92));
                let is_locked = (0.34..0.64).contains(&cycle);
                let badge_col = if is_locked { k.warning } else { k.accent };

                // Pulsing live status capsule at top
                let pulse = 0.5 + 0.5 * (self.t * 5.0).sin();
                capsule(
                    &mut frame,
                    Point::new(c.x, c.y - 46.),
                    if is_locked {
                        "Paused · screen locked"
                    } else {
                        "Counting · active session"
                    },
                    badge_col,
                    k,
                );
                frame.fill(
                    &Path::circle(Point::new(c.x - 86., c.y - 46.), 4. + pulse * 3.),
                    alpha(badge_col, 0.25 * (1. - pulse * 0.4)),
                );
                frame.fill(
                    &Path::circle(Point::new(c.x - 86., c.y - 46.), 3.2),
                    badge_col,
                );

                // Segmented timeline bar
                let bw = (bounds.width - 76.).clamp(180., 360.);
                let bh = 20.;
                let bx = c.x - bw * 0.5;
                let by = c.y - 4.;
                frame.fill(
                    &rounded(Point::new(c.x, by + bh * 0.5), Size::new(bw, bh), 10.),
                    k.track,
                );

                let w1 = bw * 0.38 * p1;
                if w1 > 2. {
                    frame.fill(
                        &rounded(
                            Point::new(bx + w1 * 0.5, by + bh * 0.5),
                            Size::new(w1, bh),
                            10.,
                        ),
                        k.accent,
                    );
                }

                let lx = bx + bw * 0.38;
                let lw = bw * 0.24 * p_lock;
                if lw > 2. {
                    let lock_bg = if k.dark {
                        Color::from_rgb8(0x3e, 0x3c, 0x37)
                    } else {
                        Color::from_rgb8(0xe8, 0xe3, 0xd8)
                    };
                    frame.fill(
                        &Path::rectangle(Point::new(lx, by), Size::new(lw, bh)),
                        lock_bg,
                    );
                    let stripe = Stroke::default()
                        .with_color(alpha(k.warning, 0.55))
                        .with_width(2.);
                    let mut sx = lx - bh;
                    while sx < lx + lw + bh {
                        let ya = (lx - sx).max(0.);
                        let yb = (lx + lw - sx).min(bh);
                        if yb > ya {
                            frame.stroke(
                                &Path::line(
                                    Point::new(sx + ya, by + ya),
                                    Point::new(sx + yb, by + yb),
                                ),
                                stripe,
                            );
                        }
                        sx += 8.;
                    }
                }

                let ax2 = bx + bw * 0.62;
                let aw2 = bw * 0.38 * p2;
                if aw2 > 2. {
                    frame.fill(
                        &rounded(
                            Point::new(ax2 + aw2 * 0.5, by + bh * 0.5),
                            Size::new(aw2, bh),
                            10.,
                        ),
                        k.accent,
                    );
                }

                // Padlock popping over the locked segment
                let lock_scale = if is_locked {
                    spring(span(cycle, 0.34, 0.44)) * 0.55
                } else if cycle >= 0.64 {
                    (1. - span(cycle, 0.64, 0.72)) * 0.55
                } else {
                    0.
                };
                if lock_scale > 0.03 {
                    padlock(
                        &mut frame,
                        Point::new(lx + bw * 0.12, by - 14.),
                        lock_scale,
                        0.,
                        k.warning,
                        k,
                    );
                }

                // Bottom labels
                for (text_str, frac, col) in [
                    ("Active", 0.19, k.secondary),
                    (
                        "Locked (cut out)",
                        0.50,
                        if is_locked { k.warning } else { k.tertiary },
                    ),
                    ("Resumed", 0.81, k.secondary),
                ] {
                    frame.fill_text(Text {
                        content: text_str.into(),
                        position: Point::new(bx + bw * frac, by + bh + 18.),
                        color: col,
                        size: Pixels(11.),
                        align_x: alignment::Horizontal::Center.into(),
                        align_y: alignment::Vertical::Center,
                        ..Text::default()
                    });
                }
            }
            Scene::LogTimeLimits => {
                let cycle = (self.t % 5.5) / 5.5;
                let days = sauron::logtime::WEEKDAY_NAMES;
                let bar_w = 34.;
                let gap = 14.;
                let total_w = 7. * bar_w + 6. * gap;
                let start_x = c.x - total_w * 0.5;
                let base_y = c.y + 36.;

                frame.fill_text(Text {
                    content: "Before install · Not tracked".into(),
                    position: Point::new(start_x + 2. * (bar_w + gap) - gap * 0.5, base_y - 44.),
                    color: k.warning,
                    size: Pixels(10.5),
                    align_x: alignment::Horizontal::Center.into(),
                    align_y: alignment::Vertical::Center,
                    ..Text::default()
                });

                for (i, &lbl) in days.iter().enumerate() {
                    let x = start_x + i as f32 * (bar_w + gap);
                    let cx_bar = x + bar_w * 0.5;
                    if i < 4 {
                        let wave = 0.5 + 0.5 * (self.t * 2.4 - i as f32 * 0.5).sin();
                        let h = 15.;
                        let rect = rounded(
                            Point::new(cx_bar, base_y - h * 0.5),
                            Size::new(bar_w, h),
                            5.,
                        );
                        frame.fill(&rect, alpha(k.warning, 0.12 + wave * 0.08));
                        frame.stroke(
                            &rect,
                            Stroke::default()
                                .with_color(alpha(k.warning, 0.45 + wave * 0.25))
                                .with_width(1.2),
                        );
                        frame.fill_text(Text {
                            content: lbl.into(),
                            position: Point::new(cx_bar, base_y + 15.),
                            color: k.warning,
                            size: Pixels(10.5),
                            align_x: alignment::Horizontal::Center.into(),
                            align_y: alignment::Vertical::Center,
                            ..Text::default()
                        });
                    } else if i == 4 {
                        let h = (56. * spring(span(cycle, 0.0, 0.35))).max(10.);
                        let rect = rounded(
                            Point::new(cx_bar, base_y - h * 0.5),
                            Size::new(bar_w, h),
                            7.,
                        );
                        frame.fill(&rect, k.accent);
                        capsule(
                            &mut frame,
                            Point::new(cx_bar, base_y - h - 16.),
                            "Starts here",
                            k.accent,
                            k,
                        );
                        frame.fill_text(Text {
                            content: lbl.into(),
                            position: Point::new(cx_bar, base_y + 15.),
                            color: k.accent,
                            size: Pixels(10.5),
                            align_x: alignment::Horizontal::Center.into(),
                            align_y: alignment::Vertical::Center,
                            ..Text::default()
                        });
                    } else {
                        let h = 5.;
                        let rect = rounded(
                            Point::new(cx_bar, base_y - h * 0.5),
                            Size::new(bar_w, h),
                            2.5,
                        );
                        frame.fill(&rect, k.track);
                        frame.fill_text(Text {
                            content: lbl.into(),
                            position: Point::new(cx_bar, base_y + 15.),
                            color: k.tertiary,
                            size: Pixels(10.5),
                            align_x: alignment::Horizontal::Center.into(),
                            align_y: alignment::Vertical::Center,
                            ..Text::default()
                        });
                    }
                }
            }
            Scene::LogTimeWeek {
                week_start,
                today_weekday,
                since_change_ms,
            } => {
                let ws = week_start % 7;
                let tw = today_weekday % 7;
                let days_since = ((tw + 7 - ws) % 7) as usize;
                let days = sauron::logtime::WEEKDAY_NAMES;
                let elapsed = since_change_ms as f32 / 1000.0;

                let range_label = format!(
                    "Your week: {} → {}",
                    days[ws as usize],
                    days[((ws + 6) % 7) as usize]
                );
                capsule(
                    &mut frame,
                    Point::new(c.x, c.y - 52.),
                    &range_label,
                    k.accent,
                    k,
                );

                let bar_w = 34.;
                let gap = 14.;
                let total_w = 7. * bar_w + 6. * gap;
                let start_x = c.x - total_w * 0.5;
                let base_y = c.y + 40.;

                for i in 0..7usize {
                    let wd = ((ws as usize) + i) % 7;
                    let cx_bar = start_x + i as f32 * (bar_w + gap) + bar_w * 0.5;
                    let stagger = spring((elapsed * 2.6 - i as f32 * 0.05).max(0.));
                    if i < days_since {
                        let h = (14. * stagger).max(4.);
                        let rect = rounded(
                            Point::new(cx_bar, base_y - h * 0.5),
                            Size::new(bar_w, h),
                            5.,
                        );
                        frame.fill(&rect, alpha(k.warning, 0.16));
                        frame.stroke(
                            &rect,
                            Stroke::default()
                                .with_color(alpha(k.warning, 0.52))
                                .with_width(1.2),
                        );
                        frame.fill_text(Text {
                            content: days[wd].into(),
                            position: Point::new(cx_bar, base_y + 15.),
                            color: k.warning,
                            size: Pixels(10.5),
                            align_x: alignment::Horizontal::Center.into(),
                            align_y: alignment::Vertical::Center,
                            ..Text::default()
                        });
                    } else if i == days_since {
                        let h = (56. * stagger).max(10.);
                        let rect = rounded(
                            Point::new(cx_bar, base_y - h * 0.5),
                            Size::new(bar_w, h),
                            7.,
                        );
                        frame.fill(&rect, k.accent);
                        frame.fill_text(Text {
                            content: "Today".into(),
                            position: Point::new(cx_bar, base_y - h - 10.),
                            color: k.accent,
                            size: Pixels(10.),
                            align_x: alignment::Horizontal::Center.into(),
                            align_y: alignment::Vertical::Center,
                            ..Text::default()
                        });
                        frame.fill_text(Text {
                            content: days[wd].into(),
                            position: Point::new(cx_bar, base_y + 15.),
                            color: k.accent,
                            size: Pixels(10.5),
                            align_x: alignment::Horizontal::Center.into(),
                            align_y: alignment::Vertical::Center,
                            ..Text::default()
                        });
                    } else {
                        let h = 5.;
                        let rect = rounded(
                            Point::new(cx_bar, base_y - h * 0.5),
                            Size::new(bar_w, h),
                            2.5,
                        );
                        frame.fill(&rect, k.track);
                        frame.fill_text(Text {
                            content: days[wd].into(),
                            position: Point::new(cx_bar, base_y + 15.),
                            color: k.tertiary,
                            size: Pixels(10.5),
                            align_x: alignment::Horizontal::Center.into(),
                            align_y: alignment::Vertical::Center,
                            ..Text::default()
                        });
                    }
                }
            }
        }
        vec![frame.into_geometry()]
    }
}
