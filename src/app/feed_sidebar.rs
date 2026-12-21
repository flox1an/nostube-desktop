use crate::*;

impl NosTubeApp {
    pub(crate) fn render_left_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        match self.sidebar_mode {
            SidebarMode::Feed => self.render_feed_sidebar(cx),
            SidebarMode::AuthorOverview => self.render_author_overview_sidebar(cx),
            SidebarMode::PlaylistQueue => self.render_playlist_queue_sidebar(cx),
        }
    }

    fn render_feed_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let is_feed_mode = matches!(self.browse_mode, BrowseMode::Feed);
        let heading = match &self.browse_mode {
            BrowseMode::Feed => tr(lang, "feed.title").to_string(),
            BrowseMode::Search(_) => tr(lang, "search.title").to_string(),
            BrowseMode::Tag(tag) => format!("#{tag}"),
        };
        let video_count = self.videos.len().to_string();
        let count_text = if self.feed_loading {
            tr(lang, "common.loading").to_string()
        } else if self.feed_error.is_some() && self.videos.is_empty() {
            tr(lang, "common.error").to_string()
        } else if is_feed_mode {
            tf(lang, "common.videos_count", &[&video_count])
        } else {
            tf(lang, "feed.count_results", &[&video_count])
        };

        let current_id = self.selected_video.as_ref().map(|v| v.id.as_str());
        let mut rows = Vec::with_capacity(self.videos.len());
        for (idx, video) in self.videos.iter().enumerate() {
            let is_current = current_id == Some(video.id.as_str());
            rows.push(self.render_compact_video_row(
                "feed-row",
                idx,
                video,
                is_current,
                ActiveQueue::GlobalFeed,
                true,
                None,
                cx,
            ));
        }

        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(310.0))
            .h_full()
            .bg(rgb(BG_SIDEBAR))
            .border_r_1()
            .border_color(rgb(BORDER_SUBTLE))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(heading),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .flex_shrink_0()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(count_text),
                            )
                            .child(
                                div()
                                    .id("sidebar-browse-btn")
                                    .px_1()
                                    .py_0p5()
                                    .rounded_sm()
                                    .hover(|s| s.bg(rgba(0xffffff14)))
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_browse_grid(window, cx);
                                    }))
                                    .child(icons::icon(icons::Icon::LayoutGrid, 14.0)),
                            )
                            .child(
                                div()
                                    .id("sidebar-refresh-btn")
                                    .px_1()
                                    .py_0p5()
                                    .rounded_sm()
                                    .hover(|s| s.bg(rgba(0xffffff14)))
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(if self.feed_loading {
                                        rgb(ACCENT_VIOLET_TEXT)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.reload_current_list(cx);
                                    }))
                                    .child(if self.feed_loading {
                                        div().child("…").into_any_element()
                                    } else {
                                        icons::icon(icons::Icon::RefreshCw, 13.0).into_any_element()
                                    }),
                            ),
                    ),
            )
            .child({
                let active_filters = self.active_search_filter_count();
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .px_2()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.render_search_box("sidebar-search", cx)),
                    )
                    .when(!is_feed_mode, |el| {
                        el.child(
                            div()
                                .id("sidebar-filter-btn")
                                .flex_shrink_0()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(if self.search_filters_open || active_filters > 0 {
                                    rgba(0x8b5cf624)
                                } else {
                                    rgb(BG_BUTTON)
                                })
                                .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                .border_1()
                                .border_color(if self.search_filters_open || active_filters > 0 {
                                    rgb(BORDER_VIOLET)
                                } else {
                                    rgb(BORDER_SUBTLE)
                                })
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if self.search_filters_open || active_filters > 0 {
                                    rgb(ACCENT_VIOLET_TEXT)
                                } else {
                                    rgb(TEXT_SECONDARY)
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.search_filters_open = !this.search_filters_open;
                                    cx.notify();
                                }))
                                .child(if active_filters > 0 {
                                    let count = active_filters.to_string();
                                    tf(lang, "filters.button_count", &[&count])
                                } else {
                                    tr(lang, "filters.button").to_string()
                                }),
                        )
                    })
            })
            .when(!is_feed_mode && self.search_filters_open, |el| {
                el.child(self.render_search_filters(cx))
            })
            .when(!is_feed_mode && !self.search_filters_open, |el| {
                el.when_some(
                    self.render_active_filter_chips("sidebar-chip", cx),
                    |el, strip| el.child(strip),
                )
            })
            .child(
                div()
                    .id("feed-sidebar-scroll")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.feed_scroll_handle)
                    .on_scroll(cx.listener(|this, _, _, cx| {
                        let max_y = this.feed_scroll_handle.max_offset().y;
                        let offset_y = this.feed_scroll_handle.offset().y;
                        if max_y > px(0.0) && (-offset_y) + px(220.0) >= max_y {
                            this.load_more_videos(cx);
                        }
                    }))
                    .child(if rows.is_empty() {
                        let empty_text = if self.feed_loading {
                            match &self.browse_mode {
                                BrowseMode::Feed => tr(lang, "feed.fetching").to_string(),
                                BrowseMode::Search(_) => tr(lang, "search.searching").to_string(),
                                BrowseMode::Tag(tag) => {
                                    tf(lang, "search.loading_tag", &[tag.as_str()])
                                }
                            }
                        } else if let Some(err) = &self.feed_error {
                            let detail = truncate_chars(err, 90);
                            tf(lang, "feed.load_failed_detail", &[&detail])
                        } else {
                            match &self.browse_mode {
                                BrowseMode::Feed => tr(lang, "feed.empty").to_string(),
                                BrowseMode::Search(query) => {
                                    let query = truncate_chars(query, 40);
                                    tf(lang, "search.no_results", &[&query])
                                }
                                BrowseMode::Tag(tag) => {
                                    tf(lang, "search.no_tag_results", &[tag.as_str()])
                                }
                            }
                        };
                        div()
                            .p_4()
                            .flex()
                            .flex_col()
                            .items_start()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child(empty_text),
                            )
                            .when(
                                !self.feed_loading
                                    && self.feed_error.is_none()
                                    && self.active_search_filter_count() > 0,
                                |el| {
                                    el.child(
                                        div()
                                            .id("sidebar-empty-reset-filters")
                                            .px_2()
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
                                                this.update_search_options(
                                                    |o| *o = SearchOptions::default(),
                                                    cx,
                                                );
                                            }))
                                            .child(tr(lang, "filters.reset")),
                                    )
                                },
                            )
                            .into_any_element()
                    } else {
                        let footer = self.render_feed_pagination_footer("sidebar-load-more", cx);
                        div()
                            .flex()
                            .flex_col()
                            .py_1()
                            .children(rows)
                            .when_some(footer, |el, f| el.child(f))
                            .into_any_element()
                    }),
            )
            .into_any_element()
    }

    fn render_playlist_queue_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let playlist_title = self
            .active_playlist
            .as_ref()
            .map(|p| p.title.clone())
            .unwrap_or_else(|| tr(lang, "playlist.title").to_string());
        let current_id = self.selected_video.as_ref().map(|v| v.id.as_str());
        let can_play_all = !self.playlist_videos.is_empty();

        let playlist_queue = ActiveQueue::Playlist {
            title: playlist_title.clone(),
            videos: self.playlist_videos.clone(),
        };

        let mut track_rows = Vec::with_capacity(self.playlist_videos.len());
        for (idx, v) in self.playlist_videos.iter().enumerate() {
            let is_current = current_id == Some(v.id.as_str());
            track_rows.push(self.render_compact_video_row(
                "pl-track",
                idx,
                v,
                is_current,
                playlist_queue.clone(),
                false,
                Some(format!("{}.", idx + 1)),
                cx,
            ));
        }

        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(310.0))
            .h_full()
            .bg(rgb(BG_SIDEBAR))
            .border_r_1()
            .border_color(rgb(BORDER_SUBTLE))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(
                        div()
                            .id("pl-back-profile")
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_SECONDARY))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar_mode = SidebarMode::AuthorOverview;
                                cx.notify();
                            }))
                            .child(tr(lang, "playlist.back_to_profile")),
                    )
                    .child(
                        div()
                            .id("pl-play-all")
                            .px_3()
                            .py_1()
                            .rounded_full()
                            .bg(if can_play_all {
                                rgb(ACCENT_VIOLET)
                            } else {
                                rgb(BG_BUTTON)
                            })
                            .hover(|s| {
                                if can_play_all {
                                    s.bg(rgb(ACCENT_VIOLET_HOVER))
                                } else {
                                    s
                                }
                            })
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if can_play_all {
                                rgb(0xffffff)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(first) = this.playlist_videos.first().cloned() {
                                    let title = this
                                        .active_playlist
                                        .as_ref()
                                        .map(|p| p.title.clone())
                                        .unwrap_or_else(|| {
                                            tr(this.settings.language, "playlist.title").to_string()
                                        });
                                    let queue = ActiveQueue::Playlist {
                                        title,
                                        videos: this.playlist_videos.clone(),
                                    };
                                    this.open_video(first, queue, window, cx);
                                }
                            }))
                            .child(tr(lang, "playlist.play_all")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_3()
                    .py_3()
                    .border_b_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .line_clamp(2)
                            .child(playlist_title),
                    )
                    .child(
                        div().flex().flex_row().items_center().child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_full()
                                .bg(rgba(0x8b5cf624))
                                .text_xs()
                                .text_color(rgb(ACCENT_VIOLET_TEXT))
                                .child(if self.playlist_loading {
                                    tr(lang, "playlist.loading_tracks").to_string()
                                } else {
                                    let count = self.playlist_videos.len().to_string();
                                    tf(lang, "playlist.count_auto_play", &[&count])
                                }),
                        ),
                    ),
            )
            .child(
                div()
                    .id("playlist-queue-scroll")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.playlist_scroll_handle)
                    .child(if self.playlist_loading {
                        div()
                            .p_4()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(tr(lang, "playlist.loading"))
                            .into_any_element()
                    } else if let Some(err) = &self.playlist_error {
                        let detail = truncate_chars(err, 120);
                        div()
                            .p_4()
                            .text_xs()
                            .text_color(rgb(TEXT_ERROR))
                            .child(tf(lang, "common.error_detail", &[&detail]))
                            .into_any_element()
                    } else if track_rows.is_empty() {
                        div()
                            .p_4()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(tr(lang, "playlist.empty"))
                            .into_any_element()
                    } else {
                        div()
                            .flex()
                            .flex_col()
                            .py_1()
                            .children(track_rows)
                            .into_any_element()
                    }),
            )
            .into_any_element()
    }
}
