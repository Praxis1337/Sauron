use super::super::{halo, App, Msg, Setup};
use super::{widgets::*, El};
use crate::{
    icons::{icon, Icon},
    theme::{bar_paint, boxed, fill, Btn, Colors},
};
use iced::{
    alignment,
    widget::{container, progress_bar, row, Column, Row, Space},
    Alignment, Length,
};
use sauron::vault::{self};

impl App {
    pub(super) fn face_setup(&self, k: Colors, step: Setup) -> El<'_> {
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
                sheet_title(k, "Set up face unlock")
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
                            format!("Two public models from InsightFace (about {mb} MB) are downloaded once. Each must match a checksum built into Sauron. InsightFace shares them for non-commercial use.")
                        } else {
                            "Two public models from InsightFace, already downloaded and checked. InsightFace shares them for non-commercial use.".into()
                        },
                        Some(format!("{face_dir}/models")),
                    ))
                    .push(fact(
                        Icon::FaceId,
                        "Your face profile",
                        format!(
                            "Sets of {} numbers that describe your face from a few angles, not a photo. Kept encrypted in Sauron's own keyring with the password. While you enroll, your normal webcam shows you in a round mirror; camera pictures are never saved.",
                            sauron::face::Engine::NEWEST.width()
                        ),
                        None,
                    ))
                    .push(fact(
                        Icon::Key,
                        "Your folder password",
                        "Saved in Sauron's own keyring, which stays locked except for the moment Sauron reads it. Its key is kept in your login keyring. The password is tied to this exact face profile and these folders: if either is replaced, face unlock refuses to use it.".into(),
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
                    .push(sheet_title(k, "Downloading the face models"))
                    .push(para("From Sauron's mirror, or a pinned copy on Hugging Face if the mirror is unavailable. This happens once."))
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
                // Cancel stays available while downloading: it stops the
                // download (what arrived is kept for next time).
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
                body = body.push(
                    row![fill_w(), stop, next("Try again", !self.error.is_empty())].spacing(8),
                );
            }
            Setup::Enroll => {
                let matched = matches!(self.halo, Some((halo::Kind::Matched, ..)));
                if let Some(ring) = self.halo_block(k) {
                    body = body.push(ring);
                } else {
                    body = body
                        .push(sheet_title(k, "Enroll your face"))
                        .push(para("Sit in front of the screen and look straight at the infrared camera. Then slowly roll your head around, as if drawing a circle with your nose, until the ring is complete. Glasses are fine."));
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
                    .push(sheet_title(k, "Set up encrypted folders first"))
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
                        .push(sheet_title(k, "Turn on face unlock"))
                        .push(para("Enter your folder password. Sauron checks it, takes one quick look to confirm it's you, then saves it in your keyring."));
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
                let ring = crate::layers::clean_canvas(
                    iced::widget::canvas(halo::Halo {
                        kind: halo::Kind::Matched,
                        t: self.t(),
                        since: if self.calm() {
                            10.
                        } else {
                            self.opened.elapsed().as_secs_f32()
                        },
                        k,
                    })
                    .width(halo::SIZE)
                    .height(halo::SIZE),
                );
                body = body
                    .push(container(ring).width(Length::Fill).align_x(iced::alignment::Horizontal::Center))
                    .push(
                        strong("Face unlock is ready", 15, k.text)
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
}
