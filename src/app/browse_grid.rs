use crate::*;

impl NosTubeApp {
    pub(crate) fn render_browse_grid(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let is_feed_mode = matches!(self.browse_mode, BrowseMode::Feed);
        let heading = match &self.browse_mode {
            BrowseMode::Feed => tr(lang, "feed.title").to_string(),
            BrowseMode::Search(query) => {
                let query = truncate_chars(query, 60);
                tf(lang, "search.heading_query", &[&query])
            }
            BrowseMode::Tag(tag) => tf(lang, "search.heading_tag", &[tag.as_str()]),
        };
        let video_count = self.videos.len().to_string();
        let status_text = if self.local.showing_cache && !self.videos.is_empty() {
            tr(lang, "relay.cached").to_string()
        } else if self.feed_loading {
            tr(lang, "common.loading").to_string()
        } else if self.feed_error.is_some() && self.videos.is_empty() {
            tr(lang, "common.error").to_string()
        } else if is_feed_mode {
            tf(lang, "common.videos_count", &[&video_count])
        } else {
            tf(lang, "feed.count_results", &[&video_count])
        };

        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .flex_shrink_0()
            .w_full()
            .px_4()
            .py_2()
            .bg(rgb(BG_CHROME))
            .border_b_1()
            .border_color(rgb(BORDER_SUBTLE))
            .child(
                div()
                    .w(px(340.0))
                    .flex_shrink_0()
                    .child(self.render_search_box("grid-search", cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(TEXT_SECONDARY))
                    .truncate()
                    .child(heading),
            )
            .when(!is_feed_mode, |el| {
                let active_filters = self.active_search_filter_count();
                let filter_active = self.search_filters_open || active_filters > 0;
                el.child(
                    div()
                        .id("grid-filter-toggle")
                        .flex_shrink_0()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(if filter_active {
                            rgba(0x8b5cf624)
                        } else {
                            rgb(BG_BUTTON)
                        })
                        .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                        .border_1()
                        .border_color(if filter_active {
                            rgb(BORDER_VIOLET)
                        } else {
                            rgb(BORDER_SUBTLE)
                        })
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if filter_active {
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
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(status_text),
            );

        let home_sections: Option<AnyElement> = if is_feed_mode {
            let signed_in = self.session_state.scope.pubkey().is_some();
            let sub_items: Vec<VideoItem> = if signed_in {
                self.community
                    .subscriptions
                    .items
                    .iter()
                    .take(4)
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            };
            let live_items = self
                .community
                .live_discovery
                .groups(
                    community_ui::now_unix_secs(),
                    &self.community.moderation_policy,
                    &self.community.mutes,
                )
                .live_now;
            let live_preview: Vec<_> = live_items.into_iter().take(4).collect();
            let has_history = !self.history.continue_watching(1).is_empty();
            if !has_history && sub_items.is_empty() && live_preview.is_empty() {
                None
            } else {
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .pb_3()
                        .when(has_history, |el| {
                            el.child(
                                div().flex().flex_row().justify_end().child(
                                    div()
                                        .id("home-history-see-all")
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(rgb(ACCENT_VIOLET_TEXT))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.push_nav_snapshot();
                                            this.open_history_view(cx);
                                        }))
                                        .child(tr(lang, "home.see_all")),
                                ),
                            )
                        })
                        .when(!sub_items.is_empty(), |el| {
                            let cards: Vec<AnyElement> = sub_items
                                .iter()
                                .enumerate()
                                .map(|(idx, v)| {
                                    self.render_grid_card(
                                        "home-sub-card",
                                        idx,
                                        v,
                                        false,
                                        ActiveQueue::GlobalFeed,
                                        false,
                                        260.0,
                                        cx,
                                    )
                                })
                                .collect();
                            el.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child(tr(lang, "home.from_subs")),
                                            )
                                            .child(
                                                div()
                                                    .id("home-subs-see-all")
                                                    .cursor_pointer()
                                                    .text_xs()
                                                    .text_color(rgb(ACCENT_VIOLET_TEXT))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.push_nav_snapshot();
                                                        this.open_subscriptions_view(cx);
                                                    }))
                                                    .child(tr(lang, "home.see_all")),
                                            ),
                                    )
                                    .child(div().flex().flex_wrap().gap_3().children(cards)),
                            )
                        })
                        .when(!live_preview.is_empty(), |el| {
                            let cards: Vec<AnyElement> = live_preview
                                .iter()
                                .enumerate()
                                .map(|(idx, stream)| {
                                    let s_click = stream.clone();
                                    let title = if stream.title.trim().is_empty() {
                                        tr(lang, "live.untitled").to_string()
                                    } else {
                                        truncate_chars(&stream.title, 40)
                                    };
                                    div()
                                        .id(("home-live-card", idx))
                                        .w(px(260.0))
                                        .p_3()
                                        .rounded_md()
                                        .bg(rgb(BG_ELEVATED))
                                        .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                        .border_1()
                                        .border_color(rgb(BORDER_SUBTLE))
                                        .cursor_pointer()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_live_stream(s_click.clone(), cx);
                                        }))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .rounded_sm()
                                                        .bg(rgba(0xef444444))
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rgb(0xfca5a5))
                                                        .child(tr(lang, "live.badge")),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_sm()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .child(title),
                                                ),
                                        )
                                        .child(self.profile_identity(
                                            &stream.host_pubkey,
                                            None,
                                            24.,
                                        ))
                                        .into_any_element()
                                })
                                .collect();
                            el.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child(tr(lang, "home.live_now")),
                                            )
                                            .child(
                                                div()
                                                    .id("home-live-see-all")
                                                    .cursor_pointer()
                                                    .text_xs()
                                                    .text_color(rgb(ACCENT_VIOLET_TEXT))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.push_nav_snapshot();
                                                        this.open_live_view(cx);
                                                    }))
                                                    .child(tr(lang, "home.see_all")),
                                            ),
                                    )
                                    .child(div().flex().flex_wrap().gap_3().children(cards)),
                            )
                        })
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(tr(lang, "home.discover")),
                        )
                        .into_any_element(),
                )
            }
        } else {
            None
        };

        let filter_panel = if !is_feed_mode && self.search_filters_open {
            Some(self.render_search_filters(cx))
        } else {
            None
        };

        let body: AnyElement = if self.feed_loading && self.videos.is_empty() {
            let message = match &self.browse_mode {
                BrowseMode::Feed => tr(lang, "feed.fetching"),
                BrowseMode::Search(_) => tr(lang, "search.searching"),
                BrowseMode::Tag(_) => tr(lang, "search.loading_tagged"),
            };
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .bg(rgb(BG_CANVAS))
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(message),
                )
                .into_any_element()
        } else if let Some(err) = &self.feed_error
            && self.videos.is_empty()
        {
            let title = match &self.browse_mode {
                BrowseMode::Feed => tr(lang, "error.feed_load"),
                BrowseMode::Search(_) => tr(lang, "error.search_load"),
                BrowseMode::Tag(_) => tr(lang, "error.tag_load"),
            };
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .p_6()
                .bg(rgb(BG_CANVAS))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_ERROR))
                        .child(title),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(err.clone()),
                )
                .child(
                    div()
                        .id("grid-retry-btn")
                        .px_4()
                        .py_2()
                        .rounded_md()
                        .bg(rgb(ACCENT_VIOLET))
                        .hover(|s| s.bg(rgb(ACCENT_VIOLET_HOVER)))
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xffffff))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.reload_current_list(cx);
                        }))
                        .child(tr(lang, "common.try_again")),
                )
                .into_any_element()
        } else if self.videos.is_empty() {
            let message = match &self.browse_mode {
                BrowseMode::Feed => tr(lang, "feed.empty").to_string(),
                BrowseMode::Search(query) => {
                    let query = truncate_chars(query, 60);
                    tf(lang, "search.no_results", &[&query])
                }
                BrowseMode::Tag(tag) => tf(lang, "search.no_tag_results", &[tag.as_str()]),
            };
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .bg(rgb(BG_CANVAS))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(message),
                )
                .into_any_element()
        } else {
            let available = (window.viewport_size().width.as_f32() - 40.0).max(240.0);
            let (video_width, _) = grid_card_width(available, 250.0, 16.0, 6);
            let (short_width, _) = grid_card_width(available, 170.0, 16.0, 8);
            let current_id = self.selected_video.as_ref().map(|v| v.id.as_str());
            let mut video_cards = Vec::new();
            let mut short_cards = Vec::new();
            for (idx, video) in self.videos.iter().enumerate() {
                let is_current = current_id == Some(video.id.as_str());
                if is_short_video(video) {
                    short_cards.push(self.render_grid_card(
                        "grid-short",
                        idx,
                        video,
                        is_current,
                        ActiveQueue::GlobalFeed,
                        true,
                        short_width,
                        cx,
                    ));
                } else {
                    video_cards.push(self.render_grid_card(
                        "grid-video",
                        idx,
                        video,
                        is_current,
                        ActiveQueue::GlobalFeed,
                        true,
                        video_width,
                        cx,
                    ));
                }
            }
            let both_sections = !video_cards.is_empty() && !short_cards.is_empty();
            let shelf = if is_feed_mode {
                self.render_continue_watching(available, cx)
            } else {
                None
            };
            let footer = self.render_feed_pagination_footer("grid-load-more", cx);
            let section_header = |label: &str, count: usize| {
                let count = count.to_string();
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_MUTED))
                    .child(tf(lang, "common.section_count", &[label, &count]))
            };

            div()
                .id("browse-grid-scroll")
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .overflow_y_scroll()
                .track_scroll(&self.grid_scroll_handle)
                .on_scroll(cx.listener(|this, _, _, cx| {
                    let max_y = this.grid_scroll_handle.max_offset().y;
                    let offset_y = this.grid_scroll_handle.offset().y;
                    if max_y > px(0.0) && (-offset_y) + px(220.0) >= max_y {
                        this.load_more_videos(cx);
                    }
                }))
                .bg(rgb(BG_CANVAS))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .p_5()
                        .gap_6()
                        .when_some(shelf, |el, shelf| el.child(shelf))
                        .when(!video_cards.is_empty(), |el| {
                            el.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_3()
                                    .w_full()
                                    .when(both_sections, |el| {
                                        el.child(section_header(
                                            tr(lang, "grid.section.videos"),
                                            video_cards.len(),
                                        ))
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap_4()
                                            .w_full()
                                            .children(video_cards),
                                    ),
                            )
                        })
                        .when(!short_cards.is_empty(), |el| {
                            el.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_3()
                                    .w_full()
                                    .when(both_sections, |el| {
                                        el.child(section_header(
                                            tr(lang, "grid.section.shorts"),
                                            short_cards.len(),
                                        ))
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap_4()
                                            .w_full()
                                            .children(short_cards),
                                    ),
                            )
                        })
                        .when_some(footer, |el, f| el.child(f)),
                )
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .child(header)
            .when_some(filter_panel, |el, panel| el.child(panel))
            .when_some(home_sections, |el, sections| {
                el.child(div().px_5().pt_3().child(sections))
            })
            .child(body)
            .into_any_element()
    }
}
