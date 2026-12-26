//! Discovery of alternative Blossom/file mirrors for hash-addressed video blobs:
//! - **BUD-03 `kind 10063`**: creator's Blossom User Server List (`["server", url]`).
//! - **NIP-94 `kind 1063`**: file metadata events matching the blob's SHA-256 `["x", hash]` tag.
//!
//! All pure parsing, merging, and TTL cache logic lives here so it can be unit-tested without
//! relays or GPUI.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::time::{Duration, Instant};

use nostr_sdk::prelude::{Event, Filter, Kind, PublicKey, SingleLetterTag};
use url::Url;

use crate::blossom::{self, is_sha256_hex, normalize_blossom_servers};
use crate::community::outbox::is_loopback_host;
use crate::nostr_feed::pool::ScopedClient;

/// BUD-03 Blossom user server list event kind.
pub const KIND_USER_SERVER_LIST: u16 = 10063;
/// NIP-94 file metadata event kind.
pub const KIND_FILE_METADATA: u16 = 1063;

/// TTL for resolved creator `kind 10063` server lists.
pub const AUTHOR_SERVER_CACHE_TTL: Duration = Duration::from_secs(30 * 60);
/// TTL for `kind 1063` hash lookups.
pub const BLOB_MIRROR_CACHE_TTL: Duration = Duration::from_secs(15 * 60);

const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
const FETCH_TIMEOUT: Duration = Duration::from_secs(6);
const MAX_FETCH_RELAYS: usize = 6;
const MAX_MIRRORS_PER_HASH: usize = 16;

fn is_safe_remote_http_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let parsed = Url::parse(trimmed).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed.host_str()?;
    if host.is_empty() || is_loopback_host(host) {
        return None;
    }
    if let Ok(ip) = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
        && (ip.is_loopback() || ip.is_unspecified())
    {
        return None;
    }
    Some(trimmed.to_owned())
}

/// Extracts normalized, deduplicated Blossom server base URLs from a `kind 10063` event.
pub fn parse_user_server_list(event: &Event) -> Vec<String> {
    if event.kind.as_u16() != KIND_USER_SERVER_LIST {
        return Vec::new();
    }
    let raw: Vec<String> = event
        .tags
        .iter()
        .filter_map(|tag| {
            let slice = tag.as_slice();
            (slice.first().map(String::as_str) == Some("server"))
                .then(|| slice.get(1).cloned())
                .flatten()
        })
        .collect();
    let normalized = normalize_blossom_servers(&raw);
    let mut seen = HashSet::new();
    normalized
        .into_iter()
        .filter(|s| is_safe_remote_http_url(s).is_some() && seen.insert(s.clone()))
        .collect()
}

/// Picks the newest `kind 10063` event authored by `pubkey_hex` and returns its server list.
pub fn newest_user_server_list(events: &[Event], pubkey_hex: &str) -> Vec<String> {
    let target = pubkey_hex.trim().to_ascii_lowercase();
    events
        .iter()
        .filter(|ev| {
            ev.kind.as_u16() == KIND_USER_SERVER_LIST
                && ev.pubkey.to_hex().eq_ignore_ascii_case(&target)
        })
        .max_by_key(|ev| ev.created_at)
        .map(parse_user_server_list)
        .unwrap_or_default()
}

/// Extracts candidate URLs from a NIP-94 `kind 1063` event whose `x` tag matches
/// `expected_sha256` (case-insensitively). Proxy downloads still verify SHA-256 bytes.
pub fn parse_file_metadata_mirrors(event: &Event, expected_sha256: &str) -> Vec<String> {
    if event.kind.as_u16() != KIND_FILE_METADATA {
        return Vec::new();
    }
    let expected = expected_sha256.trim().to_ascii_lowercase();
    if !is_sha256_hex(&expected) {
        return Vec::new();
    }
    let has_matching_hash = event.tags.iter().any(|tag| {
        let slice = tag.as_slice();
        slice.first().map(String::as_str) == Some("x")
            && slice
                .get(1)
                .is_some_and(|v| v.trim().eq_ignore_ascii_case(&expected))
    });
    if !has_matching_hash {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for tag in event.tags.iter() {
        let slice = tag.as_slice();
        let name = slice.first().map(String::as_str);
        if !matches!(name, Some("url") | Some("fallback")) {
            continue;
        }
        if let Some(raw_url) = slice.get(1)
            && let Some(clean) = is_safe_remote_http_url(raw_url)
            && seen.insert(clean.clone())
        {
            out.push(clean);
        }
    }
    out
}

/// Finds the first SHA-256 blob hash and optional file extension among `urls`.
pub fn blob_identity_from_urls(urls: &[String]) -> Option<(String, Option<String>)> {
    for raw in urls {
        if let Some(blob) = blossom::parse(raw, blossom::Purpose::Disk) {
            return Some((blob.hash, blob.ext));
        }
        if let Some(blob) = blossom::parse(raw, blossom::Purpose::VideoHint) {
            return Some((blob.hash, blob.ext));
        }
    }
    None
}

/// Builds a deduplicated failover URL list in deterministic priority order:
/// 1. Event URLs & event fallbacks
/// 2. Creator `kind 10063` Blossom mirrors
/// 3. NIP-94 `kind 1063` `x`-tag URLs
/// 4. Own configured Blossom mirrors
pub fn merge_failover_urls(
    event_urls: &[String],
    author_servers: &[String],
    nip94_urls: &[String],
    own_servers: &[String],
    sha256: Option<&str>,
    ext: Option<&str>,
) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut push = |url: String| {
        if !url.is_empty() && seen.insert(url.clone()) {
            out.push(url);
        }
    };
    for url in event_urls {
        push(url.clone());
    }
    if let Some(hash) = sha256.filter(|h| is_sha256_hex(h)) {
        for url in blossom::mirrors(author_servers, hash, ext) {
            push(url);
        }
    }
    for url in nip94_urls {
        push(url.clone());
    }
    if let Some(hash) = sha256.filter(|h| is_sha256_hex(h)) {
        for url in blossom::mirrors(own_servers, hash, ext) {
            push(url);
        }
    }
    out
}

#[derive(Debug)]
struct CachedList {
    items: Vec<String>,
    fetched_at: Instant,
}

/// Generic in-memory TTL cache + in-flight deduplication for string lists.
#[derive(Debug)]
pub struct ListCache {
    ttl: Duration,
    entries: HashMap<String, CachedList>,
    in_flight: HashSet<String>,
}

impl ListCache {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            entries: HashMap::new(),
            in_flight: HashSet::new(),
        }
    }

    pub fn get_fresh(&self, key: &str, now: Instant) -> Option<&[String]> {
        let norm = key.trim().to_ascii_lowercase();
        let entry = self.entries.get(&norm)?;
        (now.saturating_duration_since(entry.fetched_at) < self.ttl)
            .then_some(entry.items.as_slice())
    }

    pub fn begin_fetch(&mut self, key: &str, now: Instant) -> bool {
        let norm = key.trim().to_ascii_lowercase();
        if norm.is_empty() || self.get_fresh(&norm, now).is_some() {
            return false;
        }
        self.in_flight.insert(norm)
    }

    pub fn store(&mut self, key: &str, items: Vec<String>, now: Instant) {
        let norm = key.trim().to_ascii_lowercase();
        self.in_flight.remove(&norm);
        self.entries.insert(
            norm,
            CachedList {
                items,
                fetched_at: now,
            },
        );
    }
}

/// Holds both the creator `kind 10063` server cache and the `kind 1063` blob-mirror cache.
#[derive(Debug)]
pub struct BlossomFailoverState {
    pub author_servers: ListCache,
    pub blob_mirrors: ListCache,
}

impl Default for BlossomFailoverState {
    fn default() -> Self {
        Self {
            author_servers: ListCache::new(AUTHOR_SERVER_CACHE_TTL),
            blob_mirrors: ListCache::new(BLOB_MIRROR_CACHE_TTL),
        }
    }
}

async fn connect_relays(relays: &[String]) -> Option<ScopedClient> {
    let client = ScopedClient::new();
    let mut added = 0usize;
    let mut seen = HashSet::new();
    for raw in relays {
        let Some(url) = crate::community::outbox::normalize_relay_url(raw, false) else {
            continue;
        };
        if !seen.insert(url.clone()) {
            continue;
        }
        if client.add_relay(&url).await.is_ok() {
            added += 1;
            if added >= MAX_FETCH_RELAYS {
                break;
            }
        }
    }
    if added == 0 {
        return None;
    }
    client.connect_and_wait(CONNECT_TIMEOUT).await;
    if !client.any_connected().await {
        return None;
    }
    Some(client)
}

/// Fetches the creator's BUD-03 `kind 10063` Blossom server list from `relays`.
pub async fn fetch_author_blossom_servers(relays: &[String], pubkey_hex: &str) -> Vec<String> {
    let Ok(author) = PublicKey::from_hex(pubkey_hex.trim()) else {
        return Vec::new();
    };
    let Some(client) = connect_relays(relays).await else {
        return Vec::new();
    };
    let filter = Filter::new()
        .kind(Kind::from_u16(KIND_USER_SERVER_LIST))
        .author(author)
        .limit(5);
    let Ok(Ok(events)) = tokio::time::timeout(FETCH_TIMEOUT, client.fetch_events(filter)).await
    else {
        return Vec::new();
    };
    let collected: Vec<Event> = events.into_iter().collect();
    newest_user_server_list(&collected, pubkey_hex)
}

/// Searches NIP-94 `kind 1063` events matching the SHA-256 `x`-tag to discover alternative mirrors.
pub async fn fetch_nip94_mirrors_by_hash(relays: &[String], sha256: &str) -> Vec<String> {
    let hash = sha256.trim().to_ascii_lowercase();
    if !is_sha256_hex(&hash) {
        return Vec::new();
    }
    let Some(client) = connect_relays(relays).await else {
        return Vec::new();
    };
    let Ok(x_tag) = SingleLetterTag::from_char('x') else {
        return Vec::new();
    };
    let filter = Filter::new()
        .kind(Kind::from_u16(KIND_FILE_METADATA))
        .custom_tag(x_tag, hash.clone())
        .limit(20);
    let Ok(Ok(events)) = tokio::time::timeout(FETCH_TIMEOUT, client.fetch_events(filter)).await
    else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for event in events {
        for url in parse_file_metadata_mirrors(&event, &hash) {
            if seen.insert(url.clone()) {
                out.push(url);
                if out.len() >= MAX_MIRRORS_PER_HASH {
                    return out;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Tag, Timestamp};

    fn signed_event(keys: &Keys, kind: u16, created_at: u64, tags: Vec<Tag>) -> Event {
        EventBuilder::new(Kind::from_u16(kind), "")
            .tags(tags)
            .custom_created_at(Timestamp::from(created_at))
            .finalize(keys)
            .unwrap()
    }

    #[test]
    fn parses_newest_10063_server_list_and_drops_non_blossom() {
        let keys = Keys::generate();
        let pk = keys.public_key().to_hex();
        let old = signed_event(
            &keys,
            KIND_USER_SERVER_LIST,
            100,
            vec![Tag::parse(["server", "https://old.blossom.example/"]).unwrap()],
        );
        let new = signed_event(
            &keys,
            KIND_USER_SERVER_LIST,
            200,
            vec![
                Tag::parse(["server", "https://good.blossom.example/"]).unwrap(),
                Tag::parse(["server", "https://image.nostr.build"]).unwrap(),
                Tag::parse(["server", "http://127.0.0.1:8080"]).unwrap(),
                Tag::parse(["server", "https://good.blossom.example"]).unwrap(),
            ],
        );
        let servers = newest_user_server_list(&[old, new], &pk);
        assert_eq!(servers, vec!["https://good.blossom.example"]);
    }

    #[test]
    fn parses_1063_mirrors_only_for_matching_x_tag() {
        let keys = Keys::generate();
        let hash = "ab".repeat(32);
        let wrong = "cd".repeat(32);
        let matching = signed_event(
            &keys,
            KIND_FILE_METADATA,
            10,
            vec![
                Tag::parse(["x", hash.as_str()]).unwrap(),
                Tag::parse(["url", "https://mirror1.example/file.mp4"]).unwrap(),
                Tag::parse(["fallback", "https://mirror2.example/file.mp4"]).unwrap(),
                Tag::parse(["fallback", "http://localhost:9000/bad.mp4"]).unwrap(),
            ],
        );
        assert_eq!(
            parse_file_metadata_mirrors(&matching, &hash.to_uppercase()),
            vec![
                "https://mirror1.example/file.mp4",
                "https://mirror2.example/file.mp4",
            ]
        );
        assert!(parse_file_metadata_mirrors(&matching, &wrong).is_empty());
    }

    #[test]
    fn merge_failover_urls_preserves_priority_and_deduplicates() {
        let hash = "ef".repeat(32);
        let event_urls = vec![format!("https://event.example/{hash}.mp4")];
        let author = vec![
            "https://author.example".to_owned(),
            "https://event.example".to_owned(),
        ];
        let nip94 = vec![format!("https://nip94.example/{hash}.mp4")];
        let own = vec!["https://own.example".to_owned()];

        let merged =
            merge_failover_urls(&event_urls, &author, &nip94, &own, Some(&hash), Some("mp4"));
        assert_eq!(
            merged,
            vec![
                format!("https://event.example/{hash}.mp4"),
                format!("https://author.example/{hash}.mp4"),
                format!("https://nip94.example/{hash}.mp4"),
                format!("https://own.example/{hash}.mp4"),
            ]
        );
    }

    #[test]
    fn list_cache_deduplicates_and_expires() {
        let mut cache = ListCache::new(Duration::from_secs(60));
        let t0 = Instant::now();
        assert!(cache.begin_fetch("AbC", t0));
        assert!(!cache.begin_fetch("abc", t0));
        cache.store("ABC", vec!["https://m.example".to_owned()], t0);
        assert_eq!(
            cache.get_fresh("abc", t0 + Duration::from_secs(59)),
            Some(&["https://m.example".to_owned()][..])
        );
        assert!(
            cache
                .get_fresh("abc", t0 + Duration::from_secs(60))
                .is_none()
        );
    }
}
