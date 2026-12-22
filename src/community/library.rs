#![allow(dead_code)]

//! Unified Library view model (NAT-022): local watch history + continue watching,
//! positive own reactions (kind 7), and own playlists (kind 30005).
//!
//! - Guest mode (`owner_pubkey == None`) exposes only local history and empty
//!   account collections (likes, playlists).
//! - Switching accounts recomputes the snapshot strictly for the new `owner_pubkey`
//!   so no likes or playlists from the previous account can leak.
//! - Kind 5 deletions are honored only when authored by `owner_pubkey`.
//! - Playlist `e` / `a` item order is preserved and unresolvable entries are
//!   counted without blocking playback of the remaining resolved videos.

use std::collections::{HashMap, HashSet};

use nostr_sdk::prelude::Event;

use crate::community::reactions::{
    KIND_DELETION, KIND_REACTION, ReactionPolarity, classify_reaction_content,
};
use crate::nostr_feed::VideoItem;
use crate::watch_history::{WatchEntry, WatchHistory};

pub const KIND_PLAYLIST: u16 = 30005;

/// A resolved kind 30005 playlist ready for display and queue playback.
#[derive(Clone, Debug)]
pub struct LibraryPlaylistItem {
    pub address: String,
    pub title: String,
    pub description: String,
    pub image: Option<String>,
    pub item_refs: Vec<String>,
    pub resolved_videos: Vec<VideoItem>,
    pub unresolved_count: usize,
}

/// Snapshot of the Library screen for either a signed-in account or a Guest.
#[derive(Clone, Debug)]
pub struct LibrarySnapshot {
    pub owner_pubkey: Option<String>,
    pub continue_watching: Vec<WatchEntry>,
    pub recent_history: Vec<WatchEntry>,
    pub liked_video_keys: Vec<String>,
    pub playlists: Vec<LibraryPlaylistItem>,
}

/// Builds the deduplicated list of video keys liked by `owner_pubkey`, ordered
/// from most recent positive reaction to oldest.
///
/// - Only considers kind 7 events where `reaction.pubkey == owner_pubkey`.
/// - Honors kind 5 deletions only when `deletion.pubkey == owner_pubkey`.
/// - Resolves each target key's latest reaction via [`classify_reaction_content`]
///   and keeps only [`ReactionPolarity::Upvote`] (excluding downvotes).
pub fn build_liked_video_keys(
    owner_pubkey: &str,
    reaction_events: &[Event],
    deletion_events: &[Event],
) -> Vec<String> {
    let owner_lower = owner_pubkey.trim().to_ascii_lowercase();
    if owner_lower.is_empty() {
        return Vec::new();
    }

    let (deleted_ids, _) = collect_owner_deletions(&owner_lower, deletion_events);

    let mut unique_reactions: HashMap<String, &Event> = HashMap::new();
    for event in reaction_events {
        if event.kind.as_u16() != KIND_REACTION {
            continue;
        }
        if event.pubkey.to_hex().to_ascii_lowercase() != owner_lower {
            continue;
        }
        let id = event.id.to_hex().to_ascii_lowercase();
        if deleted_ids.contains(&id) {
            continue;
        }
        unique_reactions.entry(id).or_insert(event);
    }

    struct LatestReaction {
        created_at: u64,
        event_id: String,
        polarity: ReactionPolarity,
    }

    let mut latest_by_target: HashMap<String, LatestReaction> = HashMap::new();
    for (event_id, event) in unique_reactions {
        let Some(target_key) = extract_reaction_target_key(event) else {
            continue;
        };
        let polarity = classify_reaction_content(&event.content);
        let created_at = event.created_at.as_secs();

        let should_replace = match latest_by_target.get(&target_key) {
            None => true,
            Some(existing) => {
                (created_at, event_id.as_str()) > (existing.created_at, existing.event_id.as_str())
            }
        };
        if should_replace {
            latest_by_target.insert(
                target_key,
                LatestReaction {
                    created_at,
                    event_id,
                    polarity,
                },
            );
        }
    }

    let mut liked: Vec<(u64, String, String)> = latest_by_target
        .into_iter()
        .filter_map(|(target_key, entry)| {
            (entry.polarity == ReactionPolarity::Upvote).then_some((
                entry.created_at,
                entry.event_id,
                target_key,
            ))
        })
        .collect();

    liked.sort_by(|a, b| (b.0, b.1.as_str()).cmp(&(a.0, a.1.as_str())));
    liked.into_iter().map(|(_, _, key)| key).collect()
}

/// Resolves playlist `e` / `a` references against `videos_by_key`, preserving
/// exact reference order.
///
/// Matches canonical keys, direct event IDs, NIP-33 addresses, and `alias_ids`
/// so replaced videos remain playable. A video referenced twice stays only at its first
/// place, because queues find their position by video id. Missing references increment
/// `unresolved_count` without blocking the rest of the queue.
pub fn resolve_playlist_items(
    ordered_refs: &[String],
    videos_by_key: &HashMap<String, VideoItem>,
) -> (Vec<VideoItem>, usize) {
    let mut resolved = Vec::with_capacity(ordered_refs.len());
    let mut unresolved_count = 0usize;
    let mut seen = HashSet::new();
    // Secondary lookup (event id, alias, canonical key, address -> video), built once on
    // the first miss instead of scanning every known video for every reference.
    let mut secondary: Option<HashMap<String, &VideoItem>> = None;

    for raw_ref in ordered_refs {
        let target = raw_ref.trim();
        if target.is_empty() {
            unresolved_count += 1;
            continue;
        }

        let found = videos_by_key.get(target).or_else(|| {
            secondary
                .get_or_insert_with(|| secondary_video_index(videos_by_key))
                .get(target)
                .copied()
        });

        match found {
            Some(video) => {
                if seen.insert(video.id.as_str()) {
                    resolved.push(video.clone());
                }
            }
            None => unresolved_count += 1,
        }
    }

    (resolved, unresolved_count)
}

/// The references that no known video matches, each once, in order.
pub fn unresolved_refs<'a>(
    refs: impl IntoIterator<Item = &'a String>,
    videos_by_key: &HashMap<String, VideoItem>,
) -> Vec<String> {
    let index = secondary_video_index(videos_by_key);
    let mut seen = HashSet::new();
    refs.into_iter()
        .map(|raw| raw.trim())
        .filter(|key| !key.is_empty() && !videos_by_key.contains_key(*key))
        .filter(|key| !index.contains_key(*key) && seen.insert(key.to_string()))
        .map(str::to_string)
        .collect()
}

fn secondary_video_index(
    videos_by_key: &HashMap<String, VideoItem>,
) -> HashMap<String, &VideoItem> {
    let mut index = HashMap::with_capacity(videos_by_key.len() * 2);
    for video in videos_by_key.values() {
        let vref = video.video_ref();
        let keys = std::iter::once(video.id.clone())
            .chain(video.alias_ids.iter().cloned())
            .chain(std::iter::once(vref.canonical_key()))
            .chain(vref.address());
        for key in keys {
            index.entry(key).or_insert(video);
        }
    }
    index
}

/// Builds a complete [`LibrarySnapshot`] for either a signed-in account or a Guest.
///
/// - When `owner_pubkey` is `None` (or empty), returns local `continue_watching`
///   and `recent_history` with empty `liked_video_keys` and `playlists`.
/// - On account switch, pass the new `owner_pubkey` to guarantee zero leaked
///   likes or playlists from any previous account.
/// - Honors own kind 5 deletions on kind 30005 playlists by either `a` address
///   or `e` event id.
pub fn build_library_snapshot(
    owner_pubkey: Option<&str>,
    history: &WatchHistory,
    reaction_events: &[Event],
    playlist_events: &[Event],
    deletion_events: &[Event],
    videos_by_key: &HashMap<String, VideoItem>,
) -> LibrarySnapshot {
    let continue_watching = history.continue_watching(usize::MAX);
    let recent_history = history.recent(usize::MAX);

    let Some(owner) = owner_pubkey.map(str::trim).filter(|s| !s.is_empty()) else {
        return LibrarySnapshot {
            owner_pubkey: None,
            continue_watching,
            recent_history,
            liked_video_keys: Vec::new(),
            playlists: Vec::new(),
        };
    };

    let owner_lower = owner.to_ascii_lowercase();
    let liked_video_keys = build_liked_video_keys(&owner_lower, reaction_events, deletion_events);
    let playlists = build_owner_playlists(
        &owner_lower,
        playlist_events,
        deletion_events,
        videos_by_key,
    );

    LibrarySnapshot {
        owner_pubkey: Some(owner_lower),
        continue_watching,
        recent_history,
        liked_video_keys,
        playlists,
    }
}

fn collect_owner_deletions(
    owner_lower: &str,
    deletion_events: &[Event],
) -> (HashSet<String>, HashMap<String, u64>) {
    let mut deleted_event_ids = HashSet::new();
    let mut deleted_addresses: HashMap<String, u64> = HashMap::new();

    for event in deletion_events {
        if event.kind.as_u16() != KIND_DELETION {
            continue;
        }
        if event.pubkey.to_hex().to_ascii_lowercase() != owner_lower {
            continue;
        }
        let del_ts = event.created_at.as_secs();
        for tag in event.tags.iter() {
            let slice = tag.as_slice();
            if slice.len() < 2 {
                continue;
            }
            match slice[0].as_str() {
                "e" => {
                    let id = slice[1].trim().to_ascii_lowercase();
                    if !id.is_empty() {
                        deleted_event_ids.insert(id);
                    }
                }
                "a" => {
                    let addr = slice[1].trim().to_string();
                    if !addr.is_empty() {
                        let entry = deleted_addresses.entry(addr).or_insert(del_ts);
                        if del_ts > *entry {
                            *entry = del_ts;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    (deleted_event_ids, deleted_addresses)
}

fn extract_reaction_target_key(event: &Event) -> Option<String> {
    let mut first_a: Option<String> = None;
    let mut first_e: Option<String> = None;

    for tag in event.tags.iter() {
        let slice = tag.as_slice();
        if slice.len() < 2 {
            continue;
        }
        let value = slice[1].trim();
        if value.is_empty() {
            continue;
        }
        match slice[0].as_str() {
            "a" if first_a.is_none() => first_a = Some(value.to_string()),
            "e" if first_e.is_none() => first_e = Some(value.to_string()),
            _ => {}
        }
    }

    first_a.or(first_e)
}

fn build_owner_playlists(
    owner_lower: &str,
    playlist_events: &[Event],
    deletion_events: &[Event],
    videos_by_key: &HashMap<String, VideoItem>,
) -> Vec<LibraryPlaylistItem> {
    let (deleted_event_ids, deleted_addresses) =
        collect_owner_deletions(owner_lower, deletion_events);

    let mut latest_by_address: HashMap<String, (u64, String, &Event)> = HashMap::new();
    for event in playlist_events {
        if event.kind.as_u16() != KIND_PLAYLIST {
            continue;
        }
        if event.pubkey.to_hex().to_ascii_lowercase() != owner_lower {
            continue;
        }

        let identifier = first_tag_value(event, "d").unwrap_or_default();
        let address = format!("{KIND_PLAYLIST}:{owner_lower}:{identifier}");
        let event_id = event.id.to_hex().to_ascii_lowercase();
        let created_at = event.created_at.as_secs();

        let should_replace = match latest_by_address.get(&address) {
            None => true,
            Some((existing_ts, existing_id, _)) => {
                (created_at, event_id.as_str()) > (*existing_ts, existing_id.as_str())
            }
        };
        if should_replace {
            latest_by_address.insert(address, (created_at, event_id, event));
        }
    }

    let mut playlists: Vec<(u64, LibraryPlaylistItem)> = latest_by_address
        .into_iter()
        .filter_map(|(address, (created_at, event_id, event))| {
            if deleted_event_ids.contains(&event_id) {
                return None;
            }
            if let Some(&del_ts) = deleted_addresses.get(&address)
                && del_ts >= created_at
            {
                return None;
            }

            let identifier = first_tag_value(event, "d").unwrap_or_default();
            let title = first_tag_value(event, "title")
                .or_else(|| (!identifier.is_empty()).then_some(identifier))
                .unwrap_or_else(|| "Untitled Playlist".to_string());

            let description = first_tag_value(event, "description")
                .unwrap_or_else(|| event.content.trim().to_string());
            let image = first_tag_value(event, "image")
                .filter(|url| url.starts_with("https://") || url.starts_with("http://"));

            let item_refs: Vec<String> = event
                .tags
                .iter()
                .filter_map(|tag| {
                    let slice = tag.as_slice();
                    if slice.len() < 2 {
                        return None;
                    }
                    match slice[0].as_str() {
                        "e" | "a" => {
                            let val = slice[1].trim();
                            (!val.is_empty()).then(|| val.to_string())
                        }
                        _ => None,
                    }
                })
                .collect();

            let (resolved_videos, unresolved_count) =
                resolve_playlist_items(&item_refs, videos_by_key);

            Some((
                created_at,
                LibraryPlaylistItem {
                    address,
                    title,
                    description,
                    image,
                    item_refs,
                    resolved_videos,
                    unresolved_count,
                },
            ))
        })
        .collect();

    playlists.sort_by(|a, b| (b.0, b.1.address.as_str()).cmp(&(a.0, a.1.address.as_str())));
    playlists.into_iter().map(|(_, item)| item).collect()
}

fn first_tag_value(event: &Event, name: &str) -> Option<String> {
    event.tags.iter().find_map(|tag| {
        let slice = tag.as_slice();
        if slice.first().map(String::as_str) == Some(name) {
            let val = slice.get(1)?.trim();
            (!val.is_empty()).then(|| val.to_string())
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_video_listed_twice_keeps_its_first_place() {
        let mut videos = HashMap::new();
        for id in ["a", "b", "c"] {
            videos.insert(
                id.to_string(),
                test_video(id, 34235, "author", Some(id), &[]),
            );
        }
        // The second "a" is referenced by its address.
        let refs = ["a", "b", "34235:author:a", "c"].map(str::to_string);
        let (resolved, missing) = resolve_playlist_items(&refs, &videos);
        let ids: Vec<&str> = resolved.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "c"]);
        assert_eq!(missing, 0);
    }
    use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Kind, Tag, Timestamp};

    fn test_video(
        id: &str,
        kind: u16,
        pubkey: &str,
        identifier: Option<&str>,
        aliases: &[&str],
    ) -> VideoItem {
        VideoItem {
            id: id.to_string(),
            kind,
            identifier: identifier.map(ToString::to_string),
            title: format!("Video {id}"),
            description: String::new(),
            pubkey: pubkey.to_string(),
            author_profile: None,
            author_name: None,
            thumbnail_url: None,
            thumbnail_fallbacks: Vec::new(),
            duration_secs: 120,
            published_at: 0,
            video_urls: vec![format!("https://example.com/{id}.mp4")],
            variants: Vec::new(),
            text_tracks: Vec::new(),
            tags: Vec::new(),
            content_warning: None,
            alias_ids: aliases.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    fn sign_event(
        keys: &Keys,
        kind: u16,
        content: &str,
        tags: Vec<Vec<&str>>,
        created_at: u64,
    ) -> Event {
        let parsed_tags: Vec<Tag> = tags.into_iter().map(|t| Tag::parse(t).unwrap()).collect();
        EventBuilder::new(Kind::from_u16(kind), content)
            .tags(parsed_tags)
            .custom_created_at(Timestamp::from_secs(created_at))
            .finalize(keys)
            .unwrap()
    }

    #[test]
    fn guest_sees_local_history_and_empty_likes_and_playlists() {
        let alice = Keys::generate();
        let mut history = WatchHistory::default();
        let v_progress = test_video("v-prog", 21, "author", None, &[]);
        let v_done = test_video("v-done", 21, "author", None, &[]);
        history.record(&v_progress, 30.0, 120.0);
        history.record(&v_done, 118.0, 120.0);

        let like = sign_event(&alice, KIND_REACTION, "+", vec![vec!["e", "v-prog"]], 100);
        let playlist = sign_event(
            &alice,
            KIND_PLAYLIST,
            "",
            vec![
                vec!["d", "favs"],
                vec!["title", "Favs"],
                vec!["e", "v-prog"],
            ],
            100,
        );

        let mut videos = HashMap::new();
        videos.insert("v-prog".to_string(), v_progress);

        let snap = build_library_snapshot(None, &history, &[like], &[playlist], &[], &videos);

        assert_eq!(snap.owner_pubkey, None);
        assert_eq!(snap.continue_watching.len(), 1);
        assert_eq!(snap.continue_watching[0].video.id, "v-prog");
        assert_eq!(snap.recent_history.len(), 2);
        assert!(snap.liked_video_keys.is_empty());
        assert!(snap.playlists.is_empty());
    }

    #[test]
    fn positive_own_reaction_included_and_downvote_excluded() {
        let alice = Keys::generate();
        let bob = Keys::generate();
        let alice_pk = alice.public_key().to_hex();

        let like_v1 = sign_event(&alice, KIND_REACTION, "+", vec![vec!["e", "v1"]], 100);
        let like_v2 = sign_event(
            &alice,
            KIND_REACTION,
            "🔥",
            vec![vec!["a", "34235:creator:ep2"]],
            200,
        );
        // Upvote then downvote on v3 -> latest is Downvote -> excluded.
        let like_v3 = sign_event(&alice, KIND_REACTION, "+", vec![vec!["e", "v3"]], 100);
        let dislike_v3 = sign_event(&alice, KIND_REACTION, "👎", vec![vec!["e", "v3"]], 250);
        // Foreign reaction must be ignored.
        let bob_like = sign_event(&bob, KIND_REACTION, "+", vec![vec!["e", "v-bob"]], 300);
        // Deleted own reaction must be excluded; foreign deletion ignored.
        let like_v4 = sign_event(&alice, KIND_REACTION, "+", vec![vec!["e", "v4"]], 150);
        let del_v4 = sign_event(
            &alice,
            KIND_DELETION,
            "",
            vec![vec!["e", &like_v4.id.to_hex()]],
            160,
        );
        let foreign_del_v1 = sign_event(
            &bob,
            KIND_DELETION,
            "",
            vec![vec!["e", &like_v1.id.to_hex()]],
            170,
        );

        let keys = build_liked_video_keys(
            &alice_pk,
            &[like_v1, like_v2, like_v3, dislike_v3, bob_like, like_v4],
            &[del_v4, foreign_del_v1],
        );

        assert_eq!(
            keys,
            vec!["34235:creator:ep2".to_string(), "v1".to_string()]
        );
    }

    #[test]
    fn replaced_video_matched_via_alias_and_address() {
        let mut videos = HashMap::new();
        let replaced = test_video(
            "ev-new",
            34235,
            "author-hex",
            Some("episode-1"),
            &["ev-old"],
        );
        videos.insert("34235:author-hex:episode-1".to_string(), replaced);

        let refs = vec![
            "ev-old".to_string(),
            "34235:author-hex:episode-1".to_string(),
            "ev-new".to_string(),
        ];

        let (resolved, unresolved) = resolve_playlist_items(&refs, &videos);
        assert_eq!(unresolved, 0);
        assert_eq!(resolved.len(), 1);
        for one in refs.chunks(1) {
            let (resolved, _) = resolve_playlist_items(one, &videos);
            assert_eq!(resolved[0].id, "ev-new", "{one:?}");
        }
    }

    #[test]
    fn deleted_playlist_excluded_and_foreign_deletion_ignored() {
        let alice = Keys::generate();
        let bob = Keys::generate();
        let alice_pk = alice.public_key().to_hex();
        let keep_addr = format!("{KIND_PLAYLIST}:{alice_pk}:keep");
        let del_addr = format!("{KIND_PLAYLIST}:{alice_pk}:gone-by-a");

        let p_keep = sign_event(
            &alice,
            KIND_PLAYLIST,
            "",
            vec![vec!["d", "keep"], vec!["title", "Keep Me"]],
            100,
        );
        let p_del_a = sign_event(
            &alice,
            KIND_PLAYLIST,
            "",
            vec![vec!["d", "gone-by-a"], vec!["title", "Gone A"]],
            100,
        );
        let p_del_e = sign_event(
            &alice,
            KIND_PLAYLIST,
            "",
            vec![vec!["d", "gone-by-e"], vec!["title", "Gone E"]],
            100,
        );

        let foreign_del_keep =
            sign_event(&bob, KIND_DELETION, "", vec![vec!["a", &keep_addr]], 200);
        let own_del_a = sign_event(&alice, KIND_DELETION, "", vec![vec!["a", &del_addr]], 200);
        let own_del_e = sign_event(
            &alice,
            KIND_DELETION,
            "",
            vec![vec!["e", &p_del_e.id.to_hex()]],
            200,
        );

        let snap = build_library_snapshot(
            Some(&alice_pk),
            &WatchHistory::default(),
            &[],
            &[p_keep, p_del_a, p_del_e],
            &[foreign_del_keep, own_del_a, own_del_e],
            &HashMap::new(),
        );

        assert_eq!(snap.playlists.len(), 1);
        assert_eq!(snap.playlists[0].title, "Keep Me");
        assert_eq!(snap.playlists[0].address, keep_addr);
    }

    #[test]
    fn unresolved_entry_skipped_without_blocking_remaining_queue() {
        let alice = Keys::generate();
        let alice_pk = alice.public_key().to_hex();

        let v1 = test_video("v1", 21, "author", None, &[]);
        let v3 = test_video("v3", 34235, "author", Some("ep3"), &["v3-old"]);

        let mut videos = HashMap::new();
        videos.insert("v1".to_string(), v1);
        videos.insert("34235:author:ep3".to_string(), v3);

        let playlist = sign_event(
            &alice,
            KIND_PLAYLIST,
            "",
            vec![
                vec!["d", "queue"],
                vec!["title", "Watch Queue"],
                vec!["description", "For later"],
                vec!["image", "https://example.com/cover.jpg"],
                vec!["e", "v1"],
                vec!["e", "missing-video"],
                vec!["a", "34235:author:ep3"],
            ],
            100,
        );

        let snap = build_library_snapshot(
            Some(&alice_pk),
            &WatchHistory::default(),
            &[],
            &[playlist],
            &[],
            &videos,
        );

        assert_eq!(snap.playlists.len(), 1);
        let p = &snap.playlists[0];
        assert_eq!(p.unresolved_count, 1);
        assert_eq!(p.description, "For later");
        assert_eq!(p.image.as_deref(), Some("https://example.com/cover.jpg"));
        assert_eq!(
            unresolved_refs(p.item_refs.iter().chain(&p.item_refs), &videos),
            vec!["missing-video"]
        );
        let resolved_ids: Vec<&str> = p.resolved_videos.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(resolved_ids, vec!["v1", "v3"]);
    }

    #[test]
    fn account_switch_leaves_zero_likes_or_playlists_from_previous_account() {
        let alice = Keys::generate();
        let bob = Keys::generate();
        let alice_pk = alice.public_key().to_hex();
        let bob_pk = bob.public_key().to_hex();

        let alice_like = sign_event(&alice, KIND_REACTION, "+", vec![vec!["e", "v-alice"]], 100);
        let alice_playlist = sign_event(
            &alice,
            KIND_PLAYLIST,
            "",
            vec![
                vec!["d", "alice-list"],
                vec!["title", "Alice List"],
                vec!["e", "v-alice"],
            ],
            100,
        );

        let all_reactions = vec![alice_like];
        let all_playlists = vec![alice_playlist];
        let history = WatchHistory::default();
        let videos = HashMap::new();

        let snap_alice = build_library_snapshot(
            Some(&alice_pk),
            &history,
            &all_reactions,
            &all_playlists,
            &[],
            &videos,
        );
        assert_eq!(snap_alice.liked_video_keys, vec!["v-alice".to_string()]);
        assert_eq!(snap_alice.playlists.len(), 1);

        let snap_bob = build_library_snapshot(
            Some(&bob_pk),
            &history,
            &all_reactions,
            &all_playlists,
            &[],
            &videos,
        );
        assert_eq!(snap_bob.owner_pubkey.as_deref(), Some(bob_pk.as_str()));
        assert!(snap_bob.liked_video_keys.is_empty());
        assert!(snap_bob.playlists.is_empty());
    }
}
