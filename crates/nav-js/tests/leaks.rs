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
        // A cycle, then a refused iterator.
        ("let s = new Set(); s.add(s); s.values();", false),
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
