//! Connects the focused text input of a window to the system's text input, which delivers
//! typed characters, dictation, the emoji dialog and input methods.

use std::ops::Range;

use gpui::{
    App, Bounds, Context, Entity, FocusHandle, InputHandler, IntoElement, Pixels, Point,
    UTF16Selection, Window, canvas, prelude::*,
};

use super::text_input::last_caret;
use crate::text_edit::{TextEditBuffer, TextInputOptions};

/// A view with text inputs, of which at most one has the caret.
pub(crate) trait TextInputHost: Sized + 'static {
    /// Runs `edit` on the input that has the caret; `None` without one.
    fn with_text_input<R>(
        &mut self,
        edit: impl FnOnce(&mut TextEditBuffer, TextInputOptions) -> R,
    ) -> Option<R>;

    /// The system changed the text of that input.
    fn text_input_changed(&mut self, cx: &mut Context<Self>);
}

/// Put this into the window's root while one of its text inputs has the caret.
pub(crate) fn system_text_input<V: TextInputHost>(
    view: Entity<V>,
    focus: FocusHandle,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, cx| window.handle_input(&focus, Connection(view), cx),
    )
    .absolute()
    .size_0()
}

struct Connection<V>(Entity<V>);

impl<V: TextInputHost> Connection<V> {
    fn read<R>(&self, cx: &mut App, read: impl FnOnce(&TextEditBuffer) -> R) -> Option<R> {
        self.0
            .update(cx, |view, _| view.with_text_input(|buffer, _| read(buffer)))
    }

    fn edit(&self, cx: &mut App, edit: impl FnOnce(&mut TextEditBuffer, TextInputOptions)) {
        self.0.update(cx, |view, cx| {
            if view.with_text_input(edit).is_some() {
                view.text_input_changed(cx);
            }
        });
    }
}

impl<V: TextInputHost> InputHandler for Connection<V> {
    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<UTF16Selection> {
        let (range, reversed) = self.read(cx, |buffer| buffer.selection_utf16())?;
        Some(UTF16Selection { range, reversed })
    }

    fn marked_text_range(&mut self, _: &mut Window, cx: &mut App) -> Option<Range<usize>> {
        self.read(cx, |buffer| buffer.marked_utf16())?
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<String> {
        let (text, used) = self.read(cx, |buffer| buffer.text_in_utf16(range))?;
        *adjusted = Some(used);
        Some(text)
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut App,
    ) {
        self.edit(cx, |buffer, options| {
            buffer.commit_text(range, text, options)
        });
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut App,
    ) {
        self.edit(cx, |buffer, options| {
            buffer.compose_text(range, text, selected, options);
        });
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut App) {
        self.edit(cx, |buffer, _| buffer.end_composition());
    }

    /// Where the system puts its windows, such as the emoji dialog.
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<Bounds<Pixels>> {
        Some(last_caret())
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<usize> {
        None
    }

    fn accepts_text_input(&mut self, _: &mut Window, cx: &mut App) -> bool {
        self.read(cx, |_| ()).is_some()
    }
}
