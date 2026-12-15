// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Experimental JavaScript compiler for Nav, steps M6a to M6y, M6aa and M6ab
//! of `docs/compilation.md`.
//!
//! The crate follows the idea of `docs/dream.md`: JavaScript is treated as a
//! source language to compile. A script is parsed, its names are resolved,
//! the types flowing through every function are inferred from the calls that
//! actually happen, and each function is specialised for every combination
//! of argument types it receives (monomorphisation). Implicit conversions
//! become explicit operations in a typed intermediate representation; values
//! whose type is a union keep a dynamic operation that dispatches at run
//! time.
//!
//! The subset grows step by step: primitive values, objects and arrays,
//! functions as values with closures and `this`, `let` and `const`, `if`,
//! `while` and `for`, and the core of the standard library (`Math`, string
//! and array methods, `Object`, `JSON`, `console`). Anything else is
//! rejected with
//! [`ErrorKind::Unsupported`]; nothing is approximated. The engine does not
//! run JavaScript yet.
//!
//! Specialisations whose values are all numbers, booleans, `undefined` or
//! `null` are compiled to machine code with Cranelift (step M6b); the others
//! are executed by an interpreter of the typed representation, which can
//! check every type the inference promised. Memory is reference counted,
//! with a pass that frees the cycles (step M6c).
//!
//! [`evaluate`] runs the same subset with a direct, untyped interpreter. It
//! is the reference the compiled program is tested and benchmarked against.
//!
//! `Date` reads the system's clock, or in a [`Realm`] the realm's, and
//! computes local time in a [`TimeZone`]: UTC for [`Program::run`],
//! [`evaluate`] and a realm unless [`Realm::set_time_zone`] says otherwise.

mod ast;
pub mod bench;
mod builtins;
mod dump;
mod exec;
mod heap;
mod host;
mod infer;
mod ir;
mod lexer;
mod native;
mod number;
mod parser;
mod realm;
mod reference;
mod regexp;
mod resolve;
mod reuse;
mod runtime;
mod types;
mod value;

use std::fmt;

pub use builtins::{TimeZone, open_cursors};
pub use heap::{MemoryStats, live_objects};
pub use host::{
    Access, Handle, Host, HostClass, HostContext, HostObject, HostValue, Interface, Member,
    script_error, unsupported,
};
pub use number::{number_to_string, string_to_number};
pub use realm::Realm;
pub use value::Value;

/// What went wrong while compiling or running a script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// The source is not valid JavaScript.
    Syntax,
    /// The source is valid JavaScript outside the supported subset.
    Unsupported,
    /// A limit was reached: nesting depth, steps, call depth, objects or the
    /// length of a string or an array.
    Limit,
    /// A JavaScript exception that the script did not catch, such as reading
    /// a property of `undefined` or a `throw`; the message starts with its
    /// type (`TypeError: ...`). Only these errors can be caught by the
    /// script: limits and unsupported constructions cannot.
    Uncaught,
    /// A bug in the compiler, such as a value of a type the inference did
    /// not predict.
    Internal,
}

/// An error, with its position in the source when it has one. Boxed, so
/// that the results the interpreters pass around stay small.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(Box<Inner>);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Inner {
    kind: ErrorKind,
    message: String,
    position: Option<(usize, usize)>,
    /// For a value the script threw, the key of that value in the thread
    /// that runs it, so that a `catch` gets the value itself.
    thrown: Option<u64>,
}

/// Stands, in the text of an expression that an error message shows, for a
/// string literal with a lone surrogate, which a Rust string cannot hold:
/// an exception whose message would show it is refused.
pub(crate) const UNPRINTABLE: &str = "\u{fdd0}a string with a lone surrogate\u{fdd0}";

impl Error {
    pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        let message = message.into();
        if kind == ErrorKind::Uncaught && message.contains(UNPRINTABLE) {
            return Self::new(
                ErrorKind::Unsupported,
                "an error message that shows a string with a lone surrogate is not supported",
            );
        }
        Self(Box::new(Inner {
            kind,
            message,
            position: None,
            thrown: None,
        }))
    }

    /// The error of a `throw`; the value waits in the heap under `key`,
    /// and gets its message if nothing catches it.
    pub(crate) fn thrown(key: u64) -> Self {
        Self(Box::new(Inner {
            kind: ErrorKind::Uncaught,
            message: String::new(),
            position: None,
            thrown: Some(key),
        }))
    }

    pub(crate) fn thrown_key(&self) -> Option<u64> {
        self.0.thrown
    }

    pub(crate) fn at(
        kind: ErrorKind,
        message: impl Into<String>,
        source: &str,
        offset: usize,
    ) -> Self {
        let before = source.get(..offset).unwrap_or(source);
        let line = before.matches('\n').count() + 1;
        let column = before
            .rsplit('\n')
            .next()
            .map_or(0, |line| line.chars().count())
            + 1;
        Self(Box::new(Inner {
            kind,
            message: message.into(),
            position: Some((line, column)),
            thrown: None,
        }))
    }

    pub fn kind(&self) -> ErrorKind {
        self.0.kind
    }

    pub fn message(&self) -> &str {
        &self.0.message
    }

    /// The one-based line and column, in characters, of the error.
    pub fn position(&self) -> Option<(usize, usize)> {
        self.0.position
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0.position {
            Some((line, column)) => write!(f, "{line}:{column}: {}", self.0.message),
            None => f.write_str(&self.0.message),
        }
    }
}

impl std::error::Error for Error {}

/// Bounds on running a script, so that hostile code cannot hang the caller
/// or exhaust its stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Statements, loop iterations and calls executed. Native code counts
    /// only calls and loop iterations.
    pub max_steps: u64,
    /// Deepest chain of calls, capped at 1000 whatever the value.
    pub max_call_depth: u32,
    /// Most objects and arrays alive at the same time.
    pub max_objects: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_steps: 100_000_000,
            max_call_depth: 200,
            max_objects: 2_000_000,
        }
    }
}

/// Compilation options.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// Replaces a specialisation that only converts one of its arguments to a
    /// string by the string specialisation of the same function, with the
    /// conversion done by the caller.
    pub reuse_string_specializations: bool,
    /// Compiles eligible specialisations to machine code.
    pub native: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            reuse_string_specializations: true,
            native: true,
        }
    }
}

/// Counters describing a compiled program.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Function declarations in the script.
    pub functions: usize,
    /// Specialised versions of those functions kept in the program.
    pub specializations: usize,
    /// Specialisations replaced by an existing string specialisation.
    pub reused: usize,
    /// Operations in the program that still dispatch on a type at run time.
    pub dynamic_operations: usize,
    /// Specialisations compiled to machine code, the script included when
    /// it qualifies.
    pub native_specializations: usize,
}

/// A compiled script: one typed version of each function per combination of
/// argument types it is called with.
#[derive(Debug)]
pub struct Program {
    specs: Vec<ir::Spec>,
    functions: Vec<ir::FunctionInfo>,
    native: Option<native::NativeCode>,
    stats: Stats,
}

impl Program {
    /// Runs the program, with machine code where there is some, and returns
    /// the value of the last top-level expression statement. The rest is
    /// interpreted with every value checked against its inferred type.
    pub fn run(&self, limits: Limits) -> Result<Value, Error> {
        with_stack(|| {
            exec::run(&self.specs, self.native.as_ref(), limits, true).map(|outcome| outcome.value)
        })?
    }

    /// Runs the program without machine code, checking every value against
    /// its inferred type.
    pub fn interpret(&self, limits: Limits) -> Result<Value, Error> {
        with_stack(|| exec::run(&self.specs, None, limits, true).map(|outcome| outcome.value))?
    }

    /// Runs the program like [`Program::run`] and also returns the lines
    /// `console.log` printed, even when the run fails.
    pub fn run_with_output(&self, limits: Limits) -> (Result<Value, Error>, Vec<String>) {
        flatten_output(with_stack(|| {
            let result = exec::run(&self.specs, self.native.as_ref(), limits, true)
                .map(|outcome| outcome.value);
            (result, heap::take_output())
        }))
    }

    /// Runs the program like [`Program::run`] and reports its memory use.
    pub fn run_with_memory(&self, limits: Limits) -> Result<(Value, MemoryStats), Error> {
        with_stack(|| {
            exec::run(&self.specs, self.native.as_ref(), limits, true)
                .map(|outcome| (outcome.value, outcome.memory))
        })?
    }

    /// Lists the specialisations in a readable form.
    pub fn dump(&self) -> String {
        dump::program(&self.specs, &self.functions)
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }
}

/// Compiles `source` with the default options.
pub fn compile(source: &str) -> Result<Program, Error> {
    compile_with(source, Options::default())
}

pub fn compile_with(source: &str, options: Options) -> Result<Program, Error> {
    with_stack(|| build(source, options))?
}

/// Runs `source` with the reference interpreter and reports its memory use.
pub fn evaluate_with_memory(source: &str, limits: Limits) -> Result<(Value, MemoryStats), Error> {
    with_stack(|| {
        let script = parse(source)?;
        reference::run(&script, limits).map(|outcome| (outcome.value, outcome.memory))
    })?
}

/// Runs `source` with the reference interpreter, like [`evaluate`], and also
/// returns the lines `console.log` printed, even when the run fails.
pub fn evaluate_with_output(source: &str, limits: Limits) -> (Result<Value, Error>, Vec<String>) {
    flatten_output(with_stack(|| {
        let result = parse(source)
            .and_then(|script| reference::run(&script, limits).map(|outcome| outcome.value));
        (result, heap::take_output())
    }))
}

fn flatten_output(
    result: Result<(Result<Value, Error>, Vec<String>), Error>,
) -> (Result<Value, Error>, Vec<String>) {
    result.unwrap_or_else(|error| (Err(error), Vec::new()))
}

/// Runs `source` with the reference interpreter, without compiling it, and
/// returns the value of the last top-level expression statement.
pub fn evaluate(source: &str, limits: Limits) -> Result<Value, Error> {
    with_stack(|| {
        let script = parse(source)?;
        reference::run(&script, limits).map(|outcome| outcome.value)
    })?
}

/// Parses `source` and resolves its names.
pub(crate) fn parse(source: &str) -> Result<ast::Script, Error> {
    let mut script = parser::parse(source)?;
    resolve::resolve(&mut script, source)?;
    Ok(script)
}

/// The whole pipeline: parse, resolve, infer, lower, reuse, drop what the
/// script cannot reach, then generate machine code.
fn build(source: &str, options: Options) -> Result<Program, Error> {
    let mut program = build_typed(source, options)?;
    if options.native {
        program.compile_native()?;
    }
    Ok(program)
}

impl Program {
    fn compile_native(&mut self) -> Result<(), Error> {
        self.native = native::NativeCode::compile(&self.specs)?;
        self.stats.native_specializations =
            self.native.as_ref().map_or(0, native::NativeCode::count);
        Ok(())
    }
}

/// Everything up to the typed representation, without machine code.
fn build_typed(source: &str, options: Options) -> Result<Program, Error> {
    let script = parse(source)?;
    let analysis = infer::analyze(&script);
    let mut specs = ir::lower(&script, &analysis)?;
    let reused = if options.reuse_string_specializations {
        reuse::reuse_string_specializations(&mut specs)
    } else {
        0
    };
    let specs = ir::compact(specs);
    let functions = script
        .functions
        .iter()
        .map(|function| ir::FunctionInfo {
            name: function.name.clone(),
            params: function.params,
            locals: function.locals.clone(),
        })
        .collect();
    let stats = Stats {
        functions: script.functions.len() - 1,
        specializations: specs.len() - 1,
        reused,
        dynamic_operations: ir::count_dynamic(&specs),
        native_specializations: 0,
    };
    Ok(Program {
        specs,
        functions,
        native: None,
        stats,
    })
}

/// Stack of the thread that compiles and runs scripts. Parsing and the
/// interpreters recurse, and their depth is bounded by [`Limits`] and by the
/// parser's nesting limit, not by the caller's stack.
pub(crate) const STACK_SIZE: usize = 256 * 1024 * 1024;

/// Runs `task` on a thread with a known stack. A panic, which would be a
/// compiler bug, becomes an internal error instead of unwinding into the
/// caller.
fn with_stack<T: Send>(task: impl FnOnce() -> T + Send) -> Result<T, Error> {
    std::thread::scope(|scope| {
        let handle = std::thread::Builder::new()
            .name("nav-js".to_owned())
            .stack_size(STACK_SIZE)
            .spawn_scoped(scope, task)
            .map_err(|error| {
                Error::new(
                    ErrorKind::Internal,
                    format!("cannot start the compiler thread: {error}"),
                )
            })?;
        handle
            .join()
            .map_err(|_| Error::new(ErrorKind::Internal, "the compiler panicked"))
    })
}
