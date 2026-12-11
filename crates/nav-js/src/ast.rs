// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The parsed script, with every name already resolved.
//!
//! Variables are slots of their function (`LocalId`) and calls name their
//! function (`FuncId`), so later passes never look names up.

use std::sync::Arc;

use crate::value::Value;

/// Index of a function in [`Script::functions`].
pub(crate) type FuncId = usize;
/// Index of a variable slot in its function; parameters come first.
pub(crate) type LocalId = usize;

/// The top-level code of the script is function 0.
pub(crate) const SCRIPT: FuncId = 0;

#[derive(Debug)]
pub(crate) struct Script {
    pub(crate) functions: Vec<Function>,
}

#[derive(Debug)]
pub(crate) struct Function {
    pub(crate) name: Box<str>,
    pub(crate) params: usize,
    /// The name of every slot, parameters first, for diagnostics.
    pub(crate) locals: Vec<Box<str>>,
    pub(crate) body: Vec<Stmt>,
}

#[derive(Debug)]
pub(crate) enum Stmt {
    Expr(Expr),
    /// `let` or `const`; a declaration without initializer stores
    /// `undefined`.
    Declare {
        local: LocalId,
        init: Option<Expr>,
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
    Return(Option<Expr>),
    Break,
    Continue,
    Block(Vec<Stmt>),
}

#[derive(Debug)]
pub(crate) enum Expr {
    Literal(Value),
    Local(LocalId),
    /// `x = value`, or `x op= value` when `op` is set.
    Assign {
        local: LocalId,
        op: Option<ArithOp>,
        value: Box<Expr>,
    },
    /// `++x`, `x++`, `--x` or `x--`.
    Update {
        local: LocalId,
        increment: bool,
        prefix: bool,
    },
    Unary {
        op: UnaryOp,
        operand: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Logical {
        op: LogicalOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Conditional {
        condition: Box<Expr>,
        then: Box<Expr>,
        otherwise: Box<Expr>,
    },
    Call {
        callee: FuncId,
        args: Vec<Expr>,
    },
    /// `{key: value, ...}`, keys in source order.
    Object(Vec<(Arc<str>, Expr)>),
    /// `[value, ...]`.
    Array(Vec<Expr>),
    /// `object.key` or `object[key]`.
    Member {
        object: Box<Expr>,
        key: Key,
    },
    /// `object.key = value`, or `object.key op= value` when `op` is set.
    AssignMember {
        object: Box<Expr>,
        key: Key,
        op: Option<ArithOp>,
        value: Box<Expr>,
    },
    /// `++object.key` and the other updates of a property.
    UpdateMember {
        object: Box<Expr>,
        key: Key,
        increment: bool,
        prefix: bool,
    },
}

/// The key of a property access.
#[derive(Debug)]
pub(crate) enum Key {
    /// `object.name`.
    Static(Arc<str>),
    /// `object[expression]`.
    Computed(Box<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnaryOp {
    Minus,
    Plus,
    Not,
    Typeof,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArithOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

impl ArithOp {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Sub => "sub",
            Self::Mul => "mul",
            Self::Div => "div",
            Self::Rem => "rem",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CompareOp {
    Lt,
    Gt,
    Le,
    Ge,
}

impl CompareOp {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Lt => "lt",
            Self::Gt => "gt",
            Self::Le => "le",
            Self::Ge => "ge",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BinaryOp {
    Arith(ArithOp),
    Compare(CompareOp),
    StrictEq,
    StrictNe,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LogicalOp {
    And,
    Or,
}

impl LogicalOp {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::And => "and",
            Self::Or => "or",
        }
    }
}

/// Returns whether running `stmts` can reach their end, so that a function
/// may return `undefined` by falling off its body.
///
/// The answer is conservative: `true` when in doubt.
pub(crate) fn completes(stmts: &[Stmt]) -> bool {
    stmts.iter().all(stmt_completes)
}

fn stmt_completes(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Return(_) | Stmt::Break | Stmt::Continue => false,
        Stmt::If {
            then, otherwise, ..
        } => completes(then) || completes(otherwise),
        Stmt::Block(body) => completes(body),
        Stmt::While { condition, body } => !is_true(condition) || breaks(body),
        Stmt::For {
            condition, body, ..
        } => !condition.as_ref().is_none_or(is_true) || breaks(body),
        Stmt::Expr(_) | Stmt::Declare { .. } => true,
    }
}

fn is_true(expr: &Expr) -> bool {
    matches!(expr, Expr::Literal(Value::Boolean(true)))
}

/// Returns whether `stmts` contain a `break` for the enclosing loop.
fn breaks(stmts: &[Stmt]) -> bool {
    stmts.iter().any(|stmt| match stmt {
        Stmt::Break => true,
        Stmt::If {
            then, otherwise, ..
        } => breaks(then) || breaks(otherwise),
        Stmt::Block(body) => breaks(body),
        _ => false,
    })
}
