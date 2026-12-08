//! Tabler icons (MIT, see assets/icons/LICENSE), bundled as a 51-glyph subset.
//!
//! To add an icon, look up its codepoint in tabler-icons.css from
//! @tabler/icons-webfont 3.19.0, add it below, and rebuild the subset with
//! `pyftsubset tabler-icons.ttf --unicodes=<all codepoints> --no-hinting
//! --layout-features='' --drop-tables+=GSUB,GPOS,GDEF`.
use iced::{widget::text, Font};

pub const FONT_BYTES: &[u8] = include_bytes!("../assets/icons/tabler-icons.ttf");
pub const FONT: Font = Font::with_name("tabler-icons");

#[derive(Clone, Copy)]
#[allow(dead_code)]
pub enum Icon {
    Radar,
    Lock,
    LockOpen,
    Settings,
    Eye,
    AlertTriangle,
    FaceId,
    Plus,
    ChevronRight,
    X,
    Verified,
    Folder,
    Trash,
    FileText,
    Shield,
    Refresh,
    Pause,
    Play,
    List,
    Activity,
    Desktop,
    Headset,
    Users,
    ScreenShare,
    ExternalLink,
    AlertCircle,
    InfoCircle,
    Power,
    Download,
    Minus,
    Check,
    Key,
    FolderOpen,
    ShieldLock,
    World,
    Resize,
    /// Log time.
    Clock,
    /// The notes graph.
    Graph,
    /// The Focus page.
    Target,
    /// The Notes page.
    Notebook,
    /// Undo, Restore.
    Restore,
    /// Keyboard shortcuts.
    Keyboard,
    /// Fold the sidebar to icons, and bring its names back.
    SidebarCollapse,
    SidebarExpand,
}

impl Icon {
    pub fn glyph(self) -> char {
        use Icon::*;
        let code = match self {
            Radar => 0xf017,
            Lock => 0xeae2,
            LockOpen => 0xeae1,
            Settings => 0xeb20,
            Eye => 0xea9a,
            AlertTriangle => 0xea06,
            FaceId => 0xea9b,
            Plus => 0xeb0b,
            ChevronRight => 0xea61,
            X => 0xeb55,
            Verified => 0xf1f8,
            Folder => 0xeaad,
            Trash => 0xeb41,
            FileText => 0xeaa2,
            Shield => 0xeb24,
            Refresh => 0xeb13,
            Pause => 0xed45,
            Play => 0xed46,
            List => 0xeb6b,
            Activity => 0xed23,
            Desktop => 0xea89,
            Headset => 0xeb90,
            Users => 0xebf2,
            ScreenShare => 0xed18,
            ExternalLink => 0xea99,
            AlertCircle => 0xea05,
            InfoCircle => 0xeac5,
            Power => 0xeb0d,
            Download => 0xea96,
            Minus => 0xeaf2,
            Check => 0xea5e,
            Key => 0xeac7,
            FolderOpen => 0xfaf7,
            ShieldLock => 0xed58,
            World => 0xeb54,
            Resize => 0xeecf,
            Clock => 0xea70,
            Graph => 0xf098,
            Target => 0xeb35,
            Notebook => 0xeb96,
            Restore => 0xeb77,
            Keyboard => 0xebd6,
            SidebarCollapse => 0xf004,
            SidebarExpand => 0xf005,
        };
        char::from_u32(code).unwrap_or(' ')
    }
}

pub fn icon<'a>(i: Icon, size: u16) -> iced::widget::Text<'a> {
    text(i.glyph())
        .font(FONT)
        .size(f32::from(size))
        .line_height(1.0)
        .shaping(iced::widget::text::Shaping::Basic)
}
