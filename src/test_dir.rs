//! A folder of its own for each of the library's tests, removed when the test
//! ends, also when it fails.
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) struct TestDir {
    pub path: PathBuf,
}

impl TestDir {
    /// A new empty folder in the system's temporary one, `label` in its name.
    pub fn new(label: &str) -> Self {
        static MADE: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let nth = MADE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "sauron-unit-{label}-{}-{nanos}-{nth}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("make a test folder");
        Self { path }
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
