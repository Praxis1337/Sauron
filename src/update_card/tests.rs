//! The card's sizes, its words, and what it does with what it hears.
use super::*;

fn renderer() -> iced::Renderer {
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

fn offer(banner: bool) -> Offer {
    let mut png = Vec::new();
    ::image::RgbaImage::from_pixel(440, 126, ::image::Rgba([60, 40, 30, 255]))
        .write_to(
            &mut std::io::Cursor::new(&mut png),
            ::image::ImageFormat::Png,
        )
        .unwrap();
    let long = "drag notes and folders to reorganize, rename in place, empty folders, and a built-in Trash to restore deleted notes, all with Undo";
    Offer {
        version: "0.8.0-beta".into(),
        notes: vec![
            format!("Notes: {long}"),
            "Sidebar: cleaner".into(),
            "One without a title".into(),
            format!("Vault: {long}. {long}. {long}"),
        ],
        banner: banner.then_some(png),
    }
}

fn card(banner: bool) -> Card {
    let mut card = Card::new(offer(banner), true, true, unbounded().0);
    card.baked = Some(glass::baked(card.height(), None, true));
    card
}

fn every_state() -> Vec<Now> {
    vec![
        Now::Offer,
        Now::Working(DOWNLOADING),
        Now::Working(INSTALLING),
        Now::Working(RESTARTING),
        Now::Done,
        Now::Failed("Checksum mismatch. Download discarded.".into()),
        Now::Failed("a longer reason why it failed ".repeat(20)),
        Now::Lost,
    ]
}

/// The window is made to fit before the card is drawn: what's laid out must
/// be exactly as tall as said, or it's cut, or leaves a hole.
#[test]
fn every_state_is_as_tall_as_its_window() {
    let renderer = renderer();
    for banner in [false, true] {
        for more in [false, true] {
            for now in every_state() {
                let mut c = card(banner);
                c.more = more;
                c.now = now.clone();
                let mut view = c.body(true);
                let mut tree = Tree::new(&view);
                let room = iced::Size::new(CARD_W - 2. * SIDE, 2000.);
                let node = view.as_widget_mut().layout(
                    &mut tree,
                    &renderer,
                    &Limits::new(Size::ZERO, room),
                );
                let top = if banner { BANNER_H } else { 0. };
                let said = c.height() - top - TOP - BOTTOM;
                let laid = Layout::new(&node).bounds();
                assert!(
                    (laid.height - said).abs() < 0.5,
                    "{now:?} more={more}: {} laid out, {said} said",
                    laid.height
                );
            }
        }
    }
}

#[test]
fn whats_new_shows_the_rest_only_when_there_is_more() {
    let mut c = card(true);
    assert!(c.has_more());
    let few = c.notes();
    assert_eq!(few.len(), FEW);
    assert!(few[0].lines.len() == FEW_LINES && few[0].lines[1].ends_with('…'));
    let _ = c.update(Msg::More);
    assert_eq!(c.notes().len(), 4);
    let (all, room) = c.notes_height();
    assert!(all > room && room == NOTES_MOST);
    c.offer.notes = vec!["Sidebar: cleaner".into()];
    assert!(!c.has_more());
}

#[test]
fn it_follows_the_install_and_offers_to_try_again() {
    let mut c = card(false);
    let _ = c.update(Msg::Update);
    assert_eq!(c.now, Now::Working(DOWNLOADING));
    // A newer release found meanwhile never takes the install's place.
    let _ = c.update(Msg::From(Say::Offer(Offer::default())));
    assert_eq!(c.offer.version, "0.8.0-beta");
    let _ = c.update(Msg::From(Say::Stage(INSTALLING)));
    assert_eq!(c.now, Now::Working(INSTALLING));
    let _ = c.update(Msg::From(Say::Failed("No network.".into())));
    assert_eq!(c.now, Now::Failed("No network.".into()));
    let _ = c.update(Msg::Update);
    assert_eq!(c.now, Now::Working(DOWNLOADING));
    let _ = c.update(Msg::Back(true));
    assert_eq!(c.now, Now::Done);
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

/// While the card moves its words are pictures: they must be the very words
/// it draws once still, or they'd jump as it stops.
#[test]
fn the_moving_words_end_as_the_still_ones() {
    use iced::advanced::{renderer::Headless as _, Renderer as _};
    for now in [Now::Offer, Now::Done] {
        let mut c = card(true);
        // The same fonts on both sides.
        c.pen = RefCell::new(Some(renderer()));
        c.now = now;
        c.baked = Some(glass::baked(c.height(), None, true));
        let moved = glass::arrived(c.layer(false), true);
        let mut pen = renderer();
        let size = window_size();
        let all = Rectangle::with_size(size);
        assert!(c.still());
        let mut view = c.view();
        let mut tree = Tree::new(&view);
        let limits = Limits::new(Size::ZERO, size);
        let node = view.as_widget_mut().layout(&mut tree, &pen, &limits);
        pen.reset(all);
        let style = renderer::Style {
            text_color: c.colors().text,
        };
        let theme = c.theme();
        let layout = Layout::new(&node);
        let away = mouse::Cursor::Unavailable;
        view.as_widget()
            .draw(&tree, &mut pen, &theme, &style, layout, away, &all);
        let px = Size::new(size.width as u32, size.height as u32);
        let still = pen.screenshot(px, 1., Color::TRANSPARENT);
        // The banner's two corners are cut twice while it moves: a few
        // pixels of their edge may differ.
        let off = still.iter().zip(moved.data()).map(|(a, b)| a.abs_diff(*b));
        let (count, worst) = off
            .filter(|&d| d > 4)
            .fold((0, 0), |(n, w), d| (n + 1, w.max(d)));
        assert!(count < 400 && worst < 48, "{count} off, {worst} at worst");
    }
}

#[test]
fn a_change_moves_only_what_changed() {
    let mut c = card(true);
    let offer = c.layer(false);
    // Banner, words, notes, buttons.
    assert_eq!(offer.bands.len(), 4);
    let _ = c.update(Msg::More);
    let more = c.layer(false);
    let stays = glass::stays(&offer, &more);
    assert_eq!(stays, [Some(0), Some(1), None, None]);
    c.now = Now::Working(DOWNLOADING);
    let down = c.layer(true);
    c.now = Now::Working(INSTALLING);
    assert_eq!(
        glass::stays(&down, &c.layer(false)),
        [Some(0), None, Some(2)]
    );
}
