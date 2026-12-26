use anyhow::{Context, Result, bail};
use image::imageops::FilterType;
use nostr_sdk::prelude::{FromBech32, Nip19, Timestamp};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use url::Url;

use super::search::http_client;
use super::types::{VideoItem, VideoVariant};
use super::{THUMB_MAX_HEIGHT, THUMB_MAX_WIDTH, VIDEO_EXTENSIONS, image_proxy_url};

/// Builds an imgproxy URL that extracts a still frame from the video when the
/// event carries no usable thumbnail image. Blossom hash-addressed videos use the
/// fixed preset route; everything else uses the unsigned directive route.
pub fn video_frame_thumbnail_url(video: &VideoItem) -> Option<String> {
    let (url, ext) = frame_source(video)?;
    frame_url(&url, ext, &video.pubkey)
}

fn frame_source(video: &VideoItem) -> Option<(String, &'static str)> {
    let url = select_extractable_video_url(video)?;
    let mime = video
        .variants
        .iter()
        .find(|variant| variant.url == url)
        .and_then(|variant| variant.mime_type.as_deref());
    Some((url.to_owned(), video_extension_for_mime(mime)))
}

fn frame_url(url: &str, ext: &str, author: &str) -> Option<String> {
    // The preset identifies videos by extension, including extensionless Blossom hashes.
    if let Some((hash, None, host)) = parse_blossom_asset_url(url) {
        return proxied_thumbnail_url(
            &format!("https://{host}/{hash}.{ext}"),
            author,
            ImageKind::Video,
        );
    }
    proxied_thumbnail_url(url, author, ImageKind::Video)
}

fn video_extension_for_mime(mime: Option<&str>) -> &'static str {
    match mime.map(|m| m.trim().to_ascii_lowercase()).as_deref() {
        Some("video/webm") => "webm",
        Some("video/quicktime") => "mov",
        Some("video/x-matroska") => "mkv",
        _ => "mp4",
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum ImageKind {
    Video,
    Avatar,
    Banner,
    Poster,
    /// Square album / track cover art.
    Cover,
    /// A picture linked in a chat message or comment. It may move.
    ChatInline,
}

impl ImageKind {
    pub(crate) fn bounds(self) -> (u32, u32) {
        match self {
            Self::Video => (480, 560),
            Self::Avatar => (128, 128),
            Self::Banner => (1200, 300),
            Self::Poster => (480, 270),
            Self::Cover => (320, 320),
            Self::ChatInline => (320, 320),
        }
    }

    fn preset(self) -> &'static str {
        match self {
            Self::Avatar => "profile-avatar-v1",
            Self::Banner => "embed-card-v1",
            Self::Video | Self::Poster | Self::Cover => "feed-preview-v1",
            Self::ChatInline => "chat-inline-v1",
        }
    }
}

fn proxied_thumbnail_url(source_url: &str, author_pubkey: &str, kind: ImageKind) -> Option<String> {
    if let Some((sha256, ext, host)) = parse_blossom_asset_url(source_url) {
        let filename = crate::blossom::filename(&sha256, ext.as_deref());
        let preset = kind.preset();
        let base = image_proxy_url();
        let mut url = Url::parse(&format!("{base}/v1/preset/{preset}/{filename}")).ok()?;
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("xs", &host);
            if is_sha256_hex(author_pubkey) {
                query.append_pair("as", author_pubkey);
            }
        }
        return Some(url.to_string());
    }

    let (w, h) = if kind == ImageKind::Video {
        (480, 480)
    } else {
        kind.bounds()
    };
    let encoded = utf8_percent_encode(source_url, NON_ALPHANUMERIC);
    let base = image_proxy_url();
    let options = if kind == ImageKind::ChatInline {
        format!("f:webp/q:75/rs:fit:{w}:{h}/anim:1")
    } else {
        format!("f:webp/q:82/rs:fit:{w}:{h}")
    };
    Some(format!("{base}/insecure/{options}/plain/{encoded}"))
}

/// Key by the first usable event image, regardless of which fallback succeeds.
/// A video without an image has no request at all when frame extraction is disabled.
pub fn video_thumbnail_key(video: &VideoItem, use_proxy: bool) -> Option<String> {
    video
        .thumbnail_url
        .iter()
        .chain(&video.thumbnail_fallbacks)
        .map(|url| url.trim())
        .find(|url| allowed_image_url(url, use_proxy).is_some())
        .map(str::to_owned)
        .or_else(|| {
            if use_proxy {
                video_frame_thumbnail_url(video)
            } else {
                None
            }
        })
}

/// Only the event fields needed after layout. Build proxy and mirror URLs off the UI thread.
pub(crate) struct ImageRequest {
    author: String,
    images: Vec<String>,
    frame: Option<(String, &'static str)>,
    /// Fetch the image again when it is older; None if it never changes.
    pub(crate) max_age: Option<std::time::Duration>,
}

impl ImageRequest {
    pub(crate) fn single(url: &str, author: &str) -> Self {
        Self {
            author: author.to_owned(),
            images: vec![url.to_owned()],
            frame: None,
            max_age: None,
        }
    }

    pub(crate) fn renewed_after(mut self, max_age: std::time::Duration) -> Self {
        self.max_age = Some(max_age);
        self
    }

    pub(crate) fn video(video: &VideoItem, use_proxy: bool) -> Self {
        Self {
            author: video.pubkey.clone(),
            images: video
                .thumbnail_url
                .iter()
                .chain(&video.thumbnail_fallbacks)
                .cloned()
                .collect(),
            frame: if use_proxy { frame_source(video) } else { None },
            max_age: None,
        }
    }

    pub(crate) fn candidates(
        &self,
        kind: ImageKind,
        use_proxy: bool,
        servers: &[String],
    ) -> Vec<String> {
        let mut out = image_candidates(
            kind,
            self.images.iter().map(String::as_str),
            &self.author,
            use_proxy,
            servers,
        );
        if use_proxy
            && let Some((url, ext)) = &self.frame
            && let Some(frame) = frame_url(url, ext, &self.author)
            && !out.contains(&frame)
        {
            out.push(frame);
        }
        out
    }
}

fn is_image_proxy(url: &Url) -> bool {
    let Some(host) = url.host_str().map(|h| h.trim_end_matches('.')) else {
        return false;
    };
    if host.eq_ignore_ascii_case("imgproxy.nostu.be") {
        return true;
    }
    Url::parse(&image_proxy_url())
        .ok()
        .and_then(|configured| {
            configured
                .host_str()
                .map(|h| h.trim_end_matches('.').to_string())
        })
        .is_some_and(|configured_host| host.eq_ignore_ascii_case(&configured_host))
}

fn allowed_image_url(raw: &str, use_proxy: bool) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    let allowed = if is_image_proxy(&url) {
        use_proxy
    } else {
        crate::media_url::is_allowed(&url)
    };
    (matches!(url.scheme(), "http" | "https") && url.has_host() && allowed).then_some(url)
}

pub(super) fn image_candidates<'a>(
    kind: ImageKind,
    images: impl IntoIterator<Item = &'a str>,
    author: &str,
    use_proxy: bool,
    blossom_servers: &[String],
) -> Vec<String> {
    let servers = normalize_blossom_servers(blossom_servers);
    let mut out = Vec::new();
    let mut push = |url: String| {
        if !out.contains(&url) {
            out.push(url);
        }
    };
    for image in images {
        let image = image.trim();
        // The cover of a local audio file: nothing to proxy or look up elsewhere.
        if crate::audio::local::cover_file(image).is_some() {
            push(image.to_owned());
            continue;
        }
        let Some(url) = allowed_image_url(image, use_proxy) else {
            continue;
        };
        if is_image_proxy(&url) {
            push(image.to_owned());
            continue;
        }
        if use_proxy && let Some(proxied) = proxied_thumbnail_url(image, author, kind) {
            push(proxied);
            // Pictures from strangers must not tell their server who is watching.
            if kind == ImageKind::ChatInline {
                continue;
            }
        }
        push(image.to_owned());
        if let Some((hash, ext, _)) = parse_blossom_asset_url(image) {
            for mirror in crate::blossom::mirrors(&servers, &hash, ext.as_deref()) {
                push(mirror);
            }
        }
    }
    out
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
    let blob = crate::blossom::parse(raw_url, crate::blossom::Purpose::Preview)?;
    Some((blob.hash, blob.ext, blob.host))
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

/// Downloads an image (using the local media cache when `cache_enabled` is true; with
/// `refresh` the cached copy is only written, not read),
/// resizes to fit within `max_w x max_h` preserving aspect ratio,
/// and converts pixel bytes from RGBA to BGRA (matching GPUI's RenderImage format).
pub async fn fetch_image_bgra(
    url: &str,
    max_w: u32,
    max_h: u32,
    cache_enabled: bool,
    use_proxy: bool,
    refresh: bool,
) -> Result<(u32, u32, Vec<u8>)> {
    if max_w == 0 || max_h == 0 {
        bail!("image dimensions must be greater than zero");
    }
    let bytes = fetch_image_data(url, cache_enabled, use_proxy, refresh).await?;
    tokio::task::spawn_blocking(move || decode_image_bgra(&bytes, max_w, max_h))
        .await
        .context("image decode task panicked")?
}

/// [`fetch_image_bgra`] for a picture that may move: all its frames.
pub async fn fetch_image_frames(
    url: &str,
    max_w: u32,
    max_h: u32,
    cache_enabled: bool,
    use_proxy: bool,
    refresh: bool,
) -> Result<Vec<image::Frame>> {
    let bytes = fetch_image_data(url, cache_enabled, use_proxy, refresh).await?;
    tokio::task::spawn_blocking(move || crate::animated_image::decode_frames(&bytes, max_w, max_h))
        .await
        .context("image decode task panicked")?
}

async fn fetch_image_data(
    url: &str,
    cache_enabled: bool,
    use_proxy: bool,
    refresh: bool,
) -> Result<Vec<u8>> {
    if let Some(file) = crate::audio::local::cover_file(url) {
        return std::fs::read(&file).context("local cover is gone");
    }
    if !is_http_url(url) {
        bail!("image URL must be http or https: {url}");
    }

    // A raw event URL can redirect to the proxy even if the cascade excluded it.
    let client = if use_proxy {
        http_client()
    } else {
        if is_image_proxy(&Url::parse(url)?) {
            bail!("image proxy disabled");
        }
        static DIRECT: std::sync::OnceLock<reqwest::Result<reqwest::Client>> =
            std::sync::OnceLock::new();
        let direct = DIRECT.get_or_init(|| {
            reqwest::Client::builder()
                .user_agent("nostube")
                .timeout(std::time::Duration::from_secs(10))
                .redirect(reqwest::redirect::Policy::custom(|attempt| {
                    if is_image_proxy(attempt.url()) {
                        attempt.error("image redirect blocked")
                    } else if let Some(error) = crate::media_url::redirect_error(&attempt) {
                        attempt.error(error)
                    } else {
                        attempt.follow()
                    }
                }))
                .build()
        });
        match direct {
            Ok(client) => client,
            Err(err) => bail!("no image client: {err}"),
        }
    };
    let cache = crate::media_cache::MediaCache::global();
    if refresh {
        cache.download_image(client, url, cache_enabled).await
    } else {
        cache.fetch_image_bytes(client, url, cache_enabled).await
    }
}

/// Downloads an image thumbnail, resizes to fit within 480x270 preserving aspect ratio,
/// and converts pixel bytes from RGBA to BGRA (matching GPUI's RenderImage format).
#[allow(dead_code)]
pub async fn fetch_thumbnail_bgra(url: &str) -> Result<(u32, u32, Vec<u8>)> {
    fetch_image_bgra(url, THUMB_MAX_WIDTH, THUMB_MAX_HEIGHT, true, false, false).await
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
    for px in pixels.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }

    Ok((width, height, pixels))
}

pub(super) fn short_pubkey(pubkey: &str) -> String {
    pubkey.chars().take(8).collect()
}

pub(crate) use crate::blossom::{is_sha256_hex, normalize_blossom_servers};

pub(super) fn extract_blossom_hash_and_ext(raw_url: &str) -> Option<(String, Option<String>)> {
    let blob = crate::blossom::parse(raw_url, crate::blossom::Purpose::VideoHint)?;
    Some((blob.hash, blob.ext))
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
                || raw_oldest.is_none_or(|oldest| oldest == 0)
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

#[cfg(test)]
mod parser_tests {
    use super::*;
    use crate::media_cache::parse_blossom_url;

    #[test]
    fn blossom_parser_policies() {
        let hash = "AB".repeat(32);
        for (prefix, suffix, disk, image, video) in [
            (
                "https://cdn.test/",
                ".JPEG?x=1",
                Some("jpg"),
                Some("jpeg"),
                Some("jpeg"),
            ),
            ("https://cdn.test/files/", ".mp4", None, None, Some("mp4")),
            ("https://image.nostr.build/", ".png", None, None, None),
            ("https://imgproxy.nostu.be/", ".png", None, None, None),
            ("https://cdn.test/", ".bad-ext", Some(""), None, Some("")),
            ("https://cdn.test/", ".webp/", Some("webp"), None, None),
            ("ftp://cdn.test/", "", None, None, None),
        ] {
            let url = format!("{prefix}{hash}{suffix}");
            let expected = |ext: &str| {
                (
                    hash.to_lowercase(),
                    (!ext.is_empty()).then(|| ext.to_owned()),
                )
            };
            assert_eq!(parse_blossom_url(&url), disk.map(expected), "{url}");
            assert_eq!(
                parse_blossom_asset_url(&url).map(|(h, e, _)| (h, e)),
                image.map(expected),
                "{url}"
            );
            assert_eq!(
                extract_blossom_hash_and_ext(&url),
                video.map(expected),
                "{url}"
            );
        }
    }
}
