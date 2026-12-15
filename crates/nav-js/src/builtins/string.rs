// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `String` and `String.prototype`.
//!
//! JavaScript strings are sequences of UTF-16 code units, and every index
//! below counts code units. The engine stores a well-formed string as
//! UTF-8 and a string with a lone surrogate (half of a surrogate pair
//! alone) as its code units (see `value::JsValue::IllFormed`): the methods
//! below work on code units and give each result its one form. The case
//! conversions, which need UTF-8, refuse a string with a lone surrogate.

use std::borrow::Cow;
use std::sync::Arc;

use super::{Args, Builtin, Member, range_error, relative_index, to_integer, type_error};
use crate::heap::{self, MAX_ARRAY_LENGTH, MAX_STRING_LENGTH};
use crate::number::{is_js_whitespace, number_to_string};
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind};

pub(super) fn static_member(name: &str) -> Option<Member> {
    match name {
        "fromCharCode" => Some(Member::Function(Builtin::StringFromCharCode)),
        _ => None,
    }
}

pub(super) fn method(name: &str) -> Option<Builtin> {
    Some(match name {
        "at" => Builtin::StringAt,
        "charAt" => Builtin::StringCharAt,
        "charCodeAt" => Builtin::StringCharCodeAt,
        "codePointAt" => Builtin::StringCodePointAt,
        "concat" => Builtin::StringConcat,
        "endsWith" => Builtin::StringEndsWith,
        "includes" => Builtin::StringIncludes,
        "indexOf" => Builtin::StringIndexOf,
        "isWellFormed" => Builtin::StringIsWellFormed,
        "lastIndexOf" => Builtin::StringLastIndexOf,
        "match" => Builtin::StringMatch,
        "matchAll" => Builtin::StringMatchAll,
        "padEnd" => Builtin::StringPadEnd,
        "padStart" => Builtin::StringPadStart,
        "repeat" => Builtin::StringRepeat,
        "replace" => Builtin::StringReplace,
        "replaceAll" => Builtin::StringReplaceAll,
        "search" => Builtin::StringSearch,
        "slice" => Builtin::StringSlice,
        "split" => Builtin::StringSplit,
        "startsWith" => Builtin::StringStartsWith,
        "substr" => Builtin::StringSubstr,
        "substring" => Builtin::StringSubstring,
        "toLowerCase" => Builtin::StringToLowerCase,
        "toString" => Builtin::StringToString,
        "toUpperCase" => Builtin::StringToUpperCase,
        "toWellFormed" => Builtin::StringToWellFormed,
        "trim" => Builtin::StringTrim,
        "trimEnd" => Builtin::StringTrimEnd,
        "trimStart" => Builtin::StringTrimStart,
        "valueOf" => Builtin::StringValueOf,
        _ => return None,
    })
}

/// The code units of a string value, in either form.
fn units_of(string: &JsValue) -> Cow<'_, [u16]> {
    string.units().unwrap_or_default()
}

/// `ToString(value)` as code units, without running the script.
fn to_units(value: &JsValue) -> Result<Vec<u16>, Error> {
    Ok(units_of(&value::to_string_value(value)?).into_owned())
}

/// A string from code units, in its one form; a unit takes at least a
/// byte, so more units than [`MAX_STRING_LENGTH`] is too long.
pub(crate) fn from_units(units: &[u16]) -> Result<JsValue, Error> {
    check_length(units.len())?;
    Ok(value::from_units(units))
}

fn check_length(length: usize) -> Result<(), Error> {
    if length > MAX_STRING_LENGTH {
        Err(heap::string_too_long())
    } else {
        Ok(())
    }
}

/// The first match of `needle` at or after `from`, in linear time
/// (Knuth-Morris-Pratt), so that no search is quadratic.
fn find(haystack: &[u16], needle: &[u16], from: usize) -> Option<usize> {
    if needle.is_empty() {
        return (from <= haystack.len()).then_some(from);
    }
    if from >= haystack.len() || needle.len() > haystack.len() - from {
        return None;
    }
    let mut failure = vec![0usize; needle.len()];
    let mut length = 0;
    for index in 1..needle.len() {
        while length > 0 && needle[index] != needle[length] {
            length = failure[length - 1];
        }
        if needle[index] == needle[length] {
            length += 1;
        }
        failure[index] = length;
    }
    let mut matched = 0;
    for (index, &unit) in haystack.iter().enumerate().skip(from) {
        while matched > 0 && needle[matched] != unit {
            matched = failure[matched - 1];
        }
        if needle[matched] == unit {
            matched += 1;
        }
        if matched == needle.len() {
            return Some(index + 1 - needle.len());
        }
    }
    None
}

/// The last match of `needle` starting at or before `from`.
fn rfind(haystack: &[u16], needle: &[u16], from: usize) -> Option<usize> {
    if needle.len() > haystack.len() {
        return None;
    }
    if needle.is_empty() {
        return Some(from.min(haystack.len()));
    }
    let end = from.saturating_add(needle.len()).min(haystack.len());
    let reversed: Vec<u16> = haystack[..end].iter().rev().copied().collect();
    let needle: Vec<u16> = needle.iter().rev().copied().collect();
    find(&reversed, &needle, 0).map(|position| end - position - needle.len())
}

/// `this` as a string value in either form, after `RequireObjectCoercible`.
fn this_string(cx: &Args<'_>, builtin: Builtin) -> Result<JsValue, Error> {
    match &cx.this {
        JsValue::Undefined | JsValue::Null => Err(type_error(format!(
            "String.prototype.{} called on null or undefined",
            builtin.name()
        ))),
        this => value::to_string_value(this),
    }
}

pub(super) fn call(builtin: Builtin, mut cx: Args<'_>) -> Result<JsValue, Error> {
    match builtin {
        Builtin::StringConstructor => {
            if cx.args.is_empty() {
                return Ok(JsValue::string(""));
            }
            let value = cx.arg(0);
            // The one conversion of a symbol to a string that is allowed.
            if let JsValue::Symbol(symbol) = &value {
                return Ok(JsValue::String(Arc::from(symbol.descriptive())));
            }
            return super::convert::to_string_value(cx.invoke, &value);
        }
        Builtin::StringFromCharCode => {
            let mut code_units = Vec::with_capacity(cx.args.len());
            for arg in &cx.args {
                code_units.push(to_uint16(value::to_number(arg)?));
            }
            return from_units(&code_units);
        }
        Builtin::EncodeUri | Builtin::EncodeUriComponent => {
            let value = cx.arg(0);
            let string = super::convert::to_string_value(cx.invoke, &value)?;
            return encode_uri(&string, builtin == Builtin::EncodeUriComponent);
        }
        Builtin::StringToString | Builtin::StringValueOf => {
            return match &cx.this {
                this @ (JsValue::String(_) | JsValue::IllFormed(_)) => Ok(this.clone()),
                _ => Err(type_error(format!(
                    "String.prototype.{} requires that 'this' be a String",
                    builtin.name()
                ))),
            };
        }
        _ => {}
    }
    // Given a regular expression, `replace`, `replaceAll` and `split` are
    // its methods.
    if let Some(result) = super::regexp::string_method(builtin, &mut cx)? {
        return Ok(result);
    }
    let string = this_string(&cx, builtin)?;
    match builtin {
        Builtin::StringToLowerCase => Ok(JsValue::String(Arc::from(
            value::to_js_string(&string)?.to_lowercase(),
        ))),
        Builtin::StringToUpperCase => Ok(JsValue::String(Arc::from(
            value::to_js_string(&string)?.to_uppercase(),
        ))),
        Builtin::StringTrim | Builtin::StringTrimStart | Builtin::StringTrimEnd => {
            if let JsValue::String(text) = &string {
                return Ok(JsValue::string(match builtin {
                    Builtin::StringTrim => text.trim_matches(is_js_whitespace),
                    Builtin::StringTrimStart => text.trim_start_matches(is_js_whitespace),
                    _ => text.trim_end_matches(is_js_whitespace),
                }));
            }
            // White space is in the Basic Multilingual Plane: each of its
            // characters is one code unit, never a surrogate.
            let units = units_of(&string);
            let space = |unit: &u16| char::from_u32(u32::from(*unit)).is_some_and(is_js_whitespace);
            let start = match builtin {
                Builtin::StringTrimEnd => 0,
                _ => units
                    .iter()
                    .position(|unit| !space(unit))
                    .unwrap_or(units.len()),
            };
            let end = match builtin {
                Builtin::StringTrimStart => units.len(),
                _ => units
                    .iter()
                    .rposition(|unit| !space(unit))
                    .map_or(start, |end| end + 1),
            };
            from_units(&units[start..end.max(start)])
        }
        Builtin::StringConcat => {
            // UTF-8 while every part is well-formed, code units after.
            let mut text = match &string {
                JsValue::String(text) => Some(text.to_string()),
                _ => None,
            };
            let mut units: Vec<u16> = Vec::new();
            let mut bytes = 0;
            if text.is_none() {
                units = units_of(&string).into_owned();
                bytes = value::wtf8_length(&units);
            }
            for arg in &cx.args {
                let part = value::to_string_value(arg)?;
                if let (Some(out), JsValue::String(part)) = (&mut text, &part) {
                    out.push_str(part);
                    check_length(out.len())?;
                    continue;
                }
                if let Some(out) = text.take() {
                    bytes = out.len();
                    units = out.encode_utf16().collect();
                }
                let part = units_of(&part);
                // Halves that pair across parts take fewer bytes: this
                // bound is above the length.
                bytes += value::wtf8_length(&part);
                check_length(bytes)?;
                units.extend_from_slice(&part);
            }
            match text {
                Some(out) => Ok(JsValue::String(Arc::from(out))),
                None => from_units(&units),
            }
        }
        Builtin::StringRepeat => {
            let count = to_integer(&cx.arg(0))?;
            if count < 0.0 || count.is_infinite() {
                return Err(range_error(format!(
                    "Invalid count value: {}",
                    number_to_string(count)
                )));
            }
            match &string {
                JsValue::String(text) => {
                    if text.is_empty() || count == 0.0 {
                        return Ok(JsValue::string(""));
                    }
                    if count * text.len() as f64 > MAX_STRING_LENGTH as f64 {
                        return Err(heap::string_too_long());
                    }
                    Ok(JsValue::String(Arc::from(text.repeat(count as usize))))
                }
                _ => {
                    let units = units_of(&string);
                    if count == 0.0 {
                        return Ok(JsValue::string(""));
                    }
                    if count * value::wtf8_length(&units) as f64 > MAX_STRING_LENGTH as f64 {
                        return Err(heap::string_too_long());
                    }
                    // The halves at the ends may pair across copies.
                    from_units(&units.repeat(count as usize))
                }
            }
        }
        Builtin::StringReplace | Builtin::StringReplaceAll => {
            replace(&mut cx, &string, builtin == Builtin::StringReplaceAll)
        }
        Builtin::StringIsWellFormed => Ok(JsValue::Boolean(matches!(string, JsValue::String(_)))),
        Builtin::StringToWellFormed => match &string {
            JsValue::IllFormed(units) => {
                Ok(JsValue::String(Arc::from(String::from_utf16_lossy(units))))
            }
            _ => Ok(string),
        },
        _ => {
            let code_units = units_of(&string);
            unit_method(builtin, &cx, &code_units)
        }
    }
}

/// The methods that index the string by code units.
fn unit_method(builtin: Builtin, cx: &Args<'_>, text: &[u16]) -> Result<JsValue, Error> {
    let length = text.len();
    let search = || -> Result<Vec<u16>, Error> { to_units(&cx.arg(0)) };
    Ok(match builtin {
        Builtin::StringAt => {
            let relative = to_integer(&cx.arg(0))?;
            let index = if relative < 0.0 {
                length as f64 + relative
            } else {
                relative
            };
            if index < 0.0 || index >= length as f64 {
                JsValue::Undefined
            } else {
                from_units(&text[index as usize..=index as usize])?
            }
        }
        Builtin::StringCharAt => {
            let index = to_integer(&cx.arg(0))?;
            if index < 0.0 || index >= length as f64 {
                JsValue::string("")
            } else {
                from_units(&text[index as usize..=index as usize])?
            }
        }
        Builtin::StringCharCodeAt => {
            let index = to_integer(&cx.arg(0))?;
            if index < 0.0 || index >= length as f64 {
                JsValue::Number(f64::NAN)
            } else {
                JsValue::Number(f64::from(text[index as usize]))
            }
        }
        Builtin::StringCodePointAt => {
            let index = to_integer(&cx.arg(0))?;
            if index < 0.0 || index >= length as f64 {
                JsValue::Undefined
            } else {
                let index = index as usize;
                let first = text[index];
                let code = match text.get(index + 1) {
                    Some(&second)
                        if (0xd800..0xdc00).contains(&first)
                            && (0xdc00..0xe000).contains(&second) =>
                    {
                        0x10000 + ((u32::from(first) - 0xd800) << 10) + (u32::from(second) - 0xdc00)
                    }
                    _ => u32::from(first),
                };
                JsValue::Number(f64::from(code))
            }
        }
        Builtin::StringIndexOf => {
            let needle = search()?;
            let from = clamp(to_integer(&cx.arg(1))?, length);
            JsValue::Number(find(text, &needle, from).map_or(-1.0, |index| index as f64))
        }
        Builtin::StringLastIndexOf => {
            let needle = search()?;
            let position = value::to_number(&cx.arg(1))?;
            let from = if position.is_nan() {
                length
            } else {
                clamp(position.trunc(), length)
            };
            JsValue::Number(rfind(text, &needle, from).map_or(-1.0, |index| index as f64))
        }
        Builtin::StringIncludes => {
            let needle = search()?;
            let from = clamp(to_integer(&cx.arg(1))?, length);
            JsValue::Boolean(find(text, &needle, from).is_some())
        }
        Builtin::StringStartsWith => {
            let needle = search()?;
            let start = clamp(to_integer(&cx.arg(1))?, length);
            JsValue::Boolean(text[start..].starts_with(&needle))
        }
        Builtin::StringEndsWith => {
            let needle = search()?;
            let end = match cx.arg(1) {
                JsValue::Undefined => length,
                end => clamp(to_integer(&end)?, length),
            };
            JsValue::Boolean(text[..end].ends_with(&needle))
        }
        Builtin::StringSlice => {
            let start = relative_index(&cx.arg(0), length, 0)?;
            let end = relative_index(&cx.arg(1), length, length)?;
            from_units(if start < end { &text[start..end] } else { &[] })?
        }
        Builtin::StringSubstring => {
            let start = clamp(to_integer(&cx.arg(0))?, length);
            let end = match cx.arg(1) {
                JsValue::Undefined => length,
                end => clamp(to_integer(&end)?, length),
            };
            let (from, to) = if start <= end {
                (start, end)
            } else {
                (end, start)
            };
            from_units(&text[from..to])?
        }
        Builtin::StringSubstr => {
            let start = relative_index(&cx.arg(0), length, 0)?;
            let count = match cx.arg(1) {
                JsValue::Undefined => length as f64,
                count => to_integer(&count)?,
            };
            let end = (start as f64 + count.max(0.0)).min(length as f64) as usize;
            from_units(if start < end { &text[start..end] } else { &[] })?
        }
        Builtin::StringPadStart | Builtin::StringPadEnd => {
            let max = value::to_number(&cx.arg(0))?;
            let max = if max.is_nan() || max <= 0.0 {
                0.0
            } else {
                max.trunc()
            };
            if max <= length as f64 {
                return from_units(text);
            }
            let filler = match cx.arg(1) {
                JsValue::Undefined => vec![u16::from(b' ')],
                filler => to_units(&filler)?,
            };
            if filler.is_empty() {
                return from_units(text);
            }
            if max > MAX_STRING_LENGTH as f64 {
                return Err(heap::string_too_long());
            }
            let fill_length = max as usize - length;
            let fill: Vec<u16> = filler.iter().copied().cycle().take(fill_length).collect();
            let mut out = Vec::with_capacity(max as usize);
            if builtin == Builtin::StringPadStart {
                out.extend_from_slice(&fill);
                out.extend_from_slice(text);
            } else {
                out.extend_from_slice(text);
                out.extend_from_slice(&fill);
            }
            from_units(&out)?
        }
        Builtin::StringSplit => split(cx, text)?,
        _ => return Err(Error::new(ErrorKind::Internal, "not a string method")),
    })
}

/// `encodeURI` and `encodeURIComponent` (the standard's `Encode`): every
/// code point outside the unescaped set as the `%XX` of its UTF-8 bytes; a
/// lone surrogate throws.
fn encode_uri(string: &JsValue, component: bool) -> Result<JsValue, Error> {
    use std::fmt::Write as _;
    let unescaped = |ch: char| {
        ch.is_ascii_alphanumeric()
            || "-_.!~*'()".contains(ch)
            || (!component && ";/?:@&=+$,#".contains(ch))
    };
    let units = units_of(string);
    let mut out = String::with_capacity(units.len());
    for piece in char::decode_utf16(units.iter().copied()) {
        let Ok(ch) = piece else {
            return Err(Error::new(ErrorKind::Uncaught, "URIError: URI malformed"));
        };
        if unescaped(ch) {
            out.push(ch);
            continue;
        }
        for byte in ch.encode_utf8(&mut [0; 4]).bytes() {
            let _ = write!(out, "%{byte:02X}");
        }
        check_length(out.len())?;
    }
    Ok(JsValue::String(Arc::from(out)))
}

/// An integer position clamped to `0..=length`.
fn clamp(position: f64, length: usize) -> usize {
    position.max(0.0).min(length as f64) as usize
}

/// `ToUint16`.
fn to_uint16(number: f64) -> u16 {
    if !number.is_finite() {
        return 0;
    }
    (number.trunc().rem_euclid(65536.0)) as u16
}

fn split(cx: &Args<'_>, text: &[u16]) -> Result<JsValue, Error> {
    let limit = match cx.arg(1) {
        JsValue::Undefined => u32::MAX,
        limit => {
            let number = value::to_number(&limit)?;
            if number.is_finite() {
                number.trunc().rem_euclid(4_294_967_296.0) as u32
            } else {
                0
            }
        }
    };
    let separator = cx.arg(0);
    if matches!(separator, JsValue::Undefined) {
        let whole = from_units(text)?;
        let parts = if limit == 0 { Vec::new() } else { vec![whole] };
        return Ok(JsValue::Object(heap::new_array(parts)?));
    }
    let separator = to_units(&separator)?;
    let mut parts = Vec::new();
    if limit == 0 {
        return Ok(JsValue::Object(heap::new_array(parts)?));
    }
    if separator.is_empty() {
        if text.len().min(limit as usize) > MAX_ARRAY_LENGTH {
            return Err(Error::new(ErrorKind::Limit, "an array grew too long"));
        }
        for unit in text.iter().take(limit as usize) {
            parts.push(from_units(std::slice::from_ref(unit))?);
        }
        return Ok(JsValue::Object(heap::new_array(parts)?));
    }
    let mut start = 0;
    while let Some(found) = find(text, &separator, start) {
        if found + separator.len() > text.len() {
            break;
        }
        parts.push(from_units(&text[start..found])?);
        if parts.len() > MAX_ARRAY_LENGTH {
            return Err(Error::new(ErrorKind::Limit, "an array grew too long"));
        }
        if parts.len() as u32 >= limit {
            return Ok(JsValue::Object(heap::new_array(parts)?));
        }
        start = found + separator.len();
    }
    parts.push(from_units(&text[start..])?);
    Ok(JsValue::Object(heap::new_array(parts)?))
}

/// `replace` and `replaceAll` with a string pattern.
fn replace(cx: &mut Args<'_>, string: &JsValue, all: bool) -> Result<JsValue, Error> {
    let pattern = cx.arg(0);
    if pattern.as_object().is_some() && !matches!(pattern, JsValue::Function(_)) {
        let is_array = heap::is_array(&pattern);
        if !is_array {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "replacing with an object pattern is not supported yet",
            ));
        }
    }
    let pattern = to_units(&pattern)?;
    let replacement = cx.arg(1);
    let replacement_text = match &replacement {
        JsValue::Function(_) => None,
        other => Some(to_units(other)?),
    };
    let haystack = units_of(string);
    let mut positions = Vec::new();
    let mut from = 0;
    while let Some(found) = find(&haystack, &pattern, from) {
        positions.push(found);
        if !all {
            break;
        }
        from = found + pattern.len().max(1);
        if from > haystack.len() {
            break;
        }
    }
    let mut out: Vec<u16> = Vec::with_capacity(haystack.len());
    let mut end = 0;
    for position in positions {
        out.extend_from_slice(&haystack[end..position]);
        let matched = &haystack[position..position + pattern.len()];
        match &replacement_text {
            Some(template) => substitute(&mut out, template, matched, &haystack, position),
            None => {
                let args = vec![
                    from_units(matched)?,
                    JsValue::Number(position as f64),
                    string.clone(),
                ];
                let result = cx.call(&replacement, JsValue::Undefined, args)?;
                out.extend_from_slice(&to_units(&result)?);
            }
        }
        check_length(out.len())?;
        end = position + pattern.len();
    }
    out.extend_from_slice(&haystack[end..]);
    from_units(&out)
}

/// `GetSubstitution` without captures: `$$`, `$&`, `` $` `` and `$'`; any
/// other `$` stays as written.
fn substitute(
    out: &mut Vec<u16>,
    template: &[u16],
    matched: &[u16],
    text: &[u16],
    position: usize,
) {
    let mut index = 0;
    while index < template.len() {
        let unit = template[index];
        if unit == u16::from(b'$') && index + 1 < template.len() {
            match template[index + 1] {
                next if next == u16::from(b'$') => {
                    out.push(next);
                    index += 2;
                    continue;
                }
                next if next == u16::from(b'&') => {
                    out.extend_from_slice(matched);
                    index += 2;
                    continue;
                }
                next if next == u16::from(b'`') => {
                    out.extend_from_slice(&text[..position]);
                    index += 2;
                    continue;
                }
                next if next == u16::from(b'\'') => {
                    out.extend_from_slice(&text[(position + matched.len()).min(text.len())..]);
                    index += 2;
                    continue;
                }
                _ => {}
            }
        }
        out.push(unit);
        index += 1;
    }
}
