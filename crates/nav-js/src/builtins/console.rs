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

use super::{Args, Builtin};
use crate::heap::{self, Internal, ObjectRef, PropertyKey};
use crate::number::number_to_string;
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind};

/// Width under which an object stays on one line.
const BREAK_LENGTH: usize = 80;
/// Nesting shown before `[Object]`.
const DEPTH: usize = 2;
/// Elements shown before `... more items`.
const MAX_ARRAY_LENGTH: usize = 100;

pub(super) fn call(builtin: Builtin, cx: Args<'_>) -> Result<JsValue, Error> {
    match builtin {
        Builtin::ConsoleLog
        | Builtin::ConsoleInfo
        | Builtin::ConsoleWarn
        | Builtin::ConsoleError
        | Builtin::ConsoleDebug => {
            let line = format_arguments(&cx.args)?;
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
            match spec {
                's' => match arg {
                    JsValue::String(text) => out.push_str(text),
                    JsValue::Object(_) | JsValue::Function(_) => {
                        out.push_str(&inspect_value(arg)?);
                    }
                    other => out.push_str(&primitive(other, false)),
                },
                'd' | 'i' => match arg {
                    JsValue::Object(_) | JsValue::Function(_) => out.push_str("NaN"),
                    other => {
                        let number = value::to_number(other)?;
                        let number = if spec == 'i' { number.trunc() } else { number };
                        out.push_str(&number_text(number));
                    }
                },
                'f' => out.push_str(&number_text(value::to_number(arg)?)),
                'j' => out.push_str(&inspect_value(arg)?),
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
            other => out.push_str(&inspect_value(other)?),
        }
    }
    Ok(out)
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
        JsValue::Object(_) | JsValue::Function(_) => String::new(),
    }
}

/// A string literal as `util.inspect` writes it: single quotes unless the
/// string holds some and no double quotes, then double quotes, then
/// backticks.
fn quote(text: &str) -> String {
    let quote = if !text.contains('\'') {
        '\''
    } else if !text.contains('"') {
        '"'
    } else if !text.contains('`') && !text.contains("${") {
        '`'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(quote);
    for ch in text.chars() {
        match ch {
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\u{b}' => out.push_str("\\v"),
            '\\' => out.push_str("\\\\"),
            ch if ch == quote => {
                out.push('\\');
                out.push(ch);
            }
            ch if (ch as u32) < 0x20 || ch as u32 == 0x7f => {
                let _ = write!(out, "\\x{:02X}", ch as u32);
            }
            ch => out.push(ch),
        }
    }
    out.push(quote);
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
        let is_array = heap::is_array(value);
        let function = matches!(value, JsValue::Function(_));
        let mut keys = heap::own_keys(object)?;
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
        let error_base = if heap::is_error(object) {
            let (base, cause) = self.error(object, &mut keys)?;
            hidden_cause = cause;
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
        let base = if let Some(base) = error_base.or(regexp_base) {
            base
        } else if function {
            heap::function_label(object)
        } else {
            heap::inspect_prefix(object).unwrap_or_default()
        };
        if function && named_keys.is_empty() {
            return Ok(base);
        }
        if depth > DEPTH {
            return Ok(if is_array {
                "[Array]".to_owned()
            } else if function {
                base
            } else {
                "[Object]".to_owned()
            });
        }
        let length = if is_array {
            heap::array_length(object)
        } else {
            0
        };
        if !function && named_keys.is_empty() && length == 0 {
            let empty = if is_array { "[]" } else { "{}" };
            return Ok(if base.is_empty() {
                empty.to_owned()
            } else {
                format!("{base} {empty}")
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
                let label = if hidden_cause && &**key == "cause" {
                    "[cause]".to_owned()
                } else {
                    key_text(key)
                };
                output.push(format!("{label}: {shown}"));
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
    /// Removes from `keys` what the stack shows, and adds `cause`: whether
    /// that one is not enumerable comes back.
    fn error(&self, object: &ObjectRef, keys: &mut Vec<Arc<str>>) -> Result<(String, bool), Error> {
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
        Ok((stack, hidden_cause))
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
