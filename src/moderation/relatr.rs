//! Personal trust scores from Relatr, the web-of-trust service the Nostube web app uses.
//!
//! Relatr speaks MCP over Nostr (ContextVM): a signed kind 25910 event carrying a JSON-RPC
//! tool call, NIP-44 encrypted inside a gift wrap. Requests are signed with a key made up
//! for this run, so the service never learns which account is asking.

use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use futures::StreamExt;
use nostr_sdk::prelude::*;
use serde_json::{Value, json};

const SERVER_PUBKEY: &str = "d3aa7e54cc5fc3e2390984bfc6faabfa1a9316118c30dff53b47e3dabe655aef";
const RELAYS: [&str; 3] = [
    "wss://relay2.contextvm.org",
    "wss://relay.contextvm.org",
    "wss://relay.nostu.be",
];
const KIND_MESSAGE: u16 = 25910;
const KIND_GIFT_WRAP: u16 = 1059;
const KIND_EPHEMERAL_GIFT_WRAP: u16 = 21059;
const TIMEOUT: Duration = Duration::from_secs(30);

/// Coarse trust level behind the badge color; thresholds match the web app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrustLevel {
    High,
    Medium,
    Low,
}

impl TrustLevel {
    pub fn of(score: f64) -> Self {
        if score >= 0.7 {
            Self::High
        } else if score >= 0.4 {
            Self::Medium
        } else {
            Self::Low
        }
    }
}

/// What the service said about a batch.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// Accounts it knows nothing about are left out.
    Scores(Vec<(String, f64)>),
    /// An error, or something unreadable. Says nothing about the accounts, but asking for
    /// the same batch forever would block the others.
    Refused,
}

fn request_json(id: u64, pubkeys: &[String]) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": {
            "name": "calculate_trust_scores",
            "arguments": { "targetPubkeys": pubkeys },
        },
    })
}

/// Reads the scores out of a JSON-RPC response. `None` if the message is not the response
/// to request `id`.
fn parse_response(message: &Value, id: u64) -> Option<Answer> {
    if message["id"].as_u64() != Some(id) {
        return None;
    }
    if !message["error"].is_null() || message["result"]["isError"] == json!(true) {
        eprintln!("[trust] the service returned an error");
        return Some(Answer::Refused);
    }
    let result = &message["result"];
    let text = result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|block| block["text"].as_str())
        .and_then(|text| serde_json::from_str::<Value>(text).ok());
    let entries = result["structuredContent"]["trustScores"]
        .as_array()
        .or_else(|| text.as_ref()?["trustScores"].as_array());
    let Some(entries) = entries else {
        eprintln!("[trust] unreadable answer");
        return Some(Answer::Refused);
    };
    let scores = entries
        .iter()
        .filter_map(|entry| {
            let score = entry["score"]
                .as_f64()
                .filter(|s| (0.0..=1.0).contains(s))?;
            Some((entry["targetPubkey"].as_str()?.to_owned(), score))
        })
        .collect();
    Some(Answer::Scores(scores))
}

fn gift_wrap(keys: &Keys, server: &PublicKey, message: &Value) -> Result<Event> {
    let inner = EventBuilder::new(Kind::from_u16(KIND_MESSAGE), message.to_string())
        .tags([
            Tag::public_key(*server),
            Tag::parse(["support_encryption"])?,
            Tag::parse(["support_encryption_ephemeral"])?,
        ])
        .finalize(keys)?;
    let wrap_keys = Keys::generate();
    let content = nip44::encrypt(
        wrap_keys.secret_key(),
        server,
        inner.as_json(),
        nip44::Version::V2,
    )?;
    Ok(EventBuilder::new(Kind::from_u16(KIND_GIFT_WRAP), content)
        .tag(Tag::public_key(*server))
        .finalize(&wrap_keys)?)
}

/// Opens a wrapped answer. Only a message signed by the service itself counts: anyone can
/// send a gift wrap to our key.
fn unwrap_answer(keys: &Keys, server: &PublicKey, event: &Event) -> Option<Value> {
    if ![KIND_GIFT_WRAP, KIND_EPHEMERAL_GIFT_WRAP].contains(&event.kind.as_u16()) {
        return None;
    }
    let plain = nip44::decrypt(keys.secret_key(), &event.pubkey, &event.content).ok()?;
    let inner = Event::from_json(plain).ok()?;
    if inner.pubkey != *server || inner.verify().is_err() {
        return None;
    }
    serde_json::from_str(&inner.content).ok()
}

/// Asks Relatr for the personal scores of up to [`super::trust::MAX_BATCH_SIZE`] accounts.
pub async fn fetch_scores(pubkeys: &[String]) -> Result<Answer> {
    static KEYS: OnceLock<Keys> = OnceLock::new();
    let keys = KEYS.get_or_init(Keys::generate);
    let server = PublicKey::from_hex(SERVER_PUBKEY)?;
    let client = Client::default();
    for relay in RELAYS {
        client.add_relay(relay).await?;
    }
    let answer = tokio::time::timeout(TIMEOUT, ask(&client, keys, &server, pubkeys)).await;
    client.disconnect().await;
    answer.context("trust service did not answer in time")?
}

async fn ask(
    client: &Client,
    keys: &Keys,
    server: &PublicKey,
    pubkeys: &[String],
) -> Result<Answer> {
    client.connect().and_wait(Duration::from_secs(5)).await;
    // Listen before subscribing and asking, so that no answer is missed.
    let mut notifications = client.notifications();
    client
        .subscribe(
            Filter::new()
                .kinds([
                    Kind::from_u16(KIND_GIFT_WRAP),
                    Kind::from_u16(KIND_EPHEMERAL_GIFT_WRAP),
                ])
                .pubkey(keys.public_key()),
        )
        .await?;
    // The key is reused, so stored answers to earlier requests can arrive too.
    let id = Timestamp::now().as_secs();
    let output = client
        .send_event(&gift_wrap(keys, server, &request_json(id, pubkeys))?)
        .await?;
    if output.success.is_empty() {
        bail!("no relay accepted the trust request");
    }
    while let Some(notification) = notifications.next().await {
        if let ClientNotification::Event { event, .. } = notification
            && let Some(message) = unwrap_answer(keys, server, &event)
            && let Some(answer) = parse_response(&message, id)
        {
            return Ok(answer);
        }
    }
    bail!("relay connection closed")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_match_the_web_app() {
        assert_eq!(TrustLevel::of(0.7), TrustLevel::High);
        assert_eq!(TrustLevel::of(0.69), TrustLevel::Medium);
        assert_eq!(TrustLevel::of(0.4), TrustLevel::Medium);
        assert_eq!(TrustLevel::of(0.39), TrustLevel::Low);
    }

    #[test]
    fn response_scores_come_from_structured_or_text_content() {
        let list = json!({"trustScores": [
            {"targetPubkey": "aa", "score": 0.8},
            {"targetPubkey": "bb", "score": 7},
            {"targetPubkey": "cc"},
        ]});
        let expected = Answer::Scores(vec![("aa".to_string(), 0.8)]);
        let structured = json!({"id": 5, "result": {"structuredContent": list}});
        assert_eq!(parse_response(&structured, 5).unwrap(), expected);
        let text =
            json!({"id": 5, "result": {"content": [{"type": "text", "text": list.to_string()}]}});
        assert_eq!(parse_response(&text, 5).unwrap(), expected);

        assert!(parse_response(&structured, 6).is_none(), "other request");
        let error = json!({"id": 5, "error": {"code": -1}});
        assert_eq!(parse_response(&error, 5), Some(Answer::Refused));
        let unreadable = json!({"id": 5, "result": {}});
        assert_eq!(parse_response(&unreadable, 5), Some(Answer::Refused));
    }

    #[test]
    fn only_the_service_itself_can_answer() {
        let (client, server, stranger) = (Keys::generate(), Keys::generate(), Keys::generate());
        let answer = json!({"id": 1, "result": {}});
        let genuine = gift_wrap(&server, &client.public_key(), &answer).unwrap();
        let forged = gift_wrap(&stranger, &client.public_key(), &answer).unwrap();
        let server = server.public_key();
        assert_eq!(unwrap_answer(&client, &server, &genuine), Some(answer));
        assert_eq!(unwrap_answer(&client, &server, &forged), None);
    }

    /// Talks to the real service: `cargo test relatr -- --ignored`
    #[tokio::test]
    #[ignore = "needs network"]
    async fn live_service_answers() {
        let fiatjaf = "3bf0c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d";
        let answer = fetch_scores(&[fiatjaf.to_string()]).await.unwrap();
        println!("{answer:?}");
        assert!(matches!(answer, Answer::Scores(scores) if scores.len() == 1));
    }
}
