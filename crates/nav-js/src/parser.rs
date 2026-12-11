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
    ArithOp, BinaryOp, CompareOp, Expr, FuncId, Function, FunctionKind, Ident, Key, LogicalOp,
    SCRIPT, Script, Stmt, UnaryOp,
};
use crate::heap;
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

const UNSUPPORTED_BINARY: &[&str] = &["==", "!=", "**", "&", "|", "^", "<<", ">>", ">>>", "??"];

const UNSUPPORTED_ASSIGNMENT: &[&str] = &[
    "**=", "<<=", ">>=", ">>>=", "&=", "|=", "^=", "&&=", "||=", "??=",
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

/// The function being parsed.
struct Context {
    loops: usize,
    /// Blocks and branches entered: functions may only be declared outside
    /// them.
    nested: usize,
    in_function: bool,
    strict: bool,
}

impl Context {
    fn new(in_function: bool, strict: bool) -> Self {
        Self {
            loops: 0,
            nested: 0,
            in_function,
            strict,
        }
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
}

fn assignment_operator(punct: &str) -> Option<Option<ArithOp>> {
    match punct {
        "=" => Some(None),
        "+=" => Some(Some(ArithOp::Add)),
        "-=" => Some(Some(ArithOp::Sub)),
        "*=" => Some(Some(ArithOp::Mul)),
        "/=" => Some(Some(ArithOp::Div)),
        "%=" => Some(Some(ArithOp::Rem)),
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

/// The text V8 uses for a callee in "... is not a function", so that the
/// errors read the same.
fn callee_text(expr: &Expr) -> String {
    match expr {
        Expr::Name(ident) => ident.name.to_string(),
        Expr::This { .. } => "this".to_owned(),
        Expr::Literal(Value::String(text)) => format!("\"{text}\""),
        Expr::Literal(value) => value.to_string(),
        Expr::Member { object, key } => member_text(object, key),
        Expr::CallValue { callee, .. } => format!("{}(...)", callee_text(callee)),
        Expr::CallMethod { object, key, .. } => format!("{}(...)", member_text(object, key)),
        Expr::Binary { op, left, right } => {
            let op = match op {
                BinaryOp::Arith(ArithOp::Add) => "+",
                BinaryOp::Arith(ArithOp::Sub) => "-",
                BinaryOp::Arith(ArithOp::Mul) => "*",
                BinaryOp::Arith(ArithOp::Div) => "/",
                BinaryOp::Arith(ArithOp::Rem) => "%",
                BinaryOp::Compare(CompareOp::Lt) => "<",
                BinaryOp::Compare(CompareOp::Gt) => ">",
                BinaryOp::Compare(CompareOp::Le) => "<=",
                BinaryOp::Compare(CompareOp::Ge) => ">=",
                BinaryOp::StrictEq => "===",
                BinaryOp::StrictNe => "!==",
            };
            format!("({} {op} {})", callee_text(left), callee_text(right))
        }
        Expr::Logical { op, left, right } => {
            let op = match op {
                LogicalOp::And => "&&",
                LogicalOp::Or => "||",
            };
            format!("({} {op} {})", callee_text(left), callee_text(right))
        }
        // V8 folds a negated number literal into a literal.
        Expr::Unary {
            op: UnaryOp::Minus,
            operand,
        } if matches!(**operand, Expr::Literal(Value::Number(_))) => {
            format!("-{}", callee_text(operand))
        }
        Expr::Unary { op, operand } => {
            let op = match op {
                UnaryOp::Minus => "-",
                UnaryOp::Plus => "+",
                UnaryOp::Not => "!",
                UnaryOp::Typeof => "typeof ",
            };
            format!("({op}{})", callee_text(operand))
        }
        Expr::Assign { target, .. } => target.name.to_string(),
        Expr::Array(elements) => {
            let elements: Vec<String> = elements.iter().map(callee_text).collect();
            format!("[{}]", elements.join(","))
        }
        Expr::Object(properties) if properties.is_empty() => "{}".to_owned(),
        _ => "(intermediate value)".to_owned(),
    }
}

fn member_text(object: &Expr, key: &Key) -> String {
    let object = callee_text(object);
    match key {
        Key::Static(name) => format!("{object}.{name}"),
        Key::Computed(key) => match &**key {
            Expr::Literal(Value::String(name)) => format!("{object}.{name}"),
            key => format!("{object}[{}]", callee_text(key)),
        },
    }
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
    }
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
            Token::String(_) => "a string".to_owned(),
            Token::Ident(name) => format!("`{name}`"),
            Token::Punct(punct) => format!("`{punct}`"),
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
        Ok(Script { functions })
    }

    /// Reads the directive prologue at the start of a body, without
    /// consuming it, and returns whether it makes the code strict.
    fn directives(&self) -> bool {
        let mut index = self.pos;
        let mut strict = self.context.strict;
        while let Some(Lexed {
            token: Token::String(text),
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
                    token: Token::Ident(_) | Token::String(_) | Token::Number(_),
                    newline_before: true,
                    ..
                })
            );
            if !ends {
                break;
            }
            // Only the exact text counts: an escape makes it an ordinary
            // string.
            if &**text == "use strict" && end - offset == "'use strict'".len() {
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
        self.expect_punct("(")?;
        let id = self.functions.len();
        self.functions.push(None);
        let strict = self.context.strict;
        let outer = std::mem::replace(&mut self.context, Context::new(true, strict));
        let result = self.function_parts();
        self.context = outer;
        let (param_names, body, strict) = result?;
        let source = Arc::from(&self.source[start..self.previous_end()]);
        self.functions[id] = Some(new_function(name, kind, param_names, body, strict, source));
        Ok(id)
    }

    fn function_parts(&mut self) -> Result<(Params, Vec<Stmt>, bool), Error> {
        let params = self.parameters()?;
        self.expect_punct("{")?;
        self.context.strict = self.directives();
        let body = self.statements_until_brace()?;
        Ok((params, body, self.context.strict))
    }

    /// The parameters after `(`, through `)`.
    fn parameters(&mut self) -> Result<Params, Error> {
        let mut params: Params = Vec::new();
        while !self.eat_punct(")") {
            if self.is_punct("...") {
                return Err(self.unsupported("rest parameters are not supported"));
            }
            if self.is_punct("[") || self.is_punct("{") {
                return Err(self.unsupported("destructuring parameters are not supported"));
            }
            let (name, offset) = self.binding_name()?;
            if self.is_punct("=") {
                return Err(self.unsupported("default parameter values are not supported"));
            }
            if params.iter().any(|(other, _)| *other == name) {
                return Err(self.error_at(
                    ErrorKind::Unsupported,
                    format!("parameter `{name}` is declared twice"),
                    offset,
                ));
            }
            params.push((name, offset));
            if !self.eat_punct(",") {
                self.expect_punct(")")?;
                break;
            }
        }
        Ok(params)
    }

    /// `(a, b) => body` or `a => body`, from its first token.
    fn arrow_function(&mut self) -> Result<Expr, Error> {
        let start = self.offset();
        let params = if self.eat_punct("(") {
            self.parameters()?
        } else {
            let param = self.binding_name()?;
            vec![param]
        };
        if self.newline_before() {
            return Err(self.syntax("a line break cannot come before `=>`"));
        }
        self.expect_punct("=>")?;
        let id = self.functions.len();
        self.functions.push(None);
        let strict = self.context.strict;
        let outer = std::mem::replace(&mut self.context, Context::new(true, strict));
        let result = self.arrow_body();
        self.context = outer;
        let (body, strict) = result?;
        let source = Arc::from(&self.source[start..self.previous_end()]);
        self.functions[id] = Some(new_function(
            Arc::from(""),
            FunctionKind::Arrow,
            params,
            body,
            strict,
            source,
        ));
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
                Err(self.unsupported("`var` declarations are not supported; use `let` or `const`"))
            }
            Some("if") => self.if_statement(),
            Some("while") => self.while_statement(),
            Some("for") => self.for_statement(),
            Some("return") => self.return_statement(),
            Some("break") => self.jump_statement(true),
            Some("continue") => self.jump_statement(false),
            Some("function") => self.function_declaration(),
            Some("async") if matches!(self.tokens.get(self.pos + 1), Some(Lexed { token: Token::Ident(word), newline_before: false, .. }) if &**word == "function") => {
                Err(self.unsupported("async functions are not supported yet"))
            }
            Some(
                word @ ("do" | "switch" | "try" | "throw" | "class" | "import" | "export" | "with"
                | "debugger"),
            ) => Err(self.unsupported(format!("`{word}` statements are not supported"))),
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
        if self.context.nested > 0 {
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
        self.advance();
        let mut declared = Vec::new();
        loop {
            if self.is_punct("[") || self.is_punct("{") {
                return Err(self.unsupported("destructuring declarations are not supported yet"));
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

    fn while_statement(&mut self) -> Result<Stmt, Error> {
        self.advance();
        self.expect_punct("(")?;
        let condition = self.expression()?;
        self.expect_punct(")")?;
        let body = self.loop_body()?;
        Ok(Stmt::While { condition, body })
    }

    fn loop_body(&mut self) -> Result<Vec<Stmt>, Error> {
        self.context.loops += 1;
        let body = self.substatement();
        self.context.loops -= 1;
        body
    }

    fn for_statement(&mut self) -> Result<Stmt, Error> {
        self.advance();
        if self.is_word("await") {
            return Err(self.unsupported("`for await` loops are not supported"));
        }
        self.expect_punct("(")?;
        self.for_rest()
    }

    fn for_rest(&mut self) -> Result<Stmt, Error> {
        let init = if self.eat_punct(";") {
            Vec::new()
        } else {
            let init = if self.is_word("let") || self.is_word("const") {
                flatten(self.declaration()?)
            } else if self.is_word("var") {
                return Err(
                    self.unsupported("`var` declarations are not supported; use `let` or `const`")
                );
            } else {
                vec![Stmt::Expr(self.expression()?)]
            };
            if self.is_word("of") || self.is_word("in") {
                return Err(self.unsupported("`for...in` and `for...of` loops are not supported"));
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

    fn jump_statement(&mut self, is_break: bool) -> Result<Stmt, Error> {
        let word = if is_break { "break" } else { "continue" };
        if self.context.loops == 0 {
            return Err(self.syntax(format!("`{word}` is only allowed inside a loop")));
        }
        self.advance();
        if matches!(self.token(), Token::Ident(_)) && !self.newline_before() {
            return Err(self.unsupported("labels are not supported"));
        }
        self.semicolon()?;
        Ok(if is_break {
            Stmt::Break
        } else {
            Stmt::Continue
        })
    }

    fn expression_statement(&mut self) -> Result<Stmt, Error> {
        if matches!(self.token(), Token::Ident(_)) && self.punct_at(self.pos + 1) == Some(":") {
            return Err(self.unsupported("labels are not supported"));
        }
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
        let expression = self.assignment()?;
        if self.is_punct(",") {
            return Err(self.unsupported("the comma operator is not supported"));
        }
        Ok(expression)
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
            && let Some(op) = self.punct_at(self.pos + 1).and_then(assignment_operator)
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
        let assign = match self.token() {
            Token::Punct(punct) => assignment_operator(punct),
            _ => None,
        };
        if let Some(op) = assign {
            let Expr::Member { object, key } = expression else {
                return Err(self.syntax("invalid assignment target"));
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
        if let Token::Punct(punct) = self.token()
            && UNSUPPORTED_ASSIGNMENT.contains(punct)
        {
            return Err(self.unsupported(format!("operator `{punct}` is not supported")));
        }
        Ok(expression)
    }

    fn conditional(&mut self) -> Result<Expr, Error> {
        let condition = self.logical_or()?;
        if !self.eat_punct("?") {
            return Ok(condition);
        }
        let then = self.assignment()?;
        self.expect_punct(":")?;
        let otherwise = self.assignment()?;
        Ok(Expr::Conditional {
            condition: Box::new(condition),
            then: Box::new(then),
            otherwise: Box::new(otherwise),
        })
    }

    fn logical_or(&mut self) -> Result<Expr, Error> {
        let mut left = self.logical_and()?;
        let mut levels = 0;
        while self.eat_punct("||") {
            let right = self.logical_and()?;
            self.enter()?;
            levels += 1;
            left = logical(LogicalOp::Or, left, right);
        }
        self.depth -= levels;
        Ok(left)
    }

    fn logical_and(&mut self) -> Result<Expr, Error> {
        let mut left = self.equality()?;
        let mut levels = 0;
        while self.eat_punct("&&") {
            let right = self.equality()?;
            self.enter()?;
            levels += 1;
            left = logical(LogicalOp::And, left, right);
        }
        self.depth -= levels;
        Ok(left)
    }

    fn equality(&mut self) -> Result<Expr, Error> {
        let mut left = self.relational()?;
        let mut levels = 0;
        loop {
            let op = if self.eat_punct("===") {
                BinaryOp::StrictEq
            } else if self.eat_punct("!==") {
                BinaryOp::StrictNe
            } else {
                break;
            };
            let right = self.relational()?;
            self.enter()?;
            levels += 1;
            left = binary(op, left, right);
        }
        self.depth -= levels;
        Ok(left)
    }

    fn relational(&mut self) -> Result<Expr, Error> {
        let mut left = self.additive()?;
        let mut levels = 0;
        loop {
            let op = match self.token() {
                Token::Punct("<") => CompareOp::Lt,
                Token::Punct(">") => CompareOp::Gt,
                Token::Punct("<=") => CompareOp::Le,
                Token::Punct(">=") => CompareOp::Ge,
                _ => break,
            };
            self.advance();
            let right = self.additive()?;
            self.enter()?;
            levels += 1;
            left = binary(BinaryOp::Compare(op), left, right);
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
        let mut left = self.unary()?;
        let mut levels = 0;
        loop {
            let op = match self.token() {
                Token::Punct("*") => ArithOp::Mul,
                Token::Punct("/") => ArithOp::Div,
                Token::Punct("%") => ArithOp::Rem,
                _ => break,
            };
            self.advance();
            let right = self.unary()?;
            self.enter()?;
            levels += 1;
            left = binary(BinaryOp::Arith(op), left, right);
        }
        // Any binary operator met here, at the tightest level, is one the
        // subset does not have.
        if let Some(op) = self.unsupported_operator() {
            return Err(self.unsupported(format!("operator `{op}` is not supported")));
        }
        self.depth -= levels;
        Ok(left)
    }

    fn unsupported_operator(&self) -> Option<String> {
        match self.token() {
            Token::Punct(punct) if UNSUPPORTED_BINARY.contains(punct) => Some((*punct).to_owned()),
            Token::Ident(word) if &**word == "in" || &**word == "instanceof" => {
                Some(word.to_string())
            }
            _ => None,
        }
    }

    fn unary(&mut self) -> Result<Expr, Error> {
        self.enter()?;
        let expression = self.unary_inner();
        self.leave();
        expression
    }

    fn unary_inner(&mut self) -> Result<Expr, Error> {
        let op = match self.token() {
            Token::Punct("!") => Some(UnaryOp::Not),
            Token::Punct("-") => Some(UnaryOp::Minus),
            Token::Punct("+") => Some(UnaryOp::Plus),
            Token::Ident(word) if &**word == "typeof" => Some(UnaryOp::Typeof),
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
            Token::Punct("~") => return Err(self.unsupported("operator `~` is not supported")),
            Token::Ident(word)
                if matches!(&**word, "void" | "delete" | "await" | "new" | "yield") =>
            {
                return Err(self.unsupported(format!("`{word}` is not supported")));
            }
            _ => {}
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Expr, Error> {
        let offset = self.offset();
        let mut expression = self.primary()?;
        // Each access and call nests one level, like a parenthesis.
        let mut accesses = 0;
        let result = self.accesses(&mut expression, &mut accesses);
        self.depth -= accesses;
        result?;
        if self.is_punct("?.") {
            return Err(self.unsupported("optional chaining is not supported yet"));
        }
        if (self.is_punct("++") || self.is_punct("--")) && !self.newline_before() {
            let increment = self.is_punct("++");
            self.advance();
            return self.update(expression, increment, false, offset);
        }
        Ok(expression)
    }

    /// Parses `.name`, `[key]` and `(arguments)` after `expression`.
    fn accesses(&mut self, expression: &mut Expr, accesses: &mut usize) -> Result<(), Error> {
        loop {
            let key = if self.eat_punct(".") {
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
                let key = self.expression()?;
                self.expect_punct("]")?;
                Key::Computed(Box::new(key))
            } else if self.is_punct("(") {
                self.advance();
                let args = self.arguments()?;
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
                    },
                    callee => Expr::CallValue {
                        callee: Box::new(callee),
                        args,
                        text,
                    },
                };
                continue;
            } else {
                return Ok(());
            };
            self.enter()?;
            *accesses += 1;
            let object = std::mem::replace(expression, Expr::Literal(Value::Undefined));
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
            if self.is_punct("...") {
                return Err(self.unsupported("spread arguments are not supported yet"));
            }
            args.push(self.assignment()?);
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
            if self.is_punct("...") {
                return Err(self.unsupported("spread elements are not supported yet"));
            }
            elements.push(self.assignment()?);
            if !self.eat_punct(",") {
                self.expect_punct("]")?;
                break;
            }
        }
        Ok(Expr::Array(elements))
    }

    fn object_literal(&mut self) -> Result<Expr, Error> {
        self.advance();
        let mut properties = Vec::new();
        while !self.eat_punct("}") {
            let offset = self.offset();
            let (key, identifier): (Arc<str>, bool) = match self.token().clone() {
                Token::Ident(name) => {
                    let accessor = matches!(&*name, "get" | "set" | "async")
                        && !matches!(self.punct_at(self.pos + 1), Some(":" | "," | "}" | "("));
                    if accessor {
                        return Err(self.unsupported(
                            "getters, setters and async methods are not supported yet",
                        ));
                    }
                    self.advance();
                    (Arc::from(name), true)
                }
                Token::String(text) => {
                    self.advance();
                    (Arc::from(text), false)
                }
                Token::Number(number) => {
                    self.advance();
                    (Arc::from(number_to_string(number)), false)
                }
                Token::Punct("[") => {
                    return Err(self.unsupported("computed property keys are not supported yet"));
                }
                Token::Punct("...") => {
                    return Err(self.unsupported("spread properties are not supported yet"));
                }
                Token::Punct("*") => {
                    return Err(self.unsupported("generator methods are not supported"));
                }
                _ => {
                    return Err(self.syntax(format!(
                        "expected a property name, found {}",
                        self.describe()
                    )));
                }
            };
            if heap::is_inherited_by_objects(&key) {
                return Err(self.error_at(
                    ErrorKind::Unsupported,
                    format!("`{key}` as a property name is not supported yet"),
                    offset,
                ));
            }
            let value = if self.eat_punct(":") {
                let value = self.assignment()?;
                self.name_function(&value, &key);
                value
            } else if self.is_punct("(") {
                Expr::Function(self.function_rest(
                    Arc::clone(&key),
                    FunctionKind::Method,
                    offset,
                )?)
            } else if identifier && !RESERVED.contains(&&*key) {
                // Shorthand `{name}` reads the variable `name`.
                self.identifier_expression(&key, offset)
            } else {
                return Err(self.syntax(format!("expected `:`, found {}", self.describe())));
            };
            properties.push((key, value));
            if !self.eat_punct(",") {
                self.expect_punct("}")?;
                break;
            }
        }
        Ok(Expr::Object(properties))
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
                    Err(self.unsupported("async functions are not supported yet"))
                }
                "new" | "class" | "super" | "import" | "yield" | "await" | "delete" | "void" => {
                    Err(self.unsupported(format!("`{word}` is not supported yet")))
                }
                _ if RESERVED.contains(&&*word) => {
                    Err(self.syntax(format!("unexpected keyword `{word}`")))
                }
                _ => {
                    if self.punct_at(self.pos + 1) == Some("=>") {
                        return Err(self.syntax("Malformed arrow function parameter list"));
                    }
                    self.advance();
                    Ok(self.identifier_expression(&word, offset))
                }
            },
        }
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
