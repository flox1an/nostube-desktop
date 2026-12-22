use crate::accent;
use gpui::{
    AnyElement, App, ClickEvent, ElementId, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, rgb, rgba,
};

use crate::{TEXT_SECONDARY, icons};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IconButtonColors {
    pub(crate) bg_rgba: u32,
    pub(crate) hover_bg_rgba: u32,
    pub(crate) fg_rgb: u32,
}

pub(crate) fn icon_button_colors(active: bool) -> IconButtonColors {
    if active {
        IconButtonColors {
            bg_rgba: accent::tint(0x24),
            hover_bg_rgba: accent::tint(0x36),
            fg_rgb: accent::text(),
        }
    } else {
        IconButtonColors {
            bg_rgba: 0x00000000,
            hover_bg_rgba: 0xffffff12,
            fg_rgb: TEXT_SECONDARY,
        }
    }
}

/// Reusable chrome icon toggle button (used in the title bar and sidebars).
pub(crate) fn icon_toggle_button(
    id: impl Into<ElementId>,
    icon: icons::Icon,
    size: f32,
    active: bool,
    tooltip: Option<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let colors = icon_button_colors(active);
    let mut el = div()
        .id(id)
        .px_2()
        .py_1()
        .rounded_md()
        .bg(rgba(colors.bg_rgba))
        .hover(move |s| s.bg(rgba(colors.hover_bg_rgba)))
        .cursor_pointer()
        .text_sm()
        .text_color(rgb(colors.fg_rgb))
        .on_click(on_click)
        .child(icons::icon(icon, size));

    if let Some(tip) = tooltip {
        el = el.tooltip(move |_, cx| crate::NosTubeApp::tooltip_view(tip.clone(), cx));
    }

    el.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_button_colors_reflect_active_state() {
        let inactive = icon_button_colors(false);
        let active = icon_button_colors(true);
        assert_eq!(inactive.bg_rgba, 0x00000000);
        assert_eq!(inactive.fg_rgb, TEXT_SECONDARY);
        assert_eq!(active.bg_rgba, accent::tint(0x24));
        assert_eq!(active.fg_rgb, accent::text());
        assert_ne!(active.hover_bg_rgba, inactive.hover_bg_rgba);
    }
}
