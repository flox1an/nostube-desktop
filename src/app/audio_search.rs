//! Grouped, SQLite-FTS5-backed Audio Search results view.
//!
//! Shows Artists, Albums, and Tracks in structured preview sections with instant jump-to-all
//! virtualization, keeping search fast and scannable even across large local libraries.

use std::sync::Arc;

use super::audio_pages::TRACK_ROW_HEIGHT;
use super::audio_view::{ARTIST_CARD_FOOTER_PX, AUDIO_CARD_FOOTER_PX, AUDIO_CARD_GAP};
use super::virtual_rows::{RowOffsets, virtual_rows};
use crate::accent;
use crate::audio::AudioTrack;
use crate::audio::catalog_db::{AlbumSummary, ArtistSummary, AudioCatalogDb, AudioSourceFilter};
use crate::audio::search::{AudioSearchScope, search_catalog};
use crate::*;

const TRACK_PREVIEW_LIMIT: usize = 15;

impl NosTubeApp {
    /// Updates cached audio search results immediately from memory and refines with SQLite FTS5
    /// off the UI thread (for diacritic folding and BM25 ranking).
    pub(crate) fn refresh_audio_search(&mut self, cx: &mut Context<Self>) {
        let query = self.audio.filter.text.trim().to_owned();
        self.audio.search_generation = self.audio.search_generation.wrapping_add(1);
        let generation = self.audio.search_generation;

        if query.is_empty() {
            self.audio.search_results = None;
            self.audio.search_scope = AudioSearchScope::All;
            self.audio._search_task = None;
            return;
        }

        let source = self.audio.source_filter;
        let immediate = search_catalog(&self.audio.catalog, None, &query, source);
        self.audio.search_results = Some(immediate);

        let fts_query = query.clone();
        let task = cx.background_executor().spawn(async move {
            AudioCatalogDb::open_default()
                .and_then(|db| db.search_fts(&fts_query, source, 400))
                .ok()
        });
        self.audio._search_task = Some(cx.spawn(async move |this, cx| {
            let Some(fts_keys) = task.await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                if app.audio.search_generation != generation {
                    return;
                }
                let refined = search_catalog(&app.audio.catalog, Some(&fts_keys), &query, source);
                app.audio.search_results = Some(refined);
                cx.notify();
            });
        }));
    }

    pub(super) fn render_audio_search_results(
        &self,
        card_width: f32,
        cols: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let query = self.audio.filter.text.trim().to_owned();
        let results = match &self.audio.search_results {
            Some(r) if r.query == query && r.source == self.audio.source_filter => r.clone(),
            _ => search_catalog(&self.audio.catalog, None, &query, self.audio.source_filter),
        };

        if results.is_empty() {
            let show_all_sources = self.audio.source_filter != AudioSourceFilter::All;
            return div()
                .px_5()
                .py_8()
                .flex()
                .flex_col()
                .items_start()
                .gap_3()
                .child(div().text_sm().text_color(rgb(TEXT_SECONDARY)).child(tf(
                    lang,
                    "audio.search_empty",
                    &[&query],
                )))
                .when(show_all_sources, |el| {
                    el.child(
                        div()
                            .id("audio-search-all-sources-btn")
                            .px_3()
                            .py_1p5()
                            .rounded_md()
                            .bg(rgb(BG_BUTTON))
                            .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.audio.source_filter = AudioSourceFilter::All;
                                this.refresh_audio_search(cx);
                                cx.notify();
                            }))
                            .child(tr(lang, "audio.search_all_sources")),
                    )
                })
                .into_any_element();
        }

        let scope = self.audio.search_scope;
        let scope_pill = |id: &'static str, label: String, target: AudioSearchScope| {
            let active = scope == target;
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded_full()
                .bg(if active {
                    rgb(accent::fill())
                } else {
                    rgb(BG_BUTTON)
                })
                .hover(|s| {
                    if active {
                        s.bg(rgb(accent::hover()))
                    } else {
                        s.bg(rgb(BG_BUTTON_HOVER))
                    }
                })
                .cursor_pointer()
                .text_xs()
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if active {
                    rgb(accent::on_fill())
                } else {
                    rgb(TEXT_PRIMARY)
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.audio.search_scope = target;
                    this.page_scroll_handles
                        .audio
                        .set_offset(point(px(0.0), px(0.0)));
                    cx.notify();
                }))
                .child(label)
        };

        let mut scope_bar = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_5()
            .pb_3()
            .child(scope_pill(
                "audio-search-scope-all",
                tr(lang, "audio.search_scope_all").to_owned(),
                AudioSearchScope::All,
            ));

        if !results.artists.is_empty() || scope == AudioSearchScope::Artists {
            scope_bar = scope_bar.child(scope_pill(
                "audio-search-scope-artists",
                tf(
                    lang,
                    "audio.tab.artists",
                    &[&results.artists.len().to_string()],
                ),
                AudioSearchScope::Artists,
            ));
        }
        if !results.albums.is_empty() || scope == AudioSearchScope::Albums {
            scope_bar = scope_bar.child(scope_pill(
                "audio-search-scope-albums",
                tf(
                    lang,
                    "audio.tab.albums",
                    &[&results.albums.len().to_string()],
                ),
                AudioSearchScope::Albums,
            ));
        }
        if !results.tracks.is_empty() || scope == AudioSearchScope::Tracks {
            scope_bar = scope_bar.child(scope_pill(
                "audio-search-scope-tracks",
                tf(
                    lang,
                    "audio.tab.tracks",
                    &[&results.tracks.len().to_string()],
                ),
                AudioSearchScope::Tracks,
            ));
        }

        let section_header = |title: &'static str,
                              count: usize,
                              preview_max: usize,
                              show_all_id: &'static str,
                              target: AudioSearchScope,
                              cx: &mut Context<Self>| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(tr(lang, title)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(count.to_string()),
                        ),
                )
                .when(count > preview_max, |el| {
                    el.child(
                        div()
                            .id(show_all_id)
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(accent::text()))
                            .hover(|s| s.bg(rgba(0xffffff0a)))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.audio.search_scope = target;
                                this.page_scroll_handles
                                    .audio
                                    .set_offset(point(px(0.0), px(0.0)));
                                cx.notify();
                            }))
                            .child(tf(lang, "audio.search_show_all", &[&count.to_string()])),
                    )
                })
        };

        let cols = cols.max(1);
        let content: AnyElement = match scope {
            AudioSearchScope::All => {
                let preview_cards = cols.clamp(3, 6);
                let mut sections = div().flex().flex_col().gap_6().px_5().pb_6();

                if !results.artists.is_empty() {
                    let cards: Vec<AnyElement> = results
                        .artists
                        .iter()
                        .take(preview_cards)
                        .enumerate()
                        .map(|(i, artist)| self.render_artist_card(i, artist, card_width, cx))
                        .collect();
                    sections = sections.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(section_header(
                                "audio.search_artists",
                                results.artists.len(),
                                preview_cards,
                                "audio-search-all-artists",
                                AudioSearchScope::Artists,
                                cx,
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_start()
                                    .gap(px(AUDIO_CARD_GAP))
                                    .children(cards),
                            ),
                    );
                }

                if !results.albums.is_empty() {
                    let cards: Vec<AnyElement> = results
                        .albums
                        .iter()
                        .take(preview_cards)
                        .enumerate()
                        .map(|(i, album)| {
                            self.render_album_card("search-alb", i, album, card_width, cx)
                        })
                        .collect();
                    sections = sections.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(section_header(
                                "audio.albums_heading",
                                results.albums.len(),
                                preview_cards,
                                "audio-search-all-albums",
                                AudioSearchScope::Albums,
                                cx,
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_start()
                                    .gap(px(AUDIO_CARD_GAP))
                                    .children(cards),
                            ),
                    );
                }

                if !results.tracks.is_empty() {
                    let preview_tracks: Vec<AudioTrack> = results
                        .tracks
                        .iter()
                        .take(TRACK_PREVIEW_LIMIT)
                        .cloned()
                        .collect();
                    let track_rows: Vec<AnyElement> = preview_tracks
                        .iter()
                        .enumerate()
                        .map(|(i, track)| {
                            self.render_track_list_row(
                                "search-trk",
                                i,
                                track,
                                &results.tracks,
                                true,
                                cx,
                            )
                        })
                        .collect();
                    sections = sections.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(section_header(
                                "audio.tracks_heading",
                                results.tracks.len(),
                                TRACK_PREVIEW_LIMIT,
                                "audio-search-all-tracks",
                                AudioSearchScope::Tracks,
                                cx,
                            ))
                            .child(div().flex().flex_col().children(track_rows)),
                    );
                }

                sections.into_any_element()
            }
            AudioSearchScope::Artists => {
                let artists: Arc<Vec<ArtistSummary>> = Arc::new(results.artists);
                if artists.is_empty() {
                    div()
                        .px_5()
                        .py_6()
                        .text_sm()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(tr(lang, "audio.no_artists"))
                        .into_any_element()
                } else {
                    let art_size = (card_width - 28.0).max(110.0);
                    let row_h = art_size + ARTIST_CARD_FOOTER_PX + 16.0;
                    let n_rows = artists.len().div_ceil(cols);
                    let offsets = RowOffsets::new(
                        (0..n_rows)
                            .map(|r| row_h + if r + 1 < n_rows { AUDIO_CARD_GAP } else { 0.0 }),
                    );
                    let artists_for_rows = artists.clone();
                    let rows = virtual_rows(offsets, cx, move |this, row, cx| {
                        let start = row * cols;
                        let end = (start + cols).min(artists_for_rows.len());
                        div()
                            .flex()
                            .flex_row()
                            .items_start()
                            .w_full()
                            .gap(px(AUDIO_CARD_GAP))
                            .children((start..end).map(|i| {
                                this.render_artist_card(i, &artists_for_rows[i], card_width, cx)
                            }))
                            .into_any_element()
                    });
                    div().px_5().pb_6().child(rows).into_any_element()
                }
            }
            AudioSearchScope::Albums => {
                let albums: Arc<Vec<AlbumSummary>> = Arc::new(results.albums);
                if albums.is_empty() {
                    div()
                        .px_5()
                        .py_6()
                        .text_sm()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(tr(lang, "audio.no_albums"))
                        .into_any_element()
                } else {
                    let cover_size = (card_width - 16.0).max(120.0);
                    let row_h = cover_size + AUDIO_CARD_FOOTER_PX;
                    let n_rows = albums.len().div_ceil(cols);
                    let offsets = RowOffsets::new(
                        (0..n_rows)
                            .map(|r| row_h + if r + 1 < n_rows { AUDIO_CARD_GAP } else { 0.0 }),
                    );
                    let albums_for_rows = albums.clone();
                    let rows = virtual_rows(offsets, cx, move |this, row, cx| {
                        let start = row * cols;
                        let end = (start + cols).min(albums_for_rows.len());
                        div()
                            .flex()
                            .flex_row()
                            .items_start()
                            .w_full()
                            .gap(px(AUDIO_CARD_GAP))
                            .children((start..end).map(|i| {
                                this.render_album_card(
                                    "search-alb-full",
                                    i,
                                    &albums_for_rows[i],
                                    card_width,
                                    cx,
                                )
                            }))
                            .into_any_element()
                    });
                    div().px_5().pb_6().child(rows).into_any_element()
                }
            }
            AudioSearchScope::Tracks => {
                let tracks: Arc<Vec<AudioTrack>> = Arc::new(results.tracks);
                if tracks.is_empty() {
                    div()
                        .px_5()
                        .py_6()
                        .text_sm()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(tr(lang, "audio.empty"))
                        .into_any_element()
                } else {
                    let offsets = RowOffsets::new((0..tracks.len()).map(|_| TRACK_ROW_HEIGHT));
                    let tracks_for_rows = tracks.clone();
                    let vlist = virtual_rows(offsets, cx, move |this, i, cx| {
                        this.render_track_list_row(
                            "search-trk-full",
                            i,
                            &tracks_for_rows[i],
                            &tracks_for_rows,
                            true,
                            cx,
                        )
                    });
                    div().px_5().pb_6().child(vlist).into_any_element()
                }
            }
        };

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(scope_bar)
            .child(content)
            .into_any_element()
    }
}
