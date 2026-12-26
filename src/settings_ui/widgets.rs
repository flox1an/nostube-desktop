//! Shared UI building blocks for the settings panes.
//!
//! Keeps URL lists, service URL inputs, section headers, path rows, and legend stats visually
//! and behaviorally identical across every settings tab.

use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, FontWeight, SharedString, Window, div, prelude::*,
    px, rgb, rgba,
};

use crate::i18n::{Language, tr};
use crate::text_edit::TextEditBuffer;
use crate::ui_controls::{
    ButtonVariant, DANGER_TEXT, HOVER_WASH, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
    action_button, text_input, toggle_switch,
};

/// Consistent title + explanatory subtitle for a sub-section inside a settings pane.
pub(super) fn subsection_header(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(TEXT_PRIMARY))
                .child(title.into()),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_SECONDARY))
                .child(description.into()),
        )
}

/// Small icon-only remove button used on every editable list row (relays, Blossom, NIP-65).
pub(super) fn remove_icon_button(
    id: impl Into<ElementId>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .px_2()
        .py(px(6.0))
        .rounded(px(7.0))
        .text_color(rgb(TEXT_SECONDARY))
        .hover(|s| s.bg(rgba(HOVER_WASH)).text_color(rgb(TEXT_PRIMARY)))
        .cursor_pointer()
        .child(crate::icons::icon(crate::icons::Icon::X, 12.0))
        .on_click(on_click)
        .into_any_element()
}

/// Editable list row with status dot, truncated URL, enable toggle, and remove button.
pub(super) fn toggle_server_row(
    toggle_id: impl Into<ElementId>,
    remove_id: impl Into<ElementId>,
    url: String,
    enabled: bool,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_remove: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap_3()
        .px_4()
        .py(px(10.0))
        .child(
            div()
                .w(px(7.0))
                .h(px(7.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(rgb(if enabled { SUCCESS } else { TEXT_MUTED })),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(if enabled { TEXT_PRIMARY } else { TEXT_MUTED }))
                .child(url),
        )
        .child(toggle_switch(toggle_id, enabled, on_toggle))
        .child(remove_icon_button(remove_id, on_remove))
        .into_any_element()
}

/// Input bar with `[ text_input | Paste | + Add ]` and an optional inline validation error.
pub(super) struct UrlAddBarConfig<'a> {
    pub lang: Language,
    pub input_id: &'static str,
    pub paste_id: &'static str,
    pub add_id: &'static str,
    pub buffer: &'a TextEditBuffer,
    pub placeholder: &'a str,
    pub focused: bool,
    pub error: Option<String>,
}

pub(super) fn url_add_bar(
    cfg: UrlAddBarConfig<'_>,
    on_focus: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_paste: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_add: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .px_4()
        .py_3()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div().flex_1().min_w_0().child(
                        text_input(
                            cfg.input_id,
                            cfg.buffer,
                            cfg.placeholder,
                            cfg.focused,
                            false,
                        )
                        .on_click(on_focus),
                    ),
                )
                .child(action_button(
                    cfg.paste_id,
                    tr(cfg.lang, "common.paste"),
                    ButtonVariant::Secondary,
                    on_paste,
                ))
                .child(action_button(
                    cfg.add_id,
                    tr(cfg.lang, "settings.add"),
                    ButtonVariant::Primary,
                    on_add,
                )),
        )
        .when_some(cfg.error, |el, err| {
            el.child(div().text_xs().text_color(rgb(DANGER_TEXT)).child(err))
        })
        .into_any_element()
}

/// Labelled single-URL field with a Save button and inline validation error.
pub(super) struct ServiceUrlRowConfig<'a> {
    pub lang: Language,
    pub input_id: &'static str,
    pub save_id: &'static str,
    pub title: &'a str,
    pub description: &'a str,
    pub buffer: &'a TextEditBuffer,
    pub placeholder: &'a str,
    pub focused: bool,
    pub error: Option<String>,
}

pub(super) fn service_url_row(
    cfg: ServiceUrlRowConfig<'_>,
    on_focus: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_save: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .px_4()
        .py_3()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(cfg.title.to_string()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child(cfg.description.to_string()),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div().flex_1().min_w_0().child(
                        text_input(
                            cfg.input_id,
                            cfg.buffer,
                            cfg.placeholder,
                            cfg.focused,
                            false,
                        )
                        .on_click(on_focus),
                    ),
                )
                .child(action_button(
                    cfg.save_id,
                    tr(cfg.lang, "settings.general.save_url"),
                    ButtonVariant::Secondary,
                    on_save,
                )),
        )
        .when_some(cfg.error, |el, err| {
            el.child(div().text_xs().text_color(rgb(DANGER_TEXT)).child(err))
        })
        .into_any_element()
}

/// Colored-dot legend row with label, right-aligned value, and optional muted detail line.
pub(super) fn stat_legend_row(
    dot_color: u32,
    label: impl Into<SharedString>,
    value: impl Into<SharedString>,
    detail: Option<String>,
) -> AnyElement {
    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(8.0))
                        .h(px(8.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(rgb(dot_color)),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(label.into()),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_PRIMARY))
                .child(value.into()),
        );

    match detail {
        Some(path) => div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(header)
            .child(
                div()
                    .pl_4()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(path),
            )
            .into_any_element(),
        None => header.into_any_element(),
    }
}

/// Read-only filesystem path row inside a settings card.
pub(super) fn path_info_row(label: impl Into<SharedString>, path: String) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .px_4()
        .py_3()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(TEXT_SECONDARY))
                .child(label.into()),
        )
        .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(path))
        .into_any_element()
}

/// Collapsible chevron row styled to sit inside a [`crate::ui_controls::setting_section`] card.
pub(super) fn card_disclosure_row(
    id: impl Into<ElementId>,
    expanded: bool,
    label: impl Into<SharedString>,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let chevron = if expanded {
        crate::icons::Icon::ChevronDown
    } else {
        crate::icons::Icon::ChevronRight
    };
    div()
        .id(id)
        .px_4()
        .py_3()
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .hover(|s| s.bg(rgba(HOVER_WASH)))
        .text_size(px(13.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(TEXT_PRIMARY))
        .on_click(on_toggle)
        .child(
            div()
                .flex()
                .items_center()
                .text_color(rgb(TEXT_MUTED))
                .child(crate::icons::icon(chevron, 12.0)),
        )
        .child(label.into())
        .into_any_element()
}
