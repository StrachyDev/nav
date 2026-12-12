// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Sets of characters, and the case-insensitive equivalences between them.
//!
//! A character is a UTF-16 code unit without `u`, and a code point with it.
//! Case-insensitive matching compares canonical forms, so a set matches a
//! character when it holds any character of the same canonical form: a set
//! is closed over the equivalence classes once, when the pattern compiles,
//! and then matches characters as they are.

use std::sync::OnceLock;

use super::case_data::{LEGACY_CLASSES, UNICODE_CLASSES};

/// The largest code unit.
pub(super) const MAX_UNIT: u32 = 0xffff;
/// The largest code point.
pub(super) const MAX_POINT: u32 = 0x10_ffff;

/// A set of characters: sorted, disjoint and non-adjacent inclusive ranges.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct CharSet {
    ranges: Vec<(u32, u32)>,
}

impl CharSet {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn single(c: u32) -> Self {
        Self {
            ranges: vec![(c, c)],
        }
    }

    pub(super) fn from_ranges(ranges: &[(u32, u32)]) -> Self {
        let mut set = Self {
            ranges: ranges.to_vec(),
        };
        set.normalize();
        set
    }

    pub(super) fn ranges(&self) -> &[(u32, u32)] {
        &self.ranges
    }

    /// Adds `first..=last`; [`CharSet::normalize`] must follow before the
    /// set is read.
    pub(super) fn push_range(&mut self, first: u32, last: u32) {
        self.ranges.push((first, last));
    }

    /// Adds the characters of `other`; [`CharSet::normalize`] must follow.
    pub(super) fn push_set(&mut self, other: &CharSet) {
        self.ranges.extend_from_slice(&other.ranges);
    }

    /// Sorts and merges the ranges.
    pub(super) fn normalize(&mut self) {
        self.ranges.sort_unstable();
        let mut merged: Vec<(u32, u32)> = Vec::with_capacity(self.ranges.len());
        for &(first, last) in &self.ranges {
            match merged.last_mut() {
                Some(previous) if first <= previous.1.saturating_add(1) => {
                    previous.1 = previous.1.max(last);
                }
                _ => merged.push((first, last)),
            }
        }
        self.ranges = merged;
    }

    /// The characters up to `max` that are not in the set.
    pub(super) fn complement(&self, max: u32) -> CharSet {
        let mut ranges = Vec::with_capacity(self.ranges.len() + 1);
        let mut next = 0u32;
        for &(first, last) in &self.ranges {
            if first > max {
                break;
            }
            if first > next {
                ranges.push((next, first - 1));
            }
            next = last.saturating_add(1);
        }
        if next <= max {
            ranges.push((next, max));
        }
        CharSet { ranges }
    }

    pub(super) fn contains(&self, c: u32) -> bool {
        // Most sets have a few ranges: a linear scan beats a search.
        if self.ranges.len() <= 8 {
            return self
                .ranges
                .iter()
                .any(|&(first, last)| first <= c && c <= last);
        }
        let index = self.ranges.partition_point(|&(_, last)| last < c);
        self.ranges.get(index).is_some_and(|&(first, _)| first <= c)
    }

    /// The set with every character that has the canonical form of one of
    /// its characters. Only the characters of the set that have a case are
    /// visited, so that a small set closes in a few steps.
    pub(super) fn case_closure(&self, unicode: bool) -> CharSet {
        let table = CaseTable::get(unicode);
        let mut closed = self.clone();
        for &(first, last) in &self.ranges {
            let start = table.index.partition_point(|&(c, _)| c < first);
            for &(c, class) in &table.index[start..] {
                if c > last {
                    break;
                }
                for &member in table.classes[class as usize] {
                    closed.push_range(member, member);
                }
            }
        }
        closed.normalize();
        closed
    }

    /// Whether, without `u`, closing the set over case adds a Latin-1
    /// character only through a character outside Latin-1 (`[Ÿ]` adds `ÿ`):
    /// under `(?i:…)` without the `i` flag, V8 misses those in strings it
    /// stores one byte per character.
    pub(super) fn adds_latin1_through_wider(&self) -> bool {
        LEGACY_CLASSES.iter().any(|class| {
            class.iter().any(|&c| c > 0xff && self.contains(c))
                && class.iter().any(|&c| c <= 0xff && !self.contains(c))
        })
    }

    /// The single character of the set, if it has exactly one.
    pub(super) fn as_single(&self) -> Option<u32> {
        match self.ranges.as_slice() {
            [(first, last)] if first == last => Some(*first),
            _ => None,
        }
    }
}

/// The equivalence classes of case-insensitive matching, with an index from
/// each character to its class.
struct CaseTable {
    classes: &'static [&'static [u32]],
    /// `(character, class)` for every character of a class, by character.
    index: Vec<(u32, u32)>,
}

impl CaseTable {
    fn get(unicode: bool) -> &'static CaseTable {
        static LEGACY: OnceLock<CaseTable> = OnceLock::new();
        static UNICODE: OnceLock<CaseTable> = OnceLock::new();
        let (cell, classes) = if unicode {
            (&UNICODE, UNICODE_CLASSES)
        } else {
            (&LEGACY, LEGACY_CLASSES)
        };
        cell.get_or_init(|| {
            let mut index: Vec<(u32, u32)> = classes
                .iter()
                .enumerate()
                .flat_map(|(class, members)| {
                    let class = u32::try_from(class).unwrap_or(u32::MAX);
                    members.iter().map(move |&c| (c, class))
                })
                .collect();
            index.sort_unstable();
            CaseTable { classes, index }
        })
    }

    fn class_of(&self, c: u32) -> Option<&'static [u32]> {
        let found = self.index.binary_search_by_key(&c, |&(member, _)| member);
        found
            .ok()
            .map(|position| self.classes[self.index[position].1 as usize])
    }
}

/// The canonical form of `c`: what case-insensitive matching compares.
pub(super) fn canonical(c: u32, unicode: bool) -> u32 {
    CaseTable::get(unicode)
        .class_of(c)
        .map_or(c, |class| class[0])
}

/// The characters with the canonical form of `c`, `c` included.
pub(super) fn equivalents(c: u32, unicode: bool) -> CharSet {
    match CaseTable::get(unicode).class_of(c) {
        Some(class) => {
            let mut set = CharSet::new();
            for &member in class {
                set.push_range(member, member);
            }
            set.normalize();
            set
        }
        None => CharSet::single(c),
    }
}

/// `\d`.
pub(super) fn digits() -> CharSet {
    CharSet::from_ranges(&[(0x30, 0x39)])
}

/// `\s`: JavaScript's white space and line terminators.
pub(super) fn spaces() -> CharSet {
    CharSet::from_ranges(&[
        (0x09, 0x0d),
        (0x20, 0x20),
        (0xa0, 0xa0),
        (0x1680, 0x1680),
        (0x2000, 0x200a),
        (0x2028, 0x2029),
        (0x202f, 0x202f),
        (0x205f, 0x205f),
        (0x3000, 0x3000),
        (0xfeff, 0xfeff),
    ])
}

/// `\w`; with `u` and `i`, also the characters whose canonical form is one
/// (`ſ` and the Kelvin sign).
pub(super) fn word(unicode_ignore_case: bool) -> CharSet {
    let basic = CharSet::from_ranges(&[(0x30, 0x39), (0x41, 0x5a), (0x5f, 0x5f), (0x61, 0x7a)]);
    if unicode_ignore_case {
        basic.case_closure(true)
    } else {
        basic
    }
}

/// The line terminators, which `.` does not match without `s`.
pub(super) fn line_terminators() -> CharSet {
    CharSet::from_ranges(&[(0x0a, 0x0a), (0x0d, 0x0d), (0x2028, 0x2029)])
}

/// Whether `c` is a line terminator, for `^` and `$` with `m`.
pub(super) fn is_line_terminator(c: u32) -> bool {
    matches!(c, 0x0a | 0x0d | 0x2028 | 0x2029)
}

/// Whether `c` is a word character, for `\b`.
pub(super) fn is_word(c: u32, unicode_ignore_case: bool) -> bool {
    matches!(c, 0x30..=0x39 | 0x41..=0x5a | 0x5f | 0x61..=0x7a)
        || (unicode_ignore_case && matches!(c, 0x017f | 0x212a))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sets_merge_and_complement() {
        let mut set = CharSet::new();
        set.push_range(5, 9);
        set.push_range(0, 2);
        set.push_range(3, 4);
        set.push_range(20, 20);
        set.normalize();
        assert_eq!(set.ranges(), &[(0, 9), (20, 20)]);
        assert_eq!(set.complement(30).ranges(), &[(10, 19), (21, 30)]);
        assert!(set.contains(9) && !set.contains(10) && set.contains(20));
    }

    #[test]
    fn case_classes() {
        assert_eq!(canonical(u32::from('a'), false), u32::from('A'));
        // Without `u`, `ſ` and the Kelvin sign keep their own case.
        assert_eq!(canonical(0x017f, false), 0x017f);
        assert_eq!(canonical(0x212a, false), 0x212a);
        assert_eq!(canonical(0x212a, true), canonical(u32::from('k'), true));
        assert!(word(true).contains(0x017f));
        assert!(!word(false).contains(0x017f));
    }
}
