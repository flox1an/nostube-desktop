#![allow(dead_code)]

//! NIP-25 reactions (kind 7) for videos across Player and Shorts.
//!
//! Mirrors the web client's reaction classification (`useEventStats.ts`) and tag
//! construction (`@nostube/core/reactions`), deduplicates relay echoes by event
//! ID, enforces author-only kind 5 deletion handling, and keeps confirmed state
//! intact when a remote signer rejects a new reaction.

use std::collections::{HashMap, HashSet};

use nostr_sdk::prelude::{Event, Filter, Kind, SingleLetterTag};
#[cfg(test)]
use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Tag, Timestamp};

use crate::nip46::{CommunityAction, SignRequest};
use crate::video_ref::VideoRef;

pub const KIND_REACTION: u16 = 7;
pub const KIND_DELETION: u16 = 5;

/// Classification of a kind 7 reaction's `content` string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReactionPolarity {
    Upvote,
    Downvote,
    Ignore,
}

/// Negative/downvote reaction contents matching `apps/web/src/hooks/useEventStats.ts`.
const NEGATIVE_REACTION_CONTENTS: &[&str] = &[
    "-",
    "\u{1F44E}",         // 👎
    "\u{1F4A9}",         // 💩
    "\u{274C}",          // ❌
    "\u{1F6AB}",         // 🚫
    "\u{1F4C9}",         // 📉
    "\u{1F92E}",         // 🤮
    "\u{1F5D1}\u{FE0F}", // 🗑️
    "\u{1F480}",         // 💀
];

/// Classifies a kind 7 reaction's `content` using the web app's polarity rules:
/// known negative tokens (`"-"`, `"👎"`, etc.) map to [`ReactionPolarity::Downvote`],
/// and everything else (`"+"`, `""`, `"👍"`, `"❤"`, `"❤️"`, `"🔥"`, positive emojis)
/// maps to [`ReactionPolarity::Upvote`].
pub fn classify_reaction_content(content: &str) -> ReactionPolarity {
    if NEGATIVE_REACTION_CONTENTS.contains(&content) {
        ReactionPolarity::Downvote
    } else {
        ReactionPolarity::Upvote
    }
}

/// Aggregated reaction counts and active-account status for one video target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReactionSummary {
    pub video_key: String,
    pub upvotes: usize,
    pub downvotes: usize,
    pub user_reaction: Option<ReactionPolarity>,
    pub user_reaction_event_id: Option<String>,
    pub confirmed_events: usize,
}

/// Unsigned kind 7 reaction draft ready to be sent to a remote signer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsignedReaction {
    pub kind: u16,
    pub content: String,
    pub tags: Vec<Vec<String>>,
}

impl UnsignedReaction {
    /// Converts this draft into a typed [`SignRequest`] bound to the given
    /// account pubkey and session generation.
    pub fn to_sign_request(&self, owner_pubkey: &str, session_generation: u64) -> SignRequest {
        SignRequest {
            action: CommunityAction::Reaction,
            expected_author_pubkey: owner_pubkey.to_string(),
            unsigned_kind: self.kind,
            unsigned_content: self.content.clone(),
            unsigned_tags: self.tags.clone(),
            session_generation,
        }
    }
}

/// Builds relay filters to fetch kind 7 reactions for a video's primary and
/// alias event IDs (`#e`), its NIP-33 address (`#a`) when addressable, and
/// kind 5 deletion events referencing reactions.
pub fn build_reaction_filters(video_ref: &VideoRef) -> Vec<Filter> {
    let mut filters = Vec::new();
    let event_ids = video_ref.all_event_ids();

    if !event_ids.is_empty() {
        filters.push(
            Filter::new()
                .kind(Kind::from(KIND_REACTION))
                .custom_tags(SingleLetterTag::from_char('e').unwrap(), event_ids),
        );
    }

    if let Some(address) = video_ref.address() {
        filters.push(
            Filter::new()
                .kind(Kind::from(KIND_REACTION))
                .custom_tag(SingleLetterTag::from_char('a').unwrap(), address),
        );
    }

    filters.push(Filter::new().kind(Kind::from(KIND_DELETION)).custom_tag(
        SingleLetterTag::from_char('k').unwrap(),
        KIND_REACTION.to_string(),
    ));

    filters
}

/// Builds an unsigned kind 7 reaction event targeting `video_ref`, matching the
/// web client's `buildReactionTags` layout (`a` when addressable, `e`, `p`, `k`).
pub fn build_reaction_event(
    video_ref: &VideoRef,
    polarity: ReactionPolarity,
) -> Result<UnsignedReaction, &'static str> {
    let content = match polarity {
        ReactionPolarity::Upvote => "+",
        ReactionPolarity::Downvote => "-",
        ReactionPolarity::Ignore => return Err("cannot build reaction for ignored polarity"),
    };

    if video_ref.event_id.trim().is_empty() {
        return Err("video event_id is required");
    }
    if video_ref.pubkey.trim().is_empty() {
        return Err("video author pubkey is required");
    }

    let mut tags = Vec::new();
    if let Some(address) = video_ref.address() {
        tags.push(vec![
            "a".to_string(),
            address,
            String::new(),
            video_ref.pubkey.clone(),
        ]);
    }
    tags.push(vec![
        "e".to_string(),
        video_ref.event_id.clone(),
        String::new(),
        video_ref.pubkey.clone(),
    ]);
    tags.push(vec!["p".to_string(), video_ref.pubkey.clone()]);
    tags.push(vec!["k".to_string(), video_ref.kind.to_string()]);

    Ok(UnsignedReaction {
        kind: KIND_REACTION,
        content: content.to_string(),
        tags,
    })
}

fn event_targets_video(event: &Event, video_ref: &VideoRef) -> bool {
    let target_address = video_ref.address();
    for tag in event.tags.iter() {
        let slice = tag.as_slice();
        if slice.len() < 2 {
            continue;
        }
        match slice[0].as_str() {
            "e" if video_ref.matches_event_id(&slice[1]) => return true,
            "a" if target_address.as_deref() == Some(slice[1].as_str()) => return true,
            _ => {}
        }
    }
    false
}

/// Aggregates reactions for `video_ref` from a slice of relay events.
///
/// - Deduplicates events by event ID (same event across multiple relays counts once).
/// - Applies kind 5 deletions only when `deletion.pubkey == reaction.pubkey`.
/// - Ignores reactions from `blocked_pubkeys` and reactions targeting unrelated events/addresses.
/// - Resolves each author's latest reaction polarity (deterministic tie-break by event ID).
/// - Populates `user_reaction` and `user_reaction_event_id` for `active_pubkey` when provided.
pub fn aggregate_reactions<'a>(
    video_ref: &VideoRef,
    events: impl IntoIterator<Item = &'a Event>,
    active_pubkey: Option<&str>,
    blocked_pubkeys: &HashSet<String>,
) -> ReactionSummary {
    let mut unique_events: HashMap<String, &Event> = HashMap::new();
    for event in events {
        unique_events
            .entry(event.id.to_hex().to_ascii_lowercase())
            .or_insert(event);
    }

    let blocked_lower: HashSet<String> = blocked_pubkeys
        .iter()
        .map(|pk| pk.to_ascii_lowercase())
        .collect();

    // Map deletion author pubkey -> set of event IDs that author asked to delete.
    let mut deletions_by_author: HashMap<String, HashSet<String>> = HashMap::new();
    for event in unique_events.values() {
        if event.kind.as_u16() != KIND_DELETION {
            continue;
        }
        let author = event.pubkey.to_hex().to_ascii_lowercase();
        let entry = deletions_by_author.entry(author).or_default();
        for tag in event.tags.iter() {
            let slice = tag.as_slice();
            if slice.len() >= 2 && slice[0] == "e" {
                entry.insert(slice[1].to_ascii_lowercase());
            }
        }
    }

    struct AuthorReaction {
        created_at: u64,
        event_id: String,
        polarity: ReactionPolarity,
    }

    let mut latest_by_author: HashMap<String, AuthorReaction> = HashMap::new();
    let mut confirmed_events = 0usize;

    for (event_id, event) in unique_events {
        if event.kind.as_u16() != KIND_REACTION {
            continue;
        }

        let author = event.pubkey.to_hex().to_ascii_lowercase();
        if blocked_lower.contains(&author) {
            continue;
        }

        if deletions_by_author
            .get(&author)
            .is_some_and(|deleted| deleted.contains(&event_id))
        {
            continue;
        }

        if !event_targets_video(event, video_ref) {
            continue;
        }

        let polarity = classify_reaction_content(&event.content);
        if polarity == ReactionPolarity::Ignore {
            continue;
        }

        confirmed_events += 1;
        let created_at = event.created_at.as_secs();

        let should_replace = match latest_by_author.get(&author) {
            None => true,
            Some(existing) => {
                (created_at, event_id.as_str()) > (existing.created_at, existing.event_id.as_str())
            }
        };
        if should_replace {
            latest_by_author.insert(
                author,
                AuthorReaction {
                    created_at,
                    event_id,
                    polarity,
                },
            );
        }
    }

    let mut upvotes = 0usize;
    let mut downvotes = 0usize;
    for entry in latest_by_author.values() {
        match entry.polarity {
            ReactionPolarity::Upvote => upvotes += 1,
            ReactionPolarity::Downvote => downvotes += 1,
            ReactionPolarity::Ignore => {}
        }
    }

    let (user_reaction, user_reaction_event_id) = active_pubkey
        .map(|pk| pk.to_ascii_lowercase())
        .and_then(|pk| latest_by_author.get(&pk))
        .map(|entry| (Some(entry.polarity), Some(entry.event_id.clone())))
        .unwrap_or((None, None));

    ReactionSummary {
        video_key: video_ref.canonical_key(),
        upvotes,
        downvotes,
        user_reaction,
        user_reaction_event_id,
        confirmed_events,
    }
}

#[derive(Debug, Clone, Default)]
struct VideoReactionBucket {
    events_by_id: HashMap<String, Event>,
    pending_polarity: Option<ReactionPolarity>,
    last_error: Option<String>,
}

/// Shared in-memory reaction store keyed by `video_ref.canonical_key()` for
/// Player and Shorts. Preserves confirmed events when a signing attempt is
/// rejected and deduplicates relay echoes on confirmation.
#[derive(Debug, Default)]
pub struct ReactionsStore {
    buckets: HashMap<String, VideoReactionBucket>,
}

impl ReactionsStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts relay-observed events (kind 7 and kind 5) for `video_ref`,
    /// deduplicating by event ID.
    pub fn ingest_events(&mut self, video_ref: &VideoRef, events: impl IntoIterator<Item = Event>) {
        let bucket = self.buckets.entry(video_ref.canonical_key()).or_default();
        for event in events {
            let id = event.id.to_hex().to_ascii_lowercase();
            bucket.events_by_id.entry(id).or_insert(event);
        }
    }

    /// Refresh confirmed reactions without losing a pending signature.
    pub fn replace_events(&mut self, video: &VideoRef, events: Vec<Event>) {
        self.buckets
            .entry(video.canonical_key())
            .or_default()
            .events_by_id
            .clear();
        self.ingest_events(video, events);
    }

    /// Marks a local reaction request as pending without modifying confirmed events.
    pub fn begin_pending(&mut self, video_ref: &VideoRef, polarity: ReactionPolarity) {
        let bucket = self.buckets.entry(video_ref.canonical_key()).or_default();
        bucket.pending_polarity = Some(polarity);
        bucket.last_error = None;
    }

    /// Records a signed/confirmed reaction event, clearing pending and error state.
    /// Subsequent relay echoes of the same event ID are deduplicated automatically.
    pub fn confirm_event(&mut self, video_ref: &VideoRef, signed_event: Event) {
        let bucket = self.buckets.entry(video_ref.canonical_key()).or_default();
        let id = signed_event.id.to_hex().to_ascii_lowercase();
        bucket.events_by_id.entry(id).or_insert(signed_event);
        bucket.pending_polarity = None;
        bucket.last_error = None;
    }

    /// Clears pending state and records an error while preserving confirmed events.
    pub fn reject_pending(&mut self, video_ref: &VideoRef, reason: impl Into<String>) {
        let bucket = self.buckets.entry(video_ref.canonical_key()).or_default();
        bucket.pending_polarity = None;
        bucket.last_error = Some(reason.into());
    }

    /// Returns the currently pending reaction polarity, if any.
    pub fn pending_polarity(&self, video_ref: &VideoRef) -> Option<ReactionPolarity> {
        self.buckets
            .get(&video_ref.canonical_key())
            .and_then(|bucket| bucket.pending_polarity)
    }

    /// Returns the last rejection/error reason for `video_ref`, if any.
    pub fn last_error(&self, video_ref: &VideoRef) -> Option<&str> {
        self.buckets
            .get(&video_ref.canonical_key())
            .and_then(|bucket| bucket.last_error.as_deref())
    }

    /// Computes the current confirmed [`ReactionSummary`] for `video_ref`.
    pub fn summary(
        &self,
        video_ref: &VideoRef,
        active_pubkey: Option<&str>,
        blocked_pubkeys: &HashSet<String>,
    ) -> ReactionSummary {
        match self.buckets.get(&video_ref.canonical_key()) {
            Some(bucket) => {
                // Borrow the stored events: this runs on every render of the player.
                aggregate_reactions(
                    video_ref,
                    bucket.events_by_id.values(),
                    active_pubkey,
                    blocked_pubkeys,
                )
            }
            None => ReactionSummary {
                video_key: video_ref.canonical_key(),
                upvotes: 0,
                downvotes: 0,
                user_reaction: None,
                user_reaction_event_id: None,
                confirmed_events: 0,
            },
        }
    }

    pub fn clear_video(&mut self, video_ref: &VideoRef) {
        self.buckets.remove(&video_ref.canonical_key());
    }

    pub fn clear(&mut self) {
        self.buckets.clear();
    }
}

/// Convenience helper for building a signed kind 7 event in unit tests or local
/// key signing flows.
#[cfg(test)]
fn sign_reaction(
    keys: &Keys,
    video_ref: &VideoRef,
    content: &str,
    created_at: u64,
    include_address: bool,
    target_event_id: Option<&str>,
) -> Event {
    let mut tags = Vec::new();
    if include_address && let Some(addr) = video_ref.address() {
        tags.push(Tag::parse(vec!["a", &addr, "", &video_ref.pubkey]).unwrap());
    }
    let e_id = target_event_id.unwrap_or(&video_ref.event_id);
    tags.push(Tag::parse(vec!["e", e_id, "", &video_ref.pubkey]).unwrap());
    tags.push(Tag::parse(vec!["p", &video_ref.pubkey]).unwrap());
    tags.push(Tag::parse(vec!["k", &video_ref.kind.to_string()]).unwrap());

    EventBuilder::new(Kind::from(KIND_REACTION), content)
        .tags(tags)
        .custom_created_at(Timestamp::from_secs(created_at))
        .finalize(keys)
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video_ref::{KIND_ADDRESSABLE_VIDEO, KIND_REGULAR_VIDEO};

    fn make_deletion(keys: &Keys, target_event_id: &str, created_at: u64) -> Event {
        EventBuilder::new(Kind::from(KIND_DELETION), "retract reaction")
            .tags(vec![
                Tag::parse(vec!["e", target_event_id]).unwrap(),
                Tag::parse(vec!["k", "7"]).unwrap(),
            ])
            .custom_created_at(Timestamp::from_secs(created_at))
            .finalize(keys)
            .unwrap()
    }

    fn addressable_video() -> VideoRef {
        VideoRef::new(
            "ev-current",
            "author-hex",
            KIND_ADDRESSABLE_VIDEO,
            Some("episode-1".to_string()),
        )
        .with_aliases(["ev-old".to_string()])
    }

    #[test]
    fn classifies_positive_and_negative_reaction_contents() {
        assert_eq!(classify_reaction_content("+"), ReactionPolarity::Upvote);
        assert_eq!(classify_reaction_content(""), ReactionPolarity::Upvote);
        assert_eq!(classify_reaction_content("👍"), ReactionPolarity::Upvote);
        assert_eq!(classify_reaction_content("❤"), ReactionPolarity::Upvote);
        assert_eq!(classify_reaction_content("❤️"), ReactionPolarity::Upvote);
        assert_eq!(classify_reaction_content("🔥"), ReactionPolarity::Upvote);

        assert_eq!(classify_reaction_content("-"), ReactionPolarity::Downvote);
        assert_eq!(classify_reaction_content("👎"), ReactionPolarity::Downvote);
        assert_eq!(classify_reaction_content("💩"), ReactionPolarity::Downvote);
        assert_eq!(classify_reaction_content("❌"), ReactionPolarity::Downvote);
        assert_eq!(classify_reaction_content("🚫"), ReactionPolarity::Downvote);
        assert_eq!(classify_reaction_content("📉"), ReactionPolarity::Downvote);
        assert_eq!(classify_reaction_content("🤮"), ReactionPolarity::Downvote);
        assert_eq!(
            classify_reaction_content("\u{1F5D1}\u{FE0F}"),
            ReactionPolarity::Downvote
        );
        assert_eq!(classify_reaction_content("💀"), ReactionPolarity::Downvote);
    }

    #[test]
    fn same_event_from_two_relays_is_counted_once() {
        let video = addressable_video();
        let alice = Keys::generate();
        let reaction = sign_reaction(&alice, &video, "🔥", 100, true, None);

        let summary = aggregate_reactions(
            &video,
            &[reaction.clone(), reaction],
            Some(&alice.public_key().to_hex()),
            &HashSet::new(),
        );

        assert_eq!(summary.upvotes, 1);
        assert_eq!(summary.downvotes, 0);
        assert_eq!(summary.confirmed_events, 1);
        assert_eq!(summary.user_reaction, Some(ReactionPolarity::Upvote));
    }

    #[test]
    fn double_click_and_own_echo_count_once_using_latest_reaction() {
        let video = addressable_video();
        let alice = Keys::generate();

        let first = sign_reaction(&alice, &video, "+", 100, true, None);
        let second = sign_reaction(&alice, &video, "👎", 200, true, None);

        let summary = aggregate_reactions(
            &video,
            &[first, second.clone(), second.clone()],
            Some(&alice.public_key().to_hex()),
            &HashSet::new(),
        );

        assert_eq!(summary.upvotes, 0);
        assert_eq!(summary.downvotes, 1);
        assert_eq!(summary.confirmed_events, 2);
        assert_eq!(summary.user_reaction, Some(ReactionPolarity::Downvote));
        assert_eq!(
            summary.user_reaction_event_id.as_deref(),
            Some(second.id.to_hex().as_str())
        );
    }

    #[test]
    fn foreign_deletion_is_ignored_while_own_deletion_applies() {
        let video = addressable_video();
        let alice = Keys::generate();
        let bob = Keys::generate();

        let alice_like = sign_reaction(&alice, &video, "+", 100, true, None);
        let foreign_delete = make_deletion(&bob, &alice_like.id.to_hex(), 110);

        let after_foreign = aggregate_reactions(
            &video,
            &[alice_like.clone(), foreign_delete],
            Some(&alice.public_key().to_hex()),
            &HashSet::new(),
        );
        assert_eq!(after_foreign.upvotes, 1);
        assert_eq!(after_foreign.user_reaction, Some(ReactionPolarity::Upvote));

        let own_delete = make_deletion(&alice, &alice_like.id.to_hex(), 120);
        let after_own = aggregate_reactions(
            &video,
            &[alice_like, own_delete],
            Some(&alice.public_key().to_hex()),
            &HashSet::new(),
        );
        assert_eq!(after_own.upvotes, 0);
        assert_eq!(after_own.downvotes, 0);
        assert_eq!(after_own.user_reaction, None);
        assert_eq!(after_own.confirmed_events, 0);
    }

    #[test]
    fn matches_old_video_alias_ids_and_ignores_unrelated_events() {
        let video = addressable_video();
        let alice = Keys::generate();
        let bob = Keys::generate();

        let old_id_like = sign_reaction(&alice, &video, "❤️", 100, false, Some("ev-old"));
        let unrelated = sign_reaction(&bob, &video, "+", 105, false, Some("ev-other-video"));

        let summary = aggregate_reactions(&video, &[old_id_like, unrelated], None, &HashSet::new());

        assert_eq!(summary.upvotes, 1);
        assert_eq!(summary.downvotes, 0);
        assert_eq!(summary.confirmed_events, 1);
        assert_eq!(summary.user_reaction, None);
    }

    #[test]
    fn active_account_sees_own_reaction_while_guest_sees_counts_only() {
        let video = VideoRef::new("ev-regular", "creator", KIND_REGULAR_VIDEO, None);
        let alice = Keys::generate();
        let bob = Keys::generate();

        let r1 = sign_reaction(&alice, &video, "+", 100, false, None);
        let r2 = sign_reaction(&bob, &video, "-", 101, false, None);

        let guest = aggregate_reactions(&video, &[r1.clone(), r2.clone()], None, &HashSet::new());
        assert_eq!(guest.upvotes, 1);
        assert_eq!(guest.downvotes, 1);
        assert_eq!(guest.user_reaction, None);
        assert_eq!(guest.user_reaction_event_id, None);

        let active = aggregate_reactions(
            &video,
            &[r1, r2],
            Some(&alice.public_key().to_hex()),
            &HashSet::new(),
        );
        assert_eq!(active.upvotes, 1);
        assert_eq!(active.downvotes, 1);
        assert_eq!(active.user_reaction, Some(ReactionPolarity::Upvote));
    }

    #[test]
    fn store_preserves_confirmed_state_on_rejection_and_dedups_echo() {
        let video = addressable_video();
        let alice = Keys::generate();
        let confirmed_like = sign_reaction(&alice, &video, "+", 100, true, None);

        let mut store = ReactionsStore::new();
        store.confirm_event(&video, confirmed_like.clone());

        let before = store.summary(&video, Some(&alice.public_key().to_hex()), &HashSet::new());
        assert_eq!(before.upvotes, 1);
        assert_eq!(before.user_reaction, Some(ReactionPolarity::Upvote));

        // Attempt a downvote that the remote signer rejects.
        store.begin_pending(&video, ReactionPolarity::Downvote);
        assert_eq!(
            store.pending_polarity(&video),
            Some(ReactionPolarity::Downvote)
        );

        store.reject_pending(&video, "user rejected");
        assert_eq!(store.pending_polarity(&video), None);
        assert_eq!(store.last_error(&video), Some("user rejected"));

        // Confirmed state must remain unchanged.
        let after_reject =
            store.summary(&video, Some(&alice.public_key().to_hex()), &HashSet::new());
        assert_eq!(after_reject, before);

        // Relay echoing the same confirmed event must not double count.
        store.ingest_events(&video, [confirmed_like]);
        let after_echo = store.summary(&video, Some(&alice.public_key().to_hex()), &HashSet::new());
        assert_eq!(after_echo, before);
    }

    #[test]
    fn builds_unsigned_reaction_and_filters() {
        let video = addressable_video();
        let draft = build_reaction_event(&video, ReactionPolarity::Upvote).unwrap();
        assert_eq!(draft.kind, KIND_REACTION);
        assert_eq!(draft.content, "+");
        assert!(draft.tags.contains(&vec![
            "a".to_string(),
            "34235:author-hex:episode-1".to_string(),
            String::new(),
            "author-hex".to_string(),
        ]));
        assert!(draft.tags.contains(&vec![
            "e".to_string(),
            "ev-current".to_string(),
            String::new(),
            "author-hex".to_string(),
        ]));
        assert!(
            draft
                .tags
                .contains(&vec!["p".to_string(), "author-hex".to_string()])
        );
        assert!(
            draft
                .tags
                .contains(&vec!["k".to_string(), "34235".to_string()])
        );

        let req = draft.to_sign_request("alice-pk", 7);
        assert_eq!(req.action, CommunityAction::Reaction);
        assert_eq!(req.expected_author_pubkey, "alice-pk");
        assert_eq!(req.session_generation, 7);

        let filters = build_reaction_filters(&video);
        assert_eq!(filters.len(), 3);
    }

    #[test]
    fn blocked_pubkeys_are_excluded_from_counts() {
        let video = addressable_video();
        let blocked = Keys::generate();
        let allowed = Keys::generate();

        let r1 = sign_reaction(&blocked, &video, "+", 100, true, None);
        let r2 = sign_reaction(&allowed, &video, "+", 101, true, None);

        let mut blocked_set = HashSet::new();
        blocked_set.insert(blocked.public_key().to_hex());

        let summary = aggregate_reactions(&video, &[r1, r2], None, &blocked_set);
        assert_eq!(summary.upvotes, 1);
        assert_eq!(summary.confirmed_events, 1);
    }
}
