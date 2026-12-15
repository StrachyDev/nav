// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `console.log` and its siblings.
//!
//! The format of the output is left to the host by the Console standard;
//! this one follows Node.js's `util.format` and `util.inspect` with their
//! default options for the values the engine has: strings printed as they
//! are, other values inspected, objects on one line when they fit in 80
//! columns, long arrays of short values in columns, nesting deeper than two
//! levels shortened, cycles marked.

use std::fmt::Write as _;
use std::sync::Arc;

use super::iterator::Kind;
use super::{Args, Builtin, Global, Settled, collection, unsupported};
use crate::heap::{self, Internal, IterSource, ObjectRef, PropertyKey};
use crate::number::number_to_string;
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind};

/// Width under which an object stays on one line.
const BREAK_LENGTH: usize = 80;
/// Nesting shown before `[Object]`.
const DEPTH: usize = 2;
/// Elements shown before `... more items`.
const MAX_ARRAY_LENGTH: usize = 100;

pub(super) fn call(builtin: Builtin, mut cx: Args<'_>) -> Result<JsValue, Error> {
    match builtin {
        Builtin::ConsoleLog
        | Builtin::ConsoleInfo
        | Builtin::ConsoleWarn
        | Builtin::ConsoleError
        | Builtin::ConsoleDebug => {
            collection::take_shown();
            let line = format_arguments(&cx.args)?;
            // Showing a map goes through its tombstones too.
            cx.charge(collection::take_shown())?;
            heap::print(line)?;
            Ok(JsValue::Undefined)
        }
        _ => Err(Error::new(ErrorKind::Internal, "not a console function")),
    }
}

/// `util.format`: a first string argument may hold `%s`, `%d`, `%i`, `%f`,
/// `%o`, `%O`, `%j`, `%c` and `%%`; the remaining arguments follow,
/// separated by spaces.
fn format_arguments(args: &[JsValue]) -> Result<String, Error> {
    let mut out = String::new();
    let mut rest = args;
    if let Some(JsValue::IllFormed(format)) = args.first()
        && args.len() > 1
        && format.contains(&u16::from(b'%'))
    {
        return Err(unsupported(
            "a format string with a lone surrogate is not supported yet",
        ));
    }
    if let Some(JsValue::String(format)) = args.first()
        && args.len() > 1
    {
        rest = &args[1..];
        let mut chars = format.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch != '%' {
                out.push(ch);
                continue;
            }
            let Some(&spec) = chars.peek() else {
                out.push('%');
                break;
            };
            if spec == '%' {
                chars.next();
                out.push('%');
                continue;
            }
            if !matches!(spec, 's' | 'd' | 'i' | 'f' | 'o' | 'O' | 'j' | 'c') {
                out.push('%');
                continue;
            }
            let Some((arg, remaining)) = rest.split_first() else {
                out.push('%');
                continue;
            };
            chars.next();
            rest = remaining;
            // `%s` inspects with a depth of 0, `%j` gives JSON, `%o` shows
            // hidden properties four levels deep.
            if matches!(spec, 's' | 'j' | 'o') && collection::is_keyed(arg) {
                return Err(unsupported(format!(
                    "`%{spec}` of a Map, a Set or an iterator is not supported yet"
                )));
            }
            // A date: `%s` and `%o` inspect it, `%d` is its time value, `%i`
            // and `%f` parse its `toString`, which starts with a letter, and
            // `%j` is its `toJSON`. Only for a date without properties of
            // its own, which could change its conversions or its display at
            // other depths.
            if let Some((object, time)) = super::date::date_value(arg)
                && matches!(spec, 's' | 'd' | 'i' | 'f' | 'j' | 'o')
            {
                if !heap::own_property_names(&object)?.is_empty() {
                    return Err(unsupported(format!(
                        "`%{spec}` of a Date with properties of its own is not supported yet"
                    )));
                }
                match spec {
                    'd' => out.push_str(&number_text(time)),
                    'i' | 'f' => out.push_str("NaN"),
                    'j' if time.is_nan() => out.push_str("null"),
                    'j' => {
                        let _ = write!(out, "\"{}\"", super::date::iso_text(time));
                    }
                    _ => out.push_str(&inspect_value(arg)?),
                }
                continue;
            }
            match spec {
                's' => match arg {
                    JsValue::String(text) => out.push_str(text),
                    JsValue::IllFormed(units) => out.push_str(&written(units)),
                    JsValue::Object(_) | JsValue::Function(_) => {
                        out.push_str(&inspect_value(arg)?);
                    }
                    other => out.push_str(&primitive(other, false)),
                },
                'd' | 'i' => match arg {
                    JsValue::Object(_) | JsValue::Function(_) | JsValue::Symbol(_) => {
                        out.push_str("NaN");
                    }
                    other => {
                        let number = value::to_number(other)?;
                        let number = if spec == 'i' { number.trunc() } else { number };
                        out.push_str(&number_text(number));
                    }
                },
                'f' => match arg {
                    JsValue::Symbol(_) => out.push_str("NaN"),
                    other => out.push_str(&number_text(value::to_number(other)?)),
                },
                // `JSON.stringify`, `undefined` when it gives nothing.
                'j' => match arg {
                    JsValue::Undefined | JsValue::Function(_) | JsValue::Symbol(_) => {
                        out.push_str("undefined");
                    }
                    JsValue::Null => out.push_str("null"),
                    JsValue::Boolean(boolean) => out.push_str(&boolean.to_string()),
                    JsValue::Number(number) if number.is_finite() => {
                        out.push_str(&number_to_string(*number));
                    }
                    JsValue::Number(_) => out.push_str("null"),
                    JsValue::String(text) => super::json::quote(&mut out, text),
                    JsValue::IllFormed(units) => super::json::quote_units(&mut out, units),
                    JsValue::Object(_) => {
                        return Err(unsupported("`%j` of an object is not supported yet"));
                    }
                },
                'c' => {}
                // `%o` also shows hidden properties: a regular expression's
                // `lastIndex`.
                'o' if arg.as_object().is_some_and(|object| {
                    heap::internal_kind(object) == Some(Internal::RegExp)
                }) =>
                {
                    out.push_str(&inspect_regexp_hidden(arg)?);
                }
                // `%o` also shows hidden properties; for an array, its length.
                'o' if heap::is_array(arg) => {
                    let mut shown = inspect_value(arg)?;
                    if let JsValue::Object(object) = arg
                        && let Some(stripped) = shown.strip_suffix(" ]")
                    {
                        let length = heap::array_length(object);
                        shown = if length == 0 {
                            "[ [length]: 0 ]".to_owned()
                        } else {
                            format!("{stripped}, [length]: {length} ]")
                        };
                    }
                    out.push_str(&shown);
                }
                _ => out.push_str(&inspect_value(arg)?),
            }
        }
        if !rest.is_empty() {
            out.push(' ');
        }
    }
    for (index, arg) in rest.iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        match arg {
            JsValue::String(text) => out.push_str(text),
            JsValue::IllFormed(units) => out.push_str(&written(units)),
            other => out.push_str(&inspect_value(other)?),
        }
    }
    Ok(out)
}

/// A string with a lone surrogate as Node.js writes it to its output in
/// UTF-8: each lone surrogate becomes U+FFFD.
fn written(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

fn number_text(number: f64) -> String {
    if number == 0.0 && number.is_sign_negative() {
        "-0".to_owned()
    } else {
        number_to_string(number)
    }
}

/// A primitive as `util.inspect` shows it; strings quoted when nested.
fn primitive(value: &JsValue, quoted: bool) -> String {
    match value {
        JsValue::Undefined => "undefined".to_owned(),
        JsValue::Null => "null".to_owned(),
        JsValue::Boolean(boolean) => boolean.to_string(),
        JsValue::Number(number) => number_text(*number),
        JsValue::String(text) if quoted => quote(text),
        JsValue::String(text) => text.to_string(),
        JsValue::IllFormed(units) if quoted => quote_units(units),
        JsValue::IllFormed(units) => written(units),
        JsValue::Symbol(symbol) => symbol.descriptive(),
        JsValue::Object(_) | JsValue::Function(_) => String::new(),
    }
}

/// A string literal as `util.inspect` writes it: single quotes unless the
/// string holds some and no double quotes, then double quotes, then
/// backticks.
fn quote(text: &str) -> String {
    let quote = quote_for(
        text.contains('\''),
        text.contains('"'),
        text.contains('`') || text.contains("${"),
    );
    let mut out = String::new();
    out.push(quote);
    escape_into(&mut out, text, quote);
    out.push(quote);
    out
}

/// The quote `util.inspect` writes a string in, from the quotes the string
/// holds and whether it holds a backtick or `${`.
fn quote_for(single: bool, double: bool, backtick: bool) -> char {
    if !single {
        '\''
    } else if !double {
        '"'
    } else if !backtick {
        '`'
    } else {
        '\''
    }
}

/// A string with a lone surrogate as `util.inspect` writes it: like
/// [`quote`], each lone surrogate as `\ud801`.
fn quote_units(units: &[u16]) -> String {
    let has = |unit: u8| units.contains(&u16::from(unit));
    let template = units
        .windows(2)
        .any(|pair| pair == [u16::from(b'$'), u16::from(b'{')]);
    let quote = quote_for(has(b'\''), has(b'"'), has(b'`') || template);
    let mut out = String::new();
    out.push(quote);
    for piece in char::decode_utf16(units.iter().copied()) {
        match piece {
            Ok(ch) => escape_char(&mut out, ch, quote),
            Err(lone) => {
                let _ = write!(out, "\\u{:x}", lone.unpaired_surrogate());
            }
        }
    }
    out.push(quote);
    out
}

/// `text` with the escapes of `util.inspect`'s `meta` table, and `quote`
/// escaped.
fn escape_into(out: &mut String, text: &str, quote: char) {
    for ch in text.chars() {
        escape_char(out, ch, quote);
    }
}

fn escape_char(out: &mut String, ch: char, quote: char) {
    match ch {
        '\n' => out.push_str("\\n"),
        '\t' => out.push_str("\\t"),
        '\r' => out.push_str("\\r"),
        '\u{8}' => out.push_str("\\b"),
        '\u{c}' => out.push_str("\\f"),
        '\\' => out.push_str("\\\\"),
        ch if ch == quote => {
            out.push('\\');
            out.push(ch);
        }
        ch if (ch as u32) < 0x20 || (0x7f..=0x9f).contains(&(ch as u32)) => {
            let _ = write!(out, "\\x{:02X}", ch as u32);
        }
        ch => out.push(ch),
    }
}

/// A symbol key as `util.inspect` writes it: its description escaped, as
/// in a single-quoted string, without quotes.
fn symbol_key_text(symbol: &crate::value::Symbol) -> String {
    let mut out = String::new();
    escape_into(&mut out, &symbol.descriptive(), '\'');
    out
}

/// A key as `util.inspect` writes it: bare when it matches
/// `[a-zA-Z_][a-zA-Z_0-9]*`.
fn key_text(key: &str) -> String {
    let mut chars = key.chars();
    let identifier = chars
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    if identifier {
        key.to_owned()
    } else {
        quote(key)
    }
}

/// `util.inspect` of a regular expression with `showHidden`, as `%o` shows
/// it; only one without properties of its own besides `lastIndex`.
fn inspect_regexp_hidden(value: &JsValue) -> Result<String, Error> {
    let Some(object) = value.as_object() else {
        return inspect_value(value);
    };
    let names = heap::own_property_names(object)?;
    if names.len() != 1 {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "`%o` of a regular expression with properties is not supported yet",
        ));
    }
    let last_index = heap::get(value, &PropertyKey::from_name(Arc::from("lastIndex")))?;
    Ok(format!(
        "{} {{ [lastIndex]: {} }}",
        super::regexp_inspect_base(object)?,
        inspect_value(&last_index)?
    ))
}

/// `util.inspect` of any value with the default options.
fn inspect_value(value: &JsValue) -> Result<String, Error> {
    let mut inspector = Inspector {
        path: Vec::new(),
        current_depth: 0,
        circular: Vec::new(),
        indentation: 0,
    };
    inspector.value(value, 0)
}

struct Inspector {
    /// The objects being inspected, outermost first.
    path: Vec<usize>,
    /// The depth of the object expanded last, which decides whether its
    /// ancestors fit on one line.
    current_depth: usize,
    /// Objects found to be part of a cycle, with their reference number.
    circular: Vec<(usize, usize)>,
    indentation: usize,
}

fn address(object: &ObjectRef) -> usize {
    heap::address(object)
}

impl Inspector {
    fn value(&mut self, value: &JsValue, depth: usize) -> Result<String, Error> {
        let object = match value {
            JsValue::Object(object) | JsValue::Function(object) => object,
            other => return Ok(primitive(other, true)),
        };
        let id = address(object);
        if self.path.contains(&id) {
            let number = match self.circular.iter().find(|(other, _)| *other == id) {
                Some((_, number)) => *number,
                None => {
                    let number = self.circular.len() + 1;
                    self.circular.push((id, number));
                    number
                }
            };
            return Ok(format!("[Circular *{number}]"));
        }
        let symbols = heap::own_symbols(object, true);
        if !symbols.is_empty()
            && (heap::internal_kind(object).is_some()
                || heap::is_error(object)
                || heap::namespace_of(object).is_some())
        {
            return Err(unsupported(
                "showing the symbol keys of this object is not supported yet",
            ));
        }
        if let Some(text) = self.keyed(value, object, depth, id)? {
            return Ok(text);
        }
        if let Some(text) = self.iterator(value, object, depth, id)? {
            return Ok(text);
        }
        let is_array = heap::is_array(value);
        let function = matches!(value, JsValue::Function(_));
        let mut keys = heap::own_keys(object)?;
        if let Some(settled) = super::settled(object) {
            return self.promise(object, value, keys, settled, depth);
        }
        // `Promise.prototype` has its tag, and no property a script can add.
        if heap::namespace_of(object) == Some(Global::PromisePrototype) {
            return Ok("Object [Promise] {}".to_owned());
        }
        // A date shows as its ISO string or `Invalid Date`, then its own
        // properties; one whose constructor is `Object` as a plain object.
        let date_base = if heap::internal_kind(object) == Some(Internal::Date) {
            let base = super::date::inspect_base(object)?;
            if keys.is_empty()
                && let Some(base) = base
            {
                return Ok(base);
            }
            base
        } else {
            None
        };
        // A regular expression shows as `/source/flags`, then its own
        // properties unless it is too deep.
        let regexp_base = if heap::internal_kind(object) == Some(Internal::RegExp) {
            let base = super::regexp_inspect_base(object)?;
            if keys.is_empty() || depth > DEPTH {
                return Ok(base);
            }
            Some(base)
        } else {
            None
        };
        // An error shows its stack, then what its stack does not say.
        let mut hidden_cause = false;
        let mut hidden_errors = false;
        let error_base = if heap::is_error(object) {
            let (base, cause, errors) = self.error(object, &mut keys)?;
            hidden_cause = cause;
            hidden_errors = errors;
            if keys.is_empty() {
                return Ok(base);
            }
            Some(base)
        } else {
            None
        };
        let named_keys: Vec<_> = if is_array {
            keys.into_iter()
                .filter(|key| !matches!(PropertyKey::from_name(key.clone()), PropertyKey::Index(_)))
                .collect()
        } else {
            keys
        };
        let shown_as_date = date_base.is_some();
        let base = if let Some(base) = error_base.or(regexp_base).or(date_base) {
            base
        } else if function {
            heap::function_label(object)
        } else {
            heap::inspect_prefix(object).unwrap_or_default()
        };
        if function && named_keys.is_empty() && symbols.is_empty() {
            return Ok(base);
        }
        let length = if is_array {
            heap::array_length(object)
        } else {
            0
        };
        // Empty, it shows whole at any depth.
        if !function && named_keys.is_empty() && symbols.is_empty() && length == 0 {
            let empty = if is_array { "[]" } else { "{}" };
            return Ok(if base.is_empty() {
                empty.to_owned()
            } else {
                format!("{base} {empty}")
            });
        }
        if depth > DEPTH {
            return Ok(if is_array {
                "[Array]".to_owned()
            } else if function {
                base
            } else if shown_as_date {
                match heap::constructor_name(object)? {
                    Some(name) => format!("[{name}]"),
                    None => "[Date: null prototype]".to_owned(),
                }
            } else {
                "[Object]".to_owned()
            });
        }
        self.current_depth = depth;
        self.path.push(id);
        self.indentation += 2;
        let mut output = Vec::new();
        let result = (|| -> Result<(), Error> {
            if is_array {
                for index in 0..length.min(MAX_ARRAY_LENGTH) {
                    let element = heap::get(value, &super::index_key(index))?;
                    output.push(self.value(&element, depth + 1)?);
                }
            }
            for key in &named_keys {
                // An accessor is shown, never called.
                let shown = match heap::own_accessor(object, key) {
                    Some((true, true)) => "[Getter/Setter]".to_owned(),
                    Some((true, false)) => "[Getter]".to_owned(),
                    Some(_) => "[Setter]".to_owned(),
                    None => {
                        let element = heap::get(value, &PropertyKey::from_name(key.clone()))?;
                        self.value(&element, depth + 1)?
                    }
                };
                let label = if (hidden_cause && &**key == "cause")
                    || (hidden_errors && &**key == "errors")
                {
                    format!("[{key}]")
                } else {
                    key_text(key)
                };
                output.push(format!("{label}: {shown}"));
            }
            for symbol in &symbols {
                let key = heap::Key::Symbol(symbol.clone());
                let shown = match heap::own_accessor_of(object, &key) {
                    Some((true, true)) => "[Getter/Setter]".to_owned(),
                    Some((true, false)) => "[Getter]".to_owned(),
                    Some(_) => "[Setter]".to_owned(),
                    None => {
                        let element = heap::get(value, &PropertyKey::Symbol(symbol.clone()))?;
                        self.value(&element, depth + 1)?
                    }
                };
                output.push(format!("{}: {shown}", symbol_key_text(symbol)));
            }
            Ok(())
        })();
        self.indentation -= 2;
        self.path.pop();
        result?;
        let more = length.saturating_sub(MAX_ARRAY_LENGTH);
        if more > 0 {
            output.insert(
                MAX_ARRAY_LENGTH,
                format!("... {more} more item{}", if more > 1 { "s" } else { "" }),
            );
        }
        let (open, close) = if is_array { ("[", "]") } else { ("{", "}") };
        let mut text = self.reduce(
            output,
            &base,
            open,
            close,
            is_array,
            more > 0,
            value,
            length,
            depth,
        )?;
        if let Some((_, number)) = self.circular.iter().find(|(other, _)| *other == id) {
            text = format!("<ref *{number}> {text}");
        }
        Ok(text)
    }

    /// `formatError`: the stack, named after the constructor when it is not,
    /// in brackets when it has no frames, indented like its container.
    /// Removes from `keys` what the stack shows, and adds `cause` and an
    /// array of `errors`: whether each is not enumerable comes back.
    fn error(
        &self,
        object: &ObjectRef,
        keys: &mut Vec<Arc<str>>,
    ) -> Result<(String, bool, bool), Error> {
        let value = JsValue::Object(object.clone());
        let read = |name: &str| -> Result<JsValue, Error> {
            match heap::lookup(&value, &PropertyKey::Name(Arc::from(name)))? {
                heap::Found::Value(found) => Ok(found),
                heap::Found::Getter(_) if name == "stack" => heap::error_stack(object),
                heap::Found::Getter(_) => Err(Error::new(
                    ErrorKind::Unsupported,
                    "showing an error whose name or message is a getter is not supported yet",
                )),
            }
        };
        let stack = match read("stack")? {
            JsValue::Undefined | JsValue::Null => JsValue::Undefined,
            other if !value::to_boolean(&other) => JsValue::Undefined,
            other => other,
        };
        let mut stack = match stack {
            JsValue::Undefined => heap::error_to_string(object)?.to_string(),
            other => value::to_js_string(&other)?.to_string(),
        };
        let name = match read("name")? {
            JsValue::Undefined | JsValue::Null => "Error".to_owned(),
            other => value::to_js_string(&other)?.to_string(),
        };
        // `removeDuplicateErrorKeys`, against the stack as it is.
        for duplicate in ["name", "message", "stack"] {
            if let Some(index) = keys.iter().position(|key| &**key == duplicate) {
                let shown = value::to_js_string(&read(duplicate)?)?;
                if stack.contains(&*shown) {
                    keys.remove(index);
                }
            }
        }
        let mut hidden_cause = false;
        if heap::has_in(&JsValue::string("cause"), &value)?
            && !keys.iter().any(|key| &**key == "cause")
        {
            hidden_cause = heap::own_property_names(object)?
                .iter()
                .any(|key| &**key == "cause");
            keys.push(Arc::from("cause"));
        }
        // The errors an `AggregateError` gathers.
        let mut hidden_errors = false;
        let errors = match heap::lookup(&value, &PropertyKey::Name(Arc::from("errors")))? {
            heap::Found::Value(errors) => errors,
            heap::Found::Getter(_) => {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "showing an error whose errors are a getter is not supported yet",
                ));
            }
        };
        if heap::is_array(&errors) && !keys.iter().any(|key| &**key == "errors") {
            hidden_errors = heap::own_property_names(object)?
                .iter()
                .any(|key| &**key == "errors");
            keys.push(Arc::from("errors"));
        }
        let constructor = heap::constructor_name(object)?;
        stack = improve_stack(stack, constructor.as_deref(), &name);
        // Brackets around a stack without frames, after the message.
        let message = read("message")?;
        let mut position = None;
        if value::to_boolean(&message) {
            let message = value::to_js_string(&message)?;
            if let Some(found) = stack.find(&*message).filter(|found| *found > 0) {
                position = Some(found + message.len());
            }
        }
        if !stack[position.unwrap_or(0)..].contains("\n    at") {
            stack = format!("[{stack}]");
        }
        if self.indentation > 0 {
            stack = stack.replace('\n', &format!("\n{}", " ".repeat(self.indentation)));
        }
        Ok((stack, hidden_cause, hidden_errors))
    }

    /// `formatPromise`: its state, then its own properties, after the
    /// prefix `getPrefix` gives (`Promise`, or the constructor its chain
    /// names, with the tag when that differs).
    fn promise(
        &mut self,
        object: &ObjectRef,
        value: &JsValue,
        keys: Vec<Arc<str>>,
        settled: Settled,
        depth: usize,
    ) -> Result<String, Error> {
        let id = address(object);
        let constructor = heap::constructor_name(object)?;
        // `Symbol.toStringTag`, which only `Promise.prototype` defines.
        let promise_prototype = heap::global(Global::PromisePrototype)?;
        let mut tagged = false;
        let mut current = heap::prototype_of(value)?;
        for _ in 0..10_000 {
            let JsValue::Object(proto) = &current else {
                break;
            };
            if promise_prototype
                .as_object()
                .is_some_and(|prototype| prototype.ptr_eq(proto))
            {
                tagged = true;
                break;
            }
            current = heap::prototype_of(&current)?;
        }
        let tag = if tagged { "Promise" } else { "" };
        let prefix = |fallback: &str| match constructor.as_deref() {
            None if !tag.is_empty() && tag != fallback => {
                format!("[{fallback}: null prototype] [{tag}] ")
            }
            None => format!("[{fallback}: null prototype] "),
            Some(name) if !tag.is_empty() && name != tag => format!("{name} [{tag}] "),
            Some(name) => format!("{name} "),
        };
        // An object whose constructor is `Object` shows as a plain object.
        let plain = constructor.as_deref() == Some("Object");
        let open = if plain {
            if tag.is_empty() {
                "{".to_owned()
            } else {
                format!("{}{{", prefix("Object"))
            }
        } else {
            format!("{}{{", prefix("Promise"))
        };
        if plain && keys.is_empty() {
            return Ok(format!("{open}}}"));
        }
        if depth > DEPTH {
            let name = prefix("Object");
            let name = name.trim_end();
            return Ok(if constructor.is_some() {
                format!("[{name}]")
            } else {
                name.to_owned()
            });
        }
        self.current_depth = depth;
        self.path.push(id);
        self.indentation += 2;
        let mut output = Vec::new();
        let result = (|| -> Result<(), Error> {
            if !plain {
                output.push(match &settled {
                    Settled::Pending => "<pending>".to_owned(),
                    Settled::Fulfilled(result) => self.value(result, depth + 1)?,
                    Settled::Rejected(reason) => {
                        format!("<rejected> {}", self.value(reason, depth + 1)?)
                    }
                });
            }
            for key in &keys {
                let shown = match heap::own_accessor(object, key) {
                    Some((true, true)) => "[Getter/Setter]".to_owned(),
                    Some((true, false)) => "[Getter]".to_owned(),
                    Some(_) => "[Setter]".to_owned(),
                    None => {
                        let element = heap::get(value, &PropertyKey::from_name(key.clone()))?;
                        self.value(&element, depth + 1)?
                    }
                };
                output.push(format!("{}: {shown}", key_text(key)));
            }
            Ok(())
        })();
        self.indentation -= 2;
        self.path.pop();
        result?;
        let mut text = self.reduce(output, "", &open, "}", false, false, value, 0, depth)?;
        if let Some((_, number)) = self.circular.iter().find(|(other, _)| *other == id) {
            text = format!("<ref *{number}> {text}");
        }
        Ok(text)
    }

    /// `reduceToSingleString`: one line when it fits, else one entry per
    /// line, long arrays grouped in columns first.
    #[allow(clippy::too_many_arguments)]
    fn reduce(
        &self,
        mut output: Vec<String>,
        base: &str,
        open: &str,
        close: &str,
        is_array: bool,
        truncated: bool,
        value: &JsValue,
        length: usize,
        depth: usize,
    ) -> Result<String, Error> {
        let entries = output.len();
        if is_array && entries > 6 {
            output = self.group(output, truncated, value, length)?;
        }
        let prefix = if base.is_empty() {
            String::new()
        } else {
            format!("{base} ")
        };
        // Only the three innermost levels may share a line.
        if self.current_depth - depth < 3 && entries == output.len() {
            let start = output.len() + self.indentation + open.len() + base.len() + 10;
            let mut total = output.len() + start;
            let fits = total + output.len() <= BREAK_LENGTH
                && output.iter().all(|entry| {
                    total += entry.chars().count();
                    total <= BREAK_LENGTH
                });
            let joined = output.join(", ");
            if fits && !base.contains('\n') && !joined.contains('\n') {
                return Ok(format!("{prefix}{open} {joined} {close}"));
            }
        }
        let indentation = format!("\n{}", " ".repeat(self.indentation));
        Ok(format!(
            "{prefix}{open}{indentation}  {}{indentation}{close}",
            output.join(&format!(",{indentation}  "))
        ))
    }

    /// `groupArrayElements`.
    fn group(
        &self,
        output: Vec<String>,
        truncated: bool,
        value: &JsValue,
        length: usize,
    ) -> Result<Vec<String>, Error> {
        let output_length = if truncated {
            output.len() - 1
        } else {
            output.len()
        };
        let separator = 2;
        let lengths: Vec<usize> = output[..output_length]
            .iter()
            .map(|entry| entry.chars().count())
            .collect();
        let total: usize = lengths.iter().map(|length| length + separator).sum();
        let max = lengths.iter().copied().max().unwrap_or(0);
        let actual_max = max + separator;
        if !(actual_max * 3 + self.indentation < BREAK_LENGTH
            && (total as f64 / actual_max as f64 > 5.0 || max <= 6))
        {
            return Ok(output);
        }
        let average_bias = (actual_max as f64 - total as f64 / output.len() as f64).sqrt();
        let biased_max = (actual_max as f64 - 3.0 - average_bias).max(1.0);
        let columns = ((2.5 * biased_max * output_length as f64).sqrt() / biased_max)
            .round()
            .min(((BREAK_LENGTH - self.indentation) / actual_max) as f64)
            .min(12.0)
            .min(15.0) as usize;
        if columns <= 1 {
            return Ok(output);
        }
        let mut max_line_length = Vec::with_capacity(columns);
        for column in 0..columns {
            let line = (column..output_length)
                .step_by(columns)
                .map(|index| lengths[index])
                .max()
                .unwrap_or(0);
            max_line_length.push(line + separator);
        }
        let mut numbers = true;
        for index in 0..length.min(output_length) {
            if !matches!(
                heap::get(value, &super::index_key(index))?,
                JsValue::Number(_)
            ) {
                numbers = false;
                break;
            }
        }
        let mut grouped = Vec::new();
        let mut start = 0;
        while start < output_length {
            let end = (start + columns).min(output_length);
            let mut line = String::new();
            for index in start..end - 1 {
                let cell = format!("{}, ", output[index]);
                let width = max_line_length[index - start];
                line.push_str(&pad(&cell, width, numbers));
            }
            let last = end - 1;
            if numbers {
                let width = max_line_length[last - start] - separator;
                line.push_str(&pad(&output[last], width, true));
            } else {
                line.push_str(&output[last]);
            }
            grouped.push(line);
            start = end;
        }
        if truncated {
            grouped.push(output[output_length].clone());
        }
        Ok(grouped)
    }
}

impl Inspector {
    /// A map, a set or one of their prototypes, as `formatRaw` shows them
    /// with `formatMap` and `formatSet`: `Map(2) { 'a' => 1, 'b' => 2 }`,
    /// `Set(1) { 1 }`, own enumerable properties after the entries,
    /// `Object [Map] {}`; `None` for any other object.
    fn keyed(
        &mut self,
        value: &JsValue,
        object: &ObjectRef,
        depth: usize,
        id: usize,
    ) -> Result<Option<String>, Error> {
        let (tag, size, entries, width) =
            if let Some((kind, size, entries)) = collection::contents(object, MAX_ARRAY_LENGTH) {
                let (tag, width) = if kind == Internal::Map {
                    ("Map", 2)
                } else {
                    ("Set", 1)
                };
                (tag, Some(size), entries, width)
            } else if let Some(tag) = collection::prototype_tag(object) {
                (tag, None, Vec::new(), 1)
            } else {
                return Ok(None);
            };
        let keys = heap::own_keys(object)?;
        let constructor = heap::constructor_name(object)?;
        let constructor = constructor.as_deref();
        let prefix = match size {
            Some(size) => prefix(constructor, tag, tag, &format!("({size})")),
            None => prefix(constructor, tag, "Object", ""),
        };
        if size.unwrap_or(0) == 0 && keys.is_empty() {
            return Ok(Some(format!("{prefix}{{}}")));
        }
        if depth > DEPTH {
            // `getCtxStyle`: without a constructor, the fallback would be the
            // class, the same as the tag, which gives `Object`.
            let fallback = if constructor.is_none() { "Object" } else { "" };
            let short = prefix_of(constructor, tag, fallback);
            return Ok(Some(match constructor {
                Some(_) => format!("[{short}]"),
                None => short,
            }));
        }
        self.current_depth = depth;
        self.path.push(id);
        self.indentation += 2;
        let mut output = Vec::new();
        let result = (|| -> Result<(), Error> {
            let size = size.unwrap_or(0);
            for entry in entries.chunks(width).take(MAX_ARRAY_LENGTH) {
                let mut shown = self.value(&entry[0], depth + 1)?;
                if let Some(value) = entry.get(1) {
                    shown = format!("{shown} => {}", self.value(value, depth + 1)?);
                }
                output.push(shown);
            }
            let more = size.saturating_sub(MAX_ARRAY_LENGTH);
            if more > 0 {
                output.push(format!(
                    "... {more} more item{}",
                    if more > 1 { "s" } else { "" }
                ));
            }
            for key in &keys {
                // An accessor is shown, never called.
                let shown = match heap::own_accessor(object, key) {
                    Some((true, true)) => "[Getter/Setter]".to_owned(),
                    Some((true, false)) => "[Getter]".to_owned(),
                    Some(_) => "[Setter]".to_owned(),
                    None => {
                        let element = heap::get(value, &PropertyKey::from_name(key.clone()))?;
                        self.value(&element, depth + 1)?
                    }
                };
                output.push(format!("{}: {shown}", key_text(key)));
            }
            Ok(())
        })();
        self.indentation -= 2;
        self.path.pop();
        result?;
        // The reference goes in the base, which counts in the width.
        let base = match self.circular.iter().find(|(other, _)| *other == id) {
            Some((_, number)) => format!("<ref *{number}>"),
            None => String::new(),
        };
        let open = format!("{prefix}{{");
        self.reduce(output, &base, &open, "}", false, false, value, 0, depth)
            .map(Some)
    }
}

impl Inspector {
    /// An iterator object or one of the prototypes of the iterators, as
    /// `formatRaw` shows them: the remaining entries of an iterator of a
    /// map or a set, previewed without moving it, in `[Map Iterator] {`
    /// (`[Map Entries] {` for entries), then its own properties; any other
    /// iterator as an object tagged `Object [Array Iterator] {}`. `None`
    /// for any other object.
    fn iterator(
        &mut self,
        value: &JsValue,
        object: &ObjectRef,
        depth: usize,
        id: usize,
    ) -> Result<Option<String>, Error> {
        let tag = match (heap::internal_kind(object), heap::namespace_of(object)) {
            (Some(Internal::Iterator(_)), _) => heap::tag(object),
            (_, Some(global))
                if global.iterator_source().is_some() || global == Global::IteratorPrototype =>
            {
                global.tag()
            }
            _ => return Ok(None),
        };
        let keys = heap::own_keys(object)?;
        let constructor = heap::constructor_name(object)?;
        let constructor = constructor.as_deref();
        let preview = super::iterator::preview(object, MAX_ARRAY_LENGTH);
        let open = match &preview {
            Some((source, kind, _, _)) => {
                let kind_name = if *source == IterSource::Map {
                    "Map"
                } else {
                    "Set"
                };
                let shown = if *kind == Kind::Entries {
                    "Entries"
                } else {
                    "Iterator"
                };
                format!("[{kind_name} {shown}] {{")
            }
            None => {
                let open = format!("{}{{", prefix(constructor, tag, "Object", ""));
                if keys.is_empty() {
                    return Ok(Some(format!("{open}}}")));
                }
                open
            }
        };
        if depth > DEPTH {
            let short = prefix_of(constructor, tag, "Object");
            return Ok(Some(match constructor {
                Some(_) => format!("[{short}]"),
                None => short,
            }));
        }
        self.current_depth = depth;
        self.path.push(id);
        self.indentation += 2;
        let mut output = Vec::new();
        let result = (|| -> Result<(), Error> {
            if let Some((_, kind, values, remaining)) = &preview {
                if *kind == Kind::Entries {
                    for pair in values.chunks(2) {
                        let shown = vec![
                            self.value(&pair[0], depth + 1)?,
                            self.value(&pair[1], depth + 1)?,
                        ];
                        output
                            .push(self.reduce(shown, "", "[", "]", false, false, value, 0, depth)?);
                    }
                } else {
                    for item in values {
                        output.push(self.value(item, depth + 1)?);
                    }
                }
                let more = remaining.saturating_sub(MAX_ARRAY_LENGTH);
                if more > 0 {
                    output.push(format!(
                        "... {more} more item{}",
                        if more > 1 { "s" } else { "" }
                    ));
                }
            }
            for key in &keys {
                // An accessor is shown, never called.
                let shown = match heap::own_accessor(object, key) {
                    Some((true, true)) => "[Getter/Setter]".to_owned(),
                    Some((true, false)) => "[Getter]".to_owned(),
                    Some(_) => "[Setter]".to_owned(),
                    None => {
                        let element = heap::get(value, &PropertyKey::from_name(key.clone()))?;
                        self.value(&element, depth + 1)?
                    }
                };
                output.push(format!("{}: {shown}", key_text(key)));
            }
            Ok(())
        })();
        self.indentation -= 2;
        self.path.pop();
        result?;
        let base = match self.circular.iter().find(|(other, _)| *other == id) {
            Some((_, number)) => format!("<ref *{number}>"),
            None => String::new(),
        };
        self.reduce(output, &base, &open, "}", false, false, value, 0, depth)
            .map(Some)
    }
}

/// `getPrefix` of `util.inspect`: the constructor, the size, and the tag
/// when the constructor's name does not already say it.
fn prefix(constructor: Option<&str>, tag: &str, fallback: &str, size: &str) -> String {
    let Some(constructor) = constructor else {
        if !tag.is_empty() && fallback != tag {
            return format!("[{fallback}{size}: null prototype] [{tag}] ");
        }
        return format!("[{fallback}{size}: null prototype] ");
    };
    let mut result = format!("{constructor}{size} ");
    if !tag.is_empty() {
        let shown = match constructor.find(tag) {
            None => true,
            Some(position) => constructor[position + tag.len()..]
                .chars()
                .next()
                .is_some_and(|next| next.to_lowercase().eq(std::iter::once(next))),
        };
        if shown {
            let _ = write!(result, "[{tag}] ");
        }
    }
    result
}

/// `getPrefix` without its trailing space, as a value too deep shows.
fn prefix_of(constructor: Option<&str>, tag: &str, fallback: &str) -> String {
    let mut text = prefix(constructor, tag, fallback, "");
    text.pop();
    text
}

/// Pads `text` to `width` characters, at the start for numbers.
/// `improveStack`: an error whose constructor is not what its stack starts
/// with shows the constructor, and its own name in brackets.
fn improve_stack(stack: String, constructor: Option<&str>, name: &str) -> String {
    let mut length = name.len();
    let regular = name.ends_with("Error")
        && stack.starts_with(name)
        && matches!(stack.as_bytes().get(length), None | Some(b':' | b'\n'));
    if constructor.is_some() && !regular {
        return stack;
    }
    let prefix = match constructor {
        Some(constructor) => constructor.to_owned(),
        None => {
            let fallback = stack_name(&stack);
            length = fallback.len();
            let fallback = if fallback.is_empty() {
                "Error"
            } else {
                fallback
            };
            format!("[{fallback}: null prototype]")
        }
    };
    if name == prefix {
        return stack;
    }
    if prefix.contains(name) {
        if length == 0 {
            format!("{prefix}: {stack}")
        } else {
            format!("{prefix}{}", &stack[length.min(stack.len())..])
        }
    } else {
        format!("{prefix} [{name}]{}", &stack[length.min(stack.len())..])
    }
}

/// The name a stack starts with, as Node.js finds it for an error without
/// a constructor.
fn stack_name(stack: &str) -> &str {
    let allowed = |c: char| c.is_ascii_alphanumeric() || "_ []()-".contains(c);
    let mut chars = stack.char_indices();
    if let Some((_, first)) = chars.next()
        && first.is_ascii_uppercase()
    {
        let end = chars
            .find(|(_, c)| !allowed(*c))
            .map_or(stack.len(), |(index, _)| index);
        let rest = &stack[end..];
        let frames = rest.strip_prefix('\n').is_some_and(|after| {
            let trimmed = after.trim_start();
            trimmed.len() < after.len() && trimmed.starts_with("at")
        });
        if end > 1 && (rest.starts_with(':') || frames) {
            return &stack[..end];
        }
    }
    let whole = stack
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if whole && stack.ends_with("Error") {
        stack
    } else {
        ""
    }
}

fn pad(text: &str, width: usize, start: bool) -> String {
    let fill = " ".repeat(width.saturating_sub(text.chars().count()));
    if start {
        format!("{fill}{text}")
    } else {
        format!("{text}{fill}")
    }
}
