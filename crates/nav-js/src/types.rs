// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The types the inference works with, and the typing rules of operators.
//!
//! A type is a set of primitive kinds. A set with one kind is monomorphic and
//! lets the compiler pick a typed operation; a larger set is a union that
//! needs a dynamic operation; the empty set marks code that never produces a
//! value, such as a call to a function that never returns.

use std::fmt;

use crate::ast::{ArithOp, BinaryOp, LogicalOp, UnaryOp};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Kind {
    Undefined,
    Null,
    Boolean,
    Number,
    String,
    /// A plain object or an array.
    Object,
    /// A function: an object that can be called, whose `typeof` differs.
    Function,
    Symbol,
}

impl Kind {
    pub(crate) const ALL: [Kind; 8] = [
        Kind::Undefined,
        Kind::Null,
        Kind::Boolean,
        Kind::Number,
        Kind::String,
        Kind::Object,
        Kind::Function,
        Kind::Symbol,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::Undefined => "undefined",
            Kind::Null => "null",
            Kind::Boolean => "boolean",
            Kind::Number => "number",
            Kind::String => "string",
            Kind::Object => "object",
            Kind::Function => "function",
            Kind::Symbol => "symbol",
        }
    }

    /// Whether `ToPrimitive` may turn a value of this kind into a string:
    /// a string, an object or a function (their `toString`).
    pub(crate) fn becomes_string(self) -> bool {
        matches!(self, Kind::String | Kind::Object | Kind::Function)
    }

    /// Whether the value is an object or a function, whose conversion to a
    /// primitive may run the script's `valueOf` or `toString` and give any
    /// primitive.
    pub(crate) fn is_object_like(self) -> bool {
        matches!(self, Kind::Object | Kind::Function)
    }

    /// The result of `typeof` for a value of this kind.
    pub(crate) fn type_of(self) -> &'static str {
        match self {
            Kind::Null => "object",
            other => other.name(),
        }
    }

    fn bit(self) -> u8 {
        1 << self as u8
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct TypeSet(u8);

impl TypeSet {
    pub(crate) const EMPTY: Self = Self(0);
    pub(crate) const UNDEFINED: Self = Self(1);
    pub(crate) const BOOLEAN: Self = Self(1 << 2);
    pub(crate) const NUMBER: Self = Self(1 << 3);
    pub(crate) const STRING: Self = Self(1 << 4);
    pub(crate) const OBJECT: Self = Self(1 << 5);
    pub(crate) const FUNCTION: Self = Self(1 << 6);
    pub(crate) const SYMBOL: Self = Self(1 << 7);
    pub(crate) const ANY: Self = Self(0b1111_1111);

    pub(crate) fn of(kind: Kind) -> Self {
        Self(kind.bit())
    }

    pub(crate) fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub(crate) fn without(self, kind: Kind) -> Self {
        Self(self.0 & !kind.bit())
    }

    pub(crate) fn contains(self, kind: Kind) -> bool {
        self.0 & kind.bit() != 0
    }

    pub(crate) fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Returns the kind when the set holds exactly one.
    pub(crate) fn single(self) -> Option<Kind> {
        if self.0.count_ones() == 1 {
            self.kinds().next()
        } else {
            None
        }
    }

    pub(crate) fn kinds(self) -> impl Iterator<Item = Kind> {
        Kind::ALL
            .into_iter()
            .filter(move |kind| self.contains(*kind))
    }
}

impl fmt::Display for TypeSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_empty() {
            return f.write_str("never");
        }
        if *self == Self::ANY {
            return f.write_str("any");
        }
        for (index, kind) in self.kinds().enumerate() {
            if index > 0 {
                f.write_str("|")?;
            }
            f.write_str(kind.name())?;
        }
        Ok(())
    }
}

/// `result` when every input can produce a value, the empty set otherwise.
pub(crate) fn reachable(inputs: &[TypeSet], result: TypeSet) -> TypeSet {
    if inputs.iter().any(|input| input.is_empty()) {
        TypeSet::EMPTY
    } else {
        result
    }
}

pub(crate) fn number_result(inputs: &[TypeSet]) -> TypeSet {
    reachable(inputs, TypeSet::NUMBER)
}

pub(crate) fn boolean_result(inputs: &[TypeSet]) -> TypeSet {
    reachable(inputs, TypeSet::BOOLEAN)
}

/// `+` concatenates as soon as one operand becomes a string, and adds
/// numbers otherwise.
pub(crate) fn add_result(left: TypeSet, right: TypeSet) -> TypeSet {
    let mut result = TypeSet::EMPTY;
    for a in left.kinds() {
        for b in right.kinds() {
            let kinds = if a.is_object_like() || b.is_object_like() {
                TypeSet::STRING.union(TypeSet::NUMBER)
            } else if a.becomes_string() || b.becomes_string() {
                TypeSet::STRING
            } else {
                TypeSet::NUMBER
            };
            result = result.union(kinds);
        }
    }
    result
}

pub(crate) fn arith_result(op: ArithOp, left: TypeSet, right: TypeSet) -> TypeSet {
    match op {
        ArithOp::Add => add_result(left, right),
        _ => number_result(&[left, right]),
    }
}

pub(crate) fn unary_result(op: UnaryOp, operand: TypeSet) -> TypeSet {
    match op {
        UnaryOp::Minus | UnaryOp::Plus => number_result(&[operand]),
        UnaryOp::Not => boolean_result(&[operand]),
        UnaryOp::Typeof | UnaryOp::ToString => reachable(&[operand], TypeSet::STRING),
        UnaryOp::Void => reachable(&[operand], TypeSet::UNDEFINED),
    }
}

pub(crate) fn binary_result(op: BinaryOp, left: TypeSet, right: TypeSet) -> TypeSet {
    match op {
        BinaryOp::Arith(op) => arith_result(op, left, right),
        BinaryOp::Compare(_)
        | BinaryOp::StrictEq
        | BinaryOp::StrictNe
        | BinaryOp::LooseEq
        | BinaryOp::LooseNe
        | BinaryOp::In
        | BinaryOp::InstanceOf => boolean_result(&[left, right]),
    }
}

/// `a && b` is `a` when `a` is falsy, `b` otherwise; `a || b` is `a` when
/// `a` is truthy. `undefined` and `null` are never truthy.
pub(crate) fn logical_result(op: LogicalOp, left: TypeSet, right: TypeSet) -> TypeSet {
    if left.is_empty() {
        return TypeSet::EMPTY;
    }
    match op {
        LogicalOp::And => left.union(right),
        LogicalOp::Or => left
            .without(Kind::Undefined)
            .without(Kind::Null)
            .union(right),
        LogicalOp::Nullish => {
            let present = left.without(Kind::Undefined).without(Kind::Null);
            if present == left {
                left
            } else {
                present.union(right)
            }
        }
    }
}

/// `object.key`: `length` of a string is a number; any other property may
/// hold anything, since property types are not tracked yet.
pub(crate) fn member_result(object: TypeSet, string_length: bool) -> TypeSet {
    if object.is_empty() {
        TypeSet::EMPTY
    } else if string_length && object == TypeSet::STRING {
        TypeSet::NUMBER
    } else {
        TypeSet::ANY
    }
}

/// A call through a value: the function is not known, so neither is the
/// result.
pub(crate) fn call_result(callee: TypeSet, args: &[TypeSet]) -> TypeSet {
    if callee.is_empty() || args.iter().any(|arg| arg.is_empty()) {
        TypeSet::EMPTY
    } else {
        TypeSet::ANY
    }
}
