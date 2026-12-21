use std::collections::{HashMap, HashSet};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use nostr_sdk::prelude::{Client, Event, EventId, Filter};

use super::types::{AuthorPlaylist, ParsedVariant, PlaylistRef, VideoItem, VideoVariant};
use super::url_media::{
    is_hls_media, is_http_url, is_playable_media, is_sha256_hex, is_youtube_url, non_empty_trimmed,
    normalize_archive_org_url, normalize_blossom_servers, parse_dim_height, parse_duration_secs,
    parse_published_at, resolve_blossom_hash_and_ext, strip_urls, variant_format_rank,
};
use super::{KIND_PLAYLIST, NSFW_PLATFORMS, NSFW_TAGS};
use crate::video_ref::{
    KIND_ADDRESSABLE_SHORT, KIND_ADDRESSABLE_VIDEO, KIND_REGULAR_SHORT, KIND_REGULAR_VIDEO,
    VideoKey, is_addressable_video_kind, merge_alias_lists,
};

pub(super) fn insert_deduped_video(
    deduped: &mut HashMap<VideoKey, (VideoItem, u64)>,
    mut item: VideoItem,
    created_at: u64,
) {
    let key = item.video_ref().dedup_key();
    match deduped.get_mut(&key) {
        None => {
            deduped.insert(key, (item, created_at));
        }
        Some((existing, existing_created_at)) => {
            if prefer_candidate(item.kind, created_at, existing.kind, *existing_created_at) {
                merge_alias_lists(
                    &item.id,
                    &mut item.alias_ids,
                    &existing.id,
                    &existing.alias_ids,
                );
                *existing = item;
                *existing_created_at = created_at;
            } else {
                merge_alias_lists(
                    &existing.id,
                    &mut existing.alias_ids,
                    &item.id,
                    &item.alias_ids,
                );
            }
        }
    }
}

pub(super) fn sorted_videos_from_dedup(
    deduped: HashMap<VideoKey, (VideoItem, u64)>,
) -> Vec<VideoItem> {
    let mut entries: Vec<(VideoItem, u64)> = deduped.into_values().collect();
    entries.sort_by(|(a, a_created), (b, b_created)| {
        b.published_at
            .cmp(&a.published_at)
            .then_with(|| b_created.cmp(a_created))
            .then_with(|| b.id.cmp(&a.id))
    });
    entries.into_iter().map(|(item, _)| item).collect()
}

pub(super) fn parse_playlist_event(event: &Event) -> Option<AuthorPlaylist> {
    if event.kind.as_u16() != KIND_PLAYLIST {
        return None;
    }

    let mut identifier: Option<String> = None;
    let mut title_tag: Option<String> = None;
    let mut description_tag: Option<String> = None;
    let mut image: Option<String> = None;
    let mut item_refs: Vec<PlaylistRef> = Vec::new();

    for tag in event.tags.iter() {
        let slice = tag.as_slice();
        let Some(name) = slice.first().map(String::as_str) else {
            continue;
        };

        match name {
            "d" => {
                if identifier.is_none() {
                    identifier = non_empty_trimmed(slice.get(1));
                }
            }
            "title" => {
                if title_tag.is_none() {
                    title_tag = non_empty_trimmed(slice.get(1));
                }
            }
            "description" => {
                if description_tag.is_none() {
                    description_tag = non_empty_trimmed(slice.get(1));
                }
            }
            "image" => {
                if image.is_none()
                    && let Some(val) = non_empty_trimmed(slice.get(1))
                    && is_http_url(&val)
                {
                    image = Some(normalize_archive_org_url(&val));
                }
            }
            "e" => {
                if let Some(event_id) = non_empty_trimmed(slice.get(1)) {
                    item_refs.push(PlaylistRef {
                        kind: None,
                        pubkey: None,
                        identifier: None,
                        event_id: Some(event_id),
                    });
                }
            }
            "a" => {
                if let Some(coord) = non_empty_trimmed(slice.get(1)) {
                    let mut parts = coord.splitn(3, ':');
                    if let (Some(kind_str), Some(pk_str), Some(id_str)) =
                        (parts.next(), parts.next(), parts.next())
                        && let Ok(kind) = kind_str.trim().parse::<u16>()
                    {
                        let pubkey = pk_str.trim();
                        let ident = id_str.trim();
                        if !pubkey.is_empty() && !ident.is_empty() {
                            item_refs.push(PlaylistRef {
                                kind: Some(kind),
                                pubkey: Some(pubkey.to_string()),
                                identifier: Some(ident.to_string()),
                                event_id: None,
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let identifier = identifier.unwrap_or_default();
    let title = title_tag
        .or_else(|| (!identifier.is_empty()).then(|| identifier.clone()))
        .unwrap_or_else(|| "Untitled Playlist".to_string());
    let description = description_tag.unwrap_or_else(|| event.content.trim().to_string());

    Some(AuthorPlaylist {
        id: event.id.to_hex(),
        identifier,
        title,
        description,
        image,
        pubkey: event.pubkey.to_hex(),
        created_at: event.created_at.as_secs(),
        item_refs,
    })
}

pub(super) fn prefer_candidate(
    candidate_kind: u16,
    candidate_created_at: u64,
    existing_kind: u16,
    existing_created_at: u64,
) -> bool {
    let candidate_is_addressable = is_addressable_video_kind(candidate_kind);
    let existing_is_addressable = is_addressable_video_kind(existing_kind);
    match (candidate_is_addressable, existing_is_addressable) {
        (true, false) => true,
        (false, true) => false,
        _ => candidate_created_at > existing_created_at,
    }
}

pub fn parse_video_event_public(
    event: &Event,
    hide_nsfw: bool,
    blossom_servers: &[String],
) -> Option<VideoItem> {
    parse_video_event(event, hide_nsfw, blossom_servers)
}

pub(super) fn parse_video_event(
    event: &Event,
    hide_nsfw: bool,
    blossom_servers: &[String],
) -> Option<VideoItem> {
    let kind = event.kind.as_u16();
    if !matches!(
        kind,
        KIND_ADDRESSABLE_VIDEO | KIND_REGULAR_VIDEO | KIND_ADDRESSABLE_SHORT | KIND_REGULAR_SHORT
    ) {
        return None;
    }

    if hide_nsfw && is_nsfw_event(event) {
        return None;
    }

    let mut identifier: Option<String> = None;
    let mut title_tag: Option<String> = None;
    let mut published_at: Option<u64> = None;
    let mut top_duration: Option<f64> = None;
    let mut thumb_tag: Option<String> = None;
    let mut legacy_url: Option<String> = None;
    let mut legacy_mime: Option<String> = None;
    let mut legacy_dim: Option<String> = None;
    let mut has_imeta = false;
    let mut imeta_images: Vec<String> = Vec::new();
    let mut imeta_alt: Option<String> = None;
    let mut parsed_variants: Vec<ParsedVariant> = Vec::new();
    let mut text_tracks: Vec<(String, String)> = Vec::new();
    let mut tags: Vec<String> = Vec::new();
    let mut seen_tags: HashSet<String> = HashSet::new();
    let mut content_warning: Option<String> = None;
    let mut has_content_warning_tag = false;
    let mut has_nsfw_tag = false;

    for tag in event.tags.iter() {
        let slice = tag.as_slice();
        let Some(name) = slice.first().map(String::as_str) else {
            continue;
        };

        match name {
            "d" => {
                if identifier.is_none()
                    && let Some(val) = slice.get(1).filter(|s| !s.is_empty())
                {
                    identifier = Some(val.clone());
                }
            }
            "title" => {
                if title_tag.is_none()
                    && let Some(val) = non_empty_trimmed(slice.get(1))
                {
                    title_tag = Some(val);
                }
            }
            "published_at" => {
                if published_at.is_none()
                    && let Some(val) = slice.get(1).and_then(|s| parse_published_at(s))
                {
                    published_at = Some(val);
                }
            }
            "duration" => {
                if top_duration.is_none() {
                    top_duration = slice.get(1).and_then(|s| parse_duration_secs(s));
                }
            }
            "thumb" => {
                if thumb_tag.is_none()
                    && let Some(val) = non_empty_trimmed(slice.get(1))
                    && is_http_url(&val)
                {
                    thumb_tag = Some(normalize_archive_org_url(&val));
                }
            }
            "url" => {
                if legacy_url.is_none()
                    && let Some(val) = non_empty_trimmed(slice.get(1))
                {
                    legacy_url = Some(val);
                }
            }
            "m" => {
                if legacy_mime.is_none()
                    && let Some(val) = non_empty_trimmed(slice.get(1))
                {
                    legacy_mime = Some(val.to_ascii_lowercase());
                }
            }
            "dim" => {
                if legacy_dim.is_none()
                    && let Some(val) = non_empty_trimmed(slice.get(1))
                {
                    legacy_dim = Some(val);
                }
            }
            "content-warning" => {
                has_content_warning_tag = true;
                if content_warning.is_none()
                    && let Some(val) = non_empty_trimmed(slice.get(1))
                {
                    content_warning = Some(val);
                }
            }
            "t" => {
                if let Some(val) = non_empty_trimmed(slice.get(1)) {
                    if NSFW_TAGS.contains(&val.to_ascii_lowercase().as_str()) {
                        has_nsfw_tag = true;
                    }
                    if seen_tags.insert(val.to_ascii_lowercase()) {
                        tags.push(val);
                    }
                }
            }
            "text-track" => {
                if let Some(track_url) = non_empty_trimmed(slice.get(1))
                    && is_http_url(&track_url)
                {
                    let lang = slice
                        .get(2)
                        .map(|s| s.trim().to_string())
                        .unwrap_or_default();
                    text_tracks.push((track_url, lang));
                }
            }
            "imeta" => {
                has_imeta = true;
                if let Some((variant, images, alt)) = parse_imeta_tag(&slice[1..]) {
                    if let Some(v) = variant {
                        parsed_variants.push(v);
                    }
                    imeta_images.extend(images);
                    if imeta_alt.is_none() {
                        imeta_alt = alt;
                    }
                }
            }
            _ => {}
        }
    }

    if !has_imeta
        && let Some(url) = legacy_url
        && is_http_url(&url)
        && !is_youtube_url(&url)
        && is_playable_media(&url, legacy_mime.as_deref())
    {
        let url = normalize_archive_org_url(&url);
        let height = legacy_dim.as_deref().and_then(parse_dim_height);
        let quality = height.map(|h| format!("{h}p"));
        let is_hls = is_hls_media(&url, legacy_mime.as_deref());
        parsed_variants.push(ParsedVariant {
            variant: VideoVariant {
                url,
                mime_type: legacy_mime,
                dimensions: legacy_dim,
                quality,
                fallback_urls: Vec::new(),
                is_hls,
            },
            height,
            duration: top_duration,
            sha256: None,
        });
    }

    if parsed_variants.is_empty() {
        return None;
    }

    parsed_variants.sort_by(|a, b| {
        b.height
            .unwrap_or(0)
            .cmp(&a.height.unwrap_or(0))
            .then_with(|| variant_format_rank(&b.variant).cmp(&variant_format_rank(&a.variant)))
    });

    let duration_f64 = parsed_variants
        .iter()
        .find_map(|v| v.duration)
        .or(top_duration);
    let duration_secs = duration_f64
        .filter(|d| d.is_finite() && *d >= 0.0)
        .map(|d| d.floor() as u64)
        .unwrap_or(0);

    let normalized_blossom_servers = normalize_blossom_servers(blossom_servers);

    let variant_hashes: Vec<Option<String>> =
        parsed_variants.iter().map(|pv| pv.sha256.clone()).collect();

    let variants: Vec<VideoVariant> = parsed_variants.into_iter().map(|v| v.variant).collect();

    let mut video_urls = Vec::new();
    let mut seen_urls = HashSet::new();
    for variant in &variants {
        if seen_urls.insert(variant.url.clone()) {
            video_urls.push(variant.url.clone());
        }
    }
    for variant in &variants {
        for fallback in &variant.fallback_urls {
            if seen_urls.insert(fallback.clone()) {
                video_urls.push(fallback.clone());
            }
        }
    }
    if !normalized_blossom_servers.is_empty() {
        for (variant, imeta_sha256) in variants.iter().zip(variant_hashes.iter()) {
            if variant.is_hls {
                continue;
            }
            let Some((sha256, ext)) =
                resolve_blossom_hash_and_ext(variant, imeta_sha256.as_deref())
            else {
                continue;
            };
            if ext.eq_ignore_ascii_case("m3u8") {
                continue;
            }
            for candidate in
                crate::blossom::mirrors(&normalized_blossom_servers, &sha256, Some(&ext))
            {
                if seen_urls.insert(candidate.clone()) {
                    video_urls.push(candidate);
                }
            }
        }
    }

    let mut thumbnail_candidates: Vec<String> = Vec::new();
    for url in imeta_images.into_iter().chain(thumb_tag) {
        let url = url.trim().to_string();
        if is_http_url(&url) && !thumbnail_candidates.contains(&url) {
            thumbnail_candidates.push(url);
        }
    }
    let mut thumbnail_candidates = thumbnail_candidates.into_iter();
    let thumbnail_url = thumbnail_candidates.next();
    let thumbnail_fallbacks: Vec<String> = thumbnail_candidates.collect();
    has_nsfw_tag |= event.tags.iter().any(|tag| {
        let slice = tag.as_slice();
        matches!(
            (slice.first(), slice.get(1)),
            (Some(name), Some(value)) if is_nsfw_marker(name, value)
        )
    });
    if content_warning.is_none() && (has_content_warning_tag || has_nsfw_tag) {
        content_warning = Some("NSFW".to_string());
    }

    let title = title_tag
        .or(imeta_alt)
        .or_else(|| {
            let stripped = strip_urls(&event.content);
            (!stripped.is_empty()).then_some(stripped)
        })
        .unwrap_or_else(|| "Untitled video".to_string());

    Some(VideoItem {
        id: event.id.to_hex(),
        kind,
        identifier,
        title,
        description: event.content.trim().to_string(),
        pubkey: event.pubkey.to_hex(),
        author_profile: None,
        author_name: None,
        thumbnail_url,
        thumbnail_fallbacks,
        duration_secs,
        published_at: published_at.unwrap_or_else(|| event.created_at.as_secs()),
        video_urls,
        variants,
        text_tracks,
        tags,
        content_warning,
        alias_ids: Vec::new(),
    })
}

/// Ensures an addressable video item has its `d` identifier resolved before performing
/// community actions (comments, reactions, reports, etc.).
#[allow(dead_code)]
pub async fn resolve_video_ref(
    video: &VideoItem,
    relays: &[String],
    blossom_servers: &[String],
) -> Result<VideoItem> {
    if !video.video_ref().needs_resolution() {
        return Ok(video.clone());
    }
    let event_id = EventId::from_hex(&video.id)
        .with_context(|| format!("invalid event id for video resolution: {}", video.id))?;
    let relay_list: Vec<String> = relays
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| s.starts_with("wss://") || s.starts_with("ws://"))
        .collect();
    if relay_list.is_empty() {
        bail!("no relays configured to resolve video reference");
    }
    let client = Client::default();
    for relay in &relay_list {
        let _ = client.add_relay(relay).await;
    }
    client.connect().await;
    let filter = Filter::new().id(event_id).limit(1);
    let events = client
        .fetch_events(filter)
        .timeout(Duration::from_secs(4))
        .await
        .context("failed to fetch video event for reference resolution")?;
    client.disconnect().await;

    crate::local_relay::ingest(&events).await;
    for event in events.into_iter() {
        if let Some(mut resolved) = parse_video_event(&event, false, blossom_servers) {
            merge_alias_lists(
                &resolved.id,
                &mut resolved.alias_ids,
                &video.id,
                &video.alias_ids,
            );
            return Ok(resolved);
        }
    }
    bail!("video event {} not found on configured relays", video.id)
}

fn parse_imeta_tag(
    entries: &[String],
) -> Option<(Option<ParsedVariant>, Vec<String>, Option<String>)> {
    let mut url: Option<String> = None;
    let mut mime_type: Option<String> = None;
    let mut dimensions: Option<String> = None;
    let mut duration: Option<f64> = None;
    let mut images: Vec<String> = Vec::new();
    let mut fallback_urls: Vec<String> = Vec::new();
    let mut alt: Option<String> = None;
    let mut sha256: Option<String> = None;

    for entry in entries {
        let Some((key, raw_value)) = entry.split_once(' ') else {
            continue;
        };
        let key = key.trim();
        let value = raw_value.trim();
        if value.is_empty() {
            continue;
        }

        match key {
            "url" => {
                if url.is_none() {
                    url = Some(value.to_string());
                }
            }
            "m" => {
                if mime_type.is_none() {
                    mime_type = Some(value.to_ascii_lowercase());
                }
            }
            "dim" => {
                if dimensions.is_none() {
                    dimensions = Some(value.to_string());
                }
            }
            "duration" => {
                if duration.is_none() {
                    duration = parse_duration_secs(value);
                }
            }
            "image" => {
                if is_http_url(value) {
                    images.push(normalize_archive_org_url(value));
                }
            }
            "fallback" => {
                if is_http_url(value) && !is_youtube_url(value) {
                    fallback_urls.push(normalize_archive_org_url(value));
                }
            }
            "alt" => {
                if alt.is_none() {
                    alt = Some(value.to_string());
                }
            }
            "x" => {
                if sha256.is_none() && is_sha256_hex(value) {
                    sha256 = Some(value.to_ascii_lowercase());
                }
            }
            _ => {}
        }
    }

    let variant = url.and_then(|u| {
        if !is_http_url(&u) || is_youtube_url(&u) || !is_playable_media(&u, mime_type.as_deref()) {
            return None;
        }
        let u = normalize_archive_org_url(&u);
        let height = dimensions.as_deref().and_then(parse_dim_height);
        let quality = height.map(|h| format!("{h}p"));
        let is_hls = is_hls_media(&u, mime_type.as_deref());
        Some(ParsedVariant {
            variant: VideoVariant {
                url: u,
                mime_type,
                dimensions,
                quality,
                fallback_urls,
                is_hls,
            },
            height,
            duration,
            sha256,
        })
    });

    if variant.is_none() && images.is_empty() && alt.is_none() {
        return None;
    }

    Some((variant, images, alt))
}

fn is_nsfw_event(event: &Event) -> bool {
    for tag in event.tags.iter() {
        let slice = tag.as_slice();
        let Some(name) = slice.first().map(String::as_str) else {
            continue;
        };
        if name.eq_ignore_ascii_case("content-warning") {
            return true;
        }
        if let Some(val) = slice.get(1)
            && is_nsfw_marker(name, val)
        {
            return true;
        }
    }
    false
}

/// Whether one tag marks the video as adult content without a NIP-36 content-warning:
/// an NSFW hashtag, or an import from an adult platform (`d` prefix, `client`, `source`),
/// as in nostube web's `hasNsfwPlatformAttributes`.
fn is_nsfw_marker(name: &str, value: &str) -> bool {
    let value = value.trim().to_ascii_lowercase();
    match name {
        "t" => NSFW_TAGS.contains(&value.as_str()),
        "d" => NSFW_PLATFORMS.iter().any(|p| value.starts_with(p)),
        "client" | "source" => NSFW_PLATFORMS.contains(&value.as_str()),
        _ => false,
    }
}
