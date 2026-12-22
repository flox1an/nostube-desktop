use super::*;
use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Kind, Tag, Timestamp};

fn signed_event(keys: &Keys, kind: u16, created_at: u64, tags: Vec<Tag>) -> Event {
    EventBuilder::new(Kind::from_u16(kind), "")
        .tags(tags)
        .custom_created_at(Timestamp::from_secs(created_at))
        .finalize(keys)
        .expect("sign event")
}

fn p_tag(pubkey: &str) -> Tag {
    Tag::parse(vec!["p".to_string(), pubkey.to_string()]).expect("p tag")
}

fn p_tag_with_relay(pubkey: &str, relay: &str) -> Tag {
    Tag::parse(vec!["p".to_string(), pubkey.to_string(), relay.to_string()]).expect("p tag")
}

#[test]
fn guest_state_has_no_owner_or_event() {
    let snapshot = FollowsSnapshot::guest();
    assert_eq!(snapshot.status, FollowsStatus::Guest);
    assert!(snapshot.owner_pubkey.is_empty());
    assert!(snapshot.raw_event.is_none());
    assert!(snapshot.followed_pubkeys.is_empty());
    assert!(snapshot.channels.is_empty());
    assert_eq!(snapshot.created_at, None);
}

#[test]
fn status_variants_are_distinguishable() {
    let owner_keys = Keys::generate();
    let owner = owner_keys.public_key().to_hex();
    let target = Keys::generate().public_key().to_hex();

    let unknown = parse_follow_set_events(&owner, &[]);
    assert_eq!(unknown.status, FollowsStatus::Unknown);
    assert!(unknown.raw_event.is_none());
    assert_eq!(unknown.created_at, None);

    let empty_ev = signed_event(&owner_keys, KIND_MEDIA_FOLLOW_SET, 100, vec![]);
    let empty = parse_follow_set_events(&owner, std::slice::from_ref(&empty_ev));
    assert_eq!(empty.status, FollowsStatus::Empty);
    assert_eq!(empty.raw_event.as_ref().map(|e| e.id), Some(empty_ev.id));
    assert_eq!(empty.created_at, Some(100));

    let loaded_ev = signed_event(
        &owner_keys,
        KIND_MEDIA_FOLLOW_SET,
        200,
        vec![p_tag(&target)],
    );
    let loaded = parse_follow_set_events(&owner, std::slice::from_ref(&loaded_ev));
    assert_eq!(loaded.status, FollowsStatus::Loaded);
    assert_eq!(loaded.raw_event.as_ref().map(|e| e.id), Some(loaded_ev.id));
    assert_eq!(loaded.followed_pubkeys, vec![target.clone()]);
    assert_eq!(loaded.created_at, Some(200));
    assert!(is_following(&loaded, &target));

    let error = FollowsSnapshot::error(&owner, "relay timeout");
    assert_eq!(
        error.status,
        FollowsStatus::Error("relay timeout".to_string())
    );
    assert!(error.raw_event.is_none());
}

#[test]
fn newest_revision_from_multiple_relays_wins() {
    let owner_keys = Keys::generate();
    let owner = owner_keys.public_key().to_hex();
    let pk_a = Keys::generate().public_key().to_hex();
    let pk_b = Keys::generate().public_key().to_hex();

    let older = signed_event(&owner_keys, KIND_MEDIA_FOLLOW_SET, 1000, vec![p_tag(&pk_a)]);
    let newer = signed_event(
        &owner_keys,
        KIND_MEDIA_FOLLOW_SET,
        1005,
        vec![p_tag_with_relay(&pk_b, "wss://relay.example")],
    );

    let snapshot = parse_follow_set_events(&owner, &[older, newer.clone()]);
    assert_eq!(snapshot.status, FollowsStatus::Loaded);
    assert_eq!(snapshot.raw_event.as_ref().map(|e| e.id), Some(newer.id));
    assert_eq!(snapshot.followed_pubkeys, vec![pk_b.clone()]);
    assert_eq!(snapshot.created_at, Some(1005));
    assert!(!is_following(&snapshot, &pk_a));
    assert!(is_following(&snapshot, &pk_b));
}

#[test]
fn empty_newest_revision_does_not_fall_back_to_older_non_empty() {
    let owner_keys = Keys::generate();
    let owner = owner_keys.public_key().to_hex();
    let pk_a = Keys::generate().public_key().to_hex();

    let older_non_empty =
        signed_event(&owner_keys, KIND_MEDIA_FOLLOW_SET, 1000, vec![p_tag(&pk_a)]);
    let newer_empty = signed_event(&owner_keys, KIND_MEDIA_FOLLOW_SET, 1001, vec![]);

    let snapshot = parse_follow_set_events(&owner, &[older_non_empty, newer_empty.clone()]);
    assert_eq!(snapshot.status, FollowsStatus::Empty);
    assert_eq!(
        snapshot.raw_event.as_ref().map(|e| e.id),
        Some(newer_empty.id)
    );
    assert!(snapshot.followed_pubkeys.is_empty());
    assert!(snapshot.channels.is_empty());
    assert_eq!(snapshot.created_at, Some(1001));
}

#[test]
fn duplicate_and_uppercase_p_tags_are_normalized_and_deduplicated_in_order() {
    let owner_keys = Keys::generate();
    let owner = owner_keys.public_key().to_hex();
    let pk_a = Keys::generate().public_key().to_hex();
    let pk_b = Keys::generate().public_key().to_hex();
    let pk_a_upper = pk_a.to_ascii_uppercase();

    let event = signed_event(
        &owner_keys,
        KIND_MEDIA_FOLLOW_SET,
        500,
        vec![
            p_tag(&pk_a_upper),
            p_tag("not-a-hex-pubkey"),
            p_tag(&pk_b),
            p_tag(&pk_a),
        ],
    );

    let snapshot = parse_follow_set_events(&owner, &[event]);
    assert_eq!(snapshot.status, FollowsStatus::Loaded);
    assert_eq!(snapshot.followed_pubkeys, vec![pk_a.clone(), pk_b.clone()]);
    assert_eq!(snapshot.channels.len(), 2);
    assert!(is_following(&snapshot, &pk_a_upper));
    assert!(!is_following(&snapshot, "invalid"));
}

#[test]
fn apply_profiles_enriches_known_and_keeps_missing_channels() {
    let owner_keys = Keys::generate();
    let owner = owner_keys.public_key().to_hex();
    let pk_known = Keys::generate().public_key().to_hex();
    let pk_missing = Keys::generate().public_key().to_hex();

    let event = signed_event(
        &owner_keys,
        KIND_MEDIA_FOLLOW_SET,
        600,
        vec![p_tag(&pk_known), p_tag(&pk_missing)],
    );
    let mut snapshot = parse_follow_set_events(&owner, &[event]);

    let mut profiles = HashMap::new();
    profiles.insert(
        pk_known.clone(),
        AuthorProfile {
            pubkey: pk_known.clone(),
            display_name: Some("Alice Video".to_string()),
            picture: Some("  https://example.com/alice.png  ".to_string()),
            ..AuthorProfile::default()
        },
    );

    apply_profiles_to_follows(&mut snapshot, &profiles);

    assert_eq!(snapshot.channels.len(), 2);
    assert_eq!(
        snapshot.channels[0].display_name.as_deref(),
        Some("Alice Video")
    );
    assert_eq!(
        snapshot.channels[0].picture.as_deref(),
        Some("https://example.com/alice.png")
    );
    assert_eq!(snapshot.channels[1].pubkey, pk_missing);
    assert_eq!(snapshot.channels[1].display_name, None);
    assert_eq!(snapshot.channels[1].picture, None);
}

#[test]
fn kind_3_contacts_are_ignored() {
    let owner_keys = Keys::generate();
    let owner = owner_keys.public_key().to_hex();
    let pk_a = Keys::generate().public_key().to_hex();

    let kind3 = signed_event(&owner_keys, KIND_CONTACTS, 9999, vec![p_tag(&pk_a)]);
    let snapshot = parse_follow_set_events(&owner, &[kind3]);

    assert_eq!(snapshot.status, FollowsStatus::Unknown);
    assert!(snapshot.raw_event.is_none());
    assert!(snapshot.followed_pubkeys.is_empty());
}

#[test]
fn foreign_author_events_are_ignored() {
    let owner_keys = Keys::generate();
    let foreign_keys = Keys::generate();
    let owner = owner_keys.public_key().to_hex();
    let pk_a = Keys::generate().public_key().to_hex();

    let foreign = signed_event(
        &foreign_keys,
        KIND_MEDIA_FOLLOW_SET,
        9999,
        vec![p_tag(&pk_a)],
    );
    let snapshot = parse_follow_set_events(&owner, &[foreign]);

    assert_eq!(snapshot.status, FollowsStatus::Unknown);
    assert!(snapshot.raw_event.is_none());
    assert!(snapshot.followed_pubkeys.is_empty());
}

fn signed_event_with_content(
    keys: &Keys,
    kind: u16,
    created_at: u64,
    content: &str,
    tags: Vec<Tag>,
) -> Event {
    EventBuilder::new(Kind::from_u16(kind), content)
        .tags(tags)
        .custom_created_at(Timestamp::from_secs(created_at))
        .finalize(keys)
        .expect("sign event")
}

#[test]
fn refuses_mutation_when_baseline_is_not_confirmed() {
    let owner = Keys::generate().public_key().to_hex();
    let target = Keys::generate().public_key().to_hex();

    let unconfirmed = [
        FollowsSnapshot::guest(),
        FollowsSnapshot::unknown(&owner),
        FollowsSnapshot::loading(&owner),
        FollowsSnapshot::error(&owner, "relay timeout"),
    ];

    for snapshot in unconfirmed {
        assert_eq!(
            build_follow_set_update(&snapshot, FollowChange::Follow(target.clone())),
            Err(FollowUpdateError::UnknownBaseline)
        );
        assert_eq!(
            build_follow_set_update(&snapshot, FollowChange::Unfollow(target.clone())),
            Err(FollowUpdateError::UnknownBaseline)
        );
        assert_eq!(
            build_follow_set_update(&snapshot, FollowChange::FollowBatch(vec![target.clone()])),
            Err(FollowUpdateError::UnknownBaseline)
        );
    }
}

#[test]
fn first_confirmed_empty_list_allows_following_channel() {
    let owner_keys = Keys::generate();
    let owner = owner_keys.public_key().to_hex();
    let target = Keys::generate().public_key().to_hex();
    let target_upper = target.to_ascii_uppercase();

    let empty_ev = signed_event(&owner_keys, KIND_MEDIA_FOLLOW_SET, 100, vec![]);
    let snapshot = parse_follow_set_events(&owner, &[empty_ev]);
    assert_eq!(snapshot.status, FollowsStatus::Empty);

    let unsigned = build_follow_set_update(&snapshot, FollowChange::Follow(target_upper))
        .expect("build update from confirmed empty list");
    assert_eq!(unsigned.kind, KIND_MEDIA_FOLLOW_SET);
    assert_eq!(unsigned.content, "");
    assert_eq!(unsigned.tags, vec![vec!["p".to_string(), target.clone()]]);

    let req = unsigned.to_sign_request(&owner, 7);
    assert_eq!(req.action, CommunityAction::FollowSet);
    assert_eq!(req.expected_author_pubkey, owner);
    assert_eq!(req.unsigned_kind, KIND_MEDIA_FOLLOW_SET);
    assert_eq!(req.unsigned_tags, unsigned.tags);
    assert_eq!(req.session_generation, 7);

    // Also allow confirmed Empty snapshot without raw_event.
    let confirmed_empty_no_raw = FollowsSnapshot {
        owner_pubkey: owner.clone(),
        raw_event: None,
        followed_pubkeys: Vec::new(),
        channels: Vec::new(),
        status: FollowsStatus::Empty,
        created_at: None,
    };
    let unsigned_no_raw = build_follow_set_update(
        &confirmed_empty_no_raw,
        FollowChange::Follow(target.clone()),
    )
    .expect("build update from empty snapshot without raw event");
    assert_eq!(unsigned_no_raw.content, "");
    assert_eq!(
        unsigned_no_raw.tags,
        vec![vec!["p".to_string(), target.clone()]]
    );
}

#[test]
fn unfollow_preserves_other_p_tags_non_p_tags_and_content_verbatim() {
    let owner_keys = Keys::generate();
    let owner = owner_keys.public_key().to_hex();
    let pk_keep = Keys::generate().public_key().to_hex();
    let pk_remove = Keys::generate().public_key().to_hex();
    let encrypted_content = "nip44:keep-this-content-verbatim==";

    let t_tag = Tag::parse(vec!["t".to_string(), "video".to_string()]).expect("t tag");
    let alt_tag =
        Tag::parse(vec!["alt".to_string(), "Media follow list".to_string()]).expect("alt tag");

    let ev = signed_event_with_content(
        &owner_keys,
        KIND_MEDIA_FOLLOW_SET,
        500,
        encrypted_content,
        vec![
            alt_tag,
            p_tag_with_relay(&pk_keep, "wss://relay.example"),
            t_tag,
            p_tag(&pk_remove),
        ],
    );
    let snapshot = parse_follow_set_events(&owner, &[ev]);

    let unsigned = build_follow_set_update(
        &snapshot,
        FollowChange::Unfollow(pk_remove.to_ascii_uppercase()),
    )
    .expect("unfollow update");

    assert_eq!(unsigned.kind, KIND_MEDIA_FOLLOW_SET);
    assert_eq!(unsigned.content, encrypted_content);
    assert_eq!(
        unsigned.tags,
        vec![
            vec!["alt".to_string(), "Media follow list".to_string()],
            vec!["p".to_string(), pk_keep, "wss://relay.example".to_string()],
            vec!["t".to_string(), "video".to_string()],
        ]
    );
}

#[test]
fn externally_added_person_in_newer_revision_is_preserved() {
    let owner_keys = Keys::generate();
    let owner = owner_keys.public_key().to_hex();
    let pk_original = Keys::generate().public_key().to_hex();
    let pk_external = Keys::generate().public_key().to_hex();
    let pk_new = Keys::generate().public_key().to_hex();

    let older = signed_event(
        &owner_keys,
        KIND_MEDIA_FOLLOW_SET,
        1000,
        vec![p_tag(&pk_original)],
    );
    let newer_external = signed_event_with_content(
        &owner_keys,
        KIND_MEDIA_FOLLOW_SET,
        1010,
        "external-content",
        vec![p_tag(&pk_original), p_tag(&pk_external)],
    );

    let (rebuilt_snapshot, unsigned) = merge_and_rebuild_follow_set(
        &owner,
        &[older, newer_external.clone()],
        FollowChange::Follow(pk_new.clone()),
    )
    .expect("merge and rebuild");

    assert_eq!(
        rebuilt_snapshot.raw_event.as_ref().map(|e| e.id),
        Some(newer_external.id)
    );
    assert_eq!(unsigned.content, "external-content");
    assert_eq!(
        unsigned.tags,
        vec![
            vec!["p".to_string(), pk_original],
            vec!["p".to_string(), pk_external],
            vec!["p".to_string(), pk_new],
        ]
    );
}

#[test]
fn rejected_signature_leaves_snapshot_untouched() {
    use crate::community::delivery::{DeliveryTracker, OperationPhase};
    use crate::nip46::SignOutcome;

    let owner_keys = Keys::generate();
    let owner = owner_keys.public_key().to_hex();
    let pk_existing = Keys::generate().public_key().to_hex();
    let pk_new = Keys::generate().public_key().to_hex();

    let ev = signed_event(
        &owner_keys,
        KIND_MEDIA_FOLLOW_SET,
        300,
        vec![p_tag(&pk_existing)],
    );
    let snapshot = parse_follow_set_events(&owner, std::slice::from_ref(&ev));
    let _unsigned = build_follow_set_update(&snapshot, FollowChange::Follow(pk_new.clone()))
        .expect("build update");

    let mut tracker = DeliveryTracker::new();
    let key = format!("follow:{owner}");
    assert!(tracker.begin_signing(&key, CommunityAction::FollowSet, 1));
    tracker.apply_sign_outcome_failure(
        &key,
        &SignOutcome::Rejected {
            reason: "user rejected".to_string(),
        },
    );

    assert_eq!(
        tracker.get(&key).unwrap().phase,
        OperationPhase::Rejected {
            reason: "user rejected".to_string()
        }
    );
    assert_eq!(snapshot.raw_event.as_ref().map(|e| e.id), Some(ev.id));
    assert_eq!(snapshot.followed_pubkeys, vec![pk_existing]);
    assert!(!is_following(&snapshot, &pk_new));
}

#[test]
fn double_click_prevented_by_delivery_tracker_key() {
    use crate::community::delivery::DeliveryTracker;

    let owner = Keys::generate().public_key().to_hex();
    let key = format!("follow:{owner}");
    let mut tracker = DeliveryTracker::new();

    assert!(tracker.begin_signing(&key, CommunityAction::FollowSet, 4));
    assert!(!tracker.begin_signing(&key, CommunityAction::FollowSet, 4));
}

#[test]
fn kind_3_remains_completely_untouched() {
    let owner_keys = Keys::generate();
    let owner = owner_keys.public_key().to_hex();
    let pk_contact = Keys::generate().public_key().to_hex();
    let pk_media = Keys::generate().public_key().to_hex();

    let kind3 = signed_event(&owner_keys, KIND_CONTACTS, 9000, vec![p_tag(&pk_contact)]);
    let kind10020 = signed_event(&owner_keys, KIND_MEDIA_FOLLOW_SET, 100, vec![]);

    let (snapshot, unsigned) = merge_and_rebuild_follow_set(
        &owner,
        &[kind3.clone(), kind10020],
        FollowChange::Follow(pk_media.clone()),
    )
    .expect("rebuild kind 10020 only");

    assert_eq!(unsigned.kind, KIND_MEDIA_FOLLOW_SET);
    assert_ne!(unsigned.kind, KIND_CONTACTS);
    assert_eq!(unsigned.tags, vec![vec!["p".to_string(), pk_media.clone()]]);
    assert!(!is_following(&snapshot, &pk_contact));

    // Applying a kind 3 event as confirmed must be rejected.
    let mut mutable_snapshot = snapshot;
    assert!(!apply_confirmed_follow_event(&mut mutable_snapshot, &kind3));
    assert!(!is_following(&mutable_snapshot, &pk_contact));

    // Applying a matching kind 10020 event succeeds and updates snapshot.
    let confirmed_10020 = signed_event(
        &owner_keys,
        KIND_MEDIA_FOLLOW_SET,
        200,
        vec![p_tag(&pk_media)],
    );
    assert!(apply_confirmed_follow_event(
        &mut mutable_snapshot,
        &confirmed_10020
    ));
    assert!(is_following(&mutable_snapshot, &pk_media));
    assert_eq!(
        mutable_snapshot.raw_event.as_ref().map(|e| e.id),
        Some(confirmed_10020.id)
    );

    // An older list, confirmed late by a retry, does not replace the newer one.
    let late = signed_event(&owner_keys, KIND_MEDIA_FOLLOW_SET, 199, vec![]);
    assert!(!apply_confirmed_follow_event(&mut mutable_snapshot, &late));
    assert!(is_following(&mutable_snapshot, &pk_media));
}

#[test]
fn follow_batch_validates_and_deduplicates() {
    let owner_keys = Keys::generate();
    let owner = owner_keys.public_key().to_hex();
    let pk_a = Keys::generate().public_key().to_hex();
    let pk_b = Keys::generate().public_key().to_hex();

    let ev = signed_event(&owner_keys, KIND_MEDIA_FOLLOW_SET, 100, vec![p_tag(&pk_a)]);
    let snapshot = parse_follow_set_events(&owner, &[ev]);

    assert_eq!(
        build_follow_set_update(
            &snapshot,
            FollowChange::FollowBatch(vec![pk_b.clone(), "bad-key".to_string()])
        ),
        Err(FollowUpdateError::InvalidPubkey("bad-key".to_string()))
    );

    let unsigned = build_follow_set_update(
        &snapshot,
        FollowChange::FollowBatch(vec![pk_a.clone(), pk_b.to_ascii_uppercase(), pk_b.clone()]),
    )
    .expect("batch update");

    assert_eq!(
        unsigned.tags,
        vec![vec!["p".to_string(), pk_a], vec!["p".to_string(), pk_b]]
    );
}

#[test]
fn contact_import_preserves_two_known_follows_and_does_not_readd_them() {
    let owner_keys = Keys::generate();
    let owner = owner_keys.public_key().to_hex();
    let known_1 = Keys::generate().public_key().to_hex();
    let known_2 = Keys::generate().public_key().to_hex();
    let new_video = Keys::generate().public_key().to_hex();

    let kind10020 = signed_event(
        &owner_keys,
        KIND_MEDIA_FOLLOW_SET,
        200,
        vec![p_tag(&known_1), p_tag(&known_2)],
    );
    let snapshot = parse_follow_set_events(&owner, &[kind10020]);

    let kind3 = signed_event(
        &owner_keys,
        KIND_CONTACTS,
        300,
        vec![p_tag(&known_1), p_tag(&known_2), p_tag(&new_video)],
    );
    let contacts = parse_kind3_contacts(&owner, &[kind3]);

    let mut preview = ContactImportPreview::new(&contacts, &snapshot);
    assert!(preview.candidates[0].already_followed);
    assert!(preview.candidates[1].already_followed);
    assert!(!preview.candidates[2].already_followed);

    preview.apply_video_scan_batch(&[
        (known_1.clone(), true),
        (known_2.clone(), true),
        (new_video.clone(), true),
    ]);

    assert!(!preview.candidates[0].selected);
    assert!(!preview.candidates[1].selected);
    assert!(preview.candidates[2].selected);

    // Attempting to force-select an already followed contact has no effect.
    preview.set_selected(&known_1, true);
    assert!(!preview.candidates[0].selected);

    let unsigned = preview
        .build_import_update(&snapshot)
        .expect("build update")
        .expect("single batched update");

    assert_eq!(unsigned.kind, KIND_MEDIA_FOLLOW_SET);
    assert_eq!(
        unsigned.tags,
        vec![
            vec!["p".to_string(), known_1],
            vec!["p".to_string(), known_2],
            vec!["p".to_string(), new_video],
        ]
    );
}

#[test]
fn contact_import_discovers_new_video_channel_and_excludes_non_video_contact() {
    let owner_keys = Keys::generate();
    let owner = owner_keys.public_key().to_hex();
    let new_video = Keys::generate().public_key().to_hex();
    let no_video = Keys::generate().public_key().to_hex();

    let empty_10020 = signed_event(&owner_keys, KIND_MEDIA_FOLLOW_SET, 100, vec![]);
    let snapshot = parse_follow_set_events(&owner, &[empty_10020]);

    let contacts = vec![new_video.clone(), no_video.clone()];
    let mut preview = ContactImportPreview::new(&contacts, &snapshot);

    preview.apply_video_scan_batch(&[
        (new_video.to_ascii_uppercase(), true),
        (no_video.clone(), false),
    ]);

    assert_eq!(preview.candidates[0].has_videos, Some(true));
    assert!(preview.candidates[0].selected);
    assert_eq!(preview.candidates[1].has_videos, Some(false));
    assert!(!preview.candidates[1].selected);
    assert!(!preview.is_incomplete);
    assert_eq!(preview.scanned_contacts, 2);

    // User can toggle selection manually on the discovered channel.
    preview.set_selected(&new_video, false);
    assert!(!preview.candidates[0].selected);
    assert_eq!(preview.build_import_update(&snapshot), Ok(None));

    preview.set_selected(&new_video, true);
    let unsigned = preview
        .build_import_update(&snapshot)
        .expect("build update")
        .expect("update with selected video channel");
    assert_eq!(unsigned.tags, vec![vec!["p".to_string(), new_video]]);
}

#[test]
fn contact_import_partial_scan_marks_incomplete_until_finished() {
    let owner_keys = Keys::generate();
    let owner = owner_keys.public_key().to_hex();
    let pk_a = Keys::generate().public_key().to_hex();
    let pk_b = Keys::generate().public_key().to_hex();

    let empty_10020 = signed_event(&owner_keys, KIND_MEDIA_FOLLOW_SET, 100, vec![]);
    let snapshot = parse_follow_set_events(&owner, &[empty_10020]);

    let mut preview = ContactImportPreview::new(&[pk_a.clone(), pk_b.clone()], &snapshot);
    assert_eq!(preview.total_contacts, 2);
    assert_eq!(preview.scanned_contacts, 0);
    assert!(preview.is_incomplete);

    preview.apply_video_scan_batch(&[(pk_a.clone(), true)]);
    assert_eq!(preview.scanned_contacts, 1);
    assert!(preview.is_incomplete);
    assert_eq!(preview.candidates[1].has_videos, None);

    // Re-scanning an already scanned contact does not inflate scanned_contacts.
    preview.apply_video_scan_batch(&[(pk_a, true)]);
    assert_eq!(preview.scanned_contacts, 1);
    assert!(preview.is_incomplete);

    preview.apply_video_scan_batch(&[(pk_b, false)]);
    assert_eq!(preview.scanned_contacts, 2);
    assert!(!preview.is_incomplete);
}

#[test]
fn contact_import_cancel_during_scan_writes_nothing() {
    let owner_keys = Keys::generate();
    let owner = owner_keys.public_key().to_hex();
    let pk_video = Keys::generate().public_key().to_hex();
    let pk_later = Keys::generate().public_key().to_hex();

    let empty_10020 = signed_event(&owner_keys, KIND_MEDIA_FOLLOW_SET, 100, vec![]);
    let snapshot = parse_follow_set_events(&owner, &[empty_10020]);

    let mut preview = ContactImportPreview::new(&[pk_video.clone(), pk_later.clone()], &snapshot);
    preview.apply_video_scan_batch(&[(pk_video.clone(), true)]);
    assert!(preview.candidates[0].selected);

    preview.cancel();
    assert!(preview.cancelled);
    assert!(preview.candidates.iter().all(|c| !c.selected));

    // Subsequent scan batches after cancel must not re-select anything.
    preview.apply_video_scan_batch(&[(pk_later.clone(), true)]);
    assert!(!preview.candidates[1].selected);

    // Manual selection after cancel is ignored.
    preview.set_selected(&pk_video, true);
    assert!(!preview.candidates[0].selected);

    assert_eq!(preview.build_import_update(&snapshot), Ok(None));
}

#[test]
fn contact_import_produces_single_kind_10020_update_and_leaves_kind_3_untouched() {
    let owner_keys = Keys::generate();
    let foreign_keys = Keys::generate();
    let owner = owner_keys.public_key().to_hex();
    let existing_media = Keys::generate().public_key().to_hex();
    let old_contact = Keys::generate().public_key().to_hex();
    let new_video_1 = Keys::generate().public_key().to_hex();
    let new_video_2 = Keys::generate().public_key().to_hex();
    let no_video = Keys::generate().public_key().to_hex();
    let foreign_contact = Keys::generate().public_key().to_hex();

    let older_kind3 = signed_event(&owner_keys, KIND_CONTACTS, 100, vec![p_tag(&old_contact)]);
    let newer_kind3 = signed_event(
        &owner_keys,
        KIND_CONTACTS,
        500,
        vec![
            p_tag(&existing_media),
            p_tag(&new_video_1.to_ascii_uppercase()),
            p_tag(&new_video_1),
            p_tag("invalid-pubkey"),
            p_tag(&no_video),
            p_tag(&new_video_2),
        ],
    );
    let foreign_kind3 = signed_event(
        &foreign_keys,
        KIND_CONTACTS,
        900,
        vec![p_tag(&foreign_contact)],
    );
    let kind10020 = signed_event(
        &owner_keys,
        KIND_MEDIA_FOLLOW_SET,
        200,
        vec![p_tag(&existing_media)],
    );

    let contacts = parse_kind3_contacts(
        &owner,
        &[older_kind3, newer_kind3, foreign_kind3, kind10020.clone()],
    );
    assert_eq!(
        contacts,
        vec![
            existing_media.clone(),
            new_video_1.clone(),
            no_video.clone(),
            new_video_2.clone(),
        ]
    );
    assert_eq!(CONTACT_SCAN_BATCH_SIZE, 20);

    let snapshot = parse_follow_set_events(&owner, &[kind10020]);
    let mut preview = ContactImportPreview::new(&contacts, &snapshot);
    preview.apply_video_scan_batch(&[
        (existing_media.clone(), true),
        (new_video_1.clone(), true),
        (no_video, false),
        (new_video_2.clone(), true),
    ]);

    let unsigned = preview
        .build_import_update(&snapshot)
        .expect("build update")
        .expect("single batched update");

    assert_eq!(unsigned.kind, KIND_MEDIA_FOLLOW_SET);
    assert_ne!(unsigned.kind, KIND_CONTACTS);
    assert_eq!(
        unsigned.tags,
        vec![
            vec!["p".to_string(), existing_media],
            vec!["p".to_string(), new_video_1],
            vec!["p".to_string(), new_video_2],
        ]
    );
}
