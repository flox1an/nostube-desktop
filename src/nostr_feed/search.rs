use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use nostr_sdk::prelude::{Event, Filter, Kind, Timestamp};

use super::author::populate_author_names;
use super::event_parser::{insert_deduped_video, parse_video_event};
use super::types::{
    RelatedHit, RelatedResponse, SearchDate, SearchDuration, SearchFeature, SearchHit,
    SearchOptions, SearchResponse, SearchSafety, SearchSort, SearchType, VideoItem, VideoPage,
    VideoVariant,
};
use super::url_media::{
    is_hls_media, is_http_url, is_youtube_url, normalize_blossom_servers, normalize_published_at,
    page_cursor, parse_dim_height, resolve_blossom_hash_and_ext,
};
use super::{DEFAULT_RELAYS, NSFW_TAGS, search_service_url};
use crate::video_ref::{
    KIND_ADDRESSABLE_SHORT, KIND_ADDRESSABLE_VIDEO, KIND_REGULAR_SHORT, KIND_REGULAR_VIDEO,
    VideoKey,
};

/// Fetches a page of horizontal video events (kinds 34235 and 21) using an optional `until`
/// Unix-timestamp cursor, returning parsed items along with the raw oldest `created_at` cursor.
pub async fn fetch_videos_page(
    limit: usize,
    until: Option<u64>,
    relays: &[String],
    blossom_servers: &[String],
    hide_nsfw: bool,
    daily_grouping: bool,
    keep: fn(&VideoItem) -> bool,
) -> Result<VideoPage> {
    fetch_kinds_page(
        &[KIND_ADDRESSABLE_VIDEO, KIND_REGULAR_VIDEO],
        limit,
        until,
        relays,
        blossom_servers,
        hide_nsfw,
        daily_grouping,
        keep,
    )
    .await
}

pub async fn fetch_shorts_page(
    limit: usize,
    until: Option<u64>,
    relays: &[String],
    blossom_servers: &[String],
    hide_nsfw: bool,
    daily_grouping: bool,
) -> Result<VideoPage> {
    fetch_kinds_page(
        &[KIND_ADDRESSABLE_SHORT, KIND_REGULAR_SHORT],
        limit,
        until,
        relays,
        blossom_servers,
        hide_nsfw,
        daily_grouping,
        |_| true,
    )
    .await
}

async fn fetch_kinds_page(
    kinds: &[u16],
    limit: usize,
    until: Option<u64>,
    relays: &[String],
    blossom_servers: &[String],
    hide_nsfw: bool,
    daily_grouping: bool,
    keep: fn(&VideoItem) -> bool,
) -> Result<VideoPage> {
    if limit == 0 {
        return Ok(VideoPage {
            videos: Vec::new(),
            oldest_created_at: None,
            exhausted: true,
        });
    }

    let client = super::pool::ScopedClient::new();
    let mut seen_relays = HashSet::new();
    let mut added_any = false;

    let candidate_relays: Vec<&str> = relays
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    let effective_relays: Vec<&str> = if candidate_relays.is_empty() {
        DEFAULT_RELAYS.to_vec()
    } else {
        candidate_relays
    };

    for relay in effective_relays {
        if seen_relays.insert(relay.to_string()) && client.add_relay(relay).await.is_ok() {
            added_any = true;
        }
    }
    if !added_any {
        bail!("failed to add any relays");
    }

    client.connect_and_wait(Duration::from_secs(4)).await;

    let fetch_limit = limit.saturating_mul(8).clamp(200, 400);
    let mut filter = Filter::new()
        .kinds(kinds.iter().copied().map(Kind::from_u16))
        .limit(fetch_limit);
    if let Some(until_secs) = until {
        filter = filter.until(Timestamp::from(until_secs));
    }

    let events = match client
        .fetch_events(filter)
        .timeout(Duration::from_secs(10))
        .await
    {
        Ok(events) => events,
        Err(err) => {
            client.disconnect().await;
            return Err(err).context("failed to fetch video events from relays");
        }
    };

    crate::local_relay::ingest(&events).await;
    let mut page = video_page(
        &events.into_iter().collect::<Vec<_>>(),
        limit,
        until,
        blossom_servers,
        hide_nsfw,
        daily_grouping,
        keep,
    );
    populate_author_names(&client, &mut page.videos).await;
    client.disconnect().await;
    Ok(page)
}

/// Newest `limit` videos of `events` that `keep` accepts. What it drops takes neither a
/// place on the page nor an author's place for the day.
pub(crate) fn video_page(
    events: &[Event],
    limit: usize,
    until: Option<u64>,
    blossom_servers: &[String],
    hide_nsfw: bool,
    daily_grouping: bool,
    keep: fn(&VideoItem) -> bool,
) -> VideoPage {
    let raw_oldest_created_at = events.iter().map(|e| e.created_at.as_secs()).min();

    let mut deduped: HashMap<VideoKey, (VideoItem, u64)> = HashMap::new();
    for event in events {
        let Some(item) = parse_video_event(event, hide_nsfw, blossom_servers) else {
            continue;
        };

        let created_at = event.created_at.as_secs();
        insert_deduped_video(&mut deduped, item, created_at);
    }

    let mut entries: Vec<(VideoItem, u64)> = deduped
        .into_values()
        .filter(|(item, _)| keep(item))
        .collect();
    entries.sort_by(|(a, a_created), (b, b_created)| {
        b.published_at
            .cmp(&a.published_at)
            .then_with(|| b_created.cmp(a_created))
            .then_with(|| b.id.cmp(&a.id))
    });

    let mut grouped: Vec<(VideoItem, u64)> = if daily_grouping {
        // Apply per-author UTC-day grouping so a single bulk uploader cannot flood the feed.
        let mut seen_author_days: HashSet<(String, u64)> = HashSet::new();
        let mut out = Vec::with_capacity(entries.len());
        for (item, created_at) in entries {
            let day = item.published_at / 86_400;
            if seen_author_days.insert((item.pubkey.clone(), day)) {
                out.push((item, created_at));
            }
        }
        out
    } else {
        entries
    };

    grouped.truncate(limit);
    // The next `until` cursor must follow what we actually showed, not the
    // oldest event any single sparse relay happened to return.
    let selected_oldest_created_at = grouped.iter().map(|(_, created_at)| *created_at).min();
    let (oldest_created_at, exhausted) = page_cursor(
        selected_oldest_created_at,
        raw_oldest_created_at,
        until,
        events.is_empty(),
    );
    let items: Vec<VideoItem> = grouped.into_iter().map(|(item, _)| item).collect();

    VideoPage {
        videos: items,
        oldest_created_at,
        exhausted,
    }
}

/// Searches videos through the hosted Nostube search service.
pub async fn search_videos(
    query: &str,
    limit: usize,
    offset: usize,
    options: &SearchOptions,
    safety: &SearchSafety,
    blossom_servers: &[String],
) -> Result<Vec<VideoItem>> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let endpoint = format!("{}/api/search", search_service_url());
    let mut params: Vec<(&str, String)> = vec![
        ("q", query.to_string()),
        ("limit", limit.clamp(1, 100).to_string()),
    ];
    if offset > 0 {
        params.push(("offset", offset.to_string()));
    }
    params.extend(search_query_params(options, safety));
    let hide_nsfw = normalize_nsfw_filter(&safety.nsfw_filter) == "hide";
    fetch_search_items(&endpoint, &params, hide_nsfw, blossom_servers).await
}

/// Fetches videos tagged with `tag` through the hosted Nostube search service.
pub async fn fetch_tag_videos(
    tag: &str,
    limit: usize,
    offset: usize,
    options: &SearchOptions,
    safety: &SearchSafety,
    blossom_servers: &[String],
) -> Result<Vec<VideoItem>> {
    let tag = tag.trim().trim_start_matches('#').trim().to_lowercase();
    if tag.is_empty() {
        return Ok(Vec::new());
    }
    let endpoint = format!("{}/api/tags", search_service_url());
    let mut params: Vec<(&str, String)> =
        vec![("t", tag), ("limit", limit.clamp(1, 100).to_string())];
    if offset > 0 {
        params.push(("offset", offset.to_string()));
    }
    params.extend(search_query_params(options, safety));
    let hide_nsfw = normalize_nsfw_filter(&safety.nsfw_filter) == "hide";
    fetch_search_items(&endpoint, &params, hide_nsfw, blossom_servers).await
}

fn normalize_nsfw_filter(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "warning" => "warning",
        "show" => "show",
        _ => "hide",
    }
}

pub(super) fn search_query_params(
    options: &SearchOptions,
    safety: &SearchSafety,
) -> Vec<(&'static str, String)> {
    let mut params = Vec::new();
    let search_type = match options.search_type {
        SearchType::All => None,
        SearchType::Videos => Some("videos"),
        SearchType::Shorts => Some("shorts"),
        SearchType::Audio => Some("audio"),
    };
    if let Some(value) = search_type {
        params.push(("type", value.to_string()));
    }
    let duration = match options.duration {
        SearchDuration::Any => None,
        SearchDuration::Short => Some("short"),
        SearchDuration::Medium => Some("medium"),
        SearchDuration::Long => Some("long"),
    };
    if let Some(value) = duration {
        params.push(("duration", value.to_string()));
    }
    let date = match options.date {
        SearchDate::Any => None,
        SearchDate::Today => Some("today"),
        SearchDate::Week => Some("week"),
        SearchDate::Month => Some("month"),
        SearchDate::Year => Some("year"),
    };
    if let Some(value) = date {
        params.push(("date", value.to_string()));
    }
    let sort = match options.sort {
        SearchSort::Relevance => None,
        SearchSort::Newest => Some("newest"),
        SearchSort::Oldest => Some("oldest"),
        SearchSort::Duration => Some("duration"),
    };
    if let Some(value) = sort {
        params.push(("sort", value.to_string()));
    }
    for feature in &options.features {
        let value = match feature {
            SearchFeature::Captions => "captions",
            SearchFeature::Hd => "hd",
            SearchFeature::Nostr => "nostr",
        };
        params.push(("feature", value.to_string()));
    }
    params.push((
        "nsfwFilter",
        normalize_nsfw_filter(&safety.nsfw_filter).to_string(),
    ));
    if let Some(preset) = safety
        .preset_pubkey
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        params.push(("presetPubkey", preset.to_string()));
    }
    params
}

async fn parse_json_response<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T> {
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        let detail = single_line_chars(&body, 120);
        let suffix = if detail.is_empty() {
            String::new()
        } else {
            format!(": {detail}")
        };
        bail!("search service returned HTTP {status}{suffix}");
    }
    let body = response
        .text()
        .await
        .context("failed to read search service response")?;
    serde_json::from_str(&body).context("invalid search service response")
}

/// Fills author names from the local store only. Authors it does not know are
/// resolved by the UI's profile loader in the background, so search results show
/// immediately instead of waiting up to 1.5 s for a fresh relay connection.
async fn populate_search_author_names(items: &mut [VideoItem]) {
    if items.is_empty() {
        return;
    }
    let authors: Vec<nostr_sdk::prelude::PublicKey> = items
        .iter()
        .map(|item| item.pubkey.as_str())
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .filter_map(|k| nostr_sdk::prelude::PublicKey::from_hex(k).ok())
        .collect();
    if authors.is_empty() {
        return;
    }
    let events =
        crate::local_relay::cached(Filter::new().kind(Kind::Metadata).authors(authors)).await;
    let profiles = super::author::latest_profiles(events.iter());
    for item in items {
        if let Some(profile) = profiles.get(&item.pubkey) {
            item.author_name = profile
                .display_name
                .clone()
                .or_else(|| profile.name.clone());
            item.author_profile = Some(profile.clone());
        }
    }
}

/// Fetches related videos through the hosted Nostube search service.
pub async fn fetch_related_videos(
    video_ref: &str,
    limit: usize,
    safety: &SearchSafety,
    blossom_servers: &[String],
) -> Result<Vec<VideoItem>> {
    let video_ref = video_ref.trim();
    if video_ref.is_empty() {
        return Ok(Vec::new());
    }
    let nsfw_filter = normalize_nsfw_filter(&safety.nsfw_filter);
    let mut body = serde_json::json!({
        "videoRef": video_ref,
        "limit": limit.clamp(1, 50),
        "nsfwFilter": nsfw_filter,
        "excludeContentWarnings": nsfw_filter == "hide",
    });
    if let Some(preset) = safety
        .preset_pubkey
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        body["presetPubkey"] = serde_json::json!(preset);
    }
    let endpoint = format!("{}/api/recommendations/related", search_service_url());
    let response = http_client()
        .post(&endpoint)
        .header("Content-Type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .context("failed to reach search service")?;
    let parsed: RelatedResponse = parse_json_response(response).await?;

    let normalized_blossom_servers = normalize_blossom_servers(blossom_servers);
    let hide_nsfw = nsfw_filter == "hide";
    let mut items = Vec::new();
    let mut seen_ids = HashSet::new();
    for hit in parsed.hits {
        if !seen_ids.insert(hit.id.trim().to_string()) {
            continue;
        }
        if let Some(item) = map_related_hit(hit, hide_nsfw, &normalized_blossom_servers) {
            items.push(item);
        }
    }

    populate_search_author_names(&mut items).await;
    Ok(items)
}

pub(super) fn map_related_hit(
    hit: RelatedHit,
    hide_nsfw: bool,
    normalized_blossom_servers: &[String],
) -> Option<VideoItem> {
    let id = hit.id.trim();
    if id.is_empty() {
        return None;
    }
    let kind = hit.kind;
    if !matches!(
        kind,
        KIND_ADDRESSABLE_VIDEO | KIND_REGULAR_VIDEO | KIND_ADDRESSABLE_SHORT | KIND_REGULAR_SHORT
    ) {
        return None;
    }
    let content_warning = hit
        .content_warning
        .as_deref()
        .map(str::trim)
        .filter(|warning| !warning.is_empty())
        .map(ToOwned::to_owned);
    if hide_nsfw && content_warning.is_some() {
        return None;
    }

    let mut video_urls = Vec::new();
    let mut seen_urls = HashSet::new();
    for raw in &hit.urls {
        let url = raw.trim();
        if url.is_empty() || !is_http_url(url) || is_youtube_url(url) {
            continue;
        }
        if seen_urls.insert(url.to_string()) {
            video_urls.push(url.to_string());
        }
    }
    let primary_url = video_urls.first()?.clone();
    let fallback_urls = video_urls[1..].to_vec();
    let is_hls = is_hls_media(&primary_url, None);
    let primary_variant = VideoVariant {
        url: primary_url,
        mime_type: None,
        dimensions: None,
        quality: None,
        fallback_urls,
        is_hls,
    };
    if !is_hls
        && !normalized_blossom_servers.is_empty()
        && let Some((sha256, ext)) = resolve_blossom_hash_and_ext(&primary_variant, None)
    {
        for candidate in crate::blossom::mirrors(normalized_blossom_servers, &sha256, Some(&ext)) {
            if seen_urls.insert(candidate.clone()) {
                video_urls.push(candidate);
            }
        }
    }

    let mut thumbnail_candidates = hit
        .thumbnail_variants
        .iter()
        .flat_map(|variant| {
            std::iter::once(variant.url.as_str())
                .chain(variant.fallback_urls.iter().map(String::as_str))
        })
        .chain(hit.images.iter().map(String::as_str))
        .map(str::trim)
        .filter(|url| !url.is_empty() && is_http_url(url))
        .fold(Vec::<String>::new(), |mut acc, url| {
            if !acc.iter().any(|seen| seen == url) {
                acc.push(url.to_owned());
            }
            acc
        })
        .into_iter();
    let thumbnail_url = thumbnail_candidates.next();
    let thumbnail_fallbacks: Vec<String> = thumbnail_candidates.collect();

    let title = {
        let trimmed = hit.title.trim();
        if trimmed.is_empty() {
            "Untitled video".to_string()
        } else {
            trimmed.to_string()
        }
    };
    let duration_secs = hit
        .duration
        .filter(|d| d.is_finite() && *d >= 0.0)
        .map(|d| d.floor() as u64)
        .unwrap_or(0);
    let identifier = hit
        .identifier
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);

    Some(VideoItem {
        id: id.to_string(),
        kind,
        identifier,
        title,
        description: String::new(),
        pubkey: hit.pubkey.trim().to_string(),
        author_profile: None,
        author_name: None,
        thumbnail_url,
        thumbnail_fallbacks,
        duration_secs,
        published_at: normalize_published_at(hit.published_at, hit.created_at),
        video_urls,
        variants: vec![primary_variant],
        text_tracks: Vec::new(),
        tags: Vec::new(),
        content_warning,
        alias_ids: Vec::new(),
    })
}

async fn fetch_search_items(
    endpoint: &str,
    params: &[(&str, String)],
    hide_nsfw: bool,
    blossom_servers: &[String],
) -> Result<Vec<VideoItem>> {
    let response = http_client()
        .get(endpoint)
        .query(params)
        .send()
        .await
        .context("failed to reach search service")?;
    let parsed: SearchResponse = parse_json_response(response).await?;

    let normalized_blossom_servers = normalize_blossom_servers(blossom_servers);
    let mut items = Vec::new();
    let mut seen_ids = HashSet::new();
    for hit in parsed.hits {
        if !seen_ids.insert(hit.event_id.clone()) {
            continue;
        }
        if let Some(item) = map_search_hit(hit, hide_nsfw, &normalized_blossom_servers) {
            items.push(item);
        }
    }

    populate_search_author_names(&mut items).await;
    Ok(items)
}

fn single_line_chars(text: &str, max_chars: usize) -> String {
    let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.chars().count() <= max_chars {
        compact
    } else {
        let mut out: String = compact.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

pub(super) fn map_search_hit(
    hit: SearchHit,
    hide_nsfw: bool,
    normalized_blossom_servers: &[String],
) -> Option<VideoItem> {
    if hit.event_id.trim().is_empty() {
        return None;
    }
    let kind = hit.kind;
    if !matches!(
        kind,
        KIND_ADDRESSABLE_VIDEO | KIND_REGULAR_VIDEO | KIND_ADDRESSABLE_SHORT | KIND_REGULAR_SHORT
    ) {
        return None;
    }

    let mut tags: Vec<String> = Vec::new();
    let mut seen_tags = HashSet::new();
    for raw in hit.tags {
        let tag = raw.trim().trim_start_matches('#').trim();
        if !tag.is_empty() && seen_tags.insert(tag.to_ascii_lowercase()) {
            tags.push(tag.to_string());
        }
    }
    let content_warning = hit
        .content_warning
        .as_deref()
        .map(str::trim)
        .filter(|warning| !warning.is_empty())
        .map(ToOwned::to_owned);
    if hide_nsfw {
        if content_warning.is_some() {
            return None;
        }
        let has_nsfw_tag = tags.iter().any(|tag| {
            let lower = tag.to_ascii_lowercase();
            NSFW_TAGS.contains(&lower.as_str())
        });
        if has_nsfw_tag {
            return None;
        }
    }

    let raw_video_url = hit
        .video_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())?;
    if !is_http_url(raw_video_url) || is_youtube_url(raw_video_url) {
        return None;
    }
    let video_url = raw_video_url.to_string();

    let thumbnail_url = hit
        .thumbnail
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty() && is_http_url(url))
        .map(ToOwned::to_owned);
    let thumbnail_fallbacks = Vec::new();
    let mime_type = hit
        .mime_type
        .as_deref()
        .map(|m| m.trim().to_ascii_lowercase())
        .filter(|m| !m.is_empty());
    let dimensions = hit
        .dimensions
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(ToOwned::to_owned);
    let quality = dimensions
        .as_deref()
        .and_then(parse_dim_height)
        .map(|height| format!("{height}p"));
    let is_hls = is_hls_media(&video_url, mime_type.as_deref());

    let primary_variant = VideoVariant {
        url: video_url.clone(),
        mime_type,
        dimensions,
        quality,
        fallback_urls: Vec::new(),
        is_hls,
    };
    let mut video_urls = vec![video_url];
    let mut seen_urls: HashSet<String> = video_urls.iter().cloned().collect();
    if !is_hls
        && !normalized_blossom_servers.is_empty()
        && let Some((sha256, ext)) = resolve_blossom_hash_and_ext(&primary_variant, None)
    {
        for candidate in crate::blossom::mirrors(normalized_blossom_servers, &sha256, Some(&ext)) {
            if seen_urls.insert(candidate.clone()) {
                video_urls.push(candidate);
            }
        }
    }

    let mut text_tracks = Vec::new();
    for track in hit.text_tracks {
        let url = track.url.trim();
        if is_http_url(url) {
            text_tracks.push((
                url.to_string(),
                track.lang.unwrap_or_default().trim().to_string(),
            ));
        }
    }

    let title = {
        let trimmed = hit.title.trim();
        if trimmed.is_empty() {
            "Untitled video".to_string()
        } else {
            trimmed.to_string()
        }
    };
    let duration_secs = hit
        .duration
        .filter(|d| d.is_finite() && *d >= 0.0)
        .map(|d| d.floor() as u64)
        .unwrap_or(0);

    let identifier = hit
        .identifier
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);

    Some(VideoItem {
        id: hit.event_id.trim().to_string(),
        kind,
        identifier,
        title,
        description: hit.content_preview.trim().to_string(),
        pubkey: hit.pubkey.trim().to_string(),
        author_profile: None,
        author_name: None,
        thumbnail_url,
        thumbnail_fallbacks,
        duration_secs,
        published_at: normalize_published_at(hit.published_at, hit.created_at),
        video_urls,
        variants: vec![primary_variant],
        text_tracks,
        tags,
        content_warning,
        alias_ids: Vec::new(),
    })
}

pub(super) fn http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}
