//! Phone unlock's record: your folder password, encrypted with a key only
//! your phone can give back (its passkey's PRF secret, see `crate::phone`).
//!
//! The record (`phone-key` in the private vault folder) holds the passkey's
//! id, a random salt, and the password encrypted with AES-256-GCM under
//! HKDF-SHA256(phone secret, salt). Without the phone's approval it can't be
//! decrypted, so unlike face unlock, nothing on this computer can open your
//! folders by itself. The record is also bound to your folders' key files:
//! after a password change it refuses, and phone unlock is set up again.
use super::*;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};

const FILE: &str = "phone-key";
const HEADER: &str = "sauron-phone 1";

/// Shown when the record no longer matches the folders.
pub const STALE: &str = "Your folder password or folders changed since phone unlock was set up. Use your password, then set up your phone again in Settings.";

fn record(p: &AppPaths) -> PathBuf {
    p.vault_dir.join(FILE)
}

/// What's saved.
struct Record {
    credential: Vec<u8>,
    salt: [u8; 32],
    binding: String,
    nonce: [u8; 12],
    sealed: Vec<u8>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

fn read(p: &AppPaths) -> Result<Record> {
    let path = record(p);
    let damaged = || "Phone unlock's record is damaged. Set up your phone again.".to_string();
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(NOT_SET_UP.to_string()),
        Err(_) => return Err(damaged()),
    };
    let m = file.metadata().map_err(|_| damaged())?;
    if !m.is_file() || m.len() > 64 * 1024 || m.uid() != unsafe { libc::geteuid() } {
        return Err(damaged());
    }
    let mut text = String::new();
    io::Read::read_to_string(&mut io::Read::take(file, 64 * 1024 + 1), &mut text).map_err(err)?;
    if text.len() > 64 * 1024 {
        return Err(damaged());
    }
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) {
        return Err(damaged());
    }
    let mut field = |name: &str| -> Result<String> {
        let line = lines.next().ok_or_else(damaged)?;
        line.strip_prefix(name)
            .and_then(|rest| rest.strip_prefix(' '))
            .map(str::to_owned)
            .ok_or_else(damaged)
    };
    let credential = unhex(&field("credential")?).ok_or_else(damaged)?;
    let salt = unhex(&field("salt")?)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(damaged)?;
    let binding = field("binding")?;
    let nonce = unhex(&field("nonce")?)
        .and_then(|n| n.try_into().ok())
        .ok_or_else(damaged)?;
    let sealed = unhex(&field("password")?).ok_or_else(damaged)?;
    Ok(Record {
        credential,
        salt,
        binding,
        nonce,
        sealed,
    })
}

fn write(p: &AppPaths, r: &Record) -> Result<()> {
    private_tree(p)?;
    let text = format!(
        "{HEADER}\ncredential {}\nsalt {}\nbinding {}\nnonce {}\npassword {}\n",
        hex(&r.credential),
        hex(&r.salt),
        r.binding,
        hex(&r.nonce),
        hex(&r.sealed)
    );
    let temporary = p.vault_dir.join(format!(".{FILE}-{}", unique()));
    let mut f = private_file(&temporary)?;
    f.write_all(text.as_bytes())
        .and_then(|_| f.sync_all())
        .map_err(err)?;
    fs::rename(&temporary, record(p)).map_err(err)?;
    sync_dir(&p.vault_dir)
}

/// Shown when phone unlock isn't set up.
pub const NOT_SET_UP: &str = "Phone unlock isn't set up.";

/// Whether phone unlock is set up.
pub fn enrolled(p: &AppPaths) -> bool {
    record(p).is_file()
}

/// What to ask the phone for: the passkey and the salt.
pub fn request(p: &AppPaths) -> Result<(Vec<u8>, [u8; 32])> {
    let r = read(p)?;
    Ok((r.credential, r.salt))
}

/// A new random salt, for pairing a phone.
pub fn new_salt() -> Result<[u8; 32]> {
    let mut salt = [0u8; 32];
    File::open("/dev/urandom")
        .and_then(|mut f| io::Read::read_exact(&mut f, &mut salt))
        .map_err(err)?;
    Ok(salt)
}

/// The encryption key from the phone's secret.
fn cipher(secret: &[u8; 32], salt: &[u8; 32]) -> Aes256Gcm {
    let mut key = Zeroizing::new([0u8; 32]);
    hkdf::Hkdf::<Sha256>::new(Some(salt), secret)
        .expand(b"sauron phone unlock v1", key.as_mut())
        .expect("32 bytes is a valid HKDF-SHA256 length");
    Aes256Gcm::new_from_slice(key.as_ref()).expect("a 32-byte key")
}

/// The record's fixed parts, authenticated with the password.
fn context(credential: &[u8], salt: &[u8; 32], binding: &str) -> Vec<u8> {
    let mut aad = HEADER.as_bytes().to_vec();
    for part in [credential, salt.as_slice(), binding.as_bytes()] {
        aad.extend_from_slice(&(part.len() as u64).to_be_bytes());
        aad.extend_from_slice(part);
    }
    aad
}

/// The encrypted folders' key files, hashed: they change with the password.
fn binding(p: &AppPaths) -> Result<String> {
    let mut hash = Sha256::new();
    for path in face::directories(p)? {
        let config = overlay::store(p, &path).join("cipher/gocryptfs.conf");
        hash.update(Sha256::digest(fs::read(config).map_err(err)?));
    }
    Ok(format!("{:x}", hash.finalize()))
}

/// Whether `pass` is the folder password, asked before a phone is paired.
pub fn check_password(p: &AppPaths, pass: &str) -> Result<()> {
    let _lock = operation_lock(p)?;
    face::check_password(p, &face::directories(p)?, pass)
}

/// Save `pass` (checked against every encrypted folder first) so that only
/// the paired phone's `secret` opens it.
pub fn set_up(
    p: &AppPaths,
    pass: &str,
    credential: &[u8],
    salt: [u8; 32],
    secret: &[u8; 32],
) -> Result<()> {
    let _lock = operation_lock(p)?;
    let dirs = face::directories(p)?;
    face::check_password(p, &dirs, pass)?;
    let binding = binding(p)?;
    let mut nonce = [0u8; 12];
    nonce.copy_from_slice(&new_salt()?[..12]);
    let sealed = cipher(secret, &salt)
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: pass.as_bytes(),
                aad: &context(credential, &salt, &binding),
            },
        )
        .map_err(|_| "Couldn't encrypt the password.".to_string())?;
    write(
        p,
        &Record {
            credential: credential.to_vec(),
            salt,
            binding,
            nonce,
            sealed,
        },
    )
}

/// The folder password, from the phone's `secret`.
pub fn password(p: &AppPaths, secret: &[u8; 32]) -> Result<Zeroizing<String>> {
    let r = read(p)?;
    if binding(p)? != r.binding {
        return Err(STALE.into());
    }
    let plain = cipher(secret, &r.salt)
        .decrypt(
            Nonce::from_slice(&r.nonce),
            Payload {
                msg: &r.sealed,
                aad: &context(&r.credential, &r.salt, &r.binding),
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| {
            "That isn't the phone set up for Sauron, or its passkey changed. Use your password, then set up your phone again.".to_string()
        })?;
    // Checked in place: a failed `String::from_utf8` would hand back an
    // unwiped copy of the secret.
    std::str::from_utf8(&plain)
        .map(|s| Zeroizing::new(s.to_owned()))
        .map_err(|_| "Phone unlock's record is damaged. Set up your phone again.".into())
}

/// Stop phone unlock. Needs the folder password, like forgetting a face.
pub fn forget(p: &AppPaths, pass: &str) -> Result<()> {
    let _lock = operation_lock(p)?;
    face::authorize(p, pass)?;
    forget_unchecked(p)
}

/// After the folder password changed, the record holds the old one: remove it.
pub fn forget_after_password_change(p: &AppPaths) -> Result<()> {
    forget_unchecked(p)
}

/// Remove the record without asking (the vault is gone anyway).
pub(crate) fn forget_unchecked(p: &AppPaths) -> Result<()> {
    match fs::remove_file(record(p)) {
        Ok(()) => sync_dir(&p.vault_dir),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(err(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_password_opens_only_with_the_same_phone_secret() {
        let home = std::env::temp_dir().join(format!("bc-phone-{}", unique()));
        fs::create_dir_all(&home).unwrap();
        let p = AppPaths::from_home(home.clone());
        private_tree(&p).unwrap();
        let salt = new_salt().unwrap();
        let secret = [7u8; 32];
        let binding = String::from("no folders");
        let mut nonce = [0u8; 12];
        nonce.copy_from_slice(&new_salt().unwrap()[..12]);
        let sealed = cipher(&secret, &salt)
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: b"correct horse",
                    aad: &context(b"cred", &salt, &binding),
                },
            )
            .unwrap();
        write(
            &p,
            &Record {
                credential: b"cred".to_vec(),
                salt,
                binding: binding.clone(),
                nonce,
                sealed,
            },
        )
        .unwrap();
        assert!(enrolled(&p));
        let r = read(&p).unwrap();
        assert_eq!(request(&p).unwrap(), (b"cred".to_vec(), salt));
        let open = |secret: &[u8; 32]| {
            cipher(secret, &r.salt)
                .decrypt(
                    Nonce::from_slice(&r.nonce),
                    Payload {
                        msg: &r.sealed,
                        aad: &context(&r.credential, &r.salt, &r.binding),
                    },
                )
                .ok()
        };
        assert_eq!(open(&secret).unwrap(), b"correct horse");
        assert!(open(&[8u8; 32]).is_none(), "another phone's secret fails");
        // The password is never on disk in the clear.
        let text = fs::read_to_string(record(&p)).unwrap();
        assert!(!text.contains("correct") && !text.contains(&hex(b"correct horse")));

        // Bound to the folders' key files: changing a key file makes the record stale.
        let folder = home.join("Private");
        let store = overlay::store(&p, &folder);
        fs::create_dir_all(store.join("cipher")).unwrap();
        fs::write(store.join("path"), folder.to_string_lossy().as_bytes()).unwrap();
        fs::write(store.join("cipher/gocryptfs.conf"), b"key-v1").unwrap();
        let bound = super::binding(&p).unwrap();
        let sealed = cipher(&secret, &salt)
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: b"correct horse",
                    aad: &context(b"cred", &salt, &bound),
                },
            )
            .unwrap();
        write(
            &p,
            &Record {
                credential: b"cred".to_vec(),
                salt,
                binding: bound,
                nonce,
                sealed,
            },
        )
        .unwrap();
        assert_eq!(&*password(&p, &secret).unwrap(), "correct horse");
        assert!(password(&p, &[8u8; 32]).is_err());
        fs::write(store.join("cipher/gocryptfs.conf"), b"key-v2").unwrap();
        assert_eq!(password(&p, &secret).unwrap_err(), STALE);

        forget_unchecked(&p).unwrap();
        assert!(!enrolled(&p));
        let decoy = home.join("decoy");
        fs::write(&decoy, b"x").unwrap();
        std::os::unix::fs::symlink(&decoy, record(&p)).unwrap();
        assert!(read(&p).is_err());
        fs::remove_dir_all(&home).unwrap();
    }
}
