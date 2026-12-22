use std::io::Cursor;

use nostr_sdk::prelude::{
    Coordinate, EventBuilder, FinalizeEvent, Keys, Nip19Coordinate, Nip19Event, Nip19Profile,
    RelayUrl, Tag,
};

use super::*;
use nostr::nips::nip19::ToBech32;

const SAMPLE_SHA256: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn build_event(keys: &Keys, kind: u16, content: &str, tags: Vec<Tag>, created_at: u64) -> Event {
    EventBuilder::new(Kind::from_u16(kind), content)
        .tags(tags)
        .custom_created_at(Timestamp::from(created_at))
        .finalize(keys)
        .expect("sign test event")
}

fn tag(parts: &[&str]) -> Tag {
    Tag::parse(parts.iter().copied()).expect("parse test tag")
}

fn encode_test_png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(width, height, image::Rgba(rgba));
    let mut bytes = Vec::new();
    img.write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .expect("encode test png");
    bytes
}

#[test]
fn author_profile_best_name_precedence() {
    let mut profile = AuthorProfile {
        pubkey: "abcdef1234567890".to_string(),
        display_name: Some("  Alice Display  ".to_string()),
        name: Some("alice".to_string()),
        ..AuthorProfile::default()
    };
    assert_eq!(profile.best_name(), "Alice Display");

    profile.display_name = Some("   ".to_string());
    assert_eq!(profile.best_name(), "alice");

    profile.name = Some("\t\n".to_string());
    assert_eq!(profile.best_name(), "abcdef12");

    profile.display_name = None;
    profile.name = None;
    assert_eq!(profile.best_name(), "abcdef12");
}

#[test]
fn format_duration_cases() {
    assert_eq!(format_duration(0), "0:00");
    assert_eq!(format_duration(59), "0:59");
    assert_eq!(format_duration(60), "1:00");
    assert_eq!(format_duration(3661), "1:01:01");
}

#[test]
fn decode_image_bgra_swaps_channels_resizes_and_errors() {
    // RGBA [10, 20, 30, 255] -> BGRA [30, 20, 10, 255]
    let png = encode_test_png(4, 2, [10, 20, 30, 255]);
    let (w, h, px) = decode_image_bgra(&png, 10, 10).expect("decode valid png");
    assert_eq!((w, h), (4, 2));
    assert_eq!(px.len(), 4 * 2 * 4);
    assert_eq!(&px[0..4], &[30, 20, 10, 255]);

    // Resize when exceeding max_w / max_h while preserving aspect ratio.
    let big_png = encode_test_png(40, 20, [200, 100, 50, 255]);
    let (rw, rh, rpx) = decode_image_bgra(&big_png, 20, 20).expect("decode resized png");
    assert_eq!((rw, rh), (20, 10));
    assert_eq!(rpx.len(), 20 * 10 * 4);

    // Invalid bytes produce an error.
    assert!(decode_image_bgra(b"not an image", 10, 10).is_err());
}

#[test]
fn apply_metadata_to_profile_and_extract_name() {
    let mut profile = AuthorProfile {
        pubkey: "0011223344556677".to_string(),
        ..AuthorProfile::default()
    };

    let json = serde_json::json!({
        "display_name": "  Alice  ",
        "name": "alice_alt",
        "picture": "https://archive.org/details/my-item/avatar.png",
        "banner": "https://www.archive.org/details/my-item/banner.jpg",
        "about": "  Video creator  ",
        "nip05": "  alice@example.com  "
    })
    .to_string();

    apply_metadata_to_profile(&json, &mut profile);
    assert_eq!(profile.display_name.as_deref(), Some("Alice"));
    assert_eq!(profile.name.as_deref(), Some("alice_alt"));
    assert_eq!(
        profile.picture.as_deref(),
        Some("https://archive.org/download/my-item/avatar.png")
    );
    assert_eq!(
        profile.banner.as_deref(),
        Some("https://www.archive.org/download/my-item/banner.jpg")
    );
    assert_eq!(profile.about.as_deref(), Some("Video creator"));
    assert_eq!(profile.nip05.as_deref(), Some("alice@example.com"));
    assert_eq!(extract_metadata_name(&json).as_deref(), Some("Alice"));

    // Non-http picture/banner are ignored.
    let non_http = serde_json::json!({
        "name": "  Bob ",
        "picture": "javascript:alert(1)",
        "banner": "ftp://example.com/banner.png"
    })
    .to_string();
    apply_metadata_to_profile(&non_http, &mut profile);
    assert_eq!(profile.display_name, None);
    assert_eq!(profile.name.as_deref(), Some("Bob"));
    assert_eq!(profile.picture, None);
    assert_eq!(profile.banner, None);
    assert_eq!(extract_metadata_name(&non_http).as_deref(), Some("Bob"));

    // Invalid JSON is a no-op.
    apply_metadata_to_profile("{invalid json", &mut profile);
    assert_eq!(profile.name.as_deref(), Some("Bob"));
    assert_eq!(extract_metadata_name("{invalid json"), None);
    assert_eq!(
        extract_metadata_name(r#"{"display_name":"  ","name":""}"#),
        None
    );
}

#[test]
fn profile_batch_keeps_latest_name_handle_and_avatar_per_author() {
    let alice = Keys::generate();
    let bob = Keys::generate();
    let events = [
        build_event(
            &alice,
            0,
            r#"{"display_name":"Alice","name":"ali","picture":"https://example.com/a.jpg"}"#,
            vec![],
            20,
        ),
        build_event(&alice, 0, r#"{"name":"old"}"#, vec![], 10),
        build_event(&bob, 0, r#"{"name":"bob"}"#, vec![], 15),
        build_event(&bob, 1, "note", vec![], 30),
    ];
    let profiles = latest_profiles(events.iter());
    let a = &profiles[&alice.public_key().to_hex()];
    assert_eq!(a.name.as_deref(), Some("ali"));
    assert_eq!(a.display_name.as_deref(), Some("Alice"));
    assert_eq!(a.picture.as_deref(), Some("https://example.com/a.jpg"));
    assert_eq!(
        profiles[&bob.public_key().to_hex()].name.as_deref(),
        Some("bob")
    );
}

#[test]
fn profile_from_metadata_event_parses_fields_and_picks_latest() {
    let keys = Keys::generate();
    let json = serde_json::json!({
        "display_name": "  Alice  ",
        "name": "alice",
        "picture": "https://example.com/alice.png",
        "about": "  Creator  ",
        "nip05": "alice@example.com"
    })
    .to_string();
    let event = build_event(&keys, 0, &json, vec![], 100);
    let profile = profile_from_metadata_event(&keys.public_key(), &event);
    assert_eq!(profile.pubkey, keys.public_key().to_hex());
    assert_eq!(
        profile.npub,
        keys.public_key().to_bech32().expect("bech32 npub")
    );
    assert_eq!(profile.display_name.as_deref(), Some("Alice"));
    assert_eq!(profile.name.as_deref(), Some("alice"));
    assert_eq!(
        profile.picture.as_deref(),
        Some("https://example.com/alice.png")
    );
    assert_eq!(profile.about.as_deref(), Some("Creator"));
    assert_eq!(profile.nip05.as_deref(), Some("alice@example.com"));

    let older = build_event(&keys, 0, r#"{"name":"old"}"#, vec![], 50);
    let newer = build_event(&keys, 0, r#"{"name":"new"}"#, vec![], 200);
    let other_kind = build_event(&keys, 1, r#"{"name":"note"}"#, vec![], 300);
    let events: Vec<Event> = vec![older, newer.clone(), other_kind];
    let picked = pick_latest_metadata(events.iter()).expect("latest metadata event");
    assert_eq!(picked.id, newer.id);
}

#[test]
fn extract_outbox_relays_filters_and_caps() {
    let keys = Keys::generate();
    let event = build_event(
        &keys,
        KIND_RELAY_LIST,
        "",
        vec![
            tag(&["r", "wss://existing.example"]),
            tag(&["r", "wss://read-only.example", "read"]),
            tag(&["r", "ws://insecure.example", "write"]),
            tag(&["r", "https://not-ws.example"]),
            tag(&["r", "wss://write-one.example", "WRITE"]),
            tag(&["r", "wss://write-one.example"]),
            tag(&["r", "wss://unmarked-two.example"]),
            tag(&["r", "wss://capped-three.example", "write"]),
            tag(&["p", "ignored"]),
            tag(&["r", "   "]),
        ],
        1_700_000_000,
    );

    let mut existing = HashSet::new();
    existing.insert("wss://existing.example".to_string());

    let outbox = extract_outbox_relays(&event, &existing, 2);
    assert_eq!(
        outbox,
        vec![
            "wss://write-one.example".to_string(),
            "wss://unmarked-two.example".to_string(),
        ]
    );
}

#[test]
fn parse_playlist_event_variants() {
    let keys = Keys::generate();

    // Wrong kind -> None
    let wrong = build_event(&keys, 1, "note", vec![], 100);
    assert!(parse_playlist_event(&wrong).is_none());

    // Full playlist with d/title/description/image/e/a tags and malformed `a` tags
    let pk = keys.public_key().to_hex();
    let valid_coord = format!("34235:{pk}:vid-1");
    let full = build_event(
        &keys,
        KIND_PLAYLIST,
        "fallback content",
        vec![
            tag(&["d", "my-list"]),
            tag(&["title", "Favorites"]),
            tag(&["description", "Best videos"]),
            tag(&["image", "https://archive.org/details/cov/img.jpg"]),
            tag(&["e", "deadbeef"]),
            tag(&["a", &valid_coord]),
            tag(&["a", "bad:coord"]),
            tag(&["a", "notanumber:abc:def"]),
            tag(&["a", "34235::missing-pk"]),
            tag(&["a", "34235:pk:   "]),
            tag(&["image", "ftp://ignored.example/x.jpg"]),
        ],
        1_700_000_123,
    );
    let parsed = parse_playlist_event(&full).expect("valid playlist");
    assert_eq!(parsed.identifier, "my-list");
    assert_eq!(parsed.title, "Favorites");
    assert_eq!(parsed.description, "Best videos");
    assert_eq!(
        parsed.image.as_deref(),
        Some("https://archive.org/download/cov/img.jpg")
    );
    assert_eq!(parsed.pubkey, pk);
    assert_eq!(parsed.created_at, 1_700_000_123);
    assert_eq!(parsed.item_refs.len(), 2);
    assert_eq!(parsed.item_refs[0].event_id.as_deref(), Some("deadbeef"));
    assert_eq!(parsed.item_refs[1].kind, Some(34235));
    assert_eq!(parsed.item_refs[1].pubkey.as_deref(), Some(pk.as_str()));
    assert_eq!(parsed.item_refs[1].identifier.as_deref(), Some("vid-1"));

    // Fallback title from identifier, description from content
    let id_fallback = build_event(
        &keys,
        KIND_PLAYLIST,
        "  content desc  ",
        vec![tag(&["d", "watch-later"])],
        200,
    );
    let parsed_id = parse_playlist_event(&id_fallback).expect("id fallback playlist");
    assert_eq!(parsed_id.title, "watch-later");
    assert_eq!(parsed_id.description, "content desc");

    // Fallback title "Untitled Playlist"
    let untitled = build_event(&keys, KIND_PLAYLIST, "", vec![], 300);
    let parsed_untitled = parse_playlist_event(&untitled).expect("untitled playlist");
    assert_eq!(parsed_untitled.title, "Untitled Playlist");
    assert_eq!(parsed_untitled.identifier, "");
}

#[test]
fn parse_video_event_kinds_and_nsfw_filtering() {
    let keys = Keys::generate();

    // Non-video kind rejected
    let note = build_event(
        &keys,
        1,
        "hello",
        vec![tag(&["url", "https://cdn.example/v.mp4"])],
        100,
    );
    assert!(parse_video_event(&note, true, &[]).is_none());

    // All four supported video/short kinds parse
    for kind in [
        KIND_ADDRESSABLE_VIDEO,
        KIND_REGULAR_VIDEO,
        KIND_ADDRESSABLE_SHORT,
        KIND_REGULAR_SHORT,
    ] {
        let ev = build_event(
            &keys,
            kind,
            "desc",
            vec![tag(&["url", "https://cdn.example/v.mp4"])],
            100,
        );
        let item = parse_video_event(&ev, true, &[]).expect("supported video kind");
        assert_eq!(item.kind, kind);
    }

    // NSFW filtering: content-warning
    let cw = build_event(
        &keys,
        KIND_ADDRESSABLE_VIDEO,
        "cw video",
        vec![
            tag(&["content-warning", "sensitive"]),
            tag(&["url", "https://cdn.example/v.mp4"]),
        ],
        100,
    );
    assert!(parse_video_event(&cw, true, &[]).is_none());
    assert!(parse_video_event(&cw, false, &[]).is_some());

    // NSFW filtering: t tags nsfw / adult (case-insensitive)
    for nsfw_tag in ["NSFW", "adult"] {
        let ev = build_event(
            &keys,
            KIND_REGULAR_VIDEO,
            "tagged",
            vec![
                tag(&["t", nsfw_tag]),
                tag(&["url", "https://cdn.example/v.mp4"]),
            ],
            100,
        );
        assert!(parse_video_event(&ev, true, &[]).is_none());
        assert!(parse_video_event(&ev, false, &[]).is_some());
    }
}

#[test]
fn parse_video_event_imeta_sorting_fallbacks_and_blossom() {
    let keys = Keys::generate();
    let mp4_720 = format!("https://origin.example/{SAMPLE_SHA256}.mp4");
    let hls_720 = "https://origin.example/master.m3u8";
    let webm_1080 = "https://origin.example/high.webm";
    let fallback_url = "https://backup.example/video.mp4";
    let thumb_url = "https://archive.org/details/vid/thumb.jpg";

    let ev = build_event(
        &keys,
        KIND_ADDRESSABLE_VIDEO,
        "body text",
        vec![
            tag(&["d", "demo-vid"]),
            tag(&["published_at", "1700000500"]),
            tag(&["t", "Rust"]),
            tag(&["t", "rust"]), // duplicate case-insensitive tag ignored
            tag(&["text-track", "https://cdn.example/en.vtt", "en"]),
            tag(&["text-track", "ftp://ignored/sub.vtt", "fr"]),
            tag(&[
                "imeta",
                &format!("url {mp4_720}"),
                "m video/mp4",
                "dim 1280x720",
                "duration 95.8",
                &format!("fallback {fallback_url}"),
                "fallback https://youtu.be/dQw4w9WgXcQ",
                &format!("x {SAMPLE_SHA256}"),
                &format!("image {thumb_url}"),
                "alt Immeta Title",
            ]),
            tag(&[
                "imeta",
                &format!("url {hls_720}"),
                "m application/vnd.apple.mpegurl",
                "dim 1280x720",
                &format!("x {SAMPLE_SHA256}"),
            ]),
            tag(&[
                "imeta",
                &format!("url {webm_1080}"),
                "m video/webm",
                "dim 1920x1080",
            ]),
            // YouTube-only imeta entry should be dropped
            tag(&["imeta", "url https://www.youtube.com/watch?v=abc123"]),
        ],
        1_700_000_000,
    );

    let blossom = vec![
        "https://blossom.example/".to_string(),
        "not-a-url".to_string(),
    ];
    let item = parse_video_event(&ev, true, &blossom).expect("parse imeta video");

    assert_eq!(item.identifier.as_deref(), Some("demo-vid"));
    assert_eq!(item.title, "Immeta Title");
    assert_eq!(item.published_at, 1_700_000_500);
    assert_eq!(item.duration_secs, 95);
    assert_eq!(
        item.thumbnail_url.as_deref(),
        Some("https://archive.org/download/vid/thumb.jpg")
    );
    assert_eq!(item.tags, vec!["Rust".to_string()]);
    assert_eq!(
        item.text_tracks,
        vec![("https://cdn.example/en.vtt".to_string(), "en".to_string())]
    );

    // Variants sorted by height desc, then format rank (HLS=2 > mp4=1 > other=0)
    assert_eq!(item.variants.len(), 3);
    assert_eq!(item.variants[0].url, webm_1080);
    assert_eq!(item.variants[0].quality.as_deref(), Some("1080p"));
    assert_eq!(item.variants[1].url, hls_720);
    assert!(item.variants[1].is_hls);
    assert_eq!(item.variants[2].url, mp4_720);
    assert_eq!(
        item.variants[2].fallback_urls,
        vec![fallback_url.to_string()]
    );

    // video_urls includes variants, then fallbacks, then Blossom failover URLs (skipping HLS)
    let expected_blossom = format!("https://blossom.example/{SAMPLE_SHA256}.mp4");
    assert_eq!(
        item.video_urls,
        vec![
            webm_1080.to_string(),
            hls_720.to_string(),
            mp4_720,
            fallback_url.to_string(),
            expected_blossom,
        ]
    );
}

#[test]
fn parse_video_event_legacy_tags_and_youtube_rejection() {
    let keys = Keys::generate();
    let legacy = build_event(
        &keys,
        KIND_REGULAR_VIDEO,
        "Check this https://example.com/page out",
        vec![
            tag(&["url", "https://archive.org/details/legacy-vid/movie.mp4"]),
            tag(&["m", "VIDEO/MP4"]),
            tag(&["dim", "640x360"]),
            tag(&["thumb", "https://cdn.example/thumb.png"]),
            tag(&["duration", "42.9"]),
            tag(&["published_at", "1700000010"]),
            tag(&["text-track", "https://cdn.example/cc.vtt"]),
            tag(&["t", "nostr"]),
        ],
        1_700_000_000,
    );
    let item = parse_video_event(&legacy, true, &[]).expect("parse legacy video");
    assert_eq!(item.title, "Check this out");
    assert_eq!(item.duration_secs, 42);
    assert_eq!(item.published_at, 1_700_000_010);
    assert_eq!(
        item.thumbnail_url.as_deref(),
        Some("https://cdn.example/thumb.png")
    );
    assert_eq!(
        item.video_urls,
        vec!["https://archive.org/download/legacy-vid/movie.mp4".to_string()]
    );
    assert_eq!(item.variants[0].quality.as_deref(), Some("360p"));
    assert_eq!(item.variants[0].mime_type.as_deref(), Some("video/mp4"));
    assert_eq!(
        item.text_tracks,
        vec![("https://cdn.example/cc.vtt".to_string(), String::new())]
    );
    assert_eq!(item.tags, vec!["nostr".to_string()]);

    // Legacy YouTube URL rejected
    let yt = build_event(
        &keys,
        KIND_REGULAR_VIDEO,
        "youtube",
        vec![tag(&["url", "https://youtu.be/abc123"])],
        100,
    );
    assert!(parse_video_event(&yt, true, &[]).is_none());

    // No title/alt/text falls back to "Untitled video"
    let untitled = build_event(
        &keys,
        KIND_REGULAR_VIDEO,
        "https://only-a-url.example",
        vec![tag(&["url", "https://cdn.example/movie.mp4"])],
        100,
    );
    let parsed_untitled = parse_video_event(&untitled, true, &[]).expect("untitled video");
    assert_eq!(parsed_untitled.title, "Untitled video");
}

#[test]
fn prefer_candidate_and_dedup_sorting() {
    // Addressable beats regular even if older
    assert!(prefer_candidate(
        KIND_ADDRESSABLE_VIDEO,
        10,
        KIND_REGULAR_VIDEO,
        999
    ));
    assert!(!prefer_candidate(
        KIND_REGULAR_VIDEO,
        999,
        KIND_ADDRESSABLE_VIDEO,
        10
    ));
    // Same class: newer wins
    assert!(prefer_candidate(
        KIND_ADDRESSABLE_SHORT,
        200,
        KIND_ADDRESSABLE_VIDEO,
        100
    ));
    assert!(!prefer_candidate(
        KIND_REGULAR_VIDEO,
        100,
        KIND_REGULAR_VIDEO,
        100
    ));

    let make_item = |id: &str, kind: u16, identifier: Option<&str>, published_at: u64| VideoItem {
        id: id.to_string(),
        kind,
        identifier: identifier.map(str::to_string),
        title: id.to_string(),
        description: String::new(),
        pubkey: "pk1".to_string(),
        author_profile: None,
        author_name: None,
        thumbnail_url: None,
        thumbnail_fallbacks: Vec::new(),
        duration_secs: 0,
        published_at,
        video_urls: Vec::new(),
        variants: Vec::new(),
        text_tracks: Vec::new(),
        tags: Vec::new(),
        content_warning: None,
        alias_ids: Vec::new(),
    };

    let mut dedup = HashMap::new();
    // Regular event for d="shared" is replaced by older addressable event
    insert_deduped_video(
        &mut dedup,
        make_item("reg-new", KIND_REGULAR_VIDEO, Some("shared"), 500),
        500,
    );
    insert_deduped_video(
        &mut dedup,
        make_item("addr-old", KIND_ADDRESSABLE_VIDEO, Some("shared"), 100),
        100,
    );
    // Newer addressable event replaces older addressable event
    insert_deduped_video(
        &mut dedup,
        make_item("addr-new", KIND_ADDRESSABLE_VIDEO, Some("shared"), 200),
        200,
    );
    // Non-addressable events dedup by (pubkey, id)
    insert_deduped_video(
        &mut dedup,
        make_item("ev-a", KIND_REGULAR_VIDEO, None, 300),
        300,
    );
    insert_deduped_video(
        &mut dedup,
        make_item("ev-b", KIND_REGULAR_VIDEO, None, 300),
        400,
    );

    let sorted = sorted_videos_from_dedup(dedup);
    let ids: Vec<&str> = sorted.iter().map(|v| v.id.as_str()).collect();
    assert_eq!(ids, vec!["ev-b", "ev-a", "addr-new"]);
    let winner = sorted.iter().find(|v| v.id == "addr-new").unwrap();
    assert!(winner.alias_ids.contains(&"addr-old".to_string()));
    assert!(winner.alias_ids.contains(&"reg-new".to_string()));
}

#[test]
fn extract_author_from_nip19_cases() {
    let keys = Keys::generate();
    let expected_pk = keys.public_key().to_hex();
    let npub = keys.public_key().to_bech32().expect("npub");

    assert_eq!(
        extract_author_from_nip19(&npub),
        Some((expected_pk.clone(), Vec::new()))
    );
    assert_eq!(
        extract_author_from_nip19(&format!("nostr:{npub}")),
        Some((expected_pk.clone(), Vec::new()))
    );
    assert_eq!(
        extract_author_from_nip19(&format!("https://nostu.be/p/{npub}?tab=videos")),
        Some((expected_pk.clone(), Vec::new()))
    );

    let relay = RelayUrl::parse("wss://relay.example.com").expect("relay url");
    let nprofile = Nip19Profile::new(keys.public_key(), [relay])
        .to_bech32()
        .expect("nprofile");
    assert_eq!(
        extract_author_from_nip19(&nprofile),
        Some((expected_pk, vec!["wss://relay.example.com".to_string()]))
    );

    assert!(extract_author_from_nip19("not a nip19 string").is_none());
    assert!(extract_author_from_nip19("npub1invalidbech32").is_none());
}

#[test]
fn extract_nip19_token_and_boundaries() {
    let keys = Keys::generate();
    let ev = build_event(&keys, 1, "hi", vec![], 100);
    let relay = RelayUrl::parse("wss://relay.example.com").expect("relay url");
    let nevent = Nip19Event::new(ev.id)
        .relays([relay.clone()])
        .to_bech32()
        .expect("nevent");
    let coord = Coordinate::new(Kind::from_u16(KIND_ADDRESSABLE_VIDEO), keys.public_key())
        .identifier("vid-1");
    let naddr = Nip19Coordinate::new(coord, [relay])
        .to_bech32()
        .expect("naddr");

    assert_eq!(extract_nip19_token(&nevent), Some(nevent.as_str()));
    assert_eq!(
        extract_nip19_token(&format!("nostr:{naddr}")),
        Some(naddr.as_str())
    );
    assert_eq!(
        extract_nip19_token(&format!("https://nostu.be/v/{nevent}#comments")),
        Some(nevent.as_str())
    );
    // Preceded by alphanumeric character -> not a word boundary.
    assert_eq!(extract_nip19_token(&format!("foo{nevent}")), None);
    assert_eq!(extract_nip19_token("no token here"), None);
}

#[test]
fn blossom_hash_and_mime_helpers() {
    let url_with_ext = format!("https://cdn.example/files/{SAMPLE_SHA256}.WEBM");
    assert_eq!(
        extract_blossom_hash_and_ext(&url_with_ext),
        Some((SAMPLE_SHA256.to_string(), Some("webm".to_string())))
    );

    let url_no_ext = format!("https://cdn.example/{SAMPLE_SHA256}");
    assert_eq!(
        extract_blossom_hash_and_ext(&url_no_ext),
        Some((SAMPLE_SHA256.to_string(), None))
    );

    assert_eq!(
        extract_blossom_hash_and_ext("https://cdn.example/not-a-hash.mp4"),
        None
    );

    assert_eq!(ext_from_mime_type(Some("video/mp4")), Some("mp4"));
    assert_eq!(ext_from_mime_type(Some("VIDEO/WEBM")), Some("webm"));
    assert_eq!(ext_from_mime_type(Some("video/quicktime")), Some("mov"));
    assert_eq!(ext_from_mime_type(Some("video/x-m4v")), Some("m4v"));
    assert_eq!(
        ext_from_mime_type(Some("application/dash+xml")),
        Some("mpd")
    );
    assert_eq!(ext_from_mime_type(Some("text/plain")), None);
    assert_eq!(ext_from_mime_type(None), None);

    // Hash from imeta, extension from URL
    let v_imeta_hash = VideoVariant {
        url: "https://cdn.example/video.mov".to_string(),
        mime_type: Some("video/mp4".to_string()),
        dimensions: None,
        quality: None,
        fallback_urls: Vec::new(),
        is_hls: false,
    };
    assert_eq!(
        resolve_blossom_hash_and_ext(&v_imeta_hash, Some(SAMPLE_SHA256)),
        Some((SAMPLE_SHA256.to_string(), "mov".to_string()))
    );

    // Hash from fallback URL, extension from mime type
    let v_fallback_hash = VideoVariant {
        url: "https://cdn.example/stream".to_string(),
        mime_type: Some("video/webm".to_string()),
        dimensions: None,
        quality: None,
        fallback_urls: vec![url_no_ext],
        is_hls: false,
    };
    assert_eq!(
        resolve_blossom_hash_and_ext(&v_fallback_hash, None),
        Some((SAMPLE_SHA256.to_string(), "webm".to_string()))
    );

    // No hash anywhere -> None
    let v_no_hash = VideoVariant {
        url: "https://cdn.example/movie.mp4".to_string(),
        mime_type: Some("video/mp4".to_string()),
        dimensions: None,
        quality: None,
        fallback_urls: Vec::new(),
        is_hls: false,
    };
    assert_eq!(resolve_blossom_hash_and_ext(&v_no_hash, None), None);
}

#[test]
fn url_media_dim_duration_and_strip_helpers() {
    assert_eq!(
        normalize_archive_org_url("https://archive.org/details/item/file.mp4"),
        "https://archive.org/download/item/file.mp4"
    );
    assert_eq!(
        normalize_archive_org_url("https://archive.org/details/item-only"),
        "https://archive.org/details/item-only"
    );
    assert_eq!(
        normalize_archive_org_url("https://example.com/details/a/b"),
        "https://example.com/details/a/b"
    );
    assert_eq!(normalize_archive_org_url("not a url"), "not a url");

    assert!(is_http_url("https://example.com/video.mp4"));
    assert!(is_http_url("http://example.com"));
    assert!(!is_http_url("ftp://example.com"));
    assert!(!is_http_url("javascript:alert(1)"));
    assert!(!is_http_url("not-a-url"));

    assert!(is_youtube_url("https://youtube.com/watch?v=1"));
    assert!(is_youtube_url("https://www.youtube.com/watch?v=1"));
    assert!(is_youtube_url("https://youtu.be/abc"));
    assert!(is_youtube_url("https://m.youtu.be/abc"));
    assert!(!is_youtube_url("https://notyoutube.com/watch?v=1"));
    assert!(!is_youtube_url("not-a-url"));

    assert!(is_playable_media("https://cdn.example/a.mp4", None));
    assert!(is_playable_media("https://cdn.example/a.m3u8", None));
    assert!(is_playable_media(
        "https://cdn.example/noext",
        Some("video/webm")
    ));
    assert!(is_playable_media(
        "https://cdn.example/noext",
        Some("application/x-mpegurl")
    ));
    assert!(!is_playable_media(
        "https://cdn.example/pic.jpg",
        Some("image/jpeg")
    ));

    assert_eq!(parse_duration_secs("12.5"), Some(12.5));
    assert_eq!(parse_duration_secs("0"), Some(0.0));
    assert_eq!(parse_duration_secs("-1"), None);
    assert_eq!(parse_duration_secs("NaN"), None);
    assert_eq!(parse_duration_secs("abc"), None);

    assert_eq!(parse_dim_height("1920x1080"), Some(1080));
    assert_eq!(parse_dim_height("640X480"), Some(480));
    assert_eq!(parse_dim_height("0x720"), None);
    assert_eq!(parse_dim_height("1280x0"), None);
    assert_eq!(parse_dim_height("invalid"), None);

    assert_eq!(
        strip_urls("Hello https://example.com/a  world http://foo.bar/b!"),
        "Hello world"
    );
    assert_eq!(strip_urls("https://only.example/url"), "");
    assert_eq!(strip_urls("  plain   text  "), "plain text");
}

#[test]
fn map_search_hits_filters_and_maps_fields() {
    let payload = serde_json::json!({
        "hits": [
            {
                "event_id": "ev1",
                "title": "  Bitcoin Talk  ",
                "content_preview": "  A show about Bitcoin  ",
                "pubkey": "abcdef1234567890",
                "kind": 34235,
                "created_at": 1700000000,
                "published_at": 1700000100,
                "duration": 95.7,
                "thumbnail": "https://cdn.example/thumb.jpg",
                "videoUrl": "https://blossom.example/0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.mp4",
                "tags": ["Bitcoin", "#Nostr", "bitcoin", "   "],
                "mimeType": "video/mp4",
                "dimensions": "1920x1080",
                "textTracks": [
                    { "url": "https://cdn.example/subs.vtt", "lang": "de" },
                    { "url": "javascript:alert(1)", "lang": "en" }
                ],
                "contentWarning": null
            },
            {
                "event_id": "ev-youtube",
                "title": "YouTube",
                "content_preview": "",
                "pubkey": "pk2",
                "kind": 21,
                "created_at": 1700000001,
                "videoUrl": "https://www.youtube.com/watch?v=abc",
                "tags": []
            },
            {
                "event_id": "ev-missing",
                "title": "No media",
                "content_preview": "",
                "pubkey": "pk3",
                "kind": 21,
                "created_at": 1700000002,
                "videoUrl": null,
                "tags": []
            },
            {
                "event_id": "ev-nsfw",
                "title": "NSFW",
                "content_preview": "",
                "pubkey": "pk4",
                "kind": 21,
                "created_at": 1700000003,
                "videoUrl": "https://cdn.example/nsfw.mp4",
                "tags": [],
                "contentWarning": "NSFW"
            }
        ]
    });
    let response: SearchResponse = serde_json::from_value(payload).expect("parse response");
    let servers = normalize_blossom_servers(&[
        "https://blossom.one/".to_string(),
        "  https://blossom.two  ".to_string(),
        "not-a-url".to_string(),
    ]);

    let hidden: Vec<VideoItem> = response
        .hits
        .into_iter()
        .filter_map(|hit| map_search_hit(hit, true, &servers))
        .collect();
    assert_eq!(hidden.len(), 1);
    let item = &hidden[0];
    assert_eq!(item.id, "ev1");
    assert_eq!(item.title, "Bitcoin Talk");
    assert_eq!(item.description, "A show about Bitcoin");
    assert_eq!(item.duration_secs, 95);
    assert_eq!(item.published_at, 1700000100);
    assert_eq!(item.tags, vec!["Bitcoin", "Nostr"]);
    assert_eq!(item.variants.len(), 1);
    assert_eq!(item.variants[0].quality.as_deref(), Some("1080p"));
    assert_eq!(
        item.video_urls.len(),
        3,
        "primary url plus two blossom mirrors"
    );
    assert!(item.video_urls[1].starts_with("https://blossom.one/0123456789abcdef"));
    assert_eq!(
        item.text_tracks,
        vec![("https://cdn.example/subs.vtt".to_string(), "de".to_string())]
    );

    // Allowing NSFW also returns the warning hit, but still skips non-playable hits.
    let shown: Vec<VideoItem> = serde_json::from_value(serde_json::json!({
        "hits": [{
            "event_id": "ev-nsfw",
            "title": "NSFW",
            "content_preview": "",
            "pubkey": "pk4",
            "kind": 21,
            "created_at": 1700000003,
            "videoUrl": "https://cdn.example/nsfw.mp4",
            "tags": [],
            "contentWarning": "NSFW"
        }]
    }))
    .map(|resp: SearchResponse| {
        resp.hits
            .into_iter()
            .filter_map(|hit| map_search_hit(hit, false, &servers))
            .collect::<Vec<_>>()
    })
    .expect("parse nsfw response");
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].id, "ev-nsfw");
    assert_eq!(shown[0].content_warning.as_deref(), Some("NSFW"));
}

#[test]
fn search_query_params_serializes_options_and_safety() {
    let defaults = search_query_params(&SearchOptions::default(), &SearchSafety::default());
    assert_eq!(defaults, vec![("nsfwFilter", "hide".to_string())]);

    let options = SearchOptions {
        search_type: SearchType::Shorts,
        duration: SearchDuration::Medium,
        date: SearchDate::Week,
        sort: SearchSort::Newest,
        features: vec![
            SearchFeature::Captions,
            SearchFeature::Hd,
            SearchFeature::Nostr,
        ],
    };
    let safety = SearchSafety {
        nsfw_filter: "warning".to_string(),
        preset_pubkey: Some("  abc123  ".to_string()),
    };
    assert_eq!(
        search_query_params(&options, &safety),
        vec![
            ("type", "shorts".to_string()),
            ("duration", "medium".to_string()),
            ("date", "week".to_string()),
            ("sort", "newest".to_string()),
            ("feature", "captions".to_string()),
            ("feature", "hd".to_string()),
            ("feature", "nostr".to_string()),
            ("nsfwFilter", "warning".to_string()),
            ("presetPubkey", "abc123".to_string()),
        ]
    );

    let unknown = SearchSafety {
        nsfw_filter: "bogus".to_string(),
        preset_pubkey: Some("   ".to_string()),
    };
    assert_eq!(
        search_query_params(&SearchOptions::default(), &unknown),
        vec![("nsfwFilter", "hide".to_string())]
    );
    let show = SearchSafety {
        nsfw_filter: "show".to_string(),
        preset_pubkey: None,
    };
    assert_eq!(
        search_query_params(&SearchOptions::default(), &show),
        vec![("nsfwFilter", "show".to_string())]
    );
}

#[test]
fn related_hits_map_and_filter() {
    let payload = serde_json::json!({
        "hits": [
            {
                "id": "rel1",
                "identifier": "  intro  ",
                "kind": 34235,
                "pubkey": " pk1 ",
                "title": "  Related Video  ",
                "urls": [
                    "https://cdn.example/a.mp4",
                    "https://cdn.example/a.mp4",
                    "https://www.youtube.com/watch?v=abc",
                    "not-a-url",
                    "https://cdn.example/b.mp4"
                ],
                "images": ["https://cdn.example/img.jpg"],
                "thumbnailVariants": [
                    { "url": "javascript:alert(1)", "fallbackUrls": ["https://cdn.example/thumb.jpg"] }
                ],
                "duration": 42.9,
                "created_at": 1700000000,
                "published_at": 1700000100,
                "contentWarning": " NSFW ",
                "type": "videos"
            },
            {
                "id": "rel-youtube",
                "kind": 21,
                "pubkey": "pk2",
                "title": "YouTube only",
                "urls": ["https://youtu.be/abc"],
                "images": [],
                "thumbnailVariants": [],
                "duration": 10,
                "created_at": 1700000001
            },
            {
                "id": "rel-no-url",
                "kind": 21,
                "pubkey": "pk3",
                "title": "No url",
                "urls": ["ftp://cdn.example/a.mp4"],
                "images": [],
                "thumbnailVariants": [],
                "duration": 10,
                "created_at": 1700000002
            },
            {
                "id": "rel-unsupported",
                "kind": 1,
                "pubkey": "pk4",
                "title": "Note",
                "urls": ["https://cdn.example/c.mp4"],
                "images": [],
                "thumbnailVariants": [],
                "duration": 10,
                "created_at": 1700000003
            }
        ]
    });
    let response: RelatedResponse = serde_json::from_value(payload).expect("parse related");

    let shown: Vec<VideoItem> = response
        .hits
        .into_iter()
        .filter_map(|hit| map_related_hit(hit, false, &[]))
        .collect();
    assert_eq!(shown.len(), 1);
    let item = &shown[0];
    assert_eq!(item.id, "rel1");
    // NAT-001: addressable `d` identifier is preserved verbatim without trimming.
    assert_eq!(item.identifier.as_deref(), Some("  intro  "));
    assert_eq!(item.title, "Related Video");
    assert_eq!(item.pubkey, "pk1");
    assert_eq!(item.duration_secs, 42);
    assert_eq!(item.published_at, 1700000100);
    assert_eq!(item.content_warning.as_deref(), Some("NSFW"));
    assert_eq!(
        item.thumbnail_url.as_deref(),
        Some("https://cdn.example/thumb.jpg")
    );
    assert_eq!(
        item.video_urls,
        vec![
            "https://cdn.example/a.mp4".to_string(),
            "https://cdn.example/b.mp4".to_string()
        ]
    );
    assert_eq!(item.variants.len(), 1);
    assert_eq!(item.variants[0].url, "https://cdn.example/a.mp4");
    assert_eq!(
        item.variants[0].fallback_urls,
        vec!["https://cdn.example/b.mp4"]
    );
    assert!(!item.variants[0].is_hls);
    assert!(item.tags.is_empty());
    assert!(item.text_tracks.is_empty());
    assert!(item.description.is_empty());

    let hidden: Vec<VideoItem> = serde_json::from_value(serde_json::json!({
        "hits": [{
            "id": "rel-nsfw",
            "kind": 21,
            "pubkey": "pk",
            "title": "NSFW",
            "urls": ["https://cdn.example/nsfw.mp4"],
            "images": [],
            "thumbnailVariants": [],
            "duration": 0,
            "created_at": 1700000000,
            "contentWarning": "NSFW"
        }]
    }))
    .map(|resp: RelatedResponse| {
        resp.hits
            .into_iter()
            .filter_map(|hit| map_related_hit(hit, true, &[]))
            .collect::<Vec<_>>()
    })
    .expect("parse nsfw related");
    assert!(hidden.is_empty());
}

#[test]
fn parse_video_event_sets_content_warning() {
    let keys = Keys::generate();
    let explicit = build_event(
        &keys,
        KIND_ADDRESSABLE_VIDEO,
        "explicit",
        vec![
            tag(&["content-warning", "sensitive"]),
            tag(&["url", "https://cdn.example/v.mp4"]),
        ],
        100,
    );
    assert!(parse_video_event(&explicit, true, &[]).is_none());
    let item = parse_video_event(&explicit, false, &[]).expect("explicit warning parsed");
    assert_eq!(item.content_warning.as_deref(), Some("sensitive"));

    let tagged = build_event(
        &keys,
        KIND_REGULAR_VIDEO,
        "tagged",
        vec![
            tag(&["t", "NSFW"]),
            tag(&["url", "https://cdn.example/v.mp4"]),
        ],
        100,
    );
    assert!(parse_video_event(&tagged, true, &[]).is_none());
    let item = parse_video_event(&tagged, false, &[]).expect("nsfw tag parsed");
    assert_eq!(item.content_warning.as_deref(), Some("NSFW"));

    let clean = build_event(
        &keys,
        KIND_REGULAR_VIDEO,
        "clean",
        vec![tag(&["url", "https://cdn.example/v.mp4"])],
        100,
    );
    let item = parse_video_event(&clean, true, &[]).expect("clean parsed");
    assert_eq!(item.content_warning, None);
}

#[tokio::test]
#[ignore = "requires network access to search.nostu.be"]
async fn live_search_service_smoke() {
    let options = SearchOptions::default();
    let safety = SearchSafety::default();
    let results = search_videos("bitcoin", 5, 0, &options, &safety, &[])
        .await
        .expect("search request");
    assert!(!results.is_empty());
    assert!(results.iter().all(|v| !v.video_urls.is_empty()));

    let tagged = fetch_tag_videos("#Nostr", 5, 0, &options, &safety, &[])
        .await
        .expect("tag request");
    assert!(!tagged.is_empty());
    assert!(
        tagged
            .iter()
            .all(|v| v.tags.iter().any(|t| t.eq_ignore_ascii_case("nostr")))
    );

    let related = fetch_related_videos(&results[0].id, 5, &safety, &[])
        .await
        .expect("related request");
    assert!(!related.is_empty());
    assert!(related.iter().all(|v| !v.video_urls.is_empty()));
    assert!(related.iter().all(|v| v.id != results[0].id));

    let shorts_options = SearchOptions {
        search_type: SearchType::Shorts,
        sort: SearchSort::Newest,
        ..SearchOptions::default()
    };
    let shorts = search_videos("nostr", 5, 0, &shorts_options, &safety, &[])
        .await
        .expect("filtered search");
    assert!(!shorts.is_empty());
    assert!(shorts.iter().all(|v| matches!(v.kind, 22 | 34236)));
}

fn video_with_primary_url(url: &str, kind: u16, pubkey: &str) -> VideoItem {
    VideoItem {
        id: "video-id".to_string(),
        kind,
        identifier: None,
        title: "Video".to_string(),
        description: String::new(),
        pubkey: pubkey.to_string(),
        author_profile: None,
        author_name: None,
        thumbnail_url: None,
        thumbnail_fallbacks: Vec::new(),
        duration_secs: 0,
        published_at: 0,
        video_urls: vec![url.to_string()],
        variants: vec![VideoVariant {
            url: url.to_string(),
            mime_type: Some("video/mp4".to_string()),
            dimensions: None,
            quality: None,
            fallback_urls: Vec::new(),
            is_hls: url.to_ascii_lowercase().contains(".m3u8"),
        }],
        text_tracks: Vec::new(),
        tags: Vec::new(),
        content_warning: None,
        alias_ids: Vec::new(),
    }
}

#[test]
fn published_at_validation_rejects_date_shaped_and_millisecond_values() {
    // YYYYMMDD-style tag values must not be treated as Unix seconds.
    assert_eq!(parse_published_at("20251222"), None);
    assert_eq!(parse_published_at("1700000000000"), None);
    assert_eq!(parse_published_at("not-a-number"), None);
    assert_eq!(parse_published_at("1700000500"), Some(1_700_000_500));
    let future = Timestamp::now().as_secs() + 30 * 86_400;
    assert_eq!(parse_published_at(&future.to_string()), None);
    assert_eq!(
        normalize_published_at(Some(20_251_222), 1_700_000_500),
        1_700_000_500
    );
    assert_eq!(
        normalize_published_at(Some(1_700_000_400), 1_700_000_500),
        1_700_000_400
    );
}

#[test]
fn video_frame_thumbnail_url_uses_preset_for_blossom_and_insecure_otherwise() {
    let hash = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let author = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
    let blossom_url = format!("https://blossom.example/{hash}.mp4");
    let video = video_with_primary_url(&blossom_url, KIND_ADDRESSABLE_VIDEO, author);
    let generated = video_frame_thumbnail_url(&video).expect("blossom preset URL");
    assert!(generated.starts_with(&format!(
        "{IMGPROXY_BASE_URL}/v1/preset/feed-preview-v1/{hash}.mp4?"
    )));
    assert!(generated.contains("xs=blossom.example"));
    assert!(generated.contains(&format!("as={author}")));

    let direct_url = format!("https://video.nostr.build/{hash}.mp4");
    let direct = video_with_primary_url(&direct_url, KIND_REGULAR_VIDEO, "abc");
    let generated = video_frame_thumbnail_url(&direct).expect("insecure URL");
    assert!(generated.starts_with(&format!(
        "{IMGPROXY_BASE_URL}/insecure/f:webp/q:82/rs:fit:480:480/plain/"
    )));
    assert!(generated.contains("video%2Enostr%2Ebuild"));

    let nested_url = format!("https://cdn.example/media/{hash}.mp4");
    let nested = video_with_primary_url(&nested_url, KIND_REGULAR_VIDEO, author);
    let generated = video_frame_thumbnail_url(&nested).expect("nested insecure URL");
    assert!(generated.contains("/insecure/"));

    let hls = video_with_primary_url(
        "https://cdn.example/master.m3u8",
        KIND_REGULAR_VIDEO,
        author,
    );
    assert!(video_frame_thumbnail_url(&hls).is_none());
    let youtube = video_with_primary_url(
        "https://www.youtube.com/watch?v=abc",
        KIND_REGULAR_VIDEO,
        author,
    );
    assert!(video_frame_thumbnail_url(&youtube).is_none());
}

#[test]
fn page_cursor_follows_selected_items_not_sparse_relay_outliers() {
    let (cursor, exhausted) = page_cursor(Some(1_797_734_767), Some(1_789_721_552), None, false);
    assert_eq!(cursor, Some(1_797_734_767));
    assert!(!exhausted);

    let (cursor, exhausted) = page_cursor(None, Some(1_700_000_000), None, false);
    assert_eq!(cursor, Some(1_700_000_000));
    assert!(!exhausted);
    assert_eq!(page_cursor(None, None, None, true), (None, true));
    assert!(page_cursor(None, Some(100), Some(100), false).1);
}

#[test]
fn parse_video_event_keeps_http_thumbnail_candidates_in_order() {
    let keys = Keys::generate();
    let ev = build_event(
        &keys,
        KIND_REGULAR_VIDEO,
        "desc",
        vec![
            tag(&[
                "imeta",
                "url https://cdn.example/v.mp4",
                "m video/mp4",
                "image htree://nhash1abc/thumbnail.jpg",
                "image https://a.example/one.jpg",
                "image https://b.example/two.jpg",
            ]),
            tag(&["thumb", "https://a.example/one.jpg"]),
        ],
        100,
    );
    let item = parse_video_event(&ev, true, &[]).expect("video");
    assert_eq!(
        item.thumbnail_url.as_deref(),
        Some("https://a.example/one.jpg")
    );
    assert_eq!(item.thumbnail_fallbacks, vec!["https://b.example/two.jpg"]);
}

fn thumbnail_candidates(video: &VideoItem, use_proxy: bool, servers: &[String]) -> Vec<String> {
    ImageRequest::video(video, use_proxy).candidates(ImageKind::Video, use_proxy, servers)
}

#[test]
fn thumbnail_candidates_cascade_with_and_without_proxy() {
    let hash = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let author = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
    let mut video = video_with_primary_url(
        &format!("https://blossom.example/{hash}.mp4"),
        KIND_REGULAR_VIDEO,
        author,
    );
    let image = format!("https://dead.example/{hash}.jpg");
    video.thumbnail_url = Some(image.clone());
    video.thumbnail_fallbacks = vec!["https://plain.example/thumb.png".to_string()];
    let servers = vec![
        "https://mirror.one/".to_string(),
        "https://dead.example".to_string(),
    ];

    let offline = thumbnail_candidates(&video, false, &servers);
    assert_eq!(
        offline,
        vec![
            image.clone(),
            format!("https://mirror.one/{hash}.jpg"),
            "https://plain.example/thumb.png".to_string(),
        ]
    );
    assert!(offline.iter().all(|u| !u.starts_with(IMGPROXY_BASE_URL)));

    let online = thumbnail_candidates(&video, true, &servers);
    assert!(online[0].starts_with(&format!(
        "{IMGPROXY_BASE_URL}/v1/preset/feed-preview-v1/{hash}.jpg?"
    )));
    assert!(online[0].contains(&format!("as={author}")));
    assert_eq!(online[1], image);
    assert_eq!(online[2], format!("https://mirror.one/{hash}.jpg"));
    assert!(online[3].starts_with(&format!("{IMGPROXY_BASE_URL}/insecure/")));
    assert_eq!(online[4], "https://plain.example/thumb.png");
    assert_eq!(online.last(), video_frame_thumbnail_url(&video).as_ref());
    assert_eq!(online.len(), 6);

    // The cache key stays the first event image regardless of the proxy setting.
    assert_eq!(video_thumbnail_key(&video, false), Some(image.clone()));
    assert_eq!(video_thumbnail_key(&video, true), Some(image));
}

#[test]
fn thumbnail_candidates_without_image_need_the_proxy() {
    let mut video = video_with_primary_url("https://cdn.example/v.mp4", KIND_REGULAR_VIDEO, "abc");
    video.thumbnail_url = Some("htree://nhash1abc/thumbnail.jpg".to_string());
    assert!(thumbnail_candidates(&video, false, &[]).is_empty());
    assert_eq!(video_thumbnail_key(&video, false), None);
    let online = thumbnail_candidates(&video, true, &[]);
    assert_eq!(online, vec![video_frame_thumbnail_url(&video).unwrap()]);
    assert_eq!(
        video_thumbnail_key(&video, true),
        video_frame_thumbnail_url(&video)
    );
}

#[test]
fn video_frame_thumbnail_url_adds_extension_for_extensionless_blossom_hash() {
    let hash = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let video = video_with_primary_url(
        &format!("https://media.divine.video/{hash}"),
        KIND_ADDRESSABLE_SHORT,
        "abc",
    );
    let url = video_frame_thumbnail_url(&video).expect("preset URL");
    assert!(url.starts_with(&format!(
        "{IMGPROXY_BASE_URL}/v1/preset/feed-preview-v1/{hash}.mp4?"
    )));
    assert!(url.contains("xs=media.divine.video"));
}

#[test]
fn parse_video_event_marks_adult_platform_imports_as_nsfw() {
    let keys = Keys::generate();
    let imeta = tag(&["imeta", "url https://cdn.example/v.mp4", "m video/mp4"]);
    for marker in [
        tag(&["d", "pmvhaven-69d656db51cd5544dab7343e"]),
        tag(&["client", "PornTubeAI"]),
        tag(&["source", "xhamster"]),
        tag(&["t", "hentai"]),
    ] {
        let ev = build_event(
            &keys,
            KIND_ADDRESSABLE_VIDEO,
            "desc",
            vec![imeta.clone(), marker],
            100,
        );
        assert!(
            parse_video_event(&ev, true, &[]).is_none(),
            "hidden when NSFW is hidden"
        );
        let shown = parse_video_event(&ev, false, &[]).expect("shown with warning");
        assert_eq!(shown.content_warning.as_deref(), Some("NSFW"));
    }
    let plain = build_event(
        &keys,
        KIND_ADDRESSABLE_VIDEO,
        "desc",
        vec![imeta, tag(&["d", "my-pmvhaven-review"])],
        100,
    );
    assert!(parse_video_event(&plain, true, &[]).is_some());
}

#[test]
fn image_kinds_select_preset_bounds_and_ordered_mirrors() {
    let author = "ab".repeat(32);
    let source = format!("https://origin.test/{SAMPLE_SHA256}.jpg");
    let mirror = format!("https://mirror.test/{SAMPLE_SHA256}.jpg");
    let servers = vec![
        "https://origin.test/".into(),
        "https://mirror.test".into(),
        "https://mirror.test/".into(),
        IMGPROXY_BASE_URL.into(),
    ];
    for (kind, preset, bounds) in [
        (ImageKind::Avatar, "profile-avatar-v1", (128, 128)),
        (ImageKind::Banner, "embed-card-v1", (1200, 300)),
        (ImageKind::Poster, "feed-preview-v1", (480, 270)),
        (ImageKind::Video, "feed-preview-v1", (480, 560)),
    ] {
        assert_eq!(kind.bounds(), bounds);
        let direct = image_candidates(kind, [source.as_str()], &author, false, &servers);
        assert_eq!(direct, [source.clone(), mirror.clone()]);
        let proxied = image_candidates(
            kind,
            [source.as_str(), source.as_str()],
            &author,
            true,
            &servers,
        );
        assert_eq!(
            proxied[0],
            format!(
                "{IMGPROXY_BASE_URL}/v1/preset/{preset}/{SAMPLE_SHA256}.jpg?xs=origin.test&as={author}"
            )
        );
        assert_eq!(proxied[1..], direct);
        let external = image_candidates(kind, ["https://cdn.test/photo.jpg"], "", true, &servers);
        assert!(external[0].starts_with(&format!("{IMGPROXY_BASE_URL}/insecure/")));
        assert_eq!(&external[1..], ["https://cdn.test/photo.jpg"]);
    }
}

#[test]
fn disabled_proxy_excludes_event_supplied_proxy_and_keeps_raw_fallback() {
    let mut video =
        video_with_primary_url("https://cdn.test/video.mp4", KIND_REGULAR_VIDEO, "author");
    video.thumbnail_url = Some("https://IMGPROXY.nostu.be.:443/test".into());
    video.thumbnail_fallbacks = vec!["https://cdn.test/raw.jpg".into()];
    assert_eq!(
        thumbnail_candidates(&video, false, &[]),
        ["https://cdn.test/raw.jpg"]
    );
    assert!(
        image_candidates(
            ImageKind::Avatar,
            [IMGPROXY_BASE_URL, "file:///image"],
            "",
            false,
            &[]
        )
        .is_empty()
    );
}

#[test]
fn dropped_videos_take_no_place_on_a_page() {
    let video = |keys: &Keys, id: &str, dim: &str, at: u64| {
        let imeta = format!("url https://example.com/{id}.mp4");
        let tags = vec![
            tag(&["d", id]),
            tag(&["title", id]),
            tag(&["imeta", &imeta, "m video/mp4", &format!("dim {dim}")]),
        ];
        build_event(keys, KIND_ADDRESSABLE_VIDEO, "", tags, at)
    };
    let (ann, ben) = (Keys::generate(), Keys::generate());
    let day = 86_400;
    let events = [
        video(&ben, "tall-1", "1080x1920", 10 * day + 9),
        video(&ben, "tall-2", "1080x1920", 9 * day + 9),
        video(&ann, "tall-3", "1080x1920", 8 * day + 9),
        // Same author and day as the one before.
        video(&ann, "wide-1", "1920x1080", 8 * day + 5),
        video(&ann, "wide-2", "1920x1080", 7 * day),
        video(&ann, "wide-3", "1920x1080", 6 * day),
    ];
    let page = video_page(&events, 2, None, &[], false, true, crate::belongs_on_home);
    let titles: Vec<_> = page.videos.iter().map(|v| v.title.as_str()).collect();
    assert_eq!(titles, ["wide-1", "wide-2"]);
    assert_eq!(page.oldest_created_at, Some(7 * day));
}
