use super::*;

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "nostube-saved-{label}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn video(id: &str, title: &str, urls: &[&str]) -> VideoItem {
    let mut video = crate::adhoc_video_from_local_path(Path::new("/x.mp4"));
    video.id = id.into();
    video.kind = 21;
    video.pubkey = "author".into();
    video.title = title.into();
    video.video_urls = urls.iter().map(|url| url.to_string()).collect();
    video
}

#[test]
fn later_list_toggles_and_survives_a_restart() {
    let dir = temp_dir("later");
    let mut saved = SavedVideos::load(dir.clone());
    let (a, b) = (video("a", "A", &[]), video("b", "B", &[]));
    assert!(saved.toggle_later(&a));
    assert!(saved.toggle_later(&b));
    assert_eq!(saved.later[0].id, "b");
    // A newer version of the same video.
    let mut newer = video("a2", "A", &[]);
    newer.alias_ids = vec!["a".into()];
    assert!(saved.is_later(&newer));
    assert!(!saved.toggle_later(&newer));
    crate::persist::flush();
    let again = SavedVideos::load(dir.clone());
    assert_eq!(again.later.len(), 1);
    assert!(again.is_later(&b) && !again.is_later(&a));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unreadable_list_is_kept_aside_and_unfinished_downloads_go() {
    let dir = temp_dir("broken");
    std::fs::write(dir.join("later.json"), "{broken").unwrap();
    std::fs::write(dir.join("x.part"), "half").unwrap();
    let saved = SavedVideos::load(dir.clone());
    assert!(saved.later.is_empty());
    assert!(dir.join("later.unreadable").is_file());
    assert!(!dir.join("x.part").exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn files_stay_inside_the_folder() {
    let dir = temp_dir("paths");
    let outside = dir.with_extension("outside");
    std::fs::write(&outside, "keep me").unwrap();
    let mut saved = SavedVideos::load(dir.clone());
    let item = video("a", "A", &[]);
    let name = format!("../{}", outside.file_name().unwrap().to_str().unwrap());
    saved.add_file(item.clone(), name, 7);
    assert_eq!(saved.file_of(&item), None);
    saved.delete_file(&item).unwrap();
    assert!(outside.is_file());
    let _ = std::fs::remove_file(outside);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn names_are_readable_and_safe() {
    let stem = file_stem(&video("a", " ../My: \"Best\"\n Video?. ", &[]));
    assert!(stem.starts_with("My Best Video ["), "{stem}");
    assert!(!stem.contains(['/', '\\', ':', '"', '?', '\n']));
    let other = file_stem(&video("b", " ../My: \"Best\"\n Video?. ", &[]));
    assert_ne!(stem, other);
    assert_eq!(file_stem(&video("a", "...", &[])).len(), 10);
    assert!(file_stem(&video("a", &"ü".repeat(500), &[])).len() < 240);
}

#[test]
fn only_whole_files_can_be_saved() {
    assert!(can_save(&video("a", "", &["https://a.example/v.mp4"])));
    assert!(!can_save(&video("a", "", &["https://a.example/v.m3u8"])));
    assert!(!can_save(&video("file:/v.mp4", "", &["/v.mp4"])));
}

#[test]
fn saves_plays_and_deletes_a_file() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let dir = temp_dir("download");
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let body = vec![7u8; 100_000];
    let sent = body.clone();
    let port = runtime.block_on(async move {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = server.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = server.accept().await.unwrap();
                let mut request = [0u8; 4096];
                let read = stream.read(&mut request).await.unwrap();
                let missing = request[..read].starts_with(b"GET /missing");
                let head = if missing {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_owned()
                } else {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        sent.len()
                    )
                };
                stream.write_all(head.as_bytes()).await.unwrap();
                if !missing {
                    stream.write_all(&sent).await.unwrap();
                }
            }
        });
        port
    });
    let base = format!("http://127.0.0.1:{port}");
    let (missing, good) = (format!("{base}/missing.mp4"), format!("{base}/v.mp4"));
    let cache = || MediaCache::new(dir.join("cache"));
    let progress = Arc::new(Progress::default());
    assert_eq!(progress.percent(), None);

    let item = video("a", "Film", &[&missing, &good]);
    let job = save_file(item.clone(), dir.clone(), cache(), progress.clone());
    let (name, bytes) = runtime.block_on(job).unwrap();
    assert_eq!(bytes, body.len() as u64);
    assert_eq!(progress.percent(), Some(100));

    let mut saved = SavedVideos::load(dir.clone());
    saved.add_file(item.clone(), name, bytes);
    let path = saved.file_of(&item).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), body);
    assert_eq!(saved.total_bytes(), bytes);
    saved.delete_file(&item).unwrap();
    assert!(!path.exists() && saved.files.is_empty());

    let gone = video("b", "Gone", &[&missing]);
    let job = save_file(gone, dir.clone(), cache(), Default::default());
    assert!(runtime.block_on(job).is_err());
    let left = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "part"));
    assert_eq!(left.count(), 0);
    crate::persist::flush();
    let _ = std::fs::remove_dir_all(dir);
}
