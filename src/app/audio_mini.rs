//! The player of very low windows: it fills the whole window, without top bar.

use super::audio_layout::Mini;
use crate::*;

impl NosTubeApp {
    pub(crate) fn render_audio_mini(
        &self,
        mini: Mini,
        cover: ImageSlot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(track) = self.audio.selected.as_ref() else {
            return div().into_any_element();
        };
        let has_prev = self.audio.adjacent_track(-1).is_some();
        let has_next = self.audio.adjacent_track(1).is_some();
        let skip = |id: &'static str, icon: icons::Icon, enabled: bool, delta: isize| {
            div()
                .id(id)
                .size(px(28.0))
                .flex_shrink_0()
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(if enabled {
                    rgb(0xffffff)
                } else {
                    rgba(0xffffff44)
                })
                .when(enabled, |el| {
                    el.cursor_pointer()
                        .hover(|s| s.bg(rgba(0xffffff1a)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.step_audio_track(delta, cx);
                        }))
                })
                .child(icons::icon(icon, 15.0))
        };
        let play = div()
            .id("audio-mini-play-pause")
            .size(px(34.0))
            .flex_shrink_0()
            .rounded_full()
            .bg(rgb(0xffffff))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .text_color(rgb(0x0b0b10))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_playback(cx)))
            .child(icons::icon(
                if self.playback.paused {
                    icons::Icon::Play
                } else {
                    icons::Icon::Pause
                },
                16.0,
            ));
        let buttons = div()
            .flex()
            .flex_row()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .when(mini.skip, |el| {
                el.child(skip("audio-mini-prev", icons::Icon::SkipBack, has_prev, -1))
            })
            .child(play)
            .when(mini.skip, |el| {
                el.child(skip(
                    "audio-mini-next",
                    icons::Icon::SkipForward,
                    has_next,
                    1,
                ))
            })
            .child(self.audio_mute_button(cx));
        let names = div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(single_line(&track.title)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgba(0xffffffaa))
                    .truncate()
                    .child(single_line(&track.artist)),
            );
        let expand_tip: SharedString = tr(self.settings.language, "audio.expand_library").into();
        let cover_box = div()
            .id("audio-mini-cover-expand")
            .size(px(mini.cover))
            .flex_shrink_0()
            .when(!mini.flush, |el| el.ml_2().rounded_md())
            .overflow_hidden()
            .bg(rgb(BG_CARD))
            .cursor_pointer()
            .hover(|s| s.opacity(0.9))
            .tooltip(move |_, cx| Self::tooltip_view(expand_tip.clone(), cx))
            .on_click(cx.listener(|this, _, window, cx| {
                this.toggle_mini_player(window, cx);
            }))
            .flex()
            .items_center()
            .justify_center()
            .children(cover.observer)
            .child(if let Some(image) = cover.loaded {
                img(image)
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element()
            } else {
                div()
                    .text_color(rgba(0xffffff55))
                    .child(icons::icon(icons::Icon::Radio, 18.0))
                    .into_any_element()
            });
        let body = if mini.stacked {
            div()
                .flex()
                .flex_col()
                .justify_center()
                .gap_1()
                .child(names)
                .when(mini.progress, |el| {
                    el.child(self.audio_seek_slider(0xffffff, cx))
                })
                .child(buttons)
        } else {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(names.flex_1())
                .child(buttons)
        };
        div()
            .id("audio-mini")
            .relative()
            .size_full()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .child(cover_box)
            .child(body.flex_1().min_w_0().pr_2())
            .into_any_element()
    }
}
