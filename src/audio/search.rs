//! Fast, ranked, grouped audio search across Artists, Albums, and Tracks.
//!
//! Combines SQLite FTS5 prefix indexing (`unicode61 remove_diacritics 2`) with multi-token
//! relevance ranking so queries spanning artist + album + title + genre (e.g. `"pink dark"`)
//! return instant grouped results even on large local MP3/FLAC collections.

use std::collections::{HashMap, HashSet};

use super::AudioTrack;
use super::catalog_db::{AlbumSummary, ArtistSummary, AudioCatalogSnapshot, AudioSourceFilter};

/// Which result bucket the user is viewing while searching.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AudioSearchScope {
    #[default]
    All,
    Artists,
    Albums,
    Tracks,
}

/// Grouped, relevance-ranked search results ready for instant UI rendering.
#[derive(Clone, Debug, Default)]
pub struct AudioSearchResults {
    pub query: String,
    pub source: AudioSourceFilter,
    pub artists: Vec<ArtistSummary>,
    pub albums: Vec<AlbumSummary>,
    pub tracks: Vec<AudioTrack>,
}

impl AudioSearchResults {
    pub fn is_empty(&self) -> bool {
        self.artists.is_empty() && self.albums.is_empty() && self.tracks.is_empty()
    }
}

/// Splits user input into normalized alphanumeric/Unicode search tokens.
pub fn tokenize_query(raw: &str) -> Vec<String> {
    raw.split(|c: char| !c.is_alphanumeric() && c != '\'')
        .map(|part| part.trim_matches('\'').to_lowercase())
        .filter(|part| !part.is_empty())
        .collect()
}

/// Builds a safe SQLite FTS5 prefix query (e.g. `"pink"* "floyd"*`), escaping quotes so
/// arbitrary user input never triggers an FTS5 syntax error.
pub fn build_fts_query(raw: &str) -> Option<String> {
    let tokens = tokenize_query(raw);
    if tokens.is_empty() {
        return None;
    }
    let clauses: Vec<String> = tokens
        .into_iter()
        .map(|tok| {
            let escaped = tok.replace('"', "\"\"");
            format!("\"{escaped}\"*")
        })
        .collect();
    Some(clauses.join(" "))
}

/// Scores how well `haystack` matches the full query and individual tokens.
/// Higher is better; `0` means no match.
fn field_match_score(haystack_lower: &str, full_query: &str, tokens: &[String]) -> u32 {
    if haystack_lower.is_empty() {
        return 0;
    }
    if haystack_lower == full_query {
        return 1000;
    }
    if haystack_lower.starts_with(full_query) {
        return 750;
    }
    if haystack_lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word.starts_with(full_query))
    {
        return 600;
    }
    if haystack_lower.contains(full_query) {
        return 450;
    }
    let mut score = 0u32;
    for tok in tokens {
        if haystack_lower == tok {
            score += 200;
        } else if haystack_lower.starts_with(tok.as_str()) {
            score += 150;
        } else if haystack_lower
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| word.starts_with(tok.as_str()))
        {
            score += 110;
        } else if haystack_lower.contains(tok.as_str()) {
            score += 60;
        }
    }
    score
}

fn token_matches_word(word: &str, token: &str) -> bool {
    if token.chars().count() <= 2 {
        word.starts_with(token)
    } else {
        word.contains(token)
    }
}

/// Ensures every query token matches a distinct word across `fields`, so a query like `"band b"`
/// cannot satisfy both `"band"` and `"b"` against the single word `"band"` in `"Band A"`.
fn all_tokens_match(fields: &[&str], tokens: &[String]) -> bool {
    let words: Vec<&str> = fields
        .iter()
        .flat_map(|f| f.split(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .collect();
    if words.len() < tokens.len() {
        return false;
    }
    // Sort longer (more selective) tokens first so greedy/backtracking assignment stays instant.
    let mut order: Vec<&str> = tokens.iter().map(String::as_str).collect();
    order.sort_by_key(|t| std::cmp::Reverse(t.len()));
    let mut used = vec![false; words.len()];

    fn assign(idx: usize, tokens: &[&str], words: &[&str], used: &mut [bool]) -> bool {
        let Some(&tok) = tokens.get(idx) else {
            return true;
        };
        for (w_idx, &word) in words.iter().enumerate() {
            if !used[w_idx] && token_matches_word(word, tok) {
                used[w_idx] = true;
                if assign(idx + 1, tokens, words, used) {
                    return true;
                }
                used[w_idx] = false;
            }
        }
        false
    }

    assign(0, &order, &words, &mut used)
}

/// Runs grouped, ranked search over `snapshot`, optionally boosted by SQLite FTS5 BM25 hits
/// (`fts_keys`, which also handle diacritic-insensitive matches like `grab` → `Gràb`).
pub fn search_catalog(
    snapshot: &AudioCatalogSnapshot,
    fts_keys: Option<&[String]>,
    query: &str,
    source: AudioSourceFilter,
) -> AudioSearchResults {
    let trimmed = query.trim();
    let full_lower = trimmed.to_lowercase();
    let tokens = tokenize_query(trimmed);

    if trimmed.is_empty() || tokens.is_empty() {
        return AudioSearchResults {
            query: trimmed.to_owned(),
            source,
            ..Default::default()
        };
    }

    let fts_rank: HashMap<&str, usize> = fts_keys
        .unwrap_or(&[])
        .iter()
        .enumerate()
        .map(|(idx, key)| (key.as_str(), idx))
        .collect();

    // Track matching: combine FTS5 hits (handles diacritics & fast indexed prefix search)
    // with multi-token substring fallback across title/artist/album_artist/album/tags/year/format.
    let mut scored_tracks: Vec<(u32, usize)> = Vec::new();
    let mut matched_artist_keys_from_fts: HashSet<String> = HashSet::new();
    let mut matched_album_keys_from_fts: HashSet<String> = HashSet::new();

    for (idx, track) in snapshot.tracks.iter().enumerate() {
        if !source.matches_track(track) {
            continue;
        }
        let ckey = track.canonical_key();
        let fts_pos = fts_rank.get(ckey.as_str()).copied();

        let title_l = track.title.to_lowercase();
        let artist_l = track.artist.to_lowercase();
        let album_artist_l = track
            .album_artist
            .as_deref()
            .unwrap_or_default()
            .to_lowercase();
        let album_l = track.album.as_deref().unwrap_or_default().to_lowercase();
        let tags_l = track.tags.join(" ").to_lowercase();
        let format_l = track.format.as_deref().unwrap_or_default().to_lowercase();
        let year_l = track.released.as_deref().unwrap_or_default().to_lowercase();

        let fields = [
            title_l.as_str(),
            artist_l.as_str(),
            album_artist_l.as_str(),
            album_l.as_str(),
            tags_l.as_str(),
            format_l.as_str(),
            year_l.as_str(),
        ];

        let lexical_match = all_tokens_match(&fields, &tokens);
        if fts_pos.is_none() && !lexical_match {
            continue;
        }

        if fts_pos.is_some() {
            matched_artist_keys_from_fts.insert(super::merge::artist_key(&track.artist));
            if let Some(akey) = snapshot.album_key_for_track(track) {
                matched_album_keys_from_fts.insert(akey.to_owned());
            }
        }

        let mut score = field_match_score(&title_l, &full_lower, &tokens) * 3
            + field_match_score(&artist_l, &full_lower, &tokens) * 2
            + field_match_score(&album_artist_l, &full_lower, &tokens)
            + field_match_score(&album_l, &full_lower, &tokens) * 2
            + field_match_score(&tags_l, &full_lower, &tokens);

        if let Some(pos) = fts_pos {
            // Boost top FTS5 BM25 hits so diacritic-folded & high-relevance hits float up.
            score += 300u32.saturating_sub(pos.min(300) as u32);
        }

        scored_tracks.push((score, idx));
    }

    scored_tracks.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| {
                snapshot.tracks[b.1]
                    .published_at
                    .cmp(&snapshot.tracks[a.1].published_at)
            })
            .then_with(|| snapshot.tracks[a.1].title.cmp(&snapshot.tracks[b.1].title))
    });
    let tracks: Vec<AudioTrack> = scored_tracks
        .into_iter()
        .map(|(_, idx)| snapshot.tracks[idx].clone())
        .collect();

    // Artist matching: rank exact/prefix/word-prefix/substring on artist name, plus FTS diacritic hits.
    let mut scored_artists: Vec<(u32, usize)> = Vec::new();
    for (idx, artist) in snapshot.artists.iter().enumerate() {
        if !source.matches_flags(artist.has_local, artist.has_nostr) {
            continue;
        }
        let name_l = artist.name.to_lowercase();
        let lexical = all_tokens_match(&[name_l.as_str()], &tokens);
        let from_fts = matched_artist_keys_from_fts.contains(&artist.key);
        if !lexical && !from_fts {
            continue;
        }
        let mut score = field_match_score(&name_l, &full_lower, &tokens) * 3;
        if from_fts && score == 0 {
            score = 120;
        }
        scored_artists.push((score, idx));
    }
    scored_artists.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| {
                snapshot.artists[b.1]
                    .track_count
                    .cmp(&snapshot.artists[a.1].track_count)
            })
            .then_with(|| snapshot.artists[a.1].name.cmp(&snapshot.artists[b.1].name))
    });
    let artists: Vec<ArtistSummary> = scored_artists
        .into_iter()
        .map(|(_, idx)| snapshot.artists[idx].clone())
        .collect();

    // Album matching: spans album title, artist name, and release year.
    let mut scored_albums: Vec<(u32, usize)> = Vec::new();
    for (idx, album) in snapshot.albums.iter().enumerate() {
        if !source.matches_flags(album.has_local, album.has_nostr) {
            continue;
        }
        let title_l = album.title.to_lowercase();
        let artist_l = album.artist.to_lowercase();
        let year_l = album.released.as_deref().unwrap_or_default().to_lowercase();
        let lexical = all_tokens_match(
            &[title_l.as_str(), artist_l.as_str(), year_l.as_str()],
            &tokens,
        );
        let from_fts = matched_album_keys_from_fts.contains(&album.album_key);
        if !lexical && !from_fts {
            continue;
        }
        let mut score = field_match_score(&title_l, &full_lower, &tokens) * 3
            + field_match_score(&artist_l, &full_lower, &tokens) * 2
            + field_match_score(&year_l, &full_lower, &tokens);
        if from_fts && score == 0 {
            score = 100;
        }
        scored_albums.push((score, idx));
    }
    scored_albums.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| {
                snapshot.albums[b.1]
                    .track_count
                    .cmp(&snapshot.albums[a.1].track_count)
            })
            .then_with(|| snapshot.albums[a.1].title.cmp(&snapshot.albums[b.1].title))
    });
    let albums: Vec<AlbumSummary> = scored_albums
        .into_iter()
        .map(|(_, idx)| snapshot.albums[idx].clone())
        .collect();

    AudioSearchResults {
        query: trimmed.to_owned(),
        source,
        artists,
        albums,
        tracks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::KIND_MUSIC_TRACK;
    use crate::audio::catalog_db::AudioCatalogDb;
    use crate::audio::local::LOCAL_PUBKEY;

    fn make_track(
        id: &str,
        local: bool,
        title: &str,
        artist: &str,
        album: &str,
        genre: &str,
    ) -> AudioTrack {
        AudioTrack {
            id: id.to_owned(),
            kind: if local { 0 } else { KIND_MUSIC_TRACK },
            identifier: (!local).then(|| id.to_owned()),
            pubkey: if local {
                LOCAL_PUBKEY.to_owned()
            } else {
                "aa".repeat(32)
            },
            title: title.to_owned(),
            artist: artist.to_owned(),
            album_artist: None,
            album: Some(album.to_owned()),
            album_ref: None,
            disc_number: None,
            track_number: Some(1),
            audio_urls: vec![if local {
                format!("/music/{id}.flac")
            } else {
                format!("https://cdn.example/{id}.mp3")
            }],
            cover_url: None,
            duration_secs: 200,
            format: Some(if local { "FLAC" } else { "MP3" }.to_owned()),
            released: Some("1973".to_owned()),
            tags: vec![genre.to_owned()],
            preview_only: false,
            description: String::new(),
            published_at: 100,
            client: None,
        }
    }

    #[test]
    fn fts_query_sanitizes_punctuation_and_quotes() {
        assert_eq!(
            build_fts_query("Pink Floyd: \"Dark Side\"!").as_deref(),
            Some("\"pink\"* \"floyd\"* \"dark\"* \"side\"*")
        );
        assert_eq!(build_fts_query("   ---   "), None);
    }

    #[test]
    fn grouped_search_matches_multi_token_queries_and_filters_by_source() {
        let tracks = vec![
            make_track(
                "file:/music/time.flac",
                true,
                "Time",
                "Pink Floyd",
                "The Dark Side of the Moon",
                "Progressive Rock",
            ),
            make_track(
                "file:/music/money.flac",
                true,
                "Money",
                "Pink Floyd",
                "The Dark Side of the Moon",
                "Progressive Rock",
            ),
            make_track(
                "nostr-1",
                false,
                "Midnight Time",
                "Nostr Synth",
                "Neon Nights",
                "Synthwave",
            ),
        ];
        let snap = AudioCatalogSnapshot::build(tracks, Vec::new());

        // Cross-field multi-token query matches album + artist.
        let res = search_catalog(&snap, None, "pink dark", AudioSourceFilter::All);
        assert_eq!(res.albums.len(), 1);
        assert_eq!(res.albums[0].title, "The Dark Side of the Moon");
        assert_eq!(res.tracks.len(), 2);

        // Exact title match ranks above substring match.
        let time_res = search_catalog(&snap, None, "time", AudioSourceFilter::All);
        assert_eq!(time_res.tracks.len(), 2);
        assert_eq!(time_res.tracks[0].title, "Time");

        // Source filter cleanly isolates Local vs Nostr.
        let local_only = search_catalog(&snap, None, "time", AudioSourceFilter::Local);
        assert_eq!(local_only.tracks.len(), 1);
        assert!(local_only.tracks[0].is_local());

        let nostr_only = search_catalog(&snap, None, "time", AudioSourceFilter::Nostr);
        assert_eq!(nostr_only.tracks.len(), 1);
        assert!(!nostr_only.tracks[0].is_local());
    }

    #[test]
    fn sqlite_fts5_finds_diacritic_folded_tracks() {
        let mut db = AudioCatalogDb::open_in_memory().unwrap();
        let t = make_track(
            "file:/music/waidler.flac",
            true,
            "Waidler",
            "Gràb",
            "Kremess",
            "Metal",
        );
        db.upsert_tracks(&[t]).unwrap();
        let snap = db.snapshot().unwrap();
        let fts_keys = db
            .search_fts("grab", AudioSourceFilter::All, 50)
            .expect("fts query");
        assert_eq!(fts_keys.len(), 1);

        let res = search_catalog(&snap, Some(&fts_keys), "grab", AudioSourceFilter::All);
        assert_eq!(res.tracks.len(), 1);
        assert_eq!(res.artists.len(), 1);
        assert_eq!(res.artists[0].name, "Gràb");
    }
}
