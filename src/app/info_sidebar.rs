use crate::*;
use gpui::{HighlightStyle, InteractiveText, StyledText};

impl NosTubeApp {
    pub(crate) fn render_info_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let is_live = self.is_live_mode();
        if is_live && self.right_sidebar_tab == RightSidebarTab::Chat {
            return div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .w(px(310.0))
                .h_full()
                .bg(rgb(BG_SIDEBAR))
                .border_l_1()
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
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(tr(lang, "live.chat_title")),
                        )
                        .child(
                            div()
                                .id("close-info-btn")
                                .px_1()
                                .rounded_sm()
                                .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_info_sidebar = false;
                                    cx.notify();
                                }))
                                .child(icons::icon(icons::Icon::X, 14.0)),
                        ),
                )
                .child(self.render_live_chat_panel(cx))
                .into_any_element();
        }
        let content: AnyElement = if is_live
            && let Some(stream) = &self.community.active_live_stream
        {
            self.render_live_info_content(stream)
        } else if let Some(video) = &self.selected_video {
            let state = &self.playback;
            let resolution = if state.video_width > 0 && state.video_height > 0 {
                format!("{}×{}", state.video_width, state.video_height)
            } else {
                "—".to_string()
            };
            let format_label = video_format_label(video, state, lang);
            let duration_label = if state.duration > 0.0 {
                format_time(state.duration)
            } else if video.duration_secs > 0 {
                nostr_feed::format_duration(video.duration_secs)
            } else {
                "—".to_string()
            };
            let description = truncate_chars(&video.description, 2000);
            let meta_suffix = video_warning_text(video)
                .or_else(|| self.video_nsfw_warning(video))
                .map(|warning| tf(lang, "info.warning_suffix", &[&warning]))
                .unwrap_or_default();

            let mut related_rows = Vec::new();
            if self.related_for_video_id.as_deref() == Some(video.id.as_str()) {
                let queue = ActiveQueue::Related {
                    videos: self.related_videos.clone(),
                };
                for (idx, related) in self
                    .related_videos
                    .iter()
                    .filter(|v| !self.is_muted_video(v))
                    .enumerate()
                {
                    let is_current = self
                        .selected_video
                        .as_ref()
                        .is_some_and(|current| current.id == related.id);
                    related_rows.push(self.render_compact_video_row(
                        "related-row",
                        idx,
                        related,
                        is_current,
                        queue.clone(),
                        true,
                        None,
                        cx,
                    ));
                }
            }

            let has_related_rows = !related_rows.is_empty();
            let mut tag_chips = Vec::with_capacity(video.tags.len());
            for (idx, tag) in video.tags.iter().enumerate() {
                let display = truncate_chars(tag.trim().trim_start_matches('#'), 24);
                if display.is_empty() {
                    continue;
                }
                let tag_for_click = tag.trim().trim_start_matches('#').to_string();
                tag_chips.push(
                    div()
                        .id(("video-tag", idx))
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(rgba(0x8b5cf61f))
                        .hover(|s| s.bg(rgba(0x8b5cf636)))
                        .border_1()
                        .border_color(rgb(BORDER_VIOLET))
                        .cursor_pointer()
                        .text_xs()
                        .text_color(rgb(ACCENT_VIOLET_TEXT))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open_tag(tag_for_click.clone(), cx);
                        }))
                        .child(format!("#{display}"))
                        .into_any_element(),
                );
            }

            let can_open_creator = is_real_author_pubkey(&video.pubkey);
            let creator_pubkey = video.pubkey.clone();

            let mut mirror_rows = Vec::with_capacity(video.video_urls.len());
            for (idx, url) in video.video_urls.iter().enumerate() {
                let is_active = state.current_url.as_deref() == Some(url.as_str())
                    || state.current_url.as_deref().is_some_and(|cur| {
                        self.video_proxy
                            .as_ref()
                            .and_then(|p| p.original_urls_for(cur))
                            .is_some_and(|urls| {
                                urls.first().map(String::as_str) == Some(url.as_str())
                            })
                    })
                    || (state.current_url.is_none() && idx == 0);
                let (display, tag) = stream_row_label(video, url, lang);
                let url_for_click = url.clone();

                mirror_rows.push(
                    div()
                        .id(("mirror-url", idx))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px_2()
                        .py_2()
                        .rounded_md()
                        .bg(if is_active {
                            rgba(0x8b5cf622)
                        } else {
                            rgb(BG_CARD)
                        })
                        .hover(|s| {
                            if is_active {
                                s.bg(rgba(0x8b5cf630))
                            } else {
                                s.bg(rgb(BG_CARD_HOVER))
                            }
                        })
                        .border_1()
                        .border_color(if is_active {
                            rgb(ACCENT_VIOLET)
                        } else {
                            rgb(BORDER_SUBTLE)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let target_url = if this.settings.cache_videos {
                                let cache = media_cache::MediaCache::global();
                                if let Some(cached_path) =
                                    cache.find_cached_video(std::slice::from_ref(&url_for_click))
                                {
                                    cached_path.to_string_lossy().into_owned()
                                } else {
                                    this.video_proxy
                                        .as_ref()
                                        .and_then(|p| p.proxy_url_for(vec![url_for_click.clone()]))
                                        .unwrap_or_else(|| url_for_click.clone())
                                }
                            } else {
                                url_for_click.clone()
                            };
                            this.player.select_url(target_url.clone());
                            this.playback.current_url = Some(target_url);
                            this.playback.buffering = true;
                            this.playback.status_text =
                                tr(this.settings.language, "player.switching_stream").to_string();
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(if is_active {
                                    rgb(0xffffff)
                                } else {
                                    rgb(TEXT_SECONDARY)
                                })
                                .truncate()
                                .child(display),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .px_1()
                                .rounded_sm()
                                .bg(if is_active {
                                    rgba(0x8b5cf644)
                                } else {
                                    rgba(0xffffff10)
                                })
                                .text_xs()
                                .text_color(if is_active {
                                    rgb(ACCENT_VIOLET_TEXT)
                                } else {
                                    rgb(TEXT_MUTED)
                                })
                                .child(tag),
                        )
                        .into_any_element(),
                );
            }

            div()
                .flex()
                .flex_col()
                .gap_4()
                .p_3()
                // Clickable Creator Card
                .when(can_open_creator, |el| {
                    let pubkey_click = creator_pubkey.clone();
                    el.child(
                        div()
                            .id("info-creator-card")
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .p_2()
                            .rounded_lg()
                            .bg(rgb(BG_CARD))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_author(pubkey_click.clone(), vec![], false, cx);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .flex_1()
                                    .min_w_0()
                                    .child(self.profile_identity(
                                        &video.pubkey,
                                        video.author_name.as_deref(),
                                        36.,
                                    )),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgba(0x8b5cf624))
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(ACCENT_VIOLET_TEXT))
                                    .child(tr(lang, "info.profile_link")),
                            ),
                    )
                })
                // Title / kind / duration
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(video.title.clone()),
                        )
                        .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child({
                            let kind_label = video_kind_label(video.kind, lang);
                            let kind_short = video.kind.to_string();
                            tf(
                                lang,
                                "info.meta",
                                &[kind_label, &kind_short, &duration_label, &meta_suffix],
                            )
                        })),
                )
                .child(self.render_info_pinned_actions(video, cx))
                // Tab bar: Info · Kommentare (N) · Empfehlungen
                .child({
                    let active_tab = match self.right_sidebar_tab {
                        RightSidebarTab::Comments => RightSidebarTab::Comments,
                        RightSidebarTab::Related => RightSidebarTab::Related,
                        _ => RightSidebarTab::Info,
                    };
                    let comments_count = self.community_comment_count().to_string();
                    let make_rtab = |id: &'static str,
                                     label: String,
                                     tab: RightSidebarTab,
                                     cx: &mut Context<Self>| {
                        let active = active_tab == tab;
                        div()
                            .id(id)
                            .flex_1()
                            .py_1p5()
                            .text_center()
                            .rounded_md()
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .bg(if active {
                                rgba(0x8b5cf624)
                            } else {
                                rgba(0x00000000)
                            })
                            .text_color(if active {
                                rgb(ACCENT_VIOLET_TEXT)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .hover(|s| s.bg(rgba(0xffffff12)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.right_sidebar_tab = tab;
                                cx.notify();
                            }))
                            .child(label)
                    };
                    div()
                        .flex()
                        .flex_row()
                        .gap_1()
                        .p_1()
                        .rounded_lg()
                        .bg(rgb(BG_CARD))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .child(make_rtab(
                            "right-tab-info",
                            tr(lang, "info.tab_info").to_string(),
                            RightSidebarTab::Info,
                            cx,
                        ))
                        .child(make_rtab(
                            "right-tab-comments",
                            tf(lang, "info.tab_comments", &[&comments_count]),
                            RightSidebarTab::Comments,
                            cx,
                        ))
                        .child(make_rtab(
                            "right-tab-related",
                            tr(lang, "info.tab_related").to_string(),
                            RightSidebarTab::Related,
                            cx,
                        ))
                })
                // Active tab body
                .child(match self.right_sidebar_tab {
                    RightSidebarTab::Comments => self.render_comments_tab(video, cx),
                    RightSidebarTab::Related => div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .when(self.related_loading, |el| {
                            el.child(
                                div()
                                    .p_2()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(tr(lang, "info.related_loading")),
                            )
                        })
                        .when_some(self.related_error.clone(), |el, err| {
                            let err = truncate_chars(&err, 70);
                            el.child(div().p_2().text_xs().text_color(rgb(TEXT_MUTED)).child(tf(
                                lang,
                                "info.related_unavailable",
                                &[&err],
                            )))
                        })
                        .when(
                            !self.related_loading
                                && self.related_error.is_none()
                                && has_related_rows,
                            |el| el.child(div().flex().flex_col().gap_1().children(related_rows)),
                        )
                        .when(
                            !self.related_loading
                                && self.related_error.is_none()
                                && !has_related_rows,
                            |el| {
                                el.child(
                                    div()
                                        .p_2()
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(tr(lang, "info.related_empty")),
                                )
                            },
                        )
                        .into_any_element(),
                    _ => {
                        let has_error = is_playback_error(&state.status_text);
                        let has_mirrors = !mirror_rows.is_empty();
                        let mirror_count = mirror_rows.len().to_string();
                        let mut mirror_rows = Some(mirror_rows);
                        let duration_opt = if state.duration > 0.0 {
                            Some(state.duration)
                        } else if video.duration_secs > 0 {
                            Some(video.duration_secs as f64)
                        } else {
                            None
                        };
                        let chapters = parse_video_chapters(&video.description, duration_opt);
                        let current_pos = state.position.max(0.0);
                        let active_chapter_secs = chapters
                            .iter()
                            .rfind(|(secs, _)| (*secs as f64) <= current_pos + 0.5)
                            .map(|(secs, _)| *secs);

                        let desc_long = description.chars().count() > 220;
                        let desc_display = if desc_long && !self.description_expanded {
                            format!("{}…", truncate_chars(&description, 220))
                        } else {
                            description.clone()
                        };
                        let desc_timestamps = find_inline_timestamps(&desc_display);
                        let ts_style = HighlightStyle {
                            color: Some(rgb(ACCENT_VIOLET_TEXT).into()),
                            font_weight: Some(FontWeight::MEDIUM),
                            background_color: Some(rgba(0x8b5cf622).into()),
                            ..Default::default()
                        };
                        let ts_ranges: Vec<_> =
                            desc_timestamps.iter().map(|(r, _)| r.clone()).collect();
                        let ts_secs: Vec<u64> = desc_timestamps.iter().map(|(_, s)| *s).collect();
                        let app = cx.entity().downgrade();
                        let desc_text = InteractiveText::new(
                            "info-desc-text",
                            StyledText::new(desc_display)
                                .with_highlights(ts_ranges.iter().map(|r| (r.clone(), ts_style))),
                        )
                        .on_click(ts_ranges, move |idx, _, cx| {
                            let target = ts_secs[idx] as f64;
                            app.update(cx, |this, cx| {
                                this.player.seek_absolute(target);
                                this.playback.position = target;
                                this.note_user_activity();
                                cx.notify();
                            })
                            .ok();
                        });

                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            // Description at top (no empty block when missing)
                            .when(!description.is_empty(), |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .p_3()
                                                .rounded_lg()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_SUBTLE))
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child(desc_text),
                                        )
                                        .when(desc_long, |el| {
                                            el.child(
                                                div()
                                                    .id("info-desc-toggle")
                                                    .cursor_pointer()
                                                    .text_xs()
                                                    .text_color(rgb(ACCENT_VIOLET_TEXT))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.description_expanded =
                                                            !this.description_expanded;
                                                        cx.notify();
                                                    }))
                                                    .child(if self.description_expanded {
                                                        tr(lang, "info.show_less")
                                                    } else {
                                                        tr(lang, "info.show_more")
                                                    }),
                                            )
                                        }),
                                )
                            })
                            // Chapters parsed from description timestamps
                            .when(!chapters.is_empty(), |el| {
                                let rows: Vec<AnyElement> = chapters
                                    .into_iter()
                                    .enumerate()
                                    .map(|(idx, (secs, title))| {
                                        let is_active = active_chapter_secs == Some(secs);
                                        div()
                                            .id(("info-chapter-row", idx))
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .px_2()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(if is_active {
                                                rgba(0x8b5cf624)
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let target = secs as f64;
                                                this.player.seek_absolute(target);
                                                this.playback.position = target;
                                                this.note_user_activity();
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(rgba(0x8b5cf622))
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(ACCENT_VIOLET_TEXT))
                                                    .child(format_time(secs as f64)),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_xs()
                                                    .text_color(if is_active {
                                                        rgb(TEXT_PRIMARY)
                                                    } else {
                                                        rgb(TEXT_SECONDARY)
                                                    })
                                                    .child(title),
                                            )
                                            .into_any_element()
                                    })
                                    .collect();
                                el.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(tr(lang, "info.chapters")),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_0p5()
                                                .p_1p5()
                                                .rounded_lg()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_SUBTLE))
                                                .children(rows),
                                        ),
                                )
                            })
                            // Tags
                            .when(!tag_chips.is_empty(), |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(tr(lang, "info.tags")),
                                        )
                                        .child(
                                            div().flex().flex_wrap().gap_1().children(tag_chips),
                                        ),
                                )
                            })
                            // Direct source picker on error OR inside collapsible Playback details
                            .when(has_error && has_mirrors, |el| {
                                let rows = mirror_rows.take().unwrap_or_default();
                                el.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_ERROR))
                                                .child(tf(
                                                    lang,
                                                    "info.streams_mirrors",
                                                    &[&mirror_count],
                                                )),
                                        )
                                        .child(div().flex().flex_col().gap_1().children(rows)),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("playback-details-toggle")
                                            .py_1()
                                            .cursor_pointer()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(TEXT_MUTED))
                                            .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_1()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.playback_details_open =
                                                    !this.playback_details_open;
                                                cx.notify();
                                            }))
                                            .child(icons::icon(
                                                if self.playback_details_open {
                                                    icons::Icon::ChevronDown
                                                } else {
                                                    icons::Icon::ChevronRight
                                                },
                                                12.0,
                                            ))
                                            .child(tr(lang, "info.playback_details")),
                                    )
                                    .when(self.playback_details_open, |el| {
                                        el.child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_2()
                                                .p_3()
                                                .rounded_lg()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_SUBTLE))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_row()
                                                        .justify_between()
                                                        .text_xs()
                                                        .child(
                                                            div()
                                                                .text_color(rgb(TEXT_SECONDARY))
                                                                .child(tr(lang, "info.resolution")),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_color(rgb(TEXT_PRIMARY))
                                                                .child(resolution),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_row()
                                                        .justify_between()
                                                        .text_xs()
                                                        .child(
                                                            div()
                                                                .text_color(rgb(TEXT_SECONDARY))
                                                                .child(tr(lang, "info.format")),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_color(rgb(TEXT_PRIMARY))
                                                                .child(format_label),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_row()
                                                        .justify_between()
                                                        .gap_2()
                                                        .text_xs()
                                                        .child(
                                                            div()
                                                                .text_color(rgb(TEXT_SECONDARY))
                                                                .child(tr(lang, "info.status")),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .text_color(rgb(TEXT_PRIMARY))
                                                                .truncate()
                                                                .child(
                                                                    if state
                                                                        .status_text
                                                                        .trim()
                                                                        .is_empty()
                                                                    {
                                                                        tr(
                                                                            lang,
                                                                            "player.status_ready",
                                                                        )
                                                                        .to_string()
                                                                    } else {
                                                                        state.status_text.clone()
                                                                    },
                                                                ),
                                                        ),
                                                ),
                                        )
                                        .when(
                                            !has_error && has_mirrors,
                                            |el| {
                                                let rows = mirror_rows.take().unwrap_or_default();
                                                el.child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .gap_2()
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(rgb(TEXT_MUTED))
                                                                .child(tf(
                                                                    lang,
                                                                    "info.streams_mirrors",
                                                                    &[&mirror_count],
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_col()
                                                                .gap_1()
                                                                .children(rows),
                                                        ),
                                                )
                                            },
                                        )
                                    }),
                            )
                            .into_any_element()
                    }
                })
                .into_any_element()
        } else {
            div()
                .p_4()
                .text_xs()
                .text_color(rgb(TEXT_SECONDARY))
                .child(tr(lang, "info.empty"))
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(310.0))
            .h_full()
            .bg(rgb(BG_SIDEBAR))
            .border_l_1()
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
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .when(self.community.notification_return_pending, |el| {
                                el.child(
                                    div()
                                        .id("back-to-notifications-btn")
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(rgb(BG_BUTTON))
                                        .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.community.notification_return_pending = false;
                                            this.open_notifications_view(cx);
                                        }))
                                        .child(tr(lang, "notif.back")),
                                )
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(
                                        if matches!(self.main_view_mode, MainViewMode::Shorts) {
                                            tr(lang, "info.title_shorts")
                                        } else {
                                            tr(lang, "info.title_video")
                                        },
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("close-info-btn")
                            .px_1()
                            .rounded_sm()
                            .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_info_sidebar = false;
                                cx.notify();
                            }))
                            .child(icons::icon(icons::Icon::X, 14.0)),
                    ),
            )
            .child(
                div()
                    .id("info-sidebar-scroll")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.info_scroll_handle)
                    .child(content),
            )
            .into_any_element()
    }
}
