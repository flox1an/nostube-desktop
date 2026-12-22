use crate::*;

impl NosTubeApp {
    /// Before the list is replaced: the running video goes on with the videos it came from.
    fn keep_playing_queue(&mut self) {
        let playing = self.selected_video.as_ref();
        if matches!(self.active_queue, ActiveQueue::GlobalFeed)
            && playing.is_some_and(|video| self.videos.iter().any(|v| v.id == video.id))
        {
            self.active_queue = ActiveQueue::Fixed {
                videos: self
                    .videos
                    .iter()
                    .filter(|v| !self.is_hidden_video(v))
                    .cloned()
                    .collect(),
            };
        }
    }

    pub(crate) fn refresh_feed(&mut self, cx: &mut Context<Self>) {
        if self.browse_mode != BrowseMode::Feed {
            self.keep_playing_queue();
            self.videos.clear();
        }
        self.browse_mode = BrowseMode::Feed;
        self.list_generation = self.list_generation.wrapping_add(1);
        let generation = self.list_generation;
        self.feed_loading = true;
        self.feed_error = None;
        self.feed_cursor_until = None;
        self.feed_loading_more = false;
        self.feed_exhausted = false;
        self._load_more_task = None;
        self.local.showing_cache = false;
        self.read_local_feed(cx);
        cx.notify();

        let relays = self.settings.active_relays();
        let blossom_servers = self.settings.active_blossom_servers();
        let hide_nsfw = self.settings.nsfw_filter.hides();
        let daily_grouping = self.settings.daily_grouping;

        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let result = nostr_feed::fetch_videos_page(
                FETCH_VIDEO_LIMIT,
                None,
                &relays,
                &blossom_servers,
                hide_nsfw,
                daily_grouping,
            )
            .await;
            let _ = tx.send(result);
        });

        self._feed_task = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.list_generation != generation {
                    return;
                }
                this.feed_loading = false;
                match result {
                    Ok(page) if page.videos.is_empty() && !this.videos.is_empty() => {
                        this.local.showing_cache = true;
                    }
                    Ok(page) => {
                        this.local.showing_cache = false;
                        let filtered: Vec<VideoItem> = page
                            .videos
                            .into_iter()
                            .filter(|v| !this.is_hidden_video(v))
                            .collect();
                        this.remember_video_profiles(&filtered);
                        this.videos = filtered;
                        this.feed_cursor_until =
                            page.oldest_created_at.map(|ts| ts.saturating_sub(1));
                        this.feed_exhausted = page.exhausted;
                        this.feed_error = None;
                        this.read_local_feed(cx);
                    }
                    Err(err) => {
                        this.feed_error = Some(err.to_string());
                        let lang = this.settings.language;
                        let detail = truncate_chars(&err.to_string(), 44);
                        this.set_notice(tf(lang, "notice.feed_error", &[&detail]), cx);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn begin_service_list(&mut self, mode: BrowseMode, cx: &mut Context<Self>) -> u64 {
        self.browse_mode = mode;
        self.local.showing_cache = false;
        self.list_generation = self.list_generation.wrapping_add(1);
        let generation = self.list_generation;
        self.keep_playing_queue();
        self.videos.clear();
        self.feed_loading = true;
        self.feed_error = None;
        self.feed_cursor_until = None;
        self.feed_loading_more = false;
        self.feed_exhausted = true;
        self.search_offset = None;
        self.offline_search_filter = None;
        self._load_more_task = None;
        self.grid_scroll_handle.set_offset(point(px(0.0), px(0.0)));
        self.read_local_feed(cx);
        cx.notify();
        generation
    }

    fn apply_service_list_result(
        &mut self,
        generation: u64,
        result: anyhow::Result<Vec<VideoItem>>,
        cx: &mut Context<Self>,
    ) {
        if self.list_generation != generation {
            return;
        }
        self.feed_loading = false;
        match result {
            Ok(videos) if videos.is_empty() && !self.videos.is_empty() => {
                self.local.showing_cache = true;
            }
            Ok(videos) => {
                self.local.showing_cache = false;
                self.remember_video_profiles(&videos);
                self.videos = videos;
                self.feed_error = None;
            }
            Err(err) => {
                self.feed_error = Some(err.to_string());
                let lang = self.settings.language;
                let key = match &self.browse_mode {
                    BrowseMode::Feed => "error.feed",
                    BrowseMode::Search(_) => "error.search",
                    BrowseMode::Tag(_) => "error.tag",
                };
                let detail = truncate_chars(&err.to_string(), 44);
                self.set_notice(
                    tf(lang, "notice.error_detail", &[tr(lang, key), &detail]),
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn search_safety(&self) -> SearchSafety {
        SearchSafety {
            nsfw_filter: self.settings.nsfw_filter.search_param().to_string(),
            preset_pubkey: self.settings.active_preset_pubkey(),
        }
    }

    pub(crate) fn update_search_options(
        &mut self,
        f: impl FnOnce(&mut SearchOptions),
        cx: &mut Context<Self>,
    ) {
        let old_type = self.search_options.search_type;
        f(&mut self.search_options);
        if self.search_options.search_type != old_type {
            // The user's own choice stays for later searches.
            self.shorts_filter_replaced = None;
        }
        if matches!(self.browse_mode, BrowseMode::Search(_) | BrowseMode::Tag(_)) {
            self.reload_current_list(cx);
        } else {
            cx.notify();
        }
    }

    fn apply_local_search_options(
        videos: &mut Vec<VideoItem>,
        options: &SearchOptions,
        now_secs: u64,
    ) {
        videos.retain(|v| {
            let type_ok = match options.search_type {
                SearchType::All => true,
                SearchType::Videos => !is_short_video(v),
                SearchType::Shorts => is_short_video(v),
                SearchType::Audio => v.variants.iter().any(|var| {
                    var.mime_type
                        .as_deref()
                        .is_some_and(|m| m.to_ascii_lowercase().starts_with("audio/"))
                }),
            };
            if !type_ok {
                return false;
            }
            let duration_ok = match options.duration {
                SearchDuration::Any => true,
                SearchDuration::Short => v.duration_secs > 0 && v.duration_secs <= 240,
                SearchDuration::Medium => v.duration_secs > 240 && v.duration_secs <= 1200,
                SearchDuration::Long => v.duration_secs > 1200,
            };
            if !duration_ok {
                return false;
            }
            let date_ok = match options.date {
                SearchDate::Any => true,
                SearchDate::Today => v.published_at >= now_secs.saturating_sub(86_400),
                SearchDate::Week => v.published_at >= now_secs.saturating_sub(7 * 86_400),
                SearchDate::Month => v.published_at >= now_secs.saturating_sub(30 * 86_400),
                SearchDate::Year => v.published_at >= now_secs.saturating_sub(365 * 86_400),
            };
            if !date_ok {
                return false;
            }
            for feature in &options.features {
                let ok = match feature {
                    SearchFeature::Captions => !v.text_tracks.is_empty(),
                    SearchFeature::Hd => v.variants.iter().any(|var| {
                        var.dimensions
                            .as_deref()
                            .and_then(|d| d.split_once('x').or_else(|| d.split_once('X')))
                            .and_then(|(_, h)| h.trim().parse::<u32>().ok())
                            .is_some_and(|h| h >= 720)
                            || var.quality.as_deref().is_some_and(|q| {
                                let ql = q.to_ascii_lowercase();
                                ql.contains("720")
                                    || ql.contains("1080")
                                    || ql.contains("1440")
                                    || ql.contains("4k")
                                    || ql.contains("2160")
                            })
                    }),
                    SearchFeature::Nostr => true,
                };
                if !ok {
                    return false;
                }
            }
            true
        });

        match options.sort {
            SearchSort::Relevance | SearchSort::Newest => {
                videos.sort_by_key(|a| std::cmp::Reverse(a.published_at));
            }
            SearchSort::Oldest => {
                videos.sort_by_key(|a| a.published_at);
            }
            SearchSort::Duration => {
                videos.sort_by_key(|a| std::cmp::Reverse(a.duration_secs));
            }
        }
    }

    fn run_offline_search(
        &mut self,
        mode: BrowseMode,
        filter: nostr_sdk::prelude::Filter,
        cx: &mut Context<Self>,
    ) {
        let generation = self.begin_service_list(mode, cx);
        self._feed_task = Some(self.spawn_offline_search_page(generation, filter, None, cx));
    }

    /// Runs one page of an offline (local relay FTS5 / tag) search, older than `until`, and
    /// replaces (first page) or extends the list. Keeps the cursor for the next page.
    fn spawn_offline_search_page(
        &mut self,
        generation: u64,
        filter: nostr_sdk::prelude::Filter,
        until: Option<u64>,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let hide = self.settings.nsfw_filter.hides();
        let servers = self.settings.active_blossom_servers();
        let options = self.search_options.clone();
        let now_secs = community_ui::now_unix_secs();
        // Pages are fetched newest-first by time; other sort orders only sort within a page,
        // so those lists stay a single page to keep their global order right.
        let pageable = matches!(options.sort, SearchSort::Relevance | SearchSort::Newest);
        self.offline_search_filter = Some(filter.clone());
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let mut filter = filter.limit((SEARCH_RESULT_LIMIT * 8).clamp(200, 4000));
            if let Some(ts) = until {
                filter = filter.until(nostr_sdk::prelude::Timestamp::from(ts));
            }
            let events = local_relay::cached(filter).await;
            let mut page =
                nostr_feed::video_page(&events, SEARCH_RESULT_LIMIT, until, &servers, hide, false);
            Self::apply_local_search_options(&mut page.videos, &options, now_secs);
            let _ = tx.send(page);
        });
        cx.spawn(async move |this, cx| {
            let Ok(page) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.list_generation != generation {
                    return;
                }
                let filtered: Vec<VideoItem> = page
                    .videos
                    .into_iter()
                    .filter(|v| !this.is_hidden_video(v))
                    .collect();
                if until.is_none() {
                    this.local.showing_cache = true;
                    this.apply_service_list_result(generation, Ok(filtered), cx);
                } else {
                    this.feed_loading_more = false;
                    append_new_videos(&mut this.videos, filtered);
                    cx.notify();
                }
                this.feed_cursor_until = page.oldest_created_at.map(|ts| ts.saturating_sub(1));
                this.feed_exhausted =
                    !pageable || page.exhausted || this.feed_cursor_until.is_none();
            });
        })
    }

    fn load_search(&mut self, query: String, cx: &mut Context<Self>) {
        let query = truncate_chars(&single_line(&query), SEARCH_INPUT_MAX_CHARS);
        if query.is_empty() {
            self.show_feed(cx);
            return;
        }
        if self.settings.search_mode == settings::SearchMode::Offline {
            let filter = nostr_sdk::prelude::Filter::new()
                .kinds(app::search_scope::search_kinds(
                    self.search_options.search_type,
                ))
                .search(query.clone());
            self.run_offline_search(BrowseMode::Search(query), filter, cx);
            return;
        }
        let mode = BrowseMode::Search(query);
        let generation = self.begin_service_list(mode.clone(), cx);
        let rx = self.spawn_service_page(&mode, 0);
        self._feed_task = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let fetched = result.as_ref().map_or(0, Vec::len);
                this.apply_service_list_result(generation, result, cx);
                if this.list_generation == generation && fetched > 0 {
                    this.search_offset = Some(SEARCH_RESULT_LIMIT);
                    this.feed_exhausted = false;
                }
            });
        }));
    }

    fn load_tag(&mut self, tag: String, cx: &mut Context<Self>) {
        let tag = tag.trim().trim_start_matches('#').trim().to_lowercase();
        if tag.is_empty() {
            self.show_feed(cx);
            return;
        }
        if self.settings.search_mode == settings::SearchMode::Offline {
            let filter = nostr_sdk::prelude::Filter::new()
                .kinds(app::search_scope::search_kinds(
                    self.search_options.search_type,
                ))
                .custom_tag(
                    nostr_sdk::prelude::SingleLetterTag::from_char('t').unwrap(),
                    tag.clone(),
                );
            self.run_offline_search(BrowseMode::Tag(tag), filter, cx);
            return;
        }
        let mode = BrowseMode::Tag(tag);
        let generation = self.begin_service_list(mode.clone(), cx);
        let rx = self.spawn_service_page(&mode, 0);
        self._feed_task = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let fetched = result.as_ref().map_or(0, Vec::len);
                this.apply_service_list_result(generation, result, cx);
                if this.list_generation == generation && fetched > 0 {
                    this.search_offset = Some(SEARCH_RESULT_LIMIT);
                    this.feed_exhausted = false;
                }
            });
        }));
    }

    pub(crate) fn load_related_for_video(&mut self, video_id: String, cx: &mut Context<Self>) {
        self.related_generation = self.related_generation.wrapping_add(1);
        let generation = self.related_generation;
        self.related_for_video_id = Some(video_id.clone());
        self.related_videos = Arc::default();
        self.related_error = None;
        if !is_hex_event_id(&video_id) {
            self.related_loading = false;
            self.related_for_video_id = None;
            cx.notify();
            return;
        }
        if self.settings.search_mode == settings::SearchMode::Offline {
            self.related_loading = false;
            self.related_videos = Arc::default();
            self.related_error = None;
            cx.notify();
            return;
        }
        self.related_loading = true;
        let safety = self.search_safety();
        let blossom_servers = self.settings.active_blossom_servers();
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let result = nostr_feed::fetch_related_videos(
                &video_id,
                RELATED_VIDEO_LIMIT,
                &safety,
                &blossom_servers,
            )
            .await;
            let _ = tx.send(result);
        });
        self._related_task = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.related_generation != generation {
                    return;
                }
                this.related_loading = false;
                match result {
                    Ok(videos) => {
                        this.remember_video_profiles(&videos);
                        this.related_videos = videos.into();
                        this.related_error = None;
                    }
                    Err(err) => {
                        this.related_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(crate) fn history_progress(&self, video_id: &str) -> Option<f32> {
        self.history
            .entries
            .iter()
            .find(|entry| entry.video.id == video_id)
            .map(|entry| entry.progress())
    }

    pub(crate) fn save_current_history(&mut self) {
        let Some(video) = self.selected_video.clone() else {
            return;
        };
        let duration = if self.playback.duration > 0.0 {
            self.playback.duration
        } else {
            video.duration_secs as f64
        };
        let position = if self.playback.eof && duration > 0.0 {
            duration
        } else {
            self.playback.position
        };
        if position > 0.0 || duration > 0.0 {
            self.history.record(&video, position, duration);
            let _ = self.history.save();
            self.last_history_save = Instant::now();
        }
    }

    pub(crate) fn show_feed(&mut self, cx: &mut Context<Self>) {
        self.search_input.set_text("");
        self.search_focused = false;
        self.refresh_feed(cx);
    }

    /// Puts a video opened by link at the top of the list. The home page has no Shorts.
    pub(crate) fn add_linked_video(&mut self, video: &VideoItem) {
        if self.videos.iter().any(|v| v.id == video.id) {
            return;
        }
        self.remember_video_profiles(std::slice::from_ref(video));
        if self.browse_mode != BrowseMode::Feed || !is_short_video(video) {
            self.videos.insert(0, video.clone());
        }
    }

    pub(crate) fn reload_current_list(&mut self, cx: &mut Context<Self>) {
        match self.browse_mode.clone() {
            BrowseMode::Feed => self.refresh_feed(cx),
            BrowseMode::Search(query) => self.load_search(query, cx),
            BrowseMode::Tag(tag) => self.load_tag(tag, cx),
        }
    }

    pub(crate) fn submit_search(&mut self, cx: &mut Context<Self>) {
        self.search_focused = false;
        let origin = app::search_scope::search_origin(self.main_view_mode, &self.browse_mode);
        match parse_search_intent(&self.search_input.text) {
            SearchIntent::Empty => {
                if !matches!(self.browse_mode, BrowseMode::Feed) {
                    self.show_feed(cx);
                } else {
                    cx.notify();
                }
            }
            SearchIntent::Tag(tag) => {
                self.enter_gallery(MainViewMode::BrowseGrid, cx);
                self.begin_search_from(origin);
                self.search_input.set_text(&format!("#{tag}"));
                self.load_tag(tag, cx);
            }
            SearchIntent::Query(query) => {
                self.enter_gallery(MainViewMode::BrowseGrid, cx);
                self.begin_search_from(origin);
                self.search_input.set_text(&query);
                self.load_search(query, cx);
            }
        }
    }

    pub(crate) fn clear_search(&mut self, cx: &mut Context<Self>) {
        self.search_input.set_text("");
        if !matches!(self.browse_mode, BrowseMode::Feed) {
            self.show_feed(cx);
        } else {
            cx.notify();
        }
    }

    pub(crate) fn open_tag(&mut self, tag: String, cx: &mut Context<Self>) {
        let tag = tag.trim().trim_start_matches('#').trim().to_lowercase();
        if tag.is_empty() {
            return;
        }
        self.search_focused = false;
        self.push_nav_snapshot();
        self.search_input.set_text(&format!("#{tag}"));
        self.enter_gallery(MainViewMode::BrowseGrid, cx);
        self.begin_search_from(app::search_scope::SearchOrigin::Elsewhere);
        self.load_tag(tag, cx);
    }

    pub(crate) fn begin_search_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_gallery_mode() {
            self.enter_gallery(MainViewMode::BrowseGrid, cx);
        }
        self.search_focused = true;
        self.shortcuts_open = false;
        self.close_update_dialog(cx);
        self.focus_handle.focus(window, cx);
        self.note_user_activity();
        cx.notify();
    }

    /// Fetches one page of a search-service list (`Search` or `Tag`) starting at `offset`.
    fn spawn_service_page(
        &self,
        mode: &BrowseMode,
        offset: usize,
    ) -> oneshot::Receiver<anyhow::Result<Vec<VideoItem>>> {
        let mode = mode.clone();
        let safety = self.search_safety();
        let options = self.search_options.clone();
        let blossom_servers = self.settings.active_blossom_servers();
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let result = match &mode {
                BrowseMode::Search(query) => {
                    nostr_feed::search_videos(
                        query,
                        SEARCH_RESULT_LIMIT,
                        offset,
                        &options,
                        &safety,
                        &blossom_servers,
                    )
                    .await
                }
                BrowseMode::Tag(tag) => {
                    nostr_feed::fetch_tag_videos(
                        tag,
                        SEARCH_RESULT_LIMIT,
                        offset,
                        &options,
                        &safety,
                        &blossom_servers,
                    )
                    .await
                }
                BrowseMode::Feed => Ok(Vec::new()),
            };
            let _ = tx.send(result);
        });
        rx
    }

    /// Appends the next page of the current service search/tag list.
    fn load_more_search(&mut self, cx: &mut Context<Self>) {
        // The search service caps `offset` at 1000.
        const MAX_SEARCH_OFFSET: usize = 1_000;
        if self.feed_loading || self.feed_loading_more || self.feed_exhausted {
            return;
        }
        let Some(offset) = self.search_offset else {
            return;
        };
        if offset >= MAX_SEARCH_OFFSET {
            self.feed_exhausted = true;
            return;
        }
        let generation = self.list_generation;
        self.feed_loading_more = true;
        let rx = self.spawn_service_page(&self.browse_mode.clone(), offset);
        self._load_more_task = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.list_generation != generation {
                    return;
                }
                this.feed_loading_more = false;
                match result {
                    Ok(mut videos) => {
                        let fetched = videos.len();
                        videos.retain(|v| !this.is_hidden_video(v));
                        this.remember_video_profiles(&videos);
                        append_new_videos(&mut this.videos, videos);
                        let next = offset + SEARCH_RESULT_LIMIT;
                        this.search_offset = Some(next);
                        this.feed_exhausted = fetched == 0 || next >= MAX_SEARCH_OFFSET;
                    }
                    Err(err) => {
                        // Stop paging this list: automatic next-page checks would otherwise
                        // retry a failing request on every render. Reloading the list resets it.
                        this.feed_exhausted = true;
                        let lang = this.settings.language;
                        let detail = truncate_chars(&err.to_string(), 36);
                        this.set_notice(tf(lang, "notice.load_more_error", &[&detail]), cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(crate) fn load_more_videos(&mut self, cx: &mut Context<Self>) {
        if matches!(self.browse_mode, BrowseMode::Search(_) | BrowseMode::Tag(_)) {
            if let Some(filter) = self.offline_search_filter.clone() {
                if self.feed_loading || self.feed_loading_more || self.feed_exhausted {
                    return;
                }
                self.feed_loading_more = true;
                let generation = self.list_generation;
                let until = self.feed_cursor_until;
                self._load_more_task =
                    Some(self.spawn_offline_search_page(generation, filter, until, cx));
            } else {
                self.load_more_search(cx);
            }
            return;
        }
        if self.feed_loading
            || self.feed_loading_more
            || self.feed_exhausted
            || self.feed_cursor_until.is_none()
            || !matches!(self.browse_mode, BrowseMode::Feed)
        {
            return;
        }

        let generation = self.list_generation;
        self.feed_loading_more = true;
        cx.notify();

        let until = self.feed_cursor_until;
        let relays = self.settings.active_relays();
        let blossom_servers = self.settings.active_blossom_servers();
        let hide_nsfw = self.settings.nsfw_filter.hides();
        let daily_grouping = self.settings.daily_grouping;

        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let remote = nostr_feed::fetch_videos_page(
                FETCH_VIDEO_LIMIT,
                until,
                &relays,
                &blossom_servers,
                hide_nsfw,
                daily_grouping,
            );
            next_page_local_first(
                &[21, 34235],
                until,
                &blossom_servers,
                hide_nsfw,
                daily_grouping,
                remote,
                tx,
            )
            .await;
        });

        self._load_more_task = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.list_generation != generation {
                    return;
                }
                this.feed_loading_more = false;
                match result {
                    Ok(page) => {
                        let mut videos = page.videos;
                        videos.retain(|v| !this.is_hidden_video(v));
                        this.remember_video_profiles(&videos);
                        append_new_videos(&mut this.videos, videos);

                        this.feed_cursor_until =
                            page.oldest_created_at.map(|ts| ts.saturating_sub(1));
                        this.feed_exhausted = page.exhausted;
                    }
                    Err(err) => {
                        // Stop paging this list: automatic next-page checks would otherwise
                        // retry a failing request on every render. Reloading the list resets it.
                        this.feed_exhausted = true;
                        let lang = this.settings.language;
                        let detail = truncate_chars(&err.to_string(), 36);
                        this.set_notice(tf(lang, "notice.load_more_error", &[&detail]), cx);
                    }
                }
                cx.notify();
            });
        }));
    }
}
