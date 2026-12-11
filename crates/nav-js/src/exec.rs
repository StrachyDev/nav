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
use crate::heap;
use crate::infer::SpecId;
use crate::ir::{DynamicOp, Expr, ExprKind, PropKey, Spec, Stmt, Target};
use crate::native::{self, NativeCode, NativeContext};
use crate::runtime::{Counters, Flow, Outcome};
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
    let result = run_values(specs, native, limits, verify);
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
        counters: Counters::default(),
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
    };
    machine.block(&entry.body, &mut frame)?;
    Ok((machine.completion.to_value(), machine.counters))
}

fn internal(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Internal, message)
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
    locals: Vec<JsValue>,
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

    fn set(&self, frame: &mut Frame<'_>, local: usize, value: JsValue) -> Result<(), Error> {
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
            JsValue::Number(number) => Ok(number),
            other => Err(mismatch(TypeSet::NUMBER, &other, "a number operand")),
        }
    }

    fn string(&mut self, expr: &Expr, frame: &mut Frame<'a>) -> Result<Arc<str>, Error> {
        match self.eval(expr, frame)? {
            JsValue::String(text) => Ok(text),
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
                        value::to_number(old)?
                    }
                    None => {
                        self.counters.dynamic += 1;
                        value::to_number(old)?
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
                let left = self.string(left, frame)?;
                let right = self.string(right, frame)?;
                self.counters.typed += 1;
                JsValue::String(value::concat(&left, &right)?)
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
                JsValue::Boolean(value::compare_strings(*op, &left, &right))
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
                    Target::Number => JsValue::Number(value::to_number(&operand)?),
                    Target::String => JsValue::String(value::to_js_string(&operand)?),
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
            ExprKind::NewObject { keys, values } => {
                let mut entries = Vec::with_capacity(values.len());
                for (key, operand) in keys.iter().zip(values) {
                    entries.push((Arc::clone(key), self.eval(operand, frame)?));
                }
                JsValue::Object(heap::new_object(entries)?)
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
                let key = heap::property_key(&self.key_value(key, frame)?)?;
                self.counters.dynamic += 1;
                heap::get(&receiver, &key)?
            }
            ExprKind::SetProp {
                object,
                key,
                op,
                value: operand,
            } => {
                let receiver = self.eval(object, frame)?;
                let key = self.key_value(key, frame)?;
                self.counters.dynamic += 1;
                match op {
                    // The right-hand side runs before the receiver is checked.
                    None => {
                        let result = self.eval(operand, frame)?;
                        heap::set(&receiver, &heap::property_key(&key)?, result.clone())?;
                        result
                    }
                    // The property is read before the right-hand side runs.
                    // The key converts once to read and again to write, after
                    // the right-hand side, which may have changed it.
                    Some(op) => {
                        let old = heap::get(&receiver, &heap::property_key(&key)?)?;
                        let right = self.eval(operand, frame)?;
                        let result = value::binary_arith(*op, &old, &right)?;
                        heap::set(&receiver, &heap::property_key(&key)?, result.clone())?;
                        result
                    }
                }
            }
            ExprKind::IncrementProp {
                object,
                key,
                delta,
                prefix,
            } => {
                let receiver = self.eval(object, frame)?;
                let key = heap::property_key(&self.key_value(key, frame)?)?;
                self.counters.dynamic += 1;
                let old = value::to_number(&heap::get(&receiver, &key)?)?;
                let new = old + delta;
                heap::set(&receiver, &key, JsValue::Number(new))?;
                JsValue::Number(if *prefix { new } else { old })
            }
        };
        if self.verify && !expr.ty.contains(result.kind()) {
            return Err(mismatch(expr.ty, &result, "an expression"));
        }
        Ok(result)
    }

    fn key_value(&mut self, key: &PropKey, frame: &mut Frame<'a>) -> Result<JsValue, Error> {
        match key {
            PropKey::Static(name) => Ok(JsValue::String(Arc::clone(name))),
            PropKey::Computed(expr) => self.eval(expr, frame),
        }
    }

    fn dynamic(
        &mut self,
        op: DynamicOp,
        operands: &[Expr],
        frame: &mut Frame<'a>,
    ) -> Result<JsValue, Error> {
        let mut values = Vec::with_capacity(operands.len());
        for operand in operands {
            values.push(self.eval(operand, frame)?);
        }
        self.counters.dynamic += 1;
        Ok(match (op, values.as_slice()) {
            (DynamicOp::Add, [a, b]) => value::add(a, b)?,
            (DynamicOp::Compare(op), [a, b]) => JsValue::Boolean(value::compare(op, a, b)?),
            (DynamicOp::StrictEquals { negate }, [a, b]) => {
                JsValue::Boolean(value::strict_equals(a, b) != negate)
            }
            (DynamicOp::ToNumber, [a]) => JsValue::Number(value::to_number(a)?),
            (DynamicOp::ToBoolean, [a]) => JsValue::Boolean(value::to_boolean(a)),
            (DynamicOp::Typeof, [a]) => JsValue::string(value::type_of(a)),
            _ => {
                return Err(internal(
                    "a dynamic operation has the wrong number of operands",
                ));
            }
        })
    }

    fn call(&mut self, id: SpecId, args: Vec<JsValue>) -> Result<JsValue, Error> {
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
            locals: vec![JsValue::Undefined; spec.locals.len()],
        };
        for (slot, arg) in frame.locals.iter_mut().zip(args) {
            *slot = arg;
        }
        self.depth += 1;
        let flow = self.block(&spec.body, &mut frame);
        self.depth -= 1;
        let result = match flow? {
            Flow::Return(result) => result,
            Flow::Normal | Flow::Break | Flow::Continue => JsValue::Undefined,
        };
        if self.verify && !spec.ret.contains(result.kind()) {
            return Err(mismatch(spec.ret, &result, "a return value"));
        }
        Ok(result)
    }
}
