use super::*;
use crate::app::cards::{continue_progress_label, normalize_card_title};
use crate::watch_history::WatchEntry;

const THUMB_W: f32 = 224.0;
const THUMB_H: f32 = 126.0;

/// Unix time of the local midnight that began the day `days` before `now`.
fn day_start(now: u64, days: i64, zone: &jiff::tz::TimeZone) -> u64 {
    use jiff::{Timestamp, ToSpan};
    i64::try_from(now)
        .ok()
        .and_then(|now| Timestamp::from_second(now).ok())
        .and_then(|now| now.to_zoned(zone.clone()).checked_sub(days.days()).ok())
        .and_then(|day| day.start_of_day().ok())
        .and_then(|start| u64::try_from(start.timestamp().as_second()).ok())
        .unwrap_or(0)
}

impl NosTubeApp {
    pub(crate) fn open_history_view(&mut self, cx: &mut Context<Self>) {
        self.main_view_mode = MainViewMode::History;
        self.community.active_input = ActiveCommunityInput::None;
        cx.notify();
    }

    pub(crate) fn render_history_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let owner = self.session_state.scope.pubkey();
        let snapshot = build_library_snapshot(
            owner,
            &self.history,
            &self.community.own_reactions,
            &self.community.own_playlists,
            &self.community.own_deletions,
            &self.community.known_videos,
        );
        let zone = jiff::tz::TimeZone::system();
        let [today_start, yesterday_start, week_start] =
            [0, 1, 6].map(|days| day_start(now_unix_secs(), days, &zone));

        let mut today = Vec::new();
        let mut yesterday = Vec::new();
        let mut this_week = Vec::new();
        let mut older = Vec::new();
        for entry in &snapshot.recent_history {
            if entry.watched_at >= today_start {
                today.push(entry);
            } else if entry.watched_at >= yesterday_start {
                yesterday.push(entry);
            } else if entry.watched_at >= week_start {
                this_week.push(entry);
            } else {
                older.push(entry);
            }
        }

        let sections: Vec<(
            &'static str,
            Vec<&crate::watch_history::WatchEntry>,
            &'static str,
        )> = vec![
            ("history.today", today, "hist-today"),
            ("history.yesterday", yesterday, "hist-yest"),
            ("history.this_week", this_week, "hist-week"),
            ("history.older", older, "hist-old"),
        ];

        let mut grouped_els = Vec::new();
        for (label_key, entries, id_base) in sections {
            if entries.is_empty() {
                continue;
            }
            let rows: Vec<AnyElement> = entries
                .iter()
                .enumerate()
                .map(|(i, e)| self.render_history_row((id_base, i), e, cx))
                .collect();
            grouped_els.push(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(tr(lang, label_key)),
                    )
                    .child(div().flex().flex_col().gap_2().children(rows))
                    .into_any_element(),
            );
        }

        div()
            .id("history-view")
            .flex_1()
            .w_full()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.page_scroll_handles.history)
            .bg(rgb(BG_SIDEBAR))
            .p_5()
            .pb(self.mini_player_room(20.0))
            .child(
                div()
                    .max_w(px(960.))
                    .mx_auto()
                    .w_full()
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
                                    .child(tr(lang, "history.title")),
                            )
                            .when(!snapshot.recent_history.is_empty(), |el| {
                                el.child(
                                    div()
                                        .id("lib-clear-history-btn")
                                        .px_3()
                                        .py_1()
                                        .rounded_md()
                                        .bg(rgba(0xef444428))
                                        .border_1()
                                        .border_color(rgba(0xef444455))
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(rgb(0xfca5a5))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.community.clear_history_dialog_open = true;
                                            cx.notify();
                                        }))
                                        .child(tr(lang, "library.clear_history")),
                                )
                            }),
                    )
                    .child(if grouped_els.is_empty() {
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(tr(lang, "library.history_empty"))
                            .into_any_element()
                    } else {
                        div()
                            .flex()
                            .flex_col()
                            .gap_6()
                            .children(grouped_els)
                            .into_any_element()
                    }),
            )
            .into_any_element()
    }

    /// A watched video over the full width: large thumbnail, title, author, description and
    /// when and how far it was watched.
    fn render_history_row(
        &self,
        id: (&'static str, usize),
        entry: &WatchEntry,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let video = &entry.video;
        let click = video.clone();
        let video_id = video.id.clone();
        let title = normalize_card_title(&video.title);
        let description = truncate_chars(&crate::single_line(&video.description), 240);
        let progress = continue_progress_label(entry);
        let watched = match crate::relative_time_label(entry.watched_at, lang) {
            Some(when) => tf(lang, "history.watched", &[&when, &progress]),
            None => progress,
        };

        div()
            .id(id)
            .w_full()
            .min_w_0()
            .flex()
            .flex_row()
            .items_start()
            .gap_4()
            .p_2()
            .rounded_xl()
            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_video(click.clone(), ActiveQueue::GlobalFeed, window, cx);
            }))
            .child(
                self.video_thumbnail(
                    video,
                    crate::components::ThumbnailSize::Small,
                    Some(entry.progress()),
                )
                .flex_shrink_0()
                .w(px(THUMB_W))
                .h(px(THUMB_H)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h(px(THUMB_H))
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .text_base()
                            .line_height(px(21.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .line_clamp(2)
                            .text_ellipsis()
                            .child(title),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(self.video_author_link(video, cx)),
                    )
                    .when(!description.is_empty(), |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .line_clamp(2)
                                .text_ellipsis()
                                .child(description),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .truncate()
                            .child(watched),
                    ),
            )
            .child(
                div()
                    .id("history-remove")
                    .flex_shrink_0()
                    .size(px(26.0))
                    .rounded_full()
                    .hover(|s| s.bg(rgba(0xffffff28)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_color(rgb(TEXT_MUTED))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.history.remove(&video_id);
                        let _ = this.history.save();
                        cx.notify();
                    }))
                    .child(crate::icons::icon(crate::icons::Icon::X, 14.0)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_begin_at_local_midnight() {
        let utc = jiff::tz::TimeZone::UTC;
        let east = jiff::tz::TimeZone::fixed(jiff::tz::offset(1));
        // 2026-12-21 23:30 UTC, half past midnight on the 22nd one hour further east.
        let now = 1_797_895_800;
        assert_eq!(day_start(now, 0, &utc), 1_797_811_200);
        assert_eq!(day_start(now, 0, &east), 1_797_894_000);
        assert_eq!(day_start(now, 1, &east), 1_797_894_000 - 86_400);
    }
}
