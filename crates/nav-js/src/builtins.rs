// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Built-in functions.
//!
//! A built-in is a function object like the functions of the script: it can
//! be stored, passed and called. Those that call a function they are given,
//! such as `call`, go back through [`Invoke`], which both interpreters
//! implement, so that the call is counted and limited like any other.

use std::sync::Arc;

use crate::heap::{self, Callable, MAX_ARRAY_LENGTH, PropertyKey};
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Builtin {
    Call,
    Apply,
    Bind,
    FunctionToString,
}

impl Builtin {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Call => "call",
            Self::Apply => "apply",
            Self::Bind => "bind",
            Self::FunctionToString => "toString",
        }
    }

    /// The number of parameters it declares, which its `length` reports.
    pub(crate) fn length(self) -> u32 {
        match self {
            Self::Call | Self::Bind => 1,
            Self::Apply => 2,
            Self::FunctionToString => 0,
        }
    }
}

/// What a built-in needs from the interpreter that runs it.
pub(crate) trait Invoke {
    /// Calls `callee`, which may be any value; `text` names it in the error
    /// thrown when it is not a function.
    fn invoke(
        &mut self,
        callee: &JsValue,
        this: JsValue,
        args: Vec<JsValue>,
        text: &str,
    ) -> Result<JsValue, Error>;
}

fn type_error(message: impl Into<String>) -> Error {
    Error::new(
        ErrorKind::Uncaught,
        format!("TypeError: {}", message.into()),
    )
}

/// Calls `builtin` with `this` and `args`; `text` names the callee of the
/// call, for the errors V8 words with it.
pub(crate) fn call(
    builtin: Builtin,
    invoke: &mut dyn Invoke,
    this: JsValue,
    args: Vec<JsValue>,
    text: &str,
) -> Result<JsValue, Error> {
    match builtin {
        Builtin::Call => {
            let mut args = args.into_iter();
            let this_arg = args.next().unwrap_or(JsValue::Undefined);
            invoke.invoke(&this, this_arg, args.collect(), text)
        }
        Builtin::Apply => {
            if !matches!(this, JsValue::Function(_)) {
                return Err(type_error(format!("{text} is not a function")));
            }
            let mut args = args.into_iter();
            let this_arg = args.next().unwrap_or(JsValue::Undefined);
            let list = match args.next() {
                None | Some(JsValue::Undefined | JsValue::Null) => Vec::new(),
                Some(list) => list_from_array_like(&list)?,
            };
            invoke.invoke(&this, this_arg, list, text)
        }
        Builtin::Bind => {
            let JsValue::Function(target) = &this else {
                return Err(type_error("Bind must be called on a function"));
            };
            let mut args = args.into_iter();
            let this_arg = args.next().unwrap_or(JsValue::Undefined);
            let bound: Vec<JsValue> = args.collect();
            let (length, depth, base) = heap::bind_signature(target, bound.len());
            let mut elements = Vec::with_capacity(bound.len() + 2);
            elements.push(this.clone());
            elements.push(this_arg);
            elements.extend(bound);
            let callable = Callable::Bound {
                depth,
                base,
                length,
            };
            Ok(JsValue::Function(heap::new_function(callable, elements)?))
        }
        Builtin::FunctionToString => match &this {
            JsValue::Function(function) => Ok(JsValue::String(heap::function_source(function))),
            _ => Err(type_error(
                "Function.prototype.toString requires that 'this' be a Function",
            )),
        },
    }
}

/// `CreateListFromArrayLike`: the elements `0` to `length - 1` of an object.
fn list_from_array_like(list: &JsValue) -> Result<Vec<JsValue>, Error> {
    if list.as_object().is_none() {
        return Err(type_error("CreateListFromArrayLike called on non-object"));
    }
    let length = value::to_number(&heap::get(list, &PropertyKey::Name(Arc::from("length")))?)?;
    // `ToLength`: NaN and negative lengths are 0.
    let length = if length.is_nan() || length <= 0.0 {
        0
    } else if length >= MAX_ARRAY_LENGTH as f64 {
        return Err(Error::new(ErrorKind::Limit, "an array grew too long"));
    } else {
        length.trunc() as usize
    };
    let mut values = Vec::with_capacity(length);
    for index in 0..length {
        let key = PropertyKey::Index(u32::try_from(index).unwrap_or(u32::MAX));
        values.push(heap::get(list, &key)?);
    }
    Ok(values)
}
