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
- **Concurrency & rotation**: Coordinates cross-process and multi-threaded writes with `flock`, rotating automatically at `DEFAULT_MAX_BYTES` (`4 MiB`).

---

## 2. The Former Encrypted Detailed Log (`src/vault/old_log.rs`)

Earlier versions also kept an encrypted copy of the same events (`index.dat`). The audit log already holds every entry, so it was removed. The first time a newer Sauron starts with the login keyring open, it deletes the old log's key from its keyring and then its files (`index.dat`, `index.old.dat`, `index.state`, `index.unreadable-*.dat` and the earlier `manik.*` names). It never asks to unlock the keyring for this: while it's locked, the files stay and the next start tries again.

---

## 3. Sanitized Bug Reports (`src/report.rs`)

Users can open a shareable diagnostic text file from **Settings → General → Help → Logs for a bug report**:
- **Location**: Refreshed in place at `~/.local/share/sauron/bug-report.txt` (mode `0600`, no duplicate downloads in `~/Downloads`) and opened in the desktop text editor.
- Includes Sauron version, OS/desktop environment, detector availability, active settings, and app/vault/migration diagnostics.
- **Excludes routine monitoring audits** (`remote_connection`, `ignored_connection`, `foreign_activity`, `screenshot`, `device_on/off`, etc.) since those already live in `audit.log`.
- **Never** includes passwords, face profiles or keyring secrets.

---

## Code Map

| File | Responsibility |
| --- | --- |
| [`src/audit.rs`](../src/audit.rs) | Hardened plaintext `AuditLogger`, `flock` synchronization, symlink/FIFO checks, 4 MiB rotation |
| [`src/vault/old_log.rs`](../src/vault/old_log.rs) | Deletes the former encrypted detailed log and its keyring key |
| [`src/report.rs`](../src/report.rs) | Sanitized bug report generator |
| [`src/app/update/logs.rs`](../src/app/update/logs.rs) | GUI handlers for opening the audit log, saving bug reports, and the old log's removal |
| [`tests/integration/m1_config_audit_cli.rs`](../tests/integration/m1_config_audit_cli.rs) | Integration tests for `AuditLogger` locking, rotation, and symlink/FIFO hardening |
