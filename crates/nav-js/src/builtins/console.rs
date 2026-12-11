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

use super::{Args, Builtin};
use crate::heap::{self, ObjectRef, PropertyKey};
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
        let keys = heap::own_keys(object)?;
        let named_keys: Vec<_> = if is_array {
            keys.into_iter()
                .filter(|key| !matches!(PropertyKey::from_name(key.clone()), PropertyKey::Index(_)))
                .collect()
        } else {
            keys
        };
        let base = if function {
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
                output.push(format!("{}: {shown}", key_text(key)));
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
            if fits && !joined.contains('\n') {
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
fn pad(text: &str, width: usize, start: bool) -> String {
    let fill = " ".repeat(width.saturating_sub(text.chars().count()));
    if start {
        format!("{fill}{text}")
    } else {
        format!("{text}{fill}")
    }
}
