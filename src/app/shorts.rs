use crate::accent;
use crate::*;

impl NosTubeApp {
    pub(crate) fn open_shorts_view(&mut self, cx: &mut Context<Self>) {
        self.main_view_mode = MainViewMode::ShortsGrid;
        self.search_input.set_text("");
        self.community.active_input = community_ui::ActiveCommunityInput::None;
        self.load_shorts_feed(cx);
        cx.notify();
    }

    pub(crate) fn load_shorts_feed(&mut self, cx: &mut Context<Self>) {
        self.shorts_loading = true;
        self.shorts_error = None;
        self.reset_shorts_paging();
        let relays = self.settings.active_relays();
        let blossom_servers = self.settings.active_blossom_servers();
        let hide_nsfw = self.settings.nsfw_filter.hides();
        let daily_grouping = self.settings.daily_grouping;

        // Step 1: Show cached Shorts (kinds 22 / 34236) from local_relay immediately.
        let cache_servers = blossom_servers.clone();
        let (cache_tx, cache_rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let filter = nostr_sdk::prelude::Filter::new()
                .kinds([22u16, 34236u16].map(nostr_sdk::prelude::Kind::from_u16))
                .limit(200);
            let cached = local_relay::cached(filter).await;
            let page = nostr_feed::video_page(
                &cached,
                FETCH_VIDEO_LIMIT,
                None,
                &cache_servers,
                hide_nsfw,
                daily_grouping,
            );
            let _ = cache_tx.send(page);
        });
        cx.spawn(async move |this, cx| {
            let Ok(page) = cache_rx.await else {
                return;
            };
            if page.videos.is_empty() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                // The relay page already arrived and replaced the list: keep it.
                if !this.shorts_loading {
                    return;
                }
                let filtered: Vec<VideoItem> = page
                    .videos
                    .into_iter()
                    .filter(|v| !this.is_hidden_video(v))
                    .collect();
                this.shorts_videos = filtered;
                this.shorts_cursor_until = page.oldest_created_at.map(|ts| ts.saturating_sub(1));
                cx.notify();
            });
        })
        .detach();

        // Step 2: Refresh from relays (fetch_shorts_page ingests into local_relay).
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let res = nostr_feed::fetch_shorts_page(
                FETCH_VIDEO_LIMIT,
                None,
                &relays,
                &blossom_servers,
                hide_nsfw,
                daily_grouping,
            )
            .await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.shorts_loading = false;
                match res {
                    Ok(page) => {
                        let filtered: Vec<VideoItem> = page
                            .videos
                            .into_iter()
                            .filter(|v| !this.is_hidden_video(v))
                            .collect();
                        this.remember_video_profiles(&filtered);
                        // Replacing the list invalidates any next-page fetch begun from
                        // the cached list.
                        this.reset_shorts_paging();
                        this.shorts_videos = filtered;
                        this.shorts_cursor_until =
                            page.oldest_created_at.map(|ts| ts.saturating_sub(1));
                        this.shorts_exhausted = page.exhausted;
                        this.shorts_error = None;
                    }
                    Err(err) => {
                        this.shorts_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn reset_shorts_paging(&mut self) {
        self.shorts_generation = self.shorts_generation.wrapping_add(1);
        self.shorts_cursor_until = None;
        self.shorts_loading_more = false;
        self.shorts_exhausted = false;
        self._shorts_more_task = None;
    }

    /// Appends the next page of Shorts (older than what is shown) to `shorts_videos`.
    pub(crate) fn load_more_shorts(&mut self, cx: &mut Context<Self>) {
        if self.shorts_loading_more || self.shorts_exhausted {
            return;
        }
        let Some(until) = self.shorts_cursor_until else {
            return;
        };
        self.shorts_loading_more = true;
        let generation = self.shorts_generation;
        let relays = self.settings.active_relays();
        let blossom_servers = self.settings.active_blossom_servers();
        let hide_nsfw = self.settings.nsfw_filter.hides();
        let daily_grouping = self.settings.daily_grouping;
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let remote = nostr_feed::fetch_shorts_page(
                FETCH_VIDEO_LIMIT,
                Some(until),
                &relays,
                &blossom_servers,
                hide_nsfw,
                daily_grouping,
            );
            next_page_local_first(
                &[22, 34236],
                Some(until),
                &blossom_servers,
                hide_nsfw,
                daily_grouping,
                remote,
                tx,
            )
            .await;
        });
        self._shorts_more_task = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.shorts_generation != generation {
                    return;
                }
                this.shorts_loading_more = false;
                match result {
                    Ok(page) => {
                        let allowed: Vec<VideoItem> = page
                            .videos
                            .into_iter()
                            .filter(|v| !this.is_hidden_video(v))
                            .collect();
                        this.remember_video_profiles(&allowed);
                        append_new_videos(&mut this.shorts_videos, allowed);
                        this.shorts_cursor_until =
                            page.oldest_created_at.map(|ts| ts.saturating_sub(1));
                        this.shorts_exhausted =
                            page.exhausted || this.shorts_cursor_until.is_none();
                    }
                    Err(err) => {
                        // Stop paging; `load_shorts_feed` resets it.
                        this.shorts_exhausted = true;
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

    pub(crate) fn render_shorts_grid(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let shorts = &self.shorts_videos;
        const GAP: f32 = 14.0;
        let available = self.page_grid_width(window);
        let (card_width, cols) = grid_card_width(available, 186.0, GAP, 16);

        let cards: Vec<_> = shorts
            .iter()
            .enumerate()
            .filter_map(|(i, v)| (!self.is_hidden_video(v)).then_some(i))
            .collect();

        // Also fills a viewport the first page does not overflow (no scroll event then).
        let app = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = app.update(cx, |this, cx| {
                if wants_next_page(&this.shorts_grid_scroll_handle) {
                    this.load_more_shorts(cx);
                }
            });
        });
        div()
            .id("shorts-grid-scroll")
            .flex_1()
            .w_full()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.shorts_grid_scroll_handle)
            .on_scroll(cx.listener(|this, _, _, cx| {
                if wants_next_page(&this.shorts_grid_scroll_handle) {
                    this.load_more_shorts(cx);
                }
            }))
            .bg(rgb(BG_SIDEBAR))
            .p_5()
            .pb(self.mini_player_room(20.0))
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(tr(lang, "nav.shorts")),
                    )
                    .child(
                        div()
                            .id("shorts-refresh-btn")
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(BG_BUTTON))
                            .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.load_shorts_feed(cx);
                            }))
                            .child(tr(lang, "common.refresh")),
                    ),
            )
            .when(!cards.is_empty() && self.shorts_error.is_some(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(rgba(0xf59e0b1a))
                        .border_1()
                        .border_color(rgba(0xf59e0b44))
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(0xfcd34d))
                                .child(tr(lang, "shorts.stale_notice")),
                        )
                        .child(
                            div()
                                .id("shorts-retry-banner-btn")
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(rgb(BG_BUTTON))
                                .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.load_shorts_feed(cx);
                                }))
                                .child(tr(lang, "common.try_again")),
                        ),
                )
            })
            .child(if cards.is_empty() {
                if self.shorts_loading {
                    div()
                        .py_6()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child(tr(lang, "shorts.loading"))
                        .into_any_element()
                } else if self.shorts_error.is_some() {
                    div()
                        .py_6()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(tr(lang, "shorts.error")),
                        )
                        .child(
                            div()
                                .id("shorts-retry-btn")
                                .px_3()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(BG_BUTTON))
                                .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.load_shorts_feed(cx);
                                }))
                                .child(tr(lang, "common.try_again")),
                        )
                        .into_any_element()
                } else {
                    div()
                        .py_6()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child(tr(lang, "shorts.empty"))
                        .into_any_element()
                }
            } else {
                self.virtual_grid(
                    cards,
                    "shorts-grid-card",
                    ActiveQueue::ShortsFeed,
                    card_width,
                    cols,
                    GAP,
                    cx,
                )
            })
            .into_any_element()
    }

    /// What the Shorts player steps through: a playlist in its own order with videos of
    /// every shape, any other queue without its long videos.
    pub(crate) fn shorts_stage_videos(&self) -> impl Iterator<Item = &VideoItem> {
        let whole_list = matches!(self.active_queue, ActiveQueue::Playlist { .. });
        self.active_queue_videos()
            .filter(move |v| whole_list || is_short_video(v))
    }

    pub(crate) fn short_adjacent_video(
        &mut self,
        offset: isize,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let queue_videos: Vec<_> = self.shorts_stage_videos().collect();
        if queue_videos.is_empty() {
            return;
        }
        let len = queue_videos.len() as isize;
        let direction = offset.signum();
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
        self.shorts_direction = direction;
        if let Some(win) = window {
            self.open_video(next_video, queue, win, cx);
        } else {
            self.open_video_internal(next_video, queue, cx);
        }
    }

    pub(crate) fn short_queue_position(&self) -> Option<(usize, usize)> {
        let current = self.selected_video.as_ref()?;
        let mut shorts = self.shorts_stage_videos();
        let position = shorts.position(|v| v.id == current.id)? + 1;
        Some((position, position + shorts.count()))
    }

    pub(crate) fn render_shorts_stage(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let viewport = window.viewport_size();
        let sidebar_width = if self.show_info_sidebar {
            self.right_panel_width(window)
        } else {
            0.0
        };
        // Shorts keep the top bar visible and have no transport bar: the frame starts just
        // below the top bar and runs down to a small bottom margin. Leave room for the
        // prev/next column on the right.
        const TOP_INSET: f32 = 38.0 + 6.0;
        const BOTTOM_INSET: f32 = 8.0;
        let available_h = (viewport.height.as_f32() - TOP_INSET - BOTTOM_INSET).max(220.0);
        let available_w = (viewport.width.as_f32() - sidebar_width - 120.0).max(180.0);
        // Size the frame to the real video shape (decoded size once known, else event
        // metadata) so non-9:16 Shorts get no black bars inside the frame.
        let aspect = if self.playback.video_width > 0 && self.playback.video_height > 0 {
            self.playback.video_width as f32 / self.playback.video_height as f32
        } else {
            self.selected_video
                .as_ref()
                .map(video_aspect_ratio)
                .unwrap_or(9.0 / 16.0)
        }
        .clamp(0.4, 16.0 / 9.0);
        let mut frame_h = available_h;
        let mut frame_w = frame_h * aspect;
        if frame_w > available_w {
            frame_w = available_w;
            frame_h = frame_w / aspect;
        }
        let (position_text, can_prev, can_next) = match self.short_queue_position() {
            Some((pos, total)) => {
                let pos_text = pos.to_string();
                let total_text = total.to_string();
                (
                    tf(lang, "shorts.position", &[&pos_text, &total_text]),
                    pos > 1,
                    pos < total,
                )
            }
            None => (tf(lang, "shorts.position", &["1", "1"]), false, false),
        };

        div()
            .relative()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .flex()
            .items_start()
            .justify_center()
            .pt(px(TOP_INSET))
            .overflow_hidden()
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                let delta_y = event.delta.pixel_delta(px(20.0)).y.as_f32();
                if delta_y.abs() < 1.0
                    || this.last_shorts_wheel.elapsed() < Duration::from_millis(380)
                {
                    return;
                }
                cx.stop_propagation();
                this.last_shorts_wheel = Instant::now();
                this.short_adjacent_video(if delta_y < 0.0 { 1 } else { -1 }, Some(window), cx);
            }))
            .child(
                div()
                    .relative()
                    .w(px(frame_w))
                    .h(px(frame_h))
                    .flex()
                    .rounded_xl()
                    .overflow_hidden()
                    .when(!self.has_video_frame, |el| el.bg(rgb(SHORTS_FRAME_BG)))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(self.render_video_canvas_with_poster(Some((frame_w, frame_h)), cx))
                    .child(self.render_shorts_progress(cx)),
            )
            .child(
                div()
                    .absolute()
                    .right(px(22.0))
                    .top(px(0.0))
                    .bottom(px(0.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .when_some(self.render_player_quick_actions(true, cx), |el, a| {
                        el.child(a)
                    })
                    .child(
                        div()
                            .id("short-prev-btn")
                            .size(px(38.0))
                            .rounded_full()
                            .bg(if can_prev {
                                rgb(BG_BUTTON)
                            } else {
                                rgb(0x14141a)
                            })
                            .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_sm()
                            .text_color(if can_prev {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.short_adjacent_video(-1, Some(window), cx);
                            }))
                            .child(icons::icon(icons::Icon::ArrowUp, 16.0)),
                    )
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .rounded_full()
                            .bg(rgba(0x0c0c10aa))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(position_text),
                    )
                    .child(
                        div()
                            .id("short-next-btn")
                            .size(px(38.0))
                            .rounded_full()
                            .bg(if can_next {
                                rgb(BG_BUTTON)
                            } else {
                                rgb(0x14141a)
                            })
                            .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_sm()
                            .text_color(if can_next {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.short_adjacent_video(1, Some(window), cx);
                            }))
                            .child(icons::icon(icons::Icon::ArrowDown, 16.0)),
                    ),
            )
            .into_any_element()
    }

    /// Thin timeline along the bottom edge of the Short; click anywhere on it to seek.
    fn render_shorts_progress(&self, cx: &mut Context<Self>) -> AnyElement {
        let duration = self.playback.duration;
        let fraction = if duration > 0.0 {
            (self.playback.position / duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let progress_bounds = self.progress_bounds.clone();
        div()
            .id("shorts-progress-bar")
            .absolute()
            .left(px(0.0))
            .right(px(0.0))
            .bottom(px(0.0))
            // Taller hit area than the visible 3px line, so it is easy to click.
            .h(px(12.0))
            .flex()
            .items_end()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    // Keep the click from also toggling pause on the video underneath.
                    cx.stop_propagation();
                    let Some(bounds) = this.progress_bounds.get() else {
                        return;
                    };
                    let width = bounds.size.width.as_f32();
                    let duration = this.playback.duration;
                    if width > 0.0 && duration > 0.0 {
                        let rel_x = (event.position.x - bounds.left()).as_f32();
                        let target = (rel_x / width).clamp(0.0, 1.0) as f64 * duration;
                        this.player.seek_absolute(target);
                        this.playback.position = target;
                        this.note_user_activity();
                        cx.notify();
                    }
                }),
            )
            .child(
                canvas(
                    move |bounds, _, _| progress_bounds.set(Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(3.0))
                    .bg(rgba(0xffffff33))
                    .child(
                        div()
                            .absolute()
                            .left(px(0.0))
                            .top(px(0.0))
                            .h_full()
                            .w(relative(fraction))
                            .bg(rgb(accent::fill())),
                    ),
            )
            .into_any_element()
    }
}
