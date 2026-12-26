//! Runs the attacks against the real libmpv: its rules differ between versions.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::super::ffi::*;
use super::*;

struct Player(*mut MpvHandle);

impl Player {
    fn new() -> Self {
        // SAFETY: A fresh handle that only this test uses.
        let mpv = unsafe { mpv_create() };
        assert!(!mpv.is_null());
        for (name, value) in [(c"vo", c"null"), (c"ao", c"null"), (c"ytdl", c"no")] {
            assert!(set_option_string(mpv, name, value) >= 0);
        }
        assert!(unsafe { mpv_initialize(mpv) } >= 0);
        Self(mpv)
    }

    /// What mpv ends up playing, `None` if it refuses.
    fn play(&self, source: &Source) -> Option<String> {
        assert!(source.apply(self.0));
        assert!(run_command(self.0, &["loadfile", &source.url, "replace"]) >= 0);
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut started = false;
        while Instant::now() < deadline {
            // SAFETY: The event is valid until the next call.
            let event = unsafe { &*mpv_wait_event(self.0, 0.2) };
            match event.event_id {
                MPV_EVENT_START_FILE => started = true,
                MPV_EVENT_FILE_LOADED if started => return get_string_property(self.0, c"path"),
                MPV_EVENT_END_FILE if started => {
                    // SAFETY: This event comes with `mpv_event_end_file`.
                    let end = unsafe { &*(event.data as *const MpvEventEndFile) };
                    if end.reason == MPV_END_FILE_REASON_ERROR {
                        return None;
                    }
                }
                _ => {}
            }
        }
        panic!("mpv did not decide about {}", source.url);
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // SAFETY: Not used afterwards.
        unsafe { mpv_terminate_destroy(self.0) };
    }
}

fn wav() -> Vec<u8> {
    let samples = 8000u32;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + samples).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    out.extend(8000u32.to_le_bytes());
    out.extend(8000u32.to_le_bytes());
    out.extend(b"\x01\0\x08\0data");
    out.extend(samples.to_le_bytes());
    out.resize(out.len() + samples as usize, 128);
    out
}

fn serve(files: HashMap<String, Vec<u8>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buf = [0; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..n]).into_owned();
            let path = request.split(' ').nth(1).unwrap_or_default();
            let (status, body) = match files.get(path) {
                Some(body) => ("200 OK", body.as_slice()),
                None => ("404 Not Found", &b""[..]),
            };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(body);
        }
    });
    base
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("nostube-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("cache")).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> String {
        // mpv returns paths the way the system writes them, on Windows with backslashes.
        let path = self.0.join(name.split('/').collect::<PathBuf>());
        std::fs::write(&path, bytes).unwrap();
        path.to_str().unwrap().to_string()
    }

    fn source(&self, raw: &str) -> Source {
        Source::with_foreign(raw, &[&self.0.join("cache")]).unwrap()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn foreign_sources_cannot_open_the_users_files() {
    let dir = TempDir::new("mpv-source");
    let private = dir.write("private.wav", &wav());
    let private_url = url::Url::from_file_path(&private).unwrap();
    let hls_start = "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:1,\n";
    let attacks = [
        ("list.mp4", format!("#EXTM3U\n{private}\n")),
        ("edl.mp4", format!("# mpv EDL v0\n{private}\n")),
        (
            "hls.m3u8",
            format!("{hls_start}{private_url}\n#EXT-X-ENDLIST\n"),
        ),
    ];
    let mut files: HashMap<String, Vec<u8>> = attacks
        .iter()
        .map(|(name, text)| (format!("/{name}"), text.clone().into_bytes()))
        .collect();
    files.insert("/ok.wav".into(), wav());
    files.insert(
        "/ok.m3u8".into(),
        format!("{hls_start}ok.wav\n#EXT-X-ENDLIST\n").into_bytes(),
    );
    let server = serve(files);
    let player = Player::new();

    for (name, text) in &attacks {
        let cached = dir.write(&format!("cache/{name}"), text.as_bytes());
        assert_eq!(player.play(&dir.source(&cached)), None, "cached {name}");
        let remote = dir.source(&format!("{server}/{name}"));
        assert_eq!(player.play(&remote), None, "remote {name}");
        // Proves that the attack works without the limits, and that they are lifted again.
        let own = dir.write(name, text.as_bytes());
        assert!(player.play(&dir.source(&own)).is_some(), "own {name}");
    }

    for name in ["ok.wav", "ok.m3u8"] {
        let url = format!("{server}/{name}");
        assert_eq!(player.play(&dir.source(&url)), Some(url));
    }
    let cached = dir.write("cache/ok.wav", &wav());
    assert_eq!(player.play(&dir.source(&cached)), Some(cached));
    assert_eq!(player.play(&dir.source(&private)), Some(private));
}

#[test]
fn trusts_only_files_outside_the_cache() {
    let root = std::env::temp_dir();
    let cache = root.join("cache");
    let trust = |raw: &str| Source::with_foreign(raw, &[&cache]).map(|source| source.trust);
    let path = |path: PathBuf| path.to_str().unwrap().to_string();
    assert_eq!(trust(&path(root.join("a.mp4"))), Some(Trust::Own));
    assert_eq!(trust(&path(cache.join("a.mp4"))), Some(Trust::Strict));
    assert_eq!(trust("https://cdn.example/a.mp4"), Some(Trust::Strict));
    for raw in ["", "a.mp4", "../a.mp4", "lavf://x", "file:///a.mp4", "-"] {
        assert_eq!(trust(raw), None, "{raw}");
    }
    let odd = Source::with_foreign("ht\ttp://cdn.example/a.mp4", &[&cache]).unwrap();
    assert_eq!(odd.url, "http://cdn.example/a.mp4");
}
