//! The app's one text input: its box, text, selection and caret.

use std::cell::Cell;
use std::ops::Range;

use crate::accent;
use crate::text_edit::{TextEditBuffer, TextInputOptions, TextKey, TextKeyOutcome};
use crate::ui_controls::{INPUT_BORDER_HOVER, TEXT_MUTED, TEXT_PRIMARY, TRANSPARENT};
use gpui::{
    App, Bounds, ClipboardItem, Div, ElementId, HighlightStyle, KeyDownEvent, Pixels, Point,
    SharedString, Size, Stateful, StyledText, UnderlineStyle, canvas, div, fill, point, prelude::*,
    px, rgb, rgba, size,
};

thread_local! {
    static LAST_CARET: Cell<Bounds<Pixels>> = const {
        Cell::new(Bounds {
            origin: Point { x: px(0.0), y: px(0.0) },
            size: Size { width: px(0.0), height: px(0.0) },
        })
    };
}

/// Where the active window painted its caret last.
pub(super) fn last_caret() -> Bounds<Pixels> {
    LAST_CARET.get()
}

/// The highlight for text that the system is still composing.
fn composed(range: Range<usize>) -> (Range<usize>, HighlightStyle) {
    let underline = UnderlineStyle {
        thickness: px(1.0),
        ..UnderlineStyle::default()
    };
    let style = HighlightStyle {
        underline: Some(underline),
        ..HighlightStyle::default()
    };
    (range, style)
}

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
    .with_highlights(match buffer.marked.clone() {
        Some(marked) => Some(composed(marked)),
        None => selection.map(|(start, end)| {
            let highlight = HighlightStyle {
                background_color: Some(rgba(accent::tint(0x55)).into()),
                ..HighlightStyle::default()
            };
            (start..end, highlight)
        }),
    });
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
            LAST_CARET.set(bounds);
            if caret_visible() {
                window.paint_quad(fill(bounds, rgb(accent::text())));
            }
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
        .when(focused && selection.is_none(), |el| el.child(caret))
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
        .child(
            canvas(
                |_, _, _| {},
                |bounds, _, window, _| {
                    if window.is_window_active() {
                        LAST_CARET.set(bounds);
                    }
                },
            )
            .size_full(),
        )
}

/// Applies a key press to the focused input, including copy, cut and paste.
pub fn apply_key(
    buffer: &mut TextEditBuffer,
    event: &KeyDownEvent,
    options: TextInputOptions,
    cx: &mut App,
) -> TextKeyOutcome {
    let key = event.keystroke.key.as_str();
    let mods = &event.keystroke.modifiers;
    // Ctrl+Alt is AltGr on Windows and types characters.
    let cmd = mods.platform || (mods.control && !mods.alt);
    let clipboard = (cmd && key == "v")
        .then(|| cx.read_from_clipboard().and_then(|item| item.text()))
        .flatten();
    let text_key = TextKey {
        key,
        key_char: event.keystroke.key_char.as_deref(),
        cmd,
        shift: mods.shift,
        alt: mods.alt,
        clipboard: clipboard.as_deref(),
    };
    if let Some(copied) = buffer.copy_or_cut(&text_key) {
        cx.write_to_clipboard(ClipboardItem::new_string(copied));
        cx.stop_propagation();
        return TextKeyOutcome::Edited;
    }
    let outcome = buffer.handle_key(&text_key, options);
    // What is handled here must not reach the system's text input as well.
    if !matches!(outcome, TextKeyOutcome::Typed | TextKeyOutcome::Ignored) {
        cx.stop_propagation();
    }
    outcome
}

/// One stretch of a single-line text. Too long, it hides its far end (`show_end`: its
/// start), so that the caret beside it stays in view.
fn stretch(text: StyledText, show_end: bool, shrink: f32) -> Div {
    let mut stretch = div()
        .flex()
        .min_w_0()
        .overflow_hidden()
        .when(show_end, |el| el.justify_end())
        .child(div().flex_shrink_0().child(text));
    stretch.style().flex_shrink = Some(shrink);
    stretch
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
        let part = |offset: usize, text: &str| {
            let within = |index: usize| index.saturating_sub(offset).min(text.len());
            let marked = buffer.marked.as_ref();
            let marked = marked.map(|marked| within(marked.start)..within(marked.end));
            StyledText::new(text.to_owned())
                .with_highlights(marked.filter(|marked| !marked.is_empty()).map(composed))
        };
        // The end of the selection that moves.
        let caret_at_start = buffer
            .selection_range()
            .is_some_and(|(start, _)| start == buffer.cursor);
        content = content
            .when(!before.is_empty(), |el| {
                // The text behind the caret gives way first.
                el.child(stretch(
                    part(0, before),
                    true,
                    if caret_at_start { 1000.0 } else { 1.0 },
                ))
            })
            .child(if selected.is_empty() {
                caret().into_any_element()
            } else {
                stretch(part(before.len(), selected), !caret_at_start, 1.0)
                    .bg(rgba(accent::tint(0x55)))
                    .rounded_xs()
                    .into_any_element()
            })
            .when(!after.is_empty(), |el| {
                el.child(stretch(
                    part(buffer.text.len() - after.len(), after),
                    false,
                    1000.0,
                ))
            });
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
