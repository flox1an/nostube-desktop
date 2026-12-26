use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::sync::Semaphore;
use url::Url;

#[cfg(test)]
use crate::blossom::is_non_blossom_host;
pub(crate) use crate::blossom::normalize_extension;
const MAX_CONCURRENT_VIDEO_DOWNLOADS: usize = 2;
const DEFAULT_MAX_CACHE_BYTES: u64 = 2048 * 1024 * 1024;
/// Sentinel for "total cache size not measured yet" in `MediaCache::approx_bytes`.
/// A bigger picture is not downloaded to the end.
const MAX_IMAGE_DOWNLOAD_BYTES: usize = 16 * 1024 * 1024;
const UNKNOWN_SIZE: u64 = u64::MAX;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Video,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CacheTarget {
    /// Content-addressed Blossom blob stored under `blossom/<h0>/<h1>/<sha256>.<ext>`.
    Blossom {
        sha256: String,
        url_ext: Option<String>,
    },
    /// Non-Blossom media stored under `external/<h0>/<h1>/<url_sha256>.<ext>`.
    External {
        url_hash: String,
        url_ext: Option<String>,
    },
}

impl CacheTarget {
    pub fn key(&self) -> &str {
        match self {
            Self::Blossom { sha256, .. } => sha256,
            Self::External { url_hash, .. } => url_hash,
        }
    }

    pub fn url_ext(&self) -> Option<&str> {
        match self {
            Self::Blossom { url_ext, .. } | Self::External { url_ext, .. } => url_ext.as_deref(),
        }
    }

    pub fn is_blossom(&self) -> bool {
        matches!(self, Self::Blossom { .. })
    }

    pub(crate) fn inflight_key(&self) -> String {
        match self {
            Self::Blossom { sha256, .. } => format!("blossom:{sha256}"),
            Self::External { url_hash, .. } => format!("external:{url_hash}"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheBucketStats {
    pub files: usize,
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub blossom: CacheBucketStats,
    pub external: CacheBucketStats,
}

impl CacheStats {
    pub fn total_files(&self) -> usize {
        self.blossom.files + self.external.files
    }

    pub fn total_bytes(&self) -> u64 {
        self.blossom.bytes + self.external.bytes
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EvictionSummary {
    pub removed_files: usize,
    pub freed_bytes: u64,
}

#[derive(Clone)]
pub struct MediaCache {
    root: PathBuf,
    max_size_bytes: Arc<AtomicU64>,
    eviction_lock: Arc<Mutex<()>>,
    /// Running estimate of the bytes on disk, so writes only walk the cache tree
    /// when the budget is exceeded. `UNKNOWN_SIZE` until the first walk seeds it.
    approx_bytes: Arc<AtomicU64>,
    in_flight_videos: Arc<Mutex<HashSet<String>>>,
    video_download_sem: Arc<Semaphore>,
}

impl MediaCache {
    pub fn global() -> &'static Self {
        static CACHE: OnceLock<MediaCache> = OnceLock::new();
        CACHE.get_or_init(|| Self::new(Self::default_root()))
    }

    pub fn new(root: PathBuf) -> Self {
        Self::with_max_size(root, DEFAULT_MAX_CACHE_BYTES)
    }

    pub fn with_max_size(root: PathBuf, max_size_bytes: u64) -> Self {
        Self {
            root,
            max_size_bytes: Arc::new(AtomicU64::new(max_size_bytes)),
            eviction_lock: Arc::new(Mutex::new(())),
            approx_bytes: Arc::new(AtomicU64::new(UNKNOWN_SIZE)),
            in_flight_videos: Arc::new(Mutex::new(HashSet::new())),
            video_download_sem: Arc::new(Semaphore::new(MAX_CONCURRENT_VIDEO_DOWNLOADS)),
        }
    }

    pub fn set_max_size_bytes(&self, max_size_bytes: u64) {
        self.max_size_bytes.store(max_size_bytes, Ordering::Relaxed);
    }

    #[allow(dead_code)]
    pub fn max_size_bytes(&self) -> u64 {
        self.max_size_bytes.load(Ordering::Relaxed)
    }

    pub fn default_root() -> PathBuf {
        crate::paths::cache_dir().unwrap_or_else(|| PathBuf::from(".nostube-native-cache"))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn blossom_root(&self) -> PathBuf {
        self.root.join("blossom")
    }

    pub fn external_root(&self) -> PathBuf {
        self.root.join("external")
    }

    /// Computes the two-level fan-out directory `<bucket>/<h0>/<h1>` for a target.
    pub fn fan_out_dir(&self, target: &CacheTarget) -> PathBuf {
        let bucket = if target.is_blossom() {
            self.blossom_root()
        } else {
            self.external_root()
        };
        let (h0, h1) = fan_out(target.key());
        bucket.join(h0).join(h1)
    }

    /// Computes the final file path `<bucket>/<h0>/<h1>/<key>.<ext>`.
    pub fn file_path(&self, target: &CacheTarget, ext: &str) -> PathBuf {
        let ext = normalize_extension(ext).unwrap_or_else(|| "bin".to_string());
        self.fan_out_dir(target)
            .join(format!("{}.{ext}", target.key()))
    }

    /// Looks up an existing cached file for `target` on disk.
    pub fn find_cached_file(&self, target: &CacheTarget) -> Option<PathBuf> {
        let dir = self.fan_out_dir(target);

        // Fast path: check exact URL extension first.
        if let Some(ext) = target.url_ext().and_then(normalize_extension) {
            let candidate = dir.join(format!("{}.{ext}", target.key()));
            if is_non_empty_file(&candidate) {
                return Some(candidate);
            }
        }

        // Fallback: scan the fan-out leaf directory for `<key>.<any_ext>` (ignoring dot-prefixed temp files).
        let prefix = format!("{}.", target.key());
        let entries = std::fs::read_dir(&dir).ok()?;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if name_str.starts_with('.') {
                continue;
            }
            if name_str.starts_with(&prefix) {
                let path = entry.path();
                if is_non_empty_file(&path) {
                    return Some(path);
                }
            }
        }

        None
    }

    /// Looks up a cached video file for any of the candidate URLs (skipping HLS/DASH manifests)
    /// and updates its LRU timestamp on hit.
    pub fn find_cached_video(&self, urls: &[String]) -> Option<PathBuf> {
        for url in urls {
            if !is_cacheable_video_url(url) {
                continue;
            }
            let target = classify_url(url);
            if let Some(path) = self.find_cached_file(&target) {
                touch_file(&path);
                return Some(path);
            }
        }
        None
    }

    /// Fetches image/thumbnail bytes, reading from and writing to the appropriate cache
    /// (`blossom/` or `external/`) when `cache_enabled` is true.
    pub async fn fetch_image_bytes(
        &self,
        client: &reqwest::Client,
        url: &str,
        cache_enabled: bool,
    ) -> Result<Vec<u8>> {
        let target = classify_url(url);

        if cache_enabled {
            // Directory lookup, read and LRU touch are blocking syscalls: keep them off
            // the async workers that also drive relay sockets and the video proxy.
            let cache = self.clone();
            let lookup = target.clone();
            let hit = tokio::task::spawn_blocking(move || {
                let path = cache.find_cached_file(&lookup)?;
                let bytes = std::fs::read(&path).ok().filter(|b| !b.is_empty())?;
                touch_file(&path);
                Some(bytes)
            })
            .await
            .ok()
            .flatten();
            if let Some(bytes) = hit {
                return Ok(bytes);
            }
        }
        self.download_image(client, url, cache_enabled).await
    }

    /// Time since the image was downloaded, `None` if it is not cached. The modification
    /// time cannot tell: every use renews it. Reads the disk.
    pub fn image_age(&self, url: &str) -> Option<Duration> {
        let path = self.find_cached_file(&classify_url(url))?;
        let downloaded = std::fs::metadata(path).and_then(|meta| meta.created());
        // Without a creation time the image counts as old.
        Some(downloaded.map_or(Duration::MAX, |at| at.elapsed().unwrap_or_default()))
    }

    /// Fetches an image from the network, replacing the cached one if `store` is set.
    pub async fn download_image(
        &self,
        client: &reqwest::Client,
        url: &str,
        store: bool,
    ) -> Result<Vec<u8>> {
        let target = classify_url(url);
        let mut response = client
            .get(url)
            .send()
            .await
            .with_context(|| format!("failed to fetch image: {url}"))?
            .error_for_status()
            .with_context(|| format!("image request failed: {url}"))?;

        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);

        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .with_context(|| format!("failed to read image bytes: {url}"))?
        {
            if bytes.len() + chunk.len() > MAX_IMAGE_DOWNLOAD_BYTES {
                anyhow::bail!("image too large: {url}");
            }
            bytes.extend_from_slice(&chunk);
        }

        if store
            && !bytes.is_empty()
            && let Err(err) = self
                .store_bytes(&target, &bytes, content_type.as_deref(), MediaKind::Image)
                .await
        {
            eprintln!("[media_cache] skipped caching image {url}: {err}");
        }

        Ok(bytes)
    }

    /// Stores an in-memory payload atomically in the cache, verifying SHA-256 for Blossom blobs.
    pub async fn store_bytes(
        &self,
        target: &CacheTarget,
        bytes: &[u8],
        content_type: Option<&str>,
        kind: MediaKind,
    ) -> Result<PathBuf> {
        if bytes.is_empty() {
            bail!("refusing to cache empty payload");
        }

        if let CacheTarget::Blossom { sha256, .. } = target {
            let actual = sha256_hex(bytes);
            if actual != *sha256 {
                bail!("Blossom SHA-256 mismatch: expected {sha256}, got {actual}");
            }
        }

        let ext = resolve_extension(target.url_ext(), content_type, Some(bytes), kind);
        let dir = self.fan_out_dir(target);
        tokio::fs::create_dir_all(&dir)
            .await
            .with_context(|| format!("failed to create cache dir {}", dir.display()))?;

        let final_path = self.file_path(target, &ext);
        let tmp_path = temp_file_path(&dir, target.key());

        let write_result = async {
            let mut file = tokio::fs::File::create(&tmp_path).await?;
            file.write_all(bytes).await?;
            file.flush().await?;
            Ok::<(), std::io::Error>(())
        }
        .await;

        if let Err(err) = write_result {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(err).context("failed to write cache temp file");
        }

        if let Err(err) = tokio::fs::rename(&tmp_path, &final_path).await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(err).context("failed to finalize cache file");
        }

        self.note_stored(&final_path, bytes.len() as u64).await;

        Ok(final_path)
    }

    /// Records `added` freshly written bytes and runs the full LRU eviction walk only when
    /// the tracked total is still unknown (first write after start) or over budget. The
    /// walk runs on a blocking thread, never on an async worker.
    pub(crate) async fn note_stored(&self, path: &Path, added: u64) -> EvictionSummary {
        let limit = self.max_size_bytes.load(Ordering::Relaxed);
        let updated = self
            .approx_bytes
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                (cur != UNKNOWN_SIZE).then(|| cur.saturating_add(added))
            });
        if let Ok(prev) = updated
            && prev.saturating_add(added) <= limit
        {
            return EvictionSummary::default();
        }
        let cache = self.clone();
        let protect = path.to_path_buf();
        let summary = tokio::task::spawn_blocking(move || cache.evict_after_store(&protect))
            .await
            .unwrap_or_default();
        if summary.removed_files > 0 {
            eprintln!(
                "[media_cache] evicted {} old file(s), freed {}",
                summary.removed_files,
                format_bytes(summary.freed_bytes)
            );
        }
        summary
    }

    /// Spawns a deduplicated background download to cache the first cacheable video URL
    /// that succeeds. Streams directly to disk without buffering the entire video in memory.
    #[allow(dead_code)]
    pub fn spawn_video_cache(&self, runtime: &tokio::runtime::Runtime, urls: Vec<String>) {
        let candidates: Vec<(String, CacheTarget)> = urls
            .into_iter()
            .filter(|u| is_cacheable_video_url(u))
            .map(|u| {
                let target = classify_url(&u);
                (u, target)
            })
            .collect();

        if candidates.is_empty() {
            return;
        }

        // If any candidate is already cached on disk, nothing to do.
        for (_, target) in &candidates {
            if self.find_cached_file(target).is_some() {
                return;
            }
        }

        // Deduplicate by the primary candidate's inflight key.
        let primary_key = candidates[0].1.inflight_key();
        {
            let mut in_flight = self
                .in_flight_videos
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if !in_flight.insert(primary_key.clone()) {
                return;
            }
        }

        let cache = self.clone();
        runtime.spawn(async move {
            let _guard = InFlightGuard {
                set: Arc::clone(&cache.in_flight_videos),
                key: primary_key,
            };

            let Ok(_permit) = cache.video_download_sem.clone().acquire_owned().await else {
                return;
            };

            for (url, target) in candidates {
                if cache.find_cached_file(&target).is_some() {
                    return;
                }
                match cache.download_video_to_cache(&url, &target).await {
                    Ok(path) => {
                        eprintln!(
                            "[media_cache] cached video ({}): {}",
                            if target.is_blossom() {
                                "blossom"
                            } else {
                                "external"
                            },
                            path.display()
                        );
                        return;
                    }
                    Err(err) => {
                        eprintln!("[media_cache] video cache attempt failed for {url}: {err}");
                    }
                }
            }
        });
    }

    async fn download_video_to_cache(&self, url: &str, target: &CacheTarget) -> Result<PathBuf> {
        let dir = self.fan_out_dir(target);
        tokio::fs::create_dir_all(&dir)
            .await
            .with_context(|| format!("failed to create cache dir {}", dir.display()))?;
        let tmp_path = temp_file_path(&dir, target.key());
        let downloaded = download_video(url, &tmp_path, |_, _| {}).await;
        let (ext, total_bytes) = match downloaded {
            Ok(done) => done,
            Err(err) => {
                let _ = tokio::fs::remove_file(&tmp_path).await;
                return Err(err);
            }
        };
        let final_path = self.file_path(target, &ext);

        if let Err(err) = tokio::fs::rename(&tmp_path, &final_path).await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(err).context("failed to finalize cached video");
        }

        self.note_stored(&final_path, total_bytes).await;

        Ok(final_path)
    }

    /// Evicts oldest files (LRU by modification time) across both `blossom/` and `external/`
    /// until total disk usage is at or below `max_size_bytes`.
    pub fn enforce_max_size(&self) -> EvictionSummary {
        self.evict_if_needed(None)
    }

    pub(crate) fn evict_if_needed(&self, protect: Option<&Path>) -> EvictionSummary {
        let _guard = self.eviction_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.evict_locked(protect)
    }

    /// Eviction after a write. Concurrent first writes queue on the lock; once one walk
    /// has measured the cache and found it within budget, the others skip their walk.
    fn evict_after_store(&self, protect: &Path) -> EvictionSummary {
        let _guard = self.eviction_lock.lock().unwrap_or_else(|e| e.into_inner());
        let known = self.approx_bytes.load(Ordering::Relaxed);
        if known != UNKNOWN_SIZE && known <= self.max_size_bytes.load(Ordering::Relaxed) {
            return EvictionSummary::default();
        }
        self.evict_locked(Some(protect))
    }

    fn evict_locked(&self, protect: Option<&Path>) -> EvictionSummary {
        let limit = self.max_size_bytes.load(Ordering::Relaxed);
        let mut entries = Vec::new();
        collect_cache_entries(&self.blossom_root(), &mut entries);
        collect_cache_entries(&self.external_root(), &mut entries);

        let mut total_bytes: u64 = entries.iter().map(|e| e.size).sum();
        if total_bytes <= limit {
            self.approx_bytes.store(total_bytes, Ordering::Relaxed);
            return EvictionSummary::default();
        }

        // Oldest (least recently used) first.
        entries.sort_by_key(|e| e.modified);

        let mut summary = EvictionSummary::default();
        for entry in entries {
            if total_bytes <= limit {
                break;
            }
            if protect.is_some_and(|p| p == entry.path) {
                continue;
            }
            if std::fs::remove_file(&entry.path).is_ok() {
                total_bytes = total_bytes.saturating_sub(entry.size);
                summary.removed_files += 1;
                summary.freed_bytes += entry.size;
                prune_empty_parents(&entry.path, &self.root);
            }
        }
        self.approx_bytes.store(total_bytes, Ordering::Relaxed);

        summary
    }

    /// Computes file count and disk usage for Blossom and external caches.
    /// Walks the whole cache tree: call it off the UI thread.
    pub fn stats(&self) -> CacheStats {
        let stats = CacheStats {
            blossom: dir_stats(&self.blossom_root()),
            external: dir_stats(&self.external_root()),
        };
        self.approx_bytes
            .store(stats.total_bytes(), Ordering::Relaxed);
        stats
    }

    /// Removes all cached files from both `blossom/` and `external/`.
    pub fn clear(&self) -> Result<()> {
        for dir in [self.blossom_root(), self.external_root()] {
            if dir.exists() {
                std::fs::remove_dir_all(&dir)
                    .with_context(|| format!("failed to clear {}", dir.display()))?;
            }
        }
        self.approx_bytes.store(0, Ordering::Relaxed);
        Ok(())
    }
}

struct InFlightGuard {
    set: Arc<Mutex<HashSet<String>>>,
    key: String,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.set.lock() {
            guard.remove(&self.key);
        }
    }
}

/// Loads a video into `path` and returns its file extension and size. Blossom files are
/// checked against their hash. After an error, the caller removes what is there.
pub(crate) async fn download_video(
    url: &str,
    path: &Path,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<(String, u64)> {
    let mut response = video_http_client()
        .get(url)
        .send()
        .await
        .with_context(|| format!("failed to request video: {url}"))?
        .error_for_status()
        .with_context(|| format!("video request returned error: {url}"))?;

    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);

    // Skip HTML error pages or HLS/DASH manifests/segments served under deceptive URLs.
    if let Some(ct) = content_type.as_deref() {
        let lower = ct.to_ascii_lowercase();
        if lower.contains("mpegurl")
            || lower.contains("dash+xml")
            || lower.contains("mp2t")
            || lower.starts_with("text/html")
        {
            bail!("non-cacheable content-type: {ct}");
        }
    }

    let expected_bytes = response.content_length();
    let mut file = tokio::fs::File::create(path)
        .await
        .with_context(|| format!("failed to create temp file {}", path.display()))?;

    let mut hasher = Sha256::new();
    let mut head_bytes = Vec::with_capacity(64);
    let mut total_bytes: u64 = 0;

    let stream_result: Result<()> = async {
        while let Some(chunk) = response
            .chunk()
            .await
            .context("failed reading video chunk")?
        {
            if chunk.is_empty() {
                continue;
            }
            if head_bytes.len() < 64 {
                let take = (64 - head_bytes.len()).min(chunk.len());
                head_bytes.extend_from_slice(&chunk[..take]);
            }
            hasher.update(&chunk);
            file.write_all(&chunk)
                .await
                .context("failed writing video chunk")?;
            total_bytes += chunk.len() as u64;
            progress(total_bytes, expected_bytes);
        }
        file.flush().await.context("failed flushing video file")?;
        Ok(())
    }
    .await;

    drop(file);

    stream_result?;

    if total_bytes == 0 {
        bail!("empty video response");
    }

    let target = classify_url(url);
    if let CacheTarget::Blossom { sha256, .. } = &target {
        let actual = hex_encode(&hasher.finalize());
        if actual != *sha256 {
            bail!("Blossom video SHA-256 mismatch: expected {sha256}, got {actual}");
        }
    }

    let ext = resolve_extension(
        target.url_ext(),
        content_type.as_deref(),
        Some(&head_bytes),
        MediaKind::Video,
    );
    Ok((ext, total_bytes))
}

pub(crate) fn hash_text(text: &str) -> String {
    sha256_hex(text.as_bytes())
}

pub(crate) fn video_http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .redirect(crate::media_url::redirect_policy())
            .user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

/// Classifies a URL as either a Blossom blob (64-char hex SHA-256 filename)
/// or an external non-Blossom URL (keyed by SHA-256 of the URL).
pub fn classify_url(raw_url: &str) -> CacheTarget {
    if let Some((sha256, url_ext)) = parse_blossom_url(raw_url) {
        CacheTarget::Blossom { sha256, url_ext }
    } else {
        let normalized = raw_url.trim();
        CacheTarget::External {
            url_hash: sha256_hex(normalized.as_bytes()),
            url_ext: extract_url_extension(normalized),
        }
    }
}

pub fn parse_blossom_url(raw_url: &str) -> Option<(String, Option<String>)> {
    let blob = crate::blossom::parse(raw_url, crate::blossom::Purpose::Disk)?;
    Some((blob.hash, blob.ext))
}

pub fn is_cacheable_video_url(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") || !parsed.has_host() {
        return false;
    }
    let path_lower = parsed.path().to_ascii_lowercase();
    !(path_lower.ends_with(".m3u8")
        || path_lower.ends_with(".mpd")
        || path_lower.ends_with(".ts")
        || path_lower.ends_with(".m4s"))
}

pub fn is_local_cache_path(path_or_url: &str) -> bool {
    let path = Path::new(path_or_url);
    path.is_absolute() && path.starts_with(MediaCache::global().root())
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn fan_out(hex_hash: &str) -> (&str, &str) {
    (&hex_hash[..1], &hex_hash[1..2])
}

fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    hex_encode(&digest)
}

pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn extract_url_extension(raw_url: &str) -> Option<String> {
    let parsed = Url::parse(raw_url).ok()?;
    let segment = parsed.path_segments()?.rev().find(|s| !s.is_empty())?;
    let (_, ext) = segment.rsplit_once('.')?;
    normalize_extension(ext)
}

fn ext_from_content_type(content_type: Option<&str>) -> Option<&'static str> {
    let mime = content_type?.split(';').next()?.trim().to_ascii_lowercase();
    match mime.as_str() {
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/png" => Some("png"),
        "image/webp" => Some("webp"),
        "image/gif" => Some("gif"),
        "image/avif" => Some("avif"),
        "image/svg+xml" => Some("svg"),
        "video/mp4" => Some("mp4"),
        "video/webm" => Some("webm"),
        "video/quicktime" => Some("mov"),
        "video/x-m4v" | "video/m4v" => Some("m4v"),
        "video/x-matroska" => Some("mkv"),
        "video/ogg" => Some("ogv"),
        _ => None,
    }
}

fn ext_from_magic_bytes(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 3 && bytes[..3] == [0xFF, 0xD8, 0xFF] {
        return Some("jpg");
    }
    if bytes.len() >= 8 && bytes[..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Some("png");
    }
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return Some("gif");
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    if bytes.len() >= 4 && bytes[..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        return Some("webm");
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        if &bytes[8..12] == b"qt  " {
            return Some("mov");
        }
        return Some("mp4");
    }
    None
}

pub(crate) fn resolve_extension(
    url_ext: Option<&str>,
    content_type: Option<&str>,
    head_bytes: Option<&[u8]>,
    kind: MediaKind,
) -> String {
    if let Some(ext) = url_ext.and_then(normalize_extension) {
        return ext;
    }
    if let Some(ext) = ext_from_content_type(content_type) {
        return ext.to_string();
    }
    if let Some(bytes) = head_bytes
        && let Some(ext) = ext_from_magic_bytes(bytes)
    {
        return ext.to_string();
    }
    match kind {
        MediaKind::Image => "jpg".to_string(),
        MediaKind::Video => "mp4".to_string(),
    }
}

fn temp_file_path(dir: &Path, key: &str) -> PathBuf {
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    dir.join(format!(".{key}.tmp.{pid}.{seq}"))
}

fn is_non_empty_file(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false)
}

pub(crate) fn touch_file(path: &Path) {
    if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

struct CacheEntry {
    path: PathBuf,
    size: u64,
    modified: SystemTime,
}

fn collect_cache_entries(root: &Path, out: &mut Vec<CacheEntry>) {
    if !root.exists() {
        return;
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                let is_tmp = entry
                    .file_name()
                    .to_str()
                    .is_some_and(|n| n.starts_with('.'));
                if !is_tmp {
                    out.push(CacheEntry {
                        path,
                        size: meta.len(),
                        modified: meta.modified().unwrap_or(UNIX_EPOCH),
                    });
                }
            }
        }
    }
}

fn prune_empty_parents(file_path: &Path, cache_root: &Path) {
    let blossom_root = cache_root.join("blossom");
    let external_root = cache_root.join("external");
    let mut cur = file_path.parent();
    while let Some(dir) = cur {
        if dir == cache_root || dir == blossom_root || dir == external_root {
            break;
        }
        if std::fs::remove_dir(dir).is_err() {
            break;
        }
        cur = dir.parent();
    }
}

fn dir_stats(root: &Path) -> CacheBucketStats {
    let mut stats = CacheBucketStats::default();
    if !root.exists() {
        return stats;
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                let is_tmp = entry
                    .file_name()
                    .to_str()
                    .is_some_and(|n| n.starts_with('.'));
                if !is_tmp {
                    stats.files += 1;
                    stats.bytes += meta.len();
                }
            }
        }
    }
    stats
}

#[cfg(test)]
#[path = "media_cache_tests.rs"]
mod tests;
