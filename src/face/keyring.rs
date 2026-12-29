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
use std::sync::atomic::{AtomicBool, Ordering};
use zeroize::Zeroizing;

// Unit tests use the in-memory keyring below instead of the real one.
#[cfg_attr(test, allow(dead_code))]
const CONTENT_TYPE: &str = "text/plain";
pub const NOT_SET_UP: &str = "Set up face unlock in Settings first.";
pub const NO_PROFILE: &str = "No face is enrolled. Set up face unlock in Settings.";
/// More than one different copy of a secret: which one is right can't be
/// told, so nothing is replaced or rotated because of it.
pub const DUPLICATE: &str =
    "The keyring holds two different copies of a Sauron secret. Nothing was changed.";
pub const LOCKED: &str = "The desktop keyring is locked.";
pub const NO_ANSWER: &str = "The desktop keyring did not respond. Use your directory password.";
/// Shown when a written secret doesn't read back the same.
const NOT_KEPT: &str = "The keyring didn't keep a secret it was saving. Nothing was removed.";
/// Long enough to type into a real unlock prompt; a keyring that cannot show
/// its prompt (or has no default keyring) would otherwise wait forever.
#[cfg_attr(test, allow(dead_code))]
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(120);

/// The one secret among the copies found. Identical copies (left by a
/// write that ran twice) are the same secret; different ones are an error,
/// never "missing", so nothing is replaced over them.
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
    /// The enrolled face profile (see [`super::Record`]).
    Profile,
    /// The key of the encrypted detailed log of earlier versions, kept
    /// only so it can be deleted.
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
    /// What it is, in an error.
    fn noun(self) -> &'static str {
        match self {
            Kind::Password => "saved password",
            Kind::Profile => "face profile",
            Kind::LogKey => "old detailed log key",
        }
    }
    fn missing(self) -> &'static str {
        match self {
            Kind::Password => NOT_SET_UP,
            Kind::Profile => NO_PROFILE,
            Kind::LogKey => "The old detailed log's key isn't in the keyring.",
        }
    }
}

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
    /// Whether the login keyring is open (asking to open it only when
    /// [`Access::Interactive`]); looks at no secret.
    Open,
    /// Delete Sauron's own keyring without opening it, and what can be
    /// reached of these vaults' secrets in the login keyring ([`reset`]).
    Reset(&'a [String]),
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
        // A missing default can require a setup prompt, never shown from
        // the background.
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

/// [`LOCKED`] when there is a login keyring and it's locked. Never asks to
/// open or make one: having none isn't "locked".
#[cfg_attr(test, allow(dead_code))]
async fn login_is_open(service: &SecretService<'_>) -> Result<(), String> {
    let login = match service.get_default_collection().await {
        Ok(c) => c,
        Err(Error::NoResult) => return Ok(()),
        Err(e) => return Err(unavailable(e)),
    };
    if login.is_locked().await.map_err(unavailable)? {
        return Err(LOCKED.into());
    }
    Ok(())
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
///
/// A keyring file copied into the keyrings folder is listed by GNOME Keyring
/// before it can be used: one whose label can't be read is passed over, and
/// only matters when Sauron's own isn't found among the others.
#[cfg_attr(test, allow(dead_code))]
async fn find_own<'a>(service: &'a SecretService<'a>) -> Result<Option<Collection<'a>>, String> {
    let mut legacy = None;
    let mut unreadable = None;
    for collection in service.get_all_collections().await.map_err(unavailable)? {
        let label = match collection.get_label().await {
            Ok(label) => label,
            Err(e) => {
                unreadable = Some(e);
                continue;
            }
        };
        if label == gnome_keyring::LABEL {
            return Ok(Some(collection));
        }
        if label == gnome_keyring::LEGACY_LABEL && legacy.is_none() {
            legacy = Some(collection);
        }
    }
    match (legacy, unreadable) {
        (None, Some(e)) => Err(unavailable(e)),
        (legacy, _) => Ok(legacy),
    }
}

/// Sauron's own keyring, unlocked; created on first use when `create`.
/// `None` when the keyring service can't hold one (not GNOME Keyring), or
/// when there is none yet and `create` is false: then nothing is in it.
#[cfg_attr(test, allow(dead_code))]
async fn open_own<'a>(
    service: &'a SecretService<'a>,
    login: &Collection<'_>,
    create: bool,
) -> Result<Option<Collection<'a>>, String> {
    if let Some(own) = find_own(service).await? {
        if own.is_locked().await.map_err(unavailable)? {
            let items = login
                .search_items(password_attributes())
                .await
                .map_err(unavailable)?;
            let copies = secrets_of(&items).await?;
            // Identical copies are the one password; different ones can't
            // be told apart.
            let Some(password) = one_of(copies)? else {
                return Err("Sauron's keyring can't be opened: its password is missing from your login keyring. Choose Reset face unlock in the face unlock settings, then set it up again.".into());
            };
            let password = std::str::from_utf8(&password)
                .map_err(|_| "Sauron's keyring password is damaged.".to_string())?;
            gnome_keyring::unlock(&own.collection_path, password).await?;
        }
        return Ok(Some(own));
    }
    if !create {
        return Ok(None);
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
            let own = own_presence_fresh().await;
            if may_remove_password(own) {
                for item in login
                    .search_items(password_attributes())
                    .await
                    .map_err(unavailable)?
                {
                    let _ = item.delete().await;
                }
            }
            match own {
                Presence::Absent if e == gnome_keyring::UNSUPPORTED => {
                    NO_MOVE.store(true, Ordering::Relaxed);
                    Ok(None)
                }
                Presence::Absent => Err(format!("Sauron's keyring couldn't be created ({e}).")),
                Presence::Present => Err(format!(
                    "Sauron's keyring was made but didn't answer ({e}). Try again."
                )),
                Presence::Unknown => Err(format!(
                    "Sauron couldn't tell whether its keyring was made ({e}). Nothing was removed. Try again."
                )),
            }
        }
    }
}

/// Set once moving a secret into Sauron's own keyring failed in this run,
/// or the keyring service turned down making that keyring (KWallet's or
/// KeePassXC's, not GNOME Keyring). Reads then leave the secret in the login
/// keyring instead of trying again, which would add and delete the keyring
/// password item there on every unlock.
#[cfg_attr(test, allow(dead_code))]
static NO_MOVE: AtomicBool = AtomicBool::new(false);

/// The move into Sauron's keyring failed: the secret stays readable in the
/// login keyring, and this run stops trying.
#[cfg_attr(test, allow(dead_code))]
fn give_up_moving(kind: Kind, e: &str) {
    NO_MOVE.store(true, Ordering::Relaxed);
    eprintln!(
        "Warning: the {} stays in the login keyring; it couldn't move into Sauron's keyring ({e}).",
        kind.noun()
    );
}

/// See [`reset`].
#[cfg_attr(test, allow(dead_code))]
async fn reset_in(service: &SecretService<'_>, vaults: &[String]) -> Result<(), String> {
    let login = match service.get_default_collection().await {
        Ok(c) => Some(c),
        Err(Error::NoResult) => None,
        Err(e) => return Err(unavailable(e)),
    };
    let (mut deleted, mut unreadable) = (false, None);
    for own in service.get_all_collections().await.map_err(unavailable)? {
        // Not usable now: see [`find_own`].
        let label = match own.get_label().await {
            Ok(label) => label,
            Err(e) => {
                unreadable = Some(e);
                continue;
            }
        };
        let ours = label == gnome_keyring::LABEL || label == gnome_keyring::LEGACY_LABEL;
        // Never the login keyring, whatever it's called.
        let is_login = login
            .as_ref()
            .is_some_and(|l| l.collection_path == own.collection_path);
        if ours && !is_login {
            gnome_keyring::delete(&own.collection_path).await?;
            deleted = true;
        }
    }
    // It may have been Sauron's: without its password, which goes next,
    // nothing would ever open it. This can be tried again.
    if let (false, Some(e)) = (deleted, unreadable) {
        return Err(unavailable(e));
    }
    // Sauron's keyring is gone, so its password is of no use any more. In a
    // locked login keyring, reaching it would ask the person: it stays, and
    // saving a new one replaces it.
    let Some(login) = login else {
        return Ok(());
    };
    if login.is_locked().await.map_err(unavailable)? {
        return Ok(());
    }
    let secrets = vaults
        .iter()
        .flat_map(|vault| [Kind::Password, Kind::Profile].map(|kind| attributes(vault, kind)));
    for attributes in std::iter::once(password_attributes()).chain(secrets) {
        for item in login.search_items(attributes).await.map_err(unavailable)? {
            item.delete().await.map_err(unavailable)?;
        }
    }
    Ok(())
}

/// Whether something is in the keyring, as far as its reply can tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Presence {
    Absent,
    Present,
    /// No clear reply (no connection, a failed lookup).
    Unknown,
}

/// A lookup's result as a [`Presence`]: an error is never "absent".
fn presence(found: Result<bool, String>) -> Presence {
    match found {
        Ok(true) => Presence::Present,
        Ok(false) => Presence::Absent,
        Err(_) => Presence::Unknown,
    }
}

/// The saved keyring password may go only when Sauron's keyring surely
/// doesn't exist: deleting it otherwise locks that keyring for good.
fn may_remove_password(own: Presence) -> bool {
    own == Presence::Absent
}

/// Whether Sauron's keyring exists, asked on a fresh connection (the old
/// one may still have the collection list from before it was made).
#[cfg_attr(test, allow(dead_code))]
async fn own_presence_fresh() -> Presence {
    let found = match SecretService::connect(EncryptionType::Dh).await {
        Ok(service) => find_own(&service).await.map(|own| own.is_some()),
        Err(e) => Err(unavailable(e)),
    };
    presence(found)
}

/// Whether `keyring` holds exactly `secret` for this vault and kind (as one
/// item, or identical copies).
#[cfg_attr(test, allow(dead_code))]
async fn holds(
    keyring: &Collection<'_>,
    vault: &str,
    kind: Kind,
    secret: &[u8],
) -> Result<bool, String> {
    let items = items_in(keyring, vault, kind).await?;
    let copies = secrets_of(&items).await?;
    Ok(one_of(copies)?.is_some_and(|kept| *kept == *secret))
}

/// Every item's secret, in order.
#[cfg_attr(test, allow(dead_code))]
async fn secrets_of(items: &[secret_service::Item<'_>]) -> Result<Vec<Zeroizing<Vec<u8>>>, String> {
    let mut copies = Vec::with_capacity(items.len());
    for item in items {
        copies.push(Zeroizing::new(
            item.get_secret().await.map_err(unavailable)?,
        ));
    }
    Ok(copies)
}

/// Save `secret` in `keyring` for this vault and kind, and check it reads
/// back the same.
#[cfg_attr(test, allow(dead_code))]
async fn store_checked(
    keyring: &Collection<'_>,
    vault: &str,
    kind: Kind,
    secret: &[u8],
) -> Result<(), String> {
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
    if !holds(keyring, vault, kind, secret).await? {
        return Err(NOT_KEPT.into());
    }
    Ok(())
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
/// its own), a read moves a secret found only there across when it can
/// ([`move_across`]), and saving or forgetting clears it from there.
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
            // The old copy goes only once the new one reads back the same.
            store_checked(keyring, vault, kind, secret).await?;
            clear_old().await?;
            Ok(None)
        }
        Action::Read => {
            let items = items_in(keyring, vault, kind).await?;
            if !items.is_empty() {
                let copies = secrets_of(&items).await?;
                if let Some(secret) = one_of(copies)? {
                    return Ok(Some(secret));
                }
            }
            // Saved by an earlier version in the login keyring: move it.
            let Some(old) = old else {
                return Err(kind.missing().into());
            };
            let found = items_in(old, vault, kind).await?;
            let copies = secrets_of(&found).await?;
            // Two identical copies are one secret; never "missing" for them.
            let Some(secret) = one_of(copies)? else {
                return Err(kind.missing().into());
            };
            // The move is a bonus: the secret was read either way.
            if !NO_MOVE.load(Ordering::Relaxed) {
                if let Err(e) = move_across(keyring, old, vault, kind, &secret).await {
                    give_up_moving(kind, &e);
                }
            }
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
                one_of(secrets_of(&items).await?)?;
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
        // Settled in [`act`], before any secret is looked for.
        Action::Open | Action::Reset(_) => Ok(None),
    }
}

/// Move `secret`, read from `old` (the login keyring), into `keyring`
/// (Sauron's own, which has none for it yet). The copy in `old` goes only
/// once the new one reads back the same; a copy that didn't is taken back,
/// so the one in `old` stays the only one ever read.
#[cfg_attr(test, allow(dead_code))]
async fn move_across(
    keyring: &Collection<'_>,
    old: &Collection<'_>,
    vault: &str,
    kind: Kind,
    secret: &[u8],
) -> Result<(), String> {
    if let Err(e) = store_checked(keyring, vault, kind, secret).await {
        if let Ok(items) = items_in(keyring, vault, kind).await {
            for item in items {
                let _ = item.delete().await;
            }
        }
        return Err(e);
    }
    for item in items_in(old, vault, kind).await? {
        item.delete().await.map_err(unavailable)?;
    }
    Ok(())
}

/// Do `action` in Sauron's own keyring (moving a secret only in the login
/// keyring across), then lock it again whatever happened, so its secrets
/// are readable only for this moment.
#[cfg_attr(test, allow(dead_code))]
async fn act_in_own(
    own: &Collection<'_>,
    login: &Collection<'_>,
    vault: &str,
    kind: Kind,
    action: Action<'_>,
) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
    let result = act_in(own, Some(login), vault, kind, action).await;
    let locked = own.lock().await.map_err(unavailable);
    match (result, locked) {
        (Ok(_), Err(e)) => Err(format!("Sauron's keyring couldn't be locked again: {e}")),
        (result, _) => result,
    }
}

/// A read on the person's behalf of a secret an earlier version left in the
/// login keyring (always open), while Sauron has no keyring of its own yet:
/// make that keyring and move the secret into it. Whatever goes wrong with
/// that, the secret is still read from the login keyring, where it stays.
#[cfg_attr(test, allow(dead_code))]
async fn read_moving(
    service: &SecretService<'_>,
    login: &Collection<'_>,
    vault: &str,
    kind: Kind,
) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
    let moved = match open_own(service, login, true).await {
        Ok(Some(own)) => act_in_own(&own, login, vault, kind, Action::Read).await,
        // The service can't hold Sauron's keyring: nothing to move into.
        Ok(None) => return act_in(login, None, vault, kind, Action::Read).await,
        Err(e) => Err(e),
    };
    match moved {
        Ok(secret) => Ok(secret),
        Err(e) => {
            give_up_moving(kind, &e);
            // Still there unless the move got as far as removing it: then
            // the first error says more than "missing".
            act_in(login, None, vault, kind, Action::Read)
                .await
                .or(Err(e))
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
    if matches!(action, Action::Open) && access == Access::Background {
        return login_is_open(&service).await.map(|_| None);
    }
    if let Action::Reset(vaults) = action {
        return reset_in(&service, vaults).await.map(|_| None);
    }
    let creating = creates(&action);
    let Some(login) = login_keyring(&service, creating, access).await? else {
        return match action {
            Action::Read | Action::Exists => Err(kind.missing().into()),
            _ => Ok(None),
        };
    };
    if matches!(action, Action::Open) {
        return Ok(None);
    }
    match open_own(&service, &login, creating).await? {
        Some(own) => act_in_own(&own, &login, vault, kind, action).await,
        // A secret an earlier version left in the login keyring moves into
        // Sauron's own, locked one the first time it's read on purpose.
        None if moves_on_read(&action, access, NO_MOVE.load(Ordering::Relaxed))
            && !items_in(&login, vault, kind).await?.is_empty() =>
        {
            read_moving(&service, &login, vault, kind).await
        }
        // Not GNOME Keyring, or Sauron's keyring isn't there yet (nothing
        // is in it): the secrets are in the login keyring, if anywhere.
        None => act_in(&login, None, vault, kind, action).await,
    }
}

/// Only saving makes a keyring: reading, checking or deleting finds
/// nothing in one that isn't there.
fn creates(action: &Action<'_>) -> bool {
    matches!(action, Action::Store(_))
}

/// Reading on the person's behalf moves a secret found only in the login
/// keyring into Sauron's own (made for it then). Never from the
/// background, which may not set up keyrings, and never again in this run
/// once a move failed or the service said it can't hold Sauron's keyring
/// (`gave_up`).
fn moves_on_read(action: &Action<'_>, access: Access, gave_up: bool) -> bool {
    matches!(action, Action::Read) && access == Access::Interactive && !gave_up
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
    #[cfg(not(test))]
    match HURRY.get() {
        None => on_the_bus(PATIENCE, RELOCK, act(access, vault, kind, action)),
        Some(end) => on_the_bus(
            hurried(end)?,
            HURRIED_RELOCK,
            act(access, vault, kind, action),
        ),
    }
}

thread_local! {
    /// When this thread's keyring jobs must be over (see [`within`]).
    static HURRY: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}

/// How long locking the keyring again may take after a hurried job.
#[cfg_attr(test, allow(dead_code))]
const HURRIED_RELOCK: std::time::Duration = std::time::Duration::from_millis(200);

/// Do `job`, whose keyring jobs together take no longer than `total`: a
/// slow keyring ([`NO_ANSWER`]) never holds up what waits for this thread.
pub(crate) fn within<T>(total: std::time::Duration, job: impl FnOnce() -> T) -> T {
    /// Back as it was, whatever `job` does.
    struct Before(Option<std::time::Instant>);
    impl Drop for Before {
        fn drop(&mut self) {
            HURRY.set(self.0);
        }
    }
    let _before = Before(HURRY.replace(Some(std::time::Instant::now() + total)));
    job()
}

/// What is left until `end` for a job and locking the keyring after it.
#[cfg_attr(test, allow(dead_code))]
fn hurried(end: std::time::Instant) -> Result<std::time::Duration, String> {
    end.saturating_duration_since(std::time::Instant::now())
        .checked_sub(HURRIED_RELOCK)
        .filter(|left| !left.is_zero())
        .ok_or_else(|| NO_ANSWER.into())
}

/// How long locking Sauron's keyring again may take after a job was cut short.
#[cfg_attr(test, allow(dead_code))]
const RELOCK: std::time::Duration = std::time::Duration::from_secs(10);

/// Do one keyring `job`, for `patience` at most.
#[cfg_attr(test, allow(dead_code))]
fn on_the_bus<T: Send>(
    patience: std::time::Duration,
    relocking: std::time::Duration,
    job: impl std::future::Future<Output = Result<T, String>> + Send,
) -> Result<T, String> {
    // One at a time: each opens Sauron's keyring and locks it again, so
    // two at once could lock it under the other, or both create it.
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = match HURRY.get() {
        None => ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner()),
        // Another job may be waiting for someone to answer the desktop.
        Some(end) => loop {
            match ONE_AT_A_TIME.try_lock() {
                Ok(turn) => break turn,
                Err(std::sync::TryLockError::Poisoned(e)) => break e.into_inner(),
                Err(std::sync::TryLockError::WouldBlock) => {
                    hurried(end)?;
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            }
        },
    };
    let patience = match HURRY.get() {
        None => patience,
        Some(end) => patience.min(hurried(end)?),
    };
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
                        match tokio::time::timeout(patience, job).await {
                            Ok(result) => result,
                            Err(_) => {
                                // Cut short, maybe after opening Sauron's
                                // keyring: make sure it is locked again.
                                let _ = tokio::time::timeout(relocking, relock()).await;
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

/// What is saved for face unlock, seen in one look.
#[derive(Default)]
pub(crate) struct Seen {
    /// Every copy of the face profile, from the first place that has any.
    pub profiles: Vec<Zeroizing<Vec<u8>>>,
    /// The same, of the folder password's value.
    pub passwords: Vec<Zeroizing<Vec<u8>>>,
    /// Sauron has a keyring of its own.
    pub own: bool,
}

/// Every copy of `kind` in the first place that has any: for each vault
/// key in turn, Sauron's own keyring, then the login one (as reading does).
#[cfg_attr(test, allow(dead_code))]
async fn copies_of(
    own: Option<&Collection<'_>>,
    login: &Collection<'_>,
    vaults: &[String],
    kind: Kind,
) -> Result<Vec<Zeroizing<Vec<u8>>>, String> {
    for vault in vaults {
        for keyring in own.into_iter().chain([login]) {
            let items = items_in(keyring, vault, kind).await?;
            if !items.is_empty() {
                return secrets_of(&items).await;
            }
        }
    }
    Ok(Vec::new())
}

#[cfg_attr(test, allow(dead_code))]
async fn look_in(vaults: &[String]) -> Result<Seen, String> {
    let service = SecretService::connect(EncryptionType::Dh)
        .await
        .map_err(unavailable)?;
    let Some(login) = login_keyring(&service, false, Access::Background).await? else {
        return Ok(Seen::default());
    };
    let own = open_own(&service, &login, false).await?;
    let seen = async {
        Ok(Seen {
            profiles: copies_of(own.as_ref(), &login, vaults, Kind::Profile).await?,
            passwords: copies_of(own.as_ref(), &login, vaults, Kind::Password).await?,
            own: own.is_some(),
        })
    }
    .await;
    if let Some(own) = &own {
        let locked = own.lock().await.map_err(unavailable);
        if seen.is_ok() {
            locked.map_err(|e| format!("Sauron's keyring couldn't be locked again: {e}"))?;
        }
    }
    seen
}

/// Look at the face profile and the saved password together, under each of
/// `vaults`, in one opening of the keyring: read apart, one could be missing
/// only because the keyring service was still starting. Changes and moves
/// nothing and never opens a window ([`LOCKED`] instead).
pub(crate) fn look(vaults: &[String], patience: std::time::Duration) -> Result<Seen, String> {
    #[cfg(test)]
    {
        let _ = patience;
        fake::look(vaults)
    }
    #[cfg(not(test))]
    on_the_bus(
        patience,
        HURRY.get().map_or(patience, |_| HURRIED_RELOCK),
        look_in(vaults),
    )
}

/// [`forget`], without ever opening a window: [`LOCKED`] when the login
/// keyring is.
pub(crate) fn forget_quietly(vault: &str) -> Result<(), String> {
    run(Access::Background, vault, Kind::Password, Action::Forget).map(|_| ())
}

/// Whether the login keyring is locked, so that anything face unlock needs
/// would open the desktop's own password dialog. Never opens it itself. A
/// keyring that can't say isn't "locked": using it gives the real error.
pub fn login_locked() -> bool {
    run(Access::Background, "", Kind::Password, Action::Open).is_err_and(|e| e == LOCKED)
}

/// Ask the person to unlock the login keyring, in the desktop's own dialog.
/// [`LOCKED`] when they cancel. An open one asks nothing.
pub fn unlock_login() -> Result<(), String> {
    run(Access::Interactive, "", Kind::Password, Action::Open).map(|_| ())
}

/// Start over: delete Sauron's own keyring, without needing its password or
/// asking the person anything, and the secrets of all these vaults (this one
/// and its older paths) in the login keyring when that is open. For when Sauron's keyring can't be opened any more,
/// because the login keyring that held its password was reset.
pub fn reset(vaults: &[String]) -> Result<(), String> {
    let reset = Action::Reset(vaults);
    run(Access::Background, "", Kind::Password, reset).map(|_| ())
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

/// [`saved`], without ever opening a window: [`LOCKED`] when the login
/// keyring is.
pub fn saved_quietly(vault: &str) -> Result<(), String> {
    run(Access::Background, vault, Kind::Password, Action::Exists).map(|_| ())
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

/// Save `secret` and check it reads back the same. On any failure what
/// was saved before (`before`, or nothing) is put back.
fn save_verified(
    access: Access,
    vault: &str,
    kind: Kind,
    secret: &[u8],
    before: Option<&[u8]>,
) -> Result<(), String> {
    if let Err(e) = run(access, vault, kind, Action::Store(secret)) {
        // Locked: it never opened, so nothing was written.
        if e != LOCKED {
            let _ = put_back(access, vault, kind, before);
        }
        return Err(e);
    }
    match run(access, vault, kind, Action::Read) {
        Ok(Some(saved)) if *saved == *secret => Ok(()),
        other => {
            let e = match other {
                Err(e) => e,
                _ => format!("The keyring did not keep the {}. Try again.", kind.noun()),
            };
            match put_back(access, vault, kind, before) {
                Ok(()) => Err(e),
                Err(again) => Err(format!(
                    "{e} The previous {} couldn't be put back: {again}",
                    kind.noun()
                )),
            }
        }
    }
}

/// Restore what was saved before a failed write, and check it.
fn put_back(access: Access, vault: &str, kind: Kind, before: Option<&[u8]>) -> Result<(), String> {
    let Some(before) = before else {
        return run(access, vault, kind, Action::Forget).map(|_| ());
    };
    run(access, vault, kind, Action::Store(before))?;
    match run(access, vault, kind, Action::Read)? {
        Some(saved) if *saved == *before => Ok(()),
        _ => Err(NOT_KEPT.into()),
    }
}

impl Access {
    /// Save a face profile record and check it reads back the same; on any
    /// failure the record saved `before` (or none) is put back.
    pub(crate) fn save_verified_profile(
        self,
        vault: &str,
        profile: &[u8],
        before: Option<&[u8]>,
    ) -> Result<(), String> {
        save_verified(self, vault, Kind::Profile, profile, before)
    }

    /// The saved face profile record; exactly one matching item must exist.
    pub(crate) fn read_profile(self, vault: &str) -> Result<Zeroizing<Vec<u8>>, String> {
        run(self, vault, Kind::Profile, Action::Read)?.ok_or_else(|| NO_PROFILE.into())
    }
}

/// Save the folder password and check it reads back the same; on any
/// failure the value saved `before` (or none) is put back.
pub fn store_verified(vault: &str, secret: &[u8], before: Option<&[u8]>) -> Result<(), String> {
    save_verified(Access::Interactive, vault, Kind::Password, secret, before)
}

/// [`store_verified`], without ever opening a window.
pub(crate) fn store_quietly(
    vault: &str,
    secret: &[u8],
    before: Option<&[u8]>,
) -> Result<(), String> {
    save_verified(Access::Background, vault, Kind::Password, secret, before)
}

/// Delete the key of the encrypted detailed log earlier versions kept.
/// Never asks: a locked keyring is an error, to try again later. Nothing
/// saved is not an error.
pub fn forget_log_key(vault: &str) -> Result<(), String> {
    run(Access::Background, vault, Kind::LogKey, Action::Forget).map(|_| ())
}

/// Save a key as earlier versions did, for tests of its removal.
#[cfg(test)]
pub(crate) fn store_log_key(vault: &str, key: &[u8]) -> Result<(), String> {
    run(Access::Interactive, vault, Kind::LogKey, Action::Store(key)).map(|_| ())
}

/// Whether a key saved as earlier versions did is still there.
#[cfg(test)]
pub(crate) fn has_log_key(vault: &str) -> bool {
    run(Access::Interactive, vault, Kind::LogKey, Action::Exists).is_ok()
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
        /// Sauron's own keyring lost its password: only a reset gets past it.
        pub static ORPHANED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// How often the keyring was reset. Only the first of several has a
        /// keyring to delete, and may fail for it.
        pub static RESETS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// The unlock prompt is cancelled: an interactive request stays locked.
        pub static CANCEL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// Writes to let through before one fails (once); `None`: none fail.
        pub static FAIL_AFTER: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
        /// The failing write says it worked but keeps nothing, instead of
        /// returning an error.
        pub static FAIL_SILENTLY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// Saves and deletions to let through before Sauron "is killed": the
        /// next one panics, having changed nothing. `None`: it lives.
        pub static KILL_AFTER: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    }

    /// Whether this write is the one [`FAIL_AFTER`] picked.
    fn write_fails() -> bool {
        match FAIL_AFTER.get() {
            Some(0) => {
                FAIL_AFTER.set(None);
                true
            }
            Some(n) => {
                FAIL_AFTER.set(Some(n - 1));
                false
            }
            None => false,
        }
    }

    /// [`super::look`] at the items above.
    pub(super) fn look(vaults: &[String]) -> Result<super::Seen, String> {
        if LOCKED.get() {
            return Err(super::LOCKED.into());
        }
        if ORPHANED.get() {
            return Err("Sauron's keyring can't be opened (test).".into());
        }
        let items = ITEMS.lock().unwrap();
        let copies = |kind: Kind| -> Vec<Zeroizing<Vec<u8>>> {
            let Some(items) = items.as_ref() else {
                return Vec::new();
            };
            vaults
                .iter()
                .find_map(|v| items.get(&(v.clone(), kind.purpose())))
                .map(|found| vec![Zeroizing::new(found.clone())])
                .unwrap_or_default()
        };
        Ok(super::Seen {
            profiles: copies(Kind::Profile),
            passwords: copies(Kind::Password),
            own: true,
        })
    }

    pub(super) fn run(
        access: Access,
        vault: &str,
        kind: Kind,
        action: Action<'_>,
    ) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        // Works while locked, as the real one does.
        if let Action::Reset(vaults) = action {
            RESETS.set(RESETS.get() + 1);
            ORPHANED.set(false);
            if let Some(items) = ITEMS.lock().unwrap().as_mut() {
                items.retain(|(v, _), _| !vaults.contains(v));
            }
            return Ok(None);
        }
        if LOCKED.get() {
            if access == Access::Background || CANCEL.get() {
                return Err(super::LOCKED.into());
            }
            LOCKED.set(false);
        }
        if ORPHANED.get() && !matches!(action, Action::Open) {
            return Err("Sauron's keyring can't be opened (test).".into());
        }
        if matches!(action, Action::Store(_) | Action::Forget) {
            match KILL_AFTER.get() {
                Some(0) => {
                    KILL_AFTER.set(None);
                    panic!("Sauron was killed (test)");
                }
                left => KILL_AFTER.set(left.map(|n| n - 1)),
            }
        }
        let mut items = ITEMS.lock().unwrap();
        let items = items.get_or_insert_with(HashMap::new);
        let key = (vault.to_owned(), kind.purpose());
        match action {
            Action::Store(_) if write_fails() => {
                if FAIL_SILENTLY.get() {
                    Ok(None)
                } else {
                    Err("The keyring failed to save (test).".into())
                }
            }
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
            Action::Open | Action::Reset(_) => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hurried_job_leaves_time_to_lock_up_and_ends_at_its_deadline() {
        use std::time::Duration;
        assert!(HURRY.get().is_none());
        within(Duration::from_secs(9), || {
            let end = HURRY.get().unwrap();
            let left = hurried(end).unwrap();
            assert!(left <= Duration::from_secs(9) - HURRIED_RELOCK);
            assert!(left > Duration::from_secs(8));
            // One inside another ends with its own, then goes back.
            within(Duration::ZERO, || {
                assert_eq!(hurried(HURRY.get().unwrap()).unwrap_err(), NO_ANSWER);
            });
            assert_eq!(HURRY.get(), Some(end));
        });
        let _ = std::panic::catch_unwind(|| within(Duration::ZERO, || panic!("test")));
        assert!(HURRY.get().is_none());
    }

    /// Never past its deadline, however long another job holds the keyring
    /// (someone answering the desktop's own window, say).
    #[test]
    fn a_hurried_job_never_waits_for_a_slow_one() {
        use std::time::{Duration, Instant};
        async fn slow() -> Result<(), String> {
            tokio::time::sleep(Duration::from_secs(30)).await;
            Ok(())
        }
        let begun = Instant::now();
        std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(|| {
                    let ended = within(Duration::from_millis(500), || {
                        // Its relocking would look for the real keyring.
                        on_the_bus(PATIENCE, Duration::ZERO, slow())
                    });
                    assert_eq!(ended.unwrap_err(), NO_ANSWER);
                });
            }
        });
        let took = begun.elapsed();
        assert!(took < Duration::from_secs(2), "{took:?}");
    }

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
    fn an_unclear_reply_never_deletes_the_keyring_password() {
        assert_eq!(presence(Ok(false)), Presence::Absent);
        assert_eq!(presence(Ok(true)), Presence::Present);
        // No connection or a failed lookup: can't tell, so nothing goes.
        assert_eq!(presence(Err(LOCKED.into())), Presence::Unknown);
        assert!(may_remove_password(Presence::Absent));
        assert!(!may_remove_password(Presence::Present));
        assert!(!may_remove_password(Presence::Unknown));
    }

    #[test]
    fn only_saving_creates_a_keyring() {
        assert!(creates(&Action::Store(b"s")));
        assert!(!creates(&Action::Read));
        assert!(!creates(&Action::Exists));
        assert!(!creates(&Action::Forget));
        assert!(!creates(&Action::Open));
        assert!(!creates(&Action::Reset(&[])));
    }

    #[test]
    fn only_a_read_on_the_persons_behalf_moves_an_old_secret() {
        assert!(moves_on_read(&Action::Read, Access::Interactive, false));
        assert!(!moves_on_read(&Action::Read, Access::Background, false));
        assert!(!moves_on_read(&Action::Exists, Access::Interactive, false));
        assert!(!moves_on_read(&Action::Forget, Access::Interactive, false));
        assert!(!moves_on_read(
            &Action::Store(b"s"),
            Access::Interactive,
            false
        ));
    }

    #[test]
    fn a_keyring_that_cant_hold_sauron_s_own_isnt_asked_on_every_read() {
        // KWallet or KeePassXC said no once, or a move failed once: reads
        // leave the secret where it is for the rest of the run instead of
        // making and deleting an item each time.
        assert!(!moves_on_read(&Action::Read, Access::Interactive, true));
    }

    #[test]
    fn a_failed_verified_save_puts_back_what_was_there() {
        let vault = "/test/keyring/verified-save";
        store_profile(vault, b"before").unwrap();
        for silently in [false, true] {
            fake::FAIL_SILENTLY.set(silently);
            fake::FAIL_AFTER.set(Some(0));
            assert!(Access::Interactive
                .save_verified_profile(vault, b"after", Some(b"before"))
                .is_err());
            assert_eq!(*read_profile(vault).unwrap(), b"before".to_vec());
        }
        // With nothing before, nothing is left.
        let fresh = "/test/keyring/verified-save-fresh";
        fake::FAIL_AFTER.set(Some(0));
        assert!(store_verified(fresh, b"pass", None).is_err());
        assert_eq!(read(fresh).unwrap_err(), NOT_SET_UP);
        fake::FAIL_SILENTLY.set(false);
        store_verified(fresh, b"pass", None).unwrap();
        assert_eq!(*read(fresh).unwrap(), b"pass".to_vec());
        forget(fresh).unwrap();
        forget_profile(vault).unwrap();
    }

    #[test]
    fn checking_the_login_keyring_never_opens_it() {
        assert!(!login_locked());
        unlock_login().unwrap();
        fake::LOCKED.set(true);
        assert!(login_locked());
        assert!(fake::LOCKED.get(), "the check asked to unlock it");
        // Asked for on purpose, and cancelled: still locked.
        fake::CANCEL.set(true);
        assert_eq!(unlock_login().unwrap_err(), LOCKED);
        assert!(login_locked());
        fake::CANCEL.set(false);
        unlock_login().unwrap();
        assert!(!login_locked());
    }

    #[test]
    fn errors_read_like_the_python_helper() {
        assert_eq!(
            unavailable(Error::Unavailable),
            "Desktop keyring unavailable (Unavailable). Use your directory password."
        );
    }
}
