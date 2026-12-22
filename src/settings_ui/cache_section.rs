use crate::accent;
use gpui::prelude::*;
use gpui::*;

use crate::i18n::{tf, tr};
use crate::media_cache;
use crate::settings::AppSettings;
use crate::ui_controls::*;
use crate::{BG_CARD, BG_CARD_HOVER, BORDER_SUBTLE};

use super::SettingsWindow;

pub(super) fn render_cache(
    settings_win: &mut SettingsWindow,
    settings: &AppSettings,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let lang = settings.language;
    let cache_thumbnails = settings.cache_thumbnails;
    let cache_videos = settings.cache_videos;
    let max_cache_mb = settings.max_cache_size_mb;
    let max_cache_bytes = settings.max_cache_size_bytes();
    let cache = media_cache::MediaCache::global();
    settings_win.refresh_cache_stats(false, cx);
    let stats = settings_win.cache_stats.unwrap_or_default();
    let total_bytes = stats.total_bytes();
    let blossom_ratio = if max_cache_bytes > 0 {
        stats.blossom.bytes as f32 / max_cache_bytes as f32
    } else {
        0.0
    };
    let external_ratio = if max_cache_bytes > 0 {
        stats.external.bytes as f32 / max_cache_bytes as f32
    } else {
        0.0
    };
    let blossom_path = cache.blossom_root().display().to_string();
    let external_path = cache.external_root().display().to_string();

    let thumbnails_row = setting_row(
        tr(lang, "settings.cache.thumbnails_title"),
        Some(tr(lang, "settings.cache.thumbnails_desc")),
        toggle_switch(
            "cache-thumbnails-toggle",
            cache_thumbnails,
            cx.listener(|this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    app.apply_settings_change(false, cx, |s, _, _| {
                        s.cache_thumbnails = !s.cache_thumbnails;
                    });
                });
                cx.notify();
            }),
        ),
    );

    let videos_row = setting_row(
        tr(lang, "settings.cache.videos_title"),
        Some(tr(lang, "settings.cache.videos_desc")),
        toggle_switch(
            "cache-videos-toggle",
            cache_videos,
            cx.listener(|this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    app.apply_settings_change(false, cx, |s, _, _| {
                        s.cache_videos = !s.cache_videos;
                    });
                });
                cx.notify();
            }),
        ),
    );

    let presets: &[(u64, &str)] = &[
        (512, "512 MB"),
        (1024, "1 GB"),
        (2048, "2 GB"),
        (5120, "5 GB"),
        (10240, "10 GB"),
        (20480, "20 GB"),
    ];
    let preset_items: Vec<SegmentItem> = presets
        .iter()
        .map(|&(mb, label)| SegmentItem {
            id: SharedString::from(format!("cache-max-{mb}")).into(),
            label: label.into(),
            active: max_cache_mb == mb,
            on_click: Box::new(cx.listener(move |this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    app.apply_settings_change(false, cx, |s, _, _| {
                        s.max_cache_size_mb = mb;
                    });
                    let limit_bytes = app.settings.max_cache_size_bytes();
                    let cache = media_cache::MediaCache::global();
                    cache.set_max_size_bytes(limit_bytes);
                    let lang = app.settings.language;
                    // The LRU walk touches every cached file: run it off the UI thread.
                    let task = cx
                        .background_executor()
                        .spawn(async move { media_cache::MediaCache::global().enforce_max_size() });
                    cx.spawn(async move |app, cx| {
                        let summary = task.await;
                        if summary.removed_files > 0 {
                            let files = summary.removed_files.to_string();
                            let freed = media_cache::format_bytes(summary.freed_bytes);
                            let _ = app.update(cx, |app, cx| {
                                app.set_notice(
                                    tf(lang, "notice.cache_cleaned", &[&files, &freed]),
                                    cx,
                                );
                            });
                        }
                    })
                    .detach();
                });
                this.refresh_cache_stats(true, cx);
                cx.notify();
            })),
        })
        .collect();

    let max_size_row = div()
        .flex()
        .flex_col()
        .gap_3()
        .px_4()
        .py_3()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_4()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(tr(lang, "settings.cache.max_size")),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(tr(lang, "settings.cache.max_size_desc")),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(accent::text()))
                        .child(media_cache::format_bytes(max_cache_bytes)),
                ),
        )
        .child(segmented_control(preset_items))
        .into_any_element();

    let total_files_str = stats.total_files().to_string();
    let total_bytes_str = media_cache::format_bytes(total_bytes);
    let max_bytes_str = media_cache::format_bytes(max_cache_bytes);
    let storage_heading = tf(
        lang,
        "settings.cache.storage_heading",
        &[&total_files_str, &total_bytes_str, &max_bytes_str],
    );

    let blossom_files_str = stats.blossom.files.to_string();
    let blossom_bytes_str = media_cache::format_bytes(stats.blossom.bytes);
    let blossom_summary = tf(
        lang,
        "settings.cache.files_bytes",
        &[&blossom_files_str, &blossom_bytes_str],
    );

    let external_files_str = stats.external.files.to_string();
    let external_bytes_str = media_cache::format_bytes(stats.external.bytes);
    let external_summary = tf(
        lang,
        "settings.cache.files_bytes",
        &[&external_files_str, &external_bytes_str],
    );

    let usage_row = div()
        .flex()
        .flex_col()
        .gap_3()
        .px_4()
        .py_3()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_4()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(storage_heading),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(format!("{total_bytes_str} / {max_bytes_str}")),
                ),
        )
        .child(storage_bar(blossom_ratio, external_ratio))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .w(px(8.0))
                                                .h(px(8.0))
                                                .flex_shrink_0()
                                                .rounded_full()
                                                .bg(rgb(accent::fill())),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child(tr(lang, "settings.cache.blossom_blobs")),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(blossom_summary),
                                ),
                        )
                        .child(
                            div()
                                .pl_4()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(blossom_path),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .w(px(8.0))
                                                .h(px(8.0))
                                                .flex_shrink_0()
                                                .rounded_full()
                                                .bg(rgb(SECONDARY_BAR)),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child(tr(lang, "settings.cache.external_media")),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(external_summary),
                                ),
                        )
                        .child(
                            div()
                                .pl_4()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(external_path),
                        ),
                ),
        )
        .into_any_element();

    let clear_row = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_end()
        .px_4()
        .py_3()
        .child(action_button(
            "clear-media-cache-btn",
            tr(lang, "settings.cache.clear"),
            ButtonVariant::Destructive,
            cx.listener(|this, _, _, cx| {
                let result = media_cache::MediaCache::global().clear();
                this.main_app.update(cx, |app, cx| {
                    let lang = app.settings.language;
                    match result {
                        Ok(()) => app.set_notice(tr(lang, "notice.cache_cleared"), cx),
                        Err(err) => {
                            let detail = err.to_string();
                            app.set_notice(tf(lang, "notice.cache_error", &[&detail]), cx);
                        }
                    }
                });
                this.refresh_cache_stats(true, cx);
                cx.notify();
            }),
        ))
        .into_any_element();

    let relay_stat_row = |label: &'static str, count: u64, dot_color: u32| {
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(8.0))
                            .h(px(8.0))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(rgb(dot_color)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(tr(lang, label)),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(count.to_string()),
            )
            .into_any_element()
    };

    let relay_body = if let Some(rs) = &settings_win.relay_stats {
        let total_events_s = rs.total_events.to_string();
        let db_bytes_s = media_cache::format_bytes(rs.db_bytes);
        let summary = tf(
            lang,
            "settings.cache.relay_summary",
            &[&total_events_s, &db_bytes_s],
        );
        div()
            .flex()
            .flex_col()
            .gap_3()
            .px_4()
            .py_3()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(summary),
                    )
                    .child(
                        div()
                            .id("relay-stats-refresh-btn")
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(BG_CARD))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_relay_stats(cx);
                                cx.notify();
                            }))
                            .child(crate::icons::icon(crate::icons::Icon::RefreshCw, 11.0))
                            .child(tr(lang, "common.refresh")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(relay_stat_row(
                        "settings.cache.relay_videos",
                        rs.video_events,
                        accent::fill(),
                    ))
                    .child(relay_stat_row(
                        "settings.cache.relay_shorts",
                        rs.short_events,
                        accent::text(),
                    ))
                    .child(relay_stat_row(
                        "settings.cache.relay_live",
                        rs.live_events,
                        0xef4444,
                    ))
                    .child(relay_stat_row(
                        "settings.cache.relay_profiles",
                        rs.profile_events,
                        SECONDARY_BAR,
                    ))
                    .child(relay_stat_row(
                        "settings.cache.relay_comments",
                        rs.comment_events,
                        0x22c55e,
                    ))
                    .child(relay_stat_row(
                        "settings.cache.relay_reactions",
                        rs.reaction_events,
                        0xf59e0b,
                    ))
                    .child(relay_stat_row(
                        "settings.cache.relay_other",
                        rs.other_events,
                        TEXT_MUTED,
                    )),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(rs.path.clone()),
            )
            .into_any_element()
    } else if settings_win.relay_stats_loading {
        div()
            .px_4()
            .py_3()
            .text_xs()
            .text_color(rgb(TEXT_MUTED))
            .child(tr(lang, "settings.cache.relay_loading"))
            .into_any_element()
    } else {
        div()
            .px_4()
            .py_3()
            .text_xs()
            .text_color(rgb(TEXT_MUTED))
            .child(tr(lang, "settings.cache.relay_unavailable"))
            .into_any_element()
    };

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(pane_header(
            tr(lang, "settings.cache.media_cache"),
            Some(tr(lang, "settings.cache.subtitle")),
        ))
        .child(setting_section(
            None::<&str>,
            vec![thumbnails_row, videos_row],
        ))
        .child(setting_section(None::<&str>, vec![max_size_row]))
        .child(setting_section(None::<&str>, vec![usage_row, clear_row]))
        .child(pane_header(
            tr(lang, "settings.cache.relay_heading"),
            Some(tr(lang, "settings.cache.relay_subtitle")),
        ))
        .child(setting_section(None::<&str>, vec![relay_body]))
        .into_any_element()
}
