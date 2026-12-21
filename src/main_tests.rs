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
        thumbnail_fallbacks: Vec::new(),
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
fn parse_video_chapters_matches_web_rules() {
    let desc = "\
not a chapter
00:00 - Intro
01:30 Main topic
00:70 Bad timestamp
01:02:03 Deep dive
00:00 Duplicate intro
05:00 Past end";
    assert_eq!(
        parse_video_chapters(desc, Some(4000.0)),
        vec![
            (0, "Intro".to_string()),
            (90, "Main topic".to_string()),
            (300, "Past end".to_string()),
            (3723, "Deep dive".to_string()),
        ]
    );
    assert_eq!(
        parse_video_chapters(desc, Some(120.0)),
        vec![(0, "Intro".to_string()), (90, "Main topic".to_string())]
    );
}

#[test]
fn find_inline_timestamps_skips_url_ports() {
    let text = "Check 2:15 and 1:02:03 now https://example.com:8080/x\n0:61 12:345";
    let found: Vec<_> = find_inline_timestamps(text)
        .into_iter()
        .map(|(r, secs)| (&text[r], secs))
        .collect();
    assert_eq!(found, vec![("2:15", 135), ("1:02:03", 3723)]);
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

#[test]
fn relative_age_labels_in_both_languages() {
    use crate::i18n::Language;
    assert_eq!(relative_age(30, Language::En), "just now");
    assert_eq!(relative_age(60, Language::En), "1 minute ago");
    assert_eq!(relative_age(5 * 60, Language::De), "vor 5 Minuten");
    assert_eq!(relative_age(3600, Language::De), "vor 1 Stunde");
    assert_eq!(relative_age(2 * 86_400, Language::En), "2 days ago");
    assert_eq!(relative_age(14 * 86_400, Language::De), "vor 2 Wochen");
    assert_eq!(relative_age(65 * 86_400, Language::En), "2 months ago");
    assert_eq!(relative_age(400 * 86_400, Language::De), "vor 1 Jahr");
    assert_eq!(relative_time_label(0, Language::En), None);
}
