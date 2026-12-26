use super::*;
use crate::accent;

impl NosTubeApp {
    fn render_delivery_queue_overlay(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let ops = self.community.delivery.all_operations();
        let (_, _, confirmed_count) = self.community.delivery.summary();

        let mut rows: Vec<AnyElement> = Vec::with_capacity(ops.len());
        for (idx, op) in ops.into_iter().enumerate() {
            let action_label = if op.key.starts_with("follow:") {
                tr(lang, "delivery.action.follow")
            } else if op.key.starts_with("react:") {
                tr(lang, "delivery.action.reaction")
            } else if op.key.starts_with("comment:") {
                tr(lang, "delivery.action.comment")
            } else if op.key.starts_with("chat:") {
                tr(lang, "delivery.action.live_chat")
            } else if op.key.starts_with("playlist:") {
                tr(lang, "delivery.action.playlist")
            } else if op.key.starts_with("report:") {
                tr(lang, "delivery.action.report")
            } else {
                tr(lang, "delivery.action.other")
            };
            let (phase_label, phase_color) = match &op.phase {
                OperationPhase::Signing => (tr(lang, "delivery.signing"), rgb(accent::text())),
                OperationPhase::Sending => (tr(lang, "delivery.sending"), rgb(accent::text())),
                OperationPhase::Confirmed => (tr(lang, "delivery.confirmed"), rgb(0x86efac)),
                OperationPhase::PartialFailure => (tr(lang, "delivery.partial"), rgb(0xfbbf24)),
                OperationPhase::Failed => (tr(lang, "delivery.failed"), rgb(0xfca5a5)),
                OperationPhase::Rejected { .. } => (tr(lang, "delivery.rejected"), rgb(0xfca5a5)),
                OperationPhase::Timeout => (tr(lang, "delivery.timeout"), rgb(0xfca5a5)),
                OperationPhase::Cancelled => (tr(lang, "common.cancel"), rgb(TEXT_MUTED)),
            };
            let in_flight = matches!(op.phase, OperationPhase::Signing | OperationPhase::Sending);
            let done_relays = op.relays.iter().filter(|r| r.state.is_confirmed()).count();
            let total_relays = op.relays.len();
            let can_retry = op.unresolved_count() > 0 && op.signed_event.is_some() && !in_flight;
            let key_retry = op.key.clone();
            let key_dismiss = op.key.clone();

            let mut relay_lines: Vec<AnyElement> = Vec::with_capacity(op.relays.len());
            for relay in &op.relays {
                let host = relay
                    .relay_url
                    .trim_start_matches("wss://")
                    .trim_start_matches("ws://")
                    .trim_end_matches('/');
                let (dot_color, status_text) = match &relay.state {
                    RelayDeliveryState::Pending => (rgb(accent::text()), "…".to_string()),
                    RelayDeliveryState::Confirmed => (rgb(0x22c55e), "OK".to_string()),
                    RelayDeliveryState::Timeout => (rgb(0xf59e0b), "Timeout".to_string()),
                    RelayDeliveryState::Rejected { reason }
                    | RelayDeliveryState::Failed { reason } => {
                        (rgb(0xef4444), truncate_chars(reason, 28))
                    }
                };
                relay_lines.push(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .text_xs()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1p5()
                                .min_w_0()
                                .flex_1()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .size(px(6.0))
                                        .rounded_full()
                                        .bg(dot_color),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child(host.to_string()),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(rgb(TEXT_MUTED))
                                .child(status_text),
                        )
                        .into_any_element(),
                );
            }

            rows.push(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .p_2p5()
                    .rounded_md()
                    .bg(rgb(BG_CARD))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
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
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(action_label),
                                    )
                                    .child(
                                        div().text_xs().text_color(phase_color).child(phase_label),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .when(can_retry, |el| {
                                        el.child(
                                            div()
                                                .id(("delivery-retry", idx))
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(rgb(BG_BUTTON))
                                                .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                                .cursor_pointer()
                                                .text_xs()
                                                .text_color(rgb(accent::text()))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.retry_delivery_operation(
                                                        key_retry.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child(tr(lang, "delivery.retry")),
                                        )
                                    })
                                    .when(!in_flight, |el| {
                                        el.child(
                                            div()
                                                .id(("delivery-dismiss", idx))
                                                .p_0p5()
                                                .rounded_sm()
                                                .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                                .cursor_pointer()
                                                .text_color(rgb(TEXT_MUTED))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.community.delivery.dismiss(&key_dismiss);
                                                    if this.community.delivery.is_empty() {
                                                        this.delivery_panel_open = false;
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(crate::icons::icon(
                                                    crate::icons::Icon::X,
                                                    12.0,
                                                )),
                                        )
                                    }),
                            ),
                    )
                    .when(total_relays > 0, |el| {
                        let done_s = done_relays.to_string();
                        let total_s = total_relays.to_string();
                        el.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(tf(
                                    lang,
                                    "delivery.relays_confirmed",
                                    &[&done_s, &total_s],
                                )))
                                .children(relay_lines),
                        )
                    })
                    .into_any_element(),
            );
        }

        div()
            .id("delivery-queue-popover")
            .absolute()
            .top(px(46.0))
            .right(px(14.0))
            .w(px(340.0))
            .max_h(px(420.0))
            .rounded_xl()
            .bg(rgb(BG_ELEVATED))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .shadow_lg()
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(tr(lang, "delivery.queue_title")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .when(confirmed_count > 0, |el| {
                                el.child(
                                    div()
                                        .id("delivery-clear-done")
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.community.delivery.dismiss_confirmed();
                                            if this.community.delivery.is_empty() {
                                                this.delivery_panel_open = false;
                                            }
                                            cx.notify();
                                        }))
                                        .child(tr(lang, "delivery.clear_done")),
                                )
                            })
                            .child(
                                div()
                                    .id("delivery-close-btn")
                                    .p_0p5()
                                    .rounded_sm()
                                    .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                    .cursor_pointer()
                                    .text_color(rgb(TEXT_MUTED))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.delivery_panel_open = false;
                                        cx.notify();
                                    }))
                                    .child(crate::icons::icon(crate::icons::Icon::X, 13.0)),
                            ),
                    ),
            )
            .child(
                div()
                    .id("delivery-queue-scroll")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .p_2p5()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(rows),
            )
            .into_any_element()
    }

    /// Overlay dialogs for Trust Warning, NIP-56 Report, Clear History, and Contact Import.
    /// Whether [`Self::render_community_overlays`] shows anything.
    pub(crate) fn community_overlay_open(&self) -> bool {
        (self.delivery_panel_open && !self.community.delivery.is_empty())
            || self.community.trust_warning_open
            || self.community.clear_history_dialog_open
            || self.community.report_dialog_target.is_some()
            || self.community.contact_import.is_some()
            || self.shortcuts_open
            || self.update_dialog_open()
            || self.zaps.dialog.is_some()
            || self.library.dialog.is_some()
            || self.cast_dialog_open()
            || self.share_dialog_open()
    }

    pub(crate) fn render_community_overlays(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let lang = self.settings.language;
        let mut out = Vec::new();
        out.extend(self.render_zap_dialog(cx));
        out.extend(self.render_library_dialog(cx));
        out.extend(self.render_cast_dialog(cx));
        out.extend(self.render_share_dialog(cx));

        if self.delivery_panel_open && !self.community.delivery.is_empty() {
            out.push(self.render_delivery_queue_overlay(cx));
        }

        if self.community.trust_warning_open {
            out.push(
                div()
                    .id("trust-warning-backdrop")
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x000000aa))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(px(420.0))
                            .p_5()
                            .rounded_lg()
                            .bg(rgb(BG_ELEVATED))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(tr(lang, "trust.warning_title")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child(tr(lang, "trust.warning_body")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .justify_end()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("trust-disable-confirm")
                                            .px_3()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(rgb(BG_BUTTON))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .cursor_pointer()
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.community.trust_config.confirm_disable();
                                                this.community.trust_warning_open = false;
                                                this.community.save_persisted();
                                                cx.notify();
                                            }))
                                            .child(tr(lang, "trust.disable_confirm")),
                                    )
                                    .child(
                                        div()
                                            .id("trust-keep-on")
                                            .px_3()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(rgb(accent::fill()))
                                            .cursor_pointer()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(accent::on_fill()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.community.trust_config.cancel_disable();
                                                this.community.trust_warning_open = false;
                                                cx.notify();
                                            }))
                                            .child(tr(lang, "trust.keep_on")),
                                    ),
                            ),
                    )
                    .into_any_element(),
            );
        }

        if self.community.clear_history_dialog_open {
            out.push(
                div()
                    .id("clear-history-backdrop")
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x000000aa))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(px(380.0))
                            .p_5()
                            .rounded_lg()
                            .bg(rgb(BG_ELEVATED))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(tr(lang, "library.clear_confirm_title")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child(tr(lang, "library.clear_confirm_body")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .justify_end()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("clear-hist-cancel")
                                            .px_3()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(rgb(BG_BUTTON))
                                            .cursor_pointer()
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.community.clear_history_dialog_open = false;
                                                cx.notify();
                                            }))
                                            .child(tr(lang, "common.cancel")),
                                    )
                                    .child(
                                        div()
                                            .id("clear-hist-confirm")
                                            .px_3()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(rgba(0xef444455))
                                            .cursor_pointer()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let _ = this.history.clear_and_save();
                                                this.community.clear_history_dialog_open = false;
                                                cx.notify();
                                            }))
                                            .child(tr(lang, "common.confirm")),
                                    ),
                            ),
                    )
                    .into_any_element(),
            );
        }

        if self.community.report_dialog_target.is_some() {
            let mut reason_btns = Vec::new();
            for (idx, reason) in ReportReason::ALL.iter().copied().enumerate() {
                let active = self.community.report_dialog_reason == reason;
                reason_btns.push(
                    div()
                        .id(("report-reason", idx))
                        .px_2p5()
                        .py_1()
                        .rounded_md()
                        .bg(if active {
                            rgba(accent::tint(0x36))
                        } else {
                            rgb(BG_BUTTON)
                        })
                        .border_1()
                        .border_color(if active {
                            rgb(accent::border())
                        } else {
                            rgb(BORDER_SUBTLE)
                        })
                        .cursor_pointer()
                        .text_xs()
                        .text_color(rgb(TEXT_PRIMARY))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.community.report_dialog_reason = reason;
                            cx.notify();
                        }))
                        .child(reason.as_nip56_str())
                        .into_any_element(),
                );
            }
            out.push(
                div()
                    .id("report-dialog-backdrop")
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x000000aa))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(px(420.0))
                            .p_5()
                            .rounded_lg()
                            .bg(rgb(BG_ELEVATED))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(tr(lang, "mod.report_title")),
                            )
                            .child(div().flex().flex_wrap().gap_1p5().children(reason_btns))
                            .when(self.community.report_dialog_reason.is_illegal(), |el| {
                                el.child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(0xfca5a5))
                                        .child(tr(lang, "mod.report_illegal_hint")),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .justify_end()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("report-cancel")
                                            .px_3()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(rgb(BG_BUTTON))
                                            .cursor_pointer()
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.community.report_dialog_target = None;
                                                cx.notify();
                                            }))
                                            .child(tr(lang, "common.cancel")),
                                    )
                                    .child(
                                        div()
                                            .id("report-submit")
                                            .px_3()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(rgba(0xef444455))
                                            .cursor_pointer()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.submit_report(cx);
                                            }))
                                            .child(tr(lang, "mod.report_confirm")),
                                    ),
                            ),
                    )
                    .into_any_element(),
            );
        }

        if let Some(preview) = &self.community.contact_import {
            let selected_count = preview
                .candidates
                .iter()
                .filter(|c| c.selected && !c.already_followed)
                .count()
                .to_string();
            let mut rows = Vec::new();
            for (idx, c) in preview.candidates.iter().take(40).enumerate() {
                let pk = c.pubkey.clone();
                let next_sel = !c.selected;
                rows.push(
                    div()
                        .id(("ci-row", idx))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .p_1p5()
                        .rounded_sm()
                        .bg(rgba(0xffffff08))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(p) = &mut this.community.contact_import {
                                p.set_selected(&pk, next_sel);
                            }
                            cx.notify();
                        }))
                        .child(self.profile_identity(&c.pubkey, None, 32.))
                        .child({
                            // Already-followed contacts show as checked and locked.
                            let pk = c.pubkey.clone();
                            crate::ui_controls::checkbox(
                                ("ci-check", idx),
                                c.selected || c.already_followed,
                                c.already_followed,
                                None,
                                None,
                                cx.listener(move |this, _, _, cx| {
                                    // The row toggles too; handle it once, here.
                                    cx.stop_propagation();
                                    if let Some(p) = &mut this.community.contact_import {
                                        p.set_selected(&pk, next_sel);
                                    }
                                    cx.notify();
                                }),
                            )
                        })
                        .into_any_element(),
                );
            }
            out.push(
                div()
                    .id("contact-import-backdrop")
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x000000aa))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(px(420.0))
                            .max_h(px(520.0))
                            .p_5()
                            .rounded_lg()
                            .bg(rgb(BG_ELEVATED))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(tr(lang, "subs.import_title")),
                            )
                            .child(
                                div()
                                    .id("ci-scroll")
                                    .flex_1()
                                    .min_h(px(120.0))
                                    .max_h(px(300.0))
                                    .overflow_y_scroll()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .children(rows),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .justify_end()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("ci-cancel")
                                            .px_3()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(rgb(BG_BUTTON))
                                            .cursor_pointer()
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(p) = &mut this.community.contact_import
                                                {
                                                    p.cancel();
                                                }
                                                this.community.contact_import = None;
                                                cx.notify();
                                            }))
                                            .child(tr(lang, "common.cancel")),
                                    )
                                    .child(
                                        div()
                                            .id("ci-apply")
                                            .px_3()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(rgb(accent::fill()))
                                            .cursor_pointer()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(accent::on_fill()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.apply_contact_import(cx);
                                            }))
                                            .child(tf(
                                                lang,
                                                "subs.import_apply",
                                                &[&selected_count],
                                            )),
                                    ),
                            ),
                    )
                    .into_any_element(),
            );
        }

        if self.shortcuts_open {
            out.push(self.render_shortcuts_overlay(cx));
        }
        out.extend(self.render_update_dialog(cx));

        out
    }
}
