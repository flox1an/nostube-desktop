use gpui::{
    AnyElement, App, ClickEvent, ElementId, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, div, px, rgb,
};

use crate::{
    ACCENT_VIOLET, ACCENT_VIOLET_HOVER, BG_BUTTON, BG_BUTTON_HOVER, BORDER_SUBTLE, TEXT_PRIMARY,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ButtonVariant {
    Primary,
    Secondary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ButtonSize {
    Compact,
    Regular,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ButtonColors {
    pub(crate) bg: u32,
    pub(crate) hover_bg: u32,
    pub(crate) border: u32,
    pub(crate) fg: u32,
}

pub(crate) fn button_colors(variant: ButtonVariant) -> ButtonColors {
    match variant {
        ButtonVariant::Primary => ButtonColors {
            bg: ACCENT_VIOLET,
            hover_bg: ACCENT_VIOLET_HOVER,
            border: ACCENT_VIOLET,
            fg: TEXT_PRIMARY,
        },
        ButtonVariant::Secondary => ButtonColors {
            bg: BG_BUTTON,
            hover_bg: BG_BUTTON_HOVER,
            border: BORDER_SUBTLE,
            fg: TEXT_PRIMARY,
        },
    }
}

pub(crate) fn button_padding(size: ButtonSize) -> (f32, f32) {
    match size {
        ButtonSize::Compact => (10.0, 4.0),
        ButtonSize::Regular => (12.0, 8.0),
    }
}

/// Reusable labeled action button with consistent padding, border, and hover states.
pub(crate) fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    variant: ButtonVariant,
    size: ButtonSize,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let colors = button_colors(variant);
    let (pad_x, pad_y) = button_padding(size);

    div()
        .id(id)
        .flex_shrink_0()
        .px(px(pad_x))
        .py(px(pad_y))
        .rounded_md()
        .bg(rgb(colors.bg))
        .hover(move |s| s.bg(rgb(colors.hover_bg)))
        .border_1()
        .border_color(rgb(colors.border))
        .cursor_pointer()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(colors.fg))
        .whitespace_nowrap()
        .on_click(on_click)
        .child(label.into())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_colors_distinguish_primary_and_secondary() {
        let primary = button_colors(ButtonVariant::Primary);
        let secondary = button_colors(ButtonVariant::Secondary);
        assert_eq!(primary.bg, ACCENT_VIOLET);
        assert_eq!(primary.hover_bg, ACCENT_VIOLET_HOVER);
        assert_eq!(secondary.bg, BG_BUTTON);
        assert_eq!(secondary.hover_bg, BG_BUTTON_HOVER);
        assert_ne!(primary.border, secondary.border);
    }

    #[test]
    fn button_padding_scales_with_size() {
        let (cx, cy) = button_padding(ButtonSize::Compact);
        let (rx, ry) = button_padding(ButtonSize::Regular);
        assert!(rx > cx);
        assert!(ry > cy);
    }
}
