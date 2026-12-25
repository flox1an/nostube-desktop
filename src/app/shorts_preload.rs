//! Fetches the start of the coming Shorts into the video cache, so that they play at once.
//! It asks the app's own caching proxy, exactly as the player will later.

use crate::*;

/// The Short after the current one and the one after that.
const AHEAD: usize = 2;
/// Enough for most Shorts as a whole, and for the first seconds of a long one.
const HEAD_BYTES: u64 = 8 * 1024 * 1024;
/// Many MP4 files keep their index at the end; the player needs it to start.
const TAIL_BYTES: u64 = 512 * 1024;
/// The Short on screen loads first, and fast scrolling starts no downloads.
const DELAY: Duration = Duration::from_millis(800);

/// The positions to fetch, nearest first, in the direction of the last step.
fn coming(len: usize, current: usize, direction: isize) -> Vec<usize> {
    (1..=AHEAD as isize)
        .filter_map(|step| current.checked_add_signed(step * direction.signum()))
        .filter(|index| *index < len)
        .collect()
}

/// The size of the whole file, from `Content-Range: bytes 0-1/1234`.
fn total_size(content_range: &str) -> Option<u64> {
    content_range.rsplit_once('/')?.1.trim().parse().ok()
}

#[derive(Default)]
pub(crate) struct ShortsPreload {
    /// Ids of the videos the running task is for.
    ids: Vec<String>,
    task: Option<tokio::task::AbortHandle>,
}

impl ShortsPreload {
    fn stop(&mut self) {
        self.ids.clear();
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

async fn fetch(client: &reqwest::Client, url: &str, range: String) -> Option<u64> {
    let mut response = client
        .get(url)
        .header(reqwest::header::RANGE, range)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    // A server without ranges would send everything: leave that to the player.
    if response.status() != reqwest::StatusCode::PARTIAL_CONTENT {
        return None;
    }
    let total = response
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|value| value.to_str().ok())
        .and_then(total_size);
    // Read and drop: the proxy stores the bytes as they pass.
    while response.chunk().await.ok()?.is_some() {}
    total
}

async fn preload(urls: Vec<String>) {
    tokio::time::sleep(DELAY).await;
    // The proxy is on this computer; a system proxy must not get in between.
    // A file too large for the cache is redirected to its server; nothing would keep it.
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none());
    let Ok(client) = client.build() else {
        return;
    };
    for url in urls {
        let head = fetch(&client, &url, format!("bytes=0-{}", HEAD_BYTES - 1)).await;
        if head.is_some_and(|total| total > HEAD_BYTES) {
            fetch(&client, &url, format!("bytes=-{TAIL_BYTES}")).await;
        }
    }
}

impl NosTubeApp {
    /// Called regularly; starts anew whenever other Shorts are coming up.
    pub(crate) fn update_shorts_preload(&mut self) {
        let on_stage = matches!(self.main_view_mode, MainViewMode::Shorts);
        if !on_stage {
            self.shorts_direction = 1;
        }
        let proxy = self
            .video_proxy
            .as_ref()
            .filter(|_| on_stage && self.settings.cache_videos);
        let coming: Vec<&VideoItem> = match (proxy, &self.selected_video) {
            (Some(_), Some(current)) => {
                let queue: Vec<&VideoItem> = self.shorts_stage_videos().collect();
                queue
                    .iter()
                    .position(|v| v.id == current.id)
                    .map(|at| coming(queue.len(), at, self.shorts_direction))
                    .unwrap_or_default()
                    .into_iter()
                    .map(|index| queue[index])
                    .filter(|video| !is_local_video_item(video))
                    .collect()
            }
            _ => Vec::new(),
        };
        if coming.iter().map(|v| &v.id).eq(&self.shorts_preload.ids) {
            return;
        }
        let ids: Vec<String> = coming.iter().map(|v| v.id.clone()).collect();
        let urls: Vec<String> = coming
            .iter()
            .filter(|v| {
                let cache = media_cache::MediaCache::global();
                cache.find_cached_video(&v.video_urls).is_none()
            })
            .filter_map(|v| proxy?.proxy_url_for(v.video_urls.clone()))
            .collect();
        self.shorts_preload.stop();
        self.shorts_preload.ids = ids;
        if !urls.is_empty() {
            let task = self.runtime.spawn(preload(urls));
            self.shorts_preload.task = Some(task.abort_handle());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    #[test]
    fn looks_ahead_in_the_direction_of_the_last_step() {
        assert_eq!(coming(10, 3, 1), [4, 5]);
        assert_eq!(coming(10, 3, -1), [2, 1]);
        assert_eq!(coming(10, 9, 1), [] as [usize; 0]);
        assert_eq!(coming(10, 1, -1), [0]);
    }

    /// A server with ranges that counts what it sends.
    fn upstream(data: Vec<u8>, sent: Arc<AtomicU64>) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/short.mp4", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream);
                let (mut range, mut line) = (None, String::new());
                while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                    let lower = line.to_ascii_lowercase();
                    if let Some(value) = lower.strip_prefix("range: bytes=") {
                        let (start, end) = value.trim().split_once('-').unwrap();
                        let end: usize = end.parse().unwrap_or(data.len() - 1);
                        range = Some((start.parse::<usize>().unwrap(), end.min(data.len() - 1)));
                    }
                    line.clear();
                }
                let (start, end) = range.unwrap_or((0, data.len() - 1));
                let body = &data[start..=end];
                sent.fetch_add(body.len() as u64, Ordering::SeqCst);
                let header = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\n\
                     Content-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\n\
                     Connection: close\r\n\r\n",
                    data.len(),
                    body.len()
                );
                let stream = reader.get_mut();
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(body);
            }
        });
        url
    }

    #[test]
    fn what_was_preloaded_is_not_fetched_again() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let root = std::env::temp_dir().join(format!("nostube-preload-{}", std::process::id()));
        let cache = media_cache::MediaCache::new(root.clone());
        let proxy = crate::video_proxy::VideoProxy::start(&runtime, cache.clone()).unwrap();
        let sent = Arc::new(AtomicU64::new(0));
        let long = upstream(vec![7; 12 * 1024 * 1024], sent.clone());
        let proxied = proxy.proxy_url_for(vec![long]).unwrap();

        runtime.block_on(preload(vec![proxied.clone()]));
        let after_preload = sent.load(Ordering::SeqCst);
        // Head, tail and the proxy's probe of one byte, not the whole file.
        assert!(after_preload >= HEAD_BYTES + TAIL_BYTES);
        assert!(after_preload <= HEAD_BYTES + TAIL_BYTES + 1);

        runtime.block_on(preload(vec![proxied]));
        assert_eq!(sent.load(Ordering::SeqCst), after_preload);

        let short = upstream(vec![3; 1024 * 1024], sent);
        let proxied = proxy.proxy_url_for(vec![short.clone()]).unwrap();
        runtime.block_on(preload(vec![proxied]));
        // Finishing the file happens just after the last byte went out.
        let complete = (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(20));
            cache
                .find_cached_video(std::slice::from_ref(&short))
                .is_some()
        });
        std::fs::remove_dir_all(&root).unwrap();
        assert!(complete, "a short file ends up in the cache as a whole");
    }

    #[test]
    fn reads_the_size_of_the_whole_file() {
        assert_eq!(total_size("bytes 0-99/5000"), Some(5000));
        assert_eq!(total_size("bytes 0-99/*"), None);
        assert_eq!(total_size("nonsense"), None);
    }
}
