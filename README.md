<div align="center">

```
 ____                    ____      _     _
| __ )  ___  __ _ _   _ / ___|___ | | __| |
|  _ \ / _ \/ _` | | | | |   / _ \| |/ _` |
| |_) |  __/ (_| | |_| | |__| (_) | | (_| |
|____/ \___|\__,_|\__,_|\____\___/|_|\__,_|
```

# BeauCold

**B.E.A.U. — Cold**
*Background Environment Audit Utility (Cold-State Edition)*

**The community app for people who share computers.**

Built by the community, for the community: privacy you can trust today,
and the everyday tools we're missing, starting with sending files straight to another workstation.

🐧 **Linux only** · 🔓 No admin rights needed · Maintained with ❤️ by the community and [Praxis Club](https://github.com/Praxis-13)

[![Build](https://github.com/Praxis-13/BeauCold/actions/workflows/publish.yml/badge.svg)](https://github.com/Praxis-13/BeauCold/actions/workflows/publish.yml)
[![Release](https://img.shields.io/github/v/release/Praxis-13/BeauCold?include_prereleases&label=release)](https://github.com/Praxis-13/BeauCold/releases)
![Platform](https://img.shields.io/badge/platform-Linux%20x86__64-informational)
![Rust](https://img.shields.io/badge/rust-1.88%2B-orange)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)

</div>

---

## ❓ Why does BeauCold exist?

In school labs, coding campuses, libraries and offices, a lot of us spend our days on computers we don't own. Someone else installed the software and holds the keys, and plenty of everyday things are missing or harder than they should be: keeping your files and browser private, knowing who else is on your machine, moving a file to the person next to you.

**BeauCold isn't a port checker or a single security tool.** It's one community app for everything people on shared computers need, built a piece at a time. Privacy and security came first because they matter most, but the plan is bigger: whatever the community keeps asking for, from sending files across the room to whatever comes next, belongs in BeauCold.

**The person at the keyboard has the right to know when an administrator is looking at their session, whether it's with good intentions, such as checking in for maintenance, or not.**

Everything in BeauCold follows the same rules:

- **Runs as a normal user.** No `sudo`, no root, no admin password. If you can log in, you can use it.
- **Your data stays yours.** Encrypted with a password only you know, never uploaded anywhere, no tracking or telemetry.
- **Never tampers.** It reads what your account is already allowed to read and tells you what it sees. It doesn't block, kill or change anyone else's tools.
- **Open and community-driven.** MIT licensed, maintained by the community and [Praxis Club](https://github.com/Praxis-13), and what gets built next is decided with the people who use it.

---

## 🧭 What's inside

| | What it does | Status |
| --- | --- | --- |
| 👁️ **Privacy watch** | Lets you know when someone else is looking at your session | ✅ Available |
| 🔐 **Encrypted folders** | Keeps chosen folders encrypted at their usual place, unlocked only with your password | ✅ Available |
| 🌐 **Browser encryption** | Protects your browser's passwords, history and cookies, with a guided setup | ✅ Available |
| 📱 **Phone unlock** | Opens your folders by approving on your phone, which acts as a security key. As safe as your password | ✅ Recommended |
| 🙂 **Face unlock** | Opens your folders with your face, but has to keep your password saved on this computer | ⚠️ Not recommended |
| 🔄 **Signed updates** | Updates itself safely; only releases signed by the project are installed | ✅ Available |
| 📤 **Direct file transfer** | Sends files from your workstation straight to another one, at local-network speed | 🚧 Planned, next up |
| 💡 **Your idea here** | Tell us what you need ([see the roadmap](#roadmap)) | 💬 Open |

---

## 🧊 Why "Cold"?

Because it sits quietly in the background, sips CPU, and keeps an icy eye on your post so nothing warms up without you knowing.

*(It watches and warns; it doesn't slam doors for you. Yet.)*

And yes, the name doesn't make much sense. That's the fun part. 😄

---

## ✨ Available today

### 👁️ Privacy watch
- Lets you know when someone else is looking at your session, whoever they are, with an alert on top of everything and a desktop notification.
- Pick a security level: **Relaxed**, **Normal**, **Strict**, or **Custom**.

### 🔐 Encrypted folders
- Keeps the folders you choose encrypted at their usual place, opened only with your password.
- Your original files are checked before anything is replaced, and BeauCold makes sure there's room first.
- Change your password, remove encryption from a folder, or start over whenever you like.

### 🌐 Browser encryption
- A guided setup protects your browser's passwords, history and cookies.
- Works with **Firefox**, **Zen**, **LibreWolf**, **Floorp**, **Waterfox**, **Chrome**, **Chromium**, **Brave**, **Edge**, **Opera** and **Vivaldi**.
- Your browser asks for your password when you open it, and locks again when you close it.

### 📱 Phone unlock (recommended)
- Your phone becomes BeauCold's security key: scan a QR code, approve on your phone, and your folders open.
- **As safe as your password.** Your folder password is saved only in a form that just your phone can open, and only after you approve with your fingerprint, face or screen lock. Nothing on this computer can open your folders without your phone.
- Works anywhere BeauCold asks for your folder password.
- The recommended way to unlock without typing. Your normal password always works too.

### 🙂 Face unlock (not recommended)
- Open your folders and browsers with your face, using an infrared camera.
- **Not recommended any more.** To open your folders without you typing anything, face unlock has to keep your folder password saved on this computer, in a keyring. While you're logged in, an administrator with root, or a program running as you, could take it from there. Phone unlock doesn't have this problem, so use it instead.
- If you already use face unlock, it keeps working. To switch, set up phone unlock, then choose **Forget face** in Settings → Face unlock: it deletes your face profile and the password saved for it.

### 🔄 Signed updates
- Every release is **signed** (Ed25519). BeauCold only installs an update whose signature matches the key built into it, so even someone who took over the download server couldn't push a fake one.
- The signature covers the build number too, so nobody can pass off an old release as a new one.
- Checks the download's **SHA-256** against the signed record, test-runs the new executable, swaps it in, and restarts. If the restart fails, the previous version is put back.
- **Settings → Updates…** shows your version and checks for a new one; new releases show what's new in a pop-up.
- Builds you compile yourself don't update themselves, so a released version never replaces your own build.

### 🧩 Everyday details
- **Liquid Glass look:** frosted, refractive glass panels and headings over a soft ambient backdrop. Without a working GPU, the panels fall back to clean translucent surfaces.
- **One BeauCold at a time:** opening it again brings the running copy to the front.
- Shows its icon in your app menu and file manager, and starts (minimized) when you sign in.

---

<a id="roadmap"></a>

## 🗺️ Roadmap

BeauCold is meant to grow into the toolbox our community needs, one module at a time. Nothing below is in the app yet; these are goals, not promises.

### 📤 Direct file transfer (next up)

Send a file or a whole folder from your workstation straight to someone else's, with no USB stick, no email to yourself and no cloud upload in between.

What we're aiming for:

- **Straight across the local network,** workstation to workstation, so it's as fast as the network allows instead of waiting on an upload and a download.
- **Encrypted from end to end.** Only the person you send to can read it.
- **Nothing arrives uninvited.** The receiver sees who is sending what, and accepts first.
- **Picks up where it left off** if a transfer is interrupted.
- **No admin rights,** like everything else in BeauCold.

### 💡 Ideas we're considering

Ideas, not plans yet. Tell us which ones matter to you:

- Send a quick message or link to another workstation.
- Share a project folder with teammates for the length of a project.
- Carry your BeauCold setup and encrypted folders with you when you change workstations.

### 🤝 Shape what comes next

[Open an issue](https://github.com/Praxis-13/BeauCold/issues) with the tool you're missing, or add a 👍 to an idea you want. Pull requests are welcome too.

---

## 📦 Install

> **Coming from ScreenGuard?** Copies installed before the rename keep updating themselves. Your settings, encrypted storage and face profile move to their new folders automatically the next time BeauCold starts with your folders locked.

### Requirements

> 🐧 **BeauCold is Linux-only.** It relies on Linux-specific pieces (`/proc`, `loginctl`, FUSE, V4L2 cameras), so there is no Windows or macOS version.

- Linux **x86_64** with a graphical desktop
- For encryption: `gocryptfs` (BeauCold can install the verified official 2.7.0 release for you on any x86-64 distro), `rsync` and FUSE
- For updates: `curl`
- For phone unlock: Bluetooth on this computer, an internet connection, and a phone with a recent Android or iOS 18 or later
- For face unlock: an infrared camera and a desktop keyring

### Option 1: download a release
Grab the latest `beaucold-linux-x86_64.tar.gz` and its `beaucold-linux-x86_64.tar.gz.sha256` from the [Releases page](https://github.com/Praxis-13/BeauCold/releases), then:

```bash
sha256sum -c beaucold-linux-x86_64.tar.gz.sha256
```

```bash
tar -xzf beaucold-linux-x86_64.tar.gz
```

```bash
./beaucold
```

### Option 2: build from source
You need Rust 1.88 or newer. If your computer's Rust is older (school posts ship 1.75), install a current one with [rustup](https://rustup.rs) into the local disk, which has more room than your home folder:

```bash
curl --proto '=https' -sSf https://sh.rustup.rs | RUSTUP_HOME=/goinfre/$USER/rustup CARGO_HOME=/goinfre/$USER/cargo sh -s -- -y --no-modify-path
```

```bash
export RUSTUP_HOME=/goinfre/$USER/rustup CARGO_HOME=/goinfre/$USER/cargo PATH=/goinfre/$USER/cargo/bin:$PATH
```

```bash
git clone https://github.com/Praxis-13/BeauCold.git && cd BeauCold
```

```bash
cargo build --release
```

```bash
python3 install-user.py
```

`install-user.py` copies the build to `~/.local/share/beaucold-app/bin/`, adds BeauCold to your app menu, and adds an autostart entry so it starts (minimized) every time you sign in. Still no admin rights needed.

---

## 🚀 Usage

```
beaucold [OPTIONS]

  --gui          Open on the Monitor tab (default)
  --settings     Open on the Settings tab
  --version, -V  Print version and exit
  --help, -h     Print help
```

The app has three tabs:

| Tab | What it's for |
| --- | --- |
| **Monitor** | Live feed of alerts |
| **Vault** | Encrypted folders and browsers: set up, lock and unlock, review backups |
| **Settings** | Security level, custom ports, appearance, encryption, phone unlock, face unlock, password, updates, logs for a bug report |

The window has a sidebar, grouped settings, and its own title bar (double-click it to zoom; drag the corner grip to resize). Animations run only while the window has focus.

> **Note:** logging out does **not** lock your encrypted folders. Use **Lock** in the Vault tab when you're done. Protected browsers lock by themselves when you close them.

---

## 🗂️ Where your files live

| What | Path |
| --- | --- |
| Settings | `~/.config/beaucold/settings.ini` |
| Audit log | `~/.local/share/beaucold/audit.log` |
| Encrypted storage | `~/.local/share/beaucold/vault/` |
| Backups of the originals | `/goinfre/<you>/beaucold-backups/` (this computer only) |
| Installed app | `~/.local/share/beaucold-app/bin/beaucold` |

**Back up the whole `vault/` folder.** Without it, your encrypted files can't be recovered.

For the full details on encrypted folders, see [VAULT.md](VAULT.md).

---

## 🛠️ How it works

```
                ┌──────────────────────────┐
                │      BeauCold GUI        │
                │   (Rust + iced, no GPU)  │
                └──────┬───────────┬───────┘
                       │           │
                       ▼           ▼
   ┌───────────────────────┐   ┌──────────────────────┐
   │    Privacy watch      │   │      Encryption      │
   └──────────┬────────────┘   └──────────────────────┘
              ▼
     alerts + notifications
```

### 🔐 How encryption works

BeauCold doesn't invent its own cryptography. Encryption is done by [gocryptfs](https://github.com/rfjakob/gocryptfs), a widely used encrypted filesystem that has had an independent security audit, and BeauCold manages everything around it.

When BeauCold installs gocryptfs, it uses the official **2.7.0** static release. Its GPG signature was checked against the gocryptfs signing key before the release was pinned, and BeauCold only accepts that exact file (SHA-256 checked). Older copies, like the 1.8.0 Ubuntu 22.04 ships, are offered the update; existing vaults keep working.

**Where things are saved**

| What | Where |
| --- | --- |
| Encrypted data for a folder | `~/.local/share/beaucold/vault/sg-<SHA-256 of the folder's path>/cipher/` |
| Its key file (wrapped master key) | `…/cipher/gocryptfs.conf` |
| The folder you use | its usual place (e.g. `~/Private` or `~/.mozilla`), which is only an empty mount point while locked |
| Backup of the original, after setup | `/goinfre/<you>/beaucold-backups/` (unencrypted, this computer only) |

Your files are never stored in plain text inside your home folder once a folder is encrypted. Unlocking mounts a decrypted view (FUSE) right on the folder's own path, so programs keep using the same paths; locking unmounts it and closes the empty folder (mode `000`) so nothing can write plain files into it while it's locked.

**How it's encrypted** (gocryptfs defaults)

- **File contents:** AES-256-GCM, in 4 KiB blocks, each with its own random 128-bit nonce and authentication tag. Changing, swapping or truncating a block is detected when it's read.
- **File names:** encrypted with AES-256-EME, with a random IV per directory, so the same name looks different in different folders. Very long names are stored hashed.
- **Your password:** turned into a key with **scrypt** (memory-hard, slow to brute-force), which unwraps a random 256-bit master key kept in `gocryptfs.conf`. Changing your password only re-wraps that master key; your files aren't re-encrypted.
- **The password never touches disk or the command line:** it's handed to gocryptfs through a pipe and wiped from BeauCold's memory after use.

**How a folder is set up**

1. Your files are copied into a new encrypted volume through a private mount.
2. The volume is remounted and compared with the original, byte for byte (`rsync` with checksums).
3. Only then is the original swapped out (an atomic rename), and the empty folder becomes the mount point.
4. If anything fails or is interrupted, the original stays where it was, and the next attempt picks up safely.

The unencrypted original then goes to the local disk as a backup (or is deleted, only if you confirm), and BeauCold keeps reminding you until you delete it.

**Browsers** are protected the same way: the whole profile folder becomes an encrypted folder. Caches are left out of the encrypted copy and cleared on lock. BeauCold points the browser's app-menu entries at itself, so opening the browser asks to unlock first, and when the browser closes, its folder is locked again.

**Phone unlock** turns your phone into a security key, with the standard passkey protocol ("hybrid"):

- Pairing saves a BeauCold **passkey** on your phone. BeauCold shows a QR code; the phone scans it, the two find each other over **Bluetooth** (proof the phone is physically near), and they talk through an end-to-end encrypted tunnel relayed by Google's or Apple's server, which can't read it.
- The passkey's **PRF** extension gives back the same 32-byte secret every time, but only after you approve on the phone. BeauCold turns it into a key with HKDF-SHA256 and a random salt, and encrypts your folder password with **AES-256-GCM**. Only that encrypted copy is saved, in `~/.local/share/beaucold/vault/phone-key`, bound to your folders' key files.
- Unlocking asks the phone for the secret, decrypts the password in memory, uses it once and wipes it. Nothing on this computer alone can open your folders: the secret never leaves the phone except, after your approval, for that one use.
- Changing your folder password turns phone unlock off (its saved copy holds the old one); set it up again.

**Face unlock** keeps your folder password in a separate **BeauCold keyring** (GNOME Keyring / Secret Service). That keyring has its own random 32-byte password and stays locked except for the moment BeauCold reads it. Your face is stored there too: as 128 numbers describing it, never a photo. The saved password is bound to the SHA-256 of that face profile and of every `gocryptfs.conf`, so swapping in another face or another vault makes face unlock refuse. Checks use the infrared camera and are limited to a few failed tries before your password is required.

**How secure is it?**

- **Locked:** your data is AES-256 encrypted. Someone who copies your home folder (a backup server, another account, another computer) sees only encrypted names and contents. Without your password, they'd have to brute-force scrypt.
- **Unlocked:** the files are readable by any program running as you, like any normal folder. Lock when you leave.
- **What isn't hidden:** gocryptfs leaves the number of files, their approximate sizes, folder structure and timestamps visible.
- **Root on a running session:** an administrator with root on the computer you're using can read whatever is unlocked, or your keyring while you're logged in. Encryption protects data at rest, not a machine whose owner is watching it live.
- **Phone unlock is as safe as your password:** the only copy of your password on this computer is encrypted with a 256-bit key that only your phone produces, and only after you approve on it. To use it, someone would need your phone, unlocked by you, next to this computer. Once approved, the password is used exactly as if you'd typed it.
- **Face unlock vs phone unlock:** face unlock keeps a copy of your password in the keyring, which root (or a program running as you) can take while you're logged in. Phone unlock stores nothing usable: the password can only be decrypted at the moment you approve on your phone. If administrators are part of your threat model, use phone unlock or your password, not face unlock.
- **The backup on `/goinfre`** is plain files until you delete it.
- **Lost password:** there's no recovery. Back up `~/.local/share/beaucold/vault/` (with every `gocryptfs.conf`); without it, the data can't be decrypted.

---

## 🧪 Development

Run the test suite:

```bash
cargo test
```

Some tests are skipped by default because they need a real FUSE mount or the network. To run the full encrypted-folder round trip on a FUSE-enabled machine:

```bash
cargo test --offline --test m1_vault real_mount_same_path_roundtrip -- --ignored --nocapture
```

Every push to `main` runs the tests, builds a release, signs it, uploads it with its SHA-256 checksum, and publishes a GitHub Release. Code must pass `cargo fmt --check` before a release is published, so run `cargo fmt` before you push. `clippy` warnings are reported but don't block a release.

Releases, changelogs, update banners and the signing key are covered in [MAINTAINERS.md](MAINTAINERS.md).

### 📚 Feature & Codebase Documentation

Detailed feature guides with source-file code maps live in [**`docs/README.md`**](docs/README.md):

- [Architecture & UI](docs/architecture.md)
- [Privacy Watch (Detectors & Alerts)](docs/privacy-watch.md)
- [Log Time (Active Session Tracking & Calibration)](docs/log-time.md)
- [Encrypted Vault (`gocryptfs` Overlay)](docs/encrypted-vault.md)
- [Browser Encryption](docs/browser-encryption.md)
- [Unlock Methods (Phone Passkey & Face Unlock)](docs/unlock-methods.md)
- [Cluster Share (Direct File, Folder & Text Transfer)](docs/share.md)
- [Logging, Auditing & Bug Reports](docs/logging-and-auditing.md)
- [Signed Updates & Release Pipeline](docs/updates-and-releases.md)

---

## 📄 License

BeauCold is released under the [MIT License](LICENSE). Its interface icons come from [Tabler Icons](https://tabler.io/icons), also MIT licensed ([license](assets/icons/LICENSE)). Face unlock downloads its models from BeauCold's mirror of [OpenCV's model zoo](https://github.com/opencv/opencv_zoo), falling back to the zoo itself: YuNet (MIT) and SFace (Apache 2.0).

You're free to use, modify, and share the code, in any project, as long as you **keep the copyright notice crediting SolarianDuck and the BeauCold contributors**. That's all we ask. 🙌

<div align="center">

*Stay cold. Stay aware.* 🧊

Maintained with ❤️ by the community and [Praxis Club](https://github.com/Praxis-13).

</div>
