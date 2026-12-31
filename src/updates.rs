use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::Read,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
/// Sauron's public download host (Cloudflare R2): updates, and mirrored face
/// models and gocryptfs (with SHA-256-verified fallback to upstream origins).
pub const HOST: &str = "https://pub-1f3576770af447e9a331ae414103bab0.r2.dev";
/// The release download and the program inside it.
///
/// Sauron updates from R2: `channels/stable.txt` (built from `main`) or
/// `channels/dev.txt` (built from `dev`) holds `<build> <commit> <version>`,
/// naming the newest build, whose folder `builds/<commit>/` holds the archive
/// and the signed `RELEASE.v4` / `META.v1` records. Every download is verified
/// against the baked-in Ed25519 public key and SHA-256 before anything is shown
/// or run.
///
/// CI also publishes every build to GitHub Releases in a layout ready for a
/// later switch: `channel-<name>` holds `<name>.txt` and the signed records,
/// and `build-<build>` the archive. The app does not read it yet.
const ARCHIVE: &str = "sauron-linux-x86_64.tar.gz";
const MEMBER: &str = "sauron";
type Result<T> = std::result::Result<T, String>;
/// Which stream of releases a copy of Sauron follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    /// Releases built from `main`.
    Stable,
    /// Builds of the `dev` branch, for testers: newer, and less tested.
    Dev,
}

impl Channel {
    pub fn name(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Dev => "dev",
        }
    }
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "stable" => Some(Channel::Stable),
            "dev" => Some(Channel::Dev),
            _ => None,
        }
    }
}

/// The channel this program was built for: dev builds come from the `dev`
/// branch; released builds from `main` and local builds count as stable.
pub fn built_channel() -> Channel {
    match option_env!("SAURON_CHANNEL") {
        Some("dev") => Channel::Dev,
        _ => Channel::Stable,
    }
}

#[derive(Clone, Debug)]
pub struct Release {
    /// The channel this release was found on, and must be signed for.
    pub channel: Channel,
    pub build: u64,
    pub commit: String,
    pub version: String,
    /// What changed in this release, one entry per line. Empty when no notes
    /// were published with the release.
    pub notes: Vec<String>,
    /// Optional release banner image bytes (PNG, JPEG, or WebP), verified
    /// against the signed `META.v1` record.
    pub banner: Option<Vec<u8>>,
}
/// The version people see. The build number stays internal: it only orders
/// releases. Dev builds are stamped with their own, e.g. `0.6.7-dev.42`.
pub fn installed() -> &'static str {
    option_env!("SAURON_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
}
fn parse(text: &str, channel: Channel) -> Result<Release> {
    let fields: Vec<_> = text.split_whitespace().collect();
    if fields.len() != 3
        || fields[1].len() != 40
        || !fields[1].bytes().all(|b| b.is_ascii_hexdigit())
        || fields[2].len() > 64
        || !fields[2]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b))
    {
        return Err("Invalid release metadata".into());
    }
    Ok(Release {
        channel,
        build: fields[0].parse().map_err(|_| "Invalid build number")?,
        commit: fields[1].into(),
        version: fields[2].into(),
        notes: Vec::new(),
        banner: None,
    })
}
fn channel_url(channel: Channel) -> String {
    format!("{HOST}/channels/{}.txt", channel.name())
}

/// The R2 folder holding one build's archive and signed records.
fn build_base(release: &Release) -> String {
    format!("{HOST}/builds/{}", release.commit)
}

fn fetch(url: &str, output: File, limit: u64) -> Result<()> {
    fetch_with(&[], url, output, limit, &|| false)
}

/// [`fetch`] with more of curl's options, calling `look` ten times a second
/// meanwhile.
fn fetch_with(
    more: &[&std::ffi::OsStr],
    url: &str,
    mut output: File,
    limit: u64,
    look: &(dyn Fn() -> bool + Sync),
) -> Result<()> {
    crate::tools::download_capped_until(
        crate::tools::command("curl")
            .args([
                "--disable",
                "--fail",
                "--location",
                "--max-redirs",
                "5",
                "--silent",
                "--show-error",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--connect-timeout",
                "15",
                "--max-time",
                "180",
                "--max-filesize",
            ])
            .arg(limit.to_string())
            .args(more)
            .arg(url),
        &mut output,
        limit,
        look,
    )
    .map_err(|e| format!("Download failed: {e}"))
}
struct Work(PathBuf);
/// The work folders in use now, for [`clean_up`].
static WORKING: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
fn working() -> std::sync::MutexGuard<'static, Vec<PathBuf>> {
    WORKING.lock().unwrap_or_else(|e| e.into_inner())
}
impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
        working().retain(|path| *path != self.0);
    }
}
fn work(parent: &Path) -> Result<Work> {
    sweep(
        parent,
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0),
    );
    let path = parent.join(format!(
        ".sg-update-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&path)
        .map_err(|e| e.to_string())?;
    working().push(path.clone());
    Ok(Work(path))
}

/// Remove a work folder the installing thread may still write to: again,
/// when a file came in between. Gone, that thread can write no more.
fn remove_work(path: &Path) {
    for _ in 0..5 {
        if fs::remove_dir_all(path).is_ok() || !path.exists() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Remove the work folders of updates that never got to clean up (Sauron was
/// killed, or turned off meanwhile): those over a day old at `now`.
fn sweep(parent: &Path, now: i64) {
    const DAY: i64 = 24 * 60 * 60 * 1_000_000_000;
    let own = std::process::id();
    for entry in fs::read_dir(parent).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let left = name
            .to_str()
            .and_then(|n| n.strip_prefix(".sg-update-")?.split_once('-'))
            .and_then(|(pid, at)| Some((pid.parse::<u32>().ok()?, at.parse::<i64>().ok()?)))
            .is_some_and(|(pid, at)| pid != own && now.saturating_sub(at) > DAY);
        if left && entry.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}
fn file(path: &Path) -> Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| e.to_string())
}
/// Whether this is a released build (stamped by CI), not a local one. Only
/// released builds update themselves and add themselves to the desktop
/// (app list, favourites, start at login).
pub fn is_released() -> bool {
    released_build().is_ok()
}

/// Build number stamped by CI. Local builds have none and never self-update.
fn released_build() -> Result<u64> {
    option_env!("SAURON_BUILD")
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or_else(|| {
            "This is a local build. Updates are available for released builds only.".into()
        })
}
/// Hex Ed25519 public key that release signatures must verify against. CI bakes
/// it into every release build; local builds have none and never self-update.
const UPDATE_KEY: Option<&str> = option_env!("SAURON_UPDATE_KEY");
const RECORD: &str = "RELEASE.v4";
const SIGNATURE: &str = "RELEASE.v4.sig";
const META_RECORD: &str = "META.v1";
const META_SIGNATURE: &str = "META.v1.sig";
const MAX_NOTES_BYTES: u64 = 16 * 1024;
const MAX_BANNER_BYTES: u64 = 1024 * 1024;
const MAX_NOTE_LINES: usize = 64;

/// The signed description of one build. Signing the build number as well as the
/// archive hash stops an attacker from offering an older signed build as new,
/// and signing the channel stops a dev build being passed off as stable.
#[derive(Debug, PartialEq, Eq)]
struct Signed {
    channel: Channel,
    build: u64,
    commit: String,
    version: String,
    sha256: String,
}

fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let text = text.trim();
    if text.len() != N * 2 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0; N];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn verify_signature(key: &str, message: &[u8], signature: &str) -> Result<()> {
    use ed25519_dalek::{Signature, VerifyingKey};
    let key = unhex::<32>(key)
        .and_then(|k| VerifyingKey::from_bytes(&k).ok())
        .ok_or("This build's update signing key is invalid.")?;
    let signature = unhex::<64>(signature)
        .map(|s| Signature::from_bytes(&s))
        .ok_or("The release signature is malformed. Update refused.")?;
    key.verify_strict(message, &signature)
        .map_err(|_| "The release signature does not match. Update refused.".into())
}

fn parse_signed(text: &str) -> Result<Signed> {
    let invalid = || "Invalid signed release record".to_string();
    let lines: Vec<_> = text.lines().collect();
    let [format, channel, build, commit, version, hash] = lines[..] else {
        return Err(invalid());
    };
    let field = |line: &'_ str, key: &str| {
        line.strip_prefix(key)
            .and_then(|v| v.strip_prefix(' '))
            .map(str::to_owned)
    };
    let (build, commit, version) = (
        field(build, "build"),
        field(commit, "commit"),
        field(version, "version"),
    );
    let (Some(build), Some(commit), Some(version)) = (build, commit, version) else {
        return Err(invalid());
    };
    let channel = field(channel, "channel")
        .as_deref()
        .and_then(Channel::parse)
        .ok_or_else(invalid)?;
    let release = parse(&format!("{build} {commit} {version}"), channel)?;
    let mut digest = hash.split(' ');
    let (Some("sha256"), Some(sha256), Some(name), None) =
        (digest.next(), digest.next(), digest.next(), digest.next())
    else {
        return Err(invalid());
    };
    if format != "sauron-release 4" || name != ARCHIVE || unhex::<32>(sha256).is_none() {
        return Err(invalid());
    }
    Ok(Signed {
        channel,
        build: release.build,
        commit: release.commit,
        version: release.version,
        sha256: sha256.to_ascii_lowercase(),
    })
}

/// Why a release's signed record couldn't be had: it isn't signed only when
/// the server says there's no such file, not when the connection is lost.
fn unsigned(error: String) -> String {
    if error.contains("error: 404") {
        format!("This release is not signed, so it cannot be installed. {error}")
    } else {
        error
    }
}

/// Fetch and verify the signed record for the release the channel points at.
fn signed_release(
    key: &str,
    release: &Release,
    temp: &Work,
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<Signed> {
    let fetch = |url: &str, output, limit| fetch_with(&[], url, output, limit, stop);
    let base = build_base(release);
    let (record, signature) = (temp.0.join(RECORD), temp.0.join(SIGNATURE));
    fetch(&format!("{base}/{RECORD}"), file(&record)?, 4096).map_err(unsigned)?;
    fetch(&format!("{base}/{SIGNATURE}"), file(&signature)?, 4096).map_err(unsigned)?;
    let message = fs::read(&record).map_err(|e| e.to_string())?;
    verify_signature(
        key,
        &message,
        &fs::read_to_string(&signature).map_err(|e| e.to_string())?,
    )?;
    let signed =
        parse_signed(std::str::from_utf8(&message).map_err(|_| "Invalid signed release record")?)?;
    matches_channel(&signed, release)?;
    Ok(signed)
}

fn matches_channel(signed: &Signed, release: &Release) -> Result<()> {
    if signed.channel != release.channel
        || signed.build != release.build
        || signed.commit != release.commit
        || signed.version != release.version
    {
        return Err("The signed release does not match the update channel. Update refused.".into());
    }
    Ok(())
}

fn update_key() -> Result<&'static str> {
    UPDATE_KEY.ok_or_else(|| {
        "This build has no update signing key. Download new releases manually.".into()
    })
}

/// Optional signed metadata for a release: release notes and a hero banner.
/// Signed separately from the release record so older updaters keep working.
#[derive(Debug, PartialEq, Eq)]
struct SignedMeta {
    build: u64,
    commit: String,
    notes_sha256: Option<String>,
    banner: Option<(String, String)>,
}

fn parse_meta(text: &str) -> Result<SignedMeta> {
    let invalid = || "Invalid signed release metadata".to_string();
    let mut lines = text.lines();
    // `beaucold-meta 1` is the same format under its pre-rename name.
    if !matches!(lines.next(), Some("sauron-meta 1" | "beaucold-meta 1")) {
        return Err(invalid());
    }
    let build = lines
        .next()
        .and_then(|l| l.strip_prefix("build "))
        .and_then(|v| v.parse::<u64>().ok())
        .ok_or_else(invalid)?;
    let commit = lines
        .next()
        .and_then(|l| l.strip_prefix("commit "))
        .filter(|c| c.len() == 40 && c.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(invalid)?
        .to_owned();
    let mut notes_sha256 = None;
    let mut banner = None;
    for line in lines {
        let mut parts = line.split(' ');
        let (Some(kind), Some(hash), Some(name), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(invalid());
        };
        if unhex::<32>(hash).is_none() {
            return Err(invalid());
        }
        let hash = hash.to_ascii_lowercase();
        match kind {
            "notes" if notes_sha256.is_none() && name == "notes.txt" => {
                notes_sha256 = Some(hash);
            }
            "banner"
                if banner.is_none()
                    && matches!(name, "banner.png" | "banner.jpg" | "banner.webp") =>
            {
                banner = Some((hash, name.to_owned()));
            }
            _ => return Err(invalid()),
        }
    }
    Ok(SignedMeta {
        build,
        commit,
        notes_sha256,
        banner,
    })
}

fn clean_note(line: &str) -> String {
    line.chars().filter(|c| !c.is_control()).collect()
}

/// Clean release-note lines: skip blanks and `#` comments, drop leading bullet
/// markers and control characters, and cap the list length.
pub fn parse_notes(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            line.strip_prefix("- ")
                .or_else(|| line.strip_prefix("* "))
                .or_else(|| line.strip_prefix("• "))
                .unwrap_or(line)
                .trim()
        })
        .map(clean_note)
        .filter(|line| !line.is_empty())
        .take(MAX_NOTE_LINES)
        .collect()
}

/// Best-effort fetch of signed release notes and banner. Missing or invalid
/// metadata never blocks a verified update, and unsigned content is ignored.
fn fetch_meta(key: &str, release: &mut Release, temp: &Work) {
    let base = build_base(release);
    let (record, signature) = (temp.0.join(META_RECORD), temp.0.join(META_SIGNATURE));
    let Ok(record_file) = file(&record) else {
        return;
    };
    let Ok(sig_file) = file(&signature) else {
        return;
    };
    if fetch(&format!("{base}/{META_RECORD}"), record_file, 4096).is_err()
        || fetch(&format!("{base}/{META_SIGNATURE}"), sig_file, 4096).is_err()
    {
        return;
    }
    let Ok(message) = fs::read(&record) else {
        return;
    };
    let Ok(sig_text) = fs::read_to_string(&signature) else {
        return;
    };
    if verify_signature(key, &message, &sig_text).is_err() {
        return;
    }
    let Ok(text) = std::str::from_utf8(&message) else {
        return;
    };
    let Ok(meta) = parse_meta(text) else {
        return;
    };
    if meta.build != release.build || meta.commit != release.commit {
        return;
    }
    if let Some(expected) = meta.notes_sha256 {
        let notes_path = temp.0.join("notes.txt");
        if let Ok(out) = file(&notes_path) {
            let url = format!("{base}/notes.txt");
            if fetch(&url, out, MAX_NOTES_BYTES).is_ok()
                && sha256_file(&notes_path).ok().as_deref() == Some(expected.as_str())
            {
                if let Ok(raw) = fs::read_to_string(&notes_path) {
                    release.notes = parse_notes(&raw);
                }
            }
        }
    }
    if let Some((expected, name)) = meta.banner {
        let banner_path = temp.0.join(&name);
        if let Ok(out) = file(&banner_path) {
            let url = format!("{base}/{name}");
            if fetch(&url, out, MAX_BANNER_BYTES).is_ok()
                && sha256_file(&banner_path).ok().as_deref() == Some(expected.as_str())
            {
                if let Ok(bytes) = fs::read(&banner_path) {
                    release.banner = Some(bytes);
                }
            }
        }
    }
}

/// Offer the selected channel only when its build number exceeds the installed one.
pub fn check(channel: Channel) -> Result<Option<Release>> {
    if std::env::consts::ARCH != "x86_64" {
        return Err("Updates currently support Linux x86_64.".into());
    }
    let current = released_build()?;
    let key = update_key()?;
    let temp = work(&std::env::temp_dir())?;
    let path = temp.0.join("channel");
    fetch(&channel_url(channel), file(&path)?, 4096)?;
    let mut release = parse(
        &fs::read_to_string(path).map_err(|e| e.to_string())?,
        channel,
    )?;
    if !offered(release.build, current) {
        return Ok(None);
    }
    // Only offer releases whose signature checks out.
    signed_release(key, &release, &temp, &|| false)?;
    fetch_meta(key, &mut release, &temp);
    Ok(Some(release))
}

fn offered(latest: u64, current: u64) -> bool {
    latest > current
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut source = File::open(path).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let size = source.read(&mut buffer).map_err(|e| e.to_string())?;
        if size == 0 {
            break;
        }
        hash.update(&buffer[..size]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

/// The size a server gave in the headers curl saved: the last one, after any
/// redirects.
fn size_said(headers: &str) -> Option<u64> {
    headers.lines().rev().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if !name.eq_ignore_ascii_case("content-length") {
            return None;
        }
        value.trim().parse().ok().filter(|&size| size > 0)
    })
}

/// The archive may take an hour on a slow network, as long as it keeps
/// coming (these replace the shorter limit of the small records).
const ARCHIVE_WAITS: [&str; 6] = [
    "--max-time",
    "3600",
    "--speed-limit",
    "1024",
    "--speed-time",
    "30",
];

/// Download `release` and check it. `got` hears how many bytes are here, and
/// of how many when the server says; `stop` ends it.
fn verified_archive(
    release: &Release,
    temp: &Work,
    got: &(dyn Fn(u64, Option<u64>) + Sync),
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<PathBuf> {
    let signed = signed_release(update_key()?, release, temp, stop)?;
    let archive = temp.0.join(ARCHIVE);
    let headers = temp.0.join("headers");
    let look = || {
        let here = fs::metadata(&archive).map_or(0, |m| m.len());
        if here > 0 {
            let said = fs::read_to_string(&headers).unwrap_or_default();
            got(here, size_said(&said).filter(|&all| all >= here));
        }
        stop()
    };
    let mut more: Vec<&std::ffi::OsStr> = ARCHIVE_WAITS.iter().map(|a| a.as_ref()).collect();
    more.push("--dump-header".as_ref());
    more.push(headers.as_os_str());
    fetch_with(
        &more,
        &format!("{}/{ARCHIVE}", build_base(release)),
        file(&archive)?,
        268435456,
        &look,
    )?;
    if sha256_file(&archive)? != signed.sha256 {
        return Err("Checksum mismatch. Download discarded.".into());
    }
    Ok(archive)
}

fn unpack(archive: &Path, destination: &Path) -> Result<()> {
    // Extract only the named member's bytes. Archive paths and permissions
    // never control filesystem writes.
    let mut output = file(destination)?;
    let mut tar = crate::tools::command("tar")
        .env_remove("TAR_OPTIONS")
        .arg("-xzOf")
        .arg(archive)
        .args(["--", MEMBER])
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    const LIMIT: u64 = 256 * 1024 * 1024;
    let bytes = std::io::copy(&mut tar.stdout.take().unwrap().take(LIMIT + 1), &mut output);
    if !matches!(bytes, Ok(1..=LIMIT)) {
        let _ = tar.kill();
    }
    let status = tar.wait().map_err(|e| e.to_string())?;
    if !status.success() || !matches!(bytes, Ok(1..=LIMIT)) {
        return Err("Could not unpack the Sauron executable.".into());
    }
    output
        .set_permissions(fs::Permissions::from_mode(0o700))
        .map_err(|e| e.to_string())?;
    output.sync_all().map_err(|e| e.to_string())
}

/// Rename pre-rename `beaucold` / `screenguard` binaries to `sauron` in the
/// same folder on update, unless a `sauron` entry already exists there.
fn install_destination(target: &Path) -> PathBuf {
    let legacy = matches!(
        target.file_name().and_then(|n| n.to_str()),
        Some("beaucold" | "screenguard")
    );
    if legacy {
        let renamed = target.with_file_name(MEMBER);
        let missing =
            fs::symlink_metadata(&renamed).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
        if missing {
            return renamed;
        }
    }
    target.to_path_buf()
}

/// Check that the installed program is still the one running.
fn still_there(target: &Path, running: &fs::Metadata) -> Result<()> {
    let existing = fs::symlink_metadata(target)
        .map_err(|_| "The installation has changed. Start Sauron again.".to_owned())?;
    if !existing.is_file()
        || existing.dev() != running.dev()
        || existing.ino() != running.ino()
        || existing.uid() != unsafe { libc::geteuid() }
    {
        return Err("The installation has changed or belongs to another user.".into());
    }
    Ok(())
}

fn replace_and_start(
    target: &Path,
    staged: &Path,
    running: &fs::Metadata,
    back: Back,
    sync_launchers: impl FnOnce(&Path),
) -> Result<()> {
    use std::os::unix::io::AsRawFd;
    let parent = target.parent().ok_or("Missing installation directory")?;
    let lock = File::open(parent).map_err(|e| e.to_string())?;
    // A child process forked by another thread briefly shares this lock until
    // it starts its program, so retry for a moment before declaring it busy.
    let mut tries = 0;
    while unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        tries += 1;
        if tries == 40 {
            return Err("Another update is installing. Try again shortly.".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    still_there(target, running)?;
    let probe = while_busy(|| crate::tools::hardened(staged).arg("--version").output())
        .map_err(|e| format!("Update cannot run: {e}"))?;
    // The test copy is named `next`, so a current build answers "screenguard"
    // (see `cli::program_name`); either name is accepted.
    let named = |prefix: &[u8]| probe.stdout.starts_with(prefix);
    if !probe.status.success()
        || !(named(b"sauron ") || named(b"beaucold ") || named(b"screenguard "))
    {
        return Err("The downloaded Sauron executable failed its startup check.".into());
    }
    let destination = install_destination(target);
    let migrating = destination.as_path() != target;
    let backup = staged.with_file_name("previous");
    if !migrating {
        fs::hard_link(target, &backup).map_err(|e| e.to_string())?;
    }
    fs::rename(staged, &destination).map_err(|e| e.to_string())?;
    if let Err(error) = while_busy(|| {
        let mut next = Command::new(&destination);
        next.env_remove("SAURON_LOGIN")
            .env_remove("SCREENGUARD_LOGIN")
            // Wait for this copy to close rather than see it as a second one.
            .env("SAURON_RESTART", "1")
            // The update card stays open through the restart.
            .env(
                crate::screenshots::HANDOVER,
                crate::screenshots::hand_over(),
            );
        match back.window {
            // The new copy stays in the background, as it does at login.
            Window::None => next.env("SAURON_LOGIN", "1"),
            Window::Home => next.arg("--gui"),
            Window::Settings => next.arg("--settings"),
        };
        if back.says_so {
            next.env(UPDATED, "1");
        }
        if let Some(open) = browsers_to_say(&open_browsers()) {
            next.env(BROWSERS, open);
        }
        let alerts = alerts_now().clone();
        if back.says_so && !alerts.is_empty() {
            next.env(ALERTS, alerts);
        }
        next.spawn()
    }) {
        if migrating {
            let _ = fs::remove_file(&destination);
            return Err(format!("Restart failed: {error}"));
        }
        fs::rename(&backup, target)
            .map_err(|e| format!("Restart failed ({error}); restore failed ({e})"))?;
        return Err(format!(
            "Restart failed. Previous executable restored: {error}"
        ));
    }
    if migrating {
        // Point protected browser launchers at the renamed `sauron` binary
        // before removing the legacy binary so GNOME never hides them.
        sync_launchers(&destination);
        let _ = fs::remove_file(target);
    }
    Ok(())
}

/// Retry "Text file busy": a child forked by another thread can briefly hold a
/// freshly written executable open until it starts its own program.
fn while_busy<T>(mut run: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let mut tries = 0;
    loop {
        match run() {
            Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) && tries < 40 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            result => return result,
        }
    }
}

/// Install stages, for showing progress.
pub const DOWNLOADING: u8 = 0;
pub const INSTALLING: u8 = 1;
pub const RESTARTING: u8 = 2;

/// Which window the new copy opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Window {
    /// None: it stays in the background.
    None,
    Home,
    #[default]
    Settings,
}

/// How the new copy comes back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Back {
    pub window: Window,
    /// It says it was updated: nobody asked for it.
    pub says_so: bool,
}

/// Set for a new copy that says it was updated.
const UPDATED: &str = "SAURON_UPDATED";
static SAYS_SO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The titles of the alerts nobody had answered, told to the new copy.
const ALERTS: &str = "SAURON_ALERTS";
static UNANSWERED: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

fn alerts_now() -> std::sync::MutexGuard<'static, String> {
    UNANSWERED.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the new copy says still waited for an answer; empty for nothing.
pub fn unanswered_alerts(titles: String) {
    *alerts_now() = titles;
}

/// What waited for an answer in the copy before this one, once.
pub fn alerts_before() -> Option<String> {
    Some(std::mem::take(&mut *alerts_now())).filter(|t| !t.is_empty())
}

/// The protected browsers' folders to lock once their browser closes, told
/// to the new copy: one that closes during the restart is locked by it.
const BROWSERS: &str = "SAURON_BROWSERS";
static OPEN_BROWSERS: std::sync::Mutex<BTreeSet<PathBuf>> = std::sync::Mutex::new(BTreeSet::new());

fn open_browsers() -> std::sync::MutexGuard<'static, BTreeSet<PathBuf>> {
    OPEN_BROWSERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// [`BROWSERS`]'s value, if there's any to say. One that can't be written
/// in a list of paths doesn't take the others with it.
fn browsers_to_say(open: &BTreeSet<PathBuf>) -> Option<std::ffi::OsString> {
    let fits = open.iter().filter(|p| std::env::join_paths([p]).is_ok());
    std::env::join_paths(fits).ok().filter(|v| !v.is_empty())
}

/// This browser runs: its folder is to be locked when it closes, by this
/// copy or the next.
pub fn browser_runs(profile: &Path) {
    let mut open = open_browsers();
    if !open.contains(profile) {
        open.insert(profile.to_owned());
    }
}

/// Whether this folder still waits for its browser to close.
pub fn browser_ran(profile: &Path) -> bool {
    open_browsers().contains(profile)
}

/// These folders are unlocked now: the others need no lock any more. One
/// that only couldn't be read stays, so it's still locked later.
pub fn unlocked_now(folders: &BTreeSet<PathBuf>) {
    open_browsers().retain(|p| folders.contains(p) || !crate::vault::surely_locked(p));
}

/// Read [`UPDATED`], [`BROWSERS`] and [`ALERTS`], and take them out of the environment,
/// so what Sauron starts later doesn't get them. Only while there's a single
/// thread.
pub fn hear_updated() {
    if let Some(list) = std::env::var_os(BROWSERS) {
        std::env::remove_var(BROWSERS);
        open_browsers().extend(std::env::split_paths(&list));
    }
    if let Ok(titles) = std::env::var(ALERTS) {
        std::env::remove_var(ALERTS);
        unanswered_alerts(titles);
    }
    if std::env::var_os(UPDATED).is_some() {
        std::env::remove_var(UPDATED);
        SAYS_SO.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Whether to say, once, that Sauron just updated by itself.
pub fn just_updated() -> bool {
    SAYS_SO.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// Why an update nobody asked for stopped before the restart: Sauron came
/// into use while it downloaded.
pub const NOT_NOW: &str = "Sauron is in use. It updates later.";

/// A build downloaded, checked and unpacked, whose restart had to wait: the
/// next try starts from it rather than download it all again.
struct Ready {
    build: u64,
    commit: String,
    /// The unpacked program's checksum: it's checked again before it runs.
    sha256: String,
    work: Work,
}
static READY: std::sync::Mutex<Option<Ready>> = std::sync::Mutex::new(None);

impl Ready {
    /// Where the unpacked program is in a work folder.
    fn program(work: &Work) -> PathBuf {
        work.0.join("next")
    }

    /// Keep `work` for the next try at `release`.
    fn keep(release: &Release, work: Work) {
        let Ok(sha256) = sha256_file(&Self::program(&work)) else {
            return;
        };
        let ready = Self {
            build: release.build,
            commit: release.commit.clone(),
            sha256,
            work,
        };
        *READY.lock().unwrap_or_else(|e| e.into_inner()) = Some(ready);
    }

    /// The one kept for `release` under `parent`, if it's still whole. Any
    /// other is dropped, and its files with it.
    fn take(release: &Release, parent: &Path) -> Option<Work> {
        let ready = READY.lock().unwrap_or_else(|e| e.into_inner()).take()?;
        let whole = ready.build == release.build
            && ready.commit == release.commit
            && ready.work.0.parent() == Some(parent)
            && sha256_file(&Self::program(&ready.work)).is_ok_and(|sum| sum == ready.sha256);
        whole.then_some(ready.work)
    }
}

/// Whether an update fits in `free` bytes at `at`, when the program running
/// takes `size`: the download (about a third of it), and the new program
/// beside this one until it takes its place.
fn room(size: u64, free: u64, at: &Path) -> Result<()> {
    let needs = size + size / 2;
    if free >= needs {
        return Ok(());
    }
    use crate::share::format_bytes;
    Err(format!(
        "It needs {} free in {}, which has {}.",
        format_bytes(needs),
        at.display(),
        format_bytes(free)
    ))
}

/// Drop the build kept for a later restart, and its files.
pub fn forget_ready() {
    READY.lock().unwrap_or_else(|e| e.into_inner()).take();
}

/// Sauron is turned off: nothing of an update is left behind, whether it's
/// still being downloaded or waits for a restart.
pub fn clean_up() {
    forget_ready();
    let left = std::mem::take(&mut *working());
    left.iter().for_each(|path| remove_work(path));
}

/// Install `release` and start it. `stage` is told where it is: downloading
/// and checking the signature, installing, then restarting. `back` is asked
/// right before the restart how the new copy comes back, or None to leave
/// it for now ([`NOT_NOW`]): what was downloaded is kept for the next try.
/// `got` hears how far the download is: bytes here, and of how many when
/// known. `stop` ends the download (Sauron is turned off).
pub fn install_and_restart(
    release: &Release,
    back: impl Fn() -> Option<Back>,
    stage: impl Fn(u8),
    got: impl Fn(u64, Option<u64>) + Sync,
    stop: impl Fn() -> bool + Sync,
) -> Result<()> {
    stage(DOWNLOADING);
    if !offered(release.build, released_build()?) {
        return Err("The selected build is already installed or older.".into());
    }
    let target = std::env::current_exe().map_err(|e| e.to_string())?;
    let running = fs::metadata("/proc/self/exe").map_err(|e| e.to_string())?;
    let parent = target.parent().ok_or("Missing installation directory")?;
    let dir = fs::metadata(parent).map_err(|e| e.to_string())?;
    if dir.uid() != unsafe { libc::geteuid() } || dir.mode() & 0o022 != 0 {
        return Err("Updating requires a user-owned installation directory protected against other writers.".into());
    }
    // Every folder above it must be safe too: whoever can rename one of them
    // could swap the whole installation folder during the update.
    let euid = unsafe { libc::geteuid() };
    for ancestor in parent.ancestors().skip(1) {
        let Ok(meta) = fs::metadata(ancestor) else {
            return Err("Could not check the installation folder's parents.".into());
        };
        let others_write = meta.mode() & 0o022 != 0;
        let sticky = meta.mode() & 0o1000 != 0;
        if (meta.uid() != euid && meta.uid() != 0) || (others_write && !sticky) {
            return Err(format!(
                "Updating needs every folder above the installation to be protected against other writers ({} is not).",
                ancestor.display()
            ));
        }
    }
    let temp = match Ready::take(release, parent) {
        Some(temp) => temp,
        None => {
            // Known before a download that would be for nothing.
            still_there(&target, &running)?;
            // What an earlier one left behind makes room first.
            sweep(
                parent,
                chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0),
            );
            if let Some(free) = crate::share::transfer::free_space_bytes(parent) {
                room(running.len(), free, parent)?;
            }
            let temp = work(parent)?;
            let archive = verified_archive(release, &temp, &got, &stop)?;
            stage(INSTALLING);
            unpack(&archive, &Ready::program(&temp))?;
            // Only the program is needed from here on.
            let _ = fs::remove_file(&archive);
            temp
        }
    };
    let staged = Ready::program(&temp);
    let Some(back) = back() else {
        if !stop() {
            Ready::keep(release, temp);
        }
        return Err(NOT_NOW.into());
    };
    stage(RESTARTING);
    replace_and_start(&target, &staged, &running, back, |destination| {
        if let Ok(paths) = crate::config::AppPaths::from_env() {
            if let Ok(registered) = crate::vault::registered_folders(&paths) {
                crate::browsers::sync_launchers(&paths.home_dir, destination, |b| {
                    !crate::vault::browser_folders_in(&registered, &paths.home_dir, b).is_empty()
                });
            }
        }
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_lost_connection_is_not_called_unsigned() {
        let offline = "Download failed: curl: (6) Could not resolve host: x.dev";
        assert_eq!(unsigned(offline.into()), offline);
        let missing = "Download failed: curl: (22) The requested URL returned error: 404";
        assert!(unsigned(missing.into()).starts_with("This release is not signed"));
    }

    #[test]
    fn a_build_that_waits_is_used_again_only_whole_and_for_itself() {
        let home = std::env::temp_dir().join(format!("sauron-ready-{}", std::process::id()));
        fs::create_dir_all(&home).unwrap();
        let release = |build: u64| Release {
            version: format!("9.9.{build}"),
            build,
            commit: "c".repeat(40),
            channel: Channel::Dev,
            notes: Vec::new(),
            banner: None,
        };
        let unpacked = || {
            let work = work(&home).unwrap();
            fs::write(Ready::program(&work), b"new").unwrap();
            work
        };
        // Kept, then taken once.
        Ready::keep(&release(7), unpacked());
        let work = Ready::take(&release(7), &home).expect("kept");
        assert_eq!(fs::read(Ready::program(&work)).unwrap(), b"new");
        assert!(Ready::take(&release(7), &home).is_none());
        // For another build: dropped, and its files with it.
        let folder = work.0.clone();
        Ready::keep(&release(7), work);
        assert!(Ready::take(&release(8), &home).is_none());
        assert!(!folder.exists());
        // Changed on disk meanwhile: never run.
        let work = unpacked();
        let program = Ready::program(&work);
        Ready::keep(&release(7), work);
        fs::write(&program, b"other").unwrap();
        assert!(Ready::take(&release(7), &home).is_none());
        assert!(!program.exists());
        // The other channel is picked: nothing is left behind.
        Ready::keep(&release(7), unpacked());
        forget_ready();
        // Nor when Sauron is turned off in the middle of one.
        let work = unpacked();
        assert!(working().contains(&work.0));
        remove_work(&work.0);
        assert!(fs::write(Ready::program(&work), b"more").is_err());
        let folder = work.0.clone();
        drop(work);
        assert!(!working().contains(&folder));
        assert_eq!(fs::read_dir(&home).unwrap().count(), 0);
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn an_update_is_only_downloaded_where_it_fits() {
        const MB: u64 = 1024 * 1024;
        let at = Path::new("/home/a/.local/bin");
        assert!(room(50 * MB, 75 * MB, at).is_ok());
        assert!(room(50 * MB, 900 * MB, at).is_ok());
        let no = room(50 * MB, 12 * MB, at).unwrap_err();
        assert!(no.contains("/home/a/.local/bin"), "{no}");
        assert!(no.contains("75") && no.contains("12"), "{no}");
        assert!(room(50 * MB, 0, at).is_err());
    }

    #[test]
    fn the_new_copy_hears_which_browsers_were_open() {
        assert_eq!(browsers_to_say(&BTreeSet::new()), None);
        let open: BTreeSet<PathBuf> = ["/home/a/.config/chrome", "/home/a/my fox", "/odd:one"]
            .map(PathBuf::from)
            .into();
        // One whose name can't be in the list doesn't lose the others.
        let said = browsers_to_say(&open).unwrap();
        let heard: Vec<_> = std::env::split_paths(&said).collect();
        assert_eq!(
            heard,
            ["/home/a/.config/chrome", "/home/a/my fox"].map(PathBuf::from)
        );
    }

    #[test]
    fn old_work_folders_are_swept_and_nothing_else() {
        const DAY: i64 = 24 * 60 * 60 * 1_000_000_000;
        let home = std::env::temp_dir().join(format!("sauron-sweep-{}", std::process::id()));
        let other = std::process::id() + 1;
        let old = home.join(format!(".sg-update-{other}-1000"));
        let kept = [
            home.join(format!(".sg-update-{other}-{}", 2 * DAY)),
            home.join(format!(".sg-update-{}-1000", std::process::id())),
            home.join(".sg-update-notes"),
            home.join("sauron"),
        ];
        for dir in kept.iter().chain([&old]) {
            fs::create_dir_all(dir).unwrap();
        }
        sweep(&home, 2 * DAY + 5);
        assert!(!old.exists());
        assert!(kept.iter().all(|dir| dir.exists()));
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    #[ignore = "downloads the current public release"]
    fn live_release_download() {
        let release = check(Channel::Stable)
            .unwrap()
            .expect("A published release for this local build");
        let home = work(&std::env::temp_dir()).unwrap();
        let saved = verified_archive(
            &release,
            &home,
            &|here, all| println!("{here} of {all:?}"),
            &|| false,
        )
        .unwrap();
        assert!(saved.metadata().unwrap().len() > 0);
    }
    #[test]
    fn the_size_is_the_last_answers() {
        let said = "HTTP/2 302\r\ncontent-length: 12\r\n\r\nHTTP/2 200\r\nContent-Length: 16200000\r\netag: x\r\n\r\n";
        assert_eq!(size_said(said), Some(16_200_000));
        assert_eq!(size_said("HTTP/2 200\r\ncontent-length: \r\n"), None);
        assert_eq!(size_said(""), None);
    }
    #[test]
    fn replacement_launches_new_copy_and_failed_probe_preserves_old_copy() {
        let temp = work(&std::env::temp_dir()).unwrap();
        let target = temp.0.join("sauron");
        fs::copy("/bin/true", &target).unwrap();
        let original = fs::metadata(&target).unwrap();
        let next = temp.0.join("next");
        fs::copy("/bin/false", &next).unwrap();
        assert!(
            replace_and_start(&target, &next, &original, Back::default(), |_| panic!(
                "unexpected migration"
            ))
            .is_err()
        );
        assert_eq!(fs::metadata(&target).unwrap().ino(), original.ino());
        fs::write(&next, b"#!/bin/sh\ncase $1 in --version) echo sauron test;; --settings) touch \"$0.started\";; esac\n").unwrap();
        replace_and_start(&target, &next, &original, Back::default(), |_| {
            panic!("unexpected migration")
        })
        .unwrap();
        let marker = target.with_extension("started");
        for _ in 0..100 {
            if marker.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(marker.exists());
        assert_ne!(fs::metadata(&target).unwrap().ino(), original.ino());
    }

    #[test]
    fn legacy_binary_migrates_to_sauron_on_update() {
        let temp = work(&std::env::temp_dir()).unwrap();
        let target = temp.0.join("beaucold");
        let renamed = temp.0.join("sauron");
        fs::copy("/bin/true", &target).unwrap();
        let original = fs::metadata(&target).unwrap();
        let next = temp.0.join("next");
        let script = concat!(
            "#!/bin/sh\n",
            "case $1 in --version) echo sauron test;; ",
            "--settings) touch \"$0.started\";; esac\n",
        );
        fs::write(&next, script).unwrap();
        fs::set_permissions(&next, fs::Permissions::from_mode(0o700)).unwrap();
        // Never sync the real desktop to a disposable test executable.
        let mut synced = false;
        replace_and_start(&target, &next, &original, Back::default(), |destination| {
            assert_eq!(destination, renamed);
            assert!(destination.is_file() && target.exists());
            synced = true;
        })
        .unwrap();
        assert!(synced);
        let marker = renamed.with_extension("started");
        for _ in 0..100 {
            if marker.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(marker.exists());
        assert!(renamed.is_file());
        assert!(!target.exists());
        // If `sauron` already exists beside a legacy binary, keep it untouched.
        let other = temp.0.join("screenguard");
        fs::copy("/bin/true", &other).unwrap();
        assert_eq!(install_destination(&other), other);
    }

    /// Checks real publish-workflow output with the updater's own code:
    /// SAURON_DIST=<dist folder> SAURON_TEST_KEY=<public key hex>.
    #[test]
    #[ignore = "needs output from the publish workflow's Package and Sign steps"]
    fn accepts_publish_workflow_output() {
        let dist = PathBuf::from(std::env::var_os("SAURON_DIST").expect("SAURON_DIST"));
        let key = std::env::var("SAURON_TEST_KEY").expect("SAURON_TEST_KEY");
        let message = fs::read(dist.join(RECORD)).unwrap();
        verify_signature(
            &key,
            &message,
            &fs::read_to_string(dist.join(SIGNATURE)).unwrap(),
        )
        .unwrap();
        let signed = parse_signed(std::str::from_utf8(&message).unwrap()).unwrap();
        assert_eq!(sha256_file(&dist.join(ARCHIVE)).unwrap(), signed.sha256);
        let temp = work(&std::env::temp_dir()).unwrap();
        let staged = temp.0.join("next");
        unpack(&dist.join(ARCHIVE), &staged).unwrap();
        let probe = Command::new(&staged).arg("--version").output().unwrap();
        let out = String::from_utf8_lossy(&probe.stdout);
        assert!(
            out.starts_with("sauron ")
                || out.starts_with("beaucold ")
                || out.starts_with("screenguard "),
            "{out}"
        );
        println!(
            "new updater accepts build {} ({}): {}",
            signed.build,
            signed.version,
            out.trim()
        );
    }

    #[test]
    fn rejects_bad_metadata_and_hashes_files() {
        assert!(parse("1 ../../bad 0.1", Channel::Stable).is_err());
        let temp = work(&std::env::temp_dir()).unwrap();
        let path = temp.0.join("archive");
        fs::write(&path, b"abc").unwrap();
        assert_eq!(
            sha256_file(&path).unwrap(),
            format!("{:x}", Sha256::digest(b"abc"))
        );
    }

    fn record(build: u64) -> String {
        format!(
            "sauron-release 4\nchannel stable\nbuild {build}\ncommit {}\nversion 0.1.0\nsha256 {} {ARCHIVE}\n",
            "a".repeat(40),
            "b".repeat(64)
        )
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn signature_must_match_key_and_record() {
        use ed25519_dalek::{Signer, SigningKey};
        let signing = SigningKey::from_bytes(&[7; 32]);
        let key = hex(signing.verifying_key().as_bytes());
        let message = record(5);
        let signature = hex(&signing.sign(message.as_bytes()).to_bytes());
        verify_signature(&key, message.as_bytes(), &signature).unwrap();
        // A changed record, another key, or a damaged signature is refused.
        assert!(verify_signature(&key, record(6).as_bytes(), &signature).is_err());
        let other = hex(SigningKey::from_bytes(&[8; 32]).verifying_key().as_bytes());
        assert!(verify_signature(&other, message.as_bytes(), &signature).is_err());
        assert!(verify_signature(&key, message.as_bytes(), &signature[2..]).is_err());
    }

    /// Signs exactly the way the publish workflow does and checks the app accepts it.
    #[test]
    fn accepts_signatures_made_like_the_publish_workflow() {
        let openssl = crate::tools::path("openssl");
        if !openssl.is_file() {
            return;
        }
        let temp = work(&std::env::temp_dir()).unwrap();
        let (key, record_path, sig) = (
            temp.0.join("key.pem"),
            temp.0.join(RECORD),
            temp.0.join("sig.bin"),
        );
        let run = |args: &[&std::ffi::OsStr]| {
            let out = Command::new(&openssl).args(args).output().unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            out.stdout
        };
        run(&[
            "genpkey".as_ref(),
            "-algorithm".as_ref(),
            "ed25519".as_ref(),
            "-out".as_ref(),
            key.as_os_str(),
        ]);
        let der = run(&[
            "pkey".as_ref(),
            "-in".as_ref(),
            key.as_os_str(),
            "-pubout".as_ref(),
            "-outform".as_ref(),
            "DER".as_ref(),
        ]);
        let public = hex(&der[der.len() - 32..]);
        fs::write(&record_path, record(5)).unwrap();
        run(&[
            "pkeyutl".as_ref(),
            "-sign".as_ref(),
            "-inkey".as_ref(),
            key.as_os_str(),
            "-rawin".as_ref(),
            "-in".as_ref(),
            record_path.as_os_str(),
            "-out".as_ref(),
            sig.as_os_str(),
        ]);
        let signature = hex(&fs::read(&sig).unwrap());
        verify_signature(&public, record(5).as_bytes(), &signature).unwrap();
        assert!(verify_signature(&public, record(6).as_bytes(), &signature).is_err());
    }

    #[test]
    fn signed_record_parses_and_must_match_the_channel() {
        let signed = parse_signed(&record(5)).unwrap();
        assert_eq!(
            (signed.build, signed.sha256.as_str()),
            (5, "b".repeat(64).as_str())
        );
        let channel = Release {
            channel: Channel::Stable,
            build: 5,
            commit: "a".repeat(40),
            version: "0.1.0".into(),
            notes: Vec::new(),
            banner: None,
        };
        matches_channel(&signed, &channel).unwrap();
        // An old signed build cannot be passed off under a newer build number.
        assert!(matches_channel(
            &signed,
            &Release {
                build: 9,
                ..channel.clone()
            }
        )
        .is_err());
        assert!(parse_signed(&record(5).replace("sauron-release 4", "sauron-release 3")).is_err());
        // A dev build cannot be offered on the stable channel, or the reverse.
        let dev = parse_signed(&record(5).replace("channel stable", "channel dev")).unwrap();
        assert_eq!(dev.channel, Channel::Dev);
        assert!(matches_channel(&dev, &channel).is_err());
        assert!(parse_signed(&record(5).replace("channel stable", "channel beta")).is_err());
        assert!(parse_signed(&record(5).replace("channel stable\n", "")).is_err());
        assert!(parse_signed(&record(5).replace(ARCHIVE, "other.tar.gz")).is_err());
        assert!(parse_signed(&format!("{}extra\n", record(5))).is_err());
    }

    #[test]
    fn signed_meta_parses_notes_and_banner_and_rejects_bad_entries() {
        let sha = "a".repeat(40);
        let h1 = "b".repeat(64);
        let h2 = "C".repeat(64);
        let full = format!(
            "beaucold-meta 1\nbuild 19\ncommit {sha}\nnotes {h1} notes.txt\nbanner {h2} banner.png\n"
        );
        let parsed = parse_meta(&full).unwrap();
        assert_eq!(parsed.build, 19);
        assert_eq!(parsed.commit, sha);
        assert_eq!(parsed.notes_sha256.as_deref(), Some(h1.as_str()));
        assert_eq!(
            parsed.banner,
            Some(("c".repeat(64), "banner.png".to_owned()))
        );
        // Notes-only, banner-only, and JPEG/WebP banners are valid.
        let notes_only = format!("beaucold-meta 1\nbuild 19\ncommit {sha}\nnotes {h1} notes.txt\n");
        assert!(parse_meta(&notes_only).unwrap().banner.is_none());
        let webp = format!("beaucold-meta 1\nbuild 19\ncommit {sha}\nbanner {h1} banner.webp\n");
        assert_eq!(
            parse_meta(&webp).unwrap().banner,
            Some((h1.clone(), "banner.webp".to_owned()))
        );
        // Reject wrong version, unsafe names, duplicates, and unknown fields.
        assert!(parse_meta(&full.replace("beaucold-meta 1", "beaucold-meta 2")).is_err());
        assert!(parse_meta(&full.replace("banner.png", "../evil.png")).is_err());
        assert!(parse_meta(&full.replace("banner.png", "banner.svg")).is_err());
        assert!(parse_meta(&full.replace("notes.txt", "other.txt")).is_err());
        assert!(parse_meta(&format!("{full}notes {h1} notes.txt\n")).is_err());
        assert!(parse_meta(&format!("{full}extra {h1} notes.txt\n")).is_err());
    }

    #[test]
    fn updates_require_a_higher_build_number() {
        assert!(offered(10, 9));
        assert!(!offered(9, 9));
        assert!(!offered(8, 9));
    }

    #[test]
    fn sauron_meta_is_read_like_the_pre_rename_header() {
        let full = format!(
            "sauron-meta 1\nbuild 19\ncommit {}\nnotes {} notes.txt\n",
            "a".repeat(40),
            "b".repeat(64)
        );
        assert_eq!(parse_meta(&full).unwrap().build, 19);
    }

    #[test]
    fn update_urls_match_the_r2_publish_layout() {
        let host = "https://pub-1f3576770af447e9a331ae414103bab0.r2.dev";
        assert_eq!(
            channel_url(Channel::Stable),
            format!("{host}/channels/stable.txt")
        );
        assert_eq!(
            channel_url(Channel::Dev),
            format!("{host}/channels/dev.txt")
        );
        let sha = "a".repeat(40);
        let release = parse(&format!("142 {sha} 0.7.0"), Channel::Stable).unwrap();
        assert_eq!(build_base(&release), format!("{host}/builds/{sha}"));
    }

    /// What goes out with the next release keeps to MAINTAINERS.md's limits:
    /// the notes, and a banner the update card can read. Either may be left
    /// out.
    #[test]
    fn the_next_release_s_notes_and_banner_are_fit_to_ship() {
        let release = Path::new(env!("CARGO_MANIFEST_DIR")).join("release");
        let notes = fs::read_to_string(release.join("notes.txt")).unwrap_or_default();
        assert!(notes.len() <= 16 * 1024, "{}", notes.len());
        for name in ["banner.png", "banner.jpg", "banner.jpeg", "banner.webp"] {
            if let Ok(banner) = fs::read(release.join(name)) {
                assert!(banner.len() as u64 <= MAX_BANNER_BYTES, "{name}");
                assert!(image::load_from_memory(&banner).is_ok(), "{name}");
            }
        }
    }

    #[test]
    fn release_notes_strip_comments_bullets_and_control_chars() {
        let raw = "# comment\n\n- Camera alerts\n* Faster scans\n• Safer\x07 unlock\nplain\n   \n";
        assert_eq!(
            parse_notes(raw),
            vec!["Camera alerts", "Faster scans", "Safer unlock", "plain"]
        );
        let many = (0..100).map(|i| format!("item {i}\n")).collect::<String>();
        assert_eq!(parse_notes(&many).len(), MAX_NOTE_LINES);
    }
}
