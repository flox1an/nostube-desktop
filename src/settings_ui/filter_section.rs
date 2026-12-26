use crate::accent;
use gpui::prelude::*;
use gpui::*;

use crate::i18n::{tf, tr};
use crate::settings::{AppSettings, ChatAppearance, ChatImages, NsfwFilter};
use crate::ui_controls::*;
use crate::{BG_CARD, BG_CARD_HOVER, BORDER_SUBTLE};

use super::SettingsWindow;

pub(super) fn render_content_filter(
    this: &mut SettingsWindow,
    settings: &AppSettings,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let lang = settings.language;
    let nsfw = settings.nsfw_filter;
    let chat = &settings.chat;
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

    let min_trust_control = segmented_control(
        ChatAppearance::MIN_TRUST_PERCENTS
            .into_iter()
            .map(|percent| SegmentItem {
                id: SharedString::from(format!("chat-min-trust-{percent}")).into(),
                label: match percent {
                    0 => tr(lang, "settings.appearance.off").into(),
                    _ => format!("{percent} %").into(),
                },
                active: percent == chat.min_trust_percent,
                on_click: Box::new(cx.listener(move |this, _, _, cx| {
                    this.main_app.update(cx, |app, cx| {
                        app.apply_settings_change(false, cx, |s, _, _| {
                            s.chat.min_trust_percent = percent;
                        });
                    });
                    cx.notify();
                })),
            })
            .collect(),
    );
    let min_trust_row = setting_row(
        tr(lang, "settings.appearance.chat_min_trust"),
        Some(tr(lang, "settings.appearance.chat_min_trust_desc")),
        min_trust_control,
    );

    let chat_images_control = segmented_control(
        [
            (
                ChatImages::Trusted,
                "trusted",
                "settings.appearance.chat_images_trusted",
            ),
            (
                ChatImages::All,
                "all",
                "settings.appearance.chat_images_all",
            ),
            (ChatImages::Off, "off", "settings.appearance.off"),
        ]
        .into_iter()
        .map(|(value, id, label)| SegmentItem {
            id: SharedString::from(format!("chat-images-{id}")).into(),
            label: tr(lang, label).into(),
            active: value == chat.images,
            on_click: Box::new(cx.listener(move |this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    app.apply_settings_change(false, cx, |s, _, _| {
                        s.chat.images = value;
                    });
                });
                cx.notify();
            })),
        })
        .collect(),
    );
    let chat_images_row = setting_row(
        tr(lang, "settings.appearance.chat_images"),
        Some(tr(lang, "settings.appearance.chat_images_desc")),
        chat_images_control,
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
                    rgb(accent::fill())
                } else {
                    rgb(BORDER_SUBTLE)
                })
                .bg(if is_selected {
                    rgba(accent::tint(0x1c))
                } else {
                    rgb(BG_CARD)
                })
                .hover(|s| {
                    if is_selected {
                        s.bg(rgba(accent::tint(0x28)))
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
                                            .bg(rgba(accent::tint(0x24)))
                                            .text_xs()
                                            .text_color(rgb(accent::text()))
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
                                    .text_color(rgb(accent::text()))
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
        .gap_5()
        .child(pane_header(
            tr(lang, "settings.tab.content_filter"),
            None::<&str>,
        ))
        .child(setting_section(None::<&str>, vec![nsfw_row, trust_row]))
        .child(setting_section(
            Some(tr(lang, "settings.filter.section_chat")),
            vec![min_trust_row, chat_images_row],
        ))
        .child(setting_section(
            Some(tr(lang, "settings.filter.preset_title")),
            vec![preset_row],
        ))
        .into_any_element()
}
