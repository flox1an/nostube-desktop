use serde::{Deserialize, Serialize};

pub const KIND_REGULAR_VIDEO: u16 = 21;
pub const KIND_REGULAR_SHORT: u16 = 22;
pub const KIND_ADDRESSABLE_VIDEO: u16 = 34235;
pub const KIND_ADDRESSABLE_SHORT: u16 = 34236;

pub fn is_addressable_video_kind(kind: u16) -> bool {
    matches!(kind, KIND_ADDRESSABLE_VIDEO | KIND_ADDRESSABLE_SHORT)
}

#[allow(dead_code)]
pub fn is_video_kind(kind: u16) -> bool {
    matches!(
        kind,
        KIND_REGULAR_VIDEO | KIND_REGULAR_SHORT | KIND_ADDRESSABLE_VIDEO | KIND_ADDRESSABLE_SHORT
    )
}

/// Canonical deduplication key shared across relay feeds and search results.
/// Two authors sharing the same `d` tag remain distinct because `pubkey` is always included.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VideoKey {
    Addressable { pubkey: String, identifier: String },
    Event { pubkey: String, id: String },
}

/// Unified reference for a NIP-71 video across views, feeds, search hits, and interactions.
/// Preserves the exact `d` tag verbatim for addressable kinds (34235/34236) and tracks any
/// superseded or alternate event IDs in `alias_ids`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoRef {
    pub event_id: String,
    pub pubkey: String,
    pub kind: u16,
    #[serde(default)]
    pub identifier: Option<String>,
    #[serde(default)]
    pub alias_ids: Vec<String>,
}

impl VideoRef {
    pub fn new(
        event_id: impl Into<String>,
        pubkey: impl Into<String>,
        kind: u16,
        identifier: Option<String>,
    ) -> Self {
        let identifier = identifier.filter(|d| !d.is_empty());
        Self {
            event_id: event_id.into(),
            pubkey: pubkey.into(),
            kind,
            identifier,
            alias_ids: Vec::new(),
        }
    }

    pub fn with_aliases(mut self, aliases: impl IntoIterator<Item = String>) -> Self {
        for id in aliases {
            self.record_alias(&id);
        }
        self
    }

    /// NIP-01/NIP-33 addressable coordinate (`kind:pubkey:d`) for addressable kinds 34235/34236.
    /// Keeps `d` verbatim without trimming or case folding.
    pub fn address(&self) -> Option<String> {
        if !is_addressable_video_kind(self.kind) {
            return None;
        }
        let d = self.identifier.as_deref()?;
        if d.is_empty() {
            return None;
        }
        Some(format!("{}:{}:{}", self.kind, self.pubkey, d))
    }

    /// Stable identifier for storage/lookup:
    /// - addressable kinds 34235/34236 with `d`: `kind:pubkey:d`
    /// - regular kinds 21/22 (or missing `d`): `event_id`
    pub fn canonical_key(&self) -> String {
        self.address().unwrap_or_else(|| self.event_id.clone())
    }

    /// Deduplication key shared between relay events and search results.
    /// Includes `pubkey` so identical `d` tags from different authors never collide.
    pub fn dedup_key(&self) -> VideoKey {
        if let Some(d) = self.identifier.as_deref().filter(|d| !d.is_empty()) {
            VideoKey::Addressable {
                pubkey: self.pubkey.clone(),
                identifier: d.to_string(),
            }
        } else {
            VideoKey::Event {
                pubkey: self.pubkey.clone(),
                id: self.event_id.clone(),
            }
        }
    }

    /// Returns `true` when an addressable video (34235/34236) lacks its `d` identifier
    /// (for example a search result without an address) and should be fetched before acting.
    pub fn needs_resolution(&self) -> bool {
        is_addressable_video_kind(self.kind)
            && self
                .identifier
                .as_deref()
                .map(str::is_empty)
                .unwrap_or(true)
    }

    /// Records a prior or alternate event ID for the same video.
    pub fn record_alias(&mut self, id: &str) {
        let trimmed = id.trim();
        if trimmed.is_empty() || trimmed == self.event_id {
            return;
        }
        if !self.alias_ids.iter().any(|existing| existing == trimmed) {
            self.alias_ids.push(trimmed.to_string());
        }
    }

    /// Merges event IDs (and missing `d` when available) from an older/alternate reference.
    #[cfg(test)]
    pub fn merge_from(&mut self, other: &VideoRef) {
        if self.identifier.is_none()
            && let Some(d) = &other.identifier
            && !d.is_empty()
        {
            self.identifier = Some(d.clone());
        }
        self.record_alias(&other.event_id);
        for id in &other.alias_ids {
            self.record_alias(id);
        }
    }

    /// Returns the primary event ID followed by all unique alias IDs.
    pub fn all_event_ids(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(1 + self.alias_ids.len());
        if !self.event_id.is_empty() {
            out.push(self.event_id.clone());
        }
        for id in &self.alias_ids {
            if !id.is_empty() && !out.iter().any(|existing| existing == id) {
                out.push(id.clone());
            }
        }
        out
    }

    pub fn matches_event_id(&self, event_id: &str) -> bool {
        self.event_id == event_id || self.alias_ids.iter().any(|id| id == event_id)
    }

    /// Returns `true` if both references describe the same video:
    /// - same author and same non-empty `d` tag, OR
    /// - overlapping event ID / alias IDs (handles search hits missing `d`).
    #[cfg(test)]
    pub fn same_video(&self, other: &VideoRef) -> bool {
        if let (Some(a), Some(b)) = (
            self.identifier.as_deref().filter(|d| !d.is_empty()),
            other.identifier.as_deref().filter(|d| !d.is_empty()),
        ) && self.pubkey == other.pubkey
            && a == b
        {
            return true;
        }
        self.all_event_ids()
            .iter()
            .any(|id| other.matches_event_id(id))
    }

    #[allow(dead_code)]
    pub fn is_addressable(&self) -> bool {
        is_addressable_video_kind(self.kind)
    }
}

/// Keeps the existing `alias_ids` list consistent when a winning candidate replaces an existing item.
pub fn merge_alias_lists(
    winner_id: &str,
    winner_aliases: &mut Vec<String>,
    other_id: &str,
    other_aliases: &[String],
) {
    let mut push = |id: &str| {
        let trimmed = id.trim();
        if trimmed.is_empty() || trimmed == winner_id {
            return;
        }
        if !winner_aliases.iter().any(|existing| existing == trimmed) {
            winner_aliases.push(trimmed.to_string());
        }
    };
    push(other_id);
    for id in other_aliases {
        push(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regular_videos_keep_event_id_as_canonical_key() {
        let v21 = VideoRef::new("ev21", "alice", KIND_REGULAR_VIDEO, None);
        let v22 = VideoRef::new("ev22", "alice", KIND_REGULAR_SHORT, None);

        assert_eq!(v21.address(), None);
        assert_eq!(v21.canonical_key(), "ev21");
        assert_eq!(
            v21.dedup_key(),
            VideoKey::Event {
                pubkey: "alice".to_string(),
                id: "ev21".to_string()
            }
        );
        assert!(!v21.needs_resolution());

        assert_eq!(v22.address(), None);
        assert_eq!(v22.canonical_key(), "ev22");
        assert!(!v22.needs_resolution());
    }

    #[test]
    fn addressable_videos_use_verbatim_d_tag_and_separate_authors() {
        let alice = VideoRef::new(
            "ev-a1",
            "alice",
            KIND_ADDRESSABLE_VIDEO,
            Some("  Demo-Slug  ".to_string()),
        );
        let bob = VideoRef::new(
            "ev-b1",
            "bob",
            KIND_ADDRESSABLE_VIDEO,
            Some("  Demo-Slug  ".to_string()),
        );
        let short = VideoRef::new(
            "ev-s1",
            "alice",
            KIND_ADDRESSABLE_SHORT,
            Some("Short-Slug".to_string()),
        );

        assert_eq!(
            alice.address().as_deref(),
            Some("34235:alice:  Demo-Slug  ")
        );
        assert_eq!(alice.canonical_key(), "34235:alice:  Demo-Slug  ");
        assert_eq!(short.address().as_deref(), Some("34236:alice:Short-Slug"));
        assert_ne!(alice.dedup_key(), bob.dedup_key());
        assert!(!alice.same_video(&bob));
    }

    #[test]
    fn search_hit_without_address_flags_resolution_and_matches_by_id() {
        let search_hit = VideoRef::new("ev-old", "alice", KIND_ADDRESSABLE_VIDEO, None);
        assert!(search_hit.needs_resolution());
        assert_eq!(search_hit.address(), None);
        assert_eq!(search_hit.canonical_key(), "ev-old");

        let mut newer = VideoRef::new(
            "ev-new",
            "alice",
            KIND_ADDRESSABLE_VIDEO,
            Some("episode-1".to_string()),
        );
        newer.merge_from(&search_hit);

        assert!(!newer.needs_resolution());
        assert!(newer.same_video(&search_hit));
        assert!(newer.matches_event_id("ev-old"));
        assert_eq!(newer.all_event_ids(), vec!["ev-new", "ev-old"]);
    }

    #[test]
    fn alias_deduplication_ignores_empty_and_primary_id() {
        let mut r = VideoRef::new(
            "ev-current",
            "alice",
            KIND_ADDRESSABLE_VIDEO,
            Some("ep-2".to_string()),
        );
        r.record_alias("");
        r.record_alias("  ");
        r.record_alias("ev-current");
        r.record_alias("ev-v1");
        r.record_alias("ev-v1");
        r.record_alias("ev-v2");

        assert_eq!(r.alias_ids, vec!["ev-v1", "ev-v2"]);
        assert_eq!(r.all_event_ids(), vec!["ev-current", "ev-v1", "ev-v2"]);
    }

    #[test]
    fn same_video_matches_regular_and_addressable_with_same_author_and_d() {
        let legacy = VideoRef::new(
            "ev-legacy",
            "alice",
            KIND_REGULAR_VIDEO,
            Some("shared-d".to_string()),
        );
        let addr = VideoRef::new(
            "ev-addr",
            "alice",
            KIND_ADDRESSABLE_VIDEO,
            Some("shared-d".to_string()),
        );
        assert_eq!(legacy.dedup_key(), addr.dedup_key());
        assert!(legacy.same_video(&addr));
    }
}
