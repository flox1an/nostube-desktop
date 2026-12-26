//! The bar at the bottom of the full views while a track is loaded, and the seek and volume
//! sliders it shares with the full-window audio player.

use super::audio_layout::{BarLayout, bar_layout, compact_bar};
use crate::*;

const BAR_HEIGHT: f32 = 80.0;
const COVER_PX: f32 = 56.0;

impl NosTubeApp {
    /// Duration of the loaded track: mpv's, or the event's until mpv knows it.
    pub(crate) fn audio_duration(&self) -> f64 {
        if self.playback.duration > 0.0 {
            return self.playback.duration;
        }
        self.audio
            .selected
            .as_ref()
            .map_or(0.0, |t| t.duration_secs as f64)
    }

    /// Position shown by the sliders and its share of the duration.
    pub(crate) fn audio_progress(&self) -> (f64, f32) {
        let position = self
            .seek_preview_secs
            .unwrap_or(self.playback.position)
            .max(0.0);
        let duration = self.audio_duration();
        let frac = if duration > 0.0 {
            (position / duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        (position, frac)
    }

    pub(crate) fn audio_seek_slider(&self, color: u32, cx: &mut Context<Self>) -> AnyElement {
        let (_, frac) = self.audio_progress();
        let bounds_cell = self.progress_bounds.clone();
        div()
            .id("audio-progress-track")
            .relative()
            .w_full()
            .h(px(20.0))
            .flex()
            .items_center()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if let Some(bounds) = this.progress_bounds.get()
                        && bounds.size.width.as_f32() > 1.0
                    {
                        let frac = ((event.position.x - bounds.origin.x).as_f32()
                            / bounds.size.width.as_f32())
                        .clamp(0.0, 1.0);
                        let duration = this.audio_duration();
                        if duration > 0.0 {
                            let target = f64::from(frac) * duration;
                            this.dragging_seek = true;
                            this.seek_preview_secs = Some(target);
                            this.player.seek_absolute(target);
                            this.last_sent_seek_secs = Some(target);
                            this.last_drag_seek = Instant::now();
                            cx.notify();
                        }
                    }
                }),
            )
            .child(
                canvas(
                    move |bounds, _, _| bounds_cell.set(Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(5.0))
                    .rounded_full()
                    .bg(rgba(0xffffff28))
                    .child(
                        div()
                            .h_full()
                            .w(relative(frac))
                            .rounded_full()
                            .bg(rgb(color)),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(-4.0))
                            .left(relative(frac))
                            .ml(px(-6.5))
                            .size(px(13.0))
                            .rounded_full()
                            .bg(rgb(0xffffff))
                            .shadow_md(),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn audio_mute_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let audible = self.audible_volume();
        let icon = if audible <= 0.0 {
            icons::Icon::VolumeX
        } else if audible < 50.0 {
            icons::Icon::Volume1
        } else {
            icons::Icon::Volume2
        };
        div()
            .id("audio-mute-btn")
            .flex_shrink_0()
            .p_1()
            .rounded_full()
            .hover(|s| s.bg(rgba(0xffffff1a)))
            .cursor_pointer()
            .text_color(rgba(0xffffffcc))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_mute(cx)))
            .child(icons::icon(icon, 15.0))
            .into_any_element()
    }

    fn audible_volume(&self) -> f64 {
        if self.playback.muted {
            0.0
        } else {
            self.playback.volume.clamp(0.0, 100.0)
        }
    }

    /// Mute button and volume slider.
    pub(crate) fn audio_volume_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let audible = (self.audible_volume() / 100.0) as f32;
        let bounds_cell = self.volume_bounds.clone();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(self.audio_mute_button(cx))
            .child(
                div()
                    .id("audio-volume-track")
                    .relative()
                    .w(px(108.0))
                    .h(px(20.0))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if let Some(bounds) = this.volume_bounds.get()
                                && bounds.size.width.as_f32() > 1.0
                            {
                                let frac = ((event.position.x - bounds.origin.x).as_f32()
                                    / bounds.size.width.as_f32())
                                .clamp(0.0, 1.0);
                                let volume = f64::from(frac) * 100.0;
                                this.dragging_volume = true;
                                this.playback.volume = volume;
                                this.player.set_volume(volume);
                                if volume > 0.0 && this.playback.muted {
                                    this.player.toggle_mute();
                                    this.playback.muted = false;
                                }
                                cx.notify();
                            }
                        }),
                    )
                    .child(
                        canvas(
                            move |bounds, _, _| bounds_cell.set(Some(bounds)),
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
                            .bg(rgba(0xffffff28))
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(audible))
                                    .rounded_full()
                                    .bg(rgb(0xffffff)),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// `None` without a track. Only full views show it; the player has its own controls.
    pub(crate) fn render_audio_bar(
        &self,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.is_gallery_mode() {
            return None;
        }
        let track = self.audio.selected.as_ref()?;
        let volume_slider = match bar_layout(width, height) {
            BarLayout::Compact => {
                return self.render_compact_audio_bar(width, height, true, cx);
            }
            BarLayout::Full { volume_slider } => volume_slider,
        };
        let cover = self.image(ImageKind::Cover, track.cover_url.as_deref(), &track.pubkey);
        let (position, _) = self.audio_progress();
        let artist_name = track.artist.clone();
        let uploader = track.pubkey.clone();
        let has_prev = self.audio.adjacent_track(-1).is_some();
        let has_next = self.audio.adjacent_track(1).is_some();

        let skip = |id: &'static str, icon: icons::Icon, enabled: bool, delta: isize| {
            div()
                .id(id)
                .size(px(30.0))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(if enabled {
                    rgb(0xffffff)
                } else {
                    rgba(0xffffff44)
                })
                .when(enabled, |el| {
                    el.cursor_pointer()
                        .hover(|s| s.bg(rgba(0xffffff1a)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.step_audio_track(delta, cx);
                        }))
                })
                .child(icons::icon(icon, 17.0))
        };
        let previous = skip("audio-bar-prev", icons::Icon::SkipBack, has_prev, -1);
        let next = skip("audio-bar-next", icons::Icon::SkipForward, has_next, 1);

        // Both sides are equally wide, so that the play button is in the middle of the bar.
        let side = px((width * 0.26).clamp(170.0, 320.0));
        let now_playing = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .w(side)
            .flex_shrink_0()
            .min_w_0()
            .child(
                div()
                    .id("audio-bar-cover")
                    .size(px(COVER_PX))
                    .flex_shrink_0()
                    .rounded_md()
                    .overflow_hidden()
                    .bg(rgb(BG_CARD))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(|this, _, _, cx| this.exit_gallery_to_player(cx)))
                    .children(cover.observer)
                    .child(if let Some(image) = cover.loaded {
                        img(image)
                            .size_full()
                            .object_fit(ObjectFit::Cover)
                            .into_any_element()
                    } else {
                        div()
                            .text_color(rgba(0xffffff55))
                            .child(icons::icon(icons::Icon::Radio, 22.0))
                            .into_any_element()
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(
                        div()
                            .id("audio-bar-title")
                            .cursor_pointer()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .on_click(cx.listener(|this, _, _, cx| this.exit_gallery_to_player(cx)))
                            .child(single_line(&track.title)),
                    )
                    .child(
                        div()
                            .id("audio-bar-artist")
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                            .truncate()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_audio_artist(artist_name.clone(), uploader.clone(), cx);
                            }))
                            .child(single_line(&track.artist)),
                    ),
            );

        let time = |text: String| {
            div()
                .w(px(44.0))
                .flex_shrink_0()
                .text_center()
                .text_size(px(11.0))
                .text_color(rgb(TEXT_SECONDARY))
                .child(text)
        };
        let transport = div()
            .flex_1()
            .min_w_0()
            .max_w(px(640.0))
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(self.audio_shuffle_button(accent::text(), cx))
                    .child(previous)
                    .child(
                        div()
                            .id("audio-bar-play-pause")
                            .size(px(36.0))
                            .rounded_full()
                            .bg(rgb(0xffffff))
                            .hover(|s| s.bg(rgb(0xe8e8ee)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(0x0b0b10))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_playback(cx)))
                            .child(icons::icon(
                                if self.playback.paused {
                                    icons::Icon::Play
                                } else {
                                    icons::Icon::Pause
                                },
                                17.0,
                            )),
                    )
                    .child(next)
                    .child(self.audio_repeat_button(accent::text(), cx)),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(time(format_time(position)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.audio_seek_slider(0xffffff, cx)),
                    )
                    .child(time(format_time(self.audio_duration()))),
            );

        Some(
            div()
                .id("audio-bar")
                .h(px(BAR_HEIGHT))
                .w_full()
                .flex_shrink_0()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_4()
                .px_4()
                .bg(rgb(BG_ELEVATED))
                .border_t_1()
                .border_color(rgb(BORDER_SUBTLE))
                .child(now_playing)
                .child(transport)
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .w(side)
                        .flex_shrink_0()
                        .child(if volume_slider {
                            self.audio_volume_control(cx)
                        } else {
                            self.audio_mute_button(cx)
                        }),
                )
                .into_any_element(),
        )
    }

    /// One line with the play button and the title, for small windows: below the full views
    /// and in the player.
    pub(crate) fn render_compact_audio_bar(
        &self,
        width: f32,
        height: f32,
        below_views: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let track = self.audio.selected.as_ref()?;
        let shows = compact_bar(width, height);
        let cover = below_views
            .then(|| self.image(ImageKind::Cover, track.cover_url.as_deref(), &track.pubkey));
        let has_prev = self.audio.adjacent_track(-1).is_some();
        let has_next = self.audio.adjacent_track(1).is_some();
        let button = |id: &'static str, icon: icons::Icon, enabled: bool| {
            div()
                .id(id)
                .size(px(28.0))
                .flex_shrink_0()
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(if enabled {
                    rgb(0xffffff)
                } else {
                    rgba(0xffffff44)
                })
                .when(enabled, |el| {
                    el.cursor_pointer().hover(|s| s.bg(rgba(0xffffff1a)))
                })
                .child(icons::icon(icon, 15.0))
        };
        let play = div()
            .id("audio-compact-play-pause")
            .size(px(34.0))
            .flex_shrink_0()
            .rounded_full()
            .bg(rgb(0xffffff))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .text_color(rgb(0x0b0b10))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_playback(cx)))
            .child(icons::icon(
                if self.playback.paused {
                    icons::Icon::Play
                } else {
                    icons::Icon::Pause
                },
                16.0,
            ));
        Some(
            div()
                .id("audio-compact-bar")
                .relative()
                .h(px(shows.height))
                .w_full()
                .flex_shrink_0()
                .flex()
                .flex_col()
                // In the player the cover's colours run through to the bottom edge.
                .when(below_views, |el| el.bg(rgb(BG_ELEVATED)))
                // The slider's knob needs a little air on both sides.
                .when(shows.progress, |el| {
                    el.child(
                        div()
                            .px_2()
                            .h(px(14.0))
                            .flex()
                            .items_center()
                            .child(self.audio_seek_slider(0xffffff, cx)),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .when(shows.progress, |el| el.pb_1())
                        .when_some(cover, |el, cover| {
                            el.child(
                                div()
                                    .id("audio-compact-cover")
                                    .size(px(36.0))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_md()
                                    .overflow_hidden()
                                    .bg(rgb(BG_CARD))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.is_gallery_mode() {
                                            this.exit_gallery_to_player(cx);
                                        }
                                    }))
                                    .children(cover.observer)
                                    .child(if let Some(image) = cover.loaded {
                                        img(image)
                                            .size_full()
                                            .object_fit(ObjectFit::Cover)
                                            .into_any_element()
                                    } else {
                                        div()
                                            .text_color(rgba(0xffffff55))
                                            .child(icons::icon(icons::Icon::Radio, 16.0))
                                            .into_any_element()
                                    }),
                            )
                        })
                        .child(
                            div()
                                .id("audio-compact-title")
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.is_gallery_mode() {
                                        this.exit_gallery_to_player(cx);
                                    }
                                }))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .truncate()
                                        .child(single_line(&track.title)),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .truncate()
                                        .child(single_line(&track.artist)),
                                ),
                        )
                        .when(shows.skip, |el| {
                            el.child(
                                button("audio-compact-prev", icons::Icon::SkipBack, has_prev)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.step_audio_track(-1, cx);
                                    })),
                            )
                        })
                        .child(play)
                        .when(shows.skip, |el| {
                            el.child(
                                button("audio-compact-next", icons::Icon::SkipForward, has_next)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.step_audio_track(1, cx);
                                    })),
                            )
                        })
                        .when(shows.mute, |el| el.child(self.audio_mute_button(cx))),
                )
                .into_any_element(),
        )
    }
}
