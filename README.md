# Sauron

**One app to rule them all. Built for 1337 Rabat.**

Sauron is the Linux desktop app the **PRAXIS community** builds and maintains for people who share the posts at 1337 Rabat. Open it to check your log time, send a project to the next row, find out what just used your microphone, or lock your browser profile before you leave.

1337 Rabat comes first. What goes into Sauron next starts with the people who use it. If there's something you wish your post could do, come tell us. Everyone is welcome.

[Download Sauron for Linux](https://github.com/Praxis-13/Sauron/releases) · [Join the PRAXIS Club Discord](https://discord.gg/jwWfYKFNkX)

## What you can do on your post

### Track your log time

Open **Log time** to see how much time you've logged today, this week, and this month. Each bar in the weekly chart represents a day. Today's timeline shows when your session was in use and when the screen was locked. If you lock your post for lunch, that break is excluded from your total. [Log time guide](docs/log-time.md)

### Send files straight to another post

**Cluster Share** sends files, whole folders, and text directly between posts at local-network speeds. To send a project to a teammate, have them turn on **Receive**. Choose the files on your post, select theirs, and enter their six-digit receive code. They see the offer and can accept it. The transfer is encrypted and travels across the campus network without a cloud upload. [Cluster Share guide](docs/share.md)

### See what's happening in your session

**Monitor** shows a pop-up when Sauron detects a screenshot, screen recording, microphone or camera use, or a remote connection such as SSH, VNC, or RDP. The pop-up tells you what triggered it and, when the system provides them, details such as the program name or remote address. Open the activity feed if you missed the alert. Coverage depends on what Linux and your desktop session expose to your account. [Monitor guide](docs/privacy-watch.md)

### Lock folders and browser profiles

**Vault** uses **gocryptfs** to encrypt folders. Choose a supported browser in the guided setup and Sauron handles its profile directory for you. When you launch the browser through its protected shortcut, Sauron prompts you to unlock it. When you close it, Sauron locks the profile once the folder is free. While unlocked, your browser uses its usual path for history, cookies, and saved passwords. [Vault guide](docs/encrypted-vault.md) · [Browser setup](docs/browser-encryption.md)

Unlock with your **vault password**, pair a **phone passkey** and approve the request on your phone, or set up **face unlock** on a post with a compatible infrared camera. After typing your vault password, an in-memory **3-minute session grace period** lets you unlock folders and browsers without re-typing it (while sensitive actions like changing the password, managing Face/Phone unlock, or removing encryption always re-prompt). Face unlock keeps a copy of the vault password in the desktop keyring. An administrator with root access can read unlocked files on a running post. If setup keeps an original backup on `/goinfre`, that backup is unencrypted. [Unlock methods](docs/unlock-methods.md) · [Backup and recovery](VAULT.md)

### Rest your eyes during long sessions

Open **Eyes** (or use the quick dimming slider on **Home**) to soften screen glare with a click-through dimming coat and optional color tints (Warm, Candle, Cool blue, Soft sage, Rose) without touching hardware display gamma. Turn on the **20-20-20 eye-break reminder** (20, 30, or 40 minutes) for a gentle 20-second look-away countdown that pauses automatically when you lock your post. [Eyes Comfort guide](docs/eyes-comfort.md)

## Run Sauron

On a Linux x86_64 post, download `sauron-linux-x86_64.tar.gz` from the [GitHub releases](https://github.com/Praxis-13/Sauron/releases) page. Its SHA-256 checksum is printed in the release notes: put it in place of `<checksum>` and run the following in the same directory to check the download, extract it, and start Sauron as your own user.

```bash
echo "<checksum>  sauron-linux-x86_64.tar.gz" | sha256sum -c &&
  tar -xzf sauron-linux-x86_64.tar.gz &&
  ./sauron
```

Sauron gives the terminal back right away and keeps running in the background, even after you close the terminal; run `./sauron` again to bring its window forward. To keep it attached to the terminal (to watch its output), run `./sauron --foreground`.

## Report a bug, request a feature, or contribute

**Report bugs directly to the [PRAXIS Club Discord](https://discord.gg/jwWfYKFNkX).** Tell us your Sauron version, what you did, what you expected, and what happened on your post. If a log would help, open **Settings → Logs for a bug report → Open…** (saved at `~/.local/share/sauron/bug-report.txt`) and review the file before sharing it.

**Feature requests belong in the same server.** Describe the task you're trying to do on campus. A concrete example from your row is enough to start a discussion.

**Everyone can contribute.** Try a build, reproduce a bug, improve a guide, or open a pull request. If it's your first contribution, say hello on Discord. To work on the code, use Rust 1.88 or newer and run these checks from the repository root. [Contributor documentation](docs/README.md) · [Release guide](MAINTAINERS.md)

```bash
cargo fmt --check
cargo test -j 2
```

## Credits and license

Maintained by the PRAXIS community for 1337 Rabat. Thanks to SolarianStar and the Sauron contributors. Sauron is released under the [MIT License](LICENSE). The interface uses [Tabler Icons](assets/icons/LICENSE).
