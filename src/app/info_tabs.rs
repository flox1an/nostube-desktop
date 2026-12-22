//! The right panel's tabs for a video, and the list of the playlist that is playing.

use crate::accent;
use crate::*;

/// Title, kind, duration and publish date.
pub(super) fn render_info_title(
    video: &VideoItem,
    duration_label: &str,
    meta_suffix: &str,
    lang: Language,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(TEXT_PRIMARY))
                .child(video.title.clone()),
        )
        .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child({
            let kind_label = video_kind_label(video.kind, lang);
            let kind_short = video.kind.to_string();
            tf(
                lang,
                "info.meta",
                &[kind_label, &kind_short, duration_label, meta_suffix],
            )
        }))
        .when_some(
            published_label(video.published_at, &jiff::tz::TimeZone::system(), lang),
            |el, label| el.child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(label)),
        )
}

fn info_panel_open(shown: bool, tab: RightSidebarTab, is_live: bool) -> bool {
    shown && !(is_live && tab == RightSidebarTab::Chat)
}

impl NosTubeApp {
    /// Whether the side panel is open with one of its tabs. A live stream's chat has its own
    /// button and does not count.
    pub(crate) fn info_panel_open(&self) -> bool {
        info_panel_open(
            self.show_info_sidebar,
            self.right_sidebar_tab,
            self.is_live_mode(),
        )
    }

    /// Opens or closes the whole side panel. The open tab is kept for the next time.
    pub(crate) fn toggle_info_sidebar(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.is_gallery_mode() {
            self.exit_gallery_to_player(cx);
            self.open_right_sidebar_tab(self.info_tab(), cx);
            return;
        }
        self.show_info_sidebar = !self.info_panel_open();
        self.right_sidebar_tab = self.info_tab();
        self.note_user_activity();
        cx.notify();
    }

    /// Opens or closes the live chat, or the comments of a video.
    pub(crate) fn toggle_discussion(&mut self, cx: &mut Context<Self>) {
        let tab = if self.is_live_mode() {
            RightSidebarTab::Chat
        } else {
            RightSidebarTab::Comments
        };
        if self.is_gallery_mode() {
            self.exit_gallery_to_player(cx);
            self.open_right_sidebar_tab(tab, cx);
            return;
        }
        self.show_info_sidebar = !(self.show_info_sidebar && self.right_sidebar_tab == tab);
        self.right_sidebar_tab = tab;
        self.note_user_activity();
        cx.notify();
    }

    /// The tab to show. Chat belongs to live streams, and the playlist to a playing playlist.
    pub(crate) fn info_tab(&self) -> RightSidebarTab {
        match self.right_sidebar_tab {
            RightSidebarTab::Chat => RightSidebarTab::Info,
            RightSidebarTab::Playlist if !self.in_playlist() => RightSidebarTab::Info,
            tab => tab,
        }
    }

    fn in_playlist(&self) -> bool {
        !self.is_live_mode() && matches!(self.active_queue, ActiveQueue::Playlist { .. })
    }

    /// Icons, so that all tabs fit into one row; only the open tab spells out its name.
    pub(crate) fn render_info_tab_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let active_tab = self.info_tab();
        let comments = self.community_comment_count();

        let mut tabs = vec![
            (
                "right-tab-info",
                icons::Icon::Info,
                "info.tab_info",
                RightSidebarTab::Info,
            ),
            (
                "right-tab-comments",
                icons::Icon::MessageCircle,
                "info.tab_comments",
                RightSidebarTab::Comments,
            ),
            (
                "right-tab-related",
                icons::Icon::Sparkles,
                "info.tab_related",
                RightSidebarTab::Related,
            ),
        ];
        if self.in_playlist() {
            tabs.push((
                "right-tab-playlist",
                icons::Icon::ListVideo,
                "playlist.title",
                RightSidebarTab::Playlist,
            ));
        }

        div()
            .flex()
            .flex_row()
            .gap_1()
            .p_1()
            .rounded_lg()
            .bg(rgb(BG_CARD))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .children(tabs.into_iter().map(|(id, icon, label, tab)| {
                let active = active_tab == tab;
                let label: SharedString = tr(lang, label).into();
                let count = (tab == RightSidebarTab::Comments && comments > 0)
                    .then(|| comments.to_string());
                let color = rgb(if active {
                    accent::text()
                } else {
                    TEXT_SECONDARY
                });
                let tooltip = label.clone();
                div()
                    .id(id)
                    .when(active, |el| el.flex_auto())
                    .when(!active, |el| el.flex_1())
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap_1p5()
                    .h(px(28.0))
                    .px_2()
                    .rounded_md()
                    .cursor_pointer()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .when(active, |el| el.bg(rgba(accent::tint(0x24))))
                    .hover(|s| s.bg(rgba(0xffffff12)))
                    .when(!active, |el| {
                        el.tooltip(move |_, cx| Self::tooltip_view(tooltip.clone(), cx))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.right_sidebar_tab = tab;
                        cx.notify();
                    }))
                    .child(icons::icon(icon, 15.0))
                    .when(active, |el| {
                        el.child(div().min_w_0().truncate().child(label))
                    })
                    .children(count.map(|count| div().flex_shrink_0().child(count)))
            }))
            .into_any_element()
    }

    pub(crate) fn render_playlist_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let ActiveQueue::Playlist { title, videos } = &self.active_queue else {
            return div().into_any_element();
        };
        let lang = self.settings.language;
        let status = self.playlist_progress_badge().unwrap_or_else(|| {
            let count = videos.len().to_string();
            tf(lang, "common.videos_count", &[&count])
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .line_clamp(2)
                            .child(title.clone()),
                    )
                    .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(status)),
            )
            .child(self.virtual_playlist(title, videos, cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_panel_is_open_with_any_tab_but_the_live_chat() {
        use RightSidebarTab::{Chat, Comments, Info, Playlist, Related};
        for tab in [Info, Comments, Related, Playlist] {
            assert!(info_panel_open(true, tab, false));
            assert!(info_panel_open(true, tab, true));
            assert!(!info_panel_open(false, tab, false));
        }
        assert!(!info_panel_open(true, Chat, true));
        assert!(info_panel_open(true, Chat, false));
    }
}
