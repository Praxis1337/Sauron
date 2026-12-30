# Encrypted Vault (`gocryptfs` Overlay)

> Back to [Documentation Index](README.md) · See also [VAULT.md](../VAULT.md)

Sauron encrypts user-selected folders **in place** using `gocryptfs` in forward mode. A folder like `~/Private` remains at its usual path: when locked it is an empty mount point (with ciphertext safely stored under `~/.local/share/sauron/vault/sg-<sha256>`), and when unlocked `gocryptfs` mounts the plaintext FUSE view at the original path.

Every folder has its own cipher directory, and every **item** (a folder, or a browser with all of its profile folders) is locked, unlocked, added and removed **on its own**: the rest of the vault stays exactly as it is. All items share one vault password.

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
4. **Programs with files open are refused** ([`src/vault/overlay/sync.rs`](../src/vault/overlay/sync.rs), `in_use_error`): whatever the backup plan, a folder is only imported while no program has files open in it. A program still writing would otherwise lose what it wrote after the copy, when the original is swapped out and removed.
5. **Interrupted imports resume, never restart empty**: if a move to the local disk stops after the folder was emptied, its files are in the recorded backup (`.move-sg-<hash>` journal). Adding the folder again resumes that move from the backup; it is never enrolled as a new, empty folder. The journal names the folder, the backup and the computer it's on, so Sauron says where the files are when it starts (status line, activity feed, a notification) and on the Vault page, with **Finish encrypting…**, or which computer to go back to (`unfinished_moves`). Nothing is moved or deleted until you ask. If encrypting fails and the files were put back and checked, the journal goes and the backup stays: the next try starts over. **Delete backup** works for such a folder too, but only when the folder has everything the backup has. `finish_import` likewise never marks a folder imported while its original files are still sitting in it (same inode as `source-id`, not empty): it stops and says where they are.
   - If an import stopped just before the swap, or the folder was written to meanwhile, the original is still in place and is what counts: the encrypted copy is brought up to date from it and checked again, a few times at most (`match_copy`). The original is only read, and keeps its own permissions until the swap. If its files were all deleted meanwhile, the encrypted copy stays as it is.
   - What was saved into the folder during the last check is looked for once more right after the swap, when nothing can write to the original any longer, and before anything is deleted: what's new or newer goes into the encrypted copy first. Only a swap that this Sauron began (the `swapping` marker) gets that look, so a vault from an older version, swapped long ago, never has newer files written over by its old original.
   - With a move to the local disk, the folder itself is what counts until the first of its files is deleted (`untouched` in the move's note). Stopped before that, the next try encrypts the folder as it is now, and the copy on the local disk can be deleted. After that, the copy is what counts, and it's never deleted while the folder lacks anything it has.
   - A folder counts as encrypted only once its files are out of sight. Stopped before the last step, or while encryption is being removed, it reads **Not encrypted**, never **Locked**.
6. **Deleted-folder healing** ([`src/vault/overlay/mod.rs`](../src/vault/overlay/mod.rs)): Because a locked folder looks empty, accidental deletion doesn't lose data (ciphertext lives in vault storage). `heal_missing` recreates any deleted mount-point folder (and missing parents) automatically at startup and with each background reading of the vault's state: every 2 seconds while Sauron's window shows, every 10 seconds while it's hidden, and at once when the window shows again (on one long-lived thread, [`src/app/vault_state.rs`](../src/app/vault_state.rs)).

---

## 2. Per-Item Lock, Unlock & Add

### Unlocking one item
- On the Vault page's right side, a locked item's **Unlock with …** button and the other ways under it (only those set up, the last one used first: `App::unlock_ways`) open **only that item** (`vault::unlock_only`, `overlay::unlock(p, pass, Some(folders))`). The password sheet says "Unlock <item>" and that the other items stay as they are. Every folder asked for must be registered, or nothing is tried.
- **Unlock all** (next to **Lock all** in the Vault header) opens everything, as does the unlock prompt at startup.
- The app remembers the item being unlocked (`App.unlock_only`) only while its own unlock runs: any other sheet opened over it, a finished unlock, or a failed quick unlock forgets it, so the next unlock from anywhere is a normal one.
- **Opening a locked browser** from the app menu (`--browser <id>`) unlocks **only that browser's folders**, then starts it; closing it locks it again. **Share** unlocks only its encrypted save folder. A browser waiting to open launches only once its own folders are open.
- If an item's folders fail to mount part way, the ones just opened are closed again.
- **Unlock all** leaves out a folder whose encryption (or its removal) can't be finished, and says why; asked for by itself, that folder is an error.

### Locking
- A row shows **Open** (amber), **Locked** (green), or **Partly open** (a browser with only some of its folders open). Light runs across it when its state really changes, read from the disk and not from the click, and an open one keeps a faint glow ([`src/app/glow.rs`](../src/app/glow.rs)). When the state can't be read for a moment, rows stay as they were.
- **Lock** on the right side and a browser closing (`lock_folder`) lock one item; **Lock all** locks everything. When programs have files open there, it names them; **Close them and lock** asks them to close and locks as soon as they have, or says after 15 seconds which are still open. Closing them by hand does the same. Locking an item that is already locked is fine and leaves it locked. **Lock all** closes every folder it can, the open ones first: a folder with a problem never keeps another open, and the message names the problem and any folder still unlocked.
- While a browser's folder locks after it closes, Sauron is busy: reopening the browser waits instead of racing the cache cleanup, and it's asked for again once that's done.
- Locking or removing an item is refused while a Share transfer (incoming or outgoing) uses its folder.
- When the desktop session ends (`SIGTERM`/`SIGHUP`, or the display going away), [`src/vault/logout.rs`](../src/vault/logout.rs) flushes the open folders, asks the programs using them to close, and unmounts each as soon as nothing uses it (for about 1.5 s). A browser's caches kept outside its profile are deleted first, as at every lock; see [Browser Encryption](browser-encryption.md).

### Adding folders beside the others
- When folders are already encrypted, the setup guide and **Encrypt folder…** go through `vault::add_folders`: the password is first checked against every encrypted folder (without mounting), then only the new folders are encrypted and opened. Open items stay open (a running browser is never relocked) and locked ones stay locked.
- Locked items don't block adding folders; only an old-style (pre-gocryptfs) vault does, until it is unlocked and moved over.
- If adding fails part way, a folder left closed is guarded again (`reguard_locked`), and whatever did get encrypted is added to the folder list.

---

## 3. Mount, Unmount & Process Safety

- **Unlocking** ([`src/vault/overlay/mount.rs`](../src/vault/overlay/mount.rs)): Mounts each registered cipher directory at its original path using `gocryptfs` tagged with `sg-<hash>` so Sauron can uniquely identify its own mounts in `/proc/self/mountinfo`.
- **Locking** ([`src/vault/overlay/mount.rs`](../src/vault/overlay/mount.rs)): Performs a clean FUSE unmount (`fusermount3`/`fusermount`), detects busy folders (`in_use`) and refuses silent data loss if processes still hold files open, and re-applies directory guards (`reguard_locked`).
- **Crashed mounts**: if a folder's `gocryptfs` dies, its mount stops answering (`ENOTCONN`). `mounted` then looks the folder up by its registered path, so it still counts as open and **Lock** can unmount it; one folder that can't be checked never hides the others (`unlocked_dirs`).
- **Broken folders**: a folder that became unusable where it is (it, or a folder it's in, was replaced by a link or a file) keeps only itself locked. The others still show, open and lock (`recorded`, `usable`); **Unlock all** opens them and says which stays locked. Adding folders and changing the password need every folder in order (`registered`), and a record that can't be read is an error, never "nothing encrypted".
- **Moved while open**: moving a folder that holds an open one takes its mount along, still readable at the new place. Sauron finds it by its tag (`open_elsewhere`), so **Lock all**, locking that item and logging out still close it.
- **Left open by a crash**: when a session ends without Sauron locking a folder (a power cut, a crash, a program still using it at logout), its empty mount point would take files unencrypted. Sauron closes it again at its next start, and at each look at the vault (`seal_left_open`), unless a vault operation is running. One that already has files in it is left as it is, and a refused unlock or lock leaves it open too, so they can be reached: move them out (**Show in Files**), or use **Delete them…**.
- **Delete them…** (`clear_locked_folder`): when files were put in a locked folder, unlocking it stops (`OCCUPIED`) and offers to delete them. It always asks for the folder password, and refuses unless the folder's import finished (`imported`), no encryption removal is in progress (`restore-record`), and there are no mounts or special files inside (`removable_tree`). Links are deleted, never followed, and the encrypted files are never touched. Afterwards only that folder is unlocked. A 3-minute-session unlock that hits this opens the password sheet, so **Delete them…** is one click away.
- **Password rotation** ([`src/vault/overlay/password.rs`](../src/vault/overlay/password.rs)): Rewraps every enrolled directory's `gocryptfs.conf` master key using `gocryptfs -passwd` via staged copies (`rewrap_copy` + `finish_password_change`) so partial failures are recoverable.
- **3-minute in-memory password grace period** ([`src/app/mod.rs`](../src/app/mod.rs), [`src/app/pass_grace.rs`](../src/app/pass_grace.rs)):
  - After a typed vault password succeeds, Sauron caches it in RAM (`Zeroizing<String>`) for **3 minutes** so everyday unlocks (Vault folders, protected browsers, Share Vault) don't re-prompt repeatedly during the same session.
  - **Never persisted** to disk or logs, and protected from core dumps/ptrace via `PR_SET_DUMPABLE = 0`.
  - **Strictly bypassed for sensitive actions**: Changing the vault password, Face ID setup/settings/forget, Phone unlock pairing/removal, removing folder encryption, removing all encryption, erasing the vault, and deleting unencrypted backups **always** require re-entering the password.
  - Works per item too: with the session open, unlocking one item opens just that item at once.
  - **Immediately zeroized** on clicking **Lock all**, locking your workstation screen, 3-minute timeout, password change, vault reset, quitting Sauron, clicking `×` on the live `Session · Mm SSs` pill in the Vault header, or when the remembered password fails.
  - A failure with no sheet open (a session unlock, say) is said at the bottom of the page (`said.rs`).

---

## 4. Resetting & Removing Encryption

- **Removing encryption from items** (`remove_items` in [`src/vault.rs`](../src/vault.rs), Settings → Encryption → **Remove encryption from items**, or **Remove encryption…** in the inspector): choose the browsers and folders to turn back into normal files. Each is restored (`remove_encryption` in [`src/vault/overlay/sync.rs`](../src/vault/overlay/sync.rs): checks space, copies plaintext back to a verified staging directory, atomically exchanges it into the original path, removes the cipher store); every other item stays as it is, open or locked. Pipes and sockets made in the folder while it was open don't stop it: only another file system mounted inside does.
- **Remove all encryption** ([`src/vault/reset.rs`](../src/vault/reset.rs)): Verifies the password on the first folder, restores every enrolled folder in turn, then clears settings and saved unlock credentials. If it stops part way, face and phone unlock follow the folders left, as below.
- **Erase vault** ([`src/vault/reset.rs`](../src/vault/reset.rs)): For a forgotten password — requires typing `ERASE`, refuses while any folder is still unlocked (the locked ones then stay locked), and deletes encrypted storage without touching unencrypted setup backups. If a folder never finished encrypting, it says where that folder's files are, since the note of it goes too.

---

## 5. Phone & Face Unlock When the Folder Set Changes

Phone and face unlock are tied to the exact set of encrypted folders (their key files). When folders are added or removed:
- **Face unlock** is re-bound automatically to the new set, but only when the password just used matches the one it saved (`face::rebind_if_saved`); a wrong password never overwrites it.
- **Phone unlock** can't be re-bound without the phone, so its pairing is removed and Sauron says "pair your phone again in Settings"; no phone button is shown for a broken pairing.
- **Changing the vault password** forgets face unlock's saved password (set it up again), as well as the phone pairing.

See [Unlock Methods](unlock-methods.md).

---

## 6. `gocryptfs` Installer & Version Checks

- [`src/vault/installer.rs`](../src/vault/installer.rs) locates `~/.local/share/sauron/bin/gocryptfs` (preferred) or `/usr/bin/gocryptfs`, recommends at least `MIN_VERSION` (`2.0.0`), and installs or updates the pinned static `gocryptfs` release listed in [`assets/gocryptfs.tsv`](../assets/gocryptfs.tsv) (verified by exact byte size, tarball SHA-256, binary SHA-256, and `--version` output). For anyone with encrypted folders (at the startup check) or opening the setup, a missing copy or one older than the pinned release is replaced without asking, once per run ([`src/app/update/gocryptfs.rs`](../src/app/update/gocryptfs.rs)); a refused copy is left to the user. Until then an older copy still works: `-kernel_cache` (gocryptfs 2.0+) is passed only to a copy that reports 2.x, as gocryptfs 1.8 stops with a usage error on it.

---

## Code Map

| File | Responsibility |
| --- | --- |
| [`src/vault.rs`](../src/vault.rs) | Top-level vault API (`Mode`, `VaultOutcome`, path validation, legacy archive recovery, orchestration, `unlock_only`, `add_folders`, `remove_items`) |
| [`src/vault/overlay/mod.rs`](../src/vault/overlay/mod.rs) | Cipher store paths, registration, retained backup management, `heal_missing` |
| [`src/vault/overlay/mount.rs`](../src/vault/overlay/mount.rs) | `gocryptfs` mount/unmount (all or some folders), guard permissions, `unlocked_dirs`, `in_use`, `lock_folder`, `enroll_and_unlock`, `clear_locked_folder` |
| [`src/vault/overlay/sync.rs`](../src/vault/overlay/sync.rs) | `rsync` copy & verification, `RENAME_EXCHANGE`, `enroll`, `import` (with in-use refusal and move resume), `finish_import`, `remove_encryption` |
| [`src/vault/overlay/moves.rs`](../src/vault/overlay/moves.rs) | The notes of interrupted moves to the local disk: where a folder's files are until its encrypted copy is set up (`unfinished_moves`, `leftover_copies`) |
| [`src/vault/overlay/password.rs`](../src/vault/overlay/password.rs) | Atomic vault password rotation across all enrolled directories |
| [`src/vault/overlay/tests.rs`](../src/vault/overlay/tests.rs) | Overlay unit tests (exchange, healing, import verification), with interrupted moves in `tests/moves.rs` |
| [`src/vault/backup.rs`](../src/vault/backup.rs) | Backup placement policy and local-disk backup tracking |
| [`src/vault/space.rs`](../src/vault/space.rs) | Disk-space, inode, and sparse-file estimation |
| [`src/vault/installer.rs`](../src/vault/installer.rs) | `gocryptfs` discovery, version checking, and pinned binary installer |
| [`src/vault/reset.rs`](../src/vault/reset.rs) | Mount filtering (`our_mounts`), `remove_all`, and `erase` |
| [`src/vault/logout.rs`](../src/vault/logout.rs) | `flush_on_logout`: flushing and unmounting the open folders when the session ends |
| [`src/vault/stale_temps.rs`](../src/vault/stale_temps.rs) | Deleting copies an interrupted write left in Sauron's data folder, at start |
| [`src/app/update/vault.rs`](../src/app/update/vault.rs) | GUI state transitions for vault actions, backups, password changes, and reset |
| [`src/app/view/vault.rs`](../src/app/view/vault.rs) | Vault split view and folder/browser inspector UI, with the page's notices in `vault/notices.rs` |
| [`assets/gocryptfs.tsv`](../assets/gocryptfs.tsv) | Pinned `gocryptfs` tarball URL, size, and SHA-256 checksum |
| [`tests/integration/m1_vault.rs`](../tests/integration/m1_vault.rs) | Vault integration & live FUSE tests (round trip, per-item unlock and add, crashed mount, Clear folder safety, per-item removal) |

Live tests need gocryptfs and `/dev/fuse`, and run in throwaway homes under `/tmp`. They use Sauron's own installed copy of gocryptfs, or the one named by `SAURON_TEST_GOCRYPTFS`; the app's tests (the last command) need that variable set, and `live_space_plans` downloads the pinned release instead. CI runs none of them, and nothing else tests encrypting, resuming or removing with a real gocryptfs mount: run all three before and after a change to the vault.

    cargo test --test integration -- --ignored m1_vault::live_ m1_vault::real_mount_same_path
    cargo test --lib -- --ignored vault::overlay::tests:: live_face_and_phone
    SAURON_TEST_GOCRYPTFS=~/.local/share/sauron/bin/gocryptfs cargo test --bin sauron -- --ignored vault_flows
