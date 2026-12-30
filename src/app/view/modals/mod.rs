//! Popups: the frame every popup sits in (blurred backdrop, glass panel,
//! a footer kept out of the scroll), and the pieces forms share (password
//! field, buttons, alert body).
//!
//! - [`focus_task`]: the Focus task popup.
//! - [`face`]: the face check, its unlock sheet and the camera warning.
//!
//! Other popups live with their pages: Log time's in `logtime`, updates in
//! `updates`, the area status in `monitor`, and
//! the guided setups in `phone_setup`, `face_setup` and `browser_setup`.

pub(super) mod face;
mod focus_task;

use super::super::{glass, App, Modal, Msg, PhoneFill, Setup};
use super::{widgets::*, El, BAR};
use crate::{
    icons::Icon,
    theme::{alpha, fill, pad, rail, slim, Btn, Colors},
};
use iced::{
    alignment,
    widget::{column, container, row, scrollable, Column, Space},
    Alignment, Color, Length,
};

/// How wide a form popup is, and its padding.
const FORM_WIDTH: f32 = 460.;
const FORM_PAD: u16 = 22;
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
        // Its light goes to the sheet's edges, so it pads itself.
        let face_setup = matches!(m, Modal::FaceSetup(_)) && self.phone.is_none();
        // A question fades in and out by itself, over its own light.
        let asks = if self.phone.is_none() {
            self.asks()
        } else {
            None
        };
        let t = self.popup_come(m, face_setup, asks.is_some());
        let (content, width, pad) = match &asks {
            Some(q) => (
                scrollable(self.ask_body(k, q, t))
                    .direction(slim())
                    .style(rail(k))
                    .into(),
                super::ask::WIDTH,
                0,
            ),
            None => self.sheet_inside(k.faded(t), m),
        };
        // The island's glass, over the blurred page.
        let panel = container(glass::float(
            k.faded(t),
            CORNER,
            None,
            self.backdrop.image.is_some(),
            container(content).padding(pad),
        ))
        .max_width(width);
        // Every popup sits over the page, blurred.
        let behind = self.backdrop_fade(self.opened);
        let mut layers = iced::widget::Stack::new()
            .width(Length::Fill)
            .height(Length::Fill);
        if let Some(image) = self.backdrop_image(behind) {
            layers = layers.push(image);
        }
        let place = container(panel)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(alignment::Horizontal::Center)
            .padding(crate::theme::pad(BAR + TOP_GAP, 20., 20., 20.));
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

    /// What a popup that isn't a question holds, how wide it is, and the
    /// room around it.
    fn sheet_inside(&self, k: Colors, m: &Modal) -> (El<'_>, f32, u16) {
        let face_setup = matches!(m, Modal::FaceSetup(_)) && self.phone.is_none();
        let face_alone = self.face_alone(m);
        let body = match (&self.phone, m) {
            (Some(run), _) => self.phone_panel(k, run),
            (None, m) => match m {
                Modal::LogTimeSetup(step) => self.logtime_setup(k, *step),
                Modal::PhoneSetup(step) => self.phone_setup(k, *step),
                Modal::FaceSetup(step) => self.face_setup(k, *step),
                Modal::BrowserSetup(step) => self.browser_setup(k, *step),
                Modal::FocusTask(id) => self.focus_task_form(k, *id),
                _ if face_alone => self.face_sheet(k),
                _ => Space::new().into(),
            },
        };
        let (width, pad) = match m {
            Modal::FocusTask(_) => (680., 26),
            _ if face_setup => (super::face_setup::SETUP_WIDTH, 0),
            _ if face_alone => (face::FACE_WIDTH, 0),
            Modal::BrowserSetup(_) => (580., FORM_PAD),
            Modal::PhoneSetup(_) | Modal::LogTimeSetup(_) => (500., FORM_PAD),
            _ => (FORM_WIDTH, FORM_PAD),
        };
        // Its scrollbar goes in the room beside the words, never over them.
        let bar = if pad == 0 { 0. } else { 14. };
        let beside = crate::theme::pad(0., bar, 0., 0.);
        let scroll = scrollable(container(body).padding(beside))
            .direction(slim())
            .style(rail(k));
        // Tall popups keep their close row under the scrolling body, so it
        // stays in view on short windows.
        let content: El<'_> = match self.sheet_footer(k, m) {
            Some((footer, footer_h)) => {
                // The window less the popup's margins, padding and footer.
                let room = self.window_size.height - BAR - TOP_GAP - 20. - 2. * f32::from(pad);
                column![
                    container(scroll).max_height((room - footer_h).max(120.)),
                    container(footer).padding(beside),
                ]
                .into()
            }
            None => scroll.into(),
        };
        let edge = f32::from(pad);
        let content = container(content).padding(crate::theme::pad(edge, edge - bar, edge, edge));
        (content.into(), width, 0)
    }

    /// How far the popup `m` has come in. The first one waits a moment so
    /// the window's picture is taken without it; one leading to another
    /// comes in over the same blur, or changes in place.
    fn popup_come(&self, m: &Modal, face_setup: bool, asking: bool) -> f32 {
        let first = self.backdrop.since.unwrap_or(self.opened);
        if self.opened <= first {
            return self.backdrop_fade(self.opened);
        }
        let in_place = (face_setup && !matches!(m, Modal::FaceSetup(Setup::Intro)))
            || (asking && self.ask_melts());
        if in_place {
            1.
        } else {
            ease_out(since(self.opened, 0.22))
        }
    }

    /// A popup on its way out, `left` of it there: `body` on its panel
    /// fades as the page behind it comes back into focus. A click sends it
    /// off at once.
    pub(super) fn leaving_panel<'a>(
        &'a self,
        k: Colors,
        left: f32,
        width: f32,
        body: El<'a>,
    ) -> El<'a> {
        let frosted = self.backdrop.image.is_some();
        let panel =
            container(glass::float(k.faded(left), CORNER, None, frosted, body)).max_width(width);
        let mut layers = iced::widget::Stack::new()
            .width(Length::Fill)
            .height(Length::Fill);
        if let Some(page) = self.backdrop_image(left) {
            layers = layers.push(page);
        }
        layers = layers.push(
            container(panel)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(alignment::Horizontal::Center)
                .padding(pad(BAR + TOP_GAP, 20., 20., 20.))
                .style(fill(alpha(Color::BLACK, self.backdrop_tint() * left), 0.)),
        );
        // Over it all: nothing in it can be pressed any more.
        let over = iced::widget::mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
            .on_press(Msg::Close);
        iced::widget::opaque(layers.push(over))
    }

    /// The close row of the popups that can grow taller than the window,
    /// with its height. sheet() draws it outside the scrolling body.
    fn sheet_footer(&self, k: Colors, m: &Modal) -> Option<(El<'_>, f32)> {
        // A phone unlock shows its own panel in place of the popup's body.
        if self.phone.is_some() {
            return None;
        }
        match m {
            Modal::PhoneSetup(step) => foot(self.phone_setup_foot(k, *step)),
            Modal::LogTimeSetup(step) => foot(self.logtime_setup_foot(k, *step)),
            Modal::BrowserSetup(step) => foot(self.browser_setup_foot(k, *step)?),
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
                foot(row![fill_w(), foot_btn].into())
            }
            _ => None,
        }
    }

    /// `body` with the error under it, when there is one.
    pub(super) fn with_form_error<'a>(&self, k: Colors, mut body: Column<'a, Msg>) -> El<'a> {
        if !self.error.is_empty() && self.halo.is_none() {
            body = body.push(label(&self.error, 12, k.danger));
        }
        body.into()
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

    /// Whether a password can be sent now. It can while its camera is
    /// stopping.
    pub(super) fn password_sent(&self) -> bool {
        !self.busy || (self.password_can_wait() && !self.confirm_waiting)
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
                self.password_sent().then_some(confirm.2)
            ),
        ]
        .spacing(8)
        .into()
    }
}

/// A row of buttons under a popup, with the room above it, and their height.
fn foot(buttons: El<'_>) -> Option<(El<'_>, f32)> {
    let row = container(buttons).padding(pad(12., 0., 0., 0.));
    Some((row.into(), 12. + 31.))
}
