# Maintainer Guide — Releases, Changelogs & Update Banners

This guide explains how Sauron releases are built, signed, published to Cloudflare R2, and shown in the in-app **Update available** popup and GitHub Releases.

---

## 1. Quick Release Checklist

Every push to `main` automatically builds, tests, signs, and publishes a new release via [`.github/workflows/publish.yml`](.github/workflows/publish.yml).

Before pushing a release to `main`:

1. **Bump the version** in `Cargo.toml` (e.g. `0.6.2-alpha`) and refresh `Cargo.lock` if dependencies changed (`cargo check`).
2. **Write the changelog** in `release/notes.txt` (see [Writing "What's new"](#2-writing-whats-new-releasenotestxt)).
3. **Add, update, or remove the banner** at `release/banner.png` (see [Update Popup Banners](#3-update-popup-banners-releasebannerpng)).
4. **Format and test locally** with Rust 1.90 or newer. CI tests with 1.90 and builds releases with the latest stable toolchain. Phone unlock requires `libdbus-1-dev` and `libudev-dev`.
   ```bash
   cargo fmt --check
   cargo test --locked
   ```
   > `fmt` gates the publish workflow in CI, so always run `cargo fmt` before pushing.
5. **Showing the What's new tour?** Only for a release worth it: raise `NEWS_REVISION` and change the tour's steps (see "After a big update" in [updates-and-releases.md](docs/updates-and-releases.md)).
6. **Commit and push to `main`**:
   ```bash
   git add Cargo.toml Cargo.lock release/ ...
   git commit -m "Sauron 0.6.2-alpha: short summary"
   git push origin main
   ```
7. **Give `dev` a commit of its own** on top of `main` before pushing it. A commit is published on one channel only, so CI refuses to publish the same one on both.

CI will then run `fmt`, `clippy`, `build --release --locked`, `test --release --locked`, package and Ed25519-sign the release, upload it to Cloudflare R2, update `channels/stable.txt`, and create a GitHub Release tagged `build-<run_number>`.

Pushing to **`dev`** does the same for the **dev channel** (`channels/dev.txt`), without a GitHub Release: testers who chose *Dev* under *Settings → General → Update channel* get it within hours. Protect the `dev` branch on GitHub (changes through pull requests, merged by maintainers only), since every push to it ships to testers. See [Update channels](#update-channels-the-bridge-and-cleanup).

The work is split so the signing key is never on a machine that compiles code:

- **`build`** compiles, tests and packages the release. It has **no secrets**: build scripts, procedural macros and tests from every dependency run here, so a compromised crate could not steal the signing key or the R2 credentials.
- **`publish`** downloads the packaged files, then signs and uploads them. It never runs `cargo build` or `cargo test` and uses no cache.
- Every third-party action is pinned to a full commit SHA (the tag is in a comment). To update one, look up the new tag's commit (`git ls-remote --tags https://github.com/<owner>/<repo>`) and replace the SHA; never go back to a bare `@v2`-style tag.

---

## 2. Writing "What's new" (`release/notes.txt`)

Put user-facing release highlights in **`release/notes.txt`**. The same file powers **both**:
- The **"What's new"** card in Sauron's update card (the first three, two lines each, until **What's new** is pressed).
- The **`## What's new`** section at the top of the GitHub Release (above the per-commit changelog).

### Format rules
- **One bullet per line.** Leading `- `, `* `, or `• ` prefixes are optional and stripped automatically.
- **Comments and blank lines** (lines starting with `#`) are ignored.
- **Limits:** max **16 KB** total; Sauron displays up to **64 lines** in the card's scrollable list. Start a line with `Title: ` to give it a bold title.
- Keep lines short and user-facing (describe what changed for the person at the keyboard, not internal refactors).

### Example `release/notes.txt`
```text
# Sauron 0.6.1-alpha
- Browser encryption: protect your browser's passwords, history and cookies, set up in a few guided steps
- Detectors were optimized: faster and lighter monitoring
```

### Automatic fallback (when `release/notes.txt` is empty or commented out)
If you push a quick fix without updating `release/notes.txt` (or after clearing it back to comments):
- CI automatically collects the commit subjects since the previous `build-*` tag and publishes those as `dist/notes.txt`.
- **Tip:** Remember to clear or replace old entries in `release/notes.txt` before the next release so previous release notes are not carried forward by mistake.

---

## 3. Update Popup Banners (`release/banner.png`)

Sauron's update card uses a **full-bleed hero banner** across its top (`460 × 132` logical px). Its bottom edge fades into the card.

### How to add or replace a banner
Place **one** image file in `release/`:
- `release/banner.png` *(recommended)*
- `release/banner.jpg` (or `.jpeg` — normalized to `banner.jpg` in R2)
- `release/banner.webp`

> Only keep **one** banner file in `release/` at a time. CI fails fast if multiple `release/banner.*` files exist so the wrong image is never shipped accidentally.

### Making the banner
Banners so far follow one style: the indigo background with the ring and orbit from the app icon, the icon on the right, and on the left "SAURON · BY PRAXIS CLUB", the version in large type, a yellow underline, and two short lines about the release. Keep the text to what users notice; never describe how the logs are protected.

### Image guidelines
- **Recommended size:** **`880 × 252` px** or larger, aspect ratio `3.49 : 1`, for sharp rendering on scaled displays.
- **Center-crop safe area:** Sauron scales and center-crops (`cover`) any uploaded dimensions up to `4096 × 4096` px and rounds the top-left and top-right corners automatically. Keep key logos or text away from the top corners, the outer edges and the bottom 12%, which fades.
- **Maximum file size:** **1 MiB** (`1,048,576` bytes). CI rejects larger files.

### How to ship a release *without* a banner
Delete `release/banner.*` (e.g. `git rm release/banner.png`) before pushing. When no banner is published, Sauron automatically shows the card without one.

---

## 4. How Cloudflare R2 & Ed25519 Signing Work

Sauron never trusts unsigned files from R2—even if someone gained write access to the bucket, they could not swap the executable or inject a spoofed banner or phishing text into users' update popups.

### Files published to R2 per build
Every publish run uploads `dist/` to `s3://${R2_BUCKET}/builds/${GITHUB_SHA}/` and then updates the channel's pointer, `channels/stable.txt` or `channels/dev.txt`. The files marked *legacy* are for copies from before channels, and only go out with stable releases while `LEGACY_UPDATES` is `"true"`:

```text
s3://${R2_BUCKET}/
├── channels/{stable,dev}.txt                 # "<build> <commit> <version>" (Cache-Control: no-store)
├── latest.txt                                # Legacy pointer, the same line
├── models/<sha256>/<model>.onnx              # Mirrored face models, listed in assets/face-models.tsv (immutable)
└── builds/<commit>/
    ├── sauron-linux-x86_64.tar.gz          # Current release archive
    ├── sauron-linux-x86_64.tar.gz.sha256
    ├── RELEASE.v4                            # Signed release record (channel, build, commit, version, archive)
    ├── RELEASE.v4.sig                        # Ed25519 signature over RELEASE.v4
    ├── META.v1                               # Signed metadata record (notes + optional banner hashes)
    ├── META.v1.sig                           # Ed25519 signature over META.v1
    ├── notes.txt                             # Cleaned release notes (SHA-256 pinned in META.v1)
    ├── banner.{png,jpg,webp}                 # Optional banner image (SHA-256 pinned in META.v1)
    ├── {beaucold,screenguard}-linux-x86_64.tar.gz  # Legacy pre-rename archives
    ├── SHA256SUMS                            # Legacy checksum
    └── RELEASE.v3, RELEASE.v2, RELEASE       # Legacy records, each with its .sig
```

### Why `META.v1` is separate from the release record
Installed copies before `0.4.6-alpha` strictly expect `RELEASE.v2` to have **exactly 5 lines**. Keeping `RELEASE.v2` untouched and placing notes/banner hashes in `META.v1` + `META.v1.sig` guarantees:
1. Older Sauron installations continue updating cleanly without errors.
2. Newer installations verify `RELEASE.v4` first, then verify `META.v1.sig` with the same baked-in Ed25519 public key, check that `META.v1`'s `build` and `commit` match, and verify the SHA-256 of `notes.txt` and `banner.*` before displaying them.
3. Missing or invalid `META.v1` degrades gracefully (the update is still offered with empty notes and the fallback hero).

### Format of `META.v1`
```text
sauron-meta 1
build 19
commit <40-char git sha>
notes <64-char sha256> notes.txt
banner <64-char sha256> banner.png
```
(`notes` and `banner` lines are each optional.)

---

## Update channels, GitHub Releases, and the R2 bridge

- **GitHub Releases (Beta / `main`).** Every push to `main` publishes a GitHub Release tagged `build-<N>` holding only `sauron-linux-x86_64.tar.gz`; its notes show the banner (from `release/banner.*` in the repo) and the archive's SHA-256. While `BUILD_RECORDS_BRIDGE` is `"true"` (one release, for copies up to 0.6.9-beta that read records from `build-<N>`), it also holds `RELEASE.v4` (+ `.sig`). CI then updates the rolling `channel-stable` release (`channel-dev` for `dev`) with the archive, the signed `RELEASE.v4` / `META.v1` (+ `.sig`), optional `notes.txt` and `banner.*`, and last `stable.txt` (`<build> <commit> <version>`), which the updater follows.
- **R2 updates (`BRIDGE_TO_R2`).** The app checks Cloudflare R2 for updates (`channels/<channel>.txt`, then `builds/<commit>/`); only 0.6.9-beta (build 66) checked GitHub Releases. Keep `BRIDGE_TO_R2: "true"` at the top of `.github/workflows/publish.yml` until `src/updates.rs` reads GitHub Releases. GitHub Releases are still published every build, in the layout that switch will use. `BUILD_RECORDS_BRIDGE` keeps `RELEASE.v4` (+ `.sig`) on `build-<N>` for build 66 copies; set it to `"false"` once they have had time to update.
- **Channel defaults.** New installs and accounts upgrading from settings version 1–3 follow Stable (Beta), including those running a Dev build. Choosing Dev afterward saves the opt-in.
- **Switching channels.** The updater offers the selected channel when its build number exceeds the installed build number. If the channel is behind, the installed copy waits for a higher build.

### The bridge (0.6.7-beta)

Copies from before channels (Sauron up to 0.6.6-beta, BeauCold, ScreenGuard) read `latest.txt` and the old files (`RELEASE.v3`, `RELEASE.v2`, `RELEASE`, the `beaucold-`/`screenguard-` downloads). While `LEGACY_UPDATES: "true"` at the top of `publish.yml`, stable releases still publish all of these, so 0.6.7-beta reaches every old copy. It moves their folders and settings over and follows a channel from then on.

**After 0.6.7-beta is out and checked:**

1. Set `LEGACY_UPDATES: "false"` in the next release. `latest.txt` then stays on the bridge for good: old copies can only ever update to it, and it updates them onward through `channels/stable.txt`. Never delete the bridge's build folder or point `latest.txt` anywhere else.
2. Run **Actions → Clean up old releases** (`cleanup.yml`). It is a dry run unless you type `DELETE` in *confirm*. It deletes every R2 build folder and every GitHub Release and `build-*` tag except the builds named by `latest.txt`, `channels/stable.txt` or `channels/dev.txt`, the newest 20 dev builds, anything you list in *keep*, and anything uploaded in the last six hours. Nothing outside `builds/` is touched.

## 5. GitHub Actions Secrets & Variables

Configure these under **Settings → Secrets and variables → Actions**:

| Name | Kind | Purpose |
| --- | --- | --- |
| `BEAUCOLD_UPDATE_SIGNING_KEY` | Secret | Full contents of the Ed25519 private key (`sauron-update.pem`) |
| `BEAUCOLD_UPDATE_PUBLIC_KEY` | Variable | 64-character lowercase hex Ed25519 public key baked into every release build |
| `R2_ACCESS_KEY_ID` | Secret | Cloudflare R2 S3 API access key ID |
| `R2_SECRET_ACCESS_KEY` | Secret | Cloudflare R2 S3 API secret access key |
| `R2_ENDPOINT` | Variable | Cloudflare R2 S3 endpoint URL (`https://<account>.r2.cloudflarestorage.com`) |
| `R2_BUCKET` | Variable | Cloudflare R2 bucket name |

> **Keep an offline backup of `sauron-update.pem`.** CI verifies on every run that the private secret matches `BEAUCOLD_UPDATE_PUBLIC_KEY`. If the private key is lost, already-installed copies cannot verify future updates and users must reinstall manually.

### Generating a signing keypair (one-time setup)
```bash
openssl genpkey -algorithm ed25519 -out sauron-update.pem
openssl pkey -in sauron-update.pem -pubout -outform DER | tail -c 32 | od -An -v -tx1 | tr -d ' \n'; echo
```

---

## 6. Testing Updates Locally

- **Unit & integration tests (offline):**
  ```bash
  cargo test --locked
  ```
- **Verify a real CI `dist/` artifact locally** (checks `RELEASE.v4`, signature, SHA-256, unpack, and `--version` probe):
  ```bash
  SAURON_DIST=./dist SAURON_TEST_KEY=<64-hex-public-key> \
    cargo test --lib accepts_publish_workflow_output -- --ignored --nocapture
  ```
- **Note on local builds:** Builds compiled without `SAURON_BUILD` (the build number) and `SAURON_UPDATE_KEY` (the public key) refuse to self-update on purpose, so a published release never overwrites your development build. `SAURON_CHANNEL=dev` marks a dev build and `SAURON_VERSION` overrides the version it reports.
- **Live tests** require a real gocryptfs mount or a disposable keyring. See the `#[ignore]` reasons in `tests/integration/m1_vault.rs`. Run the keyring tests inside `dbus-run-session` with a fresh `gnome-keyring-daemon --unlock` and set both `SCREENGUARD_TEST_KEYRING_HOME` and `HOME` to the same temporary folder. To check first-use locking, run `secrets_live_in_saurons_own_keyring_locked_between_uses` on its own before any other test creates the keyring.

---

## 7. Rolling Back a Bad Release

Because releases are strictly ordered by monotonically increasing GitHub Actions `run_number` (`release.build > current`):

- **Recommended rollback:** Revert the bad commit(s) on `main`, update `release/notes.txt`, and push to `main`. CI publishes a newer build number signed with the same key, so users who already updated receive the fix automatically.
- **Emergency stop (before users update):** In Cloudflare R2, overwrite the channel's pointer (`channels/stable.txt` or `channels/dev.txt`) with the previous good `<build> <commit> <version>` line (with `Cache-Control: no-store`). Users still on older builds will stop seeing the bad release immediately. *(Note: users who already upgraded to the higher build number will only move forward once a higher build number is published via `main`.)*

---

## 8. Moving to a New Repository

Installed copies don't know or care which GitHub repository built them: they trust the **signing key** and read **`latest.txt` from R2**. Moving the code to a new or re-created repository keeps everyone updating, as long as these carry over:

1. **The same signing key.** Set `BEAUCOLD_UPDATE_SIGNING_KEY` (secret) and `BEAUCOLD_UPDATE_PUBLIC_KEY` (variable) to the *same* values as before, from your offline backup of `sauron-update.pem`. A new key means every installed copy refuses every future update.
2. **The same R2 bucket.** Set `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY`, `R2_ENDPOINT` and `R2_BUCKET` again. Old builds stay in the bucket under `builds/<commit>/`; delete the ones you no longer want served.
3. **Build numbers that keep going up.** ⚠️ The build number is the GitHub Actions `run_number`, and **a new repository starts again at 1**. Installed copies only accept a build number higher than their own, so they would ignore every release until the new repository's runs pass the last old build (the last one published here was **build 31** or higher; check `latest.txt` in R2). Before the first push to the new repository, add a fixed offset to the build number in `publish.yml` so the first new build is already higher.
4. **Links.** Update the badge and clone URLs in `README.md` if the repository's owner or name changes.
