# Encrypted Vault (`gocryptfs` Overlay)

> Back to [Documentation Index](README.md) · See also [VAULT.md](../VAULT.md)

Sauron encrypts user-selected folders **in place** using `gocryptfs` in forward mode. A folder like `~/Private` remains at its usual path: when locked it is an empty mount point (with ciphertext safely stored under `~/.local/share/sauron/vault/sg-<sha256>`), and when unlocked `gocryptfs` mounts the plaintext FUSE view at the original path.

---

## 1. How Enrollment & Import Work

1. **Path validation** ([`src/vault.rs`](../src/vault.rs)): Rejects unsafe paths (root, home itself, symlinks, overlapping protected paths, or control characters).
2. **Space & backup planning** ([`src/vault/space.rs`](../src/vault/space.rs), [`src/vault/backup.rs`](../src/vault/backup.rs)): Estimates encrypted byte size (including block rounding, sparse files, encryption headers, and inode counts) before touching any data, then chooses a backup plan:
   - **Home has room & local disk has room**: Encrypt in place, then move the unencrypted original to local scratch disk (e.g. `/goinfre/<user>`) as a reviewable backup.
   - **Home has room, local disk does not**: Encrypt, verify, then delete the original (requires explicit confirmation).
   - **Home lacks room, local disk has room**: Relocate original to local disk first, then encrypt from there.
   - **Neither has room**: Refuse before making any changes.
3. **Verified copy & atomic exchange** ([`src/vault/overlay/sync.rs`](../src/vault/overlay/sync.rs)):
   - Passes the vault password over a pipe (`-passfile /dev/stdin`) — never on the command line.
   - Copies files into a private mounted view via `rsync`, syncs, remounts, and verifies checksums and metadata.
   - Atomically swaps (`renameat2` `RENAME_EXCHANGE`) the original directory with an empty mount-point directory so the original inode and data stay intact in the backup directory until reviewed or deleted.
4. **Deleted-folder healing** ([`src/vault/overlay/mod.rs`](../src/vault/overlay/mod.rs)): Because a locked folder looks empty, accidental deletion doesn't lose data (ciphertext lives in vault storage). `heal_missing` recreates any deleted mount-point folder (and missing parents) automatically at startup and during periodic ticks.

---

## 2. Mount, Unmount & Process Safety

- **Unlocking** ([`src/vault/overlay/mount.rs`](../src/vault/overlay/mount.rs)): Mounts each registered cipher directory at its original path using `gocryptfs` tagged with `sg-<hash>` so Sauron can uniquely identify its own mounts in `/proc/self/mountinfo`.
- **Locking** ([`src/vault/overlay/mount.rs`](../src/vault/overlay/mount.rs)): Performs a clean FUSE unmount (`fusermount3`/`fusermount`), detects busy folders (`in_use`) and refuses silent data loss if processes still hold files open, and re-applies directory guards (`reguard_locked`).
- **Password rotation** ([`src/vault/overlay/password.rs`](../src/vault/overlay/password.rs)): Rewraps every enrolled directory's `gocryptfs.conf` master key using `gocryptfs -passwd` via staged copies (`rewrap_copy` + `finish_password_change`) so partial failures are recoverable.
- **3-minute in-memory password grace period** ([`src/app/mod.rs`](../src/app/mod.rs), [`src/app/helpers.rs`](../src/app/helpers.rs)):
  - After a typed vault password succeeds, Sauron caches it in RAM (`Zeroizing<String>`) for **3 minutes** so everyday unlocks (Vault folders, protected browsers, Share Vault) don't re-prompt repeatedly during the same session.
  - **Never persisted** to disk or logs, and protected from core dumps/ptrace via `PR_SET_DUMPABLE = 0`.
  - **Strictly bypassed for sensitive actions**: Changing the vault password, Face ID setup/settings/forget, Phone unlock pairing/removal, removing folder encryption, removing all encryption, erasing the vault, and deleting unencrypted backups **always** require re-entering the password.
  - **Immediately zeroized** on clicking **Lock all**, locking your workstation screen, 3-minute timeout, password change, vault reset, quitting Sauron, or clicking `×` on the live `Session · Mm SSs` pill in the Vault header.

---

## 3. Resetting & Removing Encryption

- **Single-folder removal** (`remove_encryption` in [`src/vault/overlay/sync.rs`](../src/vault/overlay/sync.rs)): Checks available space, copies plaintext back to a verified staging directory, atomically exchanges it back into the original path, and removes the cipher store.
- **Remove all encryption** ([`src/vault/reset.rs`](../src/vault/reset.rs)): Verifies the password on the first folder, restores every enrolled folder in turn, then clears settings and saved unlock credentials.
- **Erase vault** ([`src/vault/reset.rs`](../src/vault/reset.rs)): For a forgotten password — requires typing `ERASE`, refuses while any folder is still unlocked, and deletes encrypted storage without touching unencrypted setup backups.

---

## 4. `gocryptfs` Installer & Version Checks

- [`src/vault/installer.rs`](../src/vault/installer.rs) locates `~/.local/share/sauron/bin/gocryptfs` (preferred) or `/usr/bin/gocryptfs`, enforces `MIN_VERSION` (`1.8.0`), and offers one-click installation/updating of the pinned static `gocryptfs` release listed in [`assets/gocryptfs.tsv`](../assets/gocryptfs.tsv) (verified by exact byte size, tarball SHA-256, binary SHA-256, and `--version` output).

---

## Code Map

| File | Responsibility |
| --- | --- |
| [`src/vault.rs`](../src/vault.rs) | Top-level vault API (`Mode`, `VaultOutcome`, path validation, legacy archive recovery, orchestration) |
| [`src/vault/overlay/mod.rs`](../src/vault/overlay/mod.rs) | Cipher store paths, registration, retained backup management, `heal_missing` |
| [`src/vault/overlay/mount.rs`](../src/vault/overlay/mount.rs) | `gocryptfs` mount/unmount, guard permissions, `unlocked_dirs`, `in_use`, `lock_folder` |
| [`src/vault/overlay/sync.rs`](../src/vault/overlay/sync.rs) | `rsync` copy & verification, `RENAME_EXCHANGE`, `enroll`, `import`, `remove_encryption` |
| [`src/vault/overlay/password.rs`](../src/vault/overlay/password.rs) | Atomic vault password rotation across all enrolled directories |
| [`src/vault/overlay/tests.rs`](../src/vault/overlay/tests.rs) | Overlay unit tests (exchange, healing, interrupted moves, import verification) |
| [`src/vault/backup.rs`](../src/vault/backup.rs) | Backup placement policy and local-disk backup tracking |
| [`src/vault/space.rs`](../src/vault/space.rs) | Disk-space, inode, and sparse-file estimation |
| [`src/vault/installer.rs`](../src/vault/installer.rs) | `gocryptfs` discovery, version checking, and pinned binary installer |
| [`src/vault/reset.rs`](../src/vault/reset.rs) | Mount filtering (`our_mounts`), `remove_all`, and `erase` |
| [`src/app/update/vault.rs`](../src/app/update/vault.rs) | GUI state transitions for vault actions, backups, password changes, and reset |
| [`src/app/view/vault.rs`](../src/app/view/vault.rs) | Vault split view and folder/browser inspector UI |
| [`assets/gocryptfs.tsv`](../assets/gocryptfs.tsv) | Pinned `gocryptfs` tarball URL, size, and SHA-256 checksum |
| [`tests/m1_vault.rs`](../tests/m1_vault.rs) | Vault integration & live FUSE round-trip tests |
