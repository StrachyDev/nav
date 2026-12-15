// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `data:` URL decoding (RFC 2397, as refined by the WHATWG Fetch standard).

use url::{Position, Url};

use crate::fetch::Resource;

/// Decodes a `data:` URL into a resource, or `None` when it is malformed.
pub(crate) fn decode_data_url(url: &Url) -> Option<Resource> {
    // The fragment is not part of the data; the query is.
    let serialized = &url[..Position::AfterQuery];
    let rest = serialized.strip_prefix("data:")?;
    let (header, payload) = rest.split_once(',')?;

    let header = header.trim();
    let (media_type, is_base64) = match header.rsplit_once(';') {
        Some((media, flag)) if flag.trim().eq_ignore_ascii_case("base64") => (media.trim(), true),
        _ => (header, false),
    };
    let content_type = if media_type.is_empty() || media_type.starts_with(';') {
        format!("text/plain{media_type}")
    } else {
        String::from_utf8_lossy(&percent_decode(media_type.as_bytes())).into_owned()
    };

    let bytes = percent_decode(payload.as_bytes());
    let body = if is_base64 {
        base64_decode(&bytes)?
    } else {
        bytes
    };

    Some(Resource {
        url: url.clone(),
        status: 200,
        content_type: Some(content_type),
        body,
        security_policies: Vec::new(),
    })
}

/// Decodes `%XX` escapes; invalid escapes are kept literally, as browsers do.
fn percent_decode(input: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        let byte = input[index];
        if byte == b'%'
            && let (Some(high), Some(low)) = (
                input.get(index + 1).and_then(|b| hex_value(*b)),
                input.get(index + 2).and_then(|b| hex_value(*b)),
            )
        {
            output.push(high << 4 | low);
            index += 3;
            continue;
        }
        output.push(byte);
        index += 1;
    }
    output
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Forgiving base64 decoding: ASCII whitespace is ignored and padding is
/// optional, following the WHATWG "forgiving-base64 decode" algorithm.
fn base64_decode(input: &[u8]) -> Option<Vec<u8>> {
    let mut symbols: Vec<u8> = input
        .iter()
        .copied()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    if symbols.len().is_multiple_of(4) {
        if symbols.ends_with(b"==") {
            symbols.truncate(symbols.len() - 2);
        } else if symbols.ends_with(b"=") {
            symbols.truncate(symbols.len() - 1);
        }
    }
    if symbols.len() % 4 == 1 {
        return None;
    }

    let mut output = Vec::with_capacity(symbols.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for symbol in symbols {
        let value = match symbol {
            b'A'..=b'Z' => symbol - b'A',
            b'a'..=b'z' => symbol - b'a' + 26,
            b'0'..=b'9' => symbol - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        buffer = buffer << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(url: &str) -> Option<Resource> {
        decode_data_url(&Url::parse(url).expect("valid URL"))
    }

    #[test]
    fn decodes_plain_text_with_default_type() {
        let resource = decode("data:,Hello%2C%20World!").expect("decoded");
        assert_eq!(resource.body(), b"Hello, World!");
        assert_eq!(resource.content_type(), Some("text/plain"));
    }

    #[test]
    fn decodes_base64_with_media_type() {
        let resource = decode("data:text/html;charset=utf-8;base64,PGI+aGk8L2I+").expect("decoded");
        assert_eq!(resource.body(), b"<b>hi</b>");
        assert_eq!(resource.mime_type().as_deref(), Some("text/html"));
        assert_eq!(resource.charset(), Some("utf-8"));
    }

    #[test]
    fn base64_ignores_whitespace_and_missing_padding() {
        assert_eq!(base64_decode(b"aGk").as_deref(), Some(&b"hi"[..]));
        assert_eq!(base64_decode(b"aG k=").as_deref(), Some(&b"hi"[..]));
        assert_eq!(base64_decode(b"a"), None);
        assert_eq!(base64_decode(b"a$bc"), None);
    }

    #[test]
    fn fragment_is_not_part_of_the_data() {
        let resource = decode("data:,abc#frag").expect("decoded");
        assert_eq!(resource.body(), b"abc");
    }

    #[test]
    fn rejects_missing_comma() {
        assert!(decode("data:text/plain").is_none());
    }
}
