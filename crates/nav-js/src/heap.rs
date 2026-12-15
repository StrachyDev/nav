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
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use crate::ast::{FuncId, FunctionKind};
use crate::builtins::{self, Builtin, Global, KeyIndex, Member};
use crate::number::number_to_string;
use crate::value::{self, JsValue, Symbol};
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

/// The methods of `Function.prototype` the engine provides.
const FUNCTION_METHODS: &[&str] = &["apply", "bind", "call", "toString"];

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
    /// `Math`, `JSON` or `console`: a plain object whose built-in members
    /// are found by name, so that only what a script adds is enumerable.
    Namespace(Global),
    /// An object made by an error constructor: a plain object, except for
    /// `Object.prototype.toString`.
    Error,
    /// An object of a built-in kind with internal state, such as a `Map`:
    /// a plain object for its properties, whose `elements` hold that state
    /// (so that reference counting and the cycle pass see the values in
    /// it), never shown as properties.
    Internal(Internal),
}

/// The built-in kinds of [`Class::Internal`] objects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Internal {
    Map,
    Set,
    Promise,
    RegExp,
    /// A date: its time value, a number, in its first element.
    Date,
    /// The wrapper of an object of the realm's host: its class and its
    /// identity, see `host.rs`.
    Host,
    /// The `arguments` object of a call.
    Arguments,
    /// An iterator object, walking what its kind says (see
    /// `builtins::iterator`).
    Iterator(IterSource),
}

/// What a built-in iterator object walks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IterSource {
    Array,
    String,
    Map,
    Set,
    /// The matches of `String.prototype.matchAll`.
    RegExpString,
}

impl Internal {
    /// The tag `Object.prototype.toString` shows.
    pub(crate) fn tag(self) -> &'static str {
        match self {
            Self::Map => "Map",
            Self::Set => "Set",
            Self::Promise => "Promise",
            Self::RegExp => "RegExp",
            Self::Date => "Date",
            Self::Host => "Object",
            Self::Arguments => "Arguments",
            Self::Iterator(IterSource::Array) => "Array Iterator",
            Self::Iterator(IterSource::String) => "String Iterator",
            Self::Iterator(IterSource::Map) => "Map Iterator",
            Self::Iterator(IterSource::Set) => "Set Iterator",
            Self::Iterator(IterSource::RegExpString) => "RegExp String Iterator",
        }
    }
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
    /// A member of a class of the realm's host, numbered by the realm.
    Host {
        member: u32,
        name: Arc<str>,
        length: u32,
    },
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
    pub(crate) is_async: bool,
}

struct JsObject {
    class: Class,
    callable: Option<Callable>,
    /// Named properties: integer keys first in ascending order, then the
    /// others in insertion order, the order JavaScript enumerates them in.
    /// An array keeps its indexed elements apart.
    properties: Vec<Property>,
    elements: Vec<JsValue>,
    /// Whether an array was ever extended past its end, leaving holes that
    /// read as `undefined` but that some methods skip.
    holey: bool,
    /// Whether it is a frozen array the host made, as Web IDL's frozen
    /// arrays: it reads as any array, and every change to it is refused,
    /// the engine having no frozen objects otherwise.
    frozen: bool,
    /// The prototype: `undefined` for the built-in prototype of the class
    /// (`Object.prototype`, `Array.prototype`...), `null`, or an object.
    proto: JsValue,
    /// The hash index over the keys of a `Map` or a `Set`, whose entries
    /// are in `elements`: it maps keys to places and holds no value, so
    /// that the cycle pass need not see it. `None` for other objects.
    index: Option<Box<KeyIndex>>,
}

/// The key a property is stored under: a name, or a symbol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    Name(Arc<str>),
    Symbol(Symbol),
}

impl Key {
    /// The name, unless the key is a symbol.
    pub(crate) fn as_name(&self) -> Option<&Arc<str>> {
        match self {
            Self::Name(name) => Some(name),
            Self::Symbol(_) => None,
        }
    }

    /// Whether the key is the name `text`.
    pub(crate) fn is(&self, text: &str) -> bool {
        matches!(self, Self::Name(name) if &**name == text)
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Name(name) => f.write_str(name),
            Self::Symbol(symbol) => f.write_str(&symbol.descriptive()),
        }
    }
}

impl From<Arc<str>> for Key {
    fn from(name: Arc<str>) -> Self {
        Self::Name(name)
    }
}

/// A named property.
#[derive(Clone)]
struct Property {
    key: Key,
    slot: Slot,
    enumerable: bool,
    /// For a data property, whether it can be assigned.
    writable: bool,
    configurable: bool,
}

/// What a property holds: a value, or the functions that read and write
/// it (`undefined` when missing).
#[derive(Clone)]
enum Slot {
    Data(JsValue),
    Accessor {
        get: JsValue,
        set: JsValue,
    },
    /// A data property whose value lives in a cell, which a variable of
    /// the script shares: a `var` or a function declared at the top level,
    /// as a property of the global object.
    Cell(JsValue),
}

impl Slot {
    fn values(&self) -> impl Iterator<Item = &JsValue> {
        let (first, second) = match self {
            Slot::Data(value) | Slot::Cell(value) => (Some(value), None),
            Slot::Accessor { get, set } => (Some(get), Some(set)),
        };
        first.into_iter().chain(second)
    }

    fn values_mut(&mut self) -> impl Iterator<Item = &mut JsValue> {
        let (first, second) = match self {
            Slot::Data(value) | Slot::Cell(value) => (Some(value), None),
            Slot::Accessor { get, set } => (Some(get), Some(set)),
        };
        first.into_iter().chain(second)
    }
}

impl Property {
    fn data(key: Key, value: JsValue) -> Self {
        Self {
            key,
            slot: Slot::Data(value),
            enumerable: true,
            writable: true,
            configurable: true,
        }
    }
}

/// Sets `property` in `properties`, keeping their enumeration order and the
/// place of an existing property of the same key; returns what it replaces.
fn put_property(properties: &mut Vec<Property>, property: Property) -> Option<Property> {
    if let Some(slot) = properties
        .iter_mut()
        .find(|other| other.key == property.key)
    {
        return Some(std::mem::replace(slot, property));
    }
    match property.key.as_name().and_then(|name| array_index(name)) {
        Some(index) => {
            let position = properties
                .iter()
                .position(|other| {
                    other
                        .key
                        .as_name()
                        .and_then(|name| array_index(name))
                        .is_none_or(|other| other > index)
                })
                .unwrap_or(properties.len());
            properties.insert(position, property);
        }
        None => properties.push(property),
    }
    None
}

/// Sets data property `name` in `properties`; returns what it replaces.
fn insert_property(
    properties: &mut Vec<Property>,
    name: impl Into<Key>,
    value: JsValue,
) -> Option<Property> {
    put_property(properties, Property::data(name.into(), value))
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
    /// The namespace objects of the run.
    namespaces: RefCell<Vec<(Global, ObjectRef)>>,
    /// The arrays `Array.prototype.join` is joining through the script's
    /// conversions, for cycles.
    joining: RefCell<Vec<usize>>,
    /// The value of the last `throw`, with its key, until a `catch` takes it.
    thrown: RefCell<Option<(u64, JsValue)>>,
    next_thrown: Cell<u64>,
    /// What `console.log` printed during the run, and its size in bytes.
    output: RefCell<Vec<String>>,
    output_bytes: Cell<usize>,
    /// The microtask queue and the rejections no handler took yet: roots of
    /// the run, dropped with the built-ins.
    microtasks: RefCell<builtins::Microtasks>,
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
            namespaces: RefCell::new(Vec::new()),
            thrown: RefCell::new(None),
            joining: RefCell::new(Vec::new()),
            next_thrown: Cell::new(0),
            output: RefCell::new(Vec::new()),
            output_bytes: Cell::new(0),
            microtasks: RefCell::new(builtins::Microtasks::new()),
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
    take_output();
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
    let mut properties: Vec<Property> = Vec::with_capacity(entries.len());
    let mut replaced = Vec::new();
    for (key, value) in entries {
        replaced.extend(insert_property(&mut properties, key, value));
    }
    drop(replaced);
    allocate(JsObject {
        class: Class::Object,
        callable: None,
        properties,
        elements: Vec::new(),
        holey: false,
        frozen: false,
        proto: JsValue::Undefined,
        index: None,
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
        holey: false,
        frozen: false,
        proto: JsValue::Undefined,
        index: None,
    })
}

/// A new frozen array holding `elements`, for the host: see
/// [`refuse_frozen`].
pub(crate) fn new_frozen_array(elements: Vec<JsValue>) -> Result<ObjectRef, Error> {
    let array = new_array(elements)?;
    array.0.borrow_mut().frozen = true;
    Ok(array)
}

/// Refuses to change `object` when it is a frozen array: V8 would throw,
/// or ignore the change outside strict mode, which the engine does not
/// tell apart for frozen objects.
pub(crate) fn refuse_frozen(object: &ObjectRef) -> Result<(), Error> {
    if object.0.borrow().frozen {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "changing a frozen array is not supported yet",
        ));
    }
    Ok(())
}

fn array_too_long() -> Error {
    Error::new(ErrorKind::Limit, "an array grew too long")
}

/// Throws `value`: it waits in the heap until a `catch` takes it, or until
/// [`settle`] describes it when nothing does.
pub(crate) fn throw(value: JsValue) -> Error {
    HEAP.with(|heap| {
        let key = heap.next_thrown.get() + 1;
        heap.next_thrown.set(key);
        let previous = heap.thrown.borrow_mut().replace((key, value));
        drop(previous);
        Error::thrown(key)
    })
}

/// Takes the value `error` carries, if the script threw it and it still
/// waits in the heap.
pub(crate) fn take_thrown(error: &Error) -> Option<JsValue> {
    let key = error.thrown_key()?;
    HEAP.with(|heap| {
        let mut slot = heap.thrown.borrow_mut();
        match slot.as_ref() {
            Some((stored, _)) if *stored == key => slot.take().map(|(_, value)| value),
            _ => None,
        }
    })
}

/// Puts back the value of `error`, taken while a `finally` ran.
pub(crate) fn put_back(error: &Error, value: Option<JsValue>) {
    if let (Some(key), Some(value)) = (error.thrown_key(), value) {
        HEAP.with(|heap| {
            let previous = heap.thrown.borrow_mut().replace((key, value));
            drop(previous);
        });
    }
}

/// The value a `catch` receives for `error`: the thrown value itself, or an
/// error object made from an error the engine raised.
pub(crate) fn caught(error: &Error) -> Result<JsValue, Error> {
    if let Some(value) = take_thrown(error) {
        return Ok(value);
    }
    let text = error.message();
    let (kind, message) = match text.split_once(": ") {
        Some((name, message)) => match builtins::error_kind(name) {
            Some(kind) => (kind, message),
            None => (builtins::ErrorType::Error, text),
        },
        None => (builtins::ErrorType::Error, text),
    };
    builtins::make_error(kind, message)
}

/// Gives an uncaught thrown value its message, before the run ends: the
/// text of an error object (`TypeError: message`), the string of others.
pub(crate) fn settle<T>(result: Result<T, Error>) -> Result<T, Error> {
    match result {
        Err(error) if error.thrown_key().is_some() => match take_thrown(&error) {
            Some(value) => Err(describe_thrown(&value)),
            None => Err(error),
        },
        other => other,
    }
}

fn describe_thrown(value: &JsValue) -> Error {
    let text = match value {
        JsValue::Object(object) => match builtins::error_summary(object) {
            Some(text) => text,
            None => value::to_js_string(value).map(|text| text.to_string()),
        },
        other => value::to_js_string(other).map(|text| text.to_string()),
    };
    match text {
        Ok(text) => Error::new(ErrorKind::Uncaught, text),
        Err(error) if error.kind() == ErrorKind::Uncaught => error,
        Err(_) => Error::new(
            ErrorKind::Unsupported,
            "showing an uncaught value that the script converts itself is not supported yet",
        ),
    }
}

fn drop_builtins() {
    // The pending thrown value is a root too.
    let thrown = HEAP.with(|heap| heap.thrown.borrow_mut().take());
    drop(thrown);
    let builtins = HEAP.with(|heap| std::mem::take(&mut *heap.builtins.borrow_mut()));
    drop(builtins);
    let namespaces = HEAP.with(|heap| std::mem::take(&mut *heap.namespaces.borrow_mut()));
    drop(namespaces);
    // The jobs a failed run left queued, and the rejections it left.
    let microtasks = HEAP.with(|heap| std::mem::take(&mut *heap.microtasks.borrow_mut()));
    drop(microtasks);
}

/// Runs `task` on the microtask queue of the run. It must not run script
/// code nor drop values: what it removes is returned and dropped after.
pub(crate) fn microtasks<T>(task: impl FnOnce(&mut builtins::Microtasks) -> T) -> T {
    HEAP.with(|heap| task(&mut heap.microtasks.borrow_mut()))
}

/// Most bytes `console.log` may print in one run.
const MAX_OUTPUT: usize = 1 << 26;

/// Records a line printed by the script.
pub(crate) fn print(line: String) -> Result<(), Error> {
    HEAP.with(|heap| {
        let bytes = heap.output_bytes.get() + line.len() + 1;
        if bytes > MAX_OUTPUT {
            return Err(Error::new(ErrorKind::Limit, "the script printed too much"));
        }
        heap.output_bytes.set(bytes);
        heap.output.borrow_mut().push(line);
        Ok(())
    })
}

/// The lines printed since the last call.
pub(crate) fn take_output() -> Vec<String> {
    HEAP.with(|heap| {
        heap.output_bytes.set(0);
        std::mem::take(&mut *heap.output.borrow_mut())
    })
}

/// The value of a global name, the same object for the whole run.
pub(crate) fn global(global: Global) -> Result<JsValue, Error> {
    if let Some(builtin) = global.function() {
        return builtin_function(builtin);
    }
    let existing = HEAP.with(|heap| {
        heap.namespaces
            .borrow()
            .iter()
            .find(|(other, _)| *other == global)
            .map(|(_, object)| object.clone())
    });
    if let Some(object) = existing {
        return Ok(JsValue::Object(object));
    }
    // `TypeError.prototype` and its siblings inherit from `Error.prototype`,
    // the prototypes of the iterators from `%IteratorPrototype%`.
    let proto = match builtins::ErrorType::of_prototype(global) {
        Some(kind) if kind != builtins::ErrorType::Error => self::global(Global::ErrorPrototype)?,
        _ if global.iterator_source().is_some() => self::global(Global::IteratorPrototype)?,
        _ => JsValue::Undefined,
    };
    let object = allocate(JsObject {
        class: Class::Namespace(global),
        callable: None,
        properties: Vec::new(),
        elements: Vec::new(),
        holey: false,
        frozen: false,
        proto,
        index: None,
    })?;
    HEAP.with(|heap| heap.namespaces.borrow_mut().push((global, object.clone())));
    Ok(JsValue::Object(object))
}

fn member_value(member: Member) -> Result<Found, Error> {
    Ok(Found::Value(match member {
        Member::Function(builtin) => builtin_function(builtin)?,
        Member::Number(number) => JsValue::Number(number),
        Member::String(text) => JsValue::string(text),
        Member::Getter(builtin) => return Ok(Found::Getter(builtin_function(builtin)?)),
        Member::Symbol(which) => JsValue::Symbol(builtins::symbol::well_known(which)),
    }))
}

/// The global a namespace object stands for.
pub(crate) fn namespace_of(object: &ObjectRef) -> Option<Global> {
    match object.class() {
        Class::Namespace(global) => Some(global),
        _ => None,
    }
}

/// An identity for an object, while it lives.
pub(crate) fn address(object: &ObjectRef) -> usize {
    object.address()
}

/// Whether `value` is an array.
pub(crate) fn is_array(value: &JsValue) -> bool {
    matches!(value, JsValue::Object(object) if object.class() == Class::Array)
}

/// Whether an array may have holes.
pub(crate) fn is_holey(object: &ObjectRef) -> bool {
    object.0.borrow().holey
}

pub(crate) fn array_length(object: &ObjectRef) -> usize {
    object.0.borrow().elements.len()
}

/// A copy of the elements of an array.
pub(crate) fn array_values(object: &ObjectRef) -> Vec<JsValue> {
    object.0.borrow().elements.clone()
}

/// Replaces the elements of an array; the old ones drop after the borrow.
pub(crate) fn array_replace(object: &ObjectRef, values: Vec<JsValue>) {
    let previous = std::mem::replace(&mut object.0.borrow_mut().elements, values);
    drop(previous);
}

pub(crate) fn array_push(object: &ObjectRef, values: Vec<JsValue>) -> Result<usize, Error> {
    refuse_frozen(object)?;
    let mut inner = object.0.borrow_mut();
    if inner.elements.len() + values.len() > MAX_ARRAY_LENGTH {
        return Err(array_too_long());
    }
    inner.elements.extend(values);
    Ok(inner.elements.len())
}

pub(crate) fn array_pop(object: &ObjectRef) -> JsValue {
    let value = object.0.borrow_mut().elements.pop();
    value.unwrap_or(JsValue::Undefined)
}

pub(crate) fn array_shift(object: &ObjectRef) -> JsValue {
    let mut inner = object.0.borrow_mut();
    if inner.elements.is_empty() {
        JsValue::Undefined
    } else {
        inner.elements.remove(0)
    }
}

pub(crate) fn array_unshift(object: &ObjectRef, values: Vec<JsValue>) -> Result<usize, Error> {
    refuse_frozen(object)?;
    let mut inner = object.0.borrow_mut();
    if inner.elements.len() + values.len() > MAX_ARRAY_LENGTH {
        return Err(array_too_long());
    }
    inner.elements.splice(0..0, values);
    Ok(inner.elements.len())
}

/// Removes `count` elements at `start`, inserts `items`, and returns what
/// was removed.
pub(crate) fn array_splice(
    object: &ObjectRef,
    start: usize,
    count: usize,
    items: Vec<JsValue>,
) -> Result<Vec<JsValue>, Error> {
    refuse_frozen(object)?;
    let mut inner = object.0.borrow_mut();
    if inner.elements.len() - count + items.len() > MAX_ARRAY_LENGTH {
        return Err(array_too_long());
    }
    Ok(inner.elements.splice(start..start + count, items).collect())
}

/// `new Array(length)`: `length` holes.
pub(crate) fn new_holey_array(length: usize) -> Result<ObjectRef, Error> {
    allocate(JsObject {
        class: Class::Array,
        callable: None,
        properties: Vec::new(),
        elements: vec![JsValue::Undefined; length],
        holey: length > 0,
        frozen: false,
        proto: JsValue::Undefined,
        index: None,
    })
}

fn holes_unsupported() -> Error {
    Error::new(
        ErrorKind::Unsupported,
        "the keys of an array with holes are not supported yet",
    )
}

/// The own enumerable string keys of an object, in enumeration order. The
/// holes of an array are not keys, and their places are not tracked: such
/// an array is refused.
pub(crate) fn own_keys(object: &ObjectRef) -> Result<Vec<Arc<str>>, Error> {
    let inner = object.0.borrow();
    let mut keys: Vec<Arc<str>> = Vec::new();
    if inner.class == Class::Array {
        if inner.holey {
            return Err(holes_unsupported());
        }
        keys.extend((0..inner.elements.len()).map(|index| Arc::from(index.to_string())));
    }
    keys.extend(
        inner
            .properties
            .iter()
            .filter(|property| property.enumerable)
            .filter_map(|property| property.key.as_name().cloned()),
    );
    Ok(keys)
}

/// Every own string key of a plain object or an array, enumerable or not.
pub(crate) fn own_property_names(object: &ObjectRef) -> Result<Vec<Arc<str>>, Error> {
    let inner = object.0.borrow();
    let mut names: Vec<Arc<str>> = Vec::new();
    match inner.class {
        Class::Array => {
            if inner.holey {
                return Err(holes_unsupported());
            }
            names.extend((0..inner.elements.len()).map(|index| Arc::from(index.to_string())));
            names.push(Arc::from("length"));
        }
        Class::Object | Class::Error | Class::Internal(_) => {}
        // The prototypes whose members the engine knows all of.
        Class::Namespace(global) if builtins::namespace_own_names(global).is_some() => {
            names.extend(
                builtins::namespace_own_names(global)
                    .unwrap_or_default()
                    .iter()
                    .map(|name| Arc::from(*name)),
            );
        }
        _ => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "the own names of a built-in object are not supported yet",
            ));
        }
    }
    names.extend(
        inner
            .properties
            .iter()
            .filter_map(|property| property.key.as_name().cloned()),
    );
    Ok(names)
}

/// The own names of a class: `length` and `name`, then what is stored,
/// `prototype` first. `None` for other functions, whose own names depend
/// on details the engine does not keep (`arguments` and `caller`).
pub(crate) fn class_own_names(function: &ObjectRef) -> Option<Vec<Arc<str>>> {
    let inner = function.0.borrow();
    match &inner.callable {
        Some(Callable::Script { meta, .. }) if meta.kind.is_class() => {}
        // A function of the host: its interface objects keep their
        // properties in the list.
        Some(Callable::Host { .. }) => {}
        _ => return None,
    }
    let stored = inner
        .properties
        .iter()
        .filter_map(|property| property.key.as_name().cloned());
    let mut names: Vec<Arc<str>> = vec![Arc::from("length"), Arc::from("name")];
    for name in stored {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    Some(names)
}

/// The keys `for...in` visits: the enumerable string keys of `value` and
/// of its prototypes, each once; an own property hides those of the
/// prototypes even when it is not enumerable.
pub(crate) fn for_in_keys(value: &JsValue) -> Result<Vec<Arc<str>>, Error> {
    let mut current = match value {
        JsValue::Undefined
        | JsValue::Null
        | JsValue::Number(_)
        | JsValue::Boolean(_)
        | JsValue::Symbol(_) => {
            return Ok(Vec::new());
        }
        JsValue::String(_) | JsValue::IllFormed(_) => {
            return Ok((0..value.string_length())
                .map(|index| Arc::from(index.to_string()))
                .collect());
        }
        JsValue::Object(_) | JsValue::Function(_) => value.clone(),
    };
    let mut keys = Vec::new();
    let mut seen: std::collections::HashSet<Arc<str>> = std::collections::HashSet::new();
    for _ in 0..MAX_PROTO_CHAIN {
        let object = match &current {
            JsValue::Object(object) | JsValue::Function(object) => object.clone(),
            _ => return Ok(keys),
        };
        {
            let inner = object.0.borrow();
            if inner.class == Class::Array {
                if inner.holey {
                    return Err(holes_unsupported());
                }
                for index in 0..inner.elements.len() {
                    let key: Arc<str> = Arc::from(index.to_string());
                    if seen.insert(Arc::clone(&key)) {
                        keys.push(key);
                    }
                }
            }
            if inner.class == Class::Function {
                for name in ["length", "name", "prototype"] {
                    seen.insert(Arc::from(name));
                }
            }
            for property in &inner.properties {
                let Some(name) = property.key.as_name() else {
                    continue;
                };
                if seen.insert(Arc::clone(name)) && property.enumerable {
                    keys.push(Arc::clone(name));
                }
            }
        }
        current = prototype_of(&current)?;
    }
    Err(chain_too_long())
}

/// Whether an object has an own property `key`.
pub(crate) fn has_own(object: &ObjectRef, key: &PropertyKey) -> Result<bool, Error> {
    let name = key.name();
    let inner = object.0.borrow();
    if inner.properties.iter().any(|property| property.key == name) {
        return Ok(true);
    }
    if inner.class == Class::Array && inner.holey && matches!(key, PropertyKey::Index(_)) {
        return Err(holes_unsupported());
    }
    Ok(match inner.class {
        Class::Array => match key {
            PropertyKey::Index(index) => (*index as usize) < inner.elements.len(),
            PropertyKey::Name(name) => &**name == "length",
            PropertyKey::Symbol(_) => false,
        },
        Class::Function | Class::Namespace(_) if matches!(name, Key::Symbol(_)) => match &name {
            Key::Symbol(symbol) => {
                builtin_symbol_own(inner.class, inner.callable.as_ref(), symbol)?.is_some()
            }
            Key::Name(_) => false,
        },
        Class::Function => match name.as_name().map_or("", |name| &**name) {
            "length" | "name" => true,
            "prototype" => {
                matches!(
                    &inner.callable,
                    Some(Callable::Script { meta, .. })
                        if matches!(meta.kind, FunctionKind::Declaration | FunctionKind::Expression)
                            && !meta.is_async
                ) || matches!(
                    &inner.callable,
                    Some(Callable::Builtin(builtin))
                        if is_constructor(*builtin) || *builtin == Builtin::SymbolConstructor
                )
            }
            name => matches!(
                &inner.callable,
                Some(Callable::Builtin(builtin)) if builtins::static_member(*builtin, name).is_some()
            ),
        },
        Class::Namespace(global) => {
            let name = name.as_name().map_or("", |name| &**name);
            if builtins::namespace_member(global, name).is_some() {
                true
            } else if builtins::unprovided_member(None, Some(global), name) {
                return Err(unprovided(name));
            } else {
                false
            }
        }
        Class::Object | Class::Error | Class::Internal(_) | Class::Cell => match &name {
            Key::Symbol(symbol) if crate::host::is_prototype(object) => {
                refuse_well_known(symbol)?;
                false
            }
            Key::Symbol(symbol) => {
                builtin_symbol_own(inner.class, inner.callable.as_ref(), symbol)?.is_some()
            }
            Key::Name(_) => false,
        },
    })
}

/// `key in object`: own or inherited, built-in methods included.
pub(crate) fn has_in(key: &JsValue, object: &JsValue) -> Result<bool, Error> {
    let Some(target) = object.as_object() else {
        let shown = |value: &JsValue| match value {
            JsValue::Symbol(symbol) => Ok(Arc::from(symbol.descriptive())),
            other => value::to_js_string(other),
        };
        return Err(type_error(format!(
            "Cannot use 'in' operator to search for '{}' in {}",
            shown(key)?,
            shown(object)?
        )));
    };
    let key = property_key(key)?;
    let mut target = target.clone();
    for _ in 0..MAX_PROTO_CHAIN {
        if has_own(&target, &key)? {
            return Ok(true);
        }
        let proto = target.0.borrow().proto.clone();
        match proto {
            JsValue::Object(next) | JsValue::Function(next) => target = next,
            JsValue::Null => return Ok(false),
            _ => break,
        }
    }
    if matches!(&key, PropertyKey::Name(name) if &**name == "__proto__") {
        return Ok(true);
    }
    if let PropertyKey::Symbol(symbol) = &key {
        return Ok(builtin_symbol_inherited(target.class(), symbol)?.is_some());
    }
    let lists: &[&[&str]] = match target.class() {
        Class::Array => &[ARRAY_INHERITED, OBJECT_INHERITED],
        Class::Function => &[FUNCTION_INHERITED, FUNCTION_METHODS, OBJECT_INHERITED],
        Class::Namespace(Global::ArrayPrototype) => &[ARRAY_INHERITED, OBJECT_INHERITED],
        Class::Namespace(Global::StringPrototype) => &[STRING_INHERITED, OBJECT_INHERITED],
        Class::Namespace(Global::NumberPrototype) => &[NUMBER_INHERITED, OBJECT_INHERITED],
        Class::Namespace(Global::BooleanPrototype) => &[BOOLEAN_INHERITED, OBJECT_INHERITED],
        Class::Namespace(Global::FunctionPrototype) => {
            &[FUNCTION_INHERITED, FUNCTION_METHODS, OBJECT_INHERITED]
        }
        Class::Object | Class::Error | Class::Internal(_) | Class::Cell | Class::Namespace(_) => {
            &[OBJECT_INHERITED]
        }
    };
    Ok(inherited(lists, &key))
}

/// `delete receiver[key]`: whether the property is gone; outside strict
/// mode, `false` for one that cannot be deleted.
pub(crate) fn delete_property(
    receiver: &JsValue,
    key: &PropertyKey,
    strict: bool,
) -> Result<bool, Error> {
    let refuse = |what: &str| {
        if strict {
            Err(type_error(format!(
                "Cannot delete property '{key}' of {what}"
            )))
        } else {
            Ok(false)
        }
    };
    match receiver {
        JsValue::Undefined | JsValue::Null => Err(type_error(
            "Cannot convert undefined or null to object".to_owned(),
        )),
        JsValue::String(_) | JsValue::IllFormed(_) => {
            let fixed = match key {
                PropertyKey::Name(name) => &**name == "length",
                PropertyKey::Index(index) => (*index as usize) < receiver.string_length(),
                PropertyKey::Symbol(_) => false,
            };
            if fixed {
                refuse("[object String]")
            } else {
                Ok(true)
            }
        }
        JsValue::Number(_) | JsValue::Boolean(_) | JsValue::Symbol(_) => Ok(true),
        JsValue::Object(object) | JsValue::Function(object) => {
            refuse_frozen(object)?;
            let class = object.class();
            let name = key.name();
            let fixed = object
                .0
                .borrow()
                .properties
                .iter()
                .any(|property| property.key == name && !property.configurable);
            if fixed {
                return refuse(&match class {
                    Class::Object | Class::Error => "#<Object>".to_owned(),
                    Class::Internal(_) => internal_text(object),
                    _ => describe_target(object),
                });
            }
            if let Key::Symbol(symbol) = &name {
                // The tag of a prototype of the host, which
                // `Object.prototype.toString` reads.
                if crate::host::is_prototype(object) && builtins::symbol::is_well_known(symbol) {
                    return Err(builtins::symbol::unprovided(symbol));
                }
                let callable = object.0.borrow().callable.clone();
                if builtin_symbol_own(class, callable.as_ref(), symbol)?.is_some() {
                    return Err(Error::new(
                        ErrorKind::Unsupported,
                        format!("deleting the built-in `[{}]` is not supported", {
                            symbol.description().map_or("", |text| &**text)
                        }),
                    ));
                }
            }
            let text = name.as_name().map_or("", |name| &**name);
            match class {
                Class::Array if text == "length" => return refuse("[object Array]"),
                Class::Function if matches!(text, "length" | "name" | "prototype") => {
                    return Err(Error::new(
                        ErrorKind::Unsupported,
                        format!("deleting the `{name}` of a function is not supported"),
                    ));
                }
                // The constants of `Math` cannot be deleted.
                Class::Namespace(global)
                    if !strict
                        && matches!(
                            builtins::namespace_member(global, text),
                            Some(Member::Number(_))
                        ) =>
                {
                    return Ok(false);
                }
                Class::Namespace(global) if builtins::namespace_member(global, text).is_some() => {
                    return Err(Error::new(
                        ErrorKind::Unsupported,
                        format!(
                            "deleting a built-in member of `{}` is not supported",
                            global.name()
                        ),
                    ));
                }
                _ => {}
            }
            delete(object, key)?;
            Ok(true)
        }
    }
}

/// A new error object inheriting from `proto`.
pub(crate) fn new_error_object(proto: &ObjectRef) -> Result<ObjectRef, Error> {
    allocate(JsObject {
        class: Class::Error,
        callable: None,
        properties: Vec::new(),
        elements: Vec::new(),
        holey: false,
        frozen: false,
        proto: JsValue::Object(proto.clone()),
        index: None,
    })
}

/// The `stack` of an error object, made from its `name` and `message` when
/// first read, as V8 does; the engine knows no frames but the script's.
pub(crate) fn error_stack(object: &ObjectRef) -> Result<JsValue, Error> {
    if object.class() != Class::Error {
        return Ok(JsValue::Undefined);
    }
    if let Some(stack) = object.0.borrow().elements.first() {
        return Ok(stack.clone());
    }
    let first_line = error_to_string(object)?;
    let stack = JsValue::String(Arc::from(format!("{first_line}\n    at <anonymous>")));
    object.0.borrow_mut().elements.push(stack.clone());
    Ok(stack)
}

/// Assigning the `stack` of an error object.
pub(crate) fn set_error_stack(object: &ObjectRef, value: JsValue) {
    if object.class() != Class::Error {
        return;
    }
    let mut inner = object.0.borrow_mut();
    inner.elements.clear();
    inner.elements.push(value);
}

/// A new object of a built-in kind with internal state, inheriting from
/// `proto`; its `elements` start empty.
pub(crate) fn new_internal_object(kind: Internal, proto: &ObjectRef) -> Result<ObjectRef, Error> {
    allocate(JsObject {
        class: Class::Internal(kind),
        callable: None,
        properties: Vec::new(),
        elements: Vec::new(),
        holey: false,
        frozen: false,
        proto: JsValue::Object(proto.clone()),
        index: None,
    })
}

/// The built-in kind of `object`, if it has one.
pub(crate) fn internal_kind(object: &ObjectRef) -> Option<Internal> {
    match object.class() {
        Class::Internal(kind) => Some(kind),
        _ => None,
    }
}

/// Element `index` of the internal state an object keeps in its elements,
/// `undefined` past the end.
pub(crate) fn internal_slot(object: &ObjectRef, index: usize) -> JsValue {
    object
        .0
        .borrow()
        .elements
        .get(index)
        .cloned()
        .unwrap_or(JsValue::Undefined)
}

/// Replaces element `index` of the internal state of an object, extending
/// it with `undefined` when it is shorter; the old value drops after the
/// borrow.
pub(crate) fn set_internal_slot(object: &ObjectRef, index: usize, value: JsValue) {
    let previous = {
        let mut inner = object.0.borrow_mut();
        if inner.elements.len() <= index {
            inner.elements.resize(index + 1, JsValue::Undefined);
        }
        std::mem::replace(&mut inner.elements[index], value)
    };
    drop(previous);
}

/// Runs `f` on the entries of a `Map` or a `Set` and on their key index,
/// made on first use; `None` for any other object. `f` must not allocate,
/// run script code or drop a value: it hands back what it displaces, to
/// drop once the borrow is over.
pub(crate) fn with_keyed<R>(
    object: &ObjectRef,
    f: impl FnOnce(&mut Vec<JsValue>, &mut KeyIndex) -> R,
) -> Option<R> {
    let mut inner = object.0.borrow_mut();
    if !matches!(inner.class, Class::Internal(Internal::Map | Internal::Set)) {
        return None;
    }
    let JsObject {
        elements, index, ..
    } = &mut *inner;
    Some(f(elements, index.get_or_insert_with(Box::default)))
}

/// A copy of the internal state of an object of a built-in kind.
pub(crate) fn internal_slots(object: &ObjectRef) -> Vec<JsValue> {
    object.0.borrow().elements.clone()
}

/// Replaces the internal state of an object of a built-in kind; the old
/// values drop after the borrow.
pub(crate) fn set_internal_slots(object: &ObjectRef, values: Vec<JsValue>) {
    let previous = std::mem::replace(&mut object.0.borrow_mut().elements, values);
    drop(previous);
}

/// Whether `object` was made by an error constructor.
pub(crate) fn is_error(object: &ObjectRef) -> bool {
    object.class() == Class::Error
}

/// The name of the constructor `util.inspect` shows for `object`: the
/// first function on its chain, from the object itself, whose `prototype`
/// the object inherits from; `None` when the chain ends at `null` first.
pub(crate) fn constructor_name(object: &ObjectRef) -> Result<Option<Arc<str>>, Error> {
    let value = JsValue::Object(object.clone());
    let mut current = value.clone();
    for _ in 0..MAX_PROTO_CHAIN {
        let (JsValue::Object(holder) | JsValue::Function(holder)) = &current else {
            return Ok(None);
        };
        let stored = holder
            .0
            .borrow()
            .properties
            .iter()
            .find(|property| property.key.is("constructor"))
            .map(|property| property.slot.clone());
        let candidate = match (stored, holder.class()) {
            (Some(Slot::Data(function @ JsValue::Function(_))), _) => Some(function),
            (Some(_), _) => None,
            (None, Class::Namespace(global)) => match global.constructor() {
                Some(builtin) => Some(builtin_function(builtin)?),
                None => None,
            },
            (None, _) => None,
        };
        if let Some(JsValue::Function(function)) = &candidate {
            let name = function_name(function.callable().as_ref());
            if !name.is_empty() && instance_of(&value, &JsValue::Function(function.clone()))? {
                return Ok(Some(name));
            }
        }
        current = prototype_of(&current)?;
    }
    Err(chain_too_long())
}

/// The object `new` gives a constructor of the script as `this`: one that
/// inherits from the `prototype` of `new.target`, the function `new` was
/// called on.
pub(crate) fn new_instance(new_target: &JsValue) -> Result<JsValue, Error> {
    let prototype = get(new_target, &PropertyKey::Name(Arc::from("prototype")))?;
    Ok(JsValue::Object(match prototype {
        prototype @ JsValue::Object(_) => new_object_with_proto(&prototype)?,
        JsValue::Function(_) => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "a function as the prototype of an object is not supported yet",
            ));
        }
        _ => new_object(Vec::new())?,
    }))
}

/// The `prototype` of `new.target` when it is an object, for a built-in
/// constructor that `new.target` extends; `None` keeps its own.
pub(crate) fn prototype_from(new_target: &JsValue) -> Result<Option<ObjectRef>, Error> {
    match get(new_target, &PropertyKey::Name(Arc::from("prototype")))? {
        JsValue::Object(prototype) => Ok(Some(prototype)),
        _ => Ok(None),
    }
}

/// Whether `new` may call `value`.
pub(crate) fn is_constructor_value(value: &JsValue) -> Result<bool, Error> {
    let JsValue::Function(function) = value else {
        return Ok(false);
    };
    let mut function = function.clone();
    for _ in 0..MAX_PROTO_CHAIN {
        match function.callable() {
            Some(Callable::Script { meta, .. }) => {
                return Ok(meta.kind.is_constructor() && !meta.is_async);
            }
            Some(Callable::Builtin(builtin)) => return Ok(is_constructor(builtin)),
            Some(Callable::Host { member, .. }) => return Ok(crate::host::is_constructor(member)),
            Some(Callable::Bound { .. }) => match bound_parts(&function)?.0 {
                JsValue::Function(target) => function = target,
                _ => return Ok(false),
            },
            None => return Ok(false),
        }
    }
    Err(chain_too_long())
}

/// A value as V8 shows it in an error message about it, without running
/// any of the script's code (`NoSideEffectsToString`): an object by the
/// `constructor` it has as data, `#<Map>`, or by its tag, `[object Array]`.
pub(crate) fn shown(value: &JsValue) -> String {
    match value {
        JsValue::Object(object) => match builtins::receiver_text(value) {
            Ok(text) => text,
            // A name with a lone surrogate: shown by its mark.
            Err(error) if error == value::ill_formed_unsupported() => crate::UNPRINTABLE.to_owned(),
            Err(_) => {
                let name = constructor_name(object).ok().flatten();
                format!("#<{}>", name.as_deref().unwrap_or("Object"))
            }
        },
        JsValue::Function(function) => function_source(function).to_string(),
        // Its mark makes an exception that shows it a refusal.
        JsValue::IllFormed(_) => crate::UNPRINTABLE.to_owned(),
        other => {
            value::to_js_string(other).map_or_else(|_| "?".to_owned(), |text| text.to_string())
        }
    }
}

/// What `class ... extends parent` inherits: the prototype of its
/// prototype (`null` for `extends null`), and the class's own parent.
pub(crate) fn class_parents(parent: &JsValue) -> Result<(JsValue, Option<JsValue>), Error> {
    if matches!(parent, JsValue::Null) {
        return Ok((JsValue::Null, None));
    }
    if !is_constructor_value(parent)? {
        return Err(type_error(format!(
            "Class extends value {} is not a constructor or null",
            shown(parent)
        )));
    }
    match get(parent, &PropertyKey::Name(Arc::from("prototype")))? {
        prototype @ (JsValue::Object(_) | JsValue::Null) => Ok((prototype, Some(parent.clone()))),
        JsValue::Function(_) => Err(Error::new(
            ErrorKind::Unsupported,
            "a function as the prototype of an object is not supported yet",
        )),
        other => Err(type_error(format!(
            "Class extends value does not have valid prototype property {}",
            shown(&other)
        ))),
    }
}

/// Makes `constructor` a class: its `prototype` is a new object inheriting
/// from `proto_parent` (`undefined` for `Object.prototype`), whose
/// `constructor` is the class, and the class inherits from `parent`.
pub(crate) fn make_class(
    constructor: &JsValue,
    proto_parent: &JsValue,
    parent: Option<&JsValue>,
) -> Result<ObjectRef, Error> {
    let JsValue::Function(class) = constructor else {
        return Err(Error::new(ErrorKind::Internal, "a class is not a function"));
    };
    let prototype = match proto_parent {
        JsValue::Undefined => new_object(Vec::new())?,
        other => new_object_with_proto(other)?,
    };
    define_own(
        class,
        &PropertyKey::Name(Arc::from("prototype")),
        Definition::Data {
            value: JsValue::Object(prototype.clone()),
            enumerable: false,
            writable: false,
            configurable: false,
        },
    )?;
    define_own(
        &prototype,
        &PropertyKey::Name(Arc::from("constructor")),
        Definition::Data {
            value: constructor.clone(),
            enumerable: false,
            writable: true,
            configurable: true,
        },
    )?;
    if let Some(parent) = parent {
        let previous = std::mem::replace(&mut class.0.borrow_mut().proto, parent.clone());
        drop(previous);
    }
    Ok(prototype)
}

/// Makes the function `function` inherit from the function `parent`, as an
/// interface object of the host inherits from its parent's.
pub(crate) fn set_function_parent(function: &ObjectRef, parent: &ObjectRef) {
    let previous = std::mem::replace(
        &mut function.0.borrow_mut().proto,
        JsValue::Function(parent.clone()),
    );
    drop(previous);
}

/// Defines a method (`Data`) or an accessor of a class on `target`: not
/// enumerable, unlike in a literal.
pub(crate) fn define_method(
    target: &ObjectRef,
    key: &str,
    kind: crate::ast::PropKind,
    function: JsValue,
) -> Result<(), Error> {
    use crate::ast::PropKind;
    let key = PropertyKey::from_name(Arc::from(key));
    let definition = match kind {
        PropKind::Spread | PropKind::CoverInit => {
            return Err(Error::new(
                ErrorKind::Internal,
                "a spread among class members",
            ));
        }
        PropKind::Getter => Definition::Accessor {
            get: Some(function),
            set: None,
            enumerable: false,
            configurable: true,
        },
        PropKind::Setter => Definition::Accessor {
            get: None,
            set: Some(function),
            enumerable: false,
            configurable: true,
        },
        PropKind::Data | PropKind::Proto => Definition::Data {
            value: function,
            enumerable: false,
            writable: true,
            configurable: true,
        },
    };
    define_own(target, &key, definition)
}

/// `CreateDataPropertyOrThrow` for a field of a class.
pub(crate) fn define_field(target: &JsValue, key: &str, value: JsValue) -> Result<(), Error> {
    let Some(object) = target.as_object() else {
        return Err(Error::new(ErrorKind::Internal, "a field on a primitive"));
    };
    let fixed = object
        .0
        .borrow()
        .properties
        .iter()
        .any(|property| property.key.is(key) && !property.configurable);
    if fixed {
        return Err(type_error(format!("Cannot redefine property: {key}")));
    }
    define_own(
        object,
        &PropertyKey::from_name(Arc::from(key)),
        Definition::data(value),
    )
}

/// The parent of a class as `super()` names it when it cannot construct
/// it: `Function.prototype`, which `extends null` leaves, reads as `null`.
pub(crate) fn super_parent_shown(parent: &JsValue) -> String {
    match parent {
        JsValue::Object(object) if namespace_of(object) == Some(Global::FunctionPrototype) => {
            "null".to_owned()
        }
        other => shown(other),
    }
}

/// Whether the variable held by `cell` has its value yet.
pub(crate) fn cell_is_initialized(cell: &ObjectRef) -> bool {
    !cell.0.borrow().elements.is_empty()
}

/// What `new` gives: the constructor's result if it is an object, else the
/// object it built.
pub(crate) fn constructed(result: JsValue, this: JsValue) -> JsValue {
    match result {
        JsValue::Object(_) | JsValue::Function(_) => result,
        _ => this,
    }
}

/// `value instanceof constructor`: whether the constructor's `prototype`
/// is on the value's chain.
pub(crate) fn instance_of(value: &JsValue, constructor: &JsValue) -> Result<bool, Error> {
    let JsValue::Function(function) = constructor else {
        return Err(type_error(if constructor.as_object().is_some() {
            "Right-hand side of 'instanceof' is not callable".to_owned()
        } else {
            "Right-hand side of 'instanceof' is not an object".to_owned()
        }));
    };
    // A bound function stands for its target.
    let mut function = function.clone();
    for _ in 0..MAX_PROTO_CHAIN {
        match function.callable() {
            Some(Callable::Bound { .. }) => match bound_parts(&function)?.0 {
                JsValue::Function(target) => function = target,
                _ => break,
            },
            _ => break,
        }
    }
    if value.as_object().is_none() {
        return Ok(false);
    }
    let prototype = get(
        &JsValue::Function(function),
        &PropertyKey::Name(Arc::from("prototype")),
    )?;
    let Some(prototype) = prototype.as_object().cloned() else {
        return Err(type_error(format!(
            "Function has non-object prototype '{}' in instanceof check",
            value::to_js_string(&prototype)?
        )));
    };
    let mut current = prototype_of(value)?;
    for _ in 0..MAX_PROTO_CHAIN {
        match &current {
            JsValue::Object(object) | JsValue::Function(object) => {
                if object.ptr_eq(&prototype) {
                    return Ok(true);
                }
                current = prototype_of(&current)?;
            }
            _ => return Ok(false),
        }
    }
    Err(chain_too_long())
}

pub(crate) fn is_constructor(builtin: Builtin) -> bool {
    matches!(
        builtin,
        Builtin::ObjectConstructor
            | Builtin::ArrayConstructor
            | Builtin::StringConstructor
            | Builtin::NumberConstructor
            | Builtin::BooleanConstructor
            | Builtin::FunctionConstructor
            | Builtin::PromiseConstructor
            | Builtin::MapConstructor
            | Builtin::SetConstructor
            | Builtin::RegExpConstructor
            | Builtin::DateConstructor
    ) || builtins::ErrorType::of_constructor(builtin).is_some()
}

/// The `Symbol.toStringTag` an object has or inherits as data, as the
/// prototypes of the host's classes have it; scripts cannot define one
/// yet, and the engine's own objects tag by their class.
pub(crate) fn string_tag(object: &ObjectRef) -> Option<Arc<str>> {
    let mut current = object.clone();
    for _ in 0..MAX_PROTO_CHAIN {
        let next = {
            let inner = current.0.borrow();
            let found = inner
                .properties
                .iter()
                .find_map(|property| match &property.key {
                    Key::Symbol(symbol)
                        if builtins::symbol::which(symbol)
                            == Some(builtins::symbol::WellKnown::ToStringTag) =>
                    {
                        Some(match &property.slot {
                            Slot::Data(JsValue::String(text)) => Some(Arc::clone(text)),
                            _ => None,
                        })
                    }
                    _ => None,
                });
            if let Some(found) = found {
                return found;
            }
            match &inner.proto {
                JsValue::Object(next) | JsValue::Function(next) => next.clone(),
                _ => return None,
            }
        };
        current = next;
    }
    None
}

/// Gives a prototype of the host its `Symbol.toStringTag`, read-only, not
/// enumerable, configurable, as Web IDL does; scripts may not define one.
pub(crate) fn define_string_tag(object: &ObjectRef, tag: &str) {
    let previous = put_property(
        &mut object.0.borrow_mut().properties,
        Property {
            key: Key::Symbol(builtins::symbol::well_known(
                builtins::symbol::WellKnown::ToStringTag,
            )),
            slot: Slot::Data(JsValue::string(tag)),
            enumerable: false,
            writable: false,
            configurable: true,
        },
    );
    drop(previous);
}

/// The tag `Object.prototype.toString` shows for an object.
pub(crate) fn tag(object: &ObjectRef) -> &'static str {
    match object.class() {
        Class::Array => "Array",
        Class::Function => "Function",
        Class::Namespace(global) => global.tag(),
        Class::Error => "Error",
        Class::Internal(kind) => kind.tag(),
        Class::Object | Class::Cell => "Object",
    }
}

/// How `util.inspect` names a function.
pub(crate) fn function_label(function: &ObjectRef) -> String {
    let callable = function.callable();
    let name = function_name(callable.as_ref());
    if let Some(Callable::Script { meta, .. }) = &callable
        && meta.is_async
    {
        return if name.is_empty() {
            "[AsyncFunction (anonymous)]".to_owned()
        } else {
            format!("[AsyncFunction: {name}]")
        };
    }
    if let Some(Callable::Script { meta, .. }) = &callable
        && meta.kind.is_class()
    {
        let shown = if name.is_empty() {
            "(anonymous)"
        } else {
            &name
        };
        let parent = match &function.0.borrow().proto {
            JsValue::Function(parent) => function_name(parent.callable().as_ref()),
            _ => Arc::from(""),
        };
        return if parent.is_empty() {
            format!("[class {shown}]")
        } else {
            format!("[class {shown} extends {parent}]")
        };
    }
    if name.is_empty() {
        "[Function (anonymous)]".to_owned()
    } else {
        format!("[Function: {name}]")
    }
}

/// `CreateDataProperty`, for `JSON.parse` and literals.
pub(crate) fn define(object: &JsValue, key: PropertyKey, value: JsValue) -> Result<(), Error> {
    match object {
        JsValue::Object(object) => define_own(object, &key, Definition::data(value)),
        _ => Err(Error::new(ErrorKind::Internal, "defined on a primitive")),
    }
}

/// `delete object[key]`, for the reviver of `JSON.parse`: an array keeps a
/// hole.
pub(crate) fn delete(object: &ObjectRef, key: &PropertyKey) -> Result<(), Error> {
    refuse_frozen(object)?;
    let removed = {
        let mut inner = object.0.borrow_mut();
        match (inner.class, key) {
            (Class::Array, PropertyKey::Index(index)) => {
                let index = *index as usize;
                if index < inner.elements.len() {
                    inner.holey = true;
                    Some(Slot::Data(std::mem::replace(
                        &mut inner.elements[index],
                        JsValue::Undefined,
                    )))
                } else {
                    None
                }
            }
            _ => {
                let name = key.name();
                inner
                    .properties
                    .iter()
                    .position(|property| property.key == name)
                    .map(|position| inner.properties.remove(position).slot)
            }
        }
    };
    drop(removed);
    Ok(())
}

/// A new function; `captures` are the cells of a closure, or the target,
/// `this` and arguments of a bound function.
pub(crate) fn new_function(callable: Callable, captures: Vec<JsValue>) -> Result<ObjectRef, Error> {
    allocate(JsObject {
        class: Class::Function,
        callable: Some(callable),
        properties: Vec::new(),
        elements: captures,
        holey: false,
        frozen: false,
        proto: JsValue::Undefined,
        index: None,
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

/// The specialisation a function of the script that is no class runs when
/// called as a value; `None` for any other function.
pub(crate) fn script_spec(function: &ObjectRef) -> Option<usize> {
    match &function.0.borrow().callable {
        Some(Callable::Script { spec, meta, .. }) if !meta.kind.is_class() => Some(*spec),
        _ => None,
    }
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
        holey: false,
        frozen: false,
        proto: JsValue::Undefined,
        index: None,
    })
}

fn uninitialized(name: &str) -> Error {
    if name == "this" {
        // Only the `this` of a derived constructor is ever empty.
        return Error::new(
            ErrorKind::Uncaught,
            "ReferenceError: Must call super constructor in derived class before accessing 'this' or returning from derived constructor",
        );
    }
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
        Some(Callable::Host { name, .. }) => {
            Arc::from(format!("function {name}() {{ [native code] }}"))
        }
        _ => Arc::from("function () { [native code] }"),
    }
}

pub(crate) fn function_name(callable: Option<&Callable>) -> Arc<str> {
    match callable {
        Some(Callable::Script { meta, .. }) => Arc::clone(&meta.name),
        Some(Callable::Builtin(builtin)) => Arc::from(builtin.name()),
        Some(Callable::Host { name, .. }) => Arc::clone(name),
        Some(Callable::Bound { depth, base, .. }) => {
            let depth = usize::try_from(*depth).unwrap_or(usize::MAX);
            Arc::from(format!("{}{base}", "bound ".repeat(depth)))
        }
        None => Arc::from(""),
    }
}

/// Gives a new function of the script the name a computed key gives it.
pub(crate) fn rename_function(function: &ObjectRef, name: Arc<str>) {
    let mut inner = function.0.borrow_mut();
    if let Some(Callable::Script { meta, .. }) = &mut inner.callable {
        *meta = Arc::new(FunctionMeta {
            name,
            length: meta.length,
            source: Arc::clone(&meta.source),
            kind: meta.kind,
            is_async: meta.is_async,
        });
    }
}

/// What `bind` needs of its target: the `length` of the new function and
/// its name, as a number of `bound ` prefixes over a base name.
pub(crate) fn bind_signature(function: &ObjectRef, bound: usize) -> (u32, u32, Arc<str>) {
    let callable = function.callable();
    let (length, depth, base) = match &callable {
        Some(Callable::Script { meta, .. }) => (meta.length, 0, Arc::clone(&meta.name)),
        Some(Callable::Builtin(builtin)) => (builtin.length(), 0, Arc::from(builtin.name())),
        Some(Callable::Host { name, length, .. }) => (*length, 0, Arc::clone(name)),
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
        Some(Callable::Host { length, .. }) => length,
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

/// Moves the object references out of `object` into `pending`: its
/// properties, accessors, elements and prototype. An iterator of a map or
/// a set gives back its cursor first.
fn take_children(object: &mut JsObject, pending: &mut Vec<Rc<RefCell<JsObject>>>) {
    if object.class == Class::Internal(Internal::Host) {
        crate::host::wrapper_freed(&object.elements);
    }
    if is_keyed_iterator(object) {
        release_cursor(object);
    }
    let values = object
        .properties
        .iter_mut()
        .flat_map(|property| property.slot.values_mut())
        .chain(object.elements.iter_mut())
        .chain(std::iter::once(&mut object.proto));
    for value in values {
        if value.as_object().is_some() {
            match std::mem::replace(value, JsValue::Undefined) {
                JsValue::Object(child) | JsValue::Function(child) => pending.push(child.0),
                _ => {}
            }
        }
    }
}

/// Gives back the cursor of an iterator of a map or a set that dies before
/// its end, so that the map stops keeping its place. A map borrowed at
/// that moment keeps the cursor registered, never a panic; either way the
/// iterator forgets its handle, which another iteration may get next.
#[cold]
#[inline(never)]
fn release_cursor(object: &mut JsObject) {
    let (Some(JsValue::Object(source)), Some(JsValue::Number(place))) = (
        object.elements.get(builtins::ITER_SOURCE),
        object.elements.get(builtins::ITER_PLACE),
    ) else {
        return;
    };
    if let Ok(mut map) = source.0.try_borrow_mut()
        && let Some(index) = map.index.as_mut()
    {
        index.release(*place as usize);
    }
    if let Some(slot) = object.elements.get_mut(builtins::ITER_PLACE) {
        *slot = JsValue::Undefined;
    }
}

/// Whether `object` is an iterator of a map or a set.
fn is_keyed_iterator(object: &JsObject) -> bool {
    matches!(
        object.class,
        Class::Internal(Internal::Iterator(IterSource::Map | IterSource::Set))
    )
}

fn children(object: &JsObject) -> impl Iterator<Item = usize> + '_ {
    object
        .properties
        .iter()
        .flat_map(|property| property.slot.values())
        .chain(object.elements.iter())
        .chain(std::iter::once(&object.proto))
        .filter_map(|value| value.as_object().map(ObjectRef::address))
}

/// Hashes the address of an object for the cycle pass. Addresses are
/// distinct and aligned: dropping the alignment and multiplying by an odd
/// constant spreads them, far faster than the default keyed hash.
#[derive(Default)]
struct AddressHasher(u64);

impl Hasher for AddressHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0.rotate_left(8) ^ u64::from(*byte)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        }
    }

    fn write_usize(&mut self, address: usize) {
        self.0 = (address as u64 >> 3).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

/// Places in the list of the pass, by object address.
type AddressMap = HashMap<usize, usize, BuildHasherDefault<AddressHasher>>;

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
    let index: AddressMap = entries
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
            if is_keyed_iterator(&object) {
                release_cursor(&mut object);
            }
            let properties = std::mem::take(&mut object.properties);
            for property in properties {
                match property.slot {
                    Slot::Data(value) | Slot::Cell(value) => contents.push(value),
                    Slot::Accessor { get, set } => {
                        contents.push(get);
                        contents.push(set);
                    }
                }
            }
            contents.push(std::mem::replace(&mut object.proto, JsValue::Undefined));
            if object.class == Class::Internal(Internal::Host) {
                crate::host::wrapper_freed(&object.elements);
            }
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
    Symbol(Symbol),
}

impl fmt::Display for PropertyKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Index(index) => write!(f, "{index}"),
            Self::Name(name) => f.write_str(name),
            Self::Symbol(symbol) => f.write_str(&symbol.descriptive()),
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

    /// The key a property is stored under.
    fn name(&self) -> Key {
        match self {
            Self::Index(index) => Key::Name(Arc::from(index.to_string())),
            Self::Name(name) => Key::Name(Arc::clone(name)),
            Self::Symbol(symbol) => Key::Symbol(symbol.clone()),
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
        JsValue::IllFormed(_) => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "a property key with a lone surrogate is not supported yet",
            ));
        }
        JsValue::Symbol(symbol) => PropertyKey::Symbol(symbol.clone()),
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
        PropertyKey::Index(_) | PropertyKey::Symbol(_) => false,
    }
}

/// What a property read found.
pub(crate) enum Found {
    Value(JsValue),
    /// An accessor property: its getter, to call with the receiver as
    /// `this` (`undefined` when it has none).
    Getter(JsValue),
}

/// What a property write leaves to its caller.
pub(crate) enum Assigned {
    Done,
    /// An accessor property: its setter, to call with the receiver as
    /// `this` and the value.
    Setter(JsValue),
}

/// Most prototypes one lookup follows. Cycles are refused when a
/// prototype is set, so this only bounds a hostile chain.
const MAX_PROTO_CHAIN: usize = 10_000;

fn unprovided(name: &str) -> Error {
    Error::new(
        ErrorKind::Unsupported,
        format!("the built-in `{name}` is not supported yet"),
    )
}

/// Refuses a well-known symbol: the engine does not provide the
/// properties built-in objects have under them yet.
fn refuse_well_known(symbol: &Symbol) -> Result<(), Error> {
    if builtins::symbol::is_well_known(symbol) {
        return Err(builtins::symbol::unprovided(symbol));
    }
    Ok(())
}

/// The own property `symbol` of a built-in object: the engine's member, or
/// nothing; refused where V8 has one the engine does not provide. A user's
/// symbol is on none of them.
fn builtin_symbol_own(
    class: Class,
    callable: Option<&Callable>,
    symbol: &Symbol,
) -> Result<Option<Member>, Error> {
    use builtins::symbol::WellKnown;
    match (class, callable) {
        (Class::Namespace(global), _) => builtins::namespace_symbol(global, symbol),
        // `Symbol.species`, a getter of these constructors.
        (Class::Function, Some(Callable::Builtin(builtin)))
            if builtins::symbol::which(symbol) == Some(WellKnown::Species)
                && matches!(
                    builtin,
                    Builtin::ArrayConstructor
                        | Builtin::MapConstructor
                        | Builtin::SetConstructor
                        | Builtin::PromiseConstructor
                        | Builtin::RegExpConstructor
                ) =>
        {
            Err(builtins::symbol::unprovided(symbol))
        }
        // `arguments[Symbol.iterator]`, the `values` of arrays.
        (Class::Internal(Internal::Arguments), _)
            if builtins::symbol::which(symbol) == Some(WellKnown::Iterator) =>
        {
            Ok(Some(Member::Function(Builtin::ArrayValues)))
        }
        _ => Ok(None),
    }
}

/// The property `symbol` of the built-in prototype a chain ends at, for an
/// object of `class` that has no prototype of its own.
fn builtin_symbol_inherited(class: Class, symbol: &Symbol) -> Result<Option<Member>, Error> {
    match class {
        Class::Array => builtins::namespace_symbol(Global::ArrayPrototype, symbol),
        Class::Function => builtins::namespace_symbol(Global::FunctionPrototype, symbol),
        // `Object.prototype` has none.
        Class::Object | Class::Error | Class::Cell | Class::Namespace(_) | Class::Internal(_) => {
            Ok(None)
        }
    }
}

fn chain_too_long() -> Error {
    Error::new(ErrorKind::Limit, "a prototype chain is too long")
}

/// `receiver[key]` when no getter is met: for rendering and internal reads
/// of values that have no accessors.
pub(crate) fn get(receiver: &JsValue, key: &PropertyKey) -> Result<JsValue, Error> {
    match lookup(receiver, key)? {
        Found::Value(value) => Ok(value),
        Found::Getter(_) => Err(Error::new(
            ErrorKind::Internal,
            "a getter was met where the interpreter cannot run it",
        )),
    }
}

/// `receiver[key]`: the receiver's own property, else its prototypes'.
pub(crate) fn lookup(receiver: &JsValue, key: &PropertyKey) -> Result<Found, Error> {
    match receiver {
        JsValue::Undefined | JsValue::Null => Err(type_error(format!(
            "Cannot read properties of {} (reading '{key}')",
            value::type_name(receiver)
        ))),
        JsValue::String(_) | JsValue::IllFormed(_) => {
            string_property(receiver, key).map(Found::Value)
        }
        JsValue::Number(_) => inherited_property(
            key,
            builtins::number_method,
            &[NUMBER_INHERITED, OBJECT_INHERITED],
            Builtin::NumberConstructor,
        )
        .map(Found::Value),
        JsValue::Symbol(_) => match key {
            PropertyKey::Name(name) if &**name == "description" => {
                Ok(Found::Getter(builtin_function(Builtin::SymbolDescription)?))
            }
            PropertyKey::Symbol(symbol) => {
                match builtins::namespace_symbol(Global::SymbolPrototype, symbol)? {
                    Some(member) => member_value(member),
                    None => Ok(Found::Value(JsValue::Undefined)),
                }
            }
            _ => inherited_property(
                key,
                builtins::symbol_method,
                &[OBJECT_INHERITED],
                Builtin::SymbolConstructor,
            )
            .map(Found::Value),
        },
        JsValue::Boolean(_) => inherited_property(
            key,
            builtins::boolean_method,
            &[BOOLEAN_INHERITED, OBJECT_INHERITED],
            Builtin::BooleanConstructor,
        )
        .map(Found::Value),
        JsValue::Object(object) | JsValue::Function(object) => object_lookup(object, key),
    }
}

fn object_lookup(receiver: &ObjectRef, key: &PropertyKey) -> Result<Found, Error> {
    // The text of an index key is only made when a property list is
    // searched: element reads of arrays stay free of allocation.
    let mut name = None;
    let mut current = receiver.clone();
    for _ in 0..MAX_PROTO_CHAIN {
        if let Some(found) = own_lookup(&current, key, &mut name)? {
            return Ok(found);
        }
        let proto = current.0.borrow().proto.clone();
        match proto {
            JsValue::Object(next) | JsValue::Function(next) => current = next,
            JsValue::Null => return Ok(Found::Value(JsValue::Undefined)),
            _ => return builtin_inherited(&current, receiver, key).map(Found::Value),
        }
    }
    Err(chain_too_long())
}

/// The own property `key` of `object`, if it has one.
fn own_lookup(
    object: &ObjectRef,
    key: &PropertyKey,
    name: &mut Option<Key>,
) -> Result<Option<Found>, Error> {
    let (class, callable) = {
        let inner = object.0.borrow();
        match (inner.class, key) {
            (Class::Array, PropertyKey::Index(index)) => {
                if let Some(element) = inner.elements.get(*index as usize) {
                    return Ok(Some(Found::Value(element.clone())));
                }
            }
            (Class::Array, PropertyKey::Name(text)) if &**text == "length" => {
                return Ok(Some(Found::Value(JsValue::Number(
                    inner.elements.len() as f64
                ))));
            }
            _ => {}
        }
        if !inner.properties.is_empty() {
            let name = name.get_or_insert_with(|| key.name());
            if let Some(property) = inner
                .properties
                .iter()
                .find(|property| property.key == *name)
            {
                return Ok(Some(match &property.slot {
                    Slot::Data(value) => Found::Value(value.clone()),
                    Slot::Cell(cell) => Found::Value(cell_value(cell)),
                    Slot::Accessor { get, .. } => Found::Getter(get.clone()),
                }));
            }
        }
        if matches!(
            inner.class,
            Class::Object | Class::Error | Class::Internal(_) | Class::Array | Class::Cell
        ) {
            if let PropertyKey::Symbol(symbol) = key {
                if crate::host::is_prototype(object) {
                    refuse_well_known(symbol)?;
                }
                if let Some(member) = builtin_symbol_own(inner.class, None, symbol)? {
                    drop(inner);
                    return member_value(member).map(Some);
                }
            }
            return Ok(None);
        }
        (inner.class, inner.callable.clone())
    };
    let name = match name.get_or_insert_with(|| key.name()) {
        Key::Name(name) => &**name,
        Key::Symbol(symbol) => {
            return match builtin_symbol_own(class, callable.as_ref(), symbol)? {
                Some(member) => member_value(member).map(Some),
                None => Ok(None),
            };
        }
    };
    match class {
        Class::Function => function_own(object, callable.as_ref(), name),
        Class::Namespace(global) => match builtins::namespace_member(global, name) {
            Some(member) => member_value(member).map(Some),
            None if builtins::unprovided_member(None, Some(global), name) => Err(unprovided(name)),
            None => Ok(None),
        },
        Class::Object | Class::Error | Class::Internal(_) | Class::Array | Class::Cell => Ok(None),
    }
}

/// The own properties every function has without storing them.
fn function_own(
    function: &ObjectRef,
    callable: Option<&Callable>,
    name: &str,
) -> Result<Option<Found>, Error> {
    let value = match name {
        "length" => JsValue::Number(f64::from(function_length(function))),
        "name" => JsValue::String(function_name(callable)),
        "prototype" => match callable {
            // `Symbol` is not a constructor, yet has a prototype.
            Some(Callable::Builtin(builtin))
                if is_constructor(*builtin) || *builtin == Builtin::SymbolConstructor =>
            {
                match Global::prototype_of(*builtin) {
                    Some(prototype) => global(prototype)?,
                    None => return Ok(None),
                }
            }
            Some(Callable::Script { meta, .. })
                if matches!(
                    meta.kind,
                    FunctionKind::Declaration | FunctionKind::Expression
                ) && !meta.is_async =>
            {
                JsValue::Object(prototype_object(function)?)
            }
            _ => return Ok(None),
        },
        _ => match callable {
            Some(Callable::Builtin(builtin)) => match builtins::static_member(*builtin, name) {
                Some(member) => return member_value(member).map(Some),
                None if builtins::unprovided_member(Some(*builtin), None, name) => {
                    return Err(unprovided(name));
                }
                None => return Ok(None),
            },
            _ => return Ok(None),
        },
    };
    Ok(Some(Found::Value(value)))
}

/// The `prototype` object of a function that can construct, created when
/// first read: a plain object whose `constructor` is the function.
pub(crate) fn prototype_object(function: &ObjectRef) -> Result<ObjectRef, Error> {
    let existing = function
        .0
        .borrow()
        .properties
        .iter()
        .find(|property| property.key.is("prototype"))
        .map(|property| property.slot.clone());
    if let Some(Slot::Data(JsValue::Object(object))) = existing {
        return Ok(object);
    }
    let prototype = allocate(JsObject {
        class: Class::Object,
        callable: None,
        properties: vec![Property {
            key: Key::Name(Arc::from("constructor")),
            slot: Slot::Data(JsValue::Function(function.clone())),
            enumerable: false,
            writable: true,
            configurable: true,
        }],
        elements: Vec::new(),
        holey: false,
        frozen: false,
        proto: JsValue::Undefined,
        index: None,
    })?;
    let previous = put_property(
        &mut function.0.borrow_mut().properties,
        Property {
            key: Key::Name(Arc::from("prototype")),
            slot: Slot::Data(JsValue::Object(prototype.clone())),
            enumerable: false,
            writable: true,
            configurable: false,
        },
    );
    drop(previous);
    Ok(prototype)
}

/// A property found on none of the objects of a chain, at the built-in
/// prototype of the last one's class; `__proto__` reads the receiver's
/// prototype.
fn builtin_inherited(
    last: &ObjectRef,
    receiver: &ObjectRef,
    key: &PropertyKey,
) -> Result<JsValue, Error> {
    if matches!(key, PropertyKey::Name(name) if &**name == "__proto__") {
        return prototype_of(&JsValue::Object(receiver.clone()));
    }
    if let PropertyKey::Symbol(symbol) = key {
        return match builtin_symbol_inherited(last.class(), symbol)? {
            Some(member) => match member_value(member)? {
                Found::Value(value) => Ok(value),
                Found::Getter(_) => Err(Error::new(
                    ErrorKind::Internal,
                    "a built-in getter under a symbol",
                )),
            },
            None => Ok(JsValue::Undefined),
        };
    }
    match last.class() {
        Class::Array => inherited_property(
            key,
            builtins::array_method,
            &[ARRAY_INHERITED, OBJECT_INHERITED],
            Builtin::ArrayConstructor,
        ),
        Class::Function => inherited_property(
            key,
            function_method,
            &[FUNCTION_INHERITED, OBJECT_INHERITED],
            Builtin::FunctionConstructor,
        ),
        // A namespace's members are its own; what is left is inherited.
        Class::Namespace(global) => {
            let lists: &[&[&str]] = match global {
                Global::ArrayPrototype => &[ARRAY_INHERITED, OBJECT_INHERITED],
                Global::StringPrototype => &[STRING_INHERITED, OBJECT_INHERITED],
                Global::NumberPrototype => &[NUMBER_INHERITED, OBJECT_INHERITED],
                Global::BooleanPrototype => &[BOOLEAN_INHERITED, OBJECT_INHERITED],
                Global::FunctionPrototype => &[FUNCTION_INHERITED, OBJECT_INHERITED],
                _ => &[OBJECT_INHERITED],
            };
            inherited_property(key, |_| None, lists, Builtin::ObjectConstructor)
        }
        Class::Object | Class::Error | Class::Internal(_) | Class::Cell => inherited_property(
            key,
            |_| None,
            &[OBJECT_INHERITED],
            Builtin::ObjectConstructor,
        ),
    }
}

/// The methods of `Function.prototype` the engine provides.
fn function_method(name: &str) -> Option<Builtin> {
    Some(match name {
        "call" => Builtin::Call,
        "apply" => Builtin::Apply,
        "bind" => Builtin::Bind,
        "toString" => Builtin::FunctionToString,
        _ => return None,
    })
}

/// A property a value does not have itself: a built-in method found by
/// `methods` or `Object.prototype`, an inherited name the engine does not
/// provide yet, or `undefined`.
fn inherited_property(
    key: &PropertyKey,
    methods: fn(&str) -> Option<Builtin>,
    lists: &[&[&str]],
    constructor: Builtin,
) -> Result<JsValue, Error> {
    if let PropertyKey::Name(name) = key {
        if &**name == "constructor" {
            return builtin_function(constructor);
        }
        if let Some(builtin) = methods(name).or_else(|| builtins::object_method(name)) {
            return builtin_function(builtin);
        }
    }
    if inherited(lists, key) {
        Err(unsupported_inherited(key))
    } else {
        Ok(JsValue::Undefined)
    }
}

/// A property of a string, in either form.
fn string_property(string: &JsValue, key: &PropertyKey) -> Result<JsValue, Error> {
    match key {
        PropertyKey::Symbol(symbol) => {
            match builtins::namespace_symbol(Global::StringPrototype, symbol)? {
                Some(Member::Function(builtin)) => builtin_function(builtin),
                _ => Ok(JsValue::Undefined),
            }
        }
        PropertyKey::Name(name) if &**name == "length" => {
            Ok(JsValue::Number(string.string_length() as f64))
        }
        PropertyKey::Index(index) => Ok(string_unit(string, *index as usize)),
        PropertyKey::Name(_) => inherited_property(
            key,
            builtins::string_method,
            &[STRING_INHERITED, OBJECT_INHERITED],
            Builtin::StringConstructor,
        ),
    }
}

/// The code unit at `index` of a string, as a string of one unit: half of
/// a pair alone is a string with a lone surrogate. `undefined` past the end.
pub(crate) fn string_unit(string: &JsValue, index: usize) -> JsValue {
    let unit = match string {
        JsValue::String(text) => text.encode_utf16().nth(index),
        JsValue::IllFormed(units) => units.get(index).copied(),
        _ => None,
    };
    match unit {
        Some(unit) => value::from_units(&[unit]),
        None => JsValue::Undefined,
    }
}

/// The prototype of a value, as `Object.getPrototypeOf` returns it: the
/// built-in prototypes are the namespace objects of their constructors.
pub(crate) fn prototype_of(value: &JsValue) -> Result<JsValue, Error> {
    let global_prototype = match value {
        JsValue::Undefined | JsValue::Null => {
            return Err(type_error(
                "Cannot convert undefined or null to object".to_owned(),
            ));
        }
        JsValue::String(_) | JsValue::IllFormed(_) => Global::StringPrototype,
        JsValue::Number(_) => Global::NumberPrototype,
        JsValue::Boolean(_) => Global::BooleanPrototype,
        JsValue::Symbol(_) => Global::SymbolPrototype,
        JsValue::Object(object) | JsValue::Function(object) => {
            let (class, proto) = {
                let inner = object.0.borrow();
                (inner.class, inner.proto.clone())
            };
            if !matches!(proto, JsValue::Undefined) {
                return Ok(proto);
            }
            match class {
                Class::Array => Global::ArrayPrototype,
                // `TypeError` and its siblings inherit from `Error`.
                Class::Function => match object.callable() {
                    Some(Callable::Builtin(builtin))
                        if builtins::ErrorType::of_constructor(builtin)
                            .is_some_and(|kind| kind != builtins::ErrorType::Error) =>
                    {
                        Global::Error
                    }
                    _ => Global::FunctionPrototype,
                },
                Class::Namespace(Global::ObjectPrototype) => return Ok(JsValue::Null),
                Class::Namespace(
                    Global::ArrayPrototype
                    | Global::StringPrototype
                    | Global::NumberPrototype
                    | Global::BooleanPrototype
                    | Global::FunctionPrototype,
                ) => Global::ObjectPrototype,
                Class::Object
                | Class::Error
                | Class::Internal(_)
                | Class::Cell
                | Class::Namespace(_) => Global::ObjectPrototype,
            }
        }
    };
    global(global_prototype)
}

/// `Object.setPrototypeOf`: only plain objects, whose methods do not come
/// from their class, and the functions of scripts may get another
/// prototype; a cycle is refused.
pub(crate) fn set_prototype(object: &ObjectRef, proto: &JsValue) -> Result<(), Error> {
    refuse_frozen(object)?;
    let function = object.class() == Class::Function;
    if function && !matches!(object.callable(), Some(Callable::Script { .. })) {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "changing the prototype of a built-in or bound function is not supported yet",
        ));
    }
    if !function
        && !matches!(
            object.class(),
            Class::Object | Class::Error | Class::Internal(_)
        )
    {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "changing the prototype of anything but a plain object is not supported yet",
        ));
    }
    // A map or a set keeps `Map.prototype` or `Set.prototype`, and no other
    // object inherits from them: `Symbol.toStringTag`, which the engine
    // does not have yet, stays the one of the class.
    if matches!(
        object.class(),
        Class::Internal(Internal::Map | Internal::Set)
    ) {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "changing the prototype of a Map or a Set is not supported yet",
        ));
    }
    // A date keeps `Date.prototype`, whose `Symbol.toPrimitive` decides how
    // it converts, and which `console.log` relies on.
    if matches!(object.class(), Class::Internal(Internal::Date)) {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "changing the prototype of a Date is not supported yet",
        ));
    }
    // Nor does an iterator, and no object inherits from one: its tag, its
    // `next` and its missing `return` stay those of its kind.
    if matches!(object.class(), Class::Internal(Internal::Iterator(_))) {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "changing the prototype of an iterator is not supported yet",
        ));
    }
    let proto = match proto {
        JsValue::Null => JsValue::Null,
        JsValue::Object(target) | JsValue::Function(target) => {
            // The built-in `Object.prototype` is the default of objects, and
            // `Function.prototype` that of functions.
            let default = if function {
                Global::FunctionPrototype
            } else {
                Global::ObjectPrototype
            };
            if target.class() == Class::Namespace(default) {
                JsValue::Undefined
            } else {
                let mut current = target.clone();
                for _ in 0..MAX_PROTO_CHAIN {
                    if current.ptr_eq(object) {
                        return Err(type_error("Cyclic __proto__ value".to_owned()));
                    }
                    if matches!(
                        current.class(),
                        Class::Namespace(Global::MapPrototype | Global::SetPrototype)
                    ) {
                        return Err(Error::new(
                            ErrorKind::Unsupported,
                            "objects inheriting from `Map.prototype` or `Set.prototype` are not supported yet",
                        ));
                    }
                    if matches!(current.class(), Class::Namespace(global) if global.iterator_source().is_some() || global == Global::IteratorPrototype)
                        || matches!(current.class(), Class::Internal(Internal::Iterator(_)))
                    {
                        return Err(Error::new(
                            ErrorKind::Unsupported,
                            "objects inheriting from an iterator or its prototypes are not supported yet",
                        ));
                    }
                    let next = current.0.borrow().proto.clone();
                    match next {
                        JsValue::Object(next) | JsValue::Function(next) => current = next,
                        _ => break,
                    }
                }
                proto.clone()
            }
        }
        other => {
            return Err(type_error(format!(
                "Object prototype may only be an Object or null: {}",
                value::to_js_string(other)?
            )));
        }
    };
    let previous = std::mem::replace(&mut object.0.borrow_mut().proto, proto);
    drop(previous);
    Ok(())
}

/// The own property `key` of `object` as `Object.getOwnPropertyDescriptor`
/// describes it, `None` when it has none; refused for the properties the
/// engine keeps without storing them where it does not know their
/// attributes.
pub(crate) fn own_descriptor(
    object: &ObjectRef,
    key: &PropertyKey,
) -> Result<Option<Definition>, Error> {
    let refuse = |what: &str| {
        Err(Error::new(
            ErrorKind::Unsupported,
            format!("the descriptor of {what} is not supported yet"),
        ))
    };
    // Its properties would read as writable and configurable.
    if object.0.borrow().frozen {
        return refuse("a property of a frozen array");
    }
    let (class, callable) = (object.class(), object.callable());
    let name = key.name();
    let stored = object
        .0
        .borrow()
        .properties
        .iter()
        .find(|property| property.key == name)
        .map(|property| {
            (
                property.slot.clone(),
                property.enumerable,
                property.writable,
                property.configurable,
            )
        });
    if let Some((slot, enumerable, writable, configurable)) = stored {
        return Ok(Some(match slot {
            Slot::Data(value) => Definition::Data {
                value,
                enumerable,
                writable,
                configurable,
            },
            Slot::Cell(cell) => Definition::Data {
                value: cell_value(&cell),
                enumerable,
                writable,
                configurable,
            },
            Slot::Accessor { get, set } => Definition::Accessor {
                get: Some(get),
                set: Some(set),
                enumerable,
                configurable,
            },
        }));
    }
    match (class, key) {
        (Class::Array, PropertyKey::Index(index)) => {
            let inner = object.0.borrow();
            if inner.holey {
                return Err(holes_unsupported());
            }
            Ok(inner
                .elements
                .get(*index as usize)
                .map(|value| Definition::data(value.clone())))
        }
        (Class::Array, PropertyKey::Name(text)) if &**text == "length" => {
            Ok(Some(Definition::Data {
                value: JsValue::Number(array_length(object) as f64),
                enumerable: false,
                writable: true,
                configurable: false,
            }))
        }
        (Class::Function, _) => match (&callable, name.as_name().map(|name| &**name)) {
            (
                Some(Callable::Script { .. } | Callable::Bound { .. } | Callable::Host { .. }),
                Some("length" | "name"),
            ) => Ok(Some(Definition::Data {
                value: get(&JsValue::Function(object.clone()), key)?,
                enumerable: false,
                writable: false,
                configurable: true,
            })),
            (Some(Callable::Script { .. }), Some("prototype")) => {
                if !has_own(object, key)? {
                    return Ok(None);
                }
                // Made when first read, then stored.
                get(&JsValue::Function(object.clone()), key)?;
                own_descriptor(object, key)
            }
            (Some(Callable::Script { .. } | Callable::Bound { .. } | Callable::Host { .. }), _) => {
                Ok(None)
            }
            _ => refuse("a property of a built-in function"),
        },
        (Class::Namespace(_), _) => refuse("a property of a built-in object"),
        (Class::Error, PropertyKey::Name(text)) if &**text == "stack" => {
            refuse("the `stack` of an error")
        }
        (Class::Internal(Internal::Arguments), _) => refuse("a property of `arguments`"),
        _ => {
            if crate::host::is_prototype(object)
                && let PropertyKey::Symbol(symbol) = key
            {
                refuse_well_known(symbol)?;
            }
            if let PropertyKey::Symbol(symbol) = key
                && builtin_symbol_own(class, callable.as_ref(), symbol)?.is_some()
            {
                return refuse("a built-in property under a symbol");
            }
            Ok(None)
        }
    }
}

/// Gives a bound function the prototype of its target, as `bind` does.
pub(crate) fn inherit_prototype(bound: &ObjectRef, target: &ObjectRef) -> Result<(), Error> {
    let proto = prototype_of(&JsValue::Function(target.clone()))?;
    let default = matches!(
        &proto,
        JsValue::Object(object) | JsValue::Function(object)
            if object.class() == Class::Namespace(Global::FunctionPrototype)
    );
    if !default {
        let previous = std::mem::replace(&mut bound.0.borrow_mut().proto, proto);
        drop(previous);
    }
    Ok(())
}

/// `Object.create(proto)`.
pub(crate) fn new_object_with_proto(proto: &JsValue) -> Result<ObjectRef, Error> {
    let object = new_object(Vec::new())?;
    set_prototype(&object, proto)?;
    Ok(object)
}

/// `receiver[key] = value` when no setter is met, for internal writes.
pub(crate) fn set(
    receiver: &JsValue,
    key: &PropertyKey,
    value: JsValue,
    strict: bool,
) -> Result<(), Error> {
    match assign(receiver, key, value, strict)? {
        Assigned::Done => Ok(()),
        Assigned::Setter(_) => Err(Error::new(
            ErrorKind::Internal,
            "a setter was met where the interpreter cannot run it",
        )),
    }
}

/// `receiver[key] = value`. Setting a property of a primitive is ignored
/// outside strict mode, and throws in strict mode.
pub(crate) fn assign(
    receiver: &JsValue,
    key: &PropertyKey,
    value: JsValue,
    strict: bool,
) -> Result<Assigned, Error> {
    match receiver {
        JsValue::Undefined | JsValue::Null => Err(type_error(format!(
            "Cannot set properties of {} (setting '{key}')",
            value::type_name(receiver)
        ))),
        JsValue::String(_)
        | JsValue::IllFormed(_)
        | JsValue::Number(_)
        | JsValue::Boolean(_)
        | JsValue::Symbol(_) => {
            if strict {
                // The message shows the string, which a lone surrogate
                // keeps out of a Rust string: refused by `to_js_string`.
                let shown = match receiver {
                    JsValue::Symbol(symbol) => Arc::from(symbol.descriptive()),
                    other => value::to_js_string(other)?,
                };
                Err(type_error(format!(
                    "Cannot create property '{key}' on {} '{shown}'",
                    value::type_name(receiver),
                )))
            } else {
                Ok(Assigned::Done)
            }
        }
        JsValue::Object(object) | JsValue::Function(object) => {
            object_assign(object, receiver, key, value, strict)
        }
    }
}

/// How V8 names an object in the errors of writes.
fn describe_target(object: &ObjectRef) -> String {
    match object.class() {
        Class::Array => "[object Array]".to_owned(),
        Class::Function => format!("function '{}'", function_source(object)),
        Class::Internal(_) => format!("object '{}'", internal_text(object)),
        Class::Object if crate::host::is_prototype(object) => {
            format!("object '{}'", internal_text(object))
        }
        _ => "object '#<Object>'".to_owned(),
    }
}

/// How V8 shows an object of a built-in kind in its messages: `#<Map>`.
fn internal_text(object: &ObjectRef) -> String {
    builtins::receiver_text(&JsValue::Object(object.clone()))
        .unwrap_or_else(|_| "#<Object>".to_owned())
}

fn object_assign(
    object: &ObjectRef,
    receiver: &JsValue,
    key: &PropertyKey,
    value: JsValue,
    strict: bool,
) -> Result<Assigned, Error> {
    let class = object.class();
    let name = key.name();
    if let Class::Namespace(global) = class
        && global.is_prototype()
    {
        return Err(Error::new(
            ErrorKind::Unsupported,
            format!("changing `{}` is not supported yet", global.name()),
        ));
    }
    refuse_frozen(object)?;
    refuse_protocol(class, &name)?;
    if let Key::Symbol(symbol) = &name {
        builtin_symbol_own(class, object.0.borrow().callable.as_ref(), symbol)?;
    }
    let read_only = |what: String| {
        if strict {
            Err(type_error(format!(
                "Cannot assign to read only property '{name}' of {what}"
            )))
        } else {
            Ok(Assigned::Done)
        }
    };
    // The own property.
    let own = {
        let inner = object.0.borrow();
        inner
            .properties
            .iter()
            .find(|property| property.key == name)
            .map(|property| (property.slot.clone(), property.writable))
    };
    match own {
        Some((Slot::Data(_) | Slot::Cell(_), false)) => {
            return read_only(describe_target(object));
        }
        Some((Slot::Cell(cell), true)) => {
            if let JsValue::Object(cell) = cell {
                cell_init(&cell, value);
            }
            return Ok(Assigned::Done);
        }
        Some((Slot::Accessor { set, .. }, _)) => return accessor_write(object, &name, set, strict),
        Some((Slot::Data(_), true)) => {
            let previous = {
                let mut inner = object.0.borrow_mut();
                let slot = inner
                    .properties
                    .iter_mut()
                    .find(|property| property.key == name);
                slot.map(|property| std::mem::replace(&mut property.slot, Slot::Data(value)))
            };
            drop(previous);
            return Ok(Assigned::Done);
        }
        None => {}
    }
    match (class, key) {
        (Class::Array, PropertyKey::Name(text)) if &**text == "length" => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "assigning the length of an array is not supported yet",
            ));
        }
        (Class::Array, PropertyKey::Index(index)) => {
            let index = *index as usize;
            let previous = {
                let mut inner = object.0.borrow_mut();
                if index < inner.elements.len() {
                    Some(std::mem::replace(&mut inner.elements[index], value))
                } else {
                    if index >= MAX_ARRAY_LENGTH {
                        return Err(array_too_long());
                    }
                    // Holes read as `undefined` and join as empty strings,
                    // like the holes JavaScript leaves; methods that skip
                    // holes refuse a holey array.
                    if index > inner.elements.len() {
                        inner.holey = true;
                    }
                    inner.elements.resize(index, JsValue::Undefined);
                    inner.elements.push(value);
                    None
                }
            };
            drop(previous);
            return Ok(Assigned::Done);
        }
        (Class::Function, _) if name.is("length") || name.is("name") => {
            return read_only(describe_target(object));
        }
        (Class::Function, _) if name.is("prototype") => {
            let previous = put_property(
                &mut object.0.borrow_mut().properties,
                Property {
                    key: name,
                    slot: Slot::Data(value),
                    enumerable: false,
                    writable: true,
                    configurable: false,
                },
            );
            drop(previous);
            return Ok(Assigned::Done);
        }
        _ => {}
    }
    if name.is("__proto__") {
        if matches!(value, JsValue::Null) || value.as_object().is_some() {
            set_prototype(object, &value)?;
        }
        return Ok(Assigned::Done);
    }
    // A setter or a read-only property up the chain.
    let text = name.as_name().map_or("", |name| &**name);
    // Under a symbol, the class of the last object of the chain, whose
    // built-in prototype comes after it.
    let mut last_class = object.class();
    let mut current = object.0.borrow().proto.clone();
    for _ in 0..MAX_PROTO_CHAIN {
        let next = match &current {
            JsValue::Object(next) | JsValue::Function(next) => next.clone(),
            JsValue::Undefined => {
                if let Key::Symbol(symbol) = &name {
                    builtin_symbol_inherited(last_class, symbol)?;
                }
                break;
            }
            _ => break,
        };
        // A frozen array up the chain would make its keys read-only.
        refuse_frozen(&next)?;
        if let Key::Symbol(symbol) = &name {
            builtin_symbol_own(next.class(), next.0.borrow().callable.as_ref(), symbol)?;
            last_class = next.class();
        }
        // A getter without setter of a built-in prototype, such as
        // `RegExp.prototype.source`.
        // V8 names the receiver `[object Object]` there, regular expression
        // or not; for `size` of a map, below, it names it as usual.
        if let Class::Namespace(global @ Global::RegExpPrototype) = next.class()
            && let Some(Member::Getter(_)) = builtins::namespace_member(global, text)
        {
            if strict {
                return Err(type_error(format!(
                    "Cannot set property {name} of [object Object] which has only a getter"
                )));
            }
            return Ok(Assigned::Done);
        }
        let found = next
            .0
            .borrow()
            .properties
            .iter()
            .find(|property| property.key == name)
            .map(|property| (property.slot.clone(), property.writable));
        match found {
            // V8 names the holder of the accessor in its error: done for
            // the prototypes of the host, `#<Element>` for `tagName`.
            Some((Slot::Accessor { set, .. }, _)) => {
                let holder = if crate::host::is_prototype(&next) {
                    &next
                } else {
                    object
                };
                return accessor_write(holder, &name, set, strict);
            }
            Some((Slot::Data(_) | Slot::Cell(_), false)) => {
                return read_only(describe_target(object));
            }
            Some((Slot::Data(_) | Slot::Cell(_), true)) => break,
            // `constructor` of `%IteratorPrototype%`: its setter defines an
            // own property, except on the prototype itself.
            None if matches!(
                namespace_of(&next).and_then(|global| builtins::namespace_member(global, text)),
                Some(Member::Getter(Builtin::IteratorConstructorGetter))
            ) =>
            {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "setting `constructor` of an iterator is not supported yet",
                ));
            }
            // `size` of `Map.prototype`: a getter without a setter.
            None if matches!(
                namespace_of(&next).and_then(|global| builtins::namespace_member(global, text)),
                Some(Member::Getter(_))
            ) =>
            {
                return accessor_write(object, &name, JsValue::Undefined, strict);
            }
            None => {}
        }
        current = next.0.borrow().proto.clone();
    }
    let _ = receiver;
    let previous = insert_property(&mut object.0.borrow_mut().properties, name, value);
    drop(previous);
    Ok(Assigned::Done)
}

/// Refuses an own `next` or `return` on an iterator object: the iteration
/// protocol would call them, where the engine steps the iterator itself.
fn refuse_protocol(class: Class, name: &Key) -> Result<(), Error> {
    // The engine does not read the well-known symbols on objects of
    // scripts yet: one defined there would be ignored. Those only syntax
    // the engine refuses reads (`using`, `for await`, `with`) are ordinary
    // keys.
    if let Key::Symbol(symbol) = name
        && let Some(which) = builtins::symbol::which(symbol)
        && !matches!(
            which,
            builtins::symbol::WellKnown::Dispose
                | builtins::symbol::WellKnown::AsyncDispose
                | builtins::symbol::WellKnown::AsyncIterator
                | builtins::symbol::WellKnown::Unscopables
        )
    {
        return Err(Error::new(
            ErrorKind::Unsupported,
            format!(
                "defining `[{}]` is not supported yet",
                symbol.description().map_or("", |text| &**text)
            ),
        ));
    }
    if matches!(class, Class::Internal(Internal::Iterator(_)))
        && (name.is("next") || name.is("return"))
    {
        return Err(Error::new(
            ErrorKind::Unsupported,
            format!("an own `{name}` on an iterator is not supported yet"),
        ));
    }
    Ok(())
}

fn accessor_write(
    object: &ObjectRef,
    name: &Key,
    set: JsValue,
    strict: bool,
) -> Result<Assigned, Error> {
    if matches!(set, JsValue::Undefined) {
        if strict {
            return Err(type_error(format!(
                "Cannot set property {name} of {} which has only a getter",
                match object.class() {
                    Class::Object if crate::host::is_prototype(object) => internal_text(object),
                    Class::Object | Class::Error => "#<Object>".to_owned(),
                    Class::Internal(_) => internal_text(object),
                    _ => describe_target(object),
                }
            )));
        }
        return Ok(Assigned::Done);
    }
    Ok(Assigned::Setter(set))
}

/// Where a property access of the script last found its property in the
/// list of an object. It is only a guess, checked at each use: a site that
/// keeps meeting objects built alike compares one key instead of scanning
/// the list.
#[derive(Debug, Default)]
pub(crate) struct PropertyHint(AtomicU32);

impl PropertyHint {
    pub(crate) const fn new() -> Self {
        Self(AtomicU32::new(0))
    }

    fn get(&self) -> usize {
        self.0.load(Ordering::Relaxed) as usize
    }

    fn set(&self, position: usize) {
        self.0.store(
            u32::try_from(position).unwrap_or(u32::MAX),
            Ordering::Relaxed,
        );
    }
}

/// The key of a property access that the fast paths take: an index or a
/// name, borrowed. A symbol has none: [`get_data`] and [`set_data`] never
/// see one, so that its reads and writes keep the checks of the long way
/// (well-known symbols refused, built-in members under symbols).
#[derive(Clone, Copy, Debug)]
pub(crate) enum DataKey<'a> {
    Index(u32),
    Name(&'a Arc<str>),
}

impl PropertyKey {
    /// The key the fast paths take, `None` for a symbol.
    pub(crate) fn as_data(&self) -> Option<DataKey<'_>> {
        match self {
            Self::Index(index) => Some(DataKey::Index(*index)),
            Self::Name(name) => Some(DataKey::Name(name)),
            Self::Symbol(_) => None,
        }
    }
}

/// Whether a property is stored under the name `name`, never a symbol. The
/// comparison of two `Arc<str>` starts with their addresses, so the keys a
/// script shares with its compiled code compare without their text.
fn is_named(property: &Property, name: &Arc<str>) -> bool {
    matches!(&property.key, Key::Name(key) if key == name)
}

/// The position of the property named `name` in `properties`, trying the
/// place `hint` remembers first.
fn find_named(properties: &[Property], name: &Arc<str>, hint: &PropertyHint) -> Option<usize> {
    let guess = hint.get();
    if properties
        .get(guess)
        .is_some_and(|property| is_named(property, name))
    {
        return Some(guess);
    }
    let position = properties
        .iter()
        .position(|property| is_named(property, name))?;
    hint.set(position);
    Some(position)
}

/// `object[key]` when it is an element of an array, the length of an
/// array, or a data property of the object or of the plain objects of its
/// prototype chain: what most reads of a script find, answered without
/// cloning the key. `None` when anything else may answer (an accessor, a
/// cell, a built-in member or prototype, a missing property): the caller
/// then takes [`lookup`], which gives the same answer the long way.
pub(crate) fn get_data(
    object: &ObjectRef,
    key: DataKey<'_>,
    hint: &PropertyHint,
) -> Option<JsValue> {
    let (name, proto) = {
        let inner = object.0.borrow();
        let name = match (inner.class, key) {
            (Class::Array, DataKey::Index(index)) => {
                return inner.elements.get(index as usize).cloned();
            }
            (Class::Array, DataKey::Name(name)) if &**name == "length" => {
                return Some(JsValue::Number(inner.elements.len() as f64));
            }
            (_, DataKey::Name(name)) => name,
            (_, DataKey::Index(_)) => return None,
        };
        if let Some(position) = find_named(&inner.properties, name, hint) {
            return match &inner.properties[position].slot {
                Slot::Data(value) => Some(value.clone()),
                Slot::Accessor { .. } | Slot::Cell(_) => None,
            };
        }
        // Only a plain object has nothing of its own beyond its list.
        if inner.class != Class::Object {
            return None;
        }
        (name, inner.proto.clone())
    };
    let JsValue::Object(mut current) = proto else {
        return None;
    };
    for _ in 0..MAX_PROTO_CHAIN {
        let next = {
            let inner = current.0.borrow();
            if inner.class != Class::Object {
                return None;
            }
            if let Some(property) = inner
                .properties
                .iter()
                .find(|property| is_named(property, name))
            {
                return match &property.slot {
                    Slot::Data(value) => Some(value.clone()),
                    Slot::Accessor { .. } | Slot::Cell(_) => None,
                };
            }
            inner.proto.clone()
        };
        match next {
            JsValue::Object(next) => current = next,
            _ => return None,
        }
    }
    None
}

/// `object[key] = value` when it replaces an element of an array or the
/// value of an own writable data property of an ordinary object, a write
/// that runs no code and adds nothing. Gives `value` back when anything
/// else may happen: the caller then takes [`assign`].
pub(crate) fn set_data(
    object: &ObjectRef,
    key: DataKey<'_>,
    value: JsValue,
    hint: &PropertyHint,
) -> Result<(), JsValue> {
    let previous = {
        let mut inner = object.0.borrow_mut();
        let inner = &mut *inner;
        // A frozen array takes the long way, which refuses the write.
        if inner.frozen {
            return Err(value);
        }
        match (inner.class, key) {
            // These classes look at their own list first; namespaces, cells
            // and objects of built-in kinds have their own rules.
            (
                Class::Object | Class::Error | Class::Array | Class::Function,
                DataKey::Name(name),
            ) => {
                let Some(position) = find_named(&inner.properties, name, hint) else {
                    return Err(value);
                };
                match &mut inner.properties[position] {
                    Property {
                        slot: Slot::Data(slot),
                        writable: true,
                        ..
                    } => std::mem::replace(slot, value),
                    _ => return Err(value),
                }
            }
            // An array whose list could hold an index takes the long way.
            (Class::Array, DataKey::Index(index)) if inner.properties.is_empty() => {
                match inner.elements.get_mut(index as usize) {
                    Some(slot) => std::mem::replace(slot, value),
                    None => return Err(value),
                }
            }
            _ => return Err(value),
        }
    };
    drop(previous);
    Ok(())
}

/// The `arguments` object of a call with `values`: indexed properties,
/// `length` and, for a sloppy function, `callee`, as ordinary properties;
/// it is not mapped to the parameters (see `resolve.rs`).
pub(crate) fn new_arguments(
    values: Vec<JsValue>,
    callee: Option<JsValue>,
) -> Result<ObjectRef, Error> {
    // `Object.prototype`, the default of its class.
    let object = allocate(JsObject {
        class: Class::Internal(Internal::Arguments),
        callable: None,
        properties: Vec::new(),
        elements: Vec::new(),
        holey: false,
        frozen: false,
        proto: JsValue::Undefined,
        index: None,
    })?;
    let length = values.len();
    for (index, value) in values.into_iter().enumerate() {
        define_own(
            &object,
            &PropertyKey::Index(u32::try_from(index).unwrap_or(u32::MAX)),
            Definition::Data {
                value,
                enumerable: true,
                writable: true,
                configurable: true,
            },
        )?;
    }
    define_own(
        &object,
        &PropertyKey::from_name(Arc::from("length")),
        Definition::Data {
            value: JsValue::Number(length as f64),
            enumerable: false,
            writable: true,
            configurable: true,
        },
    )?;
    if let Some(callee) = callee {
        define_own(
            &object,
            &PropertyKey::from_name(Arc::from("callee")),
            Definition::Data {
                value: callee,
                enumerable: false,
                writable: true,
                configurable: true,
            },
        )?;
    }
    Ok(object)
}

/// The values of an `arguments` object, by index up to its `length`.
pub(crate) fn arguments_values(object: &ObjectRef) -> Result<Vec<JsValue>, Error> {
    let target = JsValue::Object(object.clone());
    let length = match get(&target, &PropertyKey::from_name(Arc::from("length")))? {
        JsValue::Number(number) if number >= 0.0 => number as usize,
        _ => 0,
    };
    let mut values = Vec::with_capacity(length.min(1 << 16));
    for index in 0..length {
        values.push(get(
            &target,
            &PropertyKey::Index(u32::try_from(index).unwrap_or(u32::MAX)),
        )?);
    }
    Ok(values)
}

/// The value a cell holds; `undefined` while it is in its dead zone.
fn cell_value(cell: &JsValue) -> JsValue {
    match cell {
        JsValue::Object(cell) => cell
            .0
            .borrow()
            .elements
            .first()
            .cloned()
            .unwrap_or(JsValue::Undefined),
        _ => JsValue::Undefined,
    }
}

/// Makes property `name` of `object` the variable that lives in `cell`, as
/// `var` and function declarations of a script do on the global object: a
/// data property, not configurable, whose value is the cell's. A data
/// property already there gives the variable its value, as a global
/// property assigned before the declaration does; an accessor there is
/// refused.
pub(crate) fn define_cell(object: &ObjectRef, name: &str, cell: &ObjectRef) -> Result<(), Error> {
    let key = Key::Name(Arc::from(name));
    let existing = object
        .0
        .borrow()
        .properties
        .iter()
        .find(|property| property.key == key)
        .map(|property| property.slot.clone());
    match existing {
        Some(Slot::Cell(JsValue::Object(current))) if current.ptr_eq(cell) => return Ok(()),
        Some(Slot::Data(value)) => cell_init(cell, value),
        Some(Slot::Accessor { .. }) => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!(
                    "declaring `{name}` over an accessor of the global object is not supported yet"
                ),
            ));
        }
        _ => {}
    }
    let previous = put_property(
        &mut object.0.borrow_mut().properties,
        Property {
            key,
            slot: Slot::Cell(JsValue::Object(cell.clone())),
            enumerable: true,
            writable: true,
            configurable: false,
        },
    );
    drop(previous);
    Ok(())
}

/// Defines an own property, as an object literal, `Object.defineProperty`
/// or a class does: a data property replaces whatever was there; a getter
/// or a setter alone keeps the other half of an existing accessor.
pub(crate) fn define_own(
    object: &ObjectRef,
    key: &PropertyKey,
    definition: Definition,
) -> Result<(), Error> {
    refuse_frozen(object)?;
    if let (Class::Array, PropertyKey::Index(_)) = (object.class(), key) {
        return match definition {
            Definition::Data { value, .. } => {
                set(&JsValue::Object(object.clone()), key, value, true)
            }
            _ => Err(Error::new(
                ErrorKind::Unsupported,
                "accessors on array elements are not supported",
            )),
        };
    }
    let name = key.name();
    refuse_protocol(object.class(), &name)?;
    let previous = {
        let mut inner = object.0.borrow_mut();
        let existing = inner
            .properties
            .iter()
            .find(|property| property.key == name)
            .map(|property| property.slot.clone());
        let property = match (definition, existing.clone()) {
            // A variable of the script stays linked to its property.
            (
                Definition::Data {
                    value,
                    enumerable,
                    writable,
                    configurable,
                },
                Some(Slot::Cell(JsValue::Object(cell))),
            ) => {
                cell_init(&cell, value);
                Property {
                    key: name,
                    slot: Slot::Cell(JsValue::Object(cell)),
                    enumerable,
                    writable,
                    configurable,
                }
            }
            (Definition::Accessor { .. }, Some(Slot::Cell(_))) => {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "making a global variable an accessor is not supported yet",
                ));
            }
            (
                Definition::Data {
                    value,
                    enumerable,
                    writable,
                    configurable,
                },
                _,
            ) => Property {
                key: name,
                slot: Slot::Data(value),
                enumerable,
                writable,
                configurable,
            },
            (
                Definition::Accessor {
                    get,
                    set,
                    enumerable,
                    configurable,
                },
                _,
            ) => {
                let (old_get, old_set) = match existing {
                    Some(Slot::Accessor { get, set }) => (get, set),
                    _ => (JsValue::Undefined, JsValue::Undefined),
                };
                Property {
                    key: name,
                    slot: Slot::Accessor {
                        get: get.unwrap_or(old_get),
                        set: set.unwrap_or(old_set),
                    },
                    enumerable,
                    writable: false,
                    configurable,
                }
            }
        };
        put_property(&mut inner.properties, property)
    };
    drop(previous);
    Ok(())
}

/// Defines what a property of an object literal defines.
pub(crate) fn define_literal(
    object: &ObjectRef,
    key: &PropertyKey,
    kind: crate::ast::PropKind,
    value: JsValue,
) -> Result<(), Error> {
    use crate::ast::PropKind;
    let accessor = |get, set| Definition::Accessor {
        get,
        set,
        enumerable: true,
        configurable: true,
    };
    match kind {
        PropKind::Data => define_own(object, key, Definition::data(value)),
        PropKind::Getter => define_own(object, key, accessor(Some(value), None)),
        PropKind::Setter => define_own(object, key, accessor(None, Some(value))),
        PropKind::Proto => {
            if matches!(value, JsValue::Null) || value.as_object().is_some() {
                set_prototype(object, &value)?;
            }
            Ok(())
        }
        PropKind::Spread | PropKind::CoverInit => Err(Error::new(
            ErrorKind::Internal,
            "a spread defined as a property",
        )),
    }
}

/// A property to define.
#[derive(Clone)]
pub(crate) enum Definition {
    Data {
        value: JsValue,
        enumerable: bool,
        writable: bool,
        configurable: bool,
    },
    /// `None` keeps the existing half of an accessor.
    Accessor {
        get: Option<JsValue>,
        set: Option<JsValue>,
        enumerable: bool,
        configurable: bool,
    },
}

impl Definition {
    /// A plain data property: enumerable, writable and configurable.
    pub(crate) fn data(value: JsValue) -> Self {
        Self::Data {
            value,
            enumerable: true,
            writable: true,
            configurable: true,
        }
    }
}

/// What `util.inspect` writes before an object whose prototype is not the
/// default: `[Object: null prototype]`, or the name of the constructor
/// found up the chain.
pub(crate) fn inspect_prefix(object: &ObjectRef) -> Option<String> {
    match constructor_name(object) {
        Ok(None) => Some("[Object: null prototype]".to_owned()),
        Ok(Some(name)) if &*name == "Object" => None,
        Ok(Some(name)) if &*name == "Array" && object.class() == Class::Array => None,
        Ok(Some(name)) => Some(name.to_string()),
        Err(_) => None,
    }
}

/// The own symbol keys of an object, in the order they were added; only
/// the enumerable ones when `enumerable_only` is set.
pub(crate) fn own_symbols(object: &ObjectRef, enumerable_only: bool) -> Vec<Symbol> {
    object
        .0
        .borrow()
        .properties
        .iter()
        .filter(|property| property.enumerable || !enumerable_only)
        .filter_map(|property| match &property.key {
            Key::Symbol(symbol) => Some(symbol.clone()),
            Key::Name(_) => None,
        })
        .collect()
}

/// Refuses to list the own symbol keys of a built-in object that has some
/// the engine does not provide yet: `Array.prototype[Symbol.iterator]`,
/// `Map[Symbol.species]`, `arguments[Symbol.iterator]`...
pub(crate) fn refuse_builtin_symbols(object: &ObjectRef) -> Result<(), Error> {
    let inner = object.0.borrow();
    let refused = match (inner.class, &inner.callable) {
        (Class::Namespace(global), _) => !builtins::has_no_symbols(global),
        (Class::Function, Some(Callable::Builtin(builtin))) => matches!(
            builtin,
            Builtin::ArrayConstructor
                | Builtin::MapConstructor
                | Builtin::SetConstructor
                | Builtin::PromiseConstructor
                | Builtin::RegExpConstructor
        ),
        (Class::Internal(Internal::Arguments), _) => true,
        _ => crate::host::is_prototype(object),
    };
    if refused {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "the symbol keys of a built-in object are not supported yet",
        ));
    }
    Ok(())
}

/// The getter and setter of an own accessor property, for rendering.
pub(crate) fn own_accessor(object: &ObjectRef, name: &str) -> Option<(bool, bool)> {
    own_accessor_of(object, &Key::Name(Arc::from(name)))
}

/// The getter and setter of an own accessor property under `key`.
pub(crate) fn own_accessor_of(object: &ObjectRef, key: &Key) -> Option<(bool, bool)> {
    object
        .0
        .borrow()
        .properties
        .iter()
        .find(|property| property.key == *key)
        .and_then(|property| match &property.slot {
            Slot::Accessor { get, set } => Some((
                !matches!(get, JsValue::Undefined),
                !matches!(set, JsValue::Undefined),
            )),
            Slot::Data(_) | Slot::Cell(_) => None,
        })
}

/// The string a plain object or an array converts to: `[object Object]`, or
/// the elements joined with commas. A nested array already being joined
/// converts to an empty string, as in JavaScript engines.
pub(crate) fn object_to_string(object: &ObjectRef) -> Result<Arc<str>, Error> {
    match object_to_string_value(object)? {
        JsValue::String(text) => Ok(text),
        _ => Err(value::ill_formed_unsupported()),
    }
}

/// [`object_to_string`] as a string value in either form: an array may
/// hold strings with lone surrogates.
pub(crate) fn object_to_string_value(object: &ObjectRef) -> Result<JsValue, Error> {
    let mut text = Joined::new();
    let mut active = Vec::new();
    append_object(object, &mut text, &mut active, &JsValue::string(","))?;
    Ok(text.finish())
}

/// A string being built by joining parts: UTF-8 while every part is
/// well-formed, UTF-16 code units from the first part with a lone
/// surrogate on.
pub(crate) enum Joined {
    Text(String),
    /// The units, and an upper bound of their length in the sense of
    /// [`MAX_STRING_LENGTH`] (halves that pair across parts take less).
    Units(Vec<u16>, usize),
}

impl Joined {
    pub(crate) fn new() -> Self {
        Self::Text(String::new())
    }

    pub(crate) fn push_str(&mut self, part: &str) {
        match self {
            Self::Text(text) => text.push_str(part),
            Self::Units(units, bytes) => {
                units.extend(part.encode_utf16());
                *bytes += part.len();
            }
        }
    }

    /// Appends a string in either form, or another value as
    /// [`value::to_js_string`] converts it.
    pub(crate) fn push_value(&mut self, part: &JsValue) -> Result<(), Error> {
        match part {
            JsValue::String(text) => self.push_str(text),
            JsValue::IllFormed(part) => {
                if let Self::Text(text) = self {
                    *self = Self::Units(text.encode_utf16().collect(), text.len());
                }
                if let Self::Units(units, bytes) = self {
                    units.extend_from_slice(part);
                    *bytes += value::wtf8_length(part);
                }
            }
            other => self.push_str(&value::to_js_string(other)?),
        }
        Ok(())
    }

    /// The length so far, in the sense of [`MAX_STRING_LENGTH`].
    pub(crate) fn bytes(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Units(_, bytes) => *bytes,
        }
    }

    pub(crate) fn finish(self) -> JsValue {
        match self {
            Self::Text(text) => JsValue::String(Arc::from(text)),
            Self::Units(units, _) => value::from_units(&units),
        }
    }
}

/// Whether converting `value` to a primitive would run the script's code:
/// an object whose chain defines `toString` or `valueOf`, or an array that
/// holds one.
pub(crate) fn needs_script(value: &JsValue) -> bool {
    let (JsValue::Object(object) | JsValue::Function(object)) = value else {
        return false;
    };
    let mut seen = Vec::new();
    needs_script_in(object, &mut seen)
}

fn needs_script_in(object: &ObjectRef, seen: &mut Vec<usize>) -> bool {
    if seen.contains(&object.address()) || seen.len() >= MAX_NESTING {
        return false;
    }
    if matches!(refuse_user_conversion(object), Err(error) if error.kind() == ErrorKind::Unsupported)
    {
        return true;
    }
    if object.class() != Class::Array {
        return false;
    }
    seen.push(object.address());
    let elements = object.0.borrow().elements.clone();
    let found = elements.iter().any(|element| match element {
        JsValue::Object(inner) | JsValue::Function(inner) => needs_script_in(inner, seen),
        _ => false,
    });
    seen.pop();
    found
}

/// Starts joining `array` through the script's conversions: `false` when
/// it is already being joined.
pub(crate) fn enter_join(array: &ObjectRef) -> bool {
    HEAP.with(|heap| {
        let mut joining = heap.joining.borrow_mut();
        if joining.contains(&array.address()) {
            return false;
        }
        joining.push(array.address());
        true
    })
}

pub(crate) fn leave_join(array: &ObjectRef) {
    HEAP.with(|heap| {
        let mut joining = heap.joining.borrow_mut();
        if let Some(position) = joining
            .iter()
            .rposition(|address| *address == array.address())
        {
            joining.remove(position);
        }
    });
}

/// The `toString` a conversion would call.
enum Conversion {
    /// The one of the object's class.
    Class,
    /// `Error.prototype.toString`.
    Error,
    /// `RegExp.prototype.toString`.
    RegExp,
}

/// Converting an object that defines its own `toString` or `valueOf`, or
/// inherits one from an object of the script, would call it: refused, so
/// that conversions stay free of script code.
fn refuse_user_conversion(object: &ObjectRef) -> Result<Conversion, Error> {
    let mut current = object.clone();
    for _ in 0..MAX_PROTO_CHAIN {
        let (defines, proto, class) = {
            let inner = current.0.borrow();
            let defines = inner
                .properties
                .iter()
                .any(|property| property.key.is("toString") || property.key.is("valueOf"));
            (defines, inner.proto.clone(), inner.class)
        };
        if defines {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "converting an object with its own `toString` or `valueOf` is not supported yet",
            ));
        }
        if let Class::Namespace(global) = class
            && builtins::ErrorType::of_prototype(global).is_some()
        {
            return Ok(Conversion::Error);
        }
        if class == Class::Namespace(Global::RegExpPrototype) {
            return Ok(Conversion::RegExp);
        }
        // `Date.prototype[Symbol.toPrimitive]` calls `toString` or
        // `valueOf` by the hint, which only `convert` knows: a date
        // converts through the script's path.
        if class == Class::Namespace(Global::DatePrototype) {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "converting a Date here is not supported yet",
            ));
        }
        // `Symbol.prototype[Symbol.toPrimitive]` throws for a `this` that
        // is not a symbol, whatever the hint.
        if class == Class::Namespace(Global::SymbolPrototype) {
            return Err(builtins::symbol::to_primitive_error());
        }
        match proto {
            JsValue::Object(next) | JsValue::Function(next) => current = next,
            // No `Object.prototype` at the end: no `toString` to call.
            JsValue::Null => {
                return Err(type_error(
                    "Cannot convert object to primitive value".to_owned(),
                ));
            }
            _ => return Ok(Conversion::Class),
        }
    }
    Err(chain_too_long())
}

/// `Error.prototype.toString` on `object`, whose `name` and `message` must
/// not be getters.
pub(crate) fn error_to_string(object: &ObjectRef) -> Result<Arc<str>, Error> {
    let value = JsValue::Object(object.clone());
    let mut parts = Vec::with_capacity(2);
    for name in ["name", "message"] {
        match lookup(&value, &PropertyKey::Name(Arc::from(name)))? {
            Found::Value(part) => parts.push(part),
            Found::Getter(_) => {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "converting an error whose name or message is a getter is not supported yet",
                ));
            }
        }
    }
    builtins::error_join(&parts[0], &parts[1])
}

/// What converting a function to a primitive gives: its source text.
pub(crate) fn function_to_primitive(function: &ObjectRef) -> Result<Arc<str>, Error> {
    match refuse_user_conversion(function)? {
        Conversion::Error => error_to_string(function),
        Conversion::RegExp => builtins::regexp_to_display(&JsValue::Function(function.clone())),
        Conversion::Class => Ok(function_source(function)),
    }
}

/// `Array.prototype.join`: the elements joined with `separator`; nested
/// arrays join with commas.
pub(crate) fn array_join(object: &ObjectRef, separator: &JsValue) -> Result<JsValue, Error> {
    let mut text = Joined::new();
    let mut active = Vec::new();
    append_object(object, &mut text, &mut active, separator)?;
    Ok(text.finish())
}

/// Appends what `object` converts to; `separator` is a string in either
/// form.
fn append_object(
    object: &ObjectRef,
    text: &mut Joined,
    active: &mut Vec<usize>,
    separator: &JsValue,
) -> Result<(), Error> {
    match refuse_user_conversion(object)? {
        Conversion::Error => {
            text.push_str(&error_to_string(object)?);
            return check_joined(text);
        }
        Conversion::RegExp => {
            text.push_str(&builtins::regexp_to_display(&JsValue::Object(
                object.clone(),
            ))?);
            return check_joined(text);
        }
        Conversion::Class => {}
    }
    if matches!(object.class(), Class::Object | Class::Internal(_))
        && let Some(tag) = string_tag(object)
    {
        text.push_str("[object ");
        text.push_str(&tag);
        text.push_str("]");
        return check_joined(text);
    }
    match object.class() {
        Class::Object | Class::Error | Class::Function | Class::Cell => {
            text.push_str("[object Object]");
            return check_joined(text);
        }
        Class::Internal(kind) => {
            text.push_str("[object ");
            text.push_str(kind.tag());
            text.push_str("]");
            return check_joined(text);
        }
        Class::Namespace(global) => {
            text.push_str("[object ");
            text.push_str(global.tag());
            text.push_str("]");
            return check_joined(text);
        }
        Class::Array => {}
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
            text.push_value(separator)?;
        }
        match element {
            JsValue::Undefined | JsValue::Null => {}
            JsValue::Object(inner) => append_object(inner, text, active, &JsValue::string(","))?,
            other => text.push_value(other)?,
        }
        check_joined(text)?;
    }
    active.pop();
    Ok(())
}

fn check_joined(text: &Joined) -> Result<(), Error> {
    if text.bytes() > MAX_STRING_LENGTH {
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
        JsValue::IllFormed(units) => value::debug_units(text, units),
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
    // Only an array's elements are properties: those of a map or an error
    // are internal state.
    let (class, properties, elements) = {
        let inner = object.0.borrow();
        // Only an array's elements are values; other objects keep hidden
        // state there (a promise's, an error's stack).
        let elements = if inner.class == Class::Array {
            inner.elements.clone()
        } else {
            Vec::new()
        };
        (inner.class, inner.properties.clone(), elements)
    };
    let (open, close) = match class {
        Class::Array => ('[', ']'),
        Class::Object
        | Class::Error
        | Class::Internal(_)
        | Class::Function
        | Class::Cell
        | Class::Namespace(_) => ('{', '}'),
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
    for property in properties.iter().filter(|property| property.enumerable) {
        let Some(name) = property.key.as_name() else {
            continue;
        };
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
        match &property.slot {
            Slot::Data(value) => render_value(value, text, active),
            Slot::Cell(cell) => render_value(&cell_value(cell), text, active),
            Slot::Accessor { get, set } => text.push_str(
                match (
                    matches!(get, JsValue::Undefined),
                    matches!(set, JsValue::Undefined),
                ) {
                    (false, false) => "[Getter/Setter]",
                    (false, true) => "[Getter]",
                    _ => "[Setter]",
                },
            ),
        }
    }
    text.push(close);
    active.pop();
}
