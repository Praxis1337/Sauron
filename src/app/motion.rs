//! Whether anything on screen is moving, so the app asks for frames only
//! then.

use super::{App, Guide, Modal};
use sauron::cli::Tab;
use std::time::Duration;

/// Page, Settings section, palette and segment transitions.
const TRANSITION: Duration = Duration::from_millis(280);
/// A switch flipping, alone or with a security level change.
const SWITCH_SLIDE: Duration = Duration::from_millis(260);
/// The palette and popups wait this long for the page's picture.
const POPUP_HOLD: Duration = Duration::from_millis(300);
/// A "Copied" label's 1.8 s, plus one frame past the label.
const COPIED_LABEL_HOLD: Duration = Duration::from_millis(1900);

impl App {
    /// Whether anything on screen is moving. Animations only run while the
    /// window has focus, so a backgrounded Sauron costs no redraws.
    ///
    /// Keep the order of the terms: `focus_animating` refreshes the graph
    /// cache, so it must not run earlier or more often than it does now.
    pub(super) fn animating(&self) -> bool {
        // A window shown again counts its first frames (`App::page_due`).
        if !self.hidden && self.page_still_due() {
            return true;
        }
        // In Settings, the new marks glint for a while; a hidden window
        // draws none of it.
        if self.tab == Tab::Settings && !self.hidden {
            if self.new_marks_glinting() {
                return true;
            }
            // The island in Settings' preview grows into what it shows.
            if self.settings_section == super::types::section::ISLAND
                && !self.calm()
                && self.island_preview.1.elapsed() < super::desktop_clock::GROWS_FOR
            {
                return true;
            }
        }
        if !self.focused {
            return false;
        }
        // Reduce motion: transitions jump to their end, so only what keeps
        // time (timed labels, holds, delays) or shows work going on needs
        // frames.
        let calm = self.calm();
        self.overlay_settling(calm)
            || (!calm && self.transition_playing())
            || (self.tab == Tab::Home && self.home_animating())
            || ((self.tab == Tab::Focus || self.tab == Tab::Notes) && self.focus_animating())
            // Leaving fades it out; with Reduce motion it never leaves.
            || self.welcome.as_ref().is_some_and(|w| !calm || w.leaving.is_some())
            || (!calm
                && self.tab == Tab::Vault
                && (self.vault_lights.moving(std::time::Instant::now())
                    || self.vault_side_moving()))
            || self.work_showing(calm)
            || self.feedback_showing(calm)
    }
    /// When the popup on screen began to show: when it opened, or later,
    /// when the page's picture was asked for (a window shown again draws
    /// its page first). Its fade counts from the same moment
    /// (`App::backdrop_fade`), so frames last as long as the fade does.
    fn popup_began(&self) -> std::time::Instant {
        self.backdrop
            .since
            .map_or(self.opened, |since| since.max(self.opened))
    }
    /// The palette or a popup has just opened, or the sidebar is moving.
    fn overlay_settling(&self, calm: bool) -> bool {
        self.palette
            .as_ref()
            .is_some_and(|p| p.at.elapsed() < TRANSITION)
            // The palette and popups wait a moment for the page's picture,
            // then need a frame to show.
            || (self.modal.is_some() && self.popup_began().elapsed() < POPUP_HOLD)
            || if calm {
                self.side.waiting()
            } else {
                self.side.busy()
            }
    }
    /// A short transition is playing. Reduce motion skips all of these.
    fn transition_playing(&self) -> bool {
        self.tab_changed.elapsed() < TRANSITION
            || self.palette.as_ref().is_some_and(|p| {
                p.moved_at.elapsed().as_secs_f32() < super::update::palette::MOVE_SECS
            })
            || self.palette_closing.as_ref().is_some_and(|(_, at)| {
                at.elapsed().as_secs_f32() < super::update::palette::CLOSE_SECS
            })
            || self.section_changed.elapsed() < TRANSITION
            || self
                .flipped
                .as_ref()
                .is_some_and(|(_, at)| at.elapsed() < SWITCH_SLIDE)
            || self
                .preset_changed
                .as_ref()
                .is_some_and(|(_, at)| at.elapsed() < SWITCH_SLIDE)
            || self
                .segment_moved
                .is_some_and(|(_, _, at)| at.elapsed() < TRANSITION)
            // Log time: the week chart morphing to a new week start, and the
            // timeline sliding between Session and Full day.
            || (self.tab == Tab::LogTime
                && (self.tab_changed.elapsed() < Duration::from_millis(950)
                    || self.logtime.week_changed_at.elapsed() < Duration::from_millis(660)))
            || self.logtime.view_changed_at.elapsed() < Duration::from_millis(360)
            || (self.tab == Tab::Eyes && self.eyes.looks.moving())
            || self
                .feed
                .front()
                .is_some_and(|f| f.born.elapsed() < Duration::from_millis(400))
            || self.update_anim_at.elapsed() < Duration::from_millis(350)
            || (self.tab == Tab::Settings
                && self.settings_section == super::types::section::GENERAL
                && self.update_release.is_some()
                && self.update_glow().1)
            || self
                .halo
                .is_some_and(|(_, since, _)| since.elapsed() < super::halo::SETTLES)
            || (matches!(self.modal, Some(Modal::FaceSetup(_)))
                && self.opened.elapsed() < super::halo::SETTLES)
            || self.face_done.is_some()
            || self.ask.moving()
            || self.said.as_ref().is_some_and(|said| said.moving())
            // The setup's little stories move the whole time it's open.
            || matches!(
                self.modal,
                Some(Modal::BrowserSetup(_) | Modal::LogTimeSetup(_))
            )
            // A detector tile flashing after its alert.
            || self
                .flash
                .is_some_and(|(_, t)| t.elapsed() < Duration::from_secs(3))
    }
    /// The light round General's Update button (0 to 1), and whether it still
    /// moves: it breathes as the page opens, then stays lit.
    pub(super) fn update_glow(&self) -> (f32, bool) {
        let open_for = self.tab_changed.max(self.section_changed).elapsed();
        let breaths = open_for.as_secs_f32() / 2.2;
        if self.calm() || breaths >= 1.5 {
            return (1., false);
        }
        (0.5 - 0.5 * (breaths * std::f32::consts::TAU).cos(), true)
    }
    /// Work is going on: a job, an update, the phone, encrypting.
    fn work_showing(&self, calm: bool) -> bool {
        self.busy
            || self.ask.working()
            || self.update_busy
            || self.update_checking
            // Reduce motion holds the phone's pictures still, but for the
            // ones that mean "waiting on the phone".
            || self.phone.as_ref().is_some_and(|run| {
                use sauron::phone::Stage;
                !calm
                    || matches!(
                        run.stage,
                        Stage::Preparing | Stage::Connecting | Stage::Approve
                    )
                    || (run.stage == Stage::Qr && run.qr.is_none())
            })
            || (!calm && matches!(self.modal, Some(Modal::PhoneSetup(_))))
            // Encrypting shows a spinner.
            || matches!(self.modal, Some(Modal::BrowserSetup(Guide::Working)))
    }
    /// Short-lived feedback: Share's refresh, "Copied" labels, the Home
    /// Share card and items being locked.
    fn feedback_showing(&self, calm: bool) -> bool {
        self.share
            .last_refresh
            .is_some_and(|at| at.elapsed() < Duration::from_millis(1300))
            || self
                .share
                .pin_copied_at
                .is_some_and(|at| at.elapsed() < COPIED_LABEL_HOLD)
            || self
                .share
                .copied_text
                .is_some_and(|(_, at)| at.elapsed() < COPIED_LABEL_HOLD)
            || self
                .discord_copied_at
                .is_some_and(|at| at.elapsed() < COPIED_LABEL_HOLD)
            // Reduce motion holds the Share card still, but for its bars
            // that can't tell how far along they are and the Done label's
            // time.
            || (self.tab == Tab::Home
                && if calm {
                    self.share.home_waiting()
                } else {
                    self.share.home_animating()
                })
            || !self.locking.is_empty()
    }
}
