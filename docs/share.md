# Cluster Share (Direct File, Folder & Text Transfer)

> Back to [Documentation Index](README.md) · See also [Encrypted Vault](encrypted-vault.md)

Cluster Share lets two workstations on a 42/1337 campus send files, folders, or text snippets directly over the local network at LAN speed, protected end-to-end by a **zero-knowledge SPAKE2 handshake** and **AES-256-GCM** framing, with optional direct-to-Vault encrypted storage on the receiver.

---

## 1. Peer Discovery (`src/share/discovery.rs`)

- **Same-cluster auto-discovery**: Broadcasts lightweight UDP beacons (`BCSH1 <host> <port> <receiving> [user]`) on port `41337` within the `/16` cluster subnet, expiring stale peers after `PEER_TTL` (`7s`). A post is announced, and answers others, only while its Share page is on screen or Receive is on: not on another page, nor with the window closed. Users can hide their login username in Settings.
- **Cross-cluster discovery**: Posts in other clusters (different `/16` subnets) can be added by campus hostname (e.g. `c1r4p7`), resolved via campus DNS, and queried directly via UDP unicast probes (`BCSH1Q`).
- **Proximity labels**: Classifies discovered posts into `"same row"`, `"cluster <N>"`, or `"local network"` based on campus hostname conventions.

---

## 2. Zero-Knowledge PAKE & Encrypted Transport (`src/share/crypto.rs`)

Every connection is authenticated and encrypted before any metadata (even filenames or sizes) leaves the sender:

1. **SPAKE2 (`Ed25519Group`)**: Sender and receiver run a balanced zero-knowledge password-authenticated key exchange keyed by the receiver's one-time **6-digit PIN** (generated without modulo bias via `OsRng`).
2. **Transcript confirmation**: Both sides derive directional AES-256-GCM keys, 12-byte IV salts, and HMAC-SHA256 confirmation keys via HKDF-SHA256. The receiver proves knowledge of the PIN first; the sender verifies the tag before transmitting its own tag or `FRAME_OFFER` — so a wrong PIN or active MITM never learns a single filename.
3. **Anti-spam & PIN rotation** ([`src/share/mod.rs`](../src/share/mod.rs)): Tracks failed attempts per source IP with exponential backoff (`MAX_IP_BACKOFF_SECS = 60`), caps each IP's contribution (`MAX_BAD_CONTRIBUTION_PER_IP = 2`) so one noisy post cannot Grief-rotate the receiver's PIN, and rotates the PIN after `MAX_BAD_CODES_BEFORE_ROTATE` (`5`) distinct failures. Receive mode also auto-disables after 15 minutes idle (`RECEIVE_IDLE_TIMEOUT`).
4. **Chunked AEAD framing**: Payloads stream in up to `256 KiB` encrypted frames (`AES-256-GCM`), binding a monotonic `u64` frame counter and frame-type byte in AAD to prevent reordering, replay, or truncation.

---

## 3. Transfer Protocol, Resumption & Vault Integration (`src/share/transfer/`)

- **Supported payloads** ([`src/share/transfer/protocol.rs`](../src/share/transfer/protocol.rs)): Single files, recursive directory trees (symlink-free, validated depth and path components), and text snippets (`FRAME_TEXT_BODY`). What a folder has that can't be sent (files or folders you can't read, links, names that aren't text or that the receiver refuses, such as `.lock` or one with a backslash, a chosen folder with nothing in it) is left out, and the sender is told: under the finished transfer, on Home and in the notification (`left_out_text`).
- **Safe staging & resume** ([`src/share/transfer/fs.rs`](../src/share/transfer/fs.rs), [`src/share/transfer/receiver.rs`](../src/share/transfer/receiver.rs)):
  - Incoming files stream into a locked `.sauron-part-<resume_id>` staging directory (`0700`) and finalize into the destination folder using `renameat2(..., RENAME_NOREPLACE)` so existing files are never silently overwritten.
  - A deterministic 16-byte `resume_id` allows interrupted multi-file transfers to verify already-received chunks and resume cleanly on retry. Both posts first read again what was already received, so their time limits grow with its size, by 30 minutes at most (`resume_wait`). Before what arrived is moved to its place, anything else an interrupted try left in the staging directory is deleted: only what this offer named is kept.
- **Empty folders**: sent after the files, one `FRAME_FOLDER` each, inside what was offered and 10,000 at most. A post says in its Accept that it takes them (`+folders`); one with an older Sauron doesn't, and the sender is then told which folders were left out. All folders together are 100,000 at most.
- **Cancel and stalled posts** ([`src/share/transfer/sender.rs`](../src/share/transfer/sender.rs)): A send ends within seconds of Cancel, even when the other post has stopped reading, and by itself after 60 seconds in which it took nothing (`FRAME_IDLE_TIMEOUT`).
- **Several posts at once**: Posts without a saved code are asked for one by one. When one stops receiving or leaves the network meanwhile, a banner names it and the next one is asked for. Posts in other clusters answer only while the Share page is on screen, so one missing just after coming back to the page is still waited for.
- **When a transfer ends**: while Sauron's window isn't in front, a notification says whether it was sent, received or failed, and why. When the island is on, its pill says **Sent** or **Received** instead, and the notification waits on its list; one that failed or left files out always notifies. Cancelled transfers stay quiet.
- **Save folder**: one whose path ends with a space or holds a control character is refused with a message, since `settings.ini` can't keep it. A link is kept as the folder it leads to. An offer is refused only when what's still to come, of it and of the others arriving there, doesn't fit: the part of an interrupted file that's already here counts as here.
- **Vault integration** ([`src/app/update/share/vault_link.rs`](../src/app/update/share/vault_link.rs)): When `share_encrypt_vault` is enabled, received files land directly inside a `gocryptfs`-mounted Vault folder (defaulting to `~/Sauron-Share`), prompting to unlock the Vault first if locked.

---

## Code Map

| File | Responsibility |
| --- | --- |
| [`src/share/mod.rs`](../src/share/mod.rs) | Share background service, TCP listener, `ShareCmd`/`ShareEvent`, rate limiting, idle auto-off |
| [`src/share/crypto.rs`](../src/share/crypto.rs) | `Spake2<Ed25519Group>` handshake, HKDF key schedule, AES-256-GCM frame stream, 6-digit PIN generator |
| [`src/share/discovery.rs`](../src/share/discovery.rs) | UDP broadcast beacons, cross-cluster unicast DNS probes, peer TTL table |
| [`src/share/transfer/mod.rs`](../src/share/transfer/mod.rs) | Transfer limits, chunk constants, default/Vault save directory helpers |
| [`src/share/transfer/protocol.rs`](../src/share/transfer/protocol.rs) | Wire frame types (`FRAME_OFFER`..`FRAME_TEXT_BODY`), `Offer`, `StagedFile`, `compute_resume_id` |
| [`src/share/transfer/fs.rs`](../src/share/transfer/fs.rs) | Symlink-free tree collector, path sanitization, `.sauron-part-*` staging locks, `RENAME_NOREPLACE` |
| [`src/share/transfer/sender.rs`](../src/share/transfer/sender.rs) | Outbound connection, PAKE client, offer negotiation, chunked file/text streaming |
| [`src/share/transfer/receiver.rs`](../src/share/transfer/receiver.rs) | Inbound connection, PAKE server, accept/reject prompt gate, resume & finalization |
| [`src/share/tests.rs`](../src/share/tests.rs) | Unit & loopback tests for crypto, discovery, protocol framing, resumption, and filesystem safety |
| [`src/app/update/share/mod.rs`](../src/app/update/share/mod.rs) | Share UI message router (toggles, peer selection, file/folder/text picking, accept/reject/cancel) |
| [`src/app/update/share/state.rs`](../src/app/update/share/state.rs) | In-app Share state (`ShareUi`, active/completed transfer tracking, peer list) |
| [`src/app/update/share/events.rs`](../src/app/update/share/events.rs) | Handles `ShareEvent` updates from the background Share service |
| [`src/app/update/share/vault_link.rs`](../src/app/update/share/vault_link.rs) | Vault mount checks and auto-unlock flow for encrypted Share destinations |
| [`src/app/view/share/mod.rs`](../src/app/view/share/mod.rs) | Share tab layout, receive PIN card, send composer |
| [`src/app/view/share/peers.rs`](../src/app/view/share/peers.rs) | Nearby cluster peers grid and manual hostname lookup UI |
| [`src/app/view/share/transfers.rs`](../src/app/view/share/transfers.rs) | Incoming offer prompts, live progress bars, and transfer history inspector |
| [`src/app/view/home/share_card.rs`](../src/app/view/home/share_card.rs) | Interactive Share quick-card on the Home dashboard |
| [`src/app/view/home/share_canvas.rs`](../src/app/view/home/share_canvas.rs) | Animated radar/orbit canvas inside the Home Share card |
| [`src/picker.rs`](../src/picker.rs) | Native multi-file and folder chooser dialogs used by Share and Vault |
