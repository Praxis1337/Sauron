pub const DEFAULT_VNC_LOG: &str = "/var/log/x11vnc.log";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

impl ThemeMode {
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
    Relaxed,
    #[default]
    Normal,
    Strict,
    Custom,
}

impl SecurityPreset {
    pub(super) fn as_ini_str(self) -> &'static str {
        match self {
            SecurityPreset::Relaxed => "relaxed",
            SecurityPreset::Normal => "normal",
            SecurityPreset::Strict => "strict",
            SecurityPreset::Custom => "custom",
        }
    }
}
