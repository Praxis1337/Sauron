//! The face models, downloaded once and accepted only if they match the
//! SHA-256 built into Sauron: YuNet and SFace (OpenCV) for profiles made
//! before ArcFace, SCRFD and ArcFace (InsightFace) for new ones. The hashes
//! are part of the signed release, so a changed or tampered download is
//! refused just like a tampered update.
//!
//! Sources, in order: Sauron's own mirror on R2, then the model's origin at a
//! pinned commit. Both are listed in `assets/face-models.tsv`, which the
//! publish workflow also reads to keep the mirror filled.
use super::Engine;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

const LIST: &str = include_str!("../../assets/face-models.tsv");
pub const YUNET_DETECTOR: &str = "face_detection_yunet_2023mar.onnx";
pub const SFACE_RECOGNIZER: &str = "face_recognition_sface_2021dec.onnx";
pub const ARC_DETECTOR: &str = "det_500m.onnx";
pub const ARC_RECOGNIZER: &str = "w600k_r50.onnx";

/// An engine's two ONNX models, already checked against their pinned SHA-256.
pub struct Models {
    pub engine: Engine,
    pub detector: Vec<u8>,
    pub recognizer: Vec<u8>,
}

/// A model kept on disk in a smaller form made from its pinned download:
/// the same weights as 16-bit floats (see [`super::compact`]), turned back
/// into 32-bit ones as it loads. Making it is deterministic, so the small
/// file is pinned too. The download is checked first, then replaced by it.
pub struct Compact {
    pub file: &'static str,
    /// The pinned download it is made from.
    pub from: &'static str,
    sha256: &'static str,
    pub size: u64,
}

/// ArcFace r50: 87 MB on disk instead of 174 MB, same fingerprints (to five
/// decimals, measured on real infrared faces).
pub const COMPACT: [Compact; 1] = [Compact {
    file: "w600k_r50.f16.onnx",
    from: ARC_RECOGNIZER,
    sha256: "b1a249bb446837d3ac22d1e8a1faed8144d43cb3e1f384f2346a3d210fa4f315",
    size: 87_291_076,
}];

fn compact_of(file: &str) -> Option<&'static Compact> {
    COMPACT.iter().find(|c| c.from == file)
}

/// Whether a model is in place, as downloaded or in its compact form.
fn in_place(dir: &Path, spec: &Spec) -> bool {
    let sized = |file: &str, size: u64| fs::metadata(dir.join(file)).is_ok_and(|m| m.len() == size);
    sized(spec.file, spec.size) || compact_of(spec.file).is_some_and(|c| sized(c.file, c.size))
}

/// A model file's bytes, read only if it is a regular file of exactly
/// `size` bytes: never through a link, never waiting on a pipe, and never
/// more than `size` bytes. `None` when its length is wrong (nothing read).
fn read_model(path: &Path, size: u64) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "not a regular file",
        ));
    }
    if meta.len() != size {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
    file.take(size.saturating_add(1)).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 == size).then_some(bytes))
}

/// Whether `bytes` are exactly the pinned file: its size and SHA-256.
fn pinned(bytes: &[u8], size: u64, sha256: &str) -> bool {
    bytes.len() as u64 == size && format!("{:x}", Sha256::digest(bytes)) == sha256
}

fn compact_verified(compact: &Compact, bytes: &[u8]) -> bool {
    pinned(bytes, compact.size, compact.sha256)
}

/// A model's bytes: its compact form if it has one, made (and the
/// download removed) the first time; else the download itself.
fn obtain(
    dir: &Path,
    spec: &Spec,
    compact: Option<&Compact>,
    fetch: impl Fn(&str, &Path, u64) -> Result<(), String>,
) -> Result<Vec<u8>, String> {
    let Some(compact) = compact else {
        return obtain_with(dir, spec, fetch);
    };
    let path = dir.join(compact.file);
    if let Ok(Some(bytes)) = read_model(&path, compact.size) {
        if compact_verified(compact, &bytes) {
            return Ok(bytes);
        }
    }
    let original = obtain_with(dir, spec, fetch)?;
    let small = super::compact::halve(&original)?;
    if !compact_verified(compact, &small) {
        // Can't happen with the pinned download; the original still works.
        return Ok(original);
    }
    let temporary = dir.join(format!(".compact-{}-{}", compact.file, std::process::id()));
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)
        .and_then(|mut f| {
            std::io::Write::write_all(&mut f, &small)?;
            f.sync_all()
        })
        .and_then(|_| fs::rename(&temporary, &path));
    match written {
        Ok(()) => {
            let _ = fs::remove_file(dir.join(spec.file));
        }
        // No room for it: keep using the download as it is.
        Err(_) => {
            let _ = fs::remove_file(&temporary);
        }
    }
    Ok(small)
}

/// The detector and recogniser an engine needs.
pub fn files(engine: Engine) -> [&'static str; 2] {
    match engine {
        Engine::SFace => [YUNET_DETECTOR, SFACE_RECOGNIZER],
        Engine::ArcFace => [ARC_DETECTOR, ARC_RECOGNIZER],
    }
}

fn engine_specs(engine: Engine) -> Vec<Spec> {
    let wanted = files(engine);
    parse(LIST)
        .into_iter()
        .filter(|s| wanted.contains(&s.file))
        .collect()
}

/// One pinned download: Sauron accepts only these exact bytes.
#[derive(Debug, PartialEq, Eq)]
pub struct Spec {
    pub file: &'static str,
    sha256: &'static str,
    pub size: u64,
    origin: &'static str,
    /// Folder on Sauron's mirror (`models` or `tools`).
    folder: &'static str,
}

impl Spec {
    /// Where to look, most preferred first.
    fn sources(&self) -> [String; 2] {
        [
            format!(
                "{}/{}/{}/{}",
                crate::updates::HOST,
                self.folder,
                self.sha256,
                self.file
            ),
            self.origin.to_string(),
        ]
    }
}

fn parse(list: &'static str) -> Vec<Spec> {
    parse_list(list, "models")
}

/// Read a tab-separated download list (file, SHA-256, size, origin) whose
/// files are mirrored under `folder`.
pub(crate) fn parse_list(list: &'static str, folder: &'static str) -> Vec<Spec> {
    list.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let mut f = l.split('\t');
            let spec = Spec {
                file: f.next()?,
                sha256: f.next()?,
                size: f.next()?.parse().ok()?,
                origin: f.next()?,
                folder,
            };
            f.next().is_none().then_some(spec)
        })
        .collect()
}

fn spec(file: &str) -> Result<Spec, String> {
    parse(LIST)
        .into_iter()
        .find(|s| s.file == file)
        .ok_or_else(|| format!("No checksum is known for {file}."))
}

/// Megabytes still to download for `engine` (0 when its models are in place).
pub fn missing_mb(dir: &Path, engine: Engine) -> u64 {
    engine_specs(engine)
        .iter()
        .filter(|s| !in_place(dir, s))
        .map(|s| s.size.div_ceil(1 << 20))
        .sum()
}

/// Bytes of the models in place so far, and in all. A model being
/// downloaded counts with what has arrived, so this can drive a progress bar
/// while another thread downloads.
pub fn progress(dir: &Path, engine: Engine) -> (u64, u64) {
    let specs = engine_specs(engine);
    let total = specs.iter().map(|s| s.size).sum();
    let done = specs
        .iter()
        .map(|s| {
            if in_place(dir, s) {
                s.size
            } else {
                partial(dir, s.file).min(s.size)
            }
        })
        .sum::<u64>();
    (done.min(total), total)
}

/// The start of the name of a download in progress for `file`.
fn partial_prefix(file: &str) -> String {
    format!(".download-{file}-")
}

/// Size of the largest download in progress for `file`.
fn partial(dir: &Path, file: &str) -> u64 {
    let prefix = partial_prefix(file);
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .max()
        .unwrap_or(0)
}

fn verified(spec: &Spec, bytes: &[u8]) -> bool {
    pinned(bytes, spec.size, spec.sha256)
}

/// Download `url` into the private file `out` with curl (HTTPS only). If
/// `out` already holds the start of the file (an earlier download that was
/// cut off), only the rest is fetched and added to it.
pub(crate) fn curl(url: &str, out: &Path, limit: u64) -> Result<(), String> {
    curl_until(url, out, limit, &|| false)
}

/// curl's options for a download of at most `limit` bytes, `have` of them
/// already there. A server that sends less than 1 KB a second for 30
/// seconds has stalled: the download fails then, rather than wait out the
/// 10-minute limit.
fn curl_args(limit: u64, have: u64) -> Vec<String> {
    let mut args: Vec<String> = [
        "--disable",
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--connect-timeout",
        "15",
        "--speed-limit",
        "1024",
        "--speed-time",
        "30",
        "--max-time",
        "600",
        "--max-filesize",
    ]
    .map(String::from)
    .into();
    args.push(limit.to_string());
    if have > 0 {
        args.extend(["--continue-at".into(), have.to_string()]);
    }
    args
}

/// [`curl`], stopped as soon as `stop` says so.
fn curl_until(
    url: &str,
    out: &Path,
    limit: u64,
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<(), String> {
    // Never through a link, and only a file of ours: the partial file's
    // name is fixed, so it mustn't be something placed there instead.
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(out)
        .map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    // SAFETY: geteuid has no preconditions.
    if !meta.is_file() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
        return Err("The partial download isn't a private file of yours.".into());
    }
    let have = meta.len();
    if have >= limit {
        return Ok(());
    }
    let mut command = crate::tools::command("curl");
    command.args(curl_args(limit, have));
    crate::tools::download_capped_until(command.arg(url), &mut file, limit - have, stop)
}

/// Said when [`cancel`] stopped a download.
pub const CANCELLED: &str = crate::tools::DOWNLOAD_STOPPED;

/// Goes up each time [`cancel`] is called; a download started before stops.
static CANCELS: AtomicU64 = AtomicU64::new(0);

/// Stop the face model downloads running now. What has arrived is kept, so
/// the next try carries on from there.
pub fn cancel() {
    CANCELS.fetch_add(1, Ordering::SeqCst);
}

/// What a fetch left in `temporary`; a wrong length reads as nothing, so it
/// fails its checksum like any other wrong download.
fn read_download(temporary: &Path, size: u64) -> Result<Vec<u8>, String> {
    read_model(temporary, size)
        .map(Option::unwrap_or_default)
        .map_err(|e| e.to_string())
}

/// Read a pinned file from `dir`, or fetch it from the first source that
/// serves exactly the right bytes.
pub(crate) fn obtain_with(
    dir: &Path,
    spec: &Spec,
    fetch: impl Fn(&str, &Path, u64) -> Result<(), String>,
) -> Result<Vec<u8>, String> {
    let path = dir.join(spec.file);
    if let Ok(Some(bytes)) = read_model(&path, spec.size) {
        if verified(spec, &bytes) {
            return Ok(bytes);
        }
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    // Kept when a download is cut off, so the next try carries on from it.
    let temporary = dir.join(format!("{}partial", partial_prefix(spec.file)));
    let mut problem = String::new();
    for url in spec.sources() {
        let resuming = fs::metadata(&temporary).is_ok_and(|m| m.len() > 0);
        let mut fetched =
            fetch(&url, &temporary, spec.size).and_then(|_| read_download(&temporary, spec.size));
        // Cancelled: no other source is tried, and what arrived stays.
        if fetched.as_ref().is_err_and(|e| e == CANCELLED) {
            return Err(CANCELLED.into());
        }
        // What was there didn't fit, or this server can't carry on from it:
        // start over. Any other failure (say the mirror lacks the file)
        // keeps it for the next source.
        let start_over = match &fetched {
            Ok(bytes) => !verified(spec, bytes),
            // The server can't carry on from what's there (it refused the
            // range, or sent the whole file again, which overflowed it).
            Err(e) => {
                let e = e.to_lowercase();
                ["resume", "range", "416", "offset", "larger than"]
                    .iter()
                    .any(|w| e.contains(w))
            }
        };
        if resuming && start_over {
            let _ = fs::remove_file(&temporary);
            fetched = fetch(&url, &temporary, spec.size)
                .and_then(|_| read_download(&temporary, spec.size));
        }
        match fetched {
            Ok(bytes) if verified(spec, &bytes) => {
                let synced = fs::File::open(&temporary).and_then(|f| f.sync_all());
                let placed = synced.and_then(|_| fs::rename(&temporary, &path));
                if let Err(e) = placed {
                    let _ = fs::remove_file(&temporary);
                    return Err(e.to_string());
                }
                return Ok(bytes);
            }
            Ok(_) => {
                let _ = fs::remove_file(&temporary);
                problem = format!(
                    "The downloaded {} did not match its checksum and was discarded.",
                    spec.file
                )
            }
            Err(e) if problem.is_empty() => {
                problem = format!("Could not download {}: {e}", spec.file)
            }
            Err(_) => (),
        }
    }
    // A download cut off part way stays for next time; nothing else does.
    if fs::metadata(&temporary).is_ok_and(|m| m.len() == 0 || m.len() >= spec.size) {
        let _ = fs::remove_file(&temporary);
    }
    Err(problem)
}

/// An engine's two models, verified, from `dir` (usually
/// `<face folder>/models`), downloading what is missing. A download stops
/// with [`CANCELLED`] once [`cancel`] is called.
pub fn load(dir: &Path, engine: Engine) -> Result<Models, String> {
    let started = CANCELS.load(Ordering::SeqCst);
    let stop = move || CANCELS.load(Ordering::SeqCst) != started;
    let fetch = |url: &str, out: &Path, limit: u64| curl_until(url, out, limit, &stop);
    let [detector, recognizer] = files(engine);
    Ok(Models {
        engine,
        detector: obtain(dir, &spec(detector)?, compact_of(detector), fetch)?,
        recognizer: obtain(dir, &spec(recognizer)?, compact_of(recognizer), fetch)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const HELLO_SHA: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    fn hello() -> Spec {
        Spec {
            file: "m.onnx",
            sha256: HELLO_SHA,
            size: 5,
            origin: "https://example.invalid/origin/m.onnx",
            folder: "models",
        }
    }

    fn temp(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("bc-models-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_shared_list_names_every_model_with_mirror_first() {
        let specs = parse(LIST);
        assert_eq!(specs.len(), 4);
        for engine in [Engine::SFace, Engine::ArcFace] {
            assert_eq!(engine_specs(engine).len(), 2, "{engine:?}");
        }
        let r50 = spec(ARC_RECOGNIZER).unwrap();
        assert_eq!(r50.size, 174_383_860);
        assert!(r50.origin.starts_with(
            "https://huggingface.co/immich-app/buffalo_l/resolve/d09715916a0778919a770c343533641e250b8699/"
        ));
        let d = spec(YUNET_DETECTOR).unwrap();
        assert_eq!((d.size, d.sha256.len()), (232_589, 64));
        let r = spec(SFACE_RECOGNIZER).unwrap();
        assert_eq!(r.size, 38_696_353);
        let [mirror, origin] = r.sources();
        assert_eq!(
            mirror,
            format!(
                "{}/models/{}/{}",
                crate::updates::HOST,
                r.sha256,
                SFACE_RECOGNIZER
            )
        );
        assert!(origin
            .starts_with("https://media.githubusercontent.com/media/opencv/opencv_zoo/48b10fa5"));
    }

    #[test]
    fn progress_counts_finished_models_and_downloads_in_progress() {
        let dir = temp("progress");
        let (done, total) = progress(&dir, Engine::SFace);
        assert_eq!(done, 0);
        assert_eq!(total, 232_589 + 38_696_353);
        fs::create_dir_all(&dir).unwrap();
        // The small model is in place; the large one is a third downloaded.
        fs::File::create(dir.join(YUNET_DETECTOR))
            .unwrap()
            .set_len(232_589)
            .unwrap();
        fs::File::create(dir.join(format!(".download-{SFACE_RECOGNIZER}-77")))
            .unwrap()
            .set_len(12_000_000)
            .unwrap();
        assert_eq!(progress(&dir, Engine::SFace), (232_589 + 12_000_000, total));
        // A model of the wrong size doesn't count as finished.
        fs::File::create(dir.join(SFACE_RECOGNIZER))
            .unwrap()
            .set_len(5)
            .unwrap();
        assert_eq!(progress(&dir, Engine::SFace).0, 232_589 + 12_000_000);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_model_must_match_both_size_and_hash() {
        assert!(verified(&hello(), b"hello"));
        assert!(!verified(&hello(), b"hellO"));
        assert!(!verified(&hello(), b"hello!"));
    }

    #[test]
    fn a_correct_local_copy_is_used_without_downloading() {
        let dir = temp("local");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("m.onnx"), b"hello").unwrap();
        let never = |_: &str, _: &Path, _: u64| -> Result<(), String> { panic!("downloaded") };
        assert_eq!(obtain_with(&dir, &hello(), never).unwrap(), b"hello");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn falls_back_when_the_mirror_is_missing_or_wrong() {
        for mirror_serves in [None, Some(&b"tampered"[..])] {
            let dir = temp("fallback");
            let tried = RefCell::new(Vec::new());
            let fetch = |url: &str, out: &Path, _: u64| {
                tried.borrow_mut().push(url.to_string());
                if url.contains("/models/") {
                    match mirror_serves {
                        None => Err("404".to_string()),
                        Some(bytes) => fs::write(out, bytes).map_err(|e| e.to_string()),
                    }
                } else {
                    fs::write(out, b"hello").map_err(|e| e.to_string())
                }
            };
            assert_eq!(obtain_with(&dir, &hello(), fetch).unwrap(), b"hello");
            assert_eq!(tried.borrow().len(), 2, "mirror first, then origin");
            assert_eq!(fs::read(dir.join("m.onnx")).unwrap(), b"hello");
            assert_eq!(
                fs::read_dir(&dir).unwrap().count(),
                1,
                "no temporary files left"
            );
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_cut_off_download_carries_on_next_time() {
        let dir = temp("resume");
        // Every source gets cut off after the first three bytes ("hel").
        let cut = |_: &str, out: &Path, _: u64| {
            let mut f = OpenOptions::new()
                .append(true)
                .create(true)
                .open(out)
                .unwrap();
            let have = f.metadata().unwrap().len() as usize;
            std::io::Write::write_all(&mut f, &b"hello"[have.min(3)..3]).unwrap();
            Err("connection reset".to_string())
        };
        assert!(obtain_with(&dir, &hello(), cut).is_err());
        let cut_off = dir.join(".download-m.onnx-partial");
        assert_eq!(fs::read(&cut_off).unwrap(), b"hel");
        assert_eq!(partial(&dir, "m.onnx"), 3);
        // Next time only the rest is fetched, onto what is there.
        let rest = RefCell::new(Vec::new());
        let resume = |_: &str, out: &Path, _: u64| {
            rest.borrow_mut().push(fs::read(out).unwrap());
            let mut f = OpenOptions::new().append(true).open(out).unwrap();
            std::io::Write::write_all(&mut f, b"lo").map_err(|e| e.to_string())
        };
        assert_eq!(obtain_with(&dir, &hello(), resume).unwrap(), b"hello");
        assert_eq!(rest.borrow()[0], b"hel");
        assert!(!cut_off.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_missing_mirror_keeps_the_cut_off_download_for_the_origin() {
        let dir = temp("resume-origin");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(".download-m.onnx-partial"), b"hel").unwrap();
        let fetch = |url: &str, out: &Path, _: u64| {
            if url.contains("/models/") {
                return Err("The requested URL returned error: 404".to_string());
            }
            assert_eq!(fs::read(out).unwrap(), b"hel", "kept for the origin");
            let mut f = OpenOptions::new().append(true).open(out).unwrap();
            std::io::Write::write_all(&mut f, b"lo").map_err(|e| e.to_string())
        };
        assert_eq!(obtain_with(&dir, &hello(), fetch).unwrap(), b"hello");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_bad_partial_download_starts_over() {
        let dir = temp("restart");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(".download-m.onnx-partial"), b"xx").unwrap();
        // Appending to "xx" gives the wrong bytes; from scratch they're right.
        let fetch = |_: &str, out: &Path, _: u64| {
            let mut f = OpenOptions::new()
                .append(true)
                .create(true)
                .open(out)
                .unwrap();
            let have = f.metadata().unwrap().len() as usize;
            std::io::Write::write_all(&mut f, &b"hello"[have.min(5)..]).map_err(|e| e.to_string())
        };
        assert_eq!(obtain_with(&dir, &hello(), fetch).unwrap(), b"hello");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_mirror_is_enough_when_it_is_right() {
        let dir = temp("mirror");
        let tried = RefCell::new(0);
        let fetch = |_: &str, out: &Path, _: u64| {
            *tried.borrow_mut() += 1;
            fs::write(out, b"hello").map_err(|e| e.to_string())
        };
        obtain_with(&dir, &hello(), fetch).unwrap();
        assert_eq!(*tried.borrow(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_cancelled_download_tries_nothing_else_and_keeps_what_arrived() {
        let dir = temp("cancel");
        let tried = RefCell::new(0);
        let fetch = |_: &str, out: &Path, _: u64| {
            *tried.borrow_mut() += 1;
            fs::write(out, b"hel").unwrap();
            Err(CANCELLED.to_string())
        };
        assert_eq!(obtain_with(&dir, &hello(), fetch).unwrap_err(), CANCELLED);
        assert_eq!(*tried.borrow(), 1, "the origin isn't tried after a cancel");
        assert_eq!(
            fs::read(dir.join(".download-m.onnx-partial")).unwrap(),
            b"hel"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stalled_downloads_fail_after_half_a_minute() {
        let args = curl_args(100, 0);
        let after = |flag: &str| {
            let at = args.iter().position(|a| a == flag).unwrap();
            args[at + 1].clone()
        };
        assert_eq!(after("--speed-limit"), "1024");
        assert_eq!(after("--speed-time"), "30");
        assert_eq!(after("--max-filesize"), "100");
        assert!(!args.iter().any(|a| a == "--continue-at"));
        assert_eq!(curl_args(100, 40).last().unwrap(), "40");
    }

    #[test]
    fn cancelling_stops_downloads_already_running() {
        let started = CANCELS.load(Ordering::SeqCst);
        let stop = || CANCELS.load(Ordering::SeqCst) != started;
        assert!(!stop());
        cancel();
        assert!(stop());
        // Already cancelled: curl isn't even started, and the file is ours.
        let dir = temp("cancel-curl");
        fs::create_dir_all(&dir).unwrap();
        let out = dir.join("partial");
        let e = curl_until("https://example.invalid/m.onnx", &out, 5, &stop).unwrap_err();
        assert_eq!(e, CANCELLED);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn nothing_is_kept_when_every_source_fails() {
        let dir = temp("fail");
        let wrong =
            |_: &str, out: &Path, _: u64| fs::write(out, b"nope!").map_err(|e| e.to_string());
        let e = obtain_with(&dir, &hello(), wrong).unwrap_err();
        assert!(e.contains("checksum"), "{e}");
        let offline = |_: &str, _: &Path, _: u64| Err("Could not resolve host".to_string());
        let e = obtain_with(&dir, &hello(), offline).unwrap_err();
        assert!(e.contains("Could not resolve host"), "{e}");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_model_is_kept_compact_once_its_download_checks_out() {
        use prost::Message;
        use tract_onnx::pb::{tensor_proto::DataType, GraphProto, ModelProto, TensorProto};
        let weights: Vec<f32> = (0..2048).map(|i| i as f32 / 300.).collect();
        let model = ModelProto {
            graph: Some(GraphProto {
                initializer: vec![TensorProto {
                    name: "w".into(),
                    dims: vec![2048],
                    data_type: DataType::Float as i32,
                    float_data: weights,
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        }
        .encode_to_vec();
        let small = crate::face::compact::halve(&model).unwrap();
        let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
        let spec = Spec {
            file: "m.onnx",
            sha256: leak(format!("{:x}", Sha256::digest(&model))),
            size: model.len() as u64,
            origin: "https://example.invalid/m.onnx",
            folder: "models",
        };
        let compact = Compact {
            file: "m.f16.onnx",
            from: "m.onnx",
            sha256: leak(format!("{:x}", Sha256::digest(&small))),
            size: small.len() as u64,
        };
        let dir = temp("compact");
        let serve = |_: &str, out: &Path, _: u64| fs::write(out, &model).map_err(|e| e.to_string());
        assert_eq!(obtain(&dir, &spec, Some(&compact), serve).unwrap(), small);
        // Only the compact file is kept, and it counts as the model.
        let names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["m.f16.onnx".to_string()]);
        let never = |_: &str, _: &Path, _: u64| -> Result<(), String> { panic!("downloaded") };
        assert_eq!(obtain(&dir, &spec, Some(&compact), never).unwrap(), small);
        // A damaged compact file is made again from a fresh download.
        fs::write(dir.join("m.f16.onnx"), b"damaged").unwrap();
        assert_eq!(obtain(&dir, &spec, Some(&compact), serve).unwrap(), small);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_arcface_recogniser_counts_as_in_place_when_compact() {
        let dir = temp("compact-place");
        fs::create_dir_all(&dir).unwrap();
        let r50 = spec(ARC_RECOGNIZER).unwrap();
        assert!(!in_place(&dir, &r50));
        fs::File::create(dir.join(COMPACT[0].file))
            .unwrap()
            .set_len(COMPACT[0].size)
            .unwrap();
        assert!(in_place(&dir, &r50));
        assert_eq!(missing_mb(&dir, Engine::ArcFace), 3);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn model_files_are_checked_on_the_open_file_before_reading() {
        use std::os::unix::ffi::OsStrExt;
        let dir = temp("special");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.onnx");
        // A pipe in the model's place is refused at once, never waited on.
        let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert!(read_model(&path, 5).is_err());
        let serve =
            |_: &str, out: &Path, _: u64| fs::write(out, b"hello").map_err(|e| e.to_string());
        assert_eq!(obtain_with(&dir, &hello(), serve).unwrap(), b"hello");
        // The wrong length is not read at all; a link is never followed.
        fs::write(&path, b"hello, world").unwrap();
        assert_eq!(read_model(&path, 5).unwrap(), None);
        let link = dir.join("link.onnx");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(read_model(&link, 12).is_err());
        assert_eq!(read_model(&path, 12).unwrap().unwrap(), b"hello, world");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reports_what_is_left_to_download() {
        let dir = temp("mb");
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(missing_mb(&dir, Engine::SFace), 1 + 37);
        assert_eq!(missing_mb(&dir, Engine::ArcFace), 3 + 167);
        fs::remove_dir_all(&dir).unwrap();
    }
}
