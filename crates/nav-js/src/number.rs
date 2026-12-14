// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Conversions between numbers and strings, as ECMAScript defines them.

/// Formats `value` as ECMAScript `Number::toString` does in base 10.
///
/// Rust's `{:e}` formatting already yields the shortest digits that read
/// back as the same number, which is what the specification asks for; only
/// the placement of the decimal point and of the exponent differ.
pub fn number_to_string(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value == 0.0 {
        return "0".to_owned();
    }
    if value.is_infinite() {
        let text = if value > 0.0 { "Infinity" } else { "-Infinity" };
        return text.to_owned();
    }
    // An integer below 2^53 has exactly its own digits as shortest form,
    // since every integer around it is a number too: printed as one, with
    // no float formatting.
    if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        return (value as i64).to_string();
    }
    if value < 0.0 {
        return format!("-{}", number_to_string(-value));
    }

    let scientific = format!("{value:e}");
    let (mantissa, exponent) = scientific
        .split_once('e')
        .unwrap_or((scientific.as_str(), "0"));
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let exponent: i64 = exponent.parse().unwrap_or(0);
    // `value` is `digits` × 10^(n − k), with `digits` as short as possible.
    let k = digits.len() as i64;
    let n = exponent + 1;

    let mut text = String::with_capacity(32);
    if (k..=21).contains(&n) {
        text.push_str(&digits);
        text.extend(std::iter::repeat_n('0', (n - k) as usize));
    } else if (1..=21).contains(&n) {
        let (integer, fraction) = digits.split_at(n as usize);
        text.push_str(integer);
        text.push('.');
        text.push_str(fraction);
    } else if (-5..=0).contains(&n) {
        text.push_str("0.");
        text.extend(std::iter::repeat_n('0', (-n) as usize));
        text.push_str(&digits);
    } else {
        let (first, rest) = digits.split_at(1);
        text.push_str(first);
        if !rest.is_empty() {
            text.push('.');
            text.push_str(rest);
        }
        text.push('e');
        text.push(if n > 0 { '+' } else { '-' });
        text.push_str(&(n - 1).abs().to_string());
    }
    text
}

/// Converts `text` to a number as ECMAScript `StringToNumber` does.
///
/// Surrounding white space is ignored, an empty string is 0, `0x`, `0o` and
/// `0b` prefixes select a radix, and anything else that is not a decimal
/// literal or `Infinity` is NaN. Rust's own parser accepts `inf` and `nan`,
/// so the grammar is checked before it is used.
pub fn string_to_number(text: &str) -> f64 {
    let trimmed = text.trim_matches(is_js_whitespace);
    if trimmed.is_empty() {
        return 0.0;
    }
    if let Some(value) = parse_radix_literal(trimmed) {
        return value;
    }
    parse_decimal(trimmed).unwrap_or(f64::NAN)
}

/// Returns whether `ch` is JavaScript white space or a line terminator.
///
/// This differs from [`char::is_whitespace`]: U+FEFF counts, U+0085 does not.
pub(crate) fn is_js_whitespace(ch: char) -> bool {
    matches!(
        ch,
        '\u{9}' | '\u{a}' | '\u{b}' | '\u{c}' | '\u{d}' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// Parses the digits of a `0x`, `0o` or `0b` literal, without its prefix.
///
/// The radix is a power of two, so the result is rounded exactly: the first
/// 128 bits are kept, and any later non-zero digit sets the lowest bit so that
/// a tie still rounds up when it should.
pub(crate) fn parse_digits(digits: &str, radix: u32) -> Option<f64> {
    if digits.is_empty() {
        return None;
    }
    let bits = radix.trailing_zeros();
    let mut value: u128 = 0;
    let mut shift: i32 = 0;
    let mut sticky = false;
    for ch in digits.chars() {
        let digit = ch.to_digit(radix)?;
        if value >> (128 - bits) == 0 {
            value = (value << bits) | u128::from(digit);
        } else {
            sticky |= digit != 0;
            shift = shift.saturating_add(bits as i32);
        }
    }
    if sticky {
        value |= 1;
    }
    Some(value as f64 * 2f64.powi(shift))
}

fn parse_radix_literal(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'0' {
        return None;
    }
    let radix = match bytes[1] {
        b'x' | b'X' => 16,
        b'o' | b'O' => 8,
        b'b' | b'B' => 2,
        _ => return None,
    };
    Some(parse_digits(&text[2..], radix).unwrap_or(f64::NAN))
}

fn parse_decimal(text: &str) -> Option<f64> {
    let (negative, unsigned) = match text.as_bytes().first() {
        Some(b'+') => (false, &text[1..]),
        Some(b'-') => (true, &text[1..]),
        _ => (false, text),
    };
    let magnitude = if unsigned == "Infinity" {
        f64::INFINITY
    } else if is_decimal_literal(unsigned) {
        unsigned.parse().ok()?
    } else {
        return None;
    };
    Some(if negative { -magnitude } else { magnitude })
}

/// Checks `digits [. digits] [e [+-] digits]`, with at least one digit
/// before the exponent.
fn is_decimal_literal(text: &str) -> bool {
    let bytes = text.as_bytes();
    let count_digits = |from: usize| {
        bytes[from..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count()
    };
    let integer = count_digits(0);
    let mut index = integer;
    let mut fraction = 0;
    if bytes.get(index) == Some(&b'.') {
        fraction = count_digits(index + 1);
        index += 1 + fraction;
    }
    if integer + fraction == 0 {
        return false;
    }
    if matches!(bytes.get(index), Some(b'e' | b'E')) {
        index += 1;
        if matches!(bytes.get(index), Some(b'+' | b'-')) {
            index += 1;
        }
        let exponent = count_digits(index);
        if exponent == 0 {
            return false;
        }
        index += exponent;
    }
    index == bytes.len()
}
