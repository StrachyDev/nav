// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_net::{decode_html, decode_text};

#[test]
fn utf8_is_the_default() {
    assert_eq!(decode_html("café".as_bytes(), None), "café");
}

#[test]
fn invalid_utf8_without_declaration_falls_back_to_windows_1252() {
    assert_eq!(decode_html(b"caf\xe9", None), "café");
}

#[test]
fn transport_charset_wins_over_meta() {
    let html = b"<meta charset=utf-8>caf\xe9";
    assert_eq!(
        decode_html(html, Some("iso-8859-1")),
        "<meta charset=utf-8>café"
    );
}

#[test]
fn meta_charset_is_found_by_the_prescan() {
    let html = b"<!doctype html><meta charset=\"windows-1252\"><p>caf\xe9";
    assert!(decode_html(html, None).ends_with("café"));
    let http_equiv =
        b"<meta http-equiv=\"Content-Type\" content=\"text/html; charset=ISO-8859-1\">\xe9";
    assert!(decode_html(http_equiv, None).ends_with('é'));
}

#[test]
fn byte_order_mark_wins() {
    assert_eq!(
        decode_html(b"\xef\xbb\xbfcaf\xc3\xa9", Some("windows-1252")),
        "café"
    );
}

#[test]
fn malformed_utf8_is_replaced() {
    assert_eq!(decode_text(b"a\xffb", Some("utf-8")), "a\u{fffd}b");
}

#[test]
fn css_charset_rule_is_honoured() {
    assert!(decode_text(b"@charset \"windows-1252\"; p{content:\"\xe9\"}", None).contains('é'));
}
