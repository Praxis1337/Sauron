use super::super::{qr, story, App, Modal, Msg, PhoneRun, PhoneStep};
use super::{widgets::*, El};
use crate::{
    icons::{icon, Icon},
    theme::{boxed, fill, Btn, Colors},
};
use iced::{
    widget::{column, container, row, Column, Row, Space},
    Alignment, Color, Length,
};

impl App {
    /// iOS-style header + 5-segment progress track for the phone passkey menu.
    pub(super) fn phone_header<'a>(
        &self,
        k: Colors,
        title_text: &str,
        step_index: Option<usize>,
    ) -> El<'a> {
        let badge = container(icon(Icon::Key, 14).color(k.accent))
            .width(26)
            .height(26)
            .align_x(iced::alignment::Horizontal::Center)
            .align_y(iced::alignment::Vertical::Center)
            .style(fill(k.tint(k.accent), 8.));
        let mut head = row![badge, strong(title_text, 15, k.text), fill_w()]
            .spacing(8)
            .align_y(Alignment::Center);
        if let Some(idx) = step_index {
            head = head.push(label(format!("Step {} of 5", idx + 1), 12, k.tertiary));
        }
        let mut col = Column::new().spacing(10).push(head);
        if let Some(idx) = step_index {
            let mut segs = Row::new().spacing(6);
            for i in 0..5 {
                let color = if i < idx {
                    k.success
                } else if i == idx {
                    if idx == 4 {
                        k.success
                    } else {
                        k.accent
                    }
                } else {
                    k.separator
                };
                segs = segs.push(
                    container(Space::new().width(Length::Fill).height(4))
                        .width(Length::FillPortion(1))
                        .style(fill(color, 2.)),
                );
            }
            col = col.push(segs);
        }
        col.into()
    }

    /// Soft iOS tinted squircle icon badge + bold title + explanation line.
    pub(super) fn phone_fact<'a>(
        &self,
        k: Colors,
        glyph: Icon,
        color: Color,
        heading: &str,
        text: &str,
    ) -> El<'a> {
        let badge = container(icon(glyph, 16).color(color))
            .width(30)
            .height(30)
            .align_x(iced::alignment::Horizontal::Center)
            .align_y(iced::alignment::Vertical::Center)
            .style(fill(k.tint(color), 8.));
        row![
            badge,
            column![strong(heading, 13, k.text), label(text, 12, k.secondary)]
                .spacing(2)
                .width(Length::Fill),
        ]
        .spacing(10)
        .align_y(Alignment::Start)
        .into()
    }

    /// Framed iOS story stage for phone passkey scenes.
    pub(super) fn phone_stage<'a>(&self, k: Colors, scene: story::Scene) -> El<'a> {
        container(crate::layers::clean_canvas(
            iced::widget::canvas(story::Story {
                scene,
                // Reduce motion: one still picture, unless it means "busy".
                t: match scene.still() {
                    Some(still) if self.calm() => still,
                    _ => self.t(),
                },
                k,
            })
            .width(Length::Fill)
            .height(story::HEIGHT),
        ))
        .style(boxed(k.window, k.separator, 0.5, 14.))
        .into()
    }

    /// Guided iOS-style Phone Passkey Unlock menu: explains how the passkey
    /// protects the folder password and connects over QR + Bluetooth before
    /// verifying the password and pairing the phone.
    pub(super) fn phone_setup(&self, k: Colors, step: PhoneStep) -> El<'_> {
        let idx = match step {
            PhoneStep::Security => 0,
            PhoneStep::HowItWorks => 1,
            PhoneStep::Password => 2,
            PhoneStep::Done => 4,
        };
        let mut body =
            Column::new()
                .spacing(12)
                .push(self.phone_header(k, "Phone Passkey Unlock", Some(idx)));

        match step {
            PhoneStep::Security => {
                body = body
                    .push(self.phone_stage(k, story::Scene::PhoneSecurity))
                    .push(self.phone_fact(
                        k,
                        Icon::ShieldLock,
                        k.accent,
                        "Nothing usable stays on this computer",
                        "Your folder password is sealed with AES-256-GCM under a key only your phone produces, so nothing on this computer can open your folders without it.",
                    ))
                    .push(self.phone_fact(
                        k,
                        Icon::Verified,
                        k.success,
                        "Requires your fingerprint, face or screen lock",
                        "Your phone saves a Sauron passkey and releases its secret only after you approve on the phone itself.",
                    ))
                    .push(self.phone_fact(
                        k,
                        Icon::Key,
                        k.warning,
                        "Your folder password always keeps working",
                        "Works with recent Android phones and iPhones with iOS 18 or later. Changing your folder password resets phone unlock until you pair again.",
                    ));
            }
            PhoneStep::HowItWorks => {
                body = body
                    .push(self.phone_stage(k, story::Scene::PhoneConnect))
                    .push(self.phone_fact(
                        k,
                        Icon::Desktop,
                        k.accent,
                        "1. Scan the QR code with your camera",
                        "Point your phone's camera at the code Sauron shows and tap the passkey prompt.",
                    ))
                    .push(self.phone_fact(
                        k,
                        Icon::Radar,
                        k.success,
                        "2. Bluetooth checks your phone is nearby",
                        "Keep Bluetooth on and stay near this computer: they confirm physical proximity, then talk over an end-to-end encrypted tunnel.",
                    ))
                    .push(self.phone_fact(
                        k,
                        Icon::Headset,
                        k.warning,
                        "Tip: Bluetooth headphones",
                        "Music playing on Bluetooth headphones connected to this computer keeps its Bluetooth busy, so it barely hears your phone. Pause or disconnect them if connecting feels slow.",
                    ));
            }
            PhoneStep::Password => {
                body = body.push(self.phone_stage(k, story::Scene::PhonePassword));
                if !self.has_encrypted_folders() {
                    body = body
                        .push(self.phone_fact(
                            k,
                            Icon::AlertTriangle,
                            k.warning,
                            "Set up encrypted folders first",
                            "Phone unlock opens your encrypted folders, and none are set up yet. Encrypt a folder in the Vault tab, then come back here.",
                        ));
                } else {
                    body = body
                        .push(label(
                            "Enter your current folder password. Sauron checks it against every encrypted folder, then asks your phone for the key that seals it.",
                            12,
                            k.secondary,
                        ))
                        .push(self.secret(k, "Current folder password", &self.pass, Msg::Pass));
                    if !self.error.is_empty() {
                        body = body.push(label(&self.error, 12, k.danger));
                    }
                }
            }
            PhoneStep::Done => {
                body = body
                    .push(self.phone_stage(k, story::Scene::PhoneDone))
                    .push(self.phone_fact(
                        k,
                        Icon::Key,
                        k.success,
                        "Tap \"Use phone\" on any password prompt",
                        "Unlocking folders, opening protected browsers, or changing settings now offers a Use phone button next to the password field.",
                    ))
                    .push(self.phone_fact(
                        k,
                        Icon::ShieldLock,
                        k.accent,
                        "Saved as \"Sauron\" on your phone",
                        "If you ever turn phone unlock off in Settings, delete the Sauron passkey from your phone's passwords too.",
                    ));
            }
        }
        body.into()
    }

    /// The setup's buttons, kept in view under it.
    pub(super) fn phone_setup_foot(&self, k: Colors, step: PhoneStep) -> El<'_> {
        let idle = !self.busy;
        let next = |back| self.buttons(k, back, ("Continue", Btn::Primary, Msg::PhoneStepNext));
        match step {
            PhoneStep::Security => next(("Cancel", Msg::Close)),
            PhoneStep::HowItWorks => next(("Back", Msg::PhoneStepBack)),
            PhoneStep::Password if !self.has_encrypted_folders() => row![
                fill_w(),
                btn(
                    k,
                    Btn::Push,
                    None,
                    "Back",
                    idle.then_some(Msg::PhoneStepBack)
                ),
                btn(k, Btn::Primary, None, "Done", idle.then_some(Msg::Close)),
            ]
            .spacing(8)
            .into(),
            PhoneStep::Password => {
                let (pair, saving, checking) = ("Pair phone", "Saving…", "Checking…");
                let name = match (self.busy, self.pass.is_empty()) {
                    (true, true) => saving,
                    (true, false) => checking,
                    (false, _) => pair,
                };
                let sent = self.password_sent().then_some(Msg::Confirm);
                row![
                    fill_w(),
                    btn(
                        k,
                        Btn::Push,
                        None,
                        "Back",
                        idle.then_some(Msg::PhoneStepBack)
                    ),
                    btn_steady(k, Btn::Primary, None, name, &[pair, saving, checking], sent),
                ]
                .spacing(8)
                .into()
            }
            PhoneStep::Done => row![
                fill_w(),
                btn(k, Btn::Primary, None, "Done", Some(Msg::Close)),
            ]
            .into(),
        }
    }

    /// Waiting for the phone: animated QR viewfinder while scanning, then
    /// Bluetooth proximity radar and phone approval ring as the handshake moves on.
    pub(super) fn phone_panel<'a>(&self, k: Colors, run: &PhoneRun) -> El<'a> {
        use sauron::phone::Stage;
        let in_setup = matches!(self.modal, Some(Modal::PhoneSetup(_)));
        let header = if in_setup {
            self.phone_header(k, "Phone Passkey Unlock", Some(3))
        } else {
            let header = self.phone_header(k, "Use your phone", None);
            if self.phone_may_answer() {
                header
            } else {
                // It only fills the password in: nothing is deleted, or
                // turned on, by an approval alone.
                column![
                    header,
                    label(
                        "Scan the code and approve. Then you still press the button here yourself.",
                        13,
                        k.secondary
                    ),
                ]
                .spacing(6)
                .into()
            }
        };
        let stage: El<'a> = match run.stage {
            Stage::Qr => match &run.qr {
                Some((width, modules)) => container(crate::layers::clean_canvas(
                    iced::widget::canvas(qr::Qr {
                        width: *width,
                        modules: modules.clone(),
                        t: if self.calm() { 0. } else { self.t() },
                        k,
                    })
                    .width(236)
                    .height(236),
                ))
                .width(Length::Fill)
                .padding([8, 0])
                .align_x(iced::alignment::Horizontal::Center)
                .style(boxed(k.window, k.separator, 0.5, 14.))
                .into(),
                None => self.phone_stage(k, story::Scene::PhoneConnecting),
            },
            Stage::Preparing | Stage::Connecting => {
                self.phone_stage(k, story::Scene::PhoneConnecting)
            }
            Stage::Approve => self.phone_stage(k, story::Scene::PhoneApprove),
            Stage::Error => container(
                column![
                    icon(Icon::AlertTriangle, 32).color(k.danger),
                    strong("Couldn't reach your phone", 14, k.text),
                ]
                .spacing(8)
                .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .height(story::HEIGHT)
            .align_x(iced::alignment::Horizontal::Center)
            .align_y(iced::alignment::Vertical::Center)
            .style(boxed(k.window, k.separator, 0.5, 14.))
            .into(),
        };
        let status_card = container(
            column![
                strong(&run.status, 13, k.text),
                label(
                    "Slow, or stuck on \"Connecting\"? Pause music on Bluetooth headphones connected to this computer, or disconnect them: they keep its Bluetooth busy, so it barely hears your phone.",
                    12,
                    k.secondary,
                ),
            ]
            .spacing(4),
        )
        .width(Length::Fill)
        .padding([10, 12])
        .style(boxed(k.window, k.separator, 0.5, 10.));
        column![
            header,
            stage,
            status_card,
            row![
                fill_w(),
                btn(k, Btn::Push, None, "Cancel", Some(Msg::PhoneCancel)),
            ],
        ]
        .spacing(12)
        .into()
    }
}
