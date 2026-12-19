// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::sync::Arc;

use nav_text::TextEngine;
use nav_viewer::address_bar::AddressBar;
use nav_viewer::chrome::{Chrome, ChromeLayout, ChromeTarget, render_status};

#[test]
fn layout_places_buttons_before_the_field() {
    let layout = ChromeLayout::new(800, 1.0);
    assert_eq!(layout.height, 44);
    assert!(layout.back.x < layout.forward.x);
    assert!(layout.forward.x < layout.reload.x);
    assert!(layout.reload.x + layout.reload.width <= layout.field.x);
    assert!(layout.field.x + layout.field.width < 800.0);
}

#[test]
fn layout_scales_with_the_window() {
    let normal = ChromeLayout::new(1600, 1.0);
    let doubled = ChromeLayout::new(1600, 2.0);
    assert_eq!(doubled.height, normal.height * 2);
    assert_eq!(doubled.back.width, normal.back.width * 2.0);
}

#[test]
fn hit_testing_finds_each_control() {
    let layout = ChromeLayout::new(800, 1.0);
    let back = layout.back;
    assert_eq!(
        layout.hit(back.x + back.width / 2.0, back.y + back.height / 2.0),
        Some(ChromeTarget::Back)
    );
    let reload = layout.reload;
    assert_eq!(
        layout.hit(
            reload.x + reload.width / 2.0,
            reload.y + reload.height / 2.0
        ),
        Some(ChromeTarget::Reload)
    );
    let field = layout.field;
    assert_eq!(
        layout.hit(field.x + field.width / 2.0, field.y + field.height / 2.0),
        Some(ChromeTarget::Address)
    );
    assert_eq!(layout.hit(1.0, 1.0), None);
}

#[test]
fn caret_positions_follow_glyph_advances() {
    let chrome = Chrome::new(Arc::new(TextEngine::bitmap()));
    let layout = ChromeLayout::new(800, 1.0);
    let mut address = AddressBar::default();
    address.set_text("abcd");
    let left = layout.text_left();
    // The bitmap backend advances 0.6 em = 8.4 px per character at 14 px.
    assert_eq!(chrome.caret_at(&layout, &address, left - 5.0), 0);
    assert_eq!(chrome.caret_at(&layout, &address, left + 9.0), 1);
    assert_eq!(chrome.caret_at(&layout, &address, left + 13.0), 2);
    assert_eq!(chrome.caret_at(&layout, &address, left + 500.0), 4);
}

#[test]
fn status_bubble_truncates_long_urls() {
    let text = Arc::new(TextEngine::bitmap());
    let canvas = render_status(&text, &"x".repeat(500), 200, 1.0);
    assert!(canvas.width() <= 200);
    assert_eq!(canvas.height(), 24);
}
