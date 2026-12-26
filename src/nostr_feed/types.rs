use serde::{Deserialize, Serialize};

use super::url_media::short_pubkey;
use crate::video_ref::VideoRef;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VideoVariant {
    pub url: String,
    pub mime_type: Option<String>,
    pub dimensions: Option<String>,
    pub quality: Option<String>,
    pub fallback_urls: Vec<String>,
    pub is_hls: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VideoItem {
    pub id: String,
    pub kind: u16,
    pub identifier: Option<String>,
    pub title: String,
    pub description: String,
    pub pubkey: String,
    pub author_name: Option<String>,
    #[serde(skip)]
    pub author_profile: Option<std::sync::Arc<AuthorProfile>>,
    pub thumbnail_url: Option<String>,
    /// Further thumbnail candidates (extra imeta `image`s, `thumb`), tried in order after
    /// `thumbnail_url` fails. http(s) only.
    #[serde(default)]
    pub thumbnail_fallbacks: Vec<String>,
    pub duration_secs: u64,
    pub published_at: u64,
    pub video_urls: Vec<String>,
    pub variants: Vec<VideoVariant>,
    /// Subtitles as `(url, language tag)`; the tag is empty when unknown.
    pub text_tracks: Vec<(String, String)>,
    pub tags: Vec<String>,
    pub content_warning: Option<String>,
    #[serde(default)]
    pub alias_ids: Vec<String>,
}

impl VideoItem {
    pub fn video_ref(&self) -> VideoRef {
        VideoRef::new(
            self.id.clone(),
            self.pubkey.clone(),
            self.kind,
            self.identifier.clone(),
        )
        .with_aliases(self.alias_ids.clone())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SearchType {
    #[default]
    All,
    Videos,
    Shorts,
    Audio,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SearchDuration {
    #[default]
    Any,
    Short,
    Medium,
    Long,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SearchDate {
    #[default]
    Any,
    Today,
    Week,
    Month,
    Year,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SearchSort {
    #[default]
    Relevance,
    Newest,
    Oldest,
    Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchFeature {
    Captions,
    Hd,
    Nostr,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct SearchOptions {
    pub search_type: SearchType,
    pub duration: SearchDuration,
    pub date: SearchDate,
    pub sort: SearchSort,
    pub features: Vec<SearchFeature>,
}

#[derive(Clone, Debug, Default)]
pub struct SearchSafety {
    pub nsfw_filter: String,
    pub preset_pubkey: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct SearchResponse {
    #[serde(default)]
    pub(super) hits: Vec<SearchHit>,
}

#[derive(Debug, Deserialize)]
pub(super) struct SearchHit {
    #[serde(default)]
    pub(super) event_id: String,
    #[serde(default)]
    pub(super) identifier: Option<String>,
    #[serde(default)]
    pub(super) title: String,
    #[serde(default)]
    pub(super) content_preview: String,
    #[serde(default)]
    pub(super) pubkey: String,
    #[serde(default)]
    pub(super) kind: u16,
    #[serde(default)]
    pub(super) created_at: u64,
    #[serde(default)]
    pub(super) published_at: Option<u64>,
    #[serde(default)]
    pub(super) duration: Option<f64>,
    #[serde(default)]
    pub(super) thumbnail: Option<String>,
    #[serde(default, rename = "videoUrl")]
    pub(super) video_url: Option<String>,
    #[serde(default)]
    pub(super) tags: Vec<String>,
    #[serde(default, rename = "mimeType")]
    pub(super) mime_type: Option<String>,
    #[serde(default)]
    pub(super) dimensions: Option<String>,
    #[serde(default, rename = "textTracks")]
    pub(super) text_tracks: Vec<SearchTextTrack>,
    #[serde(default, rename = "contentWarning")]
    pub(super) content_warning: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct SearchTextTrack {
    #[serde(default)]
    pub(super) url: String,
    #[serde(default)]
    pub(super) lang: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct RelatedResponse {
    #[serde(default)]
    pub(super) hits: Vec<RelatedHit>,
}

#[derive(Debug, Deserialize)]
pub(super) struct RelatedHit {
    #[serde(default)]
    pub(super) id: String,
    #[serde(default)]
    pub(super) identifier: Option<String>,
    #[serde(default)]
    pub(super) kind: u16,
    #[serde(default)]
    pub(super) pubkey: String,
    #[serde(default)]
    pub(super) title: String,
    #[serde(default)]
    pub(super) urls: Vec<String>,
    #[serde(default)]
    pub(super) images: Vec<String>,
    #[serde(default, rename = "thumbnailVariants")]
    pub(super) thumbnail_variants: Vec<RelatedThumbnailVariant>,
    #[serde(default)]
    pub(super) duration: Option<f64>,
    #[serde(default)]
    pub(super) created_at: u64,
    #[serde(default)]
    pub(super) published_at: Option<u64>,
    #[serde(default, rename = "contentWarning")]
    pub(super) content_warning: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct RelatedThumbnailVariant {
    #[serde(default)]
    pub(super) url: String,
    #[serde(default, rename = "fallbackUrls")]
    pub(super) fallback_urls: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct VideoPage {
    pub videos: Vec<VideoItem>,
    pub oldest_created_at: Option<u64>,
    pub exhausted: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuthorProfile {
    pub pubkey: String,
    pub npub: String,
    pub display_name: Option<String>,
    pub name: Option<String>,
    pub picture: Option<String>,
    pub banner: Option<String>,
    pub about: Option<String>,
    pub nip05: Option<String>,
    /// Lightning address.
    pub lud16: Option<String>,
    /// Read from a profile event, not only put together from search results.
    pub from_event: bool,
}

impl AuthorProfile {
    pub fn best_name(&self) -> String {
        for candidate in [&self.display_name, &self.name] {
            if let Some(value) = candidate.as_deref() {
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_string();
                }
            }
        }
        short_pubkey(&self.pubkey)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaylistRef {
    pub kind: Option<u16>,
    pub pubkey: Option<String>,
    pub identifier: Option<String>,
    pub event_id: Option<String>,
}

impl PlaylistRef {
    pub fn from_event_id(id: &str) -> Self {
        Self {
            kind: None,
            pubkey: None,
            identifier: None,
            event_id: Some(id.to_string()),
        }
    }

    /// Reads `kind:pubkey:identifier`.
    pub fn from_address(address: &str) -> Option<Self> {
        let mut parts = address.splitn(3, ':');
        let kind = parts.next()?.trim().parse().ok()?;
        let pubkey = parts.next()?.trim();
        let identifier = parts.next()?.trim();
        (!pubkey.is_empty() && !identifier.is_empty()).then(|| Self {
            kind: Some(kind),
            pubkey: Some(pubkey.to_string()),
            identifier: Some(identifier.to_string()),
            event_id: None,
        })
    }
}

#[derive(Clone, Debug)]
pub struct AuthorPlaylist {
    pub id: String,
    pub identifier: String,
    pub title: String,
    pub description: String,
    pub image: Option<String>,
    #[allow(dead_code)]
    pub pubkey: String,
    pub created_at: u64,
    pub item_refs: Vec<PlaylistRef>,
}

#[derive(Clone, Debug)]
pub struct AuthorCatalog {
    pub profile: AuthorProfile,
    pub videos: Vec<VideoItem>,
    pub shorts: Vec<VideoItem>,
    pub audio: Vec<crate::audio::AudioTrack>,
    pub playlists: Vec<AuthorPlaylist>,
    pub relays_used: Vec<String>,
}

pub(super) struct ParsedVariant {
    pub(super) variant: VideoVariant,
    pub(super) height: Option<u32>,
    pub(super) duration: Option<f64>,
    pub(super) sha256: Option<String>,
}
