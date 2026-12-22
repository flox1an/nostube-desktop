//! What the player shows in place of a video that cannot be played.

use crate::components::primitives::button::{ButtonSize, ButtonVariant, button};
use crate::*;

/// i18n key of an explanation for mpv's error text (see `is_playback_error`).
fn explanation_key(status: &str) -> &'static str {
    const FORMAT_ERRORS: [&str; 3] = [
        "unrecognized file format",
        "no audio or video data played",
        "not supported",
    ];
    if FORMAT_ERRORS.iter().any(|error| status.contains(error)) {
        "player.error_format"
    } else if status.contains("loading failed") || status.contains("no playable URL") {
        "player.error_unreachable"
    } else {
        "player.error_other"
    }
}

/// Whether the queue has a video after the current one. A queue without the current video
/// is played from its start.
fn queue_goes_on<'a>(mut ids: impl Iterator<Item = &'a str>, current: Option<&str>) -> bool {
    let mut seen_any = false;
    let found = ids.any(|id| {
        seen_any = true;
        Some(id) == current
    });
    if found {
        ids.next().is_some()
    } else {
        seen_any
    }
}

impl NosTubeApp {
    fn has_next_video(&self) -> bool {
        if self.is_live_mode() {
            return false;
        }
        let current = self.selected_video.as_ref().map(|video| video.id.as_str());
        if matches!(self.main_view_mode, MainViewMode::Shorts) {
            queue_goes_on(self.shorts_stage_videos().map(|v| v.id.as_str()), current)
        } else {
            queue_goes_on(self.active_queue_videos().map(|v| v.id.as_str()), current)
        }
    }

    pub(crate) fn render_playback_error(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let status = &self.playback.status_text;
        let title = if self.is_live_mode() {
            "player.unable_to_play_live"
        } else {
            "player.unable_to_play"
        };
        let has_sources = self
            .selected_video
            .as_ref()
            .is_some_and(|v| v.video_urls.len() > 1);

        let retry = button(
            "retry-same-video-btn",
            tr(lang, "player.retry_same"),
            ButtonVariant::Primary,
            ButtonSize::Regular,
            cx.listener(|this, _, _, cx| this.retry_current_playback(cx)),
        );
        let next = self.has_next_video().then(|| {
            button(
                "try-next-video-btn",
                tr(lang, "player.try_next"),
                ButtonVariant::Secondary,
                ButtonSize::Regular,
                cx.listener(|this, _, window, cx| {
                    if matches!(this.main_view_mode, MainViewMode::Shorts) {
                        this.short_adjacent_video(1, Some(window), cx);
                    } else {
                        this.play_adjacent_video(1, Some(window), cx);
                    }
                }),
            )
        });
        let other_source = has_sources.then(|| {
            button(
                "other-source-btn",
                tr(lang, "player.other_source"),
                ButtonVariant::Secondary,
                ButtonSize::Regular,
                cx.listener(|this, _, _, cx| {
                    this.open_right_sidebar_tab(RightSidebarTab::Info, cx);
                }),
            )
        });

        let details_toggle = div()
            .id("error-details-toggle")
            .cursor_pointer()
            .text_xs()
            .text_color(rgb(TEXT_MUTED))
            .hover(|s| s.text_color(rgb(TEXT_SECONDARY)))
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .on_click(cx.listener(|this, _, _, cx| {
                this.error_details_open = !this.error_details_open;
                cx.notify();
            }))
            .child(icons::icon(
                if self.error_details_open {
                    icons::Icon::ChevronDown
                } else {
                    icons::Icon::ChevronRight
                },
                12.0,
            ))
            .child(tr(lang, "player.technical_details"));

        div()
            .id("playback-error")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x000000b0))
            .p_4()
            .cursor_default()
            // The wheel still switches between Shorts.
            .block_mouse_except_scroll()
            // Clicks must not pause the player underneath.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_3()
                    // Shorts frames can be narrower than the card.
                    .w_full()
                    .max_w(px(380.0))
                    .p_5()
                    .rounded_xl()
                    .bg(rgb(BG_ELEVATED))
                    .border_1()
                    .border_color(rgba(0xf8717144))
                    .text_center()
                    .child(
                        div()
                            .w_full()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_ERROR))
                            .child(tr(lang, title)),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(tr(lang, explanation_key(status))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .child(retry)
                            .children(next)
                            .children(other_source),
                    )
                    .child(details_toggle)
                    .when(self.error_details_open, |card| {
                        card.child(
                            div()
                                .w_full()
                                .p_2()
                                .rounded_md()
                                .bg(rgb(BG_CARD))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(status.clone()),
                        )
                    }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explains_mpv_errors() {
        for (status, key) in [
            ("Playback error: loading failed", "player.error_unreachable"),
            ("Load error: no playable URL", "player.error_unreachable"),
            (
                "Playback error: unrecognized file format",
                "player.error_format",
            ),
            (
                "Playback error: audio output initialization failed",
                "player.error_other",
            ),
        ] {
            assert!(is_playback_error(status));
            assert_eq!(explanation_key(status), key, "{status}");
        }
    }

    #[test]
    fn audio_files_do_not_wait_for_a_picture() {
        assert!(awaits_picture(false, "Loading..."));
        assert!(!awaits_picture(true, "Loading..."));
        assert!(!awaits_picture(false, "Playing"));
    }

    #[test]
    fn next_video_needs_a_queue_that_goes_on() {
        let goes_on = |ids: &[&str], current| queue_goes_on(ids.iter().copied(), current);
        assert!(goes_on(&["a", "b"], Some("a")));
        assert!(!goes_on(&["a", "b"], Some("b")));
        assert!(!goes_on(&["a"], Some("a")));
        assert!(goes_on(&["a"], Some("linked")));
        assert!(!goes_on(&[], Some("a")));
    }
}
