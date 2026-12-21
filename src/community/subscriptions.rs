#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::community::session::{QueryTicket, RelayTarget, SessionState, normalize_relay_url};
use crate::moderation::policy::{
    ModerationDecision, ModerationPolicy, ModerationSurface, VideoModerationInput,
};
use crate::nostr_feed::VideoItem;
use crate::video_ref::{VideoKey, merge_alias_lists};

/// A relay URL paired with the followed authors that should be queried on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayAuthorGroup {
    pub relay_url: String,
    pub authors: Vec<String>,
}

/// Per-relay pagination cursor for the shared subscriptions timeline.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RelayCursor {
    pub relay_url: String,
    pub until: Option<u64>,
    pub exhausted: bool,
    pub last_error: Option<String>,
}

/// Result of fetching a single page from one relay in the subscriptions timeline.
#[derive(Clone, Debug)]
pub struct SubscriptionsPageResult {
    pub relay_url: String,
    pub items: Vec<VideoItem>,
    pub next_until: Option<u64>,
    pub exhausted: bool,
    pub error: Option<String>,
}

/// State for the combined subscriptions feed (videos and shorts merged across relays).
#[derive(Clone, Debug, Default)]
pub struct SubscriptionsFeedState {
    pub items: Arc<Vec<VideoItem>>,
    pub cursors: HashMap<String, RelayCursor>,
    pub saved_scroll_offset: f32,
    pub has_partial_errors: bool,
    pub error_relays: Vec<(String, String)>,
}

/// Groups followed authors by their NIP-65 outbox relays (`write == true`, which also includes
/// unmarked `r` tags parsed by `parse_nip65_relay_targets`).
///
/// - Authors without any usable outbox relay are assigned to `fallback_read_relays`.
/// - Configured `fallback_read_relays` are ensured to appear as backup coverage when authors exist.
/// - Relay URLs are normalized and both relay URLs and author pubkeys are deduplicated while
///   preserving deterministic insertion order.
pub fn group_authors_by_outbox(
    followed_pubkeys: &[String],
    author_relays: &HashMap<String, Vec<RelayTarget>>,
    fallback_read_relays: &[String],
) -> Vec<RelayAuthorGroup> {
    let mut normalized_authors: Vec<String> = Vec::new();
    let mut author_seen: HashSet<String> = HashSet::new();
    let mut raw_key_by_author: HashMap<String, &str> = HashMap::new();

    for raw in followed_pubkeys {
        let normalized = raw.trim().to_ascii_lowercase();
        if normalized.is_empty() {
            continue;
        }
        if author_seen.insert(normalized.clone()) {
            raw_key_by_author.insert(normalized.clone(), raw.as_str());
            normalized_authors.push(normalized);
        }
    }

    if normalized_authors.is_empty() {
        return Vec::new();
    }

    let mut fallback_relays: Vec<String> = Vec::new();
    let mut fallback_seen: HashSet<String> = HashSet::new();
    for raw in fallback_read_relays {
        let Some(url) = normalize_relay_url(raw) else {
            continue;
        };
        if fallback_seen.insert(url.clone()) {
            fallback_relays.push(url);
        }
    }

    let mut relay_order: Vec<String> = Vec::new();
    let mut relay_authors: HashMap<String, Vec<String>> = HashMap::new();
    let mut relay_author_seen: HashMap<String, HashSet<String>> = HashMap::new();

    let mut push_author = |relay_url: &str, author: &str| {
        let seen = relay_author_seen
            .entry(relay_url.to_string())
            .or_insert_with(|| {
                relay_order.push(relay_url.to_string());
                HashSet::new()
            });
        if seen.insert(author.to_string()) {
            relay_authors
                .entry(relay_url.to_string())
                .or_default()
                .push(author.to_string());
        }
    };

    for author in &normalized_authors {
        let targets = raw_key_by_author
            .get(author)
            .and_then(|raw| author_relays.get(*raw))
            .or_else(|| author_relays.get(author));

        let mut outbox_relays: Vec<String> = Vec::new();
        let mut outbox_seen: HashSet<String> = HashSet::new();

        if let Some(targets) = targets {
            for target in targets {
                if !target.write {
                    continue;
                }
                let Some(url) = normalize_relay_url(&target.url) else {
                    continue;
                };
                if outbox_seen.insert(url.clone()) {
                    outbox_relays.push(url);
                }
            }
        }

        if outbox_relays.is_empty() {
            for fallback in &fallback_relays {
                push_author(fallback, author);
            }
        } else {
            for outbox in &outbox_relays {
                push_author(outbox, author);
            }
        }
    }

    // Ensure configured fallback read relays are present as backup coverage even when every
    // followed author already declares an outbox relay.
    drop(push_author);
    let missing_fallbacks: Vec<&String> = fallback_relays
        .iter()
        .filter(|fallback| !relay_authors.contains_key(*fallback))
        .collect();
    for fallback in missing_fallbacks {
        relay_order.push(fallback.clone());
        relay_authors.insert(fallback.clone(), normalized_authors.clone());
    }

    relay_order
        .into_iter()
        .map(|relay_url| RelayAuthorGroup {
            authors: relay_authors.remove(&relay_url).unwrap_or_default(),
            relay_url,
        })
        .collect()
}

impl SubscriptionsFeedState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Merges a single relay page into the subscriptions timeline.
    ///
    /// - Videos and shorts are merged together sorted descending by `(published_at, id)`.
    /// - Duplicate videos across relays are merged by `VideoKey` while keeping `alias_ids`.
    /// - `ModerationPolicy::evaluate_video(..., ModerationSurface::Subscriptions)` is applied;
    ///   no trust filter is applied on subscriptions.
    /// - `Block` and `Hide` items are dropped; `Allow` and `Warn` items are retained with
    ///   `content_warning` intact for the UI.
    /// - Partial relay failures preserve items from healthy relays and record `(relay_url, err)`.
    pub fn merge_page(&mut self, page: SubscriptionsPageResult, policy: &ModerationPolicy) {
        let relay_url = normalize_relay_url(&page.relay_url)
            .unwrap_or_else(|| page.relay_url.trim().to_string());

        let cursor = self
            .cursors
            .entry(relay_url.clone())
            .or_insert_with(|| RelayCursor {
                relay_url: relay_url.clone(),
                until: None,
                exhausted: false,
                last_error: None,
            });

        if let Some(err) = page.error {
            cursor.last_error = Some(err.clone());
            if let Some(existing) = self.error_relays.iter_mut().find(|(r, _)| r == &relay_url) {
                existing.1 = err;
            } else {
                self.error_relays.push((relay_url.clone(), err));
            }
        } else {
            cursor.last_error = None;
            cursor.until = page.next_until.or(cursor.until);
            cursor.exhausted = page.exhausted;
            self.error_relays.retain(|(r, _)| r != &relay_url);
        }
        self.has_partial_errors = !self.error_relays.is_empty();

        let mut index_by_key: HashMap<VideoKey, usize> = HashMap::new();
        let mut merged: Vec<VideoItem> = Vec::with_capacity(self.items.len() + page.items.len());

        let previous = Arc::unwrap_or_clone(std::mem::take(&mut self.items));
        for item in previous.into_iter().chain(page.items) {
            let key = item.video_ref().dedup_key();
            if let Some(&idx) = index_by_key.get(&key) {
                merge_duplicate_item(&mut merged[idx], item);
            } else {
                let idx = merged.len();
                index_by_key.insert(key, idx);
                merged.push(item);
            }
        }

        merged.retain(|item| {
            let input = VideoModerationInput {
                event_id: &item.id,
                pubkey: &item.pubkey,
                tags: &item.tags,
                content_warning: item.content_warning.as_deref(),
                alias_ids: &item.alias_ids,
            };
            matches!(
                policy.evaluate_video(&input, ModerationSurface::Subscriptions),
                ModerationDecision::Allow | ModerationDecision::Warn { .. }
            )
        });

        merged.sort_by(|a, b| {
            b.published_at
                .cmp(&a.published_at)
                .then_with(|| b.id.cmp(&a.id))
        });

        self.items = Arc::new(merged);
    }

    /// Applies a page result only if `ticket` still matches the active session state.
    /// Returns `false` and drops the page if the user logged out or switched accounts.
    pub fn apply_if_current(
        &mut self,
        state: &SessionState,
        ticket: &QueryTicket,
        page: SubscriptionsPageResult,
        policy: &ModerationPolicy,
    ) -> bool {
        if !state.is_current(ticket) {
            return false;
        }
        self.merge_page(page, policy);
        true
    }

    pub fn save_scroll_offset(&mut self, offset: f32) {
        self.saved_scroll_offset = if offset.is_finite() {
            offset.max(0.0)
        } else {
            0.0
        };
    }

    pub fn scroll_offset(&self) -> f32 {
        self.saved_scroll_offset
    }
}

fn merge_duplicate_item(existing: &mut VideoItem, candidate: VideoItem) {
    let candidate_wins = (candidate.published_at, candidate.id.as_str())
        > (existing.published_at, existing.id.as_str());

    if candidate_wins {
        let mut winner = candidate;
        merge_alias_lists(
            &winner.id,
            &mut winner.alias_ids,
            &existing.id,
            &existing.alias_ids,
        );
        if winner.content_warning.is_none() {
            winner.content_warning = existing.content_warning.clone();
        }
        if winner.author_name.is_none() {
            winner.author_name = existing.author_name.clone();
        }
        if winner.thumbnail_url.is_none() {
            winner.thumbnail_url = existing.thumbnail_url.clone();
            winner.thumbnail_fallbacks = existing.thumbnail_fallbacks.clone();
        }
        *existing = winner;
    } else {
        merge_alias_lists(
            &existing.id,
            &mut existing.alias_ids,
            &candidate.id,
            &candidate.alias_ids,
        );
        if existing.content_warning.is_none() {
            existing.content_warning = candidate.content_warning;
        }
        if existing.author_name.is_none() {
            existing.author_name = candidate.author_name;
        }
        if existing.thumbnail_url.is_none() {
            existing.thumbnail_url = candidate.thumbnail_url;
            existing.thumbnail_fallbacks = candidate.thumbnail_fallbacks;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moderation::preset::{ModerationPreset, PresetStatus, SUPPORTED_PRESET_VERSION};
    use crate::settings::NsfwFilter;
    use crate::video_ref::{KIND_ADDRESSABLE_SHORT, KIND_ADDRESSABLE_VIDEO, KIND_REGULAR_VIDEO};

    fn make_video(
        id: &str,
        kind: u16,
        identifier: Option<&str>,
        pubkey: &str,
        published_at: u64,
    ) -> VideoItem {
        VideoItem {
            id: id.to_string(),
            kind,
            identifier: identifier.map(str::to_string),
            title: format!("Title {id}"),
            description: String::new(),
            pubkey: pubkey.to_string(),
            author_profile: None,
            author_name: None,
            thumbnail_url: None,
            thumbnail_fallbacks: Vec::new(),
            duration_secs: 120,
            published_at,
            video_urls: vec![format!("https://cdn.example/{id}.mp4")],
            variants: Vec::new(),
            text_tracks: Vec::new(),
            tags: Vec::new(),
            content_warning: None,
            alias_ids: Vec::new(),
        }
    }

    fn relay_target(url: &str, read: bool, write: bool) -> RelayTarget {
        RelayTarget {
            url: url.to_string(),
            read,
            write,
        }
    }

    #[test]
    fn groups_two_channels_sharing_outbox_relay_and_deduplicates() {
        let followed = vec!["alice".to_string(), "bob".to_string(), "ALICE".to_string()];
        let mut author_relays = HashMap::new();
        author_relays.insert(
            "alice".to_string(),
            vec![
                relay_target("wss://Shared.Example/", false, true),
                relay_target("wss://shared.example", true, true),
                relay_target("wss://read-only.example", true, false),
            ],
        );
        author_relays.insert(
            "bob".to_string(),
            vec![relay_target("wss://shared.example/", true, true)],
        );
        let fallback = vec![
            "wss://fallback.example/".to_string(),
            "wss://FALLBACK.EXAMPLE".to_string(),
        ];

        let groups = group_authors_by_outbox(&followed, &author_relays, &fallback);

        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].relay_url, "wss://shared.example");
        assert_eq!(groups[0].authors, vec!["alice", "bob"]);
        // Fallback relay is included as backup coverage.
        assert_eq!(groups[1].relay_url, "wss://fallback.example");
        assert_eq!(groups[1].authors, vec!["alice", "bob"]);
    }

    #[test]
    fn author_without_outbox_falls_back_to_configured_read_relays() {
        let followed = vec![
            "alice".to_string(),
            "bob".to_string(),
            "no-outbox".to_string(),
        ];
        let mut author_relays = HashMap::new();
        author_relays.insert(
            "alice".to_string(),
            vec![relay_target("wss://outbox.example", false, true)],
        );
        author_relays.insert(
            "bob".to_string(),
            vec![relay_target("wss://outbox.example", true, true)],
        );
        author_relays.insert(
            "no-outbox".to_string(),
            vec![relay_target("wss://only-read.example", true, false)],
        );
        let fallback = vec!["wss://reader.example".to_string()];

        let groups = group_authors_by_outbox(&followed, &author_relays, &fallback);

        assert_eq!(
            groups,
            vec![
                RelayAuthorGroup {
                    relay_url: "wss://outbox.example".to_string(),
                    authors: vec!["alice".to_string(), "bob".to_string()],
                },
                RelayAuthorGroup {
                    relay_url: "wss://reader.example".to_string(),
                    authors: vec!["no-outbox".to_string()],
                },
            ]
        );
    }

    #[test]
    fn merges_duplicate_video_across_two_relays_with_alias_tracking() {
        let mut state = SubscriptionsFeedState::new();
        let policy = ModerationPolicy::default();

        let older = make_video(
            "ev-old",
            KIND_ADDRESSABLE_VIDEO,
            Some("ep-1"),
            "alice",
            1_000,
        );
        let newer = make_video(
            "ev-new",
            KIND_ADDRESSABLE_VIDEO,
            Some("ep-1"),
            "alice",
            2_000,
        );
        let short = make_video(
            "ev-short",
            KIND_ADDRESSABLE_SHORT,
            Some("short-1"),
            "bob",
            1_500,
        );

        state.merge_page(
            SubscriptionsPageResult {
                relay_url: "wss://r1.example/".to_string(),
                items: vec![older, short],
                next_until: Some(999),
                exhausted: false,
                error: None,
            },
            &policy,
        );
        let playing = state.items.clone();
        assert!(Arc::ptr_eq(&playing, &state.items));
        state.merge_page(
            SubscriptionsPageResult {
                relay_url: "wss://r2.example".to_string(),
                items: vec![newer],
                next_until: Some(1_999),
                exhausted: false,
                error: None,
            },
            &policy,
        );

        // The active queue must not change when a newer relay page arrives.
        assert_eq!(playing[1].id, "ev-old");
        assert_eq!(state.items.len(), 2);
        assert_eq!(state.items[0].id, "ev-new");
        assert_eq!(state.items[0].alias_ids, vec!["ev-old"]);
        assert_eq!(state.items[1].id, "ev-short");
    }

    #[test]
    fn two_pages_advance_per_relay_cursor_cleanly() {
        let mut state = SubscriptionsFeedState::new();
        let policy = ModerationPolicy::default();

        state.merge_page(
            SubscriptionsPageResult {
                relay_url: "wss://r1.example/".to_string(),
                items: vec![make_video("v3", KIND_REGULAR_VIDEO, None, "alice", 300)],
                next_until: Some(299),
                exhausted: false,
                error: None,
            },
            &policy,
        );
        state.merge_page(
            SubscriptionsPageResult {
                relay_url: "wss://r2.example".to_string(),
                items: vec![make_video("v2", KIND_REGULAR_VIDEO, None, "bob", 200)],
                next_until: Some(199),
                exhausted: false,
                error: None,
            },
            &policy,
        );

        assert_eq!(state.cursors["wss://r1.example"].until, Some(299));
        assert!(!state.cursors["wss://r1.example"].exhausted);
        assert_eq!(state.cursors["wss://r2.example"].until, Some(199));

        state.merge_page(
            SubscriptionsPageResult {
                relay_url: "wss://r1.example".to_string(),
                items: vec![make_video("v1", KIND_REGULAR_VIDEO, None, "alice", 100)],
                next_until: Some(99),
                exhausted: true,
                error: None,
            },
            &policy,
        );

        assert_eq!(state.cursors["wss://r1.example"].until, Some(99));
        assert!(state.cursors["wss://r1.example"].exhausted);
        assert_eq!(state.cursors["wss://r2.example"].until, Some(199));
        assert!(!state.cursors["wss://r2.example"].exhausted);

        let ids: Vec<&str> = state.items.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, vec!["v3", "v2", "v1"]);
    }

    #[test]
    fn single_relay_failure_leaves_healthy_relay_items_intact() {
        let mut state = SubscriptionsFeedState::new();
        let policy = ModerationPolicy::default();

        state.merge_page(
            SubscriptionsPageResult {
                relay_url: "wss://healthy.example".to_string(),
                items: vec![make_video("ok-1", KIND_REGULAR_VIDEO, None, "alice", 500)],
                next_until: Some(499),
                exhausted: false,
                error: None,
            },
            &policy,
        );
        state.merge_page(
            SubscriptionsPageResult {
                relay_url: "wss://broken.example/".to_string(),
                items: Vec::new(),
                next_until: None,
                exhausted: false,
                error: Some("connection timeout".to_string()),
            },
            &policy,
        );

        assert!(state.has_partial_errors);
        assert_eq!(
            state.error_relays,
            vec![(
                "wss://broken.example".to_string(),
                "connection timeout".to_string()
            )]
        );
        assert_eq!(
            state.cursors["wss://broken.example"].last_error.as_deref(),
            Some("connection timeout")
        );
        assert_eq!(state.items.len(), 1);
        assert_eq!(state.items[0].id, "ok-1");
    }

    #[test]
    fn moderation_blocks_and_hides_apply_while_warn_is_kept_without_trust_filter() {
        let preset = ModerationPreset {
            pubkey: "preset-owner".to_string(),
            version: SUPPORTED_PRESET_VERSION,
            name: "Test Preset".to_string(),
            description: None,
            default_relays: Vec::new(),
            default_blossom_proxy: None,
            blocked_pubkeys: HashSet::from(["blocked-author".to_string()]),
            blocked_event_ids: HashSet::new(),
            nsfw_pubkeys: HashSet::new(),
            nsfw_event_ids: HashSet::new(),
            nsfw_tags: HashSet::new(),
            created_at: 1_700_000_000,
        };

        let hide_policy = ModerationPolicy {
            preset: Some(preset.clone()),
            preset_status: PresetStatus::Loaded,
            nsfw_filter: NsfwFilter::Hide,
            age_confirmed: false,
            self_reported_illegal_pubkeys: HashSet::new(),
            revealed_video_ids: HashSet::new(),
        };

        let warn_policy = ModerationPolicy {
            preset: Some(preset),
            preset_status: PresetStatus::Loaded,
            nsfw_filter: NsfwFilter::Warning,
            age_confirmed: true,
            self_reported_illegal_pubkeys: HashSet::new(),
            revealed_video_ids: HashSet::new(),
        };

        let untrusted_ok = make_video("ok", KIND_REGULAR_VIDEO, None, "new-untrusted-author", 300);
        let blocked = make_video("blk", KIND_REGULAR_VIDEO, None, "blocked-author", 200);
        let mut nsfw = make_video("cw", KIND_REGULAR_VIDEO, None, "alice", 100);
        nsfw.content_warning = Some("sensitive".to_string());

        let mut hide_state = SubscriptionsFeedState::new();
        hide_state.merge_page(
            SubscriptionsPageResult {
                relay_url: "wss://r1.example".to_string(),
                items: vec![untrusted_ok.clone(), blocked.clone(), nsfw.clone()],
                next_until: None,
                exhausted: true,
                error: None,
            },
            &hide_policy,
        );
        let hide_ids: Vec<&str> = hide_state.items.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(hide_ids, vec!["ok"]);

        let mut warn_state = SubscriptionsFeedState::new();
        warn_state.merge_page(
            SubscriptionsPageResult {
                relay_url: "wss://r1.example".to_string(),
                items: vec![untrusted_ok, blocked, nsfw],
                next_until: None,
                exhausted: true,
                error: None,
            },
            &warn_policy,
        );
        let warn_ids: Vec<&str> = warn_state.items.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(warn_ids, vec!["ok", "cw"]);
        assert_eq!(
            warn_state.items[1].content_warning.as_deref(),
            Some("sensitive")
        );
    }

    #[test]
    fn late_page_after_logout_is_dropped_by_apply_if_current() {
        let mut session = SessionState::guest();
        let ticket = session.activate_account("alice");
        let mut feed = SubscriptionsFeedState::new();
        let policy = ModerationPolicy::default();

        session.logout();

        let applied = feed.apply_if_current(
            &session,
            &ticket,
            SubscriptionsPageResult {
                relay_url: "wss://r1.example".to_string(),
                items: vec![make_video("stale", KIND_REGULAR_VIDEO, None, "bob", 100)],
                next_until: Some(99),
                exhausted: false,
                error: None,
            },
            &policy,
        );

        assert!(!applied);
        assert!(feed.items.is_empty());
        assert!(feed.cursors.is_empty());
    }

    #[test]
    fn preserves_scroll_offset() {
        let mut state = SubscriptionsFeedState::new();
        assert_eq!(state.scroll_offset(), 0.0);

        state.save_scroll_offset(420.5);
        assert_eq!(state.scroll_offset(), 420.5);

        state.save_scroll_offset(-10.0);
        assert_eq!(state.scroll_offset(), 0.0);
    }
}
