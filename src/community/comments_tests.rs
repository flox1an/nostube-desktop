use super::*;
use crate::video_ref::{KIND_ADDRESSABLE_VIDEO, KIND_REGULAR_VIDEO};
use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Tag, Timestamp};

fn signed_event(keys: &Keys, kind: u16, created_at: u64, tags: Vec<Tag>, content: &str) -> Event {
    EventBuilder::new(Kind::from_u16(kind), content)
        .tags(tags)
        .custom_created_at(Timestamp::from(created_at))
        .finalize(keys)
        .expect("sign test event")
}

fn tag(parts: &[&str]) -> Tag {
    Tag::parse(parts.iter().copied()).expect("parse tag")
}

fn nip22_top_level(keys: &Keys, video_ref: &VideoRef, created_at: u64, content: &str) -> Event {
    let mut tags = vec![
        tag(&[
            "E",
            &video_ref.event_id,
            "wss://relay.example",
            &video_ref.pubkey,
        ]),
        tag(&[
            "e",
            &video_ref.event_id,
            "wss://relay.example",
            &video_ref.pubkey,
        ]),
    ];
    if let Some(addr) = video_ref.address() {
        tags.push(tag(&["A", &addr, "wss://relay.example"]));
        tags.push(tag(&["a", &addr, "wss://relay.example"]));
    }
    signed_event(keys, KIND_COMMENT, created_at, tags, content)
}

fn nip22_reply(
    keys: &Keys,
    video_ref: &VideoRef,
    parent_id: &str,
    created_at: u64,
    content: &str,
) -> Event {
    let mut tags = vec![
        tag(&[
            "E",
            &video_ref.event_id,
            "wss://relay.example",
            &video_ref.pubkey,
        ]),
        tag(&["e", parent_id, "wss://relay.example", ""]),
    ];
    if let Some(addr) = video_ref.address() {
        tags.push(tag(&["A", &addr, "wss://relay.example"]));
    }
    signed_event(keys, KIND_COMMENT, created_at, tags, content)
}

fn filter_has_tag_values(filters: &[Filter], kind: u16, tag_key: &str, expected: &[&str]) -> bool {
    let expected_set: HashSet<&str> = expected.iter().copied().collect();
    filters.iter().any(|filter| {
        let value = serde_json::to_value(filter).expect("serialize filter");
        let kinds_match = value
            .get("kinds")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().any(|k| k.as_u64() == Some(kind as u64)))
            .unwrap_or(false);
        let tags_match = value
            .get(tag_key)
            .and_then(|v| v.as_array())
            .map(|arr| {
                let actual: HashSet<&str> = arr.iter().filter_map(|v| v.as_str()).collect();
                actual == expected_set
            })
            .unwrap_or(false);
        kinds_match && tags_match
    })
}

#[test]
fn filters_cover_regular_addressable_aliases_and_deletions() {
    let regular = VideoRef::new("ev-current", "creator", KIND_REGULAR_VIDEO, None)
        .with_aliases(["ev-old".to_string()]);
    let reg_filters = build_comment_filters(&regular);
    assert!(filter_has_tag_values(
        &reg_filters,
        KIND_LEGACY_REPLY,
        "#e",
        &["ev-current", "ev-old"]
    ));
    assert!(filter_has_tag_values(
        &reg_filters,
        KIND_COMMENT,
        "#E",
        &["ev-current", "ev-old"]
    ));
    assert!(filter_has_tag_values(
        &reg_filters,
        KIND_DELETION,
        "#k",
        &["1", "1111"]
    ));
    assert!(!reg_filters.iter().any(|f| {
        let v = serde_json::to_value(f).expect("serialize");
        v.get("#a").is_some() || v.get("#A").is_some()
    }));

    let addressable = VideoRef::new(
        "ev-v2",
        "creator",
        KIND_ADDRESSABLE_VIDEO,
        Some("episode-1".to_string()),
    )
    .with_aliases(["ev-v1".to_string()]);
    let addr_filters = build_comment_filters(&addressable);
    assert!(filter_has_tag_values(
        &addr_filters,
        KIND_LEGACY_REPLY,
        "#e",
        &["ev-v2", "ev-v1"]
    ));
    assert!(filter_has_tag_values(
        &addr_filters,
        KIND_COMMENT,
        "#E",
        &["ev-v2", "ev-v1"]
    ));
    assert!(filter_has_tag_values(
        &addr_filters,
        KIND_LEGACY_REPLY,
        "#a",
        &["34235:creator:episode-1"]
    ));
    assert!(filter_has_tag_values(
        &addr_filters,
        KIND_COMMENT,
        "#A",
        &["34235:creator:episode-1"]
    ));
    assert!(filter_has_tag_values(
        &addr_filters,
        KIND_DELETION,
        "#k",
        &["1", "1111"]
    ));
}

#[test]
fn addressable_and_regular_comments_incl_aliases_and_legacy_nip10() {
    let alice = Keys::generate();
    let bob = Keys::generate();
    let video = VideoRef::new(
        "vid-new",
        "creator",
        KIND_ADDRESSABLE_VIDEO,
        Some("demo".to_string()),
    )
    .with_aliases(["vid-old".to_string()]);

    // Top-level NIP-22 referencing the alias video event ID.
    let root_alias = signed_event(
        &alice,
        KIND_COMMENT,
        100,
        vec![
            tag(&["E", "vid-old", "", "creator"]),
            tag(&["e", "vid-old", "", "creator"]),
        ],
        "root on alias",
    );
    let root_alias_id = root_alias.id.to_hex();

    // Reply to that root comment.
    let reply = nip22_reply(&bob, &video, &root_alias_id, 110, "nice!");

    // Legacy NIP-10 top-level (root marker only) and reply (reply marker).
    let legacy_root = signed_event(
        &alice,
        KIND_LEGACY_REPLY,
        120,
        vec![tag(&["e", "vid-new", "", "root"])],
        "legacy top level",
    );
    let legacy_root_id = legacy_root.id.to_hex();
    let legacy_reply = signed_event(
        &bob,
        KIND_LEGACY_REPLY,
        130,
        vec![
            tag(&["e", "vid-new", "", "root"]),
            tag(&["e", &legacy_root_id, "", "reply"]),
        ],
        "legacy reply",
    );

    let tree = build_comment_tree(
        &video,
        &[root_alias, reply, legacy_root, legacy_reply],
        &MuteListState::guest(),
        &HashSet::new(),
    );

    assert_eq!(tree.len(), 2);
    // Roots sorted newest first: legacy_root (120) before root_alias (100).
    assert_eq!(tree[0].content, "legacy top level");
    assert_eq!(tree[0].depth, 0);
    assert!(!tree[0].missing_parent);
    assert_eq!(tree[0].replies.len(), 1);
    assert_eq!(tree[0].replies[0].content, "legacy reply");
    assert_eq!(tree[0].replies[0].depth, 1);

    assert_eq!(tree[1].content, "root on alias");
    assert_eq!(tree[1].depth, 0);
    assert!(!tree[1].missing_parent);
    assert_eq!(tree[1].replies.len(), 1);
    assert_eq!(tree[1].replies[0].content, "nice!");
    assert_eq!(tree[1].replies[0].depth, 1);
}

#[test]
fn missing_parent_attaches_orphan_safely_at_root() {
    let alice = Keys::generate();
    let video = VideoRef::new("vid-1", "creator", KIND_REGULAR_VIDEO, None);
    let orphan = nip22_reply(&alice, &video, "does-not-exist", 200, "orphan reply");

    let tree = build_comment_tree(&video, &[orphan], &MuteListState::guest(), &HashSet::new());

    assert_eq!(tree.len(), 1);
    assert_eq!(tree[0].content, "orphan reply");
    assert_eq!(tree[0].depth, 0);
    assert!(tree[0].missing_parent);
    assert_eq!(tree[0].parent_id.as_deref(), Some("does-not-exist"));
}

#[test]
fn cyclic_references_terminate_without_losing_comments() {
    let alice = Keys::generate();
    let bob = Keys::generate();
    let video = VideoRef::new("vid-cyc", "creator", KIND_REGULAR_VIDEO, None);

    // Construct a two-node cycle via raw JSON since event IDs depend on tags.
    let id_a = "1111111111111111111111111111111111111111111111111111111111111111";
    let id_b = "2222222222222222222222222222222222222222222222222222222222222222";
    let sig = "00".repeat(64);
    let make_raw = |id: &str, pk: &str, created_at: u64, parent: &str, content: &str| -> Event {
        let json = serde_json::json!({
            "id": id,
            "pubkey": pk,
            "created_at": created_at,
            "kind": KIND_COMMENT,
            "tags": [["E", "vid-cyc"], ["e", parent]],
            "content": content,
            "sig": sig,
        });
        serde_json::from_value(json).expect("deserialize raw cycle event")
    };

    let a = make_raw(id_a, &alice.public_key().to_hex(), 300, id_b, "cycle A");
    let b = make_raw(id_b, &bob.public_key().to_hex(), 250, id_a, "cycle B");

    let tree = build_comment_tree(&video, &[a, b], &MuteListState::guest(), &HashSet::new());

    assert_eq!(tree.len(), 1);
    assert_eq!(tree[0].id, id_a);
    assert!(tree[0].missing_parent);
    assert_eq!(tree[0].depth, 0);
    assert_eq!(tree[0].replies.len(), 1);
    assert_eq!(tree[0].replies[0].id, id_b);
    assert_eq!(tree[0].replies[0].depth, 1);
    assert!(tree[0].replies[0].replies.is_empty());
}

#[test]
fn foreign_deletion_ignored_and_own_deletion_applied() {
    let alice = Keys::generate();
    let attacker = Keys::generate();
    let video = VideoRef::new("vid-del", "creator", KIND_REGULAR_VIDEO, None);

    let alice_comment = nip22_top_level(&alice, &video, 100, "keep me");
    let alice_comment_id = alice_comment.id.to_hex();
    let alice_deleted = nip22_top_level(&alice, &video, 105, "delete me");
    let alice_deleted_id = alice_deleted.id.to_hex();

    // Foreign deletion targeting alice's first comment must be ignored.
    let foreign_delete = signed_event(
        &attacker,
        KIND_DELETION,
        110,
        vec![tag(&["e", &alice_comment_id]), tag(&["k", "1111"])],
        "forged deletion",
    );
    // Self-deletion targeting alice's second comment must be applied.
    let own_delete = signed_event(
        &alice,
        KIND_DELETION,
        115,
        vec![tag(&["e", &alice_deleted_id]), tag(&["k", "1111"])],
        "self deletion",
    );

    let tree = build_comment_tree(
        &video,
        &[alice_comment, alice_deleted, foreign_delete, own_delete],
        &MuteListState::guest(),
        &HashSet::new(),
    );

    assert_eq!(tree.len(), 1);
    assert_eq!(tree[0].id, alice_comment_id);
    assert_eq!(tree[0].content, "keep me");
}

#[test]
fn muted_and_blocked_authors_and_duplicates_are_filtered() {
    let alice = Keys::generate();
    let muted = Keys::generate();
    let blocked = Keys::generate();
    let video = VideoRef::new("vid-mod", "creator", KIND_REGULAR_VIDEO, None);

    let good = nip22_top_level(&alice, &video, 100, "visible");
    let good_dup = good.clone();
    let from_muted = nip22_top_level(&muted, &video, 110, "muted spam");
    let from_blocked = nip22_top_level(&blocked, &video, 120, "blocked spam");

    let mut mutes = MuteListState::guest();
    mutes.mute_local(&muted.public_key().to_hex());

    let mut blocked_set = HashSet::new();
    blocked_set.insert(blocked.public_key().to_hex());

    let tree = build_comment_tree(
        &video,
        &[good, good_dup, from_muted, from_blocked],
        &mutes,
        &blocked_set,
    );

    assert_eq!(tree.len(), 1);
    assert_eq!(tree[0].content, "visible");
}

#[test]
fn depth_cap_stops_recursion_without_promoting_deep_nodes_to_roots() {
    let alice = Keys::generate();
    let video = VideoRef::new("vid-deep", "creator", KIND_REGULAR_VIDEO, None);

    let mut events = Vec::new();
    let root = nip22_top_level(&alice, &video, 1, "level 0");
    let mut parent_id = root.id.to_hex();
    events.push(root);

    for level in 1..=(MAX_COMMENT_DEPTH + 3) {
        let reply = nip22_reply(&alice, &video, &parent_id, level as u64 + 1, "nested");
        parent_id = reply.id.to_hex();
        events.push(reply);
    }

    let tree = build_comment_tree(&video, &events, &MuteListState::guest(), &HashSet::new());
    assert_eq!(tree.len(), 1);

    let mut cursor = &tree[0];
    let mut max_depth = cursor.depth;
    while let Some(next) = cursor.replies.first() {
        max_depth = next.depth;
        cursor = next;
    }
    assert_eq!(max_depth, MAX_COMMENT_DEPTH);
}

#[test]
fn fast_video_switch_drops_stale_comment_results() {
    let mut state = VideoCommentsState::new("video-a", 1);
    let gen_a = state.generation;
    let gen_b = state.switch_video("video-b");
    assert!(gen_b > gen_a);
    assert!(state.tree.is_empty());

    let stale_node = CommentNode {
        id: "stale".to_string(),
        pubkey: "alice".to_string(),
        kind: KIND_COMMENT,
        content: "from video A".to_string(),
        created_at: 10,
        parent_id: None,
        depth: 0,
        replies: Vec::new(),
        missing_parent: false,
    };
    assert!(!state.apply_if_current("video-a", gen_a, vec![stale_node.clone()]));
    assert!(!state.apply_if_current("video-b", gen_a, vec![stale_node]));
    assert!(state.tree.is_empty());

    let fresh_node = CommentNode {
        id: "fresh".to_string(),
        pubkey: "bob".to_string(),
        kind: KIND_COMMENT,
        content: "from video B".to_string(),
        created_at: 20,
        parent_id: None,
        depth: 0,
        replies: Vec::new(),
        missing_parent: false,
    };
    assert!(state.apply_if_current("video-b", gen_b, vec![fresh_node]));
    assert_eq!(state.tree.len(), 1);
    assert_eq!(state.tree[0].id, "fresh");
}

fn make_comment_node(id: &str, pubkey: &str, kind: u16) -> CommentNode {
    CommentNode {
        id: id.to_string(),
        pubkey: pubkey.to_string(),
        kind,
        content: "parent".to_string(),
        created_at: 100,
        parent_id: None,
        depth: 0,
        replies: Vec::new(),
        missing_parent: false,
    }
}

#[test]
fn top_level_nip22_comment_tags_addressable_and_regular() {
    let regular = VideoRef::new("vid-reg", "creator-pk", KIND_REGULAR_VIDEO, None);
    assert_eq!(
        build_top_level_comment_tags(&regular),
        vec![
            vec!["E", "vid-reg", "", "creator-pk"],
            vec!["K", "21"],
            vec!["P", "creator-pk", ""],
            vec!["e", "vid-reg", "", "creator-pk"],
            vec!["k", "21"],
            vec!["p", "creator-pk", ""],
        ]
    );

    let addressable = VideoRef::new(
        "vid-addr",
        "creator-pk",
        KIND_ADDRESSABLE_VIDEO,
        Some("ep-1".to_string()),
    );
    assert_eq!(
        build_top_level_comment_tags(&addressable),
        vec![
            vec!["A", "34235:creator-pk:ep-1", ""],
            vec!["E", "vid-addr", "", "creator-pk"],
            vec!["K", "34235"],
            vec!["P", "creator-pk", ""],
            vec!["a", "34235:creator-pk:ep-1", ""],
            vec!["e", "vid-addr", "", "creator-pk"],
            vec!["k", "34235"],
            vec!["p", "creator-pk", ""],
        ]
    );
}

#[test]
fn nested_nip22_and_legacy_nip10_reply_tags_and_sign_request() {
    let video = VideoRef::new(
        "vid-addr",
        "creator-pk",
        KIND_ADDRESSABLE_VIDEO,
        Some("ep-1".to_string()),
    );
    let parent = make_comment_node("parent-id", "alice-pk", KIND_COMMENT);

    let nip22 = build_comment_event(&video, Some(&parent), "great point", false)
        .expect("valid NIP-22 reply");
    assert_eq!(nip22.kind, KIND_COMMENT);
    assert_eq!(
        nip22.tags,
        vec![
            vec!["A", "34235:creator-pk:ep-1", ""],
            vec!["E", "vid-addr", "", "creator-pk"],
            vec!["K", "34235"],
            vec!["P", "creator-pk", ""],
            vec!["e", "parent-id", "", "alice-pk"],
            vec!["k", "1111"],
            vec!["p", "alice-pk", ""],
        ]
    );
    let req22 = nip22.to_sign_request("bob-pk", 7);
    assert_eq!(req22.action, CommunityAction::Comment);
    assert_eq!(req22.expected_author_pubkey, "bob-pk");
    assert_eq!(req22.unsigned_kind, KIND_COMMENT);
    assert_eq!(req22.unsigned_content, "great point");
    assert_eq!(req22.session_generation, 7);

    let legacy_parent = make_comment_node("legacy-id", "carol-pk", KIND_LEGACY_REPLY);
    let legacy = build_comment_event(&video, Some(&legacy_parent), "legacy reply", true)
        .expect("valid legacy reply");
    assert_eq!(legacy.kind, KIND_LEGACY_REPLY);
    assert_eq!(
        legacy.tags,
        vec![
            vec!["e", "vid-addr", "", "root"],
            vec!["e", "legacy-id", "", "reply"],
            vec!["p", "creator-pk", ""],
            vec!["p", "carol-pk", ""],
        ]
    );
    let req_legacy = legacy.to_sign_request("bob-pk", 8);
    assert_eq!(req_legacy.action, CommunityAction::LegacyReply);
    assert_eq!(req_legacy.unsigned_kind, KIND_LEGACY_REPLY);
    assert_eq!(req_legacy.session_generation, 8);
}

#[test]
fn blank_and_whitespace_comment_input_is_rejected() {
    let video = VideoRef::new("vid-1", "creator-pk", KIND_REGULAR_VIDEO, None);
    let parent = make_comment_node("parent-id", "alice-pk", KIND_COMMENT);
    assert_eq!(
        build_comment_event(&video, None, "", false),
        Err("empty_comment")
    );
    assert_eq!(
        build_comment_event(&video, None, "   \n\t  ", false),
        Err("empty_comment")
    );
    assert_eq!(
        build_comment_event(&video, Some(&parent), "  ", true),
        Err("empty_comment")
    );
}

#[test]
fn draft_store_preserves_on_rejection_and_ignores_stale_clear() {
    let mut store = CommentDraftStore::new();
    let key = CommentDraftKey {
        owner_pubkey: "alice".to_string(),
        video_key: "vid-1".to_string(),
        parent_comment_id: None,
    };

    store.set_draft(key.clone(), "first draft".to_string());
    // Rejection/cancellation does not call clear_draft_if_unchanged -> draft preserved.
    assert_eq!(store.get_draft(&key), "first draft");

    // User edits draft while signing is still in flight.
    store.set_draft(key.clone(), "new draft typed during signing".to_string());
    assert!(!store.clear_draft_if_unchanged(&key, "first draft"));
    assert_eq!(store.get_draft(&key), "new draft typed during signing");

    // Once the matching text completes, it clears cleanly.
    assert!(store.clear_draft_if_unchanged(&key, "new draft typed during signing"));
    assert_eq!(store.get_draft(&key), "");
}

#[test]
fn draft_store_isolates_accounts_videos_and_parents() {
    let mut store = CommentDraftStore::new();
    let alice_v1_root = CommentDraftKey {
        owner_pubkey: "alice".to_string(),
        video_key: "vid-1".to_string(),
        parent_comment_id: None,
    };
    let alice_v1_reply = CommentDraftKey {
        owner_pubkey: "alice".to_string(),
        video_key: "vid-1".to_string(),
        parent_comment_id: Some("comment-a".to_string()),
    };
    let alice_v2_root = CommentDraftKey {
        owner_pubkey: "alice".to_string(),
        video_key: "vid-2".to_string(),
        parent_comment_id: None,
    };
    let bob_v1_root = CommentDraftKey {
        owner_pubkey: "bob".to_string(),
        video_key: "vid-1".to_string(),
        parent_comment_id: None,
    };

    store.set_draft(alice_v1_root.clone(), "alice v1 root".to_string());
    store.set_draft(alice_v1_reply.clone(), "alice v1 reply".to_string());
    store.set_draft(alice_v2_root.clone(), "alice v2 root".to_string());
    store.set_draft(bob_v1_root.clone(), "bob v1 root".to_string());

    assert_eq!(store.get_draft(&alice_v1_root), "alice v1 root");
    assert_eq!(store.get_draft(&alice_v1_reply), "alice v1 reply");
    assert_eq!(store.get_draft(&alice_v2_root), "alice v2 root");
    assert_eq!(store.get_draft(&bob_v1_root), "bob v1 root");

    store.clear_account("alice");
    assert_eq!(store.get_draft(&alice_v1_root), "");
    assert_eq!(store.get_draft(&alice_v1_reply), "");
    assert_eq!(store.get_draft(&alice_v2_root), "");
    assert_eq!(store.get_draft(&bob_v1_root), "bob v1 root");
}

#[test]
fn send_and_relay_echo_yield_exactly_one_comment() {
    let alice = Keys::generate();
    let video = VideoRef::new("vid-echo", "creator", KIND_REGULAR_VIDEO, None);
    let unsigned =
        build_comment_event(&video, None, "hello echo", false).expect("valid top-level comment");
    let tags: Vec<Tag> = unsigned
        .tags
        .iter()
        .map(|parts| Tag::parse(parts.iter().map(String::as_str)).expect("parse tag"))
        .collect();
    let sent = signed_event(&alice, unsigned.kind, 500, tags, &unsigned.content);
    let echo = sent.clone();

    let tree = merge_echo_comment(
        &video,
        std::slice::from_ref(&sent),
        echo,
        &MuteListState::guest(),
        &HashSet::new(),
    );
    assert_eq!(tree.len(), 1);
    assert_eq!(tree[0].id, sent.id.to_hex());
    assert_eq!(tree[0].content, "hello echo");
}
