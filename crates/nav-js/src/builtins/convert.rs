// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Conversions that may run the script's code: `ToPrimitive` through the
//! `valueOf` and `toString` an object or its prototypes define.
//!
//! The conversions of [`crate::value`] stay free of the script's code and
//! refuse an object that would call it. These run first where a value may
//! be such an object, turning it into a primitive through the interpreter;
//! a conversion site that does not go through them still refuses, rather
//! than giving a wrong result.

use std::sync::Arc;

use super::{Global, Invoke, type_error};
use crate::Error;
use crate::ast::CompareOp;
use crate::heap::{self, PropertyKey};
use crate::value::{self, JsValue};

/// What `ToPrimitive` prefers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hint {
    Default,
    Number,
    String,
}

/// `ToPrimitive`: an object's `valueOf` then `toString` (`toString` first
/// for a string, and for a date without preference), the first that gives
/// a primitive.
#[inline]
pub(crate) fn to_primitive(
    invoke: &mut dyn Invoke,
    value: &JsValue,
    hint: Hint,
) -> Result<JsValue, Error> {
    if !heap::needs_script(value) {
        return Ok(value.clone());
    }
    through_script(invoke, value, hint)
}

/// `ToPrimitive` of an object whose conversion runs the script's code (or
/// a date's methods). Kept out of line: the interpreters inline the check
/// above into their arithmetic, which must stay small.
#[inline(never)]
fn through_script(invoke: &mut dyn Invoke, value: &JsValue, hint: Hint) -> Result<JsValue, Error> {
    // The built-in `Symbol.toPrimitive` the object inherits, called before
    // any `valueOf` or `toString`: `Date.prototype`'s takes no preference
    // as the string hint, `Symbol.prototype`'s throws for an object.
    let hint = match to_primitive_owner(value) {
        Some(Global::SymbolPrototype) => return Err(super::symbol::to_primitive_error()),
        Some(_) if hint == Hint::Default => Hint::String,
        _ => hint,
    };
    let order = if hint == Hint::String {
        ["toString", "valueOf"]
    } else {
        ["valueOf", "toString"]
    };
    for name in order {
        let method = super::get(invoke, value, &PropertyKey::Name(Arc::from(name)))?;
        if matches!(method, JsValue::Function(_)) {
            let result = invoke.invoke(&method, value.clone(), Vec::new(), name)?;
            if result.as_object().is_none() {
                return Ok(result);
            }
        }
    }
    Err(type_error("Cannot convert object to primitive value"))
}

/// The built-in prototype with a `Symbol.toPrimitive` that `value` is or
/// inherits from: `Date.prototype` or `Symbol.prototype`. The script cannot
/// define `Symbol.toPrimitive` on its own objects yet, so the first one met
/// is the method V8 would call.
fn to_primitive_owner(value: &JsValue) -> Option<Global> {
    let mut current = value.clone();
    for _ in 0..10_000 {
        let (JsValue::Object(object) | JsValue::Function(object)) = &current else {
            return None;
        };
        let owner = heap::namespace_of(object)
            .filter(|global| matches!(global, Global::DatePrototype | Global::SymbolPrototype));
        if owner.is_some() {
            return owner;
        }
        current = heap::prototype_of(&current).ok()?;
    }
    None
}

/// `ToString`, as UTF-8: a string with a lone surrogate is refused.
pub(crate) fn to_string(invoke: &mut dyn Invoke, value: &JsValue) -> Result<Arc<str>, Error> {
    value::to_js_string(&to_primitive(invoke, value, Hint::String)?)
}

/// `ToString`, as a string value in either form.
pub(crate) fn to_string_value(invoke: &mut dyn Invoke, value: &JsValue) -> Result<JsValue, Error> {
    value::to_string_value(&to_primitive(invoke, value, Hint::String)?)
}

/// `ToNumber`.
#[inline]
pub(crate) fn to_number(invoke: &mut dyn Invoke, value: &JsValue) -> Result<f64, Error> {
    value::to_number(&to_primitive(invoke, value, Hint::Number)?)
}

/// `ToPropertyKey`.
pub(crate) fn property_key(invoke: &mut dyn Invoke, value: &JsValue) -> Result<PropertyKey, Error> {
    heap::property_key(&to_primitive(invoke, value, Hint::String)?)
}

/// `a + b`, both operands converted first, left to right.
pub(crate) fn add(invoke: &mut dyn Invoke, a: &JsValue, b: &JsValue) -> Result<JsValue, Error> {
    let a = to_primitive(invoke, a, Hint::Default)?;
    let b = to_primitive(invoke, b, Hint::Default)?;
    value::add(&a, &b)
}

/// Both operands of an arithmetic or relational operator as primitives,
/// left to right; `+` converts with no preference.
#[inline]
pub(crate) fn operands(
    invoke: &mut dyn Invoke,
    a: &JsValue,
    b: &JsValue,
    hint: Hint,
) -> Result<(JsValue, JsValue), Error> {
    let a = to_primitive(invoke, a, hint)?;
    let b = to_primitive(invoke, b, hint)?;
    Ok((a, b))
}

/// `a < b` and its siblings.
#[inline]
pub(crate) fn compare(
    invoke: &mut dyn Invoke,
    op: CompareOp,
    a: &JsValue,
    b: &JsValue,
) -> Result<bool, Error> {
    if let (JsValue::Number(a), JsValue::Number(b)) = (a, b) {
        return Ok(value::compare_numbers(op, *a, *b));
    }
    let (a, b) = operands(invoke, a, b, Hint::Number)?;
    value::compare(op, &a, &b)
}

/// `a == b`: an object compared with a primitive other than `null` and
/// `undefined` becomes a primitive first.
pub(crate) fn loose_equals(
    invoke: &mut dyn Invoke,
    a: &JsValue,
    b: &JsValue,
) -> Result<bool, Error> {
    let primitive = |value: &JsValue| {
        matches!(
            value,
            JsValue::String(_)
                | JsValue::IllFormed(_)
                | JsValue::Number(_)
                | JsValue::Boolean(_)
                | JsValue::Symbol(_)
        )
    };
    let a = if a.as_object().is_some() && primitive(b) {
        to_primitive(invoke, a, Hint::Default)?
    } else {
        a.clone()
    };
    let b = if b.as_object().is_some() && primitive(&a) {
        to_primitive(invoke, b, Hint::Default)?
    } else {
        b.clone()
    };
    value::loose_equals(&a, &b)
}

/// `Array.prototype.join` of an array whose elements may run the
/// script's code when converted; an array already being joined, as in a
/// cycle, gives the empty string.
pub(crate) fn join(
    invoke: &mut dyn Invoke,
    array: &heap::ObjectRef,
    separator: &JsValue,
) -> Result<JsValue, Error> {
    if !heap::needs_script(&JsValue::Object(array.clone())) {
        return heap::array_join(array, separator);
    }
    if !heap::enter_join(array) {
        return Ok(JsValue::string(""));
    }
    let result = (|| {
        let mut text = heap::Joined::new();
        let mut index = 0;
        while index < heap::array_length(array) {
            if index > 0 {
                text.push_value(separator)?;
            }
            let element = heap::get(
                &JsValue::Object(array.clone()),
                &PropertyKey::Index(u32::try_from(index).unwrap_or(u32::MAX)),
            )?;
            if !matches!(element, JsValue::Undefined | JsValue::Null) {
                text.push_value(&to_string_value(invoke, &element)?)?;
            }
            invoke.charge(text.bytes() / 64 + 1)?;
            index += 1;
        }
        Ok(text.finish())
    })();
    heap::leave_join(array);
    result
}
