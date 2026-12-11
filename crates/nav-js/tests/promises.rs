// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Promises, their jobs and `queueMicrotask`: the order of every logged
//! line, the values, the errors and how a run ends. Every program runs
//! three ways, which must agree. Expected results come from Node.js;
//! `tests/data/gen-promises.js` generates the table, and
//! `tests/data/gen-promise-programs.js` the random programs.

use nav_js::{ErrorKind, Limits, Value, compile, evaluate, evaluate_with_output};

/// What `nav-js batch` prints for a run: the logged lines, then the result.
fn describe(result: &Result<Value, nav_js::Error>, output: &[String]) -> String {
    let mut lines: Vec<String> = output.iter().map(|line| format!("log\t{line}")).collect();
    lines.push(match result {
        Ok(value) => format!("ok\t{value}"),
        Err(error) => format!("error\t{:?}\t{}", error.kind(), error.message()),
    });
    lines.join("\n")
}

fn three_ways(source: &str) -> String {
    let limits = Limits::default();
    let (reference, output) = evaluate_with_output(source, limits);
    let reference = describe(&reference, &output);
    let program = match compile(source) {
        Ok(program) => program,
        Err(error) => {
            let compiled = describe(&Err(error), &[]);
            assert_eq!(compiled, reference, "compile vs reference\n{source}");
            return compiled;
        }
    };
    let (native, output) = program.run_with_output(limits);
    let native = describe(&native, &output);
    assert_eq!(native, reference, "native vs reference\n{source}");
    let typed = describe(&program.interpret(limits), &output);
    assert_eq!(typed, reference, "typed vs reference\n{source}");
    reference
}

/// Decodes a JSON string literal, as `JSON.stringify` writes them.
fn json_string(text: &str) -> String {
    let inner = text
        .strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'))
        .expect("a JSON string");
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('b') => out.push('\u{8}'),
            Some('f') => out.push('\u{c}'),
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                let code = u32::from_str_radix(&hex, 16).expect("a \\u escape");
                out.push(char::from_u32(code).expect("a scalar value"));
            }
            Some(other) => out.push(other),
            None => panic!("a dangling escape"),
        }
    }
    out
}

/// Runs every program of a table and lists those that differ. A syntax
/// error matches by kind only: messages differ between parsers.
fn check_table(table: &str, minimum: usize) {
    let mut failures = Vec::new();
    let mut count = 0;
    for line in table.lines().filter(|line| !line.is_empty()) {
        let (source, expected) = line.split_once('\t').expect("two columns");
        let source = json_string(source);
        let expected = json_string(expected);
        let actual = three_ways(&source);
        let both_syntax =
            expected.starts_with("error\tSyntax\t") && actual.starts_with("error\tSyntax\t");
        if actual != expected && !both_syntax {
            failures.push(format!(
                "{source}\n  expected: {expected:?}\n  actual:   {actual:?}"
            ));
        }
        count += 1;
    }
    assert!(
        failures.is_empty(),
        "{} of {count} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(count >= minimum, "only {count} cases");
}

#[test]
fn promises_match_javascript() {
    check_table(include_str!("data/promises.tsv"), 200);
}

#[test]
fn random_promise_graphs_match_javascript() {
    check_table(include_str!("data/promise-programs.tsv"), 250);
}

/// What cannot be exact is refused, never approximated.
#[test]
fn unsupported_promise_features_are_refused() {
    let scripts = [
        // Node.js and browsers throw different errors.
        "queueMicrotask(1)",
        "queueMicrotask()",
        "new queueMicrotask(() => {})",
        // Another constructor would build the promises.
        "Promise.resolve.call(function () {}, 1)",
        "Promise.all.call(function () {}, [])",
        "Promise.withResolvers.call(Object)",
        // Iterables the engine does not have yet.
        "Promise.all(Object.create([]))",
        "Promise.all(Object.create(String.prototype))",
    ];
    for source in scripts {
        let error = evaluate(source, Limits::default()).expect_err(source);
        assert_eq!(error.kind(), ErrorKind::Unsupported, "{source}: {error}");
        let program = compile(source).expect("compiles");
        let error = program.run(Limits::default()).expect_err(source);
        assert_eq!(error.kind(), ErrorKind::Unsupported, "{source}: {error}");
    }
}

/// A job loop that never ends stops at the step limit, whatever it queues.
#[test]
fn endless_job_loops_reach_the_step_limit() {
    let limits = Limits {
        max_steps: 200_000,
        ..Limits::default()
    };
    let scripts = [
        "function again() { queueMicrotask(again); } again();",
        "function again() { Promise.resolve().then(again); } again();",
        "let p = Promise.resolve(); function again() { p = p.then(again); } again();",
        "const t = { then(r) { r(t); } }; Promise.resolve(t);",
    ];
    for source in scripts {
        let error = evaluate(source, limits).expect_err(source);
        assert_eq!(error.kind(), ErrorKind::Limit, "{source}: {error}");
        let program = compile(source).expect("compiles");
        let error = program.run(limits).expect_err(source);
        assert_eq!(error.kind(), ErrorKind::Limit, "{source}: {error}");
        let error = program.interpret(limits).expect_err(source);
        assert_eq!(error.kind(), ErrorKind::Limit, "{source}: {error}");
    }
}

/// Every job costs a step, even one that runs no function of the script:
/// the same chain of 20 000 empty reactions fits the limit while its root
/// stays pending (about 60 000 steps), not once it is fulfilled and the
/// 20 000 jobs run (about 80 000).
#[test]
fn each_job_costs_a_step() {
    let limits = Limits {
        max_steps: 70_000,
        ..Limits::default()
    };
    let chain = "for (let i = 0; i < 20000; i++) { p = p.then(); } 1;";
    let pending = format!("let p = new Promise(() => {{}}); {chain}");
    let fulfilled = format!("let p = Promise.resolve(); {chain}");
    let program = compile(&pending).expect("compiles");
    assert!(evaluate(&pending, limits).is_ok());
    assert!(program.run(limits).is_ok());
    assert!(program.interpret(limits).is_ok());
    let program = compile(&fulfilled).expect("compiles");
    for error in [
        evaluate(&fulfilled, limits).expect_err("reference"),
        program.run(limits).expect_err("native"),
        program.interpret(limits).expect_err("typed"),
    ] {
        assert_eq!(error.kind(), ErrorKind::Limit, "{error}");
    }
}

/// Async functions and `await`; `tests/data/gen-async.js` generates the
/// table.
#[test]
fn async_functions_match_javascript() {
    check_table(include_str!("data/async.tsv"), 100);
}

/// Random async programs; `tests/data/gen-async-programs.js` generates the
/// table.
#[test]
fn random_async_programs_match_javascript() {
    check_table(include_str!("data/async-programs.tsv"), 200);
}
