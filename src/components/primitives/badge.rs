use gpui::{
    AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, px, rgb, rgba,
};

use crate::{ACCENT_VIOLET_TEXT, TEXT_SECONDARY, icons};

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BadgeTone {
    Neutral,
    Accent,
    Amber,
    Live,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BadgeColors {
    pub(crate) bg_rgba: u32,
    pub(crate) fg_rgb: u32,
}

pub(crate) fn badge_colors(tone: BadgeTone) -> BadgeColors {
    match tone {
        BadgeTone::Neutral => BadgeColors {
            bg_rgba: 0xffffff14,
            fg_rgb: TEXT_SECONDARY,
        },
        BadgeTone::Accent => BadgeColors {
            bg_rgba: 0x8b5cf624,
            fg_rgb: ACCENT_VIOLET_TEXT,
        },
        BadgeTone::Amber => BadgeColors {
            bg_rgba: 0xf59e0b2e,
            fg_rgb: 0xfbbf24,
        },
        BadgeTone::Live => BadgeColors {
            bg_rgba: 0xef444444,
            fg_rgb: 0xfca5a5,
        },
    }
}

/// Compact pill badge with optional leading icon.
pub(crate) fn badge(
    tone: BadgeTone,
    label: impl Into<SharedString>,
    leading_icon: Option<icons::Icon>,
) -> AnyElement {
    let colors = badge_colors(tone);
    let mut el = div()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap_1()
        .px_1p5()
        .py_0p5()
        .rounded_full()
        .bg(rgba(colors.bg_rgba))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(colors.fg_rgb))
        .whitespace_nowrap();

    if let Some(icon) = leading_icon {
        el = el.child(icons::icon(icon, 11.0));
    }

    el.child(label.into()).into_any_element()
}

/// Non-wrapping compact badge with square-ish corners for media labels (e.g. `LIVE`).
pub(crate) fn tag_badge(tone: BadgeTone, label: impl Into<SharedString>) -> AnyElement {
    let colors = badge_colors(tone);
    div()
        .flex_shrink_0()
        .px(px(6.0))
        .py(px(2.0))
        .rounded_sm()
        .bg(rgba(colors.bg_rgba))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(colors.fg_rgb))
        .whitespace_nowrap()
        .child(label.into())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badge_colors_are_distinct_per_tone() {
        let neutral = badge_colors(BadgeTone::Neutral);
        let accent = badge_colors(BadgeTone::Accent);
        let amber = badge_colors(BadgeTone::Amber);
        let live = badge_colors(BadgeTone::Live);
        assert_ne!(neutral.bg_rgba, accent.bg_rgba);
        assert_ne!(accent.bg_rgba, amber.bg_rgba);
        assert_ne!(amber.bg_rgba, live.bg_rgba);
        assert_eq!(amber.fg_rgb, 0xfbbf24);
        assert_eq!(live.fg_rgb, 0xfca5a5);
    }
}
