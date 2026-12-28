//! Dedicated Artist Page (`MainViewMode::AudioArtist`) and Album Page (`MainViewMode::AudioAlbum`)
//! backed by the local SQLite Audio Catalog Index with virtualized tracklists.

use std::sync::Arc;

use gpui::{linear_color_stop, linear_gradient};

use super::virtual_rows::{RowOffsets, virtual_rows};
use crate::accent;
use crate::audio::AudioTrack;
use crate::audio::catalog_db::AudioSourceFilter;
use crate::audio::palette::CoverPalette;
use crate::*;

pub(super) const TRACK_ROW_HEIGHT: f32 = 56.0;
const ARTIST_ALBUM_MIN_CARD_WIDTH: f32 = 185.0;
const ARTIST_ALBUM_MAX_COLS: usize = 8;

/// Computes `(card_width, columns)` for the Artist page's album grid, subtracting the extra
/// 8 px of horizontal padding (`px_6` vs `page_grid_width`'s `px_5` baseline).
pub(crate) fn artist_album_grid_layout(page_grid_width: f32) -> (f32, usize) {
    let available = (page_grid_width - 8.0).max(240.0);
    grid_card_width(
        available,
        ARTIST_ALBUM_MIN_CARD_WIDTH,
        super::audio_view::AUDIO_CARD_GAP,
        ARTIST_ALBUM_MAX_COLS,
    )
}

impl NosTubeApp {
    pub(crate) fn render_track_list_row(
        &self,
        id_prefix: &'static str,
        idx: usize,
        track: &AudioTrack,
        queue: &[AudioTrack],
        show_album_col: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let is_current = self
            .audio
            .selected
            .as_ref()
            .is_some_and(|s| s.id == track.id);
        let cover_slot = self.image(ImageKind::Cover, track.cover_url.as_deref(), &track.pubkey);
        let num = track
            .track_number
            .map(|n| n.to_string())
            .unwrap_or_else(|| (idx + 1).to_string());
        let dur = if track.duration_secs > 0 {
            format_time(track.duration_secs as f64)
        } else {
            "—".to_owned()
        };
        let album_label = show_album_col
            .then(|| track.album.as_deref().map(single_line))
            .flatten()
            .filter(|s| !s.is_empty());
        let album_key = self
            .audio
            .catalog
            .album_key_for_track(track)
            .map(str::to_owned);
        let artist_name = track.artist.clone();
        let artist_uploader = track.pubkey.clone();
        let clickable_artist = !track.artist.trim().is_empty();
        let show_local_hint =
            track.is_local() && self.audio.source_filter == AudioSourceFilter::All;
        let format_badge = track
            .is_local()
            .then(|| track.format.clone())
            .flatten()
            .filter(|f| !f.is_empty());
        let click_track = track.clone();
        let click_queue = queue.to_vec();

        let row_group: SharedString = format!("{id_prefix}-row-{idx}").into();

        div()
            .id((id_prefix, idx))
            .group(row_group.clone())
            .w_full()
            .h(px(TRACK_ROW_HEIGHT))
            .px_3()
            .rounded_lg()
            .bg(if is_current {
                rgba(accent::tint(0x24))
            } else {
                rgba(0x00000000)
            })
            .hover(|s| s.bg(rgba(0xffffff10)))
            .cursor_pointer()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .on_click(cx.listener(move |this, _, _, cx| {
                if is_current {
                    this.toggle_playback(cx);
                } else {
                    this.play_audio_track(click_track.clone(), click_queue.clone(), cx);
                }
            }))
            .child(
                div()
                    .relative()
                    .w(px(26.0))
                    .h(px(20.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if is_current {
                        rgb(accent::text())
                    } else {
                        rgb(TEXT_MUTED)
                    })
                    .child(if is_current {
                        icons::icon(
                            if self.playback.paused {
                                icons::Icon::Play
                            } else {
                                icons::Icon::Pause
                            },
                            13.0,
                        )
                        .into_any_element()
                    } else {
                        div()
                            .relative()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .group_hover(row_group.clone(), |s| s.invisible())
                                    .child(num),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .invisible()
                                    .group_hover(row_group, |s| s.visible())
                                    .child(icons::icon(icons::Icon::Play, 13.0)),
                            )
                            .into_any_element()
                    }),
            )
            .child(
                div()
                    .relative()
                    .size(px(38.0))
                    .flex_shrink_0()
                    .rounded_md()
                    .overflow_hidden()
                    .bg(rgb(BG_CARD))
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
                            .text_color(rgba(0xffffff33))
                            .child(icons::icon(icons::Icon::Radio, 16.0))
                            .into_any_element()
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if is_current {
                                        rgb(accent::text())
                                    } else {
                                        rgb(TEXT_PRIMARY)
                                    })
                                    .truncate()
                                    .child(single_line(&track.title)),
                            )
                            .when(track.preview_only, |el| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(rgba(0xfde68a22))
                                        .text_size(px(10.0))
                                        .text_color(rgb(0xfde68a))
                                        .child(tr(lang, "audio.preview")),
                                )
                            }),
                    )
                    .child(if clickable_artist {
                        div()
                            .id(SharedString::from(format!("{id_prefix}-art-{idx}")))
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .hover(|s| s.text_color(rgb(accent::text())))
                            .truncate()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.open_audio_artist(
                                    artist_name.clone(),
                                    artist_uploader.clone(),
                                    cx,
                                );
                            }))
                            .child(single_line(&track.artist))
                            .into_any_element()
                    } else {
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .truncate()
                            .child(single_line(&track.artist))
                            .into_any_element()
                    }),
            )
            .when_some(album_label, |el, album_name| {
                el.child(if let Some(akey) = album_key {
                    div()
                        .id(SharedString::from(format!("{id_prefix}-alb-{idx}")))
                        .w(px(180.0))
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .hover(|s| s.text_color(rgb(accent::text())))
                        .truncate()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open_audio_album(akey.clone(), cx);
                        }))
                        .child(album_name)
                        .into_any_element()
                } else {
                    div()
                        .w(px(180.0))
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .truncate()
                        .child(album_name)
                        .into_any_element()
                })
            })
            .when(show_local_hint || format_badge.is_some(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .flex_shrink_0()
                        .text_color(rgb(TEXT_MUTED))
                        .when(show_local_hint, |inner| {
                            inner.child(icons::icon(icons::Icon::HardDrive, 11.0))
                        })
                        .when_some(format_badge, |inner, fmt| {
                            inner.child(div().text_size(px(10.0)).child(fmt))
                        }),
                )
            })
            .child(
                div()
                    .w(px(48.0))
                    .flex_shrink_0()
                    .text_right()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(dur),
            )
            .into_any_element()
    }

    pub(crate) fn render_audio_artist_page(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let Some(key) = self.audio.active_artist_key.as_deref() else {
            return self.render_audio_grid(window, cx);
        };

        let detail = self.audio.catalog.artist_detail(key);
        let pubkey = detail
            .as_ref()
            .map_or(self.audio.active_artist_uploader.as_str(), |d| {
                d.artist.pubkey.as_str()
            })
            .to_owned();
        let pubkey = pubkey.as_str();
        let (card_width, cols) = artist_album_grid_layout(self.page_grid_width(window));
        let pk_for_channel = pubkey.to_owned();

        let (name, cover_url, albums, tracks) = match detail {
            Some(d) => (d.artist.name, d.artist.cover_url, d.albums, d.tracks),
            None => (
                key.to_owned(),
                self.profiles.get(pubkey).and_then(|p| p.picture.clone()),
                Vec::new(),
                Vec::new(),
            ),
        };

        let cover_slot = self.image(ImageKind::Cover, cover_url.as_deref(), pubkey);
        let palette = cover_slot
            .loaded
            .as_ref()
            .map(|img| {
                self.images
                    .cover_palette(cover_url.as_deref().unwrap_or(pubkey), img)
            })
            .unwrap_or_default();

        let play_all_tracks = tracks.clone();
        let has_tracks = !tracks.is_empty();
        let stats_line = format!(
            "{} · {}",
            tf(lang, "audio.albums_count", &[&albums.len().to_string()]),
            tf(lang, "audio.tracks_count", &[&tracks.len().to_string()]),
        );

        let header = div()
            .w_full()
            .bg(linear_gradient(
                160.0,
                linear_color_stop(rgb(palette.top), 0.0),
                linear_color_stop(rgb(BG_CANVAS), 1.0),
            ))
            .px_6()
            .pt_4()
            .pb_6()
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
                            .id("audio-artist-back-btn")
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1p5()
                            .px_3()
                            .py_1()
                            .rounded_full()
                            .bg(rgba(0xffffff18))
                            .hover(|s| s.bg(rgba(0xffffff28)))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(0xffffff))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.go_back(cx);
                            }))
                            .child(icons::icon(icons::Icon::ArrowLeft, 13.0))
                            .child(tr(lang, "audio.title")),
                    )
                    .when(is_real_author_pubkey(&pk_for_channel), |el| {
                        el.child(
                            div()
                                .id("audio-artist-nostr-profile-btn")
                                .px_3()
                                .py_1()
                                .rounded_full()
                                .bg(rgba(0xffffff16))
                                .hover(|s| s.bg(rgba(0xffffff26)))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(rgba(0xffffffdd))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_author(pk_for_channel.clone(), vec![], cx);
                                }))
                                .child(tr(lang, "audio.open_channel")),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_5()
                    .child(
                        div()
                            .relative()
                            .size(px(120.0))
                            .flex_shrink_0()
                            .rounded_full()
                            .overflow_hidden()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgba(0xffffff28))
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
                                    .child(icons::icon(icons::Icon::User, 42.0))
                                    .into_any_element()
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgba(0xffffffaa))
                                    .child(tr(lang, "audio.artist_label")),
                            )
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(0xffffff))
                                    .truncate()
                                    .child(name),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgba(0xffffffbb))
                                            .child(stats_line),
                                    )
                                    .when(self.audio.artist_loading, |el| {
                                        el.child(
                                            div()
                                                .text_xs()
                                                .text_color(rgba(0xffffff88))
                                                .child(tr(lang, "common.loading")),
                                        )
                                    }),
                            )
                            .when(has_tracks, |el| {
                                el.child(
                                    div().pt_1().child(
                                        div()
                                            .id("audio-artist-play-all")
                                            .w(px(140.0))
                                            .px_4()
                                            .py_1p5()
                                            .rounded_full()
                                            .bg(rgb(palette.accent))
                                            .hover(|s| s.opacity(0.9))
                                            .cursor_pointer()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .justify_center()
                                            .gap_1p5()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(0x0b0b10))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(first) =
                                                    play_all_tracks.first().cloned()
                                                {
                                                    this.open_audio_track(
                                                        first,
                                                        play_all_tracks.clone(),
                                                        cx,
                                                    );
                                                }
                                            }))
                                            .child(icons::icon(icons::Icon::Play, 13.0))
                                            .child(tr(lang, "audio.play_all")),
                                    ),
                                )
                            }),
                    ),
            );

        let albums_section = (!albums.is_empty()).then(|| {
            let cols = cols.max(1);
            let rows: Vec<AnyElement> = albums
                .chunks(cols)
                .enumerate()
                .map(|(row_idx, chunk)| {
                    let base = row_idx * cols;
                    div()
                        .flex()
                        .flex_row()
                        .items_start()
                        .w_full()
                        .gap(px(super::audio_view::AUDIO_CARD_GAP))
                        .children(chunk.iter().enumerate().map(|(col_idx, alb)| {
                            self.render_album_card(
                                "artist-alb",
                                base + col_idx,
                                alb,
                                card_width,
                                cx,
                            )
                        }))
                        .into_any_element()
                })
                .collect();
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_3()
                .px_6()
                .pt_2()
                .pb_4()
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(tr(lang, "audio.albums_heading")),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .gap(px(super::audio_view::AUDIO_CARD_GAP))
                        .children(rows),
                )
        });

        let tracks_arc = Arc::new(tracks);
        let tracks_section: AnyElement = if tracks_arc.is_empty() {
            div()
                .px_6()
                .py_6()
                .text_sm()
                .text_color(rgb(TEXT_SECONDARY))
                .child(if self.audio.artist_loading {
                    tr(lang, "common.loading")
                } else {
                    tr(lang, "audio.empty")
                })
                .into_any_element()
        } else {
            let offsets = RowOffsets::new((0..tracks_arc.len()).map(|_| TRACK_ROW_HEIGHT));
            let rows_tracks = tracks_arc.clone();
            let vlist = virtual_rows(offsets, cx, move |this, i, cx| {
                this.render_track_list_row("artist-trk", i, &rows_tracks[i], &rows_tracks, true, cx)
            });
            div()
                .flex()
                .flex_col()
                .gap_2()
                .px_6()
                .pt_2()
                .pb_6()
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(tr(lang, "audio.tracks_heading")),
                )
                .child(vlist)
                .into_any_element()
        };

        div()
            .id("audio-artist-scroll")
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.page_scroll_handles.audio_artist)
            .bg(rgb(BG_CANVAS))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .child(header)
                    .children(albums_section)
                    .child(tracks_section),
            )
            .into_any_element()
    }

    pub(crate) fn render_audio_album_page(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let Some(album_key) = self.audio.active_album_key.as_deref() else {
            return self.render_audio_grid(window, cx);
        };
        let Some(detail) = self.audio.catalog.album_detail(album_key) else {
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .bg(rgb(BG_CANVAS))
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(tr(lang, "audio.no_albums")),
                )
                .into_any_element();
        };

        let album = detail.album;
        let tracks_arc = Arc::new(detail.tracks);
        let cover_slot = self.image(ImageKind::Cover, album.cover_url.as_deref(), &album.pubkey);
        let palette: CoverPalette = cover_slot
            .loaded
            .as_ref()
            .map(|img| {
                self.images
                    .cover_palette(album.cover_url.as_deref().unwrap_or(&album.album_key), img)
            })
            .unwrap_or_default();

        let artist_name = album.artist.clone();
        let uploader = album.pubkey.clone();
        let channel = album.pubkey.clone();
        let play_tracks = (*tracks_arc).clone();
        let mut meta_parts = Vec::new();
        if let Some(rel) = album.released.as_deref().filter(|s| s.len() >= 4) {
            meta_parts.push(rel.chars().take(4).collect::<String>());
        }
        meta_parts.push(tf(
            lang,
            "audio.tracks_count",
            &[&album.track_count.to_string()],
        ));
        if album.total_duration_secs > 0 {
            meta_parts.push(format_time(album.total_duration_secs as f64));
        }
        let meta_line = meta_parts.join(" · ");

        let header = div()
            .w_full()
            .bg(linear_gradient(
                160.0,
                linear_color_stop(rgb(palette.top), 0.0),
                linear_color_stop(rgb(BG_CANVAS), 1.0),
            ))
            .px_6()
            .pt_4()
            .pb_6()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .child(
                        div()
                            .id("audio-album-back-btn")
                            .w(px(110.0))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1p5()
                            .px_3()
                            .py_1()
                            .rounded_full()
                            .bg(rgba(0xffffff18))
                            .hover(|s| s.bg(rgba(0xffffff28)))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(0xffffff))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.go_back(cx);
                            }))
                            .child(icons::icon(icons::Icon::ArrowLeft, 13.0))
                            .child(tr(lang, "audio.back")),
                    )
                    .child(
                        div()
                            .id("audio-album-nostr-profile-btn")
                            .px_3()
                            .py_1()
                            .rounded_full()
                            .bg(rgba(0xffffff16))
                            .hover(|s| s.bg(rgba(0xffffff26)))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgba(0xffffffdd))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_author(channel.clone(), vec![], cx);
                            }))
                            .child(tr(lang, "audio.open_channel")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_end()
                    .gap_6()
                    .child(
                        div()
                            .relative()
                            .size(px(180.0))
                            .flex_shrink_0()
                            .rounded_xl()
                            .overflow_hidden()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgba(0xffffff24))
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
                                    .text_color(rgba(0xffffff44))
                                    .child(icons::icon(icons::Icon::Radio, 48.0))
                                    .into_any_element()
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgba(0xffffffaa))
                                    .child(album.release_type.to_ascii_uppercase()),
                            )
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(0xffffff))
                                    .truncate()
                                    .child(album.title),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("audio-album-artist-link")
                                            .cursor_pointer()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(0xffffff))
                                            .hover(|s| s.text_color(rgb(palette.accent)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_audio_artist(
                                                    artist_name.clone(),
                                                    uploader.clone(),
                                                    cx,
                                                );
                                            }))
                                            .child(album.artist),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgba(0xffffffaa))
                                            .child(format!("· {meta_line}")),
                                    ),
                            )
                            .when(!album.description.trim().is_empty(), |el| {
                                el.child(
                                    div()
                                        .text_xs()
                                        .text_color(rgba(0xffffff88))
                                        .line_clamp(2)
                                        .child(single_line(&album.description)),
                                )
                            })
                            .when(!play_tracks.is_empty(), |el| {
                                el.child(
                                    div().pt_2().child(
                                        div()
                                            .id("audio-album-play-btn")
                                            .w(px(140.0))
                                            .px_4()
                                            .py_2()
                                            .rounded_full()
                                            .bg(rgb(palette.accent))
                                            .hover(|s| s.opacity(0.9))
                                            .cursor_pointer()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .justify_center()
                                            .gap_1p5()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(0x0b0b10))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(first) = play_tracks.first().cloned() {
                                                    this.open_audio_track(
                                                        first,
                                                        play_tracks.clone(),
                                                        cx,
                                                    );
                                                }
                                            }))
                                            .child(icons::icon(icons::Icon::Play, 14.0))
                                            .child(tr(lang, "audio.play_all")),
                                    ),
                                )
                            }),
                    ),
            );

        let offsets = RowOffsets::new((0..tracks_arc.len()).map(|_| TRACK_ROW_HEIGHT));
        let rows_tracks = tracks_arc.clone();
        let tracklist = virtual_rows(offsets, cx, move |this, i, cx| {
            this.render_track_list_row("album-trk", i, &rows_tracks[i], &rows_tracks, false, cx)
        });

        div()
            .id("audio-album-scroll")
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.page_scroll_handles.audio_album)
            .bg(rgb(BG_CANVAS))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .child(header)
                    .child(div().px_6().pb_6().child(tracklist)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artist_album_grid_fits_within_px6_container_without_overflow() {
        for viewport in [600.0_f32, 960.0, 1280.0, 1440.0, 1920.0, 2560.0] {
            let page_grid = (viewport - 41.0).max(240.0);
            let inner_px6 = viewport - 48.0;
            let (card_width, cols) = artist_album_grid_layout(page_grid);
            let row_width = card_width * cols as f32
                + super::super::audio_view::AUDIO_CARD_GAP * cols.saturating_sub(1) as f32;
            assert!(
                row_width <= inner_px6,
                "viewport {viewport}: row {row_width} > inner {inner_px6} ({card_width}x{cols})"
            );
            assert!(
                inner_px6 - row_width <= 2.0,
                "viewport {viewport}: wasted right margin {}",
                inner_px6 - row_width
            );
        }
    }
}
