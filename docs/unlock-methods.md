# Unlock Methods (Phone Passkey & Face Unlock)

> Back to [Documentation Index](README.md) · See also [Encrypted Vault](encrypted-vault.md)

Every encrypted folder can always be unlocked with your vault password. Every method unlocks either **one item** (when started from that item in the Vault inspector, from a browser's app-menu entry, or from Share) or **everything** (Unlock all, the startup prompt). Sauron also supports two passwordless unlock methods with different security boundaries:

1. **Phone Passkey Unlock (Recommended)** — Your folder password is encrypted under a key that **only your phone can release** after biometric/screen-lock approval. Nothing on the workstation can decrypt it without your phone.
2. **Face Unlock (Legacy / Not Recommended)** — Runs an in-process Rust ONNX pipeline over an infrared camera and unlocks a password stored in the desktop Secret Service keyring.

---

## 1. Phone Passkey Unlock (Recommended)

### How It Works
- **Protocol** ([`src/phone.rs`](../src/phone.rs)): Uses `libwebauthn`'s FIDO2/CTAP2 **hybrid transport** (QR code + Bluetooth Low Energy proximity + end-to-end encrypted tunnel).
- **Pairing**: Sauron first checks the folder password against every encrypted folder, so a wrong one never leaves a useless passkey on the phone. Then it displays a live QR code ([`src/app/qr.rs`](../src/app/qr.rs)); scanning it on your phone creates a passkey with the **PRF extension** enabled.
- **Key wrapping** ([`src/vault/phone.rs`](../src/vault/phone.rs)):
  - On approval, the phone's PRF extension returns a deterministic 32-byte secret for Sauron's random salt.
  - Sauron derives an encryption key via `HKDF-SHA256(phone_secret, salt)` and encrypts the vault password with **AES-256-GCM**, saving the record to `phone-key` inside the private vault folder.
  - The record is bound to the enrolled folders' key files (`gocryptfs.conf`), so changing the vault password automatically invalidates older phone records.
  - Adding or removing an encrypted folder changes that set too. The phone's secret is needed to re-bind the record, so Sauron removes the pairing instead and says "Folder set changed: pair your phone again in Settings"; the phone button disappears until you pair again.
- **Unlock & autofill** ([`src/app/update/phone.rs`](../src/app/update/phone.rs), [`src/app/view/ask/phone.rs`](../src/app/view/ask/phone.rs)): Works anywhere Sauron asks for the vault password (unlocking folders, opening browsers, or filling the current password when changing it). To change the password, in Face unlock's settings and for anything that can't be undone, it only fills the field: the button is still pressed by hand (`phone_may_answer`). **Cancel** ends the request and closes the connection to the phone. When the phone doesn't answer, the same page says why, and **Try again** shows a new code.

---

## 2. Face Unlock (Legacy / Not Recommended)

### Security Note
Unlike phone unlock, face unlock must store the vault password in the desktop keyring so it can unlock folders after a camera check. While your desktop session is unlocked, root or another process running as your user could read that keyring entry. Phone unlock is therefore recommended instead.

### Pure-Rust Recognition Pipeline (`src/face/`)
Face unlock runs completely in-process in Rust (no Python or OpenCV runtime dependencies):
1. **Model management** ([`src/face/models.rs`](../src/face/models.rs)): Downloads the ONNX models once into `~/.local/share/sauron-face/models`, verifying every file against SHA-256 checksums pinned in [`assets/face-models.tsv`](../assets/face-models.tsv) (Sauron R2 mirror first, the pinned origin second). New enrollments use InsightFace's **SCRFD** (`det_500m`, detector) and **ArcFace** (`w600k_r50`, recognizer), which InsightFace shares for non-commercial use; profiles made earlier keep using OpenCV's **YuNet** and **SFace** until the person enrolls again, and the new models aren't downloaded for them. After its checksum passes, the 174 MB ArcFace download is re-encoded with 16-bit weights and only that 87 MB copy is kept (also pinned by SHA-256, [`src/face/compact.rs`](../src/face/compact.rs)); weights return to 32-bit as the model loads, and fingerprints match the original's to 1.00000 cosine.
   Models are loaded for each face job (enroll, unlock or another face check, preparing the models) and dropped when it ends. Loading ArcFace briefly peaks near 580 MiB, and glibc would otherwise keep 250 to 370 MiB of that freed memory in the worker thread for the rest of the session (measured; about 20 MiB is left after the trim), so every face job ends with `malloc_trim` ([`src/face/memory.rs`](../src/face/memory.rs)), errors included.
   For a profile made with the older models, the Vault page shows **Enroll your face again**. **Enroll** gets the new models first, then forgets the old face (with the folder password) and opens the guided setup, which turns face unlock on again; until then the folder password unlocks. **Not now** hides the card for good (`face_again_dismissed`).
2. **Camera capture** ([`src/face/camera.rs`](../src/face/camera.rs)): Captures frames from the infrared camera, converts greyscale/deep pixel formats with row padding, and rejects covered/hazy camera feeds.
3. **Preprocessing & inference**:
   - [`src/face/clahe.rs`](../src/face/clahe.rs) — Contrast-limited adaptive histogram equalization matching OpenCV's reference output.
   - [`src/face/yunet.rs`](../src/face/yunet.rs) — YuNet ONNX face & landmark detection via `tract-onnx`.
   - [`src/face/sface.rs`](../src/face/sface.rs) — Landmark alignment crop (`112×112`) and SFace embedding extraction + cosine similarity matching.
   - [`src/face/scrfd.rs`](../src/face/scrfd.rs) and [`src/face/arcface.rs`](../src/face/arcface.rs) — SCRFD detection and 512-value ArcFace fingerprints (same alignment). tract mishandles SCRFD's runtime-sized `Resize` nodes, so they are loaded as fixed 2× upscales (`load_model_with`).
   - [`src/face/pose.rs`](../src/face/pose.rs) and [`src/face/preview.rs`](../src/face/preview.rs) — Head pose from the five landmarks and the round camera mirror for the guided enrollment, which keeps one fingerprint looking straight ahead and one per head angle (up to 13).
   - [`src/face/npy.rs`](../src/face/npy.rs) — NumPy `.npy` reader/writer for backward compatibility with earlier face profiles.
4. **Keyring storage & legacy migration** ([`src/face/keyring.rs`](../src/face/keyring.rs), [`src/face/gnome_keyring.rs`](../src/face/gnome_keyring.rs), [`src/face/session/`](../src/face/session/), [`src/vault/face.rs`](../src/vault/face.rs)):
   - Stores both the face profile and saved vault password in Secret Service / Sauron's own locked GNOME Keyring (using 1024-bit DH + HKDF-SHA256 + AES-128-CBC over D-Bus).
   - A secret earlier versions kept in the login keyring (always open while signed in) moves into Sauron's own keyring the first time Sauron reads it on the person's behalf, making that keyring then if there is none yet. The copy in the login keyring goes only once the moved one reads back the same; a moved copy that doesn't is removed again, so the copy in the login keyring stays the one read. A read in the background never makes a keyring and leaves it where it is.
   - The move never stands in the way of the read. If making Sauron's keyring or moving the secret fails, the read still returns the secret from the login keyring, where it stays, and a warning is printed to standard error. Sauron tries again in its next run, not on each unlock, so nothing is added to and deleted from the login keyring every time. On a keyring service that can't hold a separate Sauron keyring (KWallet's or KeePassXC's Secret Service), the secret stays in the login keyring the same way, without a warning.
   - Automatically migrates legacy `beaucold/vault` and `screenguard/vault` keyring items (both `face-profile` and `face-unlock`) into `sauron/vault` after folder/brand renames so existing enrollments continue working seamlessly.
   - Face unlock first checks whether the login keyring is locked without asking for anything (`login_locked`). If it is, it stops there with `KEYRING_LOCKED` instead of letting the desktop's password dialog open before the camera; only **Unlock…**, behind **Fix face unlock…** on the unlock question, opens that dialog (`unlock_login`). That question can be left while the dialog waits.
   - **Reset keyring** (`reset_login_keyring`) is the second page of that question, behind **I don't know it**: someone who still knows the old password loses nothing by unlocking instead. It asks for the folder password, renames the locked `login.keyring` to `login.keyring.sauron-backup-<time>`, checks that the keyring service let go of it (else it goes back), and starts face unlock over like `reset_face`. GNOME makes a new login keyring at the next login.
   - Sauron's own keyring opens with a password kept in the login keyring. If that is lost (the login keyring was reset), nothing opens it, so **Forget face** fails and enrolling again is refused. **Reset face unlock** (`reset_face`) asks for the folder password, deletes Sauron's keyring without opening it (GNOME Keyring allows that without asking, even while locked) and clears the enrolled marker.
   - Binds the stored password to the face profile and to the encrypted folders' key files, with a SHA-256 of each in front of it (`v2 <face> <folders>`, [`src/vault/face/guard.rs`](../src/vault/face/guard.rs)), and enforces a shared failure limit across unlock/verification attempts. Values from earlier versions (one hash over both) are still read, and saved in the new form once they match.
   - When folders are added or removed with a password that matches the saved one, the binding is updated automatically (`rebind_if_saved`), so face unlock keeps working. A different password never overwrites the saved entry.
   - Changing the vault password forgets the saved password (`forget_after_password_change`); the face profile stays enrolled, and face unlock is enabled again with the new password.

### Noticing a Changed Face
The saved face is checked while Sauron runs, whether or not anyone uses face unlock ([`src/vault/face/guard.rs`](../src/vault/face/guard.rs), [`src/app/face_changed.rs`](../src/app/face_changed.rs)).
- **When**: at startup, before and after every camera check, and within a second or two of any write to Sauron's own keyring file (inotify on `~/.local/share/keyrings`). A keyring that is locked or busy, or a folder that can't be watched, is looked at again after a minute. A check never opens a dialog, and reads the keyring without holding the vault's lock; what it then has to change is over within 1.5 seconds, so it never holds up locking your folders.
- **What counts as changed**: a profile that matches neither the hash saved with the password nor the one Sauron remembers from this run, or a profile that is gone while its password is still there. What can't be read, or is empty after a power loss, is never called changed.
- **What happens**: the saved password is deleted, `FACE_CHANGED` goes in the audit log, `~/.local/share/sauron-face/changed` keeps it across restarts, and the app says **Your saved face was changed**, with a notification when its window isn't in front. Face unlock stays off until the changed face is forgotten or reset with the folder password. Sauron can't tell a swap from damage or a restored backup, and doesn't claim to.
- **Only a face with proof gets the password**: enrolled in this run, or matching what was saved with the password. Turning face unlock on in a later run than the enrolment therefore takes enrolling again (`NOT_SURE`): someone could have added their own face beside yours meanwhile, and the camera would still accept you.
- **Testing it**: `tests/manual/face_change_private_session.sh` swaps, removes and restores the face in a real GNOME Keyring of its own, and kills Sauron and the keyring service at random moments. It never touches yours.
- **The limit**: a program that can already read the open keyring can read the folder password itself, and while Sauron is closed it could replace the face and its hash together. No copy of the hash sealed with the folder password is kept: it would give anyone who copies the disk another thing to guess the password against, and wouldn't stop such a program.

### What the Person Sees
- **Unlocking** ([`src/app/view/modals/face.rs`](../src/app/view/modals/face.rs), drawn by [`src/app/halo.rs`](../src/app/halo.rs)): the unlock sheet becomes only the face check while it runs. The face icon starts out of focus over a soft light and gets sharper. Recognised, it comes into focus and melts into a tick ("It's you") while the folders open; not recognised, it goes back out of focus. The animation never holds the unlock up: once the folders are open the app has moved on, and what is left of the sheet (`halo::Leaving`) is only a picture that a click, Esc or any other popup sends away. With GNOME's animations off, or with the window not in front, there is none of it.
- **Use password** stops the camera (`session::stop`) and goes back to the password field, which can be typed in at once. A check stopped after it had compared a picture still counts as a failed try, so stopping can't be used to try forever.
- **Setup** ([`src/app/view/face_setup.rs`](../src/app/view/face_setup.rs)): four steps, one thing at a time: what face unlock is, the models, the face, the folder password. The models download and the camera start by themselves when their step opens; **Cancel** stops either.

### Matching, Learning and Failed Tries
- **Matching** ([`src/face/session/verify.rs`](../src/face/session/verify.rs), thresholds in [`src/face/mod.rs`](../src/face/mod.rs)): a face check looks for up to 6 seconds once the camera shows. It passes after three matching pictures in a row and fails after three misses. ArcFace profiles count a picture as matching at a cosine similarity of 0.40 or more; one picture at 0.60 or more is enough on its own, but only against a face you **enrolled**, never against a learned look. SFace profiles (made before ArcFace) keep the earlier rules: 0.50, always three in a row, and nothing learned.
- **Learning a look** ([`src/face/session/miss.rs`](../src/face/session/miss.rs), [`src/vault/face.rs`](../src/vault/face.rs)): when an ArcFace check fails although **at least two** pictures were 0.40 or closer to a face you enrolled (the "anchor floor", equal to the threshold), the closest one is kept in memory. If you then unlock with the folder password within 2 minutes, Sauron asks **"Was this you?"** and shows the picture the infrared camera took. The picture and the fingerprint live only in memory, and are forgotten on No, after 5 minutes, when the screen locks, after a suspend, or when Sauron quits. What is wiped when dropped: the kept fingerprint, the kept picture (including the one the question shows: iced is handed that copy itself, not a duplicate), and the buffers the picture is cut and brightened in. What is only freed, not wiped: the infrared camera frames the picture and fingerprint come from, the face models' working memory and the fingerprint each picture gives before the closest one is copied out, and the copy the window's renderer makes to draw the picture (the GPU texture and the buffer that uploads it, or the software renderer's pixels), which goes once the question closes. Neither the camera code, the models nor iced offer a way to wipe those. Only Yes adds the look (at most 3 learned looks; the oldest goes, the enrolled ones never do). Learned looks are always measured against the enrolled faces, never against each other, so learning can't drift toward someone else, and a learned look always needs three matching pictures in a row.
- **Profiles that learned looks under earlier rules**: earlier builds learned looks down to 0.38 from the enrolled face (below a normal match) and let them unlock on one picture. Such a profile keeps working, but a learned look below 0.40 from every enrolled face is ignored when matching, and no learned look unlocks on one picture any more. When the saved count of learned looks can't be trusted, the last rows that could have been learned (up to 3) are treated as learned. Nothing is rewritten in the keyring; enrolling again (Forget face, then enroll) starts a clean profile.
- **A camera that shows nothing** ([`src/face/session/camera_wait.rs`](../src/face/session/camera_wait.rs)): Sauron waits up to 30 seconds and can't see a cover, so it says what the camera did. "Hidden" is only for a camera that went missing, or whose light worked and then went off or showed haze. A camera that sends no pictures, or whose infrared light never comes on, gets its own message, and is first closed for 3 seconds (so it switches off) and opened again, once in a check. The bug report has one line on the last check since Sauron started ([`trace.rs`](../src/face/session/trace.rs)): camera model and firmware, numbers of pictures, lit and hazy ones, their brightness, and the last error. No picture is kept.
- **Failed tries**: after 5 failed face checks in a row face unlock pauses until the folder password is used once. Only a check that compared a face with your profile counts. A camera that is off, hidden or used by another app, or face models that can't be downloaded or loaded, don't count and say what went wrong. Hiding the camera after faces were already compared still counts.

### Downloading and Tidying the Models
- The download uses curl with a 15-second connection limit and fails when the server sends less than 1 KB a second for 30 seconds (a stalled server), instead of waiting out the 10-minute limit. The mirror is tried first, then the origin.
- **Cancel** in the setup's download step stops the download at once. What already arrived (`.download-<model>-partial`) is kept, so the next try carries on from there.
- Once the enrolled profile is an ArcFace one (the `enrolled` marker says `arcface-r50`), the old YuNet and SFace models (about 39 MB) are deleted from the models folder, right after enrolling and at every start. Nothing is deleted while an old unencrypted `face.npy` profile is still waiting to move into the keyring, or when the marker can't be read; downloads in progress are kept.

---

## Code Map

| File | Responsibility |
| --- | --- |
| [`src/phone.rs`](../src/phone.rs) | FIDO2/CTAP2 hybrid passkey pairing & PRF assertion (`Job`, `Stage`, `Event`) |
| [`src/vault/phone.rs`](../src/vault/phone.rs) | AES-256-GCM + HKDF-SHA256 `phone-key` record storage and folder binding |
| [`src/app/qr.rs`](../src/app/qr.rs) | In-app QR code canvas renderer |
| [`src/app/update/phone.rs`](../src/app/update/phone.rs) | Phone setup, stale-event filtering, cancellation, and password autofill |
| [`src/app/view/ask/phone.rs`](../src/app/view/ask/phone.rs) | Phone unlock's setup, and the page that follows the phone from the code to its approval |
| [`src/face/mod.rs`](../src/face/mod.rs) | Face pipeline entry point, ONNX loader, haze detection, profile validation |
| [`src/face/camera.rs`](../src/face/camera.rs) | V4L2 infrared camera capture and pixel format conversion |
| [`src/face/clahe.rs`](../src/face/clahe.rs) | CLAHE contrast normalization |
| [`src/face/yunet.rs`](../src/face/yunet.rs) | YuNet ONNX face detection |
| [`src/face/sface.rs`](../src/face/sface.rs) | SFace alignment and embedding extraction |
| [`src/face/npy.rs`](../src/face/npy.rs) | NumPy `.npy` vector serialization |
| [`src/face/models.rs`](../src/face/models.rs) | Verified ONNX model downloader and cache (stall limit, cancel) |
| [`src/face/memory.rs`](../src/face/memory.rs) | Gives the models' freed memory back to the system after each face job |
| [`src/face/keyring.rs`](../src/face/keyring.rs) | Secret Service D-Bus keyring client |
| [`src/face/gnome_keyring.rs`](../src/face/gnome_keyring.rs) | Sauron private locked GNOME Keyring D-Bus key exchange |
| [`src/face/session/`](../src/face/session/) | One camera session: the model pipeline (`pipeline.rs`), enrollment (`enroll.rs`), verification (`verify.rs`), near-miss learning (`miss.rs`) and waiting for a busy camera (`camera_wait.rs`) |
| [`src/vault/face/guard.rs`](../src/vault/face/guard.rs) | Whether the saved face is still the one Sauron saved, and the watch on the keyring file |
| [`src/app/face_changed.rs`](../src/app/face_changed.rs) | When the saved face is checked, and when its warning shows |
| [`src/vault/face.rs`](../src/vault/face.rs) | Face enrollment, verification, failure limiting, "Was this you?", keyring binding, model clean-up, and wipe |
| [`src/app/halo.rs`](../src/app/halo.rs) | What a face check looks like: the icon that comes into focus, its light, and the band round the enrollment mirror |
| [`src/app/update/face.rs`](../src/app/update/face.rs) | Face setup, unlock, enroll, and forget message handlers |
| [`src/app/view/face_setup.rs`](../src/app/view/face_setup.rs) | Guided face unlock setup UI |
| [`assets/face-models.tsv`](../assets/face-models.tsv) | Pinned face model URLs (SCRFD, ArcFace, YuNet, SFace), sizes, and SHA-256 checksums |
| [`tests/fixtures/face/README.md`](../tests/fixtures/face/README.md) | Reference OpenCV test fixtures for CLAHE, alignment, and `.npy` |
