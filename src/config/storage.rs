use super::{AppPaths, ConfigError, SecurityPreset, ThemeMode};
use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Read};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub(super) fn read_ini_bytes(paths: &AppPaths) -> Result<Option<Vec<u8>>, ConfigError> {
    if let Ok(rel) = paths.config_dir.strip_prefix(&paths.home_dir) {
        let mut cur = paths.home_dir.clone();
        for comp in rel.components() {
            cur.push(comp);
            match fs::symlink_metadata(&cur) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(ConfigError::SymlinkDetected(cur));
                    }
                    if !meta.is_dir() {
                        return Err(ConfigError::NotADirectory(cur));
                    }
                }
                Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
                Err(err) => {
                    return Err(ConfigError::Io {
                        path: cur,
                        source: err,
                    });
                }
            }
        }
    } else {
        match fs::symlink_metadata(&paths.config_dir) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(ConfigError::SymlinkDetected(paths.config_dir.clone()));
                }
                if !meta.is_dir() {
                    return Err(ConfigError::NotADirectory(paths.config_dir.clone()));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            Err(err) => {
                return Err(ConfigError::Io {
                    path: paths.config_dir.clone(),
                    source: err,
                });
            }
        }
    }

    match fs::symlink_metadata(&paths.settings_file) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(ConfigError::SymlinkDetected(paths.settings_file.clone()));
            }
            if !meta.is_file() {
                return Err(ConfigError::NotARegularFile(paths.settings_file.clone()));
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(ConfigError::Io {
                path: paths.settings_file.clone(),
                source: err,
            });
        }
    }

    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&paths.settings_file)
        .map_err(|err| map_open_err(&paths.settings_file, err))?;

    let meta = file.metadata().map_err(|err| ConfigError::Io {
        path: paths.settings_file.clone(),
        source: err,
    })?;
    if !meta.file_type().is_file() {
        return Err(ConfigError::NotARegularFile(paths.settings_file.clone()));
    }

    let mut raw = Vec::new();
    file.read_to_end(&mut raw).map_err(|err| ConfigError::Io {
        path: paths.settings_file.clone(),
        source: err,
    })?;

    Ok(Some(raw))
}

pub(super) fn ensure_secure_config_dir(paths: &AppPaths) -> Result<fs::File, ConfigError> {
    let config_dir = &paths.config_dir;
    if let Ok(rel) = config_dir.strip_prefix(&paths.home_dir) {
        let mut cur = paths.home_dir.clone();
        for comp in rel.components() {
            cur.push(comp);
            match fs::symlink_metadata(&cur) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(ConfigError::SymlinkDetected(cur));
                    }
                    if !meta.is_dir() {
                        return Err(ConfigError::NotADirectory(cur));
                    }
                }
                Err(err) if err.kind() == ErrorKind::NotFound => {
                    match DirBuilder::new().mode(0o700).create(&cur) {
                        Ok(()) => {}
                        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                            let meta =
                                fs::symlink_metadata(&cur).map_err(|meta_err| ConfigError::Io {
                                    path: cur.clone(),
                                    source: meta_err,
                                })?;
                            if meta.file_type().is_symlink() {
                                return Err(ConfigError::SymlinkDetected(cur));
                            }
                            if !meta.is_dir() {
                                return Err(ConfigError::NotADirectory(cur));
                            }
                        }
                        Err(e) => {
                            return Err(ConfigError::Io {
                                path: cur,
                                source: e,
                            });
                        }
                    }
                }
                Err(err) => {
                    return Err(ConfigError::Io {
                        path: cur,
                        source: err,
                    });
                }
            }
        }
    } else {
        match fs::symlink_metadata(config_dir) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(ConfigError::SymlinkDetected(config_dir.clone()));
                }
                if !meta.is_dir() {
                    return Err(ConfigError::NotADirectory(config_dir.clone()));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                if let Some(parent) = config_dir.parent() {
                    if !parent.as_os_str().is_empty() {
                        fs::create_dir_all(parent).map_err(|e| ConfigError::Io {
                            path: parent.to_path_buf(),
                            source: e,
                        })?;
                    }
                }
                match DirBuilder::new().mode(0o700).create(config_dir) {
                    Ok(()) => {}
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                        let meta = fs::symlink_metadata(config_dir).map_err(|meta_err| {
                            ConfigError::Io {
                                path: config_dir.clone(),
                                source: meta_err,
                            }
                        })?;
                        if meta.file_type().is_symlink() {
                            return Err(ConfigError::SymlinkDetected(config_dir.clone()));
                        }
                        if !meta.is_dir() {
                            return Err(ConfigError::NotADirectory(config_dir.clone()));
                        }
                    }
                    Err(e) => {
                        return Err(ConfigError::Io {
                            path: config_dir.clone(),
                            source: e,
                        });
                    }
                }
            }
            Err(err) => {
                return Err(ConfigError::Io {
                    path: config_dir.clone(),
                    source: err,
                });
            }
        }
    }

    let dir_file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(config_dir)
        .map_err(|err| map_open_err(config_dir, err))?;

    let meta = dir_file.metadata().map_err(|err| ConfigError::Io {
        path: config_dir.clone(),
        source: err,
    })?;
    if !meta.is_dir() {
        return Err(ConfigError::NotADirectory(config_dir.clone()));
    }
    if (meta.mode() & 0o777) != 0o700 {
        dir_file
            .set_permissions(Permissions::from_mode(0o700))
            .map_err(|err| ConfigError::Io {
                path: config_dir.clone(),
                source: err,
            })?;
    }

    Ok(dir_file)
}

pub(super) fn map_open_err(path: &Path, err: io::Error) -> ConfigError {
    match err.raw_os_error() {
        Some(libc::ELOOP) => ConfigError::SymlinkDetected(path.to_path_buf()),
        Some(libc::ENOTDIR) => ConfigError::NotADirectory(path.to_path_buf()),
        _ => ConfigError::Io {
            path: path.to_path_buf(),
            source: err,
        },
    }
}

pub(super) fn trim_ascii_bytes(mut bytes: &[u8]) -> &[u8] {
    while let Some((&first, rest)) = bytes.split_first() {
        if first.is_ascii_whitespace() {
            bytes = rest;
        } else {
            break;
        }
    }
    while let Some((&last, rest)) = bytes.split_last() {
        if last.is_ascii_whitespace() {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}

pub(super) fn parse_utf8_trimmed(
    val: &[u8],
    line: usize,
    key: &str,
) -> Result<String, ConfigError> {
    let trimmed = trim_ascii_bytes(val);
    let s = std::str::from_utf8(trimmed).map_err(|_| ConfigError::Parse {
        line,
        message: format!("non-UTF-8 value for '{key}'"),
    })?;
    Ok(s.to_ascii_lowercase())
}

pub(super) fn parse_bool(val: &[u8], line: usize) -> Result<bool, ConfigError> {
    match parse_utf8_trimmed(val, line, "boolean")?.as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        other => Err(ConfigError::Parse {
            line,
            message: format!("invalid boolean '{other}'"),
        }),
    }
}

pub(super) fn parse_theme(val: &[u8], line: usize) -> Result<ThemeMode, ConfigError> {
    match parse_utf8_trimmed(val, line, "theme")?.as_str() {
        "system" => Ok(ThemeMode::System),
        "dark" | "yaru dark" | "yaru_dark" | "yaru-dark" | "default" => Ok(ThemeMode::Dark),
        "light" | "yaru light" | "yaru_light" | "yaru-light" => Ok(ThemeMode::Light),
        other => Err(ConfigError::Parse {
            line,
            message: format!("invalid theme '{other}'"),
        }),
    }
}

pub(super) fn parse_preset(val: &[u8], line: usize) -> Result<SecurityPreset, ConfigError> {
    match parse_utf8_trimmed(val, line, "preset")?.as_str() {
        "relaxed" => Ok(SecurityPreset::Relaxed),
        "normal" => Ok(SecurityPreset::Normal),
        "strict" => Ok(SecurityPreset::Strict),
        "custom" => Ok(SecurityPreset::Custom),
        other => Err(ConfigError::Parse {
            line,
            message: format!("invalid preset '{other}'"),
        }),
    }
}

pub(super) fn parse_encrypt_dirs(val: &[u8], line: usize) -> Result<Vec<PathBuf>, ConfigError> {
    let trimmed = trim_ascii_bytes(val);
    if trimmed
        .iter()
        .any(|&b| b == b'\0' || b == b'\r' || b == b'\n')
    {
        return Err(ConfigError::Parse {
            line,
            message: "control byte in encrypt_dirs".to_string(),
        });
    }

    let mut dirs = Vec::new();
    let mut seg = Vec::new();
    let mut escaped = false;

    for &b in trimmed {
        if escaped {
            match b {
                b'\\' => seg.push(b'\\'),
                b';' => seg.push(b';'),
                other => {
                    seg.push(b'\\');
                    seg.push(other);
                }
            }
            escaped = false;
        } else if b == b'\\' {
            escaped = true;
        } else if b == b';' {
            if !seg.is_empty() {
                dirs.push(PathBuf::from(OsString::from_vec(std::mem::take(&mut seg))));
            }
        } else {
            seg.push(b);
        }
    }

    if escaped {
        seg.push(b'\\');
    }
    if !seg.is_empty() {
        dirs.push(PathBuf::from(OsString::from_vec(seg)));
    }

    Ok(dirs)
}
