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
//! The global object is provided: `globalThis`, with `window` and `self`
//! as aliases, is the object whose own properties are the realm's global
//! `var` and function declarations, the host's globals, and the names a
//! sloppy assignment creates. `this` at the top level is that object. A
//! `let`, `const` or `class` declaration stays off it, as in JavaScript.
//!
//! Timers run on a virtual clock that [`Realm::advance`] moves: each due
//! timer is a task, followed by the microtasks it queued, in the order the
//! HTML standard gives (by due time, then by creation).
//!
//! A realm runs on a thread of its own, since the heap belongs to a thread:
//! [`Realm`] sends it each script and gets back the result.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, mpsc};

use crate::ast::{DeclarationKind, RealmDeclaration, Script};
use crate::heap::{self, MemoryStats, ObjectRef};
use crate::host::HostTask;
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind, Limits, Value, ir};

struct Binding {
    cell: ObjectRef,
    kind: DeclarationKind,
}

thread_local! {
    /// The globals of the realm of this thread, by name.
    static BINDINGS: RefCell<HashMap<Arc<str>, Binding>> = RefCell::new(HashMap::new());
    /// The order in which the names above were declared, so that the keys
    /// of the global object enumerate as a browser's do.
    static ORDER: RefCell<Vec<Arc<str>>> = const { RefCell::new(Vec::new()) };
    /// The realm's global object, made when the realm starts.
    static GLOBAL: RefCell<Option<ObjectRef>> = const { RefCell::new(None) };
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
    /// The last id given; ids start at 1.
    last_id: i32,
    sequence: u64,
    timers: Vec<Timer>,
    running: Option<Running>,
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

/// The next timer due by `until`, taken from the list, with the clock
/// moved to its time.
fn next_timer(until: f64) -> Option<Timer> {
    CLOCK.with(|clock| {
        let mut clock = clock.borrow_mut();
        let place = clock
            .timers
            .iter()
            .enumerate()
            .filter(|(_, timer)| timer.due <= until)
            .min_by(|(_, a), (_, b)| a.due.total_cmp(&b.due).then(a.sequence.cmp(&b.sequence)))
            .map(|(place, _)| place)?;
        let timer = clock.timers.swap_remove(place);
        clock.now = clock.now.max(timer.due);
        clock.running = Some(Running {
            id: timer.id,
            nesting: timer.nesting,
            cleared: false,
        });
        Some(timer)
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

/// Gives `name` its cell in the realm, keeping the order names were first
/// declared in.
fn insert_binding(name: Arc<str>, cell: ObjectRef, kind: DeclarationKind) {
    BINDINGS.with(|bindings| {
        let mut bindings = bindings.borrow_mut();
        if !bindings.contains_key(&name) {
            ORDER.with(|order| order.borrow_mut().push(Arc::clone(&name)));
        }
        bindings.insert(name, Binding { cell, kind });
    });
}

/// Makes the global object, and the names that reach it.
fn install_global_object() -> Result<(), Error> {
    let object = heap::new_global()?;
    GLOBAL.with(|global| *global.borrow_mut() = Some(object.clone()));
    for name in ["globalThis", "window", "self"] {
        let cell = heap::new_cell(Some(JsValue::Object(object.clone())))?;
        insert_binding(Arc::from(name), cell, DeclarationKind::Host);
    }
    Ok(())
}

/// The realm's global object, if it has one.
pub(crate) fn global_object() -> Option<ObjectRef> {
    GLOBAL.with(|global| global.borrow().clone())
}

/// The `this` an outside-strict-mode call gets when it is given `null` or
/// `undefined`: the global object, in a realm.
pub(crate) fn loose_this(value: &JsValue) -> Option<JsValue> {
    if matches!(value, JsValue::Undefined | JsValue::Null) {
        global_object().map(JsValue::Object)
    } else {
        None
    }
}

/// Reads the global object's property `name`: a global `var`, function or
/// host global, but not a lexical declaration, which is no property.
pub(crate) fn property(name: &str) -> Result<Option<JsValue>, Error> {
    match binding(name) {
        Some((cell, kind)) if !kind.is_lexical() => Ok(Some(heap::cell_get(&cell, name)?)),
        _ => Ok(None),
    }
}

/// Whether the global object has an own property `name`.
pub(crate) fn is_property(name: &str) -> bool {
    matches!(binding(name), Some((_, kind)) if !kind.is_lexical())
}

/// The global object's own property names, in the order they were first
/// declared.
pub(crate) fn property_names() -> Vec<Arc<str>> {
    ORDER.with(|order| {
        order
            .borrow()
            .iter()
            .filter(|name| is_property(name))
            .cloned()
            .collect()
    })
}

/// `globalThis[name] = value`. A name only a lexical declaration binds gets
/// an ordinary property, as in JavaScript; a name no declaration binds
/// becomes a new global.
pub(crate) fn set_property(name: &str, value: JsValue) -> Result<(), Error> {
    match binding(name) {
        Some((_, kind)) if kind.is_lexical() => {
            let global = global_object()
                .ok_or_else(|| Error::new(ErrorKind::Internal, "the realm has no global object"))?;
            heap::define_own(
                &global,
                &heap::PropertyKey::from_name(Arc::from(name)),
                heap::Definition::data(value),
            )
        }
        Some((_, DeclarationKind::Host)) => Err(Error::new(
            ErrorKind::Unsupported,
            format!("assigning `{name}`, a global of the host, is not supported yet"),
        )),
        Some((cell, _)) => heap::cell_set(&cell, value, name),
        None => {
            let cell = heap::new_cell(Some(value))?;
            insert_binding(Arc::from(name), cell, DeclarationKind::Var);
            Ok(())
        }
    }
}

/// Whether the realm has a global named `name`, the host's included.
pub(crate) fn is_declared(name: &str) -> bool {
    binding(name).is_some()
}

/// Reads global `name`. One still in its dead zone, because its script
/// failed before its declaration ran, reads as not defined, as in V8.
pub(crate) fn get(name: &str) -> Result<JsValue, Error> {
    match binding(name) {
        Some((cell, _)) => heap::cell_get(&cell, name).map_err(|_| not_defined(name)),
        None => Err(not_defined(name)),
    }
}

/// Reads global `name` for `++` or `--`.
pub(crate) fn get_for_update(name: &str) -> Result<JsValue, Error> {
    get(name)
}

/// `typeof name`: `"undefined"` when nobody declared it.
pub(crate) fn type_of(name: &str) -> Result<JsValue, Error> {
    match binding(name) {
        Some(_) => Ok(JsValue::string(value::type_of(&get(name)?))),
        None => Ok(JsValue::string("undefined")),
    }
}

/// Assigns global `name`. Outside strict mode, assigning a name nobody
/// declared creates a property of the global object.
pub(crate) fn set(name: &str, value: JsValue, strict: bool) -> Result<(), Error> {
    match binding(name) {
        Some((_, DeclarationKind::Const)) => Err(Error::new(
            ErrorKind::Uncaught,
            "TypeError: Assignment to constant variable.",
        )),
        Some((_, DeclarationKind::Host)) => Err(Error::new(
            ErrorKind::Unsupported,
            format!("assigning `{name}`, a global of the host, is not supported yet"),
        )),
        Some((cell, _)) => heap::cell_set(&cell, value, name),
        None if strict => Err(not_defined(name)),
        None => {
            let cell = heap::new_cell(Some(value))?;
            insert_binding(Arc::from(name), cell, DeclarationKind::Var);
            Ok(())
        }
    }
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
        insert_binding(
            Arc::clone(&declaration.name),
            cell.clone(),
            declaration.kind,
        );
        cells.push((declaration.local, cell));
    }
    Ok(cells)
}

/// Installs the host: its classes, then its globals, as bindings scripts
/// may read but not declare or assign.
fn install_host(host: std::rc::Rc<dyn crate::Host>) -> Result<(), Error> {
    for (name, value) in crate::host::install(host)? {
        let cell = heap::new_cell(Some(value))?;
        insert_binding(Arc::from(name), cell, DeclarationKind::Host);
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
        while let Some(timer) = next_timer(until) {
            let result = heap::settle(match self {
                Self::Typed { specs, .. } => {
                    crate::exec::run_task(specs, limits, &timer.callback, timer.args.clone())
                }
                Self::Reference { scripts } => {
                    crate::reference::run_task(scripts, limits, &timer.callback, timer.args.clone())
                }
            });
            crate::builtins::forget_rejections();
            finish_timer(timer);
            tasks.push((result, heap::take_output()));
        }
        CLOCK.with(|clock| {
            let mut clock = clock.borrow_mut();
            clock.now = clock.now.max(until);
        });
        tasks
    }

    /// Runs `task` of the host, then the microtasks it queued.
    fn host_task(&mut self, task: HostTask, limits: Limits) -> Result<Value, Error> {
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
    NextTimeout,
    Host(HostTask),
}

enum Reply {
    /// The thread is ready, or could not install the host.
    Ready(Result<(), Error>),
    Ran(Result<Value, Error>, Vec<String>),
    Tasks(Vec<(Result<Value, Error>, Vec<String>)>),
    /// Milliseconds from the realm's clock to its next timer, if any.
    Timeout(Option<f64>),
}

/// The scripts of a page, run one after the other on one heap; see the
/// module's documentation. Dropping it frees everything the scripts made.
pub struct Realm {
    requests: Option<mpsc::Sender<Request>>,
    replies: mpsc::Receiver<Reply>,
    memory: Option<mpsc::Receiver<MemoryStats>>,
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
                let ready = install_global_object().and_then(|()| match host {
                    Some(factory) => install_host(factory()),
                    None => Ok(()),
                });
                let failed = ready.is_err();
                if reply.send(Reply::Ready(ready)).is_err() || failed {
                    crate::host::uninstall();
                    BINDINGS.with(|bindings| bindings.borrow_mut().clear());
                    ORDER.with(|order| order.borrow_mut().clear());
                    GLOBAL.with(|global| *global.borrow_mut() = None);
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
                                Reply::Ran(result, heap::take_output())
                            }
                            Request::Advance(ms) => Reply::Tasks(engine.advance(ms, limits)),
                            Request::NextTimeout => Reply::Timeout(CLOCK.with(|clock| {
                                let clock = clock.borrow();
                                clock
                                    .timers
                                    .iter()
                                    .map(|timer| (timer.due - clock.now).max(0.0))
                                    .min_by(f64::total_cmp)
                            })),
                            Request::Host(task) => {
                                let result = heap::settle(engine.host_task(task, limits));
                                crate::builtins::forget_rejections();
                                Reply::Ran(result, heap::take_output())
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
                let timers = CLOCK.with(|clock| std::mem::take(&mut *clock.borrow_mut()));
                drop(timers);
                BINDINGS.with(|bindings| bindings.borrow_mut().clear());
                ORDER.with(|order| order.borrow_mut().clear());
                GLOBAL.with(|global| *global.borrow_mut() = None);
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
            replies,
            memory: Some(memory),
            thread: Some(thread),
        };
        match realm.replies.recv() {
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
        match self.replies.recv() {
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
        match self.replies.recv() {
            Ok(Reply::Ran(result, output)) => (result, output),
            _ => stopped(),
        }
    }

    /// Moves the realm's clock on by `ms` milliseconds, running every timer
    /// due by then as a task followed by its microtasks. Returns, for each
    /// task, its callback's result or what it threw, and the lines it
    /// printed.
    pub fn advance(&mut self, ms: f64) -> Vec<(Result<Value, Error>, Vec<String>)> {
        let Some(requests) = &self.requests else {
            return Vec::new();
        };
        if requests.send(Request::Advance(ms)).is_err() {
            return Vec::new();
        }
        match self.replies.recv() {
            Ok(Reply::Tasks(tasks)) => tasks,
            Ok(Reply::Ran(result, output)) => vec![(result, output)],
            Ok(Reply::Ready(_)) | Ok(Reply::Timeout(_)) | Err(_) => Vec::new(),
        }
    }

    /// Returns how many milliseconds separate the realm's clock from its
    /// next timer, or `None` if no timer waits, so an embedder can sleep
    /// until then instead of polling.
    pub fn next_timeout(&mut self) -> Option<f64> {
        let requests = self.requests.as_ref()?;
        if requests.send(Request::NextTimeout).is_err() {
            return None;
        }
        match self.replies.recv() {
            Ok(Reply::Timeout(timeout)) => timeout,
            _ => None,
        }
    }

    /// Ends the realm, frees everything its scripts made, and reports the
    /// heap's use over its life.
    pub fn close(mut self) -> Result<MemoryStats, Error> {
        self.stop()
    }

    fn stop(&mut self) -> Result<MemoryStats, Error> {
        drop(self.requests.take());
        let memory = self.memory.take().and_then(|memory| memory.recv().ok());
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
