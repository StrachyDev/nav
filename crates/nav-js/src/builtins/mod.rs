// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Built-in functions and global objects.
//!
//! A built-in is a function object like the functions of the script: it can
//! be stored, passed and called. Those that call a function they are given,
//! such as `call` or `Array.prototype.map`, go back through [`Invoke`], which
//! both interpreters implement, so that the call is counted and limited like
//! any other.
//!
//! The methods values inherit (`"abc".slice`, `[].map`, `Math.max`) are not
//! stored in prototype objects: a property lookup that finds nothing of its
//! own asks this module for the built-in of that name, so that a script that
//! assigns `Math.max` or `o.push` shadows it like JavaScript does. Only what
//! is implemented is found here; the other inherited names stay unsupported
//! rather than wrong.

mod array;
mod collection;
mod console;
pub(crate) mod convert;
mod date;
mod error;
mod function;
pub(crate) mod intrinsic;
pub(crate) mod iterator;
mod json;
mod math;
mod number;
mod object;
/// Also the internal API an `await` uses: see `docs/compilation.md`.
pub(crate) mod promise;
mod regexp;
mod sort;
mod string;
pub(crate) mod symbol;
mod timer;

use std::sync::Arc;

pub use collection::open_cursors;
pub(crate) use collection::{KeyIndex, receiver_text};
pub use date::TimeZone;
pub(crate) use date::{set_time_zone, system_time};
pub(crate) use error::{ErrorType, error_kind, error_summary, join as error_join, make_error};
pub(crate) use iterator::{PLACE as ITER_PLACE, SOURCE as ITER_SOURCE};
pub(crate) use promise::{Microtasks, Settled, forget_rejections, run_jobs, settled};

use crate::heap::{self, Internal, IterSource, MAX_ARRAY_LENGTH, PropertyKey};
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind};

/// Defines [`Builtin`] with the name and `length` of each built-in, and the
/// module that implements it.
macro_rules! builtins {
    ($($variant:ident => $name:literal, $length:literal, $module:ident;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum Builtin {
            $($variant,)*
        }

        impl Builtin {
            pub(crate) fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)*
                }
            }

            /// The number of parameters it declares, which its `length`
            /// reports.
            pub(crate) fn length(self) -> u32 {
                match self {
                    $(Self::$variant => $length,)*
                }
            }

            fn run(self, args: Args<'_>) -> Result<JsValue, Error> {
                match self {
                    $(Self::$variant => $module::call(self, args),)*
                }
            }
        }
    };
}

builtins! {
    FunctionConstructor => "Function", 1, function;
    ErrorConstructor => "Error", 1, error;
    TypeErrorConstructor => "TypeError", 1, error;
    RangeErrorConstructor => "RangeError", 1, error;
    SyntaxErrorConstructor => "SyntaxError", 1, error;
    ReferenceErrorConstructor => "ReferenceError", 1, error;
    EvalErrorConstructor => "EvalError", 1, error;
    UriErrorConstructor => "URIError", 1, error;
    ErrorToString => "toString", 0, error;
    ErrorStackGet => "", 0, error;
    ErrorStackSet => "", 1, error;
    Call => "call", 1, function;
    Apply => "apply", 2, function;
    Bind => "bind", 1, function;
    FunctionToString => "toString", 0, function;

    ObjectConstructor => "Object", 1, object;
    ObjectKeys => "keys", 1, object;
    ObjectValues => "values", 1, object;
    ObjectEntries => "entries", 1, object;
    ObjectAssign => "assign", 2, object;
    ObjectFromEntries => "fromEntries", 1, object;
    ObjectHasOwnProperty => "hasOwnProperty", 1, object;
    ObjectCreate => "create", 2, object;
    ObjectGetPrototypeOf => "getPrototypeOf", 1, object;
    ObjectSetPrototypeOf => "setPrototypeOf", 2, object;
    ObjectDefineProperty => "defineProperty", 3, object;
    ObjectDefineProperties => "defineProperties", 2, object;
    ObjectGetOwnPropertyNames => "getOwnPropertyNames", 1, object;
    ObjectGetOwnPropertySymbols => "getOwnPropertySymbols", 1, object;
    ObjectGetOwnPropertyDescriptor => "getOwnPropertyDescriptor", 2, object;
    ObjectToString => "toString", 0, object;
    ObjectValueOf => "valueOf", 0, object;

    ArrayConstructor => "Array", 1, array;
    ArrayIsArray => "isArray", 1, array;
    ArrayOf => "of", 0, array;
    ArrayFrom => "from", 1, array;
    ArrayAt => "at", 1, array;
    ArrayConcat => "concat", 1, array;
    ArrayEvery => "every", 1, array;
    ArrayFill => "fill", 1, array;
    ArrayFilter => "filter", 1, array;
    ArrayFind => "find", 1, array;
    ArrayFindIndex => "findIndex", 1, array;
    ArrayFindLast => "findLast", 1, array;
    ArrayFindLastIndex => "findLastIndex", 1, array;
    ArrayFlat => "flat", 0, array;
    ArrayFlatMap => "flatMap", 1, array;
    ArrayForEach => "forEach", 1, array;
    ArrayIncludes => "includes", 1, array;
    ArrayIndexOf => "indexOf", 1, array;
    ArrayJoin => "join", 1, array;
    ArrayLastIndexOf => "lastIndexOf", 1, array;
    ArrayMap => "map", 1, array;
    ArrayPop => "pop", 0, array;
    ArrayPush => "push", 1, array;
    ArrayReduce => "reduce", 1, array;
    ArrayReduceRight => "reduceRight", 1, array;
    ArrayReverse => "reverse", 0, array;
    ArrayShift => "shift", 0, array;
    ArraySlice => "slice", 2, array;
    ArraySome => "some", 1, array;
    ArraySort => "sort", 1, array;
    ArraySplice => "splice", 2, array;
    ArrayToReversed => "toReversed", 0, array;
    ArrayToSorted => "toSorted", 1, array;
    ArrayToSpliced => "toSpliced", 2, array;
    ArrayToString => "toString", 0, array;
    ArrayUnshift => "unshift", 1, array;
    ArrayWith => "with", 2, array;
    ArrayKeys => "keys", 0, iterator;
    ArrayValues => "values", 0, iterator;
    ArrayEntries => "entries", 0, iterator;

    StringConstructor => "String", 1, string;
    StringFromCharCode => "fromCharCode", 1, string;
    StringAt => "at", 1, string;
    StringCharAt => "charAt", 1, string;
    StringCharCodeAt => "charCodeAt", 1, string;
    StringCodePointAt => "codePointAt", 1, string;
    StringConcat => "concat", 1, string;
    StringEndsWith => "endsWith", 1, string;
    StringIncludes => "includes", 1, string;
    StringIndexOf => "indexOf", 1, string;
    StringIsWellFormed => "isWellFormed", 0, string;
    StringLastIndexOf => "lastIndexOf", 1, string;
    StringPadEnd => "padEnd", 1, string;
    StringPadStart => "padStart", 1, string;
    StringRepeat => "repeat", 1, string;
    StringReplace => "replace", 2, string;
    StringReplaceAll => "replaceAll", 2, string;
    StringSlice => "slice", 2, string;
    StringSplit => "split", 2, string;
    StringStartsWith => "startsWith", 1, string;
    StringSubstr => "substr", 2, string;
    StringSubstring => "substring", 2, string;
    StringToLowerCase => "toLowerCase", 0, string;
    StringToString => "toString", 0, string;
    StringToUpperCase => "toUpperCase", 0, string;
    StringToWellFormed => "toWellFormed", 0, string;
    StringTrim => "trim", 0, string;
    StringTrimEnd => "trimEnd", 0, string;
    StringTrimStart => "trimStart", 0, string;
    StringValueOf => "valueOf", 0, string;
    StringMatchAll => "matchAll", 1, regexp;
    EncodeUri => "encodeURI", 1, string;
    EncodeUriComponent => "encodeURIComponent", 1, string;

    NumberConstructor => "Number", 1, number;
    NumberIsFinite => "isFinite", 1, number;
    NumberIsInteger => "isInteger", 1, number;
    NumberIsNaN => "isNaN", 1, number;
    NumberIsSafeInteger => "isSafeInteger", 1, number;
    NumberToFixed => "toFixed", 1, number;
    NumberToString => "toString", 1, number;
    NumberValueOf => "valueOf", 0, number;
    BooleanConstructor => "Boolean", 1, number;
    BooleanToString => "toString", 0, number;
    BooleanValueOf => "valueOf", 0, number;
    ParseInt => "parseInt", 2, number;
    ParseFloat => "parseFloat", 1, number;
    IsNaN => "isNaN", 1, number;
    IsFinite => "isFinite", 1, number;

    MathAbs => "abs", 1, math;
    MathAcos => "acos", 1, math;
    MathAcosh => "acosh", 1, math;
    MathAsin => "asin", 1, math;
    MathAsinh => "asinh", 1, math;
    MathAtan => "atan", 1, math;
    MathAtanh => "atanh", 1, math;
    MathAtan2 => "atan2", 2, math;
    MathCbrt => "cbrt", 1, math;
    MathClz32 => "clz32", 1, math;
    MathImul => "imul", 2, math;
    MathCeil => "ceil", 1, math;
    MathCos => "cos", 1, math;
    MathCosh => "cosh", 1, math;
    MathExp => "exp", 1, math;
    MathExpm1 => "expm1", 1, math;
    MathFloor => "floor", 1, math;
    MathFround => "fround", 1, math;
    MathHypot => "hypot", 2, math;
    MathLog => "log", 1, math;
    MathLog1p => "log1p", 1, math;
    MathLog10 => "log10", 1, math;
    MathLog2 => "log2", 1, math;
    MathMax => "max", 2, math;
    MathMin => "min", 2, math;
    MathPow => "pow", 2, math;
    MathRandom => "random", 0, math;
    MathRound => "round", 1, math;
    MathSign => "sign", 1, math;
    MathSin => "sin", 1, math;
    MathSinh => "sinh", 1, math;
    MathSqrt => "sqrt", 1, math;
    MathTan => "tan", 1, math;
    MathTanh => "tanh", 1, math;
    MathTrunc => "trunc", 1, math;

    JsonParse => "parse", 2, json;
    JsonStringify => "stringify", 3, json;

    ConsoleLog => "log", 0, console;
    ConsoleInfo => "info", 0, console;
    ConsoleWarn => "warn", 0, console;
    ConsoleError => "error", 0, console;
    ConsoleDebug => "debug", 0, console;

    PromiseConstructor => "Promise", 1, promise;
    PromiseThen => "then", 2, promise;
    PromiseCatch => "catch", 1, promise;
    PromiseFinally => "finally", 1, promise;
    PromiseResolve => "resolve", 1, promise;
    PromiseReject => "reject", 1, promise;
    PromiseAll => "all", 1, promise;
    PromiseAllSettled => "allSettled", 1, promise;
    PromiseAny => "any", 1, promise;
    PromiseRace => "race", 1, promise;
    PromiseWithResolvers => "withResolvers", 0, promise;
    PromiseTry => "try", 1, promise;
    QueueMicrotask => "queueMicrotask", 1, promise;
    // Hidden: the targets of the functions with internal state that
    // `promise` makes, never reachable by scripts.
    PromiseResolveFunction => "", 1, promise;
    PromiseRejectFunction => "", 1, promise;
    PromiseThenFinally => "", 1, promise;
    PromiseCatchFinally => "", 1, promise;
    AsyncFulfilled => "", 1, promise;
    AsyncRejected => "", 1, promise;
    PromiseValueThunk => "", 0, promise;
    PromiseThrower => "", 0, promise;
    PromiseAllResolveElement => "", 1, promise;
    PromiseAllSettledResolveElement => "", 1, promise;
    PromiseAllSettledRejectElement => "", 1, promise;
    PromiseAnyRejectElement => "", 1, promise;
    AggregateErrorConstructor => "AggregateError", 2, error;
    MapConstructor => "Map", 0, collection;
    MapGroupBy => "groupBy", 2, collection;
    MapGet => "get", 1, collection;
    MapSet => "set", 2, collection;
    MapHas => "has", 1, collection;
    MapDelete => "delete", 1, collection;
    MapClear => "clear", 0, collection;
    MapForEach => "forEach", 1, collection;
    MapSize => "get size", 0, collection;
    MapKeys => "keys", 0, collection;
    MapValues => "values", 0, collection;
    MapEntries => "entries", 0, collection;
    SetConstructor => "Set", 0, collection;
    SetAdd => "add", 1, collection;
    SetHas => "has", 1, collection;
    SetDelete => "delete", 1, collection;
    SetClear => "clear", 0, collection;
    SetForEach => "forEach", 1, collection;
    SetSize => "get size", 0, collection;
    SetValues => "values", 0, collection;
    SetEntries => "entries", 0, collection;
    SetUnion => "union", 1, collection;
    SetIntersection => "intersection", 1, collection;
    SetDifference => "difference", 1, collection;
    SetSymmetricDifference => "symmetricDifference", 1, collection;
    SetIsSubsetOf => "isSubsetOf", 1, collection;
    SetIsSupersetOf => "isSupersetOf", 1, collection;
    SetIsDisjointFrom => "isDisjointFrom", 1, collection;
    RegExpConstructor => "RegExp", 2, regexp;
    RegExpExec => "exec", 1, regexp;
    RegExpTest => "test", 1, regexp;
    RegExpToString => "toString", 0, regexp;
    RegExpCompile => "compile", 2, regexp;
    RegExpSourceGetter => "get source", 0, regexp;
    RegExpFlagsGetter => "get flags", 0, regexp;
    RegExpHasIndicesGetter => "get hasIndices", 0, regexp;
    RegExpGlobalGetter => "get global", 0, regexp;
    RegExpIgnoreCaseGetter => "get ignoreCase", 0, regexp;
    RegExpMultilineGetter => "get multiline", 0, regexp;
    RegExpDotAllGetter => "get dotAll", 0, regexp;
    RegExpUnicodeGetter => "get unicode", 0, regexp;
    RegExpUnicodeSetsGetter => "get unicodeSets", 0, regexp;
    RegExpStickyGetter => "get sticky", 0, regexp;
    StringMatch => "match", 1, regexp;
    StringSearch => "search", 1, regexp;
    RegExpEscape => "escape", 1, regexp;
    SymbolConstructor => "Symbol", 0, symbol;
    SymbolFor => "for", 1, symbol;
    SymbolKeyFor => "keyFor", 1, symbol;
    SymbolToString => "toString", 0, symbol;
    SymbolValueOf => "valueOf", 0, symbol;
    SymbolDescription => "get description", 0, symbol;
    SetTimeout => "setTimeout", 1, timer;
    SetInterval => "setInterval", 1, timer;
    ClearTimeout => "clearTimeout", 0, timer;
    ClearInterval => "clearInterval", 0, timer;
    // Hidden: the accessor of a global the engine does not provide, on the
    // global object of a realm, with the name as its state.
    RefusedGlobal => "", 0, timer;
    ArrayIteratorNext => "next", 0, iterator;
    StringIteratorNext => "next", 0, iterator;
    MapIteratorNext => "next", 0, iterator;
    SetIteratorNext => "next", 0, iterator;
    RegExpStringIteratorNext => "next", 0, iterator;
    // The getter of `constructor` of `%IteratorPrototype%`, which gives
    // the `Iterator` the engine does not have.
    IteratorConstructorGetter => "get constructor", 0, iterator;
    // `String.prototype[Symbol.iterator]` and
    // `%IteratorPrototype%[Symbol.iterator]`.
    StringIterator => "[Symbol.iterator]", 0, iterator;
    IteratorSelf => "[Symbol.iterator]", 0, iterator;
    DateConstructor => "Date", 7, date;
    DateNow => "now", 0, date;
    DateParse => "parse", 1, date;
    DateUtc => "UTC", 7, date;
    DateToString => "toString", 0, date;
    DateToDateString => "toDateString", 0, date;
    DateToTimeString => "toTimeString", 0, date;
    DateToIsoString => "toISOString", 0, date;
    // Also `toGMTString`, the same function.
    DateToUtcString => "toUTCString", 0, date;
    DateToJson => "toJSON", 1, date;
    DateValueOf => "valueOf", 0, date;
    DateGetTime => "getTime", 0, date;
    DateSetTime => "setTime", 1, date;
    DateGetTimezoneOffset => "getTimezoneOffset", 0, date;
    DateGetYear => "getYear", 0, date;
    DateSetYear => "setYear", 1, date;
    DateGetFullYear => "getFullYear", 0, date;
    DateGetMonth => "getMonth", 0, date;
    DateGetDate => "getDate", 0, date;
    DateGetDay => "getDay", 0, date;
    DateGetHours => "getHours", 0, date;
    DateGetMinutes => "getMinutes", 0, date;
    DateGetSeconds => "getSeconds", 0, date;
    DateGetMilliseconds => "getMilliseconds", 0, date;
    DateGetUtcFullYear => "getUTCFullYear", 0, date;
    DateGetUtcMonth => "getUTCMonth", 0, date;
    DateGetUtcDate => "getUTCDate", 0, date;
    DateGetUtcDay => "getUTCDay", 0, date;
    DateGetUtcHours => "getUTCHours", 0, date;
    DateGetUtcMinutes => "getUTCMinutes", 0, date;
    DateGetUtcSeconds => "getUTCSeconds", 0, date;
    DateGetUtcMilliseconds => "getUTCMilliseconds", 0, date;
    DateSetFullYear => "setFullYear", 3, date;
    DateSetMonth => "setMonth", 2, date;
    DateSetDate => "setDate", 1, date;
    DateSetHours => "setHours", 4, date;
    DateSetMinutes => "setMinutes", 3, date;
    DateSetSeconds => "setSeconds", 2, date;
    DateSetMilliseconds => "setMilliseconds", 1, date;
    DateSetUtcFullYear => "setUTCFullYear", 3, date;
    DateSetUtcMonth => "setUTCMonth", 2, date;
    DateSetUtcDate => "setUTCDate", 1, date;
    DateSetUtcHours => "setUTCHours", 4, date;
    DateSetUtcMinutes => "setUTCMinutes", 3, date;
    DateSetUtcSeconds => "setUTCSeconds", 2, date;
    DateSetUtcMilliseconds => "setUTCMilliseconds", 1, date;
}

/// The global names the engine provides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Global {
    Math,
    Json,
    Console,
    Object,
    Function,
    Array,
    String,
    Number,
    Boolean,
    ParseInt,
    ParseFloat,
    IsNaN,
    IsFinite,
    EncodeUri,
    EncodeUriComponent,
    /// The prototypes of the built-in constructors, readable for idioms
    /// such as `Object.prototype.toString.call(x)`; not names of their own.
    ObjectPrototype,
    ArrayPrototype,
    StringPrototype,
    NumberPrototype,
    BooleanPrototype,
    FunctionPrototype,
    Error,
    TypeError,
    RangeError,
    SyntaxError,
    ReferenceError,
    EvalError,
    UriError,
    ErrorPrototype,
    TypeErrorPrototype,
    RangeErrorPrototype,
    SyntaxErrorPrototype,
    ReferenceErrorPrototype,
    EvalErrorPrototype,
    UriErrorPrototype,
    Promise,
    PromisePrototype,
    QueueMicrotask,
    /// The timers, only in a realm.
    SetTimeout,
    SetInterval,
    ClearTimeout,
    ClearInterval,
    AggregateError,
    AggregateErrorPrototype,
    Map,
    Set,
    MapPrototype,
    SetPrototype,
    RegExp,
    RegExpPrototype,
    Symbol,
    SymbolPrototype,
    /// The prototypes of the iterator objects, and `%IteratorPrototype%`,
    /// from which they inherit: reachable by `Object.getPrototypeOf`.
    ArrayIteratorPrototype,
    StringIteratorPrototype,
    MapIteratorPrototype,
    SetIteratorPrototype,
    RegExpStringIteratorPrototype,
    IteratorPrototype,
    Date,
    DatePrototype,
}

impl Global {
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "Math" => Self::Math,
            "JSON" => Self::Json,
            "console" => Self::Console,
            "Object" => Self::Object,
            "Function" => Self::Function,
            "Array" => Self::Array,
            "String" => Self::String,
            "Number" => Self::Number,
            "Boolean" => Self::Boolean,
            "parseInt" => Self::ParseInt,
            "parseFloat" => Self::ParseFloat,
            "isNaN" => Self::IsNaN,
            "isFinite" => Self::IsFinite,
            "encodeURI" => Self::EncodeUri,
            "encodeURIComponent" => Self::EncodeUriComponent,
            "Error" => Self::Error,
            "TypeError" => Self::TypeError,
            "RangeError" => Self::RangeError,
            "SyntaxError" => Self::SyntaxError,
            "ReferenceError" => Self::ReferenceError,
            "EvalError" => Self::EvalError,
            "URIError" => Self::UriError,
            "Promise" => Self::Promise,
            "queueMicrotask" => Self::QueueMicrotask,
            "setTimeout" => Self::SetTimeout,
            "setInterval" => Self::SetInterval,
            "clearTimeout" => Self::ClearTimeout,
            "clearInterval" => Self::ClearInterval,
            "AggregateError" => Self::AggregateError,
            "Map" => Self::Map,
            "Set" => Self::Set,
            "RegExp" => Self::RegExp,
            "Symbol" => Self::Symbol,
            "Date" => Self::Date,
            _ => return None,
        })
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Math => "Math",
            Self::Json => "JSON",
            Self::Console => "console",
            Self::Object => "Object",
            Self::Function => "Function",
            Self::Array => "Array",
            Self::String => "String",
            Self::Number => "Number",
            Self::Boolean => "Boolean",
            Self::ParseInt => "parseInt",
            Self::ParseFloat => "parseFloat",
            Self::IsNaN => "isNaN",
            Self::IsFinite => "isFinite",
            Self::EncodeUri => "encodeURI",
            Self::EncodeUriComponent => "encodeURIComponent",
            Self::ObjectPrototype => "Object.prototype",
            Self::ArrayPrototype => "Array.prototype",
            Self::StringPrototype => "String.prototype",
            Self::NumberPrototype => "Number.prototype",
            Self::BooleanPrototype => "Boolean.prototype",
            Self::FunctionPrototype => "Function.prototype",
            Self::Error => "Error",
            Self::TypeError => "TypeError",
            Self::RangeError => "RangeError",
            Self::SyntaxError => "SyntaxError",
            Self::ReferenceError => "ReferenceError",
            Self::EvalError => "EvalError",
            Self::UriError => "URIError",
            Self::ErrorPrototype => "Error.prototype",
            Self::TypeErrorPrototype => "TypeError.prototype",
            Self::RangeErrorPrototype => "RangeError.prototype",
            Self::SyntaxErrorPrototype => "SyntaxError.prototype",
            Self::ReferenceErrorPrototype => "ReferenceError.prototype",
            Self::EvalErrorPrototype => "EvalError.prototype",
            Self::UriErrorPrototype => "URIError.prototype",
            Self::Promise => "Promise",
            Self::PromisePrototype => "Promise.prototype",
            Self::QueueMicrotask => "queueMicrotask",
            Self::SetTimeout => "setTimeout",
            Self::SetInterval => "setInterval",
            Self::ClearTimeout => "clearTimeout",
            Self::ClearInterval => "clearInterval",
            Self::AggregateError => "AggregateError",
            Self::AggregateErrorPrototype => "AggregateError.prototype",
            Self::Map => "Map",
            Self::Set => "Set",
            Self::MapPrototype => "Map.prototype",
            Self::SetPrototype => "Set.prototype",
            Self::RegExp => "RegExp",
            Self::RegExpPrototype => "RegExp.prototype",
            Self::Symbol => "Symbol",
            Self::SymbolPrototype => "Symbol.prototype",
            Self::ArrayIteratorPrototype => "%ArrayIteratorPrototype%",
            Self::StringIteratorPrototype => "%StringIteratorPrototype%",
            Self::MapIteratorPrototype => "%MapIteratorPrototype%",
            Self::SetIteratorPrototype => "%SetIteratorPrototype%",
            Self::RegExpStringIteratorPrototype => "%RegExpStringIteratorPrototype%",
            Self::IteratorPrototype => "%IteratorPrototype%",
            Self::Date => "Date",
            Self::DatePrototype => "Date.prototype",
        }
    }

    /// Whether the global exists only in a realm, which has a clock: the
    /// timers, which Node.js, the reference outside realms, has in another
    /// form than browsers.
    pub(crate) fn realm_only(self) -> bool {
        matches!(
            self,
            Self::SetTimeout | Self::SetInterval | Self::ClearTimeout | Self::ClearInterval
        )
    }

    /// The constructor whose `prototype` this namespace is.
    pub(crate) fn constructor(self) -> Option<Builtin> {
        Some(match self {
            Self::ObjectPrototype => Builtin::ObjectConstructor,
            Self::ArrayPrototype => Builtin::ArrayConstructor,
            Self::StringPrototype => Builtin::StringConstructor,
            Self::NumberPrototype => Builtin::NumberConstructor,
            Self::BooleanPrototype => Builtin::BooleanConstructor,
            Self::FunctionPrototype => Builtin::FunctionConstructor,
            Self::PromisePrototype => Builtin::PromiseConstructor,
            Self::MapPrototype => Builtin::MapConstructor,
            Self::SetPrototype => Builtin::SetConstructor,
            Self::RegExpPrototype => Builtin::RegExpConstructor,
            Self::SymbolPrototype => Builtin::SymbolConstructor,
            Self::DatePrototype => Builtin::DateConstructor,
            other => return ErrorType::of_prototype(other).map(ErrorType::constructor),
        })
    }

    /// The prototype of a built-in constructor.
    pub(crate) fn prototype_of(builtin: Builtin) -> Option<Self> {
        Some(match builtin {
            Builtin::ObjectConstructor => Self::ObjectPrototype,
            Builtin::ArrayConstructor => Self::ArrayPrototype,
            Builtin::StringConstructor => Self::StringPrototype,
            Builtin::NumberConstructor => Self::NumberPrototype,
            Builtin::BooleanConstructor => Self::BooleanPrototype,
            Builtin::FunctionConstructor => Self::FunctionPrototype,
            Builtin::PromiseConstructor => Self::PromisePrototype,
            Builtin::MapConstructor => Self::MapPrototype,
            Builtin::SetConstructor => Self::SetPrototype,
            Builtin::RegExpConstructor => Self::RegExpPrototype,
            Builtin::SymbolConstructor => Self::SymbolPrototype,
            Builtin::DateConstructor => Self::DatePrototype,
            other => return ErrorType::of_constructor(other).map(ErrorType::prototype),
        })
    }

    /// Whether the namespace is a prototype, which scripts may read but not
    /// change: the values that inherit from it would not see the change.
    pub(crate) fn is_prototype(self) -> bool {
        matches!(
            self,
            Self::ObjectPrototype
                | Self::ArrayPrototype
                | Self::StringPrototype
                | Self::NumberPrototype
                | Self::BooleanPrototype
                | Self::FunctionPrototype
                | Self::PromisePrototype
                | Self::MapPrototype
                | Self::SetPrototype
                | Self::RegExpPrototype
                | Self::SymbolPrototype
                | Self::IteratorPrototype
                | Self::DatePrototype
        ) || ErrorType::of_prototype(self).is_some()
            || self.iterator_source().is_some()
    }

    /// What the iterators that inherit from this prototype walk.
    pub(crate) fn iterator_source(self) -> Option<IterSource> {
        Some(match self {
            Self::ArrayIteratorPrototype => IterSource::Array,
            Self::StringIteratorPrototype => IterSource::String,
            Self::MapIteratorPrototype => IterSource::Map,
            Self::SetIteratorPrototype => IterSource::Set,
            Self::RegExpStringIteratorPrototype => IterSource::RegExpString,
            _ => return None,
        })
    }

    /// The prototype of the iterators that walk `source`.
    pub(crate) fn iterator_prototype(source: IterSource) -> Self {
        match source {
            IterSource::Array => Self::ArrayIteratorPrototype,
            IterSource::String => Self::StringIteratorPrototype,
            IterSource::Map => Self::MapIteratorPrototype,
            IterSource::Set => Self::SetIteratorPrototype,
            IterSource::RegExpString => Self::RegExpStringIteratorPrototype,
        }
    }

    /// Whether the global is a plain object (a namespace of functions)
    /// rather than a function.
    pub(crate) fn is_namespace(self) -> bool {
        self.function().is_none()
    }

    /// The built-in function a global function is.
    pub(crate) fn function(self) -> Option<Builtin> {
        Some(match self {
            Self::Object => Builtin::ObjectConstructor,
            Self::Function => Builtin::FunctionConstructor,
            Self::Array => Builtin::ArrayConstructor,
            Self::String => Builtin::StringConstructor,
            Self::Number => Builtin::NumberConstructor,
            Self::Boolean => Builtin::BooleanConstructor,
            Self::ParseInt => Builtin::ParseInt,
            Self::ParseFloat => Builtin::ParseFloat,
            Self::IsNaN => Builtin::IsNaN,
            Self::IsFinite => Builtin::IsFinite,
            Self::EncodeUri => Builtin::EncodeUri,
            Self::EncodeUriComponent => Builtin::EncodeUriComponent,
            Self::Error => Builtin::ErrorConstructor,
            Self::TypeError => Builtin::TypeErrorConstructor,
            Self::RangeError => Builtin::RangeErrorConstructor,
            Self::SyntaxError => Builtin::SyntaxErrorConstructor,
            Self::ReferenceError => Builtin::ReferenceErrorConstructor,
            Self::EvalError => Builtin::EvalErrorConstructor,
            Self::UriError => Builtin::UriErrorConstructor,
            Self::Promise => Builtin::PromiseConstructor,
            Self::QueueMicrotask => Builtin::QueueMicrotask,
            Self::SetTimeout => Builtin::SetTimeout,
            Self::SetInterval => Builtin::SetInterval,
            Self::ClearTimeout => Builtin::ClearTimeout,
            Self::ClearInterval => Builtin::ClearInterval,
            Self::AggregateError => Builtin::AggregateErrorConstructor,
            Self::Map => Builtin::MapConstructor,
            Self::Set => Builtin::SetConstructor,
            Self::RegExp => Builtin::RegExpConstructor,
            Self::Symbol => Builtin::SymbolConstructor,
            Self::Date => Builtin::DateConstructor,
            _ => return None,
        })
    }

    /// The tag `Object.prototype.toString` shows for a namespace.
    pub(crate) fn tag(self) -> &'static str {
        match self {
            Self::Console => "console",
            Self::ObjectPrototype => "Object",
            Self::ArrayPrototype => "Array",
            Self::StringPrototype => "String",
            Self::NumberPrototype => "Number",
            Self::BooleanPrototype => "Boolean",
            Self::FunctionPrototype => "Function",
            // `Promise.prototype[Symbol.toStringTag]`.
            Self::PromisePrototype => "Promise",
            // Their `Symbol.toStringTag`.
            Self::MapPrototype => "Map",
            Self::SetPrototype => "Set",
            other if ErrorType::of_prototype(other).is_some() => "Object",
            Self::RegExpPrototype => "Object",
            // `Symbol.prototype[Symbol.toStringTag]`.
            Self::SymbolPrototype => "Symbol",
            // An ordinary object since ES2015, without `Symbol.toStringTag`.
            Self::DatePrototype => "Object",
            // Their `Symbol.toStringTag`.
            Self::ArrayIteratorPrototype => "Array Iterator",
            Self::StringIteratorPrototype => "String Iterator",
            Self::MapIteratorPrototype => "Map Iterator",
            Self::SetIteratorPrototype => "Set Iterator",
            Self::RegExpStringIteratorPrototype => "RegExp String Iterator",
            Self::IteratorPrototype => "Iterator",
            other => other.name(),
        }
    }
}

/// A property a built-in object provides without storing it.
pub(crate) enum Member {
    Function(Builtin),
    Number(f64),
    String(&'static str),
    /// An accessor with this getter and no setter, such as `size` of
    /// `Map.prototype`.
    Getter(Builtin),
    /// A well-known symbol, such as `Symbol.iterator`.
    Symbol(symbol::WellKnown),
}

/// The members of `Math`, `JSON` and `console`.
pub(crate) fn namespace_member(global: Global, name: &str) -> Option<Member> {
    if name == "constructor"
        && let Some(constructor) = global.constructor()
    {
        return Some(Member::Function(constructor));
    }
    match global {
        Global::Math => math::member(name),
        Global::Json => Some(Member::Function(match name {
            "parse" => Builtin::JsonParse,
            "stringify" => Builtin::JsonStringify,
            _ => return None,
        })),
        Global::Console => Some(Member::Function(match name {
            "log" => Builtin::ConsoleLog,
            "info" => Builtin::ConsoleInfo,
            "warn" => Builtin::ConsoleWarn,
            "error" => Builtin::ConsoleError,
            "debug" => Builtin::ConsoleDebug,
            _ => return None,
        })),
        Global::ObjectPrototype => object::method(name).map(Member::Function),
        Global::ArrayPrototype => array::method(name).map(Member::Function),
        Global::StringPrototype => string::method(name).map(Member::Function),
        Global::NumberPrototype => number::number_method(name).map(Member::Function),
        Global::BooleanPrototype => number::boolean_method(name).map(Member::Function),
        Global::FunctionPrototype => Some(Member::Function(match name {
            "call" => Builtin::Call,
            "apply" => Builtin::Apply,
            "bind" => Builtin::Bind,
            "toString" => Builtin::FunctionToString,
            _ => return None,
        })),
        Global::PromisePrototype => promise::method(name).map(Member::Function),
        Global::MapPrototype => collection::prototype_member(Internal::Map, name),
        Global::SetPrototype => collection::prototype_member(Internal::Set, name),
        Global::RegExpPrototype => regexp::prototype_member(name),
        Global::SymbolPrototype => symbol::prototype_member(name),
        Global::DatePrototype => date::prototype_member(name),
        Global::IteratorPrototype => iterator::prototype_member(None, name),
        other if other.iterator_source().is_some() => {
            iterator::prototype_member(other.iterator_source(), name)
        }
        other => match ErrorType::of_prototype(other) {
            Some(kind) => error::prototype_member(kind, name),
            None => None,
        },
    }
}

/// Whether `name` is a member of a built-in object that JavaScript or Node.js
/// defines and the engine does not provide yet: reading it is refused
/// rather than answered `undefined`.
pub(crate) fn unprovided_member(
    owner: Option<Builtin>,
    global: Option<Global>,
    name: &str,
) -> bool {
    const OBJECT: &[&str] = &[
        "freeze",
        "getOwnPropertyDescriptors",
        "groupBy",
        "hasOwn",
        "is",
        "isExtensible",
        "isFrozen",
        "isSealed",
        "preventExtensions",
        "seal",
    ];
    const ARRAY: &[&str] = &["fromAsync"];
    const STRING: &[&str] = &["fromCodePoint", "raw"];
    const MATH: &[&str] = &["f16round", "sumPrecise"];
    const JSON: &[&str] = &["isRawJSON", "rawJSON"];
    const CONSOLE: &[&str] = &[
        "assert",
        "clear",
        "count",
        "countReset",
        "dir",
        "dirxml",
        "group",
        "groupCollapsed",
        "groupEnd",
        "profile",
        "profileEnd",
        "table",
        "time",
        "timeEnd",
        "timeLog",
        "timeStamp",
        "trace",
    ];
    let list: &[&str] = match (owner, global) {
        (Some(Builtin::ObjectConstructor), _) => OBJECT,
        (Some(Builtin::ArrayConstructor), _) => ARRAY,
        (Some(Builtin::StringConstructor), _) => STRING,
        (_, Some(Global::Math)) => MATH,
        (_, Some(Global::Json)) => JSON,
        (_, Some(Global::Console)) => CONSOLE,
        (Some(Builtin::RegExpConstructor), _) => regexp::UNPROVIDED_STATICS,
        (_, Some(Global::IteratorPrototype)) => iterator::HELPERS,
        (_, Some(Global::DatePrototype)) => date::UNPROVIDED,
        _ => &[],
    };
    list.contains(&name)
}

/// Every own name of a built-in prototype, when the engine knows them all
/// (in V8's order); `None` for the others, whose names are refused.
pub(crate) fn namespace_own_names(global: Global) -> Option<&'static [&'static str]> {
    if global == Global::DatePrototype {
        return Some(date::PROTOTYPE_NAMES);
    }
    iterator::own_names(global)
}

/// The static members of a built-in function: `Object.keys`,
/// `Number.MAX_SAFE_INTEGER`...
pub(crate) fn static_member(builtin: Builtin, name: &str) -> Option<Member> {
    match builtin {
        Builtin::ObjectConstructor => object::static_member(name),
        Builtin::ArrayConstructor => array::static_member(name),
        Builtin::StringConstructor => string::static_member(name),
        Builtin::NumberConstructor => number::static_member(name),
        Builtin::PromiseConstructor => promise::static_member(name).map(Member::Function),
        Builtin::MapConstructor => collection::static_member(builtin, name),
        Builtin::RegExpConstructor => regexp::static_member(name),
        Builtin::SymbolConstructor => symbol::static_member(name),
        Builtin::DateConstructor => date::static_member(name),
        _ => None,
    }
}

/// The method a string inherits under `name`.
pub(crate) fn string_method(name: &str) -> Option<Builtin> {
    string::method(name)
}

/// What the built-in object `global` has as its own property under
/// `symbol`: the engine's member, or nothing; refused when V8 has one there
/// that the engine does not provide yet, or when the engine does not know.
pub(crate) fn namespace_symbol(
    global: Global,
    symbol: &crate::value::Symbol,
) -> Result<Option<Member>, Error> {
    use symbol::WellKnown as W;
    let Some(which) = symbol::which(symbol) else {
        return Ok(None);
    };
    let provided = match (global, which) {
        // The same functions as `values` and `entries`, as in V8.
        (Global::ArrayPrototype, W::Iterator) => Some(Member::Function(Builtin::ArrayValues)),
        (Global::MapPrototype, W::Iterator) => Some(Member::Function(Builtin::MapEntries)),
        (Global::SetPrototype, W::Iterator) => Some(Member::Function(Builtin::SetValues)),
        (Global::StringPrototype, W::Iterator) => Some(Member::Function(Builtin::StringIterator)),
        (Global::IteratorPrototype, W::Iterator) => Some(Member::Function(Builtin::IteratorSelf)),
        (
            Global::MapPrototype
            | Global::SetPrototype
            | Global::PromisePrototype
            | Global::SymbolPrototype
            | Global::Math
            | Global::Json,
            W::ToStringTag,
        ) => Some(Member::String(global.tag())),
        (global, W::ToStringTag) if global.iterator_source().is_some() => {
            Some(Member::String(global.tag()))
        }
        _ => None,
    };
    if provided.is_some() {
        return Ok(provided);
    }
    // The well-known symbols V8 has on each of them.
    let own: &[W] = match global {
        Global::ObjectPrototype | Global::NumberPrototype | Global::BooleanPrototype => &[],
        global if ErrorType::of_prototype(global).is_some() => &[],
        Global::ArrayPrototype => &[W::Iterator, W::Unscopables],
        Global::StringPrototype => &[W::Iterator],
        Global::MapPrototype | Global::SetPrototype => &[W::Iterator, W::ToStringTag],
        Global::PromisePrototype | Global::Math | Global::Json => &[W::ToStringTag],
        Global::SymbolPrototype => &[W::ToPrimitive, W::ToStringTag],
        // An ordinary object since ES2015: no `Symbol.toStringTag`.
        Global::DatePrototype => &[W::ToPrimitive],
        Global::FunctionPrototype => &[W::HasInstance],
        Global::RegExpPrototype => &[W::Match, W::MatchAll, W::Replace, W::Search, W::Split],
        Global::IteratorPrototype => &[W::Iterator, W::ToStringTag, W::Dispose],
        global if global.iterator_source().is_some() => &[W::ToStringTag],
        _ => return Err(symbol::unprovided(symbol)),
    };
    if own.contains(&which) {
        Err(symbol::unprovided(symbol))
    } else {
        Ok(None)
    }
}

/// Whether the built-in object `global` has no property under a
/// well-known symbol, such as `Object.prototype`.
pub(crate) fn has_no_symbols(global: Global) -> bool {
    matches!(
        global,
        Global::ObjectPrototype | Global::NumberPrototype | Global::BooleanPrototype
    ) || ErrorType::of_prototype(global).is_some()
}

/// The method a symbol inherits under `name`.
pub(crate) fn symbol_method(name: &str) -> Option<Builtin> {
    symbol::method(name)
}

/// The method an array inherits under `name`.
pub(crate) fn array_method(name: &str) -> Option<Builtin> {
    array::method(name)
}

/// The method a number inherits under `name`.
pub(crate) fn number_method(name: &str) -> Option<Builtin> {
    number::number_method(name)
}

/// The method a boolean inherits under `name`.
pub(crate) fn boolean_method(name: &str) -> Option<Builtin> {
    number::boolean_method(name)
}

/// The method every object inherits from `Object.prototype` under `name`.
pub(crate) fn object_method(name: &str) -> Option<Builtin> {
    object::method(name)
}

/// `RegExp.prototype.toString` of `value`, without running the script,
/// for conversions to strings.
pub(crate) fn regexp_to_display(value: &JsValue) -> Result<Arc<str>, Error> {
    regexp::to_display(value)
}

/// A new `RegExp` object for a literal `/pattern/flags`, whose pattern and
/// flags the parser checked with [`crate::regexp::Flags::parse`] and
/// [`crate::regexp::Regex::new`], for their early errors; each evaluation
/// of a literal makes a new object.
pub(crate) fn regexp_literal(pattern: &str, flags: crate::regexp::Flags) -> Result<JsValue, Error> {
    regexp::literal(pattern, flags)
}

/// What `console.log` shows of a regular expression before its own
/// properties.
pub(crate) fn regexp_inspect_base(object: &heap::ObjectRef) -> Result<String, Error> {
    regexp::inspect_base(object)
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

    /// Counts `work` units (bytes, elements, comparisons) done by a
    /// built-in against the step limit, so that one call cannot run for
    /// ever on a long string or array.
    fn charge(&mut self, work: usize) -> Result<(), Error>;

    /// Enters one level of a built-in's recursion, which shares the
    /// interpreter's depth budget since it may call back into the script.
    fn nest(&mut self) -> Result<(), Error>;

    /// Leaves a level entered with [`Invoke::nest`].
    fn unnest(&mut self);

    /// An empty vector for the arguments of a call into the script, with
    /// room for `capacity` values: an interpreter may hand out one that a
    /// finished call left.
    fn arguments(&mut self, capacity: usize) -> Vec<JsValue> {
        Vec::with_capacity(capacity)
    }

    /// Resumes an async function that waited, from the continuation it
    /// left, with the value or the reason its awaited promise settled with.
    fn resume_async(
        &mut self,
        continuation: &heap::ObjectRef,
        value: JsValue,
        rejected: bool,
    ) -> Result<JsValue, Error> {
        let _ = (continuation, value, rejected);
        Err(Error::new(
            ErrorKind::Internal,
            "an async function resumed in an interpreter that cannot",
        ))
    }

    /// `new callee(...args)`; `text` names it in the error thrown when it
    /// is not a constructor.
    fn construct(
        &mut self,
        callee: JsValue,
        args: Vec<JsValue>,
        text: &str,
    ) -> Result<JsValue, Error>;
}

/// Bytes or elements of work for one step of the limit.
pub(crate) const WORK_PER_STEP: usize = 64;

/// The size of a value for [`Invoke::charge`]: a string's bytes, an array's
/// elements.
fn size(value: &JsValue) -> usize {
    match value {
        JsValue::String(text) => text.len(),
        JsValue::IllFormed(units) => units.len(),
        JsValue::Object(object) if heap::is_array(value) => heap::array_length(object),
        _ => 0,
    }
}

/// The arguments of a call of a built-in.
pub(crate) struct Args<'a> {
    pub(crate) invoke: &'a mut dyn Invoke,
    pub(crate) this: JsValue,
    pub(crate) args: Vec<JsValue>,
    /// The callee as written at the call, for V8's error messages.
    pub(crate) text: &'a str,
}

impl Args<'_> {
    /// Argument `index`, `undefined` when missing.
    pub(crate) fn arg(&self, index: usize) -> JsValue {
        self.args.get(index).cloned().unwrap_or(JsValue::Undefined)
    }

    /// Calls `callee` with `this` and `args`.
    pub(crate) fn call(
        &mut self,
        callee: &JsValue,
        this: JsValue,
        args: Vec<JsValue>,
    ) -> Result<JsValue, Error> {
        self.invoke.invoke(callee, this, args, "callback")
    }

    /// Calls `callee` with `this` and `values`, in a vector of arguments
    /// the interpreter may have kept from an earlier call: what the methods
    /// that call a function for each element use.
    pub(crate) fn call_with<const N: usize>(
        &mut self,
        callee: &JsValue,
        this: JsValue,
        values: [JsValue; N],
    ) -> Result<JsValue, Error> {
        let mut args = self.invoke.arguments(N);
        args.extend(values);
        self.invoke.invoke(callee, this, args, "callback")
    }

    /// `receiver[key]`.
    pub(crate) fn get(&mut self, receiver: &JsValue, key: &PropertyKey) -> Result<JsValue, Error> {
        get(self.invoke, receiver, key)
    }

    /// `receiver[key] = value`, strict.
    pub(crate) fn set(
        &mut self,
        receiver: &JsValue,
        key: &PropertyKey,
        value: JsValue,
    ) -> Result<(), Error> {
        set(self.invoke, receiver, key, value, true)
    }

    /// `ToLength` of `object.length`.
    pub(crate) fn length_of(&mut self, object: &JsValue) -> Result<usize, Error> {
        length_of(self.invoke, object)
    }

    pub(crate) fn charge(&mut self, work: usize) -> Result<(), Error> {
        self.invoke.charge(work)
    }

    pub(crate) fn nest(&mut self) -> Result<(), Error> {
        self.invoke.nest()
    }

    pub(crate) fn unnest(&mut self) {
        self.invoke.unnest();
    }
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
    // Most built-ins do work in proportion to their receiver, their
    // arguments or their result: charge it before and after.
    let work = size(&this) + args.iter().map(size).sum::<usize>();
    invoke.charge(work)?;
    let result = builtin.run(Args {
        invoke: &mut *invoke,
        this,
        args,
        text,
    })?;
    invoke.charge(size(&result))?;
    Ok(result)
}

/// `new builtin(args)`, with `new_target` the function `new` was called on:
/// another one when a class extends the built-in.
pub(crate) fn construct(
    builtin: Builtin,
    invoke: &mut dyn Invoke,
    args: Vec<JsValue>,
    new_target: &JsValue,
    text: &str,
) -> Result<JsValue, Error> {
    let itself = match new_target {
        JsValue::Function(function) => {
            matches!(heap::callable(function)?, heap::Callable::Builtin(other) if other == builtin)
        }
        _ => true,
    };
    if !itself {
        return match builtin {
            Builtin::ObjectConstructor => {
                let proto = match heap::prototype_from(new_target)? {
                    Some(proto) => JsValue::Object(proto),
                    None => heap::global(Global::ObjectPrototype)?,
                };
                Ok(JsValue::Object(heap::new_object_with_proto(&proto)?))
            }
            other => match ErrorType::of_constructor(other) {
                Some(kind) => {
                    let proto = heap::prototype_from(new_target)?;
                    let mut cx = Args {
                        invoke,
                        this: JsValue::Undefined,
                        args,
                        text,
                    };
                    error::construct(kind, &mut cx, proto)
                }
                None if heap::is_constructor(other) => Err(unsupported(format!(
                    "extending the built-in `{}` is not supported yet",
                    other.name()
                ))),
                None => Err(type_error(format!("{text} is not a constructor"))),
            },
        };
    }
    match builtin {
        Builtin::ObjectConstructor => match args.first() {
            None | Some(JsValue::Undefined | JsValue::Null) => {
                Ok(JsValue::Object(heap::new_object(Vec::new())?))
            }
            Some(value) if value.as_object().is_some() => Ok(value.clone()),
            Some(_) => Err(unsupported(
                "wrapper objects of primitives are not supported yet",
            )),
        },
        Builtin::StringConstructor | Builtin::NumberConstructor | Builtin::BooleanConstructor => {
            Err(unsupported(
                "wrapper objects of primitives are not supported yet",
            ))
        }
        Builtin::ArrayConstructor | Builtin::FunctionConstructor => {
            call(builtin, invoke, JsValue::Undefined, args, text)
        }
        other if ErrorType::of_constructor(other).is_some() => {
            call(other, invoke, JsValue::Undefined, args, text)
        }
        Builtin::PromiseConstructor | Builtin::QueueMicrotask => {
            promise::construct(builtin, invoke, args, text)
        }
        Builtin::MapConstructor | Builtin::SetConstructor => {
            collection::construct(builtin, invoke, args)
        }
        Builtin::RegExpConstructor => regexp::construct(invoke, args, text),
        Builtin::DateConstructor => date::construct(invoke, args),
        _ => Err(type_error(format!("{text} is not a constructor"))),
    }
}

pub(crate) fn type_error(message: impl Into<String>) -> Error {
    Error::new(
        ErrorKind::Uncaught,
        format!("TypeError: {}", message.into()),
    )
}

pub(crate) fn range_error(message: impl Into<String>) -> Error {
    Error::new(
        ErrorKind::Uncaught,
        format!("RangeError: {}", message.into()),
    )
}

pub(crate) fn unsupported(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Unsupported, message)
}

/// `ToIntegerOrInfinity`.
pub(crate) fn to_integer(value: &JsValue) -> Result<f64, Error> {
    let number = value::to_number(value)?;
    Ok(if number.is_nan() {
        0.0
    } else {
        number.trunc() + 0.0
    })
}

/// A relative index clamped to `0..=length`, as `slice` and many others
/// take: negative counts from the end, `undefined` is `default`.
pub(crate) fn relative_index(
    value: &JsValue,
    length: usize,
    default: usize,
) -> Result<usize, Error> {
    if matches!(value, JsValue::Undefined) {
        return Ok(default);
    }
    let relative = to_integer(value)?;
    let length_f = length as f64;
    let index = if relative < 0.0 {
        (length_f + relative).max(0.0)
    } else {
        relative.min(length_f)
    };
    Ok(index as usize)
}

/// `receiver[key]`: every property read of the engine goes through here,
/// so that it can call into the script.
pub(crate) fn get(
    invoke: &mut dyn Invoke,
    receiver: &JsValue,
    key: &PropertyKey,
) -> Result<JsValue, Error> {
    match heap::lookup(receiver, key)? {
        heap::Found::Value(value) => Ok(value),
        heap::Found::Getter(JsValue::Undefined) => Ok(JsValue::Undefined),
        heap::Found::Getter(getter) => {
            invoke.invoke(&getter, receiver.clone(), Vec::new(), "getter")
        }
    }
}

/// `holder[key]` read for `receiver`, which a getter gets as `this`: what
/// `super.key` reads.
pub(crate) fn get_from(
    invoke: &mut dyn Invoke,
    holder: &JsValue,
    receiver: &JsValue,
    key: &PropertyKey,
) -> Result<JsValue, Error> {
    match heap::lookup(holder, key)? {
        heap::Found::Value(value) => Ok(value),
        heap::Found::Getter(JsValue::Undefined) => Ok(JsValue::Undefined),
        heap::Found::Getter(getter) => {
            invoke.invoke(&getter, receiver.clone(), Vec::new(), "getter")
        }
    }
}

/// `receiver[key] = value`: every property write of the engine goes
/// through here, so that it can call into the script.
pub(crate) fn set(
    invoke: &mut dyn Invoke,
    receiver: &JsValue,
    key: &PropertyKey,
    value: JsValue,
    strict: bool,
) -> Result<(), Error> {
    match heap::assign(receiver, key, value.clone(), strict)? {
        heap::Assigned::Done => Ok(()),
        heap::Assigned::Setter(setter) => {
            invoke.invoke(&setter, receiver.clone(), vec![value], "setter")?;
            Ok(())
        }
    }
}

/// `ToLength` of the `length` of an object, capped at the longest array.
pub(crate) fn length_of(invoke: &mut dyn Invoke, object: &JsValue) -> Result<usize, Error> {
    let length = value::to_number(&get(
        invoke,
        object,
        &PropertyKey::Name(Arc::from("length")),
    )?)?;
    if length.is_nan() || length <= 0.0 {
        Ok(0)
    } else if length >= MAX_ARRAY_LENGTH as f64 {
        Err(Error::new(ErrorKind::Limit, "an array grew too long"))
    } else {
        Ok(length.trunc() as usize)
    }
}

pub(crate) fn index_key(index: usize) -> PropertyKey {
    PropertyKey::Index(u32::try_from(index).unwrap_or(u32::MAX))
}

/// `IsCallable`, with V8's error for a callback that is not a function.
pub(crate) fn callback(value: &JsValue) -> Result<(), Error> {
    if matches!(value, JsValue::Function(_)) {
        return Ok(());
    }
    let text = match value {
        JsValue::Undefined => "undefined".to_owned(),
        JsValue::Null => "object null".to_owned(),
        JsValue::String(text) => format!("string \"{text}\""),
        JsValue::Object(_) | JsValue::Function(_) => "object".to_owned(),
        other => format!("{} {}", value::type_of(other), value::to_js_string(other)?),
    };
    Err(type_error(format!("{text} is not a function")))
}
