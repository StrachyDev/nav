// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The operations the parser writes when it turns destructuring, spread
//! and `for...of` into simpler code.
//!
//! Scripts cannot define `Symbol.iterator` yet, so every iterable is one of
//! the engine's: arrays, strings, maps, sets and iterator objects (see
//! [`super::iterator`]). Iterating an array reads its elements by index
//! while its length allows, which is what an array iterator does, and a
//! string gives its code points.

use std::sync::Arc;

use super::iterator::{self, Iterable};
use super::{Invoke, type_error};
use crate::ast::{EVERY, Intrinsic, IterKind, IterMode};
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
        Intrinsic::Iterate {
            mode,
            kind,
            count,
            text,
        } => iterate(invoke, &first, *mode, *kind, *count, text),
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
            let rest = match &first {
                JsValue::Object(array) if heap::is_array(&first) => {
                    heap::array_values(array).into_iter().skip(*from).collect()
                }
                JsValue::Object(holder) => iterator::drain(invoke, holder, None)?,
                _ => Vec::new(),
            };
            Ok(JsValue::Object(heap::new_array(rest)?))
        }
        Intrinsic::IterAt(index) => match &first {
            JsValue::Object(_) if heap::is_array(&first) => {
                super::get(invoke, &first, &super::index_key(*index))
            }
            JsValue::Object(holder) => {
                Ok(iterator::step(invoke, holder)?.unwrap_or(JsValue::Undefined))
            }
            _ => Err(Error::new(ErrorKind::Internal, "no iterator")),
        },
        Intrinsic::ForInKeys => {
            let keys = heap::for_in_keys(&first)?;
            invoke.charge(keys.len())?;
            let keys = keys.into_iter().map(JsValue::String).collect();
            Ok(JsValue::Object(heap::new_array(keys)?))
        }
        Intrinsic::PropertyKey => Ok(match super::convert::property_key(invoke, &first)? {
            PropertyKey::Index(index) => JsValue::String(Arc::from(index.to_string())),
            PropertyKey::Name(name) => JsValue::String(name),
            PropertyKey::Symbol(symbol) => JsValue::Symbol(symbol),
        }),
        Intrinsic::NameFunction(prefix) => {
            let key = args.get(1).cloned().unwrap_or(JsValue::Undefined);
            let name = match &key {
                JsValue::Symbol(symbol) => match symbol.description() {
                    Some(text) => format!("[{text}]"),
                    None => String::new(),
                },
                other => value::to_js_string(other)?.to_string(),
            };
            let name = match prefix {
                Some(prefix) => format!("{prefix} {name}"),
                None => name,
            };
            if let JsValue::Function(function) = &first {
                heap::rename_function(function, Arc::from(name));
            }
            Ok(first)
        }
        Intrinsic::ForInHas => {
            let key = args.get(1).cloned().unwrap_or(JsValue::Undefined);
            Ok(JsValue::Boolean(match &first {
                JsValue::String(_) | JsValue::IllFormed(_) => match heap::property_key(&key)? {
                    PropertyKey::Index(index) => (index as usize) < first.string_length(),
                    PropertyKey::Name(_) | PropertyKey::Symbol(_) => false,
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
        Intrinsic::Iterator { kind, text } => match iterator::classify(&first)? {
            Some(iterable) => Ok(JsValue::Object(iterator::hidden(iterable)?)),
            None => Err(not_iterable(&first, *kind, text)),
        },
        Intrinsic::RegExp { pattern, flags } => super::regexp_literal(pattern, *flags),
        Intrinsic::RealmGet(name) => crate::realm::get(invoke, name),
        Intrinsic::RealmTypeof(name) => crate::realm::type_of(invoke, name),
        Intrinsic::RealmSet { name, strict } => {
            crate::realm::set(invoke, name, first.clone(), *strict)?;
            Ok(first)
        }
        Intrinsic::GlobalThis => crate::realm::global_object()
            .map(JsValue::Object)
            .ok_or_else(|| Error::new(ErrorKind::Internal, "a realm without global object")),
        Intrinsic::RealmUpdate {
            name,
            increment,
            prefix,
        } => {
            let old = crate::realm::get(invoke, name)?;
            let old = super::convert::to_number(invoke, &old)?;
            let new = if *increment { old + 1.0 } else { old - 1.0 };
            crate::realm::set(invoke, name, JsValue::Number(new), true)?;
            Ok(JsValue::Number(if *prefix { new } else { old }))
        }
        Intrinsic::IterNext => {
            let JsValue::Object(hidden) = &first else {
                return Err(Error::new(ErrorKind::Internal, "no iterator"));
            };
            Ok(JsValue::Boolean(iterator::advance(invoke, hidden)?))
        }
        Intrinsic::IterValue => match &first {
            JsValue::Object(hidden) => Ok(iterator::current(hidden)),
            _ => Err(Error::new(ErrorKind::Internal, "no iterator")),
        },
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

/// What iterating `value` gives, handed over as `mode` says, or V8's error
/// for a value that is not iterable.
fn iterate(
    invoke: &mut dyn Invoke,
    value: &JsValue,
    mode: IterMode,
    kind: IterKind,
    count: u32,
    text: &str,
) -> Result<JsValue, Error> {
    let Some(iterable) = iterator::classify(value)? else {
        return Err(not_iterable(value, kind, text));
    };
    let most = (count != EVERY).then_some(count as usize);
    let values = match (iterable, mode) {
        // No code runs between the reads of a pattern that takes: the
        // array itself is read as its iterator would read it.
        (Iterable::Array(_), IterMode::Take | IterMode::Share) => {
            return Ok(value.clone());
        }
        (Iterable::Array(array), IterMode::Copy) => heap::array_values(&array),
        // Strings do not change: their code points can be read by index.
        (Iterable::String(text), IterMode::Copy | IterMode::Take | IterMode::Share) => text
            .chars()
            .map(|point| JsValue::String(Arc::from(point.to_string())))
            .collect(),
        // An iterator object the script holds is stepped as the pattern
        // reads it.
        (iterable @ Iterable::Iterator(_), IterMode::Share) | (iterable, IterMode::Step) => {
            return Ok(JsValue::Object(iterator::open(iterable)?));
        }
        (iterable, IterMode::Copy) => iterator::drain(invoke, &iterator::open(iterable)?, None)?,
        (iterable, IterMode::Take | IterMode::Share) => {
            iterator::drain(invoke, &iterator::open(iterable)?, most)?
        }
    };
    Ok(JsValue::Object(heap::new_array(values)?))
}

fn not_iterable(value: &JsValue, kind: IterKind, text: &str) -> Error {
    match kind {
        IterKind::Text => type_error(format!("{text} is not iterable")),
        IterKind::CallResult => type_error(format!(
            "{text} is not a function or its return value is not iterable"
        )),
        IterKind::Unknown => Error::new(
            ErrorKind::Unsupported,
            "the error for iterating this value is not supported yet",
        ),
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
                // A function in V8, a namespace here.
                JsValue::Object(object)
                    if heap::namespace_of(object) == Some(super::Global::FunctionPrototype) =>
                {
                    "function".to_owned()
                }
                JsValue::Object(_) => "object".to_owned(),
                JsValue::Function(_) => "function".to_owned(),
                // V8 shows only the type of a symbol.
                JsValue::Symbol(_) => "symbol".to_owned(),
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
    let (keys, symbols): (Vec<Arc<str>>, _) = match source {
        JsValue::Undefined
        | JsValue::Null
        | JsValue::Number(_)
        | JsValue::Boolean(_)
        | JsValue::Symbol(_) => {
            return Ok(());
        }
        JsValue::String(_) | JsValue::IllFormed(_) => (
            (0..source.string_length())
                .map(|index| Arc::from(index.to_string()))
                .collect(),
            Vec::new(),
        ),
        JsValue::Object(object) | JsValue::Function(object) => {
            (heap::own_keys(object)?, heap::own_symbols(object, true))
        }
    };
    invoke.charge(keys.len() + symbols.len())?;
    let keys = keys
        .into_iter()
        .map(PropertyKey::from_name)
        .chain(symbols.into_iter().map(PropertyKey::Symbol));
    for key in keys {
        if excluded.contains(&key) {
            continue;
        }
        let value = super::get(invoke, source, &key)?;
        heap::define(&JsValue::Object(target.clone()), key, value)?;
    }
    Ok(())
}
