//! The card's sizes, its words, and what it does with what it hears.
use super::*;
use crate::glass_card::{
    glass,
    tests::{renderer, words_end_as_they_stand},
};
use iced::{
    advanced::{layout::Limits, widget::Tree, Layout},
    Size,
};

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
        failed: None,
    }
}

fn card(banner: bool) -> Card {
    let mut card = Card::new(offer(banner), true, true, unbounded().0);
    let height = card.height();
    card.stage.ready(height, None);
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
                let mut view = c.body();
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
fn it_says_how_far_the_download_is() {
    let mut c = card(false);
    let _ = c.update(Msg::Update);
    let start = Instant::now();
    let said = |c: &Card, secs| c.loaded.said(start + Duration::from_secs(secs));
    assert_eq!(said(&c, 0), "Starting…");
    let _ = c.update(Msg::From(Say::Got(2_000_000, 0)));
    assert_eq!((said(&c, 0), c.loaded.part()), ("2.0 MB so far".into(), 0.));
    let _ = c.update(Msg::From(Say::Got(4_000_000, 16_000_000)));
    assert_eq!(c.loaded.filled, 0.25);
    // Its speed isn't known yet; then it is.
    c.loaded.since = Some((start, 2_000_000));
    assert_eq!(said(&c, 0), "4.0 of 16.0 MB");
    assert_eq!(said(&c, 2), "4.0 of 16.0 MB · about 12 s left");
    assert_eq!(said(&c, 20), "4.0 of 16.0 MB · about 2 min left");
    let _ = c.update(Msg::From(Say::Got(16_000_000, 16_000_000)));
    assert_eq!(said(&c, 5), "16.0 of 16.0 MB · almost there");
    // Trying again starts over.
    let _ = c.update(Msg::From(Say::Failed("No network.".into())));
    let _ = c.update(Msg::Update);
    assert_eq!((said(&c, 0), c.loaded.filled), ("Starting…".into(), 0.));
    let _ = c.update(Msg::Hide);
    assert!(c.stage.leaving());
}

#[test]
fn a_card_can_open_on_what_went_wrong() {
    let mut offer = offer(false);
    offer.failed = Some("No network.".into());
    let c = Card::new(offer, true, true, unbounded().0);
    assert_eq!(c.now, Now::Failed("No network.".into()));
}

/// While the card moves its words are pictures: they must be the very words
/// it draws once still, or they'd jump as it stops.
#[test]
fn the_moving_words_end_as_the_still_ones() {
    for now in [Now::Offer, Now::Done] {
        let mut c = card(true);
        c.now = now;
        words_end_as_they_stand(c);
    }
}

#[test]
fn a_change_moves_only_what_changed() {
    let mut c = card(true);
    let offer = c.layer();
    // Banner, words, notes, buttons.
    assert_eq!(offer.bands.len(), 4);
    let _ = c.update(Msg::More);
    let more = c.layer();
    let stays = glass::stays(&offer, &more);
    assert_eq!(stays, [Some(0), Some(1), None, None]);
    c.now = Now::Working(DOWNLOADING);
    c.loaded.filled = 1.;
    let down = c.layer();
    c.now = Now::Working(INSTALLING);
    assert_eq!(
        glass::stays(&down, &c.layer()),
        [Some(0), None, Some(2), Some(3)]
    );
}
