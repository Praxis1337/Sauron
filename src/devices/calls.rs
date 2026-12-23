//! Whether the person is on a call: an app records the microphone. Heard
//! from the audio server (`pactl`), which says who records, never what.
use super::{audio::pactl, monitor_sources, stream_event};
use std::{
    collections::HashSet,
    io::{BufRead, BufReader},
    process::{Child, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

/// How long to wait before listening again after the audio server went.
const AGAIN: Duration = Duration::from_secs(10);
/// How long to let a burst of announcements pass before asking.
const BURST: Duration = Duration::from_millis(120);

/// Programs that keep the microphone open without anybody talking: level
/// meters and sound effects.
const NOT_CALLS: &[&str] = &[
    "pavucontrol",
    "gnome-control-center",
    "easyeffects",
    "pulseeffects",
    "noisetorch",
];

/// The recordings that make a call, by index, from `pactl list
/// source-outputs`: an app's, of a microphone (not of a speaker's
/// "monitor"). One on hold (corked, as some apps do while muted) doesn't
/// begin a call, but keeps one it began (it's in `was`).
pub fn calls(outputs: &str, monitors: &HashSet<u32>, was: &HashSet<u32>) -> HashSet<u32> {
    let mut found = HashSet::new();
    let mut parts = outputs.split("Source Output #");
    parts.next();
    for part in parts {
        let mut lines = part.lines();
        let Some(index) = lines.next().and_then(|l| l.trim().parse::<u32>().ok()) else {
            continue;
        };
        let mut counts = true;
        let mut corked = false;
        for line in lines.map(str::trim) {
            if let Some(v) = line.strip_prefix("Source:") {
                counts &= !v.trim().parse().is_ok_and(|s| monitors.contains(&s));
            } else if let Some(v) = line.strip_prefix("Driver:") {
                // The audio server's own (echo cancelling, a loopback).
                counts &= !v.trim().starts_with("module-");
            } else if let Some(v) = line.strip_prefix("Corked:") {
                corked = v.trim() == "yes";
            } else if let Some((key, v)) = line.split_once('=') {
                let v = v.trim().trim_matches('"');
                counts &= match key.trim() {
                    "media.name" => v != "Peak detect",
                    "application.process.binary" => !NOT_CALLS.contains(&v),
                    _ => true,
                };
            }
        }
        if counts && (!corked || was.contains(&index)) {
            found.insert(index);
        }
    }
    found
}

/// The listener. Dropping it ends it.
pub struct CallWatch {
    stop: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
    thread: Option<std::thread::Thread>,
}

impl Drop for CallWatch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        end(&self.child);
        if let Some(t) = &self.thread {
            t.unpark();
        }
    }
}

fn end(child: &Mutex<Option<Child>>) {
    let child = child.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(mut child) = child {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Tell `on` whether a call is on: once at first, then whenever it changes.
pub fn watch_calls(on: impl Fn(bool) + Send + 'static) -> CallWatch {
    let stop = Arc::new(AtomicBool::new(false));
    let child = Arc::new(Mutex::new(None));
    let (stopped, slot) = (stop.clone(), child.clone());
    let thread = std::thread::Builder::new()
        .name("calls".into())
        .spawn(move || {
            let mut was = HashSet::new();
            let mut told = None;
            while !stopped.load(Ordering::SeqCst) {
                listen(&stopped, &slot, &mut was, &mut |call| {
                    if told.replace(call) != Some(call) {
                        on(call);
                    }
                });
                end(&slot);
                if !stopped.load(Ordering::SeqCst) {
                    std::thread::park_timeout(AGAIN);
                }
            }
        })
        .ok()
        .map(|t| t.thread().clone());
    CallWatch {
        stop,
        child,
        thread,
    }
}

/// Listen until the audio server goes, or the watch ends.
fn listen(
    stopped: &AtomicBool,
    slot: &Mutex<Option<Child>>,
    was: &mut HashSet<u32>,
    tell: &mut dyn FnMut(bool),
) {
    let out = {
        // Under the lock: a watch ending now sees the child, or stops this.
        let mut slot = slot.lock().unwrap_or_else(|e| e.into_inner());
        if stopped.load(Ordering::SeqCst) {
            return;
        }
        let child = crate::tools::command("pactl")
            .arg("subscribe")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = child else { return };
        let out = child.stdout.take();
        *slot = Some(child);
        out
    };
    let Some(out) = out else { return };
    let mut out = BufReader::new(out);
    let mut ask = || {
        let (Some(sources), Some(outputs)) = (
            pactl(&["list", "sources", "short"]),
            pactl(&["list", "source-outputs"]),
        ) else {
            return;
        };
        *was = calls(&outputs, &monitor_sources(&sources), was);
        tell(!was.is_empty());
    };
    ask();
    let mut line = Vec::new();
    loop {
        line.clear();
        // Read as bytes: a line that isn't text is no reason to stop.
        match out.read_until(b'\n', &mut line) {
            Ok(n) if n > 0 => {}
            _ => return,
        }
        if !recording_event(&String::from_utf8_lossy(&line)) {
            continue;
        }
        std::thread::sleep(BURST);
        while out.buffer().contains(&b'\n') {
            line.clear();
            if out.read_until(b'\n', &mut line).is_err() {
                return;
            }
        }
        ask();
    }
}

/// A recording began, ended, or changed (put on hold, moved to another
/// microphone).
fn recording_event(line: &str) -> bool {
    stream_event(line).is_some() || line.trim().starts_with("Event 'change' on source-output #")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(index: u32, source: u32, more: &str) -> String {
        format!(
            "Source Output #{index}\n\tDriver: protocol-native.c\n\tSource: {source}\n\tCorked: no\n{more}\n"
        )
    }

    #[test]
    fn an_app_on_the_microphone_is_a_call() {
        let monitors = HashSet::from([0]);
        let none = HashSet::new();
        let on = |s: &str| calls(s, &monitors, &none);
        let discord = "\t\tapplication.process.binary = \"Discord\"\n";
        assert_eq!(on(&output(7, 1, discord)), HashSet::from([7]));
        assert!(on("").is_empty());
        // Recording the speakers, a level meter, sound effects, the audio
        // server's own: none is a call.
        assert!(on(&output(7, 0, discord)).is_empty());
        for more in [
            "\t\tmedia.name = \"Peak detect\"\n",
            "\t\tapplication.process.binary = \"easyeffects\"\n",
        ] {
            assert!(on(&output(7, 1, more)).is_empty(), "{more}");
        }
        let echo = output(7, 1, "").replace("protocol-native.c", "module-echo-cancel.c");
        assert!(on(&echo).is_empty());
        // Next to one of those, a call is still seen.
        let both = output(7, 0, "") + &output(9, 1, discord);
        assert_eq!(on(&both), HashSet::from([9]));
    }

    #[test]
    fn a_recording_on_hold_keeps_a_call_but_doesn_t_begin_one() {
        let held = output(7, 1, "").replace("Corked: no", "Corked: yes");
        let none = HashSet::new();
        assert!(calls(&held, &none, &none).is_empty());
        let was = HashSet::from([7]);
        assert_eq!(calls(&held, &none, &was), was);
    }

    #[test]
    fn only_recordings_are_asked_about() {
        assert!(recording_event("Event 'new' on source-output #2"));
        assert!(recording_event("Event 'change' on source-output #2\n"));
        assert!(!recording_event("Event 'change' on sink-input #2"));
        assert!(!recording_event("Event 'new' on client #44"));
    }
}
