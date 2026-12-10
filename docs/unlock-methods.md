# Unlock Methods (Phone Passkey & Face Unlock)

> Back to [Documentation Index](README.md) · See also [Encrypted Vault](encrypted-vault.md)

Every encrypted folder can always be unlocked with your vault password. Every method unlocks either **one item** (when started from that item in the Vault inspector, from a browser's app-menu entry, or from Share) or **everything** (Unlock all, the startup prompt). Sauron also supports two passwordless unlock methods with different security boundaries:

1. **Phone Passkey Unlock (Recommended)** — Your folder password is encrypted under a key that **only your phone can release** after biometric/screen-lock approval. Nothing on the workstation can decrypt it without your phone.
2. **Face Unlock (Legacy / Not Recommended)** — Runs an in-process Rust ONNX pipeline over an infrared camera and unlocks a password stored in the desktop Secret Service keyring.

---

## 1. Phone Passkey Unlock (Recommended)

### How It Works
- **Protocol** ([`src/phone.rs`](../src/phone.rs)): Uses `libwebauthn`'s FIDO2/CTAP2 **hybrid transport** (QR code + Bluetooth Low Energy proximity + end-to-end encrypted tunnel).
- **Pairing**: Sauron displays a live QR code ([`src/app/qr.rs`](../src/app/qr.rs)); scanning it on your phone creates a passkey with the **PRF extension** enabled.
- **Key wrapping** ([`src/vault/phone.rs`](../src/vault/phone.rs)):
  - On approval, the phone's PRF extension returns a deterministic 32-byte secret for Sauron's random salt.
  - Sauron derives an encryption key via `HKDF-SHA256(phone_secret, salt)` and encrypts the vault password with **AES-256-GCM**, saving the record to `phone-key` inside the private vault folder.
  - The record is bound to the enrolled folders' key files (`gocryptfs.conf`), so changing the vault password automatically invalidates older phone records.
  - Adding or removing an encrypted folder changes that set too. The phone's secret is needed to re-bind the record, so Sauron removes the pairing instead and says "Folder set changed: pair your phone again in Settings"; the phone button disappears until you pair again.
- **Unlock & autofill** ([`src/app/update/phone.rs`](../src/app/update/phone.rs), [`src/app/view/phone_setup.rs`](../src/app/view/phone_setup.rs)): Works anywhere Sauron asks for the vault password (unlocking folders, opening browsers, viewing the detailed log, or filling the current password when changing it).

---

## 2. Face Unlock (Legacy / Not Recommended)

### Security Note
Unlike phone unlock, face unlock must store the vault password in the desktop keyring so it can unlock folders after a camera check. While your desktop session is unlocked, root or another process running as your user could read that keyring entry. Phone unlock is therefore recommended instead.

### Pure-Rust Recognition Pipeline (`src/face/`)
Face unlock runs completely in-process in Rust (no Python or OpenCV runtime dependencies):
1. **Model management** ([`src/face/models.rs`](../src/face/models.rs)): Downloads the ONNX models once into `~/.local/share/sauron-face/models`, verifying every file against SHA-256 checksums pinned in [`assets/face-models.tsv`](../assets/face-models.tsv) (Sauron R2 mirror first, the pinned origin second). New enrollments use InsightFace's **SCRFD** (`det_500m`, detector) and **ArcFace** (`w600k_r50`, recognizer), which InsightFace shares for non-commercial use; profiles made earlier keep using OpenCV's **YuNet** and **SFace** until the person enrolls again. After its checksum passes, the 174 MB ArcFace download is re-encoded with 16-bit weights and only that 87 MB copy is kept (also pinned by SHA-256, [`src/face/compact.rs`](../src/face/compact.rs)); weights return to 32-bit as the model loads, and fingerprints match the original's to 1.00000 cosine.
2. **Camera capture** ([`src/face/camera.rs`](../src/face/camera.rs)): Captures frames from the infrared camera, converts greyscale/deep pixel formats with row padding, and rejects covered/hazy camera feeds.
3. **Preprocessing & inference**:
   - [`src/face/clahe.rs`](../src/face/clahe.rs) — Contrast-limited adaptive histogram equalization matching OpenCV's reference output.
   - [`src/face/yunet.rs`](../src/face/yunet.rs) — YuNet ONNX face & landmark detection via `tract-onnx`.
   - [`src/face/sface.rs`](../src/face/sface.rs) — Landmark alignment crop (`112×112`) and SFace embedding extraction + cosine similarity matching.
   - [`src/face/scrfd.rs`](../src/face/scrfd.rs) and [`src/face/arcface.rs`](../src/face/arcface.rs) — SCRFD detection and 512-value ArcFace fingerprints (same alignment). tract mishandles SCRFD's runtime-sized `Resize` nodes, so they are loaded as fixed 2× upscales (`load_model_with`).
   - [`src/face/pose.rs`](../src/face/pose.rs) and [`src/face/preview.rs`](../src/face/preview.rs) — Head pose from the five landmarks and the round camera mirror for the guided enrollment, which keeps one fingerprint looking straight ahead and one per head angle (up to 13).
   - [`src/face/npy.rs`](../src/face/npy.rs) — NumPy `.npy` reader/writer for backward compatibility with earlier face profiles.
4. **Keyring storage & legacy migration** ([`src/face/keyring.rs`](../src/face/keyring.rs), [`src/face/gnome_keyring.rs`](../src/face/gnome_keyring.rs), [`src/face/session.rs`](../src/face/session.rs), [`src/vault/face.rs`](../src/vault/face.rs)):
   - Stores both the face profile and saved vault password in Secret Service / Sauron's own locked GNOME Keyring (using 1024-bit DH + HKDF-SHA256 + AES-128-CBC over D-Bus).
   - Automatically migrates legacy `beaucold/vault` and `screenguard/vault` keyring items (both `face-profile` and `face-unlock`) into `sauron/vault` after folder/brand renames so existing enrollments continue working seamlessly.
   - Binds the stored password to the face profile hash and the encrypted folders' key files (`src/vault/face.rs`) and enforces a shared failure limit across unlock/verification attempts.
   - When folders are added or removed with a password that matches the saved one, the binding is updated automatically (`rebind_if_saved`), so face unlock keeps working. A different password never overwrites the saved entry.
   - Changing the vault password forgets the saved password (`forget_after_password_change`); the face profile stays enrolled, and face unlock is enabled again with the new password.

---

## Code Map

| File | Responsibility |
| --- | --- |
| [`src/phone.rs`](../src/phone.rs) | FIDO2/CTAP2 hybrid passkey pairing & PRF assertion (`Job`, `Stage`, `Event`) |
| [`src/vault/phone.rs`](../src/vault/phone.rs) | AES-256-GCM + HKDF-SHA256 `phone-key` record storage and folder binding |
| [`src/app/qr.rs`](../src/app/qr.rs) | In-app QR code canvas renderer |
| [`src/app/update/phone.rs`](../src/app/update/phone.rs) | Phone setup, stale-event filtering, cancellation, and password autofill |
| [`src/app/view/phone_setup.rs`](../src/app/view/phone_setup.rs) | Guided phone passkey setup wizard and live QR/Bluetooth status panel |
| [`src/face/mod.rs`](../src/face/mod.rs) | Face pipeline entry point, ONNX loader, haze detection, profile validation |
| [`src/face/camera.rs`](../src/face/camera.rs) | V4L2 infrared camera capture and pixel format conversion |
| [`src/face/clahe.rs`](../src/face/clahe.rs) | CLAHE contrast normalization |
| [`src/face/yunet.rs`](../src/face/yunet.rs) | YuNet ONNX face detection |
| [`src/face/sface.rs`](../src/face/sface.rs) | SFace alignment and embedding extraction |
| [`src/face/npy.rs`](../src/face/npy.rs) | NumPy `.npy` vector serialization |
| [`src/face/models.rs`](../src/face/models.rs) | Verified ONNX model downloader and cache |
| [`src/face/keyring.rs`](../src/face/keyring.rs) | Secret Service D-Bus keyring client |
| [`src/face/gnome_keyring.rs`](../src/face/gnome_keyring.rs) | Sauron private locked GNOME Keyring D-Bus key exchange |
| [`src/face/session.rs`](../src/face/session.rs) | Keyring session lifecycle and timeouts |
| [`src/vault/face.rs`](../src/vault/face.rs) | Face enrollment, verification, failure limiting, keyring binding, and wipe |
| [`src/app/halo.rs`](../src/app/halo.rs) | Animated Halo ring for face enrollment/verification |
| [`src/app/update/face.rs`](../src/app/update/face.rs) | Face setup, unlock, enroll, and forget message handlers |
| [`src/app/view/face_setup.rs`](../src/app/view/face_setup.rs) | Guided face unlock setup UI |
| [`assets/face-models.tsv`](../assets/face-models.tsv) | Pinned YuNet/SFace model URLs, sizes, and SHA-256 checksums |
| [`tests/fixtures/face/README.md`](../tests/fixtures/face/README.md) | Reference OpenCV test fixtures for CLAHE, alignment, and `.npy` |
