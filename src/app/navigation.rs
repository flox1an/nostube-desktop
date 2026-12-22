use crate::*;

impl NosTubeApp {
    pub(crate) fn open_author(
        &mut self,
        pubkey_hex: String,
        hint_relays: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        if !is_real_author_pubkey(&pubkey_hex) {
            return;
        }

        let is_open = matches!(self.main_view_mode, MainViewMode::AuthorFull(_))
            && self.active_author_pubkey.as_ref() == Some(&pubkey_hex);
        if is_open {
            return;
        }
        // From one channel to another the view stays the same, but "back" must return.
        self.push_nav_snapshot();
        self.enter_gallery(MainViewMode::AuthorFull(AuthorTab::Videos), cx);
        self.load_author(pubkey_hex, hint_relays, cx);
    }

    fn load_author(
        &mut self,
        pubkey_hex: String,
        hint_relays: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        // Reuse cached catalog if it's already loaded for this author
        if self
            .author_catalog
            .as_ref()
            .is_some_and(|catalog| catalog.profile.pubkey == pubkey_hex)
        {
            self.active_author_pubkey = Some(pubkey_hex);
            self.author_loading = false;
            self.author_error = None;
            cx.notify();
            return;
        }

        self.active_author_pubkey = Some(pubkey_hex.clone());
        self.author_catalog = None;
        self.author_loading = true;
        self.author_error = None;
        cx.notify();

        let (tx, rx) = oneshot::channel();
        self.read_local_author(cx);
        let target_pubkey = pubkey_hex.clone();
        let hide_nsfw = self.settings.nsfw_filter.hides();
        // Also ask the user's own relays, not only the built-in defaults and outbox relays.
        let mut hint_relays = hint_relays;
        hint_relays.extend(self.settings.active_relays());
        self.runtime.spawn(async move {
            let result =
                nostr_feed::fetch_author_catalog(&target_pubkey, &hint_relays, hide_nsfw).await;
            let _ = tx.send(result);
        });

        self._author_task = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                // Ignore stale responses if the user opened another author meanwhile
                if this.active_author_pubkey.as_deref() != Some(pubkey_hex.as_str()) {
                    return;
                }
                this.author_loading = false;
                match result {
                    Ok(catalog) => {
                        this.remember_profile(Arc::new(catalog.profile.clone()));
                        this.author_catalog = Some(catalog);
                        this.author_error = None;
                    }
                    Err(err) => {
                        if this.author_catalog.is_none() {
                            this.author_error = Some(err.to_string());
                        }
                    }
                }
                cx.notify();
            });
        }));
    }

    /// Loads a playlist, then plays it from the start with its videos listed on the right.
    pub(crate) fn open_playlist(&mut self, playlist: AuthorPlaylist, cx: &mut Context<Self>) {
        let relays = self
            .author_catalog
            .as_ref()
            .map(|c| c.relays_used.clone())
            .unwrap_or_default();
        let title = playlist.title.clone();
        let channel = self.active_author_pubkey.clone();
        self.set_notice(tr(self.settings.language, "playlist.loading"), cx);

        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let _ = tx.send(nostr_feed::fetch_playlist_videos(&playlist, &relays).await);
        });
        // Replaced or dropped as soon as something else is opened.
        self._playlist_task = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if !matches!(this.main_view_mode, MainViewMode::AuthorFull(_))
                    || this.active_author_pubkey != channel
                {
                    // The user has moved on.
                    return;
                }
                let lang = this.settings.language;
                let videos: Arc<[VideoItem]> = match result {
                    Ok(videos) => videos.into(),
                    Err(err) => {
                        let detail = truncate_chars(&err.to_string(), 44);
                        this.set_notice(tf(lang, "common.error_detail", &[&detail]), cx);
                        return;
                    }
                };
                let Some(first) = videos.first().cloned() else {
                    this.set_notice(tr(lang, "playlist.empty"), cx);
                    return;
                };
                this.remember_video_profiles(&videos);
                this.open_video_internal(first, ActiveQueue::Playlist { title, videos }, cx);
                this.open_right_sidebar_tab(RightSidebarTab::Playlist, cx);
            });
        }));
    }

    pub(crate) fn open_video_internal(
        &mut self,
        video: VideoItem,
        queue: ActiveQueue,
        cx: &mut Context<Self>,
    ) {
        self._playlist_task = None;
        if self.right_sidebar_tab == RightSidebarTab::Chat {
            // The chat opened by itself with the live stream.
            self.show_info_sidebar = false;
        }
        self.remember_gallery();
        let short = is_short_video(&video);
        self.start_video(video, queue, cx);
        self.main_view_mode = if short {
            MainViewMode::Shorts
        } else {
            MainViewMode::Player
        };
        if !(short && self.is_fullscreen && !self.chrome_visible) {
            self.note_user_activity();
        }
    }

    /// Continues with another video of the queue. While browsing, the mini player goes on
    /// with it instead of taking the user back to the player.
    pub(crate) fn advance_to_video(
        &mut self,
        video: VideoItem,
        queue: ActiveQueue,
        cx: &mut Context<Self>,
    ) {
        if self.is_gallery_mode() {
            self.start_video(video, queue, cx);
        } else {
            self.open_video_internal(video, queue, cx);
        }
    }

    /// A channel's queue with its videos, so that browsing on to another channel doesn't
    /// change what plays next.
    fn fixed_author_queue(&self, queue: ActiveQueue) -> ActiveQueue {
        match (&queue, &self.author_catalog) {
            (ActiveQueue::AuthorVideos, Some(catalog)) => ActiveQueue::Fixed {
                videos: catalog.videos.clone().into(),
            },
            (ActiveQueue::AuthorShorts, Some(catalog)) => ActiveQueue::Fixed {
                videos: catalog.shorts.clone().into(),
            },
            _ => queue,
        }
    }

    /// Loads and plays a video without changing the view.
    fn start_video(&mut self, video: VideoItem, queue: ActiveQueue, cx: &mut Context<Self>) {
        let queue = self.fixed_author_queue(queue);
        self.mini_player_hidden = false;
        self.save_current_history();
        self.clear_video_frame(cx);
        self.eof_advanced = false;
        self.last_video_load = Instant::now();
        self.community.live_playback.return_to_video_mode();
        self.community.active_live_stream = None;
        self.community.live_chat.close();
        self._live_chat_task = None;
        self.right_sidebar_tab =
            tab_for_new_video(self.right_sidebar_tab, &self.active_queue, &queue);
        self.description_expanded = false;
        self.info_more_menu_open = false;
        self.error_details_open = false;

        let current_state = self.player.state();
        let subs = subtitle_urls(&video);
        let has_subs = !subs.is_empty();
        let mut play_urls = video.video_urls.clone();
        if self.settings.cache_videos && !is_local_video_item(&video) {
            let cache = media_cache::MediaCache::global();
            if let Some(cached_path) = cache.find_cached_video(&video.video_urls) {
                let local_str = cached_path.to_string_lossy().into_owned();
                eprintln!("[media_cache] video cache hit: {local_str}");
                play_urls.insert(0, local_str);
            } else if let Some(ref proxy) = self.video_proxy
                && let Some(proxy_url) = proxy.proxy_url_for(video.video_urls.clone())
            {
                eprintln!("[video_proxy] streaming via loopback cache proxy: {proxy_url}");
                play_urls.insert(0, proxy_url);
            }
        }

        let lang = self.settings.language;
        let resume_secs = self.history.resume_position(&video.id);
        let start_secs = resume_secs.unwrap_or(0.0);
        let duration_hint = video.duration_secs as f64;
        self.load_video_community_data(&video, cx);
        self.history.record(&video, start_secs, duration_hint);
        let _ = self.history.save();
        self.last_history_save = Instant::now();
        self.last_history_tick = Instant::now();

        self.playback = PlaybackState {
            buffering: true,
            position: start_secs,
            duration: duration_hint,
            volume: if current_state.volume > 0.0 || current_state.muted {
                current_state.volume
            } else {
                100.0
            },
            speed: if current_state.speed > 0.0 {
                current_state.speed
            } else {
                1.0
            },
            muted: current_state.muted,
            sub_visible: current_state.sub_visible,
            has_subtitles: has_subs,
            eof: false,
            status_text: tr(lang, "player.connecting").to_string(),
            current_url: play_urls.first().cloned(),
            ..Default::default()
        };

        self.player.load_urls(play_urls, subs, start_secs);
        let video_id = video.id.clone();
        if let Some(pos) = resume_secs {
            let time = format_time(pos);
            self.set_notice(tf(lang, "notice.resume_at", &[&time]), cx);
        }
        self.selected_video = Some(video);
        self.update_sync();
        self.read_local_comments(cx);
        self.active_queue = queue;
        self.load_related_for_video(video_id, cx);
        cx.notify();
    }

    pub(crate) fn open_local_file(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        let lang = self.settings.language;
        if !path.is_file() {
            let name = path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            self.set_notice(tf(lang, "notice.file_not_found", &[&name]), cx);
            return;
        }
        let item = adhoc_video_from_local_path(&path);
        let title = truncate_chars(&item.title, 36);
        let notice = tf(lang, "notice.playing", &[&title]);
        self.open_video_internal(item, ActiveQueue::GlobalFeed, cx);
        self.set_notice(notice, cx);
    }

    pub(crate) fn open_video(
        &mut self,
        video: VideoItem,
        queue: ActiveQueue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_gallery_mode()
            && !self.playback.eof
            && self
                .selected_video
                .as_ref()
                .is_some_and(|v| v.id == video.id)
        {
            // Already playing in the corner: go on without loading it again.
            let queue = self.fixed_author_queue(queue);
            self.right_sidebar_tab =
                tab_for_new_video(self.right_sidebar_tab, &self.active_queue, &queue);
            self.active_queue = queue;
            self._playlist_task = None;
            if self.playback.paused {
                self.toggle_playback(cx);
            }
            self.search_focused = false;
            self.exit_gallery_to_player(cx);
            return;
        }
        let title = format!(
            "{} · {}",
            single_line(&video.title),
            self.author_label(&video)
        );
        window.set_window_title(&title);
        self.search_focused = false;
        self.open_video_internal(video, queue, cx);
        self.focus_handle.focus(window, cx);
    }

    pub(crate) fn active_queue_videos(&self) -> impl Iterator<Item = &VideoItem> {
        // Explicit playlists and history keep their order and membership.
        let (videos, filter_muted): (&[VideoItem], bool) = match &self.active_queue {
            ActiveQueue::GlobalFeed => (&self.videos, true),
            ActiveQueue::ShortsFeed => (&self.shorts_videos, true),
            ActiveQueue::AuthorVideos => (
                self.author_catalog
                    .as_ref()
                    .map_or(&[], |c| c.videos.as_slice()),
                false,
            ),
            ActiveQueue::AuthorShorts => (
                self.author_catalog
                    .as_ref()
                    .map_or(&[], |c| c.shorts.as_slice()),
                false,
            ),
            ActiveQueue::Playlist { videos, .. } | ActiveQueue::Fixed { videos } => (videos, false),
            ActiveQueue::Related { videos } => (videos, true),
        };
        videos
            .iter()
            .filter(move |v| !filter_muted || !self.is_muted_video(v))
    }

    pub(crate) fn short_adjacent_video(
        &mut self,
        offset: isize,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let queue_videos: Vec<_> = self
            .active_queue_videos()
            .filter(|v| is_short_video(v))
            .collect();
        if queue_videos.is_empty() {
            return;
        }
        let len = queue_videos.len() as isize;
        let next_idx = if let Some(current) = &self.selected_video {
            if let Some(pos) = queue_videos.iter().position(|v| v.id == current.id) {
                (pos as isize + offset).clamp(0, len - 1) as usize
            } else if offset >= 0 {
                0
            } else {
                queue_videos.len() - 1
            }
        } else if offset >= 0 {
            0
        } else {
            queue_videos.len() - 1
        };

        let next_video = queue_videos[next_idx].clone();
        // Keep swiping endless: fetch the next Shorts page a few items before the end.
        if matches!(self.active_queue, ActiveQueue::ShortsFeed)
            && queue_videos.len() - next_idx <= 3
        {
            self.load_more_shorts(cx);
        }
        let queue = self.active_queue.clone();
        if let Some(win) = window {
            self.open_video(next_video, queue, win, cx);
        } else {
            self.open_video_internal(next_video, queue, cx);
        }
    }

    pub(crate) fn short_queue_position(&self) -> Option<(usize, usize)> {
        let current = self.selected_video.as_ref()?;
        let mut shorts = self.active_queue_videos().filter(|v| is_short_video(v));
        let position = shorts.position(|v| v.id == current.id)? + 1;
        Some((position, position + shorts.count()))
    }

    pub(crate) fn playlist_progress_badge(&self) -> Option<String> {
        let ActiveQueue::Playlist { videos, .. } = &self.active_queue else {
            return None;
        };
        if videos.is_empty() {
            return None;
        }
        let current_id = self.selected_video.as_ref()?.id.as_str();
        let pos = videos.iter().position(|v| v.id == current_id)?;
        let current = (pos + 1).to_string();
        let total = videos.len().to_string();
        Some(tf(
            self.settings.language,
            "transport.playlist_badge",
            &[&current, &total],
        ))
    }

    pub(crate) fn play_adjacent_video(
        &mut self,
        offset: isize,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let queue_videos: Vec<_> = self.active_queue_videos().collect();
        if queue_videos.is_empty() {
            return;
        }
        let len = queue_videos.len() as isize;
        let next_idx = if let Some(current) = &self.selected_video {
            if let Some(pos) = queue_videos.iter().position(|v| v.id == current.id) {
                (pos as isize + offset).rem_euclid(len) as usize
            } else if offset >= 0 {
                0
            } else {
                queue_videos.len() - 1
            }
        } else if offset >= 0 {
            0
        } else {
            queue_videos.len() - 1
        };

        let next_video = queue_videos[next_idx].clone();
        // Keep swiping endless: fetch the next Shorts page a few items before the end.
        if matches!(self.active_queue, ActiveQueue::ShortsFeed)
            && queue_videos.len() - next_idx <= 3
        {
            self.load_more_shorts(cx);
        }
        let queue = self.active_queue.clone();
        if self.is_gallery_mode() {
            self.advance_to_video(next_video, queue, cx);
        } else if let Some(win) = window {
            self.open_video(next_video, queue, win, cx);
        } else {
            self.open_video_internal(next_video, queue, cx);
        }
    }

    pub(crate) fn paste_and_play(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.settings.language;
        let Some(text) = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        else {
            self.set_notice(tr(lang, "notice.clipboard_empty"), cx);
            return;
        };

        // Check npub / nprofile first
        if let Some((pubkey_hex, hint_relays)) = nostr_feed::extract_author_from_nip19(&text) {
            self.set_notice(tr(lang, "notice.loading_profile"), cx);
            self.open_author(pubkey_hex, hint_relays, cx);
            return;
        }

        // Check nevent / naddr video pointer
        if let Some(token) = extract_nip19_token(&text) {
            self.set_notice(tr(lang, "notice.loading_clipboard"), cx);
            let (tx, rx) = oneshot::channel();
            self.runtime.spawn(async move {
                let res = nostr_feed::fetch_video_by_nip19(&token).await;
                let _ = tx.send(res);
            });

            let window_handle = window.window_handle();
            self._nip19_task = Some(cx.spawn(async move |this, cx| {
                let Ok(result) = rx.await else {
                    return;
                };
                match result {
                    Ok(video) => {
                        let _ = cx.update_window(window_handle, |_, window, cx| {
                            let _ = this.update(cx, |this, cx| {
                                if !this.videos.iter().any(|v| v.id == video.id) {
                                    this.remember_video_profiles(std::slice::from_ref(&video));
                                    this.videos.insert(0, video.clone());
                                }
                                this.open_video(video, ActiveQueue::GlobalFeed, window, cx);
                            });
                        });
                    }
                    Err(err) => {
                        let _ = this.update(cx, |this, cx| {
                            let lang = this.settings.language;
                            let detail = truncate_chars(&err.to_string(), 44);
                            this.set_notice(tf(lang, "notice.nip19_error", &[&detail]), cx);
                        });
                    }
                }
            }));
            return;
        }

        // Direct HTTP(S) video URL
        if text.starts_with("http://") || text.starts_with("https://") {
            let item = adhoc_video_from_url(text);
            let title = truncate_chars(&item.title, 36);
            let notice = tf(lang, "notice.playing", &[&title]);
            self.open_video(item, ActiveQueue::GlobalFeed, window, cx);
            self.set_notice(notice, cx);
            return;
        }

        self.set_notice(tr(lang, "notice.clipboard_no_video"), cx);
    }

    /// Drops the current video picture (new video or stream is loading).
    pub(crate) fn clear_video_frame(&mut self, cx: &mut Context<Self>) {
        self.has_video_frame = false;
        self.video_layer.update(cx, |layer, cx| {
            layer.clear();
            cx.notify();
        });
    }

    /// Whether the video is on screen (player, Shorts stage or mini player). Frames are only
    /// pulled while this holds.
    pub(crate) fn video_canvas_visible(&self) -> bool {
        self.mini_player_visible()
            || (!self.is_gallery_mode() && (self.selected_video.is_some() || self.is_live_mode()))
    }

    pub(crate) fn is_live_mode(&self) -> bool {
        matches!(
            self.community.live_playback.mode,
            crate::live::playback::PlaybackMode::Live { .. }
        )
    }

    pub(crate) fn public_video_ref(video: &VideoItem) -> String {
        use nostr_sdk::prelude::{
            Coordinate, EventId, Kind, Nip19Coordinate, Nip19Event, PublicKey,
        };
        if (video.kind == 34235 || video.kind == 34236)
            && let Some(d) = video.identifier.as_deref().filter(|s| !s.is_empty())
            && let Ok(pk) = PublicKey::from_hex(&video.pubkey)
        {
            let coord = Coordinate::new(Kind::from_u16(video.kind), pk).identifier(d);
            if let Ok(bech) = Nip19Coordinate::new(coord, Vec::new()).to_bech32() {
                return bech;
            }
        }
        if let Ok(eid) = EventId::from_hex(&video.id)
            && let Ok(bech) = Nip19Event::new(eid).to_bech32()
        {
            return bech;
        }
        video.id.clone()
    }

    pub(crate) fn open_right_sidebar_tab(&mut self, tab: RightSidebarTab, cx: &mut Context<Self>) {
        self.show_info_sidebar = true;
        self.right_sidebar_tab = tab;
        self.note_user_activity();
        cx.notify();
    }

    pub(crate) fn toggle_info_sidebar(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.is_gallery_mode() {
            self.exit_gallery_to_player(cx);
            self.open_right_sidebar_tab(RightSidebarTab::Info, cx);
            return;
        }
        if self.show_info_sidebar && self.right_sidebar_tab == RightSidebarTab::Info {
            self.show_info_sidebar = false;
        } else {
            self.show_info_sidebar = true;
            self.right_sidebar_tab = RightSidebarTab::Info;
        }
        self.note_user_activity();
        cx.notify();
    }

    pub(crate) fn toggle_chat_sidebar(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.is_gallery_mode() {
            self.exit_gallery_to_player(cx);
            self.open_right_sidebar_tab(RightSidebarTab::Chat, cx);
            return;
        }
        if self.show_info_sidebar && self.right_sidebar_tab == RightSidebarTab::Chat {
            self.show_info_sidebar = false;
        } else {
            self.show_info_sidebar = true;
            self.right_sidebar_tab = RightSidebarTab::Chat;
        }
        self.note_user_activity();
        cx.notify();
    }

    fn nav_snapshot(&self) -> NavSnapshot {
        NavSnapshot {
            main_view_mode: self.main_view_mode,
            browse_mode: self.browse_mode.clone(),
            active_author_pubkey: self.active_author_pubkey.clone(),
        }
    }

    pub(crate) fn push_nav_snapshot(&mut self) {
        let snap = self.nav_snapshot();
        if self.nav_back_stack.last() == Some(&snap) {
            return;
        }
        if self.nav_back_stack.len() >= 20 {
            self.nav_back_stack.remove(0);
        }
        self.nav_back_stack.push(snap);
    }

    pub(crate) fn go_back(&mut self, cx: &mut Context<Self>) {
        let Some(snap) = self.nav_back_stack.pop() else {
            return;
        };
        self._playlist_task = None;
        self.main_view_mode = match snap.main_view_mode {
            // Something else may have started in the mini player meanwhile.
            MainViewMode::Player | MainViewMode::Shorts => self.stage_for_current_video(),
            view => view,
        };
        if self.browse_mode != snap.browse_mode {
            self.search_input.set_text(&match &snap.browse_mode {
                BrowseMode::Feed => String::new(),
                BrowseMode::Search(query) => query.clone(),
                BrowseMode::Tag(tag) => format!("#{tag}"),
            });
            match snap.browse_mode {
                BrowseMode::Feed => self.refresh_feed(cx),
                other => {
                    self.browse_mode = other;
                    self.reload_current_list(cx);
                }
            }
        }
        if let (MainViewMode::AuthorFull(_), Some(pubkey)) =
            (snap.main_view_mode, &snap.active_author_pubkey)
        {
            // The catalog may belong to a channel opened in between.
            self.load_author(pubkey.clone(), Vec::new(), cx);
        }
        self.community.active_input = community_ui::ActiveCommunityInput::None;
        self.note_user_activity();
        cx.notify();
    }

    /// After signing out, views that need an account must not stay reachable.
    pub(crate) fn leave_account_views(&mut self) {
        self.community.notification_return_pending = false;
        self.nav_back_stack
            .retain(|snap| !needs_account(snap.main_view_mode));
        self.nav_back_stack.dedup();
        if needs_account(self.main_view_mode) {
            self.main_view_mode = MainViewMode::BrowseGrid;
            // Going back must not lead to the view that is already open.
            let current = self.nav_snapshot();
            self.nav_back_stack.pop_if(|snap| *snap == current);
        }
    }

    pub(crate) fn is_gallery_mode(&self) -> bool {
        is_gallery(self.main_view_mode)
    }

    pub(crate) fn enter_gallery(&mut self, target: MainViewMode, cx: &mut Context<Self>) {
        if self.main_view_mode != target {
            self.push_nav_snapshot();
        }
        self.main_view_mode = target;
        self.community.active_input = community_ui::ActiveCommunityInput::None;
        self.note_user_activity();
        cx.notify();
    }

    fn stage_for_current_video(&self) -> MainViewMode {
        if self.selected_video.as_ref().is_some_and(is_short_video) {
            MainViewMode::Shorts
        } else {
            MainViewMode::Player
        }
    }

    /// Call before a full view gives way to the player, whose overview button leads back.
    pub(crate) fn remember_gallery(&mut self) {
        if self.is_gallery_mode() {
            drop_player_entries(&mut self.nav_back_stack);
            self.push_nav_snapshot();
        }
    }

    pub(crate) fn exit_gallery_to_player(&mut self, cx: &mut Context<Self>) {
        self.remember_gallery();
        self.main_view_mode = self.stage_for_current_video();
        self.note_user_activity();
        cx.notify();
    }

    /// Switches between the player and the full view it was opened from.
    pub(crate) fn toggle_browse_grid(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.is_gallery_mode() {
            self.exit_gallery_to_player(cx);
            return;
        }
        drop_player_entries(&mut self.nav_back_stack);
        if !self.nav_back_stack.is_empty() {
            self.go_back(cx);
        } else {
            self.enter_gallery(MainViewMode::BrowseGrid, cx);
        }
    }
}

/// Views whose tab is only there while signed in.
fn needs_account(mode: MainViewMode) -> bool {
    matches!(
        mode,
        MainViewMode::Subscriptions | MainViewMode::Library | MainViewMode::Notifications
    )
}

fn is_gallery(mode: MainViewMode) -> bool {
    !matches!(mode, MainViewMode::Player | MainViewMode::Shorts)
}

/// Removes the player from the end of the history. Going back and forth between it and the
/// same full view would otherwise fill the history.
fn drop_player_entries(history: &mut Vec<NavSnapshot>) {
    let kept = history
        .iter()
        .rposition(|snap| is_gallery(snap.main_view_mode))
        .map_or(0, |last| last + 1);
    history.truncate(kept);
}

/// The right panel's tab after a video change: starting a playlist shows its list, and
/// moving within one keeps the open tab. Any other video starts on its info.
fn tab_for_new_video(
    current: RightSidebarTab,
    old_queue: &ActiveQueue,
    new_queue: &ActiveQueue,
) -> RightSidebarTab {
    let is_playlist = |queue: &ActiveQueue| matches!(queue, ActiveQueue::Playlist { .. });
    if is_playlist(new_queue) && (current == RightSidebarTab::Playlist || !is_playlist(old_queue)) {
        RightSidebarTab::Playlist
    } else {
        RightSidebarTab::Info
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_is_dropped_from_the_end_of_the_history_only() {
        let snap = |main_view_mode| NavSnapshot {
            main_view_mode,
            browse_mode: BrowseMode::Feed,
            active_author_pubkey: None,
        };
        let modes = [
            MainViewMode::Player,
            MainViewMode::BrowseGrid,
            MainViewMode::Player,
            MainViewMode::Shorts,
        ];
        let mut history: Vec<_> = modes.into_iter().map(snap).collect();
        drop_player_entries(&mut history);
        assert_eq!(history.len(), 2);
        assert_eq!(history[1].main_view_mode, MainViewMode::BrowseGrid);

        let mut only_player = vec![snap(MainViewMode::Player)];
        drop_player_entries(&mut only_player);
        assert!(only_player.is_empty());
    }

    #[test]
    fn playlist_tab_opens_with_a_playlist_and_stays_while_it_plays() {
        use RightSidebarTab::{Comments, Info, Playlist, Related};
        let playlist = ActiveQueue::Playlist {
            title: String::new(),
            videos: Arc::default(),
        };
        let feed = ActiveQueue::GlobalFeed;
        assert_eq!(tab_for_new_video(Related, &feed, &playlist), Playlist);
        assert_eq!(tab_for_new_video(Playlist, &playlist, &playlist), Playlist);
        assert_eq!(tab_for_new_video(Comments, &playlist, &playlist), Info);
        assert_eq!(tab_for_new_video(Playlist, &playlist, &feed), Info);
    }
}
