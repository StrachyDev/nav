// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Compiles a parsed pattern to the instructions of the backtracking
//! matcher.
//!
//! Quantifiers become loops with a counter, never copies of their body, so
//! `a{1000000}` stays small. Each loop iteration follows the standard's
//! `RepeatMatcher`: it resets the capture groups inside, and an iteration
//! beyond the minimum that matches the empty string fails. A lookbehind's
//! body is compiled to match backwards, right to left.

use std::collections::HashMap;
use std::sync::Arc;

use super::charset::{self, CharSet, MAX_POINT, MAX_UNIT};
use super::parse::{INFINITY, Node, Pattern, Target};
use crate::{Error, ErrorKind};

/// What one instruction tests a character against.
#[derive(Clone, Copy, Debug)]
pub(super) enum Test {
    Char(u32),
    /// An index into [`Program::sets`].
    Set(u32),
    Any,
}

/// The instructions; `backward` ones read the character before the
/// position, for lookbehinds.
#[derive(Clone, Copy, Debug)]
pub(super) enum Inst {
    /// One character.
    Consume {
        test: Test,
        backward: bool,
    },
    /// `^` without `m`.
    Start,
    /// `^` with `m`.
    StartLine,
    /// `$` without `m`.
    End,
    /// `$` with `m`.
    EndLine,
    Boundary {
        negate: bool,
        unicode_fold: bool,
    },
    Jump(u32),
    /// Goes on with the next instruction, and on failure with `alternative`.
    Split(u32),
    /// Records where a capture group starts (its end, backwards).
    Open(u32),
    /// Sets a capture group, from where it opened to here.
    Close {
        group: u32,
        backward: bool,
    },
    /// A backreference to the groups of `Program::references[list]`.
    BackRef {
        list: u32,
        fold: bool,
        backward: bool,
    },
    /// Enters a lookaround, whose stack depth goes in `slot`; `exit` follows
    /// its [`Inst::LookEnd`].
    LookStart {
        slot: u32,
        negate: bool,
        exit: u32,
    },
    LookEnd {
        slot: u32,
        negate: bool,
    },
    /// Starts a loop: its counter goes to zero.
    RepeatInit {
        counter: u32,
    },
    /// Decides whether to run the body, which follows, or leave to `exit`.
    RepeatLoop {
        counter: u32,
        min: u32,
        max: u32,
        greedy: bool,
        exit: u32,
    },
    /// Starts an iteration: records the position in `mark`, resets the
    /// groups `first..=last`.
    RepeatBody {
        mark: u32,
        first: u32,
        last: u32,
    },
    /// Ends an iteration: fails if it was optional and empty, else counts
    /// it and goes back to `head`.
    RepeatEnd {
        counter: u32,
        mark: u32,
        min: u32,
        head: u32,
    },
    /// A quantified single character, matched without a frame per
    /// iteration.
    Star {
        test: Test,
        min: u32,
        max: u32,
        greedy: bool,
        backward: bool,
    },
    Match,
}

/// A compiled pattern.
#[derive(Debug)]
pub(super) struct Program {
    pub(super) insts: Vec<Inst>,
    pub(super) sets: Vec<CharSet>,
    /// The groups each backreference may refer to.
    pub(super) references: Vec<Vec<u32>>,
    /// Capture groups, the whole match included.
    pub(super) groups: usize,
    /// Slots: two per group, then the start of each open group, then loop
    /// counters, loop marks and lookaround depths.
    pub(super) slots: usize,
    pub(super) unicode: bool,
    /// The characters a match must start with, when known.
    pub(super) first: Option<CharSet>,
    /// Whether a match can only start at the beginning of the input.
    pub(super) anchored: bool,
}

/// Where the start of an open group is kept.
pub(super) fn open_slot(groups: usize, group: u32) -> usize {
    groups * 2 + group as usize
}

/// Compiles `pattern`; `ignore_case` is the `i` flag of the whole
/// pattern, which modifiers may change for parts of it.
pub(super) fn compile(
    pattern: &Pattern,
    unicode: bool,
    ignore_case: bool,
) -> Result<Program, Error> {
    let groups = pattern.capture_count + 1;
    let mut compiler = Compiler {
        insts: Vec::new(),
        sets: Vec::new(),
        references: Vec::new(),
        next_slot: groups * 3,
        unicode,
        ignore_case,
        groups_by_name: groups_by_name(&pattern.group_names),
        lists: HashMap::new(),
    };
    compiler.node(&pattern.node, false)?;
    compiler.insts.push(Inst::Match);
    Ok(Program {
        insts: compiler.insts,
        sets: compiler.sets,
        references: compiler.references,
        groups,
        slots: compiler.next_slot,
        unicode,
        first: first_chars(&pattern.node, unicode),
        anchored: anchored(&pattern.node),
    })
}

struct Compiler<'a> {
    insts: Vec<Inst>,
    sets: Vec<CharSet>,
    references: Vec<Vec<u32>>,
    next_slot: usize,
    unicode: bool,
    ignore_case: bool,
    /// The groups of each name, in order.
    groups_by_name: HashMap<&'a str, Vec<u32>>,
    /// The index in `references` of the list of each target already met, so
    /// that the backreferences to a name share one.
    lists: HashMap<Target, u32>,
}

/// The groups of each name, in order.
fn groups_by_name(names: &[Option<Arc<str>>]) -> HashMap<&str, Vec<u32>> {
    let mut map: HashMap<&str, Vec<u32>> = HashMap::new();
    for (group, name) in names.iter().enumerate() {
        if let Some(name) = name {
            map.entry(&**name).or_default().push(index(group));
        }
    }
    map
}

/// An index of the program, which fits 32 bits.
fn index(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

impl Compiler<'_> {
    /// The index of the next instruction.
    fn here(&self) -> u32 {
        index(self.insts.len())
    }

    /// A new slot for a loop or a lookaround.
    fn slot(&mut self) -> u32 {
        let slot = self.next_slot;
        self.next_slot += 1;
        index(slot)
    }

    fn max_char(&self) -> u32 {
        if self.unicode { MAX_POINT } else { MAX_UNIT }
    }

    /// The test of a single-character node, if `node` is one.
    fn test(&mut self, node: &Node) -> Result<Option<Test>, Error> {
        let set = match node {
            Node::Char { c, fold: false } => return Ok(Some(Test::Char(*c))),
            Node::Char { c, fold: true } => {
                let set = charset::equivalents(*c, self.unicode);
                // With `i` from a modifier only, V8 misses the Latin-1
                // equivalents of other characters in strings it stores
                // one byte per character, which no script can tell.
                if !self.ignore_case
                    && *c > 0xff
                    && set.ranges().first().is_some_and(|r| r.0 <= 0xff)
                {
                    return Err(Error::new(
                        ErrorKind::Unsupported,
                        "a character outside Latin-1 with Latin-1 case equivalents under `(?i:…)` is not supported",
                    ));
                }
                set
            }
            Node::Class { set, negate, fold } => {
                if *fold && !self.ignore_case && !self.unicode && set.adds_latin1_through_wider() {
                    return Err(Error::new(
                        ErrorKind::Unsupported,
                        "a class whose case equivalents add Latin-1 characters under `(?i:…)` is not supported",
                    ));
                }
                let set = if *fold {
                    set.case_closure(self.unicode)
                } else {
                    set.clone()
                };
                if *negate {
                    set.complement(self.max_char())
                } else {
                    set
                }
            }
            _ => return Ok(None),
        };
        if set.ranges() == [(0, self.max_char())] {
            return Ok(Some(Test::Any));
        }
        if let Some(c) = set.as_single() {
            return Ok(Some(Test::Char(c)));
        }
        self.sets.push(set);
        Ok(Some(Test::Set(index(self.sets.len() - 1))))
    }

    /// Compiles `node`, to match backwards inside a lookbehind.
    fn node(&mut self, node: &Node, backward: bool) -> Result<(), Error> {
        if let Some(test) = self.test(node)? {
            self.insts.push(Inst::Consume { test, backward });
            return Ok(());
        }
        match node {
            Node::Empty | Node::Char { .. } | Node::Class { .. } => {}
            Node::Start { multiline } => self.insts.push(if *multiline {
                Inst::StartLine
            } else {
                Inst::Start
            }),
            Node::End { multiline } => {
                self.insts
                    .push(if *multiline { Inst::EndLine } else { Inst::End })
            }
            Node::Boundary {
                negate,
                unicode_fold,
            } => self.insts.push(Inst::Boundary {
                negate: *negate,
                unicode_fold: *unicode_fold,
            }),
            Node::Capture { index: group, body } => {
                let group = index(*group);
                self.insts.push(Inst::Open(group));
                self.node(body, backward)?;
                self.insts.push(Inst::Close { group, backward });
            }
            Node::Look {
                behind,
                negate,
                body,
                ..
            } => {
                let slot = self.slot();
                let start = self.insts.len();
                self.insts.push(Inst::LookStart {
                    slot,
                    negate: *negate,
                    exit: 0,
                });
                self.node(body, *behind)?;
                self.insts.push(Inst::LookEnd {
                    slot,
                    negate: *negate,
                });
                let exit = self.here();
                if let Inst::LookStart { exit: target, .. } = &mut self.insts[start] {
                    *target = exit;
                }
            }
            Node::BackRef { target, fold } => {
                let list = match self.lists.get(target) {
                    Some(&list) => list,
                    None => {
                        let groups: Vec<u32> = match target {
                            Target::Index(group) => vec![index(*group)],
                            Target::Name(name) => self
                                .groups_by_name
                                .get(&**name)
                                .cloned()
                                .unwrap_or_default(),
                        };
                        let list = index(self.references.len());
                        self.references.push(groups);
                        self.lists.insert(target.clone(), list);
                        list
                    }
                };
                self.insts.push(Inst::BackRef {
                    list,
                    fold: *fold,
                    backward,
                });
            }
            Node::Repeat {
                body,
                min,
                max,
                greedy,
                first,
                last,
            } => self.repeat(body, *min, *max, *greedy, (*first, *last), backward)?,
            Node::Seq(items) => {
                if backward {
                    for item in items.iter().rev() {
                        self.node(item, backward)?;
                    }
                } else {
                    for item in items {
                        self.node(item, backward)?;
                    }
                }
            }
            Node::Alt(alternatives) => {
                let mut jumps = Vec::new();
                for (position, alternative) in alternatives.iter().enumerate() {
                    let last = position + 1 == alternatives.len();
                    let split = self.insts.len();
                    if !last {
                        self.insts.push(Inst::Split(0));
                    }
                    self.node(alternative, backward)?;
                    if !last {
                        jumps.push(self.insts.len());
                        self.insts.push(Inst::Jump(0));
                        let next = self.here();
                        self.insts[split] = Inst::Split(next);
                    }
                }
                let end = self.here();
                for jump in jumps {
                    self.insts[jump] = Inst::Jump(end);
                }
            }
        }
        Ok(())
    }

    /// Compiles a quantifier.
    fn repeat(
        &mut self,
        body: &Node,
        min: u32,
        max: u32,
        greedy: bool,
        captures: (usize, usize),
        backward: bool,
    ) -> Result<(), Error> {
        if max == 0 {
            return Ok(());
        }
        let max = if max == INFINITY { u32::MAX } else { max };
        if min == 1 && max == 1 {
            return self.node(body, backward);
        }
        if let Some(test) = self.test(body)? {
            self.insts.push(Inst::Star {
                test,
                min,
                max,
                greedy,
                backward,
            });
            return Ok(());
        }
        let counter = self.slot();
        let mark = self.slot();
        self.insts.push(Inst::RepeatInit { counter });
        let head = self.here();
        self.insts.push(Inst::RepeatLoop {
            counter,
            min,
            max,
            greedy,
            exit: 0,
        });
        let (first, last) = if captures.0 <= captures.1 {
            (index(captures.0), index(captures.1))
        } else {
            (1, 0)
        };
        self.insts.push(Inst::RepeatBody { mark, first, last });
        self.node(body, backward)?;
        self.insts.push(Inst::RepeatEnd {
            counter,
            mark,
            min,
            head,
        });
        let exit = self.here();
        if let Inst::RepeatLoop { exit: target, .. } = &mut self.insts[head as usize] {
            *target = exit;
        }
        Ok(())
    }
}

/// The characters any match of `node` starts with, or `None` when it may
/// start with anything or match the empty string.
fn first_chars(node: &Node, unicode: bool) -> Option<CharSet> {
    let max = if unicode { MAX_POINT } else { MAX_UNIT };
    match node {
        Node::Char { c, fold } => Some(if *fold {
            charset::equivalents(*c, unicode)
        } else {
            CharSet::single(*c)
        }),
        Node::Class { set, negate, fold } => {
            let set = if *fold {
                set.case_closure(unicode)
            } else {
                set.clone()
            };
            Some(if *negate { set.complement(max) } else { set })
        }
        Node::Capture { body, .. } => first_chars(body, unicode),
        Node::Repeat { body, min, .. } if *min > 0 => first_chars(body, unicode),
        Node::Seq(items) => {
            for item in items {
                match item {
                    Node::Empty
                    | Node::Start { .. }
                    | Node::End { .. }
                    | Node::Boundary { .. }
                    | Node::Look { .. } => {}
                    other => return first_chars(other, unicode),
                }
            }
            None
        }
        Node::Alt(alternatives) => {
            let mut union = CharSet::new();
            for alternative in alternatives {
                union.push_set(&first_chars(alternative, unicode)?);
            }
            union.normalize();
            Some(union)
        }
        _ => None,
    }
}

/// Whether every match of `node` starts with `^` without `m`.
fn anchored(node: &Node) -> bool {
    match node {
        Node::Start { multiline: false } => true,
        Node::Capture { body, .. } => anchored(body),
        Node::Seq(items) => items.first().is_some_and(anchored),
        Node::Alt(alternatives) => alternatives.iter().all(anchored),
        _ => false,
    }
}
