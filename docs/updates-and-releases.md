# Signed Updates & Release Pipeline

> Back to [Documentation Index](README.md) · See also [MAINTAINERS.md](../MAINTAINERS.md)

Sauron updates itself safely from Cloudflare R2 using **Ed25519 cryptographic signatures** and **SHA-256 verification**, with an atomic self-replacement and rollback flow. Local/self-compiled builds without a baked-in release key never auto-update.

---

## 1. Release Verification Model (`src/updates.rs`)

1. **Baked-in public key**: Official CI builds bake `BEAUCOLD_UPDATE_PUBLIC_KEY` (a 32-byte Ed25519 public key) into the binary at compile time.
2. **Signed release records**:
   - `latest.txt` points to the latest build number, commit SHA, and version.
   - `RELEASE.v2` (and `RELEASE.v2.sig`) signs the build number, commit SHA, version, archive filename (`sauron-linux-x86_64.tar.gz`), and its SHA-256 hash.
   - `META.v1` (and `META.v1.sig`) separately signs optional release notes (`notes.txt`) and hero banner (`banner.{png,jpg,webp}`) so older updaters continue verifying `RELEASE.v2` cleanly.
3. **Anti-downgrade protection**: Because the Ed25519 signature covers the build number (`SCREENGUARD_BUILD` / `github.run_number`), an attacker cannot replay an older signed release.
4. **Atomic replacement & rollback**:
   - Downloads the archive with a strict size limit, verifies its SHA-256 against the signed record, extracts the new binary, and probes it (`--version`) before swapping.
   - Replaces the running executable atomically and launches the new copy with `SAURON_RESTART=1`. If the probe or launch fails, the previous binary stays intact.

---

## 2. In-App Update Popup & Hero Banner (`src/app/banner.rs`, `src/app/view/updates.rs`)

- **Background checks**: Automatically checks for updates every 30 minutes (`Msg::AutoCheckUpdates`) and on demand from **Settings → Updates…** without ever blocking locking or quitting.
- **Release notes**: Displays curated bullets from `release/notes.txt` (falling back to commit subjects since the previous `build-*` tag when empty).
- **Hero banner decoding** ([`src/app/banner.rs`](../src/app/banner.rs)): Decodes verified PNG/JPEG/WebP banners (rejecting oversized dimensions `> 4096px`), center-crops to `880×252` (2x HiDPI for the 440 px sheet), and anti-aliases rounded top corners (`24 px` radius).

---

## 3. Split-Privilege CI/CD Pipeline (`.github/workflows/publish.yml`)

Pushes to `main` run a four-stage GitHub Actions pipeline designed so signing keys are never exposed to build scripts or third-party crates:

1. **`fmt`** — Runs `cargo fmt --check` (gates the release).
2. **`clippy`** — Runs `cargo clippy --locked --all-targets` alongside the build.
3. **`build`** *(no secrets)* — Compiles `cargo build --release --locked` with `BEAUCOLD_UPDATE_PUBLIC_KEY`, runs `cargo test --release --locked`, packages `sauron-linux-x86_64.tar.gz` (plus legacy `beaucold-linux-x86_64.tar.gz` and `screenguard-linux-x86_64.tar.gz`), and uploads artifacts.
4. **`publish`** *(no compilation, no cache)* — Downloads the built packages, verifies `BEAUCOLD_UPDATE_SIGNING_KEY` matches the public key, signs `RELEASE.v3`, `RELEASE.v2`, `RELEASE`, and `META.v1`, uploads to Cloudflare R2, mirrors pinned face models and `gocryptfs` tarballs by SHA-256, and creates a GitHub Release tagged `build-<run_number>`.

Working on `dev` or feature branches never triggers `publish` or `github-release` (both are gated by `github.ref == 'refs/heads/main'`).

---

## Code Map

| File | Responsibility |
| --- | --- |
| [`src/updates.rs`](../src/updates.rs) | R2 update check, Ed25519 signature & SHA-256 verification, `RELEASE.v2`/`META.v1` parsing, atomic self-replacement & rollback |
| [`src/app/banner.rs`](../src/app/banner.rs) | Banner decoding, HiDPI center-cropping, rounded top-corner alpha masking, `check_updates`, `check_gocryptfs` |
| [`src/app/update/updates_settings.rs`](../src/app/update/updates_settings.rs) | GUI handlers for manual/auto update checks, downloading, and installing updates |
| [`src/app/view/updates.rs`](../src/app/view/updates.rs) | Update-check sheet and hero-banner "What's new" release sheet |
| [`src/app/welcome.rs`](../src/app/welcome.rs) | Post-update welcome animation state |
| [`src/app/view/welcome.rs`](../src/app/view/welcome.rs) | Post-update welcome screen view |
| [`.github/workflows/publish.yml`](../.github/workflows/publish.yml) | Split-privilege CI build, Ed25519 signing, R2 upload, asset mirroring, and GitHub Release workflow |
| [`release/notes.txt`](../release/notes.txt) | Curated user-facing release notes for the next release |
| [`MAINTAINERS.md`](../MAINTAINERS.md) | Maintainer checklist for bumping versions, writing release notes, and creating banners |
