// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `Object` and the methods of `Object.prototype` the engine provides.
//!
//! Primitives would need wrapper objects for some of them (`Object(1)`,
//! `Object.assign(1)`); those cases are unsupported.

use std::sync::Arc;

use super::{Args, Builtin, Member, index_key, type_error, unsupported};
use crate::heap::{self, MAX_ARRAY_LENGTH, PropertyKey};
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind};

pub(super) fn static_member(name: &str) -> Option<Member> {
    Some(Member::Function(match name {
        "keys" => Builtin::ObjectKeys,
        "values" => Builtin::ObjectValues,
        "entries" => Builtin::ObjectEntries,
        "assign" => Builtin::ObjectAssign,
        "fromEntries" => Builtin::ObjectFromEntries,
        "create" => Builtin::ObjectCreate,
        "getPrototypeOf" => Builtin::ObjectGetPrototypeOf,
        "setPrototypeOf" => Builtin::ObjectSetPrototypeOf,
        "defineProperty" => Builtin::ObjectDefineProperty,
        "defineProperties" => Builtin::ObjectDefineProperties,
        "getOwnPropertyNames" => Builtin::ObjectGetOwnPropertyNames,
        "getOwnPropertySymbols" => Builtin::ObjectGetOwnPropertySymbols,
        "getOwnPropertyDescriptor" => Builtin::ObjectGetOwnPropertyDescriptor,
        _ => return None,
    }))
}

pub(super) fn method(name: &str) -> Option<Builtin> {
    Some(match name {
        "hasOwnProperty" => Builtin::ObjectHasOwnProperty,
        "toString" => Builtin::ObjectToString,
        "valueOf" => Builtin::ObjectValueOf,
        _ => return None,
    })
}

/// `Object.defineProperty(object, key, descriptor)` for a new property of
/// a plain object.
fn define_property(cx: &mut Args<'_>) -> Result<JsValue, Error> {
    let target = cx.arg(0);
    let Some(object) = target.as_object().cloned() else {
        return Err(type_error("Object.defineProperty called on non-object"));
    };
    let key = cx.arg(1);
    let key = super::convert::property_key(cx.invoke, &key)?;
    let definition = to_definition(cx, &cx.arg(2))?;
    define_checked(&target, &object, &key, definition)?;
    Ok(target)
}

/// `Object.defineProperties`: every descriptor is read before any
/// property is defined, as the standard orders it.
fn define_properties(cx: &mut Args<'_>) -> Result<JsValue, Error> {
    let target = cx.arg(0);
    let Some(object) = target.as_object().cloned() else {
        return Err(type_error("Object.defineProperties called on non-object"));
    };
    let properties = cx.arg(1);
    let symbols = match properties.as_object() {
        Some(object) => heap::own_symbols(object, true),
        None => Vec::new(),
    };
    let keys: Vec<PropertyKey> = own_keys(&properties)?
        .into_iter()
        .map(PropertyKey::from_name)
        .chain(symbols.into_iter().map(PropertyKey::Symbol))
        .collect();
    let mut definitions = Vec::with_capacity(keys.len());
    for key in keys {
        let descriptor = cx.get(&properties, &key)?;
        definitions.push((key, to_definition(cx, &descriptor)?));
    }
    for (key, definition) in definitions {
        define_checked(&target, &object, &key, definition)?;
    }
    Ok(target)
}

/// Defines what a descriptor says, where the engine can do it exactly.
fn define_checked(
    target: &JsValue,
    object: &heap::ObjectRef,
    key: &PropertyKey,
    definition: heap::Definition,
) -> Result<(), Error> {
    // A function's `length`, `name` and `prototype` are special; its other
    // properties are ordinary ones.
    let special_function_key = matches!(target, JsValue::Function(_))
        && matches!(key, PropertyKey::Name(name) if matches!(&**name, "length" | "name" | "prototype"));
    if heap::is_array(target) || special_function_key {
        return Err(unsupported(
            "`Object.defineProperty` on an array, or on the `length`, `name` or `prototype` of a function, is not supported yet",
        ));
    }
    if heap::has_own(object, key)? {
        return Err(unsupported(
            "redefining an existing property with `Object.defineProperty` is not supported yet",
        ));
    }
    heap::define_own(object, key, definition)
}

/// `ToPropertyDescriptor`: the fields read in the standard's order.
fn to_definition(cx: &mut Args<'_>, descriptor: &JsValue) -> Result<heap::Definition, Error> {
    if descriptor.as_object().is_none() {
        return Err(type_error(format!(
            "Property description must be an object: {}",
            value::to_js_string(descriptor)?
        )));
    }
    let mut field = |name: &str| -> Result<Option<JsValue>, Error> {
        if heap::has_in(&JsValue::String(Arc::from(name)), descriptor)? {
            Ok(Some(
                cx.get(descriptor, &PropertyKey::Name(Arc::from(name)))?,
            ))
        } else {
            Ok(None)
        }
    };
    let enumerable = field("enumerable")?;
    let configurable = field("configurable")?;
    let value = field("value")?;
    let writable = field("writable")?;
    let get = field("get")?;
    let set = field("set")?;
    let flag = |value: Option<JsValue>| value.is_some_and(|value| value::to_boolean(&value));
    let enumerable = flag(enumerable);
    let configurable = flag(configurable);
    if get.is_some() || set.is_some() {
        if value.is_some() || writable.is_some() {
            return Err(type_error(
                "Invalid property descriptor. Cannot both specify accessors and a value or writable attribute, #<Object>",
            ));
        }
        for (name, function) in [("Getter", &get), ("Setter", &set)] {
            if let Some(function) = function
                && !matches!(function, JsValue::Undefined | JsValue::Function(_))
            {
                return Err(type_error(format!(
                    "{name} must be a function: {}",
                    value::to_js_string(function)?
                )));
            }
        }
        return Ok(heap::Definition::Accessor {
            get: Some(get.unwrap_or(JsValue::Undefined)),
            set: Some(set.unwrap_or(JsValue::Undefined)),
            enumerable,
            configurable,
        });
    }
    Ok(heap::Definition::Data {
        value: value.unwrap_or(JsValue::Undefined),
        enumerable,
        writable: flag(writable),
        configurable,
    })
}

fn null_error() -> Error {
    type_error("Cannot convert undefined or null to object")
}

/// The own enumerable string keys of `value` after `ToObject`.
fn own_keys(value: &JsValue) -> Result<Vec<Arc<str>>, Error> {
    match value {
        JsValue::Undefined | JsValue::Null => Err(null_error()),
        JsValue::String(text) => {
            let length = text.encode_utf16().count();
            if length > MAX_ARRAY_LENGTH {
                return Err(Error::new(ErrorKind::Limit, "an array grew too long"));
            }
            Ok((0..length)
                .map(|index| Arc::from(index.to_string()))
                .collect())
        }
        JsValue::Number(_) | JsValue::Boolean(_) | JsValue::Symbol(_) => Ok(Vec::new()),
        JsValue::Object(object) | JsValue::Function(object) => heap::own_keys(object),
    }
}

pub(super) fn call(builtin: Builtin, mut cx: Args<'_>) -> Result<JsValue, Error> {
    Ok(match builtin {
        Builtin::ObjectConstructor => match cx.arg(0) {
            JsValue::Undefined | JsValue::Null => JsValue::Object(heap::new_object(Vec::new())?),
            value if value.as_object().is_some() => value,
            _ => {
                return Err(unsupported(
                    "wrapper objects of primitives are not supported yet",
                ));
            }
        },
        Builtin::ObjectKeys => {
            let keys = own_keys(&cx.arg(0))?;
            JsValue::Object(heap::new_array(
                keys.into_iter().map(JsValue::String).collect(),
            )?)
        }
        Builtin::ObjectValues | Builtin::ObjectEntries => {
            let object = cx.arg(0);
            let keys = own_keys(&object)?;
            let mut out = Vec::with_capacity(keys.len());
            for key in keys {
                let value = cx.get(&object, &PropertyKey::from_name(Arc::clone(&key)))?;
                out.push(if builtin == Builtin::ObjectValues {
                    value
                } else {
                    JsValue::Object(heap::new_array(vec![JsValue::String(key), value])?)
                });
            }
            JsValue::Object(heap::new_array(out)?)
        }
        Builtin::ObjectAssign => {
            let target = cx.arg(0);
            match &target {
                JsValue::Undefined | JsValue::Null => return Err(null_error()),
                value if value.as_object().is_none() => {
                    return Err(unsupported(
                        "wrapper objects of primitives are not supported yet",
                    ));
                }
                _ => {}
            }
            let sources: Vec<JsValue> = cx.args.iter().skip(1).cloned().collect();
            for source in &sources {
                if matches!(source, JsValue::Undefined | JsValue::Null) {
                    continue;
                }
                let symbols = match source.as_object() {
                    Some(object) => heap::own_symbols(object, true),
                    None => Vec::new(),
                };
                let keys = own_keys(source)?
                    .into_iter()
                    .map(PropertyKey::from_name)
                    .chain(symbols.into_iter().map(PropertyKey::Symbol));
                for key in keys {
                    let value = cx.get(source, &key)?;
                    cx.set(&target, &key, value)?;
                }
            }
            target
        }
        Builtin::ObjectFromEntries => {
            let entries = cx.arg(0);
            // V8 names neither.
            if matches!(entries, JsValue::Undefined | JsValue::Null) {
                return Err(type_error("undefined is not iterable"));
            }
            let Some(iterable) = super::iterator::classify(&entries)? else {
                return Err(super::collection::not_iterable(&entries));
            };
            let result = JsValue::Object(heap::new_object(Vec::new())?);
            // One entry at a time, as the iterator gives them: a getter of
            // an entry may change what is iterated.
            let iterator = super::iterator::open(iterable)?;
            while let Some(entry) = super::iterator::step(cx.invoke, &iterator)? {
                if entry.as_object().is_none() {
                    return Err(type_error(format!(
                        "Iterator value {} is not an entry object",
                        value::to_js_string(&entry)?
                    )));
                }
                let key = cx.get(&entry, &index_key(0))?;
                let value = cx.get(&entry, &index_key(1))?;
                let key = super::convert::property_key(cx.invoke, &key)?;
                cx.set(&result, &key, value)?;
            }
            result
        }
        Builtin::ObjectCreate => {
            let proto = cx.arg(0);
            if !matches!(proto, JsValue::Null) && proto.as_object().is_none() {
                return Err(type_error(format!(
                    "Object prototype may only be an Object or null: {}",
                    value::to_js_string(&proto)?
                )));
            }
            if !matches!(cx.arg(1), JsValue::Undefined) {
                return Err(unsupported(
                    "the property descriptors of `Object.create` are not supported yet",
                ));
            }
            JsValue::Object(heap::new_object_with_proto(&proto)?)
        }
        Builtin::ObjectGetPrototypeOf => heap::prototype_of(&cx.arg(0))?,
        Builtin::ObjectSetPrototypeOf => {
            let target = cx.arg(0);
            let proto = cx.arg(1);
            if matches!(target, JsValue::Undefined | JsValue::Null) {
                return Err(type_error(
                    "Object.setPrototypeOf called on null or undefined",
                ));
            }
            if !matches!(proto, JsValue::Null) && proto.as_object().is_none() {
                return Err(type_error(format!(
                    "Object prototype may only be an Object or null: {}",
                    value::to_js_string(&proto)?
                )));
            }
            if let JsValue::Object(object) | JsValue::Function(object) = &target {
                heap::set_prototype(object, &proto)?;
            }
            target
        }
        Builtin::ObjectDefineProperty => define_property(&mut cx)?,
        Builtin::ObjectDefineProperties => define_properties(&mut cx)?,
        Builtin::ObjectGetOwnPropertyDescriptor => {
            let target = cx.arg(0);
            if matches!(target, JsValue::Undefined | JsValue::Null) {
                return Err(null_error());
            }
            let key = cx.arg(1);
            let key = super::convert::property_key(cx.invoke, &key)?;
            let definition = match &target {
                JsValue::Object(object) | JsValue::Function(object) => {
                    heap::own_descriptor(object, &key)?
                }
                JsValue::String(text) => {
                    let length = text.encode_utf16().count();
                    match &key {
                        PropertyKey::Index(index) if (*index as usize) < length => {
                            let unit = text.encode_utf16().nth(*index as usize).unwrap_or(0);
                            let Some(ch) = char::from_u32(u32::from(unit)) else {
                                return Err(unsupported("lone surrogates are not supported"));
                            };
                            Some(heap::Definition::Data {
                                value: JsValue::String(Arc::from(ch.to_string())),
                                enumerable: true,
                                writable: false,
                                configurable: false,
                            })
                        }
                        PropertyKey::Name(name) if &**name == "length" => {
                            Some(heap::Definition::Data {
                                value: JsValue::Number(length as f64),
                                enumerable: false,
                                writable: false,
                                configurable: false,
                            })
                        }
                        _ => None,
                    }
                }
                _ => None,
            };
            match definition {
                None => JsValue::Undefined,
                Some(heap::Definition::Data {
                    value,
                    enumerable,
                    writable,
                    configurable,
                }) => JsValue::Object(heap::new_object(vec![
                    (Arc::from("value"), value),
                    (Arc::from("writable"), JsValue::Boolean(writable)),
                    (Arc::from("enumerable"), JsValue::Boolean(enumerable)),
                    (Arc::from("configurable"), JsValue::Boolean(configurable)),
                ])?),
                Some(heap::Definition::Accessor {
                    get,
                    set,
                    enumerable,
                    configurable,
                }) => JsValue::Object(heap::new_object(vec![
                    (Arc::from("get"), get.unwrap_or(JsValue::Undefined)),
                    (Arc::from("set"), set.unwrap_or(JsValue::Undefined)),
                    (Arc::from("enumerable"), JsValue::Boolean(enumerable)),
                    (Arc::from("configurable"), JsValue::Boolean(configurable)),
                ])?),
            }
        }
        Builtin::ObjectGetOwnPropertySymbols => {
            let target = cx.arg(0);
            let symbols = match &target {
                JsValue::Undefined | JsValue::Null => return Err(null_error()),
                JsValue::Object(object) | JsValue::Function(object) => {
                    heap::refuse_builtin_symbols(object)?;
                    heap::own_symbols(object, false)
                }
                _ => Vec::new(),
            };
            JsValue::Object(heap::new_array(
                symbols.into_iter().map(JsValue::Symbol).collect(),
            )?)
        }
        Builtin::ObjectGetOwnPropertyNames => {
            let target = cx.arg(0);
            let names = match &target {
                JsValue::Undefined | JsValue::Null => return Err(null_error()),
                JsValue::Object(object) => heap::own_property_names(object)?,
                JsValue::String(text) => {
                    let mut names: Vec<Arc<str>> = (0..text.encode_utf16().count())
                        .map(|index| Arc::from(index.to_string()))
                        .collect();
                    names.push(Arc::from("length"));
                    names
                }
                JsValue::Number(_) | JsValue::Boolean(_) | JsValue::Symbol(_) => Vec::new(),
                JsValue::Function(function) => match heap::class_own_names(function) {
                    Some(names) => names,
                    None => {
                        return Err(unsupported(
                            "`Object.getOwnPropertyNames` of a function is not supported yet",
                        ));
                    }
                },
            };
            JsValue::Object(heap::new_array(
                names.into_iter().map(JsValue::String).collect(),
            )?)
        }
        Builtin::ObjectHasOwnProperty => {
            let key = cx.arg(0);
            let key = super::convert::property_key(cx.invoke, &key)?;
            JsValue::Boolean(match &cx.this {
                JsValue::Undefined | JsValue::Null => return Err(null_error()),
                JsValue::String(text) => match &key {
                    PropertyKey::Index(index) => (*index as usize) < text.encode_utf16().count(),
                    PropertyKey::Name(name) => &**name == "length",
                    PropertyKey::Symbol(_) => false,
                },
                JsValue::Number(_) | JsValue::Boolean(_) | JsValue::Symbol(_) => false,
                JsValue::Object(object) | JsValue::Function(object) => heap::has_own(object, &key)?,
            })
        }
        Builtin::ObjectToString => {
            let tag = match &cx.this {
                JsValue::Undefined => "Undefined".to_owned(),
                JsValue::Null => "Null".to_owned(),
                JsValue::String(_) => "String".to_owned(),
                JsValue::Number(_) => "Number".to_owned(),
                JsValue::Boolean(_) => "Boolean".to_owned(),
                JsValue::Symbol(_) => "Symbol".to_owned(),
                JsValue::Function(_) => "Function".to_owned(),
                JsValue::Object(object) => match heap::string_tag(object) {
                    Some(tag) => tag.to_string(),
                    None => heap::tag(object).to_owned(),
                },
            };
            JsValue::String(Arc::from(format!("[object {tag}]")))
        }
        Builtin::ObjectValueOf => match std::mem::replace(&mut cx.this, JsValue::Undefined) {
            JsValue::Undefined | JsValue::Null => return Err(null_error()),
            value if value.as_object().is_some() => value,
            _ => {
                return Err(unsupported(
                    "wrapper objects of primitives are not supported yet",
                ));
            }
        },
        _ => return Err(Error::new(ErrorKind::Internal, "not an Object function")),
    })
}
