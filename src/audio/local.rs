//! Audio files from disk: their tags (ID3v2, ID3v1, FLAC Vorbis, MP4, Opus, Ogg, WAV) and cover,
//! mapped into [`AudioTrack`] entries for the player and SQLite catalog.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use lofty::config::{ParseOptions, ParsingMode};
use lofty::file::{AudioFile, TaggedFile, TaggedFileExt};
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey, Tag};
use sha2::{Digest, Sha256};

use super::{AudioTrack, UNTITLED_TRACK};

/// Uploader of a track that comes from no one.
pub(crate) const LOCAL_PUBKEY: &str = "local-file";
/// Cover addresses of local tracks. They only ever name a file in the cover cache.
pub(crate) const COVER_SCHEME: &str = "local-cover:";
const FOLDER_COVERS: [&str; 6] = [
    "cover.jpg",
    "cover.png",
    "folder.jpg",
    "folder.png",
    "front.jpg",
    "front.png",
];
const MAX_COVER_BYTES: u64 = 10 * 1024 * 1024;

/// Thread-safe cache shared across parallel scanner workers so folder-cover lookups and
/// identical album-art writes only hit the filesystem once per album.
#[derive(Default)]
pub(crate) struct CoverCache {
    folders: Mutex<HashMap<PathBuf, Option<String>>>,
    written_hashes: Mutex<HashSet<String>>,
    dir_created: Mutex<bool>,
}

impl CoverCache {
    fn store_cover(&self, bytes: &[u8]) -> Option<String> {
        if bytes.is_empty() || bytes.len() as u64 > MAX_COVER_BYTES {
            return None;
        }
        let name: String = Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        if self
            .written_hashes
            .lock()
            .is_ok_and(|set| set.contains(&name))
        {
            return Some(format!("{COVER_SCHEME}{name}"));
        }
        let dir = cover_dir()?;
        if let Ok(mut created) = self.dir_created.lock()
            && !*created
        {
            std::fs::create_dir_all(&dir).ok()?;
            *created = true;
        }
        let target = dir.join(&name);
        if !target.exists() {
            std::fs::write(&target, bytes).ok()?;
        }
        if let Ok(mut set) = self.written_hashes.lock() {
            set.insert(name.clone());
        }
        Some(format!("{COVER_SCHEME}{name}"))
    }

    fn folder_cover(&self, dir: &Path) -> Option<String> {
        if let Ok(map) = self.folders.lock()
            && let Some(cached) = map.get(dir)
        {
            return cached.clone();
        }
        let found = FOLDER_COVERS
            .iter()
            .map(|name| dir.join(name))
            .find(|file| std::fs::metadata(file).is_ok_and(|m| m.len() <= MAX_COVER_BYTES))
            .and_then(|file| std::fs::read(file).ok())
            .and_then(|bytes| self.store_cover(&bytes));
        if let Ok(mut map) = self.folders.lock() {
            map.insert(dir.to_path_buf(), found.clone());
        }
        found
    }
}

fn cover_dir() -> Option<PathBuf> {
    Some(crate::paths::cache_dir()?.join("local-covers"))
}

/// The cached file behind a [`COVER_SCHEME`] address, `None` for anything else.
pub(crate) fn cover_file(url: &str) -> Option<PathBuf> {
    let name = url.strip_prefix(COVER_SCHEME)?;
    let is_hash = name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit());
    is_hash.then(|| cover_dir().map(|dir| dir.join(name)))?
}

/// The picture inside the file, or else one lying next to it (reusing cached folder lookups).
fn cover(path: &Path, tags: &[&Tag], cache: &CoverCache) -> Option<String> {
    if let Some(picture) = tags.iter().find_map(|tag| tag.pictures().first()) {
        return cache.store_cover(picture.data());
    }
    cache.folder_cover(path.parent()?)
}

fn text(value: Option<std::borrow::Cow<'_, str>>) -> Option<String> {
    value
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

/// Tags ordered with the primary tag (typically ID3v2 / Vorbis) first, then fallbacks (e.g. ID3v1).
fn ordered_tags(file: &TaggedFile) -> Vec<&Tag> {
    let primary = file.primary_tag();
    let mut tags = Vec::new();
    if let Some(tag) = primary {
        tags.push(tag);
    }
    for tag in file.tags() {
        if primary.is_none_or(|p| !std::ptr::eq(p, tag)) {
            tags.push(tag);
        }
    }
    tags
}

fn first_text<'a>(
    tags: &[&'a Tag],
    f: impl Fn(&'a Tag) -> Option<std::borrow::Cow<'a, str>>,
) -> Option<String> {
    tags.iter().find_map(|tag| text(f(tag)))
}

fn extract_year(tags: &[&Tag]) -> Option<String> {
    if let Some(date) = tags.iter().find_map(|tag| tag.date()) {
        return Some(date.year.to_string());
    }
    for key in [ItemKey::RecordingDate, ItemKey::ReleaseDate, ItemKey::Year] {
        if let Some(raw) = tags.iter().find_map(|tag| tag.get_string(key)) {
            let digits: String = raw.trim().chars().take(4).collect();
            if digits.len() == 4 && digits.bytes().all(|b| b.is_ascii_digit()) {
                return Some(digits);
            }
        }
    }
    None
}

fn file_mtime_secs(path: &Path) -> u64 {
    std::fs::metadata(path)
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

fn probe_relaxed(path: &Path) -> Option<TaggedFile> {
    let options = ParseOptions::new().parsing_mode(ParsingMode::Relaxed);
    Probe::open(path).ok()?.options(options).read().ok()
}

/// Reads the file's tags. A file without any, or with broken ones, keeps its name as title.
pub(crate) fn read_track(path: &Path) -> AudioTrack {
    let cache = CoverCache::default();
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    read_track_cached(&abs, None, &cache)
}

/// Fast path for batch folder scanning: `abs_path` is already absolute, `known_mtime` avoids
/// an extra `stat` syscall, and `cache` deduplicates folder cover lookups & cover writes across
/// worker threads.
pub(crate) fn read_track_cached(
    abs_path: &Path,
    known_mtime: Option<u64>,
    cache: &CoverCache,
) -> AudioTrack {
    let file = probe_relaxed(abs_path);
    let tags: Vec<&Tag> = file.as_ref().map_or_default(ordered_tags);
    let location = abs_path.to_string_lossy().into_owned();
    let file_name = abs_path
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| UNTITLED_TRACK.to_owned());

    let title = first_text(&tags, Accessor::title).unwrap_or(file_name);
    let artist = first_text(&tags, Accessor::artist).unwrap_or_default();
    let album_artist = tags
        .iter()
        .find_map(|tag| tag.get_string(ItemKey::AlbumArtist))
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let album = first_text(&tags, Accessor::album);
    let track_number = tags.iter().find_map(|tag| tag.track());
    let disc_number = tags.iter().find_map(|tag| tag.disk());
    let genre = first_text(&tags, Accessor::genre);
    let mut track_tags = Vec::new();
    if let Some(g) = genre {
        for part in g.split(&[';', '/', ','][..]) {
            let trimmed = part.trim();
            if !trimmed.is_empty()
                && !track_tags
                    .iter()
                    .any(|t: &String| t.eq_ignore_ascii_case(trimmed))
            {
                track_tags.push(trimmed.to_owned());
            }
        }
    }

    AudioTrack {
        id: format!("file:{location}"),
        kind: 0,
        identifier: None,
        pubkey: LOCAL_PUBKEY.to_owned(),
        title,
        artist: if artist.is_empty() {
            album_artist.clone().unwrap_or_default()
        } else {
            artist
        },
        album_artist,
        album,
        album_ref: None,
        disc_number,
        track_number,
        audio_urls: vec![location],
        cover_url: cover(abs_path, &tags, cache),
        duration_secs: file
            .as_ref()
            .map_or(0, |file| file.properties().duration().as_secs()),
        format: abs_path
            .extension()
            .map(|ext| ext.to_string_lossy().to_uppercase()),
        released: extract_year(&tags),
        tags: track_tags,
        preview_only: false,
        description: String::new(),
        published_at: known_mtime.unwrap_or_else(|| file_mtime_secs(abs_path)),
        client: None,
    }
}

/// Folder by folder, each in the order of its disc & track numbers, then by name.
pub(crate) fn sort_tracks(tracks: &mut [AudioTrack]) {
    tracks.sort_by_cached_key(|track| {
        let path = Path::new(track.audio_urls.first().map_or("", String::as_str));
        (
            path.parent().map(Path::to_path_buf),
            track.disc_number.unwrap_or(u32::MAX),
            track.track_number.unwrap_or(u32::MAX),
            path.to_path_buf(),
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_without_tags_is_named_after_itself() {
        let track = read_track(Path::new("/nowhere/My Song.flac"));
        assert_eq!(track.title, "My Song");
        assert_eq!(track.format.as_deref(), Some("FLAC"));
        assert!(track.artist.is_empty() && track.cover_url.is_none());
        assert!(track.is_local());
    }

    #[test]
    fn cover_addresses_cannot_leave_the_cache() {
        assert!(cover_file("local-cover:../../etc/passwd").is_none());
        assert!(cover_file("file:///etc/passwd").is_none());
        let hash = "a".repeat(64);
        let file = cover_file(&format!("{COVER_SCHEME}{hash}"));
        assert!(file.is_none_or(|file| file.ends_with(&hash)));
    }

    #[test]
    fn tracks_follow_their_disc_and_track_numbers_within_a_folder() {
        let track = |path: &str, disc: Option<u32>, number: Option<u32>| AudioTrack {
            disc_number: disc,
            track_number: number,
            audio_urls: vec![path.to_owned()],
            ..read_track(Path::new(path))
        };
        let mut tracks = [
            track("/b/a.mp3", Some(1), Some(1)),
            track("/a/x.mp3", None, None),
            track("/a/d2t1.mp3", Some(2), Some(1)),
            track("/a/d1t2.mp3", Some(1), Some(2)),
            track("/a/d1t1.mp3", Some(1), Some(1)),
        ];
        sort_tracks(&mut tracks);
        let order: Vec<&str> = tracks.iter().map(|t| t.audio_urls[0].as_str()).collect();
        assert_eq!(
            order,
            [
                "/a/d1t1.mp3",
                "/a/d1t2.mp3",
                "/a/d2t1.mp3",
                "/a/x.mp3",
                "/b/a.mp3"
            ]
        );
    }
}
