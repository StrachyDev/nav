// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `Map` and `Set`.
//!
//! A map or a set is an object of class [`Internal::Map`] or
//! [`Internal::Set`] whose `elements` hold its entries in insertion order:
//! a key and a value per entry for a map, a key per entry for a set. They
//! are what reference counting and the cycle pass see. A deleted entry
//! leaves a tombstone, its values replaced by `undefined`, so that an
//! iteration under way keeps its place, as the lists of records of the
//! specification do.
//!
//! Beside the entries, the object keeps a [`KeyIndex`] that maps each key
//! to its place, so that a lookup takes constant time on average. It holds
//! no value: numbers by their bits once `-0` and NaN are made canonical
//! (SameValueZero), strings by content, objects by identity, which their
//! entry keeps alive until the index forgets them. Tombstones are
//! compacted once they outnumber the entries. The iterations under way
//! (`forEach`, and `Map.groupBy` or a constructor reading a map or a set)
//! keep their place in the index, which compaction moves as V8 moves its
//! iterators when it rebuilds a table, so that compacting is never
//! observable.
//!
//! `keys()`, `values()` and `entries()` return iterator objects (see
//! [`super::iterator`]) whose place is such a cursor, given back when the
//! iteration ends or when the iterator dies. The set methods given a
//! set-like object that is neither a map nor a set are refused: they would
//! call its `keys` and the `next` of what it returns. The prototype of a
//! map or a set cannot change, and no other object may inherit from
//! `Map.prototype` or `Set.prototype` (see [`heap::set_prototype`]), so
//! that `Symbol.toStringTag`, which scripts cannot read yet, is always the
//! one of the class.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::iterator::{Iterable, Kind};
use super::{
    Args, Builtin, Global, Invoke, Member, WORK_PER_STEP, callback, range_error, type_error,
    unsupported,
};
use crate::heap::{self, Callable, Internal, ObjectRef, PropertyKey};
use crate::number::number_to_string;
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind};

/// Most entries of one map or set, tombstones included. V8 allows more;
/// reaching this one is a limit of the engine, not a JavaScript error.
const MAX_SLOTS: usize = heap::MAX_ARRAY_LENGTH;
/// Fewest tombstones worth compacting, when they also outnumber the
/// entries: compaction then costs a constant per deletion on average.
const MIN_COMPACTION: usize = 8;

/// A key as the index hashes it: SameValueZero classes, numbers by their
/// bits once `-0` and NaN are canonical, strings by content, objects by
/// identity.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    Undefined,
    Null,
    Boolean(bool),
    Number(u64),
    String(Arc<str>),
    /// A string with a lone surrogate: each string has one form, so the
    /// forms never collide.
    IllFormed(Arc<[u16]>),
    Object(usize),
    Symbol(crate::value::Symbol),
}

impl Key {
    fn of(value: &JsValue) -> Self {
        match value {
            JsValue::Undefined => Self::Undefined,
            JsValue::Null => Self::Null,
            JsValue::Boolean(boolean) => Self::Boolean(*boolean),
            JsValue::Number(number) if number.is_nan() => Self::Number(f64::NAN.to_bits()),
            JsValue::Number(number) if *number == 0.0 => Self::Number(0),
            JsValue::Number(number) => Self::Number(number.to_bits()),
            JsValue::String(text) => Self::String(Arc::clone(text)),
            JsValue::IllFormed(units) => Self::IllFormed(Arc::clone(units)),
            JsValue::Object(object) | JsValue::Function(object) => {
                Self::Object(heap::address(object))
            }
            JsValue::Symbol(symbol) => Self::Symbol(symbol.clone()),
        }
    }
}

/// The hash index of a map or a set, kept beside its entries.
#[derive(Default)]
pub(crate) struct KeyIndex {
    /// The slot of each live key.
    slots: HashMap<Key, usize>,
    /// Whether each slot holds an entry; a deleted one is a tombstone.
    live: Vec<bool>,
    /// Tombstones among the slots.
    dead: usize,
    /// The next slot of each iteration under way; `None` marks a free place.
    cursors: Vec<Option<usize>>,
}

/// Cursors opened and not given back yet, in the whole process: a map that
/// dies does not give its cursors back, so that a test can tell an
/// iteration that never gave its cursor back.
static OPEN_CURSORS: AtomicUsize = AtomicUsize::new(0);

/// The cursors of maps and sets opened and not given back, across threads.
/// Every iteration gives its cursor back when it ends, when it is left, and
/// when its iterator dies unfinished, so this returns to zero once no
/// script runs.
pub fn open_cursors() -> usize {
    OPEN_CURSORS.load(Ordering::Relaxed)
}

impl KeyIndex {
    /// Registers a new cursor at the start; its handle.
    fn open(&mut self) -> usize {
        OPEN_CURSORS.fetch_add(1, Ordering::Relaxed);
        match self.cursors.iter().position(Option::is_none) {
            Some(free) => {
                self.cursors[free] = Some(0);
                free
            }
            None => {
                self.cursors.push(Some(0));
                self.cursors.len() - 1
            }
        }
    }

    /// Gives back cursor `handle`. The caller forgets it: the handle may go
    /// to another iteration next.
    pub(crate) fn release(&mut self, handle: usize) {
        if let Some(place) = self.cursors.get_mut(handle)
            && place.take().is_some()
        {
            OPEN_CURSORS.fetch_sub(1, Ordering::Relaxed);
        }
        while self.cursors.last() == Some(&None) {
            self.cursors.pop();
        }
    }

    /// The next entry of cursor `handle` and moves it on: its slot.
    fn advance(&mut self, handle: usize) -> Option<usize> {
        let Some(Some(mut slot)) = self.cursors.get(handle).copied() else {
            return None;
        };
        while slot < self.live.len() && !self.live[slot] {
            slot += 1;
        }
        let found = slot < self.live.len();
        self.cursors[handle] = Some(slot + usize::from(found));
        found.then_some(slot)
    }
}

/// Charges the entries a loop goes through, a step for every
/// [`WORK_PER_STEP`] of them: charging them one by one would round each
/// to nothing.
#[derive(Default)]
struct Meter(usize);

impl Meter {
    fn tick(&mut self, cx: &mut Args<'_>) -> Result<(), Error> {
        self.0 += 1;
        if self.0 == WORK_PER_STEP {
            self.0 = 0;
            cx.charge(WORK_PER_STEP)?;
        }
        Ok(())
    }
}

/// Values per entry: a key and a value for a map, a key for a set.
fn width(kind: Internal) -> usize {
    if kind == Internal::Map { 2 } else { 1 }
}

fn name_key(name: &str) -> PropertyKey {
    PropertyKey::Name(Arc::from(name))
}

/// Runs `f` on the entries and the index of a map or a set; see
/// [`heap::with_keyed`] for what `f` must not do.
fn keyed<R>(
    object: &ObjectRef,
    f: impl FnOnce(&mut Vec<JsValue>, &mut KeyIndex) -> R,
) -> Result<R, Error> {
    heap::with_keyed(object, f).ok_or_else(|| Error::new(ErrorKind::Internal, "not a map or a set"))
}

/// A key as a map or a set stores it: `-0` becomes `+0`.
fn canonical(key: JsValue) -> JsValue {
    match &key {
        JsValue::Number(number) if *number == 0.0 => JsValue::Number(0.0),
        _ => key,
    }
}

/// The value of `key` in a map, or the stored key in a set.
fn find(object: &ObjectRef, width: usize, key: &JsValue) -> Result<Option<JsValue>, Error> {
    let key = Key::of(key);
    keyed(object, |elements, index| {
        index
            .slots
            .get(&key)
            .map(|&slot| elements[slot * width + width - 1].clone())
    })
}

/// Adds `key` (with `value` for a map) or, when the key is there, replaces
/// its value. Returns the work done.
fn insert(object: &ObjectRef, key: JsValue, value: Option<JsValue>) -> Result<usize, Error> {
    let key = canonical(key);
    let hash = Key::of(&key);
    let width = 1 + usize::from(value.is_some());
    let (displaced, work) = keyed(object, |elements, index| {
        if let Some(&slot) = index.slots.get(&hash) {
            let displaced =
                value.map(|value| std::mem::replace(&mut elements[slot * width + 1], value));
            return Ok((displaced, 0));
        }
        let mut work = 0;
        if index.live.len() >= MAX_SLOTS {
            work = compact(elements, index, width);
            if index.live.len() >= MAX_SLOTS {
                return Err(Error::new(
                    ErrorKind::Limit,
                    "a map or a set grew too large",
                ));
            }
        }
        index.slots.insert(hash, index.live.len());
        index.live.push(true);
        elements.push(key);
        elements.extend(value);
        Ok((None, work))
    })??;
    drop(displaced);
    Ok(work)
}

/// Deletes `key`; returns whether it was there, and the work done.
fn remove(object: &ObjectRef, width: usize, key: &JsValue) -> Result<(bool, usize), Error> {
    let hash = Key::of(key);
    let (removed, work) = keyed(object, |elements, index| {
        let Some(slot) = index.slots.remove(&hash) else {
            return (Vec::new(), None);
        };
        index.live[slot] = false;
        index.dead += 1;
        let removed: Vec<JsValue> = elements[slot * width..(slot + 1) * width]
            .iter_mut()
            .map(|value| std::mem::replace(value, JsValue::Undefined))
            .collect();
        let work = if index.dead >= MIN_COMPACTION && index.dead > index.slots.len() {
            compact(elements, index, width)
        } else {
            0
        };
        (removed, Some(work))
    })?;
    drop(removed);
    Ok((work.is_some(), work.unwrap_or(0)))
}

/// Removes the tombstones. Every slot moves back by the tombstones before
/// it, and so does every cursor, which then still points at the entry it
/// would have visited next. Returns the work done.
fn compact(elements: &mut Vec<JsValue>, index: &mut KeyIndex, width: usize) -> usize {
    let slots = index.live.len();
    // The new place of each slot: the live slots before it.
    let mut moved = Vec::with_capacity(slots + 1);
    let mut kept = 0;
    for &live in &index.live {
        moved.push(kept);
        if live {
            kept += 1;
        }
    }
    moved.push(kept);
    let mut write = 0;
    for (slot, &live) in index.live.iter().enumerate() {
        if live {
            if write != slot {
                for offset in 0..width {
                    elements.swap(write * width + offset, slot * width + offset);
                }
            }
            write += 1;
        }
    }
    // Only the `undefined` of tombstones is left past the live entries.
    elements.truncate(kept * width);
    if elements.capacity() > 2 * elements.len() + 16 {
        elements.shrink_to_fit();
    }
    for slot in index.slots.values_mut() {
        *slot = moved[*slot];
    }
    for cursor in index.cursors.iter_mut().flatten() {
        *cursor = moved[(*cursor).min(slots)];
    }
    index.live.clear();
    index.live.resize(kept, true);
    index.dead = 0;
    if index.slots.capacity() > 2 * index.slots.len() + 16 {
        index.slots.shrink_to_fit();
    }
    slots
}

/// Deletes every entry; iterations under way go on from the start, where
/// entries added later will be. Returns the work done.
fn clear(object: &ObjectRef) -> Result<usize, Error> {
    let removed = keyed(object, |elements, index| {
        let mut cursors = std::mem::take(&mut index.cursors);
        for cursor in cursors.iter_mut().flatten() {
            *cursor = 0;
        }
        *index = KeyIndex {
            cursors,
            ..KeyIndex::default()
        };
        std::mem::take(elements)
    })?;
    let work = removed.len();
    drop(removed);
    Ok(work)
}

/// The number of entries.
fn size(object: &ObjectRef) -> Result<usize, Error> {
    keyed(object, |_, index| index.slots.len())
}

/// The keys of a map or a set, in order.
fn keys(object: &ObjectRef, width: usize) -> Result<Vec<JsValue>, Error> {
    keyed(object, |elements, index| {
        index
            .live
            .iter()
            .enumerate()
            .filter(|(_, live)| **live)
            .map(|(slot, _)| elements[slot * width].clone())
            .collect()
    })
}

thread_local! {
    /// Slots `console.log` went through in maps and sets, which it charges
    /// once the line is made.
    static SHOWN: Cell<usize> = const { Cell::new(0) };
}

/// The kind, the size and the first `most` entries of a map or a set, in
/// order, a key and a value each for a map, a key each for a set; `None`
/// for any other object.
pub(super) fn contents(object: &ObjectRef, most: usize) -> Option<(Internal, usize, Vec<JsValue>)> {
    let kind = heap::internal_kind(object)?;
    if !matches!(kind, Internal::Map | Internal::Set) {
        return None;
    }
    let width = width(kind);
    let (size, entries, scanned) = heap::with_keyed(object, |elements, index| {
        let mut entries = Vec::new();
        let mut scanned = 0;
        for (slot, live) in index.live.iter().enumerate() {
            if entries.len() >= most * width {
                break;
            }
            scanned += 1;
            if *live {
                entries.extend(elements[slot * width..(slot + 1) * width].iter().cloned());
            }
        }
        (index.slots.len(), entries, scanned)
    })?;
    SHOWN.with(|shown| shown.set(shown.get().saturating_add(scanned)));
    Some((kind, size, entries))
}

/// The slots [`contents`] went through since the last call.
pub(super) fn take_shown() -> usize {
    SHOWN.with(|shown| shown.replace(0))
}

/// `Map` or `Set` for `Map.prototype` and `Set.prototype`, whose
/// `Symbol.toStringTag` it is.
pub(super) fn prototype_tag(object: &ObjectRef) -> Option<&'static str> {
    match heap::namespace_of(object)? {
        Global::MapPrototype => Some("Map"),
        Global::SetPrototype => Some("Set"),
        _ => None,
    }
}

/// Whether `value` is a map, a set, an iterator or one of their
/// prototypes: what `console.log` shows with its entries.
pub(crate) fn is_keyed(value: &JsValue) -> bool {
    match value {
        JsValue::Object(object) => {
            matches!(
                heap::internal_kind(object),
                Some(Internal::Map | Internal::Set | Internal::Iterator(_))
            ) || prototype_tag(object).is_some()
                || heap::namespace_of(object).is_some_and(|global| {
                    global.iterator_source().is_some() || global == Global::IteratorPrototype
                })
        }
        _ => false,
    }
}

/// Starts an iteration of a map or a set that outlives a call, as an
/// iterator object does: the handle of its cursor, which [`cursor_next`]
/// moves and [`close_cursor`] gives back.
pub(crate) fn open_cursor(object: &ObjectRef) -> Result<usize, Error> {
    keyed(object, |_, index| index.open())
}

/// The next entry of the iteration `handle`: a map's key and value, a
/// set's value twice; `None` at the end.
pub(crate) fn cursor_next(
    object: &ObjectRef,
    handle: usize,
) -> Result<Option<(JsValue, JsValue)>, Error> {
    let width = width(heap::internal_kind(object).unwrap_or(Internal::Set));
    keyed(object, |elements, index| {
        index.advance(handle).map(|slot| {
            let key = elements[slot * width].clone();
            let value = elements[slot * width + width - 1].clone();
            (key, value)
        })
    })
}

/// Gives back the iteration `handle`, which the caller forgets.
pub(crate) fn close_cursor(object: &ObjectRef, handle: usize) {
    heap::with_keyed(object, |_, index| index.release(handle));
}

/// The entries the iteration `handle` has yet to visit, without moving
/// it: at most `most` of them, a key and a value each for a map, a key
/// each for a set, and how many there are in all. The slots gone through
/// count for [`take_shown`].
pub(crate) fn cursor_preview(
    object: &ObjectRef,
    handle: usize,
    most: usize,
) -> Option<(Vec<JsValue>, usize)> {
    let width = width(heap::internal_kind(object)?);
    let (entries, remaining, scanned) = heap::with_keyed(object, |elements, index| {
        let mut entries = Vec::new();
        let mut remaining = 0;
        let start = index
            .cursors
            .get(handle)
            .copied()
            .flatten()
            .unwrap_or(usize::MAX);
        let mut scanned = 0;
        for slot in start.min(index.live.len())..index.live.len() {
            scanned += 1;
            if index.live[slot] {
                if remaining < most {
                    entries.extend(elements[slot * width..(slot + 1) * width].iter().cloned());
                }
                remaining += 1;
            }
        }
        (entries, remaining, scanned)
    })?;
    SHOWN.with(|shown| shown.set(shown.get().saturating_add(scanned)));
    Some((entries, remaining))
}

/// An iteration of a map or a set under way. Its place is kept in the
/// index, which moves it when compacting, and given up when the iteration
/// ends, however it ends.
struct Cursor {
    object: ObjectRef,
    handle: usize,
    width: usize,
}

impl Cursor {
    fn open(object: &ObjectRef, width: usize) -> Result<Self, Error> {
        Ok(Self {
            object: object.clone(),
            handle: open_cursor(object)?,
            width,
        })
    }

    /// The next entry: its key, and its value (the key again for a set).
    fn next(&self) -> Result<Option<(JsValue, JsValue)>, Error> {
        let (handle, width) = (self.handle, self.width);
        keyed(&self.object, |elements, index| {
            index.advance(handle).map(|slot| {
                let key = elements[slot * width].clone();
                let value = elements[slot * width + width - 1].clone();
                (key, value)
            })
        })
    }
}

impl Drop for Cursor {
    fn drop(&mut self) {
        close_cursor(&self.object, self.handle);
    }
}

/// The values an iterable gives, for the iterables the engine has: arrays,
/// strings, maps, sets and iterator objects. Each is read as its iterator
/// reads it, live: the length of an array again at each step, and the
/// entries a map gains during the iteration. An iterator object is stepped
/// itself, sharing its place with the script.
enum Source {
    Array { array: JsValue, next: usize },
    String { text: Arc<str>, next: usize },
    Keyed { cursor: Cursor, kind: Internal },
    Iterator(ObjectRef),
}

impl Source {
    fn new(iterable: &JsValue) -> Result<Self, Error> {
        Ok(match super::iterator::classify(iterable)? {
            Some(Iterable::Array(array)) => Self::Array {
                array: JsValue::Object(array),
                next: 0,
            },
            Some(Iterable::String(text)) => Self::String { text, next: 0 },
            Some(Iterable::Keyed(object, kind)) => Self::Keyed {
                cursor: Cursor::open(&object, width(kind))?,
                kind,
            },
            Some(Iterable::Iterator(iterator)) => Self::Iterator(iterator),
            None => return Err(not_iterable(iterable)),
        })
    }

    fn next(&mut self, cx: &mut Args<'_>) -> Result<Option<JsValue>, Error> {
        match self {
            Self::Array { array, next } => {
                let Some(object) = array.as_object() else {
                    return Ok(None);
                };
                if *next >= heap::array_length(object) {
                    return Ok(None);
                }
                let value = cx.get(array, &super::index_key(*next))?;
                *next += 1;
                Ok(Some(value))
            }
            // Strings iterate by code points.
            Self::String { text, next } => {
                let Some(ch) = text[*next..].chars().next() else {
                    return Ok(None);
                };
                *next += ch.len_utf8();
                Ok(Some(JsValue::String(Arc::from(ch.to_string()))))
            }
            Self::Keyed { cursor, kind } => Ok(match cursor.next()? {
                None => None,
                Some((key, value)) if *kind == Internal::Map => {
                    Some(JsValue::Object(heap::new_array(vec![key, value])?))
                }
                Some((key, _)) => Some(key),
            }),
            Self::Iterator(iterator) => super::iterator::step(cx.invoke, iterator),
        }
    }
}

/// V8's error for a value that has no iterator.
pub(crate) fn not_iterable(value: &JsValue) -> Error {
    let text = match value {
        JsValue::Undefined | JsValue::Null => value::type_name(value).to_owned(),
        // A function in V8, a namespace here.
        JsValue::Object(object)
            if heap::namespace_of(object) == Some(Global::FunctionPrototype) =>
        {
            "function".to_owned()
        }
        JsValue::Object(_) => "object".to_owned(),
        JsValue::Function(_) => "function".to_owned(),
        // V8 shows only the type of a symbol.
        JsValue::Symbol(_) => "symbol".to_owned(),
        other => match value::to_js_string(other) {
            Ok(text) => format!("{} {text}", value::type_of(other)),
            Err(error) => return error,
        },
    };
    type_error(format!(
        "{text} is not iterable (cannot read property Symbol(Symbol.iterator))"
    ))
}

/// The built-in a function value runs, if it is one.
fn builtin_of(value: &JsValue) -> Option<Builtin> {
    match value {
        JsValue::Function(function) => match heap::callable(function) {
            Ok(Callable::Builtin(builtin)) => Some(builtin),
            _ => None,
        },
        _ => None,
    }
}

/// How V8 shows a value in its messages without running script code
/// (`NoSideEffectsToString`): a primitive as its string (a symbol as
/// `Symbol(description)`), a function by its
/// source, an error as `Error.prototype.toString` would, an object whose
/// `toString` is `Object.prototype.toString` as `#<Constructor>`, any other
/// as `[object Tag]`. Accessors are not called: they count as missing.
pub(crate) fn receiver_text(value: &JsValue) -> Result<String, Error> {
    let object = match value {
        JsValue::Object(object) => object,
        JsValue::Function(function) => return Ok(heap::function_source(function).to_string()),
        // `Symbol(description)`, where `ToString` would throw.
        JsValue::Symbol(symbol) => return Ok(symbol.descriptive()),
        other => return Ok(value::to_js_string(other)?.to_string()),
    };
    match heap::namespace_of(object) {
        // A function in V8, a namespace here.
        Some(Global::FunctionPrototype) => return Ok("function () { [native code] }".to_owned()),
        // Its `constructor` and its `Symbol.toStringTag` are accessors,
        // which V8 counts as missing here.
        Some(Global::IteratorPrototype) => return Ok("[object Object]".to_owned()),
        _ => {}
    }
    let data = |name: &str| -> Result<JsValue, Error> {
        Ok(match heap::lookup(value, &name_key(name))? {
            heap::Found::Value(found) => found,
            heap::Found::Getter(_) => JsValue::Undefined,
        })
    };
    let to_string = builtin_of(&data("toString")?);
    if heap::is_error(object) || to_string == Some(Builtin::ErrorToString) {
        return Ok(heap::error_to_string(object)?.to_string());
    }
    if to_string == Some(Builtin::ObjectToString)
        && let constructor @ JsValue::Function(_) = data("constructor")?
    {
        match heap::get(&constructor, &name_key("name"))? {
            JsValue::String(name) if !name.is_empty() => return Ok(format!("#<{name}>")),
            JsValue::IllFormed(_) => return Err(value::ill_formed_unsupported()),
            _ => {}
        }
    }
    Ok(format!("[object {}]", heap::tag(object)))
}

/// V8's error for a method called on a value that is not of its kind.
fn incompatible(method: &str, receiver: &JsValue) -> Error {
    match receiver_text(receiver) {
        Ok(text) => type_error(format!(
            "Method {method} called on incompatible receiver {text}"
        )),
        Err(error) => error,
    }
}

/// The kind of object a method of a prototype works on.
fn owner(builtin: Builtin) -> Internal {
    match builtin {
        Builtin::MapGet
        | Builtin::MapSet
        | Builtin::MapHas
        | Builtin::MapDelete
        | Builtin::MapClear
        | Builtin::MapForEach
        | Builtin::MapSize
        | Builtin::MapKeys
        | Builtin::MapValues
        | Builtin::MapEntries => Internal::Map,
        _ => Internal::Set,
    }
}

/// The name V8 gives a method in its errors: `Map.prototype.get`,
/// `get Map.prototype.size`.
fn method_name(builtin: Builtin) -> String {
    let owner = if owner(builtin) == Internal::Map {
        "Map"
    } else {
        "Set"
    };
    match builtin {
        Builtin::MapSize | Builtin::SetSize => format!("get {owner}.prototype.size"),
        other => format!("{owner}.prototype.{}", other.name()),
    }
}

/// The members of `Map.prototype` or `Set.prototype`.
pub(super) fn prototype_member(kind: Internal, name: &str) -> Option<Member> {
    let builtin = match (kind, name) {
        (Internal::Map, "size") => return Some(Member::Getter(Builtin::MapSize)),
        (Internal::Set, "size") => return Some(Member::Getter(Builtin::SetSize)),
        (Internal::Map, "get") => Builtin::MapGet,
        (Internal::Map, "set") => Builtin::MapSet,
        (Internal::Map, "has") => Builtin::MapHas,
        (Internal::Map, "delete") => Builtin::MapDelete,
        (Internal::Map, "clear") => Builtin::MapClear,
        (Internal::Map, "forEach") => Builtin::MapForEach,
        (Internal::Map, "keys") => Builtin::MapKeys,
        (Internal::Map, "values") => Builtin::MapValues,
        (Internal::Map, "entries") => Builtin::MapEntries,
        (Internal::Set, "add") => Builtin::SetAdd,
        (Internal::Set, "has") => Builtin::SetHas,
        (Internal::Set, "delete") => Builtin::SetDelete,
        (Internal::Set, "clear") => Builtin::SetClear,
        (Internal::Set, "forEach") => Builtin::SetForEach,
        // `keys` is the same function as `values`, as in V8.
        (Internal::Set, "keys" | "values") => Builtin::SetValues,
        (Internal::Set, "entries") => Builtin::SetEntries,
        (Internal::Set, "union") => Builtin::SetUnion,
        (Internal::Set, "intersection") => Builtin::SetIntersection,
        (Internal::Set, "difference") => Builtin::SetDifference,
        (Internal::Set, "symmetricDifference") => Builtin::SetSymmetricDifference,
        (Internal::Set, "isSubsetOf") => Builtin::SetIsSubsetOf,
        (Internal::Set, "isSupersetOf") => Builtin::SetIsSupersetOf,
        (Internal::Set, "isDisjointFrom") => Builtin::SetIsDisjointFrom,
        _ => return None,
    };
    Some(Member::Function(builtin))
}

/// The static members of `Map` and `Set`.
pub(super) fn static_member(builtin: Builtin, name: &str) -> Option<Member> {
    match (builtin, name) {
        (Builtin::MapConstructor, "groupBy") => Some(Member::Function(Builtin::MapGroupBy)),
        _ => None,
    }
}

/// A new empty map or set.
fn new_collection(kind: Internal) -> Result<ObjectRef, Error> {
    let prototype = heap::global(if kind == Internal::Map {
        Global::MapPrototype
    } else {
        Global::SetPrototype
    })?;
    let Some(prototype) = prototype.as_object() else {
        return Err(Error::new(ErrorKind::Internal, "a prototype is no object"));
    };
    heap::new_internal_object(kind, prototype)
}

/// `new Map(iterable)` and `new Set(iterable)`.
pub(super) fn construct(
    builtin: Builtin,
    invoke: &mut dyn Invoke,
    args: Vec<JsValue>,
) -> Result<JsValue, Error> {
    let kind = if builtin == Builtin::MapConstructor {
        Internal::Map
    } else {
        Internal::Set
    };
    let object = new_collection(kind)?;
    let this = JsValue::Object(object.clone());
    let iterable = args.first().cloned().unwrap_or(JsValue::Undefined);
    let mut cx = Args {
        invoke,
        this: this.clone(),
        args,
        text: "",
    };
    if matches!(iterable, JsValue::Undefined | JsValue::Null) {
        return Ok(this);
    }
    // `set` and `add` are looked up on the new object, which only finds the
    // built-ins: their prototypes cannot change.
    let mut source = Source::new(&iterable)?;
    let mut meter = Meter::default();
    loop {
        meter.tick(&mut cx)?;
        // A map read from a map needs no entry arrays: nothing can observe
        // them.
        if let Source::Keyed {
            cursor,
            kind: Internal::Map,
        } = &source
            && kind == Internal::Map
        {
            let Some((key, value)) = cursor.next()? else {
                break;
            };
            insert(&object, key, Some(value))?;
            continue;
        }
        let Some(item) = source.next(&mut cx)? else {
            break;
        };
        if kind == Internal::Set {
            insert(&object, item, None)?;
            continue;
        }
        if item.as_object().is_none() {
            return Err(type_error(format!(
                "Iterator value {} is not an entry object",
                value::to_js_string(&item)?
            )));
        }
        let key = cx.get(&item, &super::index_key(0))?;
        let value = cx.get(&item, &super::index_key(1))?;
        insert(&object, key, Some(value))?;
    }
    Ok(this)
}

pub(super) fn call(builtin: Builtin, mut cx: Args<'_>) -> Result<JsValue, Error> {
    match builtin {
        Builtin::MapConstructor | Builtin::SetConstructor => {
            return Err(type_error(format!(
                "Constructor {} requires 'new'",
                builtin.name()
            )));
        }
        Builtin::MapGroupBy => return group_by(&mut cx),
        _ => {}
    }
    let kind = owner(builtin);
    let object = match &cx.this {
        JsValue::Object(object) if heap::internal_kind(object) == Some(kind) => object.clone(),
        other => return Err(incompatible(&method_name(builtin), other)),
    };
    let width = width(kind);
    Ok(match builtin {
        Builtin::MapGet => find(&object, width, &cx.arg(0))?.unwrap_or(JsValue::Undefined),
        Builtin::MapHas | Builtin::SetHas => {
            JsValue::Boolean(find(&object, width, &cx.arg(0))?.is_some())
        }
        Builtin::MapSet | Builtin::SetAdd => {
            let value = (kind == Internal::Map).then(|| cx.arg(1));
            let work = insert(&object, cx.arg(0), value)?;
            cx.charge(work)?;
            cx.this.clone()
        }
        Builtin::MapDelete | Builtin::SetDelete => {
            let (found, work) = remove(&object, width, &cx.arg(0))?;
            cx.charge(work)?;
            JsValue::Boolean(found)
        }
        Builtin::MapClear | Builtin::SetClear => {
            let work = clear(&object)?;
            cx.charge(work)?;
            JsValue::Undefined
        }
        Builtin::MapSize | Builtin::SetSize => JsValue::Number(size(&object)? as f64),
        Builtin::MapForEach | Builtin::SetForEach => for_each(&mut cx, &object, width)?,
        Builtin::MapKeys => JsValue::Object(super::iterator::keyed_iterator(&object, Kind::Keys)?),
        Builtin::MapValues | Builtin::SetValues => {
            JsValue::Object(super::iterator::keyed_iterator(&object, Kind::Values)?)
        }
        Builtin::MapEntries | Builtin::SetEntries => {
            JsValue::Object(super::iterator::keyed_iterator(&object, Kind::Entries)?)
        }
        _ => set_method(&mut cx, builtin, &object)?,
    })
}

/// `forEach`: the callback receives the value, the key and the map (for a
/// set, the key twice), for every entry, those added during the loop
/// included, as long as they are there when reached.
fn for_each(cx: &mut Args<'_>, object: &ObjectRef, width: usize) -> Result<JsValue, Error> {
    let function = cx.arg(0);
    callback(&function)?;
    let this_arg = cx.arg(1);
    let this = cx.this.clone();
    let cursor = Cursor::open(object, width)?;
    let mut meter = Meter::default();
    while let Some((key, value)) = cursor.next()? {
        meter.tick(cx)?;
        cx.call_with(&function, this_arg.clone(), [value, key, this.clone()])?;
    }
    Ok(JsValue::Undefined)
}

/// `Map.groupBy(items, callback)`: a map from each key the callback gives
/// to the array of the items that gave it.
fn group_by(cx: &mut Args<'_>) -> Result<JsValue, Error> {
    let items = cx.arg(0);
    if matches!(items, JsValue::Undefined | JsValue::Null) {
        return Err(type_error("Map.groupBy called on null or undefined"));
    }
    let function = cx.arg(1);
    if !matches!(function, JsValue::Function(_)) {
        return Err(type_error(format!(
            "{} is not a function",
            receiver_text(&function)?
        )));
    }
    let mut source = Source::new(&items)?;
    // Nothing observes the map before it is returned: it is filled as the
    // items come.
    let groups = new_collection(Internal::Map)?;
    let mut position = 0usize;
    let mut meter = Meter::default();
    while let Some(item) = source.next(cx)? {
        meter.tick(cx)?;
        let key = canonical(cx.call(
            &function,
            JsValue::Undefined,
            vec![item.clone(), JsValue::Number(position as f64)],
        )?);
        match find(&groups, 2, &key)? {
            Some(JsValue::Object(group)) => {
                heap::array_push(&group, vec![item])?;
            }
            _ => {
                let group = JsValue::Object(heap::new_array(vec![item])?);
                insert(&groups, key, Some(group))?;
            }
        }
        position += 1;
    }
    Ok(JsValue::Object(groups))
}

/// `GetSetRecord` of the set methods, for a map or a set whose `has` and
/// `keys` are its own built-ins: the object, its kind and the size it
/// claims. Its errors are V8's; another set-like object is refused, since
/// it would need its `keys` iterator.
fn set_record(
    cx: &mut Args<'_>,
    builtin: Builtin,
    other: &JsValue,
) -> Result<(ObjectRef, Internal, f64), Error> {
    let method = method_name(builtin);
    let Some(object) = other.as_object().cloned() else {
        return Err(type_error(format!("{method} argument must be an object")));
    };
    let raw = cx.get(other, &name_key("size"))?;
    let number = value::to_number(&raw)?;
    if number.is_nan() {
        return Err(type_error("The .size property is NaN"));
    }
    // `ToIntegerOrInfinity`.
    let size = number.trunc() + 0.0;
    if size < 0.0 {
        return Err(range_error(format!(
            "'{}' is an invalid size",
            number_to_string(size)
        )));
    }
    let has = cx.get(other, &name_key("has"))?;
    if !matches!(has, JsValue::Function(_)) {
        return Err(type_error("string \"has\" is not a function"));
    }
    let keys = cx.get(other, &name_key("keys"))?;
    if !matches!(keys, JsValue::Function(_)) {
        return Err(type_error("string \"keys\" is not a function"));
    }
    match (
        heap::internal_kind(&object),
        builtin_of(&has),
        builtin_of(&keys),
    ) {
        (Some(Internal::Map), Some(Builtin::MapHas), Some(Builtin::MapKeys)) => {
            Ok((object, Internal::Map, size))
        }
        (Some(Internal::Set), Some(Builtin::SetHas), Some(Builtin::SetValues)) => {
            Ok((object, Internal::Set, size))
        }
        _ => Err(unsupported(format!(
            "`{method}` of an object other than a Map or a Set is not supported yet: it would need its `keys` iterator"
        ))),
    }
}

/// `union`, `intersection`, `difference`, `symmetricDifference`,
/// `isSubsetOf`, `isSupersetOf` and `isDisjointFrom`, as the specification
/// writes them: which side is iterated, and so the order of the result,
/// depends on the sizes. `has` and `keys` being built-ins, nothing runs
/// script code during the loops.
fn set_method(cx: &mut Args<'_>, builtin: Builtin, object: &ObjectRef) -> Result<JsValue, Error> {
    let other = cx.arg(0);
    let (other, other_kind, other_size) = set_record(cx, builtin, &other)?;
    let other_width = width(other_kind);
    let this_keys = keys(object, 1)?;
    let other_keys = keys(&other, other_width)?;
    cx.charge(this_keys.len() + other_keys.len())?;
    let this_size = this_keys.len() as f64;
    let in_other = |key: &JsValue| find(&other, other_width, key).map(|found| found.is_some());
    let in_this = |key: &JsValue| find(object, 1, key).map(|found| found.is_some());
    let result = |keys: Vec<JsValue>| -> Result<JsValue, Error> {
        let set = new_collection(Internal::Set)?;
        for key in keys {
            insert(&set, key, None)?;
        }
        Ok(JsValue::Object(set))
    };
    match builtin {
        Builtin::SetUnion => {
            let set = result(this_keys)?;
            if let JsValue::Object(target) = &set {
                for key in other_keys {
                    insert(target, key, None)?;
                }
            }
            Ok(set)
        }
        Builtin::SetIntersection => {
            let mut kept = Vec::new();
            if this_size <= other_size {
                for key in this_keys {
                    if in_other(&key)? {
                        kept.push(key);
                    }
                }
            } else {
                for key in other_keys {
                    if in_this(&key)? {
                        kept.push(key);
                    }
                }
            }
            result(kept)
        }
        Builtin::SetDifference => {
            let set = result(this_keys.clone())?;
            if let JsValue::Object(target) = &set {
                let removed: &[JsValue] = if this_size <= other_size {
                    &this_keys
                } else {
                    &other_keys
                };
                for key in removed {
                    if in_other(key)? {
                        remove(target, 1, key)?;
                    }
                }
            }
            Ok(set)
        }
        Builtin::SetSymmetricDifference => {
            let set = result(this_keys)?;
            if let JsValue::Object(target) = &set {
                for key in other_keys {
                    if in_this(&key)? {
                        remove(target, 1, &key)?;
                    } else {
                        insert(target, key, None)?;
                    }
                }
            }
            Ok(set)
        }
        Builtin::SetIsSubsetOf => {
            if this_size > other_size {
                return Ok(JsValue::Boolean(false));
            }
            for key in &this_keys {
                if !in_other(key)? {
                    return Ok(JsValue::Boolean(false));
                }
            }
            Ok(JsValue::Boolean(true))
        }
        Builtin::SetIsSupersetOf => {
            if this_size < other_size {
                return Ok(JsValue::Boolean(false));
            }
            for key in &other_keys {
                if !in_this(key)? {
                    return Ok(JsValue::Boolean(false));
                }
            }
            Ok(JsValue::Boolean(true))
        }
        Builtin::SetIsDisjointFrom => {
            let found = if this_size <= other_size {
                this_keys
                    .iter()
                    .map(in_other)
                    .collect::<Result<Vec<_>, _>>()?
            } else {
                other_keys
                    .iter()
                    .map(in_this)
                    .collect::<Result<Vec<_>, _>>()?
            };
            Ok(JsValue::Boolean(!found.contains(&true)))
        }
        _ => Err(Error::new(ErrorKind::Internal, "not a Map or Set function")),
    }
}
