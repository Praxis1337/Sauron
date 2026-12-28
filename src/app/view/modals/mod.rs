//! Popups: the frame every popup sits in (blurred backdrop, glass panel,
//! a footer kept out of the scroll), and the pieces forms share (password
//! field, buttons, alert body).
//!
//! - [`forms`]: the confirm forms (Vault, face, phone, Attendo).
//! - [`focus_task`]: the Focus task popup.
//! - [`face`]: the face check, its unlock sheet and the camera warning.
//! - [`discord`]: the Discord popup.
//!
//! Other popups live with their pages: Log time's in `logtime`, the eye
//! rule in `eyes`, updates in `updates`, the area status in `monitor`, and
//! the guided setups in `phone_setup`, `face_setup` and `browser_setup`.

mod discord;
pub(super) mod face;
mod focus_task;
mod forms;

use super::super::{glass, App, Modal, Msg, PhoneFill, Setup};
use super::{widgets::*, El, BAR};
use crate::{
    icons::{icon, Icon},
    theme::{alpha, fill, pad, rail, Btn, Colors},
};
use iced::{
    alignment,
    widget::{column, container, row, scrollable, Column, Space},
    Alignment, Color, Length,
};

/// How wide a form popup is, and what's left inside its padding.
const FORM_WIDTH: f32 = 460.;
const FORM_PAD: u16 = 22;
const FORM_INSIDE: f32 = FORM_WIDTH - 2. * FORM_PAD as f32;
/// The room between the title bar and a popup, and a popup's corners.
const TOP_GAP: f32 = 24.;
const CORNER: f32 = 20.;

impl App {
    /// How dark the page gets behind a popup. Without its picture (hidden
    /// window, software renderer) the tint alone stands in, as dark as
    /// popups always were.
    fn backdrop_tint(&self) -> f32 {
        if self.backdrop.image.is_some() {
            0.3
        } else {
            0.35
        }
    }

    /// How far the blurred page behind popups and the palette has faded in.
    /// It waits a moment first, so the window's picture is taken without
    /// what floats over it.
    pub(in crate::app) fn backdrop_fade(&self, from: std::time::Instant) -> f32 {
        // A window just shown again draws its page first, for the picture
        // still to be taken (one already taken shows at once).
        if self.page_still_due() && self.backdrop.since.is_none() {
            return 0.;
        }
        let first = self.backdrop.since.unwrap_or(from);
        // Reduce motion keeps the wait, so the picture still leaves the
        // popup out, then shows the page at once.
        if self.calm() {
            return if first.elapsed() < std::time::Duration::from_millis(51) {
                0.
            } else {
                1.
            };
        }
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

    /// The popup `m`, on its glass panel over the blurred page.
    pub(super) fn sheet(&self, k: Colors, m: &Modal) -> El<'_> {
        let alert = Self::is_alert(Some(m));
        let update = matches!(m, Modal::Update);
        let status = matches!(m, Modal::Status(_) | Modal::Discord | Modal::EyeRuleInfo);
        let log = matches!(m, Modal::BrowserSetup(_));
        let detail = matches!(
            m,
            Modal::LogTimeDay | Modal::LogTimeClock | Modal::LogTimeHistory { .. }
        );
        let task_sheet = matches!(m, Modal::FocusTask(_));
        let phone_sheet = matches!(
            m,
            Modal::PhoneSetup(_) | Modal::LogTimeSetup(_) | Modal::RemoveSelect
        );
        let face_alone = self.face_alone(m);
        // Its light goes to the sheet's edges, so it pads itself.
        let face_setup = matches!(m, Modal::FaceSetup(_)) && self.phone.is_none();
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
                Modal::PhoneSetup(step) => self.phone_setup(k, *step),
                Modal::FaceSetup(step) => self.face_setup(k, *step),
                Modal::BrowserSetup(step) => self.browser_setup(k, *step),
                _ if face_alone => self.face_sheet(k),
                _ => self.form(k, m),
            },
        };
        let width = if alert {
            320
        } else if task_sheet {
            680
        } else if update {
            FORM_WIDTH as u32
        } else if face_setup {
            super::face_setup::SETUP_WIDTH as u32
        } else if face_alone {
            face::FACE_WIDTH as u32
        } else if status {
            440
        } else if log || matches!(m, Modal::LogTimeDay) {
            580
        } else if phone_sheet {
            500
        } else {
            FORM_WIDTH as u32
        };
        let pad: u16 = if alert {
            20
        } else if task_sheet {
            26
        } else if update || face_alone || face_setup {
            0
        } else {
            FORM_PAD
        };
        let scroll = scrollable(body).style(rail(k));
        // Tall popups keep their close row under the scrolling body, so it
        // stays in view on short windows.
        let content: El<'_> = match self.sheet_footer(k, m) {
            Some((footer, footer_h)) => {
                // The window less the popup's margins, padding and footer.
                let room = self.window_size.height - BAR - TOP_GAP - 20. - 2. * f32::from(pad);
                column![
                    container(scroll).max_height((room - footer_h).max(120.)),
                    footer
                ]
                .into()
            }
            None => scroll.into(),
        };
        // The island's glass, over the blurred page.
        let panel = container(glass::float(
            k,
            CORNER,
            alert.then_some(alpha(k.danger, 0.18)),
            self.backdrop.image.is_some(),
            container(content).padding(pad),
        ))
        .max_width(width);
        // Every popup sits over the page, blurred. The first one waits a
        // moment so the window's picture is taken without it; one leading to
        // another just slides in over the same blur.
        let first = self.backdrop.since.unwrap_or(self.opened);
        let behind = self.backdrop_fade(self.opened);
        let t = if face_setup && !matches!(m, Modal::FaceSetup(Setup::Intro)) && self.opened > first
        {
            // Its steps change in place.
            1.
        } else if self.opened > first {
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
                .padding(crate::theme::pad(
                    BAR + TOP_GAP + (1. - t) * 24.,
                    20.,
                    20.,
                    20.,
                ))
        };
        layers = layers.push(if t > 0. {
            place.style(fill(alpha(Color::BLACK, self.backdrop_tint() * behind), 0.))
        } else {
            // Not drawn yet, but still in front: the page can't be clicked.
            container(Space::new())
                .width(Length::Fill)
                .height(Length::Fill)
        });
        layers.into()
    }

    /// The close row of the popups that can grow taller than the window,
    /// with its height. sheet() draws it outside the scrolling body.
    fn sheet_footer(&self, k: Colors, m: &Modal) -> Option<(El<'_>, f32)> {
        // A phone unlock shows its own panel in place of the popup's body.
        if self.phone.is_some() {
            return None;
        }
        match m {
            Modal::FocusTask(id) => {
                use crate::app::update::focus::FocusMsg;
                self.focus.task(*id)?;
                let draft = self.focus.task_editor.as_ref().filter(|d| d.id == *id)?;
                // "Done" when unchanged, "Save changes" once edited.
                let foot_btn = if draft.popup_dirty {
                    btn(
                        k,
                        Btn::Primary,
                        Some(Icon::Check),
                        "Save changes",
                        Some(Msg::Flow(FocusMsg::SaveTaskPopup)),
                    )
                } else {
                    btn(k, Btn::Push, None, "Done", Some(Msg::Close))
                };
                let footer = row![fill_w(), foot_btn.padding([8, 18])]
                    .align_y(Alignment::Center)
                    .padding(pad(12., 0., 0., 0.));
                Some((footer.into(), 12. + 34.))
            }
            Modal::Update => self.update_footer(k).map(|f| (f, 18. + 30. + 20.)),
            Modal::EyeRuleInfo => {
                let footer = row![
                    fill_w(),
                    btn(k, Btn::Primary, None, "Done", Some(Msg::Close))
                ]
                .padding(pad(20., 0., 0., 0.));
                Some((footer.into(), 20. + 30.))
            }
            _ => None,
        }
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
        let mut input = field(k, placeholder, value).secure(true).padding([7, 9]);
        if placeholder == "Password" {
            input = input.id(crate::app::update::PASS_FIELD);
        }
        // Free while a face check given up for the password winds down.
        let input: El<'a> = if self.busy && !self.password_can_wait() {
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
                // The password can be sent while its camera is stopping.
                (!self.busy || (self.password_can_wait() && !self.confirm_waiting))
                    .then_some(confirm.2)
            ),
        ]
        .spacing(8)
        .into()
    }
}
