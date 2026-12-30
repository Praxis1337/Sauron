//! Your phone as Sauron's security key.
//!
//! The phone holds a passkey for Sauron. Pairing and every later use go
//! through the "hybrid" passkey protocol: Sauron shows a QR code, the phone
//! scans it, the two find each other over Bluetooth (so the phone must be
//! nearby) and talk through an end-to-end encrypted tunnel relayed by the
//! phone maker's server. Each time, you approve on the phone (fingerprint,
//! face or screen lock).
//!
//! The passkey's PRF extension gives back the same 32-byte secret for the same
//! salt, and only after that approval. Sauron uses it as the key that
//! encrypts your folder password (see `vault::phone`), so the password is
//! never stored anywhere it could be read without the phone.
use std::time::Duration;

use libwebauthn::ops::webauthn::{
    GetAssertionRequest, GetAssertionRequestExtensions, MakeCredentialPrfInput,
    MakeCredentialRequest, MakeCredentialsRequestExtensions, PrfInput, PrfInputValue,
    ResidentKeyRequirement, UserVerificationRequirement,
};
use libwebauthn::proto::ctap2::{
    Ctap2CredentialType, Ctap2PublicKeyCredentialDescriptor, Ctap2PublicKeyCredentialRpEntity,
    Ctap2PublicKeyCredentialType, Ctap2PublicKeyCredentialUserEntity,
};
use libwebauthn::transport::hybrid::channel::{HybridChannel, HybridUxUpdate, PxpUpdate};
use libwebauthn::transport::hybrid::qr_code_device::{
    PxpQrCodeDevice, PxpTransports, QrCodeOperationHint,
};
use libwebauthn::transport::{Channel as _, ChannelSettings, Device};
use libwebauthn::webauthn::WebAuthn;
use libwebauthn::UvUpdate;
use serde_bytes::ByteBuf;
use tokio::sync::oneshot;
use zeroize::Zeroizing;

/// The name the passkey is saved under on the phone.
const RP_ID: &str = "praxis-13.github.io";
const ORIGIN: &str = "https://praxis-13.github.io";
const RP_NAME: &str = "Sauron";
/// How long the phone has to answer each request.
const TIMEOUT: Duration = Duration::from_secs(120);

/// What the phone gave back when it was paired.
#[derive(Clone)]
pub struct Paired {
    /// The passkey's id, to ask the phone for that one later.
    pub credential: Vec<u8>,
    pub secret: Zeroizing<[u8; 32]>,
}

impl std::fmt::Debug for Paired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Paired").finish_non_exhaustive()
    }
}

/// What to ask the phone for.
#[derive(Clone, Debug)]
pub enum Job {
    /// Save a new Sauron passkey and return its secret for `salt`.
    Pair { salt: [u8; 32], user: String },
    /// The secret of an existing passkey for `salt`.
    Secret { credential: Vec<u8>, salt: [u8; 32] },
}

/// Where the live phone handshake currently stands, for the UI animation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Generating the session and QR code.
    Preparing,
    /// Showing the QR code and listening for the phone's Bluetooth advert.
    Qr,
    /// The phone scanned the code: opening and securing the encrypted tunnel.
    Connecting,
    /// Connected: waiting for fingerprint, face, or screen lock on the phone.
    Approve,
    /// The connection hit an error.
    Error,
}

/// Progress, then one result.
#[derive(Clone)]
pub enum Event {
    /// Show this as a QR code for the phone to scan.
    Qr(String),
    /// Handshake phase for the live visual stage.
    Stage(Stage),
    /// Where things stand, in words.
    Status(String),
    Paired(Result<Paired, String>),
    Secret(Result<Zeroizing<[u8; 32]>, String>),
}

impl std::fmt::Debug for Event {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Event::Qr(_) => f.write_str("Qr"),
            Event::Stage(s) => write!(f, "Stage({s:?})"),
            Event::Status(s) => write!(f, "Status({s})"),
            Event::Paired(r) => write!(f, "Paired(ok: {})", r.is_ok()),
            Event::Secret(r) => write!(f, "Secret(ok: {})", r.is_ok()),
        }
    }
}

/// Run `job` on its own thread, reporting through `send`; the last event is
/// its result. Returns at once. Dropping what it returns ends the job: the
/// connection to the phone closes, so approving there later does nothing.
#[must_use]
pub fn start(job: Job, send: impl Fn(Event) + Send + Sync + 'static) -> oneshot::Sender<()> {
    let (running, dropped) = oneshot::channel();
    let send = std::sync::Arc::new(send);
    let _ = std::thread::Builder::new()
        .name("sauron-phone".into())
        .spawn(move || {
            // The same runtime as a plain `#[tokio::main]`: the Bluetooth
            // scanning and the tunnel run several tasks at once.
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(e) => {
                    let e = format!("Phone unlock couldn't start ({e}).");
                    return send(match job {
                        Job::Pair { .. } => Event::Paired(Err(e)),
                        Job::Secret { .. } => Event::Secret(Err(e)),
                    });
                }
            };
            runtime.block_on(until_dropped(dropped, async {
                let report = send.clone();
                let status = move |s: &str| report(Event::Status(s.into()));
                match job {
                    Job::Pair { salt, user } => {
                        let result = within(pair(&salt, &user, &send, &status)).await;
                        send(Event::Paired(result));
                    }
                    Job::Secret { credential, salt } => {
                        let result =
                            within(secret(&credential, &salt, false, &send, &status)).await;
                        send(Event::Secret(result));
                    }
                }
            }));
            // Don't wait for a tunnel that is still closing.
            runtime.shutdown_background();
        });
    running
}

/// `job`, given up as soon as the other end of `dropped` is.
async fn until_dropped(dropped: oneshot::Receiver<()>, job: impl std::future::Future<Output = ()>) {
    futures_util::future::select(std::pin::pin!(job), dropped).await;
}

/// `job`, given up after a while so a phone that never answers doesn't hang
/// Sauron.
async fn within<T>(job: impl std::future::Future<Output = Result<T, String>>) -> Result<T, String> {
    tokio::time::timeout(TIMEOUT + Duration::from_secs(30), job)
        .await
        .unwrap_or_else(|_| Err("Your phone didn't answer in time. Try again.".into()))
}

async fn available() -> Result<(), String> {
    if libwebauthn::transport::hybrid::is_available().await {
        Ok(())
    } else {
        Err("This computer has no Bluetooth that Sauron can use, which phone unlock needs to find your phone.".into())
    }
}

/// The words beside a code, and once Sauron looks for the phone. Some phones
/// need a second code to finish: its words say the first one worked.
pub fn scan_words(second: bool) -> (&'static str, &'static str) {
    if second {
        (
            "Almost done: your phone saved the passkey. Scan this new code to finish.",
            "Almost done: looking for your phone nearby. Scan the new code if you haven’t.",
        )
    } else {
        (
            "Scan the code with your phone's camera.",
            "Looking for your phone nearby…",
        )
    }
}

/// Show a QR code and wait for the phone to connect. `second`: it's the one
/// that finishes a pairing.
async fn connect(
    hint: QrCodeOperationHint,
    second: bool,
    send: &std::sync::Arc<impl Fn(Event) + Send + Sync + 'static>,
    status: &(impl Fn(&str) + Clone + Send + 'static),
) -> Result<(PxpQrCodeDevice, HybridChannel), String> {
    available().await?;
    let mut device = PxpQrCodeDevice::new_transient(hint, PxpTransports::CloudAssistedOrLocal)
        .map_err(|e| format!("Phone unlock couldn't start ({e:?})."))?;
    send(Event::Qr(device.qr_code.to_string()));
    send(Event::Stage(Stage::Qr));
    let (scan, near) = scan_words(second);
    status(scan);
    let channel = device
        .channel(ChannelSettings::default())
        .await
        .map_err(|e| format!("Couldn't reach your phone ({e:?}). Keep Bluetooth on, on the phone, and stay near this computer."))?;
    let mut updates = channel.get_ux_update_receiver();
    let status = status.clone();
    let stage_send = send.clone();
    tokio::spawn(async move {
        while let Ok(update) = updates.recv().await {
            // `ProximityCheck` fires while waiting for the phone to scan and
            // start advertising, so the QR code must stay visible until
            // `Connecting` confirms the phone was heard over Bluetooth.
            let (stage, words) = match update {
                HybridUxUpdate::PxpUpdate(PxpUpdate::ProximityCheck) => (Stage::Qr, near),
                HybridUxUpdate::PxpUpdate(PxpUpdate::Connecting) => {
                    (Stage::Connecting, "Connecting to your phone…")
                }
                HybridUxUpdate::PxpUpdate(PxpUpdate::Authenticating) => {
                    (Stage::Connecting, "Securing the connection…")
                }
                HybridUxUpdate::PxpUpdate(PxpUpdate::Connected)
                | HybridUxUpdate::UvUpdate(UvUpdate::PresenceRequired) => {
                    (Stage::Approve, "Approve on your phone.")
                }
                HybridUxUpdate::PxpUpdate(PxpUpdate::Error(_)) => {
                    (Stage::Error, "The connection to your phone had a problem.")
                }
                HybridUxUpdate::UvUpdate(_) => (Stage::Approve, "Follow the steps on your phone."),
            };
            stage_send(Event::Stage(stage));
            status(words);
        }
    });
    Ok((device, channel))
}

async fn pair(
    salt: &[u8; 32],
    user: &str,
    send: &std::sync::Arc<impl Fn(Event) + Send + Sync + 'static>,
    status: &(impl Fn(&str) + Clone + Send + 'static),
) -> Result<Paired, String> {
    let (_device, mut channel) =
        connect(QrCodeOperationHint::MakeCredential, false, send, status).await?;
    let mut challenge = [0u8; 32];
    random(&mut challenge)?;
    let mut user_id = [0u8; 16];
    random(&mut user_id)?;
    let request = MakeCredentialRequest {
        hints: vec![],
        authenticator_attachment: None,
        challenge: challenge.to_vec(),
        origin: ORIGIN.to_owned(),
        top_origin: None,
        relying_party: Ctap2PublicKeyCredentialRpEntity::new(RP_ID, RP_NAME),
        user: Ctap2PublicKeyCredentialUserEntity::new(&user_id, user, &format!("{user} (Sauron)")),
        resident_key: Some(ResidentKeyRequirement::Required),
        user_verification: UserVerificationRequirement::Required,
        algorithms: vec![Ctap2CredentialType::default()],
        exclude: None,
        extensions: Some(MakeCredentialsRequestExtensions {
            prf: Some(MakeCredentialPrfInput {
                eval: Some(PrfInputValue {
                    first: salt.to_vec(),
                    second: None,
                }),
            }),
            ..Default::default()
        }),
        attestation: None,
        attestation_formats: vec![],
        timeout: TIMEOUT,
    };
    let response = channel
        .webauthn_make_credential(&request)
        .await
        .map_err(|e| format!("Your phone didn't save the passkey ({e:?})."));
    channel.close().await;
    let response = response?;
    let prf = response.unsigned_extensions_output.prf.clone();
    let credential: Ctap2PublicKeyCredentialDescriptor = (&response.authenticator_data)
        .try_into()
        .map_err(|_| "Your phone's answer had no passkey in it.".to_string())?;
    let credential = credential.id.to_vec();
    if let Some(results) = prf.as_ref().and_then(|p| p.results.as_ref()) {
        return Ok(Paired {
            credential,
            secret: Zeroizing::new(results.first),
        });
    }
    if prf.and_then(|p| p.enabled) != Some(true) {
        return Err("Your phone saved the passkey but can't give Sauron the secret it needs (the PRF feature). Phone unlock needs a recent Android or iOS 18 or later. Delete the Sauron passkey from your phone.".into());
    }
    // Some phones only turn the secret on when the passkey is made: ask for
    // it once more.
    let secret = secret(&credential, salt, true, send, status)
        .await
        .map_err(|e| {
            format!("{e} Delete the new Sauron passkey from your phone, then try again.")
        })?;
    Ok(Paired { credential, secret })
}

async fn secret(
    credential: &[u8],
    salt: &[u8; 32],
    second: bool,
    send: &std::sync::Arc<impl Fn(Event) + Send + Sync + 'static>,
    status: &(impl Fn(&str) + Clone + Send + 'static),
) -> Result<Zeroizing<[u8; 32]>, String> {
    let (_device, mut channel) = connect(
        QrCodeOperationHint::GetAssertionRequest,
        second,
        send,
        status,
    )
    .await?;
    let mut challenge = [0u8; 32];
    random(&mut challenge)?;
    let request = GetAssertionRequest {
        hints: vec![],
        relying_party_id: RP_ID.to_owned(),
        challenge: challenge.to_vec(),
        origin: ORIGIN.to_owned(),
        top_origin: None,
        allow: vec![Ctap2PublicKeyCredentialDescriptor {
            r#type: Ctap2PublicKeyCredentialType::PublicKey,
            id: ByteBuf::from(credential.to_vec()),
            transports: None,
        }],
        user_verification: UserVerificationRequirement::Required,
        extensions: Some(GetAssertionRequestExtensions {
            prf: Some(PrfInput {
                eval: Some(PrfInputValue {
                    first: salt.to_vec(),
                    second: None,
                }),
                eval_by_credential: Default::default(),
            }),
            ..Default::default()
        }),
        timeout: TIMEOUT,
    };
    let response = channel.webauthn_get_assertion(&request).await.map_err(|e| {
        format!(
            "Your phone didn't approve ({e:?}). Use the phone you set up, with its Sauron passkey."
        )
    });
    channel.close().await;
    let results = response?
        .assertions
        .into_iter()
        .next()
        .and_then(|a| a.unsigned_extensions_output)
        .and_then(|u| u.prf)
        .and_then(|p| p.results)
        .ok_or("Your phone approved but gave no secret back. Set up phone unlock again.")?;
    Ok(Zeroizing::new(results.first))
}

fn random(out: &mut [u8]) -> Result<(), String> {
    use std::io::Read;
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(out))
        .map_err(|e| format!("No randomness available: {e}"))
}

/// The QR code's modules, row by row (true is dark), and its width.
pub fn qr_modules(text: &str) -> Option<(usize, Vec<bool>)> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    let width = code.width();
    let dark = code
        .to_colors()
        .into_iter()
        .map(|c| c == qrcode::Color::Dark)
        .collect();
    Some((width, dark))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_codes_are_square() {
        let (width, modules) = qr_modules("FIDO:/1234567890").unwrap();
        assert_eq!(modules.len(), width * width);
        assert!(modules.iter().any(|m| *m) && modules.iter().any(|m| !m));
    }

    #[test]
    fn a_request_ends_when_it_is_cancelled() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (running, dropped) = oneshot::channel();
        // Held by the request, as its connection to the phone is.
        let (connection, closed) = oneshot::channel::<()>();
        let phone_never_answers = async move {
            let _connection = connection;
            std::future::pending::<()>().await
        };
        runtime.block_on(async {
            let request = tokio::spawn(until_dropped(dropped, phone_never_answers));
            tokio::task::yield_now().await;
            assert!(!request.is_finished(), "it waits for the phone");
            drop(running);
            let ended = tokio::time::timeout(Duration::from_secs(5), request).await;
            ended.expect("it ends at once").unwrap();
            assert!(closed.await.is_err(), "the connection went with it");
        });
    }
}
