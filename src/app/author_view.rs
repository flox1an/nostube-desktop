use super::card_nav::Cards;
use crate::accent;
use crate::community_views::playlists::{PlaylistCard, playlist_card};
use crate::components::ThumbnailSize;
use crate::*;

impl NosTubeApp {
    /// Leads to the view before the channel.
    fn author_back_button(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let tip: SharedString = tr(self.settings.language, "nav.back").into();
        (!self.nav_back_stack.is_empty()).then(|| {
            crate::components::icon_toggle_button(
                "author-back-btn",
                icons::Icon::ArrowLeft,
                18.0,
                false,
                Some(tip),
                cx.listener(|this, _, _, cx| this.go_back(cx)),
            )
        })
    }

    pub(crate) fn render_author_full_view(
        &self,
        active_tab: AuthorTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let body: AnyElement = if self.author_loading {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .children(self.author_back_button(cx))
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(tr(lang, "author.loading_full")),
                )
                .into_any_element()
        } else if let Some(err) = &self.author_error {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .p_6()
                .children(self.author_back_button(cx))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_ERROR))
                        .child(tr(lang, "author.load_failed")),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(err.clone()),
                )
                .into_any_element()
        } else if let Some(catalog) = &self.author_catalog {
            let profile = &catalog.profile;
            // Only tabs with content are shown. If the requested tab is empty, open the
            // first one that has something (Shorts-only channels land on Shorts).
            let clips = self.clips_of(&profile.pubkey);
            let tab_count = |tab: AuthorTab| match tab {
                AuthorTab::Videos => catalog.videos.len(),
                AuthorTab::Playlists => catalog.playlists.len(),
                AuthorTab::Shorts => catalog.shorts.len(),
                AuthorTab::Audio => catalog.audio.len(),
                AuthorTab::Clips => clips.len(),
            };
            let active_tab = if tab_count(active_tab) > 0 {
                active_tab
            } else {
                [
                    AuthorTab::Videos,
                    AuthorTab::Audio,
                    AuthorTab::Shorts,
                    AuthorTab::Playlists,
                    AuthorTab::Clips,
                ]
                .into_iter()
                .find(|tab| tab_count(*tab) > 0)
                .unwrap_or(active_tab)
            };
            let has_any_tab = tab_count(AuthorTab::Videos)
                + tab_count(AuthorTab::Playlists)
                + tab_count(AuthorTab::Shorts)
                + tab_count(AuthorTab::Audio)
                + clips.len()
                > 0;
            let copy_hint = tr(lang, "profile.copy_npub").to_string();
            // Profiles without a banner (e.g. Shorts-only channels) skip the strip entirely.
            let has_banner = profile
                .banner
                .as_deref()
                .is_some_and(|u| !u.trim().is_empty());
            let banner = self.image(
                ImageKind::Banner,
                profile.banner.as_deref(),
                &profile.pubkey,
            );
            let nip05 = profile
                .nip05
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let bio = profile
                .about
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| truncate_chars(s, 400));
            let npub_for_copy = profile.npub.clone();
            let pubkey_for_follow = profile.pubkey.clone();
            let can_follow = is_real_author_pubkey(&profile.pubkey);
            let is_followed =
                crate::community::follows::is_following(&self.community.follows, &profile.pubkey);
            let current_id = self.selected_video.as_ref().map(|v| v.id.as_str());

            let tab_btn = |id: &'static str,
                           label: String,
                           tab: AuthorTab,
                           is_active: bool,
                           cx: &mut Context<Self>| {
                div()
                    .id(id)
                    .px_4()
                    .py_2()
                    .cursor_pointer()
                    .border_b_2()
                    .border_color(if is_active {
                        rgb(accent::fill())
                    } else {
                        rgba(0x00000000)
                    })
                    .text_sm()
                    .font_weight(if is_active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if is_active {
                        rgb(0xffffff)
                    } else {
                        rgb(TEXT_SECONDARY)
                    })
                    .hover(|s| s.text_color(rgb(0xffffff)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.main_view_mode = MainViewMode::AuthorFull(tab);
                        cx.notify();
                    }))
                    .child(label)
            };

            // This page has 24 px of padding, 4 px more on each side.
            let available = self.page_grid_width(window) - 8.0;
            let (video_width, video_cols) = grid_card_width(available, 250.0, 16.0, 6);
            let (short_width, short_cols) = grid_card_width(available, 170.0, 16.0, 8);
            let (audio_width, _) = grid_card_width(available, 185.0, 16.0, 8);

            let grid = div().flex().flex_wrap().gap_4().p_6();
            let tab_content: AnyElement = match active_tab {
                AuthorTab::Videos => {
                    let mut cards = Vec::with_capacity(catalog.videos.len());
                    for (idx, video) in catalog.videos.iter().enumerate() {
                        let is_current = current_id == Some(video.id.as_str());
                        cards.push(self.render_grid_card(
                            "ch-vid",
                            idx,
                            video,
                            is_current,
                            ActiveQueue::AuthorVideos,
                            video_width,
                            cx,
                        ));
                    }
                    if cards.is_empty() {
                        div()
                            .p_6()
                            .text_sm()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(tr(lang, "author.no_videos"))
                            .into_any_element()
                    } else {
                        let nav_cards =
                            Cards::of_queue(catalog.videos.iter(), ActiveQueue::AuthorVideos);
                        self.card_group("ch-vid", video_cols, nav_cards, cards, grid)
                            .into_any_element()
                    }
                }
                AuthorTab::Audio => {
                    let cards: Vec<AnyElement> = catalog
                        .audio
                        .iter()
                        .enumerate()
                        .map(|(idx, track)| {
                            self.render_audio_card(
                                "ch-audio",
                                idx,
                                track,
                                &catalog.audio,
                                audio_width,
                                cx,
                            )
                        })
                        .collect();
                    if cards.is_empty() {
                        div()
                            .p_6()
                            .text_sm()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(tr(lang, "audio.empty"))
                            .into_any_element()
                    } else {
                        grid.children(cards).into_any_element()
                    }
                }
                AuthorTab::Clips => {
                    let videos: Arc<[VideoItem]> = clips.clone().into();
                    let queue = ActiveQueue::Fixed { videos };
                    let mut cards = Vec::with_capacity(clips.len());
                    for (idx, clip) in clips.iter().enumerate() {
                        cards.push(self.render_grid_card(
                            "ch-clip",
                            idx,
                            clip,
                            current_id == Some(clip.id.as_str()),
                            queue.clone(),
                            video_width,
                            cx,
                        ));
                    }
                    let nav_cards = Cards::of_queue(clips.iter(), queue);
                    self.card_group("ch-clip", video_cols, nav_cards, cards, grid)
                        .into_any_element()
                }
                AuthorTab::Playlists => {
                    let mut cards = Vec::with_capacity(catalog.playlists.len());
                    for (idx, pl) in catalog.playlists.iter().enumerate() {
                        let thumb = self.image(ImageKind::Poster, pl.image.as_deref(), &pl.pubkey);
                        let pl_click = pl.clone();
                        cards.push(
                            playlist_card(
                                ("ch-pl", idx),
                                video_width,
                                PlaylistCard {
                                    image: thumb,
                                    title: pl.title.clone().into(),
                                    description: pl.description.clone(),
                                    count: videos_count_label(pl.item_refs.len(), lang),
                                    hint: None,
                                    icon: icons::Icon::Menu,
                                },
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_playlist(pl_click.clone(), cx);
                            }))
                            .into_any_element(),
                        );
                    }
                    if cards.is_empty() {
                        div()
                            .p_6()
                            .text_sm()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(tr(lang, "author.no_playlists"))
                            .into_any_element()
                    } else {
                        let playlists = catalog.playlists.iter();
                        let nav_cards = Cards::new(
                            playlists.map(|pl| (pl.id.clone(), pl.clone())).collect(),
                            |this, playlist, _, cx| this.open_playlist(playlist, cx),
                        );
                        self.card_group("ch-pl", video_cols, nav_cards, cards, grid)
                            .into_any_element()
                    }
                }
                AuthorTab::Shorts => {
                    let mut cards = Vec::with_capacity(catalog.shorts.len());
                    for (idx, sh) in catalog.shorts.iter().enumerate() {
                        let is_current = current_id == Some(sh.id.as_str());
                        let sh_click = sh.clone();
                        cards.push(
                            div()
                                .id(("ch-short", idx))
                                .flex()
                                .flex_col()
                                .flex_shrink_0()
                                .w(px(short_width))
                                .rounded_xl()
                                .overflow_hidden()
                                .bg(rgb(BG_CARD))
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .border_1()
                                .border_color(if is_current {
                                    rgb(accent::fill())
                                } else {
                                    rgb(BORDER_SUBTLE)
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_video(
                                        sh_click.clone(),
                                        ActiveQueue::AuthorShorts,
                                        window,
                                        cx,
                                    );
                                }))
                                .child(
                                    self.video_thumbnail(sh, ThumbnailSize::Large, None)
                                        .h(px(short_width * 1.5)),
                                )
                                .child(
                                    div()
                                        .p_2()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .line_clamp(2)
                                        .child(truncate_chars(&single_line(&sh.title), 46)),
                                )
                                .into_any_element(),
                        );
                    }
                    if cards.is_empty() {
                        div()
                            .p_6()
                            .text_sm()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(tr(lang, "author.no_shorts"))
                            .into_any_element()
                    } else {
                        let nav_cards =
                            Cards::of_queue(catalog.shorts.iter(), ActiveQueue::AuthorShorts);
                        self.card_group("ch-short", short_cols, nav_cards, cards, grid)
                            .into_any_element()
                    }
                }
            };

            div()
                .id("author-full-scroll")
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .overflow_y_scroll()
                .pb(self.mini_player_room(0.0))
                .track_scroll(&self.author_full_scroll_handle)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        // Banner strip
                        .when(has_banner, |el| {
                            el.child(
                                div()
                                    .relative()
                                    .w_full()
                                    .h(px(130.0))
                                    .bg(rgb(0x171622))
                                    .overflow_hidden()
                                    .children(banner.observer)
                                    .when_some(banner.loaded, |el, image| {
                                        el.child(
                                            img(image).size_full().object_fit(ObjectFit::Cover),
                                        )
                                        .child(div().absolute().inset_0().bg(rgba(0x00000055)))
                                    }),
                            )
                        })
                        // Profile header
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_4()
                                .px_6()
                                .py_4()
                                .bg(rgb(BG_CHROME))
                                .border_b_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_4()
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .min_w_0()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2()
                                                        .min_w_0()
                                                        .children(self.author_back_button(cx))
                                                        .child(self.profile_identity(
                                                            &catalog.profile.pubkey,
                                                            None,
                                                            64.,
                                                        ))
                                                        .when(
                                                            self.settings.nsfw_filter
                                                                != NsfwFilter::Show
                                                                && self.is_author_nsfw(
                                                                    &catalog.profile.pubkey,
                                                                ),
                                                            |el| {
                                                                el.child(
                                                                    div()
                                                                        .flex_shrink_0()
                                                                        .px_2()
                                                                        .py_0p5()
                                                                        .rounded_md()
                                                                        .bg(rgba(0xb91c1cdd))
                                                                        .text_xs()
                                                                        .font_weight(
                                                                            FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(rgb(0xffffff))
                                                                        .child(tr(
                                                                            lang,
                                                                            "common.nsfw",
                                                                        )),
                                                                )
                                                            },
                                                        ),
                                                )
                                                .when_some(nip05, |el, addr| {
                                                    el.child(self.render_nip05_badge(
                                                        &addr,
                                                        addr.clone(),
                                                        &catalog.profile.pubkey,
                                                        accent::text(),
                                                    ))
                                                })
                                                .when_some(bio, |el, text| {
                                                    el.child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(rgb(TEXT_SECONDARY))
                                                            .line_clamp(3)
                                                            .child(text),
                                                    )
                                                }),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .flex_shrink_0()
                                        .when(can_follow, |el| {
                                            el.child(crate::components::subscribe_button(
                                                "author-follow-btn",
                                                lang,
                                                is_followed,
                                                crate::components::SubscribeButtonSize::Regular,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.toggle_follow_author(
                                                        pubkey_for_follow.clone(),
                                                        cx,
                                                    );
                                                }),
                                            ))
                                        })
                                        .when(can_follow && is_followed, |el| {
                                            el.child(self.channel_bell(&profile.pubkey, cx))
                                        })
                                        .child(
                                            div()
                                                .id("copy-npub-btn")
                                                .p_2()
                                                .rounded_md()
                                                .tooltip(move |_, cx| {
                                                    NosTubeApp::tooltip_view(copy_hint.clone(), cx)
                                                })
                                                .bg(rgb(BG_BUTTON))
                                                .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                                                .border_1()
                                                .border_color(rgb(BORDER_SUBTLE))
                                                .cursor_pointer()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_string(
                                                            npub_for_copy.clone(),
                                                        ),
                                                    );
                                                    let lang = this.settings.language;
                                                    this.set_notice(
                                                        tr(lang, "notice.npub_copied"),
                                                        cx,
                                                    );
                                                }))
                                                .child(crate::icons::icon(
                                                    crate::icons::Icon::Copy,
                                                    14.0,
                                                )),
                                        ),
                                ),
                        )
                        .children(self.channel_live_banner(&profile.pubkey, cx))
                        // Tab bar (hidden when the channel has nothing at all)
                        .when(has_any_tab, |el| {
                            el.child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .px_6()
                                    .bg(rgb(BG_CHROME))
                                    .border_b_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .when(tab_count(AuthorTab::Videos) > 0, |el| {
                                        el.child(tab_btn(
                                            "tab-videos",
                                            tf(
                                                lang,
                                                "author.tab.videos",
                                                &[&catalog.videos.len().to_string()],
                                            ),
                                            AuthorTab::Videos,
                                            active_tab == AuthorTab::Videos,
                                            cx,
                                        ))
                                    })
                                    .when(tab_count(AuthorTab::Playlists) > 0, |el| {
                                        el.child(tab_btn(
                                            "tab-playlists",
                                            tf(
                                                lang,
                                                "author.tab.playlists",
                                                &[&catalog.playlists.len().to_string()],
                                            ),
                                            AuthorTab::Playlists,
                                            active_tab == AuthorTab::Playlists,
                                            cx,
                                        ))
                                    })
                                    .when(tab_count(AuthorTab::Shorts) > 0, |el| {
                                        el.child(tab_btn(
                                            "tab-shorts",
                                            tf(
                                                lang,
                                                "author.tab.shorts",
                                                &[&catalog.shorts.len().to_string()],
                                            ),
                                            AuthorTab::Shorts,
                                            active_tab == AuthorTab::Shorts,
                                            cx,
                                        ))
                                    })
                                    .when(tab_count(AuthorTab::Audio) > 0, |el| {
                                        el.child(tab_btn(
                                            "tab-audio",
                                            tf(
                                                lang,
                                                "author.tab.audio",
                                                &[&catalog.audio.len().to_string()],
                                            ),
                                            AuthorTab::Audio,
                                            active_tab == AuthorTab::Audio,
                                            cx,
                                        ))
                                    })
                                    .when(!clips.is_empty(), |el| {
                                        el.child(tab_btn(
                                            "tab-clips",
                                            tf(
                                                lang,
                                                "author.tab.clips",
                                                &[&clips.len().to_string()],
                                            ),
                                            AuthorTab::Clips,
                                            active_tab == AuthorTab::Clips,
                                            cx,
                                        ))
                                    }),
                            )
                        })
                        // Content
                        .child(tab_content),
                )
                .into_any_element()
        } else {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(rgb(TEXT_SECONDARY))
                .child(tr(lang, "author.no_profile"))
                .into_any_element()
        };

        div()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .flex()
            .flex_col()
            .bg(rgb(BG_CANVAS))
            .child(body)
            .into_any_element()
    }
}
