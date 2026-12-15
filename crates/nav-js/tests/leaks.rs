// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Objects never outlive a run, even a failed one. The count of live objects
//! is global to the process, so this file holds a single test: no other test
//! of this binary runs at the same time.

use std::sync::Mutex;

use nav_js::{Limits, compile, evaluate, live_objects, open_cursors};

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

#[test]
fn maps_and_sets_free_their_entries() {
    let _turn = TURN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let limits = Limits {
        max_steps: 200_000,
        ..Limits::default()
    };
    // Each ends with the value of its last statement, or with an error.
    let scripts = [
        // A map holding itself, as a key and as a value.
        ("let m = new Map(); m.set(m, m); m.size;", true),
        // A set holding itself.
        ("let s = new Set(); s.add(s); s.size;", true),
        // A key-value cycle through a map: the value holds the map.
        (
            "let m = new Map(); let k = {}; m.set(k, {map: m, key: k}); m.size;",
            true,
        ),
        // A cycle through two maps and an own property.
        (
            "let a = new Map(); let b = new Set([a]); a.set('b', b); a.self = a; b.size;",
            true,
        ),
        // Maps in closures that refer to them.
        (
            "function make() { const m = new Map(); m.set('f', () => m.size); return m; } let n = 0; for (let i = 0; i < 200; i++) n += make().get('f')(); n;",
            true,
        ),
        // Cycles left behind in many maps, deleted, cleared and compacted.
        (
            "let keep = new Map(); for (let i = 0; i < 300; i++) { let m = new Map([[i, null]]); m.set(i, m); keep.set(i % 7, m); if (i % 5 === 0) keep.delete(i % 7); if (i % 50 === 0) keep.clear(); } keep.size;",
            true,
        ),
        // A cycle through a `forEach` callback that throws, caught.
        (
            "let m = new Map([[1, 1]]); m.set('m', m); try { m.forEach(() => { throw m; }); } catch (e) { e.set(2, e); } m.size;",
            true,
        ),
        // `Map.groupBy` whose groups hold the source.
        (
            "let a = [1, 2, 3]; let g = Map.groupBy(a, () => a); a.push(g); g.size;",
            true,
        ),
        // Set methods on cyclic sets.
        (
            "let s = new Set(); s.add(s); let t = new Set([s]); t.add(t); s.union(t).intersection(t).size;",
            true,
        ),
        // A cycle, then an uncaught TypeError.
        (
            "let m = new Map(); m.set(m, 1); Map.prototype.get.call({}, 1);",
            false,
        ),
        // A cycle, then a `forEach` that runs out of steps.
        (
            "let m = new Map([[0, 0]]); m.set('m', m); let i = 0; m.forEach((v, k) => { m.delete(k); m.set(++i, m); });",
            false,
        ),
        // A cycle, then a refusal.
        ("let s = new Set(); s.add(s); console.log('%s', s);", false),
        // Cycles, then the step limit while copying sets.
        (
            "let s = new Set(); s.add(s); let big = new Set([s]); for (let i = 0; i < 20; i++) big.add(i); while (true) { new Set(big).add(s); }",
            false,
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
fn waiting_async_functions_are_freed() {
    let _turn = TURN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let limits = Limits {
        max_steps: 2_000_000,
        ..Limits::default()
    };
    let scripts = [
        // A frame waiting for a promise nobody keeps.
        (
            "async function f() { const o = {}; o.o = o; await new Promise(() => {}); } f(); 1;",
            true,
        ),
        // A frame that holds the promise it waits for, and itself.
        (
            "let keep; async function f() { const p = new Promise(() => {}); keep = {p}; keep.self = keep; await p; } f(); 1;",
            true,
        ),
        // Frames resumed, rejected and failed.
        (
            "async function f() { let o = {}; o.o = o; await null; throw o; } f().catch((e) => e.o); 1;",
            true,
        ),
        (
            "async function f() { await Promise.reject(new Error('x')); } f(); 1;",
            false,
        ),
        (
            "async function f() { while (true) { await null; } } f(); 1;",
            false,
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
    // Thousands of abandoned waits fit in few objects: each is freed with
    // its promise during the run, not at its end.
    let small = Limits {
        max_objects: 2_000,
        ..limits
    };
    let source = "async function f(i) { const o = {i}; await new Promise(() => {}); return o; } for (let i = 0; i < 20000; i++) f(i); 'done';";
    assert!(evaluate(source, small).is_ok(), "reference interpreter");
    let program = compile(source).expect("compiles");
    assert!(program.run(small).is_ok(), "compiled program");
    assert!(program.interpret(small).is_ok(), "typed interpreter");
    assert_eq!(live_objects(), 0);
}

#[test]
fn regular_expressions_are_freed() {
    let _turn = TURN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let limits = Limits {
        max_steps: 100_000,
        ..Limits::default()
    };
    // Each ends with the value of its last statement, or with an error.
    let scripts = [
        // A regular expression in a cycle, with matches and their groups.
        (
            "let re = new RegExp('(?<a>x)(y)?', 'dg'); re.self = re; let m = re.exec('xx'); m.re = re; re.m = m; m.groups.m = m; m.indices.length;",
            true,
        ),
        // Replacement functions that keep what they are given.
        (
            "let keep = []; 'a-b-c'.replace(new RegExp('(?<x>\\\\w)', 'g'), (m, x, i, s, g) => { g.keep = keep; keep.push(g); return x; }); keep.length;",
            true,
        ),
        // Matches, splits and searches in a loop.
        (
            "let n = 0; for (let i = 0; i < 200; i++) { let re = new RegExp('(a)|b', 'g'); re.r = re; n += 'abab'.match(re).length + 'a,b'.split(new RegExp(',')).length + 'ab'.search(re); } n;",
            true,
        ),
        // A syntax error after cycles.
        (
            "let re = new RegExp('a'); re.self = re; new RegExp('(');",
            false,
        ),
        // The step limit in the middle of backtracking.
        (
            "let re = new RegExp('(a+)+b'); re.self = re; re.test('a'.repeat(40));",
            false,
        ),
        // A refusal in the middle of a replacement.
        (
            "let o = {}; o.o = o; '😀'.replace(new RegExp('\\\\ud83d', 'g'), () => o.o && 'a'.normalize());",
            false,
        ),
        // A thrown error caught after a cycle through a match.
        (
            "let r; try { let m = new RegExp('a').exec('a'); m.m = m; throw m; } catch (e) { r = e.m === e; } r;",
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
fn dates_are_freed() {
    let _turn = TURN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let limits = Limits {
        max_steps: 100_000,
        ..Limits::default()
    };
    // Each ends with the value of its last statement, or with an error.
    let scripts = [
        // Dates in a cycle, through their own properties and an array.
        (
            "let d = new Date(0); d.self = d; let e = new Date(d); e.d = d; d.list = [d, e]; d.getTime() + e.getTime();",
            true,
        ),
        // Dates made and converted in a loop, through `toString` and
        // `valueOf`, JSON and `console.log`.
        (
            "let n = 0; for (let i = 0; i < 200; i++) { let d = new Date(i * 1e9); d.d = d; n += (d + '').length + (+d) + JSON.stringify({d}).length; console.log(d); } n > 0;",
            true,
        ),
        // A setter whose argument converts through a closure holding a cycle.
        (
            "let o = {}; o.o = o; let d = new Date(0); d.setHours({valueOf() { o.d = d; return 1; }}, 2); d.getTime();",
            true,
        ),
        // An error thrown from the conversion of a setter's argument.
        (
            "let d = new Date(0); d.self = d; d.setMonth({valueOf() { throw d; }});",
            false,
        ),
        // `toISOString` of an invalid date after cycles.
        (
            "let d = new Date(NaN); d.self = d; let a = [d]; a.push(a); d.toISOString();",
            false,
        ),
        // A refusal of a legacy date string after cycles.
        (
            "let d = new Date(0); d.self = d; Date.parse('2020-06-15 10:20');",
            false,
        ),
        // The step limit while dates pile up in a cycle.
        (
            "let keep = new Date(0); while (true) { let d = new Date(1); d.prev = keep; keep.next = d; keep = d; }",
            false,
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
fn realms_free_everything_when_closed() {
    let _turn = TURN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let limits = Limits {
        max_steps: 200_000,
        ..Limits::default()
    };
    let scripts = [
        // Cycles between the globals of several scripts.
        "let a = {}; a.self = a; function keep() { return a; }",
        "let b = {a}; a.b = b; const f = () => b; b.f = f;",
        "class C { m() { return b; } } a.c = new C(); a.c.self = a.c;",
        // An async function waiting for ever, holding globals.
        "async function wait() { const held = [a, b]; held.push(held); await new Promise(() => {}); } wait();",
        // Failed scripts: a throw, a dead zone, the step limit.
        "let o = {}; o.o = o; throw o;",
        "throw 0; let dead = {};",
        "let spin = {}; spin.spin = spin; while (true) {}",
        "keep().b.f().a === a",
    ];
    for reference in [false, true] {
        let mut realm = if reference {
            nav_js::Realm::reference(limits)
        } else {
            nav_js::Realm::new(limits)
        }
        .expect("a realm");
        let mut results = Vec::new();
        for script in scripts {
            results.push(realm.run_script(script).0.is_ok());
        }
        assert_eq!(
            results,
            [true, true, true, true, false, false, false, true],
            "reference: {reference}"
        );
        let memory = realm.close().expect("the realm closes");
        assert!(memory.peak > 0);
        assert_eq!(live_objects(), 0, "reference: {reference}");
    }
}

#[test]
fn realms_free_garbage_between_scripts() {
    let _turn = TURN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let limits = Limits {
        max_objects: 2_000,
        ..Limits::default()
    };
    let mut realm = nav_js::Realm::new(limits).expect("a realm");
    // Each script makes cycles it drops: many more objects over the
    // realm's life than it may hold at once.
    realm.run_script("let total = 0;").0.expect("declares");
    for _ in 0..50 {
        let (result, _) = realm.run_script(
            "for (let i = 0; i < 100; i++) { let o = {i}; o.o = o; total += o.i; } total",
        );
        result.expect("runs within the limit");
    }
    let (result, _) = realm.run_script("total");
    assert_eq!(result.expect("reads").to_string(), "247500");
    realm.close().expect("the realm closes");
    assert_eq!(live_objects(), 0);
}

#[test]
fn pending_timers_are_freed_with_their_realm() {
    let _turn = TURN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for reference in [false, true] {
        let mut realm = if reference {
            nav_js::Realm::reference(Limits::default())
        } else {
            nav_js::Realm::new(Limits::default())
        }
        .expect("a realm");
        let scripts = [
            // Timers that hold cycles, some never due, one cleared.
            "let o = {}; o.o = o; setTimeout(() => o, 1e9); const i = setInterval((x) => x, 10, o);",
            "const t = setTimeout(() => o, 5); clearTimeout(t); setTimeout(() => { o.again = setTimeout(() => o, 1e9); }, 1);",
            // A callback that throws after making a cycle.
            "setTimeout(() => { const c = {}; c.c = c; throw c; }, 2);",
        ];
        for script in scripts {
            realm.run_script(script).0.expect("runs");
        }
        let tasks = realm.advance(25.0);
        assert_eq!(tasks.len(), 4, "reference: {reference}");
        realm.close().expect("the realm closes");
        assert_eq!(live_objects(), 0, "reference: {reference}");
    }
}

/// Iterators and their maps are freed, and every iteration of a map or a
/// set gives its cursor back: at its end, when a loop leaves it, when its
/// iterator dies unfinished (by reference counting or in a cycle), when an
/// async function waiting inside a loop is abandoned, and when the run
/// fails. A map that dies does not give its cursors back to the count, so
/// a cursor left registered in a map shows here even once the map is gone.
#[test]
fn iterators_free_and_give_back_their_cursors() {
    let _turn = TURN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let limits = Limits {
        max_steps: 2_000_000,
        ..Limits::default()
    };
    // Each ends with the value of its last statement, or with an error.
    let scripts = [
        // An iterator in a cycle with its map.
        (
            "let m = new Map([[1, 1]]); let it = m.keys(); m.set('it', it); it.self = it; m.size;",
            true,
        ),
        // Iterators of every kind holding what they walk, in cycles.
        (
            "let s = new Set(); let e = s.entries(); s.add(e); s.add(s.values()); let a = [1]; let ai = a.entries(); a.push(ai); let r = 'aaa'.matchAll(new RegExp('a', 'g')); r.r = r; r.next(); s.size + a.length;",
            true,
        ),
        // Iterators abandoned mid-iteration, alone or in cycles.
        (
            "let m = new Map(); for (let i = 0; i < 50; i++) m.set(i, i); for (let i = 0; i < 300; i++) { let it = m.keys(); it.next(); if (i % 2) it.self = {it}; } m.size;",
            true,
        ),
        // Abandoned iterators while entries go and the map compacts.
        (
            "let s = new Set(); for (let i = 0; i < 100; i++) s.add(i); let keep = []; for (let i = 0; i < 100; i++) { let it = s.values(); it.next(); keep[i % 3] = it; s.delete(i); s.add(i + 100); } s.size;",
            true,
        ),
        // Loops left by `break`, `return` and exceptions.
        (
            "let s = new Set([1, 2, 3]); function f() { for (const x of s) return x; } let n = 0; for (let i = 0; i < 100; i++) { for (const x of s) break; n += f(); try { for (const x of s.values()) throw x; } catch (e) { n += e; } } n;",
            true,
        ),
        // A loop over an iterator object, left early: the iterator keeps
        // its place and its cursor until it dies.
        (
            "let m = new Map([[1, 1], [2, 2]]); let it = m.keys(); for (const k of it) break; let after = it.next().value; it = null; after;",
            true,
        ),
        // Destructuring that steps, takes or spreads.
        (
            "let s = new Set([1, 2, 3]); let n = 0; for (let i = 0; i < 100; i++) { const [a = 0, b] = s; const [c] = s.values(); const [d, ...e] = s.keys(); n += a + b + c + d + e.length + [...s.entries()].length; } n;",
            true,
        ),
        // Async functions waiting inside a loop over a map, abandoned.
        (
            "let m = new Map([[1, 1], [2, 2]]); async function f() { for (const x of m) { await new Promise(() => {}); } } for (let i = 0; i < 100; i++) f(); m.size;",
            true,
        ),
        // The same over iterator objects, in a cycle with their promise.
        (
            "let m = new Map([[1, 1]]); async function f(it) { const p = new Promise(() => {}); it.p = p; for (const x of it) { await p; } } for (let i = 0; i < 100; i++) f(m.entries()); m.size;",
            true,
        ),
        // A waiting loop kept until the end of the run.
        (
            "let keep = []; let s = new Set([1, 2]); async function f() { const p = new Promise(() => {}); keep.push(p); for (const x of s) { await p; } } f(); keep.self = keep; 1;",
            true,
        ),
        // Failed runs: an exception, the step limit and a refusal, inside
        // loops and with iterators in cycles.
        (
            "let m = new Map([[1, 1]]); let it = m.entries(); it.next(); m.set('it', it); null.x;",
            false,
        ),
        (
            "let s = new Set([1, 2]); s.add(s.values()); for (const x of s) { while (true) {} }",
            false,
        ),
        (
            "let m = new Map([[1, 1]]); for (const [k] of m) { let it = m.keys(); it.it = it; it.next = 1; }",
            false,
        ),
    ];
    for (source, completes) in scripts {
        assert_eq!(evaluate(source, limits).is_ok(), completes, "{source}");
        assert_eq!(live_objects(), 0, "reference interpreter: {source}");
        assert_eq!(open_cursors(), 0, "reference interpreter: {source}");
        let program = compile(source).expect("compiles");
        assert_eq!(program.run(limits).is_ok(), completes, "{source}");
        assert_eq!(live_objects(), 0, "compiled program: {source}");
        assert_eq!(open_cursors(), 0, "compiled program: {source}");
        assert_eq!(program.interpret(limits).is_ok(), completes, "{source}");
        assert_eq!(live_objects(), 0, "typed interpreter: {source}");
        assert_eq!(open_cursors(), 0, "typed interpreter: {source}");
    }
    // Patterns that step an iterator of a map or a set, then the step
    // limit inside the same function.
    for source in [
        "let m = new Map([[1, undefined], [2, 2]]); function f() { const [[k, v = 0]] = m; while (true) {} } f();",
        "let s = new Set([1, 2, 3]); function f() { let a; [a = 0] = s.values(); while (true) {} } f();",
    ] {
        let short = Limits {
            max_steps: 50_000,
            ..limits
        };
        assert!(evaluate(source, short).is_err(), "{source}");
        assert_eq!(live_objects(), 0, "{source}");
        assert_eq!(open_cursors(), 0, "{source}");
    }
    // Thousands of abandoned waiting loops fit in few objects: each frame,
    // its hidden iterator and its cursor go with its promise during the
    // run.
    let small = Limits {
        max_objects: 2_000,
        ..limits
    };
    let source = "let m = new Map([[1, 1]]); async function f() { for (const x of m) { await new Promise(() => {}); } } for (let i = 0; i < 20000; i++) f(); 'done';";
    assert!(evaluate(source, small).is_ok(), "reference interpreter");
    let program = compile(source).expect("compiles");
    assert!(program.run(small).is_ok(), "compiled program");
    assert!(program.interpret(small).is_ok(), "typed interpreter");
    assert_eq!(live_objects(), 0);
    assert_eq!(open_cursors(), 0);
}
