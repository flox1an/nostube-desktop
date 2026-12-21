use std::sync::{OnceLock, RwLock};
use std::time::Duration;

mod author;
mod event_parser;
mod search;
mod types;
mod url_media;

pub const DEFAULT_RELAYS: &[&str] = &[
    "wss://relay.nostu.be",
    "wss://relay.divine.video",
    "wss://relay.primal.net",
    "wss://nos.lol",
    "wss://offchain.pub",
    "wss://nostr.wine",
];

pub const SEARCH_SERVICE_URL: &str = "https://search.nostu.be";
pub const IMGPROXY_BASE_URL: &str = "https://imgproxy.nostu.be";

fn search_service_slot() -> &'static RwLock<String> {
    static SLOT: OnceLock<RwLock<String>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(SEARCH_SERVICE_URL.to_string()))
}

fn image_proxy_slot() -> &'static RwLock<String> {
    static SLOT: OnceLock<RwLock<String>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(IMGPROXY_BASE_URL.to_string()))
}

/// Normalizes a user-configured HTTP(S) base URL (trims whitespace and trailing slashes).
/// Returns `default` if empty or invalid.
pub fn normalize_service_url(raw: &str, default: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return default.to_string();
    }
    if let Ok(parsed) = url::Url::parse(trimmed)
        && matches!(parsed.scheme(), "http" | "https")
        && parsed.has_host()
    {
        return trimmed.to_string();
    }
    default.to_string()
}

pub fn search_service_url() -> String {
    search_service_slot()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

pub fn image_proxy_url() -> String {
    image_proxy_slot()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

pub fn set_search_service_url(raw: &str) {
    let normalized = normalize_service_url(raw, SEARCH_SERVICE_URL);
    *search_service_slot()
        .write()
        .unwrap_or_else(|e| e.into_inner()) = normalized;
}

pub fn set_image_proxy_url(raw: &str) {
    let normalized = normalize_service_url(raw, IMGPROXY_BASE_URL);
    *image_proxy_slot()
        .write()
        .unwrap_or_else(|e| e.into_inner()) = normalized;
}

pub(super) const METADATA_RELAY: &str = "wss://purplepag.es";
pub(super) const SEARCH_AUTHOR_METADATA_TIMEOUT: Duration = Duration::from_millis(1500);
pub(super) const KIND_PLAYLIST: u16 = 30005;
pub(super) const KIND_RELAY_LIST: u16 = 10002;

#[allow(dead_code)]
pub(super) const THUMB_MAX_WIDTH: u32 = 480;
#[allow(dead_code)]
pub(super) const THUMB_MAX_HEIGHT: u32 = 270;

pub(super) const VIDEO_EXTENSIONS: &[&str] = &[".mp4", ".m4v", ".webm", ".mov", ".m3u8", ".mpd"];
pub(super) const NSFW_TAGS: &[&str] = &["nsfw", "porn", "adult", "18+", "xxx", "hentai"];
/// Adult platforms whose imports carry no NIP-36 content-warning; mirrors
/// `nsfw-platform-detection.ts` in nostube web. Matched against `d` prefixes and `client`.
pub(super) const NSFW_PLATFORMS: &[&str] = &["xhamster", "porntubeai", "pmvhaven"];

pub(crate) use self::author::latest_profiles;
pub use self::author::{
    cached_catalog, fetch_author_catalog, fetch_playlist_videos, fetch_profile_brief,
    fetch_profiles, fetch_video_by_nip19,
};
pub use self::event_parser::parse_video_event_public;
pub(crate) use self::search::video_page;
pub use self::search::{
    fetch_related_videos, fetch_shorts_page, fetch_tag_videos, fetch_videos_page, search_videos,
};
pub use self::types::{
    AuthorCatalog, AuthorPlaylist, AuthorProfile, SearchDate, SearchDuration, SearchFeature,
    SearchOptions, SearchSafety, SearchSort, SearchType, VideoItem, VideoPage, VideoVariant,
};
pub(crate) use self::url_media::{ImageKind, ImageRequest};
pub use self::url_media::{
    extract_author_from_nip19, fetch_image_bgra, format_duration, video_thumbnail_key,
};
#[cfg(test)]
use self::url_media::{image_candidates, video_frame_thumbnail_url};

#[cfg(test)]
use self::author::{
    apply_metadata_to_profile, extract_metadata_name, extract_outbox_relays, pick_latest_metadata,
    profile_from_metadata_event,
};
#[cfg(test)]
use self::event_parser::{
    insert_deduped_video, parse_playlist_event, parse_video_event, prefer_candidate,
    sorted_videos_from_dedup,
};
#[cfg(test)]
use self::search::{map_related_hit, map_search_hit, search_query_params};
#[cfg(test)]
use self::types::{RelatedResponse, SearchResponse};
#[cfg(test)]
use self::url_media::{
    decode_image_bgra, ext_from_mime_type, extract_blossom_hash_and_ext, extract_nip19_token,
    is_http_url, is_playable_media, is_youtube_url, normalize_archive_org_url,
    normalize_blossom_servers, normalize_published_at, page_cursor, parse_dim_height,
    parse_duration_secs, parse_published_at, resolve_blossom_hash_and_ext, strip_urls,
};
#[cfg(test)]
use crate::video_ref::{
    KIND_ADDRESSABLE_SHORT, KIND_ADDRESSABLE_VIDEO, KIND_REGULAR_SHORT, KIND_REGULAR_VIDEO,
};
#[cfg(test)]
use nostr_sdk::prelude::{Event, Kind, Timestamp};
#[cfg(test)]
use std::collections::{HashMap, HashSet};

#[cfg(test)]
#[path = "../nostr_feed_tests.rs"]
mod tests;
