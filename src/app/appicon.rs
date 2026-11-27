//! Browsers' own app icons, as the desktop's app menu shows them.
//!
//! The icon name comes from the browser's `.desktop` file (its `Icon=`
//! line); the picture is the largest PNG of that name in the usual icon
//! folders (system, the person's own, Flatpak). SVG-only icons aren't
//! drawn: the caller shows its own glyph instead.

use beaucold::browsers::Browser;
use iced::widget::image::Handle;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Looked up once per browser: reading icon files on every frame would be
/// wasteful, and the icons don't change while BeauCold runs.
static CACHE: OnceLock<Mutex<HashMap<&'static str, Option<Handle>>>> = OnceLock::new();

/// The browser's icon, if one can be found and read.
pub fn browser_icon(home: &Path, browser: &Browser) -> Option<Handle> {
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    cache
        .entry(browser.id)
        .or_insert_with(|| find(home, browser))
        .clone()
}

fn data_dirs(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join(".local/share"),
        home.join(".local/share/flatpak/exports/share"),
        PathBuf::from("/var/lib/flatpak/exports/share"),
        PathBuf::from("/usr/local/share"),
        PathBuf::from("/usr/share"),
    ]
}

fn find(home: &Path, browser: &Browser) -> Option<Handle> {
    let dirs = data_dirs(home);
    // Icon names from the launchers, then the launchers' own names.
    let mut names: Vec<String> = Vec::new();
    for launcher in browser.launchers {
        for dir in &dirs {
            let Ok(text) = std::fs::read_to_string(dir.join("applications").join(launcher)) else {
                continue;
            };
            if let Some(icon) = text
                .lines()
                .find_map(|l| l.strip_prefix("Icon="))
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                names.push(icon.to_string());
            }
        }
        names.push(launcher.trim_end_matches(".desktop").to_string());
    }
    names.dedup();
    for name in &names {
        if let Some(handle) = load(&dirs, name) {
            return Some(handle);
        }
    }
    None
}

fn load(dirs: &[PathBuf], name: &str) -> Option<Handle> {
    // An absolute path in `Icon=`.
    if name.starts_with('/') {
        return name
            .ends_with(".png")
            .then(|| read_png(Path::new(name)))
            .flatten();
    }
    let mut candidates = Vec::new();
    for dir in dirs {
        for size in ["256x256", "128x128", "96x96", "64x64", "48x48"] {
            candidates.push(dir.join(format!("icons/hicolor/{size}/apps/{name}.png")));
        }
        candidates.push(dir.join(format!("pixmaps/{name}.png")));
    }
    candidates.iter().find_map(|p| read_png(p))
}

fn read_png(path: &Path) -> Option<Handle> {
    let bytes = std::fs::read(path).ok()?;
    let picture = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .ok()?
        .into_rgba8();
    let (w, h) = picture.dimensions();
    Some(Handle::from_rgba(w, h, picture.into_raw()))
}
