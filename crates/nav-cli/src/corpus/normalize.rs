// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Messages normalized so that the same cause groups together.
//!
//! Nav's own messages (refusals, limits, syntax and internal errors) name
//! their cause in code spans, which are kept: only URLs (to `[url]`) and
//! runs of whitespace change. The messages of JavaScript exceptions carry
//! the script's names and values, which are replaced: quoted strings by
//! `'…'`, and the subject of `… is not defined` and its kin by `…`.

/// Longest normalized message, in characters.
const MAX_CHARS: usize = 160;

/// The message of an error of `kind` (`Unsupported`, `Uncaught`…),
/// normalized.
pub(crate) fn normalize(kind: &str, message: &str) -> String {
    let message = message.split_whitespace().collect::<Vec<_>>().join(" ");
    let message = replace_urls(&message);
    let message = if kind == "Uncaught" {
        exception_shape(&message)
    } else {
        message
    };
    truncate(&message, MAX_CHARS)
}

/// `text` with its `http`, `https` and `file` URLs replaced by `[url]`
/// (which Markdown shows as it is, unlike `<url>`).
pub(crate) fn replace_urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let start = ["https://", "http://", "file://"]
            .iter()
            .filter_map(|scheme| rest.find(scheme))
            .min();
        let Some(start) = start else {
            out.push_str(rest);
            return out;
        };
        out.push_str(&rest[..start]);
        out.push_str("[url]");
        let url = &rest[start..];
        let end = url
            .find(|ch: char| {
                ch.is_whitespace() || matches!(ch, '`' | '\'' | '"' | ')' | ']' | '>' | '<' | ',')
            })
            .unwrap_or(url.len());
        rest = &url[end..];
    }
}

/// The shape of an exception's message: its quoted strings emptied, and the
/// subject of `X is not …` replaced, when it is one word.
fn exception_shape(message: &str) -> String {
    let message = empty_quotes(message);
    // `TypeError: a.b is not a function`, `ReferenceError: x is not defined`.
    if let Some((prefix, rest)) = message.split_once(": ")
        && let Some((subject, tail)) = rest.split_once(" is not ")
        && !subject.is_empty()
        && !subject.contains(char::is_whitespace)
    {
        return format!("{prefix}: … is not {tail}");
    }
    message
}

/// `text` with what single or double quotes enclose replaced by `…`. A
/// quote opens only at the start, or after a space or an opening
/// punctuation, so that the apostrophe of `can't` is not one.
fn empty_quotes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut previous: Option<char> = None;
    while let Some(ch) = chars.next() {
        let opens = matches!(ch, '\'' | '"')
            && previous.is_none_or(|previous| {
                previous.is_whitespace() || matches!(previous, '(' | '[' | '{' | ',' | ':' | '=')
            });
        if !opens {
            out.push(ch);
            previous = Some(ch);
            continue;
        }
        let quoted: String = chars.clone().take_while(|&next| next != ch).collect();
        let closed = chars.clone().nth(quoted.chars().count()) == Some(ch);
        if !closed {
            out.push(ch);
            previous = Some(ch);
            continue;
        }
        for _ in 0..=quoted.chars().count() {
            chars.next();
        }
        out.push(ch);
        out.push('…');
        out.push(ch);
        previous = Some(ch);
    }
    out
}

/// `text` cut to `max` characters, with `…` when it was longer.
pub(crate) fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_keep_their_code_spans() {
        assert_eq!(
            normalize(
                "Unsupported",
                "the global `ArrayBuffer`\n  is not supported yet"
            ),
            "the global `ArrayBuffer` is not supported yet"
        );
        assert_eq!(
            normalize(
                "Unsupported",
                "loading https://a.example/x.js?v=1 is not supported"
            ),
            "loading [url] is not supported"
        );
    }

    #[test]
    fn exceptions_lose_their_names_and_values() {
        assert_eq!(
            normalize("Uncaught", "ReferenceError: doWhenReady is not defined"),
            "ReferenceError: … is not defined"
        );
        assert_eq!(
            normalize("Uncaught", "TypeError: a.b.c is not a function"),
            "TypeError: … is not a function"
        );
        assert_eq!(
            normalize(
                "Uncaught",
                "TypeError: Cannot read properties of undefined (reading 'length')"
            ),
            "TypeError: Cannot read properties of undefined (reading '…')"
        );
        assert_eq!(
            normalize(
                "Uncaught",
                "Error: can't find \"x\" at https://a.example/b.js:1:2"
            ),
            "Error: can't find \"…\" at [url]"
        );
        // A subject of several words is not a name.
        assert_eq!(
            normalize("Uncaught", "TypeError: the value is not iterable"),
            "TypeError: the value is not iterable"
        );
        // A quote that does not close is kept.
        assert_eq!(normalize("Uncaught", "Error: 'abc"), "Error: 'abc");
    }

    #[test]
    fn long_messages_are_cut() {
        let long = "x".repeat(400);
        let normalized = normalize("Unsupported", &long);
        assert_eq!(normalized.chars().count(), MAX_CHARS);
        assert!(normalized.ends_with('…'));
    }
}
