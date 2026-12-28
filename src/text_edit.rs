mod pointer;
mod system_input;

pub use pointer::PointerSelection;

const MAX_UNDO_ENTRIES: usize = 64;

/// Minimal UTF-8 safe text editor buffer with cursor movement, selection,
/// mid-string editing, paste support, and bounded undo history.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextEditBuffer {
    pub text: String,
    pub cursor: usize,
    pub anchor: Option<usize>,
    /// Text the system is still composing.
    pub marked: Option<std::ops::Range<usize>>,
    undo_stack: Vec<(String, usize, Option<usize>)>,
}

/// One key press, as seen by a text input.
#[derive(Clone, Copy, Debug, Default)]
pub struct TextKey<'a> {
    pub key: &'a str,
    pub key_char: Option<&'a str>,
    /// Cmd on macOS, Ctrl elsewhere.
    pub cmd: bool,
    pub shift: bool,
    pub alt: bool,
    /// Clipboard text, read by the caller for Cmd/Ctrl+V.
    pub clipboard: Option<&'a str>,
}

/// What a text input should do after a key press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextKeyOutcome {
    /// The key changed text, caret, or selection (or was swallowed): re-render.
    Edited,
    /// Enter in a single-line input, or Cmd/Ctrl+Enter in a multi-line one.
    Submit,
    /// Escape: the caller unfocuses the input.
    Cancel,
    /// A character: the system's text input delivers it, so the caller does nothing.
    Typed,
    /// Not a text-editing key (e.g. an unknown Cmd shortcut): let the caller handle it.
    Ignored,
}

/// Input behavior shared by every text input in the app.
#[derive(Clone, Copy, Debug, Default)]
pub struct TextInputOptions {
    /// Plain Enter inserts a newline instead of submitting.
    pub multiline: bool,
    /// Maximum length in characters; further typing and paste is cut off.
    pub max_chars: Option<usize>,
}

/// Chat and comments.
pub const MULTILINE: TextInputOptions = TextInputOptions {
    multiline: true,
    max_chars: None,
};

impl TextEditBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Synchronizes the buffer with an external draft value.
    /// If the text matches, cursor, selection, and undo history are preserved.
    pub fn sync_text(&mut self, next: &str) {
        if self.text == next {
            self.cursor = self.clamp_boundary(self.cursor);
            if let Some(a) = self.anchor {
                self.anchor = Some(self.clamp_boundary(a));
            }
            return;
        }
        self.text = next.to_string();
        self.cursor = self.text.len();
        self.anchor = None;
        self.marked = None;
        self.undo_stack.clear();
    }

    /// Replaces the whole text from code (search prefill, clearing after submit, ...).
    /// The caret moves to the end and undo history starts over.
    pub fn set_text(&mut self, next: &str) {
        self.text = next.to_string();
        self.cursor = self.text.len();
        self.anchor = None;
        self.marked = None;
        self.undo_stack.clear();
    }

    /// Applies one key press with the standard editing shortcuts: arrows (Alt = word,
    /// Cmd/Ctrl = line start/end, Shift extends), Home/End, Backspace/Delete, Cmd/Ctrl+A/Z/V.
    /// Characters are not inserted here: [`Self::commit_text`] gets them from the system.
    pub fn handle_key(&mut self, key: &TextKey, opts: TextInputOptions) -> TextKeyOutcome {
        let types = |text: &str| !text.is_empty() && !text.chars().any(char::is_control);
        if !key.cmd && key.key_char.is_some_and(types) {
            return TextKeyOutcome::Typed;
        }
        self.marked = None;
        let shift = key.shift;
        if key.key == "escape" {
            return TextKeyOutcome::Cancel;
        }
        if key.key == "enter" && (key.cmd || !opts.multiline) {
            return TextKeyOutcome::Submit;
        }
        if key.cmd {
            match key.key {
                "a" => self.select_all(),
                "z" => {
                    self.undo();
                }
                "v" => match key.clipboard {
                    Some(pasted) => self.insert_limited(pasted, opts),
                    None => return TextKeyOutcome::Ignored,
                },
                "left" => self.move_home(shift),
                "right" => self.move_end(shift),
                "backspace" => {
                    self.move_home(true);
                    self.backspace();
                }
                _ => return TextKeyOutcome::Ignored,
            }
            return TextKeyOutcome::Edited;
        }
        match key.key {
            "left" if key.alt => self.move_word_left(shift),
            "right" if key.alt => self.move_word_right(shift),
            "left" => self.move_left(shift),
            "right" => self.move_right(shift),
            "home" => self.move_home(shift),
            "end" => self.move_end(shift),
            "backspace" => self.backspace(),
            "delete" => self.delete(),
            "enter" => self.insert_limited("\n", opts),
            _ => return TextKeyOutcome::Ignored,
        }
        TextKeyOutcome::Edited
    }

    /// Text that Cmd/Ctrl+C or X puts on the clipboard. X also removes it here.
    pub fn copy_or_cut(&mut self, key: &TextKey) -> Option<String> {
        if !key.cmd || !matches!(key.key, "c" | "x") {
            return None;
        }
        let (start, end) = self.selection_range()?;
        let copied = self.text[start..end].to_string();
        if key.key == "x" {
            self.backspace();
        }
        Some(copied)
    }

    /// Inserts `s` over the selection, flattening newlines for single-line inputs and
    /// cutting it to fit `max_chars`.
    fn insert_limited(&mut self, s: &str, opts: TextInputOptions) {
        let flattened;
        let mut s = s;
        if !opts.multiline && s.contains(['\n', '\r']) {
            flattened = s.replace("\r\n", " ").replace(['\n', '\r'], " ");
            s = &flattened;
        }
        if let Some(max) = opts.max_chars {
            let selected = self
                .selection_range()
                .map_or(0, |(a, b)| self.text[a..b].chars().count());
            let room = max.saturating_sub(self.text.chars().count() - selected);
            if let Some((cut, _)) = s.char_indices().nth(room) {
                s = &s[..cut];
            }
        }
        self.insert_str(s);
    }

    pub fn selection_range(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;
        if anchor == self.cursor {
            None
        } else {
            Some((anchor.min(self.cursor), anchor.max(self.cursor)))
        }
    }

    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.cursor = self.text.len();
    }

    pub fn move_left(&mut self, extend: bool) {
        if !extend && let Some((start, _)) = self.selection_range() {
            self.cursor = start;
            self.anchor = None;
            return;
        }
        let prev = self.prev_char_boundary(self.cursor);
        self.move_to(prev, extend);
    }

    pub fn move_right(&mut self, extend: bool) {
        if !extend && let Some((_, end)) = self.selection_range() {
            self.cursor = end;
            self.anchor = None;
            return;
        }
        let next = self.next_char_boundary(self.cursor);
        self.move_to(next, extend);
    }

    pub fn move_home(&mut self, extend: bool) {
        let start = self.text[..self.cursor]
            .rfind('\n')
            .map(|idx| idx + 1)
            .unwrap_or(0);
        self.move_to(start, extend);
    }

    pub fn move_end(&mut self, extend: bool) {
        let end = self.text[self.cursor..]
            .find('\n')
            .map(|idx| self.cursor + idx)
            .unwrap_or(self.text.len());
        self.move_to(end, extend);
    }

    pub fn move_word_left(&mut self, extend: bool) {
        let mut idx = self.cursor;
        while idx > 0 {
            let prev = self.prev_char_boundary(idx);
            if self.text[prev..idx]
                .chars()
                .next()
                .is_some_and(char::is_whitespace)
            {
                idx = prev;
            } else {
                break;
            }
        }
        while idx > 0 {
            let prev = self.prev_char_boundary(idx);
            if self.text[prev..idx]
                .chars()
                .next()
                .is_some_and(|c| !c.is_whitespace())
            {
                idx = prev;
            } else {
                break;
            }
        }
        self.move_to(idx, extend);
    }

    pub fn move_word_right(&mut self, extend: bool) {
        let len = self.text.len();
        let mut idx = self.cursor;
        while idx < len {
            let next = self.next_char_boundary(idx);
            if self.text[idx..next]
                .chars()
                .next()
                .is_some_and(char::is_whitespace)
            {
                idx = next;
            } else {
                break;
            }
        }
        while idx < len {
            let next = self.next_char_boundary(idx);
            if self.text[idx..next]
                .chars()
                .next()
                .is_some_and(|c| !c.is_whitespace())
            {
                idx = next;
            } else {
                break;
            }
        }
        self.move_to(idx, extend);
    }

    pub fn insert_str(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        self.push_undo();
        self.delete_selection_inner();
        let pos = self.clamp_boundary(self.cursor);
        self.text.insert_str(pos, s);
        self.cursor = pos + s.len();
        self.anchor = None;
    }

    pub fn backspace(&mut self) {
        if self.selection_range().is_some() {
            self.push_undo();
            self.delete_selection_inner();
            return;
        }
        if self.cursor == 0 {
            return;
        }
        self.push_undo();
        let prev = self.prev_char_boundary(self.cursor);
        self.text.replace_range(prev..self.cursor, "");
        self.cursor = prev;
        self.anchor = None;
    }

    pub fn delete(&mut self) {
        if self.selection_range().is_some() {
            self.push_undo();
            self.delete_selection_inner();
            return;
        }
        if self.cursor >= self.text.len() {
            return;
        }
        self.push_undo();
        let next = self.next_char_boundary(self.cursor);
        self.text.replace_range(self.cursor..next, "");
        self.anchor = None;
    }

    pub fn undo(&mut self) -> bool {
        let Some((text, cursor, anchor)) = self.undo_stack.pop() else {
            return false;
        };
        self.marked = None;
        self.text = text;
        self.cursor = self.clamp_boundary(cursor);
        self.anchor = anchor.map(|a| self.clamp_boundary(a));
        true
    }

    /// Returns `(before, selected, after)` slices around the selection or caret.
    pub fn render_parts(&self) -> (&str, &str, &str) {
        if let Some((start, end)) = self.selection_range() {
            (
                &self.text[..start],
                &self.text[start..end],
                &self.text[end..],
            )
        } else {
            let pos = self.clamp_boundary(self.cursor);
            (&self.text[..pos], "", &self.text[pos..])
        }
    }

    fn move_to(&mut self, target: usize, extend: bool) {
        let target = self.clamp_boundary(target);
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        self.cursor = target;
    }

    fn delete_selection_inner(&mut self) {
        if let Some((start, end)) = self.selection_range() {
            self.text.replace_range(start..end, "");
            self.cursor = start;
            self.anchor = None;
        }
    }

    fn push_undo(&mut self) {
        if self.undo_stack.len() >= MAX_UNDO_ENTRIES {
            self.undo_stack.remove(0);
        }
        self.undo_stack
            .push((self.text.clone(), self.cursor, self.anchor));
    }

    pub(super) fn clamp_boundary(&self, idx: usize) -> usize {
        let mut i = idx.min(self.text.len());
        while i > 0 && !self.text.is_char_boundary(i) {
            i -= 1;
        }
        i
    }

    pub(super) fn prev_char_boundary(&self, idx: usize) -> usize {
        let mut i = self.clamp_boundary(idx);
        if i == 0 {
            return 0;
        }
        i -= 1;
        while i > 0 && !self.text.is_char_boundary(i) {
            i -= 1;
        }
        i
    }

    pub(super) fn next_char_boundary(&self, idx: usize) -> usize {
        let mut i = self.clamp_boundary(idx);
        if i >= self.text.len() {
            return self.text.len();
        }
        i += 1;
        while i < self.text.len() && !self.text.is_char_boundary(i) {
            i += 1;
        }
        i
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: &str) -> TextKey<'_> {
        TextKey {
            key: name,
            key_char: (name.len() == 1).then_some(name),
            ..TextKey::default()
        }
    }

    #[test]
    fn copy_and_cut_need_a_selection() {
        let press = |key| TextKey {
            key,
            cmd: true,
            ..TextKey::default()
        };
        let mut buffer = TextEditBuffer::new();
        buffer.set_text("wss://ä.example");
        assert_eq!(buffer.copy_or_cut(&press("c")), None);
        buffer.select_all();
        assert_eq!(buffer.copy_or_cut(&press("v")), None);
        let copied = Some("wss://ä.example".to_string());
        assert_eq!(buffer.copy_or_cut(&press("c")), copied);
        assert_eq!(buffer.text, "wss://ä.example");
        assert_eq!(buffer.copy_or_cut(&press("x")), copied);
        assert_eq!(buffer.text, "");
        assert!(buffer.undo());
        assert_eq!(buffer.text, "wss://ä.example");
    }

    #[test]
    fn handle_key_single_line_enter_submits_and_paste_is_flattened() {
        let mut buf = TextEditBuffer::new();
        let opts = TextInputOptions::default();
        assert_eq!(buf.handle_key(&key("a"), opts), TextKeyOutcome::Typed);
        assert_eq!(buf.text, "");
        buf.commit_text(None, "a", opts);
        assert_eq!(buf.handle_key(&key("enter"), opts), TextKeyOutcome::Submit);
        let paste = TextKey {
            key: "v",
            cmd: true,
            clipboard: Some("b\nc"),
            ..TextKey::default()
        };
        assert_eq!(buf.handle_key(&paste, opts), TextKeyOutcome::Edited);
        assert_eq!(buf.text, "ab c");
        assert_eq!(buf.handle_key(&key("escape"), opts), TextKeyOutcome::Cancel);
    }

    #[test]
    fn handle_key_multiline_enter_inserts_newline_and_cmd_enter_submits() {
        let mut buf = TextEditBuffer::new();
        let opts = TextInputOptions {
            multiline: true,
            max_chars: None,
        };
        buf.commit_text(None, "a", opts);
        assert_eq!(buf.handle_key(&key("enter"), opts), TextKeyOutcome::Edited);
        assert_eq!(buf.text, "a\n");
        let cmd_enter = TextKey {
            key: "enter",
            cmd: true,
            ..TextKey::default()
        };
        assert_eq!(buf.handle_key(&cmd_enter, opts), TextKeyOutcome::Submit);
    }

    #[test]
    fn handle_key_respects_max_chars_and_editing_keys() {
        let mut buf = TextEditBuffer::new();
        let opts = TextInputOptions {
            multiline: false,
            max_chars: Some(4),
        };
        let paste = TextKey {
            key: "v",
            cmd: true,
            clipboard: Some("äbcdef"),
            ..TextKey::default()
        };
        buf.handle_key(&paste, opts);
        assert_eq!(buf.text, "äbcd");
        buf.commit_text(None, "x", opts);
        assert_eq!(buf.text, "äbcd");
        buf.handle_key(&key("left"), opts);
        buf.handle_key(&key("backspace"), opts);
        assert_eq!(buf.text, "äbd");
        buf.commit_text(None, "x", opts);
        assert_eq!(buf.text, "äbxd");
        let unknown = TextKey {
            key: "k",
            cmd: true,
            ..TextKey::default()
        };
        assert_eq!(buf.handle_key(&unknown, opts), TextKeyOutcome::Ignored);
    }

    #[test]
    fn mid_string_edit_selection_replace_and_undo() {
        let mut buf = TextEditBuffer::new();
        buf.insert_str("hallo welt heute");
        assert_eq!(buf.text, "hallo welt heute");

        // Move back one word ("heute"), then space, then select "welt" and replace it.
        buf.move_word_left(false);
        buf.move_left(false);
        buf.move_word_left(true);
        assert_eq!(buf.render_parts(), ("hallo ", "welt", " heute"));

        buf.insert_str("Nostr");
        assert_eq!(buf.text, "hallo Nostr heute");

        assert!(buf.undo());
        assert_eq!(buf.text, "hallo welt heute");
    }

    #[test]
    fn select_all_and_paste_video_url_keeps_plain_text() {
        let mut buf = TextEditBuffer::new();
        buf.insert_str("old");
        buf.select_all();
        assert_eq!(buf.render_parts(), ("", "old", ""));

        buf.insert_str("https://nostu.be/v/abc123");
        assert_eq!(buf.text, "https://nostu.be/v/abc123");
        assert_eq!(buf.cursor, buf.text.len());
    }

    #[test]
    fn utf8_cursor_and_backspace_and_delete() {
        let mut buf = TextEditBuffer::new();
        buf.insert_str("äöü");
        buf.move_home(false);
        buf.move_right(false);
        buf.backspace();
        assert_eq!(buf.text, "öü");
        buf.delete();
        assert_eq!(buf.text, "ü");
        assert!(buf.undo());
        assert_eq!(buf.text, "öü");
    }

    #[test]
    fn sync_text_preserves_matching_and_resets_changed() {
        let mut buf = TextEditBuffer::new();
        buf.insert_str("héllo");
        buf.anchor = Some(1); // inside multi-byte 'é' (bytes 1..3)
        buf.cursor = 99; // past end

        buf.sync_text("héllo");
        assert_eq!(buf.text, "héllo");
        assert_eq!(buf.cursor, buf.text.len());
        assert_eq!(buf.anchor, Some(1));
        assert!(
            buf.undo(),
            "undo history should be preserved when text matches"
        );

        // Changing text replaces content, resets cursor/selection, and clears undo.
        buf.sync_text("world");
        assert_eq!(buf.text, "world");
        assert_eq!(buf.cursor, 5);
        assert_eq!(buf.anchor, None);
        assert!(!buf.undo());
    }

    #[test]
    fn sync_text_clamps_mid_codepoint_cursor_and_anchor() {
        let mut buf = TextEditBuffer::new();
        buf.insert_str("äö");
        buf.cursor = 1; // mid 'ä' (bytes 0..2)
        buf.anchor = Some(3); // mid 'ö' (bytes 2..4)

        buf.sync_text("äö");
        assert_eq!(buf.cursor, 0);
        assert_eq!(buf.anchor, Some(2));
        assert_eq!(buf.render_parts(), ("", "ä", "ö"));
    }

    #[test]
    fn word_movement_across_spaces_punctuation_and_utf8() {
        let mut buf = TextEditBuffer::new();
        buf.insert_str("  héllo,   wörld!  日本語 ");

        // Move left across trailing space and "日本語".
        buf.move_word_left(false);
        assert_eq!(buf.render_parts(), ("  héllo,   wörld!  ", "", "日本語 "));

        // Move left across two spaces and "wörld!".
        buf.move_word_left(false);
        assert_eq!(buf.render_parts(), ("  héllo,   ", "", "wörld!  日本語 "));

        // Extend left across three spaces and "héllo,".
        buf.move_word_left(true);
        assert_eq!(buf.render_parts(), ("  ", "héllo,   ", "wörld!  日本語 "));

        // At start, move_word_left stops at 0.
        buf.move_word_left(false);
        assert_eq!(buf.cursor, 0);
        buf.move_word_left(false);
        assert_eq!(buf.cursor, 0);

        // Move right from 0 skips leading spaces and "héllo,".
        buf.move_word_right(false);
        assert_eq!(buf.render_parts(), ("  héllo,", "", "   wörld!  日本語 "));

        // Extend right across spaces and "wörld!".
        buf.move_word_right(true);
        assert_eq!(buf.render_parts(), ("  héllo,", "   wörld!", "  日本語 "));

        // Move right to end and ensure staying at end is safe.
        buf.move_word_right(false);
        assert_eq!(buf.render_parts(), ("  héllo,   wörld!  日本語", "", " "));
        buf.move_word_right(false);
        assert_eq!(buf.cursor, buf.text.len());
    }

    #[test]
    fn word_movement_tabs_and_newlines() {
        let mut buf = TextEditBuffer::new();
        buf.insert_str("one\t\ttwo\nthree");

        buf.move_home(false);
        assert_eq!(buf.render_parts(), ("one\t\ttwo\n", "", "three"));

        buf.move_word_left(false);
        assert_eq!(buf.render_parts(), ("one\t\t", "", "two\nthree"));

        buf.move_word_right(false);
        assert_eq!(buf.render_parts(), ("one\t\ttwo", "", "\nthree"));

        buf.move_word_right(false);
        assert_eq!(buf.cursor, buf.text.len());
    }

    #[test]
    fn selection_replace_delete_and_select_all() {
        let mut buf = TextEditBuffer::new();
        buf.select_all();
        assert_eq!(buf.selection_range(), None);
        assert_eq!(buf.render_parts(), ("", "", ""));

        buf.insert_str("alpha beta gamma");
        buf.move_home(false);
        buf.move_word_right(false); // after "alpha"
        buf.move_right(false); // before "beta"
        buf.move_word_right(true); // selects "beta"
        assert_eq!(buf.render_parts(), ("alpha ", "beta", " gamma"));

        // Empty insert is a no-op and preserves selection.
        buf.insert_str("");
        assert_eq!(buf.render_parts(), ("alpha ", "beta", " gamma"));

        // Backspace deletes selection.
        buf.backspace();
        assert_eq!(buf.text, "alpha  gamma");
        assert_eq!(buf.anchor, None);

        assert!(buf.undo());
        assert_eq!(buf.text, "alpha beta gamma");
        assert_eq!(buf.render_parts(), ("alpha ", "beta", " gamma"));

        // Delete also removes backward selection.
        buf.move_end(false);
        buf.move_word_left(true); // backward select "gamma"
        assert_eq!(buf.selection_range(), Some((11, 16)));
        buf.delete();
        assert_eq!(buf.text, "alpha beta ");

        assert!(buf.undo());
        assert_eq!(buf.text, "alpha beta gamma");
        assert_eq!(buf.cursor, 11);
        assert_eq!(buf.anchor, Some(16));

        // select_all followed by insert_str replaces everything.
        buf.select_all();
        buf.insert_str("replaced");
        assert_eq!(buf.text, "replaced");
        assert_eq!(buf.cursor, 8);
        assert_eq!(buf.anchor, None);
    }

    #[test]
    fn undo_restores_multiple_edits_and_noop_when_empty() {
        let mut buf = TextEditBuffer::new();
        assert!(!buf.undo());

        buf.insert_str("abc");
        buf.move_left(true); // select "c" (anchor=3, cursor=2)
        buf.insert_str("X"); // text="abX", cursor=3
        buf.move_home(false);
        buf.insert_str("!"); // text="!abX", cursor=1
        buf.move_end(false);
        buf.backspace(); // text="!ab", cursor=3

        assert!(buf.undo());
        assert_eq!(buf.text, "!abX");
        assert_eq!(buf.cursor, 4);
        assert_eq!(buf.anchor, None);

        assert!(buf.undo());
        assert_eq!(buf.text, "abX");
        assert_eq!(buf.cursor, 0);
        assert_eq!(buf.anchor, None);

        assert!(buf.undo());
        assert_eq!(buf.text, "abc");
        assert_eq!(buf.cursor, 2);
        assert_eq!(buf.anchor, Some(3));
        assert_eq!(buf.render_parts(), ("ab", "c", ""));

        assert!(buf.undo());
        assert_eq!(buf.text, "");
        assert_eq!(buf.cursor, 0);
        assert_eq!(buf.anchor, None);

        assert!(!buf.undo());
    }

    #[test]
    fn undo_stack_is_bounded() {
        let mut buf = TextEditBuffer::new();
        for _ in 0..(MAX_UNDO_ENTRIES + 5) {
            buf.insert_str("a");
        }
        let mut count = 0;
        while buf.undo() {
            count += 1;
        }
        assert_eq!(count, MAX_UNDO_ENTRIES);
        assert_eq!(buf.text.len(), 5);
    }

    #[test]
    fn noop_backspace_and_delete_do_not_push_undo() {
        let mut buf = TextEditBuffer::new();
        buf.backspace();
        buf.delete();
        assert!(!buf.undo());

        buf.insert_str("hi");
        buf.move_home(false);
        buf.backspace(); // at start
        buf.move_end(false);
        buf.delete(); // at end
        assert!(buf.undo());
        assert_eq!(buf.text, "");
        assert!(!buf.undo());
    }

    #[test]
    fn render_parts_with_and_without_selection() {
        let mut buf = TextEditBuffer::new();
        assert_eq!(buf.render_parts(), ("", "", ""));

        buf.insert_str("a🚀b");
        assert_eq!(buf.render_parts(), ("a🚀b", "", ""));

        buf.move_home(false);
        assert_eq!(buf.render_parts(), ("", "", "a🚀b"));

        buf.move_right(false);
        assert_eq!(buf.render_parts(), ("a", "", "🚀b"));

        // Collapsed anchor behaves like no selection.
        buf.anchor = Some(buf.cursor);
        assert_eq!(buf.selection_range(), None);
        assert_eq!(buf.render_parts(), ("a", "", "🚀b"));

        // Forward selection over multi-byte emoji.
        buf.move_right(true);
        assert_eq!(buf.render_parts(), ("a", "🚀", "b"));

        // Non-extending move_left collapses to start of selection.
        buf.move_left(false);
        assert_eq!(buf.render_parts(), ("a", "", "🚀b"));

        // Forward select again, non-extending move_right collapses to end.
        buf.move_right(true);
        buf.move_right(false);
        assert_eq!(buf.render_parts(), ("a🚀", "", "b"));
    }
}
