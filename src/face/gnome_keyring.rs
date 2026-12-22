//! BeauCold's own GNOME keyring: a separate keyring holding face unlock's
//! secrets, protected by a random password and kept locked except for the
//! moment BeauCold reads or writes it.
//!
//! The Secret Service standard has no way for a program to unlock a keyring
//! without asking the person, so this uses GNOME Keyring's own interface for
//! that (`CreateWithMasterPassword`, `UnlockWithMasterPassword`). Other
//! keyrings (KWallet, KeePassXC) don't have it; BeauCold then keeps the
//! secrets in the default keyring as before.
//!
//! The keyring's password travels over D-Bus encrypted, the same way the
//! Secret Service encrypts secrets: a Diffie-Hellman exchange
//! (`dh-ietf1024-sha256-aes128-cbc-pkcs7`) gives a session key, and the
//! password is sent AES-128-CBC encrypted under it. Otherwise any program
//! listening on the session bus could read it.
use num_bigint::BigUint;
use std::collections::HashMap;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zeroize::Zeroizing;

/// The label Sauron's keyring is found by (plus the pre-rename BeauCold label
/// so existing enrolled keyrings keep opening without re-enrollment).
pub const LABEL: &str = "Sauron";
pub const LEGACY_LABEL: &str = "BeauCold";
const ALGORITHM: &str = "dh-ietf1024-sha256-aes128-cbc-pkcs7";
const GNOME: &str = "org.gnome.keyring.InternalUnsupportedGuiltRiddenInterface";

/// RFC 2409's second Oakley group (1024-bit MODP), as the Secret Service
/// specification requires for this algorithm.
const PRIME: [u8; 128] = [
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xC9, 0x0F, 0xDA, 0xA2, 0x21, 0x68, 0xC2, 0x34,
    0xC4, 0xC6, 0x62, 0x8B, 0x80, 0xDC, 0x1C, 0xD1, 0x29, 0x02, 0x4E, 0x08, 0x8A, 0x67, 0xCC, 0x74,
    0x02, 0x0B, 0xBE, 0xA6, 0x3B, 0x13, 0x9B, 0x22, 0x51, 0x4A, 0x08, 0x79, 0x8E, 0x34, 0x04, 0xDD,
    0xEF, 0x95, 0x19, 0xB3, 0xCD, 0x3A, 0x43, 0x1B, 0x30, 0x2B, 0x0A, 0x6D, 0xF2, 0x5F, 0x14, 0x37,
    0x4F, 0xE1, 0x35, 0x6D, 0x6D, 0x51, 0xC2, 0x45, 0xE4, 0x85, 0xB5, 0x76, 0x62, 0x5E, 0x7E, 0xC6,
    0xF4, 0x4C, 0x42, 0xE9, 0xA6, 0x37, 0xED, 0x6B, 0x0B, 0xFF, 0x5C, 0xB6, 0xF4, 0x06, 0xB7, 0xED,
    0xEE, 0x38, 0x6B, 0xFB, 0x5A, 0x89, 0x9F, 0xA5, 0xAE, 0x9F, 0x24, 0x11, 0x7C, 0x4B, 0x1F, 0xE6,
    0x49, 0x28, 0x66, 0x51, 0xEC, 0xE6, 0x53, 0x81, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
];

/// Bytes from the kernel's random number generator.
pub fn random(n: usize) -> Result<Zeroizing<Vec<u8>>, String> {
    use std::io::Read;
    let mut bytes = Zeroizing::new(vec![0; n]);
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|e| format!("No random numbers available: {e}"))?;
    Ok(bytes)
}

/// A fresh random keyring password: 32 random bytes, written as hex.
pub fn new_password() -> Result<Zeroizing<String>, String> {
    let bytes = random(32)?;
    // Written straight into a wiped string of the right size: no copies of
    // the password left behind in freed memory.
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = Zeroizing::new(String::with_capacity(64));
    for b in bytes.iter() {
        out.push(char::from(HEX[usize::from(b >> 4)]));
        out.push(char::from(HEX[usize::from(b & 15)]));
    }
    Ok(out)
}

/// The AES key both sides derive from a Diffie-Hellman exchange: the shared
/// number, big-endian and padded to 128 bytes, through HKDF-SHA256 with no
/// salt and no info.
/// `None` when the other side's public value is outside 2..=p-2: 0, 1 and
/// p-1 would give a shared secret anyone can guess.
fn session_key(private: &BigUint, their_public: &BigUint) -> Option<[u8; 16]> {
    let prime = BigUint::from_bytes_be(&PRIME);
    let two = BigUint::from(2u32);
    if *their_public < two || *their_public > &prime - &two {
        return None;
    }
    let shared = their_public.modpow(private, &prime);
    let bytes = Zeroizing::new(shared.to_bytes_be());
    let mut padded = Zeroizing::new(vec![0; 128 - bytes.len().min(128)]);
    padded.extend_from_slice(&bytes);
    let mut key = [0; 16];
    hkdf::Hkdf::<sha2::Sha256>::new(None, &padded)
        .expand(&[], &mut key)
        .expect("16 bytes is a valid HKDF-SHA256 length");
    Some(key)
}

fn encrypt(key: &[u8; 16], iv: &[u8; 16], data: &[u8]) -> Vec<u8> {
    use aes::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyIvInit};
    cbc::Encryptor::<aes::Aes128>::new(key.into(), iv.into()).encrypt_padded_vec_mut::<Pkcs7>(data)
}

#[cfg(test)]
fn decrypt(key: &[u8; 16], iv: &[u8; 16], data: &[u8]) -> Option<Vec<u8>> {
    use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
    cbc::Decryptor::<aes::Aes128>::new(key.into(), iv.into())
        .decrypt_padded_vec_mut::<Pkcs7>(data)
        .ok()
}

/// An encrypted Secret Service session on one D-Bus connection. GNOME only
/// accepts a secret on the connection whose session encrypted it.
struct Session {
    connection: zbus::Connection,
    path: OwnedObjectPath,
    key: Zeroizing<[u8; 16]>,
}

impl Session {
    async fn open() -> Result<Self, String> {
        let connection = zbus::Connection::session()
            .await
            .map_err(|e| e.to_string())?;
        let private = BigUint::from_bytes_be(&random(128)?);
        let public = BigUint::from(2u32).modpow(&private, &BigUint::from_bytes_be(&PRIME));
        let reply = connection
            .call_method(
                Some("org.freedesktop.secrets"),
                "/org/freedesktop/secrets",
                Some("org.freedesktop.Secret.Service"),
                "OpenSession",
                &(ALGORITHM, Value::from(public.to_bytes_be())),
            )
            .await
            .map_err(|e| e.to_string())?;
        let (output, path): (OwnedValue, OwnedObjectPath) =
            reply.body().deserialize().map_err(|e| e.to_string())?;
        let theirs: Vec<u8> = output.try_into().map_err(|_| "Unexpected keyring reply")?;
        if theirs.len() > PRIME.len() {
            return Err("Unexpected keyring reply".into());
        }
        let key = Zeroizing::new(
            session_key(&private, &BigUint::from_bytes_be(&theirs))
                .ok_or("The keyring sent an unsafe session key")?,
        );
        Ok(Self {
            connection,
            path,
            key,
        })
    }

    /// A secret in the Secret Service's `(oayays)` form, encrypted.
    fn secret(&self, value: &[u8]) -> Result<(OwnedObjectPath, Vec<u8>, Vec<u8>, String), String> {
        let iv: [u8; 16] = random(16)?.as_slice().try_into().expect("16 bytes");
        Ok((
            self.path.clone(),
            iv.to_vec(),
            encrypt(&self.key, &iv, value),
            "text/plain".into(),
        ))
    }

    async fn gnome(
        &self,
        method: &str,
        body: &(impl serde::Serialize + zbus::zvariant::DynamicType),
    ) -> Result<zbus::Message, String> {
        self.connection
            .call_method(
                Some("org.freedesktop.secrets"),
                "/org/freedesktop/secrets",
                Some(GNOME),
                method,
                body,
            )
            .await
            .map_err(|e| match e {
                zbus::Error::MethodError(name, ..)
                    if name.as_str() == "org.freedesktop.DBus.Error.UnknownMethod"
                        || name.as_str() == "org.freedesktop.DBus.Error.UnknownInterface" =>
                {
                    UNSUPPORTED.to_string()
                }
                e => e.to_string(),
            })
    }
}

/// The keyring service has no GNOME interface; use the default keyring.
pub const UNSUPPORTED: &str = "This keyring can't hold a separately locked Sauron keyring.";

/// Create Sauron's keyring, protected by `password`. It starts unlocked.
pub async fn create(password: &str) -> Result<OwnedObjectPath, String> {
    let session = Session::open().await?;
    let properties = HashMap::from([(
        "org.freedesktop.Secret.Collection.Label",
        Value::from(LABEL),
    )]);
    let reply = session
        .gnome(
            "CreateWithMasterPassword",
            &(properties, session.secret(password.as_bytes())?),
        )
        .await?;
    reply.body().deserialize().map_err(|e| e.to_string())
}

/// Unlock Sauron's keyring with its password, without asking the person.
pub async fn unlock(collection: &OwnedObjectPath, password: &str) -> Result<(), String> {
    let session = Session::open().await?;
    session
        .gnome(
            "UnlockWithMasterPassword",
            &(collection.clone(), session.secret(password.as_bytes())?),
        )
        .await
        .map(|_| ())
        .map_err(|e| {
            if e == UNSUPPORTED {
                e
            } else {
                format!("Sauron's keyring didn't open ({e}).")
            }
        })
}

/// Delete a keyring with everything in it. GNOME Keyring does this without
/// asking, even while it's locked; a service that wants to ask the person
/// is told no, and the keyring stays.
pub async fn delete(collection: &OwnedObjectPath) -> Result<(), String> {
    let connection = zbus::Connection::session()
        .await
        .map_err(|e| e.to_string())?;
    let service = Some("org.freedesktop.secrets");
    let reply = connection
        .call_method(
            service,
            collection,
            Some("org.freedesktop.Secret.Collection"),
            "Delete",
            &(),
        )
        .await
        .map_err(|e| format!("Sauron's keyring couldn't be deleted ({e})."))?;
    let prompt: OwnedObjectPath = reply.body().deserialize().map_err(|e| e.to_string())?;
    if prompt.as_str() == "/" {
        return Ok(());
    }
    let _ = connection
        .call_method(
            service,
            &prompt,
            Some("org.freedesktop.Secret.Prompt"),
            "Dismiss",
            &(),
        )
        .await;
    Err("Sauron's keyring couldn't be deleted: the keyring service wants to ask first.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_of_the_exchange_derive_the_same_key() {
        let prime = BigUint::from_bytes_be(&PRIME);
        let g = BigUint::from(2u32);
        let a = BigUint::from_bytes_be(&random(128).unwrap());
        let b = BigUint::from_bytes_be(&random(128).unwrap());
        let (pa, pb) = (g.modpow(&a, &prime), g.modpow(&b, &prime));
        assert_eq!(session_key(&a, &pb), session_key(&b, &pa));
        assert_ne!(session_key(&a, &pb), Some([0; 16]));
        assert!(session_key(&a, &pb).is_some());
    }

    #[test]
    fn weak_public_values_from_the_keyring_are_refused() {
        let prime = BigUint::from_bytes_be(&PRIME);
        let a = BigUint::from_bytes_be(&random(128).unwrap());
        for weak in [
            BigUint::from(0u32),
            BigUint::from(1u32),
            &prime - BigUint::from(1u32),
            prime.clone(),
            &prime + BigUint::from(5u32),
        ] {
            assert_eq!(session_key(&a, &weak), None);
        }
        assert!(session_key(&a, &BigUint::from(2u32)).is_some());
    }

    #[test]
    fn secrets_round_trip_through_aes_cbc_with_padding() {
        let key = [7; 16];
        let iv = [9; 16];
        for len in [0, 1, 15, 16, 17, 64] {
            let data = vec![0xAB; len];
            let sealed = encrypt(&key, &iv, &data);
            assert_eq!(sealed.len(), (len / 16 + 1) * 16);
            assert_ne!(sealed, data);
            assert_eq!(decrypt(&key, &iv, &sealed).unwrap(), data);
        }
        assert!(decrypt(&[8; 16], &iv, &encrypt(&key, &iv, b"secret")) != Some(b"secret".to_vec()));
    }

    #[test]
    fn passwords_are_long_and_fresh() {
        let a = new_password().unwrap();
        let b = new_password().unwrap();
        assert_eq!(a.len(), 64);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(*a, *b);
    }
}
