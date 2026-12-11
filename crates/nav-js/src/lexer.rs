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
    /// An identifier or a keyword; the parser tells them apart.
    Ident(Box<str>),
    Punct(&'static str),
    /// A piece of a template literal, cooked: `head` when it starts at the
    /// backquote, `tail` when it ends at one; in between, a `${...}`.
    Template {
        cooked: Box<str>,
        head: bool,
        tail: bool,
    },
    Eof,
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
    };
    lexer.run()?;
    Ok(lexer.tokens)
}

fn is_line_terminator(ch: char) -> bool {
    matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn is_identifier_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '$' || ch == '_'
}

fn is_identifier_part(ch: char) -> bool {
    is_identifier_start(ch) || ch.is_ascii_digit()
}

/// Identifiers are ASCII only: telling Unicode identifier characters apart
/// exactly needs tables the crate does not carry.
fn is_unsupported_identifier_char(ch: char) -> bool {
    ch == '\\' || (!ch.is_ascii() && ch.is_alphanumeric())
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
            } else if is_identifier_start(ch) {
                self.identifier(start)?
            } else if ch == '`' {
                self.pos += 1;
                self.template(start, true)?
            } else if ch == '}' && self.substitutions.last() == Some(&self.braces) {
                self.substitutions.pop();
                self.pos += 1;
                self.template(start, false)?
            } else if is_unsupported_identifier_char(ch) {
                return Err(self.error(
                    ErrorKind::Unsupported,
                    "only ASCII identifiers are supported",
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
        while self.peek().is_some_and(is_identifier_part) {
            self.pos += 1;
        }
        if self.peek().is_some_and(is_unsupported_identifier_char) {
            return Err(self.error(
                ErrorKind::Unsupported,
                "only ASCII identifiers are supported",
                start,
            ));
        }
        Ok(Token::Ident(self.source[start..self.pos].into()))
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
        let mut text = String::new();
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
        Ok(Token::String(text.into()))
    }

    fn escape(&mut self, text: &mut String, start: usize) -> Result<(), Error> {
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
            'u' => {
                let unit = self.unicode_escape(escape)?;
                text.push(self.surrogate_pair(unit, escape)?);
            }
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

    /// Combines a high surrogate with the `\u` escape that must follow it.
    /// Strings are stored as UTF-8, so a lone surrogate cannot be kept.
    fn surrogate_pair(&mut self, unit: u32, escape: usize) -> Result<char, Error> {
        let lone = |lexer: &Self| {
            lexer.error(
                ErrorKind::Unsupported,
                "lone surrogates are not supported",
                escape,
            )
        };
        if (0xdc00..=0xdfff).contains(&unit) {
            return Err(lone(self));
        }
        if !(0xd800..=0xdbff).contains(&unit) {
            return self.code_point(unit, escape);
        }
        if self.peek() != Some('\\') || self.peek_second() != Some('u') {
            return Err(lone(self));
        }
        self.pos += 2;
        let low = self.unicode_escape(escape)?;
        if !(0xdc00..=0xdfff).contains(&low) {
            return Err(lone(self));
        }
        self.code_point(0x10000 + ((unit - 0xd800) << 10) + (low - 0xdc00), escape)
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
        let mut text = String::new();
        loop {
            match self.bump() {
                None => {
                    return Err(self.error(ErrorKind::Syntax, "unterminated template", start));
                }
                Some('`') => {
                    return Ok(Token::Template {
                        cooked: text.into(),
                        head,
                        tail: true,
                    });
                }
                Some('$') if self.peek() == Some('{') => {
                    self.pos += 1;
                    self.substitutions.push(self.braces);
                    return Ok(Token::Template {
                        cooked: text.into(),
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
            self.pos += punct.len();
            match punct {
                "{" => self.braces += 1,
                "}" => self.braces = self.braces.saturating_sub(1),
                _ => {}
            }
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
