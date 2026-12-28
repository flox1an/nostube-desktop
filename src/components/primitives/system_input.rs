//! Connects the focused text input of a window to the system's text input, which delivers
//! typed characters, dictation, the emoji dialog and input methods.

use std::cell::Cell;
use std::ops::Range;

use gpui::{
    App, Bounds, Context, DispatchPhase, Entity, FocusHandle, InputHandler, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, UTF16Selection,
    Window, canvas, prelude::*,
};

use super::text_input::{clear_last_text_hit, last_caret, last_text_hit};
use crate::text_edit::{PointerSelection, TextEditBuffer, TextInputOptions};

thread_local! {
    static POINTER_DRAG: Cell<Option<PointerSelection>> = const { Cell::new(None) };
}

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
        move |_, _, window, cx| {
            if window.is_window_active() {
                clear_last_text_hit();
            }
            window.handle_input(&focus, Connection(view.clone()), cx);
            let down_view = view.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture
                    || event.button != MouseButton::Left
                    || !window.is_window_active()
                {
                    return;
                }
                let Some(hit) = last_text_hit() else {
                    return;
                };
                if !hit.content_bounds.contains(&event.position) {
                    return;
                }
                let index = hit.index_for_point(event.position);
                let shift = event.modifiers.shift;
                let drag = down_view.update(cx, |v, cx| {
                    let result = v.with_text_input(|buffer, opts| {
                        buffer.begin_pointer_selection(
                            index,
                            event.click_count,
                            shift,
                            opts.multiline,
                        )
                    });
                    if result.is_some() {
                        cx.notify();
                    }
                    result
                });
                if let Some(drag) = drag {
                    POINTER_DRAG.set(Some(drag));
                    cx.stop_propagation();
                }
            });
            let move_view = view.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || !window.is_window_active() {
                    return;
                }
                let Some(drag) = POINTER_DRAG.get() else {
                    return;
                };
                if event.pressed_button != Some(MouseButton::Left) {
                    POINTER_DRAG.set(None);
                    return;
                }
                let Some(hit) = last_text_hit() else {
                    return;
                };
                let index = hit.index_for_point(event.position);
                move_view.update(cx, |v, cx| {
                    if v.with_text_input(|buffer, _| {
                        buffer.update_pointer_selection(index, drag);
                    })
                    .is_some()
                    {
                        cx.notify();
                    }
                });
                cx.stop_propagation();
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, _| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    POINTER_DRAG.set(None);
                }
            });
        },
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
