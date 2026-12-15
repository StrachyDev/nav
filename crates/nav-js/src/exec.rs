// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Runs the typed representation.
//!
//! Specialisations with machine code (see [`crate::native`]) are called
//! natively; this interpreter executes the others. Typed operations take
//! their operands without looking at their type; only `Dynamic` operations
//! dispatch.
//!
//! With `verify`, every interpreted value is also checked against the type
//! the inference gave it: a parameter, a stored variable, a returned value
//! and the result of each expression. A mismatch is reported as an internal
//! error, so the tests catch an unsound inference instead of a wrong result.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::sync::Arc;

use crate::ast::{ArithOp, FuncId, FunctionKind, LogicalOp, PropKind};
use crate::builtins::{self, Invoke};
use crate::heap::{self, Callable, DataKey, FunctionMeta, ObjectRef, PropertyHint, PropertyKey};
use crate::infer::SpecId;
use crate::ir::{
    Catch, ClassIr, DynamicOp, Expr, ExprKind, InitTarget, Place, PropKey, Spec, StaticKey, Stmt,
    Target,
};
use crate::native::{self, NativeCode, NativeContext};
use crate::runtime::{self, Counters, Flow, LoopStep, Outcome, Resume, Saved, Suspension};
use crate::types::{Kind, TypeSet};
use crate::value::{self, JsValue, Value};
use crate::{Error, ErrorKind, Limits};

pub(crate) fn run(
    specs: &[Spec],
    native: Option<&NativeCode>,
    limits: Limits,
    verify: bool,
) -> Result<Outcome, Error> {
    heap::begin_run(limits.max_objects);
    let result = heap::settle(run_values(specs, native, limits, verify));
    // Every value of the run is dropped by now, even after an error: the
    // final cycle pass frees what a failed run leaves behind.
    let memory = heap::end_run();
    let (value, counters) = result?;
    Ok(Outcome {
        value,
        counters,
        memory,
    })
}

fn run_values(
    specs: &[Spec],
    native: Option<&NativeCode>,
    limits: Limits,
    verify: bool,
) -> Result<(Value, Counters), Error> {
    let Some(entry) = specs.first() else {
        return Err(internal("the program has no entry point"));
    };
    let mut machine = Machine {
        specs,
        native,
        limits,
        verify,
        steps: 0,
        depth: 0,
        nesting: 0,
        completion: JsValue::Undefined,
        resume: None,
        counters: Counters::default(),
        globals: vec![None; entry.locals.len()],
        function_objects: HashMap::new(),
        realm_cells: Vec::new(),
        spare: Vec::new(),
    };
    if let Some(code) = native
        && code.has(0)
    {
        let mut context = machine.native_context();
        code.call(0, &[], &mut context)?;
        let value = native::completion(&context).unwrap_or(JsValue::Undefined);
        return Ok((value.to_value(), machine.counters));
    }
    let mut frame = Frame {
        spec: entry,
        locals: vec![JsValue::Undefined; entry.locals.len()],
        closure: None,
    };
    machine.block(&entry.body, &mut frame)?;
    // The microtasks the script queued, after its top-level code.
    builtins::run_jobs(&mut machine)?;
    Ok((machine.completion.to_value(), machine.counters))
}

fn internal(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Internal, message)
}

/// A typed concatenation whose operands are not both UTF-8 strings: a
/// string with a lone surrogate, or a value the inference got wrong.
#[inline(never)]
fn concat_rare(left: &JsValue, right: &JsValue) -> Result<JsValue, Error> {
    for operand in [left, right] {
        if !operand.is_string() {
            return Err(mismatch(TypeSet::STRING, operand, "a string operand"));
        }
    }
    value::concat_values(left, right)
}

fn mismatch(expected: TypeSet, found: &JsValue, place: &str) -> Error {
    internal(format!(
        "{place} typed {expected} received a {}",
        found.kind().name()
    ))
}

fn expect_kind(value: &JsValue, kind: Kind) -> Result<(), Error> {
    if value.kind() == kind {
        Ok(())
    } else {
        Err(mismatch(TypeSet::of(kind), value, "an operand"))
    }
}

struct Frame<'a> {
    spec: &'a Spec,
    /// The slots; a captured slot holds its cell.
    locals: Vec<JsValue>,
    /// The closure being run, whose elements are its captured cells.
    closure: Option<ObjectRef>,
}

fn type_error(message: String) -> Error {
    Error::new(ErrorKind::Uncaught, format!("TypeError: {message}"))
}

/// The hint of the sites whose key is computed, which have none of their
/// own: a guess shared by all of them.
static COMPUTED_HINT: PropertyHint = PropertyHint::new();

/// The key of a property access, in the forms the fast paths of the heap
/// and the long way take.
enum Access<'k> {
    /// A key written in the source, compiled with the hint of its site,
    /// and the key the long way takes, made the first time it does.
    Static(&'k StaticKey, OnceCell<PropertyKey>),
    /// A computed key, after `ToPropertyKey`.
    Computed(PropertyKey),
}

impl Access<'_> {
    /// The key the fast paths take, borrowed; `None` for a symbol, which
    /// always takes the long way.
    fn data(&self) -> Option<DataKey<'_>> {
        match self {
            Self::Static(key, _) => Some(key.data()),
            Self::Computed(key) => key.as_data(),
        }
    }

    /// Where the site last found its property.
    fn hint(&self) -> &PropertyHint {
        match self {
            Self::Static(key, _) => &key.hint,
            Self::Computed(_) => &COMPUTED_HINT,
        }
    }

    /// The key the long way takes. A written key makes it only there, once
    /// per visit of its site, so that the fast paths clone nothing.
    fn key(&self) -> &PropertyKey {
        match self {
            Self::Static(key, long) => long.get_or_init(|| key.property_key()),
            Self::Computed(key) => key,
        }
    }
}

/// Deepest recursion of the interpreter, statements and expressions across
/// all calls, within the stack of the thread that runs scripts.
const MAX_RECURSION: usize = 8_000;

struct Machine<'a> {
    specs: &'a [Spec],
    native: Option<&'a NativeCode>,
    limits: Limits,
    verify: bool,
    steps: u64,
    depth: u32,
    /// Statements and expressions being evaluated, across calls.
    nesting: usize,
    completion: JsValue,
    counters: Counters,
    /// The cells of the script's outermost variables that functions use.
    globals: Vec<Option<ObjectRef>>,
    /// The objects of the functions declared at the top level, created when
    /// first used as values.
    function_objects: HashMap<FuncId, ObjectRef>,
    /// While an async function resumes: the path down to its `await`.
    resume: Option<Resume>,
    /// In a realm, the cells of the script's outermost declarations, by
    /// slot, which the realm shares with its other scripts.
    realm_cells: Vec<Option<ObjectRef>>,
    /// Empty vectors left by finished calls, which later calls take for
    /// their arguments and slots: once warm, a call allocates nothing.
    /// They hold no values, so they keep no object alive.
    spare: Vec<Vec<JsValue>>,
}

/// Most vectors [`Machine::spare`] keeps, and the largest it keeps.
const MAX_SPARE: usize = 64;
const MAX_SPARE_CAPACITY: usize = 256;

/// Runs the top-level code of a script of a realm, `specs[entry]`, whose
/// outermost declarations live in `cells`, then the microtasks it queued.
/// The heap and every other script stay as they are.
pub(crate) fn run_realm(
    specs: &[Spec],
    entry: SpecId,
    limits: Limits,
    cells: Vec<(usize, ObjectRef)>,
) -> Result<Value, Error> {
    let Some(spec) = specs.get(entry) else {
        return Err(internal("the script has no entry point"));
    };
    let mut realm_cells = vec![None; spec.locals.len()];
    for (local, cell) in cells {
        if let Some(slot) = realm_cells.get_mut(local) {
            *slot = Some(cell);
        }
    }
    let mut machine = Machine {
        specs,
        native: None,
        limits,
        verify: true,
        steps: 0,
        depth: 0,
        nesting: 0,
        completion: JsValue::Undefined,
        resume: None,
        counters: Counters::default(),
        globals: Vec::new(),
        function_objects: HashMap::new(),
        realm_cells,
        spare: Vec::new(),
    };
    let mut frame = Frame {
        spec,
        locals: vec![JsValue::Undefined; spec.locals.len()],
        closure: None,
    };
    machine.block(&spec.body, &mut frame)?;
    builtins::run_jobs(&mut machine)?;
    Ok(machine.completion.to_value())
}

/// Runs a task of the realm's host, then the microtasks it queued.
pub(crate) fn run_host(
    specs: &[Spec],
    limits: Limits,
    task: crate::host::LocalTask,
) -> Result<Value, Error> {
    let mut machine = Machine {
        specs,
        native: None,
        limits,
        verify: true,
        steps: 0,
        depth: 0,
        nesting: 0,
        completion: JsValue::Undefined,
        resume: None,
        counters: Counters::default(),
        globals: Vec::new(),
        function_objects: HashMap::new(),
        realm_cells: Vec::new(),
        spare: Vec::new(),
    };
    crate::host::run(&mut machine, task)?;
    builtins::run_jobs(&mut machine)?;
    Ok(Value::Undefined)
}

/// Runs a task of a realm: calls `callback` with `args`, then the
/// microtasks it queued.
pub(crate) fn run_task(
    specs: &[Spec],
    limits: Limits,
    callback: &JsValue,
    args: Vec<JsValue>,
) -> Result<Value, Error> {
    let mut machine = Machine {
        specs,
        native: None,
        limits,
        verify: true,
        steps: 0,
        depth: 0,
        nesting: 0,
        completion: JsValue::Undefined,
        resume: None,
        counters: Counters::default(),
        globals: Vec::new(),
        function_objects: HashMap::new(),
        realm_cells: Vec::new(),
        spare: Vec::new(),
    };
    let value = machine.call_value(callback.clone(), JsValue::Undefined, args, "callback")?;
    builtins::run_jobs(&mut machine)?;
    Ok(value.to_value())
}

impl Invoke for Machine<'_> {
    fn invoke(
        &mut self,
        callee: &JsValue,
        this: JsValue,
        args: Vec<JsValue>,
        text: &str,
    ) -> Result<JsValue, Error> {
        self.call_value(callee.clone(), this, args, text)
    }

    fn charge(&mut self, work: usize) -> Result<(), Error> {
        let steps = u64::try_from(work / builtins::WORK_PER_STEP).unwrap_or(u64::MAX);
        self.steps = self.steps.saturating_add(steps);
        if self.steps > self.limits.max_steps {
            Err(Error::new(
                ErrorKind::Limit,
                "the script ran for too many steps",
            ))
        } else {
            Ok(())
        }
    }

    fn nest(&mut self) -> Result<(), Error> {
        Machine::nest(self)
    }

    fn unnest(&mut self) {
        self.nesting -= 1;
    }

    fn arguments(&mut self, capacity: usize) -> Vec<JsValue> {
        self.spare_vec(capacity)
    }

    fn construct(
        &mut self,
        callee: JsValue,
        args: Vec<JsValue>,
        text: &str,
    ) -> Result<JsValue, Error> {
        Machine::construct(self, callee.clone(), args, callee, text)
    }

    fn resume_async(
        &mut self,
        continuation: &ObjectRef,
        value: JsValue,
        rejected: bool,
    ) -> Result<JsValue, Error> {
        let saved = Saved::restore(continuation)?;
        let specs = self.specs;
        let Some(spec) = specs.get(saved.code) else {
            return Err(internal("a continuation names a missing specialisation"));
        };
        self.limits.check_depth(self.depth)?;
        let mut frame = Frame {
            spec,
            locals: saved.locals,
            closure: saved.callee,
        };
        self.resume = Some(Resume {
            path: saved.path,
            pos: 0,
            value,
            rejected,
        });
        self.depth += 1;
        let flow = self.block(&spec.body, &mut frame);
        self.depth -= 1;
        self.resume = None;
        self.settle_async(flow, saved.code, frame, &saved.promise)?;
        Ok(JsValue::Undefined)
    }
}

impl<'a> Machine<'a> {
    /// A context that hands the remaining steps and the current depth to
    /// native code.
    fn native_context(&self) -> NativeContext {
        NativeContext {
            fuel: i64::try_from(self.limits.max_steps.saturating_sub(self.steps))
                .unwrap_or(i64::MAX),
            depth: i64::from(self.depth),
            max_depth: i64::from(self.limits.call_depth()),
            ..NativeContext::default()
        }
    }

    /// Calls specialisation `id` in machine code, and counts the steps it
    /// used.
    fn call_native(
        &mut self,
        code: &NativeCode,
        id: SpecId,
        args: &[JsValue],
    ) -> Result<JsValue, Error> {
        let spec = &self.specs[id];
        let mut context = self.native_context();
        let fuel = context.fuel;
        let result = code.call(id, args, &mut context);
        let used = u64::try_from(fuel.saturating_sub(context.fuel)).unwrap_or(0);
        self.steps = self.steps.saturating_add(used);
        let bits = result?;
        native::from_bits(spec.ret, bits)
            .ok_or_else(|| internal("native code returned from a function that never returns"))
    }

    /// An empty vector with room for `capacity` values, reused if one is
    /// spare.
    fn spare_vec(&mut self, capacity: usize) -> Vec<JsValue> {
        match self.spare.pop() {
            Some(mut values) => {
                values.reserve(capacity);
                values
            }
            None => Vec::with_capacity(capacity),
        }
    }

    /// Empties `values`, dropping what it holds, and keeps it for a later
    /// call.
    fn recycle(&mut self, mut values: Vec<JsValue>) {
        values.clear();
        if self.spare.len() < MAX_SPARE && values.capacity() <= MAX_SPARE_CAPACITY {
            self.spare.push(values);
        }
    }

    fn set(&self, frame: &mut Frame<'_>, local: usize, value: JsValue) -> Result<(), Error> {
        if self.verify && !frame.spec.locals[local].contains(value.kind()) {
            return Err(mismatch(frame.spec.locals[local], &value, "a variable"));
        }
        frame.locals[local] = value;
        Ok(())
    }

    fn block(&mut self, stmts: &[Stmt], frame: &mut Frame<'a>) -> Result<Flow, Error> {
        // Resuming an async function starts at the statement it waited in.
        let start = self.resume_index().unwrap_or(0);
        for (index, stmt) in stmts.iter().enumerate().skip(start) {
            let flow = self.stmt(stmt, frame)?;
            if !matches!(flow, Flow::Normal) {
                return Ok(flow.within(index));
            }
        }
        Ok(Flow::Normal)
    }

    /// While an async function resumes, the next index of the path down to
    /// its `await`.
    fn resume_index(&mut self) -> Option<usize> {
        self.resume.as_mut().and_then(Resume::next)
    }

    fn stmt(&mut self, stmt: &Stmt, frame: &mut Frame<'a>) -> Result<Flow, Error> {
        self.nest()?;
        let flow = self.stmt_inner(stmt, frame);
        self.nesting -= 1;
        flow
    }

    fn stmt_inner(&mut self, stmt: &Stmt, frame: &mut Frame<'a>) -> Result<Flow, Error> {
        self.limits.tick(&mut self.steps)?;
        match stmt {
            Stmt::Expr { value, record } => {
                let result = self.eval(value, frame)?;
                if *record {
                    self.completion = result;
                }
            }
            Stmt::Set { local, value } => {
                let result = self.eval(value, frame)?;
                self.set(frame, *local, result)?;
            }
            Stmt::Init { local, value, .. } => {
                let result = self.eval(value, frame)?;
                let cell = self.cell(Place::Cell(*local), frame)?;
                heap::cell_init(&cell, result);
            }
            Stmt::Enter { locals, global } => self.enter(locals, *global, frame)?,
            Stmt::If {
                condition,
                then,
                otherwise,
            } => {
                let part = match self.resume_index() {
                    Some(part) => part,
                    None => usize::from(!self.boolean(condition, frame)?),
                };
                let branch = if part == 0 { then } else { otherwise };
                return Ok(self.block(branch, frame)?.within(part));
            }
            Stmt::While {
                condition,
                body,
                test_first,
                labels,
            } => {
                let mut resumed = self.resume_index().is_some();
                let mut first = true;
                loop {
                    if !resumed && (*test_first || !first) && !self.boolean(condition, frame)? {
                        break;
                    }
                    first = false;
                    resumed = false;
                    self.limits.tick(&mut self.steps)?;
                    match self.block(body, frame)?.in_loop(labels) {
                        LoopStep::Next => {}
                        LoopStep::Exit => break,
                        LoopStep::Propagate(flow) => return Ok(flow.within(0)),
                    }
                }
            }
            Stmt::For {
                init,
                condition,
                update,
                body,
                per_iteration,
                labels,
            } => {
                let mut resumed = self.resume_index().is_some();
                if !resumed {
                    self.block(init, frame)?;
                    self.copy_cells(per_iteration, frame)?;
                }
                loop {
                    if !resumed
                        && let Some(condition) = condition
                        && !self.boolean(condition, frame)?
                    {
                        break;
                    }
                    resumed = false;
                    self.limits.tick(&mut self.steps)?;
                    match self.block(body, frame)?.in_loop(labels) {
                        LoopStep::Next => {}
                        LoopStep::Exit => break,
                        LoopStep::Propagate(flow) => return Ok(flow.within(0)),
                    }
                    self.copy_cells(per_iteration, frame)?;
                    if let Some(update) = update {
                        self.eval(update, frame)?;
                    }
                }
            }
            Stmt::Switch {
                discriminant,
                cases,
                locals,
            } => {
                let start = match self.resume_index() {
                    Some(case) => Some(case),
                    None => {
                        let value = self.eval(discriminant, frame)?;
                        self.enter(locals, false, frame)?;
                        let mut start = None;
                        for (index, (test, _)) in cases.iter().enumerate() {
                            if let Some(test) = test
                                && value::strict_equals(&value, &self.eval(test, frame)?)
                            {
                                start = Some(index);
                                break;
                            }
                        }
                        start.or_else(|| cases.iter().position(|(test, _)| test.is_none()))
                    }
                };
                if let Some(start) = start {
                    for (offset, (_, body)) in cases[start..].iter().enumerate() {
                        match self.block(body, frame)? {
                            Flow::Normal => {}
                            Flow::Break(None) => return Ok(Flow::Normal),
                            other => return Ok(other.within(start + offset)),
                        }
                    }
                }
            }
            Stmt::Labeled { label, body } => {
                self.resume_index();
                return Ok(match self.block(body, frame)? {
                    Flow::Break(Some(other)) if other == *label => Flow::Normal,
                    other => other.within(0),
                });
            }
            Stmt::Await { local, value } => {
                // Arriving at the `await` being resumed: its value, or its
                // reason thrown here.
                if let Some(resume) = self.resume.take() {
                    if resume.rejected {
                        return Err(heap::throw(resume.value));
                    }
                    self.set(frame, *local, resume.value)?;
                    return Ok(Flow::Normal);
                }
                let value = self.eval(value, frame)?;
                let awaited = builtins::promise::promise_resolve(self, value)?;
                return Ok(Flow::Suspend(Box::new(Suspension {
                    path: Vec::new(),
                    awaited,
                })));
            }
            Stmt::Return(value) => return Ok(Flow::Return(self.eval(value, frame)?)),
            Stmt::Throw(value) => {
                let value = self.eval(value, frame)?;
                return Err(heap::throw(value));
            }
            Stmt::Try {
                body,
                catch,
                finalizer,
            } => return self.try_statement(body, catch.as_ref(), finalizer.as_deref(), frame),
            Stmt::Break(label) => return Ok(Flow::Break(label.clone())),
            Stmt::Continue(label) => return Ok(Flow::Continue(label.clone())),
        }
        Ok(Flow::Normal)
    }

    fn number(&mut self, expr: &Expr, frame: &mut Frame<'a>) -> Result<f64, Error> {
        match self.eval(expr, frame)? {
            JsValue::Number(number) => Ok(number),
            other => Err(mismatch(TypeSet::NUMBER, &other, "a number operand")),
        }
    }

    /// A string operand, in either form.
    fn string(&mut self, expr: &Expr, frame: &mut Frame<'a>) -> Result<JsValue, Error> {
        match self.eval(expr, frame)? {
            value @ (JsValue::String(_) | JsValue::IllFormed(_)) => Ok(value),
            other => Err(mismatch(TypeSet::STRING, &other, "a string operand")),
        }
    }

    fn boolean(&mut self, expr: &Expr, frame: &mut Frame<'a>) -> Result<bool, Error> {
        match self.eval(expr, frame)? {
            JsValue::Boolean(boolean) => Ok(boolean),
            other => Err(mismatch(TypeSet::BOOLEAN, &other, "a condition")),
        }
    }

    /// Evaluates `expr`, counting the recursion: expression depth and call
    /// depth multiply, so each alone bounding the stack is not enough.
    fn eval(&mut self, expr: &Expr, frame: &mut Frame<'a>) -> Result<JsValue, Error> {
        self.nest()?;
        let result = self.eval_expr(expr, frame);
        self.nesting -= 1;
        result
    }

    /// Counts the copy a concatenation made against the step limit: a
    /// long string built by repeated `+=` costs in proportion to its size.
    fn charge_string(&mut self, value: &JsValue) -> Result<(), Error> {
        if let JsValue::String(text) = value
            && text.len() > builtins::WORK_PER_STEP * 16
        {
            Invoke::charge(self, text.len())?;
        } else if let JsValue::IllFormed(units) = value
            && units.len() > builtins::WORK_PER_STEP * 16
        {
            Invoke::charge(self, units.len())?;
        }
        Ok(())
    }

    fn nest(&mut self) -> Result<(), Error> {
        self.nesting += 1;
        if self.nesting > MAX_RECURSION {
            Err(Error::new(
                ErrorKind::Limit,
                "the script recursed too deeply to run",
            ))
        } else {
            Ok(())
        }
    }

    fn eval_expr(&mut self, expr: &Expr, frame: &mut Frame<'a>) -> Result<JsValue, Error> {
        let result = match &expr.kind {
            ExprKind::Const(constant) => JsValue::from(constant),
            ExprKind::Local(local) => frame.locals[*local].clone(),
            ExprKind::Assign { local, value } => {
                let result = self.eval(value, frame)?;
                self.set(frame, *local, result.clone())?;
                result
            }
            ExprKind::Increment {
                local,
                delta,
                prefix,
                from,
            } => {
                let old = &frame.locals[*local];
                let old = match from {
                    Some(Kind::Number) => {
                        self.counters.typed += 1;
                        match old {
                            JsValue::Number(number) => *number,
                            other => return Err(mismatch(TypeSet::NUMBER, other, "an increment")),
                        }
                    }
                    Some(kind) => {
                        self.counters.typed += 1;
                        expect_kind(old, *kind)?;
                        let old = old.clone();
                        self.number_any(&old)?
                    }
                    None => {
                        self.counters.dynamic += 1;
                        let old = old.clone();
                        self.number_any(&old)?
                    }
                };
                let new = old + delta;
                self.set(frame, *local, JsValue::Number(new))?;
                JsValue::Number(if *prefix { new } else { old })
            }
            ExprKind::Arith { op, left, right } => {
                let left = self.number(left, frame)?;
                let right = self.number(right, frame)?;
                self.counters.typed += 1;
                JsValue::Number(value::arithmetic(*op, left, right))
            }
            ExprKind::Concat { left, right } => {
                let left = self.eval(left, frame)?;
                let right = self.eval(right, frame)?;
                self.counters.typed += 1;
                let result = match (left, right) {
                    (JsValue::String(left), JsValue::String(right)) => {
                        JsValue::String(value::concat(&left, &right)?)
                    }
                    (left, right) => concat_rare(&left, &right)?,
                };
                self.charge_string(&result)?;
                result
            }
            ExprKind::NumberCompare { op, left, right } => {
                let left = self.number(left, frame)?;
                let right = self.number(right, frame)?;
                self.counters.typed += 1;
                JsValue::Boolean(value::compare_numbers(*op, left, right))
            }
            ExprKind::StringCompare { op, left, right } => {
                let left = self.string(left, frame)?;
                let right = self.string(right, frame)?;
                self.counters.typed += 1;
                JsValue::Boolean(value::compare_string_values(*op, &left, &right))
            }
            ExprKind::Same {
                kind,
                negate,
                left,
                right,
            } => {
                let left = self.eval(left, frame)?;
                let right = self.eval(right, frame)?;
                if self.verify {
                    expect_kind(&left, *kind)?;
                    expect_kind(&right, *kind)?;
                }
                self.counters.typed += 1;
                JsValue::Boolean(value::strict_equals(&left, &right) != *negate)
            }
            ExprKind::Negate(operand) => {
                let operand = self.number(operand, frame)?;
                self.counters.typed += 1;
                JsValue::Number(-operand)
            }
            ExprKind::Not(operand) => {
                let operand = self.boolean(operand, frame)?;
                self.counters.typed += 1;
                JsValue::Boolean(!operand)
            }
            ExprKind::TypeOf { from, value } => {
                let operand = self.eval(value, frame)?;
                if self.verify {
                    expect_kind(&operand, *from)?;
                }
                self.counters.typed += 1;
                JsValue::string(from.type_of())
            }
            ExprKind::Convert { to, from, value } => {
                let operand = self.eval(value, frame)?;
                if self.verify {
                    expect_kind(&operand, *from)?;
                }
                self.counters.typed += 1;
                match to {
                    Target::Number => JsValue::Number(self.number_any(&operand)?),
                    Target::String => self.string_any(&operand)?,
                    Target::Boolean => JsValue::Boolean(value::to_boolean(&operand)),
                }
            }
            ExprKind::Dynamic { op, operands } => self.dynamic(*op, operands, frame)?,
            ExprKind::Logical {
                op,
                test,
                left,
                right,
            } => {
                let left = self.eval(left, frame)?;
                match test {
                    Some(kind) => {
                        if self.verify {
                            expect_kind(&left, *kind)?;
                        }
                        self.counters.typed += 1;
                    }
                    None => self.counters.dynamic += 1,
                }
                let short_circuit = match op {
                    LogicalOp::And => !value::to_boolean(&left),
                    LogicalOp::Or => value::to_boolean(&left),
                    LogicalOp::Nullish => !matches!(left, JsValue::Undefined | JsValue::Null),
                };
                if short_circuit {
                    left
                } else {
                    self.eval(right, frame)?
                }
            }
            ExprKind::Conditional {
                condition,
                then,
                otherwise,
            } => {
                if self.boolean(condition, frame)? {
                    self.eval(then, frame)?
                } else {
                    self.eval(otherwise, frame)?
                }
            }
            ExprKind::Call { spec, args, extra } => {
                // Room for the callee's slots: the arguments become them.
                let slots = self
                    .specs
                    .get(*spec)
                    .map_or(args.len(), |callee| callee.locals.len());
                let mut values = self.spare_vec(slots.max(args.len()));
                for arg in args {
                    values.push(self.eval(arg, frame)?);
                }
                for arg in extra {
                    self.eval(arg, frame)?;
                }
                self.call(*spec, values, JsValue::Undefined, None)?
            }
            ExprKind::Load { place, name } => {
                let cell = self.cell(*place, frame)?;
                heap::cell_get(&cell, name)?
            }
            ExprKind::Store { place, name, value } => {
                let result = self.eval(value, frame)?;
                let cell = self.cell(*place, frame)?;
                heap::cell_set(&cell, result.clone(), name)?;
                result
            }
            ExprKind::IncrementPlace {
                place,
                name,
                delta,
                prefix,
            } => {
                self.counters.dynamic += 1;
                let cell = self.cell(*place, frame)?;
                let old = heap::cell_get(&cell, name)?;
                let old = self.number_any(&old)?;
                let new = old + delta;
                heap::cell_set(&cell, JsValue::Number(new), name)?;
                JsValue::Number(if *prefix { new } else { old })
            }
            ExprKind::Closure { .. } | ExprKind::FunctionObject { .. } => {
                self.function_value(&expr.kind, frame)?
            }
            ExprKind::Global(global) => heap::global(*global)?,
            ExprKind::This { value, strict } => {
                let this = self.eval(value, frame)?;
                check_this(this, *strict)?
            }
            ExprKind::CallValue { .. } | ExprKind::CallMethod { .. } => {
                self.eval_call(&expr.kind, frame)?
            }
            ExprKind::Unbound(name) => return Err(unbound(name)),
            ExprKind::Fail(message) => {
                return Err(Error::new(ErrorKind::Uncaught, message.to_string()));
            }
            ExprKind::Sequence(exprs) => {
                let mut result = JsValue::Undefined;
                for expr in exprs {
                    result = self.eval(expr, frame)?;
                }
                result
            }
            ExprKind::OptionalChain(inner) => {
                self.chain(inner, frame)?.unwrap_or(JsValue::Undefined)
            }
            ExprKind::Optional(inner) => self.eval(inner, frame)?,
            ExprKind::Delete {
                object,
                key,
                strict,
            } => {
                let receiver = self.eval(object, frame)?;
                let key = self.prop_key(key, frame)?;
                self.counters.dynamic += 1;
                JsValue::Boolean(heap::delete_property(&receiver, key.key(), *strict)?)
            }
            ExprKind::New { callee, args, text } => self.eval_new(callee, args, text, frame)?,
            ExprKind::Intrinsic { op, args } => self.intrinsic(op, args, frame)?,
            ExprKind::Class(_)
            | ExprKind::SuperCall { .. }
            | ExprKind::SuperMember { .. }
            | ExprKind::InitFields { .. }
            | ExprKind::DefineField { .. } => self.eval_class_part(&expr.kind, frame)?,
            ExprKind::Unreachable(operands) => {
                for operand in operands {
                    self.eval(operand, frame)?;
                }
                return Err(internal("reached a call the inference proved unreachable"));
            }
            ExprKind::NewObject {
                keys,
                kinds,
                values,
            } => {
                // Plain data properties with written keys: one allocation.
                let plain = kinds.iter().all(|kind| *kind == PropKind::Data)
                    && keys.iter().all(|key| matches!(key, PropKey::Static(_)));
                if plain {
                    let mut entries = Vec::with_capacity(values.len());
                    for (key, operand) in keys.iter().zip(values) {
                        if let PropKey::Static(key) = key {
                            entries.push((Arc::clone(&key.name), self.eval(operand, frame)?));
                        }
                    }
                    return self.checked(expr, JsValue::Object(heap::new_object(entries)?));
                }
                let object = heap::new_object(Vec::new())?;
                for ((key, kind), operand) in keys.iter().zip(kinds).zip(values) {
                    if *kind == PropKind::Spread {
                        let source = self.eval(operand, frame)?;
                        builtins::intrinsic::copy_properties(self, &object, &source, &[])?;
                        continue;
                    }
                    let key = self.prop_key(key, frame)?;
                    let value = self.eval(operand, frame)?;
                    heap::define_literal(&object, key.key(), *kind, value)?;
                }
                JsValue::Object(object)
            }
            ExprKind::NewArray(elements) => {
                let mut values = Vec::with_capacity(elements.len());
                for element in elements {
                    values.push(self.eval(element, frame)?);
                }
                JsValue::Object(heap::new_array(values)?)
            }
            ExprKind::GetProp { object, key } => {
                let receiver = self.eval(object, frame)?;
                let key = self.prop_key(key, frame)?;
                self.counters.dynamic += 1;
                self.get_prop(&receiver, &key)?
            }
            ExprKind::SetProp {
                object,
                key,
                op,
                value: operand,
                strict,
            } => {
                let receiver = self.eval(object, frame)?;
                let key_value = match key {
                    PropKey::Static(_) => JsValue::Undefined,
                    PropKey::Computed(expr) => self.eval(expr, frame)?,
                };
                self.counters.dynamic += 1;
                match op {
                    // The right-hand side runs before the receiver is checked.
                    None => {
                        let result = self.eval(operand, frame)?;
                        let property = self.write_key(key, &key_value)?;
                        self.set_prop(&receiver, &property, result.clone(), *strict)?;
                        result
                    }
                    // The property is read before the right-hand side runs.
                    // The key converts once to read and again to write, after
                    // the right-hand side, which may have changed it.
                    Some(op) => {
                        let property = self.write_key(key, &key_value)?;
                        let old = self.get_prop(&receiver, &property)?;
                        let right = self.eval(operand, frame)?;
                        let result = self.arith_any(*op, &old, &right)?;
                        self.charge_string(&result)?;
                        // A written key is the same; a computed one converts
                        // again.
                        let property = match property {
                            Access::Static(..) => property,
                            Access::Computed(_) => self.write_key(key, &key_value)?,
                        };
                        self.set_prop(&receiver, &property, result.clone(), *strict)?;
                        result
                    }
                }
            }
            ExprKind::IncrementProp {
                object,
                key,
                delta,
                prefix,
                strict,
            } => {
                let receiver = self.eval(object, frame)?;
                let key = self.prop_key(key, frame)?;
                self.counters.dynamic += 1;
                let old = self.get_prop(&receiver, &key)?;
                let old = self.number_any(&old)?;
                let new = old + delta;
                self.set_prop(&receiver, &key, JsValue::Number(new), *strict)?;
                JsValue::Number(if *prefix { new } else { old })
            }
        };
        self.checked(expr, result)
    }

    /// `result`, checked against the type the inference gave `expr`.
    fn checked(&self, expr: &Expr, result: JsValue) -> Result<JsValue, Error> {
        if self.verify && !expr.ty.contains(result.kind()) {
            return Err(mismatch(expr.ty, &result, "an expression"));
        }
        Ok(result)
    }

    /// `value` as a property key, through the script's `toString` when it
    /// defines one.
    fn value_key(&mut self, value: &JsValue) -> Result<PropertyKey, Error> {
        if value.as_object().is_some() {
            return builtins::convert::property_key(self, value);
        }
        heap::property_key(value)
    }

    /// The key `key in object` looks for: an object key converts, through
    /// the script's `toString` when it defines one, once `object` is known
    /// to be an object.
    fn in_key(&mut self, key: &JsValue, object: &JsValue) -> Result<JsValue, Error> {
        if key.as_object().is_some() && object.as_object().is_some() {
            return self.string_any(key);
        }
        Ok(key.clone())
    }

    /// `ToNumber` of a value of any kind.
    fn number_any(&mut self, value: &JsValue) -> Result<f64, Error> {
        if value.as_object().is_some() {
            return builtins::convert::to_number(self, value);
        }
        value::to_number(value)
    }

    /// `ToString` of a value of any kind.
    fn string_any(&mut self, value: &JsValue) -> Result<JsValue, Error> {
        if let JsValue::IllFormed(_) = value {
            return Ok(value.clone());
        }
        if value.as_object().is_some() {
            return builtins::convert::to_string_value(self, value);
        }
        Ok(JsValue::String(value::to_js_string(value)?))
    }

    /// `a op b` on values of any kind: objects become primitives first.
    fn arith_any(&mut self, op: ArithOp, a: &JsValue, b: &JsValue) -> Result<JsValue, Error> {
        if a.as_object().is_some() || b.as_object().is_some() {
            let hint = if op == ArithOp::Add {
                builtins::convert::Hint::Default
            } else {
                builtins::convert::Hint::Number
            };
            let (a, b) = builtins::convert::operands(self, a, b, hint)?;
            return value::binary_arith(op, &a, &b);
        }
        value::binary_arith(op, a, b)
    }

    /// The key of a property access: the key compiled for a written one,
    /// or the one a computed key converts to.
    fn prop_key<'k>(
        &mut self,
        key: &'k PropKey,
        frame: &mut Frame<'a>,
    ) -> Result<Access<'k>, Error> {
        match key {
            PropKey::Static(key) => Ok(Access::Static(key, OnceCell::new())),
            PropKey::Computed(expr) => {
                let value = self.eval(expr, frame)?;
                Ok(Access::Computed(self.value_key(&value)?))
            }
        }
    }

    /// The key of a write, whose computed key was evaluated to `value`
    /// before the right-hand side: converted now, after it.
    fn write_key<'k>(&mut self, key: &'k PropKey, value: &JsValue) -> Result<Access<'k>, Error> {
        match key {
            PropKey::Static(key) => Ok(Access::Static(key, OnceCell::new())),
            PropKey::Computed(_) => Ok(Access::Computed(self.value_key(value)?)),
        }
    }

    /// `receiver[key]`: a data property or an element straight from the
    /// object, anything else (a symbol key included) through
    /// [`builtins::get`].
    fn get_prop(&mut self, receiver: &JsValue, key: &Access<'_>) -> Result<JsValue, Error> {
        if let Some(object) = receiver.as_object()
            && let Some(data) = key.data()
            && let Some(value) = heap::get_data(object, data, key.hint())
        {
            return Ok(value);
        }
        builtins::get(self, receiver, key.key())
    }

    /// `receiver[key] = value`: an existing writable data property or
    /// element straight into the object, anything else (a symbol key
    /// included) through [`builtins::set`].
    fn set_prop(
        &mut self,
        receiver: &JsValue,
        key: &Access<'_>,
        value: JsValue,
        strict: bool,
    ) -> Result<(), Error> {
        let value = match (receiver.as_object(), key.data()) {
            (Some(object), Some(data)) => match heap::set_data(object, data, value, key.hint()) {
                Ok(()) => return Ok(()),
                Err(value) => value,
            },
            _ => value,
        };
        builtins::set(self, receiver, key.key(), value, strict)
    }

    fn dynamic(
        &mut self,
        op: DynamicOp,
        operands: &[Expr],
        frame: &mut Frame<'a>,
    ) -> Result<JsValue, Error> {
        // One or two operands, kept on the stack: a vector here cost an
        // allocation for every dynamic operation.
        let single;
        let pair;
        let values: &[JsValue] = match operands {
            [a] => {
                single = [self.eval(a, frame)?];
                &single
            }
            [a, b] => {
                let a = self.eval(a, frame)?;
                pair = [a, self.eval(b, frame)?];
                &pair
            }
            _ => {
                for operand in operands {
                    self.eval(operand, frame)?;
                }
                return Err(internal(
                    "a dynamic operation has the wrong number of operands",
                ));
            }
        };
        self.counters.dynamic += 1;
        Ok(match (op, values) {
            // Two numbers, the usual case, without the conversions.
            (DynamicOp::Add, [JsValue::Number(a), JsValue::Number(b)]) => JsValue::Number(a + b),
            (DynamicOp::Compare(op), [JsValue::Number(a), JsValue::Number(b)]) => {
                JsValue::Boolean(value::compare_numbers(op, *a, *b))
            }
            (DynamicOp::Add, [a, b]) => {
                let result = builtins::convert::add(self, a, b)?;
                self.charge_string(&result)?;
                result
            }
            (DynamicOp::Compare(op), [a, b]) => {
                JsValue::Boolean(builtins::convert::compare(self, op, a, b)?)
            }
            (DynamicOp::StrictEquals { negate }, [a, b]) => {
                JsValue::Boolean(value::strict_equals(a, b) != negate)
            }
            (DynamicOp::LooseEquals { negate }, [a, b]) => {
                JsValue::Boolean(builtins::convert::loose_equals(self, a, b)? != negate)
            }
            (DynamicOp::In, [key, object]) => {
                let key = self.in_key(key, object)?;
                JsValue::Boolean(heap::has_in(&key, object)?)
            }
            (DynamicOp::InstanceOf, [value, constructor]) => {
                JsValue::Boolean(heap::instance_of(value, constructor)?)
            }
            (DynamicOp::ToString, [a]) => self.string_any(a)?,
            (DynamicOp::ToNumber, [a]) => JsValue::Number(self.number_any(a)?),
            (DynamicOp::ToBoolean, [a]) => JsValue::Boolean(value::to_boolean(a)),
            (DynamicOp::Typeof, [a]) => JsValue::string(value::type_of(a)),
            _ => {
                return Err(internal(
                    "a dynamic operation has the wrong number of operands",
                ));
            }
        })
    }

    /// Calls specialisation `id`. Missing arguments are `undefined` and
    /// extra ones are dropped; `callee` is the closure being called, if any.
    fn call(
        &mut self,
        id: SpecId,
        mut args: Vec<JsValue>,
        this: JsValue,
        callee: Option<ObjectRef>,
    ) -> Result<JsValue, Error> {
        self.limits.tick(&mut self.steps)?;
        self.limits.check_depth(self.depth)?;
        let specs = self.specs;
        let Some(spec) = specs.get(id) else {
            return Err(internal("a call names a missing specialisation"));
        };
        // Every argument, before the parameters take theirs.
        let arguments = match spec.arguments_local {
            Some((_, sloppy)) => Some(heap::new_arguments(
                args.clone(),
                if sloppy {
                    callee.clone().map(JsValue::Function)
                } else {
                    None
                },
            )?),
            None => None,
        };
        if spec.rest {
            let fixed = spec.params.len().saturating_sub(1);
            let extra = if args.len() > fixed {
                args.split_off(fixed)
            } else {
                Vec::new()
            };
            args.resize(fixed, JsValue::Undefined);
            args.push(JsValue::Object(heap::new_array(extra)?));
        } else {
            args.resize(spec.params.len(), JsValue::Undefined);
        }
        if self.verify {
            for (arg, ty) in args.iter().zip(spec.params.iter()) {
                if !ty.contains(arg.kind()) {
                    return Err(mismatch(*ty, arg, "a parameter"));
                }
            }
        }
        if let Some(code) = self.native
            && code.has(id)
        {
            let result = self.call_native(code, id, &args);
            self.recycle(args);
            return result;
        }
        // The parameters are the first slots: the arguments become the
        // slots, without a second vector.
        let mut locals = args;
        locals.resize(spec.locals.len(), JsValue::Undefined);
        let mut frame = Frame {
            spec,
            locals,
            closure: None,
        };
        // A derived constructor gets `new.target` where others get `this`.
        let this = if spec.derived {
            if let Some(local) = spec.new_target_local {
                frame.locals[local] = this;
            }
            JsValue::Undefined
        } else {
            this
        };
        if let Some(local) = spec.this_local {
            frame.locals[local] = this;
        }
        if let (Some(local), Some(callee)) = (spec.self_local, &callee) {
            frame.locals[local] = JsValue::Function(callee.clone());
        }
        if let (Some((local, _)), Some(arguments)) = (spec.arguments_local, arguments) {
            frame.locals[local] = JsValue::Object(arguments);
        }
        for &local in &spec.boxed {
            let value = std::mem::replace(&mut frame.locals[local], JsValue::Undefined);
            frame.locals[local] = JsValue::Object(heap::new_cell(Some(value))?);
        }
        if spec.derived
            && let Some(local) = spec.this_local
        {
            frame.locals[local] = JsValue::Object(heap::new_cell(None)?);
        }
        frame.closure = callee;
        self.depth += 1;
        let flow = self.block(&spec.body, &mut frame);
        self.depth -= 1;
        if spec.is_async {
            let promise = builtins::promise::new_promise()?;
            self.settle_async(flow, id, frame, &promise)?;
            return Ok(JsValue::Object(promise));
        }
        let mut result = match flow? {
            Flow::Return(result) => result,
            Flow::Normal | Flow::Break(_) | Flow::Continue(_) => JsValue::Undefined,
            Flow::Suspend(_) => return Err(internal("a function that is not async waited")),
        };
        if spec.derived {
            result = derived_result(result, spec.this_local.map(|local| &frame.locals[local]))?;
        }
        if self.verify && !spec.ret.contains(result.kind()) {
            return Err(mismatch(spec.ret, &result, "a return value"));
        }
        self.recycle(std::mem::take(&mut frame.locals));
        Ok(result)
    }

    /// Calls any value: a closure runs its generic specialisation, a
    /// built-in its Rust code, and a bound function its target.
    #[inline(never)]
    fn call_value(
        &mut self,
        mut callee: JsValue,
        mut this: JsValue,
        mut args: Vec<JsValue>,
        text: &str,
    ) -> Result<JsValue, Error> {
        loop {
            let JsValue::Function(function) = &callee else {
                return Err(type_error(format!("{text} is not a function")));
            };
            // A function of the script that is no class, without cloning
            // what it reports about itself.
            if let Some(spec) = heap::script_spec(function) {
                let function = function.clone();
                return self.call(spec, args, this, Some(function));
            }
            match heap::callable(function)? {
                Callable::Script { spec, meta, .. } => {
                    if meta.kind.is_class() {
                        return Err(class_call(&meta));
                    }
                    let function = function.clone();
                    return self.call(spec, args, this, Some(function));
                }
                Callable::Builtin(builtin) => {
                    self.limits.tick(&mut self.steps)?;
                    self.limits.check_depth(self.depth)?;
                    self.depth += 1;
                    let result = builtins::call(builtin, self, this, args, text);
                    self.depth -= 1;
                    return result;
                }
                Callable::Host { member, .. } => {
                    self.limits.tick(&mut self.steps)?;
                    self.limits.check_depth(self.depth)?;
                    self.depth += 1;
                    let result = crate::host::call(self, member, &this, args);
                    self.depth -= 1;
                    return result;
                }
                Callable::Bound { .. } => {
                    let (target, bound_this, mut bound_args) = heap::bound_parts(function)?;
                    bound_args.append(&mut args);
                    callee = target;
                    this = bound_this;
                    args = bound_args;
                }
            }
        }
    }

    /// Evaluates the inside of an optional chain: `None` when a `?.` found
    /// `null` or `undefined`, which ends the whole chain.
    #[inline(never)]
    fn chain(&mut self, expr: &Expr, frame: &mut Frame<'a>) -> Result<Option<JsValue>, Error> {
        match &expr.kind {
            ExprKind::Optional(inner) => Ok(self
                .chain(inner, frame)?
                .filter(|value| !matches!(value, JsValue::Undefined | JsValue::Null))),
            ExprKind::GetProp { object, key } => {
                let Some(receiver) = self.chain(object, frame)? else {
                    return Ok(None);
                };
                let key = self.prop_key(key, frame)?;
                self.counters.dynamic += 1;
                Ok(Some(self.get_prop(&receiver, &key)?))
            }
            ExprKind::CallMethod {
                object,
                key,
                args,
                text,
                optional,
            } => {
                let Some(receiver) = self.chain(object, frame)? else {
                    return Ok(None);
                };
                let key = self.prop_key(key, frame)?;
                let callee = self.get_prop(&receiver, &key)?;
                if *optional && matches!(callee, JsValue::Undefined | JsValue::Null) {
                    return Ok(None);
                }
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.eval(arg, frame)?);
                }
                self.counters.dynamic += 1;
                Ok(Some(self.call_value(callee, receiver, values, text)?))
            }
            ExprKind::CallValue {
                callee,
                args,
                text,
                optional,
            } => {
                let Some(callee) = self.chain(callee, frame)? else {
                    return Ok(None);
                };
                if *optional && matches!(callee, JsValue::Undefined | JsValue::Null) {
                    return Ok(None);
                }
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.eval(arg, frame)?);
                }
                self.counters.dynamic += 1;
                Ok(Some(self.call_value(
                    callee,
                    JsValue::Undefined,
                    values,
                    text,
                )?))
            }
            _ => Ok(Some(self.eval(expr, frame)?)),
        }
    }

    /// `callee(args)` and `object[key](args)`.
    #[inline(never)]
    fn eval_call(&mut self, kind: &ExprKind, frame: &mut Frame<'a>) -> Result<JsValue, Error> {
        let (callee, this, args, text) = match kind {
            ExprKind::CallValue {
                callee, args, text, ..
            } => (self.eval(callee, frame)?, JsValue::Undefined, args, text),
            ExprKind::CallMethod {
                object,
                key,
                args,
                text,
                ..
            } => {
                let receiver = self.eval(object, frame)?;
                let key = self.prop_key(key, frame)?;
                (self.get_prop(&receiver, &key)?, receiver, args, text)
            }
            _ => return Err(internal("not a call")),
        };
        let mut values = self.spare_vec(args.len());
        for arg in args {
            values.push(self.eval(arg, frame)?);
        }
        self.counters.dynamic += 1;
        self.call_value(callee, this, values, text)
    }

    /// Creates a closure, or returns the object of a top-level function.
    #[inline(never)]
    fn function_value(&mut self, kind: &ExprKind, frame: &Frame<'a>) -> Result<JsValue, Error> {
        match kind {
            ExprKind::Closure {
                func,
                spec,
                meta,
                captures,
            } => {
                let mut cells = Vec::with_capacity(captures.len());
                for place in captures {
                    cells.push(JsValue::Object(self.cell(*place, frame)?));
                }
                let callable = Callable::Script {
                    func: *func,
                    spec: *spec,
                    meta: Arc::clone(meta),
                };
                Ok(JsValue::Function(heap::new_function(callable, cells)?))
            }
            ExprKind::FunctionObject { func, spec, meta } => {
                if let Some(object) = self.function_objects.get(func) {
                    return Ok(JsValue::Function(object.clone()));
                }
                let callable = Callable::Script {
                    func: *func,
                    spec: *spec,
                    meta: Arc::clone(meta),
                };
                let object = heap::new_function(callable, Vec::new())?;
                self.function_objects.insert(*func, object.clone());
                Ok(JsValue::Function(object))
            }
            _ => Err(internal("not a function value")),
        }
    }

    /// The cell of a variable shared with closures.
    fn cell(&self, place: Place, frame: &Frame<'_>) -> Result<ObjectRef, Error> {
        match place {
            Place::Cell(local) => match frame.locals.get(local) {
                Some(JsValue::Object(cell)) => Ok(cell.clone()),
                _ => Err(internal("a captured slot has no cell")),
            },
            Place::Capture(index) => match &frame.closure {
                Some(closure) => heap::capture(closure, index),
                None => Err(internal("a capture outside a closure")),
            },
            Place::Global(local) => self
                .globals
                .get(local)
                .cloned()
                .flatten()
                .ok_or_else(|| internal("a global has no cell")),
        }
    }

    /// Entering a scope: fresh cells for its captured variables.
    fn enter(
        &mut self,
        locals: &[usize],
        global: bool,
        frame: &mut Frame<'a>,
    ) -> Result<(), Error> {
        for &local in locals {
            // A realm provides the cells of the outermost declarations.
            let cell = match self.realm_cells.get(local) {
                Some(Some(cell)) if global => cell.clone(),
                _ => heap::new_cell(None)?,
            };
            if global && let Some(slot) = self.globals.get_mut(local) {
                *slot = Some(cell.clone());
            }
            frame.locals[local] = JsValue::Object(cell);
        }
        Ok(())
    }

    /// `try`, kept out of [`Machine::stmt_inner`] so that its locals do not
    /// enlarge the frame of every statement.
    #[inline(never)]
    fn try_statement(
        &mut self,
        body: &[Stmt],
        catch: Option<&Catch>,
        finalizer: Option<&[Stmt]>,
        frame: &mut Frame<'a>,
    ) -> Result<Flow, Error> {
        // A waiting function resumes in the body (0) or the handler (1).
        let part = self.resume_index();
        let mut result = if part == Some(1)
            && let Some(Catch { body: handler, .. }) = catch
        {
            match self.block(handler, frame) {
                Ok(Flow::Suspend(suspension)) => return Ok(Flow::Suspend(suspension).within(1)),
                other => other,
            }
        } else {
            self.block(body, frame)
        };
        if let Ok(Flow::Suspend(_)) = result {
            return result.map(|flow| flow.within(0));
        }
        if part != Some(1)
            && let Some(Catch {
                param,
                body: handler,
            }) = catch
            && let Err(error) = &result
            && error.kind() == ErrorKind::Uncaught
        {
            let value = heap::caught(error)?;
            if let Some((local, captured)) = *param {
                if captured {
                    frame.locals[local] = JsValue::Object(heap::new_cell(Some(value))?);
                } else {
                    self.set(frame, local, value)?;
                }
            }
            result = self.block(handler, frame);
            if let Ok(Flow::Suspend(_)) = result {
                return result.map(|flow| flow.within(1));
            }
        }
        match finalizer {
            Some(finalizer) => self.finally(result, finalizer, frame),
            None => result,
        }
    }

    /// Runs `finalizer` after the rest of a `try` gave `result`, except
    /// after a limit or an unsupported construction, which end the run.
    fn finally(
        &mut self,
        result: Result<Flow, Error>,
        finalizer: &[Stmt],
        frame: &mut Frame<'a>,
    ) -> Result<Flow, Error> {
        if let Err(error) = &result
            && error.kind() != ErrorKind::Uncaught
        {
            return result;
        }
        let held = result.as_ref().err().and_then(heap::take_thrown);
        match self.block(finalizer, frame)? {
            Flow::Normal => {
                if let Err(error) = &result {
                    heap::put_back(error, held);
                }
                result
            }
            // A jump out of `finally` forgets what the rest of the `try` did.
            flow => Ok(flow),
        }
    }

    #[inline(never)]
    fn eval_new(
        &mut self,
        callee: &Expr,
        args: &[Expr],
        text: &str,
        frame: &mut Frame<'a>,
    ) -> Result<JsValue, Error> {
        let callee = self.eval(callee, frame)?;
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.eval(arg, frame)?);
        }
        self.counters.dynamic += 1;
        self.construct(callee.clone(), values, callee, text)
    }

    #[inline(never)]
    fn intrinsic(
        &mut self,
        op: &crate::ast::Intrinsic,
        args: &[Expr],
        frame: &mut Frame<'a>,
    ) -> Result<JsValue, Error> {
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.eval(arg, frame)?);
        }
        self.counters.dynamic += 1;
        builtins::intrinsic::run(op, self, values)
    }

    /// Classes and what their bodies use, kept out of
    /// [`Machine::eval_expr`] so that its frame stays small.
    #[inline(never)]
    fn eval_class_part(
        &mut self,
        kind: &ExprKind,
        frame: &mut Frame<'a>,
    ) -> Result<JsValue, Error> {
        match kind {
            ExprKind::Class(class) => self.class(class, frame),
            ExprKind::SuperCall {
                args,
                spread,
                this,
                new_target,
                fields,
            } => {
                let Some(active) = frame.closure.clone() else {
                    return Err(internal("`super()` outside a constructor"));
                };
                let parent = heap::prototype_of(&JsValue::Function(active.clone()))?;
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.eval(arg, frame)?);
                }
                if let Some(spread) = spread
                    && let JsValue::Object(array) = self.eval(spread, frame)?
                {
                    values.extend(heap::array_values(&array));
                }
                let new_target = self.eval(new_target, frame)?;
                if !heap::is_constructor_value(&parent)? {
                    return Err(super_not_constructor(&parent, &active));
                }
                let result = self.construct(parent, values, new_target, "super")?;
                let cell = self.cell(Place::Cell(*this), frame)?;
                if heap::cell_is_initialized(&cell) {
                    return Err(Error::new(
                        ErrorKind::Uncaught,
                        "ReferenceError: Super constructor may only be called once",
                    ));
                }
                heap::cell_init(&cell, result.clone());
                let fields = self.eval(fields, frame)?;
                if matches!(fields, JsValue::Function(_)) {
                    self.call_value(fields, result.clone(), Vec::new(), "")?;
                }
                Ok(result)
            }
            ExprKind::SuperMember {
                class,
                is_static,
                key,
                this,
                call,
            } => {
                let receiver = self.eval(this, frame)?;
                let key = self.prop_key(key, frame)?.key().clone();
                let class = self.eval(class, frame)?;
                let home = if *is_static {
                    class
                } else {
                    heap::get(&class, &PropertyKey::Name(Arc::from("prototype")))?
                };
                let holder = heap::prototype_of(&home)?;
                self.counters.dynamic += 1;
                let value = builtins::get_from(self, &holder, &receiver, &key)?;
                let Some((args, text)) = call else {
                    return Ok(value);
                };
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.eval(arg, frame)?);
                }
                self.call_value(value, receiver, values, text)
            }
            ExprKind::InitFields { fields, this } => {
                let fields = self.eval(fields, frame)?;
                if matches!(fields, JsValue::Function(_)) {
                    let this = self.eval(this, frame)?;
                    self.call_value(fields, this, Vec::new(), "")?;
                }
                Ok(JsValue::Undefined)
            }
            ExprKind::DefineField { key, value, this } => {
                let this = self.eval(this, frame)?;
                let value = self.eval(value, frame)?;
                heap::define_field(&this, key, value)?;
                Ok(JsValue::Undefined)
            }
            _ => Err(internal("not a part of a class")),
        }
    }

    /// Builds a class: its prototype, methods and accessors, its bindings,
    /// then its static fields.
    fn class(&mut self, class: &ClassIr, frame: &mut Frame<'a>) -> Result<JsValue, Error> {
        self.enter(&class.enter, false, frame)?;
        let (proto_parent, parent) = match &class.extends {
            Some(extends) => {
                let parent = self.eval(extends, frame)?;
                heap::class_parents(&parent)?
            }
            None => (JsValue::Undefined, None),
        };
        let constructor = self.eval(&class.constructor, frame)?;
        let prototype = heap::make_class(&constructor, &proto_parent, parent.as_ref())?;
        let Some(class_object) = constructor.as_object().cloned() else {
            return Err(internal("a class is not a function"));
        };
        for member in &class.members {
            let function = self.eval(&member.value, frame)?;
            let target = if member.is_static {
                &class_object
            } else {
                &prototype
            };
            heap::define_method(target, &member.key, member.kind, function)?;
        }
        for target in &class.bindings {
            self.init_target(*target, constructor.clone(), frame)?;
        }
        let fields = match &class.fields {
            Some(fields) => self.eval(fields, frame)?,
            None => JsValue::Undefined,
        };
        self.init_target(class.fields_binding, fields, frame)?;
        if let Some(static_fields) = &class.static_fields {
            let function = self.eval(static_fields, frame)?;
            self.call_value(function, constructor.clone(), Vec::new(), "")?;
        }
        Ok(constructor)
    }

    fn init_target(
        &mut self,
        target: InitTarget,
        value: JsValue,
        frame: &mut Frame<'a>,
    ) -> Result<(), Error> {
        match target {
            InitTarget::Local(local) => self.set(frame, local, value),
            InitTarget::Cell(local) => {
                let cell = self.cell(Place::Cell(local), frame)?;
                heap::cell_init(&cell, value);
                Ok(())
            }
        }
    }

    /// `new callee(args)`.
    #[inline(never)]
    fn construct(
        &mut self,
        mut callee: JsValue,
        mut args: Vec<JsValue>,
        mut new_target: JsValue,
        text: &str,
    ) -> Result<JsValue, Error> {
        loop {
            let JsValue::Function(function) = &callee else {
                return Err(type_error(format!("{text} is not a constructor")));
            };
            match heap::callable(function)? {
                Callable::Script { spec, meta, .. } => {
                    if !meta.kind.is_constructor() || meta.is_async {
                        return Err(type_error(format!("{text} is not a constructor")));
                    }
                    let function = function.clone();
                    // A derived constructor gets `this` from `super()`.
                    if meta.kind == FunctionKind::DerivedConstructor {
                        return self.call(spec, args, new_target, Some(function));
                    }
                    let this = heap::new_instance(&new_target)?;
                    let result = self.call(spec, args, this.clone(), Some(function))?;
                    return Ok(heap::constructed(result, this));
                }
                Callable::Builtin(builtin) => {
                    self.limits.tick(&mut self.steps)?;
                    self.limits.check_depth(self.depth)?;
                    self.depth += 1;
                    let result = builtins::construct(builtin, self, args, &new_target, text);
                    self.depth -= 1;
                    return result;
                }
                Callable::Host { member, .. } => {
                    self.limits.tick(&mut self.steps)?;
                    self.limits.check_depth(self.depth)?;
                    self.depth += 1;
                    let result =
                        crate::host::construct(self, member, function, args, &new_target, text);
                    self.depth -= 1;
                    return result;
                }
                Callable::Bound { .. } => {
                    let (target, _, mut bound_args) = heap::bound_parts(function)?;
                    if matches!(&new_target, JsValue::Function(other) if other.ptr_eq(function)) {
                        new_target = target.clone();
                    }
                    bound_args.append(&mut args);
                    callee = target;
                    args = bound_args;
                }
            }
        }
    }

    /// Settles the promise of an async function from how its body ended,
    /// or saves its frame to wait.
    fn settle_async(
        &mut self,
        flow: Result<Flow, Error>,
        id: SpecId,
        frame: Frame<'a>,
        promise: &ObjectRef,
    ) -> Result<(), Error> {
        let Frame {
            locals, closure, ..
        } = frame;
        let saved_promise = promise.clone();
        runtime::settle_async(self, flow, promise, move |path| Saved {
            callee: closure,
            promise: saved_promise,
            code: id,
            program: 0,
            path,
            locals,
        })
    }

    /// Gives each variable of a loop its own copy for the next iteration.
    fn copy_cells(&mut self, locals: &[usize], frame: &mut Frame<'a>) -> Result<(), Error> {
        for &local in locals {
            let cell = self.cell(Place::Cell(local), frame)?;
            let value = heap::cell_get(&cell, "")?;
            frame.locals[local] = JsValue::Object(heap::new_cell(Some(value))?);
        }
        Ok(())
    }
}

/// The error of calling a class without `new`.
fn class_call(meta: &FunctionMeta) -> Error {
    type_error(format!(
        "Class constructor {} cannot be invoked without 'new'",
        meta.name
    ))
}

/// The error of `super()` when the parent of the class is no constructor.
fn super_not_constructor(parent: &JsValue, active: &ObjectRef) -> Error {
    let name = heap::callable(active)
        .map(|callable| heap::function_name(Some(&callable)))
        .unwrap_or_default();
    let class = if name.is_empty() {
        "anonymous class".to_owned()
    } else {
        name.to_string()
    };
    let parent = heap::super_parent_shown(parent);
    type_error(format!(
        "Super constructor {parent} of {class} is not a constructor"
    ))
}

/// What a derived constructor returns: an object it returns, else the
/// object `super()` bound to `this`.
fn derived_result(result: JsValue, this: Option<&JsValue>) -> Result<JsValue, Error> {
    match result {
        JsValue::Object(_) | JsValue::Function(_) => Ok(result),
        JsValue::Undefined => match this {
            Some(JsValue::Object(cell)) => heap::cell_get(cell, "this"),
            _ => Err(internal("a derived constructor without `this`")),
        },
        _ => Err(type_error(
            "Derived constructors may only return object or undefined".to_owned(),
        )),
    }
}

/// The error of reading a name declared nowhere.
fn unbound(name: &str) -> Error {
    Error::new(
        ErrorKind::Uncaught,
        format!("ReferenceError: {name} is not defined"),
    )
}

/// Outside strict mode, a `this` that is not an object is replaced by the
/// global object or a wrapper object, which the engine does not have.
fn check_this(this: JsValue, strict: bool) -> Result<JsValue, Error> {
    if strict || this.as_object().is_some() {
        Ok(this)
    } else if matches!(this, JsValue::Undefined | JsValue::Null)
        && let Some(global) = crate::realm::global_object()
    {
        // In a realm, the global object.
        Ok(JsValue::Object(global))
    } else {
        Err(Error::new(
            ErrorKind::Unsupported,
            "`this` outside a method call (the global object or a wrapper) is not supported yet",
        ))
    }
}
