use super::cards::{
    CARD_TITLE_HEIGHT_PX, CARD_TITLE_LINE_HEIGHT_PX, CARD_TITLE_LINES, normalize_card_title,
};
use crate::accent;
use crate::components::ThumbnailSize;
use crate::*;

const CARD_GROUP: &str = "video-card";

fn thumbnail_height(width: f32, portrait: bool) -> f32 {
    if portrait {
        width * 1.5
    } else {
        width * 9. / 16.
    }
}

pub(super) fn grid_card_height(width: f32, portrait: bool) -> f32 {
    // Two borders, metadata padding, title, gap, and author line.
    thumbnail_height(width, portrait) + 2. + 24. + CARD_TITLE_HEIGHT_PX + 4. + 20.
}

impl NosTubeApp {
    pub(crate) fn render_compact_video_row(
        &self,
        id_prefix: &'static str,
        idx: usize,
        video: &VideoItem,
        is_current: bool,
        queue: ActiveQueue,
        number_label: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let published = relative_time_label(video.published_at, lang);
        let title = truncate_chars(&single_line(&video.title), 44);
        let author = self.video_identity(video);
        let pubkey_for_click = video.pubkey.clone();
        let can_click_author = is_real_author_pubkey(&pubkey_for_click);
        let video_for_click = video.clone();

        let portrait = is_short_video(video);
        let warning = self.nsfw_label(video);
        let (thumb_w, thumb_h) = match (number_label.is_some(), portrait) {
            (true, true) => (48.0, 72.0),
            (false, true) => (64.0, 96.0),
            (true, false) => (76.0, 44.0),
            (false, false) => (100.0, 56.0),
        };

        div()
            .id((id_prefix, idx))
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .w_full()
            .px_2()
            .py_2()
            .bg(if is_current {
                rgb(BG_ACTIVE_ROW)
            } else {
                rgba(0x00000000)
            })
            .hover(|s| {
                if is_current {
                    s.bg(rgb(BG_ACTIVE_ROW))
                } else {
                    s.bg(rgb(BG_CARD_HOVER))
                }
            })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_video(video_for_click.clone(), queue.clone(), window, cx);
            }))
            .when(is_current, |el| {
                el.child(
                    div()
                        .absolute()
                        .top(px(0.0))
                        .bottom(px(0.0))
                        .left(px(0.0))
                        .w(px(2.0))
                        .bg(rgb(accent::fill())),
                )
            })
            .when_some(number_label, |el, num| {
                el.child(
                    div()
                        .flex_shrink_0()
                        .w(px(20.0))
                        .text_xs()
                        .font_weight(if is_current {
                            FontWeight::BOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if is_current {
                            rgb(accent::text())
                        } else {
                            rgb(TEXT_MUTED)
                        })
                        .child(num),
                )
            })
            .child(
                self.video_thumbnail(video, ThumbnailSize::Small, None)
                    .flex_shrink_0()
                    .w(px(thumb_w))
                    .h(px(thumb_h)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if is_current {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if is_current {
                                rgb(0xffffff)
                            } else {
                                rgb(TEXT_PRIMARY)
                            })
                            .line_clamp(2)
                            .child(title),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .min_w_0()
                            .child(if can_click_author {
                                let author_id = format!("{id_prefix}-author-{idx}");
                                div()
                                    .id(SharedString::from(author_id))
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(if is_current {
                                        rgb(accent::text())
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .hover(|s| s.text_color(rgb(accent::text())))
                                    .truncate()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.open_author(pubkey_for_click.clone(), vec![], cx);
                                    }))
                                    .child(author)
                                    .into_any_element()
                            } else {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(if is_current {
                                        rgb(accent::text())
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .truncate()
                                    .child(author)
                                    .into_any_element()
                            })
                            .when_some(published, |el, label| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(label),
                                )
                            })
                            .when_some(warning, |el, _| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .px_1()
                                        .rounded_sm()
                                        .bg(rgba(0xb91c1cdd))
                                        .text_xs()
                                        .text_color(rgb(0xffffff))
                                        .child(tr(lang, "common.nsfw")),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    /// Opens the save dialog. It shows under the pointer, or while the video is on the
    /// user's list for later.
    fn card_save_button(
        &self,
        id_prefix: &'static str,
        idx: usize,
        video: &VideoItem,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if is_local_video_item(video) {
            return None;
        }
        let later = self.library.saved.is_later(video);
        let hint: SharedString = tr(self.settings.language, "library.save_title").into();
        let video = video.clone();
        Some(
            div()
                .id(SharedString::from(format!("{id_prefix}-save-{idx}")))
                .absolute()
                .top(px(8.0))
                .left(px(8.0))
                .p_1p5()
                .rounded_md()
                .bg(rgba(0x000000cc))
                .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                .text_color(rgb(if later { accent::text() } else { 0xffffff }))
                .when(!later, |el| {
                    el.invisible().group_hover(CARD_GROUP, |s| s.visible())
                })
                .tooltip(move |_, cx| Self::tooltip_view(hint.clone(), cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.open_save_dialog(video.clone(), cx);
                }))
                .child(icons::icon(icons::Icon::Bookmark, 14.0))
                .into_any_element(),
        )
    }

    pub(crate) fn render_grid_card(
        &self,
        id_prefix: &'static str,
        idx: usize,
        video: &VideoItem,
        is_current: bool,
        queue: ActiveQueue,
        card_width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let title = normalize_card_title(&video.title);
        let author = self.video_identity(video);
        // Relative publish date like nostube web ("3 days ago"); kind as fallback.
        let meta_label = relative_time_label(video.published_at, lang)
            .unwrap_or_else(|| video_kind_label(video.kind, lang).to_string());
        let pubkey_for_click = video.pubkey.clone();
        let can_click_author = is_real_author_pubkey(&pubkey_for_click);
        let video_for_click = video.clone();
        let portrait = is_short_video(video);
        let thumb_height = thumbnail_height(
            card_width,
            portrait && !matches!(self.main_view_mode, MainViewMode::Subscriptions),
        );
        let progress = self
            .history_progress(&video.id)
            .filter(|value| *value > 0.01 && *value < 0.99);
        let warning = self.nsfw_label(video);

        div()
            .id((id_prefix, idx))
            .group(CARD_GROUP)
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(card_width))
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
                this.open_video(video_for_click.clone(), queue.clone(), window, cx);
            }))
            .child(
                self.video_thumbnail(video, ThumbnailSize::Large, progress)
                    .h(px(thumb_height))
                    .when_some(warning, |el, _| {
                        el.child(
                            div()
                                .absolute()
                                .top(px(8.0))
                                .right(px(8.0))
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(rgba(0xb91c1cdd))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(0xffffff))
                                .child(tr(lang, "common.nsfw")),
                        )
                    })
                    .children(self.card_save_button(id_prefix, idx, video, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap_1()
                    .p_3()
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .h(px(CARD_TITLE_HEIGHT_PX))
                            .overflow_hidden()
                            .text_sm()
                            .line_height(px(CARD_TITLE_LINE_HEIGHT_PX))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .line_clamp(CARD_TITLE_LINES)
                            .text_ellipsis()
                            .child(title),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .min_w_0()
                            .child(if can_click_author {
                                let author_id = format!("{id_prefix}-author-{idx}");
                                div()
                                    .id(SharedString::from(author_id))
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(if is_current {
                                        rgb(accent::text())
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .hover(|s| s.text_color(rgb(accent::text())))
                                    .truncate()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.open_author(pubkey_for_click.clone(), vec![], cx);
                                    }))
                                    .child(author)
                                    .into_any_element()
                            } else {
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .truncate()
                                    .child(author)
                                    .into_any_element()
                            })
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(format!("· {meta_label}")),
                            ),
                    ),
            )
            .into_any_element()
    }
}
