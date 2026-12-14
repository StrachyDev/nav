// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `Number`, `Boolean`, `parseInt`, `parseFloat`, `isNaN` and `isFinite`.
//!
//! Where ECMAScript lets the engine choose (digits of a non-decimal radix
//! past 2^53, fractional digits in another radix), the algorithms follow
//! V8's, so that results match it to the digit.

use std::sync::Arc;

use super::{Args, Builtin, Member, range_error, to_integer, type_error};
use crate::number::{is_js_whitespace, number_to_string, parse_digits};
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind};

pub(super) fn static_member(name: &str) -> Option<Member> {
    Some(match name {
        "EPSILON" => Member::Number(f64::EPSILON),
        "MAX_SAFE_INTEGER" => Member::Number(9_007_199_254_740_991.0),
        "MIN_SAFE_INTEGER" => Member::Number(-9_007_199_254_740_991.0),
        "MAX_VALUE" => Member::Number(f64::MAX),
        "MIN_VALUE" => Member::Number(5e-324),
        "NaN" => Member::Number(f64::NAN),
        "NEGATIVE_INFINITY" => Member::Number(f64::NEG_INFINITY),
        "POSITIVE_INFINITY" => Member::Number(f64::INFINITY),
        "isFinite" => Member::Function(Builtin::NumberIsFinite),
        "isInteger" => Member::Function(Builtin::NumberIsInteger),
        "isNaN" => Member::Function(Builtin::NumberIsNaN),
        "isSafeInteger" => Member::Function(Builtin::NumberIsSafeInteger),
        // The same function objects as the globals.
        "parseFloat" => Member::Function(Builtin::ParseFloat),
        "parseInt" => Member::Function(Builtin::ParseInt),
        _ => return None,
    })
}

pub(super) fn number_method(name: &str) -> Option<Builtin> {
    Some(match name {
        "toFixed" => Builtin::NumberToFixed,
        "toString" => Builtin::NumberToString,
        "valueOf" => Builtin::NumberValueOf,
        _ => return None,
    })
}

pub(super) fn boolean_method(name: &str) -> Option<Builtin> {
    Some(match name {
        "toString" => Builtin::BooleanToString,
        "valueOf" => Builtin::BooleanValueOf,
        _ => return None,
    })
}

fn this_number(cx: &Args<'_>, builtin: Builtin) -> Result<f64, Error> {
    match cx.this {
        JsValue::Number(number) => Ok(number),
        _ => Err(type_error(format!(
            "Number.prototype.{} requires that 'this' be a Number",
            builtin.name()
        ))),
    }
}

pub(super) fn call(builtin: Builtin, cx: Args<'_>) -> Result<JsValue, Error> {
    Ok(match builtin {
        Builtin::NumberConstructor => {
            if cx.args.is_empty() {
                JsValue::Number(0.0)
            } else {
                let value = cx.arg(0);
                JsValue::Number(super::convert::to_number(cx.invoke, &value)?)
            }
        }
        Builtin::BooleanConstructor => JsValue::Boolean(value::to_boolean(&cx.arg(0))),
        Builtin::NumberIsFinite => {
            JsValue::Boolean(matches!(cx.arg(0), JsValue::Number(n) if n.is_finite()))
        }
        Builtin::NumberIsNaN => {
            JsValue::Boolean(matches!(cx.arg(0), JsValue::Number(n) if n.is_nan()))
        }
        Builtin::NumberIsInteger => JsValue::Boolean(
            matches!(cx.arg(0), JsValue::Number(n) if n.is_finite() && n.trunc() == n),
        ),
        Builtin::NumberIsSafeInteger => JsValue::Boolean(matches!(
            cx.arg(0),
            JsValue::Number(n) if n.is_finite() && n.trunc() == n && n.abs() <= 9_007_199_254_740_991.0
        )),
        Builtin::IsNaN | Builtin::IsFinite => {
            let arg = cx.arg(0);
            let number = super::convert::to_number(cx.invoke, &arg)?;
            JsValue::Boolean(if builtin == Builtin::IsNaN {
                number.is_nan()
            } else {
                number.is_finite()
            })
        }
        Builtin::ParseFloat => JsValue::Number(parse_float(&value::to_js_string(&cx.arg(0))?)),
        Builtin::ParseInt => {
            let text = value::to_js_string(&cx.arg(0))?;
            let radix = to_int32(value::to_number(&cx.arg(1))?);
            JsValue::Number(parse_int(&text, radix))
        }
        Builtin::NumberValueOf => JsValue::Number(this_number(&cx, builtin)?),
        Builtin::NumberToFixed => {
            let number = this_number(&cx, builtin)?;
            let digits = to_integer(&cx.arg(0))?;
            if !(0.0..=100.0).contains(&digits) {
                return Err(range_error(
                    "toFixed() digits argument must be between 0 and 100",
                ));
            }
            JsValue::String(Arc::from(to_fixed(number, digits as usize)))
        }
        Builtin::NumberToString => {
            let number = this_number(&cx, builtin)?;
            let radix = match cx.arg(0) {
                JsValue::Undefined => 10.0,
                radix => to_integer(&radix)?,
            };
            if !(2.0..=36.0).contains(&radix) {
                return Err(range_error(
                    "toString() radix argument must be between 2 and 36",
                ));
            }
            let radix = radix as u32;
            JsValue::String(Arc::from(if radix == 10 {
                number_to_string(number)
            } else {
                to_radix_string(number, radix)
            }))
        }
        Builtin::BooleanToString | Builtin::BooleanValueOf => {
            let JsValue::Boolean(boolean) = cx.this else {
                return Err(type_error(format!(
                    "Boolean.prototype.{} requires that 'this' be a Boolean",
                    builtin.name()
                )));
            };
            if builtin == Builtin::BooleanValueOf {
                JsValue::Boolean(boolean)
            } else {
                JsValue::string(if boolean { "true" } else { "false" })
            }
        }
        _ => return Err(Error::new(ErrorKind::Internal, "not a number function")),
    })
}

/// `ToInt32`.
fn to_int32(number: f64) -> i32 {
    if !number.is_finite() {
        return 0;
    }
    let wrapped = number.trunc().rem_euclid(4_294_967_296.0);
    (if wrapped >= 2_147_483_648.0 {
        wrapped - 4_294_967_296.0
    } else {
        wrapped
    }) as i32
}

/// `parseFloat`: the longest prefix that is a decimal literal.
fn parse_float(text: &str) -> f64 {
    let text = text.trim_start_matches(is_js_whitespace);
    let bytes = text.as_bytes();
    let mut end = 0;
    if matches!(bytes.first(), Some(b'+' | b'-')) {
        end = 1;
    }
    let negative = bytes.first() == Some(&b'-');
    if text[end..].starts_with("Infinity") {
        return if negative {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    let digits_start = end;
    while bytes.get(end).is_some_and(u8::is_ascii_digit) {
        end += 1;
    }
    let mut mantissa_digits = end - digits_start;
    if bytes.get(end) == Some(&b'.') {
        let mut after = end + 1;
        while bytes.get(after).is_some_and(u8::is_ascii_digit) {
            after += 1;
        }
        mantissa_digits += after - end - 1;
        if mantissa_digits > 0 {
            end = after;
        }
    }
    if mantissa_digits == 0 {
        return f64::NAN;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let mut after = end + 1;
        if matches!(bytes.get(after), Some(b'+' | b'-')) {
            after += 1;
        }
        let exponent_start = after;
        while bytes.get(after).is_some_and(u8::is_ascii_digit) {
            after += 1;
        }
        if after > exponent_start {
            end = after;
        }
    }
    text[..end].parse::<f64>().unwrap_or(f64::NAN)
}

/// `parseInt`, with V8's digits for radices other than 10 and the powers of
/// two.
fn parse_int(text: &str, radix: i32) -> f64 {
    let mut text = text.trim_start_matches(is_js_whitespace);
    let mut sign = 1.0;
    if let Some(rest) = text.strip_prefix('-') {
        sign = -1.0;
        text = rest;
    } else if let Some(rest) = text.strip_prefix('+') {
        text = rest;
    }
    let mut radix = radix;
    let mut strip_prefix = true;
    if radix != 0 {
        if !(2..=36).contains(&radix) {
            return f64::NAN;
        }
        if radix != 16 {
            strip_prefix = false;
        }
    } else {
        radix = 10;
    }
    if strip_prefix && (text.starts_with("0x") || text.starts_with("0X")) {
        text = &text[2..];
        radix = 16;
    }
    let radix = radix.unsigned_abs();
    let end = text
        .char_indices()
        .find(|(_, ch)| ch.to_digit(radix).is_none())
        .map_or(text.len(), |(index, _)| index);
    let digits = &text[..end];
    if digits.is_empty() {
        return f64::NAN;
    }
    let value = if radix == 10 {
        digits.parse::<f64>().unwrap_or(f64::NAN)
    } else if radix.is_power_of_two() {
        parse_digits(digits, radix).unwrap_or(f64::NAN)
    } else {
        // V8 gathers digits into parts that fit 32 bits, then accumulates
        // them in a double.
        let max_multiplier = u32::MAX / 36;
        let mut result = 0.0;
        let mut chars = digits.chars().peekable();
        while chars.peek().is_some() {
            let mut part: u32 = 0;
            let mut multiplier: u32 = 1;
            while let Some(digit) = chars.peek().and_then(|ch| ch.to_digit(radix)) {
                let next = multiplier * radix;
                if next > max_multiplier {
                    break;
                }
                part = part * radix + digit;
                multiplier = next;
                chars.next();
            }
            result = result * f64::from(multiplier) + f64::from(part);
        }
        result
    };
    sign * value
}

/// `Number.prototype.toFixed` for `digits` in `0..=100`: the exact decimal
/// value of the number, rounded half up at `digits`.
fn to_fixed(number: f64, digits: usize) -> String {
    if !number.is_finite() || number.abs() >= 1e21 {
        return number_to_string(number);
    }
    // Every double has a finite decimal expansion of at most 1074
    // fractional digits; Rust prints it exactly.
    let exact = format!("{:.1100}", number.abs());
    let (integer, fraction) = exact.split_once('.').unwrap_or((&exact, ""));
    let mut kept: Vec<u8> = integer
        .bytes()
        .chain(fraction.bytes().take(digits))
        .collect();
    if fraction
        .as_bytes()
        .get(digits)
        .is_some_and(|digit| *digit >= b'5')
    {
        let mut index = kept.len();
        loop {
            if index == 0 {
                kept.insert(0, b'1');
                break;
            }
            index -= 1;
            if kept[index] == b'9' {
                kept[index] = b'0';
            } else {
                kept[index] += 1;
                break;
            }
        }
    }
    let point = kept.len() - digits;
    let mut out = String::new();
    if number < 0.0 {
        out.push('-');
    }
    let integer_digits = String::from_utf8_lossy(&kept[..point]);
    let integer_digits = integer_digits.trim_start_matches('0');
    out.push_str(if integer_digits.is_empty() {
        "0"
    } else {
        integer_digits
    });
    if digits > 0 {
        out.push('.');
        out.push_str(&String::from_utf8_lossy(&kept[point..]));
    }
    out
}

/// The exponent of `value` as V8's `Double::Exponent`: `value` is an
/// integer significand times two to this power.
fn exponent(value: f64) -> i32 {
    let biased = ((value.to_bits() >> 52) & 0x7ff) as i32;
    if biased == 0 { -1074 } else { biased - 1075 }
}

/// `Number.prototype.toString(radix)` for a radix other than 10: V8's
/// `DoubleToRadixCString`.
fn to_radix_string(value: f64, radix: u32) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    if value == 0.0 {
        return "0".to_owned();
    }
    const CHARS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let negative = value < 0.0;
    let value = value.abs();
    let radix_f = f64::from(radix);
    let mut integer = value.floor();
    let mut fraction = value - integer;
    let next_up = f64::from_bits(value.to_bits() + 1);
    let mut delta = (0.5 * (next_up - value)).max(f64::from_bits(1));
    let mut fraction_digits: Vec<u8> = Vec::new();
    if fraction >= delta {
        loop {
            fraction *= radix_f;
            delta *= radix_f;
            let digit = fraction as usize;
            fraction_digits.push(CHARS[digit]);
            fraction -= digit as f64;
            // Round to even; a carry goes back over the written digits.
            if (fraction > 0.5 || (fraction == 0.5 && digit & 1 == 1)) && fraction + delta > 1.0 {
                loop {
                    let Some(last) = fraction_digits.pop() else {
                        integer += 1.0;
                        break;
                    };
                    let digit = if last > b'9' {
                        usize::from(last - b'a') + 10
                    } else {
                        usize::from(last - b'0')
                    };
                    if digit + 1 < radix as usize {
                        fraction_digits.push(CHARS[digit + 1]);
                        break;
                    }
                }
                break;
            }
            if fraction < delta {
                break;
            }
        }
    }
    let mut integer_digits: Vec<u8> = Vec::new();
    while exponent(integer / radix_f) > 0 {
        integer /= radix_f;
        integer_digits.push(b'0');
    }
    loop {
        let remainder = integer % radix_f;
        integer_digits.push(CHARS[remainder as usize]);
        integer = (integer - remainder) / radix_f;
        if integer <= 0.0 {
            break;
        }
    }
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    out.extend(integer_digits.iter().rev().map(|&byte| char::from(byte)));
    if !fraction_digits.is_empty() {
        out.push('.');
        out.extend(fraction_digits.iter().map(|&byte| char::from(byte)));
    }
    out
}
