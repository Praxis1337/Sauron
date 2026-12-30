//! What every glass window keeps to.
use super::*;

pub fn renderer() -> iced::Renderer {
    use iced::advanced::renderer::Headless;
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(<iced::Renderer as Headless>::new(
            iced::Font::default(),
            iced::Pixels(13.),
            Some("tiny-skia"),
        ))
        .unwrap()
}

#[test]
fn the_glass_is_read_when_something_changes_but_not_too_often() {
    let start = Instant::now();
    let after = |ms: u64| start + Duration::from_millis(ms);
    let mut p = Pace::new(Duration::from_millis(100), Duration::from_secs(2));
    assert!(p.due(start));
    p.read(start);
    assert!(!p.due(after(500)));
    p.changed();
    assert!(p.due(after(500)));
    p.read(after(500));
    p.changed();
    assert!(!p.due(after(550)) && p.due(after(600)));
    p.read(after(600));
    assert!(!p.due(after(2500)) && p.due(after(2600)));
}

/// While a card moves its words are pictures: they must be the very words it
/// draws once still, or they'd jump as it stops.
pub fn words_end_as_they_stand<C: Card>(mut c: C) {
    use iced::advanced::{renderer::Headless as _, Renderer as _};
    // The same fonts on both sides.
    let height = c.height();
    c.stage_mut().ready(height, Some(renderer()));
    let (room, dark) = (c.stage().room, c.stage().dark);
    let moved = glass::arrived(c.layer(), dark);
    let mut pen = renderer();
    let size = room.size();
    let all = Rectangle::with_size(size);
    assert!(c.stage().still());
    let mut view = c.view();
    let mut tree = Tree::new(&view);
    let limits = Limits::new(Size::ZERO, size);
    let node = view.as_widget_mut().layout(&mut tree, &pen, &limits);
    pen.reset(all);
    let style = renderer::Style {
        text_color: c.stage().colors().text,
    };
    let theme = c.theme();
    let layout = Layout::new(&node);
    let away = mouse::Cursor::Unavailable;
    view.as_widget()
        .draw(&tree, &mut pen, &theme, &style, layout, away, &all);
    let px = Size::new(size.width as u32, size.height as u32);
    let still = pen.screenshot(px, 1., Color::TRANSPARENT);
    // A picture's two top corners are cut twice while it moves: a few
    // pixels of their edge may differ.
    let off = still.iter().zip(moved.data()).map(|(a, b)| a.abs_diff(*b));
    let (count, worst) = off
        .filter(|&d| d > 4)
        .fold((0, 0), |(n, w), d| (n + 1, w.max(d)));
    assert!(count < 400 && worst < 48, "{count} off, {worst} at worst");
}

/// A card's height is said before it's drawn: what's laid out must be
/// exactly as tall, or it's cut, or leaves a hole.
pub fn as_tall_as_said<C: Card>(c: &C) {
    let pen = renderer();
    let mut words = c.words();
    let mut tree = Tree::new(&words);
    let limits = Limits::new(Size::ZERO, Size::new(c.stage().room.width, 3000.));
    let node = words.as_widget_mut().layout(&mut tree, &pen, &limits);
    let laid = Layout::new(&node).bounds().height;
    assert!(
        (laid - c.height()).abs() < 0.5,
        "{laid} laid out, {} said",
        c.height()
    );
    assert!(c.height() <= c.stage().room.tallest);
    let end = c.bands().iter().map(|b| b.y + b.h).fold(0., f32::max);
    assert!(end <= c.height());
}

/// The solid button, the one to press, comes last in its row.
pub fn main_button_is_last<C: Card>(c: &C) {
    let shown = c.layer();
    let row = *shown.bands.last().unwrap();
    let top = MARGIN + shown.room.top_of(shown.height) + row.y + (row.h - BUTTON_H) / 2.;
    // Near a button's top there's only its fill: its words are lower.
    let y = top as u32 + 6;
    let img = shown.img.expect("a picture of the card");
    let there = |x| img.pixel(x, y).map_or(0, |p| p.alpha());
    let last = |least| (0..img.width()).rev().find(|&x| there(x) > least);
    let (solid, any) = (last(250).expect("a solid button"), last(0).unwrap());
    // Its round edge is a little soft.
    assert!(
        any - solid <= 3,
        "a button at {any} is after it, at {solid}"
    );
}

#[test]
fn every_button_s_name_is_semibold() {
    assert_eq!(NAMES, Weight::Semibold);
}

#[test]
fn every_card_is_told_how_to_look() {
    for calm in [true, false] {
        let card = command(std::path::Path::new("sauron"), calm);
        let told = |name: &str| {
            let mut all = card.get_envs();
            let (_, value) = all.find(|(key, _)| *key == name).expect(name);
            value.unwrap().to_str().unwrap().to_owned()
        };
        let motion = if calm { "1" } else { "0" };
        assert_eq!(told("SAURON_REDUCE_MOTION"), motion);
        assert_eq!(told("ICED_BACKEND"), BACKEND);
        assert!(sauron::config::Accent::from_name(&told("SAURON_ACCENT")).is_some());
    }
}
