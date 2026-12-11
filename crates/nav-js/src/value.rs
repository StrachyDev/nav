// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Primitive values and the semantics of the operators on them.
//!
//! Both interpreters and the constant folder use these functions, so the
//! tests check them against values produced by a real JavaScript engine.

use std::cmp::Ordering;
use std::fmt;
use std::sync::Arc;

use crate::ast::{ArithOp, CompareOp};
use crate::number::{number_to_string, string_to_number};
use crate::types::Kind;

/// A JavaScript primitive value.
#[derive(Clone, Debug)]
pub enum Value {
    Undefined,
    Null,
    Boolean(bool),
    Number(f64),
    String(Arc<str>),
}

impl Value {
    pub(crate) fn string(text: &str) -> Self {
        Self::String(Arc::from(text))
    }

    pub(crate) fn kind(&self) -> Kind {
        match self {
            Self::Undefined => Kind::Undefined,
            Self::Null => Kind::Null,
            Self::Boolean(_) => Kind::Boolean,
            Self::Number(_) => Kind::Number,
            Self::String(_) => Kind::String,
        }
    }

    /// Compares two values like `Object.is`: NaN equals NaN, and `0` differs
    /// from `-0`.
    pub fn same_value(&self, other: &Value) -> bool {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => {
                (a.is_nan() && b.is_nan()) || a.to_bits() == b.to_bits()
            }
            _ => strict_equals(self, other),
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Undefined => f.write_str("undefined"),
            Self::Null => f.write_str("null"),
            Self::Boolean(value) => write!(f, "{value}"),
            Self::Number(value) => f.write_str(&number_to_string(*value)),
            Self::String(text) => write!(f, "{:?}", &**text),
        }
    }
}

pub(crate) fn to_number(value: &Value) -> f64 {
    match value {
        Value::Undefined => f64::NAN,
        Value::Null => 0.0,
        Value::Boolean(value) => f64::from(u8::from(*value)),
        Value::Number(value) => *value,
        Value::String(text) => string_to_number(text),
    }
}

pub(crate) fn to_js_string(value: &Value) -> Arc<str> {
    match value {
        Value::Undefined => Arc::from("undefined"),
        Value::Null => Arc::from("null"),
        Value::Boolean(true) => Arc::from("true"),
        Value::Boolean(false) => Arc::from("false"),
        Value::Number(value) => Arc::from(number_to_string(*value)),
        Value::String(text) => Arc::clone(text),
    }
}

pub(crate) fn to_boolean(value: &Value) -> bool {
    match value {
        Value::Undefined | Value::Null => false,
        Value::Boolean(value) => *value,
        Value::Number(value) => !(*value == 0.0 || value.is_nan()),
        Value::String(text) => !text.is_empty(),
    }
}

pub(crate) fn type_of(value: &Value) -> &'static str {
    value.kind().type_of()
}

pub(crate) fn strict_equals(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Undefined, Value::Undefined) | (Value::Null, Value::Null) => true,
        (Value::Boolean(a), Value::Boolean(b)) => a == b,
        (Value::Number(a), Value::Number(b)) => a == b,
        (Value::String(a), Value::String(b)) => a == b,
        _ => false,
    }
}

pub(crate) fn concat(a: &str, b: &str) -> Arc<str> {
    let mut text = String::with_capacity(a.len() + b.len());
    text.push_str(a);
    text.push_str(b);
    Arc::from(text)
}

/// The `+` operator on primitives.
pub(crate) fn add(a: &Value, b: &Value) -> Value {
    if matches!(a, Value::String(_)) || matches!(b, Value::String(_)) {
        Value::String(concat(&to_js_string(a), &to_js_string(b)))
    } else {
        Value::Number(to_number(a) + to_number(b))
    }
}

/// `-`, `*`, `/` and `%` on numbers; `+` when both operands are numbers.
pub(crate) fn arithmetic(op: ArithOp, a: f64, b: f64) -> f64 {
    match op {
        ArithOp::Add => a + b,
        ArithOp::Sub => a - b,
        ArithOp::Mul => a * b,
        ArithOp::Div => a / b,
        // Rust's `%` is `fmod`, like JavaScript: the sign follows the dividend.
        ArithOp::Rem => a % b,
    }
}

/// `<`, `>`, `<=` and `>=` on primitives: strings compare as strings only
/// when both operands are strings.
pub(crate) fn compare(op: CompareOp, a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::String(a), Value::String(b)) => compare_strings(op, a, b),
        _ => compare_numbers(op, to_number(a), to_number(b)),
    }
}

/// Any comparison with NaN is false.
pub(crate) fn compare_numbers(op: CompareOp, a: f64, b: f64) -> bool {
    match op {
        CompareOp::Lt => a < b,
        CompareOp::Gt => a > b,
        CompareOp::Le => a <= b,
        CompareOp::Ge => a >= b,
    }
}

/// Strings compare by UTF-16 code units, not by UTF-8 bytes: the orders
/// differ for characters outside the Basic Multilingual Plane.
pub(crate) fn compare_strings(op: CompareOp, a: &str, b: &str) -> bool {
    let ordering = a.encode_utf16().cmp(b.encode_utf16());
    match op {
        CompareOp::Lt => ordering == Ordering::Less,
        CompareOp::Gt => ordering == Ordering::Greater,
        CompareOp::Le => ordering != Ordering::Greater,
        CompareOp::Ge => ordering != Ordering::Less,
    }
}
