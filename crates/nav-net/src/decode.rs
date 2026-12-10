// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Byte-to-text decoding with `encoding_rs`, the Encoding Standard
//! implementation used by Firefox.

use encoding_rs::{Encoding, UTF_8, WINDOWS_1252};

/// How many bytes the `<meta charset>` prescan looks at, as in the HTML
/// standard.
const PRESCAN_LIMIT: usize = 1024;

/// Decodes an HTML document.
///
/// The encoding comes from, in order: a byte-order mark, the transport
/// `charset` (from `Content-Type`), a `<meta charset>` or `<meta
/// http-equiv="Content-Type">` declaration in the first 1024 bytes, and
/// finally UTF-8 when the bytes are valid UTF-8 or windows-1252 otherwise.
/// Malformed sequences become U+FFFD instead of failing the page.
pub fn decode_html(bytes: &[u8], transport_charset: Option<&str>) -> String {
    let encoding = transport_charset
        .and_then(encoding_for_label)
        .or_else(|| prescan_meta_charset(&bytes[..bytes.len().min(PRESCAN_LIMIT)]))
        .unwrap_or_else(|| fallback_encoding(bytes));
    decode_with(bytes, encoding)
}

/// Decodes a text resource such as a stylesheet.
///
/// The encoding comes from a byte-order mark, the transport `charset`, a
/// leading `@charset "...";` rule, and finally UTF-8.
pub fn decode_text(bytes: &[u8], transport_charset: Option<&str>) -> String {
    let encoding = transport_charset
        .and_then(encoding_for_label)
        .or_else(|| css_charset_rule(bytes))
        .unwrap_or(UTF_8);
    decode_with(bytes, encoding)
}

fn decode_with(bytes: &[u8], encoding: &'static Encoding) -> String {
    // `decode` sniffs a BOM first, which takes precedence over everything.
    let (text, _, _) = encoding.decode(bytes);
    text.into_owned()
}

fn encoding_for_label(label: &str) -> Option<&'static Encoding> {
    // UTF-16 labels inside a byte stream mean UTF-8 per the HTML standard.
    Encoding::for_label(label.trim().as_bytes()).map(Encoding::output_encoding)
}

fn fallback_encoding(bytes: &[u8]) -> &'static Encoding {
    if std::str::from_utf8(bytes).is_ok() {
        UTF_8
    } else {
        WINDOWS_1252
    }
}

/// A simplified version of the HTML "prescan a byte stream" algorithm: finds
/// `charset=` inside the first `<meta ...>` tags.
fn prescan_meta_charset(bytes: &[u8]) -> Option<&'static Encoding> {
    let lower: Vec<u8> = bytes.iter().map(u8::to_ascii_lowercase).collect();
    let mut position = 0;
    while let Some(offset) = find(&lower[position..], b"<meta") {
        let start = position + offset + b"<meta".len();
        let end = lower[start..]
            .iter()
            .position(|&byte| byte == b'>')
            .map_or(lower.len(), |end| start + end);
        let tag = &lower[start..end];
        if let Some(index) = find(tag, b"charset") {
            let after = &tag[index + b"charset".len()..];
            let after = trim_start(after);
            if let Some(value) = after.strip_prefix(b"=") {
                let value = trim_start(value);
                let value = value
                    .strip_prefix(b"\"")
                    .or_else(|| value.strip_prefix(b"'"))
                    .unwrap_or(value);
                let label_end = value
                    .iter()
                    .position(|&byte| {
                        matches!(
                            byte,
                            b'"' | b'\'' | b';' | b'/' | b' ' | b'\t' | b'\n' | b'\r' | b'>'
                        )
                    })
                    .unwrap_or(value.len());
                let label = std::str::from_utf8(&value[..label_end]).ok()?;
                if let Some(encoding) = encoding_for_label(label) {
                    return Some(encoding);
                }
            }
        }
        position = end;
    }
    None
}

fn css_charset_rule(bytes: &[u8]) -> Option<&'static Encoding> {
    let rest = bytes.strip_prefix(b"@charset \"")?;
    let end = rest.iter().position(|&byte| byte == b'"')?;
    let label = std::str::from_utf8(&rest[..end]).ok()?;
    encoding_for_label(label)
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn trim_start(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    &bytes[start..]
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
