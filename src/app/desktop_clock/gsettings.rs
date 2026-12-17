//! Running short programs with a time limit: `gsettings`, for the island's
//! glass, GNOME's clock and banners, and the app's own reads of GNOME's
//! settings.
use std::{
    io::Read,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// How long a `gsettings` call may take before it's stopped: a stalled
/// settings service must not hold up drawing or shutdown.
const GSETTINGS_LIMIT: Duration = Duration::from_secs(2);

/// What running a program gave.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum Ran {
    /// It succeeded and printed this.
    Done(String),
    /// It isn't installed.
    Missing,
    /// It ran and failed. For gsettings: no such schema or key.
    Refused,
    /// It couldn't start, or took too long and was stopped.
    Stalled,
}

impl Ran {
    pub(in crate::app) fn ok(self) -> Option<String> {
        match self {
            Ran::Done(out) => Some(out),
            _ => None,
        }
    }
}

/// `gsettings` with `args`, for at most two seconds.
pub(in crate::app) fn gsettings(args: &[&str]) -> Ran {
    let mut cmd = sauron::tools::command("gsettings");
    cmd.args(args);
    run_within(cmd, GSETTINGS_LIMIT)
}

/// Run `cmd` for at most `limit`, then stop it. Only for short output: it's
/// read once the program ends.
fn run_within(mut cmd: Command, limit: Duration) -> Ran {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ran::Missing,
        Err(_) => return Ran::Stalled,
    };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                if let Some(mut pipe) = child.stdout.take() {
                    let _ = pipe.read_to_string(&mut out);
                }
                return if status.success() {
                    Ran::Done(out)
                } else {
                    Ran::Refused
                };
            }
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(3)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Ran::Stalled;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_run_for_a_limited_time() {
        let sh = |script: &str| {
            let mut c = sauron::tools::command("sh");
            c.args(["-c", script]);
            c
        };
        let limit = Duration::from_secs(2);
        assert_eq!(run_within(sh("echo on"), limit), Ran::Done("on\n".into()));
        assert_eq!(run_within(sh("exit 1"), limit), Ran::Refused);
        let start = Instant::now();
        assert_eq!(
            run_within(sh("sleep 10"), Duration::from_millis(100)),
            Ran::Stalled
        );
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "stopped, not waited"
        );
        let missing = sauron::tools::command("sauron-no-such-program");
        assert_eq!(run_within(missing, limit), Ran::Missing);
    }
}
