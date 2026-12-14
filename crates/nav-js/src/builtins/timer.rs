// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `setTimeout`, `setInterval`, `clearTimeout` and `clearInterval`, as the
//! HTML standard defines them, on the virtual clock of a realm: see
//! `realm.rs`, which keeps the timers and runs them.

use super::{Args, Builtin, convert, unsupported};
use crate::Error;
use crate::value::{self, JsValue};

/// A WebIDL `long`: the number modulo 2^32, as a signed integer.
fn long(cx: &mut Args<'_>, index: usize) -> Result<i32, Error> {
    match cx.args.get(index).cloned() {
        None => Ok(0),
        Some(value) => Ok(value::to_int32(convert::to_number(cx.invoke, &value)?)),
    }
}

pub(super) fn call(builtin: Builtin, mut cx: Args<'_>) -> Result<JsValue, Error> {
    match builtin {
        Builtin::RefusedGlobal => {
            let name = value::to_js_string(&cx.this)?;
            Err(unsupported(format!(
                "the global `{name}` is not supported yet"
            )))
        }
        Builtin::SetTimeout | Builtin::SetInterval => {
            let handler = cx.arg(0);
            if !matches!(handler, JsValue::Function(_)) {
                return Err(unsupported(
                    "a timer whose handler is not a function, which would be compiled as code, is not supported",
                ));
            }
            let timeout = long(&mut cx, 1)?;
            let args = cx.args.iter().skip(2).cloned().collect();
            let id =
                crate::realm::add_timer(handler, timeout, args, builtin == Builtin::SetInterval)?;
            Ok(JsValue::Number(f64::from(id)))
        }
        _ => {
            let id = long(&mut cx, 0)?;
            crate::realm::clear_timer(id);
            Ok(JsValue::Undefined)
        }
    }
}
