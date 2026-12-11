// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Objects never outlive a run, even a failed one. The count of live objects
//! is global to the process, so this file holds a single test: no other test
//! of this binary runs at the same time.

use nav_js::{Limits, compile, evaluate, live_objects};

#[test]
fn failed_runs_free_their_objects() {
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
