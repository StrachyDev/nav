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
        JsValue::Object(object)
            if matches!(
                heap::internal_kind(object),
                Some(heap::Internal::Map | heap::Internal::Set)
            ) =>
        {
            Err(Error::new(
                ErrorKind::Unsupported,
                "iterating this kind of object is not supported yet",
            ))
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
