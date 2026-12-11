// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Objects never outlive a run, even a failed one. The count of live objects
//! is global to the process, so this file holds a single test: no other test
//! of this binary runs at the same time.

use std::sync::Mutex;

use nav_js::{Limits, compile, evaluate, live_objects};

/// The count of live objects is global: the tests take turns.
static TURN: Mutex<()> = Mutex::new(());

#[test]
fn failed_runs_free_their_objects() {
    let _turn = TURN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let scripts = [
        // Cycles, then an uncaught TypeError.
        "let a = {}; let b = {a: a}; a.b = b; let n = null; n.x;",
        // Cycles, then the step limit.
        "let keep = []; let i = 0; while (true) { let c = {}; c.c = c; keep[i % 10] = c; i++; }",
        // Cycles, then a construct that is not supported yet.
        "let a = [1]; a[1] = a; a.toLocaleString;",
        // Cycles, then a string that grows too long.
        "let a = {}; a.self = a; let s = \"x\"; for (let i = 0; i < 40; i++) s = s + s;",
    ];
    let limits = Limits {
        max_steps: 100_000,
        ..Limits::default()
    };
    for source in scripts {
        evaluate(source, limits).expect_err(source);
        assert_eq!(live_objects(), 0, "reference interpreter: {source}");
        let program = compile(source).expect("compiles");
        program.run(limits).expect_err(source);
        assert_eq!(live_objects(), 0, "compiled program: {source}");
        program.interpret(limits).expect_err(source);
        assert_eq!(live_objects(), 0, "typed interpreter: {source}");
    }
}

#[test]
fn thrown_values_are_freed() {
    let _turn = TURN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let limits = Limits {
        max_steps: 100_000,
        ..Limits::default()
    };
    // Each ends with the value of its last statement, or with an error.
    let scripts = [
        // An uncaught cycle.
        ("let o = {}; o.self = o; throw o;", false),
        // An uncaught error object holding a cycle.
        ("let e = new Error('x'); e.cycle = e; throw e;", false),
        // Caught cycles, thrown again and again.
        (
            "let n = 0; for (let i = 0; i < 50; i++) { try { let o = {}; o.o = o; throw o; } catch (e) { n++; } } n;",
            true,
        ),
        // A cycle held while `finally` runs, then dropped by its `return`.
        (
            "function f() { try { let o = {}; o.o = o; throw o; } finally { return 1; } } f();",
            true,
        ),
        // A cycle held while `finally` runs, then thrown on.
        (
            "let o = {}; o.o = o; try { throw o; } finally { let p = {}; p.p = p; }",
            false,
        ),
        // A thrown value replaced by another before it is caught.
        (
            "let r; try { try { let a = {}; a.a = a; throw a; } finally { let b = {}; b.b = b; throw b; } } catch (e) { r = e === e.b; } r;",
            true,
        ),
        // A thrown value, then the step limit.
        (
            "let o = {}; o.o = o; try { throw o; } catch (e) { while (true) {} }",
            false,
        ),
        // A thrown value lost in a closure that the catch made.
        (
            "let fs = []; try { let o = {}; o.o = o; throw o; } catch (e) { fs.push(() => e); } fs.length;",
            true,
        ),
    ];
    for (source, completes) in scripts {
        assert_eq!(evaluate(source, limits).is_ok(), completes, "{source}");
        assert_eq!(live_objects(), 0, "reference interpreter: {source}");
        let program = compile(source).expect("compiles");
        assert_eq!(program.run(limits).is_ok(), completes, "{source}");
        assert_eq!(live_objects(), 0, "compiled program: {source}");
        assert_eq!(program.interpret(limits).is_ok(), completes, "{source}");
        assert_eq!(live_objects(), 0, "typed interpreter: {source}");
    }
}

#[test]
fn classes_are_freed() {
    let _turn = TURN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let limits = Limits {
        max_steps: 100_000,
        ..Limits::default()
    };
    let scripts = [
        // A class and its prototype hold each other; instances hold both.
        (
            "class A { m() { return A; } } let a = new A(); a.self = a; 1;",
            true,
        ),
        // A hierarchy with fields, statics and closures over `this`.
        (
            "class A { f = () => this; static s = A; } class B extends A { g = () => super.toString; } let b = new B(); b.f() === b;",
            true,
        ),
        // A throw before `super()`, and one in a field initialiser.
        (
            "class A {} class B extends A { constructor() { let o = {}; o.o = o; throw o; } } try { new B(); } catch (e) {} 1;",
            true,
        ),
        (
            "class A { x = (() => { let o = {}; o.o = o; throw o; })(); } try { new A(); } catch (e) {} 1;",
            true,
        ),
        // A subclass of Error thrown and never caught.
        (
            "class E extends Error { constructor() { super('m'); this.self = this; } } throw new E();",
            false,
        ),
        // Classes made in a loop until the step limit.
        (
            "let keep = []; while (true) { keep.push(class { m() { return keep; } }); }",
            false,
        ),
        // Destructuring and spread through cycles, then a failure.
        (
            "let o = {a: {}}; o.a.o = o; let {a, ...r} = o; let [x, ...y] = [o, o]; let c = {...o, s: [...y]}; c.s.push(c); 1;",
            true,
        ),
        (
            "let o = {}; o.o = o; for (const [k, v] of [[o, o]]) { k.v = v; } for (const k in o) {} 1;",
            true,
        ),
        ("let o = {}; o.o = o; let {a: {b}} = {a: null, o};", false),
        (
            "let o = {}; o.o = o; function f({o: {o: p}} = o, ...rest) { rest.push(p); throw rest; } try { f(undefined, o); } catch (e) {} 1;",
            true,
        ),
        // Rest parameters holding a cycle.
        (
            "function f(...r) { r.push(r); return r.length; } f(1, 2);",
            true,
        ),
    ];
    for (source, completes) in scripts {
        assert_eq!(evaluate(source, limits).is_ok(), completes, "{source}");
        assert_eq!(live_objects(), 0, "reference interpreter: {source}");
        let program = compile(source).expect("compiles");
        assert_eq!(program.run(limits).is_ok(), completes, "{source}");
        assert_eq!(live_objects(), 0, "compiled program: {source}");
        assert_eq!(program.interpret(limits).is_ok(), completes, "{source}");
        assert_eq!(live_objects(), 0, "typed interpreter: {source}");
    }
}

#[test]
fn promises_and_their_jobs_are_freed() {
    let _turn = TURN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let limits = Limits {
        max_steps: 100_000,
        ..Limits::default()
    };
    // Each ends with the value of its last statement, or with an error.
    let scripts = [
        // A promise whose reaction captures the promise, never settled.
        (
            "function f() { const p = new Promise(() => {}); p.then(() => p); } f(); 1;",
            true,
        ),
        // The same, settled: the reaction ran and the cycle stays.
        (
            "function f() { const p = Promise.resolve(1); p.then(() => p); p.keep = p; } f(); 1;",
            true,
        ),
        // A promise holding its own resolving functions.
        (
            "function f() { let r; const p = new Promise((res) => { r = res; }); p.r = r; } f(); 1;",
            true,
        ),
        // A promise fulfilled with an object that holds it.
        (
            "function f() { const o = {}; const p = Promise.resolve(o); o.p = p; return p; } f().then((v) => v.p); 1;",
            true,
        ),
        // Never-settled promises with many pending reactions.
        (
            "const p = new Promise(() => {}); for (let i = 0; i < 200; i++) { p.then(() => p); p.catch(() => {}); } 1;",
            true,
        ),
        // Combinators, `finally` and thenables over cycles.
        (
            "function f() { const a = new Promise(() => {}); a.all = Promise.all([a, a]); a.any = Promise.any([a]); a.fin = a.finally(() => a); } f(); 1;",
            true,
        ),
        (
            "function f() { const t = { then(r) { t.r = r; r(t.p); } }; t.p = Promise.resolve(t); t.p.catch((e) => e); } f(); 1;",
            true,
        ),
        (
            "function f() { const w = Promise.withResolvers(); w.promise.w = w; Promise.allSettled([w.promise]).then((v) => v); } f(); 1;",
            true,
        ),
        // Jobs still queued when the top-level code throws.
        (
            "function f() { const o = {}; o.o = o; Promise.resolve(o).then((v) => v); queueMicrotask(() => o); } f(); null.x;",
            false,
        ),
        // Jobs still queued when a microtask throws.
        (
            "queueMicrotask(() => { throw 1; }); function f() { const o = {}; o.o = o; Promise.resolve(o).then((v) => v); } f();",
            false,
        ),
        // Jobs that queue jobs until the step limit.
        (
            "function again() { const o = {}; o.o = o; o.p = Promise.resolve(o).then(again); } again();",
            false,
        ),
        // Rejections never handled, one holding a cycle through its promise.
        ("Promise.reject(1); 1;", false),
        (
            "function f() { const o = {}; o.self = o; o.p = Promise.reject(o); } f();",
            false,
        ),
        // A rejection handled late, after jobs.
        (
            "const p = Promise.reject({}); p.keep = p; Promise.resolve().then(() => {}).then(() => { p.catch(() => 1); }); 1;",
            true,
        ),
        // A chaining cycle.
        (
            "const p = Promise.resolve().then(() => p); p.catch((e) => e); 1;",
            true,
        ),
    ];
    for (source, completes) in scripts {
        assert_eq!(evaluate(source, limits).is_ok(), completes, "{source}");
        assert_eq!(live_objects(), 0, "reference interpreter: {source}");
        let program = compile(source).expect("compiles");
        assert_eq!(program.run(limits).is_ok(), completes, "{source}");
        assert_eq!(live_objects(), 0, "compiled program: {source}");
        assert_eq!(program.interpret(limits).is_ok(), completes, "{source}");
        assert_eq!(live_objects(), 0, "typed interpreter: {source}");
    }
}
