//! What the user keeps on this device: a list to watch later, and whole video files. Unlike
//! the cache, nothing in here goes away by itself.

use crate::media_cache::{self, MediaCache};
use crate::nostr_feed::VideoItem;
use crate::video_ref::VideoRef;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_NAME_CHARS: usize = 80;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedVideo {
    pub video: VideoItem,
    /// Name of the file in the folder for saved videos.
    file: String,
    pub bytes: u64,
}

/// Bytes loaded so far, and the size of the whole file if the server told it.
#[derive(Debug, Default)]
pub struct Progress {
    done: AtomicU64,
    total: AtomicU64,
}

impl Progress {
    pub fn percent(&self) -> Option<u8> {
        let total = self.total.load(Ordering::Relaxed);
        let done = self.done.load(Ordering::Relaxed).min(total);
        (total > 0).then(|| (u128::from(done) * 100 / u128::from(total)) as u8)
    }
}

pub struct SavedVideos {
    dir: PathBuf,
    pub later: Vec<VideoItem>,
    pub files: Vec<SavedVideo>,
}

/// The folder for saved videos. Everything in it was downloaded from strangers.
pub fn folder() -> PathBuf {
    crate::paths::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("videos")
}

fn read_list<T: DeserializeOwned>(path: &Path) -> Vec<T> {
    let Ok(text) = std::fs::read(path) else {
        return Vec::new();
    };
    serde_json::from_slice(&text).unwrap_or_else(|err| {
        // Kept, because the next change would replace a list that a newer version can read.
        let backup = path.with_extension("unreadable");
        eprintln!("[saved] cannot read {}: {err}", path.display());
        let _ = std::fs::rename(path, backup);
        Vec::new()
    })
}

fn same(a: &VideoRef, b: &VideoRef) -> bool {
    a.canonical_key() == b.canonical_key()
        || a.matches_event_id(&b.event_id)
        || b.matches_event_id(&a.event_id)
}

impl SavedVideos {
    pub fn load(dir: PathBuf) -> Self {
        // Downloads that were cut off by the end of the app.
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if entry.path().extension().is_some_and(|ext| ext == "part") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        let later = read_list(&dir.join("later.json"));
        let files = read_list(&dir.join("saved.json"));
        Self { dir, later, files }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn write<T: Serialize>(&self, name: &str, list: &[T]) {
        let path = self.dir.join(name);
        match serde_json::to_vec(list) {
            Ok(json) => crate::persist::write_in_background(path, json),
            Err(err) => eprintln!("[saved] cannot write {}: {err}", path.display()),
        }
    }

    pub fn is_later(&self, video: &VideoItem) -> bool {
        let wanted = video.video_ref();
        self.later.iter().any(|v| same(&v.video_ref(), &wanted))
    }

    /// Adds the video on top, or takes it off the list. Returns whether it is on it now.
    pub fn toggle_later(&mut self, video: &VideoItem) -> bool {
        let wanted = video.video_ref();
        let before = self.later.len();
        self.later.retain(|v| !same(&v.video_ref(), &wanted));
        let added = self.later.len() == before;
        if added {
            self.later.insert(0, video.clone());
        }
        self.write("later.json", &self.later);
        added
    }

    /// The file of a saved video, if it is still there.
    pub fn file_of(&self, video: &VideoItem) -> Option<PathBuf> {
        let path = self.path(self.entry(video)?)?;
        path.is_file().then_some(path)
    }

    pub fn entry(&self, video: &VideoItem) -> Option<&SavedVideo> {
        let wanted = video.video_ref();
        self.files
            .iter()
            .find(|saved| same(&saved.video.video_ref(), &wanted))
    }

    /// None if the list names a file outside of the folder.
    fn path(&self, saved: &SavedVideo) -> Option<PathBuf> {
        let name = Path::new(&saved.file);
        (name.file_name() == Some(name.as_os_str())).then(|| self.dir.join(name))
    }

    pub fn add_file(&mut self, video: VideoItem, file: String, bytes: u64) {
        let wanted = video.video_ref();
        self.files
            .retain(|saved| !same(&saved.video.video_ref(), &wanted));
        self.files.insert(0, SavedVideo { video, file, bytes });
        self.write("saved.json", &self.files);
    }

    pub fn delete_file(&mut self, video: &VideoItem) -> std::io::Result<()> {
        let Some(path) = self.entry(video).and_then(|saved| self.path(saved)) else {
            return Ok(());
        };
        match std::fs::remove_file(path) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err),
            _ => {}
        }
        let wanted = video.video_ref();
        self.files
            .retain(|saved| !same(&saved.video.video_ref(), &wanted));
        self.write("saved.json", &self.files);
        Ok(())
    }

    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|saved| saved.bytes).sum()
    }
}

/// Live streams and playlists of small pieces cannot be kept as one file.
pub fn can_save(video: &VideoItem) -> bool {
    !video.id.starts_with("file:")
        && video
            .video_urls
            .iter()
            .any(|url| media_cache::is_cacheable_video_url(url))
}

/// A readable name that every file system accepts, and that no other video has.
fn file_stem(video: &VideoItem) -> String {
    let mut name = String::new();
    for ch in video.title.chars() {
        let bad = ch.is_control() || "/\\:*?\"<>|".contains(ch);
        let ch = if bad || ch.is_whitespace() { ' ' } else { ch };
        if !(ch == ' ' && name.ends_with(' ')) {
            name.push(ch);
        }
    }
    let name: String = name.trim().chars().take(MAX_NAME_CHARS).collect();
    let name = name.trim_matches([' ', '.']);
    let key = video.video_ref().canonical_key();
    let id = &media_cache::hash_text(&key)[..10];
    if name.is_empty() {
        id.to_owned()
    } else {
        format!("{name} [{id}]")
    }
}

/// Removes the unfinished file, also when the download is cancelled.
struct Unfinished(PathBuf);

impl Drop for Unfinished {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Brings the video into `dir`, from the cache if it is there. Returns name and size.
pub async fn save_file(
    video: VideoItem,
    dir: PathBuf,
    cache: MediaCache,
    progress: Arc<Progress>,
) -> Result<(String, u64)> {
    tokio::fs::create_dir_all(&dir).await?;
    let stem = file_stem(&video);
    let part = Unfinished(dir.join(format!("{stem}.part")));
    let urls: Vec<String> = video
        .video_urls
        .iter()
        .filter(|url| media_cache::is_cacheable_video_url(url))
        .cloned()
        .collect();
    let (ext, bytes) = match cache.find_cached_video(&urls) {
        Some(cached) => {
            let bytes = tokio::fs::copy(&cached, &part.0).await?;
            let ext = cached.extension().and_then(|ext| ext.to_str());
            (ext.unwrap_or("mp4").to_owned(), bytes)
        }
        None => {
            let mut last = None;
            let mut found = None;
            for url in &urls {
                progress.done.store(0, Ordering::Relaxed);
                match media_cache::download_video(url, &part.0, |done, total| {
                    progress.done.store(done, Ordering::Relaxed);
                    progress.total.store(total.unwrap_or(0), Ordering::Relaxed);
                })
                .await
                {
                    Ok(done) => {
                        found = Some(done);
                        break;
                    }
                    Err(err) => last = Some(err),
                }
            }
            match (found, last) {
                (Some(found), _) => found,
                (None, Some(err)) => return Err(err),
                (None, None) => bail!("no file to download"),
            }
        }
    };
    let name = format!("{stem}.{ext}");
    tokio::fs::rename(&part.0, dir.join(&name))
        .await
        .context("cannot finish the saved file")?;
    Ok((name, bytes))
}

#[cfg(test)]
#[path = "saved_videos_tests.rs"]
mod tests;
