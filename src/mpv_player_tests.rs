use super::*;

#[test]
fn normalize_and_orient_rotation_angles() {
    assert_eq!(normalize_rotation_deg(0), 0);
    assert_eq!(normalize_rotation_deg(90), 90);
    assert_eq!(normalize_rotation_deg(-90), 270);
    assert_eq!(normalize_rotation_deg(180), 180);
    assert_eq!(normalize_rotation_deg(270), 270);
    assert_eq!(normalize_rotation_deg(450), 90);
    assert_eq!(oriented_dimensions(1920, 1080, 0), (1920, 1080));
    assert_eq!(oriented_dimensions(1920, 1080, 90), (1080, 1920));
    assert_eq!(oriented_dimensions(1920, 1080, 180), (1920, 1080));
    assert_eq!(oriented_dimensions(1920, 1080, 270), (1080, 1920));
}

#[test]
fn rotate_bgra_rotates_pixels_clockwise() {
    // 3x2 image with unique pixel tags 1..=6.
    let src: Vec<u8> = (1u8..=6).flat_map(|v| [v, v * 10, 0, 255]).collect();
    let px_tags = |buf: &[u8]| -> Vec<u8> { buf.as_chunks::<4>().0.iter().map(|p| p[0]).collect() };

    let (r0, w0, h0) = rotate_bgra(src.clone(), 3, 2, 0);
    assert_eq!((w0, h0), (3, 2));
    assert_eq!(px_tags(&r0), vec![1, 2, 3, 4, 5, 6]);

    // 90° CW: rows become reversed columns -> [4,1], [5,2], [6,3]
    let (r90, w90, h90) = rotate_bgra(src.clone(), 3, 2, 90);
    assert_eq!((w90, h90), (2, 3));
    assert_eq!(px_tags(&r90), vec![4, 1, 5, 2, 6, 3]);

    // 180°: fully reversed
    let (r180, w180, h180) = rotate_bgra(src.clone(), 3, 2, 180);
    assert_eq!((w180, h180), (3, 2));
    assert_eq!(px_tags(&r180), vec![6, 5, 4, 3, 2, 1]);

    // 270° CW (90° CCW): [3,6], [2,5], [1,4]
    let (r270, w270, h270) = rotate_bgra(src, 3, 2, 270);
    assert_eq!((w270, h270), (2, 3));
    assert_eq!(px_tags(&r270), vec![3, 6, 2, 5, 1, 4]);
}

#[test]
fn sanitize_start_secs_accepts_only_positive_finite() {
    assert_eq!(sanitize_start_secs(0.0), None);
    assert_eq!(sanitize_start_secs(-5.0), None);
    assert_eq!(sanitize_start_secs(f64::NAN), None);
    assert_eq!(sanitize_start_secs(f64::INFINITY), None);
    assert_eq!(sanitize_start_secs(f64::NEG_INFINITY), None);
    assert_eq!(sanitize_start_secs(12.5), Some(12.5));
}

#[test]
fn compute_render_size_unknown_dimensions() {
    assert_eq!(compute_render_size(0, 0), (1280, 720));
    assert_eq!(compute_render_size(0, 720), (1280, 720));
    assert_eq!(compute_render_size(1280, 0), (1280, 720));
}

#[test]
fn compute_render_size_aspect_ratios_and_clamping() {
    // Standard 16:9 landscape
    assert_eq!(compute_render_size(1920, 1080), (1280, 720));

    // 9:16 portrait -> height 720, width multiple of 16
    let (pw, ph) = compute_render_size(1080, 1920);
    assert_eq!(ph, 720);
    assert_eq!(pw, 400);
    assert_eq!(pw % 16, 0);

    // Ultra-wide 32:9 -> width 1280, height 360
    assert_eq!(compute_render_size(3840, 1080), (1280, 360));

    // Extreme ultra-wide -> height clamped to minimum 180
    let (uw, uh) = compute_render_size(10_000, 100);
    assert_eq!(uw, 1280);
    assert_eq!(uh, 180);

    // Extreme portrait -> width clamped to minimum 320
    let (tw, th) = compute_render_size(100, 10_000);
    assert_eq!(tw, 320);
    assert_eq!(th, 720);

    // Very small inputs scaled up and always aligned
    let (sw, sh) = compute_render_size(16, 1);
    assert_eq!((sw, sh), (1280, 180));

    let (svw, svh) = compute_render_size(1, 16);
    assert_eq!((svw, svh), (320, 720));

    let (smw, smh) = compute_render_size(160, 90);
    assert_eq!((smw, smh), (1280, 720));
}

#[test]
fn compute_render_size_alignment_invariants() {
    let cases = [
        (0, 0),
        (1, 1),
        (10, 100),
        (100, 10),
        (320, 240),
        (640, 480),
        (854, 480),
        (1080, 1920),
        (1280, 720),
        (1440, 1440),
        (1920, 800),
        (1920, 1080),
        (2560, 1080),
        (3840, 2160),
        (4096, 1716),
    ];
    for (src_w, src_h) in cases {
        let (w, h) = compute_render_size(src_w, src_h);
        assert!(
            (320..=1280).contains(&w),
            "width out of bounds for {src_w}x{src_h}: {w}"
        );
        assert!(
            (180..=720).contains(&h),
            "height out of bounds for {src_w}x{src_h}: {h}"
        );
        assert_eq!(
            w % 16,
            0,
            "width not multiple of 16 for {src_w}x{src_h}: {w}"
        );
        assert_eq!(
            h % 2,
            0,
            "height not multiple of 2 for {src_w}x{src_h}: {h}"
        );
    }
}

#[test]
fn playback_state_default_values() {
    let st = PlaybackState::default();
    assert_eq!(st.position, 0.0);
    assert_eq!(st.duration, 0.0);
    assert!(!st.paused);
    assert!(!st.buffering);
    assert_eq!(st.volume, 0.0);
    assert!(!st.eof);
    assert!(st.status_text.is_empty());
    assert!(st.current_url.is_none());
    assert_eq!(st.video_width, 0);
    assert_eq!(st.video_height, 0);
    assert_eq!(st.speed, 1.0);
    assert!(!st.muted);
    assert!(st.sub_visible);
    assert!(!st.has_subtitles);
    assert!(st.audio_tracks.is_empty());
    assert!(st.video_tracks.is_empty());
}

#[test]
fn parse_track_list_extracts_audio_and_video_tracks() {
    let json = r#"[
        {"id": 1, "type": "video", "selected": true, "demux-w": 1920, "demux-h": 1080, "codec": "h264"},
        {"id": 2, "type": "video", "selected": false, "demux-w": 1280, "demux-h": 720, "albumart": false},
        {"id": 3, "type": "video", "albumart": true},
        {"id": 1, "type": "audio", "lang": "de", "title": "Deutsch", "codec": "aac", "selected": true},
        {"id": 2, "type": "audio", "lang": "en", "selected": false},
        {"id": 1, "type": "sub", "lang": "de"}
    ]"#;
    let (audio, video) = parse_track_list(json);
    assert_eq!(audio.len(), 2);
    assert_eq!(audio[0].id, 1);
    assert_eq!(audio[0].lang.as_deref(), Some("de"));
    assert_eq!(audio[0].title.as_deref(), Some("Deutsch"));
    assert!(audio[0].selected);
    assert_eq!(video.len(), 2);
    assert_eq!(video[0].height, Some(1080));
    assert_eq!(video[1].height, Some(720));
}

#[test]
fn lock_unpoisoned_normal_and_poisoned_mutex() {
    let m = Mutex::new(10u32);
    {
        let mut g = lock_unpoisoned(&m);
        assert_eq!(*g, 10);
        *g = 20;
    }
    assert_eq!(*lock_unpoisoned(&m), 20);

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut g = m.lock().expect("lock before panic");
        *g = 42;
        panic!("poison mutex intentionally");
    }));
    assert!(result.is_err());
    assert!(m.is_poisoned());

    let mut recovered = lock_unpoisoned(&m);
    assert_eq!(*recovered, 42);
    *recovered = 99;
    drop(recovered);
    assert_eq!(*lock_unpoisoned(&m), 99);
}

#[test]
fn latest_frame_is_moved_once_and_skips_superseded_images() {
    let slot = picture::FrameSlot::default();
    slot.load_started(slot.begin_load());
    let frame = |value| VideoFrame {
        width: 1,
        height: 1,
        bgra: vec![value; 4],
    };
    assert!(slot.take().is_none());
    slot.publish(frame(1));
    let latest = frame(2);
    let allocation = latest.bgra.as_ptr();
    slot.publish(latest);
    let received = slot.take().unwrap();
    assert_eq!(received.bgra.as_ptr(), allocation);
    assert_eq!(received.bgra, [2; 4]);
    assert!(slot.take().is_none());
    slot.publish(frame(3));
    assert_eq!(slot.take().unwrap().bgra, [3; 4]);
}
