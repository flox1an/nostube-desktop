//! The General tab: language, search, privacy, notifications and the app itself.

use gpui::{AnyElement, Context, div, prelude::*};

use crate::components::primitives::language_picker;
use crate::i18n::{tf, tr};
use crate::settings::{AppSettings, SearchMode};
use crate::ui_controls::{pane_header, setting_row, setting_section, toggle_switch};

use super::widgets::{ServiceUrlRowConfig, path_info_row, service_url_row};
use super::{GeneralInputField, SettingsWindow};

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

    let language_rows = vec![
        div()
            .child(setting_row(
                tr(lang, "settings.general.language"),
                Some(tr(lang, "settings.general.language_desc")),
                div(),
            ))
            .child(div().px_4().pb_4().child(language_control))
            .into_any_element(),
    ];
    let mut search_rows = vec![setting_row(
        tr(lang, "settings.general.search_mode"),
        Some(tr(lang, "settings.general.search_mode_desc")),
        online_search_toggle,
    )];
    let alert_rows = vec![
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
        search_rows.push(service_url_row(
            ServiceUrlRowConfig {
                lang,
                input_id: "search-service-url-input",
                save_id: "search-service-url-save-btn",
                title: tr(lang, "settings.general.search_service_url"),
                description: tr(lang, "settings.general.service_url_desc"),
                buffer: &this.search_service_input,
                placeholder: crate::nostr_feed::SEARCH_SERVICE_URL,
                focused: this.input_active
                    && this.general_field == GeneralInputField::SearchService,
                error: (this.general_field == GeneralInputField::SearchService)
                    .then(|| this.input_error.clone())
                    .flatten(),
            },
            cx.listener(|this, _, _, cx| {
                this.general_field = GeneralInputField::SearchService;
                this.input_active = true;
                this.input_error = None;
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| {
                this.general_field = GeneralInputField::SearchService;
                this.save_search_service_url(cx);
            }),
        ));
    }

    let mut privacy_rows = vec![setting_row(
        tr(lang, "settings.general.image_proxy"),
        Some(tr(lang, "settings.general.image_proxy_desc")),
        image_proxy_toggle,
    )];

    if settings.use_image_proxy {
        privacy_rows.push(service_url_row(
            ServiceUrlRowConfig {
                lang,
                input_id: "image-proxy-url-input",
                save_id: "image-proxy-url-save-btn",
                title: tr(lang, "settings.general.image_proxy_url"),
                description: tr(lang, "settings.general.service_url_desc"),
                buffer: &this.image_proxy_input,
                placeholder: crate::nostr_feed::IMGPROXY_BASE_URL,
                focused: this.input_active && this.general_field == GeneralInputField::ImageProxy,
                error: (this.general_field == GeneralInputField::ImageProxy)
                    .then(|| this.input_error.clone())
                    .flatten(),
            },
            cx.listener(|this, _, _, cx| {
                this.general_field = GeneralInputField::ImageProxy;
                this.input_active = true;
                this.input_error = None;
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| {
                this.general_field = GeneralInputField::ImageProxy;
                this.save_image_proxy_url(cx);
            }),
        ));
    }

    let mut app_rows = vec![setting_row(
        tr(lang, "settings.general.resume_session"),
        Some(tr(lang, "settings.general.resume_session_desc")),
        toggle_switch(
            "resume-session-toggle",
            settings.resume_last_session,
            cx.listener(|this, _, _, cx| {
                this.main_app.update(cx, |app, cx| {
                    app.apply_settings_change(false, cx, |s, _, _| {
                        s.resume_last_session = !s.resume_last_session;
                    });
                });
                cx.notify();
            }),
        ),
    )];
    if crate::update_check::is_supported() {
        app_rows.push(setting_row(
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

    app_rows.push(path_info_row(
        tr(lang, "settings.playback.config_file"),
        AppSettings::config_path().display().to_string(),
    ));

    div()
        .flex()
        .flex_col()
        .gap_5()
        .child(pane_header(tr(lang, "settings.tab.general"), None::<&str>))
        .child(setting_section(None::<&str>, language_rows))
        .child(setting_section(
            Some(tr(lang, "settings.general.section_search")),
            search_rows,
        ))
        .child(setting_section(
            Some(tr(lang, "settings.general.section_privacy")),
            privacy_rows,
        ))
        .child(setting_section(
            Some(tr(lang, "settings.general.section_alerts")),
            alert_rows,
        ))
        .child(setting_section(
            Some(tr(lang, "settings.general.section_app")),
            app_rows,
        ))
        .into_any_element()
}
