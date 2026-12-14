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

/// A class of host objects: what its prototype provides.
#[derive(Clone, Debug)]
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
}

#[derive(Default)]
struct State {
    host: Option<Rc<dyn Host>>,
    classes: Vec<HostClass>,
    prototypes: Vec<ObjectRef>,
    members: Vec<Installed>,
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

/// Installs `host` in the realm of this thread: a prototype for each class,
/// then its globals. Returns the globals, as script values.
/// What installing a host gives the realm: the globals it defines as
/// bindings, and the wrapper of its global object, if it has one.
pub(crate) type HostSetup = (Vec<(&'static str, JsValue)>, Option<ObjectRef>);

pub(crate) fn install(host: Rc<dyn Host>) -> Result<HostSetup, Error> {
    let classes = host.classes();
    let global = host.global();
    let replaceable = host.replaceable();
    let mut prototypes: Vec<ObjectRef> = Vec::with_capacity(classes.len());
    let mut members = Vec::new();
    // The members the global object has as its own properties, defined on
    // it once its wrapper is made.
    let mut own: Vec<(PropertyKey, Definition)> = Vec::new();
    for (index, class) in classes.iter().enumerate() {
        let class_id = u32::try_from(index).unwrap_or(u32::MAX);
        let is_global = global.is_some_and(|global| global.class == class_id);
        // A class without parent inherits from `Object.prototype`.
        let prototype = match class.parent.map(|parent| parent as usize) {
            Some(parent) if parent < index => {
                heap::new_object_with_proto(&JsValue::Object(prototypes[parent].clone()))?
            }
            Some(_) => {
                return Err(Error::new(
                    ErrorKind::Internal,
                    "a host class must come after its parent",
                ));
            }
            None => heap::new_object(Vec::new())?,
        };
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
                &prototype,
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
            } else {
                heap::define_own(&prototype, &key, definition)?;
            }
        }
        for &name in &class.unprovided {
            let mut accessor = |access: Access, label: String| -> Result<JsValue, Error> {
                let member = u32::try_from(members.len()).unwrap_or(u32::MAX);
                members.push(Installed {
                    member: Member {
                        class: class_id,
                        name,
                        access,
                    },
                    unprovided: true,
                    replaceable: false,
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
            let key = PropertyKey::from_name(Arc::from(name));
            let definition = Definition::Accessor {
                get: Some(get),
                set: Some(set),
                enumerable: true,
                configurable: true,
            };
            if is_global && replaceable.contains(&name) {
                own.push((key, definition));
            } else {
                heap::define_own(&prototype, &key, definition)?;
            }
        }
        prototypes.push(prototype);
    }
    let globals = host.globals();
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.host = Some(host);
        state.classes = classes;
        state.prototypes = prototypes;
        state.members = members;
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
    Ok((values, global))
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
    let (host, member, allowed, unprovided, replaceable) = STATE.with(|state| {
        let state = state.borrow();
        let installed = state.members.get(member as usize);
        let unprovided = installed.is_some_and(|installed| installed.unprovided);
        let replaceable = installed.is_some_and(|installed| installed.replaceable);
        let member = installed.map(|installed| installed.member);
        let allowed = match (member, unwrap(this)) {
            (Some(member), Some(object)) => is_a(&state.classes, object.class, member.class),
            _ => false,
        };
        (state.host.clone(), member, allowed, unprovided, replaceable)
    });
    let (Some(host), Some(member)) = (host, member) else {
        return Err(missing_host());
    };
    if unprovided {
        let class = STATE.with(|state| {
            state
                .borrow()
                .classes
                .get(member.class as usize)
                .map_or("", |class| class.name)
        });
        return Err(unsupported(format!(
            "`{}` of `{class}` is not supported yet",
            member.name
        )));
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
    let mut cx = HostContext {
        invoke,
        temporary: Vec::new(),
    };
    let args = match member.access {
        Access::Get => Vec::new(),
        Access::Set => args.into_iter().take(1).collect(),
        Access::Call => args,
    };
    let mut values = Vec::with_capacity(args.len());
    for arg in args {
        values.push(cx.host_value(arg)?);
    }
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

/// Work for the host, run on the realm's thread.
pub(crate) type HostTask = Box<dyn FnOnce(&mut HostContext<'_>) -> Result<(), Error> + Send>;

/// Runs `task` of the host with a context for scripts run by `invoke`.
pub(crate) fn run(invoke: &mut dyn Invoke, task: HostTask) -> Result<(), Error> {
    let mut cx = HostContext {
        invoke,
        temporary: Vec::new(),
    };
    let result = task(&mut cx);
    for handle in std::mem::take(&mut cx.temporary) {
        release(handle);
    }
    result
}
