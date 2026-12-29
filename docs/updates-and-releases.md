# Signed Updates & Release Pipeline

> Back to [Documentation Index](README.md) · See also [MAINTAINERS.md](../MAINTAINERS.md)

Sauron updates itself safely from Cloudflare R2 using **Ed25519 cryptographic signatures** and **SHA-256 verification**, with an atomic self-replacement and rollback flow. Local/self-compiled builds without a baked-in release key never auto-update.

---

## 1. Release Verification Model (`src/updates.rs`)

1. **Baked-in public key**: Official CI builds bake a 32-byte Ed25519 public key into the binary at compile time (`SAURON_UPDATE_KEY`, from the repository variable `BEAUCOLD_UPDATE_PUBLIC_KEY`).
2. **Signed release records**:
   - `channels/stable.txt` and `channels/dev.txt` each name their channel's latest build number, commit SHA, and version.
   - `RELEASE.v4` (and `RELEASE.v4.sig`) signs the channel, build number, commit SHA, version, archive filename (`sauron-linux-x86_64.tar.gz`), and its SHA-256 hash.
   - `META.v1` (and `META.v1.sig`) separately signs optional release notes (`notes.txt`) and hero banner (`banner.{png,jpg,webp}`) so the release record keeps its fixed lines.
   - Copies from before channels read `latest.txt` and older records instead (see [the bridge](../MAINTAINERS.md#the-bridge-067-beta)).
3. **Anti-downgrade protection**: Because the Ed25519 signature covers the build number (`SAURON_BUILD`, from `github.run_number`), an attacker cannot replay an older signed release.
4. **Atomic replacement & rollback**:
   - Downloads the archive with a strict size limit, verifies its SHA-256 against the signed record, extracts the new binary, and probes it (`--version`) before swapping.
   - Replaces the running executable atomically and launches the new copy with `SAURON_RESTART=1` (and in the background when Sauron's window was closed, or, for one that installed by itself, behind others). If the probe or launch fails, the previous binary stays intact.
   - The old copy then closes as **Turn off Sauron** does: it says it's quitting first (so its closing is never taken for a logout), stops the island (GNOME's banners come back at once), saves what waits, and its window closes. The new copy waits for it to end, up to a minute (`shutdown::RESTART_WAIT`), well past the old copy's slowest exit (syncing the encrypted folders, then its hooks' 10 s limit); it starts the moment the old copy is gone. Only that start waits: the new copy drops `SAURON_RESTART` from its environment, so nothing it starts later inherits it.
   - A protected browser that closes while an update runs is locked before the restart. The old copy also tells the new one which protected browsers were open (`SAURON_BROWSERS`), so one that closes during the restart itself is locked by the new copy.

- **After a big update**, the **What's new** tour opens once over Sauron's window (`App::sync_news`): when the window is in front, after any unlock prompt. **Skip**, **Done** and **Esc** close it, with nothing to accept. **Settings → General → What's new** shows it again. It has its own number, `NEWS_REVISION` in [`src/config/mod.rs`](../src/config/mod.rs): raise it, and change the tour's steps, for a release worth showing. Raising `BETA_INTRO_REVISION` instead would make everyone go through the whole intro and its notice again.

---

## 2. Update Card & Hero Banner (`src/update_card/`, `src/app/banner.rs`)

- **Background checks**: Automatically checks for updates every 30 minutes (`Msg::AutoCheckUpdates`) and on demand from **Settings → Updates…** without ever blocking locking or quitting.
- **The update card** ([`src/update_card/`](../src/update_card/)): A new release is offered in a window of its own in the middle of the screen, on live frosted glass, even while Sauron's window is closed.
  - It is a process of its own (`sauron --update-card dark|light`), which the main app talks to over its stdin and stdout ([`link.rs`](../src/update_card/link.rs)). So it stays up while the update restarts Sauron: it shows downloading (a line that fills with the real download, the megabytes and the time left), installing and restarting, then **You're on …** once a new copy holds the one-copy lock (`instance::holder`). A failed install offers **Try again**. **Hide** folds the card away while the install goes on: Sauron then restarts by itself, **Settings → General** shows how far it is, and the card is back only if the install fails.
  - It never takes the keyboard, waits for a fullscreen window to be left, and makes room for alerts and eye breaks. **Later** hides that version until Sauron restarts or a newer one comes.
  - Its glass ([`src/glass_card/glass.rs`](../src/glass_card/glass.rs), shared with the alert and eye-break windows) reads what's behind it as the island's does, when something there changes and at most 10 times a second. Under Wayland the card is solid.
  - It moves as the island does, with the island's own curves and blur ([`src/glass_card/motion.rs`](../src/glass_card/motion.rs)): it springs open from a small pill, its parts come in one after another out of a blur, only what changed moves when it shows something else, and it folds back into the pill to leave. With GNOME's animations off it simply appears and changes.
  - Where the card can't open, the same update is offered in a popup in Sauron's window ([`src/app/view/ask/updates.rs`](../src/app/view/ask/updates.rs)). Checking by hand also shows its progress there, and hands what it finds to the card.
- **Dev builds update by themselves**: On the Dev channel a new build is never offered: it installs without asking, and there's no setting for it (Beta always asks). The one thing checked first is room: free space for one and a half times the program's size where Sauron is installed, for the download and the new program beside the old one. It installs once Sauron hasn't been in use for 20 seconds: its window is closed or behind others, or in front with nothing pressed or moved for 40 seconds before that, and nothing is running, asking or half done. What's merely left open or half done (Sauron's window in use, a sheet, a paused timer, Share waiting to receive or with something to send, an Attendo sign-in, a name half typed) puts it off for 10 minutes at most (`WAIT_MOST`). Running work is never cut off, however long it takes: locking or opening a folder, a transfer, a focus session, an eye break on screen, something being typed, and a received text not copied yet. An alert nobody answers holds it for 10 minutes; the new copy then names it in its notification. While it downloads (as while one you asked for does) Sauron works as ever: **Lock all** locks, and **Turn off Sauron** ends the download. When it can't restart yet, what was downloaded is kept (checked again before it runs). The new copy says **Updated to …** in a notification. It opens its window again only if that was in front; otherwise it stays in the background, so it never comes up over other work. A build that failed is tried again an hour later, or as soon as a newer one is out; Settings says why, and so does a notification, once, unless it was only the connection. **Updates…** installs what it finds right away, or as soon as what's running is done. Builds up to 112 don't have any of this: they offer the update once in the card.
- **Release notes**: Displays curated bullets from `release/notes.txt` (falling back to commit subjects since the previous `build-*` tag when empty).
- **Hero banner decoding** ([`src/app/banner.rs`](../src/app/banner.rs)): Decodes verified PNG/JPEG/WebP banners (rejecting oversized dimensions `> 4096px`), center-crops to `920×264` (2x HiDPI for the 460 px card, or `880×252` for the 440 px sheet), and anti-aliases the rounded top corners. On the card its bottom edge melts into the glass.

---

## 3. Split-Privilege CI/CD Pipeline (`.github/workflows/publish.yml`)

Pushes to `main` and `dev` run a four-stage GitHub Actions pipeline designed so signing keys are never exposed to build scripts or third-party crates:

1. **`fmt`** — Runs `cargo fmt --check` (gates the release).
2. **`clippy`** — Runs `cargo clippy --locked --all-targets` alongside the build.
3. **`build`** *(no secrets)* — Compiles `cargo build --profile dist --locked` with `BEAUCOLD_UPDATE_PUBLIC_KEY`, packages `target/dist/sauron` as `sauron-linux-x86_64.tar.gz` (plus legacy `beaucold-linux-x86_64.tar.gz` and `screenguard-linux-x86_64.tar.gz`), and uploads artifacts. The `dist` profile in `Cargo.toml` is the release profile optimised as one whole program (`lto = "fat"`, `codegen-units = 1`); local `--release` builds skip that and stay quicker. A separate `test` job runs `cargo test --locked` at the same time.
4. **`publish`** *(no compilation, no cache)* — Downloads the built packages, verifies `BEAUCOLD_UPDATE_SIGNING_KEY` matches the public key, signs `RELEASE.v4` and `META.v1` (and the legacy `RELEASE.v3`, `RELEASE.v2` and `RELEASE` with stable releases, while `LEGACY_UPDATES` is on), uploads to Cloudflare R2, mirrors pinned face models and `gocryptfs` tarballs by SHA-256, and creates a GitHub Release tagged `build-<run_number>`.

Pushes to `main` publish Beta builds, and pushes to `dev` publish Dev builds: the `publish` job runs only on those two branches. Other branches run only when started by hand (**Run workflow**), and are built and tested, never published.

A commit is published on one channel only. R2 keeps one signed release per commit, so before anything is uploaded the `publish` job stops with an error when the other channel already has this commit (running the same channel again is fine). To publish on both, push a new commit to the second branch: after a release, `dev` needs a commit of its own on top of `main`.

---

## Code Map

| File | Responsibility |
| --- | --- |
| [`src/updates.rs`](../src/updates.rs) | R2 update check, Ed25519 signature & SHA-256 verification, `RELEASE.v4`/`META.v1` parsing, atomic self-replacement & rollback |
| [`src/app/banner.rs`](../src/app/banner.rs) | Banner decoding, HiDPI center-cropping, rounded top-corner alpha masking, `check_updates`, `check_gocryptfs` |
| [`src/app/update/updates.rs`](../src/app/update/updates.rs) | GUI handlers for manual/auto update checks, the update card, automatic Dev updates, downloading, and installing |
| [`src/update_card/`](../src/update_card/) | The update card: what it shows (`mod.rs`), and the lines it trades with the main app (`link.rs`) |
| [`src/glass_card/`](../src/glass_card/) | The card itself, shared with the alert and eye-break windows: its window (`mod.rs`), live glass (`glass.rs`) and motion (`motion.rs`) |
| [`src/app/view/ask/updates.rs`](../src/app/view/ask/updates.rs) | The update popup (looking, on offer, installing) used where the card can't open, and the question before moving to Dev |
| [`src/app/view/updates.rs`](../src/app/view/updates.rs) | How far the download is, for the popup and for Settings |
| [`src/app/welcome.rs`](../src/app/welcome.rs) | The intro's and the What's new tour's steps, and their background |
| [`src/app/view/welcome/`](../src/app/view/welcome/) | The intro and the What's new tour on screen |
| [`.github/workflows/publish.yml`](../.github/workflows/publish.yml) | Split-privilege CI build, Ed25519 signing, R2 upload, asset mirroring, and GitHub Release workflow |
| [`release/notes.txt`](../release/notes.txt) | Curated user-facing release notes for the next release |
| [`MAINTAINERS.md`](../MAINTAINERS.md) | Maintainer checklist for bumping versions, writing release notes, and creating banners |
