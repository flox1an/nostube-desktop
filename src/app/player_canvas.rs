use crate::accent;
use crate::*;

impl NosTubeApp {
    pub(crate) fn render_player_quick_actions(
        &self,
        vertical: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.show_info_sidebar || self.is_live_mode() || self.is_gallery_mode() {
            return None;
        }
        // A local file has nobody to like, answer or zap.
        let video = self
            .selected_video
            .as_ref()
            .filter(|video| !is_local_video_item(video))?;
        let video_ref = video.video_ref();
        let owner = self.session_state.scope.pubkey();
        let blocked = &self
            .community
            .moderation_policy
            .self_reported_illegal_pubkeys;
        let summary = self.community.reactions.summary(&video_ref, owner, blocked);
        let comments_count = self.community_comment_count();
        let liked = summary.user_reaction == Some(community::reactions::ReactionPolarity::Upvote);
        let reaction_in_flight = self
            .community
            .delivery
            .get(&format!("react:{}", video_ref.canonical_key()))
            .is_some_and(|op| {
                matches!(
                    op.phase,
                    community::delivery::OperationPhase::Signing
                        | community::delivery::OperationPhase::Sending
                )
            });
        let video_for_like = video.clone();

        let like_btn = div()
            .id(if vertical {
                "shorts-quick-like-btn"
            } else {
                "player-quick-like-btn"
            })
            .flex()
            .when(vertical, |el| el.flex_col())
            .when(!vertical, |el| el.flex_row().gap_1())
            .items_center()
            .justify_center()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(if liked || reaction_in_flight {
                rgba(accent::tint(0x33))
            } else {
                rgb(BG_BUTTON)
            })
            .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
            .border_1()
            .border_color(if liked || reaction_in_flight {
                rgb(accent::border())
            } else {
                rgb(BORDER_SUBTLE)
            })
            .cursor_pointer()
            .text_xs()
            .text_color(if liked || reaction_in_flight {
                rgb(accent::text())
            } else {
                rgb(TEXT_PRIMARY)
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.submit_reaction(
                    video_for_like.clone(),
                    community::reactions::ReactionPolarity::Upvote,
                    cx,
                );
            }))
            .child(icons::icon(
                icons::Icon::ThumbsUp,
                if vertical { 16.0 } else { 14.0 },
            ))
            .when(
                reaction_in_flight || !self.community.comment_loading || summary.upvotes > 0,
                |el| {
                    el.child(
                        div()
                            .text_xs()
                            .text_color(if reaction_in_flight {
                                rgb(accent::text())
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .child(if reaction_in_flight {
                                "…".to_string()
                            } else {
                                summary.upvotes.to_string()
                            }),
                    )
                },
            );

        let comment_btn = div()
            .id(if vertical {
                "shorts-quick-comment-btn"
            } else {
                "player-quick-comment-btn"
            })
            .flex()
            .when(vertical, |el| el.flex_col())
            .when(!vertical, |el| el.flex_row().gap_1())
            .items_center()
            .justify_center()
            .px_2()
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
                this.open_right_sidebar_tab(RightSidebarTab::Comments, cx);
            }))
            .child(icons::icon(
                icons::Icon::MessageCircle,
                if vertical { 16.0 } else { 14.0 },
            ))
            .when(
                !self.community.comment_loading || comments_count > 0,
                |el| {
                    el.child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(comments_count.to_string()),
                    )
                },
            );

        Some(
            div()
                .flex()
                .when(vertical, |el| el.flex_col().gap_2())
                .when(!vertical, |el| el.flex_row().items_center().gap_1p5())
                .child(like_btn)
                .child(comment_btn)
                .children(super::zaps::video_zap_target(video).map(|target| {
                    let (id, style) = if vertical {
                        (
                            "shorts-quick-zap-btn",
                            super::zaps::ZapButtonStyle::Vertical,
                        )
                    } else {
                        ("player-quick-zap-btn", super::zaps::ZapButtonStyle::Row)
                    };
                    self.render_zap_button(id, target, style, cx)
                }))
                .into_any_element(),
        )
    }

    pub(crate) fn render_video_canvas(&self, cx: &mut Context<Self>) -> AnyElement {
        self.render_video_canvas_with_poster(None, cx)
    }

    pub(crate) fn render_video_canvas_with_poster(
        &self,
        poster_size: Option<(f32, f32)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        if self.selected_video.is_none() && !self.is_live_mode() {
            return div()
                .flex_1()
                .h_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .p_6()
                .bg(rgb(BG_CANVAS))
                .child(
                    div()
                        .text_2xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(APP_NAME),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(TEXT_SECONDARY))
                        .text_center()
                        .child(tr(lang, "player.empty_hint")),
                )
                .child(
                    div()
                        .id("empty-open-grid")
                        .mt_2()
                        .px_4()
                        .py_2()
                        .rounded_md()
                        .bg(rgb(BG_BUTTON))
                        .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_PRIMARY))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.main_view_mode = MainViewMode::BrowseGrid;
                            cx.notify();
                        }))
                        .child(tr(lang, "player.open_grid")),
                )
                .into_any_element();
        };

        let state = &self.playback;
        let has_error = is_playback_error(&state.status_text);
        let connecting = awaits_picture(self.has_video_frame, &state.status_text);
        let show_buffering = !has_error && (connecting || state.buffering);
        let overlay_text: SharedString = if connecting {
            tr(lang, "player.connecting").into()
        } else {
            tr(lang, "player.buffering").into()
        };

        div()
            .id("video-viewport")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            // Transparent once frames arrive: the video layer paints behind this view.
            .when(!self.has_video_frame, |el| el.bg(rgb(BG_CANVAS)))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    if event.click_count == 2 {
                        // Undo the toggle from the preceding single-click in the double-click sequence
                        this.player.toggle_pause();
                        this.playback.paused = !this.playback.paused;
                        window.toggle_fullscreen();
                    } else if event.click_count == 1 {
                        this.player.toggle_pause();
                        this.playback.paused = !this.playback.paused;
                    }
                    this.note_user_activity();
                    cx.notify();
                }),
            )
            .child({
                let cell = self.video_viewport.clone();
                // Shorts sit in a darker, rounded frame (`rounded_xl` minus its 1px
                // border) than the regular player.
                let (letterbox, corner_radius) = if poster_size.is_some() {
                    (rgb(SHORTS_FRAME_BG), px(11.0))
                } else {
                    (rgb(BG_CANVAS), px(0.0))
                };
                canvas(
                    move |bounds, _, _| {
                        cell.set(Some(app::video_layer::VideoViewport {
                            bounds,
                            letterbox,
                            corner_radius,
                            in_front: false,
                        }));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0()
            })
            .when(!self.has_video_frame, |el| {
                let poster = self
                    .selected_video
                    .as_ref()
                    .map(|v| self.video_thumbnail_image(v))
                    .unwrap_or_default();
                el.children(poster.observer)
                    .when_some(poster.loaded, |el, thumb| {
                        let image = if let Some((pw, ph)) = poster_size {
                            img(thumb).w(px(pw)).h(px(ph)).object_fit(ObjectFit::Cover)
                        } else {
                            img(thumb).size_full().object_fit(ObjectFit::Contain)
                        };
                        el.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .overflow_hidden()
                                .child(image),
                        )
                    })
            })
            .when(show_buffering, |el| {
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .px_4()
                                .py_2()
                                .rounded_full()
                                .bg(rgba(0x121218cc))
                                .border_1()
                                .border_color(rgba(0xffffff22))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(overlay_text),
                        ),
                )
            })
            .when(has_error, |el| el.child(self.render_playback_error(cx)))
            .into_any_element()
    }
}
