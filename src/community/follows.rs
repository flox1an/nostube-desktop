use std::collections::{HashMap, HashSet};

use nostr_sdk::prelude::Event;

use crate::nip46::{CommunityAction, SignRequest};
use crate::nostr_feed::AuthorProfile;

/// NIP-51 multimedia (photos, short video, video) follow list.
/// Strictly kept separate from NIP-02 contacts (`KIND_CONTACTS`).
#[allow(dead_code)]
pub const KIND_MEDIA_FOLLOW_SET: u16 = 10020;

/// NIP-02 general contacts list. Never merged into or used as `KIND_MEDIA_FOLLOW_SET`.
#[allow(dead_code)]
pub const KIND_CONTACTS: u16 = 3;

#[allow(dead_code)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum FollowsStatus {
    #[default]
    Guest,
    Unknown,
    Loading,
    Empty,
    Loaded,
    Error(String),
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FollowChannel {
    pub pubkey: String,
    pub display_name: Option<String>,
    pub picture: Option<String>,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct FollowsSnapshot {
    pub owner_pubkey: String,
    pub raw_event: Option<Event>,
    pub followed_pubkeys: Vec<String>,
    pub channels: Vec<FollowChannel>,
    pub status: FollowsStatus,
    pub created_at: Option<u64>,
}

impl Default for FollowsSnapshot {
    fn default() -> Self {
        Self::guest()
    }
}

#[allow(dead_code)]
impl FollowsSnapshot {
    pub fn guest() -> Self {
        Self {
            owner_pubkey: String::new(),
            raw_event: None,
            followed_pubkeys: Vec::new(),
            channels: Vec::new(),
            status: FollowsStatus::Guest,
            created_at: None,
        }
    }

    pub fn unknown(owner_pubkey: impl Into<String>) -> Self {
        Self {
            owner_pubkey: owner_pubkey.into(),
            raw_event: None,
            followed_pubkeys: Vec::new(),
            channels: Vec::new(),
            status: FollowsStatus::Unknown,
            created_at: None,
        }
    }

    pub fn loading(owner_pubkey: impl Into<String>) -> Self {
        Self {
            owner_pubkey: owner_pubkey.into(),
            raw_event: None,
            followed_pubkeys: Vec::new(),
            channels: Vec::new(),
            status: FollowsStatus::Loading,
            created_at: None,
        }
    }

    pub fn error(owner_pubkey: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            owner_pubkey: owner_pubkey.into(),
            raw_event: None,
            followed_pubkeys: Vec::new(),
            channels: Vec::new(),
            status: FollowsStatus::Error(message.into()),
            created_at: None,
        }
    }
}

/// Normalizes a pubkey to lowercase 64-character hex. Returns `None` for invalid values.
fn normalize_hex_pubkey(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(trimmed.to_ascii_lowercase())
}

/// Parses relay events into a `FollowsSnapshot` for `owner_pubkey`.
///
/// - Only events with `kind == KIND_MEDIA_FOLLOW_SET` (10020) and `pubkey == owner_pubkey`
///   are considered. Kind 3 (`KIND_CONTACTS`) and foreign authors are ignored.
/// - Picks the newest revision by `(created_at, id)` descending.
/// - Preserves the full winning `Event` in `raw_event` for future updates (NAT-008).
/// - Normalizes public `p` tags to lowercase 64-char hex, deduplicated preserving order.
/// - If the newest revision has zero valid `p` tags, returns `FollowsStatus::Empty` with that
///   `raw_event` instead of falling back to an older non-empty revision.
/// - If no matching kind 10020 event is present, returns `FollowsStatus::Unknown` with
///   `raw_event: None`.
#[allow(dead_code)]
pub fn parse_follow_set_events(owner_pubkey: &str, events: &[Event]) -> FollowsSnapshot {
    let owner = owner_pubkey.trim().to_ascii_lowercase();
    if owner.is_empty() {
        return FollowsSnapshot::guest();
    }

    let winning = events
        .iter()
        .filter(|event| event.kind.as_u16() == KIND_MEDIA_FOLLOW_SET)
        .filter(|event| event.pubkey.to_hex() == owner)
        .max_by(|a, b| {
            let key_a = (a.created_at.as_secs(), a.id.to_hex());
            let key_b = (b.created_at.as_secs(), b.id.to_hex());
            key_a.cmp(&key_b)
        });

    let Some(event) = winning else {
        return FollowsSnapshot::unknown(owner);
    };

    let mut seen: HashSet<String> = HashSet::new();
    let mut followed_pubkeys: Vec<String> = Vec::new();

    for tag in event.tags.iter() {
        let slice = tag.as_slice();
        if slice.first().map(String::as_str) != Some("p") {
            continue;
        }
        let Some(raw_pk) = slice.get(1) else {
            continue;
        };
        let Some(pk) = normalize_hex_pubkey(raw_pk) else {
            continue;
        };
        if seen.insert(pk.clone()) {
            followed_pubkeys.push(pk);
        }
    }

    let channels = followed_pubkeys
        .iter()
        .map(|pubkey| FollowChannel {
            pubkey: pubkey.clone(),
            display_name: None,
            picture: None,
        })
        .collect();

    let status = if followed_pubkeys.is_empty() {
        FollowsStatus::Empty
    } else {
        FollowsStatus::Loaded
    };

    FollowsSnapshot {
        owner_pubkey: owner,
        raw_event: Some(event.clone()),
        followed_pubkeys,
        channels,
        status,
        created_at: Some(event.created_at.as_secs()),
    }
}

/// Enriches channel metadata from `profiles` without dropping channels missing a profile.
#[allow(dead_code)]
pub fn apply_profiles_to_follows(
    snapshot: &mut FollowsSnapshot,
    profiles: &HashMap<String, AuthorProfile>,
) {
    for channel in &mut snapshot.channels {
        if let Some(profile) = profiles.get(&channel.pubkey) {
            channel.display_name = Some(profile.best_name());
            channel.picture = profile
                .picture
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
        }
    }
}

/// Returns true if `pubkey` is present in `snapshot.followed_pubkeys`.
#[allow(dead_code)]
pub fn is_following(snapshot: &FollowsSnapshot, pubkey: &str) -> bool {
    let Some(normalized) = normalize_hex_pubkey(pubkey) else {
        return false;
    };
    snapshot.followed_pubkeys.iter().any(|pk| pk == &normalized)
}

/// Desired mutation to the owner's NIP-51 kind 10020 media follow set.
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FollowChange {
    Follow(String),
    Unfollow(String),
    FollowBatch(Vec<String>),
}

/// Unsigned kind 10020 event payload ready to hand off to remote signing.
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsignedFollowSet {
    pub kind: u16,
    pub content: String,
    pub tags: Vec<Vec<String>>,
}

#[allow(dead_code)]
impl UnsignedFollowSet {
    pub fn to_sign_request(&self, owner_pubkey: &str, session_generation: u64) -> SignRequest {
        SignRequest {
            action: CommunityAction::FollowSet,
            expected_author_pubkey: owner_pubkey.trim().to_ascii_lowercase(),
            unsigned_kind: self.kind,
            unsigned_content: self.content.clone(),
            unsigned_tags: self.tags.clone(),
            session_generation,
        }
    }
}

/// Error returned when a follow-set mutation cannot safely be built.
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FollowUpdateError {
    UnknownBaseline,
    InvalidPubkey(String),
    EmptyOwner,
}

/// Builds an unsigned kind 10020 follow-set update from a confirmed baseline snapshot.
///
/// - Refuses with [`FollowUpdateError::UnknownBaseline`] for `Guest`, `Unknown`,
///   `Loading`, or `Error(_)` so an unknown remote follow list is never overwritten.
/// - Allows mutations when status is `Empty` (first confirmed empty list) or `Loaded`.
/// - Preserves `raw_event.content` verbatim (empty string when no `raw_event` is present).
/// - Preserves all non-`p` tags verbatim in their original order.
/// - Modifies only affected `p` tags (normalized lowercase 64-char hex, deduplicated).
/// - Never touches kind 3 (`KIND_CONTACTS`).
#[allow(dead_code)]
pub fn build_follow_set_update(
    snapshot: &FollowsSnapshot,
    change: FollowChange,
) -> Result<UnsignedFollowSet, FollowUpdateError> {
    match snapshot.status {
        FollowsStatus::Guest
        | FollowsStatus::Unknown
        | FollowsStatus::Loading
        | FollowsStatus::Error(_) => return Err(FollowUpdateError::UnknownBaseline),
        FollowsStatus::Empty | FollowsStatus::Loaded => {}
    }

    if snapshot.owner_pubkey.trim().is_empty() {
        return Err(FollowUpdateError::EmptyOwner);
    }

    let (unfollow_target, to_add) = match change {
        FollowChange::Follow(raw) => {
            let pk = normalize_hex_pubkey(&raw).ok_or(FollowUpdateError::InvalidPubkey(raw))?;
            (None, vec![pk])
        }
        FollowChange::Unfollow(raw) => {
            let pk = normalize_hex_pubkey(&raw).ok_or(FollowUpdateError::InvalidPubkey(raw))?;
            (Some(pk), Vec::new())
        }
        FollowChange::FollowBatch(raws) => {
            let mut normalized = Vec::with_capacity(raws.len());
            for raw in raws {
                let pk = normalize_hex_pubkey(&raw).ok_or(FollowUpdateError::InvalidPubkey(raw))?;
                normalized.push(pk);
            }
            (None, normalized)
        }
    };

    let content = snapshot
        .raw_event
        .as_ref()
        .map(|event| event.content.clone())
        .unwrap_or_default();

    let mut seen: HashSet<String> = HashSet::new();
    let mut tags: Vec<Vec<String>> = Vec::new();

    if let Some(event) = snapshot.raw_event.as_ref() {
        for tag in event.tags.iter() {
            let slice = tag.as_slice();
            if slice.first().map(String::as_str) != Some("p") {
                tags.push(slice.to_vec());
                continue;
            }
            let Some(raw_pk) = slice.get(1) else {
                tags.push(slice.to_vec());
                continue;
            };
            let Some(pk) = normalize_hex_pubkey(raw_pk) else {
                tags.push(slice.to_vec());
                continue;
            };
            if unfollow_target.as_deref() == Some(pk.as_str()) {
                continue;
            }
            if seen.insert(pk.clone()) {
                let mut entry = Vec::with_capacity(slice.len());
                entry.push("p".to_string());
                entry.push(pk);
                entry.extend(slice.iter().skip(2).cloned());
                tags.push(entry);
            }
        }
    } else {
        for raw_pk in &snapshot.followed_pubkeys {
            let Some(pk) = normalize_hex_pubkey(raw_pk) else {
                continue;
            };
            if unfollow_target.as_deref() == Some(pk.as_str()) {
                continue;
            }
            if seen.insert(pk.clone()) {
                tags.push(vec!["p".to_string(), pk]);
            }
        }
    }

    for pk in to_add {
        if seen.insert(pk.clone()) {
            tags.push(vec!["p".to_string(), pk]);
        }
    }

    Ok(UnsignedFollowSet {
        kind: KIND_MEDIA_FOLLOW_SET,
        content,
        tags,
    })
}

/// Re-parses the latest remote kind 10020 events before building an update so
/// externally added channels in a newer revision are preserved.
#[allow(dead_code)]
pub fn merge_and_rebuild_follow_set(
    owner_pubkey: &str,
    remote_events: &[Event],
    change: FollowChange,
) -> Result<(FollowsSnapshot, UnsignedFollowSet), FollowUpdateError> {
    let snapshot = parse_follow_set_events(owner_pubkey, remote_events);
    let unsigned = build_follow_set_update(&snapshot, change)?;
    Ok((snapshot, unsigned))
}

/// Applies a confirmed kind 10020 event to `snapshot` when its kind and author
/// match `snapshot.owner_pubkey`. Returns `true` if the snapshot was updated.
#[allow(dead_code)]
pub fn apply_confirmed_follow_event(snapshot: &mut FollowsSnapshot, confirmed: &Event) -> bool {
    let owner = snapshot.owner_pubkey.trim().to_ascii_lowercase();
    if owner.is_empty() {
        return false;
    }
    if confirmed.kind.as_u16() != KIND_MEDIA_FOLLOW_SET {
        return false;
    }
    if confirmed.pubkey.to_hex() != owner {
        return false;
    }
    // A retry may confirm an old list after a newer one arrived.
    if snapshot.created_at > Some(confirmed.created_at.as_secs()) {
        return false;
    }

    let existing_meta: HashMap<String, (Option<String>, Option<String>)> = snapshot
        .channels
        .iter()
        .map(|ch| {
            (
                ch.pubkey.clone(),
                (ch.display_name.clone(), ch.picture.clone()),
            )
        })
        .collect();

    let mut next = parse_follow_set_events(&owner, std::slice::from_ref(confirmed));
    for channel in &mut next.channels {
        if let Some((display_name, picture)) = existing_meta.get(&channel.pubkey) {
            channel.display_name = display_name.clone();
            channel.picture = picture.clone();
        }
    }

    *snapshot = next;
    true
}

/// Number of kind 3 contacts probed per batch when scanning for video publishers.
#[allow(dead_code)]
pub const CONTACT_SCAN_BATCH_SIZE: usize = 20;

/// Reads the owner's newest NIP-02 kind `3` contact list and extracts normalized
/// lowercase 64-character hex `p` tags, deduplicated in original order.
///
/// - Picks the newest revision by `(created_at, id)` descending for `owner_pubkey`.
/// - Ignores non-kind-3 events and foreign authors.
/// - Never modifies kind 10020 or kind 3.
#[allow(dead_code)]
pub fn parse_kind3_contacts(owner_pubkey: &str, events: &[Event]) -> Vec<String> {
    let owner = owner_pubkey.trim().to_ascii_lowercase();
    if owner.is_empty() {
        return Vec::new();
    }

    let winning = events
        .iter()
        .filter(|event| event.kind.as_u16() == KIND_CONTACTS)
        .filter(|event| event.pubkey.to_hex() == owner)
        .max_by(|a, b| {
            let key_a = (a.created_at.as_secs(), a.id.to_hex());
            let key_b = (b.created_at.as_secs(), b.id.to_hex());
            key_a.cmp(&key_b)
        });

    let Some(event) = winning else {
        return Vec::new();
    };

    let mut seen: HashSet<String> = HashSet::new();
    let mut contacts: Vec<String> = Vec::new();

    for tag in event.tags.iter() {
        let slice = tag.as_slice();
        if slice.first().map(String::as_str) != Some("p") {
            continue;
        }
        let Some(raw_pk) = slice.get(1) else {
            continue;
        };
        let Some(pk) = normalize_hex_pubkey(raw_pk) else {
            continue;
        };
        if seen.insert(pk.clone()) {
            contacts.push(pk);
        }
    }

    contacts
}

/// Candidate contact discovered from kind 3 for potential import into kind 10020.
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContactImportCandidate {
    pub pubkey: String,
    pub already_followed: bool,
    pub has_videos: Option<bool>,
    pub selected: bool,
}

/// Preview and selection state for importing kind 3 contacts into kind 10020 media follows.
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContactImportPreview {
    pub candidates: Vec<ContactImportCandidate>,
    pub total_contacts: usize,
    pub scanned_contacts: usize,
    pub is_incomplete: bool,
    pub cancelled: bool,
}

#[allow(dead_code)]
impl ContactImportPreview {
    /// Creates a new preview from normalized, deduplicated kind 3 contacts against
    /// the current kind 10020 `FollowsSnapshot`.
    pub fn new(contacts: &[String], current_follows: &FollowsSnapshot) -> Self {
        let mut seen: HashSet<String> = HashSet::new();
        let mut candidates: Vec<ContactImportCandidate> = Vec::new();

        for raw in contacts {
            let Some(pk) = normalize_hex_pubkey(raw) else {
                continue;
            };
            if seen.insert(pk.clone()) {
                let already_followed = is_following(current_follows, &pk);
                candidates.push(ContactImportCandidate {
                    pubkey: pk,
                    already_followed,
                    has_videos: None,
                    selected: false,
                });
            }
        }

        let total_contacts = candidates.len();
        Self {
            candidates,
            total_contacts,
            scanned_contacts: 0,
            is_incomplete: total_contacts > 0,
            cancelled: false,
        }
    }

    /// Applies one batch of `(pubkey, has_videos)` probe results.
    ///
    /// Auto-preselects only newly discovered video channels (`!already_followed && has_videos == true`)
    /// unless the preview has been cancelled.
    pub fn apply_video_scan_batch(&mut self, results: &[(String, bool)]) {
        for (raw_pk, has_videos) in results {
            let Some(pk) = normalize_hex_pubkey(raw_pk) else {
                continue;
            };
            if let Some(candidate) = self.candidates.iter_mut().find(|c| c.pubkey == pk) {
                candidate.has_videos = Some(*has_videos);
                if !self.cancelled && !candidate.already_followed && *has_videos {
                    candidate.selected = true;
                }
            }
        }

        self.scanned_contacts = self
            .candidates
            .iter()
            .filter(|c| c.has_videos.is_some())
            .count();
        self.is_incomplete = self.scanned_contacts < self.total_contacts;
    }

    /// Explicitly sets whether a non-followed contact should be imported.
    pub fn set_selected(&mut self, pubkey: &str, selected: bool) {
        if self.cancelled {
            return;
        }
        let Some(pk) = normalize_hex_pubkey(pubkey) else {
            return;
        };
        if let Some(candidate) = self.candidates.iter_mut().find(|c| c.pubkey == pk)
            && !candidate.already_followed
        {
            candidate.selected = selected;
        }
    }

    /// Cancels the import preview and clears all selections so nothing is written.
    pub fn cancel(&mut self) {
        self.cancelled = true;
        for candidate in &mut self.candidates {
            candidate.selected = false;
        }
    }

    /// Builds a single batched kind 10020 update containing all existing follows
    /// plus newly selected contacts. Returns `Ok(None)` when cancelled or when no
    /// new contacts are selected.
    pub fn build_import_update(
        &self,
        snapshot: &FollowsSnapshot,
    ) -> Result<Option<UnsignedFollowSet>, FollowUpdateError> {
        if self.cancelled {
            return Ok(None);
        }

        let selected_new: Vec<String> = self
            .candidates
            .iter()
            .filter(|c| c.selected && !c.already_followed && !is_following(snapshot, &c.pubkey))
            .map(|c| c.pubkey.clone())
            .collect();

        if selected_new.is_empty() {
            return Ok(None);
        }

        build_follow_set_update(snapshot, FollowChange::FollowBatch(selected_new)).map(Some)
    }
}

#[cfg(test)]
#[path = "follows_tests.rs"]
mod tests;
