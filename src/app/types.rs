//! Messages, sheets (Modal), setup steps and small value types shared by
//! update and view.

use super::told::Told;
use iced::{Element, Size};
use sauron::{
    cli::Tab,
    config::{SecurityPreset, ThemeMode},
    net_watch::Peer,
    procs::Scan,
    vault::{self, Mode, VaultOutcome},
};
use std::{collections::BTreeSet, path::PathBuf, time::Instant};

pub(super) type El<'a> = Element<'a, Msg>;

/// The Settings sections, in sidebar order (`Msg::SettingsSection`). The
/// numbers are saved in people's settings (`new_marks_seen`): never change
/// one, and put a new section last.
pub(super) mod section {
    pub const GENERAL: usize = 0;
    pub const PROTECTION: usize = 1;
    pub const ENCRYPTION: usize = 2;
    pub const SHARE: usize = 3;
    pub const LOG_TIME: usize = 4;
    pub const ISLAND: usize = 5;
    pub const FOCUS_NOTES: usize = 6;
    pub const KEYBOARD: usize = 7;
}

#[derive(Clone, Copy, Debug)]
pub enum Switch {
    Monitoring,
    Sessions,
    Vnc,
    /// Ask listening ports nothing explains whether they are VNC.
    AskPorts,
    Ssh,
    GitHubSsh,
    CrcTelemetry,
    Bocal,
    Tools,
    Processes,
    Alerts,
    Screenshots,
    Devices,
    ShareHideUser,
    ShareAutoAccept,
    /// Start Sauron in the background at login (released builds).
    StartAtLogin,
    /// Update to dev builds (from the `dev` branch) instead of stable ones.
    DevBuilds,
}
/// The update card's window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpdateCard {
    #[default]
    Closed,
    Open,
    /// Told to close, not gone yet.
    Closing,
    /// It can't open here: updates are offered in Sauron's own window.
    Failed,
}
#[derive(Clone)]
pub enum Msg {
    Tab(Tab),
    /// Select an item in the Vault split inspector.
    SelectVault(VaultPick),
    /// The Vault page's "More" about the picked item.
    VaultMore,
    /// The next of the Vault page's notices.
    NextNotice,
    /// Settings › Encryption: how it works, and the ways to stop.
    ShowHowKept,
    ShowStop,
    /// The message at the bottom of the page was read.
    SaidSeen,
    /// Open the unlock sheet and start phone passkey unlock straight away.
    QuickPhone,
    /// Lock every open folder (or open setup if new folders need a password).
    LockAll,
    /// Clear the 3-minute in-memory password grace cache immediately.
    ClearPassGrace,
    /// Lock a single unlocked item's folder(s) from the Vault inspector.
    LockItem(String, Vec<PathBuf>),
    /// Look again at who uses an item that couldn't be locked (the "in use"
    /// sheet): locks it once nothing does. Carries the sheet's number, so
    /// checks left over from an earlier sheet stop.
    LockBusyCheck(u64),
    /// Hide the Vault page's banner.
    DismissBanner,
    /// Unlock only this item's folder(s) from the Vault inspector, this way.
    UnlockItem(String, Vec<PathBuf>, UnlockHow),
    /// Remove encryption from only this item's folder(s) (locked or unlocked).
    UnprotectItem(String, Vec<PathBuf>),
    /// Folders whose encrypted data was deleted were opened again.
    StartedFresh(String, Vec<PathBuf>, Result<(), String>),
    /// Open the picker to choose specific browsers or folders to unprotect.
    RemoveSelectPrompt,
    /// Toggle an item inside the selective encryption-removal picker.
    RemoveSelectToggle(VaultPick, bool),
    /// Continue from the selective picker to the password confirmation sheet.
    RemoveSelectConfirm,
    ItemLocked(String, Vec<PathBuf>, Result<(), String>),
    /// Open an unlocked folder in the desktop file manager.
    OpenFolder(PathBuf),
    /// Open an external web link in the default browser.
    OpenUrl(&'static str),
    /// Add the typed `~/...` folder inside the guided protection setup.
    GuideAddTyped,
    /// Show this part of Settings.
    SettingsSection(usize),
    Tick,
    /// Focus & Flow.
    Flow(super::update::focus::FocusMsg),
    /// Home: turn Customize on or off.
    HomeCustomize(bool),
    /// Home: the pointer is over this widget, or left it.
    HomeHover(sauron::home_layout::Widget, bool),
    /// Home: a press on a widget's body (a click, a long press, or a move).
    HomePress(sauron::home_layout::Widget),
    /// Home: a press on a widget's edge, to change its shape.
    HomeEdge(sauron::home_layout::Widget, super::home::Edge),
    /// Home: the cursor moved while a widget is held.
    HomeMove(iced::Point),
    /// The mouse button came up anywhere.
    HomeRelease,
    HomeShape(sauron::home_layout::Widget, sauron::home_layout::Shape),
    HomeHide(sauron::home_layout::Widget),
    HomeAdd(sauron::home_layout::Widget),
    HomeReset,
    /// Home: pack the widgets in reading order, closing every gap.
    HomeTidy,
    Sessions(u64, Result<BTreeSet<String>, ()>),
    /// A login recorded in /var/log/wtmp, maybe already over.
    Login(sauron::logins::Login),
    /// Another account on a terminal, or running a watching tool.
    Foreign(sauron::foreign::Activity),
    Processes(u64, Result<Scan, ()>),
    /// A frame of the window was drawn (asked for only while something
    /// moves): what follows the frames moves on.
    Frame,
    /// A background job ended with nothing to say.
    Nothing,
    Focus(bool),
    Toggle(Switch, bool),
    Preset(SecurityPreset),
    /// A sample alert. Settings no longer offers it; the tests use it to
    /// send an alert through the whole pipeline.
    #[cfg_attr(not(test), allow(dead_code))]
    Simulate,
    Close,
    Open(Mode),
    Pass(String),
    Again(String),
    Confirm,
    Done(Result<VaultOutcome, String>),
    Path(String),
    /// Add a folder to the setup despite its warnings.
    ConfirmAddFolder(PathBuf),
    /// Leave a warned-about folder out and go back to the setup.
    SkipAddFolder,
    Remove(usize),
    ReviewBackup(PathBuf),
    DeleteBackup(PathBuf),
    BackupDeleted(Result<String, String>),
    BackupOpened(Result<(), String>),
    EncryptionRemoved(Vec<PathBuf>, Result<String, sauron::vault::RemoveError>),
    /// Retry removing encryption while skipping the unreadable damaged files
    /// shown to the user.
    RemoveSkippingDamaged,
    Background,
    /// Another launch of Sauron asked this copy to show its window.
    ShowWindow,
    /// The window asked to hide is now gone from the screen.
    WindowHidden,
    ShowSettings,
    WindowFocus(bool),
    NotificationFailed(bool),
    RulePort(String),
    RuleLabel(String),
    SaveRule,
    IgnoreHost(String),
    IgnoreLabel(String),
    SaveIgnoreRule,
    DropIgnoreRule(String),
    CheckUpdates,
    AskDevBuilds,
    /// Open the software update pop-up.
    ShowUpdates,
    /// Background check: on startup and every 30 minutes. Stays quiet unless
    /// a new release is found.
    AutoCheckUpdates,
    /// The update card (a window of its own) said something.
    UpdateCard(crate::update_card::link::Heard),
    /// Result of a check; `true` when it ran in the background.
    UpdatesChecked(
        bool,
        sauron::updates::Channel,
        Result<Option<sauron::updates::Release>, String>,
    ),
    /// Close the update popup without installing.
    UpdateLater,
    DownloadUpdate,
    UpdateDownloaded(Result<(), String>),
    InstallGocryptfs,
    UpdateGocryptfs,
    /// A gocryptfs check finished; the number says which check it was.
    GocryptfsChecked(u64, vault::GocryptfsStatus),
    FaceSettings,
    FaceUnlock,
    /// Open the login keyring in the desktop's own dialog, then try the face.
    KeyringUnlocked(u64, Result<(), String>),
    FaceForget,
    /// Phone unlock: guided setup, navigation, remove, use for a prompt, cancel.
    PhoneSetup,
    PhoneStepNext,
    PhoneStepBack,
    PhoneRemove,
    PhoneUse(PhoneFill),
    PhoneCancel,
    /// It didn't work: ask the phone once more.
    PhoneAgain,
    /// Progress and the result from the phone, for run `u64`.
    PhoneEvent(u64, sauron::phone::Event),
    /// The password typed to pair a phone opens the folders (or why not).
    PhonePassChecked(Result<(), String>),
    /// The password saved for phone unlock (or why not).
    PhoneSaved(Result<(), String>),
    /// Phone unlock stopped (or why not).
    PhoneForgotten(Result<(), String>),
    FaceEnroll,
    ForgetFacePrompt,
    /// The Vault page's "Enroll your face again": do it with the newest
    /// models, or never show it again.
    FaceAgain,
    FaceAgainLater,
    ResetFacePrompt,
    /// Set the locked login keyring aside: ask first.
    ResetKeyringPrompt,
    /// Back to the unlock sheet from there.
    ResetKeyringBack,
    /// They know its password after all: the desktop's own dialog.
    UnlockKeyringInstead,
    /// The login keyring was set aside (where it is now), or why not.
    KeyringReset(Result<PathBuf, String>),
    /// The answer to "Was this you?": yes learns that look, no forgets it.
    LearnLook(bool),
    /// Learning the look finished: whether one was learned, or why not.
    LookLearned(Result<bool, String>),
    FaceProfileChanged(Result<(), String>),
    /// Something wrote Sauron's own keyring file: Sauron, or not.
    FaceTouched,
    /// The saved face was compared with the one Sauron saved.
    FaceChecked(Result<vault::face::FaceCheckup, String>),
    /// From "Your saved face was changed" on to what to do about it.
    FaceMakeSafe,
    FaceConfigured(Result<String, String>),
    ChangePassword,
    CurrentPassword(String),
    PasswordChanged(Result<(), String>),
    /// Face unlock's saved password went, after the folder password changed.
    FacePasswordForgotten(Result<(), String>),
    GocryptfsInstalled(Result<String, String>),
    DropRule(u16),
    Quit,
    /// Press on the title bar: drag the window, or maximize on double-click.
    TitlePress,
    Minimize,
    ToggleMaximize,
    TrafficHover(bool),
    /// The sidebar's search: what's typed in it.
    SideQuery(String),
    /// Legacy sidebar search trigger (replaced by the unified Ctrl+P palette).
    #[allow(dead_code)]
    SideSearch,
    /// Enter in the search: open the first page it found.
    SideSubmit,
    /// Close the folded sidebar's search popover.
    SideSearchClose,
    /// Pin or unpin a page.
    SidePin(Tab),
    /// Fold or unfold a sidebar section.
    SideSection(sauron::sidebar::Section),
    /// The pointer moved onto (`true`) or off a sidebar page, to show its pin.
    SideHover(Tab, bool),
    /// A click somewhere: ask whether the search field has the cursor.
    SideProbe,
    /// Whether the search field has the cursor.
    SideFocused(bool),
    /// The left mouse button came up anywhere.
    SideRelease,
    /// Up (-1) or Down (1): move the search's highlighted row.
    SideArrow(i32),
    /// The unified command palette (Ctrl+P): open it, type in it, move the
    /// highlight, and run the highlighted row.
    PaletteOpen,
    /// Ctrl+/: Settings, on the list of keyboard shortcuts.
    ShowShortcuts,
    PaletteQuery(String),
    PaletteMove(i32),
    PaletteSubmit,
    PalettePick(usize),
    PaletteClose,
    /// Run one of search's actions.
    SideRun(super::update::sidebar::SideAction),
    /// Ctrl went down (`true`) or up: hold it to see page numbers.
    SideCtrl(bool),
    /// Ctrl+1 to Ctrl+9: open the sidebar's nth page.
    SideJump(usize),
    /// The mouse's Back or Forward button (or Alt+Left/Right).
    SideBack,
    SideForward,
    /// A press on a pinned page: it opens, and may be the start of a drag.
    SideDragStart(Tab),
    /// The pointer moved while a pin is held (window y).
    SideDragMove(f32),
    SideDragEnd,
    /// Fold the sidebar to icons (`true`) or show the names again.
    SideIcons(bool),
    /// Press on the corner grip: the window manager resizes the window.
    StartResize,
    Resized(Size),
    SetTheme(ThemeMode),
    /// Leave the welcome screen.
    WelcomeDone,
    /// The same, for Settings › Island.
    WelcomeIsland,
    /// Show the What's new tour again.
    ShowNews,
    /// The beta intro's next and previous steps.
    WelcomeNext,
    WelcomeBack,
    /// Tick or untick the notice on the intro's last step.
    WelcomeAgree,
    /// The window's snapshot, to blur the welcome screen out.
    WelcomeShot(iced::window::Screenshot),
    /// The snapshot, sharp and blurred (none if it couldn't be made).
    WelcomeBlurred(Option<(iced::widget::image::Handle, iced::widget::image::Handle)>),
    /// Ask before deleting what appeared inside this locked folder.
    ClearFolderAsk(PathBuf),
    /// A locked folder was cleared: how many items went.
    FolderCleared(PathBuf, Result<usize, String>),
    /// Show the state of an area (`None`: all of them).
    Status(Option<usize>),
    /// Leave the status popup for Settings → Protection.
    StatusSettings,
    /// Use this colour for buttons, selections and highlights.
    SetAccent(sauron::config::Accent),
    /// Mark current alerts as seen.
    Ack,
    /// The same for one of Monitor's areas.
    AckArea(usize),
    /// "Dismiss all" on an alert inside Sauron.
    DismissAlerts,
    /// The checks are paused: go on with them.
    ResumeChecks,
    /// Turn one of Monitor's areas on.
    WatchArea(usize),
    /// Close an alert and show the activity feed.
    ShowActivity,
    /// News from the screenshot watcher.
    Screenshot(sauron::screenshots::Event),
    /// The camera or microphone turned on or off.
    Devices(sauron::devices::Event),
    /// New remote connections, or a connection table became (un)readable;
    /// `previous` is the tables' readability before this check.
    Network {
        previous: [bool; 2],
        peers: Vec<Peer>,
        /// Connections that ended since the last check.
        closed: Vec<Peer>,
        /// Ignored connections (`(peer, reason)`): counted silently, with no
        /// alerts, for the audit log's hourly line.
        ignored: Vec<(Peer, String)>,
        /// x11vnc log lines about viewers and passwords.
        vnc_events: Vec<String>,
    },
    /// The alert window closed: what was chosen, and which alerts in the
    /// window (by the order they were sent) were dealt with (`None` means
    /// all of them); or why it could not open.
    AlertClosed(Result<(crate::popup::Choice, Option<Vec<usize>>), String>),
    /// Open the unlock sheet and start the face check straight away.
    QuickFace,
    /// Open the guided face unlock setup.
    FaceSetup,
    /// Go on to the next setup step (or retry the current one).
    SetupNext,
    /// Continue an unfinished face setup at the first step not yet done.
    FinishFaceSetup,
    /// The face models finished downloading, or failed to.
    ModelsReady(Result<(), String>),
    /// Stop downloading the face models and leave the setup.
    CancelFaceDownload,
    /// Show or hide the rest of what the face setup says first.
    FaceFacts,
    /// Leave the face setup while its camera runs.
    FaceStop,
    /// Unlock with the password instead of the face.
    FaceUsePassword,
    /// An unencrypted face profile from an earlier version was moved into
    /// the keyring (true), there was none (false), or moving it failed.
    ProfileSecured(Result<bool, String>),
    /// Try moving the old face profile again (the keyring was locked).
    ProfileRetry,
    /// The vault's state, read in the background (which reading it was;
    /// `None` if reading it failed).
    VaultRead(u64, Option<Box<VaultState>>),
    /// The old encrypted detailed log was deleted (true), there was none
    /// (false), or deleting it failed.
    OldLogRemoved(Result<bool, String>),
    /// Open the plain audit log directly in the user's text editor.
    OpenAuditLog,
    /// Remind about unencrypted backups still around (at most once a day).
    BackupReminder,
    /// Installed browsers, sized in the background.
    BrowsersMeasured(Vec<BrowserInfo>),
    /// Vault tab: protect this browser's profile (by its id).
    ProtectBrowser(&'static str),
    /// The setup's space plan and running browsers, worked out in the background.
    GuideChecked(
        Result<vault::SpacePlan, String>,
        Vec<(&'static str, Vec<u32>)>,
    ),
    /// Look again for the chosen browsers running (while they're open).
    GuideRecheck,
    GuideRunning(Vec<(&'static str, Vec<u32>)>),
    /// Close the chosen browsers that are running.
    GuideCloseBrowsers,
    /// Close the programs keeping folders from locking.
    CloseUsers,
    /// Open a browser (by id, with its arguments), unlocking its profile first.
    OpenBrowser(String, Vec<String>),
    /// Open it although its lock names another computer: the lock goes.
    OpenBrowserAnyway(String, Vec<String>),
    /// Start the browser protection setup, maybe with one browser chosen.
    BrowserGuide(Option<&'static str>),
    GuideNext,
    GuideBack,
    /// Choose (or not) a browser to protect.
    GuidePick(&'static str, bool),
    GuideDone(Result<vault::VaultOutcome, String>),
    /// Setup: add a folder of your own choosing; it was chosen; drop it.
    GuideChooseFolder,
    GuideFolderChosen(Result<Option<String>, String>),
    GuideDropFolder(usize),
    /// A protected browser closed: lock its folder.
    BrowserClosed(PathBuf),
    BrowserLocked(PathBuf, Result<(), String>),
    /// Settings: save the app's logs for a bug report.
    BugReport,
    BugReportSaved(Result<PathBuf, String>),
    /// Re-pin Sauron to GNOME favourites and enable Start at login.
    PinFavoriteAndStartup,
    FavoriteAndStartupDone(Result<String, String>),
    /// Ask to restore every folder and reset the vault.
    RemoveAllPrompt,
    /// Ask to erase all encrypted storage (forgotten password).
    ErasePrompt,
    EraseText(String),
    Reset(Result<String, sauron::vault::RemoveError>),
    /// Cluster LAN Share service connected.
    ShareService(std::sync::Arc<tokio::sync::mpsc::UnboundedSender<sauron::share::ShareCmd>>),
    ShareEvent(sauron::share::ShareEvent),
    ShareToggleReceive(bool),
    ShareRotatePin,
    ShareCopyPin,
    ShareChooseFiles,
    ShareChooseFolder,
    ShareFilesChosen(Result<Option<Vec<PathBuf>>, String>),
    ShareRemoveStaged(usize),
    ShareClearStaged,
    ShareFileHovered(bool),
    ShareFileDropped(PathBuf),
    ShareAddHostChanged(String),
    ShareAddHostSubmit,
    ShareRefreshPeers,
    ShareAskSend(sauron::share::PeerInfo),
    SharePinChanged(String),
    ShareConfirmSend,
    ShareAccept(u64),
    ShareDecline(u64),
    ShareCancel(u64),
    ShareClearDone,
    ShareChooseSaveDir,
    ShareSaveDirChosen(Result<Option<String>, String>),
    ShareToggleVaultEncrypt(bool),
    ShareVaultEnrolled(PathBuf, Result<VaultOutcome, String>),
    ShareUnlockVault,
    ShareToggleTextMode(bool),
    ShareTextEdit(iced::widget::text_editor::Action),
    ShareCopyText(u64),
    ShareRetry(u64),
    ShareTogglePeerSelect(std::net::IpAddr),
    ShareClearPeerSelection,
    ShareSendSelected,
    /// Somebody in the room was pressed.
    SharePress(std::net::IpAddr),
    /// Your light is pulled to there; None lets go.
    SharePull(Option<iced::Point>),
    /// Open this menu, or close it. None: something else was pressed.
    ShareMenu(Option<super::room::Menu>),
    /// The text is written: hold it.
    ShareTextDone,
    /// The code being typed; the sixth number sends.
    ShareCodeTyped(String),
    /// Take the offer under your light, or not.
    ShareAnswer(u64, bool),
    /// How this transfer ended was read.
    ShareSeen(u64),
    /// The line about Share was read.
    ShareHush,
    ShareEveryone,
    ShareTransfers,
    Attendo(super::attendo::Command),
    /// Disconnect Attendo, asking first whether to keep the imported hours.
    AttendoAskDisconnect,
    /// A question's own controls (see `view::ask`).
    Ask(super::view::ask::AskMsg),
    AttendoResult(super::attendo::Reply),
    SystemThemeChanged(iced::theme::Mode),
    /// GNOME's look, now or after it changed (see `desktop_look_watch`).
    DesktopLook(super::system::DesktopLook),
    Clock(super::desktop_clock::Change),
    ClockTest,
    ClockEvent(u64, super::desktop_clock::Event),
    /// Session active-time ("Log time") snapshot update.
    LogTimeUpdated(
        Box<sauron::logtime::Snapshot>,
        sauron::logtime::watcher::ShutdownHandle,
    ),
    /// Log time couldn't start: nothing of this session is kept.
    LogTimeNotKept,
    /// Set the first day of the week (`0` = Mon .. `6` = Sun) for Log time.
    LogTimeSetWeekStart(u8),
    /// Switch the Today timeline between the session view and the full day.
    LogTimeTimelineView(TimelineView),
    /// Inspect a recorded day by its offset from today.
    LogTimeSelectDay(Option<u8>),
    /// The mouse is over this bar of the week chart, or left it.
    LogTimeHoverBar(usize, bool),
    LogTimeRange(LogRange),
    LogTimeClock,
    /// Settings › Island, from the Log time popup.
    IslandSettings,
    LogTimeHistory {
        previous: bool,
        index: Option<u8>,
    },
    /// The page behind the popups, blurred, for the stack begun at this time.
    Backdrop(Instant, Option<iced::widget::image::Handle>),
    /// The pointer came over this row of Settings › Island: the preview
    /// above the rows shows it.
    IslandPreview(IslandRow),
    /// A look at the wallpaper for that preview came back, with how
    /// GNOME shows its clock (None when its settings didn't answer).
    IslandDesk(
        crate::app::desktop_clock::Desk,
        Option<crate::app::desktop_clock::GnomeClock>,
    ),
    /// Open the Log time how-it-works / setup popup.
    LogTimeShowSetup,
    /// Advance to the next step in the Log time setup popup.
    LogTimeStepNext,
    /// Return to the previous step in the Log time setup popup.
    LogTimeStepBack,
    /// Mark the first-time Log time setup popup seen and close it.
    LogTimeSetupDone,
    /// Open the PRAXIS Club Discord contribution / bug-report popup.
    ShowDiscord,
    /// Copy the PRAXIS Club Discord invite link to the clipboard.
    CopyDiscordLink,
    /// Eyes Comfort: toggle dimming coat, adjust dimming/tint, and 20-20-20 reminder.
    EyeDimToggle(bool),
    EyeDimLevel(u8),
    /// The Eyes page's light is slid here (the dimming, 0 to 100): it's
    /// still held.
    EyePull(u8),
    /// It was let go.
    EyeLetGo,
    /// Eyes: show, or hide, how long to put the break off.
    EyeLater(bool),
    /// Eyes: show, or hide, what else there is about breaks.
    EyeMore(bool),
    /// Eyes: show, or hide, the colours to choose from.
    EyeColours(bool),
    EyeTint(sauron::eye_comfort::EyeTint),
    EyeReminderToggle(bool),
    EyeInterval(u16),
    EyePostpone(u16),
    EyeTakeBreakNow,
    EyeBreakClosed(Result<crate::eye_popup::EyeBreakChoice, String>),
    /// The note shown 30 seconds before a break closed.
    EyeWarningClosed(Result<crate::eye_popup::WarningChoice, String>),
    EyeShowInfo,
}
impl std::fmt::Debug for Msg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Sauron({:?})", std::mem::discriminant(self))
    }
}
/// Which range the `TODAY` timeline bar shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimelineView {
    /// Zoomed to today's session, from an hour before it started to now.
    Session,
    /// The whole day, `00:00` → `24:00`.
    FullDay,
}

/// The steps of the face unlock setup sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Setup {
    /// What face unlock is, and what it stores where.
    Intro,
    /// Downloading the recognition models, with progress.
    Download,
    /// Enrolling the face, in the round camera mirror.
    Enroll,
    /// Saving the folder password, which turns face unlock on.
    Password,
    Done,
}

/// An installed browser, as the Vault tab shows it. Worked out in the
/// background (sizing a profile reads every file in it), then only read.
#[derive(Clone, Debug)]
pub struct BrowserInfo {
    pub(super) browser: &'static sauron::browsers::Browser,
    /// Bytes in its profile; None when it has none yet.
    pub(super) size: Option<u64>,
    /// The encrypted folders holding its data (none: not protected).
    pub(super) folders: Vec<PathBuf>,
    /// They cover its whole profile, not only part of it.
    pub(super) whole: bool,
    /// Its own icon, if the system has one.
    pub(super) icon: Option<PathBuf>,
}

/// The steps of the browser protection setup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Guide {
    /// What it is, and what to know first.
    Intro,
    /// What to protect.
    Choose,
    /// Room on disk, where the originals go, and browsers to close.
    Check,
    /// The folder password.
    Password,
    /// Encrypting.
    Working,
    Done,
}

/// The steps of the phone unlock setup. Waiting for the phone comes between
/// the last two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PhoneStep {
    /// What it is, and what to know first.
    Start,
    /// Confirm the current folder password before pairing.
    Password,
    /// Paired and ready to use.
    Done,
}

/// The steps of Log time's first visit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LogTimeStep {
    /// What it counts, and where that's kept.
    Start,
    /// Sign in to Attendo, or not now.
    Attendo,
    /// Without Attendo: the day the week starts on.
    Week,
    Done,
}

/// Selected item in the Vault split inspector.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum VaultPick {
    Browser(&'static str),
    Folder(PathBuf),
}

/// How encrypted folders were most recently unlocked during this session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnlockHow {
    Phone,
    Face,
    Password,
}

/// Which password field the phone fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhoneFill {
    /// The usual folder password field (then submitted).
    Pass,
    /// "Current password" when changing it (not submitted).
    Current,
}

/// A request to the phone under way.
pub(super) struct PhoneRun {
    pub(super) id: u64,
    pub(super) job: sauron::phone::Job,
    /// Pairing (the password typed then is saved once it worked), or
    /// filling a password field.
    pub(super) fill: Option<PhoneFill>,
    pub(super) salt: [u8; 32],
    pub(super) qr: Option<(usize, Vec<bool>)>,
    pub(super) stage: sauron::phone::Stage,
    pub(super) stage_at: Instant,
    /// How many codes it has shown: some phones need a second one.
    pub(super) codes: u8,
    /// It's over, and why it didn't work.
    pub(super) failed: Option<String>,
}

/// What a face check is for; picks its words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FaceCheck {
    Unlock,
    Enroll,
    Enable,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LogRange {
    #[default]
    Week,
    Previous,
    Month,
}

/// A row of Settings › Island, as the preview above the rows shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IslandRow {
    Show,
    Dock,
    Timer,
    Swap,
    Seconds,
    Notifications,
    Dnd,
    Focus,
    Breaks,
    Privacy,
    Alerts,
    Share,
    Calls,
    OneAtATime,
}

impl IslandRow {
    /// The row a change made in Settings belongs to, if it has one.
    pub fn of(change: crate::app::desktop_clock::Change) -> Option<Self> {
        use crate::app::desktop_clock::{Change, Tool};
        Some(match change {
            Change::Enable(_) => Self::Show,
            Change::Dock | Change::Reset => Self::Dock,
            Change::Shows(_) => Self::Timer,
            Change::TotalFirst(_) => Self::Swap,
            Change::Seconds => Self::Seconds,
            Change::Notifications(_) => Self::Notifications,
            Change::Dnd(_) => Self::Dnd,
            Change::Tool(Tool::Focus, _) => Self::Focus,
            Change::Tool(Tool::Breaks, _) => Self::Breaks,
            Change::Tool(Tool::Privacy, _) => Self::Privacy,
            Change::Tool(Tool::Alerts, _) => Self::Alerts,
            Change::Tool(Tool::Share, _) => Self::Share,
            Change::PauseInCalls(_) => Self::Calls,
            Change::OneAtATime(_) => Self::OneAtATime,
            _ => return None,
        })
    }
}

/// The desk Settings › Island's preview shows its island on: the
/// wallpaper, and how GNOME's top bar shows its clock. And when to look at
/// them: each time that section comes on screen (the wallpaper is read
/// again only if it changed), and again after a pause when a look failed.
#[derive(Default)]
pub(super) struct IslandDesk {
    /// None when there's none to show (or none read yet).
    pub picture: Option<iced::widget::image::Handle>,
    /// The same behind the pill, for its glass: in Settings' preview, and in
    /// the tours, which show the desk's full height.
    pub frost: Option<std::sync::Arc<crate::app::desktop_clock::Frost>>,
    pub tour_frost: Option<std::sync::Arc<crate::app::desktop_clock::Frost>>,
    /// GNOME's own defaults until its settings are read.
    pub clock: crate::app::desktop_clock::GnomeClock,
    /// What `picture` was read from.
    from: Option<crate::app::desktop_clock::DeskFrom>,
    /// Looked at since the section came on screen.
    asked: bool,
    /// A look is under way.
    looking: bool,
    /// After a failed look: when to try again, and the pause before the
    /// try after that.
    retry: Option<(Instant, std::time::Duration)>,
}

impl IslandDesk {
    /// The first pause after a failed look; it doubles, up to `RETRY_MOST`.
    const RETRY: std::time::Duration = std::time::Duration::from_secs(5);
    const RETRY_MOST: std::time::Duration = std::time::Duration::from_secs(120);

    /// Whether to look now, with the section `on_screen` or not; when so,
    /// with what the picture kept was read from, to compare.
    pub fn due(
        &mut self,
        on_screen: bool,
        now: Instant,
    ) -> Option<Option<crate::app::desktop_clock::DeskFrom>> {
        if !on_screen {
            // The next time it's on screen is another visit.
            self.asked = false;
            return None;
        }
        let retry = self.retry.is_some_and(|(at, _)| now >= at);
        if self.looking || (self.asked && !retry) {
            return None;
        }
        self.asked = true;
        self.looking = true;
        Some(self.from.clone())
    }

    /// A look came back. What couldn't be read keeps what there is, and
    /// is looked at again after a pause.
    pub fn looked(
        &mut self,
        desk: crate::app::desktop_clock::Desk,
        clock: Option<crate::app::desktop_clock::GnomeClock>,
        now: Instant,
    ) {
        use crate::app::desktop_clock::Desk;
        self.looking = false;
        let failed = matches!(desk, Desk::Failed) || clock.is_none();
        if let Some(clock) = clock {
            self.clock = clock;
        }
        if let Desk::Read(from, picture) = desk {
            self.from = Some(from);
            // About as large as the two show it; the blur hides the rest.
            let frost = |size| {
                let desk = picture.as_ref()?;
                crate::app::desktop_clock::Frost::on_stage(desk, size).map(std::sync::Arc::new)
            };
            (self.frost, self.tour_frost) = (frost((640, 180)), frost((430, 490)));
            self.picture = picture.map(|p| {
                let (w, h) = p.dimensions();
                iced::widget::image::Handle::from_rgba(w, h, p.into_raw())
            });
        }
        self.retry = failed.then(|| {
            let pause = self.retry.map_or(Self::RETRY, |(_, pause)| pause);
            (now + pause, (pause * 2).min(Self::RETRY_MOST))
        });
    }
}

/// Frames of the bare page still to be drawn before its picture is taken,
/// once a hidden window is shown again: a window's picture copies its last
/// frame, which may be the empty one drawn while it was hidden. Counted
/// down by `Msg::Frame`; the first may still be on its way when counted,
/// so two. Should none come, it stops waiting after [`FramesDue::MOST`].
#[derive(Clone, Copy, Debug)]
pub(super) struct FramesDue {
    since: Instant,
    left: u8,
}

impl FramesDue {
    const FRAMES: u8 = 2;
    const MOST: std::time::Duration = std::time::Duration::from_millis(250);

    pub fn new() -> Self {
        Self {
            since: Instant::now(),
            left: Self::FRAMES,
        }
    }

    /// A frame was drawn.
    pub fn tick(&mut self) {
        self.left = self.left.saturating_sub(1);
    }

    /// Whether the page's picture must still wait.
    pub fn waiting(&self) -> bool {
        self.left > 0 && self.since.elapsed() < Self::MOST
    }
}

/// The page behind the popups: blurred once when the first one opens, and
/// kept until the last one closes.
#[derive(Default)]
pub(super) struct Backdrop {
    /// When the first popup opened: the blur and tint fade in from it.
    pub since: Option<Instant>,
    /// The popup (by when it opened) already seen, so each is looked at once.
    pub seen: Option<Instant>,
    /// The page as it was, blurred. None until made, or when it can't be.
    pub image: Option<iced::widget::image::Handle>,
}

pub(super) enum Modal {
    FaceSettings,
    ForgetFace,
    /// Something other than Sauron changed the saved face.
    FaceChanged,
    /// Start face unlock over when its keyring can't be opened any more.
    ResetFace,
    /// Set the locked login keyring aside? Keeps the unlock it came from:
    /// how, and the only item to open.
    ResetKeyring(Mode, Option<(String, Vec<PathBuf>)>),
    /// It was, and is now at this path: log out and back in.
    KeyringReset(PathBuf, Mode, Option<(String, Vec<PathBuf>)>),
    /// After the folder password opened the folders: was the face check
    /// that just failed, close to the enrolled face, really you?
    LearnLook,
    /// Guided phone passkey setup menu (steps + live QR/Bluetooth pairing).
    PhoneSetup(PhoneStep),
    /// Stop phone unlock.
    PhoneForget,
    /// Pick specific protected browsers/folders to remove encryption from.
    RemoveSelect,
    /// Confirm removing encryption from a specific item (or selected items).
    RemoveEncryption(String, Vec<PathBuf>),
    /// An item's encrypted data was deleted by hand: use it as a new one?
    StartFresh(String, Vec<PathBuf>),
    /// An item couldn't be locked because programs use it: who, and an
    /// offer to close them and lock.
    LockBusy(String, Vec<PathBuf>),
    /// Lock everything: programs still use folders. Closes them, then locks.
    LockAll,
    /// Deleting the unencrypted copy of a folder kept from setup.
    DeleteBackup(PathBuf),
    /// Deleting what appeared inside a locked folder, and how many items.
    ClearFolder(PathBuf, usize),
    /// Warning before adding a risky folder (contains apps/launchers or is a hidden dotfile dir).
    WarnAddFolder(PathBuf, Vec<String>),
    /// A browser about to open whose lock names another computer (by id,
    /// its arguments, and that computer's name): open anyway?
    BrowserLockedElsewhere(String, Vec<String>, String),
    /// Full task detail popup (full description, interactive subtasks, quick actions).
    FocusTask(u64),
    /// The state of one area of the session (remote access, suspicious
    /// actions, camera and screen), or of all three (`None`).
    Status(Option<usize>),
    ChangePassword,
    Threat(Peer, String),
    Session(Told),
    /// Another account on a terminal, or running a watching tool.
    Foreign(Told),
    Program(Told),
    /// A program took a picture of the screen.
    Screenshot(Told),
    /// The camera or microphone turned on.
    Device(sauron::devices::Device, Told),
    /// GNOME started recording the screen.
    Recording(Told),
    Pass(Mode),
    RemoveAll,
    EraseVault,
    /// How encrypted folders are kept safe.
    HowKept,
    /// The ways to stop encrypting: some, all, or erase.
    StopEncrypting,
    /// Guided face unlock setup.
    FaceSetup(Setup),
    /// Guided browser protection setup.
    BrowserSetup(Guide),
    /// Enroll the Cluster Share folder into the gocryptfs Vault.
    ShareVaultEnroll(PathBuf),
    /// Everybody on Share, to look for and pick.
    ShareEveryone,
    /// What was sent and received.
    ShareTransfers,
    /// A new release is available (details in `App::update_release`).
    Update,
    /// PRAXIS Club Discord invite for contributing, feature requests, and bug reports.
    Discord,
    /// First-time Log time setup popup (how it works, limitations, week start).
    LogTimeSetup(LogTimeStep),
    /// Move to the Dev builds?
    SwitchDev,
    LogTimeDay,
    LogTimeClock,
    LogTimeHistory {
        previous: bool,
        index: Option<u8>,
    },
    /// "How it works" explanation for the 20-20-20 rule and the dimming.
    EyeRuleInfo,
    /// Disconnecting Attendo: keep or erase the imported hours.
    AttendoDisconnect,
}

/// The Vault page's banner: what a lock (or other vault action) did.
#[derive(Clone)]
pub(super) struct Banner {
    pub(super) ok: bool,
    pub(super) title: String,
    pub(super) text: String,
    /// What "Try again" does, for a failure.
    pub(super) retry: Option<Msg>,
    pub(super) at: std::time::Instant,
}

impl Banner {
    /// A success fades after this long; a failure stays until dismissed.
    pub(super) const FADE: std::time::Duration = std::time::Duration::from_secs(5);

    pub(super) fn visible(&self) -> bool {
        !self.ok || self.at.elapsed() < Self::FADE
    }
}

/// An alert not looked at yet, as Monitor lists it.
pub(crate) struct Happened {
    pub(super) area: usize,
    pub(super) sign: super::signs::Sign,
    pub(super) title: String,
    pub(super) says: String,
}

/// How often an area raised an alert today, and when it last did.
#[derive(Default, Clone, Copy)]
pub(crate) struct AreaStats {
    day: Option<chrono::NaiveDate>,
    today: u32,
    last: Option<chrono::DateTime<chrono::Local>>,
}

impl AreaStats {
    pub(super) fn count(&mut self, now: chrono::DateTime<chrono::Local>) {
        if self.day != Some(now.date_naive()) {
            self.day = Some(now.date_naive());
            self.today = 0;
        }
        self.today += 1;
        self.last = Some(now);
    }

    /// Alerts today (0 once the day has changed).
    pub(crate) fn today(&self) -> u32 {
        if self.day == Some(chrono::Local::now().date_naive()) {
            self.today
        } else {
            0
        }
    }

    pub(crate) fn last(&self) -> Option<chrono::DateTime<chrono::Local>> {
        self.last
    }
}

/// One line of the activity feed, kept in memory for this session. The
/// page no longer lists it (the details belong in the audit log); the
/// app only uses when the newest one arrived, to animate.
pub(crate) struct FeedItem {
    /// What happened. Only the tests read it, to check what was recorded.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) text: String,
    pub(super) born: Instant,
}

/// The vault as found on disk: folders put back, locked and open folders,
/// phone unlock, backups kept.
#[derive(Clone, Debug)]
pub struct VaultState {
    pub healed: Vec<PathBuf>,
    pub count: Result<usize, String>,
    pub legacy: bool,
    pub phone: bool,
    /// `None` when they couldn't be read.
    pub open_dirs: Option<BTreeSet<PathBuf>>,
    /// Folders open, but not at their own path (moved while open).
    pub moved_open: BTreeSet<PathBuf>,
    /// Folders whose files anyone can read, though they aren't open.
    pub in_plain: std::collections::BTreeMap<PathBuf, vault::Plain>,
    pub backups: Vec<(PathBuf, PathBuf)>,
    /// `None` when they weren't looked for: a vault job is running.
    pub unfinished: Option<Vec<vault::Unfinished>>,
}

#[cfg(test)]
mod island_desk_tests {
    use super::IslandDesk;
    use crate::app::desktop_clock::{Desk, GnomeClock};
    use std::time::{Duration, Instant};

    #[test]
    fn the_wallpaper_is_looked_at_on_each_visit_and_again_after_a_failed_look() {
        let mut desk = IslandDesk::default();
        let t0 = Instant::now();
        let clock = Some(GnomeClock::default());
        assert!(desk.due(false, t0).is_none(), "the section isn't on screen");
        // On screen: one look, not one per message.
        assert!(desk.due(true, t0).is_some());
        assert!(desk.due(true, t0).is_none(), "asked twice at once");
        desk.looked(Desk::Same, clock, t0);
        assert!(desk.due(true, t0 + Duration::from_secs(600)).is_none());
        // Left and opened again: looked at again (a changed wallpaper is
        // then read).
        assert!(desk.due(false, t0).is_none());
        assert!(desk.due(true, t0).is_some());
        // A failed look is tried again after a pause, then a longer one.
        desk.looked(Desk::Failed, clock, t0);
        assert!(desk.due(true, t0 + Duration::from_secs(4)).is_none());
        let t1 = t0 + IslandDesk::RETRY;
        assert!(desk.due(true, t1).is_some(), "never tried again");
        assert!(desk.due(true, t1).is_none(), "tried twice at once");
        // (GNOME's clock settings not answering is a failed look too.)
        desk.looked(Desk::Same, None, t1);
        assert!(desk.due(true, t1 + IslandDesk::RETRY).is_none());
        assert!(desk.due(true, t1 + 2 * IslandDesk::RETRY).is_some());
        // One that works ends the retries.
        desk.looked(Desk::Same, clock, t1);
        assert!(desk.due(true, t1 + Duration::from_secs(600)).is_none());
    }
}
