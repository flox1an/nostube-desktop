use crate::accent;
use crate::*;

impl NosTubeApp {
    fn render_overlay_button<F>(
        &self,
        id: &'static str,
        label: &str,
        primary: bool,
        danger: bool,
        on_click: F,
        cx: &mut Context<Self>,
    ) -> AnyElement
    where
        F: Fn(&mut Self, &mut Context<Self>) + 'static,
    {
        let (bg, bg_hover, border, text) = if primary {
            (
                rgb(accent::fill()),
                rgb(accent::hover()),
                rgb(accent::fill()),
                rgb(accent::on_fill()),
            )
        } else if danger {
            (
                rgba(0xf871711a),
                rgba(0xf8717130),
                rgba(0xf8717155),
                rgb(TEXT_ERROR),
            )
        } else {
            (
                rgb(BG_BUTTON),
                rgb(BG_BUTTON_HOVER),
                rgb(BORDER_SUBTLE),
                rgb(TEXT_PRIMARY),
            )
        };
        div()
            .id(id)
            .px_3()
            .py_2()
            .rounded_md()
            .bg(bg)
            .hover(move |s| s.bg(bg_hover))
            .border_1()
            .border_color(border)
            .cursor_pointer()
            .text_xs()
            .font_weight(if primary {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(text)
            .on_click(cx.listener(move |this, _, _, cx| on_click(this, cx)))
            .child(label.to_string())
            .into_any_element()
    }

    fn render_login_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let qr_element: AnyElement = if let Some(qr) = &self.login_qr {
            div()
                .flex()
                .items_center()
                .justify_center()
                .p_2()
                .rounded_xl()
                .bg(rgb(0xffffff))
                .child(img(qr.clone()).w(px(260.0)).h(px(260.0)))
                .into_any_element()
        } else {
            div()
                .size(px(276.0))
                .rounded_xl()
                .bg(rgb(0xffffff))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(0x444455))
                .child(if matches!(self.login_phase, LoginPhase::Waiting) {
                    tr(lang, "login.qr_generating")
                } else {
                    tr(lang, "login.qr_missing")
                })
                .into_any_element()
        };

        let status_element: AnyElement = match &self.login_phase {
            LoginPhase::Waiting => div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(div().size(px(8.0)).rounded_full().bg(rgb(accent::fill())))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(accent::text()))
                        .child(tr(lang, "login.waiting")),
                )
                .into_any_element(),
            LoginPhase::Expired => div()
                .text_xs()
                .text_center()
                .text_color(rgb(TEXT_ERROR))
                .child(tr(lang, "login.expired"))
                .into_any_element(),
            LoginPhase::Error(message) => div()
                .text_xs()
                .text_center()
                .text_color(rgb(TEXT_ERROR))
                .child(tf(lang, "login.error_prefix", &[message]))
                .into_any_element(),
            LoginPhase::Idle => div().into_any_element(),
        };

        let needs_new_qr = matches!(self.login_phase, LoginPhase::Expired | LoginPhase::Error(_));
        let can_copy = self.login_uri.is_some();

        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_4()
            .w(px(460.0))
            .p_5()
            .rounded_2xl()
            .bg(rgb(BG_ELEVATED))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .w_full()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(tr(lang, "login.title")),
                    )
                    .child(
                        div()
                            .id("login-close-btn")
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                            .cursor_pointer()
                            .text_sm()
                            .text_color(rgb(TEXT_MUTED))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_login_panel(cx);
                            }))
                            .child(icons::icon(icons::Icon::X, 14.0)),
                    ),
            )
            .when_some(self.login_reason, |el, reason| {
                let key = match reason {
                    LoginReason::Comment => "login.reason.comment",
                    LoginReason::Reaction => "login.reason.reaction",
                    LoginReason::LiveChat => "login.reason.live_chat",
                    LoginReason::Follow => "login.reason.follow",
                    LoginReason::Report => "login.reason.report",
                    LoginReason::Subscriptions => "login.reason.subscriptions",
                    LoginReason::Playlist => "login.reason.playlist",
                };
                el.child(
                    div()
                        .px_2p5()
                        .py_1()
                        .rounded_md()
                        .bg(rgba(accent::tint(0x24)))
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(accent::text()))
                        .child(tr(lang, key)),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .text_center()
                            .child(tr(lang, "login.qr_help")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .text_center()
                            .child(tr(lang, "login.compatible_apps")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .text_center()
                            .child(tr(lang, "login.key_safe")),
                    ),
            )
            .child(qr_element)
            .child(status_element)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .id("login-details-toggle")
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.login_details_open = !this.login_details_open;
                                cx.notify();
                            }))
                            .child(icons::icon(
                                if self.login_details_open {
                                    icons::Icon::ChevronDown
                                } else {
                                    icons::Icon::ChevronRight
                                },
                                12.0,
                            ))
                            .child(tr(lang, "login.details_toggle")),
                    )
                    .when(self.login_details_open, |el| {
                        el.child(
                            div()
                                .w_full()
                                .p_3()
                                .rounded_md()
                                .bg(rgb(BG_BUTTON))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(tr(lang, "login.details_body")),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .flex_wrap()
                    .gap_2()
                    .child(self.render_overlay_button(
                        "login-refresh-btn",
                        tr(lang, "login.new_qr"),
                        needs_new_qr,
                        false,
                        |this, cx| this.start_login_pairing(cx),
                        cx,
                    ))
                    .child(self.render_overlay_button(
                        "login-copy-btn",
                        if can_copy {
                            tr(lang, "login.copy_link")
                        } else {
                            tr(lang, "login.no_link")
                        },
                        false,
                        false,
                        |this, cx| this.copy_login_uri(cx),
                        cx,
                    ))
                    .child(self.render_overlay_button(
                        "login-cancel-btn",
                        tr(lang, "common.cancel"),
                        false,
                        false,
                        |this, cx| this.close_login_panel(cx),
                        cx,
                    )),
            )
            .into_any_element()
    }

    pub(crate) fn render_account_overlay(&self, cx: &mut Context<Self>) -> AnyElement {
        let card = if self.login_panel_open {
            self.render_login_card(cx)
        } else {
            let key = self.session_state.scope.pubkey().unwrap_or_default();
            self.render_account_card(key, cx)
        };
        div()
            .id("account-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x000000c4))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_account_overlays(cx);
                }),
            )
            .child(card)
            .into_any_element()
    }
}
