#![allow(dead_code)]

use std::collections::{HashMap, HashSet};

use crate::moderation::mutes::MuteListState;
use crate::moderation::policy::{
    ModerationDecision, ModerationPolicy, ModerationSurface, VideoModerationInput,
};
use crate::moderation::trust::{TrustFilterConfig, TrustScore, TrustSurface, evaluate_trust};
use crate::nostr_feed::VideoItem;
use crate::video_ref::{VideoKey, merge_alias_lists};

/// Number of remaining visible items from the current index at which pagination should prefetch.
pub const LOAD_MORE_THRESHOLD: usize = 3;

/// Origin view for a discovery or shorts feed.
///
/// The source determines both trust-filter applicability and moderation surface semantics,
/// and is preserved when navigating into a short or returning to the list.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum DiscoverySource {
    Home,
    Shorts,
    Category(String),
    Tag(String),
    Playlist { address: String },
    Search { query: String },
    Subscriptions,
}

impl DiscoverySource {
    /// Maps this source to its [`TrustSurface`].
    ///
    /// `Home`, `Shorts`, `Category`, and `Tag` apply the trust filter.
    /// `Playlist`, `Search`, and `Subscriptions` are exempt.
    pub fn trust_surface(&self) -> TrustSurface {
        match self {
            Self::Home => TrustSurface::Home,
            Self::Shorts => TrustSurface::Shorts,
            Self::Category(_) => TrustSurface::Category,
            Self::Tag(_) => TrustSurface::Tag,
            Self::Playlist { .. } => TrustSurface::DirectLink,
            Self::Search { .. } => TrustSurface::Search,
            Self::Subscriptions => TrustSurface::Subscriptions,
        }
    }

    /// Maps this source to its [`ModerationSurface`].
    pub fn moderation_surface(&self) -> ModerationSurface {
        match self {
            Self::Home | Self::Shorts | Self::Category(_) | Self::Tag(_) => ModerationSurface::Feed,
            Self::Playlist { .. } => ModerationSurface::Playlist,
            Self::Search { .. } => ModerationSurface::Search,
            Self::Subscriptions => ModerationSurface::Subscriptions,
        }
    }
}

/// Returns whether keyboard shortcuts for short navigation (e.g. arrow keys)
/// should be handled. Always returns `false` while a text input is focused.
pub fn should_handle_short_nav_key(text_input_focused: bool) -> bool {
    !text_input_focused
}

/// Tracks loaded items, deduplication keys, pagination state, and scroll offset
/// for a discovery or shorts feed.
///
/// Items always retain insertion order so playlist-originated shorts keep their
/// exact playlist sequence and are never re-sorted.
#[derive(Clone, Debug)]
pub struct DiscoveryFeedState {
    pub source: DiscoverySource,
    pub items: Vec<VideoItem>,
    seen_keys: HashSet<VideoKey>,
    pub next_cursor: Option<u64>,
    pub exhausted: bool,
    pub saved_scroll_offset: f32,
}

impl DiscoveryFeedState {
    pub fn new(source: DiscoverySource) -> Self {
        Self {
            source,
            items: Vec::new(),
            seen_keys: HashSet::new(),
            next_cursor: None,
            exhausted: false,
            saved_scroll_offset: 0.0,
        }
    }

    /// Appends a page of incoming items, deduplicating by [`VideoKey`].
    ///
    /// When an incoming item collides with an already loaded item, its event ID
    /// and `alias_ids` are merged into the existing item so no duplicate entries
    /// are added while alias tracking stays intact.
    ///
    /// Returns the number of newly inserted items.
    pub fn append_page(
        &mut self,
        incoming: Vec<VideoItem>,
        next_cursor: Option<u64>,
        exhausted: bool,
    ) -> usize {
        let mut added = 0;

        for item in incoming {
            let key = item.video_ref().dedup_key();
            if self.seen_keys.contains(&key) {
                if let Some(existing) = self
                    .items
                    .iter_mut()
                    .find(|existing| existing.video_ref().dedup_key() == key)
                {
                    merge_alias_lists(
                        &existing.id,
                        &mut existing.alias_ids,
                        &item.id,
                        &item.alias_ids,
                    );
                }
                continue;
            }
            self.seen_keys.insert(key);
            self.items.push(item);
            added += 1;
        }

        self.next_cursor = next_cursor;
        self.exhausted = exhausted;
        added
    }

    /// Returns items visible under the current moderation policy, mute list,
    /// and trust filter configuration, preserving the underlying item order.
    ///
    /// Hard blocks and mutes apply on all discovery sources. Trust filtering
    /// applies only when `self.source.trust_surface()` uses the trust filter.
    pub fn visible_items(
        &self,
        policy: &ModerationPolicy,
        mutes: &MuteListState,
        trust_config: &TrustFilterConfig,
        owner_pubkey: Option<&str>,
        followed_pubkeys: &HashSet<String>,
        trust_scores: &HashMap<String, TrustScore>,
    ) -> Vec<&VideoItem> {
        let mod_surface = self.source.moderation_surface();
        let trust_surface = self.source.trust_surface();

        self.items
            .iter()
            .filter(|item| {
                let input = VideoModerationInput {
                    event_id: &item.id,
                    pubkey: &item.pubkey,
                    tags: &item.tags,
                    content_warning: item.content_warning.as_deref(),
                    alias_ids: &item.alias_ids,
                };
                if !matches!(
                    policy.evaluate_video(&input, mod_surface),
                    ModerationDecision::Allow
                ) {
                    return false;
                }

                if mutes.is_hidden_in_surface(&item.pubkey, mod_surface) {
                    return false;
                }

                let score = trust_scores.get(&item.pubkey).or_else(|| {
                    let normalized = item.pubkey.trim().to_ascii_lowercase();
                    trust_scores.get(&normalized)
                });
                evaluate_trust(
                    &item.pubkey,
                    trust_surface,
                    trust_config,
                    owner_pubkey,
                    followed_pubkeys,
                    score,
                )
                .is_pass()
            })
            .collect()
    }

    /// Computes the adjacent short index within the currently visible slice
    /// (`0..visible_len`), returning `None` when out of bounds or when there
    /// is nothing to move to.
    pub fn adjacent_short_index(
        &self,
        current_index: usize,
        delta: isize,
        visible_len: usize,
    ) -> Option<usize> {
        if visible_len == 0 || current_index >= visible_len || delta == 0 {
            return None;
        }
        let target = (current_index as isize).checked_add(delta)?;
        if target < 0 || (target as usize) >= visible_len {
            return None;
        }
        Some(target as usize)
    }

    /// Returns `true` when pagination should fetch the next page based on the
    /// viewer's current position in the visible list.
    pub fn should_load_more(&self, current_index: usize, visible_len: usize) -> bool {
        if self.exhausted {
            return false;
        }
        if visible_len == 0 {
            return true;
        }
        current_index.saturating_add(LOAD_MORE_THRESHOLD) >= visible_len
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moderation::preset::PresetStatus;
    use crate::moderation::preset::{ModerationPreset, SUPPORTED_PRESET_VERSION};
    use crate::settings::NsfwFilter;
    use crate::video_ref::KIND_ADDRESSABLE_SHORT;

    fn make_video(
        id: &str,
        pubkey: &str,
        identifier: Option<&str>,
        published_at: u64,
    ) -> VideoItem {
        VideoItem {
            id: id.to_string(),
            kind: KIND_ADDRESSABLE_SHORT,
            identifier: identifier.map(str::to_string),
            title: format!("Video {id}"),
            description: String::new(),
            pubkey: pubkey.to_string(),
            author_profile: None,
            author_name: None,
            thumbnail_url: None,
            thumbnail_fallbacks: Vec::new(),
            duration_secs: 30,
            published_at,
            video_urls: vec!["https://example.com/v.mp4".to_string()],
            variants: Vec::new(),
            text_tracks: Vec::new(),
            tags: Vec::new(),
            content_warning: None,
            alias_ids: Vec::new(),
        }
    }

    fn trusted_score(pubkey: &str) -> TrustScore {
        TrustScore {
            pubkey: pubkey.to_string(),
            personal: Some(0.8),
            global: Some(0.7),
            updated_at: 100,
            from_snapshot: false,
        }
    }

    fn untrusted_score(pubkey: &str) -> TrustScore {
        TrustScore {
            pubkey: pubkey.to_string(),
            personal: Some(0.1),
            global: Some(0.05),
            updated_at: 100,
            from_snapshot: false,
        }
    }

    fn policy_with_blocked_author(blocked_pubkey: &str) -> ModerationPolicy {
        ModerationPolicy {
            preset: Some(ModerationPreset {
                pubkey: "preset-owner".to_string(),
                version: SUPPORTED_PRESET_VERSION,
                name: "Test Preset".to_string(),
                description: None,
                default_relays: Vec::new(),
                default_blossom_proxy: None,
                blocked_pubkeys: HashSet::from([blocked_pubkey.to_string()]),
                blocked_event_ids: HashSet::new(),
                nsfw_pubkeys: HashSet::new(),
                nsfw_event_ids: HashSet::new(),
                nsfw_tags: HashSet::new(),
                created_at: 1_700_000_000,
            }),
            preset_status: PresetStatus::Loaded,
            nsfw_filter: NsfwFilter::Hide,
            age_confirmed: false,
            self_reported_illegal_pubkeys: HashSet::new(),
            revealed_video_ids: HashSet::new(),
        }
    }

    #[test]
    fn adjacent_short_navigation_skips_hidden_items_and_stops_at_bounds() {
        let mut feed = DiscoveryFeedState::new(DiscoverySource::Shorts);
        feed.append_page(
            vec![
                make_video("s1", "trusted-a", Some("d1"), 300),
                make_video("s2", "blocked", Some("d2"), 200),
                make_video("s3", "muted", Some("d3"), 150),
                make_video("s4", "untrusted", Some("d4"), 120),
                make_video("s5", "trusted-b", Some("d5"), 100),
            ],
            Some(99),
            false,
        );

        let policy = policy_with_blocked_author("blocked");
        let mut mutes = MuteListState::guest();
        mutes.mute_local("muted");
        let trust = TrustFilterConfig::default();
        let followed = HashSet::new();
        let scores = HashMap::from([
            ("trusted-a".to_string(), trusted_score("trusted-a")),
            ("untrusted".to_string(), untrusted_score("untrusted")),
            ("trusted-b".to_string(), trusted_score("trusted-b")),
        ]);

        let visible = feed.visible_items(&policy, &mutes, &trust, None, &followed, &scores);
        let ids: Vec<&str> = visible.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, vec!["s1", "s5"]);

        // Stepping forward from s1 jumps straight to s5 (hidden items are excluded).
        assert_eq!(feed.adjacent_short_index(0, 1, visible.len()), Some(1));
        assert_eq!(visible[1].id, "s5");
        // Boundaries stop cleanly.
        assert_eq!(feed.adjacent_short_index(0, -1, visible.len()), None);
        assert_eq!(feed.adjacent_short_index(1, 1, visible.len()), None);
        assert_eq!(feed.adjacent_short_index(1, -1, visible.len()), Some(0));
        assert_eq!(feed.adjacent_short_index(0, 1, 0), None);
    }

    #[test]
    fn append_page_deduplicates_overlapping_items_and_merges_aliases() {
        let mut feed = DiscoveryFeedState::new(DiscoverySource::Home);
        let added_first = feed.append_page(
            vec![
                make_video("ev-1", "alice", Some("slug-a"), 300),
                make_video("ev-2", "bob", Some("slug-b"), 200),
            ],
            Some(200),
            false,
        );
        assert_eq!(added_first, 2);
        assert_eq!(feed.next_cursor, Some(200));
        assert!(!feed.exhausted);

        let mut dup = make_video("ev-2-alt", "bob", Some("slug-b"), 200);
        dup.alias_ids.push("ev-2-older".to_string());
        let added_second = feed.append_page(
            vec![dup, make_video("ev-3", "carol", Some("slug-c"), 100)],
            Some(100),
            true,
        );
        assert_eq!(added_second, 1);
        assert_eq!(feed.items.len(), 3);
        assert_eq!(feed.items[1].id, "ev-2");
        assert_eq!(feed.items[1].alias_ids, vec!["ev-2-alt", "ev-2-older"]);
        assert_eq!(feed.next_cursor, Some(100));
        assert!(feed.exhausted);
        // Never loads more after exhausted.
        assert!(!feed.should_load_more(2, feed.items.len()));
    }

    #[test]
    fn should_load_more_triggers_near_end_until_exhausted() {
        let mut feed = DiscoveryFeedState::new(DiscoverySource::Shorts);
        assert!(feed.should_load_more(0, 0));
        assert!(!feed.should_load_more(0, 10));
        assert!(!feed.should_load_more(6, 10));
        assert!(feed.should_load_more(7, 10));
        assert!(feed.should_load_more(9, 10));

        feed.exhausted = true;
        assert!(!feed.should_load_more(9, 10));
        assert!(!feed.should_load_more(0, 0));
    }

    #[test]
    fn playlist_originated_shorts_preserve_exact_playlist_order() {
        let mut feed = DiscoveryFeedState::new(DiscoverySource::Playlist {
            address: "30005:alice:favorites".to_string(),
        });
        // Intentionally non-monotonic published_at timestamps.
        feed.append_page(
            vec![
                make_video("p-mid", "alice", Some("d-mid"), 500),
                make_video("p-oldest", "bob", Some("d-old"), 100),
                make_video("p-newest", "carol", Some("d-new"), 999),
            ],
            None,
            true,
        );

        let policy = ModerationPolicy::default();
        let mutes = MuteListState::guest();
        let trust = TrustFilterConfig::default();
        let followed = HashSet::new();
        let scores = HashMap::new();

        let visible = feed.visible_items(&policy, &mutes, &trust, None, &followed, &scores);
        let ids: Vec<&str> = visible.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, vec!["p-mid", "p-oldest", "p-newest"]);
    }

    #[test]
    fn trust_filter_applies_on_discovery_and_is_exempt_on_direct_sources() {
        let discovery_sources = [
            DiscoverySource::Home,
            DiscoverySource::Shorts,
            DiscoverySource::Category("music".to_string()),
            DiscoverySource::Tag("rust".to_string()),
        ];
        let exempt_sources = [
            DiscoverySource::Subscriptions,
            DiscoverySource::Search {
                query: "nostr".to_string(),
            },
            DiscoverySource::Playlist {
                address: "30005:alice:list".to_string(),
            },
        ];

        let policy = ModerationPolicy::default();
        let mutes = MuteListState::guest();
        let trust_on = TrustFilterConfig::default();
        let followed = HashSet::new();
        let scores = HashMap::from([("untrusted".to_string(), untrusted_score("untrusted"))]);

        for source in discovery_sources {
            assert!(
                source.trust_surface().uses_trust_filter(),
                "{source:?} should use trust filter"
            );
            let mut feed = DiscoveryFeedState::new(source.clone());
            feed.append_page(
                vec![make_video("v1", "untrusted", Some("d1"), 100)],
                None,
                true,
            );
            assert!(
                feed.visible_items(&policy, &mutes, &trust_on, None, &followed, &scores)
                    .is_empty(),
                "{source:?} should filter untrusted author"
            );
        }

        for source in exempt_sources {
            assert!(
                !source.trust_surface().uses_trust_filter(),
                "{source:?} should be exempt from trust filter"
            );
            let mut feed = DiscoveryFeedState::new(source.clone());
            feed.append_page(
                vec![make_video("v1", "untrusted", Some("d1"), 100)],
                None,
                true,
            );
            assert_eq!(
                feed.visible_items(&policy, &mutes, &trust_on, None, &followed, &scores)
                    .len(),
                1,
                "{source:?} should keep untrusted author visible"
            );
        }
    }

    #[test]
    fn disabling_trust_filter_reveals_untrusted_but_keeps_hard_blocks_hidden() {
        let mut feed = DiscoveryFeedState::new(DiscoverySource::Shorts);
        feed.append_page(
            vec![
                make_video("v-untrusted", "untrusted", Some("d1"), 200),
                make_video("v-blocked", "blocked", Some("d2"), 100),
            ],
            None,
            true,
        );

        let policy = policy_with_blocked_author("blocked");
        let mutes = MuteListState::guest();
        let followed = HashSet::new();
        let scores = HashMap::from([
            ("untrusted".to_string(), untrusted_score("untrusted")),
            ("blocked".to_string(), trusted_score("blocked")),
        ]);

        let trust_on = TrustFilterConfig::default();
        assert!(
            feed.visible_items(&policy, &mutes, &trust_on, None, &followed, &scores)
                .is_empty()
        );

        let trust_off = TrustFilterConfig {
            enabled: false,
            warning_acknowledged: true,
        };
        let visible = feed.visible_items(&policy, &mutes, &trust_off, None, &followed, &scores);
        let ids: Vec<&str> = visible.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, vec!["v-untrusted"]);
    }

    #[test]
    fn keyboard_nav_is_suppressed_when_text_input_is_focused() {
        assert!(should_handle_short_nav_key(false));
        assert!(!should_handle_short_nav_key(true));
    }
}
