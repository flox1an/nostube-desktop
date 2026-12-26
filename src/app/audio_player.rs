//! Spotify-inspired Audio Player stage (`MainViewMode::AudioPlayer`):
//! - Dynamic two-color cover-art gradient + soft blurred cover backdrop
//! - Centered large square cover art with crisp elevation
//! - Clean music-first transport controls (scrubbable progress bar, large circular Play/Pause,
//!   previous/next track, shuffle, repeat, volume slider)

use super::audio_layout::{Full, PADDING, PlayerLayout, player_layout};
use crate::audio::palette::CoverPalette;
use crate::*;
use gpui::{linear_color_stop, linear_gradient};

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

        let viewport = window.viewport_size();
        let (viewport_w, viewport_h) = (viewport.width.as_f32(), viewport.height.as_f32());
        let layout = player_layout(viewport_w, viewport_h);
        let (full, cover_px) = match layout {
            PlayerLayout::Full(full) => (Some(full), full.cover),
            PlayerLayout::Compact { cover } => (None, Some(cover)),
            PlayerLayout::Mini(_) => (None, None),
        };
        // What the compact layout shows is only the cover and the bar.
        let shows = full.unwrap_or(Full {
            wide: false,
            cover: None,
            column: 0.0,
            large_title: false,
            utilities: false,
            album_line: false,
            genres: false,
            description: false,
            modes: false,
            volume_slider: false,
            queue_position: false,
        });

        let state = &self.playback;
        let duration = self.audio_duration();
        let (display_pos, _) = self.audio_progress();

        let has_prev = self.audio.adjacent_track(-1).is_some();
        let has_next = self.audio.adjacent_track(1).is_some();
        let queue_pos = self.audio.queue_position();
        let artist_name = track.artist.clone();
        let uploader = track.pubkey.clone();
        let clickable_author = is_real_author_pubkey(&track.pubkey);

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

        let cover_box = cover_px.map(|side| {
            div()
                .relative()
                .flex_shrink_0()
                .w(px(side))
                .h(px(side))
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
                    // The box does not clip the picture to its round corners.
                    img(image)
                        .size_full()
                        .rounded_2xl()
                        .object_fit(ObjectFit::Cover)
                        .into_any_element()
                } else {
                    div()
                        .text_color(rgba(0xffffff55))
                        .child(icons::icon(icons::Icon::Radio, side * 0.22))
                        .into_any_element()
                })
                .when(track.preview_only && side >= 140.0, |el| {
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
                })
        });

        let progress_bar = div()
            .flex()
            .flex_col()
            .gap_1p5()
            .w_full()
            .child(self.audio_seek_slider(palette.accent, cx))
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
            .relative()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .when(shows.column >= 300.0, |el| el.gap_4())
            .when(shows.column < 300.0, |el| el.gap_3())
            .children(
                shows
                    .modes
                    .then(|| self.audio_shuffle_button(palette.accent, cx)),
            )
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
            )
            .children(
                shows
                    .modes
                    .then(|| self.audio_repeat_button(palette.accent, cx)),
            )
            // Outside the row, so that the play button stays in the middle.
            .children((!shows.utilities).then(|| {
                div()
                    .absolute()
                    .right_0()
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .child(self.audio_mute_button(cx))
            }));

        let bottom_utilities = div()
            .flex()
            .flex_row()
            .items_center()
            .w_full()
            .pt_1()
            // Both sides are equally wide, so that the counter sits in the middle.
            .child(
                div().flex_1().flex_basis(px(0.0)).flex().child(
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
                ),
            )
            .when_some(
                queue_pos.filter(|_| shows.queue_position),
                |el, (idx, total)| {
                    el.child(
                        div()
                            .text_xs()
                            .text_color(rgba(0xffffff88))
                            .child(format!("{idx} / {total}")),
                    )
                },
            )
            .child(
                div()
                    .flex_1()
                    .flex_basis(px(0.0))
                    .flex()
                    .justify_end()
                    .child(if shows.volume_slider {
                        self.audio_volume_control(cx)
                    } else {
                        self.audio_mute_button(cx)
                    }),
            );

        let track_info = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .child(
                div()
                    .w_full()
                    .text_center()
                    .when(shows.large_title, |el| el.text_2xl())
                    .when(!shows.large_title, |el| el.text_base())
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(0xffffff))
                    .truncate()
                    .child(track.title.clone()),
            )
            .child(if clickable_author {
                div()
                    .id("audio-player-artist-btn")
                    .max_w_full()
                    .truncate()
                    .cursor_pointer()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgba(0xffffffcc))
                    .hover(|s| s.text_color(rgb(palette.accent)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_audio_artist(artist_name.clone(), uploader.clone(), cx);
                    }))
                    .child(track.artist.clone())
                    .into_any_element()
            } else {
                div()
                    .max_w_full()
                    .truncate()
                    .text_sm()
                    .text_color(rgba(0xffffffcc))
                    .child(track.artist.clone())
                    .into_any_element()
            })
            .when(
                shows.album_line && (album_title.is_some() || extra_meta.is_some()),
                |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_row()
                            .w_full()
                            .overflow_hidden()
                            .whitespace_nowrap()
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
                                            .hover(|s| s.text_color(rgb(palette.accent)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_audio_album(akey.clone(), cx);
                                            }))
                                            .child(alb),
                                    )
                                } else {
                                    el.child(
                                        div().text_xs().text_color(rgba(0xffffff88)).child(alb),
                                    )
                                }
                            })
                            .when_some(extra_meta, |el, extra| {
                                el.child(div().text_xs().text_color(rgba(0xffffff77)).child(extra))
                            }),
                    )
                },
            )
            .when(shows.genres && !genres.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_row()
                        .w_full()
                        .overflow_hidden()
                        .whitespace_nowrap()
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
            .when_some(description.filter(|_| shows.description), |el, desc| {
                el.child(
                    div()
                        .pt_1()
                        .text_center()
                        .text_xs()
                        .text_color(rgba(0xffffff80))
                        .line_clamp(2)
                        .child(desc),
                )
            });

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
            .child(match full {
                _ if let PlayerLayout::Mini(mini) = layout => {
                    let cover =
                        self.image(ImageKind::Cover, track.cover_url.as_deref(), &track.pubkey);
                    self.render_audio_mini(mini, cover, cx)
                }
                Some(full) => div()
                    .relative()
                    .size_full()
                    .flex()
                    .when(full.wide, |el| el.flex_row().gap_10())
                    .when(!full.wide, |el| el.flex_col().gap_5())
                    .items_center()
                    .justify_center()
                    .p(px(PADDING))
                    .children(cover_box)
                    .child(
                        div()
                            .w(px(full.column))
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_3()
                            .child(track_info)
                            .child(progress_bar)
                            .child(transport_controls)
                            .when(full.utilities, |el| el.child(bottom_utilities)),
                    )
                    .into_any_element(),
                None => div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(0.0))
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .justify_center()
                            .children(cover_box),
                    )
                    .children(self.render_compact_audio_bar(viewport_w, viewport_h, false, cx))
                    .into_any_element(),
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_remaining_counts_down() {
        assert_eq!(format_remaining(74.0, 202.0), "-2:08");
        assert_eq!(format_remaining(250.0, 200.0), "-0:00");
        assert_eq!(format_remaining(10.0, 0.0), "0:00");
    }
}
