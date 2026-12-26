use gpui::prelude::*;
use gpui::*;

use crate::i18n::{tf, tr};
use crate::settings::{AppSettings, MAX_AUDIO_OFFSET_MS};
use crate::ui_controls::*;

use super::SettingsWindow;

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
    _this: &mut SettingsWindow,
    settings: &AppSettings,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let lang = settings.language;
    let auto_adv = settings.auto_advance_playlists;
    let auto_adv_related = settings.auto_advance_related;
    let default_vol = settings.default_volume.clamp(0.0, 100.0);
    let config_path = AppSettings::config_path().display().to_string();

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

    let config_row = div()
        .flex()
        .flex_col()
        .gap_1()
        .px_4()
        .py_3()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(TEXT_SECONDARY))
                .child(tr(lang, "settings.playback.config_file")),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_MUTED))
                .child(config_path),
        )
        .into_any_element();

    let assoc_status = crate::file_associations::status();
    let assoc_desc = if assoc_status.registered {
        let path_text = assoc_status
            .bundle_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "nostube.app".to_string());
        tf(
            lang,
            "settings.playback.file_assoc_registered_at",
            &[&path_text],
        )
    } else {
        tr(lang, "settings.playback.file_assoc_register_desc").to_string()
    };

    let assoc_action: AnyElement = if !assoc_status.registered {
        action_button(
            "file-assoc-register-btn",
            tr(lang, "settings.playback.file_assoc_create_btn"),
            ButtonVariant::Primary,
            cx.listener(|this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    let lang = app.settings.language;
                    match crate::file_associations::register_app() {
                        Ok(path) => {
                            let path_str = path.display().to_string();
                            app.set_notice(
                                tf(lang, "notice.file_assoc_registered", &[&path_str]),
                                cx,
                            );
                        }
                        Err(err) => {
                            let detail = crate::truncate_chars(&err.to_string(), 48);
                            app.set_notice(tf(lang, "notice.file_assoc_error", &[&detail]), cx);
                        }
                    }
                });
                cx.notify();
            }),
        )
        .into_any_element()
    } else if assoc_status.managed_bundle {
        action_button(
            "file-assoc-remove-btn",
            tr(lang, "settings.playback.file_assoc_remove_btn"),
            ButtonVariant::Secondary,
            cx.listener(|this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    let lang = app.settings.language;
                    // Restore any formats currently set to nostube before removing the bundle.
                    let status = crate::file_associations::status();
                    for fmt in crate::file_associations::VideoFormat::ALL {
                        if status.is_default(*fmt) {
                            let prev = app
                                .settings
                                .previous_file_handlers
                                .get(fmt.ext())
                                .map(String::as_str);
                            let _ = crate::file_associations::restore_default(*fmt, prev);
                        }
                    }
                    match crate::file_associations::unregister_app() {
                        Ok(()) => {
                            app.set_notice(tr(lang, "notice.file_assoc_removed"), cx);
                        }
                        Err(err) => {
                            let detail = crate::truncate_chars(&err.to_string(), 48);
                            app.set_notice(tf(lang, "notice.file_assoc_error", &[&detail]), cx);
                        }
                    }
                });
                cx.notify();
            }),
        )
        .into_any_element()
    } else {
        action_button(
            "file-assoc-refresh-btn",
            tr(lang, "settings.playback.file_assoc_refresh_btn"),
            ButtonVariant::Secondary,
            cx.listener(|this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    let lang = app.settings.language;
                    match crate::file_associations::register_app() {
                        Ok(path) => {
                            let path_str = path.display().to_string();
                            app.set_notice(
                                tf(lang, "notice.file_assoc_registered", &[&path_str]),
                                cx,
                            );
                        }
                        Err(err) => {
                            let detail = crate::truncate_chars(&err.to_string(), 48);
                            app.set_notice(tf(lang, "notice.file_assoc_error", &[&detail]), cx);
                        }
                    }
                });
                cx.notify();
            }),
        )
        .into_any_element()
    };

    let mut file_assoc_rows = vec![setting_row(
        tr(lang, "settings.playback.file_assoc_register_title"),
        Some(assoc_desc.as_str()),
        assoc_action,
    )];

    for fmt in crate::file_associations::VideoFormat::ALL {
        let fmt = *fmt;
        let is_default = assoc_status.is_default(fmt);
        let title_key = match fmt {
            crate::file_associations::VideoFormat::Mp4 => {
                "settings.playback.file_assoc_default_mp4"
            }
            crate::file_associations::VideoFormat::Mov => {
                "settings.playback.file_assoc_default_mov"
            }
            crate::file_associations::VideoFormat::Mkv => {
                "settings.playback.file_assoc_default_mkv"
            }
        };
        let desc = tf(
            lang,
            "settings.playback.file_assoc_default_desc",
            &[fmt.type_name()],
        );
        let toggle_id = SharedString::from(format!("file-assoc-default-{}", fmt.ext()));
        file_assoc_rows.push(setting_row(
            tr(lang, title_key),
            Some(desc.as_str()),
            toggle_switch(
                toggle_id,
                is_default,
                cx.listener(move |this, _, _, cx| {
                    this.main_app.update(cx, |app, cx| {
                        let lang = app.settings.language;
                        if is_default {
                            let prev = app.settings.previous_file_handlers.get(fmt.ext()).cloned();
                            match crate::file_associations::restore_default(fmt, prev.as_deref()) {
                                Ok(()) => {
                                    app.set_notice(
                                        tf(
                                            lang,
                                            "notice.file_assoc_default_restored",
                                            &[fmt.label()],
                                        ),
                                        cx,
                                    );
                                }
                                Err(err) => {
                                    let detail = crate::truncate_chars(&err.to_string(), 48);
                                    app.set_notice(
                                        tf(lang, "notice.file_assoc_error", &[&detail]),
                                        cx,
                                    );
                                }
                            }
                        } else {
                            if !crate::file_associations::status().registered
                                && let Err(err) = crate::file_associations::register_app()
                            {
                                let detail = crate::truncate_chars(&err.to_string(), 48);
                                app.set_notice(tf(lang, "notice.file_assoc_error", &[&detail]), cx);
                                return;
                            }
                            if let Some(current) =
                                crate::file_associations::current_default_handler(fmt)
                                && !current
                                    .eq_ignore_ascii_case(crate::file_associations::BUNDLE_ID)
                            {
                                app.apply_settings_change(false, cx, |s, _, _| {
                                    s.previous_file_handlers
                                        .insert(fmt.ext().to_string(), current);
                                });
                            }
                            match crate::file_associations::set_as_default(fmt) {
                                Ok(()) => {
                                    app.set_notice(
                                        tf(lang, "notice.file_assoc_default_set", &[fmt.label()]),
                                        cx,
                                    );
                                }
                                Err(err) => {
                                    let detail = crate::truncate_chars(&err.to_string(), 48);
                                    app.set_notice(
                                        tf(lang, "notice.file_assoc_error", &[&detail]),
                                        cx,
                                    );
                                }
                            }
                        }
                    });
                    cx.notify();
                }),
            ),
        ));
    }

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(pane_header(tr(lang, "settings.tab.playback"), None::<&str>))
        .child(setting_section(
            None::<&str>,
            vec![playlist_row, related_row],
        ))
        .child(setting_section(
            None::<&str>,
            vec![volume_row, offset_row, loudness_row],
        ))
        // macOS only for now (see `file_associations`).
        .when(crate::file_associations::SUPPORTED, |el| {
            el.child(setting_section(
                Some(tr(lang, "settings.playback.file_assoc_section")),
                file_assoc_rows,
            ))
        })
        .child(setting_section(
            Some(tr(lang, "settings.playback.system_status")),
            vec![hw_row, config_row],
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
