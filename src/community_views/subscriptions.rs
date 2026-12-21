use super::*;

impl NosTubeApp {
    pub(crate) fn open_subscriptions_view(&mut self, cx: &mut Context<Self>) {
        self.main_view_mode = MainViewMode::Subscriptions;
        self.read_local_account(cx);
        self.community.active_input = ActiveCommunityInput::None;
        if self.session_state.scope.pubkey().is_some()
            && self.community.subscriptions.items.is_empty()
            && !self.community.follows.followed_pubkeys.is_empty()
        {
            self.load_subscriptions_feed(cx);
        }
        cx.notify();
    }

    pub(crate) fn load_subscriptions_feed(&mut self, cx: &mut Context<Self>) {
        let ticket = self.session_state.current_ticket();
        self.update_sync();
        self.read_local_account(cx);
        let followed = self.community.follows.followed_pubkeys.clone();
        if followed.is_empty() {
            return;
        }
        let relays = self
            .session_state
            .relay_plan(&self.settings.relays)
            .read_relays;
        let blossom = self.settings.active_blossom_servers();
        self.community.subs_feed_loading = true;
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let res = fetch_subscriptions_videos_simple(followed, relays, blossom).await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if !this.session_state.is_current(&ticket) {
                    return;
                }
                this.community.subs_feed_loading = false;
                match res {
                    Ok(items) => {
                        if crate::local_relay::store().is_some() {
                            this.read_local_account(cx);
                            cx.notify();
                            return;
                        }
                        this.community.index_videos(&items);
                        this.community.subscriptions.apply_if_current(
                            &this.session_state,
                            &ticket,
                            SubscriptionsPageResult {
                                relay_url: "relays".to_string(),
                                items,
                                next_until: None,
                                exhausted: true,
                                error: None,
                            },
                            &this.community.moderation_policy,
                        );
                        let visible = this.community.subscriptions.items.clone();
                        this.enqueue_video_thumbnails(&visible);
                    }
                    Err(err) => {
                        this.community.subscriptions.apply_if_current(
                            &this.session_state,
                            &ticket,
                            SubscriptionsPageResult {
                                relay_url: "relays".to_string(),
                                items: Vec::new(),
                                next_until: None,
                                exhausted: true,
                                error: Some(err),
                            },
                            &this.community.moderation_policy,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn render_subscriptions_view(
        &self,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let is_guest = self.session_state.scope.pubkey().is_none();
        let status_label = match &self.community.follows.status {
            FollowsStatus::Guest => tr(lang, "subs.guest_hint").to_string(),
            FollowsStatus::Unknown => tr(lang, "subs.unknown").to_string(),
            FollowsStatus::Loading => tr(lang, "subs.loading").to_string(),
            FollowsStatus::Empty => tr(lang, "subs.empty").to_string(),
            FollowsStatus::Loaded => {
                let c = self.community.follows.channels.len().to_string();
                tf(lang, "subs.channels_heading", &[&c])
            }
            FollowsStatus::Error(err) => format!("{} ({err})", tr(lang, "subs.error")),
        };

        let mut channel_rows = Vec::new();
        for (idx, ch) in self.community.follows.channels.iter().enumerate() {
            let pk = ch.pubkey.clone();
            channel_rows.push(
                div()
                    .id(("sub-channel", idx))
                    .flex_shrink_0()
                    .p_2()
                    .rounded_md()
                    .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_author(pk.clone(), vec![], false, cx);
                    }))
                    .child(self.profile_identity(&ch.pubkey, ch.display_name.as_deref(), 34.))
                    .into_any_element(),
            );
        }

        let channel_width = (width * 0.26).clamp(168., 236.);
        let available = (width - channel_width - 56.).max(120.);
        let (card_width, _) = crate::grid_card_width(available, 260., 16., 5);
        let mut video_rows = Vec::new();
        let queue = ActiveQueue::Related {
            videos: self.community.subscriptions.items.clone(),
        };
        for (idx, video) in self.community.subscriptions.items.iter().enumerate() {
            let is_current = self
                .selected_video
                .as_ref()
                .is_some_and(|v| v.id == video.id);
            video_rows.push(self.render_grid_card(
                "sub-video-row",
                idx,
                video,
                is_current,
                queue.clone(),
                true,
                card_width.min(available),
                cx,
            ));
        }

        div()
            .id("subscriptions-view")
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(rgb(BG_SIDEBAR))
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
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
                            .child(tr(lang, "subs.title")),
                    )
                    .when(!is_guest, |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_row()
                                .gap_2()
                                .child(
                                    div()
                                        .id("subs-import-btn")
                                        .px_3()
                                        .py_1()
                                        .rounded_md()
                                        .bg(rgb(BG_BUTTON))
                                        .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                        .border_1()
                                        .border_color(rgb(BORDER_SUBTLE))
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.start_contact_import(cx);
                                        }))
                                        .child(tr(lang, "subs.import_contacts")),
                                )
                                .child(
                                    div()
                                        .id("subs-refresh-btn")
                                        .px_3()
                                        .py_1()
                                        .rounded_md()
                                        .bg(rgb(BG_BUTTON))
                                        .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                        .border_1()
                                        .border_color(rgb(BORDER_SUBTLE))
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.load_subscriptions_feed(cx);
                                        }))
                                        .child(tr(lang, "common.refresh")),
                                ),
                        )
                    }),
            )
            .when(channel_rows.is_empty(), |el| {
                el.child(
                    div()
                        .text_sm()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(status_label.clone()),
                )
            })
            .when(is_guest, |el| {
                el.child(
                    div()
                        .id("subs-signin-btn")
                        .w(px(160.0))
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .bg(rgb(ACCENT_VIOLET))
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_PRIMARY))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_login_panel_for(Some(LoginReason::Subscriptions), cx);
                        }))
                        .child(tr(lang, "common.sign_in")),
                )
            })
            .when(!channel_rows.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .gap_4()
                        .child(
                            div()
                                .w(px(channel_width))
                                .flex_shrink_0()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .pr_3()
                                .border_r_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(status_label),
                                )
                                .child(
                                    div()
                                        .id("sub-channels")
                                        .flex()
                                        .flex_col()
                                        .flex_1()
                                        .min_h_0()
                                        .overflow_y_scroll()
                                        .children(channel_rows),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap_2()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(tr(lang, "subs.feed_heading")),
                                )
                                .child(
                                    if self.community.subs_feed_loading && video_rows.is_empty() {
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(tr(lang, "common.loading"))
                                            .into_any_element()
                                    } else if video_rows.is_empty() {
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(tr(lang, "subs.feed_empty"))
                                            .into_any_element()
                                    } else {
                                        div()
                                            .id("sub-videos")
                                            .flex_1()
                                            .min_h_0()
                                            .overflow_y_scroll()
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap_4()
                                                    .children(video_rows),
                                            )
                                            .into_any_element()
                                    },
                                ),
                        ),
                )
            })
            .into_any_element()
    }
}
