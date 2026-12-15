// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The reference interpreter: runs the parsed script directly, looking at
//! the type of every value, as an engine without type information must.
//!
//! The compiled program is tested against it, and the benchmark measures the
//! compiler against it.

use std::collections::HashMap;
use std::sync::Arc;

use crate::ast::{
    ArithOp, BinaryOp, Class, Expr, FuncId, FunctionKind, Ident, Key, LogicalOp, PropKind, SCRIPT,
    Script, Stmt, UnaryOp, Var,
};
use crate::builtins::{self, Invoke};
use crate::heap::{self, Callable, FunctionMeta, ObjectRef, PropertyKey};
use crate::ir::function_metas;
use crate::runtime::{self, Counters, Flow, LoopStep, Outcome, Resume, Saved, Suspension};
use crate::value::{self, JsValue, Value};
use crate::{Error, ErrorKind, Limits};

pub(crate) fn run(script: &Script, limits: Limits) -> Result<Outcome, Error> {
    heap::begin_run(limits.max_objects);
    let result = heap::settle(run_values(script, limits));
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

fn run_values(script: &Script, limits: Limits) -> Result<(Value, Counters), Error> {
    let entry = &script.functions[SCRIPT];
    let mut machine = Machine {
        scripts: std::slice::from_ref(script),
        metas: vec![function_metas(script)],
        limits,
        steps: 0,
        depth: 0,
        nesting: 0,
        completion: JsValue::Undefined,
        resume: None,
        counters: Counters::default(),
        globals: vec![None; entry.locals.len()],
        function_objects: HashMap::new(),
        realm_cells: Vec::new(),
    };
    let mut frame = Frame {
        func: SCRIPT,
        script: 0,
        locals: vec![JsValue::Undefined; entry.locals.len()],
        closure: None,
    };
    machine.block(&entry.body, &mut frame, true)?;
    // The microtasks the script queued, after its top-level code.
    builtins::run_jobs(&mut machine)?;
    drop(frame);
    Ok((machine.completion.to_value(), machine.counters))
}

/// Deepest recursion of the interpreter, statements and expressions across
/// all calls, within the stack of the thread that runs scripts.
const MAX_RECURSION: usize = 8_000;

struct Frame {
    func: FuncId,
    /// The script of `func`, in a realm.
    script: usize,
    /// The slots; a captured slot holds its cell.
    locals: Vec<JsValue>,
    /// The closure being run, whose elements are its captured cells.
    closure: Option<ObjectRef>,
}

struct Machine<'a> {
    /// The scripts, one outside a realm; functions are numbered by script.
    scripts: &'a [Script],
    metas: Vec<Vec<Arc<FunctionMeta>>>,
    limits: Limits,
    steps: u64,
    depth: u32,
    /// Statements and expressions being evaluated, across calls.
    nesting: usize,
    completion: JsValue,
    counters: Counters,
    globals: Vec<Option<ObjectRef>>,
    function_objects: HashMap<FuncId, ObjectRef>,
    /// While an async function resumes: the path down to its `await`.
    resume: Option<Resume>,
    /// In a realm, the cells of the outermost declarations of the script
    /// being run, by slot.
    realm_cells: Vec<Option<ObjectRef>>,
}

/// Runs the top-level code of script `index` of a realm, whose outermost
/// declarations live in `cells`, then the microtasks it queued. Functions
/// of the earlier scripts run as they were when they were created.
pub(crate) fn run_realm(
    scripts: &[Script],
    index: usize,
    limits: Limits,
    cells: Vec<(usize, ObjectRef)>,
) -> Result<Value, Error> {
    let Some(script) = scripts.get(index) else {
        return Err(internal("the realm has no such script"));
    };
    let entry = &script.functions[SCRIPT];
    let mut realm_cells = vec![None; entry.locals.len()];
    for (local, cell) in cells {
        if let Some(slot) = realm_cells.get_mut(local) {
            *slot = Some(cell);
        }
    }
    let mut machine = Machine {
        scripts,
        metas: scripts.iter().map(function_metas).collect(),
        limits,
        steps: 0,
        depth: 0,
        nesting: 0,
        completion: JsValue::Undefined,
        resume: None,
        counters: Counters::default(),
        globals: Vec::new(),
        function_objects: HashMap::new(),
        realm_cells,
    };
    let mut frame = Frame {
        func: SCRIPT,
        script: index,
        locals: vec![JsValue::Undefined; entry.locals.len()],
        closure: None,
    };
    machine.block(&entry.body, &mut frame, true)?;
    builtins::run_jobs(&mut machine)?;
    drop(frame);
    Ok(machine.completion.to_value())
}

/// Runs a task of the realm's host, then the microtasks it queued.
pub(crate) fn run_host(
    scripts: &[Script],
    limits: Limits,
    task: crate::host::LocalTask,
) -> Result<Value, Error> {
    let mut machine = Machine {
        scripts,
        metas: scripts.iter().map(function_metas).collect(),
        limits,
        steps: 0,
        depth: 0,
        nesting: 0,
        completion: JsValue::Undefined,
        resume: None,
        counters: Counters::default(),
        globals: Vec::new(),
        function_objects: HashMap::new(),
        realm_cells: Vec::new(),
    };
    crate::host::run(&mut machine, task)?;
    builtins::run_jobs(&mut machine)?;
    Ok(Value::Undefined)
}

/// Runs a task of a realm: calls `callback` with `args`, then the
/// microtasks it queued.
pub(crate) fn run_task(
    scripts: &[Script],
    limits: Limits,
    callback: &JsValue,
    args: Vec<JsValue>,
) -> Result<Value, Error> {
    let mut machine = Machine {
        scripts,
        metas: scripts.iter().map(function_metas).collect(),
        limits,
        steps: 0,
        depth: 0,
        nesting: 0,
        completion: JsValue::Undefined,
        resume: None,
        counters: Counters::default(),
        globals: Vec::new(),
        function_objects: HashMap::new(),
        realm_cells: Vec::new(),
    };
    let value = machine.call_value(callback.clone(), JsValue::Undefined, args, "callback")?;
    builtins::run_jobs(&mut machine)?;
    Ok(value.to_value())
}

fn internal(message: &str) -> Error {
    Error::new(ErrorKind::Internal, message)
}

fn type_error(message: String) -> Error {
    Error::new(ErrorKind::Uncaught, format!("TypeError: {message}"))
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
        let scripts = self.scripts;
        let Some(function) = scripts
            .get(saved.program)
            .and_then(|script| script.functions.get(saved.code))
        else {
            return Err(internal("a continuation names a missing function"));
        };
        self.limits.check_depth(self.depth)?;
        let mut frame = Frame {
            func: saved.code,
            script: saved.program,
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
        let flow = self.block(&function.body, &mut frame, false);
        self.depth -= 1;
        self.resume = None;
        self.settle_async(flow, frame, &saved.promise)?;
        Ok(JsValue::Undefined)
    }
}

impl Machine<'_> {
    fn block(&mut self, stmts: &[Stmt], frame: &mut Frame, top: bool) -> Result<Flow, Error> {
        // Resuming an async function starts at the statement it waited in.
        let start = self.resume_index().unwrap_or(0);
        for (index, stmt) in stmts.iter().enumerate().skip(start) {
            let flow = self.stmt(stmt, frame, top)?;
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

    /// Evaluates a condition; its truthiness depends on its type.
    fn condition(&mut self, expr: &Expr, frame: &mut Frame) -> Result<bool, Error> {
        let value = self.eval(expr, frame)?;
        self.counters.dynamic += 1;
        Ok(value::to_boolean(&value))
    }

    fn stmt(&mut self, stmt: &Stmt, frame: &mut Frame, top: bool) -> Result<Flow, Error> {
        self.nest()?;
        let flow = self.stmt_inner(stmt, frame, top);
        self.nesting -= 1;
        flow
    }

    fn stmt_inner(&mut self, stmt: &Stmt, frame: &mut Frame, top: bool) -> Result<Flow, Error> {
        self.limits.tick(&mut self.steps)?;
        match stmt {
            Stmt::Expr(expr) => {
                let result = self.eval(expr, frame)?;
                if top {
                    self.completion = result;
                }
            }
            Stmt::Declare { target, init, .. } => {
                let result = match init {
                    Some(init) => self.eval(init, frame)?,
                    None => JsValue::Undefined,
                };
                let Some(Var::Local(local)) = target.var else {
                    return Err(internal("a declaration was not resolved"));
                };
                if self.captured(frame, local) {
                    let (cell, _) = self.cell(Var::Local(local), frame)?;
                    heap::cell_init(&cell, result);
                } else {
                    frame.locals[local] = result;
                }
            }
            Stmt::FunctionDecl { .. } => {
                return Err(internal("a function declaration was not hoisted"));
            }
            Stmt::Enter { locals, global } => {
                for &local in locals {
                    if !self.captured(frame, local) {
                        continue;
                    }
                    // A realm provides the cells of the outermost declarations.
                    let cell = match self.realm_cells.get(local) {
                        Some(Some(cell)) if *global => cell.clone(),
                        _ => heap::new_cell(None)?,
                    };
                    if *global && let Some(slot) = self.globals.get_mut(local) {
                        *slot = Some(cell.clone());
                    }
                    frame.locals[local] = JsValue::Object(cell);
                }
            }
            Stmt::If {
                condition,
                then,
                otherwise,
            } => {
                let part = match self.resume_index() {
                    Some(part) => part,
                    None => usize::from(!self.condition(condition, frame)?),
                };
                let branch = if part == 0 { then } else { otherwise };
                return Ok(self.block(branch, frame, false)?.within(part));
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
                    if !resumed && (*test_first || !first) && !self.condition(condition, frame)? {
                        break;
                    }
                    first = false;
                    resumed = false;
                    self.limits.tick(&mut self.steps)?;
                    match self.block(body, frame, false)?.in_loop(labels) {
                        LoopStep::Next => {}
                        LoopStep::Exit => break,
                        LoopStep::Propagate(flow) => return Ok(flow.within(0)),
                    }
                }
            }
            Stmt::Var(declared) => {
                for (target, init) in declared {
                    let Some(init) = init else {
                        continue;
                    };
                    let Some(var) = target.var else {
                        return Err(internal("a `var` was not resolved"));
                    };
                    let result = self.eval(init, frame)?;
                    self.write(var, result, frame)?;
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
                        for &local in locals {
                            if self.captured(frame, local) {
                                frame.locals[local] = JsValue::Object(heap::new_cell(None)?);
                            }
                        }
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
                        match self.block(body, frame, false)? {
                            Flow::Normal => {}
                            Flow::Break(None) => return Ok(Flow::Normal),
                            other => return Ok(other.within(start + offset)),
                        }
                    }
                }
            }
            Stmt::Labeled { label, body } => {
                self.resume_index();
                return Ok(match self.block(body, frame, false)? {
                    Flow::Break(Some(other)) if other == *label => Flow::Normal,
                    other => other.within(0),
                });
            }
            Stmt::Await { temp, value } => {
                let Some(var) = temp.var else {
                    return Err(internal("an await was not resolved"));
                };
                // Arriving at the `await` being resumed: its value, or its
                // reason thrown here.
                if let Some(resume) = self.resume.take() {
                    if resume.rejected {
                        return Err(heap::throw(resume.value));
                    }
                    self.write(var, resume.value, frame)?;
                    return Ok(Flow::Normal);
                }
                let value = self.eval(value, frame)?;
                let awaited = builtins::promise::promise_resolve(self, value)?;
                return Ok(Flow::Suspend(Box::new(Suspension {
                    path: Vec::new(),
                    awaited,
                })));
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
                    self.block(init, frame, false)?;
                    self.copy_cells(per_iteration, frame)?;
                }
                loop {
                    if !resumed
                        && let Some(condition) = condition
                        && !self.condition(condition, frame)?
                    {
                        break;
                    }
                    resumed = false;
                    self.limits.tick(&mut self.steps)?;
                    match self.block(body, frame, false)?.in_loop(labels) {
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
            Stmt::Return(result) => {
                let result = match result {
                    Some(result) => self.eval(result, frame)?,
                    None => JsValue::Undefined,
                };
                return Ok(Flow::Return(result));
            }
            Stmt::Break(label) => return Ok(Flow::Break(label.clone())),
            Stmt::Continue(label) => return Ok(Flow::Continue(label.clone())),
            Stmt::Block(body) | Stmt::Sequence(body) => return self.block(body, frame, top),
            Stmt::Throw(value) => {
                let value = self.eval(value, frame)?;
                return Err(heap::throw(value));
            }
            Stmt::Try {
                body,
                param,
                handler,
                finalizer,
            } => {
                return self.try_statement(
                    body,
                    param.as_ref(),
                    handler.as_deref(),
                    finalizer.as_deref(),
                    frame,
                );
            }
        }
        Ok(Flow::Normal)
    }

    /// `try`, kept out of [`Machine::stmt_inner`] so that its locals do not
    /// enlarge the frame of every statement.
    #[inline(never)]
    fn try_statement(
        &mut self,
        body: &[Stmt],
        param: Option<&Ident>,
        handler: Option<&[Stmt]>,
        finalizer: Option<&[Stmt]>,
        frame: &mut Frame,
    ) -> Result<Flow, Error> {
        // A waiting function resumes in the body (0) or the handler (1).
        let part = self.resume_index();
        let mut result = if part == Some(1)
            && let Some(handler) = handler
        {
            match self.block(handler, frame, false) {
                Ok(Flow::Suspend(suspension)) => return Ok(Flow::Suspend(suspension).within(1)),
                other => other,
            }
        } else {
            self.block(body, frame, false)
        };
        if let Ok(Flow::Suspend(_)) = result {
            return result.map(|flow| flow.within(0));
        }
        if part != Some(1)
            && let Some(handler) = handler
            && let Err(error) = &result
            && error.kind() == ErrorKind::Uncaught
        {
            let value = heap::caught(error)?;
            if let Some(param) = param {
                let Some(Var::Local(local)) = param.var else {
                    return Err(internal("a caught name was not resolved"));
                };
                frame.locals[local] = if self.captured(frame, local) {
                    JsValue::Object(heap::new_cell(Some(value))?)
                } else {
                    value
                };
            }
            result = self.block(handler, frame, false);
            if let Ok(Flow::Suspend(_)) = result {
                return result.map(|flow| flow.within(1));
            }
        }
        let Some(finalizer) = finalizer else {
            return result;
        };
        // A limit or an unsupported construction ends the run at once.
        if let Err(error) = &result
            && error.kind() != ErrorKind::Uncaught
        {
            return result;
        }
        let held = result.as_ref().err().and_then(heap::take_thrown);
        match self.block(finalizer, frame, false)? {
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

    /// Evaluates `expr`, counting the recursion: expression depth and call
    /// depth multiply, so each alone bounding the stack is not enough.
    fn eval(&mut self, expr: &Expr, frame: &mut Frame) -> Result<JsValue, Error> {
        self.nest()?;
        let result = self.eval_expr(expr, frame);
        self.nesting -= 1;
        result
    }

    /// Counts the copy a concatenation made against the step limit: a
    /// long string built by repeated `+=` costs in proportion to its size.
    fn charge_string(&mut self, value: &JsValue) -> Result<(), Error> {
        let length = match value {
            JsValue::String(text) => text.len(),
            JsValue::IllFormed(units) => units.len(),
            _ => 0,
        };
        if length > builtins::WORK_PER_STEP * 16 {
            Invoke::charge(self, length)?;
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

    fn eval_expr(&mut self, expr: &Expr, frame: &mut Frame) -> Result<JsValue, Error> {
        Ok(match expr {
            Expr::Literal(literal) => JsValue::from(literal),
            Expr::Name(_) => return Err(internal("a name was not resolved")),
            Expr::Var(var) => self.read(*var, frame)?,
            Expr::Function(_) | Expr::FunctionRef(_) => self.function_value(expr, frame)?,
            Expr::Global(global) => heap::global(*global)?,
            Expr::This { var, strict, .. } => {
                let Some(var) = var else {
                    return Err(internal("`this` was not resolved"));
                };
                let this = self.read(*var, frame)?;
                let this = match (&this, crate::realm::global_object()) {
                    // In a realm, the global object.
                    (JsValue::Undefined | JsValue::Null, Some(global)) if !*strict => {
                        JsValue::Object(global)
                    }
                    _ => this,
                };
                if !*strict && this.as_object().is_none() {
                    return Err(Error::new(
                        ErrorKind::Unsupported,
                        "`this` outside a method call (the global object or a wrapper) is not supported yet",
                    ));
                }
                this
            }
            Expr::Assign { target, op, value } => {
                let Some(var) = target.var else {
                    return Err(internal("an assignment was not resolved"));
                };
                let result = match op {
                    None => self.eval(value, frame)?,
                    Some(op) => {
                        // The variable is read before the right-hand side runs.
                        let old = self.read(var, frame)?;
                        let right = self.eval(value, frame)?;
                        self.counters.dynamic += 1;
                        let result = self.arith_any(*op, &old, &right)?;
                        self.charge_string(&result)?;
                        result
                    }
                };
                self.write(var, result.clone(), frame)?;
                result
            }
            Expr::Update {
                target,
                increment,
                prefix,
            } => {
                let Some(var) = target.var else {
                    return Err(internal("an update was not resolved"));
                };
                self.counters.dynamic += 1;
                let old = self.read(var, frame)?;
                let old = self.number_any(&old)?;
                let new = if *increment { old + 1.0 } else { old - 1.0 };
                self.write(var, JsValue::Number(new), frame)?;
                JsValue::Number(if *prefix { new } else { old })
            }
            Expr::CallValue { .. } | Expr::CallMethod { .. } => self.eval_call(expr, frame)?,
            Expr::Fail(message) => {
                return Err(Error::new(ErrorKind::Uncaught, message.to_string()));
            }
            Expr::Unbound(name) => {
                return Err(Error::new(
                    ErrorKind::Uncaught,
                    format!("ReferenceError: {name} is not defined"),
                ));
            }
            Expr::Sequence(exprs) => {
                let mut result = JsValue::Undefined;
                for expr in exprs {
                    result = self.eval(expr, frame)?;
                }
                result
            }
            Expr::OptionalChain(inner) => self.chain(inner, frame)?.unwrap_or(JsValue::Undefined),
            Expr::Optional(inner) => self.eval(inner, frame)?,
            Expr::Delete {
                object,
                key,
                strict,
            } => {
                let receiver = self.eval(object, frame)?;
                let key = self.prop_key(key, frame)?;
                self.counters.dynamic += 1;
                JsValue::Boolean(heap::delete_property(&receiver, &key, *strict)?)
            }
            Expr::New { callee, args, text } => self.eval_new(callee, args, text, frame)?,
            Expr::Intrinsic { op, args } => self.intrinsic(op, args, frame)?,
            Expr::Spread(_) => return Err(internal("a spread was not rewritten")),
            Expr::Await(_) => return Err(internal("an await was not lifted")),
            Expr::Class(_)
            | Expr::SuperCall { .. }
            | Expr::SuperMember { .. }
            | Expr::InitFields { .. }
            | Expr::DefineField { .. } => self.eval_class_part(expr, frame)?,
            Expr::Unary { op, operand } => {
                let operand = self.eval(operand, frame)?;
                self.counters.dynamic += 1;
                match op {
                    UnaryOp::Minus => JsValue::Number(-self.number_any(&operand)?),
                    UnaryOp::Plus => JsValue::Number(self.number_any(&operand)?),
                    UnaryOp::Not => JsValue::Boolean(!value::to_boolean(&operand)),
                    UnaryOp::Typeof => JsValue::string(value::type_of(&operand)),
                    UnaryOp::Void => JsValue::Undefined,
                    UnaryOp::ToString => self.string_any(&operand)?,
                }
            }
            Expr::Binary { op, left, right } => {
                let left = self.eval(left, frame)?;
                let right = self.eval(right, frame)?;
                self.counters.dynamic += 1;
                match op {
                    BinaryOp::Arith(op) => {
                        let result = self.arith_any(*op, &left, &right)?;
                        self.charge_string(&result)?;
                        result
                    }
                    BinaryOp::Compare(op) => {
                        JsValue::Boolean(builtins::convert::compare(self, *op, &left, &right)?)
                    }
                    BinaryOp::StrictEq => JsValue::Boolean(value::strict_equals(&left, &right)),
                    BinaryOp::StrictNe => JsValue::Boolean(!value::strict_equals(&left, &right)),
                    BinaryOp::LooseEq => {
                        JsValue::Boolean(builtins::convert::loose_equals(self, &left, &right)?)
                    }
                    BinaryOp::LooseNe => {
                        JsValue::Boolean(!builtins::convert::loose_equals(self, &left, &right)?)
                    }
                    BinaryOp::In => {
                        let key = self.in_key(&left, &right)?;
                        JsValue::Boolean(heap::has_in(&key, &right)?)
                    }
                    BinaryOp::InstanceOf => JsValue::Boolean(heap::instance_of(&left, &right)?),
                }
            }
            Expr::Logical { op, left, right } => {
                let left = self.eval(left, frame)?;
                self.counters.dynamic += 1;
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
            Expr::Conditional {
                condition,
                then,
                otherwise,
            } => {
                if self.condition(condition, frame)? {
                    self.eval(then, frame)?
                } else {
                    self.eval(otherwise, frame)?
                }
            }
            Expr::Call { callee, args } => {
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.eval(arg, frame)?);
                }
                self.call((frame.script, *callee), values, JsValue::Undefined, None)?
            }
            Expr::Object(properties) => {
                let plain = properties.iter().all(|property| {
                    property.kind == PropKind::Data && matches!(property.key, Key::Static(_))
                });
                if plain {
                    let mut entries = Vec::with_capacity(properties.len());
                    for property in properties {
                        if let Key::Static(name) = &property.key {
                            entries.push((Arc::clone(name), self.eval(&property.value, frame)?));
                        }
                    }
                    return Ok(JsValue::Object(heap::new_object(entries)?));
                }
                let object = heap::new_object(Vec::new())?;
                for property in properties {
                    if property.kind == PropKind::Spread {
                        let source = self.eval(&property.value, frame)?;
                        builtins::intrinsic::copy_properties(self, &object, &source, &[])?;
                        continue;
                    }
                    let key = self.prop_key(&property.key, frame)?;
                    let value = self.eval(&property.value, frame)?;
                    heap::define_literal(&object, &key, property.kind, value)?;
                }
                JsValue::Object(object)
            }
            Expr::Array(elements) => {
                let mut values = Vec::with_capacity(elements.len());
                for element in elements {
                    values.push(self.eval(element, frame)?);
                }
                JsValue::Object(heap::new_array(values)?)
            }
            Expr::Member { object, key } => {
                let receiver = self.eval(object, frame)?;
                let key = self.prop_key(key, frame)?;
                self.counters.dynamic += 1;
                builtins::get(self, &receiver, &key)?
            }
            Expr::AssignMember {
                object,
                key,
                op,
                value: operand,
                strict,
            } => {
                let receiver = self.eval(object, frame)?;
                let key = self.key_value(key, frame)?;
                self.counters.dynamic += 1;
                match op {
                    // The right-hand side runs before the receiver is checked.
                    None => {
                        let result = self.eval(operand, frame)?;
                        let property = self.value_key(&key)?;
                        builtins::set(self, &receiver, &property, result.clone(), *strict)?;
                        result
                    }
                    // The property is read before the right-hand side runs.
                    // The key converts once to read and again to write, after
                    // the right-hand side, which may have changed it.
                    Some(op) => {
                        let property = self.value_key(&key)?;
                        let old = builtins::get(self, &receiver, &property)?;
                        let right = self.eval(operand, frame)?;
                        let result = self.arith_any(*op, &old, &right)?;
                        self.charge_string(&result)?;
                        let property = self.value_key(&key)?;
                        builtins::set(self, &receiver, &property, result.clone(), *strict)?;
                        result
                    }
                }
            }
            Expr::UpdateMember {
                object,
                key,
                increment,
                prefix,
                strict,
            } => {
                let receiver = self.eval(object, frame)?;
                let key = self.prop_key(key, frame)?;
                self.counters.dynamic += 1;
                let old = builtins::get(self, &receiver, &key)?;
                let old = self.number_any(&old)?;
                let new = if *increment { old + 1.0 } else { old - 1.0 };
                builtins::set(self, &receiver, &key, JsValue::Number(new), *strict)?;
                JsValue::Number(if *prefix { new } else { old })
            }
        })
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
        if value.as_object().is_some() {
            return builtins::convert::to_string_value(self, value);
        }
        value::to_string_value(value)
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

    fn prop_key(&mut self, key: &Key, frame: &mut Frame) -> Result<PropertyKey, Error> {
        let value = self.key_value(key, frame)?;
        self.value_key(&value)
    }

    fn key_value(&mut self, key: &Key, frame: &mut Frame) -> Result<JsValue, Error> {
        match key {
            Key::Static(name) => Ok(JsValue::String(Arc::clone(name))),
            Key::Computed(expr) => self.eval(expr, frame),
        }
    }

    fn captured(&self, frame: &Frame, local: usize) -> bool {
        self.scripts[frame.script].functions[frame.func].captured[local]
    }

    /// The cell of a variable shared with closures, with its name.
    fn cell(&self, var: Var, frame: &Frame) -> Result<(ObjectRef, Arc<str>), Error> {
        let script = &self.scripts[frame.script];
        let function = &script.functions[frame.func];
        match var {
            Var::Local(local) => match frame.locals.get(local) {
                Some(JsValue::Object(cell)) => {
                    Ok((cell.clone(), Arc::clone(&function.locals[local])))
                }
                _ => Err(internal("a captured slot has no cell")),
            },
            Var::Capture(index) => match &frame.closure {
                Some(closure) => Ok((
                    heap::capture(closure, index)?,
                    Arc::clone(&function.captures[index].name),
                )),
                None => Err(internal("a capture outside a closure")),
            },
            Var::Global(local) => match self.globals.get(local).cloned().flatten() {
                Some(cell) => Ok((cell, Arc::clone(&script.functions[SCRIPT].locals[local]))),
                None => Err(internal("a global has no cell")),
            },
        }
    }

    fn read(&self, var: Var, frame: &Frame) -> Result<JsValue, Error> {
        match var {
            Var::Local(local) if !self.captured(frame, local) => Ok(frame.locals[local].clone()),
            _ => {
                let (cell, name) = self.cell(var, frame)?;
                heap::cell_get(&cell, &name)
            }
        }
    }

    fn write(&self, var: Var, value: JsValue, frame: &mut Frame) -> Result<(), Error> {
        match var {
            Var::Local(local) if !self.captured(frame, local) => {
                frame.locals[local] = value;
                Ok(())
            }
            _ => {
                let (cell, name) = self.cell(var, frame)?;
                heap::cell_set(&cell, value, &name)
            }
        }
    }

    /// Settles the promise of an async function from how its body ended,
    /// or saves its frame to wait.
    fn settle_async(
        &mut self,
        flow: Result<Flow, Error>,
        frame: Frame,
        promise: &ObjectRef,
    ) -> Result<(), Error> {
        let Frame {
            func,
            script,
            locals,
            closure,
        } = frame;
        let saved_promise = promise.clone();
        runtime::settle_async(self, flow, promise, move |path| Saved {
            callee: closure,
            promise: saved_promise,
            code: func,
            program: script,
            path,
            locals,
        })
    }

    /// Gives each captured variable of a loop its own copy for the next
    /// iteration.
    fn copy_cells(&mut self, locals: &[usize], frame: &mut Frame) -> Result<(), Error> {
        for &local in locals {
            if !self.captured(frame, local) {
                continue;
            }
            let (cell, name) = self.cell(Var::Local(local), frame)?;
            let value = heap::cell_get(&cell, &name)?;
            frame.locals[local] = JsValue::Object(heap::new_cell(Some(value))?);
        }
        Ok(())
    }

    /// Creates a closure, or returns the object of a top-level function.
    #[inline(never)]
    /// A new closure of `func`, with the cells it captures.
    fn closure(&mut self, func: FuncId, frame: &Frame) -> Result<JsValue, Error> {
        let mut cells = Vec::new();
        let scripts = self.scripts;
        for capture in &scripts[frame.script].functions[func].captures {
            let (cell, _) = self.cell(capture.from, frame)?;
            cells.push(JsValue::Object(cell));
        }
        // The script of the function in place of a specialisation.
        let callable = Callable::Script {
            func,
            spec: frame.script,
            meta: Arc::clone(&self.metas[frame.script][func]),
        };
        Ok(JsValue::Function(heap::new_function(callable, cells)?))
    }

    fn function_value(&mut self, expr: &Expr, frame: &Frame) -> Result<JsValue, Error> {
        match expr {
            Expr::Function(func) => self.closure(*func, frame),
            Expr::FunctionRef(func) => {
                if let Some(object) = self.function_objects.get(func) {
                    return Ok(JsValue::Function(object.clone()));
                }
                let callable = Callable::Script {
                    func: *func,
                    spec: frame.script,
                    meta: Arc::clone(&self.metas[frame.script][*func]),
                };
                let object = heap::new_function(callable, Vec::new())?;
                self.function_objects.insert(*func, object.clone());
                Ok(JsValue::Function(object))
            }
            _ => Err(internal("not a function value")),
        }
    }

    /// Evaluates the inside of an optional chain: `None` when a `?.` found
    /// `null` or `undefined`, which ends the whole chain.
    #[inline(never)]
    fn chain(&mut self, expr: &Expr, frame: &mut Frame) -> Result<Option<JsValue>, Error> {
        match expr {
            Expr::Optional(inner) => Ok(self
                .chain(inner, frame)?
                .filter(|value| !matches!(value, JsValue::Undefined | JsValue::Null))),
            Expr::Member { object, key } => {
                let Some(receiver) = self.chain(object, frame)? else {
                    return Ok(None);
                };
                let key = self.prop_key(key, frame)?;
                self.counters.dynamic += 1;
                Ok(Some(builtins::get(self, &receiver, &key)?))
            }
            Expr::CallMethod {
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
                let callee = builtins::get(self, &receiver, &key)?;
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
            Expr::CallValue {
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
    fn eval_call(&mut self, expr: &Expr, frame: &mut Frame) -> Result<JsValue, Error> {
        let (callee, this, args, text) = match expr {
            Expr::CallValue {
                callee, args, text, ..
            } => (self.eval(callee, frame)?, JsValue::Undefined, args, text),
            Expr::CallMethod {
                object,
                key,
                args,
                text,
                ..
            } => {
                let receiver = self.eval(object, frame)?;
                let key = self.prop_key(key, frame)?;
                (builtins::get(self, &receiver, &key)?, receiver, args, text)
            }
            _ => return Err(internal("not a call")),
        };
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.eval(arg, frame)?);
        }
        self.counters.dynamic += 1;
        self.call_value(callee, this, values, text)
    }

    /// Calls any value: a closure runs its function, a built-in its Rust
    /// code, and a bound function its target.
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
            match heap::callable(function)? {
                Callable::Script { func, spec, meta } => {
                    if meta.kind.is_class() {
                        return Err(type_error(format!(
                            "Class constructor {} cannot be invoked without 'new'",
                            meta.name
                        )));
                    }
                    let function = function.clone();
                    return self.call((spec, func), args, this, Some(function));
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

    #[inline(never)]
    fn eval_new(
        &mut self,
        callee: &Expr,
        args: &[Expr],
        text: &str,
        frame: &mut Frame,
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
        frame: &mut Frame,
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
    fn eval_class_part(&mut self, expr: &Expr, frame: &mut Frame) -> Result<JsValue, Error> {
        match expr {
            Expr::Class(class) => self.class(class, frame),
            Expr::SuperCall {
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
                let Some(new_target) = new_target.var else {
                    return Err(internal("`new.target` was not resolved"));
                };
                let new_target = self.read(new_target, frame)?;
                if !heap::is_constructor_value(&parent)? {
                    let name = heap::callable(&active)
                        .map(|callable| heap::function_name(Some(&callable)))
                        .unwrap_or_default();
                    let class = if name.is_empty() {
                        "anonymous class".to_owned()
                    } else {
                        name.to_string()
                    };
                    let parent = heap::super_parent_shown(&parent);
                    return Err(type_error(format!(
                        "Super constructor {parent} of {class} is not a constructor"
                    )));
                }
                let result = self.construct(parent, values, new_target, "super")?;
                let Expr::This {
                    var: Some(this), ..
                } = **this
                else {
                    return Err(internal("`this` was not resolved"));
                };
                let (cell, _) = self.cell(this, frame)?;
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
            Expr::SuperMember {
                key,
                call,
                this,
                class,
                is_static,
            } => {
                let receiver = self.eval(this, frame)?;
                let key = self.prop_key(key, frame)?;
                let class = self.eval(class, frame)?;
                let home = if *is_static {
                    class
                } else {
                    heap::get(&class, &heap::PropertyKey::Name(Arc::from("prototype")))?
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
            Expr::InitFields { fields, this } => {
                let fields = self.eval(fields, frame)?;
                if matches!(fields, JsValue::Function(_)) {
                    let this = self.eval(this, frame)?;
                    self.call_value(fields, this, Vec::new(), "")?;
                }
                Ok(JsValue::Undefined)
            }
            Expr::DefineField { key, value, this } => {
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
    fn class(&mut self, class: &Class, frame: &mut Frame) -> Result<JsValue, Error> {
        for &local in &class.locals {
            if self.captured(frame, local) {
                frame.locals[local] = JsValue::Object(heap::new_cell(None)?);
            }
        }
        let (proto_parent, parent) = match &class.extends {
            Some(extends) => {
                let parent = self.eval(extends, frame)?;
                heap::class_parents(&parent)?
            }
            None => (JsValue::Undefined, None),
        };
        let constructor = self.closure(class.constructor, frame)?;
        let prototype = heap::make_class(&constructor, &proto_parent, parent.as_ref())?;
        let Some(class_object) = constructor.as_object().cloned() else {
            return Err(internal("a class is not a function"));
        };
        for member in &class.members {
            let function = self.closure(member.func, frame)?;
            let target = if member.is_static {
                &class_object
            } else {
                &prototype
            };
            heap::define_method(target, &member.key, member.kind, function)?;
        }
        for ident in class.name.iter().chain([&class.class_binding]) {
            self.init_var(ident.var, constructor.clone(), frame)?;
        }
        let fields = match class.fields {
            Some(func) => self.closure(func, frame)?,
            None => JsValue::Undefined,
        };
        self.init_var(class.fields_binding.var, fields, frame)?;
        if let Some(func) = class.static_fields {
            let function = self.closure(func, frame)?;
            self.call_value(function, constructor.clone(), Vec::new(), "")?;
        }
        Ok(constructor)
    }

    /// Gives a `let`-like binding its first value.
    fn init_var(
        &mut self,
        var: Option<Var>,
        value: JsValue,
        frame: &mut Frame,
    ) -> Result<(), Error> {
        let Some(Var::Local(local)) = var else {
            return Err(internal("a binding of a class was not resolved"));
        };
        if self.captured(frame, local) {
            let (cell, _) = self.cell(Var::Local(local), frame)?;
            heap::cell_init(&cell, value);
        } else {
            frame.locals[local] = value;
        }
        Ok(())
    }

    /// `new callee(args)`.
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
                Callable::Script { func, spec, meta } => {
                    if !meta.kind.is_constructor() || meta.is_async {
                        return Err(type_error(format!("{text} is not a constructor")));
                    }
                    let function = function.clone();
                    // A derived constructor gets `this` from `super()`.
                    if meta.kind == FunctionKind::DerivedConstructor {
                        return self.call((spec, func), args, new_target, Some(function));
                    }
                    let this = heap::new_instance(&new_target)?;
                    let result = self.call((spec, func), args, this.clone(), Some(function))?;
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

    /// Calls function `callee` of script `program`.
    fn call(
        &mut self,
        (program, callee): (usize, FuncId),
        args: Vec<JsValue>,
        this: JsValue,
        closure: Option<ObjectRef>,
    ) -> Result<JsValue, Error> {
        self.limits.tick(&mut self.steps)?;
        self.limits.check_depth(self.depth)?;
        let scripts = self.scripts;
        let Some(function) = scripts
            .get(program)
            .and_then(|script| script.functions.get(callee))
        else {
            return Err(internal("a call to a missing function"));
        };
        let mut args = args;
        // Every argument, before the parameters take theirs.
        let arguments = match function.arguments_local {
            Some(_) => Some(heap::new_arguments(
                args.clone(),
                if function.strict {
                    None
                } else {
                    closure.clone().map(JsValue::Function)
                },
            )?),
            None => None,
        };
        if function.rest {
            let fixed = function.params.saturating_sub(1);
            let extra = if args.len() > fixed {
                args.split_off(fixed)
            } else {
                Vec::new()
            };
            args.resize(fixed, JsValue::Undefined);
            args.push(JsValue::Object(heap::new_array(extra)?));
        }
        let mut frame = Frame {
            func: callee,
            script: program,
            locals: vec![JsValue::Undefined; function.locals.len()],
            closure: None,
        };
        for (slot, arg) in frame
            .locals
            .iter_mut()
            .zip(args.into_iter().take(function.params))
        {
            *slot = arg;
        }
        // A derived constructor gets `new.target` where others get `this`.
        let derived = function.kind == FunctionKind::DerivedConstructor;
        let this = if derived {
            if let Some(local) = function.new_target_local {
                frame.locals[local] = this;
            }
            JsValue::Undefined
        } else {
            this
        };
        if let Some(local) = function.this_local {
            frame.locals[local] = this;
        }
        if let (Some(local), Some(closure)) = (function.self_local, &closure) {
            frame.locals[local] = JsValue::Function(closure.clone());
        }
        if let (Some(local), Some(arguments)) = (function.arguments_local, arguments) {
            frame.locals[local] = JsValue::Object(arguments);
        }
        for local in (0..function.params)
            .chain(function.this_local)
            .chain(function.self_local)
            .chain(function.arguments_local)
        {
            if function.captured[local] {
                let value = std::mem::replace(&mut frame.locals[local], JsValue::Undefined);
                frame.locals[local] = JsValue::Object(heap::new_cell(Some(value))?);
            }
        }
        if derived && let Some(local) = function.this_local {
            frame.locals[local] = JsValue::Object(heap::new_cell(None)?);
        }
        frame.closure = closure;
        self.depth += 1;
        let flow = self.block(&function.body, &mut frame, false);
        self.depth -= 1;
        if function.is_async {
            let promise = builtins::promise::new_promise()?;
            self.settle_async(flow, frame, &promise)?;
            return Ok(JsValue::Object(promise));
        }
        let result = match flow? {
            Flow::Return(result) => result,
            Flow::Normal | Flow::Break(_) | Flow::Continue(_) => JsValue::Undefined,
            Flow::Suspend(_) => return Err(internal("a function that is not async waited")),
        };
        if !derived {
            return Ok(result);
        }
        // A derived constructor returns an object it returns, else `this`.
        match result {
            JsValue::Object(_) | JsValue::Function(_) => Ok(result),
            JsValue::Undefined => match function.this_local.map(|local| &frame.locals[local]) {
                Some(JsValue::Object(cell)) => heap::cell_get(cell, "this"),
                _ => Err(internal("a derived constructor without `this`")),
            },
            _ => Err(type_error(
                "Derived constructors may only return object or undefined".to_owned(),
            )),
        }
    }
}
