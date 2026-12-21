use super::*;

impl NosTubeApp {
    pub(crate) fn open_live_view(&mut self, cx: &mut Context<Self>) {
        self.main_view_mode = MainViewMode::Live;
        self.community.active_input = ActiveCommunityInput::None;
        self.load_live_streams_view(cx);
        cx.notify();
    }

    pub(crate) fn load_live_streams_view(&mut self, cx: &mut Context<Self>) {
        let sub_id = self.community.live_discovery.begin_initial_load();
        let relays = self
            .session_state
            .relay_plan(&self.settings.relays)
            .read_relays;
        let now = now_unix_secs();

        // Step 1: Show cached kind 30311 events from the local Nostr relay immediately.
        let (cache_tx, cache_rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let filter = crate::live::discovery::build_live_discovery_filter(now);
            let cached = crate::local_relay::cached(filter).await;
            let _ = cache_tx.send(cached);
        });
        cx.spawn(async move |this, cx| {
            let Ok(cached) = cache_rx.await else {
                return;
            };
            if cached.is_empty() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let now = now_unix_secs();
                this.community.live_discovery.ingest_events(
                    sub_id,
                    &cached,
                    now,
                    &this.community.moderation_policy,
                    &this.community.mutes,
                );
                this.community.live_discovery.finish_initial_load(
                    sub_id,
                    now,
                    &this.community.moderation_policy,
                    &this.community.mutes,
                );
                cx.notify();
            });
        })
        .detach();

        // Step 2: Refresh from remote relays immediately afterwards (fetch_filters_once ingests into local_relay).
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let res = fetch_live_streams(relays, now).await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let now = now_unix_secs();
                match res {
                    Ok(events) => {
                        this.community.live_discovery.ingest_events(
                            sub_id,
                            &events,
                            now,
                            &this.community.moderation_policy,
                            &this.community.mutes,
                        );
                        this.community.live_discovery.finish_initial_load(
                            sub_id,
                            now,
                            &this.community.moderation_policy,
                            &this.community.mutes,
                        );
                    }
                    Err(err) => {
                        // Keep cached streams visible if the remote refresh fails.
                        if matches!(
                            this.community.live_discovery.phase(),
                            crate::live::discovery::LiveDiscoveryPhase::LoadingInitial
                        ) {
                            this.community.live_discovery.mark_total_failure(err);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn open_live_stream(&mut self, stream: LiveStream, cx: &mut Context<Self>) {
        let lang = self.settings.language;
        match self.community.live_playback.open_live(&stream) {
            Ok(plan) => {
                let direct_url = plan.direct_url.clone();
                self.save_current_history();
                if let Some(old_frame) = self.current_frame.take() {
                    self.stale_frames.push(old_frame);
                }
                self.eof_advanced = false;
                self.last_video_load = Instant::now();
                self.selected_video = None;

                let current_state = self.player.state();
                self.playback = PlaybackState {
                    buffering: true,
                    position: 0.0,
                    duration: 0.0,
                    volume: if current_state.volume > 0.0 || current_state.muted {
                        current_state.volume
                    } else {
                        100.0
                    },
                    speed: if current_state.speed > 0.0 {
                        current_state.speed
                    } else {
                        1.0
                    },
                    muted: current_state.muted,
                    sub_visible: current_state.sub_visible,
                    has_subtitles: false,
                    eof: false,
                    status_text: tr(lang, "player.connecting").to_string(),
                    current_url: Some(direct_url.clone()),
                    ..Default::default()
                };

                // Load directly into mpv, bypassing video_proxy and MediaCache so HLS segments are never cached.
                self.player.load_urls(vec![direct_url], Vec::new(), 0.0);
                self.community.active_live_stream = Some(stream.clone());
                self.load_live_chat_for_stream(stream.address.clone(), None, cx);
                self.main_view_mode = MainViewMode::Player;
                self.show_info_sidebar = true;
                self.right_sidebar_tab = RightSidebarTab::Chat;
                self.note_user_activity();
                let title = truncate_chars(&stream.title, 40);
                self.set_notice(format!("LIVE: {title}"), cx);
            }
            Err(err) => {
                let msg = match err {
                    crate::live::playback::LivePlaybackError::StreamEndedNoRecording => {
                        tr(lang, "live.no_recording").to_string()
                    }
                    other => other.to_string(),
                };
                self.set_notice(msg, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn load_live_chat_for_stream(
        &mut self,
        stream_address: String,
        until: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        let sub_id = self.community.live_chat.open_stream(stream_address.clone());
        let relays = self
            .session_state
            .relay_plan(&self.settings.relays)
            .read_relays;
        self.community.live_chat_loading = true;
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let res = fetch_live_chat(stream_address, until, relays).await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.community.live_chat_loading = false;
                if let Ok(events) = res {
                    let blocked = this
                        .community
                        .moderation_policy
                        .self_reported_illegal_pubkeys
                        .clone();
                    this.community.live_chat.ingest_events(
                        sub_id,
                        &events,
                        now_unix_secs(),
                        &this.community.mutes,
                        &blocked,
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn render_live_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let now = now_unix_secs();
        let groups = self.community.live_discovery.groups(
            now,
            &self.community.moderation_policy,
            &self.community.mutes,
        );
        let filter = self.live_status_filter;
        let filter_options = [
            (LiveStatusFilter::Live, "live.now", groups.live_now.len()),
            (
                LiveStatusFilter::Planned,
                "live.planned",
                groups.planned.len(),
            ),
            (LiveStatusFilter::Ended, "live.ended", groups.ended.len()),
        ];
        let filter_label = |f: LiveStatusFilter| {
            let (_, key, count) = filter_options.iter().find(|(o, _, _)| *o == f).unwrap();
            tf(lang, key, &[&count.to_string()])
        };
        let current_label = filter_label(filter);
        let streams: Vec<LiveStream> = match filter {
            LiveStatusFilter::Live => groups.live_now,
            LiveStatusFilter::Planned => groups.planned,
            LiveStatusFilter::Ended => groups.ended,
        }
        .into_iter()
        // Hide streams hosted or published by muted authors.
        .filter(|s| {
            !self.community.mutes.is_muted(&s.host_pubkey)
                && !self.community.mutes.is_muted(&s.publisher_pubkey)
        })
        .collect();

        let render_group = |id_prefix: &'static str, streams: Vec<LiveStream>| {
            let mut cards = Vec::new();
            for (idx, stream) in streams.into_iter().enumerate() {
                let is_live_now = matches!(stream.status, LiveStreamStatus::Live);
                let st_badge = match stream.status {
                    LiveStreamStatus::Live => format!("● {}", tr(lang, "live.badge")),
                    LiveStreamStatus::Stale => tr(lang, "live.stale").to_string(),
                    LiveStreamStatus::Planned => "PLANNED".to_string(),
                    LiveStreamStatus::Ended => "ENDED".to_string(),
                };
                let title = if stream.title.trim().is_empty() {
                    tr(lang, "live.untitled").to_string()
                } else {
                    truncate_chars(&stream.title, 72)
                };
                let thumb = self.image(
                    crate::ImageKind::Poster,
                    stream.image_url.as_deref(),
                    &stream.host_pubkey,
                );
                let viewers_label = stream.viewers.filter(|&v| v > 0).map(|v| v.to_string());
                let host = self.profile_identity(&stream.host_pubkey, None, 22.);
                let stream_click = stream.clone();
                cards.push(
                    div()
                        .id((id_prefix, idx))
                        .w(px(292.0))
                        .flex_shrink_0()
                        .rounded_xl()
                        .overflow_hidden()
                        .bg(rgb(BG_CARD))
                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_live_stream(stream_click.clone(), cx);
                        }))
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .h(px(164.0))
                                .bg(rgb(0x0b0b10))
                                .overflow_hidden()
                                .children(thumb.observer)
                                .child(if let Some(image) = thumb.loaded {
                                    img(image)
                                        .size_full()
                                        .object_fit(ObjectFit::Cover)
                                        .into_any_element()
                                } else {
                                    div()
                                        .size_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(if is_live_now {
                                            rgba(0xfca5a566)
                                        } else {
                                            rgb(TEXT_MUTED)
                                        })
                                        .child(crate::icons::icon(crate::icons::Icon::Radio, 32.0))
                                        .into_any_element()
                                })
                                .child(
                                    div()
                                        .absolute()
                                        .top(px(8.0))
                                        .left(px(8.0))
                                        .px_2()
                                        .py_0p5()
                                        .rounded_md()
                                        .bg(if is_live_now {
                                            rgba(0xdc2626dd)
                                        } else {
                                            rgba(0x000000cc)
                                        })
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if is_live_now {
                                            rgb(0xffffff)
                                        } else {
                                            rgb(TEXT_SECONDARY)
                                        })
                                        .child(st_badge),
                                )
                                .when_some(viewers_label, |el, label| {
                                    el.child(
                                        div()
                                            .absolute()
                                            .bottom(px(8.0))
                                            .right(px(8.0))
                                            .px_2()
                                            .py_0p5()
                                            .rounded_md()
                                            .bg(rgba(0x000000cc))
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(0xffffff))
                                            .child(label),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .p_3()
                                .child(
                                    div()
                                        .min_h(px(36.0))
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .line_clamp(2)
                                        .child(title),
                                )
                                .child(host),
                        )
                        .into_any_element(),
                );
            }
            div().flex().flex_wrap().gap_4().children(cards)
        };

        let menu_items: Vec<AnyElement> = filter_options
            .iter()
            .enumerate()
            .map(|(idx, (option, _, _))| {
                let option = *option;
                let active = option == filter;
                crate::components::popup_menu_item(
                    ("live-filter-option", idx),
                    filter_label(option),
                    active,
                    cx.listener(move |this, _, _, cx| {
                        this.live_status_filter = option;
                        this.live_filter_open = false;
                        cx.notify();
                    }),
                )
            })
            .collect();

        let filter_dropdown = div()
            .relative()
            .child(
                div()
                    .id("live-filter-toggle")
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(BG_BUTTON))
                    .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .cursor_pointer()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .text_color(rgb(TEXT_PRIMARY))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.live_filter_open = !this.live_filter_open;
                        cx.notify();
                    }))
                    .child(current_label)
                    .child(crate::icons::icon(crate::icons::Icon::ChevronDown, 12.0)),
            )
            .when(self.live_filter_open, |el| {
                el.child(crate::components::popup_menu(
                    "live-filter-menu",
                    crate::components::MenuPlacement::Below,
                    180.0,
                    Some(Box::new(cx.listener(|this, _, _, cx| {
                        this.live_filter_open = false;
                        cx.notify();
                    }))),
                    menu_items,
                ))
            });

        div()
            .id("live-streams-scroll")
            .flex_1()
            .w_full()
            .h_full()
            .overflow_y_scroll()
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
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(tr(lang, "live.title")),
                            )
                            .child(filter_dropdown),
                    )
                    .child(
                        div()
                            .id("live-refresh-btn")
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(BG_BUTTON))
                            .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1p5()
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.load_live_streams_view(cx);
                            }))
                            .child(crate::icons::icon(crate::icons::Icon::RefreshCw, 12.0))
                            .child(tr(lang, "common.refresh")),
                    ),
            )
            .when(streams.is_empty(), |el| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child(tr(lang, "live.empty")),
                )
            })
            .when(!streams.is_empty(), |el| {
                el.child(render_group("live-card", streams))
            })
            .into_any_element()
    }

    pub(crate) fn render_live_chat_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let chat_draft = self
            .session_state
            .scope
            .pubkey()
            .map(|pk| {
                self.community
                    .live_chat_drafts
                    .get_draft(&crate::live::chat::LiveChatDraftKey {
                        owner_pubkey: pk.to_string(),
                        stream_address: self.community.live_chat.stream_address.clone(),
                    })
                    .to_string()
            })
            .unwrap_or_default();

        let mut chat_rows = Vec::new();
        for msg in self
            .community
            .live_chat
            .messages
            .iter()
            .rev()
            .take(60)
            .rev()
        {
            let is_zap = msg.zap_amount_sats.is_some();
            let has_text = !msg.content.trim().is_empty();
            chat_rows.push(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .py_2()
                    .flex_shrink_0()
                    .when(is_zap, |el| {
                        el.px_2()
                            .rounded_md()
                            .bg(rgba(0xf59e0b1a))
                            .border_l_2()
                            .border_color(rgb(0xf59e0b))
                            .border_b_1()
                            .border_color(rgba(0xf59e0b33))
                    })
                    .when(!is_zap, |el| {
                        el.border_b_1().border_color(rgb(BORDER_SUBTLE))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(self.profile_identity(
                                &msg.pubkey,
                                None,
                                24.,
                            )))
                            .when_some(msg.zap_amount_sats, |el, sats| {
                                el.child(crate::components::zap_badge(sats))
                            }),
                    )
                    .when(has_text, |el| {
                        el.child(
                            div()
                                .pl(px(30.))
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(self.render_rich_text(
                                    SharedString::from(format!("live-chat-body-{}", msg.id)),
                                    &msg.content,
                                    false,
                                    cx,
                                )),
                        )
                    })
                    .into_any_element(),
            );
        }

        div()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .flex()
            .flex_col()
            .p_3()
            .gap_2()
            .when(!self.community.live_chat.stream_address.is_empty(), |el| {
                let oldest = self.community.live_chat.oldest_cursor();
                let addr = self.community.live_chat.stream_address.clone();
                el.child(
                    div().flex().flex_row().justify_end().child(
                        div()
                            .id("chat-load-older")
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(rgb(BG_BUTTON))
                            .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.load_live_chat_for_stream(addr.clone(), oldest, cx);
                            }))
                            .child(tr(lang, "live.chat_load_older")),
                    ),
                )
            })
            .child(
                div()
                    .id("live-chat-messages")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(if chat_rows.is_empty() {
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(tr(lang, "live.chat_empty"))
                            .into_any_element()
                    } else {
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(chat_rows)
                            .into_any_element()
                    }),
            )
            .child(if self.session_state.scope.pubkey().is_none() {
                div()
                    .id("chat-guest-signin")
                    .px_2()
                    .py_1p5()
                    .rounded_md()
                    .bg(rgba(0x8b5cf624))
                    .cursor_pointer()
                    .text_xs()
                    .text_color(rgb(ACCENT_VIOLET_TEXT))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_login_panel_for(Some(LoginReason::LiveChat), cx);
                    }))
                    .child(tr(lang, "live.chat_guest"))
                    .into_any_element()
            } else {
                let focused = matches!(self.community.active_input, ActiveCommunityInput::LiveChat);
                let chat_in_flight = self
                    .community
                    .delivery
                    .get(&format!("chat:{}", self.community.live_chat.stream_address))
                    .is_some_and(|op| {
                        matches!(op.phase, OperationPhase::Signing | OperationPhase::Sending)
                    });
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child({
                        let mut buf = self.community.live_chat_editor.clone();
                        buf.sync_text(&chat_draft);
                        crate::ui_controls::text_input(
                            "live-chat-input",
                            &buf,
                            tr(lang, "live.chat_placeholder"),
                            focused,
                            true,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.search_focused = false;
                            this.community.active_input = ActiveCommunityInput::LiveChat;
                            this.focus_handle.focus(window, cx);
                            cx.notify();
                        }))
                    })
                    .child(
                        div()
                            .id("live-chat-send")
                            .self_end()
                            .flex_shrink_0()
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(ACCENT_VIOLET))
                            .hover(|s| s.bg(rgb(ACCENT_VIOLET_HOVER)))
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.submit_live_chat(cx);
                            }))
                            .child(if chat_in_flight {
                                tr(lang, "delivery.sending").to_string()
                            } else {
                                format!("{} ⌘↵", tr(lang, "live.chat_send"))
                            }),
                    )
                    .into_any_element()
            })
            .into_any_element()
    }

    pub(crate) fn render_live_info_content(&self, stream: &LiveStream) -> AnyElement {
        let lang = self.settings.language;
        let st_badge = match stream.status {
            LiveStreamStatus::Live => tr(lang, "live.badge"),
            LiveStreamStatus::Stale => tr(lang, "live.stale"),
            LiveStreamStatus::Planned => "PLANNED",
            LiveStreamStatus::Ended => "ENDED",
        };
        let title = if stream.title.trim().is_empty() {
            tr(lang, "live.untitled").to_string()
        } else {
            stream.title.clone()
        };

        div()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .bg(if matches!(stream.status, LiveStreamStatus::Live) {
                                rgba(0xef444444)
                            } else {
                                rgba(0xffffff14)
                            })
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if matches!(stream.status, LiveStreamStatus::Live) {
                                rgb(0xfca5a5)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .child(st_badge),
                    )
                    .when_some(stream.viewers, |el, viewers| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(format!("{viewers}")),
                        )
                    }),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(title),
            )
            .child(self.profile_identity(&stream.host_pubkey, None, 28.))
            .when(!stream.summary.trim().is_empty(), |el| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(stream.summary.clone()),
                )
            })
            .when(!stream.tags.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(stream.tags.iter().map(|tag| {
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(rgb(BG_BUTTON))
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(format!("#{tag}"))
                                .into_any_element()
                        })),
                )
            })
            .when_some(stream.streaming_url.clone(), |el, url| {
                el.child(
                    div()
                        .pt_2()
                        .border_t_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(TEXT_MUTED))
                                .child("HLS"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .truncate()
                                .child(url),
                        ),
                )
            })
            .into_any_element()
    }
}
