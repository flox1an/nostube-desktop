use crate::components::{Thumbnail, ThumbnailSize, thumbnail};
use crate::*;
use anyhow::Context as _;
use gpui::Div;
use nostr_feed::ImageRequest;
use std::cell::RefCell;
use tokio::sync::watch;

const IMAGE_BUDGET_BYTES: usize = 128 * 1024 * 1024;

/// Budget for a proxied attempt that still has a fallback behind it: a cold image-proxy
/// miss usually answers within a second, so a slower proxy should not hold up the raw URL.
const PROXY_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(5);

/// The preview of a running stream shows the current picture under an unchanging URL.
const LIVE_IMAGE_MAX_AGE: Duration = Duration::from_secs(5 * 60);

type DecodedImage = Vec<image::Frame>;

/// A cold proxy takes longer for an animation, which has no fallback that would hide it.
const ANIMATION_TIMEOUT: Duration = Duration::from_secs(15);

fn still_frames(w: u32, h: u32, pixels: Vec<u8>) -> Option<DecodedImage> {
    image::RgbaImage::from_raw(w, h, pixels).map(|buffer| vec![image::Frame::new(buffer)])
}

/// Tries `urls` in order and returns the first image that downloads and decodes.
/// Each attempt takes its own `semaphore` permit, so one slow cascade cannot hold a
/// download slot for all of its fallbacks.
async fn fetch_first_image(
    urls: &[String],
    kind: ImageKind,
    cache_thumbnails: bool,
    use_proxy: bool,
    refresh: bool,
    semaphore: &Semaphore,
) -> Option<DecodedImage> {
    let (max_w, max_h) = kind.bounds();
    for (idx, url) in urls.iter().enumerate() {
        let Ok(_permit) = semaphore.acquire().await else {
            return None;
        };
        let fetch = async {
            if kind == ImageKind::ChatInline {
                let load = nostr_feed::fetch_image_frames(
                    url,
                    max_w,
                    max_h,
                    cache_thumbnails,
                    use_proxy,
                    refresh,
                );
                return tokio::time::timeout(ANIMATION_TIMEOUT, load).await?;
            }
            let (w, h, pixels) = nostr_feed::fetch_image_bgra(
                url,
                max_w,
                max_h,
                cache_thumbnails,
                use_proxy,
                refresh,
            )
            .await?;
            still_frames(w, h, pixels).context("image of the wrong size")
        };
        let has_fallback = idx + 1 < urls.len();
        let proxy_base = nostr_feed::image_proxy_url();
        let fetched = if has_fallback && url.starts_with(&proxy_base) {
            tokio::time::timeout(PROXY_ATTEMPT_TIMEOUT, fetch)
                .await
                .ok()
                .and_then(Result::ok)
        } else {
            fetch.await.ok()
        };
        if fetched.is_some() {
            return fetched;
        }
    }
    None
}

type ImageKey = (ImageKind, String);
type Cache = image_cache::ImageCache<ImageKey, Arc<RenderImage>, ImageRequest>;
pub(crate) struct ImageResult {
    generation: u64,
    key: ImageKey,
    image: Option<DecodedImage>,
    max_age: Option<Duration>,
}

/// Whether the cached copy that `urls` lead to is older than `max_age`.
async fn cached_copy_is_old(urls: Vec<String>, max_age: Duration) -> bool {
    tokio::task::spawn_blocking(move || {
        let cache = media_cache::MediaCache::global();
        let age = urls.iter().find_map(|url| cache.image_age(url));
        age.is_some_and(|age| age > max_age)
    })
    .await
    .unwrap_or(false)
}

pub(crate) struct Images {
    cache: Rc<RefCell<Cache>>,
    blurred: RefCell<HashMap<String, (std::sync::Weak<RenderImage>, Arc<RenderImage>)>>,
    palettes: RefCell<
        HashMap<
            String,
            (
                std::sync::Weak<RenderImage>,
                crate::audio::palette::CoverPalette,
            ),
        >,
    >,
    generation: watch::Sender<u64>,
}

impl Default for Images {
    fn default() -> Self {
        Self {
            cache: Rc::new(RefCell::new(Cache::new(IMAGE_BUDGET_BYTES))),
            blurred: RefCell::new(HashMap::new()),
            palettes: RefCell::new(HashMap::new()),
            generation: watch::channel(0).0,
        }
    }
}

impl Images {
    pub(crate) fn begin_frame(&self) {
        self.cache.borrow_mut().begin_frame();
    }

    pub(crate) fn settings_changed(&self, sources_changed: bool) {
        let mut cache = self.cache.borrow_mut();
        cache.clear_failures();
        if sources_changed {
            self.generation.send_modify(|g| *g += 1);
            cache.cancel_requests();
            self.blurred.borrow_mut().clear();
            self.palettes.borrow_mut().clear();
        }
    }

    pub(crate) fn blurred_copy(&self, key: &str, original: &Arc<RenderImage>) -> Arc<RenderImage> {
        let weak = Arc::downgrade(original);
        if let Some((cached_src, cached_blur)) = self.blurred.borrow().get(key)
            && cached_src.ptr_eq(&weak)
        {
            return cached_blur.clone();
        }
        let blurred = blur_render_image(original).unwrap_or_else(|| original.clone());
        let mut map = self.blurred.borrow_mut();
        map.retain(|_, (src, _)| src.strong_count() > 0);
        map.insert(key.to_owned(), (weak, blurred.clone()));
        blurred
    }

    pub(crate) fn cover_palette(
        &self,
        key: &str,
        original: &Arc<RenderImage>,
    ) -> crate::audio::palette::CoverPalette {
        let weak = Arc::downgrade(original);
        if let Some((cached_src, cached_palette)) = self.palettes.borrow().get(key)
            && cached_src.ptr_eq(&weak)
        {
            return *cached_palette;
        }
        let palette = original
            .as_bytes(0)
            .map(crate::audio::palette::extract_palette_from_bgra)
            .unwrap_or_default();
        let mut map = self.palettes.borrow_mut();
        map.retain(|_, (src, _)| src.strong_count() > 0);
        map.insert(key.to_owned(), (weak, palette));
        palette
    }

    fn slot(&self, key: ImageKey, source: impl FnOnce() -> ImageRequest) -> ImageSlot {
        let cache = self.cache.borrow();
        let loaded = cache.peek(&key);
        let request = cache.can_request(&key, Instant::now()).then(source);
        if loaded.is_none() && request.is_none() {
            return ImageSlot::default();
        }
        // GPUI lays out the entire grid. The clip is known only after layout.
        let images = self.cache.clone();
        let observer = canvas(
            move |bounds, window, _| {
                if bounds.intersects(&window.content_mask().bounds) {
                    let cache = images.borrow();
                    if let Some(request) = request {
                        cache.request(key, Instant::now(), || request);
                    } else {
                        cache.get(&key);
                    }
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .into_any_element();
        ImageSlot {
            loaded,
            observer: Some(observer),
        }
    }
}

#[derive(Default)]
pub(crate) struct ImageSlot {
    pub(crate) loaded: Option<Arc<RenderImage>>,
    pub(crate) observer: Option<AnyElement>,
}

impl NosTubeApp {
    pub(crate) fn image(&self, kind: ImageKind, url: Option<&str>, author: &str) -> ImageSlot {
        let Some(url) = url.map(str::trim).filter(|s| !s.is_empty()) else {
            return ImageSlot::default();
        };
        self.images
            .slot((kind, url.to_owned()), || ImageRequest::single(url, author))
    }

    /// A picture linked in a chat message or comment, or None once loading it failed.
    pub(crate) fn chat_image(&self, url: &str, author: &str) -> Option<ImageSlot> {
        let key = (ImageKind::ChatInline, url.to_owned());
        if self.images.cache.borrow().has_failed(&key) {
            return None;
        }
        Some(self.images.slot(key, || ImageRequest::single(url, author)))
    }

    /// A picture in a streamer's panel, or None once loading it failed.
    pub(crate) fn panel_image(&self, url: &str, author: &str) -> Option<ImageSlot> {
        let key = (ImageKind::Video, url.to_owned());
        if self.images.cache.borrow().has_failed(&key) {
            return None;
        }
        Some(self.images.slot(key, || ImageRequest::single(url, author)))
    }

    /// Like [`Self::image`] for the preview of a stream, which is renewed while it runs.
    pub(crate) fn stream_image(&self, stream: &crate::live::model::LiveStream) -> ImageSlot {
        let url = stream.image_url.as_deref().unwrap_or_default().trim();
        if stream.status != crate::live::model::LiveStreamStatus::Live
            // The name of a Blossom file is its hash: it never changes.
            || media_cache::classify_url(url).is_blossom()
        {
            return self.image(ImageKind::Poster, Some(url), &stream.host_pubkey);
        }
        if url.is_empty() {
            return ImageSlot::default();
        }
        self.images.slot((ImageKind::Poster, url.to_owned()), || {
            ImageRequest::single(url, &stream.host_pubkey).renewed_after(LIVE_IMAGE_MAX_AGE)
        })
    }

    pub(crate) fn video_thumbnail_image(&self, video: &VideoItem) -> ImageSlot {
        let Some(key) = nostr_feed::video_thumbnail_key(video, self.settings.use_image_proxy)
        else {
            return ImageSlot::default();
        };
        let mut slot = self.images.slot((ImageKind::Video, key.clone()), || {
            ImageRequest::video(video, self.settings.use_image_proxy)
        });
        if self.settings.nsfw_filter == NsfwFilter::Warning
            && self.nsfw_label(video).is_some()
            && let Some(loaded) = slot.loaded.as_ref()
        {
            slot.loaded = Some(self.images.blurred_copy(&key, loaded));
        }
        slot
    }

    /// The thumbnail component for a video, optionally with its watched share.
    pub(crate) fn video_thumbnail(
        &self,
        video: &VideoItem,
        size: ThumbnailSize,
        progress: Option<f32>,
    ) -> Div {
        let slot = self.video_thumbnail_image(video);
        thumbnail(Thumbnail {
            image: slot.loaded,
            observer: slot.observer,
            duration_label: (video.duration_secs > 0)
                .then(|| nostr_feed::format_duration(video.duration_secs).into()),
            progress,
            size,
        })
    }

    pub(crate) fn poll_images(&mut self) -> bool {
        let mut cache = self.images.cache.borrow_mut();
        for (key, request) in cache.take_requests() {
            // Asked for although it is loaded: it has expired.
            let expired = cache.peek(&key).is_some();
            let servers = self.settings.active_blossom_servers();
            let tx = self.image_result_tx.clone();
            let semaphore = self.image_semaphore.clone();
            let disk = self.settings.cache_thumbnails;
            let proxy = self.settings.use_image_proxy;
            let mut changes = self.images.generation.subscribe();
            let generation = *changes.borrow();
            self.runtime.spawn(async move {
                let urls = request.candidates(key.0, proxy, &servers);
                let max_age = request.max_age;
                let send = |image| {
                    let _ = tx.send(ImageResult {
                        generation,
                        key: key.clone(),
                        image,
                        max_age,
                    });
                };
                let load = async {
                    let old = match max_age {
                        Some(max_age) if !expired && disk => {
                            cached_copy_is_old(urls.clone(), max_age).await
                        }
                        _ => false,
                    };
                    let fetch =
                        |refresh| fetch_first_image(&urls, key.0, disk, proxy, refresh, &semaphore);
                    send(fetch(expired).await);
                    // The old picture is on screen already; replace it once the new one is here.
                    if old && let Some(image) = fetch(true).await {
                        send(Some(image));
                    }
                };
                tokio::select! {
                    biased;
                    _ = changes.changed() => {}
                    () = load => {}
                }
            });
        }
        // A protected working set can shrink without another download completing.
        let evicted = cache.evict_over_budget();
        let changed = !evicted.is_empty();
        self.stale_frames.extend(evicted);
        cache.take_due_retry(Instant::now()) || changed
    }

    pub(crate) fn start_image_receiver(
        &mut self,
        mut rx: mpsc::UnboundedReceiver<ImageResult>,
        cx: &mut Context<Self>,
    ) {
        self._image_task = Some(cx.spawn(async move |this, cx| {
            while let Some(first) = rx.recv().await {
                // Drain everything that already arrived so a burst of thumbnails is
                // applied in one update with a single re-render.
                let mut batch = vec![first];
                while let Ok(next) = rx.try_recv() {
                    batch.push(next);
                }
                let updated = this.update(cx, |this, cx| {
                    let current = *this.images.generation.borrow();
                    let mut redraw = false;
                    for ImageResult {
                        generation,
                        key,
                        image,
                        max_age,
                    } in batch
                    {
                        if generation != current {
                            continue;
                        }
                        let image = image.map(|frames| {
                            let bytes = frames.iter().map(|f| f.buffer().as_raw().len()).sum();
                            (Arc::new(RenderImage::new(frames)), bytes)
                        });
                        // A chat picture that failed turns back into its link.
                        redraw |= image.is_some() || key.0 == ImageKind::ChatInline;
                        let evicted = this.images.cache.borrow_mut().finish(
                            key,
                            image,
                            max_age,
                            Instant::now(),
                        );
                        this.stale_frames.extend(evicted);
                    }
                    if redraw {
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_classes_are_independent_and_source_changes_cancel_old_requests() {
        let images = Images::default();
        let now = Instant::now();
        let avatar = (ImageKind::Avatar, "same".to_string());
        let banner = (ImageKind::Banner, "same".to_string());
        let mut generation = images.generation.subscribe();
        {
            let mut cache = images.cache.borrow_mut();
            for key in [&avatar, &banner, &avatar] {
                cache.request(key.clone(), now, || ImageRequest::single(&key.1, ""));
            }
            assert_eq!(cache.take_requests().len(), 2);
            cache.finish(avatar.clone(), None, None, now);
            assert!(!cache.can_request(&avatar, now));
        }
        images.settings_changed(false);
        assert!(images.cache.borrow().can_request(&avatar, now));
        assert!(!images.cache.borrow().can_request(&banner, now));
        assert!(!generation.has_changed().unwrap());
        images.settings_changed(true);
        assert_eq!(*generation.borrow_and_update(), 1);
        assert!(images.cache.borrow().can_request(&banner, now));
    }
}
