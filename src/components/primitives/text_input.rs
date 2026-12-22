//! The app's one text input: its box, text, selection and caret.

use crate::accent;
use crate::text_edit::TextEditBuffer;
use crate::ui_controls::{INPUT_BORDER_HOVER, TEXT_MUTED, TEXT_PRIMARY, TRANSPARENT};
use gpui::{
    Bounds, Div, ElementId, HighlightStyle, SharedString, Stateful, StyledText, canvas, div, fill,
    point, prelude::*, px, rgb, rgba, size,
};

/// Text over several lines, with the caret painted where the text layout puts it: next to
/// the text, an element would sit beside the whole wrapped block.
fn multiline_content(buffer: &TextEditBuffer, placeholder: &str, focused: bool) -> Div {
    let empty = buffer.text.is_empty();
    let selection = buffer.selection_range().filter(|_| focused);
    let text = StyledText::new(if empty {
        SharedString::from(placeholder.to_owned())
    } else {
        SharedString::from(buffer.text.clone())
    })
    .with_highlights(selection.map(|(start, end)| {
        let highlight = HighlightStyle {
            background_color: Some(rgba(accent::tint(0x55)).into()),
            ..HighlightStyle::default()
        };
        (start..end, highlight)
    }));
    let layout = text.layout().clone();
    let index = buffer.render_parts().0.len();
    let caret = canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            if !window.is_window_active() {
                return;
            }
            let Some(at) = layout.position_for_index(index) else {
                return;
            };
            // Spaces at the end of a full line reach beyond the box.
            let x = at.x.min(layout.bounds().right());
            let y = at.y + (layout.line_height() - px(CARET_HEIGHT)) / 2.0;
            let bounds = Bounds::new(point(x, y), size(px(CARET_WIDTH), px(CARET_HEIGHT)));
            window.paint_quad(fill(bounds, rgb(accent::text())));
        },
    )
    .absolute()
    .size_0();
    div()
        .flex_1()
        .min_w_0()
        .text_xs()
        .text_color(rgb(if empty { TEXT_MUTED } else { TEXT_PRIMARY }))
        .child(text)
        .when(focused && selection.is_none() && caret_visible(), |el| {
            el.child(caret)
        })
}

pub const INPUT_BG: u32 = 0x0e0e15;
const INPUT_BORDER: u32 = 0x23232f;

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

const CARET_WIDTH: f32 = 2.0;
const CARET_HEIGHT: f32 = 14.0;

fn caret() -> Div {
    div()
        .flex_shrink_0()
        .w(px(CARET_WIDTH))
        .h(px(CARET_HEIGHT))
        .mx(px(0.5))
        .rounded_xs()
        .bg(if caret_visible() {
            rgb(accent::text())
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
        .overflow_hidden()
        .whitespace_nowrap()
        .text_xs()
        .text_color(rgb(TEXT_PRIMARY));

    if multiline {
        content = multiline_content(buffer, placeholder, focused);
    } else if buffer.text.is_empty() {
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
                    .bg(rgba(accent::tint(0x55)))
                    .rounded_xs()
                    .child(selected.to_owned())
                    .into_any_element()
            })
            .when(!after.is_empty(), |el| el.child(after.to_owned()));
    } else {
        content = content.child(div().min_w_0().truncate().child(buffer.text.clone()));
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
            rgb(accent::fill())
        } else {
            rgb(INPUT_BORDER)
        })
        .when(!focused, |el| {
            el.hover(|s| s.border_color(rgba(INPUT_BORDER_HOVER)))
        })
        .cursor_text()
        .child(content)
}
