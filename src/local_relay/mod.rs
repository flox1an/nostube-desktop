//! Shared, application-local store. The WebSocket transport is optional.
mod archive;
mod database;
mod reconcile;
mod socket;
mod sync;
pub(crate) use sync::interaction_filters;
mod ui;
pub use ui::LocalState;
#[cfg(test)]
mod tests;

pub use database::{RelayStats, Store};
use nostr_database::NostrDatabase;
use nostr_sdk::prelude::{Event, Filter};
pub use socket::Endpoint;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

static STORE: OnceLock<Arc<Store>> = OnceLock::new();

pub fn db_path() -> PathBuf {
    crate::community_ui::CommunityUiState::state_path().with_file_name("events.sqlite3")
}

pub fn init() -> Option<Arc<Store>> {
    if let Some(store) = STORE.get() {
        return Some(store.clone());
    }
    let path = db_path();
    match Store::open(&path) {
        Ok(store) => Some(STORE.get_or_init(|| Arc::new(store)).clone()),
        Err(error) => {
            eprintln!("[relay] local cache unavailable: {error}");
            None
        }
    }
}
pub fn store() -> Option<Arc<Store>> {
    STORE.get().cloned()
}

pub async fn stats() -> Option<RelayStats> {
    let db = store()?;
    let path = db_path();
    match db.stats(&path).await {
        Ok(stats) => Some(stats),
        Err(e) => {
            eprintln!("[relay] stats failed: {e}");
            None
        }
    }
}

pub async fn cached(filter: Filter) -> Vec<Event> {
    let Some(db) = store() else { return vec![] };
    match db.query(filter).await {
        Ok(events) => events.into_iter().collect(),
        Err(e) => {
            eprintln!("[relay] read failed: {e}");
            vec![]
        }
    }
}

pub async fn ingest<'a>(events: impl IntoIterator<Item = &'a Event>) {
    if let Some(db) = store() {
        let events = events
            .into_iter()
            .filter(|e| database::allowed(e))
            .cloned()
            .collect();
        if let Err(e) = db.insert(events).await {
            eprintln!("[relay] write failed: {e}");
        }
    }
}

pub fn videos() -> Filter {
    Filter::new().kinds([21, 22, 34235, 34236].map(nostr::prelude::Kind::from_u16))
}
pub fn audio() -> Filter {
    Filter::new().kinds([31337, 34139, 36787].map(nostr::prelude::Kind::from_u16))
}
pub fn subscription_filters(followed: &[String]) -> Vec<Filter> {
    followed
        .chunks(50)
        .filter_map(|chunk| {
            let authors: Vec<_> = chunk
                .iter()
                .filter_map(|k| nostr::prelude::PublicKey::from_hex(k).ok())
                .collect();
            (!authors.is_empty()).then(|| videos().authors(authors).limit(60))
        })
        .collect()
}
