// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Recursive-descent parser for the supported subset, with name resolution.
//!
//! Every construct outside the subset is rejected with
//! [`ErrorKind::Unsupported`] instead of being approximated. Two rules keep
//! resolution exact without a separate pass:
//!
//! - functions are declared at the top level only, and are collected before
//!   parsing so that a call may precede the declaration;
//! - a name that is used in a block before a `let` or `const` of the same
//!   name is declared in that block is rejected, since JavaScript would
//!   refer to the later declaration (its temporal dead zone).

use std::collections::HashMap;
use std::sync::Arc;

use crate::ast::{
    ArithOp, BinaryOp, CompareOp, Expr, FuncId, Function, Key, LocalId, LogicalOp, SCRIPT, Script,
    Stmt, UnaryOp,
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
    let mut parser = Parser {
        source,
        tokens,
        pos: 0,
        function_ids: HashMap::new(),
        functions: Vec::new(),
        context: Context::new(false),
        depth: 0,
    };
    parser.declare_functions()?;
    parser.script()
}

struct Binding {
    name: Box<str>,
    local: LocalId,
    constant: bool,
}

#[derive(Default)]
struct Scope {
    bindings: Vec<Binding>,
    /// Names looked up while this scope was open and not found in it.
    seen: Vec<Box<str>>,
}

/// The function being parsed.
struct Context {
    scopes: Vec<Scope>,
    locals: Vec<Box<str>>,
    constants: Vec<bool>,
    loops: usize,
    in_function: bool,
}

impl Context {
    fn new(in_function: bool) -> Self {
        Self {
            scopes: vec![Scope::default()],
            locals: Vec::new(),
            constants: Vec::new(),
            loops: 0,
            in_function,
        }
    }
}

struct Parser<'a> {
    source: &'a str,
    tokens: Vec<Lexed>,
    pos: usize,
    function_ids: HashMap<Box<str>, FuncId>,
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
        Stmt::Block(body) => body,
        stmt => vec![stmt],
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

    fn identifier(&mut self) -> Result<(Box<str>, usize), Error> {
        let offset = self.offset();
        match self.token() {
            Token::Ident(name) if !RESERVED.contains(&&**name) => {
                let name = name.clone();
                self.advance();
                Ok((name, offset))
            }
            _ => Err(self.syntax(format!("expected an identifier, found {}", self.describe()))),
        }
    }

    fn binding_name(&mut self) -> Result<(Box<str>, usize), Error> {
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

    fn declare(&mut self, name: Box<str>, constant: bool, offset: usize) -> Result<LocalId, Error> {
        let at_script_top = !self.context.in_function && self.context.scopes.len() == 1;
        let local = self.context.locals.len();
        let Some(scope) = self.context.scopes.last_mut() else {
            return Err(Error::new(ErrorKind::Internal, "no scope to declare in"));
        };
        if scope.bindings.iter().any(|binding| binding.name == name)
            || (at_script_top && self.function_ids.contains_key(&name))
        {
            return Err(Error::at(
                ErrorKind::Syntax,
                format!("`{name}` is already declared"),
                self.source,
                offset,
            ));
        }
        if scope.seen.contains(&name) {
            return Err(Error::at(
                ErrorKind::Unsupported,
                format!("`{name}` is used before its declaration"),
                self.source,
                offset,
            ));
        }
        scope.bindings.push(Binding {
            name: name.clone(),
            local,
            constant,
        });
        self.context.locals.push(name);
        self.context.constants.push(constant);
        Ok(local)
    }

    /// Finds the innermost binding of `name`, recording the lookup in every
    /// scope it passes through.
    fn lookup(&mut self, name: &str) -> Option<(LocalId, bool)> {
        for scope in self.context.scopes.iter_mut().rev() {
            if let Some(binding) = scope.bindings.iter().find(|binding| &*binding.name == name) {
                return Some((binding.local, binding.constant));
            }
            if !scope.seen.iter().any(|seen| &**seen == name) {
                scope.seen.push(name.into());
            }
        }
        None
    }

    /// Resolves the target of an assignment or of `++` and `--`.
    fn assignment_target(&mut self, name: &str, offset: usize) -> Result<LocalId, Error> {
        match self.lookup(name) {
            Some((local, false)) => Ok(local),
            Some((_, true)) => Err(self.error_at(
                ErrorKind::Unsupported,
                format!("`{name}` is a constant"),
                offset,
            )),
            None if self.function_ids.contains_key(name) => Err(self.error_at(
                ErrorKind::Unsupported,
                format!("cannot assign to function `{name}`"),
                offset,
            )),
            None => Err(self.error_at(
                ErrorKind::Unsupported,
                format!(
                    "`{name}` is not a local variable or parameter; globals are not supported yet"
                ),
                offset,
            )),
        }
    }

    // Script and functions.

    fn declare_functions(&mut self) -> Result<(), Error> {
        let mut depth = 0i64;
        let mut names = Vec::new();
        for (index, lexed) in self.tokens.iter().enumerate() {
            match &lexed.token {
                Token::Punct("{") => depth += 1,
                Token::Punct("}") => depth -= 1,
                Token::Ident(word) if depth == 0 && &**word == "function" => {
                    if let Some(Lexed {
                        token: Token::Ident(name),
                        offset,
                        ..
                    }) = self.tokens.get(index + 1)
                    {
                        names.push((name.clone(), *offset));
                    }
                }
                _ => {}
            }
        }
        for (name, offset) in names {
            if self.function_ids.contains_key(&name) {
                return Err(self.error_at(
                    ErrorKind::Unsupported,
                    format!("function `{name}` is declared twice"),
                    offset,
                ));
            }
            let id = self.function_ids.len() + 1;
            self.function_ids.insert(name, id);
        }
        self.functions = (0..=self.function_ids.len()).map(|_| None).collect();
        Ok(())
    }

    fn script(mut self) -> Result<Script, Error> {
        let mut body = Vec::new();
        while !self.at_eof() {
            if self.is_word("function") {
                self.function_declaration()?;
            } else {
                body.push(self.statement()?);
            }
        }
        let context = std::mem::replace(&mut self.context, Context::new(false));
        self.functions[SCRIPT] = Some(Function {
            name: "<script>".into(),
            params: 0,
            locals: context.locals,
            body,
        });
        let functions = self
            .functions
            .into_iter()
            .map(|function| {
                function.ok_or_else(|| {
                    Error::new(ErrorKind::Internal, "a declared function was not parsed")
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Script { functions })
    }

    fn function_declaration(&mut self) -> Result<(), Error> {
        self.advance();
        if self.is_punct("*") {
            return Err(self.unsupported("generator functions are not supported"));
        }
        let (name, _) = self.identifier()?;
        let Some(&id) = self.function_ids.get(&name) else {
            return Err(self.error(ErrorKind::Internal, "function was not collected"));
        };
        self.expect_punct("(")?;
        let outer = std::mem::replace(&mut self.context, Context::new(true));
        let result = self.function_rest();
        let context = std::mem::replace(&mut self.context, outer);
        let (params, body) = result?;
        self.functions[id] = Some(Function {
            name,
            params,
            locals: context.locals,
            body,
        });
        Ok(())
    }

    /// Parses the parameters after `(` and the body. Parameters and the
    /// top-level declarations of the body share one scope, as in JavaScript.
    fn function_rest(&mut self) -> Result<(usize, Vec<Stmt>), Error> {
        let mut params = 0;
        while !self.eat_punct(")") {
            if self.is_punct("...") {
                return Err(self.unsupported("rest parameters are not supported"));
            }
            let (name, offset) = self.binding_name()?;
            if self.is_punct("=") {
                return Err(self.unsupported("default parameter values are not supported"));
            }
            if self.context.locals.contains(&name) {
                return Err(self.error_at(
                    ErrorKind::Unsupported,
                    format!("parameter `{name}` is declared twice"),
                    offset,
                ));
            }
            self.declare(name, false, offset)?;
            params += 1;
            if !self.eat_punct(",") {
                self.expect_punct(")")?;
                break;
            }
        }
        self.expect_punct("{")?;
        let body = self.statements_until_brace()?;
        Ok((params, body))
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
            self.context.scopes.push(Scope::default());
            let body = self.statements_until_brace();
            self.context.scopes.pop();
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
            Some("function") => {
                Err(self
                    .unsupported("functions can only be declared at the top level of the script"))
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

    /// The body of a branch or a loop.
    fn substatement(&mut self) -> Result<Vec<Stmt>, Error> {
        if self.is_word("let") || self.is_word("const") {
            return Err(self.syntax(
                "a declaration cannot be the whole body of a branch or a loop; wrap it in `{}`",
            ));
        }
        Ok(flatten(self.statement()?))
    }

    fn declaration(&mut self) -> Result<Stmt, Error> {
        let constant = self.is_word("const");
        self.advance();
        let mut declared = Vec::new();
        loop {
            let (name, offset) = self.binding_name()?;
            let init = if self.eat_punct("=") {
                Some(self.assignment()?)
            } else {
                // `for (const x of ...)` is reported by the loop as
                // unsupported rather than as a syntax error.
                if constant && !self.is_word("of") && !self.is_word("in") {
                    return Err(self.syntax(format!("`const {name}` needs an initializer")));
                }
                None
            };
            // Declared after its initializer: `let x = x` reads the outer `x`
            // in the parser, which `declare` then rejects.
            let local = self.declare(name, constant, offset)?;
            declared.push(Stmt::Declare { local, init });
            if !self.eat_punct(",") {
                break;
            }
        }
        if declared.len() == 1
            && let Some(single) = declared.pop()
        {
            return Ok(single);
        }
        Ok(Stmt::Block(declared))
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
        self.context.scopes.push(Scope::default());
        let result = self.for_rest();
        self.context.scopes.pop();
        result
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
        if let Token::Ident(name) = self.token()
            && let Some(op) = self.punct_at(self.pos + 1).and_then(assignment_operator)
        {
            let name = name.clone();
            let offset = self.offset();
            if RESERVED.contains(&&*name) {
                return Err(self.syntax(format!("cannot assign to `{name}`")));
            }
            self.advance();
            self.advance();
            let value = self.assignment()?;
            let local = self.assignment_target(&name, offset)?;
            return Ok(Expr::Assign {
                local,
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
        // Each access nests one level, like a parenthesis.
        let mut accesses = 0;
        let result = self.accesses(&mut expression, &mut accesses);
        self.depth -= accesses;
        result?;
        if self.is_punct("?.") {
            return Err(self.unsupported("optional chaining is not supported yet"));
        }
        if self.is_punct("(") {
            return Err(self.unsupported(
                "calling a property or the result of an expression is not supported yet",
            ));
        }
        if (self.is_punct("++") || self.is_punct("--")) && !self.newline_before() {
            let increment = self.is_punct("++");
            self.advance();
            return self.update(expression, increment, false, offset);
        }
        Ok(expression)
    }

    /// Parses `.name` and `[key]` accesses after `expression`.
    fn accesses(&mut self, expression: &mut Expr, accesses: &mut usize) -> Result<(), Error> {
        loop {
            let key = if self.eat_punct(".") {
                let name = match self.token() {
                    // Any identifier name, keywords included: `o.if`.
                    Token::Ident(name) => Arc::from(&**name),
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

    /// `++target`, `target++` and their `--` forms.
    fn update(
        &mut self,
        target: Expr,
        increment: bool,
        prefix: bool,
        offset: usize,
    ) -> Result<Expr, Error> {
        match target {
            Expr::Local(local) => {
                if self.context.constants.get(local).copied().unwrap_or(false) {
                    return Err(self.error_at(
                        ErrorKind::Unsupported,
                        "cannot update a constant",
                        offset,
                    ));
                }
                Ok(Expr::Update {
                    local,
                    increment,
                    prefix,
                })
            }
            Expr::Member { object, key } => Ok(Expr::UpdateMember {
                object,
                key,
                increment,
                prefix,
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
                self.assignment()?
            } else if self.is_punct("(") {
                return Err(self.unsupported("methods are not supported yet"));
            } else if identifier && !RESERVED.contains(&&*key) {
                // Shorthand `{name}` reads the variable `name`.
                self.identifier_expression(&key, offset)?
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
                self.advance();
                let expression = self.expression()?;
                self.expect_punct(")")?;
                if self.is_punct("=>") {
                    return Err(self.unsupported("arrow functions are not supported"));
                }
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
                "function" => Err(self.unsupported("function expressions are not supported")),
                "this" | "new" | "class" | "super" | "import" | "yield" | "await" | "delete"
                | "void" => Err(self.unsupported(format!("`{word}` is not supported"))),
                _ if RESERVED.contains(&&*word) => {
                    Err(self.syntax(format!("unexpected keyword `{word}`")))
                }
                _ => {
                    self.advance();
                    if self.is_punct("=>") {
                        return Err(self.unsupported("arrow functions are not supported"));
                    }
                    self.identifier_expression(&word, offset)
                }
            },
        }
    }

    fn identifier_expression(&mut self, name: &str, offset: usize) -> Result<Expr, Error> {
        if self.is_punct("(") {
            return self.call(name, offset);
        }
        if let Some((local, _)) = self.lookup(name) {
            return Ok(Expr::Local(local));
        }
        match name {
            "undefined" => Ok(Expr::Literal(Value::Undefined)),
            "NaN" => Ok(Expr::Literal(Value::Number(f64::NAN))),
            "Infinity" => Ok(Expr::Literal(Value::Number(f64::INFINITY))),
            _ if self.function_ids.contains_key(name) => Err(self.error_at(
                ErrorKind::Unsupported,
                format!("function `{name}` can only be called directly"),
                offset,
            )),
            _ => Err(self.error_at(
                ErrorKind::Unsupported,
                format!(
                    "`{name}` is not a local variable or parameter; globals are not supported yet"
                ),
                offset,
            )),
        }
    }

    fn call(&mut self, name: &str, offset: usize) -> Result<Expr, Error> {
        if self.lookup(name).is_some() {
            return Err(self.error_at(
                ErrorKind::Unsupported,
                "only declared functions can be called, not variables",
                offset,
            ));
        }
        let Some(&callee) = self.function_ids.get(name) else {
            return Err(self.error_at(
                ErrorKind::Unsupported,
                format!("`{name}` is not a declared function; globals are not supported yet"),
                offset,
            ));
        };
        self.advance();
        let mut args = Vec::new();
        while !self.eat_punct(")") {
            if self.is_punct("...") {
                return Err(self.unsupported("spread arguments are not supported"));
            }
            args.push(self.assignment()?);
            if !self.eat_punct(",") {
                self.expect_punct(")")?;
                break;
            }
        }
        Ok(Expr::Call { callee, args })
    }
}
