use crate::*;

impl NosTubeApp {
    pub(crate) fn start_image_receiver(
        &mut self,
        mut rx: mpsc::UnboundedReceiver<(String, Option<(u32, u32, Vec<u8>)>)>,
        cx: &mut Context<Self>,
    ) {
        self._image_task = Some(cx.spawn(async move |this, cx| {
            while let Some((url, payload)) = rx.recv().await {
                let updated = this.update(cx, |this, cx| {
                    this.loading_thumbnails.remove(&url);
                    if let Some((w, h, bgra)) = payload {
                        if let Some(render_img) = bgra_to_render_image(w, h, bgra) {
                            this.proxy_thumbnail_retries.remove(&url);
                            this.thumbnails.insert(url, render_img);
                            cx.notify();
                        }
                        return;
                    }
                    // Image-proxy video frame generation is rate limited (video misses
                    // per minute). Retry failed proxy thumbnails with backoff instead of
                    // leaving every card past the burst empty.
                    if url.starts_with(nostr_feed::IMGPROXY_BASE_URL) {
                        let attempts = this.proxy_thumbnail_retries.entry(url.clone()).or_insert(0);
                        if *attempts < 3 {
                            *attempts += 1;
                            let delay = Duration::from_secs(match *attempts {
                                1 => 15,
                                2 => 30,
                                _ => 60,
                            });
                            this.loading_thumbnails.insert(url.clone());
                            let tx = this.image_result_tx.clone();
                            let semaphore = this.image_semaphore.clone();
                            let cache_thumbnails = this.settings.cache_thumbnails;
                            let retry_url = url;
                            this.runtime.spawn(async move {
                                tokio::time::sleep(delay).await;
                                let Ok(_permit) = semaphore.acquire_owned().await else {
                                    let _ = tx.send((retry_url, None));
                                    return;
                                };
                                let fetched = nostr_feed::fetch_image_bgra(
                                    &retry_url,
                                    480,
                                    560,
                                    cache_thumbnails,
                                )
                                .await
                                .ok();
                                let _ = tx.send((retry_url, fetched));
                            });
                        }
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        }));
    }

    pub(crate) fn enqueue_image(&mut self, url: &str, max_w: u32, max_h: u32) {
        let trimmed = url.trim();
        if trimmed.is_empty()
            || self.thumbnails.contains_key(trimmed)
            || !self.loading_thumbnails.insert(trimmed.to_string())
        {
            return;
        }
        let url_owned = trimmed.to_string();
        let tx = self.image_result_tx.clone();
        let semaphore = self.image_semaphore.clone();
        let cache_thumbnails = self.settings.cache_thumbnails;
        self.runtime.spawn(async move {
            let Ok(_permit) = semaphore.acquire_owned().await else {
                let _ = tx.send((url_owned, None));
                return;
            };
            let fetched = nostr_feed::fetch_image_bgra(&url_owned, max_w, max_h, cache_thumbnails)
                .await
                .ok();
            let _ = tx.send((url_owned, fetched));
        });
    }

    pub(crate) fn enqueue_video_thumbnails(&mut self, videos: &[VideoItem]) {
        for profile in videos.iter().filter_map(|v| v.author_profile.as_ref()) {
            self.remember_profile(profile.clone());
        }
        let urls: Vec<String> = videos.iter().filter_map(video_thumbnail_source).collect();
        for url in urls {
            // One bounding box handles both orientations: landscape thumbs stay 480x270,
            // portrait thumbs keep their full height up to 560px.
            self.enqueue_image(&url, 480, 560);
        }
    }

    pub(crate) fn video_thumbnail_image(&self, video: &VideoItem) -> Option<Arc<RenderImage>> {
        let url = video_thumbnail_source(video)?;
        self.thumbnails.get(url.trim()).cloned()
    }

    pub(crate) fn enqueue_author_media(&mut self, catalog: &AuthorCatalog) {
        self.remember_profile(Arc::new(catalog.profile.clone()));
        if let Some(banner) = catalog.profile.banner.clone() {
            self.enqueue_image(&banner, 1200, 300);
        }
        self.enqueue_video_thumbnails(&catalog.videos);
        self.enqueue_video_thumbnails(&catalog.shorts);
        let playlist_imgs: Vec<String> = catalog
            .playlists
            .iter()
            .filter_map(|p| p.image.clone())
            .collect();
        for url in playlist_imgs {
            self.enqueue_image(&url, 480, 270);
        }
    }
}
