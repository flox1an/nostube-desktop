//! Personal trust scores from Relatr, the web-of-trust service the Nostube web app uses.
//!
//! Relatr speaks MCP over Nostr (ContextVM): a signed kind 25910 event carrying a JSON-RPC
//! tool call, NIP-44 encrypted inside a gift wrap. Requests are signed with a key made up
//! for this run, so the service never learns which account is asking.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use futures::StreamExt;
use nostr_sdk::prelude::*;
use serde_json::{Value, json};

use super::trust::{MAX_BATCH_SIZE, MIN_BATCH_INTERVAL_SECS};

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
const MAX_ATTEMPTS: u8 = 3;
const FAILURE_PAUSE: Duration = Duration::from_secs(60);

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

/// Scores known in this run. Rendering only records demand ([`Self::get`]); the app loop
/// sends one bounded batch at a time.
#[derive(Default)]
pub struct PersonalScores {
    scores: HashMap<String, f64>,
    wanted: RefCell<BTreeSet<String>>,
    attempts: HashMap<String, u8>,
    in_flight: bool,
    not_before: Option<Instant>,
}

impl PersonalScores {
    /// The score of `pubkey`, asking for it if it is unknown.
    pub fn get(&self, pubkey: &str) -> Option<f64> {
        let score = self.scores.get(pubkey).copied();
        if score.is_none()
            && self.attempts.get(pubkey).copied().unwrap_or(0) < MAX_ATTEMPTS
            && !self.wanted.borrow().contains(pubkey)
        {
            self.wanted.borrow_mut().insert(pubkey.to_owned());
        }
        score
    }

    /// The next accounts to ask for; empty while a request runs or the pause after it lasts.
    pub fn take_batch(&mut self, now: Instant) -> Vec<String> {
        if self.in_flight || self.not_before.is_some_and(|at| now < at) {
            return Vec::new();
        }
        let wanted = self.wanted.get_mut();
        let batch: Vec<String> = wanted.iter().take(MAX_BATCH_SIZE).cloned().collect();
        for pubkey in &batch {
            wanted.remove(pubkey);
            *self.attempts.entry(pubkey.clone()).or_default() += 1;
        }
        self.in_flight = !batch.is_empty();
        batch
    }

    /// Forgets who is still to be asked for, once nobody wants to see scores any more.
    pub fn clear_demand(&mut self) {
        self.wanted.get_mut().clear();
    }

    /// Stores the answer to `batch`; `None` if the service could not be reached. Accounts
    /// without a score are asked for again, up to [`MAX_ATTEMPTS`] answers in total.
    pub fn finish_batch(
        &mut self,
        batch: Vec<String>,
        answer: Option<Vec<(String, f64)>>,
        now: Instant,
    ) {
        self.in_flight = false;
        let pause = if answer.is_some() {
            Duration::from_secs(MIN_BATCH_INTERVAL_SECS)
        } else {
            FAILURE_PAUSE
        };
        self.not_before = Some(now + pause);
        let Some(found) = answer else {
            // Being offline says nothing about the accounts.
            for pubkey in &batch {
                self.attempts.remove(pubkey);
            }
            return;
        };
        self.scores
            .extend(found.into_iter().filter(|(key, _)| batch.contains(key)));
        for pubkey in batch {
            // Records the demand again if the answer is still missing.
            self.get(&pubkey);
        }
    }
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
/// to request `id`. An error counts as an answer without scores, so that a batch the
/// service cannot handle is given up on instead of blocking the others.
fn parse_response(message: &Value, id: u64) -> Option<Vec<(String, f64)>> {
    if message["id"].as_u64() != Some(id) {
        return None;
    }
    if !message["error"].is_null() || message["result"]["isError"] == json!(true) {
        eprintln!("[trust] the service returned an error");
        return Some(Vec::new());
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
    let scores = entries
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let score = entry["score"]
                .as_f64()
                .filter(|s| (0.0..=1.0).contains(s))?;
            Some((entry["targetPubkey"].as_str()?.to_owned(), score))
        })
        .collect();
    Some(scores)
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

/// Asks Relatr for the personal scores of up to [`MAX_BATCH_SIZE`] accounts.
pub async fn fetch_scores(pubkeys: &[String]) -> Result<Vec<(String, f64)>> {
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
) -> Result<Vec<(String, f64)>> {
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
            && let Some(scores) = parse_response(&message, id)
        {
            return Ok(scores);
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
    fn batches_are_bounded_paused_and_given_up_on() {
        let mut scores = PersonalScores::default();
        let start = Instant::now();
        for i in 0..25 {
            assert_eq!(scores.get(&format!("{i:02}")), None);
        }
        let first = scores.take_batch(start);
        assert_eq!(first.len(), MAX_BATCH_SIZE);
        assert!(scores.take_batch(start).is_empty(), "one at a time");

        // Everyone but "00" gets a score; a key nobody asked for is ignored.
        let mut found: Vec<_> = first[1..].iter().map(|k| (k.clone(), 0.5)).collect();
        found.push(("stranger".into(), 1.0));
        scores.finish_batch(first, Some(found), start);
        assert_eq!(scores.get("01"), Some(0.5));
        assert_eq!(scores.get("stranger"), None);
        assert!(scores.take_batch(start).is_empty(), "pause between batches");

        let mut now = start;
        let mut asked = 0;
        for _ in 0..10 {
            now += Duration::from_secs(MIN_BATCH_INTERVAL_SECS);
            let batch = scores.take_batch(now);
            asked += batch.iter().filter(|k| *k == "00").count();
            scores.finish_batch(batch, Some(Vec::new()), now);
        }
        assert_eq!(asked, usize::from(MAX_ATTEMPTS) - 1);
    }

    #[test]
    fn outages_do_not_use_up_attempts() {
        let mut scores = PersonalScores::default();
        let mut now = Instant::now();
        for _ in 0..5 {
            scores.get("aa");
            assert_eq!(scores.take_batch(now), ["aa"]);
            scores.finish_batch(vec!["aa".into()], None, now);
            assert!(scores.take_batch(now + Duration::from_secs(30)).is_empty());
            now += FAILURE_PAUSE;
        }
        scores.get("aa");
        scores.clear_demand();
        assert!(scores.take_batch(now).is_empty());
    }

    #[test]
    fn response_scores_come_from_structured_or_text_content() {
        let list = json!({"trustScores": [
            {"targetPubkey": "aa", "score": 0.8},
            {"targetPubkey": "bb", "score": 7},
            {"targetPubkey": "cc"},
        ]});
        let expected = vec![("aa".to_string(), 0.8)];
        let structured = json!({"id": 5, "result": {"structuredContent": list}});
        assert_eq!(parse_response(&structured, 5).unwrap(), expected);
        let text =
            json!({"id": 5, "result": {"content": [{"type": "text", "text": list.to_string()}]}});
        assert_eq!(parse_response(&text, 5).unwrap(), expected);

        assert!(parse_response(&structured, 6).is_none(), "other request");
        let error = json!({"id": 5, "error": {"code": -1}});
        assert_eq!(parse_response(&error, 5), Some(Vec::new()));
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
        let scores = fetch_scores(&[fiatjaf.to_string()]).await.unwrap();
        assert_eq!(scores.len(), 1);
        println!("{scores:?}");
    }
}
