#![allow(unused_imports)]
use super::super::{
    glass, halo, qr, story, App, FaceCheck, Guide, Modal, Msg, PhoneFill, PhoneRun, PhoneStep,
    Setup, Switch, UnlockHow, VaultPick,
};
use super::{
    widgets::*, Detector, El, BAR, INSPECTOR, INSPECTOR_NARROW, MAX_CONTENT, SETTINGS_NAV, SIDEBAR,
    SIDEBAR_COMPACT,
};
use crate::{
    icons::{icon, Icon},
    layers::Layers,
    theme::{
        alpha, bar_paint, boxed, button_paint, entry_paint, fill, pad, rail, rgb, ui_font, Btn,
        Colors,
    },
};
use beaucold::{
    cli::Tab,
    config::{SecurityPreset, ThemeMode},
    vault::{self, Mode},
};
use iced::{
    alignment,
    font::Weight,
    mouse,
    widget::{
        button, canvas, column, container, image, mouse_area, progress_bar, row, scrollable, text,
        text_input, Column, Row, Space,
    },
    Alignment, Color, Element, Length, Point, Rectangle, Renderer, Theme,
};
use std::{path::Path, path::PathBuf, time::Instant};

impl App {
    pub(super) fn face_setup(&self, k: Colors, step: Setup) -> El<'_> {
        let title = |s: &str| strong(s, 17, k.text);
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
                title("Set up face unlock")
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
                            format!("Two public models from OpenCV (about {mb} MB) are downloaded once. Each must match a checksum built into BeauCold.")
                        } else {
                            "Two public models from OpenCV, already downloaded and checked.".into()
                        },
                        Some(format!("{face_dir}/models")),
                    ))
                    .push(fact(
                        Icon::FaceId,
                        "Your face profile",
                        "128 numbers that describe your face, not a photo. Kept encrypted in BeauCold's own keyring with the password. Camera pictures are never saved.".into(),
                        None,
                    ))
                    .push(fact(
                        Icon::Key,
                        "Your folder password",
                        "Saved in BeauCold's own keyring, which stays locked except for the moment BeauCold reads it. Its key is kept in your login keyring. The password is tied to this exact face profile and these folders: if either is replaced, face unlock refuses to use it.".into(),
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
                    .push(title("Downloading the face models"))
                    .push(para("From BeauCold's mirror, or OpenCV's model zoo if the mirror is unavailable. This happens once."))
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
                body = body.push(actions(next("Try again", !self.error.is_empty())));
            }
            Setup::Enroll => {
                let matched = matches!(self.halo, Some((halo::Kind::Matched, ..)));
                if let Some(ring) = self.halo_block(k) {
                    body = body.push(ring);
                } else {
                    body = body
                        .push(title("Enroll your face"))
                        .push(para("Sit in front of the screen, look straight at the infrared camera and hold still for a few seconds. Good light helps; glasses are fine."));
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
                    .push(title("Set up encrypted folders first"))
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
                        .push(title("Turn on face unlock"))
                        .push(para("Enter your folder password. BeauCold checks it, takes one quick look to confirm it's you, then saves it in your keyring."));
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
                        since: self.opened.elapsed().as_secs_f32(),
                        k,
                    })
                    .width(halo::SIZE)
                    .height(halo::SIZE),
                );
                body = body
                    .push(container(ring).width(Length::Fill).align_x(iced::alignment::Horizontal::Center))
                    .push(
                        strong("Face unlock is ready", 16, k.text)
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
