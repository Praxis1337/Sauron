//! The island as the tours show it: over the wallpaper, in GNOME's top bar,
//! drawn by its own painter. It starts as the pill, then becomes what the
//! step is about; its light swells with each change.

use super::{
    super::{
        super::{
            desktop_clock::{docked_height, island_picture, Doing, Scene, GROWS_FOR},
            welcome::Step,
            App,
        },
        island_preview::{top_bar, BAR_H, CORNER},
        widgets::ease_out,
        El,
    },
    rgba, INTRO_ACCENT,
};
use crate::theme::pad;
use iced::{
    alignment,
    widget::{container, image, Space, Stack},
    Color, Theme,
};
use sauron::config::ThemeMode;
use std::time::Duration;

/// How long a grown shape takes to go back into the pill, and one pill to
/// become another.
const FOLDS: f32 = 0.3;
const FADES: f32 = 0.3;
/// The room kept for the island: the widest banner, the tallest month.
const ROOM: (f32, f32) = (424., 456.);

/// What the island does on a step, and when (seconds in). With an end, it
/// all plays again from the second one then.
fn beats(step: Step) -> (Vec<(f32, Doing)>, Option<f32>) {
    use Doing::*;
    match step {
        Step::NewMessages => (
            vec![
                (0., Nothing),
                (1.1, Banner),
                (4.1, Music(None)),
                (5.4, Buttons),
            ],
            Some(8.),
        ),
        Step::Island => (
            vec![
                (0., Nothing),
                (1., Banner),
                (3.8, Music(None)),
                (4.9, Buttons),
                (7.1, Day),
            ],
            Some(11.),
        ),
        Step::LogTime | Step::NewAttendo => (vec![(0., Nothing), (0.9, Attendo)], None),
        _ => (vec![(0., Nothing), (1.3, Day)], None),
    }
}

/// One picture of the island: what it shows, how far it has grown into it
/// (None: all the way), and how much of it is there.
#[derive(Debug, PartialEq)]
struct Layer {
    doing: Doing,
    moved: Option<Duration>,
    there: f32,
}

/// The island `t` seconds into a step, and how long since it last changed.
fn layers((beats, end): &(Vec<(f32, Doing)>, Option<f32>), t: f32) -> (Vec<Layer>, f32) {
    let still = |doing: &Doing, there: f32| Layer {
        doing: doing.clone(),
        moved: None,
        there,
    };
    let Some(first) = beats.first() else {
        return (Vec::new(), t);
    };
    // Playing again, it comes from its last beat, not from the first.
    let (t, again) = match (end, beats.get(1)) {
        (Some(end), Some((from, _))) if t >= *end => (from + (t - from) % (end - from), true),
        _ => (t, false),
    };
    let i = beats.iter().rposition(|(at, _)| *at <= t).unwrap_or(0);
    let (at, now) = &beats[i];
    let since = t - at;
    let before = match i {
        0 => return (vec![still(&first.1, 1.)], since),
        1 if again => &beats[beats.len() - 1].1,
        _ => &beats[i - 1].1,
    };
    // What was grown goes back into the pill first.
    let (mut left, mut from) = (since, before);
    if before.grows() {
        if since < FOLDS {
            let back = GROWS_FOR.mul_f32(0.5 * (1. - since / FOLDS));
            let folding = Layer {
                doing: before.clone(),
                moved: Some(back),
                there: 1.,
            };
            return (vec![folding], since);
        }
        (left, from) = (since - FOLDS, &Doing::Nothing);
    }
    // Then one pill becomes the other; a shape grows out of the plain one.
    let to = if now.grows() { &Doing::Nothing } else { now };
    if from != to {
        if left < FADES {
            let p = left / FADES;
            return (vec![still(from, 1. - p), still(to, p)], since);
        }
        left -= FADES;
    }
    let grown = Layer {
        doing: now.clone(),
        moved: now.grows().then(|| Duration::from_secs_f32(left.max(0.))),
        there: 1.,
    };
    (vec![grown], since)
}

/// How strong the island's light is, this long after it changed.
fn lit(since: f32) -> f32 {
    let comes = ease_out(since / 0.35);
    comes * (0.3 + 0.7 * (-((since - 0.35).max(0.)) / 0.8).exp())
}

impl App {
    /// The island of a step, `lt` seconds after it appeared.
    pub(super) fn intro_island(&self, step: Step, lt: f32, alpha: f32) -> El<'_> {
        let narrow = self.window_size.width < 1000.;
        let wide = if narrow { 340. } else { 430. };
        let tall = (self.window_size.height - 170.).clamp(300., 490.);
        // One size for the whole step, so the pill keeps its own.
        let scale = ((wide - 8.) / ROOM.0).min((tall - 14.) / ROOM.1).min(1.);
        // Messages and music are low: less desktop under them.
        let tall = if step == Step::NewMessages {
            tall.min(240.)
        } else {
            tall
        };
        let there = ease_out((lt - 0.05) / 0.6) * alpha;
        let calm = self.calm();
        let script = beats(step);
        let (mut layers, since) = if calm {
            // Reduce motion: what the step is about, still.
            let (_, doing) = script.0[script.0.len() - 1].clone();
            let still = Layer {
                doing,
                moved: None,
                there: 1.,
            };
            (vec![still], 10.)
        } else {
            layers(&script, lt)
        };
        let desk = image(
            self.island_desk
                .picture
                .clone()
                .unwrap_or_else(crate::app::welcome::still),
        )
        .width(wide)
        .height(tall)
        .content_fit(iced::ContentFit::Cover)
        .border_radius(CORNER)
        .opacity(there);
        let mut prefs = self.c.desktop_clock;
        // As it is out of the box: in the top bar, taking messages.
        (prefs.docked, prefs.notifications, prefs.dnd) = (true, true, false);
        let wall = chrono::Local::now();
        let top = (BAR_H - docked_height(BAR_H, 1.)) as f32 / 2. * scale;
        let place = |shown: El<'static>| {
            container(shown)
                .width(wide)
                .align_x(alignment::Horizontal::Center)
                .padding(pad(top, 0., 0., 0.))
        };
        let mut stage = Stack::new().push(desk);
        // Without "Activities": the pill with its buttons reaches it.
        stage = stage.push(container(top_bar("", None, there)).width(wide));
        // The light, round the shape on show.
        if let Some(on) = layers.last().filter(|_| there > 0.5) {
            let (w, h) = match on.doing {
                Doing::Day | Doing::Attendo => (270., 380.),
                Doing::Banner => (380., 50.),
                Doing::Music(_) | Doing::Buttons => (280., 20.),
                _ => (190., 20.),
            };
            let grown = on.moved.map_or(1., |m| ease_out(m.as_secs_f32() / 0.7));
            let (w, h) = (w * scale, (20. + (h - 20.) * grown) * scale);
            let level = lit(since) * there;
            let light = container(Space::new().width(w).height(h)).style(move |_: &Theme| {
                container::Style {
                    background: Some(rgba(INTRO_ACCENT, 0.5 * level).into()),
                    border: iced::border::rounded(h.min(48.) / 2.),
                    shadow: iced::Shadow {
                        color: rgba(INTRO_ACCENT, 0.75 * level),
                        offset: iced::Vector::ZERO,
                        blur_radius: 44.,
                    },
                    ..Default::default()
                }
            });
            stage = stage.push(place(light.into()));
        }
        for layer in layers.drain(..) {
            let scene = Scene {
                prefs,
                light: self.appearance() == ThemeMode::Light,
                accent: self.c.accent,
                clock: self.island_desk.clock,
                bar: BAR_H,
                doing: layer.doing,
                eyes: Default::default(),
                frost: self.island_desk.tour_frost.clone(),
            };
            // None while the painter reads its fonts: it comes a moment later.
            if let Some(picture) = island_picture(&scene, wall, layer.moved) {
                let shown = match &picture {
                    image::Handle::Rgba { width, .. } => image(picture.clone())
                        .width(*width as f32 * scale)
                        .opacity(layer.there * there),
                    _ => image(picture).opacity(layer.there * there),
                };
                stage = stage.push(place(shown.into()));
            }
        }
        container(stage)
            .width(wide)
            .height(tall)
            .clip(true)
            .style(move |_: &Theme| container::Style {
                border: iced::Border {
                    color: Color::from_rgba(1., 1., 1., 0.14 * there),
                    width: 1.,
                    radius: CORNER.into(),
                },
                ..Default::default()
            })
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_island_folds_before_it_becomes_something_else() {
        let script = beats(Step::Island);
        let at = |t| layers(&script, t).0;
        let plain = |doing| Layer {
            doing,
            moved: None,
            there: 1.,
        };
        assert_eq!(at(0.5), [plain(Doing::Nothing)]);
        // The banner grows, and is all there a second later.
        let grown = |t| at(t)[0].moved.unwrap();
        assert!(grown(1.2) < GROWS_FOR && grown(2.5) >= GROWS_FOR);
        // Before the music, it goes back into the pill.
        let folding = at(3.9);
        assert_eq!(folding[0].doing, Doing::Banner);
        assert!(folding[0].moved.unwrap() < GROWS_FOR);
        let both = at(4.25);
        assert_eq!(both.len(), 2);
        assert!((both[0].there + both[1].there - 1.).abs() < 1e-4);
        assert_eq!(at(4.8), [plain(Doing::Music(None))]);
        // The month grows out of the plain pill.
        assert_eq!(at(7.2)[1].doing, Doing::Nothing);
        assert_eq!(at(7.6)[0].doing, Doing::Day);
        // Again: from the month, to the banner.
        assert_eq!(at(11.1)[0].doing, Doing::Day);
        assert_eq!(at(12.5)[0].doing, Doing::Banner);
        // At any moment there is something to show, whole or fading.
        for i in 0..4000 {
            let there: f32 = at(i as f32 / 100.).iter().map(|l| l.there).sum();
            assert!((there - 1.).abs() < 1e-3, "{i}: {there}");
        }
    }

    #[test]
    fn a_step_without_an_end_stays_on_what_it_shows() {
        let script = beats(Step::NewAttendo);
        for t in [3., 60., 6000.] {
            assert_eq!(layers(&script, t).0[0].doing, Doing::Attendo);
        }
        assert!(lit(0.4) > lit(4.) && lit(4.) > 0.2);
    }
}
