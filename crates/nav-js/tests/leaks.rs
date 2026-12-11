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
            "let o = {}; o.o = o; '😀'.replace(new RegExp('\\\\ud83d', 'g'), () => o);",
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
