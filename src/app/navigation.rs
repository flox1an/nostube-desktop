use crate::*;

impl NosTubeApp {
    pub(crate) fn open_author(
        &mut self,
        pubkey_hex: String,
        hint_relays: Vec<String>,
        full_view: bool,
        cx: &mut Context<Self>,
    ) {
        if !is_real_author_pubkey(&pubkey_hex) {
            return;
        }

        if full_view
            || matches!(
                self.main_view_mode,
                MainViewMode::Subscriptions
                    | MainViewMode::Live
                    | MainViewMode::Library
                    | MainViewMode::Notifications
                    | MainViewMode::Shorts
            )
        {
            self.push_nav_snapshot();
            self.main_view_mode = MainViewMode::AuthorFull(AuthorTab::Videos);
        } else {
            self.push_nav_snapshot();
            self.show_feed_sidebar = true;
            self.sidebar_mode = SidebarMode::AuthorOverview;
            if matches!(self.main_view_mode, MainViewMode::BrowseGrid) {
                self.main_view_mode = MainViewMode::Player;
            }
        }

        // Reuse cached catalog if it's already loaded for this author
        if self.active_author_pubkey.as_deref() == Some(pubkey_hex.as_str())
            && self.author_catalog.is_some()
        {
            self.author_loading = false;
            self.author_error = None;
            cx.notify();
            return;
        }

        self.active_author_pubkey = Some(pubkey_hex.clone());
        self.author_catalog = None;
        self.author_loading = true;
        self.author_error = None;
        self.active_playlist = None;
        self.playlist_videos = Arc::default();
        self.playlist_error = None;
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

    pub(crate) fn open_playlist(
        &mut self,
        playlist: AuthorPlaylist,
        switch_to_player: bool,
        cx: &mut Context<Self>,
    ) {
        let playlist_id = playlist.id.clone();
        let relays = self
            .author_catalog
            .as_ref()
            .map(|c| c.relays_used.clone())
            .unwrap_or_default();

        self.active_playlist = Some(playlist.clone());
        self.playlist_videos = Arc::default();
        self.playlist_loading = true;
        self.playlist_error = None;
        self.sidebar_mode = SidebarMode::PlaylistQueue;
        self.show_feed_sidebar = true;
        if switch_to_player {
            self.main_view_mode = MainViewMode::Player;
        }
        cx.notify();

        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let result = nostr_feed::fetch_playlist_videos(&playlist, &relays).await;
            let _ = tx.send(result);
        });

        self._playlist_task = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.active_playlist.as_ref().map(|p| p.id.as_str())
                    != Some(playlist_id.as_str())
                {
                    return;
                }
                this.playlist_loading = false;
                match result {
                    Ok(videos) => {
                        this.remember_video_profiles(&videos);
                        this.playlist_videos = videos.into();
                        this.playlist_error = None;
                    }
                    Err(err) => {
                        this.playlist_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        }));
    }

    pub(crate) fn open_video_internal(
        &mut self,
        video: VideoItem,
        queue: ActiveQueue,
        cx: &mut Context<Self>,
    ) {
        self.save_current_history();
        self.push_nav_snapshot();
        let opened_from_gallery = self.is_gallery_mode();
        self.clear_video_frame(cx);
        self.eof_advanced = false;
        self.last_video_load = Instant::now();
        self.community.live_playback.return_to_video_mode();
        self.community.active_live_stream = None;
        self.community.live_chat.close();
        self._live_chat_task = None;
        self.right_sidebar_tab = RightSidebarTab::Info;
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
        let short = is_short_video(&video);
        if let Some(pos) = resume_secs {
            let time = format_time(pos);
            self.set_notice(tf(lang, "notice.resume_at", &[&time]), cx);
        }
        self.selected_video = Some(video);
        self.update_sync();
        self.read_local_comments(cx);
        self.active_queue = queue;
        if opened_from_gallery {
            if let Some(saved) = self.saved_gallery_sidebars.take() {
                self.show_feed_sidebar = saved.show_feed;
                self.show_info_sidebar = saved.show_info
                    && (saved.right_tab != RightSidebarTab::Chat || self.is_live_mode());
            } else {
                self.show_feed_sidebar = false;
                self.show_info_sidebar = false;
            }
        }
        self.main_view_mode = if short {
            MainViewMode::Shorts
        } else {
            MainViewMode::Player
        };
        if !(short && self.is_fullscreen && !self.chrome_visible) {
            self.note_user_activity();
        }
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
            ActiveQueue::Playlist { videos, .. } | ActiveQueue::History { videos } => {
                (videos, false)
            }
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
        if let Some(win) = window {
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
            self.open_author(pubkey_hex, hint_relays, true, cx);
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

    pub(crate) fn toggle_feed_sidebar(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.show_feed_sidebar = !self.show_feed_sidebar;
        if self.show_feed_sidebar && !matches!(self.main_view_mode, MainViewMode::Player) {
            self.main_view_mode = MainViewMode::Player;
        }
        self.note_user_activity();
        cx.notify();
    }

    /// Drops the current video picture (new video or stream is loading).
    pub(crate) fn clear_video_frame(&mut self, cx: &mut Context<Self>) {
        self.has_video_frame = false;
        self.video_layer.update(cx, |layer, cx| {
            layer.clear();
            cx.notify();
        });
    }

    /// Whether the video canvas is part of the current layout (Player or Shorts stage
    /// with something loaded). Frames are only pulled while this holds.
    pub(crate) fn video_canvas_visible(&self) -> bool {
        matches!(
            self.main_view_mode,
            MainViewMode::Player | MainViewMode::Shorts
        ) && (self.selected_video.is_some() || self.is_live_mode())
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
        if self.show_info_sidebar && self.right_sidebar_tab == RightSidebarTab::Info {
            self.show_info_sidebar = false;
        } else {
            self.show_info_sidebar = true;
            self.right_sidebar_tab = RightSidebarTab::Info;
        }
        if self.show_info_sidebar
            && !matches!(
                self.main_view_mode,
                MainViewMode::Player | MainViewMode::Shorts
            )
        {
            self.main_view_mode = MainViewMode::Player;
        }
        self.note_user_activity();
        cx.notify();
    }

    pub(crate) fn toggle_chat_sidebar(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.show_info_sidebar && self.right_sidebar_tab == RightSidebarTab::Chat {
            self.show_info_sidebar = false;
        } else {
            self.show_info_sidebar = true;
            self.right_sidebar_tab = RightSidebarTab::Chat;
        }
        if self.show_info_sidebar && !matches!(self.main_view_mode, MainViewMode::Player) {
            self.main_view_mode = MainViewMode::Player;
        }
        self.note_user_activity();
        cx.notify();
    }

    fn current_nav_label(&self) -> String {
        let lang = self.settings.language;
        match &self.main_view_mode {
            MainViewMode::BrowseGrid => match &self.browse_mode {
                BrowseMode::Feed => tr(lang, "nav.feed").to_string(),
                BrowseMode::Search(_) | BrowseMode::Tag(_) => tr(lang, "search.title").to_string(),
            },
            MainViewMode::Subscriptions => tr(lang, "nav.subscriptions").to_string(),
            MainViewMode::Live => tr(lang, "nav.live").to_string(),
            MainViewMode::Shorts | MainViewMode::ShortsGrid => tr(lang, "nav.shorts").to_string(),
            MainViewMode::Library => tr(lang, "nav.library").to_string(),
            MainViewMode::History => tr(lang, "history.title").to_string(),
            MainViewMode::Notifications => tr(lang, "nav.notifications").to_string(),
            MainViewMode::AuthorFull(_) => tr(lang, "nav.channel").to_string(),
            MainViewMode::Player => match &self.browse_mode {
                BrowseMode::Search(_) | BrowseMode::Tag(_) => tr(lang, "search.title").to_string(),
                BrowseMode::Feed => tr(lang, "nav.back_to_playback").to_string(),
            },
        }
    }

    pub(crate) fn push_nav_snapshot(&mut self) {
        let snap = NavSnapshot {
            main_view_mode: self.main_view_mode,
            sidebar_mode: self.sidebar_mode,
            show_feed_sidebar: self.show_feed_sidebar,
            browse_mode: self.browse_mode.clone(),
            active_author_pubkey: self.active_author_pubkey.clone(),
            label: self.current_nav_label(),
        };
        if let Some(last) = self.nav_back_stack.last()
            && last.main_view_mode == snap.main_view_mode
            && last.sidebar_mode == snap.sidebar_mode
            && last.browse_mode == snap.browse_mode
            && last.active_author_pubkey == snap.active_author_pubkey
        {
            return;
        }
        if self.nav_back_stack.len() >= 20 {
            self.nav_back_stack.remove(0);
        }
        self.nav_back_stack.push(snap);
    }

    pub(crate) fn nav_back_label(&self) -> Option<String> {
        let last = self.nav_back_stack.last()?;
        let lang = self.settings.language;
        Some(tf(lang, "nav.back_to", &[&last.label]))
    }

    pub(crate) fn go_back(&mut self, cx: &mut Context<Self>) {
        let Some(snap) = self.nav_back_stack.pop() else {
            return;
        };
        self.main_view_mode = snap.main_view_mode;
        self.sidebar_mode = snap.sidebar_mode;
        self.show_feed_sidebar = snap.show_feed_sidebar;
        self.browse_mode = snap.browse_mode;
        self.active_author_pubkey = snap.active_author_pubkey;
        self.community.active_input = community_ui::ActiveCommunityInput::None;
        self.note_user_activity();
        cx.notify();
    }

    pub(crate) fn is_gallery_mode(&self) -> bool {
        !matches!(
            self.main_view_mode,
            MainViewMode::Player | MainViewMode::Shorts
        )
    }

    pub(crate) fn enter_gallery(&mut self, target: MainViewMode, cx: &mut Context<Self>) {
        if !self.is_gallery_mode() && self.saved_gallery_sidebars.is_none() {
            self.saved_gallery_sidebars = Some(SavedSidebarLayout {
                show_feed: self.show_feed_sidebar,
                show_info: self.show_info_sidebar,
                right_tab: self.right_sidebar_tab,
            });
        }
        if self.main_view_mode != target {
            self.push_nav_snapshot();
        }
        self.main_view_mode = target;
        self.community.active_input = community_ui::ActiveCommunityInput::None;
        self.note_user_activity();
        cx.notify();
    }

    pub(crate) fn exit_gallery_to_player(&mut self, cx: &mut Context<Self>) {
        let layout = self.saved_gallery_sidebars.take();
        if let Some(saved) = layout {
            self.show_feed_sidebar = saved.show_feed;
            self.show_info_sidebar = saved.show_info
                && (saved.right_tab != RightSidebarTab::Chat || self.is_live_mode());
            self.right_sidebar_tab =
                if saved.right_tab == RightSidebarTab::Chat && !self.is_live_mode() {
                    RightSidebarTab::Info
                } else {
                    saved.right_tab
                };
        } else {
            self.show_feed_sidebar = false;
            self.show_info_sidebar = false;
        }
        self.main_view_mode = if self.selected_video.as_ref().is_some_and(is_short_video) {
            MainViewMode::Shorts
        } else {
            MainViewMode::Player
        };
        self.note_user_activity();
        cx.notify();
    }

    pub(crate) fn shrink_to_sidebar(&mut self, cx: &mut Context<Self>) {
        self.show_feed_sidebar = true;
        self.sidebar_mode = SidebarMode::Feed;
        self.saved_gallery_sidebars = None;
        self.main_view_mode = if self.selected_video.as_ref().is_some_and(is_short_video) {
            MainViewMode::Shorts
        } else {
            MainViewMode::Player
        };
        self.note_user_activity();
        cx.notify();
    }

    pub(crate) fn toggle_browse_grid(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.is_gallery_mode() {
            self.exit_gallery_to_player(cx);
        } else {
            self.enter_gallery(MainViewMode::BrowseGrid, cx);
        }
    }
}
