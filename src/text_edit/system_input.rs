//! Edits that come from the system's text input: typed characters, dictation, the emoji
//! dialog, dead keys and input methods. The system counts in UTF-16 units.

use std::ops::Range;

use super::{TextEditBuffer, TextInputOptions};

impl TextEditBuffer {
    fn byte_index(&self, utf16: usize) -> usize {
        let mut units = 0;
        for (index, ch) in self.text.char_indices() {
            if units >= utf16 {
                return index;
            }
            units += ch.len_utf16();
        }
        self.text.len()
    }

    fn utf16_range(&self, range: Range<usize>) -> Range<usize> {
        let units = |index: usize| {
            self.text[..self.clamp_boundary(index)]
                .encode_utf16()
                .count()
        };
        units(range.start)..units(range.end)
    }

    /// The selection or caret, and whether the caret is at its start.
    pub fn selection_utf16(&self) -> (Range<usize>, bool) {
        let cursor = self.clamp_boundary(self.cursor);
        let (start, end) = self.selection_range().unwrap_or((cursor, cursor));
        (self.utf16_range(start..end), start < end && cursor == start)
    }

    /// Text that is still being composed, such as `´` before its letter.
    pub fn marked_utf16(&self) -> Option<Range<usize>> {
        self.marked.clone().map(|range| self.utf16_range(range))
    }

    /// The text of a range, and the range that was really used.
    pub fn text_in_utf16(&self, range: Range<usize>) -> (String, Range<usize>) {
        let start = self.byte_index(range.start);
        let end = self.byte_index(range.end).max(start);
        (
            self.text[start..end].to_string(),
            self.utf16_range(start..end),
        )
    }

    /// Replaces `range`, else the composed text, else the selection.
    pub fn commit_text(&mut self, range: Option<Range<usize>>, text: &str, opts: TextInputOptions) {
        self.replace(range, text, opts);
    }

    /// Like [`Self::commit_text`], but the text stays open for changes. `selected` is a range
    /// within `text`.
    pub fn compose_text(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        opts: TextInputOptions,
    ) {
        let inserted = self.replace(range, text, opts);
        if inserted.is_empty() {
            return;
        }
        if let Some(selected) = selected {
            let base = self.utf16_range(0..inserted.start).end;
            let at = |offset| self.byte_index(base + offset).min(inserted.end);
            let (start, end) = (at(selected.start), at(selected.end));
            self.anchor = (start != end).then_some(start);
            self.cursor = end;
        }
        self.marked = Some(inserted);
    }

    pub fn end_composition(&mut self) {
        self.marked = None;
    }

    /// Returns where the new text is.
    fn replace(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        opts: TextInputOptions,
    ) -> Range<usize> {
        let composed = self.marked.take();
        // One undo step for the whole composition: the one its start added.
        let undo = composed.is_some().then(|| self.undo_stack.clone());
        let range = range
            .map(|range| self.byte_index(range.start)..self.byte_index(range.end))
            .or(composed);
        if let Some(range) = range {
            self.anchor = Some(range.start);
            self.cursor = range.end;
        }
        let start = self
            .selection_range()
            .map_or_else(|| self.clamp_boundary(self.cursor), |(start, _)| start);
        let clean: String = text
            .chars()
            .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\r'))
            .collect();
        if !clean.is_empty() {
            self.insert_limited(&clean, opts);
        } else if self.selection_range().is_some() {
            self.push_undo();
            self.delete_selection_inner();
        }
        self.anchor = None;
        if let Some(undo) = undo {
            self.undo_stack = undo;
        }
        start..self.cursor.max(start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: TextInputOptions = TextInputOptions {
        multiline: false,
        max_chars: None,
    };

    #[test]
    fn typed_text_replaces_the_selection() {
        let mut buffer = TextEditBuffer::new();
        buffer.commit_text(None, "hallo", LINE);
        buffer.select_all();
        buffer.commit_text(None, "a\u{8}b\nc", LINE);
        assert_eq!(buffer.text, "ab c");
        assert_eq!(buffer.selection_utf16(), (4..4, false));
    }

    #[test]
    fn a_dead_key_becomes_one_letter_and_one_undo_step() {
        let mut buffer = TextEditBuffer::new();
        buffer.commit_text(None, "caf", LINE);
        buffer.compose_text(None, "´", Some(1..1), LINE);
        assert_eq!(buffer.text, "caf´");
        assert_eq!(buffer.marked_utf16(), Some(3..4));
        buffer.commit_text(None, "é", LINE);
        assert_eq!(buffer.text, "café");
        assert_eq!(buffer.marked_utf16(), None);
        assert!(buffer.undo());
        assert_eq!(buffer.text, "caf");
    }

    #[test]
    fn composing_grows_in_place_and_can_be_cancelled() {
        let mut buffer = TextEditBuffer::new();
        buffer.commit_text(None, "🚀🚀", LINE);
        buffer.move_left(false);
        buffer.compose_text(None, "に", Some(1..1), LINE);
        buffer.compose_text(None, "にほん", Some(0..2), LINE);
        assert_eq!(buffer.text, "🚀にほん🚀");
        assert_eq!(buffer.marked_utf16(), Some(2..5));
        assert_eq!(buffer.selection_utf16(), (2..4, false));
        buffer.compose_text(None, "", None, LINE);
        assert_eq!(buffer.text, "🚀🚀");
        assert_eq!(buffer.marked_utf16(), None);
    }

    #[test]
    fn the_accent_popup_replaces_the_letter_before_the_caret() {
        let mut buffer = TextEditBuffer::new();
        buffer.commit_text(None, "👍 a", LINE);
        assert_eq!(buffer.text_in_utf16(3..9), ("a".into(), 3..4));
        buffer.commit_text(Some(3..4), "ä", LINE);
        assert_eq!(buffer.text, "👍 ä");
    }

    #[test]
    fn the_length_limit_holds() {
        let short = TextInputOptions {
            max_chars: Some(3),
            ..LINE
        };
        let mut buffer = TextEditBuffer::new();
        buffer.commit_text(None, "äöüß", short);
        assert_eq!(buffer.text, "äöü");
        buffer.commit_text(None, "x", short);
        assert_eq!(buffer.text, "äöü");
    }
}
