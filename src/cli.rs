#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    /// The start page: greeting, log time and the tools.
    Home,
    Monitor,
    Vault,
    /// Time the session was in use (planned).
    LogTime,
    /// Sharing files over the cluster's network (planned).
    Share,
    /// Eyes Comfort: non-gamma screen dimming, color tint & 20-20-20 breaks.
    Eyes,
    /// Focus & Flow: a focus timer and tasks.
    Focus,
    /// Notes: Markdown vault with folders, links, and graph.
    Notes,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliAction {
    RunGui { initial_tab: Tab },
    PrintVersion,
    PrintHelp,
}

/// The name this program answers `--version` with.
///
/// Whether Sauron was started by the login entry (`SAURON_LOGIN=1`, or
/// `SCREENGUARD_LOGIN=1` in entries written before the rename), to start in
/// the background.
pub fn started_at_login() -> bool {
    ["SAURON_LOGIN", "SCREENGUARD_LOGIN"]
        .iter()
        .any(|name| std::env::var_os(name).as_deref() == Some(std::ffi::OsStr::new("1")))
}

/// Normally `sauron`. Started as `beaucold` or `screenguard` (an install that
/// began before the rename) or as `next` (the name older updaters give a
/// downloaded update while they test it), it answers the matching legacy name
/// so those updaters accept the startup check.
pub fn program_name(argv0: &std::ffi::OsStr) -> &'static str {
    match std::path::Path::new(argv0)
        .file_name()
        .and_then(|n| n.to_str())
    {
        Some("screenguard" | "next") => "screenguard",
        Some("beaucold") => "beaucold",
        _ => "sauron",
    }
}

pub fn version_text() -> String {
    let argv0 = std::env::args_os().next().unwrap_or_default();
    format!("{} {}", program_name(&argv0), env!("CARGO_PKG_VERSION"))
}

pub fn usage_text() -> &'static str {
    "Usage: sauron [OPTIONS]\n\
     \n\
     Options:\n\
     \x20 --gui           Open Home (default)\n\
     \x20 --settings      Open Settings\n\
     \x20 --foreground    Stay attached to the terminal\n\
     \x20 --version, -V   Print version information and exit\n\
     \x20 --help, -h      Print this help information"
}

pub fn parse_cli_args<I: IntoIterator<Item = String>>(args: I) -> Result<CliAction, String> {
    let mut has_settings = false;
    let mut has_version = false;

    for arg in args {
        match arg.as_str() {
            "--gui" => {}
            "--settings" => {
                has_settings = true;
            }
            "--version" | "-V" => {
                has_version = true;
            }
            "--help" | "-h" => {
                return Ok(CliAction::PrintHelp);
            }
            other => {
                return Err(format!("Unknown argument: '{other}'\n\n{}", usage_text()));
            }
        }
    }

    if has_version {
        return Ok(CliAction::PrintVersion);
    }

    let initial_tab = if has_settings {
        Tab::Settings
    } else {
        Tab::Home
    };
    Ok(CliAction::RunGui { initial_tab })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_as_screenguard_only_for_old_names() {
        let name = |s: &str| program_name(std::ffi::OsStr::new(s));
        assert_eq!(name("/usr/bin/sauron"), "sauron");
        assert_eq!(name("sauron"), "sauron");
        assert_eq!(name("/usr/bin/beaucold"), "beaucold");
        assert_eq!(name("beaucold"), "beaucold");
        assert_eq!(
            name("/home/u/.local/share/screenguard-app/bin/screenguard"),
            "screenguard"
        );
        assert_eq!(
            name("/home/u/.local/share/screenguard-app/bin/.sg-update-1-2/next"),
            "screenguard"
        );
        assert_eq!(name(""), "sauron");
    }

    fn parse(args: &[&str]) -> Result<CliAction, String> {
        parse_cli_args(args.iter().map(|s| (*s).to_string()))
    }

    fn gui(initial_tab: Tab) -> Result<CliAction, String> {
        Ok(CliAction::RunGui { initial_tab })
    }

    #[test]
    fn cli_no_args_defaults_to_home() {
        assert_eq!(parse(&[]), gui(Tab::Home));
    }

    #[test]
    fn cli_gui_flag_selects_home() {
        assert_eq!(parse(&["--gui"]), gui(Tab::Home));
    }

    #[test]
    fn cli_settings_flag_selects_settings() {
        assert_eq!(parse(&["--settings"]), gui(Tab::Settings));
    }

    #[test]
    fn cli_combined_flags_are_order_independent() {
        assert_eq!(parse(&["--gui", "--settings"]), gui(Tab::Settings));
        assert_eq!(parse(&["--settings", "--gui"]), gui(Tab::Settings));
    }

    #[test]
    fn cli_version_and_short_v_return_print_version() {
        assert_eq!(parse(&["--version"]), Ok(CliAction::PrintVersion));
        assert_eq!(parse(&["-V"]), Ok(CliAction::PrintVersion));
        assert_eq!(parse(&["--gui", "--version"]), Ok(CliAction::PrintVersion));
    }

    #[test]
    fn cli_version_still_validates_remaining_args() {
        let err = parse(&["--version", "--unknown"]).unwrap_err();
        assert!(err.contains("Unknown argument: '--unknown'"));
    }

    #[test]
    fn cli_rejects_unknown_empty_positional_and_removed_args() {
        assert!(parse(&["--bogus"]).is_err());
        assert!(parse(&[""]).is_err());
        assert!(parse(&["unexpected-positional"]).is_err());
        assert!(parse(&["--logout"]).is_err());
    }

    #[test]
    fn help_is_a_successful_action() {
        assert_eq!(parse(&["--help"]), Ok(CliAction::PrintHelp));
        assert_eq!(parse(&["-h"]), Ok(CliAction::PrintHelp));
    }
}
