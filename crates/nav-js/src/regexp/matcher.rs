// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The backtracking matcher.
//!
//! It runs the instructions of [`Program`] over UTF-16 code units, reading
//! surrogate pairs as one code point with `u`. Choices to come back to and
//! the undo records of every slot it changes (capture groups, loop
//! counters) go on one heap-allocated stack, so the matcher never recurses
//! and backtracking restores exactly the state of the choice. A lookaround
//! leaves a marker on that stack: when its body matches, the choices above
//! the marker are dropped, which makes it atomic, and its undo records are
//! kept.
//!
//! Every instruction counts against the script's step budget, so that a
//! pattern that backtracks exponentially ends on a limit.

use super::charset::{self, canonical};
use super::compile::{Inst, Program, Test, open_slot};
use crate::{Error, ErrorKind};

/// An unset slot.
pub(crate) const NONE: u32 = u32::MAX;
/// Work units, in the sense of [`crate::builtins::Invoke::charge`], of one
/// instruction.
const WORK_PER_INSTRUCTION: usize = 8;
/// Instructions between two charges.
const CHARGE_INTERVAL: usize = 1 << 10;
/// Most frames on the backtracking stack.
const MAX_FRAMES: usize = 1 << 22;

/// What the matcher may come back to.
#[derive(Clone, Copy, Debug)]
enum Frame {
    /// Another way to go on.
    Alternative { pc: u32, pos: u32 },
    /// The value a slot had before a change.
    Undo { slot: u32, old: u32 },
    /// The start of a lookaround: when backtracking reaches it, its body
    /// failed, which a negative lookaround goes on from at `exit`.
    Look { exit: u32, pos: u32, negate: bool },
    /// A greedy [`Inst::Star`] that can give characters back, down to
    /// `limit`; `pc` follows it.
    Greedy {
        pc: u32,
        pos: u32,
        limit: u32,
        backward: bool,
    },
    /// A lazy [`Inst::Star`] at `inst` that can take one more character.
    Lazy { inst: u32, pos: u32, count: u32 },
}

/// Something that counts work against the step budget.
pub(crate) type Meter<'a> = dyn FnMut(usize) -> Result<(), Error> + 'a;

struct Vm<'a, 'm> {
    program: &'a Program,
    input: &'a [u16],
    slots: Vec<u32>,
    stack: Vec<Frame>,
    steps: usize,
    meter: &'a mut Meter<'m>,
}

fn is_lead(unit: u16) -> bool {
    (0xd800..0xdc00).contains(&unit)
}

fn is_trail(unit: u16) -> bool {
    (0xdc00..0xe000).contains(&unit)
}

fn combine(lead: u16, trail: u16) -> u32 {
    0x10000 + ((u32::from(lead) - 0xd800) << 10) + (u32::from(trail) - 0xdc00)
}

/// The character at `pos` and the position after it. With `unicode`, no
/// character is read from the middle of a surrogate pair, as in V8, which
/// matches a lone trail surrogate only when no lead precedes it.
fn read_forward(input: &[u16], unicode: bool, pos: u32) -> Option<(u32, u32)> {
    let index = pos as usize;
    let unit = *input.get(index)?;
    if unicode {
        if is_lead(unit)
            && let Some(&trail) = input.get(index + 1)
            && is_trail(trail)
        {
            return Some((combine(unit, trail), pos + 2));
        }
        if is_trail(unit) && index > 0 && is_lead(input[index - 1]) {
            return None;
        }
    }
    Some((u32::from(unit), pos + 1))
}

/// The character before `pos` and the position before it; with `unicode`,
/// none from the middle of a surrogate pair.
fn read_backward(input: &[u16], unicode: bool, pos: u32) -> Option<(u32, u32)> {
    let index = pos as usize;
    if index == 0 {
        return None;
    }
    let unit = input[index - 1];
    if unicode {
        if is_trail(unit) && index >= 2 && is_lead(input[index - 2]) {
            return Some((combine(input[index - 2], unit), pos - 2));
        }
        if is_lead(unit) && input.get(index).is_some_and(|&next| is_trail(next)) {
            return None;
        }
    }
    Some((u32::from(unit), pos - 1))
}

/// Whether `pos` is between the two halves of a surrogate pair.
pub(super) fn inside_pair(input: &[u16], pos: usize) -> bool {
    pos > 0 && input.get(pos).is_some_and(|&unit| is_trail(unit)) && is_lead(input[pos - 1])
}

/// The position after the character at `pos`, as `AdvanceStringIndex`.
pub(super) fn advance(input: &[u16], unicode: bool, pos: usize) -> usize {
    match read_forward(input, unicode, u32::try_from(pos).unwrap_or(u32::MAX)) {
        Some((_, next)) => next as usize,
        None => pos + 1,
    }
}

impl Vm<'_, '_> {
    /// Counts `count` instructions, charging them in batches.
    fn tick(&mut self, count: usize) -> Result<(), Error> {
        self.steps += count;
        if self.steps >= CHARGE_INTERVAL {
            let steps = std::mem::take(&mut self.steps);
            (self.meter)(steps * WORK_PER_INSTRUCTION)?;
        }
        Ok(())
    }

    /// Pushes a frame, within the limit of the stack.
    fn push(&mut self, frame: Frame) -> Result<(), Error> {
        if self.stack.len() >= MAX_FRAMES {
            return Err(Error::new(
                ErrorKind::Limit,
                "a regular expression backtracked too deeply",
            ));
        }
        self.stack.push(frame);
        Ok(())
    }

    /// Changes a slot, recording how to undo it.
    fn set(&mut self, slot: usize, value: u32) -> Result<(), Error> {
        let old = self.slots[slot];
        if old != value {
            self.push(Frame::Undo {
                slot: slot as u32,
                old,
            })?;
            self.slots[slot] = value;
        }
        Ok(())
    }

    /// Whether `c` passes `test`.
    fn matches(&self, test: Test, c: u32) -> bool {
        match test {
            Test::Char(expected) => c == expected,
            Test::Set(set) => self.program.sets[set as usize].contains(c),
            Test::Any => true,
        }
    }

    /// The position after one character matching `test`, if there is one.
    fn step(&self, test: Test, pos: u32, backward: bool) -> Option<u32> {
        let unicode = self.program.unicode;
        let (c, next) = if backward {
            read_backward(self.input, unicode, pos)?
        } else {
            read_forward(self.input, unicode, pos)?
        };
        self.matches(test, c).then_some(next)
    }

    /// Pops frames until one gives a way to go on: its instruction and
    /// position.
    fn backtrack(&mut self) -> Result<Option<(u32, u32)>, Error> {
        while let Some(frame) = self.stack.pop() {
            self.tick(1)?;
            match frame {
                Frame::Alternative { pc, pos } => return Ok(Some((pc, pos))),
                Frame::Undo { slot, old } => self.slots[slot as usize] = old,
                Frame::Look { exit, pos, negate } => {
                    if negate {
                        return Ok(Some((exit, pos)));
                    }
                }
                Frame::Greedy {
                    pc,
                    pos,
                    limit,
                    backward,
                } => {
                    let unicode = self.program.unicode;
                    let back = if backward {
                        read_forward(self.input, unicode, pos).map(|(_, next)| next)
                    } else {
                        read_backward(self.input, unicode, pos).map(|(_, next)| next)
                    };
                    let Some(back) = back else {
                        continue;
                    };
                    if back != limit {
                        self.stack.push(Frame::Greedy {
                            pc,
                            pos: back,
                            limit,
                            backward,
                        });
                    }
                    return Ok(Some((pc, back)));
                }
                Frame::Lazy { inst, pos, count } => {
                    let Inst::Star {
                        test,
                        max,
                        backward,
                        ..
                    } = self.program.insts[inst as usize]
                    else {
                        return Err(Error::new(ErrorKind::Internal, "a lazy loop lost its star"));
                    };
                    let Some(next) = self.step(test, pos, backward) else {
                        continue;
                    };
                    if count + 1 < max {
                        self.stack.push(Frame::Lazy {
                            inst,
                            pos: next,
                            count: count + 1,
                        });
                    }
                    return Ok(Some((inst + 1, next)));
                }
            }
        }
        Ok(None)
    }

    /// Compares the text of a capture with the text at `pos`, forwards or
    /// backwards: the position after it, if it matches.
    fn backreference(
        &self,
        start: u32,
        end: u32,
        pos: u32,
        fold: bool,
        backward: bool,
    ) -> Option<u32> {
        let length = end - start;
        let (from, to) = if backward {
            (pos.checked_sub(length)?, pos)
        } else {
            let to = pos.checked_add(length)?;
            if to as usize > self.input.len() {
                return None;
            }
            (pos, to)
        };
        let captured = &self.input[start as usize..end as usize];
        let here = &self.input[from as usize..to as usize];
        let same = if !fold {
            captured == here
        } else if !self.program.unicode {
            captured.iter().zip(here).all(|(&a, &b)| {
                a == b || canonical(u32::from(a), false) == canonical(u32::from(b), false)
            })
        } else {
            let (mut i, mut j) = (0u32, 0u32);
            loop {
                match (read_forward(captured, true, i), read_forward(here, true, j)) {
                    (None, None) => break true,
                    (Some((a, next_i)), Some((b, next_j))) => {
                        if a != b && canonical(a, true) != canonical(b, true) {
                            break false;
                        }
                        i = next_i;
                        j = next_j;
                    }
                    _ => break false,
                }
            }
        };
        same.then_some(if backward { from } else { to })
    }

    /// Runs the program from `start`: whether it matched. Every slot is
    /// unset when it starts: a failed attempt undoes all it wrote, so the
    /// slots are not reset for each start position.
    fn attempt(&mut self, start: u32) -> Result<bool, Error> {
        debug_assert!(self.stack.is_empty() && self.slots.iter().all(|&slot| slot == NONE));
        let program = self.program;
        let input = self.input;
        let length = u32::try_from(input.len()).unwrap_or(u32::MAX);
        let groups = program.groups;
        let mut pc: u32 = 0;
        let mut pos: u32 = start;
        loop {
            self.tick(1)?;
            let ok = match program.insts[pc as usize] {
                Inst::Consume { test, backward } => match self.step(test, pos, backward) {
                    Some(next) => {
                        pos = next;
                        pc += 1;
                        true
                    }
                    None => false,
                },
                Inst::Start => {
                    pc += 1;
                    pos == 0
                }
                Inst::StartLine => {
                    pc += 1;
                    pos == 0 || charset::is_line_terminator(u32::from(input[pos as usize - 1]))
                }
                Inst::End => {
                    pc += 1;
                    pos == length
                }
                Inst::EndLine => {
                    pc += 1;
                    pos == length || charset::is_line_terminator(u32::from(input[pos as usize]))
                }
                Inst::Boundary {
                    negate,
                    unicode_fold,
                } => {
                    pc += 1;
                    let before = pos > 0
                        && charset::is_word(u32::from(input[pos as usize - 1]), unicode_fold);
                    let after = pos < length
                        && charset::is_word(u32::from(input[pos as usize]), unicode_fold);
                    (before != after) != negate
                }
                Inst::Jump(target) => {
                    pc = target;
                    true
                }
                Inst::Split(alternative) => {
                    self.push(Frame::Alternative {
                        pc: alternative,
                        pos,
                    })?;
                    pc += 1;
                    true
                }
                Inst::Open(group) => {
                    self.set(open_slot(groups, group), pos)?;
                    pc += 1;
                    true
                }
                Inst::Close { group, backward } => {
                    let open = self.slots[open_slot(groups, group)];
                    let (from, to) = if backward { (pos, open) } else { (open, pos) };
                    self.set(group as usize * 2, from)?;
                    self.set(group as usize * 2 + 1, to)?;
                    pc += 1;
                    true
                }
                Inst::BackRef {
                    list,
                    fold,
                    backward,
                } => {
                    let groups = &program.references[list as usize];
                    self.tick(groups.len())?;
                    let found = groups
                        .iter()
                        .find(|&&group| self.slots[group as usize * 2] != NONE);
                    match found {
                        None => {
                            pc += 1;
                            true
                        }
                        Some(&group) => {
                            let from = self.slots[group as usize * 2];
                            let to = self.slots[group as usize * 2 + 1];
                            self.tick((to - from) as usize)?;
                            match self.backreference(from, to, pos, fold, backward) {
                                Some(next) => {
                                    pos = next;
                                    pc += 1;
                                    true
                                }
                                None => false,
                            }
                        }
                    }
                }
                Inst::LookStart { slot, negate, exit } => {
                    let depth = u32::try_from(self.stack.len()).unwrap_or(u32::MAX);
                    let old = self.slots[slot as usize];
                    self.push(Frame::Undo { slot, old })?;
                    self.slots[slot as usize] = depth + 1;
                    self.push(Frame::Look { exit, pos, negate })?;
                    pc += 1;
                    true
                }
                Inst::LookEnd { slot, negate } => {
                    let base = self.slots[slot as usize] as usize;
                    let Some(Frame::Look { pos: saved, .. }) = self.stack.get(base).copied() else {
                        return Err(Error::new(
                            ErrorKind::Internal,
                            "a lookaround lost its marker",
                        ));
                    };
                    if negate {
                        // The body matched: undo it, and the lookaround fails.
                        while self.stack.len() > base {
                            if let Some(Frame::Undo { slot, old }) = self.stack.pop() {
                                self.slots[slot as usize] = old;
                            }
                        }
                        false
                    } else {
                        // Atomic: drop the choices of the body, keep its
                        // undo records.
                        let mut write = base;
                        for read in base + 1..self.stack.len() {
                            if let Frame::Undo { .. } = self.stack[read] {
                                self.stack[write] = self.stack[read];
                                write += 1;
                            }
                        }
                        self.tick(self.stack.len() - base)?;
                        self.stack.truncate(write);
                        pos = saved;
                        pc += 1;
                        true
                    }
                }
                Inst::RepeatInit { counter } => {
                    self.set(counter as usize, 0)?;
                    pc += 1;
                    true
                }
                Inst::RepeatLoop {
                    counter,
                    min,
                    max,
                    greedy,
                    exit,
                } => {
                    let count = self.slots[counter as usize];
                    if count < min {
                        pc += 1;
                    } else if count >= max {
                        pc = exit;
                    } else if greedy {
                        self.push(Frame::Alternative { pc: exit, pos })?;
                        pc += 1;
                    } else {
                        self.push(Frame::Alternative { pc: pc + 1, pos })?;
                        pc = exit;
                    }
                    true
                }
                Inst::RepeatBody { mark, first, last } => {
                    self.set(mark as usize, pos)?;
                    for group in first..=last {
                        let group = group as usize;
                        if self.slots[group * 2] != NONE {
                            self.set(group * 2, NONE)?;
                            self.set(group * 2 + 1, NONE)?;
                        }
                    }
                    pc += 1;
                    true
                }
                Inst::RepeatEnd {
                    counter,
                    mark,
                    min,
                    head,
                } => {
                    let count = self.slots[counter as usize];
                    if count >= min && pos == self.slots[mark as usize] {
                        false
                    } else {
                        self.set(counter as usize, count.saturating_add(1))?;
                        pc = head;
                        true
                    }
                }
                Inst::Star {
                    test,
                    min,
                    max,
                    greedy,
                    backward,
                } => {
                    let mut count = 0u32;
                    let mut here = pos;
                    let mut ok = true;
                    while count < min {
                        match self.step(test, here, backward) {
                            Some(next) => {
                                here = next;
                                count += 1;
                            }
                            None => {
                                ok = false;
                                break;
                            }
                        }
                    }
                    self.tick(count as usize)?;
                    if ok {
                        if greedy {
                            let limit = here;
                            while count < max {
                                match self.step(test, here, backward) {
                                    Some(next) => {
                                        here = next;
                                        count += 1;
                                    }
                                    None => break,
                                }
                            }
                            self.tick((count - min) as usize)?;
                            if here != limit {
                                self.push(Frame::Greedy {
                                    pc: pc + 1,
                                    pos: here,
                                    limit,
                                    backward,
                                })?;
                            }
                        } else if count < max {
                            self.push(Frame::Lazy {
                                inst: pc,
                                pos: here,
                                count,
                            })?;
                        }
                        pos = here;
                        pc += 1;
                    }
                    ok
                }
                Inst::Match => {
                    self.slots[0] = start;
                    self.slots[1] = pos;
                    return Ok(true);
                }
            };
            if !ok {
                match self.backtrack()? {
                    Some((next_pc, next_pos)) => {
                        pc = next_pc;
                        pos = next_pos;
                    }
                    None => return Ok(false),
                }
            }
        }
    }
}

/// Looks for a match at `start` or, unless `sticky`, after it. On success,
/// returns two slots per group, the whole match first: its start and end,
/// or [`NONE`] for a group that did not take part.
pub(super) fn run(
    program: &Program,
    input: &[u16],
    start: usize,
    sticky: bool,
    meter: &mut Meter<'_>,
) -> Result<Option<Vec<u32>>, Error> {
    let length = input.len();
    if start > length {
        return Ok(None);
    }
    if program.anchored && start > 0 {
        return Ok(None);
    }
    let mut vm = Vm {
        program,
        input,
        slots: vec![NONE; program.slots],
        stack: Vec::new(),
        steps: 0,
        meter,
    };
    let mut start = start;
    let result = loop {
        if !sticky && let Some(first) = &program.first {
            // Skip the positions no match can start at.
            let mut skipped = 0;
            while let Some((c, next)) = read_forward(
                input,
                program.unicode,
                u32::try_from(start).unwrap_or(u32::MAX),
            ) {
                if first.contains(c) {
                    break;
                }
                start = next as usize;
                skipped += 1;
            }
            vm.tick(skipped)?;
            if start >= length {
                break None;
            }
        }
        if vm.attempt(u32::try_from(start).unwrap_or(u32::MAX))? {
            break Some(vm.slots[..program.groups * 2].to_vec());
        }
        if sticky || program.anchored || start >= length {
            break None;
        }
        // V8 tries every code unit, `u` or not: from the middle of a pair
        // nothing is read, but an assertion or an empty match may hold.
        start += 1;
    };
    let steps = vm.steps;
    (vm.meter)(steps * WORK_PER_INSTRUCTION)?;
    Ok(result)
}
