//! What the room is made of: small soft pictures of light, the widgets that
//! lay them under a person or under you, and the threads between.

use super::super::El;
use crate::{
    app::{
        room::{Curve, Form},
        Msg,
    },
    theme::{mix, rgb, Colors},
};
use iced::{
    advanced::{
        image::{self, Renderer as _},
        layout::{Limits, Node},
        overlay, renderer,
        widget::{tree, Operation, Tree},
        Clipboard, Layout, Shell, Widget,
    },
    mouse, touch,
    widget::{
        canvas::{self, stroke, Frame, Path, Stroke},
        image::Handle,
    },
    window, Color, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector,
};
use sauron::config::ThemeMode;
use std::{collections::HashMap, sync::Mutex};

/// The three lights of the room: the far one, the middle one, the near one.
fn three(dark: bool) -> [Color; 3] {
    if dark {
        [rgb(0xce6054), rgb(0xe68a54), rgb(0xfcb662)]
    } else {
        [rgb(0xf09682), rgb(0xf6b078), rgb(0xfac870)]
    }
}

/// How much stronger they are on a light card.
fn strong(dark: bool) -> f32 {
    if dark {
        1.
    } else {
        1.45
    }
}

/// The near light: what's yours, and what floats over the room, takes it.
pub(super) fn near(k: Colors) -> Color {
    three(k.dark)[2]
}

/// Somebody's light, by how near they are.
pub(super) fn hue(dark: bool, zone: u8) -> Color {
    let (dark_one, light_one) = match zone {
        0 => (0xfcbc68, 0xf4a434),
        1 => (0xf09e62, 0xec8642),
        _ => (0xd88684, 0xd68086),
    };
    rgb(if dark { dark_one } else { light_one })
}

fn thread_ink(dark: bool) -> Color {
    rgb(if dark { 0xffcd80 } else { 0xde822a })
}

/// The ink on a light.
pub(super) const ON_LIGHT: Color = Color::from_rgb(0.231, 0.133, 0.059);

/// How somebody's light looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Core {
    Lit,
    /// With a ring round it.
    Picked,
    /// They can't receive.
    Off,
}

/// The pictures, each painted once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Picture {
    /// The room's own light, at rest (false) or what Receive adds to it.
    Room {
        width: u32,
        height: u32,
        more: bool,
        dark: bool,
    },
    Halo(u8, bool),
    Core(Core, u8, bool),
    /// You, with Receive off or on.
    You(bool, bool),
    Glow(bool),
    /// A ring that goes through the room.
    Ring(bool),
    Arrow,
}

/// One point of a picture, colours laid over one another.
#[derive(Default)]
struct Ink([f32; 4]);

impl Ink {
    fn over(&mut self, c: Color, a: f32) {
        let a = (a * c.a).clamp(0., 1.);
        for (was, new) in self.0.iter_mut().zip([c.r, c.g, c.b, 1.]) {
            *was = *was * (1. - a) + new * a;
        }
    }
}

fn painted(wide: u32, high: u32, ink: impl Fn(f32, f32) -> Ink) -> Handle {
    let mut rgba = Vec::with_capacity((wide * high * 4) as usize);
    for y in 0..high {
        for x in 0..wide {
            let Ink([r, g, b, a]) = ink(x as f32 + 0.5, y as f32 + 0.5);
            let part = |v: f32| (v / a.max(0.0001) * 255.).round().clamp(0., 255.) as u8;
            rgba.extend([part(r), part(g), part(b), (a * 255.).round() as u8]);
        }
    }
    Handle::from_rgba(wide, high, rgba)
}

/// The value at `t` between `stops`, each a place and its value.
fn along(stops: &[(f32, f32)], t: f32) -> f32 {
    let mut before = stops[0];
    for &(at, v) in stops {
        if t <= at {
            let part = (t - before.0) / (at - before.0).max(0.0001);
            return before.1 + (v - before.1) * part.clamp(0., 1.);
        }
        before = (at, v);
    }
    before.1
}

/// The same for colours.
fn blend(stops: &[(f32, Color)], t: f32) -> Color {
    let mut before = stops[0];
    for &(at, c) in stops {
        if t <= at {
            return mix(before.1, c, (t - before.0) / (at - before.0).max(0.0001));
        }
        before = (at, c);
    }
    before.1
}

/// The points in a picture for each point on screen, for what has an edge.
const FINE: f32 = 3.;
/// Room for the ring round a picked light.
const CORE: f32 = 44.;
/// Room for the rings round yours, with Receive on; all measures are for a
/// light 68 wide.
const YOU: f32 = 110.;
/// The room's light is worked out for one point in so many, each way: it's
/// soft, and this is done again for every size the window takes.
const APART: f32 = 6.;
/// The room's round corners, inside its edge.
const ROUND: f32 = 19.;

fn paint(what: Picture, k: Colors) -> Handle {
    match what {
        Picture::Room {
            width,
            height,
            more,
            dark,
        } => room_light(Form::new(width as f32, height as f32), more, dark),
        Picture::Halo(zone, dark) => {
            let (c, s) = (hue(dark, zone), strong(dark));
            let stops = [(0., (0.62 * s).min(1.)), (0.45, 0.2 * s), (1., 0.)];
            soft(64, c, &stops)
        }
        Picture::Glow(dark) => soft(96, three(dark)[2], &[(0., 0.6), (0.48, 0.17), (1., 0.)]),
        Picture::Ring(dark) => {
            let most = 0.34 * strong(dark);
            soft(160, three(dark)[2], &[(0.55, 0.), (0.88, most), (1., 0.)])
        }
        Picture::Core(core, zone, dark) => {
            let side = (CORE * FINE) as u32;
            let c = hue(dark, zone);
            let white = rgb(if dark { 0xfff4dc } else { 0xffe9bd });
            painted(side, side, |x, y| {
                let (x, y) = (x / FINE - CORE / 2., y / FINE - CORE / 2.);
                let r = (x * x + y * y).sqrt();
                let inside = |edge: f32| ((edge - r) * FINE + 0.5).clamp(0., 1.);
                let mut ink = Ink::default();
                match core {
                    Core::Off => {
                        ink.over(mix(k.group, k.text, 0.16), inside(15.));
                        ink.over(k.text, 0.24 * (inside(15.) - inside(13.5)));
                    }
                    _ => {
                        if core == Core::Picked {
                            ink.over(c, inside(20.));
                            ink.over(k.group, inside(18.));
                        }
                        let from = (x * x + (y + 3.6).powi(2)).sqrt() / 23.9;
                        let body =
                            blend(&[(0., white), (0.62, c), (1., mix(c, k.group, 0.1))], from);
                        ink.over(body, inside(15.));
                    }
                }
                ink
            })
        }
        Picture::You(lit, dark) => {
            let side = (YOU * FINE) as u32;
            let glow = three(dark)[2];
            let body = match (lit, dark) {
                (true, _) => [0xfffaf0, 0xffd68c, 0xf3ab58],
                (_, true) => [0xffe3b0, 0xe9a35c, 0xc97a48],
                _ => [0xfff0cf, 0xf3bd77, 0xdd9354],
            }
            .map(rgb);
            let middle = if lit { 0.52 } else { 0.58 };
            let body = [(0., body[0]), (middle, body[1]), (1., body[2])];
            let rings: &[(f32, f32)] = match (lit, dark) {
                (true, true) => &[(54., 0.1), (43., 0.2)],
                (true, false) => &[(54., 0.24), (43., 0.42)],
                (false, true) => &[(41., 0.12)],
                (false, false) => &[(41., 0.4)],
            };
            painted(side, side, |x, y| {
                let (x, y) = (x / FINE - YOU / 2., y / FINE - YOU / 2.);
                let r = (x * x + y * y).sqrt();
                let inside = |edge: f32| ((edge - r) * FINE + 0.5).clamp(0., 1.);
                let mut ink = Ink::default();
                for (edge, a) in rings {
                    ink.over(glow, a * inside(*edge));
                }
                let from = (x * x + (y + 9.5).powi(2)).sqrt() / 55.;
                ink.over(blend(&body, from), inside(34.));
                ink
            })
        }
        Picture::Arrow => {
            let side = (26. * FINE) as u32;
            painted(side, side, |x, y| {
                let at = Point::new(x / FINE, y / FINE);
                let stroke = |a: Point, b: Point| {
                    let (ab, ap) = (b - a, at - a);
                    let t = (ap.x * ab.x + ap.y * ab.y) / (ab.x * ab.x + ab.y * ab.y);
                    at.distance(a + ab * t.clamp(0., 1.))
                };
                let tip = Point::new(13., 5.8);
                let away = stroke(tip, Point::new(13., 20.2))
                    .min(stroke(tip, Point::new(7., 11.8)))
                    .min(stroke(tip, Point::new(19., 11.8)));
                let mut ink = Ink::default();
                ink.over(ON_LIGHT, ((1.05 - away) * FINE + 0.5).clamp(0., 1.));
                ink
            })
        }
    }
}

/// A round light: its strength from the middle to the edge.
fn soft(side: u32, c: Color, stops: &[(f32, f32)]) -> Handle {
    let half = side as f32 / 2.;
    painted(side, side, |x, y| {
        let r = ((x - half).powi(2) + (y - half).powi(2)).sqrt() / half;
        let mut ink = Ink::default();
        ink.over(c, along(stops, r));
        ink
    })
}

fn room_light(form: Form, more: bool, dark: bool) -> Handle {
    let ([far, middle, near], s) = (three(dark), strong(dark));
    let you = form.you();
    let (reach, rings) = if form.small {
        ((450., 310.), [(210., 118.), (320., 195.), (430., 270.)])
    } else {
        ((540., 430.), [(240., 160.), (380., 270.), (530., 385.)])
    };
    let light = |x: f32, y: f32| {
        let (x, y) = (x - you.x, y - you.y);
        let away = |(w, h): (f32, f32)| ((x / w).powi(2) + (y / h).powi(2)).sqrt();
        let r = away(reach);
        let mut ink = Ink::default();
        if more {
            let a = [(0., 0.34), (0.26, 0.17), (0.52, 0.09), (1., 0.)];
            let c = [(0., near), (0.26, near), (0.52, middle), (1., middle)];
            ink.over(blend(&c, r), along(&a, r) * s);
            return ink.0;
        }
        let a = [(0., 0.3), (0.28, 0.22), (0.58, 0.09), (1., 0.)];
        let c = [(0., near), (0.28, middle), (0.58, far), (1., far)];
        ink.over(blend(&c, r), along(&a, r) * s * 0.7);
        let band = [
            (0.6, 0.),
            (0.78, 0.03),
            (0.92, 0.095),
            (0.965, 0.03),
            (1., 0.),
        ];
        for (ring, much) in rings.into_iter().zip([1., 0.8, 0.6]) {
            // Only over you: they melt away at your height.
            let seen = along(&[(0.4, 1.), (0.62, 0.)], y / (2. * ring.1) + 0.5);
            ink.over(near, along(&band, away(ring)) * s * much * seen);
        }
        ink.0
    };
    let (wide, high) = (form.width.round(), form.height.round());
    let across = (wide / APART) as usize + 2;
    let known: Vec<[f32; 4]> = (0..(high / APART) as usize + 2)
        .flat_map(|y| (0..across).map(move |x| (x, y)))
        .map(|(x, y)| light(x as f32 * APART, y as f32 * APART))
        .collect();
    painted(wide as u32, high as u32, move |x, y| {
        let (at, down) = (x / APART, y / APART);
        let (column, line) = (at as usize, down as usize);
        let (tx, ty) = (at.fract(), down.fract());
        let first = line * across + column;
        let four = [first, first + 1, first + across, first + across + 1].map(|i| known[i]);
        let mix = |i: usize| {
            let [a, b, c, d] = four.map(|p| p[i]);
            (a + (b - a) * tx) * (1. - ty) + (c + (d - c) * tx) * ty
        };
        // Not every renderer cuts a picture's corners: they're cut here.
        let past = |v: f32, long: f32| (v - long / 2.).abs() - (long / 2. - 1. - ROUND);
        let (px, py) = (past(x, wide), past(y, high));
        let out = (px.max(0.).powi(2) + py.max(0.).powi(2)).sqrt() + px.max(py).min(0.) - ROUND;
        let much = (0.5 - out).clamp(0., 1.);
        Ink([0, 1, 2, 3].map(|i| mix(i) * much))
    })
}

fn picture(what: Picture, k: Colors) -> Handle {
    static PAINTED: Mutex<Option<HashMap<Picture, Handle>>> = Mutex::new(None);
    let mut painted = PAINTED.lock().unwrap_or_else(|e| e.into_inner());
    let painted = painted.get_or_insert_with(HashMap::new);
    if let Some(handle) = painted.get(&what) {
        return handle.clone();
    }
    // Another size of the window: the room's old ones aren't needed.
    if matches!(what, Picture::Room { .. }) {
        let rooms = painted.keys().filter(|p| matches!(p, Picture::Room { .. }));
        if rooms.count() >= 4 {
            painted.retain(|p, _| !matches!(p, Picture::Room { .. }));
        }
    }
    // Whole, however faint what it's for is now.
    let mode = if k.dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    let handle = paint(what, Colors::new(mode));
    painted.insert(what, handle.clone());
    handle
}

/// One picture, laid somewhere under what it belongs to.
#[derive(Clone)]
pub(super) struct Lamp {
    picture: Handle,
    /// Its middle, from the top left of that, and its size.
    middle: Point,
    size: Size,
    /// How strong it is, and how strong pointed at.
    level: f32,
    pointed: f32,
}

impl Lamp {
    fn new(picture: Handle, middle: Point, side: f32, level: f32) -> Self {
        Self {
            picture,
            middle,
            size: Size::new(side, side),
            level,
            pointed: level,
        }
    }

    /// How strong it is while the pointer is on what it belongs to.
    pub fn pointed(self, level: f32) -> Self {
        Self {
            pointed: level,
            ..self
        }
    }

    pub fn halo(k: Colors, zone: u8, middle: Point, scale: f32, level: f32) -> Self {
        let picture = picture(Picture::Halo(zone, k.dark), k);
        Self::new(picture, middle, 112. * scale, level)
    }

    pub fn core(k: Colors, core: Core, zone: u8, middle: Point, level: f32) -> Self {
        let scale = match (core, zone) {
            (_, 0) => 1.,
            (_, 1) => 0.88,
            _ => 0.76,
        };
        let picture = picture(Picture::Core(core, zone, k.dark), k);
        Self::new(picture, middle, CORE * scale, level)
    }

    /// Your light, `wide` across.
    pub fn you(k: Colors, lit: bool, middle: Point, wide: f32, level: f32) -> Self {
        let picture = picture(Picture::You(lit, k.dark), k);
        Self::new(picture, middle, YOU / 68. * wide, level)
    }

    pub fn arrow(k: Colors, middle: Point, wide: f32) -> Self {
        Self::new(picture(Picture::Arrow, k), middle, wide, 1.)
    }

    pub fn glow(k: Colors, middle: Point, side: f32, level: f32) -> Self {
        Self::new(picture(Picture::Glow(k.dark), k), middle, side, level)
    }

    pub fn ring(k: Colors, middle: Point, size: Size, level: f32) -> Self {
        Self {
            size,
            ..Self::new(picture(Picture::Ring(k.dark), k), middle, 0., level)
        }
    }

    pub fn room(k: Colors, form: Form, more: bool, level: f32) -> Self {
        let what = Picture::Room {
            width: form.width.round() as u32,
            height: form.height.round() as u32,
            more,
            dark: k.dark,
        };
        Self {
            size: Size::new(form.width, form.height),
            ..Self::new(
                picture(what, k),
                Point::new(form.width / 2., form.height / 2.),
                0.,
                level,
            )
        }
    }

    fn draw(&self, pen: &mut Renderer, from: Point, pointed: bool, clip: Rectangle) {
        let level = if pointed { self.pointed } else { self.level };
        if level <= 0.004 {
            return;
        }
        let at = from + (self.middle - Point::new(self.size.width / 2., self.size.height / 2.));
        pen.draw_image(
            image::Image::new(self.picture.clone()).opacity(level.min(1.)),
            Rectangle::new(at, self.size),
            clip,
        );
    }
}

/// What holds other widgets passes everything on to them.
macro_rules! passes_on {
    () => {
        fn diff(&self, tree: &mut Tree) {
            tree.diff_children(&self.inside);
        }

        fn children(&self) -> Vec<Tree> {
            self.inside.iter().map(Tree::new).collect()
        }

        fn operate(
            &mut self,
            tree: &mut Tree,
            layout: Layout<'_>,
            renderer: &Renderer,
            operation: &mut dyn Operation,
        ) {
            operation.traverse(&mut |operation| {
                let trees = tree.children.iter_mut();
                for ((one, tree), layout) in
                    self.inside.iter_mut().zip(trees).zip(layout.children())
                {
                    one.as_widget_mut()
                        .operate(tree, layout, renderer, operation);
                }
            });
        }

        fn overlay<'b>(
            &'b mut self,
            tree: &'b mut Tree,
            layout: Layout<'b>,
            renderer: &Renderer,
            viewport: &Rectangle,
            translation: Vector,
        ) -> Option<overlay::Element<'b, Msg, Theme, Renderer>> {
            overlay::from_children(
                &mut self.inside,
                tree,
                layout,
                renderer,
                viewport,
                translation,
            )
        }
    };
}

/// Something with light under it, brighter while the pointer is on it.
pub(super) struct Lit<'a> {
    inside: [El<'a>; 1],
    lamps: Vec<Lamp>,
}

pub(super) fn lit<'a>(inside: impl Into<El<'a>>, lamps: Vec<Lamp>) -> El<'a> {
    El::new(Lit {
        inside: [inside.into()],
        lamps,
    })
}

impl Widget<Msg, Theme, Renderer> for Lit<'_> {
    passes_on!();

    fn size(&self) -> Size<Length> {
        self.inside[0].as_widget().size()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &Limits) -> Node {
        let node = self.inside[0]
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        Node::with_children(node.size(), vec![node])
    }

    fn draw(
        &self,
        tree: &Tree,
        pen: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        for lamp in &self.lamps {
            lamp.draw(pen, bounds.position(), cursor.is_over(bounds), *viewport);
        }
        for ((one, tree), layout) in self
            .inside
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
        {
            one.as_widget()
                .draw(tree, pen, theme, style, layout, cursor, viewport);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Msg>,
        viewport: &Rectangle,
    ) {
        for ((one, tree), layout) in self
            .inside
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            one.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let layout = layout.children().next();
        layout.map_or(mouse::Interaction::None, |layout| {
            self.inside[0].as_widget().mouse_interaction(
                &tree.children[0],
                layout,
                cursor,
                viewport,
                renderer,
            )
        })
    }
}

/// The room: its own light, and widgets at their places in it.
pub(super) struct Board<'a> {
    form: Form,
    lamps: Vec<Lamp>,
    places: Vec<Point>,
    inside: Vec<El<'a>>,
}

impl<'a> Board<'a> {
    /// `lamps` go all over it.
    pub fn new(form: Form, lamps: Vec<Lamp>) -> Self {
        Self {
            form,
            lamps,
            places: Vec::new(),
            inside: Vec::new(),
        }
    }

    /// `one` with its top left at `at`.
    pub fn put(&mut self, at: Point, one: impl Into<El<'a>>) {
        self.places.push(at);
        self.inside.push(one.into());
    }

    pub fn view(self) -> El<'a> {
        El::new(self)
    }
}

impl Widget<Msg, Theme, Renderer> for Board<'_> {
    passes_on!();

    fn size(&self) -> Size<Length> {
        Size::new(
            Length::Fixed(self.form.width),
            Length::Fixed(self.form.height),
        )
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, _: &Limits) -> Node {
        let size = Size::new(self.form.width, self.form.height);
        let limits = Limits::new(Size::ZERO, size);
        let nodes = self
            .inside
            .iter_mut()
            .zip(&mut tree.children)
            .zip(&self.places)
            .map(|((one, tree), at)| {
                one.as_widget_mut()
                    .layout(tree, renderer, &limits)
                    .move_to(*at)
            })
            .collect();
        Node::with_children(size, nodes)
    }

    fn draw(
        &self,
        tree: &Tree,
        pen: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        // One point inside: the card's edge stays.
        let card = bounds.shrink(1.);
        let Some(seen) = card.intersection(viewport) else {
            return;
        };
        for lamp in &self.lamps {
            lamp.draw(pen, bounds.position(), false, seen);
        }
        for ((one, tree), layout) in self
            .inside
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
        {
            one.as_widget()
                .draw(tree, pen, theme, style, layout, cursor, &seen);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Msg>,
        viewport: &Rectangle,
    ) {
        for ((one, tree), layout) in self
            .inside
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            one.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.inside
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|((one, tree), layout)| {
                one.as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
    }
}

/// Your light, in the hand: pressed it does `tap`, pulled it's a thread.
pub(super) struct Mine {
    /// Its middle in the room, and how wide it is.
    pub you: Point,
    pub wide: f32,
    pub tap: Msg,
}

/// Pulled at least this far, it isn't a press any more.
const PULLED: f32 = 9.;

#[derive(Default)]
struct Hand {
    /// Where it was taken.
    from: Option<Point>,
    pulled: bool,
}

impl Mine {
    pub fn view<'a>(self) -> El<'a> {
        El::new(self)
    }

    fn over(&self, bounds: Rectangle, cursor: mouse::Cursor) -> bool {
        cursor
            .position()
            .is_some_and(|at| at.distance(bounds.center()) <= self.wide / 2.)
    }
}

impl Widget<Msg, Theme, Renderer> for Mine {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Hand>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Hand::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.wide), Length::Fixed(self.wide))
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, _: &Limits) -> Node {
        Node::new(Size::new(self.wide, self.wide))
    }

    fn draw(
        &self,
        _: &Tree,
        _: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        _: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Msg>,
        _: &Rectangle,
    ) {
        let hand = tree.state.downcast_mut::<Hand>();
        let bounds = layout.bounds();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerPressed { .. })
                if self.over(bounds, cursor) =>
            {
                *hand = Hand {
                    from: cursor.position(),
                    pulled: false,
                };
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::CursorMoved { .. })
            | Event::Touch(touch::Event::FingerMoved { .. }) => {
                // It may be over anything by now.
                let at = cursor.land().position();
                let (Some(from), Some(at)) = (hand.from, at) else {
                    return;
                };
                if hand.pulled || at.distance(from) >= PULLED {
                    hand.pulled = true;
                    let in_room = self.you + (at - bounds.center());
                    shell.publish(Msg::SharePull(Some(in_room)));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerLifted { .. } | touch::Event::FingerLost { .. })
                if hand.from.is_some() =>
            {
                if hand.pulled {
                    shell.publish(Msg::SharePull(None));
                } else if self.over(bounds, cursor) {
                    shell.publish(self.tap.clone());
                }
                *hand = Hand::default();
                shell.capture_event();
            }
            // Out of the hand, wherever it was pulled to.
            Event::Window(window::Event::Unfocused) => *hand = Hand::default(),
            _ => (),
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        if tree.state.downcast_ref::<Hand>().pulled {
            mouse::Interaction::Grabbing
        } else if self.over(layout.bounds(), cursor) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::None
        }
    }
}

/// A thread of light, `far` of it lit.
#[derive(Clone, Copy, Debug)]
pub(super) struct Thread {
    pub curve: Curve,
    pub far: f32,
    /// Something moves along it now: its end shines.
    pub moves: bool,
    pub level: f32,
}

pub(super) struct Threads {
    pub all: Vec<Thread>,
    pub dark: bool,
}

impl canvas::Program<Msg> for Threads {
    type State = ();

    fn draw(
        &self,
        (): &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        for t in &self.all {
            let ink = |a: f32| Color {
                a: a * t.level,
                ..thread_ink(self.dark)
            };
            let line = |c: &Curve| {
                Path::new(|path| {
                    path.move_to(c.from);
                    path.quadratic_curve_to(c.by, c.to);
                })
            };
            let pen = |wide: f32, a: f32| Stroke {
                style: stroke::Style::Solid(ink(a)),
                width: wide,
                line_cap: stroke::LineCap::Round,
                ..Stroke::default()
            };
            let waiting = t.far <= 0. && !t.moves;
            frame.stroke(&line(&t.curve), pen(1.6, if waiting { 0.62 } else { 0.38 }));
            if t.far > 0.005 {
                let done = line(&t.curve.upto(t.far));
                for (wide, a) in [(13., 0.09), (6.5, 0.2), (2.4, 1.)] {
                    frame.stroke(&done, pen(wide, a));
                }
            }
            if t.moves {
                let end = t.curve.at(t.far);
                for (r, a) in [(17., 0.2), (8.5, 0.35)] {
                    frame.fill(&Path::circle(end, r), ink(a));
                }
                let bright = Color {
                    a: t.level,
                    ..if self.dark { rgb(0xfff6e2) } else { ink(1.) }
                };
                frame.fill(&Path::circle(end, 3.6), bright);
            }
        }
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Your light in the middle of a room, the pointer doing things to it.
    fn on(hand: &mut Tree, event: Event, at: Point) -> Vec<Msg> {
        let mut mine = Mine {
            you: Point::new(396., 322.),
            wide: 68.,
            tap: Msg::ShareChooseFiles,
        };
        let node = Node::new(Size::new(68., 68.)).move_to(Point::new(462., 408.));
        let mut said = Vec::new();
        mine.update(
            hand,
            &event,
            Layout::new(&node),
            mouse::Cursor::Available(at),
            &crate::glass_card::tests::renderer(),
            &mut iced::advanced::clipboard::Null,
            &mut Shell::new(&mut said),
            &Rectangle::with_size(Size::new(1000., 700.)),
        );
        said
    }

    #[test]
    fn your_light_is_pressed_or_pulled_never_both() {
        let mut hand = Tree {
            tag: tree::Tag::of::<Hand>(),
            state: tree::State::new(Hand::default()),
            children: Vec::new(),
        };
        let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        let lift = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
        let moved = |to| Event::Mouse(mouse::Event::CursorMoved { position: to });
        let middle = Point::new(496., 442.);
        // Pressed, with a hand that isn't quite still.
        assert!(on(&mut hand, press.clone(), middle).is_empty());
        let near = Point::new(499., 445.);
        assert!(on(&mut hand, moved(near), near).is_empty());
        assert!(matches!(
            on(&mut hand, lift.clone(), near)[..],
            [Msg::ShareChooseFiles]
        ));
        // Pulled, told in the room's own measures; let go anywhere.
        let away = Point::new(400., 340.);
        assert!(
            on(&mut hand, moved(away), away).is_empty(),
            "not in the hand"
        );
        let _ = on(&mut hand, press.clone(), middle);
        let said = on(&mut hand, moved(away), away);
        let [Msg::SharePull(Some(at))] = said[..] else {
            panic!("pulled");
        };
        assert_eq!(at, Point::new(300., 220.));
        assert!(matches!(
            on(&mut hand, lift.clone(), away)[..],
            [Msg::SharePull(None)]
        ));
        assert!(on(&mut hand, lift, middle).is_empty());
        // The corner of its square isn't the light.
        assert!(on(&mut hand, press, Point::new(464., 410.)).is_empty());
        assert!(on(&mut hand, moved(away), away).is_empty());
    }

    #[test]
    fn each_picture_is_painted_once() {
        let k = Colors::new(ThemeMode::Dark);
        let a = Lamp::halo(k, 0, Point::ORIGIN, 1., 1.);
        let b = Lamp::halo(k.faded(0.4), 0, Point::ORIGIN, 1., 1.);
        assert_eq!(a.picture.id(), b.picture.id());
        let far = Lamp::halo(k, 2, Point::ORIGIN, 1., 1.);
        assert_ne!(a.picture.id(), far.picture.id());
    }
}
