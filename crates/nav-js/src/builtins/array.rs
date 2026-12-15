// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `Array` and `Array.prototype`.
//!
//! The methods work on arrays; calling them on other objects through `call`
//! is not supported yet. An array that was extended past its end has holes,
//! which most methods skip: they refuse such an array rather than visit the
//! holes as `undefined`.
//!
//! A callback may change the array it runs on: the methods read the length
//! once, as the specification says, and read each element when they reach
//! it.

use std::cmp::Ordering;
use std::sync::Arc;

use super::iterator::Iterable;
use super::{
    Args, Builtin, Member, callback, index_key, range_error, relative_index, to_integer,
    type_error, unsupported,
};
use crate::heap::{self, MAX_ARRAY_LENGTH, ObjectRef};
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind};

/// Deepest nesting `flat` follows.
const MAX_FLAT_DEPTH: usize = 1_000;

pub(super) fn static_member(name: &str) -> Option<Member> {
    Some(Member::Function(match name {
        "isArray" => Builtin::ArrayIsArray,
        "of" => Builtin::ArrayOf,
        "from" => Builtin::ArrayFrom,
        _ => return None,
    }))
}

pub(super) fn method(name: &str) -> Option<Builtin> {
    Some(match name {
        "at" => Builtin::ArrayAt,
        "concat" => Builtin::ArrayConcat,
        "entries" => Builtin::ArrayEntries,
        "every" => Builtin::ArrayEvery,
        "fill" => Builtin::ArrayFill,
        "filter" => Builtin::ArrayFilter,
        "find" => Builtin::ArrayFind,
        "findIndex" => Builtin::ArrayFindIndex,
        "findLast" => Builtin::ArrayFindLast,
        "findLastIndex" => Builtin::ArrayFindLastIndex,
        "flat" => Builtin::ArrayFlat,
        "flatMap" => Builtin::ArrayFlatMap,
        "forEach" => Builtin::ArrayForEach,
        "includes" => Builtin::ArrayIncludes,
        "indexOf" => Builtin::ArrayIndexOf,
        "join" => Builtin::ArrayJoin,
        "keys" => Builtin::ArrayKeys,
        "lastIndexOf" => Builtin::ArrayLastIndexOf,
        "map" => Builtin::ArrayMap,
        "pop" => Builtin::ArrayPop,
        "push" => Builtin::ArrayPush,
        "reduce" => Builtin::ArrayReduce,
        "reduceRight" => Builtin::ArrayReduceRight,
        "reverse" => Builtin::ArrayReverse,
        "shift" => Builtin::ArrayShift,
        "slice" => Builtin::ArraySlice,
        "some" => Builtin::ArraySome,
        "sort" => Builtin::ArraySort,
        "splice" => Builtin::ArraySplice,
        "toReversed" => Builtin::ArrayToReversed,
        "toSorted" => Builtin::ArrayToSorted,
        "toSpliced" => Builtin::ArrayToSpliced,
        "toString" => Builtin::ArrayToString,
        "unshift" => Builtin::ArrayUnshift,
        "values" => Builtin::ArrayValues,
        "with" => Builtin::ArrayWith,
        _ => return None,
    })
}

fn array(values: Vec<JsValue>) -> Result<JsValue, Error> {
    Ok(JsValue::Object(heap::new_array(values)?))
}

/// `this` as an array, refusing holes when the method would skip them.
fn this_array(cx: &Args<'_>, builtin: Builtin, holes_matter: bool) -> Result<ObjectRef, Error> {
    match &cx.this {
        JsValue::Object(object) if heap::is_array(&cx.this) => {
            if holes_matter && heap::is_holey(object) {
                return Err(unsupported(format!(
                    "`{}` on an array with holes is not supported yet",
                    builtin.name()
                )));
            }
            Ok(object.clone())
        }
        JsValue::Undefined | JsValue::Null => Err(type_error(format!(
            "Array.prototype.{} called on null or undefined",
            builtin.name()
        ))),
        _ => Err(unsupported(format!(
            "`Array.prototype.{}` on something other than an array is not supported yet",
            builtin.name()
        ))),
    }
}

/// Element `index` of `this`, read when the method reaches it.
fn element(cx: &mut Args<'_>, this: &JsValue, index: usize) -> Result<JsValue, Error> {
    cx.get(this, &index_key(index))
}

pub(super) fn call(builtin: Builtin, mut cx: Args<'_>) -> Result<JsValue, Error> {
    match builtin {
        Builtin::ArrayConstructor => return construct(&cx),
        Builtin::ArrayIsArray => return Ok(JsValue::Boolean(heap::is_array(&cx.arg(0)))),
        Builtin::ArrayOf => return array(std::mem::take(&mut cx.args)),
        Builtin::ArrayFrom => return from(&mut cx),
        _ => {}
    }
    // The methods that read `this` without calling back or changing it may
    // work on an `arguments` object: on its values, which nothing else can
    // see before they return.
    if let JsValue::Object(object) = &cx.this
        && heap::internal_kind(object) == Some(heap::Internal::Arguments)
        && matches!(
            builtin,
            Builtin::ArraySlice
                | Builtin::ArrayJoin
                | Builtin::ArrayIndexOf
                | Builtin::ArrayLastIndexOf
                | Builtin::ArrayIncludes
                | Builtin::ArrayAt
                | Builtin::ArrayToString
        )
    {
        cx.this = JsValue::Object(heap::new_array(heap::arguments_values(object)?)?);
    }
    let holes_matter = !matches!(
        builtin,
        Builtin::ArrayPush
            | Builtin::ArrayPop
            | Builtin::ArrayAt
            | Builtin::ArrayIncludes
            | Builtin::ArrayJoin
            | Builtin::ArrayToString
    );
    let object = this_array(&cx, builtin, holes_matter)?;
    if matches!(
        builtin,
        Builtin::ArrayPush
            | Builtin::ArrayPop
            | Builtin::ArrayShift
            | Builtin::ArrayUnshift
            | Builtin::ArraySplice
            | Builtin::ArrayReverse
            | Builtin::ArrayFill
            | Builtin::ArraySort
    ) {
        heap::refuse_frozen(&object)?;
    }
    let this = cx.this.clone();
    let length = heap::array_length(&object);
    Ok(match builtin {
        Builtin::ArrayPush => {
            let values = std::mem::take(&mut cx.args);
            JsValue::Number(heap::array_push(&object, values)? as f64)
        }
        Builtin::ArrayPop => heap::array_pop(&object),
        Builtin::ArrayShift => heap::array_shift(&object),
        Builtin::ArrayUnshift => {
            let values = std::mem::take(&mut cx.args);
            JsValue::Number(heap::array_unshift(&object, values)? as f64)
        }
        Builtin::ArrayAt => {
            let relative = to_integer(&cx.arg(0))?;
            let index = if relative < 0.0 {
                length as f64 + relative
            } else {
                relative
            };
            if index < 0.0 || index >= length as f64 {
                JsValue::Undefined
            } else {
                element(&mut cx, &this, index as usize)?
            }
        }
        Builtin::ArraySlice => {
            let start = relative_index(&cx.arg(0), length, 0)?;
            let end = relative_index(&cx.arg(1), length, length)?;
            let values = heap::array_values(&object);
            array(values.get(start..end.max(start)).unwrap_or(&[]).to_vec())?
        }
        Builtin::ArraySplice | Builtin::ArrayToSpliced => {
            let start = relative_index(&cx.arg(0), length, 0)?;
            let count = match cx.args.len() {
                0 => 0,
                1 => length - start,
                _ => to_integer(&cx.arg(1))?
                    .max(0.0)
                    .min((length - start) as f64) as usize,
            };
            let items: Vec<JsValue> = cx.args.iter().skip(2).cloned().collect();
            if builtin == Builtin::ArraySplice {
                array(heap::array_splice(&object, start, count, items)?)?
            } else {
                let mut values = heap::array_values(&object);
                values.splice(start..start + count, items);
                check_length(values.len())?;
                array(values)?
            }
        }
        Builtin::ArrayConcat => {
            let mut values = heap::array_values(&object);
            for item in &cx.args {
                match item {
                    JsValue::Object(inner) if heap::is_array(item) => {
                        if heap::is_holey(inner) {
                            return Err(unsupported(
                                "`concat` with an array with holes is not supported yet",
                            ));
                        }
                        values.extend(heap::array_values(inner));
                    }
                    other => values.push(other.clone()),
                }
                check_length(values.len())?;
            }
            array(values)?
        }
        Builtin::ArrayJoin => {
            let separator = match cx.arg(0) {
                JsValue::Undefined => Arc::from(","),
                separator => value::to_js_string(&separator)?,
            };
            JsValue::String(super::convert::join(cx.invoke, &object, &separator)?)
        }
        Builtin::ArrayToString => JsValue::String(super::convert::join(cx.invoke, &object, ",")?),
        Builtin::ArrayReverse => {
            let mut values = heap::array_values(&object);
            values.reverse();
            heap::array_replace(&object, values);
            this
        }
        Builtin::ArrayToReversed => {
            let mut values = heap::array_values(&object);
            values.reverse();
            array(values)?
        }
        Builtin::ArrayFill => {
            let start = relative_index(&cx.arg(1), length, 0)?;
            let end = relative_index(&cx.arg(2), length, length)?;
            let fill = cx.arg(0);
            let mut values = heap::array_values(&object);
            for slot in values.iter_mut().take(end).skip(start) {
                *slot = fill.clone();
            }
            heap::array_replace(&object, values);
            this
        }
        Builtin::ArrayWith => {
            let relative = to_integer(&cx.arg(0))?;
            let index = if relative < 0.0 {
                length as f64 + relative
            } else {
                relative
            };
            if index < 0.0 || index >= length as f64 {
                return Err(range_error(
                    "Invalid index : ".to_owned() + &crate::number_to_string(relative),
                ));
            }
            let mut values = heap::array_values(&object);
            values[index as usize] = cx.arg(1);
            array(values)?
        }
        Builtin::ArrayIndexOf | Builtin::ArrayLastIndexOf | Builtin::ArrayIncludes => {
            search(builtin, &cx, &object, length)?
        }
        Builtin::ArraySort | Builtin::ArrayToSorted => {
            let comparator = cx.arg(0);
            if !matches!(comparator, JsValue::Undefined | JsValue::Function(_)) {
                return Err(type_error(format!(
                    "The comparison function must be either a function or undefined: {}",
                    describe(&comparator)?
                )));
            }
            let values = heap::array_values(&object);
            let sorted = sort(&mut cx, values, &comparator)?;
            if builtin == Builtin::ArraySort {
                heap::array_replace(&object, sorted);
                this
            } else {
                array(sorted)?
            }
        }
        Builtin::ArrayFlat => {
            let depth = match cx.arg(0) {
                JsValue::Undefined => 1.0,
                depth => to_integer(&depth)?,
            };
            let mut out = Vec::new();
            flatten(&heap::array_values(&object), depth, 0, &mut out)?;
            array(out)?
        }
        _ => iterate(builtin, &mut cx, &this, &object, length)?,
    })
}

fn check_length(length: usize) -> Result<(), Error> {
    if length > MAX_ARRAY_LENGTH {
        Err(Error::new(ErrorKind::Limit, "an array grew too long"))
    } else {
        Ok(())
    }
}

/// A value as V8 shows it in the error of `sort`.
fn describe(value: &JsValue) -> Result<Arc<str>, Error> {
    match value {
        JsValue::String(text) => Ok(Arc::from(format!("\"{text}\""))),
        JsValue::Object(_) => Ok(Arc::from("#<Object>")),
        other => value::to_js_string(other),
    }
}

/// `Array(...)`: one number is a length, anything else the elements.
fn construct(cx: &Args<'_>) -> Result<JsValue, Error> {
    if let [JsValue::Number(length)] = cx.args.as_slice() {
        if *length < 0.0 || length.trunc() != *length || *length > 4_294_967_295.0 {
            return Err(range_error("Invalid array length"));
        }
        if *length > MAX_ARRAY_LENGTH as f64 {
            return Err(Error::new(ErrorKind::Limit, "an array grew too long"));
        }
        return Ok(JsValue::Object(heap::new_holey_array(*length as usize)?));
    }
    array(cx.args.clone())
}

/// `Array.from`: what an iterable gives (arrays, strings, maps, sets and
/// iterator objects, stepped one value at a time when a mapping function
/// runs in between), or the elements of an object with a `length`.
fn from(cx: &mut Args<'_>) -> Result<JsValue, Error> {
    let items = cx.arg(0);
    let map = cx.arg(1);
    let mapping = !matches!(map, JsValue::Undefined);
    if mapping {
        callback(&map)?;
    }
    let this_arg = cx.arg(2);
    if matches!(items, JsValue::Undefined | JsValue::Null) {
        return Err(type_error(format!(
            "{} is not iterable (cannot read property Symbol(Symbol.iterator))",
            value::type_name(&items)
        )));
    }
    if let Some(iterable) = super::iterator::classify(&items)? {
        // Without a mapping function no code runs between two steps.
        let iterable = match iterable {
            Iterable::Array(source) if !mapping => return array(heap::array_values(&source)),
            Iterable::String(text) if !mapping => {
                check_length(text.chars().count())?;
                return array(
                    text.chars()
                        .map(|ch| JsValue::String(Arc::from(ch.to_string())))
                        .collect(),
                );
            }
            other => other,
        };
        let iterator = super::iterator::open(iterable)?;
        if !mapping {
            return array(super::iterator::drain(cx.invoke, &iterator, None)?);
        }
        let mut mapped = Vec::new();
        while let Some(item) = super::iterator::step(cx.invoke, &iterator)? {
            let index = JsValue::Number(mapped.len() as f64);
            mapped.push(cx.call_with(&map, this_arg.clone(), [item, index])?);
            check_length(mapped.len())?;
        }
        return array(mapped);
    }
    let values: Vec<JsValue> = match &items {
        JsValue::Number(_) | JsValue::Boolean(_) => Vec::new(),
        object => {
            let length = cx.length_of(object)?;
            let mut values = Vec::with_capacity(length);
            for index in 0..length {
                values.push(element(cx, object, index)?);
            }
            values
        }
    };
    if !mapping {
        return array(values);
    }
    let mut mapped = Vec::with_capacity(values.len());
    for (index, value) in values.into_iter().enumerate() {
        mapped.push(cx.call_with(
            &map,
            this_arg.clone(),
            [value, JsValue::Number(index as f64)],
        )?);
    }
    array(mapped)
}

/// `indexOf`, `lastIndexOf` and `includes`.
fn search(
    builtin: Builtin,
    cx: &Args<'_>,
    object: &ObjectRef,
    length: usize,
) -> Result<JsValue, Error> {
    let target = cx.arg(0);
    let values = heap::array_values(object);
    if builtin == Builtin::ArrayLastIndexOf {
        if length == 0 {
            return Ok(JsValue::Number(-1.0));
        }
        let from = match cx.args.get(1) {
            None => length as f64 - 1.0,
            Some(from) => {
                let from = to_integer(from)?;
                if from < 0.0 {
                    length as f64 + from
                } else {
                    from.min(length as f64 - 1.0)
                }
            }
        };
        if from < 0.0 {
            return Ok(JsValue::Number(-1.0));
        }
        let found = (0..=from as usize)
            .rev()
            .find(|&index| value::strict_equals(&values[index], &target));
        return Ok(JsValue::Number(found.map_or(-1.0, |index| index as f64)));
    }
    let from = relative_index(&cx.arg(1), length, 0)?;
    let found = values.iter().enumerate().skip(from).find(|(_, value)| {
        if builtin == Builtin::ArrayIncludes {
            same_value_zero(value, &target)
        } else {
            value::strict_equals(value, &target)
        }
    });
    Ok(if builtin == Builtin::ArrayIncludes {
        JsValue::Boolean(found.is_some())
    } else {
        JsValue::Number(found.map_or(-1.0, |(index, _)| index as f64))
    })
}

fn same_value_zero(a: &JsValue, b: &JsValue) -> bool {
    match (a, b) {
        (JsValue::Number(a), JsValue::Number(b)) => a == b || (a.is_nan() && b.is_nan()),
        _ => value::strict_equals(a, b),
    }
}

/// The methods that call a function for each element.
fn iterate(
    builtin: Builtin,
    cx: &mut Args<'_>,
    this: &JsValue,
    object: &ObjectRef,
    length: usize,
) -> Result<JsValue, Error> {
    let function = cx.arg(0);
    callback(&function)?;
    if matches!(builtin, Builtin::ArrayReduce | Builtin::ArrayReduceRight) {
        return reduce(builtin, cx, this, object, length, &function);
    }
    let this_arg = cx.arg(1);
    let reverse = matches!(
        builtin,
        Builtin::ArrayFindLast | Builtin::ArrayFindLastIndex
    );
    let mut mapped = Vec::new();
    for step in 0..length {
        let index = if reverse { length - 1 - step } else { step };
        // The array may have shrunk: a missing element is skipped, except by
        // the `find` family, which reads it as `undefined`.
        let finds = matches!(
            builtin,
            Builtin::ArrayFind
                | Builtin::ArrayFindIndex
                | Builtin::ArrayFindLast
                | Builtin::ArrayFindLastIndex
        );
        let present = index < heap::array_length(object);
        if !present && !finds {
            // `map` would leave a hole in its result.
            if builtin == Builtin::ArrayMap {
                return Err(unsupported(
                    "an array that shrinks during `map` is not supported yet",
                ));
            }
            continue;
        }
        let value = element(cx, this, index)?;
        let args = [value.clone(), JsValue::Number(index as f64), this.clone()];
        let result = cx.call_with(&function, this_arg.clone(), args)?;
        let truthy = value::to_boolean(&result);
        match builtin {
            Builtin::ArrayForEach => {}
            Builtin::ArrayMap => mapped.push(result),
            Builtin::ArrayFilter => {
                if truthy {
                    mapped.push(value);
                }
            }
            Builtin::ArraySome => {
                if truthy {
                    return Ok(JsValue::Boolean(true));
                }
            }
            Builtin::ArrayEvery => {
                if !truthy {
                    return Ok(JsValue::Boolean(false));
                }
            }
            Builtin::ArrayFind | Builtin::ArrayFindLast => {
                if truthy {
                    return Ok(value);
                }
            }
            Builtin::ArrayFindIndex | Builtin::ArrayFindLastIndex => {
                if truthy {
                    return Ok(JsValue::Number(index as f64));
                }
            }
            Builtin::ArrayFlatMap => match &result {
                JsValue::Object(inner) if heap::is_array(&result) => {
                    if heap::is_holey(inner) {
                        return Err(unsupported(
                            "`flatMap` returning an array with holes is not supported yet",
                        ));
                    }
                    mapped.extend(heap::array_values(inner));
                    check_length(mapped.len())?;
                }
                _ => mapped.push(result),
            },
            _ => return Err(Error::new(ErrorKind::Internal, "not an array method")),
        }
    }
    Ok(match builtin {
        Builtin::ArrayForEach => JsValue::Undefined,
        Builtin::ArrayMap | Builtin::ArrayFilter | Builtin::ArrayFlatMap => array(mapped)?,
        Builtin::ArraySome => JsValue::Boolean(false),
        Builtin::ArrayEvery => JsValue::Boolean(true),
        Builtin::ArrayFind | Builtin::ArrayFindLast => JsValue::Undefined,
        _ => JsValue::Number(-1.0),
    })
}

fn reduce(
    builtin: Builtin,
    cx: &mut Args<'_>,
    this: &JsValue,
    object: &ObjectRef,
    length: usize,
    function: &JsValue,
) -> Result<JsValue, Error> {
    let reverse = builtin == Builtin::ArrayReduceRight;
    let mut steps = 0..length;
    let index_at = |step: usize| if reverse { length - 1 - step } else { step };
    let mut accumulator = if cx.args.len() >= 2 {
        cx.arg(1)
    } else {
        match steps.next() {
            Some(step) => element(cx, this, index_at(step))?,
            None => return Err(type_error("Reduce of empty array with no initial value")),
        }
    };
    for step in steps {
        let index = index_at(step);
        if index >= heap::array_length(object) {
            continue;
        }
        let value = element(cx, this, index)?;
        let args = [
            accumulator,
            value,
            JsValue::Number(index as f64),
            this.clone(),
        ];
        accumulator = cx.call_with(function, JsValue::Undefined, args)?;
    }
    Ok(accumulator)
}

fn flatten(
    values: &[JsValue],
    depth: f64,
    nesting: usize,
    out: &mut Vec<JsValue>,
) -> Result<(), Error> {
    if nesting > MAX_FLAT_DEPTH {
        return Err(Error::new(
            ErrorKind::Limit,
            "arrays are nested too deeply to flatten",
        ));
    }
    for value in values {
        match value {
            JsValue::Object(inner) if depth >= 1.0 && heap::is_array(value) => {
                if heap::is_holey(inner) {
                    return Err(unsupported(
                        "`flat` with an array with holes is not supported yet",
                    ));
                }
                flatten(&heap::array_values(inner), depth - 1.0, nesting + 1, out)?;
            }
            other => {
                out.push(other.clone());
                check_length(out.len())?;
            }
        }
    }
    Ok(())
}

/// Sorts with V8's algorithm: `undefined` goes last, the rest compares with
/// `comparator`, or as strings.
fn sort(
    cx: &mut Args<'_>,
    values: Vec<JsValue>,
    comparator: &JsValue,
) -> Result<Vec<JsValue>, Error> {
    let (mut defined, undefined): (Vec<JsValue>, Vec<JsValue>) = values
        .into_iter()
        .partition(|value| !matches!(value, JsValue::Undefined));
    // Each comparison counts, even without a comparison function.
    let n = defined.len();
    cx.charge(n.saturating_mul(n.max(2).ilog2() as usize))?;
    if matches!(comparator, JsValue::Undefined) {
        // Converting a value to a string calls no script code yet, so the
        // keys can be computed once.
        let mut keyed: Vec<JsValue> = Vec::with_capacity(defined.len());
        let mut keys = Vec::with_capacity(defined.len());
        for (index, value) in defined.drain(..).enumerate() {
            keys.push((value::to_js_string(&value)?, value));
            keyed.push(JsValue::Number(index as f64));
        }
        super::sort::sort(&mut keyed, &mut |a, b| {
            let (JsValue::Number(a), JsValue::Number(b)) = (a, b) else {
                return Ok(0.0);
            };
            let ordering = keys[*a as usize]
                .0
                .encode_utf16()
                .cmp(keys[*b as usize].0.encode_utf16());
            Ok(match ordering {
                Ordering::Less => -1.0,
                Ordering::Greater => 1.0,
                Ordering::Equal => 0.0,
            })
        })?;
        let mut taken: Vec<Option<JsValue>> =
            keys.into_iter().map(|(_, value)| Some(value)).collect();
        defined = keyed
            .iter()
            .filter_map(|index| match index {
                JsValue::Number(index) => taken[*index as usize].take(),
                _ => None,
            })
            .collect();
    } else {
        super::sort::sort(&mut defined, &mut |a, b| {
            let result = cx.call_with(comparator, JsValue::Undefined, [a.clone(), b.clone()])?;
            let number = value::to_number(&result)?;
            Ok(if number.is_nan() { 0.0 } else { number })
        })?;
    }
    defined.extend(undefined);
    Ok(defined)
}
