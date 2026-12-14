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

use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::Arc;

use crate::ast::{
    self, ArithOp, BinaryOp, CompareOp, FuncId, FunctionKind, Ident, LogicalOp, PropKind, SCRIPT,
    Script, UnaryOp, Var,
};
use crate::builtins::Global;
use crate::heap::{DataKey, FunctionMeta, PropertyHint, PropertyKey};
use crate::infer::{Analysis, SpecId, call_key, generic_key, is_length};
use crate::types::{self, Kind, TypeSet};
use crate::value::{self, JsValue, Value};
use crate::{Error, ErrorKind};

/// Names kept for diagnostics.
#[derive(Debug)]
pub(crate) struct FunctionInfo {
    pub(crate) name: Arc<str>,
    pub(crate) params: usize,
    pub(crate) locals: Vec<Arc<str>>,
}

/// One specialisation: a function compiled for one combination of
/// parameter types.
#[derive(Debug)]
pub(crate) struct Spec {
    pub(crate) func: FuncId,
    pub(crate) params: Box<[TypeSet]>,
    pub(crate) locals: Vec<TypeSet>,
    pub(crate) ret: TypeSet,
    /// The slot that receives `this`.
    pub(crate) this_local: Option<usize>,
    /// The slot that receives the function itself.
    pub(crate) self_local: Option<usize>,
    /// Slots set by the call (parameters, `this`, the function itself) that
    /// closures capture: their values move into cells on entry.
    pub(crate) boxed: Vec<usize>,
    /// Whether the last parameter receives the extra arguments as an array.
    pub(crate) rest: bool,
    /// The slot of the `arguments` object a call makes, and whether it has
    /// `callee` (a sloppy function).
    pub(crate) arguments_local: Option<(usize, bool)>,
    /// A derived constructor: called with `new.target` as `this`, which it
    /// puts in `new_target_local`, while its `this` waits for `super()`.
    pub(crate) derived: bool,
    pub(crate) new_target_local: Option<usize>,
    /// An async function: a call gives a promise.
    pub(crate) is_async: bool,
    pub(crate) body: Vec<Stmt>,
}

impl Spec {
    /// Whether the specialisation creates or uses closures, or calls
    /// through values.
    pub(crate) fn uses_closures(&self) -> bool {
        let mut found = !self.boxed.is_empty() || self.this_local.is_some();
        walk_stmts(&self.body, &mut |stmt| {
            found |= matches!(stmt, Stmt::Init { .. } | Stmt::Enter { .. });
        });
        walk_exprs(&self.body, &mut |root| {
            visit(root, &mut |expr| {
                found |= matches!(
                    expr.kind,
                    ExprKind::Load { .. }
                        | ExprKind::Store { .. }
                        | ExprKind::IncrementPlace { .. }
                        | ExprKind::Closure { .. }
                        | ExprKind::FunctionObject { .. }
                        | ExprKind::Global(_)
                        | ExprKind::This { .. }
                        | ExprKind::CallValue { .. }
                        | ExprKind::CallMethod { .. }
                        | ExprKind::New { .. }
                        | ExprKind::Class(_)
                        | ExprKind::Intrinsic { .. }
                        | ExprKind::SuperCall { .. }
                        | ExprKind::SuperMember { .. }
                        | ExprKind::InitFields { .. }
                        | ExprKind::DefineField { .. }
                );
            });
        });
        found
    }
}

/// Where a variable shared with closures lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// The cell in a slot of the running function.
    Cell(usize),
    /// A cell the running closure captured.
    Capture(usize),
    /// A cell of the script's outermost scope.
    Global(usize),
}

/// The `catch` part of a `try`.
#[derive(Debug)]
pub(crate) struct Catch {
    /// The slot of the parameter, and whether a closure captures it.
    pub(crate) param: Option<(usize, bool)>,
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
    /// The declaration of a captured variable: initialises its cell.
    Init {
        local: usize,
        value: Expr,
    },
    /// Gives these captured slots fresh cells, in their temporal dead zone;
    /// `global` also shares them with the functions of the script.
    Enter {
        locals: Vec<usize>,
        global: bool,
    },
    If {
        condition: Expr,
        then: Vec<Stmt>,
        otherwise: Vec<Stmt>,
    },
    /// `while`, or `do ... while` when `test_first` is false.
    While {
        condition: Expr,
        body: Vec<Stmt>,
        test_first: bool,
        labels: Vec<Arc<str>>,
    },
    For {
        init: Vec<Stmt>,
        condition: Option<Expr>,
        update: Option<Expr>,
        body: Vec<Stmt>,
        /// Captured slots copied into fresh cells before each update.
        per_iteration: Vec<usize>,
        labels: Vec<Arc<str>>,
    },
    /// `switch`; `locals` are the captured slots of its cases, which get
    /// fresh cells once the discriminant is known.
    Switch {
        discriminant: Expr,
        cases: Vec<(Option<Expr>, Vec<Stmt>)>,
        locals: Vec<usize>,
    },
    Labeled {
        label: Arc<str>,
        body: Vec<Stmt>,
    },
    Return(Expr),
    Throw(Expr),
    /// `local = await value`: see [`ast::Stmt::Await`].
    Await {
        local: usize,
        value: Expr,
    },
    Try {
        body: Vec<Stmt>,
        catch: Option<Catch>,
        finalizer: Option<Vec<Stmt>>,
    },
    Break(Option<Arc<str>>),
    Continue(Option<Arc<str>>),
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
    StrictEquals {
        negate: bool,
    },
    LooseEquals {
        negate: bool,
    },
    /// `key in object`.
    In,
    InstanceOf,
    ToNumber,
    ToBoolean,
    ToString,
    Typeof,
}

impl DynamicOp {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Compare(op) => op.name(),
            Self::StrictEquals { negate: false } => "eq",
            Self::StrictEquals { negate: true } => "ne",
            Self::LooseEquals { negate: false } => "loose_eq",
            Self::LooseEquals { negate: true } => "loose_ne",
            Self::In => "in",
            Self::InstanceOf => "instanceof",
            Self::ToNumber => "to_number",
            Self::ToBoolean => "to_boolean",
            Self::ToString => "to_string",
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
    /// An object literal, in source order: each key, what it defines and
    /// its value.
    NewObject {
        keys: Vec<PropKey>,
        kinds: Vec<PropKind>,
        values: Vec<Expr>,
    },
    NewArray(Vec<Expr>),
    /// `object[key]`: dispatches on the receiver at run time.
    GetProp {
        object: Box<Expr>,
        key: PropKey,
    },
    /// `object[key] = value`, or `object[key] op= value`.
    SetProp {
        object: Box<Expr>,
        key: PropKey,
        op: Option<ArithOp>,
        value: Box<Expr>,
        strict: bool,
    },
    /// `++` and `--` on a property.
    IncrementProp {
        object: Box<Expr>,
        key: PropKey,
        delta: f64,
        prefix: bool,
        strict: bool,
    },
    /// Reads a variable shared with closures.
    Load {
        place: Place,
        name: Arc<str>,
    },
    /// Assigns a variable shared with closures.
    Store {
        place: Place,
        name: Arc<str>,
        value: Box<Expr>,
    },
    /// `++` and `--` on a variable shared with closures.
    IncrementPlace {
        place: Place,
        name: Arc<str>,
        delta: f64,
        prefix: bool,
    },
    /// Creates a closure of `func`, capturing these cells of the running
    /// function; called as a value, it runs `spec`.
    Closure {
        func: FuncId,
        spec: SpecId,
        meta: Arc<FunctionMeta>,
        captures: Vec<Place>,
    },
    /// A global the engine provides.
    Global(Global),
    /// The object of a function declared at the top level, one per run.
    FunctionObject {
        func: FuncId,
        spec: SpecId,
        meta: Arc<FunctionMeta>,
    },
    /// `this`; outside strict mode, a `this` that is not an object would be
    /// the global object or a wrapper object, which the engine does not have.
    This {
        value: Box<Expr>,
        strict: bool,
    },
    /// `callee(args)` with `this` undefined; `optional` for `callee?.()`.
    CallValue {
        callee: Box<Expr>,
        args: Vec<Expr>,
        text: Arc<str>,
        optional: bool,
    },
    /// `object[key](args)` with `this` the object.
    CallMethod {
        object: Box<Expr>,
        key: PropKey,
        args: Vec<Expr>,
        text: Arc<str>,
        optional: bool,
    },
    /// Throws the `ReferenceError` of a name declared nowhere.
    Unbound(Arc<str>),
    /// Raises an exception with this whole message.
    Fail(Arc<str>),
    /// Every expression in order; the value of the last.
    Sequence(Vec<Expr>),
    /// An optional chain: `undefined` when an [`ExprKind::Optional`] in it
    /// finds `null` or `undefined`.
    OptionalChain(Box<Expr>),
    Optional(Box<Expr>),
    /// `delete object[key]`.
    Delete {
        object: Box<Expr>,
        key: PropKey,
        strict: bool,
    },
    /// `new callee(args)`.
    New {
        callee: Box<Expr>,
        args: Vec<Expr>,
        text: Arc<str>,
    },
    Class(Box<ClassIr>),
    Intrinsic {
        op: ast::Intrinsic,
        args: Vec<Expr>,
    },
    /// `super(args)`: constructs the parent with `new.target`, binds the
    /// cell of `this` in slot `this`, then runs the instance fields.
    SuperCall {
        args: Vec<Expr>,
        spread: Option<Box<Expr>>,
        this: usize,
        new_target: Box<Expr>,
        fields: Box<Expr>,
    },
    /// `super.key`, or `super.key(args)`: looks from the parent of the
    /// class's prototype, or of the class when static.
    SuperMember {
        class: Box<Expr>,
        is_static: bool,
        key: PropKey,
        this: Box<Expr>,
        call: Option<(Vec<Expr>, Arc<str>)>,
    },
    /// Runs the instance fields function, if any, on `this`.
    InitFields {
        fields: Box<Expr>,
        this: Box<Expr>,
    },
    /// Defines an own data property of `this`.
    DefineField {
        key: Arc<str>,
        value: Box<Expr>,
        this: Box<Expr>,
    },
}

/// A class, as its evaluation builds it.
#[derive(Debug)]
pub(crate) struct ClassIr {
    /// The captured slots of the class body, which get cells first.
    pub(crate) enter: Vec<usize>,
    pub(crate) extends: Option<Expr>,
    /// The closure of the constructor, which becomes the class.
    pub(crate) constructor: Expr,
    pub(crate) members: Vec<ClassMemberIr>,
    /// The bindings that receive the class: its name and the hidden one.
    pub(crate) bindings: Vec<InitTarget>,
    /// The binding of the instance fields function, `undefined` without
    /// fields.
    pub(crate) fields_binding: InitTarget,
    pub(crate) fields: Option<Expr>,
    pub(crate) static_fields: Option<Expr>,
}

/// A method or accessor, defined on the prototype or the class.
#[derive(Debug)]
pub(crate) struct ClassMemberIr {
    pub(crate) key: Arc<str>,
    pub(crate) is_static: bool,
    pub(crate) kind: PropKind,
    pub(crate) value: Expr,
}

/// A slot a class initialises: a plain slot, or one holding a cell.
#[derive(Clone, Copy, Debug)]
pub(crate) enum InitTarget {
    Local(usize),
    Cell(usize),
}

/// The key of a property access.
#[derive(Debug)]
pub(crate) enum PropKey {
    Static(StaticKey),
    Computed(Box<Expr>),
}

/// A key written in the source, `o.name` or `{name: …}`.
///
/// It keeps no [`PropertyKey`]: that one may hold a symbol, an `Rc`, and a
/// compiled program must stay `Send` and `Sync` (it is built and run on a
/// thread of its own, see `lib.rs`). A written key is never a symbol: an
/// index or a name is all it needs.
#[derive(Debug)]
pub(crate) struct StaticKey {
    /// The text; one shared string per name in a script, so that comparing
    /// it with the keys of objects the script built is often a pointer
    /// comparison.
    pub(crate) name: Arc<str>,
    /// The name as a canonical array index (`o["0"]`, `{0: …}`), found once
    /// at compile time; `None` for any other name.
    index: Option<u32>,
    /// Where the property was last found, for the next access.
    pub(crate) hint: PropertyHint,
}

impl StaticKey {
    fn new(name: Arc<str>) -> Self {
        let index = match PropertyKey::from_name(Arc::clone(&name)) {
            PropertyKey::Index(index) => Some(index),
            PropertyKey::Name(_) | PropertyKey::Symbol(_) => None,
        };
        Self {
            name,
            index,
            hint: PropertyHint::default(),
        }
    }

    /// The key after `ToPropertyKey`, borrowed, for the fast paths.
    pub(crate) fn data(&self) -> DataKey<'_> {
        match self.index {
            Some(index) => DataKey::Index(index),
            None => DataKey::Name(&self.name),
        }
    }

    /// The key after `ToPropertyKey`, for the long way.
    pub(crate) fn property_key(&self) -> PropertyKey {
        match self.index {
            Some(index) => PropertyKey::Index(index),
            None => PropertyKey::Name(Arc::clone(&self.name)),
        }
    }
}

impl Expr {
    pub(crate) fn for_each_child(&self, f: &mut dyn FnMut(&Expr)) {
        match &self.kind {
            ExprKind::Const(_)
            | ExprKind::Local(_)
            | ExprKind::Increment { .. }
            | ExprKind::Load { .. }
            | ExprKind::IncrementPlace { .. }
            | ExprKind::Closure { .. }
            | ExprKind::Global(_)
            | ExprKind::Unbound(_)
            | ExprKind::Fail(_)
            | ExprKind::FunctionObject { .. } => {}
            ExprKind::Assign { value, .. }
            | ExprKind::Store { value, .. }
            | ExprKind::This { value, .. }
            | ExprKind::Negate(value)
            | ExprKind::Not(value)
            | ExprKind::TypeOf { value, .. }
            | ExprKind::Convert { value, .. } => f(value),
            ExprKind::CallValue { callee, args, .. } => {
                f(callee);
                for arg in args {
                    f(arg);
                }
            }
            ExprKind::Sequence(exprs) => {
                for expr in exprs {
                    f(expr);
                }
            }
            ExprKind::OptionalChain(inner) | ExprKind::Optional(inner) => f(inner),
            ExprKind::Delete { object, key, .. } => {
                f(object);
                if let PropKey::Computed(key) = key {
                    f(key);
                }
            }
            ExprKind::New { callee, args, .. } => {
                f(callee);
                for arg in args {
                    f(arg);
                }
            }
            ExprKind::Class(class) => {
                if let Some(extends) = &class.extends {
                    f(extends);
                }
                f(&class.constructor);
                for member in &class.members {
                    f(&member.value);
                }
                if let Some(fields) = &class.fields {
                    f(fields);
                }
                if let Some(fields) = &class.static_fields {
                    f(fields);
                }
            }
            ExprKind::SuperCall {
                args,
                spread,
                new_target,
                fields,
                ..
            } => {
                for arg in args {
                    f(arg);
                }
                if let Some(spread) = spread {
                    f(spread);
                }
                f(new_target);
                f(fields);
            }
            ExprKind::SuperMember {
                class,
                key,
                this,
                call,
                ..
            } => {
                f(class);
                if let PropKey::Computed(key) = key {
                    f(key);
                }
                f(this);
                if let Some((args, _)) = call {
                    for arg in args {
                        f(arg);
                    }
                }
            }
            ExprKind::Intrinsic { args, .. } => {
                for arg in args {
                    f(arg);
                }
            }
            ExprKind::InitFields { fields, this } => {
                f(fields);
                f(this);
            }
            ExprKind::DefineField { value, this, .. } => {
                f(value);
                f(this);
            }
            ExprKind::CallMethod {
                object, key, args, ..
            } => {
                f(object);
                if let PropKey::Computed(key) = key {
                    f(key);
                }
                for arg in args {
                    f(arg);
                }
            }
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
            ExprKind::Dynamic { operands, .. }
            | ExprKind::Unreachable(operands)
            | ExprKind::NewArray(operands) => {
                for operand in operands {
                    f(operand);
                }
            }
            ExprKind::NewObject { keys, values, .. } => {
                for key in keys {
                    if let PropKey::Computed(key) = key {
                        f(key);
                    }
                }
                for value in values {
                    f(value);
                }
            }
            ExprKind::GetProp { object, key } | ExprKind::IncrementProp { object, key, .. } => {
                f(object);
                if let PropKey::Computed(key) = key {
                    f(key);
                }
            }
            ExprKind::SetProp {
                object, key, value, ..
            } => {
                f(object);
                if let PropKey::Computed(key) = key {
                    f(key);
                }
                f(value);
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
            ExprKind::Const(_)
            | ExprKind::Local(_)
            | ExprKind::Increment { .. }
            | ExprKind::Load { .. }
            | ExprKind::IncrementPlace { .. }
            | ExprKind::Closure { .. }
            | ExprKind::Global(_)
            | ExprKind::Unbound(_)
            | ExprKind::Fail(_)
            | ExprKind::FunctionObject { .. } => {}
            ExprKind::Assign { value, .. }
            | ExprKind::Store { value, .. }
            | ExprKind::This { value, .. }
            | ExprKind::Negate(value)
            | ExprKind::Not(value)
            | ExprKind::TypeOf { value, .. }
            | ExprKind::Convert { value, .. } => f(value),
            ExprKind::CallValue { callee, args, .. } => {
                f(callee);
                for arg in args {
                    f(arg);
                }
            }
            ExprKind::Sequence(exprs) => {
                for expr in exprs {
                    f(expr);
                }
            }
            ExprKind::OptionalChain(inner) | ExprKind::Optional(inner) => f(inner),
            ExprKind::Delete { object, key, .. } => {
                f(object);
                if let PropKey::Computed(key) = key {
                    f(key);
                }
            }
            ExprKind::New { callee, args, .. } => {
                f(callee);
                for arg in args {
                    f(arg);
                }
            }
            ExprKind::Class(class) => {
                if let Some(extends) = &mut class.extends {
                    f(extends);
                }
                f(&mut class.constructor);
                for member in &mut class.members {
                    f(&mut member.value);
                }
                if let Some(fields) = &mut class.fields {
                    f(fields);
                }
                if let Some(fields) = &mut class.static_fields {
                    f(fields);
                }
            }
            ExprKind::SuperCall {
                args,
                spread,
                new_target,
                fields,
                ..
            } => {
                for arg in args {
                    f(arg);
                }
                if let Some(spread) = spread {
                    f(spread);
                }
                f(new_target);
                f(fields);
            }
            ExprKind::SuperMember {
                class,
                key,
                this,
                call,
                ..
            } => {
                f(class);
                if let PropKey::Computed(key) = key {
                    f(key);
                }
                f(this);
                if let Some((args, _)) = call {
                    for arg in args {
                        f(arg);
                    }
                }
            }
            ExprKind::Intrinsic { args, .. } => {
                for arg in args {
                    f(arg);
                }
            }
            ExprKind::InitFields { fields, this } => {
                f(fields);
                f(this);
            }
            ExprKind::DefineField { value, this, .. } => {
                f(value);
                f(this);
            }
            ExprKind::CallMethod {
                object, key, args, ..
            } => {
                f(object);
                if let PropKey::Computed(key) = key {
                    f(key);
                }
                for arg in args {
                    f(arg);
                }
            }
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
            ExprKind::Dynamic { operands, .. }
            | ExprKind::Unreachable(operands)
            | ExprKind::NewArray(operands) => {
                for operand in operands {
                    f(operand);
                }
            }
            ExprKind::NewObject { keys, values, .. } => {
                for key in keys {
                    if let PropKey::Computed(key) = key {
                        f(key);
                    }
                }
                for value in values {
                    f(value);
                }
            }
            ExprKind::GetProp { object, key } | ExprKind::IncrementProp { object, key, .. } => {
                f(object);
                if let PropKey::Computed(key) = key {
                    f(key);
                }
            }
            ExprKind::SetProp {
                object, key, value, ..
            } => {
                f(object);
                if let PropKey::Computed(key) = key {
                    f(key);
                }
                f(value);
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
                | ExprKind::GetProp { .. }
                | ExprKind::SetProp { .. }
                | ExprKind::IncrementProp { .. }
                | ExprKind::IncrementPlace { .. }
                | ExprKind::CallValue { .. }
                | ExprKind::CallMethod { .. }
                | ExprKind::Delete { .. }
                | ExprKind::New { .. }
                | ExprKind::Class(_)
                | ExprKind::Intrinsic { .. }
                | ExprKind::SuperCall { .. }
                | ExprKind::SuperMember { .. }
                | ExprKind::InitFields { .. }
                | ExprKind::DefineField { .. }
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
            Stmt::While { body, .. } | Stmt::Labeled { body, .. } => walk_stmts(body, f),
            Stmt::For { init, body, .. } => {
                walk_stmts(init, f);
                walk_stmts(body, f);
            }
            Stmt::Switch { cases, .. } => {
                for (_, body) in cases {
                    walk_stmts(body, f);
                }
            }
            Stmt::Try {
                body,
                catch,
                finalizer,
            } => {
                walk_stmts(body, f);
                if let Some(Catch { body: handler, .. }) = catch {
                    walk_stmts(handler, f);
                }
                if let Some(finalizer) = finalizer {
                    walk_stmts(finalizer, f);
                }
            }
            Stmt::Expr { .. }
            | Stmt::Set { .. }
            | Stmt::Init { .. }
            | Stmt::Enter { .. }
            | Stmt::Return(_)
            | Stmt::Throw(_)
            | Stmt::Await { .. }
            | Stmt::Break(_)
            | Stmt::Continue(_) => {}
        }
    }
}

/// Calls `f` on the root expression of every statement.
pub(crate) fn walk_exprs(stmts: &[Stmt], f: &mut dyn FnMut(&Expr)) {
    for stmt in stmts {
        match stmt {
            Stmt::Expr { value, .. }
            | Stmt::Set { value, .. }
            | Stmt::Init { value, .. }
            | Stmt::Return(value) => f(value),
            Stmt::If {
                condition,
                then,
                otherwise,
            } => {
                f(condition);
                walk_exprs(then, f);
                walk_exprs(otherwise, f);
            }
            Stmt::While {
                condition, body, ..
            } => {
                f(condition);
                walk_exprs(body, f);
            }
            Stmt::Switch {
                discriminant,
                cases,
                ..
            } => {
                f(discriminant);
                for (test, body) in cases {
                    if let Some(test) = test {
                        f(test);
                    }
                    walk_exprs(body, f);
                }
            }
            Stmt::Labeled { body, .. } => walk_exprs(body, f),
            Stmt::Throw(value) | Stmt::Await { value, .. } => f(value),
            Stmt::Try {
                body,
                catch,
                finalizer,
            } => {
                walk_exprs(body, f);
                if let Some(Catch { body: handler, .. }) = catch {
                    walk_exprs(handler, f);
                }
                if let Some(finalizer) = finalizer {
                    walk_exprs(finalizer, f);
                }
            }
            Stmt::For {
                init,
                condition,
                update,
                body,
                ..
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
            Stmt::Break(_) | Stmt::Continue(_) | Stmt::Enter { .. } => {}
        }
    }
}

pub(crate) fn walk_exprs_mut(stmts: &mut [Stmt], f: &mut dyn FnMut(&mut Expr)) {
    for stmt in stmts {
        match stmt {
            Stmt::Expr { value, .. }
            | Stmt::Set { value, .. }
            | Stmt::Init { value, .. }
            | Stmt::Return(value) => f(value),
            Stmt::If {
                condition,
                then,
                otherwise,
            } => {
                f(condition);
                walk_exprs_mut(then, f);
                walk_exprs_mut(otherwise, f);
            }
            Stmt::While {
                condition, body, ..
            } => {
                f(condition);
                walk_exprs_mut(body, f);
            }
            Stmt::Switch {
                discriminant,
                cases,
                ..
            } => {
                f(discriminant);
                for (test, body) in cases {
                    if let Some(test) = test {
                        f(test);
                    }
                    walk_exprs_mut(body, f);
                }
            }
            Stmt::Labeled { body, .. } => walk_exprs_mut(body, f),
            Stmt::Throw(value) | Stmt::Await { value, .. } => f(value),
            Stmt::Try {
                body,
                catch,
                finalizer,
            } => {
                walk_exprs_mut(body, f);
                if let Some(Catch { body: handler, .. }) = catch {
                    walk_exprs_mut(handler, f);
                }
                if let Some(finalizer) = finalizer {
                    walk_exprs_mut(finalizer, f);
                }
            }
            Stmt::For {
                init,
                condition,
                update,
                body,
                ..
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
            Stmt::Break(_) | Stmt::Continue(_) | Stmt::Enter { .. } => {}
        }
    }
}

/// What every function of the script reports about itself at run time.
pub(crate) fn function_metas(script: &Script) -> Vec<Arc<FunctionMeta>> {
    script
        .functions
        .iter()
        .map(|function| {
            Arc::new(FunctionMeta {
                name: Arc::clone(&function.name),
                length: u32::try_from(
                    function
                        .length
                        .unwrap_or(function.params - usize::from(function.rest)),
                )
                .unwrap_or(u32::MAX),
                source: Arc::clone(&function.source),
                kind: function.kind,
                is_async: function.is_async,
            })
        })
        .collect()
}

/// Lowers every specialisation of `analysis`, keeping their identifiers.
pub(crate) fn lower(script: &Script, analysis: &Analysis) -> Result<Vec<Spec>, Error> {
    let metas = function_metas(script);
    let names = RefCell::new(HashSet::new());
    analysis
        .specs
        .iter()
        .map(|info| {
            let function = &script.functions[info.key.func];
            let lowerer = Lowerer {
                script,
                analysis,
                metas: &metas,
                names: &names,
                func: info.key.func,
                locals: &info.locals,
                is_script: info.key.func == SCRIPT,
            };
            let boxed = (0..function.params)
                .chain(function.this_local)
                .chain(function.self_local)
                .chain(function.arguments_local)
                .filter(|local| function.captured[*local])
                .collect();
            Ok(Spec {
                func: info.key.func,
                params: info.key.params.clone(),
                locals: info.locals.clone(),
                ret: info.ret,
                this_local: function.this_local,
                self_local: function.self_local,
                boxed,
                rest: function.rest,
                arguments_local: function
                    .arguments_local
                    .map(|local| (local, !function.strict)),
                derived: function.kind == FunctionKind::DerivedConstructor,
                new_target_local: function.new_target_local,
                is_async: function.is_async,
                body: lowerer.block(&function.body, true)?,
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
                if let ExprKind::Call { spec, .. }
                | ExprKind::Closure { spec, .. }
                | ExprKind::FunctionObject { spec, .. } = &mut expr.kind
                {
                    *spec = map[*spec];
                }
            });
        });
        kept.push(spec);
    }
    kept
}

/// Moves the specialisations of a script after those of the scripts a
/// realm ran before it: every specialisation and function it names is
/// shifted by `spec_base` and `func_base`.
pub(crate) fn relocate(specs: &mut [Spec], spec_base: usize, func_base: usize) {
    for spec in specs {
        spec.func += func_base;
        walk_exprs_mut(&mut spec.body, &mut |root| {
            visit_mut(root, &mut |expr| match &mut expr.kind {
                ExprKind::Call { spec, .. } => *spec += spec_base,
                ExprKind::Closure { func, spec, .. }
                | ExprKind::FunctionObject { func, spec, .. } => {
                    *func += func_base;
                    *spec += spec_base;
                }
                _ => {}
            });
        });
    }
}

/// Marks the specialisations the script can reach through calls, and
/// through the functions it creates as values.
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
                if let ExprKind::Call { spec, .. }
                | ExprKind::Closure { spec, .. }
                | ExprKind::FunctionObject { spec, .. } = &expr.kind
                {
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
    metas: &'a [Arc<FunctionMeta>],
    /// The names of written property keys, one string each.
    names: &'a RefCell<HashSet<Arc<str>>>,
    func: FuncId,
    locals: &'a [TypeSet],
    is_script: bool,
}

fn internal(message: &str) -> Error {
    Error::new(ErrorKind::Internal, message)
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
            ast::Stmt::Declare { target, init, .. } => {
                let value = match init {
                    Some(init) => self.expr(init)?,
                    None => constant(Value::Undefined),
                };
                let Some(Var::Local(local)) = target.var else {
                    return Err(internal("a declaration was not resolved"));
                };
                if self.captured(local) {
                    out.push(Stmt::Init { local, value });
                } else {
                    out.push(Stmt::Set { local, value });
                }
            }
            ast::Stmt::FunctionDecl { .. } => {
                return Err(internal("a function declaration was not hoisted"));
            }
            ast::Stmt::Enter { locals, global } => {
                let locals = self.captured_only(locals);
                if !locals.is_empty() {
                    out.push(Stmt::Enter {
                        locals,
                        global: *global,
                    });
                }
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
            ast::Stmt::Var(declared) => {
                for (target, init) in declared {
                    let Some(init) = init else {
                        continue;
                    };
                    let Some(var) = target.var else {
                        return Err(internal("a `var` was not resolved"));
                    };
                    let value = self.expr(init)?;
                    out.push(Stmt::Expr {
                        value: self.store(var, value)?,
                        record: false,
                    });
                }
            }
            ast::Stmt::While {
                condition,
                body,
                test_first,
                labels,
            } => out.push(Stmt::While {
                condition: to_boolean(self.expr(condition)?),
                body: self.block(body, false)?,
                test_first: *test_first,
                labels: labels.clone(),
            }),
            ast::Stmt::Switch {
                discriminant,
                cases,
                locals,
            } => {
                let discriminant = self.expr(discriminant)?;
                let cases = cases
                    .iter()
                    .map(|(test, body)| {
                        let test = test.as_ref().map(|test| self.expr(test)).transpose()?;
                        Ok((test, self.block(body, false)?))
                    })
                    .collect::<Result<Vec<_>, Error>>()?;
                out.push(Stmt::Switch {
                    discriminant,
                    cases,
                    locals: self.captured_only(locals),
                });
            }
            ast::Stmt::Throw(value) => out.push(Stmt::Throw(self.expr(value)?)),
            ast::Stmt::Await { temp, value } => {
                let Some(Var::Local(local)) = temp.var else {
                    return Err(internal("an await into something other than a slot"));
                };
                if self.place(Var::Local(local)).is_some() {
                    return Err(internal("an await into a captured slot"));
                }
                out.push(Stmt::Await {
                    local,
                    value: self.expr(value)?,
                });
            }
            ast::Stmt::Try {
                body,
                param,
                handler,
                finalizer,
            } => {
                let catch = match handler {
                    Some(handler) => {
                        let param = match param.as_ref().and_then(|param| param.var) {
                            Some(Var::Local(local)) => Some((local, self.captured(local))),
                            _ => None,
                        };
                        Some(Catch {
                            param,
                            body: self.block(handler, false)?,
                        })
                    }
                    None => None,
                };
                out.push(Stmt::Try {
                    body: self.block(body, false)?,
                    catch,
                    finalizer: finalizer
                        .as_ref()
                        .map(|finalizer| self.block(finalizer, false))
                        .transpose()?,
                });
            }
            ast::Stmt::Labeled { label, body } => out.push(Stmt::Labeled {
                label: Arc::clone(label),
                body: self.block(body, false)?,
            }),
            ast::Stmt::For {
                init,
                condition,
                update,
                body,
                per_iteration,
                labels,
            } => out.push(Stmt::For {
                labels: labels.clone(),
                per_iteration: self.captured_only(per_iteration),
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
            ast::Stmt::Break(label) => out.push(Stmt::Break(label.clone())),
            ast::Stmt::Continue(label) => out.push(Stmt::Continue(label.clone())),
            // Names are resolved, so a block is only a sequence.
            ast::Stmt::Block(body) | ast::Stmt::Sequence(body) => {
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

    fn captured(&self, local: usize) -> bool {
        self.script.functions[self.func].captured[local]
    }

    fn captured_only(&self, locals: &[usize]) -> Vec<usize> {
        locals
            .iter()
            .copied()
            .filter(|local| self.captured(*local))
            .collect()
    }

    /// Where `var` lives when it is shared with closures, with its name;
    /// `None` for a plain slot.
    fn place(&self, var: Var) -> Option<(Place, Arc<str>)> {
        let function = &self.script.functions[self.func];
        match var {
            Var::Local(local) if !function.captured[local] => None,
            Var::Local(local) => Some((Place::Cell(local), Arc::clone(&function.locals[local]))),
            Var::Capture(index) => Some((
                Place::Capture(index),
                Arc::clone(&function.captures[index].name),
            )),
            Var::Global(local) => Some((
                Place::Global(local),
                Arc::clone(&self.script.functions[SCRIPT].locals[local]),
            )),
        }
    }

    fn read(&self, var: Var) -> Expr {
        match self.place(var) {
            Some((place, name)) => Expr {
                kind: ExprKind::Load { place, name },
                ty: TypeSet::ANY,
            },
            None => match var {
                Var::Local(local) => self.local(local),
                _ => constant(Value::Undefined),
            },
        }
    }

    /// The generic specialisation of `func`, which runs it as a value.
    fn generic_spec(&self, func: FuncId) -> Result<SpecId, Error> {
        self.analysis
            .route_of(&generic_key(self.script, func))
            .ok_or_else(|| internal("a function value was not analysed"))
    }

    fn closure(&self, func: FuncId) -> Result<Expr, Error> {
        let captures = self.script.functions[func]
            .captures
            .iter()
            .map(|capture| match capture.from {
                Var::Local(local) => Ok(Place::Cell(local)),
                Var::Capture(index) => Ok(Place::Capture(index)),
                Var::Global(_) => Err(internal("a closure captures a global")),
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Expr {
            kind: ExprKind::Closure {
                func,
                spec: self.generic_spec(func)?,
                meta: Arc::clone(&self.metas[func]),
                captures,
            },
            ty: TypeSet::FUNCTION,
        })
    }

    /// Assigns `value` to `var`.
    fn store(&self, var: Var, value: Expr) -> Result<Expr, Error> {
        let ty = value.ty;
        let kind = match (self.place(var), var) {
            (Some((place, name)), _) => ExprKind::Store {
                place,
                name,
                value: Box::new(value),
            },
            (None, Var::Local(local)) => ExprKind::Assign {
                local,
                value: Box::new(value),
            },
            (None, _) => return Err(internal("a global is not a place")),
        };
        Ok(Expr { kind, ty })
    }

    /// A class: its parts lowered, and where its bindings live.
    fn class(&self, class: &ast::Class) -> Result<Expr, Error> {
        let function = &self.script.functions[self.func];
        let target = |ident: &Ident| match ident.var {
            Some(Var::Local(local)) if function.captured[local] => Ok(InitTarget::Cell(local)),
            Some(Var::Local(local)) => Ok(InitTarget::Local(local)),
            _ => Err(internal("a binding of a class was not resolved")),
        };
        let mut bindings = Vec::new();
        for ident in class.name.iter().chain([&class.class_binding]) {
            bindings.push(target(ident)?);
        }
        let members = class
            .members
            .iter()
            .map(|member| {
                Ok(ClassMemberIr {
                    key: Arc::clone(&member.key),
                    is_static: member.is_static,
                    kind: member.kind,
                    value: self.closure(member.func)?,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let extends = match &class.extends {
            Some(extends) => Some(self.expr(extends)?),
            None => None,
        };
        let ty = types::reachable(
            &[extends
                .as_ref()
                .map_or(TypeSet::FUNCTION, |extends| extends.ty)],
            TypeSet::FUNCTION,
        );
        Ok(Expr {
            kind: ExprKind::Class(Box::new(ClassIr {
                enter: class
                    .locals
                    .iter()
                    .copied()
                    .filter(|local| function.captured[*local])
                    .collect(),
                extends,
                constructor: self.closure(class.constructor)?,
                members,
                bindings,
                fields_binding: target(&class.fields_binding)?,
                fields: class.fields.map(|func| self.closure(func)).transpose()?,
                static_fields: class
                    .static_fields
                    .map(|func| self.closure(func))
                    .transpose()?,
            })),
            ty,
        })
    }

    fn args(&self, args: &[ast::Expr]) -> Result<Vec<Expr>, Error> {
        args.iter().map(|arg| self.expr(arg)).collect()
    }

    fn expr(&self, expr: &ast::Expr) -> Result<Expr, Error> {
        Ok(match expr {
            ast::Expr::Literal(value) => constant(value.clone()),
            ast::Expr::Name(_) => return Err(internal("a name was not resolved")),
            ast::Expr::Var(var) => self.read(*var),
            ast::Expr::Function(func) => self.closure(*func)?,
            ast::Expr::Global(global) => Expr {
                kind: ExprKind::Global(*global),
                ty: if global.is_namespace() {
                    TypeSet::OBJECT
                } else {
                    TypeSet::FUNCTION
                },
            },
            ast::Expr::FunctionRef(func) => Expr {
                kind: ExprKind::FunctionObject {
                    func: *func,
                    spec: self.generic_spec(*func)?,
                    meta: Arc::clone(&self.metas[*func]),
                },
                ty: TypeSet::FUNCTION,
            },
            ast::Expr::This { var, strict, .. } => {
                let Some(var) = var else {
                    return Err(internal("`this` was not resolved"));
                };
                Expr {
                    kind: ExprKind::This {
                        value: Box::new(self.read(*var)),
                        strict: *strict,
                    },
                    ty: TypeSet::ANY,
                }
            }
            ast::Expr::Assign { target, op, value } => {
                let Some(var) = target.var else {
                    return Err(internal("an assignment was not resolved"));
                };
                let value = self.expr(value)?;
                let value = match op {
                    None => value,
                    Some(op) => arith(*op, self.read(var), value),
                };
                self.store(var, value)?
            }
            ast::Expr::Unbound(name) => Expr {
                kind: ExprKind::Unbound(Arc::clone(name)),
                ty: TypeSet::EMPTY,
            },
            ast::Expr::Fail(message) => Expr {
                kind: ExprKind::Fail(Arc::clone(message)),
                ty: TypeSet::EMPTY,
            },
            ast::Expr::Sequence(exprs) => {
                let exprs = exprs
                    .iter()
                    .map(|expr| self.expr(expr))
                    .collect::<Result<Vec<_>, _>>()?;
                let ty = if exprs.iter().any(|expr| expr.ty.is_empty()) {
                    TypeSet::EMPTY
                } else {
                    exprs.last().map_or(TypeSet::UNDEFINED, |expr| expr.ty)
                };
                Expr {
                    kind: ExprKind::Sequence(exprs),
                    ty,
                }
            }
            ast::Expr::OptionalChain(inner) => {
                let inner = self.expr(inner)?;
                let ty = inner.ty.union(TypeSet::UNDEFINED);
                Expr {
                    kind: ExprKind::OptionalChain(Box::new(inner)),
                    ty,
                }
            }
            ast::Expr::Optional(inner) => {
                let inner = self.expr(inner)?;
                let ty = inner.ty.without(Kind::Undefined).without(Kind::Null);
                Expr {
                    kind: ExprKind::Optional(Box::new(inner)),
                    ty,
                }
            }
            ast::Expr::New { callee, args, text } => {
                let callee = self.expr(callee)?;
                let args = self.args(args)?;
                let types: Vec<TypeSet> = args.iter().map(|arg| arg.ty).collect();
                Expr {
                    ty: types::reachable(
                        &[types::call_result(callee.ty, &types)],
                        TypeSet::OBJECT.union(TypeSet::FUNCTION),
                    ),
                    kind: ExprKind::New {
                        callee: Box::new(callee),
                        args,
                        text: Arc::clone(text),
                    },
                }
            }
            ast::Expr::Class(class) => self.class(class)?,
            ast::Expr::Intrinsic { op, args } => {
                let args = self.args(args)?;
                let types: Vec<TypeSet> = args.iter().map(|arg| arg.ty).collect();
                Expr {
                    ty: types::reachable(&types, crate::infer::intrinsic_result(op)),
                    kind: ExprKind::Intrinsic {
                        op: op.clone(),
                        args,
                    },
                }
            }
            ast::Expr::Spread(_) => return Err(internal("a spread was not rewritten")),
            ast::Expr::Await(_) => return Err(internal("an await was not lifted")),
            ast::Expr::SuperCall {
                args,
                spread,
                this,
                new_target,
                fields,
            } => {
                let ast::Expr::This {
                    var: Some(Var::Local(this)),
                    ..
                } = **this
                else {
                    return Err(internal("`super()` outside its constructor"));
                };
                let Some(new_target) = new_target.var else {
                    return Err(internal("`new.target` was not resolved"));
                };
                Expr {
                    kind: ExprKind::SuperCall {
                        args: self.args(args)?,
                        spread: match spread {
                            Some(spread) => Some(Box::new(self.expr(spread)?)),
                            None => None,
                        },
                        this,
                        new_target: Box::new(self.read(new_target)),
                        fields: Box::new(self.expr(fields)?),
                    },
                    ty: TypeSet::OBJECT.union(TypeSet::FUNCTION),
                }
            }
            ast::Expr::SuperMember {
                key,
                call,
                this,
                class,
                is_static,
            } => {
                let (key, _) = self.key(key)?;
                Expr {
                    kind: ExprKind::SuperMember {
                        class: Box::new(self.expr(class)?),
                        is_static: *is_static,
                        key,
                        this: Box::new(self.expr(this)?),
                        call: match call {
                            Some((args, text)) => Some((self.args(args)?, Arc::clone(text))),
                            None => None,
                        },
                    },
                    ty: TypeSet::ANY,
                }
            }
            ast::Expr::InitFields { fields, this } => Expr {
                kind: ExprKind::InitFields {
                    fields: Box::new(self.expr(fields)?),
                    this: Box::new(self.expr(this)?),
                },
                ty: TypeSet::UNDEFINED,
            },
            ast::Expr::DefineField { key, value, this } => Expr {
                kind: ExprKind::DefineField {
                    key: Arc::clone(key),
                    value: Box::new(self.expr(value)?),
                    this: Box::new(self.expr(this)?),
                },
                ty: TypeSet::UNDEFINED,
            },
            ast::Expr::Delete {
                object,
                key,
                strict,
            } => {
                let object = self.expr(object)?;
                let (key, key_ty) = self.key(key)?;
                Expr {
                    ty: types::boolean_result(&[object.ty, key_ty]),
                    kind: ExprKind::Delete {
                        object: Box::new(object),
                        key,
                        strict: *strict,
                    },
                }
            }
            ast::Expr::Update {
                target,
                increment,
                prefix,
            } => {
                let Some(var) = target.var else {
                    return Err(internal("an update was not resolved"));
                };
                let delta = if *increment { 1.0 } else { -1.0 };
                match (self.place(var), var) {
                    (Some((place, name)), _) => Expr {
                        kind: ExprKind::IncrementPlace {
                            place,
                            name,
                            delta,
                            prefix: *prefix,
                        },
                        ty: TypeSet::NUMBER,
                    },
                    (None, Var::Local(local)) => Expr {
                        kind: ExprKind::Increment {
                            local,
                            delta,
                            prefix: *prefix,
                            from: self.locals[local].single(),
                        },
                        ty: types::number_result(&[self.locals[local]]),
                    },
                    (None, _) => return Err(internal("a global is not a place")),
                }
            }
            ast::Expr::CallValue {
                callee,
                args,
                text,
                optional,
            } => {
                let callee = self.expr(callee)?;
                let args = self.args(args)?;
                let types: Vec<TypeSet> = args.iter().map(|arg| arg.ty).collect();
                Expr {
                    ty: types::call_result(callee.ty, &types),
                    kind: ExprKind::CallValue {
                        callee: Box::new(callee),
                        args,
                        text: Arc::clone(text),
                        optional: *optional,
                    },
                }
            }
            ast::Expr::CallMethod {
                object,
                key,
                args,
                text,
                optional,
            } => {
                let object = self.expr(object)?;
                let (key, key_ty) = self.key(key)?;
                let args = self.args(args)?;
                let types: Vec<TypeSet> = args.iter().map(|arg| arg.ty).collect();
                let callee = types::reachable(&[object.ty, key_ty], TypeSet::ANY);
                Expr {
                    ty: types::call_result(callee, &types),
                    kind: ExprKind::CallMethod {
                        object: Box::new(object),
                        key,
                        args,
                        text: Arc::clone(text),
                        optional: *optional,
                    },
                }
            }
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
            ast::Expr::Object(properties) => {
                let mut keys = Vec::with_capacity(properties.len());
                let mut values = Vec::with_capacity(properties.len());
                let mut reached = true;
                for property in properties {
                    let (key, key_ty) = self.key(&property.key)?;
                    let value = self.expr(&property.value)?;
                    reached &= !key_ty.is_empty() && !value.ty.is_empty();
                    keys.push(key);
                    values.push(value);
                }
                let kinds = properties.iter().map(|property| property.kind).collect();
                Expr {
                    kind: ExprKind::NewObject {
                        keys,
                        kinds,
                        values,
                    },
                    ty: if reached {
                        TypeSet::OBJECT
                    } else {
                        TypeSet::EMPTY
                    },
                }
            }
            ast::Expr::Array(elements) => {
                let elements = elements
                    .iter()
                    .map(|element| self.expr(element))
                    .collect::<Result<Vec<_>, _>>()?;
                let ty = if elements.iter().any(|element| element.ty.is_empty()) {
                    TypeSet::EMPTY
                } else {
                    TypeSet::OBJECT
                };
                Expr {
                    kind: ExprKind::NewArray(elements),
                    ty,
                }
            }
            ast::Expr::Member { object, key } => {
                let object = self.expr(object)?;
                let (prop, key_ty) = self.key(key)?;
                let ty = if key_ty.is_empty() {
                    TypeSet::EMPTY
                } else {
                    types::member_result(object.ty, is_length(key))
                };
                Expr {
                    kind: ExprKind::GetProp {
                        object: Box::new(object),
                        key: prop,
                    },
                    ty,
                }
            }
            ast::Expr::AssignMember {
                object,
                key,
                op,
                value,
                strict,
            } => {
                let object = self.expr(object)?;
                let (prop, key_ty) = self.key(key)?;
                let value = self.expr(value)?;
                let ty = if object.ty.is_empty() || key_ty.is_empty() {
                    TypeSet::EMPTY
                } else {
                    match op {
                        None => value.ty,
                        Some(op) => types::arith_result(*op, TypeSet::ANY, value.ty),
                    }
                };
                Expr {
                    kind: ExprKind::SetProp {
                        object: Box::new(object),
                        key: prop,
                        op: *op,
                        value: Box::new(value),
                        strict: *strict,
                    },
                    ty,
                }
            }
            ast::Expr::UpdateMember {
                object,
                key,
                increment,
                prefix,
                strict,
            } => {
                let object = self.expr(object)?;
                let (prop, key_ty) = self.key(key)?;
                let ty = types::number_result(&[object.ty, key_ty]);
                Expr {
                    kind: ExprKind::IncrementProp {
                        object: Box::new(object),
                        key: prop,
                        delta: if *increment { 1.0 } else { -1.0 },
                        prefix: *prefix,
                        strict: *strict,
                    },
                    ty,
                }
            }
        })
    }

    /// The one string of the script for the written key `name`.
    fn name(&self, name: &Arc<str>) -> Arc<str> {
        let mut names = self.names.borrow_mut();
        if let Some(shared) = names.get(name) {
            return Arc::clone(shared);
        }
        names.insert(Arc::clone(name));
        Arc::clone(name)
    }

    /// Lowers a property key, with its type.
    fn key(&self, key: &ast::Key) -> Result<(PropKey, TypeSet), Error> {
        Ok(match key {
            ast::Key::Static(name) => (
                PropKey::Static(StaticKey::new(self.name(name))),
                TypeSet::STRING,
            ),
            ast::Key::Computed(expr) => {
                let expr = self.expr(expr)?;
                let ty = expr.ty;
                (PropKey::Computed(Box::new(expr)), ty)
            }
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
        UnaryOp::Void => {
            let ty = if operand.ty.is_empty() {
                TypeSet::EMPTY
            } else {
                TypeSet::UNDEFINED
            };
            Expr {
                kind: ExprKind::Sequence(vec![operand, constant(Value::Undefined)]),
                ty,
            }
        }
        UnaryOp::ToString => match operand.ty.single() {
            Some(kind) => to_string(operand, kind),
            None => dynamic(DynamicOp::ToString, vec![operand], ty),
        },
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
        BinaryOp::LooseEq | BinaryOp::LooseNe => {
            let negate = op == BinaryOp::LooseNe;
            // Between values of one kind, `==` is `===`.
            match (left.ty.single(), right.ty.single()) {
                (Some(l), Some(r)) if l == r => strict_equals(negate, left, right),
                _ => {
                    let ty = types::boolean_result(&[left.ty, right.ty]);
                    dynamic(DynamicOp::LooseEquals { negate }, vec![left, right], ty)
                }
            }
        }
        BinaryOp::In => {
            let ty = types::boolean_result(&[left.ty, right.ty]);
            dynamic(DynamicOp::In, vec![left, right], ty)
        }
        BinaryOp::InstanceOf => {
            let ty = types::boolean_result(&[left.ty, right.ty]);
            dynamic(DynamicOp::InstanceOf, vec![left, right], ty)
        }
    }
}

fn arith(op: ArithOp, left: Expr, right: Expr) -> Expr {
    let ty = types::arith_result(op, left.ty, right.ty);
    if op == ArithOp::Add {
        match (left.ty.single(), right.ty.single()) {
            // An object becomes whatever its conversion gives.
            (Some(l), Some(r)) if l.is_object_like() || r.is_object_like() => {
                return dynamic(DynamicOp::Add, vec![left, right], ty);
            }
            // A string operand makes `+` concatenate.
            (Some(l), Some(r)) if l.becomes_string() || r.becomes_string() => {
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
    let may_become_string = |ty: TypeSet| ty.kinds().any(Kind::becomes_string);
    match (left.ty.single(), right.ty.single()) {
        // Operands compare as strings only when both are strings.
        (Some(Kind::String), Some(Kind::String)) => Expr {
            kind: ExprKind::StringCompare {
                op,
                left: Box::new(to_string(left, Kind::String)),
                right: Box::new(to_string(right, Kind::String)),
            },
            ty,
        },
        _ if may_become_string(left.ty) && may_become_string(right.ty) => {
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
        ExprKind::Convert { to, value, .. } => const_of(value).and_then(|value| {
            let value = JsValue::from(value);
            match to {
                Target::Number => value::to_number(&value).ok().map(Value::Number),
                Target::String => value::to_js_string(&value).ok().map(Value::String),
                Target::Boolean => Some(Value::Boolean(value::to_boolean(&value))),
            }
        }),
        ExprKind::Arith { op, left, right } => match (const_of(left), const_of(right)) {
            (Some(Value::Number(a)), Some(Value::Number(b))) => {
                Some(Value::Number(value::arithmetic(*op, *a, *b)))
            }
            _ => None,
        },
        ExprKind::Concat { left, right } => match (const_of(left), const_of(right)) {
            (Some(Value::String(a)), Some(Value::String(b))) => {
                value::concat(a, b).ok().map(Value::String)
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
