//! Message routing: update() wraps update_inner(), which sends each Msg
//! group to its handler module.

mod ask;
mod browsers;
pub(super) mod eyes;
mod face;
pub(in crate::app) use face::PASS_FIELD;
pub(super) mod focus;
mod gocryptfs;
mod home;
mod logs;
pub(super) mod logtime;
mod monitoring;
pub(super) mod palette;
mod phone;
mod settings;
pub(super) mod share;
pub(super) mod sidebar;
mod tours;
pub(in crate::app) mod updates;
mod vault;
pub(super) use monitoring::IgnoredTally;
#[cfg(test)]
pub(super) use monitoring::{SUMMARY_EVENT, SUMMARY_EVERY};

use super::view::ask::AskMsg;
use super::{
    off_runtime_result, on_window,
    types::{section, Backdrop, FramesDue},
    welcome, App, LogTimeStep, Modal, Msg,
};
use iced::Task;
use sauron::{cli::Tab, config::ThemeMode};
use std::time::{Duration, Instant};

impl App {
    pub fn update(&mut self, msg: Msg) -> Task<Msg> {
        // Motion helpers read this; it may change while handling `msg`.
        super::view::set_calm(self.calm());
        let frame = matches!(msg, Msg::Frame);
        // An update never restarts Sauron in the middle of this.
        if self.update_depth == 0 {
            self.update_door.hold();
        }
        // A handler may send messages of its own, through here again.
        self.update_depth += 1;
        let mut task = self.update_inner(msg);
        if self.update_depth == 1 {
            if let Some(open) = self.open_waiting_browser() {
                task = Task::batch([task, open]);
            }
        }
        self.update_depth -= 1;
        // Before the popup's picture: a window shown again has its page back.
        let shown = self.follow_window();
        self.follow_face_done(Instant::now());
        self.follow_question(Instant::now(), frame);
        self.follow_said(Instant::now());
        self.follow_vault_lights(Instant::now());
        if !frame {
            self.follow_vault_side(Instant::now());
            self.follow_eyes(Instant::now());
        }
        self.sync_news();
        super::view::set_calm(self.calm());
        let backdrop = self.sync_backdrop();
        let desk = self.sync_on_screen();
        let install = self.install_when_free();
        let card = self.sync_update_card();
        let face = self.sync_face_saved();
        let share = (!frame).then(|| self.follow_share(Instant::now()));
        self.sync_clock();
        let more = [shown, backdrop, desk, install, card, face, share.flatten()];
        if more.iter().all(Option::is_none) {
            return task;
        }
        Task::batch([task].into_iter().chain(more.into_iter().flatten()))
    }

    /// Keep `hidden` in step with what this message asked of the window.
    /// A hide waits for the window to be gone (`Msg::WindowHidden`); a show
    /// brings the page back at once, before the window maps. Shown again,
    /// the vault is read at once (hidden, it was read only now and then),
    /// and a popup that opened meanwhile gets the blurred page behind it
    /// now, fading in as if it had just opened.
    fn follow_window(&mut self) -> Option<Task<Msg>> {
        self.hiding = super::system::take_window_ask()?;
        if self.hiding {
            self.hides_pending += 1;
            return None;
        }
        if !std::mem::replace(&mut self.hidden, false) {
            return None;
        }
        // Frames of the page must be drawn before its picture is taken.
        self.page_due = Some(FramesDue::new());
        if self.modal.is_some() && self.backdrop.seen != Some(self.opened) {
            self.opened = Instant::now();
        }
        Some(self.refresh_vault_in_background())
    }

    /// A hide reached the window. The page sleeps only if no show was
    /// asked since and no later hide is still on its way (that one's
    /// window would still be on screen).
    fn window_hidden(&mut self) {
        self.hides_pending = self.hides_pending.saturating_sub(1);
        if self.hiding && self.hides_pending == 0 {
            self.hidden = true;
            // Closed with its window: seen.
            self.end_news();
        }
    }

    /// Closing Sauron would lose something typed in Focus or Notes that
    /// can't be saved: why, once. Asked again soon after, it closes.
    fn would_lose_words(&mut self) -> Option<String> {
        let asked = self.focus.quit_asked.take();
        if asked.is_some_and(|at| at.elapsed() < Duration::from_secs(30)) {
            return None;
        }
        let why = self.focus_cannot_save()?;
        self.focus.quit_asked = Some(Instant::now());
        Some(why)
    }

    /// Sauron ends on its own, for Turn off or an update's restart: stop
    /// what runs beside the window and save what waits, before it closes.
    fn close_for_good(&mut self) {
        // First, and from here rather than through Log time (which may not
        // have started): the window's loop ending is then a quit, never a
        // logout, even should the display go meanwhile.
        sauron::shutdown::quitting();
        sauron::instance::stop_listening();
        // An update still downloading ends, and doesn't bring Sauron back.
        self.update_door.shut();
        sauron::updates::clean_up();
        sauron::vault::face::forget_look();
        self.clear_pass_grace();
        // The island stops, and GNOME's banners come back on a thread of
        // their own while the rest closes: the exit's hooks find little
        // left to do, so the copy an update started takes over sooner.
        self.shutdown_clock();
        self.eyes.overlay.shutdown();
        self.flush_before_exit();
    }

    /// Whether a window shown again hasn't drawn its page yet: its picture
    /// would be the empty frame drawn while hidden.
    pub(super) fn page_still_due(&self) -> bool {
        self.page_due.is_some_and(|d| d.waiting())
    }

    /// Settings › Island's preview, and the tours, show the island over the
    /// wallpaper, in GNOME's top bar: both looked at off the window's thread each
    /// time that section comes on screen (see [`super::types::IslandDesk`]).
    /// The first time, the island's painter reads its fonts there too.
    /// (Tests don't run `gsettings`.)
    fn sync_island_desk(&mut self) -> Option<Task<Msg>> {
        use super::desktop_clock::{self as island, Desk, GnomeClock};
        if cfg!(test) {
            return None;
        }
        let settings = self.tab == Tab::Settings && self.settings_section == section::ISLAND;
        let toured = self.welcome.as_ref().is_some_and(|w| w.island);
        let on_screen = !self.hidden && (settings || toured);
        let had = self.island_desk.due(on_screen, Instant::now())?;
        let look = Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    let clock = GnomeClock::read();
                    (island::wallpaper_small(ISLAND_DESK, had.as_ref()), clock)
                })
                .await
                .unwrap_or((Desk::Failed, None))
            },
            |(desk, clock)| Msg::IslandDesk(desk, clock),
        );
        if !island::preview_needs_warming() {
            return Some(look);
        }
        // On its own, so the island shows without waiting for the wallpaper.
        let warm = Task::perform(tokio::task::spawn_blocking(island::warm_preview), |_| {
            Msg::Nothing
        });
        Some(Task::batch([warm, look]))
    }

    /// What follows the page on screen, once the whole message is handled:
    /// a handler's own messages (`Msg::IslandSettings` sends `Msg::Tab`,
    /// then `Msg::SettingsSection`) pass through pages nobody sees, which
    /// must not count as shown.
    fn sync_on_screen(&mut self) -> Option<Task<Msg>> {
        if self.update_depth > 0 {
            return None;
        }
        self.sync_share_visible();
        self.sync_new_marks();
        self.sync_island_desk()
    }

    /// This post is announced for the Share page only while it's on screen,
    /// however it was left (Receive on announces it by itself).
    fn sync_share_visible(&mut self) {
        let visible = self.tab == Tab::Share && !self.hidden;
        if visible != self.share.told_visible.is_some()
            && self
                .share
                .send_cmd(sauron::share::ShareCmd::SetVisible(visible))
        {
            self.share.told_visible = visible.then(Instant::now);
        }
    }

    /// The Settings section on screen has its "New" marks seen, once it's
    /// on screen: saved at once (so a quit or a logout keeps it), and still
    /// shown for the rest of that visit. The visit ends when Settings is
    /// left, however it's left, or its window hidden: shown again, marks
    /// seen before are gone. Nothing is seen under the intro or a popup;
    /// it waits for them to close.
    fn sync_new_marks(&mut self) {
        if self.tab != Tab::Settings || self.hidden {
            self.marks_seen_now = 0;
            return;
        }
        if self.welcome.is_some() || self.modal.is_some() {
            return;
        }
        let s = self.settings_section;
        if self.new_marks_in(s) && self.c.see_new_marks(s) {
            self.marks_seen_now |= sauron::config::new_marks_bit(s).unwrap_or(0);
            self.save_quietly();
        }
    }

    /// The first popup over a page asks for a blurred picture of it, to sit
    /// behind every popup until the last one closes. One popup leading to
    /// another keeps it: a new picture would have the old popup in it.
    fn sync_backdrop(&mut self) -> Option<Task<Msg>> {
        // What floats over the page: a popup, or else the command palette
        // (kept while it fades out).
        let key = match (&self.modal, &self.palette) {
            (Some(_), _) => self.opened,
            (None, Some(p)) => p.at,
            (None, None)
                if self.palette_showing() || self.face_done.is_some() || self.ask.leaving() =>
            {
                return None
            }
            (None, None) => {
                self.backdrop = Backdrop::default();
                return None;
            }
        };
        // A hidden window draws nothing, so its picture would be empty:
        // taken once the window shows again (see `follow_window`).
        if self.hidden || self.page_still_due() {
            return None;
        }
        if self.backdrop.seen == Some(key) {
            return None;
        }
        self.backdrop.seen = Some(key);
        if self.backdrop.since.is_some() {
            return None;
        }
        let at = Instant::now();
        self.backdrop.since = Some(at);
        Some(blurred_page(at))
    }

    fn update_inner(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            // While the palette is open, Tab moves through its rows instead
            // of moving keyboard focus behind the panel.
            Msg::Focus(back) if self.palette.is_some() => {
                return self.update(Msg::PaletteMove(if back { -1 } else { 1 }));
            }
            Msg::Focus(true) => return iced::widget::operation::focus_previous(),
            Msg::Focus(false) => return iced::widget::operation::focus_next(),
            Msg::Nothing => (),
            Msg::Frame => {
                if let Some(due) = &mut self.page_due {
                    due.tick();
                }
                self.drop_left_welcome();
                self.home_frame();
                self.focus_open_held_folder();
                self.poll_scan();
                self.poll_recognised();
            }
            Msg::WelcomeNext
            | Msg::WelcomeBack
            | Msg::WelcomeAgree
            | Msg::WelcomeDone
            | Msg::WelcomeIsland
            | Msg::ShowNews
            | Msg::WelcomeShot(..)
            | Msg::WelcomeBlurred(..) => return self.handle_tour(msg),
            Msg::WindowFocus(v) => {
                self.focused = v;
                // Focused, it's on screen (shown some other way than
                // ShowWindow: a notification, an alert).
                self.attendo.window_shown |= v;
                // The button may come up outside the window, unseen: let go
                // of anything being carried instead of leaving it stuck.
                if !v {
                    self.vault_lights.settle();
                    self.focus.settle_lights();
                    // A task card goes back, as with Esc; a held press is
                    // no click; a moved widget lands where it is.
                    self.focus.drag = None;
                    self.focus.note_drag = None;
                    self.home.press = None;
                    self.share.room.pull = None;
                    if self.home.drag.is_some() {
                        return self.update(Msg::HomeRelease);
                    }
                }
            }
            Msg::NotificationFailed(true) => {
                self.notice =
                    "Desktop notification delivery failed. Check the connection feed.".into()
            }
            Msg::NotificationFailed(false) => (),
            Msg::ShowSettings => {
                self.end_news();
                return Task::batch([
                    self.update(Msg::Tab(Tab::Settings)),
                    self.update(Msg::ShowWindow),
                ]);
            }
            Msg::ShowWindow => {
                self.focused = true;
                self.attendo.window_shown = true;
                return super::show_window();
            }
            Msg::WindowHidden => self.window_hidden(),
            // Closing the window keeps Sauron running in the background;
            // only Settings → General → Turn off Sauron stops it.
            Msg::Background => {
                self.focused = false;
                self.attendo.window_shown = false;
                if self.ui_dirty_at.take().is_some() {
                    self.save();
                }
                return super::hide_window();
            }
            Msg::Quit => {
                // Turning it off ends an update's download too, asked for or
                // not; only one that is restarting Sauron already goes on.
                if !self.update_door.taken() && !self.busy {
                    if let Some(why) = self.would_lose_words() {
                        // Where it was typed, so it can be copied.
                        let notes = self.focus.notes_dirty.is_some();
                        let go = self.update(Msg::Tab(if notes { Tab::Notes } else { Tab::Focus }));
                        self.notice = format!("{why} Turn off again to close without it.");
                        return go;
                    }
                    self.close_for_good();
                    self.log(
                        "monitor_stopped",
                        "Sauron stopped; monitoring ends until it starts again.",
                    );
                    return on_window(iced::window::close);
                }
            }
            Msg::IslandSettings => {
                let close = self.update(Msg::Close);
                let go = self.update(Msg::Tab(Tab::Settings));
                let section = self.update(Msg::SettingsSection(section::ISLAND));
                return Task::batch([close, go, section]);
            }
            Msg::ShowShortcuts => {
                if self.modal.is_some() || self.welcome.is_some() {
                    return Task::none();
                }
                if self.palette.is_some() {
                    self.palette_dismiss();
                }
                let go = self.update(Msg::Tab(Tab::Settings));
                let section = self.update(Msg::SettingsSection(section::KEYBOARD));
                return Task::batch([go, section]);
            }
            Msg::SettingsSection(i) => {
                let mut top = Task::none();
                if self.settings_section != i {
                    top = iced::widget::operation::snap_to(
                        crate::app::view::settings_scroll(),
                        iced::widget::scrollable::RelativeOffset::START,
                    );
                    self.section_changed = Instant::now();
                    // The island's preview starts from the island itself.
                    self.island_preview = (super::types::IslandRow::Show, Instant::now());
                }
                self.settings_section = i;
                self.refresh_settings_trash();
                return top;
            }
            Msg::Tab(t) => {
                if t != Tab::Home {
                    self.home_customize(false);
                }
                let mut top = Task::none();
                if self.tab != t {
                    top = iced::widget::operation::snap_to(
                        crate::app::view::page_scroll(),
                        iced::widget::scrollable::RelativeOffset::START,
                    );
                    self.tab_changed = Instant::now();
                    self.side_visit(self.tab, t);
                    (self.home.hover, self.logtime.hover_bar) = (None, None);
                    // The island's preview starts from the island itself.
                    if t == Tab::Settings {
                        self.island_preview = (super::types::IslandRow::Show, Instant::now());
                    }
                }
                self.tab = t;
                self.notice.clear();
                self.side_query.clear();
                self.side_search_open = false;
                if t == Tab::LogTime && !self.c.logtime_setup_seen && self.modal.is_none() {
                    self.open(Modal::LogTimeSetup(LogTimeStep::Start));
                }
                if t == Tab::Focus {
                    self.ensure_focus_loaded();
                    self.focus.part = super::focus::Part::Tasks;
                }
                if t != Tab::Notes {
                    self.focus_end_naming();
                    self.focus_end_folder_rename();
                    // Focus shows why a name was refused; elsewhere it's here.
                    if let Some(why) = self.focus.name_refused.take() {
                        if t != Tab::Focus {
                            self.notice = why;
                        }
                    }
                    self.focus.context = None;
                    self.focus.new_menu = false;
                    self.focus.end_folder_rename();
                }
                if t == Tab::Notes {
                    self.ensure_focus_loaded();
                    self.focus.part = super::focus::Part::Notes;
                }
                if t == Tab::Settings {
                    self.refresh_settings_trash();
                }
                if t == Tab::Vault {
                    return Task::batch([top, self.refresh_browsers()]);
                }
                return top;
            }
            Msg::VaultMore => self.vault_more = !self.vault_more,
            Msg::NextNotice => self.vault_notice = self.vault_notice.wrapping_add(1),
            Msg::SaidSeen => {
                self.said = None;
                self.notice.clear();
            }
            Msg::SelectVault(pick) => {
                self.vault_more = false;
                self.vault_selected = Some(pick);
            }
            Msg::OpenUrl(url) => {
                return Task::perform(
                    off_runtime_result("open url", move || {
                        let status = sauron::tools::command("xdg-open")
                            .arg(url)
                            .status()
                            .map_err(|e| format!("Could not open {url}: {e}"))?;
                        if status.success() {
                            Ok(())
                        } else {
                            Err(format!("Open {url} in your browser."))
                        }
                    }),
                    Msg::BackupOpened,
                );
            }
            // Esc closes the quick switcher or command palette first; the
            // arrow keys move in it.
            Msg::Close if self.palette.is_some() => self.palette_dismiss(),
            // The sheet of a face unlock that's done is in front of whatever
            // else Esc or a click would close.
            Msg::Close if self.face_done.is_some() => {
                self.face_done = None;
                super::halo::forget();
            }
            Msg::Close if self.ask.leaving() => self.ask.dismiss(),
            Msg::SideArrow(step) if self.palette.is_some() => {
                return self.update(Msg::PaletteMove(step));
            }
            Msg::PaletteOpen
            | Msg::PaletteQuery(_)
            | Msg::PaletteMove(_)
            | Msg::PaletteSubmit
            | Msg::PalettePick(_)
            | Msg::PaletteClose => return self.handle_palette(msg),
            // Esc in the sidebar's search clears it first.
            Msg::Close
                if crate::app::NEW_SIDEBAR
                    && self.modal.is_none()
                    && (self.side_search_open
                        || !self.side_query.is_empty()
                        || self.side.focused
                        || self.side.panel) =>
            {
                self.side_query.clear();
                self.side_search_open = false;
                self.side.panel = false;
                return self.side_blur();
            }
            // Waiting for the phone: Close stops that first.
            Msg::Close if self.phone.is_some() => self.phone = None,
            Msg::Close if self.welcome.as_ref().is_some_and(|w| w.leaving.is_none()) => {
                return self.update(Msg::WelcomeDone);
            }
            Msg::Close if self.modal.is_none() && self.home.editing => {
                self.home_customize(false);
            }
            // Esc while carrying a task card puts it back.
            Msg::Close if self.focus.drag.is_some() => self.focus.drag = None,
            // Esc puts a carried note back, then closes a Notes menu, then
            // stops naming a new note.
            Msg::Close if self.focus.note_drag.is_some() => self.focus.note_drag = None,
            Msg::Close if self.focus.new_menu || self.focus.context.is_some() => {
                if self.focus.new_menu {
                    self.focus.new_menu = false;
                    self.focus.new_menu_at = Instant::now();
                }
                self.focus.context = None;
            }
            Msg::Close if self.modal.is_none() && self.focus.adding_folder => {
                return self.update(Msg::Flow(focus::FocusMsg::StartAddFolder(false)));
            }
            Msg::Close if self.modal.is_none() && self.focus.renaming_folder.is_some() => {
                return self.update(Msg::Flow(focus::FocusMsg::FolderRenameCancel));
            }
            Msg::Close if self.modal.is_none() && self.focus.naming => {
                return self.update(Msg::Flow(focus::FocusMsg::NamingCancel));
            }
            Msg::Close
                if self.modal.is_none() && self.tab == Tab::Notes && self.focus.trash_open =>
            {
                self.focus.trash_open = false;
                self.focus.trash_armed = None;
            }
            // Esc on the Share page closes what's open there, one thing at
            // a time.
            Msg::Close
                if self.modal.is_none()
                    && self.tab == Tab::Share
                    && self.share.next_to_close().is_some() =>
            {
                if let Some(close) = self.share.next_to_close() {
                    return self.update(close);
                }
            }
            // Esc on a new card is its Cancel. Only where it shows, and with
            // no more than a title in it: from another page, or with a
            // description typed, it stays.
            Msg::Close
                if self.modal.is_none() && self.tab == Tab::Focus && self.focus.only_a_title() =>
            {
                return self.update(Msg::Flow(focus::FocusMsg::CancelInlineTitle));
            }
            // The same as the editor's own close: keep a step being typed,
            // drop a new task left without a title.
            Msg::Close if self.modal.is_none() && self.focus.task_editor.is_some() => {
                return self.update(Msg::Flow(focus::FocusMsg::CloseTaskEditor));
            }
            // Esc does what these popups' Cancel does: go back a step.
            Msg::Close if self.ask_steps_back() && !self.busy => {
                return self.update(Msg::Ask(AskMsg::Back));
            }
            Msg::Close
                if matches!(self.modal, Some(Modal::ForgetFace | Modal::ResetFace))
                    && !self.busy =>
            {
                return self.update(Msg::FaceSettings);
            }
            Msg::Close if matches!(self.modal, Some(Modal::ResetKeyring(..))) && !self.busy => {
                return self.update(Msg::ResetKeyringBack);
            }
            Msg::Close if matches!(self.modal, Some(Modal::WarnAddFolder(..))) && !self.busy => {
                return self.update(Msg::SkipAddFolder);
            }
            Msg::Close => {
                // Not while an update installs: Sauron restarts at its end.
                if !self.busy && !self.update_blocks() {
                    if matches!(self.modal, Some(Modal::LogTimeSetup(_)))
                        && !self.c.logtime_setup_seen
                    {
                        self.c.logtime_setup_seen = true;
                        self.save();
                    }
                    // Not opened after all: nor is a second link for it.
                    if let Some((id, _)) = self.pending_browser.take() {
                        self.waiting_browser.retain(|(waiting, _)| *waiting != id);
                    }
                    // Closing "Was this you?" is a no; cancelling a face
                    // unlock drops what its check nearly matched.
                    if matches!(self.modal, Some(Modal::LearnLook))
                        || matches!(self.modal, Some(Modal::Pass(mode)) if mode.decrypting())
                    {
                        sauron::vault::face::forget_look();
                    }
                    if matches!(self.modal, Some(Modal::FaceChanged)) {
                        self.face_change_answered();
                    }
                    let was_alert = Self::is_alert(self.modal.as_ref());
                    let alert = self.modal.as_ref().and_then(|m| self.alert_seen(m));
                    self.next();
                    if was_alert {
                        self.answered(alert);
                        if !Self::is_alert(self.modal.as_ref()) {
                            self.unseen = 0;
                        }
                    }
                }
            }
            Msg::TitlePress => {
                let double = self
                    .last_title_press
                    .is_some_and(|t| t.elapsed() < Duration::from_millis(400));
                self.last_title_press = Some(Instant::now());
                return if double {
                    self.last_title_press = None;
                    on_window(iced::window::toggle_maximize)
                } else {
                    on_window(iced::window::drag)
                };
            }
            Msg::Minimize => {
                self.focused = false;
                return on_window(move |id| iced::window::minimize(id, true));
            }
            Msg::ToggleMaximize => return on_window(iced::window::toggle_maximize),
            Msg::TrafficHover(v) => self.traffic_hover = v,
            Msg::SideQuery(..)
            | Msg::SideSearch
            | Msg::SideSubmit
            | Msg::SideSearchClose
            | Msg::SidePin(..)
            | Msg::SideSection(..)
            | Msg::SideHover(..)
            | Msg::SideProbe
            | Msg::SideFocused(_)
            | Msg::SideRelease
            | Msg::SideArrow(_)
            | Msg::SideRun(_)
            | Msg::SideCtrl(_)
            | Msg::SideJump(_)
            | Msg::SideDragStart(_)
            | Msg::SideDragMove(_)
            | Msg::SideDragEnd
            | Msg::SideIcons(_) => {
                if !crate::app::NEW_SIDEBAR {
                    return Task::none();
                }
                return self.handle_sidebar(msg);
            }
            // Back and forward between pages work with either sidebar.
            Msg::SideBack | Msg::SideForward => return self.handle_sidebar(msg),
            Msg::StartResize => {
                // The window manager runs the resize, like a framed window's
                // corner: it sends sizes only as fast as the window can draw them.
                return on_window(|id| {
                    iced::window::drag_resize(id, iced::window::Direction::SouthEast)
                });
            }
            Msg::Resized(size) => {
                // The picture behind a popup no longer fits: only the tint.
                if self.window_size != size {
                    self.backdrop.image = None;
                }
                self.window_size = size;
                if self.c.ui.set_window_size(size.width, size.height) {
                    self.ui_dirty_at = Some(Instant::now());
                }
            }
            Msg::Status(area) => self.open(Modal::Status(area)),
            Msg::ShowDiscord => self.open(Modal::Discord),
            Msg::ShowHowKept => self.open(Modal::HowKept),
            Msg::ShowStop => {
                if !self.busy {
                    self.refresh_vault();
                    self.open(Modal::StopEncrypting);
                }
            }
            Msg::CopyDiscordLink => {
                self.discord_copied_at = Some(Instant::now());
                return iced::clipboard::write(super::DISCORD_INVITE.to_owned());
            }
            Msg::EyeDimToggle(..)
            | Msg::EyeDimLevel(..)
            | Msg::EyePull(..)
            | Msg::EyeLetGo
            | Msg::EyeLater(..)
            | Msg::EyeTint(..)
            | Msg::EyeMore(..)
            | Msg::EyeColours(..)
            | Msg::EyeReminderToggle(..)
            | Msg::EyeInterval(..)
            | Msg::EyePostpone(..)
            | Msg::EyeTakeBreakNow
            | Msg::EyeBreakClosed(..)
            | Msg::EyeWarningClosed(..)
            | Msg::EyeShowInfo => return self.handle_eyes(msg),
            Msg::Flow(m) => return self.handle_focus(m),
            Msg::HomeCustomize(..)
            | Msg::HomeHover(..)
            | Msg::HomePress(..)
            | Msg::HomeEdge(..)
            | Msg::HomeMove(..)
            | Msg::HomeRelease
            | Msg::HomeShape(..)
            | Msg::HomeHide(..)
            | Msg::HomeAdd(..)
            | Msg::HomeReset
            | Msg::HomeTidy => return self.handle_home(msg),
            Msg::AskDevBuilds
            | Msg::CheckUpdates
            | Msg::ShowUpdates
            | Msg::AutoCheckUpdates
            | Msg::UpdatesChecked(..)
            | Msg::UpdateCard(..)
            | Msg::UpdateLater
            | Msg::DownloadUpdate
            | Msg::UpdateDownloaded(..) => return self.handle_updates(msg),
            Msg::InstallGocryptfs
            | Msg::UpdateGocryptfs
            | Msg::GocryptfsInstalled(..)
            | Msg::GocryptfsChecked(..) => return self.handle_gocryptfs(msg),
            Msg::RulePort(..)
            | Msg::RuleLabel(..)
            | Msg::SaveRule
            | Msg::DropRule(..)
            | Msg::IgnoreHost(..)
            | Msg::IgnoreLabel(..)
            | Msg::SaveIgnoreRule
            | Msg::DropIgnoreRule(..)
            | Msg::Toggle(..)
            | Msg::Preset(..)
            | Msg::StatusSettings
            | Msg::SetAccent(..)
            | Msg::SetTheme(..)
            | Msg::PinFavoriteAndStartup
            | Msg::FavoriteAndStartupDone(..) => return self.handle_settings(msg),
            Msg::Sessions(..)
            | Msg::Foreign(..)
            | Msg::Login(..)
            | Msg::Processes(..)
            | Msg::Tick
            | Msg::VaultRead(..)
            | Msg::Network { .. }
            | Msg::Simulate
            | Msg::Ack
            | Msg::AckArea(_)
            | Msg::DismissAlerts
            | Msg::ResumeChecks
            | Msg::WatchArea(_)
            | Msg::ShowActivity
            | Msg::Screenshot(..)
            | Msg::Devices(..)
            | Msg::AlertClosed(..) => return self.handle_monitoring(msg),
            Msg::LockAll
            | Msg::ClearPassGrace
            | Msg::LockItem(..)
            | Msg::LockBusyCheck(..)
            | Msg::DismissBanner
            | Msg::UnlockItem(..)
            | Msg::UnprotectItem(..)
            | Msg::StartedFresh(..)
            | Msg::RemoveSelectPrompt
            | Msg::RemoveSelectToggle(..)
            | Msg::RemoveSelectConfirm
            | Msg::ItemLocked(..)
            | Msg::OpenFolder(..)
            | Msg::Path(..)
            | Msg::Remove(..)
            | Msg::ReviewBackup(..)
            | Msg::DeleteBackup(..)
            | Msg::BackupDeleted(..)
            | Msg::ClearFolderAsk(..)
            | Msg::FolderCleared(..)
            | Msg::BackupOpened(..)
            | Msg::EncryptionRemoved(..)
            | Msg::RemoveSkippingDamaged
            | Msg::Open(..)
            | Msg::Pass(..)
            | Msg::Again(..)
            | Msg::ChangePassword
            | Msg::CurrentPassword(..)
            | Msg::PasswordChanged(..)
            | Msg::FacePasswordForgotten(..)
            | Msg::RemoveAllPrompt
            | Msg::ErasePrompt
            | Msg::EraseText(..)
            | Msg::Reset(..)
            | Msg::Confirm
            | Msg::Done(..) => return self.handle_vault(msg),
            Msg::GuideAddTyped
            | Msg::ConfirmAddFolder(..)
            | Msg::SkipAddFolder
            | Msg::OpenBrowser(..)
            | Msg::OpenBrowserAnyway(..)
            | Msg::CloseUsers
            | Msg::BrowserClosed(..)
            | Msg::BrowserLocked(..)
            | Msg::ProtectBrowser(..)
            | Msg::BrowsersMeasured(..)
            | Msg::BrowserGuide(..)
            | Msg::GuideChooseFolder
            | Msg::GuideFolderChosen(..)
            | Msg::GuideDropFolder(..)
            | Msg::GuidePick(..)
            | Msg::GuideChecked(..)
            | Msg::GuideRecheck
            | Msg::GuideRunning(..)
            | Msg::GuideCloseBrowsers
            | Msg::GuideBack
            | Msg::GuideNext
            | Msg::GuideDone(..)
            | Msg::BackupReminder => return self.handle_browsers(msg),
            Msg::QuickFace
            | Msg::FaceSettings
            | Msg::FaceSetup
            | Msg::FinishFaceSetup
            | Msg::SetupNext
            | Msg::ProfileSecured(..)
            | Msg::ProfileRetry
            | Msg::ModelsReady(..)
            | Msg::CancelFaceDownload
            | Msg::FaceFacts
            | Msg::FaceStop
            | Msg::FaceUsePassword
            | Msg::FaceUnlock
            | Msg::KeyringUnlocked(..)
            | Msg::FaceEnroll
            | Msg::ForgetFacePrompt
            | Msg::FaceAgain
            | Msg::FaceAgainLater
            | Msg::ResetFacePrompt
            | Msg::ResetKeyringPrompt
            | Msg::ResetKeyringBack
            | Msg::UnlockKeyringInstead
            | Msg::KeyringReset(..)
            | Msg::FaceProfileChanged(..)
            | Msg::FaceTouched
            | Msg::FaceChecked(..)
            | Msg::FaceMakeSafe
            | Msg::FaceForget
            | Msg::LearnLook(..)
            | Msg::LookLearned(..)
            | Msg::FaceConfigured(..) => return self.handle_face(msg),
            Msg::QuickPhone
            | Msg::PhoneSetup
            | Msg::PhoneStepNext
            | Msg::PhoneStepBack
            | Msg::PhoneRemove
            | Msg::PhoneCancel
            | Msg::PhoneAgain
            | Msg::PhoneUse(..)
            | Msg::PhoneEvent(..)
            | Msg::PhonePassChecked(..)
            | Msg::PhoneSaved(..)
            | Msg::PhoneForgotten(..) => return self.handle_phone(msg),
            Msg::OldLogRemoved(..)
            | Msg::OpenAuditLog
            | Msg::BugReport
            | Msg::BugReportSaved(..) => return self.handle_logs(msg),
            Msg::ShareService(..)
            | Msg::ShareEvent(..)
            | Msg::ShareToggleReceive(..)
            | Msg::ShareRotatePin
            | Msg::ShareCopyPin
            | Msg::ShareChooseFiles
            | Msg::ShareChooseFolder
            | Msg::ShareFilesChosen(..)
            | Msg::ShareRemoveStaged(..)
            | Msg::ShareClearStaged
            | Msg::ShareFileHovered(..)
            | Msg::ShareFileDropped(..)
            | Msg::ShareAddHostChanged(..)
            | Msg::ShareAddHostSubmit
            | Msg::ShareRefreshPeers
            | Msg::ShareAskSend(..)
            | Msg::SharePinChanged(..)
            | Msg::ShareConfirmSend
            | Msg::ShareAccept(..)
            | Msg::ShareDecline(..)
            | Msg::ShareCancel(..)
            | Msg::ShareClearDone
            | Msg::ShareChooseSaveDir
            | Msg::ShareSaveDirChosen(..)
            | Msg::ShareToggleVaultEncrypt(..)
            | Msg::ShareVaultEnrolled(..)
            | Msg::ShareUnlockVault
            | Msg::ShareToggleTextMode(..)
            | Msg::ShareTextEdit(..)
            | Msg::ShareCopyText(..)
            | Msg::ShareRetry(..)
            | Msg::ShareTogglePeerSelect(..)
            | Msg::ShareClearPeerSelection
            | Msg::ShareSendSelected
            | Msg::SharePress(..)
            | Msg::SharePull(..)
            | Msg::ShareMenu(..)
            | Msg::ShareTextDone
            | Msg::ShareCodeTyped(..)
            | Msg::ShareAnswer(..)
            | Msg::ShareSeen(..)
            | Msg::ShareHush
            | Msg::ShareEveryone
            | Msg::ShareTransfers => return self.handle_share(msg),
            Msg::Backdrop(at, image) => {
                if self.backdrop.since == Some(at) {
                    self.backdrop.image = image;
                }
            }
            Msg::Attendo(command) => return self.attendo_command(command),
            Msg::AttendoAskDisconnect => {
                if self.attendo.days.is_empty() {
                    return self.attendo_command(super::attendo::Command::Disconnect);
                }
                self.open(Modal::AttendoDisconnect);
            }
            Msg::Ask(ask) => return self.handle_ask(ask),
            Msg::AttendoResult(result) => {
                self.attendo_result(result);
                // The setup carries on by itself.
                if self.attendo.view.linked
                    && matches!(
                        self.modal,
                        Some(Modal::LogTimeSetup(
                            LogTimeStep::Attendo | LogTimeStep::Week
                        ))
                    )
                {
                    self.modal = Some(Modal::LogTimeSetup(LogTimeStep::Done));
                }
                return self.attendo_tell();
            }
            Msg::SystemThemeChanged(mode) => match mode {
                iced::theme::Mode::Light => self.system_theme = ThemeMode::Light,
                iced::theme::Mode::Dark => self.system_theme = ThemeMode::Dark,
                // No preference: the GTK theme decides, and the look watch
                // follows that.
                iced::theme::Mode::None => (),
            },
            // Followed in the background, also while the window is hidden:
            // GNOME's settings are never read while the window waits.
            Msg::DesktopLook(look) => {
                self.system_theme = look.theme;
                self.system_calm = look.calm;
            }
            Msg::Clock(change) => {
                self.clock_slides(change);
                // The preview in Settings shows what was just changed.
                if let Some(row) = super::types::IslandRow::of(change) {
                    self.island_preview = (row, Instant::now());
                }
                return self.clock_event(super::desktop_clock::Event::Change(change));
            }
            Msg::IslandPreview(row) => {
                if self.island_preview.0 != row {
                    self.island_preview = (row, Instant::now());
                }
            }
            Msg::IslandDesk(desk, clock) => self.island_desk.looked(desk, clock, Instant::now()),
            Msg::ClockTest => return self.clock_event(super::desktop_clock::Event::Test),
            Msg::ClockEvent(generation, event) => {
                return self.clock_worker_event(generation, event)
            }
            Msg::LogTimeUpdated(..)
            | Msg::LogTimeNotKept
            | Msg::LogTimeSetWeekStart(..)
            | Msg::LogTimeTimelineView(..)
            | Msg::LogTimeSelectDay(..)
            | Msg::LogTimeHoverBar(..)
            | Msg::LogTimeRange(..)
            | Msg::LogTimeClock
            | Msg::LogTimeHistory { .. }
            | Msg::LogTimeShowSetup
            | Msg::LogTimeStepNext
            | Msg::LogTimeStepBack
            | Msg::LogTimeSetupDone => return self.handle_logtime(msg),
        }
        Task::none()
    }

    /// The Focus and Notes settings show the trash: read it again when that
    /// section is the one picked (and the notes were read).
    fn refresh_settings_trash(&mut self) {
        if self.settings_section == section::FOCUS_NOTES && self.focus.loaded {
            self.focus.trash = sauron::focus::list_trash(&self.focus.dir);
        }
    }
}

/// The size the wallpaper is made for Settings › Island's preview, a wide
/// band across it, and for the tours, which show its full height: about
/// twice their own, so it stays sharp on a dense display.
const ISLAND_DESK: (u32, u32) = (1600, 900);

/// A window's picture with less than this of its pixels' opacity (of 255,
/// on average) is an empty frame: a page's background is opaque, so even
/// one with see-through rounded corners is far above it.
const CLEAR_BELOW: u32 = 32;

/// Whether a window's picture is (nearly) all see-through: the empty frame
/// of a hidden window, never a page. Every 97th pixel is enough to tell.
fn mostly_clear(rgba: &[u8]) -> bool {
    let alphas: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .step_by(97)
        .map(|p| p[3])
        .collect();
    if alphas.is_empty() {
        return true;
    }
    let mean = alphas.iter().map(|&a| u32::from(a)).sum::<u32>() / alphas.len() as u32;
    mean < CLEAR_BELOW
}

/// The window's picture, made small and blurred off the window's thread,
/// for the popups begun at `at`. None for an empty frame (a hidden
/// window's): blurred, it's no page.
fn blurred_page(at: Instant) -> Task<Msg> {
    on_window(move |id| {
        iced::window::screenshot(id).then(move |shot| {
            Task::perform(
                async move {
                    tokio::task::spawn_blocking(move || {
                        if mostly_clear(&shot.rgba) {
                            return None;
                        }
                        welcome::blurred_soft(&shot)
                    })
                    .await
                    .ok()
                    .flatten()
                },
                move |image| Msg::Backdrop(at, image),
            )
        })
    })
}

#[cfg(test)]
mod backdrop_tests {
    use super::mostly_clear;

    #[test]
    fn an_empty_frame_is_no_page_but_any_drawn_page_is() {
        assert!(mostly_clear(&[0; 4 * 1000]));
        assert!(mostly_clear(&[]));
        let page: Vec<u8> = [38, 38, 36, 255].repeat(1000);
        assert!(!mostly_clear(&page));
        // A page with see-through corners is still a page.
        let mut cornered = page.clone();
        cornered[..4 * 100].fill(0);
        assert!(!mostly_clear(&cornered));
    }
}
