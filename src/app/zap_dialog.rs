//! The zap dialog: choose amount and comment, scan the invoice, or see what became of it.

use super::zaps::{ZapDialog, ZapField, zap_error_text};
use crate::components::format_sats_amount;
use crate::components::primitives::text_input::apply_key;
use crate::settings_ui::SettingsTab;
use crate::text_edit::{TextEditBuffer, TextInputOptions, TextKeyOutcome};
use crate::ui_controls::{ButtonVariant, action_button, checkbox, text_input};
use crate::zaps::{MAX_COMMENT_CHARS, MAX_ZAP_SATS, ZAP_PRESETS, ZapPhase, parse_sats};
use crate::*;

const AMOUNT_OPTIONS: TextInputOptions = TextInputOptions {
    multiline: false,
    max_chars: Some(12),
};
const COMMENT_OPTIONS: TextInputOptions = TextInputOptions {
    multiline: false,
    max_chars: Some(MAX_COMMENT_CHARS),
};

fn note(text: impl Into<SharedString>, color: u32) -> gpui::Div {
    div().text_xs().text_color(rgb(color)).child(text.into())
}

impl ZapDialog {
    pub(super) fn focused_input(&mut self) -> (&mut TextEditBuffer, TextInputOptions) {
        match self.field {
            ZapField::Amount => (&mut self.amount, AMOUNT_OPTIONS),
            ZapField::Comment => (&mut self.comment, COMMENT_OPTIONS),
        }
    }
}

impl NosTubeApp {
    /// Whether the dialog shows its text inputs, not a payment.
    pub(super) fn zap_form_open(&self) -> bool {
        self.zaps.dialog.as_ref().is_some_and(|dialog| {
            let payment = self.zaps.payments.get(&dialog.target.key());
            payment.is_none_or(|payment| matches!(payment.phase, ZapPhase::Failed(_)))
        })
    }

    /// Keys while the dialog is open. Nothing reaches the player.
    pub(crate) fn handle_zap_dialog_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let form_open = self.zap_form_open();
        let Some(dialog) = &mut self.zaps.dialog else {
            return false;
        };
        if event.keystroke.key == "escape" {
            self.close_zap_dialog(cx);
            return true;
        }
        if !form_open {
            return true;
        }
        if event.keystroke.key == "tab" {
            dialog.field = match dialog.field {
                ZapField::Amount => ZapField::Comment,
                ZapField::Comment => ZapField::Amount,
            };
            cx.notify();
            return true;
        }
        let (buffer, options) = dialog.focused_input();
        match apply_key(buffer, event, options, cx) {
            TextKeyOutcome::Submit => self.submit_zap_dialog(cx),
            TextKeyOutcome::Edited => {
                dialog.error = None;
                cx.notify();
            }
            TextKeyOutcome::Cancel | TextKeyOutcome::Typed | TextKeyOutcome::Ignored => {}
        }
        true
    }

    fn submit_zap_dialog(&mut self, cx: &mut Context<Self>) {
        let lang = self.settings.language;
        let Some(dialog) = &mut self.zaps.dialog else {
            return;
        };
        let Some(sats) = parse_sats(&dialog.amount.text) else {
            let max = format_sats_amount(MAX_ZAP_SATS);
            dialog.error = Some(tf(lang, "zap.invalid_amount", &[&max]));
            cx.notify();
            return;
        };
        let (target, comment) = (
            dialog.target.clone(),
            dialog.comment.text.trim().to_string(),
        );
        let save_default = std::mem::take(&mut dialog.save_default);
        if save_default {
            self.apply_settings_change(false, cx, |settings, _, _| {
                settings.default_zap_sats = sats;
            });
        }
        self.start_zap(target, sats, comment, cx);
        // The button shows the rest. Without a wallet the invoice appears here.
        if self.zaps.wallet.is_some() {
            self.close_zap_dialog(cx);
        }
    }

    pub(crate) fn render_zap_dialog(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let dialog = self.zaps.dialog.as_ref()?;
        let lang = self.settings.language;
        let payment = self.zaps.payments.get(&dialog.target.key());
        let content = match payment.map(|payment| &payment.phase) {
            None | Some(ZapPhase::Failed(_)) => self.render_zap_form(dialog, cx),
            Some(_) => self.render_zap_progress(dialog, cx),
        };
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_base()
                    .font_weight(FontWeight::BOLD)
                    .child(icons::icon(icons::Icon::Zap, 16.0))
                    .child(tr(lang, "zap.title")),
            )
            .child(
                div()
                    .id("zap-close")
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                    .cursor_pointer()
                    .text_color(rgb(TEXT_MUTED))
                    .on_click(cx.listener(|this, _, _, cx| this.close_zap_dialog(cx)))
                    .child(icons::icon(icons::Icon::X, 14.0)),
            );
        Some(
            div()
                .id("zap-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x000000aa))
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .on_click(cx.listener(|this, _, _, cx| this.close_zap_dialog(cx)))
                .child(
                    div()
                        .id("zap-card")
                        .w(px(380.0))
                        .p_5()
                        .rounded_2xl()
                        .bg(rgb(BG_ELEVATED))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .text_color(rgb(TEXT_PRIMARY))
                        .flex()
                        .flex_col()
                        .gap_4()
                        // Clicks inside must not reach the backdrop.
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(header)
                        .child(self.profile_link(
                            "zap-recipient",
                            &dialog.target.recipient,
                            None,
                            28.0,
                            cx,
                        ))
                        .child(content),
                )
                .into_any_element(),
        )
    }

    fn render_zap_form(&self, dialog: &ZapDialog, cx: &Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let sats = parse_sats(&dialog.amount.text);
        let failed =
            self.zaps
                .payments
                .get(&dialog.target.key())
                .and_then(|payment| match &payment.phase {
                    ZapPhase::Failed(error) => Some(zap_error_text(lang, error)),
                    _ => None,
                });
        let presets = div().flex().gap_1p5().children(ZAP_PRESETS.map(|preset| {
            let active = sats == Some(preset);
            div()
                .id(("zap-preset", preset))
                .flex_1()
                .py_1()
                .rounded_md()
                .border_1()
                .border_color(rgb(if active {
                    accent::fill()
                } else {
                    BORDER_SUBTLE
                }))
                .bg(rgb(BG_BUTTON))
                .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                .cursor_pointer()
                .text_xs()
                .text_center()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(dialog) = &mut this.zaps.dialog {
                        dialog.amount.set_text(&preset.to_string());
                        dialog.error = None;
                    }
                    cx.notify();
                }))
                .child(format_sats_amount(preset))
        }));
        let field = |field: ZapField| {
            cx.listener(
                move |this: &mut Self, _: &gpui::ClickEvent, window: &mut Window, cx| {
                    if let Some(dialog) = &mut this.zaps.dialog {
                        dialog.field = field;
                    }
                    this.focus_handle.focus(window, cx);
                    cx.notify();
                },
            )
        };
        let labelled = |label: &'static str, input: AnyElement| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(note(tr(lang, label), TEXT_SECONDARY))
                .child(input)
        };
        let send = sats.map_or_else(
            || tr(lang, "zap.title").to_string(),
            |sats| tf(lang, "zap.send", &[&format_sats_amount(sats)]),
        );
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(presets)
            .child(labelled(
                "zap.amount",
                text_input(
                    "zap-amount",
                    &dialog.amount,
                    "21",
                    dialog.field == ZapField::Amount,
                    false,
                )
                .on_click(field(ZapField::Amount))
                .into_any_element(),
            ))
            .child(labelled(
                "zap.comment",
                text_input(
                    "zap-comment",
                    &dialog.comment,
                    "",
                    dialog.field == ZapField::Comment,
                    false,
                )
                .on_click(field(ZapField::Comment))
                .into_any_element(),
            ))
            .child(checkbox(
                "zap-save-default",
                dialog.save_default,
                false,
                Some(tr(lang, "zap.save_default").into()),
                None,
                cx.listener(|this, _, _, cx| {
                    if let Some(dialog) = &mut this.zaps.dialog {
                        dialog.save_default = !dialog.save_default;
                    }
                    cx.notify();
                }),
            ))
            .when(self.account_session.is_none(), |el| {
                el.child(note(tr(lang, "zap.guest"), TEXT_MUTED))
            })
            .children(dialog.error.clone().or(failed).map(|e| note(e, TEXT_ERROR)))
            .child(action_button(
                "zap-send",
                send,
                ButtonVariant::Primary,
                cx.listener(|this, _, _, cx| this.submit_zap_dialog(cx)),
            ))
            .into_any_element()
    }

    fn render_zap_progress(&self, dialog: &ZapDialog, cx: &Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let key = dialog.target.key();
        let column = div().flex().flex_col().items_center().gap_3();
        let Some(payment) = self.zaps.payments.get(&key) else {
            return column.into_any_element();
        };
        let sats = format_sats_amount(payment.sats);
        let discard = |id, label, variant| {
            let key = key.clone();
            action_button(
                id,
                tr(lang, label),
                variant,
                cx.listener(move |this, _, _, cx| this.discard_zap(&key, cx)),
            )
        };
        let close = |variant| {
            action_button(
                "zap-done",
                tr(lang, "common.close"),
                variant,
                cx.listener(|this, _, _, cx| this.close_zap_dialog(cx)),
            )
        };
        let amount = div()
            .text_lg()
            .font_weight(FontWeight::BOLD)
            .child(format!("{sats} sats"));
        match &payment.phase {
            ZapPhase::Preparing => column
                .child(amount)
                .child(
                    note(
                        tr(
                            lang,
                            if self.account_session.is_some() {
                                "zap.preparing_signer"
                            } else {
                                "zap.preparing"
                            },
                        ),
                        TEXT_SECONDARY,
                    )
                    .text_center(),
                )
                .child(discard(
                    "zap-cancel",
                    "common.cancel",
                    ButtonVariant::Secondary,
                )),
            ZapPhase::Paying => column
                .child(amount)
                .child(note(tr(lang, "zap.paying"), TEXT_SECONDARY)),
            ZapPhase::Confirmed => column
                .child(div().text_base().font_weight(FontWeight::BOLD).child(tf(
                    lang,
                    "zap.sent",
                    &[&sats],
                )))
                .child(close(ButtonVariant::Primary)),
            ZapPhase::Unconfirmed => column
                .child(amount)
                .child(note(tr(lang, "zap.unconfirmed"), TEXT_SECONDARY))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(discard(
                            "zap-again",
                            "zap.again",
                            ButtonVariant::Destructive,
                        ))
                        .child(close(ButtonVariant::Primary)),
                ),
            ZapPhase::AwaitingPayment | ZapPhase::Failed(_) => {
                let invoice = payment
                    .prepared
                    .as_ref()
                    .map(|prepared| prepared.invoice.bolt11.clone())
                    .unwrap_or_default();
                let link = format!("lightning:{invoice}");
                let observable = payment
                    .prepared
                    .as_ref()
                    .is_some_and(|prepared| prepared.is_observable());
                let scan_hint = if observable {
                    "zap.scan"
                } else {
                    "zap.scan_only"
                };
                let private = payment
                    .prepared
                    .as_ref()
                    .is_some_and(|prepared| prepared.receipt_pubkey.is_none());
                column
                    .child(amount)
                    .children(payment.qr.clone().map(|qr| {
                        div()
                            .p_2()
                            .rounded_lg()
                            .bg(rgb(0xffffff))
                            .child(img(qr).size(px(248.0)))
                    }))
                    .child(note(tr(lang, scan_hint), TEXT_SECONDARY).text_center())
                    .when(private, |el| {
                        el.child(note(tr(lang, "zap.private"), TEXT_MUTED).text_center())
                    })
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(action_button(
                                "zap-copy",
                                tr(lang, "zap.copy"),
                                ButtonVariant::Secondary,
                                cx.listener(move |this, _, _, cx| {
                                    let notice = tr(this.settings.language, "zap.copied");
                                    this.copy_text_to_clipboard(invoice.clone(), notice, cx);
                                }),
                            ))
                            .child(action_button(
                                "zap-open-wallet",
                                tr(lang, "zap.open_wallet"),
                                ButtonVariant::Secondary,
                                move |_, _, cx| cx.open_url(&link),
                            ))
                            .child(discard(
                                "zap-other",
                                "zap.other_amount",
                                ButtonVariant::Ghost,
                            )),
                    )
                    .when(self.zaps.wallet.is_none(), |el| {
                        el.child(
                            div()
                                .id("zap-setup-wallet")
                                .cursor_pointer()
                                .text_xs()
                                .text_color(rgb(accent::text()))
                                .hover(|s| s.underline())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_settings_at(SettingsTab::Wallet, cx);
                                }))
                                .child(tr(lang, "zap.setup_wallet")),
                        )
                    })
            }
        }
        .into_any_element()
    }
}
