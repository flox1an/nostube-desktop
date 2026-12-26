//! Incremental, multi-threaded background scanner for user-configured local music folders.
//!
//! Walks each configured folder using `readdir` file types (avoiding redundant `lstat` calls),
//! skips files whose `(size, mtime)` match the SQLite index, parses new/modified audio files
//! in parallel across CPU cores via `lofty`, commits in chunks so progress is crash-resilient,
//! and prunes removed files without ever touching Nostr tracks.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, UNIX_EPOCH};

use anyhow::Result;

use super::catalog_db::{AudioCatalogDb, AudioCatalogSnapshot, LocalFileMeta};
use super::local::{CoverCache, read_track_cached};
use crate::file_associations::is_audio_path;

/// Current stage of an incremental music-folder scan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScanPhase {
    #[default]
    Discovering,
    Indexing,
}

/// Live progress snapshot emitted while scanning local music folders.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScanProgress {
    pub phase: ScanPhase,
    pub dirs_visited: usize,
    pub files_found: usize,
    pub processed: usize,
    pub to_process: usize,
}

impl ScanProgress {
    /// Determinate fraction `[0.0, 1.0]` during the indexing phase, or `None` while still
    /// discovering folders recursively.
    pub fn fraction(self) -> Option<f32> {
        if self.phase != ScanPhase::Indexing || self.to_process == 0 {
            return None;
        }
        Some((self.processed as f32 / self.to_process as f32).clamp(0.0, 1.0))
    }
}

const PROGRESS_INTERVAL: Duration = Duration::from_millis(60);
const SNAPSHOT_INTERVAL: Duration = Duration::from_millis(1200);
const FIRST_COMMIT_BATCH_SIZE: usize = 50;
const DB_COMMIT_BATCH_SIZE: usize = 100;
const MAX_SCAN_WORKERS: usize = 12;

/// Live events streamed while scanning local music folders.
pub enum ScanUpdate {
    Progress(ScanProgress),
    Snapshot(AudioCatalogSnapshot),
}

/// Result of one incremental scan pass across all configured music folders.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScanSummary {
    pub total_files: usize,
    pub scanned: usize,
    pub unchanged: usize,
    pub removed: usize,
}

#[derive(Clone, Debug)]
struct DiscoveredFile {
    path: PathBuf,
    path_key: String,
    size: u64,
    mtime_secs: u64,
}

fn worker_count(file_count: usize) -> usize {
    if file_count <= 4 {
        return 1;
    }
    let cpus = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .clamp(2, MAX_SCAN_WORKERS);
    cpus.min(file_count)
}

/// Recursively collects playable audio files under `roots`, skipping hidden folders and symlinks.
/// Uses `entry.file_type()` (`d_type`) so non-audio files and directories don't trigger extra
/// `lstat` syscalls, and keeps paths absolute from the root down.
fn discover_audio_files(
    roots: &[PathBuf],
    on_progress: &mut impl FnMut(ScanProgress),
) -> (Vec<DiscoveredFile>, usize) {
    let mut seen_paths: HashSet<String> = HashSet::new();
    let mut stack: Vec<PathBuf> = Vec::new();
    for root in roots {
        let abs = std::path::absolute(root).unwrap_or_else(|_| root.clone());
        if abs.is_dir() {
            stack.push(abs);
        }
    }

    let mut out = Vec::new();
    let mut dirs_visited = 0usize;
    let mut last_emit = Instant::now();

    while let Some(dir) = stack.pop() {
        dirs_visited += 1;
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            let path = entry.path();
            if file_type.is_dir() {
                stack.push(path);
                continue;
            }
            if !file_type.is_file() || !is_audio_path(&path) {
                continue;
            }
            let path_key = path.to_string_lossy().into_owned();
            if !seen_paths.insert(path_key.clone()) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let mtime_secs = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            out.push(DiscoveredFile {
                path,
                path_key,
                size: meta.len(),
                mtime_secs,
            });
        }
        if last_emit.elapsed() >= PROGRESS_INTERVAL {
            last_emit = Instant::now();
            on_progress(ScanProgress {
                phase: ScanPhase::Discovering,
                dirs_visited,
                files_found: out.len(),
                processed: 0,
                to_process: 0,
            });
        }
    }
    on_progress(ScanProgress {
        phase: ScanPhase::Discovering,
        dirs_visited,
        files_found: out.len(),
        processed: 0,
        to_process: 0,
    });
    (out, dirs_visited)
}

/// Incrementally scans `folders` into `db`, updating changed files and pruning vanished ones.
#[cfg(test)]
pub fn scan_folders_into_db(db: &mut AudioCatalogDb, folders: &[String]) -> Result<ScanSummary> {
    scan_folders_into_db_with_updates(db, folders, |_| {})
}

/// Same as [`scan_folders_into_db`], streaming throttled [`ScanUpdate::Progress`] and
/// incremental [`ScanUpdate::Snapshot`] batches (every ~100 tracks, starting after the first 50)
/// so the library is usable immediately while the rest scans in the background.
pub fn scan_folders_into_db_with_updates(
    db: &mut AudioCatalogDb,
    folders: &[String],
    mut on_update: impl FnMut(ScanUpdate),
) -> Result<ScanSummary> {
    let roots: Vec<PathBuf> = folders
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect();

    let existing = db.local_file_index()?;
    let mut emit_progress = |p| on_update(ScanUpdate::Progress(p));
    let (discovered, dirs_visited) = discover_audio_files(&roots, &mut emit_progress);
    let total_files = discovered.len();

    let mut present: HashSet<String> = HashSet::with_capacity(total_files);
    let mut to_parse: Vec<DiscoveredFile> = Vec::new();
    let mut unchanged = 0usize;

    for file in discovered {
        present.insert(file.path_key.clone());
        let matches = existing
            .get(&file.path_key)
            .is_some_and(|meta| meta.size == file.size && meta.mtime_secs == file.mtime_secs);
        if matches {
            unchanged += 1;
        } else {
            to_parse.push(file);
        }
    }

    let stale_paths: Vec<String> = existing
        .keys()
        .filter(|path| !present.contains(*path))
        .cloned()
        .collect();

    let to_process = to_parse.len();
    on_update(ScanUpdate::Progress(ScanProgress {
        phase: ScanPhase::Indexing,
        dirs_visited,
        files_found: total_files,
        processed: 0,
        to_process,
    }));

    let mut scanned = 0usize;
    if to_process > 0 {
        let workers = worker_count(to_process);
        let cover_cache = CoverCache::default();
        let next_idx = AtomicUsize::new(0);
        let (tx, rx) = mpsc::sync_channel(workers * 32);

        let db_result: Result<()> = std::thread::scope(|scope| {
            for _ in 0..workers {
                let tx = tx.clone();
                let to_parse = &to_parse;
                let cover_cache = &cover_cache;
                let next_idx = &next_idx;
                scope.spawn(move || {
                    loop {
                        let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                        let Some(file) = to_parse.get(idx) else {
                            break;
                        };
                        let track =
                            read_track_cached(&file.path, Some(file.mtime_secs), cover_cache);
                        let meta = LocalFileMeta {
                            canonical_key: track.canonical_key(),
                            size: file.size,
                            mtime_secs: file.mtime_secs,
                        };
                        if tx.send((track, file.path_key.clone(), meta)).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(tx);

            let mut batch_tracks = Vec::with_capacity(DB_COMMIT_BATCH_SIZE);
            let mut batch_metas = Vec::with_capacity(DB_COMMIT_BATCH_SIZE);
            let mut last_emit = Instant::now();
            let mut last_snapshot = Instant::now();
            let mut sent_first_snapshot = false;

            for (track, path_key, meta) in rx {
                batch_tracks.push(track);
                batch_metas.push((path_key, meta));
                scanned += 1;

                let batch_limit = if !sent_first_snapshot {
                    FIRST_COMMIT_BATCH_SIZE
                } else {
                    DB_COMMIT_BATCH_SIZE
                };

                if batch_tracks.len() >= batch_limit {
                    db.upsert_local_tracks(&batch_tracks, &batch_metas)?;
                    batch_tracks.clear();
                    batch_metas.clear();

                    if scanned < to_process
                        && (!sent_first_snapshot || last_snapshot.elapsed() >= SNAPSHOT_INTERVAL)
                    {
                        sent_first_snapshot = true;
                        last_snapshot = Instant::now();
                        if let Ok(snap) = db.snapshot() {
                            on_update(ScanUpdate::Snapshot(snap));
                        }
                    }
                }

                if scanned == to_process || last_emit.elapsed() >= PROGRESS_INTERVAL {
                    last_emit = Instant::now();
                    on_update(ScanUpdate::Progress(ScanProgress {
                        phase: ScanPhase::Indexing,
                        dirs_visited,
                        files_found: total_files,
                        processed: scanned,
                        to_process,
                    }));
                }
            }

            if !batch_tracks.is_empty() {
                db.upsert_local_tracks(&batch_tracks, &batch_metas)?;
            }
            Ok(())
        });
        db_result?;
    }

    let removed = if stale_paths.is_empty() {
        0
    } else {
        db.remove_local_files(&stale_paths)?
    };

    Ok(ScanSummary {
        total_files,
        scanned,
        unchanged,
        removed,
    })
}

/// Convenience helper for background tasks: opens the default SQLite catalog, runs the scan
/// while forwarding live progress & incremental catalog snapshots, and returns the summary plus
/// a fresh snapshot whenever anything in the catalog changed.
pub fn scan_default_catalog_with_updates(
    folders: &[String],
    on_update: impl FnMut(ScanUpdate),
) -> Result<(ScanSummary, Option<AudioCatalogSnapshot>)> {
    let mut db = AudioCatalogDb::open_default()?;
    let summary = scan_folders_into_db_with_updates(&mut db, folders, on_update)?;
    let snapshot = if summary.scanned > 0 || summary.removed > 0 {
        Some(db.snapshot()?)
    } else {
        None
    };
    Ok((summary, snapshot))
}

/// Normalizes a folder path for storage in settings (absolute path without trailing slash).
pub fn normalize_folder_path(path: &Path) -> String {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let text = abs.to_string_lossy();
    if text.len() > 1 {
        text.trim_end_matches(['/', '\\']).to_owned()
    } else {
        text.into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::AudioTrack;
    use crate::audio::KIND_MUSIC_TRACK;

    fn unique_temp_dir(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("nostube-scan-{name}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn incremental_scan_skips_unchanged_updates_modified_and_prunes_deleted() {
        let root = unique_temp_dir("incremental");
        let sub = root.join("Album");
        fs::create_dir_all(&sub).unwrap();
        let hidden = root.join(".hidden");
        fs::create_dir_all(&hidden).unwrap();

        let mp3 = sub.join("01 Track One.mp3");
        let flac = sub.join("02 Track Two.flac");
        let note = sub.join("readme.txt");
        let ignored = hidden.join("secret.mp3");
        fs::write(&mp3, b"fake mp3 bytes").unwrap();
        fs::write(&flac, b"fake flac bytes").unwrap();
        fs::write(&note, b"not audio").unwrap();
        fs::write(&ignored, b"hidden audio").unwrap();

        let mut db = AudioCatalogDb::open_in_memory().unwrap();
        // Seed a Nostr track to verify local pruning never deletes Nostr entries.
        let nostr_track = AudioTrack {
            id: "nostr-event-1".to_owned(),
            kind: KIND_MUSIC_TRACK,
            identifier: Some("n1".to_owned()),
            pubkey: "aa".repeat(32),
            title: "Nostr Song".to_owned(),
            artist: "Nostr Artist".to_owned(),
            album_artist: None,
            album: Some("Nostr Album".to_owned()),
            album_ref: None,
            disc_number: None,
            track_number: Some(1),
            audio_urls: vec!["https://example.com/n1.mp3".to_owned()],
            cover_url: None,
            duration_secs: 120,
            format: Some("MP3".to_owned()),
            released: None,
            tags: Vec::new(),
            preview_only: false,
            description: String::new(),
            published_at: 1000,
            client: None,
        };
        db.upsert_tracks(&[nostr_track]).unwrap();

        let folders = vec![root.to_string_lossy().into_owned()];

        // First scan picks up both audio files, skips txt and hidden dir.
        let first = scan_folders_into_db(&mut db, &folders).unwrap();
        assert_eq!(
            first,
            ScanSummary {
                total_files: 2,
                scanned: 2,
                unchanged: 0,
                removed: 0,
            }
        );

        // Second scan with no changes skips both files completely.
        let second = scan_folders_into_db(&mut db, &folders).unwrap();
        assert_eq!(
            second,
            ScanSummary {
                total_files: 2,
                scanned: 0,
                unchanged: 2,
                removed: 0,
            }
        );

        // Modify one file (size changes) and delete the other.
        fs::write(&mp3, b"updated fake mp3 bytes with different length").unwrap();
        fs::remove_file(&flac).unwrap();
        let third = scan_folders_into_db(&mut db, &folders).unwrap();
        assert_eq!(
            third,
            ScanSummary {
                total_files: 1,
                scanned: 1,
                unchanged: 0,
                removed: 1,
            }
        );

        // Removing all folders prunes remaining local files while keeping Nostr tracks intact.
        let cleared = scan_folders_into_db(&mut db, &[]).unwrap();
        assert_eq!(cleared.removed, 1);
        let snap = db.snapshot().unwrap();
        assert_eq!(snap.tracks.len(), 1);
        assert_eq!(snap.tracks[0].id, "nostr-event-1");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn parallel_scan_indexes_many_files_commits_batches_and_emits_live_snapshot() {
        let root = unique_temp_dir("parallel");
        for i in 0..72 {
            let ext = if i % 2 == 0 { "mp3" } else { "flac" };
            fs::write(root.join(format!("{i:02} Track.{ext}")), b"audio-bytes").unwrap();
        }

        let mut db = AudioCatalogDb::open_in_memory().unwrap();
        let folders = vec![root.to_string_lossy().into_owned()];
        let mut progress = Vec::new();
        let mut snapshots = Vec::new();
        let summary = scan_folders_into_db_with_updates(&mut db, &folders, |ev| match ev {
            ScanUpdate::Progress(p) => progress.push(p),
            ScanUpdate::Snapshot(snap) => snapshots.push(snap.tracks.len()),
        })
        .unwrap();

        assert_eq!(summary.total_files, 72);
        assert_eq!(summary.scanned, 72);
        assert!(progress.iter().any(|p| p.phase == ScanPhase::Discovering
            && p.dirs_visited >= 1
            && p.files_found == 72
            && p.fraction().is_none()));
        let last = progress.last().copied().expect("final progress event");
        assert_eq!(last.phase, ScanPhase::Indexing);
        assert_eq!(last.processed, 72);
        assert_eq!(last.to_process, 72);
        assert_eq!(last.fraction(), Some(1.0));
        assert!(
            !snapshots.is_empty() && snapshots[0] >= FIRST_COMMIT_BATCH_SIZE,
            "expected early live snapshot after first batch, got {snapshots:?}"
        );
        assert_eq!(db.snapshot().unwrap().tracks.len(), 72);

        let _ = fs::remove_dir_all(&root);
    }
}
