use gpui::{
    AnyElement, App, ClickEvent, ElementId, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, StatefulInteractiveElement, Styled, Window, anchored, deferred,
    div, prelude::FluentBuilder, px, rgb, rgba,
};

use crate::{ACCENT_VIOLET_TEXT, BG_BUTTON_HOVER, BG_ELEVATED, BORDER_SUBTLE, TEXT_PRIMARY, icons};

const MIN_MENU_WIDTH_FLOOR: f32 = 120.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuPlacement {
    /// Opens anchored below the trigger using GPUI's window-snapped deferred layer.
    Below,
    /// Opens directly above and right-aligned relative to the trigger wrapper (e.g. bottom transport bar).
    AboveRight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MenuItemColors {
    pub(crate) bg_rgba: u32,
    pub(crate) fg_rgb: u32,
}

pub(crate) fn menu_item_colors(selected: bool) -> MenuItemColors {
    if selected {
        MenuItemColors {
            bg_rgba: 0x8b5cf624,
            fg_rgb: ACCENT_VIOLET_TEXT,
        }
    } else {
        MenuItemColors {
            bg_rgba: 0x00000000,
            fg_rgb: TEXT_PRIMARY,
        }
    }
}

pub(crate) fn effective_menu_width(requested: f32) -> f32 {
    requested.max(MIN_MENU_WIDTH_FLOOR)
}

/// Renders a single selectable menu row with an optional trailing checkmark.
pub(crate) fn popup_menu_item(
    id: impl Into<ElementId>,
    label: impl Into<gpui::SharedString>,
    selected: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let colors = menu_item_colors(selected);
    div()
        .id(id)
        .px_2p5()
        .py_1p5()
        .rounded_md()
        .cursor_pointer()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .text_xs()
        .bg(rgba(colors.bg_rgba))
        .text_color(rgb(colors.fg_rgb))
        .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
        .on_click(on_click)
        .child(label.into())
        .when(selected, |el| {
            el.child(icons::icon(icons::Icon::Check, 12.0))
        })
        .into_any_element()
}

pub(crate) type MouseDownOutHandler = Box<dyn Fn(&MouseDownEvent, &mut Window, &mut App) + 'static>;

/// Renders a reusable popup menu surface with consistent elevation, border, and click handling.
pub(crate) fn popup_menu(
    id: impl Into<ElementId>,
    placement: MenuPlacement,
    min_width: f32,
    on_mouse_down_out: Option<MouseDownOutHandler>,
    items: Vec<AnyElement>,
) -> AnyElement {
    let width = effective_menu_width(min_width);
    let mut surface = div()
        .id(id)
        .occlude()
        .min_w(px(width))
        .p_1()
        .flex()
        .flex_col()
        .gap_0p5()
        .rounded_lg()
        .bg(rgb(BG_ELEVATED))
        .border_1()
        .border_color(rgb(BORDER_SUBTLE))
        .shadow_lg()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .children(items);

    if let Some(handler) = on_mouse_down_out {
        surface = surface.on_mouse_down_out(handler);
    }

    match placement {
        MenuPlacement::Below => {
            deferred(anchored().snap_to_window().child(surface.mt_1())).into_any_element()
        }
        MenuPlacement::AboveRight => surface
            .absolute()
            .bottom(px(34.0))
            .right(px(0.0))
            .into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_item_colors_distinguish_selected_and_default() {
        let selected = menu_item_colors(true);
        let default = menu_item_colors(false);
        assert_ne!(selected.bg_rgba, default.bg_rgba);
        assert_eq!(selected.fg_rgb, ACCENT_VIOLET_TEXT);
        assert_eq!(default.fg_rgb, TEXT_PRIMARY);
        assert_eq!(default.bg_rgba, 0x00000000);
    }

    #[test]
    fn effective_menu_width_enforces_floor() {
        assert_eq!(effective_menu_width(40.0), MIN_MENU_WIDTH_FLOOR);
        assert_eq!(effective_menu_width(120.0), 120.0);
        assert_eq!(effective_menu_width(180.0), 180.0);
    }
}
