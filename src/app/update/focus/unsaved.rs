//! Edits waiting to be saved, kept where the shutdown hook can reach them:
//! when Sauron is stopped from outside (the session ending, `pkill`), it
//! runs on its own thread and the window's never gets to save.

use sauron::focus::Revision;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, OnceLock},
};

const STOP_HOOK: &str = "focus-edits";

/// Shared with the hook. Every save holds the lock while it writes, and
/// takes out what it wrote, so the hook never puts older text over newer.
#[derive(Clone, Default)]
pub(in crate::app) struct Unsaved(Arc<Mutex<Waiting>>);

#[derive(Default)]
pub(super) struct Waiting {
    /// The Focus folder.
    pub dir: PathBuf,
    /// By file: its text, and the version on disk it was made from.
    pub files: BTreeMap<String, (String, Revision)>,
    /// The hook ran: Sauron is ending and saves nothing more, as it would
    /// take the hook's writes for another app's.
    pub stopped: bool,
}

/// What the hook writes, once armed.
static ARMED: OnceLock<Unsaved> = OnceLock::new();

/// Write what waits when Sauron is stopped from outside.
pub(in crate::app) fn save_on_stop() {
    let edits = ARMED.get_or_init(Unsaved::default).clone();
    sauron::shutdown::on_stop_signal(STOP_HOOK, move || edits.write());
}

impl Unsaved {
    /// The ones the hook writes, if it's armed (tests don't arm it).
    pub(in crate::app) fn for_app() -> Self {
        ARMED.get().cloned().unwrap_or_default()
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn write(&self) {
        let mut waiting = self.lock();
        waiting.stopped = true;
        for (file, (text, mut revision)) in std::mem::take(&mut waiting.files) {
            // Changed elsewhere meanwhile, it goes to a conflict copy.
            let _ = revision.save(&waiting.dir, &file, &text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn waiting(name: &str, disk: &str, text: &str) -> (Unsaved, PathBuf) {
        let dir = std::env::temp_dir().join(format!("sg-unsaved-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Note.md"), disk).unwrap();
        let edits = Unsaved::default();
        {
            let mut w = edits.lock();
            w.dir = dir.clone();
            w.files
                .insert("Note.md".into(), (text.into(), Revision::of("first")));
        }
        (edits, dir)
    }

    #[test]
    fn a_stop_writes_what_waits_but_never_over_a_newer_file() {
        let (edits, dir) = waiting("plain", "first", "typed");
        edits.write();
        assert_eq!(fs::read_to_string(dir.join("Note.md")).unwrap(), "typed");
        // Nothing waits any more: a second stop changes nothing.
        fs::write(dir.join("Note.md"), "newer").unwrap();
        edits.write();
        assert_eq!(fs::read_to_string(dir.join("Note.md")).unwrap(), "newer");
        fs::remove_dir_all(dir).unwrap();

        let (edits, dir) = waiting("newer", "newer", "typed");
        edits.write();
        assert_eq!(fs::read_to_string(dir.join("Note.md")).unwrap(), "newer");
        let copy = fs::read_to_string(dir.join("Note (Sauron conflict).md")).unwrap();
        assert_eq!(copy, "typed");
        fs::remove_dir_all(dir).unwrap();
    }
}
