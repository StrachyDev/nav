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

use std::sync::Arc;

use crate::ast::LogicalOp;
use crate::infer::SpecId;
use crate::ir::{DynamicOp, Expr, ExprKind, Spec, Stmt, Target};
use crate::native::{self, NativeCode, NativeContext};
use crate::runtime::{Counters, Flow, Outcome};
use crate::types::{Kind, TypeSet};
use crate::value::{self, Value};
use crate::{Error, ErrorKind, Limits};

pub(crate) fn run(
    specs: &[Spec],
    native: Option<&NativeCode>,
    limits: Limits,
    verify: bool,
) -> Result<Outcome, Error> {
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
        completion: Value::Undefined,
        counters: Counters::default(),
    };
    if let Some(code) = native
        && code.has(0)
    {
        let mut context = machine.native_context();
        code.call(0, &[], &mut context)?;
        return Ok(Outcome {
            value: native::completion(&context).unwrap_or(Value::Undefined),
            counters: machine.counters,
        });
    }
    let mut frame = Frame {
        spec: entry,
        locals: vec![Value::Undefined; entry.locals.len()],
    };
    machine.block(&entry.body, &mut frame)?;
    Ok(Outcome {
        value: machine.completion,
        counters: machine.counters,
    })
}

fn internal(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Internal, message)
}

fn mismatch(expected: TypeSet, found: &Value, place: &str) -> Error {
    internal(format!(
        "{place} typed {expected} received a {}",
        found.kind().name()
    ))
}

fn expect_kind(value: &Value, kind: Kind) -> Result<(), Error> {
    if value.kind() == kind {
        Ok(())
    } else {
        Err(mismatch(TypeSet::of(kind), value, "an operand"))
    }
}

struct Frame<'a> {
    spec: &'a Spec,
    locals: Vec<Value>,
}

struct Machine<'a> {
    specs: &'a [Spec],
    native: Option<&'a NativeCode>,
    limits: Limits,
    verify: bool,
    steps: u64,
    depth: u32,
    completion: Value,
    counters: Counters,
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
        args: &[Value],
    ) -> Result<Value, Error> {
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

    fn set(&self, frame: &mut Frame<'_>, local: usize, value: Value) -> Result<(), Error> {
        if self.verify && !frame.spec.locals[local].contains(value.kind()) {
            return Err(mismatch(frame.spec.locals[local], &value, "a variable"));
        }
        frame.locals[local] = value;
        Ok(())
    }

    fn block(&mut self, stmts: &[Stmt], frame: &mut Frame<'a>) -> Result<Flow, Error> {
        for stmt in stmts {
            let flow = self.stmt(stmt, frame)?;
            if !matches!(flow, Flow::Normal) {
                return Ok(flow);
            }
        }
        Ok(Flow::Normal)
    }

    fn stmt(&mut self, stmt: &Stmt, frame: &mut Frame<'a>) -> Result<Flow, Error> {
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
            Stmt::If {
                condition,
                then,
                otherwise,
            } => {
                let branch = if self.boolean(condition, frame)? {
                    then
                } else {
                    otherwise
                };
                return self.block(branch, frame);
            }
            Stmt::While { condition, body } => {
                while self.boolean(condition, frame)? {
                    self.limits.tick(&mut self.steps)?;
                    match self.block(body, frame)? {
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
                self.block(init, frame)?;
                loop {
                    if let Some(condition) = condition
                        && !self.boolean(condition, frame)?
                    {
                        break;
                    }
                    self.limits.tick(&mut self.steps)?;
                    match self.block(body, frame)? {
                        Flow::Break => break,
                        Flow::Return(result) => return Ok(Flow::Return(result)),
                        Flow::Normal | Flow::Continue => {}
                    }
                    if let Some(update) = update {
                        self.eval(update, frame)?;
                    }
                }
            }
            Stmt::Return(value) => return Ok(Flow::Return(self.eval(value, frame)?)),
            Stmt::Break => return Ok(Flow::Break),
            Stmt::Continue => return Ok(Flow::Continue),
        }
        Ok(Flow::Normal)
    }

    fn number(&mut self, expr: &Expr, frame: &mut Frame<'a>) -> Result<f64, Error> {
        match self.eval(expr, frame)? {
            Value::Number(number) => Ok(number),
            other => Err(mismatch(TypeSet::NUMBER, &other, "a number operand")),
        }
    }

    fn string(&mut self, expr: &Expr, frame: &mut Frame<'a>) -> Result<Arc<str>, Error> {
        match self.eval(expr, frame)? {
            Value::String(text) => Ok(text),
            other => Err(mismatch(TypeSet::STRING, &other, "a string operand")),
        }
    }

    fn boolean(&mut self, expr: &Expr, frame: &mut Frame<'a>) -> Result<bool, Error> {
        match self.eval(expr, frame)? {
            Value::Boolean(boolean) => Ok(boolean),
            other => Err(mismatch(TypeSet::BOOLEAN, &other, "a condition")),
        }
    }

    fn eval(&mut self, expr: &Expr, frame: &mut Frame<'a>) -> Result<Value, Error> {
        let result = match &expr.kind {
            ExprKind::Const(constant) => constant.clone(),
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
                            Value::Number(number) => *number,
                            other => return Err(mismatch(TypeSet::NUMBER, other, "an increment")),
                        }
                    }
                    Some(kind) => {
                        self.counters.typed += 1;
                        expect_kind(old, *kind)?;
                        value::to_number(old)
                    }
                    None => {
                        self.counters.dynamic += 1;
                        value::to_number(old)
                    }
                };
                let new = old + delta;
                self.set(frame, *local, Value::Number(new))?;
                Value::Number(if *prefix { new } else { old })
            }
            ExprKind::Arith { op, left, right } => {
                let left = self.number(left, frame)?;
                let right = self.number(right, frame)?;
                self.counters.typed += 1;
                Value::Number(value::arithmetic(*op, left, right))
            }
            ExprKind::Concat { left, right } => {
                let left = self.string(left, frame)?;
                let right = self.string(right, frame)?;
                self.counters.typed += 1;
                Value::String(value::concat(&left, &right))
            }
            ExprKind::NumberCompare { op, left, right } => {
                let left = self.number(left, frame)?;
                let right = self.number(right, frame)?;
                self.counters.typed += 1;
                Value::Boolean(value::compare_numbers(*op, left, right))
            }
            ExprKind::StringCompare { op, left, right } => {
                let left = self.string(left, frame)?;
                let right = self.string(right, frame)?;
                self.counters.typed += 1;
                Value::Boolean(value::compare_strings(*op, &left, &right))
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
                Value::Boolean(value::strict_equals(&left, &right) != *negate)
            }
            ExprKind::Negate(operand) => {
                let operand = self.number(operand, frame)?;
                self.counters.typed += 1;
                Value::Number(-operand)
            }
            ExprKind::Not(operand) => {
                let operand = self.boolean(operand, frame)?;
                self.counters.typed += 1;
                Value::Boolean(!operand)
            }
            ExprKind::TypeOf { from, value } => {
                let operand = self.eval(value, frame)?;
                if self.verify {
                    expect_kind(&operand, *from)?;
                }
                self.counters.typed += 1;
                Value::string(from.type_of())
            }
            ExprKind::Convert { to, from, value } => {
                let operand = self.eval(value, frame)?;
                if self.verify {
                    expect_kind(&operand, *from)?;
                }
                self.counters.typed += 1;
                match to {
                    Target::Number => Value::Number(value::to_number(&operand)),
                    Target::String => Value::String(value::to_js_string(&operand)),
                    Target::Boolean => Value::Boolean(value::to_boolean(&operand)),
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
                let truthy = value::to_boolean(&left);
                let short_circuit = match op {
                    LogicalOp::And => !truthy,
                    LogicalOp::Or => truthy,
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
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.eval(arg, frame)?);
                }
                for arg in extra {
                    self.eval(arg, frame)?;
                }
                self.call(*spec, values)?
            }
            ExprKind::Unreachable(operands) => {
                for operand in operands {
                    self.eval(operand, frame)?;
                }
                return Err(internal("reached a call the inference proved unreachable"));
            }
        };
        if self.verify && !expr.ty.contains(result.kind()) {
            return Err(mismatch(expr.ty, &result, "an expression"));
        }
        Ok(result)
    }

    fn dynamic(
        &mut self,
        op: DynamicOp,
        operands: &[Expr],
        frame: &mut Frame<'a>,
    ) -> Result<Value, Error> {
        let mut values = Vec::with_capacity(operands.len());
        for operand in operands {
            values.push(self.eval(operand, frame)?);
        }
        self.counters.dynamic += 1;
        Ok(match (op, values.as_slice()) {
            (DynamicOp::Add, [a, b]) => value::add(a, b),
            (DynamicOp::Compare(op), [a, b]) => Value::Boolean(value::compare(op, a, b)),
            (DynamicOp::StrictEquals { negate }, [a, b]) => {
                Value::Boolean(value::strict_equals(a, b) != negate)
            }
            (DynamicOp::ToNumber, [a]) => Value::Number(value::to_number(a)),
            (DynamicOp::ToBoolean, [a]) => Value::Boolean(value::to_boolean(a)),
            (DynamicOp::Typeof, [a]) => Value::string(value::type_of(a)),
            _ => {
                return Err(internal(
                    "a dynamic operation has the wrong number of operands",
                ));
            }
        })
    }

    fn call(&mut self, id: SpecId, args: Vec<Value>) -> Result<Value, Error> {
        self.limits.tick(&mut self.steps)?;
        self.limits.check_depth(self.depth)?;
        let specs = self.specs;
        let Some(spec) = specs.get(id) else {
            return Err(internal("a call names a missing specialisation"));
        };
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
            return self.call_native(code, id, &args);
        }
        let mut frame = Frame {
            spec,
            locals: vec![Value::Undefined; spec.locals.len()],
        };
        for (slot, arg) in frame.locals.iter_mut().zip(args) {
            *slot = arg;
        }
        self.depth += 1;
        let flow = self.block(&spec.body, &mut frame);
        self.depth -= 1;
        let result = match flow? {
            Flow::Return(result) => result,
            Flow::Normal | Flow::Break | Flow::Continue => Value::Undefined,
        };
        if self.verify && !spec.ret.contains(result.kind()) {
            return Err(mismatch(spec.ret, &result, "a return value"));
        }
        Ok(result)
    }
}
