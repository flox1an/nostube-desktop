//! Spotify-inspired Audio Player stage (`MainViewMode::AudioPlayer`):
//! - Dynamic two-color cover-art gradient + soft blurred cover backdrop
//! - Centered large square cover art with crisp elevation
//! - Clean music-first transport controls (scrubbable progress bar, large circular Play/Pause,
//!   previous/next track, ±10s seek, volume slider)

use crate::audio::palette::CoverPalette;
use crate::*;
use gpui::{linear_color_stop, linear_gradient};

const COVER_MAX_PX: f32 = 300.0;
const COVER_MIN_PX: f32 = 190.0;

/// Responsive square cover art side length based on viewport height.
fn cover_side_px(viewport_height: f32) -> f32 {
    (viewport_height * 0.38).clamp(COVER_MIN_PX, COVER_MAX_PX)
}

/// Formats remaining time as `-MM:SS` (or `0:00` when duration is unknown).
fn format_remaining(position: f64, duration: f64) -> String {
    if duration <= 0.0 {
        return "0:00".to_owned();
    }
    let rem = (duration - position).max(0.0);
    format!("-{}", format_time(rem))
}

impl NosTubeApp {
    pub(crate) fn render_audio_player(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let Some(track) = self.audio.selected.as_ref() else {
            return div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(BG_CANVAS))
                .text_sm()
                .text_color(rgb(TEXT_SECONDARY))
                .child(tr(lang, "audio.empty"))
                .into_any_element();
        };

        let cover_slot = self.image(ImageKind::Cover, track.cover_url.as_deref(), &track.pubkey);
        let palette_key = track.cover_url.as_deref().unwrap_or(track.id.as_str());
        let (palette, blurred_bg): (CoverPalette, Option<Arc<RenderImage>>) =
            if let Some(loaded) = cover_slot.loaded.as_ref() {
                (
                    self.images.cover_palette(palette_key, loaded),
                    Some(self.images.blurred_copy(palette_key, loaded)),
                )
            } else {
                (CoverPalette::default(), None)
            };

        let viewport_h = window.viewport_size().height.as_f32();
        let cover_px = cover_side_px(viewport_h);

        let state = &self.playback;
        let duration = if state.duration > 0.0 {
            state.duration
        } else {
            track.duration_secs as f64
        };
        let display_pos = self.seek_preview_secs.unwrap_or(state.position).max(0.0);
        let progress_frac = if duration > 0.0 {
            (display_pos / duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let audible_vol = if state.muted {
            0.0
        } else {
            state.volume.clamp(0.0, 100.0)
        };
        let vol_frac = (audible_vol / 100.0) as f32;
        let vol_icon = if audible_vol <= 0.0 {
            icons::Icon::VolumeX
        } else if audible_vol < 50.0 {
            icons::Icon::Volume1
        } else {
            icons::Icon::Volume2
        };

        let has_prev = self.audio.adjacent_track(-1).is_some();
        let has_next = self.audio.adjacent_track(1).is_some();
        let queue_pos = self.audio.queue_position();
        let author_pubkey = track.pubkey.clone();
        let clickable_author = is_real_author_pubkey(&author_pubkey);

        let album_key = self
            .audio
            .catalog
            .album_key_for_track(track)
            .map(str::to_owned);
        let album_title = track
            .album
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned);
        let extra_meta: Option<String> = {
            let mut parts = Vec::new();
            if let Some(rel) = track.released.as_deref().filter(|s| !s.is_empty()) {
                parts.push(rel.chars().take(4).collect());
            }
            if let Some(fmt) = track.format.as_deref().filter(|s| !s.is_empty()) {
                parts.push(fmt.to_owned());
            }
            (!parts.is_empty()).then(|| parts.join(" · "))
        };
        let genres: Vec<String> = track.tags.iter().take(4).cloned().collect();
        let description = (!track.description.trim().is_empty())
            .then(|| truncate_chars(&single_line(&track.description), 160));

        let progress_bounds = self.progress_bounds.clone();
        let volume_bounds = self.volume_bounds.clone();

        let cover_box = div()
            .relative()
            .w(px(cover_px))
            .h(px(cover_px))
            .rounded_2xl()
            .overflow_hidden()
            .bg(linear_gradient(
                135.0,
                linear_color_stop(rgb(palette.top), 0.0),
                linear_color_stop(rgb(palette.bottom), 1.0),
            ))
            .border_1()
            .border_color(rgba(0xffffff26))
            .shadow_lg()
            .flex()
            .items_center()
            .justify_center()
            .children(cover_slot.observer)
            .child(if let Some(image) = cover_slot.loaded {
                img(image)
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element()
            } else {
                div()
                    .text_color(rgba(0xffffff55))
                    .child(icons::icon(icons::Icon::Radio, 64.0))
                    .into_any_element()
            })
            .when(track.preview_only, |el| {
                el.child(
                    div()
                        .absolute()
                        .top_3()
                        .left_3()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(rgba(0x000000b8))
                        .border_1()
                        .border_color(rgba(0xfde68a55))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xfde68a))
                        .child(tr(lang, "audio.preview")),
                )
            });

        let progress_bar = div()
            .flex()
            .flex_col()
            .gap_1p5()
            .w_full()
            .child(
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
                                let frac = ((event.position.x.as_f32() - bounds.origin.x.as_f32())
                                    / bounds.size.width.as_f32())
                                .clamp(0.0, 1.0);
                                let dur = if this.playback.duration > 0.0 {
                                    this.playback.duration
                                } else {
                                    this.audio
                                        .selected
                                        .as_ref()
                                        .map(|t| t.duration_secs as f64)
                                        .unwrap_or(0.0)
                                };
                                if dur > 0.0 {
                                    let target = f64::from(frac) * dur;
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
                            .relative()
                            .w_full()
                            .h(px(5.0))
                            .rounded_full()
                            .bg(rgba(0xffffff28))
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(progress_frac))
                                    .rounded_full()
                                    .bg(rgb(palette.accent)),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .top(px(-4.0))
                                    .left(relative(progress_frac))
                                    .ml(px(-6.5))
                                    .size(px(13.0))
                                    .rounded_full()
                                    .bg(rgb(0xffffff))
                                    .shadow_md(),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .text_color(rgba(0xffffffaa))
                    .child(format_time(display_pos))
                    .child(if state.buffering {
                        tr(lang, "common.loading").to_owned()
                    } else {
                        format_remaining(display_pos, duration)
                    }),
            );

        let transport_controls = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .gap_5()
            .child(
                div()
                    .id("audio-prev-btn")
                    .size(px(38.0))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(if has_prev {
                        rgb(0xffffff)
                    } else {
                        rgba(0xffffff44)
                    })
                    .when(has_prev, |el| {
                        el.cursor_pointer()
                            .hover(|s| s.bg(rgba(0xffffff1a)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.step_audio_track(-1, cx);
                            }))
                    })
                    .child(icons::icon(icons::Icon::SkipBack, 20.0)),
            )
            .child(
                div()
                    .id("audio-back10-btn")
                    .size(px(36.0))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_color(rgba(0xffffffcc))
                    .hover(|s| s.bg(rgba(0xffffff1a)).text_color(rgb(0xffffff)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.player.seek_relative(-10.0);
                        cx.notify();
                    }))
                    .child(icons::icon(icons::Icon::RotateCcw, 17.0)),
            )
            .child(
                div()
                    .id("audio-play-pause-btn")
                    .size(px(58.0))
                    .rounded_full()
                    .bg(rgb(0xffffff))
                    .hover(|s| s.bg(rgb(0xe8e8ee)))
                    .cursor_pointer()
                    .shadow_lg()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(0x0b0b10))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_playback(cx);
                    }))
                    .child(icons::icon(
                        if state.paused {
                            icons::Icon::Play
                        } else {
                            icons::Icon::Pause
                        },
                        24.0,
                    )),
            )
            .child(
                div()
                    .id("audio-fwd10-btn")
                    .size(px(36.0))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_color(rgba(0xffffffcc))
                    .hover(|s| s.bg(rgba(0xffffff1a)).text_color(rgb(0xffffff)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.player.seek_relative(10.0);
                        cx.notify();
                    }))
                    .child(icons::icon(icons::Icon::RotateCw, 17.0)),
            )
            .child(
                div()
                    .id("audio-next-btn")
                    .size(px(38.0))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(if has_next {
                        rgb(0xffffff)
                    } else {
                        rgba(0xffffff44)
                    })
                    .when(has_next, |el| {
                        el.cursor_pointer()
                            .hover(|s| s.bg(rgba(0xffffff1a)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.step_audio_track(1, cx);
                            }))
                    })
                    .child(icons::icon(icons::Icon::SkipForward, 20.0)),
            );

        let bottom_utilities = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .w_full()
            .pt_1()
            .child(
                div()
                    .id("audio-back-grid-btn")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1p5()
                    .px_3()
                    .py_1p5()
                    .rounded_full()
                    .bg(rgba(0xffffff14))
                    .hover(|s| s.bg(rgba(0xffffff24)))
                    .cursor_pointer()
                    .text_xs()
                    .text_color(rgba(0xffffffdd))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_audio_view(cx);
                    }))
                    .child(icons::icon(icons::Icon::ArrowLeft, 13.0))
                    .child(tr(lang, "audio.title")),
            )
            .when_some(queue_pos, |el, (idx, total)| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(rgba(0xffffff88))
                        .child(format!("{idx} / {total}")),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("audio-mute-btn")
                            .p_1()
                            .rounded_full()
                            .hover(|s| s.bg(rgba(0xffffff1a)))
                            .cursor_pointer()
                            .text_color(rgba(0xffffffcc))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_mute(cx);
                            }))
                            .child(icons::icon(vol_icon, 15.0)),
                    )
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
                                        let frac = ((event.position.x.as_f32()
                                            - bounds.origin.x.as_f32())
                                            / bounds.size.width.as_f32())
                                        .clamp(0.0, 1.0);
                                        let vol = f64::from(frac) * 100.0;
                                        this.dragging_volume = true;
                                        this.playback.volume = vol;
                                        this.playback.muted = false;
                                        this.player.set_volume(vol);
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
                                    .bg(rgba(0xffffff28))
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(vol_frac))
                                            .rounded_full()
                                            .bg(rgb(0xffffff)),
                                    ),
                            ),
                    ),
            );

        div()
            .id("audio-player-stage")
            .relative()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_hidden()
            .bg(linear_gradient(
                145.0,
                linear_color_stop(rgb(palette.top), 0.0),
                linear_color_stop(rgb(palette.bottom), 1.0),
            ))
            .when_some(blurred_bg, |el, blurred| {
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .opacity(0.24)
                        .child(img(blurred).size_full().object_fit(ObjectFit::Cover)),
                )
            })
            .child(
                // Soft vertical darkening scrim for effortless text contrast.
                div().absolute().inset_0().bg(linear_gradient(
                    180.0,
                    linear_color_stop(rgba(0x0b0b1228), 0.0),
                    linear_color_stop(rgba(0x09090fd6), 1.0),
                )),
            )
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .px_8()
                    .py_6()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(520.0))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_5()
                            .child(cover_box)
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .w_full()
                                            .text_center()
                                            .text_2xl()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(0xffffff))
                                            .truncate()
                                            .child(track.title.clone()),
                                    )
                                    .child(if clickable_author {
                                        div()
                                            .id("audio-player-artist-btn")
                                            .cursor_pointer()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgba(0xffffffcc))
                                            .hover(|s| s.text_color(rgb(palette.accent)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_audio_artist(author_pubkey.clone(), cx);
                                            }))
                                            .child(track.artist.clone())
                                            .into_any_element()
                                    } else {
                                        div()
                                            .text_sm()
                                            .text_color(rgba(0xffffffcc))
                                            .child(track.artist.clone())
                                            .into_any_element()
                                    })
                                    .when(album_title.is_some() || extra_meta.is_some(), |el| {
                                        el.child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .flex_wrap()
                                                .items_center()
                                                .justify_center()
                                                .gap_1p5()
                                                .when_some(album_title, |el, alb| {
                                                    if let Some(akey) = album_key {
                                                        el.child(
                                                            div()
                                                                .id("audio-player-album-btn")
                                                                .cursor_pointer()
                                                                .text_xs()
                                                                .text_color(rgba(0xffffffaa))
                                                                .hover(|s| {
                                                                    s.text_color(
                                                                        rgb(palette.accent),
                                                                    )
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.open_audio_album(
                                                                            akey.clone(),
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child(alb),
                                                        )
                                                    } else {
                                                        el.child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(rgba(0xffffff88))
                                                                .child(alb),
                                                        )
                                                    }
                                                })
                                                .when_some(extra_meta, |el, extra| {
                                                    el.child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(rgba(0xffffff77))
                                                            .child(extra),
                                                    )
                                                }),
                                        )
                                    })
                                    .when(!genres.is_empty(), |el| {
                                        el.child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .flex_wrap()
                                                .justify_center()
                                                .gap_1p5()
                                                .pt_1()
                                                .children(genres.into_iter().map(|g| {
                                                    div()
                                                        .px_2()
                                                        .py_0p5()
                                                        .rounded_full()
                                                        .bg(rgba(0xffffff16))
                                                        .text_size(px(11.0))
                                                        .text_color(rgba(0xffffffcc))
                                                        .child(format!("#{g}"))
                                                })),
                                        )
                                    })
                                    .when_some(description, |el, desc| {
                                        el.child(
                                            div()
                                                .pt_1()
                                                .text_center()
                                                .text_xs()
                                                .text_color(rgba(0xffffff80))
                                                .line_clamp(2)
                                                .child(desc),
                                        )
                                    }),
                            )
                            .child(progress_bar)
                            .child(transport_controls)
                            .child(bottom_utilities),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_side_clamps_smoothly() {
        assert_eq!(cover_side_px(400.0), COVER_MIN_PX);
        assert_eq!(cover_side_px(1200.0), COVER_MAX_PX);
    }

    #[test]
    fn format_remaining_counts_down() {
        assert_eq!(format_remaining(74.0, 202.0), "-2:08");
        assert_eq!(format_remaining(250.0, 200.0), "-0:00");
        assert_eq!(format_remaining(10.0, 0.0), "0:00");
    }
}
