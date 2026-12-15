// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The host of a realm: what its embedder, such as the DOM bindings, gives
//! the scripts, as Web IDL interfaces do.
//!
//! The host declares classes, each with a parent, methods and accessors;
//! the realm makes a prototype object for each, whose members are
//! functions that call the host, enumerable as Web IDL makes them. An
//! object of the host is known by its class and an identity the host
//! chooses; the realm gives it one wrapper object, the same every time,
//! kept for the realm's life. A member called on anything but an object of
//! its class or of a subclass throws `TypeError: Illegal invocation`, as in
//! browsers.
//!
//! Values cross as [`HostValue`]s. A script value that is neither a
//! primitive nor a wrapper reaches the host as a [`Handle`], valid during
//! the call, and so does the wrapper of an object of a transient class,
//! whose identity the scripts may hold ([`HostContext::host_object`] tells
//! which object it stands for); the host keeps it longer with
//! [`HostContext::keep`], and calls it later, a function given as a
//! listener for instance, with [`HostContext::call`].
//!
//! Everything runs on the realm's thread: the host is made there, by the
//! factory given to [`crate::Realm::with_host`], and is reached again by
//! [`crate::Realm::run_host`]. A host method may call scripts, which may
//! call the host again: the host must not hold a borrow of its own state
//! across a call to [`HostContext::call`].

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use crate::builtins::Invoke;
use crate::heap::{self, Callable, Definition, Internal, ObjectRef, PropertyKey};
use crate::value::JsValue;
use crate::{Error, ErrorKind};

/// An object of the host: its class, as the host numbers its classes, and
/// an identity the host chooses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HostObject {
    pub class: u32,
    pub id: u64,
}

/// A script value the host holds: valid during the call that gave it,
/// or until released once kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Handle(u32);

/// A value exchanged between the scripts and the host.
#[derive(Clone, Debug, PartialEq)]
pub enum HostValue {
    Undefined,
    Null,
    Boolean(bool),
    Number(f64),
    String(Arc<str>),
    /// An object of the host, which scripts see as its wrapper. A wrapper
    /// of a transient object reaches the host as a [`HostValue::Script`].
    Object(HostObject),
    /// Any other script value: a function, an object, an array, or the
    /// wrapper of a transient object.
    Script(Handle),
}

/// What a class's interface object, the global of its name, does when a
/// script calls or constructs it, as Web IDL and Chromium make it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Interface {
    /// No interface object: no global, and no `constructor` on the
    /// prototype, as `WindowProperties`.
    Hidden,
    /// No constructor: calling it throws `TypeError: Illegal constructor`,
    /// constructing it `Failed to construct 'X': Illegal constructor`.
    #[default]
    Illegal,
    /// `[HTMLConstructor]`, the interfaces of HTML elements: calling it
    /// throws that `new` is needed; constructing it, without a custom
    /// element, `Failed to construct 'X': Illegal constructor`.
    Html,
    /// A constructor of `length`: calling it throws that `new` is needed;
    /// constructing it asks [`Host::construct`].
    Constructor(u32),
}

/// A class of host objects: what its prototype provides.
#[derive(Clone, Debug, Default)]
pub struct HostClass {
    pub name: &'static str,
    /// The class whose prototype this one's inherits from; without one, it
    /// inherits from `Object.prototype`.
    pub parent: Option<u32>,
    /// Methods, with the `length` each reports.
    pub methods: Vec<(&'static str, u32)>,
    /// Accessors, and whether each has a setter.
    pub accessors: Vec<(&'static str, bool)>,
    /// Members browsers have that the host does not provide yet: reading
    /// or writing them is refused, rather than reading `undefined` or
    /// making a property of the script's.
    pub unprovided: Vec<&'static str>,
    /// Whether its objects are short-lived, as events are: their wrappers
    /// are not kept, the host makes each once with [`HostContext::wrap`],
    /// and [`Host::release`] tells it when the scripts let go of one.
    pub transient: bool,
    /// Its interface object, a global of its name.
    pub interface: Interface,
    /// Constants, on the interface object and on the prototype: read-only,
    /// enumerable, not configurable, as Web IDL makes them.
    pub constants: Vec<(&'static str, f64)>,
    /// Static members of the interface object the host does not provide:
    /// reading or writing them is refused.
    pub statics: Vec<&'static str>,
    /// Accessors, among `accessors` and `unprovided`, that each object has
    /// as its own property, enumerable and not configurable, rather than
    /// its prototype: `[LegacyUnforgeable]`, as `isTrusted` of events and
    /// `location` of documents.
    pub unforgeable: Vec<&'static str>,
    /// Methods, among `methods`, that return a promise, as Web IDL makes
    /// them: what they would throw, the check of their receiver included,
    /// they return as a rejected promise instead.
    pub promising: Vec<&'static str>,
}

/// What a script asks of a member of a host class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Call,
    Get,
    Set,
}

/// The member of a host class being used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Member {
    pub class: u32,
    pub name: &'static str,
    pub access: Access,
}

/// What a realm's embedder provides to its scripts.
pub trait Host {
    /// The classes, numbered by their place in the list.
    fn classes(&self) -> Vec<HostClass>;

    /// The global names the host defines as bindings of the realm.
    fn globals(&self) -> Vec<(&'static str, HostValue)>;

    /// The host object that is the realm's global object, such as a
    /// window: its class's members are then globals too.
    fn global(&self) -> Option<HostObject> {
        None
    }

    /// Accessors and unprovided members of the global object's class that
    /// the global object has as its own properties, as Web IDL puts the
    /// members of a `[Global]` interface, and that are `[Replaceable]`: a
    /// write, by its setter, replaces the property with a data property of
    /// the value written, without calling the host. An unprovided member
    /// listed here is refused still.
    fn replaceable(&self) -> Vec<&'static str> {
        Vec::new()
    }

    /// Named constructors, as `Image`: a global of the name, whose
    /// `prototype` is the prototype of the class given, with the `length`
    /// given; constructing it asks [`Host::construct`] with its name.
    fn named_constructors(&self) -> Vec<(&'static str, u32, u32)> {
        Vec::new()
    }

    /// Globals browsers have that the engine and the host do not provide:
    /// the global object refuses them, read or written, rather than not
    /// having them.
    fn refused_globals(&self) -> Vec<&'static str> {
        Vec::new()
    }

    /// `new name(...args)`, for an interface with a constructor or a named
    /// constructor: the object made. What it returns as an error is thrown.
    fn construct(
        &self,
        cx: &mut HostContext<'_>,
        name: &'static str,
        args: Vec<HostValue>,
    ) -> Result<HostValue, Error> {
        let _ = (cx, args);
        Err(unsupported(format!(
            "constructing `{name}` is not supported yet"
        )))
    }

    /// Runs `member` on `this`, an object of its class or of a subclass:
    /// a call with `args`, a read, or a write of `args[0]`. What it
    /// returns is the call's or the read's result; an error it returns is
    /// thrown in the script.
    fn invoke(
        &self,
        cx: &mut HostContext<'_>,
        member: Member,
        this: HostObject,
        args: Vec<HostValue>,
    ) -> Result<HostValue, Error>;

    /// The scripts let go of the wrapper of `object`, of a transient class:
    /// the host may forget it.
    fn release(&self, object: HostObject) {
        let _ = object;
    }
}

/// What the host may do while it runs: call the scripts' functions, keep
/// their values, throw.
pub struct HostContext<'a> {
    invoke: &'a mut dyn Invoke,
    /// The handles made for this call, released after it unless kept.
    temporary: Vec<Handle>,
    /// The object the member being run was called on.
    receiver: Option<JsValue>,
}

/// The internal slot of a wrapper that holds what the host put there with
/// [`HostContext::hold`], after its class and its identity.
const HELD: usize = 2;

/// The promise `handle` holds.
fn promise_of(handle: Handle) -> Result<ObjectRef, Error> {
    match handle_value(handle)? {
        JsValue::Object(object) if heap::internal_kind(&object) == Some(Internal::Promise) => {
            Ok(object)
        }
        _ => Err(Error::new(ErrorKind::Internal, "not a promise")),
    }
}

/// The wrapper `value` is, as an object.
fn host_wrapper(value: &HostValue) -> Result<ObjectRef, Error> {
    match to_script(value.clone())? {
        JsValue::Object(object) if heap::internal_kind(&object) == Some(Internal::Host) => {
            Ok(object)
        }
        _ => Err(Error::new(
            ErrorKind::Internal,
            "not the wrapper of an object of the host",
        )),
    }
}

impl HostContext<'_> {
    /// Calls `callee`, which a script gave, with `this` and `args`. An
    /// exception it throws comes back as the error.
    pub fn call(
        &mut self,
        callee: Handle,
        this: HostValue,
        args: Vec<HostValue>,
    ) -> Result<HostValue, Error> {
        let callee = handle_value(callee)?;
        let this = self.script_value(this)?;
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.script_value(arg)?);
        }
        let result = self.invoke.invoke(&callee, this, values, "callback")?;
        self.host_value(result)
    }

    /// A microtask checkpoint: runs the microtasks queued so far, and those
    /// they queue, as a browser does after each listener of an event it
    /// fires itself, when no script is running below. What a microtask
    /// throws, or a rejection nobody handled, comes back as the error.
    pub fn run_microtasks(&mut self) -> Result<(), Error> {
        crate::builtins::run_jobs(self.invoke)
    }

    /// Whether microtasks are queued.
    pub fn has_microtasks(&self) -> bool {
        heap::microtasks(|queue| queue.has_jobs())
    }

    /// The realm's clock: milliseconds since the realm started. It is
    /// virtual: it moves when the embedder advances it, not while scripts
    /// run.
    pub fn now(&self) -> f64 {
        crate::realm::now()
    }

    /// Where the realm's clock starts: the system's time when the realm
    /// started, in whole milliseconds since the epoch, so that it plus
    /// [`HostContext::now`] is what `Date.now()` reads.
    pub fn time_origin(&self) -> f64 {
        crate::realm::origin().unwrap_or(0.0)
    }

    /// The host object `value` stands for: an object of the host, or the
    /// wrapper of a transient object, which reaches the host as a handle.
    pub fn host_object(&self, value: &HostValue) -> Option<HostObject> {
        match value {
            HostValue::Object(object) => Some(*object),
            HostValue::Script(handle) => handle_value(*handle).ok().as_ref().and_then(unwrap),
            _ => None,
        }
    }

    /// Whether `handle` is a function.
    pub fn is_function(&self, handle: Handle) -> bool {
        matches!(handle_value(handle), Ok(JsValue::Function(_)))
    }

    /// Whether `value` is a symbol.
    pub fn is_symbol(&self, value: &HostValue) -> bool {
        matches!(value, HostValue::Script(handle) if matches!(handle_value(*handle), Ok(JsValue::Symbol(_))))
    }

    /// Whether two handles hold the same value, as `===` says.
    pub fn same(&self, a: Handle, b: Handle) -> bool {
        match (handle_value(a), handle_value(b)) {
            (Ok(a), Ok(b)) => crate::value::strict_equals(&a, &b),
            _ => false,
        }
    }

    /// The wrapper of `object`, as a handle valid during the current call,
    /// or longer once kept: for a transient object, the one wrapper the
    /// scripts see.
    pub fn wrap(&mut self, object: HostObject) -> Result<Handle, Error> {
        let handle = new_handle(JsValue::Object(wrapper(object)?));
        self.temporary.push(handle);
        Ok(handle)
    }

    /// Reads property `name` of `value`, getters included, as a script
    /// would: the options object of `addEventListener`, for instance.
    pub fn get(&mut self, value: &HostValue, name: &str) -> Result<HostValue, Error> {
        let object = self.script_value(value.clone())?;
        let found = crate::builtins::get(
            self.invoke,
            &object,
            &PropertyKey::from_name(Arc::from(name)),
        )?;
        self.host_value(found)
    }

    /// Reports an exception a script threw where the host goes on, as a
    /// browser reports one thrown by an event listener: a line `Uncaught`
    /// then the error in the output. Errors that are not exceptions
    /// (limits, refusals) are returned, to end the work.
    pub fn report(&mut self, error: Error) -> Result<(), Error> {
        if error.kind() != ErrorKind::Uncaught {
            return Err(error);
        }
        let error = match heap::settle::<()>(Err(error)) {
            Err(error) => error,
            Ok(()) => return Ok(()),
        };
        heap::print(format!("Uncaught {}", error.message()))
    }

    /// Keeps `handle` after the current call, until [`HostContext::release`].
    pub fn keep(&mut self, handle: Handle) {
        self.temporary.retain(|other| *other != handle);
    }

    /// Lets go of a kept handle.
    pub fn release(&mut self, handle: Handle) {
        release(handle);
    }

    /// The wrapper of the object the member being run was called on, as
    /// the scripts hold it; `None` outside a member.
    pub fn receiver(&mut self) -> Result<Option<HostValue>, Error> {
        match self.receiver.clone() {
            Some(receiver) => self.host_value(receiver).map(Some),
            None => Ok(None),
        }
    }

    /// Holds `value` on `wrapper`, the wrapper of an object of the host,
    /// for as long as the wrapper lives, in place of what it held: a
    /// script value the object keeps, such as the `detail` of an event,
    /// which the heap then sees, cycles included, where a kept handle
    /// would keep it for the realm's life.
    pub fn hold(&mut self, wrapper: &HostValue, value: HostValue) -> Result<(), Error> {
        let object = host_wrapper(wrapper)?;
        heap::set_internal_slot(&object, HELD, to_script(value)?);
        Ok(())
    }

    /// What [`HostContext::hold`] left on `wrapper`: `undefined` until then.
    pub fn held(&mut self, wrapper: &HostValue) -> Result<HostValue, Error> {
        let object = host_wrapper(wrapper)?;
        let value = heap::internal_slot(&object, HELD);
        self.host_value(value)
    }

    /// A new plain object of the script, inheriting from
    /// `Object.prototype`, with `entries` as its own data properties,
    /// writable, enumerable and configurable, in their order.
    pub fn new_object(&mut self, entries: Vec<(&str, HostValue)>) -> Result<HostValue, Error> {
        let mut properties = Vec::with_capacity(entries.len());
        for (name, value) in entries {
            properties.push((Arc::from(name), to_script(value)?));
        }
        let object = heap::new_object(properties)?;
        self.host_value(JsValue::Object(object))
    }

    /// A new array of the script holding `values`.
    pub fn new_array(&mut self, values: Vec<HostValue>) -> Result<HostValue, Error> {
        let mut elements = Vec::with_capacity(values.len());
        for value in values {
            elements.push(to_script(value)?);
        }
        let array = heap::new_array(elements)?;
        self.host_value(JsValue::Object(array))
    }

    /// A new frozen array of the script holding `values`, as a Web IDL
    /// `FrozenArray`: it reads as any array, and the engine, which has no
    /// frozen objects otherwise, refuses every change to it.
    pub fn new_frozen_array(&mut self, values: Vec<HostValue>) -> Result<HostValue, Error> {
        let mut elements = Vec::with_capacity(values.len());
        for value in values {
            elements.push(to_script(value)?);
        }
        let array = heap::new_frozen_array(elements)?;
        self.host_value(JsValue::Object(array))
    }

    /// A new pending promise of the script, whose handle is valid during
    /// the current call, or longer once kept.
    pub fn new_promise(&mut self) -> Result<Handle, Error> {
        let promise = crate::builtins::promise::new_promise()?;
        let handle = new_handle(JsValue::Object(promise));
        self.temporary.push(handle);
        Ok(handle)
    }

    /// Resolves `promise`, made by [`HostContext::new_promise`], with
    /// `value`, as its resolve function would: once, a thenable followed.
    pub fn resolve(&mut self, promise: Handle, value: HostValue) -> Result<(), Error> {
        let promise = promise_of(promise)?;
        let value = to_script(value)?;
        crate::builtins::promise::resolve(self.invoke, &promise, value)
    }

    /// Rejects `promise`, made by [`HostContext::new_promise`], with
    /// `reason`, as its reject function would.
    pub fn reject(&mut self, promise: Handle, reason: HostValue) -> Result<(), Error> {
        let promise = promise_of(promise)?;
        crate::builtins::promise::reject(&promise, to_script(reason)?)
    }

    /// The values iterating `value` gives, as `for...of` would, in order;
    /// `None` when it has no iterator. The engine's iterables are the only
    /// ones: scripts cannot define others yet.
    pub fn iterate(&mut self, value: &HostValue) -> Result<Option<Vec<HostValue>>, Error> {
        let value = to_script(value.clone())?;
        let Some(iterable) = crate::builtins::iterator::classify(&value)? else {
            return Ok(None);
        };
        let iterator = crate::builtins::iterator::open(iterable)?;
        let values = crate::builtins::iterator::drain(self.invoke, &iterator, None)?;
        let mut out = Vec::with_capacity(values.len());
        for value in values {
            out.push(self.host_value(value)?);
        }
        Ok(Some(out))
    }

    /// Queues `task` as a task of the realm, due now: it runs after the
    /// tasks already due by now, timers included, when the embedder moves
    /// the clock on, followed by the microtasks it queued.
    pub fn queue_task(
        &mut self,
        task: impl FnOnce(&mut HostContext<'_>) -> Result<(), Error> + 'static,
    ) {
        crate::realm::queue_task(Box::new(task));
    }

    /// Queues `task` as a task of the realm once the current task (the
    /// script, the task or the embedder's work under way) ends: after the
    /// tasks it queues, as work a browser does in another process
    /// completes.
    pub fn queue_task_later(
        &mut self,
        task: impl FnOnce(&mut HostContext<'_>) -> Result<(), Error> + 'static,
    ) {
        crate::realm::queue_task_later(Box::new(task));
    }

    /// Deletes own property `name` of `value`, as `delete` outside strict
    /// mode does: whether it is gone.
    pub fn delete(&mut self, value: &HostValue, name: &str) -> Result<bool, Error> {
        let value = to_script(value.clone())?;
        heap::delete_property(&value, &PropertyKey::from_name(Arc::from(name)), false)
    }

    /// Converts `value` with the script's `ToString`, which may call its
    /// `toString`.
    pub fn to_string(&mut self, value: &HostValue) -> Result<Arc<str>, Error> {
        let value = self.script_value(value.clone())?;
        crate::builtins::convert::to_string(self.invoke, &value)
    }

    /// Converts `value` with the script's `ToNumber`.
    pub fn to_number(&mut self, value: &HostValue) -> Result<f64, Error> {
        let value = self.script_value(value.clone())?;
        crate::builtins::convert::to_number(self.invoke, &value)
    }

    fn script_value(&mut self, value: HostValue) -> Result<JsValue, Error> {
        to_script(value)
    }

    fn host_value(&mut self, value: JsValue) -> Result<HostValue, Error> {
        let (value, handle) = to_host(value)?;
        self.temporary.extend(handle);
        Ok(value)
    }
}

/// An error the host throws in the script: `TypeError: message`, and so on
/// for the other kinds of errors.
pub fn script_error(name: &str, message: &str) -> Error {
    Error::new(ErrorKind::Uncaught, format!("{name}: {message}"))
}

/// What the host refuses to do, rather than doing it differently from a
/// browser.
pub fn unsupported(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Unsupported, message)
}

/// A member of a host class, as the realm numbers them.
struct Installed {
    member: Member,
    /// A member the host does not provide: using it is refused.
    unprovided: bool,
    /// The setter of a `[Replaceable]` member: it defines a data property
    /// on its receiver.
    replaceable: bool,
    /// An interface object or a named constructor, named `member.name`.
    interface: Option<Interface>,
}

#[derive(Default)]
struct State {
    host: Option<Rc<dyn Host>>,
    classes: Vec<HostClass>,
    prototypes: Vec<ObjectRef>,
    members: Vec<Installed>,
    /// The names of the interface objects and named constructors.
    interfaces: Vec<&'static str>,
    /// The own properties each object of a class gets, its ancestors'
    /// included.
    unforgeable: Vec<Vec<(PropertyKey, Definition)>>,
    wrappers: HashMap<HostObject, ObjectRef>,
    handles: Vec<Option<JsValue>>,
    free: Vec<u32>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

thread_local! {
    /// The transient objects whose wrappers were freed, for the host.
    static RELEASED: RefCell<Vec<HostObject>> = const { RefCell::new(Vec::new()) };
}

/// Whether `object` is the prototype of a host class: the browser gives
/// those properties under well-known symbols (`Symbol.toStringTag`,
/// `Symbol.unscopables`...) the engine does not provide yet.
pub(crate) fn is_prototype(object: &ObjectRef) -> bool {
    STATE.with(|state| {
        state
            .borrow()
            .prototypes
            .iter()
            .any(|prototype| prototype.ptr_eq(object))
    })
}

/// A wrapper is being freed, with its internal state `elements`: a
/// transient object is noted for [`flush_released`]. Called while the heap
/// frees, so it only takes note.
pub(crate) fn wrapper_freed(elements: &[JsValue]) {
    let number = |slot: usize| match elements.get(slot) {
        Some(JsValue::Number(number)) => Some(*number),
        _ => None,
    };
    let (Some(class), Some(id)) = (number(0), number(1)) else {
        return;
    };
    let object = HostObject {
        class: class as u32,
        id: id as u64,
    };
    let transient = STATE.with(|state| {
        state
            .try_borrow()
            .ok()
            .and_then(|state| {
                state
                    .classes
                    .get(object.class as usize)
                    .map(|class| class.transient)
            })
            .unwrap_or(false)
    });
    if transient {
        let _ = RELEASED.try_with(|released| released.borrow_mut().push(object));
    }
}

/// Tells the host which transient objects the scripts let go of.
pub(crate) fn flush_released() {
    let released = RELEASED.with(|released| std::mem::take(&mut *released.borrow_mut()));
    if released.is_empty() {
        return;
    }
    let host = STATE.with(|state| state.borrow().host.clone());
    if let Some(host) = host {
        for object in released {
            host.release(object);
        }
    }
}

fn missing_host() -> Error {
    Error::new(ErrorKind::Internal, "the realm has no host")
}

/// What installing a host gives the realm.
pub(crate) struct HostSetup {
    /// The globals it defines as bindings.
    pub(crate) globals: Vec<(&'static str, JsValue)>,
    /// The wrapper of its global object, if it has one.
    pub(crate) global: Option<ObjectRef>,
    /// The interface objects and named constructors, by name, which the
    /// global object has as properties.
    pub(crate) interfaces: Vec<(&'static str, JsValue)>,
    /// The globals the global object refuses.
    pub(crate) refused: Vec<&'static str>,
}

/// The prototypes of the classes, each made after its parent's, whatever
/// their order in the list.
fn make_prototypes(classes: &[HostClass]) -> Result<Vec<ObjectRef>, Error> {
    let mut prototypes: Vec<Option<ObjectRef>> = vec![None; classes.len()];
    let mut left = classes.len();
    while left > 0 {
        let mut progress = false;
        for (index, class) in classes.iter().enumerate() {
            if prototypes[index].is_some() {
                continue;
            }
            // A class without parent inherits from `Object.prototype`.
            let prototype = match class.parent.map(|parent| parent as usize) {
                None => heap::new_object(Vec::new())?,
                Some(parent) => match prototypes.get(parent) {
                    Some(Some(parent)) => {
                        heap::new_object_with_proto(&JsValue::Object(parent.clone()))?
                    }
                    Some(None) => continue,
                    None => {
                        return Err(Error::new(
                            ErrorKind::Internal,
                            "a host class has an unknown parent",
                        ));
                    }
                },
            };
            prototypes[index] = Some(prototype);
            left -= 1;
            progress = true;
        }
        if !progress {
            return Err(Error::new(
                ErrorKind::Internal,
                "the host classes inherit from each other in a cycle",
            ));
        }
    }
    Ok(prototypes.into_iter().flatten().collect())
}

/// An accessor that refuses a member the host does not provide, read or
/// written.
fn refusing_accessor(
    members: &mut Vec<Installed>,
    class: u32,
    name: &'static str,
) -> Result<Definition, Error> {
    let mut accessor = |access: Access, label: String| -> Result<JsValue, Error> {
        let member = u32::try_from(members.len()).unwrap_or(u32::MAX);
        members.push(Installed {
            member: Member {
                class,
                name,
                access,
            },
            unprovided: true,
            replaceable: false,
            interface: None,
        });
        Ok(JsValue::Function(heap::new_function(
            Callable::Host {
                member,
                name: Arc::from(label),
                length: u32::from(access == Access::Set),
            },
            Vec::new(),
        )?))
    };
    let get = accessor(Access::Get, format!("get {name}"))?;
    let set = accessor(Access::Set, format!("set {name}"))?;
    Ok(Definition::Accessor {
        get: Some(get),
        set: Some(set),
        enumerable: true,
        configurable: true,
    })
}

/// A constant of Web IDL: read-only, enumerable, not configurable.
fn define_constant(target: &ObjectRef, name: &str, value: f64) -> Result<(), Error> {
    heap::define_own(
        target,
        &PropertyKey::from_name(Arc::from(name)),
        Definition::Data {
            value: JsValue::Number(value),
            enumerable: true,
            writable: false,
            configurable: false,
        },
    )
}

/// `prototype` of an interface object or a named constructor.
fn define_prototype(function: &ObjectRef, prototype: &ObjectRef) -> Result<(), Error> {
    heap::define_own(
        function,
        &PropertyKey::from_name(Arc::from("prototype")),
        Definition::Data {
            value: JsValue::Object(prototype.clone()),
            enumerable: false,
            writable: false,
            configurable: false,
        },
    )
}

/// Installs `host` in the realm of this thread: a prototype for each class,
/// with its members, its tag and its constants, the interface objects and
/// the named constructors, then its globals.
pub(crate) fn install(host: Rc<dyn Host>) -> Result<HostSetup, Error> {
    let classes = host.classes();
    let global = host.global();
    let replaceable = host.replaceable();
    let prototypes = make_prototypes(&classes)?;
    let mut members = Vec::new();
    // The members the global object has as its own properties, defined on
    // it once its wrapper is made.
    let mut own: Vec<(PropertyKey, Definition)> = Vec::new();
    let mut unforgeable: Vec<Vec<(PropertyKey, Definition)>> = vec![Vec::new(); classes.len()];
    for (index, class) in classes.iter().enumerate() {
        let class_id = u32::try_from(index).unwrap_or(u32::MAX);
        let is_global = global.is_some_and(|global| global.class == class_id);
        let prototype = &prototypes[index];
        for &(name, length) in &class.methods {
            let member = u32::try_from(members.len()).unwrap_or(u32::MAX);
            members.push(Installed {
                member: Member {
                    class: class_id,
                    name,
                    access: Access::Call,
                },
                unprovided: false,
                replaceable: false,
                interface: None,
            });
            let function = heap::new_function(
                Callable::Host {
                    member,
                    name: Arc::from(name),
                    length,
                },
                Vec::new(),
            )?;
            heap::define_own(
                prototype,
                &PropertyKey::from_name(Arc::from(name)),
                Definition::Data {
                    value: JsValue::Function(function),
                    enumerable: true,
                    writable: true,
                    configurable: true,
                },
            )?;
        }
        for &(name, settable) in &class.accessors {
            let replaces = is_global && replaceable.contains(&name);
            let get_member = u32::try_from(members.len()).unwrap_or(u32::MAX);
            members.push(Installed {
                member: Member {
                    class: class_id,
                    name,
                    access: Access::Get,
                },
                unprovided: false,
                replaceable: false,
                interface: None,
            });
            let get = heap::new_function(
                Callable::Host {
                    member: get_member,
                    name: Arc::from(format!("get {name}")),
                    length: 0,
                },
                Vec::new(),
            )?;
            let set = if settable || replaces {
                let set_member = u32::try_from(members.len()).unwrap_or(u32::MAX);
                members.push(Installed {
                    member: Member {
                        class: class_id,
                        name,
                        access: Access::Set,
                    },
                    unprovided: false,
                    replaceable: replaces,
                    interface: None,
                });
                Some(JsValue::Function(heap::new_function(
                    Callable::Host {
                        member: set_member,
                        name: Arc::from(format!("set {name}")),
                        length: 1,
                    },
                    Vec::new(),
                )?))
            } else {
                None
            };
            let key = PropertyKey::from_name(Arc::from(name));
            let definition = Definition::Accessor {
                get: Some(JsValue::Function(get)),
                set: Some(set.unwrap_or(JsValue::Undefined)),
                enumerable: true,
                configurable: true,
            };
            if replaces {
                own.push((key, definition));
            } else if class.unforgeable.contains(&name) {
                let Definition::Accessor { get, set, .. } = definition else {
                    continue;
                };
                unforgeable[index].push((
                    key,
                    Definition::Accessor {
                        get,
                        set,
                        enumerable: true,
                        configurable: false,
                    },
                ));
            } else {
                heap::define_own(prototype, &key, definition)?;
            }
        }
        for &name in &class.unprovided {
            let key = PropertyKey::from_name(Arc::from(name));
            let definition = refusing_accessor(&mut members, class_id, name)?;
            if is_global && replaceable.contains(&name) {
                own.push((key, definition));
            } else if class.unforgeable.contains(&name) {
                let Definition::Accessor { get, set, .. } = definition else {
                    continue;
                };
                unforgeable[index].push((
                    key,
                    Definition::Accessor {
                        get,
                        set,
                        enumerable: true,
                        configurable: false,
                    },
                ));
            } else {
                heap::define_own(prototype, &key, definition)?;
            }
        }
    }
    // The tags, the constants, and the interface objects.
    let mut functions: Vec<Option<ObjectRef>> = vec![None; classes.len()];
    let mut interfaces: Vec<(&'static str, JsValue)> = Vec::new();
    for (index, class) in classes.iter().enumerate() {
        let class_id = u32::try_from(index).unwrap_or(u32::MAX);
        let prototype = &prototypes[index];
        heap::define_string_tag(prototype, class.name);
        for &(name, value) in &class.constants {
            define_constant(prototype, name, value)?;
        }
        if class.interface == Interface::Hidden {
            continue;
        }
        let member = u32::try_from(members.len()).unwrap_or(u32::MAX);
        members.push(Installed {
            member: Member {
                class: class_id,
                name: class.name,
                access: Access::Call,
            },
            unprovided: false,
            replaceable: false,
            interface: Some(class.interface),
        });
        let length = match class.interface {
            Interface::Constructor(length) => length,
            _ => 0,
        };
        let function = heap::new_function(
            Callable::Host {
                member,
                name: Arc::from(class.name),
                length,
            },
            Vec::new(),
        )?;
        define_prototype(&function, prototype)?;
        for &(name, value) in &class.constants {
            define_constant(&function, name, value)?;
        }
        for &name in &class.statics {
            let definition = refusing_accessor(&mut members, class_id, name)?;
            heap::define_own(
                &function,
                &PropertyKey::from_name(Arc::from(name)),
                definition,
            )?;
        }
        heap::define_own(
            prototype,
            &PropertyKey::from_name(Arc::from("constructor")),
            Definition::Data {
                value: JsValue::Function(function.clone()),
                enumerable: false,
                writable: true,
                configurable: true,
            },
        )?;
        interfaces.push((class.name, JsValue::Function(function.clone())));
        functions[index] = Some(function);
    }
    // An interface object inherits from its parent's, the nearest one
    // that has one, or from `Function.prototype`.
    for (index, function) in functions.iter().enumerate() {
        let Some(function) = function else {
            continue;
        };
        let mut parent = classes[index].parent;
        for _ in 0..=classes.len() {
            let Some(next) = parent else {
                break;
            };
            if let Some(Some(parent_function)) = functions.get(next as usize) {
                heap::set_function_parent(function, parent_function);
                break;
            }
            parent = classes.get(next as usize).and_then(|class| class.parent);
        }
    }
    for (name, class, length) in host.named_constructors() {
        let Some(prototype) = prototypes.get(class as usize) else {
            return Err(Error::new(
                ErrorKind::Internal,
                "a named constructor of an unknown host class",
            ));
        };
        let member = u32::try_from(members.len()).unwrap_or(u32::MAX);
        members.push(Installed {
            member: Member {
                class,
                name,
                access: Access::Call,
            },
            unprovided: false,
            replaceable: false,
            interface: Some(Interface::Constructor(length)),
        });
        let function = heap::new_function(
            Callable::Host {
                member,
                name: Arc::from(name),
                length,
            },
            Vec::new(),
        )?;
        define_prototype(&function, prototype)?;
        interfaces.push((name, JsValue::Function(function)));
    }
    // Each class's own properties of its objects, its ancestors' first.
    let mut inherited: Vec<Vec<(PropertyKey, Definition)>> = Vec::with_capacity(classes.len());
    for (index, _) in classes.iter().enumerate() {
        let mut chain = vec![index];
        let mut parent = classes[index].parent;
        while let Some(next) = parent {
            if chain.len() > classes.len() {
                break;
            }
            chain.push(next as usize);
            parent = classes.get(next as usize).and_then(|class| class.parent);
        }
        let mut all = Vec::new();
        for class in chain.into_iter().rev() {
            all.extend(unforgeable.get(class).cloned().unwrap_or_default());
        }
        inherited.push(all);
    }
    let globals = host.globals();
    let refused = host.refused_globals();
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.host = Some(host);
        state.classes = classes;
        state.prototypes = prototypes;
        state.members = members;
        state.interfaces = interfaces.iter().map(|(name, _)| *name).collect();
        state.unforgeable = inherited;
    });
    let mut values = Vec::with_capacity(globals.len());
    for (name, value) in globals {
        values.push((name, to_script(value)?));
    }
    let global = match global {
        Some(object) => {
            let wrapper = wrapper(object)?;
            for (key, definition) in own {
                heap::define_own(&wrapper, &key, definition)?;
            }
            Some(wrapper)
        }
        None => None,
    };
    Ok(HostSetup {
        globals: values,
        global,
        interfaces,
        refused,
    })
}

/// Whether `name` is the name of an interface object or a named
/// constructor of the host.
pub(crate) fn is_interface_name(name: &str) -> bool {
    STATE.with(|state| state.borrow().interfaces.contains(&name))
}

/// Whether a function made by [`install`] for member `member` may be
/// constructed: an interface object or a named constructor.
pub(crate) fn is_constructor(member: u32) -> bool {
    STATE.with(|state| {
        state
            .borrow()
            .members
            .get(member as usize)
            .is_some_and(|installed| installed.interface.is_some())
    })
}

/// The error calling or constructing an interface object without a
/// constructor throws, and calling one with a constructor.
fn interface_error(name: &str, interface: Interface, constructing: bool) -> Error {
    match (interface, constructing) {
        (Interface::Illegal, false) => script_error("TypeError", "Illegal constructor"),
        (Interface::Illegal | Interface::Html | Interface::Hidden, true) => script_error(
            "TypeError",
            &format!("Failed to construct '{name}': Illegal constructor"),
        ),
        _ => script_error(
            "TypeError",
            &format!(
                "Failed to construct '{name}': Please use the 'new' operator, this DOM object constructor cannot be called as a function."
            ),
        ),
    }
}

/// `new callee(...args)` for a function made by [`install`]: an interface
/// object or a named constructor constructs as Web IDL says; any other is
/// not a constructor. Constructing a subclass of one, a custom element for
/// instance, is refused.
pub(crate) fn construct(
    invoke: &mut dyn Invoke,
    member: u32,
    callee: &ObjectRef,
    args: Vec<JsValue>,
    new_target: &JsValue,
    text: &str,
) -> Result<JsValue, Error> {
    let (host, installed) = STATE.with(|state| {
        let state = state.borrow();
        let installed = state
            .members
            .get(member as usize)
            .and_then(|installed| installed.interface.map(|kind| (installed.member, kind)));
        (state.host.clone(), installed)
    });
    let Some((member, interface)) = installed else {
        return Err(script_error(
            "TypeError",
            &format!("{text} is not a constructor"),
        ));
    };
    let Some(host) = host else {
        return Err(missing_host());
    };
    if !matches!(new_target, JsValue::Function(target) if target.ptr_eq(callee)) {
        return Err(unsupported(format!(
            "constructing a subclass of `{}` is not supported yet",
            member.name
        )));
    }
    if !matches!(interface, Interface::Constructor(_)) {
        return Err(interface_error(member.name, interface, true));
    }
    let mut cx = HostContext {
        invoke,
        temporary: Vec::new(),
        receiver: None,
    };
    let values = host_values(&mut cx, args)?;
    let result = host.construct(&mut cx, member.name, values);
    let temporary = std::mem::take(&mut cx.temporary);
    let result = result.and_then(to_script);
    for handle in temporary {
        release(handle);
    }
    result
}

/// Lets go of everything the host and its wrappers hold, as the realm ends.
pub(crate) fn uninstall() {
    let state = STATE.with(|state| std::mem::take(&mut *state.borrow_mut()));
    drop(state);
    let released = RELEASED.with(|released| std::mem::take(&mut *released.borrow_mut()));
    drop(released);
}

/// The wrapper of `object`, made on first use and kept, unless its class
/// is transient.
fn wrapper(object: HostObject) -> Result<ObjectRef, Error> {
    if let Some(existing) = STATE.with(|state| state.borrow().wrappers.get(&object).cloned()) {
        return Ok(existing);
    }
    let transient = STATE.with(|state| {
        state
            .borrow()
            .classes
            .get(object.class as usize)
            .is_some_and(|class| class.transient)
    });
    let prototype = STATE.with(|state| {
        state
            .borrow()
            .prototypes
            .get(object.class as usize)
            .cloned()
    });
    let Some(prototype) = prototype else {
        return Err(Error::new(
            ErrorKind::Internal,
            "an object of an unknown host class",
        ));
    };
    let wrapper = heap::new_internal_object(Internal::Host, &prototype)?;
    heap::set_internal_slot(&wrapper, 0, JsValue::Number(f64::from(object.class)));
    heap::set_internal_slot(&wrapper, 1, JsValue::Number(object.id as f64));
    let own = STATE.with(|state| {
        state
            .borrow()
            .unforgeable
            .get(object.class as usize)
            .cloned()
            .unwrap_or_default()
    });
    for (key, definition) in own {
        heap::define_own(&wrapper, &key, definition)?;
    }
    if !transient {
        STATE.with(|state| {
            state.borrow_mut().wrappers.insert(object, wrapper.clone());
        });
    }
    Ok(wrapper)
}

/// The host object a wrapper stands for.
fn unwrap(value: &JsValue) -> Option<HostObject> {
    let JsValue::Object(object) = value else {
        return None;
    };
    if heap::internal_kind(object) != Some(Internal::Host) {
        return None;
    }
    let number = |slot| match heap::internal_slot(object, slot) {
        JsValue::Number(number) => Some(number),
        _ => None,
    };
    Some(HostObject {
        class: number(0)? as u32,
        id: number(1)? as u64,
    })
}

fn handle_value(handle: Handle) -> Result<JsValue, Error> {
    STATE.with(|state| {
        state
            .borrow()
            .handles
            .get(handle.0 as usize)
            .cloned()
            .flatten()
            .ok_or_else(|| Error::new(ErrorKind::Internal, "a released handle"))
    })
}

fn new_handle(value: JsValue) -> Handle {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        match state.free.pop() {
            Some(index) => {
                state.handles[index as usize] = Some(value);
                Handle(index)
            }
            None => {
                state.handles.push(Some(value));
                Handle(u32::try_from(state.handles.len() - 1).unwrap_or(u32::MAX))
            }
        }
    })
}

fn release(handle: Handle) {
    let value = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let value = state
            .handles
            .get_mut(handle.0 as usize)
            .and_then(Option::take);
        if value.is_some() {
            state.free.push(handle.0);
        }
        value
    });
    drop(value);
}

fn to_script(value: HostValue) -> Result<JsValue, Error> {
    Ok(match value {
        HostValue::Undefined => JsValue::Undefined,
        HostValue::Null => JsValue::Null,
        HostValue::Boolean(value) => JsValue::Boolean(value),
        HostValue::Number(value) => JsValue::Number(value),
        HostValue::String(value) => JsValue::String(value),
        HostValue::Object(object) => JsValue::Object(wrapper(object)?),
        HostValue::Script(handle) => handle_value(handle)?,
    })
}

/// A script value as the host sees it, and the handle made for it, if any.
/// The wrapper of a transient object stays a handle: the scripts may hold
/// that wrapper and its properties, and a new one would be another object;
/// [`HostContext::host_object`] tells which object it stands for.
fn to_host(value: JsValue) -> Result<(HostValue, Option<Handle>), Error> {
    Ok(match value {
        JsValue::Undefined => (HostValue::Undefined, None),
        JsValue::Null => (HostValue::Null, None),
        JsValue::Boolean(value) => (HostValue::Boolean(value), None),
        JsValue::Number(value) => (HostValue::Number(value), None),
        JsValue::String(value) => (HostValue::String(value), None),
        // The host takes strings as UTF-8.
        JsValue::IllFormed(_) => {
            return Err(unsupported(
                "giving the host a string with a lone surrogate is not supported",
            ));
        }
        other => match unwrap(&other) {
            Some(object) if !is_transient(object) => (HostValue::Object(object), None),
            _ => {
                let handle = new_handle(other);
                (HostValue::Script(handle), Some(handle))
            }
        },
    })
}

/// Whether `object` is of a transient class.
fn is_transient(object: HostObject) -> bool {
    STATE.with(|state| {
        state
            .borrow()
            .classes
            .get(object.class as usize)
            .is_some_and(|class| class.transient)
    })
}

/// Whether class `class` is `ancestor` or one of its subclasses.
fn is_a(classes: &[HostClass], mut class: u32, ancestor: u32) -> bool {
    for _ in 0..=classes.len() {
        if class == ancestor {
            return true;
        }
        match classes.get(class as usize).and_then(|class| class.parent) {
            Some(parent) => class = parent,
            None => return false,
        }
    }
    false
}

/// Calls member `member` of a host class with `this` and `args`: what a
/// function made by [`install`] does.
pub(crate) fn call(
    invoke: &mut dyn Invoke,
    member: u32,
    this: &JsValue,
    args: Vec<JsValue>,
) -> Result<JsValue, Error> {
    // Web IDL runs a member called on `undefined` or `null` on the global
    // object, which is then checked as any other receiver.
    let global;
    let this = match this {
        JsValue::Undefined | JsValue::Null => match crate::realm::global_object() {
            Some(object) => {
                global = JsValue::Object(object);
                &global
            }
            None => this,
        },
        _ => this,
    };
    let (host, member, allowed, unprovided, replaceable, interface) = STATE.with(|state| {
        let state = state.borrow();
        let installed = state.members.get(member as usize);
        let unprovided = installed.is_some_and(|installed| installed.unprovided);
        let replaceable = installed.is_some_and(|installed| installed.replaceable);
        let interface = installed.and_then(|installed| installed.interface);
        let member = installed.map(|installed| installed.member);
        let allowed = match (member, unwrap(this)) {
            (Some(member), Some(object)) => is_a(&state.classes, object.class, member.class),
            _ => false,
        };
        (
            state.host.clone(),
            member,
            allowed,
            unprovided,
            replaceable,
            interface,
        )
    });
    let (Some(host), Some(member)) = (host, member) else {
        return Err(missing_host());
    };
    if let Some(interface) = interface {
        return Err(interface_error(member.name, interface, false));
    }
    let (class, promising) = STATE.with(|state| {
        let state = state.borrow();
        let class = state.classes.get(member.class as usize);
        (
            class.map_or("", |class| class.name),
            member.access == Access::Call
                && class.is_some_and(|class| class.promising.contains(&member.name)),
        )
    });
    if unprovided {
        return Err(unsupported(format!(
            "`{}` of `{class}` is not supported yet",
            member.name
        )));
    }
    if promising {
        // What a method that returns a promise would throw, it returns
        // as a rejected promise, the receiver's check included, whose
        // message then names it.
        let result = match unwrap(this).filter(|_| allowed) {
            Some(object) => run_member(invoke, &host, member, object, this, args),
            None => Err(script_error(
                "TypeError",
                &format!(
                    "Failed to execute '{}' on '{class}': Illegal invocation",
                    member.name
                ),
            )),
        };
        return match result {
            Err(error) if error.kind() == ErrorKind::Uncaught => {
                let reason = heap::caught(&error)?;
                let promise = crate::builtins::promise::new_promise()?;
                crate::builtins::promise::reject(&promise, reason)?;
                Ok(JsValue::Object(promise))
            }
            other => other,
        };
    }
    let Some(object) = unwrap(this).filter(|_| allowed) else {
        return Err(script_error("TypeError", "Illegal invocation"));
    };
    // `[Replaceable]`: the value written, unconverted, becomes a data
    // property of the receiver, in place of the accessor.
    if replaceable && let JsValue::Object(receiver) = this {
        let key = PropertyKey::from_name(Arc::from(member.name));
        let fixed = matches!(
            heap::own_descriptor(receiver, &key)?,
            Some(
                Definition::Data {
                    configurable: false,
                    ..
                } | Definition::Accessor {
                    configurable: false,
                    ..
                }
            )
        );
        if fixed {
            return Err(unsupported(format!(
                "replacing `{}`, made non-configurable, is not supported yet",
                member.name
            )));
        }
        heap::define_own(
            receiver,
            &key,
            Definition::data(args.into_iter().next().unwrap_or(JsValue::Undefined)),
        )?;
        return Ok(JsValue::Undefined);
    }
    run_member(invoke, &host, member, object, this, args)
}

/// Runs `member` of `host` on `object`, whose wrapper is `this`, once its
/// receiver is checked.
fn run_member(
    invoke: &mut dyn Invoke,
    host: &Rc<dyn Host>,
    member: Member,
    object: HostObject,
    this: &JsValue,
    args: Vec<JsValue>,
) -> Result<JsValue, Error> {
    let mut cx = HostContext {
        invoke,
        temporary: Vec::new(),
        receiver: Some(this.clone()),
    };
    let args = match member.access {
        Access::Get => Vec::new(),
        Access::Set => args.into_iter().take(1).collect(),
        Access::Call => args,
    };
    let values = host_values(&mut cx, args)?;
    let result = host.invoke(&mut cx, member, object, values);
    let temporary = std::mem::take(&mut cx.temporary);
    let result = result.and_then(to_script);
    for handle in temporary {
        release(handle);
    }
    match member.access {
        Access::Set => result.map(|_| JsValue::Undefined),
        _ => result,
    }
}

/// The arguments of a call of the host, as it sees them. A refused one
/// (a string with a lone surrogate) lets go of the handles made for those
/// before it.
fn host_values(cx: &mut HostContext<'_>, args: Vec<JsValue>) -> Result<Vec<HostValue>, Error> {
    let mut values = Vec::with_capacity(args.len());
    for arg in args {
        match cx.host_value(arg) {
            Ok(value) => values.push(value),
            Err(error) => {
                for handle in std::mem::take(&mut cx.temporary) {
                    release(handle);
                }
                return Err(error);
            }
        }
    }
    Ok(values)
}

/// Work for the host, run on the realm's thread.
pub(crate) type HostTask = Box<dyn FnOnce(&mut HostContext<'_>) -> Result<(), Error> + Send>;

/// Work the host queued from the realm's thread, as a task of the realm.
pub(crate) type LocalTask = Box<dyn FnOnce(&mut HostContext<'_>) -> Result<(), Error>>;

/// Runs `task` of the host with a context for scripts run by `invoke`.
pub(crate) fn run(invoke: &mut dyn Invoke, task: LocalTask) -> Result<(), Error> {
    let mut cx = HostContext {
        invoke,
        temporary: Vec::new(),
        receiver: None,
    };
    let result = task(&mut cx);
    for handle in std::mem::take(&mut cx.temporary) {
        release(handle);
    }
    result
}
