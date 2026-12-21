use super::*;

#[test]
fn parse_search_intent_recognizes_tags_and_queries() {
    assert_eq!(parse_search_intent("   "), SearchIntent::Empty);
    assert_eq!(parse_search_intent("#"), SearchIntent::Empty);
    assert_eq!(parse_search_intent("#   "), SearchIntent::Empty);
    assert_eq!(
        parse_search_intent("  #Nostr "),
        SearchIntent::Tag("nostr".to_string())
    );
    assert_eq!(
        parse_search_intent("# bitcoin"),
        SearchIntent::Tag("bitcoin".to_string())
    );
    assert_eq!(
        parse_search_intent("  bitcoin talk "),
        SearchIntent::Query("bitcoin talk".to_string())
    );
    assert_eq!(
        parse_search_intent("C++ #tag"),
        SearchIntent::Query("C++ #tag".to_string())
    );
}

fn test_video(id: &str, kind: u16, dimensions: Option<&str>) -> VideoItem {
    VideoItem {
        id: id.to_string(),
        kind,
        identifier: None,
        title: format!("Video {id}"),
        description: String::new(),
        pubkey: "abcdef1234567890".to_string(),
        author_profile: None,
        author_name: None,
        thumbnail_url: None,
        duration_secs: 0,
        published_at: 0,
        video_urls: vec!["https://cdn.example/v.mp4".to_string()],
        variants: vec![VideoVariant {
            url: "https://cdn.example/v.mp4".to_string(),
            mime_type: Some("video/mp4".to_string()),
            dimensions: dimensions.map(ToOwned::to_owned),
            quality: None,
            fallback_urls: Vec::new(),
            is_hls: false,
        }],
        text_tracks: Vec::new(),
        tags: Vec::new(),
        content_warning: None,
        alias_ids: Vec::new(),
    }
}

#[test]
fn grid_card_width_fills_available_width_without_remains() {
    for available in [1280.0_f32, 960.0, 760.0, 1400.0] {
        let (width, cols) = grid_card_width(available, 250.0, 16.0, 6);
        let total = width * cols as f32 + 16.0 * cols.saturating_sub(1) as f32;
        assert!(
            (total - available).abs() < 0.05,
            "{available} -> {width}x{cols}"
        );
        assert!(width >= 250.0 || cols == 1);
    }
    let (width, cols) = grid_card_width(1280.0, 250.0, 16.0, 6);
    assert_eq!(cols, 4);
    assert!((width - 308.0).abs() < 0.01);
}

#[test]
fn portrait_orientation_prefers_dimensions_and_short_kind() {
    assert_eq!(parse_dimensions("1080x1920"), Some((1080, 1920)));
    assert_eq!(parse_dimensions("bad"), None);
    let portrait_dim = test_video("a", 34235, Some("1080x1920"));
    assert!(is_portrait_video(&portrait_dim));
    let landscape = test_video("b", 34235, Some("1920x1080"));
    assert!(!is_portrait_video(&landscape));
    let short_no_dim = test_video("c", 34236, None);
    assert!(is_portrait_video(&short_no_dim));
    assert!(is_short_video(&short_no_dim));
    assert!(!is_short_video(&landscape));
}

#[test]
fn next_queue_item_advances_and_stops_at_end() {
    let videos = vec![test_video("a", 34235, None), test_video("b", 34235, None)];
    let (next, num, total) = next_queue_item(&videos, Some("a")).expect("next item");
    assert_eq!(next.id, "b");
    assert_eq!((num, total), (2, 2));
    assert!(next_queue_item(&videos, Some("b")).is_none());
    assert!(next_queue_item(&videos, None).is_none());
}
