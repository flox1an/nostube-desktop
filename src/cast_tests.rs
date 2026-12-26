use super::*;

fn urls(list: &[&str]) -> Vec<String> {
    list.iter().map(|url| url.to_string()).collect()
}

#[test]
fn only_web_addresses_of_known_formats_are_sent() {
    let mp4 = "https://example.com/a.MP4?x=1";
    let found = playable(&urls(&[
        "/Users/me/a.mp4",
        "file:///a.mp4",
        "https://example.com/a.mkv",
        mp4,
    ]));
    assert_eq!(found, Some((mp4.to_owned(), "video/mp4")));
    let kind = |url: &str| playable(&urls(&[url])).map(|(_, kind)| kind);
    assert_eq!(
        kind("https://e.com/live.m3u8"),
        Some("application/x-mpegURL")
    );
    assert_eq!(kind("https://e.com/v.webm"), Some("video/webm"));
    assert_eq!(kind("https://e.com/v1.2/abcdef"), Some("video/mp4"));
    assert_eq!(kind("https://e.com/v.mov"), None);
}

/// `NOSTUBE_CAST_TEST=127.0.0.1:8009 cargo test cast -- --ignored` against a test device.
#[test]
#[ignore = "needs a device"]
fn plays_on_a_device() {
    crate::startup::choose_tls();
    let address = std::env::var("NOSTUBE_CAST_TEST").unwrap().parse().unwrap();
    let device = Device {
        name: "Test".into(),
        address,
    };
    let media = CastMedia {
        title: "Title".into(),
        url: "https://example.com/a.mp4".into(),
        content_type: "video/mp4",
        live: false,
        start_secs: 7.0,
    };
    let session = start(device, media).unwrap();
    let wait = |what: &str, done: &dyn Fn(&Status) -> bool| {
        let end = Instant::now() + Duration::from_secs(6);
        while !done(&session.status()) {
            assert!(Instant::now() < end, "{what}: {:?}", session.status());
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    wait("plays", &|s| s.phase == Phase::Playing && s.position >= 7.0);
    assert_eq!(session.status().duration, Some(100.0));
    // Devices end a connection that does not answer their pings for about eight seconds.
    std::thread::sleep(Duration::from_secs(11));
    assert_eq!(session.status().phase, Phase::Playing);
    session.send(Command::Pause);
    wait("pauses", &|s| s.phase == Phase::Paused);
    session.send(Command::Seek(50.0));
    wait("seeks", &|s| s.position >= 50.0);
    session.send(Command::Volume(0.25));
    wait("volume", &|s| s.volume == 0.25);
    session.send(Command::Play);
    wait("goes on", &|s| s.phase == Phase::Playing);
    session.send(Command::Stop);
    wait("stops", &|s| s.phase == Phase::Ended);
}
