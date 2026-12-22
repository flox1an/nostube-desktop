use gpui::{AnyElement, App, FontWeight, Window, div, img, prelude::*, px, rgb, rgba};

use crate::i18n::Language;
use crate::ui_controls::{
    ACTIVE_PILL_BORDER, CARD_BORDER, CONTROL_PILL_BG, CONTROL_TRACK_BG, HOVER_WASH, TEXT_PRIMARY,
    TEXT_SECONDARY,
};

type OnPick = Box<dyn Fn(&mut Window, &mut App)>;

/// Tiles of equal size with flag and name. `on_pick` makes the click handler of a language.
pub(crate) fn language_picker(
    current: Language,
    on_pick: impl Fn(Language) -> OnPick,
) -> AnyElement {
    div()
        .grid()
        .grid_cols(4)
        .gap_2()
        .children(Language::ALL.map(|language| {
            let active = language == current;
            let pick = on_pick(language);
            div()
                .id(("language", language as usize))
                .flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .px(px(10.0))
                .h(px(34.0))
                .rounded(px(8.0))
                .border_1()
                .text_xs()
                .whitespace_nowrap()
                .cursor_pointer()
                .map(|tile| {
                    if active {
                        tile.bg(rgb(CONTROL_PILL_BG))
                            .border_color(rgba(ACTIVE_PILL_BORDER))
                            .text_color(rgb(TEXT_PRIMARY))
                            .font_weight(FontWeight::SEMIBOLD)
                    } else {
                        tile.bg(rgb(CONTROL_TRACK_BG))
                            .border_color(rgba(CARD_BORDER))
                            .text_color(rgb(TEXT_SECONDARY))
                            .hover(|s| s.bg(rgba(HOVER_WASH)).text_color(rgb(TEXT_PRIMARY)))
                    }
                })
                .child(
                    img(language.flag())
                        .flex_shrink_0()
                        .w(px(21.0))
                        .h(px(14.0))
                        .rounded(px(2.0)),
                )
                .child(language.label())
                .on_click(move |_, window, cx| pick(window, cx))
        }))
        .into_any_element()
}
