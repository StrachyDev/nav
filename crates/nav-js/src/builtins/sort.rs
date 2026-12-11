// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! V8's TimSort, step for step.
//!
//! Any stable sort gives the same result for a consistent comparison, but a
//! script's comparison may be inconsistent (`(a, b) => a - b` on mixed
//! types), and may observe the order of its calls. ECMAScript leaves both to
//! the engine; reproducing V8's algorithm, ported from
//! `third_party/v8/builtins/array-sort.tq`, makes them match Node.js.
//!
//! The comparison may fail; it is never trusted to be consistent, so no
//! index goes out of bounds whatever it answers.

use crate::Error;
use crate::value::JsValue;

/// Wins in a row before galloping.
const MIN_GALLOP: usize = 7;

/// Sorts `values` with `compare`, which returns a negative number when its
/// first argument goes first.
pub(super) fn sort(
    values: &mut [JsValue],
    compare: &mut dyn FnMut(&JsValue, &JsValue) -> Result<f64, Error>,
) -> Result<(), Error> {
    let length = values.len();
    if length < 2 {
        return Ok(());
    }
    let mut state = State {
        work: values,
        compare,
        runs: Vec::new(),
        min_gallop: MIN_GALLOP,
    };
    let mut remaining = length;
    let mut low = 0;
    let min_run = min_run_length(remaining);
    while remaining != 0 {
        let mut run = state.count_and_make_run(low, low + remaining)?;
        if run < min_run {
            let forced = min_run.min(remaining);
            state.binary_insertion_sort(low, low + run, low + forced)?;
            run = forced;
        }
        state.runs.push((low, run));
        state.merge_collapse()?;
        low += run;
        remaining -= run;
    }
    state.merge_force_collapse()
}

fn min_run_length(mut n: usize) -> usize {
    let mut r = 0;
    while n >= 64 {
        r |= n & 1;
        n >>= 1;
    }
    n + r
}

struct State<'a> {
    work: &'a mut [JsValue],
    compare: &'a mut dyn FnMut(&JsValue, &JsValue) -> Result<f64, Error>,
    /// Pending runs: base and length.
    runs: Vec<(usize, usize)>,
    min_gallop: usize,
}

impl State<'_> {
    fn order(&mut self, a: &JsValue, b: &JsValue) -> Result<f64, Error> {
        (self.compare)(a, b)
    }

    fn count_and_make_run(&mut self, low_arg: usize, high: usize) -> Result<usize, Error> {
        let low = low_arg + 1;
        if low == high {
            return Ok(1);
        }
        let mut run = 2;
        let element_low = self.work[low].clone();
        let element_before = self.work[low - 1].clone();
        let descending = self.order(&element_low, &element_before)? < 0.0;
        let mut previous = element_low;
        for index in low + 1..high {
            let current = self.work[index].clone();
            let order = self.order(&current, &previous)?;
            if descending {
                if order >= 0.0 {
                    break;
                }
            } else if order < 0.0 {
                break;
            }
            previous = current;
            run += 1;
        }
        if descending {
            self.work[low_arg..low_arg + run].reverse();
        }
        Ok(run)
    }

    fn binary_insertion_sort(
        &mut self,
        low: usize,
        start: usize,
        high: usize,
    ) -> Result<(), Error> {
        let mut start = if low == start { start + 1 } else { start };
        while start < high {
            let mut left = low;
            let mut right = start;
            let pivot = self.work[start].clone();
            while left < right {
                let middle = left + ((right - left) >> 1);
                let other = self.work[middle].clone();
                if self.order(&pivot, &other)? < 0.0 {
                    right = middle;
                } else {
                    left = middle + 1;
                }
            }
            self.work[left..=start].rotate_right(1);
            start += 1;
        }
        Ok(())
    }

    fn established(&self, n: usize) -> bool {
        if n < 2 {
            return true;
        }
        self.runs[n - 2].1 > self.runs[n - 1].1 + self.runs[n].1
    }

    fn merge_collapse(&mut self) -> Result<(), Error> {
        while self.runs.len() > 1 {
            let mut n = self.runs.len() - 2;
            if !self.established(n + 1) || !self.established(n) {
                if n > 0 && self.runs[n - 1].1 < self.runs[n + 1].1 {
                    n -= 1;
                }
                self.merge_at(n)?;
            } else if self.runs[n].1 <= self.runs[n + 1].1 {
                self.merge_at(n)?;
            } else {
                break;
            }
        }
        Ok(())
    }

    fn merge_force_collapse(&mut self) -> Result<(), Error> {
        while self.runs.len() > 1 {
            let mut n = self.runs.len() - 2;
            if n > 0 && self.runs[n - 1].1 < self.runs[n + 1].1 {
                n -= 1;
            }
            self.merge_at(n)?;
        }
        Ok(())
    }

    fn merge_at(&mut self, i: usize) -> Result<(), Error> {
        let (mut base_a, mut length_a) = self.runs[i];
        let (base_b, mut length_b) = self.runs[i + 1];
        self.runs[i].1 = length_a + length_b;
        self.runs.remove(i + 1);
        let key_right = self.work[base_b].clone();
        let k = gallop_right(self, Area::Work, &key_right, base_a, length_a, 0)?;
        base_a += k;
        length_a -= k;
        if length_a == 0 {
            return Ok(());
        }
        let key_left = self.work[base_a + length_a - 1].clone();
        length_b = gallop_left(self, Area::Work, &key_left, base_b, length_b, length_b - 1)?;
        if length_b == 0 {
            return Ok(());
        }
        if length_a <= length_b {
            self.merge_low(base_a, length_a, base_b, length_b)
        } else {
            self.merge_high(base_a, length_a, base_b, length_b)
        }
    }

    fn merge_low(
        &mut self,
        base_a: usize,
        mut length_a: usize,
        base_b: usize,
        mut length_b: usize,
    ) -> Result<(), Error> {
        let mut temp: Vec<JsValue> = self.work[base_a..base_a + length_a].to_vec();
        let mut dest = base_a;
        let mut cursor_temp = 0;
        let mut cursor_b = base_b;
        self.work[dest] = self.work[cursor_b].clone();
        dest += 1;
        cursor_b += 1;
        let outcome = 'merge: {
            length_b -= 1;
            if length_b == 0 {
                break 'merge Exit::Succeed;
            }
            if length_a == 1 {
                break 'merge Exit::CopyOther;
            }
            let mut min_gallop = self.min_gallop;
            loop {
                let mut wins_a = 0;
                let mut wins_b = 0;
                loop {
                    let b = self.work[cursor_b].clone();
                    if self.order(&b, &temp[cursor_temp])? < 0.0 {
                        self.work[dest] = b;
                        dest += 1;
                        cursor_b += 1;
                        wins_b += 1;
                        length_b -= 1;
                        wins_a = 0;
                        if length_b == 0 {
                            break 'merge Exit::Succeed;
                        }
                        if wins_b >= min_gallop {
                            break;
                        }
                    } else {
                        self.work[dest] = temp[cursor_temp].clone();
                        dest += 1;
                        cursor_temp += 1;
                        wins_a += 1;
                        length_a -= 1;
                        wins_b = 0;
                        if length_a == 1 {
                            break 'merge Exit::CopyOther;
                        }
                        if wins_a >= min_gallop {
                            break;
                        }
                    }
                }
                min_gallop += 1;
                let mut first = true;
                while wins_a >= MIN_GALLOP || wins_b >= MIN_GALLOP || first {
                    first = false;
                    min_gallop = min_gallop.saturating_sub(1).max(1);
                    self.min_gallop = min_gallop;
                    let key = self.work[cursor_b].clone();
                    wins_a =
                        gallop_right(self, Area::Temp(&mut temp), &key, cursor_temp, length_a, 0)?;
                    if wins_a > 0 {
                        self.work[dest..dest + wins_a]
                            .clone_from_slice(&temp[cursor_temp..cursor_temp + wins_a]);
                        dest += wins_a;
                        cursor_temp += wins_a;
                        length_a -= wins_a;
                        if length_a == 1 {
                            break 'merge Exit::CopyOther;
                        }
                        if length_a == 0 {
                            break 'merge Exit::Succeed;
                        }
                    }
                    self.work[dest] = self.work[cursor_b].clone();
                    dest += 1;
                    cursor_b += 1;
                    length_b -= 1;
                    if length_b == 0 {
                        break 'merge Exit::Succeed;
                    }
                    let key = temp[cursor_temp].clone();
                    wins_b = gallop_left(self, Area::Work, &key, cursor_b, length_b, 0)?;
                    if wins_b > 0 {
                        for offset in 0..wins_b {
                            self.work[dest + offset] = self.work[cursor_b + offset].clone();
                        }
                        dest += wins_b;
                        cursor_b += wins_b;
                        length_b -= wins_b;
                        if length_b == 0 {
                            break 'merge Exit::Succeed;
                        }
                    }
                    self.work[dest] = temp[cursor_temp].clone();
                    dest += 1;
                    cursor_temp += 1;
                    length_a -= 1;
                    if length_a == 1 {
                        break 'merge Exit::CopyOther;
                    }
                }
                min_gallop += 1;
                self.min_gallop = min_gallop;
            }
        };
        match outcome {
            Exit::Succeed => {
                self.work[dest..dest + length_a]
                    .clone_from_slice(&temp[cursor_temp..cursor_temp + length_a]);
            }
            Exit::CopyOther => {
                for offset in 0..length_b {
                    self.work[dest + offset] = self.work[cursor_b + offset].clone();
                }
                self.work[dest + length_b] =
                    std::mem::replace(&mut temp[cursor_temp], JsValue::Undefined);
            }
        }
        Ok(())
    }

    fn merge_high(
        &mut self,
        base_a: usize,
        mut length_a: usize,
        base_b: usize,
        mut length_b: usize,
    ) -> Result<(), Error> {
        let mut temp: Vec<JsValue> = self.work[base_b..base_b + length_b].to_vec();
        // Positions are kept one higher than V8's, which may reach -1.
        let mut dest = base_b + length_b;
        let mut cursor_temp = length_b;
        let mut cursor_a = base_a + length_a;
        self.work[dest - 1] = self.work[cursor_a - 1].clone();
        dest -= 1;
        cursor_a -= 1;
        let outcome = 'merge: {
            length_a -= 1;
            if length_a == 0 {
                break 'merge Exit::Succeed;
            }
            if length_b == 1 {
                break 'merge Exit::CopyOther;
            }
            let mut min_gallop = self.min_gallop;
            loop {
                let mut wins_a = 0;
                let mut wins_b = 0;
                loop {
                    let a = self.work[cursor_a - 1].clone();
                    if self.order(&temp[cursor_temp - 1], &a)? < 0.0 {
                        self.work[dest - 1] = a;
                        dest -= 1;
                        cursor_a -= 1;
                        wins_a += 1;
                        length_a -= 1;
                        wins_b = 0;
                        if length_a == 0 {
                            break 'merge Exit::Succeed;
                        }
                        if wins_a >= min_gallop {
                            break;
                        }
                    } else {
                        self.work[dest - 1] = temp[cursor_temp - 1].clone();
                        dest -= 1;
                        cursor_temp -= 1;
                        wins_b += 1;
                        length_b -= 1;
                        wins_a = 0;
                        if length_b == 1 {
                            break 'merge Exit::CopyOther;
                        }
                        if wins_b >= min_gallop {
                            break;
                        }
                    }
                }
                min_gallop += 1;
                let mut first = true;
                while wins_a >= MIN_GALLOP || wins_b >= MIN_GALLOP || first {
                    first = false;
                    min_gallop = min_gallop.saturating_sub(1).max(1);
                    self.min_gallop = min_gallop;
                    let key = temp[cursor_temp - 1].clone();
                    let k = gallop_right(self, Area::Work, &key, base_a, length_a, length_a - 1)?;
                    wins_a = length_a - k;
                    if wins_a > 0 {
                        dest -= wins_a;
                        cursor_a -= wins_a;
                        for offset in (0..wins_a).rev() {
                            self.work[dest + offset] = self.work[cursor_a + offset].clone();
                        }
                        length_a -= wins_a;
                        if length_a == 0 {
                            break 'merge Exit::Succeed;
                        }
                    }
                    self.work[dest - 1] = temp[cursor_temp - 1].clone();
                    dest -= 1;
                    cursor_temp -= 1;
                    length_b -= 1;
                    if length_b == 1 {
                        break 'merge Exit::CopyOther;
                    }
                    let key = self.work[cursor_a - 1].clone();
                    let k =
                        gallop_left(self, Area::Temp(&mut temp), &key, 0, length_b, length_b - 1)?;
                    wins_b = length_b - k;
                    if wins_b > 0 {
                        dest -= wins_b;
                        cursor_temp -= wins_b;
                        self.work[dest..dest + wins_b]
                            .clone_from_slice(&temp[cursor_temp..cursor_temp + wins_b]);
                        length_b -= wins_b;
                        if length_b == 1 {
                            break 'merge Exit::CopyOther;
                        }
                        if length_b == 0 {
                            break 'merge Exit::Succeed;
                        }
                    }
                    self.work[dest - 1] = self.work[cursor_a - 1].clone();
                    dest -= 1;
                    cursor_a -= 1;
                    length_a -= 1;
                    if length_a == 0 {
                        break 'merge Exit::Succeed;
                    }
                }
                min_gallop += 1;
                self.min_gallop = min_gallop;
            }
        };
        match outcome {
            Exit::Succeed => {
                if length_b > 0 {
                    let start = dest - length_b;
                    self.work[start..start + length_b].clone_from_slice(&temp[..length_b]);
                }
            }
            Exit::CopyOther => {
                dest -= length_a;
                cursor_a -= length_a;
                for offset in (0..length_a).rev() {
                    self.work[dest + offset] = self.work[cursor_a + offset].clone();
                }
                self.work[dest - 1] =
                    std::mem::replace(&mut temp[cursor_temp - 1], JsValue::Undefined);
            }
        }
        Ok(())
    }
}

/// How a merge ended: everything placed but the rest of the temporary
/// run, or one element of it left to put after (or before) the other run.
enum Exit {
    Succeed,
    CopyOther,
}

/// The array a gallop searches: the work array or the temporary run.
enum Area<'t> {
    Work,
    Temp(&'t mut Vec<JsValue>),
}

fn element(state: &State<'_>, area: &Area<'_>, index: usize) -> JsValue {
    match area {
        Area::Work => state.work[index].clone(),
        Area::Temp(temp) => temp[index].clone(),
    }
}

/// Where `key` goes in the sorted run `base..base + length`, before any
/// equal element; `hint` is where to start looking.
fn gallop_left(
    state: &mut State<'_>,
    area: Area<'_>,
    key: &JsValue,
    base: usize,
    length: usize,
    hint: usize,
) -> Result<usize, Error> {
    let length = length as isize;
    let hint = hint as isize;
    let at = |offset: isize| base as isize + offset;
    let mut last = 0isize;
    let mut offset = 1isize;
    let hinted = element(state, &area, at(hint) as usize);
    if state.order(&hinted, key)? < 0.0 {
        let max = length - hint;
        while offset < max {
            let other = element(state, &area, at(hint + offset) as usize);
            if state.order(&other, key)? >= 0.0 {
                break;
            }
            last = offset;
            offset = (offset << 1) + 1;
        }
        offset = offset.min(max);
        last += hint;
        offset += hint;
    } else {
        let max = hint + 1;
        while offset < max {
            let other = element(state, &area, at(hint - offset) as usize);
            if state.order(&other, key)? < 0.0 {
                break;
            }
            last = offset;
            offset = (offset << 1) + 1;
        }
        offset = offset.min(max);
        let previous = last;
        last = hint - offset;
        offset = hint - previous;
    }
    last += 1;
    while last < offset {
        let middle = last + ((offset - last) >> 1);
        let other = element(state, &area, at(middle) as usize);
        if state.order(&other, key)? < 0.0 {
            last = middle + 1;
        } else {
            offset = middle;
        }
    }
    Ok(offset as usize)
}

/// Where `key` goes in the sorted run `base..base + length`, after any
/// equal element; `hint` is where to start looking.
fn gallop_right(
    state: &mut State<'_>,
    area: Area<'_>,
    key: &JsValue,
    base: usize,
    length: usize,
    hint: usize,
) -> Result<usize, Error> {
    let length = length as isize;
    let hint = hint as isize;
    let at = |offset: isize| base as isize + offset;
    let mut last = 0isize;
    let mut offset = 1isize;
    let hinted = element(state, &area, at(hint) as usize);
    if state.order(key, &hinted)? < 0.0 {
        let max = hint + 1;
        while offset < max {
            let other = element(state, &area, at(hint - offset) as usize);
            if state.order(key, &other)? >= 0.0 {
                break;
            }
            last = offset;
            offset = (offset << 1) + 1;
        }
        offset = offset.min(max);
        let previous = last;
        last = hint - offset;
        offset = hint - previous;
    } else {
        let max = length - hint;
        while offset < max {
            let other = element(state, &area, at(hint + offset) as usize);
            if state.order(key, &other)? < 0.0 {
                break;
            }
            last = offset;
            offset = (offset << 1) + 1;
        }
        offset = offset.min(max);
        last += hint;
        offset += hint;
    }
    last += 1;
    while last < offset {
        let middle = last + ((offset - last) >> 1);
        let other = element(state, &area, at(middle) as usize);
        if state.order(key, &other)? < 0.0 {
            offset = middle;
        } else {
            last = middle + 1;
        }
    }
    Ok(offset as usize)
}
