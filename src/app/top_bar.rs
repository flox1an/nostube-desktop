use crate::accent;
use crate::*;

impl NosTubeApp {
    pub(crate) fn render_top_bar(
        &self,
        is_fullscreen: bool,
        overlay: bool,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        // The audio player has no side panel.
        let has_side_panel = self.main_view_mode != MainViewMode::AudioPlayer;
        // Narrow, it keeps the room for the title.
        let narrow = !has_side_panel && width < 520.0;
        let notice_text = self.notice.as_ref().map(|(msg, _)| msg.clone());
        let is_live = self.is_live_mode();
        let info_active = self.info_panel_open() && !self.is_gallery_mode();
        let chat_active = self.show_info_sidebar
            && !self.is_gallery_mode()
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
            // The transport bar has the LIVE badge.
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(TEXT_PRIMARY))
                .truncate()
                .child(title)
                .into_any_element()
        } else if let Some(track) = &self.audio.selected {
            let title = truncate_chars(&single_line(&track.title), 54);
            let artist = truncate_chars(&single_line(&track.artist), 32);
            let artist_name = track.artist.clone();
            let uploader = track.pubkey.clone();
            let clickable_author = is_real_author_pubkey(&track.pubkey);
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
                        .id("top-bar-audio-author-btn")
                        .min_w_0()
                        .max_w(px(190.))
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_SECONDARY))
                        .hover(|s| s.text_color(rgb(accent::text())))
                        .truncate()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open_audio_artist(artist_name.clone(), uploader.clone(), cx);
                        }))
                        .child(artist)
                        .into_any_element()
                } else {
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .whitespace_nowrap()
                        .child(artist)
                        .into_any_element()
                })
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
                        .hover(|s| s.text_color(rgb(accent::text())))
                        .whitespace_nowrap()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open_author(pubkey.clone(), vec![], cx);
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
            // Room for the window buttons, which only macOS puts into the bar.
            .pl(if is_fullscreen || cfg!(not(target_os = "macos")) {
                px(14.0)
            } else {
                px(78.0)
            })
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
            // Left: browse/gallery toggle [⊞]
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_shrink_0()
                .gap_1()
                .child({
                    let browse_active = self.is_gallery_mode();
                    let browse_tip: SharedString = if browse_active {
                        tr(lang, "nav.back_to_playback").into()
                    } else {
                        tr(lang, "nav.open_gallery").into()
                    };
                    crate::components::icon_toggle_button(
                        "toggle-grid-btn",
                        icons::Icon::LayoutGrid,
                        16.0,
                        browse_active,
                        Some(browse_tip),
                        cx.listener(|this, _, window, cx| {
                            this.toggle_browse_grid(window, cx);
                        }),
                    )
                }),
        )
        .child(
            // Center: draggable window titlebar area with Title · Author + optional notice pill
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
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
                            .bg(rgba(accent::tint(0x28)))
                            .border_1()
                            .border_color(rgba(accent::tint(0x55)))
                            .text_xs()
                            .text_color(rgb(accent::text()))
                            .whitespace_nowrap()
                            .child(msg),
                    )
                }),
        )
        .child(
            // Right: delivery queue pill + account chip + quiet side panel toggle
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_shrink_0()
                .gap_2()
                .children(self.render_on_top_badge(cx))
                .children(self.render_update_button(cx))
                .when(!self.community.delivery.is_empty(), |el| {
                    let (in_flight, problems, confirmed) = self.community.delivery.summary();
                    let tip: SharedString = tr(lang, "delivery.queue_title").into();
                    let (bg, border, fg, label) = if in_flight > 0 {
                        (
                            rgba(accent::tint(0x2c)),
                            rgba(accent::tint(0x66)),
                            rgb(accent::text()),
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
                                    .bg(rgb(accent::text()))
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
                .children((!narrow).then(|| {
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
                        div()
                            .id("signin-btn")
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(rgba(accent::tint(0x24)))
                            .hover(|s| s.bg(rgba(accent::tint(0x36))))
                            .border_1()
                            .border_color(rgba(accent::tint(0x55)))
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(accent::text()))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_account_panel(window, cx);
                            }))
                            .child(tr(lang, "topbar.sign_in"))
                            .into_any_element()
                    }
                }))
                .when(is_live, |el| {
                    let chat_tip: SharedString = tr(lang, "live.chat_title").into();
                    el.child(crate::components::icon_toggle_button(
                        "toggle-chat-btn",
                        icons::Icon::MessageCircle,
                        16.0,
                        chat_active,
                        Some(chat_tip),
                        cx.listener(|this, _, _, cx| this.toggle_discussion(cx)),
                    ))
                })
                .children((!narrow && has_side_panel).then(|| {
                    let info_tip: SharedString = tr(lang, "menu.toggle_info_sidebar").into();
                    crate::components::icon_toggle_button(
                        "toggle-info-btn",
                        icons::Icon::PanelRight,
                        16.0,
                        info_active,
                        Some(info_tip),
                        cx.listener(|this, _, window, cx| {
                            this.toggle_info_sidebar(window, cx);
                        }),
                    )
                }))
                // macOS has them in the application menu.
                .when(cfg!(not(target_os = "macos")), |el| {
                    let tip: SharedString = tr(lang, "menu.settings").into();
                    el.child(crate::components::icon_toggle_button(
                        "open-settings-btn",
                        icons::Icon::Settings,
                        16.0,
                        false,
                        Some(tip),
                        cx.listener(|this, _, _, cx| this.open_settings(cx)),
                    ))
                }),
        )
        .into_any_element()
    }
}
