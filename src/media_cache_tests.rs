use super::*;

fn temp_cache_root(name: &str) -> PathBuf {
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "nostube-media-cache-test-{name}-{}-{seq}",
        std::process::id()
    ))
}

#[test]
fn classifies_blossom_and_external_urls_separately() {
    let hash = "a1b2c3d4".repeat(8);
    let blossom_url = format!("https://blossom.primal.net/{hash}.mp4");
    let target = classify_url(&blossom_url);
    assert_eq!(
        target,
        CacheTarget::Blossom {
            sha256: hash.clone(),
            url_ext: Some("mp4".to_string()),
        }
    );

    let blossom_no_ext = format!("https://cdn.satellite.earth/{}", hash.to_uppercase());
    assert_eq!(
        classify_url(&blossom_no_ext),
        CacheTarget::Blossom {
            sha256: hash.clone(),
            url_ext: None,
        }
    );

    let external_url = "https://example.com/thumbs/preview.jpeg?w=480";
    match classify_url(external_url) {
        CacheTarget::External { url_hash, url_ext } => {
            assert_eq!(url_hash.len(), 64);
            assert_eq!(url_ext.as_deref(), Some("jpg"));
        }
        CacheTarget::Blossom { .. } => panic!("expected external target"),
    }

    // Proxy-preset URLs contain a Blossom hash but return generated WebP bytes.
    let proxy_url = format!(
        "https://imgproxy.nostu.be/v1/preset/feed-preview-v1/{hash}.mp4?xs=blossom.example"
    );
    assert!(matches!(
        classify_url(&proxy_url),
        CacheTarget::External { .. }
    ));
    let proxy_direct = format!(
        "https://imgproxy.nostu.be/insecure/f:webp/q:82/rs:fit:480:480/plain/https%3A%2F%2Fexample.com%2F{hash}.mp4"
    );
    assert!(matches!(
        classify_url(&proxy_direct),
        CacheTarget::External { .. }
    ));
}

#[test]
fn blossom_uses_two_level_single_char_fanout_with_extension() {
    let root = temp_cache_root("fanout");
    let cache = MediaCache::new(root.clone());
    let hash = format!("ab{}", "0".repeat(62));
    let target = CacheTarget::Blossom {
        sha256: hash.clone(),
        url_ext: Some("webp".to_string()),
    };

    let path = cache.file_path(&target, "webp");
    assert_eq!(
        path,
        root.join("blossom")
            .join("a")
            .join("b")
            .join(format!("{hash}.webp"))
    );
}

#[test]
fn external_uses_separate_root_directory() {
    let root = temp_cache_root("external");
    let cache = MediaCache::new(root.clone());
    let target = classify_url("https://archive.org/download/test/thumb.png");

    let path = cache.file_path(&target, "png");
    let key = target.key();
    assert_eq!(
        path,
        root.join("external")
            .join(&key[..1])
            .join(&key[1..2])
            .join(format!("{key}.png"))
    );
}

#[tokio::test]
async fn stores_and_finds_blossom_blob_and_rejects_hash_mismatch() {
    let root = temp_cache_root("blossom-store");
    let cache = MediaCache::new(root.clone());
    let payload = b"\x89PNG\r\n\x1a\nfake-png-body";
    let actual_hash = sha256_hex(payload);

    let target = CacheTarget::Blossom {
        sha256: actual_hash.clone(),
        url_ext: None,
    };
    let stored = cache
        .store_bytes(&target, payload, Some("image/png"), MediaKind::Image)
        .await
        .expect("valid blossom blob should store");
    assert_eq!(
        stored,
        root.join("blossom")
            .join(&actual_hash[..1])
            .join(&actual_hash[1..2])
            .join(format!("{actual_hash}.png"))
    );

    // Lookup without extension still finds `<hash>.png`.
    let found = cache
        .find_cached_file(&target)
        .expect("should find cached blossom blob");
    assert_eq!(found, stored);

    // Mismatched SHA-256 is rejected and does not create a file.
    let wrong_target = CacheTarget::Blossom {
        sha256: "f".repeat(64),
        url_ext: Some("png".to_string()),
    };
    let err = cache
        .store_bytes(&wrong_target, payload, Some("image/png"), MediaKind::Image)
        .await;
    assert!(err.is_err());
    assert!(cache.find_cached_file(&wrong_target).is_none());

    let stats = cache.stats();
    assert_eq!(stats.blossom.files, 1);
    assert_eq!(stats.blossom.bytes, payload.len() as u64);
    assert_eq!(stats.external.files, 0);

    cache.clear().expect("clear should succeed");
    let stats_after = cache.stats();
    assert_eq!(stats_after.total_files(), 0);
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn stores_external_thumbnail_separately_from_blossom() {
    let root = temp_cache_root("external-store");
    let cache = MediaCache::new(root.clone());
    let payload = b"\xFF\xD8\xFF\xE0fake-jpeg";
    let target = classify_url("https://cdn.example.org/img/thumb");

    let stored = cache
        .store_bytes(&target, payload, None, MediaKind::Image)
        .await
        .expect("external image should store");
    assert!(stored.starts_with(root.join("external")));
    assert_eq!(stored.extension().and_then(|e| e.to_str()), Some("jpg"));
    assert_eq!(cache.find_cached_file(&target), Some(stored));

    let stats = cache.stats();
    assert_eq!(stats.blossom.files, 0);
    assert_eq!(stats.external.files, 1);
    assert_eq!(stats.external.bytes, payload.len() as u64);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn skips_hls_and_dash_for_video_caching() {
    assert!(!is_cacheable_video_url(
        "https://example.com/live/master.m3u8"
    ));
    assert!(!is_cacheable_video_url(
        "https://example.com/live/manifest.mpd"
    ));
    assert!(is_cacheable_video_url(
        "https://blossom.primal.net/abcd.mp4"
    ));
}

#[tokio::test]
async fn evicts_oldest_files_when_max_size_exceeded() {
    let root = temp_cache_root("lru-eviction");
    let cache = MediaCache::with_max_size(root.clone(), 25);

    let t1 = classify_url("https://example.com/img/1.jpg");
    let p1 = cache
        .store_bytes(&t1, &[1u8; 10], Some("image/jpeg"), MediaKind::Image)
        .await
        .unwrap();
    // Set p1 clearly in the past.
    let past = SystemTime::now() - Duration::from_secs(120);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&p1)
        .unwrap()
        .set_modified(past)
        .unwrap();

    let t2 = classify_url("https://example.com/img/2.jpg");
    let p2 = cache
        .store_bytes(&t2, &[2u8; 10], Some("image/jpeg"), MediaKind::Image)
        .await
        .unwrap();
    let mid = SystemTime::now() - Duration::from_secs(60);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&p2)
        .unwrap()
        .set_modified(mid)
        .unwrap();

    // Storing a 3rd 10-byte file brings total to 30 > 25, so oldest (p1) must be evicted.
    let t3 = classify_url("https://example.com/img/3.jpg");
    let p3 = cache
        .store_bytes(&t3, &[3u8; 10], Some("image/jpeg"), MediaKind::Image)
        .await
        .unwrap();

    assert!(!p1.exists(), "oldest file should have been evicted");
    assert!(p2.exists(), "second file should remain");
    assert!(p3.exists(), "newly stored file should remain");
    assert_eq!(cache.stats().total_bytes(), 20);

    // Lowering limit to 10 bytes and calling enforce_max_size evicts p2.
    cache.set_max_size_bytes(10);
    let summary = cache.enforce_max_size();
    assert_eq!(summary.removed_files, 1);
    assert_eq!(summary.freed_bytes, 10);
    assert!(!p2.exists());
    assert!(p3.exists());

    let _ = std::fs::remove_dir_all(&root);
}

// ---- HTTP/1.1 mock server for deterministic async tests ----

#[derive(Clone)]
struct MockResponse {
    status: &'static str,
    content_type: Option<&'static str>,
    body: Vec<u8>,
}

impl MockResponse {
    fn ok(content_type: &'static str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: "200 OK",
            content_type: Some(content_type),
            body: body.into(),
        }
    }

    fn status(status: &'static str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            content_type: Some("text/plain"),
            body: body.into(),
        }
    }
}

async fn start_mock_server(
    routes: Vec<(String, MockResponse)>,
) -> (
    String,
    Arc<std::sync::atomic::AtomicUsize>,
    tokio::task::JoinHandle<()>,
) {
    use tokio::io::AsyncReadExt;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock server");
    let addr = listener.local_addr().expect("mock server local_addr");
    let base_url = format!("http://{addr}");
    let request_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count_clone = Arc::clone(&request_count);
    let routes = Arc::new(routes);

    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let routes = Arc::clone(&routes);
            let count_clone = Arc::clone(&count_clone);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = match socket.read(&mut buf).await {
                    Ok(n) if n > 0 => n,
                    _ => return,
                };
                count_clone.fetch_add(1, Ordering::SeqCst);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/");
                let resp = routes
                    .iter()
                    .find(|(p, _)| p == path)
                    .map(|(_, r)| r.clone())
                    .unwrap_or_else(|| {
                        MockResponse::status("404 Not Found", b"not found".to_vec())
                    });

                let mut header = format!(
                    "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                    resp.status,
                    resp.body.len()
                );
                if let Some(ct) = resp.content_type {
                    header.push_str(&format!("Content-Type: {ct}\r\n"));
                }
                header.push_str("\r\n");

                let _ = socket.write_all(header.as_bytes()).await;
                let _ = socket.write_all(&resp.body).await;
                let _ = socket.shutdown().await;
            });
        }
    });

    (base_url, request_count, handle)
}

fn set_mtime(path: &Path, time: SystemTime) {
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
}

// ---- URL parsing, classification, and helpers ----

#[test]
fn parse_blossom_url_and_cache_target_methods() {
    let hash = "0123456789abcdef".repeat(4);

    // Valid with extension and query params at server root (Blossom spec)
    let url_ext = format!("https://cdn.example.com/{hash}.MP4?token=abc#frag");
    assert_eq!(
        parse_blossom_url(&url_ext),
        Some((hash.clone(), Some("mp4".to_string())))
    );

    // Valid uppercase hash without extension
    let url_upper = format!("http://127.0.0.1:8080/{}", hash.to_ascii_uppercase());
    assert_eq!(parse_blossom_url(&url_upper), Some((hash.clone(), None)));

    // Valid hash with bad extension normalizes ext to None
    let bad_ext = format!("https://cdn.example.com/{hash}.invalidexttoolong");
    assert_eq!(parse_blossom_url(&bad_ext), Some((hash.clone(), None)));

    // Non-http schemes and invalid hashes return None
    assert_eq!(
        parse_blossom_url(&format!("ftp://example.com/{hash}.mp4")),
        None
    );
    assert_eq!(parse_blossom_url(&format!("file:///{hash}.png")), None);
    assert_eq!(parse_blossom_url("not-a-url"), None);
    assert_eq!(parse_blossom_url("https://example.com/short.mp4"), None);
    assert_eq!(
        parse_blossom_url(&format!("https://example.com/g{}.mp4", "a".repeat(63))),
        None
    );

    // Non-Blossom CDNs that resize/re-encode must be classified as External (URL cache).
    for host in [
        "image.nostr.build",
        "pfp.nostr.build",
        "video.nostr.build",
        "cdn.nostrcheck.me",
        "imgproxy.nostu.be",
    ] {
        let url = format!("https://{host}/{hash}.jpg");
        assert_eq!(
            parse_blossom_url(&url),
            None,
            "expected non-blossom for {host}"
        );
        assert!(
            matches!(classify_url(&url), CacheTarget::External { .. }),
            "expected External target for {host}"
        );
    }

    // Nested paths are ordinary CDN URLs, not root-level Blossom blobs.
    assert_eq!(
        parse_blossom_url(&format!("https://example.com/media/{hash}.jpg")),
        None
    );

    let blossom_target = classify_url(&url_ext);
    assert!(blossom_target.is_blossom());
    assert_eq!(blossom_target.key(), hash.as_str());
    assert_eq!(blossom_target.url_ext(), Some("mp4"));
    assert_eq!(blossom_target.inflight_key(), format!("blossom:{hash}"));

    let external_target = classify_url("https://example.com/path/video.webm?v=2");
    assert!(!external_target.is_blossom());
    assert_eq!(external_target.url_ext(), Some("webm"));
    assert!(external_target.inflight_key().starts_with("external:"));
    assert_eq!(external_target.key().len(), 64);
}

#[test]
fn is_cacheable_video_url_edge_cases() {
    assert!(is_cacheable_video_url("https://example.com/video.mp4"));
    assert!(is_cacheable_video_url("http://example.com/clip.webm?x=1"));
    assert!(!is_cacheable_video_url(
        "https://example.com/live/master.m3u8"
    ));
    assert!(!is_cacheable_video_url(
        "https://example.com/live/MASTER.M3U8"
    ));
    assert!(!is_cacheable_video_url(
        "https://example.com/live/manifest.mpd"
    ));
    assert!(!is_cacheable_video_url(
        "https://example.com/live/master.m3u8?tok=1"
    ));
    assert!(!is_cacheable_video_url(
        "https://example.com/live/segment_001.ts"
    ));
    assert!(!is_cacheable_video_url(
        "https://example.com/live/chunk_001.m4s?tok=1"
    ));
    assert!(!is_cacheable_video_url("ftp://example.com/video.mp4"));
    assert!(!is_cacheable_video_url("not-a-url"));
    assert!(!is_cacheable_video_url("file:///tmp/video.mp4"));
}

#[test]
fn is_local_cache_path_and_format_bytes() {
    let global_path = MediaCache::global().root().join("blossom/a/b/file.mp4");
    assert!(is_local_cache_path(global_path.to_str().unwrap()));
    assert!(!is_local_cache_path("relative/path.mp4"));
    assert!(!is_local_cache_path("/tmp/unrelated/file.mp4"));
    assert!(!is_local_cache_path("https://example.com/file.mp4"));

    assert_eq!(format_bytes(0), "0 B");
    assert_eq!(format_bytes(512), "512 B");
    assert_eq!(format_bytes(1024), "1.0 KB");
    assert_eq!(format_bytes(1536), "1.5 KB");
    assert_eq!(format_bytes(1024 * 1024), "1.0 MB");
    assert_eq!(format_bytes(2 * 1024 * 1024 + 512 * 1024), "2.5 MB");
    assert_eq!(format_bytes(1024 * 1024 * 1024), "1.00 GB");
}

#[test]
fn extension_normalization_content_type_magic_and_resolution() {
    // normalize_extension
    assert_eq!(normalize_extension(".JPEG").as_deref(), Some("jpg"));
    assert_eq!(normalize_extension("  png ").as_deref(), Some("png"));
    assert_eq!(normalize_extension("mp4").as_deref(), Some("mp4"));
    assert_eq!(normalize_extension(""), None);
    assert_eq!(normalize_extension("."), None);
    assert_eq!(normalize_extension("abcdefghijk"), None);
    assert_eq!(normalize_extension("mp-4"), None);

    // ext_from_content_type
    assert_eq!(ext_from_content_type(Some("image/jpeg")), Some("jpg"));
    assert_eq!(
        ext_from_content_type(Some("image/jpg; charset=utf-8")),
        Some("jpg")
    );
    assert_eq!(ext_from_content_type(Some("image/png")), Some("png"));
    assert_eq!(ext_from_content_type(Some("image/webp")), Some("webp"));
    assert_eq!(ext_from_content_type(Some("image/gif")), Some("gif"));
    assert_eq!(ext_from_content_type(Some("image/avif")), Some("avif"));
    assert_eq!(ext_from_content_type(Some("image/svg+xml")), Some("svg"));
    assert_eq!(
        ext_from_content_type(Some("VIDEO/MP4; codecs=\"avc1\"")),
        Some("mp4")
    );
    assert_eq!(ext_from_content_type(Some("video/webm")), Some("webm"));
    assert_eq!(ext_from_content_type(Some("video/quicktime")), Some("mov"));
    assert_eq!(ext_from_content_type(Some("video/x-m4v")), Some("m4v"));
    assert_eq!(ext_from_content_type(Some("video/m4v")), Some("m4v"));
    assert_eq!(ext_from_content_type(Some("video/x-matroska")), Some("mkv"));
    assert_eq!(ext_from_content_type(Some("video/ogg")), Some("ogv"));
    assert_eq!(
        ext_from_content_type(Some("application/octet-stream")),
        None
    );
    assert_eq!(ext_from_content_type(None), None);

    // ext_from_magic_bytes
    assert_eq!(ext_from_magic_bytes(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
    assert_eq!(ext_from_magic_bytes(b"\x89PNG\r\n\x1a\nxxxx"), Some("png"));
    assert_eq!(ext_from_magic_bytes(b"GIF87a...."), Some("gif"));
    assert_eq!(ext_from_magic_bytes(b"GIF89a...."), Some("gif"));
    assert_eq!(
        ext_from_magic_bytes(b"RIFF\x00\x00\x00\x00WEBP"),
        Some("webp")
    );
    assert_eq!(
        ext_from_magic_bytes(&[0x1A, 0x45, 0xDF, 0xA3, 0x00]),
        Some("webm")
    );
    assert_eq!(
        ext_from_magic_bytes(b"\x00\x00\x00\x18ftypisom"),
        Some("mp4")
    );
    assert_eq!(
        ext_from_magic_bytes(b"\x00\x00\x00\x14ftypqt  "),
        Some("mov")
    );
    assert_eq!(ext_from_magic_bytes(b"hi"), None);
    assert_eq!(ext_from_magic_bytes(b"0123456789abcdef"), None);

    // resolve_extension priority: url_ext > content_type > magic_bytes > kind default
    assert_eq!(
        resolve_extension(
            Some("webp"),
            Some("image/png"),
            Some(b"\xFF\xD8\xFF"),
            MediaKind::Image
        ),
        "webp"
    );
    assert_eq!(
        resolve_extension(
            Some("bad-ext"),
            Some("image/png"),
            Some(b"\xFF\xD8\xFF"),
            MediaKind::Image
        ),
        "png"
    );
    assert_eq!(
        resolve_extension(
            None,
            Some("application/octet-stream"),
            Some(b"GIF89a"),
            MediaKind::Image
        ),
        "gif"
    );
    assert_eq!(resolve_extension(None, None, None, MediaKind::Image), "jpg");
    assert_eq!(resolve_extension(None, None, None, MediaKind::Video), "mp4");
}

#[test]
fn media_cache_accessors_and_default_root() {
    let default_root = MediaCache::default_root();
    assert!(!default_root.as_os_str().is_empty());

    let root = temp_cache_root("accessors");
    let cache = MediaCache::with_max_size(root.clone(), 1234);
    assert_eq!(cache.root(), root.as_path());
    assert_eq!(cache.blossom_root(), root.join("blossom"));
    assert_eq!(cache.external_root(), root.join("external"));
    assert_eq!(cache.max_size_bytes(), 1234);
    cache.set_max_size_bytes(5678);
    assert_eq!(cache.max_size_bytes(), 5678);

    let target = classify_url("https://example.com/a");
    let bin_path = cache.file_path(&target, "not-valid!");
    assert_eq!(bin_path.extension().and_then(|e| e.to_str()), Some("bin"));
}

// ---- Disk lookup, store, stats, clear ----

#[test]
fn find_cached_file_fast_path_and_fallback_ignores_temp_and_empty() {
    let root = temp_cache_root("find-fallback");
    let cache = MediaCache::new(root.clone());
    let target = CacheTarget::Blossom {
        sha256: "cd".repeat(32),
        url_ext: Some("webp".to_string()),
    };
    let dir = cache.fan_out_dir(&target);
    std::fs::create_dir_all(&dir).unwrap();

    // Dot-prefixed temp file and 0-byte file must be ignored.
    let tmp_file = dir.join(format!(".{}.tmp.1.0", target.key()));
    std::fs::write(&tmp_file, b"temp-data").unwrap();
    let empty_exact = dir.join(format!("{}.webp", target.key()));
    std::fs::write(&empty_exact, b"").unwrap();
    assert_eq!(cache.find_cached_file(&target), None);

    // Fallback scan picks up non-empty `<key>.png`.
    let fallback_file = dir.join(format!("{}.png", target.key()));
    std::fs::write(&fallback_file, b"real-png").unwrap();
    assert_eq!(cache.find_cached_file(&target), Some(fallback_file.clone()));

    // Fast path wins once exact `<key>.webp` is non-empty.
    std::fs::write(&empty_exact, b"real-webp").unwrap();
    assert_eq!(cache.find_cached_file(&target), Some(empty_exact));

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn find_cached_video_skips_manifests_and_touches_hit() {
    let root = temp_cache_root("find-video");
    let cache = MediaCache::new(root.clone());

    let video_url = "https://example.com/media/clip.mp4".to_string();
    let target = classify_url(&video_url);
    let stored = cache
        .store_bytes(
            &target,
            b"\x00\x00\x00\x18ftypisom",
            Some("video/mp4"),
            MediaKind::Video,
        )
        .await
        .unwrap();

    let old_time = SystemTime::now() - Duration::from_secs(300);
    set_mtime(&stored, old_time);

    let urls = vec![
        "https://example.com/live/master.m3u8".to_string(),
        "https://example.com/live/manifest.mpd".to_string(),
        video_url,
    ];
    let found = cache
        .find_cached_video(&urls)
        .expect("should hit cached video");
    assert_eq!(found, stored);

    let new_mtime = std::fs::metadata(&stored).unwrap().modified().unwrap();
    assert!(new_mtime > old_time + Duration::from_secs(60));

    // Miss when only manifests or uncached URLs are passed
    assert_eq!(
        cache.find_cached_video(&["https://example.com/live/master.m3u8".to_string()]),
        None
    );
    assert_eq!(
        cache.find_cached_video(&["https://example.com/other.mp4".to_string()]),
        None
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn store_bytes_rejects_empty_payload() {
    let root = temp_cache_root("store-empty");
    let cache = MediaCache::new(root.clone());
    let target = classify_url("https://example.com/empty.png");
    let err = cache
        .store_bytes(&target, b"", Some("image/png"), MediaKind::Image)
        .await;
    assert!(err.is_err());
    assert_eq!(cache.stats().total_files(), 0);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn stats_ignores_temp_files_and_clear_handles_nonexistent() {
    let root = temp_cache_root("stats-clear");
    let cache = MediaCache::new(root.clone());

    // Nonexistent cache root
    assert_eq!(cache.stats().total_files(), 0);
    assert_eq!(cache.stats().total_bytes(), 0);
    cache
        .clear()
        .expect("clear on nonexistent root should succeed");

    let b_dir = cache.blossom_root().join("a").join("b");
    std::fs::create_dir_all(&b_dir).unwrap();
    std::fs::write(b_dir.join(".tmp.hidden"), b"12345").unwrap();
    std::fs::write(b_dir.join("real.png"), b"abc").unwrap();

    let stats = cache.stats();
    assert_eq!(stats.blossom.files, 1);
    assert_eq!(stats.blossom.bytes, 3);
    assert_eq!(stats.external.files, 0);

    cache.clear().expect("clear populated cache");
    assert_eq!(cache.stats().total_files(), 0);
    let _ = std::fs::remove_dir_all(&root);
}

// ---- Async HTTP tests with local 127.0.0.1:0 TcpListener ----

#[tokio::test]
async fn fetch_image_bytes_cache_disabled_miss_hit_error_and_mismatch() {
    let root = temp_cache_root("fetch-image");
    let cache = MediaCache::new(root.clone());
    let client = reqwest::Client::new();

    let png_bytes = b"\x89PNG\r\n\x1a\nhello-image".to_vec();
    let good_hash = sha256_hex(&png_bytes);
    let bad_hash = "e".repeat(64);

    let (base_url, hits, server) = start_mock_server(vec![
        (
            "/img.png".to_string(),
            MockResponse::ok("image/png", png_bytes.clone()),
        ),
        (
            format!("/{bad_hash}.png"),
            MockResponse::ok("image/png", png_bytes.clone()),
        ),
        (
            format!("/{good_hash}.png"),
            MockResponse::ok("image/png", png_bytes.clone()),
        ),
        (
            "/missing.png".to_string(),
            MockResponse::status("404 Not Found", b"nope".to_vec()),
        ),
    ])
    .await;

    // 1. cache_enabled = false fetches without storing
    let ext_url = format!("{base_url}/img.png");
    let got = cache
        .fetch_image_bytes(&client, &ext_url, false)
        .await
        .expect("fetch with cache disabled");
    assert_eq!(got, png_bytes);
    assert_eq!(cache.stats().total_files(), 0);
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // 2. cache_enabled = true: miss stores, then hit skips network
    let got_miss = cache
        .fetch_image_bytes(&client, &ext_url, true)
        .await
        .expect("fetch cache miss");
    assert_eq!(got_miss, png_bytes);
    assert_eq!(cache.stats().external.files, 1);
    assert_eq!(hits.load(Ordering::SeqCst), 2);

    let got_hit = cache
        .fetch_image_bytes(&client, &ext_url, true)
        .await
        .expect("fetch cache hit");
    assert_eq!(got_hit, png_bytes);
    assert_eq!(
        hits.load(Ordering::SeqCst),
        2,
        "cache hit must not hit server"
    );

    // The age counts from the download, not from the last use.
    assert!(cache.image_age(&ext_url).unwrap() < std::time::Duration::from_secs(60));
    assert_eq!(cache.image_age(&format!("{base_url}/unknown.png")), None);

    // A refresh asks the server again and replaces the file.
    cache
        .download_image(&client, &ext_url, true)
        .await
        .expect("refresh");
    assert_eq!(hits.load(Ordering::SeqCst), 3);
    assert_eq!(cache.stats().external.files, 1);

    // 3. HTTP error returns Err
    let err = cache
        .fetch_image_bytes(&client, &format!("{base_url}/missing.png"), true)
        .await;
    assert!(err.is_err());

    // 4. Blossom hash mismatch returns bytes without poisoning cache
    let bad_url = format!("{base_url}/{bad_hash}.png");
    let mismatch_bytes = cache
        .fetch_image_bytes(&client, &bad_url, true)
        .await
        .expect("mismatch still returns image bytes");
    assert_eq!(mismatch_bytes, png_bytes);
    assert_eq!(cache.stats().blossom.files, 0);

    // 5. Valid Blossom blob caches under blossom/
    let good_url = format!("{base_url}/{good_hash}.png");
    let good_bytes = cache
        .fetch_image_bytes(&client, &good_url, true)
        .await
        .expect("valid blossom fetch");
    assert_eq!(good_bytes, png_bytes);
    assert_eq!(cache.stats().blossom.files, 1);

    server.abort();
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn download_video_to_cache_covers_valid_mismatch_and_rejections() {
    let root = temp_cache_root("download-video");
    let cache = MediaCache::new(root.clone());

    let video_bytes = b"\x00\x00\x00\x18ftypisomfake-mp4-data".to_vec();
    let good_hash = sha256_hex(&video_bytes);
    let bad_hash = "d".repeat(64);

    let (base_url, _hits, server) = start_mock_server(vec![
        (
            format!("/{good_hash}.mp4"),
            MockResponse::ok("video/mp4", video_bytes.clone()),
        ),
        (
            format!("/{bad_hash}.mp4"),
            MockResponse::ok("video/mp4", video_bytes.clone()),
        ),
        (
            "/ext.mp4".to_string(),
            MockResponse::ok("video/mp4", video_bytes.clone()),
        ),
        (
            "/html.mp4".to_string(),
            MockResponse::ok("text/html; charset=utf-8", b"<html>err</html>".to_vec()),
        ),
        (
            "/hls.mp4".to_string(),
            MockResponse::ok("application/vnd.apple.mpegurl", b"#EXTM3U\n".to_vec()),
        ),
        (
            "/dash.mp4".to_string(),
            MockResponse::ok("application/dash+xml", b"<MPD/>".to_vec()),
        ),
        (
            "/empty.mp4".to_string(),
            MockResponse::ok("video/mp4", Vec::new()),
        ),
        (
            "/err.mp4".to_string(),
            MockResponse::status("500 Internal Server Error", b"boom".to_vec()),
        ),
    ])
    .await;

    // Valid Blossom video
    let good_url = format!("{base_url}/{good_hash}.mp4");
    let good_target = classify_url(&good_url);
    let stored_blossom = cache
        .download_video_to_cache(&good_url, &good_target)
        .await
        .expect("valid blossom video should cache");
    assert!(stored_blossom.starts_with(cache.blossom_root()));
    assert_eq!(std::fs::read(&stored_blossom).unwrap(), video_bytes);

    // Blossom SHA-256 mismatch rejected and cleaned up
    let bad_url = format!("{base_url}/{bad_hash}.mp4");
    let bad_target = classify_url(&bad_url);
    assert!(
        cache
            .download_video_to_cache(&bad_url, &bad_target)
            .await
            .is_err()
    );
    assert!(cache.find_cached_file(&bad_target).is_none());

    // External video cached
    let ext_url = format!("{base_url}/ext.mp4");
    let ext_target = classify_url(&ext_url);
    let stored_ext = cache
        .download_video_to_cache(&ext_url, &ext_target)
        .await
        .expect("external video should cache");
    assert!(stored_ext.starts_with(cache.external_root()));

    // Non-cacheable content types & empty & HTTP error rejected
    for path in [
        "/html.mp4",
        "/hls.mp4",
        "/dash.mp4",
        "/empty.mp4",
        "/err.mp4",
    ] {
        let url = format!("{base_url}{path}");
        let target = classify_url(&url);
        assert!(
            cache.download_video_to_cache(&url, &target).await.is_err(),
            "{path} should be rejected"
        );
        assert!(cache.find_cached_file(&target).is_none());
    }

    // Only the 2 valid videos should be in stats (no leftover temp files).
    let stats = cache.stats();
    assert_eq!(stats.blossom.files, 1);
    assert_eq!(stats.external.files, 1);

    server.abort();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn spawn_video_cache_fallback_and_already_cached_early_return() {
    let rt = tokio::runtime::Runtime::new().expect("create runtime");
    let root = temp_cache_root("spawn-video");
    let cache = MediaCache::new(root.clone());

    let video_bytes = b"\x00\x00\x00\x18ftypisomspawn-video".to_vec();
    let (base_url, hits, server) = rt.block_on(start_mock_server(vec![
        (
            "/first.mp4".to_string(),
            MockResponse::status("404 Not Found", b"gone".to_vec()),
        ),
        (
            "/second.mp4".to_string(),
            MockResponse::ok("video/mp4", video_bytes.clone()),
        ),
    ]));

    // Empty / manifest-only does nothing
    cache.spawn_video_cache(&rt, vec!["https://example.com/live.m3u8".to_string()]);
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    let first_url = format!("{base_url}/first.mp4");
    let second_url = format!("{base_url}/second.mp4");
    let second_target = classify_url(&second_url);

    // First URL fails (404), falls back to second URL.
    cache.spawn_video_cache(&rt, vec![first_url.clone(), second_url.clone()]);
    // Duplicate call with same primary URL while in-flight is ignored.
    cache.spawn_video_cache(&rt, vec![first_url.clone(), second_url.clone()]);

    let found = rt.block_on(async {
        for _ in 0..100 {
            if let Some(path) = cache.find_cached_file(&second_target) {
                return Some(path);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        None
    });
    assert!(
        found.is_some(),
        "spawn_video_cache should cache fallback URL"
    );
    let hits_after_first = hits.load(Ordering::SeqCst);

    // Calling again when already cached returns early without hitting server.
    cache.spawn_video_cache(&rt, vec![first_url, second_url]);
    rt.block_on(async {
        tokio::time::sleep(Duration::from_millis(50)).await;
    });
    assert_eq!(hits.load(Ordering::SeqCst), hits_after_first);

    server.abort();
    let _ = std::fs::remove_dir_all(&root);
}

// ---- Eviction edge cases ----

#[tokio::test]
async fn eviction_cross_bucket_touch_preserves_and_prunes_empty_dirs() {
    let root = temp_cache_root("evict-cross");
    let cache = MediaCache::with_max_size(root.clone(), 20);

    // Under limit returns default summary
    assert_eq!(cache.enforce_max_size(), EvictionSummary::default());

    let b_data = b"0123456789"; // 10 bytes
    let b_hash = sha256_hex(b_data);
    let b_target = CacheTarget::Blossom {
        sha256: b_hash,
        url_ext: Some("bin".to_string()),
    };
    let p_blossom = cache
        .store_bytes(&b_target, b_data, None, MediaKind::Image)
        .await
        .unwrap();

    let e_target1 = classify_url("https://example.com/a.bin");
    let p_ext1 = cache
        .store_bytes(&e_target1, b"abcdefghij", None, MediaKind::Image)
        .await
        .unwrap();

    // Make blossom oldest, ext1 middle.
    set_mtime(&p_blossom, SystemTime::now() - Duration::from_secs(200));
    set_mtime(&p_ext1, SystemTime::now() - Duration::from_secs(100));

    // Touch blossom via touch_file so ext1 becomes oldest.
    touch_file(&p_blossom);

    let e_target2 = classify_url("https://example.com/b.bin");
    let p_ext2 = cache
        .store_bytes(&e_target2, b"klmnopqrst", None, MediaKind::Image)
        .await
        .unwrap();

    assert!(p_blossom.exists(), "touched blossom file must be preserved");
    assert!(!p_ext1.exists(), "oldest external file must be evicted");
    assert!(p_ext2.exists(), "new file must remain");

    // Evicted file's empty fan-out parent directory should be pruned.
    assert!(!p_ext1.parent().unwrap().exists());

    // Protect newly written file even when single file exceeds limit.
    cache.set_max_size_bytes(5);
    let summary = cache.evict_if_needed(Some(&p_blossom));
    assert!(p_blossom.exists(), "protected file must not be evicted");
    assert!(!p_ext2.exists());
    assert_eq!(summary.removed_files, 1);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn is_non_blossom_host_matches_case_insensitively_and_subdomains() {
    // Exact known non-Blossom hosts
    for host in [
        "image.nostr.build",
        "pfp.nostr.build",
        "video.nostr.build",
        "cdn.nostrcheck.me",
        "imgproxy.nostu.be",
    ] {
        assert!(is_non_blossom_host(host), "expected match for {host}");
    }

    // Uppercase and mixed case
    for host in [
        "IMAGE.NOSTR.BUILD",
        "PfP.Nostr.Build",
        "Video.Nostr.BUILD",
        "CDN.NostrCheck.ME",
        "ImgProxy.Nostu.Be",
    ] {
        assert!(is_non_blossom_host(host), "expected match for {host}");
    }

    // Subdomains containing a non-Blossom host
    for host in [
        "sub.image.nostr.build",
        "edge1.video.nostr.build",
        "v2.pfp.nostr.build",
        "a.b.cdn.nostrcheck.me",
        "eu.imgproxy.nostu.be",
    ] {
        assert!(is_non_blossom_host(host), "expected match for {host}");
    }

    // Unrelated hosts and bare parent domains
    for host in [
        "blossom.primal.net",
        "cdn.satellite.earth",
        "example.com",
        "nostr.build",
        "nostrcheck.me",
        "nostu.be",
        "",
    ] {
        assert!(!is_non_blossom_host(host), "expected non-match for {host}");
    }
}

#[test]
fn parse_blossom_url_accepts_root_blobs_and_rejects_nested_and_non_blossom() {
    let hash = "0123456789abcdef".repeat(4);
    let hash_upper = hash.to_ascii_uppercase();

    // Accepts root-level /<sha256> and /<sha256>.<ext> on normal Blossom hosts
    assert_eq!(
        parse_blossom_url(&format!("https://blossom.primal.net/{hash}")),
        Some((hash.clone(), None))
    );
    assert_eq!(
        parse_blossom_url(&format!("https://cdn.satellite.earth/{hash}.mp4")),
        Some((hash.clone(), Some("mp4".to_string())))
    );
    assert_eq!(
        parse_blossom_url(&format!(
            "  https://media.example.org/{hash_upper}.JPEG?v=1#t=2  "
        )),
        Some((hash.clone(), Some("jpg".to_string())))
    );

    // Rejects non-Blossom hosts (exact, mixed case, subdomain)
    for host in [
        "image.nostr.build",
        "pfp.nostr.build",
        "video.nostr.build",
        "cdn.nostrcheck.me",
        "imgproxy.nostu.be",
        "IMAGE.NOSTR.BUILD",
        "sub.video.nostr.build",
        "edge.cdn.nostrcheck.me",
    ] {
        let url = format!("https://{host}/{hash}.mp4");
        assert_eq!(parse_blossom_url(&url), None, "should reject {url}");
    }

    // Rejects nested paths
    for path in [
        format!("/blobs/{hash}.mp4"),
        format!("/a/b/{hash}.jpg"),
        format!("/v1/{hash}.jpg"),
        format!("/insecure/{hash}.jpg"),
        format!("/thumb/{hash}.jpg"),
        format!("/nested/{hash}"),
    ] {
        let url = format!("https://blossom.primal.net{path}");
        assert_eq!(parse_blossom_url(&url), None, "should reject {url}");
    }
}

#[test]
fn is_cacheable_video_url_filters_hls_playlists_and_segments() {
    // Rejected HLS playlists and segments, including uppercase and query strings
    for url in [
        "https://cdn.example.com/stream/playlist.m3u8",
        "https://cdn.example.com/stream/PLAYLIST.M3U8",
        "https://cdn.example.com/stream/master.m3u8?token=abc&exp=999",
        "https://cdn.example.com/stream/master.M3U8?v=2#frag",
        "https://cdn.example.com/stream/manifest.mpd",
        "https://cdn.example.com/stream/MANIFEST.MPD?sig=1",
        "https://cdn.example.com/stream/seg001.ts",
        "https://cdn.example.com/stream/SEG001.TS",
        "https://cdn.example.com/stream/seg001.ts?part=1",
        "https://cdn.example.com/stream/seg001.TS?token=xyz",
        "https://cdn.example.com/stream/chunk001.m4s",
        "https://cdn.example.com/stream/CHUNK001.M4S",
        "https://cdn.example.com/stream/chunk001.m4s?range=0-100",
        "https://cdn.example.com/stream/chunk001.M4S?a=b",
    ] {
        assert!(!is_cacheable_video_url(url), "should reject {url}");
    }

    // Accepted normal video URLs
    for url in [
        "https://cdn.example.com/video.mp4",
        "https://cdn.example.com/VIDEO.MP4?download=1",
        "http://cdn.example.com/clip.webm",
        "https://cdn.example.com/clip.WEBM?quality=720p",
        "https://blossom.primal.net/0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.mp4",
        "https://blossom.primal.net/0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    ] {
        assert!(is_cacheable_video_url(url), "should accept {url}");
    }
}
