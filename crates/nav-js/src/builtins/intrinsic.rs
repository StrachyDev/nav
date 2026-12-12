// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The operations the parser writes when it turns destructuring, spread
//! and `for...of` into simpler code.
//!
//! Scripts cannot define `Symbol.iterator` yet, so every iterable is one of
//! the engine's: iterating an array reads its elements by index while its
//! length allows, which is what an array iterator does, and a string gives
//! its code points.

use std::sync::Arc;

use super::{Invoke, type_error};
use crate::ast::{Intrinsic, IterKind};
use crate::heap::{self, ObjectRef, PropertyKey};
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind};

/// Runs `op` on its evaluated operands.
pub(crate) fn run(
    op: &Intrinsic,
    invoke: &mut dyn Invoke,
    mut args: Vec<JsValue>,
) -> Result<JsValue, Error> {
    let first = args.first().cloned().unwrap_or(JsValue::Undefined);
    match op {
        Intrinsic::Iterate { live, kind, text } => iterate(&first, *live, *kind, text),
        Intrinsic::RequireObject { key, text, nested } => match first {
            JsValue::Undefined | JsValue::Null => {
                let what = value::type_name(&first);
                Err(type_error(match (key, nested) {
                    (Some(key), true) => {
                        format!("Cannot read properties of {what} (reading '{key}')")
                    }
                    (Some(key), false) => format!(
                        "Cannot destructure property '{key}' of '{}' as it is {what}.",
                        text.as_deref().unwrap_or(what)
                    ),
                    (None, _) => format!(
                        "Cannot destructure '{}' as it is {what}.",
                        text.as_deref().unwrap_or(what)
                    ),
                }))
            }
            other => Ok(other),
        },
        Intrinsic::ObjectRest => {
            let excluded = args
                .iter()
                .skip(1)
                .map(heap::property_key)
                .collect::<Result<Vec<_>, _>>()?;
            let target = heap::new_object(Vec::new())?;
            copy_properties(invoke, &target, &first, &excluded)?;
            Ok(JsValue::Object(target))
        }
        Intrinsic::ArrayRest(from) => {
            let elements = match &first {
                JsValue::Object(array) => heap::array_values(array),
                _ => Vec::new(),
            };
            let rest = elements.into_iter().skip(*from).collect();
            Ok(JsValue::Object(heap::new_array(rest)?))
        }
        Intrinsic::ForInKeys => {
            let keys = heap::for_in_keys(&first)?;
            invoke.charge(keys.len())?;
            let keys = keys.into_iter().map(JsValue::String).collect();
            Ok(JsValue::Object(heap::new_array(keys)?))
        }
        Intrinsic::ForInHas => {
            let key = args.get(1).cloned().unwrap_or(JsValue::Undefined);
            Ok(JsValue::Boolean(match &first {
                JsValue::String(text) => match heap::property_key(&key)? {
                    PropertyKey::Index(index) => (index as usize) < text.encode_utf16().count(),
                    PropertyKey::Name(_) => false,
                },
                JsValue::Object(_) | JsValue::Function(_) => heap::has_in(&key, &first)?,
                _ => false,
            }))
        }
        Intrinsic::Spread(mask) => {
            let mut values = Vec::with_capacity(args.len());
            for (value, spread) in args.into_iter().zip(mask.iter()) {
                match (value, spread) {
                    (JsValue::Object(array), true) => values.extend(heap::array_values(&array)),
                    (value, _) => values.push(value),
                }
            }
            invoke.charge(values.len())?;
            Ok(JsValue::Object(heap::new_array(values)?))
        }
        Intrinsic::Iterator { kind, text } => iterator(&first, *kind, text),
        Intrinsic::RegExp { pattern, flags } => super::regexp_literal(pattern, *flags),
        Intrinsic::RealmGet(name) => crate::realm::get(name),
        Intrinsic::RealmTypeof(name) => crate::realm::type_of(name),
        Intrinsic::RealmSet { name, strict } => {
            crate::realm::set(name, first.clone(), *strict)?;
            Ok(first)
        }
        Intrinsic::RealmUpdate {
            name,
            increment,
            prefix,
        } => {
            let old = super::convert::to_number(invoke, &crate::realm::get_for_update(name)?)?;
            let new = if *increment { old + 1.0 } else { old - 1.0 };
            crate::realm::set(name, JsValue::Number(new), true)?;
            Ok(JsValue::Number(if *prefix { new } else { old }))
        }
        Intrinsic::IterNext => {
            let JsValue::Object(iterator) = &first else {
                return Err(Error::new(ErrorKind::Internal, "no iterator"));
            };
            Ok(JsValue::Boolean(step(iterator)?))
        }
        Intrinsic::IterValue => match &first {
            JsValue::Object(iterator) => Ok(heap::internal_slot(iterator, CURRENT)),
            _ => Err(Error::new(ErrorKind::Internal, "no iterator")),
        },
        Intrinsic::IterClose => {
            if let JsValue::Object(iterator) = &first {
                close(iterator);
            }
            Ok(JsValue::Undefined)
        }
        Intrinsic::Apply(text) => {
            let list = arguments(args.get(2))?;
            let this = args.get(1).cloned().unwrap_or(JsValue::Undefined);
            invoke.invoke(&first, this, list, text)
        }
        Intrinsic::Construct(text) => {
            let list = arguments(args.get(1))?;
            args.clear();
            invoke.construct(first, list, text)
        }
    }
}

// The slots of a hidden iterator: what it iterates, where it is (an index
// or a cursor's handle), the value it is at, and what it iterates.
const SOURCE: usize = 0;
const PLACE: usize = 1;
const CURRENT: usize = 2;
const KIND: usize = 3;
const ARRAY: f64 = 0.0;
const MAP: f64 = 1.0;
const SET: f64 = 2.0;
const DONE: f64 = 3.0;

/// The hidden iterator `for...of` walks `value` with.
fn iterator(value: &JsValue, kind: IterKind, text: &str) -> Result<JsValue, Error> {
    let (source, place, tag) = match value {
        JsValue::Object(_) if heap::is_array(value) => (value.clone(), 0.0, ARRAY),
        JsValue::String(_) => (iterate(value, false, kind, text)?, 0.0, ARRAY),
        JsValue::Object(object) => match heap::internal_kind(object) {
            Some(found @ (heap::Internal::Map | heap::Internal::Set)) => {
                let handle = super::collection::open_cursor(object)?;
                let tag = if found == heap::Internal::Map {
                    MAP
                } else {
                    SET
                };
                (value.clone(), handle as f64, tag)
            }
            _ => return Err(not_iterable(value, kind, text)),
        },
        other => return Err(not_iterable(other, kind, text)),
    };
    let slots = vec![
        source,
        JsValue::Number(place),
        JsValue::Undefined,
        JsValue::Number(tag),
    ];
    Ok(JsValue::Object(heap::new_array(slots)?))
}

fn number_slot(iterator: &ObjectRef, slot: usize) -> f64 {
    match heap::internal_slot(iterator, slot) {
        JsValue::Number(number) => number,
        _ => DONE,
    }
}

/// Moves `iterator` on: whether it found a value. Once done, it stays done.
fn step(iterator: &ObjectRef) -> Result<bool, Error> {
    let tag = number_slot(iterator, KIND);
    let JsValue::Object(source) = heap::internal_slot(iterator, SOURCE) else {
        return Ok(false);
    };
    let place = number_slot(iterator, PLACE) as usize;
    if tag == ARRAY {
        if place < heap::array_length(&source) {
            let index = u32::try_from(place).unwrap_or(u32::MAX);
            let value = heap::get(&JsValue::Object(source), &PropertyKey::Index(index))?;
            heap::set_internal_slot(iterator, CURRENT, value);
            heap::set_internal_slot(iterator, PLACE, JsValue::Number((place + 1) as f64));
            return Ok(true);
        }
    } else if tag == MAP || tag == SET {
        if let Some((key, value)) = super::collection::cursor_next(&source, place)? {
            let current = if tag == MAP {
                JsValue::Object(heap::new_array(vec![key, value])?)
            } else {
                key
            };
            heap::set_internal_slot(iterator, CURRENT, current);
            return Ok(true);
        }
        super::collection::close_cursor(&source, place);
    }
    heap::set_internal_slot(iterator, KIND, JsValue::Number(DONE));
    heap::set_internal_slot(iterator, CURRENT, JsValue::Undefined);
    Ok(false)
}

/// Ends `iterator`, giving up a map's cursor.
fn close(iterator: &ObjectRef) {
    let tag = number_slot(iterator, KIND);
    if (tag == MAP || tag == SET)
        && let JsValue::Object(source) = heap::internal_slot(iterator, SOURCE)
    {
        super::collection::close_cursor(&source, number_slot(iterator, PLACE) as usize);
    }
    heap::set_internal_slot(iterator, KIND, JsValue::Number(DONE));
}

/// The elements of an argument list an intrinsic built.
fn arguments(list: Option<&JsValue>) -> Result<Vec<JsValue>, Error> {
    match list {
        Some(JsValue::Object(array)) => Ok(heap::array_values(array)),
        _ => Err(Error::new(ErrorKind::Internal, "no argument list")),
    }
}

/// What iterating `value` gives, or V8's error for a value that is not
/// iterable.
fn iterate(value: &JsValue, live: bool, kind: IterKind, text: &str) -> Result<JsValue, Error> {
    match value {
        JsValue::Object(array) if heap::is_array(value) => {
            if live {
                Ok(value.clone())
            } else {
                Ok(JsValue::Object(heap::new_array(heap::array_values(array))?))
            }
        }
        JsValue::String(text) => {
            let points = text
                .chars()
                .map(|point| JsValue::String(Arc::from(point.to_string())))
                .collect();
            Ok(JsValue::Object(heap::new_array(points)?))
        }
        // A map or a set gives what its iterator would, all at once: no
        // code of the script runs in between.
        JsValue::Object(object)
            if matches!(
                heap::internal_kind(object),
                Some(heap::Internal::Map | heap::Internal::Set)
            ) =>
        {
            let mut values = Vec::new();
            super::collection::iterate_live(object, |item| {
                values.push(item);
                Ok(())
            })?;
            Ok(JsValue::Object(heap::new_array(values)?))
        }
        other => Err(not_iterable(other, kind, text)),
    }
}

fn not_iterable(value: &JsValue, kind: IterKind, text: &str) -> Error {
    match kind {
        IterKind::Text => type_error(format!("{text} is not iterable")),
        IterKind::Call => match value {
            JsValue::Undefined | JsValue::Null => type_error(format!(
                "{text} is not iterable (cannot read property {})",
                value::type_name(value)
            )),
            _ => type_error(
                "Spread syntax requires ...iterable[Symbol.iterator] to be a function".to_owned(),
            ),
        },
        IterKind::Value => {
            // V8 shows the type of the value, and a primitive's value.
            let shown = match value {
                JsValue::Undefined => "undefined".to_owned(),
                JsValue::Null => "object null".to_owned(),
                JsValue::Object(_) => "object".to_owned(),
                JsValue::Function(_) => "function".to_owned(),
                other => format!(
                    "{} {}",
                    value::type_of(other),
                    value::to_js_string(other)
                        .map_or_else(|_| String::new(), |text| text.to_string())
                ),
            };
            type_error(format!(
                "{shown} is not iterable (cannot read property Symbol(Symbol.iterator))"
            ))
        }
        IterKind::Property => match value {
            JsValue::Undefined | JsValue::Null => type_error(format!(
                "Cannot destructure property 'Symbol(Symbol.iterator)' of '{text}' as it is {}.",
                value::type_name(value)
            )),
            _ => type_error(format!(
                "{text} is not iterable (cannot read property Symbol(Symbol.iterator))"
            )),
        },
    }
}

/// `CopyDataProperties`: the own enumerable properties of `source`, read
/// through its getters, defined on `target`.
pub(crate) fn copy_properties(
    invoke: &mut dyn Invoke,
    target: &ObjectRef,
    source: &JsValue,
    excluded: &[PropertyKey],
) -> Result<(), Error> {
    let keys: Vec<Arc<str>> = match source {
        JsValue::Undefined | JsValue::Null | JsValue::Number(_) | JsValue::Boolean(_) => {
            return Ok(());
        }
        JsValue::String(text) => (0..text.encode_utf16().count())
            .map(|index| Arc::from(index.to_string()))
            .collect(),
        JsValue::Object(object) | JsValue::Function(object) => heap::own_keys(object)?,
    };
    invoke.charge(keys.len())?;
    for key in keys {
        let key = PropertyKey::from_name(key);
        if excluded.contains(&key) {
            continue;
        }
        let value = super::get(invoke, source, &key)?;
        heap::define(&JsValue::Object(target.clone()), key, value)?;
    }
    Ok(())
}
