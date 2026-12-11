// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Objects, arrays and their memory.
//!
//! Memory is managed deterministically, without a tracing collector:
//!
//! - every object is reference counted: it is freed the moment its last
//!   reference disappears, and freeing a long chain of objects uses a work
//!   list, never recursion;
//! - a cycle pass, run after a number of allocations proportional to the
//!   live objects, finds the counted objects only reachable from each other
//!   and frees them.
//!
//! JavaScript has no destructors, so the strategy is not observable by
//! scripts. The rest of the crate sees only [`ObjectRef`] and the functions
//! of this module: no borrow of an object is ever held across an
//! evaluation, an allocation (the cycle pass borrows every object) or the
//! drop of a value.
//!
//! Property semantics follow ECMAScript for plain objects, arrays and
//! functions. Names that values inherit from their prototypes and that the
//! engine does not provide yet (`toString`, `push`, `__proto__`...) are
//! reported as unsupported rather than answered wrongly.
//!
//! Functions and the cells that hold captured variables are objects of this
//! heap too: a closure keeps its cells in its elements, and a cell its value,
//! so that the cycle pass sees every reference between them.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::ast::{FuncId, FunctionKind};
use crate::builtins::Builtin;
use crate::number::number_to_string;
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind};

/// Longest array, in elements.
pub(crate) const MAX_ARRAY_LENGTH: usize = 1 << 22;
/// Longest string, in UTF-8 bytes.
pub(crate) const MAX_STRING_LENGTH: usize = 1 << 26;
/// Deepest nesting of arrays converted to a string.
const MAX_NESTING: usize = 1_000;
/// Deepest nesting shown when rendering a result.
const MAX_RENDER_DEPTH: usize = 32;
/// Allocations between two cycle passes, at least.
const MIN_PASS_INTERVAL: usize = 4_096;

/// Properties every object inherits from `Object.prototype`.
const OBJECT_INHERITED: &[&str] = &[
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
    "__proto__",
    "constructor",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toLocaleString",
    "toString",
    "valueOf",
];

/// Properties arrays inherit from `Array.prototype`.
const ARRAY_INHERITED: &[&str] = &[
    "at",
    "concat",
    "constructor",
    "copyWithin",
    "entries",
    "every",
    "fill",
    "filter",
    "find",
    "findIndex",
    "findLast",
    "findLastIndex",
    "flat",
    "flatMap",
    "forEach",
    "includes",
    "indexOf",
    "join",
    "keys",
    "lastIndexOf",
    "map",
    "pop",
    "push",
    "reduce",
    "reduceRight",
    "reverse",
    "shift",
    "slice",
    "some",
    "sort",
    "splice",
    "toLocaleString",
    "toReversed",
    "toSorted",
    "toSpliced",
    "toString",
    "unshift",
    "values",
    "with",
];

/// Properties strings inherit from `String.prototype`.
const STRING_INHERITED: &[&str] = &[
    "anchor",
    "at",
    "big",
    "blink",
    "bold",
    "charAt",
    "charCodeAt",
    "codePointAt",
    "concat",
    "constructor",
    "endsWith",
    "fixed",
    "fontcolor",
    "fontsize",
    "includes",
    "indexOf",
    "isWellFormed",
    "italics",
    "lastIndexOf",
    "link",
    "localeCompare",
    "match",
    "matchAll",
    "normalize",
    "padEnd",
    "padStart",
    "repeat",
    "replace",
    "replaceAll",
    "search",
    "slice",
    "small",
    "split",
    "startsWith",
    "strike",
    "sub",
    "substr",
    "substring",
    "sup",
    "toLocaleLowerCase",
    "toLocaleUpperCase",
    "toLowerCase",
    "toString",
    "toUpperCase",
    "toWellFormed",
    "trim",
    "trimEnd",
    "trimLeft",
    "trimRight",
    "trimStart",
    "valueOf",
];

/// Properties numbers inherit from `Number.prototype`.
const NUMBER_INHERITED: &[&str] = &[
    "constructor",
    "toExponential",
    "toFixed",
    "toLocaleString",
    "toPrecision",
    "toString",
    "valueOf",
];

/// Properties booleans inherit from `Boolean.prototype`.
const BOOLEAN_INHERITED: &[&str] = &["constructor", "toString", "valueOf"];

/// Properties functions inherit from `Function.prototype`, or own outside
/// strict mode, that the engine does not provide yet.
const FUNCTION_INHERITED: &[&str] = &["arguments", "caller", "constructor"];

/// Returns whether a plain object inherits `name`; object literals may not
/// use these names as keys yet.
pub(crate) fn is_inherited_by_objects(name: &str) -> bool {
    OBJECT_INHERITED.contains(&name)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    Object,
    Array,
    /// Its elements are the cells it captured, or for a bound function its
    /// target, `this` and arguments; none of them are properties.
    Function,
    /// The cell of a captured variable: no element while the variable is in
    /// its temporal dead zone, its value otherwise. Never a JavaScript value.
    Cell,
}

/// What calling a function runs.
#[derive(Clone, Debug)]
pub(crate) enum Callable {
    /// A function of the script, with the specialisation that runs it when
    /// it is called as a value.
    Script {
        func: FuncId,
        spec: usize,
        meta: Arc<FunctionMeta>,
    },
    Builtin(Builtin),
    /// `target.bind(this, ...args)`, bound `depth` times over a function
    /// named `base`: its name is `bound ` repeated `depth` times then
    /// `base`, built only when read.
    Bound {
        depth: u32,
        base: Arc<str>,
        length: u32,
    },
}

/// What a function of the script reports about itself.
#[derive(Debug)]
pub(crate) struct FunctionMeta {
    pub(crate) name: Arc<str>,
    pub(crate) length: u32,
    pub(crate) source: Arc<str>,
    pub(crate) kind: FunctionKind,
}

struct JsObject {
    class: Class,
    callable: Option<Callable>,
    /// Named properties in insertion order. An array keeps its indexed
    /// elements apart.
    properties: Vec<(Arc<str>, JsValue)>,
    elements: Vec<JsValue>,
}

/// A reference to an object. Cloning it adds a reference; dropping the last
/// one frees the object.
#[derive(Clone)]
pub(crate) struct ObjectRef(Rc<RefCell<JsObject>>);

impl fmt::Debug for ObjectRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ObjectRef")
    }
}

impl ObjectRef {
    pub(crate) fn ptr_eq(&self, other: &ObjectRef) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    fn address(&self) -> usize {
        Rc::as_ptr(&self.0) as usize
    }

    fn class(&self) -> Class {
        self.0.borrow().class
    }

    fn callable(&self) -> Option<Callable> {
        self.0.borrow().callable.clone()
    }
}

/// Memory use of one run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryStats {
    /// Objects allocated during the run.
    pub allocated: u64,
    /// Most objects alive at the same time.
    pub peak: usize,
    /// Objects freed by the cycle pass, because they were only reachable
    /// from each other.
    pub collected: u64,
    /// Objects still alive once the run is over and its values dropped:
    /// anything but zero is a leak.
    pub live: usize,
}

/// Objects alive in the whole process, across threads, for leak checks.
static LIVE_OBJECTS: AtomicUsize = AtomicUsize::new(0);

/// Objects alive in the whole process. Every run frees its objects when it
/// ends, even when it fails, so this returns to zero once no script runs.
pub fn live_objects() -> usize {
    LIVE_OBJECTS.load(Ordering::Relaxed)
}

struct Heap {
    /// Every allocated object, to find cycles. Dead entries are pruned by the
    /// cycle pass.
    registry: RefCell<Vec<Weak<RefCell<JsObject>>>>,
    /// The built-in function objects of the run, one per built-in so that
    /// `f.call === g.call`.
    builtins: RefCell<Vec<(Builtin, ObjectRef)>>,
    live: Cell<usize>,
    peak: Cell<usize>,
    allocated: Cell<u64>,
    collected: Cell<u64>,
    since_pass: Cell<usize>,
    pass_interval: Cell<usize>,
    max_live: Cell<usize>,
}

thread_local! {
    static HEAP: Heap = const {
        Heap {
            registry: RefCell::new(Vec::new()),
            builtins: RefCell::new(Vec::new()),
            live: Cell::new(0),
            peak: Cell::new(0),
            allocated: Cell::new(0),
            collected: Cell::new(0),
            since_pass: Cell::new(0),
            pass_interval: Cell::new(MIN_PASS_INTERVAL),
            max_live: Cell::new(usize::MAX),
        }
    };
}

/// Starts counting a run, after freeing what a failed run may have left.
pub(crate) fn begin_run(max_live: usize) {
    drop_builtins();
    collect_cycles();
    HEAP.with(|heap| {
        heap.peak.set(heap.live.get());
        heap.allocated.set(0);
        heap.collected.set(0);
        heap.since_pass.set(0);
        heap.max_live.set(max_live);
    });
}

/// Ends a run whose values have all been dropped, and reports its memory.
pub(crate) fn end_run() -> MemoryStats {
    drop_builtins();
    collect_cycles();
    HEAP.with(|heap| MemoryStats {
        allocated: heap.allocated.get(),
        peak: heap.peak.get(),
        collected: heap.collected.get(),
        live: heap.live.get(),
    })
}

fn too_many_objects() -> Error {
    Error::new(ErrorKind::Limit, "the script allocated too many objects")
}

fn allocate(object: JsObject) -> Result<ObjectRef, Error> {
    let due = HEAP.with(|heap| heap.since_pass.get() >= heap.pass_interval.get());
    // Dead cycles count as alive until a pass frees them: run one before
    // refusing an allocation for want of room.
    let full = HEAP.with(|heap| heap.live.get() >= heap.max_live.get());
    if due || full {
        collect_cycles();
    }
    HEAP.with(|heap| {
        if heap.live.get() >= heap.max_live.get() {
            return Err(too_many_objects());
        }
        let rc = Rc::new(RefCell::new(object));
        heap.registry.borrow_mut().push(Rc::downgrade(&rc));
        let live = heap.live.get() + 1;
        heap.live.set(live);
        LIVE_OBJECTS.fetch_add(1, Ordering::Relaxed);
        heap.peak.set(heap.peak.get().max(live));
        heap.allocated.set(heap.allocated.get() + 1);
        heap.since_pass.set(heap.since_pass.get() + 1);
        Ok(ObjectRef(rc))
    })
}

/// A new plain object with these properties; a later duplicate key replaces
/// the value of the first and keeps its position, as in a literal.
pub(crate) fn new_object(entries: Vec<(Arc<str>, JsValue)>) -> Result<ObjectRef, Error> {
    let mut properties: Vec<(Arc<str>, JsValue)> = Vec::with_capacity(entries.len());
    let mut replaced = Vec::new();
    for (key, value) in entries {
        match properties.iter_mut().find(|(name, _)| *name == key) {
            Some(slot) => replaced.push(std::mem::replace(&mut slot.1, value)),
            None => properties.push((key, value)),
        }
    }
    drop(replaced);
    allocate(JsObject {
        class: Class::Object,
        callable: None,
        properties,
        elements: Vec::new(),
    })
}

pub(crate) fn new_array(elements: Vec<JsValue>) -> Result<ObjectRef, Error> {
    if elements.len() > MAX_ARRAY_LENGTH {
        return Err(array_too_long());
    }
    allocate(JsObject {
        class: Class::Array,
        callable: None,
        properties: Vec::new(),
        elements,
    })
}

fn array_too_long() -> Error {
    Error::new(ErrorKind::Limit, "an array grew too long")
}

fn drop_builtins() {
    let builtins = HEAP.with(|heap| std::mem::take(&mut *heap.builtins.borrow_mut()));
    drop(builtins);
}

/// A new function; `captures` are the cells of a closure, or the target,
/// `this` and arguments of a bound function.
pub(crate) fn new_function(callable: Callable, captures: Vec<JsValue>) -> Result<ObjectRef, Error> {
    allocate(JsObject {
        class: Class::Function,
        callable: Some(callable),
        properties: Vec::new(),
        elements: captures,
    })
}

/// The object of a built-in function, the same for the whole run.
pub(crate) fn builtin_function(builtin: Builtin) -> Result<JsValue, Error> {
    let existing = HEAP.with(|heap| {
        heap.builtins
            .borrow()
            .iter()
            .find(|(other, _)| *other == builtin)
            .map(|(_, object)| object.clone())
    });
    if let Some(object) = existing {
        return Ok(JsValue::Function(object));
    }
    let object = new_function(Callable::Builtin(builtin), Vec::new())?;
    HEAP.with(|heap| heap.builtins.borrow_mut().push((builtin, object.clone())));
    Ok(JsValue::Function(object))
}

/// What calling `function` runs.
pub(crate) fn callable(function: &ObjectRef) -> Result<Callable, Error> {
    function
        .callable()
        .ok_or_else(|| Error::new(ErrorKind::Internal, "called an object that is no function"))
}

/// The element `index` of a function: a captured cell.
pub(crate) fn capture(function: &ObjectRef, index: usize) -> Result<ObjectRef, Error> {
    match function.0.borrow().elements.get(index) {
        Some(JsValue::Object(cell)) => Ok(cell.clone()),
        _ => Err(Error::new(ErrorKind::Internal, "a capture is missing")),
    }
}

/// The target, `this` and arguments of a bound function.
pub(crate) fn bound_parts(function: &ObjectRef) -> Result<(JsValue, JsValue, Vec<JsValue>), Error> {
    let inner = function.0.borrow();
    match inner.elements.as_slice() {
        [target, this, args @ ..] => Ok((target.clone(), this.clone(), args.to_vec())),
        _ => Err(Error::new(
            ErrorKind::Internal,
            "a bound function lost its target",
        )),
    }
}

/// A new cell, in its temporal dead zone when `value` is `None`.
pub(crate) fn new_cell(value: Option<JsValue>) -> Result<ObjectRef, Error> {
    allocate(JsObject {
        class: Class::Cell,
        callable: None,
        properties: Vec::new(),
        elements: value.into_iter().collect(),
    })
}

fn uninitialized(name: &str) -> Error {
    Error::new(
        ErrorKind::Uncaught,
        format!("ReferenceError: Cannot access '{name}' before initialization"),
    )
}

/// Reads the variable `name` held by `cell`.
pub(crate) fn cell_get(cell: &ObjectRef, name: &str) -> Result<JsValue, Error> {
    cell.0
        .borrow()
        .elements
        .first()
        .cloned()
        .ok_or_else(|| uninitialized(name))
}

/// Assigns the variable `name` held by `cell`.
pub(crate) fn cell_set(cell: &ObjectRef, value: JsValue, name: &str) -> Result<(), Error> {
    let previous = {
        let mut inner = cell.0.borrow_mut();
        match inner.elements.first_mut() {
            Some(slot) => std::mem::replace(slot, value),
            None => return Err(uninitialized(name)),
        }
    };
    drop(previous);
    Ok(())
}

/// Runs the declaration of the variable held by `cell`.
pub(crate) fn cell_init(cell: &ObjectRef, value: JsValue) {
    let previous = {
        let mut inner = cell.0.borrow_mut();
        let previous = std::mem::take(&mut inner.elements);
        inner.elements.push(value);
        previous
    };
    drop(previous);
}

/// The source text of a function, which converting it to a string gives.
pub(crate) fn function_source(function: &ObjectRef) -> Arc<str> {
    match function.callable() {
        Some(Callable::Script { meta, .. }) => Arc::clone(&meta.source),
        Some(Callable::Builtin(builtin)) => {
            Arc::from(format!("function {}() {{ [native code] }}", builtin.name()))
        }
        _ => Arc::from("function () { [native code] }"),
    }
}

fn function_name(callable: Option<&Callable>) -> Arc<str> {
    match callable {
        Some(Callable::Script { meta, .. }) => Arc::clone(&meta.name),
        Some(Callable::Builtin(builtin)) => Arc::from(builtin.name()),
        Some(Callable::Bound { depth, base, .. }) => {
            let depth = usize::try_from(*depth).unwrap_or(usize::MAX);
            Arc::from(format!("{}{base}", "bound ".repeat(depth)))
        }
        None => Arc::from(""),
    }
}

/// What `bind` needs of its target: the `length` of the new function and
/// its name, as a number of `bound ` prefixes over a base name.
pub(crate) fn bind_signature(function: &ObjectRef, bound: usize) -> (u32, u32, Arc<str>) {
    let callable = function.callable();
    let (length, depth, base) = match &callable {
        Some(Callable::Script { meta, .. }) => (meta.length, 0, Arc::clone(&meta.name)),
        Some(Callable::Builtin(builtin)) => (builtin.length(), 0, Arc::from(builtin.name())),
        Some(Callable::Bound {
            depth,
            base,
            length,
        }) => (*length, *depth, Arc::clone(base)),
        None => (0, 0, Arc::from("")),
    };
    let length = length.saturating_sub(u32::try_from(bound).unwrap_or(u32::MAX));
    (length, depth.saturating_add(1), base)
}

fn function_length(function: &ObjectRef) -> u32 {
    match function.callable() {
        Some(Callable::Script { meta, .. }) => meta.length,
        Some(Callable::Builtin(builtin)) => builtin.length(),
        Some(Callable::Bound { length, .. }) => length,
        None => 0,
    }
}

impl Drop for JsObject {
    /// Frees the objects only this one referenced with a work list, so that
    /// dropping a chain of a million objects does not recurse a million
    /// times.
    fn drop(&mut self) {
        let _ = HEAP.try_with(|heap| heap.live.set(heap.live.get().saturating_sub(1)));
        LIVE_OBJECTS.fetch_sub(1, Ordering::Relaxed);
        let mut pending: Vec<Rc<RefCell<JsObject>>> = Vec::new();
        take_children(self, &mut pending);
        while let Some(rc) = pending.pop() {
            // The last reference: empty the object before it drops, so its
            // own `drop` has nothing left to free.
            if let Ok(cell) = Rc::try_unwrap(rc) {
                let mut object = cell.into_inner();
                take_children(&mut object, &mut pending);
            }
        }
    }
}

/// Moves the object references out of `object` into `pending`.
fn take_children(object: &mut JsObject, pending: &mut Vec<Rc<RefCell<JsObject>>>) {
    let values = object
        .properties
        .iter_mut()
        .map(|(_, value)| value)
        .chain(object.elements.iter_mut());
    for value in values {
        if value.as_object().is_some() {
            match std::mem::replace(value, JsValue::Undefined) {
                JsValue::Object(child) | JsValue::Function(child) => pending.push(child.0),
                _ => {}
            }
        }
    }
}

fn children(object: &JsObject) -> impl Iterator<Item = usize> + '_ {
    object
        .properties
        .iter()
        .map(|(_, value)| value)
        .chain(object.elements.iter())
        .filter_map(|value| value.as_object().map(ObjectRef::address))
}

/// Frees the objects that are only reachable from each other.
///
/// An object's reference count minus the references other counted objects
/// hold to it is the number of references from outside the heap: from the
/// interpreters' variables and temporaries. Objects with such references,
/// and everything they reach, are alive; the rest are cycles of garbage.
fn collect_cycles() {
    let entries: Vec<Rc<RefCell<JsObject>>> = HEAP.with(|heap| {
        let mut registry = heap.registry.borrow_mut();
        registry.retain(|weak| weak.strong_count() > 0);
        registry.iter().filter_map(Weak::upgrade).collect()
    });
    let index: HashMap<usize, usize> = entries
        .iter()
        .enumerate()
        .map(|(position, rc)| (Rc::as_ptr(rc) as usize, position))
        .collect();
    // `entries` holds one reference to each object itself.
    let mut external: Vec<usize> = entries
        .iter()
        .map(|rc| Rc::strong_count(rc).saturating_sub(1))
        .collect();
    for rc in &entries {
        for child in children(&rc.borrow()) {
            if let Some(&position) = index.get(&child) {
                external[position] = external[position].saturating_sub(1);
            }
        }
    }
    let mut alive = vec![false; entries.len()];
    let mut stack: Vec<usize> = (0..entries.len())
        .filter(|&position| external[position] > 0)
        .collect();
    for &position in &stack {
        alive[position] = true;
    }
    while let Some(position) = stack.pop() {
        for child in children(&entries[position].borrow()) {
            if let Some(&next) = index.get(&child)
                && !alive[next]
            {
                alive[next] = true;
                stack.push(next);
            }
        }
    }

    // Break the cycles: empty the garbage objects, then let `entries` drop
    // the last references to them.
    let mut contents: Vec<JsValue> = Vec::new();
    let mut garbage = 0u64;
    for (position, rc) in entries.iter().enumerate() {
        if !alive[position] {
            let mut object = rc.borrow_mut();
            let properties = std::mem::take(&mut object.properties);
            contents.extend(properties.into_iter().map(|(_, value)| value));
            contents.append(&mut object.elements);
            garbage += 1;
        }
    }
    drop(contents);
    let live = entries.len() - usize::try_from(garbage).unwrap_or(0);
    drop(entries);
    HEAP.with(|heap| {
        heap.collected.set(heap.collected.get() + garbage);
        heap.since_pass.set(0);
        heap.pass_interval.set(live.max(MIN_PASS_INTERVAL));
    });
}

/// A property key after `ToPropertyKey`: arrays keep canonical indices apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PropertyKey {
    Index(u32),
    Name(Arc<str>),
}

impl fmt::Display for PropertyKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Index(index) => write!(f, "{index}"),
            Self::Name(name) => f.write_str(name),
        }
    }
}

impl PropertyKey {
    /// A key from a name, recognising canonical array indices.
    pub(crate) fn from_name(name: Arc<str>) -> Self {
        match array_index(&name) {
            Some(index) => Self::Index(index),
            None => Self::Name(name),
        }
    }

    fn name(&self) -> Arc<str> {
        match self {
            Self::Index(index) => Arc::from(index.to_string()),
            Self::Name(name) => Arc::clone(name),
        }
    }
}

/// `"0"`, or digits without a leading zero, up to 2^32 - 2.
fn array_index(name: &str) -> Option<u32> {
    let bytes = name.as_bytes();
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    if bytes.len() > 1 && bytes[0] == b'0' {
        return None;
    }
    let index: u64 = name.parse().ok()?;
    if index <= u64::from(u32::MAX - 1) {
        u32::try_from(index).ok()
    } else {
        None
    }
}

/// `ToPropertyKey`.
pub(crate) fn property_key(value: &JsValue) -> Result<PropertyKey, Error> {
    Ok(match value {
        JsValue::Number(number) => {
            let index = *number;
            if index >= 0.0 && index < f64::from(u32::MAX) && index.fract() == 0.0 {
                // `-0` is the key "0".
                PropertyKey::Index(index as u32)
            } else {
                PropertyKey::Name(Arc::from(number_to_string(index)))
            }
        }
        JsValue::String(text) => PropertyKey::from_name(Arc::clone(text)),
        other => PropertyKey::from_name(value::to_js_string(other)?),
    })
}

fn type_error(message: String) -> Error {
    Error::new(ErrorKind::Uncaught, format!("TypeError: {message}"))
}

fn unsupported_inherited(key: &PropertyKey) -> Error {
    Error::new(
        ErrorKind::Unsupported,
        format!("the inherited property `{key}` is not supported yet"),
    )
}

fn inherited(lists: &[&[&str]], key: &PropertyKey) -> bool {
    match key {
        PropertyKey::Name(name) => lists.iter().any(|list| list.contains(&&**name)),
        PropertyKey::Index(_) => false,
    }
}

/// `receiver[key]`.
pub(crate) fn get(receiver: &JsValue, key: &PropertyKey) -> Result<JsValue, Error> {
    match receiver {
        JsValue::Undefined | JsValue::Null => Err(type_error(format!(
            "Cannot read properties of {} (reading '{key}')",
            value::type_name(receiver)
        ))),
        JsValue::String(text) => string_property(text, key),
        JsValue::Number(_) => {
            if inherited(&[NUMBER_INHERITED, OBJECT_INHERITED], key) {
                Err(unsupported_inherited(key))
            } else {
                Ok(JsValue::Undefined)
            }
        }
        JsValue::Boolean(_) => {
            if inherited(&[BOOLEAN_INHERITED, OBJECT_INHERITED], key) {
                Err(unsupported_inherited(key))
            } else {
                Ok(JsValue::Undefined)
            }
        }
        JsValue::Object(object) => object_property(object, key),
        JsValue::Function(function) => function_property(function, key),
    }
}

fn function_property(function: &ObjectRef, key: &PropertyKey) -> Result<JsValue, Error> {
    let name = key.name();
    let (callable, own) = {
        let inner = function.0.borrow();
        let own = inner
            .properties
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.clone());
        (inner.callable.clone(), own)
    };
    if let Some(value) = own {
        return Ok(value);
    }
    match &*name {
        "length" => Ok(JsValue::Number(f64::from(function_length(function)))),
        "name" => Ok(JsValue::String(function_name(callable.as_ref()))),
        // Only functions that can construct have a prototype object.
        "prototype" => match callable {
            Some(Callable::Script { meta, .. })
                if matches!(
                    meta.kind,
                    FunctionKind::Declaration | FunctionKind::Expression
                ) =>
            {
                Err(Error::new(
                    ErrorKind::Unsupported,
                    "the `prototype` of a function is not supported yet",
                ))
            }
            _ => Ok(JsValue::Undefined),
        },
        "call" => builtin_function(Builtin::Call),
        "apply" => builtin_function(Builtin::Apply),
        "bind" => builtin_function(Builtin::Bind),
        "toString" => builtin_function(Builtin::FunctionToString),
        _ if inherited(&[FUNCTION_INHERITED, OBJECT_INHERITED], key) => {
            Err(unsupported_inherited(key))
        }
        _ => Ok(JsValue::Undefined),
    }
}

fn string_property(text: &str, key: &PropertyKey) -> Result<JsValue, Error> {
    match key {
        PropertyKey::Name(name) if &**name == "length" => {
            Ok(JsValue::Number(text.encode_utf16().count() as f64))
        }
        PropertyKey::Index(index) => {
            let Some(unit) = text.encode_utf16().nth(*index as usize) else {
                return Ok(JsValue::Undefined);
            };
            match char::from_u32(u32::from(unit)) {
                Some(ch) => Ok(JsValue::String(Arc::from(ch.to_string()))),
                None => Err(Error::new(
                    ErrorKind::Unsupported,
                    "indexing half of a surrogate pair is not supported",
                )),
            }
        }
        _ if inherited(&[STRING_INHERITED, OBJECT_INHERITED], key) => {
            Err(unsupported_inherited(key))
        }
        PropertyKey::Name(_) => Ok(JsValue::Undefined),
    }
}

fn object_property(object: &ObjectRef, key: &PropertyKey) -> Result<JsValue, Error> {
    let found = {
        let inner = object.0.borrow();
        match (inner.class, key) {
            (Class::Array, PropertyKey::Index(index)) => Some(
                inner
                    .elements
                    .get(*index as usize)
                    .cloned()
                    .unwrap_or(JsValue::Undefined),
            ),
            (Class::Array, PropertyKey::Name(name)) if &**name == "length" => {
                Some(JsValue::Number(inner.elements.len() as f64))
            }
            _ => {
                let name = key.name();
                inner
                    .properties
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| value.clone())
            }
        }
    };
    if let Some(value) = found {
        return Ok(value);
    }
    let lists: &[&[&str]] = match object.class() {
        Class::Array => &[ARRAY_INHERITED, OBJECT_INHERITED],
        Class::Object | Class::Function | Class::Cell => &[OBJECT_INHERITED],
    };
    if inherited(lists, key) {
        Err(unsupported_inherited(key))
    } else {
        Ok(JsValue::Undefined)
    }
}

/// `receiver[key] = value`. Setting a property of a primitive is ignored
/// outside strict mode, and throws in strict mode.
pub(crate) fn set(
    receiver: &JsValue,
    key: &PropertyKey,
    value: JsValue,
    strict: bool,
) -> Result<(), Error> {
    match receiver {
        JsValue::Undefined | JsValue::Null => Err(type_error(format!(
            "Cannot set properties of {} (setting '{key}')",
            value::type_name(receiver)
        ))),
        JsValue::String(_) | JsValue::Number(_) | JsValue::Boolean(_) => {
            if strict {
                Err(type_error(format!(
                    "Cannot create property '{key}' on {} '{}'",
                    value::type_name(receiver),
                    value::to_js_string(receiver)?
                )))
            } else {
                Ok(())
            }
        }
        JsValue::Object(object) => set_object_property(object, key, value),
        JsValue::Function(function) => set_function_property(function, key, value, strict),
    }
}

fn set_function_property(
    function: &ObjectRef,
    key: &PropertyKey,
    value: JsValue,
    strict: bool,
) -> Result<(), Error> {
    let name = key.name();
    match &*name {
        // Read only: ignored outside strict mode.
        "length" | "name" => {
            if strict {
                Err(type_error(format!(
                    "Cannot assign to read only property '{name}' of function '{}'",
                    function_source(function)
                )))
            } else {
                Ok(())
            }
        }
        "prototype" | "call" | "apply" | "bind" | "toString" => Err(Error::new(
            ErrorKind::Unsupported,
            format!("assigning the property `{name}` of a function is not supported yet"),
        )),
        _ if inherited(&[FUNCTION_INHERITED, OBJECT_INHERITED], key) => Err(Error::new(
            ErrorKind::Unsupported,
            format!("assigning the inherited property `{key}` is not supported yet"),
        )),
        _ => {
            let previous = {
                let mut inner = function.0.borrow_mut();
                match inner.properties.iter_mut().find(|(key, _)| *key == name) {
                    Some(slot) => Some(std::mem::replace(&mut slot.1, value)),
                    None => {
                        inner.properties.push((name, value));
                        None
                    }
                }
            };
            drop(previous);
            Ok(())
        }
    }
}

fn set_object_property(object: &ObjectRef, key: &PropertyKey, value: JsValue) -> Result<(), Error> {
    let class = object.class();
    let lists: &[&[&str]] = match class {
        Class::Array => &[ARRAY_INHERITED, OBJECT_INHERITED],
        Class::Object | Class::Function | Class::Cell => &[OBJECT_INHERITED],
    };
    if inherited(lists, key) {
        return Err(Error::new(
            ErrorKind::Unsupported,
            format!("assigning the inherited property `{key}` is not supported yet"),
        ));
    }
    // The previous value is dropped once the borrow is released.
    let previous = {
        let mut inner = object.0.borrow_mut();
        match (class, key) {
            (Class::Array, PropertyKey::Name(name)) if &**name == "length" => {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "assigning the length of an array is not supported yet",
                ));
            }
            (Class::Array, PropertyKey::Index(index)) => {
                let index = *index as usize;
                if index < inner.elements.len() {
                    Some(std::mem::replace(&mut inner.elements[index], value))
                } else {
                    if index >= MAX_ARRAY_LENGTH {
                        return Err(array_too_long());
                    }
                    // Holes read as `undefined` and join as empty strings,
                    // like the holes JavaScript leaves.
                    inner.elements.resize(index, JsValue::Undefined);
                    inner.elements.push(value);
                    None
                }
            }
            _ => {
                let name = key.name();
                match inner.properties.iter_mut().find(|(key, _)| *key == name) {
                    Some(slot) => Some(std::mem::replace(&mut slot.1, value)),
                    None => {
                        inner.properties.push((name, value));
                        None
                    }
                }
            }
        }
    };
    drop(previous);
    Ok(())
}

/// The string a plain object or an array converts to: `[object Object]`, or
/// the elements joined with commas. A nested array already being joined
/// converts to an empty string, as in JavaScript engines.
pub(crate) fn object_to_string(object: &ObjectRef) -> Result<Arc<str>, Error> {
    let mut text = String::new();
    let mut active = Vec::new();
    append_object(object, &mut text, &mut active)?;
    Ok(Arc::from(text))
}

fn append_object(
    object: &ObjectRef,
    text: &mut String,
    active: &mut Vec<usize>,
) -> Result<(), Error> {
    if object.class() == Class::Object {
        text.push_str("[object Object]");
        return check_length(text);
    }
    if active.contains(&object.address()) {
        return Ok(());
    }
    if active.len() >= MAX_NESTING {
        return Err(Error::new(
            ErrorKind::Limit,
            "arrays are nested too deeply to convert to a string",
        ));
    }
    active.push(object.address());
    let elements: Vec<JsValue> = object.0.borrow().elements.clone();
    for (position, element) in elements.iter().enumerate() {
        if position > 0 {
            text.push(',');
        }
        match element {
            JsValue::Undefined | JsValue::Null => {}
            JsValue::Object(inner) => append_object(inner, text, active)?,
            other => text.push_str(&value::to_js_string(other)?),
        }
        check_length(text)?;
    }
    active.pop();
    Ok(())
}

fn check_length(text: &str) -> Result<(), Error> {
    if text.len() > MAX_STRING_LENGTH {
        Err(string_too_long())
    } else {
        Ok(())
    }
}

pub(crate) fn string_too_long() -> Error {
    Error::new(ErrorKind::Limit, "a string grew too long")
}

/// A readable rendering of a value that is an object, for results: objects
/// do not outlive the run that created them.
pub(crate) fn render(object: &ObjectRef) -> String {
    let mut text = String::new();
    let mut active = Vec::new();
    render_into(object, &mut text, &mut active);
    text
}

fn render_value(value: &JsValue, text: &mut String, active: &mut Vec<usize>) {
    match value {
        JsValue::Object(object) | JsValue::Function(object) => render_into(object, text, active),
        JsValue::String(string) => {
            let _ = write!(text, "{:?}", &**string);
        }
        other => text.push_str(&value::to_js_string(other).unwrap_or_else(|_| Arc::from("?"))),
    }
}

fn render_into(object: &ObjectRef, text: &mut String, active: &mut Vec<usize>) {
    if object.class() == Class::Function {
        let name = function_name(object.callable().as_ref());
        if name.is_empty() {
            text.push_str("[Function (anonymous)]");
        } else {
            let _ = write!(text, "[Function: {name}]");
        }
        return;
    }
    if active.contains(&object.address()) {
        text.push_str("[Circular]");
        return;
    }
    if active.len() >= MAX_RENDER_DEPTH || text.len() > 4_096 {
        text.push_str("...");
        return;
    }
    active.push(object.address());
    let (class, properties, elements) = {
        let inner = object.0.borrow();
        (
            inner.class,
            inner.properties.clone(),
            inner.elements.clone(),
        )
    };
    let (open, close) = match class {
        Class::Array => ('[', ']'),
        Class::Object | Class::Function | Class::Cell => ('{', '}'),
    };
    text.push(open);
    let mut first = true;
    for element in &elements {
        if !first {
            text.push_str(", ");
        }
        first = false;
        render_value(element, text, active);
    }
    for (name, value) in &properties {
        if !first {
            text.push_str(", ");
        }
        first = false;
        let plain = name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$')
            && !name.is_empty();
        if plain {
            text.push_str(name);
        } else {
            let _ = write!(text, "{:?}", &**name);
        }
        text.push_str(": ");
        render_value(value, text, active);
    }
    text.push(close);
    active.pop();
}
