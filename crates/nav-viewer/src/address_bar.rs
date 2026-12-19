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
