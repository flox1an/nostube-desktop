mod audio_tracks;
mod fit;
mod quality;
mod subtitles;

use crate::accent;
use crate::*;

fn playback_session_active(
    has_selected_video: bool,
    is_live_mode: bool,
    current_url: Option<&str>,
) -> bool {
    has_selected_video || is_live_mode || current_url.is_some_and(|url| !url.trim().is_empty())
}

/// Speaker icon for the audible volume in percent (0 while muted), as in the web player.
fn volume_icon(volume: f64) -> icons::Icon {
    if volume <= 0.0 {
        icons::Icon::VolumeX
    } else if volume < 50.0 {
        icons::Icon::Volume1
    } else {
        icons::Icon::Volume2
    }
}

impl NosTubeApp {
    pub(crate) fn has_active_playback_session(&self) -> bool {
        playback_session_active(
            self.selected_video.is_some(),
            self.is_live_mode(),
            self.playback.current_url.as_deref(),
        )
    }

    /// `width` is what the bar has: the window without the side panel.
    pub(crate) fn render_transport_bar(&self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let state = &self.playback;
        let is_live = self.is_live_mode();
        let has_video = self.has_active_playback_session();
        let show_progress_bar = !is_live
            || self
                .community
                .live_playback
                .active_plan
                .as_ref()
                .is_some_and(|plan| plan.show_progress_bar);

        let duration_for_label = if state.duration > 0.0 {
            state.duration
        } else {
            self.selected_video
                .as_ref()
                .map(|v| v.duration_secs as f64)
                .unwrap_or(0.0)
        };
        let display_pos = self.seek_preview_secs.unwrap_or(state.position);
        // Chapters on the timeline (separators + hover tooltip).
        let chapters: Vec<(u64, String)> = match &self.selected_video {
            Some(video) if !is_live && duration_for_label > 0.0 => {
                parse_video_chapters(&video.description, Some(duration_for_label))
            }
            _ => Vec::new(),
        };
        let chapter_marks: Vec<f32> = chapters
            .iter()
            .filter(|(secs, _)| *secs > 0)
            .map(|(secs, _)| (*secs as f64 / duration_for_label) as f32)
            .collect();
        let progress_fraction = if state.duration > 0.0 {
            (display_pos / state.duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let hover_tooltip = if !is_live && duration_for_label > 0.0 {
            let hover_frac = if self.dragging_seek {
                Some(progress_fraction)
            } else {
                self.hover_seek_frac
            };
            hover_frac.map(|frac| {
                let hover_secs = (frac as f64 * duration_for_label).clamp(0.0, duration_for_label);
                let chapter_title = chapters
                    .iter()
                    .rfind(|(secs, _)| (*secs as f64) <= hover_secs + 0.001)
                    .map(|(_, title)| title.clone());
                let time_label = format_time(hover_secs);
                (frac, time_label, chapter_title)
            })
        } else {
            None
        };
        let effective_vol = if state.muted {
            0.0
        } else {
            state.volume.clamp(0.0, 100.0)
        };
        let vol_fraction = (effective_vol / 100.0) as f32;
        let volume_text = if state.muted {
            "0%".to_string()
        } else {
            format!("{:.0}%", state.volume.clamp(0.0, 100.0))
        };

        let speed_label = format_speed(state.speed);
        let badge_label = if is_live {
            tr(lang, "live.badge").to_string()
        } else if let Some(video) = &self.selected_video {
            if state.video_width > 0 && state.video_height > 0 {
                format!("{}p", state.video_height)
            } else {
                video_format_label(video, state, lang)
            }
        } else {
            "—".to_string()
        };
        let playlist_badge = self.playlist_progress_badge();
        let quick_actions = matches!(self.main_view_mode, MainViewMode::Player)
            .then(|| self.render_player_quick_actions(false, cx))
            .flatten();
        let fit = fit::bar_fit(width, quick_actions.is_some(), playlist_badge.is_some());
        let show_skip_buttons = fit.skip_ten
            && show_progress_bar
            && !matches!(self.main_view_mode, MainViewMode::Shorts);
        let jumps_to_live = is_live && !show_progress_bar;

        let progress_bounds = self.progress_bounds.clone();
        let volume_bounds = self.volume_bounds.clone();

        let bar = div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .flex()
            .flex_col()
            .justify_between()
            .flex_shrink_0()
            .w_full()
            .h(px(if show_progress_bar { 72.0 } else { 48.0 }))
            .px_4()
            .py(px(if show_progress_bar { 8.0 } else { 6.0 }))
            .bg(rgba(0x14141be0))
            .border_t_1()
            .border_color(rgba(0xffffff1a))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_mouse_move(cx.listener(Self::handle_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::handle_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::handle_mouse_up));

        bar.when(show_progress_bar, |bar| {
            bar.child(
                // Row 1: Full-width scrub timeline
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .w_full()
                    .child(
                        div()
                            .w(px(44.0))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .whitespace_nowrap()
                            .child(format_time(display_pos)),
                    )
                    .child(
                        div()
                            .id("transport-progress-bar")
                            .relative()
                            .flex_1()
                            .h(px(16.0))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    let Some(bounds) = this.progress_bounds.get() else {
                                        return;
                                    };
                                    let width = bounds.size.width.as_f32();
                                    let duration = this.playback.duration;
                                    if width > 0.0 && duration > 0.0 {
                                        let rel_x = (event.position.x - bounds.left()).as_f32();
                                        let frac = (rel_x / width).clamp(0.0, 1.0) as f64;
                                        let target = frac * duration;
                                        if video_proxy::debug_seek_enabled() {
                                            eprintln!(
                                                "[ui:debug] timeline mouse_down rel_x={rel_x:.1} width={width:.1} frac={frac:.3} dur={duration:.2} target={target:.2}"
                                            );
                                        }
                                        this.dragging_seek = true;
                                        this.seek_preview_secs = Some(target);
                                        this.last_sent_seek_secs = Some(target);
                                        this.last_drag_seek = Instant::now();
                                        this.player.seek_absolute(target);
                                        this.playback.position = target;
                                        this.note_user_activity();
                                        cx.notify();
                                    }
                                }),
                            )
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        progress_bounds.set(Some(bounds));
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(4.0))
                                    .rounded_full()
                                    .bg(rgba(0xffffff22)),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .left(px(0.0))
                                    .h(px(4.0))
                                    .w(relative(progress_fraction))
                                    .rounded_full()
                                    .bg(rgb(accent::fill())),
                            )
                            .children(chapter_marks.into_iter().map(|frac| {
                                div()
                                    .absolute()
                                    .left(relative(frac))
                                    .ml(px(-1.0))
                                    .w(px(2.0))
                                    .h(px(4.0))
                                    .bg(rgba(0x000000b0))
                            }))
                            .when(has_video, |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .left(relative(progress_fraction))
                                        .ml(px(-5.0))
                                        .size(px(10.0))
                                        .rounded_full()
                                        .bg(rgb(0xffffff)),
                                )
                            })
                            .when_some(hover_tooltip, |el, (frac, time_label, chapter_title)| {
                                let bar_width = self
                                    .progress_bounds
                                    .get()
                                    .map(|b| b.size.width.as_f32())
                                    .unwrap_or(0.0);
                                let text_chars = time_label.chars().count()
                                    + chapter_title
                                        .as_deref()
                                        .map(|t| t.chars().count() + 3)
                                        .unwrap_or(0);
                                let max_tip_w = bar_width.clamp(140.0, 300.0);
                                let est_w = (text_chars as f32 * 6.5 + 18.0).min(max_tip_w);
                                let center_x = frac * bar_width;

                                let mut tip = div()
                                    .absolute()
                                    .bottom(px(22.0))
                                    .max_w(px(max_tip_w))
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(0x1f1f2a))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .shadow_md()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1p5()
                                    .text_xs()
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child(time_label),
                                    );

                                if let Some(title) = chapter_title {
                                    tip = tip
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .text_color(rgb(TEXT_MUTED))
                                                .child("·"),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(title),
                                        );
                                }

                                tip = if bar_width <= 0.0 || center_x - est_w * 0.5 <= 0.0 {
                                    tip.left(px(0.0))
                                } else if center_x + est_w * 0.5 >= bar_width {
                                    tip.right(px(0.0))
                                } else {
                                    tip.left(px(center_x - est_w * 0.5))
                                };

                                el.child(tip)
                            }),
                    )
                    .child(
                        div()
                            .w(px(44.0))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .whitespace_nowrap()
                            .child(format_time(duration_for_label)),
                    ),
            )
        })
        .child(
            // Row 2: 3 balanced control groups
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .w_full()
                .child(
                    // Left: Mute + clickable volume bar + %
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_start()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .id("mute-btn")
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                .cursor_pointer()
                                .text_color(rgb(TEXT_PRIMARY))
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_mute(cx)))
                                .child(icons::icon(volume_icon(effective_vol), 18.0)),
                        )
                        .child(
                            div()
                                .id("volume-bar")
                                .relative()
                                .flex_shrink_0()
                                .w(px(68.0))
                                .h(px(16.0))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, event: &MouseDownEvent, _, cx| {
                                        cx.stop_propagation();
                                        let Some(bounds) = this.volume_bounds.get() else {
                                            return;
                                        };
                                        let width = bounds.size.width.as_f32();
                                        if width > 0.0 {
                                            this.dragging_volume = true;
                                            let rel_x = (event.position.x - bounds.left()).as_f32();
                                            let vol =
                                                ((rel_x / width).clamp(0.0, 1.0) * 100.0) as f64;
                                            this.player.set_volume(vol);
                                            this.playback.volume = vol;
                                            if vol > 0.0 && this.playback.muted {
                                                this.player.toggle_mute();
                                                this.playback.muted = false;
                                            }
                                            this.note_user_activity();
                                            cx.notify();
                                        }
                                    }),
                                )
                                .child(
                                    canvas(
                                        move |bounds, _, _| {
                                            volume_bounds.set(Some(bounds));
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(4.0))
                                        .rounded_full()
                                        .bg(rgba(0xffffff22)),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .left(px(0.0))
                                        .h(px(4.0))
                                        .w(relative(vol_fraction))
                                        .rounded_full()
                                        .bg(rgb(0xffffff)),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .left(relative(vol_fraction))
                                        .ml(px(-4.0))
                                        .size(px(8.0))
                                        .rounded_full()
                                        .bg(rgb(0xffffff)),
                                ),
                        )
                        .when(fit.volume_percent, |el| {
                            el.child(
                                div()
                                    .w(px(36.0))
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child(volume_text),
                            )
                        }),
                )
                .child(
                    // Center: Prev · -10s · Play/Pause · +10s · Next
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .flex_shrink_0()
                        .gap_1()
                        .when(fit.previous_next, |el| el.child(
                            div()
                                .id("prev-video-btn")
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                .cursor_pointer()
                                .text_sm()
                                .text_color(rgb(TEXT_SECONDARY))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.play_adjacent_video(-1, Some(window), cx);
                                }))
                                .child(icons::icon(icons::Icon::SkipBack, 16.0))))
                        .when(show_skip_buttons, |el| {
                            el.child(
                                div()
                                    .id("seek-back-btn")
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_0p5()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.has_active_playback_session() {
                                            this.player.seek_relative(-10.0);
                                            this.note_user_activity();
                                            cx.notify();
                                        }
                                    }))
                                    .child(icons::icon(icons::Icon::RotateCcw, 13.0))
                                    .child("10"),
                            )
                        })
                        .child(
                            div()
                                .id("play-pause-btn")
                                .w(px(40.0))
                                .h(px(32.0))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(rgb(accent::fill()))
                                .hover(|s| s.bg(rgb(accent::hover())))
                                .cursor_pointer()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(accent::on_fill()))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if this.has_active_playback_session() {
                                        this.player.toggle_pause();
                                        this.playback.paused = !this.playback.paused;
                                        this.note_user_activity();
                                        cx.notify();
                                    } else {
                                        this.play_adjacent_video(1, Some(window), cx);
                                    }
                                }))
                                .child(icons::icon(
                                    if !has_video || state.paused {
                                        icons::Icon::Play
                                    } else {
                                        icons::Icon::Pause
                                    },
                                    16.0,
                                )),
                        )
                        .when(show_skip_buttons, |el| {
                            el.child(
                                div()
                                    .id("seek-fwd-btn")
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_0p5()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.has_active_playback_session() {
                                            this.player.seek_relative(10.0);
                                            this.note_user_activity();
                                            cx.notify();
                                        }
                                    }))
                                    .child(icons::icon(icons::Icon::RotateCw, 13.0))
                                    .child("10"),
                            )
                        })
                        .when(fit.previous_next, |el| el.child(
                            div()
                                .id("next-video-btn")
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                .cursor_pointer()
                                .text_sm()
                                .text_color(rgb(TEXT_SECONDARY))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.play_adjacent_video(1, Some(window), cx);
                                }))
                                .child(icons::icon(icons::Icon::SkipForward, 16.0)))),
                )
                .child(
                    // Right: Playlist Auto badge · Speed · CC · Stream badge · Fullscreen
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .when_some(playlist_badge.filter(|_| fit.badges), |el, label| {
                            el.child(
                                div()
                                    .id("playlist-badge")
                                    .flex_shrink_0()
                                    .px_2()
                                    .py_1()
                                    .rounded_full()
                                    .bg(rgba(accent::tint(0x24)))
                                    .hover(|s| s.bg(rgba(accent::tint(0x4d))))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        // A second click closes the panel, like the panel buttons.
                                        if this.show_info_sidebar
                                            && this.info_tab() == RightSidebarTab::Playlist
                                        {
                                            this.show_info_sidebar = false;
                                            cx.notify();
                                        } else {
                                            this.open_right_sidebar_tab(
                                                RightSidebarTab::Playlist,
                                                cx,
                                            );
                                        }
                                    }))
                                    .border_1()
                                    .border_color(rgba(accent::tint(0x4d)))
                                    .text_xs()
                                    .text_color(rgb(accent::text()))
                                    .whitespace_nowrap()
                                    .child(label),
                            )
                        })
                        .when(fit.speed_subtitles, |el| el.child(
                            div()
                                .id("speed-btn")
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(BG_BUTTON))
                                .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if (state.speed - 1.0).abs() > 0.05 {
                                    rgb(accent::text())
                                } else {
                                    rgb(TEXT_PRIMARY)
                                })
                                .whitespace_nowrap()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cycle_speed(cx);
                                    this.note_user_activity();
                                }))
                                .child(speed_label)))
                        .when_some(
                            self.render_quality_picker(cx)
                                .filter(|_| fit.speed_subtitles),
                            |el, picker| el.child(picker),
                        )
                        .when_some(
                            self.render_audio_picker(cx)
                                .filter(|_| fit.speed_subtitles),
                            |el, picker| el.child(picker),
                        )
                        .when_some(
                            self.render_subtitle_picker(cx)
                                .filter(|_| fit.speed_subtitles),
                            |el, picker| el.child(picker),
                        )
                        .when_some(quick_actions.filter(|_| fit.actions), |el, actions| {
                            el.child(actions)
                        })
                        .when(
                            if jumps_to_live { fit.speed_subtitles } else { fit.badges },
                            |el| el.child(if jumps_to_live {
                            let tip: SharedString = tr(lang, "live.jump_live_edge").into();
                            div()
                                .id("sync-live-edge-btn")
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(rgba(0xef444428))
                                .hover(|s| s.bg(rgba(0xef444444)))
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(0xfca5a5))
                                .whitespace_nowrap()
                                .tooltip(move |_, cx| Self::tooltip_view(tip.clone(), cx))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.player.seek_live_edge();
                                    this.playback.paused = false;
                                    this.note_user_activity();
                                    cx.notify();
                                }))
                                .child(format!("● {}", tr(lang, "live.badge")))
                                .into_any_element()
                        } else {
                            div()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(rgba(0xffffff10))
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .whitespace_nowrap()
                                .child(badge_label)
                                .into_any_element()
                        }),
                        )
                        .child(
                            div()
                                .id("transport-fullscreen-btn")
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                .cursor_pointer()
                                .text_sm()
                                .text_color(rgb(TEXT_PRIMARY))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    window.toggle_fullscreen();
                                    this.note_user_activity();
                                    cx.notify();
                                }))
                                .child(icons::icon(icons::Icon::Maximize, 15.0)),
                        ),
                ),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_icon_follows_the_audible_volume() {
        assert_eq!(volume_icon(0.0), icons::Icon::VolumeX);
        assert_eq!(volume_icon(49.0), icons::Icon::Volume1);
        assert_eq!(volume_icon(50.0), icons::Icon::Volume2);
    }

    #[test]
    fn playback_session_needs_a_video_a_stream_or_a_url() {
        assert!(!playback_session_active(false, false, None));
        assert!(!playback_session_active(false, false, Some("   ")));
        assert!(playback_session_active(true, false, None));
        assert!(playback_session_active(false, true, None));
        assert!(playback_session_active(
            false,
            false,
            Some("https://example.com/v.mp4")
        ));
    }
}
