use crate::*;

const GRID_RESIZE_DEBOUNCE: Duration = Duration::from_millis(120);

impl NosTubeApp {
    /// Debounces viewport width changes for the thumbnail grid so active drag-resizing
    /// does not rescale/reflow every thumbnail image on every frame (causing flicker).
    fn sync_grid_resize_width(&mut self, raw_width: f32, cx: &mut Context<Self>) {
        match self.settled_grid_width {
            None => {
                self.settled_grid_width = Some(raw_width);
                self.pending_grid_width = None;
            }
            Some(settled) if (raw_width - settled).abs() < 1.0 => {
                if self.pending_grid_width.is_some() {
                    self.pending_grid_width = None;
                    self._grid_resize_task = None;
                }
            }
            Some(_) => {
                if self
                    .pending_grid_width
                    .is_some_and(|pending| (raw_width - pending).abs() < 1.0)
                {
                    return;
                }
                self.pending_grid_width = Some(raw_width);
                self._grid_resize_task = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(GRID_RESIZE_DEBOUNCE).await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(pending) = this.pending_grid_width.take() {
                            this.settled_grid_width = Some(pending);
                            cx.notify();
                        }
                        this._grid_resize_task = None;
                    });
                }));
            }
        }
    }

    /// "Lock player size to video": locks the window to the video's aspect ratio while
    /// the video fills the whole window (player, no sidebars, not fullscreen), and releases
    /// it otherwise. Native calls run in a later tick, outside this render pass.
    fn sync_window_lock(
        &mut self,
        sidebar_open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let applies = window_fit::SUPPORTED
            && self.settings.lock_player_size_to_video
            && matches!(self.main_view_mode, MainViewMode::Player)
            && (self.selected_video.is_some() || self.is_live_mode())
            && !sidebar_open
            && !window.is_fullscreen();
        let target = if !applies {
            None
        } else if self.playback.video_width > 0 && self.playback.video_height > 0 {
            Some(window_fit::clamp_aspect(
                self.playback.video_width as f32 / self.playback.video_height as f32,
            ))
        } else {
            // Size unknown while the next video loads: keep the current lock.
            self.locked_window_aspect
        };
        let unchanged = match (target, self.locked_window_aspect) {
            (Some(a), Some(b)) => (a - b).abs() < 0.005,
            (None, None) => true,
            _ => false,
        };
        if unchanged {
            return;
        }
        self.locked_window_aspect = target;
        cx.spawn_in(window, async move |_, cx| {
            // Resize after the update has returned (see `window_fit::NativeWindow`).
            if let Ok(Some(native)) = cx.update(|window, _| window_fit::native(window)) {
                native.lock_aspect(target);
            }
        })
        .detach();
    }

    pub(crate) fn render_app_shell(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // Cleared here; the video canvas republishes its bounds during prepaint.
        self.video_viewport.set(None);
        self.profiles.begin_frame();
        self.images.begin_frame();
        // Drop evicted images and replaced video frames from the GPU sprite atlas before building the next tree.
        for old in self.stale_frames.drain(..) {
            let _ = window.drop_image(old);
        }

        let desired_title = if let Some(stream) = self
            .community
            .active_live_stream
            .as_ref()
            .filter(|_| self.is_live_mode())
        {
            let lang = self.settings.language;
            let title = if stream.title.trim().is_empty() {
                tr(lang, "live.untitled").to_string()
            } else {
                single_line(&stream.title)
            };
            format!("{} · {}", tr(lang, "live.badge"), title)
        } else if let Some(video) = &self.selected_video {
            format!(
                "{} · {}",
                single_line(&video.title),
                self.author_label(video)
            )
        } else {
            APP_NAME.to_string()
        };
        if self.last_window_title != desired_title {
            window.set_window_title(&desired_title);
            self.last_window_title = desired_title;
        }

        let is_fullscreen = window.is_fullscreen();
        if !self.is_fullscreen && is_fullscreen {
            // Remember sidebar layout so exiting fullscreen restores it.
            self.saved_fullscreen_sidebars = Some((
                self.show_feed_sidebar,
                self.show_info_sidebar,
                self.right_sidebar_tab,
            ));
            // Entering fullscreen always starts as pure cinema.
            self.show_feed_sidebar = false;
            self.show_info_sidebar = false;
            self.chrome_visible = true;
            self.last_mouse_move = Instant::now();
        } else if self.is_fullscreen && !is_fullscreen {
            if let Some((feed, mut info, tab)) = self.saved_fullscreen_sidebars.take() {
                self.show_feed_sidebar = feed;
                // Do not reopen live chat if live mode ended while in fullscreen.
                if tab == RightSidebarTab::Chat && !self.is_live_mode() {
                    info = false;
                }
                self.show_info_sidebar = info;
                self.right_sidebar_tab = tab;
            }
            self.chrome_visible = true;
        }
        self.is_fullscreen = is_fullscreen;

        let show_feed =
            self.show_feed_sidebar && matches!(self.main_view_mode, MainViewMode::Player);
        let show_info = self.show_info_sidebar
            && matches!(
                self.main_view_mode,
                MainViewMode::Player | MainViewMode::Shorts
            );
        self.follow_live_chat(
            show_info && self.is_live_mode() && self.right_sidebar_tab == RightSidebarTab::Chat,
        );
        self.sync_window_lock(show_feed || show_info, window, cx);
        let overlay_cinema = matches!(
            self.main_view_mode,
            MainViewMode::Player | MainViewMode::Shorts
        ) && (self.selected_video.is_some() || self.is_live_mode());
        // Shorts use a minimal player (thin progress line on the video, click to pause):
        // no transport bar, and the top bar stays put instead of fading out.
        let shorts_stage = matches!(self.main_view_mode, MainViewMode::Shorts);
        let show_chrome =
            !overlay_cinema || shorts_stage || (self.chrome_visible && self.chrome_opacity > 0.001);
        let chrome_opacity = if overlay_cinema && !shorts_stage {
            self.chrome_opacity
        } else {
            1.0
        };
        // The title bar buttons fade out together with the player controls (the system
        // manages them in fullscreen).
        let buttons_opacity = if window.is_fullscreen() {
            1.0
        } else if show_chrome {
            chrome_opacity
        } else {
            0.0
        };
        if (buttons_opacity - self.window_buttons_opacity).abs() > 0.02
            || (buttons_opacity != self.window_buttons_opacity
                && (buttons_opacity == 0.0 || buttons_opacity == 1.0))
        {
            self.window_buttons_opacity = buttons_opacity;
            cx.spawn_in(window, async move |_, cx| {
                if let Ok(Some(native)) = cx.update(|window, _| window_fit::native(window)) {
                    native.set_buttons_opacity(buttons_opacity);
                }
            })
            .detach();
        }

        let raw_viewport_width = window.viewport_size().width.as_f32();
        if matches!(self.main_view_mode, MainViewMode::BrowseGrid) {
            self.sync_grid_resize_width(raw_viewport_width, cx);
        }

        let main_area: AnyElement = if overlay_cinema {
            let stage = if matches!(self.main_view_mode, MainViewMode::Shorts) {
                self.render_shorts_stage(window, cx)
            } else {
                self.render_video_canvas(cx)
            };
            div()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .flex()
                .flex_row()
                .when(show_feed, |el| el.child(self.render_left_sidebar(cx)))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w(px(0.0))
                        .h_full()
                        .flex()
                        .child(stage)
                        .when(show_chrome, |el| {
                            let bottom_h = if self.is_live_mode() && self.playback.duration <= 0.0 {
                                48.0
                            } else {
                                72.0
                            };
                            el.child(
                                div()
                                    .absolute()
                                    .top(px(0.0))
                                    .left(px(0.0))
                                    .right(px(0.0))
                                    .h(px(38.0))
                                    .opacity(chrome_opacity)
                                    .child(self.render_top_bar(
                                        is_fullscreen || show_feed,
                                        true,
                                        cx,
                                    )),
                            )
                            .when(!shorts_stage, |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .bottom(px(0.0))
                                        .left(px(0.0))
                                        .right(px(0.0))
                                        .h(px(bottom_h))
                                        .opacity(chrome_opacity)
                                        .child(self.render_transport_bar(true, cx)),
                                )
                            })
                        }),
                )
                .when(show_info, |el| {
                    el.child(self.render_right_panel(window, cx))
                })
                .into_any_element()
        } else {
            let show_bottom_transport = self.show_bottom_transport_bar();
            match self.main_view_mode {
                MainViewMode::BrowseGrid => div()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(self.render_browse_grid(window, cx))
                    .when(show_bottom_transport, |el| {
                        el.child(self.render_transport_bar(false, cx))
                    })
                    .into_any_element(),
                MainViewMode::Subscriptions => div()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        self.render_subscriptions_view(window.viewport_size().width.as_f32(), cx),
                    )
                    .when(show_bottom_transport, |el| {
                        el.child(self.render_transport_bar(false, cx))
                    })
                    .into_any_element(),
                MainViewMode::Live => div()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(self.render_live_view(cx))
                    .when(show_bottom_transport, |el| {
                        el.child(self.render_transport_bar(false, cx))
                    })
                    .into_any_element(),
                MainViewMode::Library => div()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(self.render_library_view(cx))
                    .when(show_bottom_transport, |el| {
                        el.child(self.render_transport_bar(false, cx))
                    })
                    .into_any_element(),
                MainViewMode::History => div()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(self.render_history_view(cx))
                    .when(show_bottom_transport, |el| {
                        el.child(self.render_transport_bar(false, cx))
                    })
                    .into_any_element(),
                MainViewMode::Notifications => div()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(self.render_notifications_view(cx))
                    .when(show_bottom_transport, |el| {
                        el.child(self.render_transport_bar(false, cx))
                    })
                    .into_any_element(),
                MainViewMode::AuthorFull(tab) => div()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(self.render_author_full_view(tab, window, cx))
                    .when(show_bottom_transport, |el| {
                        el.child(self.render_transport_bar(false, cx))
                    })
                    .into_any_element(),
                MainViewMode::ShortsGrid => div()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(self.render_shorts_grid(window, cx))
                    .when(show_bottom_transport, |el| {
                        el.child(self.render_transport_bar(false, cx))
                    })
                    .into_any_element(),
                MainViewMode::Shorts => div()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(0.0))
                            .w_full()
                            .flex()
                            .flex_row()
                            .child(self.render_shorts_stage(window, cx))
                            .when(show_info, |el| {
                                el.child(self.render_right_panel(window, cx))
                            }),
                    )
                    .into_any_element(),
                MainViewMode::Player => div()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .flex()
                    .flex_row()
                    .when(show_feed, |el| el.child(self.render_left_sidebar(cx)))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex_1()
                                    .min_h(px(0.0))
                                    .w_full()
                                    .flex()
                                    .child(self.render_video_canvas(cx)),
                            )
                            .when(show_bottom_transport, |el| {
                                el.child(self.render_transport_bar(false, cx))
                            }),
                    )
                    .when(show_info, |el| {
                        el.child(self.render_right_panel(window, cx))
                    })
                    .into_any_element(),
            }
        };

        let mut root = div()
            .id("nostube-root")
            .relative()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                this.open_settings(cx);
            }))
            .on_action(|_: &CloseWindow, window, _| {
                window.remove_window();
            })
            .on_action(cx.listener(|this, _: &PastePlayAction, window, cx| {
                this.paste_and_play(window, cx);
            }))
            .on_action(cx.listener(|this, _: &RefreshFeedAction, _, cx| {
                this.reload_current_list(cx);
            }))
            .on_action(cx.listener(|this, _: &FocusSearchAction, window, cx| {
                this.begin_search_focus(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenAccountAction, window, cx| {
                this.open_account_panel(window, cx);
            }))
            .on_action(cx.listener(|this, _: &TogglePlayPauseAction, _, cx| {
                if this.selected_video.is_some() {
                    this.player.toggle_pause();
                    this.playback.paused = !this.playback.paused;
                    this.note_user_activity();
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleMuteAction, _, cx| {
                this.player.toggle_mute();
                this.playback.muted = !this.playback.muted;
                this.note_user_activity();
                cx.notify();
            }))
            .on_action(
                cx.listener(|this, _: &ToggleFeedSidebarAction, window, cx| {
                    this.toggle_feed_sidebar(window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &ToggleInfoSidebarAction, window, cx| {
                    this.toggle_info_sidebar(window, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &ToggleBrowseGridAction, window, cx| {
                this.toggle_browse_grid(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleFullscreenAction, window, cx| {
                window.toggle_fullscreen();
                this.note_user_activity();
                cx.notify();
            }))
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    let mut changed = false;
                    if this.search_focused {
                        this.search_focused = false;
                        changed = true;
                    }
                    if this.subtitle_menu_open {
                        this.subtitle_menu_open = false;
                        changed = true;
                    }
                    if changed {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(Self::handle_mouse_move))
            .on_drag_move(cx.listener(Self::handle_file_drag))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::handle_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::handle_mouse_up))
            .flex()
            .flex_col()
            .size_full()
            // No background: the window root paints it, and the video layer behind this
            // view must show through the video canvas.
            .text_color(rgb(TEXT_PRIMARY));

        if overlay_cinema {
            root = root.child(main_area);
        } else {
            root = root
                .child(self.render_top_bar(is_fullscreen, false, cx))
                .when(
                    !matches!(
                        self.main_view_mode,
                        MainViewMode::Player | MainViewMode::Shorts
                    ),
                    |el| {
                        el.child(self.render_community_nav_bar_with_width(
                            window.viewport_size().width.as_f32(),
                            cx,
                        ))
                    },
                )
                .when(
                    self.search_focused
                        && !matches!(
                            self.main_view_mode,
                            MainViewMode::BrowseGrid | MainViewMode::Player
                        ),
                    |el| {
                        el.child(
                            div()
                                .w_full()
                                .flex_shrink_0()
                                .px_4()
                                .py_2()
                                .bg(rgb(BG_CHROME))
                                .border_b_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .child(self.render_search_box("overlay-search", cx)),
                        )
                    },
                )
                .child(main_area);
        }

        if self.login_panel_open || self.profile_panel_open {
            root = root.child(self.render_account_overlay(cx));
        }

        for overlay in self.render_community_overlays(cx) {
            root = root.child(overlay);
        }

        root.children(self.render_file_drop_overlay(cx))
    }
}
