#![allow(dead_code)]

use std::collections::{HashMap, HashSet};

use nostr_sdk::prelude::{Event, Filter, Kind, SingleLetterTag};

use crate::moderation::mutes::MuteListState;
use crate::nip46::{CommunityAction, SignRequest};
use crate::video_ref::VideoRef;

/// NIP-22 comment event kind.
pub const KIND_COMMENT: u16 = 1111;
/// Legacy NIP-10 reply event kind.
pub const KIND_LEGACY_REPLY: u16 = 1;
/// NIP-09 deletion request event kind.
pub const KIND_DELETION: u16 = 5;
/// Maximum nested reply depth rendered in a comment tree.
pub const MAX_COMMENT_DEPTH: usize = 12;

/// Default relay query limit per comment filter (matches web `buildCommentFilters`).
const COMMENT_FILTER_LIMIT: usize = 100;

/// A single comment node within a threaded video comment tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommentNode {
    pub id: String,
    pub pubkey: String,
    pub kind: u16,
    pub content: String,
    pub created_at: u64,
    pub parent_id: Option<String>,
    pub depth: usize,
    pub replies: Vec<CommentNode>,
    pub missing_parent: bool,
}

/// Tracks the currently open video's comments with a generation guard so slow
/// relay responses from a previously opened video are dropped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VideoCommentsState {
    pub video_key: String,
    pub generation: u64,
    pub tree: Vec<CommentNode>,
}

impl VideoCommentsState {
    pub fn new(video_key: impl Into<String>, generation: u64) -> Self {
        Self {
            video_key: video_key.into(),
            generation,
            tree: Vec::new(),
        }
    }

    /// Switches to a new video, clearing old comments and advancing `generation`.
    pub fn switch_video(&mut self, video_key: impl Into<String>) -> u64 {
        self.video_key = video_key.into();
        self.generation = self.generation.wrapping_add(1);
        self.tree.clear();
        self.generation
    }

    /// Applies `tree` only if `video_key` and `generation` match the active state.
    /// Returns `true` if applied, `false` if dropped as stale.
    pub fn apply_if_current(
        &mut self,
        video_key: &str,
        generation: u64,
        tree: Vec<CommentNode>,
    ) -> bool {
        if self.video_key == video_key && self.generation == generation {
            self.tree = tree;
            true
        } else {
            false
        }
    }
}

fn normalize_hex(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

/// Builds relay filters to fetch all comments on a video:
/// - Legacy NIP-10 (`kind 1`) via `#e` for all video event IDs (and `#a` for addressable videos)
/// - NIP-22 (`kind 1111`) via `#E` for all video event IDs (and `#A` for addressable videos)
/// - NIP-09 deletions (`kind 5`) targeting comment kinds `1` and `1111`
pub fn build_comment_filters(video_ref: &VideoRef) -> Vec<Filter> {
    let mut filters = Vec::new();
    let event_ids = video_ref.all_event_ids();

    let tag_e_lower = SingleLetterTag::from_char('e').expect("valid e tag");
    let tag_e_upper = SingleLetterTag::from_char('E').expect("valid E tag");
    let tag_a_lower = SingleLetterTag::from_char('a').expect("valid a tag");
    let tag_a_upper = SingleLetterTag::from_char('A').expect("valid A tag");
    let tag_k_lower = SingleLetterTag::from_char('k').expect("valid k tag");

    if !event_ids.is_empty() {
        filters.push(
            Filter::new()
                .kind(Kind::from_u16(KIND_LEGACY_REPLY))
                .custom_tags(tag_e_lower, event_ids.clone())
                .limit(COMMENT_FILTER_LIMIT),
        );
        filters.push(
            Filter::new()
                .kind(Kind::from_u16(KIND_COMMENT))
                .custom_tags(tag_e_upper, event_ids)
                .limit(COMMENT_FILTER_LIMIT),
        );
    }

    if let Some(address) = video_ref.address() {
        filters.push(
            Filter::new()
                .kind(Kind::from_u16(KIND_LEGACY_REPLY))
                .custom_tags(tag_a_lower, [address.clone()])
                .limit(COMMENT_FILTER_LIMIT),
        );
        filters.push(
            Filter::new()
                .kind(Kind::from_u16(KIND_COMMENT))
                .custom_tags(tag_a_upper, [address])
                .limit(COMMENT_FILTER_LIMIT),
        );
    }

    filters.push(
        Filter::new()
            .kind(Kind::from_u16(KIND_DELETION))
            .custom_tags(
                tag_k_lower,
                [KIND_LEGACY_REPLY.to_string(), KIND_COMMENT.to_string()],
            )
            .limit(COMMENT_FILTER_LIMIT),
    );

    filters
}

/// Resolves the parent comment ID of a comment event relative to `video_ref`.
///
/// Returns `None` when the event is a top-level comment on the video (including
/// references to any alias event ID in `video_ref.alias_ids`).
///
/// Supports:
/// - NIP-22 (`kind 1111`): lowercase `e` tag is the parent scope; uppercase `E` is root.
/// - Legacy NIP-10 (`kind 1`): `reply` marker, otherwise `root`-only means top-level,
///   otherwise positional fallback where the last `e` tag is the parent when >1 `e` tags exist.
pub fn parse_comment_parent_id(event: &Event, video_ref: &VideoRef) -> Option<String> {
    let e_tags: Vec<&[String]> = event
        .tags
        .iter()
        .map(|tag| tag.as_slice())
        .filter(|slice| slice.first().map(String::as_str) == Some("e"))
        .collect();

    if event.kind.as_u16() == KIND_LEGACY_REPLY {
        let reply_tag = e_tags
            .iter()
            .find(|slice| slice.get(3).map(String::as_str) == Some("reply"));
        let root_tag = e_tags
            .iter()
            .find(|slice| slice.get(3).map(String::as_str) == Some("root"));

        if let Some(tag) = reply_tag {
            let parent_id = normalize_hex(tag.get(1)?);
            if parent_id.is_empty() || video_ref_matches_normalized(video_ref, &parent_id) {
                return None;
            }
            return Some(parent_id);
        }

        if root_tag.is_some() {
            return None;
        }

        if e_tags.len() > 1 {
            let last_tag = e_tags.last()?;
            let parent_id = normalize_hex(last_tag.get(1)?);
            if parent_id.is_empty() || video_ref_matches_normalized(video_ref, &parent_id) {
                return None;
            }
            return Some(parent_id);
        }

        return None;
    }

    // NIP-22 (kind 1111): lowercase 'e' tag is the parent reference.
    if let Some(parent_tag) = e_tags.first() {
        let parent_id = normalize_hex(parent_tag.get(1)?);
        if parent_id.is_empty() || video_ref_matches_normalized(video_ref, &parent_id) {
            return None;
        }
        return Some(parent_id);
    }

    None
}

fn video_ref_matches_normalized(video_ref: &VideoRef, id_lower: &str) -> bool {
    if video_ref.matches_event_id(id_lower) {
        return true;
    }
    video_ref
        .all_event_ids()
        .iter()
        .any(|id| id.eq_ignore_ascii_case(id_lower))
}

/// Collects event IDs of comments that have an authorized NIP-09 (`kind 5`) deletion request.
///
/// Only deletions authored by the SAME pubkey as the target comment are accepted;
/// foreign deletion requests are strictly ignored.
pub fn collect_authorized_deletions(events: &[Event]) -> HashSet<String> {
    let mut comment_authors: HashMap<String, String> = HashMap::new();
    for event in events {
        let kind = event.kind.as_u16();
        if kind == KIND_COMMENT || kind == KIND_LEGACY_REPLY {
            comment_authors.insert(
                normalize_hex(&event.id.to_hex()),
                normalize_hex(&event.pubkey.to_hex()),
            );
        }
    }

    let mut deleted = HashSet::new();
    for event in events {
        if event.kind.as_u16() != KIND_DELETION {
            continue;
        }
        let deletion_author = normalize_hex(&event.pubkey.to_hex());
        for tag in event.tags.iter() {
            let slice = tag.as_slice();
            if slice.first().map(String::as_str) != Some("e") {
                continue;
            }
            let Some(raw_target) = slice.get(1) else {
                continue;
            };
            let target_id = normalize_hex(raw_target);
            if target_id.is_empty() {
                continue;
            }
            if let Some(target_author) = comment_authors.get(&target_id)
                && target_author == &deletion_author
            {
                deleted.insert(target_id);
            }
        }
    }

    deleted
}

struct FlatComment {
    id: String,
    pubkey: String,
    kind: u16,
    content: String,
    created_at: u64,
    parent_id: Option<String>,
}

/// Builds a deterministic, cycle-safe, depth-capped comment tree for a video.
///
/// - Works without authentication (guests can read).
/// - Deduplicates events by event ID.
/// - Applies authorized self-deletions (`kind 5`) and ignores foreign deletions.
/// - Filters out muted authors (`mutes.is_muted`) and hard-blocked authors.
/// - Attaches orphan replies (missing/deleted/muted/blocked parent) as roots with
///   `missing_parent: true`.
/// - Breaks cyclic parent references deterministically without stack overflow.
/// - Caps recursion at `MAX_COMMENT_DEPTH`.
/// - Sorts roots newest-first and nested replies oldest-first (matching web).
pub fn build_comment_tree(
    video_ref: &VideoRef,
    events: &[Event],
    mutes: &MuteListState,
    blocked_pubkeys: &HashSet<String>,
) -> Vec<CommentNode> {
    let deleted_ids = collect_authorized_deletions(events);
    let blocked_normalized: HashSet<String> = blocked_pubkeys
        .iter()
        .map(|pk| normalize_hex(pk))
        .filter(|pk| !pk.is_empty())
        .collect();

    let mut by_id: HashMap<String, FlatComment> = HashMap::new();
    for event in events {
        let kind = event.kind.as_u16();
        if kind != KIND_COMMENT && kind != KIND_LEGACY_REPLY {
            continue;
        }

        let id = normalize_hex(&event.id.to_hex());
        if id.is_empty() || by_id.contains_key(&id) || deleted_ids.contains(&id) {
            continue;
        }

        let pubkey = normalize_hex(&event.pubkey.to_hex());
        if mutes.is_comment_muted(&id, &pubkey, &event.content)
            || blocked_normalized.contains(&pubkey)
        {
            continue;
        }

        let parent_id = parse_comment_parent_id(event, video_ref);
        by_id.insert(
            id.clone(),
            FlatComment {
                id,
                pubkey,
                kind,
                content: event.content.clone(),
                created_at: event.created_at.as_secs(),
                parent_id,
            },
        );
    }

    let mut children: HashMap<String, Vec<String>> = HashMap::new();
    let mut root_entries: Vec<(String, bool)> = Vec::new();

    for comment in by_id.values() {
        match &comment.parent_id {
            None => root_entries.push((comment.id.clone(), false)),
            Some(parent_id) if parent_id == &comment.id => {
                root_entries.push((comment.id.clone(), true));
            }
            Some(parent_id) if by_id.contains_key(parent_id) => {
                children
                    .entry(parent_id.clone())
                    .or_default()
                    .push(comment.id.clone());
            }
            Some(_) => {
                root_entries.push((comment.id.clone(), true));
            }
        }
    }

    // Sort roots newest-first, tie-breaking deterministically by ID.
    root_entries.sort_by(|(id_a, _), (id_b, _)| {
        let a = &by_id[id_a];
        let b = &by_id[id_b];
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });

    // Sort reply lists oldest-first, tie-breaking deterministically by ID.
    for kids in children.values_mut() {
        kids.sort_by(|id_a, id_b| {
            let a = &by_id[id_a];
            let b = &by_id[id_b];
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.id.cmp(&b.id))
        });
    }

    let mut visited: HashSet<String> = HashSet::new();
    let mut roots: Vec<CommentNode> = Vec::new();

    for (root_id, missing_parent) in root_entries {
        if !visited.contains(&root_id) {
            roots.push(build_node(
                &root_id,
                0,
                missing_parent,
                &by_id,
                &children,
                &mut visited,
            ));
        }
    }

    // Break any pure cycles whose members had no natural root.
    let mut remaining: Vec<String> = by_id
        .keys()
        .filter(|id| !visited.contains(*id))
        .cloned()
        .collect();
    remaining.sort_by(|id_a, id_b| {
        let a = &by_id[id_a];
        let b = &by_id[id_b];
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });

    for cycle_id in remaining {
        if !visited.contains(&cycle_id) {
            roots.push(build_node(
                &cycle_id,
                0,
                true,
                &by_id,
                &children,
                &mut visited,
            ));
        }
    }

    // Ensure final root order stays deterministic (newest-first) even if cycles were promoted.
    roots.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });

    roots
}

fn build_node(
    id: &str,
    depth: usize,
    missing_parent: bool,
    by_id: &HashMap<String, FlatComment>,
    children: &HashMap<String, Vec<String>>,
    visited: &mut HashSet<String>,
) -> CommentNode {
    visited.insert(id.to_string());
    let item = &by_id[id];

    let mut replies = Vec::new();
    if let Some(kids) = children.get(id) {
        if depth < MAX_COMMENT_DEPTH {
            for kid_id in kids {
                if !visited.contains(kid_id) {
                    replies.push(build_node(
                        kid_id,
                        depth + 1,
                        false,
                        by_id,
                        children,
                        visited,
                    ));
                }
            }
        } else {
            // Depth cap reached: mark descendants visited so they are not promoted as cycle roots.
            for kid_id in kids {
                mark_subtree_visited(kid_id, children, visited);
            }
        }
    }

    CommentNode {
        id: item.id.clone(),
        pubkey: item.pubkey.clone(),
        kind: item.kind,
        content: item.content.clone(),
        created_at: item.created_at,
        parent_id: item.parent_id.clone(),
        depth,
        replies,
        missing_parent,
    }
}

fn mark_subtree_visited(
    start_id: &str,
    children: &HashMap<String, Vec<String>>,
    visited: &mut HashSet<String>,
) {
    let mut stack = vec![start_id.to_string()];
    while let Some(current) = stack.pop() {
        if visited.insert(current.clone())
            && let Some(kids) = children.get(&current)
        {
            for kid in kids {
                if !visited.contains(kid) {
                    stack.push(kid.clone());
                }
            }
        }
    }
}

/// Key binding a comment draft strictly to account, video, and optional parent comment.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CommentDraftKey {
    pub owner_pubkey: String,
    pub video_key: String,
    pub parent_comment_id: Option<String>,
}

/// In-memory draft store isolated by `(owner_pubkey, video_key, parent_comment_id)`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommentDraftStore {
    drafts: HashMap<CommentDraftKey, String>,
}

impl CommentDraftStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get_draft(&self, key: &CommentDraftKey) -> &str {
        self.drafts.get(key).map(String::as_str).unwrap_or("")
    }

    pub fn set_draft(&mut self, key: CommentDraftKey, text: String) {
        if text.is_empty() {
            self.drafts.remove(&key);
        } else {
            self.drafts.insert(key, text);
        }
    }

    /// Clears the draft only if its current contents still equal `submitted_text`.
    /// Prevents a delayed send confirmation from wiping newer text typed during signing.
    pub fn clear_draft_if_unchanged(
        &mut self,
        key: &CommentDraftKey,
        submitted_text: &str,
    ) -> bool {
        if self.drafts.get(key).map(String::as_str) == Some(submitted_text) {
            self.drafts.remove(key);
            true
        } else {
            false
        }
    }

    pub fn clear_account(&mut self, owner_pubkey: &str) {
        self.drafts
            .retain(|key, _| !key.owner_pubkey.eq_ignore_ascii_case(owner_pubkey));
    }
}

/// Unsigned comment or legacy reply event ready to be handed to the NIP-46 signer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsignedComment {
    pub kind: u16,
    pub content: String,
    pub tags: Vec<Vec<String>>,
}

impl UnsignedComment {
    pub fn to_sign_request(
        &self,
        owner_pubkey: impl Into<String>,
        session_generation: u64,
    ) -> SignRequest {
        let action = if self.kind == KIND_LEGACY_REPLY {
            CommunityAction::LegacyReply
        } else {
            CommunityAction::Comment
        };
        SignRequest {
            action,
            expected_author_pubkey: owner_pubkey.into(),
            unsigned_kind: self.kind,
            unsigned_content: self.content.clone(),
            unsigned_tags: self.tags.clone(),
            session_generation,
        }
    }
}

fn build_video_root_tags(video_ref: &VideoRef) -> Vec<Vec<String>> {
    let mut tags = Vec::new();
    if let Some(address) = video_ref.address() {
        tags.push(vec!["A".to_string(), address, String::new()]);
    }
    tags.push(vec![
        "E".to_string(),
        video_ref.event_id.clone(),
        String::new(),
        video_ref.pubkey.clone(),
    ]);
    tags.push(vec!["K".to_string(), video_ref.kind.to_string()]);
    tags.push(vec![
        "P".to_string(),
        video_ref.pubkey.clone(),
        String::new(),
    ]);
    tags
}

/// Builds NIP-22 tags for a top-level comment on a video (matches web `buildTopLevelCommentTags`).
pub fn build_top_level_comment_tags(video_ref: &VideoRef) -> Vec<Vec<String>> {
    let mut tags = build_video_root_tags(video_ref);
    if let Some(address) = video_ref.address() {
        tags.push(vec!["a".to_string(), address, String::new()]);
    }
    tags.push(vec![
        "e".to_string(),
        video_ref.event_id.clone(),
        String::new(),
        video_ref.pubkey.clone(),
    ]);
    tags.push(vec!["k".to_string(), video_ref.kind.to_string()]);
    tags.push(vec![
        "p".to_string(),
        video_ref.pubkey.clone(),
        String::new(),
    ]);
    tags
}

/// Builds NIP-22 tags for a reply to an existing comment (matches web `buildCommentReplyTags`).
pub fn build_comment_reply_tags(video_ref: &VideoRef, parent: &CommentNode) -> Vec<Vec<String>> {
    let mut tags = build_video_root_tags(video_ref);
    tags.push(vec![
        "e".to_string(),
        parent.id.clone(),
        String::new(),
        parent.pubkey.clone(),
    ]);
    tags.push(vec!["k".to_string(), KIND_COMMENT.to_string()]);
    tags.push(vec!["p".to_string(), parent.pubkey.clone(), String::new()]);
    tags
}

/// Builds NIP-10 tags for a legacy kind-1 reply (matches web `buildLegacyReplyTags`).
pub fn build_legacy_reply_tags(video_ref: &VideoRef, parent: &CommentNode) -> Vec<Vec<String>> {
    vec![
        vec![
            "e".to_string(),
            video_ref.event_id.clone(),
            String::new(),
            "root".to_string(),
        ],
        vec![
            "e".to_string(),
            parent.id.clone(),
            String::new(),
            "reply".to_string(),
        ],
        vec!["p".to_string(), video_ref.pubkey.clone(), String::new()],
        vec!["p".to_string(), parent.pubkey.clone(), String::new()],
    ]
}

/// Builds an unsigned comment or reply event, rejecting blank/whitespace-only content.
pub fn build_comment_event(
    video_ref: &VideoRef,
    parent: Option<&CommentNode>,
    content: &str,
    legacy: bool,
) -> Result<UnsignedComment, &'static str> {
    if content.trim().is_empty() {
        return Err("empty_comment");
    }

    let (kind, tags) = match parent {
        None => (KIND_COMMENT, build_top_level_comment_tags(video_ref)),
        Some(node) if legacy => (KIND_LEGACY_REPLY, build_legacy_reply_tags(video_ref, node)),
        Some(node) => (KIND_COMMENT, build_comment_reply_tags(video_ref, node)),
    };

    Ok(UnsignedComment {
        kind,
        content: content.to_string(),
        tags,
    })
}

/// Merges a locally sent or relay-echoed comment event into `events` and rebuilds
/// the tree so send + relay echo always yield exactly one comment node.
pub fn merge_echo_comment(
    video_ref: &VideoRef,
    events: &[Event],
    echoed: Event,
    mutes: &MuteListState,
    blocked_pubkeys: &HashSet<String>,
) -> Vec<CommentNode> {
    let mut combined = Vec::with_capacity(events.len() + 1);
    combined.extend_from_slice(events);
    combined.push(echoed);
    build_comment_tree(video_ref, &combined, mutes, blocked_pubkeys)
}

#[cfg(test)]
#[path = "comments_tests.rs"]
mod tests;
