use sha2::{Digest, Sha256};
use std::{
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
impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn work(parent: &Path) -> Result<Work> {
    let path = parent.join(format!(
        ".sg-update-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&path)
        .map_err(|e| e.to_string())?;
    Ok(Work(path))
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

/// Fetch and verify the signed record for the release the channel points at.
fn signed_release(key: &str, release: &Release, temp: &Work) -> Result<Signed> {
    let base = build_base(release);
    let (record, signature) = (temp.0.join(RECORD), temp.0.join(SIGNATURE));
    fetch(&format!("{base}/{RECORD}"), file(&record)?, 4096)
        .map_err(|e| format!("This release is not signed, so it cannot be installed. {e}"))?;
    fetch(&format!("{base}/{SIGNATURE}"), file(&signature)?, 4096)
        .map_err(|e| format!("This release is not signed, so it cannot be installed. {e}"))?;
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
    signed_release(key, &release, &temp)?;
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

/// Download `release` and check it. `got` hears how many bytes are here, and
/// of how many when the server says.
fn verified_archive(
    release: &Release,
    temp: &Work,
    got: &(dyn Fn(u64, Option<u64>) + Sync),
) -> Result<PathBuf> {
    let signed = signed_release(update_key()?, release, temp)?;
    let archive = temp.0.join(ARCHIVE);
    let headers = temp.0.join("headers");
    let look = || {
        let here = fs::metadata(&archive).map_or(0, |m| m.len());
        if here > 0 {
            let said = fs::read_to_string(&headers).unwrap_or_default();
            got(here, size_said(&said).filter(|&all| all >= here));
        }
        false
    };
    fetch_with(
        &["--dump-header".as_ref(), headers.as_os_str()],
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

fn replace_and_start(
    target: &Path,
    staged: &Path,
    running: &fs::Metadata,
    unseen: bool,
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
    let existing = fs::symlink_metadata(target).map_err(|e| e.to_string())?;
    if !existing.is_file()
        || existing.dev() != running.dev()
        || existing.ino() != running.ino()
        || existing.uid() != unsafe { libc::geteuid() }
    {
        return Err("The installation has changed or belongs to another user.".into());
    }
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
        if unseen {
            // Its window is closed: the new copy stays in the background
            // too, as it does at login.
            next.env("SAURON_LOGIN", "1");
        } else {
            next.arg("--settings");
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

/// Install `release` and start it. `stage` is told where it is: downloading
/// and checking the signature, installing, then restarting. The new copy
/// starts in the background when, by then, `unseen` says this one's window
/// is closed. `got` hears how far the download is: bytes here, and of how
/// many when known.
pub fn install_and_restart(
    release: &Release,
    unseen: impl Fn() -> bool,
    stage: impl Fn(u8),
    got: impl Fn(u64, Option<u64>) + Sync,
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
    let temp = work(parent)?;
    let archive = verified_archive(release, &temp, &got)?;
    stage(INSTALLING);
    let staged = temp.0.join("next");
    unpack(&archive, &staged)?;
    stage(RESTARTING);
    replace_and_start(&target, &staged, &running, unseen(), |destination| {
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
    #[ignore = "downloads the current public release"]
    fn live_release_download() {
        let release = check(Channel::Stable)
            .unwrap()
            .expect("A published release for this local build");
        let home = work(&std::env::temp_dir()).unwrap();
        let saved =
            verified_archive(&release, &home, &|here, all| println!("{here} of {all:?}")).unwrap();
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
            replace_and_start(&target, &next, &original, false, |_| panic!(
                "unexpected migration"
            ))
            .is_err()
        );
        assert_eq!(fs::metadata(&target).unwrap().ino(), original.ino());
        fs::write(&next, b"#!/bin/sh\ncase $1 in --version) echo sauron test;; --settings) touch \"$0.started\";; esac\n").unwrap();
        replace_and_start(&target, &next, &original, false, |_| {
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
        replace_and_start(&target, &next, &original, false, |destination| {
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
