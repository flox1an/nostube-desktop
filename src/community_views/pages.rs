use super::*;
use crate::accent;

impl NosTubeApp {
    pub(crate) fn open_notifications_view(&mut self, cx: &mut Context<Self>) {
        self.main_view_mode = MainViewMode::Notifications;
        self.community.active_input = ActiveCommunityInput::None;
        cx.notify();
    }

    pub(crate) fn render_notifications_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let is_guest = self.session_state.scope.pubkey().is_none();
        let items = self.community.notifications.notifications();
        let mut rows = if is_guest {
            Vec::new()
        } else {
            self.render_channel_alerts(cx)
        };
        for (idx, item) in items.iter().enumerate() {
            let nid = item.id.clone();
            rows.push(
                div()
                    .id(("notif-row", idx))
                    .p_3()
                    .rounded_md()
                    .bg(if item.read {
                        rgb(BG_ELEVATED)
                    } else {
                        rgba(accent::tint(0x22))
                    })
                    .border_1()
                    .border_color(if item.read {
                        rgb(BORDER_SUBTLE)
                    } else {
                        rgb(accent::border())
                    })
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_notification_target(nid.clone(), cx);
                    }))
                    .child(self.profile_link("notif-author", &item.author_pubkey, None, 32., cx))
                    .child(
                        div()
                            .pl(px(38.))
                            .text_sm()
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(item.content.clone()),
                    )
                    .when(item.target_missing, |el| {
                        el.child(
                            div()
                                .pl(px(38.))
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(tr(lang, "notif.missing_target")),
                        )
                    })
                    .into_any_element(),
            );
        }

        div()
            .id("notifications-view")
            .max_w(px(840.))
            .mx_auto()
            .flex_1()
            .w_full()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.page_scroll_handles.notifications)
            .bg(rgb(BG_SIDEBAR))
            .p_5()
            .pb(self.mini_player_room(20.0))
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(tr(lang, "notif.title")),
                    )
                    .when(!rows.is_empty(), |el| {
                        el.child(
                            div()
                                .id("notif-mark-all")
                                .px_3()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(BG_BUTTON))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.community.notifications.mark_all_read();
                                    this.mark_channel_alerts_read();
                                    this.community.save_persisted();
                                    cx.notify();
                                }))
                                .child(tr(lang, "notif.mark_all_read")),
                        )
                    }),
            )
            .child(if is_guest {
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr(lang, "notif.guest_hint"))
                    .into_any_element()
            } else if rows.is_empty() {
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr(lang, "notif.empty"))
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(rows)
                    .into_any_element()
            })
            .into_any_element()
    }
}
