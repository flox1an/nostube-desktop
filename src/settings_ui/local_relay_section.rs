//! The Local Relay tab inside Settings → Advanced.
//!
//! Combines local app access (copying the loopback relay URL) with the full event-kind
//! breakdown and SQLite file path of the embedded local relay.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, rgb};

use crate::accent;
use crate::i18n::{tf, tr};
use crate::media_cache;
use crate::settings::AppSettings;
use crate::ui_controls::{
    ButtonVariant, SECONDARY_BAR, TEXT_MUTED, TEXT_PRIMARY, action_button, pane_header,
    setting_row, setting_section,
};

use super::SettingsWindow;
use super::widgets::{path_info_row, stat_legend_row};

pub(super) fn render_local_relay(
    this: &mut SettingsWindow,
    settings: &AppSettings,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let lang = settings.language;

    let access_row = setting_row(
        tr(lang, "relay.title"),
        Some(tr(lang, "relay.description")),
        action_button(
            "copy-local-relay",
            tr(lang, "relay.copy"),
            ButtonVariant::Secondary,
            cx.listener(|this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    let lang = app.settings.language;
                    if let Some(url) = app.video_proxy.as_ref().and_then(|proxy| proxy.relay_url())
                    {
                        app.copy_text_to_clipboard(url, tr(lang, "relay.copied"), cx);
                    } else {
                        app.set_notice(tr(lang, "relay.unavailable"), cx);
                    }
                });
            }),
        ),
    );

    let store_rows: Vec<AnyElement> = if let Some(rs) = &this.relay_stats {
        let total_events_s = rs.total_events.to_string();
        let db_bytes_s = media_cache::format_bytes(rs.db_bytes);
        let summary = tf(
            lang,
            "settings.cache.relay_summary",
            &[&total_events_s, &db_bytes_s],
        );

        let breakdown = div()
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
                    .child(action_button(
                        "relay-stats-refresh-btn",
                        tr(lang, "common.refresh"),
                        ButtonVariant::Secondary,
                        cx.listener(|this, _, _, cx| {
                            this.refresh_relay_stats(cx);
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(stat_legend_row(
                        accent::fill(),
                        tr(lang, "settings.cache.relay_videos"),
                        rs.video_events.to_string(),
                        None,
                    ))
                    .child(stat_legend_row(
                        accent::text(),
                        tr(lang, "settings.cache.relay_shorts"),
                        rs.short_events.to_string(),
                        None,
                    ))
                    .child(stat_legend_row(
                        0xef4444,
                        tr(lang, "settings.cache.relay_live"),
                        rs.live_events.to_string(),
                        None,
                    ))
                    .child(stat_legend_row(
                        0xec4899,
                        tr(lang, "settings.cache.relay_audio"),
                        rs.audio_events.to_string(),
                        None,
                    ))
                    .child(stat_legend_row(
                        SECONDARY_BAR,
                        tr(lang, "settings.cache.relay_profiles"),
                        rs.profile_events.to_string(),
                        None,
                    ))
                    .child(stat_legend_row(
                        0x22c55e,
                        tr(lang, "settings.cache.relay_comments"),
                        rs.comment_events.to_string(),
                        None,
                    ))
                    .child(stat_legend_row(
                        0xf59e0b,
                        tr(lang, "settings.cache.relay_reactions"),
                        rs.reaction_events.to_string(),
                        None,
                    ))
                    .child(stat_legend_row(
                        TEXT_MUTED,
                        tr(lang, "settings.cache.relay_other"),
                        rs.other_events.to_string(),
                        None,
                    )),
            )
            .into_any_element();

        vec![
            breakdown,
            path_info_row(tr(lang, "settings.local_relay.db_path"), rs.path.clone()),
        ]
    } else if this.relay_stats_loading {
        vec![
            div()
                .px_4()
                .py_3()
                .text_xs()
                .text_color(rgb(TEXT_MUTED))
                .child(tr(lang, "settings.cache.relay_loading"))
                .into_any_element(),
        ]
    } else {
        vec![
            div()
                .px_4()
                .py_3()
                .text_xs()
                .text_color(rgb(TEXT_MUTED))
                .child(tr(lang, "settings.cache.relay_unavailable"))
                .into_any_element(),
        ]
    };

    div()
        .flex()
        .flex_col()
        .gap_5()
        .child(pane_header(
            tr(lang, "settings.tab.local_relay"),
            Some(tr(lang, "settings.local_relay.purpose")),
        ))
        .child(setting_section(
            Some(tr(lang, "settings.local_relay.section_access")),
            vec![access_row],
        ))
        .child(setting_section(
            Some(tr(lang, "settings.local_relay.section_store")),
            store_rows,
        ))
        .into_any_element()
}
