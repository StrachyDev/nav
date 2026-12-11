// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `Error` and its kinds: `TypeError`, `RangeError`...
//!
//! An error object is a plain object whose prototype is the namespace of its
//! kind, itself inheriting from `Error.prototype`. Errors the engine raises
//! (reading a property of `undefined`...) become such objects when a
//! `catch` takes them.

use std::sync::Arc;

use super::{Args, Builtin, Global, Member, type_error};
use crate::heap::{self, Definition, ObjectRef, PropertyKey};
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ErrorType {
    Error,
    TypeError,
    RangeError,
    SyntaxError,
    ReferenceError,
    EvalError,
    UriError,
    AggregateError,
}

impl ErrorType {
    pub(crate) const ALL: [ErrorType; 8] = [
        Self::Error,
        Self::TypeError,
        Self::RangeError,
        Self::SyntaxError,
        Self::ReferenceError,
        Self::EvalError,
        Self::UriError,
        Self::AggregateError,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Error => "Error",
            Self::TypeError => "TypeError",
            Self::RangeError => "RangeError",
            Self::SyntaxError => "SyntaxError",
            Self::ReferenceError => "ReferenceError",
            Self::EvalError => "EvalError",
            Self::UriError => "URIError",
            Self::AggregateError => "AggregateError",
        }
    }

    pub(crate) fn constructor(self) -> Builtin {
        match self {
            Self::Error => Builtin::ErrorConstructor,
            Self::TypeError => Builtin::TypeErrorConstructor,
            Self::RangeError => Builtin::RangeErrorConstructor,
            Self::SyntaxError => Builtin::SyntaxErrorConstructor,
            Self::ReferenceError => Builtin::ReferenceErrorConstructor,
            Self::EvalError => Builtin::EvalErrorConstructor,
            Self::UriError => Builtin::UriErrorConstructor,
            Self::AggregateError => Builtin::AggregateErrorConstructor,
        }
    }

    pub(crate) fn of_constructor(builtin: Builtin) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.constructor() == builtin)
    }

    pub(crate) fn prototype(self) -> Global {
        match self {
            Self::Error => Global::ErrorPrototype,
            Self::TypeError => Global::TypeErrorPrototype,
            Self::RangeError => Global::RangeErrorPrototype,
            Self::SyntaxError => Global::SyntaxErrorPrototype,
            Self::ReferenceError => Global::ReferenceErrorPrototype,
            Self::EvalError => Global::EvalErrorPrototype,
            Self::UriError => Global::UriErrorPrototype,
            Self::AggregateError => Global::AggregateErrorPrototype,
        }
    }

    pub(crate) fn of_prototype(global: Global) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.prototype() == global)
    }
}

/// The kind of error named `name`.
pub(crate) fn error_kind(name: &str) -> Option<ErrorType> {
    ErrorType::ALL.into_iter().find(|kind| kind.name() == name)
}

/// The members of the prototype of an error kind.
pub(super) fn prototype_member(kind: ErrorType, name: &str) -> Option<Member> {
    Some(match name {
        "name" => Member::String(kind.name()),
        "message" => Member::String(""),
        "toString" if kind == ErrorType::Error => Member::Function(Builtin::ErrorToString),
        _ => return None,
    })
}

/// A new error object of `kind` with `message`, as the engine raises them.
pub(crate) fn make_error(kind: ErrorType, message: &str) -> Result<JsValue, Error> {
    let object = create(kind, Some(Arc::from(message)), None)?;
    Ok(JsValue::Object(object))
}

/// A new `AggregateError` with `message` and the array of `errors`, as
/// `Promise.any` rejects with.
pub(super) fn aggregate_error(message: &str, errors: Vec<JsValue>) -> Result<JsValue, Error> {
    let object = create(ErrorType::AggregateError, Some(Arc::from(message)), None)?;
    define_errors(&object, errors)?;
    Ok(JsValue::Object(object))
}

/// The `errors` of an `AggregateError`: an own array, not enumerable.
fn define_errors(object: &ObjectRef, errors: Vec<JsValue>) -> Result<(), Error> {
    let errors = JsValue::Object(heap::new_array(errors)?);
    heap::define_own(
        object,
        &PropertyKey::Name(Arc::from("errors")),
        hidden(errors),
    )
}

fn hidden(value: JsValue) -> Definition {
    Definition::Data {
        value,
        enumerable: false,
        writable: true,
        configurable: true,
    }
}

/// A new error object; `proto` replaces the prototype of `kind` for a
/// class that extends it.
fn create(
    kind: ErrorType,
    message: Option<Arc<str>>,
    proto: Option<ObjectRef>,
) -> Result<ObjectRef, Error> {
    let proto = match proto {
        Some(proto) => proto,
        None => match heap::global(kind.prototype())? {
            JsValue::Object(proto) => proto,
            _ => {
                return Err(Error::new(
                    ErrorKind::Internal,
                    "an error prototype is no object",
                ));
            }
        },
    };
    let object = heap::new_error_object(&proto)?;
    // As in V8, `stack` is an own accessor whose text is made when first
    // read, from the `name` and `message` of that moment.
    heap::define_own(
        &object,
        &PropertyKey::Name(Arc::from("stack")),
        Definition::Accessor {
            get: Some(heap::builtin_function(Builtin::ErrorStackGet)?),
            set: Some(heap::builtin_function(Builtin::ErrorStackSet)?),
            enumerable: false,
            configurable: true,
        },
    )?;
    if let Some(message) = message {
        heap::define_own(
            &object,
            &PropertyKey::Name(Arc::from("message")),
            hidden(JsValue::String(message)),
        )?;
    }
    Ok(object)
}

/// `Name: message` of an error object for an uncaught throw, without
/// calling getters; `None` for an object that is no error.
pub(crate) fn error_summary(object: &ObjectRef) -> Option<Result<String, Error>> {
    let value = JsValue::Object(object.clone());
    let mut current = heap::prototype_of(&value).ok()?;
    let mut is_error = false;
    for _ in 0..1_000 {
        match &current {
            JsValue::Object(proto)
                if heap::namespace_of(proto)
                    .is_some_and(|global| ErrorType::of_prototype(global).is_some()) =>
            {
                is_error = true;
                break;
            }
            JsValue::Object(_) | JsValue::Function(_) => {
                current = heap::prototype_of(&current).ok()?;
            }
            _ => break,
        }
    }
    if !is_error {
        return None;
    }
    Some((|| {
        let name = heap::get(&value, &PropertyKey::Name(Arc::from("name")))?;
        let message = heap::get(&value, &PropertyKey::Name(Arc::from("message")))?;
        Ok(join(&name, &message)?.to_string())
    })())
}

/// `Error.prototype.toString` from a name and a message.
pub(crate) fn join(name: &JsValue, message: &JsValue) -> Result<Arc<str>, Error> {
    let name = match name {
        JsValue::Undefined => Arc::from("Error"),
        other => value::to_js_string(other)?,
    };
    let message = match message {
        JsValue::Undefined => Arc::from(""),
        other => value::to_js_string(other)?,
    };
    Ok(if name.is_empty() {
        message
    } else if message.is_empty() {
        name
    } else {
        Arc::from(format!("{name}: {message}"))
    })
}

pub(super) fn call(builtin: Builtin, mut cx: Args<'_>) -> Result<JsValue, Error> {
    match (builtin, cx.this.as_object()) {
        (Builtin::ErrorStackGet, Some(object)) => return heap::error_stack(object),
        (Builtin::ErrorStackSet, Some(object)) => {
            heap::set_error_stack(object, cx.arg(0));
            return Ok(JsValue::Undefined);
        }
        (Builtin::ErrorStackGet | Builtin::ErrorStackSet, None) => {
            return Ok(JsValue::Undefined);
        }
        _ => {}
    }
    if builtin == Builtin::ErrorToString {
        if cx.this.as_object().is_none() {
            return Err(type_error(format!(
                "Method Error.prototype.toString called on incompatible receiver {}",
                value::to_js_string(&cx.this)?
            )));
        }
        let this = cx.this.clone();
        let name = cx.get(&this, &PropertyKey::Name(Arc::from("name")))?;
        let message = cx.get(&this, &PropertyKey::Name(Arc::from("message")))?;
        return Ok(JsValue::String(join(&name, &message)?));
    }
    let Some(kind) = ErrorType::of_constructor(builtin) else {
        return Err(Error::new(ErrorKind::Internal, "not an error function"));
    };
    // Called with or without `new`, the result is the same.
    construct(kind, &mut cx, None)
}

/// An error of `kind` from the arguments of its constructor; `proto` is the
/// prototype of a class extending it.
pub(super) fn construct(
    kind: ErrorType,
    cx: &mut Args<'_>,
    proto: Option<ObjectRef>,
) -> Result<JsValue, Error> {
    // `AggregateError(errors, message, options)` takes the list first.
    let first = usize::from(kind == ErrorType::AggregateError);
    let message = match cx.arg(first) {
        JsValue::Undefined => None,
        message => Some(value::to_js_string(&message)?),
    };
    let object = create(kind, message, proto)?;
    let options = cx.arg(first + 1);
    if options.as_object().is_some() && heap::has_in(&JsValue::string("cause"), &options)? {
        let cause = cx.get(&options, &PropertyKey::Name(Arc::from("cause")))?;
        heap::define_own(
            &object,
            &PropertyKey::Name(Arc::from("cause")),
            hidden(cause),
        )?;
    }
    if kind == ErrorType::AggregateError {
        let errors = cx.arg(0);
        let errors = super::promise::iterate_to_list(cx.invoke, &errors)?;
        define_errors(&object, errors)?;
    }
    Ok(JsValue::Object(object))
}
