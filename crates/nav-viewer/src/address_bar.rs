// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The editable text of the address bar: caret, selection and editing
//! commands. Positions are byte offsets that always fall on `char`
//! boundaries.

/// Editing state of a single-line text field.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct AddressBar {
    text: String,
    caret: usize,
    anchor: usize,
    focused: bool,
}

impl AddressBar {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    pub fn is_focused(&self) -> bool {
        self.focused
    }

    /// Returns the selected byte range, empty when nothing is selected.
    pub fn selection(&self) -> std::ops::Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection()]
    }

    /// Replaces the whole text, as when a page finishes loading. The caret
    /// goes to the start so the beginning of long URLs stays visible.
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.caret = 0;
        self.anchor = 0;
    }

    /// Focuses the field and selects everything, like clicking a browser's
    /// address bar or pressing Ctrl+L.
    pub fn focus_and_select_all(&mut self) {
        self.focused = true;
        self.select_all();
    }

    pub fn blur(&mut self) {
        self.focused = false;
        self.anchor = self.caret;
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
    }

    /// Places the caret, extending the selection when `extend` is set.
    pub fn set_caret(&mut self, position: usize, extend: bool) {
        self.caret = self.floor_boundary(position.min(self.text.len()));
        if !extend {
            self.anchor = self.caret;
        }
    }

    /// Inserts typed or pasted text in place of the selection. Line breaks
    /// and other control characters are dropped: an address is one line.
    pub fn insert(&mut self, input: &str) {
        let clean: String = input.chars().filter(|ch| !ch.is_control()).collect();
        let range = self.selection();
        self.text.replace_range(range.clone(), &clean);
        self.caret = range.start + clean.len();
        self.anchor = self.caret;
    }

    /// Deletes the selection, or the character (word with `word`) before
    /// the caret.
    pub fn backspace(&mut self, word: bool) {
        if self.delete_selection() {
            return;
        }
        let start = if word {
            self.previous_word(self.caret)
        } else {
            self.previous_boundary(self.caret)
        };
        self.text.replace_range(start..self.caret, "");
        self.caret = start;
        self.anchor = start;
    }

    /// Deletes the selection, or the character (word with `word`) after the
    /// caret.
    pub fn delete(&mut self, word: bool) {
        if self.delete_selection() {
            return;
        }
        let end = if word {
            self.next_word(self.caret)
        } else {
            self.next_boundary(self.caret)
        };
        self.text.replace_range(self.caret..end, "");
        self.anchor = self.caret;
    }

    /// Removes and returns the selected text.
    pub fn cut(&mut self) -> String {
        let selected = self.selected_text().to_owned();
        self.delete_selection();
        selected
    }

    pub fn move_left(&mut self, extend: bool, word: bool) {
        let range = self.selection();
        let target = if !extend && !range.is_empty() {
            range.start
        } else if word {
            self.previous_word(self.caret)
        } else {
            self.previous_boundary(self.caret)
        };
        self.set_caret(target, extend);
    }

    pub fn move_right(&mut self, extend: bool, word: bool) {
        let range = self.selection();
        let target = if !extend && !range.is_empty() {
            range.end
        } else if word {
            self.next_word(self.caret)
        } else {
            self.next_boundary(self.caret)
        };
        self.set_caret(target, extend);
    }

    pub fn move_home(&mut self, extend: bool) {
        self.set_caret(0, extend);
    }

    pub fn move_end(&mut self, extend: bool) {
        self.set_caret(self.text.len(), extend);
    }

    /// Selects the word around `position`, for double clicks.
    pub fn select_word_at(&mut self, position: usize) {
        let position = self.floor_boundary(position.min(self.text.len()));
        let start = self.text[..position]
            .char_indices()
            .rev()
            .find(|(_, ch)| !is_word_char(*ch))
            .map_or(0, |(index, ch)| index + ch.len_utf8());
        let end = self.text[position..]
            .char_indices()
            .find(|(_, ch)| !is_word_char(*ch))
            .map_or(self.text.len(), |(index, _)| position + index);
        self.anchor = start;
        self.caret = end;
    }

    fn delete_selection(&mut self) -> bool {
        let range = self.selection();
        if range.is_empty() {
            return false;
        }
        self.text.replace_range(range.clone(), "");
        self.caret = range.start;
        self.anchor = range.start;
        true
    }

    fn floor_boundary(&self, mut position: usize) -> usize {
        while position > 0 && !self.text.is_char_boundary(position) {
            position -= 1;
        }
        position
    }

    fn previous_boundary(&self, position: usize) -> usize {
        self.text[..position]
            .char_indices()
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    fn next_boundary(&self, position: usize) -> usize {
        self.text[position..]
            .chars()
            .next()
            .map_or(position, |ch| position + ch.len_utf8())
    }

    /// Start of the word before `position`, skipping separators first.
    fn previous_word(&self, position: usize) -> usize {
        let mut chars = self.text[..position].char_indices().rev().peekable();
        while chars.next_if(|(_, ch)| !is_word_char(*ch)).is_some() {}
        let mut start = chars.peek().map_or(0, |(index, _)| *index);
        for (index, ch) in chars {
            if !is_word_char(ch) {
                break;
            }
            start = index;
        }
        start
    }

    /// End of the word after `position`, skipping separators first.
    fn next_word(&self, position: usize) -> usize {
        let mut chars = self.text[position..].char_indices().peekable();
        while chars.next_if(|(_, ch)| !is_word_char(*ch)).is_some() {}
        for (index, ch) in chars {
            if !is_word_char(ch) {
                return position + index;
            }
        }
        self.text.len()
    }
}

/// URL "words" stop at punctuation such as `/`, `.`, `:` and `?`.
fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '-'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(text: &str) -> AddressBar {
        let mut bar = AddressBar::default();
        bar.set_text(text);
        bar.focus_and_select_all();
        bar
    }

    #[test]
    fn typing_replaces_the_selection() {
        let mut bar = bar("https://example.com/");
        bar.insert("wiki");
        assert_eq!(bar.text(), "wiki");
        assert_eq!(bar.caret(), 4);
        assert!(bar.selection().is_empty());
    }

    #[test]
    fn edits_respect_multibyte_characters() {
        let mut bar = bar("");
        bar.insert("café");
        bar.backspace(false);
        assert_eq!(bar.text(), "caf");
        bar.insert("é/ü");
        bar.move_left(false, false);
        bar.move_left(false, false);
        bar.delete(false);
        assert_eq!(bar.text(), "café\u{fc}");
        bar.set_caret(4, false); // Inside "é": floored to its start.
        assert_eq!(bar.caret(), 3);
    }

    #[test]
    fn paste_drops_line_breaks() {
        let mut bar = bar("");
        bar.insert("https://example.com/\r\n");
        assert_eq!(bar.text(), "https://example.com/");
    }

    #[test]
    fn arrows_collapse_or_extend_the_selection() {
        let mut bar = bar("abcdef");
        bar.move_left(false, false);
        assert_eq!((bar.caret(), bar.selection()), (0, 0..0));
        bar.move_right(true, false);
        bar.move_right(true, false);
        assert_eq!(bar.selected_text(), "ab");
        bar.move_right(false, false);
        assert_eq!((bar.caret(), bar.selection()), (2, 2..2));
        bar.move_end(true);
        assert_eq!(bar.selected_text(), "cdef");
        bar.move_home(false);
        assert_eq!(bar.caret(), 0);
    }

    #[test]
    fn word_moves_stop_at_url_punctuation() {
        let mut bar = bar("https://fr.wikipedia.org/wiki");
        bar.move_end(false);
        bar.move_left(false, true);
        assert_eq!(&bar.text()[bar.caret()..], "wiki");
        bar.move_left(false, true);
        assert_eq!(&bar.text()[bar.caret()..], "org/wiki");
        bar.move_home(false);
        bar.move_right(false, true);
        assert_eq!(&bar.text()[..bar.caret()], "https");
        bar.backspace(true);
        assert_eq!(bar.text(), "://fr.wikipedia.org/wiki");
        bar.move_home(false);
        bar.delete(true);
        assert_eq!(bar.text(), ".wikipedia.org/wiki");
    }

    #[test]
    fn cut_removes_and_returns_the_selection() {
        let mut bar = bar("example.com");
        bar.move_home(false);
        bar.move_right(true, true);
        assert_eq!(bar.cut(), "example");
        assert_eq!(bar.text(), ".com");
    }

    #[test]
    fn double_click_selects_a_word() {
        let mut bar = bar("https://example.com/path");
        bar.select_word_at(10);
        assert_eq!(bar.selected_text(), "example");
    }

    #[test]
    fn set_text_moves_the_caret_home() {
        let mut bar = bar("old");
        bar.set_text("https://new.example/");
        assert_eq!(bar.caret(), 0);
        assert!(bar.selection().is_empty());
        bar.blur();
        assert!(!bar.is_focused());
    }
}
