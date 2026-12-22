//! Shared relay connections for one-shot reads.
//!
//! Every feed page, author catalog, profile batch or comment fetch used to build its
//! own `nostr_sdk::Client`, open TCP+TLS+WebSocket connections to 6–15 relays, run one
//! query and tear everything down again. [`ScopedClient`] keeps that per-call shape
//! (add relays, connect, fetch) but borrows one process-wide client whose sockets stay
//! open, so warm relays answer without a new handshake. Each call only queries the
//! relays it added itself.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use nostr_sdk::client::FetchEvents;
use nostr_sdk::prelude::{Client, Filter, RelayUrl};

/// Connections kept open at most; the least recently used beyond this are closed.
const MAX_POOLED_RELAYS: usize = 32;
/// Only relays unused this long are closed: a relay still listed by a running fetch
/// must stay in the pool, or nostr-sdk fails that whole fetch with "relay not found".
const MIN_IDLE_BEFORE_EVICT: Duration = Duration::from_secs(10 * 60);

fn shared() -> &'static Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    CLIENT.get_or_init(Client::default)
}

fn last_used() -> &'static Mutex<HashMap<RelayUrl, Instant>> {
    static LAST_USED: OnceLock<Mutex<HashMap<RelayUrl, Instant>>> = OnceLock::new();
    LAST_USED.get_or_init(Default::default)
}

/// Marks `url` as used now and returns relays to drop so at most `max` stay pooled.
/// Only relays idle for `MIN_IDLE_BEFORE_EVICT` are picked; the cap may be exceeded
/// while every relay is in recent use.
fn touch_and_pick_evictions(
    used: &mut HashMap<RelayUrl, Instant>,
    url: &RelayUrl,
    now: Instant,
    max: usize,
) -> Vec<RelayUrl> {
    used.insert(url.clone(), now);
    if used.len() <= max {
        return Vec::new();
    }
    let mut by_age: Vec<(RelayUrl, Instant)> = used
        .iter()
        .filter(|(_, t)| now.saturating_duration_since(**t) >= MIN_IDLE_BEFORE_EVICT)
        .map(|(u, t)| (u.clone(), *t))
        .collect();
    by_age.sort_by_key(|(_, t)| *t);
    let excess = used.len() - max;
    let evict: Vec<RelayUrl> = by_age
        .into_iter()
        .filter(|(u, _)| u != url)
        .take(excess)
        .map(|(u, _)| u)
        .collect();
    for u in &evict {
        used.remove(u);
    }
    evict
}

async fn is_connected(url: &RelayUrl) -> bool {
    matches!(shared().relay(url).await, Ok(Some(relay)) if relay.status().is_connected())
}

/// A view on the shared client limited to the relays added through it.
pub(crate) struct ScopedClient {
    relays: Mutex<Vec<RelayUrl>>,
}

impl ScopedClient {
    pub(crate) fn new() -> Self {
        Self {
            relays: Mutex::new(Vec::new()),
        }
    }

    /// Adds `url` to this call's relay set (and to the shared pool if it is new).
    /// Returns `Err` for an invalid URL, like `Client::add_relay`.
    pub(crate) async fn add_relay(&self, url: impl AsRef<str>) -> anyhow::Result<bool> {
        let url = RelayUrl::parse(url.as_ref().trim())?;
        let added = shared().add_relay(url.clone()).await?;
        let evict = {
            let mut used = last_used().lock().unwrap_or_else(|e| e.into_inner());
            touch_and_pick_evictions(&mut used, &url, Instant::now(), MAX_POOLED_RELAYS)
        };
        for old in evict {
            let _ = shared().remove_relay(&old).force().await;
        }
        let mut relays = self.relays.lock().unwrap_or_else(|e| e.into_inner());
        if !relays.contains(&url) {
            relays.push(url);
        }
        Ok(added)
    }

    fn urls(&self) -> Vec<RelayUrl> {
        let urls = self
            .relays
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        // Every use keeps these relays from being evicted as idle.
        let now = Instant::now();
        let mut used = last_used().lock().unwrap_or_else(|e| e.into_inner());
        for url in &urls {
            used.insert(url.clone(), now);
        }
        urls
    }

    /// Connects this call's relays that are not connected yet, in parallel, waiting at
    /// most `timeout`. Already connected relays cost nothing.
    pub(crate) async fn connect_and_wait(&self, timeout: Duration) {
        let client = shared();
        let pending = futures::future::join_all(self.urls().into_iter().map(|url| async move {
            if !is_connected(&url).await {
                let _ = client.try_connect_relay(&url, timeout).await;
            }
        }));
        let _ = tokio::time::timeout(timeout, pending).await;
    }

    /// Whether at least one of this call's relays is connected. A fetch without any returns
    /// an empty list instead of an error.
    pub(crate) async fn any_connected(&self) -> bool {
        for url in self.urls() {
            if is_connected(&url).await {
                return true;
            }
        }
        false
    }

    /// Starts connecting without waiting (the fetch waits for the relays it needs).
    pub(crate) async fn connect(&self) {
        let client = shared();
        for url in self.urls() {
            let _ = client.connect_relay(&url).await;
        }
    }

    /// Fetches `filters` (one `Filter` or a `Vec`) from this call's relays only.
    pub(crate) fn fetch_events(&self, filters: impl IntoFilters) -> FetchEvents<'static, 'static> {
        let filters = filters.into_filters();
        let targets: HashMap<RelayUrl, Vec<Filter>> = self
            .urls()
            .into_iter()
            .map(|url| (url, filters.clone()))
            .collect();
        shared().fetch_events(targets)
    }

    /// Connections are shared and stay open; kept so call sites read like before.
    pub(crate) async fn disconnect(&self) {}
}

/// One filter or a list of filters, as `Client::fetch_events` accepts.
pub(crate) trait IntoFilters {
    fn into_filters(self) -> Vec<Filter>;
}

impl IntoFilters for Filter {
    fn into_filters(self) -> Vec<Filter> {
        vec![self]
    }
}

impl IntoFilters for Vec<Filter> {
    fn into_filters(self) -> Vec<Filter> {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(n: usize) -> RelayUrl {
        RelayUrl::parse(&format!("wss://relay{n}.example.com")).unwrap()
    }

    #[test]
    fn evicts_least_recently_used_idle_relays_beyond_the_cap() {
        let mut used = HashMap::new();
        let start = Instant::now();
        let min = |m: u64| start + Duration::from_secs(m * 60);
        for n in 0..3 {
            assert!(touch_and_pick_evictions(&mut used, &url(n), min(n as u64), 3).is_empty());
        }
        // Re-using relay 0 makes relay 1 the oldest.
        touch_and_pick_evictions(&mut used, &url(0), min(10), 3);
        let evicted = touch_and_pick_evictions(&mut used, &url(3), min(20), 3);
        assert_eq!(evicted, vec![url(1)]);
        assert_eq!(used.len(), 3);
    }

    #[test]
    fn relays_in_recent_use_are_never_evicted() {
        let mut used = HashMap::new();
        let start = Instant::now();
        for n in 0..4 {
            let at = start + Duration::from_secs(n as u64);
            assert!(touch_and_pick_evictions(&mut used, &url(n), at, 3).is_empty());
        }
        assert_eq!(
            used.len(),
            4,
            "cap is exceeded rather than breaking a running fetch"
        );
    }
}
