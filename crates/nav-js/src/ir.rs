// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The typed intermediate representation and the lowering that builds it.
//!
//! Each specialisation found by the inference is lowered separately. Where
//! the types of the operands are known, an operator becomes a typed
//! operation (`num.add`, `str.concat`, ...) and every implicit conversion
//! becomes an explicit `Convert` node, folded when its operand is a
//! constant. Where an operand is a union, a `Dynamic` operation keeps the
//! JavaScript semantics by dispatching on the value at run time.
//!
//! Lowering never drops a read of a variable: only operations on constants
//! are folded. Passes that reason about how a variable is used, such as
//! [`crate::reuse`], rely on seeing every read in the IR.

use crate::ast::{self, ArithOp, BinaryOp, CompareOp, FuncId, LogicalOp, SCRIPT, Script, UnaryOp};
use crate::infer::{Analysis, SpecId, call_key};
use crate::types::{self, Kind, TypeSet};
use crate::value::{self, Value};
use crate::{Error, ErrorKind};

/// Names kept for diagnostics.
#[derive(Debug)]
pub(crate) struct FunctionInfo {
    pub(crate) name: Box<str>,
    pub(crate) params: usize,
    pub(crate) locals: Vec<Box<str>>,
}

/// One specialisation: a function compiled for one combination of
/// parameter types.
#[derive(Debug)]
pub(crate) struct Spec {
    pub(crate) func: FuncId,
    pub(crate) params: Box<[TypeSet]>,
    pub(crate) locals: Vec<TypeSet>,
    pub(crate) ret: TypeSet,
    pub(crate) body: Vec<Stmt>,
}

#[derive(Debug)]
pub(crate) enum Stmt {
    /// An expression statement; `record` keeps its value as the result of
    /// the script.
    Expr {
        value: Expr,
        record: bool,
    },
    Set {
        local: usize,
        value: Expr,
    },
    If {
        condition: Expr,
        then: Vec<Stmt>,
        otherwise: Vec<Stmt>,
    },
    While {
        condition: Expr,
        body: Vec<Stmt>,
    },
    For {
        init: Vec<Stmt>,
        condition: Option<Expr>,
        update: Option<Expr>,
        body: Vec<Stmt>,
    },
    Return(Expr),
    Break,
    Continue,
}

/// An expression with the type of the values it produces.
#[derive(Debug)]
pub(crate) struct Expr {
    pub(crate) kind: ExprKind,
    pub(crate) ty: TypeSet,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Number,
    String,
    Boolean,
}

impl Target {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::String => "string",
            Self::Boolean => "boolean",
        }
    }

    fn ty(self) -> TypeSet {
        match self {
            Self::Number => TypeSet::NUMBER,
            Self::String => TypeSet::STRING,
            Self::Boolean => TypeSet::BOOLEAN,
        }
    }
}

/// Operations that look at the type of their operands at run time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DynamicOp {
    Add,
    Compare(CompareOp),
    StrictEquals { negate: bool },
    ToNumber,
    ToBoolean,
    Typeof,
}

impl DynamicOp {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Compare(op) => op.name(),
            Self::StrictEquals { negate: false } => "eq",
            Self::StrictEquals { negate: true } => "ne",
            Self::ToNumber => "to_number",
            Self::ToBoolean => "to_boolean",
            Self::Typeof => "typeof",
        }
    }
}

#[derive(Debug)]
pub(crate) enum ExprKind {
    Const(Value),
    Local(usize),
    Assign {
        local: usize,
        value: Box<Expr>,
    },
    /// `++` and `--`. `from` is the known kind of the variable, or `None`
    /// when its conversion to a number dispatches at run time.
    Increment {
        local: usize,
        delta: f64,
        prefix: bool,
        from: Option<Kind>,
    },
    /// Arithmetic on two numbers.
    Arith {
        op: ArithOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    /// Concatenation of two strings.
    Concat {
        left: Box<Expr>,
        right: Box<Expr>,
    },
    NumberCompare {
        op: CompareOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    StringCompare {
        op: CompareOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    /// `===` or `!==` on two values of the same known kind.
    Same {
        kind: Kind,
        negate: bool,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Negate(Box<Expr>),
    Not(Box<Expr>),
    /// `typeof` of a value of a known kind: the result does not depend on
    /// the value, but the operand is still evaluated and read.
    TypeOf {
        from: Kind,
        value: Box<Expr>,
    },
    /// An implicit conversion made explicit, from a known kind.
    Convert {
        to: Target,
        from: Kind,
        value: Box<Expr>,
    },
    Dynamic {
        op: DynamicOp,
        operands: Vec<Expr>,
    },
    /// `&&` or `||`; `test` is the known kind of the left operand.
    Logical {
        op: LogicalOp,
        test: Option<Kind>,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Conditional {
        condition: Box<Expr>,
        then: Box<Expr>,
        otherwise: Box<Expr>,
    },
    /// A call to a specialisation; `extra` arguments are evaluated and then
    /// dropped.
    Call {
        spec: SpecId,
        args: Vec<Expr>,
        extra: Vec<Expr>,
    },
    /// A call whose arguments never all produce a value: they are evaluated,
    /// and reaching the call itself would be a compiler bug.
    Unreachable(Vec<Expr>),
}

impl Expr {
    pub(crate) fn for_each_child(&self, f: &mut dyn FnMut(&Expr)) {
        match &self.kind {
            ExprKind::Const(_) | ExprKind::Local(_) | ExprKind::Increment { .. } => {}
            ExprKind::Assign { value, .. }
            | ExprKind::Negate(value)
            | ExprKind::Not(value)
            | ExprKind::TypeOf { value, .. }
            | ExprKind::Convert { value, .. } => f(value),
            ExprKind::Arith { left, right, .. }
            | ExprKind::Concat { left, right }
            | ExprKind::NumberCompare { left, right, .. }
            | ExprKind::StringCompare { left, right, .. }
            | ExprKind::Same { left, right, .. }
            | ExprKind::Logical { left, right, .. } => {
                f(left);
                f(right);
            }
            ExprKind::Conditional {
                condition,
                then,
                otherwise,
            } => {
                f(condition);
                f(then);
                f(otherwise);
            }
            ExprKind::Dynamic { operands, .. } | ExprKind::Unreachable(operands) => {
                for operand in operands {
                    f(operand);
                }
            }
            ExprKind::Call { args, extra, .. } => {
                for arg in args.iter().chain(extra) {
                    f(arg);
                }
            }
        }
    }

    pub(crate) fn for_each_child_mut(&mut self, f: &mut dyn FnMut(&mut Expr)) {
        match &mut self.kind {
            ExprKind::Const(_) | ExprKind::Local(_) | ExprKind::Increment { .. } => {}
            ExprKind::Assign { value, .. }
            | ExprKind::Negate(value)
            | ExprKind::Not(value)
            | ExprKind::TypeOf { value, .. }
            | ExprKind::Convert { value, .. } => f(value),
            ExprKind::Arith { left, right, .. }
            | ExprKind::Concat { left, right }
            | ExprKind::NumberCompare { left, right, .. }
            | ExprKind::StringCompare { left, right, .. }
            | ExprKind::Same { left, right, .. }
            | ExprKind::Logical { left, right, .. } => {
                f(left);
                f(right);
            }
            ExprKind::Conditional {
                condition,
                then,
                otherwise,
            } => {
                f(condition);
                f(then);
                f(otherwise);
            }
            ExprKind::Dynamic { operands, .. } | ExprKind::Unreachable(operands) => {
                for operand in operands {
                    f(operand);
                }
            }
            ExprKind::Call { args, extra, .. } => {
                for arg in args.iter_mut().chain(extra) {
                    f(arg);
                }
            }
        }
    }

    /// Returns whether the expression dispatches on a type at run time.
    pub(crate) fn is_dynamic(&self) -> bool {
        matches!(
            self.kind,
            ExprKind::Dynamic { .. }
                | ExprKind::Logical { test: None, .. }
                | ExprKind::Increment { from: None, .. }
        )
    }
}

/// Calls `f` on `expr` and on every expression below it.
pub(crate) fn visit(expr: &Expr, f: &mut dyn FnMut(&Expr)) {
    f(expr);
    expr.for_each_child(&mut |child| visit(child, f));
}

pub(crate) fn visit_mut(expr: &mut Expr, f: &mut dyn FnMut(&mut Expr)) {
    f(expr);
    expr.for_each_child_mut(&mut |child| visit_mut(child, f));
}

/// Calls `f` on every statement, nested ones included.
pub(crate) fn walk_stmts(stmts: &[Stmt], f: &mut dyn FnMut(&Stmt)) {
    for stmt in stmts {
        f(stmt);
        match stmt {
            Stmt::If {
                then, otherwise, ..
            } => {
                walk_stmts(then, f);
                walk_stmts(otherwise, f);
            }
            Stmt::While { body, .. } => walk_stmts(body, f),
            Stmt::For { init, body, .. } => {
                walk_stmts(init, f);
                walk_stmts(body, f);
            }
            Stmt::Expr { .. }
            | Stmt::Set { .. }
            | Stmt::Return(_)
            | Stmt::Break
            | Stmt::Continue => {}
        }
    }
}

/// Calls `f` on the root expression of every statement.
pub(crate) fn walk_exprs(stmts: &[Stmt], f: &mut dyn FnMut(&Expr)) {
    for stmt in stmts {
        match stmt {
            Stmt::Expr { value, .. } | Stmt::Set { value, .. } | Stmt::Return(value) => f(value),
            Stmt::If {
                condition,
                then,
                otherwise,
            } => {
                f(condition);
                walk_exprs(then, f);
                walk_exprs(otherwise, f);
            }
            Stmt::While { condition, body } => {
                f(condition);
                walk_exprs(body, f);
            }
            Stmt::For {
                init,
                condition,
                update,
                body,
            } => {
                walk_exprs(init, f);
                if let Some(condition) = condition {
                    f(condition);
                }
                if let Some(update) = update {
                    f(update);
                }
                walk_exprs(body, f);
            }
            Stmt::Break | Stmt::Continue => {}
        }
    }
}

pub(crate) fn walk_exprs_mut(stmts: &mut [Stmt], f: &mut dyn FnMut(&mut Expr)) {
    for stmt in stmts {
        match stmt {
            Stmt::Expr { value, .. } | Stmt::Set { value, .. } | Stmt::Return(value) => f(value),
            Stmt::If {
                condition,
                then,
                otherwise,
            } => {
                f(condition);
                walk_exprs_mut(then, f);
                walk_exprs_mut(otherwise, f);
            }
            Stmt::While { condition, body } => {
                f(condition);
                walk_exprs_mut(body, f);
            }
            Stmt::For {
                init,
                condition,
                update,
                body,
            } => {
                walk_exprs_mut(init, f);
                if let Some(condition) = condition {
                    f(condition);
                }
                if let Some(update) = update {
                    f(update);
                }
                walk_exprs_mut(body, f);
            }
            Stmt::Break | Stmt::Continue => {}
        }
    }
}

/// Lowers every specialisation of `analysis`, keeping their identifiers.
pub(crate) fn lower(script: &Script, analysis: &Analysis) -> Result<Vec<Spec>, Error> {
    analysis
        .specs
        .iter()
        .map(|info| {
            let lowerer = Lowerer {
                script,
                analysis,
                locals: &info.locals,
                is_script: info.key.func == SCRIPT,
            };
            Ok(Spec {
                func: info.key.func,
                params: info.key.params.clone(),
                locals: info.locals.clone(),
                ret: info.ret,
                body: lowerer.block(&script.functions[info.key.func].body, true)?,
            })
        })
        .collect()
}

/// Keeps the specialisations reachable from the script, renumbered in their
/// original order.
pub(crate) fn compact(specs: Vec<Spec>) -> Vec<Spec> {
    let live = reachable(&specs);
    let mut map = vec![0; specs.len()];
    let mut next = 0;
    for (old, keep) in live.iter().enumerate() {
        if *keep {
            map[old] = next;
            next += 1;
        }
    }
    let mut kept = Vec::with_capacity(next);
    for (old, mut spec) in specs.into_iter().enumerate() {
        if !live[old] {
            continue;
        }
        walk_exprs_mut(&mut spec.body, &mut |root| {
            visit_mut(root, &mut |expr| {
                if let ExprKind::Call { spec, .. } = &mut expr.kind {
                    *spec = map[*spec];
                }
            });
        });
        kept.push(spec);
    }
    kept
}

/// Marks the specialisations the script can reach through calls.
pub(crate) fn reachable(specs: &[Spec]) -> Vec<bool> {
    let mut live = vec![false; specs.len()];
    let mut stack = vec![0];
    while let Some(id) = stack.pop() {
        if id >= specs.len() || live[id] {
            continue;
        }
        live[id] = true;
        walk_exprs(&specs[id].body, &mut |root| {
            visit(root, &mut |expr| {
                if let ExprKind::Call { spec, .. } = &expr.kind {
                    stack.push(*spec);
                }
            });
        });
    }
    live
}

/// Counts the operations that still dispatch on a type at run time.
pub(crate) fn count_dynamic(specs: &[Spec]) -> usize {
    let mut count = 0;
    for spec in specs {
        walk_exprs(&spec.body, &mut |root| {
            visit(root, &mut |expr| {
                if expr.is_dynamic() {
                    count += 1;
                }
            });
        });
    }
    count
}

struct Lowerer<'a> {
    script: &'a Script,
    analysis: &'a Analysis,
    locals: &'a [TypeSet],
    is_script: bool,
}

impl Lowerer<'_> {
    fn block(&self, stmts: &[ast::Stmt], top: bool) -> Result<Vec<Stmt>, Error> {
        let mut out = Vec::new();
        for stmt in stmts {
            self.stmt(stmt, top, &mut out)?;
        }
        Ok(out)
    }

    fn stmt(&self, stmt: &ast::Stmt, top: bool, out: &mut Vec<Stmt>) -> Result<(), Error> {
        match stmt {
            ast::Stmt::Expr(expr) => out.push(Stmt::Expr {
                value: self.expr(expr)?,
                record: top && self.is_script,
            }),
            ast::Stmt::Declare { local, init } => {
                let value = match init {
                    Some(init) => self.expr(init)?,
                    None => constant(Value::Undefined),
                };
                out.push(Stmt::Set {
                    local: *local,
                    value,
                });
            }
            ast::Stmt::If {
                condition,
                then,
                otherwise,
            } => out.push(Stmt::If {
                condition: to_boolean(self.expr(condition)?),
                then: self.block(then, false)?,
                otherwise: self.block(otherwise, false)?,
            }),
            ast::Stmt::While { condition, body } => out.push(Stmt::While {
                condition: to_boolean(self.expr(condition)?),
                body: self.block(body, false)?,
            }),
            ast::Stmt::For {
                init,
                condition,
                update,
                body,
            } => out.push(Stmt::For {
                init: self.block(init, false)?,
                condition: condition
                    .as_ref()
                    .map(|condition| self.expr(condition).map(to_boolean))
                    .transpose()?,
                update: update
                    .as_ref()
                    .map(|update| self.expr(update))
                    .transpose()?,
                body: self.block(body, false)?,
            }),
            ast::Stmt::Return(value) => out.push(Stmt::Return(match value {
                Some(value) => self.expr(value)?,
                None => constant(Value::Undefined),
            })),
            ast::Stmt::Break => out.push(Stmt::Break),
            ast::Stmt::Continue => out.push(Stmt::Continue),
            // Names are resolved, so a block is only a sequence.
            ast::Stmt::Block(body) => {
                for stmt in body {
                    self.stmt(stmt, top, out)?;
                }
            }
        }
        Ok(())
    }

    fn local(&self, local: usize) -> Expr {
        Expr {
            kind: ExprKind::Local(local),
            ty: self.locals[local],
        }
    }

    fn expr(&self, expr: &ast::Expr) -> Result<Expr, Error> {
        Ok(match expr {
            ast::Expr::Literal(value) => constant(value.clone()),
            ast::Expr::Local(local) => self.local(*local),
            ast::Expr::Assign { local, op, value } => {
                let value = self.expr(value)?;
                let value = match op {
                    None => value,
                    Some(op) => arith(*op, self.local(*local), value),
                };
                let ty = value.ty;
                Expr {
                    kind: ExprKind::Assign {
                        local: *local,
                        value: Box::new(value),
                    },
                    ty,
                }
            }
            ast::Expr::Update {
                local,
                increment,
                prefix,
            } => Expr {
                kind: ExprKind::Increment {
                    local: *local,
                    delta: if *increment { 1.0 } else { -1.0 },
                    prefix: *prefix,
                    from: self.locals[*local].single(),
                },
                ty: types::number_result(&[self.locals[*local]]),
            },
            ast::Expr::Unary { op, operand } => unary(*op, self.expr(operand)?),
            ast::Expr::Binary { op, left, right } => {
                binary(*op, self.expr(left)?, self.expr(right)?)
            }
            ast::Expr::Logical { op, left, right } => {
                let left = self.expr(left)?;
                let right = self.expr(right)?;
                Expr {
                    ty: types::logical_result(*op, left.ty, right.ty),
                    kind: ExprKind::Logical {
                        op: *op,
                        test: left.ty.single(),
                        left: Box::new(left),
                        right: Box::new(right),
                    },
                }
            }
            ast::Expr::Conditional {
                condition,
                then,
                otherwise,
            } => {
                let condition = self.expr(condition)?;
                let then = self.expr(then)?;
                let otherwise = self.expr(otherwise)?;
                let ty = if condition.ty.is_empty() {
                    TypeSet::EMPTY
                } else {
                    then.ty.union(otherwise.ty)
                };
                Expr {
                    kind: ExprKind::Conditional {
                        condition: Box::new(to_boolean(condition)),
                        then: Box::new(then),
                        otherwise: Box::new(otherwise),
                    },
                    ty,
                }
            }
            ast::Expr::Call { callee, args } => self.call(*callee, args)?,
        })
    }

    fn call(&self, callee: FuncId, args: &[ast::Expr]) -> Result<Expr, Error> {
        let mut args = args
            .iter()
            .map(|arg| self.expr(arg))
            .collect::<Result<Vec<_>, _>>()?;
        if args.iter().any(|arg| arg.ty.is_empty()) {
            return Ok(Expr {
                kind: ExprKind::Unreachable(args),
                ty: TypeSet::EMPTY,
            });
        }
        let types: Vec<TypeSet> = args.iter().map(|arg| arg.ty).collect();
        let spec = self
            .analysis
            .route_of(&call_key(self.script, callee, &types))
            .ok_or_else(|| Error::new(ErrorKind::Internal, "a call was not analysed"))?;
        let params = self.script.functions[callee].params;
        let extra = if args.len() > params {
            args.split_off(params)
        } else {
            Vec::new()
        };
        args.resize_with(params, || constant(Value::Undefined));
        Ok(Expr {
            kind: ExprKind::Call { spec, args, extra },
            ty: self.analysis.specs[spec].ret,
        })
    }
}

pub(crate) fn constant(value: Value) -> Expr {
    let ty = TypeSet::of(value.kind());
    Expr {
        kind: ExprKind::Const(value),
        ty,
    }
}

fn dynamic(op: DynamicOp, operands: Vec<Expr>, ty: TypeSet) -> Expr {
    Expr {
        kind: ExprKind::Dynamic { op, operands },
        ty,
    }
}

fn boxed(kind: ExprKind, ty: TypeSet) -> Expr {
    fold(Expr { kind, ty })
}

/// Converts a value of the known kind `from`, folding constants.
pub(crate) fn convert(to: Target, from: Kind, value: Expr) -> Expr {
    let ty = if value.ty.is_empty() {
        TypeSet::EMPTY
    } else {
        to.ty()
    };
    boxed(
        ExprKind::Convert {
            to,
            from,
            value: Box::new(value),
        },
        ty,
    )
}

fn to_number(expr: Expr) -> Expr {
    match expr.ty.single() {
        Some(Kind::Number) => expr,
        Some(kind) => convert(Target::Number, kind, expr),
        None => {
            let ty = types::number_result(&[expr.ty]);
            dynamic(DynamicOp::ToNumber, vec![expr], ty)
        }
    }
}

fn to_boolean(expr: Expr) -> Expr {
    match expr.ty.single() {
        Some(Kind::Boolean) => expr,
        Some(kind) => convert(Target::Boolean, kind, expr),
        None => {
            let ty = types::boolean_result(&[expr.ty]);
            dynamic(DynamicOp::ToBoolean, vec![expr], ty)
        }
    }
}

fn to_string(expr: Expr, kind: Kind) -> Expr {
    if kind == Kind::String {
        expr
    } else {
        convert(Target::String, kind, expr)
    }
}

fn unary(op: UnaryOp, operand: Expr) -> Expr {
    let ty = types::unary_result(op, operand.ty);
    match op {
        UnaryOp::Minus => boxed(ExprKind::Negate(Box::new(to_number(operand))), ty),
        UnaryOp::Plus => to_number(operand),
        UnaryOp::Not => boxed(ExprKind::Not(Box::new(to_boolean(operand))), ty),
        UnaryOp::Typeof => match operand.ty.single() {
            Some(kind) => boxed(
                ExprKind::TypeOf {
                    from: kind,
                    value: Box::new(operand),
                },
                ty,
            ),
            None => dynamic(DynamicOp::Typeof, vec![operand], ty),
        },
    }
}

fn binary(op: BinaryOp, left: Expr, right: Expr) -> Expr {
    match op {
        BinaryOp::Arith(op) => arith(op, left, right),
        BinaryOp::Compare(op) => compare(op, left, right),
        BinaryOp::StrictEq => strict_equals(false, left, right),
        BinaryOp::StrictNe => strict_equals(true, left, right),
    }
}

fn arith(op: ArithOp, left: Expr, right: Expr) -> Expr {
    let ty = types::arith_result(op, left.ty, right.ty);
    if op == ArithOp::Add {
        match (left.ty.single(), right.ty.single()) {
            (Some(l), Some(r)) if l == Kind::String || r == Kind::String => {
                return boxed(
                    ExprKind::Concat {
                        left: Box::new(to_string(left, l)),
                        right: Box::new(to_string(right, r)),
                    },
                    ty,
                );
            }
            (Some(_), Some(_)) => {}
            _ => return dynamic(DynamicOp::Add, vec![left, right], ty),
        }
    }
    boxed(
        ExprKind::Arith {
            op,
            left: Box::new(to_number(left)),
            right: Box::new(to_number(right)),
        },
        ty,
    )
}

fn compare(op: CompareOp, left: Expr, right: Expr) -> Expr {
    let ty = types::boolean_result(&[left.ty, right.ty]);
    match (left.ty.single(), right.ty.single()) {
        (Some(Kind::String), Some(Kind::String)) => Expr {
            kind: ExprKind::StringCompare {
                op,
                left: Box::new(left),
                right: Box::new(right),
            },
            ty,
        },
        // Strings compare as strings only when both operands are strings.
        _ if left.ty.contains(Kind::String) && right.ty.contains(Kind::String) => {
            dynamic(DynamicOp::Compare(op), vec![left, right], ty)
        }
        _ => Expr {
            kind: ExprKind::NumberCompare {
                op,
                left: Box::new(to_number(left)),
                right: Box::new(to_number(right)),
            },
            ty,
        },
    }
}

fn strict_equals(negate: bool, left: Expr, right: Expr) -> Expr {
    let ty = types::boolean_result(&[left.ty, right.ty]);
    match (left.ty.single(), right.ty.single()) {
        (Some(l), Some(r)) if l == r => Expr {
            kind: ExprKind::Same {
                kind: l,
                negate,
                left: Box::new(left),
                right: Box::new(right),
            },
            ty,
        },
        _ => dynamic(DynamicOp::StrictEquals { negate }, vec![left, right], ty),
    }
}

/// Evaluates an operation at compile time when its operands are constants.
fn fold(expr: Expr) -> Expr {
    let folded = match &expr.kind {
        ExprKind::Convert { to, value, .. } => const_of(value).map(|value| match to {
            Target::Number => Value::Number(value::to_number(value)),
            Target::String => Value::String(value::to_js_string(value)),
            Target::Boolean => Value::Boolean(value::to_boolean(value)),
        }),
        ExprKind::Arith { op, left, right } => match (const_of(left), const_of(right)) {
            (Some(Value::Number(a)), Some(Value::Number(b))) => {
                Some(Value::Number(value::arithmetic(*op, *a, *b)))
            }
            _ => None,
        },
        ExprKind::Concat { left, right } => match (const_of(left), const_of(right)) {
            (Some(Value::String(a)), Some(Value::String(b))) => {
                Some(Value::String(value::concat(a, b)))
            }
            _ => None,
        },
        ExprKind::Negate(operand) => match const_of(operand) {
            Some(Value::Number(n)) => Some(Value::Number(-n)),
            _ => None,
        },
        ExprKind::Not(operand) => match const_of(operand) {
            Some(Value::Boolean(b)) => Some(Value::Boolean(!b)),
            _ => None,
        },
        ExprKind::TypeOf { from, value } => const_of(value).map(|_| Value::string(from.type_of())),
        _ => None,
    };
    folded.map_or(expr, constant)
}

fn const_of(expr: &Expr) -> Option<&Value> {
    match &expr.kind {
        ExprKind::Const(value) => Some(value),
        _ => None,
    }
}
