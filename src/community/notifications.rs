#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::{Context, Result};
use nostr_sdk::prelude::Event;

use crate::community::comments::{KIND_COMMENT, KIND_LEGACY_REPLY};
use crate::moderation::mutes::MuteListState;

/// A single in-app notification for a reply to one of the user's own comments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommentNotification {
    pub id: String,
    pub author_pubkey: String,
    pub video_key: String,
    pub parent_comment_id: String,
    pub content: String,
    pub created_at: u64,
    pub target_missing: bool,
    pub read: bool,
}

/// Manages in-app reply notifications scoped to the active account.
///
/// Guest mode (`owner_pubkey == None`) never collects or surfaces notifications.
/// No OS push, wallet, or upload notifications are handled here.
#[derive(Clone, Debug, Default)]
pub struct NotificationsState {
    owner_pubkey: Option<String>,
    notifications: Vec<CommentNotification>,
    read_ids_by_account: HashMap<String, HashSet<String>>,
}

fn normalize_hex(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

fn normalize_set(values: &HashSet<String>) -> HashSet<String> {
    values
        .iter()
        .map(|v| normalize_hex(v))
        .filter(|v| !v.is_empty())
        .collect()
}

/// Extracts `(parent_comment_id, video_key)` from a NIP-22 (`kind 1111`) or
/// legacy NIP-10 (`kind 1`) reply event.
fn extract_reply_refs(event: &Event) -> Option<(String, String)> {
    let kind = event.kind.as_u16();
    if kind != KIND_COMMENT && kind != KIND_LEGACY_REPLY {
        return None;
    }

    let mut e_tags: Vec<&[String]> = Vec::new();
    let mut upper_a_video: Option<String> = None;
    let mut upper_e_video: Option<String> = None;

    for tag in event.tags.iter() {
        let slice = tag.as_slice();
        match slice.first().map(String::as_str) {
            Some("e") => e_tags.push(slice),
            Some("A") if upper_a_video.is_none() => {
                if let Some(val) = slice.get(1).map(|s| s.trim()).filter(|s| !s.is_empty()) {
                    upper_a_video = Some(val.to_string());
                }
            }
            Some("E") if upper_e_video.is_none() => {
                if let Some(val) = slice
                    .get(1)
                    .map(|s| normalize_hex(s))
                    .filter(|s| !s.is_empty())
                {
                    upper_e_video = Some(val);
                }
            }
            _ => {}
        }
    }

    if kind == KIND_LEGACY_REPLY {
        let reply_tag = e_tags
            .iter()
            .find(|slice| slice.get(3).map(String::as_str) == Some("reply"));
        let root_tag = e_tags
            .iter()
            .find(|slice| slice.get(3).map(String::as_str) == Some("root"));

        let parent_id = if let Some(tag) = reply_tag {
            normalize_hex(tag.get(1)?)
        } else if root_tag.is_some() || e_tags.len() <= 1 {
            return None;
        } else {
            normalize_hex(e_tags.last()?.get(1)?)
        };

        if parent_id.is_empty() {
            return None;
        }

        let video_key = root_tag
            .and_then(|tag| tag.get(1))
            .map(|s| normalize_hex(s))
            .or_else(|| {
                if e_tags.len() > 1 {
                    e_tags
                        .first()
                        .and_then(|tag| tag.get(1))
                        .map(|s| normalize_hex(s))
                } else {
                    None
                }
            })
            .unwrap_or_default();

        return Some((parent_id, video_key));
    }

    // NIP-22 (kind 1111): lowercase `e` tag is the parent comment reference;
    // uppercase `A` (addressable) or `E` (regular event ID) is the video root.
    let parent_id = e_tags
        .first()
        .and_then(|tag| tag.get(1))
        .map(|s| normalize_hex(s))
        .filter(|s| !s.is_empty())?;

    let video_key = upper_a_video.or(upper_e_video).unwrap_or_default();

    Some((parent_id, video_key))
}

impl NotificationsState {
    /// Creates an empty guest-scoped notification state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the active account pubkey, or `None` in guest mode.
    pub fn owner_pubkey(&self) -> Option<&str> {
        self.owner_pubkey.as_deref()
    }

    /// Switches the active account scope, clearing the previous account's
    /// in-memory notifications while keeping persisted read IDs isolated per account.
    pub fn switch_to_account(&mut self, pubkey: Option<String>) {
        let normalized = pubkey
            .map(|pk| normalize_hex(&pk))
            .filter(|pk| !pk.is_empty());
        if self.owner_pubkey != normalized {
            self.owner_pubkey = normalized;
            self.notifications.clear();
        }
    }

    /// Ingests candidate reply events from one or more relays.
    ///
    /// - No-op in guest mode (`owner_pubkey == None`).
    /// - Only accepts NIP-22 (`kind 1111`) or legacy reply (`kind 1`) events whose
    ///   parent `e` tag references an ID in `own_comment_ids`.
    /// - Ignores own replies, muted authors, and hard-blocked authors.
    /// - Marks `target_missing: true` when `video_key` is missing from `known_video_keys`
    ///   or `parent_comment_id` is in `deleted_comment_ids`.
    /// - Deduplicates across multiple relays and reloads.
    pub fn ingest_reply_events(
        &mut self,
        events: &[Event],
        own_comment_ids: &HashSet<String>,
        known_video_keys: &HashSet<String>,
        mutes: &MuteListState,
        blocked_pubkeys: &HashSet<String>,
        deleted_comment_ids: &HashSet<String>,
    ) {
        let Some(owner) = self.owner_pubkey.clone() else {
            return;
        };

        let own_ids = normalize_set(own_comment_ids);
        let blocked = normalize_set(blocked_pubkeys);
        let deleted = normalize_set(deleted_comment_ids);
        let known_videos: HashSet<String> = known_video_keys
            .iter()
            .map(|k| normalize_hex(k))
            .filter(|k| !k.is_empty())
            .collect();

        let mut index_by_id: HashMap<String, usize> = self
            .notifications
            .iter()
            .enumerate()
            .map(|(idx, n)| (n.id.clone(), idx))
            .collect();

        for event in events {
            let kind = event.kind.as_u16();
            if kind != KIND_COMMENT && kind != KIND_LEGACY_REPLY {
                continue;
            }

            let author_pubkey = normalize_hex(&event.pubkey.to_hex());
            if author_pubkey.is_empty()
                || author_pubkey == owner
                || mutes.is_comment_muted(&event.id.to_hex(), &author_pubkey, &event.content)
                || blocked.contains(&author_pubkey)
            {
                continue;
            }

            let Some((parent_comment_id, video_key)) = extract_reply_refs(event) else {
                continue;
            };

            if !own_ids.contains(&parent_comment_id) {
                continue;
            }

            let id = normalize_hex(&event.id.to_hex());
            if id.is_empty() {
                continue;
            }

            let normalized_video_key = normalize_hex(&video_key);
            let target_missing = normalized_video_key.is_empty()
                || !known_videos.contains(&normalized_video_key)
                || deleted.contains(&parent_comment_id);

            if let Some(&idx) = index_by_id.get(&id) {
                self.notifications[idx].target_missing = target_missing;
                continue;
            }

            let read = self
                .read_ids_by_account
                .get(&owner)
                .is_some_and(|set| set.contains(&id));

            let notification = CommentNotification {
                id: id.clone(),
                author_pubkey,
                video_key,
                parent_comment_id,
                content: event.content.clone(),
                created_at: event.created_at.as_secs(),
                target_missing,
                read,
            };

            index_by_id.insert(id, self.notifications.len());
            self.notifications.push(notification);
        }

        self.notifications.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| a.id.cmp(&b.id))
        });
    }

    /// Returns the number of unread notifications for the active account.
    pub fn unread_count(&self) -> usize {
        self.notifications.iter().filter(|n| !n.read).count()
    }

    /// Marks a single notification as read for the active account.
    pub fn mark_read(&mut self, notification_id: &str) {
        let Some(owner) = self.owner_pubkey.as_deref() else {
            return;
        };
        let normalized_id = normalize_hex(notification_id);
        if normalized_id.is_empty() {
            return;
        }
        if let Some(n) = self
            .notifications
            .iter_mut()
            .find(|n| n.id == normalized_id)
        {
            n.read = true;
            self.read_ids_by_account
                .entry(owner.to_string())
                .or_default()
                .insert(normalized_id);
        }
    }

    /// Marks all notifications for the active account as read.
    pub fn mark_all_read(&mut self) {
        let Some(owner) = self.owner_pubkey.as_deref() else {
            return;
        };
        let read_set = self
            .read_ids_by_account
            .entry(owner.to_string())
            .or_default();
        for notification in &mut self.notifications {
            notification.read = true;
            read_set.insert(notification.id.clone());
        }
    }

    /// Returns all notifications for the active account, sorted newest first.
    pub fn notifications(&self) -> &[CommentNotification] {
        &self.notifications
    }

    /// Marks `notification_id` as read and returns `(video_key, notification_id)`
    /// so the UI can open the target video with that comment highlighted.
    pub fn open_target(&mut self, notification_id: &str) -> Option<(String, String)> {
        let owner = self.owner_pubkey.as_deref()?;
        let normalized_id = normalize_hex(notification_id);
        if normalized_id.is_empty() {
            return None;
        }
        let notification = self
            .notifications
            .iter_mut()
            .find(|n| n.id == normalized_id)?;
        notification.read = true;
        self.read_ids_by_account
            .entry(owner.to_string())
            .or_default()
            .insert(notification.id.clone());
        Some((notification.video_key.clone(), notification.id.clone()))
    }

    /// Serializes per-account read notification IDs to deterministic JSON.
    pub fn serialize_read_state(&self) -> Result<String> {
        let ordered: BTreeMap<&str, Vec<&str>> = self
            .read_ids_by_account
            .iter()
            .map(|(account, ids)| {
                let mut sorted: Vec<&str> = ids.iter().map(String::as_str).collect();
                sorted.sort();
                (account.as_str(), sorted)
            })
            .collect();
        serde_json::to_string(&ordered).context("failed to serialize notification read state")
    }

    /// Restores per-account read notification IDs from JSON and applies them
    /// to any currently loaded notifications for the active account.
    pub fn load_read_state(&mut self, json: &str) -> Result<()> {
        let raw: BTreeMap<String, Vec<String>> =
            serde_json::from_str(json).context("failed to parse notification read state")?;
        self.read_ids_by_account = raw
            .into_iter()
            .filter_map(|(account, ids)| {
                let normalized_account = normalize_hex(&account);
                if normalized_account.is_empty() {
                    return None;
                }
                let normalized_ids: HashSet<String> = ids
                    .into_iter()
                    .map(|id| normalize_hex(&id))
                    .filter(|id| !id.is_empty())
                    .collect();
                Some((normalized_account, normalized_ids))
            })
            .collect();

        if let Some(owner) = self.owner_pubkey.as_deref()
            && let Some(read_set) = self.read_ids_by_account.get(owner)
        {
            for notification in &mut self.notifications {
                if read_set.contains(&notification.id) {
                    notification.read = true;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Kind, Tag, Timestamp};

    fn signed_event(
        keys: &Keys,
        kind: u16,
        created_at: u64,
        tags: Vec<Tag>,
        content: &str,
    ) -> Event {
        EventBuilder::new(Kind::from_u16(kind), content)
            .tags(tags)
            .custom_created_at(Timestamp::from(created_at))
            .finalize(keys)
            .expect("sign test event")
    }

    fn tag(parts: &[&str]) -> Tag {
        Tag::parse(parts.iter().copied()).expect("parse tag")
    }

    fn nip22_reply(
        keys: &Keys,
        video_id: &str,
        parent_comment_id: &str,
        created_at: u64,
        content: &str,
    ) -> Event {
        signed_event(
            keys,
            KIND_COMMENT,
            created_at,
            vec![
                tag(&["E", video_id, "wss://relay.example"]),
                tag(&["e", parent_comment_id, "wss://relay.example"]),
            ],
            content,
        )
    }

    fn legacy_reply(
        keys: &Keys,
        video_id: &str,
        parent_comment_id: &str,
        created_at: u64,
        content: &str,
    ) -> Event {
        signed_event(
            keys,
            KIND_LEGACY_REPLY,
            created_at,
            vec![
                tag(&["e", video_id, "", "root"]),
                tag(&["e", parent_comment_id, "", "reply"]),
            ],
            content,
        )
    }

    #[test]
    fn unrelated_threads_do_not_increment_unread_count() {
        let owner = Keys::generate();
        let other = Keys::generate();
        let mut state = NotificationsState::new();
        state.switch_to_account(Some(owner.public_key().to_hex()));

        let own_comment = "aaaa".repeat(16);
        let foreign_comment = "bbbb".repeat(16);
        let video_id = "1111".repeat(16);

        let unrelated_nip22 = nip22_reply(&other, &video_id, &foreign_comment, 100, "not for you");
        let unrelated_legacy = legacy_reply(&other, &video_id, &foreign_comment, 101, "also not");
        let valid_reply = nip22_reply(&other, &video_id, &own_comment, 102, "for you");

        let own_comments = HashSet::from([own_comment]);
        let known_videos = HashSet::from([video_id.clone()]);
        let mutes = MuteListState::guest();

        state.ingest_reply_events(
            &[unrelated_nip22, unrelated_legacy, valid_reply.clone()],
            &own_comments,
            &known_videos,
            &mutes,
            &HashSet::new(),
            &HashSet::new(),
        );

        assert_eq!(state.unread_count(), 1);
        assert_eq!(state.notifications().len(), 1);
        assert_eq!(state.notifications()[0].id, valid_reply.id.to_hex());
        assert_eq!(state.notifications()[0].video_key, video_id);
        assert!(!state.notifications()[0].target_missing);
    }

    #[test]
    fn own_replies_muted_and_blocked_authors_do_not_increment_unread_count() {
        let owner = Keys::generate();
        let muted_author = Keys::generate();
        let blocked_author = Keys::generate();
        let normal_author = Keys::generate();

        let mut state = NotificationsState::new();
        state.switch_to_account(Some(owner.public_key().to_hex()));

        let mut mutes = MuteListState::guest();
        mutes.mute_local(&muted_author.public_key().to_hex());

        let blocked = HashSet::from([blocked_author.public_key().to_hex().to_ascii_uppercase()]);
        let own_comment = "aaaa".repeat(16);
        let video_id = "2222".repeat(16);

        let own_reply = nip22_reply(&owner, &video_id, &own_comment, 100, "self");
        let from_muted = nip22_reply(&muted_author, &video_id, &own_comment, 101, "muted");
        let from_blocked = nip22_reply(&blocked_author, &video_id, &own_comment, 102, "blocked");
        let from_normal = legacy_reply(&normal_author, &video_id, &own_comment, 103, "hello");

        state.ingest_reply_events(
            &[own_reply, from_muted, from_blocked, from_normal.clone()],
            &HashSet::from([own_comment]),
            &HashSet::from([video_id]),
            &mutes,
            &blocked,
            &HashSet::new(),
        );

        assert_eq!(state.unread_count(), 1);
        assert_eq!(state.notifications().len(), 1);
        assert_eq!(state.notifications()[0].id, from_normal.id.to_hex());
    }

    #[test]
    fn duplicate_events_from_multiple_relays_and_reloads_count_once() {
        let owner = Keys::generate();
        let replier = Keys::generate();
        let mut state = NotificationsState::new();
        state.switch_to_account(Some(owner.public_key().to_hex()));

        let own_comment = "cccc".repeat(16);
        let video_id = "3333".repeat(16);
        let older = nip22_reply(&replier, &video_id, &own_comment, 100, "first");
        let newer = nip22_reply(&replier, &video_id, &own_comment, 200, "second");

        let own_comments = HashSet::from([own_comment]);
        let known_videos = HashSet::from([video_id]);
        let mutes = MuteListState::guest();

        // First relay batch contains duplicates.
        state.ingest_reply_events(
            &[older.clone(), newer.clone(), older.clone()],
            &own_comments,
            &known_videos,
            &mutes,
            &HashSet::new(),
            &HashSet::new(),
        );
        // Reload / second relay delivers the exact same events again.
        state.ingest_reply_events(
            &[newer.clone(), older.clone()],
            &own_comments,
            &known_videos,
            &mutes,
            &HashSet::new(),
            &HashSet::new(),
        );

        assert_eq!(state.notifications().len(), 2);
        assert_eq!(state.unread_count(), 2);
        // Sorted newest first.
        assert_eq!(state.notifications()[0].id, newer.id.to_hex());
        assert_eq!(state.notifications()[1].id, older.id.to_hex());
    }

    #[test]
    fn read_state_survives_json_restart_round_trip() {
        let owner = Keys::generate();
        let owner_hex = owner.public_key().to_hex();
        let replier = Keys::generate();
        let own_comment = "dddd".repeat(16);
        let video_id = "4444".repeat(16);

        let first = nip22_reply(&replier, &video_id, &own_comment, 100, "one");
        let second = nip22_reply(&replier, &video_id, &own_comment, 200, "two");

        let own_comments = HashSet::from([own_comment]);
        let known_videos = HashSet::from([video_id.clone()]);
        let mutes = MuteListState::guest();

        let mut state = NotificationsState::new();
        state.switch_to_account(Some(owner_hex.clone()));
        state.ingest_reply_events(
            &[first.clone(), second.clone()],
            &own_comments,
            &known_videos,
            &mutes,
            &HashSet::new(),
            &HashSet::new(),
        );

        let target = state.open_target(&first.id.to_hex());
        assert_eq!(target, Some((video_id, first.id.to_hex())));
        assert_eq!(state.unread_count(), 1);

        let json = state
            .serialize_read_state()
            .expect("serialize notification read state");

        // Simulate restart with fresh state.
        let mut restored = NotificationsState::new();
        restored
            .load_read_state(&json)
            .expect("load notification read state");
        restored.switch_to_account(Some(owner_hex));
        restored.ingest_reply_events(
            &[first.clone(), second.clone()],
            &own_comments,
            &known_videos,
            &mutes,
            &HashSet::new(),
            &HashSet::new(),
        );

        assert_eq!(restored.unread_count(), 1);
        assert!(
            restored
                .notifications()
                .iter()
                .any(|n| n.id == first.id.to_hex() && n.read)
        );
        assert!(
            restored
                .notifications()
                .iter()
                .any(|n| n.id == second.id.to_hex() && !n.read)
        );

        restored.mark_all_read();
        assert_eq!(restored.unread_count(), 0);
    }

    #[test]
    fn deleted_parent_and_missing_video_are_handled_safely() {
        let owner = Keys::generate();
        let replier = Keys::generate();
        let mut state = NotificationsState::new();
        state.switch_to_account(Some(owner.public_key().to_hex()));

        let deleted_parent = "eeee".repeat(16);
        let live_parent = "ffff".repeat(16);
        let missing_video = "5555".repeat(16);
        let known_video = "6666".repeat(16);

        let on_deleted_parent =
            nip22_reply(&replier, &known_video, &deleted_parent, 100, "parent gone");
        let on_missing_video =
            nip22_reply(&replier, &missing_video, &live_parent, 101, "video gone");

        state.ingest_reply_events(
            &[on_deleted_parent.clone(), on_missing_video.clone()],
            &HashSet::from([deleted_parent.clone(), live_parent]),
            &HashSet::from([known_video.clone()]),
            &MuteListState::guest(),
            &HashSet::new(),
            &HashSet::from([deleted_parent]),
        );

        assert_eq!(state.notifications().len(), 2);
        let deleted_notif = state
            .notifications()
            .iter()
            .find(|n| n.id == on_deleted_parent.id.to_hex())
            .expect("deleted parent notification present");
        let missing_video_notif = state
            .notifications()
            .iter()
            .find(|n| n.id == on_missing_video.id.to_hex())
            .expect("missing video notification present");

        assert!(deleted_notif.target_missing);
        assert!(missing_video_notif.target_missing);
        assert_eq!(
            state.open_target(&on_missing_video.id.to_hex()),
            Some((missing_video, on_missing_video.id.to_hex()))
        );
    }

    #[test]
    fn account_switch_isolates_notifications_and_unread_count() {
        let account_a = Keys::generate();
        let account_b = Keys::generate();
        let replier = Keys::generate();
        let own_comment = "7777".repeat(16);
        let video_id = "8888".repeat(16);
        let reply = nip22_reply(&replier, &video_id, &own_comment, 100, "hi a");

        let mut state = NotificationsState::new();
        // Guest mode must stay empty.
        state.ingest_reply_events(
            std::slice::from_ref(&reply),
            &HashSet::from([own_comment.clone()]),
            &HashSet::from([video_id.clone()]),
            &MuteListState::guest(),
            &HashSet::new(),
            &HashSet::new(),
        );
        assert_eq!(state.unread_count(), 0);
        assert!(state.notifications().is_empty());

        // Account A receives notification.
        state.switch_to_account(Some(account_a.public_key().to_hex()));
        state.ingest_reply_events(
            &[reply],
            &HashSet::from([own_comment]),
            &HashSet::from([video_id]),
            &MuteListState::guest(),
            &HashSet::new(),
            &HashSet::new(),
        );
        assert_eq!(state.unread_count(), 1);
        assert_eq!(state.notifications().len(), 1);

        // Switching to account B clears A's notifications and unread count.
        state.switch_to_account(Some(account_b.public_key().to_hex()));
        assert_eq!(state.unread_count(), 0);
        assert!(state.notifications().is_empty());

        // Returning to guest mode stays empty.
        state.switch_to_account(None);
        assert_eq!(state.unread_count(), 0);
        assert!(state.notifications().is_empty());
    }

    #[test]
    fn wallet_and_upload_event_kinds_are_ignored() {
        let owner = Keys::generate();
        let sender = Keys::generate();
        let mut state = NotificationsState::new();
        state.switch_to_account(Some(owner.public_key().to_hex()));

        let own_comment = "9999".repeat(16);
        let video_id = "0000".repeat(16);

        let zap_receipt = signed_event(
            &sender,
            9735,
            100,
            vec![tag(&["E", &video_id]), tag(&["e", &own_comment])],
            "zap",
        );
        let nwc_response = signed_event(
            &sender,
            23195,
            101,
            vec![tag(&["E", &video_id]), tag(&["e", &own_comment])],
            "wallet",
        );
        let file_metadata = signed_event(
            &sender,
            1063,
            102,
            vec![tag(&["E", &video_id]), tag(&["e", &own_comment])],
            "upload",
        );
        let deletion = signed_event(
            &sender,
            5,
            103,
            vec![tag(&["E", &video_id]), tag(&["e", &own_comment])],
            "delete",
        );

        state.ingest_reply_events(
            &[zap_receipt, nwc_response, file_metadata, deletion],
            &HashSet::from([own_comment]),
            &HashSet::from([video_id]),
            &MuteListState::guest(),
            &HashSet::new(),
            &HashSet::new(),
        );

        assert_eq!(state.unread_count(), 0);
        assert!(state.notifications().is_empty());
    }
}
