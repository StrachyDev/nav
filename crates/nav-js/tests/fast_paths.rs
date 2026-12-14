// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The fast paths of the engine (section M6z of `docs/compilation.md`):
//! property reads and writes without the long way, `+` and comparisons of
//! two numbers, `%` in machine code, integers printed without float
//! formatting, reused argument vectors. Every program runs three ways,
//! which must agree. Expected results come from Node.js run with `TZ=UTC`:
//! `tests/data/gen-fast-paths.js` generates the table.

use nav_js::{Limits, Value, compile, evaluate_with_output};

/// What `nav-js batch` prints for a run: the logged lines, then the result.
fn describe(result: &Result<Value, nav_js::Error>, output: &[String]) -> String {
    let mut lines: Vec<String> = output.iter().map(|line| format!("log\t{line}")).collect();
    lines.push(match result {
        Ok(value) => format!("ok\t{value}"),
        Err(error) => format!("error\t{:?}\t{}", error.kind(), error.message()),
    });
    lines.join("\n")
}

fn three_ways_with(source: &str, limits: Limits) -> String {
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

fn three_ways(source: &str) -> String {
    three_ways_with(source, Limits::default())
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
fn fast_paths_match_javascript() {
    check_table(include_str!("data/fast-paths.tsv"), 110);
}

/// The programs of the table reach the paths they are there for: `%` of
/// two numbers in machine code, `+` and comparisons as dynamic operations
/// (`dyn.add`, `dyn.lt`, `dyn.le` in the dump), not typed ones.
#[test]
fn the_table_reaches_the_fast_paths() {
    let table = include_str!("data/fast-paths.tsv");
    let source = |prefix: &str| {
        let line = table
            .lines()
            .find(|line| {
                json_string(line.split_once('\t').expect("two columns").0).contains(prefix)
            })
            .unwrap_or_else(|| panic!("no case with {prefix}"));
        json_string(line.split_once('\t').expect("two columns").0)
    };
    for prefix in [
        "function rem(a, b) { return a % b; } [rem(-1, -1)",
        "function remLoop(a, b, n)",
    ] {
        let program = compile(&source(prefix)).expect("compiles");
        let stats = program.stats();
        assert!(
            stats.native_specializations >= 1,
            "{prefix}\n{}",
            program.dump()
        );
    }
    for prefix in [
        "const xs = [-0, 'x', 1];",
        "const xs = [-0, 'x', 0];",
        "const xs = [NaN, 'x', 1];",
        "const xs = [1, Symbol('s')]; xs[0] + xs[1]",
        "const xs = [1, null, undefined, true];",
    ] {
        let dump = compile(&source(prefix)).expect("compiles").dump();
        assert!(
            ["dyn.add(", "dyn.lt(", "dyn.le("]
                .iter()
                .any(|op| dump.contains(op)),
            "{prefix}\n{dump}"
        );
    }
}

/// What the engine does not provide yet is refused, never run wrong: the
/// cases of the table that would need it.
#[test]
fn unprovided_uses_near_the_fast_paths_are_refused() {
    for script in [
        "const o = {a: 1}; Object.defineProperty(o, 'a', {get() { return 'got'; }}); function r(x) { return x.a; } [r(o), r({a: 2}), r(o)]",
        "const a = [1]; a[3] = 4; [1 in a, 3 in a]",
        "const a = [1, 2]; Object.defineProperty(a, '0', {value: 7, writable: false}); a[0] = 8; [a[0], a[1]]",
        "var g = 1; function f() { return globalThis.g; } const x = f(); globalThis.g = 5; [x, g, f()]",
        "Object.is(-0 + -0, -0)",
    ] {
        let result = three_ways(script);
        assert!(
            result.starts_with("error\tUnsupported\t") || result.contains("\nerror\tUnsupported\t"),
            "{script}: {result}"
        );
    }
}
