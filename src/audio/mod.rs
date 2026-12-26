//! Pure Nostr audio/music domain layer (`kind 36787` music tracks & `kind 31337` audio tracks).
//!
//! Keeps event parsing, duration normalization, Blossom mirror expansion, deduplication, and
//! relay fetching independent of GPUI so every rule is fast to unit-test.

pub mod palette;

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
    pub album: Option<String>,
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
    /// Canonical deduplication key matching NIP-33 replaceable coordinates when `d` is present.
    pub fn canonical_key(&self) -> String {
        match self.identifier.as_deref().filter(|s| !s.is_empty()) {
            Some(d) => format!("{}:{}:{}", self.kind, self.pubkey.to_ascii_lowercase(), d),
            None => self.id.to_ascii_lowercase(),
        }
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
    let mut push_audio_url = |raw: &str| {
        if let Some(clean) = foreign_http_url(raw)
            && is_probably_audio_url(&clean)
            && seen_urls.insert(clean.clone())
        {
            audio_urls.push(clean);
        }
    };

    let mut cover_url: Option<String> = None;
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
                if let Some(v) = slice.get(1) {
                    push_audio_url(v);
                }
            }
            "image" | "cover" if cover_url.is_none() => {
                if let Some(v) = slice.get(1) {
                    cover_url = foreign_http_url(v);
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
                    push_audio_url(&u);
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
        {
            push_audio_url(v);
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
        .unwrap_or_else(|| "Untitled Track".to_owned());
    let artist = first_tag_value(event, "artist").unwrap_or_else(|| crate::short_pubkey(&pubkey));
    let album = first_tag_value(event, "album");
    let duration_secs = first_tag_value(event, "duration")
        .and_then(|raw| parse_audio_duration_secs(&raw))
        .unwrap_or(0);
    let format = first_tag_value(event, "format")
        .map(|f| f.strip_prefix("audio/").unwrap_or(&f).to_ascii_uppercase());
    let released = first_tag_value(event, "released");
    let preview_only =
        first_tag_value(event, "access_mode").is_some_and(|m| m.eq_ignore_ascii_case("paywall"));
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
        album,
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

/// Fetches recent `kind 36787` and `kind 31337` audio tracks from `relays` plus the dedicated
/// audio discovery relays.
pub async fn fetch_audio_feed(
    relays: &[String],
    blossom_servers: &[String],
    limit: usize,
) -> Result<Vec<AudioTrack>> {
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

    let filter = Filter::new()
        .kinds([
            Kind::from_u16(KIND_MUSIC_TRACK),
            Kind::from_u16(KIND_AUDIO_TRACK),
        ])
        .limit(limit.clamp(1, 200));

    let events = client
        .fetch_events(filter)
        .timeout(FETCH_TIMEOUT)
        .await
        .context("failed to fetch audio tracks")?;

    crate::local_relay::ingest(&events).await;

    let parsed: Vec<AudioTrack> = events
        .into_iter()
        .filter_map(|ev| parse_audio_event(&ev, blossom_servers))
        .collect();
    Ok(dedupe_and_sort_tracks(parsed))
}

/// Fetches `kind 36787` and `kind 31337` tracks for a single author.
#[allow(dead_code)]
pub async fn fetch_author_audio(
    relays: &[String],
    pubkey_hex: &str,
    blossom_servers: &[String],
) -> Result<Vec<AudioTrack>> {
    let pk = PublicKey::from_hex(pubkey_hex.trim())?;
    let client = ScopedClient::new();
    let mut seen = HashSet::new();
    for raw in relays
        .iter()
        .map(String::as_str)
        .chain(AUDIO_DISCOVERY_RELAYS.iter().copied())
    {
        let Some(url) = crate::community::outbox::normalize_relay_url(raw, false) else {
            continue;
        };
        if seen.insert(url.clone()) {
            let _ = client.add_relay(&url).await;
        }
    }
    client.connect_and_wait(CONNECT_TIMEOUT).await;
    let filter = Filter::new()
        .kinds([
            Kind::from_u16(KIND_MUSIC_TRACK),
            Kind::from_u16(KIND_AUDIO_TRACK),
        ])
        .author(pk)
        .limit(100);
    let events = client
        .fetch_events(filter)
        .timeout(FETCH_TIMEOUT)
        .await
        .context("failed to fetch author audio")?;
    let parsed = events
        .into_iter()
        .filter_map(|ev| parse_audio_event(&ev, blossom_servers))
        .collect();
    Ok(dedupe_and_sort_tracks(parsed))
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
    fn parses_wavlake_36787_track_with_album_and_paywall_preview() {
        let keys = Keys::generate();
        let ev = signed(
            &keys,
            KIND_MUSIC_TRACK,
            1_798_134_944,
            vec![
                Tag::parse(["d", "track-1"]).unwrap(),
                Tag::parse(["title", "Hear Me For Free"]).unwrap(),
                Tag::parse(["artist", "Limbeck"]).unwrap(),
                Tag::parse(["album", "Kooks"]).unwrap(),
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
        assert_eq!(track.duration_secs, 180);
        assert!(track.preview_only);
        assert_eq!(
            track.audio_urls[0],
            "https://stream.wavlake.com/v1/audio/1?preview=true"
        );
        assert_eq!(
            track.cover_url.as_deref(),
            Some("https://cdn.example/cover.jpg")
        );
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
    fn dedupe_keeps_newest_version_per_address() {
        let keys = Keys::generate();
        let old = parse_audio_event(
            &signed(
                &keys,
                KIND_MUSIC_TRACK,
                100,
                vec![
                    Tag::parse(["d", "same"]).unwrap(),
                    Tag::parse(["title", "Old"]).unwrap(),
                    Tag::parse(["url", "https://a.example/1.mp3"]).unwrap(),
                ],
                "",
            ),
            &[],
        )
        .unwrap();
        let newer = parse_audio_event(
            &signed(
                &keys,
                KIND_MUSIC_TRACK,
                200,
                vec![
                    Tag::parse(["d", "same"]).unwrap(),
                    Tag::parse(["title", "New"]).unwrap(),
                    Tag::parse(["url", "https://a.example/2.mp3"]).unwrap(),
                ],
                "",
            ),
            &[],
        )
        .unwrap();
        let deduped = dedupe_and_sort_tracks(vec![old, newer]);
        assert_eq!(deduped.len(), 1);
        assert_eq!(deduped[0].title, "New");
    }
}
