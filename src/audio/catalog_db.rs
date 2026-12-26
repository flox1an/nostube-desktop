//! Local SQLite Audio Catalog Index (`audio_catalog.sqlite`).
//!
//! Because Nostr relays cannot filter by multi-letter tags (`artist`, `album`), we ingest
//! `kind 36787`, `kind 31337`, and `kind 34139` release events into a normalized local SQLite
//! index and serve instant Artist, Album, and Track queries & filtering directly from disk.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{Connection, params};

use super::{AudioAlbumEvent, AudioTrack};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlbumSummary {
    /// `34139:<pubkey>:<d>` for explicit album events or `virtual:<pubkey>:<album_norm>`.
    pub album_key: String,
    pub pubkey: String,
    pub title: String,
    pub artist: String,
    pub cover_url: Option<String>,
    pub released: Option<String>,
    pub release_type: String,
    pub description: String,
    pub track_count: usize,
    pub total_duration_secs: u64,
    pub published_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtistSummary {
    pub pubkey: String,
    pub name: String,
    pub cover_url: Option<String>,
    pub track_count: usize,
    pub album_count: usize,
    pub latest_published_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlbumDetail {
    pub album: AlbumSummary,
    pub tracks: Vec<AudioTrack>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtistDetail {
    pub artist: ArtistSummary,
    pub albums: Vec<AlbumSummary>,
    pub tracks: Vec<AudioTrack>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CatalogCounts {
    pub tracks: usize,
    pub albums: usize,
    pub artists: usize,
}

pub fn normalize_key_part(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

pub fn virtual_album_key(pubkey: &str, album_title: &str) -> String {
    format!(
        "virtual:{}:{}",
        pubkey.trim().to_ascii_lowercase(),
        normalize_key_part(album_title)
    )
}

pub struct AudioCatalogDb {
    conn: Connection,
}

impl AudioCatalogDb {
    pub fn default_path() -> PathBuf {
        crate::paths::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("audio_catalog.sqlite")
    }

    pub fn open_default() -> Result<Self> {
        Self::open(&Self::default_path())
    }

    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)
            .with_context(|| format!("failed to open audio catalog at {}", path.display()))?;
        let db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    fn init_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;

             CREATE TABLE IF NOT EXISTS audio_tracks (
                 canonical_key TEXT PRIMARY KEY,
                 id TEXT NOT NULL,
                 kind INTEGER NOT NULL,
                 identifier TEXT,
                 pubkey TEXT NOT NULL,
                 title TEXT NOT NULL,
                 artist TEXT NOT NULL,
                 artist_norm TEXT NOT NULL,
                 album TEXT,
                 album_norm TEXT,
                 album_ref TEXT,
                 track_number INTEGER,
                 audio_urls_json TEXT NOT NULL,
                 cover_url TEXT,
                 duration_secs INTEGER NOT NULL,
                 format TEXT,
                 released TEXT,
                 tags_json TEXT NOT NULL,
                 preview_only INTEGER NOT NULL,
                 description TEXT NOT NULL,
                 published_at INTEGER NOT NULL,
                 client TEXT
             );

             CREATE INDEX IF NOT EXISTS idx_audio_tracks_pubkey ON audio_tracks(pubkey);
             CREATE INDEX IF NOT EXISTS idx_audio_tracks_album_ref ON audio_tracks(album_ref);
             CREATE INDEX IF NOT EXISTS idx_audio_tracks_pubkey_album ON audio_tracks(pubkey, album_norm);
             CREATE INDEX IF NOT EXISTS idx_audio_tracks_published ON audio_tracks(published_at DESC);

             CREATE TABLE IF NOT EXISTS audio_albums (
                 album_key TEXT PRIMARY KEY,
                 event_id TEXT NOT NULL,
                 pubkey TEXT NOT NULL,
                 identifier TEXT NOT NULL,
                 title TEXT NOT NULL,
                 title_norm TEXT NOT NULL,
                 artist TEXT NOT NULL,
                 cover_url TEXT,
                 released TEXT,
                 release_type TEXT NOT NULL,
                 description TEXT NOT NULL,
                 track_refs_json TEXT NOT NULL,
                 published_at INTEGER NOT NULL
             );

             CREATE INDEX IF NOT EXISTS idx_audio_albums_pubkey ON audio_albums(pubkey);
             CREATE INDEX IF NOT EXISTS idx_audio_albums_published ON audio_albums(published_at DESC);",
        )?;
        Ok(())
    }

    pub fn upsert_tracks(&mut self, tracks: &[AudioTrack]) -> Result<()> {
        if tracks.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO audio_tracks (
                     canonical_key, id, kind, identifier, pubkey, title, artist, artist_norm,
                     album, album_norm, album_ref, track_number, audio_urls_json, cover_url,
                     duration_secs, format, released, tags_json, preview_only, description,
                     published_at, client
                 ) VALUES (
                     ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                     ?9, ?10, ?11, ?12, ?13, ?14,
                     ?15, ?16, ?17, ?18, ?19, ?20,
                     ?21, ?22
                 )
                 ON CONFLICT(canonical_key) DO UPDATE SET
                     id = excluded.id,
                     kind = excluded.kind,
                     identifier = excluded.identifier,
                     pubkey = excluded.pubkey,
                     title = excluded.title,
                     artist = excluded.artist,
                     artist_norm = excluded.artist_norm,
                     album = excluded.album,
                     album_norm = excluded.album_norm,
                     album_ref = excluded.album_ref,
                     track_number = excluded.track_number,
                     audio_urls_json = excluded.audio_urls_json,
                     cover_url = excluded.cover_url,
                     duration_secs = excluded.duration_secs,
                     format = excluded.format,
                     released = excluded.released,
                     tags_json = excluded.tags_json,
                     preview_only = excluded.preview_only,
                     description = excluded.description,
                     published_at = excluded.published_at,
                     client = excluded.client
                 WHERE excluded.published_at >= audio_tracks.published_at",
            )?;
            for t in tracks {
                let key = t.canonical_key();
                let pk = t.pubkey.to_ascii_lowercase();
                let artist_norm = normalize_key_part(&t.artist);
                let album_norm = t
                    .album
                    .as_deref()
                    .map(normalize_key_part)
                    .filter(|s| !s.is_empty());
                let urls_json = serde_json::to_string(&t.audio_urls)?;
                let tags_json = serde_json::to_string(&t.tags)?;
                stmt.execute(params![
                    key,
                    t.id,
                    i64::from(t.kind),
                    t.identifier,
                    pk,
                    t.title,
                    t.artist,
                    artist_norm,
                    t.album,
                    album_norm,
                    t.album_ref,
                    t.track_number.map(i64::from),
                    urls_json,
                    t.cover_url,
                    t.duration_secs as i64,
                    t.format,
                    t.released,
                    tags_json,
                    i64::from(t.preview_only),
                    t.description,
                    t.published_at as i64,
                    t.client,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_albums(&mut self, albums: &[AudioAlbumEvent]) -> Result<()> {
        if albums.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO audio_albums (
                     album_key, event_id, pubkey, identifier, title, title_norm, artist,
                     cover_url, released, release_type, description, track_refs_json, published_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT(album_key) DO UPDATE SET
                     event_id = excluded.event_id,
                     title = excluded.title,
                     title_norm = excluded.title_norm,
                     artist = excluded.artist,
                     cover_url = excluded.cover_url,
                     released = excluded.released,
                     release_type = excluded.release_type,
                     description = excluded.description,
                     track_refs_json = excluded.track_refs_json,
                     published_at = excluded.published_at
                 WHERE excluded.published_at >= audio_albums.published_at",
            )?;
            for a in albums {
                let key = a.address();
                let pk = a.pubkey.to_ascii_lowercase();
                let title_norm = normalize_key_part(&a.title);
                let refs_json = serde_json::to_string(&a.track_refs)?;
                stmt.execute(params![
                    key,
                    a.event_id,
                    pk,
                    a.identifier,
                    a.title,
                    title_norm,
                    a.artist,
                    a.cover_url,
                    a.released,
                    a.release_type,
                    a.description,
                    refs_json,
                    a.published_at as i64,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    fn load_all_tracks(&self) -> Result<Vec<AudioTrack>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, identifier, pubkey, title, artist, album, album_ref, track_number,
                    audio_urls_json, cover_url, duration_secs, format, released, tags_json,
                    preview_only, description, published_at, client
             FROM audio_tracks
             ORDER BY published_at DESC, id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let urls_json: String = row.get(9)?;
            let tags_json: String = row.get(14)?;
            let track_num: Option<i64> = row.get(8)?;
            let preview_i: i64 = row.get(15)?;
            Ok(AudioTrack {
                id: row.get(0)?,
                kind: row.get::<_, i64>(1)?.max(0) as u16,
                identifier: row.get(2)?,
                pubkey: row.get(3)?,
                title: row.get(4)?,
                artist: row.get(5)?,
                album: row.get(6)?,
                album_ref: row.get(7)?,
                track_number: track_num.and_then(|n| u32::try_from(n).ok()),
                audio_urls: serde_json::from_str(&urls_json).unwrap_or_default(),
                cover_url: row.get(10)?,
                duration_secs: row.get::<_, i64>(11)?.max(0) as u64,
                format: row.get(12)?,
                released: row.get(13)?,
                tags: serde_json::from_str(&tags_json).unwrap_or_default(),
                preview_only: preview_i != 0,
                description: row.get(16)?,
                published_at: row.get::<_, i64>(17)?.max(0) as u64,
                client: row.get(18)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    fn load_all_album_events(&self) -> Result<Vec<AudioAlbumEvent>> {
        let mut stmt = self.conn.prepare(
            "SELECT event_id, pubkey, identifier, title, artist, cover_url, released,
                    release_type, description, track_refs_json, published_at
             FROM audio_albums
             ORDER BY published_at DESC, event_id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let refs_json: String = row.get(9)?;
            Ok(AudioAlbumEvent {
                event_id: row.get(0)?,
                pubkey: row.get(1)?,
                identifier: row.get(2)?,
                title: row.get(3)?,
                artist: row.get(4)?,
                cover_url: row.get(5)?,
                released: row.get(6)?,
                release_type: row.get(7)?,
                description: row.get(8)?,
                track_refs: serde_json::from_str(&refs_json).unwrap_or_default(),
                published_at: row.get::<_, i64>(10)?.max(0) as u64,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Builds a complete in-memory snapshot of tracks, merged albums (explicit `34139` + virtual
    /// `(pubkey, album)` groupings), and aggregated artists from SQLite.
    pub fn snapshot(&self) -> Result<AudioCatalogSnapshot> {
        let tracks = self.load_all_tracks()?;
        let album_events = self.load_all_album_events()?;
        Ok(AudioCatalogSnapshot::build(tracks, album_events))
    }
}

/// Fast in-memory view built from SQLite for instant filtering & Artist/Album navigation.
#[derive(Clone, Debug, Default)]
pub struct AudioCatalogSnapshot {
    pub tracks: Vec<AudioTrack>,
    pub albums: Vec<AlbumSummary>,
    pub artists: Vec<ArtistSummary>,
    album_tracks: HashMap<String, Vec<AudioTrack>>,
    track_to_album: HashMap<String, String>,
}

impl AudioCatalogSnapshot {
    pub fn build(tracks: Vec<AudioTrack>, album_events: Vec<AudioAlbumEvent>) -> Self {
        let track_by_coord: HashMap<String, &AudioTrack> =
            tracks.iter().map(|t| (t.canonical_key(), t)).collect();

        let mut album_tracks: HashMap<String, Vec<AudioTrack>> = HashMap::new();
        let mut track_to_album: HashMap<String, String> = HashMap::new();
        let mut albums_by_key: HashMap<String, AlbumSummary> = HashMap::new();
        // Maps `(pubkey, title_norm)` -> explicit `34139:...` album_key so tracks with matching
        // `album` name join the explicit album rather than creating a duplicate virtual album.
        let mut explicit_by_name: HashMap<(String, String), String> = HashMap::new();

        // 1. Seed explicit `kind 34139` albums first (preserving their track order!).
        for ev in &album_events {
            let key = ev.address();
            let pk = ev.pubkey.to_ascii_lowercase();
            let title_norm = normalize_key_part(&ev.title);
            explicit_by_name
                .entry((pk.clone(), title_norm))
                .or_insert_with(|| key.clone());

            let mut ordered = Vec::new();
            let mut seen_ids = HashSet::new();
            for coord in &ev.track_refs {
                if let Some(&track) = track_by_coord.get(coord)
                    && seen_ids.insert(track.id.clone())
                {
                    ordered.push(track.clone());
                    track_to_album
                        .entry(track.id.clone())
                        .or_insert_with(|| key.clone());
                }
            }
            let cover = ev
                .cover_url
                .clone()
                .or_else(|| ordered.iter().find_map(|t| t.cover_url.clone()));
            let summary = AlbumSummary {
                album_key: key.clone(),
                pubkey: pk,
                title: ev.title.clone(),
                artist: ev.artist.clone(),
                cover_url: cover,
                released: ev.released.clone(),
                release_type: ev.release_type.clone(),
                description: ev.description.clone(),
                track_count: ordered.len(),
                total_duration_secs: ordered.iter().map(|t| t.duration_secs).sum(),
                published_at: ev.published_at,
            };
            albums_by_key.insert(key.clone(), summary);
            album_tracks.insert(key, ordered);
        }

        // 2. Attach tracks via `album_ref` or `(pubkey, album)` to explicit or virtual albums.
        for track in &tracks {
            let pk = track.pubkey.to_ascii_lowercase();
            let target_key = if let Some(aref) = track.album_ref.as_deref()
                && albums_by_key.contains_key(aref)
            {
                Some(aref.to_owned())
            } else if let Some(album_name) = track.album.as_deref().filter(|s| !s.trim().is_empty())
            {
                let norm = normalize_key_part(album_name);
                if let Some(existing_key) = explicit_by_name.get(&(pk.clone(), norm.clone())) {
                    Some(existing_key.clone())
                } else {
                    let vkey = virtual_album_key(&pk, album_name);
                    albums_by_key
                        .entry(vkey.clone())
                        .or_insert_with(|| AlbumSummary {
                            album_key: vkey.clone(),
                            pubkey: pk.clone(),
                            title: album_name.trim().to_owned(),
                            artist: track.artist.clone(),
                            cover_url: track.cover_url.clone(),
                            released: track.released.clone(),
                            release_type: "album".to_owned(),
                            description: String::new(),
                            track_count: 0,
                            total_duration_secs: 0,
                            published_at: track.published_at,
                        });
                    Some(vkey)
                }
            } else {
                None
            };

            if let Some(key) = target_key {
                track_to_album
                    .entry(track.id.clone())
                    .or_insert_with(|| key.clone());
                let list = album_tracks.entry(key.clone()).or_default();
                if !list.iter().any(|existing| existing.id == track.id) {
                    list.push(track.clone());
                }
                if let Some(summary) = albums_by_key.get_mut(&key) {
                    if summary.cover_url.is_none() {
                        summary.cover_url = track.cover_url.clone();
                    }
                    summary.published_at = summary.published_at.max(track.published_at);
                }
            }
        }

        // 3. Finalize album track ordering & counts (drop empty 34139 stubs whose tracks aren't
        //    indexed yet only if they have zero tracks AND keep non-empty albums crisp).
        let mut albums: Vec<AlbumSummary> = Vec::new();
        for (key, mut summary) in albums_by_key {
            let list = album_tracks.entry(key.clone()).or_default();
            if key.starts_with("virtual:") {
                list.sort_by(|a, b| {
                    a.track_number
                        .unwrap_or(u32::MAX)
                        .cmp(&b.track_number.unwrap_or(u32::MAX))
                        .then_with(|| a.published_at.cmp(&b.published_at))
                        .then_with(|| a.title.cmp(&b.title))
                });
            }
            if list.is_empty() {
                continue;
            }
            summary.track_count = list.len();
            summary.total_duration_secs = list.iter().map(|t| t.duration_secs).sum();
            if summary.release_type == "album" && list.len() == 1 {
                summary.release_type = "single".to_owned();
            }
            albums.push(summary);
        }
        albums.sort_by(|a, b| {
            b.published_at
                .cmp(&a.published_at)
                .then_with(|| a.title.cmp(&b.title))
        });

        // 4. Aggregate artists by canonical pubkey.
        let mut artist_tracks: HashMap<String, Vec<&AudioTrack>> = HashMap::new();
        for t in &tracks {
            artist_tracks
                .entry(t.pubkey.to_ascii_lowercase())
                .or_default()
                .push(t);
        }
        let mut artist_album_counts: HashMap<String, usize> = HashMap::new();
        for a in &albums {
            *artist_album_counts.entry(a.pubkey.clone()).or_insert(0) += 1;
        }

        let mut artists: Vec<ArtistSummary> = artist_tracks
            .into_iter()
            .map(|(pubkey, list)| {
                // Pick the most frequent artist display name for this pubkey.
                let mut name_counts: HashMap<&str, usize> = HashMap::new();
                for t in &list {
                    *name_counts.entry(t.artist.trim()).or_insert(0) += 1;
                }
                let name = name_counts
                    .into_iter()
                    .max_by_key(|(_, c)| *c)
                    .map(|(n, _)| n.to_owned())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| crate::short_pubkey(&pubkey));
                let cover_url = list.iter().find_map(|t| t.cover_url.clone());
                let latest_published_at = list.iter().map(|t| t.published_at).max().unwrap_or(0);
                let album_count = artist_album_counts.get(&pubkey).copied().unwrap_or(0);
                ArtistSummary {
                    pubkey,
                    name,
                    cover_url,
                    track_count: list.len(),
                    album_count,
                    latest_published_at,
                }
            })
            .collect();
        artists.sort_by(|a, b| {
            b.track_count
                .cmp(&a.track_count)
                .then_with(|| b.latest_published_at.cmp(&a.latest_published_at))
                .then_with(|| a.name.cmp(&b.name))
        });

        Self {
            tracks,
            albums,
            artists,
            album_tracks,
            track_to_album,
        }
    }

    pub fn counts(&self) -> CatalogCounts {
        CatalogCounts {
            tracks: self.tracks.len(),
            albums: self.albums.len(),
            artists: self.artists.len(),
        }
    }

    pub fn album_key_for_track(&self, track: &AudioTrack) -> Option<&str> {
        self.track_to_album.get(&track.id).map(String::as_str)
    }

    pub fn filtered_tracks(&self, query: &str) -> Vec<AudioTrack> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return self.tracks.clone();
        }
        self.tracks
            .iter()
            .filter(|t| {
                t.title.to_ascii_lowercase().contains(&q)
                    || t.artist.to_ascii_lowercase().contains(&q)
                    || t.album
                        .as_deref()
                        .is_some_and(|a| a.to_ascii_lowercase().contains(&q))
                    || t.tags
                        .iter()
                        .any(|tag| tag.to_ascii_lowercase().contains(&q))
            })
            .cloned()
            .collect()
    }

    pub fn filtered_albums(&self, query: &str) -> Vec<AlbumSummary> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return self.albums.clone();
        }
        self.albums
            .iter()
            .filter(|a| {
                a.title.to_ascii_lowercase().contains(&q)
                    || a.artist.to_ascii_lowercase().contains(&q)
            })
            .cloned()
            .collect()
    }

    pub fn filtered_artists(&self, query: &str) -> Vec<ArtistSummary> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return self.artists.clone();
        }
        self.artists
            .iter()
            .filter(|a| a.name.to_ascii_lowercase().contains(&q))
            .cloned()
            .collect()
    }

    pub fn album_detail(&self, album_key: &str) -> Option<AlbumDetail> {
        let album = self
            .albums
            .iter()
            .find(|a| a.album_key == album_key)?
            .clone();
        let tracks = self
            .album_tracks
            .get(album_key)
            .cloned()
            .unwrap_or_default();
        Some(AlbumDetail { album, tracks })
    }

    pub fn artist_detail(&self, pubkey: &str) -> Option<ArtistDetail> {
        let pk = pubkey.trim().to_ascii_lowercase();
        let artist = self.artists.iter().find(|a| a.pubkey == pk)?.clone();
        let albums = self
            .albums
            .iter()
            .filter(|a| a.pubkey == pk)
            .cloned()
            .collect();
        let tracks = self
            .tracks
            .iter()
            .filter(|t| t.pubkey.eq_ignore_ascii_case(&pk))
            .cloned()
            .collect();
        Some(ArtistDetail {
            artist,
            albums,
            tracks,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::KIND_MUSIC_TRACK;

    fn sample_track(
        id: &str,
        d: &str,
        pk: &str,
        title: &str,
        artist: &str,
        album: Option<&str>,
        album_ref: Option<&str>,
        track_number: Option<u32>,
        ts: u64,
    ) -> AudioTrack {
        AudioTrack {
            id: id.to_owned(),
            kind: KIND_MUSIC_TRACK,
            identifier: Some(d.to_owned()),
            pubkey: pk.to_owned(),
            title: title.to_owned(),
            artist: artist.to_owned(),
            album: album.map(str::to_owned),
            album_ref: album_ref.map(str::to_owned),
            track_number,
            audio_urls: vec![format!("https://cdn.example/{id}.mp3")],
            cover_url: Some("https://cdn.example/cover.jpg".to_owned()),
            duration_secs: 180,
            format: Some("MP3".to_owned()),
            released: Some("2026-01-01".to_owned()),
            tags: vec!["rock".to_owned()],
            preview_only: false,
            description: String::new(),
            published_at: ts,
            client: Some("wavlake".to_owned()),
        }
    }

    #[test]
    fn sqlite_catalog_merges_explicit_34139_and_virtual_albums_and_artists() {
        let mut db = AudioCatalogDb::open_in_memory().unwrap();
        let pk_a = "aa".repeat(32);
        let pk_b = "bb".repeat(32);
        let explicit_key = format!("34139:{pk_a}:ep-1");

        let tracks = vec![
            sample_track(
                "id1",
                "t1",
                &pk_a,
                "Song One",
                "Band A",
                Some("First EP"),
                Some(&explicit_key),
                Some(1),
                100,
            ),
            sample_track(
                "id2",
                "t2",
                &pk_a,
                "Song Two",
                "Band A",
                Some("First EP"),
                Some(&explicit_key),
                Some(2),
                110,
            ),
            sample_track(
                "id3",
                "t3",
                &pk_b,
                "Track 2",
                "Band B",
                Some("Virtual LP"),
                None,
                Some(2),
                200,
            ),
            sample_track(
                "id4",
                "t4",
                &pk_b,
                "Track 1",
                "Band B",
                Some("Virtual LP"),
                None,
                Some(1),
                210,
            ),
        ];
        let albums = vec![AudioAlbumEvent {
            event_id: "alb1".to_owned(),
            pubkey: pk_a.clone(),
            identifier: "ep-1".to_owned(),
            title: "First EP".to_owned(),
            artist: "Band A".to_owned(),
            cover_url: Some("https://cdn.example/ep1.jpg".to_owned()),
            released: Some("2026-03-01".to_owned()),
            release_type: "ep".to_owned(),
            description: "Debut EP".to_owned(),
            track_refs: vec![format!("36787:{pk_a}:t2"), format!("36787:{pk_a}:t1")],
            published_at: 120,
        }];

        db.upsert_tracks(&tracks).unwrap();
        db.upsert_albums(&albums).unwrap();
        let snap = db.snapshot().unwrap();

        assert_eq!(
            snap.counts(),
            CatalogCounts {
                tracks: 4,
                albums: 2,
                artists: 2
            }
        );

        // Explicit 34139 preserves its `a`-tag track order (t2 before t1).
        let ep = snap.album_detail(&explicit_key).expect("explicit album");
        assert_eq!(ep.album.release_type, "ep");
        assert_eq!(ep.tracks.len(), 2);
        assert_eq!(ep.tracks[0].title, "Song Two");
        assert_eq!(ep.tracks[1].title, "Song One");

        // Virtual album sorts by track_number (Track 1 before Track 2).
        let vkey = virtual_album_key(&pk_b, "Virtual LP");
        let v_album = snap.album_detail(&vkey).expect("virtual album");
        assert_eq!(v_album.tracks.len(), 2);
        assert_eq!(v_album.tracks[0].title, "Track 1");
        assert_eq!(v_album.tracks[1].title, "Track 2");

        // Artist detail exposes both albums and tracks.
        let artist_b = snap.artist_detail(&pk_b).expect("artist b");
        assert_eq!(artist_b.artist.name, "Band B");
        assert_eq!(artist_b.albums.len(), 1);
        assert_eq!(artist_b.tracks.len(), 2);

        // Filtering works locally across tracks, albums, and artists.
        assert_eq!(snap.filtered_tracks("band a").len(), 2);
        assert_eq!(snap.filtered_albums("virtual").len(), 1);
        assert_eq!(snap.filtered_artists("band b").len(), 1);
    }
}
