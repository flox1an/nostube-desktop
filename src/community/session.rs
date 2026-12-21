use std::collections::{HashMap, HashSet};

use nostr_sdk::prelude::Event;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::settings::RelayEntry;

pub const KIND_RELAY_LIST: u16 = 10002;

/// Identifies whether the app is currently browsing as a guest or a signed-in account.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SessionScope {
    Guest,
    Account { pubkey: String },
}

impl SessionScope {
    pub fn account(pubkey: impl Into<String>) -> Self {
        Self::Account {
            pubkey: pubkey.into(),
        }
    }

    pub fn pubkey(&self) -> Option<&str> {
        match self {
            Self::Guest => None,
            Self::Account { pubkey } => Some(pubkey.as_str()),
        }
    }

    #[allow(dead_code)]
    pub fn is_guest(&self) -> bool {
        matches!(self, Self::Guest)
    }

    #[allow(dead_code)]
    pub fn matches_pubkey(&self, pubkey: &str) -> bool {
        self.pubkey() == Some(pubkey)
    }
}

/// Token captured when an async relay query starts.
/// Any late response whose ticket no longer matches `SessionState::is_current` must be discarded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryTicket {
    pub scope: SessionScope,
    pub generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RelayListStatus {
    Unknown,
    #[allow(dead_code)]
    Loading,
    Loaded,
    Missing,
    #[allow(dead_code)]
    Error(String),
}

/// Relay destination with explicit NIP-65 read/write roles.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayTarget {
    pub url: String,
    pub read: bool,
    pub write: bool,
}

/// Resolved content relays split strictly by role. Signer transport relays are never mixed in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RelayPlan {
    pub read_relays: Vec<String>,
    pub write_relays: Vec<String>,
}

impl RelayPlan {
    #[allow(dead_code)]
    pub fn require_read(&self) -> Result<&[String], &'static str> {
        if self.read_relays.is_empty() {
            Err("no_usable_read_relay")
        } else {
            Ok(&self.read_relays)
        }
    }

    #[allow(dead_code)]
    pub fn require_write(&self) -> Result<&[String], &'static str> {
        if self.write_relays.is_empty() {
            Err("no_usable_write_relay")
        } else {
            Ok(&self.write_relays)
        }
    }

    #[allow(dead_code)]
    pub fn has_any(&self) -> bool {
        !self.read_relays.is_empty() || !self.write_relays.is_empty()
    }
}

/// Tracks the active session scope, monotonic query generation, and account-scoped NIP-65 relays.
#[derive(Clone, Debug)]
pub struct SessionState {
    pub scope: SessionScope,
    pub generation: u64,
    pub nip65_relays: Vec<RelayTarget>,
    pub relay_list_status: RelayListStatus,
}

impl Default for SessionState {
    fn default() -> Self {
        Self::guest()
    }
}

impl SessionState {
    pub fn guest() -> Self {
        Self {
            scope: SessionScope::Guest,
            generation: 0,
            nip65_relays: Vec::new(),
            relay_list_status: RelayListStatus::Unknown,
        }
    }

    pub fn current_ticket(&self) -> QueryTicket {
        QueryTicket {
            scope: self.scope.clone(),
            generation: self.generation,
        }
    }

    pub fn is_current(&self, ticket: &QueryTicket) -> bool {
        self.generation == ticket.generation && self.scope == ticket.scope
    }

    /// Transitions to a signed-in account, incrementing generation to invalidate all in-flight work.
    pub fn activate_account(&mut self, pubkey: impl Into<String>) -> QueryTicket {
        self.scope = SessionScope::account(pubkey);
        self.generation = self.generation.saturating_add(1);
        self.nip65_relays.clear();
        self.relay_list_status = RelayListStatus::Unknown;
        self.current_ticket()
    }

    /// Returns to Guest mode, incrementing generation and clearing account-scoped relay metadata.
    pub fn logout(&mut self) -> QueryTicket {
        self.scope = SessionScope::Guest;
        self.generation = self.generation.saturating_add(1);
        self.nip65_relays.clear();
        self.relay_list_status = RelayListStatus::Unknown;
        self.current_ticket()
    }

    #[allow(dead_code)]
    pub fn apply_nip65_result(
        &mut self,
        ticket: &QueryTicket,
        result: Result<Vec<RelayTarget>, String>,
    ) -> bool {
        if !self.is_current(ticket) {
            return false;
        }
        match result {
            Ok(targets) if targets.is_empty() => {
                self.nip65_relays.clear();
                self.relay_list_status = RelayListStatus::Missing;
            }
            Ok(targets) => {
                self.nip65_relays = targets;
                self.relay_list_status = RelayListStatus::Loaded;
            }
            Err(err) => {
                self.relay_list_status = RelayListStatus::Error(err);
            }
        }
        true
    }

    #[allow(dead_code)]
    pub fn relay_plan(&self, local_relays: &[RelayEntry]) -> RelayPlan {
        merge_relay_plan(local_relays, &self.nip65_relays)
    }
}

/// Normalizes a WebSocket relay URL (lowercase scheme/host, strip trailing slash, reject non-ws).
pub fn normalize_relay_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = Url::parse(trimmed).ok()?;
    let scheme = parsed.scheme();
    if scheme != "ws" && scheme != "wss" {
        return None;
    }
    let host = parsed.host_str()?;
    if host.is_empty() {
        return None;
    }
    let mut normalized = parsed.to_string();
    while normalized.ends_with('/') {
        normalized.pop();
    }
    Some(normalized)
}

/// Parses a NIP-65 (kind 10002) relay list event into deduplicated `RelayTarget` entries.
#[allow(dead_code)]
pub fn parse_nip65_relay_targets(event: &Event) -> Vec<RelayTarget> {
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
        let Some(url) = normalize_relay_url(raw_url) else {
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

/// Merges local relay settings with NIP-65 targets while respecting disabled local relays.
/// - A relay explicitly disabled locally is excluded from both read and write lists.
/// - A NIP-65 read-only relay is never placed in `write_relays`.
/// - When the same URL appears multiple times, URLs are deduplicated.
pub fn merge_relay_plan(local_relays: &[RelayEntry], nip65: &[RelayTarget]) -> RelayPlan {
    let mut disabled: HashSet<String> = HashSet::new();
    let mut local_enabled: Vec<String> = Vec::new();
    let mut local_seen: HashSet<String> = HashSet::new();

    for entry in local_relays {
        let Some(url) = normalize_relay_url(&entry.url) else {
            continue;
        };
        if !entry.enabled {
            disabled.insert(url);
            continue;
        }
        if local_seen.insert(url.clone()) {
            local_enabled.push(url);
        }
    }

    let mut read_relays: Vec<String> = Vec::new();
    let mut read_seen: HashSet<String> = HashSet::new();
    let mut write_relays: Vec<String> = Vec::new();
    let mut write_seen: HashSet<String> = HashSet::new();

    // First record explicit NIP-65 roles so a read-only relay never leaks into write_relays.
    let mut nip65_roles: HashMap<String, (bool, bool)> = HashMap::new();
    for target in nip65 {
        let Some(url) = normalize_relay_url(&target.url) else {
            continue;
        };
        if disabled.contains(&url) {
            continue;
        }
        let role = nip65_roles.entry(url.clone()).or_insert((false, false));
        role.0 |= target.read;
        role.1 |= target.write;
    }

    for url in &local_enabled {
        if disabled.contains(url) {
            continue;
        }
        let (allow_read, allow_write) = nip65_roles.get(url).copied().unwrap_or((true, true));
        if allow_read && read_seen.insert(url.clone()) {
            read_relays.push(url.clone());
        }
        if allow_write && write_seen.insert(url.clone()) {
            write_relays.push(url.clone());
        }
    }

    for target in nip65 {
        let Some(url) = normalize_relay_url(&target.url) else {
            continue;
        };
        if disabled.contains(&url) {
            continue;
        }
        let Some(&(read, write)) = nip65_roles.get(&url) else {
            continue;
        };
        if read && read_seen.insert(url.clone()) {
            read_relays.push(url.clone());
        }
        if write && write_seen.insert(url.clone()) {
            write_relays.push(url);
        }
    }

    RelayPlan {
        read_relays,
        write_relays,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Kind, Tag};

    fn entry(url: &str, enabled: bool) -> RelayEntry {
        RelayEntry {
            url: url.to_string(),
            enabled,
        }
    }

    #[test]
    fn guest_and_account_scopes_isolate_and_invalidate_late_responses() {
        let mut state = SessionState::guest();
        assert!(state.scope.is_guest());
        let guest_ticket = state.current_ticket();

        let ticket_a = state.activate_account("alice");
        assert!(!state.is_current(&guest_ticket));
        assert!(state.is_current(&ticket_a));
        assert!(state.scope.matches_pubkey("alice"));

        // Logout invalidates in-flight ticket A.
        let logout_ticket = state.logout();
        assert!(!state.is_current(&ticket_a));
        assert!(state.is_current(&logout_ticket));
        assert!(!state.apply_nip65_result(
            &ticket_a,
            Ok(vec![RelayTarget {
                url: "wss://a.example".to_string(),
                read: true,
                write: true,
            }])
        ));
        assert!(state.nip65_relays.is_empty());

        // Account B invalidates late response from account A.
        let ticket_a2 = state.activate_account("alice");
        let ticket_b = state.activate_account("bob");
        assert!(!state.is_current(&ticket_a2));
        assert!(state.is_current(&ticket_b));
        assert!(!state.apply_nip65_result(
            &ticket_a2,
            Ok(vec![RelayTarget {
                url: "wss://alice.example".to_string(),
                read: true,
                write: true,
            }])
        ));
        assert!(state.nip65_relays.is_empty());
        assert!(state.apply_nip65_result(&ticket_b, Ok(Vec::new())));
        assert_eq!(state.relay_list_status, RelayListStatus::Missing);
    }

    #[test]
    fn read_only_relay_never_becomes_write_target_and_disabled_is_excluded() {
        let local = vec![
            entry("wss://ReadOnly.Example/", true),
            entry("wss://disabled.example", false),
            entry("wss://shared.example", true),
            entry("wss://SHARED.EXAMPLE/", true),
        ];
        let nip65 = vec![
            RelayTarget {
                url: "wss://readonly.example".to_string(),
                read: true,
                write: false,
            },
            RelayTarget {
                url: "wss://disabled.example".to_string(),
                read: true,
                write: true,
            },
            RelayTarget {
                url: "wss://writeonly.example/".to_string(),
                read: false,
                write: true,
            },
        ];

        let plan = merge_relay_plan(&local, &nip65);
        assert_eq!(
            plan.read_relays,
            vec!["wss://readonly.example", "wss://shared.example"]
        );
        assert_eq!(
            plan.write_relays,
            vec!["wss://shared.example", "wss://writeonly.example"]
        );
        assert!(!plan.write_relays.iter().any(|r| r.contains("readonly")));
        assert!(!plan.read_relays.iter().any(|r| r.contains("disabled")));
        assert!(!plan.write_relays.iter().any(|r| r.contains("disabled")));
    }

    #[test]
    fn empty_relays_return_explicit_error() {
        let plan = merge_relay_plan(&[entry("wss://off.example", false)], &[]);
        assert!(!plan.has_any());
        assert_eq!(plan.require_read(), Err("no_usable_read_relay"));
        assert_eq!(plan.require_write(), Err("no_usable_write_relay"));
    }

    #[test]
    fn parse_nip65_deduplicates_and_merges_roles() {
        let keys = Keys::generate();
        let event = EventBuilder::new(Kind::from_u16(KIND_RELAY_LIST), "")
            .tags([
                Tag::parse(["r", "wss://alpha.example/", "read"]).unwrap(),
                Tag::parse(["r", "wss://alpha.example", "write"]).unwrap(),
                Tag::parse(["r", "wss://reader.example", "read"]).unwrap(),
                Tag::parse(["r", "wss://writer.example", "write"]).unwrap(),
                Tag::parse(["r", "wss://both.example"]).unwrap(),
                Tag::parse(["r", "https://not-a-relay.example"]).unwrap(),
            ])
            .finalize(&keys)
            .unwrap();

        let targets = parse_nip65_relay_targets(&event);
        assert_eq!(
            targets,
            vec![
                RelayTarget {
                    url: "wss://alpha.example".to_string(),
                    read: true,
                    write: true,
                },
                RelayTarget {
                    url: "wss://reader.example".to_string(),
                    read: true,
                    write: false,
                },
                RelayTarget {
                    url: "wss://writer.example".to_string(),
                    read: false,
                    write: true,
                },
                RelayTarget {
                    url: "wss://both.example".to_string(),
                    read: true,
                    write: true,
                },
            ]
        );
    }

    #[test]
    fn signer_transport_stays_separate_from_content_relays() {
        let local = vec![entry("wss://content.example", true)];
        let plan = merge_relay_plan(&local, &[]);
        assert_eq!(plan.read_relays, vec!["wss://content.example"]);
        assert_eq!(plan.write_relays, vec!["wss://content.example"]);
        assert!(!plan.read_relays.iter().any(|r| r.contains("bunker")));
    }
}
