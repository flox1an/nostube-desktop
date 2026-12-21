use super::*;
use crate::{media_cache::MediaCache, video_proxy::VideoProxy};
use futures::{SinkExt, StreamExt};
use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Kind, Tag, Timestamp};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::{connect_async, tungstenite::Message};

struct Fixture(std::path::PathBuf);
impl Fixture {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!(
            "nt-test-{}",
            Keys::generate().public_key().to_hex()
        )))
    }
    fn db(&self) -> Arc<Store> {
        Arc::new(Store::open(&self.0.join("events.db")).unwrap())
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn event(keys: &Keys, kind: u16, ts: u64, tags: &[&[&str]], content: &str) -> Event {
    EventBuilder::new(Kind::from_u16(kind), content)
        .custom_created_at(Timestamp::from(ts))
        .tags(tags.iter().map(|t| Tag::parse(t.iter().copied()).unwrap()))
        .finalize(keys)
        .unwrap()
}

#[tokio::test]
async fn restart_replacement_search_and_deletion() {
    let dir = Fixture::new();
    let a = Keys::generate();
    let b = Keys::generate();
    let old = event(&a, 34235, 100, &[&["d", "episode"]], "old");
    let new = event(
        &a,
        34235,
        101,
        &[
            &["d", "episode"],
            &["title", "Straße am Meer"],
            &["t", "Film"],
        ],
        "new",
    );
    let other = event(&b, 34235, 110, &[&["d", "episode"]], "other");
    let db = dir.db();
    db.insert(vec![
        old.clone(),
        new.clone(),
        other.clone(),
        old,
        other.clone(),
    ])
    .await
    .unwrap();
    drop(db);
    let db = dir.db();
    assert_eq!(db.count(Filter::new()).await.unwrap(), 2);
    let f: Filter = serde_json::from_value(
        json!({"#t":["Film"],"#d":["episode"],"since":101,"until":101,"search":"Meer"}),
    )
    .unwrap();
    assert_eq!(
        db.query(f.clone()).await.unwrap().pop_first(),
        Some(new.clone())
    );
    assert_eq!(
        db.negentropy_items(f).await.unwrap(),
        vec![(new.id, new.created_at)]
    );
    db.save_event(&event(&b, 5, 120, &[&["e", &new.id.to_hex()]], ""))
        .await
        .unwrap();
    assert!(db.event_by_id(&new.id).await.unwrap().is_some());
    let addr = format!("34235:{}:episode", a.public_key().to_hex());
    db.save_event(&event(&a, 5, 120, &[&["a", &addr]], ""))
        .await
        .unwrap();
    assert!(!db.save_event(&new).await.unwrap().is_success());
    assert_eq!(db.count(Filter::new().search("Meer")).await.unwrap(), 0);
    assert!(db.event_by_id(&other.id).await.unwrap().is_some());
    assert!(
        db.save_event(&event(&a, 34235, 121, &[&["d", "episode"]], "next"))
            .await
            .unwrap()
            .is_success()
    );
    assert!(
        !db.save_event(&event(&a, 24133, 123, &[], "secret"))
            .await
            .unwrap()
            .is_success()
    );
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
async fn send(ws: &mut Ws, v: Value) {
    ws.send(Message::Text(v.to_string().into())).await.unwrap();
}
async fn read(ws: &mut Ws) -> Value {
    let msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    serde_json::from_str(msg.to_text().unwrap()).unwrap()
}
#[test]
fn shared_proxy_nip01_nip11_and_live_filters() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let dir = Fixture::new();
    let proxy =
        VideoProxy::with_relay(&rt, MediaCache::new(dir.0.clone()), Some(dir.db())).unwrap();
    let url = proxy.relay_url().unwrap();
    rt.block_on(async {
        let bare = format!("ws://127.0.0.1:{}/nostr", proxy.port());
        assert!(connect_async(&bare).await.is_err());
        let res = reqwest::Client::new()
            .get(bare.replace("ws:", "http:"))
            .header("accept", "application/nostr+json")
            .send()
            .await
            .unwrap();
        assert_eq!(res.headers()["access-control-allow-origin"], "*");
        let body: Value = serde_json::from_str(&res.text().await.unwrap()).unwrap();
        assert_eq!(body["supported_nips"][0], 1);
        let (mut ws, _) = connect_async(&url).await.unwrap();
        let (mut peer, _) = connect_async(&url).await.unwrap();
        let keys = Keys::generate();
        let e = event(&keys, 1, 100, &[&["t", "one"]], "hello");
        for (id, filter) in [
            ("empty", json!({"kinds":[]})),
            ("live", json!({"limit":0,"#t":["one"]})),
        ] {
            send(&mut ws, json!(["REQ", id, filter])).await;
            assert_eq!(read(&mut ws).await, json!(["EOSE", id]));
        }
        send(&mut peer, json!(["EVENT", e])).await;
        assert_eq!(read(&mut peer).await, json!(["OK", e.id, true, ""]));
        assert_eq!(read(&mut ws).await, json!(["EVENT", "live", e]));
        let mut bad = e.clone();
        bad.content = "tampered".into();
        send(&mut peer, json!(["EVENT", bad])).await;
        let denied = read(&mut peer).await;
        assert_eq!(denied[2], false);
        assert!(denied[3].as_str().unwrap().starts_with("invalid:"));
        send(
            &mut ws,
            json!(["REQ","live",{"ids":[e.id]},{"search":"hello"}]),
        )
        .await;
        assert_eq!(read(&mut ws).await, json!(["EVENT", "live", e]));
        assert_eq!(read(&mut ws).await, json!(["EOSE", "live"]));
        send(&mut ws, json!(["CLOSE", "live"])).await;
        send(&mut ws, json!(["REQ","invalid",{"ids":["bad"]}])).await;
        assert_eq!(read(&mut ws).await[0], "CLOSED");
        let next = event(&keys, 1, 110, &[&["t", "one"]], "hello again");
        send(&mut peer, json!(["EVENT", next])).await;
        assert_eq!(read(&mut peer).await[2], true);
        send(&mut ws, json!(["REQ","history",{"limit":1}])).await;
        assert_eq!(read(&mut ws).await, json!(["EVENT", "history", next]));
        assert_eq!(read(&mut ws).await, json!(["EOSE", "history"]));
    });
}

#[tokio::test]
async fn archive_includes_only_owners_signed_events_and_marks_missing_files() {
    let dir = Fixture::new();
    let db = dir.db();
    let a = Keys::generate();
    let b = Keys::generate();
    let url = "https://example.invalid/video.mp4";
    let items = vec![
        event(&a, 21, 120, &[&["url", url]], "first"),
        event(
            &a,
            21,
            100,
            &[&["url", "https://example.invalid/missing.mp4"]],
            "second",
        ),
        event(&b, 21, 110, &[&["url", url]], "other"),
    ];
    db.insert(items).await.unwrap();
    let cache = MediaCache::new(dir.0.join("media"));
    let file = cache.file_path(&crate::media_cache::classify_url(url), "mp4");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"mock-video").unwrap();
    let dest = dir.0.join("export");
    assert_eq!(
        super::archive::export(db, a.public_key(), cache.clone(), dest.clone())
            .await
            .unwrap(),
        (2, 1)
    );
    cache.clear().unwrap();
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(dest.join("manifest.json")).unwrap()).unwrap();
    let first = &manifest["entries"][0];
    assert_eq!(
        std::fs::read(dest.join(first["files"][0]["file"].as_str().unwrap())).unwrap(),
        b"mock-video"
    );
    serde_json::from_value::<Event>(first["event"].clone())
        .unwrap()
        .verify()
        .unwrap();
    assert_eq!(manifest["entries"][1]["has_video"], false);
}

#[test]
fn sdk_sync_downloads_without_republishing_or_crossing_accounts() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let upstream = Fixture::new();
    let local = Fixture::new();
    let remote = upstream.db();
    let proxy = VideoProxy::with_relay(
        &rt,
        MediaCache::new(upstream.0.join("files")),
        Some(remote.clone()),
    )
    .unwrap();
    let url = proxy.relay_url().unwrap();
    rt.block_on(async {
        let db = local.db();
        let owner = Keys::generate();
        let creator = Keys::generate();
        let own = event(
            &owner,
            21,
            111,
            &[&["url", "https://example.invalid/own.mp4"]],
            "own",
        );
        let followed = event(
            &creator,
            21,
            112,
            &[&["url", "https://example.invalid/follow.mp4"]],
            "follow",
        );
        let private = event(&Keys::generate(), 21, 113, &[], "unrelated");
        db.save_event(&own).await.unwrap();
        remote
            .insert(vec![followed.clone(), private.clone()])
            .await
            .unwrap();
        let mut changes = db.changes.subscribe();
        let (tx, rx) = tokio::sync::watch::channel(super::sync::Plan {
            relays: vec![url],
            owner: Some(owner.public_key().to_hex()),
            authors: vec![creator.public_key().to_hex()],
            ..Default::default()
        });
        let worker = tokio::spawn(super::sync::worker(db.clone(), rx));
        let received = tokio::time::timeout(Duration::from_secs(5), changes.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(received.id, followed.id);
        let like = event(
            &creator,
            7,
            114,
            &[
                &["p", &owner.public_key().to_hex()],
                &["e", &own.id.to_hex()],
            ],
            "+",
        );
        remote.save_event(&like).await.unwrap();
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(4), changes.recv())
                .await
                .unwrap()
                .unwrap()
                .id,
            like.id
        );
        assert!(db.event_by_id(&private.id).await.unwrap().is_none());
        assert!(remote.event_by_id(&own.id).await.unwrap().is_none());
        drop(tx);
        tokio::time::timeout(Duration::from_secs(3), worker)
            .await
            .unwrap()
            .unwrap();
        drop(db);
        assert!(
            local
                .db()
                .event_by_id(&followed.id)
                .await
                .unwrap()
                .is_some()
        );
    });
}

#[tokio::test]
async fn tie_break_expiration_and_early_tombstone() {
    let dir = Fixture::new();
    let db = dir.db();
    let a = Keys::generate();
    let first = event(&a, 0, 100, &[], "one");
    let second = event(&a, 0, 100, &[], "two");
    let winner = first.id.min(second.id);
    db.insert(vec![first, second]).await.unwrap();
    assert_eq!(
        db.query(Filter::new())
            .await
            .unwrap()
            .pop_first()
            .unwrap()
            .id,
        winner
    );
    let note = event(&a, 1, 123, &[], "lost");
    let deletion = event(&a, 5, 124, &[&["e", &note.id.to_hex()]], "");
    db.save_event(&deletion).await.unwrap();
    assert!(!db.save_event(&note).await.unwrap().is_success());
    let expired = event(&a, 1, 123, &[&["expiration", "125"]], "expired");
    assert!(!db.save_event(&expired).await.unwrap().is_success());
    for filter in [
        json!({"kinds":[]}),
        json!({"ids":[]}),
        json!({"authors":[]}),
        json!({"#t":[]}),
        json!({"limit":0}),
    ] {
        assert_eq!(
            db.count(serde_json::from_value(filter).unwrap())
                .await
                .unwrap(),
            0
        );
    }
    let authors: Vec<_> = (0..123).map(|i| format!("{i:064x}")).collect();
    assert_eq!(subscription_filters(&authors).len(), 3);
}

#[test]
fn nip77_interoperates_with_sdk_down_only() {
    use nostr_sdk::prelude::{Client, SyncDirection, SyncOptions};
    let rt = tokio::runtime::Runtime::new().unwrap();
    let upstream = Fixture::new();
    let local = Fixture::new();
    let remote = upstream.db();
    let proxy = VideoProxy::with_relay(
        &rt,
        MediaCache::new(upstream.0.clone()),
        Some(remote.clone()),
    )
    .unwrap();
    rt.block_on(async {
        let db = local.db();
        let k = Keys::generate();
        let missing = event(&k, 1, 44, &[], "missing");
        let here = event(&k, 1, 45, &[], "here");
        remote.save_event(&missing).await.unwrap();
        db.save_event(&here).await.unwrap();
        let client = Client::builder().database(db.clone()).build();
        client.add_relay(proxy.relay_url().unwrap()).await.unwrap();
        client.connect().and_wait(Duration::from_secs(2)).await;
        tokio::time::timeout(Duration::from_secs(6), async {
            client
                .sync(Filter::new())
                .opts(SyncOptions::default().direction(SyncDirection::Down))
                .await
                .unwrap()
        })
        .await
        .unwrap();
        assert!(db.event_by_id(&missing.id).await.unwrap().is_some());
        assert!(remote.event_by_id(&here.id).await.unwrap().is_none());
        client.shutdown().await;
    });
}

mod protocol;
mod storage;

fn filter(raw: Value) -> Filter {
    serde_json::from_value(raw).unwrap()
}
