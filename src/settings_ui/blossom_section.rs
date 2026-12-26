//! The Media Servers (Blossom) tab inside Settings → Advanced.

use gpui::{AnyElement, Context, SharedString, div, prelude::*};

use crate::i18n::{tf, tr};
use crate::settings::AppSettings;
use crate::ui_controls::{ButtonVariant, action_button, pane_header, setting_section};

use super::SettingsWindow;
use super::widgets::{UrlAddBarConfig, toggle_server_row, url_add_bar};

pub(super) fn render_blossom(
    this: &mut SettingsWindow,
    settings: &AppSettings,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let lang = settings.language;
    let active_count = settings.active_blossom_servers().len();

    let rows: Vec<AnyElement> = settings
        .blossom_servers
        .iter()
        .enumerate()
        .map(|(idx, server)| {
            toggle_server_row(
                SharedString::from(format!("blossom-toggle-{idx}")),
                SharedString::from(format!("blossom-remove-{idx}")),
                server.url.clone(),
                server.enabled,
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
                cx.listener(move |this, _, _, cx| {
                    this.main_app.update(cx, |app, cx| {
                        app.apply_settings_change(true, cx, |s, _, _| {
                            if idx < s.blossom_servers.len() {
                                s.blossom_servers.remove(idx);
                            }
                        });
                    });
                    cx.notify();
                }),
            )
        })
        .collect();

    let add_bar = url_add_bar(
        UrlAddBarConfig {
            lang,
            input_id: "blossom-input-box",
            paste_id: "blossom-paste-btn",
            add_id: "blossom-add-btn",
            buffer: &this.blossom_input,
            placeholder: tr(lang, "settings.blossom.placeholder"),
            focused: this.input_active,
            error: this.input_error.clone(),
        },
        cx.listener(|this, _, _, cx| {
            this.input_active = true;
            cx.notify();
        }),
        cx.listener(|this, _, _, cx| {
            this.paste_into_input(cx);
        }),
        cx.listener(|this, _, _, cx| {
            this.add_blossom_from_input(cx);
        }),
    );

    let mut page = div()
        .flex()
        .flex_col()
        .gap_5()
        .child(pane_header(
            tr(lang, "settings.tab.blossom"),
            Some(tr(lang, "settings.blossom.purpose")),
        ))
        .child(setting_section(
            Some(tf(
                lang,
                "settings.blossom.heading",
                &[&active_count.to_string()],
            )),
            vec![add_bar],
        ));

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
