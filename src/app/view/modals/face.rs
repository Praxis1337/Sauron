//! The face check pieces that popups share: the Halo ring with its words,
//! the guided enrollment mirror, and the camera-off warning.

use super::super::super::{halo, App, FaceCheck};
use super::super::{widgets::*, El};
use crate::{
    icons::{icon, Icon},
    theme::{alpha, boxed, pad, Colors},
};
use iced::{
    alignment,
    widget::{container, row, Column},
    Alignment, Color, Length,
};
use sauron::vault;

impl App {
    /// The Halo ring with its status line, title and explanation, while a
    /// face check runs or has just finished.
    pub(in crate::app::view) fn halo_block<'a>(&self, k: Colors) -> Option<El<'a>> {
        let (kind, since, purpose) = self.halo?;
        if let (halo::Kind::Looking, FaceCheck::Enroll, Some(scan)) =
            (kind, purpose, self.scan.as_ref())
        {
            if let Some(image) = scan.image.clone() {
                return Some(self.scan_block(k, scan, image));
            }
        }
        let ring = crate::layers::clean_canvas(
            // Reduce motion stills the ring, but the Looking sweep says the
            // camera is busy, so it keeps turning.
            iced::widget::canvas(halo::Halo {
                kind,
                t: if self.calm() && kind != halo::Kind::Looking {
                    0.
                } else {
                    self.t()
                },
                since: if self.calm() {
                    10.
                } else {
                    since.elapsed().as_secs_f32()
                },
                k,
            })
            .width(halo::SIZE)
            .height(halo::SIZE),
        );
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
                            "Look straight at the camera and hold still while Sauron learns your face."
                        }
                        FaceCheck::Enable => "One quick look to confirm it's you.",
                    }
                    .into()
                },
            ),
            halo::Kind::Hidden => (
                Some(("Waiting for your camera", k.warning)),
                "Sauron can't see you",
                "If your camera is hidden, pop it up or open its cover. Sauron carries on by itself.".into(),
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
                strong(line, 15, k.text)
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

    /// The guided enrollment: the round camera mirror inside its tick ring,
    /// with what to do next underneath.
    fn scan_block<'a>(
        &self,
        k: Colors,
        scan: &halo::Scan,
        image: iced::widget::image::Handle,
    ) -> El<'a> {
        let ring = crate::layers::clean_canvas(
            // Reduce motion: lit ticks are full length at once.
            iced::widget::canvas(scan.ring(
                if self.calm() {
                    std::time::Instant::now() + std::time::Duration::from_secs(1)
                } else {
                    std::time::Instant::now()
                },
                k,
            ))
            .width(halo::SCAN_SIZE)
            .height(halo::SCAN_SIZE),
        );
        let mirror = container(
            iced::widget::image(image)
                .width(halo::MIRROR)
                .height(halo::MIRROR),
        )
        .width(halo::SCAN_SIZE)
        .height(halo::SCAN_SIZE)
        .align_x(alignment::Horizontal::Center)
        .align_y(alignment::Vertical::Center);
        let progress = &scan.progress;
        let (title, detail) = if progress.straight < 1. {
            (
                "Look straight at the camera",
                "Keep your face inside the circle and hold still.",
            )
        } else {
            (
                "Move your head slowly to complete the circle",
                progress
                    .hint
                    .unwrap_or("Roll your head around, as if drawing a circle with your nose."),
            )
        };
        let mut block = Column::new()
            .spacing(6)
            .align_x(Alignment::Center)
            .width(Length::Fill)
            .push(iced::widget::stack![mirror, ring]);
        for line in crate::popup::wrap(title, 40) {
            block = block.push(
                strong(line, 15, k.text)
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
            );
        }
        for line in crate::popup::wrap(detail, 58) {
            block = block.push(
                label(line, 12, k.secondary)
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
            );
        }
        container(block).padding(pad(4., 0., 8., 0.)).into()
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
