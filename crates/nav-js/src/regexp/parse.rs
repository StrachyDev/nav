// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The parser of patterns.
//!
//! It follows V8's `regexp-parser.cc` step by step rather than the grammar
//! of the standard, so that it accepts the same patterns, with the syntax of
//! Annex B outside `u`, and reports the same first error in the same words.
//! Like V8, it keeps the groups being parsed on a stack instead of
//! recursing.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use super::Flags;
use super::charset::{self, CharSet, MAX_POINT, MAX_UNIT};
use crate::{Error, ErrorKind};

/// The most capture groups V8 accepts.
pub(super) const MAX_CAPTURES: usize = 32_767;
/// Deepest nesting of groups: deeper patterns hit a limit, as the
/// compilation recurses over them.
const MAX_NESTING: usize = 1_000;
/// V8's infinity for the bounds of quantifiers: larger numbers clamp to it,
/// and a maximum of it is unbounded.
pub(super) const INFINITY: u32 = i32::MAX as u32;
/// What [`Parser::current`] returns past the end of the pattern.
const END: u32 = u32::MAX;

/// The flags that modifiers such as `(?i:…)` change for part of a pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Modes {
    pub(super) ignore_case: bool,
    pub(super) multiline: bool,
    pub(super) dot_all: bool,
}

/// What a backreference refers to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Target {
    Index(usize),
    /// Every group of that name: with duplicate names, the one that took
    /// part in the match.
    Name(Arc<str>),
}

/// A parsed pattern. Characters are code units without `u` and code points
/// with it; the flags each part depends on are resolved into its node.
#[derive(Clone, Debug)]
pub(super) enum Node {
    Empty,
    Char {
        c: u32,
        fold: bool,
    },
    Class {
        set: CharSet,
        negate: bool,
        fold: bool,
    },
    /// `^`.
    Start {
        multiline: bool,
    },
    /// `$`.
    End {
        multiline: bool,
    },
    /// `\b` and `\B`; `unicode_fold` adds `ſ` and the Kelvin sign to the
    /// word characters, as `u` with `i` does.
    Boundary {
        negate: bool,
        unicode_fold: bool,
    },
    Capture {
        index: usize,
        body: Box<Node>,
    },
    Look {
        behind: bool,
        negate: bool,
        body: Box<Node>,
    },
    BackRef {
        target: Target,
        fold: bool,
    },
    /// A quantifier; `first..=last` are the capture groups inside, which
    /// each iteration resets. A `max` of [`INFINITY`] is unbounded.
    Repeat {
        body: Box<Node>,
        min: u32,
        max: u32,
        greedy: bool,
        first: usize,
        last: usize,
    },
    Seq(Vec<Node>),
    Alt(Vec<Node>),
}

/// The result of parsing a pattern.
#[derive(Debug)]
pub(super) struct Pattern {
    pub(super) node: Node,
    pub(super) capture_count: usize,
    /// The name of each capture group, by index; the first is the whole
    /// match, which has none.
    pub(super) group_names: Vec<Option<Arc<str>>>,
}

/// Parses `source` with `flags`.
pub(super) fn parse(source: &str, flags: Flags) -> Result<Pattern, Error> {
    let chars: Vec<u32> = if flags.unicode {
        source.chars().map(u32::from).collect()
    } else {
        source.encode_utf16().map(u32::from).collect()
    };
    parse_chars(source, chars, flags)
}

/// Parses a pattern with a lone surrogate, given as code units; with `u`,
/// a lone surrogate is a code point of its own. A syntax error is refused:
/// V8's message shows the pattern, which a Rust string cannot hold (its
/// text is [`crate::UNPRINTABLE`], which makes the error a refusal).
pub(super) fn parse_units(units: &[u16], flags: Flags) -> Result<Pattern, Error> {
    let chars: Vec<u32> = if flags.unicode {
        char::decode_utf16(units.iter().copied())
            .map(|piece| match piece {
                Ok(ch) => u32::from(ch),
                Err(lone) => u32::from(lone.unpaired_surrogate()),
            })
            .collect()
    } else {
        units.iter().copied().map(u32::from).collect()
    };
    parse_chars(crate::UNPRINTABLE, chars, flags)
}

/// Parses the characters of a pattern: code units, or code points with `u`.
fn parse_chars(source: &str, chars: Vec<u32>, flags: Flags) -> Result<Pattern, Error> {
    let mut parser = Parser {
        source,
        flags,
        chars,
        position: 0,
        unicode: flags.unicode,
        captures_started: 0,
        capture_count: 0,
        has_named_captures: false,
        scanned: false,
        group_names: vec![None],
        names: HashMap::new(),
        named_references: Vec::new(),
        word_ignore_case: flags.ignore_case,
    };
    let node = parser.parse_disjunction()?;
    // The names of backreferences are checked once every group is known.
    for name in &parser.named_references {
        if !parser.names.contains_key(name) {
            return Err(parser.error("Invalid named capture referenced"));
        }
    }
    Ok(Pattern {
        node,
        capture_count: parser.captures_started,
        group_names: parser.group_names,
    })
}

/// The kind of group a parser state stands for.
#[derive(Clone, Debug)]
enum GroupKind {
    Initial,
    Capture(Option<Arc<str>>),
    Group,
    Look { behind: bool, negate: bool },
}

/// A group being parsed, V8's `RegExpParserState` with its builder.
struct State {
    kind: GroupKind,
    /// For a capture group its index, else the number of groups opened
    /// before it.
    capture_index: usize,
    /// The groups opened before this one.
    captures_before: usize,
    alternatives: Vec<Node>,
    terms: Vec<Node>,
    /// The capture groups inside the last term, for its quantifier.
    last_captures: (usize, usize),
    /// A backreference inside its own group, which V8 replaces by nothing:
    /// a quantifier right after it is dropped.
    pending_empty: bool,
    modes: Modes,
    /// V8's interval of capture groups that cannot take part in a match
    /// together with the current alternative, for duplicate names.
    interval: (usize, usize),
    /// The groups opened before the current alternative: those of the
    /// earlier alternatives are after `capture_index` and up to this one.
    alternative_start: usize,
}

impl State {
    /// Adds a term that a quantifier may follow, with the capture groups
    /// inside it.
    fn add_term(&mut self, node: Node, captures: (usize, usize)) {
        self.pending_empty = false;
        self.terms.push(node);
        self.last_captures = captures;
    }

    /// Adds a term that no quantifier may follow.
    fn add_assertion(&mut self, node: Node) {
        self.pending_empty = false;
        self.terms.push(node);
        self.last_captures = (1, 0);
    }

    /// Starts the next alternative, after a `|`.
    fn new_alternative(&mut self, captures_started: usize) {
        let terms = std::mem::take(&mut self.terms);
        self.alternatives.push(sequence(terms));
        self.pending_empty = false;
        self.alternative_start = captures_started;
        if self.interval.1 != 0 {
            self.interval.1 = captures_started;
        } else {
            self.interval = (self.capture_index, captures_started);
        }
    }

    /// The node of the whole group.
    fn finish(mut self) -> Node {
        let terms = std::mem::take(&mut self.terms);
        let last = sequence(terms);
        if self.alternatives.is_empty() {
            last
        } else {
            self.alternatives.push(last);
            Node::Alt(self.alternatives)
        }
    }
}

/// The node of an alternative.
fn sequence(mut terms: Vec<Node>) -> Node {
    match terms.len() {
        0 => Node::Empty,
        1 => terms.pop().unwrap_or(Node::Empty),
        _ => Node::Seq(terms),
    }
}

/// The longest match of a node, saturating; only whether it is zero
/// matters, as V8 drops quantifiers of nodes that only match empty.
fn max_match(node: &Node) -> u64 {
    match node {
        Node::Empty
        | Node::Start { .. }
        | Node::End { .. }
        | Node::Boundary { .. }
        | Node::Look { .. } => 0,
        Node::Char { .. } | Node::Class { .. } => 1,
        Node::BackRef { .. } => u64::MAX,
        Node::Capture { body, .. } => max_match(body),
        Node::Repeat { body, max, .. } => max_match(body).saturating_mul(u64::from(*max)),
        Node::Seq(items) => items
            .iter()
            .fold(0u64, |total, item| total.saturating_add(max_match(item))),
        Node::Alt(items) => items.iter().map(max_match).max().unwrap_or(0),
    }
}

/// What a class escape such as `\d` or a single character parses to.
enum ClassAtom {
    Char(u32),
    Set(CharSet),
}

struct Parser<'a> {
    source: &'a str,
    flags: Flags,
    chars: Vec<u32>,
    position: usize,
    unicode: bool,
    captures_started: usize,
    /// Every capture group of the pattern, once scanned for.
    capture_count: usize,
    has_named_captures: bool,
    scanned: bool,
    group_names: Vec<Option<Arc<str>>>,
    /// The indices of the groups of each name.
    names: HashMap<Arc<str>, BTreeSet<usize>>,
    named_references: Vec<Arc<str>>,
    /// The `i` of the group opened last, which V8 builds `\w` and `\W`
    /// with (`ſ` and the Kelvin sign with `u`): it does not restore its own
    /// when a group closes, so after `(?i:…)` closes it stays until the
    /// next group opens. Whether they then fold is the group's own `i`.
    word_ignore_case: bool,
}

fn is_hex(c: u32) -> Option<u32> {
    char::from_u32(c).and_then(|ch| ch.to_digit(16))
}

fn is_digit(c: u32) -> bool {
    (u32::from('0')..=u32::from('9')).contains(&c)
}

const fn ch(c: char) -> u32 {
    c as u32
}

fn is_lead(c: u32) -> bool {
    (0xd800..0xdc00).contains(&c)
}

fn is_trail(c: u32) -> bool {
    (0xdc00..0xe000).contains(&c)
}

fn combine(lead: u32, trail: u32) -> u32 {
    0x10000 + ((lead - 0xd800) << 10) + (trail - 0xdc00)
}

impl Parser<'_> {
    /// A `SyntaxError` worded as V8 does.
    fn error(&self, message: &str) -> Error {
        Error::new(
            ErrorKind::Uncaught,
            format!(
                "SyntaxError: Invalid regular expression: /{}/{}: {message}",
                self.source,
                self.flags.text()
            ),
        )
    }

    fn current(&self) -> u32 {
        self.chars.get(self.position).copied().unwrap_or(END)
    }

    fn next(&self) -> u32 {
        self.chars.get(self.position + 1).copied().unwrap_or(END)
    }

    fn advance(&mut self) {
        self.advance_by(1);
    }

    fn advance_by(&mut self, count: usize) {
        self.position = (self.position + count).min(self.chars.len());
    }

    fn has_more(&self) -> bool {
        self.position < self.chars.len()
    }

    fn max_char(&self) -> u32 {
        if self.unicode { MAX_POINT } else { MAX_UNIT }
    }

    /// The main loop of V8's `ParseDisjunction`.
    fn parse_disjunction(&mut self) -> Result<Node, Error> {
        let modes = Modes {
            ignore_case: self.flags.ignore_case,
            multiline: self.flags.multiline,
            dot_all: self.flags.dot_all,
        };
        let mut stack = vec![State {
            kind: GroupKind::Initial,
            capture_index: 0,
            captures_before: 0,
            alternatives: Vec::new(),
            terms: Vec::new(),
            last_captures: (1, 0),
            pending_empty: false,
            modes,
            interval: (0, 0),
            alternative_start: 0,
        }];
        loop {
            let Some(state) = stack.last_mut() else {
                return Err(Error::new(ErrorKind::Internal, "a pattern lost its state"));
            };
            let modes = state.modes;
            let c = self.current();
            match c {
                END => {
                    if stack.len() > 1 {
                        return Err(self.error("Unterminated group"));
                    }
                    let Some(state) = stack.pop() else {
                        return Err(Error::new(ErrorKind::Internal, "a pattern lost its state"));
                    };
                    return Ok(state.finish());
                }
                c if c == ch(')') => {
                    if stack.len() == 1 {
                        return Err(self.error("Unmatched ')'"));
                    }
                    self.advance();
                    let Some(state) = stack.pop() else {
                        return Err(Error::new(ErrorKind::Internal, "a pattern lost its state"));
                    };
                    let kind = state.kind.clone();
                    let capture_index = state.capture_index;
                    let captures_before = state.captures_before;
                    let interval = state.interval;
                    let body = Box::new(state.finish());
                    let captures = (captures_before + 1, self.captures_started);
                    let node = match kind {
                        GroupKind::Capture(name) => {
                            if let Some(name) = name {
                                self.name_capture(&stack, capture_index, name, interval)?;
                            }
                            Node::Capture {
                                index: capture_index,
                                body,
                            }
                        }
                        // A group around a lookaround is no lookaround: V8
                        // lets it take a quantifier.
                        GroupKind::Group => match *body {
                            look @ Node::Look { .. } => Node::Seq(vec![look]),
                            other => other,
                        },
                        GroupKind::Look { behind, negate } => Node::Look {
                            behind,
                            negate,
                            body,
                        },
                        GroupKind::Initial => {
                            return Err(Error::new(
                                ErrorKind::Internal,
                                "closed the whole pattern",
                            ));
                        }
                    };
                    let Some(parent) = stack.last_mut() else {
                        return Err(Error::new(ErrorKind::Internal, "a pattern lost its state"));
                    };
                    parent.add_term(node, captures);
                }
                c if c == ch('|') => {
                    self.advance();
                    let captures = self.captures_started;
                    state.new_alternative(captures);
                    continue;
                }
                c if c == ch('*') || c == ch('+') || c == ch('?') => {
                    return Err(self.error("Nothing to repeat"));
                }
                c if c == ch('^') => {
                    self.advance();
                    state.add_assertion(Node::Start {
                        multiline: modes.multiline,
                    });
                    continue;
                }
                c if c == ch('$') => {
                    self.advance();
                    state.add_assertion(Node::End {
                        multiline: modes.multiline,
                    });
                    continue;
                }
                c if c == ch('.') => {
                    self.advance();
                    let node = if modes.dot_all {
                        Node::Class {
                            set: CharSet::new(),
                            negate: true,
                            fold: false,
                        }
                    } else {
                        Node::Class {
                            set: charset::line_terminators(),
                            negate: true,
                            fold: false,
                        }
                    };
                    state.add_term(node, (1, 0));
                }
                c if c == ch('(') => {
                    if stack.len() > MAX_NESTING {
                        return Err(Error::new(
                            ErrorKind::Limit,
                            "a regular expression is nested too deeply",
                        ));
                    }
                    let new_state = self.parse_open_parenthesis(&stack)?;
                    stack.push(new_state);
                    continue;
                }
                c if c == ch('[') => {
                    let node = self.parse_character_class(modes)?;
                    let Some(state) = stack.last_mut() else {
                        return Err(Error::new(ErrorKind::Internal, "a pattern lost its state"));
                    };
                    state.add_term(node, (1, 0));
                }
                c if c == ch('\\') => {
                    if !self.parse_atom_escape(&mut stack, modes)? {
                        continue;
                    }
                }
                c if c == ch('{') => {
                    if self.parse_interval_quantifier().is_some() {
                        return Err(self.error("Nothing to repeat"));
                    }
                    if self.unicode {
                        return Err(self.error("Lone quantifier brackets"));
                    }
                    state.add_term(
                        Node::Char {
                            c,
                            fold: modes.ignore_case,
                        },
                        (1, 0),
                    );
                    self.advance();
                }
                c if c == ch('}') || c == ch(']') => {
                    if self.unicode {
                        return Err(self.error("Lone quantifier brackets"));
                    }
                    state.add_term(
                        Node::Char {
                            c,
                            fold: modes.ignore_case,
                        },
                        (1, 0),
                    );
                    self.advance();
                }
                c => {
                    state.add_term(
                        Node::Char {
                            c,
                            fold: modes.ignore_case,
                        },
                        (1, 0),
                    );
                    self.advance();
                }
            }

            // A quantifier may follow the atom just added.
            let (min, max) = match self.current() {
                c if c == ch('*') => {
                    self.advance();
                    (0, INFINITY)
                }
                c if c == ch('+') => {
                    self.advance();
                    (1, INFINITY)
                }
                c if c == ch('?') => {
                    self.advance();
                    (0, 1)
                }
                c if c == ch('{') => match self.parse_interval_quantifier() {
                    Some((min, max)) => {
                        if max < min {
                            return Err(self.error("numbers out of order in {} quantifier"));
                        }
                        (min, max)
                    }
                    None if self.unicode => return Err(self.error("Incomplete quantifier")),
                    None => continue,
                },
                _ => continue,
            };
            let greedy = if self.current() == ch('?') {
                self.advance();
                false
            } else {
                true
            };
            let Some(state) = stack.last_mut() else {
                return Err(Error::new(ErrorKind::Internal, "a pattern lost its state"));
            };
            if !self.add_quantifier(state, min, max, greedy) {
                return Err(self.error("Invalid quantifier"));
            }
        }
    }

    /// V8's `AddQuantifierToAtom`: false for a quantifier that is not
    /// allowed there.
    fn add_quantifier(&self, state: &mut State, min: u32, max: u32, greedy: bool) -> bool {
        if state.pending_empty {
            state.pending_empty = false;
            return true;
        }
        let Some(atom) = state.terms.pop() else {
            return true;
        };
        if let Node::Look { behind, .. } = &atom
            && (self.unicode || *behind)
        {
            return false;
        }
        if max_match(&atom) == 0 {
            // Only matches empty: once is enough, and not at all if it may
            // be skipped.
            if min > 0 {
                state.terms.push(atom);
            }
            return true;
        }
        let (first, last) = state.last_captures;
        state.terms.push(Node::Repeat {
            body: Box::new(atom),
            min,
            max,
            greedy,
            first,
            last,
        });
        true
    }

    /// `{n}`, `{n,}` or `{n,m}`, with the position restored when there is
    /// none.
    fn parse_interval_quantifier(&mut self) -> Option<(u32, u32)> {
        let start = self.position;
        self.advance();
        if !is_digit(self.current()) {
            self.position = start;
            return None;
        }
        let min = self.parse_bound();
        let max;
        if self.current() == ch('}') {
            max = min;
            self.advance();
        } else if self.current() == ch(',') {
            self.advance();
            if self.current() == ch('}') {
                max = INFINITY;
                self.advance();
            } else {
                max = self.parse_bound();
                if self.current() != ch('}') {
                    self.position = start;
                    return None;
                }
                self.advance();
            }
        } else {
            self.position = start;
            return None;
        }
        Some((min, max))
    }

    /// Decimal digits, clamped to [`INFINITY`].
    fn parse_bound(&mut self) -> u32 {
        let mut value: u32 = 0;
        while is_digit(self.current()) {
            let digit = self.current() - ch('0');
            if value > (INFINITY - digit) / 10 {
                while is_digit(self.current()) {
                    self.advance();
                }
                return INFINITY;
            }
            value = value * 10 + digit;
            self.advance();
        }
        value
    }

    /// V8's `ParseOpenParenthesis`: the state of the group that starts.
    fn parse_open_parenthesis(&mut self, stack: &[State]) -> Result<State, Error> {
        let Some(parent) = stack.last() else {
            return Err(Error::new(ErrorKind::Internal, "a pattern lost its state"));
        };
        let mut kind = GroupKind::Capture(None);
        let mut modes = parent.modes;
        let mut parsing_modifiers = false;
        let mut positive = true;
        let mut seen = 0u8;
        let mut named = false;
        self.advance();
        if self.current() == ch('?') {
            loop {
                match self.next() {
                    c if c == ch('-') => {
                        self.advance();
                        parsing_modifiers = true;
                        if !positive {
                            return Err(self.error("Multiple dashes in flag group"));
                        }
                        positive = false;
                    }
                    c if c == ch('i') || c == ch('m') || c == ch('s') => {
                        self.advance();
                        parsing_modifiers = true;
                        let bit = if c == ch('i') {
                            1
                        } else if c == ch('m') {
                            2
                        } else {
                            4
                        };
                        if seen & bit != 0 {
                            return Err(self.error("Repeated flag in flag group"));
                        }
                        seen |= bit;
                        match bit {
                            1 => modes.ignore_case = positive,
                            2 => modes.multiline = positive,
                            _ => modes.dot_all = positive,
                        }
                    }
                    c if c == ch(':') => {
                        self.advance_by(2);
                        parsing_modifiers = false;
                        kind = GroupKind::Group;
                    }
                    c if c == ch('=') || c == ch('!') => {
                        if parsing_modifiers {
                            return Err(self.error("Invalid group"));
                        }
                        self.advance_by(2);
                        kind = GroupKind::Look {
                            behind: false,
                            negate: c == ch('!'),
                        };
                    }
                    c if c == ch('<') => {
                        if parsing_modifiers {
                            return Err(self.error("Invalid group"));
                        }
                        self.advance();
                        let after = self.next();
                        if after == ch('=') || after == ch('!') {
                            self.advance_by(2);
                            kind = GroupKind::Look {
                                behind: true,
                                negate: after == ch('!'),
                            };
                        } else {
                            named = true;
                            self.has_named_captures = true;
                            self.advance();
                        }
                    }
                    _ => return Err(self.error("Invalid group")),
                }
                if !parsing_modifiers {
                    break;
                }
            }
        }
        if !positive && seen == 0 {
            return Err(self.error("Invalid flag group"));
        }
        let captures_before = self.captures_started;
        if let GroupKind::Capture(_) = kind {
            if self.captures_started >= MAX_CAPTURES {
                return Err(self.error("Too many captures"));
            }
            self.captures_started += 1;
            self.group_names.push(None);
            if named {
                kind = GroupKind::Capture(Some(self.parse_capture_group_name()?));
            }
        }
        self.word_ignore_case = modes.ignore_case;
        Ok(State {
            kind,
            capture_index: self.captures_started,
            captures_before,
            alternatives: Vec::new(),
            terms: Vec::new(),
            last_captures: (1, 0),
            pending_empty: false,
            modes,
            interval: parent.interval,
            alternative_start: self.captures_started,
        })
    }

    /// Reads one character of a group name, which allows surrogate pairs
    /// and `\u{…}` even without `u`.
    fn name_char(&mut self) -> u32 {
        let c = self.current();
        if !self.unicode && is_lead(c) && is_trail(self.next()) {
            let combined = combine(c, self.next());
            self.advance_by(2);
            return combined;
        }
        self.advance();
        c
    }

    /// `GroupName`, from its first character to past its `>`.
    fn parse_capture_group_name(&mut self) -> Result<Arc<str>, Error> {
        let mut name = String::new();
        let mut at_start = true;
        loop {
            let mut c = self.name_char();
            if c == ch('\\') && self.current() == ch('u') {
                self.advance();
                c = match self.parse_unicode_escape(true) {
                    Some(value) => value,
                    None => return Err(self.error("Invalid Unicode escape")),
                };
            } else if c == ch('\\') {
                return Err(self.error("Invalid capture group name"));
            }
            if !at_start && c == ch('>') {
                break;
            }
            let Some(character) = char::from_u32(c).filter(char::is_ascii) else {
                if c == END {
                    return Err(self.error("Invalid capture group name"));
                }
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "non-ASCII capture group names are not supported yet",
                ));
            };
            let valid = if at_start {
                character.is_ascii_alphabetic() || character == '$' || character == '_'
            } else {
                character.is_ascii_alphanumeric() || character == '$' || character == '_'
            };
            if !valid {
                return Err(self.error("Invalid capture group name"));
            }
            name.push(character);
            at_start = false;
        }
        Ok(Arc::from(name))
    }

    /// V8's `CreateNamedCaptureAtIndex`, when a named group closes.
    fn name_capture(
        &mut self,
        stack: &[State],
        index: usize,
        name: Arc<str>,
        interval: (usize, usize),
    ) -> Result<(), Error> {
        let mut both = false;
        if let Some(earlier) = self.names.get(&name) {
            // V8 checks every earlier group of the name against the interval.
            let lowest = earlier.first().copied().unwrap_or(0);
            let highest = earlier.last().copied().unwrap_or(0);
            if lowest < interval.0 || highest > interval.1 {
                return Err(self.error("Duplicate capture group name"));
            }
            // The standard forbids two groups of a name that could both
            // take part in a match: each earlier one must be in an earlier
            // alternative of a disjunction around this one. Capture groups
            // are numbered in order, so those alternatives hold the groups
            // from just after the disjunction's start to its current
            // alternative's: the earlier groups must avoid the gaps.
            let mut gap_start = 0;
            for state in stack {
                if state.alternative_start > state.capture_index {
                    if state.capture_index >= gap_start
                        && earlier
                            .range(gap_start..=state.capture_index)
                            .next()
                            .is_some()
                    {
                        both = true;
                        break;
                    }
                    gap_start = state.alternative_start + 1;
                }
            }
            both |= earlier.range(gap_start..).next().is_some();
        }
        if both {
            // V8 accepts a few patterns where both groups could take part
            // in the same match, which the standard forbids; what it does
            // with them is not specified.
            return Err(Error::new(
                ErrorKind::Unsupported,
                "groups of the same name that can both match are not supported",
            ));
        }
        self.names
            .entry(Arc::clone(&name))
            .or_default()
            .insert(index);
        self.group_names[index] = Some(name);
        Ok(())
    }

    /// Counts the capture groups of the whole pattern, and whether any is
    /// named, as V8's `ScanForCaptures` does.
    fn scan_for_captures(&mut self, in_class: bool) {
        if self.scanned {
            return;
        }
        let mut count = self.captures_started;
        let mut index = self.position;
        let chars = &self.chars;
        if in_class {
            // Skip the rest of the class first.
            while index < chars.len() {
                let c = chars[index];
                index += 1;
                if c == ch('\\') {
                    index += 1;
                } else if c == ch(']') {
                    break;
                }
            }
        }
        while index < chars.len() {
            let c = chars[index];
            index += 1;
            if c == ch('\\') {
                index += 1;
            } else if c == ch('[') {
                while index < chars.len() {
                    let c = chars[index];
                    index += 1;
                    if c == ch('\\') {
                        index += 1;
                    } else if c == ch(']') {
                        break;
                    }
                }
            } else if c == ch('(') {
                if chars.get(index) == Some(&ch('?')) {
                    index += 1;
                    if chars.get(index) != Some(&ch('<')) {
                        continue;
                    }
                    index += 1;
                    if matches!(chars.get(index), Some(&c) if c == ch('=') || c == ch('!')) {
                        continue;
                    }
                    self.has_named_captures = true;
                }
                count += 1;
            }
        }
        self.capture_count = count;
        self.scanned = true;
    }

    /// Whether the pattern has a named group, scanning it if needed.
    fn has_named_captures(&mut self, in_class: bool) -> bool {
        if !self.has_named_captures && !self.scanned {
            self.scan_for_captures(in_class);
        }
        self.has_named_captures
    }

    /// An escape outside a class, at its backslash; false when what it
    /// added cannot take a quantifier.
    fn parse_atom_escape(&mut self, stack: &mut [State], modes: Modes) -> Result<bool, Error> {
        let next = self.next();
        let fold = modes.ignore_case;
        let unicode_fold = self.unicode && modes.ignore_case;
        let word_fold = self.unicode && self.word_ignore_case;
        let Some(state) = stack.last_mut() else {
            return Err(Error::new(ErrorKind::Internal, "a pattern lost its state"));
        };
        match next {
            END => return Err(self.error("\\ at end of pattern")),
            c if (ch('1')..=ch('9')).contains(&c) => {
                if let Some(index) = self.parse_backreference_index() {
                    let inside = stack.iter().any(|state| {
                        matches!(state.kind, GroupKind::Capture(_)) && state.capture_index == index
                    });
                    let Some(state) = stack.last_mut() else {
                        return Err(Error::new(ErrorKind::Internal, "a pattern lost its state"));
                    };
                    if inside {
                        state.add_term(Node::Empty, (1, 0));
                        state.pending_empty = true;
                    } else {
                        state.add_term(
                            Node::BackRef {
                                target: Target::Index(index),
                                fold,
                            },
                            (1, 0),
                        );
                    }
                    return Ok(true);
                }
                if self.unicode {
                    return Err(self.error("Invalid escape"));
                }
                if c == ch('8') || c == ch('9') {
                    state.add_term(Node::Char { c, fold }, (1, 0));
                    self.advance_by(2);
                    return Ok(true);
                }
                self.advance();
                let octal = self.parse_octal_literal();
                state.add_term(Node::Char { c: octal, fold }, (1, 0));
            }
            c if c == ch('0') => {
                self.advance();
                if self.unicode && is_digit(self.next()) {
                    return Err(self.error("Invalid decimal escape"));
                }
                let octal = self.parse_octal_literal();
                state.add_term(Node::Char { c: octal, fold }, (1, 0));
            }
            c if c == ch('b') || c == ch('B') => {
                self.advance_by(2);
                state.add_assertion(Node::Boundary {
                    negate: c == ch('B'),
                    unicode_fold,
                });
                return Ok(false);
            }
            c if is_class_escape(c) => {
                self.advance_by(2);
                let set = self.class_escape(c, word_fold);
                state.add_term(
                    Node::Class {
                        set,
                        negate: false,
                        fold,
                    },
                    (1, 0),
                );
            }
            c if (c == ch('p') || c == ch('P')) && self.unicode => {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "Unicode property escapes (`\\p{…}`) are not supported yet",
                ));
            }
            c if c == ch('k') && (self.unicode || self.has_named_captures(false)) => {
                self.advance_by(2);
                if self.current() != ch('<') {
                    return Err(self.error("Invalid named reference"));
                }
                self.advance();
                let name = self.parse_capture_group_name()?;
                let inside = stack.iter().any(|state| {
                    matches!(&state.kind, GroupKind::Capture(Some(other)) if *other == name)
                });
                let Some(state) = stack.last_mut() else {
                    return Err(Error::new(ErrorKind::Internal, "a pattern lost its state"));
                };
                if inside {
                    state.add_term(Node::Empty, (1, 0));
                    state.pending_empty = true;
                } else {
                    self.named_references.push(Arc::clone(&name));
                    state.add_term(
                        Node::BackRef {
                            target: Target::Name(name),
                            fold,
                        },
                        (1, 0),
                    );
                }
            }
            _ => {
                let c = self.parse_character_escape(false)?;
                let Some(state) = stack.last_mut() else {
                    return Err(Error::new(ErrorKind::Internal, "a pattern lost its state"));
                };
                state.add_term(Node::Char { c, fold }, (1, 0));
            }
        }
        Ok(true)
    }

    /// `\1` to `\9…`, at the backslash: the index of a capture group of the
    /// pattern, or `None` with the position unchanged.
    fn parse_backreference_index(&mut self) -> Option<usize> {
        let start = self.position;
        let mut value = (self.next() - ch('0')) as usize;
        self.advance_by(2);
        while is_digit(self.current()) {
            value = value * 10 + (self.current() - ch('0')) as usize;
            if value > MAX_CAPTURES {
                self.position = start;
                return None;
            }
            self.advance();
        }
        if value > self.captures_started {
            self.scan_for_captures(false);
            if value > self.capture_count {
                self.position = start;
                return None;
            }
        }
        Some(value)
    }

    /// Up to three octal digits below 256, at the first digit.
    fn parse_octal_literal(&mut self) -> u32 {
        let is_octal = |c: u32| (ch('0')..=ch('7')).contains(&c);
        let mut value = self.current().wrapping_sub(ch('0'));
        if !is_octal(self.current()) {
            value = 0;
        }
        self.advance();
        if is_octal(self.current()) {
            value = value * 8 + self.current() - ch('0');
            self.advance();
            if value < 32 && is_octal(self.current()) {
                value = value * 8 + self.current() - ch('0');
                self.advance();
            }
        }
        value
    }

    /// `\d`, `\D`, `\s`, `\S`, `\w` or `\W`, after its letter.
    fn class_escape(&self, c: u32, unicode_fold: bool) -> CharSet {
        let max = self.max_char();
        match char::from_u32(c).unwrap_or(' ') {
            'd' => charset::digits(),
            'D' => charset::digits().complement(max),
            's' => charset::spaces(),
            'S' => charset::spaces().complement(max),
            'w' => charset::word(unicode_fold),
            _ => charset::word(unicode_fold).complement(max),
        }
    }

    /// `n` hexadecimal digits, or `None` with the position unchanged.
    fn parse_hex(&mut self, length: usize) -> Option<u32> {
        let start = self.position;
        let mut value = 0;
        for _ in 0..length {
            let Some(digit) = is_hex(self.current()) else {
                self.position = start;
                return None;
            };
            value = value * 16 + digit;
            self.advance();
        }
        Some(value)
    }

    /// After `\u`: `XXXX`, a surrogate pair of two such escapes, or `{…}`
    /// with `u` (or in a group name, `forced`).
    fn parse_unicode_escape(&mut self, forced: bool) -> Option<u32> {
        let unicode = self.unicode || forced;
        if self.current() == ch('{') && unicode {
            let start = self.position;
            self.advance();
            let mut value: u32 = 0;
            let mut digits = 0;
            while let Some(digit) = is_hex(self.current()) {
                value = value.saturating_mul(16).saturating_add(digit);
                digits += 1;
                self.advance();
                if value > MAX_POINT {
                    self.position = start;
                    return None;
                }
            }
            if digits > 0 && self.current() == ch('}') {
                self.advance();
                return Some(value);
            }
            self.position = start;
            return None;
        }
        let value = self.parse_hex(4)?;
        if unicode && is_lead(value) && self.current() == ch('\\') {
            let start = self.position;
            if self.next() == ch('u') {
                self.advance_by(2);
                if let Some(trail) = self.parse_hex(4)
                    && is_trail(trail)
                {
                    return Some(combine(value, trail));
                }
            }
            self.position = start;
        }
        Some(value)
    }

    /// V8's `ParseCharacterEscape`, at the backslash: the character an
    /// escape stands for.
    fn parse_character_escape(&mut self, in_class: bool) -> Result<u32, Error> {
        self.advance();
        let c = self.current();
        match char::from_u32(c).unwrap_or('\u{0}') {
            'f' => {
                self.advance();
                return Ok(0x0c);
            }
            'n' => {
                self.advance();
                return Ok(0x0a);
            }
            'r' => {
                self.advance();
                return Ok(0x0d);
            }
            't' => {
                self.advance();
                return Ok(0x09);
            }
            'v' => {
                self.advance();
                return Ok(0x0b);
            }
            'c' => {
                let control = self.next();
                let letter = control & !(ch('A') ^ ch('a'));
                if (ch('A')..=ch('Z')).contains(&letter) {
                    self.advance_by(2);
                    return Ok(control & 0x1f);
                }
                if self.unicode {
                    return Err(self.error("Invalid Unicode escape"));
                }
                if in_class && (is_digit(control) || control == ch('_')) {
                    self.advance_by(2);
                    return Ok(control & 0x1f);
                }
                // `\c` stands for a backslash; the `c` is read next.
                return Ok(ch('\\'));
            }
            '0' if !is_digit(self.next()) => {
                self.advance();
                return Ok(0);
            }
            '0'..='7' => {
                if self.unicode {
                    return Err(self.error("Invalid decimal escape"));
                }
                return Ok(self.parse_octal_literal());
            }
            'x' => {
                self.advance();
                if let Some(value) = self.parse_hex(2) {
                    return Ok(value);
                }
                if self.unicode {
                    return Err(self.error("Invalid escape"));
                }
                return Ok(ch('x'));
            }
            'u' => {
                self.advance();
                if let Some(value) = self.parse_unicode_escape(false) {
                    return Ok(value);
                }
                if self.unicode {
                    return Err(self.error("Invalid Unicode escape"));
                }
                return Ok(ch('u'));
            }
            _ => {}
        }
        if !self.unicode {
            // `\k` is no identity escape once the pattern has named groups.
            if c == ch('k') && self.has_named_captures(in_class) {
                return Err(self.error("Invalid escape"));
            }
            self.advance();
            return Ok(c);
        }
        let syntax = char::from_u32(c).is_some_and(|ch| "^$\\.*+?()[]{}|/".contains(ch));
        if !syntax && !(c == ch('-') && in_class) {
            return Err(self.error("Invalid escape"));
        }
        self.advance();
        Ok(c)
    }

    /// V8's `ParseClassEscape`: one atom of a class.
    fn parse_class_atom(&mut self, unicode_fold: bool) -> Result<ClassAtom, Error> {
        let c = self.current();
        if c != ch('\\') {
            self.advance();
            return Ok(ClassAtom::Char(c));
        }
        let next = self.next();
        if next == ch('b') {
            self.advance_by(2);
            return Ok(ClassAtom::Char(0x08));
        }
        if next == ch('-') && self.unicode {
            self.advance_by(2);
            return Ok(ClassAtom::Char(next));
        }
        if next == END {
            return Err(self.error("\\ at end of pattern"));
        }
        if is_class_escape(next) {
            self.advance_by(2);
            return Ok(ClassAtom::Set(self.class_escape(next, unicode_fold)));
        }
        if (next == ch('p') || next == ch('P')) && self.unicode {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "Unicode property escapes (`\\p{…}`) are not supported yet",
            ));
        }
        Ok(ClassAtom::Char(self.parse_character_escape(true)?))
    }

    /// V8's `ParseCharacterClass`, at the `[`.
    fn parse_character_class(&mut self, modes: Modes) -> Result<Node, Error> {
        self.advance();
        let negate = self.current() == ch('^');
        if negate {
            self.advance();
        }
        let unicode_fold = self.unicode && self.word_ignore_case;
        let mut set = CharSet::new();
        let add = |set: &mut CharSet, atom: &ClassAtom| match atom {
            ClassAtom::Char(c) => set.push_range(*c, *c),
            ClassAtom::Set(other) => set.push_set(other),
        };
        while self.has_more() && self.current() != ch(']') {
            let first = self.parse_class_atom(unicode_fold)?;
            if self.current() == ch('-') {
                self.advance();
                if self.current() == END {
                    break;
                }
                if self.current() == ch(']') {
                    add(&mut set, &first);
                    set.push_range(ch('-'), ch('-'));
                    break;
                }
                let second = self.parse_class_atom(unicode_fold)?;
                match (&first, &second) {
                    (ClassAtom::Char(from), ClassAtom::Char(to)) => {
                        if from > to {
                            return Err(self.error("Range out of order in character class"));
                        }
                        set.push_range(*from, *to);
                    }
                    _ => {
                        if self.unicode {
                            return Err(self.error("Invalid character class"));
                        }
                        add(&mut set, &first);
                        set.push_range(ch('-'), ch('-'));
                        add(&mut set, &second);
                    }
                }
            } else {
                add(&mut set, &first);
            }
        }
        if !self.has_more() {
            return Err(self.error("Unterminated character class"));
        }
        self.advance();
        set.normalize();
        Ok(Node::Class {
            set,
            negate,
            fold: modes.ignore_case,
        })
    }
}

fn is_class_escape(c: u32) -> bool {
    char::from_u32(c).is_some_and(|ch| "dDsSwW".contains(ch))
}
