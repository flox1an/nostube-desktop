use super::*;
use nostr_database::{RejectedReason, SaveEventStatus};
use std::collections::BTreeSet;

async fn query(db: &Store, raw: Value) -> Vec<Event> {
    db.query(filter(raw)).await.unwrap().into_iter().collect()
}
async fn accepted(db: &Store, e: &Event) {
    assert_eq!(db.save_event(e).await.unwrap(), SaveEventStatus::Success);
}
async fn rejected(db: &Store, e: &Event, why: RejectedReason) {
    assert_eq!(
        db.save_event(e).await.unwrap(),
        SaveEventStatus::Rejected(why)
    );
}

#[tokio::test]
async fn empty_store_and_no_result_are_not_errors() {
    let dir = Fixture::new();
    let db = dir.db();
    assert!(query(&db, json!({})).await.is_empty());
    assert_eq!(db.count(Filter::new()).await.unwrap(), 0);
    assert!(db.negentropy_items(Filter::new()).await.unwrap().is_empty());
}

#[tokio::test]
async fn duplicate_is_idempotent_and_emits_once() {
    let dir = Fixture::new();
    let db = dir.db();
    let mut updates = db.changes.subscribe();
    let e = event(&Keys::generate(), 1, 110, &[], "once");
    accepted(&db, &e).await;
    rejected(&db, &e, RejectedReason::Duplicate).await;
    assert_eq!(updates.try_recv().unwrap().id, e.id);
    assert!(updates.try_recv().is_err());
    assert_eq!(query(&db, json!({})).await, vec![e]);
}

#[tokio::test]
async fn concurrent_writers_share_one_commit_for_a_duplicate() {
    let dir = Fixture::new();
    let db = dir.db();
    let e = event(&Keys::generate(), 1, 100, &[], "once");
    let results = futures::future::join_all((0..32).map(|_| db.save_event(&e))).await;
    assert_eq!(
        results
            .into_iter()
            .map(Result::unwrap)
            .filter(|s| s.is_success())
            .count(),
        1
    );
}

#[tokio::test]
async fn mutation_of_content_cannot_enter_indexes() {
    let dir = Fixture::new();
    let db = dir.db();
    let mut e = event(&Keys::generate(), 1, 100, &[], "original");
    e.content = "forgery".into();
    rejected(&db, &e, RejectedReason::Other).await;
    assert_eq!(db.count(Filter::new()).await.unwrap(), 0);
    assert!(query(&db, json!({"search":"forgery"})).await.is_empty());
}

#[tokio::test]
async fn signer_dm_protected_and_ephemeral_are_not_retained() {
    let dir = Fixture::new();
    let db = dir.db();
    let k = Keys::generate();
    for kind in [4, 13, 14, 1059, 10000, 20001, 24133] {
        rejected(
            &db,
            &event(&k, kind, 100, &[], "private"),
            RejectedReason::Other,
        )
        .await;
    }
    rejected(
        &db,
        &event(&k, 1, 100, &[&["-"]], "protected"),
        RejectedReason::Other,
    )
    .await;
    assert!(db.negentropy_items(Filter::new()).await.unwrap().is_empty());
}

#[tokio::test]
async fn retains_all_supported_public_kinds() {
    let dir = Fixture::new();
    let db = dir.db();
    let k = Keys::generate();
    for kind in [
        0, 1, 3, 5, 7, 21, 22, 1111, 1311, 10002, 10020, 30005, 30311, 31337, 34139, 34235, 34236,
        36787,
    ] {
        let e = event(&k, kind, 101, &[&["d", "foo"]], "test");
        accepted(&db, &e).await;
        assert_eq!(db.event_by_id(&e.id).await.unwrap(), Some(e));
    }
}

#[tokio::test]
async fn replacement_is_scoped_to_author_and_kind_not_d_for_metadata() {
    let dir = Fixture::new();
    let db = dir.db();
    let k = Keys::generate();
    let old = event(&k, 0, 110, &[&["d", "original"]], "first");
    let latest = event(&k, 0, 111, &[&["d", "changed"]], "second");
    let other = event(&Keys::generate(), 0, 105, &[], "first");
    let follows = event(&k, 10020, 110, &[], "third");
    db.insert(vec![
        old.clone(),
        latest.clone(),
        other.clone(),
        follows.clone(),
    ])
    .await
    .unwrap();
    rejected(&db, &old, RejectedReason::Replaced).await;
    assert_eq!(
        query(&db, json!({"authors":[k.public_key()]})).await,
        vec![latest, follows]
    );
    assert_eq!(query(&db, json!({"search":"first"})).await, vec![other]);
}

#[tokio::test]
async fn tied_replacements_always_choose_smallest_id() {
    let dir = Fixture::new();
    let db = dir.db();
    let k = Keys::generate();
    let a = event(&k, 10020, 100, &[], "a");
    let b = event(&k, 10020, 100, &[], "b");
    for pair in [[a.clone(), b.clone()], [b.clone(), a.clone()]] {
        db.wipe().await.unwrap();
        db.insert(pair.to_vec()).await.unwrap();
        assert_eq!(query(&db, json!({})).await[0].id, a.id.min(b.id));
    }
}

#[tokio::test]
async fn addressable_key_keeps_case_colons_and_whitespace() {
    let dir = Fixture::new();
    let db = dir.db();
    let k = Keys::generate();
    for id in ["A:b", "a:b", " a:b ", ""] {
        accepted(&db, &event(&k, 34235, 100, &[&["d", id]], "video")).await;
    }
    assert_eq!(db.count(Filter::new()).await.unwrap(), 4);
    assert_eq!(query(&db, json!({"#d":[" a:b "]})).await.len(), 1);
}

#[tokio::test]
async fn regular_video_does_not_replace_another_by_d_tag() {
    let dir = Fixture::new();
    let db = dir.db();
    let k = Keys::generate();
    for ts in [100, 101] {
        accepted(&db, &event(&k, 21, ts, &[&["d", "same"]], "video")).await;
    }
    assert_eq!(db.count(Filter::new()).await.unwrap(), 2);
}

#[tokio::test]
async fn filter_intersects_fields_and_unions_lists() {
    let dir = Fixture::new();
    let db = dir.db();
    let k = Keys::generate();
    let b = Keys::generate();
    let note = event(
        &k,
        1,
        101,
        &[&["t", "cats"], &["t", "animals"], &["r", "a"]],
        "yes",
    );
    let video = event(&k, 21, 109, &[&["t", "dogs"], &["r", "a"]], "yes");
    db.insert(vec![
        note.clone(),
        video.clone(),
        event(&b, 21, 105, &[&["t", "dogs"], &["r", "a"]], "other"),
        event(&k, 21, 106, &[&["t", "dogs"]], "missing r"),
    ])
    .await
    .unwrap();
    assert_eq!(
        query(
            &db,
            json!({"authors":[k.public_key()],"kinds":[1,21],"#t":["cats","dogs"],"#r":["a"]})
        )
        .await,
        vec![video, note]
    );
}

#[tokio::test]
async fn uppercase_root_tags_are_distinct_from_reply_tags() {
    let dir = Fixture::new();
    let db = dir.db();
    let a = "aa".repeat(32);
    let b = "bb".repeat(32);
    let e = event(
        &Keys::generate(),
        1111,
        100,
        &[&["E", &a], &["e", &b]],
        "reply",
    );
    accepted(&db, &e).await;
    assert_eq!(query(&db, json!({"#E":[a],"#e":[b]})).await, vec![e]);
    assert!(query(&db, json!({"#e":[a]})).await.is_empty());
}

#[tokio::test]
async fn only_first_tag_value_counts_and_duplicates_do_not_inflate_counts() {
    let dir = Fixture::new();
    let db = dir.db();
    let e = event(
        &Keys::generate(),
        1,
        100,
        &[&["t", "dev", "other"], &["t", "dev"]],
        "a",
    );
    accepted(&db, &e).await;
    assert_eq!(db.count(filter(json!({"#t":["dev"]}))).await.unwrap(), 1);
    assert_eq!(db.count(filter(json!({"#t":["other"]}))).await.unwrap(), 0);
}

#[tokio::test]
async fn inclusive_time_bounds_and_limit_order() {
    let dir = Fixture::new();
    let db = dir.db();
    let k = Keys::generate();
    let mut notes = vec![];
    for (ts, body) in [(1, "a"), (2, "b"), (2, "c"), (3, "d")] {
        notes.push(event(&k, 1, ts, &[], body));
    }
    db.insert(notes.clone()).await.unwrap();
    let winner = notes[1].id.min(notes[2].id);
    assert_eq!(
        query(&db, json!({"since":2,"until":2,"limit":1})).await[0].id,
        winner
    );
    assert_eq!(query(&db, json!({"since":1,"until":2})).await.len(), 3);
    assert!(query(&db, json!({"since":3,"until":2})).await.is_empty());
    assert_eq!(
        query(&db, json!({"limit":1})).await[0].created_at.as_secs(),
        3
    );
}

#[tokio::test]
async fn fts_searches_profile_and_video_tags_and_treats_operators_as_text() {
    let dir = Fixture::new();
    let db = dir.db();
    let k = Keys::generate();
    let profile = event(
        &k,
        0,
        10,
        &[],
        r#"{"display_name":"Alice Smith","name":"alicedev"}"#,
    );
    let video = event(
        &k,
        21,
        11,
        &[
            &["title", "Die Küste"],
            &["summary", "Drei Tage"],
            &["t", "Reisen"],
        ],
        "Urlaub",
    );
    db.insert(vec![profile.clone(), video.clone()])
        .await
        .unwrap();
    assert_eq!(
        query(&db, json!({"search":"Alice alicedev"})).await,
        vec![profile]
    );
    assert_eq!(
        query(&db, json!({"search":"küste reisen tage"})).await,
        vec![video]
    );
    assert!(
        query(&db, json!({"search":"Alice OR Urlaub"}))
            .await
            .is_empty()
    );
    assert!(
        query(&db, json!({"search":"x' DROP TABLE events; --"}))
            .await
            .is_empty()
    );
    assert_eq!(db.count(Filter::new()).await.unwrap(), 2);
}

#[tokio::test]
async fn exact_tombstone_survives_restart_without_suppressing_another_author() {
    let dir = Fixture::new();
    let db = dir.db();
    let k = Keys::generate();
    let e = event(&k, 1, 110, &[], "gone");
    let other = event(&Keys::generate(), 1, 110, &[], "kept");
    let deletion = event(
        &k,
        5,
        115,
        &[&["e", &e.id.to_hex()], &["e", &other.id.to_hex()]],
        "",
    );
    accepted(&db, &deletion).await;
    drop(db);
    let db = dir.db();
    rejected(&db, &e, RejectedReason::Deleted).await;
    accepted(&db, &other).await;
    accepted(
        &db,
        &event(&k, 5, 120, &[&["e", &deletion.id.to_hex()]], ""),
    )
    .await;
    assert!(db.event_by_id(&deletion.id).await.unwrap().is_some());
}

#[tokio::test]
async fn invalid_address_deletion_cannot_remove_another_authors_video() {
    let dir = Fixture::new();
    let db = dir.db();
    let k = Keys::generate();
    let e = event(&k, 34236, 110, &[&["d", "a:b"]], "kept");
    let addr = format!("34236:{}:a:b", k.public_key().to_hex());
    accepted(&db, &e).await;
    accepted(&db, &event(&Keys::generate(), 5, 120, &[&["a", &addr]], "")).await;
    accepted(&db, &event(&k, 5, 109, &[&["a", &addr]], "")).await;
    assert!(db.event_by_id(&e.id).await.unwrap().is_some());
    accepted(&db, &event(&k, 5, 110, &[&["a", &addr]], "")).await;
    assert!(db.event_by_id(&e.id).await.unwrap().is_none());
}

#[tokio::test]
async fn deleted_events_leave_no_tag_search_or_negentropy_entries() {
    let dir = Fixture::new();
    let db = dir.db();
    let k = Keys::generate();
    accepted(&db, &event(&k, 1, 99, &[&["t", "rain"]], "clouds")).await;
    db.delete(Filter::new().kind(Kind::TextNote)).await.unwrap();
    accepted(&db, &event(&k, 1, 100, &[], "sun")).await;
    for f in [json!({"#t":["rain"]}), json!({"search":"clouds"})] {
        assert!(db.negentropy_items(filter(f)).await.unwrap().is_empty());
    }
    db.wipe().await.unwrap();
    assert_eq!(db.query(Filter::new()).await.unwrap(), BTreeSet::new());
}

#[tokio::test]
async fn one_batch_never_broadcasts_superseded_or_deleted_rows() {
    let dir = Fixture::new();
    let db = dir.db();
    let k = Keys::generate();
    let mut updates = db.changes.subscribe();
    let e = event(&k, 1, 90, &[], "removed");
    let deletion = event(&k, 5, 115, &[&["e", &e.id.to_hex()]], "");
    let winner = event(&k, 0, 108, &[], "current");
    db.insert(vec![
        e,
        event(&k, 0, 100, &[], "old"),
        winner.clone(),
        deletion.clone(),
    ])
    .await
    .unwrap();
    assert_eq!(updates.try_recv().unwrap().id, winner.id);
    assert_eq!(updates.try_recv().unwrap().id, deletion.id);
    assert!(updates.try_recv().is_err());
}

#[tokio::test]
async fn cached_page_is_playable_after_reopen_and_respects_nsfw() {
    let dir = Fixture::new();
    let db = dir.db();
    let k = Keys::generate();
    let safe = event(
        &k,
        21,
        100,
        &[&["url", "https://example.invalid/a.mp4"]],
        "safe",
    );
    let nsfw = event(
        &k,
        21,
        110,
        &[&["url", "https://example.invalid/b.mp4"], &["t", "nsfw"]],
        "flagged",
    );
    db.insert(vec![safe.clone(), nsfw]).await.unwrap();
    drop(db);
    let reopened = dir.db();
    let events = query(&reopened, json!({"kinds":[21,34235]})).await;
    let page = crate::nostr_feed::video_page(&events, 20, None, &[], true, false);
    assert_eq!(page.videos.len(), 1);
    assert_eq!(page.videos[0].id, safe.id.to_hex());
}

#[tokio::test]
async fn deletion_requests_cannot_be_deleted_even_if_delivered_out_of_order() {
    let dir = Fixture::new();
    let db = dir.db();
    let k = Keys::generate();
    let original = event(&k, 1, 1, &[], "post");
    let deletion = event(&k, 5, 2, &[&["e", &original.id.to_hex()]], "");
    let undo = event(&k, 5, 3, &[&["e", &deletion.id.to_hex()]], "");
    accepted(&db, &undo).await;
    accepted(&db, &deletion).await;
    rejected(&db, &original, RejectedReason::Deleted).await;
    assert_eq!(query(&db, json!({"kinds":[5]})).await, vec![undo, deletion]);
}

#[tokio::test]
async fn since_above_sqlite_integer_range_cannot_wrap_to_early_dates() {
    let dir = Fixture::new();
    let db = dir.db();
    let e = event(&Keys::generate(), 1, i64::MAX as u64, &[], "last");
    accepted(&db, &e).await;
    assert!(query(&db, json!({"since":u64::MAX})).await.is_empty());
    assert_eq!(query(&db, json!({"until":u64::MAX})).await, vec![e]);
}

#[tokio::test]
async fn deleting_address_blocks_older_replays_but_accepts_new_revision() {
    let dir = Fixture::new();
    let db = dir.db();
    let k = Keys::generate();
    let address = format!("34235:{}:v", k.public_key().to_hex());
    let revision = |ts| event(&k, 34235, ts, &[&["d", "v"]], "version");
    accepted(&db, &revision(1)).await;
    accepted(&db, &event(&k, 5, 3, &[&["a", &address]], "")).await;
    assert!(query(&db, json!({"kinds":[34235]})).await.is_empty());
    for ts in 1..=3 {
        rejected(&db, &revision(ts), RejectedReason::Deleted).await;
    }
    accepted(&db, &revision(4)).await;
}
