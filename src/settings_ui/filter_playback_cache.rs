use gpui::prelude::*;
use gpui::*;

use crate::i18n::{tf, tr};
use crate::media_cache;
use crate::settings::{AppSettings, NsfwFilter};
use crate::ui_controls::*;
use crate::{ACCENT_VIOLET, ACCENT_VIOLET_TEXT, BG_CARD, BG_CARD_HOVER, BORDER_SUBTLE};

use super::SettingsWindow;

pub(super) fn render_content_filter(
    this: &mut SettingsWindow,
    settings: &AppSettings,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let lang = settings.language;
    let nsfw = settings.nsfw_filter;
    let daily_grouping = settings.daily_grouping;
    let preset_pubkey = settings.preset_pubkey.clone();
    let preset_focused = this.input_active;
    let preset_value = this.preset_input.clone();
    let input_error = this.input_error.clone();

    let nsfw_control = segmented_control(vec![
        SegmentItem {
            id: "nsfw-hide-btn".into(),
            label: tr(lang, "settings.filter.hide").into(),
            active: nsfw == NsfwFilter::Hide,
            on_click: Box::new(cx.listener(|this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    app.apply_settings_change(true, cx, |s, _, _| {
                        s.nsfw_filter = NsfwFilter::Hide;
                    });
                });
                cx.notify();
            })),
        },
        SegmentItem {
            id: "nsfw-warning-btn".into(),
            label: tr(lang, "settings.filter.warn").into(),
            active: nsfw == NsfwFilter::Warning,
            on_click: Box::new(cx.listener(|this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    app.apply_settings_change(true, cx, |s, _, _| {
                        s.nsfw_filter = NsfwFilter::Warning;
                    });
                });
                cx.notify();
            })),
        },
        SegmentItem {
            id: "nsfw-show-btn".into(),
            label: tr(lang, "settings.filter.show").into(),
            active: nsfw == NsfwFilter::Show,
            on_click: Box::new(cx.listener(|this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    app.apply_settings_change(true, cx, |s, _, _| {
                        s.nsfw_filter = NsfwFilter::Show;
                    });
                });
                cx.notify();
            })),
        },
    ]);

    let nsfw_row = setting_row(
        tr(lang, "settings.filter.nsfw_title"),
        Some(tr(lang, "settings.filter.nsfw_desc")),
        nsfw_control,
    );

    let daily_row = setting_row(
        tr(lang, "settings.filter.daily_title"),
        Some(tr(lang, "settings.filter.daily_desc")),
        toggle_switch(
            "daily-grouping-toggle",
            daily_grouping,
            cx.listener(|this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    app.apply_settings_change(true, cx, |s, _, _| {
                        s.daily_grouping = !s.daily_grouping;
                    });
                });
                cx.notify();
            }),
        ),
    );

    let trust_enabled = this.main_app.read(cx).community.trust_config.enabled;
    let trust_row = setting_row(
        tr(lang, "settings.filter.trust_title"),
        Some(tr(lang, "settings.filter.trust_desc")),
        toggle_switch(
            "trust-filter-toggle",
            trust_enabled,
            cx.listener(|this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    app.handle_trust_toggle_click(cx);
                });
                cx.notify();
            }),
        ),
    );

    let selected_effective_pubkey =
        crate::moderation::preset::effective_preset_pubkey(preset_pubkey.as_deref());
    let (available_presets, presets_loading, presets_error, active_preset_snapshot) = {
        let app = this.main_app.read(cx);
        (
            app.community.available_presets.clone(),
            app.community.presets_loading,
            app.community.presets_error.clone(),
            app.community.moderation_policy.preset.clone(),
        )
    };

    let mut display_presets = available_presets.clone();
    if let Some(active) = active_preset_snapshot
        && !display_presets.iter().any(|p| p.pubkey == active.pubkey)
    {
        display_presets.insert(0, active);
    }

    let preset_cards: Vec<AnyElement> = display_presets
        .iter()
        .enumerate()
        .map(|(idx, preset)| {
            let is_selected = preset.pubkey == selected_effective_pubkey;
            let is_default = preset.pubkey == crate::moderation::preset::DEFAULT_PRESET_PUBKEY;
            let pubkey_click = preset.pubkey.clone();
            let short_pk = if preset.pubkey.len() > 16 {
                format!(
                    "{}…{}",
                    &preset.pubkey[..8],
                    &preset.pubkey[preset.pubkey.len() - 6..]
                )
            } else {
                preset.pubkey.clone()
            };
            let relays_count = preset.default_relays.len().to_string();
            let blocked_count = preset.blocked_pubkeys.len().to_string();
            let nsfw_count = preset.nsfw_pubkeys.len().to_string();
            let stats = tf(
                lang,
                "settings.filter.preset_stats",
                &[&relays_count, &blocked_count, &nsfw_count],
            );

            div()
                .id(("preset-card", idx))
                .w_full()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(if is_selected {
                    rgb(ACCENT_VIOLET)
                } else {
                    rgb(BORDER_SUBTLE)
                })
                .bg(if is_selected {
                    rgba(0x8b5cf61c)
                } else {
                    rgb(BG_CARD)
                })
                .hover(|s| {
                    if is_selected {
                        s.bg(rgba(0x8b5cf628))
                    } else {
                        s.bg(rgb(BG_CARD_HOVER))
                    }
                })
                .cursor_pointer()
                .flex()
                .flex_col()
                .gap_1()
                .on_click(cx.listener(move |this, _, _, cx| {
                    let chosen = if pubkey_click == crate::moderation::preset::DEFAULT_PRESET_PUBKEY
                    {
                        None
                    } else {
                        Some(pubkey_click.clone())
                    };
                    this.preset_input
                        .set_text(chosen.as_deref().unwrap_or_default());
                    this.input_error = None;
                    this.main_app.update(cx, |app, cx| {
                        app.select_moderation_preset(chosen.clone(), cx);
                    });
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .truncate()
                                        .child(preset.name.clone()),
                                )
                                .when(is_default, |el| {
                                    el.child(
                                        div()
                                            .flex_shrink_0()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(rgba(0x8b5cf624))
                                            .text_xs()
                                            .text_color(rgb(ACCENT_VIOLET_TEXT))
                                            .child(tr(
                                                lang,
                                                "settings.filter.preset_default_badge",
                                            )),
                                    )
                                }),
                        )
                        .when(is_selected, |el| {
                            el.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_shrink_0()
                                    .text_color(rgb(ACCENT_VIOLET_TEXT))
                                    .child(crate::icons::icon(crate::icons::Icon::Check, 11.0)),
                            )
                        }),
                )
                .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(short_pk))
                .when_some(preset.description.clone(), |el, desc| {
                    el.child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(desc))
                })
                .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(stats))
                .into_any_element()
        })
        .collect();

    let preset_row = div()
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
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(tr(lang, "settings.filter.preset_desc")),
                )
                .child(action_button(
                    "preset-refresh-btn",
                    tr(lang, "common.refresh"),
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, _, cx| {
                        this.main_app.update(cx, |app, cx| {
                            app.load_moderation_presets(cx);
                        });
                        cx.notify();
                    }),
                )),
        )
        .when(presets_loading && preset_cards.is_empty(), |el| {
            el.child(
                div()
                    .py_3()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr(lang, "settings.filter.presets_loading")),
            )
        })
        .when(!presets_loading && preset_cards.is_empty(), |el| {
            el.child(
                div()
                    .py_2()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr(lang, "settings.filter.presets_empty")),
            )
        })
        .when(!preset_cards.is_empty(), |el| {
            el.child(div().flex().flex_col().gap_2().children(preset_cards))
        })
        .when_some(presets_error, |el, err| {
            el.child(div().text_xs().text_color(rgb(DANGER_TEXT)).child(err))
        })
        .child(
            div()
                .pt_2()
                .border_t_1()
                .border_color(rgb(BORDER_SUBTLE))
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div().flex_1().min_w_0().child(
                        text_input(
                            "preset-input-box",
                            &preset_value,
                            tr(lang, "settings.filter.preset_placeholder"),
                            preset_focused,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.input_active = true;
                            cx.notify();
                        })),
                    ),
                )
                .child(action_button(
                    "preset-save-btn",
                    tr(lang, "settings.filter.apply"),
                    ButtonVariant::Primary,
                    cx.listener(|this, _, _, cx| {
                        this.save_preset_input(cx);
                    }),
                ))
                .when(preset_pubkey.is_some(), |el| {
                    el.child(action_button(
                        "preset-clear-btn",
                        tr(lang, "settings.filter.remove_preset"),
                        ButtonVariant::Secondary,
                        cx.listener(|this, _, _, cx| {
                            this.preset_input.set_text("");
                            this.input_error = None;
                            this.main_app.update(cx, |app, cx| {
                                app.select_moderation_preset(None, cx);
                            });
                            cx.notify();
                        }),
                    ))
                }),
        )
        .when_some(input_error, |el, err| {
            el.child(div().text_xs().text_color(rgb(DANGER_TEXT)).child(err))
        })
        .into_any_element();

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(pane_header(
            tr(lang, "settings.tab.content_filter"),
            None::<&str>,
        ))
        .child(setting_section(
            None::<&str>,
            vec![nsfw_row, daily_row, trust_row],
        ))
        .child(setting_section(
            Some(tr(lang, "settings.filter.preset_title")),
            vec![preset_row],
        ))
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

    let lock_window_row = setting_row(
        tr(lang, "settings.playback.lock_window_title"),
        Some(tr(lang, "settings.playback.lock_window_desc")),
        toggle_switch(
            "lock-player-size-toggle",
            settings.lock_player_size_to_video,
            cx.listener(|this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    app.apply_settings_change(false, cx, |s, _, _| {
                        s.lock_player_size_to_video = !s.lock_player_size_to_video;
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
                            if !crate::file_associations::status().registered {
                                if let Err(err) = crate::file_associations::register_app() {
                                    let detail = crate::truncate_chars(&err.to_string(), 48);
                                    app.set_notice(
                                        tf(lang, "notice.file_assoc_error", &[&detail]),
                                        cx,
                                    );
                                    return;
                                }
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
        .child(setting_section(None::<&str>, vec![volume_row]))
        // macOS only for now (see `window_fit`).
        .when(crate::window_fit::SUPPORTED, |el| {
            el.child(setting_section(None::<&str>, vec![lock_window_row]))
        })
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
    let stats = cache.stats();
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
                    let summary = cache.enforce_max_size();
                    if summary.removed_files > 0 {
                        let lang = app.settings.language;
                        let files = summary.removed_files.to_string();
                        let freed = media_cache::format_bytes(summary.freed_bytes);
                        app.set_notice(tf(lang, "notice.cache_cleaned", &[&files, &freed]), cx);
                    }
                });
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
                        .text_color(rgb(ACCENT_TEXT))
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
                                                .bg(rgb(ACCENT)),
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
                        ACCENT,
                    ))
                    .child(relay_stat_row(
                        "settings.cache.relay_shorts",
                        rs.short_events,
                        ACCENT_VIOLET_TEXT,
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
