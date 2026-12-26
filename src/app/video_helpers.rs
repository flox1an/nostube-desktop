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

/// Produces a strongly blurred copy of `src` by downscaling and applying a Gaussian blur.
/// Channel-independent filtering preserves GPUI's BGRA byte order.
pub(crate) fn blur_render_image(src: &RenderImage) -> Option<Arc<RenderImage>> {
    let bytes = src.as_bytes(0)?;
    let size = src.size(0);
    let w = u32::try_from(size.width.0).ok()?;
    let h = u32::try_from(size.height.0).ok()?;
    if w == 0 || h == 0 {
        return None;
    }
    let img = image::RgbaImage::from_raw(w, h, bytes.to_vec())?;
    let target_w = 32u32.min(w).max(1);
    let target_h = ((h as f32 / w as f32) * target_w as f32)
        .round()
        .clamp(1.0, 32.0) as u32;
    let small = image::imageops::resize(
        &img,
        target_w,
        target_h,
        image::imageops::FilterType::Triangle,
    );
    let blurred = image::imageops::blur(&small, 1.8);
    Some(Arc::new(RenderImage::new(smallvec![image::Frame::new(
        blurred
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
    !trimmed.is_empty() && trimmed != "direct-url" && trimmed != "local-file"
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

fn parse_ts_digits(raw: &str) -> Option<u64> {
    let mut parts = raw.split(':');
    let first = parts.next()?;
    let second = parts.next()?;
    let third = parts.next();
    if parts.next().is_some() {
        return None;
    }
    let (h, m, s) = match third {
        Some(sec) => {
            if !(1..=2).contains(&first.len()) || !(1..=2).contains(&second.len()) || sec.len() != 2
            {
                return None;
            }
            (
                first.parse::<u64>().ok()?,
                second.parse::<u64>().ok()?,
                sec.parse::<u64>().ok()?,
            )
        }
        None => {
            if !(1..=2).contains(&first.len()) || second.len() != 2 {
                return None;
            }
            (0, first.parse::<u64>().ok()?, second.parse::<u64>().ok()?)
        }
    };
    if m > 59 || s > 59 {
        return None;
    }
    Some(h * 3600 + m * 60 + s)
}

/// Parses a YouTube-style chapter line like `01:23 - Intro` or `1:02:03 Chapter`.
fn parse_chapter_line(line: &str) -> Option<(u64, String)> {
    let trimmed = line.trim_start();
    let ts_end = trimmed
        .bytes()
        .take_while(|b| b.is_ascii_digit() || *b == b':')
        .count();
    if ts_end == 0 {
        return None;
    }
    let ts_raw = &trimmed[..ts_end];
    let secs = parse_ts_digits(ts_raw)?;
    let rest = &trimmed[ts_end..];
    // Require separator whitespace or `-`/`–`/`—`/`|`/`:`.
    let mut chars = rest.chars();
    let first = chars.next()?;
    let after_sep = if matches!(first, ' ' | '\t') {
        rest.trim_start()
    } else if matches!(first, '-' | '–' | '—' | '|' | ':') {
        chars.as_str().trim_start()
    } else {
        return None;
    };
    // Strip optional repeated separator after spaces (`00:00 - Title`).
    let title = after_sep
        .strip_prefix(['-', '–', '—', '|', ':'])
        .map(str::trim_start)
        .unwrap_or(after_sep)
        .trim();
    if title.is_empty() {
        return None;
    }
    Some((secs, title.to_string()))
}

/// Extracts sorted, deduplicated chapters from a video description
/// (matches `parseVideoChapters` in `nostube` web).
pub(crate) fn parse_video_chapters(description: &str, duration: Option<f64>) -> Vec<(u64, String)> {
    let mut chapters = std::collections::BTreeMap::<u64, String>::new();
    for line in description.lines() {
        let Some((secs, title)) = parse_chapter_line(line) else {
            continue;
        };
        if let Some(dur) = duration
            && dur > 0.0
            && (secs as f64) >= dur
        {
            continue;
        }
        chapters.entry(secs).or_insert(title);
    }
    chapters.into_iter().collect()
}

/// Byte ranges and seconds of inline `m:ss` / `h:mm:ss` timestamps in `text`
/// (mirrors `renderTimestamps` in `nostube` web; skips URL ports like `host:8080`).
pub(crate) fn find_inline_timestamps(text: &str) -> Vec<(std::ops::Range<usize>, u64)> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let mut end = i;
        while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b':') {
            end += 1;
        }
        let prev_ok = i == 0
            || !matches!(bytes[i - 1], b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b':' | b'/' | b'.');
        let next_ok = end == bytes.len() || !(bytes[end].is_ascii_alphanumeric());
        if prev_ok
            && next_ok
            && let Some(secs) = parse_ts_digits(&text[i..end])
        {
            out.push((i..end, secs));
        }
        i = end;
    }
    out
}

/// Appends the videos from `incoming` that are not already in `existing` (same event id,
/// or same `pubkey:identifier` address).
pub(crate) fn append_new_videos(existing: &mut Vec<VideoItem>, incoming: Vec<VideoItem>) {
    fn address(video: &VideoItem) -> Option<String> {
        video
            .identifier
            .as_deref()
            .filter(|id| !id.is_empty())
            .map(|id| format!("{}:{id}", video.pubkey))
    }
    let mut ids: HashSet<String> = existing.iter().map(|v| v.id.clone()).collect();
    let mut addrs: HashSet<String> = existing.iter().filter_map(address).collect();
    for video in incoming {
        let addr = address(&video);
        if ids.contains(&video.id) || addr.as_ref().is_some_and(|a| addrs.contains(a)) {
            continue;
        }
        ids.insert(video.id.clone());
        addrs.extend(addr);
        existing.push(video);
    }
}

/// Fetches the next page of a video list local-relay first, so scrolling never waits on
/// the network when the local relay already has older videos: the local page is sent at
/// once, then `remote` (a relay fetch that ingests into the local relay) runs in the
/// background to backfill this range and the pages after it. Only when the local relay
/// has nothing older does the caller wait for `remote`.
pub(crate) async fn next_page_local_first(
    kinds: &[u16],
    until: Option<u64>,
    blossom_servers: &[String],
    hide_nsfw: bool,
    daily_grouping: bool,
    remote: impl std::future::Future<Output = anyhow::Result<nostr_feed::VideoPage>>,
    tx: oneshot::Sender<anyhow::Result<nostr_feed::VideoPage>>,
) {
    let mut filter = nostr_sdk::prelude::Filter::new()
        .kinds(
            kinds
                .iter()
                .copied()
                .map(nostr_sdk::prelude::Kind::from_u16),
        )
        .limit((FETCH_VIDEO_LIMIT * 8).clamp(200, 400));
    if let Some(ts) = until {
        filter = filter.until(nostr_sdk::prelude::Timestamp::from(ts));
    }
    let events = local_relay::cached(filter).await;
    let local = nostr_feed::video_page(
        &events,
        FETCH_VIDEO_LIMIT,
        until,
        blossom_servers,
        hide_nsfw,
        daily_grouping,
    );
    if !local.videos.is_empty() {
        // The local relay running low says nothing about the relays: keep paging.
        let _ = tx.send(Ok(nostr_feed::VideoPage {
            exhausted: false,
            ..local
        }));
        let _ = remote.await;
        return;
    }
    let _ = tx.send(remote.await);
}

/// Whether a scrolling list should fetch its next page: it is scrolled to within 220px of
/// the bottom, or its content does not fill the viewport at all (no scroll event would
/// ever fire then). False until the list has been laid out once.
pub(crate) fn wants_next_page(handle: &ScrollHandle) -> bool {
    if handle.bounds().size.height <= px(0.0) {
        return false;
    }
    let max_y = handle.max_offset().y;
    max_y <= px(0.0) || -handle.offset().y + px(220.0) >= max_y
}

/// The kind alone decides where a video is listed and which shape its card has, whatever
/// its real dimensions are. A portrait video posted as a normal one is cropped.
pub(crate) fn is_short_video(video: &VideoItem) -> bool {
    matches!(video.kind, 22 | 34236)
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

pub(crate) fn video_warning_text(video: &VideoItem) -> Option<String> {
    video
        .content_warning
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
}

/// "5 minutes ago" style age of a publish timestamp (unix seconds), like nostube web.
/// None for unknown (0) timestamps.
pub(crate) fn relative_time_label(published_at: u64, lang: Language) -> Option<String> {
    if published_at == 0 {
        return None;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Some(relative_age(now.saturating_sub(published_at), lang))
}

/// Publish date with its age, "17.05.2026 · vor 7 Monaten". None for unknown (0) timestamps.
pub(crate) fn published_label(
    published_at: u64,
    zone: &jiff::tz::TimeZone,
    lang: Language,
) -> Option<String> {
    let age = relative_time_label(published_at, lang)?;
    let at = jiff::Timestamp::from_second(i64::try_from(published_at).ok()?).ok()?;
    let format = match lang {
        Language::De | Language::Ru => "%d.%m.%Y",
        Language::En => "%b %-d, %Y",
        Language::Es | Language::Fr | Language::Pt | Language::It => "%d/%m/%Y",
        Language::Ja => "%Y/%m/%d",
    };
    let date = at.to_zoned(zone.clone()).strftime(format).to_string();
    Some(format!("{date} · {age}"))
}

/// "1 Video", "4 Videos".
pub(crate) fn videos_count_label(count: usize, lang: Language) -> String {
    if count == 1 {
        tr(lang, "common.one_video").to_string()
    } else {
        tf(lang, "common.videos_count", &[&count.to_string()])
    }
}

pub(crate) fn relative_age(secs: u64, lang: Language) -> String {
    const MIN: u64 = 60;
    const HOUR: u64 = 60 * MIN;
    const DAY: u64 = 24 * HOUR;
    let (n, unit) = match secs {
        s if s < MIN => return tr(lang, "time.just_now").to_string(),
        s if s < HOUR => (s / MIN, 0),
        s if s < DAY => (s / HOUR, 1),
        s if s < 7 * DAY => (s / DAY, 2),
        s if s < 30 * DAY => (s / (7 * DAY), 3),
        s if s < 365 * DAY => (s / (30 * DAY), 4),
        s => (s / (365 * DAY), 5),
    };
    crate::i18n::ago(lang, n, unit)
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
            m.split('/').next_back().unwrap_or(m).to_uppercase()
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
            .and_then(|mut segs| segs.rfind(|s| !s.is_empty()))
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

/// Whether there is no picture because it is still loading. Audio files never have one.
pub(crate) fn awaits_picture(has_frame: bool, status: &str) -> bool {
    !has_frame && !matches!(status, "Playing" | "Paused" | "Ended")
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

pub(crate) fn is_local_video_item(video: &VideoItem) -> bool {
    video.pubkey == "local-file" || video.id.starts_with("file:")
}

pub(crate) fn adhoc_video_from_local_path(path: &std::path::Path) -> VideoItem {
    // The command line may give a relative path; the player takes absolute ones only.
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let path_str = absolute.to_string_lossy().into_owned();
    let title = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path_str.clone());
    let mime_type = crate::file_associations::mime_type_for_path(path).map(str::to_string);

    let text_tracks = crate::local_file::sidecar_subtitles(&absolute);

    VideoItem {
        id: format!("file:{path_str}"),
        kind: 34235,
        identifier: None,
        title,
        description: path_str.clone(),
        pubkey: "local-file".to_string(),
        author_profile: None,
        author_name: None,
        thumbnail_url: None,
        thumbnail_fallbacks: Vec::new(),
        duration_secs: 0,
        published_at: 0,
        video_urls: vec![path_str.clone()],
        variants: vec![VideoVariant {
            url: path_str,
            mime_type,
            dimensions: None,
            quality: None,
            fallback_urls: Vec::new(),
            is_hls: false,
        }],
        text_tracks,
        tags: Vec::new(),
        content_warning: None,
        alias_ids: Vec::new(),
    }
}

pub(crate) fn adhoc_video_from_url(raw_url: String) -> VideoItem {
    let is_hls = raw_url.to_ascii_lowercase().contains(".m3u8");
    let (title, host_name) = if let Ok(parsed) = url::Url::parse(&raw_url) {
        let host = parsed.host_str().map(str::to_string);
        let file = parsed
            .path_segments()
            .and_then(|mut segs| segs.rfind(|s| !s.is_empty()))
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
        thumbnail_fallbacks: Vec::new(),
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

/// Whether a position change is visible: the displayed second changed, or the
/// scrubber moved about a pixel (assuming ~800 px), bounded to 1–10 repaints/second.
/// Re-rendering the whole UI for every 50 ms tick was the main idle playback cost.
pub(crate) fn position_change_visible(old: f64, new: f64, duration: f64) -> bool {
    let step = if duration.is_finite() && duration > 0.0 {
        (duration / 800.0).clamp(0.1, 1.0)
    } else {
        1.0
    };
    old.floor() != new.floor() || (old - new).abs() >= step
}

pub(crate) fn playback_state_changed(old: &PlaybackState, new: &PlaybackState) -> bool {
    position_change_visible(old.position, new.position, new.duration)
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
    image: ImageSlot,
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
        .children(image.observer)
        .child(if let Some(img_data) = image.loaded {
            img(img_data)
                .size_full()
                // The parent only clips to its rectangle.
                .rounded_full()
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

#[cfg(test)]
mod position_repaint_tests {
    use super::position_change_visible;

    #[test]
    fn repaints_on_second_boundary() {
        assert!(position_change_visible(9.98, 10.01, 600.0));
        assert!(!position_change_visible(10.01, 10.4, 600.0));
    }

    #[test]
    fn published_label_shows_the_local_date() {
        use crate::{Language, published_label};
        // 2026-05-09 23:30 UTC is already the next day two hours further east.
        let at = 1_778_369_400;
        let utc = jiff::tz::TimeZone::UTC;
        let east = jiff::tz::TimeZone::fixed(jiff::tz::offset(2));
        let label = |zone, lang| published_label(at, zone, lang).unwrap();
        assert!(label(&utc, Language::De).starts_with("09.05.2026 · "));
        assert!(label(&east, Language::De).starts_with("10.05.2026 · "));
        assert!(label(&utc, Language::En).starts_with("May 9, 2026 · "));
        assert_eq!(published_label(0, &utc, Language::De), None);
    }

    #[test]
    fn short_videos_repaint_up_to_ten_times_per_second() {
        // 15 s short: step clamps to 0.1 s.
        assert!(!position_change_visible(3.0, 3.05, 15.0));
        assert!(position_change_visible(3.0, 3.1, 15.0));
    }

    #[test]
    fn seeks_and_unknown_duration() {
        assert!(position_change_visible(120.0, 30.0, 600.0));
        assert!(!position_change_visible(1.2, 1.5, 0.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relative_path_becomes_absolute() {
        let video = adhoc_video_from_local_path(std::path::Path::new("clips/a.mp4"));
        assert!(std::path::Path::new(&video.video_urls[0]).is_absolute());
        assert!(video.video_urls[0].ends_with("a.mp4"));
        assert_eq!(video.title, "a.mp4");
    }
}
