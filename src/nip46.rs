//! NIP-46 remote signer login (`nostrconnect://` / Nostr Connect).
//!
//! The app generates a throwaway NIP-46 transport key (`client_secret_hex`) and
//! displays a `nostrconnect://` QR code. The user's remote signer scans it,
//! connects over the listed relays, echoes the pairing secret, and then signs
//! requests. The user's nsec never leaves the signer.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use futures::Stream;
use nostr_sdk::prelude::*;
use serde::{Deserialize, Deserializer, Serialize};

pub const APP_NAME: &str = "nostube-desktop";
pub const APP_URL: &str = "https://nostu.be";
pub const APP_ICON_URL: &str = "https://nostu.be/apple-touch-icon.png";
pub const CONNECT_PERMISSIONS: &[&str] = &[
    "get_public_key",
    "sign_event:0",
    "sign_event:1",
    "sign_event:3",
    "sign_event:5",
    "sign_event:7",
    "sign_event:1111",
    "sign_event:1311",
    "sign_event:1984",
    "sign_event:9734",
    "sign_event:10000",
    "sign_event:10002",
    "sign_event:10020",
    "sign_event:30005",
    // Read and update the private (encrypted) part of the user's own mute list.
    "nip44_encrypt",
    "nip44_decrypt",
    "nip04_decrypt",
];
pub const DEFAULT_RELAYS: &[&str] = &[
    "wss://relay.nostu.be",
    "wss://relay.divine.video",
    "wss://relay.primal.net",
    "wss://nos.lol",
];

const POLL_INTERVAL: Duration = Duration::from_millis(200);
const CONNECT_WAIT: Duration = Duration::from_secs(4);
const SUBSCRIPTION_LOOKBACK: Duration = Duration::from_secs(60);

/// Persisted NIP-46 session. `client_secret_hex` is only the app-generated
/// transport key for encrypting NIP-46 traffic, never a user secret key.
#[derive(Clone, Serialize, Deserialize)]
pub struct Nip46Session {
    pub user_pubkey: String,
    pub remote_pubkey: String,
    pub client_secret_hex: String,
    pub relays: Vec<String>,
    pub created_at: u64,
    #[serde(default)]
    pub granted_permissions: Vec<String>,
}

impl Nip46Session {
    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string(self).context("failed to serialize NIP-46 session")
    }

    pub fn from_json(json: &str) -> Result<Self> {
        let session: Self = serde_json::from_str(json).context("failed to parse NIP-46 session")?;

        let user_pubkey = public_key_from_hex_strict(&session.user_pubkey)
            .context("invalid user pubkey in NIP-46 session")?;
        let remote_pubkey = public_key_from_hex_strict(&session.remote_pubkey)
            .context("invalid remote signer pubkey in NIP-46 session")?;
        let client_secret_hex = session.client_secret_hex.trim().to_ascii_lowercase();
        keys_from_secret_hex(&client_secret_hex).context("invalid client key in NIP-46 session")?;

        let relays = normalize_relays(&session.relays)?;
        if relays.is_empty() {
            bail!("NIP-46 session has no relays");
        }

        let granted_permissions = session
            .granted_permissions
            .into_iter()
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty())
            .collect();

        Ok(Self {
            user_pubkey: user_pubkey.to_hex(),
            remote_pubkey: remote_pubkey.to_hex(),
            client_secret_hex,
            relays,
            created_at: session.created_at,
            granted_permissions,
        })
    }

    #[allow(dead_code)]
    pub fn client_pubkey_hex(&self) -> Result<String> {
        Ok(keys_from_secret_hex(&self.client_secret_hex)?
            .public_key()
            .to_hex())
    }
}

/// Typed community actions that can be requested from the remote signer.
/// Each action maps to an explicit `sign_event:<kind>` permission; blanket
/// `sign_event` permissions are never requested or accepted.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommunityAction {
    FollowSet,   // kind 10020
    RelayList,   // kind 10002
    MuteList,    // kind 10000
    Comment,     // kind 1111
    Reaction,    // kind 7
    Report,      // kind 1984
    LiveChat,    // kind 1311
    LegacyReply, // kind 1
    ZapRequest,  // kind 9734, sent to a Lightning provider and never published
    Playlist,    // kind 30005
    Deletion,    // kind 5
}

#[allow(dead_code)]
impl CommunityAction {
    pub const ALL: &'static [Self] = &[
        Self::FollowSet,
        Self::RelayList,
        Self::MuteList,
        Self::Comment,
        Self::Reaction,
        Self::Report,
        Self::LiveChat,
        Self::LegacyReply,
        Self::ZapRequest,
        Self::Playlist,
        Self::Deletion,
    ];

    pub fn kind(self) -> u16 {
        match self {
            Self::FollowSet => 10020,
            Self::RelayList => 10002,
            Self::MuteList => 10000,
            Self::Comment => 1111,
            Self::Reaction => 7,
            Self::Report => 1984,
            Self::LiveChat => 1311,
            Self::LegacyReply => 1,
            Self::ZapRequest => 9734,
            Self::Playlist => 30005,
            Self::Deletion => 5,
        }
    }

    pub fn permission_string(self) -> String {
        format!("sign_event:{}", self.kind())
    }
}

/// Returns the explicit `sign_event:<kind>` permission strings for all
/// supported community actions (without blanket `sign_event`).
#[allow(dead_code)]
pub fn community_permissions() -> Vec<String> {
    CommunityAction::ALL
        .iter()
        .map(|action| action.permission_string())
        .collect()
}

/// Returns `true` if `session` grants the explicit `sign_event:<kind>`
/// permission for `action`. A blanket `sign_event` wildcard is not accepted.
#[allow(dead_code)]
pub fn has_permission_for_action(session: &Nip46Session, action: CommunityAction) -> bool {
    let required = action.permission_string();
    session
        .granted_permissions
        .iter()
        .any(|perm| perm.trim() == required)
}

/// Draft signing request bound to a specific account pubkey and session
/// generation so stale or cross-account responses are rejected before publish.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignRequest {
    pub action: CommunityAction,
    pub expected_author_pubkey: String,
    pub unsigned_kind: u16,
    pub unsigned_content: String,
    pub unsigned_tags: Vec<Vec<String>>,
    pub session_generation: u64,
}

/// Outcome of a remote signing request. Only `Signed` carries a verified event
/// safe to hand off for publishing.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub enum SignOutcome {
    Signed { event: Event, generation: u64 },
    Rejected { reason: String },
    Timeout,
    Cancelled,
    AccountChanged,
    PermissionMissing { action: CommunityAction },
    VerificationFailed { reason: String },
}

/// Verifies that a returned signed event matches the active account/session
/// generation and the exact unsigned draft requested.
#[allow(dead_code, clippy::result_large_err)]
pub fn verify_signed_event(
    request: &SignRequest,
    signed: &Event,
    active_pubkey: &str,
    active_generation: u64,
) -> std::result::Result<(), SignOutcome> {
    if active_generation != request.session_generation
        || !active_pubkey.eq_ignore_ascii_case(&request.expected_author_pubkey)
    {
        return Err(SignOutcome::AccountChanged);
    }

    if signed.verify().is_err() {
        return Err(SignOutcome::VerificationFailed {
            reason: "invalid event id or signature".to_string(),
        });
    }

    if !signed
        .pubkey
        .to_hex()
        .eq_ignore_ascii_case(&request.expected_author_pubkey)
    {
        return Err(SignOutcome::VerificationFailed {
            reason: "signed event author pubkey mismatch".to_string(),
        });
    }

    if signed.kind.as_u16() != request.unsigned_kind {
        return Err(SignOutcome::VerificationFailed {
            reason: "signed event kind mismatch".to_string(),
        });
    }

    if signed.content != request.unsigned_content {
        return Err(SignOutcome::VerificationFailed {
            reason: "signed event content mismatch".to_string(),
        });
    }

    let signed_tags: Vec<Vec<String>> = signed
        .tags
        .iter()
        .map(|tag| tag.as_slice().to_vec())
        .collect();
    if signed_tags != request.unsigned_tags {
        return Err(SignOutcome::VerificationFailed {
            reason: "signed event tags mismatch".to_string(),
        });
    }

    Ok(())
}

/// Abstraction for signing community events so callers and tests can inject a
/// fake signer without talking to live relays.
#[allow(dead_code)]
pub trait EventSigner: Send + Sync {
    fn sign_event<'a>(
        &'a self,
        request: SignRequest,
        active_pubkey: &'a str,
        active_generation: u64,
        timeout: Duration,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = SignOutcome> + Send + 'a>>;
}

impl EventSigner for Nip46Session {
    fn sign_event<'a>(
        &'a self,
        request: SignRequest,
        active_pubkey: &'a str,
        active_generation: u64,
        timeout: Duration,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = SignOutcome> + Send + 'a>> {
        Box::pin(sign_event_with_session(
            self,
            request,
            active_pubkey,
            active_generation,
            timeout,
        ))
    }
}

#[path = "nip46_pairing.rs"]
mod pairing;
pub use pairing::*;

/// Waits for a signer to scan the QR code, confirms the pairing secret, then
/// fetches the user's public key. Always disconnects before returning.
pub async fn wait_for_connection(
    attempt: PairingAttempt,
    cancel: Arc<AtomicBool>,
    timeout: Duration,
) -> Result<Nip46Session> {
    let keys = keys_from_secret_hex(&attempt.client_secret_hex)?;
    let client_pubkey = keys.public_key();
    let client = Client::default();
    let deadline = Instant::now() + timeout;

    let outcome = tokio::time::timeout(timeout, async {
        add_relays(&client, &attempt.relays).await?;
        if cancel.load(Ordering::Relaxed) {
            bail!("pairing cancelled");
        }
        client.connect().and_wait(CONNECT_WAIT.min(timeout)).await;
        if cancel.load(Ordering::Relaxed) {
            bail!("pairing cancelled");
        }

        // Create the notification stream before subscribing so no response
        // published right after the REQ is missed.
        let mut notifications = client.notifications();
        client
            .subscribe(chat_filter(client_pubkey))
            .await
            .context("failed to subscribe to NIP-46 relays")?;

        let remote_pubkey = await_connect_confirmation(
            &client,
            &keys,
            &mut notifications,
            &attempt.secret,
            &cancel,
        )
        .await?;

        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            bail!("timed out waiting for remote signer");
        }
        let result = send_request(
            &client,
            &keys,
            &remote_pubkey,
            "get_public_key",
            Vec::new(),
            &mut notifications,
            Some(cancel.as_ref()),
            remaining,
        )
        .await?;
        let user_pubkey_hex = result
            .as_str()
            .context("get_public_key response was not a string")?;
        let user_pubkey = public_key_from_hex_strict(user_pubkey_hex)
            .context("get_public_key response was not a valid hex pubkey")?;

        Ok(Nip46Session {
            user_pubkey: user_pubkey.to_hex(),
            remote_pubkey: remote_pubkey.to_hex(),
            client_secret_hex: attempt.client_secret_hex.clone(),
            relays: attempt.relays.clone(),
            created_at: Timestamp::now().as_secs(),
            granted_permissions: CONNECT_PERMISSIONS
                .iter()
                .map(|p| (*p).to_owned())
                .collect(),
        })
    })
    .await;

    client.disconnect().await;
    match outcome {
        Ok(result) => result,
        Err(_) => Err(anyhow::anyhow!("timed out waiting for remote signer")),
    }
}

/// Requests a NIP-46 `sign_event` signature for a typed community action and
/// verifies the returned event against the active account, generation, draft
/// contents, and transport key separation.
#[allow(dead_code)]
pub async fn sign_event_with_session(
    session: &Nip46Session,
    request: SignRequest,
    active_pubkey: &str,
    active_generation: u64,
    timeout: Duration,
) -> SignOutcome {
    if active_generation != request.session_generation
        || !active_pubkey.eq_ignore_ascii_case(&request.expected_author_pubkey)
        || !session
            .user_pubkey
            .eq_ignore_ascii_case(&request.expected_author_pubkey)
    {
        return SignOutcome::AccountChanged;
    }

    // Accounts paired before zaps existed lack this permission. The signer asks then.
    if request.action != CommunityAction::ZapRequest
        && !has_permission_for_action(session, request.action)
    {
        return SignOutcome::PermissionMissing {
            action: request.action,
        };
    }

    let keys = match keys_from_secret_hex(&session.client_secret_hex) {
        Ok(keys) => keys,
        Err(err) => {
            return SignOutcome::VerificationFailed {
                reason: err.to_string(),
            };
        }
    };
    let remote_pubkey = match public_key_from_hex_strict(&session.remote_pubkey) {
        Ok(pubkey) => pubkey,
        Err(err) => {
            return SignOutcome::VerificationFailed {
                reason: err.to_string(),
            };
        }
    };
    let transport_pubkey_hex = keys.public_key().to_hex();
    if transport_pubkey_hex.eq_ignore_ascii_case(&request.expected_author_pubkey) {
        return SignOutcome::VerificationFailed {
            reason: "transport key must not be used as event author".to_string(),
        };
    }

    let unsigned = serde_json::json!({
        "kind": request.unsigned_kind,
        "created_at": Timestamp::now().as_secs(),
        "tags": request.unsigned_tags,
        "content": request.unsigned_content,
    });
    let unsigned_json = match serde_json::to_string(&unsigned) {
        Ok(json) => json,
        Err(err) => {
            return SignOutcome::VerificationFailed {
                reason: err.to_string(),
            };
        }
    };

    let client_pubkey = keys.public_key();
    let client = Client::default();
    let deadline = Instant::now() + timeout;

    let outcome = tokio::time::timeout(timeout, async {
        add_relays(&client, &session.relays)
            .await
            .map_err(SendRequestError::Other)?;
        client.connect().and_wait(CONNECT_WAIT.min(timeout)).await;

        let mut notifications = client.notifications();
        client
            .subscribe(chat_filter(client_pubkey))
            .await
            .context("failed to subscribe to NIP-46 relays")
            .map_err(SendRequestError::Other)?;

        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(SendRequestError::Timeout);
        }

        send_request_typed(
            &client,
            &keys,
            &remote_pubkey,
            "sign_event",
            vec![unsigned_json],
            &mut notifications,
            None,
            remaining,
        )
        .await
    })
    .await;

    client.disconnect().await;

    let result = match outcome {
        Ok(Ok(value)) => value,
        Ok(Err(SendRequestError::Timeout)) | Err(_) => return SignOutcome::Timeout,
        Ok(Err(SendRequestError::Cancelled)) => return SignOutcome::Cancelled,
        Ok(Err(SendRequestError::SignerError(reason))) => return SignOutcome::Rejected { reason },
        Ok(Err(SendRequestError::Other(err))) => {
            return SignOutcome::Rejected {
                reason: err.to_string(),
            };
        }
    };

    let Some(event_json) = result.as_str() else {
        return SignOutcome::VerificationFailed {
            reason: "sign_event response was not a JSON string".to_string(),
        };
    };

    let signed = match Event::from_json(event_json) {
        Ok(event) => event,
        Err(err) => {
            return SignOutcome::VerificationFailed {
                reason: format!("invalid signed event JSON: {err}"),
            };
        }
    };

    if signed
        .pubkey
        .to_hex()
        .eq_ignore_ascii_case(&transport_pubkey_hex)
    {
        return SignOutcome::VerificationFailed {
            reason: "event was signed by transport key instead of user key".to_string(),
        };
    }

    if let Err(err_outcome) =
        verify_signed_event(&request, &signed, active_pubkey, active_generation)
    {
        return err_outcome;
    }

    SignOutcome::Signed {
        event: signed,
        generation: active_generation,
    }
}

/// Sends a NIP-46 `ping` and waits for a `pong` response.
pub async fn ping(session: &Nip46Session, timeout: Duration) -> Result<()> {
    let keys = keys_from_secret_hex(&session.client_secret_hex)?;
    let remote_pubkey = public_key_from_hex_strict(&session.remote_pubkey)
        .context("invalid remote signer pubkey in NIP-46 session")?;
    let client_pubkey = keys.public_key();
    let client = Client::default();
    let deadline = Instant::now() + timeout;

    let operation = async {
        add_relays(&client, &session.relays).await?;
        client.connect().and_wait(CONNECT_WAIT.min(timeout)).await;

        let mut notifications = client.notifications();
        client
            .subscribe(chat_filter(client_pubkey))
            .await
            .context("failed to subscribe to NIP-46 relays")?;

        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            bail!("timed out waiting for remote signer");
        }
        let result = send_request(
            &client,
            &keys,
            &remote_pubkey,
            "ping",
            Vec::new(),
            &mut notifications,
            None,
            remaining,
        )
        .await?;
        if result.as_str() != Some("pong") {
            bail!("remote signer returned an unexpected ping response");
        }
        Ok(())
    };

    let outcome = tokio::time::timeout(timeout, operation).await;
    client.disconnect().await;
    match outcome {
        Ok(result) => result,
        Err(_) => Err(anyhow::anyhow!("timed out waiting for remote signer ping")),
    }
}

/// Asks the remote signer to decrypt `ciphertext` that the user encrypted to themselves
/// (NIP-51 private list content). Uses `nip04_decrypt` for legacy `?iv=` payloads and
/// `nip44_decrypt` otherwise. Signers paired before decrypt permissions were requested
/// may refuse or prompt.
pub async fn decrypt_own_content(
    session: &Nip46Session,
    ciphertext: &str,
    timeout: Duration,
) -> Result<String> {
    let keys = keys_from_secret_hex(&session.client_secret_hex)?;
    let remote_pubkey = public_key_from_hex_strict(&session.remote_pubkey)
        .context("invalid remote signer pubkey in NIP-46 session")?;
    let method = if ciphertext.contains("?iv=") {
        "nip04_decrypt"
    } else {
        "nip44_decrypt"
    };
    let client_pubkey = keys.public_key();
    let client = Client::default();
    let deadline = Instant::now() + timeout;

    let operation = async {
        add_relays(&client, &session.relays).await?;
        client.connect().and_wait(CONNECT_WAIT.min(timeout)).await;

        let mut notifications = client.notifications();
        client
            .subscribe(chat_filter(client_pubkey))
            .await
            .context("failed to subscribe to NIP-46 relays")?;

        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            bail!("timed out waiting for remote signer");
        }
        let result = send_request(
            &client,
            &keys,
            &remote_pubkey,
            method,
            vec![session.user_pubkey.clone(), ciphertext.to_string()],
            &mut notifications,
            None,
            remaining,
        )
        .await?;
        result
            .as_str()
            .map(str::to_owned)
            .context("remote signer returned a non-string decrypt result")
    };

    let outcome = tokio::time::timeout(timeout, operation).await;
    client.disconnect().await;
    match outcome {
        Ok(result) => result,
        Err(_) => Err(anyhow::anyhow!(
            "timed out waiting for remote signer decrypt"
        )),
    }
}

/// Asks the remote signer to encrypt `plaintext` to the user's own pubkey using NIP-44 v2
/// (NIP-51 private list content).
pub async fn encrypt_own_content(
    session: &Nip46Session,
    plaintext: &str,
    timeout: Duration,
) -> Result<String> {
    let keys = keys_from_secret_hex(&session.client_secret_hex)?;
    let remote_pubkey = public_key_from_hex_strict(&session.remote_pubkey)
        .context("invalid remote signer pubkey in NIP-46 session")?;
    let client_pubkey = keys.public_key();
    let client = Client::default();
    let deadline = Instant::now() + timeout;

    let operation = async {
        add_relays(&client, &session.relays).await?;
        client.connect().and_wait(CONNECT_WAIT.min(timeout)).await;

        let mut notifications = client.notifications();
        client
            .subscribe(chat_filter(client_pubkey))
            .await
            .context("failed to subscribe to NIP-46 relays")?;

        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            bail!("timed out waiting for remote signer");
        }
        let result = send_request(
            &client,
            &keys,
            &remote_pubkey,
            "nip44_encrypt",
            vec![session.user_pubkey.clone(), plaintext.to_string()],
            &mut notifications,
            None,
            remaining,
        )
        .await?;
        result
            .as_str()
            .map(str::to_owned)
            .context("remote signer returned a non-string encrypt result")
    };

    let outcome = tokio::time::timeout(timeout, operation).await;
    client.disconnect().await;
    match outcome {
        Ok(result) => result,
        Err(_) => Err(anyhow::anyhow!(
            "timed out waiting for remote signer encrypt"
        )),
    }
}

/// Best-effort courtesy logout. Always disconnects and returns `Ok(())`, even
/// when the remote signer is offline.
pub async fn logout(session: &Nip46Session, timeout: Duration) -> Result<()> {
    let Ok(keys) = keys_from_secret_hex(&session.client_secret_hex) else {
        return Ok(());
    };
    let Ok(remote_pubkey) = public_key_from_hex_strict(&session.remote_pubkey) else {
        return Ok(());
    };
    let client_pubkey = keys.public_key();
    let client = Client::default();

    let _ = tokio::time::timeout(timeout, async {
        add_relays(&client, &session.relays).await?;
        client.connect().and_wait(CONNECT_WAIT.min(timeout)).await;

        let mut notifications = client.notifications();
        client
            .subscribe(chat_filter(client_pubkey))
            .await
            .context("failed to subscribe to NIP-46 relays")?;

        let _ = send_request(
            &client,
            &keys,
            &remote_pubkey,
            "logout",
            Vec::new(),
            &mut notifications,
            None,
            timeout,
        )
        .await;
        Ok::<(), anyhow::Error>(())
    })
    .await;

    client.disconnect().await;
    Ok(())
}

async fn add_relays(client: &Client, relays: &[String]) -> Result<()> {
    if relays.is_empty() {
        bail!("no relays configured for NIP-46");
    }
    for relay in relays {
        client
            .add_relay(relay)
            .await
            .with_context(|| format!("failed to add NIP-46 relay {relay}"))?;
    }
    Ok(())
}

fn chat_filter(client_pubkey: PublicKey) -> Filter {
    Filter::new()
        .kind(Kind::NostrConnect)
        .pubkey(client_pubkey)
        .since(Timestamp::now() - SUBSCRIPTION_LOOKBACK)
}

async fn await_connect_confirmation<S>(
    client: &Client,
    keys: &Keys,
    notifications: &mut S,
    secret: &str,
    cancel: &AtomicBool,
) -> Result<PublicKey>
where
    S: Stream<Item = ClientNotification> + Unpin,
{
    loop {
        if cancel.load(Ordering::Relaxed) {
            bail!("pairing cancelled");
        }
        match tokio::time::timeout(POLL_INTERVAL, notifications.next()).await {
            Ok(Some(ClientNotification::Event { event, .. })) => {
                if event.kind != Kind::NostrConnect {
                    continue;
                }
                // A signer message may be NIP-44 or legacy NIP-04 encrypted.
                let Some(plaintext) = decrypt_event(keys, &event.pubkey, &event.content) else {
                    continue;
                };
                let Some(message) = parse_message(&plaintext) else {
                    continue;
                };
                match classify_pairing_message(&message, secret) {
                    PairingAction::Ignore => {}
                    PairingAction::Confirmed => return Ok(event.pubkey),
                    PairingAction::ConfirmedWithAck => {
                        let ack = serde_json::json!({ "id": message.id, "result": "ack" });
                        let ack_event = encrypted_event(keys, &event.pubkey, &ack)?;
                        publish_event(client, &ack_event).await?;
                        return Ok(event.pubkey);
                    }
                }
            }
            Ok(Some(_)) => {}
            Ok(None) => bail!("notification stream closed while waiting for remote signer"),
            Err(_) => {} // poll slice elapsed; loop to re-check cancel and deadline
        }
    }
}

enum SendRequestError {
    Timeout,
    Cancelled,
    SignerError(String),
    Other(anyhow::Error),
}

/// Sends one request and waits for the response with the matching `id`.
async fn send_request<S>(
    client: &Client,
    keys: &Keys,
    remote_pubkey: &PublicKey,
    method: &str,
    params: Vec<String>,
    notifications: &mut S,
    cancel: Option<&AtomicBool>,
    timeout: Duration,
) -> Result<serde_json::Value>
where
    S: Stream<Item = ClientNotification> + Unpin,
{
    match send_request_typed(
        client,
        keys,
        remote_pubkey,
        method,
        params,
        notifications,
        cancel,
        timeout,
    )
    .await
    {
        Ok(value) => Ok(value),
        Err(SendRequestError::Timeout) => {
            bail!("timed out waiting for NIP-46 {method} response")
        }
        Err(SendRequestError::Cancelled) => bail!("NIP-46 {method} cancelled"),
        Err(SendRequestError::SignerError(error)) => {
            bail!("remote signer error for {method}: {error}")
        }
        Err(SendRequestError::Other(err)) => Err(err),
    }
}

async fn send_request_typed<S>(
    client: &Client,
    keys: &Keys,
    remote_pubkey: &PublicKey,
    method: &str,
    params: Vec<String>,
    notifications: &mut S,
    cancel: Option<&AtomicBool>,
    timeout: Duration,
) -> std::result::Result<serde_json::Value, SendRequestError>
where
    S: Stream<Item = ClientNotification> + Unpin,
{
    let deadline = Instant::now() + timeout;
    let id = random_request_id();
    let payload = serde_json::json!({
        "id": id,
        "method": method,
        "params": params,
    });
    let event = encrypted_event(keys, remote_pubkey, &payload).map_err(SendRequestError::Other)?;
    publish_event(client, &event)
        .await
        .with_context(|| format!("failed to publish NIP-46 {method} request"))
        .map_err(SendRequestError::Other)?;

    loop {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err(SendRequestError::Cancelled);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(SendRequestError::Timeout);
        }
        let poll = remaining.min(POLL_INTERVAL);
        match tokio::time::timeout(poll, notifications.next()).await {
            Ok(Some(ClientNotification::Event { event, .. })) => {
                if event.kind != Kind::NostrConnect || event.pubkey != *remote_pubkey {
                    continue;
                }
                let Some(plaintext) = decrypt_event(keys, &event.pubkey, &event.content) else {
                    continue;
                };
                let Some(message) = parse_message(&plaintext) else {
                    continue;
                };
                if message.id.as_deref() != Some(id.as_str()) {
                    continue;
                }
                if let Some(error) = message.error.as_deref().filter(|e| !e.is_empty()) {
                    return Err(SendRequestError::SignerError(error.to_owned()));
                }
                if let Some(result) = message.result {
                    return Ok(result);
                }
            }
            Ok(Some(_)) => {}
            Ok(None) => {
                return Err(SendRequestError::Other(anyhow::anyhow!(
                    "notification stream closed while waiting for NIP-46 response"
                )));
            }
            Err(_) => {} // poll slice elapsed; re-check cancel and deadline
        }
    }
}

async fn publish_event(client: &Client, event: &Event) -> Result<()> {
    let output = client
        .send_event(event)
        .ack_policy(AckPolicy::none())
        .await
        .context("failed to send NIP-46 event")?;
    if output.success.is_empty() {
        let failures = output
            .failed
            .iter()
            .map(|(url, error)| format!("{url}: {error}"))
            .collect::<Vec<_>>()
            .join("; ");
        bail!("no relay accepted NIP-46 event ({failures})");
    }
    Ok(())
}

fn encrypted_event(
    keys: &Keys,
    recipient: &PublicKey,
    payload: &serde_json::Value,
) -> Result<Event> {
    let plaintext = serde_json::to_string(payload).context("failed to encode NIP-46 message")?;
    let content = keys
        .nip44_encrypt(recipient, &plaintext)
        .context("failed to encrypt NIP-46 message")?;
    EventBuilder::new(Kind::NostrConnect, content)
        .tag(Tag::public_key(*recipient))
        .finalize(keys)
        .context("failed to sign NIP-46 message")
}

fn random_request_id() -> String {
    let mut id = SecretKey::generate().to_secret_hex();
    id.truncate(16);
    id
}

fn decrypt_event(keys: &Keys, sender: &PublicKey, content: &str) -> Option<String> {
    if let Ok(plaintext) = keys.nip44_decrypt(sender, content) {
        return Some(plaintext);
    }
    keys.nip04_decrypt(sender, content).ok()
}

fn is_strict_hex_32(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn public_key_from_hex_strict(hex: &str) -> Result<PublicKey> {
    let trimmed = hex.trim();
    if !is_strict_hex_32(trimmed) {
        bail!("pubkey must be 64 hex characters");
    }
    PublicKey::from_hex(trimmed).context("invalid public key")
}

fn keys_from_secret_hex(hex: &str) -> Result<Keys> {
    let trimmed = hex.trim();
    if !is_strict_hex_32(trimmed) {
        bail!("NIP-46 client secret key must be 64 hex characters");
    }
    let secret = SecretKey::from_hex(trimmed).context("invalid NIP-46 client secret key")?;
    Ok(Keys::new(secret))
}

fn normalize_relays(relays: &[String]) -> Result<Vec<String>> {
    let mut normalized = Vec::new();
    let mut seen = HashSet::new();
    for raw in relays {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parsed =
            RelayUrl::parse(trimmed).with_context(|| format!("invalid relay URL: {trimmed}"))?;
        if seen.insert(parsed.clone()) {
            normalized.push(parsed.to_string());
        }
    }
    Ok(normalized)
}

#[derive(Debug, Clone, Default, Deserialize)]
struct Nip46Message {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default, deserialize_with = "deserialize_params")]
    params: Vec<String>,
    #[serde(default)]
    result: Option<serde_json::Value>,
    #[serde(default, deserialize_with = "deserialize_error")]
    error: Option<String>,
}

fn parse_message(plaintext: &str) -> Option<Nip46Message> {
    serde_json::from_str(plaintext).ok()
}

fn deserialize_params<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(match value {
        serde_json::Value::Array(items) => items
            .into_iter()
            .filter_map(|item| item.as_str().map(ToOwned::to_owned))
            .collect(),
        _ => Vec::new(),
    })
}

fn deserialize_error<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(match value {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(error)) => Some(error),
        Some(other) => Some(other.to_string()),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PairingAction {
    Ignore,
    Confirmed,
    ConfirmedWithAck,
}

fn classify_pairing_message(message: &Nip46Message, secret: &str) -> PairingAction {
    let has_error = message.error.as_deref().is_some_and(|e| !e.is_empty());
    if has_error {
        return PairingAction::Ignore;
    }

    // Standard nostrconnect:// flow: signer echoes the exact pairing secret.
    // "ack" is deliberately not accepted here (it is only a bunker/connect reply).
    if message.result.as_ref().and_then(|value| value.as_str()) == Some(secret) {
        return PairingAction::Confirmed;
    }

    // Older signers send a `connect` request containing the secret and expect
    // an encrypted `ack` response.
    if message.method.as_deref() == Some("connect")
        && message.params.iter().any(|p| p.as_str() == secret)
    {
        return PairingAction::ConfirmedWithAck;
    }

    PairingAction::Ignore
}

#[cfg(test)]
#[path = "nip46_tests.rs"]
mod tests;
