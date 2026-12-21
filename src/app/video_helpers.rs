use crate::*;

pub(crate) fn bgra_to_render_image(
    width: u32,
    height: u32,
    bgra: Vec<u8>,
) -> Option<Arc<RenderImage>> {
    if width == 0 || height == 0 {
        return None;
    }
    let expected_len = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if bgra.len() != expected_len {
        return None;
    }
    let buffer = image::RgbaImage::from_raw(width, height, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec![image::Frame::new(
        buffer
    )])))
}

pub(crate) fn truncate_chars(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

pub(crate) fn single_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn short_pubkey(pubkey: &str) -> String {
    let count = pubkey.chars().count();
    if count <= 14 {
        return pubkey.to_string();
    }
    let prefix: String = pubkey.chars().take(8).collect();
    let suffix: String = pubkey.chars().skip(count - 4).collect();
    format!("{prefix}…{suffix}")
}

pub(crate) fn is_real_author_pubkey(pubkey: &str) -> bool {
    let trimmed = pubkey.trim();
    !trimmed.is_empty() && trimmed != "direct-url"
}

pub(crate) fn is_hex_event_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn grid_card_width(
    available: f32,
    min_card_width: f32,
    gap: f32,
    max_cols: usize,
) -> (f32, usize) {
    let available = available.max(min_card_width);
    let raw_cols = ((available + gap) / (min_card_width + gap)).floor() as usize;
    let cols = raw_cols.clamp(1, max_cols.max(1));
    let width = ((available - gap * (cols.saturating_sub(1)) as f32) / cols as f32).max(120.0);
    (width, cols)
}

pub(crate) fn next_queue_item(
    videos: &[VideoItem],
    current_id: Option<&str>,
) -> Option<(VideoItem, usize, usize)> {
    let current_id = current_id?;
    let pos = videos.iter().position(|video| video.id == current_id)?;
    if pos + 1 < videos.len() {
        Some((videos[pos + 1].clone(), pos + 2, videos.len()))
    } else {
        None
    }
}

pub(crate) fn initial_char(name: &str) -> String {
    name.trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string())
}

pub(crate) fn video_kind_label(kind: u16, lang: Language) -> &'static str {
    match kind {
        34235 | 21 => tr(lang, "kind.video"),
        34236 | 22 => tr(lang, "kind.short"),
        _ => tr(lang, "kind.nostr"),
    }
}

pub(crate) fn is_short_video(video: &VideoItem) -> bool {
    matches!(video.kind, 22 | 34236)
}

pub(crate) fn video_thumbnail_source(video: &VideoItem) -> Option<String> {
    if let Some(url) = video
        .thumbnail_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
    {
        return Some(url.to_string());
    }
    nostr_feed::video_frame_thumbnail_url(video)
}

pub(crate) fn parse_dimensions(raw: &str) -> Option<(u32, u32)> {
    let (w, h) = raw.split_once('x').or_else(|| raw.split_once('X'))?;
    let width = w.trim().parse::<u32>().ok()?;
    let height = h.trim().parse::<u32>().ok()?;
    (width > 0 && height > 0).then_some((width, height))
}

pub(crate) fn video_aspect_ratio(video: &VideoItem) -> f32 {
    if let Some((w, h)) = video
        .variants
        .iter()
        .filter_map(|v| v.dimensions.as_deref())
        .find_map(parse_dimensions)
    {
        return w as f32 / h as f32;
    }
    if is_short_video(video) {
        9.0 / 16.0
    } else {
        16.0 / 9.0
    }
}

pub(crate) fn is_portrait_video(video: &VideoItem) -> bool {
    is_short_video(video) || video_aspect_ratio(video) < 1.0
}

pub(crate) fn video_warning_text(video: &VideoItem) -> Option<String> {
    video
        .content_warning
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
}

pub(crate) fn video_badge(video: &VideoItem) -> Option<(String, bool)> {
    if video.variants.iter().any(|v| v.is_hls) {
        return Some(("HLS".to_string(), true));
    }
    if let Some(q) = video
        .variants
        .iter()
        .find_map(|v| v.quality.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some((q.to_string(), false));
    }
    if let Some(dim) = video
        .variants
        .iter()
        .find_map(|v| v.dimensions.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some((dim.to_string(), false));
    }
    None
}

pub(crate) fn video_format_label(
    video: &VideoItem,
    state: &PlaybackState,
    lang: Language,
) -> String {
    let url = state
        .current_url
        .as_deref()
        .or_else(|| video.video_urls.first().map(String::as_str))
        .unwrap_or("");
    let lower = url.to_ascii_lowercase();
    let base = if lower.contains(".m3u8") || video.variants.iter().any(|v| v.is_hls && v.url == url)
    {
        tr(lang, "format.hls")
    } else if lower.contains(".mp4") {
        tr(lang, "format.mp4")
    } else if lower.contains(".webm") {
        tr(lang, "format.webm")
    } else if video.variants.iter().any(|v| v.is_hls) {
        tr(lang, "format.hls")
    } else {
        tr(lang, "format.stream")
    };
    if media_cache::is_local_cache_path(url) {
        tf(lang, "format.cached", &[base])
    } else {
        base.to_string()
    }
}

pub(crate) fn stream_row_label(video: &VideoItem, url: &str, lang: Language) -> (String, String) {
    let variant = video
        .variants
        .iter()
        .find(|v| v.url == url || v.fallback_urls.iter().any(|fb| fb == url));

    let tag = if let Some(v) = variant {
        if v.is_hls {
            tr(lang, "format.hls").to_string()
        } else if let Some(q) = v.quality.as_deref().filter(|s| !s.trim().is_empty()) {
            q.trim().to_string()
        } else if let Some(d) = v.dimensions.as_deref().filter(|s| !s.trim().is_empty()) {
            d.trim().to_string()
        } else if let Some(m) = v.mime_type.as_deref().filter(|s| !s.trim().is_empty()) {
            m.split('/').last().unwrap_or(m).to_uppercase()
        } else {
            tr(lang, "format.mirror").to_string()
        }
    } else if url.to_ascii_lowercase().contains(".m3u8") {
        tr(lang, "format.hls").to_string()
    } else if url.to_ascii_lowercase().contains(".mp4") {
        tr(lang, "format.mp4").to_string()
    } else {
        tr(lang, "format.mirror").to_string()
    };

    let display = if let Ok(parsed) = url::Url::parse(url) {
        let host = parsed.host_str().unwrap_or("stream");
        let last_seg = parsed
            .path_segments()
            .and_then(|segs| segs.filter(|s| !s.is_empty()).last())
            .unwrap_or("");
        if last_seg.is_empty() {
            host.to_string()
        } else {
            format!("{host}/{}", truncate_chars(last_seg, 24))
        }
    } else {
        truncate_chars(url, 34)
    };

    (display, tag)
}

pub(crate) fn subtitle_urls(video: &VideoItem) -> Vec<String> {
    video
        .text_tracks
        .iter()
        .map(|(url, _)| url.clone())
        .collect()
}

pub(crate) fn format_time(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return nostr_feed::format_duration(0);
    }
    nostr_feed::format_duration(secs as u64)
}

pub(crate) fn format_speed(speed: f64) -> String {
    if !speed.is_finite() || speed <= 0.0 {
        return "1.0×".to_string();
    }
    if (speed * 10.0 - (speed * 10.0).round()).abs() < 0.01 {
        format!("{:.1}×", speed)
    } else {
        format!("{:.2}×", speed)
    }
}

pub(crate) fn is_playback_error(status: &str) -> bool {
    let trimmed = status.trim();
    trimmed.starts_with("Playback error") || trimmed.starts_with("Load error")
}

pub(crate) fn extract_nip19_token(input: &str) -> Option<String> {
    for prefix in ["nevent1", "naddr1"] {
        if let Some(start) = input.find(prefix) {
            let token: String = input[start..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect();
            if token.len() > prefix.len() + 8 {
                return Some(token);
            }
        }
    }
    None
}

pub(crate) fn adhoc_video_from_url(raw_url: String) -> VideoItem {
    let is_hls = raw_url.to_ascii_lowercase().contains(".m3u8");
    let (title, host_name) = if let Ok(parsed) = url::Url::parse(&raw_url) {
        let host = parsed.host_str().map(str::to_string);
        let file = parsed
            .path_segments()
            .and_then(|segs| segs.filter(|s| !s.is_empty()).last())
            .map(str::to_string)
            .filter(|s| !s.is_empty());
        let title = file
            .or_else(|| host.clone())
            .unwrap_or_else(|| raw_url.clone());
        (title, host)
    } else {
        (truncate_chars(&raw_url, 60), None)
    };

    VideoItem {
        id: format!("url:{raw_url}"),
        kind: 34235,
        identifier: None,
        title,
        description: raw_url.clone(),
        pubkey: "direct-url".to_string(),
        author_profile: None,
        author_name: host_name,
        thumbnail_url: None,
        duration_secs: 0,
        published_at: 0,
        video_urls: vec![raw_url.clone()],
        variants: vec![VideoVariant {
            url: raw_url,
            mime_type: None,
            dimensions: None,
            quality: None,
            fallback_urls: Vec::new(),
            is_hls,
        }],
        text_tracks: Vec::new(),
        tags: Vec::new(),
        content_warning: None,
        alias_ids: Vec::new(),
    }
}

pub(crate) fn playback_state_changed(old: &PlaybackState, new: &PlaybackState) -> bool {
    (old.position - new.position).abs() >= 0.05
        || (old.duration - new.duration).abs() >= 0.05
        || old.paused != new.paused
        || old.buffering != new.buffering
        || (old.volume - new.volume).abs() >= 0.5
        || (old.speed - new.speed).abs() >= 0.01
        || old.muted != new.muted
        || old.sub_visible != new.sub_visible
        || old.has_subtitles != new.has_subtitles
        || old.eof != new.eof
        || old.status_text != new.status_text
        || old.current_url != new.current_url
        || old.video_width != new.video_width
        || old.video_height != new.video_height
}

pub(crate) fn render_avatar(
    key: &str,
    image: Option<Arc<RenderImage>>,
    name: &str,
    size_px: f32,
    text_lg: bool,
) -> AnyElement {
    let palette = [0x423565, 0x28485c, 0x354b42, 0x603849, 0x55452f, 0x354064];
    let color_index = key.bytes().fold(0usize, |acc, b| {
        acc.wrapping_mul(31).wrapping_add(b as usize)
    });
    div()
        .flex_shrink_0()
        .size(px(size_px))
        .rounded_full()
        .overflow_hidden()
        .bg(rgb(palette[color_index % palette.len()]))
        .flex()
        .items_center()
        .justify_center()
        .child(if let Some(img_data) = image {
            img(img_data)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element()
        } else {
            div()
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(TEXT_PRIMARY))
                .when(text_lg, |el| el.text_xl())
                .when(!text_lg, |el| {
                    el.text_size(px((size_px * 0.46).clamp(10., 16.)))
                })
                .child(initial_char(name))
                .into_any_element()
        })
        .into_any_element()
}
