//! Mouse-driven cursor placement and selection (click, shift-click, drag, double/triple click).

use super::TextEditBuffer;

/// Granularity of a mouse selection drag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionMode {
    Char,
    Word,
    Line,
}

/// Active mouse selection state remembered between press and drag moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointerSelection {
    pub mode: SelectionMode,
    /// Anchor range at the moment the mouse button was pressed.
    pub origin: (usize, usize),
    pub multiline: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CharClass {
    Word,
    Whitespace,
    Punctuation,
}

fn char_class(ch: char) -> CharClass {
    if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else if ch.is_whitespace() {
        CharClass::Whitespace
    } else {
        CharClass::Punctuation
    }
}

impl TextEditBuffer {
    /// Byte range `(start, end)` of the word (or contiguous whitespace/punctuation run)
    /// containing `index`. At the end of the text, inspects the character before the end.
    pub fn word_range_at(&self, index: usize) -> (usize, usize) {
        if self.text.is_empty() {
            return (0, 0);
        }
        let idx = self.clamp_boundary(index);
        let pivot = if idx >= self.text.len() {
            self.prev_char_boundary(idx)
        } else {
            idx
        };
        let Some(ch) = self.text[pivot..].chars().next() else {
            return (idx, idx);
        };
        let class = char_class(ch);

        let mut start = pivot;
        while start > 0 {
            let prev = self.prev_char_boundary(start);
            if self.text[prev..start]
                .chars()
                .next()
                .is_some_and(|c| char_class(c) == class)
            {
                start = prev;
            } else {
                break;
            }
        }

        let mut end = self.next_char_boundary(pivot);
        while end < self.text.len() {
            let next = self.next_char_boundary(end);
            if self.text[end..next]
                .chars()
                .next()
                .is_some_and(|c| char_class(c) == class)
            {
                end = next;
            } else {
                break;
            }
        }

        (start, end)
    }

    /// Byte range `(start, end)` of the line containing `index`, excluding `\n`.
    pub fn line_range_at(&self, index: usize) -> (usize, usize) {
        let idx = self.clamp_boundary(index);
        let start = self.text[..idx].rfind('\n').map(|pos| pos + 1).unwrap_or(0);
        let end = self.text[idx..]
            .find('\n')
            .map(|pos| idx + pos)
            .unwrap_or(self.text.len());
        (start, end)
    }

    /// Handles a mouse-down inside the text at byte offset `index`.
    ///
    /// - Single click: moves the caret (or extends selection when `shift` is held).
    /// - Double click: selects the word under `index`.
    /// - Triple click: selects the line (multi-line) or the whole text (single-line).
    pub fn begin_pointer_selection(
        &mut self,
        index: usize,
        click_count: usize,
        shift: bool,
        multiline: bool,
    ) -> PointerSelection {
        self.marked = None;
        let idx = self.clamp_boundary(index);
        if click_count >= 3 {
            let origin = if multiline {
                self.line_range_at(idx)
            } else {
                (0, self.text.len())
            };
            self.anchor = (origin.0 != origin.1).then_some(origin.0);
            self.cursor = origin.1;
            PointerSelection {
                mode: SelectionMode::Line,
                origin,
                multiline,
            }
        } else if click_count == 2 {
            let origin = self.word_range_at(idx);
            self.anchor = (origin.0 != origin.1).then_some(origin.0);
            self.cursor = origin.1;
            PointerSelection {
                mode: SelectionMode::Word,
                origin,
                multiline,
            }
        } else if shift {
            let anchor = self.anchor.unwrap_or(self.cursor);
            self.anchor = (anchor != idx).then_some(anchor);
            self.cursor = idx;
            PointerSelection {
                mode: SelectionMode::Char,
                origin: (anchor, anchor),
                multiline,
            }
        } else {
            self.anchor = None;
            self.cursor = idx;
            PointerSelection {
                mode: SelectionMode::Char,
                origin: (idx, idx),
                multiline,
            }
        }
    }

    /// Extends an active mouse drag selection to byte offset `index`.
    pub fn update_pointer_selection(&mut self, index: usize, selection: PointerSelection) {
        let idx = self.clamp_boundary(index);
        match selection.mode {
            SelectionMode::Char => {
                let anchor = selection.origin.0;
                self.anchor = (anchor != idx).then_some(anchor);
                self.cursor = idx;
            }
            SelectionMode::Word => {
                let current = self.word_range_at(idx);
                self.extend_from_origin(selection.origin, current);
            }
            SelectionMode::Line => {
                let current = if selection.multiline {
                    self.line_range_at(idx)
                } else {
                    (0, self.text.len())
                };
                self.extend_from_origin(selection.origin, current);
            }
        }
    }

    fn extend_from_origin(&mut self, origin: (usize, usize), current: (usize, usize)) {
        let (anchor, cursor) = if current.0 < origin.0 {
            (origin.1, current.0)
        } else if current.1 > origin.1 {
            (origin.0, current.1)
        } else {
            origin
        };
        self.anchor = (anchor != cursor).then_some(anchor);
        self.cursor = cursor;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_range_selects_words_punctuation_whitespace_and_utf8() {
        let mut buf = TextEditBuffer::new();
        buf.set_text("hallo, wörld!  🚀");

        assert_eq!(buf.word_range_at(0), (0, 5));
        assert_eq!(&buf.text[0..5], "hallo");

        // Punctuation run
        assert_eq!(buf.word_range_at(5), (5, 6));
        assert_eq!(&buf.text[5..6], ",");

        // Whitespace
        assert_eq!(buf.word_range_at(6), (6, 7));

        // UTF-8 word
        let w = buf.text.find("wörld").unwrap();
        assert_eq!(buf.word_range_at(w + 2), (w, w + "wörld".len()));

        // At end of text selects last token
        let end = buf.text.len();
        let rocket = buf.text.find('🚀').unwrap();
        assert_eq!(buf.word_range_at(end), (rocket, end));
    }

    #[test]
    fn word_range_handles_empty_and_mid_codepoint_index() {
        let mut buf = TextEditBuffer::new();
        assert_eq!(buf.word_range_at(0), (0, 0));

        buf.set_text("äöü test");
        assert_eq!(buf.word_range_at(1), (0, "äöü".len()));
    }

    #[test]
    fn single_click_and_drag_selects_forward_and_backward() {
        let mut buf = TextEditBuffer::new();
        buf.set_text("abcdef");

        let drag = buf.begin_pointer_selection(2, 1, false, false);
        assert_eq!(buf.selection_range(), None);
        assert_eq!(buf.cursor, 2);

        buf.update_pointer_selection(5, drag);
        assert_eq!(buf.render_parts(), ("ab", "cde", "f"));

        buf.update_pointer_selection(1, drag);
        assert_eq!(buf.render_parts(), ("a", "b", "cdef"));
        assert_eq!(buf.cursor, 1);
    }

    #[test]
    fn shift_click_extends_existing_selection() {
        let mut buf = TextEditBuffer::new();
        buf.set_text("hello world");

        buf.begin_pointer_selection(2, 1, false, false);
        buf.begin_pointer_selection(7, 1, true, false);
        assert_eq!(buf.render_parts(), ("he", "llo w", "orld"));

        // Shift-click before anchor reverses selection
        buf.begin_pointer_selection(0, 1, true, false);
        assert_eq!(buf.render_parts(), ("", "he", "llo world"));
    }

    #[test]
    fn double_click_and_drag_extends_by_word() {
        let mut buf = TextEditBuffer::new();
        buf.set_text("one two three");

        let drag = buf.begin_pointer_selection(5, 2, false, false);
        assert_eq!(buf.render_parts(), ("one ", "two", " three"));

        // Drag forward into "three"
        buf.update_pointer_selection(10, drag);
        assert_eq!(buf.render_parts(), ("one ", "two three", ""));

        // Drag backward into "one"
        buf.update_pointer_selection(1, drag);
        assert_eq!(buf.render_parts(), ("", "one two", " three"));
    }

    #[test]
    fn triple_click_selects_all_single_line_and_line_multiline() {
        let mut buf = TextEditBuffer::new();
        buf.set_text("first line\nsecond line\nthird");

        // Single-line mode selects whole text
        buf.begin_pointer_selection(14, 3, false, false);
        assert_eq!(
            buf.render_parts(),
            ("", "first line\nsecond line\nthird", "")
        );

        // Multi-line mode selects only the clicked line
        let drag = buf.begin_pointer_selection(14, 3, false, true);
        assert_eq!(
            buf.render_parts(),
            ("first line\n", "second line", "\nthird")
        );

        // Drag down to third line extends by whole line
        buf.update_pointer_selection(25, drag);
        assert_eq!(
            buf.render_parts(),
            ("first line\n", "second line\nthird", "")
        );

        // Drag up to first line extends backward by whole line
        buf.update_pointer_selection(2, drag);
        assert_eq!(
            buf.render_parts(),
            ("", "first line\nsecond line", "\nthird")
        );
    }
}
