// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Iterator objects: what `keys()`, `values()` and `entries()` of maps,
//! sets and arrays return, the RegExp String Iterator of
//! `String.prototype.matchAll`, and the hidden iterator `for...of` walks.
//!
//! An iterator is an object of class [`Internal::Iterator`] whose elements
//! hold its state:
//!
//! - [`SOURCE`]: what it walks (an array, a string, a map or a set, the
//!   regular expression of `matchAll`), `undefined` once it is done, which
//!   lets go of it: a done iterator stays done;
//! - [`PLACE`]: the index in an array, the byte offset in a string, or the
//!   handle of the cursor the map keeps up to date (see
//!   `super::collection`);
//! - `CURRENT`: the value the hidden iterator of `for...of` is at;
//! - `KIND`: keys, values or entries, the flags of a RegExp String
//!   Iterator, or [`DELEGATE`] for the hidden iterator of `for...of` over
//!   an iterator object, which steps that object;
//! - `TEXT`: the string a RegExp String Iterator searches.
//!
//! The cursor of an iterator of a map or a set is given back when it
//! reaches the end, and when the iterator dies before (in `heap`, which
//! also does it for the cycle pass), so that an abandoned iteration does
//! not stay registered in its map.
//!
//! Scripts cannot give an iterator an own `next` or `return`, change its
//! prototype, or make an object inherit from one or from the prototypes
//! (see `heap::set_prototype`), and the built-in prototypes do not change:
//! the protocol of the standard always finds the built-in `next` and no
//! `return`. The engine therefore steps iterators directly, which is what
//! their `next` does, and closing one is doing nothing.

use std::sync::Arc;

use super::{Args, Builtin, Global, Invoke, Member, WORK_PER_STEP, type_error, unsupported};
use crate::heap::{self, Internal, IterSource, ObjectRef};
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind};

/// What an iterator walks; `undefined` once it is done.
pub(crate) const SOURCE: usize = 0;
/// Where it is: an index, a byte offset or a cursor's handle.
pub(crate) const PLACE: usize = 1;
/// The value the hidden iterator of `for...of` is at.
const CURRENT: usize = 2;
/// What it gives, or how a RegExp String Iterator matches.
const KIND: usize = 3;
/// The string a RegExp String Iterator searches.
const TEXT: usize = 4;

/// The kind of a hidden iterator that steps a built-in iterator.
const DELEGATE: f64 = -1.0;
/// The flags of a RegExp String Iterator, in its `KIND`.
const GLOBAL: f64 = 1.0;
const UNICODE: f64 = 2.0;

/// What an iterator gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Keys,
    Values,
    Entries,
}

impl Kind {
    fn number(self) -> f64 {
        match self {
            Self::Keys => 0.0,
            Self::Values => 1.0,
            Self::Entries => 2.0,
        }
    }

    fn of(number: f64) -> Self {
        if number == 0.0 {
            Self::Keys
        } else if number == 2.0 {
            Self::Entries
        } else {
            Self::Values
        }
    }
}

/// The names `Iterator.prototype` has in Node.js 24, in V8's order: the
/// iterator helpers, which the engine does not provide.
pub(super) const HELPERS: &[&str] = &[
    "constructor",
    "reduce",
    "toArray",
    "forEach",
    "some",
    "every",
    "find",
    "map",
    "filter",
    "take",
    "drop",
    "flatMap",
];

/// The members of the prototypes of the iterators (`source` given), and of
/// `%IteratorPrototype%` (`None`).
pub(super) fn prototype_member(source: Option<IterSource>, name: &str) -> Option<Member> {
    match (source, name) {
        (Some(source), "next") => Some(Member::Function(next_builtin(source))),
        // An accessor, whose getter gives the `Iterator` the engine does
        // not have.
        (None, "constructor") => Some(Member::Getter(Builtin::IteratorConstructorGetter)),
        _ => None,
    }
}

/// The own names of the prototypes of the iterators.
pub(super) fn own_names(global: Global) -> Option<&'static [&'static str]> {
    if global.iterator_source().is_some() {
        Some(&["next"])
    } else if global == Global::IteratorPrototype {
        Some(HELPERS)
    } else {
        None
    }
}

fn next_builtin(source: IterSource) -> Builtin {
    match source {
        IterSource::Array => Builtin::ArrayIteratorNext,
        IterSource::String => Builtin::StringIteratorNext,
        IterSource::Map => Builtin::MapIteratorNext,
        IterSource::Set => Builtin::SetIteratorNext,
        IterSource::RegExpString => Builtin::RegExpStringIteratorNext,
    }
}

/// How V8 names the `next` of each kind in its errors.
fn next_name(source: IterSource) -> &'static str {
    match source {
        IterSource::Array => "Array Iterator.prototype.next",
        IterSource::String => "String Iterator.prototype.next",
        IterSource::Map => "Map Iterator.prototype.next",
        IterSource::Set => "Set Iterator.prototype.next",
        IterSource::RegExpString => "%RegExpStringIterator%.prototype.next",
    }
}

fn internal(message: &str) -> Error {
    Error::new(ErrorKind::Internal, message)
}

/// V8's error for a method called on a value that is not of its kind.
fn incompatible(method: &str, receiver: &JsValue) -> Error {
    match super::receiver_text(receiver) {
        Ok(text) => type_error(format!(
            "Method {method} called on incompatible receiver {text}"
        )),
        Err(error) => error,
    }
}

/// A new iterator walking `source`, with these slots.
fn new_iterator(source: IterSource, slots: Vec<JsValue>) -> Result<ObjectRef, Error> {
    let JsValue::Object(prototype) = heap::global(Global::iterator_prototype(source))? else {
        return Err(internal("the prototype of an iterator is no object"));
    };
    let object = heap::new_internal_object(Internal::Iterator(source), &prototype)?;
    heap::set_internal_slots(&object, slots);
    Ok(object)
}

/// An iterator over an array, live: it reads the length again at each
/// step.
pub(crate) fn array_iterator(array: &ObjectRef, kind: Kind) -> Result<ObjectRef, Error> {
    new_iterator(
        IterSource::Array,
        vec![
            JsValue::Object(array.clone()),
            JsValue::Number(0.0),
            JsValue::Undefined,
            JsValue::Number(kind.number()),
        ],
    )
}

/// An iterator over the code points of a string, in either form: its place
/// is a byte offset in a well-formed string, a code unit offset in one with
/// a lone surrogate, which is a code point of its own.
fn string_iterator(string: JsValue) -> Result<ObjectRef, Error> {
    new_iterator(
        IterSource::String,
        vec![
            string,
            JsValue::Number(0.0),
            JsValue::Undefined,
            JsValue::Number(Kind::Values.number()),
        ],
    )
}

/// An iterator over a map or a set, through a cursor the map keeps up to
/// date when entries go or the entries are compacted.
pub(crate) fn keyed_iterator(object: &ObjectRef, kind: Kind) -> Result<ObjectRef, Error> {
    let source = match heap::internal_kind(object) {
        Some(Internal::Map) => IterSource::Map,
        Some(Internal::Set) => IterSource::Set,
        _ => return Err(internal("not a map or a set")),
    };
    // The cursor is opened once the iterator exists, which gives it back.
    let iterator = new_iterator(
        source,
        vec![
            JsValue::Object(object.clone()),
            JsValue::Undefined,
            JsValue::Undefined,
            JsValue::Number(kind.number()),
        ],
    )?;
    let handle = super::collection::open_cursor(object)?;
    heap::set_internal_slot(&iterator, PLACE, JsValue::Number(handle as f64));
    Ok(iterator)
}

/// The RegExp String Iterator of `matchAll`: `matcher` searched in `text`.
pub(super) fn regexp_string_iterator(
    matcher: JsValue,
    text: Arc<str>,
    global: bool,
    unicode: bool,
) -> Result<ObjectRef, Error> {
    let flags = if global { GLOBAL } else { 0.0 } + if unicode { UNICODE } else { 0.0 };
    new_iterator(
        IterSource::RegExpString,
        vec![
            matcher,
            JsValue::Number(0.0),
            JsValue::Undefined,
            JsValue::Number(flags),
            JsValue::String(text),
        ],
    )
}

/// What `GetIterator` finds for a value among the iterables of the engine.
pub(crate) enum Iterable {
    Array(ObjectRef),
    String(Arc<str>),
    /// A map, giving its entries, or a set, giving its values.
    Keyed(ObjectRef, Internal),
    Iterator(ObjectRef),
}

/// What iterating `value` walks, `None` when V8 would find no
/// `Symbol.iterator` (the caller throws its error), or V8's error when its
/// iterator rejects it. An object that inherits the iterator of an array or
/// a string is refused: it would be iterated as an array-like.
pub(crate) fn classify(value: &JsValue) -> Result<Option<Iterable>, Error> {
    let object = match value {
        JsValue::String(text) => return Ok(Some(Iterable::String(Arc::clone(text)))),
        // The rare form walks through an iterator object.
        JsValue::IllFormed(_) => {
            return Ok(Some(Iterable::Iterator(string_iterator(value.clone())?)));
        }
        JsValue::Object(object) => object,
        // Neither primitives nor functions have an iterator.
        _ => return Ok(None),
    };
    if heap::is_array(value) {
        return Ok(Some(Iterable::Array(object.clone())));
    }
    match heap::internal_kind(object) {
        Some(kind @ (Internal::Map | Internal::Set)) => {
            return Ok(Some(Iterable::Keyed(object.clone(), kind)));
        }
        Some(Internal::Iterator(_)) => return Ok(Some(Iterable::Iterator(object.clone()))),
        // Its values, as they are when the iteration starts.
        Some(Internal::Arguments) => {
            let values = heap::arguments_values(object)?;
            return Ok(Some(Iterable::Array(heap::new_array(values)?)));
        }
        _ => {}
    }
    // Prototypes whose iterator is found but rejects them.
    match heap::namespace_of(object) {
        Some(Global::MapPrototype) => return Err(incompatible("Map.prototype.entries", value)),
        Some(Global::SetPrototype) => return Err(incompatible("Set.prototype.values", value)),
        Some(Global::IteratorPrototype) => {
            return Err(unsupported(
                "iterating `%IteratorPrototype%` is not supported yet",
            ));
        }
        Some(global) => {
            if let Some(source) = global.iterator_source() {
                return Err(incompatible(next_name(source), value));
            }
        }
        None => {}
    }
    // `Array.prototype` is an array in V8, and `String.prototype` a string.
    let mut current = value.clone();
    for _ in 0..10_000 {
        let Some(object) = current.as_object() else {
            return Ok(None);
        };
        let inherited = heap::is_array(&current)
            || matches!(
                heap::internal_kind(object),
                Some(Internal::Map | Internal::Set | Internal::Iterator(_))
            )
            || heap::namespace_of(object).is_some_and(|global| {
                matches!(
                    global,
                    Global::ArrayPrototype
                        | Global::StringPrototype
                        | Global::MapPrototype
                        | Global::SetPrototype
                        | Global::IteratorPrototype
                ) || global.iterator_source().is_some()
            });
        if inherited {
            return Err(unsupported(
                "iterating an object that inherits the iterator of an array, a string or a collection is not supported yet",
            ));
        }
        current = heap::prototype_of(&current)?;
    }
    Err(Error::new(
        ErrorKind::Limit,
        "a prototype chain is too long",
    ))
}

/// The iterator `GetIterator` returns for an iterable: a new one, or an
/// iterator object itself, which keeps its place.
pub(crate) fn open(iterable: Iterable) -> Result<ObjectRef, Error> {
    match iterable {
        Iterable::Array(array) => array_iterator(&array, Kind::Values),
        Iterable::String(text) => string_iterator(JsValue::String(text)),
        Iterable::Keyed(object, kind) => keyed_iterator(
            &object,
            if kind == Internal::Map {
                Kind::Entries
            } else {
                Kind::Values
            },
        ),
        Iterable::Iterator(iterator) => Ok(iterator),
    }
}

/// The hidden iterator of `for...of`, whose current value nothing else
/// changes: a new one, or one stepping an iterator object.
pub(crate) fn hidden(iterable: Iterable) -> Result<ObjectRef, Error> {
    match iterable {
        Iterable::Iterator(iterator) => {
            let source = match heap::internal_kind(&iterator) {
                Some(Internal::Iterator(source)) => source,
                _ => return Err(internal("not an iterator")),
            };
            new_iterator(
                source,
                vec![
                    JsValue::Object(iterator),
                    JsValue::Undefined,
                    JsValue::Undefined,
                    JsValue::Number(DELEGATE),
                ],
            )
        }
        other => open(other),
    }
}

fn number_slot(iterator: &ObjectRef, slot: usize) -> f64 {
    match heap::internal_slot(iterator, slot) {
        JsValue::Number(number) => number,
        _ => 0.0,
    }
}

/// Ends an iteration: the iterator lets go of what it walks, and gives
/// back its cursor.
fn finish(iterator: &ObjectRef, source: IterSource) {
    let place = heap::internal_slot(iterator, PLACE);
    let walked = heap::internal_slot(iterator, SOURCE);
    heap::set_internal_slot(iterator, SOURCE, JsValue::Undefined);
    heap::set_internal_slot(iterator, PLACE, JsValue::Undefined);
    if matches!(source, IterSource::Map | IterSource::Set)
        && let (JsValue::Object(map), JsValue::Number(handle)) = (&walked, place)
    {
        super::collection::close_cursor(map, handle as usize);
    }
    drop(walked);
}

/// Moves a built-in iterator on, as its `next` does: its next value, or
/// `None` once it is done, which it then stays.
pub(crate) fn step(
    invoke: &mut dyn Invoke,
    iterator: &ObjectRef,
) -> Result<Option<JsValue>, Error> {
    let Some(Internal::Iterator(source)) = heap::internal_kind(iterator) else {
        return Err(internal("not an iterator"));
    };
    let walked = heap::internal_slot(iterator, SOURCE);
    if matches!(walked, JsValue::Undefined) {
        return Ok(None);
    }
    let kind = number_slot(iterator, KIND);
    if kind == DELEGATE {
        let JsValue::Object(inner) = &walked else {
            return Err(internal("a delegate lost its iterator"));
        };
        let value = step(invoke, inner)?;
        if value.is_none() {
            heap::set_internal_slot(iterator, SOURCE, JsValue::Undefined);
        }
        return Ok(value);
    }
    let found = match (source, &walked) {
        (IterSource::Array, JsValue::Object(array)) => {
            let index = number_slot(iterator, PLACE) as usize;
            if index < heap::array_length(array) {
                heap::set_internal_slot(iterator, PLACE, JsValue::Number((index + 1) as f64));
                let position = JsValue::Number(index as f64);
                Some(match Kind::of(kind) {
                    Kind::Keys => position,
                    Kind::Values => super::get(invoke, &walked, &super::index_key(index))?,
                    Kind::Entries => {
                        let value = super::get(invoke, &walked, &super::index_key(index))?;
                        JsValue::Object(heap::new_array(vec![position, value])?)
                    }
                })
            } else {
                None
            }
        }
        (IterSource::String, JsValue::String(text)) => {
            let offset = number_slot(iterator, PLACE) as usize;
            match text.get(offset..).and_then(|rest| rest.chars().next()) {
                Some(ch) => {
                    let next = offset + ch.len_utf8();
                    heap::set_internal_slot(iterator, PLACE, JsValue::Number(next as f64));
                    Some(JsValue::String(Arc::from(ch.to_string())))
                }
                None => None,
            }
        }
        (IterSource::String, JsValue::IllFormed(units)) => {
            let offset = number_slot(iterator, PLACE) as usize;
            match units.get(offset) {
                Some(&first) => {
                    let pair = value::is_high_surrogate(first)
                        && units
                            .get(offset + 1)
                            .is_some_and(|&second| value::is_low_surrogate(second));
                    let next = offset + if pair { 2 } else { 1 };
                    heap::set_internal_slot(iterator, PLACE, JsValue::Number(next as f64));
                    Some(value::from_units(&units[offset..next]))
                }
                None => None,
            }
        }
        (IterSource::Map | IterSource::Set, JsValue::Object(map)) => {
            let handle = number_slot(iterator, PLACE) as usize;
            match super::collection::cursor_next(map, handle)? {
                Some((key, value)) => Some(match (source, Kind::of(kind)) {
                    (IterSource::Map, Kind::Keys)
                    | (IterSource::Set, Kind::Keys | Kind::Values) => key,
                    (IterSource::Map, Kind::Values) => value,
                    _ => JsValue::Object(heap::new_array(vec![key, value])?),
                }),
                None => None,
            }
        }
        (IterSource::RegExpString, _) => {
            let JsValue::String(text) = heap::internal_slot(iterator, TEXT) else {
                return Err(internal("a RegExp String Iterator lost its string"));
            };
            let flags = kind as u8;
            let global = flags & 1 != 0;
            let unicode = flags & 2 != 0;
            let found = super::regexp::match_all_step(invoke, &walked, &text, unicode)?;
            // Without `g`, the first match is the last.
            if found.is_some() && !global {
                finish(iterator, source);
            }
            found
        }
        _ => return Err(internal("an iterator lost what it walks")),
    };
    if found.is_none() {
        finish(iterator, source);
    }
    Ok(found)
}

/// Steps the hidden iterator of `for...of`: whether it found a value, which
/// it keeps as its current one.
pub(crate) fn advance(invoke: &mut dyn Invoke, iterator: &ObjectRef) -> Result<bool, Error> {
    let found = step(invoke, iterator)?;
    let more = found.is_some();
    heap::set_internal_slot(iterator, CURRENT, found.unwrap_or(JsValue::Undefined));
    Ok(more)
}

/// The value the hidden iterator of `for...of` is at.
pub(crate) fn current(iterator: &ObjectRef) -> JsValue {
    heap::internal_slot(iterator, CURRENT)
}

/// The values an iterator gives from where it is, at most `most` of them
/// (all when `None`), charged by batches against the step limit.
pub(crate) fn drain(
    invoke: &mut dyn Invoke,
    iterator: &ObjectRef,
    most: Option<usize>,
) -> Result<Vec<JsValue>, Error> {
    let mut values = Vec::new();
    while most.is_none_or(|most| values.len() < most) {
        let Some(value) = step(invoke, iterator)? else {
            break;
        };
        values.push(value);
        if values.len() % WORK_PER_STEP == 0 {
            invoke.charge(WORK_PER_STEP)?;
        }
        if values.len() > heap::MAX_ARRAY_LENGTH {
            return Err(Error::new(ErrorKind::Limit, "an array grew too long"));
        }
    }
    Ok(values)
}

/// The entries `console.log` shows of an iterator of a map or a set: what
/// it gives, whether it gives entries, at most `most` values in the order
/// it would give them without moving it (a key and a value each for the
/// entries of a map, a value twice for those of a set), and how many it
/// has left. `None` for any other object.
pub(super) fn preview(
    object: &ObjectRef,
    most: usize,
) -> Option<(IterSource, Kind, Vec<JsValue>, usize)> {
    let Some(Internal::Iterator(source @ (IterSource::Map | IterSource::Set))) =
        heap::internal_kind(object)
    else {
        return None;
    };
    let kind = Kind::of(number_slot(object, KIND));
    let (JsValue::Object(map), JsValue::Number(handle)) = (
        heap::internal_slot(object, SOURCE),
        heap::internal_slot(object, PLACE),
    ) else {
        return Some((source, kind, Vec::new(), 0));
    };
    let (entries, remaining) = super::collection::cursor_preview(&map, handle as usize, most)?;
    let width = if source == IterSource::Map { 2 } else { 1 };
    let mut values = Vec::new();
    for entry in entries.chunks(width) {
        let key = entry[0].clone();
        let value = entry[width - 1].clone();
        match (source, kind) {
            (IterSource::Map, Kind::Values) => values.push(value),
            (_, Kind::Entries) => {
                values.push(key);
                values.push(value);
            }
            _ => values.push(key),
        }
    }
    Some((source, kind, values, remaining))
}

pub(super) fn call(builtin: Builtin, cx: Args<'_>) -> Result<JsValue, Error> {
    let source = match builtin {
        Builtin::ArrayKeys | Builtin::ArrayValues | Builtin::ArrayEntries => {
            let kind = match builtin {
                Builtin::ArrayKeys => Kind::Keys,
                Builtin::ArrayValues => Kind::Values,
                _ => Kind::Entries,
            };
            return match &cx.this {
                JsValue::Undefined | JsValue::Null => {
                    Err(type_error("Cannot convert undefined or null to object"))
                }
                JsValue::Object(array) if heap::is_array(&cx.this) => {
                    Ok(JsValue::Object(array_iterator(array, kind)?))
                }
                _ => Err(unsupported(format!(
                    "`Array.prototype.{}` of something other than an array is not supported yet",
                    builtin.name()
                ))),
            };
        }
        Builtin::IteratorConstructorGetter => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "the built-in `Iterator` is not supported yet",
            ));
        }
        // `%IteratorPrototype%[Symbol.iterator]` gives its receiver.
        Builtin::IteratorSelf => return Ok(cx.this),
        Builtin::StringIterator => {
            let text = match &cx.this {
                JsValue::Undefined | JsValue::Null => {
                    return Err(type_error(
                        "String.prototype[Symbol.iterator] called on null or undefined",
                    ));
                }
                this @ (JsValue::String(_) | JsValue::IllFormed(_)) => this.clone(),
                _ => {
                    return Err(unsupported(
                        "`String.prototype[Symbol.iterator]` of something other than a string is not supported yet",
                    ));
                }
            };
            return Ok(JsValue::Object(string_iterator(text)?));
        }
        Builtin::ArrayIteratorNext => IterSource::Array,
        Builtin::StringIteratorNext => IterSource::String,
        Builtin::MapIteratorNext => IterSource::Map,
        Builtin::SetIteratorNext => IterSource::Set,
        Builtin::RegExpStringIteratorNext => IterSource::RegExpString,
        _ => return Err(internal("not an iterator function")),
    };
    let iterator = match &cx.this {
        JsValue::Object(object)
            if heap::internal_kind(object) == Some(Internal::Iterator(source)) =>
        {
            object.clone()
        }
        other => return Err(incompatible(next_name(source), other)),
    };
    let value = step(cx.invoke, &iterator)?;
    let done = value.is_none();
    Ok(JsValue::Object(heap::new_object(vec![
        (Arc::from("value"), value.unwrap_or(JsValue::Undefined)),
        (Arc::from("done"), JsValue::Boolean(done)),
    ])?))
}
