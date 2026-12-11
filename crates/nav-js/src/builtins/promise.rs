// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `Promise`, the microtask queue and `queueMicrotask`.
//!
//! A promise is an object of the built-in kind [`Internal::Promise`]. Its
//! elements hold its state, its result, its flags and the reactions waiting
//! for it, so that reference counting and the cycle pass see every value it
//! keeps. The algorithms follow ECMAScript step by step, and with them the
//! order of the jobs, which V8 follows too: a reaction costs one job, a
//! thenable resolution two more.
//!
//! The functions the algorithms create with hidden state (resolving
//! functions, the callbacks of `finally`, the element functions of the
//! combinators) are bound functions, nameless, over a hidden built-in: the
//! state rides as the bound `this`, which no script can reach, and the
//! interpreters call them like any bound function.
//!
//! Jobs wait in the heap ([`Microtasks`]), a root of the run dropped when it
//! ends. Both interpreters run them with [`run_jobs`] once the top-level
//! code completes.
//!
//! Only the intrinsic `Promise` builds promises: subclasses and species
//! constructors would run a constructor of the script for every derived
//! promise, which is refused until classes come.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use super::{Args, Builtin, ErrorType, Global, Invoke, WORK_PER_STEP, index_key, type_error};
use crate::heap::{self, Callable, Internal, ObjectRef, PropertyKey};
use crate::number::number_to_string;
use crate::value::{self, JsValue};
use crate::{Error, ErrorKind};

/// The elements of a promise: its state, its result, its flags, the key of
/// its rejection while no handler took it, then three per reaction.
const STATE: usize = 0;
const RESULT: usize = 1;
const FLAGS: usize = 2;
const TRACKED: usize = 3;
const REACTIONS: usize = 4;

const PENDING: f64 = 0.0;
const FULFILLED: f64 = 1.0;
const REJECTED: f64 = 2.0;

/// Its own resolving functions, those `new Promise` gives the executor or
/// that settle a derived promise, were used.
const ALREADY_RESOLVED: u32 = 1;
/// `[[PromiseIsHandled]]`.
const HANDLED: u32 = 2;

/// The microtask queue of a run and the rejected promises no handler took
/// yet, which the heap keeps as roots until the run ends.
#[derive(Default)]
pub(crate) struct Microtasks {
    jobs: VecDeque<Job>,
    /// The reasons of the rejections no handler took, by order of rejection.
    rejections: BTreeMap<u64, JsValue>,
    next_rejection: u64,
    /// Whether a job runs with no function of the script under way: an
    /// error made then has no frames in its stack, as in V8.
    in_job: bool,
}

impl Microtasks {
    /// An empty queue, for the heap's thread-local.
    pub(crate) const fn new() -> Self {
        Self {
            jobs: VecDeque::new(),
            rejections: BTreeMap::new(),
            next_rejection: 0,
            in_job: false,
        }
    }
}

/// A job of the microtask queue.
enum Job {
    /// `PromiseReactionJob`: runs `handler` (when empty, passes `argument`
    /// on) and settles `derived`, if any, with its outcome.
    Reaction {
        handler: JsValue,
        derived: JsValue,
        argument: JsValue,
        rejected: bool,
    },
    /// `PromiseResolveThenableJob`: calls `then` on `thenable` with fresh
    /// resolving functions for `promise`.
    Thenable {
        promise: ObjectRef,
        thenable: JsValue,
        then: JsValue,
    },
    /// A `queueMicrotask` callback.
    Callback(JsValue),
}

/// What a reaction runs when its promise settles.
pub(crate) enum Handler {
    /// A value of the script: called when it is a function; anything else
    /// passes the value or the reason on, as `then` does with a missing
    /// callback.
    Function(JsValue),
    /// An internal continuation, such as an `await` waiting in its async
    /// function: the job calls [`Invoke::resume`] with this id.
    #[allow(dead_code, reason = "made by `await`, which comes next")]
    Continuation(u64),
}

impl Handler {
    /// How a reaction keeps it: a function, `undefined` for none, or the
    /// number of a continuation (ids stay below 2^53).
    fn stored(self) -> JsValue {
        match self {
            Handler::Function(function @ JsValue::Function(_)) => function,
            Handler::Function(_) => JsValue::Undefined,
            Handler::Continuation(id) => JsValue::Number(id as f64),
        }
    }
}

/// The state of a promise, for `console.log`.
pub(crate) enum Settled {
    Pending,
    Fulfilled(JsValue),
    Rejected(JsValue),
}

fn name(text: &str) -> PropertyKey {
    PropertyKey::Name(Arc::from(text))
}

fn internal(message: &str) -> Error {
    Error::new(ErrorKind::Internal, message)
}

/// The promise `value` is, if it is one.
fn promise_of(value: &JsValue) -> Option<&ObjectRef> {
    match value {
        JsValue::Object(object) if heap::internal_kind(object) == Some(Internal::Promise) => {
            Some(object)
        }
        _ => None,
    }
}

/// Whether `value` is the intrinsic `Promise`; built-in function objects
/// are unique in a run.
fn is_promise_constructor(value: &JsValue) -> bool {
    matches!(value, JsValue::Function(function)
        if matches!(heap::callable(function), Ok(Callable::Builtin(Builtin::PromiseConstructor))))
}

fn number_slot(object: &ObjectRef, index: usize) -> f64 {
    match heap::internal_slot(object, index) {
        JsValue::Number(number) => number,
        _ => 0.0,
    }
}

fn flags(promise: &ObjectRef) -> u32 {
    number_slot(promise, FLAGS) as u32
}

fn set_flag(promise: &ObjectRef, flag: u32) {
    let flags = flags(promise) | flag;
    heap::set_internal_slot(promise, FLAGS, JsValue::Number(f64::from(flags)));
}

/// A new pending promise inheriting from `Promise.prototype`.
pub(crate) fn new_promise() -> Result<ObjectRef, Error> {
    let prototype = heap::global(Global::PromisePrototype)?;
    let Some(prototype) = prototype.as_object() else {
        return Err(internal("Promise.prototype is no object"));
    };
    let promise = heap::new_internal_object(Internal::Promise, prototype)?;
    heap::array_push(
        &promise,
        vec![
            JsValue::Number(PENDING),
            JsValue::Undefined,
            JsValue::Number(0.0),
            JsValue::Undefined,
        ],
    )?;
    Ok(promise)
}

/// The state of `object`, if it is a promise.
pub(crate) fn settled(object: &ObjectRef) -> Option<Settled> {
    if heap::internal_kind(object) != Some(Internal::Promise) {
        return None;
    }
    let state = number_slot(object, STATE);
    Some(if state == FULFILLED {
        Settled::Fulfilled(heap::internal_slot(object, RESULT))
    } else if state == REJECTED {
        Settled::Rejected(heap::internal_slot(object, RESULT))
    } else {
        Settled::Pending
    })
}

fn enqueue(job: Job) {
    heap::microtasks(|queue| queue.jobs.push_back(job));
}

/// Runs the jobs of the microtask queue, the ones they queue included, until
/// it is empty; each costs a step of the limit. Then a rejection no handler
/// took fails the run, the first one first, like an uncaught exception: the
/// default of Node.js. An exception that escapes a `queueMicrotask` callback
/// ends the run at once, like one that escapes the top-level code.
pub(crate) fn run_jobs(invoke: &mut dyn Invoke) -> Result<(), Error> {
    while let Some(job) = heap::microtasks(|queue| queue.jobs.pop_front()) {
        invoke.charge(WORK_PER_STEP)?;
        heap::microtasks(|queue| queue.in_job = true);
        match job {
            Job::Reaction {
                handler,
                derived,
                argument,
                rejected,
            } => reaction_job(invoke, &handler, &derived, argument, rejected)?,
            Job::Thenable {
                promise,
                thenable,
                then,
            } => thenable_job(invoke, &promise, thenable, &then)?,
            Job::Callback(callback) => {
                call_value(invoke, &callback, JsValue::Undefined, Vec::new())?;
            }
        }
    }
    heap::microtasks(|queue| queue.in_job = false);
    let unhandled = heap::microtasks(|queue| queue.rejections.pop_first());
    match unhandled {
        Some((_, reason)) => Err(heap::throw(reason)),
        None => Ok(()),
    }
}

/// What a call threw, as the value a `catch` would get; errors that are not
/// exceptions (limits, unsupported constructions) go on.
fn exception(error: Error) -> Result<JsValue, Error> {
    if error.kind() == ErrorKind::Uncaught {
        heap::caught(&error)
    } else {
        Err(error)
    }
}

/// `NewPromiseReactionJob`, run.
fn reaction_job(
    invoke: &mut dyn Invoke,
    handler: &JsValue,
    derived: &JsValue,
    argument: JsValue,
    rejected: bool,
) -> Result<(), Error> {
    let outcome = match handler {
        JsValue::Undefined if rejected => Err(argument),
        JsValue::Undefined => Ok(argument),
        JsValue::Number(id) => {
            // A continuation resumes code of the script.
            let outer = heap::microtasks(|queue| std::mem::replace(&mut queue.in_job, false));
            let result = invoke.resume(*id as u64, argument, rejected);
            heap::microtasks(|queue| queue.in_job = outer);
            match result {
                Ok(value) => Ok(value),
                Err(error) => Err(exception(error)?),
            }
        }
        handler => match call_value(invoke, handler, JsValue::Undefined, vec![argument]) {
            Ok(value) => Ok(value),
            Err(error) => Err(exception(error)?),
        },
    };
    let Some(derived) = promise_of(derived) else {
        return Ok(());
    };
    match outcome {
        Ok(value) => resolve(invoke, derived, value),
        Err(reason) => reject(derived, reason),
    }
}

/// `NewPromiseResolveThenableJob`, run.
fn thenable_job(
    invoke: &mut dyn Invoke,
    promise: &ObjectRef,
    thenable: JsValue,
    then: &JsValue,
) -> Result<(), Error> {
    let state = JsValue::Object(heap::new_array(vec![
        JsValue::Object(promise.clone()),
        JsValue::Boolean(false),
    ])?);
    let resolve_function = hidden_function(Builtin::PromiseResolveFunction, state.clone(), 1)?;
    let reject_function = hidden_function(Builtin::PromiseRejectFunction, state.clone(), 1)?;
    if let Err(error) = call_value(
        invoke,
        then,
        thenable,
        vec![resolve_function, reject_function],
    ) {
        let reason = exception(error)?;
        if let Some(promise) = claim(&state)? {
            reject_promise(&promise, reason)?;
        }
    }
    Ok(())
}

/// Calls `callee`, which a job may call with no function of the script
/// under way: a function of the script puts one there until it returns.
fn call_value(
    invoke: &mut dyn Invoke,
    callee: &JsValue,
    this: JsValue,
    args: Vec<JsValue>,
) -> Result<JsValue, Error> {
    let script = runs_script(callee);
    let outer = heap::microtasks(|queue| {
        let outer = queue.in_job;
        queue.in_job = outer && !script;
        outer
    });
    let result = invoke.invoke(callee, this, args, "callback");
    heap::microtasks(|queue| queue.in_job = outer);
    result
}

/// Whether calling `callee` runs a function of the script, through bound
/// functions.
fn runs_script(callee: &JsValue) -> bool {
    let mut current = callee.clone();
    for _ in 0..MAX_CHAIN {
        let JsValue::Function(function) = &current else {
            return false;
        };
        match heap::callable(function) {
            Ok(Callable::Script { .. }) => return true,
            Ok(Callable::Bound { .. }) => match heap::bound_parts(function) {
                Ok((target, _, _)) => current = target,
                Err(_) => return false,
            },
            _ => return false,
        }
    }
    false
}

/// An error the promise machinery makes: with no function of the script
/// under way, its stack has no frames, as V8 shows it.
fn machine_error(error: JsValue) -> Result<JsValue, Error> {
    if heap::microtasks(|queue| queue.in_job)
        && let JsValue::Object(object) = &error
    {
        let text = heap::error_to_string(object)?;
        heap::set_error_stack(object, JsValue::String(text));
    }
    Ok(error)
}

/// A function of the script's view, nameless, whose calls run `builtin`
/// with `state` as `this`.
pub(crate) fn hidden_function(
    builtin: Builtin,
    state: JsValue,
    length: u32,
) -> Result<JsValue, Error> {
    let target = heap::builtin_function(builtin)?;
    let callable = Callable::Bound {
        depth: 0,
        base: Arc::from(""),
        length,
    };
    Ok(JsValue::Function(heap::new_function(
        callable,
        vec![target, state],
    )?))
}

/// The resolving functions a promise starts with: they share its own
/// already-resolved flag.
fn own_resolving_functions(promise: &ObjectRef) -> Result<(JsValue, JsValue), Error> {
    let state = JsValue::Object(promise.clone());
    Ok((
        hidden_function(Builtin::PromiseResolveFunction, state.clone(), 1)?,
        hidden_function(Builtin::PromiseRejectFunction, state, 1)?,
    ))
}

/// Marks the resolving functions of `state` used, and returns their
/// promise; `None` when they already were. `state` is the promise itself
/// for its own functions, `[promise, used]` for those of a thenable job.
fn claim(state: &JsValue) -> Result<Option<ObjectRef>, Error> {
    let Some(state) = state.as_object() else {
        return Err(internal("resolving functions lost their state"));
    };
    if heap::internal_kind(state) == Some(Internal::Promise) {
        if flags(state) & ALREADY_RESOLVED != 0 {
            return Ok(None);
        }
        set_flag(state, ALREADY_RESOLVED);
        return Ok(Some(state.clone()));
    }
    if matches!(heap::internal_slot(state, 1), JsValue::Boolean(true)) {
        return Ok(None);
    }
    heap::set_internal_slot(state, 1, JsValue::Boolean(true));
    match heap::internal_slot(state, 0) {
        JsValue::Object(promise) => Ok(Some(promise)),
        _ => Err(internal("resolving functions lost their promise")),
    }
}

/// Resolves `promise` as its own resolve function does: nothing once it
/// was resolved or rejected; a thenable is followed, which takes two more
/// jobs than a plain value.
pub(crate) fn resolve(
    invoke: &mut dyn Invoke,
    promise: &ObjectRef,
    resolution: JsValue,
) -> Result<(), Error> {
    match claim(&JsValue::Object(promise.clone()))? {
        Some(promise) => resolve_with(invoke, &promise, resolution),
        None => Ok(()),
    }
}

/// Rejects `promise` as its own reject function does: nothing once it was
/// resolved or rejected.
pub(crate) fn reject(promise: &ObjectRef, reason: JsValue) -> Result<(), Error> {
    match claim(&JsValue::Object(promise.clone()))? {
        Some(promise) => reject_promise(&promise, reason),
        None => Ok(()),
    }
}

/// The steps of a resolve function after its flag: `promise` resolved with
/// `resolution`.
fn resolve_with(
    invoke: &mut dyn Invoke,
    promise: &ObjectRef,
    resolution: JsValue,
) -> Result<(), Error> {
    let Some(object) = resolution.as_object() else {
        return fulfill_promise(promise, resolution);
    };
    if object.ptr_eq(promise) {
        let error = machine_error(super::make_error(
            ErrorType::TypeError,
            "Chaining cycle detected for promise #<Promise>",
        )?)?;
        return reject_promise(promise, error);
    }
    let then = match super::get(invoke, &resolution, &name("then")) {
        Ok(then) => then,
        Err(error) => {
            let reason = exception(error)?;
            return reject_promise(promise, reason);
        }
    };
    if !matches!(then, JsValue::Function(_)) {
        return fulfill_promise(promise, resolution);
    }
    enqueue(Job::Thenable {
        promise: promise.clone(),
        thenable: resolution,
        then,
    });
    Ok(())
}

/// Settles `promise` and returns the reactions that waited for it.
fn settle(promise: &ObjectRef, state: f64, result: JsValue) -> Vec<JsValue> {
    heap::set_internal_slot(promise, STATE, JsValue::Number(state));
    heap::set_internal_slot(promise, RESULT, result);
    let mut elements = heap::array_values(promise);
    let reactions = elements.split_off(REACTIONS.min(elements.len()));
    heap::array_replace(promise, elements);
    reactions
}

/// `TriggerPromiseReactions`: one job per reaction, in order.
fn trigger(reactions: Vec<JsValue>, argument: &JsValue, rejected: bool) {
    let mut reactions = reactions.into_iter();
    while let (Some(on_fulfilled), Some(on_rejected), Some(derived)) =
        (reactions.next(), reactions.next(), reactions.next())
    {
        enqueue(Job::Reaction {
            handler: if rejected { on_rejected } else { on_fulfilled },
            derived,
            argument: argument.clone(),
            rejected,
        });
    }
}

fn fulfill_promise(promise: &ObjectRef, value: JsValue) -> Result<(), Error> {
    let reactions = settle(promise, FULFILLED, value.clone());
    trigger(reactions, &value, false);
    Ok(())
}

fn reject_promise(promise: &ObjectRef, reason: JsValue) -> Result<(), Error> {
    let reactions = settle(promise, REJECTED, reason.clone());
    if flags(promise) & HANDLED == 0 {
        // `HostPromiseRejectionTracker(promise, "reject")`.
        let key = heap::microtasks(|queue| {
            let key = queue.next_rejection;
            queue.next_rejection += 1;
            queue.rejections.insert(key, reason.clone());
            key
        });
        heap::set_internal_slot(promise, TRACKED, JsValue::Number(key as f64));
    }
    trigger(reactions, &reason, true);
    Ok(())
}

/// `PerformPromiseThen`: registers the handlers on `promise`, or queues the
/// one that applies when it is already settled; `derived` settles with what
/// the handler returns or throws.
pub(crate) fn perform_then(
    promise: &ObjectRef,
    on_fulfilled: Handler,
    on_rejected: Handler,
    derived: Option<&ObjectRef>,
) -> Result<(), Error> {
    let on_fulfilled = on_fulfilled.stored();
    let on_rejected = on_rejected.stored();
    let derived = derived.map_or(JsValue::Undefined, |derived| {
        JsValue::Object(derived.clone())
    });
    let state = number_slot(promise, STATE);
    if state == FULFILLED {
        enqueue(Job::Reaction {
            handler: on_fulfilled,
            derived,
            argument: heap::internal_slot(promise, RESULT),
            rejected: false,
        });
    } else if state == REJECTED {
        // `HostPromiseRejectionTracker(promise, "handle")`.
        if let JsValue::Number(key) = heap::internal_slot(promise, TRACKED) {
            let reason = heap::microtasks(|queue| queue.rejections.remove(&(key as u64)));
            drop(reason);
            heap::set_internal_slot(promise, TRACKED, JsValue::Undefined);
        }
        enqueue(Job::Reaction {
            handler: on_rejected,
            derived,
            argument: heap::internal_slot(promise, RESULT),
            rejected: true,
        });
    } else {
        heap::array_push(promise, vec![on_fulfilled, on_rejected, derived])?;
    }
    set_flag(promise, HANDLED);
    Ok(())
}

/// `PromiseResolve(%Promise%, value)`: `value` itself when it is a promise
/// whose `constructor` is `Promise`, else a new promise resolved with it.
pub(crate) fn promise_resolve(invoke: &mut dyn Invoke, value: JsValue) -> Result<ObjectRef, Error> {
    let constructor = heap::builtin_function(Builtin::PromiseConstructor)?;
    promise_resolve_with(invoke, &constructor, value)
}

/// `PromiseResolve(constructor, value)`.
fn promise_resolve_with(
    invoke: &mut dyn Invoke,
    constructor: &JsValue,
    value: JsValue,
) -> Result<ObjectRef, Error> {
    if let Some(promise) = promise_of(&value) {
        let own = super::get(invoke, &value, &name("constructor"))?;
        if value::strict_equals(&own, constructor) {
            return Ok(promise.clone());
        }
    }
    check_constructor(constructor)?;
    let promise = new_promise()?;
    resolve(invoke, &promise, value)?;
    Ok(promise)
}

/// `NewPromiseCapability(constructor)` for an object: only the intrinsic
/// `Promise` builds promises here.
fn check_constructor(constructor: &JsValue) -> Result<(), Error> {
    if is_promise_constructor(constructor) {
        Ok(())
    } else if is_constructor(constructor)? {
        Err(super::unsupported(
            "promises built by another constructor than `Promise` are not supported yet",
        ))
    } else {
        Err(type_error(format!(
            "{} is not a constructor",
            describe(constructor)?
        )))
    }
}

/// `IsConstructor`: the functions that have a `prototype` of their own, or
/// bound functions over one.
fn is_constructor(value: &JsValue) -> Result<bool, Error> {
    let mut current = value.clone();
    for _ in 0..MAX_CHAIN {
        let JsValue::Function(function) = &current else {
            return Ok(false);
        };
        match heap::callable(function)? {
            Callable::Bound { .. } => current = heap::bound_parts(function)?.0,
            _ => return heap::has_own(function, &name("prototype")),
        }
    }
    Err(chain_too_long())
}

/// The `this` of a static method: an object, and `Promise` itself.
fn static_receiver(this: &JsValue, method: &str) -> Result<(), Error> {
    if this.as_object().is_none() {
        return Err(type_error(format!("{method} called on non-object")));
    }
    check_constructor(this)
}

/// `SpeciesConstructor(object, %Promise%)`: reads `constructor`; only a
/// constructor that inherits `Promise[Symbol.species]` could name another.
fn species_constructor(cx: &mut Args<'_>, object: &JsValue) -> Result<(), Error> {
    let constructor = cx.get(object, &name("constructor"))?;
    if matches!(constructor, JsValue::Undefined) || is_promise_constructor(&constructor) {
        return Ok(());
    }
    if constructor.as_object().is_none() {
        return Err(type_error("The .constructor property is not an object"));
    }
    // No script can define `Symbol.species`: only `Promise`'s getter,
    // inherited, can answer, and it answers the constructor itself.
    let mut current = heap::prototype_of(&constructor)?;
    for _ in 0..MAX_CHAIN {
        match &current {
            JsValue::Object(_) | JsValue::Function(_) => {
                if is_promise_constructor(&current) {
                    return match constructor {
                        JsValue::Function(_) => Err(super::unsupported(
                            "species constructors of promises are not supported yet",
                        )),
                        _ => Err(type_error(
                            "object.constructor[Symbol.species] is not a constructor",
                        )),
                    };
                }
                current = heap::prototype_of(&current)?;
            }
            _ => return Ok(()),
        }
    }
    Err(chain_too_long())
}

/// Most prototypes followed by one walk; cycles are refused when set.
const MAX_CHAIN: usize = 10_000;

fn chain_too_long() -> Error {
    Error::new(ErrorKind::Limit, "a prototype chain is too long")
}

/// How V8 names a value in its messages without running code: primitives
/// as strings, functions by their source, errors by their text, objects
/// by their constructor (`#<Object>`) or their tag (`[object Array]`).
fn describe(value: &JsValue) -> Result<String, Error> {
    let object = match value {
        JsValue::Function(function) => return Ok(heap::function_source(function).to_string()),
        JsValue::Object(object) => object,
        JsValue::Number(number) => return Ok(number_to_string(*number)),
        other => return Ok(value::to_js_string(other)?.to_string()),
    };
    let data = |key: &str| match heap::lookup(value, &name(key)) {
        Ok(heap::Found::Value(found)) => Ok(found),
        Ok(heap::Found::Getter(_)) => Ok(JsValue::Undefined),
        Err(error) => Err(error),
    };
    let to_string = match data("toString")? {
        JsValue::Function(function) => match heap::callable(&function)? {
            Callable::Builtin(builtin) => Some(builtin),
            _ => None,
        },
        _ => None,
    };
    if heap::is_error(object) || to_string == Some(Builtin::ErrorToString) {
        return Ok(heap::error_to_string(object)?.to_string());
    }
    if to_string == Some(Builtin::ObjectToString)
        && let JsValue::Function(constructor) = data("constructor")?
        && let JsValue::String(constructor) = data_name(&constructor)?
        && !constructor.is_empty()
    {
        return Ok(format!("#<{constructor}>"));
    }
    Ok(format!("[object {}]", heap::tag(object)))
}

/// The `name` of a function, read without calling a getter.
fn data_name(function: &ObjectRef) -> Result<JsValue, Error> {
    match heap::lookup(&JsValue::Function(function.clone()), &name("name"))? {
        heap::Found::Value(found) => Ok(found),
        heap::Found::Getter(_) => Ok(JsValue::Undefined),
    }
}

/// `Invoke(receiver, "then", args)`: generic, with V8's message for a
/// `then` that is not a function.
fn invoke_then(
    invoke: &mut dyn Invoke,
    receiver: &JsValue,
    args: Vec<JsValue>,
) -> Result<JsValue, Error> {
    let then = super::get(invoke, receiver, &name("then"))?;
    super::callback(&then)?;
    call_value(invoke, &then, receiver.clone(), args)
}

/// The methods of `Promise.prototype`.
pub(super) fn method(name: &str) -> Option<Builtin> {
    Some(match name {
        "then" => Builtin::PromiseThen,
        "catch" => Builtin::PromiseCatch,
        "finally" => Builtin::PromiseFinally,
        _ => return None,
    })
}

/// The static methods of `Promise`.
pub(super) fn static_member(name: &str) -> Option<Builtin> {
    Some(match name {
        "resolve" => Builtin::PromiseResolve,
        "reject" => Builtin::PromiseReject,
        "all" => Builtin::PromiseAll,
        "allSettled" => Builtin::PromiseAllSettled,
        "any" => Builtin::PromiseAny,
        "race" => Builtin::PromiseRace,
        "withResolvers" => Builtin::PromiseWithResolvers,
        "try" => Builtin::PromiseTry,
        _ => return None,
    })
}

/// `new Promise(executor)`, and `new` on `queueMicrotask`.
pub(super) fn construct(
    builtin: Builtin,
    invoke: &mut dyn Invoke,
    args: Vec<JsValue>,
    text: &str,
) -> Result<JsValue, Error> {
    if builtin == Builtin::QueueMicrotask {
        // A plain function in Node.js, an operation of the window in browsers.
        return Err(super::unsupported(
            "`new queueMicrotask` is not supported: Node.js and browsers disagree",
        ));
    }
    let executor = args.into_iter().next().unwrap_or(JsValue::Undefined);
    if !matches!(executor, JsValue::Function(_)) {
        return Err(type_error(format!(
            "Promise resolver {} is not a function",
            describe(&executor)?
        )));
    }
    let promise = new_promise()?;
    let (resolve_function, reject_function) = own_resolving_functions(&promise)?;
    if let Err(error) = invoke.invoke(
        &executor,
        JsValue::Undefined,
        vec![resolve_function, reject_function],
        text,
    ) {
        let reason = exception(error)?;
        reject(&promise, reason)?;
    }
    Ok(JsValue::Object(promise))
}

pub(super) fn call(builtin: Builtin, mut cx: Args<'_>) -> Result<JsValue, Error> {
    match builtin {
        Builtin::PromiseConstructor => Err(type_error(
            "Promise constructor cannot be invoked without 'new'",
        )),
        Builtin::PromiseThen => {
            let this = cx.this.clone();
            let Some(promise) = promise_of(&this) else {
                return Err(type_error(format!(
                    "Method Promise.prototype.then called on incompatible receiver {}",
                    describe(&this)?
                )));
            };
            species_constructor(&mut cx, &this)?;
            let derived = new_promise()?;
            perform_then(
                promise,
                Handler::Function(cx.arg(0)),
                Handler::Function(cx.arg(1)),
                Some(&derived),
            )?;
            Ok(JsValue::Object(derived))
        }
        Builtin::PromiseCatch => {
            let this = cx.this.clone();
            let on_rejected = cx.arg(0);
            invoke_then(cx.invoke, &this, vec![JsValue::Undefined, on_rejected])
        }
        Builtin::PromiseFinally => {
            let this = cx.this.clone();
            if this.as_object().is_none() {
                return Err(type_error("Promise.prototype.finally called on non-object"));
            }
            species_constructor(&mut cx, &this)?;
            let on_finally = cx.arg(0);
            let (then_finally, catch_finally) = if matches!(on_finally, JsValue::Function(_)) {
                (
                    hidden_function(Builtin::PromiseThenFinally, on_finally.clone(), 1)?,
                    hidden_function(Builtin::PromiseCatchFinally, on_finally, 1)?,
                )
            } else {
                (on_finally.clone(), on_finally)
            };
            invoke_then(cx.invoke, &this, vec![then_finally, catch_finally])
        }
        // `thenFinally` and `catchFinally`: `this` is `onFinally`.
        Builtin::PromiseThenFinally | Builtin::PromiseCatchFinally => {
            let on_finally = cx.this.clone();
            let result = call_value(cx.invoke, &on_finally, JsValue::Undefined, Vec::new())?;
            let promise = promise_resolve(cx.invoke, result)?;
            let (thunk, length) = if builtin == Builtin::PromiseThenFinally {
                (Builtin::PromiseValueThunk, 0)
            } else {
                (Builtin::PromiseThrower, 0)
            };
            let thunk = hidden_function(thunk, cx.arg(0), length)?;
            invoke_then(cx.invoke, &JsValue::Object(promise), vec![thunk])
        }
        Builtin::PromiseValueThunk => Ok(cx.this.clone()),
        // The reactions of an `await`: `this` is the waiting frame.
        Builtin::AsyncFulfilled | Builtin::AsyncRejected => match cx.this.clone() {
            JsValue::Object(continuation) => {
                let value = cx.arg(0);
                cx.invoke
                    .resume_async(&continuation, value, builtin == Builtin::AsyncRejected)
            }
            _ => Err(internal("an await without its frame")),
        },
        Builtin::PromiseThrower => Err(heap::throw(cx.this.clone())),
        Builtin::PromiseResolveFunction | Builtin::PromiseRejectFunction => {
            if let Some(promise) = claim(&cx.this)? {
                let value = cx.arg(0);
                if builtin == Builtin::PromiseResolveFunction {
                    resolve_with(cx.invoke, &promise, value)?;
                } else {
                    reject_promise(&promise, value)?;
                }
            }
            Ok(JsValue::Undefined)
        }
        Builtin::PromiseResolve => {
            let this = cx.this.clone();
            if this.as_object().is_none() {
                return Err(type_error("PromiseResolve called on non-object"));
            }
            let value = cx.arg(0);
            let promise = promise_resolve_with(cx.invoke, &this, value)?;
            Ok(JsValue::Object(promise))
        }
        Builtin::PromiseReject => {
            static_receiver(&cx.this, "PromiseReject")?;
            let promise = new_promise()?;
            reject(&promise, cx.arg(0))?;
            Ok(JsValue::Object(promise))
        }
        Builtin::PromiseWithResolvers => {
            static_receiver(&cx.this, "Promise.withResolvers")?;
            let promise = new_promise()?;
            let (resolve_function, reject_function) = own_resolving_functions(&promise)?;
            let object = heap::new_object(vec![
                (Arc::from("promise"), JsValue::Object(promise)),
                (Arc::from("resolve"), resolve_function),
                (Arc::from("reject"), reject_function),
            ])?;
            Ok(JsValue::Object(object))
        }
        Builtin::PromiseTry => {
            static_receiver(&cx.this, "Promise.try")?;
            let promise = new_promise()?;
            let callback = cx.arg(0);
            let args = cx
                .args
                .get(1..)
                .map(<[JsValue]>::to_vec)
                .unwrap_or_default();
            let outcome = super::callback(&callback)
                .and_then(|()| call_value(cx.invoke, &callback, JsValue::Undefined, args));
            match outcome {
                Ok(value) => resolve(cx.invoke, &promise, value)?,
                Err(error) => reject(&promise, exception(error)?)?,
            }
            Ok(JsValue::Object(promise))
        }
        Builtin::PromiseAll => combinator(&mut cx, Combinator::All),
        Builtin::PromiseAllSettled => combinator(&mut cx, Combinator::AllSettled),
        Builtin::PromiseAny => combinator(&mut cx, Combinator::Any),
        Builtin::PromiseRace => combinator(&mut cx, Combinator::Race),
        Builtin::PromiseAllResolveElement
        | Builtin::PromiseAllSettledResolveElement
        | Builtin::PromiseAllSettledRejectElement
        | Builtin::PromiseAnyRejectElement => element(&mut cx, builtin),
        Builtin::QueueMicrotask => {
            let callback = cx.arg(0);
            if !matches!(callback, JsValue::Function(_)) {
                return Err(super::unsupported(
                    "`queueMicrotask` with an argument that is not a function is not supported: \
                     Node.js and browsers throw different errors",
                ));
            }
            enqueue(Job::Callback(callback));
            Ok(JsValue::Undefined)
        }
        _ => Err(internal("not a promise function")),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Combinator {
    All,
    AllSettled,
    Any,
    Race,
}

impl Combinator {
    fn name(self) -> &'static str {
        match self {
            Self::All => "Promise.all",
            Self::AllSettled => "Promise.allSettled",
            Self::Any => "Promise.any",
            Self::Race => "Promise.race",
        }
    }
}

/// The state the element functions of one combinator call share.
const SHARED_PROMISE: usize = 0;
const SHARED_REMAINING: usize = 1;
const SHARED_VALUES: usize = 2;

/// `Promise.all`, `allSettled`, `any` and `race`: an exception while
/// reading `resolve` or iterating rejects the promise rather than throwing.
fn combinator(cx: &mut Args<'_>, kind: Combinator) -> Result<JsValue, Error> {
    let constructor = cx.this.clone();
    static_receiver(&constructor, kind.name())?;
    let promise = new_promise()?;
    if let Err(error) = perform(cx, kind, &constructor, &promise) {
        let reason = exception(error)?;
        reject(&promise, reason)?;
    }
    Ok(JsValue::Object(promise))
}

/// `PerformPromiseAll` and its siblings.
fn perform(
    cx: &mut Args<'_>,
    kind: Combinator,
    constructor: &JsValue,
    promise: &ObjectRef,
) -> Result<(), Error> {
    let resolve_function = cx.get(constructor, &name("resolve"))?;
    if !matches!(resolve_function, JsValue::Function(_)) {
        return Err(type_error("resolve is not a function"));
    }
    let mut iteration = Iteration::new(&cx.arg(0))?;
    let values = heap::new_array(Vec::new())?;
    let shared = JsValue::Object(heap::new_array(vec![
        JsValue::Object(promise.clone()),
        JsValue::Number(1.0),
        JsValue::Object(values.clone()),
    ])?);
    // The promise's own functions, the same for every element.
    let (resolve_own, reject_own) = if kind == Combinator::AllSettled {
        (JsValue::Undefined, JsValue::Undefined)
    } else {
        own_resolving_functions(promise)?
    };
    let mut index = 0usize;
    while let Some(next) = iteration.next(cx.invoke)? {
        if kind != Combinator::Race {
            heap::array_push(&values, vec![JsValue::Undefined])?;
        }
        let next_promise = call_value(
            cx.invoke,
            &resolve_function,
            constructor.clone(),
            vec![next],
        )?;
        let element_state = || -> Result<JsValue, Error> {
            Ok(JsValue::Object(heap::new_array(vec![
                shared.clone(),
                JsValue::Number(index as f64),
                JsValue::Boolean(false),
            ])?))
        };
        let (on_fulfilled, on_rejected) = match kind {
            Combinator::All => (
                hidden_function(Builtin::PromiseAllResolveElement, element_state()?, 1)?,
                reject_own.clone(),
            ),
            Combinator::AllSettled => {
                let state = element_state()?;
                (
                    hidden_function(Builtin::PromiseAllSettledResolveElement, state.clone(), 1)?,
                    hidden_function(Builtin::PromiseAllSettledRejectElement, state, 1)?,
                )
            }
            Combinator::Any => (
                resolve_own.clone(),
                hidden_function(Builtin::PromiseAnyRejectElement, element_state()?, 1)?,
            ),
            Combinator::Race => (resolve_own.clone(), reject_own.clone()),
        };
        if kind != Combinator::Race {
            add_remaining(&shared, 1.0)?;
        }
        invoke_then(cx.invoke, &next_promise, vec![on_fulfilled, on_rejected])?;
        index += 1;
    }
    if kind != Combinator::Race && add_remaining(&shared, -1.0)? {
        finish(cx.invoke, kind, &shared)?;
    }
    Ok(())
}

/// Adds `delta` to the elements a combinator waits for; whether none is
/// left.
fn add_remaining(shared: &JsValue, delta: f64) -> Result<bool, Error> {
    let Some(shared) = shared.as_object() else {
        return Err(internal("a combinator lost its state"));
    };
    let remaining = number_slot(shared, SHARED_REMAINING) + delta;
    heap::set_internal_slot(shared, SHARED_REMAINING, JsValue::Number(remaining));
    Ok(remaining == 0.0)
}

/// Settles the promise of a combinator once every element is in.
fn finish(invoke: &mut dyn Invoke, kind: Combinator, shared: &JsValue) -> Result<(), Error> {
    let Some(shared) = shared.as_object() else {
        return Err(internal("a combinator lost its state"));
    };
    let (JsValue::Object(promise), JsValue::Object(values)) = (
        heap::internal_slot(shared, SHARED_PROMISE),
        heap::internal_slot(shared, SHARED_VALUES),
    ) else {
        return Err(internal("a combinator lost its state"));
    };
    let values = heap::array_values(&values);
    if kind == Combinator::Any {
        // V8 collects no stack for it, wherever it is made.
        let error = super::error::aggregate_error("All promises were rejected", values)?;
        if let JsValue::Object(object) = &error {
            let text = heap::error_to_string(object)?;
            heap::set_error_stack(object, JsValue::String(text));
        }
        reject(&promise, error)
    } else {
        let array = JsValue::Object(heap::new_array(values)?);
        resolve(invoke, &promise, array)
    }
}

/// The element functions of the combinators: `this` is
/// `[shared, index, called]`.
fn element(cx: &mut Args<'_>, builtin: Builtin) -> Result<JsValue, Error> {
    let Some(state) = cx.this.as_object().cloned() else {
        return Err(internal("an element function lost its state"));
    };
    if matches!(heap::internal_slot(&state, 2), JsValue::Boolean(true)) {
        return Ok(JsValue::Undefined);
    }
    heap::set_internal_slot(&state, 2, JsValue::Boolean(true));
    let shared = heap::internal_slot(&state, 0);
    let index = number_slot(&state, 1) as usize;
    let argument = cx.arg(0);
    let value = match builtin {
        Builtin::PromiseAllSettledResolveElement => JsValue::Object(heap::new_object(vec![
            (Arc::from("status"), JsValue::string("fulfilled")),
            (Arc::from("value"), argument),
        ])?),
        Builtin::PromiseAllSettledRejectElement => JsValue::Object(heap::new_object(vec![
            (Arc::from("status"), JsValue::string("rejected")),
            (Arc::from("reason"), argument),
        ])?),
        _ => argument,
    };
    let Some(shared_object) = shared.as_object() else {
        return Err(internal("an element function lost its state"));
    };
    let JsValue::Object(values) = heap::internal_slot(shared_object, SHARED_VALUES) else {
        return Err(internal("an element function lost its state"));
    };
    heap::set_internal_slot(&values, index, value);
    if add_remaining(&shared, -1.0)? {
        let kind = if builtin == Builtin::PromiseAnyRejectElement {
            Combinator::Any
        } else {
            Combinator::All
        };
        finish(cx.invoke, kind, &shared)?;
    }
    Ok(JsValue::Undefined)
}

/// Iterating one of the iterables the engine has: arrays, element by
/// element as long as the length allows, and strings, by code point.
enum Iteration {
    Array { array: ObjectRef, index: usize },
    String { chars: Vec<char>, index: usize },
    Done,
}

impl Iteration {
    /// `GetIterator(value, sync)`.
    fn new(value: &JsValue) -> Result<Self, Error> {
        match value {
            JsValue::String(text) => Ok(Self::String {
                chars: text.chars().collect(),
                index: 0,
            }),
            JsValue::Object(object) if heap::is_array(value) => Ok(Self::Array {
                array: object.clone(),
                index: 0,
            }),
            other => Err(not_iterable(other)?),
        }
    }

    /// `IteratorStepValue`.
    fn next(&mut self, invoke: &mut dyn Invoke) -> Result<Option<JsValue>, Error> {
        let value = match self {
            Self::Array { array, index } => {
                if *index >= heap::array_length(array) {
                    None
                } else {
                    let element =
                        super::get(invoke, &JsValue::Object(array.clone()), &index_key(*index))?;
                    *index += 1;
                    Some(element)
                }
            }
            Self::String { chars, index } => {
                let next = chars
                    .get(*index)
                    .map(|ch| JsValue::String(Arc::from(ch.to_string())));
                *index += 1;
                next
            }
            Self::Done => None,
        };
        if value.is_none() {
            *self = Self::Done;
        }
        Ok(value)
    }
}

/// `IteratorToList(GetIterator(value))`, for `AggregateError`.
pub(super) fn iterate_to_list(
    invoke: &mut dyn Invoke,
    value: &JsValue,
) -> Result<Vec<JsValue>, Error> {
    let mut iteration = Iteration::new(value)?;
    let mut list = Vec::new();
    while let Some(next) = iteration.next(invoke)? {
        invoke.charge(WORK_PER_STEP)?;
        list.push(next);
    }
    Ok(list)
}

/// V8's error for a value that is not iterable. An object is known not to
/// be one only when nothing on its chain could define `Symbol.iterator`:
/// other built-in kinds (a `Map`) and array or string prototypes are
/// refused.
fn not_iterable(value: &JsValue) -> Result<Error, Error> {
    let described = match value {
        JsValue::Undefined => "undefined".to_owned(),
        JsValue::Null => "object null".to_owned(),
        JsValue::Boolean(boolean) => format!("boolean {boolean}"),
        JsValue::Number(number) => format!("number {}", number_to_string(*number)),
        JsValue::Function(_) => "function".to_owned(),
        JsValue::String(_) => return Err(internal("a string is iterable")),
        JsValue::Object(_) => {
            let mut current = value.clone();
            for _ in 0..MAX_CHAIN {
                let known = match &current {
                    JsValue::Function(_) => true,
                    JsValue::Object(object) => match heap::namespace_of(object) {
                        Some(global) => {
                            matches!(
                                global,
                                Global::ObjectPrototype
                                    | Global::FunctionPrototype
                                    | Global::NumberPrototype
                                    | Global::BooleanPrototype
                                    | Global::PromisePrototype
                                    | Global::Math
                                    | Global::Json
                                    | Global::Console
                            ) || ErrorType::of_prototype(global).is_some()
                        }
                        None => {
                            matches!(heap::internal_kind(object), None | Some(Internal::Promise))
                                && !heap::is_array(&current)
                        }
                    },
                    _ => break,
                };
                if !known {
                    return Err(super::unsupported(
                        "iterating an object other than an array or a string is not supported yet",
                    ));
                }
                current = heap::prototype_of(&current)?;
            }
            if current.as_object().is_some() {
                return Err(chain_too_long());
            }
            "object".to_owned()
        }
    };
    Ok(type_error(format!(
        "{described} is not iterable (cannot read property Symbol(Symbol.iterator))"
    )))
}
