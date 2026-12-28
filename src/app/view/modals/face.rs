//! The face check pieces that popups share: the face icon over its light
//! with what to say under it, the unlock sheet made of only that, the
//! guided enrollment mirror, and the camera-off warning.

use super::super::super::{glass, halo, App, FaceCheck, Modal, Msg};
use super::super::{widgets::*, El, BAR};
use crate::{
    icons::{icon, Icon},
    theme::{alpha, boxed, fill, pad, Btn, Colors},
};
use iced::{
    alignment,
    widget::{container, image, row, stack, Column, Space, Stack},
    Alignment, Color, Length,
};
use sauron::vault;
use std::time::Instant;

/// The face unlock sheet: its width, its padding and the room its icon has.
pub(in crate::app::view) const FACE_WIDTH: f32 = 440.;
const EDGE: f32 = 22.;
const ROOM: f32 = 200.;
/// How far down the sheet its light reaches.
const LIT: f32 = 340.;

/// Lines centred under one another. (iced only centres single lines, so
/// longer text is wrapped here.)
pub(in crate::app::view) fn centred<'a>(text: &str, wide: usize, size: u16, ink: Color) -> El<'a> {
    let mut lines = Column::new().spacing(3).width(Length::Fill);
    for line in crate::popup::wrap(text, wide) {
        lines = lines.push(
            label(line, size, ink)
                .width(Length::Fill)
                .align_x(alignment::Horizontal::Center),
        );
    }
    lines.into()
}

/// A face sheet's title: the serif, centred.
pub(in crate::app::view) fn face_title<'a>(k: Colors, s: &str) -> El<'a> {
    serif(s, 25., k.text)
        .width(Length::Fill)
        .align_x(alignment::Horizontal::Center)
        .into()
}

/// The line under a face check's title, with room for two so the sheet
/// keeps its height as the words change.
fn detail<'a>(k: Colors, text: &str) -> El<'a> {
    row![Space::new().height(38), centred(text, 56, 13, k.secondary)].into()
}

/// `body` over a light the width of its sheet.
pub(in crate::app::view) fn over_light<'a>(
    light: image::Handle,
    place: halo::Place,
    opacity: f32,
    body: impl Into<El<'a>>,
) -> El<'a> {
    let light = image(light)
        .width(place.width)
        .height(place.height)
        .content_fit(iced::ContentFit::Fill)
        .opacity(opacity);
    Stack::new()
        .push(body)
        .push_under(container(light).center_x(Length::Fill))
        .into()
}

/// The face check's icons as they are now, in a row this high.
pub(in crate::app::view) fn face_icons<'a>(face: &halo::Face, height: f32, left: f32) -> El<'a> {
    let mut all = Stack::new().width(Length::Fill).height(height);
    for g in face.glyphs() {
        all = all.push(
            container(
                image(halo::icon(g.glyph, g.blur, face.k.dark))
                    .width(halo::BOX)
                    // Cut, not squeezed, where a sheet gives it less room:
                    // only its empty edge goes.
                    .height(halo::BOX.min(height))
                    .content_fit(iced::ContentFit::Cover)
                    .opacity(g.opacity * left),
            )
            .center(Length::Fill),
        );
    }
    all.into()
}

impl App {
    /// The face check as it shows now.
    pub(in crate::app::view) fn face_now(&self, k: Colors) -> Option<halo::Face> {
        let (kind, since, _) = self.halo?;
        Some(self.face_at(k, kind, since, self.halo_from))
    }

    pub(in crate::app::view) fn face_at(
        &self,
        k: Colors,
        kind: halo::Kind,
        since: Instant,
        from: Option<(halo::Kind, f32)>,
    ) -> halo::Face {
        halo::Face {
            kind,
            since: since.elapsed().as_secs_f32(),
            from,
            t: self.t(),
            calm: self.calm(),
            k,
        }
    }

    /// What a face check says in this state: a title and a line under it.
    pub(in crate::app) fn face_words(
        &self,
        kind: halo::Kind,
        purpose: FaceCheck,
    ) -> (&'static str, String) {
        // One item opened on its own is named.
        let item = match (&self.face_done, &self.unlock_only) {
            // What this check opened, not what's opening next.
            (Some(leaving), _) => leaving.item.as_ref(),
            (None, only) => only.as_ref().map(|(name, _)| name),
        }
        .map(|name| truncate_tail(name, 28));
        match kind {
            halo::Kind::Looking => (
                "Look at the camera",
                if self.error.starts_with("Downloading") {
                    self.error.clone()
                } else {
                    match purpose {
                        FaceCheck::Unlock => match item {
                            Some(name) => format!("Opens {name} only. Hold still."),
                            None => "Keep your face in view and hold still.".into(),
                        },
                        FaceCheck::Enroll => "Look straight at it and hold still.".into(),
                        FaceCheck::Enable => "One quick look to be sure it's you.".into(),
                    }
                },
            ),
            halo::Kind::Hidden => (
                "Sauron can't see you",
                "Open your camera's cover, or pop it up. Sauron carries on by itself.".into(),
            ),
            halo::Kind::Matched => match purpose {
                FaceCheck::Unlock => (
                    "It's you",
                    match item {
                        Some(name) => format!("Opening {name}."),
                        None => "Opening your folders.".into(),
                    },
                ),
                FaceCheck::Enroll => (
                    "Your face is saved",
                    "Next, turn it on with your folder password.".into(),
                ),
                FaceCheck::Enable => ("It's you", "Saving your folder password.".into()),
            },
            halo::Kind::Failed => {
                // Recognised, and something else went wrong after that.
                let opened = matches!(self.halo_from, Some((halo::Kind::Matched, _)));
                let title = match purpose {
                    FaceCheck::Unlock if opened && item.is_some() => "Couldn't open it",
                    FaceCheck::Unlock if opened => "Couldn't open your folders",
                    FaceCheck::Unlock => "Face unlock didn't work",
                    FaceCheck::Enroll => "Couldn't save your face",
                    FaceCheck::Enable => "Face unlock isn't on yet",
                };
                let detail = if self.face_paused() {
                    vault::face::PAUSED.into()
                } else if self.error == vault::face::NO_MATCH {
                    match purpose {
                        FaceCheck::Unlock => "Try again, or type your password.",
                        _ => "That didn't look like the face you saved. Try again.",
                    }
                    .into()
                } else {
                    self.error.clone()
                };
                (title, detail)
            }
        }
    }

    /// Too many failed checks: only the folder password helps now.
    pub(in crate::app) fn face_paused(&self) -> bool {
        self.error.ends_with(vault::face::PAUSED)
    }

    /// The words of `face`, coming in as its sign does.
    pub(in crate::app::view) fn face_says<'a>(
        &self,
        face: &halo::Face,
        purpose: FaceCheck,
        left: f32,
    ) -> El<'a> {
        let (kind, come) = face.says();
        let (title, line) = self.face_words(kind, purpose);
        let k = face.k.faded(come * left);
        Column::new()
            .spacing(6)
            .width(Length::Fill)
            .push(face_title(k, title))
            .push(detail(k, &line))
            .into()
    }

    /// The face check with its words, among a form's other rows, while one
    /// runs or has just finished.
    pub(in crate::app::view) fn halo_block<'a>(&self, k: Colors) -> Option<El<'a>> {
        let (_, _, purpose) = self.halo?;
        let face = self.face_now(k)?;
        if purpose == FaceCheck::Enroll {
            return Some(self.scan_block(&face));
        }
        let place = halo::Place {
            width: 416.,
            height: 150.,
            cy: 75.,
            spread: 0.5,
        };
        Some(
            Column::new()
                .spacing(4)
                .width(Length::Fill)
                .push(over_light(
                    face.light(place, None),
                    place,
                    1.,
                    face_icons(&face, 150., 1.),
                ))
                .push(self.face_says(&face, purpose, 1.))
                .into(),
        )
    }

    /// Whether the unlock sheet is only the face check: while it runs, and
    /// while it says why it failed (unless the form has more to offer).
    pub(in crate::app) fn face_alone(&self, m: &Modal) -> bool {
        let unlocking = matches!(m, Modal::Pass(mode) if mode.decrypting());
        if !unlocking || !self.face_enrolled || self.phone.is_some() {
            return false;
        }
        match self.halo {
            Some((halo::Kind::Failed, _, FaceCheck::Unlock)) => {
                !self.busy
                    && self.error != vault::face::PASSWORD_NOT_SAVED
                    && vault::occupied_path(&self.error).is_none()
            }
            Some((_, _, FaceCheck::Unlock)) => self.busy,
            _ => false,
        }
    }

    /// The unlock sheet while the camera looks: the face, what to do, and
    /// the way back to the password.
    pub(super) fn face_sheet<'a>(&self, k: Colors) -> El<'a> {
        let Some(face) = self.face_now(k) else {
            return Space::new().into();
        };
        let mut buttons = row![].spacing(8);
        match face.says().0 {
            halo::Kind::Matched => (),
            halo::Kind::Failed => {
                buttons = buttons.push(btn(
                    k,
                    Btn::Push,
                    None,
                    "Use password",
                    Some(Msg::FaceUsePassword),
                ));
                if !self.face_paused() {
                    buttons = buttons.push(btn(
                        k,
                        Btn::Primary,
                        None,
                        "Try again",
                        self.camera_on.then_some(Msg::FaceUnlock),
                    ));
                }
            }
            _ => {
                buttons = buttons.push(btn(
                    k,
                    Btn::Push,
                    None,
                    "Use password",
                    // Too late once the folders are opening.
                    (face.kind != halo::Kind::Matched).then_some(Msg::FaceUsePassword),
                ));
            }
        }
        self.face_card(&face, FaceCheck::Unlock, 1., buttons.into())
    }

    /// The face unlock sheet's inside, `left` of it still there.
    fn face_card<'a>(
        &self,
        face: &halo::Face,
        purpose: FaceCheck,
        left: f32,
        buttons: El<'a>,
    ) -> El<'a> {
        let place = halo::Place {
            width: FACE_WIDTH,
            height: LIT,
            cy: EDGE + ROOM / 2.,
            spread: 1.,
        };
        let body = Column::new()
            .width(Length::Fill)
            .align_x(Alignment::Center)
            .push(face_icons(face, ROOM, left))
            // Leaving, the words go first: the page shows through them.
            .push(self.face_says(face, purpose, left.powi(4)))
            // Kept as high without its buttons, so the sheet doesn't jump.
            .push(
                container(buttons)
                    .height(48)
                    .align_y(alignment::Vertical::Bottom),
            )
            .padding(pad(EDGE, 30., EDGE, 30.));
        over_light(face.light(place, None), place, left, body)
    }

    /// The unlock sheet on its way out, once the face check has opened the
    /// folders: it fades as the page behind it comes back into focus. A
    /// click sends it off at once.
    pub(in crate::app::view) fn face_leaving(&self, k: Colors, leaving: &halo::Leaving) -> El<'_> {
        let left = leaving.left(Instant::now());
        let face = self.face_at(k.faded(left), halo::Kind::Matched, leaving.at, leaving.from);
        let panel = container(glass::float(
            k.faded(left),
            20.,
            None,
            self.backdrop.image.is_some(),
            self.face_card(&face, FaceCheck::Unlock, left, Space::new().into()),
        ))
        .max_width(FACE_WIDTH);
        let mut layers = Stack::new().width(Length::Fill).height(Length::Fill);
        if let Some(page) = self.backdrop_image(left) {
            layers = layers.push(page);
        }
        let tint = if self.backdrop.image.is_some() {
            0.3
        } else {
            0.35
        };
        layers = layers.push(
            container(panel)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(alignment::Horizontal::Center)
                .padding(pad(BAR + 24. - 10. * (1. - left), 20., 20., 20.))
                .style(fill(alpha(Color::BLACK, tint * left), 0.)),
        );
        iced::widget::opaque(iced::widget::mouse_area(layers).on_press(Msg::Close))
    }

    /// The guided enrollment: the round camera mirror inside its band of
    /// light, with what to do next underneath. The light is the sheet's, or
    /// its own where the sheet has none (see `face_setup`).
    pub(in crate::app::view) fn scan_block<'a>(&self, face: &halo::Face) -> El<'a> {
        let place = halo::Place {
            width: 416.,
            height: 280.,
            cy: 140.,
            spread: 0.8,
        };
        let light = face.light(place, self.scan_band().as_ref());
        over_light(
            light,
            place,
            1.,
            container(self.scan_inside(face)).padding(pad(22., 0., 0., 0.)),
        )
    }

    /// The band of light round the mirror now.
    pub(in crate::app::view) fn scan_band(&self) -> Option<halo::Band> {
        match (self.halo, &self.scan) {
            (Some((halo::Kind::Matched, _, FaceCheck::Enroll)), _) => Some(halo::whole_band()),
            (Some((_, _, FaceCheck::Enroll)), Some(scan)) => {
                Some(scan.band(Instant::now(), self.calm()))
            }
            _ => None,
        }
    }

    /// The mirror (or the face icon, before the camera shows and once it's
    /// done) and the words, without the light behind them.
    pub(in crate::app::view) fn scan_inside<'a>(&self, face: &halo::Face) -> El<'a> {
        let k = face.k;
        let looking = face.kind == halo::Kind::Looking;
        let scan = self.scan.as_ref().filter(|_| looking);
        let Some((scan, picture)) = scan.and_then(|s| Some((s, s.image.clone()?))) else {
            return Column::new()
                .width(Length::Fill)
                .push(face_icons(face, halo::SCAN_SIZE, 1.))
                .push(self.face_says(face, FaceCheck::Enroll, 1.))
                .into();
        };
        let circle = crate::layers::clean_canvas(
            iced::widget::canvas(halo::Circle {
                radius: halo::MIRROR / 2. + 1.,
                // Looking straight ahead fills it; then the light takes over.
                done: if scan.progress.straight < 1. {
                    scan.progress.straight
                } else {
                    0.
                },
                k,
            })
            .width(halo::SCAN_SIZE)
            .height(halo::SCAN_SIZE),
        );
        let mirror = container(image(picture).width(halo::MIRROR).height(halo::MIRROR))
            .center(halo::SCAN_SIZE);
        let progress = &scan.progress;
        let (title, line) = if progress.straight < 1. {
            (
                "Look at the camera",
                "Then roll your head slowly, as if drawing a circle with your nose.",
            )
        } else {
            (
                "Keep rolling",
                progress
                    .hint
                    .unwrap_or("The light fills in where Sauron has seen you."),
            )
        };
        Column::new()
            .width(Length::Fill)
            .align_x(Alignment::Center)
            .push(stack![mirror, circle])
            .push(
                Column::new()
                    .spacing(6)
                    .push(face_title(k, title))
                    .push(detail(k, line)),
            )
            .into()
    }

    /// Shown in face sheets while the infrared camera is switched off.
    pub(in crate::app::view) fn camera_warning<'a>(&self, k: Colors) -> El<'a> {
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
}
