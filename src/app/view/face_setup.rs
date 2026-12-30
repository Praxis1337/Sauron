//! Setting face unlock up, one thing at a time: what it is, the models it
//! needs, the person's face, and their folder password. Small dots say how
//! far along it is.

use super::super::{halo, App, FaceCheck, Msg, Setup};
use super::{
    modals::face::{centred, face_icons, face_title, over_light},
    widgets::*,
    El,
};
use crate::{
    icons::{icon, Icon},
    theme::{alpha, mix, pad, Btn, Colors},
};
use iced::{
    widget::{container, row, stack, Column, Row, Space},
    Alignment, Color, Length,
};
use sauron::vault;

/// The sheet's width and padding, and the height its dots take.
pub(super) const SETUP_WIDTH: f32 = 470.;
const EDGE: f32 = 22.;
const DOTS: f32 = 23.;
/// The room the icon has on the last two steps, and on the password's.
const ROOM: f32 = 200.;
const SMALL: f32 = 150.;

impl App {
    pub(super) fn face_setup(&self, k: Colors, step: Setup) -> El<'_> {
        // A step's page comes in as the one before it has gone; the first
        // comes with its sheet.
        let come = if step == Setup::Intro {
            1.
        } else {
            ease_out(since(self.opened, 0.45))
        };
        let page = k.faded(come);
        let (body, light, cy, height) = match step {
            Setup::Intro => {
                let light = halo::Face::still(halo::Kind::Looking, k);
                (self.setup_intro(page), (light, None), 60., 300.)
            }
            Setup::Download => {
                let share = self.model_share();
                let light = halo::Face::still(halo::Kind::Looking, k);
                let band = halo::Band::filled(share, RING, halo::warm());
                (
                    self.setup_download(page, share),
                    (light, Some(band)),
                    EDGE + DOTS + ROOM / 2.,
                    363.,
                )
            }
            Setup::Enroll => {
                let face = self
                    .face_now(page)
                    .unwrap_or(halo::Face::still(halo::Kind::Looking, page));
                (
                    self.setup_enroll(page, &face),
                    (face, self.scan_band()),
                    EDGE + DOTS + halo::SCAN_SIZE / 2.,
                    363.,
                )
            }
            Setup::Password if !self.has_encrypted_folders() => (
                self.setup_no_folders(page),
                (halo::Face::still(halo::Kind::Matched, k), None),
                EDGE + DOTS + SMALL / 2.,
                340.,
            ),
            Setup::Password => {
                let face = self
                    .face_now(page)
                    .unwrap_or(halo::Face::still(halo::Kind::Looking, page));
                (
                    self.setup_password(page, &face),
                    (face, None),
                    EDGE + DOTS + SMALL / 2.,
                    340.,
                )
            }
            Setup::Done => {
                let face = self.face_at(page, halo::Kind::Matched, self.opened, None);
                (
                    self.setup_done(page, &face),
                    (face, None),
                    EDGE + DOTS + ROOM / 2.,
                    363.,
                )
            }
        };
        let place = halo::Place {
            width: SETUP_WIDTH,
            height,
            cy,
            spread: if step == Setup::Password { 0.75 } else { 1. },
        };
        // Behind words, only a hint of it.
        let much = if step == Setup::Intro { 0.55 } else { 1. };
        let all = Column::new()
            .width(Length::Fill)
            .push(self.setup_dots(k, step))
            .push(body)
            .padding(pad(EDGE, 30., EDGE, 30.));
        let (face, band) = light;
        over_light(
            face.light(place, band.as_ref()),
            place,
            much * come.max(0.4),
            all,
        )
    }

    /// Four dots: done in clay, the current one long and lit, the rest grey.
    fn setup_dots<'a>(&self, k: Colors, step: Setup) -> El<'a> {
        let current = match step {
            Setup::Intro => 0,
            Setup::Download => 1,
            Setup::Enroll => 2,
            Setup::Password => 3,
            Setup::Done => 4,
        };
        let come = ease_out(since(self.opened, 0.4));
        let grey = alpha(k.text, 0.2);
        let lit = mix(k.accent, Color::WHITE, if k.dark { 0.25 } else { 0. });
        let mut dots = Row::new().spacing(7);
        for i in 0..4 {
            let (wide, ink, glow) = match i.cmp(&current) {
                std::cmp::Ordering::Less if i + 1 == current => (28. - 21. * come, k.accent, 0.),
                std::cmp::Ordering::Less => (7., k.accent, 0.),
                std::cmp::Ordering::Equal => (7. + 21. * come, mix(grey, lit, come), come),
                std::cmp::Ordering::Greater => (7., grey, 0.),
            };
            dots = dots.push(
                container(Space::new().width(wide).height(7)).style(move |_| container::Style {
                    background: Some(ink.into()),
                    border: iced::border::rounded(3.5),
                    shadow: iced::Shadow {
                        color: alpha(lit, 0.6 * glow),
                        offset: iced::Vector::ZERO,
                        blur_radius: 12.,
                    },
                    ..Default::default()
                }),
            );
        }
        container(dots).center_x(Length::Fill).height(DOTS).into()
    }

    /// How much of the models is here, 0 to 1.
    fn model_share(&self) -> f32 {
        match vault::face::download_progress(&self.p, self.face_engine()) {
            (_, 0) => 0.,
            (done, total) => (done as f32 / total as f32).min(1.),
        }
    }

    /// What face unlock is; the rest is a click away.
    fn setup_intro<'a>(&self, k: Colors) -> El<'a> {
        let fact = |glyph: Icon, heading: &str, text: &str| -> El<'a> {
            row![
                icon(glyph, 20).color(k.accent),
                Column::new()
                    .spacing(2)
                    .push(strong(heading, 13, k.text))
                    .push(label(text, 12, k.secondary))
                    .width(Length::Fill),
            ]
            .spacing(12)
            .into()
        };
        let mut body = Column::new()
            .spacing(14)
            .push(face_title(k, "Unlock with your face"))
            .push(Space::new().height(2))
            .push(fact(
                Icon::FaceId,
                "A profile, not a photo",
                "Numbers that describe your face, encrypted on this computer. Pictures are never saved.",
            ))
            .push(fact(
                Icon::Key,
                "Your password still works",
                "Sauron keeps it in its own locked keyring, tied to your face.",
            ))
            .push(fact(
                Icon::Lock,
                "Lock your screen when you leave",
                "Anyone in your open session could read that password. Run ft_lock when you get up.",
            ));
        if self.face_facts {
            let mb = vault::face::download_mb(&self.p, self.face_engine());
            let size = if mb > 0 {
                format!("about {mb} MB, downloaded once")
            } else {
                "already downloaded".into()
            };
            for text in [
                format!("The two face models come from InsightFace ({size}). They are shared for non-commercial use, and each must match a checksum built into Sauron."),
                "Your profile and password are tied together and to these folders: if either is replaced, face unlock refuses to open them.".into(),
                "Face unlock is a convenience, not extra security. Programs running as you can read the keyring too. After 5 failed checks in a row it waits for your password.".into(),
            ] {
                body = body.push(label(text, 12, k.secondary));
            }
        }
        body.push(
            row![
                quiet_link(
                    k,
                    if self.face_facts {
                        "Show less"
                    } else {
                        "Good to know"
                    },
                    Some(Msg::FaceFacts),
                ),
                fill_w(),
                self.setup_cancel(k),
                self.setup_next(k, "Continue", true),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .into()
    }

    fn setup_next<'a>(&self, k: Colors, name: &str, ready: bool) -> El<'a> {
        btn(
            k,
            Btn::Primary,
            None,
            name,
            (ready && !self.busy).then_some(Msg::SetupNext),
        )
        .into()
    }

    /// Leaves the setup, ending what the camera or the download is doing.
    fn setup_cancel<'a>(&self, k: Colors) -> El<'a> {
        let leave = if !self.busy {
            Some(Msg::Close)
        } else if self.face_can_stop() {
            Some(Msg::FaceStop)
        } else {
            None
        };
        btn(k, Btn::Push, None, "Cancel", leave).into()
    }

    fn setup_download<'a>(&self, k: Colors, share: f32) -> El<'a> {
        let failed = !self.busy && !self.error.is_empty();
        let ring = crate::layers::clean_canvas(
            iced::widget::canvas(halo::Circle {
                radius: RING,
                done: share,
                k,
            })
            .width(ROOM)
            .height(ROOM),
        );
        let number = container(serif(format!("{:.0}%", share * 100.), 44., k.text)).center(ROOM);
        let (title, detail) = if failed {
            ("Couldn't get the face models", self.error.as_str())
        } else {
            ("Getting the face models", "This happens once.")
        };
        // Cancel stays available while downloading: it stops the download
        // (what arrived is kept for next time).
        let stop = btn(
            k,
            Btn::Push,
            None,
            "Cancel",
            Some(if self.busy {
                Msg::CancelFaceDownload
            } else {
                Msg::Close
            }),
        );
        let mut buttons = row![stop].spacing(8);
        if failed {
            buttons = buttons.push(self.setup_next(k, "Try again", true));
        }
        page(stack![ring, number], title, detail, k, buttons)
    }

    fn setup_enroll<'a>(&self, k: Colors, face: &halo::Face) -> El<'a> {
        let mut body = Column::new().width(Length::Fill).align_x(Alignment::Center);
        let started = self.halo.is_some();
        let kind = face.kind;
        if started {
            body = body.push(self.scan_inside(face));
        } else {
            body = body
                .push(face_icons(face, halo::SCAN_SIZE, 1.))
                .push(face_title(k, "Show Sauron your face"))
                .push(Space::new().height(6))
                .push(centred(
                    "Look at the camera, then roll your head slowly. Glasses are fine.",
                    60,
                    13,
                    k.secondary,
                ));
            if !self.camera_on {
                body = body
                    .push(Space::new().height(12))
                    .push(self.camera_warning(k));
            }
        }
        let (start, next, again) = ("Start", "Continue", "Try again");
        let (name, msg) = if started && kind != halo::Kind::Failed {
            let done = kind == halo::Kind::Matched;
            (next, (done && !self.busy).then_some(Msg::SetupNext))
        } else {
            (
                if started { again } else { start },
                (!self.busy && self.camera_on).then_some(Msg::FaceEnroll),
            )
        };
        let primary = btn_steady(k, Btn::Primary, None, name, &[start, next, again], msg);
        body.push(Space::new().height(16))
            .push(row![self.setup_cancel(k), primary].spacing(8))
            .into()
    }

    fn setup_no_folders<'a>(&self, k: Colors) -> El<'a> {
        page(
            face_icons(&halo::Face::still(halo::Kind::Matched, k), SMALL, 1.),
            "Set up encrypted folders first",
            "Your face is saved. Face unlock opens encrypted folders, and none are set up yet. Set some up in Settings, then choose Face unlock › Manage… to turn it on.",
            k,
            row![btn(k, Btn::Primary, None, "Finish later", Some(Msg::Close))],
        )
    }

    fn setup_password<'a>(&self, k: Colors, face: &halo::Face) -> El<'a> {
        let failed = matches!(self.halo, Some((halo::Kind::Failed, ..)));
        let mut body = Column::new()
            .width(Length::Fill)
            .align_x(Alignment::Center)
            .push(face_icons(face, SMALL, 1.));
        if self.halo.is_some() {
            body = body.push(self.face_says(face, FaceCheck::Enable, 1.));
        } else {
            body = body
                .push(face_title(k, "Turn it on"))
                .push(Space::new().height(6))
                .push(centred(
                    "Type your folder password once. Sauron takes one quick look to be sure it's you.",
                    56,
                    13,
                    k.secondary,
                ));
            if !self.error.is_empty() {
                body =
                    body.push(Space::new().height(8))
                        .push(centred(&self.error, 60, 12, k.danger));
            }
            if !self.camera_on {
                body = body
                    .push(Space::new().height(12))
                    .push(self.camera_warning(k));
            }
        }
        if self.halo.is_none() || failed {
            body = body.push(Space::new().height(14)).push(self.secret(
                k,
                "Folder password",
                &self.pass,
                Msg::Pass,
            ));
        }
        let (first, again) = ("Turn on", "Try again");
        let turn_on = btn_steady(
            k,
            Btn::Primary,
            None,
            if failed { again } else { first },
            &[first, again],
            (!self.busy && self.camera_on).then_some(Msg::Confirm),
        );
        body.push(Space::new().height(16))
            .push(row![self.setup_cancel(k), turn_on].spacing(8))
            .into()
    }

    fn setup_done<'a>(&self, k: Colors, face: &halo::Face) -> El<'a> {
        page(
            face_icons(face, ROOM, 1.),
            "Face unlock is ready",
            "Next time, choose Use face and look at the camera. Your folder password still works too.",
            k,
            row![btn(k, Btn::Primary, None, "Done", Some(Msg::Close))],
        )
    }
}

/// The ring the download fills.
const RING: f32 = 66.;

/// A step made of a picture, a title, a line and its buttons.
fn page<'a>(
    picture: impl Into<El<'a>>,
    title: &str,
    detail: &str,
    k: Colors,
    buttons: Row<'a, Msg>,
) -> El<'a> {
    Column::new()
        .width(Length::Fill)
        .align_x(Alignment::Center)
        .push(picture)
        .push(face_title(k, title))
        .push(Space::new().height(6))
        .push(centred(detail, 60, 13, k.secondary))
        .push(Space::new().height(16))
        .push(buttons)
        .into()
}
