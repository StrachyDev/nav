// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A realm: the classic scripts of a page, run one after the other on one
//! heap, as a browser runs its `<script>` elements, each followed by the
//! microtasks it queued.
//!
//! The outermost declarations of each script are global: each lives in a
//! cell listed here by name, that the script's own code uses as a
//! variable shared with closures, and that later scripts, and functions
//! of earlier ones, look up by name when they run. A script is compiled
//! for an open world (`resolve_open`): another script may change any of
//! its globals, so they have any type, and its functions are reached
//! through their cells.
//!
//! The realm has a global object: the host's window, or a plain object.
//! It has the engine's globals and `globalThis`; a `var` or function
//! declared at the top level is its property, sharing the variable's
//! cell; a name nobody declares is looked up on it, and assigned on it
//! outside strict mode; `this` at the top level is it.
//!
//! Timers run on a virtual clock that [`Realm::advance`] moves: each due
//! timer is a task, followed by the microtasks it queued, in the order the
//! HTML standard gives (by due time, then by creation); the tasks the host
//! queues ([`crate::HostContext::queue_task`]) are due when queued, and
//! take their turn among the timers by the same order. `Date.now()` is the
//! system's time when the realm started plus that clock. Local time is
//! computed in the realm's time zone, UTC unless [`Realm::set_time_zone`]
//! gives another.
//!
//! A realm runs on a thread of its own, since the heap belongs to a thread:
//! [`Realm`] sends it each script and gets back the result.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, mpsc};

use crate::ast::{DeclarationKind, RealmDeclaration, Script};
use crate::builtins::Invoke;
use crate::heap::{self, MemoryStats, ObjectRef, PropertyKey};
use crate::host::{HostTask, LocalTask};
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind, Limits, Value, ir};

struct Binding {
    cell: ObjectRef,
    kind: DeclarationKind,
}

thread_local! {
    /// The global object of the realm of this thread.
    static GLOBAL: RefCell<Option<ObjectRef>> = const { RefCell::new(None) };
    /// The globals of the realm of this thread, by name.
    static BINDINGS: RefCell<HashMap<Arc<str>, Binding>> = RefCell::new(HashMap::new());
    /// Its clock and timers.
    static CLOCK: RefCell<Clock> = RefCell::new(Clock::default());
}

/// A timer waiting for its time.
struct Timer {
    id: i32,
    due: f64,
    /// Creation order, which breaks ties between equal due times.
    sequence: u64,
    callback: JsValue,
    args: Vec<JsValue>,
    /// The timeout of `setInterval`, before clamping.
    interval: Option<i32>,
    /// The timer nesting level of the task that runs it.
    nesting: u32,
}

/// The timer task running, if any.
struct Running {
    id: i32,
    nesting: u32,
    cleared: bool,
}

#[derive(Default)]
struct Clock {
    /// Milliseconds since the realm started.
    now: f64,
    /// The system's time when the realm started, in whole milliseconds
    /// since the epoch; `None` on a thread that runs no realm.
    origin: Option<f64>,
    /// The last id given; ids start at 1.
    last_id: i32,
    /// Creation order of timers and tasks, which breaks ties between equal
    /// due times.
    sequence: u64,
    timers: Vec<Timer>,
    /// The tasks the host queued, due when queued.
    tasks: Vec<Queued>,
    /// The tasks the host queued to come once the current task ends.
    later: Vec<LocalTask>,
    running: Option<Running>,
}

/// The most tasks [`Realm::advance`] runs at one instant of the clock
/// before it stops: tasks of the host may queue each other without end at
/// one instant, where timers that do so move the clock (by the nesting
/// clamp of the HTML standard).
const MAX_TASKS_AT_ONE_INSTANT: usize = 10_000;

/// A task the host queued.
struct Queued {
    due: f64,
    sequence: u64,
    task: LocalTask,
}

/// What runs next: a timer, or a task of the host.
enum Work {
    Timer(Timer),
    Host(LocalTask),
}

/// Queues `task` of the host, due now, after what is due already.
pub(crate) fn queue_task(task: LocalTask) {
    CLOCK.with(|clock| {
        let mut clock = clock.borrow_mut();
        clock.sequence += 1;
        let (due, sequence) = (clock.now, clock.sequence);
        clock.tasks.push(Queued {
            due,
            sequence,
            task,
        });
    });
}

/// Keeps `task` of the host until the current task ends, to queue it then.
pub(crate) fn queue_task_later(task: LocalTask) {
    CLOCK.with(|clock| clock.borrow_mut().later.push(task));
}

/// At the end of a task: queues the tasks kept for then, due now, in the
/// order they came.
fn flush_later() {
    CLOCK.with(|clock| {
        let mut clock = clock.borrow_mut();
        let later = std::mem::take(&mut clock.later);
        for task in later {
            clock.sequence += 1;
            let (due, sequence) = (clock.now, clock.sequence);
            clock.tasks.push(Queued {
                due,
                sequence,
                task,
            });
        }
    });
}

/// The timer initialization steps of the HTML standard: the timeout is at
/// least 0, and at least 4 once timers have nested more than 5 deep.
fn schedule(
    clock: &mut Clock,
    id: i32,
    callback: JsValue,
    timeout: i32,
    args: Vec<JsValue>,
    interval: bool,
) {
    let nesting = clock.running.as_ref().map_or(0, |running| running.nesting);
    let mut delay = timeout.max(0);
    if nesting > 5 && delay < 4 {
        delay = 4;
    }
    clock.sequence += 1;
    clock.timers.push(Timer {
        id,
        due: clock.now + f64::from(delay),
        sequence: clock.sequence,
        callback,
        args,
        interval: interval.then_some(timeout),
        nesting: nesting + 1,
    });
}

/// The realm's clock: milliseconds since it started.
pub(crate) fn now() -> f64 {
    CLOCK.with(|clock| clock.borrow().now)
}

/// The system's time when the realm started, in whole milliseconds since
/// the epoch: where its clock starts. `None` outside a realm.
pub(crate) fn origin() -> Option<f64> {
    CLOCK.with(|clock| clock.borrow().origin)
}

/// The time of the realm's clock in milliseconds since the epoch, what
/// `Date.now()` reads: the system's time when the realm started plus its
/// virtual clock, so that dates and timers agree. `None` outside a realm.
pub(crate) fn wall_clock() -> Option<f64> {
    CLOCK.with(|clock| {
        let clock = clock.borrow();
        clock.origin.map(|origin| origin + clock.now)
    })
}

/// `setTimeout` or `setInterval`: the new timer's id.
pub(crate) fn add_timer(
    callback: JsValue,
    timeout: i32,
    args: Vec<JsValue>,
    interval: bool,
) -> Result<i32, Error> {
    CLOCK.with(|clock| {
        let mut clock = clock.borrow_mut();
        let Some(id) = clock.last_id.checked_add(1) else {
            return Err(Error::new(
                ErrorKind::Limit,
                "the realm made too many timers",
            ));
        };
        clock.last_id = id;
        schedule(&mut clock, id, callback, timeout, args, interval);
        Ok(id)
    })
}

/// `clearTimeout` or `clearInterval`, which may name either kind.
pub(crate) fn clear_timer(id: i32) {
    let removed = CLOCK.with(|clock| {
        let mut clock = clock.borrow_mut();
        if let Some(running) = &mut clock.running
            && running.id == id
        {
            running.cleared = true;
        }
        let place = clock.timers.iter().position(|timer| timer.id == id);
        place.map(|place| clock.timers.swap_remove(place))
    });
    drop(removed);
}

/// The next timer or task due by `until`, by due time then creation,
/// taken from its list, with the clock moved to its time. A task of the
/// host runs outside any timer: the timers it makes start a nesting.
fn next_work(until: f64) -> Option<Work> {
    CLOCK.with(|clock| {
        let mut clock = clock.borrow_mut();
        let timer = clock
            .timers
            .iter()
            .enumerate()
            .filter(|(_, timer)| timer.due <= until)
            .min_by(|(_, a), (_, b)| a.due.total_cmp(&b.due).then(a.sequence.cmp(&b.sequence)))
            .map(|(place, timer)| (place, timer.due, timer.sequence));
        let task = clock
            .tasks
            .iter()
            .enumerate()
            .filter(|(_, task)| task.due <= until)
            .min_by(|(_, a), (_, b)| a.due.total_cmp(&b.due).then(a.sequence.cmp(&b.sequence)))
            .map(|(place, task)| (place, task.due, task.sequence));
        let host_first = match (timer, task) {
            (None, None) => return None,
            (Some(_), None) => false,
            (None, Some(_)) => true,
            (Some((_, timer_due, timer_sequence)), Some((_, task_due, task_sequence))) => task_due
                .total_cmp(&timer_due)
                .then(task_sequence.cmp(&timer_sequence))
                .is_lt(),
        };
        if host_first {
            let (place, _, _) = task?;
            let queued = clock.tasks.remove(place);
            clock.now = clock.now.max(queued.due);
            clock.running = None;
            return Some(Work::Host(queued.task));
        }
        let (place, _, _) = timer?;
        let timer = clock.timers.swap_remove(place);
        clock.now = clock.now.max(timer.due);
        clock.running = Some(Running {
            id: timer.id,
            nesting: timer.nesting,
            cleared: false,
        });
        Some(Work::Timer(timer))
    })
}

/// After a timer's task: an interval not cleared is scheduled again.
fn finish_timer(timer: Timer) {
    let Timer {
        id,
        callback,
        args,
        interval,
        ..
    } = timer;
    let dropped = CLOCK.with(|clock| {
        let mut clock = clock.borrow_mut();
        let cleared = clock
            .running
            .as_ref()
            .is_some_and(|running| running.cleared);
        let dropped = match interval {
            Some(timeout) if !cleared => {
                schedule(&mut clock, id, callback, timeout, args, true);
                None
            }
            _ => Some((callback, args)),
        };
        clock.running = None;
        dropped
    });
    drop(dropped);
}

fn not_defined(name: &str) -> Error {
    Error::new(
        ErrorKind::Uncaught,
        format!("ReferenceError: {name} is not defined"),
    )
}

fn binding(name: &str) -> Option<(ObjectRef, DeclarationKind)> {
    BINDINGS.with(|bindings| {
        bindings
            .borrow()
            .get(name)
            .map(|binding| (binding.cell.clone(), binding.kind))
    })
}

/// Reads global `name`. One still in its dead zone, because its script
/// failed before its declaration ran, reads as not defined, as in V8.
/// The global object of the realm of this thread, once it has one.
pub(crate) fn global_object() -> Option<ObjectRef> {
    GLOBAL.with(|global| global.borrow().clone())
}

fn global_key(name: &str) -> PropertyKey {
    PropertyKey::from_name(Arc::from(name))
}

/// Whether the global object, or what it inherits from, has `name`.
fn global_has(name: &str) -> Result<Option<ObjectRef>, Error> {
    let Some(global) = global_object() else {
        return Ok(None);
    };
    let found = heap::has_in(&JsValue::string(name), &JsValue::Object(global.clone()))?;
    Ok(found.then_some(global))
}

/// Globals of Node.js that browsers, and Node.js's `vm` contexts, lack:
/// in a realm they are simply not defined.
const NODE_ONLY: &[&str] = &[
    "global",
    "process",
    "require",
    "module",
    "exports",
    "Buffer",
    "define",
    "arguments",
];

/// The globals of the ECMAScript standard the engine does not provide yet:
/// every global object has them, Node.js's `vm` contexts included.
const STANDARD_MISSING: &[&str] = &[
    "ArrayBuffer",
    "Atomics",
    "BigInt",
    "BigInt64Array",
    "BigUint64Array",
    "DataView",
    "FinalizationRegistry",
    "Float32Array",
    "Float64Array",
    "Int16Array",
    "Int32Array",
    "Int8Array",
    "Intl",
    "Proxy",
    "Reflect",
    "SharedArrayBuffer",
    "Uint16Array",
    "Uint32Array",
    "Uint8Array",
    "Uint8ClampedArray",
    "WeakMap",
    "WeakRef",
    "WeakSet",
    "decodeURI",
    "decodeURIComponent",
    "encodeURI",
    "encodeURIComponent",
    "escape",
    "eval",
    "unescape",
    "Iterator",
];

/// Whether a missing `name` is refused rather than not defined.
fn refused(name: &str) -> bool {
    crate::parser::UNSUPPORTED_GLOBALS.contains(&name) && !NODE_ONLY.contains(&name)
}

/// A name nobody declared: an error, or a refusal for a global browsers
/// have that the engine does not provide yet.
fn missing(name: &str) -> Error {
    if refused(name) {
        Error::new(
            ErrorKind::Unsupported,
            format!("the global `{name}` is not supported yet"),
        )
    } else {
        not_defined(name)
    }
}

/// Reads global `name`: a declaration of a script, then a property of the
/// global object. One still in its dead zone, because its script failed
/// before its declaration ran, reads as not defined, as in V8.
pub(crate) fn get(invoke: &mut dyn Invoke, name: &str) -> Result<JsValue, Error> {
    if let Some((cell, _)) = binding(name) {
        return heap::cell_get(&cell, name).map_err(|_| not_defined(name));
    }
    match global_has(name)? {
        Some(global) => crate::builtins::get(invoke, &JsValue::Object(global), &global_key(name)),
        None => Err(missing(name)),
    }
}

/// `typeof name`: `"undefined"` when nobody declared it.
pub(crate) fn type_of(invoke: &mut dyn Invoke, name: &str) -> Result<JsValue, Error> {
    if binding(name).is_some() || global_has(name)?.is_some() {
        return Ok(JsValue::string(value::type_of(&get(invoke, name)?)));
    }
    if refused(name) {
        return Err(missing(name));
    }
    Ok(JsValue::string("undefined"))
}

/// Assigns global `name`: a declaration of a script, a property of the
/// global object, or, outside strict mode, a new property of it.
pub(crate) fn set(
    invoke: &mut dyn Invoke,
    name: &str,
    value: JsValue,
    strict: bool,
) -> Result<(), Error> {
    match binding(name) {
        Some((_, DeclarationKind::Const)) => {
            return Err(Error::new(
                ErrorKind::Uncaught,
                "TypeError: Assignment to constant variable.",
            ));
        }
        Some((_, DeclarationKind::Host)) => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!("assigning `{name}`, a global of the host, is not supported yet"),
            ));
        }
        Some((cell, _)) => return heap::cell_set(&cell, value, name),
        None => {}
    }
    // The engine reads its own globals statically: replacing one would not
    // be seen.
    if crate::builtins::Global::from_name(name).is_some() {
        return Err(Error::new(
            ErrorKind::Unsupported,
            format!("replacing the global `{name}` of the engine is not supported yet"),
        ));
    }
    let global = match global_has(name)? {
        Some(global) => global,
        None if strict || global_object().is_none() => return Err(missing(name)),
        None => match global_object() {
            Some(global) => global,
            None => return Err(missing(name)),
        },
    };
    crate::builtins::set(
        invoke,
        &JsValue::Object(global),
        &global_key(name),
        value,
        strict,
    )
}

/// The engine's globals, which the global object also has as properties.
const ENGINE_GLOBALS: &[&str] = &[
    "Math",
    "JSON",
    "console",
    "Object",
    "Function",
    "Array",
    "String",
    "Number",
    "Boolean",
    "parseInt",
    "parseFloat",
    "isNaN",
    "isFinite",
    "Error",
    "TypeError",
    "RangeError",
    "SyntaxError",
    "ReferenceError",
    "EvalError",
    "URIError",
    "AggregateError",
    "Promise",
    "queueMicrotask",
    "Map",
    "Set",
    "RegExp",
    "Symbol",
    "Date",
    "setTimeout",
    "setInterval",
    "clearTimeout",
    "clearInterval",
];

/// Makes the global object: the host's, or a plain object, with the
/// engine's globals and `globalThis` as properties, not enumerable.
fn make_global(
    host_global: Option<ObjectRef>,
    interfaces: Vec<(&'static str, JsValue)>,
    refused: Vec<&'static str>,
) -> Result<(), Error> {
    let browser = host_global.is_some();
    let global = match host_global {
        Some(global) => global,
        None => heap::new_object(Vec::new())?,
    };
    for &name in ENGINE_GLOBALS {
        if let Some(builtin) = crate::builtins::Global::from_name(name) {
            heap::define_own(
                &global,
                &global_key(name),
                heap::Definition::Data {
                    value: heap::global(builtin)?,
                    enumerable: false,
                    writable: true,
                    configurable: true,
                },
            )?;
        }
    }
    heap::define_own(
        &global,
        &global_key("globalThis"),
        heap::Definition::Data {
            value: JsValue::Object(global.clone()),
            enumerable: false,
            writable: true,
            configurable: true,
        },
    )?;
    // The interface objects of the host, as Web IDL defines them.
    for (name, value) in interfaces {
        heap::define_own(
            &global,
            &global_key(name),
            heap::Definition::Data {
                value,
                enumerable: false,
                writable: true,
                configurable: true,
            },
        )?;
    }
    // The globals the engine lacks are accessors that refuse, rather than
    // properties that read `undefined`: the standard's always, and in a
    // window those of browsers its class does not declare, and those the
    // host names.
    let missing: Vec<&str> = if browser {
        crate::parser::UNSUPPORTED_GLOBALS
            .iter()
            .copied()
            .filter(|name| !NODE_ONLY.contains(name))
            .chain(refused)
            .filter(|name| !matches!(*name, "undefined" | "NaN" | "Infinity"))
            .collect()
    } else {
        STANDARD_MISSING.iter().copied().chain(refused).collect()
    };
    for name in missing {
        if heap::has_in(&JsValue::string(name), &JsValue::Object(global.clone()))? {
            continue;
        }
        let refuse = crate::builtins::promise::hidden_function(
            crate::builtins::Builtin::RefusedGlobal,
            JsValue::string(name),
            0,
        )?;
        heap::define_own(
            &global,
            &global_key(name),
            heap::Definition::Accessor {
                get: Some(refuse.clone()),
                set: Some(refuse),
                enumerable: false,
                configurable: true,
            },
        )?;
    }
    GLOBAL.with(|slot| *slot.borrow_mut() = Some(global));
    Ok(())
}

/// `GlobalDeclarationInstantiation`: checks that the declarations of a new
/// script do not clash with the realm's, then gives each its cell, a new
/// one or, for a `var` or a function declared again, the one it had. A
/// clash throws before anything is declared.
fn instantiate(declarations: &[RealmDeclaration]) -> Result<Vec<(usize, ObjectRef)>, Error> {
    for declaration in declarations {
        if let Some((_, DeclarationKind::Host)) = binding(&declaration.name) {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!(
                    "declaring `{}`, a global of the host, is not supported yet",
                    declaration.name
                ),
            ));
        }
        // A `var` or a function over an interface object would change its
        // property; a lexical declaration shadows it, as in browsers.
        if !declaration.kind.is_lexical() && crate::host::is_interface_name(&declaration.name) {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!(
                    "declaring `{}`, an interface of the host, with `var` or `function` is not supported yet",
                    declaration.name
                ),
            ));
        }
        let clash = match binding(&declaration.name) {
            Some((_, existing)) => existing.is_lexical() || declaration.kind.is_lexical(),
            None => false,
        };
        if clash {
            return Err(Error::new(
                ErrorKind::Uncaught,
                format!(
                    "SyntaxError: Identifier '{}' has already been declared",
                    declaration.name
                ),
            ));
        }
    }
    let mut cells = Vec::with_capacity(declarations.len());
    for declaration in declarations {
        let cell = match binding(&declaration.name) {
            Some((cell, _)) => cell,
            None => {
                let initial = (!declaration.kind.is_lexical()).then_some(JsValue::Undefined);
                heap::new_cell(initial)?
            }
        };
        if matches!(
            declaration.kind,
            DeclarationKind::Var | DeclarationKind::Function
        ) && let Some(global) = global_object()
        {
            heap::define_cell(&global, &declaration.name, &cell)?;
        }
        BINDINGS.with(|bindings| {
            bindings.borrow_mut().insert(
                Arc::clone(&declaration.name),
                Binding {
                    cell: cell.clone(),
                    kind: declaration.kind,
                },
            );
        });
        cells.push((declaration.local, cell));
    }
    Ok(cells)
}

/// Installs the host: its classes, then its globals, as bindings scripts
/// may read but not declare or assign.
fn install_host(host: std::rc::Rc<dyn crate::Host>) -> Result<(), Error> {
    let setup = crate::host::install(host)?;
    make_global(setup.global, setup.interfaces, setup.refused)?;
    for (name, value) in setup.globals {
        let cell = heap::new_cell(Some(value))?;
        BINDINGS.with(|bindings| {
            bindings.borrow_mut().insert(
                Arc::from(name),
                Binding {
                    cell,
                    kind: DeclarationKind::Host,
                },
            );
        });
    }
    Ok(())
}

/// Which interpreter runs the scripts of a realm.
enum Engine {
    /// The typed interpreter, with every specialisation of every script in
    /// one table.
    Typed {
        specs: Vec<ir::Spec>,
        functions: usize,
    },
    /// The reference interpreter, over the scripts' syntax trees.
    Reference { scripts: Vec<Script> },
}

impl Engine {
    /// Runs the timers due within `ms` milliseconds, each a task followed by
    /// its microtasks, and moves the clock on by `ms`.
    fn advance(&mut self, ms: f64, limits: Limits) -> Vec<(Result<Value, Error>, Vec<String>)> {
        let until = CLOCK.with(|clock| clock.borrow().now) + ms.max(0.0);
        let mut tasks = Vec::new();
        // Tasks of the host that queue each other run at one instant: the
        // clock would never move, nor this loop end. Past a bound, the
        // rest waits for the next call.
        let mut instant = f64::NEG_INFINITY;
        let mut at_instant = 0;
        loop {
            let now = CLOCK.with(|clock| clock.borrow().now);
            if now != instant {
                instant = now;
                at_instant = 0;
            }
            if at_instant == MAX_TASKS_AT_ONE_INSTANT {
                tasks.push((
                    Err(Error::new(
                        ErrorKind::Limit,
                        "the realm ran too many tasks at one instant of its clock",
                    )),
                    Vec::new(),
                ));
                return tasks;
            }
            let Some(work) = next_work(until) else {
                break;
            };
            at_instant += 1;
            let result = match work {
                Work::Timer(timer) => {
                    let result = heap::settle(match self {
                        Self::Typed { specs, .. } => crate::exec::run_task(
                            specs,
                            limits,
                            &timer.callback,
                            timer.args.clone(),
                        ),
                        Self::Reference { scripts } => crate::reference::run_task(
                            scripts,
                            limits,
                            &timer.callback,
                            timer.args.clone(),
                        ),
                    });
                    crate::builtins::forget_rejections();
                    finish_timer(timer);
                    result
                }
                Work::Host(task) => {
                    let result = heap::settle(self.host_task(task, limits));
                    crate::builtins::forget_rejections();
                    result
                }
            };
            flush_later();
            tasks.push((result, heap::take_output()));
        }
        CLOCK.with(|clock| {
            let mut clock = clock.borrow_mut();
            clock.now = clock.now.max(until);
        });
        tasks
    }

    /// Runs `task` of the host, then the microtasks it queued.
    fn host_task(&mut self, task: LocalTask, limits: Limits) -> Result<Value, Error> {
        match self {
            Self::Typed { specs, .. } => crate::exec::run_host(specs, limits, task),
            Self::Reference { scripts } => crate::reference::run_host(scripts, limits, task),
        }
    }

    fn run(&mut self, source: &str, limits: Limits) -> Result<Value, Error> {
        let mut script = crate::parser::parse(source)?;
        crate::resolve::resolve_open(&mut script, source)?;
        match self {
            Self::Typed { specs, functions } => {
                let analysis = crate::infer::analyze(&script);
                let mut lowered = ir::lower(&script, &analysis)?;
                crate::reuse::reuse_string_specializations(&mut lowered);
                let mut lowered = ir::compact(lowered);
                let entry = specs.len();
                ir::relocate(&mut lowered, entry, *functions);
                specs.extend(lowered);
                *functions += script.functions.len();
                let cells = instantiate(&script.realm)?;
                crate::exec::run_realm(specs, entry, limits, cells)
            }
            Self::Reference { scripts } => {
                let cells = instantiate(&script.realm)?;
                scripts.push(script);
                crate::reference::run_realm(scripts, scripts.len() - 1, limits, cells)
            }
        }
    }
}

/// Makes the host, on the realm's thread.
type HostFactory = Box<dyn FnOnce() -> std::rc::Rc<dyn crate::Host> + Send>;

enum Request {
    Run(String),
    Advance(f64),
    Host(HostTask),
    TimeZone(crate::TimeZone),
}

enum Reply {
    /// The thread is ready, or could not install the host.
    Ready(Result<(), Error>),
    Ran(Result<Value, Error>, Vec<String>),
    Tasks(Vec<(Result<Value, Error>, Vec<String>)>),
}

/// The scripts of a page, run one after the other on one heap; see the
/// module's documentation. Dropping it frees everything the scripts made.
pub struct Realm {
    requests: Option<mpsc::Sender<Request>>,
    // Behind locks only so that a realm may be shared between threads, as
    // the pages that hold one are; every method takes `&mut self`, which
    // reaches them without locking.
    replies: Mutex<mpsc::Receiver<Reply>>,
    memory: Option<Mutex<mpsc::Receiver<MemoryStats>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Realm {
    /// A realm whose scripts run in the typed interpreter, every value
    /// checked against its inferred type.
    pub fn new(limits: Limits) -> Result<Realm, Error> {
        Self::start(limits, false, None)
    }

    /// A realm whose scripts run in the reference interpreter.
    pub fn reference(limits: Limits) -> Result<Realm, Error> {
        Self::start(limits, true, None)
    }

    /// A realm with a host, which `factory` makes on the realm's thread:
    /// its classes and globals are installed before any script runs. With
    /// `reference`, scripts run in the reference interpreter.
    pub fn with_host(
        limits: Limits,
        reference: bool,
        factory: impl FnOnce() -> std::rc::Rc<dyn crate::Host> + Send + 'static,
    ) -> Result<Realm, Error> {
        Self::start(limits, reference, Some(Box::new(factory)))
    }

    fn start(limits: Limits, reference: bool, host: Option<HostFactory>) -> Result<Realm, Error> {
        let (requests, received) = mpsc::channel::<Request>();
        let (reply, replies) = mpsc::channel();
        let (report, memory) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("nav-js realm".to_owned())
            .stack_size(crate::STACK_SIZE)
            .spawn(move || {
                heap::begin_run(limits.max_objects);
                let origin = crate::builtins::system_time();
                CLOCK.with(|clock| clock.borrow_mut().origin = Some(origin));
                let ready = match host {
                    Some(factory) => install_host(factory()),
                    None => make_global(None, Vec::new(), Vec::new()),
                };
                let failed = ready.is_err();
                if reply.send(Reply::Ready(ready)).is_err() || failed {
                    crate::host::uninstall();
                    let global = GLOBAL.with(|global| global.borrow_mut().take());
                    drop(global);
                    BINDINGS.with(|bindings| bindings.borrow_mut().clear());
                    let _ = report.send(heap::end_run());
                    return;
                }
                let mut engine = if reference {
                    Engine::Reference {
                        scripts: Vec::new(),
                    }
                } else {
                    Engine::Typed {
                        specs: Vec::new(),
                        functions: 0,
                    }
                };
                while let Ok(request) = received.recv() {
                    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        match request {
                            Request::Run(source) => {
                                let result = heap::settle(engine.run(&source, limits));
                                // The rejections the script left unhandled
                                // are reported by its result, the first one;
                                // the others go with it.
                                crate::builtins::forget_rejections();
                                flush_later();
                                Reply::Ran(result, heap::take_output())
                            }
                            Request::Advance(ms) => Reply::Tasks(engine.advance(ms, limits)),
                            Request::Host(task) => {
                                let result = heap::settle(engine.host_task(task, limits));
                                crate::builtins::forget_rejections();
                                flush_later();
                                Reply::Ran(result, heap::take_output())
                            }
                            Request::TimeZone(zone) => {
                                crate::builtins::set_time_zone(zone);
                                Reply::Ready(Ok(()))
                            }
                        }
                    }));
                    let (answer, broken) = match run {
                        Ok(answer) => (answer, false),
                        Err(_) => (
                            Reply::Ran(
                                Err(Error::new(ErrorKind::Internal, "the compiler panicked")),
                                Vec::new(),
                            ),
                            true,
                        ),
                    };
                    crate::host::flush_released();
                    if reply.send(answer).is_err() || broken {
                        break;
                    }
                }
                drop(engine);
                crate::host::uninstall();
                let global = GLOBAL.with(|global| global.borrow_mut().take());
                drop(global);
                let timers = CLOCK.with(|clock| std::mem::take(&mut *clock.borrow_mut()));
                drop(timers);
                BINDINGS.with(|bindings| bindings.borrow_mut().clear());
                let _ = report.send(heap::end_run());
            })
            .map_err(|error| {
                Error::new(
                    ErrorKind::Internal,
                    format!("cannot start the realm's thread: {error}"),
                )
            })?;
        let mut realm = Realm {
            requests: Some(requests),
            replies: Mutex::new(replies),
            memory: Some(Mutex::new(memory)),
            thread: Some(thread),
        };
        match realm.reply() {
            Ok(Reply::Ready(Ok(()))) => Ok(realm),
            Ok(Reply::Ready(Err(error))) => {
                let _ = realm.stop();
                Err(error)
            }
            _ => {
                let _ = realm.stop();
                Err(Error::new(
                    ErrorKind::Internal,
                    "the realm's thread failed to start",
                ))
            }
        }
    }

    /// Runs `source` as the next script, then the microtasks it queued.
    /// Returns the value of its last top-level expression statement, as
    /// [`crate::Program::run`] does, or what it threw, and the lines it
    /// printed. A script that fails leaves the realm usable, with what its
    /// declarations that ran made.
    pub fn run_script(&mut self, source: &str) -> (Result<Value, Error>, Vec<String>) {
        let stopped = || {
            (
                Err(Error::new(ErrorKind::Internal, "the realm has stopped")),
                Vec::new(),
            )
        };
        let Some(requests) = &self.requests else {
            return stopped();
        };
        if requests.send(Request::Run(source.to_owned())).is_err() {
            return stopped();
        }
        match self.reply() {
            Ok(Reply::Ran(result, output)) => (result, output),
            _ => stopped(),
        }
    }

    /// Runs `task` on the realm's thread, where it reaches the host's state
    /// and calls scripts through its context, then the microtasks it
    /// queued: how an embedder dispatches an event, for instance.
    pub fn run_host(
        &mut self,
        task: impl FnOnce(&mut crate::HostContext<'_>) -> Result<(), Error> + Send + 'static,
    ) -> (Result<Value, Error>, Vec<String>) {
        let stopped = || {
            (
                Err(Error::new(ErrorKind::Internal, "the realm has stopped")),
                Vec::new(),
            )
        };
        let Some(requests) = &self.requests else {
            return stopped();
        };
        if requests.send(Request::Host(Box::new(task))).is_err() {
            return stopped();
        }
        match self.reply() {
            Ok(Reply::Ran(result, output)) => (result, output),
            _ => stopped(),
        }
    }

    /// Moves the realm's clock on by `ms` milliseconds, running every timer
    /// and task of the host due by then as a task followed by its
    /// microtasks. Returns, for each task, its callback's result or what it
    /// threw, and the lines it printed. Past 10 000 tasks at one instant,
    /// it stops there with a limit error, the clock at that instant and the
    /// rest queued for the next call.
    pub fn advance(&mut self, ms: f64) -> Vec<(Result<Value, Error>, Vec<String>)> {
        let Some(requests) = &self.requests else {
            return Vec::new();
        };
        if requests.send(Request::Advance(ms)).is_err() {
            return Vec::new();
        }
        match self.reply() {
            Ok(Reply::Tasks(tasks)) => tasks,
            Ok(Reply::Ran(result, output)) => vec![(result, output)],
            Ok(Reply::Ready(_)) | Err(_) => Vec::new(),
        }
    }

    /// Sets the time zone in which the realm's dates compute local time;
    /// a realm starts in UTC.
    pub fn set_time_zone(&mut self, zone: crate::TimeZone) {
        let Some(requests) = &self.requests else {
            return;
        };
        if requests.send(Request::TimeZone(zone)).is_ok() {
            let _ = self.reply();
        }
    }

    /// Ends the realm, frees everything its scripts made, and reports the
    /// heap's use over its life.
    pub fn close(mut self) -> Result<MemoryStats, Error> {
        self.stop()
    }

    /// The next reply of the realm's thread.
    fn reply(&mut self) -> Result<Reply, mpsc::RecvError> {
        self.replies
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .recv()
    }

    fn stop(&mut self) -> Result<MemoryStats, Error> {
        drop(self.requests.take());
        let memory = self.memory.take().and_then(|memory| {
            memory
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .recv()
                .ok()
        });
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        memory.ok_or_else(|| Error::new(ErrorKind::Internal, "the realm's thread failed"))
    }
}

impl Drop for Realm {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
