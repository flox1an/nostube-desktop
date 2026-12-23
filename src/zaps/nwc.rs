//! Paying with a connected wallet (Nostr Wallet Connect, NIP-47).
//!
//! The connection string is spending authority. It is kept in the keychain and must not
//! show up in logs or error messages.

use std::time::Duration;

use futures::{Stream, StreamExt};
use nostr::nips::nip47::{Nip47Ciphers, NostrWalletConnectUri};
use nostr_sdk::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const CONNECT_WAIT: Duration = Duration::from_secs(8);
const INFO_WAIT: Duration = Duration::from_secs(6);
/// A wallet on a phone may have to wake up first.
const PAY_WAIT: Duration = Duration::from_secs(75);
const TEST_WAIT: Duration = Duration::from_secs(20);

/// A wallet connection as stored in the keychain.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wallet {
    uri: String,
    /// The wallet understands NIP-44. Older ones only know NIP-04.
    nip44: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectError {
    InvalidUri,
    Unreachable,
    /// The connection may not pay invoices.
    CannotPay,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PayOutcome {
    Paid,
    /// The wallet answered that it did not pay.
    Refused(String),
    /// Nothing was sent.
    NotSent,
    /// The request is out but there is no usable answer: it may have been paid.
    Unconfirmed,
}

/// An open connection to the relays of a wallet. It closes when dropped.
pub struct WalletLine(Client);

enum RequestError {
    NotSent,
    NoAnswer,
    Wallet(String),
}

impl Wallet {
    pub fn to_json(&self) -> anyhow::Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    pub fn from_json(json: &str) -> Option<Self> {
        let wallet: Self = serde_json::from_str(json).ok()?;
        wallet.parsed().is_some().then_some(wallet)
    }

    fn parsed(&self) -> Option<NostrWalletConnectUri> {
        parse_uri(&self.uri)
    }

    /// What the settings show: the Lightning address, else the relay. Never the secret.
    pub fn label(&self) -> String {
        let Some(uri) = self.parsed() else {
            return String::new();
        };
        uri.lud16
            .filter(|address| !address.trim().is_empty())
            .or_else(|| {
                let relay = url::Url::parse(uri.relays.first()?.as_str()).ok()?;
                relay.host_str().map(str::to_string)
            })
            .map(|label| crate::truncate_chars(&label, 60))
            .unwrap_or_default()
    }

    fn cipher(&self) -> Nip47Ciphers {
        if self.nip44 {
            Nip47Ciphers::NIP44V2
        } else {
            Nip47Ciphers::NIP04
        }
    }

    /// Checks a pasted connection string against the wallet behind it.
    pub async fn connect(raw: &str) -> Result<Self, ConnectError> {
        let raw = raw.trim();
        let uri = parse_uri(raw).ok_or(ConnectError::InvalidUri)?;
        let client = open(&uri).await.ok_or(ConnectError::Unreachable)?;
        let result = Self::negotiate(raw, &uri, &client).await;
        client.disconnect().await;
        result
    }

    async fn negotiate(
        raw: &str,
        uri: &NostrWalletConnectUri,
        client: &Client,
    ) -> Result<Self, ConnectError> {
        let wallet = |nip44| Self {
            uri: raw.to_string(),
            nip44,
        };
        let filter = Filter::new()
            .kind(Kind::WalletConnectInfo)
            .author(uri.public_key)
            .limit(1);
        let info = client
            .fetch_events(filter)
            .timeout(INFO_WAIT)
            .await
            .ok()
            .and_then(|events| events.into_iter().max_by_key(|event| event.created_at));
        if let Some(info) = info {
            let (can_pay, nip44) = read_info(&info);
            return if can_pay {
                Ok(wallet(nip44))
            } else {
                Err(ConnectError::CannotPay)
            };
        }
        // Not every relay keeps the info event: ask the wallet itself.
        for nip44 in [true, false] {
            let wallet = wallet(nip44);
            let answer = request(
                client,
                uri,
                wallet.cipher(),
                "get_info",
                json!({}),
                TEST_WAIT,
            );
            match answer.await {
                Ok(_) => return Ok(wallet),
                Err(RequestError::Wallet(_)) if nip44 => {}
                Err(RequestError::Wallet(_)) => return Ok(wallet),
                Err(_) => {}
            }
        }
        Err(ConnectError::Unreachable)
    }

    /// Connects ahead of [`Self::pay`]. Nothing is sent to the wallet.
    pub async fn open_line(&self) -> Option<WalletLine> {
        open(&self.parsed()?).await.map(WalletLine)
    }

    /// Uses `line` if it is still connected, else a new connection.
    pub async fn pay(&self, bolt11: &str, line: Option<WalletLine>) -> PayOutcome {
        self.pay_within(bolt11, line, PAY_WAIT).await
    }

    async fn pay_within(
        &self,
        bolt11: &str,
        line: Option<WalletLine>,
        wait: Duration,
    ) -> PayOutcome {
        let Some(uri) = self.parsed() else {
            return PayOutcome::NotSent;
        };
        let client = match line {
            Some(WalletLine(client)) if is_connected(&client).await => client,
            _ => match open(&uri).await {
                Some(client) => client,
                None => return PayOutcome::NotSent,
            },
        };
        let params = json!({ "invoice": bolt11 });
        let answer = request(&client, &uri, self.cipher(), "pay_invoice", params, wait).await;
        client.disconnect().await;
        match answer {
            Ok(_) => PayOutcome::Paid,
            Err(RequestError::Wallet(message)) => PayOutcome::Refused(message),
            Err(RequestError::NotSent) => PayOutcome::NotSent,
            Err(RequestError::NoAnswer) => PayOutcome::Unconfirmed,
        }
    }
}

fn parse_uri(raw: &str) -> Option<NostrWalletConnectUri> {
    NostrWalletConnectUri::parse(raw).ok()
}

/// `(may pay invoices, understands NIP-44)`. Without an `encryption` tag it is NIP-04.
fn read_info(info: &Event) -> (bool, bool) {
    let can_pay = info
        .content
        .split_whitespace()
        .any(|method| method == "pay_invoice");
    let nip44 = info.tags.iter().any(|tag| {
        let parts = tag.as_slice();
        parts.first().map(String::as_str) == Some("encryption")
            && parts
                .iter()
                .skip(1)
                .flat_map(|value| value.split_whitespace())
                .any(|cipher| cipher == "nip44_v2")
    });
    (can_pay, nip44)
}

/// Connects to the relays of the wallet; `None` if none can be reached.
async fn open(uri: &NostrWalletConnectUri) -> Option<Client> {
    let client = Client::default();
    for relay in &uri.relays {
        let _ = client.add_relay(relay.clone()).await;
    }
    client.connect().and_wait(CONNECT_WAIT).await;
    if is_connected(&client).await {
        return Some(client);
    }
    client.disconnect().await;
    None
}

async fn is_connected(client: &Client) -> bool {
    client
        .relays()
        .await
        .values()
        .any(|relay| relay.status() == RelayStatus::Connected)
}

async fn request(
    client: &Client,
    uri: &NostrWalletConnectUri,
    cipher: Nip47Ciphers,
    method: &str,
    params: Value,
    wait: Duration,
) -> Result<Value, RequestError> {
    let keys = Keys::new(uri.secret.clone());
    let plaintext = json!({ "method": method, "params": params }).to_string();
    let content = cipher
        .encrypt(&uri.secret, &uri.public_key, &plaintext)
        .map_err(|_| RequestError::NotSent)?;
    // A wallet that wakes up after we gave up must not pay any more.
    let expires = Timestamp::now() + wait;
    let mut event = EventBuilder::new(Kind::WalletConnectRequest, content)
        .tag(Tag::public_key(uri.public_key))
        .tag(Tag::expiration(expires));
    if cipher == Nip47Ciphers::NIP44V2 {
        event =
            event.tag(Tag::parse(["encryption", "nip44_v2"]).map_err(|_| RequestError::NotSent)?);
    }
    let event = event.finalize(&keys).map_err(|_| RequestError::NotSent)?;

    let mut notifications = client.notifications();
    let filter = Filter::new()
        .kind(Kind::WalletConnectResponse)
        .author(uri.public_key)
        .event(event.id);
    client
        .subscribe(filter)
        .await
        .map_err(|_| RequestError::NotSent)?;

    let exchange = async {
        // From here on the wallet may act, whatever the relay says about the event.
        let _ = client
            .send_event(&event)
            .ack_policy(AckPolicy::none())
            .await;
        next_answer(&mut notifications, uri, cipher, event.id).await
    };
    tokio::time::timeout(wait, exchange)
        .await
        .unwrap_or(Err(RequestError::NoAnswer))
}

async fn next_answer<S>(
    notifications: &mut S,
    uri: &NostrWalletConnectUri,
    cipher: Nip47Ciphers,
    request: EventId,
) -> Result<Value, RequestError>
where
    S: Stream<Item = ClientNotification> + Unpin,
{
    while let Some(notification) = notifications.next().await {
        let ClientNotification::Event { event, .. } = notification else {
            continue;
        };
        if event.kind != Kind::WalletConnectResponse
            || event.pubkey != uri.public_key
            || !event.tags.event_ids().any(|id| id == request)
        {
            continue;
        }
        let answer = cipher
            .decrypt(&uri.secret, &uri.public_key, &event.content)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        if let Some(result) = answer.and_then(read_answer) {
            return result;
        }
    }
    Err(RequestError::NoAnswer)
}

/// `None` if the answer says neither yes nor no.
fn read_answer(mut answer: Value) -> Option<Result<Value, RequestError>> {
    if let Some(error) = answer.get("error").filter(|error| !error.is_null()) {
        let text = ["message", "code"]
            .iter()
            .find_map(|key| error[*key].as_str().filter(|text| !text.trim().is_empty()))
            .unwrap_or("ERROR");
        let text = text.replace(char::is_control, " ");
        return Some(Err(RequestError::Wallet(crate::truncate_chars(&text, 120))));
    }
    let result = answer.get_mut("result")?.take();
    result.is_object().then_some(Ok(result))
}

#[cfg(test)]
#[path = "nwc_tests.rs"]
mod tests;
