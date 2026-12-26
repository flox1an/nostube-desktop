use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px, rgb, rgba};

use crate::components::primitives::language_picker;
use crate::i18n::{tf, tr};
use crate::settings::{AppSettings, SearchMode};
use crate::ui_controls::{
    ButtonVariant, DANGER_TEXT, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, action_button,
    pane_header, setting_row, setting_section, text_input, toggle_switch,
};

use super::{GeneralInputField, RelayInputField, SettingsWindow};

pub(super) fn render_general(
    this: &mut SettingsWindow,
    settings: &AppSettings,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let lang = settings.language;
    let current = settings.language;

    let pane = cx.entity();
    let language_control = language_picker(current, |language| {
        let pane = pane.clone();
        Box::new(move |_, cx| {
            pane.update(cx, |this, cx| {
                this.main_app.update(cx, |app, cx| {
                    app.apply_settings_change(false, cx, |s, _, _| s.language = language);
                });
                cx.notify();
            });
        })
    });

    let search_mode = settings.search_mode;
    let online_search_toggle = toggle_switch(
        "online-search-toggle",
        search_mode == SearchMode::Online,
        cx.listener(|this, _, _, cx| {
            this.main_app.update(cx, |app, cx| {
                app.apply_settings_change(false, cx, |s, _, _| {
                    s.search_mode = match s.search_mode {
                        SearchMode::Online => SearchMode::Offline,
                        SearchMode::Offline => SearchMode::Online,
                    };
                });
            });
            cx.notify();
        }),
    );

    let image_proxy_toggle = toggle_switch(
        "image-proxy-toggle",
        settings.use_image_proxy,
        cx.listener(|this, _, _, cx| {
            this.main_app.update(cx, |app, cx| {
                app.apply_settings_change(false, cx, |s, _, _| {
                    s.use_image_proxy = !s.use_image_proxy;
                });
            });
            cx.notify();
        }),
    );

    let alert_toggle = |id: &'static str, on, change: fn(&mut AppSettings)| {
        toggle_switch(
            id,
            on,
            cx.listener(move |this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    app.apply_settings_change(false, cx, |s, _, _| change(s));
                });
                cx.notify();
            }),
        )
    };
    let alert_live = alert_toggle("alert-live-toggle", settings.alert_live, |s| {
        s.alert_live = !s.alert_live;
    });
    let alert_videos = alert_toggle("alert-videos-toggle", settings.alert_videos, |s| {
        s.alert_videos = !s.alert_videos;
    });

    let mut rows = vec![
        div()
            .child(setting_row(
                tr(lang, "settings.general.language"),
                Some(tr(lang, "settings.general.language_desc")),
                div(),
            ))
            .child(div().px_4().pb_4().child(language_control))
            .into_any_element(),
        setting_row(
            tr(lang, "settings.general.search_mode"),
            Some(tr(lang, "settings.general.search_mode_desc")),
            online_search_toggle,
        ),
        setting_row(
            tr(lang, "settings.general.alert_live"),
            Some(tr(lang, "settings.general.alert_live_desc")),
            alert_live,
        ),
        setting_row(
            tr(lang, "settings.general.alert_videos"),
            Some(tr(lang, "settings.general.alert_videos_desc")),
            alert_videos,
        ),
    ];

    if search_mode == SearchMode::Online {
        let search_focused =
            this.input_active && this.general_field == GeneralInputField::SearchService;
        let search_error = (this.general_field == GeneralInputField::SearchService)
            .then(|| this.input_error.clone())
            .flatten();
        rows.push(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .px_4()
                .py_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(tr(lang, "settings.general.search_service_url")),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(tr(lang, "settings.general.service_url_desc")),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            div().flex_1().min_w_0().child(
                                text_input(
                                    "search-service-url-input",
                                    &this.search_service_input,
                                    crate::nostr_feed::SEARCH_SERVICE_URL,
                                    search_focused,
                                    false,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.general_field = GeneralInputField::SearchService;
                                        this.input_active = true;
                                        this.input_error = None;
                                        cx.notify();
                                    },
                                )),
                            ),
                        )
                        .child(action_button(
                            "search-service-url-save-btn",
                            tr(lang, "settings.general.save_url"),
                            ButtonVariant::Secondary,
                            cx.listener(|this, _, _, cx| {
                                this.general_field = GeneralInputField::SearchService;
                                this.save_search_service_url(cx);
                            }),
                        )),
                )
                .when_some(search_error, |el, err| {
                    el.child(div().text_xs().text_color(rgb(DANGER_TEXT)).child(err))
                })
                .into_any_element(),
        );
    }

    rows.push(setting_row(
        tr(lang, "settings.general.image_proxy"),
        Some(tr(lang, "settings.general.image_proxy_desc")),
        image_proxy_toggle,
    ));

    if settings.use_image_proxy {
        let proxy_focused =
            this.input_active && this.general_field == GeneralInputField::ImageProxy;
        let proxy_error = (this.general_field == GeneralInputField::ImageProxy)
            .then(|| this.input_error.clone())
            .flatten();
        rows.push(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .px_4()
                .py_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(tr(lang, "settings.general.image_proxy_url")),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(tr(lang, "settings.general.service_url_desc")),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            div().flex_1().min_w_0().child(
                                text_input(
                                    "image-proxy-url-input",
                                    &this.image_proxy_input,
                                    crate::nostr_feed::IMGPROXY_BASE_URL,
                                    proxy_focused,
                                    false,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.general_field = GeneralInputField::ImageProxy;
                                        this.input_active = true;
                                        this.input_error = None;
                                        cx.notify();
                                    },
                                )),
                            ),
                        )
                        .child(action_button(
                            "image-proxy-url-save-btn",
                            tr(lang, "settings.general.save_url"),
                            ButtonVariant::Secondary,
                            cx.listener(|this, _, _, cx| {
                                this.general_field = GeneralInputField::ImageProxy;
                                this.save_image_proxy_url(cx);
                            }),
                        )),
                )
                .when_some(proxy_error, |el, err| {
                    el.child(div().text_xs().text_color(rgb(DANGER_TEXT)).child(err))
                })
                .into_any_element(),
        );
    }

    if crate::update_check::is_supported() {
        rows.push(setting_row(
            tr(lang, "settings.general.updates"),
            Some(tf(
                lang,
                "settings.general.updates_desc",
                &[crate::update_check::CURRENT_VERSION],
            )),
            toggle_switch(
                "check-updates-toggle",
                settings.check_updates,
                cx.listener(|this, _, _, cx| {
                    this.main_app.update(cx, |app, cx| {
                        app.apply_settings_change(false, cx, |s, _, _| {
                            s.check_updates = !s.check_updates;
                        });
                        app.close_update_dialog(cx);
                    });
                    cx.notify();
                }),
            ),
        ));
    }

    div()
        .flex()
        .flex_col()
        .gap_5()
        .child(pane_header(tr(lang, "settings.tab.general"), None::<&str>))
        .child(setting_section(None::<&str>, rows))
        .into_any_element()
}

pub(super) fn render_relays(
    this: &mut SettingsWindow,
    settings: &AppSettings,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let lang = settings.language;
    let active_count = settings.active_relays().len();

    let mut rows = Vec::with_capacity(settings.relays.len());
    for (idx, relay) in settings.relays.iter().enumerate() {
        let enabled = relay.enabled;
        let url_text = relay.url.clone();
        rows.push(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .px_4()
                .py(px(10.0))
                .child(
                    div()
                        .w(px(7.0))
                        .h(px(7.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(rgb(if enabled { SUCCESS } else { TEXT_MUTED })),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(if enabled { TEXT_PRIMARY } else { TEXT_MUTED }))
                        .child(url_text),
                )
                .child(toggle_switch(
                    SharedString::from(format!("relay-toggle-{idx}")),
                    enabled,
                    cx.listener(move |this, _, _, cx| {
                        this.main_app.update(cx, |app, cx| {
                            app.apply_settings_change(true, cx, |s, _, _| {
                                if let Some(entry) = s.relays.get_mut(idx) {
                                    entry.enabled = !entry.enabled;
                                }
                            });
                        });
                        cx.notify();
                    }),
                ))
                .child(
                    div()
                        .id(SharedString::from(format!("relay-remove-{idx}")))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .px_3()
                        .py(px(6.0))
                        .rounded(px(7.0))
                        .border_1()
                        .bg(rgba(0x00000000))
                        .border_color(rgba(0x00000000))
                        .text_color(rgb(TEXT_SECONDARY))
                        .hover(|s| s.bg(rgba(0xffffff0a)).text_color(rgb(TEXT_PRIMARY)))
                        .cursor_pointer()
                        .child(crate::icons::icon(crate::icons::Icon::X, 12.0))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.main_app.update(cx, |app, cx| {
                                app.apply_settings_change(true, cx, |s, _, _| {
                                    if idx < s.relays.len() {
                                        s.relays.remove(idx);
                                    }
                                });
                            });
                            cx.notify();
                        })),
                )
                .into_any_element(),
        );
    }

    let add_bar = div()
        .flex()
        .flex_col()
        .gap_2()
        .px_4()
        .py_3()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div().flex_1().min_w_0().child(
                        text_input(
                            "relay-input-box",
                            &this.relay_input,
                            tr(lang, "settings.relays.placeholder"),
                            this.input_active && this.relay_field == RelayInputField::Feed,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.relay_field = RelayInputField::Feed;
                            this.input_active = true;
                            cx.notify();
                        })),
                    ),
                )
                .child(action_button(
                    "relay-paste-btn",
                    tr(lang, "common.paste"),
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, _, cx| {
                        this.relay_field = RelayInputField::Feed;
                        this.paste_into_input(cx);
                    }),
                ))
                .child(action_button(
                    "relay-add-btn",
                    tr(lang, "settings.add"),
                    ButtonVariant::Primary,
                    cx.listener(|this, _, _, cx| {
                        this.add_relay_from_input(cx);
                    }),
                )),
        )
        .when_some(this.input_error.clone(), |el, err| {
            el.child(div().text_xs().text_color(rgb(DANGER_TEXT)).child(err))
        })
        .into_any_element();

    let mut page = div()
        .flex()
        .flex_col()
        .gap_5()
        .child(pane_header(
            tr(lang, "settings.tab.relays"),
            Some(tf(
                lang,
                "settings.relays.heading",
                &[&active_count.to_string()],
            )),
        ))
        .child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_SECONDARY))
                .child(tr(lang, "settings.relays.purpose")),
        )
        .child(setting_section(None::<&str>, vec![add_bar]));

    if !rows.is_empty() {
        page = page.child(setting_section(None::<&str>, rows));
    }

    page.child(div().flex().flex_row().justify_end().child(action_button(
        "relay-reset-btn",
        tr(lang, "settings.reset_defaults"),
        ButtonVariant::Secondary,
        cx.listener(|this, _, _, cx| {
            this.input_error = None;
            this.main_app.update(cx, |app, cx| {
                app.apply_settings_change(true, cx, |s, _, _| {
                    s.relays = AppSettings::default_relays();
                });
            });
            cx.notify();
        }),
    )))
    .child(
        div()
            .h(px(1.0))
            .w_full()
            .bg(rgba(crate::ui_controls::DIVIDER)),
    )
    .child(super::relay_sections::render_nip65_section(
        this, settings, cx,
    ))
    .child(
        div()
            .h(px(1.0))
            .w_full()
            .bg(rgba(crate::ui_controls::DIVIDER)),
    )
    .child(super::relay_sections::render_private_relays_section(
        this, settings, cx,
    ))
    .into_any_element()
}

pub(super) fn render_blossom(
    this: &mut SettingsWindow,
    settings: &AppSettings,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let lang = settings.language;
    let active_count = settings.active_blossom_servers().len();

    let mut rows = Vec::with_capacity(settings.blossom_servers.len());
    for (idx, server) in settings.blossom_servers.iter().enumerate() {
        let enabled = server.enabled;
        let url_text = server.url.clone();
        rows.push(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .px_4()
                .py(px(10.0))
                .child(
                    div()
                        .w(px(7.0))
                        .h(px(7.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(rgb(if enabled { SUCCESS } else { TEXT_MUTED })),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(if enabled { TEXT_PRIMARY } else { TEXT_MUTED }))
                        .child(url_text),
                )
                .child(toggle_switch(
                    SharedString::from(format!("blossom-toggle-{idx}")),
                    enabled,
                    cx.listener(move |this, _, _, cx| {
                        this.main_app.update(cx, |app, cx| {
                            app.apply_settings_change(true, cx, |s, _, _| {
                                if let Some(entry) = s.blossom_servers.get_mut(idx) {
                                    entry.enabled = !entry.enabled;
                                }
                            });
                        });
                        cx.notify();
                    }),
                ))
                .child(
                    div()
                        .id(SharedString::from(format!("blossom-remove-{idx}")))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .px_3()
                        .py(px(6.0))
                        .rounded(px(7.0))
                        .border_1()
                        .bg(rgba(0x00000000))
                        .border_color(rgba(0x00000000))
                        .text_color(rgb(TEXT_SECONDARY))
                        .hover(|s| s.bg(rgba(0xffffff0a)).text_color(rgb(TEXT_PRIMARY)))
                        .cursor_pointer()
                        .child(crate::icons::icon(crate::icons::Icon::X, 12.0))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.main_app.update(cx, |app, cx| {
                                app.apply_settings_change(true, cx, |s, _, _| {
                                    if idx < s.blossom_servers.len() {
                                        s.blossom_servers.remove(idx);
                                    }
                                });
                            });
                            cx.notify();
                        })),
                )
                .into_any_element(),
        );
    }

    let add_bar = div()
        .flex()
        .flex_col()
        .gap_2()
        .px_4()
        .py_3()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div().flex_1().min_w_0().child(
                        text_input(
                            "blossom-input-box",
                            &this.blossom_input,
                            tr(lang, "settings.blossom.placeholder"),
                            this.input_active,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.input_active = true;
                            cx.notify();
                        })),
                    ),
                )
                .child(action_button(
                    "blossom-paste-btn",
                    tr(lang, "common.paste"),
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, _, cx| {
                        this.paste_into_input(cx);
                    }),
                ))
                .child(action_button(
                    "blossom-add-btn",
                    tr(lang, "settings.add"),
                    ButtonVariant::Primary,
                    cx.listener(|this, _, _, cx| {
                        this.add_blossom_from_input(cx);
                    }),
                )),
        )
        .when_some(this.input_error.clone(), |el, err| {
            el.child(div().text_xs().text_color(rgb(DANGER_TEXT)).child(err))
        })
        .into_any_element();

    let mut page = div()
        .flex()
        .flex_col()
        .gap_5()
        .child(pane_header(
            tr(lang, "settings.tab.blossom"),
            Some(tf(
                lang,
                "settings.blossom.heading",
                &[&active_count.to_string()],
            )),
        ))
        .child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_SECONDARY))
                .child(tr(lang, "settings.blossom.purpose")),
        )
        .child(setting_section(None::<&str>, vec![add_bar]));

    if !rows.is_empty() {
        page = page.child(setting_section(None::<&str>, rows));
    }

    page.child(div().flex().flex_row().justify_end().child(action_button(
        "blossom-reset-btn",
        tr(lang, "settings.reset_defaults"),
        ButtonVariant::Secondary,
        cx.listener(|this, _, _, cx| {
            this.input_error = None;
            this.main_app.update(cx, |app, cx| {
                app.apply_settings_change(true, cx, |s, _, _| {
                    s.blossom_servers = AppSettings::default_blossom_servers();
                });
            });
            cx.notify();
        }),
    )))
    .into_any_element()
}

pub(super) fn render_account(
    this: &mut SettingsWindow,
    settings: &AppSettings,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let lang = settings.language;
    let is_signed_in = this.main_app.read(cx).account_session.is_some();

    let (row_title, row_desc, btn_label) = if is_signed_in {
        (
            tr(lang, "settings.account.signed_in_title"),
            tr(lang, "settings.account.signed_in_desc"),
            tr(lang, "settings.account.open_profile_btn"),
        )
    } else {
        (
            tr(lang, "settings.account.guest_title"),
            tr(lang, "settings.account.guest_desc"),
            tr(lang, "settings.account.sign_in_btn"),
        )
    };

    div()
        .flex()
        .flex_col()
        .gap_5()
        .child(pane_header(tr(lang, "settings.tab.account"), None::<&str>))
        .child(setting_section(
            None::<&str>,
            vec![setting_row(
                row_title,
                Some(row_desc),
                action_button(
                    "settings-account-action-btn",
                    btn_label,
                    ButtonVariant::Primary,
                    cx.listener(|this, _, window, cx| {
                        this.main_app.update(cx, |app, cx| {
                            app.open_account_panel(window, cx);
                        });
                    }),
                ),
            )],
        ))
        .into_any_element()
}

pub(super) fn render_local_relay(
    this: &mut SettingsWindow,
    settings: &AppSettings,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let lang = settings.language;
    let can_export = this
        .main_app
        .read(cx)
        .session_state
        .scope
        .pubkey()
        .is_some()
        && crate::local_relay::store().is_some();

    div()
        .flex()
        .flex_col()
        .gap_5()
        .child(pane_header(
            tr(lang, "settings.tab.local_relay"),
            None::<&str>,
        ))
        .child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_SECONDARY))
                .child(tr(lang, "settings.local_relay.purpose")),
        )
        .child(setting_section(
            None::<&str>,
            vec![setting_row(
                tr(lang, "relay.title"),
                Some(tr(lang, "relay.description")),
                action_button(
                    "copy-local-relay",
                    tr(lang, "relay.copy"),
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, _, cx| {
                        this.main_app.update(cx, |app, cx| {
                            let lang = app.settings.language;
                            if let Some(url) =
                                app.video_proxy.as_ref().and_then(|proxy| proxy.relay_url())
                            {
                                app.copy_text_to_clipboard(url, tr(lang, "relay.copied"), cx);
                            } else {
                                app.set_notice(tr(lang, "relay.unavailable"), cx);
                            }
                        });
                    }),
                ),
            )],
        ))
        .when(can_export, |el| {
            el.child(setting_section(
                None::<&str>,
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
