// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Splits source text into tokens.
//!
//! The subset has no regular expression literals, so `/` is always division
//! and the whole source can be tokenized before parsing.

use crate::number::{is_js_whitespace, parse_digits};
use crate::{Error, ErrorKind};

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Token {
    Number(f64),
    String(Box<str>),
    /// A string literal with a lone surrogate, written with `\u` escapes:
    /// its UTF-16 code units.
    IllFormedString(Box<[u16]>),
    /// An identifier or a keyword; the parser tells them apart.
    Ident(Box<str>),
    Punct(&'static str),
    /// A piece of a template literal, cooked: `head` when it starts at the
    /// backquote, `tail` when it ends at one; in between, a `${...}`.
    Template {
        cooked: Cooked,
        head: bool,
        tail: bool,
    },
    /// A regular expression literal, as written between its slashes, and
    /// its flags.
    RegExp {
        pattern: Box<str>,
        flags: Box<str>,
    },
    Eof,
}

/// The text of a string literal or of a piece of a template, after its
/// escapes: UTF-8, or the UTF-16 code units of a text with a lone
/// surrogate, which UTF-8 cannot hold.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Cooked {
    Text(Box<str>),
    Units(Box<[u16]>),
}

impl Cooked {
    pub(crate) fn is_empty(&self) -> bool {
        matches!(self, Self::Text(text) if text.is_empty())
    }

    /// The string, as a constant of the program.
    pub(crate) fn value(&self) -> crate::Value {
        match self {
            Self::Text(text) => crate::Value::String(std::sync::Arc::from(&**text)),
            Self::Units(units) => crate::Value::IllFormedString(std::sync::Arc::from(&**units)),
        }
    }
}

/// The text of a literal being read: UTF-8 until an escape writes a
/// surrogate, UTF-16 code units from then on. Two escapes may write the
/// two halves of a pair, so the units are checked once, at the end.
enum Buffer {
    Text(String),
    Units(Vec<u16>),
}

impl Buffer {
    fn push(&mut self, ch: char) {
        match self {
            Self::Text(text) => text.push(ch),
            Self::Units(units) => units.extend_from_slice(ch.encode_utf16(&mut [0; 2])),
        }
    }

    fn push_surrogate(&mut self, unit: u16) {
        if let Self::Text(text) = self {
            *self = Self::Units(text.encode_utf16().collect());
        }
        if let Self::Units(units) = self {
            units.push(unit);
        }
    }

    fn finish(self) -> Cooked {
        match self {
            Self::Text(text) => Cooked::Text(text.into()),
            Self::Units(units) => match String::from_utf16(&units) {
                Ok(text) => Cooked::Text(text.into()),
                Err(_) => Cooked::Units(units.into()),
            },
        }
    }
}

/// A token with its byte offsets and whether a line break precedes it, which
/// automatic semicolon insertion needs.
#[derive(Clone, Debug)]
pub(crate) struct Lexed {
    pub(crate) token: Token,
    pub(crate) offset: usize,
    /// The offset just past the token.
    pub(crate) end: usize,
    pub(crate) newline_before: bool,
}

/// Every JavaScript punctuator, longest first so that the first match wins.
/// The parser rejects the ones outside the subset with a clear message.
const PUNCTUATORS: &[&str] = &[
    ">>>=", "...", "===", "!==", "**=", "<<=", ">>=", ">>>", "&&=", "||=", "??=", "=>", "==", "!=",
    "<=", ">=", "&&", "||", "??", "?.", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=",
    "**", "<<", ">>", "{", "}", "(", ")", "[", "]", ";", ",", "<", ">", "+", "-", "*", "/", "%",
    "=", "!", "?", ":", ".", "&", "|", "^", "~", "@", "#",
];

pub(crate) fn tokenize(source: &str) -> Result<Vec<Lexed>, Error> {
    let mut lexer = Lexer {
        source,
        pos: 0,
        newline: false,
        tokens: Vec::new(),
        braces: 0,
        substitutions: Vec::new(),
        parens: Vec::new(),
        blocks: Vec::new(),
        closer_starts_expression: false,
    };
    lexer.run()?;
    Ok(lexer.tokens)
}

fn is_line_terminator(ch: char) -> bool {
    matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// A character that may start an identifier: ASCII letters, `$`, `_`, and
/// the letters of Unicode. JavaScript's `ID_Start` differs from Unicode's
/// letters only in characters scripts do not use in names.
fn is_identifier_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '$' || ch == '_' || (!ch.is_ascii() && ch.is_alphabetic())
}

fn is_identifier_part(ch: char) -> bool {
    is_identifier_start(ch)
        || ch.is_ascii_digit()
        || (!ch.is_ascii() && ch.is_alphanumeric())
        || matches!(ch, '\u{200C}' | '\u{200D}')
        || is_combining_mark(ch)
}

/// The combining marks scripts write in names, by their main blocks.
fn is_combining_mark(ch: char) -> bool {
    matches!(
        ch,
        '\u{0300}'..='\u{036F}'
            | '\u{0483}'..='\u{0487}'
            | '\u{0591}'..='\u{05BD}'
            | '\u{0610}'..='\u{061A}'
            | '\u{064B}'..='\u{065F}'
            | '\u{0900}'..='\u{0903}'
            | '\u{093A}'..='\u{094F}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{20D0}'..='\u{20FF}'
            | '\u{FE20}'..='\u{FE2F}'
    )
}

/// What the lexer refuses rather than guesses: Unicode escapes in names,
/// and characters outside ASCII it cannot classify.
/// The words whose meaning may depend on being written without escapes:
/// the reserved words, and those that are keywords in some places only. A
/// name written with escapes that spells one is refused.
const KEYWORD_LIKE: &[&str] = &[
    "as",
    "async",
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
    "from",
    "function",
    "get",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "meta",
    "new",
    "null",
    "of",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "set",
    "static",
    "super",
    "switch",
    "target",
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

fn is_unsupported_identifier_char(ch: char) -> bool {
    ch == '\\' || (!ch.is_ascii() && !ch.is_whitespace() && !is_identifier_part(ch))
}

fn radix_of(prefix: u8) -> Option<u32> {
    match prefix {
        b'x' | b'X' => Some(16),
        b'o' | b'O' => Some(8),
        b'b' | b'B' => Some(2),
        _ => None,
    }
}

struct Lexer<'a> {
    source: &'a str,
    pos: usize,
    newline: bool,
    tokens: Vec<Lexed>,
    /// Braces open outside template literals.
    braces: usize,
    /// For each `${` open, the brace depth at which its `}` closes it.
    substitutions: Vec<usize>,
    /// For each `(` open, whether it follows `if`, `while`, `for` or
    /// `with`: a statement, so an expression, may follow its `)`.
    parens: Vec<bool>,
    /// For each `{` open, whether it opens a block rather than an object
    /// literal: a statement, so an expression, may follow its `}`.
    blocks: Vec<bool>,
    /// Whether the last `)` or `}` closed one of those.
    closer_starts_expression: bool,
}

impl Lexer<'_> {
    fn peek(&self) -> Option<char> {
        self.source[self.pos..].chars().next()
    }

    fn peek_second(&self) -> Option<char> {
        self.source[self.pos..].chars().nth(1)
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn error(&self, kind: ErrorKind, message: impl Into<String>, offset: usize) -> Error {
        Error::at(kind, message, self.source, offset)
    }

    fn run(&mut self) -> Result<(), Error> {
        loop {
            self.skip_trivia()?;
            let start = self.pos;
            let Some(ch) = self.peek() else {
                self.push(Token::Eof, start);
                return Ok(());
            };
            let starts_number = ch.is_ascii_digit()
                || (ch == '.' && self.peek_second().is_some_and(|next| next.is_ascii_digit()));
            let token = if starts_number {
                self.number(start)?
            } else if ch == '"' || ch == '\'' {
                self.string(ch, start)?
            } else if is_identifier_start(ch)
                || (ch == '\\' && self.source[start + 1..].starts_with('u'))
            {
                self.identifier(start)?
            } else if ch == '`' {
                self.pos += 1;
                self.template(start, true)?
            } else if ch == '}' && self.substitutions.last() == Some(&self.braces) {
                self.substitutions.pop();
                self.pos += 1;
                self.template(start, false)?
            } else if ch == '/' && self.expression_expected() {
                self.regexp(start)?
            } else if is_unsupported_identifier_char(ch) {
                return Err(self.error(
                    ErrorKind::Unsupported,
                    "Unicode escapes and this character are not supported in names yet",
                    start,
                ));
            } else {
                self.punctuator(ch, start)?
            };
            self.push(token, start);
        }
    }

    fn push(&mut self, token: Token, offset: usize) {
        self.tokens.push(Lexed {
            token,
            offset,
            end: self.pos,
            newline_before: self.newline,
        });
        self.newline = false;
    }

    fn skip_trivia(&mut self) -> Result<(), Error> {
        loop {
            let Some(ch) = self.peek() else {
                return Ok(());
            };
            if is_line_terminator(ch) {
                self.newline = true;
                self.pos += ch.len_utf8();
            } else if is_js_whitespace(ch) {
                self.pos += ch.len_utf8();
            } else if ch == '/' && self.peek_second() == Some('/') {
                while let Some(next) = self.peek() {
                    if is_line_terminator(next) {
                        break;
                    }
                    self.pos += next.len_utf8();
                }
            } else if ch == '/' && self.peek_second() == Some('*') {
                let start = self.pos;
                self.pos += 2;
                loop {
                    match self.bump() {
                        None => {
                            return Err(self.error(
                                ErrorKind::Syntax,
                                "unterminated comment",
                                start,
                            ));
                        }
                        Some('*') if self.peek() == Some('/') => {
                            self.pos += 1;
                            break;
                        }
                        Some(next) if is_line_terminator(next) => self.newline = true,
                        Some(_) => {}
                    }
                }
            } else {
                return Ok(());
            }
        }
    }

    fn identifier(&mut self, start: usize) -> Result<Token, Error> {
        let mut decoded = String::new();
        let mut escaped = false;
        loop {
            match self.peek() {
                Some('\\') => {
                    let first = self.pos == start;
                    let ch = self.identifier_escape(start)?;
                    let valid = if first {
                        is_identifier_start(ch)
                    } else {
                        is_identifier_part(ch)
                    };
                    if !valid {
                        return Err(self.error(
                            ErrorKind::Syntax,
                            "Invalid or unexpected token",
                            start,
                        ));
                    }
                    decoded.push(ch);
                    escaped = true;
                }
                Some(ch) if is_identifier_part(ch) => {
                    decoded.push(ch);
                    self.pos += ch.len_utf8();
                }
                _ => break,
            }
        }
        if self.peek().is_some_and(is_unsupported_identifier_char) {
            return Err(self.error(
                ErrorKind::Unsupported,
                "this character is not supported in names yet",
                start,
            ));
        }
        if escaped && KEYWORD_LIKE.contains(&decoded.as_str()) {
            return Err(self.error(
                ErrorKind::Unsupported,
                "a keyword written with escapes is not supported yet",
                start,
            ));
        }
        Ok(Token::Ident(decoded.into()))
    }

    /// `\uXXXX` or `\u{X...}` in a name, at the backslash: the character.
    fn identifier_escape(&mut self, start: usize) -> Result<char, Error> {
        let invalid =
            |lexer: &Self| lexer.error(ErrorKind::Syntax, "Invalid Unicode escape sequence", start);
        let rest = &self.source[self.pos..];
        let Some(rest) = rest.strip_prefix("\\u") else {
            return Err(self.error(ErrorKind::Syntax, "Invalid or unexpected token", start));
        };
        let (digits, length, braced) = if let Some(braced) = rest.strip_prefix('{') {
            let Some(end) = braced.find('}') else {
                return Err(invalid(self));
            };
            (&braced[..end], 2 + 1 + end + 1, true)
        } else {
            let digits = rest.get(..4).unwrap_or("");
            (digits, 2 + 4, false)
        };
        if digits.is_empty()
            || !digits.bytes().all(|byte| byte.is_ascii_hexdigit())
            || (!braced && digits.len() != 4)
        {
            return Err(invalid(self));
        }
        // Leading zeros aside, past six digits is past `U+10FFFF`.
        let value = u32::from_str_radix(digits.trim_start_matches('0'), 16)
            .ok()
            .or(if digits.trim_start_matches('0').is_empty() {
                Some(0)
            } else {
                None
            });
        let Some(value) = value.filter(|&value| value <= 0x10FFFF) else {
            return Err(self.error(ErrorKind::Syntax, "Undefined Unicode code-point", start));
        };
        // A surrogate is no character of a name.
        let Some(ch) = char::from_u32(value) else {
            return Err(self.error(ErrorKind::Syntax, "Invalid or unexpected token", start));
        };
        self.pos += length;
        Ok(ch)
    }

    fn number(&mut self, start: usize) -> Result<Token, Error> {
        let bytes = self.source.as_bytes();
        if bytes[start] == b'0'
            && let Some(radix) = bytes.get(start + 1).and_then(|&prefix| radix_of(prefix))
        {
            self.pos += 2;
            let digits_start = self.pos;
            while self
                .peek()
                .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            {
                self.pos += 1;
            }
            let digits = &self.source[digits_start..self.pos];
            if digits.contains('_') {
                return Err(self.unsupported_separator(start));
            }
            if digits.ends_with('n') {
                return Err(self.unsupported_bigint(start));
            }
            return parse_digits(digits, radix)
                .map(Token::Number)
                .ok_or_else(|| self.error(ErrorKind::Syntax, "invalid number", start));
        }
        if bytes[start] == b'0' && bytes.get(start + 1).is_some_and(u8::is_ascii_digit) {
            return Err(self.error(
                ErrorKind::Unsupported,
                "legacy octal literals are not supported",
                start,
            ));
        }

        self.skip_digits();
        if self.peek() == Some('.') {
            self.pos += 1;
            self.skip_digits();
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some('+' | '-')) {
                self.pos += 1;
            }
            if !self.peek().is_some_and(|ch| ch.is_ascii_digit()) {
                return Err(self.error(ErrorKind::Syntax, "invalid number", start));
            }
            self.skip_digits();
        }
        match self.peek() {
            Some('_') => return Err(self.unsupported_separator(start)),
            Some('n') => return Err(self.unsupported_bigint(start)),
            Some(ch) if is_identifier_part(ch) => {
                return Err(self.error(
                    ErrorKind::Syntax,
                    "an identifier cannot start right after a number",
                    start,
                ));
            }
            _ => {}
        }
        self.source[start..self.pos]
            .parse()
            .map(Token::Number)
            .map_err(|_| self.error(ErrorKind::Syntax, "invalid number", start))
    }

    fn skip_digits(&mut self) {
        while self.peek().is_some_and(|ch| ch.is_ascii_digit()) {
            self.pos += 1;
        }
    }

    fn unsupported_separator(&self, start: usize) -> Error {
        self.error(
            ErrorKind::Unsupported,
            "numeric separators are not supported",
            start,
        )
    }

    fn unsupported_bigint(&self, start: usize) -> Error {
        self.error(ErrorKind::Unsupported, "BigInt is not supported", start)
    }

    fn string(&mut self, quote: char, start: usize) -> Result<Token, Error> {
        self.pos += 1;
        let mut text = Buffer::Text(String::new());
        loop {
            match self.bump() {
                None | Some('\n' | '\r') => {
                    return Err(self.error(ErrorKind::Syntax, "unterminated string", start));
                }
                Some('\\') => self.escape(&mut text, start)?,
                Some(ch) if ch == quote => break,
                Some(ch) => text.push(ch),
            }
        }
        Ok(match text.finish() {
            Cooked::Text(text) => Token::String(text),
            Cooked::Units(units) => Token::IllFormedString(units),
        })
    }

    fn escape(&mut self, text: &mut Buffer, start: usize) -> Result<(), Error> {
        let escape = self.pos - 1;
        let Some(ch) = self.bump() else {
            return Err(self.error(ErrorKind::Syntax, "unterminated string", start));
        };
        match ch {
            'n' => text.push('\n'),
            't' => text.push('\t'),
            'r' => text.push('\r'),
            'b' => text.push('\u{8}'),
            'f' => text.push('\u{c}'),
            'v' => text.push('\u{b}'),
            '0' if !self.peek().is_some_and(|next| next.is_ascii_digit()) => text.push('\0'),
            '0'..='9' => {
                return Err(self.error(
                    ErrorKind::Unsupported,
                    "legacy octal escapes are not supported",
                    escape,
                ));
            }
            'x' => {
                let code = self
                    .hex_digits(2)
                    .ok_or_else(|| self.error(ErrorKind::Syntax, "invalid `\\x` escape", escape))?;
                text.push(self.code_point(code, escape)?);
            }
            // A surrogate is a code unit of its own: with the escape that
            // follows, it may make a pair, or stay alone.
            'u' => match self.unicode_escape(escape)? {
                unit @ 0xd800..=0xdfff => text.push_surrogate(unit as u16),
                code => text.push(self.code_point(code, escape)?),
            },
            // A backslash before a line break continues the string.
            '\r' => {
                if self.peek() == Some('\n') {
                    self.pos += 1;
                }
            }
            '\n' | '\u{2028}' | '\u{2029}' => {}
            other => text.push(other),
        }
        Ok(())
    }

    /// Reads the code unit or code point after `\u`.
    fn unicode_escape(&mut self, escape: usize) -> Result<u32, Error> {
        let invalid = |lexer: &Self| lexer.error(ErrorKind::Syntax, "invalid `\\u` escape", escape);
        if self.peek() != Some('{') {
            return self.hex_digits(4).ok_or_else(|| invalid(self));
        }
        self.pos += 1;
        let mut value: u32 = 0;
        let mut digits = 0;
        while let Some(digit) = self.peek().and_then(|ch| ch.to_digit(16)) {
            self.pos += 1;
            digits += 1;
            value = value * 16 + digit;
            if value > 0x10_ffff {
                return Err(invalid(self));
            }
        }
        if digits == 0 || self.bump() != Some('}') {
            return Err(invalid(self));
        }
        Ok(value)
    }

    fn code_point(&self, code: u32, escape: usize) -> Result<char, Error> {
        char::from_u32(code)
            .ok_or_else(|| self.error(ErrorKind::Syntax, "invalid character escape", escape))
    }

    fn hex_digits(&mut self, count: usize) -> Option<u32> {
        let mut value = 0;
        for _ in 0..count {
            let digit = self.peek()?.to_digit(16)?;
            self.pos += 1;
            value = value * 16 + digit;
        }
        Some(value)
    }

    /// The cooked text of a template piece, after its backquote or `}`,
    /// through the next backquote or `${`.
    fn template(&mut self, start: usize, head: bool) -> Result<Token, Error> {
        let mut text = Buffer::Text(String::new());
        loop {
            match self.bump() {
                None => {
                    return Err(self.error(ErrorKind::Syntax, "unterminated template", start));
                }
                Some('`') => {
                    return Ok(Token::Template {
                        cooked: text.finish(),
                        head,
                        tail: true,
                    });
                }
                Some('$') if self.peek() == Some('{') => {
                    self.pos += 1;
                    self.substitutions.push(self.braces);
                    return Ok(Token::Template {
                        cooked: text.finish(),
                        head,
                        tail: false,
                    });
                }
                Some('\\') => self.escape(&mut text, start)?,
                // Line breaks are kept, `\r\n` and `\r` as `\n`.
                Some('\r') => {
                    if self.peek() == Some('\n') {
                        self.pos += 1;
                    }
                    text.push('\n');
                }
                Some(ch) => text.push(ch),
            }
        }
    }

    /// Whether an expression may start here, where a `/` starts a regular
    /// expression rather than a division. JavaScript decides it by the
    /// grammar; the previous token decides it here, and for `)` and `}`
    /// what they closed. The rare cases told wrong (a `}` that ends a
    /// `case` block, an object literal after a label) are refused by the
    /// parser as syntax errors rather than misread.
    fn expression_expected(&self) -> bool {
        let Some(last) = self.tokens.last() else {
            return true;
        };
        match &last.token {
            Token::Number(_)
            | Token::String(_)
            | Token::IllFormedString(_)
            | Token::RegExp { .. } => false,
            Token::Template { tail, .. } => !tail,
            // After `.` or `?.` a keyword is a property name.
            Token::Ident(_) if self.after_dot(1) => false,
            Token::Ident(word) => matches!(
                &**word,
                "return"
                    | "typeof"
                    | "instanceof"
                    | "in"
                    | "new"
                    | "delete"
                    | "void"
                    | "throw"
                    | "case"
                    | "do"
                    | "else"
                    | "yield"
                    | "await"
            ),
            Token::Punct(")" | "}") => self.closer_starts_expression,
            Token::Punct("]" | "++" | "--") => false,
            Token::Punct(_) | Token::Eof => true,
        }
    }

    /// Whether the token `back` places from the end follows `.` or `?.`.
    fn after_dot(&self, back: usize) -> bool {
        self.tokens.len() > back
            && matches!(
                self.tokens[self.tokens.len() - back - 1].token,
                Token::Punct("." | "?.")
            )
    }

    /// Whether a `{` here opens a block: after a statement's head or end,
    /// an arrow or a keyword such as `else`; an object literal after any
    /// other punctuator or after a keyword that takes an expression.
    fn opens_block(&self) -> bool {
        match self.tokens.last().map(|last| &last.token) {
            None => true,
            Some(Token::Punct(punct)) => matches!(*punct, ")" | "]" | "}" | ";" | "{" | "=>"),
            Some(Token::Ident(_)) => !self.expression_expected(),
            Some(_) => false,
        }
    }

    /// A regular expression literal: its body up to the `/` that is not
    /// escaped or in a class, then its flags. Its pattern is checked by
    /// the parser.
    fn regexp(&mut self, start: usize) -> Result<Token, Error> {
        self.pos += 1;
        let body = self.pos;
        let mut class = false;
        loop {
            match self.bump() {
                None => {
                    return Err(self.error(
                        ErrorKind::Syntax,
                        "Invalid regular expression: missing /",
                        start,
                    ));
                }
                Some(ch) if is_line_terminator(ch) => {
                    return Err(self.error(
                        ErrorKind::Syntax,
                        "Invalid regular expression: missing /",
                        start,
                    ));
                }
                Some('\\') => match self.bump() {
                    Some(next) if !is_line_terminator(next) => {}
                    _ => {
                        return Err(self.error(
                            ErrorKind::Syntax,
                            "Invalid regular expression: missing /",
                            start,
                        ));
                    }
                },
                Some('[') => class = true,
                Some(']') => class = false,
                Some('/') if !class => break,
                Some(_) => {}
            }
        }
        let pattern = Box::from(&self.source[body..self.pos - 1]);
        let flags = self.pos;
        while let Some(ch) = self.peek().filter(|ch| is_identifier_part(*ch)) {
            self.pos += ch.len_utf8();
        }
        if self
            .peek()
            .is_some_and(|ch| ch == '\\' || is_unsupported_identifier_char(ch))
        {
            return Err(self.error(ErrorKind::Syntax, "Invalid regular expression flags", start));
        }
        Ok(Token::RegExp {
            pattern,
            flags: Box::from(&self.source[flags..self.pos]),
        })
    }

    fn punctuator(&mut self, ch: char, start: usize) -> Result<Token, Error> {
        let rest = &self.source[self.pos..];
        for &punct in PUNCTUATORS {
            if !rest.starts_with(punct) {
                continue;
            }
            // `?.5` is a conditional followed by a number, not optional
            // chaining.
            if punct == "?." && rest[2..].starts_with(|next: char| next.is_ascii_digit()) {
                continue;
            }
            match punct {
                "{" => {
                    let block = self.opens_block();
                    self.blocks.push(block);
                    self.braces += 1;
                }
                "}" => {
                    self.closer_starts_expression = self.blocks.pop().unwrap_or(true);
                    self.braces = self.braces.saturating_sub(1);
                }
                "(" => {
                    let head = !self.after_dot(1)
                        && matches!(
                            self.tokens.last().map(|last| &last.token),
                            Some(Token::Ident(word)) if matches!(&**word, "if" | "while" | "for" | "with")
                        );
                    self.parens.push(head);
                }
                ")" => self.closer_starts_expression = self.parens.pop().unwrap_or(false),
                _ => {}
            }
            self.pos += punct.len();
            return Ok(Token::Punct(punct));
        }
        if ch == '#' {
            return Err(self.error(
                ErrorKind::Unsupported,
                "private names (`#x`) are not supported yet",
                start,
            ));
        }
        Err(self.error(
            ErrorKind::Syntax,
            format!("unexpected character `{ch}`"),
            start,
        ))
    }
}
