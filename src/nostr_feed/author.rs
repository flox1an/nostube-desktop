use std::collections::{HashMap, HashSet};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use nostr_sdk::prelude::{
    Event, EventId, Filter, FromBech32, Kind, Metadata, Nip19, PublicKey, ToBech32,
};

use super::event_parser::{
    insert_deduped_video, parse_playlist_event, parse_video_event, sorted_videos_from_dedup,
};
use super::types::{AuthorCatalog, AuthorPlaylist, AuthorProfile, PlaylistRef, VideoItem};
use super::url_media::{extract_nip19_token, non_empty_trimmed, normalize_archive_org_url};
use super::{DEFAULT_RELAYS, KIND_PLAYLIST, KIND_RELAY_LIST, METADATA_RELAY};
use crate::media_url::foreign_http_url;
use crate::video_ref::{
    KIND_ADDRESSABLE_SHORT, KIND_ADDRESSABLE_VIDEO, KIND_REGULAR_SHORT, KIND_REGULAR_VIDEO,
    VideoKey,
};

/// Fetches a single video event from a `nevent1...`, `naddr1...`, `nostr:nevent1...`,
/// or `https://.../nevent1...` string using DEFAULT_RELAYS plus any embedded relay hints.
pub async fn fetch_video_by_nip19(input: &str) -> Result<VideoItem> {
    let token = extract_nip19_token(input)
        .context("input does not contain a nevent1 or naddr1 NIP-19 identifier")?;
    let nip19 = Nip19::from_bech32(token)
        .with_context(|| format!("failed to decode NIP-19 identifier: {token}"))?;

    let (filter, relay_hints) = match nip19 {
        Nip19::Event(ev) => (Filter::new().id(ev.event_id), ev.relays),
        Nip19::Coordinate(coord) => {
            let c = coord.coordinate;
            (
                Filter::new()
                    .kind(c.kind)
                    .author(c.public_key)
                    .identifier(c.identifier),
                coord.relays,
            )
        }
        _ => bail!("unsupported NIP-19 entity; expected nevent1 or naddr1"),
    };

    let client = super::pool::ScopedClient::new();
    let mut seen_relays = HashSet::new();
    let mut added_any = false;
    // Hints come from a foreign link: take only a few secure ones.
    let hint_urls =
        super::pool::limit_hint_relays(&relay_hints.iter().map(|r| r.as_str()).collect::<Vec<_>>());

    for relay in DEFAULT_RELAYS
        .iter()
        .copied()
        .chain(hint_urls.iter().map(String::as_str))
    {
        if seen_relays.insert(relay.to_string()) && client.add_relay(relay).await.is_ok() {
            added_any = true;
        }
    }

    if !added_any {
        bail!("failed to add any relays for NIP-19 lookup");
    }

    client.connect_and_wait(Duration::from_secs(4)).await;

    let events = match client
        .fetch_events(filter)
        .timeout(Duration::from_secs(8))
        .await
    {
        Ok(events) => events,
        Err(err) => {
            client.disconnect().await;
            return Err(err).context("failed to fetch video event by NIP-19");
        }
    };

    crate::local_relay::ingest(&events).await;
    let Some(event) = events.into_iter().max_by_key(|ev| ev.created_at.as_secs()) else {
        client.disconnect().await;
        bail!("video event not found on relays");
    };

    let Some(item) = parse_video_event(&event, true, &[]) else {
        client.disconnect().await;
        bail!("event is not a directly playable horizontal video");
    };

    let mut items = vec![item];
    populate_author_names(&client, &mut items).await;
    client.disconnect().await;

    items
        .into_iter()
        .next()
        .context("missing parsed video item")
}

/// Fetches kind 0 metadata for a single pubkey from the metadata relay plus any extra relays.
pub async fn fetch_profile_brief(pubkey: &str, extra_relays: &[String]) -> Result<AuthorProfile> {
    let pk =
        PublicKey::parse(pubkey.trim()).with_context(|| format!("invalid pubkey: {pubkey}"))?;
    let mut profile = AuthorProfile {
        pubkey: pk.to_hex(),
        npub: pk.to_bech32()?,
        ..AuthorProfile::default()
    };

    let client = super::pool::ScopedClient::new();
    let mut seen = HashSet::new();
    let mut relays_added = false;

    for relay in std::iter::once(METADATA_RELAY).chain(extra_relays.iter().map(String::as_str)) {
        let trimmed = relay.trim();
        let lower = trimmed.to_ascii_lowercase();
        if !(lower.starts_with("wss://") || lower.starts_with("ws://")) {
            continue;
        }
        if seen.insert(trimmed.to_string()) && client.add_relay(trimmed).await.is_ok() {
            relays_added = true;
        }
    }

    if !relays_added {
        bail!("failed to add any relays for profile lookup");
    }

    client.connect_and_wait(Duration::from_secs(3)).await;

    let filter = Filter::new().kind(Kind::Metadata).author(pk);
    if let Ok(events) = client
        .fetch_events(filter)
        .timeout(Duration::from_secs(5))
        .await
        && let Some(event) = pick_latest_metadata(events.iter())
    {
        crate::local_relay::ingest([event]).await;
        apply_metadata_to_profile(&event.content, &mut profile);
    }

    client.disconnect().await;

    Ok(profile)
}

pub(super) fn pick_latest_metadata<'a>(
    events: impl IntoIterator<Item = &'a Event>,
) -> Option<&'a Event> {
    events
        .into_iter()
        .filter(|event| event.kind == Kind::Metadata)
        .max_by_key(|event| event.created_at.as_secs())
}

#[allow(dead_code)]
pub(super) fn profile_from_metadata_event(pubkey: &PublicKey, event: &Event) -> AuthorProfile {
    let mut profile = AuthorProfile {
        pubkey: pubkey.to_hex(),
        npub: pubkey.to_bech32().unwrap_or_default(),
        ..AuthorProfile::default()
    };
    apply_metadata_to_profile(&event.content, &mut profile);
    profile
}

/// Fetches an author's profile, NIP-65 outbox relays, videos, shorts, and playlists.
/// Loads an author's profile, videos, Shorts and playlists. `hide_nsfw` follows the
/// user's NSFW setting ("hide"); otherwise NSFW videos are kept with their warning.
pub async fn fetch_author_catalog(
    pubkey_hex: &str,
    hint_relays: &[String],
    hide_nsfw: bool,
) -> Result<AuthorCatalog> {
    let pk = PublicKey::from_hex(pubkey_hex.trim())
        .with_context(|| format!("invalid author pubkey hex: {pubkey_hex}"))?;
    let pubkey = pk.to_hex();
    let npub = pk.to_bech32().unwrap_or_default();

    let client = super::pool::ScopedClient::new();
    let mut seen_relays = HashSet::new();
    let mut relays_used = Vec::new();

    for relay in DEFAULT_RELAYS
        .iter()
        .copied()
        .chain(std::iter::once(METADATA_RELAY))
        .chain(hint_relays.iter().map(String::as_str))
    {
        let trimmed = relay.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen_relays.insert(trimmed.to_string()) && client.add_relay(trimmed).await.is_ok() {
            relays_used.push(trimmed.to_string());
        }
    }

    // Seed with any cached NIP-65 outbox relays from local_relay before connecting.
    let cached_relay_lists = crate::local_relay::cached(
        Filter::new()
            .kind(Kind::from_u16(KIND_RELAY_LIST))
            .author(pk),
    )
    .await;
    if let Some(ev) = cached_relay_lists
        .iter()
        .max_by_key(|e| e.created_at.as_secs())
    {
        for relay in extract_outbox_relays(ev, &seen_relays, 8) {
            if seen_relays.insert(relay.clone()) && client.add_relay(relay.as_str()).await.is_ok() {
                relays_used.push(relay);
            }
        }
    }

    if relays_used.is_empty() {
        bail!("failed to add any relays for author catalog lookup");
    }

    client.connect_and_wait(Duration::from_secs(4)).await;

    let mut profile = AuthorProfile {
        pubkey: pubkey.clone(),
        npub,
        ..AuthorProfile::default()
    };

    // Quick first pass: fetch profile metadata (0) and NIP-65 relay list (10002).
    let meta_filter = Filter::new()
        .kinds([Kind::Metadata, Kind::from_u16(KIND_RELAY_LIST)])
        .author(pk);
    let mut extra_relays = Vec::new();
    if let Ok(meta_events) = client
        .fetch_events(meta_filter)
        .timeout(Duration::from_secs(4))
        .await
    {
        crate::local_relay::ingest(&meta_events).await;
        let mut latest_meta: Option<&Event> = None;
        let mut latest_relay_list: Option<&Event> = None;

        for event in &meta_events {
            match event.kind.as_u16() {
                0 => {
                    if latest_meta
                        .is_none_or(|cur| event.created_at.as_secs() > cur.created_at.as_secs())
                    {
                        latest_meta = Some(event);
                    }
                }
                KIND_RELAY_LIST
                    if latest_relay_list.is_none_or(|cur| {
                        event.created_at.as_secs() > cur.created_at.as_secs()
                    }) =>
                {
                    latest_relay_list = Some(event);
                }
                _ => {}
            }
        }

        if let Some(ev) = latest_meta {
            apply_metadata_to_profile(&ev.content, &mut profile);
        }

        if let Some(ev) = latest_relay_list {
            extra_relays = extract_outbox_relays(ev, &seen_relays, 8);
        }
    }

    let mut added_extra = false;
    for relay in extra_relays.into_iter().chain(
        crate::audio::AUDIO_DISCOVERY_RELAYS
            .iter()
            .map(|s| (*s).to_owned()),
    ) {
        if seen_relays.insert(relay.clone()) && client.add_relay(relay.as_str()).await.is_ok() {
            relays_used.push(relay);
            added_extra = true;
        }
    }
    if added_extra {
        client.connect_and_wait(Duration::from_secs(4)).await;
    }

    // Main fetch: horizontal videos, vertical shorts, audio tracks, and NIP-51 playlists.
    let catalog_filter = Filter::new()
        .kinds([
            Kind::from_u16(KIND_ADDRESSABLE_VIDEO),
            Kind::from_u16(KIND_REGULAR_VIDEO),
            Kind::from_u16(KIND_ADDRESSABLE_SHORT),
            Kind::from_u16(KIND_REGULAR_SHORT),
            Kind::from_u16(crate::audio::KIND_MUSIC_TRACK),
            Kind::from_u16(crate::audio::KIND_AUDIO_TRACK),
            Kind::from_u16(KIND_PLAYLIST),
        ])
        .author(pk)
        .limit(250);

    let events = match client
        .fetch_events(catalog_filter)
        .timeout(Duration::from_secs(8))
        .await
    {
        Ok(events) => events,
        Err(err) => {
            client.disconnect().await;
            return Err(err).context("failed to fetch author catalog events");
        }
    };

    client.disconnect().await;

    crate::local_relay::ingest(&events).await;
    if let Some(local) = cached_catalog(&pubkey, hide_nsfw).await {
        return Ok(AuthorCatalog {
            relays_used,
            ..local
        });
    }
    Ok(build_catalog(
        profile,
        events.into_iter().collect(),
        relays_used,
        hide_nsfw,
    ))
}

pub async fn cached_catalog(key: &str, hide_nsfw: bool) -> Option<AuthorCatalog> {
    let pk = PublicKey::from_hex(key).ok()?;
    let events = crate::local_relay::cached(
        crate::local_relay::videos()
            .kind(Kind::from_u16(crate::audio::KIND_MUSIC_TRACK))
            .kind(Kind::from_u16(crate::audio::KIND_AUDIO_TRACK))
            .kind(Kind::from_u16(KIND_PLAYLIST))
            .author(pk)
            .limit(250),
    )
    .await;
    let meta = crate::local_relay::cached(Filter::new().kind(Kind::Metadata).author(pk)).await;
    if events.is_empty() && meta.is_empty() {
        return None;
    }
    let profile = meta
        .first()
        .map(|e| profile_from_metadata_event(&pk, e))
        .unwrap_or_else(|| AuthorProfile {
            pubkey: key.into(),
            npub: pk.to_bech32().unwrap_or_default(),
            ..Default::default()
        });
    Some(build_catalog(profile, events, vec![], hide_nsfw))
}

fn build_catalog(
    profile: AuthorProfile,
    events: Vec<Event>,
    relays_used: Vec<String>,
    hide_nsfw: bool,
) -> AuthorCatalog {
    let best_name = profile.best_name();
    let mut video_dedup: HashMap<VideoKey, (VideoItem, u64)> = HashMap::new();
    let mut short_dedup: HashMap<VideoKey, (VideoItem, u64)> = HashMap::new();
    let mut audio_raw: Vec<crate::audio::AudioTrack> = Vec::new();
    let mut playlist_dedup: HashMap<String, AuthorPlaylist> = HashMap::new();

    for event in &events {
        let kind = event.kind.as_u16();
        let created_at = event.created_at.as_secs();

        match kind {
            KIND_ADDRESSABLE_VIDEO | KIND_REGULAR_VIDEO => {
                if let Some(mut item) = parse_video_event(event, hide_nsfw, &[]) {
                    item.author_name = Some(best_name.clone());
                    insert_deduped_video(&mut video_dedup, item, created_at);
                }
            }
            KIND_ADDRESSABLE_SHORT | KIND_REGULAR_SHORT => {
                if let Some(mut item) = parse_video_event(event, hide_nsfw, &[]) {
                    item.author_name = Some(best_name.clone());
                    insert_deduped_video(&mut short_dedup, item, created_at);
                }
            }
            crate::audio::KIND_MUSIC_TRACK | crate::audio::KIND_AUDIO_TRACK => {
                if let Some(track) = crate::audio::parse_audio_event(event, &[])
                    && !track.is_preview()
                {
                    audio_raw.push(track);
                }
            }
            KIND_PLAYLIST => {
                if let Some(playlist) = parse_playlist_event(event) {
                    let key = if playlist.identifier.is_empty() {
                        playlist.id.clone()
                    } else {
                        playlist.identifier.clone()
                    };
                    let replace = playlist_dedup
                        .get(&key)
                        .is_none_or(|existing| playlist.created_at > existing.created_at);
                    if replace {
                        playlist_dedup.insert(key, playlist);
                    }
                }
            }
            _ => {}
        }
    }

    let videos = sorted_videos_from_dedup(video_dedup);
    let shorts = sorted_videos_from_dedup(short_dedup);
    let audio = crate::audio::dedupe_and_sort_tracks(audio_raw);

    let mut playlists: Vec<AuthorPlaylist> = playlist_dedup
        .into_values()
        .filter(|p| !p.item_refs.is_empty())
        .collect();
    playlists.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| b.id.cmp(&a.id))
    });

    AuthorCatalog {
        profile,
        videos,
        shorts,
        audio,
        playlists,
        relays_used,
    }
}

/// Resolves the playable video items referenced by an author's NIP-51 playlist,
/// preserving the playlist's original item order.
pub async fn fetch_playlist_videos(
    item_refs: &[PlaylistRef],
    relays: &[String],
) -> Result<Vec<VideoItem>> {
    if item_refs.is_empty() {
        return Ok(Vec::new());
    }

    let mut event_ids = Vec::new();
    let mut seen_event_ids = HashSet::new();
    let mut addr_groups: HashMap<(u16, String), Vec<String>> = HashMap::new();
    let mut seen_addr_keys = HashSet::new();

    for item_ref in item_refs {
        if let Some(id_hex) = item_ref.event_id.as_deref()
            && let Ok(event_id) = EventId::from_hex(id_hex)
            && seen_event_ids.insert(event_id)
        {
            event_ids.push(event_id);
        }
        if let (Some(kind), Some(pubkey), Some(identifier)) = (
            item_ref.kind,
            item_ref.pubkey.as_deref(),
            item_ref.identifier.as_deref(),
        ) {
            let key = (kind, pubkey.to_string(), identifier.to_string());
            if seen_addr_keys.insert(key) {
                addr_groups
                    .entry((kind, pubkey.to_string()))
                    .or_default()
                    .push(identifier.to_string());
            }
        }
    }

    let mut filters = Vec::new();
    if !event_ids.is_empty() {
        // A like may point to a note; only videos are of interest.
        let kinds = [
            KIND_REGULAR_VIDEO,
            KIND_REGULAR_SHORT,
            KIND_ADDRESSABLE_VIDEO,
            KIND_ADDRESSABLE_SHORT,
        ];
        filters.push(
            Filter::new()
                .ids(event_ids)
                .kinds(kinds.map(Kind::from_u16)),
        );
    }
    for ((kind, pubkey_hex), identifiers) in addr_groups {
        if let Ok(author) = PublicKey::from_hex(&pubkey_hex) {
            filters.push(
                Filter::new()
                    .kind(Kind::from_u16(kind))
                    .author(author)
                    .identifiers(identifiers),
            );
        }
    }

    if filters.is_empty() {
        return Ok(Vec::new());
    }

    let client = super::pool::ScopedClient::new();
    let mut seen_relays = HashSet::new();
    let mut added_any = false;
    for relay in DEFAULT_RELAYS
        .iter()
        .copied()
        .chain(relays.iter().map(String::as_str))
    {
        let trimmed = relay.trim();
        if !trimmed.is_empty()
            && seen_relays.insert(trimmed.to_string())
            && client.add_relay(trimmed).await.is_ok()
        {
            added_any = true;
        }
    }

    if !added_any {
        bail!("failed to add any relays for playlist lookup");
    }

    client.connect_and_wait(Duration::from_secs(4)).await;
    if !client.any_connected().await {
        bail!("no relay is reachable");
    }

    let events = match client
        .fetch_events(filters)
        .timeout(Duration::from_secs(8))
        .await
    {
        Ok(events) => events,
        Err(err) => {
            client.disconnect().await;
            return Err(err).context("failed to fetch playlist video events");
        }
    };

    crate::local_relay::ingest(&events).await;
    let mut by_id: HashMap<String, VideoItem> = HashMap::new();
    let mut by_addr: HashMap<(u16, String, String), (VideoItem, u64)> = HashMap::new();

    for event in &events {
        let Some(item) = parse_video_event(event, true, &[]) else {
            continue;
        };
        let created_at = event.created_at.as_secs();
        by_id.insert(item.id.clone(), item.clone());

        if let Some(identifier) = &item.identifier {
            let addr_key = (item.kind, item.pubkey.clone(), identifier.clone());
            let replace = by_addr
                .get(&addr_key)
                .is_none_or(|(_, existing_ts)| created_at > *existing_ts);
            if replace {
                by_addr.insert(addr_key, (item, created_at));
            }
        }
    }

    let mut ordered = Vec::new();
    let mut emitted_ids = HashSet::new();
    for item_ref in item_refs {
        let resolved = item_ref
            .event_id
            .as_deref()
            .and_then(|id| by_id.get(id))
            .or_else(|| {
                let kind = item_ref.kind?;
                let pubkey = item_ref.pubkey.as_deref()?;
                let identifier = item_ref.identifier.as_deref()?;
                by_addr
                    .get(&(kind, pubkey.to_string(), identifier.to_string()))
                    .map(|(item, _)| item)
            });

        if let Some(item) = resolved
            && emitted_ids.insert(item.id.clone())
        {
            ordered.push(item.clone());
        }
    }

    populate_author_names(&client, &mut ordered).await;
    client.disconnect().await;

    Ok(ordered)
}

pub(super) fn apply_metadata_to_profile(content: &str, profile: &mut AuthorProfile) {
    let Ok(metadata) = Metadata::from_json(content) else {
        return;
    };
    profile.display_name = non_empty_trimmed_owned(metadata.display_name);
    profile.name = non_empty_trimmed_owned(metadata.name);
    profile.picture = non_empty_trimmed_owned(metadata.picture)
        .and_then(|u| foreign_http_url(&u))
        .map(|u| normalize_archive_org_url(&u));
    profile.banner = non_empty_trimmed_owned(metadata.banner)
        .and_then(|u| foreign_http_url(&u))
        .map(|u| normalize_archive_org_url(&u));
    profile.about = non_empty_trimmed_owned(metadata.about);
    profile.nip05 = non_empty_trimmed_owned(metadata.nip05);
    profile.lud16 = non_empty_trimmed_owned(metadata.lud16);
    profile.from_event = true;
}

pub(super) fn extract_outbox_relays(
    event: &Event,
    existing: &HashSet<String>,
    max_extra: usize,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for tag in event.tags.iter() {
        let slice = tag.as_slice();
        if slice.first().map(String::as_str) != Some("r") {
            continue;
        }
        let Some(url) = non_empty_trimmed(slice.get(1)) else {
            continue;
        };
        if !url.to_ascii_lowercase().starts_with("wss://") {
            continue;
        }
        let marker = slice.get(2).map(|s| s.trim()).unwrap_or("");
        if !marker.is_empty() && !marker.eq_ignore_ascii_case("write") {
            continue;
        }
        if existing.contains(&url) || !seen.insert(url.clone()) {
            continue;
        }
        out.push(url);
        if out.len() >= max_extra {
            break;
        }
    }

    out
}

fn non_empty_trimmed_owned(opt: Option<String>) -> Option<String> {
    opt.and_then(|s| {
        let trimmed = s.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    })
}

pub(super) async fn populate_author_names(
    client: &super::pool::ScopedClient,
    items: &mut [VideoItem],
) {
    let mut seen = HashSet::new();
    let mut authors = Vec::new();
    for item in items.iter() {
        if seen.insert(item.pubkey.clone())
            && let Ok(pk) = PublicKey::from_hex(&item.pubkey)
        {
            authors.push(pk);
        }
    }

    if authors.is_empty() {
        return;
    }
    let _ = client.add_relay(METADATA_RELAY).await;
    client.connect_and_wait(Duration::from_secs(2)).await;
    let profiles = query_profiles(client, authors).await;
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

pub async fn fetch_profiles(
    keys: &[String],
    relays: Vec<String>,
) -> HashMap<String, std::sync::Arc<AuthorProfile>> {
    let authors: Vec<_> = keys
        .iter()
        .filter_map(|k| PublicKey::from_hex(k).ok())
        .collect();
    if authors.is_empty() {
        return HashMap::new();
    }
    let client = super::pool::ScopedClient::new();
    let _ = client.add_relay(METADATA_RELAY).await;
    for relay in relays {
        let _ = client.add_relay(relay).await;
    }
    client.connect_and_wait(Duration::from_secs(2)).await;
    let profiles = query_profiles(&client, authors).await;
    client.disconnect().await;
    profiles
}

async fn query_profiles(
    client: &super::pool::ScopedClient,
    authors: Vec<PublicKey>,
) -> HashMap<String, std::sync::Arc<AuthorProfile>> {
    let filter = Filter::new().kind(Kind::Metadata).authors(authors);
    let Ok(events) = client
        .fetch_events(filter.clone())
        .timeout(Duration::from_secs(4))
        .await
    else {
        return HashMap::new();
    };
    crate::local_relay::ingest(&events).await;
    if let Some(db) = crate::local_relay::store() {
        use nostr_database::NostrDatabase;
        if let Ok(stored) = db.query(filter).await {
            return latest_profiles(stored.iter());
        }
    }
    latest_profiles(events.iter())
}

pub(crate) fn latest_profiles<'a>(
    events: impl Iterator<Item = &'a Event>,
) -> HashMap<String, std::sync::Arc<AuthorProfile>> {
    let mut latest: HashMap<String, &Event> = HashMap::new();
    for event in events.filter(|e| e.kind == Kind::Metadata) {
        let key = event.pubkey.to_hex();
        if latest.get(&key).is_none_or(|old| {
            event.created_at > old.created_at
                || (event.created_at == old.created_at && event.id < old.id)
        }) {
            latest.insert(key, event);
        }
    }
    latest
        .into_iter()
        .map(|(key, event)| {
            (
                key,
                std::sync::Arc::new(profile_from_metadata_event(&event.pubkey, event)),
            )
        })
        .collect()
}

#[cfg(test)]
pub(super) fn extract_metadata_name(content: &str) -> Option<String> {
    let metadata = Metadata::from_json(content).ok()?;
    for candidate in [metadata.display_name, metadata.name].into_iter().flatten() {
        let trimmed = candidate.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    None
}
