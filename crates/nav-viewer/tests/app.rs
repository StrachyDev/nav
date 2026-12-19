// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_engine::Url;
use nav_viewer::app::*;
use nav_viewer::pages::{START_URL, start_page};

#[test]
fn drag_scroll_maps_thumb_travel_to_the_scroll_range() {
    // A quarter-long thumb has three quarters of the track to travel.
    assert!((drag_scroll(0.0, 75.0, 300.0, 100.0, 25.0) - 300.0).abs() < 0.001);
    assert_eq!(drag_scroll(0.0, 500.0, 300.0, 100.0, 25.0), 300.0);
    assert_eq!(drag_scroll(300.0, -500.0, 300.0, 100.0, 25.0), 0.0);
}

#[test]
fn same_document_ignores_fragments() {
    let a = Url::parse("https://example.com/page#one").expect("URL");
    let b = Url::parse("https://example.com/page#two").expect("URL");
    let c = Url::parse("https://example.com/other#one").expect("URL");
    assert!(same_document(&a, &b));
    assert!(!same_document(&a, &c));
}

#[test]
fn start_page_shows_an_empty_address() {
    assert_eq!(address_text(&Url::parse(START_URL).expect("URL")), "");
    let url = Url::parse("https://example.com/").expect("URL");
    assert_eq!(address_text(&url), "https://example.com/");
}

#[test]
fn start_url_defaults_to_the_start_page() {
    assert_eq!(start_url(None, None).expect("URL").as_str(), START_URL);
}

#[test]
fn start_url_opens_missing_html_files_locally() {
    let dir = std::env::temp_dir();
    let url = start_url(Some("absent-page.html"), Some(&dir)).expect("URL");
    assert_eq!(url.scheme(), "file");
    assert!(url.path().ends_with("/absent-page.html"));
}

#[test]
fn start_url_reads_addresses() {
    let url = start_url(Some("example.com"), None).expect("URL");
    assert_eq!(url.as_str(), "https://example.com/");
    let url = start_url(Some("https://example.com/a.html"), None).expect("URL");
    assert_eq!(url.as_str(), "https://example.com/a.html");
}
