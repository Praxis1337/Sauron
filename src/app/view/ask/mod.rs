//! The questions Sauron asks in a popup (unlock, lock, remove, erase, face
//! and phone unlock, Attendo), and the setups that ask one thing at a time:
//! one shape for all of them. A sign in a soft
//! light, a centred title, a line or two, what it needs from you, then the
//! clear button and the solid one last.
//!
//! A [`Question`] is only data. [`App::question`] says which one the open
//! popup asks now, and `draw` shows it, so what a question says can be
//! tested, and it can still be drawn while it leaves, after the app has
//! moved on.
//!
//! - `unlock`: unlocking, locking, and what is in the way of either.
//! - `vault`: encrypting received files, removing encryption, passwords.
//! - `person`: face and phone unlock, the login keyring, Attendo.
//! - `about`: popups that only tell something (how folders are kept safe).
//! - `watch`: your session, its areas, and alerts shown inside Sauron.
//! - `updates`: looking for one, installing it, moving to Dev.
//! - `hours`: Log time's day, the days Attendo counted, and your week.
//! - `phone`: setting phone unlock up, and waiting for the phone.
//! - `guide`: protecting browsers and folders.
//! - `start`: Log time's first visit.
//! - `setup`: what only the setups draw: dots, the phone's code, a week.

mod about;
mod draw;
mod guide;
mod hours;
mod person;
mod phone;
mod setup;
mod start;
#[cfg(test)]
mod tests;
mod unlock;
mod updates;
mod vault;
mod watch;

pub(super) use draw::{centred, small_sign, WIDTH};

use super::super::{
    signs::{self, Light, Sign},
    App, Modal, Msg, PhoneFill,
};
use sauron::vault as store;
use std::{
    mem::Discriminant,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// A wrong folder password, wherever it's asked for.
pub(in crate::app) const WRONG: &str = "That isn’t your folder password. Try again.";
/// Nothing was typed.
const EMPTY: &str = "Type your folder password first.";

/// What a question's own controls do.
#[derive(Clone, Debug)]
pub enum AskMsg {
    /// Show or hide "Good to know".
    More,
    /// Try the unlock that found files in the way again.
    Retry,
    /// Back to the page before, in a question with several.
    Back,
    /// Close the question and show the Vault page.
    ToVault,
    /// Attendo: erase the imported days too, or keep them.
    EraseDays(bool),
    /// Face unlock: ask before turning it off.
    TurnFaceOff,
    /// Whether a password is saved for face unlock, or why that isn't known.
    FaceSaved(Result<bool, String>),
    /// The login keyring's old password isn't known: on to the reset.
    KeyringForgotten,
    /// Attendo can't be read now: the days saved from it.
    SavedDays,
    /// Close it, from whatever page it's on (Esc goes back a page).
    Done,
    /// Log time's setup: sign in to Attendo.
    Connect,
}

/// Which page of a question with several is open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum Step {
    #[default]
    First,
    /// Face unlock: turn it off?
    FaceOff,
    /// The saved face was changed: what to do about it.
    FaceSafe,
    /// The login keyring: the desktop's own window asks for its password.
    KeyringTyping,
    /// The login keyring: reset it?
    KeyringReset,
    /// Attendo: the saved days, though it can't be read now.
    SavedDays,
}

/// A button, or a row that can be pressed. No message: it can't be now.
#[derive(Clone)]
pub(in crate::app) struct Choice {
    pub name: String,
    pub msg: Option<Msg>,
}

impl Choice {
    fn new(name: impl Into<String>, msg: Msg) -> Option<Self> {
        Some(Self {
            name: name.into(),
            msg: Some(msg),
        })
    }
}

/// What the round place at the top shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Ring {
    Sign,
    /// The camera is looking: the running face check.
    Check,
    /// The picture the camera took.
    Photo,
    /// Nothing: only the light, behind the words.
    Bare,
    /// The code for the phone to scan.
    Code,
    /// A week's bars, from the day it starts on.
    Week,
    /// How many of the 7 days are counted.
    Days(u8),
}

/// A field a question has, and what's typed in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Typed {
    Password,
    Current,
    New,
    NewAgain,
    /// The word ERASE.
    Word,
    /// The word DELETE.
    Delete,
    /// Where a folder is.
    Path,
}

impl Typed {
    fn name(self) -> &'static str {
        match self {
            Typed::Password => "Folder password",
            Typed::Current => "Current password",
            Typed::New => "New password",
            Typed::NewAgain => "New password again",
            Typed::Word => "Type ERASE to confirm",
            Typed::Delete => "Type DELETE to go on without one",
            Typed::Path => "~/Private",
        }
    }

    /// What a phone can fill in: a password you already have.
    fn fill(self) -> Option<PhoneFill> {
        match self {
            Typed::Password => Some(PhoneFill::Pass),
            Typed::Current => Some(PhoneFill::Current),
            _ => None,
        }
    }
}

/// What stands before a row's words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum Mark {
    Sign(Sign),
    /// The same, for a row there's nothing to do with now.
    Faint(Sign),
    Number(u8),
    /// A program's own icon.
    Icon(PathBuf),
}

/// What stands at a row's end.
#[derive(Clone)]
pub(in crate::app) enum End {
    Nothing,
    /// The row leads somewhere.
    Go(Option<Msg>),
    /// The row is a switch (its animation's key).
    Switch(bool, String, Msg),
    /// The row is one of several to choose from.
    Radio(bool, Option<Msg>),
    /// What it stands at.
    Value(String),
    /// The same, with less and more beside it.
    Step(Msg, String, Msg),
    /// A button of its own.
    Button(Choice),
    /// A cross, to take the row off.
    Drop(Msg),
}

#[derive(Clone)]
pub(in crate::app) struct Line {
    pub mark: Mark,
    pub title: String,
    pub detail: String,
    /// A dot before the detail: how it is, at a glance.
    pub dot: Option<Light>,
    pub end: End,
    /// It leads to something that can't be undone.
    pub red: bool,
}

impl Line {
    fn new(sign: Sign, title: impl Into<String>, detail: impl Into<String>, end: End) -> Self {
        Self {
            mark: Mark::Sign(sign),
            title: title.into(),
            detail: detail.into(),
            dot: None,
            end,
            red: false,
        }
    }
}

/// One of the days Attendo counted, as a row to press.
#[derive(Clone)]
pub(in crate::app) struct DayRow {
    pub name: String,
    pub time: String,
    pub status: &'static str,
    pub light: Light,
    pub msg: Msg,
}

/// Some names to choose one from: each with what it does, and whether it's
/// the one chosen.
type Names = Vec<(&'static str, Msg, bool)>;

/// What a question needs or shows under its words.
#[derive(Clone)]
pub(in crate::app) enum Part {
    /// What it is about: a sign, a few words, then a line or two.
    Facts(Vec<(Sign, &'static str, String)>),
    Field(Typed),
    /// Folders, or files, by their paths.
    Paths(Sign, Vec<String>),
    Lines(Vec<Line>),
    /// A small line, with a sign before it or not.
    Note(Option<Sign>, String),
    /// Something said in red that isn't an error.
    Lost(String),
    /// Two views to switch between, and the key of their slide.
    Segments(&'static str, Names),
    /// When a day's session was in use.
    Timeline(Box<super::logtime::Timeline>),
    Days(Vec<DayRow>),
    /// A row of small choices under a name (none: only the choices).
    Pick(&'static str, Names),
    /// The update's download, filling up.
    Download,
}

#[derive(Clone)]
pub(in crate::app) struct Question {
    /// Its page, for what melts into what; tests name it too.
    pub page: &'static str,
    pub ring: Ring,
    pub sign: Sign,
    pub light: Light,
    /// The sign's own colour, when it isn't its light's.
    pub ink: Light,
    pub title: String,
    pub detail: String,
    /// What is lost for good.
    pub warn: Option<String>,
    pub parts: Vec<Part>,
    pub error: Option<String>,
    /// Shown under the error.
    pub after: Vec<Part>,
    /// A button under the error that helps with it.
    pub help: Option<Choice>,
    /// The rest, behind "Good to know": facts (a name and its value), notes
    /// (a bold name, or none, over some text), then plain lines.
    pub facts: Vec<(String, String)>,
    pub notes: Vec<(String, String)>,
    pub more: Vec<String>,
    pub more_name: &'static str,
    /// On the left of the buttons, in place of "Good to know".
    pub link: Option<Choice>,
    pub no: Option<Choice>,
    pub mid: Option<Choice>,
    /// The name `mid` has at other times: there's always room for it, so
    /// nothing moves when it changes.
    pub mid_else: Option<&'static str>,
    pub yes: Option<Choice>,
    /// The solid button is red: something goes for good.
    pub red: bool,
    /// Sauron is at work on the answer.
    pub working: bool,
    /// Its title counts: a new number takes the old one's place at once.
    pub counts: bool,
    /// A page of a setup: its sign and light are bigger, and its buttons
    /// stay in view under what scrolls.
    pub setup: bool,
    /// How far along the setup is: the page's dot, of how many.
    pub dots: Option<(u8, u8)>,
    /// The height its sign has.
    pub room: u16,
    /// How soft its sign stays: something isn't there yet.
    pub soft: u8,
    /// It worked: the light opens out as it comes.
    pub bloom: bool,
}

impl Question {
    fn new(
        page: &'static str,
        sign: Sign,
        title: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            page,
            ring: Ring::Sign,
            sign,
            light: Light::Warm,
            ink: Light::Warm,
            title: title.into(),
            detail: detail.into(),
            warn: None,
            parts: Vec::new(),
            error: None,
            after: Vec::new(),
            help: None,
            facts: Vec::new(),
            notes: Vec::new(),
            more: Vec::new(),
            more_name: "Good to know",
            link: None,
            no: None,
            mid: None,
            mid_else: None,
            yes: None,
            red: false,
            working: false,
            counts: false,
            setup: false,
            dots: None,
            room: draw::TOP,
            soft: 0,
            bloom: false,
        }
    }

    /// A page of a setup, `at` this dot of its `of`.
    fn setup(
        page: &'static str,
        (at, of): (u8, u8),
        sign: Sign,
        title: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            setup: true,
            dots: Some((at, of)),
            room: 150,
            ..Self::new(page, sign, title, detail)
        }
    }

    /// The first page of a setup: what it is about, and no sign.
    fn about(
        page: &'static str,
        of: u8,
        title: &str,
        facts: Vec<(Sign, &'static str, String)>,
    ) -> Self {
        Self {
            ring: Ring::Bare,
            room: 0,
            ..Self::setup(page, (0, of), Sign::Seal, title, "")
        }
        .part(Part::Facts(facts))
    }

    /// It isn't there yet: its sign waits out of focus.
    fn soft(mut self, blur: u8) -> Self {
        self.soft = blur;
        self
    }

    /// The setup worked.
    fn blooms(mut self) -> Self {
        self.bloom = true;
        self.lit(Light::Green)
    }

    fn has_buttons(&self) -> bool {
        self.no.is_some() || self.mid.is_some() || self.yes.is_some()
    }

    /// There's more to say than what shows.
    fn has_more(&self) -> bool {
        !(self.facts.is_empty() && self.notes.is_empty() && self.more.is_empty())
    }

    fn lit(mut self, light: Light) -> Self {
        self.light = light;
        self.ink = light;
        self
    }

    fn no(mut self, name: &str, msg: Msg) -> Self {
        self.no = Choice::new(name, msg);
        self
    }

    fn mid(mut self, name: &str, msg: Msg) -> Self {
        self.mid = Choice::new(name, msg);
        self
    }

    fn yes(mut self, name: impl Into<String>, msg: Msg) -> Self {
        self.yes = Choice::new(name, msg);
        self
    }

    /// The solid button deletes something for good: it's red, in a red
    /// light, and a phone's approval never presses it.
    fn gone_for_good(mut self) -> Self {
        self.red = true;
        self.light = Light::Rose;
        self
    }

    fn part(mut self, part: Part) -> Self {
        self.parts.push(part);
        self
    }

    fn more(mut self, more: &[&str]) -> Self {
        self.more.extend(more.iter().map(|s| s.to_string()));
        self
    }

    /// The solid button can't be pressed yet.
    fn not_yet(&mut self) {
        if let Some(yes) = &mut self.yes {
            yes.msg = None;
        }
    }

    /// Nothing can be pressed.
    fn hold(&mut self) {
        for choice in [
            &mut self.link,
            &mut self.no,
            &mut self.mid,
            &mut self.yes,
            &mut self.help,
        ]
        .into_iter()
        .flatten()
        {
            choice.msg = None;
        }
        for part in self.parts.iter_mut().chain(&mut self.after) {
            if let Part::Lines(lines) = part {
                for line in lines {
                    match &mut line.end {
                        End::Go(msg) | End::Radio(_, msg) => *msg = None,
                        End::Button(choice) => choice.msg = None,
                        End::Nothing
                        | End::Switch(..)
                        | End::Value(_)
                        | End::Step(..)
                        | End::Drop(_) => (),
                    }
                }
            }
        }
    }

    /// Sauron works on the answer: say so in the title.
    fn at_work(&mut self, title: impl Into<String>) {
        self.working = true;
        self.title = title.into();
        self.error = None;
        self.help = None;
        self.hold();
    }

    fn look(&self) -> Look {
        Look {
            ring: self.ring,
            sign: self.sign,
            light: self.light,
            ink: self.ink,
            working: self.working,
            room: self.room,
            setup: self.setup,
            soft: self.soft,
        }
    }

    #[cfg(test)]
    fn has_field(&self, typed: Typed) -> bool {
        self.parts
            .iter()
            .any(|p| matches!(p, Part::Field(t) if *t == typed))
    }
}

/// What the top of a question shows, to tell when it changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Look {
    ring: Ring,
    sign: Sign,
    light: Light,
    ink: Light,
    working: bool,
    room: u16,
    setup: bool,
    soft: u8,
}

impl Look {
    /// How far down the middle of its light is.
    fn middle(&self) -> f32 {
        let above = draw::EDGE + if self.setup { setup::DOTS } else { 0. };
        match self.ring {
            // Behind the title.
            Ring::Bare => 60.,
            _ => above + f32::from(self.room) / 2.,
        }
    }
}

/// The question on screen, and since when each part of it is so.
struct Shown {
    of: Discriminant<Modal>,
    /// Since when questions follow one another here.
    since: Instant,
    now: Question,
    page_at: Instant,
    words_at: Instant,
    look_at: Instant,
    /// What the top showed before, and for how many seconds.
    from: Option<(Look, f32)>,
    /// The setup's dot before this one, and since when it isn't.
    dot_from: Option<u8>,
    dot_at: Instant,
}

/// A question on its way out.
struct Gone {
    was: Question,
    /// It worked: a tick, in green, before it goes.
    worked: bool,
    at: Instant,
    goes: Instant,
    /// What its top showed until then.
    from: (Look, f32),
}

/// How long a tick stays, and how long a question takes to go.
const STAYS: Duration = Duration::from_millis(900);
pub(in crate::app) const LEAVES: Duration = Duration::from_millis(380);

/// How much is left of what began to go this long ago.
pub(in crate::app) fn left(gone: Duration) -> f32 {
    let x = (gone.as_secs_f32() / LEAVES.as_secs_f32()).clamp(0., 1.);
    1. - x * x * (3. - 2. * x)
}
/// Nothing of a question that isn't working moves after this long.
const SETTLES: Duration = Duration::from_millis(1700);

impl Gone {
    fn left(&self, now: Instant) -> f32 {
        left(now.saturating_duration_since(self.goes))
    }
}

/// What the app keeps about its questions.
#[derive(Default)]
pub(in crate::app) struct Ask {
    shown: Option<Shown>,
    gone: Option<Gone>,
    /// The answer worked: what to say with the tick as the question goes
    /// (its own words stay when that's empty).
    pub worked: Option<&'static str>,
    /// "Good to know" is open.
    pub more: bool,
    pub step: Step,
    /// Removing encryption stopped halfway: what's back to normal already.
    pub restored: Vec<String>,
    /// What removing encryption was asked for, by name.
    pub items: Vec<String>,
    /// A phone was paired when removing encryption began.
    pub had_phone: bool,
    /// Whether the folder for received files had any as its question opened.
    pub had_files: bool,
    /// Lock everything: who uses which folder.
    pub users: Vec<(PathBuf, Vec<(u32, String)>)>,
    /// They were asked to close, and didn't in time.
    pub stuck: bool,
    /// Attendo: erase the imported days too.
    pub erase_days: bool,
    /// Said under the question, and not an error.
    pub note: String,
    /// Whether a password is saved for face unlock, once known.
    pub face: Option<Result<bool, String>>,
    /// The keyring question was asked from the face unlock settings.
    pub from_face: bool,
    /// Log time's setup: Attendo's sign-in was tried.
    pub tried: bool,
    /// Phone unlock's setup: what it's busy with, when it's its own work.
    pub pairing: Option<Pairing>,
}

/// The work of phone unlock's setup, but for waiting for the phone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Pairing {
    /// Checking the password against the folders.
    Checking,
    /// The phone answered: sealing the password for it.
    Sealing,
}

impl Ask {
    /// A popup opens: what belonged to the question before goes.
    pub(in crate::app) fn reset(&mut self) {
        self.gone = None;
        self.worked = None;
        self.more = false;
        self.step = Step::First;
        self.restored.clear();
        self.items.clear();
        self.had_phone = false;
        self.had_files = false;
        self.users.clear();
        self.stuck = false;
        self.erase_days = false;
        self.tried = false;
        self.pairing = None;
        self.note.clear();
    }

    pub(in crate::app) fn leaving(&self) -> bool {
        self.gone.is_some()
    }

    /// A click or Esc sends the question on its way out off at once.
    pub(in crate::app) fn dismiss(&mut self) {
        self.gone = None;
        signs::forget();
    }

    /// Nothing is in front of the page any more, or what is fades.
    pub(in crate::app) fn going(&self, now: Instant) -> bool {
        self.gone.as_ref().is_none_or(|g| now >= g.goes)
    }

    /// Its light goes round: something is awaited.
    pub(in crate::app) fn working(&self) -> bool {
        self.shown.as_ref().is_some_and(|s| s.now.working)
    }

    pub(in crate::app) fn moving(&self) -> bool {
        self.gone.is_some()
            || self.shown.as_ref().is_some_and(|s| {
                [s.page_at, s.words_at, s.look_at]
                    .iter()
                    .any(|at| at.elapsed() < SETTLES)
            })
    }
}

impl App {
    /// What the open popup asks now, if it's a question. While Sauron waits
    /// for the phone, that shows in its place; while a face check stands in
    /// for one, it isn't.
    pub(in crate::app) fn question(&self) -> Option<Question> {
        let m = self.modal.as_ref()?;
        if let Some(run) = &self.phone {
            return Some(self.ask_phone(run));
        }
        if self.face_alone(m) {
            return None;
        }
        self.question_of(m)
    }

    fn question_of(&self, m: &Modal) -> Option<Question> {
        let mut q = match m {
            Modal::Pass(_) => self.ask_unlock(),
            Modal::LockAll => self.ask_lock_all(),
            Modal::LockBusy(name, folders) => self.ask_lock_busy(name, folders),
            Modal::StartFresh(name, folders) => self.ask_start_fresh(name, folders),
            Modal::BrowserLockedElsewhere(id, args, host) => self.ask_elsewhere(id, args, host),
            Modal::ClearFolder(path, count) => self.ask_clear(path, *count),
            Modal::EraseVault => self.ask_erase(),
            Modal::WarnAddFolder(path, warnings) => self.ask_risky(path, warnings),
            Modal::ShareVaultEnroll(path) => self.ask_receive(path),
            Modal::ChangePassword => self.ask_change_password(),
            Modal::RemoveSelect => self.ask_pick(),
            Modal::RemoveEncryption(name, folders) => self.ask_remove(name, folders),
            Modal::RemoveAll => self.ask_remove_all(),
            Modal::DeleteBackup(path) => self.ask_delete_backup(path),
            Modal::FaceSettings => self.ask_face(),
            Modal::FaceChanged => self.ask_face_changed(),
            Modal::ForgetFace => self.ask_forget_face(),
            Modal::ResetFace => self.ask_reset_face(),
            Modal::LearnLook => self.ask_was_it_you(),
            Modal::ResetKeyring(..) => self.ask_keyring(),
            Modal::KeyringReset(aside, ..) => self.ask_keyring_done(aside),
            Modal::PhoneForget => self.ask_phone_off(),
            Modal::AttendoDisconnect => self.ask_attendo(),
            Modal::HowKept => self.ask_how_kept(),
            Modal::StopEncrypting => self.ask_stop(),
            Modal::EyeRuleInfo => self.ask_eyes(),
            Modal::Discord => self.ask_discord(),
            Modal::Status(None) => self.ask_session(),
            Modal::Status(Some(area)) => self.ask_area(*area),
            Modal::Update => self.ask_update(),
            Modal::SwitchDev => self.ask_dev(),
            Modal::LogTimeDay => self.ask_day(),
            Modal::LogTimeClock => self.ask_week(),
            Modal::LogTimeHistory { previous, index } => self.ask_attendo_days(*previous, *index),
            Modal::PhoneSetup(step) => self.ask_phone_setup(*step),
            Modal::BrowserSetup(step) => self.ask_guide(*step),
            Modal::LogTimeSetup(step) => self.ask_start(*step),
            m if Self::is_alert(Some(m)) => self.ask_alert(m),
            _ => return None,
        };
        if !self.ask.note.is_empty() && q.error.is_none() && !q.working {
            q.after.insert(0, Part::Note(None, self.ask.note.clone()));
        }
        Some(q)
    }

    /// Whether a phone's approval may answer the open question by itself.
    /// Not to change the password or face unlock, nor whatever is gone for
    /// good: it only fills the password in, and the button is still pressed
    /// here. Read from the question itself, never from what's on screen.
    pub(in crate::app) fn phone_may_answer(&self) -> bool {
        match &self.modal {
            Some(
                Modal::ChangePassword
                | Modal::FaceSettings
                | Modal::FaceChanged
                | Modal::ForgetFace
                | Modal::ResetFace
                | Modal::ResetKeyring(..)
                | Modal::ClearFolder(..)
                | Modal::DeleteBackup(_)
                | Modal::EraseVault,
            ) => false,
            // Going on without damaged files.
            Some(Modal::RemoveAll | Modal::RemoveEncryption(..)) => self.remove_damaged.is_none(),
            _ => true,
        }
    }

    /// After every message: keep the question on screen in step with the
    /// app, remembering when it changed so one melts into the next. A
    /// `frame` changes nothing but a count, so nothing else is read for it.
    pub(in crate::app) fn follow_question(&mut self, now: Instant, frame: bool) {
        if let Some(gone) = &self.ask.gone {
            if now >= gone.goes + LEAVES
                || self.modal.is_some()
                || self.palette.is_some()
                || self.welcome.is_some()
                || !self.focused
                || self.hidden
                || self.calm()
            {
                self.ask.dismiss();
            }
        }
        let counting = self.ask.shown.as_ref().is_some_and(|s| s.now.counts);
        // The phone's words change when it takes long.
        if frame && !counting && self.phone.is_none() {
            return;
        }
        let (Some(m), Some(q)) = (&self.modal, self.question()) else {
            self.ask.shown = None;
            return;
        };
        let of = std::mem::discriminant(m);
        match &mut self.ask.shown {
            Some(s) => {
                if s.now.page != q.page || s.of != of {
                    s.page_at = now;
                    // Opened by the last page, not this one.
                    if s.of == of {
                        self.ask.more = false;
                    }
                    s.words_at = now;
                }
                let counted = s.now.counts && q.counts && s.now.detail == q.detail;
                if !counted && (s.now.title != q.title || s.now.detail != q.detail) {
                    s.words_at = now;
                }
                if s.now.look() != q.look() {
                    let lasted = now.saturating_duration_since(s.look_at).as_secs_f32();
                    s.from = Some((s.now.look(), lasted));
                    s.look_at = now;
                }
                if s.now.dots != q.dots {
                    s.dot_from = s.now.dots.map(|(at, _)| at);
                    s.dot_at = now;
                }
                s.of = of;
                s.now = q;
            }
            None => {
                self.ask.shown = Some(Shown {
                    of,
                    since: now,
                    now: q,
                    page_at: now,
                    words_at: now,
                    look_at: now,
                    from: None,
                    dot_from: None,
                    dot_at: now,
                })
            }
        }
    }

    /// The popup closes: a question on screen goes out of focus, after a
    /// tick when the answer worked. Nothing waits for it.
    pub(in crate::app) fn question_leaves(&mut self) {
        let worked = self.ask.worked.take();
        let (Some(m), Some(shown)) = (&self.modal, self.ask.shown.take()) else {
            return;
        };
        if shown.of != std::mem::discriminant(m) || self.calm() || !self.focused || self.hidden {
            return;
        }
        let now = Instant::now();
        let lasted = now.saturating_duration_since(shown.look_at).as_secs_f32();
        let from = (shown.now.look(), lasted);
        let mut was = shown.now;
        was.hold();
        was.error = None;
        was.help = None;
        if let Some(says) = worked {
            was = Question {
                ring: Ring::Sign,
                sign: Sign::Tick,
                working: false,
                ..was.lit(Light::Green)
            };
            if !says.is_empty() {
                was.title = says.into();
            }
        }
        self.ask.gone = Some(Gone {
            was,
            worked: worked.is_some(),
            at: now,
            goes: if worked.is_some() { now + STAYS } else { now },
            from,
        });
    }

    /// `path`, from the home folder.
    fn short(&self, path: &Path) -> String {
        super::widgets::tilde_path(&self.p.home_dir, path)
    }

    /// Esc on this page of a question goes back to the one before.
    pub(in crate::app) fn ask_steps_back(&self) -> bool {
        if let Some(Modal::LogTimeHistory { index, .. }) = &self.modal {
            let view = &self.attendo.view;
            let saved = view.trouble() && self.ask.step == Step::SavedDays;
            return view.report.is_some() && (saved || (index.is_some() && !view.trouble()));
        }
        matches!(
            (&self.modal, self.ask.step),
            (Some(Modal::FaceSettings), Step::FaceOff)
                | (Some(Modal::ResetKeyring(..)), Step::KeyringReset)
        )
    }

    /// The field for the folder password, when there is one to ask for.
    fn password_part(&self) -> Option<Part> {
        self.has_encrypted_folders()
            .then_some(Part::Field(Typed::Password))
    }

    /// The error in a question's own plain words.
    fn ask_error(&self) -> Option<String> {
        (!self.error.is_empty()).then(|| plain(&self.error, &self.p.home_dir))
    }

    /// Which of phone and face unlock are set up: `both`, `phone`, `face`.
    fn by_unlock(&self, both: &str, phone: &str, face: &str) -> Option<String> {
        let face_on = self.face_enrolled && self.ask.face != Some(Ok(false));
        match (self.phone_enrolled, face_on) {
            (true, true) => Some(both.into()),
            (true, false) => Some(phone.into()),
            (false, true) => Some(face.into()),
            (false, false) => None,
        }
    }
}

/// Names in a sentence: "a, b and c".
pub(in crate::app) fn list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Each name once, in the order they came.
pub(in crate::app) fn once(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in names {
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// "900 MB" or "2.3 GB", from whole MiB.
fn room(mib: u64) -> String {
    if mib >= 1000 {
        format!("{:.1} GB", mib as f64 / 1024.)
    } else {
        format!("{mib} MB")
    }
}

/// An error from the Vault in the words of the questions. One that isn't
/// known here is shown as it came.
fn plain(error: &str, home: &Path) -> String {
    let lower = error.to_lowercase();
    if lower.contains("wrong password") || lower.contains("could not verify the password for ") {
        return WRONG.into();
    }
    if lower.starts_with("enter your") && lower.contains("password") {
        return EMPTY.into();
    }
    // What stopped halfway is said by the question itself.
    let error = cut_restored(error);
    if let Some(said) = no_room(error, home) {
        return said;
    }
    if error == store::NO_SPACE {
        return "There’s no room for this, at home or on this computer’s disk.".into();
    }
    error.replace('\'', "’")
}

/// `error` without the count of folders already restored, and what follows.
fn cut_restored(error: &str) -> &str {
    let Some(end) = error.find(" folders were already restored.") else {
        return error;
    };
    // "… 1 of 2": two numbers and the word between them.
    let mut from = end;
    for _ in 0..3 {
        from = error[..from].rfind(' ').unwrap_or(0);
    }
    error[..from].trim_end()
}

/// "Insufficient storage at …" as a sentence.
fn no_room(error: &str, home: &Path) -> Option<String> {
    let rest = error.split_once("Insufficient storage at ")?.1;
    let (at, rest) = rest.split_once(". Estimated need ")?;
    let (need, rest) = rest.split_once(" MiB, available ")?;
    let free = rest.split_once(" MiB")?.0;
    let place = if Path::new(at).starts_with(home) {
        "in your home folder".to_string()
    } else {
        format!("in {at}")
    };
    Some(format!(
        "Not enough room {place}: it needs about {}, and {} is free.",
        room(need.trim().parse().ok()?),
        room(free.trim().parse().ok()?)
    ))
}
