use super::*;
use std::sync::Arc;

impl NosTubeApp {
    pub(crate) fn open_library_view(&mut self, cx: &mut Context<Self>) {
        self.main_view_mode = MainViewMode::Library;
        self.community.active_input = ActiveCommunityInput::None;
        self.community.index_videos(&self.videos);
        cx.notify();
    }

    pub(crate) fn open_history_view(&mut self, cx: &mut Context<Self>) {
        self.main_view_mode = MainViewMode::History;
        self.community.active_input = ActiveCommunityInput::None;
        cx.notify();
    }

    pub(crate) fn open_notifications_view(&mut self, cx: &mut Context<Self>) {
        self.main_view_mode = MainViewMode::Notifications;
        self.community.active_input = ActiveCommunityInput::None;
        cx.notify();
    }

    pub(crate) fn render_library_view(&self, cx: &mut Context<Self>) -> AnyElement {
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

        let liked_videos: Arc<[VideoItem]> = snapshot
            .liked_video_keys
            .iter()
            .filter_map(|k| self.community.known_videos.get(k).cloned())
            .collect();
        let likes_count = liked_videos.len().to_string();
        let playlists_count = snapshot.playlists.len().to_string();

        let liked_rows: Vec<AnyElement> = liked_videos
            .iter()
            .enumerate()
            .map(|(idx, vid)| {
                let v_click = vid.clone();
                let queue = ActiveQueue::Playlist {
                    title: tr(lang, "playlists.title").to_string(),
                    videos: liked_videos.clone(),
                };
                div()
                    .id(("pl-liked-open", idx))
                    .p_2()
                    .rounded_md()
                    .bg(rgb(BG_ELEVATED))
                    .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_video_internal(v_click.clone(), queue.clone(), cx);
                    }))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_PRIMARY))
                            .truncate()
                            .child(vid.title.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(self.video_identity(vid)),
                    )
                    .into_any_element()
            })
            .collect();

        let playlist_cards: Vec<AnyElement> = snapshot
            .playlists
            .iter()
            .enumerate()
            .map(|(p_idx, pl)| {
                let pl_videos: Arc<[VideoItem]> = pl.resolved_videos.clone().into();
                let pl_title = pl.title.clone();
                let unresolved = pl.unresolved_count;
                let item_rows: Vec<AnyElement> = pl_videos
                    .iter()
                    .enumerate()
                    .map(|(v_idx, vid)| {
                        let v_click = vid.clone();
                        let queue = ActiveQueue::Playlist {
                            title: pl_title.clone(),
                            videos: pl_videos.clone(),
                        };
                        div()
                            .id(("pl-item-open", p_idx * 1000 + v_idx))
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .truncate()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_video_internal(v_click.clone(), queue.clone(), cx);
                            }))
                            .child(vid.title.clone())
                            .into_any_element()
                    })
                    .collect();

                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(BG_ELEVATED))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(pl.title.clone()),
                            )
                            .when(unresolved > 0, |el| {
                                let count = unresolved.to_string();
                                el.child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(tf(
                                    lang,
                                    "playlists.unresolved",
                                    &[&count],
                                )))
                            }),
                    )
                    .when(!item_rows.is_empty(), |el| {
                        el.child(div().flex().flex_col().gap_0p5().children(item_rows))
                    })
                    .into_any_element()
            })
            .collect();

        div()
            .id("library-view")
            .max_w(px(960.))
            .mx_auto()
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
                            .child(tr(lang, "playlists.title")),
                    )
                    .child(
                        div()
                            .id("playlists-open-history-btn")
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
                                this.push_nav_snapshot();
                                this.open_history_view(cx);
                            }))
                            .child(tr(lang, "profile.history")),
                    ),
            )
            .when(owner.is_none(), |el| {
                el.child(
                    div()
                        .p_4()
                        .rounded_md()
                        .bg(rgb(BG_ELEVATED))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(tr(lang, "library.guest_hint")),
                        )
                        .child(
                            div()
                                .id("playlists-signin-btn")
                                .px_3()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(ACCENT_VIOLET))
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(0xffffff))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_login_panel_for(None, cx);
                                }))
                                .child(tr(lang, "topbar.sign_in")),
                        ),
                )
            })
            .when(owner.is_some(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(tf(lang, "playlists.liked", &[&likes_count])),
                        )
                        .child(if liked_rows.is_empty() {
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(tr(lang, "playlists.liked_empty"))
                                .into_any_element()
                        } else {
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .children(liked_rows)
                                .into_any_element()
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(tf(lang, "playlists.own", &[&playlists_count])),
                        )
                        .child(if playlist_cards.is_empty() {
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(tr(lang, "playlists.own_empty"))
                                .into_any_element()
                        } else {
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .children(playlist_cards)
                                .into_any_element()
                        }),
                )
            })
            .into_any_element()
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
        let now = now_unix_secs();
        let day_secs = 86_400u64;
        let today_start = now - (now % day_secs);
        let yesterday_start = today_start.saturating_sub(day_secs);
        let week_start = today_start.saturating_sub(6 * day_secs);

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

        let make_row = |id_base: &'static str,
                        idx: usize,
                        entry: &crate::watch_history::WatchEntry,
                        cx: &mut Context<Self>| {
            let vid = entry.video.clone();
            let remove_id = entry.video.id.clone();
            let pct = entry.progress().clamp(0.0, 1.0);
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .p_2()
                .rounded_md()
                .bg(rgb(BG_ELEVATED))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .child(
                    div()
                        .id((id_base, idx))
                        .flex_1()
                        .min_w_0()
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_video_internal(vid.clone(), ActiveQueue::GlobalFeed, cx);
                        }))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(TEXT_PRIMARY))
                                .truncate()
                                .child(format!(
                                    "{} · {}",
                                    entry.video.title,
                                    crate::format_time(entry.position)
                                )),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(3.0))
                                .rounded_full()
                                .bg(rgba(0xffffff1a))
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(pct))
                                        .rounded_full()
                                        .bg(rgb(ACCENT_VIOLET)),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(self.video_identity(&entry.video)),
                        ),
                )
                .child(
                    div()
                        .id((id_base, idx + 10_000))
                        .px_2()
                        .py_0p5()
                        .rounded_sm()
                        .bg(rgb(BG_BUTTON))
                        .cursor_pointer()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.history.remove(&remove_id);
                            let _ = this.history.save();
                            cx.notify();
                        }))
                        .child(tr(lang, "common.remove")),
                )
                .into_any_element()
        };

        let continue_count = snapshot.continue_watching.len().to_string();
        let continue_rows: Vec<AnyElement> = snapshot
            .continue_watching
            .iter()
            .enumerate()
            .map(|(i, e)| make_row("hist-cont", i, e, cx))
            .collect();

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
                .map(|(i, e)| make_row(id_base, i, e, cx))
                .collect();
            grouped_els.push(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(tr(lang, label_key)),
                    )
                    .child(div().flex().flex_col().gap_1().children(rows))
                    .into_any_element(),
            );
        }

        div()
            .id("history-view")
            .max_w(px(960.))
            .mx_auto()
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
            .when(!continue_rows.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(tf(lang, "library.continue", &[&continue_count])),
                        )
                        .child(div().flex().flex_col().gap_1().children(continue_rows)),
                )
            })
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
                    .gap_4()
                    .children(grouped_els)
                    .into_any_element()
            })
            .into_any_element()
    }

    pub(crate) fn render_notifications_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let is_guest = self.session_state.scope.pubkey().is_none();
        let items = self.community.notifications.notifications();
        let mut rows = Vec::new();
        for (idx, item) in items.iter().enumerate() {
            let nid = item.id.clone();
            rows.push(
                div()
                    .id(("notif-row", idx))
                    .p_3()
                    .rounded_md()
                    .bg(if item.read {
                        rgb(BG_ELEVATED)
                    } else {
                        rgba(0x8b5cf622)
                    })
                    .border_1()
                    .border_color(if item.read {
                        rgb(BORDER_SUBTLE)
                    } else {
                        rgb(BORDER_VIOLET)
                    })
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_notification_target(nid.clone(), cx);
                    }))
                    .child(self.profile_identity(&item.author_pubkey, None, 32.))
                    .child(
                        div()
                            .pl(px(38.))
                            .text_sm()
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(item.content.clone()),
                    )
                    .when(item.target_missing, |el| {
                        el.child(
                            div()
                                .pl(px(38.))
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(tr(lang, "notif.missing_target")),
                        )
                    })
                    .into_any_element(),
            );
        }

        div()
            .id("notifications-view")
            .max_w(px(840.))
            .mx_auto()
            .flex_1()
            .w_full()
            .h_full()
            .overflow_y_scroll()
            .bg(rgb(BG_SIDEBAR))
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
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
                            .child(tr(lang, "notif.title")),
                    )
                    .when(!items.is_empty(), |el| {
                        el.child(
                            div()
                                .id("notif-mark-all")
                                .px_3()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(BG_BUTTON))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.community.notifications.mark_all_read();
                                    this.community.save_persisted();
                                    cx.notify();
                                }))
                                .child(tr(lang, "notif.mark_all_read")),
                        )
                    }),
            )
            .child(if is_guest {
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr(lang, "notif.guest_hint"))
                    .into_any_element()
            } else if rows.is_empty() {
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr(lang, "notif.empty"))
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(rows)
                    .into_any_element()
            })
            .into_any_element()
    }
}
