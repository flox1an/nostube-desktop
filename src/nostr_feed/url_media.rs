use anyhow::{Context, Result, bail};
use image::imageops::FilterType;
use nostr_sdk::prelude::{FromBech32, Nip19, Timestamp};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use url::Url;

use super::search::http_client;
use super::types::{VideoItem, VideoVariant};
use super::{
    IMGPROXY_BASE_URL, NON_BLOSSOM_THUMB_HOSTS, THUMB_MAX_HEIGHT, THUMB_MAX_WIDTH, VIDEO_EXTENSIONS,
};

/// Builds an imgproxy URL that extracts a still frame from the video when the
/// event carries no thumbnail image. Blossom hash-addressed videos use the
/// fixed preset route; everything else uses the unsigned directive route.
pub fn video_frame_thumbnail_url(video: &VideoItem) -> Option<String> {
    let video_url = select_extractable_video_url(video)?;

    if let Some((sha256, ext, host)) = parse_blossom_asset_url(video_url) {
        let filename = match ext {
            Some(ext) => format!("{sha256}.{ext}"),
            None => sha256,
        };
        let mut url = Url::parse(&format!(
            "{IMGPROXY_BASE_URL}/v1/preset/feed-preview-v1/{filename}"
        ))
        .ok()?;
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("xs", &host);
            if is_sha256_hex(&video.pubkey) {
                query.append_pair("as", &video.pubkey);
            }
        }
        return Some(url.to_string());
    }

    let encoded = utf8_percent_encode(video_url, NON_ALPHANUMERIC);
    Some(format!(
        "{IMGPROXY_BASE_URL}/insecure/f:webp/q:82/rs:fit:480:480/plain/{encoded}"
    ))
}

fn select_extractable_video_url(video: &VideoItem) -> Option<&str> {
    video
        .variants
        .iter()
        .filter(|variant| !variant.is_hls)
        .map(|variant| variant.url.as_str())
        .find(|url| is_extractable_video_url(url))
        .or_else(|| {
            video
                .video_urls
                .iter()
                .map(String::as_str)
                .find(|url| is_extractable_video_url(url))
        })
}

fn is_extractable_video_url(raw: &str) -> bool {
    if !is_http_url(raw) || is_youtube_url(raw) {
        return false;
    }
    let path = Url::parse(raw)
        .map(|url| url.path().to_ascii_lowercase())
        .unwrap_or_default();
    !(path.ends_with(".m3u8") || path.ends_with(".mpd"))
}

fn parse_blossom_asset_url(raw_url: &str) -> Option<(String, Option<String>, String)> {
    let parsed = Url::parse(raw_url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    if NON_BLOSSOM_THUMB_HOSTS
        .iter()
        .any(|blocked| host.contains(blocked))
    {
        return None;
    }
    let segment = parsed.path().trim_start_matches('/');
    if segment.is_empty() || segment.contains('/') {
        return None;
    }
    if let Some((stem, ext)) = segment.rsplit_once('.') {
        let valid_ext = !ext.is_empty()
            && ext.len() <= 10
            && ext.bytes().all(|byte| byte.is_ascii_alphanumeric());
        if is_sha256_hex(stem) && valid_ext {
            return Some((
                stem.to_ascii_lowercase(),
                Some(ext.to_ascii_lowercase()),
                host,
            ));
        }
        return None;
    }
    is_sha256_hex(segment).then(|| (segment.to_ascii_lowercase(), None, host))
}

pub(super) fn normalize_blossom_servers(blossom_servers: &[String]) -> Vec<String> {
    blossom_servers
        .iter()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty() && is_http_url(s))
        .collect()
}

/// Extracts `(pubkey_hex, relay_hints)` from an `npub1...` or `nprofile1...` string
/// (including `nostr:` prefixes and web URLs such as `https://nostu.be/p/npub1...`).
pub fn extract_author_from_nip19(input: &str) -> Option<(String, Vec<String>)> {
    let token = extract_nip19_token_with_prefixes(input, &["npub1", "nprofile1"])?;
    let nip19 = Nip19::from_bech32(token).ok()?;
    match nip19 {
        Nip19::Pubkey(pk) => Some((pk.to_hex(), Vec::new())),
        Nip19::Profile(profile) => {
            let relays = profile
                .relays
                .into_iter()
                .map(|r| r.as_str().to_string())
                .collect();
            Some((profile.public_key.to_hex(), relays))
        }
        _ => None,
    }
}

/// Downloads an image (using the local media cache when `cache_enabled` is true),
/// resizes to fit within `max_w x max_h` preserving aspect ratio,
/// and converts pixel bytes from RGBA to BGRA (matching GPUI's RenderImage format).
pub async fn fetch_image_bgra(
    url: &str,
    max_w: u32,
    max_h: u32,
    cache_enabled: bool,
) -> Result<(u32, u32, Vec<u8>)> {
    if !is_http_url(url) {
        bail!("image URL must be http or https: {url}");
    }
    if max_w == 0 || max_h == 0 {
        bail!("image dimensions must be greater than zero");
    }

    let bytes = crate::media_cache::MediaCache::global()
        .fetch_image_bytes(http_client(), url, cache_enabled)
        .await?;

    tokio::task::spawn_blocking(move || decode_image_bgra(&bytes, max_w, max_h))
        .await
        .context("image decode task panicked")?
}

/// Downloads an image thumbnail, resizes to fit within 480x270 preserving aspect ratio,
/// and converts pixel bytes from RGBA to BGRA (matching GPUI's RenderImage format).
#[allow(dead_code)]
pub async fn fetch_thumbnail_bgra(url: &str) -> Result<(u32, u32, Vec<u8>)> {
    fetch_image_bgra(url, THUMB_MAX_WIDTH, THUMB_MAX_HEIGHT, true).await
}

pub fn format_duration(secs: u64) -> String {
    let hours = secs / 3600;
    let mins = (secs % 3600) / 60;
    let rem = secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{rem:02}")
    } else {
        format!("{mins}:{rem:02}")
    }
}

pub(super) fn decode_image_bgra(
    bytes: &[u8],
    max_w: u32,
    max_h: u32,
) -> Result<(u32, u32, Vec<u8>)> {
    let img = image::load_from_memory(bytes).context("failed to decode image")?;
    let resized = if img.width() > max_w || img.height() > max_h {
        img.resize(max_w, max_h, FilterType::Triangle)
    } else {
        img
    };

    let rgba = resized.into_rgba8();
    let width = rgba.width();
    let height = rgba.height();
    let mut pixels = rgba.into_raw();
    for px in pixels.chunks_exact_mut(4) {
        px.swap(0, 2);
    }

    Ok((width, height, pixels))
}

pub(super) fn short_pubkey(pubkey: &str) -> String {
    pubkey.chars().take(8).collect()
}

pub(super) fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn extract_blossom_hash_and_ext(raw_url: &str) -> Option<(String, Option<String>)> {
    let parsed = Url::parse(raw_url).ok()?;
    let segment = parsed.path_segments()?.next_back()?;
    if let Some((stem, ext)) = segment.rsplit_once('.') {
        if is_sha256_hex(stem) {
            let ext = ext.trim().to_ascii_lowercase();
            let ext_opt =
                (!ext.is_empty() && ext.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(ext);
            return Some((stem.to_ascii_lowercase(), ext_opt));
        }
        return None;
    }
    if is_sha256_hex(segment) {
        return Some((segment.to_ascii_lowercase(), None));
    }
    None
}

fn extract_url_extension(raw_url: &str) -> Option<String> {
    let parsed = Url::parse(raw_url).ok()?;
    let segment = parsed.path_segments()?.next_back()?;
    let (_, ext) = segment.rsplit_once('.')?;
    let ext = ext.trim().to_ascii_lowercase();
    (!ext.is_empty() && ext.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(ext)
}

pub(super) fn ext_from_mime_type(mime_type: Option<&str>) -> Option<&'static str> {
    match mime_type?.trim().to_ascii_lowercase().as_str() {
        "video/mp4" => Some("mp4"),
        "video/webm" => Some("webm"),
        "video/quicktime" => Some("mov"),
        "video/x-m4v" => Some("m4v"),
        "application/dash+xml" => Some("mpd"),
        _ => None,
    }
}

pub(super) fn resolve_blossom_hash_and_ext(
    variant: &VideoVariant,
    imeta_sha256: Option<&str>,
) -> Option<(String, String)> {
    let from_url = extract_blossom_hash_and_ext(&variant.url).or_else(|| {
        variant
            .fallback_urls
            .iter()
            .find_map(|u| extract_blossom_hash_and_ext(u))
    });

    let hash = imeta_sha256
        .map(ToOwned::to_owned)
        .or_else(|| from_url.as_ref().map(|(h, _)| h.clone()))?;

    let ext = from_url
        .and_then(|(_, e)| e)
        .or_else(|| extract_url_extension(&variant.url))
        .or_else(|| ext_from_mime_type(variant.mime_type.as_deref()).map(ToOwned::to_owned))
        .unwrap_or_else(|| "mp4".to_string());

    Some((hash, ext))
}

pub(super) fn extract_nip19_token(input: &str) -> Option<&str> {
    extract_nip19_token_with_prefixes(input, &["nevent1", "naddr1"])
}

pub(super) fn extract_nip19_token_with_prefixes<'a>(
    input: &'a str,
    prefixes: &[&str],
) -> Option<&'a str> {
    let trimmed = input.trim();
    let lower = trimmed.to_ascii_lowercase();
    let bytes = lower.as_bytes();

    let mut best_start: Option<usize> = None;
    for prefix in prefixes {
        let mut search_from = 0;
        while let Some(rel) = lower[search_from..].find(prefix) {
            let start = search_from + rel;
            let at_boundary = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
            if at_boundary {
                best_start = Some(best_start.map_or(start, |cur| cur.min(start)));
                break;
            }
            search_from = start + 1;
        }
    }

    let start = best_start?;
    let end = bytes[start..]
        .iter()
        .position(|b| !b.is_ascii_alphanumeric())
        .map_or(trimmed.len(), |len| start + len);

    (end > start).then_some(&trimmed[start..end])
}

pub(super) fn normalize_archive_org_url(raw: &str) -> String {
    let Ok(mut parsed) = Url::parse(raw) else {
        return raw.to_string();
    };
    let is_archive = parsed.host_str().is_some_and(|h| {
        h.eq_ignore_ascii_case("archive.org") || h.eq_ignore_ascii_case("www.archive.org")
    });
    if !is_archive {
        return raw.to_string();
    }

    let path = parsed.path().to_string();
    let Some(rest) = path.strip_prefix("/details/") else {
        return raw.to_string();
    };

    let segment_count = rest.split('/').filter(|s| !s.is_empty()).count();
    if segment_count >= 2 {
        parsed.set_path(&format!("/download/{rest}"));
        return parsed.into();
    }

    raw.to_string()
}

pub(super) fn is_http_url(raw: &str) -> bool {
    Url::parse(raw)
        .map(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
        .unwrap_or(false)
}

pub(super) fn is_youtube_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    host == "youtube.com"
        || host.ends_with(".youtube.com")
        || host == "youtu.be"
        || host.ends_with(".youtu.be")
}

pub(super) fn is_playable_media(raw_url: &str, mime_type: Option<&str>) -> bool {
    if let Some(m) = mime_type {
        let lower = m.trim().to_ascii_lowercase();
        if lower.starts_with("video/")
            || lower == "application/vnd.apple.mpegurl"
            || lower == "application/x-mpegurl"
            || lower == "application/dash+xml"
        {
            return true;
        }
    }

    if let Ok(parsed) = Url::parse(raw_url) {
        let path = parsed.path().to_ascii_lowercase();
        if VIDEO_EXTENSIONS.iter().any(|ext| path.ends_with(ext)) {
            return true;
        }
    }

    false
}

pub(super) fn is_hls_media(raw_url: &str, mime_type: Option<&str>) -> bool {
    if let Some(m) = mime_type {
        let lower = m.trim().to_ascii_lowercase();
        if lower == "application/vnd.apple.mpegurl" || lower == "application/x-mpegurl" {
            return true;
        }
    }

    Url::parse(raw_url)
        .map(|u| u.path().to_ascii_lowercase().ends_with(".m3u8"))
        .unwrap_or(false)
}

pub(super) fn variant_format_rank(variant: &VideoVariant) -> u8 {
    if variant.is_hls {
        return 2;
    }
    if variant
        .mime_type
        .as_deref()
        .is_some_and(|m| m.eq_ignore_ascii_case("video/mp4"))
    {
        return 1;
    }
    if let Ok(parsed) = Url::parse(&variant.url) {
        let path = parsed.path().to_ascii_lowercase();
        if path.ends_with(".mp4") || path.ends_with(".m4v") {
            return 1;
        }
    }
    0
}

pub(super) fn parse_dim_height(dim: &str) -> Option<u32> {
    let (w, h) = dim.split_once('x').or_else(|| dim.split_once('X'))?;
    let width = w.trim().parse::<u32>().ok()?;
    let height = h.trim().parse::<u32>().ok()?;
    (width > 0 && height > 0).then_some(height)
}

pub(super) fn page_cursor(
    selected_oldest: Option<u64>,
    raw_oldest: Option<u64>,
    until: Option<u64>,
    events_empty: bool,
) -> (Option<u64>, bool) {
    match selected_oldest {
        Some(oldest) => (Some(oldest), oldest == 0),
        None => {
            let exhausted = events_empty
                || raw_oldest.map_or(true, |oldest| oldest == 0)
                || matches!(
                    (until, raw_oldest),
                    (Some(limit_until), Some(oldest)) if oldest >= limit_until
                );
            (raw_oldest, exhausted)
        }
    }
}

fn is_plausible_timestamp(ts: u64) -> bool {
    let now = Timestamp::now().as_secs();
    // Rejects YYYYMMDD-style values (e.g. 20251222), milliseconds and
    // implausibly far-future tags so they cannot wreck feed ordering.
    (1_230_768_000..=now.saturating_add(7 * 86_400)).contains(&ts)
}

pub(super) fn parse_published_at(raw: &str) -> Option<u64> {
    let ts = raw.trim().parse::<u64>().ok()?;
    is_plausible_timestamp(ts).then_some(ts)
}

pub(super) fn normalize_published_at(published_at: Option<u64>, created_at: u64) -> u64 {
    match published_at {
        Some(ts) if is_plausible_timestamp(ts) => ts,
        _ => created_at,
    }
}

pub(super) fn parse_duration_secs(raw: &str) -> Option<f64> {
    let value = raw.trim().parse::<f64>().ok()?;
    (value.is_finite() && value >= 0.0).then_some(value)
}

pub(super) fn non_empty_trimmed(opt: Option<&String>) -> Option<String> {
    opt.map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

pub(super) fn strip_urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;

    while let Some(idx) = find_next_http_url(rest) {
        out.push_str(&rest[..idx]);
        let after = &rest[idx..];
        match after.find(char::is_whitespace) {
            Some(end) => {
                out.push(' ');
                rest = &after[end..];
            }
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);

    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn find_next_http_url(text: &str) -> Option<usize> {
    match (text.find("https://"), text.find("http://")) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}
