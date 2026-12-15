// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `JSON.parse` and `JSON.stringify`, with V8's error messages.

use std::sync::Arc;

use super::{Args, Builtin, index_key, to_integer, type_error, unsupported};
use crate::heap::{self, MAX_STRING_LENGTH, ObjectRef, PropertyKey};
use crate::number::number_to_string;
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind};

/// Deepest nesting either direction accepts.
const MAX_DEPTH: usize = 1_000;

pub(super) fn call(builtin: Builtin, mut cx: Args<'_>) -> Result<JsValue, Error> {
    match builtin {
        Builtin::JsonParse => {
            let text = value::to_js_string(&cx.arg(0))?;
            let value = Parser {
                text: &text,
                bytes: text.as_bytes(),
                pos: 0,
                depth: 0,
            }
            .parse()?;
            let reviver = cx.arg(1);
            if matches!(reviver, JsValue::Function(_)) {
                let root = JsValue::Object(heap::new_object(vec![(Arc::from(""), value)])?);
                return internalize(
                    &mut cx,
                    &reviver,
                    &root,
                    PropertyKey::Name(Arc::from("")),
                    0,
                );
            }
            Ok(value)
        }
        Builtin::JsonStringify => stringify(&mut cx),
        _ => Err(Error::new(ErrorKind::Internal, "not a JSON function")),
    }
}

fn syntax_error(message: String) -> Error {
    Error::new(ErrorKind::Uncaught, format!("SyntaxError: {message}"))
}

fn too_deep() -> Error {
    Error::new(ErrorKind::Limit, "JSON is nested too deeply")
}

struct Parser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl Parser<'_> {
    /// The position V8 reports: in UTF-16 code units.
    fn position(&self, pos: usize) -> usize {
        self.text[..pos.min(self.text.len())].encode_utf16().count()
    }

    fn at(&self, message: &str, pos: usize) -> Error {
        let before = &self.text[..pos.min(self.text.len())];
        let line = before.matches('\n').count() + 1;
        let column = before
            .rsplit('\n')
            .next()
            .map_or(0, |line| line.encode_utf16().count())
            + 1;
        syntax_error(format!(
            "{message} in JSON at position {} (line {line} column {column})",
            self.position(pos)
        ))
    }

    /// Text after the value; V8 words this one without "in JSON".
    fn after_end(&self, pos: usize) -> Error {
        let before = &self.text[..pos.min(self.text.len())];
        let line = before.matches('\n').count() + 1;
        let column = before
            .rsplit('\n')
            .next()
            .map_or(0, |line| line.encode_utf16().count())
            + 1;
        syntax_error(format!(
            "Unexpected non-whitespace character after JSON at position {} (line {line} column {column})",
            self.position(pos)
        ))
    }

    fn end(&self) -> Error {
        syntax_error("Unexpected end of JSON input".to_owned())
    }

    /// `Unexpected token`, with the source or ten characters around.
    fn unexpected(&self, pos: usize) -> Error {
        if pos >= self.bytes.len() {
            return self.end();
        }
        let token = self.text[pos..].chars().next().unwrap_or(' ');
        let source: Vec<char> = self.text.chars().collect();
        let index = self.text[..pos].chars().count();
        let length = source.len();
        let slice =
            |from: usize, to: usize| source[from..to.min(length)].iter().collect::<String>();
        let context = if length <= 21 {
            format!("\"{}\"", self.text)
        } else if index < 10 {
            format!("\"{}\"...", slice(0, index + 10))
        } else if index >= length - 10 {
            format!("...\"{}\"", slice(index - 10, length))
        } else {
            format!("...\"{}\"...", slice(index - 10, index + 10))
        };
        syntax_error(format!(
            "Unexpected token '{token}', {context} is not valid JSON"
        ))
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.bytes.get(self.pos), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn parse(mut self) -> Result<JsValue, Error> {
        self.skip_whitespace();
        let value = self.value()?;
        self.skip_whitespace();
        if self.pos < self.bytes.len() {
            return Err(self.after_end(self.pos));
        }
        Ok(value)
    }

    fn value(&mut self) -> Result<JsValue, Error> {
        match self.bytes.get(self.pos) {
            None => Err(self.end()),
            Some(b'"') => self.string(),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(b'{') => self.object(),
            Some(b'[') => self.array(),
            Some(b't') => self.literal("true", JsValue::Boolean(true)),
            Some(b'f') => self.literal("false", JsValue::Boolean(false)),
            Some(b'n') => self.literal("null", JsValue::Null),
            Some(_) => Err(self.unexpected(self.pos)),
        }
    }

    fn literal(&mut self, word: &str, value: JsValue) -> Result<JsValue, Error> {
        for expected in word.bytes() {
            match self.bytes.get(self.pos) {
                None => return Err(self.end()),
                Some(&byte) if byte == expected => self.pos += 1,
                Some(_) => return Err(self.unexpected(self.pos)),
            }
        }
        Ok(value)
    }

    fn number(&mut self) -> Result<JsValue, Error> {
        let start = self.pos;
        if self.bytes[self.pos] == b'-' {
            self.pos += 1;
            if !self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                return Err(self.at("No number after minus sign", self.pos));
            }
        }
        if self.bytes[self.pos] == b'0' {
            self.pos += 1;
            if self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                return Err(self.at("Unexpected number", self.pos));
            }
        } else {
            while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                self.pos += 1;
            }
        }
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            if !self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                return Err(self.at("Unterminated fractional number", self.pos));
            }
            while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                self.pos += 1;
            }
        }
        if matches!(self.bytes.get(self.pos), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                return Err(self.at("Exponent part is missing a number", self.pos));
            }
            while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                self.pos += 1;
            }
        }
        Ok(JsValue::Number(
            self.text[start..self.pos]
                .parse::<f64>()
                .unwrap_or(f64::NAN),
        ))
    }

    fn string(&mut self) -> Result<JsValue, Error> {
        self.string_text()
    }

    /// A string literal, in either form of strings.
    fn string_text(&mut self) -> Result<JsValue, Error> {
        self.pos += 1;
        let mut units: Vec<u16> = Vec::new();
        loop {
            let Some(&byte) = self.bytes.get(self.pos) else {
                return Err(self.at("Unterminated string", self.pos));
            };
            match byte {
                b'"' => {
                    self.pos += 1;
                    break;
                }
                0..=0x1f => {
                    return Err(self.at("Bad control character in string literal", self.pos));
                }
                b'\\' => {
                    self.pos += 1;
                    let Some(&escape) = self.bytes.get(self.pos) else {
                        return Err(self.at("Unterminated string", self.pos));
                    };
                    let unit = match escape {
                        b'"' => u16::from(b'"'),
                        b'\\' => u16::from(b'\\'),
                        b'/' => u16::from(b'/'),
                        b'b' => 0x08,
                        b'f' => 0x0c,
                        b'n' => u16::from(b'\n'),
                        b'r' => u16::from(b'\r'),
                        b't' => u16::from(b'\t'),
                        b'u' => {
                            let hex = self.text.get(self.pos + 1..self.pos + 5);
                            match hex.and_then(|hex| {
                                hex.bytes()
                                    .all(|byte| byte.is_ascii_hexdigit())
                                    .then(|| u16::from_str_radix(hex, 16).ok())
                                    .flatten()
                            }) {
                                Some(unit) => {
                                    self.pos += 4;
                                    unit
                                }
                                None => {
                                    let bad = (self.pos + 1..self.pos + 5)
                                        .find(|&index| {
                                            !self
                                                .bytes
                                                .get(index)
                                                .is_some_and(u8::is_ascii_hexdigit)
                                        })
                                        .unwrap_or(self.pos);
                                    if bad >= self.bytes.len() {
                                        return Err(
                                            self.at("Unterminated string", self.bytes.len())
                                        );
                                    }
                                    return Err(self.at("Bad Unicode escape", bad));
                                }
                            }
                        }
                        _ => return Err(self.at("Bad escaped character", self.pos)),
                    };
                    units.push(unit);
                    self.pos += 1;
                }
                _ => {
                    let ch = self.text[self.pos..].chars().next().unwrap_or('\u{fffd}');
                    let mut buffer = [0u16; 2];
                    units.extend_from_slice(ch.encode_utf16(&mut buffer));
                    self.pos += ch.len_utf8();
                }
            }
        }
        Ok(value::from_units(&units))
    }

    fn enter(&mut self) -> Result<(), Error> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            Err(too_deep())
        } else {
            Ok(())
        }
    }

    fn object(&mut self) -> Result<JsValue, Error> {
        self.enter()?;
        self.pos += 1;
        let object = JsValue::Object(heap::new_object(Vec::new())?);
        self.skip_whitespace();
        if self.bytes.get(self.pos) == Some(&b'}') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(object);
        }
        if self.bytes.get(self.pos) != Some(&b'"') {
            return Err(self.at("Expected property name or '}'", self.pos));
        }
        loop {
            let JsValue::String(key) = self.string_text()? else {
                return Err(unsupported(
                    "a property key with a lone surrogate is not supported yet",
                ));
            };
            self.skip_whitespace();
            if self.bytes.get(self.pos) != Some(&b':') {
                return Err(self.at("Expected ':' after property name", self.pos));
            }
            self.pos += 1;
            self.skip_whitespace();
            let value = self.value()?;
            heap::define(&object, PropertyKey::from_name(key), value)?;
            self.skip_whitespace();
            match self.bytes.get(self.pos) {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_whitespace();
                    if self.bytes.get(self.pos) != Some(&b'"') {
                        return Err(self.at("Expected double-quoted property name", self.pos));
                    }
                }
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(self.at("Expected ',' or '}' after property value", self.pos)),
            }
        }
        self.depth -= 1;
        Ok(object)
    }

    fn array(&mut self) -> Result<JsValue, Error> {
        self.enter()?;
        self.pos += 1;
        let mut values = Vec::new();
        self.skip_whitespace();
        if self.bytes.get(self.pos) == Some(&b']') {
            self.pos += 1;
        } else {
            loop {
                self.skip_whitespace();
                values.push(self.value()?);
                self.skip_whitespace();
                match self.bytes.get(self.pos) {
                    Some(b',') => self.pos += 1,
                    Some(b']') => {
                        self.pos += 1;
                        break;
                    }
                    _ => {
                        return Err(self.at("Expected ',' or ']' after array element", self.pos));
                    }
                }
            }
        }
        self.depth -= 1;
        Ok(JsValue::Object(heap::new_array(values)?))
    }
}

/// `InternalizeJSONProperty`: calls the reviver from the leaves up.
fn internalize(
    cx: &mut Args<'_>,
    reviver: &JsValue,
    holder: &JsValue,
    key: PropertyKey,
    depth: usize,
) -> Result<JsValue, Error> {
    if depth > MAX_DEPTH {
        return Err(too_deep());
    }
    cx.nest()?;
    let result = internalize_inner(cx, reviver, holder, key, depth);
    cx.unnest();
    result
}

fn internalize_inner(
    cx: &mut Args<'_>,
    reviver: &JsValue,
    holder: &JsValue,
    key: PropertyKey,
    depth: usize,
) -> Result<JsValue, Error> {
    let value = cx.get(holder, &key)?;
    if let JsValue::Object(object) = &value {
        let keys: Vec<PropertyKey> = if heap::is_array(&value) {
            (0..heap::array_length(object)).map(index_key).collect()
        } else {
            heap::own_keys(object)?
                .into_iter()
                .map(PropertyKey::from_name)
                .collect()
        };
        for child in keys {
            let revived = internalize(cx, reviver, &value, child.clone(), depth + 1)?;
            if matches!(revived, JsValue::Undefined) {
                heap::delete(object, &child)?;
            } else {
                heap::define(&value, child, revived)?;
            }
        }
    }
    let name = JsValue::String(Arc::from(key.to_string()));
    cx.call(reviver, holder.clone(), vec![name, value])
}

/// What a value serialises to, or `None` when it is skipped.
struct Stringifier<'a, 'b> {
    cx: &'a mut Args<'b>,
    replacer: Option<JsValue>,
    keys: Option<Vec<Arc<str>>>,
    gap: String,
    indent: String,
    /// The objects being serialised, each with the key it was reached by.
    stack: Vec<(PropertyKey, ObjectRef)>,
    out: String,
}

fn stringify(cx: &mut Args<'_>) -> Result<JsValue, Error> {
    let replacer = cx.arg(1);
    let mut keys = None;
    let function = match &replacer {
        JsValue::Function(_) => Some(replacer.clone()),
        JsValue::Object(list) if heap::is_array(&replacer) => {
            let mut names: Vec<Arc<str>> = Vec::new();
            for item in heap::array_values(list) {
                let name = match item {
                    JsValue::String(text) => text,
                    JsValue::IllFormed(_) => {
                        return Err(unsupported(
                            "a property key with a lone surrogate is not supported yet",
                        ));
                    }
                    JsValue::Number(_) => value::to_js_string(&item)?,
                    _ => continue,
                };
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            keys = Some(names);
            None
        }
        _ => None,
    };
    let gap = match cx.arg(2) {
        JsValue::Number(_) => {
            let count = to_integer(&cx.arg(2))?.clamp(0.0, 10.0) as usize;
            " ".repeat(count)
        }
        // The first ten code units.
        JsValue::String(text) => {
            let units: Vec<u16> = text.encode_utf16().take(10).collect();
            match value::from_units(&units) {
                JsValue::String(gap) => gap.to_string(),
                _ => return Err(value::ill_formed_unsupported()),
            }
        }
        JsValue::IllFormed(_) => return Err(value::ill_formed_unsupported()),
        _ => String::new(),
    };
    let value = cx.arg(0);
    let root = JsValue::Object(heap::new_object(vec![(Arc::from(""), value)])?);
    let mut stringifier = Stringifier {
        cx,
        replacer: function,
        keys,
        gap,
        indent: String::new(),
        stack: Vec::new(),
        out: String::new(),
    };
    if stringifier.property(&root, PropertyKey::Name(Arc::from("")))? {
        Ok(JsValue::String(Arc::from(stringifier.out)))
    } else {
        Ok(JsValue::Undefined)
    }
}

impl Stringifier<'_, '_> {
    fn check(&self) -> Result<(), Error> {
        if self.out.len() > MAX_STRING_LENGTH {
            Err(heap::string_too_long())
        } else {
            Ok(())
        }
    }

    /// `SerializeJSONProperty`; appends the text and returns whether there
    /// was one.
    fn property(&mut self, holder: &JsValue, key: PropertyKey) -> Result<bool, Error> {
        let mut value = self.cx.get(holder, &key)?;
        if value.as_object().is_some() {
            let to_json = self
                .cx
                .get(&value, &PropertyKey::Name(Arc::from("toJSON")))?;
            if matches!(to_json, JsValue::Function(_)) {
                let name = JsValue::String(Arc::from(key.to_string()));
                value = self.cx.call(&to_json, value.clone(), vec![name])?;
            }
        }
        if let Some(replacer) = self.replacer.clone() {
            let name = JsValue::String(Arc::from(key.to_string()));
            value = self.cx.call(&replacer, holder.clone(), vec![name, value])?;
        }
        match &value {
            JsValue::Null => self.out.push_str("null"),
            JsValue::Boolean(true) => self.out.push_str("true"),
            JsValue::Boolean(false) => self.out.push_str("false"),
            JsValue::String(text) => quote(&mut self.out, text),
            JsValue::IllFormed(units) => quote_units(&mut self.out, units),
            JsValue::Number(number) => {
                if number.is_finite() {
                    self.out.push_str(&number_to_string(*number));
                } else {
                    self.out.push_str("null");
                }
            }
            JsValue::Object(object) => {
                if let Some(start) = self
                    .stack
                    .iter()
                    .position(|(_, other)| other.ptr_eq(object))
                {
                    return Err(self.circular(start, key));
                }
                if self.stack.len() >= MAX_DEPTH {
                    return Err(too_deep());
                }
                // `toJSON` and the replacer may call back into the script:
                // the recursion shares the interpreter's depth budget.
                self.cx.nest()?;
                self.stack.push((key, object.clone()));
                let result = if heap::is_array(&value) {
                    self.array(&value, object)
                } else {
                    self.object(&value, object)
                };
                self.stack.pop();
                self.cx.unnest();
                result?;
            }
            JsValue::Undefined | JsValue::Function(_) | JsValue::Symbol(_) => return Ok(false),
        }
        self.check()?;
        Ok(true)
    }

    fn object(&mut self, value: &JsValue, object: &ObjectRef) -> Result<(), Error> {
        let keys = match &self.keys {
            Some(keys) => keys.clone(),
            None => heap::own_keys(object)?,
        };
        let stepback = self.indent.clone();
        self.indent.push_str(&self.gap);
        self.out.push('{');
        let mut first = true;
        for key in keys {
            let mark = self.out.len();
            if !first {
                self.out.push(',');
            }
            if !self.gap.is_empty() {
                self.out.push('\n');
                self.out.push_str(&self.indent);
            }
            quote(&mut self.out, &key);
            self.out.push(':');
            if !self.gap.is_empty() {
                self.out.push(' ');
            }
            if self.property(value, PropertyKey::from_name(key))? {
                first = false;
            } else {
                self.out.truncate(mark);
            }
        }
        if !first && !self.gap.is_empty() {
            self.out.push('\n');
            self.out.push_str(&stepback);
        }
        self.out.push('}');
        self.indent = stepback;
        Ok(())
    }

    fn array(&mut self, value: &JsValue, object: &ObjectRef) -> Result<(), Error> {
        let length = heap::array_length(object);
        let stepback = self.indent.clone();
        self.indent.push_str(&self.gap);
        self.out.push('[');
        for index in 0..length {
            if index > 0 {
                self.out.push(',');
            }
            if !self.gap.is_empty() {
                self.out.push('\n');
                self.out.push_str(&self.indent);
            }
            if !self.property(value, index_key(index))? {
                self.out.push_str("null");
            }
        }
        if length > 0 && !self.gap.is_empty() {
            self.out.push('\n');
            self.out.push_str(&stepback);
        }
        self.out.push(']');
        self.indent = stepback;
        Ok(())
    }

    /// V8's description of a cycle: where it starts, the first two links,
    /// an ellipsis, the last link, and the key that closes it.
    fn circular(&self, start: usize, closing: PropertyKey) -> Error {
        let constructor = |object: &ObjectRef| {
            if heap::is_array(&JsValue::Object(object.clone())) {
                "Array"
            } else {
                "Object"
            }
        };
        let describe = |key: &PropertyKey| match key {
            PropertyKey::Index(index) => format!("index {index}"),
            PropertyKey::Name(name) => format!("property '{name}'"),
            // JSON never follows a symbol key.
            PropertyKey::Symbol(symbol) => format!("property '{}'", symbol.descriptive()),
        };
        let mut message = format!(
            "Converting circular structure to JSON\n    --> starting at object with constructor '{}'",
            constructor(&self.stack[start].1)
        );
        let line = |(key, object): &(PropertyKey, ObjectRef)| {
            format!(
                "\n    |     {} -> object with constructor '{}'",
                describe(key),
                constructor(object)
            )
        };
        let prefix_end = self.stack.len().min(start + 3);
        for entry in &self.stack[start + 1..prefix_end] {
            message.push_str(&line(entry));
        }
        if self.stack.len() > prefix_end + 1 {
            message.push_str("\n    |     ...");
        }
        let postfix_start = prefix_end.max(self.stack.len().saturating_sub(1));
        for entry in &self.stack[postfix_start..] {
            message.push_str(&line(entry));
        }
        message.push_str(&format!(
            "\n    --- {} closes the circle",
            describe(&closing)
        ));
        type_error(message)
    }
}

/// `QuoteJSONString`.
pub(super) fn quote(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        quote_char(out, ch);
    }
    out.push('"');
}

/// `QuoteJSONString` of a string with a lone surrogate: well-formed JSON
/// writes each lone surrogate as an escape (`\ud801`).
pub(super) fn quote_units(out: &mut String, units: &[u16]) {
    out.push('"');
    for piece in char::decode_utf16(units.iter().copied()) {
        match piece {
            Ok(ch) => quote_char(out, ch),
            Err(lone) => out.push_str(&format!("\\u{:04x}", lone.unpaired_surrogate())),
        }
    }
    out.push('"');
}

fn quote_char(out: &mut String, ch: char) {
    match ch {
        '"' => out.push_str("\\\""),
        '\\' => out.push_str("\\\\"),
        '\u{8}' => out.push_str("\\b"),
        '\u{c}' => out.push_str("\\f"),
        '\n' => out.push_str("\\n"),
        '\r' => out.push_str("\\r"),
        '\t' => out.push_str("\\t"),
        ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
        ch => out.push(ch),
    }
}
