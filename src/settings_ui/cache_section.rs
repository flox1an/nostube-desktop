//! The Storage tab: media cache controls, compact local database summary, and video backup.

use crate::accent;
use gpui::prelude::*;
use gpui::*;

use crate::i18n::{tf, tr};
use crate::media_cache;
use crate::settings::AppSettings;
use crate::ui_controls::*;

use super::widgets::{remove_icon_button, stat_legend_row};
use super::{SettingsTab, SettingsWindow};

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
                .child(stat_legend_row(
                    accent::fill(),
                    tr(lang, "settings.cache.blossom_blobs"),
                    blossom_summary,
                    Some(blossom_path),
                ))
                .child(stat_legend_row(
                    SECONDARY_BAR,
                    tr(lang, "settings.cache.external_media"),
                    external_summary,
                    Some(external_path),
                )),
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

    let db_summary = if let Some(rs) = &settings_win.relay_stats {
        let events = rs.total_events.to_string();
        let bytes = media_cache::format_bytes(rs.db_bytes);
        tf(lang, "settings.cache.relay_summary", &[&events, &bytes])
    } else if settings_win.relay_stats_loading {
        tr(lang, "settings.cache.relay_loading").to_string()
    } else {
        tr(lang, "settings.cache.relay_unavailable").to_string()
    };

    let db_row = setting_row(
        tr(lang, "settings.cache.event_db_title"),
        Some(db_summary),
        action_button(
            "cache-open-local-relay-btn",
            tr(lang, "settings.cache.open_local_relay"),
            ButtonVariant::Secondary,
            cx.listener(|this, _, _, cx| {
                this.show_tab(SettingsTab::LocalRelay, cx);
            }),
        ),
    );

    let can_export = settings_win
        .main_app
        .read(cx)
        .session_state
        .scope
        .pubkey()
        .is_some()
        && crate::local_relay::store().is_some();

    let (local_audio_count, local_audio_scanning, scan_progress) = {
        let app = settings_win.main_app.read(cx);
        (
            app.audio.catalog.local_track_count(),
            app.audio.local_scanning,
            app.audio.scan_progress,
        )
    };
    let music_status_desc = if local_audio_scanning {
        crate::app::local_audio::format_scan_progress(lang, scan_progress)
    } else if settings.music_folders.is_empty() {
        tr(lang, "settings.cache.music_folders_desc").to_string()
    } else {
        tf(
            lang,
            "settings.cache.music_indexed",
            &[&local_audio_count.to_string()],
        )
    };

    let mut music_rows: Vec<AnyElement> = Vec::new();
    let header_row = setting_row(
        tr(lang, "settings.cache.music_folders_title"),
        Some(music_status_desc),
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .when(
                !settings.music_folders.is_empty() && !local_audio_scanning,
                |el| {
                    el.child(action_button(
                        "music-folders-rescan-btn",
                        tr(lang, "settings.cache.music_rescan"),
                        ButtonVariant::Secondary,
                        cx.listener(|this, _, _, cx| {
                            this.main_app.update(cx, |app, cx| {
                                app.scan_local_music_folders(true, cx);
                            });
                            cx.notify();
                        }),
                    ))
                },
            )
            .child(action_button(
                "music-folders-add-btn",
                tr(lang, "settings.cache.music_add_folder"),
                ButtonVariant::Primary,
                cx.listener(|this, _, _, cx| {
                    this.main_app.update(cx, |app, cx| {
                        app.pick_and_add_music_folders(cx);
                    });
                }),
            )),
    );
    music_rows.push(if local_audio_scanning {
        div()
            .flex()
            .flex_col()
            .child(header_row)
            .child(
                div()
                    .px_4()
                    .pb_3()
                    .child(crate::app::local_audio::scan_progress_bar(scan_progress)),
            )
            .into_any_element()
    } else {
        header_row
    });

    for (idx, folder) in settings.music_folders.iter().enumerate() {
        let folder_path = folder.clone();
        music_rows.push(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .px_4()
                .py(px(10.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(rgb(TEXT_MUTED))
                        .child(crate::icons::icon(crate::icons::Icon::HardDrive, 13.0)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(folder_path),
                )
                .child(remove_icon_button(
                    SharedString::from(format!("music-folder-remove-{idx}")),
                    cx.listener(move |this, _, _, cx| {
                        this.main_app.update(cx, |app, cx| {
                            app.remove_music_folder(idx, cx);
                        });
                        cx.notify();
                    }),
                ))
                .into_any_element(),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap_5()
        .child(pane_header(
            tr(lang, "settings.tab.cache"),
            Some(tr(lang, "settings.cache.subtitle")),
        ))
        .child(setting_section(
            Some(tr(lang, "settings.cache.section_media")),
            vec![
                thumbnails_row,
                videos_row,
                max_size_row,
                usage_row,
                clear_row,
            ],
        ))
        .child(setting_section(
            Some(tr(lang, "settings.cache.section_music_library")),
            music_rows,
        ))
        .child(setting_section(
            Some(tr(lang, "settings.cache.section_database")),
            vec![db_row],
        ))
        .when(can_export, |el| {
            el.child(setting_section(
                Some(tr(lang, "settings.cache.section_backup")),
                vec![setting_row(
                    tr(lang, "relay.archive"),
                    Some(tr(lang, "relay.archive_desc")),
                    action_button(
                        "export-local-videos",
                        tr(lang, "relay.export"),
                        ButtonVariant::Secondary,
                        cx.listener(|this, _, _, cx| {
                            this.main_app.update(cx, |app, cx| app.export_videos(cx))
                        }),
                    ),
                )],
            ))
        })
        .into_any_element()
}
