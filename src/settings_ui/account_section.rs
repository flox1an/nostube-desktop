//! The Account tab: shows the active identity and signer connection, or prompts to sign in.

use gpui::{AnyElement, Context, div, prelude::*};

use crate::i18n::tr;
use crate::settings::AppSettings;
use crate::ui_controls::{
    ButtonVariant, SUCCESS, TEXT_MUTED, TEXT_SECONDARY, action_button, pane_header, setting_row,
    setting_section, status_pill,
};

use super::SettingsWindow;

pub(super) fn render_account(
    this: &mut SettingsWindow,
    settings: &AppSettings,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let lang = settings.language;
    let signed_in_info = {
        let app = this.main_app.read(cx);
        app.account_session.as_ref().map(|session| {
            let (name, handle) = app.profile_labels(&session.user_pubkey, None);
            let detail =
                handle.unwrap_or_else(|| tr(lang, "settings.account.signed_in_desc").to_string());
            (name, detail, app.account_signer_online)
        })
    };

    let rows = if let Some((name, detail, signer_online)) = signed_in_info {
        let (dot_color, status_label) = match signer_online {
            Some(true) => (SUCCESS, tr(lang, "profile.signer_connected")),
            Some(false) => (0xf59e0b, tr(lang, "profile.signer_unreachable")),
            None => (TEXT_MUTED, tr(lang, "profile.signer_checking")),
        };
        vec![
            setting_row(
                name,
                Some(detail),
                action_button(
                    "settings-account-action-btn",
                    tr(lang, "settings.account.open_profile_btn"),
                    ButtonVariant::Primary,
                    cx.listener(|this, _, window, cx| {
                        this.main_app.update(cx, |app, cx| {
                            app.open_account_panel(window, cx);
                        });
                    }),
                ),
            ),
            setting_row(
                tr(lang, "settings.account.signer_status"),
                Some(tr(lang, "settings.account.signed_in_desc")),
                status_pill(status_label, dot_color, TEXT_SECONDARY),
            ),
        ]
    } else {
        vec![setting_row(
            tr(lang, "settings.account.guest_title"),
            Some(tr(lang, "settings.account.guest_desc")),
            action_button(
                "settings-account-action-btn",
                tr(lang, "settings.account.sign_in_btn"),
                ButtonVariant::Primary,
                cx.listener(|this, _, window, cx| {
                    this.main_app.update(cx, |app, cx| {
                        app.open_account_panel(window, cx);
                    });
                }),
            ),
        )]
    };

    div()
        .flex()
        .flex_col()
        .gap_5()
        .child(pane_header(tr(lang, "settings.tab.account"), None::<&str>))
        .child(setting_section(None::<&str>, rows))
        .into_any_element()
}
