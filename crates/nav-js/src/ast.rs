// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The parsed script.
//!
//! The parser leaves names as written; [`crate::resolve`] then replaces every
//! name by what it refers to: a slot of its function (`LocalId`), a variable
//! captured from an enclosing function, a variable of the script shared with
//! its functions, or a function declared at the top level. Later passes never
//! look names up.

use std::sync::Arc;

use crate::builtins::Global;
use crate::value::Value;

/// Index of a function in [`Script::functions`].
pub(crate) type FuncId = usize;
/// Index of a variable slot in its function; parameters come first.
pub(crate) type LocalId = usize;

/// The cases of a `switch`: the test, `None` for `default`, and the body.
pub(crate) type Cases = Vec<(Option<Expr>, Vec<Stmt>)>;

/// The top-level code of the script is function 0.
pub(crate) const SCRIPT: FuncId = 0;

#[derive(Debug)]
pub(crate) struct Script {
    pub(crate) functions: Vec<Function>,
    /// The declarations of the outermost scope, when the script runs in a
    /// realm that shares them with its other scripts: see `realm.rs`.
    pub(crate) realm: Vec<RealmDeclaration>,
}

/// A declaration of a script's outermost scope, global in its realm.
#[derive(Debug)]
pub(crate) struct RealmDeclaration {
    pub(crate) name: Arc<str>,
    /// Its slot in the script, whose cell the realm provides.
    pub(crate) local: LocalId,
    pub(crate) kind: DeclarationKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeclarationKind {
    /// `let` or `class`.
    Let,
    Const,
    Var,
    Function,
    /// A global the realm's host defines, such as `document`.
    Host,
}

impl DeclarationKind {
    /// Whether it is lexical, so that no other declaration may share its
    /// name.
    pub(crate) fn is_lexical(self) -> bool {
        matches!(self, Self::Let | Self::Const)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FunctionKind {
    /// The top-level code.
    Script,
    /// `function f() {}` as a statement.
    Declaration,
    /// `function () {}` or `function g() {}` in an expression.
    Expression,
    /// `(a) => a`: no `this` of its own.
    Arrow,
    /// `{m() {}}`, a method of a class, or the function that runs the
    /// field initialisers of a class.
    Method,
    /// The constructor of a class without `extends`.
    BaseConstructor,
    /// The constructor of a class with `extends`: `this` exists once
    /// `super()` returns.
    DerivedConstructor,
}

impl FunctionKind {
    /// Whether `new` may call a function of this kind.
    pub(crate) fn is_constructor(self) -> bool {
        matches!(
            self,
            Self::Declaration | Self::Expression | Self::BaseConstructor | Self::DerivedConstructor
        )
    }

    /// Whether the function is the constructor of a class, which only `new`
    /// may call.
    pub(crate) fn is_class(self) -> bool {
        matches!(self, Self::BaseConstructor | Self::DerivedConstructor)
    }
}

/// Where `super.x` starts looking in a function of a class body: at the
/// parent of the prototype, or of the class itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Home {
    Instance,
    Static,
}

#[derive(Debug)]
pub(crate) struct Function {
    /// The name `f.name` reports: the declared name, or the name of the
    /// variable or property an anonymous function is assigned to when it is
    /// created; empty otherwise.
    pub(crate) name: Arc<str>,
    pub(crate) kind: FunctionKind,
    /// The enclosing function; `None` for the script.
    pub(crate) parent: Option<FuncId>,
    /// The parameter names with their offsets, as parsed.
    pub(crate) param_names: Vec<(Arc<str>, usize)>,
    pub(crate) params: usize,
    /// The name of every slot, parameters first, for diagnostics.
    pub(crate) locals: Vec<Arc<str>>,
    /// Whether each slot is captured by a nested function: such a variable
    /// lives in a cell shared with the closures, so that they see its
    /// changes.
    pub(crate) captured: Vec<bool>,
    /// The variables of enclosing functions this function uses, and where
    /// its creator finds each of them.
    pub(crate) captures: Vec<Capture>,
    /// The slot that receives `this`, when the function or one of its arrow
    /// functions reads it.
    pub(crate) this_local: Option<LocalId>,
    /// Whether the function is a named function expression, whose name is
    /// bound inside it to the function itself.
    pub(crate) binds_own_name: bool,
    /// The slot of that binding.
    pub(crate) self_local: Option<LocalId>,
    /// A function declared at the top level of the script: it captures
    /// nothing, exists once per run and may be called directly.
    pub(crate) top_level: bool,
    pub(crate) strict: bool,
    /// The exact source text, which converting the function to a string
    /// returns.
    pub(crate) source: Arc<str>,
    pub(crate) body: Vec<Stmt>,
    /// Whether the last parameter is `...rest`, which receives the extra
    /// arguments as an array.
    pub(crate) rest: bool,
    /// For a function of a class body, where `super.x` looks.
    pub(crate) home: Option<Home>,
    /// For a derived constructor, the slot that receives `new.target`.
    pub(crate) new_target_local: Option<LocalId>,
    /// `async function`: a call gives a promise, and the body may wait.
    pub(crate) is_async: bool,
    /// Whether its body, or an arrow function in it, names `arguments`.
    pub(crate) uses_arguments: bool,
    /// The slot of its `arguments` object, which a call fills.
    pub(crate) arguments_local: Option<LocalId>,
    /// `length`, when parameters with defaults or the rest one make it
    /// shorter than the parameters.
    pub(crate) length: Option<usize>,
}

/// A class: its constructor, its methods and accessors, and the functions
/// that run its field initialisers.
#[derive(Debug)]
pub(crate) struct Class {
    /// The name bound inside the class body.
    pub(crate) name: Option<Ident>,
    pub(crate) extends: Option<Expr>,
    pub(crate) constructor: FuncId,
    pub(crate) members: Vec<ClassMember>,
    /// The function that defines the instance fields on `this`.
    pub(crate) fields: Option<FuncId>,
    /// The function that defines the static fields on the class.
    pub(crate) static_fields: Option<FuncId>,
    /// The hidden bindings of the class body: the class itself, which
    /// `super` starts from, and the instance fields function.
    pub(crate) class_binding: Ident,
    pub(crate) fields_binding: Ident,
    /// The slots of the class body's bindings, set by the resolver.
    pub(crate) locals: Vec<LocalId>,
}

/// A method or accessor of a class.
#[derive(Debug)]
pub(crate) struct ClassMember {
    pub(crate) key: Arc<str>,
    pub(crate) is_static: bool,
    /// `Data` for a method.
    pub(crate) kind: PropKind,
    pub(crate) func: FuncId,
}

/// The name of the hidden binding of a class body that holds the class.
pub(crate) const CLASS_BINDING: &str = "%class";
/// The name of the hidden binding that holds the instance fields function.
pub(crate) const FIELDS_BINDING: &str = "%fields";
/// The name of the hidden slot of a derived constructor for `new.target`.
pub(crate) const NEW_TARGET: &str = "%newtarget";

/// A variable of an enclosing function that a closure uses.
#[derive(Clone, Debug)]
pub(crate) struct Capture {
    /// Where the function that creates the closure finds the variable: one
    /// of its slots, or one of its own captures.
    pub(crate) from: Var,
    pub(crate) name: Arc<str>,
}

/// What a resolved name refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Var {
    /// A slot of the running function; it holds a cell when the slot is
    /// captured.
    Local(LocalId),
    /// A capture of the running closure, always a cell.
    Capture(usize),
    /// A variable of the script's outermost scope used by a function: a
    /// cell shared by the whole run, indexed by its slot in the script.
    Global(LocalId),
}

/// A name as written, and what it refers to once resolved.
#[derive(Debug)]
pub(crate) struct Ident {
    pub(crate) name: Arc<str>,
    pub(crate) offset: usize,
    pub(crate) var: Option<Var>,
}

impl Ident {
    pub(crate) fn new(name: Arc<str>, offset: usize) -> Self {
        Self {
            name,
            offset,
            var: None,
        }
    }
}

#[derive(Debug)]
pub(crate) enum Stmt {
    Expr(Expr),
    /// `let` or `const`; a declaration without initializer stores
    /// `undefined`. Initialises the variable, even in a cell still in its
    /// temporal dead zone.
    Declare {
        target: Ident,
        constant: bool,
        init: Option<Expr>,
    },
    /// `function f() {}` where the parser met it; the resolver removes it and
    /// creates the function when its scope is entered.
    FunctionDecl {
        func: FuncId,
        offset: usize,
    },
    /// Entering a scope: its captured variables get fresh cells, still in
    /// their temporal dead zone. Inserted by the resolver; `global` marks the
    /// script's outermost scope, whose cells are shared with the functions.
    Enter {
        locals: Vec<LocalId>,
        global: bool,
    },
    /// `var a = 1, b;`: the resolver declares the names in the function
    /// and turns the initialisers into assignments.
    Var(Vec<(Ident, Option<Expr>)>),
    If {
        condition: Expr,
        then: Vec<Stmt>,
        otherwise: Vec<Stmt>,
    },
    /// `while`, or `do ... while` when `test_first` is false. `labels`
    /// are the labels written directly before the loop.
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
        /// The variables declared by `init`: each iteration gets its own
        /// copy, so closures made in the body keep that iteration's value.
        per_iteration: Vec<LocalId>,
        labels: Vec<Arc<str>>,
    },
    /// `switch`: the cases share one scope; `test` is `None` for
    /// `default`.
    Switch {
        discriminant: Expr,
        cases: Cases,
        /// The variables the cases declare; set by the resolver, which
        /// gives them fresh cells after the discriminant is evaluated.
        locals: Vec<LocalId>,
    },
    /// A labelled statement that is not a loop: `break label` leaves it.
    Labeled {
        label: Arc<str>,
        body: Vec<Stmt>,
    },
    Return(Option<Expr>),
    /// `throw value`.
    Throw(Expr),
    /// `temp = await value`: the function waits for `value` to settle,
    /// then goes on with its value in `temp`, or throws its reason. Every
    /// `await` stands alone this way, so that a waiting function only
    /// ever stops between statements.
    Await {
        temp: Ident,
        value: Expr,
    },
    /// `try`, with a `catch` (and its parameter) and a `finally`, at least
    /// one of them.
    Try {
        body: Vec<Stmt>,
        param: Option<Ident>,
        handler: Option<Vec<Stmt>>,
        finalizer: Option<Vec<Stmt>>,
    },
    /// `break`, with its label when it has one.
    Break(Option<Arc<str>>),
    Continue(Option<Arc<str>>),
    /// `{ ... }`: a scope.
    Block(Vec<Stmt>),
    /// Statements that are not a scope, such as `let a = 1, b = 2`.
    Sequence(Vec<Stmt>),
}

#[derive(Debug)]
pub(crate) enum Expr {
    Literal(Value),
    /// A name before resolution.
    Name(Ident),
    /// A resolved variable.
    Var(Var),
    /// A name declared nowhere, which is not a global the engine knows:
    /// reading it throws a `ReferenceError`.
    Unbound(Arc<str>),
    /// An exception JavaScript raises at run time for a mistake the
    /// resolver sees, such as assigning a constant: the whole message.
    Fail(Arc<str>),
    /// `a, b`: every expression in order, the value of the last.
    Sequence(Vec<Expr>),
    /// `a?.b.c`: the chain whose evaluation stops, giving `undefined`, at an
    /// [`Expr::Optional`] that finds `null` or `undefined`.
    OptionalChain(Box<Expr>),
    /// The value before `?.` in an optional chain.
    Optional(Box<Expr>),
    /// `new callee(args)`.
    New {
        callee: Box<Expr>,
        args: Vec<Expr>,
        text: Arc<str>,
    },
    Class(Box<Class>),
    Intrinsic {
        op: Intrinsic,
        args: Vec<Expr>,
    },
    /// `...value` among arguments or elements, until the parser rewrites
    /// the call or the literal.
    Spread(Box<Expr>),
    /// `await value`, until the parser lifts it into a [`Stmt::Await`].
    Await(Box<Expr>),
    /// `super(args)`, in a derived constructor; `spread` is an array whose
    /// elements follow `args`. Binds `this`, then runs the instance fields.
    SuperCall {
        args: Vec<Expr>,
        spread: Option<Box<Expr>>,
        this: Box<Expr>,
        new_target: Ident,
        fields: Box<Expr>,
    },
    /// `super.key`, or `super.key(args)` with `call`: looks from the parent
    /// of the home object, with `this` as the receiver.
    SuperMember {
        key: Key,
        call: Option<(Vec<Expr>, Arc<str>)>,
        this: Box<Expr>,
        class: Box<Expr>,
        is_static: bool,
    },
    /// Runs the instance fields function, if the class has one, on `this`.
    InitFields {
        fields: Box<Expr>,
        this: Box<Expr>,
    },
    /// `key = value` in a class body: defines an own property of `this`.
    DefineField {
        key: Arc<str>,
        value: Box<Expr>,
        this: Box<Expr>,
    },
    /// `delete object[key]`.
    Delete {
        object: Box<Expr>,
        key: Key,
        strict: bool,
    },
    /// The object of a function declared at the top level of the script.
    FunctionRef(FuncId),
    /// A global the engine provides: `Math`, `JSON`, `console`, `Object`...
    Global(Global),
    /// `function () {}` or `() => {}`: creates a closure.
    Function(FuncId),
    /// `this`; `var` is set by the resolver. Outside strict mode, a `this`
    /// that is not an object would be the global object or a wrapper.
    This {
        offset: usize,
        var: Option<Var>,
        strict: bool,
    },
    /// `x = value`, or `x op= value` when `op` is set.
    Assign {
        target: Ident,
        op: Option<ArithOp>,
        value: Box<Expr>,
    },
    /// `++x`, `x++`, `--x` or `x--`.
    Update {
        target: Ident,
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
    /// A direct call to a function declared at the top level, which the
    /// compiler specialises by argument types. Set by the resolver.
    Call {
        callee: FuncId,
        args: Vec<Expr>,
    },
    /// `callee(args)` for any other callee; `this` is `undefined`. `text`
    /// names the callee in the error when it is not a function.
    CallValue {
        callee: Box<Expr>,
        args: Vec<Expr>,
        text: Arc<str>,
        /// `callee?.(args)`.
        optional: bool,
    },
    /// `object.key(args)`: `this` is the object.
    CallMethod {
        object: Box<Expr>,
        key: Key,
        args: Vec<Expr>,
        text: Arc<str>,
        /// `object.key?.(args)`.
        optional: bool,
    },
    /// `{key: value, ...}`, in source order.
    Object(Vec<PropDef>),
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
        strict: bool,
    },
    /// `++object.key` and the other updates of a property.
    UpdateMember {
        object: Box<Expr>,
        key: Key,
        increment: bool,
        prefix: bool,
        strict: bool,
    },
}

/// A property of an object literal.
#[derive(Debug)]
pub(crate) struct PropDef {
    pub(crate) key: Key,
    pub(crate) kind: PropKind,
    pub(crate) value: Expr,
}

/// What a property of a literal defines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PropKind {
    Data,
    /// `get key() {}`: `value` is the function.
    Getter,
    /// `set key(v) {}`.
    Setter,
    /// `__proto__: value` sets the prototype.
    Proto,
    /// `...value`: copies the own enumerable properties of `value`.
    Spread,
    /// `name = value` in a literal that is a destructuring pattern; an
    /// error anywhere else.
    CoverInit,
}

/// How a failed iteration is reported: V8 words it after where it fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IterKind {
    /// `for...of`, `[...x]`, an array pattern of a declaration: the
    /// source text of the value.
    Text,
    /// `f(...x)` and `new F(...x)`.
    Call,
    /// An array pattern of a parameter or an assignment: the value.
    Value,
    /// An array pattern under a property of an object pattern: the text of
    /// the outermost value.
    Property,
    /// What a call returned: the text of the callee, as in "f is not a
    /// function or its return value is not iterable".
    CallResult,
    /// A value whose error V8 words in a way the engine does not know:
    /// refused when it is not iterable.
    Unknown,
}

/// How [`Intrinsic::Iterate`] hands over what an iterable gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IterMode {
    /// Every value, in a new array: what spread takes.
    Copy,
    /// An array whose elements a pattern reads by index: an array itself,
    /// the code points of a string, or the first `count` values of
    /// anything else. Only for patterns that run no code between two
    /// steps, which then cannot tell.
    Take,
    /// The same, except that an iterator object comes itself, to be
    /// stepped by [`Intrinsic::IterAt`] as the pattern reads it: for
    /// assignments to names, which run no code but may throw between two
    /// steps (a constant, the temporal dead zone), after which the script
    /// may use the iterator again.
    Share,
    /// An iterator a pattern steps with [`Intrinsic::IterAt`], one element
    /// at a time, for patterns whose defaults, nested patterns or targets
    /// run code between two steps.
    Step,
}

/// The `count` of [`Intrinsic::Iterate`] that takes every value.
pub(crate) const EVERY: u32 = u32::MAX;

/// An operation the parser writes when it turns destructuring, spread and
/// `for...of` into simpler code; its operands are the expression's `args`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Intrinsic {
    /// What an iterable gives, handed over as `mode` says: what a pattern
    /// takes stops at `count` values, [`EVERY`] for all of them.
    Iterate {
        mode: IterMode,
        kind: IterKind,
        count: u32,
        text: Arc<str>,
    },
    /// Its operand, unless `null` or `undefined`, which an object pattern
    /// cannot destructure: `key` is the pattern's first written key, `text`
    /// the source of the value, `nested` for a pattern inside another.
    RequireObject {
        key: Option<Arc<str>>,
        text: Option<Arc<str>>,
        nested: bool,
    },
    /// A new object with the own enumerable properties of the first
    /// operand, except the keys the others give.
    ObjectRest,
    /// The elements of an array from this index on, or every value an
    /// iterator has left.
    ArrayRest(usize),
    /// Element `n` of what [`Intrinsic::Iterate`] handed over: of an
    /// array, by index; of an iterator, its next value, `undefined` once it
    /// is done. A pattern reads its elements in order, holes included.
    IterAt(usize),
    /// The keys `for...in` visits.
    ForInKeys,
    /// Whether a key `for...in` is about to visit is still there.
    ForInHas,
    /// `ToPropertyKey` of the operand: a string or a symbol.
    PropertyKey,
    /// Names the function of the first operand after the property key of
    /// the second, as a computed key does (`[desc]` for a symbol), with
    /// `get ` or `set ` before it for an accessor; gives the function.
    NameFunction(Option<&'static str>),
    /// An array of the operands, the marked ones being arrays whose
    /// elements are spread.
    Spread(Box<[bool]>),
    /// Calls the first operand with the second as `this` and the elements
    /// of the third as arguments.
    Apply(Arc<str>),
    /// A new regular expression for a literal, whose pattern and flags
    /// the parser checked.
    RegExp {
        pattern: Arc<str>,
        flags: crate::regexp::Flags,
    },
    /// Reads a global of the realm that the script does not declare: one
    /// another script declared, before or after this one was compiled.
    RealmGet(Arc<str>),
    /// `typeof` of such a global: `"undefined"` when nobody declared it.
    RealmTypeof(Arc<str>),
    /// Assigns the operand to such a global.
    RealmSet { name: Arc<str>, strict: bool },
    /// The global object: `this` at the top level of a script of a realm.
    GlobalThis,
    /// `++` or `--` on such a global.
    RealmUpdate {
        name: Arc<str>,
        increment: bool,
        prefix: bool,
    },
    /// Starts the iteration of `for...of`: a hidden iterator object that
    /// reads an array by index while its length allows, a string by code
    /// points, a map or a set through a cursor the map keeps up to date,
    /// or steps an iterator object. Dropping it when the loop ends gives
    /// back its cursor.
    Iterator { kind: IterKind, text: Arc<str> },
    /// Moves the iterator to its next value: whether there is one.
    IterNext,
    /// The value the iterator is at.
    IterValue,
    /// `new` on the first operand with the elements of the second.
    Construct(Arc<str>),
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
    Void,
    /// The conversion of a template literal's substitution.
    ToString,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArithOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Pow,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    UShr,
}

impl ArithOp {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Sub => "sub",
            Self::Mul => "mul",
            Self::Div => "div",
            Self::Rem => "rem",
            Self::Pow => "pow",
            Self::BitAnd => "and",
            Self::BitOr => "or",
            Self::BitXor => "xor",
            Self::Shl => "shl",
            Self::Shr => "shr",
            Self::UShr => "ushr",
        }
    }

    /// The operator as written.
    pub(crate) fn symbol(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
            Self::Rem => "%",
            Self::Pow => "**",
            Self::BitAnd => "&",
            Self::BitOr => "|",
            Self::BitXor => "^",
            Self::Shl => "<<",
            Self::Shr => ">>",
            Self::UShr => ">>>",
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
    LooseEq,
    LooseNe,
    /// `key in object`.
    In,
    InstanceOf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LogicalOp {
    And,
    Or,
    /// `??`.
    Nullish,
}

impl LogicalOp {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::And => "and",
            Self::Or => "or",
            Self::Nullish => "nullish",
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
        Stmt::Return(_) | Stmt::Break(_) | Stmt::Continue(_) | Stmt::Throw(_) => false,
        Stmt::Await { .. } => true,
        // Conservative: any of the three parts may complete.
        Stmt::Try { .. } => true,
        Stmt::If {
            then, otherwise, ..
        } => completes(then) || completes(otherwise),
        Stmt::Block(body) | Stmt::Sequence(body) => completes(body),
        // Conservative for `do ... while` too: a `continue` reaches the test.
        Stmt::While {
            condition, body, ..
        } => !is_true(condition) || breaks(body),
        Stmt::For {
            condition, body, ..
        } => !condition.as_ref().is_none_or(is_true) || breaks(body),
        // Conservative: a switch or a labelled statement may complete.
        Stmt::Switch { .. } | Stmt::Labeled { .. } => true,
        Stmt::Expr(_)
        | Stmt::Declare { .. }
        | Stmt::Var(_)
        | Stmt::FunctionDecl { .. }
        | Stmt::Enter { .. } => true,
    }
}

fn is_true(expr: &Expr) -> bool {
    matches!(expr, Expr::Literal(Value::Boolean(true)))
}

/// Returns whether `stmts` may contain a `break` that leaves the enclosing
/// loop: any `break` outside a nested loop or switch, and any labelled one.
fn breaks(stmts: &[Stmt]) -> bool {
    stmts.iter().any(|stmt| match stmt {
        Stmt::Break(_) => true,
        Stmt::If {
            then, otherwise, ..
        } => breaks(then) || breaks(otherwise),
        Stmt::Block(body) | Stmt::Sequence(body) | Stmt::Labeled { body, .. } => breaks(body),
        Stmt::While { body, .. } | Stmt::For { body, .. } => labeled_breaks(body),
        Stmt::Switch { cases, .. } => cases.iter().any(|(_, body)| labeled_breaks(body)),
        _ => false,
    })
}

/// Returns whether `stmts` may contain a labelled `break`.
fn labeled_breaks(stmts: &[Stmt]) -> bool {
    stmts.iter().any(|stmt| match stmt {
        Stmt::Break(Some(_)) => true,
        Stmt::If {
            then, otherwise, ..
        } => labeled_breaks(then) || labeled_breaks(otherwise),
        Stmt::Block(body)
        | Stmt::Sequence(body)
        | Stmt::Labeled { body, .. }
        | Stmt::While { body, .. }
        | Stmt::For { body, .. } => labeled_breaks(body),
        Stmt::Switch { cases, .. } => cases.iter().any(|(_, body)| labeled_breaks(body)),
        _ => false,
    })
}
