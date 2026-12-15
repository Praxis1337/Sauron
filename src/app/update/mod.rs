mod browsers;
pub(super) mod eyes;
mod face;
pub(super) mod focus;
mod home;
mod logs;
pub(super) mod logtime;
mod monitoring;
pub(super) mod palette;
mod phone;
pub(super) mod share;
pub(super) mod sidebar;
mod updates_settings;
mod vault;
pub(in crate::app) use vault::lock_busy_who;

use super::{
    off_runtime_result, on_window, system_theme, types::Backdrop, welcome, App, LogTimeStep, Modal,
    Msg,
};
use iced::Task;
use sauron::{cli::Tab, config::ThemeMode};
use std::time::{Duration, Instant};

impl App {
    pub fn update(&mut self, msg: Msg) -> Task<Msg> {
        let task = self.update_inner(msg);
        let backdrop = self.sync_backdrop();
        self.sync_clock();
        match backdrop {
            Some(shot) => Task::batch([task, shot]),
            None => task,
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
            (None, None) if self.palette_showing() => return None,
            (None, None) => {
                self.backdrop = Backdrop::default();
                return None;
            }
        };
        if self.backdrop.seen == Some(key) {
            return None;
        }
        self.backdrop.seen = Some(key);
        if self.backdrop.since.is_some() {
            return None;
        }
        let at = Instant::now();
        self.backdrop.since = Some(at);
        Some(on_window(move |id| {
            iced::window::screenshot(id).then(move |shot| {
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            welcome::blurred(&shot).map(|(_, soft)| soft)
                        })
                        .await
                        .ok()
                        .flatten()
                    },
                    move |image| Msg::Backdrop(at, image),
                )
            })
        }))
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
            Msg::Frame => {
                // The welcome screen is gone once it has faded out.
                if self
                    .welcome
                    .as_ref()
                    .and_then(|w| w.leaving)
                    .is_some_and(|at| at.elapsed().as_secs_f32() > welcome::LEAVE)
                {
                    self.welcome = None;
                }
                self.home_frame();
                self.focus_open_held_folder();
                self.poll_scan();
            }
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
                if w.step < welcome::LAST_STEP {
                    w.go(welcome::LAST_STEP);
                    return Task::none();
                }
                if !w.agreed {
                    return Task::none();
                }
                let revision = sauron::config::BETA_INTRO_REVISION;
                if !self.c.welcome_seen
                    || self.c.beta_intro_revision < revision
                    || !self.c.notice_accepted
                {
                    self.c.welcome_seen = true;
                    self.c.beta_intro_revision = self.c.beta_intro_revision.max(revision);
                    self.c.notice_accepted = true;
                    self.save();
                }
                if let Some(w) = self.welcome.as_mut() {
                    if w.leaving.is_none() && !w.snapping {
                        // Snapshot the window first, then blur it out.
                        w.snapping = true;
                        return on_window(|id| iced::window::screenshot(id).map(Msg::WelcomeShot));
                    }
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
            Msg::WindowFocus(v) => {
                self.focused = v;
                // The button may come up outside the window, unseen: let go
                // of anything being carried instead of leaving it stuck.
                if !v {
                    // A task card goes back, as with Esc; a held press is
                    // no click; a moved widget lands where it is.
                    self.focus.drag = None;
                    self.focus.note_drag = None;
                    self.home.press = None;
                    if self.home.drag.is_some() {
                        return self.update(Msg::HomeRelease);
                    }
                }
                if v && self.c.theme == ThemeMode::System {
                    self.system_theme = system_theme();
                }
            }
            Msg::NotificationFailed(true) => {
                self.notice =
                    "Desktop notification delivery failed. Check the connection feed.".into()
            }
            Msg::NotificationFailed(false) => (),
            Msg::ShowSettings => {
                return Task::batch([
                    self.update(Msg::Tab(Tab::Settings)),
                    self.update(Msg::ShowWindow),
                ]);
            }
            Msg::ShowWindow => {
                self.focused = true;
                return super::show_window();
            }
            // Closing the window keeps Sauron running in the background;
            // only Settings → General → Turn off Sauron stops it.
            Msg::Background => {
                self.focused = false;
                if self.ui_dirty_at.take().is_some() {
                    self.save();
                }
                return super::hide_window();
            }
            Msg::Quit => {
                if !self.update_busy && !self.busy {
                    sauron::vault::face::forget_look();
                    self.clear_pass_grace();
                    self.shutdown_clock();
                    self.eyes.overlay.shutdown();
                    self.flush_before_exit();
                    self.log(
                        "monitor_stopped",
                        "Sauron stopped; monitoring ends until it starts again.",
                    );
                    return on_window(iced::window::close);
                }
            }
            Msg::ShowShortcuts => {
                if self.modal.is_some() || self.welcome.is_some() {
                    return Task::none();
                }
                if self.palette.is_some() {
                    self.palette_dismiss();
                }
                let go = self.update(Msg::Tab(Tab::Settings));
                let section = self.update(Msg::SettingsSection(6));
                return Task::batch([go, section]);
            }
            Msg::SettingsSection(i) => {
                if self.settings_section != i {
                    self.confirm_dev_builds = false;
                    self.section_changed = Instant::now();
                }
                self.settings_section = i;
                if i == 5 && self.focus.loaded {
                    self.focus.trash = sauron::focus::list_trash(&self.focus.dir);
                }
            }
            Msg::Tab(t) => {
                if t != Tab::Home {
                    self.home_customize(false);
                }
                if self.tab != t {
                    self.confirm_dev_builds = false;
                    self.tab_changed = Instant::now();
                    self.side_visit(self.tab, t);
                }
                self.tab = t;
                self.notice.clear();
                self.side_query.clear();
                self.side_search_open = false;
                self.share
                    .send_cmd(sauron::share::ShareCmd::SetVisible(t == Tab::Share));
                if t == Tab::LogTime && !self.c.logtime_setup_seen && self.modal.is_none() {
                    self.logtime.step_changed_at = Instant::now();
                    self.open(Modal::LogTimeSetup(LogTimeStep::HowItWorks));
                }
                if t == Tab::Focus {
                    if !self.focus.loaded {
                        self.focus_load();
                    }
                    self.focus.part = super::focus::Part::Tasks;
                }
                if t != Tab::Notes {
                    self.focus.context = None;
                    self.focus.new_menu = false;
                    self.focus.renaming_folder = None;
                    self.focus.folder_rename_draft.clear();
                }
                if t == Tab::Notes {
                    if !self.focus.loaded {
                        self.focus_load();
                    }
                    self.focus.part = super::focus::Part::Notes;
                }
                if t == Tab::Settings && self.settings_section == 5 && self.focus.loaded {
                    self.focus.trash = sauron::focus::list_trash(&self.focus.dir);
                }
                if t == Tab::Vault {
                    return self.refresh_browsers();
                }
            }
            Msg::SelectVault(pick) => {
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
            // The same as the editor's own close: keep a step being typed,
            // drop a new task left without a title.
            Msg::Close if self.modal.is_none() && self.focus.task_editor.is_some() => {
                return self.update(Msg::Flow(focus::FocusMsg::CloseTaskEditor));
            }
            Msg::Close => {
                // Not while an update installs: Sauron restarts at its end.
                if !self.busy && !self.update_busy {
                    if matches!(self.modal, Some(Modal::LogTimeSetup(_)))
                        && !self.c.logtime_setup_seen
                    {
                        self.c.logtime_setup_seen = true;
                        self.save();
                    }
                    self.pending_browser = None;
                    // Closing "Was this you?" is a no; cancelling a face
                    // unlock drops what its check nearly matched.
                    if matches!(self.modal, Some(Modal::LearnLook))
                        || matches!(self.modal, Some(Modal::Pass(mode)) if mode.decrypting())
                    {
                        sauron::vault::face::forget_look();
                    }
                    let was_alert = Self::is_alert(self.modal.as_ref());
                    self.next();
                    if was_alert && !Self::is_alert(self.modal.as_ref()) {
                        self.unseen = 0;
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
                // The window's id may not have been known at the start.
                let raw = if self.raw_window.is_none() && self.c.ui.glass {
                    super::helpers::raw_window()
                } else {
                    Task::none()
                };
                if self.c.ui.set_window_size(size.width, size.height) {
                    self.ui_dirty_at = Some(Instant::now());
                }
                return raw;
            }
            Msg::Status(area) => self.open(Modal::Status(area)),
            Msg::ShowDiscord => self.open(Modal::Discord),
            Msg::CopyDiscordLink => {
                self.discord_copied_at = Some(Instant::now());
                return iced::clipboard::write(super::DISCORD_INVITE.to_owned());
            }
            Msg::EyeDimToggle(..)
            | Msg::EyeDimLevel(..)
            | Msg::EyeTint(..)
            | Msg::EyeTintStrength(..)
            | Msg::EyeReminderToggle(..)
            | Msg::EyeInterval(..)
            | Msg::EyePostpone(..)
            | Msg::EyeResetTimer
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
            | Msg::UpdateLater
            | Msg::DownloadUpdate
            | Msg::UpdateDownloaded(..)
            | Msg::RulePort(..)
            | Msg::RuleLabel(..)
            | Msg::InstallGocryptfs
            | Msg::UpdateGocryptfs
            | Msg::GocryptfsInstalled(..)
            | Msg::GocryptfsChecked(..)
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
            | Msg::GlassStrength(..)
            | Msg::SetTheme(..)
            | Msg::PinFavoriteAndStartup
            | Msg::FavoriteAndStartupDone(..) => return self.handle_updates_settings(msg),
            Msg::Sessions(..)
            | Msg::Foreign(..)
            | Msg::Login(..)
            | Msg::Processes(..)
            | Msg::Tick
            | Msg::VaultRead(..)
            | Msg::Network { .. }
            | Msg::Simulate
            | Msg::Ack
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
            | Msg::FaceUnlock
            | Msg::FaceEnroll
            | Msg::ForgetFacePrompt
            | Msg::FaceProfileChanged(..)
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
            | Msg::PhoneUse(..)
            | Msg::PhoneEvent(..)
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
            | Msg::SharePinCancel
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
            | Msg::ShareTextChanged(..)
            | Msg::ShareCopyText(..)
            | Msg::ShareRetry(..)
            | Msg::ShareTogglePeerSelect(..)
            | Msg::ShareClearPeerSelection
            | Msg::ShareSendSelected => return self.handle_share(msg),
            Msg::Backdrop(at, image) => {
                if self.backdrop.since == Some(at) {
                    self.backdrop.image = image;
                }
            }
            // An X window id always fits 32 bits; anything else isn't X.
            Msg::RawWindow(id) => self.raw_window = u32::try_from(id).ok().filter(|&w| w != 0),
            Msg::Acrylic(image) => {
                if self.c.ui.glass {
                    self.acrylic = image;
                }
            }
            Msg::Attendo(command) => return self.attendo_command(command),
            Msg::AttendoAskDisconnect => {
                if self.attendo.days.is_empty() {
                    return self.attendo_command(super::attendo::Command::Disconnect);
                }
                self.open(Modal::AttendoDisconnect);
            }
            Msg::AttendoDisconnect(erase) => {
                self.modal = None;
                self.attendo.erase_days = erase;
                return self.attendo_command(super::attendo::Command::Disconnect);
            }
            Msg::AttendoResult(result) => self.attendo_result(result),
            Msg::SystemThemeChanged(mode) => {
                self.system_theme = match mode {
                    iced::theme::Mode::Light => ThemeMode::Light,
                    iced::theme::Mode::Dark => ThemeMode::Dark,
                    iced::theme::Mode::None => system_theme(),
                };
            }
            Msg::Clock(change) => {
                return self.clock_event(super::desktop_clock::Event::Change(change))
            }
            Msg::ClockTest => return self.clock_event(super::desktop_clock::Event::Test),
            Msg::ClockEvent(generation, event) => {
                return self.clock_worker_event(generation, event)
            }
            Msg::LogTimeUpdated(..)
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
}
