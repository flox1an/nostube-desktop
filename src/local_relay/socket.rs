use super::Store;
use anyhow::Result;
use futures::{SinkExt, StreamExt};
use nostr_database::{NostrDatabase, RejectedReason, SaveEventStatus};
use nostr_sdk::prelude::{Event, EventId, Filter};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::Arc,
    time::Duration,
};
use tokio::{io::AsyncReadExt, net::TcpStream, sync::Semaphore, time::timeout};
use tokio_tungstenite::{
    accept_async_with_config,
    tungstenite::{Message, protocol::WebSocketConfig},
};

const MAX_SIZE: usize = 256 * 1024;
const MAX_LIMIT: usize = 500;
const MAX_SUBS: usize = 32;
pub struct Endpoint {
    db: Arc<Store>,
    target: String,
    connections: Semaphore,
}
struct Subscription {
    filters: Vec<Filter>,
    initial: HashSet<EventId>,
    // Ignore events queued on this connection before this REQ, including limit:0.
    skip: usize,
}

impl Endpoint {
    pub fn new(db: Arc<Store>) -> Result<Self> {
        let mut token = [0; 32];
        getrandom::fill(&mut token).map_err(|_| anyhow::anyhow!("session token unavailable"))?;
        let key: String = token.iter().map(|b| format!("{b:02x}")).collect();
        Ok(Self {
            db,
            target: format!("/nostr?token={key}"),
            connections: Semaphore::new(8),
        })
    }
    pub fn url(&self, port: u16) -> String {
        format!("ws://127.0.0.1:{port}{}", self.target)
    }

    pub async fn serve(
        &self,
        mut stream: TcpStream,
        method: &str,
        target: &str,
        raw: Vec<u8>,
    ) -> Result<()> {
        use crate::video_proxy::write_simple_response;
        let end = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .unwrap_or(raw.len());
        let header = std::str::from_utf8(&raw[..end])?;
        let headers: Vec<_> = header
            .lines()
            .skip(1)
            .filter_map(|line| line.split_once(':'))
            .map(|(k, v)| (k.to_ascii_lowercase(), v.trim()))
            .collect();
        let host = stream.local_addr()?.to_string();
        let mut hosts = headers.iter().filter(|(k, _)| k == "host");
        let valid_host = hosts.next().is_some_and(|(_, v)| *v == host) && hosts.next().is_none();
        let info = headers.iter().any(|(k, v)| {
            k == "accept"
                && v.split(',')
                    .any(|t| t.trim().eq_ignore_ascii_case("application/nostr+json"))
        });
        if valid_host && (method == "OPTIONS" || (method == "GET" && info)) {
            let body = json!({"name":"NosTube Local","description":"Private session. Public NosTube content only. No forwarding.","supported_nips":[1,9,11,40,50,77],
                "limitation":{"max_message_length":MAX_SIZE,"max_subscriptions":MAX_SUBS,"max_limit":MAX_LIMIT,"default_limit":100,"max_subid_length":64,"restricted_writes":true}});
            let data = if method == "OPTIONS" {
                vec![]
            } else {
                serde_json::to_vec(&body)?
            };
            write_simple_response(
                &mut stream,
                "200 OK",
                false,
                &[
                    ("Content-Type", "application/nostr+json".into()),
                    ("Access-Control-Allow-Origin", "*".into()),
                    (
                        "Access-Control-Allow-Headers",
                        "Accept, Content-Type".into(),
                    ),
                    ("Access-Control-Allow-Methods", "GET, OPTIONS".into()),
                ],
                &data,
            )
            .await?;
            return Ok(());
        }
        if !valid_host
            || method != "GET"
            || target != self.target
            || headers.iter().any(|(k, _)| k == "origin")
        {
            write_simple_response(&mut stream, "403 Forbidden", false, &[], b"").await?;
            return Ok(());
        }
        let Ok(_permit) = self.connections.try_acquire() else {
            write_simple_response(&mut stream, "503 Service Unavailable", false, &[], b"").await?;
            return Ok(());
        };
        // Replay the complete handshake, including any bytes read ahead by the HTTP router.
        let (reader, writer) = stream.into_split();
        let io = tokio::io::join(std::io::Cursor::new(raw).chain(reader), writer);
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_SIZE))
            .max_frame_size(Some(MAX_SIZE));
        let mut ws = timeout(
            Duration::from_secs(5),
            accept_async_with_config(io, Some(config)),
        )
        .await??;
        let mut updates = self.db.changes.subscribe();
        let mut subs = HashMap::<String, Subscription>::new();
        macro_rules! send {
            ($value:expr) => {
                timeout(
                    Duration::from_secs(10),
                    ws.send(Message::Text($value.to_string().into())),
                )
                .await??
            };
        }
        let mut reconciliation = super::reconcile::Sessions::default();
        let mut burst = 0;
        let mut start = std::time::Instant::now();
        loop {
            let incoming = tokio::select! {
                msg=ws.next()=>Ok(msg),
                event=updates.recv()=>Err(event),
            };
            match incoming {
                Ok(msg) => {
                    let Some(msg) = msg else { break };
                    let text = match msg? {
                        Message::Text(t) => t,
                        Message::Close(_) => break,
                        Message::Ping(_) => {
                            ws.flush().await?;
                            continue;
                        }
                        Message::Pong(_) => continue,
                        _ => {
                            send!(json!(["NOTICE", "invalid: text frames required"]));
                            continue;
                        }
                    };
                    if start.elapsed() >= Duration::from_secs(1) {
                        start = std::time::Instant::now();
                        burst = 0;
                    }
                    burst += 1;
                    if burst > 100 {
                        send!(json!(["NOTICE", "rate-limited: slow down"]));
                        break;
                    }
                    let Ok(parts) = serde_json::from_str::<Vec<Value>>(&text) else {
                        send!(json!(["NOTICE", "invalid: expected JSON array"]));
                        continue;
                    };
                    let id = parts.get(1).and_then(Value::as_str).unwrap_or_default();
                    match parts.first().and_then(Value::as_str) {
                        Some("NEG-OPEN" | "NEG-MSG" | "NEG-CLOSE") => {
                            if let Some(reply) = reconciliation.handle(&self.db, id, &parts).await {
                                send!(reply);
                            }
                        }
                        Some("EVENT") => {
                            send!(self.publish(&parts).await);
                        }
                        Some("CLOSE") if parts.len() == 2 => {
                            subs.remove(id);
                        }
                        Some("REQ") => {
                            subs.remove(id);
                            if id.is_empty()
                                || id.chars().count() > 64
                                || !(3..=10).contains(&parts.len())
                            {
                                send!(json!([
                                    "CLOSED",
                                    id,
                                    "invalid: expected subscription ID and 1-8 filters"
                                ]));
                                continue;
                            }
                            if subs.len() >= MAX_SUBS {
                                send!(json!([
                                    "CLOSED",
                                    id,
                                    "rate-limited: too many subscriptions"
                                ]));
                                continue;
                            }
                            let Some(filters) = parts[2..]
                                .iter()
                                .map(parse_filter)
                                .collect::<Option<Vec<_>>>()
                            else {
                                send!(json!(["CLOSED", id, "invalid: malformed filter"]));
                                continue;
                            };
                            let skip = updates.len();
                            let mut events = BTreeSet::new();
                            let mut failed = false;
                            for f in &filters {
                                match self.db.query(f.clone()).await {
                                    Ok(found) => events.extend(found),
                                    Err(_) => {
                                        failed = true;
                                        break;
                                    }
                                }
                            }
                            if failed {
                                send!(json!(["CLOSED", id, "error: query failed"]));
                                continue;
                            }
                            let mut initial = HashSet::new();
                            for e in events {
                                initial.insert(e.id);
                                send!(json!(["EVENT", id, e]));
                            }
                            send!(json!(["EOSE", id]));
                            subs.insert(
                                id.to_owned(),
                                Subscription {
                                    filters,
                                    initial,
                                    skip,
                                },
                            );
                        }
                        _ => send!(json!(["NOTICE", "invalid: unknown command"])),
                    }
                }
                Err(event) => {
                    let Ok(e) = event else {
                        for id in subs.keys() {
                            send!(json!([
                                "CLOSED",
                                id,
                                "error: subscriber fell behind, resubscribe"
                            ]));
                        }
                        subs.clear();
                        continue;
                    };
                    for (id, sub) in &mut subs {
                        if sub.skip > 0 {
                            sub.skip -= 1;
                            continue;
                        }
                        if sub.initial.contains(&e.id) || e.is_expired() {
                            continue;
                        }
                        for f in &sub.filters {
                            if !matches_live(f, &e) {
                                continue;
                            }
                            if f.search.is_some() {
                                let mut exact = f.clone().limit(1);
                                exact.ids = Some([e.id].into());
                                if self.db.count(exact).await? == 0 {
                                    continue;
                                }
                            }
                            send!(json!(["EVENT", id, &*e]));
                            break;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    async fn publish(&self, parts: &[Value]) -> Value {
        let raw = parts.get(1).unwrap_or(&Value::Null);
        let id = raw.get("id").and_then(Value::as_str).unwrap_or_default();
        let invalid = || json!(["OK", id, false, "invalid: invalid event or signature"]);
        let Ok(e) = serde_json::from_value::<Event>(raw.clone()) else {
            return invalid();
        };
        if parts.len() != 2
            || e.id.to_hex() != id
            || raw["pubkey"] != e.pubkey.to_hex()
            || raw["sig"] != e.sig.to_string()
            || e.verify().is_err()
        {
            return invalid();
        }
        let (ok, reason) = match self.db.save_event(&e).await {
            Ok(SaveEventStatus::Success) => (true, ""),
            Ok(SaveEventStatus::Rejected(RejectedReason::Duplicate)) => {
                (true, "duplicate: already stored")
            }
            Ok(SaveEventStatus::Rejected(RejectedReason::Other)) => {
                (false, "restricted: kind or protected event not accepted")
            }
            Ok(_) => (false, "blocked: expired, deleted or superseded"),
            Err(_) => (false, "error: storage unavailable"),
        };
        json!(["OK", id, ok, reason])
    }
}

pub(super) fn parse_filter(value: &Value) -> Option<Filter> {
    for (name, values) in value.as_object()? {
        if matches!(name.as_str(), "ids" | "authors" | "#e" | "#p") {
            for v in values.as_array()? {
                let s = v.as_str()?;
                if s.len() != 64
                    || !s
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                {
                    return None;
                }
            }
        }
        if name.starts_with('#')
            && (name.len() != 2
                || !name.as_bytes()[1].is_ascii_alphabetic()
                || !values.as_array()?.iter().all(Value::is_string))
        {
            return None;
        }
        if matches!(
            name.as_str(),
            "limit" | "since" | "until" | "kinds" | "search"
        ) && values.is_null()
        {
            return None;
        }
    }
    let mut f: Filter = serde_json::from_value(value.clone()).ok()?;
    f.limit = Some(f.limit.unwrap_or(100).min(MAX_LIMIT));
    Some(f)
}

fn matches_live(f: &Filter, e: &Event) -> bool {
    !f.ids.as_ref().is_some_and(BTreeSet::is_empty)
        && !f.authors.as_ref().is_some_and(BTreeSet::is_empty)
        && !f.kinds.as_ref().is_some_and(BTreeSet::is_empty)
        && f.match_event(
            e,
            nostr::filter::MatchEventOptions {
                nip50: false,
                ..Default::default()
            },
        )
}
