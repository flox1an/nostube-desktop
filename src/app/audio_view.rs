//! Audio Hub (`MainViewMode::AudioGrid` with Tracks / Albums / Artists tabs + instant local
//! SQLite filter), virtualized 1:1 cover-art grids for smooth scrolling at hundreds of tracks,
//! and audio playback/navigation orchestration.

use std::sync::Arc;

use gpui::{linear_color_stop, linear_gradient};

use super::virtual_rows::{RowOffsets, virtual_rows};
use crate::accent;
use crate::audio::AudioTrack;
use crate::audio::catalog_db::{
    AlbumSummary, ArtistSummary, AudioCatalogDb, AudioCatalogSnapshot, AudioSourceFilter,
};
use crate::audio::queue::Repeat;
use crate::audio::search::{AudioSearchResults, AudioSearchScope};
use crate::text_edit::{TextEditBuffer, TextInputOptions};
use crate::*;

pub(crate) const AUDIO_FILTER_OPTIONS: TextInputOptions = TextInputOptions {
    multiline: false,
    max_chars: Some(80),
};

pub(super) const AUDIO_CARD_GAP: f32 = 16.0;
/// Fixed vertical chrome below the square cover on track/album cards (title + artist + album + padding).
pub(super) const AUDIO_CARD_FOOTER_PX: f32 = 76.0;
pub(super) const ARTIST_CARD_FOOTER_PX: f32 = 54.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum AudioBrowseTab {
    #[default]
    Tracks,
    Albums,
    Artists,
}

#[derive(Default)]
pub(crate) struct AudioUiState {
    pub(crate) catalog: AudioCatalogSnapshot,
    pub(crate) db_loaded: bool,
    pub(crate) browse_tab: AudioBrowseTab,
    pub(crate) source_filter: AudioSourceFilter,
    pub(crate) search_scope: AudioSearchScope,
    pub(crate) search_results: Option<AudioSearchResults>,
    pub(crate) search_generation: u64,
    pub(crate) filter: TextEditBuffer,
    pub(crate) filter_focused: bool,
    pub(crate) loading: bool,
    pub(crate) local_scanning: bool,
    pub(crate) scan_progress: Option<crate::audio::scanner::ScanProgress>,
    pub(crate) local_scan_started: bool,
    pub(crate) error: Option<String>,
    pub(crate) selected: Option<AudioTrack>,
    pub(crate) queue: Vec<AudioTrack>,
    pub(crate) shuffle: bool,
    pub(crate) repeat: Repeat,
    /// The queue's own order while it is shuffled.
    pub(crate) unshuffled: Vec<AudioTrack>,
    pub(crate) active_artist_key: Option<String>,
    /// Uploader behind the link that opened the artist, for artists not in the catalog yet.
    pub(crate) active_artist_uploader: String,
    pub(crate) artist_loading: bool,
    pub(crate) active_album_key: Option<String>,
    pub(crate) _task: Option<Task<()>>,
    pub(crate) _artist_task: Option<Task<()>>,
    pub(crate) _scan_task: Option<Task<()>>,
    pub(crate) _search_task: Option<Task<()>>,
}

fn load_catalog_snapshot_sync() -> AudioCatalogSnapshot {
    AudioCatalogDb::open_default()
        .and_then(|db| db.snapshot())
        .unwrap_or_default()
}

fn persist_and_snapshot(
    tracks: &[AudioTrack],
    albums: &[crate::audio::AudioAlbumEvent],
) -> anyhow::Result<AudioCatalogSnapshot> {
    let mut db = AudioCatalogDb::open_default()?;
    db.upsert_tracks(tracks)?;
    db.upsert_albums(albums)?;
    db.snapshot()
}

impl NosTubeApp {
    pub(crate) fn ensure_audio_db_loaded(&mut self) {
        if !self.audio.db_loaded {
            self.audio.catalog = load_catalog_snapshot_sync();
            self.audio.db_loaded = true;
        }
    }

    pub(crate) fn open_audio_view(&mut self, cx: &mut Context<Self>) {
        self.ensure_audio_db_loaded();
        self.main_view_mode = MainViewMode::AudioGrid;
        self.community.active_input = community_ui::ActiveCommunityInput::None;
        if !self.settings.music_folders.is_empty()
            && !self.audio.local_scan_started
            && !self.audio.catalog.has_local_tracks()
        {
            self.scan_local_music_folders(false, cx);
        }
        if self.audio.catalog.tracks.is_empty() && !self.audio.loading {
            self.refresh_audio_feed(cx);
        }
        self.update_sync();
        self.note_user_activity();
        cx.notify();
    }

    pub(crate) fn open_audio_artist(
        &mut self,
        artist: String,
        uploader: String,
        cx: &mut Context<Self>,
    ) {
        let key = crate::audio::merge::artist_key(&artist);
        if key.is_empty() {
            return;
        }
        if self.main_view_mode == MainViewMode::AudioArtist
            && self.audio.active_artist_key.as_ref() == Some(&key)
        {
            return;
        }
        self.ensure_audio_db_loaded();
        self.push_nav_snapshot();
        self.audio.active_artist_key = Some(key.clone());
        self.audio.filter_focused = false;
        self.main_view_mode = MainViewMode::AudioArtist;
        self.page_scroll_handles
            .audio_artist
            .set_offset(point(px(0.0), px(0.0)));
        let pubkey = self
            .audio
            .catalog
            .artist_detail(&key)
            .map_or_else(|| uploader.clone(), |detail| detail.artist.pubkey);
        self.audio.active_artist_uploader = uploader;
        if is_real_author_pubkey(&pubkey) {
            self.sync_audio_artist_from_relays(pubkey, cx);
        } else {
            self.audio.artist_loading = false;
        }
        self.update_sync();
        self.note_user_activity();
        cx.notify();
    }

    pub(crate) fn open_audio_album(&mut self, album_key: String, cx: &mut Context<Self>) {
        if album_key.trim().is_empty() {
            return;
        }
        self.ensure_audio_db_loaded();
        self.push_nav_snapshot();
        self.audio.active_album_key = Some(album_key.clone());
        self.audio.filter_focused = false;
        self.main_view_mode = MainViewMode::AudioAlbum;
        self.page_scroll_handles
            .audio_album
            .set_offset(point(px(0.0), px(0.0)));
        if let Some(detail) = self.audio.catalog.album_detail(&album_key)
            && is_real_author_pubkey(&detail.album.pubkey)
        {
            self.sync_audio_artist_from_relays(detail.album.pubkey, cx);
        }
        self.update_sync();
        self.note_user_activity();
        cx.notify();
    }

    fn sync_audio_artist_from_relays(&mut self, pubkey: String, cx: &mut Context<Self>) {
        self.audio.artist_loading = true;
        let mut relays = self
            .community
            .author_relays
            .get_fresh(&pubkey, Instant::now())
            .map(|l| l.outbox_relays.clone())
            .unwrap_or_default();
        relays.extend(self.settings.active_relays());
        let blossom_servers = self.settings.active_blossom_servers();
        let fetch_pk = pubkey.clone();
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let res =
                crate::audio::fetch_audio_bundle(&relays, Some(&fetch_pk), &blossom_servers, 200)
                    .await;
            let snap = match res {
                Ok((tracks, albums)) => {
                    tokio::task::spawn_blocking(move || persist_and_snapshot(&tracks, &albums))
                        .await
                        .ok()
                        .and_then(Result::ok)
                }
                Err(_) => None,
            };
            let _ = tx.send(snap);
        });
        self.audio._artist_task = Some(cx.spawn(async move |this, cx| {
            let Ok(snap) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.audio.artist_loading = false;
                if let Some(snapshot) = snap {
                    this.audio.catalog = snapshot;
                }
                cx.notify();
            });
        }));
    }

    pub(crate) fn refresh_audio_feed(&mut self, cx: &mut Context<Self>) {
        self.ensure_audio_db_loaded();
        self.audio.loading = true;
        self.audio.error = None;
        cx.notify();

        let relays = self.settings.active_relays();
        let blossom_servers = self.settings.active_blossom_servers();
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let result = match crate::audio::fetch_audio_bundle(
                &relays,
                None,
                &blossom_servers,
                200,
            )
            .await
            {
                Ok((tracks, albums)) => {
                    tokio::task::spawn_blocking(move || persist_and_snapshot(&tracks, &albums))
                        .await
                        .map_err(|e| anyhow::anyhow!(e))
                        .and_then(|r| r)
                }
                Err(err) => Err(err),
            };
            let _ = tx.send(result);
        });
        self.audio._task = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.audio.loading = false;
                match result {
                    Ok(snapshot) => {
                        this.audio.catalog = snapshot;
                        this.audio.error = None;
                        this.refresh_audio_search(cx);
                    }
                    Err(err) => {
                        this.audio.error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        }));
    }

    /// Plays `track` with `queue` without leaving the current browse/album/artist view.
    /// The bottom audio bar appears so the user can keep browsing and click the bar to expand.
    pub(crate) fn play_audio_track(
        &mut self,
        track: AudioTrack,
        queue: Vec<AudioTrack>,
        cx: &mut Context<Self>,
    ) {
        self.start_audio_track(track, queue, 0.0, false, cx);
        self.audio.order_new_queue();
        self.note_user_activity();
    }

    pub(crate) fn open_audio_track(
        &mut self,
        track: AudioTrack,
        queue: Vec<AudioTrack>,
        cx: &mut Context<Self>,
    ) {
        self.remember_gallery();
        self.main_view_mode = MainViewMode::AudioPlayer;
        self.audio.filter_focused = false;
        self.play_audio_track(track, queue, cx);
    }

    /// Loads an audio track (optionally at `start_secs` and `start_paused` for session restore)
    /// without changing the current view.
    pub(super) fn start_audio_track(
        &mut self,
        track: AudioTrack,
        queue: Vec<AudioTrack>,
        start_secs: f64,
        start_paused: bool,
        cx: &mut Context<Self>,
    ) {
        self.ensure_audio_db_loaded();
        self.selected_video = None;
        self.community.live_playback.return_to_video_mode();
        self.community.active_live_stream = None;
        self.community.live_chat.close();
        self._live_chat_task = None;
        self.show_info_sidebar = false;
        self.subtitle_menu_open = false;
        self.quality_menu_open = false;
        self.audio_menu_open = false;
        self.selected_variant_url = None;
        self.error_details_open = false;
        self.eof_advanced = false;
        self.last_video_load = Instant::now();
        self.clear_video_frame(cx);

        let current_state = self.player.state();
        let lang = self.settings.language;
        let urls = track.audio_urls.clone();
        let duration_hint = track.duration_secs as f64;
        self.playback = PlaybackState {
            buffering: true,
            position: start_secs,
            duration: duration_hint,
            volume: if current_state.volume > 0.0 || current_state.muted {
                current_state.volume
            } else {
                self.settings.default_volume
            },
            speed: 1.0,
            muted: current_state.muted,
            paused: start_paused,
            eof: false,
            status_text: tr(lang, "player.connecting").to_string(),
            current_url: urls.first().cloned(),
            ..Default::default()
        };

        self.audio.queue = if queue.is_empty() {
            vec![track.clone()]
        } else {
            queue
        };
        self.audio.selected = Some(track);
        if start_paused {
            self.player.load_urls_paused(urls, Vec::new(), start_secs);
        } else {
            self.player.load_urls(urls, Vec::new(), start_secs);
        }
        cx.notify();
    }

    pub(crate) fn step_audio_track(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let Some(next) = self.audio.adjacent_track(delta) else {
            return false;
        };
        let queue = self.audio.queue.clone();
        // While browsing, the next track plays on without pulling the user to the player.
        self.start_audio_track(next, queue, 0.0, false, cx);
        if !self.is_gallery_mode() {
            self.main_view_mode = MainViewMode::AudioPlayer;
            self.note_user_activity();
        }
        true
    }

    /// Square 1:1 cover-art track card (shared with `AuthorTab::Audio` and virtualized `AudioGrid`).
    pub(crate) fn render_audio_card(
        &self,
        id_prefix: &'static str,
        idx: usize,
        track: &AudioTrack,
        queue: &[AudioTrack],
        card_width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let is_current = self
            .audio
            .selected
            .as_ref()
            .is_some_and(|s| s.id == track.id);
        let cover_slot = self.image(ImageKind::Cover, track.cover_url.as_deref(), &track.pubkey);
        let cover_size = (card_width - 16.0).max(120.0);
        let title = truncate_chars(&single_line(&track.title), 40);
        let artist = truncate_chars(&single_line(&track.artist), 30);
        let album_label = track
            .album
            .as_deref()
            .map(single_line)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case(&track.title))
            .map(|s| truncate_chars(&s, 28));
        let album_key = self
            .audio
            .catalog
            .album_key_for_track(track)
            .map(str::to_owned);
        let duration = (track.duration_secs > 0).then(|| format_time(track.duration_secs as f64));
        let preview_only = track.preview_only;
        let click_track = track.clone();
        let click_queue = queue.to_vec();
        let artist_name = track.artist.clone();
        let uploader = track.pubkey.clone();
        let clickable_author = !track.artist.trim().is_empty();

        let cover = div()
            .relative()
            .w(px(cover_size))
            .h(px(cover_size))
            .rounded_lg()
            .overflow_hidden()
            .bg(linear_gradient(
                135.0,
                linear_color_stop(rgb(0x28243d), 0.0),
                linear_color_stop(rgb(0x14131d), 1.0),
            ))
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
                    .child(icons::icon(icons::Icon::Radio, 32.0))
                    .into_any_element()
            })
            .when(preview_only, |el| {
                el.child(
                    div()
                        .absolute()
                        .top_1p5()
                        .left_1p5()
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(rgba(0x000000b8))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xfde68a))
                        .child(tr(lang, "audio.preview")),
                )
            })
            .when_some(duration, |el, dur| {
                el.child(
                    div()
                        .absolute()
                        .bottom_1p5()
                        .right_1p5()
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(rgba(0x000000c4))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(0xffffff))
                        .child(dur),
                )
            })
            .when(is_current, |el| {
                el.child(
                    div()
                        .absolute()
                        .bottom_1p5()
                        .left_1p5()
                        .size(px(28.0))
                        .rounded_full()
                        .bg(rgb(accent::fill()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(accent::on_fill()))
                        .shadow_md()
                        .child(icons::icon(
                            if self.playback.paused {
                                icons::Icon::Play
                            } else {
                                icons::Icon::Pause
                            },
                            13.0,
                        )),
                )
            });

        div()
            .id((id_prefix, idx))
            .w(px(card_width))
            .h(px(cover_size + AUDIO_CARD_FOOTER_PX))
            .flex_shrink_0()
            .p_2()
            .rounded_xl()
            .bg(if is_current {
                rgba(accent::tint(0x22))
            } else {
                rgb(BG_CARD)
            })
            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
            .border_1()
            .border_color(if is_current {
                rgb(accent::border())
            } else {
                rgb(BORDER_SUBTLE)
            })
            .cursor_pointer()
            .flex()
            .flex_col()
            .gap_2()
            .on_click(cx.listener(move |this, _, _, cx| {
                if is_current {
                    this.toggle_playback(cx);
                } else {
                    this.play_audio_track(click_track.clone(), click_queue.clone(), cx);
                }
            }))
            .child(cover)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .min_w_0()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_current {
                                rgb(accent::text())
                            } else {
                                rgb(TEXT_PRIMARY)
                            })
                            .truncate()
                            .child(title),
                    )
                    .child(if clickable_author {
                        div()
                            .id(SharedString::from(format!("{id_prefix}-artist-{idx}")))
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .hover(|s| s.text_color(rgb(accent::text())))
                            .truncate()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.open_audio_artist(artist_name.clone(), uploader.clone(), cx);
                            }))
                            .child(artist)
                            .into_any_element()
                    } else {
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .truncate()
                            .child(artist)
                            .into_any_element()
                    })
                    .when_some(album_label, |el, album_name| {
                        if let Some(akey) = album_key {
                            el.child(
                                div()
                                    .id(SharedString::from(format!("{id_prefix}-album-{idx}")))
                                    .text_size(px(11.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .hover(|s| s.text_color(rgb(accent::text())))
                                    .truncate()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.open_audio_album(akey.clone(), cx);
                                    }))
                                    .child(album_name),
                            )
                        } else {
                            el.child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .truncate()
                                    .child(album_name),
                            )
                        }
                    }),
            )
            .into_any_element()
    }

    /// Square 1:1 album card (shared across Audio Hub → Albums and Artist Page → Albums).
    pub(crate) fn render_album_card(
        &self,
        id_prefix: &'static str,
        idx: usize,
        album: &AlbumSummary,
        card_width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let cover_slot = self.image(ImageKind::Cover, album.cover_url.as_deref(), &album.pubkey);
        let cover_size = (card_width - 16.0).max(120.0);
        let album_key = album.album_key.clone();
        let artist_name = album.artist.clone();
        let uploader = album.pubkey.clone();
        let year = album
            .released
            .as_deref()
            .map(|r| r.chars().take(4).collect::<String>())
            .filter(|y| y.len() == 4);
        let track_count_label = tf(
            lang,
            "audio.tracks_count",
            &[&album.track_count.to_string()],
        );
        let sub = match year {
            Some(y) => format!("{y} · {track_count_label}"),
            None => track_count_label,
        };

        div()
            .id((id_prefix, idx))
            .w(px(card_width))
            .h(px(cover_size + AUDIO_CARD_FOOTER_PX))
            .flex_shrink_0()
            .p_2()
            .rounded_xl()
            .bg(rgb(BG_CARD))
            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .cursor_pointer()
            .flex()
            .flex_col()
            .gap_2()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_audio_album(album_key.clone(), cx);
            }))
            .child(
                div()
                    .relative()
                    .w(px(cover_size))
                    .h(px(cover_size))
                    .rounded_lg()
                    .overflow_hidden()
                    .bg(linear_gradient(
                        135.0,
                        linear_color_stop(rgb(0x24303f), 0.0),
                        linear_color_stop(rgb(0x12141e), 1.0),
                    ))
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
                            .child(icons::icon(icons::Icon::Radio, 32.0))
                            .into_any_element()
                    })
                    .child(
                        div()
                            .absolute()
                            .bottom_1p5()
                            .right_1p5()
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .bg(rgba(0x000000c4))
                            .text_size(px(10.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .child(album.release_type.to_ascii_uppercase()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .min_w_0()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .truncate()
                            .child(truncate_chars(&single_line(&album.title), 38)),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("{id_prefix}-artist-{idx}")))
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .hover(|s| s.text_color(rgb(accent::text())))
                            .truncate()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.open_audio_artist(artist_name.clone(), uploader.clone(), cx);
                            }))
                            .child(truncate_chars(&single_line(&album.artist), 30)),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(TEXT_MUTED))
                            .truncate()
                            .child(sub),
                    ),
            )
            .into_any_element()
    }

    /// Circular artwork artist card used in Audio Hub → Artists.
    pub(crate) fn render_artist_card(
        &self,
        idx: usize,
        artist: &ArtistSummary,
        card_width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let cover_slot = self.image(
            ImageKind::Cover,
            artist.cover_url.as_deref(),
            &artist.pubkey,
        );
        let art_size = (card_width - 28.0).max(110.0);
        let artist_name = artist.name.clone();
        let uploader = artist.pubkey.clone();
        let meta = if artist.album_count > 0 {
            format!(
                "{} · {}",
                tf(
                    lang,
                    "audio.albums_count",
                    &[&artist.album_count.to_string()]
                ),
                tf(
                    lang,
                    "audio.tracks_count",
                    &[&artist.track_count.to_string()]
                ),
            )
        } else {
            tf(
                lang,
                "audio.tracks_count",
                &[&artist.track_count.to_string()],
            )
        };

        div()
            .id(("audio-artist-card", idx))
            .w(px(card_width))
            .h(px(art_size + ARTIST_CARD_FOOTER_PX + 16.0))
            .flex_shrink_0()
            .p_3()
            .rounded_xl()
            .bg(rgb(BG_CARD))
            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .cursor_pointer()
            .flex()
            .flex_col()
            .items_center()
            .gap_2p5()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_audio_artist(artist_name.clone(), uploader.clone(), cx);
            }))
            .child(
                div()
                    .relative()
                    .w(px(art_size))
                    .h(px(art_size))
                    .rounded_full()
                    .overflow_hidden()
                    .bg(linear_gradient(
                        135.0,
                        linear_color_stop(rgb(0x2d2644), 0.0),
                        linear_color_stop(rgb(0x16141f), 1.0),
                    ))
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
                            .child(icons::icon(icons::Icon::User, 34.0))
                            .into_any_element()
                    }),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_0p5()
                    .child(
                        div()
                            .w_full()
                            .text_center()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .truncate()
                            .child(truncate_chars(&single_line(&artist.name), 28)),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_center()
                            .text_size(px(11.0))
                            .text_color(rgb(TEXT_MUTED))
                            .truncate()
                            .child(meta),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn render_audio_grid(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let available = self.page_grid_width(window);
        let (card_width, cols) = grid_card_width(available, 185.0, AUDIO_CARD_GAP, 8);
        let has_local = self.audio.catalog.has_local_tracks();
        let source = if has_local {
            self.audio.source_filter
        } else {
            AudioSourceFilter::All
        };
        let counts = self.audio.catalog.counts_for(source);
        let tab = self.audio.browse_tab;
        let query = self.audio.filter.text.clone();
        let is_searching = !query.trim().is_empty();

        let sub_tab = |id: &'static str, label: String, target: AudioBrowseTab| {
            let active = tab == target;
            div()
                .id(id)
                .px_3()
                .py_1p5()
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
                    this.audio.browse_tab = target;
                    this.page_scroll_handles
                        .audio
                        .set_offset(point(px(0.0), px(0.0)));
                    cx.notify();
                }))
                .child(label)
        };

        let source_control = has_local.then(|| {
            crate::ui_controls::segmented_control(vec![
                crate::ui_controls::SegmentItem {
                    id: "audio-source-all".into(),
                    label: tr(lang, "audio.source_all").into(),
                    active: source == AudioSourceFilter::All,
                    on_click: Box::new(cx.listener(|this, _, _, cx| {
                        this.audio.source_filter = AudioSourceFilter::All;
                        this.refresh_audio_search(cx);
                        this.page_scroll_handles
                            .audio
                            .set_offset(point(px(0.0), px(0.0)));
                        cx.notify();
                    })),
                },
                crate::ui_controls::SegmentItem {
                    id: "audio-source-local".into(),
                    label: tr(lang, "audio.source_local").into(),
                    active: source == AudioSourceFilter::Local,
                    on_click: Box::new(cx.listener(|this, _, _, cx| {
                        this.audio.source_filter = AudioSourceFilter::Local;
                        this.refresh_audio_search(cx);
                        this.page_scroll_handles
                            .audio
                            .set_offset(point(px(0.0), px(0.0)));
                        cx.notify();
                    })),
                },
                crate::ui_controls::SegmentItem {
                    id: "audio-source-nostr".into(),
                    label: tr(lang, "audio.source_nostr").into(),
                    active: source == AudioSourceFilter::Nostr,
                    on_click: Box::new(cx.listener(|this, _, _, cx| {
                        this.audio.source_filter = AudioSourceFilter::Nostr;
                        this.refresh_audio_search(cx);
                        this.page_scroll_handles
                            .audio
                            .set_offset(point(px(0.0), px(0.0)));
                        cx.notify();
                    })),
                },
            ])
        });

        let filter_box = div()
            .id("audio-filter-input")
            .w(px(280.0))
            .px_2p5()
            .py_1p5()
            .rounded_md()
            .bg(rgb(BG_CARD))
            .border_1()
            .border_color(if self.audio.filter_focused {
                rgb(accent::border())
            } else {
                rgb(BORDER_SUBTLE)
            })
            .flex()
            .flex_row()
            .items_center()
            .gap_1p5()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.search_focused = false;
                    this.audio.filter_focused = true;
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }),
            )
            .child(
                div()
                    .text_color(rgb(TEXT_MUTED))
                    .child(icons::icon(icons::Icon::Search, 13.0)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(if query.is_empty() {
                        rgb(TEXT_MUTED)
                    } else {
                        rgb(TEXT_PRIMARY)
                    })
                    .truncate()
                    .child(if query.is_empty() {
                        tr(lang, "audio.filter_placeholder").to_owned()
                    } else {
                        query.clone()
                    }),
            )
            .when(!query.is_empty(), |el| {
                el.child(
                    div()
                        .id("audio-filter-clear")
                        .cursor_pointer()
                        .text_color(rgb(TEXT_MUTED))
                        .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.audio.filter = TextEditBuffer::default();
                            this.refresh_audio_search(cx);
                            cx.notify();
                        }))
                        .child(icons::icon(icons::Icon::X, 12.0)),
                )
            });

        let scan_banner = self.audio.local_scanning.then(|| {
            let label = super::local_audio::format_scan_progress(lang, self.audio.scan_progress);
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .px_3()
                .py_2()
                .rounded_lg()
                .bg(rgb(BG_CARD))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(icons::icon(icons::Icon::HardDrive, 12.0))
                        .child(label),
                )
                .child(super::local_audio::scan_progress_bar(
                    self.audio.scan_progress,
                ))
        });

        let is_busy = self.audio.loading || self.audio.local_scanning;
        let header = div()
            .flex()
            .flex_col()
            .gap_3()
            .px_5()
            .pt_4()
            .pb_3()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .when(!is_searching, |el| {
                                el.child(sub_tab(
                                    "audio-tab-tracks",
                                    tf(lang, "audio.tab.tracks", &[&counts.tracks.to_string()]),
                                    AudioBrowseTab::Tracks,
                                ))
                                .child(sub_tab(
                                    "audio-tab-albums",
                                    tf(lang, "audio.tab.albums", &[&counts.albums.to_string()]),
                                    AudioBrowseTab::Albums,
                                ))
                                .child(sub_tab(
                                    "audio-tab-artists",
                                    tf(lang, "audio.tab.artists", &[&counts.artists.to_string()]),
                                    AudioBrowseTab::Artists,
                                ))
                            })
                            .when(is_searching, |el| {
                                el.child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(tf(lang, "audio.search_heading", &[query.trim()])),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .children(source_control)
                            .child(filter_box)
                            .child(
                                div()
                                    .id("audio-refresh-btn")
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1p5()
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
                                        if this.audio.source_filter == AudioSourceFilter::Local {
                                            this.scan_local_music_folders(true, cx);
                                        } else {
                                            this.refresh_audio_feed(cx);
                                            if !this.settings.music_folders.is_empty() {
                                                this.scan_local_music_folders(false, cx);
                                            }
                                        }
                                    }))
                                    .child(icons::icon(icons::Icon::RefreshCw, 13.0))
                                    .child(if is_busy {
                                        tr(lang, "common.loading")
                                    } else {
                                        tr(lang, "common.refresh")
                                    }),
                            ),
                    ),
            )
            .children(scan_banner);

        let body: AnyElement = if is_searching {
            self.render_audio_search_results(card_width, cols, cx)
        } else if self.audio.loading && self.audio.catalog.tracks.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p_8()
                .text_sm()
                .text_color(rgb(TEXT_SECONDARY))
                .child(tr(lang, "common.loading"))
                .into_any_element()
        } else if let Some(err) = &self.audio.error
            && self.audio.catalog.tracks.is_empty()
        {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p_8()
                .text_sm()
                .text_color(rgb(TEXT_ERROR))
                .child(err.clone())
                .into_any_element()
        } else {
            let cols = cols.max(1);
            match tab {
                AudioBrowseTab::Tracks => {
                    let tracks: Arc<Vec<AudioTrack>> =
                        Arc::new(self.audio.catalog.browse_tracks(source));
                    if tracks.is_empty() {
                        div()
                            .p_8()
                            .text_sm()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(tr(lang, "audio.empty"))
                            .into_any_element()
                    } else {
                        let cover_size = (card_width - 16.0).max(120.0);
                        let row_h = cover_size + AUDIO_CARD_FOOTER_PX;
                        let n_rows = tracks.len().div_ceil(cols);
                        let offsets =
                            RowOffsets::new((0..n_rows).map(|r| {
                                row_h + if r + 1 < n_rows { AUDIO_CARD_GAP } else { 0.0 }
                            }));
                        let tracks_for_rows = tracks.clone();
                        let rows = virtual_rows(offsets, cx, move |this, row, cx| {
                            let start = row * cols;
                            let end = (start + cols).min(tracks_for_rows.len());
                            div()
                                .flex()
                                .flex_row()
                                .items_start()
                                .w_full()
                                .gap(px(AUDIO_CARD_GAP))
                                .children((start..end).map(|i| {
                                    this.render_audio_card(
                                        "audio-feed",
                                        i,
                                        &tracks_for_rows[i],
                                        &tracks_for_rows,
                                        card_width,
                                        cx,
                                    )
                                }))
                                .into_any_element()
                        });
                        div().px_5().pb_6().child(rows).into_any_element()
                    }
                }
                AudioBrowseTab::Albums => {
                    let albums: Arc<Vec<AlbumSummary>> =
                        Arc::new(self.audio.catalog.browse_albums(source));
                    if albums.is_empty() {
                        div()
                            .p_8()
                            .text_sm()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(tr(lang, "audio.no_albums"))
                            .into_any_element()
                    } else {
                        let cover_size = (card_width - 16.0).max(120.0);
                        let row_h = cover_size + AUDIO_CARD_FOOTER_PX;
                        let n_rows = albums.len().div_ceil(cols);
                        let offsets =
                            RowOffsets::new((0..n_rows).map(|r| {
                                row_h + if r + 1 < n_rows { AUDIO_CARD_GAP } else { 0.0 }
                            }));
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
                                        "audio-album",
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
                AudioBrowseTab::Artists => {
                    let artists: Arc<Vec<ArtistSummary>> =
                        Arc::new(self.audio.catalog.browse_artists(source));
                    if artists.is_empty() {
                        div()
                            .p_8()
                            .text_sm()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(tr(lang, "audio.no_artists"))
                            .into_any_element()
                    } else {
                        let art_size = (card_width - 28.0).max(110.0);
                        let row_h = art_size + ARTIST_CARD_FOOTER_PX + 16.0;
                        let n_rows = artists.len().div_ceil(cols);
                        let offsets =
                            RowOffsets::new((0..n_rows).map(|r| {
                                row_h + if r + 1 < n_rows { AUDIO_CARD_GAP } else { 0.0 }
                            }));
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
            }
        };

        div()
            .id("audio-grid-scroll")
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.page_scroll_handles.audio)
            .bg(rgb(BG_CANVAS))
            .child(div().flex().flex_col().w_full().child(header).child(body))
            .into_any_element()
    }
}
