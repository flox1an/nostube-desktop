//! Pure link building for sharing videos as NIP-19 pointers (`naddr`/`nevent`), `nostr:` URIs,
//! and `nostu.be` web links with optional start timestamp.

use std::collections::HashSet;

use nostr_sdk::prelude::{
    Coordinate, EventId, Kind, Nip19Coordinate, Nip19Event, PublicKey, RelayUrl, ToBech32,
};

use crate::community::outbox::normalize_relay_url;
use crate::nostr_feed::VideoItem;
use crate::video_ref::{KIND_ADDRESSABLE_SHORT, KIND_ADDRESSABLE_VIDEO};

pub(crate) const WEB_VIDEO_BASE_URL: &str = "https://nostu.be/v/";
const MAX_RELAY_HINTS: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ShareLinks {
    /// Bare `naddr1…` (addressable 34235/34236) or `nevent1…` (regular 21/22).
    pub(crate) nip19: String,
    /// `nostr:<naddr1…|nevent1…>` URI for Nostr-aware apps.
    pub(crate) nostr_uri: String,
    /// `https://nostu.be/v/<nip19>` with optional `?t=<secs>`.
    pub(crate) web_url: String,
    pub(crate) is_addressable: bool,
}

/// Keeps up to `MAX_RELAY_HINTS` distinct public `wss://` relay hints (excluding loopback).
pub(crate) fn select_relay_hints(relays: &[String]) -> Vec<RelayUrl> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in relays {
        let Some(norm) = normalize_relay_url(raw, false) else {
            continue;
        };
        if !seen.insert(norm.clone()) {
            continue;
        }
        if let Ok(parsed) = RelayUrl::parse(&norm) {
            out.push(parsed);
            if out.len() >= MAX_RELAY_HINTS {
                break;
            }
        }
    }
    out
}

/// Builds shareable links for a Nostr video item. Returns `None` for local files or invalid IDs.
pub(crate) fn build_share_links(
    video: &VideoItem,
    relays: &[String],
    start_secs: Option<u64>,
) -> Option<ShareLinks> {
    if crate::app::video_helpers::is_local_video_item(video) {
        return None;
    }
    let hints = select_relay_hints(relays);
    let (nip19, is_addressable) = if (video.kind == KIND_ADDRESSABLE_VIDEO
        || video.kind == KIND_ADDRESSABLE_SHORT)
        && let Some(d) = video.identifier.as_deref().filter(|s| !s.is_empty())
        && let Ok(pk) = PublicKey::from_hex(&video.pubkey)
    {
        let coord = Coordinate::new(Kind::from_u16(video.kind), pk).identifier(d);
        let bech = Nip19Coordinate::new(coord, hints).to_bech32().ok()?;
        (bech, true)
    } else {
        let eid = EventId::from_hex(&video.id).ok()?;
        let mut ev = Nip19Event::new(eid).relays(hints);
        if let Ok(pk) = PublicKey::from_hex(&video.pubkey) {
            ev = ev.author(pk);
        }
        (ev.to_bech32().ok()?, false)
    };
    let nostr_uri = format!("nostr:{nip19}");
    let web_url = match start_secs.filter(|&s| s > 0) {
        Some(secs) => format!("{WEB_VIDEO_BASE_URL}{nip19}?t={secs}"),
        None => format!("{WEB_VIDEO_BASE_URL}{nip19}"),
    };
    Some(ShareLinks {
        nip19,
        nostr_uri,
        web_url,
        is_addressable,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_video(kind: u16, identifier: Option<&str>) -> VideoItem {
        VideoItem {
            id: "11".repeat(32),
            kind,
            identifier: identifier.map(str::to_owned),
            title: "Demo".to_owned(),
            description: String::new(),
            pubkey: "22".repeat(32),
            author_name: None,
            author_profile: None,
            thumbnail_url: None,
            thumbnail_fallbacks: Vec::new(),
            duration_secs: 120,
            published_at: 1_700_000_000,
            video_urls: vec!["https://example.com/v.mp4".to_owned()],
            variants: Vec::new(),
            text_tracks: Vec::new(),
            tags: Vec::new(),
            content_warning: None,
            alias_ids: Vec::new(),
        }
    }

    #[test]
    fn addressable_videos_use_naddr_with_hints_and_optional_timestamp() {
        let video = sample_video(KIND_ADDRESSABLE_VIDEO, Some("ep-1"));
        let relays = vec![
            "ws://127.0.0.1:8080".to_owned(),
            "wss://relay.nostu.be/".to_owned(),
            "wss://relay.nostu.be".to_owned(),
            "wss://nos.lol".to_owned(),
            "wss://relay.damus.io".to_owned(),
            "wss://extra.example".to_owned(),
        ];
        let hints = select_relay_hints(&relays);
        assert_eq!(hints.len(), 3);
        assert_eq!(hints[0].as_str(), "wss://relay.nostu.be");

        let links = build_share_links(&video, &relays, Some(83)).unwrap();
        assert!(links.is_addressable);
        assert!(links.nip19.starts_with("naddr1"));
        assert_eq!(links.nostr_uri, format!("nostr:{}", links.nip19));
        assert_eq!(
            links.web_url,
            format!("https://nostu.be/v/{}?t=83", links.nip19)
        );
    }

    #[test]
    fn regular_videos_use_nevent_without_zero_timestamp() {
        let video = sample_video(21, None);
        let relays = vec!["wss://relay.nostu.be".to_owned()];
        let links = build_share_links(&video, &relays, Some(0)).unwrap();
        assert!(!links.is_addressable);
        assert!(links.nip19.starts_with("nevent1"));
        assert!(!links.web_url.contains("?t="));
    }

    #[test]
    fn local_files_produce_no_share_links() {
        let mut video = sample_video(21, None);
        video.id = "local:abc".to_owned();
        video.video_urls = vec!["/tmp/demo.mp4".to_owned()];
        assert!(build_share_links(&video, &[], None).is_none());
    }
}
