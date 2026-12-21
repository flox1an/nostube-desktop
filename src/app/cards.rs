use crate::*;

impl NosTubeApp {
    pub(crate) fn render_feed_pagination_footer(
        &self,
        button_id: &'static str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let lang = self.settings.language;
        if self.videos.is_empty() || !matches!(self.browse_mode, BrowseMode::Feed) {
            return None;
        }

        let content: AnyElement = if self.feed_loading_more {
            div()
                .text_xs()
                .text_color(rgb(TEXT_MUTED))
                .child(tr(lang, "feed.loading_more"))
                .into_any_element()
        } else if self.feed_exhausted {
            div()
                .text_xs()
                .text_color(rgb(TEXT_MUTED))
                .child(tr(lang, "feed.no_more"))
                .into_any_element()
        } else {
            div()
                .id(button_id)
                .px_4()
                .py_1()
                .rounded_md()
                .bg(rgb(BG_BUTTON))
                .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(TEXT_PRIMARY))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.load_more_videos(cx);
                }))
                .child(tr(lang, "feed.load_more"))
                .into_any_element()
        };

        Some(
            div()
                .w_full()
                .py_3()
                .px_3()
                .flex()
                .items_center()
                .justify_center()
                .child(content)
                .into_any_element(),
        )
    }

    pub(crate) fn render_continue_watching(
        &self,
        available_width: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let lang = self.settings.language;
        let (card_w, cols) = grid_card_width(available_width, 220.0, 16.0, 4);
        let entries: Vec<_> = self
            .history
            .continue_watching(cols.min(4))
            .into_iter()
            .filter(|entry| !is_short_video(&entry.video))
            .collect();
        if entries.is_empty() {
            return None;
        }
        let queue_videos: Vec<VideoItem> = entries.iter().map(|e| e.video.clone()).collect();
        let mut cards = Vec::with_capacity(entries.len());
        for (idx, entry) in entries.iter().enumerate() {
            let video = entry.video.clone();
            let video_id = entry.video.id.clone();
            let queue = ActiveQueue::History {
                videos: queue_videos.clone(),
            };
            let video_for_click = video.clone();
            let title = truncate_chars(&single_line(&video.title), 52);
            let author = self.video_identity(&video);
            let resume_label = if entry.duration > 0.0 {
                format!(
                    "{} / {}",
                    format_time(entry.position),
                    format_time(entry.duration)
                )
            } else {
                format_time(entry.position)
            };
            let progress = entry.progress().clamp(0.0, 1.0);
            let thumb = self.video_thumbnail_image(&video);

            cards.push(
                div()
                    .id(("continue-card", idx))
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .w(px(card_w))
                    .rounded_xl()
                    .overflow_hidden()
                    .bg(rgb(BG_CARD))
                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_video(video_for_click.clone(), queue.clone(), window, cx);
                    }))
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(card_w * 9.0 / 16.0))
                            .bg(rgb(0x0b0b10))
                            .overflow_hidden()
                            .child(if let Some(image) = thumb {
                                img(image)
                                    .size_full()
                                    .object_fit(ObjectFit::Cover)
                                    .into_any_element()
                            } else {
                                div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xl()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(icons::icon(icons::Icon::Play, 22.0))
                                    .into_any_element()
                            })
                            .when_some(
                                if video.duration_secs > 0 {
                                    Some(nostr_feed::format_duration(video.duration_secs))
                                } else {
                                    None
                                },
                                |el, label| {
                                    el.child(
                                        div()
                                            .absolute()
                                            .bottom(px(8.0))
                                            .right(px(8.0))
                                            .px_2()
                                            .py_1()
                                            .rounded_md()
                                            .bg(rgba(0x000000cc))
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(0xffffff))
                                            .child(label),
                                    )
                                },
                            )
                            .child(
                                div()
                                    .absolute()
                                    .bottom(px(0.0))
                                    .left(px(0.0))
                                    .right(px(0.0))
                                    .h(px(4.0))
                                    .bg(rgba(0xffffff24))
                                    .child(
                                        div().h_full().w(relative(progress)).bg(rgb(ACCENT_VIOLET)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .p_3()
                            .child(
                                div()
                                    .h(px(34.0))
                                    .overflow_hidden()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .line_clamp(2)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .truncate()
                                            .child(author),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_xs()
                                            .text_color(rgb(ACCENT_VIOLET_TEXT))
                                            .child(resume_label),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id(("continue-remove", idx))
                            .absolute()
                            .top(px(8.0))
                            .right(px(8.0))
                            .size(px(22.0))
                            .rounded_full()
                            .bg(rgba(0x000000aa))
                            .hover(|s| s.bg(rgba(0x000000dd)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.history.remove(&video_id);
                                let _ = this.history.save();
                                cx.notify();
                            }))
                            .child(icons::icon(icons::Icon::X, 12.0)),
                    )
                    .into_any_element(),
            );
        }

        Some(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .w_full()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_MUTED))
                        .child(tr(lang, "history.continue_watching")),
                )
                .child(div().flex().flex_row().flex_wrap().gap_4().children(cards))
                .into_any_element(),
        )
    }

    pub(crate) fn render_compact_video_row(
        &self,
        id_prefix: &'static str,
        idx: usize,
        video: &VideoItem,
        is_current: bool,
        queue: ActiveQueue,
        author_clickable: bool,
        number_label: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let thumb = self.video_thumbnail_image(video);
        let duration_label = if video.duration_secs > 0 {
            Some(nostr_feed::format_duration(video.duration_secs))
        } else {
            None
        };
        let badge = video_badge(video);
        let title = truncate_chars(&single_line(&video.title), 44);
        let author = self.video_identity(video);
        let pubkey_for_click = video.pubkey.clone();
        let can_click_author = author_clickable && is_real_author_pubkey(&pubkey_for_click);
        let video_for_click = video.clone();

        let portrait = is_portrait_video(video);
        let warning = if self.settings.nsfw_filter != NsfwFilter::Show {
            video_warning_text(video)
        } else {
            None
        };
        let (thumb_w, thumb_h) = match (number_label.is_some(), portrait) {
            (true, true) => (48.0, 72.0),
            (false, true) => (64.0, 96.0),
            (true, false) => (76.0, 44.0),
            (false, false) => (100.0, 56.0),
        };

        div()
            .id((id_prefix, idx))
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .w_full()
            .px_2()
            .py_2()
            .bg(if is_current {
                rgb(BG_ACTIVE_ROW)
            } else {
                rgba(0x00000000)
            })
            .hover(|s| {
                if is_current {
                    s.bg(rgb(BG_ACTIVE_ROW))
                } else {
                    s.bg(rgb(BG_CARD_HOVER))
                }
            })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_video(video_for_click.clone(), queue.clone(), window, cx);
            }))
            .when(is_current, |el| {
                el.child(
                    div()
                        .absolute()
                        .top(px(0.0))
                        .bottom(px(0.0))
                        .left(px(0.0))
                        .w(px(2.0))
                        .bg(rgb(ACCENT_VIOLET)),
                )
            })
            .when_some(number_label, |el, num| {
                el.child(
                    div()
                        .flex_shrink_0()
                        .w(px(20.0))
                        .text_xs()
                        .font_weight(if is_current {
                            FontWeight::BOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if is_current {
                            rgb(ACCENT_VIOLET_TEXT)
                        } else {
                            rgb(TEXT_MUTED)
                        })
                        .child(num),
                )
            })
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .w(px(thumb_w))
                    .h(px(thumb_h))
                    .rounded_md()
                    .overflow_hidden()
                    .bg(rgb(0x0b0b10))
                    .child(if let Some(image) = thumb {
                        img(image)
                            .w_full()
                            .h_full()
                            .object_fit(ObjectFit::Cover)
                            .into_any_element()
                    } else {
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(icons::icon(icons::Icon::Play, 14.0))
                            .into_any_element()
                    })
                    .when_some(duration_label, |el, label| {
                        el.child(
                            div()
                                .absolute()
                                .bottom(px(3.0))
                                .right(px(3.0))
                                .px_1()
                                .rounded_sm()
                                .bg(rgba(0x000000d0))
                                .text_xs()
                                .text_color(rgb(0xffffff))
                                .child(label),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if is_current {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if is_current {
                                rgb(0xffffff)
                            } else {
                                rgb(TEXT_PRIMARY)
                            })
                            .line_clamp(2)
                            .child(title),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .min_w_0()
                            .child(if can_click_author {
                                let author_id = format!("{id_prefix}-author-{idx}");
                                div()
                                    .id(SharedString::from(author_id))
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(if is_current {
                                        rgb(ACCENT_VIOLET_TEXT)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .hover(|s| s.text_color(rgb(ACCENT_VIOLET_TEXT)))
                                    .truncate()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.open_author(
                                            pubkey_for_click.clone(),
                                            vec![],
                                            false,
                                            cx,
                                        );
                                    }))
                                    .child(author)
                                    .into_any_element()
                            } else {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(if is_current {
                                        rgb(ACCENT_VIOLET_TEXT)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .truncate()
                                    .child(author)
                                    .into_any_element()
                            })
                            .when_some(badge, |el, (label, is_hls)| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .px_1()
                                        .rounded_sm()
                                        .bg(if is_hls {
                                            rgba(0x8b5cf628)
                                        } else {
                                            rgba(0xffffff12)
                                        })
                                        .text_xs()
                                        .text_color(if is_hls {
                                            rgb(ACCENT_VIOLET_TEXT)
                                        } else {
                                            rgb(TEXT_SECONDARY)
                                        })
                                        .child(label),
                                )
                            })
                            .when_some(warning, |el, _| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .px_1()
                                        .rounded_sm()
                                        .bg(rgba(0xb91c1cdd))
                                        .text_xs()
                                        .text_color(rgb(0xffffff))
                                        .child(tr(lang, "common.nsfw")),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn render_grid_card(
        &self,
        id_prefix: &'static str,
        idx: usize,
        video: &VideoItem,
        is_current: bool,
        queue: ActiveQueue,
        open_author_full: bool,
        card_width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let thumb = self.video_thumbnail_image(video);
        let badge = video_badge(video);
        let duration_label = if video.duration_secs > 0 {
            Some(nostr_feed::format_duration(video.duration_secs))
        } else {
            None
        };
        let title = single_line(&video.title);
        let author = self.video_identity(video);
        let kind_label = video_kind_label(video.kind, lang);
        let pubkey_for_click = video.pubkey.clone();
        let can_click_author = is_real_author_pubkey(&pubkey_for_click);
        let video_for_click = video.clone();
        let portrait = is_portrait_video(video);
        let thumb_height =
            if portrait && !matches!(self.main_view_mode, MainViewMode::Subscriptions) {
                card_width * 1.5
            } else {
                card_width * 9.0 / 16.0
            };
        let progress = self
            .history_progress(&video.id)
            .filter(|value| *value > 0.01 && *value < 0.99);
        let warning = if self.settings.nsfw_filter != NsfwFilter::Show {
            video_warning_text(video)
        } else {
            None
        };

        div()
            .id((id_prefix, idx))
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(card_width))
            .rounded_xl()
            .overflow_hidden()
            .bg(rgb(BG_CARD))
            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
            .border_1()
            .border_color(if is_current {
                rgb(ACCENT_VIOLET)
            } else {
                rgb(BORDER_SUBTLE)
            })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_video(video_for_click.clone(), queue.clone(), window, cx);
            }))
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(thumb_height))
                    .bg(rgb(0x0b0b10))
                    .overflow_hidden()
                    .child(if let Some(image) = thumb {
                        img(image)
                            .w_full()
                            .h_full()
                            .object_fit(ObjectFit::Cover)
                            .into_any_element()
                    } else {
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xl()
                            .text_color(rgb(TEXT_MUTED))
                            .child(icons::icon(icons::Icon::Play, 22.0))
                            .into_any_element()
                    })
                    .when_some(badge, |el, (label, is_hls)| {
                        el.child(
                            div()
                                .absolute()
                                .top(px(8.0))
                                .left(px(8.0))
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(if is_hls {
                                    rgba(0x7c3aeddd)
                                } else {
                                    rgba(0x0c0c10cc)
                                })
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(0xffffff))
                                .child(label),
                        )
                    })
                    .when_some(warning, |el, _| {
                        el.child(
                            div()
                                .absolute()
                                .top(px(8.0))
                                .right(px(8.0))
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(rgba(0xb91c1cdd))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(0xffffff))
                                .child(tr(lang, "common.nsfw")),
                        )
                    })
                    .when_some(duration_label, |el, label| {
                        el.child(
                            div()
                                .absolute()
                                .bottom(px(8.0))
                                .right(px(8.0))
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(rgba(0x000000cc))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(0xffffff))
                                .child(label),
                        )
                    })
                    .when_some(progress, |el, value| {
                        el.child(
                            div()
                                .absolute()
                                .bottom(px(0.0))
                                .left(px(0.0))
                                .right(px(0.0))
                                .h(px(3.0))
                                .bg(rgba(0xffffff24))
                                .child(div().h_full().w(relative(value)).bg(rgb(ACCENT_VIOLET))),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_3()
                    .child(
                        div()
                            .h(px(44.0))
                            .overflow_hidden()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .line_clamp(2)
                            .child(title),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .min_w_0()
                            .child(if can_click_author {
                                let author_id = format!("{id_prefix}-author-{idx}");
                                div()
                                    .id(SharedString::from(author_id))
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(if is_current {
                                        rgb(ACCENT_VIOLET_TEXT)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .hover(|s| s.text_color(rgb(ACCENT_VIOLET_TEXT)))
                                    .truncate()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.open_author(
                                            pubkey_for_click.clone(),
                                            vec![],
                                            open_author_full,
                                            cx,
                                        );
                                    }))
                                    .child(author)
                                    .into_any_element()
                            } else {
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .truncate()
                                    .child(author)
                                    .into_any_element()
                            })
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(format!("· {kind_label}")),
                            ),
                    ),
            )
            .into_any_element()
    }
}
