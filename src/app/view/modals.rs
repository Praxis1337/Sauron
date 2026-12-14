use super::super::{
    glass, halo, story, App, FaceCheck, LogTimeStep, Modal, Msg, PhoneFill, VaultPick,
};
use super::{widgets::*, El, BAR};
use crate::{
    icons::{icon, Icon},
    theme::{alpha, boxed, button_paint, fill, pad, rail, rgb, Btn, Colors},
};
use iced::{
    alignment,
    widget::{button, column, container, row, scrollable, Column, Row, Space},
    Alignment, Color, Length, Theme,
};
use sauron::vault::{self, Mode};

impl App {
    // ----------------------------------------------------------------- Sheets

    /// How far the blurred page behind popups and the palette has faded in.
    /// It waits a moment first, so the window's picture is taken without
    /// what floats over it.
    pub(super) fn backdrop_fade(&self, from: std::time::Instant) -> f32 {
        let first = self.backdrop.since.unwrap_or(from);
        ease_out((since(first, 0.28) - 0.18) / 0.82)
    }

    /// The blurred page, when there is one, at this opacity.
    pub(super) fn backdrop_image(&self, opacity: f32) -> Option<El<'_>> {
        self.backdrop.image.as_ref().map(|soft| {
            iced::widget::image(soft.clone())
                .width(Length::Fill)
                .height(Length::Fill)
                .content_fit(iced::ContentFit::Fill)
                .opacity(opacity)
                .into()
        })
    }

    pub(super) fn sheet(&self, k: Colors, m: &Modal) -> El<'_> {
        let alert = Self::is_alert(Some(m));
        let update = matches!(m, Modal::Update);
        let status = matches!(m, Modal::Status(_) | Modal::Discord | Modal::EyeRuleInfo);
        let log = matches!(m, Modal::DetailedLog | Modal::BrowserSetup(_));
        let detail = matches!(
            m,
            Modal::LogTimeDay | Modal::LogTimeClock | Modal::LogTimeHistory { .. }
        );
        let task_sheet = matches!(m, Modal::FocusTask(_));
        let phone_sheet = matches!(
            m,
            Modal::PhoneSetup(_) | Modal::LogTimeSetup(_) | Modal::RemoveSelect
        );
        let body = match (&self.phone, m) {
            (Some(run), _) => self.phone_panel(k, run),
            (None, m) => match m {
                Modal::Threat(..)
                | Modal::Session(_)
                | Modal::Foreign(_)
                | Modal::Program(_)
                | Modal::Screenshot(_)
                | Modal::Device(..)
                | Modal::Recording(_) => {
                    let (title, detail) = self.alert_text(m).unwrap_or_default();
                    self.alert_body(k, &title, detail, Self::alert_button(m))
                }
                Modal::Update => self.update_sheet(k),
                Modal::Status(area) => self.status_sheet(k, *area),
                Modal::Discord => self.discord_sheet(k),
                Modal::LogTimeDay => self.session_sheet(k),
                Modal::LogTimeClock => self.log_clock_sheet(k),
                Modal::LogTimeHistory { previous, index } => {
                    self.history_sheet(k, *previous, *index)
                }
                Modal::LogTimeSetup(step) => self.logtime_setup(k, *step),
                Modal::EyeRuleInfo => self.eye_rule_info_sheet(k),
                _ => self.form(k, m),
            },
        };
        let width = if alert {
            320
        } else if task_sheet {
            680
        } else if update {
            460
        } else if status {
            440
        } else if log || matches!(m, Modal::LogTimeDay) {
            580
        } else if phone_sheet {
            500
        } else {
            460
        };
        let pad = if alert {
            20
        } else if task_sheet {
            26
        } else if update {
            0
        } else {
            22
        };
        let panel = container(glass::panel(
            k,
            18.,
            alert.then_some(alpha(k.danger, 0.18)),
            container(scrollable(body).style(rail(k))).padding(pad),
        ))
        .max_width(width);
        // Every popup sits over the page, blurred. The first one waits a
        // moment so the window's picture is taken without it; one leading to
        // another just slides in over the same blur.
        let first = self.backdrop.since.unwrap_or(self.opened);
        let behind = self.backdrop_fade(self.opened);
        let t = if self.opened > first {
            ease_out(since(self.opened, 0.22))
        } else {
            behind
        };
        let mut layers = iced::widget::Stack::new()
            .width(Length::Fill)
            .height(Length::Fill);
        if let Some(image) = self.backdrop_image(behind) {
            layers = layers.push(image);
        }
        // Without a picture (hidden window, software renderer) the tint
        // alone stands in, as dark as popups always were.
        let tint = if self.backdrop.image.is_some() {
            0.3
        } else {
            0.35
        };
        let place = container(panel).width(Length::Fill).height(Length::Fill);
        let place = if detail {
            place.center(Length::Fill).padding(crate::theme::pad(
                20. + (1. - t) * 32.,
                20.,
                20.,
                20.,
            ))
        } else {
            place
                .align_x(iced::alignment::Horizontal::Center)
                .padding(crate::theme::pad(BAR + 24. + (1. - t) * 24., 20., 20., 20.))
        };
        layers = layers.push(if t > 0. {
            place.style(fill(alpha(Color::BLACK, tint * behind), 0.))
        } else {
            // Not drawn yet, but still in front: the page can't be clicked.
            container(Space::new())
                .width(Length::Fill)
                .height(Length::Fill)
        });
        layers.into()
    }

    /// Guided 3-step first-time Log time setup popup: animated story stage,
    /// how tracking works, honest limitations, and week-start picker.
    pub(super) fn logtime_setup(&self, k: Colors, step: LogTimeStep) -> El<'_> {
        let idx = match step {
            LogTimeStep::HowItWorks => 0,
            LogTimeStep::Limitations => 1,
            LogTimeStep::WeekStart => 2,
        };
        let badge = container(icon(Icon::Clock, 14).color(k.accent))
            .width(26)
            .height(26)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .style(fill(k.tint(k.accent), 8.));
        let head = row![
            badge,
            strong("Log time", 15, k.text),
            fill_w(),
            label(format!("Step {} of 3", idx + 1), 12, k.tertiary),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let mut segs = Row::new().spacing(6);
        for i in 0..3 {
            let col = if i < idx {
                k.success
            } else if i == idx {
                k.accent
            } else {
                k.separator
            };
            segs = segs.push(
                container(Space::new().width(Length::Fill).height(4))
                    .width(Length::FillPortion(1))
                    .style(fill(col, 2.)),
            );
        }
        let header = column![head, segs].spacing(10);

        let scene = match step {
            LogTimeStep::HowItWorks => story::Scene::LogTimeTrack,
            LogTimeStep::Limitations => story::Scene::LogTimeLimits,
            LogTimeStep::WeekStart => story::Scene::LogTimeWeek {
                week_start: self.c.week_start,
                today_weekday: self.logtime.snap.today_weekday,
                since_change_ms: self
                    .logtime
                    .week_changed_at
                    .elapsed()
                    .as_millis()
                    .min(10_000) as u32,
            },
        };
        let stage = self.phone_stage(k, scene);
        let slide = (1. - ease_out(since(self.logtime.step_changed_at, 0.22))) * 10.;

        let step_body: El<'_> = match step {
            LogTimeStep::HowItWorks => column![
                stage,
                self.phone_fact(
                    k,
                    Icon::Clock,
                    k.accent,
                    "Counts only active time",
                    "Reads your post's lock supervisor so every screen-locked interval is subtracted automatically.",
                ),
                self.phone_fact(
                    k,
                    Icon::Desktop,
                    k.success,
                    "Splits midnights & merges posts",
                    "Overnight sessions split cleanly at 00:00, and switching cluster posts never double-counts.",
                ),
                self.phone_fact(
                    k,
                    Icon::ShieldLock,
                    k.accent,
                    "Stored privately in your $HOME",
                    "History stays in your own account directory and follows you across every workstation.",
                ),
            ]
            .spacing(12)
            .into(),
            LogTimeStep::Limitations => column![
                stage,
                self.phone_fact(
                    k,
                    Icon::AlertCircle,
                    k.warning,
                    "Import from Attendo",
                    "Connect Attendo to import daily hours. Uncounted days stay out of your totals until confirmed.",
                ),
                self.phone_fact(
                    k,
                    Icon::Pause,
                    k.warning,
                    "Local timelines",
                    "Sauron records session and lock times while running. Attendo provides daily totals only.",
                ),
                self.phone_fact(
                    k,
                    Icon::Users,
                    k.accent,
                    "Early preview — help us calibrate",
                    "Log time is brand new; if you notice a mismatch with Intra, report it on the PRAXIS club Discord.",
                ),
            ]
            .spacing(12)
            .into(),
            LogTimeStep::WeekStart => column![
                stage,
                column![
                    strong("When does your logtime week start?", 14, k.text)
                        .width(Length::Fill)
                        .align_x(alignment::Horizontal::Center),
                    label(
                        "Pick the first day of your 7-day cycle — watch the chart above update live.",
                        12,
                        k.secondary,
                    )
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
                ]
                .spacing(4),
                container(super::logtime::week_start_pills(k, self.c.week_start))
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
                label(
                    "You can also change this anytime right on the Log time page.",
                    11,
                    k.tertiary,
                )
                .width(Length::Fill)
                .align_x(alignment::Horizontal::Center),
            ]
            .spacing(12)
            .into(),
        };

        let left_btn = if step == LogTimeStep::HowItWorks {
            btn(k, Btn::Push, None, "Skip", Some(Msg::LogTimeSetupDone))
        } else {
            btn(k, Btn::Push, None, "Back", Some(Msg::LogTimeStepBack))
        };
        let right_btn = if step == LogTimeStep::WeekStart {
            btn(
                k,
                Btn::Primary,
                Some(Icon::Check),
                "Start tracking",
                Some(Msg::LogTimeSetupDone),
            )
        } else {
            btn(
                k,
                Btn::Primary,
                Some(Icon::ChevronRight),
                "Next",
                Some(Msg::LogTimeStepNext),
            )
        };
        let footer = row![left_btn, fill_w(), right_btn]
            .spacing(8)
            .align_y(Alignment::Center);

        column![
            header,
            container(step_body).padding(pad(slide, 0., 0., 0.)),
            footer,
        ]
        .spacing(14)
        .into()
    }

    /// PRAXIS Club Discord popup: invites users to contribute, request
    /// features, or report bugs, with copyable link and direct browser launch.
    pub(super) fn discord_sheet(&self, k: Colors) -> El<'_> {
        let discord = if k.dark { rgb(0x7280ff) } else { rgb(0x5865f2) };
        let badge_bg = crate::theme::mix(k.group, discord, if k.dark { 0.16 } else { 0.12 });
        let close = button(icon(Icon::X, 14).color(k.tertiary))
            .padding(8)
            .on_press(Msg::Close)
            .style(button_paint(k, Btn::Plain));
        let badge = container(mini_glyph(MiniKind::Discord(badge_bg), 22., discord))
            .width(44)
            .height(44)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center)
            .style(fill(badge_bg, 12.));
        let header = row![
            badge,
            column![
                strong("PRAXIS Club Discord", 15, k.text),
                label(
                    "Contribute, request features, or report a bug",
                    12,
                    k.secondary
                ),
            ]
            .spacing(2)
            .width(Length::Fill),
            close,
        ]
        .spacing(12)
        .align_y(Alignment::Center);

        let topic = |heading: &'static str, detail: &'static str| -> El<'_> {
            let text_col = Column::new()
                .spacing(3)
                .push(strong(heading, 12, k.text))
                .push(label(detail, 11, k.tertiary));
            container(text_col)
                .width(Length::FillPortion(1))
                .padding([10, 10])
                .style(boxed(k.window, k.separator, 1., 12.))
                .into()
        };
        let topics = row![
            topic("Bug reports", "Glitches, crashes & fixes"),
            topic("Features", "Ideas & improvements"),
            topic("Contribute", "Code, testing & PRs"),
        ]
        .spacing(8);

        let copied = self
            .discord_copied_at
            .is_some_and(|at| at.elapsed().as_secs_f32() < 1.8);
        let copy_fg = if copied { k.success } else { k.accent };
        let copy_bg = k.tint(copy_fg);
        let copy_label: El<'_> = if copied {
            row![
                icon(Icon::Check, 11).color(copy_fg),
                strong("Copied", 11, copy_fg)
            ]
            .spacing(4)
            .align_y(Alignment::Center)
            .into()
        } else {
            strong("Copy link", 11, copy_fg).into()
        };
        let copy_btn = button(copy_label)
            .padding([5, 10])
            .on_press(Msg::CopyDiscordLink)
            .style(move |_: &Theme, status| {
                let bg = match status {
                    button::Status::Hovered | button::Status::Pressed => {
                        alpha(copy_fg, if k.dark { 0.28 } else { 0.20 })
                    }
                    _ => copy_bg,
                };
                button::Style {
                    background: Some(bg.into()),
                    text_color: copy_fg,
                    border: iced::Border {
                        radius: 8.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }
            });
        let url = mono(super::super::DISCORD_INVITE, k.text).width(Length::Fill);
        let invite_row = row![url, copy_btn].spacing(8).align_y(Alignment::Center);
        let invite_box = container(invite_row)
            .width(Length::Fill)
            .padding([8, 12])
            .style(boxed(k.window, k.separator, 1., 12.));

        let close_btn = btn(k, Btn::Push, None, "Close", Some(Msg::Close));
        let open_btn = btn(
            k,
            Btn::Primary,
            Some(Icon::ExternalLink),
            "Open Discord",
            Some(Msg::OpenUrl(super::super::DISCORD_INVITE)),
        );
        let actions = row![close_btn, fill_w(), open_btn]
            .spacing(8)
            .align_y(Alignment::Center);

        column![
            header,
            label(
                "Do you want to contribute to Sauron, suggest a new feature, or report a bug? Head over to our community channels on the PRAXIS club Discord.",
                13,
                k.secondary,
            ),
            topics,
            invite_box,
            actions,
        ]
        .spacing(14)
        .into()
    }

    /// The Halo ring with its status line, title and explanation, while a
    /// face check runs or has just finished.
    pub(super) fn halo_block<'a>(&self, k: Colors) -> Option<El<'a>> {
        let (kind, since, purpose) = self.halo?;
        if let (halo::Kind::Looking, FaceCheck::Enroll, Some(scan)) =
            (kind, purpose, self.scan.as_ref())
        {
            if let Some(image) = scan.image.clone() {
                return Some(self.scan_block(k, scan, image));
            }
        }
        let ring = crate::layers::clean_canvas(
            iced::widget::canvas(halo::Halo {
                kind,
                t: self.t(),
                since: since.elapsed().as_secs_f32(),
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
                        FaceCheck::Enable | FaceCheck::Confirm => {
                            "One quick look to confirm it's you."
                        }
                    }
                    .into()
                },
            ),
            halo::Kind::Hidden => (
                Some(("Waiting for your camera", k.warning)),
                "Your camera is hidden",
                "Pop it up or open its cover. Sauron carries on by itself.".into(),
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
                    FaceCheck::Confirm => "Couldn't confirm it's you",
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
            iced::widget::canvas(scan.ring(std::time::Instant::now(), k))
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
    pub(super) fn camera_warning<'a>(&self, k: Colors) -> El<'a> {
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

    pub(super) fn alert_body<'a>(
        &self,
        k: Colors,
        title: &str,
        detail: String,
        button: &str,
    ) -> El<'a> {
        // Centred text needs the full width, or it is laid out past the left
        // edge; iced only centres single lines, so the text is wrapped here.
        let mut lines = Column::new().spacing(2);
        for line in crate::popup::wrap(title, 34) {
            lines = lines.push(
                strong(line, 14, k.text)
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
            );
        }
        lines = lines.push(Space::new().height(4));
        for line in crate::popup::wrap(&detail, 42) {
            lines = lines.push(
                label(line, 12, k.secondary)
                    .width(Length::Fill)
                    .align_x(alignment::Horizontal::Center),
            );
        }
        column![
            icon(Icon::AlertTriangle, 34).color(k.danger),
            lines,
            Space::new().height(4),
            btn(k, Btn::Primary, None, button, Some(Msg::Close)).width(Length::Fill),
            btn(
                k,
                Btn::Push,
                Some(Icon::List),
                "Show activity",
                Some(Msg::ShowActivity)
            )
            .width(Length::Fill),
        ]
        .spacing(8)
        .align_x(Alignment::Center)
        .into()
    }

    pub(super) fn secret<'a>(
        &self,
        k: Colors,
        placeholder: &str,
        value: &str,
        msg: fn(String) -> Msg,
    ) -> El<'a> {
        let input = field(k, placeholder, value).secure(true).padding([7, 9]);
        let input: El<'a> = if self.busy {
            input
        } else {
            input.on_input(msg).on_submit(Msg::Confirm)
        }
        .into();
        // Fields asking for the password you already have can be filled by
        // the phone (never a new or confirmed one, nor while pairing).
        let fill = match placeholder {
            "Folder password" | "Current folder password" | "Password" => Some(PhoneFill::Pass),
            "Current password" => Some(PhoneFill::Current),
            _ => None,
        };
        let pairing = matches!(self.modal, Some(Modal::PhoneSetup(_)));
        match fill {
            Some(fill) if self.phone_enrolled && self.has_encrypted_folders() && !pairing => row![
                container(input).width(Length::Fill),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::Key),
                    "Use phone",
                    (!self.busy).then_some(Msg::PhoneUse(fill)),
                ),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .into(),
            _ => input,
        }
    }

    pub(super) fn buttons<'a>(
        &self,
        k: Colors,
        cancel: (&str, Msg),
        confirm: (&str, Btn, Msg),
    ) -> El<'a> {
        row![
            fill_w(),
            btn(
                k,
                Btn::Push,
                None,
                cancel.0,
                (!self.busy).then_some(cancel.1)
            ),
            btn(
                k,
                confirm.1,
                None,
                confirm.0,
                (!self.busy).then_some(confirm.2)
            ),
        ]
        .spacing(8)
        .into()
    }

    pub(super) fn form(&self, k: Colors, m: &Modal) -> El<'_> {
        let mut body = Column::new().spacing(12);
        let title = |s: &str| strong(s, 15, k.text);
        let para = |s: &str| label(s, 12, k.secondary);
        match m {
            Modal::PhoneSetup(step) => return self.phone_setup(k, *step),
            Modal::PhoneForget => {
                body = body
                    .push(title("Turn phone unlock off?"))
                    .push(para("Sauron forgets the password your phone unlocks. Afterwards, delete the Sauron passkey from your phone's passwords too."));
                if self.has_encrypted_folders() {
                    body = body
                        .push(para("Enter your folder password to confirm it's you."))
                        .push(self.secret(k, "Folder password", &self.pass, Msg::Pass));
                }
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                return body
                    .push(self.buttons(
                        k,
                        ("Cancel", Msg::Close),
                        (
                            if self.busy {
                                "Turning off…"
                            } else {
                                "Turn off"
                            },
                            Btn::Destructive,
                            Msg::Confirm,
                        ),
                    ))
                    .into();
            }
            Modal::RemoveSelect => {
                let items = self.protected_items();
                body = body
                    .push(
                        row![
                            icon(Icon::LockOpen, 22).color(k.accent),
                            title("Remove encryption from items"),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    )
                    .push(para(
                        "Choose the browsers or folders to turn back into normal, unencrypted files. Every other protected item stays encrypted as it is.",
                    ));
                let mut rows: Vec<El> = Vec::new();
                for (pick, name, folders) in &items {
                    let picked = self.remove_picked.contains(pick);
                    let open =
                        !folders.is_empty() && folders.iter().all(|f| self.open_dirs.contains(f));
                    let state = if open { "Unlocked" } else { "Locked" };
                    let (badge, detail): (El, String) = match pick {
                        VaultPick::Browser(id) => {
                            let badge = sauron::browsers::BROWSERS
                                .iter()
                                .find(|b| b.id == *id)
                                .map(|b| self.browser_badge(k, b, 30., 16., 8.))
                                .unwrap_or_else(|| icon(Icon::World, 20).color(k.accent).into());
                            let sub = if folders.len() == 1 {
                                format!("{state} · {}", tilde_path(&self.p.home_dir, &folders[0]))
                            } else {
                                format!("{state} · {} folders", folders.len())
                            };
                            (badge, sub)
                        }
                        VaultPick::Folder(dir) => {
                            let (bg, fg) = folder_palette(k);
                            let badge = container(icon(Icon::Folder, 16).color(fg))
                                .width(30)
                                .height(30)
                                .align_x(alignment::Horizontal::Center)
                                .align_y(alignment::Vertical::Center)
                                .style(fill(bg, 8.))
                                .into();
                            (
                                badge,
                                format!("{state} · {}", tilde_path(&self.p.home_dir, dir)),
                            )
                        }
                    };
                    let key = Self::remove_flip_key(pick);
                    let pick_clone = pick.clone();
                    rows.push(
                        container(
                            row![
                                badge,
                                column![strong(name, 13, k.text), label(detail, 11, k.secondary)]
                                    .spacing(2)
                                    .width(Length::Fill),
                                switch(k, picked, 16, self.flip(&key), move |on| {
                                    Msg::RemoveSelectToggle(pick_clone.clone(), on)
                                }),
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                        )
                        .padding([8, 12])
                        .into(),
                    );
                }
                if rows.is_empty() {
                    rows.push(
                        container(para("No encrypted folders are set up right now."))
                            .padding([8, 12])
                            .into(),
                    );
                }
                body = body.push(group(k, rows));
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                let selected = self.remove_picked.len();
                let next_label = if selected == 0 {
                    "Continue".to_string()
                } else if selected == 1 {
                    "Continue (1 item)".to_string()
                } else {
                    format!("Continue ({selected} items)")
                };
                return body
                    .push(
                        row![
                            fill_w(),
                            btn(
                                k,
                                Btn::Push,
                                None,
                                "Cancel",
                                (!self.busy).then_some(Msg::Close),
                            ),
                            btn(
                                k,
                                Btn::Primary,
                                None,
                                &next_label,
                                (selected > 0 && !self.busy).then_some(Msg::RemoveSelectConfirm),
                            ),
                        ]
                        .spacing(8),
                    )
                    .into();
            }
            Modal::LockBusy(name, folders) => {
                let browser = folders
                    .first()
                    .and_then(|f| sauron::browsers::for_profile(&self.p.home_dir, f));
                let heading = if browser.is_some() {
                    format!("{name} is still open")
                } else {
                    format!("{name} is in use")
                };
                body = body.push(
                    row![icon(Icon::Lock, 22).color(k.warning), title(&heading)]
                        .spacing(8)
                        .align_y(Alignment::Center),
                );
                body = body.push(para(&match browser {
                    Some(b) => format!(
                        "Close it to lock its data. Anything you haven't saved in {} (a form, a download) may be lost.",
                        b.name
                    ),
                    None => format!(
                        "These programs have files open in {name}. Close them to lock it: save your work in them first."
                    ),
                }));
                // Who: the browser once, with how many processes it runs;
                // otherwise each program with its count.
                let mut counts: Vec<(String, usize)> = Vec::new();
                for (_, prog) in &self.lock_busy_users {
                    let shown = browser.map_or_else(|| prog.clone(), |b| b.name.to_string());
                    match counts.iter_mut().find(|(n, _)| *n == shown) {
                        Some((_, c)) => *c += 1,
                        None => counts.push((shown, 1)),
                    }
                }
                let mut who = Column::new().spacing(6);
                for (prog, count) in counts {
                    who = who.push(
                        row![
                            dot(k.warning, 7.),
                            label(prog, 13, k.text).width(Length::Fill),
                            label(
                                if count == 1 {
                                    "1 process".to_string()
                                } else {
                                    format!("{count} processes")
                                },
                                12,
                                k.secondary
                            ),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    );
                }
                body = body.push(
                    container(who)
                        .padding([10, 12])
                        .width(Length::Fill)
                        .style(fill(k.card_inset, 12.)),
                );
                body = body.push(if self.lock_busy_closing.is_some() {
                    iced::Element::from(
                        row![
                            container(self.working_bar(k)).width(Length::Fill),
                            label(
                                format!(
                                    "Closing {}…",
                                    super::super::update::lock_busy_who(
                                        &self.p,
                                        folders,
                                        &self.lock_busy_users
                                    )
                                ),
                                12,
                                k.secondary
                            ),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    )
                } else {
                    iced::Element::from(
                        row![
                            dot(k.warning, 7.),
                            label(
                                "Or close it yourself: Sauron locks it as soon as it's closed.",
                                12,
                                k.secondary
                            ),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    )
                });
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                let cta = match browser {
                    Some(b) => format!("Close {} and lock", b.name),
                    None => "Close them and lock".to_string(),
                };
                return body
                    .push(self.buttons(
                        k,
                        ("Cancel", Msg::Close),
                        (
                            if self.lock_busy_closing.is_some() {
                                "Closing…"
                            } else {
                                &cta
                            },
                            Btn::Primary,
                            Msg::Confirm,
                        ),
                    ))
                    .into();
            }
            Modal::RemoveEncryption(name, folders) => {
                let plural = folders.len() != 1;
                body = body.push(
                    row![
                        icon(Icon::LockOpen, 22).color(k.accent),
                        title(&format!("Remove encryption from {name}?")),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                );
                let mut paths_col = Column::new().spacing(4);
                for folder in folders {
                    paths_col = paths_col.push(
                        row![
                            icon(Icon::Folder, 13).color(k.secondary),
                            mono(tilde_path(&self.p.home_dir, folder), k.text),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    );
                }
                body = body
                    .push(paths_col)
                    .push(para(if plural {
                        "Close apps using these folders. Sauron checks free space, restores your latest files as normal unencrypted files, verifies every copy, then deletes their encrypted storage."
                    } else {
                        "Close apps using this folder. Sauron checks free space, restores your latest files here as normal unencrypted files, verifies the copy, then deletes this folder's encrypted storage."
                    }))
                    .push(para("Your other encrypted items stay protected as they are. Any original backup from setup stays in its own folder."))
                    .push(self.secret(k, "Current folder password", &self.pass, Msg::Pass));
                if self.busy {
                    body = body.push(
                        row![
                            container(self.working_bar(k)).width(Length::Fill),
                            label("Restoring your files…", 12, k.secondary),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    );
                }
                if let Some(damaged) = &self.remove_damaged {
                    body = body.push(self.damaged_files_box(k, damaged, false));
                }
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                if !self.close_pids.is_empty() && self.error.starts_with("Close ") {
                    body = body.push(btn(
                        k,
                        Btn::Push,
                        Some(Icon::X),
                        "Close them for me",
                        Some(Msg::CloseUsers),
                    ));
                }
                return body
                    .push(self.buttons(
                        k,
                        ("Cancel", Msg::Close),
                        (
                            if self.busy {
                                "Restoring…"
                            } else {
                                "Remove encryption"
                            },
                            Btn::Destructive,
                            Msg::Confirm,
                        ),
                    ))
                    .into();
            }
            Modal::ShareVaultEnroll(path) => {
                body = body
                    .push(
                        row![
                            icon(Icon::ShieldLock, 20).color(k.accent),
                            title("Encrypt Share files with Vault"),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    )
                    .push(mono(path.display(), k.text))
                    .push(para("Sauron will create and encrypt this folder with gocryptfs using your existing Vault password, then unlock it immediately without closing your open apps."))
                    .push(para("When you lock your Vault, received Share files stay encrypted on disk and unreadable until unlocked."))
                    .push(self.secret(k, "Folder password", &self.pass, Msg::Pass))
                    .push(self.buttons(
                        k,
                        ("Cancel", Msg::Close),
                        (
                            if self.busy {
                                "Encrypting…"
                            } else {
                                "Enable encryption"
                            },
                            Btn::Primary,
                            Msg::Confirm,
                        ),
                    ));
            }
            Modal::DetailedLog => {
                let file = self.p.data_dir.join(sauron::manik::FILE);
                body = body
                    .push(
                        row![icon(Icon::Lock, 22).color(k.accent), title("Detailed log")]
                            .spacing(8)
                            .align_y(Alignment::Center),
                    )
                    .push(mono(file.display(), k.secondary));
                match &self.log_report {
                    None => {
                        body = body.push(para("Everything Sauron noticed on your post, in detail: what happened, when, and which program, account or address was involved."));
                        if self.has_encrypted_folders() {
                            if self.face_enrolled {
                                if let Some(ring) = self.halo_block(k) {
                                    body = body.push(ring);
                                } else if !self.camera_on {
                                    body = body.push(self.camera_warning(k));
                                }
                                if !self.busy || self.halo.is_none() {
                                    let again = matches!(self.halo, Some((halo::Kind::Failed, ..)));
                                    body = body.push(btn(
                                        k,
                                        Btn::Push,
                                        Some(Icon::FaceId),
                                        if again {
                                            "Try again"
                                        } else {
                                            "Use face unlock"
                                        },
                                        (!self.busy && self.camera_on).then_some(Msg::LogFace),
                                    ));
                                }
                                body = body.push(para("Or enter your folder password:"));
                            }
                            body =
                                body.push(self.secret(k, "Folder password", &self.pass, Msg::Pass));
                        }
                        // While the camera looks, the ring shows what's happening.
                        if !self.error.is_empty() && self.halo.is_none() {
                            body = body.push(label(&self.error, 12, k.danger));
                        }
                        let (confirm, style) = if !self.has_encrypted_folders() {
                            body = body.push(para(sauron::vault::log::NEEDS_VAULT));
                            ("Set up encrypted folders", Btn::Primary)
                        } else if self.busy {
                            ("Opening…", Btn::Primary)
                        } else {
                            ("Show log", Btn::Primary)
                        };
                        body = body.push(self.buttons(
                            k,
                            ("Cancel", Msg::Close),
                            (confirm, style, Msg::Confirm),
                        ));
                    }
                    Some(report) => {
                        let status: El = if report.problems.is_empty() {
                            container(
                                row![
                                    icon(Icon::ShieldLock, 16).color(k.success),
                                    label(
                                        if report.starts_at > 0 {
                                            format!(
                                                "Intact: {} entries, none removed or changed. Entries before #{} were cleared to save space.",
                                                report.entries.len(),
                                                report.starts_at
                                            )
                                        } else {
                                            format!(
                                                "Intact: {} entries, none removed or changed.",
                                                report.entries.len()
                                            )
                                        },
                                        12,
                                        k.text
                                    ),
                                ]
                                .spacing(8)
                                .align_y(Alignment::Center),
                            )
                            .padding([8, 12])
                            .width(Length::Fill)
                            .style(fill(k.tint(k.success), 8.))
                            .into()
                        } else {
                            let mut list = Column::new().spacing(4).push(strong(
                                "Someone changed this log",
                                13,
                                k.danger,
                            ));
                            for problem in report.problems.iter().take(12) {
                                list = list.push(label(format!("• {problem}"), 12, k.text));
                            }
                            if report.problems.len() > 12 {
                                list = list.push(label(
                                    format!("…and {} more.", report.problems.len() - 12),
                                    12,
                                    k.secondary,
                                ));
                            }
                            container(list)
                                .padding([8, 12])
                                .width(Length::Fill)
                                .style(fill(k.tint(k.danger), 8.))
                                .into()
                        };
                        let mut entries = Column::new().spacing(8);
                        if report.entries.is_empty() {
                            entries = entries.push(label("No entries yet.", 12, k.secondary));
                        }
                        // Newest first; the most recent 400.
                        for e in report.entries.iter().rev().take(400) {
                            entries = entries.push(
                                column![
                                    row![
                                        strong(&e.kind, 11, k.text),
                                        fill_w(),
                                        mono(format!("#{} · {}", e.seq, e.time), k.tertiary)
                                            .size(10),
                                    ]
                                    .align_y(Alignment::Center),
                                    label(&e.detail, 12, k.secondary),
                                ]
                                .spacing(2),
                            );
                        }
                        let list = container(
                            scrollable(container(entries).padding([10, 12])).style(rail(k)),
                        )
                        .height(300)
                        .style(boxed(k.window, k.separator, 0.5, 8.));
                        body = body.push(status).push(list);
                        if !self.error.is_empty() {
                            body = body.push(label(&self.error, 12, k.danger));
                        }
                        if self.log_confirm_clear {
                            body = body
                                .push(strong("Clear the detailed log?", 13, k.danger))
                                .push(para(
                                    "Every entry is deleted for good and a new, empty log starts.",
                                ))
                                .push(self.buttons(
                                    k,
                                    ("Keep it", Msg::ClearLogCancel),
                                    (
                                        if self.busy {
                                            "Clearing…"
                                        } else {
                                            "Clear log"
                                        },
                                        Btn::Destructive,
                                        Msg::ClearLog,
                                    ),
                                ));
                            return body.into();
                        }
                        body = body.push(para("Open in text editor shows every entry in full. That copy is deleted when Sauron quits.")).push(
                            row![
                                fill_w(),
                                btn(k, Btn::Destructive, Some(Icon::Trash), "Clear log…", (!self.busy).then_some(Msg::ClearLogAsk)),
                                btn(k, Btn::Push, Some(Icon::ExternalLink), "Open in text editor", Some(Msg::LogInEditor)),
                                btn(k, Btn::Primary, None, "Close", Some(Msg::Close)),
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center),
                        );
                    }
                }
            }
            Modal::FocusTask(id) => {
                use crate::app::update::focus::{FocusMsg, TASK_SUBTASK_FIELD};
                use iced::widget::{text, text_editor, text_input};
                use sauron::focus::{list_name, short_time};
                let Some(task) = self.focus.task(*id) else {
                    body = body.push(title("Task not found")).push(self.buttons(
                        k,
                        ("Close", Msg::Close),
                        ("OK", Btn::Primary, Msg::Close),
                    ));
                    return container(body).into();
                };
                let Some(draft) = self.focus.task_editor.as_ref().filter(|d| d.id == *id) else {
                    body = body.push(title(&task.title)).push(self.buttons(
                        k,
                        ("Close", Msg::Close),
                        ("OK", Btn::Primary, Msg::Close),
                    ));
                    return container(body).into();
                };

                // Seamless click-to-edit input styling (transparent until hovered/focused).
                let inline_input_style = move |_: &Theme, st: text_input::Status| {
                    let active = matches!(
                        st,
                        text_input::Status::Hovered | text_input::Status::Focused { .. }
                    );
                    let focused = matches!(st, text_input::Status::Focused { .. });
                    text_input::Style {
                        background: if active {
                            alpha(k.field, if k.dark { 0.45 } else { 0.7 }).into()
                        } else {
                            Color::TRANSPARENT.into()
                        },
                        border: iced::Border {
                            color: if focused {
                                alpha(k.accent, 0.65)
                            } else if active {
                                k.field_edge
                            } else {
                                Color::TRANSPARENT
                            },
                            width: 1.,
                            radius: 6.into(),
                        },
                        icon: k.secondary,
                        placeholder: k.tertiary,
                        value: k.text,
                        selection: alpha(k.accent, 0.35),
                    }
                };

                // Header: big editable title + top-right close icon.
                let header = row![
                    text_input("Task title", &draft.title)
                        .on_input(|s| Msg::Flow(FocusMsg::TaskTitle(s)))
                        .size(22)
                        .padding([6, 8])
                        .font(crate::theme::serif_font())
                        .style(inline_input_style),
                    button(icon(Icon::X, 14).color(k.tertiary))
                        .padding(6)
                        .on_press(Msg::Close)
                        .style(button_paint(k, Btn::Plain)),
                ]
                .spacing(10)
                .align_y(Alignment::Center);
                body = body.push(header);

                // Subtle read-only metadata strip (no status buttons — users drag cards).
                let mut meta = Row::new().spacing(8).align_y(Alignment::Center);
                meta = meta.push(
                    container(strong(task.section.name(), 11, k.secondary))
                        .padding([3, 10])
                        .style(boxed(k.track, k.separator, 1., 999.)),
                );
                if let Some(l) = &task.list {
                    meta = meta.push(
                        container(label(list_name(l), 11, k.text))
                            .padding([3, 10])
                            .style(boxed(k.track, k.separator, 1., 999.)),
                    );
                }
                if !task.date.trim().is_empty() {
                    meta = meta.push(label(super::focus::relative_due(&task.date), 12, k.accent));
                }
                if task.spent >= 60 {
                    meta = meta.push(label(
                        format!("Logged {}", short_time(task.spent)),
                        12,
                        k.tertiary,
                    ));
                }
                body = body.push(meta);

                // Multi-line click-to-edit Description.
                body = body.push(strong("Description", 12, k.secondary)).push(
                    container(
                        text_editor(&draft.desc_editor)
                            .placeholder("Add a description…")
                            .on_action(|a| Msg::Flow(FocusMsg::TaskDescAction(a)))
                            .padding([10, 12])
                            .size(13)
                            .height(Length::Fixed(170.))
                            .style(super::focus::editor_style(k)),
                    )
                    .width(Length::Fill)
                    .style(boxed(
                        alpha(k.field, if k.dark { 0.35 } else { 0.6 }),
                        k.separator,
                        1.,
                        8.,
                    )),
                );

                // Interactive click-to-edit Subtasks.
                let done_n = draft.steps.iter().filter(|s| s.1).count();
                let sub_hdr = if draft.steps.is_empty() {
                    "Subtasks".to_string()
                } else {
                    format!("Subtasks · {done_n}/{}", draft.steps.len())
                };
                let mut sub_list = Column::new().spacing(6);
                for (i, (step, done)) in draft.steps.iter().enumerate() {
                    sub_list = sub_list.push(
                        row![
                            button(
                                container(if *done {
                                    El::from(icon(Icon::Check, 11).color(Color::WHITE))
                                } else {
                                    Space::new().width(11).height(11).into()
                                })
                                .width(18)
                                .height(18)
                                .align_x(alignment::Horizontal::Center)
                                .align_y(alignment::Vertical::Center)
                                .style(boxed(
                                    if *done { k.accent } else { Color::TRANSPARENT },
                                    if *done { k.accent } else { k.control_edge },
                                    1.,
                                    5.,
                                )),
                            )
                            .padding(0)
                            .on_press(Msg::Flow(FocusMsg::TaskStepToggle(i)))
                            .style(button_paint(k, Btn::Plain)),
                            text_input("Subtask", step)
                                .on_input(move |s| Msg::Flow(FocusMsg::TaskStepText(i, s)))
                                .size(13)
                                .padding([5, 8])
                                .style(inline_input_style),
                            button(icon(Icon::X, 11).color(k.tertiary))
                                .padding([4, 6])
                                .on_press(Msg::Flow(FocusMsg::TaskStepRemove(i)))
                                .style(button_paint(k, Btn::Plain)),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    );
                }
                sub_list = sub_list.push(
                    text_input("Add a subtask… (press Enter for next)", &draft.new_step)
                        .id(TASK_SUBTASK_FIELD)
                        .on_input(|s| Msg::Flow(FocusMsg::TaskNewStep(s)))
                        .on_submit(Msg::Flow(FocusMsg::TaskAddStep))
                        .size(13)
                        .padding([6, 8])
                        .style(inline_input_style),
                );
                body = body.push(strong(sub_hdr, 12, k.secondary)).push(sub_list);

                if !draft.error.is_empty() {
                    body = body.push(text(&draft.error).size(12).color(k.warning));
                }

                // Minimal footer: "Exit" when unchanged, "Save changes" once edited.
                let foot_btn = if draft.popup_dirty {
                    btn(
                        k,
                        Btn::Primary,
                        Some(Icon::Check),
                        "Save changes",
                        Some(Msg::Flow(FocusMsg::SaveTaskPopup)),
                    )
                } else {
                    btn(k, Btn::Push, None, "Exit", Some(Msg::Close))
                };
                body =
                    body.push(row![fill_w(), foot_btn.padding([8, 18])].align_y(Alignment::Center));
            }
            Modal::WarnAddFolder(path, warnings) => {
                body = body
                    .push(title("Encrypt this folder?"))
                    .push(mono(tilde_path(&self.p.home_dir, path), k.text));
                for w in warnings {
                    body = body.push(para(w));
                }
                body = body.push(self.buttons(
                    k,
                    ("Cancel", Msg::SkipAddFolder),
                    (
                        "Add anyway",
                        Btn::Primary,
                        Msg::ConfirmAddFolder(path.clone()),
                    ),
                ));
            }
            Modal::ClearFolder(path, count) => {
                let items = if *count > 0 {
                    format!("{count} item{}", if *count == 1 { "" } else { "s" })
                } else {
                    "Everything inside this folder".into()
                };
                body = body
                    .push(title("Delete what's in this folder?"))
                    .push(mono(tilde_path(&self.p.home_dir, path), k.text))
                    .push(para("Sauron checks again before deleting: the folder must be locked, its import finished, and its encrypted files safe in your vault. Those are never touched."))
                    .push(para("What's inside it now appeared while it was locked, usually written by a program started too early. It isn't encrypted and isn't part of your vault."))
                    .push(strong(
                        format!("{items} will be deleted for good. This can't be undone."),
                        13,
                        k.danger,
                    ));
                body = body.push(self.secret(k, "Current folder password", &self.pass, Msg::Pass));
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                body = body.push(self.buttons(
                    k,
                    ("Cancel", Msg::Close),
                    (
                        if self.busy {
                            "Deleting…"
                        } else {
                            "Delete them"
                        },
                        Btn::Destructive,
                        Msg::Confirm,
                    ),
                ));
            }
            Modal::DeleteBackup(path) => {
                body = body
                    .push(title("Delete the original backup?"))
                    .push(mono(path.display(), k.text))
                    .push(para("This permanently deletes the unencrypted copy Sauron kept when you set up encryption. Your encrypted folder is not touched. Unlock it first and check your files are all there."))
                    .push(para("Files deleted from a shared disk can sometimes still be recovered, and copies made before encryption may remain in your school's server backups."))
                    .push(self.secret(k, "Current folder password", &self.pass, Msg::Pass));
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                body = body.push(self.buttons(
                    k,
                    ("Cancel", Msg::Close),
                    (
                        if self.busy {
                            "Deleting…"
                        } else {
                            "Delete backup"
                        },
                        Btn::Destructive,
                        Msg::Confirm,
                    ),
                ));
            }
            Modal::ForgetFace => {
                body = body
                    .push(title("Forget your enrolled face?"))
                    .push(para("This deletes your face profile and clears the saved face-unlock password from your keyring. Use your folder password until you set face unlock up again."));
                if self.has_encrypted_folders() {
                    // Only you may remove your face: otherwise someone at your
                    // unlocked desk could swap in theirs.
                    body = body
                        .push(para("Enter your folder password to confirm it's you."))
                        .push(self.secret(k, "Folder password", &self.pass, Msg::Pass));
                }
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                let confirm = if self.busy {
                    "Forgetting…"
                } else {
                    "Forget face"
                };
                return body
                    .push(self.buttons(
                        k,
                        ("Cancel", Msg::FaceSettings),
                        (confirm, Btn::Destructive, Msg::Confirm),
                    ))
                    .into();
            }
            Modal::FaceSettings => {
                body = body
                    .push(
                        row![icon(Icon::FaceId, 22).color(k.accent), title("Face unlock")]
                            .spacing(8)
                            .align_y(Alignment::Center),
                    )
                    .push(para(if self.face_enrolled {
                        "A face is enrolled on this computer."
                    } else {
                        "Enroll your face with the infrared camera first."
                    }));
                if self.face_enrolled
                    && self.halo.is_none()
                    && vault::face::enrolled_with_old_models(&self.p)
                {
                    body = body.push(
                        row![
                            icon(Icon::InfoCircle, 16).color(k.accent),
                            label("Your face was enrolled with Sauron's older face models. Forget face and enroll again to use the new ones, which recognise you better from more angles and tell people apart far more reliably. Then turn face unlock on again with your folder password.", 12, k.text)
                                .width(Length::Fill),
                        ]
                        .spacing(8),
                    );
                }
                if let Some(ring) = self.halo_block(k) {
                    body = body.push(ring);
                } else if !self.camera_on {
                    body = body.push(self.camera_warning(k));
                }
                body = body
                    .push(row![
                        btn(k, Btn::Push, None, "Enroll face", (!self.busy && !self.face_enrolled && self.camera_on).then_some(Msg::FaceEnroll)),
                        btn(k, Btn::Push, None, "Forget face", (!self.busy && self.face_enrolled).then_some(Msg::ForgetFacePrompt)),
                        btn(k, Btn::Push, None, "Forget saved password", (!self.busy).then_some(Msg::FaceForget)),
                    ].spacing(8))
                    .push(para("Saves your folder password in the desktop keyring so the camera can unlock your folders. Anyone using your unlocked session, and any program running as you, can read it from there: lock your screen with ft_lock whenever you step away."))
                    .push(self.secret(k, "Current folder password", &self.pass, Msg::Pass));
                if !self.error.is_empty() && self.halo.is_none() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                return body
                    .push(self.buttons(
                        k,
                        ("Close", Msg::Close),
                        ("Enable face unlock", Btn::Primary, Msg::Confirm),
                    ))
                    .into();
            }
            Modal::ChangePassword => {
                body = body
                    .push(title("Change folder password"))
                    .push(para("Uses your current password to change the password for every encrypted folder."))
                    .push(para("Your files keep the same encryption key; only the password that opens it changes. If someone may know your old password and could have a copy of your files from before (for example a server backup), choose Remove all encryption and set the folders up again instead: that gives them a new key."))
                    .push(self.secret(k, "Current password", &self.current_password, Msg::CurrentPassword))
                    .push(self.secret(k, "New password", &self.pass, Msg::Pass))
                    .push(self.secret(k, "Confirm new password", &self.again, Msg::Again));
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                return body
                    .push(self.buttons(
                        k,
                        ("Cancel", Msg::Close),
                        ("Change password", Btn::Primary, Msg::Confirm),
                    ))
                    .into();
            }
            Modal::Pass(mode) => {
                let one = self.unlock_only.as_ref().filter(|_| mode.decrypting());
                let one_heading = one.map(|(name, _)| format!("Unlock {name}"));
                let one_text = one.map(|(name, _)| {
                    format!("Enter your folder password to open {name} only. Your other items stay locked.")
                });
                let (glyph, heading, explanation) = match mode {
                    _ if one.is_some() => (
                        Icon::LockOpen,
                        one_heading.as_deref().unwrap_or_default(),
                        one_text.as_deref().unwrap_or_default(),
                    ),
                    Mode::Startup => (Icon::LockOpen, "Unlock your encrypted folders", "Opens your protected folders at their usual paths, or recovers an older archive."),
                    Mode::Decrypt => (Icon::LockOpen, "Unlock encrypted folders", "Enter your folder password to open your folders."),
                    Mode::Encrypt => (Icon::Lock, "Lock folders", "Close apps using these folders before they're locked."),
                };
                body = body
                    .push(
                        row![icon(glyph, 22).color(k.accent), title(heading)]
                            .spacing(8)
                            .align_y(Alignment::Center),
                    )
                    .push(para(explanation));
                if mode.decrypting() && self.face_enrolled {
                    if let Some(ring) = self.halo_block(k) {
                        body = body.push(ring);
                    } else if !self.camera_on {
                        body = body.push(self.camera_warning(k));
                    }
                    // While the camera looks, the ring says it all.
                    if self.error == vault::face::PASSWORD_NOT_SAVED {
                        // Retrying can't help; finishing setup can.
                        body = body.push(btn(
                            k,
                            Btn::Primary,
                            Some(Icon::FaceId),
                            "Finish setup",
                            (!self.busy).then_some(Msg::FinishFaceSetup),
                        ));
                    } else if !self.busy || self.halo.is_none() {
                        let again = matches!(self.halo, Some((halo::Kind::Failed, ..)));
                        body = body.push(btn(
                            k,
                            Btn::Push,
                            Some(Icon::FaceId),
                            if again {
                                "Try again"
                            } else {
                                "Unlock with face"
                            },
                            (!self.busy && self.camera_on).then_some(Msg::FaceUnlock),
                        ));
                    }
                }
                if mode.decrypting() {
                    body = body.push(
                        btn(
                            k,
                            Btn::Plain,
                            None,
                            "Forgot your password?",
                            (!self.busy).then_some(Msg::ErasePrompt),
                        )
                        .padding([0, 0]),
                    );
                }
                if self.needs_passphrase(*mode)
                    || (*mode == Mode::Encrypt && self.c.encrypt_dirs.is_empty())
                {
                    body = body.push(self.secret(k, "Password", &self.pass, Msg::Pass));
                    if !mode.decrypting() {
                        body =
                            body.push(self.secret(k, "Confirm password", &self.again, Msg::Again));
                    }
                }
                if self.busy {
                    body = body.push(
                        row![
                            container(self.working_bar(k)).width(Length::Fill),
                            label(
                                if mode.decrypting() {
                                    if one.is_some() {
                                        "Opening folder…"
                                    } else {
                                        "Opening folders…"
                                    }
                                } else {
                                    "Locking folders…"
                                },
                                12,
                                k.secondary
                            ),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    );
                }
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                // A locked folder with files in it can't be unlocked: offer
                // to clear it (after a warning, and only if it's locked).
                if let Some(path) = vault::occupied_path(&self.error) {
                    body = body.push(btn(
                        k,
                        Btn::Destructive,
                        Some(Icon::Trash),
                        "Clear folder…",
                        (!self.busy).then_some(Msg::ClearFolderAsk(path)),
                    ));
                }
                // Programs keep folders from locking: offer to close them.
                if !self.close_pids.is_empty() && self.error.starts_with("Close ") {
                    body = body.push(btn(
                        k,
                        Btn::Push,
                        Some(Icon::X),
                        "Close them for me",
                        Some(Msg::CloseUsers),
                    ));
                }
                // No room for a backup: only a typed DELETE goes ahead.
                if self.no_backup_asked && *mode == Mode::Encrypt {
                    let mut word = field(
                        k,
                        "Type DELETE to encrypt without a backup",
                        &self.erase_confirm,
                    );
                    if !self.busy {
                        word = word.on_input(Msg::EraseText).on_submit(Msg::Confirm);
                    }
                    body = body.push(word);
                }
                let confirm = match mode {
                    Mode::Startup | Mode::Decrypt => "Unlock",
                    Mode::Encrypt => "Lock",
                };
                return body
                    .push(self.buttons(
                        k,
                        (
                            if *mode == Mode::Startup {
                                "Not now"
                            } else {
                                "Cancel"
                            },
                            Msg::Close,
                        ),
                        (confirm, Btn::Primary, Msg::Confirm),
                    ))
                    .into();
            }
            Modal::RemoveAll => {
                let folders = self
                    .c
                    .encrypt_dirs
                    .iter()
                    .filter(|d| vault::managed(&self.p, d))
                    .count();
                body = body
                    .push(row![icon(Icon::LockOpen, 22).color(k.accent), title("Remove all encryption?")]
                        .spacing(8)
                        .align_y(Alignment::Center))
                    .push(para(&format!(
                        "Sauron restores {} as normal, unencrypted files at {} usual place, checks every copy, then deletes the encrypted storage and clears your folder list and saved face-unlock password.",
                        if folders == 1 { "your encrypted folder".to_string() } else { format!("all {folders} encrypted folders") },
                        if folders == 1 { "its" } else { "their" },
                    )))
                    .push(para("Close apps using these folders first. There has to be enough free space for a full copy. Original backups from setup stay where they are."))
                    .push(self.secret(k, "Folder password", &self.pass, Msg::Pass));
                if self.busy {
                    body = body.push(
                        row![
                            container(self.working_bar(k)).width(Length::Fill),
                            label("Restoring your files…", 12, k.secondary),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    );
                }
                if let Some(damaged) = &self.remove_damaged {
                    body = body.push(self.damaged_files_box(k, damaged, true));
                }
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                return body
                    .push(self.buttons(
                        k,
                        ("Cancel", Msg::Close),
                        (
                            if self.busy {
                                "Restoring…"
                            } else {
                                "Remove all encryption"
                            },
                            Btn::Destructive,
                            Msg::Confirm,
                        ),
                    ))
                    .into();
            }
            Modal::EraseVault => {
                let mut confirm = field(k, "Type ERASE to confirm", &self.erase_confirm);
                if !self.busy {
                    confirm = confirm.on_input(Msg::EraseText).on_submit(Msg::Confirm);
                }
                body = body
                    .push(row![icon(Icon::AlertTriangle, 22).color(k.danger), title("Erase the vault?")]
                        .spacing(8)
                        .align_y(Alignment::Center))
                    .push(label("This permanently deletes every encrypted file. Nobody can get them back, not even with the password.", 13, k.danger))
                    .push(para("Use this only if you forgot your password. Your folders stay in place but become empty, and your folder list and saved face-unlock password are cleared. Original backups from setup are kept."))
                    .push(para("If a folder is unlocked right now, copy its files somewhere else first. Sauron won't erase while a folder is open."))
                    .push(confirm);
                if !self.error.is_empty() {
                    body = body.push(label(&self.error, 12, k.danger));
                }
                let ready = self.erase_confirm.trim() == "ERASE" && !self.busy;
                return body
                    .push(
                        row![
                            fill_w(),
                            btn(
                                k,
                                Btn::Push,
                                None,
                                "Cancel",
                                (!self.busy).then_some(Msg::Close)
                            ),
                            btn(
                                k,
                                Btn::Destructive,
                                Some(Icon::Trash),
                                if self.busy {
                                    "Erasing…"
                                } else {
                                    "Erase vault"
                                },
                                ready.then_some(Msg::Confirm)
                            ),
                        ]
                        .spacing(8),
                    )
                    .into();
            }
            Modal::FaceSetup(step) => return self.face_setup(k, *step),
            Modal::BrowserSetup(step) => return self.browser_setup(k, *step),
            Modal::Update
            | Modal::Status(_)
            | Modal::Discord
            | Modal::LogTimeSetup(_)
            | Modal::LogTimeDay
            | Modal::LogTimeClock
            | Modal::LogTimeHistory { .. }
            | Modal::EyeRuleInfo
            | Modal::Threat(..)
            | Modal::Session(_)
            | Modal::Foreign(_)
            | Modal::Program(_)
            | Modal::Screenshot(_)
            | Modal::Device(..)
            | Modal::Recording(_) => {}
        }
        if !self.error.is_empty() && self.halo.is_none() {
            body = body.push(label(&self.error, 12, k.danger));
        }
        body.into()
    }

    fn damaged_files_box(&self, k: Colors, damaged: &vault::DamagedFiles, all: bool) -> El<'_> {
        let count = damaged.files.len();
        let mut list = Column::new().spacing(4);
        list = list
            .push(strong(
                if count == 1 {
                    "1 damaged file could not be decrypted".to_string()
                } else {
                    format!("{count} damaged files could not be decrypted")
                },
                12,
                k.danger,
            ))
            .push(label(
                "Your other files are intact. You can unlock this folder to delete the damaged files yourself, or enter your password above and skip them to restore every healthy file.",
                11,
                k.secondary,
            ));
        for rel in damaged.files.iter().take(6) {
            list = list.push(
                mono(
                    tilde_path(&self.p.home_dir, &damaged.folder.join(rel)),
                    k.text,
                )
                .size(11),
            );
        }
        if count > 6 {
            list = list.push(label(format!("… and {} more", count - 6), 11, k.tertiary));
        }
        let suffix = if all {
            "remove all encryption"
        } else {
            "remove encryption"
        };
        list = list.push(btn(
            k,
            Btn::Destructive,
            Some(Icon::AlertTriangle),
            &if count == 1 {
                format!("Skip 1 damaged file & {suffix}")
            } else {
                format!("Skip {count} damaged files & {suffix}")
            },
            (!self.busy).then_some(Msg::RemoveSkippingDamaged),
        ));
        container(list)
            .width(Length::Fill)
            .padding([10, 12])
            .style(boxed(alpha(k.danger, 0.08), alpha(k.danger, 0.28), 1., 10.))
            .into()
    }
}
