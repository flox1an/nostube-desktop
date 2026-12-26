//! Identity of artists and releases across uploaders.
//!
//! The `pubkey` of an audio event is whoever uploaded it: one account publishes many artists,
//! and one release is often republished by many accounts. So artists and albums are
//! identified by name, and identical uploads count as one track.

use std::collections::HashMap;

use super::AudioTrack;

/// Trimmed, single-spaced and lowercased (also outside ASCII: `GRÀB` is `gràb`).
pub fn normalize_key_part(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The primary artist: a featured guest does not make a new artist.
pub fn artist_key(raw: &str) -> String {
    let mut key = normalize_key_part(raw);
    for marker in [
        " feat. ",
        " feat ",
        " ft. ",
        " featuring ",
        " (feat",
        " [feat",
        " (ft.",
    ] {
        if let Some(at) = key.find(marker) {
            key.truncate(at);
        }
    }
    key
}

/// Merges uploads with the same artist, album, title and duration.
///
/// The copy kept is the playable one of the account with the most tracks of that artist, so
/// a release stays with its original uploader. The other copies' URLs become fallbacks.
/// Also returns which kept track (by index) each upload's coordinate and event id stand for.
pub fn merge_duplicates(tracks: Vec<AudioTrack>) -> (Vec<AudioTrack>, HashMap<String, usize>) {
    let mut uploads: HashMap<(String, String), usize> = HashMap::new();
    for t in &tracks {
        *uploads
            .entry((artist_key(&t.artist), t.pubkey.to_ascii_lowercase()))
            .or_default() += 1;
    }
    let rank = |t: &AudioTrack| {
        let count = uploads[&(artist_key(&t.artist), t.pubkey.to_ascii_lowercase())];
        (!t.preview_only, count, t.published_at)
    };

    let mut group_of: HashMap<(bool, String, String, String, u64), usize> = HashMap::new();
    let mut groups: Vec<Vec<AudioTrack>> = Vec::new();
    for t in tracks {
        // Local files are each distinct entries on disk and must never collapse into each other
        // or into Nostr uploads.
        let is_local = t.is_local();
        let unknown = t.duration_secs == 0 && t.title == super::UNTITLED_TRACK;
        let key = if is_local {
            (
                true,
                t.id.clone(),
                String::new(),
                String::new(),
                t.duration_secs,
            )
        } else {
            (
                false,
                artist_key(&t.artist),
                normalize_key_part(t.album.as_deref().unwrap_or_default()),
                if unknown {
                    t.id.clone()
                } else {
                    normalize_key_part(&t.title)
                },
                t.duration_secs,
            )
        };
        let at = *group_of.entry(key).or_insert(groups.len());
        if at == groups.len() {
            groups.push(Vec::new());
        }
        groups[at].push(t);
    }

    let mut merged = Vec::with_capacity(groups.len());
    let mut aliases = HashMap::new();
    for (at, mut copies) in groups.into_iter().enumerate() {
        copies.sort_by(|a, b| rank(b).cmp(&rank(a)).then_with(|| a.id.cmp(&b.id)));
        for copy in &copies {
            aliases.insert(copy.canonical_key(), at);
            aliases.insert(copy.id.clone(), at);
        }
        let mut copies = copies.into_iter();
        let Some(mut kept) = copies.next() else {
            continue;
        };
        for copy in copies {
            kept.cover_url = kept.cover_url.or(copy.cover_url);
            kept.album_ref = kept.album_ref.or(copy.album_ref);
            kept.track_number = kept.track_number.or(copy.track_number);
            for url in copy.audio_urls {
                if !kept.audio_urls.contains(&url) {
                    kept.audio_urls.push(url);
                }
            }
        }
        merged.push(kept);
    }
    (merged, aliases)
}
