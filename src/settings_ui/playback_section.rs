use gpui::prelude::*;
use gpui::*;

use crate::i18n::tr;
use crate::settings::{AppSettings, MAX_AUDIO_OFFSET_MS};
use crate::ui_controls::*;

use super::SettingsWindow;
use super::file_types::render_file_types;

const AUDIO_OFFSET_STEP_MS: i32 = 50;

fn stepped_audio_offset(current: i32, step: i32) -> i32 {
    current
        .saturating_add(step)
        .clamp(-MAX_AUDIO_OFFSET_MS, MAX_AUDIO_OFFSET_MS)
}

fn audio_offset_label(offset_ms: i32) -> String {
    match offset_ms {
        0 => "0 ms".to_string(),
        _ => format!("{offset_ms:+} ms"),
    }
}

fn audio_offset_control(settings: &AppSettings, cx: &mut Context<SettingsWindow>) -> AnyElement {
    let lang = settings.language;
    let button = |id: &'static str, label: &str, change: fn(i32) -> i32| {
        action_button(
            id,
            label.to_string(),
            ButtonVariant::Secondary,
            cx.listener(move |this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    app.apply_settings_change(false, cx, |s, player, _| {
                        s.audio_offset_ms = change(s.audio_offset_ms);
                        player.set_audio_offset(s.audio_offset_secs());
                    });
                });
                cx.notify();
            }),
        )
    };
    let reset = (settings.audio_offset_ms != 0).then(|| {
        button(
            "audio-offset-reset",
            tr(lang, "settings.appearance.accent_reset"),
            |_| 0,
        )
    });
    let earlier = button("audio-offset-earlier", "−", |ms| {
        stepped_audio_offset(ms, -AUDIO_OFFSET_STEP_MS)
    });
    let later = button("audio-offset-later", "+", |ms| {
        stepped_audio_offset(ms, AUDIO_OFFSET_STEP_MS)
    });
    div()
        .flex()
        .items_center()
        .gap_2()
        .children(reset)
        .child(earlier)
        .child(
            div()
                .w(px(64.0))
                .text_center()
                .text_xs()
                .text_color(rgb(TEXT_PRIMARY))
                .child(audio_offset_label(settings.audio_offset_ms)),
        )
        .child(later)
        .into_any_element()
}

pub(super) fn render_playback(
    this: &mut SettingsWindow,
    settings: &AppSettings,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let lang = settings.language;
    let auto_adv = settings.auto_advance_playlists;
    let auto_adv_related = settings.auto_advance_related;
    let default_vol = settings.default_volume.clamp(0.0, 100.0);

    let playlist_row = setting_row(
        tr(lang, "settings.playback.playlist_auto_title"),
        Some(tr(lang, "settings.playback.playlist_auto_desc")),
        toggle_switch(
            "auto-advance-toggle",
            auto_adv,
            cx.listener(|this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    app.apply_settings_change(false, cx, |s, _, _| {
                        s.auto_advance_playlists = !s.auto_advance_playlists;
                    });
                });
                cx.notify();
            }),
        ),
    );

    let related_row = setting_row(
        tr(lang, "settings.playback.related_auto_title"),
        Some(tr(lang, "settings.playback.related_auto_desc")),
        toggle_switch(
            "related-auto-advance-toggle",
            auto_adv_related,
            cx.listener(|this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    app.apply_settings_change(false, cx, |s, _, _| {
                        s.auto_advance_related = !s.auto_advance_related;
                    });
                });
                cx.notify();
            }),
        ),
    );

    let volume_presets: &[f64] = &[25.0, 50.0, 75.0, 100.0];
    let volume_items: Vec<SegmentItem> = volume_presets
        .iter()
        .map(|&preset| SegmentItem {
            id: SharedString::from(format!("default-vol-{}", preset as u32)).into(),
            label: format!("{preset:.0}%").into(),
            active: (default_vol - preset).abs() < 0.5,
            on_click: Box::new(cx.listener(move |this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    app.apply_settings_change(false, cx, |s, player, pb| {
                        s.default_volume = preset;
                        player.set_volume(preset);
                        pb.volume = preset;
                    });
                });
                cx.notify();
            })),
        })
        .collect();

    let volume_row = setting_row(
        tr(lang, "settings.playback.start_volume"),
        Some(tr(lang, "settings.playback.start_volume_desc")),
        segmented_control(volume_items),
    );

    let offset_row = setting_row(
        tr(lang, "settings.playback.audio_offset"),
        Some(tr(lang, "settings.playback.audio_offset_desc")),
        audio_offset_control(settings, cx),
    );

    let loudness_row = setting_row(
        tr(lang, "settings.playback.loudness_norm"),
        Some(tr(lang, "settings.playback.loudness_norm_desc")),
        toggle_switch(
            "loudness-norm-toggle",
            settings.loudness_normalization,
            cx.listener(|this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    app.apply_settings_change(false, cx, |s, player, _| {
                        s.loudness_normalization = !s.loudness_normalization;
                        player.set_loudness_normalization(s.loudness_normalization);
                    });
                });
                cx.notify();
            }),
        ),
    );

    let hw_row = setting_row(
        tr(lang, "settings.playback.hardware_decoding"),
        None::<&str>,
        div()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(TEXT_PRIMARY))
            .child(tr(lang, "settings.playback.videotoolbox")),
    );

    div()
        .flex()
        .flex_col()
        .gap_5()
        .child(pane_header(tr(lang, "settings.tab.playback"), None::<&str>))
        .child(setting_section(
            Some(tr(lang, "settings.playback.section_autoplay")),
            vec![playlist_row, related_row],
        ))
        .child(setting_section(
            Some(tr(lang, "settings.playback.section_sound")),
            vec![volume_row, offset_row, loudness_row],
        ))
        // macOS only for now (see `file_associations`).
        .when(crate::file_associations::SUPPORTED, |el| {
            el.child(render_file_types(this, lang, cx))
        })
        .child(setting_section(
            Some(tr(lang, "settings.playback.system_status")),
            vec![hw_row],
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    // Not `*`: that brings in GPUI's own `test` attribute.
    use super::{
        AUDIO_OFFSET_STEP_MS, MAX_AUDIO_OFFSET_MS, audio_offset_label, stepped_audio_offset,
    };

    #[test]
    fn audio_offset_moves_in_steps_within_its_limits() {
        assert_eq!(stepped_audio_offset(0, AUDIO_OFFSET_STEP_MS), 50);
        assert_eq!(
            stepped_audio_offset(MAX_AUDIO_OFFSET_MS, AUDIO_OFFSET_STEP_MS),
            MAX_AUDIO_OFFSET_MS
        );
        assert_eq!(
            stepped_audio_offset(-MAX_AUDIO_OFFSET_MS, -AUDIO_OFFSET_STEP_MS),
            -MAX_AUDIO_OFFSET_MS
        );
    }

    #[test]
    fn audio_offset_shows_its_direction() {
        assert_eq!(audio_offset_label(0), "0 ms");
        assert_eq!(audio_offset_label(50), "+50 ms");
        assert_eq!(audio_offset_label(-100), "-100 ms");
    }
}
