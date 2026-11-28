//! The desktop's own folder chooser, for picking a folder to protect.
//!
//! GNOME's chooser comes from `zenity`; KDE's from `kdialog`. Both are run from
//! the fixed system directories only (see `beaucold::tools`).
use std::{path::Path, process::Stdio};

/// Ask the person to choose a folder, starting in `start`. `Ok(None)` when
/// they cancel.
pub fn choose_folder(start: &Path) -> Result<Option<String>, String> {
    choose_folder_titled(start, "Choose a folder to protect")
}

/// Ask the person to choose a folder with a custom dialog title.
pub fn choose_folder_titled(start: &Path, title: &str) -> Result<Option<String>, String> {
    let zenity = beaucold::tools::path("zenity");
    let kdialog = beaucold::tools::path("kdialog");
    let mut start = start.as_os_str().to_owned();
    start.push("/");
    let mut command = if zenity.is_file() {
        let mut c = beaucold::tools::hardened(zenity);
        c.args(["--file-selection", "--directory"])
            .arg(format!("--title={title}"))
            .arg({
                let mut a = std::ffi::OsString::from("--filename=");
                a.push(&start);
                a
            });
        c
    } else if kdialog.is_file() {
        let mut c = beaucold::tools::hardened(kdialog);
        c.arg("--getexistingdirectory")
            .arg(&start)
            .arg("--title")
            .arg(title);
        c
    } else {
        return Err(
            "No folder chooser is installed (zenity for GNOME, kdialog for KDE). Type the folder's path instead."
                .into(),
        );
    };
    let output = command
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("Could not open the folder chooser: {e}"))?;
    parse(output.status.code(), &output.stdout)
}

/// Ask the person to choose one or more files to send. `Ok(None)` when cancelled.
pub fn choose_files(start: &Path) -> Result<Option<Vec<std::path::PathBuf>>, String> {
    let zenity = beaucold::tools::path("zenity");
    let kdialog = beaucold::tools::path("kdialog");
    let mut start = start.as_os_str().to_owned();
    start.push("/");
    let mut command = if zenity.is_file() {
        let mut c = beaucold::tools::hardened(zenity);
        c.args([
            "--file-selection",
            "--multiple",
            "--separator=\n",
            "--title=Choose files to send",
        ])
        .arg({
            let mut a = std::ffi::OsString::from("--filename=");
            a.push(&start);
            a
        });
        c
    } else if kdialog.is_file() {
        let mut c = beaucold::tools::hardened(kdialog);
        c.arg("--getopenfilename")
            .arg(&start)
            .arg("--multiple")
            .arg("--separate-output")
            .arg("--title")
            .arg("Choose files to send");
        c
    } else {
        return Err(
            "No file chooser is installed (zenity for GNOME, kdialog for KDE). Drag and drop files into the window instead."
                .into(),
        );
    };
    let output = command
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("Could not open the file chooser: {e}"))?;
    parse_multi(output.status.code(), &output.stdout)
}

fn parse_multi(
    status: Option<i32>,
    stdout: &[u8],
) -> Result<Option<Vec<std::path::PathBuf>>, String> {
    match status {
        Some(0) => {
            let text = String::from_utf8(stdout.to_vec())
                .map_err(|_| "One of the chosen filenames isn't valid text.".to_string())?;
            let paths: Vec<std::path::PathBuf> = text
                .lines()
                .filter(|l| !l.is_empty())
                .map(std::path::PathBuf::from)
                .collect();
            if paths.is_empty() {
                Ok(None)
            } else {
                Ok(Some(paths))
            }
        }
        Some(1) => Ok(None),
        _ => Err("The file chooser closed unexpectedly.".into()),
    }
}

/// Read the chooser's answer: exit status 0 with the path on stdout, or 1
/// when cancelled.
fn parse(status: Option<i32>, stdout: &[u8]) -> Result<Option<String>, String> {
    match status {
        Some(0) => {
            let path = String::from_utf8(stdout.to_vec())
                .map_err(|_| "The chosen folder's name isn't valid text.".to_string())?;
            let path = path.strip_suffix('\n').unwrap_or(&path);
            if path.is_empty() || path.contains('\n') {
                return Err("The folder chooser returned an unexpected answer.".into());
            }
            Ok(Some(path.to_owned()))
        }
        Some(1) => Ok(None),
        _ => Err("The folder chooser closed unexpectedly. Type the folder's path instead.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_chosen_folder_or_a_cancel() {
        assert_eq!(
            parse(Some(0), b"/home/me/Private Files\n"),
            Ok(Some("/home/me/Private Files".into()))
        );
        assert_eq!(parse(Some(1), b""), Ok(None));
        assert!(parse(Some(0), b"\n").is_err());
        assert!(parse(Some(0), b"/a\n/b\n").is_err());
        assert!(parse(Some(5), b"").is_err());
        assert!(parse(None, b"").is_err());
    }
}
