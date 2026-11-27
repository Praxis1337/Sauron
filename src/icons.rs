//! Tabler icons (MIT, see assets/icons/LICENSE), bundled as a 43-glyph subset.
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
    Snowflake,
    FaceId,
    Plus,
    ChevronRight,
    X,
    Verified,
    Folder,
    Trash,
    FileText,
    Plug,
    Shield,
    Palette,
    Refresh,
    Pause,
    Play,
    List,
    Activity,
    Desktop,
    School,
    Headset,
    Users,
    Terminal,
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
    Loader,
    ShieldLock,
    World,
    Resize,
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
            Snowflake => 0xec0b,
            FaceId => 0xea9b,
            Plus => 0xeb0b,
            ChevronRight => 0xea61,
            X => 0xeb55,
            Verified => 0xf1f8,
            Folder => 0xeaad,
            Trash => 0xeb41,
            FileText => 0xeaa2,
            Plug => 0xebd9,
            Shield => 0xeb24,
            Palette => 0xeb01,
            Refresh => 0xeb13,
            Pause => 0xed45,
            Play => 0xed46,
            List => 0xeb6b,
            Activity => 0xed23,
            Desktop => 0xea89,
            School => 0xecf7,
            Headset => 0xeb90,
            Users => 0xebf2,
            Terminal => 0xebef,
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
            Loader => 0xf226,
            ShieldLock => 0xed58,
            World => 0xeb54,
            Resize => 0xeecf,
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
