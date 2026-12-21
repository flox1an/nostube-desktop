#![allow(dead_code)]

use std::collections::{HashMap, HashSet};

use nostr_sdk::prelude::Event;
use url::{Host, Url};

use crate::moderation::mutes::MuteListState;
use crate::moderation::policy::{
    ModerationDecision, ModerationPolicy, ModerationSurface, VideoModerationInput,
};

/// NIP-53 live activity event kind.
pub const KIND_LIVE_EVENT: u16 = 30311;
/// After this long without an update, a `live` announcement is marked stale.
pub const STALE_AFTER_SECS: u64 = 2 * 3600;
/// After this long without an update, a `live` announcement is treated as ended.
pub const ENDED_AFTER_SECS: u64 = 12 * 3600;

const MAX_FUTURE_SKEW_SECS: u64 = 60;
const MAX_RELAYS: usize = 10;
const MAX_IDENTIFIER_BYTES: usize = 255;
const MAX_RELAY_LEN: usize = 255;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LiveStreamStatus {
    Planned,
    Live,
    Stale,
    Ended,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveStream {
    pub address: String,
    pub event_id: String,
    pub publisher_pubkey: String,
    pub host_pubkey: String,
    pub identifier: String,
    pub title: String,
    pub summary: String,
    pub image_url: Option<String>,
    pub streaming_url: Option<String>,
    pub recording_url: Option<String>,
    pub status: LiveStreamStatus,
    pub raw_status: String,
    pub starts_at: Option<u64>,
    pub ends_at: Option<u64>,
    pub updated_at: u64,
    pub relays: Vec<String>,
    pub tags: Vec<String>,
    pub content_warning: Option<String>,
    pub viewers: Option<u64>,
}

fn is_hex_pubkey(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_private_host(url: &Url) -> bool {
    match url.host() {
        None => true,
        Some(Host::Domain(domain)) => {
            let host = domain.to_ascii_lowercase();
            host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local")
        }
        Some(Host::Ipv4(ip)) => {
            let [a, b, _, _] = ip.octets();
            a == 0
                || a == 10
                || a == 127
                || (a == 100 && (64..=127).contains(&b))
                || (a == 169 && b == 254)
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192 && b == 168)
                || a >= 224
        }
        // Matches web rule: reject IPv6 literals rather than classifying ranges.
        Some(Host::Ipv6(_)) => true,
    }
}

fn public_url(raw: &str, scheme: &str) -> Option<Url> {
    let url = Url::parse(raw.trim()).ok()?;
    if url.scheme() != scheme {
        return None;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    if is_private_host(&url) {
        return None;
    }
    Some(url)
}

/// Public `wss://` relay URL without credentials or local/private/IPv6 host.
pub fn safe_live_relay(raw: &str) -> Option<String> {
    public_url(raw, "wss").map(|url| url.to_string())
}

/// Public `https://` media URL without credentials or local/private/IPv6 host.
pub fn safe_live_media_url(raw: &str) -> Option<String> {
    public_url(raw, "https").map(|url| url.to_string())
}

fn safe_playback_url(raw: &str) -> Option<String> {
    let url = public_url(raw, "https")?;
    let path = url.path().to_ascii_lowercase();
    if path.ends_with(".m3u8") || path.ends_with(".mp4") {
        Some(url.to_string())
    } else {
        None
    }
}

fn parse_positive_u64(raw: Option<&str>) -> Option<u64> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    trimmed.parse::<u64>().ok()
}

fn first_tag_value<'a>(event: &'a Event, name: &str) -> Option<&'a str> {
    event.tags.iter().find_map(|tag| {
        let slice = tag.as_slice();
        if slice.first().map(String::as_str) == Some(name) {
            slice.get(1).map(String::as_str)
        } else {
            None
        }
    })
}

/// Computes the effective display status using an injectable Unix clock (`now_secs`).
pub fn effective_status(raw_status: &str, updated_at: u64, now_secs: u64) -> LiveStreamStatus {
    match raw_status.trim().to_ascii_lowercase().as_str() {
        "planned" => LiveStreamStatus::Planned,
        "live" => {
            let age = now_secs.saturating_sub(updated_at);
            if age > ENDED_AFTER_SECS {
                LiveStreamStatus::Ended
            } else if age > STALE_AFTER_SECS {
                LiveStreamStatus::Stale
            } else {
                LiveStreamStatus::Live
            }
        }
        _ => LiveStreamStatus::Ended,
    }
}

/// Parses a NIP-53 kind 30311 event into a sanitized `LiveStream`.
/// Returns `None` for non-30311 events, missing/oversized `d` tags, or future-dated events.
pub fn parse_live_stream(event: &Event, now_secs: u64) -> Option<LiveStream> {
    if event.kind.as_u16() != KIND_LIVE_EVENT {
        return None;
    }

    let updated_at = event.created_at.as_secs();
    if updated_at > now_secs.saturating_add(MAX_FUTURE_SKEW_SECS) {
        return None;
    }

    let publisher_pubkey = event.pubkey.to_hex().to_ascii_lowercase();
    if !is_hex_pubkey(&publisher_pubkey) {
        return None;
    }

    let identifier = first_tag_value(event, "d")?;
    if identifier.is_empty() || identifier.len() > MAX_IDENTIFIER_BYTES {
        return None;
    }

    let host_pubkey = event
        .tags
        .iter()
        .find_map(|tag| {
            let slice = tag.as_slice();
            if slice.first().map(String::as_str) != Some("p") {
                return None;
            }
            let role = slice.get(3)?.trim();
            if !role.eq_ignore_ascii_case("host") {
                return None;
            }
            let pk = slice.get(1)?.trim();
            if is_hex_pubkey(pk) {
                Some(pk.to_ascii_lowercase())
            } else {
                None
            }
        })
        .unwrap_or_else(|| publisher_pubkey.clone());

    let raw_status = first_tag_value(event, "status")
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let status = effective_status(&raw_status, updated_at, now_secs);

    let streaming_url = event.tags.iter().find_map(|tag| {
        let slice = tag.as_slice();
        if slice.first().map(String::as_str) == Some("streaming") {
            slice.get(1).and_then(|u| safe_playback_url(u))
        } else {
            None
        }
    });

    let recording_url = first_tag_value(event, "recording").and_then(safe_playback_url);
    let image_url = first_tag_value(event, "image").and_then(safe_live_media_url);

    let mut seen_relays = HashSet::new();
    let mut relays = Vec::new();
    for tag in event.tags.iter() {
        let slice = tag.as_slice();
        if slice.first().map(String::as_str) != Some("relays") {
            continue;
        }
        for raw_relay in slice.iter().skip(1) {
            if let Some(relay) = safe_live_relay(raw_relay) {
                if relay.len() <= MAX_RELAY_LEN && seen_relays.insert(relay.clone()) {
                    relays.push(relay);
                    if relays.len() >= MAX_RELAYS {
                        break;
                    }
                }
            }
        }
        if relays.len() >= MAX_RELAYS {
            break;
        }
    }

    let tags: Vec<String> = event
        .tags
        .iter()
        .filter_map(|tag| {
            let slice = tag.as_slice();
            if slice.first().map(String::as_str) == Some("t") {
                let value = slice.get(1)?.trim();
                if value.is_empty() {
                    None
                } else {
                    Some(value.to_string())
                }
            } else {
                None
            }
        })
        .collect();

    let content_warning = event.tags.iter().find_map(|tag| {
        let slice = tag.as_slice();
        if slice.first().map(String::as_str) == Some("content-warning") {
            let reason = slice.get(1).map(|s| s.trim()).unwrap_or("");
            if reason.is_empty() {
                Some("NSFW".to_string())
            } else {
                Some(reason.to_string())
            }
        } else {
            None
        }
    });

    let address = format!("{KIND_LIVE_EVENT}:{publisher_pubkey}:{identifier}");

    Some(LiveStream {
        address,
        event_id: event.id.to_hex().to_ascii_lowercase(),
        publisher_pubkey,
        host_pubkey,
        identifier: identifier.to_string(),
        title: first_tag_value(event, "title")
            .map(|s| s.trim().to_string())
            .unwrap_or_default(),
        summary: first_tag_value(event, "summary")
            .map(|s| s.trim().to_string())
            .unwrap_or_default(),
        image_url,
        streaming_url,
        recording_url,
        status,
        raw_status,
        starts_at: parse_positive_u64(first_tag_value(event, "starts")),
        ends_at: parse_positive_u64(first_tag_value(event, "ends")),
        updated_at,
        relays,
        tags,
        content_warning,
        viewers: parse_positive_u64(first_tag_value(event, "current_participants")),
    })
}

/// Checks moderation policy and mute list for BOTH `publisher_pubkey` and
/// `host_pubkey`, plus the announcement `event_id`.
pub fn is_live_stream_allowed(
    stream: &LiveStream,
    policy: &ModerationPolicy,
    mutes: &MuteListState,
    surface: ModerationSurface,
) -> bool {
    let publisher_input = VideoModerationInput {
        event_id: &stream.event_id,
        pubkey: &stream.publisher_pubkey,
        tags: &stream.tags,
        content_warning: stream.content_warning.as_deref(),
        alias_ids: &[],
    };
    let publisher_decision = policy.evaluate_video(&publisher_input, surface);
    if matches!(
        publisher_decision,
        ModerationDecision::Block { .. } | ModerationDecision::Hide { .. }
    ) {
        return false;
    }

    let host_input = VideoModerationInput {
        event_id: &stream.event_id,
        pubkey: &stream.host_pubkey,
        tags: &stream.tags,
        content_warning: stream.content_warning.as_deref(),
        alias_ids: &[],
    };
    let host_decision = policy.evaluate_video(&host_input, surface);
    if matches!(
        host_decision,
        ModerationDecision::Block { .. } | ModerationDecision::Hide { .. }
    ) {
        return false;
    }

    if mutes.is_hidden_in_surface(&stream.publisher_pubkey, surface)
        || mutes.is_hidden_in_surface(&stream.host_pubkey, surface)
    {
        return false;
    }

    true
}

/// Parses and deduplicates kind 30311 events by `address`, keeping the newest
/// `(updated_at, event_id)` revision for each address.
pub fn merge_live_streams(events: &[Event], now_secs: u64) -> Vec<LiveStream> {
    let mut by_address: HashMap<String, LiveStream> = HashMap::new();
    for event in events {
        let Some(stream) = parse_live_stream(event, now_secs) else {
            continue;
        };
        let replace = match by_address.get(&stream.address) {
            None => true,
            Some(existing) => {
                (stream.updated_at, stream.event_id.as_str())
                    > (existing.updated_at, existing.event_id.as_str())
            }
        };
        if replace {
            by_address.insert(stream.address.clone(), stream);
        }
    }

    let mut streams: Vec<LiveStream> = by_address.into_values().collect();
    streams.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| b.event_id.cmp(&a.event_id))
    });
    streams
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moderation::preset::{ModerationPreset, PresetStatus, SUPPORTED_PRESET_VERSION};
    use crate::settings::NsfwFilter;
    use nostr_sdk::prelude::{EventBuilder, FinalizeEvent, Keys, Kind, Tag, Timestamp};

    const NOW: u64 = 1_800_000_000;

    fn make_live_event(keys: &Keys, created_at: u64, tags: Vec<Tag>) -> Event {
        EventBuilder::new(Kind::from_u16(KIND_LIVE_EVENT), "")
            .tags(tags)
            .custom_created_at(Timestamp::from(created_at))
            .finalize(keys)
            .expect("sign live event")
    }

    fn tag(parts: &[&str]) -> Tag {
        Tag::parse(parts.iter().copied()).expect("parse tag")
    }

    fn policy_with_blocks(
        blocked_pubkeys: HashSet<String>,
        blocked_event_ids: HashSet<String>,
    ) -> ModerationPolicy {
        ModerationPolicy {
            preset: Some(ModerationPreset {
                pubkey: "preset-owner".to_string(),
                version: SUPPORTED_PRESET_VERSION,
                name: "Test Preset".to_string(),
                description: None,
                default_relays: Vec::new(),
                default_blossom_proxy: None,
                blocked_pubkeys,
                blocked_event_ids,
                nsfw_pubkeys: HashSet::new(),
                nsfw_event_ids: HashSet::new(),
                nsfw_tags: HashSet::new(),
                created_at: NOW - 100,
            }),
            preset_status: PresetStatus::Loaded,
            nsfw_filter: NsfwFilter::Show,
            age_confirmed: true,
            self_reported_illegal_pubkeys: HashSet::new(),
            revealed_video_ids: HashSet::new(),
        }
    }

    #[test]
    fn newest_announcement_wins_per_address_on_heartbeat_update() {
        let publisher = Keys::generate();
        let pub_hex = publisher.public_key().to_hex();

        let older = make_live_event(
            &publisher,
            NOW - 3 * 3600,
            vec![
                tag(&["d", "Show-1"]),
                tag(&["status", "live"]),
                tag(&["title", "Old title"]),
            ],
        );
        let heartbeat = make_live_event(
            &publisher,
            NOW - 30,
            vec![
                tag(&["d", "Show-1"]),
                tag(&["status", "live"]),
                tag(&["title", "Fresh heartbeat"]),
                tag(&["current_participants", "42"]),
            ],
        );
        let other = make_live_event(
            &publisher,
            NOW - 120,
            vec![
                tag(&["d", "show-1"]),
                tag(&["status", "planned"]),
                tag(&["title", "Different case identifier"]),
            ],
        );

        let merged = merge_live_streams(&[older, heartbeat.clone(), other], NOW);
        assert_eq!(merged.len(), 2);

        let first = merged
            .iter()
            .find(|s| s.address == format!("{KIND_LIVE_EVENT}:{pub_hex}:Show-1"))
            .expect("verbatim d identifier preserved");
        assert_eq!(first.event_id, heartbeat.id.to_hex());
        assert_eq!(first.title, "Fresh heartbeat");
        assert_eq!(first.status, LiveStreamStatus::Live);
        assert_eq!(first.viewers, Some(42));

        let second = merged
            .iter()
            .find(|s| s.address == format!("{KIND_LIVE_EVENT}:{pub_hex}:show-1"))
            .expect("second distinct address");
        assert_eq!(second.status, LiveStreamStatus::Planned);
    }

    #[test]
    fn live_status_transitions_to_stale_after_2h_and_ended_after_12h() {
        assert_eq!(
            effective_status("live", NOW - 60, NOW),
            LiveStreamStatus::Live
        );
        assert_eq!(
            effective_status("live", NOW - STALE_AFTER_SECS, NOW),
            LiveStreamStatus::Live
        );
        assert_eq!(
            effective_status("live", NOW - STALE_AFTER_SECS - 1, NOW),
            LiveStreamStatus::Stale
        );
        assert_eq!(
            effective_status("live", NOW - ENDED_AFTER_SECS, NOW),
            LiveStreamStatus::Stale
        );
        assert_eq!(
            effective_status("live", NOW - ENDED_AFTER_SECS - 1, NOW),
            LiveStreamStatus::Ended
        );
    }

    #[test]
    fn planned_and_ended_streams_stay_distinct_and_unknown_becomes_ended() {
        assert_eq!(
            effective_status("planned", NOW - 48 * 3600, NOW),
            LiveStreamStatus::Planned
        );
        assert_eq!(
            effective_status("ended", NOW - 10, NOW),
            LiveStreamStatus::Ended
        );
        assert_eq!(
            effective_status("bogus", NOW - 10, NOW),
            LiveStreamStatus::Ended
        );
        assert_eq!(effective_status("", NOW - 10, NOW), LiveStreamStatus::Ended);
    }

    #[test]
    fn invalid_and_future_timestamps_handled_safely() {
        let publisher = Keys::generate();
        let future = make_live_event(
            &publisher,
            NOW + 61,
            vec![tag(&["d", "future"]), tag(&["status", "live"])],
        );
        assert!(parse_live_stream(&future, NOW).is_none());

        // Within allowed clock skew (60s) is accepted and does not underflow.
        let slightly_ahead = make_live_event(
            &publisher,
            NOW + 30,
            vec![
                tag(&["d", "skew"]),
                tag(&["status", "live"]),
                tag(&["starts", "-5"]),
                tag(&["ends", "not-a-number"]),
                tag(&["current_participants", "12a"]),
            ],
        );
        let parsed = parse_live_stream(&slightly_ahead, NOW).expect("within skew");
        assert_eq!(parsed.status, LiveStreamStatus::Live);
        assert_eq!(parsed.starts_at, None);
        assert_eq!(parsed.ends_at, None);
        assert_eq!(parsed.viewers, None);

        // Missing or oversized d tag is rejected.
        let no_d = make_live_event(&publisher, NOW - 10, vec![tag(&["status", "live"])]);
        assert!(parse_live_stream(&no_d, NOW).is_none());

        let long_d = "x".repeat(256);
        let too_long_d = make_live_event(
            &publisher,
            NOW - 10,
            vec![tag(&["d", &long_d]), tag(&["status", "live"])],
        );
        assert!(parse_live_stream(&too_long_d, NOW).is_none());
    }

    #[test]
    fn blocked_host_publisher_or_event_rejected_even_with_show() {
        let publisher = Keys::generate();
        let host = Keys::generate();
        let pub_hex = publisher.public_key().to_hex();
        let host_hex = host.public_key().to_hex();

        let event = make_live_event(
            &publisher,
            NOW - 10,
            vec![
                tag(&["d", "show"]),
                tag(&["status", "live"]),
                tag(&["p", &host_hex, "", "Host"]),
            ],
        );
        let stream = parse_live_stream(&event, NOW).expect("parse stream");
        let mutes = MuteListState::guest();

        // Allowed when nothing is blocked.
        let clean_policy = policy_with_blocks(HashSet::new(), HashSet::new());
        assert!(is_live_stream_allowed(
            &stream,
            &clean_policy,
            &mutes,
            ModerationSurface::Feed
        ));

        // Blocked host rejected even with Show + age_confirmed.
        let host_blocked = policy_with_blocks(HashSet::from([host_hex.clone()]), HashSet::new());
        assert!(!is_live_stream_allowed(
            &stream,
            &host_blocked,
            &mutes,
            ModerationSurface::DirectLink
        ));

        // Blocked publisher rejected even with Show + age_confirmed.
        let pub_blocked = policy_with_blocks(HashSet::from([pub_hex]), HashSet::new());
        assert!(!is_live_stream_allowed(
            &stream,
            &pub_blocked,
            &mutes,
            ModerationSurface::DirectLink
        ));

        // Blocked event id rejected.
        let event_blocked =
            policy_with_blocks(HashSet::new(), HashSet::from([stream.event_id.clone()]));
        assert!(!is_live_stream_allowed(
            &stream,
            &event_blocked,
            &mutes,
            ModerationSurface::Feed
        ));

        // Muted host is hidden on discovery surfaces, allowed on Profile.
        let mut muted = MuteListState::guest();
        muted.mute_local(&host_hex);
        assert!(!is_live_stream_allowed(
            &stream,
            &clean_policy,
            &muted,
            ModerationSurface::Feed
        ));
        assert!(is_live_stream_allowed(
            &stream,
            &clean_policy,
            &muted,
            ModerationSurface::Profile
        ));
    }

    #[test]
    fn missing_host_falls_back_to_publisher_pubkey() {
        let publisher = Keys::generate();
        let other = Keys::generate();
        let pub_hex = publisher.public_key().to_hex();
        let other_hex = other.public_key().to_hex();

        let no_host = make_live_event(
            &publisher,
            NOW - 10,
            vec![
                tag(&["d", "solo"]),
                tag(&["status", "live"]),
                tag(&["p", &other_hex, "", "Speaker"]),
            ],
        );
        let parsed = parse_live_stream(&no_host, NOW).expect("parse solo stream");
        assert_eq!(parsed.publisher_pubkey, pub_hex);
        assert_eq!(parsed.host_pubkey, pub_hex);

        let with_host = make_live_event(
            &publisher,
            NOW - 10,
            vec![
                tag(&["d", "hosted"]),
                tag(&["status", "live"]),
                tag(&["p", &other_hex, "", "host"]),
            ],
        );
        let parsed_hosted = parse_live_stream(&with_host, NOW).expect("parse hosted stream");
        assert_eq!(parsed_hosted.publisher_pubkey, pub_hex);
        assert_eq!(parsed_hosted.host_pubkey, other_hex);
    }

    #[test]
    fn unsafe_media_urls_and_relays_rejected_without_network() {
        for bad in [
            "http://cdn.example/live.m3u8",
            "file:///etc/passwd",
            "javascript:alert(1)//x.m3u8",
            "data:image/png;base64,AAAA",
            "https://user:pw@cdn.example/live.m3u8",
            "https://localhost/live.m3u8",
            "https://sub.localhost/live.m3u8",
            "https://nas.local/live.m3u8",
            "https://127.0.0.1/live.m3u8",
            "https://10.0.0.1/live.m3u8",
            "https://172.16.5.4/live.m3u8",
            "https://192.168.1.2/rec.mp4",
            "https://169.254.169.254/latest/meta-data",
            "https://100.64.0.1/live.m3u8",
            "https://[::1]/live.m3u8",
        ] {
            assert_eq!(safe_live_media_url(bad), None, "expected reject: {bad}");
        }
        assert_eq!(
            safe_live_media_url("https://cdn.example/live.m3u8?token=1"),
            Some("https://cdn.example/live.m3u8?token=1".to_string())
        );

        assert_eq!(
            safe_live_relay("wss://relay.example"),
            Some("wss://relay.example/".to_string())
        );
        for bad_relay in [
            "ws://relay.example",
            "https://relay.example",
            "wss://user:pw@relay.example",
            "wss://localhost",
            "wss://127.0.0.1",
            "wss://10.0.0.1",
            "wss://[::1]",
            "nope",
        ] {
            assert_eq!(
                safe_live_relay(bad_relay),
                None,
                "expected relay reject: {bad_relay}"
            );
        }

        let publisher = Keys::generate();
        let event = make_live_event(
            &publisher,
            NOW - 10,
            vec![
                tag(&["d", "media"]),
                tag(&["status", "live"]),
                tag(&["streaming", "http://cdn.example/live.m3u8"]),
                tag(&["streaming", "https://cdn.example/page.html"]),
                tag(&["streaming", "https://127.0.0.1/live.m3u8"]),
                tag(&["streaming", "https://cdn.example/live.m3u8?token=1"]),
                tag(&["recording", "https://192.168.1.2/rec.mp4"]),
                tag(&["image", "file:///tmp/poster.png"]),
                tag(&[
                    "relays",
                    "wss://relay.example",
                    "ws://relay.example",
                    "wss://localhost",
                    "wss://10.0.0.1",
                    "wss://relay.example/",
                ]),
                tag(&["content-warning", " "]),
            ],
        );
        let stream = parse_live_stream(&event, NOW).expect("parse sanitized stream");
        assert_eq!(
            stream.streaming_url.as_deref(),
            Some("https://cdn.example/live.m3u8?token=1")
        );
        assert_eq!(stream.recording_url, None);
        assert_eq!(stream.image_url, None);
        assert_eq!(stream.relays, vec!["wss://relay.example/".to_string()]);
        assert_eq!(stream.content_warning.as_deref(), Some("NSFW"));
    }
}
