// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_css::{SelectorError, SelectorList};
use nav_dom::{Attribute, Document};

#[test]
fn matches_elements_for_the_dom() {
    let mut document = Document::new();
    let root = document.root();
    let html = document.create_element("html", []);
    document.append_child(root, html).expect("append");
    let first = document.create_element(
        "p",
        [Attribute::new("class", "a b"), Attribute::new("id", "x")],
    );
    let second = document.create_element("p", [Attribute::new("data-k", "v")]);
    document.append_child(html, first).expect("append");
    document.append_child(html, second).expect("append");
    let list = SelectorList::parse("html > p.a, p[data-k=v]").expect("parses");
    assert!(list.matches(&document, first));
    assert!(list.matches(&document, second));
    let last = SelectorList::parse("p:last-child:not(#x)").expect("parses");
    assert!(!last.matches(&document, first));
    assert!(last.matches(&document, second));
}

#[test]
fn refuses_what_it_would_answer_wrongly() {
    for text in ["p::before", ":unknown", "", "p,"] {
        assert_eq!(
            SelectorList::parse(text),
            Err(SelectorError::Unsupported),
            "{text}"
        );
    }
}

#[test]
fn supports_hover_focus_and_active_with_state() {
    let mut document = Document::new();
    let root = document.root();
    let html = document.create_element("html", []);
    let link = document.create_element("a", [Attribute::new("href", "#")]);
    document.append_child(root, html).expect("append");
    document.append_child(html, link).expect("append");

    let hover = SelectorList::parse("a:hover").expect("parses");
    let focus = SelectorList::parse("a:focus").expect("parses");
    let active = SelectorList::parse("a:active").expect("parses");
    assert!(!hover.matches(&document, link));
    assert!(!focus.matches(&document, link));
    assert!(!active.matches(&document, link));

    let state = nav_css::InteractionState {
        hovered: Some(link),
        focused: Some(link),
        active: Some(link),
    };
    assert!(hover.matches_with_state(&document, link, &state));
    assert!(focus.matches_with_state(&document, link, &state));
    assert!(active.matches_with_state(&document, link, &state));
}

#[test]
fn supports_checked_and_disabled() {
    let mut document = Document::new();
    let root = document.root();
    let html = document.create_element("html", []);
    let input = document.create_element(
        "input",
        [
            Attribute::new("type", "checkbox"),
            Attribute::new("checked", ""),
        ],
    );
    document.append_child(root, html).expect("append");
    document.append_child(html, input).expect("append");
    let checked = SelectorList::parse("input:checked").expect("parses");
    let disabled = SelectorList::parse("input:disabled").expect("parses");
    assert!(checked.matches(&document, input));
    assert!(!disabled.matches(&document, input));
}
