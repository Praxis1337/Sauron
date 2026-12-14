//! Face unlock's secrets in the desktop keyring (Secret Service over D-Bus):
//! the folder password, with the same item and behaviour as the earlier
//! Python helper so saved passwords keep working, and the face profile.
//!
//! The keyring encrypts both at rest with the login password and opens them
//! only while that person is signed in.
//!
//! Secrets cross D-Bus encrypted (Diffie-Hellman session, AES-128-CBC), the
//! same as Python's `secretstorage`, and never appear on a command line.
use super::gnome_keyring;
use secret_service::{Collection, EncryptionType, Error, SecretService};
use std::collections::HashMap;
use zeroize::Zeroizing;

// Unit tests use the in-memory keyring below instead of the real one.
#[cfg_attr(test, allow(dead_code))]
const CONTENT_TYPE: &str = "text/plain";
pub const NOT_SET_UP: &str = "Set up face unlock in Settings first.";
pub const NO_PROFILE: &str = "No face is enrolled. Set up face unlock in Settings.";
pub const NO_LOG_KEY: &str = "The detailed log's key isn't in the keyring.";
/// More than one different copy of a secret: which one is right can't be
/// told, so nothing is replaced or rotated because of it.
pub const DUPLICATE: &str =
    "The keyring holds two different copies of a Sauron secret. Nothing was changed.";

/// The one secret among the copies found. Identical copies (left by a
/// write that ran twice) are the same secret; different ones are an error,
/// never "missing", so the detailed log is never set aside over them.
fn one_of(copies: Vec<Zeroizing<Vec<u8>>>) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
    let mut copies = copies.into_iter();
    let Some(first) = copies.next() else {
        return Ok(None);
    };
    if copies.all(|c| *c == *first) {
        Ok(Some(first))
    } else {
        Err(DUPLICATE.into())
    }
}

/// What a keyring item holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// The folder password, bound to the face profile and folders.
    Password,
    /// The enrolled face profile (a `.npy` vector of one or more 128-number
    /// fingerprints).
    Profile,
    /// The key of the encrypted detailed log (index.dat).
    LogKey,
}

impl Kind {
    fn purpose(self) -> &'static str {
        match self {
            Kind::Password => "face-unlock",
            Kind::Profile => "face-profile",
            Kind::LogKey => "manik-key",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Kind::Password => "Sauron directory password",
            Kind::Profile => "Sauron face profile",
            Kind::LogKey => "Sauron detailed log key",
        }
    }
    fn missing(self) -> &'static str {
        match self {
            Kind::Password => NOT_SET_UP,
            Kind::Profile => NO_PROFILE,
            Kind::LogKey => NO_LOG_KEY,
        }
    }
}
pub const LOCKED: &str = "The desktop keyring is locked.";
pub const NO_ANSWER: &str = "The desktop keyring did not respond. Use your directory password.";
/// Long enough to type into a real unlock prompt; a keyring that cannot show
/// its prompt (or has no default keyring) would otherwise wait forever.
#[cfg_attr(test, allow(dead_code))]
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(120);

/// The lookup key keeps its ScreenGuard-era value so saved passwords keep
/// working; the purpose tells the password and the face profile apart.
fn attributes(vault: &str, kind: Kind) -> HashMap<&str, &str> {
    HashMap::from([
        ("application", "ScreenGuard"),
        ("purpose", kind.purpose()),
        ("vault", vault),
    ])
}

fn unavailable(e: Error) -> String {
    let kind = match e {
        Error::Crypto(_) => "Crypto",
        Error::Zbus(_) | Error::ZbusFdo(_) | Error::Zvariant(_) => "DBus",
        Error::Locked => "Locked",
        Error::NoResult => "NoResult",
        Error::Prompt => "Prompt",
        Error::Unavailable => "Unavailable",
        _ => "Error",
    };
    format!("Desktop keyring unavailable ({kind}). Use your directory password.")
}

enum Action<'a> {
    Store(&'a [u8]),
    Read,
    /// Whether exactly one secret is saved, without reading it.
    Exists,
    Forget,
}

/// Only a direct user action may ask the desktop to unlock or create a keyring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Background,
    Interactive,
}

/// The login (default) keyring, unlocked.
/// `None` when there is none and none is needed.
#[cfg_attr(test, allow(dead_code))]
async fn login_keyring<'a>(
    service: &'a SecretService<'a>,
    create: bool,
    access: Access,
) -> Result<Option<Collection<'a>>, String> {
    let collection = match service.get_default_collection().await {
        Ok(c) => c,
        // A missing default can require a setup prompt. Never treat that as
        // a missing log key and rotate an existing log in the background.
        Err(Error::NoResult) if access == Access::Background => return Err(LOCKED.into()),
        Err(Error::NoResult) if !create => return Ok(None),
        Err(Error::NoResult) => service
            .create_collection("Default", "default")
            .await
            .map_err(unavailable)?,
        Err(e) => return Err(unavailable(e)),
    };
    if collection.is_locked().await.map_err(unavailable)? {
        if access == Access::Background {
            return Err(LOCKED.into());
        }
        collection.unlock().await.map_err(|e| match e {
            Error::Prompt | Error::Locked => LOCKED.to_string(),
            e => unavailable(e),
        })?;
    }
    Ok(Some(collection))
}

/// Where the Sauron keyring's password is kept: the login keyring, so
/// Sauron can open its own keyring without asking.
#[cfg_attr(test, allow(dead_code))]
fn password_attributes() -> HashMap<&'static str, &'static str> {
    HashMap::from([
        ("application", "ScreenGuard"),
        ("purpose", "keyring-password"),
    ])
}

/// Find Sauron's own keyring by its label (or the pre-rename Sauron label).
#[cfg_attr(test, allow(dead_code))]
async fn find_own<'a>(service: &'a SecretService<'a>) -> Result<Option<Collection<'a>>, String> {
    let mut legacy = None;
    for collection in service.get_all_collections().await.map_err(unavailable)? {
        let label = collection.get_label().await.map_err(unavailable)?;
        if label == gnome_keyring::LABEL {
            return Ok(Some(collection));
        }
        if label == gnome_keyring::LEGACY_LABEL && legacy.is_none() {
            legacy = Some(collection);
        }
    }
    Ok(legacy)
}

/// Sauron's own keyring, unlocked, created on first use. `None` when the
/// keyring service can't hold one (not GNOME Keyring).
#[cfg_attr(test, allow(dead_code))]
async fn open_own<'a>(
    service: &'a SecretService<'a>,
    login: &Collection<'_>,
) -> Result<Option<Collection<'a>>, String> {
    if let Some(own) = find_own(service).await? {
        if own.is_locked().await.map_err(unavailable)? {
            let items = login
                .search_items(password_attributes())
                .await
                .map_err(unavailable)?;
            let mut copies = Vec::with_capacity(items.len());
            for item in &items {
                copies.push(Zeroizing::new(
                    item.get_secret().await.map_err(unavailable)?,
                ));
            }
            // Identical copies are the one password; different ones can't
            // be told apart.
            let Some(password) = one_of(copies)? else {
                return Err("Sauron's keyring can't be opened: its password is missing from your login keyring. Choose Forget face, then set up face unlock again.".into());
            };
            let password = std::str::from_utf8(&password)
                .map_err(|_| "Sauron's keyring password is damaged.".to_string())?;
            gnome_keyring::unlock(&own.collection_path, password).await?;
        }
        return Ok(Some(own));
    }
    // First use: save a fresh password, then create the keyring with it.
    let password = gnome_keyring::new_password()?;
    login
        .create_item(
            "Sauron keyring password",
            password_attributes(),
            password.as_bytes(),
            true,
            CONTENT_TYPE,
        )
        .await
        .map_err(unavailable)?;
    match gnome_keyring::create(&password).await {
        Ok(path) => {
            // Creation uses a separate D-Bus connection. The service's cached
            // collection list may not have received the change yet. Only an
            // unsupported service should fall back to the login keyring.
            for delay in [0, 10, 25, 50, 100, 200] {
                if delay > 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                }
                match service.get_all_collections().await {
                    Ok(collections) => {
                        if let Some(own) =
                            collections.into_iter().find(|c| c.collection_path == path)
                        {
                            return Ok(Some(own));
                        }
                    }
                    Err(e) => {
                        relock().await;
                        return Err(unavailable(e));
                    }
                }
            }
            relock().await;
            Err("Sauron's new keyring isn't visible yet. Try again.".into())
        }
        Err(e) => {
            // The keyring may have been made before the reply failed: then
            // its password must stay, or it could never be opened again.
            if e != gnome_keyring::UNSUPPORTED && own_exists_fresh().await {
                return Err(format!(
                    "Sauron's keyring was made but didn't answer ({e}). Try again."
                ));
            }
            for item in login
                .search_items(password_attributes())
                .await
                .map_err(unavailable)?
            {
                let _ = item.delete().await;
            }
            if e == gnome_keyring::UNSUPPORTED {
                Ok(None)
            } else {
                Err(format!("Sauron's keyring couldn't be created ({e})."))
            }
        }
    }
}

/// Whether Sauron's keyring exists, asked on a fresh connection (the old
/// one may still have the collection list from before it was made).
#[cfg_attr(test, allow(dead_code))]
async fn own_exists_fresh() -> bool {
    let Ok(service) = SecretService::connect(EncryptionType::Dh).await else {
        return false;
    };
    matches!(find_own(&service).await, Ok(Some(_)))
}

/// Every item for this vault and kind in a keyring.
#[cfg_attr(test, allow(dead_code))]
async fn items_in<'a>(
    collection: &'a Collection<'a>,
    vault: &str,
    kind: Kind,
) -> Result<Vec<secret_service::Item<'a>>, String> {
    collection
        .search_items(attributes(vault, kind))
        .await
        .map_err(unavailable)
}

/// Do `action` in `keyring`; with `old` (the login keyring once Sauron has
/// its own), move a secret found only there across, and clear it from there.
#[cfg_attr(test, allow(dead_code))]
async fn act_in(
    keyring: &Collection<'_>,
    old: Option<&Collection<'_>>,
    vault: &str,
    kind: Kind,
    action: Action<'_>,
) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
    let clear_old = || async {
        if let Some(old) = old {
            for item in items_in(old, vault, kind).await? {
                item.delete().await.map_err(unavailable)?;
            }
        }
        Ok::<_, String>(())
    };
    match action {
        Action::Store(secret) => {
            keyring
                .create_item(
                    kind.label(),
                    attributes(vault, kind),
                    secret,
                    true,
                    CONTENT_TYPE,
                )
                .await
                .map_err(unavailable)?;
            clear_old().await?;
            Ok(None)
        }
        Action::Read => {
            let items = items_in(keyring, vault, kind).await?;
            if !items.is_empty() {
                let mut copies = Vec::with_capacity(items.len());
                for item in &items {
                    copies.push(Zeroizing::new(
                        item.get_secret().await.map_err(unavailable)?,
                    ));
                }
                if let Some(secret) = one_of(copies)? {
                    return Ok(Some(secret));
                }
            }
            // Saved by an earlier version in the login keyring: move it.
            let Some(old) = old else {
                return Err(kind.missing().into());
            };
            let found = items_in(old, vault, kind).await?;
            let mut copies = Vec::with_capacity(found.len());
            for item in &found {
                copies.push(Zeroizing::new(
                    item.get_secret().await.map_err(unavailable)?,
                ));
            }
            // Two identical copies are one secret; never "missing" for them.
            let Some(secret) = one_of(copies)? else {
                return Err(kind.missing().into());
            };
            keyring
                .create_item(
                    kind.label(),
                    attributes(vault, kind),
                    &secret,
                    true,
                    CONTENT_TYPE,
                )
                .await
                .map_err(unavailable)?;
            let moved = items_in(keyring, vault, kind).await?;
            let [copy] = moved.as_slice() else {
                return Err(
                    "The keyring didn't keep a secret it was moving. Nothing was removed.".into(),
                );
            };
            if *Zeroizing::new(copy.get_secret().await.map_err(unavailable)?) != *secret {
                return Err(
                    "The keyring didn't keep a secret it was moving. Nothing was removed.".into(),
                );
            }
            clear_old().await?;
            Ok(Some(secret))
        }
        Action::Exists => {
            // Present once, or as identical copies; different copies are
            // reported as such, not as "not saved".
            let mut items = items_in(keyring, vault, kind).await?;
            if items.is_empty() {
                if let Some(old) = old {
                    items = items_in(old, vault, kind).await?;
                }
            }
            if items.len() > 1 {
                let mut copies = Vec::with_capacity(items.len());
                for item in &items {
                    copies.push(Zeroizing::new(
                        item.get_secret().await.map_err(unavailable)?,
                    ));
                }
                one_of(copies)?;
            }
            if items.is_empty() {
                Err(kind.missing().into())
            } else {
                Ok(Some(Zeroizing::new(Vec::new())))
            }
        }
        Action::Forget => {
            for item in items_in(keyring, vault, kind).await? {
                item.delete().await.map_err(unavailable)?;
            }
            clear_old().await?;
            Ok(None)
        }
    }
}

#[cfg_attr(test, allow(dead_code))]
async fn act(
    access: Access,
    vault: &str,
    kind: Kind,
    action: Action<'_>,
) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
    let service = SecretService::connect(EncryptionType::Dh)
        .await
        .map_err(unavailable)?;
    // Resolve first-use setup before a missing key can trigger log recovery.
    let creating = matches!(action, Action::Store(_))
        || (kind == Kind::LogKey
            && matches!(action, Action::Read)
            && access == Access::Interactive);
    let Some(login) = login_keyring(&service, creating, access).await? else {
        return match action {
            Action::Read | Action::Exists => Err(kind.missing().into()),
            _ => Ok(None),
        };
    };
    match open_own(&service, &login).await? {
        Some(own) => {
            let result = act_in(&own, Some(&login), vault, kind, action).await;
            // Locked again whatever happened, so its secrets are readable
            // only for this moment.
            let locked = own.lock().await.map_err(unavailable);
            match (result, locked) {
                (Ok(_), Err(e)) => Err(format!("Sauron's keyring couldn't be locked again: {e}")),
                (result, _) => result,
            }
        }
        // Not GNOME Keyring: keep the secrets in the login keyring.
        None => act_in(&login, None, vault, kind, action).await,
    }
}

/// Lock Sauron's keyring; used when an action was cut short.
#[cfg_attr(test, allow(dead_code))]
async fn relock() {
    if let Ok(service) = SecretService::connect(EncryptionType::Dh).await {
        if let Ok(Some(own)) = find_own(&service).await {
            let _ = own.lock().await;
        }
    }
}

/// Run on a private thread with its own small runtime, so callers can be
/// plain threads or tasks inside Sauron's runtime alike.
fn run(
    access: Access,
    vault: &str,
    kind: Kind,
    action: Action<'_>,
) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
    // Unit tests never touch the real keyring.
    #[cfg(test)]
    return fake::run(access, vault, kind, action);
    // One at a time: each opens Sauron's keyring and locks it again, so
    // two at once could lock it under the other, or both create it.
    #[cfg(not(test))]
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    #[cfg(not(test))]
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    #[cfg(not(test))]
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| {
                        format!("Desktop keyring unavailable ({e}). Use your directory password.")
                    })?
                    .block_on(async {
                        match tokio::time::timeout(PATIENCE, act(access, vault, kind, action)).await
                        {
                            Ok(result) => result,
                            Err(_) => {
                                // Cut short, maybe after opening Sauron's
                                // keyring: make sure it is locked again.
                                let _ = tokio::time::timeout(
                                    std::time::Duration::from_secs(10),
                                    relock(),
                                )
                                .await;
                                Err(NO_ANSWER.into())
                            }
                        }
                    })
            })
            .join()
            .unwrap_or_else(|_| {
                Err("Desktop keyring unavailable. Use your directory password.".into())
            })
    })
}

/// Save (or replace) the folder password for this vault.
pub fn store(vault: &str, secret: &[u8]) -> Result<(), String> {
    run(
        Access::Interactive,
        vault,
        Kind::Password,
        Action::Store(secret),
    )
    .map(|_| ())
}

/// The saved folder password; exactly one matching item must exist.
pub fn read(vault: &str) -> Result<Zeroizing<Vec<u8>>, String> {
    run(Access::Interactive, vault, Kind::Password, Action::Read)?.ok_or_else(|| NOT_SET_UP.into())
}

/// Whether a folder password is saved for this vault, without reading it.
pub fn saved(vault: &str) -> Result<(), String> {
    run(Access::Interactive, vault, Kind::Password, Action::Exists).map(|_| ())
}

/// Delete the saved folder password for this vault. Nothing saved is not an error.
pub fn forget(vault: &str) -> Result<(), String> {
    run(Access::Interactive, vault, Kind::Password, Action::Forget).map(|_| ())
}

/// Save (or replace) the face profile for this vault.
pub fn store_profile(vault: &str, profile: &[u8]) -> Result<(), String> {
    run(
        Access::Interactive,
        vault,
        Kind::Profile,
        Action::Store(profile),
    )
    .map(|_| ())
}

/// The saved face profile; exactly one matching item must exist.
pub fn read_profile(vault: &str) -> Result<Zeroizing<Vec<u8>>, String> {
    run(Access::Interactive, vault, Kind::Profile, Action::Read)?.ok_or_else(|| NO_PROFILE.into())
}

/// Delete the saved face profile. Nothing saved is not an error.
pub fn forget_profile(vault: &str) -> Result<(), String> {
    run(Access::Interactive, vault, Kind::Profile, Action::Forget).map(|_| ())
}

impl Access {
    pub(crate) fn save_verified_profile(self, vault: &str, profile: &[u8]) -> Result<(), String> {
        run(self, vault, Kind::Profile, Action::Store(profile))?;
        let saved = run(self, vault, Kind::Profile, Action::Read)?.ok_or(NO_PROFILE)?;
        if *saved != profile {
            let _ = run(self, vault, Kind::Profile, Action::Forget);
            return Err("The keyring did not keep the face profile. Try again.".into());
        }
        Ok(())
    }

    pub(crate) fn store_log_key(self, vault: &str, key: &[u8]) -> Result<(), String> {
        run(self, vault, Kind::LogKey, Action::Store(key)).map(|_| ())
    }

    pub(crate) fn read_log_key(self, vault: &str) -> Result<Zeroizing<Vec<u8>>, String> {
        run(self, vault, Kind::LogKey, Action::Read)?.ok_or_else(|| NO_LOG_KEY.into())
    }
}

/// Save the detailed log's key.
pub fn store_log_key(vault: &str, key: &[u8]) -> Result<(), String> {
    Access::Interactive.store_log_key(vault, key)
}

/// The detailed log's key; exactly one matching item must exist.
pub fn read_log_key(vault: &str) -> Result<Zeroizing<Vec<u8>>, String> {
    Access::Interactive.read_log_key(vault)
}

/// Delete the detailed log's key. Nothing saved is not an error.
pub fn forget_log_key(vault: &str) -> Result<(), String> {
    run(Access::Interactive, vault, Kind::LogKey, Action::Forget).map(|_| ())
}

/// An in-memory keyring for unit tests, keyed like the real one.
#[cfg(test)]
pub(crate) mod fake {
    use super::{Access, Action, Kind};
    use std::{collections::HashMap, sync::Mutex};
    use zeroize::Zeroizing;

    /// Secrets by vault and purpose, like the real keyring's lookup.
    type Items = HashMap<(String, &'static str), Vec<u8>>;

    static ITEMS: Mutex<Option<Items>> = Mutex::new(None);

    thread_local! {
        pub static LOCKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// The unlock prompt is cancelled: an interactive request stays locked.
        pub static CANCEL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    pub(super) fn run(
        access: Access,
        vault: &str,
        kind: Kind,
        action: Action<'_>,
    ) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        if LOCKED.get() {
            if access == Access::Background || CANCEL.get() {
                return Err(super::LOCKED.into());
            }
            LOCKED.set(false);
        }
        let mut items = ITEMS.lock().unwrap();
        let items = items.get_or_insert_with(HashMap::new);
        let key = (vault.to_owned(), kind.purpose());
        match action {
            Action::Store(secret) => {
                items.insert(key, secret.to_vec());
                Ok(None)
            }
            Action::Read => items
                .get(&key)
                .map(|v| Some(Zeroizing::new(v.clone())))
                .ok_or_else(|| kind.missing().into()),
            Action::Exists => items
                .get(&key)
                .map(|_| Some(Zeroizing::new(Vec::new())))
                .ok_or_else(|| kind.missing().into()),
            Action::Forget => {
                items.remove(&key);
                Ok(None)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_copies_are_one_secret_and_different_ones_an_error() {
        let z = |b: &[u8]| Zeroizing::new(b.to_vec());
        assert_eq!(one_of(vec![]).unwrap(), None);
        assert_eq!(*one_of(vec![z(b"k")]).unwrap().unwrap(), b"k".to_vec());
        assert_eq!(
            *one_of(vec![z(b"k"), z(b"k")]).unwrap().unwrap(),
            b"k".to_vec()
        );
        assert_eq!(one_of(vec![z(b"k"), z(b"j")]).unwrap_err(), DUPLICATE);
    }

    #[test]
    fn uses_the_same_lookup_attributes_as_the_python_helper() {
        let a = attributes("/home/u/.local/share/sauron/vault", Kind::Password);
        assert_eq!(a.len(), 3);
        assert_eq!(a["application"], "ScreenGuard");
        assert_eq!(a["purpose"], "face-unlock");
        assert_eq!(a["vault"], "/home/u/.local/share/sauron/vault");
        // The face profile is a separate item a password lookup never finds.
        let p = attributes("/home/u/.local/share/sauron/vault", Kind::Profile);
        assert_eq!(p["purpose"], "face-profile");
        assert_ne!(Kind::Profile.label(), Kind::Password.label());
    }

    #[test]
    fn errors_read_like_the_python_helper() {
        assert_eq!(
            unavailable(Error::Unavailable),
            "Desktop keyring unavailable (Unavailable). Use your directory password."
        );
    }
}
