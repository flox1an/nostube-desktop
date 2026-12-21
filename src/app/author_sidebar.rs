use crate::*;

impl NosTubeApp {
    pub(crate) fn render_author_overview_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let current_id = self.selected_video.as_ref().map(|v| v.id.as_str());

        let body: AnyElement = if self.author_loading {
            div()
                .p_4()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(tr(lang, "author.loading_overview")),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child(tr(lang, "author.loading_overview_desc")),
                )
                .into_any_element()
        } else if let Some(err) = &self.author_error {
            div()
                .p_4()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_ERROR))
                        .child(tr(lang, "author.overview_load_failed")),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(truncate_chars(err, 120)),
                )
                .into_any_element()
        } else if let Some(catalog) = &self.author_catalog {
            let nip05 = catalog
                .profile
                .nip05
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let about = catalog
                .profile
                .about
                .as_deref()
                .map(single_line)
                .filter(|s| !s.is_empty())
                .map(|s| truncate_chars(&s, 110));

            let mut video_rows = Vec::new();
            for (idx, v) in catalog.videos.iter().take(5).enumerate() {
                let is_current = current_id == Some(v.id.as_str());
                video_rows.push(self.render_compact_video_row(
                    "author-ov-vid",
                    idx,
                    v,
                    is_current,
                    ActiveQueue::AuthorVideos,
                    false,
                    None,
                    cx,
                ));
            }

            let mut playlist_rows = Vec::new();
            for (idx, pl) in catalog.playlists.iter().take(4).enumerate() {
                let pl_click = pl.clone();
                playlist_rows.push(
                    div()
                        .id(("author-ov-pl", idx))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(rgb(BG_CARD))
                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_playlist(pl_click.clone(), false, cx);
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(TEXT_PRIMARY))
                                .truncate()
                                .child(pl.title.clone()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .px_1()
                                .py_1()
                                .rounded_sm()
                                .bg(rgba(0x8b5cf628))
                                .text_xs()
                                .text_color(rgb(ACCENT_VIOLET_TEXT))
                                .child({
                                    let count = pl.item_refs.len().to_string();
                                    tf(lang, "common.videos_count", &[&count])
                                }),
                        )
                        .into_any_element(),
                );
            }

            let mut short_tiles = Vec::new();
            for (idx, sh) in catalog.shorts.iter().take(4).enumerate() {
                let is_current = current_id == Some(sh.id.as_str());
                let thumb = self.video_thumbnail_image(sh);
                let short_click = sh.clone();
                short_tiles.push(
                    div()
                        .id(("author-ov-short", idx))
                        .relative()
                        .flex_shrink_0()
                        .w(px(136.0))
                        .h(px(190.0))
                        .rounded_lg()
                        .overflow_hidden()
                        .bg(rgb(0x0b0b10))
                        .border_1()
                        .border_color(if is_current {
                            rgb(ACCENT_VIOLET)
                        } else {
                            rgb(BORDER_SUBTLE)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_video(
                                short_click.clone(),
                                ActiveQueue::AuthorShorts,
                                window,
                                cx,
                            );
                        }))
                        .children(thumb.observer)
                        .child(if let Some(image) = thumb.loaded {
                            img(image)
                                .size_full()
                                .object_fit(ObjectFit::Cover)
                                .into_any_element()
                        } else {
                            div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_sm()
                                .text_color(rgb(TEXT_MUTED))
                                .child(icons::icon(icons::Icon::Play, 16.0))
                                .into_any_element()
                        })
                        .child(
                            div()
                                .absolute()
                                .bottom(px(0.0))
                                .left(px(0.0))
                                .right(px(0.0))
                                .px_2()
                                .py_2()
                                .bg(rgba(0x000000b8))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(0xffffff))
                                .line_clamp(2)
                                .child(truncate_chars(&single_line(&sh.title), 36)),
                        )
                        .into_any_element(),
                );
            }

            let videos_count = catalog.videos.len();
            let playlists_count = catalog.playlists.len();
            let shorts_count = catalog.shorts.len();
            let can_follow = is_real_author_pubkey(&catalog.profile.pubkey);
            let is_followed = crate::community::follows::is_following(
                &self.community.follows,
                &catalog.profile.pubkey,
            );
            let pubkey_for_follow = catalog.profile.pubkey.clone();

            div()
                .flex()
                .flex_col()
                .gap_4()
                .pb_4()
                // Compact Profile Card
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .px_3()
                        .pt_3()
                        .child(
                            div().flex().flex_row().items_center().gap_3().child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .gap_1()
                                    .child(self.profile_identity(
                                        &catalog.profile.pubkey,
                                        None,
                                        40.,
                                    ))
                                    .when_some(nip05, |el, addr| {
                                        el.child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(ACCENT_VIOLET_TEXT))
                                                .truncate()
                                                .child(addr),
                                        )
                                    }),
                            ),
                        )
                        .when_some(about, |el, bio| {
                            el.child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .line_clamp(2)
                                    .child(bio),
                            )
                        })
                        .when(can_follow, |el| {
                            el.child(
                                div()
                                    .id("author-sidebar-follow-btn")
                                    .self_start()
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .bg(if is_followed {
                                        rgb(BG_BUTTON)
                                    } else {
                                        rgb(ACCENT_VIOLET)
                                    })
                                    .hover(|s| {
                                        if is_followed {
                                            s.bg(rgb(BG_BUTTON_HOVER))
                                        } else {
                                            s.bg(rgb(ACCENT_VIOLET_HOVER))
                                        }
                                    })
                                    .border_1()
                                    .border_color(if is_followed {
                                        rgb(BORDER_SUBTLE)
                                    } else {
                                        rgb(ACCENT_VIOLET)
                                    })
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_follow_author(pubkey_for_follow.clone(), cx);
                                    }))
                                    .child(if is_followed {
                                        tr(lang, "subs.following")
                                    } else {
                                        tr(lang, "subs.follow")
                                    }),
                            )
                        }),
                )
                // Section 1: Neueste Videos
                .when(!video_rows.is_empty(), |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .px_3()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(tr(lang, "author.section.latest_videos")),
                                    )
                                    .child(
                                        div()
                                            .id("ov-all-videos")
                                            .cursor_pointer()
                                            .text_xs()
                                            .text_color(rgb(ACCENT_VIOLET_TEXT))
                                            .hover(|s| s.text_color(rgb(0xffffff)))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.main_view_mode =
                                                    MainViewMode::AuthorFull(AuthorTab::Videos);
                                                cx.notify();
                                            }))
                                            .child({
                                                let count = videos_count.to_string();
                                                tf(lang, "author.see_all", &[&count])
                                            }),
                                    ),
                            )
                            .child(div().flex().flex_col().children(video_rows)),
                    )
                })
                // Section 2: Playlists
                .when(!playlist_rows.is_empty(), |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .px_3()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(tr(lang, "author.section.playlists")),
                                    )
                                    .child(
                                        div()
                                            .id("ov-all-playlists")
                                            .cursor_pointer()
                                            .text_xs()
                                            .text_color(rgb(ACCENT_VIOLET_TEXT))
                                            .hover(|s| s.text_color(rgb(0xffffff)))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.main_view_mode =
                                                    MainViewMode::AuthorFull(AuthorTab::Playlists);
                                                cx.notify();
                                            }))
                                            .child({
                                                let count = playlists_count.to_string();
                                                tf(lang, "author.see_all", &[&count])
                                            }),
                                    ),
                            )
                            .child(div().flex().flex_col().gap_1().children(playlist_rows)),
                    )
                })
                // Section 3: Neueste Shorts (2-column portrait mini-grid)
                .when(!short_tiles.is_empty(), |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .px_3()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(tr(lang, "author.section.latest_shorts")),
                                    )
                                    .child(
                                        div()
                                            .id("ov-all-shorts")
                                            .cursor_pointer()
                                            .text_xs()
                                            .text_color(rgb(ACCENT_VIOLET_TEXT))
                                            .hover(|s| s.text_color(rgb(0xffffff)))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.main_view_mode =
                                                    MainViewMode::AuthorFull(AuthorTab::Shorts);
                                                cx.notify();
                                            }))
                                            .child({
                                                let count = shorts_count.to_string();
                                                tf(lang, "author.see_all", &[&count])
                                            }),
                                    ),
                            )
                            .child(div().flex().flex_wrap().gap_2().children(short_tiles)),
                    )
                })
                .when(
                    videos_count == 0 && playlists_count == 0 && shorts_count == 0,
                    |el| {
                        el.child(
                            div()
                                .px_3()
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(tr(lang, "author.empty")),
                        )
                    },
                )
                .into_any_element()
        } else {
            div()
                .p_4()
                .text_xs()
                .text_color(rgb(TEXT_SECONDARY))
                .child(tr(lang, "author.none_selected"))
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(310.0))
            .h_full()
            .bg(rgb(BG_SIDEBAR))
            .border_r_1()
            .border_color(rgb(BORDER_SUBTLE))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(
                        div()
                            .id("ov-back-feed")
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_SECONDARY))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar_mode = SidebarMode::Feed;
                                cx.notify();
                            }))
                            .child(tr(lang, "author.back_to_feed")),
                    )
                    .child(
                        div()
                            .id("ov-full-view")
                            .px_2()
                            .py_1()
                            .rounded_full()
                            .bg(rgba(0x8b5cf628))
                            .hover(|s| s.bg(rgba(0x8b5cf640)))
                            .border_1()
                            .border_color(rgba(0x8b5cf655))
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(ACCENT_VIOLET_TEXT))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.main_view_mode = MainViewMode::AuthorFull(AuthorTab::Videos);
                                cx.notify();
                            }))
                            .child(tr(lang, "author.full_view")),
                    ),
            )
            .child(
                div()
                    .id("author-overview-scroll")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.author_scroll_handle)
                    .child(body),
            )
            .into_any_element()
    }
}
