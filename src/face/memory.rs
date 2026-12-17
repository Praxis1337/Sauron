//! Giving the face models' memory back once a face job ends.
//!
//! Loading ArcFace peaks near 580 MiB. Dropping the models frees it, but
//! glibc keeps much of the freed memory in the arena of the thread that did
//! the work (250 to 370 MiB in our runs, with almost nothing still in use),
//! for the rest of the session; after the trim about 20 MiB is left. The island runs in this same process,
//! so on a machine short of memory that dead weight gets swapped out and
//! competes with it. `malloc_trim` hands it back to the system.

/// Gives freed memory back to the system when dropped, so it runs however
/// a face job ends, errors included. Declare it before the models, so it
/// is dropped after them.
pub(crate) struct GiveBack;

impl Drop for GiveBack {
    fn drop(&mut self) {
        give_back();
    }
}

/// Return the free memory every malloc arena holds to the system.
pub(crate) fn give_back() {
    // Only glibc has malloc_trim; other C libraries give memory back
    // differently, and then there is nothing to do here.
    #[cfg(target_env = "gnu")]
    // SAFETY: malloc_trim only releases memory malloc already counts as
    // free, and locks each arena itself while other threads allocate.
    unsafe {
        libc::malloc_trim(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// One field of /proc/self/status, in MiB.
    fn status_mib(field: &str) -> f64 {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let line = status
            .lines()
            .find(|l| l.starts_with(field))
            .unwrap_or_else(|| panic!("no {field} in /proc/self/status"));
        let kib: f64 = line
            .split_whitespace()
            .nth(1)
            .and_then(|n| n.parse().ok())
            .unwrap();
        kib / 1024.
    }

    fn report(label: &str) {
        eprintln!(
            "{label:<34} RSS {:7.1} MiB, anon {:7.1} MiB, peak {:7.1} MiB",
            status_mib("VmRSS:"),
            status_mib("RssAnon:"),
            status_mib("VmHWM:")
        );
    }

    /// The real ArcFace pair from `models`, read only, loaded as a face job
    /// loads it; or, without a folder, a pattern of many medium allocations
    /// like the ones tract makes while optimising a model.
    fn face_job(models: Option<&Path>) {
        match models {
            Some(dir) => {
                let read = |file: &str| std::fs::read(dir.join(file)).unwrap();
                let recognizer =
                    crate::face::arcface::Recognizer::load(&read("w600k_r50.f16.onnx"));
                let detector = crate::face::scrfd::Detector::load(&read("det_500m.onnx"), 640, 360);
                let (recognizer, detector) = (recognizer.unwrap(), detector.unwrap());
                report("models loaded");
                drop((recognizer, detector));
            }
            None => {
                // 400 MiB in 64 KiB pieces, with a small piece kept between
                // them so the freed ones can't merge back into the top of
                // the heap on their own.
                let mut kept = Vec::new();
                let mut freed = Vec::new();
                for _ in 0..6400 {
                    freed.push(vec![1u8; 64 << 10]);
                    kept.push(vec![1u8; 64]);
                }
                report("synthetic job allocated");
                drop(freed);
                drop(kept);
            }
        }
    }

    /// Measures what a face job leaves behind, on a worker thread like
    /// spawn_blocking, with and without the trim. Run alone:
    /// `SAURON_TRIM_MODELS=<models folder> cargo test --release
    /// give_back_measure -- --ignored --nocapture` (without the variable
    /// it uses the synthetic pattern).
    #[test]
    #[ignore = "measurement; reads model files and allocates hundreds of MiB"]
    fn give_back_measure() {
        let models = std::env::var_os("SAURON_TRIM_MODELS").map(std::path::PathBuf::from);
        report("start");
        std::thread::spawn(move || {
            face_job(models.as_deref());
            report("job done, nothing trimmed");
            std::thread::sleep(std::time::Duration::from_secs(2));
            report("2 s later, nothing trimmed");
            drop(GiveBack);
            report("after GiveBack");
        })
        .join()
        .unwrap();
        report("worker thread ended");
    }

    #[test]
    fn giving_back_is_safe_to_repeat_while_other_threads_allocate() {
        let busy = std::thread::spawn(|| {
            for n in 0..2000 {
                std::hint::black_box(vec![0u8; 1 + n % 4096]);
            }
        });
        for _ in 0..20 {
            drop(GiveBack);
        }
        busy.join().unwrap();
    }
}
