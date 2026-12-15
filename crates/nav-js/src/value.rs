// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Values and the semantics of the operators on them.
//!
//! [`Value`] is what the public API returns and what constants in the
//! compiled program hold: it can cross threads. [`JsValue`] is a value while
//! a script runs; it holds references to objects, which live and die with
//! the run.
//!
//! Both interpreters and the constant folder use the functions below, so the
//! tests check them against values produced by a real JavaScript engine.
//! Conversions can fail only on a limit: converting an array to a string may
//! build too long a string or meet too deep a nesting.

use std::cmp::Ordering;
use std::fmt;
use std::sync::Arc;

use crate::Error;
use crate::ast::{ArithOp, CompareOp};
use crate::heap::{self, ObjectRef};
use crate::number::{number_to_string, string_to_number};
use crate::types::Kind;

/// A JavaScript value returned by the public API.
#[derive(Clone, Debug)]
pub enum Value {
    Undefined,
    Null,
    Boolean(bool),
    Number(f64),
    String(Arc<str>),
    /// A string that UTF-8 cannot hold, with at least one lone surrogate
    /// (half of a surrogate pair without its other half): its UTF-16 code
    /// units. A well-formed string is always a [`Value::String`].
    IllFormedString(Arc<[u16]>),
    /// An object or an array, as a readable rendering: objects do not
    /// outlive the run that created them.
    Object(Arc<str>),
    /// A function, as a readable rendering such as `[Function: f]`.
    Function(Arc<str>),
    /// A symbol, as `String` renders it: `Symbol(description)`.
    Symbol(Arc<str>),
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
            Self::String(_) | Self::IllFormedString(_) => Kind::String,
            Self::Object(_) => Kind::Object,
            Self::Function(_) => Kind::Function,
            Self::Symbol(_) => Kind::Symbol,
        }
    }

    /// Compares two values like `Object.is`: NaN equals NaN, and `0` differs
    /// from `-0`. Objects compare by their rendering.
    pub fn same_value(&self, other: &Value) -> bool {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => {
                (a.is_nan() && b.is_nan()) || a.to_bits() == b.to_bits()
            }
            (Self::Undefined, Self::Undefined) | (Self::Null, Self::Null) => true,
            (Self::Boolean(a), Self::Boolean(b)) => a == b,
            (Self::IllFormedString(a), Self::IllFormedString(b)) => a == b,
            (Self::String(a), Self::String(b))
            | (Self::Object(a), Self::Object(b))
            | (Self::Function(a), Self::Function(b))
            | (Self::Symbol(a), Self::Symbol(b)) => a == b,
            _ => false,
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
            Self::IllFormedString(units) => {
                let mut text = String::new();
                debug_units(&mut text, units);
                f.write_str(&text)
            }
            Self::Object(rendering) | Self::Function(rendering) | Self::Symbol(rendering) => {
                f.write_str(rendering)
            }
        }
    }
}

/// Writes code units in double quotes as `{:?}` writes a string, each lone
/// surrogate as `JSON.stringify` writes it (`\ud801`).
pub(crate) fn debug_units(out: &mut String, units: &[u16]) {
    use std::fmt::Write as _;
    let flush = |out: &mut String, run: &mut String| {
        if !run.is_empty() {
            let quoted = format!("{:?}", run.as_str());
            out.push_str(&quoted[1..quoted.len() - 1]);
            run.clear();
        }
    };
    out.push('"');
    let mut run = String::new();
    for piece in char::decode_utf16(units.iter().copied()) {
        match piece {
            Ok(ch) => run.push(ch),
            Err(lone) => {
                flush(out, &mut run);
                let _ = write!(out, "\\u{:04x}", lone.unpaired_surrogate());
            }
        }
    }
    flush(out, &mut run);
    out.push('"');
}

/// A value while a script runs.
#[derive(Clone, Debug)]
pub(crate) enum JsValue {
    Undefined,
    Null,
    Boolean(bool),
    Number(f64),
    /// A well-formed string, as UTF-8: every string without a lone
    /// surrogate takes this form.
    String(Arc<str>),
    /// A string with at least one lone surrogate, which UTF-8 cannot hold:
    /// its UTF-16 code units. Never well-formed: [`from_units`] gives each
    /// string its one form, so that two equal strings have the same form.
    IllFormed(Arc<[u16]>),
    Object(ObjectRef),
    Function(ObjectRef),
    Symbol(Symbol),
}

// The rare form of strings does not make every value larger.
const _: () = assert!(std::mem::size_of::<JsValue>() <= 3 * std::mem::size_of::<usize>());

/// A symbol: a primitive whose identity is its own, with an optional
/// description. `Symbol.for` gives the one registered under a key.
#[derive(Clone, Debug)]
pub(crate) struct Symbol(std::rc::Rc<SymbolData>);

#[derive(Debug)]
pub(crate) struct SymbolData {
    pub(crate) description: Option<Arc<str>>,
    /// The key `Symbol.for` registered it under.
    pub(crate) registered: bool,
}

impl Symbol {
    pub(crate) fn new(description: Option<Arc<str>>, registered: bool) -> Self {
        Self(std::rc::Rc::new(SymbolData {
            description,
            registered,
        }))
    }

    pub(crate) fn description(&self) -> Option<&Arc<str>> {
        self.0.description.as_ref()
    }

    pub(crate) fn is_registered(&self) -> bool {
        self.0.registered
    }

    /// `SymbolDescriptiveString`: `Symbol(description)`.
    pub(crate) fn descriptive(&self) -> String {
        format!("Symbol({})", self.0.description.as_deref().unwrap_or(""))
    }
}

impl PartialEq for Symbol {
    fn eq(&self, other: &Self) -> bool {
        std::rc::Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Symbol {}

impl std::hash::Hash for Symbol {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::rc::Rc::as_ptr(&self.0).hash(state);
    }
}

impl From<&Value> for JsValue {
    /// Constants are primitives; an object rendering stays a string.
    fn from(value: &Value) -> Self {
        match value {
            Value::Undefined => Self::Undefined,
            Value::Null => Self::Null,
            Value::Boolean(boolean) => Self::Boolean(*boolean),
            Value::Number(number) => Self::Number(*number),
            Value::IllFormedString(units) => Self::IllFormed(Arc::clone(units)),
            Value::String(text)
            | Value::Object(text)
            | Value::Function(text)
            | Value::Symbol(text) => Self::String(Arc::clone(text)),
        }
    }
}

impl JsValue {
    pub(crate) fn string(text: &str) -> Self {
        Self::String(Arc::from(text))
    }

    pub(crate) fn kind(&self) -> Kind {
        match self {
            Self::Undefined => Kind::Undefined,
            Self::Null => Kind::Null,
            Self::Boolean(_) => Kind::Boolean,
            Self::Number(_) => Kind::Number,
            Self::String(_) | Self::IllFormed(_) => Kind::String,
            Self::Object(_) => Kind::Object,
            Self::Function(_) => Kind::Function,
            Self::Symbol(_) => Kind::Symbol,
        }
    }

    /// Whether the value is a string, in either form.
    #[inline]
    pub(crate) fn is_string(&self) -> bool {
        matches!(self, Self::String(_) | Self::IllFormed(_))
    }

    /// The length of a string in UTF-16 code units, 0 for any other value.
    pub(crate) fn string_length(&self) -> usize {
        match self {
            Self::String(text) => text.encode_utf16().count(),
            Self::IllFormed(units) => units.len(),
            _ => 0,
        }
    }

    /// The UTF-16 code units of a string, in either form.
    pub(crate) fn units(&self) -> Option<std::borrow::Cow<'_, [u16]>> {
        match self {
            Self::String(text) => Some(std::borrow::Cow::Owned(text.encode_utf16().collect())),
            Self::IllFormed(units) => Some(std::borrow::Cow::Borrowed(units)),
            _ => None,
        }
    }

    /// The object of an object or a function.
    pub(crate) fn as_object(&self) -> Option<&ObjectRef> {
        match self {
            Self::Object(object) | Self::Function(object) => Some(object),
            _ => None,
        }
    }

    /// The value as the public API returns it.
    pub(crate) fn to_value(&self) -> Value {
        match self {
            Self::Undefined => Value::Undefined,
            Self::Null => Value::Null,
            Self::Boolean(boolean) => Value::Boolean(*boolean),
            Self::Number(number) => Value::Number(*number),
            Self::String(text) => Value::String(Arc::clone(text)),
            Self::IllFormed(units) => Value::IllFormedString(Arc::clone(units)),
            Self::Object(object) => Value::Object(Arc::from(heap::render(object))),
            Self::Function(function) => Value::Function(Arc::from(heap::render(function))),
            Self::Symbol(symbol) => Value::Symbol(Arc::from(symbol.descriptive())),
        }
    }
}

/// `undefined` or `null`, for error messages.
pub(crate) fn type_name(value: &JsValue) -> &'static str {
    value.kind().name()
}

/// `ToPrimitive`: an object becomes its string, a function its source text;
/// a primitive stays itself.
#[inline]
pub(crate) fn to_primitive(value: &JsValue) -> Result<JsValue, Error> {
    match value {
        JsValue::Object(object) => heap::object_to_string_value(object),
        JsValue::Function(function) => Ok(JsValue::String(heap::function_to_primitive(function)?)),
        other => Ok(other.clone()),
    }
}

#[inline]
pub(crate) fn to_number(value: &JsValue) -> Result<f64, Error> {
    Ok(match value {
        JsValue::Undefined => f64::NAN,
        JsValue::Null => 0.0,
        JsValue::Boolean(value) => f64::from(u8::from(*value)),
        JsValue::Number(value) => *value,
        JsValue::String(text) => string_to_number(text),
        // A lone surrogate is neither white space nor part of a number.
        JsValue::IllFormed(_) => f64::NAN,
        JsValue::Object(object) => match heap::object_to_string_value(object)? {
            JsValue::String(text) => string_to_number(&text),
            _ => f64::NAN,
        },
        JsValue::Function(function) => string_to_number(&heap::function_to_primitive(function)?),
        JsValue::Symbol(_) => return Err(symbol_to_number()),
    })
}

/// The error converting a symbol to a number throws.
pub(crate) fn symbol_to_number() -> Error {
    Error::new(
        crate::ErrorKind::Uncaught,
        "TypeError: Cannot convert a Symbol value to a number",
    )
}

/// The error converting a symbol to a string throws.
pub(crate) fn symbol_to_string() -> Error {
    Error::new(
        crate::ErrorKind::Uncaught,
        "TypeError: Cannot convert a Symbol value to a string",
    )
}

/// `ToString`, as UTF-8: a string with a lone surrogate is refused, so that
/// whatever reads strings as `&str` refuses them rather than goes wrong.
/// [`to_string_value`] keeps them.
pub(crate) fn to_js_string(value: &JsValue) -> Result<Arc<str>, Error> {
    Ok(match value {
        JsValue::Undefined => Arc::from("undefined"),
        JsValue::Null => Arc::from("null"),
        JsValue::Boolean(true) => Arc::from("true"),
        JsValue::Boolean(false) => Arc::from("false"),
        JsValue::Number(value) => Arc::from(number_to_string(*value)),
        JsValue::String(text) => Arc::clone(text),
        JsValue::IllFormed(_) => return Err(ill_formed_unsupported()),
        JsValue::Object(object) => heap::object_to_string(object)?,
        JsValue::Function(function) => heap::function_to_primitive(function)?,
        JsValue::Symbol(_) => return Err(symbol_to_string()),
    })
}

/// `ToString`, as a string value in either form.
pub(crate) fn to_string_value(value: &JsValue) -> Result<JsValue, Error> {
    match value {
        JsValue::String(_) | JsValue::IllFormed(_) => Ok(value.clone()),
        JsValue::Object(object) => heap::object_to_string_value(object),
        other => Ok(JsValue::String(to_js_string(other)?)),
    }
}

/// The refusal of a use of a string with a lone surrogate that the engine
/// does not provide: it needs the string as UTF-8.
pub(crate) fn ill_formed_unsupported() -> Error {
    Error::new(
        crate::ErrorKind::Unsupported,
        "this use of a string with a lone surrogate is not supported yet",
    )
}

/// Whether `unit` is a high (leading) surrogate.
#[inline]
pub(crate) fn is_high_surrogate(unit: u16) -> bool {
    (0xd800..0xdc00).contains(&unit)
}

/// Whether `unit` is a low (trailing) surrogate.
#[inline]
pub(crate) fn is_low_surrogate(unit: u16) -> bool {
    (0xdc00..0xe000).contains(&unit)
}

/// A string from UTF-16 code units, in its one form: UTF-8 when the units
/// are well-formed, the units themselves otherwise.
pub(crate) fn from_units(units: &[u16]) -> JsValue {
    match String::from_utf16(units) {
        Ok(text) => JsValue::String(Arc::from(text)),
        Err(_) => JsValue::IllFormed(Arc::from(units)),
    }
}

/// The length of a string in the sense of [`heap::MAX_STRING_LENGTH`]: its
/// UTF-8 bytes, a lone surrogate counting the three bytes of WTF-8.
pub(crate) fn wtf8_length(units: &[u16]) -> usize {
    char::decode_utf16(units.iter().copied())
        .map(|piece| piece.map_or(3, char::len_utf8))
        .sum()
}

#[inline]
pub(crate) fn to_boolean(value: &JsValue) -> bool {
    match value {
        JsValue::Undefined | JsValue::Null => false,
        JsValue::Boolean(value) => *value,
        JsValue::Number(value) => !(*value == 0.0 || value.is_nan()),
        JsValue::String(text) => !text.is_empty(),
        // It has a lone surrogate, so it is not empty.
        JsValue::IllFormed(_) => true,
        JsValue::Object(_) | JsValue::Function(_) | JsValue::Symbol(_) => true,
    }
}

pub(crate) fn type_of(value: &JsValue) -> &'static str {
    value.kind().type_of()
}

/// `===`: objects are equal only to themselves.
#[inline]
pub(crate) fn strict_equals(a: &JsValue, b: &JsValue) -> bool {
    match (a, b) {
        (JsValue::Undefined, JsValue::Undefined) | (JsValue::Null, JsValue::Null) => true,
        (JsValue::Boolean(a), JsValue::Boolean(b)) => a == b,
        (JsValue::Number(a), JsValue::Number(b)) => a == b,
        (JsValue::String(a), JsValue::String(b)) => a == b,
        // Each string has one form: the two forms are never equal.
        (JsValue::IllFormed(a), JsValue::IllFormed(b)) => a == b,
        (JsValue::Object(a), JsValue::Object(b)) | (JsValue::Function(a), JsValue::Function(b)) => {
            a.ptr_eq(b)
        }
        (JsValue::Symbol(a), JsValue::Symbol(b)) => a == b,
        _ => false,
    }
}

/// Concatenates two strings, up to [`heap::MAX_STRING_LENGTH`] bytes.
pub(crate) fn concat(a: &str, b: &str) -> Result<Arc<str>, Error> {
    if a.len() + b.len() > heap::MAX_STRING_LENGTH {
        return Err(heap::string_too_long());
    }
    let mut text = String::with_capacity(a.len() + b.len());
    text.push_str(a);
    text.push_str(b);
    Ok(Arc::from(text))
}

/// Concatenates two strings in either form. Two halves of a pair, each
/// alone at the end of `a` and the start of `b`, make the pair: the result
/// may be well-formed.
#[inline]
pub(crate) fn concat_values(a: &JsValue, b: &JsValue) -> Result<JsValue, Error> {
    if let (JsValue::String(a), JsValue::String(b)) = (a, b) {
        return Ok(JsValue::String(concat(a, b)?));
    }
    concat_units(a, b)
}

#[inline(never)]
fn concat_units(a: &JsValue, b: &JsValue) -> Result<JsValue, Error> {
    let (Some(a), Some(b)) = (a.units(), b.units()) else {
        return Err(Error::new(
            crate::ErrorKind::Internal,
            "a concatenation of a value that is no string",
        ));
    };
    // A unit takes at least a byte.
    if a.len() + b.len() > heap::MAX_STRING_LENGTH {
        return Err(heap::string_too_long());
    }
    let mut units = Vec::with_capacity(a.len() + b.len());
    units.extend_from_slice(&a);
    units.extend_from_slice(&b);
    if wtf8_length(&units) > heap::MAX_STRING_LENGTH {
        return Err(heap::string_too_long());
    }
    Ok(from_units(&units))
}

/// The `+` operator.
pub(crate) fn add(a: &JsValue, b: &JsValue) -> Result<JsValue, Error> {
    if let (JsValue::Number(a), JsValue::Number(b)) = (a, b) {
        return Ok(JsValue::Number(a + b));
    }
    let a = to_primitive(a)?;
    let b = to_primitive(b)?;
    if a.is_string() || b.is_string() {
        concat_values(&to_string_value(&a)?, &to_string_value(&b)?)
    } else {
        Ok(JsValue::Number(to_number(&a)? + to_number(&b)?))
    }
}

/// `+`, `-`, `*`, `/` and `%` on any values.
pub(crate) fn binary_arith(op: ArithOp, a: &JsValue, b: &JsValue) -> Result<JsValue, Error> {
    match op {
        ArithOp::Add => add(a, b),
        op => Ok(JsValue::Number(arithmetic(
            op,
            to_number(a)?,
            to_number(b)?,
        ))),
    }
}

/// The arithmetic operators on numbers; `+` when both operands are numbers.
pub(crate) fn arithmetic(op: ArithOp, a: f64, b: f64) -> f64 {
    match op {
        ArithOp::Add => a + b,
        ArithOp::Sub => a - b,
        ArithOp::Mul => a * b,
        ArithOp::Div => a / b,
        // Rust's `%` is `fmod`, like JavaScript: the sign follows the dividend.
        ArithOp::Rem => a % b,
        ArithOp::Pow => pow(a, b),
        ArithOp::BitAnd => f64::from(to_int32(a) & to_int32(b)),
        ArithOp::BitOr => f64::from(to_int32(a) | to_int32(b)),
        ArithOp::BitXor => f64::from(to_int32(a) ^ to_int32(b)),
        ArithOp::Shl => f64::from(to_int32(a).wrapping_shl(to_uint32(b) & 31)),
        ArithOp::Shr => f64::from(to_int32(a) >> (to_uint32(b) & 31)),
        ArithOp::UShr => f64::from(to_uint32(a) >> (to_uint32(b) & 31)),
    }
}

/// `ToInt32`: the number modulo 2^32, as a signed integer.
pub(crate) fn to_int32(number: f64) -> i32 {
    to_uint32(number) as i32
}

/// `ToUint32`: the number modulo 2^32.
pub(crate) fn to_uint32(number: f64) -> u32 {
    if !number.is_finite() {
        return 0;
    }
    number.trunc().rem_euclid(4_294_967_296.0) as u32
}

/// `**` and `Math.pow`, with the cases where they differ from IEEE 754
/// `pow`.
pub(crate) fn pow(base: f64, exponent: f64) -> f64 {
    if exponent.is_nan() {
        return f64::NAN;
    }
    if exponent == 0.0 {
        return 1.0;
    }
    if base.is_nan() {
        return f64::NAN;
    }
    if base.abs() == 1.0 && exponent.is_infinite() {
        return f64::NAN;
    }
    base.powf(exponent)
}

/// `==`: values of different types convert towards numbers, objects
/// through their primitive.
pub(crate) fn loose_equals(a: &JsValue, b: &JsValue) -> Result<bool, Error> {
    Ok(match (a, b) {
        _ if a.kind() == b.kind() => strict_equals(a, b),
        (JsValue::Undefined | JsValue::Null, JsValue::Undefined | JsValue::Null) => true,
        (JsValue::Number(a), JsValue::String(b)) => *a == string_to_number(b),
        (JsValue::String(a), JsValue::Number(b)) => string_to_number(a) == *b,
        // A string with a lone surrogate converts to NaN.
        (JsValue::Number(_), JsValue::IllFormed(_))
        | (JsValue::IllFormed(_), JsValue::Number(_)) => false,
        (JsValue::Boolean(_), _) => loose_equals(&JsValue::Number(to_number(a)?), b)?,
        (_, JsValue::Boolean(_)) => loose_equals(a, &JsValue::Number(to_number(b)?))?,
        (
            JsValue::Number(_) | JsValue::String(_) | JsValue::IllFormed(_) | JsValue::Symbol(_),
            JsValue::Object(_) | JsValue::Function(_),
        ) => loose_equals(a, &to_primitive(b)?)?,
        (
            JsValue::Object(_) | JsValue::Function(_),
            JsValue::Number(_) | JsValue::String(_) | JsValue::IllFormed(_) | JsValue::Symbol(_),
        ) => loose_equals(&to_primitive(a)?, b)?,
        _ => false,
    })
}

/// `<`, `>`, `<=` and `>=`: operands become primitives, and compare as
/// strings only when both are strings.
#[inline]
pub(crate) fn compare(op: CompareOp, a: &JsValue, b: &JsValue) -> Result<bool, Error> {
    if let (JsValue::Number(a), JsValue::Number(b)) = (a, b) {
        return Ok(compare_numbers(op, *a, *b));
    }
    let a = to_primitive(a)?;
    let b = to_primitive(b)?;
    Ok(match (&a, &b) {
        (JsValue::String(a), JsValue::String(b)) => compare_strings(op, a, b),
        _ if a.is_string() && b.is_string() => compare_string_values(op, &a, &b),
        _ => compare_numbers(op, to_number(&a)?, to_number(&b)?),
    })
}

/// Two strings in either form compared by their code units.
pub(crate) fn compare_string_values(op: CompareOp, a: &JsValue, b: &JsValue) -> bool {
    ordered(op, string_ordering(a, b))
}

/// The order of two strings in either form, by their code units.
pub(crate) fn string_ordering(a: &JsValue, b: &JsValue) -> Ordering {
    if let (JsValue::String(a), JsValue::String(b)) = (a, b) {
        return a.encode_utf16().cmp(b.encode_utf16());
    }
    a.units()
        .unwrap_or_default()
        .cmp(&b.units().unwrap_or_default())
}

/// Any comparison with NaN is false.
#[inline]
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
    ordered(op, a.encode_utf16().cmp(b.encode_utf16()))
}

fn ordered(op: CompareOp, ordering: Ordering) -> bool {
    match op {
        CompareOp::Lt => ordering == Ordering::Less,
        CompareOp::Gt => ordering == Ordering::Greater,
        CompareOp::Le => ordering != Ordering::Greater,
        CompareOp::Ge => ordering != Ordering::Less,
    }
}
