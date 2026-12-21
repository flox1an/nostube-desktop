use crate::*;

impl NosTubeApp {
    pub(crate) fn render_top_bar(
        &self,
        is_fullscreen: bool,
        overlay: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let notice_text = self.notice.as_ref().map(|(msg, _)| msg.clone());
        let is_browse = matches!(self.main_view_mode, MainViewMode::BrowseGrid);
        let is_author_full = matches!(self.main_view_mode, MainViewMode::AuthorFull(_));
        let is_shorts = matches!(self.main_view_mode, MainViewMode::Shorts);
        let is_live = self.is_live_mode();
        let feed_active = self.show_feed_sidebar && !is_browse && !is_author_full && !is_shorts;
        let info_active = self.show_info_sidebar
            && !is_browse
            && !is_author_full
            && (!is_live || self.right_sidebar_tab == RightSidebarTab::Info);
        let chat_active = self.show_info_sidebar
            && !is_browse
            && !is_author_full
            && is_live
            && self.right_sidebar_tab == RightSidebarTab::Chat;

        let center_content: AnyElement = if let Some(stream) = self
            .community
            .active_live_stream
            .as_ref()
            .filter(|_| is_live)
        {
            let title = if stream.title.trim().is_empty() {
                tr(lang, "live.untitled").to_string()
            } else {
                truncate_chars(&single_line(&stream.title), 54)
            };
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(
                    div()
                        .flex_shrink_0()
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(rgba(0xef444444))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xfca5a5))
                        .child(tr(lang, "live.badge")),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_PRIMARY))
                        .truncate()
                        .child(title),
                )
                .into_any_element()
        } else if let Some(video) = &self.selected_video {
            let title = truncate_chars(&single_line(&video.title), 54);
            let author = self.video_identity(video);
            let pubkey = video.pubkey.clone();
            let clickable_author = is_real_author_pubkey(&pubkey);

            div()
                .flex()
                .flex_row()
                .items_center()
                .min_w_0()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_PRIMARY))
                        .truncate()
                        .child(title),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .px_1()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child("·"),
                )
                .child(if clickable_author {
                    div()
                        .id("top-bar-author-btn")
                        .min_w_0()
                        .max_w(px(190.))
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_SECONDARY))
                        .hover(|s| s.text_color(rgb(ACCENT_VIOLET_TEXT)))
                        .whitespace_nowrap()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open_author(pubkey.clone(), vec![], false, cx);
                        }))
                        .child(author)
                        .into_any_element()
                } else {
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .whitespace_nowrap()
                        .child(author)
                        .into_any_element()
                })
                .into_any_element()
        } else {
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(TEXT_MUTED))
                .child(APP_NAME)
                .into_any_element()
        };

        let mut bar = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .flex_shrink_0()
            .w_full()
            .h(px(38.0))
            .pl(if is_fullscreen { px(14.0) } else { px(78.0) })
            .pr(px(14.0))
            .gap_3()
            .bg(if overlay {
                rgba(0x0f0f14d9)
            } else {
                rgb(0x0f0f14)
            })
            .border_b_1()
            .border_color(if overlay {
                rgba(0xffffff1a)
            } else {
                rgb(0x1f1f2a)
            })
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_mouse_move(cx.listener(Self::handle_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::handle_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::handle_mouse_up));

        if overlay {
            bar = bar.absolute().top(px(0.0)).left(px(0.0)).right(px(0.0));
        }

        bar.child(
            // Left: feed sidebar toggle [☰] + browse/gallery toggle [⊞]
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_shrink_0()
                .gap_1()
                .child(
                    div()
                        .id("toggle-feed-btn")
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(if feed_active {
                            rgba(0x8b5cf624)
                        } else {
                            rgba(0x00000000)
                        })
                        .hover(|s| {
                            if feed_active {
                                s.bg(rgba(0x8b5cf636))
                            } else {
                                s.bg(rgba(0xffffff12))
                            }
                        })
                        .cursor_pointer()
                        .text_sm()
                        .text_color(if feed_active {
                            rgb(ACCENT_VIOLET_TEXT)
                        } else {
                            rgb(TEXT_SECONDARY)
                        })
                        .tooltip(|_, cx| Self::tooltip_view("Sidebar", cx))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_feed_sidebar(window, cx);
                        }))
                        .child(icons::icon(icons::Icon::Menu, 16.0)),
                )
                .child({
                    let browse_active = self.is_gallery_mode();
                    let browse_tip: SharedString = if browse_active {
                        tr(lang, "nav.back_to_playback").into()
                    } else {
                        tr(lang, "nav.open_gallery").into()
                    };
                    div()
                        .id("toggle-grid-btn")
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(if browse_active {
                            rgba(0x8b5cf624)
                        } else {
                            rgba(0x00000000)
                        })
                        .hover(|s| {
                            if browse_active {
                                s.bg(rgba(0x8b5cf636))
                            } else {
                                s.bg(rgba(0xffffff12))
                            }
                        })
                        .cursor_pointer()
                        .text_sm()
                        .text_color(if browse_active {
                            rgb(ACCENT_VIOLET_TEXT)
                        } else {
                            rgb(TEXT_SECONDARY)
                        })
                        .tooltip(move |_, cx| Self::tooltip_view(browse_tip.clone(), cx))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_browse_grid(window, cx);
                        }))
                        .child(icons::icon(icons::Icon::LayoutGrid, 16.0))
                })
                .when_some(self.nav_back_label(), |el, label| {
                    el.child(
                        div()
                            .id("top-bar-back-btn")
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .hover(|s| s.bg(rgba(0xffffff12)))
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_SECONDARY))
                            .whitespace_nowrap()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.go_back(cx);
                            }))
                            .child(format!("← {label}")),
                    )
                }),
        )
        .child(
            // Center: draggable window titlebar area with Title · Author + optional notice pill
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_center()
                .gap_2()
                .when(!is_fullscreen, |el| {
                    el.window_control_area(WindowControlArea::Drag)
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, window, cx| {
                        if event.click_count == 2 {
                            window.toggle_fullscreen();
                            this.note_user_activity();
                            cx.notify();
                        }
                    }),
                )
                .child(center_content)
                .when_some(notice_text, |el, msg| {
                    el.child(
                        div()
                            .flex_shrink_0()
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .bg(rgba(0x8b5cf628))
                            .border_1()
                            .border_color(rgba(0x8b5cf655))
                            .text_xs()
                            .text_color(rgb(ACCENT_VIOLET_TEXT))
                            .whitespace_nowrap()
                            .child(msg),
                    )
                }),
        )
        .child(
            // Right: delivery queue pill + account chip + quiet info sidebar toggle [ⓘ]
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_shrink_0()
                .gap_2()
                .when(!self.community.delivery.is_empty(), |el| {
                    let (in_flight, problems, confirmed) = self.community.delivery.summary();
                    let tip: SharedString = tr(lang, "delivery.queue_title").into();
                    let (bg, border, fg, label) = if in_flight > 0 {
                        (
                            rgba(0x8b5cf62c),
                            rgba(0x8b5cf666),
                            rgb(ACCENT_VIOLET_TEXT),
                            format!("{in_flight}"),
                        )
                    } else if problems > 0 {
                        (
                            rgba(0xef444428),
                            rgba(0xef444466),
                            rgb(0xfca5a5),
                            format!("{problems}"),
                        )
                    } else {
                        (
                            rgba(0x22c55e24),
                            rgba(0x22c55e55),
                            rgb(0x86efac),
                            format!("{confirmed}"),
                        )
                    };
                    el.child(
                        div()
                            .id("delivery-queue-btn")
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(bg)
                            .hover(|s| s.bg(rgba(0xffffff1a)))
                            .border_1()
                            .border_color(border)
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(fg)
                            .tooltip(move |_, cx| Self::tooltip_view(tip.clone(), cx))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.delivery_panel_open = !this.delivery_panel_open;
                                cx.notify();
                            }))
                            .child(if in_flight > 0 {
                                div()
                                    .size(px(7.0))
                                    .rounded_full()
                                    .bg(rgb(ACCENT_VIOLET_TEXT))
                                    .into_any_element()
                            } else if problems > 0 {
                                div()
                                    .size(px(7.0))
                                    .rounded_full()
                                    .bg(rgb(0xf87171))
                                    .into_any_element()
                            } else {
                                icons::icon(icons::Icon::Check, 12.0).into_any_element()
                            })
                            .child(label),
                    )
                })
                .child({
                    if let Some(session) = &self.account_session {
                        let online = self.account_signer_online;
                        div()
                            .id("account-btn")
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .hover(|s| s.bg(rgba(0xffffff12)))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_account_panel(window, cx);
                            }))
                            .child(
                                div()
                                    .max_w(px(144.))
                                    .overflow_hidden()
                                    .child(self.profile_identity(&session.user_pubkey, None, 22.)),
                            )
                            .child(div().size(px(7.0)).rounded_full().bg(match online {
                                Some(true) => rgb(0x22c55e),
                                Some(false) => rgb(0xf59e0b),
                                None => rgb(TEXT_MUTED),
                            }))
                            .into_any_element()
                    } else {
                        let hist_tip: SharedString = tr(lang, "profile.history").into();
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("guest-history-btn")
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .hover(|s| s.bg(rgba(0xffffff12)))
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .tooltip(move |_, cx| Self::tooltip_view(hist_tip.clone(), cx))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.push_nav_snapshot();
                                        this.open_history_view(cx);
                                    }))
                                    .child(tr(lang, "profile.history")),
                            )
                            .child(
                                div()
                                    .id("signin-btn")
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgba(0x8b5cf624))
                                    .hover(|s| s.bg(rgba(0x8b5cf636)))
                                    .border_1()
                                    .border_color(rgba(0x8b5cf655))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(ACCENT_VIOLET_TEXT))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_account_panel(window, cx);
                                    }))
                                    .child(tr(lang, "topbar.sign_in")),
                            )
                            .into_any_element()
                    }
                })
                .when(is_live, |el| {
                    let chat_tip: SharedString = tr(lang, "live.chat_title").into();
                    el.child(
                        div()
                            .id("toggle-chat-btn")
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(if chat_active {
                                rgba(0x8b5cf624)
                            } else {
                                rgba(0x00000000)
                            })
                            .hover(|s| {
                                if chat_active {
                                    s.bg(rgba(0x8b5cf636))
                                } else {
                                    s.bg(rgba(0xffffff12))
                                }
                            })
                            .cursor_pointer()
                            .text_sm()
                            .text_color(if chat_active {
                                rgb(ACCENT_VIOLET_TEXT)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .tooltip(move |_, cx| Self::tooltip_view(chat_tip.clone(), cx))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_chat_sidebar(window, cx);
                            }))
                            .child(icons::icon(icons::Icon::MessageCircle, 16.0)),
                    )
                })
                .child({
                    let info_tip: SharedString = tr(lang, "info.title_video").into();
                    div()
                        .id("toggle-info-btn")
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(if info_active {
                            rgba(0x8b5cf624)
                        } else {
                            rgba(0x00000000)
                        })
                        .hover(|s| {
                            if info_active {
                                s.bg(rgba(0x8b5cf636))
                            } else {
                                s.bg(rgba(0xffffff12))
                            }
                        })
                        .cursor_pointer()
                        .text_sm()
                        .text_color(if info_active {
                            rgb(ACCENT_VIOLET_TEXT)
                        } else {
                            rgb(TEXT_SECONDARY)
                        })
                        .tooltip(move |_, cx| Self::tooltip_view(info_tip.clone(), cx))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_info_sidebar(window, cx);
                        }))
                        .child(icons::icon(icons::Icon::Info, 16.0))
                }),
        )
        .into_any_element()
    }
}
