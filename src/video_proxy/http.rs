use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use reqwest::header::{ACCEPT_ENCODING, CONTENT_RANGE, RANGE};
use reqwest::{Response, StatusCode};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::media_cache::{
    CacheTarget, MediaCache, MediaKind, format_bytes, hex_encode, resolve_extension,
    video_http_client,
};

use super::range_set::Segment;
use super::sparse_file::SparseFile;
use super::{ProxySession, SIDECAR_PERSIST_INTERVAL, persist_session_sidecar};

const CHUNK_SIZE: usize = 64 * 1024;
const MAX_REQUEST_HEADER_BYTES: usize = 16 * 1024;
const MAX_SEGMENT_RETRIES_PER_URL: usize = 2;

pub(super) fn parse_content_range_total(header_value: &str) -> Option<(u64, u64, u64)> {
    let spec = header_value.trim();
    let rest = spec
        .strip_prefix("bytes ")
        .or_else(|| spec.strip_prefix("BYTES "))?;
    let (range_part, total_part) = rest.split_once('/')?;
    let total_part = total_part.trim();
    if total_part == "*" {
        return None;
    }
    let total = total_part.parse::<u64>().ok()?;
    let (start_str, end_str) = range_part.trim().split_once('-')?;
    let start = start_str.trim().parse::<u64>().ok()?;
    let end = end_str.trim().parse::<u64>().ok()?;
    if start > end || end >= total {
        return None;
    }
    Some((start, end, total))
}

pub(super) fn is_non_cacheable_content_type(ct: &str) -> bool {
    let lower = ct.to_ascii_lowercase();
    lower.contains("mpegurl") || lower.contains("dash+xml") || lower.starts_with("text/html")
}

pub(super) fn content_type_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("mp4") | Some("m4v") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mov") => "video/quicktime",
        Some("mkv") => "video/x-matroska",
        Some("ogv") | Some("ogg") => "video/ogg",
        _ => "application/octet-stream",
    }
}

pub(super) fn extract_token_from_path_suffix(suffix: &str) -> Option<&str> {
    let without_query = suffix.split(['?', '#']).next()?;
    let token = without_query.split('.').next()?;
    if token.is_empty() || token.contains('/') {
        return None;
    }
    Some(token)
}

#[derive(Debug)]
pub(super) struct HttpRequest {
    pub(super) raw: Vec<u8>,
    pub(super) method: String,
    pub(super) target: String,
    pub(super) range_header: Option<String>,
    pub(super) keep_alive: bool,
}

pub(super) async fn read_http_request(stream: &mut TcpStream) -> Result<Option<HttpRequest>> {
    let mut buf = Vec::with_capacity(1024);
    let mut tmp = [0u8; 2048];
    let header_end = loop {
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        if buf.len() >= MAX_REQUEST_HEADER_BYTES {
            bail!("request headers too large");
        }
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            if buf.is_empty() {
                return Ok(None);
            }
            bail!("client closed before finishing request headers");
        }
        buf.extend_from_slice(&tmp[..n]);
    };

    let header_text = std::str::from_utf8(&buf[..header_end]).context("invalid UTF-8 headers")?;
    let mut lines = header_text.split("\r\n");
    let request_line = lines.next().context("missing HTTP request line")?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().context("missing HTTP method")?.to_string();
    let target = parts.next().context("missing HTTP target")?.to_string();
    let version = parts.next().unwrap_or("HTTP/1.1");

    let mut range_header = None;
    let mut connection_header: Option<String> = None;

    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some((name, val)) = line.split_once(':') {
            let name_lower = name.trim().to_ascii_lowercase();
            let val = val.trim();
            match name_lower.as_str() {
                "range" => range_header = Some(val.to_string()),
                "connection" => connection_header = Some(val.to_ascii_lowercase()),
                _ => {}
            }
        }
    }

    let keep_alive = match connection_header.as_deref() {
        Some(c) if c.contains("close") => false,
        Some(c) if c.contains("keep-alive") => true,
        _ => version == "HTTP/1.1",
    };

    Ok(Some(HttpRequest {
        raw: buf,
        method,
        target,
        range_header,
        keep_alive,
    }))
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

pub(crate) async fn write_simple_response(
    stream: &mut TcpStream,
    status: &str,
    keep_alive: bool,
    extra_headers: &[(&str, String)],
    body: &[u8],
) -> std::io::Result<()> {
    let conn = if keep_alive { "keep-alive" } else { "close" };
    let mut resp = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: {conn}\r\n",
        body.len()
    );
    for (k, v) in extra_headers {
        resp.push_str(&format!("{k}: {v}\r\n"));
    }
    resp.push_str("\r\n");
    stream.write_all(resp.as_bytes()).await?;
    if !body.is_empty() {
        stream.write_all(body).await?;
    }
    stream.flush().await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn write_video_headers(
    stream: &mut TcpStream,
    is_partial: bool,
    start: u64,
    end: u64,
    total_len: Option<u64>,
    content_type: &str,
    accept_ranges: bool,
    keep_alive: bool,
) -> std::io::Result<()> {
    let status = if is_partial {
        "206 Partial Content"
    } else {
        "200 OK"
    };
    let conn = if keep_alive { "keep-alive" } else { "close" };
    let ar = if accept_ranges { "bytes" } else { "none" };
    let mut headers = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nAccept-Ranges: {ar}\r\nConnection: {conn}\r\n"
    );
    if is_partial {
        let len = end.saturating_sub(start);
        headers.push_str(&format!("Content-Length: {len}\r\n"));
        if let Some(total) = total_len {
            let inclusive_end = end.saturating_sub(1);
            headers.push_str(&format!(
                "Content-Range: bytes {start}-{inclusive_end}/{total}\r\n"
            ));
        }
    } else if let Some(total) = total_len {
        headers.push_str(&format!("Content-Length: {total}\r\n"));
    }
    headers.push_str("\r\n");
    stream.write_all(headers.as_bytes()).await?;
    stream.flush().await
}

pub(super) async fn stream_finalized_file(
    stream: &mut TcpStream,
    path: &Path,
    start: u64,
    end: u64,
) -> Result<bool> {
    let mut file = std::fs::File::open(path)
        .with_context(|| format!("failed opening cached file {}", path.display()))?;
    file.seek(SeekFrom::Start(start))?;
    let mut remaining = end.saturating_sub(start);
    let mut buf = vec![0u8; CHUNK_SIZE];

    while remaining > 0 {
        let want = (remaining as usize).min(buf.len());
        let n = file.read(&mut buf[..want])?;
        if n == 0 {
            bail!("unexpected EOF reading finalized cache file");
        }
        if stream.write_all(&buf[..n]).await.is_err() {
            return Ok(false);
        }
        remaining -= n as u64;
    }
    let _ = stream.flush().await;
    Ok(true)
}

pub(super) async fn stream_range_with_cache(
    stream: &mut TcpStream,
    session: &ProxySession,
    cache: &MediaCache,
    req_start: u64,
    req_end: u64,
    total_len: u64,
) -> Result<bool> {
    let mut pos = req_start;
    let mut read_buf = vec![0u8; CHUNK_SIZE];

    while pos < req_end {
        // Check if another task finalized the file while we were streaming.
        let finalized_path = {
            let inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.finalized_path.clone()
        };
        if let Some(path) = finalized_path {
            return stream_finalized_file(stream, &path, pos, req_end).await;
        }

        let (segment, part_file) = {
            let inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
            let seg = inner.ranges.next_segment(pos, req_end);
            (seg, inner.part_file.clone())
        };

        let Some(part_file) = part_file else {
            bail!("missing sparse cache file handle");
        };

        match segment {
            Segment::Cached(seg_end) => {
                if super::debug_seek_enabled() {
                    eprintln!("[video_proxy:debug] seg Cached {pos}..{seg_end}");
                }
                while pos < seg_end {
                    let want = ((seg_end - pos) as usize).min(read_buf.len());
                    part_file.read_exact_at(&mut read_buf[..want], pos)?;
                    if let Err(err) = stream.write_all(&read_buf[..want]).await {
                        if super::debug_seek_enabled() {
                            eprintln!("[video_proxy:debug] Cached write err at {pos}: {err}");
                        }
                        persist_session_sidecar(session);
                        return Ok(false);
                    }
                    pos += want as u64;
                }
            }
            Segment::Missing(seg_end) => {
                if super::debug_seek_enabled() {
                    eprintln!("[video_proxy:debug] seg Missing {pos}..{seg_end}");
                }
                let outcome =
                    fetch_and_stream_missing(stream, session, &part_file, pos, seg_end, total_len)
                        .await?;
                match outcome {
                    MissingOutcome::Completed(new_pos) => {
                        pos = new_pos;
                        persist_session_sidecar(session);
                        maybe_finalize(session, cache).await;
                    }
                    MissingOutcome::ClientDisconnected => {
                        persist_session_sidecar(session);
                        return Ok(false);
                    }
                }
            }
        }
    }

    let _ = stream.flush().await;
    Ok(true)
}

enum MissingOutcome {
    Completed(u64),
    ClientDisconnected,
}

async fn fetch_and_stream_missing(
    stream: &mut TcpStream,
    session: &ProxySession,
    part_file: &Arc<SparseFile>,
    mut pos: u64,
    seg_end: u64,
    total_len: u64,
) -> Result<MissingOutcome> {
    let (candidates, start_idx) = {
        let inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
        (inner.candidates.clone(), inner.active_url_idx.unwrap_or(0))
    };

    if candidates.is_empty() {
        bail!("no upstream candidates available");
    }

    // Order candidates starting with the active working mirror.
    let mut order = Vec::with_capacity(candidates.len());
    for offset in 0..candidates.len() {
        order.push((start_idx + offset) % candidates.len());
    }

    let mut last_err: Option<anyhow::Error> = None;

    for idx in order {
        let url = &candidates[idx];
        for attempt in 0..MAX_SEGMENT_RETRIES_PER_URL {
            if pos >= seg_end {
                return Ok(MissingOutcome::Completed(pos));
            }
            let inclusive_end = seg_end - 1;
            let range_val = format!("bytes={pos}-{inclusive_end}");
            let mut resp = match video_http_client()
                .get(url)
                .header(ACCEPT_ENCODING, "identity")
                .header(RANGE, &range_val)
                .send()
                .await
            {
                Ok(r) => r,
                Err(err) => {
                    last_err = Some(err.into());
                    continue;
                }
            };

            let status = resp.status();
            let valid_206 = status == StatusCode::PARTIAL_CONTENT
                && resp
                    .headers()
                    .get(CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .and_then(parse_content_range_total)
                    .is_some_and(|(s, _e, t)| s == pos && t == total_len);
            let valid_200 = status == StatusCode::OK && pos == 0 && seg_end == total_len;

            if !valid_206 && !valid_200 {
                if super::debug_seek_enabled() {
                    eprintln!(
                        "[video_proxy:debug] upstream rejected status={status} range={range_val} cr={:?}",
                        resp.headers().get(CONTENT_RANGE)
                    );
                }
                last_err = Some(anyhow::anyhow!(
                    "unexpected upstream status {status} for {url} ({range_val})"
                ));
                if attempt == 0 && status.is_server_error() {
                    continue;
                }
                break;
            }

            {
                let mut inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
                inner.active_url_idx = Some(idx);
            }

            loop {
                match resp.chunk().await {
                    Ok(Some(chunk)) => {
                        if chunk.is_empty() {
                            continue;
                        }
                        let remaining = (seg_end - pos) as usize;
                        let take = chunk.len().min(remaining);
                        let slice = &chunk[..take];

                        if let Err(err) = part_file.write_all_at(slice, pos) {
                            persist_session_sidecar(session);
                            return Err(err).context("failed writing chunk to sparse cache file");
                        }

                        let should_persist = {
                            let mut inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
                            inner.ranges.insert(pos, pos + take as u64);
                            inner.bytes_since_persist += take as u64;
                            if inner.bytes_since_persist >= SIDECAR_PERSIST_INTERVAL {
                                inner.bytes_since_persist = 0;
                                true
                            } else {
                                false
                            }
                        };

                        if let Err(err) = stream.write_all(slice).await {
                            if super::debug_seek_enabled() {
                                eprintln!(
                                    "[video_proxy:debug] Missing client write err at {pos}: {err}"
                                );
                            }
                            return Ok(MissingOutcome::ClientDisconnected);
                        }

                        pos += take as u64;
                        if should_persist {
                            persist_session_sidecar(session);
                        }
                        if pos >= seg_end {
                            return Ok(MissingOutcome::Completed(pos));
                        }
                    }
                    Ok(None) => {
                        if pos >= seg_end {
                            return Ok(MissingOutcome::Completed(pos));
                        }
                        last_err = Some(anyhow::anyhow!(
                            "upstream EOF before segment end ({pos}/{seg_end}) from {url}"
                        ));
                        break;
                    }
                    Err(err) => {
                        last_err = Some(err.into());
                        break;
                    }
                }
            }

            persist_session_sidecar(session);
        }
    }

    persist_session_sidecar(session);
    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("all upstream mirrors failed")))
}

pub(super) async fn stream_no_range(
    stream: &mut TcpStream,
    session: &ProxySession,
    cache: &MediaCache,
    live_response: Option<Response>,
    known_total: Option<u64>,
) -> Result<bool> {
    let mut resp = match live_response {
        Some(r) => r,
        None => {
            let (candidates, start_idx) = {
                let inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
                (inner.candidates.clone(), inner.active_url_idx.unwrap_or(0))
            };
            let url = candidates
                .get(start_idx)
                .or_else(|| candidates.first())
                .context("no upstream url")?;
            video_http_client()
                .get(url)
                .header(ACCEPT_ENCODING, "identity")
                .send()
                .await
                .with_context(|| format!("failed to stream non-range video {url}"))?
                .error_for_status()?
        }
    };

    let (target, part_path, sidecar_path) = {
        let inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
        (
            inner.target.clone(),
            inner.part_path.clone(),
            inner.sidecar_path.clone(),
        )
    };

    let dir = cache.fan_out_dir(&target);
    std::fs::create_dir_all(&dir)?;
    let part_file = Arc::new(SparseFile::open_read_write(&part_path, true)?);
    {
        let mut inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.ranges.clear();
        inner.part_file = Some(Arc::clone(&part_file));
        inner.bytes_since_persist = 0;
    }

    let mut pos: u64 = 0;
    let mut client_ok = true;
    while let Some(chunk) = resp.chunk().await? {
        if chunk.is_empty() {
            continue;
        }
        part_file.write_all_at(&chunk, pos)?;
        let should_persist = {
            let mut inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.ranges.insert(pos, pos + chunk.len() as u64);
            inner.bytes_since_persist += chunk.len() as u64;
            if inner.bytes_since_persist >= SIDECAR_PERSIST_INTERVAL {
                inner.bytes_since_persist = 0;
                true
            } else {
                false
            }
        };
        if stream.write_all(&chunk).await.is_err() {
            client_ok = false;
            break;
        }
        pos += chunk.len() as u64;
        if should_persist {
            persist_session_sidecar(session);
        }
    }

    if !client_ok {
        persist_session_sidecar(session);
        return Ok(false);
    }

    let _ = stream.flush().await;

    let complete = pos > 0 && known_total.is_none_or(|t| t == pos);
    if complete {
        {
            let mut inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(ref mut info) = inner.probed {
                info.total_len = Some(pos);
            }
        }
        persist_session_sidecar(session);
        maybe_finalize(session, cache).await;
    } else {
        let _ = std::fs::remove_file(&sidecar_path);
    }

    Ok(true)
}

pub(super) async fn maybe_finalize(session: &ProxySession, cache: &MediaCache) {
    let _guard = session.finalize_lock.lock().await;

    let (target, part_path, sidecar_path, content_type) = {
        let inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.finalized_path.is_some() {
            return;
        }
        let Some(total_len) = inner.probed.as_ref().and_then(|p| p.total_len) else {
            return;
        };
        if !inner.ranges.is_complete(total_len) {
            return;
        }
        (
            inner.target.clone(),
            inner.part_path.clone(),
            inner.sidecar_path.clone(),
            inner.probed.as_ref().and_then(|p| p.content_type.clone()),
        )
    };

    // Verify Blossom SHA-256 by streaming `.part` before publishing.
    if let CacheTarget::Blossom { sha256, .. } = &target {
        let hash_path = part_path.clone();
        let expected = sha256.clone();
        let verify_result = tokio::task::spawn_blocking(move || -> Result<String> {
            let mut file = std::fs::File::open(&hash_path)?;
            let mut hasher = Sha256::new();
            let mut buf = vec![0u8; CHUNK_SIZE];
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
            Ok(hex_encode(&hasher.finalize()))
        })
        .await;

        match verify_result {
            Ok(Ok(actual)) if actual == expected => {}
            Ok(Ok(actual)) => {
                eprintln!(
                    "[video_proxy] Blossom SHA-256 mismatch: expected {expected}, got {actual}; discarding"
                );
                let _ = tokio::fs::remove_file(&part_path).await;
                let _ = tokio::fs::remove_file(&sidecar_path).await;
                let mut inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
                inner.ranges.clear();
                inner.part_file = None;
                inner.probed = None;
                return;
            }
            Ok(Err(err)) => {
                eprintln!("[video_proxy] failed hashing part file: {err}");
                return;
            }
            Err(err) => {
                eprintln!("[video_proxy] hash task panicked: {err}");
                return;
            }
        }
    }

    let mut head_bytes = vec![0u8; 64];
    let head_len = std::fs::File::open(&part_path)
        .and_then(|mut f| f.read(&mut head_bytes))
        .unwrap_or(0);
    head_bytes.truncate(head_len);

    let ext = resolve_extension(
        target.url_ext(),
        content_type.as_deref(),
        Some(&head_bytes),
        MediaKind::Video,
    );
    let final_path = cache.file_path(&target, &ext);

    if let Err(err) = tokio::fs::rename(&part_path, &final_path).await {
        eprintln!(
            "[video_proxy] failed finalizing {} -> {}: {err}",
            part_path.display(),
            final_path.display()
        );
        return;
    }

    let _ = tokio::fs::remove_file(&sidecar_path).await;

    {
        let mut inner = session.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.finalized_path = Some(final_path.clone());
        inner.part_file = None;
    }

    let summary = cache.evict_if_needed(Some(&final_path));
    if summary.removed_files > 0 {
        eprintln!(
            "[video_proxy] evicted {} old file(s), freed {}",
            summary.removed_files,
            format_bytes(summary.freed_bytes)
        );
    }
}

pub(super) fn is_benign_disconnect_msg(msg: &str) -> bool {
    msg.contains("Broken pipe")
        || msg.contains("Connection reset")
        || msg.contains("connection abort")
}
