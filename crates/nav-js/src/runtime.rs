// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Pieces shared by the two interpreters.

use std::sync::Arc;

use crate::builtins::promise::{self, Handler};
use crate::builtins::{self, Builtin};
use crate::heap::{self, MemoryStats, ObjectRef};
use crate::value::{JsValue, Value};
use crate::{Error, ErrorKind, Limits};

/// How a statement ended; `break` and `continue` carry their label.
pub(crate) enum Flow {
    Normal,
    Break(Option<Arc<str>>),
    Continue(Option<Arc<str>>),
    Return(JsValue),
    /// An async function stopped at an `await`: the path to it, and the
    /// promise it waits for.
    Suspend(Box<Suspension>),
}

/// Where a waiting async function stopped: at each level, from the
/// innermost, the index of the statement or of the part (branch, loop
/// body, case) that holds the `await`.
pub(crate) struct Suspension {
    pub(crate) path: Vec<u32>,
    pub(crate) awaited: ObjectRef,
}

/// What resuming an async function walks down to its `await`, and the
/// value or the reason the awaited promise settled with.
pub(crate) struct Resume {
    pub(crate) path: Vec<u32>,
    pub(crate) pos: usize,
    pub(crate) value: JsValue,
    pub(crate) rejected: bool,
}

impl Resume {
    /// The next index down the path.
    pub(crate) fn next(&mut self) -> Option<usize> {
        let index = *self.path.get(self.pos)?;
        self.pos += 1;
        Some(index as usize)
    }
}

impl Flow {
    /// The flow out of part `part` of a statement: a suspension records it.
    pub(crate) fn within(self, part: usize) -> Flow {
        match self {
            Flow::Suspend(mut suspension) => {
                suspension
                    .path
                    .push(u32::try_from(part).unwrap_or(u32::MAX));
                Flow::Suspend(suspension)
            }
            other => other,
        }
    }
}

/// The frame of an async function that waits, saved in a hidden array so
/// that reference counting frees it with the promise it waits for: the
/// function, its own promise, the code it runs, the path to its `await`
/// and its slots.
pub(crate) struct Saved {
    pub(crate) callee: Option<ObjectRef>,
    pub(crate) promise: ObjectRef,
    pub(crate) code: usize,
    /// The script of the code, for an interpreter that numbers functions
    /// by script.
    pub(crate) program: usize,
    pub(crate) path: Vec<u32>,
    pub(crate) locals: Vec<JsValue>,
}

impl Saved {
    /// Makes the function resume when `awaited` settles.
    pub(crate) fn wait(self, awaited: &ObjectRef) -> Result<(), Error> {
        let mut elements = Vec::with_capacity(5 + self.path.len() + self.locals.len());
        elements.push(self.callee.map_or(JsValue::Undefined, JsValue::Function));
        elements.push(JsValue::Object(self.promise));
        elements.push(JsValue::Number(self.code as f64));
        elements.push(JsValue::Number(self.program as f64));
        elements.push(JsValue::Number(self.path.len() as f64));
        elements.extend(
            self.path
                .iter()
                .map(|index| JsValue::Number(f64::from(*index))),
        );
        elements.extend(self.locals);
        let continuation = JsValue::Object(heap::new_array(elements)?);
        let fulfilled = promise::hidden_function(Builtin::AsyncFulfilled, continuation.clone(), 1)?;
        let rejected = promise::hidden_function(Builtin::AsyncRejected, continuation, 1)?;
        promise::perform_then(
            awaited,
            Handler::Function(fulfilled),
            Handler::Function(rejected),
            None,
        )
    }

    /// The frame a continuation saved.
    pub(crate) fn restore(continuation: &ObjectRef) -> Result<Self, Error> {
        let elements = heap::array_values(continuation);
        let number = |index: usize| match elements.get(index) {
            Some(JsValue::Number(number)) => Ok(*number as usize),
            _ => Err(Error::new(ErrorKind::Internal, "a broken continuation")),
        };
        let callee = match elements.first() {
            Some(JsValue::Function(function)) => Some(function.clone()),
            _ => None,
        };
        let Some(JsValue::Object(promise)) = elements.get(1).cloned() else {
            return Err(Error::new(
                ErrorKind::Internal,
                "a continuation without promise",
            ));
        };
        let code = number(2)?;
        let program = number(3)?;
        let length = number(4)?;
        let mut path = Vec::with_capacity(length);
        for index in 0..length {
            path.push(u32::try_from(number(5 + index)?).unwrap_or(u32::MAX));
        }
        Ok(Self {
            callee,
            promise,
            code,
            program,
            path,
            locals: elements
                .get(5 + length..)
                .map(<[JsValue]>::to_vec)
                .unwrap_or_default(),
        })
    }
}

/// Settles the promise of an async function from how its body ended:
/// fulfilled with what it returned, rejected with what it threw, or left
/// waiting. A limit or an unsupported construction ends the run.
pub(crate) fn settle_async(
    invoke: &mut dyn builtins::Invoke,
    flow: Result<Flow, Error>,
    promise: &ObjectRef,
    save: impl FnOnce(Vec<u32>) -> Saved,
) -> Result<(), Error> {
    match flow {
        Ok(Flow::Suspend(suspension)) => {
            let Suspension { mut path, awaited } = *suspension;
            path.reverse();
            save(path).wait(&awaited)
        }
        Ok(Flow::Return(value)) => promise::resolve(invoke, promise, value),
        Ok(_) => promise::resolve(invoke, promise, JsValue::Undefined),
        Err(error) if error.kind() == ErrorKind::Uncaught => {
            let reason = heap::caught(&error)?;
            promise::reject(promise, reason)
        }
        Err(error) => Err(error),
    }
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
