//! Pure NIP-65 Inbox/Outbox + Private Relay routing rules and codec.
//!
//! Separates three distinct relay roles:
//! 1. **Video Feed Relays** (local app settings): viewer's content sources for
//!    Home, Shorts, and Live discovery feeds.
//! 2. **Personal NIP-65 Inbox/Outbox (`kind 10002`)**:
//!    - Outbox (`write`): where an author publishes their own events.
//!    - Inbox (`read`): where others send replies, mentions, reactions, and zaps.
//! 3. **Private Relays** (local app settings only, never in public `kind 10002`):
//!    self-hosted `wss://` or loopback `ws://127.0.0.1` / `ws://localhost` relays
//!    for encrypted private lists and personal backups of own events.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use nostr_sdk::prelude::Event;
use url::Url;

use crate::community::session::RelayTarget;
use crate::nip46::{CommunityAction, SignRequest};

/// NIP-65 relay list event kind.
pub const KIND_RELAY_LIST: u16 = 10002;

/// Bootstrap/metadata relays queried for NIP-65 lists and profiles.
pub const METADATA_RELAYS: &[&str] = &[
    "wss://purplepag.es",
    "wss://relay.damus.io",
    "wss://nos.lol",
    "wss://relay.primal.net",
];

/// Default fallback relays for NIP-57 zap requests/receipts.
pub const DEFAULT_ZAP_RELAYS: &[&str] = &["wss://relay.damus.io", "wss://nos.lol"];

/// Fan-out caps matching the cross-client relay specification.
pub const MAX_AUTHOR_CONTENT_RELAYS: usize = 10;
pub const MAX_LIVE_BANNER_RELAYS: usize = 10;
pub const MAX_COMMENT_READ_RELAYS: usize = 10;
pub const MAX_COMMENT_PUBLISH_RELAYS: usize = 12;
pub const MAX_REACTION_PUBLISH_RELAYS: usize = 10;
pub const MAX_ZAP_RELAYS: usize = 10;
pub const MAX_AUTHOR_OUTBOX_FOR_CONTENT: usize = 4;
pub const MAX_AUTHOR_INBOX_FOR_READ: usize = 4;
pub const MAX_INBOX_PER_TAGGED_USER: usize = 3;
pub const MAX_MENTION_INBOX: usize = 2;
pub const MAX_OUTBOX_FALLBACK: usize = 2;
pub const MAX_OWN_OUTBOX_FOR_ZAP: usize = 3;

/// In-memory TTL for resolved author `kind 10002` relay lists.
pub const AUTHOR_RELAY_CACHE_TTL: Duration = Duration::from_secs(30 * 60);

/// Returns `true` for loopback hostnames/addresses (`127.0.0.1`, `localhost`, `::1`).
pub fn is_loopback_host(host: &str) -> bool {
    let clean = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    clean == "127.0.0.1" || clean == "localhost" || clean == "::1"
}

/// Normalizes a relay URL according to the cross-client spec:
/// - Trims whitespace and strips trailing `/`.
/// - Public mode (`allow_local_ws = false`): requires `wss://` with a non-empty host
///   and excludes loopback hosts (`127.0.0.1`, `localhost`, `::1`).
/// - Private mode (`allow_local_ws = true`): allows `wss://` **and** loopback `ws://`
///   (`127.0.0.1`, `localhost`, `::1`). Rejects non-loopback `ws://` and non-WebSocket schemes.
pub fn normalize_relay_url(raw: &str, allow_local_ws: bool) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let parsed = Url::parse(trimmed).ok()?;
    let scheme = parsed.scheme();
    let host = parsed.host_str()?;
    if host.is_empty() {
        return None;
    }
    let loopback = is_loopback_host(host);
    match scheme {
        "wss" => {
            if !allow_local_ws && loopback {
                return None;
            }
        }
        "ws" => {
            if !allow_local_ws || !loopback {
                return None;
            }
        }
        _ => return None,
    }
    let mut normalized = parsed.to_string();
    while normalized.ends_with('/') {
        normalized.pop();
    }
    Some(normalized)
}

/// Encodes a user's NIP-65 Inbox/Outbox list into canonical `["r", url, marker?]` tags:
/// 1. Drops entries where `!read && !write`.
/// 2. Normalizes URLs and drops loopback/private hosts.
/// 3. Deduplicates by normalized URL (merging flags with logical OR).
/// 4. Emits `["r", url]` when `read && write`, `["r", url, "read"]` when read-only,
///    and `["r", url, "write"]` when write-only.
pub fn build_nip65_tags(relays: &[RelayTarget]) -> Vec<Vec<String>> {
    let mut order: Vec<String> = Vec::new();
    let mut merged: HashMap<String, (bool, bool)> = HashMap::new();

    for relay in relays {
        if !relay.read && !relay.write {
            continue;
        }
        let Some(url) = normalize_relay_url(&relay.url, false) else {
            continue;
        };
        let entry = merged.entry(url.clone()).or_insert_with(|| {
            order.push(url);
            (false, false)
        });
        entry.0 |= relay.read;
        entry.1 |= relay.write;
    }

    order
        .into_iter()
        .filter_map(|url| {
            let (read, write) = merged.remove(&url)?;
            match (read, write) {
                (true, true) => Some(vec!["r".to_string(), url]),
                (true, false) => Some(vec!["r".to_string(), url, "read".to_string()]),
                (false, true) => Some(vec!["r".to_string(), url, "write".to_string()]),
                (false, false) => None,
            }
        })
        .collect()
}

/// Parses a NIP-65 `kind 10002` event into deduplicated public `RelayTarget` entries.
/// Excludes non-`wss://` and loopback hosts, and merges duplicate URLs with logical OR.
pub fn parse_nip65_relay_configs(event: &Event) -> Vec<RelayTarget> {
    if event.kind.as_u16() != KIND_RELAY_LIST {
        return Vec::new();
    }
    let mut order: Vec<String> = Vec::new();
    let mut merged: HashMap<String, (bool, bool)> = HashMap::new();

    for tag in event.tags.iter() {
        let slice = tag.as_slice();
        if slice.first().map(String::as_str) != Some("r") {
            continue;
        }
        let Some(raw_url) = slice.get(1) else {
            continue;
        };
        let Some(url) = normalize_relay_url(raw_url, false) else {
            continue;
        };
        let (read, write) = match slice
            .get(2)
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("read") => (true, false),
            Some("write") => (false, true),
            None | Some("") => (true, true),
            Some(_) => continue,
        };
        let entry = merged.entry(url.clone()).or_insert_with(|| {
            order.push(url);
            (false, false)
        });
        entry.0 |= read;
        entry.1 |= write;
    }

    order
        .into_iter()
        .filter_map(|url| {
            let (read, write) = merged.remove(&url)?;
            (read || write).then_some(RelayTarget { url, read, write })
        })
        .collect()
}

/// Unsigned NIP-65 `kind 10002` relay list event ready for signing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsignedRelayList {
    pub kind: u16,
    pub tags: Vec<Vec<String>>,
    pub content: String,
}

impl UnsignedRelayList {
    pub fn from_targets(relays: &[RelayTarget]) -> Self {
        Self {
            kind: KIND_RELAY_LIST,
            tags: build_nip65_tags(relays),
            content: String::new(),
        }
    }

    pub fn to_sign_request(
        &self,
        owner_pubkey: impl Into<String>,
        session_generation: u64,
    ) -> SignRequest {
        SignRequest {
            action: CommunityAction::RelayList,
            expected_author_pubkey: owner_pubkey.into(),
            unsigned_kind: self.kind,
            unsigned_content: self.content.clone(),
            unsigned_tags: self.tags.clone(),
            session_generation,
        }
    }
}

/// Parsed NIP-65 relay list for one author.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthorRelayList {
    pub pubkey: String,
    pub inbox_relays: Vec<String>,
    pub outbox_relays: Vec<String>,
}

impl AuthorRelayList {
    pub fn from_targets(pubkey: impl Into<String>, targets: &[RelayTarget]) -> Self {
        let mut inbox_relays = Vec::new();
        let mut inbox_seen = HashSet::new();
        let mut outbox_relays = Vec::new();
        let mut outbox_seen = HashSet::new();

        for target in targets {
            let Some(url) = normalize_relay_url(&target.url, false) else {
                continue;
            };
            if target.read && inbox_seen.insert(url.clone()) {
                inbox_relays.push(url.clone());
            }
            if target.write && outbox_seen.insert(url.clone()) {
                outbox_relays.push(url);
            }
        }

        Self {
            pubkey: pubkey.into().trim().to_ascii_lowercase(),
            inbox_relays,
            outbox_relays,
        }
    }

    pub fn from_event(event: &Event) -> Self {
        Self::from_targets(event.pubkey.to_hex(), &parse_nip65_relay_configs(event))
    }

    #[cfg(test)]
    pub fn new(
        pubkey: impl Into<String>,
        inbox_relays: Vec<String>,
        outbox_relays: Vec<String>,
    ) -> Self {
        Self {
            pubkey: pubkey.into().trim().to_ascii_lowercase(),
            inbox_relays,
            outbox_relays,
        }
    }
}

/// In-memory 30-minute TTL cache with in-flight deduplication for author `kind 10002` lookups.
#[derive(Debug)]
pub struct AuthorRelayCache {
    ttl: Duration,
    entries: HashMap<String, (Instant, AuthorRelayList)>,
    in_flight: HashSet<String>,
}

impl Default for AuthorRelayCache {
    fn default() -> Self {
        Self::new(AUTHOR_RELAY_CACHE_TTL)
    }
}

impl AuthorRelayCache {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            entries: HashMap::new(),
            in_flight: HashSet::new(),
        }
    }

    /// Returns a fresh cached entry if present and within TTL.
    pub fn get_fresh(&self, pubkey: &str, now: Instant) -> Option<&AuthorRelayList> {
        let key = pubkey.trim().to_ascii_lowercase();
        let (fetched_at, list) = self.entries.get(&key)?;
        (now.saturating_duration_since(*fetched_at) < self.ttl).then_some(list)
    }

    /// Stores a resolved list and clears its in-flight marker.
    pub fn insert(&mut self, list: AuthorRelayList, now: Instant) {
        let key = list.pubkey.trim().to_ascii_lowercase();
        self.in_flight.remove(&key);
        self.entries.insert(key, (now, list));
    }

    /// Claims pubkeys that are neither fresh in cache nor currently in-flight.
    pub fn claim_missing(&mut self, pubkeys: &[String], now: Instant) -> Vec<String> {
        let mut claimed = Vec::new();
        let mut seen = HashSet::new();
        for pk in pubkeys {
            let key = pk.trim().to_ascii_lowercase();
            if key.is_empty() || !seen.insert(key.clone()) {
                continue;
            }
            if self.get_fresh(&key, now).is_some() || !self.in_flight.insert(key.clone()) {
                continue;
            }
            claimed.push(key);
        }
        claimed
    }

    /// Releases in-flight markers for pubkeys whose batch fetch finished (e.g. errored).
    pub fn release_in_flight(&mut self, pubkeys: &[String]) {
        for pk in pubkeys {
            self.in_flight.remove(&pk.trim().to_ascii_lowercase());
        }
    }
}

fn push_unique_normalized(
    out: &mut Vec<String>,
    seen: &mut HashSet<String>,
    raw: &str,
    allow_local_ws: bool,
    cap: Option<usize>,
) {
    if cap.is_some_and(|max| out.len() >= max) {
        return;
    }
    let Some(url) = normalize_relay_url(raw, allow_local_ws) else {
        return;
    };
    if seen.insert(url.clone()) {
        out.push(url);
    }
}

fn collect_relays(
    groups: impl IntoIterator<Item = impl IntoIterator<Item = String>>,
    allow_local_ws: bool,
    cap: Option<usize>,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for group in groups {
        for url in group {
            push_unique_normalized(&mut out, &mut seen, &url, allow_local_ws, cap);
            if cap.is_some_and(|max| out.len() >= max) {
                return out;
            }
        }
    }
    out
}

/// Relays for loading a creator's channel, videos, Shorts, or deep-link `naddr`:
/// 1. Author's NIP-65 **Outbox** (`write`, max 4)
/// 2. Hint relays (if `naddr`/`nevent`)
/// 3. Configured Video Feed read relays
///
/// Cap: 10.
pub fn author_content_relays(
    author: Option<&AuthorRelayList>,
    hint_relays: &[String],
    configured_read_relays: &[String],
) -> Vec<String> {
    let author_outbox: Vec<String> = author
        .map(|a| {
            a.outbox_relays
                .iter()
                .take(MAX_AUTHOR_OUTBOX_FOR_CONTENT)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    collect_relays(
        [
            author_outbox,
            hint_relays.to_vec(),
            configured_read_relays.to_vec(),
        ],
        true,
        Some(MAX_AUTHOR_CONTENT_RELAYS),
    )
}

/// Relays for loading a channel's live banner (`kind 30311`):
/// 1. Configured Video Feed read relays
/// 2. Author's NIP-65 **Outbox** (`write`)
/// 3. Hint relays
///
/// Cap: 10.
pub fn channel_live_banner_relays(
    configured_read_relays: &[String],
    author: Option<&AuthorRelayList>,
    hint_relays: &[String],
) -> Vec<String> {
    let author_outbox = author.map(|a| a.outbox_relays.clone()).unwrap_or_default();
    collect_relays(
        [
            configured_read_relays.to_vec(),
            author_outbox,
            hint_relays.to_vec(),
        ],
        true,
        Some(MAX_LIVE_BANNER_RELAYS),
    )
}

/// Relays for reading comments (`kind 1111`, `1`) on a video:
/// 1. Video source relay (if known)
/// 2. Video author's NIP-65 **Inbox** (`read`, max 4)
/// 3. Configured Video Feed read relays
/// 4. Author's NIP-65 Outbox (max 2, fallback)
///
/// Cap: 10.
pub fn comment_read_relays(
    video_source_relay: Option<&str>,
    author: Option<&AuthorRelayList>,
    configured_read_relays: &[String],
) -> Vec<String> {
    let source = video_source_relay.into_iter().map(str::to_string).collect();
    let author_inbox = author
        .map(|a| {
            a.inbox_relays
                .iter()
                .take(MAX_AUTHOR_INBOX_FOR_READ)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let author_outbox = author
        .map(|a| {
            a.outbox_relays
                .iter()
                .take(MAX_OUTBOX_FALLBACK)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    collect_relays(
        [
            source,
            author_inbox,
            configured_read_relays.to_vec(),
            author_outbox,
        ],
        true,
        Some(MAX_COMMENT_READ_RELAYS),
    )
}

/// Relays for publishing a comment or reply (`kind 1111`):
/// 1. Own NIP-65 **Outbox** (`write`)
/// 2. Configured write relays
/// 3. Video author's NIP-65 **Inbox** (`read`, max 3)
/// 4. Replied-to author's NIP-65 **Inbox** (`read`, max 3)
/// 5. Mentioned users' NIP-65 **Inbox** (`read`, max 2 each)
/// 6. Video source relay
/// 7. Private Relays (personal backup)
///
/// Cap: 12.
pub struct CommentPublishInput<'a> {
    pub video_source_relay: Option<&'a str>,
    pub own_outbox_relays: &'a [String],
    pub configured_write_relays: &'a [String],
    pub video_author_relays: Option<&'a AuthorRelayList>,
    pub reply_to_author_relays: Option<&'a AuthorRelayList>,
    pub mentioned_authors_relays: &'a [&'a AuthorRelayList],
    pub private_relays: &'a [String],
}

pub fn comment_publish_relays(input: &CommentPublishInput<'_>) -> Vec<String> {
    let video_author_inbox: Vec<String> = input
        .video_author_relays
        .map(|a| {
            a.inbox_relays
                .iter()
                .take(MAX_INBOX_PER_TAGGED_USER)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let reply_to_inbox: Vec<String> = input
        .reply_to_author_relays
        .map(|a| {
            a.inbox_relays
                .iter()
                .take(MAX_INBOX_PER_TAGGED_USER)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let mut mentioned_inboxes: Vec<String> = Vec::new();
    for mentioned in input.mentioned_authors_relays {
        mentioned_inboxes.extend(
            mentioned
                .inbox_relays
                .iter()
                .take(MAX_MENTION_INBOX)
                .cloned(),
        );
    }
    let source: Vec<String> = input
        .video_source_relay
        .into_iter()
        .map(str::to_string)
        .collect();

    collect_relays(
        [
            input.own_outbox_relays.to_vec(),
            input.configured_write_relays.to_vec(),
            video_author_inbox,
            reply_to_inbox,
            mentioned_inboxes,
            source,
            input.private_relays.to_vec(),
        ],
        true,
        Some(MAX_COMMENT_PUBLISH_RELAYS),
    )
}

/// Relays for publishing a reaction / like (`kind 7`):
/// 1. Configured write relays
/// 2. Own NIP-65 **Outbox**
/// 3. Recipient's NIP-65 **Inbox** (`read`, max 4)
/// 4. Video source relay
/// 5. Recipient's NIP-65 Outbox (max 2)
///
/// Cap: 10.
pub fn reaction_publish_relays(
    configured_write_relays: &[String],
    own_outbox_relays: &[String],
    recipient: Option<&AuthorRelayList>,
    video_source_relay: Option<&str>,
) -> Vec<String> {
    let recipient_inbox = recipient
        .map(|a| {
            a.inbox_relays
                .iter()
                .take(MAX_AUTHOR_INBOX_FOR_READ)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let source = video_source_relay.into_iter().map(str::to_string).collect();
    let recipient_outbox = recipient
        .map(|a| {
            a.outbox_relays
                .iter()
                .take(MAX_OUTBOX_FALLBACK)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    collect_relays(
        [
            configured_write_relays.to_vec(),
            own_outbox_relays.to_vec(),
            recipient_inbox,
            source,
            recipient_outbox,
        ],
        true,
        Some(MAX_REACTION_PUBLISH_RELAYS),
    )
}

/// Relays for a NIP-57 Zap Request `["relays", ...]` tag (public relays only — loopback excluded):
/// 1. Stream's `liveRelays` (if live stream)
/// 2. Recipient's NIP-65 **Inbox** (`read`, max 4; `liveHostPubkey` for live streams)
/// 3. Video source relay
/// 4. Configured write relays + Own NIP-65 Outbox (max 3)
/// 5. Recipient's Outbox (max 2) + default zap relays
///
/// Cap: 10.
pub fn zap_request_relays(
    stream_relays: &[String],
    recipient: Option<&AuthorRelayList>,
    video_source_relay: Option<&str>,
    configured_write_relays: &[String],
    own_outbox_relays: &[String],
    default_zap_relays: &[String],
) -> Vec<String> {
    let recipient_inbox = recipient
        .map(|a| {
            a.inbox_relays
                .iter()
                .take(MAX_AUTHOR_INBOX_FOR_READ)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let source = video_source_relay.into_iter().map(str::to_string).collect();
    let own_outbox = own_outbox_relays
        .iter()
        .take(MAX_OWN_OUTBOX_FOR_ZAP)
        .cloned()
        .collect();
    let recipient_outbox = recipient
        .map(|a| {
            a.outbox_relays
                .iter()
                .take(MAX_OUTBOX_FALLBACK)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    collect_relays(
        [
            stream_relays.to_vec(),
            recipient_inbox,
            source,
            configured_write_relays.to_vec(),
            own_outbox,
            recipient_outbox,
            default_zap_relays.to_vec(),
        ],
        false,
        Some(MAX_ZAP_RELAYS),
    )
}

/// Relays for publishing own content, profiles, follows, playlists, or deletions:
/// 1. Own NIP-65 **Outbox** (`write`)
/// 2. Configured write relays
/// 3. Private Relays (personal backup)
/// 4. Optional extra relays (e.g. metadata/bootstrap relays for `0`, `10002`, `10020`)
///
/// No cap.
pub fn own_publish_relays(
    own_outbox_relays: &[String],
    configured_write_relays: &[String],
    private_relays: &[String],
    extra_relays: &[String],
) -> Vec<String> {
    collect_relays(
        [
            own_outbox_relays.to_vec(),
            configured_write_relays.to_vec(),
            private_relays.to_vec(),
            extra_relays.to_vec(),
        ],
        true,
        None,
    )
}

/// Relays for publishing an updated `kind 10002` event:
/// Both new and previous Outbox & Inbox relays + configured write + private backups + metadata relays.
/// No cap.
pub fn nip65_publish_relays(
    new_relays: &[RelayTarget],
    previous_relays: &[RelayTarget],
    configured_write_relays: &[String],
    private_relays: &[String],
    metadata_relays: &[String],
) -> Vec<String> {
    let mut nip65_urls: Vec<String> = Vec::new();
    for target in new_relays.iter().chain(previous_relays.iter()) {
        if target.read || target.write {
            nip65_urls.push(target.url.clone());
        }
    }
    collect_relays(
        [
            nip65_urls,
            configured_write_relays.to_vec(),
            private_relays.to_vec(),
            metadata_relays.to_vec(),
        ],
        true,
        None,
    )
}

/// Relays for syncing and publishing private/encrypted personal lists (e.g. `kind 10000` mute list):
/// 1. Private Relays (highest priority, including loopback `ws://127.0.0.1` / `ws://localhost`)
/// 2. Own NIP-65 **Outbox** & **Inbox**
/// 3. Configured read/write relays
/// 4. Metadata/bootstrap relays
///
/// No cap.
pub fn private_list_relays(
    private_relays: &[String],
    own_outbox_relays: &[String],
    own_inbox_relays: &[String],
    configured_relays: &[String],
    metadata_relays: &[String],
) -> Vec<String> {
    collect_relays(
        [
            private_relays.to_vec(),
            own_outbox_relays.to_vec(),
            own_inbox_relays.to_vec(),
            configured_relays.to_vec(),
            metadata_relays.to_vec(),
        ],
        true,
        None,
    )
}

/// Extracts `read = true` (Inbox) URLs from a NIP-65 target list.
pub fn inbox_urls(targets: &[RelayTarget]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for target in targets {
        if target.read {
            push_unique_normalized(&mut out, &mut seen, &target.url, false, None);
        }
    }
    out
}

/// Extracts `write = true` (Outbox) URLs from a NIP-65 target list.
pub fn outbox_urls(targets: &[RelayTarget]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for target in targets {
        if target.write {
            push_unique_normalized(&mut out, &mut seen, &target.url, false, None);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Kind, Tag};

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|v| (*v).to_string()).collect()
    }

    fn target(url: &str, read: bool, write: bool) -> RelayTarget {
        RelayTarget {
            url: url.to_string(),
            read,
            write,
        }
    }

    #[test]
    fn normalize_relay_url_enforces_public_and_private_rules() {
        assert_eq!(
            normalize_relay_url("  wss://Relay.Example.com/// ", false),
            Some("wss://relay.example.com".to_string())
        );
        // Loopback excluded from public relays
        assert_eq!(normalize_relay_url("wss://127.0.0.1:8080", false), None);
        assert_eq!(normalize_relay_url("wss://localhost:8080", false), None);
        assert_eq!(normalize_relay_url("wss://[::1]:8080", false), None);
        assert_eq!(normalize_relay_url("ws://127.0.0.1:4869", false), None);
        // Private relays allow wss:// and loopback ws://, reject non-loopback ws://
        assert_eq!(
            normalize_relay_url("ws://127.0.0.1:4869/", true),
            Some("ws://127.0.0.1:4869".to_string())
        );
        assert_eq!(
            normalize_relay_url("ws://localhost:7777/", true),
            Some("ws://localhost:7777".to_string())
        );
        assert_eq!(
            normalize_relay_url("ws://[::1]:7777/", true),
            Some("ws://[::1]:7777".to_string())
        );
        assert_eq!(normalize_relay_url("ws://public.example.com", true), None);
        assert_eq!(normalize_relay_url("https://relay.example.com", true), None);
        assert_eq!(normalize_relay_url("   ", true), None);
    }

    #[test]
    fn nip65_codec_encodes_markers_drops_invalid_and_round_trips() {
        let input = vec![
            target("wss://both.example/", true, true),
            target("wss://read-only.example", true, false),
            target("wss://write-only.example", false, true),
            target("wss://merge.example", true, false),
            target("wss://MERGE.EXAMPLE/", false, true),
            target("wss://neither.example", false, false),
            target("ws://127.0.0.1:4869", true, true),
            target("wss://localhost:7777", true, true),
            target("wss://[::1]:7777", true, true),
            target("ws://insecure.example", true, true),
        ];

        let tags = build_nip65_tags(&input);
        assert_eq!(
            tags,
            vec![
                s(&["r", "wss://both.example"]),
                s(&["r", "wss://read-only.example", "read"]),
                s(&["r", "wss://write-only.example", "write"]),
                s(&["r", "wss://merge.example"]),
            ]
        );

        let keys = Keys::generate();
        let event = EventBuilder::new(Kind::from_u16(KIND_RELAY_LIST), "")
            .tags(tags.iter().map(|t| Tag::parse(t).unwrap()))
            .finalize(&keys)
            .unwrap();
        let parsed = parse_nip65_relay_configs(&event);
        assert_eq!(
            parsed,
            vec![
                target("wss://both.example", true, true),
                target("wss://read-only.example", true, false),
                target("wss://write-only.example", false, true),
                target("wss://merge.example", true, true),
            ]
        );
        assert_eq!(build_nip65_tags(&parsed), tags);
    }

    #[test]
    fn author_content_relays_prioritizes_outbox_then_hints_then_configured() {
        let author = AuthorRelayList::new(
            "author",
            s(&["wss://author-inbox-only.example"]),
            s(&[
                "wss://out1.example",
                "wss://out2.example",
                "wss://out3.example",
                "wss://out4.example",
                "wss://out5.example",
            ]),
        );
        let hints = s(&["wss://hint.example", "wss://out1.example/"]);
        let configured = s(&["wss://feed1.example", "wss://feed2.example"]);
        let result = author_content_relays(Some(&author), &hints, &configured);
        assert_eq!(
            result,
            s(&[
                "wss://out1.example",
                "wss://out2.example",
                "wss://out3.example",
                "wss://out4.example",
                "wss://hint.example",
                "wss://feed1.example",
                "wss://feed2.example",
            ])
        );
        assert!(!result.iter().any(|r| r.contains("author-inbox-only")));
        assert!(!result.iter().any(|r| r.contains("out5")));
    }

    #[test]
    fn comment_read_relays_prioritizes_source_and_author_inbox() {
        let author = AuthorRelayList::new(
            "author",
            s(&["wss://a-in1.example", "wss://a-in2.example"]),
            s(&[
                "wss://a-out1.example",
                "wss://a-out2.example",
                "wss://a-out3.example",
            ]),
        );
        let result = comment_read_relays(
            Some("wss://source.example/"),
            Some(&author),
            &s(&["wss://feed.example"]),
        );
        assert_eq!(
            result,
            s(&[
                "wss://source.example",
                "wss://a-in1.example",
                "wss://a-in2.example",
                "wss://feed.example",
                "wss://a-out1.example",
                "wss://a-out2.example",
            ])
        );
    }

    #[test]
    fn comment_publish_relays_includes_inboxes_and_private_omits_tagged_outboxes() {
        let video_author = AuthorRelayList::new(
            "video-author",
            s(&["wss://va-in1.example", "wss://va-in2.example"]),
            s(&["wss://va-out-only.example"]),
        );
        let reply_author = AuthorRelayList::new(
            "reply-author",
            s(&["wss://ra-in1.example"]),
            s(&["wss://ra-out-only.example"]),
        );
        let mentioned = AuthorRelayList::new(
            "mentioned",
            s(&[
                "wss://m-in1.example",
                "wss://m-in2.example",
                "wss://m-in3.example",
            ]),
            s(&["wss://m-out-only.example"]),
        );

        let result = comment_publish_relays(&CommentPublishInput {
            video_source_relay: Some("wss://video-src.example"),
            own_outbox_relays: &s(&["wss://own-out.example"]),
            configured_write_relays: &s(&["wss://cfg-write.example"]),
            video_author_relays: Some(&video_author),
            reply_to_author_relays: Some(&reply_author),
            mentioned_authors_relays: &[&mentioned],
            private_relays: &s(&["ws://127.0.0.1:4869"]),
        });

        assert_eq!(
            result,
            s(&[
                "wss://own-out.example",
                "wss://cfg-write.example",
                "wss://va-in1.example",
                "wss://va-in2.example",
                "wss://ra-in1.example",
                "wss://m-in1.example",
                "wss://m-in2.example",
                "wss://video-src.example",
                "ws://127.0.0.1:4869",
            ])
        );
        assert!(!result.iter().any(|r| r.contains("out-only")));
        assert!(!result.iter().any(|r| r.contains("m-in3")));
    }

    #[test]
    fn zap_request_relays_excludes_loopback_and_caps_at_ten() {
        let recipient = AuthorRelayList::new(
            "host",
            s(&["wss://host-in.example", "ws://127.0.0.1:4869"]),
            s(&["wss://host-out.example"]),
        );
        let result = zap_request_relays(
            &s(&["wss://stream.example/"]),
            Some(&recipient),
            Some("wss://src.example"),
            &s(&["wss://cfg.example"]),
            &s(&["wss://own-out.example"]),
            &s(&["wss://default-zap.example"]),
        );
        assert_eq!(
            result,
            s(&[
                "wss://stream.example",
                "wss://host-in.example",
                "wss://src.example",
                "wss://cfg.example",
                "wss://own-out.example",
                "wss://host-out.example",
                "wss://default-zap.example",
            ])
        );

        let many = (0..20)
            .map(|i| format!("wss://r{i}.example"))
            .collect::<Vec<_>>();
        assert_eq!(
            zap_request_relays(&many, None, None, &[], &[], &[]).len(),
            MAX_ZAP_RELAYS
        );
    }

    #[test]
    fn private_list_relays_prioritizes_private_relays_first() {
        let result = private_list_relays(
            &s(&["ws://127.0.0.1:4869/", "wss://my-private.example"]),
            &s(&["wss://own-out.example"]),
            &s(&["wss://own-in.example"]),
            &s(&["wss://feed.example"]),
            &s(&["wss://purplepag.es"]),
        );
        assert_eq!(
            result,
            s(&[
                "ws://127.0.0.1:4869",
                "wss://my-private.example",
                "wss://own-out.example",
                "wss://own-in.example",
                "wss://feed.example",
                "wss://purplepag.es",
            ])
        );
    }

    #[test]
    fn author_relay_cache_respects_ttl_and_in_flight_dedup() {
        let mut cache = AuthorRelayCache::new(Duration::from_secs(60));
        let start = Instant::now();

        let claimed = cache.claim_missing(&s(&["Alice", "alice", "bob"]), start);
        assert_eq!(claimed, s(&["alice", "bob"]));

        // Concurrent request for the same keys gets nothing while in-flight.
        assert!(cache.claim_missing(&s(&["alice", "bob"]), start).is_empty());

        cache.insert(
            AuthorRelayList::new("alice", s(&["wss://in.example"]), s(&["wss://out.example"])),
            start,
        );
        cache.release_in_flight(&s(&["bob"]));

        assert!(
            cache
                .get_fresh("ALICE", start + Duration::from_secs(59))
                .is_some()
        );
        assert!(
            cache
                .get_fresh("alice", start + Duration::from_secs(61))
                .is_none()
        );

        let again = cache.claim_missing(&s(&["alice", "bob"]), start + Duration::from_secs(30));
        assert_eq!(again, s(&["bob"]));

        let expired = cache.claim_missing(&s(&["alice"]), start + Duration::from_secs(61));
        assert_eq!(expired, s(&["alice"]));
    }
}
