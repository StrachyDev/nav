// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_viewer::address_bar::AddressBar;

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
