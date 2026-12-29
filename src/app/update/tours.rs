//! The tours over the window, the intro and What's new: their buttons, when
//! What's new opens by itself, and how each one ends.

use super::super::{on_window, types::section, welcome, App, Msg};
use iced::Task;
use sauron::cli::Tab;
use std::time::Instant;

impl App {
    pub(super) fn handle_tour(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::WelcomeNext => {
                if let Some(w) = self.welcome.as_mut().filter(|w| w.leaving.is_none()) {
                    w.go(w.step + 1);
                }
            }
            Msg::WelcomeBack => {
                if let Some(w) = self.welcome.as_mut().filter(|w| w.leaving.is_none()) {
                    w.go(w.step.saturating_sub(1));
                }
            }
            Msg::WelcomeAgree => {
                if let Some(w) = self.welcome.as_mut().filter(|w| w.leaving.is_none()) {
                    w.agreed = !w.agreed;
                }
            }
            Msg::WelcomeDone => {
                // Skip and Esc lead to the last step: its notice has to be
                // ticked before the intro closes.
                let Some(w) = self.welcome.as_mut().filter(|w| w.leaving.is_none()) else {
                    return Task::none();
                };
                if w.news {
                    self.news_seen();
                    return self.leave_welcome();
                }
                if w.step < w.last() {
                    w.go(w.last());
                    return Task::none();
                }
                if !w.agreed {
                    return Task::none();
                }
                let full = w.full;
                let revision = sauron::config::BETA_INTRO_REVISION;
                if !self.c.welcome_seen
                    || self.c.beta_intro_revision < revision
                    || !self.c.notice_accepted
                {
                    // A new account has nothing to compare with: no "New"
                    // marks in Settings, and no What's new.
                    if !self.c.welcome_seen {
                        self.c.see_all_new_marks();
                    }
                    if full || !self.c.welcome_seen {
                        self.c.news_revision = sauron::config::NEWS_REVISION;
                    }
                    self.c.welcome_seen = true;
                    self.c.beta_intro_revision = self.c.beta_intro_revision.max(revision);
                    self.c.notice_accepted = true;
                    self.save();
                }
                return self.leave_welcome();
            }
            Msg::WelcomeIsland => {
                // Only What's new leads there: the intro has its notice.
                if self
                    .welcome
                    .as_ref()
                    .is_some_and(|w| w.news && w.leaving.is_none() && !w.snapping)
                {
                    let go = self.update(Msg::Tab(Tab::Settings));
                    let section = self.update(Msg::SettingsSection(section::ISLAND));
                    let close = self.update(Msg::WelcomeDone);
                    return Task::batch([go, section, close]);
                }
            }
            Msg::ShowNews => {
                if self.welcome.is_none() && self.modal.is_none() && !self.busy {
                    self.welcome = Some(welcome::Welcome::news(self.island_on()));
                }
            }
            Msg::WelcomeShot(shot) => {
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || welcome::blurred(&shot))
                            .await
                            .ok()
                            .flatten()
                    },
                    Msg::WelcomeBlurred,
                );
            }
            Msg::WelcomeBlurred(snapshot) => {
                if let Some(w) = self.welcome.as_mut() {
                    // Without a snapshot it simply fades out.
                    w.snapshot = snapshot;
                    w.leaving.get_or_insert_with(Instant::now);
                }
            }
            _ => (),
        }
        Task::none()
    }

    /// After a big update, the What's new tour opens once, over the page:
    /// when someone is looking at the window, and nothing asks them
    /// anything (the unlock prompt comes first).
    pub(super) fn sync_news(&mut self) {
        if self.update_depth > 0 || !self.c.news_unseen() {
            return;
        }
        let taken = self.welcome.is_some()
            || self.modal.is_some()
            || self.palette_showing()
            || self.eyes.popup_open
            || self.face_done.is_some()
            || self.ask.leaving()
            || self.logtime.snap.currently_locked;
        if self.focused && !self.hidden && !self.busy && !self.update_busy && !taken {
            self.welcome = Some(welcome::Welcome::news(self.island_on()));
        }
    }

    /// A tour has the person's attention, and the island keeps out of it:
    /// the intro until it's done, What's new only while it's in front.
    pub(in crate::app) fn toured(&self) -> bool {
        self.welcome
            .as_ref()
            .is_some_and(|w| !w.news || self.focused && !self.hidden)
    }

    /// Something else was asked for while What's new was up: it's over.
    pub(in crate::app) fn end_news(&mut self) {
        if self.welcome.as_ref().is_some_and(|w| w.news) {
            self.news_seen();
            self.drop_tour();
        }
    }

    /// The What's new tour was shown: never by itself again.
    fn news_seen(&mut self) {
        if self.c.news_revision < sauron::config::NEWS_REVISION {
            self.c.news_revision = sauron::config::NEWS_REVISION;
            self.save_quietly();
        }
    }

    /// Close the tour on screen: blurred out, or at once with Reduce motion.
    fn leave_welcome(&mut self) -> Task<Msg> {
        if self.calm() {
            self.tour_closed();
            return Task::none();
        }
        match self.welcome.as_mut() {
            Some(w) if w.leaving.is_none() && !w.snapping => {
                // Snapshot the window first, then blur it out.
                w.snapping = true;
                on_window(|id| iced::window::screenshot(id).map(Msg::WelcomeShot))
            }
            _ => Task::none(),
        }
    }

    /// Take the welcome screen away once it has faded out.
    pub(in crate::app) fn drop_left_welcome(&mut self) {
        if self.welcome.as_ref().is_some_and(welcome::Welcome::gone) {
            self.tour_closed();
        }
    }

    /// The tour was closed by the person: it's gone, and the island lights
    /// up where it sits.
    fn tour_closed(&mut self) {
        self.drop_tour();
        self.island_here();
    }

    /// The tour makes way for something else: only gone. The island says
    /// nothing, and What's new isn't marked as seen (see
    /// [`end_news`](Self::end_news)).
    pub(in crate::app) fn drop_tour(&mut self) {
        self.welcome = None;
    }
}
