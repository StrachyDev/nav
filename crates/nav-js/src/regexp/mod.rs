// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Regular expressions, written for the engine.
//!
//! A pattern is parsed once, with V8's rules and error messages
//! ([`parse`]), compiled to the instructions of a backtracking matcher
//! ([`compile`]), and matched against UTF-16 code units ([`matcher`]): code
//! points with `u`. Case-insensitive matching uses equivalence classes
//! generated from Node.js ([`case_data`]). Indices are UTF-16 code units, as
//! in JavaScript.
//!
//! The entry points are [`Flags::parse`], [`Regex::new`] and
//! [`Regex::exec`]; [`cached`] keeps the compiled form of the patterns in
//! use, which holds no JavaScript value. `RegExp` and the string methods
//! that take one are in `builtins::regexp`.

mod case_data;
mod charset;
mod compile;
mod matcher;
mod parse;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

pub(crate) use matcher::{Meter, NONE};

use crate::{Error, ErrorKind};

/// The flags of a regular expression.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Flags {
    pub(crate) has_indices: bool,
    pub(crate) global: bool,
    pub(crate) ignore_case: bool,
    pub(crate) multiline: bool,
    pub(crate) dot_all: bool,
    pub(crate) unicode: bool,
    pub(crate) unicode_sets: bool,
    pub(crate) sticky: bool,
}

impl Flags {
    /// Parses flags as `RegExp` takes them: `None` for an unknown or
    /// repeated flag, or both `u` and `v`.
    pub(crate) fn parse(text: &str) -> Option<Flags> {
        let mut flags = Flags::default();
        for c in text.chars() {
            let flag = match c {
                'd' => &mut flags.has_indices,
                'g' => &mut flags.global,
                'i' => &mut flags.ignore_case,
                'm' => &mut flags.multiline,
                's' => &mut flags.dot_all,
                'u' => &mut flags.unicode,
                'v' => &mut flags.unicode_sets,
                'y' => &mut flags.sticky,
                _ => return None,
            };
            if *flag {
                return None;
            }
            *flag = true;
        }
        if flags.unicode && flags.unicode_sets {
            return None;
        }
        Some(flags)
    }

    /// The flags in the order `flags` lists them.
    pub(crate) fn text(&self) -> String {
        let mut text = String::new();
        for (set, c) in [
            (self.has_indices, 'd'),
            (self.global, 'g'),
            (self.ignore_case, 'i'),
            (self.multiline, 'm'),
            (self.dot_all, 's'),
            (self.unicode, 'u'),
            (self.unicode_sets, 'v'),
            (self.sticky, 'y'),
        ] {
            if set {
                text.push(c);
            }
        }
        text
    }
}

/// A compiled regular expression.
#[derive(Debug)]
pub(crate) struct Regex {
    program: compile::Program,
    pub(crate) flags: Flags,
    /// Capture groups, the whole match not included.
    pub(crate) capture_count: usize,
    /// The name of each capture group, by index; the whole match, first,
    /// has none.
    pub(crate) group_names: Vec<Option<Arc<str>>>,
}

impl Regex {
    /// Compiles `pattern`: a `SyntaxError` worded as V8 does, or unsupported
    /// for what the engine refuses.
    pub(crate) fn new(pattern: &str, flags: Flags) -> Result<Regex, Error> {
        if flags.unicode_sets {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "the `v` flag of regular expressions is not supported yet",
            ));
        }
        let parsed = parse::parse(pattern, flags)?;
        let program = compile::compile(&parsed, flags.unicode, flags.ignore_case)?;
        Ok(Regex {
            program,
            flags,
            capture_count: parsed.capture_count,
            group_names: parsed.group_names,
        })
    }

    /// Whether any capture group has a name.
    pub(crate) fn has_names(&self) -> bool {
        self.group_names.iter().any(Option::is_some)
    }

    /// Looks for a match in `input` at `start` or, unless `sticky`, after
    /// it, counting the work with `meter`. Returns two slots per group,
    /// the whole match first: start and end, or [`NONE`].
    pub(crate) fn exec(
        &self,
        input: &[u16],
        start: usize,
        sticky: bool,
        meter: &mut Meter<'_>,
    ) -> Result<Option<Vec<u32>>, Error> {
        matcher::run(&self.program, input, start, sticky, meter)
    }
}

/// `AdvanceStringIndex`: the index after the character at `index`, a
/// surrogate pair being one with `unicode`.
pub(crate) fn advance_index(input: &[u16], index: usize, unicode: bool) -> usize {
    matcher::advance(input, unicode, index)
}

/// Compiled patterns kept for reuse, most recent last.
const CACHE_SIZE: usize = 64;

/// A pattern, its flags and its compiled form.
type Entry = (Arc<str>, Flags, Rc<Regex>);

thread_local! {
    /// Each run has its own thread, so its own cache.
    static CACHE: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
}

/// The compiled form of `source` with `flags`, compiled once and kept for
/// the next calls, and whether it was compiled now.
pub(crate) fn cached(source: &Arc<str>, flags: Flags) -> Result<(Rc<Regex>, bool), Error> {
    let found = CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let position = cache.iter().position(|(other, other_flags, _)| {
            *other_flags == flags && (Arc::ptr_eq(other, source) || **other == **source)
        })?;
        let entry = cache.remove(position);
        let regex = Rc::clone(&entry.2);
        cache.push(entry);
        Some(regex)
    });
    if let Some(regex) = found {
        return Ok((regex, false));
    }
    let regex = Rc::new(Regex::new(source, flags)?);
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= CACHE_SIZE {
            cache.remove(0);
        }
        cache.push((Arc::clone(source), flags, Rc::clone(&regex)));
    });
    Ok((regex, true))
}

/// V8's `EscapeRegExpSource`: the `source` of a pattern, with `/` outside
/// classes and line terminators escaped, and `(?:)` for the empty pattern.
pub(crate) fn escape_source(pattern: &str) -> String {
    if pattern.is_empty() {
        return "(?:)".to_owned();
    }
    let is_terminator = |c: char| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}');
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len());
    let mut in_class = false;
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        match c {
            '\\' => {
                if chars.get(index + 1).copied().is_some_and(is_terminator) {
                    // The terminator is escaped on its own.
                    index += 1;
                    continue;
                }
                out.push(c);
                index += 1;
                if let Some(&next) = chars.get(index) {
                    out.push(next);
                    index += 1;
                }
                continue;
            }
            '/' if !in_class => out.push('\\'),
            '[' => in_class = true,
            ']' => in_class = false,
            '\n' => {
                out.push_str("\\n");
                index += 1;
                continue;
            }
            '\r' => {
                out.push_str("\\r");
                index += 1;
                continue;
            }
            '\u{2028}' => {
                out.push_str("\\u2028");
                index += 1;
                continue;
            }
            '\u{2029}' => {
                out.push_str("\\u2029");
                index += 1;
                continue;
            }
            _ => {}
        }
        out.push(c);
        index += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(pattern: &str, flags: &str, input: &str) -> Option<Vec<Option<(u32, u32)>>> {
        let flags = Flags::parse(flags).expect("valid flags");
        let regex = Regex::new(pattern, flags).expect("valid pattern");
        let units: Vec<u16> = input.encode_utf16().collect();
        let mut meter = |_: usize| Ok(());
        let slots = regex
            .exec(&units, 0, flags.sticky, &mut meter)
            .expect("no limit")?;
        Some(
            slots
                .chunks(2)
                .map(|pair| (pair[0] != NONE).then_some((pair[0], pair[1])))
                .collect(),
        )
    }

    #[test]
    fn matches_like_javascript() {
        assert_eq!(find("b+", "", "abbbc"), Some(vec![Some((1, 4))]));
        assert_eq!(
            find("(a*)*", "", "b"),
            Some(vec![Some((0, 0)), None]),
            "an empty iteration does not count"
        );
        assert_eq!(
            find("(z)((a+)?(b+)?(c))*", "", "zaacbbbcac"),
            Some(vec![
                Some((0, 10)),
                Some((0, 1)),
                Some((8, 10)),
                Some((8, 9)),
                None,
                Some((9, 10)),
            ])
        );
        assert_eq!(
            find("(?<=(\\d+)(\\d+))$", "", "1053"),
            Some(vec![Some((4, 4)), Some((0, 1)), Some((1, 4))])
        );
        assert_eq!(find("\\u212a", "i", "k"), None);
        assert_eq!(find("\\u212a", "iu", "k"), Some(vec![Some((0, 1))]));
        assert_eq!(find(".", "u", "😀"), Some(vec![Some((0, 2))]));
        assert_eq!(find(".", "", "😀"), Some(vec![Some((0, 1))]));
    }

    #[test]
    fn errors_like_v8() {
        let error = |pattern: &str, flags: &str| {
            Regex::new(pattern, Flags::parse(flags).expect("valid flags"))
                .expect_err(pattern)
                .message()
                .to_owned()
        };
        assert_eq!(
            error("(", "g"),
            "SyntaxError: Invalid regular expression: /(/g: Unterminated group"
        );
        assert_eq!(
            error("a{2,1}", ""),
            "SyntaxError: Invalid regular expression: /a{2,1}/: numbers out of order in {} quantifier"
        );
        assert_eq!(
            error("[\\d-a]", "u"),
            "SyntaxError: Invalid regular expression: /[\\d-a]/u: Invalid character class"
        );
    }

    #[test]
    fn sources_escape_like_v8() {
        assert_eq!(escape_source(""), "(?:)");
        assert_eq!(escape_source("a/b[/]\\/"), "a\\/b[/]\\/");
        assert_eq!(escape_source("\n\\\n\u{2028}"), "\\n\\n\\u2028");
    }
}
