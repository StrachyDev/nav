// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The reference interpreter: runs the parsed script directly, looking at
//! the type of every value, as an engine without type information must.
//!
//! The compiled program is tested against it, and the benchmark measures the
//! compiler against it.

use std::sync::Arc;

use crate::ast::{BinaryOp, Expr, FuncId, Key, LogicalOp, SCRIPT, Script, Stmt, UnaryOp};
use crate::heap;
use crate::runtime::{Counters, Flow, Outcome};
use crate::value::{self, JsValue, Value};
use crate::{Error, ErrorKind, Limits};

pub(crate) fn run(script: &Script, limits: Limits) -> Result<Outcome, Error> {
    heap::begin_run(limits.max_objects);
    let result = run_values(script, limits);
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
    let mut machine = Machine {
        script,
        limits,
        steps: 0,
        depth: 0,
        nesting: 0,
        completion: JsValue::Undefined,
        counters: Counters::default(),
    };
    let entry = &script.functions[SCRIPT];
    let mut locals = vec![JsValue::Undefined; entry.locals.len()];
    machine.block(&entry.body, &mut locals, true)?;
    drop(locals);
    Ok((machine.completion.to_value(), machine.counters))
}

/// Deepest recursion of the interpreter, statements and expressions across
/// all calls, within the stack of the thread that runs scripts.
const MAX_RECURSION: usize = 8_000;

struct Machine<'a> {
    script: &'a Script,
    limits: Limits,
    steps: u64,
    depth: u32,
    /// Statements and expressions being evaluated, across calls.
    nesting: usize,
    completion: JsValue,
    counters: Counters,
}

impl Machine<'_> {
    fn block(&mut self, stmts: &[Stmt], locals: &mut [JsValue], top: bool) -> Result<Flow, Error> {
        for stmt in stmts {
            let flow = self.stmt(stmt, locals, top)?;
            if !matches!(flow, Flow::Normal) {
                return Ok(flow);
            }
        }
        Ok(Flow::Normal)
    }

    /// Evaluates a condition; its truthiness depends on its type.
    fn condition(&mut self, expr: &Expr, locals: &mut [JsValue]) -> Result<bool, Error> {
        let value = self.eval(expr, locals)?;
        self.counters.dynamic += 1;
        Ok(value::to_boolean(&value))
    }

    fn stmt(&mut self, stmt: &Stmt, locals: &mut [JsValue], top: bool) -> Result<Flow, Error> {
        self.nest()?;
        let flow = self.stmt_inner(stmt, locals, top);
        self.nesting -= 1;
        flow
    }

    fn stmt_inner(
        &mut self,
        stmt: &Stmt,
        locals: &mut [JsValue],
        top: bool,
    ) -> Result<Flow, Error> {
        self.limits.tick(&mut self.steps)?;
        match stmt {
            Stmt::Expr(expr) => {
                let result = self.eval(expr, locals)?;
                if top {
                    self.completion = result;
                }
            }
            Stmt::Declare { local, init } => {
                locals[*local] = match init {
                    Some(init) => self.eval(init, locals)?,
                    None => JsValue::Undefined,
                };
            }
            Stmt::If {
                condition,
                then,
                otherwise,
            } => {
                let branch = if self.condition(condition, locals)? {
                    then
                } else {
                    otherwise
                };
                return self.block(branch, locals, false);
            }
            Stmt::While { condition, body } => {
                while self.condition(condition, locals)? {
                    self.limits.tick(&mut self.steps)?;
                    match self.block(body, locals, false)? {
                        Flow::Break => break,
                        Flow::Return(result) => return Ok(Flow::Return(result)),
                        Flow::Normal | Flow::Continue => {}
                    }
                }
            }
            Stmt::For {
                init,
                condition,
                update,
                body,
            } => {
                self.block(init, locals, false)?;
                loop {
                    if let Some(condition) = condition
                        && !self.condition(condition, locals)?
                    {
                        break;
                    }
                    self.limits.tick(&mut self.steps)?;
                    match self.block(body, locals, false)? {
                        Flow::Break => break,
                        Flow::Return(result) => return Ok(Flow::Return(result)),
                        Flow::Normal | Flow::Continue => {}
                    }
                    if let Some(update) = update {
                        self.eval(update, locals)?;
                    }
                }
            }
            Stmt::Return(result) => {
                let result = match result {
                    Some(result) => self.eval(result, locals)?,
                    None => JsValue::Undefined,
                };
                return Ok(Flow::Return(result));
            }
            Stmt::Break => return Ok(Flow::Break),
            Stmt::Continue => return Ok(Flow::Continue),
            Stmt::Block(body) => return self.block(body, locals, top),
        }
        Ok(Flow::Normal)
    }

    /// Evaluates `expr`, counting the recursion: expression depth and call
    /// depth multiply, so each alone bounding the stack is not enough.
    fn eval(&mut self, expr: &Expr, locals: &mut [JsValue]) -> Result<JsValue, Error> {
        self.nest()?;
        let result = self.eval_expr(expr, locals);
        self.nesting -= 1;
        result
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

    fn eval_expr(&mut self, expr: &Expr, locals: &mut [JsValue]) -> Result<JsValue, Error> {
        Ok(match expr {
            Expr::Literal(literal) => JsValue::from(literal),
            Expr::Local(local) => locals[*local].clone(),
            Expr::Assign { local, op, value } => {
                let result = match op {
                    None => self.eval(value, locals)?,
                    Some(op) => {
                        // The variable is read before the right-hand side runs.
                        let old = locals[*local].clone();
                        let right = self.eval(value, locals)?;
                        self.counters.dynamic += 1;
                        value::binary_arith(*op, &old, &right)?
                    }
                };
                locals[*local] = result.clone();
                result
            }
            Expr::Update {
                local,
                increment,
                prefix,
            } => {
                self.counters.dynamic += 1;
                let old = value::to_number(&locals[*local])?;
                let new = if *increment { old + 1.0 } else { old - 1.0 };
                locals[*local] = JsValue::Number(new);
                JsValue::Number(if *prefix { new } else { old })
            }
            Expr::Unary { op, operand } => {
                let operand = self.eval(operand, locals)?;
                self.counters.dynamic += 1;
                match op {
                    UnaryOp::Minus => JsValue::Number(-value::to_number(&operand)?),
                    UnaryOp::Plus => JsValue::Number(value::to_number(&operand)?),
                    UnaryOp::Not => JsValue::Boolean(!value::to_boolean(&operand)),
                    UnaryOp::Typeof => JsValue::string(value::type_of(&operand)),
                }
            }
            Expr::Binary { op, left, right } => {
                let left = self.eval(left, locals)?;
                let right = self.eval(right, locals)?;
                self.counters.dynamic += 1;
                match op {
                    BinaryOp::Arith(op) => value::binary_arith(*op, &left, &right)?,
                    BinaryOp::Compare(op) => JsValue::Boolean(value::compare(*op, &left, &right)?),
                    BinaryOp::StrictEq => JsValue::Boolean(value::strict_equals(&left, &right)),
                    BinaryOp::StrictNe => JsValue::Boolean(!value::strict_equals(&left, &right)),
                }
            }
            Expr::Logical { op, left, right } => {
                let left = self.eval(left, locals)?;
                self.counters.dynamic += 1;
                let truthy = value::to_boolean(&left);
                let short_circuit = match op {
                    LogicalOp::And => !truthy,
                    LogicalOp::Or => truthy,
                };
                if short_circuit {
                    left
                } else {
                    self.eval(right, locals)?
                }
            }
            Expr::Conditional {
                condition,
                then,
                otherwise,
            } => {
                if self.condition(condition, locals)? {
                    self.eval(then, locals)?
                } else {
                    self.eval(otherwise, locals)?
                }
            }
            Expr::Call { callee, args } => {
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.eval(arg, locals)?);
                }
                self.call(*callee, values)?
            }
            Expr::Object(properties) => {
                let mut entries = Vec::with_capacity(properties.len());
                for (key, operand) in properties {
                    entries.push((Arc::clone(key), self.eval(operand, locals)?));
                }
                JsValue::Object(heap::new_object(entries)?)
            }
            Expr::Array(elements) => {
                let mut values = Vec::with_capacity(elements.len());
                for element in elements {
                    values.push(self.eval(element, locals)?);
                }
                JsValue::Object(heap::new_array(values)?)
            }
            Expr::Member { object, key } => {
                let receiver = self.eval(object, locals)?;
                let key = heap::property_key(&self.key_value(key, locals)?)?;
                self.counters.dynamic += 1;
                heap::get(&receiver, &key)?
            }
            Expr::AssignMember {
                object,
                key,
                op,
                value: operand,
            } => {
                let receiver = self.eval(object, locals)?;
                let key = self.key_value(key, locals)?;
                self.counters.dynamic += 1;
                match op {
                    // The right-hand side runs before the receiver is checked.
                    None => {
                        let result = self.eval(operand, locals)?;
                        heap::set(&receiver, &heap::property_key(&key)?, result.clone())?;
                        result
                    }
                    // The property is read before the right-hand side runs.
                    // The key converts once to read and again to write, after
                    // the right-hand side, which may have changed it.
                    Some(op) => {
                        let old = heap::get(&receiver, &heap::property_key(&key)?)?;
                        let right = self.eval(operand, locals)?;
                        let result = value::binary_arith(*op, &old, &right)?;
                        heap::set(&receiver, &heap::property_key(&key)?, result.clone())?;
                        result
                    }
                }
            }
            Expr::UpdateMember {
                object,
                key,
                increment,
                prefix,
            } => {
                let receiver = self.eval(object, locals)?;
                let key = heap::property_key(&self.key_value(key, locals)?)?;
                self.counters.dynamic += 1;
                let old = value::to_number(&heap::get(&receiver, &key)?)?;
                let new = if *increment { old + 1.0 } else { old - 1.0 };
                heap::set(&receiver, &key, JsValue::Number(new))?;
                JsValue::Number(if *prefix { new } else { old })
            }
        })
    }

    fn key_value(&mut self, key: &Key, locals: &mut [JsValue]) -> Result<JsValue, Error> {
        match key {
            Key::Static(name) => Ok(JsValue::String(Arc::clone(name))),
            Key::Computed(expr) => self.eval(expr, locals),
        }
    }

    fn call(&mut self, callee: FuncId, args: Vec<JsValue>) -> Result<JsValue, Error> {
        self.limits.tick(&mut self.steps)?;
        self.limits.check_depth(self.depth)?;
        let script = self.script;
        let function = &script.functions[callee];
        let mut locals = vec![JsValue::Undefined; function.locals.len()];
        for (slot, arg) in locals
            .iter_mut()
            .zip(args.into_iter().take(function.params))
        {
            *slot = arg;
        }
        self.depth += 1;
        let flow = self.block(&function.body, &mut locals, false);
        self.depth -= 1;
        Ok(match flow? {
            Flow::Return(result) => result,
            Flow::Normal | Flow::Break | Flow::Continue => JsValue::Undefined,
        })
    }
}
