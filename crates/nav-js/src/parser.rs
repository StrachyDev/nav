// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Recursive-descent parser for the supported subset.
//!
//! Every construct outside the subset is rejected with
//! [`ErrorKind::Unsupported`] instead of being approximated. Names are left
//! as written: [`crate::resolve`] resolves them once the whole script is
//! known, since a function may use a variable declared after it. The parser
//! keeps what only the syntax tells: the source text of each function, the
//! name an anonymous function receives from what it is assigned to, strict
//! mode, and the text V8 uses for a callee in its errors.

use std::sync::Arc;

use crate::ast::{
    ArithOp, BinaryOp, CLASS_BINDING, Cases, Class, ClassMember, CompareOp, EVERY, Expr,
    FIELDS_BINDING, FuncId, Function, FunctionKind, Home, Ident, Intrinsic, IterKind, IterMode,
    Key, LogicalOp, NEW_TARGET, PropDef, PropKind, SCRIPT, Script, Stmt, UnaryOp,
};
use crate::lexer::{Lexed, Token, tokenize};
use crate::number::number_to_string;
use crate::value::Value;
use crate::{Error, ErrorKind};

/// Deepest nesting of statements and expressions, so that hostile input
/// cannot exhaust the stack. Each operator of a chain such as `a + b + c`
/// counts, since the tree nests one level per operator.
const MAX_NESTING: usize = 1_000;

const RESERVED: &[&str] = &[
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "null",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

/// Names a declaration may not bind in the subset.
const PROTECTED: &[&str] = &["undefined", "NaN", "Infinity", "eval", "arguments"];

/// Globals of JavaScript or of browsers that the engine does not provide:
/// using one is unsupported, even in `typeof`, so that feature detection
/// never silently takes the wrong branch.
pub(crate) const UNSUPPORTED_GLOBALS: &[&str] = &[
    "ArrayBuffer",
    "Atomics",
    "BigInt",
    "BigInt64Array",
    "BigUint64Array",
    "DataView",
    "Error",
    "EvalError",
    "FinalizationRegistry",
    "Float32Array",
    "Float64Array",
    "Int16Array",
    "Int32Array",
    "Int8Array",
    "Intl",
    "Proxy",
    "RangeError",
    "ReferenceError",
    "Reflect",
    "SharedArrayBuffer",
    "SyntaxError",
    "TypeError",
    "URIError",
    "Uint16Array",
    "Uint32Array",
    "Uint8Array",
    "Uint8ClampedArray",
    "WeakMap",
    "WeakRef",
    "WeakSet",
    "decodeURI",
    "decodeURIComponent",
    "escape",
    "eval",
    "globalThis",
    "unescape",
    "Iterator",
    "alert",
    "atob",
    "btoa",
    "cancelAnimationFrame",
    "clearInterval",
    "clearTimeout",
    "close",
    "confirm",
    "crypto",
    "customElements",
    "document",
    "fetch",
    "frames",
    "getComputedStyle",
    "history",
    "indexedDB",
    "localStorage",
    "location",
    "matchMedia",
    "navigator",
    "open",
    "parent",
    "performance",
    "postMessage",
    "process",
    "prompt",
    "requestAnimationFrame",
    "require",
    "screen",
    "screenX",
    "screenY",
    "screenLeft",
    "screenTop",
    "innerWidth",
    "innerHeight",
    "outerWidth",
    "outerHeight",
    "devicePixelRatio",
    "scrollX",
    "scrollY",
    "pageXOffset",
    "pageYOffset",
    "visualViewport",
    "self",
    "sessionStorage",
    "setInterval",
    "setTimeout",
    "structuredClone",
    "top",
    "window",
    "Worker",
    "XMLHttpRequest",
    "WebSocket",
    "Event",
    "EventTarget",
    "CustomEvent",
    "HTMLElement",
    "Element",
    "Node",
    "URL",
    "URLSearchParams",
    "FormData",
    "Headers",
    "Request",
    "Response",
    "Blob",
    "File",
    "FileReader",
    "Image",
    "Audio",
    "AbortController",
    "TextEncoder",
    "TextDecoder",
    "MutationObserver",
    "IntersectionObserver",
    "ResizeObserver",
    "PerformanceTiming",
    "SVGElement",
    "MathMLElement",
    "DOMException",
    "module",
    "exports",
    "define",
    "Buffer",
    "global",
    "arguments",
];

pub(crate) fn parse(source: &str) -> Result<Script, Error> {
    let tokens = tokenize(source)?;
    let matching = matching_parens(&tokens);
    let parser = Parser {
        source,
        tokens,
        matching,
        pos: 0,
        functions: Vec::new(),
        context: Context::new(false, false),
        depth: 0,
        no_in: false,
        hidden: 0,
        pending_async: false,
        async_start: None,
    };
    parser.script()
}

/// For each `(`, the index of its `)`, so that telling an arrow function
/// from a parenthesis takes one look.
fn matching_parens(tokens: &[Lexed]) -> Vec<Option<usize>> {
    let mut matching = vec![None; tokens.len()];
    let mut open = Vec::new();
    for (index, lexed) in tokens.iter().enumerate() {
        match lexed.token {
            Token::Punct("(") => open.push(index),
            Token::Punct(")") => {
                if let Some(start) = open.pop() {
                    matching[start] = Some(index);
                }
            }
            _ => {}
        }
    }
    matching
}

/// Parameter names with their offsets.
type Params = Vec<(Arc<str>, usize)>;

/// How the key of a literal's property was written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PropertyNameKind {
    Identifier,
    Literal,
    Computed,
}

impl PropertyNameKind {
    /// `__proto__: v` sets the prototype however the key is written, but a
    /// computed `["__proto__"]` does not; neither does the shorthand.
    fn is_shorthand_only(self) -> bool {
        self == Self::Computed
    }
}

/// The function being parsed.
struct Context {
    loops: usize,
    /// Switches entered: an unlabelled `break` may leave them.
    switches: usize,
    /// The labels in scope, and whether each names a loop.
    labels: Vec<(Arc<str>, bool)>,
    /// Blocks and branches entered: functions may only be declared outside
    /// them.
    nested: usize,
    in_function: bool,
    strict: bool,
    /// The hidden variables destructuring and spread need, declared with
    /// `var` at the start of the function.
    temps: Vec<Arc<str>>,
    /// Inside the body of an async function, where `await` is an operator.
    in_async: bool,
    /// The function is async: its body, once its parameters are parsed.
    async_function: bool,
    /// The function, or an arrow function in it, names `arguments`.
    uses_arguments: bool,
}

impl Context {
    fn new(in_function: bool, strict: bool) -> Self {
        Self {
            loops: 0,
            switches: 0,
            labels: Vec::new(),
            nested: 0,
            in_function,
            strict,
            temps: Vec::new(),
            in_async: false,
            async_function: false,
            uses_arguments: false,
        }
    }
}

/// The `var` that declares the hidden variables of a function, first in it.
fn declare_temps(temps: Vec<Arc<str>>, body: &mut Vec<Stmt>) {
    if !temps.is_empty() {
        let declared = temps
            .into_iter()
            .map(|name| (Ident::new(name, 0), None))
            .collect();
        body.insert(0, Stmt::Var(declared));
    }
}

fn name_at(name: &Arc<str>, offset: usize) -> Expr {
    Expr::Name(Ident::new(Arc::clone(name), offset))
}

/// `function` named after the property key held in `held`, if any.
fn named(function: Expr, held: Option<Arc<str>>, prefix: Option<&'static str>) -> Expr {
    match held {
        Some(held) => Expr::Intrinsic {
            op: Intrinsic::NameFunction(prefix),
            args: vec![function, name_at(&held, 0)],
        },
        None => function,
    }
}

/// `name === undefined ? default : name`.
fn or_default(name: &Arc<str>, default: Expr, offset: usize) -> Expr {
    Expr::Conditional {
        condition: Box::new(binary(
            BinaryOp::StrictEq,
            name_at(name, offset),
            Expr::Literal(Value::Undefined),
        )),
        then: Box::new(default),
        otherwise: Box::new(name_at(name, offset)),
    }
}

/// Assigning `value` to a name or a property.
fn assign_to(target: Expr, value: Expr, strict: bool) -> Expr {
    match target {
        Expr::Member { object, key } => Expr::AssignMember {
            object,
            key,
            op: None,
            value: Box::new(value),
            strict,
        },
        Expr::Name(target) => Expr::Assign {
            target,
            op: None,
            value: Box::new(value),
        },
        other => other,
    }
}

struct Parser<'a> {
    source: &'a str,
    tokens: Vec<Lexed>,
    matching: Vec<Option<usize>>,
    pos: usize,
    functions: Vec<Option<Function>>,
    context: Context,
    depth: usize,
    /// Set while parsing the initialiser of a `for` loop, where `in` would
    /// start a `for...in` loop rather than be an operator.
    no_in: bool,
    /// Numbers the hidden names the parser makes.
    hidden: usize,
    /// Set by `async` before the function it marks is parsed.
    pending_async: bool,
    /// Where an `async` arrow function starts, its `async` included.
    async_start: Option<usize>,
}

/// A destructuring pattern as written, before the parser turns it into
/// plain reads and bindings.
enum Pattern {
    /// A name the pattern declares.
    Name(Arc<str>, usize),
    /// What an assignment pattern assigns: a name or a property.
    Target(Expr),
    Array {
        elements: Vec<Option<(Pattern, Option<Expr>)>>,
        rest: Option<Box<Pattern>>,
    },
    Object {
        properties: Vec<(Key, Pattern, Option<Expr>)>,
        rest: Option<Box<Pattern>>,
    },
}

impl Pattern {
    /// The names the pattern declares.
    fn names(&self, out: &mut Vec<Arc<str>>) {
        match self {
            Self::Name(name, _) => out.push(Arc::clone(name)),
            Self::Target(_) => {}
            Self::Array { elements, rest } => {
                for (pattern, _) in elements.iter().flatten() {
                    pattern.names(out);
                }
                if let Some(rest) = rest {
                    rest.names(out);
                }
            }
            Self::Object { properties, rest } => {
                for (_, pattern, _) in properties {
                    pattern.names(out);
                }
                if let Some(rest) = rest {
                    rest.names(out);
                }
            }
        }
    }
}

/// How the names of a pattern are bound.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Binding {
    Let,
    Const,
    Var,
    Assign,
}

/// One step of a destructuring, in the order it runs: a hidden variable
/// that holds a value, or a name or target that gets one.
enum Step {
    Hidden(Arc<str>, Expr),
    Bind(Pattern, Expr),
    /// An expression evaluated for its effect: the step of a hole.
    Eval(Expr),
}

/// What a destructuring says when its value cannot be destructured.
#[derive(Clone)]
struct Source {
    /// The source text of the value, at the outermost pattern.
    text: Option<Arc<str>>,
    nested: bool,
    iterate: IterKind,
    /// The text V8 shows for the outermost value of the destructuring.
    outer: Arc<str>,
    /// Whether the pattern declares its names, which then cannot throw
    /// when bound; an assignment can (a constant, the temporal dead zone).
    declares: bool,
    /// Whether the value is a new array literal, which nothing else can
    /// reach: only for the outermost pattern.
    fresh: bool,
}

impl Source {
    /// The source of a destructuring whose value is `value`: an array
    /// pattern names it when V8 can print it, else shows the value.
    fn of(value: &Expr) -> Self {
        let printed = iteration_text(value);
        Self {
            text: Some(
                printed
                    .clone()
                    .unwrap_or_else(|| Arc::from(callee_text(value))),
            ),
            nested: false,
            iterate: if printed.is_some() {
                IterKind::Text
            } else {
                IterKind::Value
            },
            outer: printed.unwrap_or_else(|| Arc::from(callee_text(value))),
            declares: true,
            fresh: matches!(
                value,
                Expr::Array(_)
                    | Expr::Intrinsic {
                        op: Intrinsic::Spread(_),
                        ..
                    }
            ),
        }
    }

    /// A source with no text of its own, such as a parameter.
    fn unnamed(outer: &str, text: Option<&str>, iterate: IterKind) -> Self {
        Self {
            text: text.map(Arc::from),
            nested: false,
            iterate,
            outer: Arc::from(outer),
            declares: true,
            fresh: false,
        }
    }
}

/// How V8 prints an expression in an iteration error, when it does:
/// names, literals, and object literals as `{(intermediate value)...}`.
fn iteration_text(expr: &Expr) -> Option<Arc<str>> {
    Some(Arc::from(match expr {
        Expr::Name(ident) => ident.name.to_string(),
        Expr::Literal(Value::Number(number)) => number_to_string(*number),
        Expr::Literal(Value::Null) => "null".to_owned(),
        Expr::Literal(Value::Undefined) => "undefined".to_owned(),
        Expr::Literal(Value::Boolean(value)) => value.to_string(),
        Expr::Object(properties) => {
            format!("{{{}}}", "(intermediate value)".repeat(properties.len()))
        }
        Expr::Array(elements) => {
            let parts: Option<Vec<Arc<str>>> = elements.iter().map(iteration_text).collect();
            format!("[{}]", parts?.join(","))
        }
        _ => return None,
    }))
}

/// A callee V8 prints in "... is not a function or its return value is not
/// iterable": a name, `this`, properties of those, and calls of those.
fn simple_callee(expr: &Expr) -> bool {
    match expr {
        Expr::Name(_) | Expr::This { .. } => true,
        Expr::Member { object, key } => simple_member(object, key),
        // Printed as their callee.
        Expr::CallValue { callee, .. } => simple_callee(callee),
        Expr::CallMethod { object, key, .. } => simple_member(object, key),
        _ => false,
    }
}

/// Whether V8 prints `object.key` as a callee.
fn simple_member(object: &Expr, key: &Key) -> bool {
    simple_callee(object)
        && match key {
            Key::Static(_) => true,
            Key::Computed(key) => matches!(
                &**key,
                Expr::Literal(Value::String(_) | Value::IllFormedString(_))
            ),
        }
}

/// The callee text of a call or a `new` whose result is
/// iterated, when V8 prints it: `Some(None)` for a call it prints in a way
/// the engine does not know; `None` for what is not a call.
fn call_text(expr: &Expr) -> Option<Option<String>> {
    match expr {
        Expr::CallValue { callee, .. } | Expr::New { callee, .. } => {
            Some(simple_callee(callee).then(|| printed_text(callee, true)))
        }
        Expr::CallMethod { object, key, .. } => {
            Some(simple_member(object, key).then(|| printed_member(object, key, true)))
        }
        _ => None,
    }
}

/// The text and kind of the error for iterating `expr` where V8 prints the
/// source: `for...of` and spread in an array.
fn iterated_text(expr: &Expr) -> (Arc<str>, IterKind) {
    match call_text(expr) {
        Some(Some(text)) => (Arc::from(text), IterKind::CallResult),
        Some(None) => (Arc::from(""), IterKind::Unknown),
        None => (Arc::from(printed_text(expr, true)), IterKind::Text),
    }
}

/// A parameter as written: its pattern, its default, whether it is the
/// rest one, and its tokens.
struct Parameter {
    pattern: Pattern,
    default: Option<Expr>,
    rest: bool,
    tokens: std::ops::Range<usize>,
}

/// Parameters after the parser turned patterns and defaults into code.
struct Parameters {
    names: Params,
    rest: bool,
    /// Code that runs first in the body: defaults and destructuring.
    prologue: Vec<Stmt>,
    length: Option<usize>,
    /// Whether every parameter is a plain name.
    simple: bool,
    checks: Vec<ParamCheck>,
}

/// What the parser checks of a parameter once the body is known.
struct ParamCheck {
    /// The tokens of what it reads: its default, or its whole pattern.
    tokens: std::ops::Range<usize>,
    names: Vec<Arc<str>>,
    plain: bool,
    has_default: bool,
}

/// Whether arguments or elements spread an iterable.
fn has_spread(args: &[Expr]) -> bool {
    args.iter().any(|arg| matches!(arg, Expr::Spread(_)))
}

/// The array of `args`, those written `...x` spread.
fn spread_list(args: Vec<Expr>, kind: IterKind) -> Expr {
    let mask: Box<[bool]> = args
        .iter()
        .map(|arg| matches!(arg, Expr::Spread(_)))
        .collect();
    let args = args
        .into_iter()
        .map(|arg| match arg {
            Expr::Spread(inner) => {
                let (text, kind) = match kind {
                    IterKind::Text => iterated_text(&inner),
                    kind => (Arc::from(callee_text(&inner)), kind),
                };
                Expr::Intrinsic {
                    op: Intrinsic::Iterate {
                        mode: IterMode::Copy,
                        kind,
                        count: EVERY,
                        text,
                    },
                    args: vec![*inner],
                }
            }
            other => other,
        })
        .collect();
    Expr::Intrinsic {
        op: Intrinsic::Spread(mask),
        args,
    }
}

fn assignment_operator(punct: &str) -> Option<Option<ArithOp>> {
    match punct {
        "=" => Some(None),
        "+=" => Some(Some(ArithOp::Add)),
        "-=" => Some(Some(ArithOp::Sub)),
        "*=" => Some(Some(ArithOp::Mul)),
        "/=" => Some(Some(ArithOp::Div)),
        "%=" => Some(Some(ArithOp::Rem)),
        "**=" => Some(Some(ArithOp::Pow)),
        "&=" => Some(Some(ArithOp::BitAnd)),
        "|=" => Some(Some(ArithOp::BitOr)),
        "^=" => Some(Some(ArithOp::BitXor)),
        "<<=" => Some(Some(ArithOp::Shl)),
        ">>=" => Some(Some(ArithOp::Shr)),
        ">>>=" => Some(Some(ArithOp::UShr)),
        _ => None,
    }
}

/// `&&=`, `||=` and `??=`: the operator they short-circuit with.
fn logical_assignment(punct: &str) -> Option<LogicalOp> {
    match punct {
        "&&=" => Some(LogicalOp::And),
        "||=" => Some(LogicalOp::Or),
        "??=" => Some(LogicalOp::Nullish),
        _ => None,
    }
}

fn binary(op: BinaryOp, left: Expr, right: Expr) -> Expr {
    Expr::Binary {
        op,
        left: Box::new(left),
        right: Box::new(right),
    }
}

fn logical(op: LogicalOp, left: Expr, right: Expr) -> Expr {
    Expr::Logical {
        op,
        left: Box::new(left),
        right: Box::new(right),
    }
}

fn flatten(stmt: Stmt) -> Vec<Stmt> {
    match stmt {
        Stmt::Block(body) | Stmt::Sequence(body) => body,
        stmt => vec![stmt],
    }
}

/// The text V8 prints for an expression in its errors; without the `(...)`
/// of calls in those of iterations.
fn printed_text(expr: &Expr, iterator: bool) -> String {
    match expr {
        Expr::Name(ident) => ident.name.to_string(),
        Expr::This { .. } => "this".to_owned(),
        Expr::Literal(Value::String(text)) => format!("\"{text}\""),
        Expr::Literal(Value::IllFormedString(_)) => crate::UNPRINTABLE.to_owned(),
        Expr::Literal(value) => value.to_string(),
        Expr::Intrinsic {
            op: Intrinsic::RegExp { pattern, flags },
            ..
        } => format!("/{pattern}/{}", flags.text()),
        Expr::Member { object, key } => printed_member(object, key, iterator),
        // V8 leaves `(...)` out of the errors of iterations.
        Expr::CallValue { callee, .. } if iterator => printed_text(callee, iterator),
        Expr::CallMethod { object, key, .. } if iterator => printed_member(object, key, iterator),
        Expr::CallValue { callee, .. } => format!("{}(...)", printed_text(callee, iterator)),
        Expr::CallMethod { object, key, .. } => {
            format!("{}(...)", printed_member(object, key, iterator))
        }
        Expr::OptionalChain(inner) => printed_text(inner, iterator),
        Expr::Binary { op, left, right } => {
            let op = match op {
                BinaryOp::Arith(op) => op.symbol(),
                BinaryOp::Compare(CompareOp::Lt) => "<",
                BinaryOp::Compare(CompareOp::Gt) => ">",
                BinaryOp::Compare(CompareOp::Le) => "<=",
                BinaryOp::Compare(CompareOp::Ge) => ">=",
                BinaryOp::StrictEq => "===",
                BinaryOp::StrictNe => "!==",
                BinaryOp::LooseEq => "==",
                BinaryOp::LooseNe => "!=",
                BinaryOp::In => "in",
                BinaryOp::InstanceOf => "instanceof",
            };
            format!(
                "({} {op} {})",
                printed_text(left, iterator),
                printed_text(right, iterator)
            )
        }
        Expr::Logical { op, left, right } => {
            let op = match op {
                LogicalOp::And => "&&",
                LogicalOp::Or => "||",
                LogicalOp::Nullish => "??",
            };
            format!(
                "({} {op} {})",
                printed_text(left, iterator),
                printed_text(right, iterator)
            )
        }
        // V8 folds a negated number literal into a literal.
        Expr::Unary {
            op: UnaryOp::Minus,
            operand,
        } if matches!(**operand, Expr::Literal(Value::Number(_))) => {
            format!("-{}", printed_text(operand, iterator))
        }
        Expr::Unary { op, operand } => {
            let op = match op {
                UnaryOp::Minus => "-",
                UnaryOp::Plus => "+",
                UnaryOp::Not => "!",
                UnaryOp::Typeof => "typeof ",
                UnaryOp::Void => "void ",
                UnaryOp::ToString => "",
            };
            format!("({op}{})", printed_text(operand, iterator))
        }
        Expr::Assign { target, .. } => target.name.to_string(),
        Expr::Array(elements) => {
            let elements: Vec<String> = elements
                .iter()
                .map(|element| printed_text(element, iterator))
                .collect();
            format!("[{}]", elements.join(","))
        }
        Expr::Object(properties) if properties.is_empty() => "{}".to_owned(),
        _ => "(intermediate value)".to_owned(),
    }
}

fn printed_member(object: &Expr, key: &Key, iterator: bool) -> String {
    // `a?.b` keeps its `?.` in V8's text.
    let (object, dot) = match object {
        Expr::Optional(inner) => (printed_text(inner, iterator), "?."),
        other => (printed_text(other, iterator), "."),
    };
    if dot == "?." {
        return match key {
            Key::Static(name) => format!("{object}?.{name}"),
            Key::Computed(key) => format!("{object}?.[{}]", printed_text(key, iterator)),
        };
    }
    match key {
        Key::Static(name) => format!("{object}.{name}"),
        Key::Computed(key) => match &**key {
            Expr::Literal(Value::String(name)) => format!("{object}.{name}"),
            key => format!("{object}[{}]", printed_text(key, iterator)),
        },
    }
}

/// The text V8 uses for a callee in "... is not a function", so that the
/// errors read the same.
fn callee_text(expr: &Expr) -> String {
    printed_text(expr, false)
}

fn new_function(
    name: Arc<str>,
    kind: FunctionKind,
    param_names: Vec<(Arc<str>, usize)>,
    body: Vec<Stmt>,
    strict: bool,
    source: Arc<str>,
) -> Function {
    Function {
        name,
        kind,
        parent: None,
        params: param_names.len(),
        param_names,
        locals: Vec::new(),
        captured: Vec::new(),
        captures: Vec::new(),
        this_local: None,
        binds_own_name: false,
        self_local: None,
        top_level: false,
        strict,
        source,
        body,
        rest: false,
        home: None,
        new_target_local: None,
        length: None,
        is_async: false,
        uses_arguments: false,
        arguments_local: None,
    }
}

/// `this`, as the parser writes it in code it adds to a class.
fn this_at(offset: usize) -> Expr {
    Expr::This {
        offset,
        var: None,
        strict: true,
    }
}

/// A class's field initialisers as the body of the function that runs
/// them: each defines a property of `this`.
fn field_body(fields: Vec<(Arc<str>, Option<Expr>, usize)>) -> Vec<Stmt> {
    fields
        .into_iter()
        .map(|(key, value, offset)| {
            Stmt::Expr(Expr::DefineField {
                key,
                value: Box::new(value.unwrap_or(Expr::Literal(Value::Undefined))),
                this: Box::new(this_at(offset)),
            })
        })
        .collect()
}

impl Parser<'_> {
    // Tokens.

    fn token(&self) -> &Token {
        &self.tokens[self.pos].token
    }

    fn offset(&self) -> usize {
        self.tokens[self.pos].offset
    }

    /// The offset just past the last token consumed.
    fn previous_end(&self) -> usize {
        self.pos
            .checked_sub(1)
            .and_then(|index| self.tokens.get(index))
            .map_or(0, |lexed| lexed.end)
    }

    fn newline_before(&self) -> bool {
        self.tokens[self.pos].newline_before
    }

    fn at_eof(&self) -> bool {
        matches!(self.token(), Token::Eof)
    }

    fn advance(&mut self) {
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
    }

    fn is_punct(&self, punct: &str) -> bool {
        matches!(self.token(), Token::Punct(p) if *p == punct)
    }

    fn is_word(&self, word: &str) -> bool {
        matches!(self.token(), Token::Ident(name) if &**name == word)
    }

    fn punct_at(&self, index: usize) -> Option<&'static str> {
        match self.tokens.get(index).map(|lexed| &lexed.token) {
            Some(Token::Punct(punct)) => Some(punct),
            _ => None,
        }
    }

    fn eat_punct(&mut self, punct: &str) -> bool {
        let found = self.is_punct(punct);
        if found {
            self.advance();
        }
        found
    }

    fn expect_punct(&mut self, punct: &str) -> Result<(), Error> {
        if self.eat_punct(punct) {
            Ok(())
        } else {
            Err(self.syntax(format!("expected `{punct}`, found {}", self.describe())))
        }
    }

    fn describe(&self) -> String {
        match self.token() {
            Token::Number(_) => "a number".to_owned(),
            Token::String(_) | Token::IllFormedString(_) => "a string".to_owned(),
            Token::Ident(name) => format!("`{name}`"),
            Token::Punct(punct) => format!("`{punct}`"),
            Token::Template { .. } => "a template".to_owned(),
            Token::RegExp { .. } => "a regular expression".to_owned(),
            Token::Eof => "the end of the input".to_owned(),
        }
    }

    // Errors.

    fn error(&self, kind: ErrorKind, message: impl Into<String>) -> Error {
        Error::at(kind, message, self.source, self.offset())
    }

    fn error_at(&self, kind: ErrorKind, message: impl Into<String>, offset: usize) -> Error {
        Error::at(kind, message, self.source, offset)
    }

    fn syntax(&self, message: impl Into<String>) -> Error {
        self.error(ErrorKind::Syntax, message)
    }

    fn unsupported(&self, message: impl Into<String>) -> Error {
        self.error(ErrorKind::Unsupported, message)
    }

    fn enter(&mut self) -> Result<(), Error> {
        self.depth += 1;
        if self.depth > MAX_NESTING {
            Err(self.error(ErrorKind::Limit, "the script is nested too deeply"))
        } else {
            Ok(())
        }
    }

    fn leave(&mut self) {
        self.depth -= 1;
    }

    // Names.

    fn identifier(&mut self) -> Result<(Arc<str>, usize), Error> {
        let offset = self.offset();
        match self.token() {
            Token::Ident(name) if !RESERVED.contains(&&**name) => {
                let name = Arc::from(&**name);
                self.advance();
                Ok((name, offset))
            }
            _ => Err(self.syntax(format!("expected an identifier, found {}", self.describe()))),
        }
    }

    fn binding_name(&mut self) -> Result<(Arc<str>, usize), Error> {
        let (name, offset) = self.identifier()?;
        // Outside strict mode, `arguments` may be declared, and then names
        // that variable.
        if &*name == "arguments" {
            if self.context.strict {
                return Err(self.error_at(
                    ErrorKind::Syntax,
                    "Unexpected eval or arguments in strict mode",
                    offset,
                ));
            }
            return Ok((name, offset));
        }
        if PROTECTED.contains(&&*name) {
            return Err(self.error_at(
                ErrorKind::Unsupported,
                format!("`{name}` cannot be declared"),
                offset,
            ));
        }
        Ok((name, offset))
    }

    /// Gives an anonymous function the name of what it is assigned to when
    /// it is created, as `NamedEvaluation` does.
    fn name_function(&mut self, value: &Expr, name: &Arc<str>) {
        if let Expr::Class(class) = value
            && class.name.is_none()
            && let Some(Some(function)) = self.functions.get_mut(class.constructor)
            && function.name.is_empty()
        {
            function.name = Arc::clone(name);
            return;
        }
        if let Expr::Function(id) = value
            && let Some(Some(function)) = self.functions.get_mut(*id)
            && function.name.is_empty()
            && matches!(
                function.kind,
                FunctionKind::Expression | FunctionKind::Arrow
            )
        {
            function.name = Arc::clone(name);
        }
    }

    // Script and functions.

    fn script(mut self) -> Result<Script, Error> {
        self.functions.push(None);
        self.context.strict = self.directives();
        let mut body = Vec::new();
        while !self.at_eof() {
            body.push(self.statement()?);
        }
        declare_temps(std::mem::take(&mut self.context.temps), &mut body);
        let source: Arc<str> = Arc::from(self.source);
        self.functions[SCRIPT] = Some(Function {
            name: "<script>".into(),
            kind: FunctionKind::Script,
            parent: None,
            param_names: Vec::new(),
            params: 0,
            locals: Vec::new(),
            captured: Vec::new(),
            captures: Vec::new(),
            this_local: None,
            binds_own_name: false,
            self_local: None,
            top_level: false,
            strict: self.context.strict,
            source,
            body,
            rest: false,
            home: None,
            new_target_local: None,
            length: None,
            is_async: false,
            uses_arguments: false,
            arguments_local: None,
        });
        let functions = self
            .functions
            .into_iter()
            .map(|function| {
                function.ok_or_else(|| {
                    Error::new(ErrorKind::Internal, "a function was not finished parsing")
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Script {
            functions,
            realm: Vec::new(),
        })
    }

    /// Reads the directive prologue at the start of a body, without
    /// consuming it, and returns whether it makes the code strict.
    fn directives(&self) -> bool {
        let mut index = self.pos;
        let mut strict = self.context.strict;
        while let Some(Lexed {
            token: token @ (Token::String(_) | Token::IllFormedString(_)),
            offset,
            end,
            ..
        }) = self.tokens.get(index)
        {
            let next = self.tokens.get(index + 1);
            let ends = matches!(
                next,
                Some(Lexed {
                    token: Token::Punct(";" | "}") | Token::Eof,
                    ..
                }) | Some(Lexed {
                    token: Token::Ident(_)
                        | Token::String(_)
                        | Token::IllFormedString(_)
                        | Token::Number(_),
                    newline_before: true,
                    ..
                })
            );
            if !ends {
                break;
            }
            // Only the exact text counts: an escape makes it an ordinary
            // string.
            if let Token::String(text) = token
                && &**text == "use strict"
                && end - offset == "'use strict'".len()
            {
                strict = true;
            }
            index += 1;
            if matches!(
                self.tokens.get(index).map(|lexed| &lexed.token),
                Some(Token::Punct(";"))
            ) {
                index += 1;
            }
        }
        strict
    }

    /// Parses a function after its name, from `(`: the parameters and the
    /// body. `start` is where its source text begins.
    fn function_rest(
        &mut self,
        name: Arc<str>,
        kind: FunctionKind,
        start: usize,
    ) -> Result<FuncId, Error> {
        if self.is_punct("*") {
            return Err(self.unsupported("generator functions are not supported"));
        }
        let is_async = std::mem::take(&mut self.pending_async);
        self.expect_punct("(")?;
        let id = self.functions.len();
        self.functions.push(None);
        let strict = self.context.strict;
        let mut context = Context::new(true, strict);
        context.async_function = is_async;
        let outer = std::mem::replace(&mut self.context, context);
        let result = self
            .function_parts()
            .and_then(|(parameters, body, strict)| {
                let body = if is_async {
                    self.lift_stmts(body)?
                } else {
                    body
                };
                Ok((parameters, body, strict))
            });
        let temps = std::mem::take(&mut self.context.temps);
        let uses_arguments = self.context.uses_arguments;
        self.context = outer;
        let (mut parameters, body, strict) = result?;
        let body = self.function_body_with(&mut parameters, body, temps)?;
        let source = Arc::from(&self.source[start..self.previous_end()]);
        let mut function = new_function(name, kind, parameters.names, body, strict, source);
        function.uses_arguments = uses_arguments;
        function.rest = parameters.rest;
        function.length = parameters.length;
        function.is_async = is_async;
        self.functions[id] = Some(function);
        Ok(id)
    }

    fn function_parts(&mut self) -> Result<(Parameters, Vec<Stmt>, bool), Error> {
        let params = self.parameters()?;
        self.context.in_async = self.context.async_function;
        self.expect_punct("{")?;
        self.context.strict = self.directives();
        let body = self.statements_until_brace()?;
        Ok((params, body, self.context.strict))
    }

    /// The body of a function with what its parameters need first: their
    /// defaults and destructuring, after the hidden variables.
    fn function_body_with(
        &self,
        parameters: &mut Parameters,
        body: Vec<Stmt>,
        temps: Vec<Arc<str>>,
    ) -> Result<Vec<Stmt>, Error> {
        self.check_parameters(parameters, &body)?;
        let mut all = std::mem::take(&mut parameters.prologue);
        all.extend(body);
        declare_temps(temps, &mut all);
        Ok(all)
    }

    /// Whether evaluating `expr` awaits, outside the functions it creates.
    fn awaits(expr: &Expr) -> bool {
        match expr {
            Expr::Await(_) => true,
            Expr::Literal(_)
            | Expr::Name(_)
            | Expr::Var(_)
            | Expr::FunctionRef(_)
            | Expr::Function(_)
            | Expr::Global(_)
            | Expr::This { .. }
            | Expr::Unbound(_)
            | Expr::Fail(_)
            | Expr::Update { .. } => false,
            Expr::UpdateMember { object, key, .. } => Self::awaits(object) || Self::key_awaits(key),
            Expr::Assign { value, .. } => Self::awaits(value),
            Expr::Unary { operand, .. } => Self::awaits(operand),
            Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. } => {
                Self::awaits(left) || Self::awaits(right)
            }
            Expr::Conditional {
                condition,
                then,
                otherwise,
            } => Self::awaits(condition) || Self::awaits(then) || Self::awaits(otherwise),
            Expr::Call { args, .. } => args.iter().any(Self::awaits),
            Expr::CallValue { callee, args, .. } | Expr::New { callee, args, .. } => {
                Self::awaits(callee) || args.iter().any(Self::awaits)
            }
            Expr::CallMethod {
                object, key, args, ..
            } => Self::awaits(object) || Self::key_awaits(key) || args.iter().any(Self::awaits),
            Expr::Member { object, key } | Expr::Delete { object, key, .. } => {
                Self::awaits(object) || Self::key_awaits(key)
            }
            Expr::AssignMember {
                object, key, value, ..
            } => Self::awaits(object) || Self::key_awaits(key) || Self::awaits(value),
            Expr::Array(elements) | Expr::Sequence(elements) => elements.iter().any(Self::awaits),
            Expr::Intrinsic { args, .. } => args.iter().any(Self::awaits),
            Expr::Object(properties) => properties
                .iter()
                .any(|property| Self::key_awaits(&property.key) || Self::awaits(&property.value)),
            Expr::Spread(inner) | Expr::OptionalChain(inner) | Expr::Optional(inner) => {
                Self::awaits(inner)
            }
            Expr::Class(class) => class.extends.as_ref().is_some_and(Self::awaits),
            Expr::SuperCall { args, spread, .. } => {
                args.iter().any(Self::awaits) || spread.as_deref().is_some_and(Self::awaits)
            }
            Expr::SuperMember { key, call, .. } => {
                Self::key_awaits(key)
                    || call
                        .as_ref()
                        .is_some_and(|(args, _)| args.iter().any(Self::awaits))
            }
            Expr::InitFields { .. } | Expr::DefineField { .. } => false,
        }
    }

    fn key_awaits(key: &Key) -> bool {
        matches!(key, Key::Computed(expr) if Self::awaits(expr))
    }

    /// Stores `value` in a new hidden variable, read by what comes back.
    fn spill(&mut self, value: Expr, pre: &mut Vec<Stmt>) -> Expr {
        let name = self.spill_name(value, pre);
        name_at(&name, 0)
    }

    /// Stores `value` in a new hidden variable, whose name comes back.
    fn spill_name(&mut self, value: Expr, pre: &mut Vec<Stmt>) -> Arc<str> {
        let name = self.temp();
        pre.push(Stmt::Expr(Expr::Assign {
            target: Ident::new(Arc::clone(&name), 0),
            op: None,
            value: Box::new(value),
        }));
        name
    }

    /// Lifts each `await` of `exprs`, spilling the values computed before
    /// a later one awaits, so that they keep JavaScript's order.
    fn lift_list(&mut self, exprs: Vec<Expr>, pre: &mut Vec<Stmt>) -> Result<Vec<Expr>, Error> {
        let last = exprs.iter().rposition(Self::awaits);
        let mut out = Vec::with_capacity(exprs.len());
        for (index, expr) in exprs.into_iter().enumerate() {
            let expr = self.lift_expr(expr, pre)?;
            if last.is_some_and(|last| index < last) && !matches!(expr, Expr::Literal(_)) {
                out.push(self.spill(expr, pre));
            } else {
                out.push(expr);
            }
        }
        Ok(out)
    }

    fn lift_key(&mut self, key: Key, pre: &mut Vec<Stmt>) -> Result<Key, Error> {
        Ok(match key {
            Key::Computed(expr) => Key::Computed(Box::new(self.lift_expr(*expr, pre)?)),
            other => other,
        })
    }

    /// `expr` with each `await` it evaluates moved to a statement of
    /// `pre`, which runs first, in order.
    fn lift_expr(&mut self, expr: Expr, pre: &mut Vec<Stmt>) -> Result<Expr, Error> {
        if !Self::awaits(&expr) {
            return Ok(expr);
        }
        let unsupported =
            |parser: &Self| Err(parser.unsupported("this place of `await` is not supported yet"));
        Ok(match expr {
            Expr::Await(inner) => {
                let value = self.lift_expr(*inner, pre)?;
                let name = self.temp();
                pre.push(Stmt::Await {
                    temp: Ident::new(Arc::clone(&name), 0),
                    value,
                });
                name_at(&name, 0)
            }
            Expr::Assign { target, op, value } => match op {
                None => Expr::Assign {
                    target,
                    op: None,
                    value: Box::new(self.lift_expr(*value, pre)?),
                },
                // The variable is read before the value awaits.
                Some(op) => {
                    let old = self.spill(
                        Expr::Name(Ident::new(Arc::clone(&target.name), target.offset)),
                        pre,
                    );
                    let value = self.lift_expr(*value, pre)?;
                    Expr::Assign {
                        target,
                        op: None,
                        value: Box::new(binary(BinaryOp::Arith(op), old, value)),
                    }
                }
            },
            Expr::Unary { op, operand } => Expr::Unary {
                op,
                operand: Box::new(self.lift_expr(*operand, pre)?),
            },
            Expr::Binary { op, left, right } => {
                let mut parts = self.lift_list(vec![*left, *right], pre)?;
                let right = parts.pop();
                let left = parts.pop();
                match (left, right) {
                    (Some(left), Some(right)) => binary(op, left, right),
                    _ => {
                        return Err(
                            self.error(ErrorKind::Internal, "a lifted operator lost an operand")
                        );
                    }
                }
            }
            Expr::Logical { op, left, right } if Self::awaits(&right) => {
                // `a && await b` runs `b` only as `a` says: an `if`.
                let left = self.lift_expr(*left, pre)?;
                let name = self.temp();
                pre.push(Stmt::Expr(Expr::Assign {
                    target: Ident::new(Arc::clone(&name), 0),
                    op: None,
                    value: Box::new(left),
                }));
                let mut inner = Vec::new();
                let right = self.lift_expr(*right, &mut inner)?;
                inner.push(Stmt::Expr(Expr::Assign {
                    target: Ident::new(Arc::clone(&name), 0),
                    op: None,
                    value: Box::new(right),
                }));
                let condition = match op {
                    LogicalOp::And => name_at(&name, 0),
                    LogicalOp::Or => Expr::Unary {
                        op: UnaryOp::Not,
                        operand: Box::new(name_at(&name, 0)),
                    },
                    LogicalOp::Nullish => binary(
                        BinaryOp::LooseEq,
                        name_at(&name, 0),
                        Expr::Literal(Value::Null),
                    ),
                };
                pre.push(Stmt::If {
                    condition,
                    then: inner,
                    otherwise: Vec::new(),
                });
                name_at(&name, 0)
            }
            Expr::Logical { op, left, right } => Expr::Logical {
                op,
                left: Box::new(self.lift_expr(*left, pre)?),
                right,
            },
            Expr::Conditional {
                condition,
                then,
                otherwise,
            } => {
                let condition = self.lift_expr(*condition, pre)?;
                if !Self::awaits(&then) && !Self::awaits(&otherwise) {
                    return Ok(Expr::Conditional {
                        condition: Box::new(condition),
                        then,
                        otherwise,
                    });
                }
                let name = self.temp();
                let mut branches = Vec::new();
                for branch in [*then, *otherwise] {
                    let mut inner = Vec::new();
                    let value = self.lift_expr(branch, &mut inner)?;
                    inner.push(Stmt::Expr(Expr::Assign {
                        target: Ident::new(Arc::clone(&name), 0),
                        op: None,
                        value: Box::new(value),
                    }));
                    branches.push(inner);
                }
                let otherwise = branches.pop().unwrap_or_default();
                let then = branches.pop().unwrap_or_default();
                pre.push(Stmt::If {
                    condition,
                    then,
                    otherwise,
                });
                name_at(&name, 0)
            }
            Expr::Member { object, key } => {
                let object = self.lift_expr(*object, pre)?;
                let object = if Self::key_awaits(&key) {
                    self.spill(object, pre)
                } else {
                    object
                };
                Expr::Member {
                    object: Box::new(object),
                    key: self.lift_key(key, pre)?,
                }
            }
            Expr::CallValue {
                callee,
                args,
                text,
                optional: false,
            } => {
                let mut parts = vec![*callee];
                parts.extend(args);
                let mut parts = self.lift_list(parts, pre)?;
                let callee = parts.remove(0);
                Expr::CallValue {
                    callee: Box::new(callee),
                    args: parts,
                    text,
                    optional: false,
                }
            }
            // The method is read before the arguments run: its receiver
            // and itself are spilled, then called with them.
            Expr::CallMethod {
                object,
                key,
                args,
                text,
                optional: false,
            } => {
                let object = self.lift_expr(*object, pre)?;
                let holder = self.spill_name(object, pre);
                let receiver = name_at(&holder, 0);
                let key = self.lift_key(key, pre)?;
                let method = self.spill(
                    Expr::Member {
                        object: Box::new(name_at(&holder, 0)),
                        key,
                    },
                    pre,
                );
                let args = self.lift_list(args, pre)?;
                let mask: Box<[bool]> = args.iter().map(|_| false).collect();
                Expr::Intrinsic {
                    op: Intrinsic::Apply(text),
                    args: vec![
                        method,
                        receiver,
                        Expr::Intrinsic {
                            op: Intrinsic::Spread(mask),
                            args,
                        },
                    ],
                }
            }
            Expr::New { callee, args, text } => {
                let mut parts = vec![*callee];
                parts.extend(args);
                let mut parts = self.lift_list(parts, pre)?;
                let callee = parts.remove(0);
                Expr::New {
                    callee: Box::new(callee),
                    args: parts,
                    text,
                }
            }
            Expr::AssignMember {
                object,
                key,
                op,
                value,
                strict,
            } => {
                let object = self.lift_expr(*object, pre)?;
                let holder = self.spill_name(object, pre);
                let key_name = match self.lift_key(key, pre)? {
                    Key::Computed(expr) => Err(self.spill_name(*expr, pre)),
                    Key::Static(name) => Ok(name),
                };
                let key_of = |key: &Result<Arc<str>, Arc<str>>| match key {
                    Ok(name) => Key::Static(Arc::clone(name)),
                    Err(hidden) => Key::Computed(Box::new(name_at(hidden, 0))),
                };
                let object = name_at(&holder, 0);
                let key = key_of(&key_name);
                let value = match op {
                    None => self.lift_expr(*value, pre)?,
                    // The property is read before the value awaits.
                    Some(op) => {
                        let old = self.spill(
                            Expr::Member {
                                object: Box::new(name_at(&holder, 0)),
                                key: key_of(&key_name),
                            },
                            pre,
                        );
                        let value = self.lift_expr(*value, pre)?;
                        binary(BinaryOp::Arith(op), old, value)
                    }
                };
                Expr::AssignMember {
                    object: Box::new(object),
                    key,
                    op: None,
                    value: Box::new(value),
                    strict,
                }
            }
            Expr::Array(elements) => Expr::Array(self.lift_list(elements, pre)?),
            Expr::Intrinsic { op, args } => Expr::Intrinsic {
                op,
                args: self.lift_list(args, pre)?,
            },
            Expr::Sequence(exprs) => {
                let count = exprs.len();
                let mut out = Vec::new();
                for (index, expr) in exprs.into_iter().enumerate() {
                    let expr = self.lift_expr(expr, pre)?;
                    if index + 1 == count {
                        out.push(expr);
                    } else {
                        pre.push(Stmt::Expr(expr));
                    }
                }
                Expr::Sequence(out)
            }
            Expr::Object(properties) => {
                let last = properties.iter().rposition(|property| {
                    Self::key_awaits(&property.key) || Self::awaits(&property.value)
                });
                let mut out = Vec::new();
                for (index, property) in properties.into_iter().enumerate() {
                    let key = self.lift_key(property.key, pre)?;
                    let value = self.lift_expr(property.value, pre)?;
                    let earlier = last.is_some_and(|last| index < last);
                    let (key, value) = if earlier
                        && property.kind != PropKind::Getter
                        && property.kind != PropKind::Setter
                    {
                        let key = match key {
                            Key::Computed(expr) => Key::Computed(Box::new(self.spill(*expr, pre))),
                            other => other,
                        };
                        (key, self.spill(value, pre))
                    } else {
                        (key, value)
                    };
                    out.push(PropDef {
                        key,
                        kind: property.kind,
                        value,
                    });
                }
                Expr::Object(out)
            }
            _ => return unsupported(self),
        })
    }

    /// Statements whose `await`s all stand alone, as `Stmt::Await`.
    fn lift_stmts(&mut self, stmts: Vec<Stmt>) -> Result<Vec<Stmt>, Error> {
        let mut out = Vec::with_capacity(stmts.len());
        for stmt in stmts {
            self.lift_stmt(stmt, &mut out)?;
        }
        Ok(out)
    }

    fn lift_stmt(&mut self, stmt: Stmt, out: &mut Vec<Stmt>) -> Result<(), Error> {
        let unsupported =
            |parser: &Self| Err(parser.unsupported("this place of `await` is not supported yet"));
        match stmt {
            Stmt::Expr(expr) => {
                let expr = self.lift_expr(expr, out)?;
                out.push(Stmt::Expr(expr));
            }
            Stmt::Declare {
                target,
                constant,
                init,
            } => {
                let init = match init {
                    Some(init) => Some(self.lift_expr(init, out)?),
                    None => None,
                };
                out.push(Stmt::Declare {
                    target,
                    constant,
                    init,
                });
            }
            Stmt::Var(declared) => {
                for (target, init) in declared {
                    let init = match init {
                        Some(init) => Some(self.lift_expr(init, out)?),
                        None => None,
                    };
                    out.push(Stmt::Var(vec![(target, init)]));
                }
            }
            Stmt::Return(value) => {
                let value = match value {
                    Some(value) => Some(self.lift_expr(value, out)?),
                    None => None,
                };
                out.push(Stmt::Return(value));
            }
            Stmt::Throw(value) => {
                let value = self.lift_expr(value, out)?;
                out.push(Stmt::Throw(value));
            }
            Stmt::If {
                condition,
                then,
                otherwise,
            } => {
                let condition = self.lift_expr(condition, out)?;
                out.push(Stmt::If {
                    condition,
                    then: self.lift_stmts(then)?,
                    otherwise: self.lift_stmts(otherwise)?,
                });
            }
            Stmt::While {
                condition,
                body,
                test_first,
                labels,
            } => {
                let mut body = self.lift_stmts(body)?;
                let condition = if Self::awaits(&condition) {
                    if !test_first {
                        return unsupported(self);
                    }
                    // `while (await c)` tests at the top of its body.
                    let mut test = Vec::new();
                    let condition = self.lift_expr(condition, &mut test)?;
                    test.push(Stmt::If {
                        condition: Expr::Unary {
                            op: UnaryOp::Not,
                            operand: Box::new(condition),
                        },
                        then: vec![Stmt::Break(None)],
                        otherwise: Vec::new(),
                    });
                    test.append(&mut body);
                    body = test;
                    Expr::Literal(Value::Boolean(true))
                } else {
                    condition
                };
                out.push(Stmt::While {
                    condition,
                    body,
                    test_first,
                    labels,
                });
            }
            Stmt::For {
                init,
                condition,
                update,
                body,
                per_iteration,
                labels,
            } => {
                if update.as_ref().is_some_and(Self::awaits) {
                    return unsupported(self);
                }
                let mut body = self.lift_stmts(body)?;
                let condition = match condition {
                    Some(condition) if Self::awaits(&condition) => {
                        let mut test = Vec::new();
                        let condition = self.lift_expr(condition, &mut test)?;
                        test.push(Stmt::If {
                            condition: Expr::Unary {
                                op: UnaryOp::Not,
                                operand: Box::new(condition),
                            },
                            then: vec![Stmt::Break(None)],
                            otherwise: Vec::new(),
                        });
                        test.append(&mut body);
                        body = test;
                        None
                    }
                    other => other,
                };
                let lifted_init = self.lift_stmts(init)?;
                let awaits_in_init = lifted_init
                    .iter()
                    .any(|stmt| matches!(stmt, Stmt::Await { .. }));
                let hidden_only = lifted_init.iter().all(|stmt| match stmt {
                    Stmt::Declare { target, .. } => target.name.starts_with('%'),
                    _ => true,
                });
                let mut init = lifted_init;
                if awaits_in_init {
                    // The loop's own variables would lose their copy per
                    // iteration if their initialisers ran outside it.
                    if !hidden_only {
                        return unsupported(self);
                    }
                    out.append(&mut init);
                }
                out.push(Stmt::For {
                    init,
                    condition,
                    update,
                    body,
                    per_iteration,
                    labels,
                });
            }
            Stmt::Switch {
                discriminant,
                cases,
                locals,
            } => {
                let discriminant = self.lift_expr(discriminant, out)?;
                let mut lifted = Vec::with_capacity(cases.len());
                for (test, body) in cases {
                    if test.as_ref().is_some_and(Self::awaits) {
                        return unsupported(self);
                    }
                    lifted.push((test, self.lift_stmts(body)?));
                }
                out.push(Stmt::Switch {
                    discriminant,
                    cases: lifted,
                    locals,
                });
            }
            Stmt::Labeled { label, body } => out.push(Stmt::Labeled {
                label,
                body: self.lift_stmts(body)?,
            }),
            Stmt::Try {
                body,
                param,
                handler,
                finalizer,
            } => {
                let finalizer = match finalizer {
                    Some(finalizer) => {
                        let lifted = self.lift_stmts(finalizer)?;
                        if Self::stmts_await(&lifted) {
                            return Err(self
                                .unsupported("`await` in a `finally` block is not supported yet"));
                        }
                        Some(lifted)
                    }
                    None => None,
                };
                out.push(Stmt::Try {
                    body: self.lift_stmts(body)?,
                    param,
                    handler: match handler {
                        Some(handler) => Some(self.lift_stmts(handler)?),
                        None => None,
                    },
                    finalizer,
                });
            }
            Stmt::Block(body) => out.push(Stmt::Block(self.lift_stmts(body)?)),
            Stmt::Sequence(body) => out.push(Stmt::Sequence(self.lift_stmts(body)?)),
            other => out.push(other),
        }
        Ok(())
    }

    /// Whether lifted statements await anywhere.
    fn stmts_await(stmts: &[Stmt]) -> bool {
        stmts.iter().any(|stmt| match stmt {
            Stmt::Await { .. } => true,
            Stmt::If {
                then, otherwise, ..
            } => Self::stmts_await(then) || Self::stmts_await(otherwise),
            Stmt::While { body, .. }
            | Stmt::Block(body)
            | Stmt::Sequence(body)
            | Stmt::Labeled { body, .. } => Self::stmts_await(body),
            Stmt::For { init, body, .. } => Self::stmts_await(init) || Self::stmts_await(body),
            Stmt::Switch { cases, .. } => cases.iter().any(|(_, body)| Self::stmts_await(body)),
            Stmt::Try {
                body,
                handler,
                finalizer,
                ..
            } => {
                Self::stmts_await(body)
                    || handler.as_deref().is_some_and(Self::stmts_await)
                    || finalizer.as_deref().is_some_and(Self::stmts_await)
            }
            _ => false,
        })
    }

    /// The parameters after `(`, through `)`.
    fn parameters(&mut self) -> Result<Parameters, Error> {
        let mut written = Vec::new();
        while !self.eat_punct(")") {
            let start = self.pos;
            let rest = self.eat_punct("...");
            let pattern = self.binding_pattern()?;
            let default_start = self.pos + 1;
            let default = if rest {
                if self.is_punct("=") {
                    return Err(self.syntax("Rest parameter may not have a default initializer"));
                }
                None
            } else {
                self.pattern_default(&pattern)?
            };
            // A plain name's own token is not part of what it reads.
            let tokens = if matches!(pattern, Pattern::Name(..)) {
                default_start.min(self.pos)..self.pos
            } else {
                start..self.pos
            };
            written.push(Parameter {
                pattern,
                default,
                rest,
                tokens,
            });
            if rest {
                if !self.eat_punct(")") {
                    return Err(self.syntax("Rest parameter must be last formal parameter"));
                }
                break;
            }
            if !self.eat_punct(",") {
                self.expect_punct(")")?;
                break;
            }
        }
        self.lower_parameters(written)
    }

    /// Plain names stay parameters; a default becomes an assignment and a
    /// pattern a hidden parameter destructured first in the body.
    fn lower_parameters(&mut self, written: Vec<Parameter>) -> Result<Parameters, Error> {
        let simple = written.iter().all(|parameter| {
            matches!(parameter.pattern, Pattern::Name(..)) && parameter.default.is_none()
        });
        let mut bound = Vec::new();
        for parameter in &written {
            parameter.pattern.names(&mut bound);
        }
        for (index, name) in bound.iter().enumerate() {
            if bound[..index].contains(name) {
                return Err(if simple {
                    self.unsupported(format!("parameter `{name}` is declared twice"))
                } else {
                    self.syntax("Duplicate parameter name not allowed in this context")
                });
            }
        }
        let rest = written.last().is_some_and(|parameter| parameter.rest);
        let length = written
            .iter()
            .position(|parameter| parameter.default.is_some() || parameter.rest);
        let mut names: Params = Vec::new();
        let mut prologue = Vec::new();
        let mut checks = Vec::new();
        for parameter in written {
            let mut own = Vec::new();
            parameter.pattern.names(&mut own);
            checks.push(ParamCheck {
                tokens: parameter.tokens,
                names: own,
                plain: matches!(parameter.pattern, Pattern::Name(..)),
                has_default: parameter.default.is_some(),
            });
            match (parameter.pattern, parameter.default) {
                (Pattern::Name(name, offset), None) => names.push((name, offset)),
                (Pattern::Name(name, offset), Some(default)) => {
                    prologue.push(Stmt::Expr(Expr::Assign {
                        target: Ident::new(Arc::clone(&name), offset),
                        op: None,
                        value: Box::new(or_default(&name, default, offset)),
                    }));
                    names.push((name, offset));
                }
                (pattern, default) => {
                    let hidden = self.hidden_name("p");
                    names.push((Arc::clone(&hidden), 0));
                    let value = match default {
                        Some(default) => or_default(&hidden, default, 0),
                        None => name_at(&hidden, 0),
                    };
                    let source = Source::unnamed("undefined", None, IterKind::Value);
                    let mut steps = Vec::new();
                    self.destructure(pattern, value, &source, 0, &mut steps)?;
                    prologue.extend(self.bind_statements(steps, Binding::Let));
                }
            }
        }
        Ok(Parameters {
            names,
            rest,
            prologue,
            length: if simple { None } else { length },
            simple,
            checks,
        })
    }

    /// Refuses what the engine's parameters would do differently from
    /// JavaScript's separate parameter scope: a default that reads a later
    /// parameter, its own parameter or a variable of the body, and a body
    /// that declares a parameter again with `var` or `function`.
    fn check_parameters(&self, parameters: &Parameters, body: &[Stmt]) -> Result<(), Error> {
        if parameters.simple {
            return Ok(());
        }
        let refuse = || {
            Err(self.unsupported(
                "a default parameter value that reads a later parameter or the body's variables is not supported yet",
            ))
        };
        let mut declared = Vec::new();
        self.body_names(body, true, &mut declared);
        let bound: Vec<&Arc<str>> = parameters
            .checks
            .iter()
            .flat_map(|check| &check.names)
            .collect();
        if declared
            .iter()
            .any(|(name, lexical)| !lexical && bound.contains(&name))
        {
            return refuse();
        }
        for (index, check) in parameters.checks.iter().enumerate() {
            let mentioned = self.identifiers(check.tokens.clone());
            let mut later: Vec<&Arc<str>> = parameters.checks[index + 1..]
                .iter()
                .filter(|later| later.plain)
                .flat_map(|later| &later.names)
                .collect();
            if check.plain && check.has_default {
                later.extend(&check.names);
            }
            let reads_later = mentioned.iter().any(|name| later.contains(&name));
            let reads_body = mentioned.iter().any(|name| {
                !check.names.contains(name) && declared.iter().any(|(declared, _)| declared == name)
            });
            if reads_later || reads_body {
                return refuse();
            }
        }
        Ok(())
    }

    /// The names a function body declares: `var` and function declarations
    /// anywhere, lexical declarations (marked) at its top.
    fn body_names(&self, stmts: &[Stmt], top: bool, out: &mut Vec<(Arc<str>, bool)>) {
        for stmt in stmts {
            match stmt {
                Stmt::Var(declared) => {
                    out.extend(
                        declared
                            .iter()
                            .map(|(ident, _)| (Arc::clone(&ident.name), false)),
                    );
                }
                Stmt::Declare { target, .. } if top => {
                    out.push((Arc::clone(&target.name), true));
                }
                Stmt::FunctionDecl { func, .. } => {
                    if let Some(Some(function)) = self.functions.get(*func) {
                        out.push((Arc::clone(&function.name), false));
                    }
                }
                Stmt::Sequence(inner) => self.body_names(inner, top, out),
                Stmt::Block(inner)
                | Stmt::Labeled { body: inner, .. }
                | Stmt::While { body: inner, .. } => self.body_names(inner, false, out),
                Stmt::If {
                    then, otherwise, ..
                } => {
                    self.body_names(then, false, out);
                    self.body_names(otherwise, false, out);
                }
                Stmt::For { init, body, .. } => {
                    self.body_names(init, false, out);
                    self.body_names(body, false, out);
                }
                Stmt::Switch { cases, .. } => {
                    for (_, body) in cases {
                        self.body_names(body, false, out);
                    }
                }
                Stmt::Try {
                    body,
                    handler,
                    finalizer,
                    ..
                } => {
                    self.body_names(body, false, out);
                    for part in [handler, finalizer].into_iter().flatten() {
                        self.body_names(part, false, out);
                    }
                }
                _ => {}
            }
        }
    }

    /// The names read in tokens `range`: not those after `.`, nor the keys
    /// of object literals.
    fn identifiers(&self, range: std::ops::Range<usize>) -> Vec<Arc<str>> {
        let punct = |index: usize| match self.tokens.get(index).map(|lexed| &lexed.token) {
            Some(Token::Punct(punct)) => Some(*punct),
            _ => None,
        };
        range
            .filter_map(|index| {
                let Token::Ident(name) = &self.tokens.get(index)?.token else {
                    return None;
                };
                let before = index.checked_sub(1).and_then(punct);
                let member = matches!(before, Some("." | "?."));
                let key = matches!(before, Some("{" | ",")) && punct(index + 1) == Some(":");
                (!member && !key).then(|| Arc::from(&**name))
            })
            .collect()
    }

    /// The index of the bracket that closes the one at `open`.
    fn closing(&self, open: usize) -> Option<usize> {
        let mut depth = 0usize;
        for (index, lexed) in self.tokens.iter().enumerate().skip(open) {
            match lexed.token {
                Token::Punct("[" | "{" | "(") => depth += 1,
                Token::Punct("]" | "}" | ")") => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        return Some(index);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// A hidden variable of the function, for destructuring and spread.
    fn temp(&mut self) -> Arc<str> {
        let name = self.hidden_name("t");
        self.context.temps.push(Arc::clone(&name));
        name
    }

    /// A hidden name that the caller declares itself.
    fn hidden_name(&mut self, prefix: &str) -> Arc<str> {
        self.hidden += 1;
        Arc::from(format!("%{prefix}{}", self.hidden))
    }

    /// A name, or an array or object pattern, where a binding goes.
    fn binding_pattern(&mut self) -> Result<Pattern, Error> {
        if self.is_punct("[") {
            return self.array_pattern();
        }
        if self.is_punct("{") {
            return self.object_pattern();
        }
        let (name, offset) = self.binding_name()?;
        Ok(Pattern::Name(name, offset))
    }

    /// `= value` after an element of a pattern.
    fn pattern_default(&mut self, pattern: &Pattern) -> Result<Option<Expr>, Error> {
        if !self.eat_punct("=") {
            return Ok(None);
        }
        let no_in = std::mem::replace(&mut self.no_in, false);
        let value = self.assignment();
        self.no_in = no_in;
        let value = value?;
        if let Pattern::Name(name, _) = pattern {
            self.name_function(&value, name);
        }
        Ok(Some(value))
    }

    fn array_pattern(&mut self) -> Result<Pattern, Error> {
        self.advance();
        let mut elements = Vec::new();
        let mut rest = None;
        loop {
            if self.eat_punct("]") {
                break;
            }
            if self.eat_punct(",") {
                elements.push(None);
                continue;
            }
            if self.eat_punct("...") {
                rest = Some(Box::new(self.binding_pattern()?));
                if !self.eat_punct("]") {
                    return Err(self.syntax("Rest element must be last element"));
                }
                break;
            }
            let element = self.binding_pattern()?;
            let default = self.pattern_default(&element)?;
            elements.push(Some((element, default)));
            if !self.eat_punct(",") {
                self.expect_punct("]")?;
                break;
            }
        }
        Ok(Pattern::Array { elements, rest })
    }

    fn object_pattern(&mut self) -> Result<Pattern, Error> {
        self.advance();
        let mut properties = Vec::new();
        let mut rest = None;
        while !self.eat_punct("}") {
            if self.eat_punct("...") {
                let (name, offset) = self.binding_name()?;
                rest = Some(Box::new(Pattern::Name(name, offset)));
                if !self.eat_punct("}") {
                    return Err(self.syntax("Rest element must be last element"));
                }
                break;
            }
            let offset = self.offset();
            let (key, kind) = self.property_name()?;
            let pattern = if self.eat_punct(":") {
                self.binding_pattern()?
            } else {
                match (&kind, &key) {
                    (PropertyNameKind::Identifier, Key::Static(name))
                        if !RESERVED.contains(&&**name) =>
                    {
                        Pattern::Name(Arc::clone(name), offset)
                    }
                    _ => {
                        return Err(self.syntax(format!("Unexpected token {}", self.describe())));
                    }
                }
            };
            let default = self.pattern_default(&pattern)?;
            properties.push((key, pattern, default));
            if !self.eat_punct(",") {
                self.expect_punct("}")?;
                break;
            }
        }
        Ok(Pattern::Object { properties, rest })
    }

    /// The steps that destructure `value` into `pattern`, in the order
    /// JavaScript runs them.
    fn destructure(
        &mut self,
        pattern: Pattern,
        value: Expr,
        source: &Source,
        offset: usize,
        steps: &mut Vec<Step>,
    ) -> Result<(), Error> {
        let inner = Source {
            text: None,
            nested: true,
            iterate: IterKind::Value,
            outer: Arc::clone(&source.outer),
            declares: source.declares,
            fresh: false,
        };
        // An array pattern right under a property names the outer value.
        let property = Source {
            text: Some(Arc::clone(&source.outer)),
            nested: true,
            iterate: IterKind::Property,
            outer: Arc::clone(&source.outer),
            declares: source.declares,
            fresh: false,
        };
        match pattern {
            Pattern::Name(..) | Pattern::Target(_) => steps.push(Step::Bind(pattern, value)),
            Pattern::Object { properties, rest } => {
                let holder = self.temp();
                let key = properties.first().and_then(|(key, _, _)| match key {
                    Key::Static(name) => Some(Arc::clone(name)),
                    Key::Computed(_) => None,
                });
                steps.push(Step::Hidden(
                    Arc::clone(&holder),
                    Expr::Intrinsic {
                        op: Intrinsic::RequireObject {
                            key,
                            text: source.text.clone(),
                            nested: source.nested,
                        },
                        args: vec![value],
                    },
                ));
                let mut excluded = Vec::new();
                for (key, pattern, default) in properties {
                    let key = match key {
                        Key::Static(name) => {
                            excluded.push(Expr::Literal(Value::String(Arc::clone(&name))));
                            // An index reads an element of an array.
                            if !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_digit()) {
                                Key::Computed(Box::new(Expr::Literal(Value::String(name))))
                            } else {
                                Key::Static(name)
                            }
                        }
                        Key::Computed(expr) => {
                            let name = self.temp();
                            steps.push(Step::Hidden(Arc::clone(&name), *expr));
                            excluded.push(name_at(&name, offset));
                            Key::Computed(Box::new(name_at(&name, offset)))
                        }
                    };
                    let read = Expr::Member {
                        object: Box::new(name_at(&holder, offset)),
                        key,
                    };
                    let shown = if default.is_none() && matches!(pattern, Pattern::Array { .. }) {
                        &property
                    } else {
                        &inner
                    };
                    let value = self.read_or_default(read, default, offset, steps);
                    self.destructure(pattern, value, shown, offset, steps)?;
                }
                if let Some(rest) = rest {
                    let mut args = vec![name_at(&holder, offset)];
                    args.extend(excluded);
                    let value = Expr::Intrinsic {
                        op: Intrinsic::ObjectRest,
                        args,
                    };
                    self.destructure(*rest, value, &inner, offset, steps)?;
                }
            }
            Pattern::Array { elements, rest } => {
                let holder = self.temp();
                let text = source
                    .text
                    .clone()
                    .unwrap_or_else(|| Arc::from("(intermediate value)"));
                // Names, without defaults or with literal ones, run no code
                // between two steps, and what the last element (or the
                // rest) runs comes after the last step: the values can then
                // be taken first and read by index, except from an iterator
                // the script holds when an assignment may throw halfway (not
                // for a new array). Anything else steps the iterator element
                // by element, as the code in between may watch it.
                let name = |pattern: &Pattern| {
                    matches!(pattern, Pattern::Name(..) | Pattern::Target(Expr::Name(_)))
                };
                let quiet = |element: &Option<(Pattern, Option<Expr>)>| match element {
                    None => true,
                    Some((pattern, default)) => {
                        name(pattern)
                            && default
                                .as_ref()
                                .is_none_or(|default| matches!(default, Expr::Literal(_)))
                    }
                };
                let plain = match rest {
                    None => elements.iter().rev().skip(1).all(quiet),
                    Some(_) => elements.iter().all(quiet),
                };
                let count = match rest {
                    None => u32::try_from(elements.len())
                        .ok()
                        .filter(|&count| count != EVERY),
                    Some(_) => Some(EVERY),
                };
                // A new array nobody else sees, `[a, b] = [b, a]`, is read by
                // index whatever runs between two steps.
                let mode = match (plain, source.declares, count) {
                    (_, _, None) => IterMode::Step,
                    _ if source.fresh => IterMode::Take,
                    (false, _, _) => IterMode::Step,
                    (true, true, _) => IterMode::Take,
                    (true, false, _) => IterMode::Share,
                };
                let count = count.unwrap_or(EVERY);
                let stepped = mode != IterMode::Take;
                steps.push(Step::Hidden(
                    Arc::clone(&holder),
                    Expr::Intrinsic {
                        op: Intrinsic::Iterate {
                            mode,
                            kind: source.iterate,
                            count,
                            text,
                        },
                        args: vec![value],
                    },
                ));
                let count = elements.len();
                for (index, element) in elements.into_iter().enumerate() {
                    let read = if stepped {
                        Expr::Intrinsic {
                            op: Intrinsic::IterAt(index),
                            args: vec![name_at(&holder, offset)],
                        }
                    } else {
                        Expr::Member {
                            object: Box::new(name_at(&holder, offset)),
                            key: Key::Computed(Box::new(Expr::Literal(Value::Number(
                                index as f64,
                            )))),
                        }
                    };
                    let Some((pattern, default)) = element else {
                        // A hole still takes a value from the iterator.
                        if stepped {
                            steps.push(Step::Eval(read));
                        }
                        continue;
                    };
                    let value = self.read_or_default(read, default, offset, steps);
                    self.destructure(pattern, value, &inner, offset, steps)?;
                }
                if let Some(rest) = rest {
                    let value = Expr::Intrinsic {
                        op: Intrinsic::ArrayRest(count),
                        args: vec![name_at(&holder, offset)],
                    };
                    self.destructure(*rest, value, &inner, offset, steps)?;
                }
                // A stepped iterator of a map gives its cursor back once
                // dropped: the hidden variable lets go of it at once.
                if stepped {
                    steps.push(Step::Eval(Expr::Assign {
                        target: Ident::new(holder, 0),
                        op: None,
                        value: Box::new(Expr::Literal(Value::Undefined)),
                    }));
                }
            }
        }
        Ok(())
    }

    /// `read`, or `default` when it reads `undefined`; `read` runs once.
    fn read_or_default(
        &mut self,
        read: Expr,
        default: Option<Expr>,
        offset: usize,
        steps: &mut Vec<Step>,
    ) -> Expr {
        match default {
            None => read,
            Some(default) => {
                let name = self.temp();
                steps.push(Step::Hidden(Arc::clone(&name), read));
                or_default(&name, default, offset)
            }
        }
    }

    /// The steps of a destructuring as statements that bind its names.
    fn bind_statements(&self, steps: Vec<Step>, binding: Binding) -> Vec<Stmt> {
        let strict = self.context.strict;
        steps
            .into_iter()
            .map(|step| match step {
                Step::Hidden(name, value) => Stmt::Var(vec![(Ident::new(name, 0), Some(value))]),
                Step::Bind(Pattern::Name(name, offset), value) => match binding {
                    Binding::Let | Binding::Const => Stmt::Declare {
                        target: Ident::new(name, offset),
                        constant: binding == Binding::Const,
                        init: Some(value),
                    },
                    Binding::Var => Stmt::Var(vec![(Ident::new(name, offset), Some(value))]),
                    Binding::Assign => Stmt::Expr(assign_to(
                        Expr::Name(Ident::new(name, offset)),
                        value,
                        strict,
                    )),
                },
                Step::Bind(Pattern::Target(target), value) => {
                    Stmt::Expr(assign_to(target, value, strict))
                }
                Step::Bind(_, value) | Step::Eval(value) => Stmt::Expr(value),
            })
            .collect()
    }

    /// The steps of a destructuring assignment as expressions.
    fn bind_expressions(&self, steps: Vec<Step>) -> Vec<Expr> {
        let strict = self.context.strict;
        steps
            .into_iter()
            .map(|step| match step {
                Step::Hidden(name, value) => Expr::Assign {
                    target: Ident::new(name, 0),
                    op: None,
                    value: Box::new(value),
                },
                Step::Bind(Pattern::Name(name, offset), value) => {
                    assign_to(Expr::Name(Ident::new(name, offset)), value, strict)
                }
                Step::Bind(Pattern::Target(target), value) => assign_to(target, value, strict),
                Step::Bind(_, value) | Step::Eval(value) => value,
            })
            .collect()
    }

    /// An array or object literal written where an assignment pattern goes,
    /// as `[a, b] = [b, a]`, read as that pattern.
    fn literal_pattern(&self, expr: Expr) -> Result<Pattern, Error> {
        let invalid = || Err(self.syntax("Invalid destructuring assignment target"));
        match expr {
            Expr::Name(ident) => {
                if PROTECTED.contains(&&*ident.name) {
                    return Err(self.unsupported(format!("cannot assign to `{}`", ident.name)));
                }
                Ok(Pattern::Target(Expr::Name(ident)))
            }
            Expr::Member { .. } => Ok(Pattern::Target(expr)),
            Expr::Array(elements) => {
                let mut patterns = Vec::new();
                for element in elements {
                    patterns.push(Some(self.element_pattern(element)?));
                }
                Ok(Pattern::Array {
                    elements: patterns,
                    rest: None,
                })
            }
            Expr::Intrinsic {
                op: Intrinsic::Spread(mask),
                args,
            } => {
                let count = args.len();
                let mut patterns = Vec::new();
                let mut rest = None;
                for (index, (arg, spread)) in args.into_iter().zip(mask.iter()).enumerate() {
                    if *spread {
                        let Expr::Intrinsic { mut args, .. } = arg else {
                            return invalid();
                        };
                        if index + 1 != count {
                            return Err(self.syntax("Rest element must be last element"));
                        }
                        let Some(inner) = args.pop() else {
                            return invalid();
                        };
                        rest = Some(Box::new(self.literal_pattern(inner)?));
                    } else {
                        patterns.push(Some(self.element_pattern(arg)?));
                    }
                }
                Ok(Pattern::Array {
                    elements: patterns,
                    rest,
                })
            }
            Expr::Object(properties) => {
                let count = properties.len();
                let mut patterns = Vec::new();
                let mut rest = None;
                for (index, property) in properties.into_iter().enumerate() {
                    match property.kind {
                        PropKind::Data | PropKind::Proto => {
                            let (pattern, default) = self.element_pattern(property.value)?;
                            patterns.push((property.key, pattern, default));
                        }
                        PropKind::CoverInit => {
                            let Key::Static(name) = &property.key else {
                                return invalid();
                            };
                            let target =
                                Pattern::Target(Expr::Name(Ident::new(Arc::clone(name), 0)));
                            patterns.push((property.key, target, Some(property.value)));
                        }
                        PropKind::Spread => {
                            if index + 1 != count {
                                return Err(self.syntax("Rest element must be last element"));
                            }
                            rest = Some(Box::new(self.literal_pattern(property.value)?));
                        }
                        PropKind::Getter | PropKind::Setter => return invalid(),
                    }
                }
                Ok(Pattern::Object {
                    properties: patterns,
                    rest,
                })
            }
            Expr::Sequence(_) => Err(self.unsupported(
                "a nested destructuring with a default in an assignment is not supported yet",
            )),
            _ => invalid(),
        }
    }

    /// An element of a literal read as a pattern: `target = default` too.
    fn element_pattern(&self, element: Expr) -> Result<(Pattern, Option<Expr>), Error> {
        match element {
            Expr::Assign {
                target,
                op: None,
                value,
            } => Ok((self.literal_pattern(Expr::Name(target))?, Some(*value))),
            Expr::AssignMember {
                object,
                key,
                op: None,
                value,
                ..
            } => Ok((Pattern::Target(Expr::Member { object, key }), Some(*value))),
            other => Ok((self.literal_pattern(other)?, None)),
        }
    }

    /// `[a, b] = value` and `({a, b} = value)`: assigns the pattern's
    /// targets, and gives `value`.
    fn destructuring_assignment(&mut self, literal: Expr) -> Result<Expr, Error> {
        let pattern = self.literal_pattern(literal)?;
        self.advance();
        let value = self.assignment()?;
        let mut source = Source::of(&value);
        source.iterate = IterKind::Value;
        source.declares = false;
        let holder = self.temp();
        let mut steps = Vec::new();
        self.destructure(pattern, name_at(&holder, 0), &source, 0, &mut steps)?;
        let mut exprs = vec![Expr::Assign {
            target: Ident::new(Arc::clone(&holder), 0),
            op: None,
            value: Box::new(value),
        }];
        exprs.extend(self.bind_expressions(steps));
        exprs.push(name_at(&holder, 0));
        Ok(Expr::Sequence(exprs))
    }

    /// Declarations whose names may be patterns: `let {a, b} = o, c = 1`.
    fn pattern_declarations(&mut self, binding: Binding) -> Result<Stmt, Error> {
        let mut out = Vec::new();
        loop {
            let offset = self.offset();
            let pattern = self.binding_pattern()?;
            if let Pattern::Name(name, offset) = pattern {
                let init = if self.eat_punct("=") {
                    let value = self.assignment()?;
                    self.name_function(&value, &name);
                    Some(value)
                } else {
                    if binding == Binding::Const && !self.is_word("of") && !self.is_word("in") {
                        return Err(self.syntax(format!("`const {name}` needs an initializer")));
                    }
                    None
                };
                out.push(match binding {
                    Binding::Var => Stmt::Var(vec![(Ident::new(name, offset), init)]),
                    _ => Stmt::Declare {
                        target: Ident::new(name, offset),
                        constant: binding == Binding::Const,
                        init,
                    },
                });
            } else {
                if !self.eat_punct("=") {
                    return Err(self.syntax("Missing initializer in destructuring declaration"));
                }
                let parenthesized = self.is_punct("(");
                let value = self.assignment()?;
                let mut source = Source::of(&value);
                // V8 prints a call to a name, and a `new` of one; it shows
                // the value a method returned, or a parenthesized call.
                match &value {
                    _ if parenthesized && call_text(&value).is_some() => {
                        source.iterate = IterKind::Unknown;
                    }
                    Expr::CallValue { callee, .. } | Expr::New { callee, .. }
                        if matches!(&**callee, Expr::Name(_)) =>
                    {
                        source.text = Some(Arc::from(callee_text(callee)));
                        source.iterate = IterKind::CallResult;
                    }
                    Expr::CallMethod { .. } | Expr::OptionalChain(_) => {}
                    _ if call_text(&value).is_some() => source.iterate = IterKind::Unknown,
                    _ => {}
                }
                let mut steps = Vec::new();
                self.destructure(pattern, value, &source, offset, &mut steps)?;
                out.extend(self.bind_statements(steps, binding));
            }
            if !self.eat_punct(",") {
                break;
            }
        }
        Ok(Stmt::Sequence(out))
    }

    /// The binding of a `for` head that declares its variable for `of` or
    /// `in`.
    fn for_in_of_declaration(&self) -> Option<Binding> {
        let binding = match self.token() {
            Token::Ident(word) if &**word == "let" => Binding::Let,
            Token::Ident(word) if &**word == "const" => Binding::Const,
            Token::Ident(word) if &**word == "var" => Binding::Var,
            _ => return None,
        };
        let after = match self.tokens.get(self.pos + 1).map(|lexed| &lexed.token) {
            Some(Token::Punct("[" | "{")) => self.closing(self.pos + 1)? + 1,
            Some(Token::Ident(_)) => self.pos + 2,
            _ => return None,
        };
        matches!(
            self.tokens.get(after).map(|lexed| &lexed.token),
            Some(Token::Ident(word)) if matches!(&**word, "of" | "in")
        )
        .then_some(binding)
    }

    /// `for (... of ...)` and `for (... in ...)`, written as a plain `for`
    /// over the values or the keys, the head's binding first in the body.
    fn for_in_of(
        &mut self,
        binding: Binding,
        pattern: Pattern,
        labels: Vec<Arc<str>>,
    ) -> Result<Stmt, Error> {
        let of = self.is_word("of");
        if !of && !self.is_word("in") {
            return Err(self.syntax(format!("Unexpected token {}", self.describe())));
        }
        self.advance();
        let mut names = Vec::new();
        pattern.names(&mut names);
        let start = self.pos;
        let no_in = std::mem::replace(&mut self.no_in, false);
        let source = if of {
            self.assignment()
        } else {
            self.expression()
        };
        self.no_in = no_in;
        let source = source?;
        if matches!(binding, Binding::Let | Binding::Const)
            && self
                .identifiers(start..self.pos)
                .iter()
                .any(|name| names.contains(name))
        {
            return Err(self.unsupported(
                "a `for` head whose value reads the loop's own variable is not supported yet",
            ));
        }
        self.expect_punct(")")?;
        let body = self.loop_body()?;
        if of {
            return self.for_of(binding, pattern, source, body, labels);
        }
        let list = self.hidden_name("list");
        let index = self.hidden_name("i");
        let declare = |name: &Arc<str>, init: Expr| Stmt::Declare {
            target: Ident::new(Arc::clone(name), 0),
            constant: false,
            init: Some(init),
        };
        let mut init = Vec::new();
        let mut holder = None;
        if of {
            let (text, kind) = iterated_text(&source);
            init.push(declare(
                &list,
                Expr::Intrinsic {
                    op: Intrinsic::Iterate {
                        mode: IterMode::Take,
                        kind,
                        count: EVERY,
                        text,
                    },
                    args: vec![source],
                },
            ));
        } else {
            let object = self.hidden_name("o");
            init.push(declare(&object, source));
            init.push(declare(
                &list,
                Expr::Intrinsic {
                    op: Intrinsic::ForInKeys,
                    args: vec![name_at(&object, 0)],
                },
            ));
            holder = Some(object);
        }
        init.push(declare(&index, Expr::Literal(Value::Number(0.0))));
        let element = || Expr::Member {
            object: Box::new(name_at(&list, 0)),
            key: Key::Computed(Box::new(name_at(&index, 0))),
        };
        let mut prologue = Vec::new();
        if let Some(object) = &holder {
            // A key deleted before its turn is skipped.
            prologue.push(Stmt::If {
                condition: Expr::Unary {
                    op: UnaryOp::Not,
                    operand: Box::new(Expr::Intrinsic {
                        op: Intrinsic::ForInHas,
                        args: vec![name_at(object, 0), element()],
                    }),
                },
                then: vec![Stmt::Continue(None)],
                otherwise: Vec::new(),
            });
        }
        // V8 names the value `.for` in its errors.
        let mut source = Source::unnamed(".for", Some(".for"), IterKind::Text);
        source.declares = binding != Binding::Assign;
        let mut steps = Vec::new();
        self.destructure(pattern, element(), &source, 0, &mut steps)?;
        prologue.extend(self.bind_statements(steps, binding));
        prologue.push(Stmt::Block(body));
        Ok(Stmt::For {
            init,
            condition: Some(binary(
                BinaryOp::Compare(CompareOp::Lt),
                name_at(&index, 0),
                Expr::Member {
                    object: Box::new(name_at(&list, 0)),
                    key: Key::Static(Arc::from("length")),
                },
            )),
            update: Some(Expr::Update {
                target: Ident::new(index, 0),
                increment: true,
                prefix: false,
            }),
            body: prologue,
            per_iteration: Vec::new(),
            labels,
        })
    }

    /// A regular expression literal, whose errors are early errors: its
    /// flags, then its pattern, compiled once here for them.
    fn regexp_literal(&mut self, pattern: &str, flags: &str) -> Result<Expr, Error> {
        let Some(flags) = crate::regexp::Flags::parse(flags) else {
            return Err(self.syntax("Invalid regular expression flags"));
        };
        if let Err(error) = crate::regexp::Regex::new(pattern, flags) {
            return Err(match error.message().strip_prefix("SyntaxError: ") {
                Some(message) if error.kind() == ErrorKind::Uncaught => self.syntax(message),
                _ => error,
            });
        }
        self.advance();
        Ok(Expr::Intrinsic {
            op: Intrinsic::RegExp {
                pattern: Arc::from(pattern),
                flags,
            },
            args: Vec::new(),
        })
    }

    /// `for (... of source) body`: a loop on a hidden iterator, which a
    /// hidden `finally` drops however the loop ends: built-in iterators
    /// have no `return` to call, and a dropped iterator of a map gives its
    /// cursor back. An iterator object the loop walks keeps its place.
    fn for_of(
        &mut self,
        binding: Binding,
        pattern: Pattern,
        source: Expr,
        body: Vec<Stmt>,
        labels: Vec<Arc<str>>,
    ) -> Result<Stmt, Error> {
        let iterator = self.temp();
        let (text, kind) = iterated_text(&source);
        let start = Stmt::Var(vec![(
            Ident::new(Arc::clone(&iterator), 0),
            Some(Expr::Intrinsic {
                op: Intrinsic::Iterator { kind, text },
                args: vec![source],
            }),
        )]);
        let call = |op: Intrinsic| Expr::Intrinsic {
            op,
            args: vec![name_at(&iterator, 0)],
        };
        // V8 names the value `.for` in its errors.
        let mut source = Source::unnamed(".for", Some(".for"), IterKind::Text);
        source.declares = binding != Binding::Assign;
        let mut steps = Vec::new();
        self.destructure(pattern, call(Intrinsic::IterValue), &source, 0, &mut steps)?;
        let mut prologue = self.bind_statements(steps, binding);
        prologue.push(Stmt::Block(body));
        let loop_ = Stmt::For {
            init: Vec::new(),
            condition: Some(call(Intrinsic::IterNext)),
            update: None,
            body: prologue,
            per_iteration: Vec::new(),
            labels,
        };
        Ok(Stmt::Sequence(vec![
            start,
            Stmt::Try {
                body: vec![loop_],
                param: None,
                handler: None,
                finalizer: Some(vec![Stmt::Expr(Expr::Assign {
                    target: Ident::new(Arc::clone(&iterator), 0),
                    op: None,
                    value: Box::new(Expr::Literal(Value::Undefined)),
                })]),
            },
        ]))
    }

    /// A call or `new` whose arguments spread an iterable becomes an
    /// intrinsic that takes them as one array.
    fn spread_call(&mut self, call: Expr) -> Result<Expr, Error> {
        match call {
            Expr::CallValue {
                callee,
                args,
                text,
                optional,
            } if has_spread(&args) => {
                if optional {
                    return Err(self.unsupported(
                        "spread arguments in an optional call are not supported yet",
                    ));
                }
                Ok(Expr::Intrinsic {
                    op: Intrinsic::Apply(text),
                    args: vec![
                        *callee,
                        Expr::Literal(Value::Undefined),
                        spread_list(args, IterKind::Call),
                    ],
                })
            }
            Expr::CallMethod {
                object,
                key,
                args,
                text,
                optional,
            } if has_spread(&args) => {
                if optional {
                    return Err(self.unsupported(
                        "spread arguments in an optional call are not supported yet",
                    ));
                }
                let holder = self.temp();
                Ok(Expr::Sequence(vec![
                    Expr::Assign {
                        target: Ident::new(Arc::clone(&holder), 0),
                        op: None,
                        value: object,
                    },
                    Expr::Intrinsic {
                        op: Intrinsic::Apply(text),
                        args: vec![
                            Expr::Member {
                                object: Box::new(name_at(&holder, 0)),
                                key,
                            },
                            name_at(&holder, 0),
                            spread_list(args, IterKind::Call),
                        ],
                    },
                ]))
            }
            Expr::New { callee, args, text } if has_spread(&args) => Ok(Expr::Intrinsic {
                op: Intrinsic::Construct(text),
                args: vec![*callee, spread_list(args, IterKind::Call)],
            }),
            other => Ok(other),
        }
    }

    /// `(a, b) => body` or `a => body`, from its first token.
    fn arrow_function(&mut self) -> Result<Expr, Error> {
        let is_async = std::mem::take(&mut self.pending_async);
        let start = self.async_start.take().unwrap_or_else(|| self.offset());
        // The parameters' hidden variables belong to the arrow function.
        let outer_temps = std::mem::take(&mut self.context.temps);
        let parameters = if self.eat_punct("(") {
            self.parameters()
        } else {
            self.binding_name().map(|param| Parameters {
                names: vec![param],
                rest: false,
                prologue: Vec::new(),
                length: None,
                simple: true,
                checks: Vec::new(),
            })
        };
        let mut temps = std::mem::replace(&mut self.context.temps, outer_temps);
        let mut parameters = parameters?;
        if self.newline_before() {
            return Err(self.syntax("a line break cannot come before `=>`"));
        }
        self.expect_punct("=>")?;
        let id = self.functions.len();
        self.functions.push(None);
        let strict = self.context.strict;
        let mut context = Context::new(true, strict);
        context.in_async = is_async;
        let outer = std::mem::replace(&mut self.context, context);
        let result = self.arrow_body().and_then(|(body, strict)| {
            let body = if is_async {
                self.lift_stmts(body)?
            } else {
                body
            };
            Ok((body, strict))
        });
        temps.append(&mut self.context.temps);
        // An arrow function's `arguments` is its enclosing function's.
        let uses_arguments = self.context.uses_arguments;
        self.context = outer;
        self.context.uses_arguments |= uses_arguments;
        let (body, strict) = result?;
        let body = self.function_body_with(&mut parameters, body, temps)?;
        let source = Arc::from(&self.source[start..self.previous_end()]);
        let mut function = new_function(
            Arc::from(""),
            FunctionKind::Arrow,
            parameters.names,
            body,
            strict,
            source,
        );
        function.rest = parameters.rest;
        function.length = parameters.length;
        function.is_async = is_async;
        self.functions[id] = Some(function);
        Ok(Expr::Function(id))
    }

    fn arrow_body(&mut self) -> Result<(Vec<Stmt>, bool), Error> {
        if self.eat_punct("{") {
            self.context.strict = self.directives();
            let body = self.statements_until_brace()?;
            return Ok((body, self.context.strict));
        }
        let value = self.assignment()?;
        Ok((vec![Stmt::Return(Some(value))], self.context.strict))
    }

    /// Whether an arrow function starts at the current position.
    fn arrow_starts(&self) -> bool {
        match self.token() {
            Token::Punct("(") => self.arrow_ahead(),
            Token::Ident(name) => {
                !RESERVED.contains(&&**name) && self.punct_at(self.pos + 1) == Some("=>")
            }
            _ => false,
        }
    }

    /// Whether the `(` at the current position starts the parameters of an
    /// arrow function.
    fn arrow_ahead(&self) -> bool {
        self.matching
            .get(self.pos)
            .copied()
            .flatten()
            .is_some_and(|close| self.punct_at(close + 1) == Some("=>"))
    }

    // Statements.

    fn statement(&mut self) -> Result<Stmt, Error> {
        self.enter()?;
        let statement = self.statement_inner();
        self.leave();
        statement
    }

    fn statement_inner(&mut self) -> Result<Stmt, Error> {
        if self.eat_punct("{") {
            self.context.nested += 1;
            let body = self.statements_until_brace();
            self.context.nested -= 1;
            return Ok(Stmt::Block(body?));
        }
        if self.eat_punct(";") {
            return Ok(Stmt::Block(Vec::new()));
        }
        let keyword = match self.token() {
            Token::Ident(name) => Some(name.clone()),
            _ => None,
        };
        match keyword.as_deref() {
            Some("let" | "const") => {
                let declaration = self.declaration()?;
                self.semicolon()?;
                Ok(declaration)
            }
            Some("var") => {
                let declaration = self.declaration()?;
                self.semicolon()?;
                Ok(declaration)
            }
            Some("if") => self.if_statement(),
            Some("while") => self.while_statement(Vec::new()),
            Some("do") => self.do_statement(Vec::new()),
            Some("for") => self.for_statement(Vec::new()),
            Some("switch") => self.switch_statement(),
            _ if matches!(self.token(), Token::Ident(name) if !RESERVED.contains(&&**name))
                && self.punct_at(self.pos + 1) == Some(":") =>
            {
                self.labeled_statement()
            }
            Some("return") => self.return_statement(),
            Some("break") => self.jump_statement(true),
            Some("continue") => self.jump_statement(false),
            Some("function") => self.function_declaration(),
            Some("async") if matches!(self.tokens.get(self.pos + 1), Some(Lexed { token: Token::Ident(word), newline_before: false, .. }) if &**word == "function") =>
            {
                let start = self.offset();
                self.advance();
                self.pending_async = true;
                self.function_declaration_at(start)
            }
            Some("throw") => self.throw_statement(),
            Some("try") => self.try_statement(),
            Some("class") => self.class_declaration(),
            Some(word @ ("import" | "export" | "with" | "debugger")) => {
                Err(self.unsupported(format!("`{word}` statements are not supported yet")))
            }
            _ => self.expression_statement(),
        }
    }

    fn statements_until_brace(&mut self) -> Result<Vec<Stmt>, Error> {
        let mut body = Vec::new();
        while !self.eat_punct("}") {
            if self.at_eof() {
                return Err(self.syntax("expected `}` before the end of the input"));
            }
            body.push(self.statement()?);
        }
        Ok(body)
    }

    /// The body of a branch or a loop. A block keeps its own scope: the
    /// resolver treats the list as one.
    fn substatement(&mut self) -> Result<Vec<Stmt>, Error> {
        if self.is_word("let") || self.is_word("const") {
            return Err(self.syntax(
                "a declaration cannot be the whole body of a branch or a loop; wrap it in `{}`",
            ));
        }
        self.context.nested += 1;
        let statement = self.statement();
        self.context.nested -= 1;
        Ok(match statement? {
            Stmt::Block(body) => body,
            stmt => vec![stmt],
        })
    }

    /// `function f() {}` as a statement: only directly in a function body or
    /// in the script, where it is hoisted.
    fn function_declaration(&mut self) -> Result<Stmt, Error> {
        let start = self.offset();
        self.function_declaration_at(start)
    }

    /// A function declaration whose text starts at `start`, before an
    /// `async` already read.
    fn function_declaration_at(&mut self, start: usize) -> Result<Stmt, Error> {
        if self.context.nested > 0 {
            self.pending_async = false;
            return Err(self.unsupported(
                "functions can only be declared directly in a function body or the script",
            ));
        }
        self.advance();
        if self.is_punct("*") {
            return Err(self.unsupported("generator functions are not supported"));
        }
        let (name, offset) = self.binding_name()?;
        let func = self.function_rest(name, FunctionKind::Declaration, start)?;
        Ok(Stmt::FunctionDecl { func, offset })
    }

    fn declaration(&mut self) -> Result<Stmt, Error> {
        let constant = self.is_word("const");
        let var = self.is_word("var");
        self.advance();
        if self.is_punct("[") || self.is_punct("{") {
            let binding = if var {
                Binding::Var
            } else if constant {
                Binding::Const
            } else {
                Binding::Let
            };
            return self.pattern_declarations(binding);
        }
        if var {
            let mut declared = Vec::new();
            loop {
                if self.is_punct("[") || self.is_punct("{") {
                    return self.pattern_declarations(Binding::Var).map(|rest| {
                        Stmt::Sequence(vec![Stmt::Var(std::mem::take(&mut declared)), rest])
                    });
                }
                let (name, offset) = self.binding_name()?;
                let init = if self.eat_punct("=") {
                    let value = self.assignment()?;
                    self.name_function(&value, &name);
                    Some(value)
                } else {
                    None
                };
                declared.push((Ident::new(name, offset), init));
                if !self.eat_punct(",") {
                    break;
                }
            }
            return Ok(Stmt::Var(declared));
        }
        let mut declared = Vec::new();
        loop {
            if self.is_punct("[") || self.is_punct("{") {
                let binding = if constant {
                    Binding::Const
                } else {
                    Binding::Let
                };
                let rest = self.pattern_declarations(binding)?;
                declared.push(rest);
                return Ok(Stmt::Sequence(declared));
            }
            let (name, offset) = self.binding_name()?;
            let init = if self.eat_punct("=") {
                let value = self.assignment()?;
                self.name_function(&value, &name);
                Some(value)
            } else {
                // `for (const x of ...)` is reported by the loop as
                // unsupported rather than as a syntax error.
                if constant && !self.is_word("of") && !self.is_word("in") {
                    return Err(self.syntax(format!("`const {name}` needs an initializer")));
                }
                None
            };
            declared.push(Stmt::Declare {
                target: Ident::new(name, offset),
                constant,
                init,
            });
            if !self.eat_punct(",") {
                break;
            }
        }
        if declared.len() == 1
            && let Some(single) = declared.pop()
        {
            return Ok(single);
        }
        Ok(Stmt::Sequence(declared))
    }

    fn if_statement(&mut self) -> Result<Stmt, Error> {
        self.advance();
        self.expect_punct("(")?;
        let condition = self.expression()?;
        self.expect_punct(")")?;
        let then = self.substatement()?;
        let otherwise = if self.is_word("else") {
            self.advance();
            self.substatement()?
        } else {
            Vec::new()
        };
        Ok(Stmt::If {
            condition,
            then,
            otherwise,
        })
    }

    fn while_statement(&mut self, labels: Vec<Arc<str>>) -> Result<Stmt, Error> {
        self.advance();
        self.expect_punct("(")?;
        let condition = self.expression()?;
        self.expect_punct(")")?;
        let body = self.loop_body()?;
        Ok(Stmt::While {
            condition,
            body,
            test_first: true,
            labels,
        })
    }

    fn do_statement(&mut self, labels: Vec<Arc<str>>) -> Result<Stmt, Error> {
        self.advance();
        let body = self.loop_body()?;
        if !self.is_word("while") {
            return Err(self.syntax(format!("expected `while`, found {}", self.describe())));
        }
        self.advance();
        self.expect_punct("(")?;
        let condition = self.expression()?;
        self.expect_punct(")")?;
        // A semicolon is inserted after `do ... while (...)` even on the
        // same line.
        self.eat_punct(";");
        Ok(Stmt::While {
            condition,
            body,
            test_first: false,
            labels,
        })
    }

    fn loop_body(&mut self) -> Result<Vec<Stmt>, Error> {
        self.context.loops += 1;
        let body = self.substatement();
        self.context.loops -= 1;
        body
    }

    /// `label: statement`; labels before a loop become the loop's own.
    fn labeled_statement(&mut self) -> Result<Stmt, Error> {
        let mut labels: Vec<Arc<str>> = Vec::new();
        while let Token::Ident(name) = self.token()
            && !RESERVED.contains(&&**name)
            && self.punct_at(self.pos + 1) == Some(":")
        {
            let name: Arc<str> = Arc::from(&**name);
            if labels.contains(&name) || self.context.labels.iter().any(|(other, _)| *other == name)
            {
                return Err(self.syntax(format!("Label '{name}' has already been declared")));
            }
            labels.push(name);
            self.advance();
            self.advance();
        }
        let is_loop = self.is_word("while") || self.is_word("do") || self.is_word("for");
        let depth = self.context.labels.len();
        self.context
            .labels
            .extend(labels.iter().map(|label| (Arc::clone(label), is_loop)));
        let result = if self.is_word("while") {
            self.while_statement(labels.clone())
        } else if self.is_word("do") {
            self.do_statement(labels.clone())
        } else if self.is_word("for") {
            self.for_statement(labels.clone())
        } else if self.is_word("function") {
            Err(self.unsupported("labelled function declarations are not supported"))
        } else {
            self.context.nested += 1;
            let body = self.substatement();
            self.context.nested -= 1;
            body.map(|body| {
                labels
                    .iter()
                    .rev()
                    .fold(body, |body, label| {
                        vec![Stmt::Labeled {
                            label: Arc::clone(label),
                            body,
                        }]
                    })
                    .pop()
                    .unwrap_or(Stmt::Block(Vec::new()))
            })
        };
        self.context.labels.truncate(depth);
        result
    }

    fn switch_statement(&mut self) -> Result<Stmt, Error> {
        self.advance();
        self.expect_punct("(")?;
        let discriminant = self.expression()?;
        self.expect_punct(")")?;
        self.expect_punct("{")?;
        self.context.switches += 1;
        self.context.nested += 1;
        let cases = self.switch_cases();
        self.context.nested -= 1;
        self.context.switches -= 1;
        Ok(Stmt::Switch {
            discriminant,
            cases: cases?,
            locals: Vec::new(),
        })
    }

    fn switch_cases(&mut self) -> Result<Cases, Error> {
        let mut cases = Vec::new();
        let mut seen_default = false;
        while !self.eat_punct("}") {
            let test = if self.is_word("case") {
                self.advance();
                let test = self.expression()?;
                Some(test)
            } else if self.is_word("default") {
                if seen_default {
                    return Err(self.syntax("More than one default clause in switch statement"));
                }
                seen_default = true;
                self.advance();
                None
            } else {
                return Err(self.syntax(format!(
                    "expected `case` or `default`, found {}",
                    self.describe()
                )));
            };
            self.expect_punct(":")?;
            let mut body = Vec::new();
            while !self.is_word("case") && !self.is_word("default") && !self.is_punct("}") {
                if self.at_eof() {
                    return Err(self.syntax("expected `}` before the end of the input"));
                }
                body.push(self.statement()?);
            }
            cases.push((test, body));
        }
        Ok(cases)
    }

    fn for_statement(&mut self, labels: Vec<Arc<str>>) -> Result<Stmt, Error> {
        self.advance();
        if self.is_word("await") {
            return Err(self.unsupported("`for await` loops are not supported"));
        }
        self.expect_punct("(")?;
        self.for_rest(labels)
    }

    fn for_rest(&mut self, labels: Vec<Arc<str>>) -> Result<Stmt, Error> {
        if let Some(binding) = self.for_in_of_declaration() {
            self.advance();
            let pattern = self.binding_pattern()?;
            return self.for_in_of(binding, pattern, labels);
        }
        let init = if self.eat_punct(";") {
            Vec::new()
        } else {
            self.no_in = true;
            let init = if self.is_word("let") || self.is_word("const") || self.is_word("var") {
                self.declaration().map(flatten)
            } else {
                self.expression()
                    .map(|expression| vec![Stmt::Expr(expression)])
            };
            self.no_in = false;
            let mut init = init?;
            if self.is_word("of") || self.is_word("in") {
                let (Some(Stmt::Expr(target)), None) = (init.pop(), init.pop()) else {
                    return Err(self.syntax("Invalid left-hand side in for-loop"));
                };
                let pattern = self.literal_pattern(target)?;
                return self.for_in_of(Binding::Assign, pattern, labels);
            }
            self.expect_punct(";")?;
            init
        };
        let condition = if self.is_punct(";") {
            None
        } else {
            Some(self.expression()?)
        };
        self.expect_punct(";")?;
        let update = if self.is_punct(")") {
            None
        } else {
            Some(self.expression()?)
        };
        self.expect_punct(")")?;
        let body = self.loop_body()?;
        Ok(Stmt::For {
            init,
            condition,
            update,
            body,
            per_iteration: Vec::new(),
            labels,
        })
    }

    fn return_statement(&mut self) -> Result<Stmt, Error> {
        if !self.context.in_function {
            return Err(self.syntax("`return` is only allowed inside a function"));
        }
        self.advance();
        let value =
            if self.is_punct(";") || self.is_punct("}") || self.at_eof() || self.newline_before() {
                None
            } else {
                Some(self.expression()?)
            };
        self.semicolon()?;
        Ok(Stmt::Return(value))
    }

    /// `class Name ... {}` as a statement: a `let` of the class.
    fn class_declaration(&mut self) -> Result<Stmt, Error> {
        let start = self.offset();
        self.advance();
        let (name, offset) = self.binding_name()?;
        let class = self.class_rest(Some(Ident::new(Arc::clone(&name), offset)), start)?;
        Ok(Stmt::Declare {
            target: Ident::new(name, offset),
            constant: false,
            init: Some(class),
        })
    }

    /// The rest of a class after its name: its code is strict.
    fn class_rest(&mut self, name: Option<Ident>, start: usize) -> Result<Expr, Error> {
        let strict = std::mem::replace(&mut self.context.strict, true);
        let result = self.class_parts(name, start);
        self.context.strict = strict;
        result
    }

    fn class_parts(&mut self, name: Option<Ident>, start: usize) -> Result<Expr, Error> {
        let extends = if self.is_word("extends") {
            self.advance();
            Some(self.postfix()?)
        } else {
            None
        };
        self.expect_punct("{")?;
        let class_name: Arc<str> = name
            .as_ref()
            .map_or_else(|| Arc::from(""), |name| Arc::clone(&name.name));
        let mut constructor = None;
        let mut members = Vec::new();
        let mut fields = Vec::new();
        let mut static_fields = Vec::new();
        let mut field_temps = Vec::new();
        let mut static_temps = Vec::new();
        while !self.eat_punct("}") {
            if self.eat_punct(";") {
                continue;
            }
            let offset = self.offset();
            let ends_name = |parser: &Self, at: usize| {
                matches!(parser.punct_at(at), Some("(" | "=" | ";" | "}"))
            };
            let mut is_static = false;
            if self.is_word("static") && !ends_name(self, self.pos + 1) {
                if self.punct_at(self.pos + 1) == Some("{") {
                    return Err(self.unsupported("static blocks are not supported yet"));
                }
                self.advance();
                is_static = true;
            }
            if self.is_punct("*") {
                return Err(self.unsupported("generator methods are not supported"));
            }
            if self.is_punct("#") || self.punct_at(self.pos + 1) == Some("#") {
                return Err(self.unsupported("private class members are not supported yet"));
            }
            let accessor = match self.token() {
                Token::Ident(word)
                    if matches!(&**word, "get" | "set") && !ends_name(self, self.pos + 1) =>
                {
                    Some(if &**word == "get" {
                        PropKind::Getter
                    } else {
                        PropKind::Setter
                    })
                }
                Token::Ident(word) if &**word == "async" && !ends_name(self, self.pos + 1) => {
                    if self.punct_at(self.pos + 1) == Some("*") {
                        return Err(self.unsupported("async generator methods are not supported"));
                    }
                    self.advance();
                    self.pending_async = true;
                    None
                }
                _ => None,
            };
            if accessor.is_some() {
                self.advance();
            }
            let (key, _) = self.property_name()?;
            let Key::Static(key) = key else {
                return Err(self.error_at(
                    ErrorKind::Unsupported,
                    "computed names of class members are not supported yet",
                    offset,
                ));
            };
            if is_static && &*key == "prototype" {
                return Err(self.error_at(
                    ErrorKind::Syntax,
                    "Classes may not have a static property named 'prototype'",
                    offset,
                ));
            }
            if !self.is_punct("(") {
                if accessor.is_some() {
                    return Err(self.syntax(format!("expected `(`, found {}", self.describe())));
                }
                if &*key == "constructor" {
                    return Err(self.error_at(
                        ErrorKind::Syntax,
                        "Classes may not have a field named 'constructor'",
                        offset,
                    ));
                }
                let value = if self.eat_punct("=") {
                    let outer_temps = std::mem::take(&mut self.context.temps);
                    let no_in = std::mem::replace(&mut self.no_in, false);
                    let value = self.assignment();
                    self.no_in = no_in;
                    let temps = std::mem::replace(&mut self.context.temps, outer_temps);
                    if is_static {
                        static_temps.extend(temps);
                    } else {
                        field_temps.extend(temps);
                    }
                    let value = value?;
                    self.name_function(&value, &key);
                    Some(value)
                } else {
                    None
                };
                if !self.eat_punct(";") && !self.is_punct("}") && !self.newline_before() {
                    return Err(self.syntax(format!("Unexpected token {}", self.describe())));
                }
                if is_static {
                    static_fields.push((key, value, offset));
                } else {
                    fields.push((key, value, offset));
                }
                continue;
            }
            if !is_static && &*key == "constructor" {
                if accessor.is_some() {
                    return Err(self.error_at(
                        ErrorKind::Syntax,
                        "Class constructor may not be an accessor",
                        offset,
                    ));
                }
                if constructor.is_some() {
                    return Err(self.error_at(
                        ErrorKind::Syntax,
                        "A class may only have one constructor",
                        offset,
                    ));
                }
                let kind = if extends.is_some() {
                    FunctionKind::DerivedConstructor
                } else {
                    FunctionKind::BaseConstructor
                };
                constructor = Some(self.function_rest(Arc::clone(&class_name), kind, offset)?);
                continue;
            }
            let kind = accessor.unwrap_or(PropKind::Data);
            let name: Arc<str> = match kind {
                PropKind::Getter => Arc::from(format!("get {key}")),
                PropKind::Setter => Arc::from(format!("set {key}")),
                _ => Arc::clone(&key),
            };
            let func = self.function_rest(name, FunctionKind::Method, offset)?;
            let params = self.functions[func]
                .as_ref()
                .map_or(0, |function| function.params);
            if kind == PropKind::Getter && params != 0 {
                return Err(self.error_at(
                    ErrorKind::Syntax,
                    "Getter must not have any formal parameters.",
                    offset,
                ));
            }
            if kind == PropKind::Setter && params != 1 {
                return Err(self.error_at(
                    ErrorKind::Syntax,
                    "Setter must have exactly one formal parameter.",
                    offset,
                ));
            }
            if let Some(Some(function)) = self.functions.get_mut(func) {
                function.home = Some(if is_static {
                    Home::Static
                } else {
                    Home::Instance
                });
            }
            members.push(ClassMember {
                key,
                is_static,
                kind,
                func,
            });
        }
        let source: Arc<str> = Arc::from(&self.source[start..self.previous_end()]);
        let derived = extends.is_some();
        let constructor = match constructor {
            Some(func) => func,
            None => {
                // `constructor(...args) { super(...args); }` when derived.
                let (params, body, rest) = if derived {
                    let call = Expr::SuperCall {
                        args: Vec::new(),
                        spread: Some(Box::new(Expr::Name(Ident::new(Arc::from("%args"), start)))),
                        this: Box::new(this_at(start)),
                        new_target: Ident::new(Arc::from(NEW_TARGET), start),
                        fields: Box::new(Expr::Name(Ident::new(Arc::from(FIELDS_BINDING), start))),
                    };
                    (
                        vec![(Arc::from("%args"), start)],
                        vec![Stmt::Expr(call)],
                        true,
                    )
                } else {
                    (Vec::new(), Vec::new(), false)
                };
                let kind = if derived {
                    FunctionKind::DerivedConstructor
                } else {
                    FunctionKind::BaseConstructor
                };
                let mut function = new_function(
                    Arc::clone(&class_name),
                    kind,
                    params,
                    body,
                    true,
                    Arc::clone(&source),
                );
                function.rest = rest;
                self.functions.push(Some(function));
                self.functions.len() - 1
            }
        };
        if let Some(Some(function)) = self.functions.get_mut(constructor) {
            // The constructor is the class: its text is the class's.
            function.source = Arc::clone(&source);
            function.home = Some(Home::Instance);
            if !derived {
                // A base class defines its fields before its constructor runs.
                function.body.insert(
                    0,
                    Stmt::Expr(Expr::InitFields {
                        fields: Box::new(Expr::Name(Ident::new(Arc::from(FIELDS_BINDING), start))),
                        this: Box::new(this_at(start)),
                    }),
                );
            }
        }
        let mut field_function =
            |fields: Vec<(Arc<str>, Option<Expr>, usize)>, temps: Vec<Arc<str>>, home: Home| {
                if fields.is_empty() {
                    return None;
                }
                let mut body = field_body(fields);
                declare_temps(temps, &mut body);
                let mut function = new_function(
                    Arc::from(""),
                    FunctionKind::Method,
                    Vec::new(),
                    body,
                    true,
                    Arc::from(""),
                );
                function.home = Some(home);
                self.functions.push(Some(function));
                Some(self.functions.len() - 1)
            };
        let fields = field_function(fields, field_temps, Home::Instance);
        let static_fields = field_function(static_fields, static_temps, Home::Static);
        Ok(Expr::Class(Box::new(Class {
            name,
            extends,
            constructor,
            members,
            fields,
            static_fields,
            class_binding: Ident::new(Arc::from(CLASS_BINDING), start),
            fields_binding: Ident::new(Arc::from(FIELDS_BINDING), start),
            locals: Vec::new(),
        })))
    }

    fn throw_statement(&mut self) -> Result<Stmt, Error> {
        self.advance();
        if self.newline_before() {
            return Err(self.syntax("Illegal newline after throw"));
        }
        let value = self.expression()?;
        self.semicolon()?;
        Ok(Stmt::Throw(value))
    }

    fn try_statement(&mut self) -> Result<Stmt, Error> {
        self.advance();
        let body = self.block_body()?;
        let mut param = None;
        let mut handler = None;
        if self.is_word("catch") {
            self.advance();
            let mut prologue = Vec::new();
            if self.eat_punct("(") {
                if self.is_punct("[") || self.is_punct("{") {
                    let offset = self.offset();
                    let pattern = self.binding_pattern()?;
                    let hidden = self.hidden_name("e");
                    param = Some(Ident::new(Arc::clone(&hidden), offset));
                    // V8 names the value `.catch` when it cannot read its
                    // properties, and shows it when it cannot iterate it.
                    let source = Source::unnamed(".catch", Some(".catch"), IterKind::Value);
                    let mut steps = Vec::new();
                    self.destructure(
                        pattern,
                        name_at(&hidden, offset),
                        &source,
                        offset,
                        &mut steps,
                    )?;
                    prologue = self.bind_statements(steps, Binding::Let);
                } else {
                    let (name, offset) = self.binding_name()?;
                    param = Some(Ident::new(name, offset));
                }
                self.expect_punct(")")?;
            }
            let mut body = self.block_body()?;
            body.splice(0..0, prologue);
            handler = Some(body);
        }
        let finalizer = if self.is_word("finally") {
            self.advance();
            Some(self.block_body()?)
        } else {
            None
        };
        if handler.is_none() && finalizer.is_none() {
            return Err(self.syntax("Missing catch or finally after try"));
        }
        Ok(Stmt::Try {
            body,
            param,
            handler,
            finalizer,
        })
    }

    /// A `{ ... }` block that must be one, as the parts of `try` are.
    fn block_body(&mut self) -> Result<Vec<Stmt>, Error> {
        self.expect_punct("{")?;
        self.context.nested += 1;
        let body = self.statements_until_brace();
        self.context.nested -= 1;
        body
    }

    fn jump_statement(&mut self, is_break: bool) -> Result<Stmt, Error> {
        self.advance();
        let label = match self.token() {
            Token::Ident(name) if !self.newline_before() && !RESERVED.contains(&&**name) => {
                let name: Arc<str> = Arc::from(&**name);
                let Some(&(_, is_loop)) = self
                    .context
                    .labels
                    .iter()
                    .rev()
                    .find(|(other, _)| *other == name)
                else {
                    return Err(self.syntax(format!("Undefined label '{name}'")));
                };
                if !is_break && !is_loop {
                    return Err(self.syntax(format!(
                        "Illegal continue statement: '{name}' does not denote an iteration statement"
                    )));
                }
                self.advance();
                Some(name)
            }
            _ => None,
        };
        if label.is_none() {
            let allowed = self.context.loops > 0 || (is_break && self.context.switches > 0);
            if !allowed {
                return Err(self.syntax(if is_break {
                    "Illegal break statement"
                } else {
                    "Illegal continue statement: no surrounding iteration statement"
                }));
            }
        }
        self.semicolon()?;
        Ok(if is_break {
            Stmt::Break(label)
        } else {
            Stmt::Continue(label)
        })
    }

    fn expression_statement(&mut self) -> Result<Stmt, Error> {
        let expression = self.expression()?;
        self.semicolon()?;
        Ok(Stmt::Expr(expression))
    }

    /// Accepts `;`, or inserts it before `}`, at the end of the input or
    /// after a line break, as automatic semicolon insertion does.
    fn semicolon(&mut self) -> Result<(), Error> {
        if self.eat_punct(";") || self.is_punct("}") || self.at_eof() || self.newline_before() {
            Ok(())
        } else {
            Err(self.syntax(format!("expected `;`, found {}", self.describe())))
        }
    }

    // Expressions, from the lowest precedence to the highest.

    fn expression(&mut self) -> Result<Expr, Error> {
        let first = self.assignment()?;
        if !self.is_punct(",") {
            return Ok(first);
        }
        let mut expressions = vec![first];
        while self.eat_punct(",") {
            expressions.push(self.assignment()?);
        }
        Ok(Expr::Sequence(expressions))
    }

    fn assignment(&mut self) -> Result<Expr, Error> {
        self.enter()?;
        let expression = self.assignment_inner();
        self.leave();
        expression
    }

    fn assignment_inner(&mut self) -> Result<Expr, Error> {
        // An arrow function is a whole assignment expression: nothing
        // continues it, neither an operator nor a call.
        if self.arrow_starts() {
            return self.arrow_function();
        }
        if let Token::Ident(name) = self.token()
            && let Some(punct) = self.punct_at(self.pos + 1)
            && (assignment_operator(punct).is_some() || logical_assignment(punct).is_some())
        {
            let name = name.clone();
            let offset = self.offset();
            if RESERVED.contains(&&*name) {
                return Err(self.syntax(format!("cannot assign to `{name}`")));
            }
            if PROTECTED.contains(&&*name) && !matches!(&*name, "eval" | "arguments") {
                return Err(self.unsupported(format!("cannot assign to `{name}`")));
            }
            self.advance();
            self.advance();
            let value = self.assignment()?;
            let name: Arc<str> = Arc::from(&*name);
            if let Some(op) = logical_assignment(punct) {
                // `a ??= b` assigns only when `a` is nullish.
                self.name_function(&value, &name);
                let read = Expr::Name(Ident::new(Arc::clone(&name), offset));
                let write = Expr::Assign {
                    target: Ident::new(name, offset),
                    op: None,
                    value: Box::new(value),
                };
                return Ok(logical(op, read, write));
            }
            let op = assignment_operator(punct).flatten();
            if op.is_none() {
                self.name_function(&value, &name);
            }
            return Ok(Expr::Assign {
                target: Ident::new(name, offset),
                op,
                value: Box::new(value),
            });
        }
        let expression = self.conditional()?;
        let Token::Punct(punct) = self.token() else {
            return Ok(expression);
        };
        let punct = *punct;
        if punct == "="
            && matches!(
                expression,
                Expr::Array(_)
                    | Expr::Object(_)
                    | Expr::Intrinsic {
                        op: Intrinsic::Spread(_),
                        ..
                    }
            )
        {
            return self.destructuring_assignment(expression);
        }
        if matches!(expression, Expr::SuperMember { .. })
            && (assignment_operator(punct).is_some() || logical_assignment(punct).is_some())
        {
            return Err(self.unsupported("assigning a `super` property is not supported yet"));
        }
        if let Some(op) = assignment_operator(punct) {
            let Expr::Member { object, key } = expression else {
                return Err(self.syntax("Invalid left-hand side in assignment"));
            };
            self.advance();
            let value = self.assignment()?;
            return Ok(Expr::AssignMember {
                object,
                key,
                op,
                value: Box::new(value),
                strict: self.context.strict,
            });
        }
        if let Some(op) = logical_assignment(punct) {
            let Expr::Member { object, key } = expression else {
                return Err(self.syntax("Invalid left-hand side in assignment"));
            };
            // `o.k ??= v` reads `o` and `k` once; repeating them is exact only
            // when they are plain names or constants.
            let simple =
                |expr: &Expr| matches!(expr, Expr::Name(_) | Expr::This { .. } | Expr::Literal(_));
            let key_simple = match &key {
                Key::Static(_) => true,
                Key::Computed(key) => simple(key),
            };
            if !simple(&object) || !key_simple {
                return Err(self.unsupported(
                    "a logical assignment to a property of a complex expression is not supported yet",
                ));
            }
            self.advance();
            let value = self.assignment()?;
            let copy = |expr: &Expr| match expr {
                Expr::Name(ident) => Expr::Name(Ident::new(Arc::clone(&ident.name), ident.offset)),
                Expr::This { offset, strict, .. } => Expr::This {
                    offset: *offset,
                    var: None,
                    strict: *strict,
                },
                Expr::Literal(value) => Expr::Literal(value.clone()),
                _ => Expr::Literal(Value::Undefined),
            };
            let read = Expr::Member {
                object: Box::new(copy(&object)),
                key: match &key {
                    Key::Static(name) => Key::Static(Arc::clone(name)),
                    Key::Computed(key) => Key::Computed(Box::new(copy(key))),
                },
            };
            let write = Expr::AssignMember {
                object,
                key,
                op: None,
                value: Box::new(value),
                strict: self.context.strict,
            };
            return Ok(logical(op, read, write));
        }
        Ok(expression)
    }

    fn conditional(&mut self) -> Result<Expr, Error> {
        let condition = self.short_circuit()?;
        if !self.eat_punct("?") {
            return Ok(condition);
        }
        // `in` is an operator again inside the branches.
        let no_in = std::mem::replace(&mut self.no_in, false);
        let then = self.assignment();
        self.no_in = no_in;
        let then = then?;
        self.expect_punct(":")?;
        let otherwise = self.assignment()?;
        Ok(Expr::Conditional {
            condition: Box::new(condition),
            then: Box::new(then),
            otherwise: Box::new(otherwise),
        })
    }

    /// `||` and `&&` chains, or a `??` chain: the two cannot mix without
    /// parentheses.
    fn short_circuit(&mut self) -> Result<Expr, Error> {
        let first = self.bitwise(0)?;
        if self.is_punct("??") {
            let mut left = first;
            let mut levels = 0;
            while self.eat_punct("??") {
                let right = self.bitwise(0)?;
                self.enter()?;
                levels += 1;
                left = logical(LogicalOp::Nullish, left, right);
            }
            self.depth -= levels;
            if self.is_punct("||") || self.is_punct("&&") {
                return Err(self.syntax(format!("Unexpected token '{}'", self.describe_raw())));
            }
            return Ok(left);
        }
        let mut left = self.logical_and_rest(first)?;
        let mut levels = 0;
        while self.eat_punct("||") {
            let first = self.bitwise(0)?;
            let right = self.logical_and_rest(first)?;
            self.enter()?;
            levels += 1;
            left = logical(LogicalOp::Or, left, right);
        }
        self.depth -= levels;
        if self.is_punct("??") {
            return Err(self.syntax("Unexpected token '??'"));
        }
        Ok(left)
    }

    fn logical_and_rest(&mut self, first: Expr) -> Result<Expr, Error> {
        let mut left = first;
        let mut levels = 0;
        while self.eat_punct("&&") {
            let right = self.bitwise(0)?;
            self.enter()?;
            levels += 1;
            left = logical(LogicalOp::And, left, right);
        }
        self.depth -= levels;
        Ok(left)
    }

    fn describe_raw(&self) -> String {
        match self.token() {
            Token::Punct(punct) => (*punct).to_owned(),
            Token::Ident(name) => name.to_string(),
            _ => self.describe(),
        }
    }

    /// `|`, `^` and `&`, loosest first, then equality.
    fn bitwise(&mut self, level: usize) -> Result<Expr, Error> {
        const LEVELS: [(&str, ArithOp); 3] = [
            ("|", ArithOp::BitOr),
            ("^", ArithOp::BitXor),
            ("&", ArithOp::BitAnd),
        ];
        let Some(&(symbol, op)) = LEVELS.get(level) else {
            return self.equality();
        };
        let mut left = self.bitwise(level + 1)?;
        let mut levels = 0;
        while self.eat_punct(symbol) {
            let right = self.bitwise(level + 1)?;
            self.enter()?;
            levels += 1;
            left = binary(BinaryOp::Arith(op), left, right);
        }
        self.depth -= levels;
        Ok(left)
    }

    fn equality(&mut self) -> Result<Expr, Error> {
        let mut left = self.relational()?;
        let mut levels = 0;
        loop {
            let op = match self.token() {
                Token::Punct("===") => BinaryOp::StrictEq,
                Token::Punct("!==") => BinaryOp::StrictNe,
                Token::Punct("==") => BinaryOp::LooseEq,
                Token::Punct("!=") => BinaryOp::LooseNe,
                _ => break,
            };
            self.advance();
            let right = self.relational()?;
            self.enter()?;
            levels += 1;
            left = binary(op, left, right);
        }
        self.depth -= levels;
        Ok(left)
    }

    fn relational(&mut self) -> Result<Expr, Error> {
        let mut left = self.shift()?;
        let mut levels = 0;
        loop {
            let op = match self.token() {
                Token::Punct("<") => BinaryOp::Compare(CompareOp::Lt),
                Token::Punct(">") => BinaryOp::Compare(CompareOp::Gt),
                Token::Punct("<=") => BinaryOp::Compare(CompareOp::Le),
                Token::Punct(">=") => BinaryOp::Compare(CompareOp::Ge),
                Token::Ident(word) if &**word == "in" && !self.no_in => BinaryOp::In,
                Token::Ident(word) if &**word == "instanceof" => BinaryOp::InstanceOf,
                _ => break,
            };
            self.advance();
            let right = self.shift()?;
            self.enter()?;
            levels += 1;
            left = binary(op, left, right);
        }
        self.depth -= levels;
        Ok(left)
    }

    fn shift(&mut self) -> Result<Expr, Error> {
        let mut left = self.additive()?;
        let mut levels = 0;
        loop {
            let op = match self.token() {
                Token::Punct("<<") => ArithOp::Shl,
                Token::Punct(">>") => ArithOp::Shr,
                Token::Punct(">>>") => ArithOp::UShr,
                _ => break,
            };
            self.advance();
            let right = self.additive()?;
            self.enter()?;
            levels += 1;
            left = binary(BinaryOp::Arith(op), left, right);
        }
        self.depth -= levels;
        Ok(left)
    }

    fn additive(&mut self) -> Result<Expr, Error> {
        let mut left = self.multiplicative()?;
        let mut levels = 0;
        loop {
            let op = match self.token() {
                Token::Punct("+") => ArithOp::Add,
                Token::Punct("-") => ArithOp::Sub,
                _ => break,
            };
            self.advance();
            let right = self.multiplicative()?;
            self.enter()?;
            levels += 1;
            left = binary(BinaryOp::Arith(op), left, right);
        }
        self.depth -= levels;
        Ok(left)
    }

    fn multiplicative(&mut self) -> Result<Expr, Error> {
        let mut left = self.exponent()?;
        let mut levels = 0;
        loop {
            let op = match self.token() {
                Token::Punct("*") => ArithOp::Mul,
                Token::Punct("/") => ArithOp::Div,
                Token::Punct("%") => ArithOp::Rem,
                _ => break,
            };
            self.advance();
            let right = self.exponent()?;
            self.enter()?;
            levels += 1;
            left = binary(BinaryOp::Arith(op), left, right);
        }
        self.depth -= levels;
        Ok(left)
    }

    /// `a ** b`, right-associative; a unary operator before it needs
    /// parentheses.
    fn exponent(&mut self) -> Result<Expr, Error> {
        let unary_operator = matches!(self.token(), Token::Punct("!" | "-" | "+" | "~"))
            || matches!(self.token(), Token::Ident(word) if matches!(&**word, "typeof" | "void" | "delete"));
        let base = self.unary()?;
        if !self.is_punct("**") {
            return Ok(base);
        }
        if unary_operator {
            return Err(self.syntax(
                "Unary operator used immediately before exponentiation expression. Parenthesis must be used to disambiguate operator precedence",
            ));
        }
        self.advance();
        self.enter()?;
        let exponent = self.exponent();
        self.leave();
        Ok(binary(BinaryOp::Arith(ArithOp::Pow), base, exponent?))
    }

    fn unary(&mut self) -> Result<Expr, Error> {
        self.enter()?;
        let expression = self.unary_inner();
        self.leave();
        expression
    }

    fn unary_inner(&mut self) -> Result<Expr, Error> {
        if self.eat_punct("~") {
            // `~x` is `x ^ -1`: the same conversions in the same order.
            let operand = self.unary()?;
            return Ok(binary(
                BinaryOp::Arith(ArithOp::BitXor),
                operand,
                Expr::Literal(Value::Number(-1.0)),
            ));
        }
        if self.is_word("delete") {
            let offset = self.offset();
            self.advance();
            return match self.unary()? {
                Expr::Member { object, key } => Ok(Expr::Delete {
                    object,
                    key,
                    strict: self.context.strict,
                }),
                Expr::Name(_) if self.context.strict => Err(self.error_at(
                    ErrorKind::Syntax,
                    "Delete of an unqualified identifier in strict mode.",
                    offset,
                )),
                Expr::SuperMember { .. } => Err(self.error_at(
                    ErrorKind::Unsupported,
                    "`delete` of a `super` property is not supported",
                    offset,
                )),
                _ => Err(self.error_at(
                    ErrorKind::Unsupported,
                    "`delete` of something other than a property is not supported",
                    offset,
                )),
            };
        }
        let op = match self.token() {
            Token::Punct("!") => Some(UnaryOp::Not),
            Token::Punct("-") => Some(UnaryOp::Minus),
            Token::Punct("+") => Some(UnaryOp::Plus),
            Token::Ident(word) if &**word == "typeof" => Some(UnaryOp::Typeof),
            Token::Ident(word) if &**word == "void" => Some(UnaryOp::Void),
            _ => None,
        };
        if let Some(op) = op {
            self.advance();
            let operand = self.unary()?;
            return Ok(Expr::Unary {
                op,
                operand: Box::new(operand),
            });
        }
        if self.is_punct("++") || self.is_punct("--") {
            let increment = self.is_punct("++");
            self.advance();
            let offset = self.offset();
            let operand = self.unary()?;
            return self.update(operand, increment, true, offset);
        }
        match self.token() {
            Token::Ident(word) if &**word == "await" && self.context.in_async => {
                self.advance();
                let operand = self.unary()?;
                return Ok(Expr::Await(Box::new(operand)));
            }
            // `await x` outside an async function is a syntax error; `await`
            // alone would be a name, which is not supported.
            Token::Ident(word)
                if &**word == "await"
                    && matches!(
                        self.tokens.get(self.pos + 1).map(|lexed| &lexed.token),
                        Some(
                            Token::Ident(_)
                                | Token::Number(_)
                                | Token::String(_)
                                | Token::IllFormedString(_)
                                | Token::Template { .. }
                        )
                    ) =>
            {
                return Err(self.syntax(
                    "await is only valid in async functions and the top level bodies of modules",
                ));
            }
            Token::Ident(word) if matches!(&**word, "await" | "yield") => {
                return Err(self.unsupported(format!("`{word}` is not supported yet")));
            }
            _ => {}
        }
        self.postfix()
    }

    /// `new callee(args)`, or `new callee` without arguments; the callee is
    /// a member expression, without calls.
    fn new_expression(&mut self) -> Result<Expr, Error> {
        self.advance();
        if self.is_punct(".") {
            return Err(self.unsupported("`new.target` is not supported yet"));
        }
        self.enter()?;
        let callee = if self.is_word("new") {
            self.new_expression()
        } else {
            self.primary()
        };
        let result = callee.and_then(|mut callee| {
            let mut levels = 0;
            let accesses = self.member_accesses(&mut callee, &mut levels);
            self.depth -= levels;
            accesses?;
            let args = if self.eat_punct("(") {
                let no_in = std::mem::replace(&mut self.no_in, false);
                let args = self.arguments();
                self.no_in = no_in;
                args?
            } else {
                Vec::new()
            };
            let text = Arc::from(callee_text(&callee));
            self.spread_call(Expr::New {
                callee: Box::new(callee),
                args,
                text,
            })
        });
        self.leave();
        result
    }

    /// `.name` and `[key]` accesses only, for the callee of `new`.
    fn member_accesses(&mut self, expression: &mut Expr, levels: &mut usize) -> Result<(), Error> {
        loop {
            let key = if self.eat_punct(".") {
                let Token::Ident(name) = self.token() else {
                    return Err(self.syntax(format!(
                        "expected a property name after `.`, found {}",
                        self.describe()
                    )));
                };
                let name = Arc::from(&**name);
                self.advance();
                Key::Static(name)
            } else if self.eat_punct("[") {
                let key = self.expression()?;
                self.expect_punct("]")?;
                Key::Computed(Box::new(key))
            } else {
                return Ok(());
            };
            self.enter()?;
            *levels += 1;
            let object = std::mem::replace(expression, Expr::Literal(Value::Undefined));
            *expression = Expr::Member {
                object: Box::new(object),
                key,
            };
        }
    }

    fn postfix(&mut self) -> Result<Expr, Error> {
        let offset = self.offset();
        let mut expression = if self.is_word("new") {
            self.new_expression()?
        } else {
            self.primary()?
        };
        // Each access and call nests one level, like a parenthesis.
        let mut accesses = 0;
        let mut optional = false;
        let result = self.accesses(&mut expression, &mut accesses, &mut optional);
        self.depth -= accesses;
        result?;
        if optional {
            expression = Expr::OptionalChain(Box::new(expression));
        }
        if (self.is_punct("++") || self.is_punct("--")) && !self.newline_before() {
            if optional {
                return Err(self.syntax("Invalid left-hand side expression in postfix operation"));
            }
            let increment = self.is_punct("++");
            self.advance();
            return self.update(expression, increment, false, offset);
        }
        Ok(expression)
    }

    /// Parses `.name`, `[key]`, `(arguments)` and their `?.` forms after
    /// `expression`; `optional` tells whether a `?.` was met.
    fn accesses(
        &mut self,
        expression: &mut Expr,
        accesses: &mut usize,
        optional: &mut bool,
    ) -> Result<(), Error> {
        loop {
            let chained = self.is_punct("?.");
            if chained {
                self.advance();
                *optional = true;
            }
            let key = if (chained && matches!(self.token(), Token::Ident(_))) || self.eat_punct(".")
            {
                let name = match self.token() {
                    // Any identifier name, keywords included: `o.if`.
                    Token::Ident(name) => Arc::from(&**name),
                    Token::Punct("#") => {
                        return Err(self.unsupported("private names are not supported"));
                    }
                    _ => {
                        return Err(self.syntax(format!(
                            "expected a property name after `.`, found {}",
                            self.describe()
                        )));
                    }
                };
                self.advance();
                Key::Static(name)
            } else if self.eat_punct("[") {
                let no_in = std::mem::replace(&mut self.no_in, false);
                let key = self.expression();
                self.no_in = no_in;
                let key = key?;
                self.expect_punct("]")?;
                Key::Computed(Box::new(key))
            } else if self.is_punct("(") {
                self.advance();
                let no_in = std::mem::replace(&mut self.no_in, false);
                let args = self.arguments();
                self.no_in = no_in;
                let args = args?;
                self.enter()?;
                *accesses += 1;
                let callee = std::mem::replace(expression, Expr::Literal(Value::Undefined));
                let text: Arc<str> = Arc::from(callee_text(&callee));
                *expression = match callee {
                    Expr::Member { object, key } => Expr::CallMethod {
                        object,
                        key,
                        args,
                        text,
                        optional: chained,
                    },
                    callee => Expr::CallValue {
                        callee: Box::new(callee),
                        args,
                        text,
                        optional: chained,
                    },
                };
                let call = std::mem::replace(expression, Expr::Literal(Value::Undefined));
                if *optional
                    && matches!(&call, Expr::CallValue { args, .. } | Expr::CallMethod { args, .. } if has_spread(args))
                {
                    return Err(self.unsupported(
                        "spread arguments in an optional chain are not supported yet",
                    ));
                }
                *expression = self.spread_call(call)?;
                continue;
            } else if matches!(self.token(), Token::Template { head: true, .. }) {
                if *optional {
                    return Err(self.syntax("Invalid tagged template on optional chain"));
                }
                return Err(self.unsupported("tagged templates are not supported yet"));
            } else if chained {
                return Err(self.syntax(format!("Unexpected token {}", self.describe())));
            } else {
                return Ok(());
            };
            self.enter()?;
            *accesses += 1;
            let object = std::mem::replace(expression, Expr::Literal(Value::Undefined));
            let object = if chained {
                Expr::Optional(Box::new(object))
            } else {
                object
            };
            *expression = Expr::Member {
                object: Box::new(object),
                key,
            };
        }
    }

    /// The arguments of a call after `(`, through `)`.
    fn arguments(&mut self) -> Result<Vec<Expr>, Error> {
        let mut args = Vec::new();
        while !self.eat_punct(")") {
            if self.eat_punct("...") {
                args.push(Expr::Spread(Box::new(self.assignment()?)));
            } else {
                args.push(self.assignment()?);
            }
            if !self.eat_punct(",") {
                self.expect_punct(")")?;
                break;
            }
        }
        Ok(args)
    }

    /// `++target`, `target++` and their `--` forms.
    fn update(
        &mut self,
        target: Expr,
        increment: bool,
        prefix: bool,
        offset: usize,
    ) -> Result<Expr, Error> {
        if matches!(target, Expr::SuperMember { .. }) {
            return Err(self.unsupported("updating a `super` property is not supported yet"));
        }
        match target {
            Expr::Name(target) => {
                if PROTECTED.contains(&&*target.name) {
                    return Err(self.error_at(
                        ErrorKind::Unsupported,
                        format!("cannot update `{}`", target.name),
                        offset,
                    ));
                }
                Ok(Expr::Update {
                    target,
                    increment,
                    prefix,
                })
            }
            Expr::Member { object, key } => Ok(Expr::UpdateMember {
                object,
                key,
                increment,
                prefix,
                strict: self.context.strict,
            }),
            _ => Err(self.error_at(ErrorKind::Syntax, "invalid update target", offset)),
        }
    }

    fn array_literal(&mut self) -> Result<Expr, Error> {
        self.advance();
        let mut elements = Vec::new();
        while !self.eat_punct("]") {
            if self.is_punct(",") {
                return Err(self.unsupported("holes in array literals are not supported"));
            }
            if self.eat_punct("...") {
                elements.push(Expr::Spread(Box::new(self.assignment()?)));
            } else {
                elements.push(self.assignment()?);
            }
            if !self.eat_punct(",") {
                self.expect_punct("]")?;
                break;
            }
        }
        if has_spread(&elements) {
            return Ok(spread_list(elements, IterKind::Text));
        }
        Ok(Expr::Array(elements))
    }

    fn object_literal(&mut self) -> Result<Expr, Error> {
        self.advance();
        let mut properties = Vec::new();
        let mut has_proto = false;
        while !self.eat_punct("}") {
            let offset = self.offset();
            if self.eat_punct("...") {
                let value = self.assignment()?;
                properties.push(PropDef {
                    key: Key::Static(Arc::from("")),
                    kind: PropKind::Spread,
                    value,
                });
                if !self.eat_punct(",") {
                    self.expect_punct("}")?;
                    break;
                }
                continue;
            }
            if self.is_punct("*") {
                return Err(self.unsupported("generator methods are not supported"));
            }
            // `get key() {}` and `set key(v) {}`, unless `get` is the key.
            let accessor = match self.token() {
                Token::Ident(word)
                    if matches!(&**word, "get" | "set")
                        && !matches!(self.punct_at(self.pos + 1), Some(":" | "," | "}" | "(")) =>
                {
                    Some(if &**word == "get" {
                        PropKind::Getter
                    } else {
                        PropKind::Setter
                    })
                }
                Token::Ident(word)
                    if &**word == "async"
                        && !matches!(self.punct_at(self.pos + 1), Some(":" | "," | "}" | "(")) =>
                {
                    if self.punct_at(self.pos + 1) == Some("*") {
                        return Err(self.unsupported("async generator methods are not supported"));
                    }
                    self.advance();
                    self.pending_async = true;
                    None
                }
                _ => None,
            };
            if accessor.is_some() {
                self.advance();
            }
            let (key, identifier) = self.property_name()?;
            if let Some(kind) = accessor {
                let prefix = if kind == PropKind::Getter {
                    "get"
                } else {
                    "set"
                };
                let (key, held) = self.held_key(key);
                let name = match &key {
                    Key::Static(name) => Arc::from(format!("{prefix} {name}")),
                    Key::Computed(_) => Arc::from(""),
                };
                let func = self.function_rest(name, FunctionKind::Method, offset)?;
                let params = self.functions[func]
                    .as_ref()
                    .map_or(0, |function| function.params);
                if kind == PropKind::Getter && params != 0 {
                    return Err(self.error_at(
                        ErrorKind::Syntax,
                        "Getter must not have any formal parameters.",
                        offset,
                    ));
                }
                if kind == PropKind::Setter && params != 1 {
                    return Err(self.error_at(
                        ErrorKind::Syntax,
                        "Setter must have exactly one formal parameter.",
                        offset,
                    ));
                }
                properties.push(PropDef {
                    key,
                    kind,
                    value: named(Expr::Function(func), held, Some(prefix)),
                });
            } else if self.eat_punct(":") {
                let value = self.assignment()?;
                let mut kind = PropKind::Data;
                match &key {
                    Key::Static(name) => {
                        if &**name == "__proto__" && !identifier.is_shorthand_only() {
                            if has_proto {
                                return Err(self.error_at(
                                    ErrorKind::Syntax,
                                    "Duplicate __proto__ fields are not allowed in object literals",
                                    offset,
                                ));
                            }
                            has_proto = true;
                            kind = PropKind::Proto;
                        } else {
                            self.name_function(&value, name);
                        }
                    }
                    // The name a computed key gives is only known at run time.
                    Key::Computed(_) if self.is_anonymous_function(&value) => {}
                    Key::Computed(_) if matches!(&value, Expr::Class(class) if class.name.is_none()) =>
                    {
                        return Err(self.error_at(
                            ErrorKind::Unsupported,
                            "an anonymous class under a computed key is not supported yet",
                            offset,
                        ));
                    }
                    Key::Computed(_) => {}
                }
                let (key, value) =
                    if matches!(key, Key::Computed(_)) && self.is_anonymous_function(&value) {
                        let (key, held) = self.held_key(key);
                        (key, named(value, held, None))
                    } else {
                        (key, value)
                    };
                properties.push(PropDef { key, kind, value });
            } else if self.is_punct("(") {
                let (key, held) = self.held_key(key);
                let name = match &key {
                    Key::Static(name) => Arc::clone(name),
                    Key::Computed(_) => Arc::from(""),
                };
                let func = self.function_rest(name, FunctionKind::Method, offset)?;
                properties.push(PropDef {
                    key,
                    kind: PropKind::Data,
                    value: named(Expr::Function(func), held, None),
                });
            } else if let (PropertyNameKind::Identifier, Key::Static(name)) = (identifier, &key) {
                if RESERVED.contains(&&**name) {
                    return Err(self.syntax(format!("Unexpected token '{}'", self.describe_raw())));
                }
                if self.eat_punct("=") {
                    // `{name = value}` is only valid as a pattern.
                    let value = self.assignment()?;
                    self.name_function(&value, name);
                    properties.push(PropDef {
                        key,
                        kind: PropKind::CoverInit,
                        value,
                    });
                } else {
                    // Shorthand `{name}` reads the variable `name`.
                    let value = self.identifier_expression(name, offset);
                    properties.push(PropDef {
                        key,
                        kind: PropKind::Data,
                        value,
                    });
                }
            } else {
                return Err(self.syntax(format!("expected `:`, found {}", self.describe())));
            }
            if !self.eat_punct(",") {
                self.expect_punct("}")?;
                break;
            }
        }
        Ok(Expr::Object(properties))
    }

    /// The key of a property of a literal, and how it was written.
    fn property_name(&mut self) -> Result<(Key, PropertyNameKind), Error> {
        Ok(match self.token().clone() {
            Token::Ident(name) => {
                self.advance();
                (Key::Static(Arc::from(name)), PropertyNameKind::Identifier)
            }
            Token::String(text) => {
                self.advance();
                (Key::Static(Arc::from(text)), PropertyNameKind::Literal)
            }
            Token::IllFormedString(_) => {
                return Err(
                    self.unsupported("a property key with a lone surrogate is not supported yet")
                );
            }
            Token::Number(number) => {
                self.advance();
                (
                    Key::Static(Arc::from(number_to_string(number))),
                    PropertyNameKind::Literal,
                )
            }
            Token::Punct("[") => {
                self.advance();
                let no_in = std::mem::replace(&mut self.no_in, false);
                let key = self.assignment();
                self.no_in = no_in;
                let key = key?;
                self.expect_punct("]")?;
                (Key::Computed(Box::new(key)), PropertyNameKind::Computed)
            }
            _ => {
                return Err(self.syntax(format!(
                    "expected a property name, found {}",
                    self.describe()
                )));
            }
        })
    }

    /// A computed key whose property key a function's name needs: the key
    /// becomes `ToPropertyKey`, kept in a temporary the name reads.
    fn held_key(&mut self, key: Key) -> (Key, Option<Arc<str>>) {
        match key {
            Key::Computed(expr) => {
                let temp = self.temp();
                let key = Expr::Assign {
                    target: Ident::new(Arc::clone(&temp), 0),
                    op: None,
                    value: Box::new(Expr::Intrinsic {
                        op: Intrinsic::PropertyKey,
                        args: vec![*expr],
                    }),
                };
                (Key::Computed(Box::new(key)), Some(temp))
            }
            key => (key, None),
        }
    }

    fn is_anonymous_function(&self, value: &Expr) -> bool {
        matches!(value, Expr::Function(id)
            if self.functions.get(*id).and_then(Option::as_ref).is_some_and(|function| function.name.is_empty()))
    }

    fn primary(&mut self) -> Result<Expr, Error> {
        let offset = self.offset();
        let token = self.token().clone();
        match token {
            Token::Number(value) => {
                self.advance();
                Ok(Expr::Literal(Value::Number(value)))
            }
            Token::String(text) => {
                self.advance();
                Ok(Expr::Literal(Value::String(Arc::from(text))))
            }
            Token::IllFormedString(units) => {
                self.advance();
                Ok(Expr::Literal(Value::IllFormedString(Arc::from(units))))
            }
            Token::Punct("(") => {
                if self.arrow_ahead() {
                    return Err(self.syntax("Malformed arrow function parameter list"));
                }
                self.advance();
                let expression = self.expression()?;
                self.expect_punct(")")?;
                Ok(expression)
            }
            Token::Punct("[") => self.array_literal(),
            Token::Punct("{") => self.object_literal(),
            Token::Template { .. } => self.template(),
            Token::RegExp { pattern, flags } => self.regexp_literal(&pattern, &flags),
            Token::Punct(punct) => Err(self.syntax(format!("unexpected `{punct}`"))),
            Token::Eof => Err(self.syntax("unexpected end of input")),
            Token::Ident(word) => match &*word {
                "true" | "false" => {
                    self.advance();
                    Ok(Expr::Literal(Value::Boolean(&*word == "true")))
                }
                "null" => {
                    self.advance();
                    Ok(Expr::Literal(Value::Null))
                }
                "function" => {
                    self.advance();
                    if self.is_punct("*") {
                        return Err(self.unsupported("generator functions are not supported"));
                    }
                    let named = matches!(self.token(), Token::Ident(_));
                    let name = if named {
                        self.binding_name()?.0
                    } else {
                        Arc::from("")
                    };
                    let id = self.function_rest(name, FunctionKind::Expression, offset)?;
                    if let Some(Some(function)) = self.functions.get_mut(id) {
                        function.binds_own_name = named;
                    }
                    Ok(Expr::Function(id))
                }
                "this" => {
                    self.advance();
                    Ok(Expr::This {
                        offset,
                        var: None,
                        strict: self.context.strict,
                    })
                }
                "async"
                    if matches!(
                        self.tokens.get(self.pos + 1),
                        Some(Lexed {
                            token: Token::Ident(_),
                            newline_before: false,
                            ..
                        })
                    ) || self
                        .matching
                        .get(self.pos + 1)
                        .copied()
                        .flatten()
                        .is_some_and(|close| self.punct_at(close + 1) == Some("=>")) =>
                {
                    self.advance();
                    self.pending_async = true;
                    if self.is_word("function") {
                        self.advance();
                        if self.is_punct("*") {
                            return Err(
                                self.unsupported("async generator functions are not supported")
                            );
                        }
                        let named = matches!(self.token(), Token::Ident(_));
                        let name = if named {
                            self.binding_name()?.0
                        } else {
                            Arc::from("")
                        };
                        let id = self.function_rest(name, FunctionKind::Expression, offset)?;
                        if let Some(Some(function)) = self.functions.get_mut(id) {
                            function.binds_own_name = named;
                        }
                        return Ok(Expr::Function(id));
                    }
                    self.async_start = Some(offset);
                    self.arrow_function()
                }
                "class" => {
                    self.advance();
                    let name = match self.token() {
                        Token::Ident(word) if !matches!(&**word, "extends") => {
                            let (name, offset) = self.binding_name()?;
                            Some(Ident::new(name, offset))
                        }
                        _ => None,
                    };
                    self.class_rest(name, offset)
                }
                "super" => self.super_expression(offset),
                "import" | "yield" | "await" | "delete" | "void" => {
                    Err(self.unsupported(format!("`{word}` is not supported yet")))
                }
                _ if RESERVED.contains(&&*word) => {
                    Err(self.syntax(format!("unexpected keyword `{word}`")))
                }
                _ => {
                    if self.punct_at(self.pos + 1) == Some("=>") {
                        return Err(self.syntax("Malformed arrow function parameter list"));
                    }
                    if &*word == "arguments" {
                        self.context.uses_arguments = true;
                    }
                    self.advance();
                    Ok(self.identifier_expression(&word, offset))
                }
            },
        }
    }

    /// `super(args)`, `super.key`, `super[key]` and their calls. Where
    /// `super` may appear is checked by the resolver.
    fn super_expression(&mut self, offset: usize) -> Result<Expr, Error> {
        self.advance();
        if self.eat_punct("(") {
            let mut args = self.arguments()?;
            let mut spread = None;
            if has_spread(&args) {
                spread = Some(Box::new(spread_list(
                    std::mem::take(&mut args),
                    IterKind::Call,
                )));
            }
            return Ok(Expr::SuperCall {
                args,
                spread,
                this: Box::new(this_at(offset)),
                new_target: Ident::new(Arc::from(NEW_TARGET), offset),
                fields: Box::new(Expr::Name(Ident::new(Arc::from(FIELDS_BINDING), offset))),
            });
        }
        let (key, text) = if self.eat_punct(".") {
            let Token::Ident(name) = self.token() else {
                return Err(self.syntax(format!(
                    "expected a property name after `.`, found {}",
                    self.describe()
                )));
            };
            let name: Arc<str> = Arc::from(&**name);
            self.advance();
            let text = format!("(intermediate value).{name}");
            (Key::Static(name), text)
        } else if self.eat_punct("[") {
            let no_in = std::mem::replace(&mut self.no_in, false);
            let key = self.expression();
            self.no_in = no_in;
            let key = key?;
            self.expect_punct("]")?;
            let text = format!("(intermediate value)[{}]", callee_text(&key));
            (Key::Computed(Box::new(key)), text)
        } else {
            return Err(self.error_at(
                ErrorKind::Syntax,
                "'super' keyword unexpected here",
                offset,
            ));
        };
        let call = if self.eat_punct("(") {
            let args = self.arguments()?;
            if has_spread(&args) {
                return Err(
                    self.unsupported("spread arguments in a `super` call are not supported yet")
                );
            }
            Some((args, Arc::from(text)))
        } else {
            None
        };
        Ok(Expr::SuperMember {
            key,
            call,
            this: Box::new(this_at(offset)),
            class: Box::new(Expr::Name(Ident::new(Arc::from(CLASS_BINDING), offset))),
            is_static: false,
        })
    }

    /// A template literal: its text and the strings of its substitutions,
    /// concatenated.
    fn template(&mut self) -> Result<Expr, Error> {
        let Token::Template { cooked, tail, .. } = self.token().clone() else {
            return Err(self.error(ErrorKind::Internal, "not a template"));
        };
        self.advance();
        let mut result = Expr::Literal(cooked.value());
        let mut finished = tail;
        let mut levels = 0;
        let outcome = (|| -> Result<(), Error> {
            while !finished {
                let no_in = std::mem::replace(&mut self.no_in, false);
                let substitution = self.expression();
                self.no_in = no_in;
                let substitution = Expr::Unary {
                    op: UnaryOp::ToString,
                    operand: Box::new(substitution?),
                };
                let Token::Template {
                    cooked,
                    head: false,
                    tail,
                } = self.token().clone()
                else {
                    return Err(self.syntax(format!(
                        "expected `}}` in a template, found {}",
                        self.describe()
                    )));
                };
                self.advance();
                self.enter()?;
                levels += 1;
                let joined = binary(
                    BinaryOp::Arith(ArithOp::Add),
                    std::mem::replace(&mut result, Expr::Literal(Value::Undefined)),
                    substitution,
                );
                result = if cooked.is_empty() {
                    joined
                } else {
                    binary(
                        BinaryOp::Arith(ArithOp::Add),
                        joined,
                        Expr::Literal(cooked.value()),
                    )
                };
                finished = tail;
            }
            Ok(())
        })();
        self.depth -= levels;
        outcome?;
        Ok(result)
    }

    /// A name read as a value; the three global constants cannot be
    /// declared, so they are known here.
    fn identifier_expression(&mut self, name: &str, offset: usize) -> Expr {
        match name {
            "undefined" => Expr::Literal(Value::Undefined),
            "NaN" => Expr::Literal(Value::Number(f64::NAN)),
            "Infinity" => Expr::Literal(Value::Number(f64::INFINITY)),
            _ => Expr::Name(Ident::new(Arc::from(name), offset)),
        }
    }
}
