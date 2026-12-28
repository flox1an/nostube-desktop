//! Pure Nostr audio/music domain layer:
//! - `kind 36787` (Music Track: Wavlake, Amethyst, Nostria, Sunami, Ostrify, Wubl)
//! - `kind 31337` (Audio Track: Zapstr, NOVA, Blossom audio)
//! - `kind 34139` (Album / EP / Single releases distinguished from user playlists)
//! - SQLite catalog index ([`catalog_db`]) for fast local Artist/Album/Track navigation.

pub mod catalog_db;
pub mod local;
pub mod merge;
pub mod palette;
pub mod queue;
pub mod scanner;
pub mod search;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use anyhow::{Context, Result};
use nostr_sdk::prelude::{Event, Filter, Kind, PublicKey};
use serde::{Deserialize, Serialize};

use crate::blossom;
use crate::media_url::foreign_http_url;
use crate::nostr_feed::pool::ScopedClient;

/// Addressable music track event kind (Wavlake, Amethyst, Sunami, Nostria, Ostrify).
pub const KIND_MUSIC_TRACK: u16 = 36787;
/// Addressable audio track event kind (Zapstr, NOVA, Blossom audio).
pub const KIND_AUDIO_TRACK: u16 = 31337;
/// Addressable album/release (or playlist) collection event kind.
pub const KIND_MUSIC_COLLECTION: u16 = 34139;

/// Title of a track whose event has none.
pub(crate) const UNTITLED_TRACK: &str = "Untitled Track";

/// Dedicated music relay queried alongside the user's configured relays for audio discovery.
pub const AUDIO_DISCOVERY_RELAYS: &[&str] = &["wss://relay.wavlake.com"];

const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
const FETCH_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioTrack {
    pub id: String,
    pub kind: u16,
    pub identifier: Option<String>,
    pub pubkey: String,
    pub title: String,
    pub artist: String,
    /// Album artist (`ALBUMARTIST` / TPE2) when distinct from track artist (compilations, features).
    #[serde(default)]
    pub album_artist: Option<String>,
    pub album: Option<String>,
    /// Explicit `34139:<pubkey>:<d>` album event reference when present on the track.
    #[serde(default)]
    pub album_ref: Option<String>,
    /// Disc position inside a multi-disc album.
    #[serde(default)]
    pub disc_number: Option<u32>,
    /// Track position inside its album (`track_number` or `track` tag).
    #[serde(default)]
    pub track_number: Option<u32>,
    pub audio_urls: Vec<String>,
    pub cover_url: Option<String>,
    pub duration_secs: u64,
    pub format: Option<String>,
    pub released: Option<String>,
    pub tags: Vec<String>,
    pub preview_only: bool,
    pub description: String,
    pub published_at: u64,
    pub client: Option<String>,
}

impl AudioTrack {
    /// Whether this track comes from a local file on disk rather than a Nostr event.
    pub fn is_local(&self) -> bool {
        self.pubkey == local::LOCAL_PUBKEY
    }

    /// Whether this track only carries a preview excerpt (paywall / `?preview=true` URL).
    pub fn is_preview(&self) -> bool {
        self.preview_only
            || (!self.is_local() && self.audio_urls.first().is_some_and(|u| is_preview_url(u)))
    }

    /// Artist used to group tracks into albums (`album_artist` when present, else `artist`).
    pub fn effective_album_artist(&self) -> &str {
        self.album_artist
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(self.artist.as_str())
    }

    /// Canonical deduplication key matching NIP-33 replaceable coordinates when `d` is present.
    /// Local files keep their exact path casing so case-sensitive filesystems stay unambiguous.
    pub fn canonical_key(&self) -> String {
        if self.is_local() {
            return self.id.clone();
        }
        match self.identifier.as_deref().filter(|s| !s.is_empty()) {
            Some(d) => format!("{}:{}:{}", self.kind, self.pubkey.to_ascii_lowercase(), d),
            None => self.id.to_ascii_lowercase(),
        }
    }
}

/// An explicit album / EP / single release event (`kind 34139`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioAlbumEvent {
    pub event_id: String,
    pub pubkey: String,
    pub identifier: String,
    pub title: String,
    pub artist: String,
    pub cover_url: Option<String>,
    pub released: Option<String>,
    pub release_type: String,
    pub description: String,
    /// Ordered `36787:<pubkey>:<d>` / `31337:<pubkey>:<d>` track coordinates.
    pub track_refs: Vec<String>,
    pub published_at: u64,
}

impl AudioAlbumEvent {
    pub fn address(&self) -> String {
        format!(
            "{KIND_MUSIC_COLLECTION}:{}:{}",
            self.pubkey.to_ascii_lowercase(),
            self.identifier
        )
    }
}

/// Parses a duration tag value into whole seconds.
/// Real-world `kind 31337` publishers occasionally encode milliseconds (e.g. `"171912"` for 171s),
/// while `kind 36787` uses seconds (`"202"`). Values above 10 hours are treated as milliseconds.
pub fn parse_audio_duration_secs(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(val) = trimmed.parse::<f64>()
        && val.is_finite()
        && val > 0.0
    {
        let secs = if val > 36_000.0 {
            (val / 1000.0).round() as u64
        } else {
            val.round() as u64
        };
        return (secs > 0).then_some(secs);
    }
    None
}

fn first_tag_value(event: &Event, name: &str) -> Option<String> {
    event.tags.iter().find_map(|tag| {
        let slice = tag.as_slice();
        (slice.first().map(String::as_str) == Some(name))
            .then(|| slice.get(1).map(|s| s.trim()).filter(|s| !s.is_empty()))
            .flatten()
            .map(str::to_owned)
    })
}

fn parse_imeta_audio(entries: &[String]) -> (Option<String>, Option<String>, Option<String>) {
    let mut url = None;
    let mut image = None;
    let mut sha256 = None;
    for entry in entries {
        let Some((k, v)) = entry.split_once(' ') else {
            continue;
        };
        let v = v.trim();
        if v.is_empty() {
            continue;
        }
        match k {
            "url" if url.is_none() => url = foreign_http_url(v),
            "image" if image.is_none() => image = foreign_http_url(v),
            "x" if sha256.is_none() && blossom::is_sha256_hex(v) => {
                sha256 = Some(v.to_ascii_lowercase());
            }
            _ => {}
        }
    }
    (url, image, sha256)
}

fn is_preview_url(url: &str) -> bool {
    url.split('#')
        .next()
        .and_then(|base| base.split_once('?').map(|(_, q)| q))
        .is_some_and(|query| {
            query.split('&').any(|pair| {
                let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                k.eq_ignore_ascii_case("preview")
                    && matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "")
            })
        })
}

fn is_probably_audio_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let without_query = lower.split(['?', '#']).next().unwrap_or(&lower);
    !matches!(
        without_query.rsplit('.').next(),
        Some("jpg" | "jpeg" | "png" | "webp" | "gif" | "svg")
    )
}

/// Parses a `kind 36787` or `kind 31337` Nostr event into an [`AudioTrack`].
pub fn parse_audio_event(event: &Event, blossom_servers: &[String]) -> Option<AudioTrack> {
    let kind = event.kind.as_u16();
    if kind != KIND_MUSIC_TRACK && kind != KIND_AUDIO_TRACK {
        return None;
    }

    let mut seen_urls = HashSet::new();
    let mut audio_urls = Vec::new();
    let mut cover_url: Option<String> = None;
    let mut album_ref: Option<String> = None;
    let mut hashes: Vec<(String, Option<String>)> = Vec::new();
    let mut tags = Vec::new();
    let mut seen_tags = HashSet::new();

    // Prefer direct `url` / `media` first (for paywalled Wavlake tracks `url` carries the playable
    // `?preview=true` stream while `audio` is the gated endpoint).
    for tag in event.tags.iter() {
        let slice = tag.as_slice();
        let Some(name) = slice.first().map(String::as_str) else {
            continue;
        };
        match name {
            "url" | "media" => {
                if let Some(v) = slice.get(1)
                    && let Some(clean) = foreign_http_url(v)
                    && is_probably_audio_url(&clean)
                    && seen_urls.insert(clean.clone())
                {
                    audio_urls.push(clean);
                }
            }
            "image" | "cover" if cover_url.is_none() => {
                if let Some(v) = slice.get(1) {
                    cover_url = foreign_http_url(v);
                }
            }
            "a" if album_ref.is_none() => {
                if let Some(v) = slice.get(1).map(|s| s.trim())
                    && v.starts_with("34139:")
                {
                    let mut parts = v.splitn(3, ':');
                    if let (Some(k), Some(pk), Some(d)) = (parts.next(), parts.next(), parts.next())
                        && !pk.is_empty()
                        && !d.is_empty()
                    {
                        album_ref = Some(format!("{k}:{}:{d}", pk.to_ascii_lowercase()));
                    }
                }
            }
            "imeta" => {
                let (u, img, x) = parse_imeta_audio(&slice[1..]);
                if let Some(u) = u {
                    if let Some(hash) = x {
                        let ext =
                            blossom::parse(&u, blossom::Purpose::VideoHint).and_then(|b| b.ext);
                        hashes.push((hash, ext));
                    }
                    if is_probably_audio_url(&u) && seen_urls.insert(u.clone()) {
                        audio_urls.push(u);
                    }
                }
                if cover_url.is_none() {
                    cover_url = img;
                }
            }
            "t" => {
                if let Some(raw) = slice.get(1) {
                    let clean = raw.trim();
                    if !clean.is_empty()
                        && !clean.eq_ignore_ascii_case("music")
                        && seen_tags.insert(clean.to_ascii_lowercase())
                    {
                        tags.push(clean.to_owned());
                    }
                }
            }
            _ => {}
        }
    }

    // Secondary pass: `audio` tag (used by Wavlake alongside `url`).
    for tag in event.tags.iter() {
        let slice = tag.as_slice();
        if slice.first().map(String::as_str) == Some("audio")
            && let Some(v) = slice.get(1)
            && let Some(clean) = foreign_http_url(v)
            && is_probably_audio_url(&clean)
            && seen_urls.insert(clean.clone())
        {
            audio_urls.push(clean);
        }
    }

    // Expand Blossom mirrors for any hash-addressed audio URL.
    let norm_servers = blossom::normalize_blossom_servers(blossom_servers);
    if !norm_servers.is_empty() {
        let existing_urls = audio_urls.clone();
        for existing in &existing_urls {
            if let Some(blob) = blossom::parse(existing, blossom::Purpose::VideoHint) {
                hashes.push((blob.hash, blob.ext));
            }
        }
        for (hash, ext) in hashes {
            for mirror in blossom::mirrors(&norm_servers, &hash, ext.as_deref()) {
                if let Some(clean) = foreign_http_url(&mirror)
                    && is_probably_audio_url(&clean)
                    && seen_urls.insert(clean.clone())
                {
                    audio_urls.push(clean);
                }
            }
        }
    }

    if audio_urls.is_empty() {
        return None;
    }

    let pubkey = event.pubkey.to_hex();
    let identifier = first_tag_value(event, "d");
    let title = first_tag_value(event, "title")
        .or_else(|| first_tag_value(event, "subject"))
        .unwrap_or_else(|| UNTITLED_TRACK.to_owned());
    let artist = first_tag_value(event, "artist").unwrap_or_else(|| crate::short_pubkey(&pubkey));
    let album = first_tag_value(event, "album");
    let track_number = first_tag_value(event, "track_number")
        .or_else(|| first_tag_value(event, "track"))
        .and_then(|s| {
            s.split('/')
                .next()
                .and_then(|n| n.trim().parse::<u32>().ok())
        })
        .filter(|&n| n > 0);
    let duration_secs = first_tag_value(event, "duration")
        .and_then(|raw| parse_audio_duration_secs(&raw))
        .unwrap_or(0);
    let format = first_tag_value(event, "format")
        .map(|f| f.strip_prefix("audio/").unwrap_or(&f).to_ascii_uppercase());
    let released = first_tag_value(event, "released");
    let preview_only = first_tag_value(event, "access_mode")
        .is_some_and(|m| m.eq_ignore_ascii_case("paywall") || m.eq_ignore_ascii_case("preview"))
        || audio_urls.first().is_some_and(|u| is_preview_url(u));
    let description =
        first_tag_value(event, "summary").unwrap_or_else(|| event.content.trim().to_owned());
    let client = first_tag_value(event, "client");

    Some(AudioTrack {
        id: event.id.to_hex(),
        kind,
        identifier,
        pubkey,
        title,
        artist,
        album_artist: None,
        album,
        album_ref,
        disc_number: None,
        track_number,
        audio_urls,
        cover_url,
        duration_secs,
        format,
        released,
        tags,
        preview_only,
        description,
        published_at: event.created_at.as_secs(),
        client,
    })
}

/// Parses a `kind 34139` event **if it represents an Album / EP / Single release**
/// (Wavlake `t=album` / `release_type`, Nostria & Sunami `role=release` / `type=album|ep|single`,
/// Wubl `t=album`), filtering out general user playlists.
pub fn parse_album_event(event: &Event) -> Option<AudioAlbumEvent> {
    if event.kind.as_u16() != KIND_MUSIC_COLLECTION {
        return None;
    }
    let identifier = first_tag_value(event, "d")?;
    let title = first_tag_value(event, "title")?;

    let mut has_album_tag = false;
    let mut has_release_role = false;
    let mut release_type: Option<String> = None;
    let mut cover_url: Option<String> = None;
    let mut track_refs = Vec::new();
    let mut seen_refs = HashSet::new();

    for tag in event.tags.iter() {
        let slice = tag.as_slice();
        let Some(name) = slice.first().map(String::as_str) else {
            continue;
        };
        let val = slice.get(1).map(|s| s.trim()).unwrap_or("");
        match name {
            "t" if val.eq_ignore_ascii_case("album") => has_album_tag = true,
            "role" if val.eq_ignore_ascii_case("release") => has_release_role = true,
            "release_type" | "type" => {
                let lower = val.to_ascii_lowercase();
                if matches!(lower.as_str(), "album" | "ep" | "single") {
                    release_type = Some(lower);
                }
            }
            "image" | "cover" if cover_url.is_none() => {
                cover_url = foreign_http_url(val);
            }
            "a" if val.starts_with("36787:") || val.starts_with("31337:") => {
                let mut parts = val.splitn(3, ':');
                if let (Some(k), Some(pk), Some(d)) = (parts.next(), parts.next(), parts.next())
                    && !pk.is_empty()
                    && !d.is_empty()
                {
                    let norm = format!("{k}:{}:{d}", pk.to_ascii_lowercase());
                    if seen_refs.insert(norm.clone()) {
                        track_refs.push(norm);
                    }
                }
            }
            _ => {}
        }
    }

    if !has_album_tag && !has_release_role && release_type.is_none() {
        return None;
    }

    let pubkey = event.pubkey.to_hex();
    let artist = first_tag_value(event, "artist").unwrap_or_else(|| crate::short_pubkey(&pubkey));
    let released = first_tag_value(event, "released");
    let description =
        first_tag_value(event, "description").unwrap_or_else(|| event.content.trim().to_owned());

    Some(AudioAlbumEvent {
        event_id: event.id.to_hex(),
        pubkey,
        identifier,
        title,
        artist,
        cover_url,
        released,
        release_type: release_type.unwrap_or_else(|| "album".to_owned()),
        description,
        track_refs,
        published_at: event.created_at.as_secs(),
    })
}

/// Deduplicates addressable tracks by `(kind, pubkey, d)` keeping the newest `published_at`,
/// then returns them newest-first.
pub fn dedupe_and_sort_tracks(tracks: Vec<AudioTrack>) -> Vec<AudioTrack> {
    let mut by_key: HashMap<String, AudioTrack> = HashMap::new();
    for track in tracks {
        let key = track.canonical_key();
        match by_key.get(&key) {
            Some(existing) if existing.published_at >= track.published_at => {}
            _ => {
                by_key.insert(key, track);
            }
        }
    }
    let mut out: Vec<AudioTrack> = by_key.into_values().collect();
    out.sort_by(|a, b| {
        b.published_at
            .cmp(&a.published_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    out
}

/// Fetches recent `kind 36787`, `kind 31337`, and `kind 34139` audio events (globally or for
/// one author) from `relays` plus [`AUDIO_DISCOVERY_RELAYS`].
pub async fn fetch_audio_bundle(
    relays: &[String],
    author: Option<&str>,
    blossom_servers: &[String],
    limit: usize,
) -> Result<(Vec<AudioTrack>, Vec<AudioAlbumEvent>)> {
    let client = ScopedClient::new();
    let mut seen = HashSet::new();
    let mut added = 0usize;

    for raw in relays
        .iter()
        .map(String::as_str)
        .chain(AUDIO_DISCOVERY_RELAYS.iter().copied())
    {
        let Some(url) = crate::community::outbox::normalize_relay_url(raw, false) else {
            continue;
        };
        if seen.insert(url.clone()) && client.add_relay(&url).await.is_ok() {
            added += 1;
        }
    }
    if added == 0 {
        anyhow::bail!("no audio relays available");
    }

    client.connect_and_wait(CONNECT_TIMEOUT).await;
    if !client.any_connected().await {
        anyhow::bail!("could not connect to any relay for audio feed");
    }

    let mut tracks_filter = Filter::new()
        .kinds([
            Kind::from_u16(KIND_MUSIC_TRACK),
            Kind::from_u16(KIND_AUDIO_TRACK),
        ])
        .limit(limit.clamp(1, 300));
    let mut albums_filter = Filter::new()
        .kind(Kind::from_u16(KIND_MUSIC_COLLECTION))
        .limit(limit.clamp(1, 200));

    if let Some(pk_hex) = author
        && let Ok(pk) = PublicKey::from_hex(pk_hex.trim())
    {
        tracks_filter = tracks_filter.author(pk);
        albums_filter = albums_filter.author(pk);
    }

    let events = client
        .fetch_events(vec![tracks_filter, albums_filter])
        .timeout(FETCH_TIMEOUT)
        .await
        .context("failed to fetch audio events")?;

    crate::local_relay::ingest(&events).await;

    let mut tracks = Vec::new();
    let mut albums = Vec::new();
    for ev in events {
        match ev.kind.as_u16() {
            KIND_MUSIC_TRACK | KIND_AUDIO_TRACK => {
                if let Some(track) = parse_audio_event(&ev, blossom_servers)
                    && !track.is_preview()
                {
                    tracks.push(track);
                }
            }
            KIND_MUSIC_COLLECTION => {
                if let Some(album) = parse_album_event(&ev) {
                    albums.push(album);
                }
            }
            _ => {}
        }
    }
    Ok((dedupe_and_sort_tracks(tracks), albums))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Tag, Timestamp};

    fn signed(keys: &Keys, kind: u16, created_at: u64, tags: Vec<Tag>, content: &str) -> Event {
        EventBuilder::new(Kind::from_u16(kind), content)
            .tags(tags)
            .custom_created_at(Timestamp::from(created_at))
            .finalize(keys)
            .unwrap()
    }

    #[test]
    fn parses_wavlake_36787_track_with_album_ref_track_number_and_preview() {
        let keys = Keys::generate();
        let pk = keys.public_key().to_hex();
        let ev = signed(
            &keys,
            KIND_MUSIC_TRACK,
            1_798_134_944,
            vec![
                Tag::parse(["d", "track-1"]).unwrap(),
                Tag::parse(["title", "Hear Me For Free"]).unwrap(),
                Tag::parse(["artist", "Limbeck"]).unwrap(),
                Tag::parse(["album", "Kooks"]).unwrap(),
                Tag::parse(["a", &format!("34139:{pk}:album-uuid")]).unwrap(),
                Tag::parse(["track_number", "3/10"]).unwrap(),
                Tag::parse(["duration", "180"]).unwrap(),
                Tag::parse(["access_mode", "paywall"]).unwrap(),
                Tag::parse(["image", "https://cdn.example/cover.jpg"]).unwrap(),
                Tag::parse(["url", "https://stream.wavlake.com/v1/audio/1?preview=true"]).unwrap(),
                Tag::parse([
                    "audio",
                    "https://stream.wavlake.com/v1/audio/1",
                    "audio/mpeg",
                ])
                .unwrap(),
                Tag::parse(["format", "mp3"]).unwrap(),
                Tag::parse(["t", "music"]).unwrap(),
                Tag::parse(["t", "indie rock"]).unwrap(),
                Tag::parse(["released", "2026-04-03"]).unwrap(),
                Tag::parse(["client", "wavlake"]).unwrap(),
            ],
            "",
        );
        let track = parse_audio_event(&ev, &[]).expect("parsed 36787");
        assert_eq!(track.title, "Hear Me For Free");
        assert_eq!(track.artist, "Limbeck");
        assert_eq!(track.album.as_deref(), Some("Kooks"));
        assert_eq!(
            track.album_ref.as_deref(),
            Some(format!("34139:{pk}:album-uuid").as_str())
        );
        assert_eq!(track.track_number, Some(3));
        assert_eq!(track.duration_secs, 180);
        assert!(track.preview_only);
        assert_eq!(track.tags, vec!["indie rock"]);
        assert_eq!(track.format.as_deref(), Some("MP3"));
    }

    #[test]
    fn parses_31337_track_with_millisecond_duration_cover_and_blossom_mirrors() {
        let keys = Keys::generate();
        let hash = "ab".repeat(32);
        let ev = signed(
            &keys,
            KIND_AUDIO_TRACK,
            1_798_239_850,
            vec![
                Tag::parse(["d", "nova-136"]).unwrap(),
                Tag::parse(["title", "Polheim"]).unwrap(),
                Tag::parse(["artist", "NOVA"]).unwrap(),
                Tag::parse(["media", &format!("https://a.example/{hash}.mp3")]).unwrap(),
                Tag::parse(["cover", "https://a.example/cover.jpg"]).unwrap(),
                Tag::parse(["duration", "171912"]).unwrap(),
                Tag::parse(["summary", "A slow folk waltz."]).unwrap(),
            ],
            "body text",
        );
        let track = parse_audio_event(&ev, &["https://blossom.primal.net".to_owned()])
            .expect("parsed 31337");
        assert_eq!(track.duration_secs, 172);
        assert_eq!(
            track.cover_url.as_deref(),
            Some("https://a.example/cover.jpg")
        );
        assert_eq!(track.description, "A slow folk waltz.");
        assert_eq!(track.audio_urls.len(), 2);
        assert!(track.audio_urls[1].starts_with("https://blossom.primal.net/"));
    }

    #[test]
    fn parses_34139_album_and_ignores_plain_user_playlist() {
        let keys = Keys::generate();
        let pk = keys.public_key().to_hex();
        let album_ev = signed(
            &keys,
            KIND_MUSIC_COLLECTION,
            1_798_097_725,
            vec![
                Tag::parse(["d", "ep-1"]).unwrap(),
                Tag::parse(["title", "I'm Sorry EP"]).unwrap(),
                Tag::parse(["artist", "Sam Means"]).unwrap(),
                Tag::parse(["t", "album"]).unwrap(),
                Tag::parse(["release_type", "ep"]).unwrap(),
                Tag::parse(["released", "2022-10-05"]).unwrap(),
                Tag::parse(["image", "https://cdn.example/ep.jpg"]).unwrap(),
                Tag::parse(["a", &format!("36787:{pk}:t1")]).unwrap(),
                Tag::parse(["a", &format!("36787:{pk}:t2")]).unwrap(),
            ],
            "",
        );
        let album = parse_album_event(&album_ev).expect("album parsed");
        assert_eq!(album.title, "I'm Sorry EP");
        assert_eq!(album.release_type, "ep");
        assert_eq!(album.track_refs.len(), 2);

        let playlist_ev = signed(
            &keys,
            KIND_MUSIC_COLLECTION,
            1_798_097_800,
            vec![
                Tag::parse(["d", "mix-1"]).unwrap(),
                Tag::parse(["title", "My Jams"]).unwrap(),
                Tag::parse(["t", "playlist"]).unwrap(),
                Tag::parse(["a", &format!("36787:{pk}:t1")]).unwrap(),
            ],
            "",
        );
        assert!(parse_album_event(&playlist_ev).is_none());
    }
}
