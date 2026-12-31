# Logging, Auditing & Bug Reports

> Back to [Documentation Index](README.md)

Sauron keeps one log, the audit log, plus a sanitized bug-report exporter so users can share diagnostics without ever leaking secrets or private activity.

---

## 1. Plaintext Audit Log (`src/audit.rs`)

Used for high-level operational events (config warnings, folder migrations, vault errors, summary detector alerts):
- **Location**: `~/.local/share/sauron/audit.log` (mode `0600` in a `0700` directory).
- **Hardening**:
  - Refuses symlinks on the file, backup file, parent directory, and ancestors.
  - Refuses directories and FIFOs (checked safely without blocking).
  - Tightens loose permissions on existing files.
  - Sanitizes `CR`, `LF`, and `NUL` characters to prevent log injection.
- **Concurrency & rotation**: Coordinates cross-process and multi-threaded writes with `flock`, rotating automatically at `DEFAULT_MAX_BYTES` (`4 MiB`). Connections noticed at the same moment are written together, one line each.
- **Ignored connections are counted, not listed**: connections of ignored hosts (42's telemetry, the Bocal, hosts you ignore in Settings) raise no alert (a wrong VNC password from one still does) and used to get two lines each (opened and closed), most of the log. Now they are counted in memory, and once an hour Sauron writes one line per reason, for example `ignored_connections: [ignored: 42-CRC telemetry] 37 connections in the last 60 min`. What's counted is also written when Sauron stops (quitting, an update's restart, the session ending, `pkill`, Ctrl+C in a terminal, a crash of the window). If the line can't be written (a full disk), the counts are kept and tried again five minutes later. "The last 60 min" counts time the computer was asleep. Real events (alerts, closed connections that were reported, ignored logins and sessions) are written as before, one line each. See [`src/app/update/monitoring/ignored.rs`](../src/app/update/monitoring/ignored.rs).

---

## 2. The Former Encrypted Detailed Log (`src/vault/old_log.rs`)

Earlier versions also kept an encrypted copy of the same events (`index.dat`). The audit log already holds every entry, so it was removed. The first time a newer Sauron starts, it deletes the old log's files first (`index.dat`, `index.old.dat`, `index.state`, `index.unreadable-*.dat`, the earlier `manik.*` names, and any plain-text copies made for reading it), then the log's key from its keyring, once every file is gone. It never asks to unlock the keyring for this: while it's locked, the files still go, a marker (`manik.key-left`) remembers that the key is left, and the next start with the keyring open deletes the key. A file that won't go keeps the key for the next start too. See [`src/vault/old_log.rs`](../src/vault/old_log.rs).

Files in Sauron's data folder are replaced by writing a hidden copy named after the file and the writing process (`.index.state.<pid>` for the old log's state, `.bug-report.txt.tmp.<pid>` for the bug report), then renaming it over the file. A copy left by a write cut short (a crash, a power cut) is deleted when Sauron starts, once the process that wrote it isn't running and it hasn't changed for 5 minutes ([`src/vault/stale_temps.rs`](../src/vault/stale_temps.rs)). Only plain files directly in the data folder and named like such a copy are touched; `manifest.db`, the folders in it and links never are.

---

## 3. Sanitized Bug Reports (`src/report.rs`)

Users can open a shareable diagnostic text file from **Settings → General → Help → Bug report → Open…**:
- **Location**: Refreshed in place at `~/.local/share/sauron/bug-report.txt` (mode `0600`, no duplicate downloads in `~/Downloads`) and opened in the desktop text editor.
- Includes Sauron version, OS/desktop environment, detector availability, active settings, and app/vault/migration diagnostics.
- Says where the island is (**on the top bar**, or **floating** and why it isn't docked), what keeps it off the screen (a tour, an eye break, the lock, no Log time session yet), and how the screens are laid out: each monitor's size and place, GNOME's work areas and the text's DPI.
- **Excludes routine monitoring audits** (`remote_connection`, `foreign_activity`, `screenshot`, `device_on/off`, etc.) and every `ignored_` event (the hourly `ignored_connections` count, `ignored_remote_login`, …) since those already live in `audit.log`.
- **Never** includes passwords, face profiles or keyring secrets.

---

## Code Map

| File | Responsibility |
| --- | --- |
| [`src/audit.rs`](../src/audit.rs) | Hardened plaintext `AuditLogger`, `flock` synchronization, symlink/FIFO checks, 4 MiB rotation |
| [`src/vault/old_log.rs`](../src/vault/old_log.rs) | Deletes the former encrypted detailed log and its keyring key |
| [`src/report.rs`](../src/report.rs) | Sanitized bug report generator |
| [`src/app/desktop_clock/x11/trace.rs`](../src/app/desktop_clock/x11/trace.rs) | The screen layout and the island's place, for the bug report |
| [`src/app/update/logs.rs`](../src/app/update/logs.rs) | GUI handlers for opening the audit log, saving bug reports, and the old log's removal |
| [`tests/integration/m1_config_audit_cli.rs`](../tests/integration/m1_config_audit_cli.rs) | Integration tests for `AuditLogger` locking, rotation, and symlink/FIFO hardening |
