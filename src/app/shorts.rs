use crate::*;

impl NosTubeApp {
    pub(crate) fn open_shorts_view(&mut self, cx: &mut Context<Self>) {
        self.main_view_mode = MainViewMode::ShortsGrid;
        self.community.active_input = community_ui::ActiveCommunityInput::None;
        self.load_shorts_feed(cx);
        cx.notify();
    }

    pub(crate) fn load_shorts_feed(&mut self, cx: &mut Context<Self>) {
        self.shorts_loading = true;
        self.shorts_error = None;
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
            let _ = cache_tx.send(page.videos);
        });
        cx.spawn(async move |this, cx| {
            let Ok(videos) = cache_rx.await else {
                return;
            };
            if videos.is_empty() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let filtered: Vec<VideoItem> = videos
                    .into_iter()
                    .filter(|v| this.is_video_allowed_by_moderation(v))
                    .collect();
                this.enqueue_video_thumbnails(&filtered);
                this.shorts_videos = filtered;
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
                            .filter(|v| this.is_video_allowed_by_moderation(v))
                            .collect();
                        this.enqueue_video_thumbnails(&filtered);
                        this.shorts_videos = filtered;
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

    pub(crate) fn render_shorts_grid(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let current_id = self.selected_video.as_ref().map(|v| v.id.as_str());
        let shorts = &self.shorts_videos;
        let available_w = (window.viewport_size().width.as_f32() - 64.0).max(220.0);
        let cols = (available_w / 200.0).floor().max(2.0) as usize;
        let card_width = ((available_w - (cols.saturating_sub(1) as f32 * 14.0)) / cols as f32)
            .clamp(160.0, 240.0);

        let cards: Vec<AnyElement> = shorts
            .iter()
            .enumerate()
            .map(|(idx, video)| {
                let is_current = current_id == Some(video.id.as_str());
                self.render_grid_card(
                    "shorts-grid-card",
                    idx,
                    video,
                    is_current,
                    ActiveQueue::ShortsFeed,
                    true,
                    card_width,
                    cx,
                )
            })
            .collect();

        div()
            .id("shorts-grid-scroll")
            .flex_1()
            .w_full()
            .h_full()
            .overflow_y_scroll()
            .bg(rgb(BG_SIDEBAR))
            .p_5()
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
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(14.0))
                    .children(cards)
                    .into_any_element()
            })
            .into_any_element()
    }

    pub(crate) fn render_shorts_stage(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let viewport = window.viewport_size();
        let sidebar_width = if self.show_info_sidebar { 310.0 } else { 0.0 };
        let chrome_inset = (38.0 + 72.0 + 32.0) * self.chrome_opacity;
        let available_h = (viewport.height.as_f32() - chrome_inset).max(220.0);
        let available_w =
            (viewport.width.as_f32() - sidebar_width - 120.0 * self.chrome_opacity).max(180.0);
        let mut frame_h = available_h;
        let mut frame_w = frame_h * 9.0 / 16.0;
        if frame_w > available_w {
            frame_w = available_w;
            frame_h = frame_w * 16.0 / 9.0;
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
            .items_center()
            .justify_center()
            .overflow_hidden()
            .bg(rgb(BG_CANVAS))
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
                    .bg(rgb(0x07070b))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(self.render_video_canvas_with_poster(Some((frame_w, frame_h)), cx)),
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
                    .when(!self.is_fullscreen || self.chrome_visible, |el| {
                        el.when_some(self.render_player_quick_actions(true, cx), |el, a| {
                            el.child(a)
                        })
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
}
