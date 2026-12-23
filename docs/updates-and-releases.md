# Signed Updates & Release Pipeline

> Back to [Documentation Index](README.md) · See also [MAINTAINERS.md](../MAINTAINERS.md)

Sauron updates itself safely from Cloudflare R2 using **Ed25519 cryptographic signatures** and **SHA-256 verification**, with an atomic self-replacement and rollback flow. Local/self-compiled builds without a baked-in release key never auto-update.

---

## 1. Release Verification Model (`src/updates.rs`)

1. **Baked-in public key**: Official CI builds bake `BEAUCOLD_UPDATE_PUBLIC_KEY` (a 32-byte Ed25519 public key) into the binary at compile time.
2. **Signed release records**:
   - `channels/stable.txt` (built from `main`) or `channels/dev.txt` (built from `dev`) names the channel's newest build: its number, commit SHA, and version. **Settings → General → Update channel** picks which one Sauron follows; Beta (`stable`) is the default.
   - `RELEASE.v4` (and `RELEASE.v4.sig`), in `builds/<commit>/`, signs the channel, build number, commit SHA, version, archive filename (`sauron-linux-x86_64.tar.gz`), and its SHA-256 hash.
   - `META.v1` (and `META.v1.sig`) separately signs optional release notes (`notes.txt`) and hero banner (`banner.{png,jpg,webp}`), so what the popup shows can change without touching the release record.
   - Copies from before channels read `latest.txt` and older records instead; see [the bridge](../MAINTAINERS.md#the-bridge-since-067-beta).
3. **Anti-downgrade protection**: Because the Ed25519 signature covers the build number (`SAURON_BUILD`, from `github.run_number`), an attacker cannot replay an older signed release.
4. **Atomic replacement & rollback**:
   - Downloads the archive with a strict size limit, verifies its SHA-256 against the signed record, extracts the new binary, and probes it (`--version`) before swapping.
   - Replaces the running executable atomically and launches the new copy with `SAURON_RESTART=1`. If the probe or launch fails, the previous binary stays intact.
   - The old copy then closes as **Turn off Sauron** does: it says it's quitting first (so its closing is never taken for a logout), stops the island (GNOME's banners come back at once), saves what waits, and its window closes. The new copy waits for it to end, up to a minute (`shutdown::RESTART_WAIT`), well past the old copy's slowest exit (syncing the encrypted folders, then its hooks' 10 s limit); it starts the moment the old copy is gone. Only that start waits: the new copy drops `SAURON_RESTART` from its environment, so nothing it starts later inherits it.

---

## 2. In-App Update Popup & Hero Banner (`src/app/banner.rs`, `src/app/view/updates.rs`)

- **Background checks**: Automatically checks for updates every 30 minutes (`Msg::AutoCheckUpdates`) and on demand from **Settings → General → Updates…** without ever blocking locking or quitting.
- **Release notes**: Displays curated bullets from `release/notes.txt` (falling back to commit subjects since the previous `build-*` tag when empty). Dev builds always list their commit subjects since the last dev build.
- **Hero banner decoding** ([`src/app/banner.rs`](../src/app/banner.rs)): Decodes verified PNG/JPEG/WebP banners (rejecting oversized dimensions `> 4096px`), center-crops to `880×252` (about 2x HiDPI for the 460 px sheet), and anti-aliases rounded top corners (`24 px` radius).

---

## 3. Split-Privilege CI/CD Pipeline (`.github/workflows/publish.yml`)

Pushes to `main` and `dev` run a GitHub Actions pipeline designed so signing keys are never exposed to build scripts or third-party crates:

1. **`fmt`** — Runs `cargo fmt --check` (gates the release).
2. **`clippy`** — Runs `cargo clippy --locked --all-targets` alongside the build; it reports, and doesn't block a release.
3. **`build`** *(no secrets)* — Compiles `cargo build --profile dist --locked` with `BEAUCOLD_UPDATE_PUBLIC_KEY`, packages `target/dist/sauron` as `sauron-linux-x86_64.tar.gz` (plus, for stable builds while `LEGACY_UPDATES` is on, the old `beaucold-` and `screenguard-` names), and uploads artifacts. The `dist` profile in `Cargo.toml` is the release profile optimised as one whole program (`lto = "fat"`, `codegen-units = 1`); local `--release` builds skip that and stay quicker.
4. **`test`** *(no secrets)* — Runs `cargo test --locked` with Rust 1.90 at the same time (gates the release).
5. **`publish`** *(no compilation, no cache)* — Downloads the built packages, verifies `BEAUCOLD_UPDATE_SIGNING_KEY` matches the public key, signs `RELEASE.v4` and `META.v1` (and the older records while `LEGACY_UPDATES` is on), creates a GitHub Release tagged `build-<run_number>`, updates the rolling `channel-stable` or `channel-dev` release, uploads to Cloudflare R2, and mirrors pinned face models and the `gocryptfs` tarball by SHA-256.
6. **`prune-caches`** — Deletes build caches the branch no longer uses.

Pushes to `main` publish Beta builds, and pushes to `dev` publish Dev builds: the `publish` job runs only on those two branches. Other branches run only when started by hand (**Run workflow**), and are built and tested, never published.

---

## Code Map

| File | Responsibility |
| --- | --- |
| [`src/updates.rs`](../src/updates.rs) | R2 update check, Ed25519 signature & SHA-256 verification, `RELEASE.v4`/`META.v1` parsing, atomic self-replacement & rollback |
| [`src/app/banner.rs`](../src/app/banner.rs) | Banner decoding, HiDPI center-cropping, rounded top-corner alpha masking, `check_updates`, `check_gocryptfs` |
| [`src/app/update/updates.rs`](../src/app/update/updates.rs) | GUI handlers for manual/auto update checks, downloading, and installing updates |
| [`src/app/view/updates.rs`](../src/app/view/updates.rs) | Update-check sheet and hero-banner "What's new" release sheet |
| [`src/app/welcome.rs`](../src/app/welcome.rs) | Post-update welcome animation state |
| [`src/app/view/welcome/`](../src/app/view/welcome/) | Post-update welcome screen view |
| [`.github/workflows/publish.yml`](../.github/workflows/publish.yml) | Split-privilege CI build, Ed25519 signing, R2 upload, asset mirroring, and GitHub Release workflow |
| [`release/notes.txt`](../release/notes.txt) | Curated user-facing release notes for the next release |
| [`MAINTAINERS.md`](../MAINTAINERS.md) | Maintainer checklist for bumping versions, writing release notes, and creating banners |
