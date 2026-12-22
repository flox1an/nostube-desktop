#![allow(dead_code)]

use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, FontWeight, MouseButton, Rgba, SharedString,
    Stateful, Window, div, prelude::*, px, relative, rgb, rgba,
};

use crate::text_edit::TextEditBuffer;

// ============================================================================
// Palette & Theme Constants (macOS / anomalyco-hex inspired dark palette)
// ============================================================================

pub const SIDEBAR_BG: u32 = 0x111118;
pub const SIDEBAR_BG_TRANSLUCENT: u32 = 0x111118cc;
pub const WINDOW_BG: u32 = 0x14141c;
pub const CONTENT_PANEL_BG: u32 = 0x171721;
pub const CARD_BG: u32 = 0x1d1d28;
pub const CARD_BORDER: u32 = 0xffffff14;
pub const DIVIDER: u32 = 0xffffff0f;
pub const CONTROL_TRACK_BG: u32 = 0x111118;
pub const CONTROL_PILL_BG: u32 = 0x2a2a38;
pub const ACCENT: u32 = 0x8b5cf6;
pub const ACCENT_HOVER: u32 = 0x7c3aed;
pub const ACCENT_SOFT: u32 = 0x8b5cf626;
pub const ACCENT_TEXT: u32 = 0xc4b5fd;
pub const TEXT_PRIMARY: u32 = 0xf4f4f8;
pub const TEXT_SECONDARY: u32 = 0x9c9cb0;
pub const TEXT_MUTED: u32 = 0x6c6c82;
pub const DANGER: u32 = 0xef4444;
pub const DANGER_SOFT: u32 = 0xef444422;
pub const DANGER_TEXT: u32 = 0xfca5a5;
pub const SUCCESS: u32 = 0x22c55e;
pub const SECONDARY_BAR: u32 = 0x38bdf8;
pub(crate) const OVERLAY_BACKDROP: u32 = 0x000000b0;
pub(crate) const BADGE_OVERLAY_BG: u32 = 0x000000cc;
pub(crate) const ELEVATED_CARD_BG: u32 = CARD_BG;
pub(crate) const ELEVATED_CARD_BORDER: u32 = CARD_BORDER;

const TRANSPARENT: u32 = 0x00000000;
pub(crate) const HOVER_WASH: u32 = 0xffffff0a;
const TOGGLE_OFF_TRACK: u32 = 0xffffff1a;
const TOGGLE_OFF_TRACK_HOVER: u32 = 0xffffff24;
const TOGGLE_OFF_BORDER: u32 = 0xffffff18;
pub(crate) const ACTIVE_PILL_BORDER: u32 = 0xffffff1c;
const BADGE_BG: u32 = 0xffffff0f;
const BADGE_BG_ACTIVE: u32 = 0x8b5cf633;
const SECONDARY_BTN_HOVER: u32 = 0x343446;
const DANGER_BORDER: u32 = 0xef444438;
const DANGER_SOFT_HOVER: u32 = 0xef444433;
const INPUT_BORDER_HOVER: u32 = 0xffffff24;

/// Sidebar background: translucent on macOS (for vibrancy/blur), solid elsewhere.
pub fn sidebar_bg() -> Rgba {
    #[cfg(target_os = "macos")]
    {
        rgba(SIDEBAR_BG_TRANSLUCENT)
    }
    #[cfg(not(target_os = "macos"))]
    {
        rgb(SIDEBAR_BG)
    }
}

/// Returns the platform-appropriate keyboard shortcut label.
pub fn platform_shortcut(macos: &'static str, other: &'static str) -> &'static str {
    let _ = (macos, other);
    #[cfg(target_os = "macos")]
    {
        macos
    }
    #[cfg(not(target_os = "macos"))]
    {
        other
    }
}

/// Clamps storage bar ratios safely into `[0.0, 1.0]` with `primary + secondary <= 1.0`.
pub fn clamp_storage_ratios(primary_ratio: f32, secondary_ratio: f32) -> (f32, f32) {
    let primary = if primary_ratio.is_finite() {
        primary_ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let remaining = (1.0 - primary).max(0.0);
    let secondary = if secondary_ratio.is_finite() {
        secondary_ratio.clamp(0.0, remaining)
    } else {
        0.0
    };
    (primary, secondary)
}

// ============================================================================
// Layout & Section Primitives
// ============================================================================

/// Consistent pane header with title and optional subtitle.
pub fn pane_header(
    title: impl Into<SharedString>,
    subtitle: Option<impl Into<SharedString>>,
) -> Div {
    let mut container = div().flex().flex_col().gap(px(4.0)).mb_2();
    container = container.child(
        div()
            .text_lg()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(TEXT_PRIMARY))
            .child(title.into()),
    );
    if let Some(sub) = subtitle {
        container = container.child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_SECONDARY))
                .child(sub.into()),
        );
    }
    container
}

/// Grouped setting card with optional muted section heading and hairline dividers between rows.
pub fn setting_section(title: Option<impl Into<SharedString>>, rows: Vec<AnyElement>) -> Div {
    let mut section = div().flex().flex_col();
    if let Some(heading) = title {
        section = section.child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(TEXT_SECONDARY))
                .px_1()
                .mb_1()
                .child(heading.into()),
        );
    }

    let mut card = div()
        .flex()
        .flex_col()
        .w_full()
        .rounded(px(10.0))
        .bg(rgb(CARD_BG))
        .border_1()
        .border_color(rgba(CARD_BORDER))
        .overflow_hidden();

    let row_count = rows.len();
    for (idx, row) in rows.into_iter().enumerate() {
        card = card.child(row);
        if idx + 1 < row_count {
            card = card.child(div().h(px(1.0)).mx_4().bg(rgba(DIVIDER)));
        }
    }

    section.child(card)
}

/// Single setting row with title, optional description, and right-aligned control.
pub fn setting_row(
    title: impl Into<SharedString>,
    description: Option<impl Into<SharedString>>,
    control: impl IntoElement,
) -> AnyElement {
    let mut left = div()
        .flex()
        .flex_1()
        .min_w_0()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(TEXT_PRIMARY))
                .child(title.into()),
        );
    if let Some(desc) = description {
        left = left.child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_SECONDARY))
                .child(desc.into()),
        );
    }

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .px_4()
        .py_3()
        .child(left)
        .child(div().flex_shrink_0().child(control))
        .into_any_element()
}

// ============================================================================
// Controls
// ============================================================================

/// Authentic macOS-style 36×20 pill toggle switch.
pub fn toggle_switch(
    id: impl Into<ElementId>,
    checked: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let knob = div()
        .w(px(16.0))
        .h(px(16.0))
        .flex_shrink_0()
        .rounded_full()
        .bg(rgb(0xffffff))
        .shadow_sm();

    let base = div()
        .id(id)
        .w(px(36.0))
        .h(px(20.0))
        .flex_shrink_0()
        .rounded_full()
        .flex()
        .flex_row()
        .items_center()
        .cursor_pointer()
        .on_click(on_click);

    if checked {
        base.p(px(2.0))
            .justify_end()
            .bg(rgb(ACCENT))
            .hover(|s| s.bg(rgb(ACCENT_HOVER)))
            .child(knob)
            .into_any_element()
    } else {
        base.p(px(1.0))
            .justify_start()
            .bg(rgba(TOGGLE_OFF_TRACK))
            .border_1()
            .border_color(rgba(TOGGLE_OFF_BORDER))
            .hover(|s| s.bg(rgba(TOGGLE_OFF_TRACK_HOVER)))
            .child(knob)
            .into_any_element()
    }
}

/// An individual option inside a [`segmented_control`].
pub struct SegmentItem {
    pub id: ElementId,
    pub label: SharedString,
    pub active: bool,
    pub on_click: Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
}

/// Unified macOS/Hex-style segmented control with a raised active pill.
pub fn segmented_control(items: Vec<SegmentItem>) -> AnyElement {
    let mut track = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(8.0))
        .bg(rgb(CONTROL_TRACK_BG))
        .border_1()
        .border_color(rgba(CARD_BORDER));

    for item in items {
        let mut segment = div()
            .id(item.id)
            .px_3()
            .py(px(5.0))
            .rounded(px(6.0))
            .border_1()
            .text_xs()
            .whitespace_nowrap()
            .cursor_pointer()
            .child(item.label)
            .on_click(item.on_click);

        if item.active {
            segment = segment
                .bg(rgb(CONTROL_PILL_BG))
                .border_color(rgba(ACTIVE_PILL_BORDER))
                .text_color(rgb(TEXT_PRIMARY))
                .font_weight(FontWeight::SEMIBOLD)
                .shadow_xs();
        } else {
            segment = segment
                .border_color(rgba(TRANSPARENT))
                .text_color(rgb(TEXT_SECONDARY))
                .font_weight(FontWeight::MEDIUM)
                .hover(|s| s.bg(rgba(HOVER_WASH)).text_color(rgb(TEXT_PRIMARY)));
        }

        track = track.child(segment);
    }

    track.into_any_element()
}

/// Visual style variants for [`action_button`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonVariant {
    Primary,
    Secondary,
    Destructive,
    Ghost,
}

/// Rounded macOS-style action button.
pub fn action_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    variant: ButtonVariant,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let base = div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .px_3()
        .py(px(6.0))
        .rounded(px(7.0))
        .border_1()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .cursor_pointer()
        .child(label.into())
        .on_click(on_click);

    let styled = match variant {
        ButtonVariant::Primary => base
            .bg(rgb(ACCENT))
            .border_color(rgba(TOGGLE_OFF_BORDER))
            .text_color(rgb(0xffffff))
            .hover(|s| s.bg(rgb(ACCENT_HOVER))),
        ButtonVariant::Secondary => base
            .bg(rgb(CONTROL_PILL_BG))
            .border_color(rgba(CARD_BORDER))
            .text_color(rgb(TEXT_PRIMARY))
            .hover(|s| s.bg(rgb(SECONDARY_BTN_HOVER))),
        ButtonVariant::Destructive => base
            .bg(rgba(DANGER_SOFT))
            .border_color(rgba(DANGER_BORDER))
            .text_color(rgb(DANGER_TEXT))
            .hover(|s| s.bg(rgba(DANGER_SOFT_HOVER))),
        ButtonVariant::Ghost => base
            .bg(rgba(TRANSPARENT))
            .border_color(rgba(TRANSPARENT))
            .text_color(rgb(TEXT_SECONDARY))
            .hover(|s| s.bg(rgba(HOVER_WASH)).text_color(rgb(TEXT_PRIMARY))),
    };

    styled.into_any_element()
}

const INPUT_BG: u32 = 0x0e0e15;
const INPUT_BORDER: u32 = 0x23232f;
const INPUT_SELECTION_BG: u32 = 0x8b5cf655;

/// Half-period of the text caret blink, in milliseconds.
pub const CARET_BLINK_MS: u128 = 265;

/// Whether the blinking caret is in its visible phase right now. Windows with a focused
/// text input re-render whenever this flips (see the poll loops), so the caret animates.
pub fn caret_visible() -> bool {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    (millis / CARET_BLINK_MS).is_multiple_of(2)
}

fn caret() -> Div {
    div()
        .flex_shrink_0()
        .w(px(2.0))
        .h(px(14.0))
        .mx(px(0.5))
        .rounded_xs()
        .bg(if caret_visible() {
            rgb(ACCENT_TEXT)
        } else {
            rgba(TRANSPARENT)
        })
}

/// The app's one text input: dark box with an accent border while focused, blinking caret
/// at the cursor, selection highlight and placeholder. Editing goes through
/// [`TextEditBuffer::handle_key`]. Callers add `.on_click` to focus it and may append
/// trailing children (clear button, badge, ...).
pub fn text_input(
    id: impl Into<ElementId>,
    buffer: &TextEditBuffer,
    placeholder: &str,
    focused: bool,
    multiline: bool,
) -> Stateful<Div> {
    let mut content = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_1()
        .min_w_0()
        .text_xs()
        .text_color(rgb(TEXT_PRIMARY));
    content = if multiline {
        content.flex_wrap()
    } else {
        content.overflow_hidden().whitespace_nowrap()
    };

    if buffer.text.is_empty() {
        content = content.when(focused, |el| el.child(caret())).child(
            div()
                .text_color(rgb(TEXT_MUTED))
                .truncate()
                .child(SharedString::from(placeholder.to_owned())),
        );
    } else if focused {
        let (before, selected, after) = buffer.render_parts();
        content = content
            .when(!before.is_empty(), |el| el.child(before.to_owned()))
            .child(if selected.is_empty() {
                caret().into_any_element()
            } else {
                div()
                    .bg(rgba(INPUT_SELECTION_BG))
                    .rounded_xs()
                    .child(selected.to_owned())
                    .into_any_element()
            })
            .when(!after.is_empty(), |el| el.child(after.to_owned()));
    } else {
        // Single-line inputs cut long text off; multi-line drafts keep wrapping.
        content = content.child(
            div()
                .min_w_0()
                .when(!multiline, |el| el.truncate())
                .child(buffer.text.clone()),
        );
    }

    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap_1()
        .w_full()
        .min_w_0()
        .px_2()
        .py_1p5()
        .rounded_md()
        .bg(rgb(INPUT_BG))
        .border_1()
        .border_color(if focused {
            rgb(ACCENT)
        } else {
            rgb(INPUT_BORDER)
        })
        .when(!focused, |el| {
            el.hover(|s| s.border_color(rgba(INPUT_BORDER_HOVER)))
        })
        .cursor_text()
        .child(content)
}

/// The app's one checkbox: a small rounded square with a check mark when `checked`, an
/// optional label to its right, and an optional badge (e.g. "HD") after the label.
/// Disabled checkboxes are dimmed and ignore clicks.
pub fn checkbox(
    id: impl Into<ElementId>,
    checked: bool,
    disabled: bool,
    label: Option<SharedString>,
    badge: Option<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let box_el = div()
        .flex_shrink_0()
        .size(px(14.0))
        .rounded(px(4.0))
        .border_1()
        .flex()
        .items_center()
        .justify_center()
        .when(checked, |el| {
            el.bg(rgb(ACCENT))
                .border_color(rgb(ACCENT))
                .text_color(rgb(TEXT_PRIMARY))
                .child(crate::icons::icon(crate::icons::Icon::Check, 10.0))
        })
        .when(!checked, |el| {
            el.bg(rgb(INPUT_BG)).border_color(rgba(INPUT_BORDER_HOVER))
        });

    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .flex_shrink_0()
        .text_xs()
        .text_color(rgb(TEXT_PRIMARY))
        .child(box_el)
        .when_some(label, |el, label| el.child(label))
        .when_some(badge, |el, badge| {
            el.child(
                div()
                    .px_1()
                    .rounded_sm()
                    .bg(rgba(BADGE_BG))
                    .text_color(rgb(TEXT_SECONDARY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(badge),
            )
        })
        .when(disabled, |el| el.opacity(0.55))
        .when(!disabled, |el| el.cursor_pointer().on_click(on_click))
        .into_any_element()
}

/// Sidebar navigation row with icon, label, active highlight, and optional count badge.
pub fn sidebar_nav_item(
    id: impl Into<ElementId>,
    icon: &'static str,
    label: impl Into<SharedString>,
    badge: Option<SharedString>,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let mut row = div()
        .id(id)
        .w_full()
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(7.0))
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .on_click(on_click);

    if active {
        row = row
            .bg(rgba(ACCENT_SOFT))
            .text_color(rgb(TEXT_PRIMARY))
            .font_weight(FontWeight::SEMIBOLD);
    } else {
        row = row
            .text_color(rgb(TEXT_SECONDARY))
            .font_weight(FontWeight::MEDIUM)
            .hover(|s| s.bg(rgba(HOVER_WASH)).text_color(rgb(TEXT_PRIMARY)));
    }

    row = row
        .child(
            div()
                .flex_shrink_0()
                .text_xs()
                .text_color(rgb(if active { ACCENT_TEXT } else { TEXT_MUTED }))
                .child(icon),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(13.0))
                .child(label.into()),
        );

    if let Some(badge_text) = badge {
        row = row.child(
            div()
                .flex_shrink_0()
                .text_xs()
                .px(px(6.0))
                .py(px(1.0))
                .rounded_full()
                .bg(rgba(if active { BADGE_BG_ACTIVE } else { BADGE_BG }))
                .text_color(rgb(if active { ACCENT_TEXT } else { TEXT_SECONDARY }))
                .child(badge_text),
        );
    }

    row.into_any_element()
}

/// Apple-Storage-style multi-segment horizontal bar.
pub fn storage_bar(primary_ratio: f32, secondary_ratio: f32) -> AnyElement {
    let (primary, secondary) = clamp_storage_ratios(primary_ratio, secondary_ratio);
    let mut bar = div()
        .flex()
        .flex_row()
        .w_full()
        .h(px(8.0))
        .rounded_full()
        .bg(rgb(CONTROL_TRACK_BG))
        .border_1()
        .border_color(rgba(CARD_BORDER))
        .overflow_hidden();

    if primary > 0.0 {
        bar = bar.child(div().h_full().w(relative(primary)).bg(rgb(ACCENT)));
    }
    if secondary > 0.0 {
        bar = bar.child(div().h_full().w(relative(secondary)).bg(rgb(SECONDARY_BAR)));
    }

    bar.into_any_element()
}

// ============================================================================
// Shared Overlay, Disclosure & Badge Primitives
// ============================================================================

/// Semi-transparent full-screen backdrop with a centered bordered elevated card.
///
/// Both the backdrop and the card occlude hit-testing and stop left-mouse-down
/// propagation so clicks inside or over the overlay do not leak to content below.
#[allow(dead_code)]
pub(crate) fn overlay_card(
    backdrop_id: impl Into<SharedString>,
    width: f32,
    body: impl IntoElement,
) -> AnyElement {
    let backdrop_id: SharedString = backdrop_id.into();
    div()
        .id(backdrop_id)
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(OVERLAY_BACKDROP))
        .p_6()
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            div()
                .flex()
                .flex_col()
                .w(px(width))
                .p_5()
                .rounded_2xl()
                .bg(rgb(ELEVATED_CARD_BG))
                .border_1()
                .border_color(rgba(ELEVATED_CARD_BORDER))
                .shadow_lg()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(body),
        )
        .into_any_element()
}

/// Reusable collapsible chevron row using Lucide `ChevronDown` / `ChevronRight` icons.
#[allow(dead_code)]
pub(crate) fn disclosure_row(
    id: impl Into<SharedString>,
    expanded: bool,
    label: impl Into<SharedString>,
    on_toggle: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let id: SharedString = id.into();
    let chevron = if expanded {
        crate::icons::Icon::ChevronDown
    } else {
        crate::icons::Icon::ChevronRight
    };

    div()
        .id(id)
        .w_full()
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(7.0))
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(TEXT_SECONDARY))
        .hover(|s| s.bg(rgba(HOVER_WASH)).text_color(rgb(TEXT_PRIMARY)))
        .on_click(move |_, window, cx| on_toggle(window, cx))
        .child(
            div()
                .flex_shrink_0()
                .text_color(rgb(TEXT_MUTED))
                .child(crate::icons::icon(chevron, 12.0)),
        )
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
        .into_any_element()
}

/// Compact bottom-right translucent black duration pill for video thumbnails.
#[allow(dead_code)]
pub(crate) fn duration_badge(text: impl Into<SharedString>) -> AnyElement {
    div()
        .absolute()
        .bottom(px(8.0))
        .right(px(8.0))
        .px_2()
        .py_1()
        .rounded_md()
        .bg(rgba(BADGE_OVERLAY_BG))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(0xffffff))
        .child(text.into())
        .into_any_element()
}

/// Compact status pill with a colored indicator dot and label text.
#[allow(dead_code)]
pub(crate) fn status_pill(
    label: impl Into<SharedString>,
    dot_color: u32,
    text_color: u32,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px_2()
        .py(px(3.0))
        .rounded_full()
        .bg(rgba(BADGE_BG))
        .border_1()
        .border_color(rgba(CARD_BORDER))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(text_color))
        .whitespace_nowrap()
        .child(
            div()
                .size(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(rgb(dot_color)),
        )
        .child(label.into())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{clamp_storage_ratios, platform_shortcut};

    #[test]
    fn clamp_storage_ratios_keeps_valid_values() {
        let (p, s) = clamp_storage_ratios(0.35, 0.25);
        assert!((p - 0.35).abs() < f32::EPSILON);
        assert!((s - 0.25).abs() < f32::EPSILON);
    }

    #[test]
    fn clamp_storage_ratios_caps_sum_to_one() {
        let (p, s) = clamp_storage_ratios(0.7, 0.6);
        assert!((p - 0.7).abs() < f32::EPSILON);
        assert!((s - 0.3).abs() < 1e-6);
        assert!(p + s <= 1.0 + 1e-6);
    }

    #[test]
    fn clamp_storage_ratios_handles_overflow_negative_and_non_finite() {
        assert_eq!(clamp_storage_ratios(1.5, 0.4), (1.0, 0.0));
        assert_eq!(clamp_storage_ratios(-0.2, 0.5), (0.0, 0.5));
        assert_eq!(clamp_storage_ratios(0.4, -0.3), (0.4, 0.0));
        assert_eq!(clamp_storage_ratios(f32::NAN, f32::INFINITY), (0.0, 0.0));
        assert_eq!(clamp_storage_ratios(f32::NEG_INFINITY, 0.2), (0.0, 0.2));
    }

    #[test]
    fn platform_shortcut_selects_expected_variant() {
        let picked = platform_shortcut("Cmd+,", "Ctrl+,");
        if cfg!(target_os = "macos") {
            assert_eq!(picked, "Cmd+,");
        } else {
            assert_eq!(picked, "Ctrl+,");
        }
    }
}
