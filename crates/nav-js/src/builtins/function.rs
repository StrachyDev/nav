// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `Function.prototype`: `call`, `apply`, `bind` and `toString`.

use super::{Args, Builtin, index_key, type_error};
use crate::heap::{self, Callable};
use crate::value::JsValue;
use crate::{Error, ErrorKind};

pub(super) fn call(builtin: Builtin, mut cx: Args<'_>) -> Result<JsValue, Error> {
    match builtin {
        Builtin::FunctionConstructor => Err(super::unsupported(
            "the `Function` constructor compiles code at run time, which is not supported",
        )),
        // `f.call(5)` with `f` not a function reports the whole callee.
        Builtin::Call => {
            let mut args = std::mem::take(&mut cx.args).into_iter();
            let this_arg = args.next().unwrap_or(JsValue::Undefined);
            let this = cx.this.clone();
            cx.invoke.invoke(&this, this_arg, args.collect(), cx.text)
        }
        Builtin::Apply => {
            if !matches!(cx.this, JsValue::Function(_)) {
                return Err(type_error(format!("{} is not a function", cx.text)));
            }
            let this_arg = cx.arg(0);
            let list = match cx.arg(1) {
                JsValue::Undefined | JsValue::Null => Vec::new(),
                list => list_from_array_like(&mut cx, &list)?,
            };
            let this = cx.this.clone();
            cx.invoke.invoke(&this, this_arg, list, cx.text)
        }
        Builtin::Bind => {
            let JsValue::Function(target) = &cx.this else {
                return Err(type_error("Bind must be called on a function"));
            };
            let mut args = std::mem::take(&mut cx.args).into_iter();
            let this_arg = args.next().unwrap_or(JsValue::Undefined);
            let bound: Vec<JsValue> = args.collect();
            let (length, depth, base) = heap::bind_signature(target, bound.len());
            let mut elements = Vec::with_capacity(bound.len() + 2);
            elements.push(cx.this.clone());
            elements.push(this_arg);
            elements.extend(bound);
            let callable = Callable::Bound {
                depth,
                base,
                length,
            };
            let function = heap::new_function(callable, elements)?;
            heap::inherit_prototype(&function, target)?;
            Ok(JsValue::Function(function))
        }
        Builtin::FunctionToString => match &cx.this {
            JsValue::Function(function) => Ok(JsValue::String(heap::function_source(function))),
            _ => Err(type_error(
                "Function.prototype.toString requires that 'this' be a Function",
            )),
        },
        _ => Err(Error::new(ErrorKind::Internal, "not a function method")),
    }
}

/// `CreateListFromArrayLike`: the elements `0` to `length - 1` of an object.
fn list_from_array_like(cx: &mut Args<'_>, list: &JsValue) -> Result<Vec<JsValue>, Error> {
    if list.as_object().is_none() {
        return Err(type_error("CreateListFromArrayLike called on non-object"));
    }
    let length = cx.length_of(list)?;
    let mut values = Vec::with_capacity(length);
    for index in 0..length {
        values.push(cx.get(list, &index_key(index))?);
    }
    Ok(values)
}
