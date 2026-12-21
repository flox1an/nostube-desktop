use crate::watch_history::WatchEntry;
use crate::*;

pub(crate) const CARD_TITLE_LINE_HEIGHT_PX: f32 = 22.0;
pub(crate) const CARD_TITLE_LINES: usize = 2;
pub(crate) const CARD_TITLE_HEIGHT_PX: f32 = CARD_TITLE_LINE_HEIGHT_PX * CARD_TITLE_LINES as f32;

pub(crate) const CONTINUE_COMPACT_THUMB_W: f32 = 160.0;
pub(crate) const CONTINUE_COMPACT_THUMB_H: f32 = 90.0;
pub(crate) const CONTINUE_COMPACT_GAP: f32 = 16.0;
pub(crate) const CONTINUE_COMPACT_PAD_Y: f32 = 10.0;
#[cfg(test)]
pub(crate) const CONTINUE_COMPACT_BORDER: f32 = 1.0;
#[cfg(test)]
pub(crate) const CONTINUE_COMPACT_CARD_HEIGHT: f32 =
    CONTINUE_COMPACT_THUMB_H + 2.0 * CONTINUE_COMPACT_PAD_Y + 2.0 * CONTINUE_COMPACT_BORDER;
pub(crate) const CONTINUE_COMPACT_TWO_COL_MIN_WIDTH: f32 = 760.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ContinueWatchingLayout {
    Hidden,
    CompactStacked,
    CompactPair,
    Grid,
}

fn normalize_card_title(title: &str) -> String {
    single_line(title)
}

pub(crate) fn select_continue_watching_entries<F>(
    candidates: Vec<WatchEntry>,
    max_items: usize,
    mut is_allowed: F,
) -> Vec<WatchEntry>
where
    F: FnMut(&WatchEntry) -> bool,
{
    let limit = max_items.min(4);
    if limit == 0 {
        return Vec::new();
    }
    candidates
        .into_iter()
        .filter(|entry| is_allowed(entry))
        .take(limit)
        .collect()
}

pub(crate) fn continue_watching_layout(
    visible_count: usize,
    available_width: f32,
) -> ContinueWatchingLayout {
    match visible_count {
        0 => ContinueWatchingLayout::Hidden,
        1 => ContinueWatchingLayout::CompactStacked,
        2 if available_width >= CONTINUE_COMPACT_TWO_COL_MIN_WIDTH => {
            ContinueWatchingLayout::CompactPair
        }
        2 => ContinueWatchingLayout::CompactStacked,
        _ => ContinueWatchingLayout::Grid,
    }
}

fn continue_entry_duration(entry: &WatchEntry) -> f64 {
    if entry.duration.is_finite() && entry.duration > 0.0 {
        entry.duration
    } else {
        entry.video.duration_secs as f64
    }
}

fn continue_progress_label(entry: &WatchEntry) -> String {
    let duration = continue_entry_duration(entry);
    if duration > 0.0 {
        format!(
            "{} / {}",
            format_time(entry.position),
            format_time(duration)
        )
    } else {
        format_time(entry.position)
    }
}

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
        let (card_w, cols) = grid_card_width(available_width, 220.0, CONTINUE_COMPACT_GAP, 4);
        let entries = select_continue_watching_entries(
            self.history.continue_watching(usize::MAX),
            cols,
            |entry| !is_short_video(&entry.video) && !self.is_muted_video(&entry.video),
        );
        let layout = continue_watching_layout(entries.len(), available_width);
        if matches!(layout, ContinueWatchingLayout::Hidden) {
            return None;
        }
        let queue_videos: Vec<VideoItem> = entries.iter().map(|e| e.video.clone()).collect();
        let queue = ActiveQueue::History {
            videos: queue_videos,
        };

        let body: AnyElement = match layout {
            ContinueWatchingLayout::Hidden => return None,
            ContinueWatchingLayout::CompactStacked => {
                let cards: Vec<AnyElement> = entries
                    .iter()
                    .enumerate()
                    .map(|(idx, entry)| {
                        self.render_continue_compact_card(idx, entry, queue.clone(), None, lang, cx)
                    })
                    .collect();
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .w_full()
                    .children(cards)
                    .into_any_element()
            }
            ContinueWatchingLayout::CompactPair => {
                let pair_w = ((available_width - CONTINUE_COMPACT_GAP) / 2.0).max(0.0);
                let cards: Vec<AnyElement> = entries
                    .iter()
                    .enumerate()
                    .map(|(idx, entry)| {
                        self.render_continue_compact_card(
                            idx,
                            entry,
                            queue.clone(),
                            Some(pair_w),
                            lang,
                            cx,
                        )
                    })
                    .collect();
                div()
                    .flex()
                    .flex_row()
                    .gap_4()
                    .w_full()
                    .children(cards)
                    .into_any_element()
            }
            ContinueWatchingLayout::Grid => {
                let cards: Vec<AnyElement> = entries
                    .iter()
                    .enumerate()
                    .map(|(idx, entry)| {
                        self.render_continue_grid_card(idx, entry, queue.clone(), card_w, lang, cx)
                    })
                    .collect();
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_4()
                    .children(cards)
                    .into_any_element()
            }
        };

        Some(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .w_full()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_MUTED))
                                .child(tr(lang, "history.continue_watching")),
                        )
                        .child(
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
                .child(body)
                .into_any_element(),
        )
    }

    fn render_continue_compact_card(
        &self,
        idx: usize,
        entry: &WatchEntry,
        queue: ActiveQueue,
        card_width: Option<f32>,
        lang: Language,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let video = entry.video.clone();
        let video_id = entry.video.id.clone();
        let video_for_click = video.clone();
        let title = normalize_card_title(&video.title);
        let author = self.video_identity(&video);
        let progress = entry.progress().clamp(0.0, 1.0);
        let progress_label = continue_progress_label(entry);
        let thumb = self.video_thumbnail_image(&video);

        let base = div()
            .id(("continue-card", idx))
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .p(px(CONTINUE_COMPACT_PAD_Y))
            .rounded_xl()
            .overflow_hidden()
            .bg(rgb(BG_CARD))
            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_video(video_for_click.clone(), queue.clone(), window, cx);
            }));
        let sized = match card_width {
            Some(width) => base.flex_shrink_0().w(px(width)),
            None => base.w_full().min_w_0(),
        };

        sized
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .w(px(CONTINUE_COMPACT_THUMB_W))
                    .h(px(CONTINUE_COMPACT_THUMB_H))
                    .rounded_lg()
                    .bg(rgb(0x0b0b10))
                    .overflow_hidden()
                    .children(thumb.observer)
                    .child(if let Some(image) = thumb.loaded {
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
                            .child(icons::icon(icons::Icon::Play, 20.0))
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
                                    .bottom(px(6.0))
                                    .right(px(6.0))
                                    .px_1()
                                    .rounded_sm()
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
                            .bg(rgba(0xffffff30))
                            .child(div().h_full().w(relative(progress)).bg(rgb(ACCENT_VIOLET))),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(CONTINUE_COMPACT_THUMB_H))
                    .flex()
                    .flex_col()
                    .justify_between()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_start()
                            .justify_between()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(CARD_TITLE_HEIGHT_PX))
                                    .overflow_hidden()
                                    .text_sm()
                                    .line_height(px(CARD_TITLE_LINE_HEIGHT_PX))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .line_clamp(CARD_TITLE_LINES)
                                    .text_ellipsis()
                                    .child(title),
                            )
                            .child(
                                div()
                                    .id(("continue-remove", idx))
                                    .flex_shrink_0()
                                    .size(px(22.0))
                                    .rounded_full()
                                    .bg(rgba(0xffffff14))
                                    .hover(|s| s.bg(rgba(0xffffff28)))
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
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .truncate()
                                            .child(author),
                                    )
                                    .when_some(
                                        relative_time_label(video.published_at, lang),
                                        |el, label| {
                                            el.child(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child(label),
                                            )
                                        },
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(progress_label),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_continue_grid_card(
        &self,
        idx: usize,
        entry: &WatchEntry,
        queue: ActiveQueue,
        card_w: f32,
        lang: Language,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let video = entry.video.clone();
        let video_id = entry.video.id.clone();
        let video_for_click = video.clone();
        let title = normalize_card_title(&video.title);
        let author = self.video_identity(&video);
        let progress = entry.progress().clamp(0.0, 1.0);
        let thumb = self.video_thumbnail_image(&video);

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
                    .children(thumb.observer)
                    .child(if let Some(image) = thumb.loaded {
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
                            // Watched share of the video; the time is not repeated as text.
                            .h(px(5.0))
                            .bg(rgba(0xffffff30))
                            .child(div().h_full().w(relative(progress)).bg(rgb(ACCENT_VIOLET))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap_1()
                    .p_3()
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .h(px(CARD_TITLE_HEIGHT_PX))
                            .overflow_hidden()
                            .text_sm()
                            .line_height(px(CARD_TITLE_LINE_HEIGHT_PX))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .line_clamp(CARD_TITLE_LINES)
                            .text_ellipsis()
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
                            .when_some(
                                relative_time_label(video.published_at, lang),
                                |el, label| {
                                    el.child(
                                        div()
                                            .flex_shrink_0()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(label),
                                    )
                                },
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
            .into_any_element()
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
        let published = relative_time_label(video.published_at, lang);
        let title = truncate_chars(&single_line(&video.title), 44);
        let author = self.video_identity(video);
        let pubkey_for_click = video.pubkey.clone();
        let can_click_author = author_clickable && is_real_author_pubkey(&pubkey_for_click);
        let video_for_click = video.clone();

        let portrait = is_portrait_video(video);
        let warning = if self.settings.nsfw_filter != NsfwFilter::Show {
            self.video_nsfw_warning(video)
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
                    .children(thumb.observer)
                    .child(if let Some(image) = thumb.loaded {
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
                            .when_some(published, |el, label| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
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
        let duration_label = if video.duration_secs > 0 {
            Some(nostr_feed::format_duration(video.duration_secs))
        } else {
            None
        };
        let title = normalize_card_title(&video.title);
        let author = self.video_identity(video);
        // Relative publish date like nostube web ("3 days ago"); kind as fallback.
        let meta_label = relative_time_label(video.published_at, lang)
            .unwrap_or_else(|| video_kind_label(video.kind, lang).to_string());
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
            self.video_nsfw_warning(video)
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
                    .children(thumb.observer)
                    .child(if let Some(image) = thumb.loaded {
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
                    .w_full()
                    .min_w_0()
                    .gap_1()
                    .p_3()
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .h(px(CARD_TITLE_HEIGHT_PX))
                            .overflow_hidden()
                            .text_sm()
                            .line_height(px(CARD_TITLE_LINE_HEIGHT_PX))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .line_clamp(CARD_TITLE_LINES)
                            .text_ellipsis()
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
                                    .child(format!("· {meta_label}")),
                            ),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_title_box_reserves_exact_two_lines_with_room_for_descenders() {
        assert_eq!(CARD_TITLE_LINES, 2);
        assert_eq!(CARD_TITLE_LINE_HEIGHT_PX, 22.0);
        assert_eq!(
            CARD_TITLE_HEIGHT_PX,
            CARD_TITLE_LINE_HEIGHT_PX * CARD_TITLE_LINES as f32
        );
        // 14px text_sm needs comfortably more than 34px total for two lines.
        assert!(CARD_TITLE_HEIGHT_PX >= 44.0);
    }

    #[test]
    fn normalize_card_title_preserves_short_german_emoji_and_unbroken_titles() {
        let short = "Kurzer Titel";
        assert_eq!(normalize_card_title(short), short);

        let german_umlauts =
            "  Überraschende\n\tÄnderungen   für größere Projekte mit   g, j, p, q, y und ß  ";
        assert_eq!(
            normalize_card_title(german_umlauts),
            "Überraschende Änderungen für größere Projekte mit g, j, p, q, y und ß"
        );

        let emoji = "🚀 Live-Stream: Köln, München & Zürich 🎥👨‍💻";
        assert_eq!(normalize_card_title(emoji), emoji);

        let long_word =
            "Donaudampfschifffahrtselektrizitätenhauptbetriebswerkbauunterbeamtengesellschaft";
        assert_eq!(normalize_card_title(long_word), long_word);
    }

    #[test]
    fn normalize_card_title_does_not_pretruncate_at_52_chars() {
        let title = "Ein sehr langer deutscher Videotitel mit Umlauten äöüÄÖÜß und Emoji 🎬 für zwei Zeilen";
        let normalized = normalize_card_title(title);
        assert!(normalized.chars().count() > 52);
        assert_eq!(normalized, title);
    }

    #[test]
    fn grid_card_width_covers_one_two_and_four_column_layouts() {
        let (w1, c1) = grid_card_width(360.0, 220.0, 16.0, 4);
        assert_eq!(c1, 1);
        assert!(w1 > 24.0);

        let (w2, c2) = grid_card_width(520.0, 220.0, 16.0, 4);
        assert_eq!(c2, 2);
        assert!(w2 >= 220.0);

        let (w4, c4) = grid_card_width(1100.0, 220.0, 16.0, 4);
        assert_eq!(c4, 4);
        assert!(w4 >= 220.0);
    }

    fn make_watch_entry(
        id: &str,
        kind: u16,
        pubkey: &str,
        position: f64,
        duration: f64,
    ) -> WatchEntry {
        WatchEntry {
            video: VideoItem {
                id: id.to_string(),
                kind,
                identifier: None,
                title: format!("Title {id}"),
                description: String::new(),
                pubkey: pubkey.to_string(),
                author_profile: None,
                author_name: Some(format!("Author {pubkey}")),
                thumbnail_url: None,
                thumbnail_fallbacks: Vec::new(),
                duration_secs: duration as u64,
                published_at: 0,
                video_urls: vec![format!("https://example.com/{id}.mp4")],
                variants: Vec::new(),
                text_tracks: Vec::new(),
                tags: Vec::new(),
                content_warning: None,
                alias_ids: Vec::new(),
            },
            position,
            duration,
            watched_at: 1_700_000_000,
        }
    }

    #[test]
    fn compact_continue_watching_card_fits_within_120px_and_is_16_9() {
        assert!((CONTINUE_COMPACT_THUMB_W * 9.0 / 16.0 - CONTINUE_COMPACT_THUMB_H).abs() < 0.01);
        assert!(CONTINUE_COMPACT_CARD_HEIGHT <= 120.0);
    }

    #[test]
    fn continue_watching_selects_and_filters_before_limiting() {
        let muted_author = "muted-author";
        let is_allowed = |entry: &WatchEntry| {
            !is_short_video(&entry.video) && entry.video.pubkey != muted_author
        };

        // 0 entries
        assert!(select_continue_watching_entries(vec![], 4, is_allowed).is_empty());
        assert_eq!(
            continue_watching_layout(0, 1000.0),
            ContinueWatchingLayout::Hidden
        );

        // 4 newer excluded entries (2 shorts + 2 muted authors) + 1 older allowed video
        let with_excluded = vec![
            make_watch_entry("short-1", 34236, "ok-1", 20.0, 100.0),
            make_watch_entry("muted-1", 34235, muted_author, 30.0, 100.0),
            make_watch_entry("short-2", 22, "ok-2", 40.0, 100.0),
            make_watch_entry("muted-2", 34235, muted_author, 50.0, 100.0),
            make_watch_entry("allowed-older", 34235, "ok-3", 60.0, 200.0),
        ];
        let selected = select_continue_watching_entries(with_excluded, 4, is_allowed);
        let ids: Vec<&str> = selected.iter().map(|e| e.video.id.as_str()).collect();
        assert_eq!(ids, vec!["allowed-older"]);
        assert_eq!(
            continue_watching_layout(selected.len(), 1000.0),
            ContinueWatchingLayout::CompactStacked
        );

        // 1, 2, 3, and 5 suitable entries across limits and layouts
        let five: Vec<WatchEntry> = (1..=5)
            .map(|i| make_watch_entry(&format!("v{i}"), 34235, "ok", 25.0, 200.0))
            .collect();

        let one = select_continue_watching_entries(five[..1].to_vec(), 4, is_allowed);
        assert_eq!(one.len(), 1);
        assert_eq!(
            continue_watching_layout(one.len(), 1000.0),
            ContinueWatchingLayout::CompactStacked
        );

        let two = select_continue_watching_entries(five[..2].to_vec(), 4, is_allowed);
        assert_eq!(two.len(), 2);
        assert_eq!(
            continue_watching_layout(two.len(), 1000.0),
            ContinueWatchingLayout::CompactPair
        );
        assert_eq!(
            continue_watching_layout(two.len(), CONTINUE_COMPACT_TWO_COL_MIN_WIDTH - 1.0),
            ContinueWatchingLayout::CompactStacked
        );

        let three = select_continue_watching_entries(five[..3].to_vec(), 4, is_allowed);
        assert_eq!(three.len(), 3);
        assert_eq!(
            continue_watching_layout(three.len(), 1000.0),
            ContinueWatchingLayout::Grid
        );

        // 5 suitable entries capped to 4 (and capped further by fewer available columns)
        let capped_4 = select_continue_watching_entries(five.clone(), 10, is_allowed);
        let ids_4: Vec<&str> = capped_4.iter().map(|e| e.video.id.as_str()).collect();
        assert_eq!(ids_4, vec!["v1", "v2", "v3", "v4"]);
        assert_eq!(
            continue_watching_layout(capped_4.len(), 1000.0),
            ContinueWatchingLayout::Grid
        );

        let capped_2 = select_continue_watching_entries(five, 2, is_allowed);
        let ids_2: Vec<&str> = capped_2.iter().map(|e| e.video.id.as_str()).collect();
        assert_eq!(ids_2, vec!["v1", "v2"]);
    }

    #[test]
    fn continue_watching_queue_matches_only_visible_entries() {
        let mut history = WatchHistory::default();
        let older_allowed = make_watch_entry("older", 34235, "ok", 45.0, 300.0).video;
        let newer_short = make_watch_entry("short", 34236, "ok", 20.0, 120.0).video;
        let newer_muted = make_watch_entry("muted", 34235, "muted", 30.0, 180.0).video;
        let newest_allowed = make_watch_entry("newest", 34235, "ok", 60.0, 240.0).video;

        history.record(&older_allowed, 45.0, 300.0);
        history.record(&newer_short, 20.0, 120.0);
        history.record(&newer_muted, 30.0, 180.0);
        history.record(&newest_allowed, 60.0, 240.0);

        let visible =
            select_continue_watching_entries(history.continue_watching(usize::MAX), 4, |entry| {
                !is_short_video(&entry.video) && entry.video.pubkey != "muted"
            });
        let queue_ids: Vec<&str> = visible.iter().map(|e| e.video.id.as_str()).collect();
        assert_eq!(queue_ids, vec!["newest", "older"]);

        // Removing the first visible item promotes the next allowed one when available.
        let backup = make_watch_entry("backup", 34235, "ok", 15.0, 200.0).video;
        let mut history_with_backup = WatchHistory::default();
        history_with_backup.record(&backup, 15.0, 200.0);
        history_with_backup.record(&older_allowed, 45.0, 300.0);
        history_with_backup.record(&newer_short, 20.0, 120.0);
        history_with_backup.record(&newest_allowed, 60.0, 240.0);
        assert!(history_with_backup.remove("newest"));
        let after_remove = select_continue_watching_entries(
            history_with_backup.continue_watching(usize::MAX),
            2,
            |entry| !is_short_video(&entry.video),
        );
        let after_ids: Vec<&str> = after_remove.iter().map(|e| e.video.id.as_str()).collect();
        assert_eq!(after_ids, vec!["older", "backup"]);
    }

    #[test]
    fn continue_progress_label_formats_position_and_duration() {
        let with_dur = make_watch_entry("a", 34235, "ok", 83.0, 600.0);
        assert_eq!(continue_progress_label(&with_dur), "1:23 / 10:00");

        let no_dur = make_watch_entry("b", 34235, "ok", 83.0, 0.0);
        assert_eq!(continue_progress_label(&no_dur), "1:23");
    }
}
