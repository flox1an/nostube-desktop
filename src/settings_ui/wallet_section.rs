//! Settings for zaps: the default amount and the connected wallet.

use gpui::prelude::*;
use gpui::*;

use crate::components::format_sats_amount;
use crate::i18n::{tf, tr};
use crate::settings::AppSettings;
use crate::ui_controls::*;
use crate::zaps::{MAX_ZAP_SATS, parse_sats};

use super::{SettingsWindow, WalletInputField};

impl SettingsWindow {
    pub(super) fn save_default_zap(&mut self, cx: &mut Context<Self>) {
        let lang = self.main_app.read(cx).settings.language;
        if let Some(sats) = parse_sats(&self.zap_amount_input.text) {
            self.input_error = None;
            self.input_active = false;
            self.zap_amount_input.set_text(&sats.to_string());
            self.main_app.update(cx, |app, cx| {
                app.apply_settings_change(false, cx, |s, _, _| s.default_zap_sats = sats);
            });
        } else {
            let max = format_sats_amount(MAX_ZAP_SATS);
            self.input_error = Some(tf(lang, "zap.invalid_amount", &[&max]));
        }
        cx.notify();
    }

    pub(super) fn connect_wallet_from_input(&mut self, cx: &mut Context<Self>) {
        let uri = self.wallet_input.text.trim().to_string();
        if uri.is_empty() {
            return;
        }
        self.input_error = None;
        let window = cx.weak_entity();
        self.main_app.update(cx, |app, cx| {
            app.connect_wallet(
                uri,
                move |error, cx| {
                    let _ = window.update(cx, |this, cx| {
                        this.wallet_field = WalletInputField::Connection;
                        this.input_error = error.map(str::to_string);
                        if error.is_none() {
                            // It allows payments: do not leave it on screen.
                            this.wallet_input = Default::default();
                            this.input_active = false;
                        }
                        cx.notify();
                    });
                },
                cx,
            );
        });
        cx.notify();
    }

    fn wallet_text_input(
        &self,
        field: WalletInputField,
        placeholder: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (id, buffer) = match field {
            WalletInputField::Amount => ("default-zap-input", &self.zap_amount_input),
            WalletInputField::Connection => ("nwc-input", &self.wallet_input),
        };
        let focused = self.input_active && self.wallet_field == field;
        text_input(id, buffer, placeholder, focused, false).on_click(cx.listener(
            move |this, _, _, cx| {
                this.wallet_field = field;
                this.input_active = true;
                this.input_error = None;
                cx.notify();
            },
        ))
    }
}

pub(super) fn render_wallet(
    this: &SettingsWindow,
    settings: &AppSettings,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let lang = settings.language;
    let (signed_in, wallet, connecting) = {
        let app = this.main_app.read(cx);
        let wallet = app.zaps.wallet.as_ref().map(|wallet| wallet.label());
        (
            app.account_session.is_some(),
            wallet,
            app.zaps.wallet_connecting,
        )
    };
    let error = |field| {
        (this.wallet_field == field)
            .then(|| this.input_error.clone())
            .flatten()
            .map(|error| {
                div()
                    .px_4()
                    .pb_3()
                    .text_xs()
                    .text_color(rgb(DANGER_TEXT))
                    .child(error)
            })
    };

    let amount = div()
        .flex()
        .flex_col()
        .child(setting_row(
            tr(lang, "settings.wallet.default_title"),
            Some(tr(lang, "settings.wallet.default_desc")),
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().w(px(110.0)).child(this.wallet_text_input(
                    WalletInputField::Amount,
                    "21",
                    cx,
                )))
                .child(action_button(
                    "default-zap-save",
                    tr(lang, "settings.general.save_url"),
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, _, cx| {
                        this.wallet_field = WalletInputField::Amount;
                        this.save_default_zap(cx);
                    }),
                )),
        ))
        .children(error(WalletInputField::Amount))
        .into_any_element();

    let connection = if let Some(label) = wallet {
        setting_row(
            tf(lang, "settings.wallet.connected", &[&label]),
            Some(tr(lang, "settings.wallet.stored")),
            action_button(
                "nwc-disconnect",
                tr(lang, "settings.wallet.disconnect"),
                ButtonVariant::Destructive,
                cx.listener(|this, _, _, cx| {
                    this.main_app
                        .update(cx, |app, cx| app.disconnect_wallet(cx));
                    cx.notify();
                }),
            ),
        )
    } else if !signed_in {
        setting_row(
            tr(lang, "settings.wallet.sign_in"),
            None::<&str>,
            action_button(
                "nwc-sign-in",
                tr(lang, "common.sign_in"),
                ButtonVariant::Primary,
                cx.listener(|this, _, window, cx| {
                    this.main_app
                        .update(cx, |app, cx| app.open_account_panel(window, cx));
                }),
            ),
        )
    } else {
        let label = if connecting {
            "settings.wallet.connecting"
        } else {
            "settings.wallet.connect"
        };
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .px_4()
                    .py_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(tr(lang, "settings.wallet.connect_desc")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(this.wallet_text_input(
                                WalletInputField::Connection,
                                "nostr+walletconnect://…",
                                cx,
                            )))
                            .child(action_button(
                                "nwc-paste",
                                tr(lang, "common.paste"),
                                ButtonVariant::Secondary,
                                cx.listener(|this, _, _, cx| {
                                    this.wallet_field = WalletInputField::Connection;
                                    this.paste_into_input(cx);
                                }),
                            ))
                            .child(action_button(
                                "nwc-connect",
                                tr(lang, label),
                                ButtonVariant::Primary,
                                cx.listener(|this, _, _, cx| this.connect_wallet_from_input(cx)),
                            )),
                    ),
            )
            .children(error(WalletInputField::Connection))
            .into_any_element()
    };

    div()
        .flex()
        .flex_col()
        .gap_5()
        .child(pane_header(tr(lang, "settings.tab.wallet"), None::<&str>))
        .child(setting_section(None::<&str>, vec![amount]))
        .child(setting_section(
            Some("Nostr Wallet Connect"),
            vec![connection],
        ))
        .into_any_element()
}
