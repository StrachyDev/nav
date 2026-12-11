// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Pieces shared by the two interpreters.

use std::sync::Arc;

use crate::heap::MemoryStats;
use crate::value::{JsValue, Value};
use crate::{Error, ErrorKind, Limits};

/// How a statement ended; `break` and `continue` carry their label.
pub(crate) enum Flow {
    Normal,
    Break(Option<Arc<str>>),
    Continue(Option<Arc<str>>),
    Return(JsValue),
}

/// What a loop does with how its body ended.
pub(crate) enum LoopStep {
    /// Go on with the next iteration.
    Next,
    /// Leave the loop normally.
    Exit,
    /// Leave the loop with this flow, for an outer statement.
    Propagate(Flow),
}

impl Flow {
    /// The effect of this flow out of a loop body, for a loop with these
    /// labels.
    pub(crate) fn in_loop(self, labels: &[Arc<str>]) -> LoopStep {
        match self {
            Flow::Normal | Flow::Continue(None) => LoopStep::Next,
            Flow::Break(None) => LoopStep::Exit,
            Flow::Continue(Some(label)) if labels.contains(&label) => LoopStep::Next,
            Flow::Break(Some(label)) if labels.contains(&label) => LoopStep::Exit,
            other => LoopStep::Propagate(other),
        }
    }
}

/// Operations executed, split by whether they had to look at the type of a
/// value at run time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Counters {
    pub(crate) typed: u64,
    pub(crate) dynamic: u64,
}

/// The result of a run and what it executed.
pub(crate) struct Outcome {
    pub(crate) value: Value,
    pub(crate) counters: Counters,
    pub(crate) memory: MemoryStats,
}

impl Limits {
    pub(crate) fn tick(self, steps: &mut u64) -> Result<(), Error> {
        *steps += 1;
        if *steps > self.max_steps {
            Err(Error::new(
                ErrorKind::Limit,
                "the script ran for too many steps",
            ))
        } else {
            Ok(())
        }
    }

    pub(crate) fn check_depth(self, depth: u32) -> Result<(), Error> {
        if depth >= self.call_depth() {
            Err(Error::new(ErrorKind::Limit, "too much recursion"))
        } else {
            Ok(())
        }
    }

    /// The call depth allowed, capped so that the interpreters stay within
    /// the stack of their thread whatever the caller asks for.
    pub(crate) fn call_depth(self) -> u32 {
        self.max_call_depth.min(MAX_CALL_DEPTH)
    }
}

const MAX_CALL_DEPTH: u32 = 1_000;
