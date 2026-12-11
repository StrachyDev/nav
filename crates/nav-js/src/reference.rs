// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The reference interpreter: runs the parsed script directly, looking at
//! the type of every value, as an engine without type information must.
//!
//! The compiled program is tested against it, and the benchmark measures the
//! compiler against it.

use crate::ast::{ArithOp, BinaryOp, Expr, FuncId, LogicalOp, SCRIPT, Script, Stmt, UnaryOp};
use crate::runtime::{Counters, Flow, Outcome};
use crate::value::{self, Value};
use crate::{Error, Limits};

pub(crate) fn run(script: &Script, limits: Limits) -> Result<Outcome, Error> {
    let mut machine = Machine {
        script,
        limits,
        steps: 0,
        depth: 0,
        completion: Value::Undefined,
        counters: Counters::default(),
    };
    let entry = &script.functions[SCRIPT];
    let mut locals = vec![Value::Undefined; entry.locals.len()];
    machine.block(&entry.body, &mut locals, true)?;
    Ok(Outcome {
        value: machine.completion,
        counters: machine.counters,
    })
}

/// The `+`, `-`, `*`, `/` and `%` operators on any primitives.
fn arith(op: ArithOp, left: &Value, right: &Value) -> Value {
    match op {
        ArithOp::Add => value::add(left, right),
        op => Value::Number(value::arithmetic(
            op,
            value::to_number(left),
            value::to_number(right),
        )),
    }
}

struct Machine<'a> {
    script: &'a Script,
    limits: Limits,
    steps: u64,
    depth: u32,
    completion: Value,
    counters: Counters,
}

impl Machine<'_> {
    fn block(&mut self, stmts: &[Stmt], locals: &mut [Value], top: bool) -> Result<Flow, Error> {
        for stmt in stmts {
            let flow = self.stmt(stmt, locals, top)?;
            if !matches!(flow, Flow::Normal) {
                return Ok(flow);
            }
        }
        Ok(Flow::Normal)
    }

    /// Evaluates a condition; its truthiness depends on its type.
    fn condition(&mut self, expr: &Expr, locals: &mut [Value]) -> Result<bool, Error> {
        let value = self.eval(expr, locals)?;
        self.counters.dynamic += 1;
        Ok(value::to_boolean(&value))
    }

    fn stmt(&mut self, stmt: &Stmt, locals: &mut [Value], top: bool) -> Result<Flow, Error> {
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
                    None => Value::Undefined,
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
                    None => Value::Undefined,
                };
                return Ok(Flow::Return(result));
            }
            Stmt::Break => return Ok(Flow::Break),
            Stmt::Continue => return Ok(Flow::Continue),
            Stmt::Block(body) => return self.block(body, locals, top),
        }
        Ok(Flow::Normal)
    }

    fn eval(&mut self, expr: &Expr, locals: &mut [Value]) -> Result<Value, Error> {
        Ok(match expr {
            Expr::Literal(literal) => literal.clone(),
            Expr::Local(local) => locals[*local].clone(),
            Expr::Assign { local, op, value } => {
                let result = match op {
                    None => self.eval(value, locals)?,
                    Some(op) => {
                        // The variable is read before the right-hand side runs.
                        let old = locals[*local].clone();
                        let right = self.eval(value, locals)?;
                        self.counters.dynamic += 1;
                        arith(*op, &old, &right)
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
                let old = value::to_number(&locals[*local]);
                let new = if *increment { old + 1.0 } else { old - 1.0 };
                locals[*local] = Value::Number(new);
                Value::Number(if *prefix { new } else { old })
            }
            Expr::Unary { op, operand } => {
                let operand = self.eval(operand, locals)?;
                self.counters.dynamic += 1;
                match op {
                    UnaryOp::Minus => Value::Number(-value::to_number(&operand)),
                    UnaryOp::Plus => Value::Number(value::to_number(&operand)),
                    UnaryOp::Not => Value::Boolean(!value::to_boolean(&operand)),
                    UnaryOp::Typeof => Value::string(value::type_of(&operand)),
                }
            }
            Expr::Binary { op, left, right } => {
                let left = self.eval(left, locals)?;
                let right = self.eval(right, locals)?;
                self.counters.dynamic += 1;
                match op {
                    BinaryOp::Arith(op) => arith(*op, &left, &right),
                    BinaryOp::Compare(op) => Value::Boolean(value::compare(*op, &left, &right)),
                    BinaryOp::StrictEq => Value::Boolean(value::strict_equals(&left, &right)),
                    BinaryOp::StrictNe => Value::Boolean(!value::strict_equals(&left, &right)),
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
        })
    }

    fn call(&mut self, callee: FuncId, args: Vec<Value>) -> Result<Value, Error> {
        self.limits.tick(&mut self.steps)?;
        self.limits.check_depth(self.depth)?;
        let script = self.script;
        let function = &script.functions[callee];
        let mut locals = vec![Value::Undefined; function.locals.len()];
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
            Flow::Normal | Flow::Break | Flow::Continue => Value::Undefined,
        })
    }
}
