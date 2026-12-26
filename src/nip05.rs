//! NIP-05 identifier verification (`/.well-known/nostr.json`) with a persistent TTL cache and
//! in-flight deduplication.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use serde::{Deserialize, Serialize};

/// How long a positive verification stays fresh before re-checking.
pub const VERIFIED_TTL_SECS: u64 = 24 * 60 * 60;
/// How long a mismatch or network failure is cached before retrying.
pub const ERROR_TTL_SECS: u64 = 60 * 60;
/// Upper bound on cached identities.
const MAX_CACHE_ENTRIES: usize = 500;
/// Upper bound on JSON body size read from a remote domain.
const MAX_RESPONSE_BYTES: usize = 128 * 1024;
/// Network timeout per verification lookup.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

const QUERY_VALUE_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'&')
    .add(b'=')
    .add(b'+')
    .add(b'#')
    .add(b'?')
    .add(b'%');

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Nip05Status {
    Verified,
    Mismatch,
    Unavailable,
}

impl Nip05Status {
    fn ttl_secs(self) -> u64 {
        match self {
            Self::Verified => VERIFIED_TTL_SECS,
            Self::Mismatch | Self::Unavailable => ERROR_TTL_SECS,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct CacheEntry {
    status: Nip05Status,
    checked_at_secs: u64,
}

/// Persistent TTL cache + in-flight deduplication for NIP-05 verification results.
#[derive(Debug, Default)]
pub struct Nip05Cache {
    entries: HashMap<String, CacheEntry>,
    in_flight: HashSet<String>,
}

fn cache_key(nip05: &str, pubkey_hex: &str) -> String {
    format!(
        "{}|{}",
        nip05.trim().to_ascii_lowercase(),
        pubkey_hex.trim().to_ascii_lowercase()
    )
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl Nip05Cache {
    fn path() -> PathBuf {
        crate::paths::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("nip05_cache.json")
    }

    pub fn load() -> Self {
        let entries = fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| serde_json::from_str::<HashMap<String, CacheEntry>>(&s).ok())
            .unwrap_or_default();
        Self {
            entries,
            in_flight: HashSet::new(),
        }
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string(&self.entries) {
            let _ = fs::write(path, json);
        }
    }

    /// Returns a cached status if it is still within its TTL.
    pub fn get_fresh(&self, nip05: &str, pubkey_hex: &str, now_secs: u64) -> Option<Nip05Status> {
        let key = cache_key(nip05, pubkey_hex);
        let entry = self.entries.get(&key)?;
        let age = now_secs.saturating_sub(entry.checked_at_secs);
        (age < entry.status.ttl_secs()).then_some(entry.status)
    }

    /// Marks `(nip05, pubkey_hex)` as in flight if it is neither fresh nor already running.
    pub fn begin_lookup(&mut self, nip05: &str, pubkey_hex: &str, now_secs: u64) -> bool {
        if parse_nip05(nip05).is_none() || self.get_fresh(nip05, pubkey_hex, now_secs).is_some() {
            return false;
        }
        let key = cache_key(nip05, pubkey_hex);
        self.in_flight.insert(key)
    }

    /// Stores a completed lookup result and clears its in-flight mark.
    pub fn record(&mut self, nip05: &str, pubkey_hex: &str, status: Nip05Status, now_secs: u64) {
        let key = cache_key(nip05, pubkey_hex);
        self.in_flight.remove(&key);
        self.entries.insert(
            key,
            CacheEntry {
                status,
                checked_at_secs: now_secs,
            },
        );
        if self.entries.len() > MAX_CACHE_ENTRIES {
            // Evict oldest entries to keep memory and disk bounded.
            let mut order: Vec<(String, u64)> = self
                .entries
                .iter()
                .map(|(k, v)| (k.clone(), v.checked_at_secs))
                .collect();
            order.sort_by_key(|(_, ts)| *ts);
            let drop_count = self.entries.len() - MAX_CACHE_ENTRIES;
            for (k, _) in order.into_iter().take(drop_count) {
                self.entries.remove(&k);
            }
        }
    }
}

/// Parses a NIP-05 identifier (`name@domain` or bare `domain` treated as `_@domain`).
/// Rejects whitespace, paths, ports, `localhost`, and raw IP addresses.
pub fn parse_nip05(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return None;
    }
    let (name, domain) = match trimmed.split_once('@') {
        Some((n, d)) => (n, d),
        None => ("_", trimmed.as_str()),
    };
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return None;
    }
    if domain.is_empty()
        || domain == "localhost"
        || domain.ends_with(".localhost")
        || domain.ends_with(".local")
        || !domain.contains('.')
        || domain.starts_with('.')
        || domain.ends_with('.')
        || domain.parse::<IpAddr>().is_ok()
        || domain.contains('/')
        || domain.contains(':')
        || domain.contains('?')
        || domain.contains('#')
        || domain.contains('@')
        || !domain
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
    {
        return None;
    }
    Some((name.to_owned(), domain.to_owned()))
}

/// Builds the NIP-05 discovery endpoint URL.
pub fn verify_url(name: &str, domain: &str) -> String {
    let encoded = utf8_percent_encode(name, QUERY_VALUE_SET);
    format!("https://{domain}/.well-known/nostr.json?name={encoded}")
}

/// Matches the returned `nostr.json` payload against the expected hex pubkey.
pub fn match_pubkey(body: &str, name: &str, expected_pubkey_hex: &str) -> Nip05Status {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(body) else {
        return Nip05Status::Unavailable;
    };
    let Some(names) = json.get("names").and_then(|v| v.as_object()) else {
        return Nip05Status::Mismatch;
    };
    let target = expected_pubkey_hex.trim().to_ascii_lowercase();
    let matched = names
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .and_then(|(_, v)| v.as_str());
    match matched {
        Some(found) if found.trim().to_ascii_lowercase() == target => Nip05Status::Verified,
        _ => Nip05Status::Mismatch,
    }
}

fn http_client() -> Option<&'static reqwest::Client> {
    static CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(REQUEST_TIMEOUT)
                .user_agent("nostube-desktop")
                .build()
                .ok()
        })
        .as_ref()
}

/// Queries `https://<domain>/.well-known/nostr.json?name=<name>` without following redirects
/// (per NIP-05) and verifies that `names[name]` equals `pubkey_hex`.
pub async fn verify_nip05(nip05: &str, pubkey_hex: &str) -> Nip05Status {
    let Some((name, domain)) = parse_nip05(nip05) else {
        return Nip05Status::Mismatch;
    };
    let Some(client) = http_client() else {
        return Nip05Status::Unavailable;
    };
    let url = verify_url(&name, &domain);
    let Ok(resp) = client.get(&url).send().await else {
        return Nip05Status::Unavailable;
    };
    if !resp.status().is_success() {
        return Nip05Status::Unavailable;
    }
    if resp
        .content_length()
        .is_some_and(|len| len > MAX_RESPONSE_BYTES as u64)
    {
        return Nip05Status::Unavailable;
    }
    let Ok(bytes) = resp.bytes().await else {
        return Nip05Status::Unavailable;
    };
    if bytes.len() > MAX_RESPONSE_BYTES {
        return Nip05Status::Unavailable;
    }
    let Ok(body) = std::str::from_utf8(&bytes) else {
        return Nip05Status::Unavailable;
    };
    match_pubkey(body, &name, pubkey_hex)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_nip05_validates_name_and_domain() {
        assert_eq!(
            parse_nip05("  Alice@Example.COM "),
            Some(("alice".into(), "example.com".into()))
        );
        assert_eq!(
            parse_nip05("_@nostu.be"),
            Some(("_".into(), "nostu.be".into()))
        );
        assert_eq!(
            parse_nip05("nostu.be"),
            Some(("_".into(), "nostu.be".into()))
        );
        assert!(parse_nip05("").is_none());
        assert!(parse_nip05("alice@localhost").is_none());
        assert!(parse_nip05("alice@127.0.0.1").is_none());
        assert!(parse_nip05("alice@example.com/path").is_none());
        assert!(parse_nip05("alice@example.com:8443").is_none());
        assert!(parse_nip05("bad name@example.com").is_none());
    }

    #[test]
    fn verify_url_encodes_name() {
        assert_eq!(
            verify_url("_", "example.com"),
            "https://example.com/.well-known/nostr.json?name=_"
        );
        assert_eq!(
            verify_url("bob.smith", "nostu.be"),
            "https://nostu.be/.well-known/nostr.json?name=bob.smith"
        );
    }

    #[test]
    fn match_pubkey_checks_exact_case_insensitive_match() {
        let pk = "aa".repeat(32);
        let other = "bb".repeat(32);
        let body = format!(r#"{{"names":{{"Alice":"{}"}}}}"#, pk.to_uppercase());
        assert_eq!(match_pubkey(&body, "alice", &pk), Nip05Status::Verified);
        assert_eq!(match_pubkey(&body, "alice", &other), Nip05Status::Mismatch);
        assert_eq!(match_pubkey(&body, "bob", &pk), Nip05Status::Mismatch);
        assert_eq!(
            match_pubkey("not json", "alice", &pk),
            Nip05Status::Unavailable
        );
    }

    #[test]
    fn cache_respects_ttls_and_deduplicates_in_flight() {
        let mut cache = Nip05Cache::default();
        let pk = "cc".repeat(32);
        assert!(cache.begin_lookup("alice@example.com", &pk, 1_000));
        assert!(!cache.begin_lookup("alice@example.com", &pk, 1_001));

        cache.record("alice@example.com", &pk, Nip05Status::Verified, 1_000);
        assert_eq!(
            cache.get_fresh("ALICE@example.com", &pk, 1_000 + VERIFIED_TTL_SECS - 1),
            Some(Nip05Status::Verified)
        );
        assert_eq!(
            cache.get_fresh("alice@example.com", &pk, 1_000 + VERIFIED_TTL_SECS),
            None
        );

        cache.record("bob@example.com", &pk, Nip05Status::Unavailable, 2_000);
        assert_eq!(
            cache.get_fresh("bob@example.com", &pk, 2_000 + ERROR_TTL_SECS - 1),
            Some(Nip05Status::Unavailable)
        );
        assert_eq!(
            cache.get_fresh("bob@example.com", &pk, 2_000 + ERROR_TTL_SECS),
            None
        );
    }
}
