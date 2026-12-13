# Logging, Auditing & Bug Reports

> Back to [Documentation Index](README.md)

Sauron keeps two separate logs with different purposes, plus a sanitized bug-report exporter so users can share diagnostics without ever leaking secrets or private activity.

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

## 2. Encrypted Detailed Log (`src/manik/`, `src/vault/log.rs`)

Records every security event in full detail (including full commands, remote peers, and console activity) in an encrypted, tamper-evident format:

- **Files** (inside `~/.local/share/sauron/`):
  - `index.dat` — Current encrypted log file (rotates at `4 MiB` to `index.old.dat`; automatically renames legacy `manik.txt` / `manik.old.txt` / `manik.head` files on first use).
  - `index.state` — Authenticated head state storing the last sequence number, fingerprint, and start sequence so truncation at the end of the file is detected.
- **Key storage** ([`src/vault/log.rs`](../src/vault/log.rs)): A 32-byte random master key is generated once and stored in Sauron's own locked keyring (never written in plaintext to disk). If the login keyring is locked or missing, Sauron waits silently and checks again every minute. Choose **Settings → General → Help → Encrypted detailed log → Unlock keyring** to request the desktop prompt. Cancelling leaves the log untouched. Sauron buffers up to 1,000 events in memory and writes them when the keyring opens. Quitting before then discards pending events. Unlocking the keyring resumes recording. Viewing the contents still requires vault authentication.
- **Cryptography & tamper detection** ([`src/manik/crypto.rs`](../src/manik/crypto.rs), [`src/manik/writer.rs`](../src/manik/writer.rs), [`src/manik/reader.rs`](../src/manik/reader.rs)):
  - **Encrypt-then-MAC**: Each run writes a header with a fresh random salt and derives per-run encryption (`enc`) and authentication (`mac`) keys via HKDF-SHA256. Each entry is encrypted with **AES-256-CTR** (keyed by sequence number) and tagged with **HMAC-SHA256**.
  - **Hash chain**: Every line carries its sequence number and the SHA-256 fingerprint of the previous line. Deleting, editing, reordering, or truncating lines breaks the chain or head tag and is reported in `Report::problems`.
  - **Failure safety**: If a write fails partway, `Writer` marks the run broken and starts a fresh run with new derived keys on the next write so a keystream is never reused.
- **Viewing & clearing** ([`src/app/update/logs.rs`](../src/app/update/logs.rs)): Viewing or opening the detailed log in an editor requires unlocking with your vault password, phone passkey, or face check. Clearing rotates away and wipes the old log cleanly.

---

## 3. Sanitized Bug Reports (`src/report.rs`)

Users can open a shareable diagnostic text file from **Settings → General → Help → Logs for a bug report**:
- **Location**: Refreshed in place at `~/.local/share/sauron/bug-report.txt` (mode `0600`, no duplicate downloads in `~/Downloads`) and opened in the desktop text editor.
- Includes Sauron version, OS/desktop environment, detector availability, active settings, and app/vault/migration diagnostics.
- **Excludes routine monitoring audits** (`remote_connection`, `ignored_connection`, `foreign_activity`, `screenshot`, `device_on/off`, etc.) since those already live in `audit.log`.
- **Never** includes passwords, face profiles, keyring secrets, or the encrypted detailed log.

---

## Code Map

| File | Responsibility |
| --- | --- |
| [`src/audit.rs`](../src/audit.rs) | Hardened plaintext `AuditLogger`, `flock` synchronization, symlink/FIFO checks, 4 MiB rotation |
| [`src/manik/mod.rs`](../src/manik/mod.rs) | Log constants, `Key`, legacy file renaming, `exists`, `set_aside` |
| [`src/manik/crypto.rs`](../src/manik/crypto.rs) | HKDF key derivation, AES-256-CTR, HMAC-SHA256, SHA-256 fingerprinting, private file I/O |
| [`src/manik/writer.rs`](../src/manik/writer.rs) | `Writer`, `Head`, chain-linked writing, rotation, and fresh-key recovery |
| [`src/manik/reader.rs`](../src/manik/reader.rs) | `Entry`, `Report`, full-log decryption, tamper verification, `render_text` |
| [`src/manik/tests.rs`](../src/manik/tests.rs) | Unit tests for encryption, rotation, tampering, truncation, and keystream safety |
| [`src/vault/log.rs`](../src/vault/log.rs) | Detailed log key management in Sauron's keyring |
| [`src/report.rs`](../src/report.rs) | Sanitized bug report generator |
| [`src/app/update/logs.rs`](../src/app/update/logs.rs) | GUI handlers for opening, retrying, viewing, editing, clearing logs, and saving bug reports |
| [`tests/integration/m1_config_audit_cli.rs`](../tests/integration/m1_config_audit_cli.rs) | Integration tests for `AuditLogger` locking, rotation, and symlink/FIFO hardening |
