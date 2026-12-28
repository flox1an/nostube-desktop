//! Local SQLite Audio Catalog Index (`audio_catalog.sqlite`).
//!
//! Because Nostr relays cannot filter by multi-letter tags (`artist`, `album`), we ingest
//! `kind 36787`, `kind 31337`, and `kind 34139` release events into a normalized local SQLite
//! index and serve instant Artist, Album, and Track queries & filtering directly from disk.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{Connection, params};

use super::local::LOCAL_PUBKEY;
use super::merge::{artist_key, merge_duplicates, normalize_key_part};
use super::search::build_fts_query;
use super::{AudioAlbumEvent, AudioTrack};

/// Which audio source(s) to display in the Audio Hub and search results.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum AudioSourceFilter {
    #[default]
    All,
    Local,
    Nostr,
}

impl AudioSourceFilter {
    pub fn matches_track(self, track: &AudioTrack) -> bool {
        match self {
            Self::All => true,
            Self::Local => track.is_local(),
            Self::Nostr => !track.is_local(),
        }
    }

    pub fn matches_flags(self, has_local: bool, has_nostr: bool) -> bool {
        match self {
            Self::All => has_local || has_nostr,
            Self::Local => has_local,
            Self::Nostr => has_nostr,
        }
    }
}

/// Stored filesystem fingerprint of a scanned local audio file for incremental rescans.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalFileMeta {
    pub canonical_key: String,
    pub size: u64,
    pub mtime_secs: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlbumSummary {
    /// `34139:<pubkey>:<d>` for explicit album events or `virtual:<artist>:<album_norm>`.
    pub album_key: String,
    /// Uploader of the release (`local-file` when purely local).
    pub pubkey: String,
    pub artist_key: String,
    pub title: String,
    pub artist: String,
    pub cover_url: Option<String>,
    pub released: Option<String>,
    pub release_type: String,
    pub description: String,
    pub track_count: usize,
    pub total_duration_secs: u64,
    pub published_at: u64,
    pub has_local: bool,
    pub has_nostr: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtistSummary {
    /// See [`artist_key`].
    pub key: String,
    /// The account with the most tracks of this artist (`local-file` when purely local).
    pub pubkey: String,
    pub name: String,
    pub cover_url: Option<String>,
    pub track_count: usize,
    pub album_count: usize,
    pub latest_published_at: u64,
    pub has_local: bool,
    pub has_nostr: bool,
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

pub fn virtual_album_key(artist: &str, album_title: &str) -> String {
    format!(
        "virtual:{}:{}",
        artist_key(artist),
        normalize_key_part(album_title)
    )
}

/// The most frequent value; ties go to the smallest, so that reloading never flips it.
fn most_frequent<'a>(values: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for value in values {
        *counts.entry(value).or_insert(0) += 1;
    }
    counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(a.0)))
        .map(|(value, _)| value)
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
                 album_artist TEXT,
                 album TEXT,
                 album_norm TEXT,
                 album_ref TEXT,
                 disc_number INTEGER,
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
             CREATE INDEX IF NOT EXISTS idx_audio_tracks_artist_norm ON audio_tracks(artist_norm);
             CREATE INDEX IF NOT EXISTS idx_audio_tracks_album_norm ON audio_tracks(album_norm);
             CREATE INDEX IF NOT EXISTS idx_audio_tracks_album_ref ON audio_tracks(album_ref);
             CREATE INDEX IF NOT EXISTS idx_audio_tracks_pubkey_album ON audio_tracks(pubkey, album_norm);
             CREATE INDEX IF NOT EXISTS idx_audio_tracks_published ON audio_tracks(published_at DESC);

             CREATE TABLE IF NOT EXISTS local_files (
                 path TEXT PRIMARY KEY,
                 canonical_key TEXT NOT NULL,
                 size INTEGER NOT NULL,
                 mtime_secs INTEGER NOT NULL
             );

             CREATE INDEX IF NOT EXISTS idx_local_files_key ON local_files(canonical_key);

             CREATE VIRTUAL TABLE IF NOT EXISTS audio_tracks_fts USING fts5(
                 canonical_key UNINDEXED,
                 title,
                 artist,
                 album_artist,
                 album,
                 tags,
                 tokenize = 'unicode61 remove_diacritics 2'
             );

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
        self.migrate_columns_and_fts()?;
        Ok(())
    }

    fn migrate_columns_and_fts(&self) -> Result<()> {
        let mut stmt = self.conn.prepare("PRAGMA table_info(audio_tracks)")?;
        let cols: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .filter_map(std::result::Result::ok)
            .collect();
        if !cols.iter().any(|c| c == "album_artist") {
            self.conn
                .execute("ALTER TABLE audio_tracks ADD COLUMN album_artist TEXT", [])?;
        }
        if !cols.iter().any(|c| c == "disc_number") {
            self.conn.execute(
                "ALTER TABLE audio_tracks ADD COLUMN disc_number INTEGER",
                [],
            )?;
        }
        // Populate FTS5 index once when upgrading an existing database.
        let tracks_count: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM audio_tracks", [], |r| r.get(0))?;
        let fts_count: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM audio_tracks_fts", [], |r| r.get(0))?;
        if tracks_count > 0 && fts_count == 0 {
            self.rebuild_fts()?;
        }
        Ok(())
    }

    fn rebuild_fts(&self) -> Result<()> {
        let tracks = self.load_all_tracks()?;
        let mut del = self.conn.prepare("DELETE FROM audio_tracks_fts")?;
        del.execute([])?;
        let mut ins = self.conn.prepare(
            "INSERT INTO audio_tracks_fts (canonical_key, title, artist, album_artist, album, tags)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for t in &tracks {
            ins.execute(params![
                t.canonical_key(),
                t.title,
                t.artist,
                t.album_artist.as_deref().unwrap_or_default(),
                t.album.as_deref().unwrap_or_default(),
                t.tags.join(" "),
            ])?;
        }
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
                     album_artist, album, album_norm, album_ref, disc_number, track_number,
                     audio_urls_json, cover_url, duration_secs, format, released, tags_json,
                     preview_only, description, published_at, client
                 ) VALUES (
                     ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                     ?9, ?10, ?11, ?12, ?13, ?14,
                     ?15, ?16, ?17, ?18, ?19, ?20,
                     ?21, ?22, ?23, ?24
                 )
                 ON CONFLICT(canonical_key) DO UPDATE SET
                     id = excluded.id,
                     kind = excluded.kind,
                     identifier = excluded.identifier,
                     pubkey = excluded.pubkey,
                     title = excluded.title,
                     artist = excluded.artist,
                     artist_norm = excluded.artist_norm,
                     album_artist = excluded.album_artist,
                     album = excluded.album,
                     album_norm = excluded.album_norm,
                     album_ref = excluded.album_ref,
                     disc_number = excluded.disc_number,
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
            let mut fts_del =
                tx.prepare("DELETE FROM audio_tracks_fts WHERE canonical_key = ?1")?;
            let mut fts_ins = tx.prepare(
                "INSERT INTO audio_tracks_fts (canonical_key, title, artist, album_artist, album, tags)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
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
                let changed = stmt.execute(params![
                    key,
                    t.id,
                    i64::from(t.kind),
                    t.identifier,
                    pk,
                    t.title,
                    t.artist,
                    artist_norm,
                    t.album_artist,
                    t.album,
                    album_norm,
                    t.album_ref,
                    t.disc_number.map(i64::from),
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
                if changed > 0 {
                    fts_del.execute(params![key])?;
                    fts_ins.execute(params![
                        key,
                        t.title,
                        t.artist,
                        t.album_artist.as_deref().unwrap_or_default(),
                        t.album.as_deref().unwrap_or_default(),
                        t.tags.join(" "),
                    ])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Reads the stored `(size, mtime_secs)` fingerprint of every previously scanned local file.
    pub fn local_file_index(&self) -> Result<HashMap<String, LocalFileMeta>> {
        let mut stmt = self
            .conn
            .prepare("SELECT path, canonical_key, size, mtime_secs FROM local_files")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                LocalFileMeta {
                    canonical_key: row.get(1)?,
                    size: row.get::<_, i64>(2)?.max(0) as u64,
                    mtime_secs: row.get::<_, i64>(3)?.max(0) as u64,
                },
            ))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (path, meta) = row?;
            out.insert(path, meta);
        }
        Ok(out)
    }

    /// Unconditionally upserts scanned local tracks and their filesystem fingerprints + FTS5 rows.
    pub fn upsert_local_tracks(
        &mut self,
        tracks: &[AudioTrack],
        files: &[(String, LocalFileMeta)],
    ) -> Result<()> {
        if tracks.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO audio_tracks (
                     canonical_key, id, kind, identifier, pubkey, title, artist, artist_norm,
                     album_artist, album, album_norm, album_ref, disc_number, track_number,
                     audio_urls_json, cover_url, duration_secs, format, released, tags_json,
                     preview_only, description, published_at, client
                 ) VALUES (
                     ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                     ?9, ?10, ?11, ?12, ?13, ?14,
                     ?15, ?16, ?17, ?18, ?19, ?20,
                     ?21, ?22, ?23, ?24
                 )
                 ON CONFLICT(canonical_key) DO UPDATE SET
                     id = excluded.id,
                     title = excluded.title,
                     artist = excluded.artist,
                     artist_norm = excluded.artist_norm,
                     album_artist = excluded.album_artist,
                     album = excluded.album,
                     album_norm = excluded.album_norm,
                     disc_number = excluded.disc_number,
                     track_number = excluded.track_number,
                     audio_urls_json = excluded.audio_urls_json,
                     cover_url = excluded.cover_url,
                     duration_secs = excluded.duration_secs,
                     format = excluded.format,
                     released = excluded.released,
                     tags_json = excluded.tags_json,
                     published_at = excluded.published_at",
            )?;
            let mut file_stmt = tx.prepare(
                "INSERT INTO local_files (path, canonical_key, size, mtime_secs)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(path) DO UPDATE SET
                     canonical_key = excluded.canonical_key,
                     size = excluded.size,
                     mtime_secs = excluded.mtime_secs",
            )?;
            let mut fts_del =
                tx.prepare("DELETE FROM audio_tracks_fts WHERE canonical_key = ?1")?;
            let mut fts_ins = tx.prepare(
                "INSERT INTO audio_tracks_fts (canonical_key, title, artist, album_artist, album, tags)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for (t, (path, meta)) in tracks.iter().zip(files.iter()) {
                let key = t.canonical_key();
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
                    LOCAL_PUBKEY,
                    t.title,
                    t.artist,
                    artist_norm,
                    t.album_artist,
                    t.album,
                    album_norm,
                    t.album_ref,
                    t.disc_number.map(i64::from),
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
                file_stmt.execute(params![
                    path,
                    meta.canonical_key,
                    meta.size as i64,
                    meta.mtime_secs as i64,
                ])?;
                fts_del.execute(params![key])?;
                fts_ins.execute(params![
                    key,
                    t.title,
                    t.artist,
                    t.album_artist.as_deref().unwrap_or_default(),
                    t.album.as_deref().unwrap_or_default(),
                    t.tags.join(" "),
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Removes vanished local files from `local_files`, `audio_tracks` (local only), and FTS5.
    pub fn remove_local_files(&mut self, paths: &[String]) -> Result<usize> {
        if paths.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.transaction()?;
        let mut removed = 0usize;
        {
            let mut lookup = tx.prepare("SELECT canonical_key FROM local_files WHERE path = ?1")?;
            let mut del_file = tx.prepare("DELETE FROM local_files WHERE path = ?1")?;
            let mut del_track =
                tx.prepare("DELETE FROM audio_tracks WHERE canonical_key = ?1 AND pubkey = ?2")?;
            let mut del_fts =
                tx.prepare("DELETE FROM audio_tracks_fts WHERE canonical_key = ?1")?;
            for path in paths {
                let key: Option<String> = lookup.query_row(params![path], |r| r.get(0)).ok();
                removed += del_file.execute(params![path])?;
                if let Some(key) = key {
                    del_track.execute(params![key, LOCAL_PUBKEY])?;
                    del_fts.execute(params![key])?;
                }
            }
        }
        tx.commit()?;
        Ok(removed)
    }

    /// Indexed SQLite FTS5 prefix search returning ranked `canonical_key`s.
    pub fn search_fts(
        &self,
        query: &str,
        source: AudioSourceFilter,
        limit: usize,
    ) -> Result<Vec<String>> {
        let Some(fts_query) = build_fts_query(query) else {
            return Ok(Vec::new());
        };
        let limit = limit.max(1) as i64;
        let sql = match source {
            AudioSourceFilter::All => {
                "SELECT f.canonical_key
                 FROM audio_tracks_fts f
                 JOIN audio_tracks t ON t.canonical_key = f.canonical_key
                 WHERE audio_tracks_fts MATCH ?1 AND t.preview_only = 0
                 ORDER BY bm25(audio_tracks_fts, 10.0, 6.0, 5.0, 6.0, 2.0)
                 LIMIT ?2"
            }
            AudioSourceFilter::Local => {
                "SELECT f.canonical_key
                 FROM audio_tracks_fts f
                 JOIN audio_tracks t ON t.canonical_key = f.canonical_key
                 WHERE audio_tracks_fts MATCH ?1 AND t.preview_only = 0 AND t.pubkey = 'local-file'
                 ORDER BY bm25(audio_tracks_fts, 10.0, 6.0, 5.0, 6.0, 2.0)
                 LIMIT ?2"
            }
            AudioSourceFilter::Nostr => {
                "SELECT f.canonical_key
                 FROM audio_tracks_fts f
                 JOIN audio_tracks t ON t.canonical_key = f.canonical_key
                 WHERE audio_tracks_fts MATCH ?1 AND t.preview_only = 0 AND t.pubkey != 'local-file'
                 ORDER BY bm25(audio_tracks_fts, 10.0, 6.0, 5.0, 6.0, 2.0)
                 LIMIT ?2"
            }
        };
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map(params![fts_query, limit], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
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
            "SELECT id, kind, identifier, pubkey, title, artist, album_artist, album, album_ref,
                    disc_number, track_number, audio_urls_json, cover_url, duration_secs, format,
                    released, tags_json, preview_only, description, published_at, client
             FROM audio_tracks
             ORDER BY published_at DESC, id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let urls_json: String = row.get(11)?;
            let tags_json: String = row.get(16)?;
            let disc_num: Option<i64> = row.get(9)?;
            let track_num: Option<i64> = row.get(10)?;
            let preview_i: i64 = row.get(17)?;
            Ok(AudioTrack {
                id: row.get(0)?,
                kind: row.get::<_, i64>(1)?.max(0) as u16,
                identifier: row.get(2)?,
                pubkey: row.get(3)?,
                title: row.get(4)?,
                artist: row.get(5)?,
                album_artist: row.get(6)?,
                album: row.get(7)?,
                album_ref: row.get(8)?,
                disc_number: disc_num.and_then(|n| u32::try_from(n).ok()),
                track_number: track_num.and_then(|n| u32::try_from(n).ok()),
                audio_urls: serde_json::from_str(&urls_json).unwrap_or_default(),
                cover_url: row.get(12)?,
                duration_secs: row.get::<_, i64>(13)?.max(0) as u64,
                format: row.get(14)?,
                released: row.get(15)?,
                tags: serde_json::from_str(&tags_json).unwrap_or_default(),
                preview_only: preview_i != 0,
                description: row.get(18)?,
                published_at: row.get::<_, i64>(19)?.max(0) as u64,
                client: row.get(20)?,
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
    /// Addresses and virtual keys that another album stands for. An open album page stays
    /// valid when a reload picks a different one.
    album_aliases: HashMap<String, String>,
}

/// Extracts an ascending-sortable `(year, month, day)` key from release date strings such as
/// `"2026-04-03"`, `"2026-04"`, `"2026"`, or `"03.04.2026"`.
pub fn release_sort_key(released: Option<&str>) -> Option<(u32, u32, u32)> {
    let raw = released?.trim();
    if raw.is_empty() {
        return None;
    }
    let date_part = raw.split(['T', ' ']).next().unwrap_or(raw);
    let parts: Vec<&str> = date_part
        .split(['-', '/', '.'])
        .filter(|p| !p.is_empty())
        .collect();
    if let Some(&first) = parts.first()
        && first.len() == 4
        && let Ok(year) = first.parse::<u32>()
        && (1000..=2999).contains(&year)
    {
        let month = parts
            .get(1)
            .and_then(|p| p.parse::<u32>().ok())
            .filter(|&m| (1..=12).contains(&m))
            .unwrap_or(0);
        let day = parts
            .get(2)
            .and_then(|p| p.parse::<u32>().ok())
            .filter(|&d| (1..=31).contains(&d))
            .unwrap_or(0);
        return Some((year, month, day));
    }
    if parts.len() == 3
        && parts[2].len() == 4
        && let Ok(year) = parts[2].parse::<u32>()
        && (1000..=2999).contains(&year)
    {
        let day = parts[0]
            .parse::<u32>()
            .ok()
            .filter(|&d| (1..=31).contains(&d))
            .unwrap_or(0);
        let month = parts[1]
            .parse::<u32>()
            .ok()
            .filter(|&m| (1..=12).contains(&m))
            .unwrap_or(0);
        return Some((year, month, day));
    }
    for win in raw.as_bytes().windows(4) {
        if win.iter().all(u8::is_ascii_digit)
            && let Ok(s) = std::str::from_utf8(win)
            && let Ok(year) = s.parse::<u32>()
            && (1000..=2999).contains(&year)
        {
            return Some((year, 0, 0));
        }
    }
    None
}

impl AudioCatalogSnapshot {
    pub fn build(mut tracks: Vec<AudioTrack>, album_events: Vec<AudioAlbumEvent>) -> Self {
        tracks.retain(|t| !t.is_preview());
        let (tracks, aliases) = merge_duplicates(tracks);

        let mut album_tracks: HashMap<String, Vec<AudioTrack>> = HashMap::new();
        let mut track_to_album: HashMap<String, String> = HashMap::new();
        let mut albums_by_key: HashMap<String, AlbumSummary> = HashMap::new();
        // The same release published by several accounts is one album. These map its name, and
        // each publisher's address and `(pubkey, title)`, to the album that stands for it.
        let mut explicit_by_name: HashMap<(String, String), String> = HashMap::new();
        let mut explicit_by_uploader: HashMap<(String, String), String> = HashMap::new();
        let mut explicit_by_address: HashMap<String, String> = HashMap::new();

        // 1. Seed explicit `kind 34139` albums first (preserving their track order!). The
        //    most complete copy goes first.
        let resolved = |ev: &AudioAlbumEvent| {
            ev.track_refs
                .iter()
                .filter(|coord| aliases.contains_key(*coord))
                .count()
        };
        let mut events: Vec<&AudioAlbumEvent> = album_events.iter().collect();
        events.sort_by_key(|ev| std::cmp::Reverse(resolved(ev)));
        for ev in events {
            let pk = ev.pubkey.to_ascii_lowercase();
            let title_norm = normalize_key_part(&ev.title);
            let refs: Vec<&AudioTrack> = ev
                .track_refs
                .iter()
                .filter_map(|coord| aliases.get(coord).map(|&at| &tracks[at]))
                .collect();
            // Without an `artist` tag the event only names its uploader.
            let artist = match refs.first() {
                Some(track) if ev.artist == crate::short_pubkey(&pk) => track.artist.clone(),
                _ => ev.artist.clone(),
            };
            // Some publishers put their own npub into the `artist` tag.
            let artist = match refs.first() {
                Some(track) if artist.starts_with("npub1") => track.artist.clone(),
                _ => artist,
            };
            let akey = artist_key(&artist);
            let key = explicit_by_name
                .entry((akey.clone(), title_norm.clone()))
                .or_insert_with(|| ev.address())
                .clone();
            explicit_by_uploader
                .entry((pk.clone(), title_norm))
                .or_insert_with(|| key.clone());
            explicit_by_address.insert(ev.address(), key.clone());

            let summary = albums_by_key
                .entry(key.clone())
                .or_insert_with(|| AlbumSummary {
                    album_key: key.clone(),
                    pubkey: pk,
                    artist_key: akey,
                    title: ev.title.clone(),
                    artist,
                    cover_url: ev.cover_url.clone(),
                    released: ev.released.clone(),
                    release_type: ev.release_type.clone(),
                    description: ev.description.clone(),
                    track_count: 0,
                    total_duration_secs: 0,
                    published_at: ev.published_at,
                    has_local: false,
                    has_nostr: true,
                });
            let list = album_tracks.entry(key.clone()).or_default();
            for track in refs {
                track_to_album
                    .entry(track.id.clone())
                    .or_insert_with(|| key.clone());
                if !list.iter().any(|existing| existing.id == track.id) {
                    list.push(track.clone());
                }
                if summary.cover_url.is_none() {
                    summary.cover_url = track.cover_url.clone();
                }
                if summary.released.is_none() {
                    summary.released = track.released.clone();
                }
            }
        }

        // One uploader, album name and cover but several artists is a compilation: it goes
        // under its most frequent artist instead of falling apart.
        let compilation_of = |track: &AudioTrack| {
            Some((
                track.pubkey.to_ascii_lowercase(),
                normalize_key_part(track.album.as_deref()?),
                track.cover_url.clone()?,
            ))
        };
        let mut compilation_artists: HashMap<(String, String, String), Vec<&str>> = HashMap::new();
        for track in &tracks {
            if let Some(key) = compilation_of(track) {
                compilation_artists
                    .entry(key)
                    .or_default()
                    .push(&track.artist);
            }
        }
        let mut album_aliases = explicit_by_address.clone();

        // 2. Attach tracks via `album_ref` or `(album_artist, album)` to explicit or virtual albums.
        for track in &tracks {
            let pk = track.pubkey.to_ascii_lowercase();
            let group_artist = track.effective_album_artist();
            let akey = artist_key(group_artist);
            let target_key = if let Some(key) = track
                .album_ref
                .as_deref()
                .and_then(|aref| explicit_by_address.get(aref))
            {
                Some(key.clone())
            } else if let Some(album_name) = track.album.as_deref().filter(|s| !s.trim().is_empty())
            {
                let norm = normalize_key_part(album_name);
                // The uploader's album of that name may be another artist's: it has to
                // share the cover, or be a compilation.
                let own_upload = explicit_by_uploader
                    .get(&(pk.clone(), norm.clone()))
                    .filter(|key| {
                        albums_by_key.get(*key).is_some_and(|album| {
                            album.artist_key == "various artists"
                                || (album.cover_url.is_some() && album.cover_url == track.cover_url)
                        })
                    });
                let artist = if track.album_artist.is_some() {
                    group_artist.to_owned()
                } else {
                    compilation_of(track)
                        .and_then(|key| compilation_artists.get(&key))
                        .and_then(|names| most_frequent(names.iter().copied()))
                        .unwrap_or(group_artist)
                        .to_owned()
                };
                if let Some(existing_key) = explicit_by_name
                    .get(&(artist_key(&artist), norm.clone()))
                    .or_else(|| explicit_by_name.get(&(akey.clone(), norm.clone())))
                    .or(own_upload)
                {
                    album_aliases.insert(
                        virtual_album_key(group_artist, album_name),
                        existing_key.clone(),
                    );
                    Some(existing_key.clone())
                } else {
                    let vkey = virtual_album_key(&artist, album_name);
                    albums_by_key
                        .entry(vkey.clone())
                        .or_insert_with(|| AlbumSummary {
                            album_key: vkey.clone(),
                            pubkey: pk.clone(),
                            artist_key: artist_key(&artist),
                            title: album_name.trim().to_owned(),
                            artist: artist.clone(),
                            cover_url: track.cover_url.clone(),
                            released: track.released.clone(),
                            release_type: "album".to_owned(),
                            description: String::new(),
                            track_count: 0,
                            total_duration_secs: 0,
                            published_at: track.published_at,
                            has_local: false,
                            has_nostr: false,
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
                    if summary.released.is_none() {
                        summary.released = track.released.clone();
                    }
                    summary.published_at = summary.published_at.max(track.published_at);
                    if track.is_local() {
                        summary.has_local = true;
                    } else {
                        summary.has_nostr = true;
                    }
                }
            }
        }

        // A merged copy can still be the one that plays, e.g. from an author's profile.
        for (alias, &at) in &aliases {
            if let Some(key) = track_to_album.get(&tracks[at].id).cloned() {
                track_to_album.entry(alias.clone()).or_insert(key);
            }
        }

        // 3. Finalize album track ordering & counts (drop empty 34139 stubs whose tracks aren't
        //    indexed yet only if they have zero tracks AND keep non-empty albums crisp).
        let mut albums: Vec<AlbumSummary> = Vec::new();
        for (key, mut summary) in albums_by_key {
            let list = album_tracks.entry(key.clone()).or_default();
            if key.starts_with("virtual:") {
                list.sort_by(|a, b| {
                    a.disc_number
                        .unwrap_or(u32::MAX)
                        .cmp(&b.disc_number.unwrap_or(u32::MAX))
                        .then_with(|| {
                            a.track_number
                                .unwrap_or(u32::MAX)
                                .cmp(&b.track_number.unwrap_or(u32::MAX))
                        })
                        .then_with(|| a.published_at.cmp(&b.published_at))
                        .then_with(|| a.title.cmp(&b.title))
                });
            }
            if list.is_empty() {
                continue;
            }
            summary.has_local = list.iter().any(AudioTrack::is_local);
            summary.has_nostr = list.iter().any(|t| !t.is_local());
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

        // 4. Aggregate artists by name.
        let mut artist_tracks: HashMap<String, Vec<&AudioTrack>> = HashMap::new();
        for t in &tracks {
            artist_tracks
                .entry(artist_key(&t.artist))
                .or_default()
                .push(t);
        }
        let mut artist_album_counts: HashMap<&str, usize> = HashMap::new();
        for a in &albums {
            *artist_album_counts.entry(&a.artist_key).or_insert(0) += 1;
        }

        let mut artists: Vec<ArtistSummary> = artist_tracks
            .into_iter()
            .map(|(key, list)| {
                let has_local = list.iter().any(|t| t.is_local());
                let has_nostr = list.iter().any(|t| !t.is_local());
                let pubkey = most_frequent(
                    list.iter()
                        .filter(|t| !t.is_local())
                        .map(|t| t.pubkey.as_str()),
                )
                .or_else(|| most_frequent(list.iter().map(|t| t.pubkey.as_str())))
                .unwrap_or_default()
                .to_ascii_lowercase();
                // The most frequent spelling without a featured guest.
                let names = list.iter().map(|t| t.artist.trim());
                let name = most_frequent(names.clone().filter(|n| normalize_key_part(n) == key))
                    .or_else(|| most_frequent(names))
                    .map(str::to_owned)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| crate::short_pubkey(&pubkey));
                let cover_url = list.iter().find_map(|t| t.cover_url.clone());
                let latest_published_at = list.iter().map(|t| t.published_at).max().unwrap_or(0);
                let album_count = artist_album_counts.get(key.as_str()).copied().unwrap_or(0);
                ArtistSummary {
                    key,
                    pubkey,
                    name,
                    cover_url,
                    track_count: list.len(),
                    album_count,
                    latest_published_at,
                    has_local,
                    has_nostr,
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
            album_aliases,
        }
    }

    pub fn counts(&self) -> CatalogCounts {
        CatalogCounts {
            tracks: self.tracks.len(),
            albums: self.albums.len(),
            artists: self.artists.len(),
        }
    }

    pub fn has_local_tracks(&self) -> bool {
        self.tracks.iter().any(AudioTrack::is_local)
    }

    pub fn local_track_count(&self) -> usize {
        self.tracks.iter().filter(|t| t.is_local()).count()
    }

    pub fn counts_for(&self, source: AudioSourceFilter) -> CatalogCounts {
        if source == AudioSourceFilter::All {
            return self.counts();
        }
        CatalogCounts {
            tracks: self
                .tracks
                .iter()
                .filter(|t| source.matches_track(t))
                .count(),
            albums: self
                .albums
                .iter()
                .filter(|a| source.matches_flags(a.has_local, a.has_nostr))
                .count(),
            artists: self
                .artists
                .iter()
                .filter(|a| source.matches_flags(a.has_local, a.has_nostr))
                .count(),
        }
    }

    pub fn browse_tracks(&self, source: AudioSourceFilter) -> Vec<AudioTrack> {
        let mut out: Vec<AudioTrack> = self
            .tracks
            .iter()
            .filter(|t| source.matches_track(t))
            .cloned()
            .collect();
        if source == AudioSourceFilter::Local {
            out.sort_by(|a, b| {
                a.artist
                    .to_lowercase()
                    .cmp(&b.artist.to_lowercase())
                    .then_with(|| {
                        a.album
                            .as_deref()
                            .unwrap_or_default()
                            .to_lowercase()
                            .cmp(&b.album.as_deref().unwrap_or_default().to_lowercase())
                    })
                    .then_with(|| {
                        a.disc_number
                            .unwrap_or(u32::MAX)
                            .cmp(&b.disc_number.unwrap_or(u32::MAX))
                    })
                    .then_with(|| {
                        a.track_number
                            .unwrap_or(u32::MAX)
                            .cmp(&b.track_number.unwrap_or(u32::MAX))
                    })
                    .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            });
        }
        out
    }

    pub fn browse_albums(&self, source: AudioSourceFilter) -> Vec<AlbumSummary> {
        let mut out: Vec<AlbumSummary> = self
            .albums
            .iter()
            .filter(|a| source.matches_flags(a.has_local, a.has_nostr))
            .cloned()
            .collect();
        if source == AudioSourceFilter::Local {
            out.sort_by(|a, b| {
                a.artist
                    .to_lowercase()
                    .cmp(&b.artist.to_lowercase())
                    .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            });
        }
        out
    }

    pub fn browse_artists(&self, source: AudioSourceFilter) -> Vec<ArtistSummary> {
        let mut out: Vec<ArtistSummary> = self
            .artists
            .iter()
            .filter(|a| source.matches_flags(a.has_local, a.has_nostr))
            .cloned()
            .collect();
        if source == AudioSourceFilter::Local {
            out.sort_by_key(|a| a.name.to_lowercase());
        }
        out
    }

    pub fn album_key_for_track(&self, track: &AudioTrack) -> Option<&str> {
        self.track_to_album.get(&track.id).map(String::as_str)
    }

    pub fn album_detail(&self, album_key: &str) -> Option<AlbumDetail> {
        let album_key = self
            .album_aliases
            .get(album_key)
            .map_or(album_key, String::as_str);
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

    pub fn artist_detail(&self, artist: &str) -> Option<ArtistDetail> {
        let key = artist_key(artist);
        let artist = self.artists.iter().find(|a| a.key == key)?.clone();
        let mut albums: Vec<AlbumSummary> = self
            .albums
            .iter()
            .filter(|a| a.artist_key == key)
            .cloned()
            .collect();
        albums.sort_by(|a, b| {
            let ka = release_sort_key(a.released.as_deref());
            let kb = release_sort_key(b.released.as_deref());
            ka.is_none()
                .cmp(&kb.is_none())
                .then_with(|| ka.cmp(&kb))
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
                .then_with(|| a.published_at.cmp(&b.published_at))
        });
        let tracks = self
            .tracks
            .iter()
            .filter(|t| artist_key(&t.artist) == key)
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
            album_artist: None,
            album: album.map(str::to_owned),
            album_ref: album_ref.map(str::to_owned),
            disc_number: None,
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
        let vkey = virtual_album_key("Band B", "Virtual LP");
        let v_album = snap.album_detail(&vkey).expect("virtual album");
        assert_eq!(v_album.tracks.len(), 2);
        assert_eq!(v_album.tracks[0].title, "Track 1");
        assert_eq!(v_album.tracks[1].title, "Track 2");

        // Artist detail exposes both albums and tracks.
        let artist_b = snap.artist_detail("band b").expect("artist b");
        assert_eq!(artist_b.artist.name, "Band B");
        assert_eq!(artist_b.albums.len(), 1);
        assert_eq!(artist_b.tracks.len(), 2);

        // Grouped search works locally across tracks, albums, and artists.
        assert_eq!(
            crate::audio::search::search_catalog(&snap, None, "band a", AudioSourceFilter::All)
                .tracks
                .len(),
            2
        );
        assert_eq!(
            crate::audio::search::search_catalog(&snap, None, "virtual", AudioSourceFilter::All)
                .albums
                .len(),
            1
        );
        assert_eq!(
            crate::audio::search::search_catalog(&snap, None, "band b", AudioSourceFilter::All)
                .artists
                .len(),
            1
        );
    }

    #[test]
    fn artists_and_albums_follow_names_not_uploaders() {
        let uploader = "aa".repeat(32);
        let other = "bb".repeat(32);
        let track = |id: &str, pk: &str, title: &str, artist: &str, album: &str| {
            sample_track(id, id, pk, title, artist, Some(album), None, None, 100)
        };
        let snap = AudioCatalogSnapshot::build(
            vec![
                track("1", &uploader, "Cochise", "Audioslave", "Audioslave"),
                track(
                    "2",
                    &uploader,
                    "Homesick",
                    "Fall Out Boy",
                    "Take This to Your Grave",
                ),
                track(
                    "3",
                    &other,
                    "Saturday",
                    "Fall Out Boy",
                    "Take This To Your Grave",
                ),
                track("4", &uploader, "Waidler", "Gràb", "Kremess"),
                track("5", &other, "Waidler", "GRÀB", "Kremess"),
                track("6", &uploader, "Leere", "Gràb feat. Guest", "Kremess"),
            ],
            Vec::new(),
        );

        assert_eq!(snap.counts().artists, 3);
        assert_eq!(snap.counts().albums, 3);
        assert_eq!(snap.counts().tracks, 5);
        let fob = snap.artist_detail("Fall Out Boy").unwrap();
        assert_eq!((fob.albums.len(), fob.tracks.len()), (1, 2));
        let grab = snap.artist_detail("gràb").unwrap();
        assert_eq!(grab.artist.name, "Gràb");
        assert_eq!(grab.albums[0].track_count, 2);
        // The copy of the account with more of the artist stays, with both URLs.
        let waidler = grab.tracks.iter().find(|t| t.title == "Waidler").unwrap();
        assert_eq!(waidler.pubkey, uploader);
        assert_eq!(waidler.audio_urls.len(), 2);
    }

    #[test]
    fn compilations_stay_together_and_same_named_albums_stay_apart() {
        let uploader = "aa".repeat(32);
        let track = |id: &str, artist: &str, album: &str, cover: &str| AudioTrack {
            cover_url: Some(cover.to_owned()),
            ..sample_track(id, id, &uploader, id, artist, Some(album), None, None, 100)
        };
        let hits = AudioAlbumEvent {
            event_id: "e".to_owned(),
            pubkey: uploader.clone(),
            identifier: "hits".to_owned(),
            title: "Greatest Hits".to_owned(),
            artist: "A".to_owned(),
            cover_url: Some("a.jpg".to_owned()),
            released: None,
            release_type: "album".to_owned(),
            description: String::new(),
            track_refs: vec![format!("36787:{uploader}:1")],
            published_at: 100,
        };
        let snap = AudioCatalogSnapshot::build(
            vec![
                track("1", "A", "Greatest Hits", "a.jpg"),
                track("2", "B", "Greatest Hits", "b.jpg"),
                track("3", "Mugita", "Foxing", "f.jpg"),
                track("4", "Mugita", "Foxing", "f.jpg"),
                track("5", "msokiovt", "Foxing", "f.jpg"),
            ],
            vec![hits],
        );
        assert_eq!(snap.counts().albums, 3);
        assert_eq!(snap.artist_detail("b").unwrap().albums[0].track_count, 1);
        assert_eq!(
            snap.artist_detail("mugita").unwrap().albums[0].track_count,
            3
        );
        // A virtual key from before still opens the album that took its place.
        let old = virtual_album_key("A", "Greatest Hits");
        assert!(snap.album_detail(&old).is_some());
    }

    #[test]
    fn preview_tracks_and_preview_only_albums_and_artists_are_hidden() {
        let pk = "cc".repeat(32);
        let full = sample_track(
            "full-1",
            "full-1",
            &pk,
            "Full Track",
            "Full Artist",
            Some("Full LP"),
            None,
            Some(1),
            100,
        );
        let mut paywall = sample_track(
            "prev-1",
            "prev-1",
            &pk,
            "Preview Track",
            "Preview Only Artist",
            Some("Preview LP"),
            None,
            Some(1),
            200,
        );
        paywall.preview_only = true;
        let mut preview_url_only = sample_track(
            "prev-2",
            "prev-2",
            &pk,
            "Snippet",
            "Full Artist",
            Some("Paywall EP"),
            None,
            Some(1),
            300,
        );
        preview_url_only.audio_urls =
            vec!["https://stream.wavlake.com/v1/audio/99?preview=true".to_owned()];

        let mut db = AudioCatalogDb::open_in_memory().unwrap();
        db.upsert_tracks(&[full, paywall, preview_url_only])
            .unwrap();
        let snap = db.snapshot().unwrap();
        assert_eq!(
            snap.counts(),
            CatalogCounts {
                tracks: 1,
                albums: 1,
                artists: 1
            }
        );
        assert_eq!(snap.tracks[0].title, "Full Track");
        assert!(snap.artist_detail("Preview Only Artist").is_none());
        assert_eq!(
            db.search_fts("Preview", AudioSourceFilter::All, 20)
                .unwrap(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn artist_albums_sort_by_release_year_and_date_ascending() {
        let pk = "dd".repeat(32);
        let make = |id: &str, album: &str, released: Option<&str>, ts: u64| AudioTrack {
            released: released.map(str::to_owned),
            ..sample_track(id, id, &pk, id, "Chrono", Some(album), None, Some(1), ts)
        };
        let snap = AudioCatalogSnapshot::build(
            vec![
                make("1", "Undated", None, 900),
                make("2", "Late 2024", Some("2024-11-01"), 100),
                make("3", "Early 2024", Some("2024-02-15"), 800),
                make("4", "Debut", Some("2018"), 500),
                make("5", "Mid", Some("2021-06"), 300),
            ],
            Vec::new(),
        );
        let detail = snap.artist_detail("Chrono").unwrap();
        let titles: Vec<&str> = detail.albums.iter().map(|a| a.title.as_str()).collect();
        assert_eq!(
            titles,
            vec!["Debut", "Mid", "Early 2024", "Late 2024", "Undated"]
        );
    }
}
