// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_net::{Fetcher, Url};

fn decode(url: &str) -> nav_net::Resource {
    let url = Url::parse(url).expect("valid URL");
    Fetcher::offline().fetch(&url).expect("decoded")
}

#[test]
fn decodes_plain_text_with_default_type() {
    let resource = decode("data:,Hello%2C%20World!");
    assert_eq!(resource.body(), b"Hello, World!");
    assert_eq!(resource.content_type(), Some("text/plain"));
}

#[test]
fn decodes_base64_with_media_type() {
    let resource = decode("data:text/html;charset=utf-8;base64,PGI+aGk8L2I+");
    assert_eq!(resource.body(), b"<b>hi</b>");
    assert_eq!(resource.mime_type().as_deref(), Some("text/html"));
    assert_eq!(resource.charset(), Some("utf-8"));
}

#[test]
fn base64_ignores_whitespace_and_missing_padding() {
    let resource = decode("data:;base64,aGk");
    assert_eq!(resource.body(), b"hi");
    let resource = decode("data:;base64,aG k=");
    assert_eq!(resource.body(), b"hi");
    let url = Url::parse("data:;base64,a").expect("valid URL");
    assert!(Fetcher::offline().fetch(&url).is_err());
    let url = Url::parse("data:;base64,a$bc").expect("valid URL");
    assert!(Fetcher::offline().fetch(&url).is_err());
}

#[test]
fn fragment_is_not_part_of_the_data() {
    let resource = decode("data:,abc#frag");
    assert_eq!(resource.body(), b"abc");
}

#[test]
fn rejects_missing_comma() {
    let url = Url::parse("data:text/plain").expect("valid URL");
    assert!(Fetcher::offline().fetch(&url).is_err());
}
