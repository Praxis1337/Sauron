pub const DEFAULT_VNC_LOG: &str = "/var/log/x11vnc.log";
pub const DEFAULT_WINDOW_WIDTH: u32 = 980;
pub const DEFAULT_WINDOW_HEIGHT: u32 = 640;
pub const MIN_WINDOW_WIDTH: u32 = 780;
pub const MIN_WINDOW_HEIGHT: u32 = 520;
pub const MAX_WINDOW_WIDTH: u32 = 7680;
pub const MAX_WINDOW_HEIGHT: u32 = 4320;

/// Saved user-experience / window layout state (`settings.ini`), kept grouped
/// so future UX preferences (last tab, panel layout, etc.) live in one place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiPrefs {
    pub window_width: u32,
    pub window_height: u32,
    /// Home's widgets: which are shown, their shapes and places. `None`
    /// until customized: the default then follows the window's width.
    pub home: Option<crate::home_layout::Layout>,
    /// Home for windows with more columns than this, when `home` was last
    /// changed in one too small to show it as arranged.
    pub home_large: Option<(u8, crate::home_layout::Layout)>,
    /// Pages pinned to the top of the sidebar, in order. `None` until the
    /// person pins or unpins one: then `crate::sidebar::DEFAULT_PINS`.
    pub sidebar_pins: Option<Vec<crate::cli::Tab>>,
    /// Sidebar sections folded shut.
    pub sidebar_collapsed: Vec<crate::sidebar::Section>,
    /// The sidebar folded to icons by choice, even with room for names.
    pub sidebar_icons: bool,
    /// News already seen: ids from `crate::sidebar::NEWS`.
    pub sidebar_seen: Vec<String>,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            window_width: DEFAULT_WINDOW_WIDTH,
            window_height: DEFAULT_WINDOW_HEIGHT,
            home: None,
            home_large: None,
            sidebar_pins: None,
            sidebar_collapsed: Vec::new(),
            sidebar_icons: false,
            sidebar_seen: Vec::new(),
        }
    }
}

impl UiPrefs {
    /// The pinned pages, the defaults until the person changes them.
    pub fn pins(&self) -> Vec<crate::cli::Tab> {
        self.sidebar_pins
            .clone()
            .unwrap_or_else(|| crate::sidebar::DEFAULT_PINS.to_vec())
    }

    pub fn clamped_window_size(&self) -> (f32, f32) {
        let w = if self.window_width == 0 {
            DEFAULT_WINDOW_WIDTH
        } else {
            self.window_width.clamp(MIN_WINDOW_WIDTH, MAX_WINDOW_WIDTH)
        };
        let h = if self.window_height == 0 {
            DEFAULT_WINDOW_HEIGHT
        } else {
            self.window_height
                .clamp(MIN_WINDOW_HEIGHT, MAX_WINDOW_HEIGHT)
        };
        (w as f32, h as f32)
    }

    /// Update stored window dimensions from a live resize event; returns `true`
    /// if the clamped integer size actually changed.
    pub fn set_window_size(&mut self, width: f32, height: f32) -> bool {
        if !width.is_finite() || !height.is_finite() {
            return false;
        }
        let w = (width.round() as u32).clamp(MIN_WINDOW_WIDTH, MAX_WINDOW_WIDTH);
        let h = (height.round() as u32).clamp(MIN_WINDOW_HEIGHT, MAX_WINDOW_HEIGHT);
        if self.window_width == w && self.window_height == h {
            return false;
        }
        self.window_width = w;
        self.window_height = h;
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

impl ThemeMode {
    /// In the order of the buttons in Settings, not of the declaration. A
    /// saved theme goes by its name, never by its place here.
    pub const ALL: [ThemeMode; 3] = [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark];

    /// The name on its button.
    pub fn label(self) -> &'static str {
        match self {
            ThemeMode::System => "Auto",
            ThemeMode::Light => "Light",
            ThemeMode::Dark => "Dark",
        }
    }

    pub(super) fn as_ini_str(self) -> &'static str {
        match self {
            ThemeMode::System => "system",
            ThemeMode::Dark => "dark",
            ThemeMode::Light => "light",
        }
    }
}

/// The colour of buttons, selections and highlights.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Accent {
    #[default]
    Clay,
    Blue,
    Green,
    Purple,
    Pink,
    Graphite,
}

impl Accent {
    pub const ALL: [Accent; 6] = [
        Accent::Clay,
        Accent::Blue,
        Accent::Green,
        Accent::Purple,
        Accent::Pink,
        Accent::Graphite,
    ];

    pub fn as_ini_str(self) -> &'static str {
        match self {
            Accent::Clay => "clay",
            Accent::Blue => "blue",
            Accent::Green => "green",
            Accent::Purple => "purple",
            Accent::Pink => "pink",
            Accent::Graphite => "graphite",
        }
    }

    /// The accent with this name; unknown names are `None`.
    pub fn from_name(name: &str) -> Option<Accent> {
        Accent::ALL
            .into_iter()
            .find(|a| a.as_ini_str() == name.trim().to_lowercase())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SecurityPreset {
    #[default]
    Relaxed,
    Normal,
    Strict,
    Custom,
}

impl SecurityPreset {
    /// In the order of the buttons in Settings.
    pub const ALL: [SecurityPreset; 4] = [
        SecurityPreset::Relaxed,
        SecurityPreset::Normal,
        SecurityPreset::Strict,
        SecurityPreset::Custom,
    ];

    /// The name on its button.
    pub fn label(self) -> &'static str {
        match self {
            SecurityPreset::Relaxed => "Relaxed",
            SecurityPreset::Normal => "Normal",
            SecurityPreset::Strict => "Strict",
            SecurityPreset::Custom => "Custom",
        }
    }

    pub(super) fn as_ini_str(self) -> &'static str {
        match self {
            SecurityPreset::Relaxed => "relaxed",
            SecurityPreset::Normal => "normal",
            SecurityPreset::Strict => "strict",
            SecurityPreset::Custom => "custom",
        }
    }
}
