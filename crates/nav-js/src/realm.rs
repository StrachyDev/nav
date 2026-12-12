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
//! The global object (`globalThis`, a `var` as its property, `this` at the
//! top level) is not provided: a name nobody declares is assigned only in
//! strict code, where it throws.
//!
//! A realm runs on a thread of its own, since the heap belongs to a thread:
//! [`Realm`] sends it each script and gets back the result.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, mpsc};

use crate::ast::{DeclarationKind, RealmDeclaration, Script};
use crate::heap::{self, MemoryStats, ObjectRef};
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind, Limits, Value, ir};

struct Binding {
    cell: ObjectRef,
    kind: DeclarationKind,
}

thread_local! {
    /// The globals of the realm of this thread, by name.
    static BINDINGS: RefCell<HashMap<Arc<str>, Binding>> = RefCell::new(HashMap::new());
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
/// declared would create a property of the global object.
pub(crate) fn set(name: &str, value: JsValue, strict: bool) -> Result<(), Error> {
    match binding(name) {
        Some((_, DeclarationKind::Const)) => Err(Error::new(
            ErrorKind::Uncaught,
            "TypeError: Assignment to constant variable.",
        )),
        Some((cell, _)) => heap::cell_set(&cell, value, name),
        None if strict => Err(not_defined(name)),
        None => Err(Error::new(
            ErrorKind::Unsupported,
            format!(
                "assigning `{name}`, which is not declared, would create a property of the global object, which is not supported yet"
            ),
        )),
    }
}

/// `GlobalDeclarationInstantiation`: checks that the declarations of a new
/// script do not clash with the realm's, then gives each its cell, a new
/// one or, for a `var` or a function declared again, the one it had. A
/// clash throws before anything is declared.
fn instantiate(declarations: &[RealmDeclaration]) -> Result<Vec<(usize, ObjectRef)>, Error> {
    for declaration in declarations {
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

enum Request {
    Run(String),
}

/// The scripts of a page, run one after the other on one heap; see the
/// module's documentation. Dropping it frees everything the scripts made.
pub struct Realm {
    requests: Option<mpsc::Sender<Request>>,
    replies: mpsc::Receiver<(Result<Value, Error>, Vec<String>)>,
    memory: Option<mpsc::Receiver<MemoryStats>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Realm {
    /// A realm whose scripts run in the typed interpreter, every value
    /// checked against its inferred type.
    pub fn new(limits: Limits) -> Result<Realm, Error> {
        Self::start(limits, false)
    }

    /// A realm whose scripts run in the reference interpreter.
    pub fn reference(limits: Limits) -> Result<Realm, Error> {
        Self::start(limits, true)
    }

    fn start(limits: Limits, reference: bool) -> Result<Realm, Error> {
        let (requests, received) = mpsc::channel::<Request>();
        let (reply, replies) = mpsc::channel();
        let (report, memory) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("nav-js realm".to_owned())
            .stack_size(crate::STACK_SIZE)
            .spawn(move || {
                heap::begin_run(limits.max_objects);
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
                while let Ok(Request::Run(source)) = received.recv() {
                    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        heap::settle(engine.run(&source, limits))
                    }));
                    let (result, broken) = match run {
                        Ok(result) => (result, false),
                        Err(_) => (
                            Err(Error::new(ErrorKind::Internal, "the compiler panicked")),
                            true,
                        ),
                    };
                    // The rejections the script left unhandled are reported
                    // by its result, the first one; the others go with it.
                    crate::builtins::forget_rejections();
                    if reply.send((result, heap::take_output())).is_err() || broken {
                        break;
                    }
                }
                drop(engine);
                BINDINGS.with(|bindings| bindings.borrow_mut().clear());
                let _ = report.send(heap::end_run());
            })
            .map_err(|error| {
                Error::new(
                    ErrorKind::Internal,
                    format!("cannot start the realm's thread: {error}"),
                )
            })?;
        Ok(Realm {
            requests: Some(requests),
            replies,
            memory: Some(memory),
            thread: Some(thread),
        })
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
        self.replies.recv().unwrap_or_else(|_| stopped())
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
