// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The host of a realm: classes, wrappers, members, listeners kept and
//! called later. A small host stands for the DOM bindings. Every case runs
//! in a realm of each interpreter, which must agree.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Mutex;

use nav_js::{
    Access, Handle, Host, HostClass, HostContext, HostObject, HostValue, Limits, Member, Realm,
    script_error,
};

/// Tests of this file run one at a time: one of them counts live objects.
static TURN: Mutex<()> = Mutex::new(());

fn turn() -> std::sync::MutexGuard<'static, ()> {
    TURN.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

const EVENT_TARGET: u32 = 0;
const COUNTER: u32 = 1;

#[derive(Default)]
struct State {
    values: HashMap<u64, f64>,
    listeners: Vec<Handle>,
}

/// Counters that scripts may listen to.
#[derive(Default)]
struct Counters {
    state: RefCell<State>,
}

thread_local! {
    /// The host of the realm of this thread, for the tasks the test sends.
    static HOST: RefCell<Option<Rc<Counters>>> = const { RefCell::new(None) };
}

impl Host for Counters {
    fn classes(&self) -> Vec<HostClass> {
        vec![
            HostClass {
                name: "EventTarget",
                parent: None,
                methods: vec![("addEventListener", 2)],
                accessors: vec![],
                unprovided: vec!["dispatchEvent"],
                transient: false,
                ..HostClass::default()
            },
            HostClass {
                name: "Counter",
                parent: Some(EVENT_TARGET),
                methods: vec![("increment", 0), ("add", 1), ("fail", 0), ("notify", 1)],
                accessors: vec![("value", true), ("label", false)],
                unprovided: vec![],
                transient: false,
                ..HostClass::default()
            },
        ]
    }

    fn globals(&self) -> Vec<(&'static str, HostValue)> {
        vec![
            (
                "counter",
                HostValue::Object(HostObject {
                    class: COUNTER,
                    id: 7,
                }),
            ),
            (
                "document",
                HostValue::Object(HostObject {
                    class: EVENT_TARGET,
                    id: 1,
                }),
            ),
        ]
    }

    fn invoke(
        &self,
        cx: &mut HostContext<'_>,
        member: Member,
        this: HostObject,
        args: Vec<HostValue>,
    ) -> Result<HostValue, nav_js::Error> {
        let arg = |index: usize| args.get(index).cloned().unwrap_or(HostValue::Undefined);
        match (member.name, member.access) {
            ("increment", Access::Call) => {
                let mut state = self.state.borrow_mut();
                let value = state.values.entry(this.id).or_default();
                *value += 1.0;
                Ok(HostValue::Number(*value))
            }
            ("add", Access::Call) => {
                let amount = cx.to_number(&arg(0))?;
                let mut state = self.state.borrow_mut();
                let value = state.values.entry(this.id).or_default();
                *value += amount;
                Ok(HostValue::Number(*value))
            }
            ("value", Access::Get) => Ok(HostValue::Number(
                self.state
                    .borrow()
                    .values
                    .get(&this.id)
                    .copied()
                    .unwrap_or(0.0),
            )),
            ("value", Access::Set) => {
                let value = cx.to_number(&arg(0))?;
                self.state.borrow_mut().values.insert(this.id, value);
                Ok(HostValue::Undefined)
            }
            ("label", Access::Get) => Ok(HostValue::String(format!("counter #{}", this.id).into())),
            ("fail", Access::Call) => Err(script_error("RangeError", "out of range")),
            ("addEventListener", Access::Call) => {
                if let HostValue::Script(handle) = arg(1)
                    && cx.is_function(handle)
                {
                    cx.keep(handle);
                    self.state.borrow_mut().listeners.push(handle);
                }
                Ok(HostValue::Undefined)
            }
            ("notify", Access::Call) => {
                let text = cx.to_string(&arg(0))?;
                notify(cx, self, &text)?;
                Ok(HostValue::Undefined)
            }
            _ => Err(script_error("TypeError", "unknown member")),
        }
    }
}

/// Calls every listener with `text`, as an event would; the borrow of the
/// state ends before each call, since listeners call the host again.
fn notify(cx: &mut HostContext<'_>, host: &Counters, text: &str) -> Result<(), nav_js::Error> {
    let listeners = host.state.borrow().listeners.clone();
    for listener in listeners {
        cx.call(
            listener,
            HostValue::Undefined,
            vec![HostValue::String(text.into())],
        )?;
    }
    Ok(())
}

fn realm(reference: bool) -> Realm {
    Realm::with_host(Limits::default(), reference, || {
        let host = Rc::new(Counters::default());
        HOST.with(|slot| *slot.borrow_mut() = Some(Rc::clone(&host)));
        host
    })
    .expect("a realm")
}

/// Runs `scripts` in a realm of each interpreter and returns the results,
/// which must agree.
fn both_ways(scripts: &[&str]) -> Vec<String> {
    let run = |reference: bool| {
        let mut realm = realm(reference);
        let results: Vec<String> = scripts
            .iter()
            .map(|script| {
                let (result, output) = realm.run_script(script);
                let mut line = output.join("|");
                line.push_str(&match result {
                    Ok(value) => format!("=> {value}"),
                    Err(error) => format!("!! {:?} {}", error.kind(), error.message()),
                });
                line
            })
            .collect();
        realm.close().expect("the realm closes");
        results
    };
    let typed = run(false);
    assert_eq!(typed, run(true), "typed vs reference\n{scripts:?}");
    typed
}

#[test]
fn members_call_the_host() {
    let _turn = turn();
    assert_eq!(
        both_ways(&[
            "counter.increment(); counter.increment()",
            "counter.add('3')",
            "counter.value = 10; counter.value",
            "counter.label",
            "counter.label = 'ignored'; counter.label",
            "[counter === counter, typeof counter, typeof counter.increment]",
            "[counter.increment.name, counter.increment.length, counter.add.length]",
            "String(counter.increment)",
            "Object.keys(Object.getPrototypeOf(counter)).join()",
            "let keys = []; for (const key in counter) keys.push(key); keys.join()",
            "Object.getPrototypeOf(Object.getPrototypeOf(counter)) === Object.getPrototypeOf(document)",
            "document.increment",
        ]),
        [
            "=> 2",
            "=> 5",
            "=> 10",
            "=> \"counter #7\"",
            "=> \"counter #7\"",
            "=> [true, \"object\", \"function\"]",
            "=> [\"increment\", 0, 1]",
            "=> \"function increment() { [native code] }\"",
            "=> \"increment,add,fail,notify,value,label\"",
            "=> \"increment,add,fail,notify,value,label,addEventListener,dispatchEvent\"",
            "=> true",
            "=> undefined",
        ]
    );
}

#[test]
fn members_check_their_receiver() {
    let _turn = turn();
    assert_eq!(
        both_ways(&[
            "{ let r; try { counter.increment.call({}); } catch (e) { r = [e instanceof TypeError, e.message]; } r }",
            "{ let r; try { counter.increment.call(document); } catch (e) { r = e.message; } r }",
            "document.addEventListener.call(counter, 'x', null)",
            "{ let r; try { Object.create(counter).value; } catch (e) { r = e.message; } r }",
            "{ let r; try { new counter.increment(); } catch (e) { r = e.message; } r }",
            "{ let r; try { counter.fail(); } catch (e) { r = [e instanceof RangeError, e.message]; } r }",
        ]),
        [
            "=> [true, \"Illegal invocation\"]",
            "=> \"Illegal invocation\"",
            "=> undefined",
            "=> \"Illegal invocation\"",
            "=> \"counter.increment is not a constructor\"",
            "=> [true, \"out of range\"]",
        ]
    );
}

#[test]
fn host_globals_are_neither_declared_nor_assigned() {
    let _turn = turn();
    let results = both_ways(&[
        "let counter = 1;",
        "counter = 1",
        "typeof document",
        "document.dispatchEvent",
        "document.dispatchEvent = 1",
    ]);
    assert!(results[3].starts_with("!! Unsupported"), "{}", results[3]);
    assert!(results[4].starts_with("!! Unsupported"), "{}", results[4]);
    assert!(results[0].starts_with("!! Unsupported"), "{}", results[0]);
    assert!(results[1].starts_with("!! Unsupported"), "{}", results[1]);
    assert_eq!(results[2], "=> \"object\"");
    // Outside a realm, `document` stays refused.
    let error = nav_js::compile("document").expect_err("refused");
    assert_eq!(error.kind(), nav_js::ErrorKind::Unsupported);
}

#[test]
fn listeners_run_when_the_host_calls_them() {
    let _turn = turn();
    for reference in [false, true] {
        let mut realm = realm(reference);
        let (result, _) = realm.run_script(
            "let seen = []; counter.addEventListener('tick', (text) => { seen.push(text + counter.increment()); Promise.resolve().then(() => seen.push('micro')); });",
        );
        result.expect("adds a listener");
        // From a script: the host calls back into scripts, which call the
        // host again.
        let (result, _) = realm.run_script("counter.notify('a'); seen.join()");
        assert_eq!(result.expect("notifies").to_string(), "\"a1\"");
        // From the embedder, as an event would come: the listener, then its
        // microtasks.
        let (result, output) = realm.run_host(|cx| {
            let host = HOST.with(|slot| slot.borrow().clone()).expect("the host");
            notify(cx, &host, "b")
        });
        result.expect("dispatches");
        assert!(output.is_empty());
        let (result, _) = realm.run_script("seen.join()");
        assert_eq!(
            result.expect("reads").to_string(),
            "\"a1,micro,b2,micro\"",
            "reference: {reference}"
        );
        // A listener that throws: the error reaches the embedder.
        realm
            .run_script("counter.addEventListener('tick', () => { throw new Error('listener'); });")
            .0
            .expect("adds");
        let (result, _) = realm.run_host(|cx| {
            let host = HOST.with(|slot| slot.borrow().clone()).expect("the host");
            notify(cx, &host, "c")
        });
        assert_eq!(result.expect_err("throws").message(), "Error: listener");
        realm.close().expect("the realm closes");
    }
}

/// The host takes strings as UTF-8: a string with a lone surrogate going to
/// it is refused, and the handles made for the arguments before it are let
/// go at once, not when the realm ends.
#[test]
fn lone_surrogates_are_refused_at_the_host() {
    let _turn = turn();
    for reference in [false, true] {
        let mut realm = realm(reference);
        realm.run_script("counter.increment()").0.expect("runs");
        let live = nav_js::live_objects();
        for script in [
            "counter.notify({}, '\\u{d801}')",
            "counter.value = 'a\\u{dc00}'",
            "counter.addEventListener('x', () => ({}) && '\\u{d801}'); counter.notify('a')",
        ] {
            let error = realm.run_script(script).0.expect_err(script);
            assert_eq!(
                error.kind(),
                nav_js::ErrorKind::Unsupported,
                "{script}: {error}"
            );
            if script.starts_with("counter.notify") {
                assert_eq!(nav_js::live_objects(), live, "reference: {reference}");
            }
        }
        realm.close().expect("the realm closes");
        assert_eq!(nav_js::live_objects(), 0, "reference: {reference}");
    }
}

#[test]
fn wrappers_and_kept_listeners_are_freed_with_the_realm() {
    let _turn = turn();
    for reference in [false, true] {
        let mut realm = realm(reference);
        for script in [
            "counter.self = counter; counter.list = [counter, document]; document.back = counter;",
            "counter.addEventListener('x', () => counter); const o = {counter}; o.o = o; counter.o = o;",
            "counter.addEventListener('y', function f() { return f; });",
        ] {
            realm.run_script(script).0.expect("runs");
        }
        realm.close().expect("the realm closes");
        assert_eq!(nav_js::live_objects(), 0, "reference: {reference}");
    }
}
