//! Audio discovery grid (`MainViewMode::AudioGrid`), square 1:1 cover-art cards (shared with
//! `AuthorTab::Audio`), and audio playback/queue orchestration.

use crate::accent;
use crate::audio::AudioTrack;
use crate::*;
use gpui::{linear_color_stop, linear_gradient};

#[derive(Default)]
pub(crate) struct AudioUiState {
    pub(crate) feed: Vec<AudioTrack>,
    pub(crate) loading: bool,
    pub(crate) error: Option<String>,
    pub(crate) selected: Option<AudioTrack>,
    pub(crate) queue: Vec<AudioTrack>,
    pub(crate) _task: Option<Task<()>>,
}

impl AudioUiState {
    /// Returns `(current_1_based, total)` inside the active audio queue, if present.
    pub(crate) fn queue_position(&self) -> Option<(usize, usize)> {
        let selected = self.selected.as_ref()?;
        let idx = self.queue.iter().position(|t| t.id == selected.id)?;
        Some((idx + 1, self.queue.len()))
    }

    pub(crate) fn adjacent_track(&self, delta: isize) -> Option<AudioTrack> {
        let selected = self.selected.as_ref()?;
        let idx = self.queue.iter().position(|t| t.id == selected.id)?;
        let next_idx = idx.checked_add_signed(delta)?;
        self.queue.get(next_idx).cloned()
    }
}

impl NosTubeApp {
    pub(crate) fn open_audio_view(&mut self, cx: &mut Context<Self>) {
        self.main_view_mode = MainViewMode::AudioGrid;
        self.community.active_input = community_ui::ActiveCommunityInput::None;
        if self.audio.feed.is_empty() && !self.audio.loading {
            self.refresh_audio_feed(cx);
        }
        self.note_user_activity();
        cx.notify();
    }

    pub(crate) fn refresh_audio_feed(&mut self, cx: &mut Context<Self>) {
        self.audio.loading = true;
        self.audio.error = None;
        cx.notify();

        let relays = self.settings.active_relays();
        let blossom_servers = self.settings.active_blossom_servers();
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let result = crate::audio::fetch_audio_feed(&relays, &blossom_servers, 80).await;
            let _ = tx.send(result);
        });
        self.audio._task = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.audio.loading = false;
                match result {
                    Ok(tracks) => {
                        this.audio.feed = tracks;
                        this.audio.error = None;
                    }
                    Err(err) => {
                        this.audio.error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        }));
    }

    pub(crate) fn open_audio_track(
        &mut self,
        track: AudioTrack,
        queue: Vec<AudioTrack>,
        cx: &mut Context<Self>,
    ) {
        self.remember_gallery();
        self.main_view_mode = MainViewMode::AudioPlayer;
        self.selected_video = None;
        self.community.active_live_stream = None;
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
            position: 0.0,
            duration: duration_hint,
            volume: if current_state.volume > 0.0 || current_state.muted {
                current_state.volume
            } else {
                self.settings.default_volume
            },
            speed: 1.0,
            muted: current_state.muted,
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
        self.player.load_urls(urls, Vec::new(), 0.0);
        self.note_user_activity();
        cx.notify();
    }

    pub(crate) fn step_audio_track(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let Some(next) = self.audio.adjacent_track(delta) else {
            return false;
        };
        let queue = self.audio.queue.clone();
        self.open_audio_track(next, queue, cx);
        true
    }

    /// Square 1:1 cover-art card used in both `MainViewMode::AudioGrid` and `AuthorTab::Audio`.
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
        let cover_slot = self.image(ImageKind::Poster, track.cover_url.as_deref(), &track.pubkey);
        let cover_size = (card_width - 16.0).max(120.0);
        let title = truncate_chars(&single_line(&track.title), 46);
        let artist = truncate_chars(&single_line(&track.artist), 34);
        let album = track
            .album
            .as_deref()
            .map(single_line)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case(&track.title))
            .map(|s| truncate_chars(&s, 32));
        let duration = (track.duration_secs > 0).then(|| format_time(track.duration_secs as f64));
        let preview_only = track.preview_only;
        let click_track = track.clone();
        let click_queue = queue.to_vec();
        let author_pubkey = track.pubkey.clone();
        let clickable_author = is_real_author_pubkey(&author_pubkey);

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
                    .child(icons::icon(icons::Icon::Radio, 34.0))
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
                this.open_audio_track(click_track.clone(), click_queue.clone(), cx);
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
                                this.open_author(author_pubkey.clone(), vec![], cx);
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
                    .when_some(album, |el, album_name| {
                        el.child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(TEXT_MUTED))
                                .truncate()
                                .child(album_name),
                        )
                    }),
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
        let (card_width, _cols) = grid_card_width(available, 185.0, 16.0, 8);

        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .px_5()
            .pt_4()
            .pb_2()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(tr(lang, "audio.title")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(tr(lang, "audio.subtitle")),
                    ),
            )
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
                        this.refresh_audio_feed(cx);
                    }))
                    .child(icons::icon(icons::Icon::RefreshCw, 13.0))
                    .child(if self.audio.loading {
                        tr(lang, "common.loading")
                    } else {
                        tr(lang, "common.refresh")
                    }),
            );

        let body: AnyElement = if self.audio.loading && self.audio.feed.is_empty() {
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
            && self.audio.feed.is_empty()
        {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .p_8()
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(TEXT_ERROR))
                        .child(err.clone()),
                )
                .into_any_element()
        } else if self.audio.feed.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p_8()
                .text_sm()
                .text_color(rgb(TEXT_SECONDARY))
                .child(tr(lang, "audio.empty"))
                .into_any_element()
        } else {
            let cards: Vec<AnyElement> = self
                .audio
                .feed
                .iter()
                .enumerate()
                .map(|(idx, track)| {
                    self.render_audio_card(
                        "audio-feed",
                        idx,
                        track,
                        &self.audio.feed,
                        card_width,
                        cx,
                    )
                })
                .collect();
            div()
                .flex()
                .flex_wrap()
                .items_start()
                .gap_4()
                .px_5()
                .pb_6()
                .pt_2()
                .children(cards)
                .into_any_element()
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
