// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_net::{AddressError, parse_address};

fn address(input: &str) -> String {
    parse_address(input, None).expect("parsed").to_string()
}

#[test]
fn keeps_full_urls() {
    assert_eq!(
        address("https://example.com/a?b#c"),
        "https://example.com/a?b#c"
    );
    assert_eq!(address("about:blank"), "about:blank");
    assert_eq!(address("HTTP://Example.COM"), "http://example.com/");
}

#[test]
fn adds_https_to_domains() {
    assert_eq!(address("example.com"), "https://example.com/");
    assert_eq!(
        address("fr.wikipedia.org/wiki/Rust"),
        "https://fr.wikipedia.org/wiki/Rust"
    );
}

#[test]
fn uses_http_for_local_hosts() {
    assert_eq!(
        address("localhost:8000/index.html"),
        "http://localhost:8000/index.html"
    );
    assert_eq!(address("127.0.0.1"), "http://127.0.0.1/");
}

#[test]
fn searches_everything_else() {
    let url = address("moteur de rendu rust");
    assert!(url.starts_with("https://html.duckduckgo.com/html/"));
    assert!(url.contains("q=moteur+de+rendu+rust"));
    assert!(address("nav").starts_with("https://html.duckduckgo.com/html/"));
}

#[test]
fn rejects_empty_input() {
    assert_eq!(parse_address("   ", None), Err(AddressError::Empty));
}

#[test]
fn turns_local_paths_into_file_urls() {
    let dir = std::env::temp_dir();
    let url = parse_address("./page.html", Some(&dir)).expect("parsed");
    assert_eq!(url.scheme(), "file");
    assert!(url.path().ends_with("/page.html"));
    assert_eq!(
        url.to_file_path().expect("file path"),
        std::path::absolute(dir.join("page.html")).expect("absolute")
    );
}

#[cfg(windows)]
#[test]
fn turns_drive_paths_into_file_urls() {
    assert_eq!(address(r"C:\pages\a.html"), "file:///C:/pages/a.html");
}
