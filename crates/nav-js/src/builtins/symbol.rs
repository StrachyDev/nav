// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `Symbol`: the function, the registry of `Symbol.for`, the well-known
//! symbols, and `Symbol.prototype`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use super::{Args, Builtin, Member, convert};
use crate::value::{JsValue, Symbol};
use crate::{Error, ErrorKind};

/// The well-known symbols, properties of `Symbol`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WellKnown {
    AsyncDispose,
    AsyncIterator,
    Dispose,
    HasInstance,
    IsConcatSpreadable,
    Iterator,
    Match,
    MatchAll,
    Replace,
    Search,
    Species,
    Split,
    ToPrimitive,
    ToStringTag,
    Unscopables,
}

impl WellKnown {
    const ALL: [WellKnown; 15] = [
        Self::AsyncDispose,
        Self::AsyncIterator,
        Self::Dispose,
        Self::HasInstance,
        Self::IsConcatSpreadable,
        Self::Iterator,
        Self::Match,
        Self::MatchAll,
        Self::Replace,
        Self::Search,
        Self::Species,
        Self::Split,
        Self::ToPrimitive,
        Self::ToStringTag,
        Self::Unscopables,
    ];

    /// The name of its property on `Symbol`.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::AsyncDispose => "asyncDispose",
            Self::AsyncIterator => "asyncIterator",
            Self::Dispose => "dispose",
            Self::HasInstance => "hasInstance",
            Self::IsConcatSpreadable => "isConcatSpreadable",
            Self::Iterator => "iterator",
            Self::Match => "match",
            Self::MatchAll => "matchAll",
            Self::Replace => "replace",
            Self::Search => "search",
            Self::Species => "species",
            Self::Split => "split",
            Self::ToPrimitive => "toPrimitive",
            Self::ToStringTag => "toStringTag",
            Self::Unscopables => "unscopables",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|which| which.name() == name)
    }
}

thread_local! {
    /// The well-known symbols of the runs of this thread: the same ones for
    /// every value that names them.
    static WELL_KNOWN: Vec<Symbol> = WellKnown::ALL
        .iter()
        .map(|which| Symbol::new(Some(Arc::from(format!("Symbol.{}", which.name()))), false))
        .collect();
    /// The registry of `Symbol.for`.
    static REGISTRY: RefCell<HashMap<Arc<str>, Symbol>> = RefCell::new(HashMap::new());
}

/// The well-known symbol `which`.
pub(crate) fn well_known(which: WellKnown) -> Symbol {
    let index = WellKnown::ALL
        .iter()
        .position(|other| *other == which)
        .unwrap_or(0);
    WELL_KNOWN.with(|symbols| symbols[index].clone())
}

/// Which well-known symbol `symbol` is, if one.
pub(crate) fn which(symbol: &Symbol) -> Option<WellKnown> {
    WELL_KNOWN.with(|symbols| {
        symbols
            .iter()
            .position(|other| other == symbol)
            .map(|index| WellKnown::ALL[index])
    })
}

/// The refusal of a property a built-in object has under a well-known
/// symbol, which the engine does not provide yet.
pub(crate) fn unprovided(symbol: &Symbol) -> Error {
    Error::new(
        ErrorKind::Unsupported,
        format!(
            "the built-in property `[{}]` is not supported yet",
            symbol.description().map_or("", |text| &**text)
        ),
    )
}

/// Whether `symbol` is one of the well-known symbols.
pub(crate) fn is_well_known(symbol: &Symbol) -> bool {
    WELL_KNOWN.with(|symbols| symbols.iter().any(|other| other == symbol))
}

pub(super) fn static_member(name: &str) -> Option<Member> {
    match name {
        "for" => Some(Member::Function(Builtin::SymbolFor)),
        "keyFor" => Some(Member::Function(Builtin::SymbolKeyFor)),
        name => WellKnown::from_name(name).map(Member::Symbol),
    }
}

/// What `Symbol.prototype` provides under a name.
pub(super) fn prototype_member(name: &str) -> Option<Member> {
    Some(match name {
        "toString" => Member::Function(Builtin::SymbolToString),
        "valueOf" => Member::Function(Builtin::SymbolValueOf),
        "description" => Member::Getter(Builtin::SymbolDescription),
        _ => return None,
    })
}

/// The method a symbol inherits under `name`.
pub(super) fn method(name: &str) -> Option<Builtin> {
    match name {
        "toString" => Some(Builtin::SymbolToString),
        "valueOf" => Some(Builtin::SymbolValueOf),
        _ => None,
    }
}

fn type_error(message: String) -> Error {
    Error::new(ErrorKind::Uncaught, format!("TypeError: {message}"))
}

/// `this` as a symbol, for the methods of `Symbol.prototype`.
fn this_symbol(cx: &Args<'_>, method: &str) -> Result<Symbol, Error> {
    match &cx.this {
        JsValue::Symbol(symbol) => Ok(symbol.clone()),
        _ => Err(type_error(format!(
            "Symbol.prototype.{method} requires that 'this' be a Symbol"
        ))),
    }
}

/// The `TypeError` of `Symbol.prototype[Symbol.toPrimitive]`, which every
/// conversion of an object inheriting from `Symbol.prototype` calls first,
/// whatever its `toString` and `valueOf`.
pub(crate) fn to_primitive_error() -> Error {
    type_error("Symbol.prototype [ @@toPrimitive ] requires that 'this' be a Symbol".to_owned())
}

pub(super) fn call(builtin: Builtin, cx: Args<'_>) -> Result<JsValue, Error> {
    match builtin {
        Builtin::SymbolConstructor => {
            let description = match cx.arg(0) {
                JsValue::Undefined => None,
                other => Some(convert::to_string(cx.invoke, &other)?),
            };
            Ok(JsValue::Symbol(Symbol::new(description, false)))
        }
        Builtin::SymbolFor => {
            let key = cx.arg(0);
            let key = convert::to_string(cx.invoke, &key)?;
            let symbol = REGISTRY.with(|registry| {
                registry
                    .borrow_mut()
                    .entry(Arc::clone(&key))
                    .or_insert_with(|| Symbol::new(Some(key), true))
                    .clone()
            });
            Ok(JsValue::Symbol(symbol))
        }
        Builtin::SymbolKeyFor => match cx.arg(0) {
            JsValue::Symbol(symbol) if symbol.is_registered() => Ok(symbol
                .description()
                .map_or(JsValue::Undefined, |key| JsValue::String(Arc::clone(key)))),
            JsValue::Symbol(_) => Ok(JsValue::Undefined),
            other => Err(type_error(format!(
                "{} is not a symbol",
                super::receiver_text(&other)?
            ))),
        },
        Builtin::SymbolToString => {
            let symbol = this_symbol(&cx, "toString")?;
            Ok(JsValue::String(Arc::from(symbol.descriptive())))
        }
        Builtin::SymbolValueOf => Ok(JsValue::Symbol(this_symbol(&cx, "valueOf")?)),
        _ => {
            let symbol = this_symbol(&cx, "description")?;
            Ok(symbol
                .description()
                .map_or(JsValue::Undefined, |text| JsValue::String(Arc::clone(text))))
        }
    }
}
