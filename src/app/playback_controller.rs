use super::shortcuts_overlay::is_question_mark;
use crate::*;

impl NosTubeApp {
    pub(crate) fn start_poll_loop(&mut self, cx: &mut Context<Self>) {
        self._poll_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(FRAME_POLL_INTERVAL).await;
                let keep_running = this.update(cx, |this, cx| {
                    // Re-plan the sync only when stage or activity flips.
                    let view = (this.video_on_stage(), cx.active_window().is_none());
                    if view != this.sync_view {
                        this.sync_view = view;
                        this.window_inactive = view.1;
                        this.update_sync();
                    }
                    this.resolve_profiles(cx);
                    this.resolve_personal_scores(cx);
                    let mut changed = this.poll_images();
                    this.update_shorts_preload();

                    let pending_files: Vec<std::path::PathBuf> = this
                        .pending_open_files
                        .lock()
                        .ok()
                        .map(|mut q| std::mem::take(&mut *q))
                        .unwrap_or_default();
                    if !pending_files.is_empty() {
                        this.open_local_files(pending_files, cx);
                        changed = true;
                    }

                    if this.selected_video.is_some()
                        || this.audio.selected.is_some()
                        || this.is_live_mode()
                    {
                        // Only convert/upload frames while the video canvas is on screen.
                        // The player keeps the newest frame in its slot, so coming back
                        // to the player shows the current picture right away.
                        // A frame only repaints the video layer, not the app view.
                        if this.video_canvas_visible()
                            && let Some(frame) = this.player.take_latest_frame()
                            && let Some(new_img) =
                                bgra_to_render_image(frame.width, frame.height, frame.bgra)
                        {
                            this.video_layer.update(cx, |layer, cx| {
                                layer.set_frame(new_img);
                                cx.notify();
                            });
                            if !this.has_video_frame {
                                this.has_video_frame = true;
                                changed = true;
                            }
                        }

                        // GPU frames reach the screen without passing through here; only
                        // the first one changes the UI (poster and spinner go away).
                        if !this.has_video_frame
                            && this.video_canvas_visible()
                            && this.player.gpu_has_frame()
                        {
                            this.has_video_frame = true;
                            this.video_layer.update(cx, |layer, cx| {
                                layer.show_gpu_video();
                                cx.notify();
                            });
                            changed = true;
                        }

                        let new_state = this.player.state();
                        if playback_state_changed(&this.playback, &new_state) {
                            this.playback = new_state;
                            changed = true;
                        }
                        // The error replaces a picture that was already playing.
                        if this.has_video_frame && is_playback_error(&this.playback.status_text) {
                            this.clear_video_frame(cx);
                            changed = true;
                        }

                        // Record progress roughly once per second, save to disk every 5s.
                        if this.last_history_tick.elapsed() >= Duration::from_secs(1) {
                            this.last_history_tick = Instant::now();
                            if let Some(video) = this.selected_video.clone() {
                                let duration = if this.playback.duration > 0.0 {
                                    this.playback.duration
                                } else {
                                    video.duration_secs as f64
                                };
                                let position = if this.playback.eof && duration > 0.0 {
                                    duration
                                } else {
                                    this.playback.position
                                };
                                let stored_position = this
                                    .history
                                    .entries
                                    .iter()
                                    .find(|entry| entry.video.id == video.id)
                                    .map(|entry| entry.position);
                                let moved = stored_position
                                    .is_none_or(|prev| (prev - position).abs() >= 0.75);
                                if position.is_finite()
                                    && position >= 0.0
                                    && (moved || this.playback.eof)
                                {
                                    this.history.record(&video, position, duration);
                                    if this.playback.eof
                                        || this.last_history_save.elapsed()
                                            >= Duration::from_secs(5)
                                    {
                                        let _ = this.history.save();
                                        this.last_history_save = Instant::now();
                                    }
                                }
                            }
                        }

                        // A track that plays again after its end (play, seeking back) ends again.
                        if this.audio.selected.is_some()
                            && !this.playback.eof
                            && this.last_video_load.elapsed() >= Duration::from_millis(1500)
                        {
                            this.eof_advanced = false;
                        }

                        // Auto-loop Shorts and repeated tracks, or auto-advance playlists/related once per EOF
                        // (wait briefly after load to ignore stale EOF).
                        if this.playback.eof
                            && !this.eof_advanced
                            && this.last_video_load.elapsed() >= Duration::from_millis(1500)
                        {
                            // In a playlist that plays on, a Short is one video of many.
                            let plays_on = this.settings.auto_advance_playlists
                                && matches!(this.active_queue, ActiveQueue::Playlist { .. });
                            let loops = !plays_on
                                && (matches!(this.main_view_mode, MainViewMode::Shorts)
                                    || (this.is_gallery_mode()
                                        && this
                                            .selected_video
                                            .as_ref()
                                            .is_some_and(is_short_video)));
                            let has_audio = this.audio.selected.is_some();
                            let restarts = has_audio && this.audio.restarts_at_end();
                            if has_audio && !restarts {
                                this.eof_advanced = true;
                                if this.step_audio_track(1, cx) {
                                    changed = true;
                                }
                            } else if loops || restarts {
                                this.player.seek_absolute(0.0);
                                if this.playback.paused {
                                    this.player.toggle_pause();
                                }
                                this.playback.eof = false;
                                this.playback.paused = false;
                                this.playback.position = 0.0;
                                this.eof_advanced = false;
                                this.last_video_load = Instant::now();
                                changed = true;
                            } else {
                                let queue = this.active_queue.clone();
                                let lang = this.settings.language;
                                let current_id =
                                    this.selected_video.as_ref().map(|video| video.id.clone());
                                let next: Option<(VideoItem, String)> = match &queue {
                                    ActiveQueue::Playlist { title, videos }
                                        if this.settings.auto_advance_playlists =>
                                    {
                                        next_queue_item(videos, current_id.as_deref()).map(
                                            |(video, num, total)| {
                                                let label = truncate_chars(&single_line(title), 22);
                                                let num = num.to_string();
                                                let total = total.to_string();
                                                (
                                                    video,
                                                    tf(
                                                        lang,
                                                        "notice.auto_play_playlist",
                                                        &[&num, &total, &label],
                                                    ),
                                                )
                                            },
                                        )
                                    }
                                    ActiveQueue::Related { videos }
                                        if this.settings.auto_advance_related =>
                                    {
                                        next_queue_item(videos, current_id.as_deref()).map(
                                            |(video, num, total)| {
                                                let title =
                                                    truncate_chars(&single_line(&video.title), 22);
                                                let num = num.to_string();
                                                let total = total.to_string();
                                                (
                                                    video,
                                                    tf(
                                                        lang,
                                                        "notice.auto_play_related",
                                                        &[&num, &total, &title],
                                                    ),
                                                )
                                            },
                                        )
                                    }
                                    _ => None,
                                };

                                if let Some((next_video, notice)) = next {
                                    this.eof_advanced = true;
                                    this.advance_to_video(next_video, queue, cx);
                                    this.set_notice(notice, cx);
                                    changed = true;
                                } else if matches!(
                                    queue,
                                    ActiveQueue::Playlist { .. } | ActiveQueue::Related { .. }
                                ) {
                                    this.eof_advanced = true;
                                }
                            }
                        }
                    }

                    this.sync_system_playback(cx);

                    // Auto-hide player chrome after idle delay with a smooth ease-out fade
                    // (even when the chat/info sidebar stays open). Shorts have no chrome to hide.
                    if this.chrome_visible
                        && !matches!(this.main_view_mode, MainViewMode::Shorts)
                        && crate::app::navigation::is_cinema(
                            this.main_view_mode,
                            this.selected_video.is_some() || this.is_live_mode(),
                            this.audio.selected.is_some(),
                        )
                        && !this.dragging_seek
                        && !this.dragging_volume
                        && !this.search_focused
                    {
                        let elapsed = this.last_mouse_move.elapsed();
                        if elapsed >= FULLSCREEN_HIDE_DELAY + CHROME_FADE_DURATION {
                            this.chrome_opacity = 0.0;
                            this.chrome_visible = false;
                            changed = true;
                        } else if elapsed >= FULLSCREEN_HIDE_DELAY {
                            let t = ((elapsed - FULLSCREEN_HIDE_DELAY).as_secs_f32()
                                / CHROME_FADE_DURATION.as_secs_f32())
                            .clamp(0.0, 1.0);
                            let eased = 1.0 - (1.0 - t).powi(3);
                            let next_opacity = (1.0 - eased).clamp(0.0, 1.0);
                            if (this.chrome_opacity - next_opacity).abs() > 0.005 {
                                this.chrome_opacity = next_opacity;
                                changed = true;
                            }
                        }
                    }

                    // Blink the caret of a focused text input.
                    if this.search_focused
                        || this.zaps.dialog.is_some()
                        || this
                            .library
                            .dialog
                            .as_ref()
                            .is_some_and(|dialog| dialog.typing)
                        || this.community.active_input != community_ui::ActiveCommunityInput::None
                    {
                        let phase = ui_controls::caret_visible();
                        if phase != this.caret_phase {
                            this.caret_phase = phase;
                            changed = true;
                        }
                    }

                    if this.community.delivery.expire_confirmed(Instant::now()) {
                        this.delivery_panel_open &= !this.community.delivery.is_empty();
                        changed = true;
                    }

                    // Expire transient toast notice
                    if let Some((_, expires_at)) = &this.notice
                        && Instant::now() >= *expires_at
                    {
                        this.notice = None;
                        changed = true;
                    }

                    if this.last_session_save.elapsed() >= Duration::from_secs(5) {
                        this.save_session_now(None);
                    }

                    if changed {
                        cx.notify();
                    }
                    true
                });

                if !matches!(keep_running, Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn adjust_volume(&mut self, delta: f64, cx: &mut Context<Self>) {
        let next = (self.playback.volume + delta).clamp(0.0, 100.0);
        self.player.set_volume(next);
        self.playback.volume = next;
        if next > 0.0 && self.playback.muted {
            self.player.toggle_mute();
            self.playback.muted = false;
        }
        cx.notify();
    }

    pub(crate) fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        self.player.toggle_mute();
        self.playback.muted = !self.playback.muted;
        self.note_user_activity();
        cx.notify();
    }

    pub(crate) fn cycle_speed(&mut self, cx: &mut Context<Self>) {
        let current = self.playback.speed;
        let idx = SPEED_STEPS
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                (*a - current)
                    .abs()
                    .partial_cmp(&(*b - current).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(i, _)| i)
            .unwrap_or(0);
        let next = SPEED_STEPS[(idx + 1) % SPEED_STEPS.len()];
        self.player.set_speed(next);
        self.playback.speed = next;
        cx.notify();
    }

    pub(crate) fn handle_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.last_mouse_move = Instant::now();
        let mut changed = self.clear_card_selection_on_move(event.position);

        if !self.chrome_visible || self.chrome_opacity < 1.0 {
            self.chrome_visible = true;
            self.chrome_opacity = 1.0;
            changed = true;
        }

        if self.dragging_seek {
            if event.pressed_button != Some(MouseButton::Left) {
                if let Some(target) = self.seek_preview_secs.take() {
                    if self.should_send_seek(target) {
                        self.player.seek_absolute(target);
                    }
                    self.playback.position = target;
                }
                self.last_sent_seek_secs = None;
                self.dragging_seek = false;
                changed = true;
            } else if let Some(bounds) = self.progress_bounds.get() {
                let width = bounds.size.width.as_f32();
                let duration = if self.audio.selected.is_some() {
                    self.audio_duration()
                } else {
                    self.playback.duration
                };
                if width > 0.0 && duration > 0.0 {
                    let rel_x = (event.position.x - bounds.left()).as_f32();
                    let frac = (rel_x / width).clamp(0.0, 1.0) as f64;
                    let target = frac * duration;
                    self.seek_preview_secs = Some(target);
                    if self.last_drag_seek.elapsed() >= Duration::from_millis(60)
                        && self.should_send_seek(target)
                    {
                        self.player.seek_absolute(target);
                        self.last_sent_seek_secs = Some(target);
                        self.last_drag_seek = Instant::now();
                    }
                    changed = true;
                }
            }
        }

        if !self.dragging_seek {
            let new_hover = if matches!(self.main_view_mode, MainViewMode::Player) {
                self.progress_bounds.get().and_then(|bounds| {
                    let width = bounds.size.width.as_f32();
                    if width > 0.0 && bounds.contains(&event.position) {
                        let rel_x = (event.position.x - bounds.left()).as_f32();
                        Some((rel_x / width).clamp(0.0, 1.0))
                    } else {
                        None
                    }
                })
            } else {
                None
            };
            let hover_changed = match (self.hover_seek_frac, new_hover) {
                (Some(a), Some(b)) => (a - b).abs() > 0.001,
                (None, None) => false,
                _ => true,
            };
            if hover_changed {
                self.hover_seek_frac = new_hover;
                changed = true;
            }
        }

        if self.dragging_volume {
            if event.pressed_button != Some(MouseButton::Left) {
                self.dragging_volume = false;
                changed = true;
            } else if let Some(bounds) = self.volume_bounds.get() {
                let width = bounds.size.width.as_f32();
                if width > 0.0 {
                    let rel_x = (event.position.x - bounds.left()).as_f32();
                    let vol = ((rel_x / width).clamp(0.0, 1.0) * 100.0) as f64;
                    self.player.set_volume(vol);
                    self.playback.volume = vol;
                    if vol > 0.0 && self.playback.muted {
                        self.player.toggle_mute();
                        self.playback.muted = false;
                    }
                    changed = true;
                }
            }
        }

        if changed {
            cx.notify();
        }
    }

    fn should_send_seek(&self, target: f64) -> bool {
        self.last_sent_seek_secs
            .is_none_or(|prev| (prev - target).abs() >= 0.25)
    }

    pub(crate) fn handle_mouse_up(
        &mut self,
        _event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;

        if self.dragging_seek {
            if let Some(target) = self.seek_preview_secs.take() {
                if self.should_send_seek(target) {
                    self.player.seek_absolute(target);
                }
                self.playback.position = target;
            }
            self.last_sent_seek_secs = None;
            self.dragging_seek = false;
            changed = true;
        }

        if self.dragging_volume {
            self.dragging_volume = false;
            changed = true;
        }

        if changed {
            cx.notify();
        }
    }

    pub(crate) fn apply_settings_change(
        &mut self,
        dirty_feed: bool,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut AppSettings, &MpvPlayer, &mut PlaybackState),
    ) {
        let old_proxy = self.settings.use_image_proxy;
        let old_proxy_url = self.settings.image_proxy_url.clone();
        let old_servers = self.settings.active_blossom_servers();
        f(&mut self.settings, &self.player, &mut self.playback);
        nostr_feed::set_search_service_url(&self.settings.search_service_url);
        nostr_feed::set_image_proxy_url(&self.settings.image_proxy_url);
        self.community.moderation_policy.nsfw_filter = self.settings.nsfw_filter;
        media_url::set_own_servers(&self.settings.active_blossom_servers());
        self.images.settings_changed(
            old_proxy != self.settings.use_image_proxy
                || old_proxy_url != self.settings.image_proxy_url
                || old_servers != self.settings.active_blossom_servers(),
        );
        if let Err(err) = self.settings.save() {
            let lang = self.settings.language;
            let detail = truncate_chars(&err.to_string(), 36);
            self.set_notice(tf(lang, "notice.save_error", &[&detail]), cx);
            return;
        }
        self.update_sync();
        if dirty_feed {
            self.reload_current_list(cx);
            if let Some(video_id) = self.selected_video.as_ref().map(|video| video.id.clone()) {
                self.load_related_for_video(video_id, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.open_settings_window(None, cx);
    }

    pub(crate) fn open_settings_at(
        &mut self,
        tab: settings_ui::SettingsTab,
        cx: &mut Context<Self>,
    ) {
        self.open_settings_window(Some(tab), cx);
    }

    fn open_settings_window(
        &mut self,
        tab: Option<settings_ui::SettingsTab>,
        cx: &mut Context<Self>,
    ) {
        if let Some(handle) = self.settings_window {
            if handle
                .update(cx, |settings, window, cx| {
                    if let Some(tab) = tab {
                        settings.show_tab(tab, cx);
                    }
                    window.activate_window();
                    cx.activate(true);
                })
                .is_ok()
            {
                return;
            }
            self.settings_window = None;
        }

        let tab = tab.unwrap_or(settings_ui::SettingsTab::General);
        let main_app = cx.entity().clone();
        let lang = self.settings.language;
        let bounds = Bounds::centered(None, size(px(800.0), px(580.0)), cx);
        #[cfg(target_os = "macos")]
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(tr(lang, "settings.window_title").into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(14.0), px(14.0))),
            }),
            window_background: WindowBackgroundAppearance::Blurred,
            focus: true,
            ..Default::default()
        };
        #[cfg(not(target_os = "macos"))]
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(tr(lang, "settings.window_title").into()),
                ..Default::default()
            }),
            window_background: WindowBackgroundAppearance::Opaque,
            focus: true,
            // Tiling window managers let a window with a parent float above it.
            kind: if cfg!(target_os = "linux") {
                gpui::WindowKind::Floating
            } else {
                gpui::WindowKind::Normal
            },
            #[cfg(target_os = "linux")]
            app_id: Some("be.nostu.native".into()),
            ..Default::default()
        };

        let on_top = self.keep_on_top;
        let open_task = cx.open_window(options, move |window, cx| {
            cx.new(|cx| SettingsWindow::new(main_app, tab, window, cx))
        });

        self._open_settings_task = Some(cx.spawn(async move |this, cx| {
            if let Ok(handle) = open_task.await {
                // A pinned player would otherwise cover its own settings.
                if on_top
                    && let Ok(Some(native)) =
                        handle.update(cx, |_, window, _| window_top::handle(window))
                {
                    native.set(true);
                }
                let _ = this.update(cx, |this, _| {
                    this.settings_window = Some(handle);
                });
            }
        }));
    }

    pub(crate) fn tooltip_view(text: impl Into<SharedString>, cx: &mut App) -> gpui::AnyView {
        let text = text.into();
        cx.new(move |_| SimpleTooltip { text: text.clone() }).into()
    }

    pub(crate) fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        let cmd_or_ctrl = mods.platform || mods.control;

        let question_mark = is_question_mark(key, event.keystroke.key_char.as_deref());
        if self.shortcuts_open {
            if key == "escape" || question_mark {
                self.toggle_shortcuts_overlay(cx);
            }
            return;
        }
        if self.update_dialog_open() {
            if key == "escape" {
                self.close_update_dialog(cx);
            }
            return;
        }

        if !self.login_panel_open
            && (self.handle_zap_dialog_key(event, cx) || self.handle_library_dialog_key(event, cx))
        {
            return;
        }
        if self.cast_dialog_open() {
            if event.keystroke.key == "escape" {
                self.close_cast_dialog(cx);
            }
            return;
        }
        if self.share_dialog_open() {
            if event.keystroke.key == "escape" {
                self.close_share_dialog(cx);
            }
            return;
        }
        if key == "escape" && (self.login_panel_open || self.profile_panel_open) {
            self.close_account_overlays(cx);
            return;
        }
        if self.handle_onboarding_key(key, cmd_or_ctrl || mods.alt, cx) {
            return;
        }

        if self.handle_community_text_key(event, cx) {
            return;
        }

        if self.audio.filter_focused {
            let input = &mut self.audio.filter;
            match crate::components::primitives::text_input::apply_key(
                input,
                event,
                app::audio_view::AUDIO_FILTER_OPTIONS,
                cx,
            ) {
                text_edit::TextKeyOutcome::Cancel => {
                    if !self.audio.filter.text.is_empty() {
                        self.audio.filter = text_edit::TextEditBuffer::default();
                        self.refresh_audio_search(cx);
                    } else {
                        self.audio.filter_focused = false;
                    }
                    cx.notify();
                }
                text_edit::TextKeyOutcome::Edited | text_edit::TextKeyOutcome::Submit => {
                    self.refresh_audio_search(cx);
                    cx.notify();
                }
                text_edit::TextKeyOutcome::Typed => return,
                text_edit::TextKeyOutcome::Ignored if cmd_or_ctrl && key != "v" => {}
                text_edit::TextKeyOutcome::Ignored => return,
            }
            return;
        }

        if self.search_focused {
            let input = &mut self.search_input;
            match crate::components::primitives::text_input::apply_key(
                input,
                event,
                SEARCH_INPUT_OPTIONS,
                cx,
            ) {
                text_edit::TextKeyOutcome::Submit => self.submit_search(cx),
                text_edit::TextKeyOutcome::Cancel => {
                    self.search_focused = false;
                    cx.notify();
                }
                text_edit::TextKeyOutcome::Edited => cx.notify(),
                text_edit::TextKeyOutcome::Typed => return,
                // Other Cmd/Ctrl shortcuts keep working while the search box is focused.
                text_edit::TextKeyOutcome::Ignored if cmd_or_ctrl && key != "v" => {}
                text_edit::TextKeyOutcome::Ignored => return,
            }
            if !(cmd_or_ctrl && key != "v") {
                return;
            }
        }

        let overlay_open = self.community_overlay_open();
        if !self.search_focused
            && !overlay_open
            && !self.login_panel_open
            && !self.profile_panel_open
            && let Some(forward) =
                super::player_keys::chapter_key(key, mods, cfg!(target_os = "macos"))
        {
            self.seek_to_chapter(forward, cx);
            return;
        }

        if cmd_or_ctrl {
            if key == "v" {
                self.paste_and_play(window, cx);
            }
            return;
        }

        if mods.alt || self.login_panel_open || self.profile_panel_open {
            return;
        }
        if overlay_open && key != "escape" {
            return;
        }

        if question_mark {
            self.toggle_shortcuts_overlay(cx);
            return;
        }

        if matches!(self.main_view_mode, MainViewMode::Shorts) {
            match key {
                "up" => {
                    self.short_adjacent_video(-1, Some(window), cx);
                    return;
                }
                "down" => {
                    self.short_adjacent_video(1, Some(window), cx);
                    return;
                }
                _ => {}
            }
        }

        if self.select_card_with_key(key, window, cx) || self.scroll_with_key(key, cx) {
            return;
        }

        if self.control_video_with_key(key, event.keystroke.key_char.as_deref(), cx) {
            return;
        }

        match key {
            "/" => {
                self.begin_search_focus(window, cx);
            }
            "space" | "k" => {
                if self.selected_video.is_some()
                    || self.audio.selected.is_some()
                    || self.is_live_mode()
                {
                    self.toggle_playback(cx);
                }
            }
            "up" => {
                self.adjust_volume(5.0, cx);
                self.note_user_activity();
            }
            "down" => {
                self.adjust_volume(-5.0, cx);
                self.note_user_activity();
            }
            "n" => {
                if self.audio.selected.is_some() {
                    self.step_audio_track(1, cx);
                } else {
                    self.play_adjacent_video(1, Some(window), cx);
                }
            }
            "p" => {
                if self.audio.selected.is_some() {
                    self.step_audio_track(-1, cx);
                } else {
                    self.play_adjacent_video(-1, Some(window), cx);
                }
            }
            "f" => {
                window.toggle_fullscreen();
                self.note_user_activity();
                cx.notify();
            }
            "t" => self.toggle_keep_on_top(window, cx),
            "i" => {
                self.toggle_info_sidebar(window, cx);
            }
            "d" => {
                if self.selected_video.is_some() || self.is_live_mode() {
                    self.toggle_discussion(cx);
                }
            }
            "c" => {
                if self.selected_video.is_some() || self.is_live_mode() {
                    self.toggle_subtitles(cx);
                }
            }
            "m" => self.toggle_mute(cx),
            "g" => {
                self.toggle_browse_grid(window, cx);
            }
            "s" => self.open_settings(cx),
            "escape" => {
                if window.is_fullscreen() {
                    window.toggle_fullscreen();
                    self.note_user_activity();
                    cx.notify();
                } else if self.search_filters_open {
                    self.search_filters_open = false;
                    cx.notify();
                } else if !self.nav_back_stack.is_empty() {
                    self.go_back(cx);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn retry_current_playback(&mut self, cx: &mut Context<Self>) {
        if self.is_live_mode()
            && let Some(stream) = self.community.active_live_stream.clone()
        {
            self.open_live_stream(stream, cx);
            return;
        }
        let Some(video) = self.selected_video.clone() else {
            return;
        };
        let lang = self.settings.language;
        let pos = self.playback.position.max(0.0);
        let subs = subtitle_urls(&video);
        let play_urls = self.playback_urls(&video);
        self.playback.buffering = true;
        self.playback.eof = false;
        self.playback.status_text = tr(lang, "player.connecting").to_string();
        self.error_details_open = false;
        self.clear_video_frame(cx);
        self.player.load_urls(play_urls, subs, pos);
        self.ensure_blossom_mirrors_fetched(&video, cx);
        self.note_user_activity();
        cx.notify();
    }
}
