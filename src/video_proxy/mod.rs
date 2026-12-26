mod http;
mod range_set;
mod sparse_file;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use reqwest::header::{
    ACCEPT_ENCODING, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG, LAST_MODIFIED, RANGE,
};
use reqwest::{Response, StatusCode};
#[cfg(test)]
use sha2::{Digest, Sha256};
#[cfg(test)]
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex as AsyncMutex, watch};

#[cfg(test)]
use crate::media_cache::hex_encode;
use crate::media_cache::{
    CacheTarget, MediaCache, classify_url, format_bytes, is_cacheable_video_url,
    normalize_extension, touch_file, video_http_client,
};

#[cfg(test)]
use http::read_http_request;
pub(crate) use http::write_simple_response;
use http::{
    content_type_for_path, extract_token_from_path_suffix, is_benign_disconnect_msg,
    is_non_cacheable_content_type, maybe_finalize, parse_content_range_total,
    stream_finalized_file, stream_no_range, stream_range_with_cache, write_video_headers,
};
pub use range_set::RangeSet;
pub(crate) use range_set::parse_range_header;
#[cfg(test)]
use range_set::{ByteRange, Segment};
#[cfg(test)]
use sparse_file::SIDECAR_TMP_COUNTER;
use sparse_file::{PartSidecar, SparseFile, open_or_resume_part_file, write_sidecar_atomic};

const SIDECAR_PERSIST_INTERVAL: u64 = 256 * 1024;
/// Videos larger than this are streamed directly from upstream via HTTP 302 redirect
/// instead of being written to the local disk cache.
pub(crate) const MAX_CACHEABLE_VIDEO_BYTES: u64 = 500 * 1024 * 1024;

pub(crate) fn debug_seek_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("NOSTUBE_DEBUG_SEEK").is_some())
}

static TOKEN_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug)]
struct ProbeInfo {
    total_len: Option<u64>,
    content_type: Option<String>,
    etag: Option<String>,
    last_modified: Option<String>,
    accept_ranges: bool,
    redirect_url: Option<String>,
}

struct SessionInner {
    candidates: Vec<String>,
    active_url_idx: Option<usize>,
    target: CacheTarget,
    finalized_path: Option<PathBuf>,
    probed: Option<ProbeInfo>,
    ranges: RangeSet,
    part_file: Option<Arc<SparseFile>>,
    part_path: PathBuf,
    sidecar_path: PathBuf,
    bytes_since_persist: u64,
}

struct ProxySession {
    proxy_url: String,
    inner: Mutex<SessionInner>,
    probe_lock: AsyncMutex<()>,
    finalize_lock: AsyncMutex<()>,
}

struct ProxyState {
    relay: Option<crate::local_relay::Endpoint>,
    cache: MediaCache,
    max_cacheable_bytes: u64,
    sessions_by_token: Mutex<HashMap<String, Arc<ProxySession>>>,
    key_to_token: Mutex<HashMap<String, String>>,
}

struct ShutdownGuard {
    tx: watch::Sender<bool>,
}

impl Drop for ShutdownGuard {
    fn drop(&mut self) {
        let _ = self.tx.send(true);
    }
}

/// Loopback HTTP/1.1 Range-Proxy that serves `mpv` while populating sparse cache files in 1x bandwidth.
#[derive(Clone)]
pub struct VideoProxy {
    port: u16,
    state: Arc<ProxyState>,
    _shutdown: Arc<ShutdownGuard>,
}

impl VideoProxy {
    pub fn start(runtime: &tokio::runtime::Runtime, cache: MediaCache) -> Result<Self> {
        Self::with_relay(runtime, cache, crate::local_relay::store())
    }

    pub fn relay_url(&self) -> Option<String> {
        self.state.relay.as_ref().map(|r| r.url(self.port))
    }

    pub(crate) fn with_relay(
        runtime: &tokio::runtime::Runtime,
        cache: MediaCache,
        store: Option<Arc<crate::local_relay::Store>>,
    ) -> Result<Self> {
        Self::with_options(runtime, cache, store, MAX_CACHEABLE_VIDEO_BYTES)
    }

    fn with_options(
        runtime: &tokio::runtime::Runtime,
        cache: MediaCache,
        store: Option<Arc<crate::local_relay::Store>>,
        max_cacheable_bytes: u64,
    ) -> Result<Self> {
        let std_listener = std::net::TcpListener::bind("127.0.0.1:0")
            .context("failed to bind loopback video proxy")?;
        std_listener
            .set_nonblocking(true)
            .context("failed to set loopback listener non-blocking")?;
        let port = std_listener
            .local_addr()
            .context("failed to get loopback proxy address")?
            .port();

        let _enter = runtime.enter();
        let listener = TcpListener::from_std(std_listener)
            .context("failed to convert loopback listener to tokio")?;

        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let state = Arc::new(ProxyState {
            relay: store.map(crate::local_relay::Endpoint::new).transpose()?,
            cache,
            max_cacheable_bytes,
            sessions_by_token: Mutex::new(HashMap::new()),
            key_to_token: Mutex::new(HashMap::new()),
        });

        let accept_state = Arc::clone(&state);
        runtime.spawn(async move {
            loop {
                tokio::select! {
                    changed = shutdown_rx.changed() => {
                        if changed.is_ok() && *shutdown_rx.borrow() {
                            break;
                        }
                        if changed.is_err() {
                            break;
                        }
                    }
                    accepted = listener.accept() => {
                        match accepted {
                            Ok((stream, _peer)) => {
                                let _ = stream.set_nodelay(true);
                                let conn_state = Arc::clone(&accept_state);
                                tokio::spawn(async move {
                                    if let Err(err) = handle_connection(stream, conn_state).await {
                                        let msg = err.to_string();
                                        if !is_benign_disconnect_msg(&msg) {
                                            eprintln!("[video_proxy] connection error: {msg}");
                                        }
                                    }
                                });
                            }
                            Err(err) => {
                                eprintln!("[video_proxy] accept error: {err}");
                                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                            }
                        }
                    }
                }
            }
        });

        Ok(Self {
            port,
            state,
            _shutdown: Arc::new(ShutdownGuard { tx: shutdown_tx }),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    #[allow(dead_code)]
    pub fn is_proxy_url(&self, url: &str) -> bool {
        url.starts_with(&self.url_prefix())
    }

    pub fn proxy_url_for(&self, urls: Vec<String>) -> Option<String> {
        let prefix = self.url_prefix();
        let mut cacheable: Vec<String> = Vec::new();
        for u in urls {
            let trimmed = u.trim().to_string();
            if trimmed.starts_with(&prefix) {
                continue;
            }
            if is_cacheable_video_url(&trimmed) && !cacheable.contains(&trimmed) {
                cacheable.push(trimmed);
            }
        }
        if cacheable.is_empty() {
            return None;
        }

        let target = classify_url(&cacheable[0]);
        let key = target.inflight_key();

        let existing_token = {
            let key_map = self
                .state
                .key_to_token
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            key_map.get(&key).cloned()
        };

        if let Some(token) = existing_token {
            let session = {
                let map = self
                    .state
                    .sessions_by_token
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                map.get(&token).cloned()
            };
            if let Some(session) = session {
                let mut inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
                for url in cacheable {
                    if !inner.candidates.contains(&url) {
                        inner.candidates.push(url);
                    }
                }
                return Some(session.proxy_url.clone());
            }
        }

        let seq = TOKEN_COUNTER.fetch_add(1, Ordering::Relaxed);
        let key_prefix: String = target.key().chars().take(12).collect();
        let token = format!("{seq:x}-{key_prefix}");
        let ext = target
            .url_ext()
            .and_then(normalize_extension)
            .unwrap_or_else(|| "mp4".to_string());
        let proxy_url = format!("{prefix}{token}.{ext}");

        let dir = self.state.cache.fan_out_dir(&target);
        let part_path = dir.join(format!(".{}.part", target.key()));
        let sidecar_path = dir.join(format!(".{}.part.json", target.key()));

        let session = Arc::new(ProxySession {
            proxy_url: proxy_url.clone(),
            inner: Mutex::new(SessionInner {
                candidates: cacheable,
                active_url_idx: None,
                target,
                finalized_path: None,
                probed: None,
                ranges: RangeSet::new(),
                part_file: None,
                part_path,
                sidecar_path,
                bytes_since_persist: 0,
            }),
            probe_lock: AsyncMutex::new(()),
            finalize_lock: AsyncMutex::new(()),
        });

        let mut sessions = self
            .state
            .sessions_by_token
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut key_map = self
            .state
            .key_to_token
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        // Double-check under both locks against concurrent registration race.
        if let Some(existing_token) = key_map.get(&key)
            && let Some(existing) = sessions.get(existing_token)
        {
            let mut inner = existing.inner.lock().unwrap_or_else(|e| e.into_inner());
            let new_candidates = session
                .inner
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .candidates
                .clone();
            for url in new_candidates {
                if !inner.candidates.contains(&url) {
                    inner.candidates.push(url);
                }
            }
            return Some(existing.proxy_url.clone());
        }

        sessions.insert(token.clone(), session);
        key_map.insert(key, token);
        Some(proxy_url)
    }

    /// Appends newly discovered failover mirror URLs (e.g. from `kind 10063` or `kind 1063`)
    /// to any active proxy session matching `sha256`.
    pub fn add_candidates_for_hash(&self, sha256: &str, urls: Vec<String>) {
        let needle = format!("blossom:{}", sha256.trim().to_ascii_lowercase());
        let token = {
            let key_map = self
                .state
                .key_to_token
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            key_map.get(&needle).cloned()
        };
        let Some(token) = token else {
            return;
        };
        let session = {
            let map = self
                .state
                .sessions_by_token
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            map.get(&token).cloned()
        };
        let Some(session) = session else {
            return;
        };
        let mut inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
        for raw in urls {
            let trimmed = raw.trim().to_string();
            if is_cacheable_video_url(&trimmed) && !inner.candidates.contains(&trimmed) {
                inner.candidates.push(trimmed);
            }
        }
    }

    pub fn original_urls_for(&self, proxy_url: &str) -> Option<Vec<String>> {
        let prefix = self.url_prefix();
        let rest = proxy_url.strip_prefix(&prefix)?;
        let token = extract_token_from_path_suffix(rest)?;
        let session = {
            let map = self
                .state
                .sessions_by_token
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            map.get(token).cloned()?
        };
        let inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
        Some(inner.candidates.clone())
    }

    fn url_prefix(&self) -> String {
        format!("http://127.0.0.1:{}/v/", self.port)
    }
}

async fn handle_connection(mut stream: TcpStream, state: Arc<ProxyState>) -> Result<()> {
    loop {
        let Some(req) = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            http::read_http_request(&mut stream),
        )
        .await??
        else {
            return Ok(());
        };

        if req.target.split('?').next() == Some("/nostr")
            && let Some(endpoint) = &state.relay
        {
            return endpoint
                .serve(stream, &req.method, &req.target, req.raw)
                .await;
        }
        let is_head = match req.method.as_str() {
            "GET" => false,
            "HEAD" => true,
            _ => {
                write_simple_response(
                    &mut stream,
                    "405 Method Not Allowed",
                    false,
                    &[("Allow", "GET, HEAD".to_string())],
                    b"method not allowed",
                )
                .await?;
                return Ok(());
            }
        };

        let Some(path_suffix) = req.target.strip_prefix("/v/") else {
            write_simple_response(
                &mut stream,
                "404 Not Found",
                req.keep_alive,
                &[],
                b"not found",
            )
            .await?;
            if !req.keep_alive {
                return Ok(());
            }
            continue;
        };

        let Some(token) = extract_token_from_path_suffix(path_suffix) else {
            write_simple_response(
                &mut stream,
                "404 Not Found",
                req.keep_alive,
                &[],
                b"not found",
            )
            .await?;
            if !req.keep_alive {
                return Ok(());
            }
            continue;
        };

        let session = {
            let map = state
                .sessions_by_token
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            map.get(token).cloned()
        };

        let Some(session) = session else {
            write_simple_response(
                &mut stream,
                "404 Not Found",
                req.keep_alive,
                &[],
                b"session not found",
            )
            .await?;
            if !req.keep_alive {
                return Ok(());
            }
            continue;
        };

        if debug_seek_enabled() {
            eprintln!(
                "[video_proxy:debug] req {} {} range={:?} keep_alive={}",
                req.method, req.target, req.range_header, req.keep_alive
            );
        }

        let keep_alive = serve_session_request(
            &mut stream,
            &session,
            &state.cache,
            state.max_cacheable_bytes,
            is_head,
            req.range_header.as_deref(),
            req.keep_alive,
        )
        .await?;

        if !keep_alive {
            return Ok(());
        }
    }
}

enum ReadyState {
    Finalized {
        path: PathBuf,
        total_len: u64,
        content_type: String,
    },
    RangeReady {
        total_len: u64,
        content_type: String,
    },
    NoRange {
        total_len: Option<u64>,
        content_type: String,
        /// Live 200 OK response from probe, if available (avoids a second upstream GET).
        live_response: Option<Response>,
    },
    /// Video exceeds `max_cacheable_bytes`; redirect client directly to upstream URL.
    Redirect { location: String },
}

enum ProbeError {
    NotFound,
    BadGateway,
}

async fn ensure_ready(
    session: &ProxySession,
    cache: &MediaCache,
    max_cacheable_bytes: u64,
) -> std::result::Result<ReadyState, ProbeError> {
    // Fast path without holding probe_lock.
    if let Some(ready) = check_ready_snapshot(session) {
        return Ok(ready);
    }

    let _probe_guard = session.probe_lock.lock().await;

    // Re-check after acquiring probe_lock.
    if let Some(ready) = check_ready_snapshot(session) {
        return Ok(ready);
    }

    let (candidates, target, part_path, sidecar_path) = {
        let inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
        (
            inner.candidates.clone(),
            inner.target.clone(),
            inner.part_path.clone(),
            inner.sidecar_path.clone(),
        )
    };

    // Check if already finalized on disk.
    if let Some(cached_path) = cache.find_cached_file(&target)
        && let Ok(meta) = std::fs::metadata(&cached_path)
        && meta.len() > 0
    {
        touch_file(&cached_path);
        let ct = content_type_for_path(&cached_path).to_string();
        let total_len = meta.len();
        let mut inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.finalized_path = Some(cached_path.clone());
        inner.probed = Some(ProbeInfo {
            total_len: Some(total_len),
            content_type: Some(ct.clone()),
            etag: None,
            last_modified: None,
            accept_ranges: true,
            redirect_url: None,
        });
        return Ok(ReadyState::Finalized {
            path: cached_path,
            total_len,
            content_type: ct,
        });
    }

    let mut saw_attempt = false;
    let mut all_not_found = true;

    for (idx, url) in candidates.iter().enumerate() {
        saw_attempt = true;
        let resp = match video_http_client()
            .get(url)
            .header(ACCEPT_ENCODING, "identity")
            .header(RANGE, "bytes=0-0")
            .send()
            .await
        {
            Ok(r) => r,
            Err(err) => {
                eprintln!("[video_proxy] probe failed for {url}: {err}");
                all_not_found = false;
                continue;
            }
        };

        let status = resp.status();
        if status == StatusCode::NOT_FOUND || status == StatusCode::GONE {
            eprintln!("[video_proxy] probe returned {status} for {url}");
            continue;
        }
        if !status.is_success() {
            eprintln!("[video_proxy] probe returned {status} for {url}");
            all_not_found = false;
            continue;
        }

        let content_type = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);

        if let Some(ct) = content_type.as_deref()
            && is_non_cacheable_content_type(ct)
        {
            eprintln!("[video_proxy] rejecting non-cacheable content-type {ct} for {url}");
            all_not_found = false;
            continue;
        }

        let etag = resp
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let last_modified = resp
            .headers()
            .get(LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);

        if status == StatusCode::PARTIAL_CONTENT {
            let content_range = resp
                .headers()
                .get(CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(parse_content_range_total);

            let Some((start, end, total_len)) = content_range else {
                all_not_found = false;
                continue;
            };
            if start != 0 || total_len == 0 {
                all_not_found = false;
                continue;
            }

            if total_len > max_cacheable_bytes {
                eprintln!(
                    "[video_proxy] bypassing cache for oversized video ({} > {}): {url}",
                    format_bytes(total_len),
                    format_bytes(max_cacheable_bytes)
                );
                let _ = std::fs::remove_file(&part_path);
                let _ = std::fs::remove_file(&sidecar_path);
                let mut inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
                inner.active_url_idx = Some(idx);
                inner.probed = Some(ProbeInfo {
                    total_len: Some(total_len),
                    content_type,
                    etag,
                    last_modified,
                    accept_ranges: true,
                    redirect_url: Some(url.clone()),
                });
                return Ok(ReadyState::Redirect {
                    location: url.clone(),
                });
            }

            let probe_bytes = match resp.bytes().await {
                Ok(b) => b,
                Err(err) => {
                    eprintln!("[video_proxy] failed reading probe body for {url}: {err}");
                    all_not_found = false;
                    continue;
                }
            };

            let probe_ct = content_type
                .clone()
                .unwrap_or_else(|| "application/octet-stream".to_string());

            let dir = cache.fan_out_dir(&target);
            if let Err(err) = std::fs::create_dir_all(&dir) {
                eprintln!(
                    "[video_proxy] failed creating cache dir {}: {err}",
                    dir.display()
                );
                all_not_found = false;
                continue;
            }

            let (part_file, mut ranges) = open_or_resume_part_file(
                &part_path,
                &sidecar_path,
                &target,
                total_len,
                etag.as_deref(),
                last_modified.as_deref(),
            );

            let Ok(part_file) = part_file else {
                all_not_found = false;
                continue;
            };

            // Persist the probe byte(s) so subsequent requests never re-fetch byte 0.
            let expected_len = (end - start + 1) as usize;
            if !probe_bytes.is_empty() && probe_bytes.len() <= expected_len {
                let len = probe_bytes.len() as u64;
                if part_file.write_all_at(&probe_bytes, start).is_ok() {
                    ranges.insert(start, start + len);
                }
            }

            let part_arc = Arc::new(part_file);
            let sidecar = PartSidecar {
                total_len,
                content_type: content_type.clone(),
                etag: etag.clone(),
                last_modified: last_modified.clone(),
                ranges: ranges.clone(),
                source_url: url.clone(),
            };
            if let Err(err) = write_sidecar_atomic(&sidecar_path, &sidecar) {
                eprintln!("[video_proxy] failed writing sidecar: {err}");
            }

            {
                let mut inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
                inner.active_url_idx = Some(idx);
                inner.probed = Some(ProbeInfo {
                    total_len: Some(total_len),
                    content_type,
                    etag,
                    last_modified,
                    accept_ranges: true,
                    redirect_url: None,
                });
                inner.ranges = ranges;
                inner.part_file = Some(part_arc);
                inner.bytes_since_persist = 0;
            }

            return Ok(ReadyState::RangeReady {
                total_len,
                content_type: probe_ct,
            });
        }

        if status == StatusCode::OK {
            // Upstream ignored Range: bytes=0-0 and returned full 200 OK.
            let content_length = resp
                .headers()
                .get(CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<u64>().ok())
                .filter(|&n| n > 0);
            if let Some(total_len) = content_length
                && total_len > max_cacheable_bytes
            {
                eprintln!(
                    "[video_proxy] bypassing cache for oversized video ({} > {}): {url}",
                    format_bytes(total_len),
                    format_bytes(max_cacheable_bytes)
                );
                let _ = std::fs::remove_file(&part_path);
                let _ = std::fs::remove_file(&sidecar_path);
                let mut inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
                inner.active_url_idx = Some(idx);
                inner.probed = Some(ProbeInfo {
                    total_len: Some(total_len),
                    content_type,
                    etag,
                    last_modified,
                    accept_ranges: false,
                    redirect_url: Some(url.clone()),
                });
                return Ok(ReadyState::Redirect {
                    location: url.clone(),
                });
            }
            let probe_ct = content_type
                .clone()
                .unwrap_or_else(|| "application/octet-stream".to_string());

            let mut inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.active_url_idx = Some(idx);
            inner.probed = Some(ProbeInfo {
                total_len: content_length,
                content_type,
                etag,
                last_modified,
                accept_ranges: false,
                redirect_url: None,
            });

            return Ok(ReadyState::NoRange {
                total_len: content_length,
                content_type: probe_ct,
                live_response: Some(resp),
            });
        }

        all_not_found = false;
    }

    if saw_attempt && all_not_found {
        Err(ProbeError::NotFound)
    } else {
        Err(ProbeError::BadGateway)
    }
}

fn check_ready_snapshot(session: &ProxySession) -> Option<ReadyState> {
    let inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(ref path) = inner.finalized_path
        && let Ok(meta) = std::fs::metadata(path)
        && meta.len() > 0
    {
        let ct = inner
            .probed
            .as_ref()
            .and_then(|p| p.content_type.clone())
            .unwrap_or_else(|| content_type_for_path(path).to_string());
        return Some(ReadyState::Finalized {
            path: path.clone(),
            total_len: meta.len(),
            content_type: ct,
        });
    }
    if let Some(ref info) = inner.probed {
        if let Some(ref location) = info.redirect_url {
            return Some(ReadyState::Redirect {
                location: location.clone(),
            });
        }
        let ct = info
            .content_type
            .clone()
            .unwrap_or_else(|| "application/octet-stream".to_string());
        if info.accept_ranges
            && let Some(total_len) = info.total_len
        {
            return Some(ReadyState::RangeReady {
                total_len,
                content_type: ct,
            });
        }
        if !info.accept_ranges {
            return Some(ReadyState::NoRange {
                total_len: info.total_len,
                content_type: ct,
                live_response: None,
            });
        }
    }
    None
}

fn persist_session_sidecar(session: &ProxySession) {
    let snapshot = {
        let mut inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(info) = inner.probed.clone() else {
            return;
        };
        let Some(total_len) = info.total_len else {
            return;
        };
        if inner.finalized_path.is_some() {
            return;
        }
        let source_url = inner
            .active_url_idx
            .and_then(|i| inner.candidates.get(i))
            .or_else(|| inner.candidates.first())
            .cloned()
            .unwrap_or_default();
        inner.bytes_since_persist = 0;
        (
            inner.sidecar_path.clone(),
            PartSidecar {
                total_len,
                content_type: info.content_type,
                etag: info.etag,
                last_modified: info.last_modified,
                ranges: inner.ranges.clone(),
                source_url,
            },
        )
    };
    if let Err(err) = write_sidecar_atomic(&snapshot.0, &snapshot.1) {
        eprintln!("[video_proxy] failed persisting sidecar: {err}");
    }
}

async fn serve_session_request(
    stream: &mut TcpStream,
    session: &ProxySession,
    cache: &MediaCache,
    max_cacheable_bytes: u64,
    is_head: bool,
    range_header: Option<&str>,
    keep_alive: bool,
) -> Result<bool> {
    let ready = match ensure_ready(session, cache, max_cacheable_bytes).await {
        Ok(r) => r,
        Err(ProbeError::NotFound) => {
            write_simple_response(
                stream,
                "404 Not Found",
                keep_alive,
                &[],
                if is_head { b"" } else { b"upstream not found" },
            )
            .await?;
            return Ok(keep_alive);
        }
        Err(ProbeError::BadGateway) => {
            write_simple_response(
                stream,
                "502 Bad Gateway",
                keep_alive,
                &[],
                if is_head { b"" } else { b"upstream error" },
            )
            .await?;
            return Ok(keep_alive);
        }
    };

    match ready {
        ReadyState::Finalized {
            path,
            total_len,
            content_type,
        } => {
            touch_file(&path);
            let Some((req_start, req_end, is_partial)) =
                resolve_request_range(stream, range_header, total_len, keep_alive).await?
            else {
                return Ok(keep_alive);
            };
            write_video_headers(
                stream,
                is_partial,
                req_start,
                req_end,
                Some(total_len),
                &content_type,
                true,
                keep_alive,
            )
            .await?;
            if is_head {
                return Ok(keep_alive);
            }
            if !stream_finalized_file(stream, &path, req_start, req_end).await? {
                return Ok(false);
            }
            Ok(keep_alive)
        }
        ReadyState::RangeReady {
            total_len,
            content_type,
        } => {
            let Some((req_start, req_end, is_partial)) =
                resolve_request_range(stream, range_header, total_len, keep_alive).await?
            else {
                return Ok(keep_alive);
            };
            if debug_seek_enabled() {
                eprintln!(
                    "[video_proxy:debug] RangeReady start={req_start} end={req_end} total={total_len} partial={is_partial} head={is_head}"
                );
            }
            write_video_headers(
                stream,
                is_partial,
                req_start,
                req_end,
                Some(total_len),
                &content_type,
                true,
                keep_alive,
            )
            .await?;
            if is_head {
                // In case the 1-byte probe already completed a 1-byte file.
                maybe_finalize(session, cache).await;
                return Ok(keep_alive);
            }
            let client_ok =
                stream_range_with_cache(stream, session, cache, req_start, req_end, total_len)
                    .await?;
            maybe_finalize(session, cache).await;
            Ok(keep_alive && client_ok)
        }
        ReadyState::NoRange {
            total_len,
            content_type,
            live_response,
        } => {
            if debug_seek_enabled() {
                eprintln!("[video_proxy:debug] NoRange total={total_len:?} head={is_head}");
            }
            write_video_headers(
                stream,
                false,
                0,
                total_len.unwrap_or(0),
                total_len,
                &content_type,
                false,
                keep_alive,
            )
            .await?;
            if is_head {
                return Ok(keep_alive);
            }
            let client_ok =
                stream_no_range(stream, session, cache, live_response, total_len).await?;
            Ok(keep_alive && client_ok)
        }
        ReadyState::Redirect { location } => {
            if debug_seek_enabled() {
                eprintln!("[video_proxy:debug] Redirect -> {location}");
            }
            write_simple_response(stream, "302 Found", false, &[("Location", location)], b"")
                .await?;
            Ok(false)
        }
    }
}

async fn resolve_request_range(
    stream: &mut TcpStream,
    range_header: Option<&str>,
    total_len: u64,
    keep_alive: bool,
) -> Result<Option<(u64, u64, bool)>> {
    let Some(raw) = range_header else {
        return Ok(Some((0, total_len, false)));
    };
    let Some(parsed) = parse_range_header(raw) else {
        write_simple_response(
            stream,
            "416 Range Not Satisfiable",
            keep_alive,
            &[("Content-Range", format!("bytes */{total_len}"))],
            b"",
        )
        .await?;
        return Ok(None);
    };
    let Some((start, end)) = parsed.resolve(total_len) else {
        write_simple_response(
            stream,
            "416 Range Not Satisfiable",
            keep_alive,
            &[("Content-Range", format!("bytes */{total_len}"))],
            b"",
        )
        .await?;
        return Ok(None);
    };
    Ok(Some((start, end, true)))
}

#[cfg(test)]
#[path = "../video_proxy_tests.rs"]
mod tests;
