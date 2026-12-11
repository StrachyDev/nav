// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Pieces shared by the two interpreters.

use crate::heap::MemoryStats;
use crate::value::{JsValue, Value};
use crate::{Error, ErrorKind, Limits};

/// How a statement ended.
pub(crate) enum Flow {
    Normal,
    Break,
    Continue,
    Return(JsValue),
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
