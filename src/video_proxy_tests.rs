use super::*;

fn temp_cache_root(name: &str) -> PathBuf {
    let seq = SIDECAR_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "nostube-video-proxy-test-{name}-{}-{seq}",
        std::process::id()
    ))
}

struct MockUpstream {
    base_url: String,
    bytes_served: Arc<AtomicU64>,
    shutdown: watch::Sender<bool>,
}

impl Drop for MockUpstream {
    fn drop(&mut self) {
        let _ = self.shutdown.send(true);
    }
}

fn spawn_mock_server(
    rt: &tokio::runtime::Runtime,
    routes: HashMap<String, MockRoute>,
) -> MockUpstream {
    let std_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    std_listener.set_nonblocking(true).unwrap();
    let port = std_listener.local_addr().unwrap().port();
    let _enter = rt.enter();
    let listener = TcpListener::from_std(std_listener).unwrap();

    let bytes_served = Arc::new(AtomicU64::new(0));
    let (tx, mut rx) = watch::channel(false);
    let routes = Arc::new(routes);
    let counter = Arc::clone(&bytes_served);

    rt.spawn(async move {
        loop {
            tokio::select! {
                _ = rx.changed() => break,
                res = listener.accept() => {
                    let Ok((mut stream, _)) = res else { break };
                    let routes = Arc::clone(&routes);
                    let counter = Arc::clone(&counter);
                    tokio::spawn(async move {
                        while let Ok(Some(req)) = read_http_request(&mut stream).await {
                            let Some(route) = routes.get(&req.target) else {
                                let _ = write_simple_response(
                                    &mut stream,
                                    "404 Not Found",
                                    req.keep_alive,
                                    &[],
                                    b"missing",
                                )
                                .await;
                                if !req.keep_alive {
                                    break;
                                }
                                continue;
                            };
                            match route {
                                MockRoute::Status(code) => {
                                    let _ = write_simple_response(
                                        &mut stream,
                                        code,
                                        req.keep_alive,
                                        &[],
                                        b"err",
                                    )
                                    .await;
                                }
                                MockRoute::RangeBytes { data, content_type } => {
                                    let total = data.len() as u64;
                                    if let Some(raw_range) = req.range_header.as_deref() {
                                        if let Some((s, e)) = parse_range_header(raw_range)
                                            .and_then(|r| r.resolve(total))
                                        {
                                            let slice = &data[s as usize..e as usize];
                                            counter.fetch_add(slice.len() as u64, Ordering::SeqCst);
                                            let hdr = format!(
                                                "HTTP/1.1 206 Partial Content\r\nContent-Type: {content_type}\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {s}-{}/{total}\r\nContent-Length: {}\r\nConnection: {}\r\n\r\n",
                                                e - 1,
                                                slice.len(),
                                                if req.keep_alive { "keep-alive" } else { "close" }
                                            );
                                            if stream.write_all(hdr.as_bytes()).await.is_err() {
                                                break;
                                            }
                                            if req.method != "HEAD"
                                                && stream.write_all(slice).await.is_err()
                                            {
                                                break;
                                            }
                                        } else {
                                            let _ = write_simple_response(
                                                &mut stream,
                                                "416 Range Not Satisfiable",
                                                req.keep_alive,
                                                &[("Content-Range", format!("bytes */{total}"))],
                                                b"",
                                            )
                                            .await;
                                        }
                                    } else {
                                        counter.fetch_add(total, Ordering::SeqCst);
                                        let hdr = format!(
                                            "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nAccept-Ranges: bytes\r\nContent-Length: {total}\r\nConnection: {}\r\n\r\n",
                                            if req.keep_alive { "keep-alive" } else { "close" }
                                        );
                                        if stream.write_all(hdr.as_bytes()).await.is_err() {
                                            break;
                                        }
                                        if req.method != "HEAD"
                                            && stream.write_all(data).await.is_err()
                                        {
                                            break;
                                        }
                                    }
                                }
                                MockRoute::NoRangeBytes { data, content_type } => {
                                    let total = data.len() as u64;
                                    counter.fetch_add(total, Ordering::SeqCst);
                                    let hdr = format!(
                                        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {total}\r\nConnection: {}\r\n\r\n",
                                        if req.keep_alive { "keep-alive" } else { "close" }
                                    );
                                    if stream.write_all(hdr.as_bytes()).await.is_err() {
                                        break;
                                    }
                                    if req.method != "HEAD"
                                        && stream.write_all(data).await.is_err()
                                    {
                                        break;
                                    }
                                }
                            }
                            let _ = stream.flush().await;
                            if !req.keep_alive {
                                break;
                            }
                        }
                    });
                }
            }
        }
    });

    MockUpstream {
        base_url: format!("http://127.0.0.1:{port}"),
        bytes_served,
        shutdown: tx,
    }
}

enum MockRoute {
    RangeBytes {
        data: Vec<u8>,
        content_type: &'static str,
    },
    NoRangeBytes {
        data: Vec<u8>,
        content_type: &'static str,
    },
    Status(&'static str),
}

fn wait_for_cached(cache: &MediaCache, target: &CacheTarget) -> PathBuf {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        if let Some(path) = cache.find_cached_file(target) {
            return path;
        }
        if std::time::Instant::now() >= deadline {
            panic!("timed out waiting for cached file for {:?}", target);
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn make_fake_mp4_payload(len: usize) -> Vec<u8> {
    let mut data: Vec<u8> = (0..len).map(|i| (i * 31 % 251) as u8).collect();
    if data.len() >= 12 {
        data[4..8].copy_from_slice(b"ftyp");
        data[8..12].copy_from_slice(b"isom");
    }
    data
}

#[test]
fn range_set_insert_merge_and_next_segment() {
    let mut rs = RangeSet::new();
    assert!(rs.is_empty());
    assert_eq!(rs.covered_bytes(), 0);
    assert!(!rs.is_complete(0));
    assert!(!rs.is_complete(100));

    // Ignore empty/inverted ranges.
    rs.insert(10, 10);
    rs.insert(20, 10);
    assert!(rs.is_empty());

    rs.insert(10, 20);
    rs.insert(40, 50);
    assert_eq!(rs.intervals(), &[(10, 20), (40, 50)]);
    assert_eq!(rs.covered_bytes(), 20);

    // Adjacent merge on right and left.
    rs.insert(20, 30);
    assert_eq!(rs.intervals(), &[(10, 30), (40, 50)]);
    rs.insert(30, 40);
    assert_eq!(rs.intervals(), &[(10, 50)]);

    // Overlapping insert across edges and interior.
    rs.insert(15, 25);
    assert_eq!(rs.intervals(), &[(10, 50)]);
    rs.insert(0, 15);
    rs.insert(45, 100);
    assert_eq!(rs.intervals(), &[(0, 100)]);
    assert!(rs.is_complete(100));
    assert!(!rs.is_complete(101));

    // Check next_segment across gaps.
    let mut gaps = RangeSet::new();
    gaps.insert(10, 20);
    gaps.insert(50, 70);
    assert_eq!(gaps.next_segment(0, 100), Segment::Missing(10));
    assert_eq!(gaps.next_segment(0, 5), Segment::Missing(5));
    assert_eq!(gaps.next_segment(10, 100), Segment::Cached(20));
    assert_eq!(gaps.next_segment(15, 18), Segment::Cached(18));
    assert_eq!(gaps.next_segment(20, 100), Segment::Missing(50));
    assert_eq!(gaps.next_segment(50, 60), Segment::Cached(60));
    assert_eq!(gaps.next_segment(70, 100), Segment::Missing(100));
}

#[test]
fn parse_and_resolve_range_headers() {
    assert_eq!(
        parse_range_header("bytes=0-99"),
        Some(ByteRange::FromTo { start: 0, end: 99 })
    );
    assert_eq!(
        ByteRange::FromTo { start: 0, end: 99 }.resolve(1000),
        Some((0, 100))
    );
    assert_eq!(
        parse_range_header("bytes=50-"),
        Some(ByteRange::From { start: 50 })
    );
    assert_eq!(ByteRange::From { start: 50 }.resolve(100), Some((50, 100)));
    assert_eq!(
        parse_range_header("bytes=-20"),
        Some(ByteRange::Suffix { len: 20 })
    );
    assert_eq!(ByteRange::Suffix { len: 20 }.resolve(100), Some((80, 100)));
    assert_eq!(ByteRange::Suffix { len: 500 }.resolve(100), Some((0, 100)));

    // Out-of-range.
    assert_eq!(ByteRange::From { start: 100 }.resolve(100), None);
    assert_eq!(
        ByteRange::FromTo {
            start: 100,
            end: 150
        }
        .resolve(100),
        None
    );
    assert_eq!(ByteRange::Suffix { len: 0 }.resolve(100), None);
    assert_eq!(
        ByteRange::FromTo {
            start: 90,
            end: 200
        }
        .resolve(100),
        Some((90, 100))
    );

    // Invalid syntax.
    assert_eq!(parse_range_header("items=0-10"), None);
    assert_eq!(parse_range_header("bytes=-"), None);
    assert_eq!(parse_range_header("bytes=abc-def"), None);
    assert_eq!(parse_range_header("bytes=50-10"), None);
    assert_eq!(parse_range_header("bytes=0-1, 2-3"), None);
}

#[test]
fn sequential_read_uses_single_bandwidth_and_caches_blossom() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();

    let payload = make_fake_mp4_payload(4096);
    let sha256 = hex_encode(&Sha256::digest(&payload));
    let path = format!("/{sha256}.mp4");

    let mut routes = HashMap::new();
    routes.insert(
        path.clone(),
        MockRoute::RangeBytes {
            data: payload.clone(),
            content_type: "video/mp4",
        },
    );
    let upstream = spawn_mock_server(&rt, routes);

    let root = temp_cache_root("sequential");
    let cache = MediaCache::new(root.clone());
    let proxy = VideoProxy::start(&rt, cache.clone()).unwrap();

    let url = format!("{}{path}", upstream.base_url);
    let proxy_url = proxy.proxy_url_for(vec![url.clone()]).unwrap();
    assert!(proxy.is_proxy_url(&proxy_url));
    assert_eq!(proxy.original_urls_for(&proxy_url), Some(vec![url.clone()]));
    assert!(proxy_url.ends_with(".mp4"));

    let client = reqwest::Client::new();
    let body1 = rt.block_on(async {
        let resp = client.get(&proxy_url).send().await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers()
                .get("accept-ranges")
                .and_then(|v| v.to_str().ok()),
            Some("bytes")
        );
        resp.bytes().await.unwrap().to_vec()
    });
    assert_eq!(body1, payload);
    assert_eq!(
        upstream.bytes_served.load(Ordering::SeqCst),
        payload.len() as u64,
        "first full read should download exactly 1x file size"
    );

    let target = classify_url(&url);
    wait_for_cached(&cache, &target);

    // Second request must be served entirely from disk cache (0 upstream bytes).
    let body2 = rt.block_on(async {
        let resp = client.get(&proxy_url).send().await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        resp.bytes().await.unwrap().to_vec()
    });
    assert_eq!(body2, payload);
    assert_eq!(
        upstream.bytes_served.load(Ordering::SeqCst),
        payload.len() as u64,
        "second read must hit finalized cache with zero upstream bytes"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn out_of_order_seeks_reuse_cached_ranges_and_finalize() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();

    let payload = make_fake_mp4_payload(2000);
    let path = "/seek-video.mp4".to_string();

    let mut routes = HashMap::new();
    routes.insert(
        path.clone(),
        MockRoute::RangeBytes {
            data: payload.clone(),
            content_type: "video/mp4",
        },
    );
    let upstream = spawn_mock_server(&rt, routes);

    let root = temp_cache_root("seek");
    let cache = MediaCache::new(root.clone());
    let proxy = VideoProxy::start(&rt, cache.clone()).unwrap();

    let url = format!("{}{path}", upstream.base_url);
    let proxy_url = proxy.proxy_url_for(vec![url.clone()]).unwrap();
    let target = classify_url(&url);
    let client = reqwest::Client::new();

    // 1. Tail read (like MP4 moov atom at end of file).
    let tail = rt.block_on(async {
        let resp = client
            .get(&proxy_url)
            .header(RANGE, "bytes=1500-1999")
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            resp.headers()
                .get(CONTENT_RANGE)
                .and_then(|v| v.to_str().ok()),
            Some("bytes 1500-1999/2000")
        );
        resp.bytes().await.unwrap().to_vec()
    });
    assert_eq!(tail, &payload[1500..2000]);
    assert!(cache.find_cached_file(&target).is_none());
    assert_eq!(cache.stats().total_files(), 0);

    // 2. Out-of-range request returns 416.
    let status_416 = rt.block_on(async {
        let resp = client
            .get(&proxy_url)
            .header(RANGE, "bytes=2000-2500")
            .send()
            .await
            .unwrap();
        (
            resp.status(),
            resp.headers()
                .get(CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned),
        )
    });
    assert_eq!(status_416.0, StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(status_416.1.as_deref(), Some("bytes */2000"));

    // 3. Head read.
    let head = rt.block_on(async {
        let resp = client
            .get(&proxy_url)
            .header(RANGE, "bytes=0-799")
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
        resp.bytes().await.unwrap().to_vec()
    });
    assert_eq!(head, &payload[0..800]);

    // 4. Full read covering already-cached head + missing middle + already-cached tail.
    let full = rt.block_on(async {
        let resp = client.get(&proxy_url).send().await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        resp.bytes().await.unwrap().to_vec()
    });
    assert_eq!(full, payload);
    assert_eq!(
        upstream.bytes_served.load(Ordering::SeqCst),
        payload.len() as u64,
        "out-of-order seeks + final full read must fetch each byte exactly once"
    );
    wait_for_cached(&cache, &target);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn blossom_sha256_mismatch_is_not_finalized() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();

    let corrupt_payload = make_fake_mp4_payload(1024);
    let wrong_hash = "b".repeat(64);
    let path = format!("/{wrong_hash}.mp4");

    let mut routes = HashMap::new();
    routes.insert(
        path.clone(),
        MockRoute::RangeBytes {
            data: corrupt_payload.clone(),
            content_type: "video/mp4",
        },
    );
    let upstream = spawn_mock_server(&rt, routes);

    let root = temp_cache_root("bad-hash");
    let cache = MediaCache::new(root.clone());
    let proxy = VideoProxy::start(&rt, cache.clone()).unwrap();

    let url = format!("{}{path}", upstream.base_url);
    let proxy_url = proxy.proxy_url_for(vec![url.clone()]).unwrap();
    let client = reqwest::Client::new();

    let body = rt.block_on(async {
        client
            .get(&proxy_url)
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap()
            .to_vec()
    });
    assert_eq!(body, corrupt_payload);

    let target = classify_url(&url);
    let dir = cache.fan_out_dir(&target);
    let part_path = dir.join(format!(".{}.part", target.key()));
    let sidecar_path = dir.join(format!(".{}.part.json", target.key()));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while (part_path.exists() || sidecar_path.exists()) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(
        !part_path.exists() && !sidecar_path.exists(),
        "corrupt blossom part and sidecar files must be removed"
    );
    assert!(
        cache.find_cached_file(&target).is_none(),
        "corrupt blossom payload must not be finalized"
    );
    assert_eq!(cache.stats().total_files(), 0);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn falls_back_to_second_mirror_and_caches() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();

    let payload = make_fake_mp4_payload(1500);
    let sha256 = hex_encode(&Sha256::digest(&payload));
    let path = format!("/{sha256}.mp4");

    let mut routes_bad = HashMap::new();
    routes_bad.insert(path.clone(), MockRoute::Status("500 Internal Server Error"));
    let bad_upstream = spawn_mock_server(&rt, routes_bad);

    let mut routes_good = HashMap::new();
    routes_good.insert(
        path.clone(),
        MockRoute::RangeBytes {
            data: payload.clone(),
            content_type: "video/mp4",
        },
    );
    let good_upstream = spawn_mock_server(&rt, routes_good);

    let root = temp_cache_root("fallback");
    let cache = MediaCache::new(root.clone());
    let proxy = VideoProxy::start(&rt, cache.clone()).unwrap();

    let url1 = format!("{}{path}", bad_upstream.base_url);
    let url2 = format!("{}{path}", good_upstream.base_url);
    let proxy_url = proxy
        .proxy_url_for(vec![url1.clone(), url2.clone()])
        .unwrap();
    let client = reqwest::Client::new();

    let body = rt.block_on(async {
        client
            .get(&proxy_url)
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap()
            .to_vec()
    });
    assert_eq!(body, payload);
    assert_eq!(
        good_upstream.bytes_served.load(Ordering::SeqCst),
        payload.len() as u64
    );
    wait_for_cached(&cache, &classify_url(&url1));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn no_range_upstream_falls_back_to_200_stream_and_caches() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();

    let payload = make_fake_mp4_payload(1200);
    let path = "/norange.mp4".to_string();

    let mut routes = HashMap::new();
    routes.insert(
        path.clone(),
        MockRoute::NoRangeBytes {
            data: payload.clone(),
            content_type: "video/mp4",
        },
    );
    let upstream = spawn_mock_server(&rt, routes);

    let root = temp_cache_root("norange");
    let cache = MediaCache::new(root.clone());
    let proxy = VideoProxy::start(&rt, cache.clone()).unwrap();

    let url = format!("{}{path}", upstream.base_url);
    let proxy_url = proxy.proxy_url_for(vec![url.clone()]).unwrap();
    let client = reqwest::Client::new();

    let body = rt.block_on(async {
        let resp = client.get(&proxy_url).send().await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers()
                .get("accept-ranges")
                .and_then(|v| v.to_str().ok()),
            Some("none")
        );
        resp.bytes().await.unwrap().to_vec()
    });
    assert_eq!(body, payload);
    assert_eq!(
        upstream.bytes_served.load(Ordering::SeqCst),
        payload.len() as u64
    );
    wait_for_cached(&cache, &classify_url(&url));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn rejects_hls_manifest_urls() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let root = temp_cache_root("hls");
    let proxy = VideoProxy::start(&rt, MediaCache::new(root.clone())).unwrap();
    assert_eq!(
        proxy.proxy_url_for(vec!["https://example.com/live/master.m3u8".to_string()]),
        None
    );
    assert_eq!(
        proxy.proxy_url_for(vec!["https://example.com/live/stream.mpd".to_string()]),
        None
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn oversized_video_redirects_and_skips_disk_cache() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();

    let payload = make_fake_mp4_payload(4096);
    let path = "/big/video.mp4".to_string();
    let mut routes = HashMap::new();
    routes.insert(
        path.clone(),
        MockRoute::RangeBytes {
            data: payload,
            content_type: "video/mp4",
        },
    );
    let upstream = spawn_mock_server(&rt, routes);
    let upstream_url = format!("{}{path}", upstream.base_url);

    let root = temp_cache_root("oversized-redirect");
    let cache = MediaCache::new(root.clone());
    // Set limit below payload size (4096 bytes) so the proxy bypasses caching.
    let proxy = VideoProxy::with_options(&rt, cache.clone(), None, 1024).unwrap();
    let proxy_url = proxy.proxy_url_for(vec![upstream_url.clone()]).unwrap();

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    let (status1, loc1, status2, loc2) = rt.block_on(async {
        let r1 = client
            .get(&proxy_url)
            .header(RANGE, "bytes=0-")
            .send()
            .await
            .unwrap();
        let s1 = r1.status();
        let l1 = r1
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);

        // Second request should redirect immediately from cached probe info without re-probing.
        let r2 = client
            .get(&proxy_url)
            .header(RANGE, "bytes=2048-")
            .send()
            .await
            .unwrap();
        let s2 = r2.status();
        let l2 = r2
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        (s1, l1, s2, l2)
    });

    assert_eq!(status1, StatusCode::FOUND);
    assert_eq!(loc1.as_deref(), Some(upstream_url.as_str()));
    assert_eq!(status2, StatusCode::FOUND);
    assert_eq!(loc2.as_deref(), Some(upstream_url.as_str()));
    // Only the initial 1-byte Range probe hit upstream.
    assert_eq!(upstream.bytes_served.load(Ordering::Relaxed), 1);

    let target = classify_url(&upstream_url);
    assert!(cache.find_cached_file(&target).is_none());
    let dir = cache.fan_out_dir(&target);
    assert!(!dir.join(format!(".{}.part", target.key())).exists());
    assert!(!dir.join(format!(".{}.part.json", target.key())).exists());

    let _ = std::fs::remove_dir_all(&root);
}
