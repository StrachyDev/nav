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
        JsValue::Number(_) | JsValue::Boolean(_) => Ok(Vec::new()),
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
                for key in own_keys(source)? {
                    let key = PropertyKey::from_name(key);
                    let value = cx.get(source, &key)?;
                    cx.set(&target, &key, value)?;
                }
            }
            target
        }
        Builtin::ObjectFromEntries => {
            let entries = cx.arg(0);
            let JsValue::Object(list) = &entries else {
                return Err(match entries {
                    JsValue::Undefined | JsValue::Null => type_error(format!(
                        "{} is not iterable (cannot read property Symbol(Symbol.iterator))",
                        value::type_name(&entries)
                    )),
                    _ => unsupported(
                        "`Object.fromEntries` of something other than an array is not supported yet",
                    ),
                });
            };
            if !heap::is_array(&entries) {
                return Err(unsupported(
                    "`Object.fromEntries` of something other than an array is not supported yet",
                ));
            }
            let result = JsValue::Object(heap::new_object(Vec::new())?);
            for entry in heap::array_values(list) {
                if entry.as_object().is_none() {
                    return Err(type_error(format!(
                        "Iterator value {} is not an entry object",
                        value::to_js_string(&entry)?
                    )));
                }
                let key = cx.get(&entry, &index_key(0))?;
                let value = cx.get(&entry, &index_key(1))?;
                cx.set(&result, &heap::property_key(&key)?, value)?;
            }
            result
        }
        Builtin::ObjectHasOwnProperty => {
            let key = heap::property_key(&cx.arg(0))?;
            JsValue::Boolean(match &cx.this {
                JsValue::Undefined | JsValue::Null => return Err(null_error()),
                JsValue::String(text) => match &key {
                    PropertyKey::Index(index) => (*index as usize) < text.encode_utf16().count(),
                    PropertyKey::Name(name) => &**name == "length",
                },
                JsValue::Number(_) | JsValue::Boolean(_) => false,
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
                JsValue::Function(_) => "Function".to_owned(),
                JsValue::Object(object) => heap::tag(object).to_owned(),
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
