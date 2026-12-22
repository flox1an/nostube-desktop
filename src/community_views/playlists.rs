use super::*;
use crate::app::card_nav::Cards;
use crate::community::library::{resolve_playlist_items, unresolved_refs};
use crate::nostr_feed::{self, PlaylistRef};

/// Videos per request, so relays do not refuse the filter.
const REFS_PER_REQUEST: usize = 200;

/// The references a request asked for, and the videos it found.
type LoadedBlock = (Vec<String>, Vec<VideoItem>);

/// Reads an event id or the address of a video.
fn video_ref(key: &str) -> Option<PlaylistRef> {
    if !key.contains(':') {
        return Some(PlaylistRef::from_event_id(key));
    }
    PlaylistRef::from_address(key).filter(|r| r.kind.is_some_and(crate::video_ref::is_video_kind))
}

/// What a playlist card shows; the user's own and a channel's playlists look the same.
pub(crate) struct PlaylistCard {
    pub(crate) image: crate::ImageSlot,
    pub(crate) title: SharedString,
    pub(crate) description: String,
    /// Number of videos, on the image.
    pub(crate) count: String,
    /// Shown under the title, for example how many videos are missing.
    pub(crate) hint: Option<String>,
    pub(crate) icon: crate::icons::Icon,
}

/// Image on top with the number of videos, title and description below. Callers add the click.
pub(crate) fn playlist_card(
    id: (&'static str, usize),
    width: f32,
    card: PlaylistCard,
) -> gpui::Stateful<gpui::Div> {
    let description = truncate_chars(&crate::single_line(&card.description), 110);
    let radius = px(crate::components::CARD_IMAGE_RADIUS);
    div()
        .id(id)
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w(px(width))
        .rounded_xl()
        .overflow_hidden()
        .bg(rgb(BG_CARD))
        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
        .border_1()
        .border_color(rgb(BORDER_SUBTLE))
        .cursor_pointer()
        .child(
            div()
                .relative()
                .w_full()
                .h(px(width * 9.0 / 16.0))
                .rounded_t(radius)
                .bg(rgb(0x0b0b10))
                .overflow_hidden()
                .children(card.image.observer)
                .child(match card.image.loaded {
                    Some(image) => img(image)
                        .size_full()
                        .rounded_t(radius)
                        .object_fit(ObjectFit::Cover)
                        .into_any_element(),
                    None => div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(TEXT_MUTED))
                        .child(crate::icons::icon(card.icon, 24.0))
                        .into_any_element(),
                })
                .child(
                    div()
                        .absolute()
                        .bottom(px(8.0))
                        .right(px(8.0))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(rgba(0x000000cc))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xffffff))
                        .child(crate::icons::icon(card.icon, 12.0))
                        .child(card.count),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_PRIMARY))
                        .truncate()
                        .child(card.title),
                )
                .when(!description.is_empty(), |el| {
                    el.child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .line_clamp(2)
                            .text_ellipsis()
                            .child(description),
                    )
                })
                .when_some(card.hint, |el, hint| {
                    el.child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(hint))
                }),
        )
}

impl NosTubeApp {
    pub(crate) fn open_library_view(&mut self, cx: &mut Context<Self>) {
        self.main_view_mode = MainViewMode::Library;
        self.community.active_input = ActiveCommunityInput::None;
        self.community.index_videos(&self.videos);
        self.load_library_videos(cx);
        cx.notify();
    }

    /// Fetches the videos of the user's playlists and likes that no feed has brought yet.
    pub(crate) fn load_library_videos(&mut self, cx: &mut Context<Self>) {
        let snapshot = self.library_snapshot();
        let lists = || {
            snapshot
                .playlists
                .iter()
                .map(|playlist| &playlist.item_refs)
        };
        // The first video of every playlist comes first: it is the picture on the card.
        let refs = lists()
            .filter_map(|refs| refs.first())
            .chain(&snapshot.liked_video_keys)
            .chain(lists().flatten());
        let mut missing = unresolved_refs(refs, &self.community.known_videos);
        missing.retain(|key| !self.community.requested_refs.contains(key));
        if missing.is_empty() {
            self._library_task = None;
            return;
        }
        let mut blocks = self.fetch_refs(missing);
        self._library_task = Some(cx.spawn(async move |this, cx| {
            while let Some(block) = blocks.recv().await {
                let _ = this.update(cx, |this, cx| {
                    this.add_library_videos(block);
                    cx.notify();
                });
            }
            let _ = this.update(cx, |this, cx| {
                this._library_task = None;
                cx.notify();
            });
        }));
    }

    /// Asks the relays for the referenced videos, block by block. A failed block is left out.
    fn fetch_refs(&self, keys: Vec<String>) -> tokio::sync::mpsc::Receiver<LoadedBlock> {
        let relays = self.settings.active_relays();
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        self.runtime.spawn(async move {
            for keys in keys.chunks(REFS_PER_REQUEST) {
                let refs: Vec<_> = keys.iter().filter_map(|key| video_ref(key)).collect();
                match nostr_feed::fetch_playlist_videos(&refs, &relays).await {
                    Ok(videos) => {
                        if tx.send((keys.to_vec(), videos)).await.is_err() {
                            return;
                        }
                    }
                    Err(err) => eprintln!("[playlists] failed to load videos: {err:#}"),
                }
            }
        });
        rx
    }

    fn add_library_videos(&mut self, (keys, videos): LoadedBlock) {
        self.remember_video_profiles(&videos);
        self.community.index_videos(&videos);
        self.community.requested_refs.extend(keys);
    }

    pub(super) fn library_snapshot(&self) -> crate::community::library::LibrarySnapshot {
        build_library_snapshot(
            self.session_state.scope.pubkey(),
            &self.history,
            &self.community.own_reactions,
            &self.community.own_playlists,
            &self.community.own_deletions,
            &self.community.known_videos,
        )
    }

    /// Plays a list from its first video. While its videos are still being loaded, it
    /// fetches the rest of this list first, so that the queue is complete.
    fn open_library_list(&mut self, title: String, keys: Vec<String>, cx: &mut Context<Self>) {
        let known = &self.community.known_videos;
        let (videos, _) = resolve_playlist_items(&keys, known);
        let mut missing = unresolved_refs(&keys, known);
        if !videos.is_empty() {
            missing.retain(|key| !self.community.requested_refs.contains(key));
        }
        if missing.is_empty() {
            self.play_library_list(title, videos, cx);
            return;
        }
        self.set_notice(tr(self.settings.language, "playlist.loading"), cx);
        let mut blocks = self.fetch_refs(missing);
        // Replaced or dropped as soon as something else is opened.
        self._playlist_task = Some(cx.spawn(async move |this, cx| {
            while let Some(block) = blocks.recv().await {
                let _ = this.update(cx, |this, _| this.add_library_videos(block));
            }
            let _ = this.update(cx, |this, cx| {
                if this.main_view_mode != MainViewMode::Library {
                    // The user has moved on.
                    return;
                }
                let (videos, _) = resolve_playlist_items(&keys, &this.community.known_videos);
                this.play_library_list(title, videos, cx);
            });
        }));
    }

    fn play_library_list(&mut self, title: String, videos: Vec<VideoItem>, cx: &mut Context<Self>) {
        let Some(first) = videos.first().cloned() else {
            self.set_notice(tr(self.settings.language, "playlist.empty"), cx);
            return;
        };
        let videos = videos.into();
        self.open_video_internal(first, ActiveQueue::Playlist { title, videos }, cx);
        self.open_right_sidebar_tab(RightSidebarTab::Playlist, cx);
    }

    pub(crate) fn render_library_view(
        &self,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let snapshot = self.library_snapshot();
        let loading = self._library_task.is_some();
        let (width, columns) = crate::grid_card_width(self.page_grid_width(window), 250.0, 16.0, 6);

        // The likes come first, as a playlist of their own.
        // Missing ones are not counted: a like can just as well belong to a note.
        let (liked, _) =
            resolve_playlist_items(&snapshot.liked_video_keys, &self.community.known_videos);
        let likes = (!snapshot.liked_video_keys.is_empty()).then(|| {
            (
                "likes".to_string(),
                tr(lang, "playlists.liked").to_string(),
                String::new(),
                None,
                crate::icons::Icon::ThumbsUp,
                liked,
                0,
                snapshot.liked_video_keys.clone(),
            )
        });
        let lists = likes
            .into_iter()
            .chain(snapshot.playlists.into_iter().map(|playlist| {
                (
                    playlist.address,
                    playlist.title,
                    playlist.description,
                    playlist.image,
                    crate::icons::Icon::Menu,
                    playlist.resolved_videos,
                    playlist.unresolved_count,
                    playlist.item_refs,
                )
            }));
        let owner = snapshot.owner_pubkey.unwrap_or_default();
        let mut nav_cards = Vec::new();
        let cards: Vec<AnyElement> = lists
            .enumerate()
            .map(
                |(idx, (address, title, description, image, icon, videos, missing, keys))| {
                    nav_cards.push((address, (title.clone(), keys.clone())));
                    // Without a picture of its own, a playlist shows its first video.
                    let image = match (&image, videos.first()) {
                        (None, Some(first)) => self.video_thumbnail_image(first),
                        _ => self.image(crate::ImageKind::Poster, image.as_deref(), &owner),
                    };
                    let total = videos.len() + missing;
                    playlist_card(
                        ("library-playlist", idx),
                        width,
                        PlaylistCard {
                            image,
                            title: title.clone().into(),
                            description,
                            count: crate::videos_count_label(total, lang),
                            hint: (missing > 0 && !loading)
                                .then(|| tf(lang, "playlists.unresolved", &[&missing.to_string()])),
                            icon,
                        },
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_library_list(title.clone(), keys.clone(), cx);
                    }))
                    .into_any_element()
                },
            )
            .collect();

        div()
            .id("library-view")
            .flex_1()
            .w_full()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.page_scroll_handles.library)
            .bg(rgb(BG_SIDEBAR))
            .p_5()
            .pb(self.mini_player_room(20.0))
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(tr(lang, "playlists.title")),
            )
            .child(if cards.is_empty() {
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr(lang, "playlists.own_empty"))
                    .into_any_element()
            } else {
                let nav_cards = Cards::new(nav_cards, |this, (title, keys), _, cx| {
                    this.open_library_list(title, keys, cx);
                });
                let grid = div().flex().flex_wrap().items_start().gap_4();
                self.card_group("library-playlist", columns, nav_cards, cards, grid)
                    .into_any_element()
            })
            .into_any_element()
    }
}
