// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Symbols. Every program runs three ways, which must agree; expected
//! results come from Node.js: `tests/data/gen-symbols.js` generates the
//! table.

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
fn symbols_match_javascript() {
    check_table(include_str!("data/symbols.tsv"), 60);
}

/// What the engine does not provide yet is refused, never run wrong.
#[test]
fn unprovided_symbol_uses_are_refused() {
    for script in [
        "class A { static [Symbol('x')] = 1 } 1",
        "class R { [Symbol.dispose]() {} } 1",
        "({[Symbol.iterator]() { return this; }})",
        "({[String('k')]: class {}})",
        "(function () {})[Symbol.hasInstance]",
        "Symbol()[Symbol.toPrimitive]",
        "[][Symbol.unscopables]",
        "Array[Symbol.species]",
        "/x/[Symbol.match]",
        "Function.prototype[Symbol.hasInstance]",
        "[].values()[Symbol.dispose]",
        "Array.prototype[Symbol.iterator].call('ab')",
        "(function () { return [...arguments[Symbol.iterator]()]; })(1)",
        "delete Math[Symbol.toStringTag]",
        "Object.getOwnPropertySymbols(Array.prototype)",
        "(function () { return Object.getOwnPropertySymbols(arguments); })()",
        "Array[Symbol.species] = 1",
        "(function () {})[Symbol.hasInstance] = 1",
        "console.log(Object.assign(new Map(), {[Symbol()]: 1}))",
        "const o = {next() { return {done: true}; }}; o[Symbol.iterator] = function () { return this; }; [...o]",
        "const o = {}; o[Symbol.toPrimitive] = function () { return 42; }; +o",
        "const o = {}; o[Symbol.toStringTag] = 'X'; Object.prototype.toString.call(o)",
        "function F() {} Object.defineProperty(F, Symbol.hasInstance, {value: function () { return true; }}); 1 instanceof F",
        "({[Symbol.iterator]: 1})",
        "Object.defineProperties({}, {[Symbol.toStringTag]: {value: 'X'}})",
        "Object.getOwnPropertyNames(Symbol)",
        "Object.getOwnPropertyNames(Symbol.prototype)",
        "const s = Symbol('a'); const o = {}; Object.defineProperty(o, s, {value: 1}); Object.defineProperty(o, s, {value: 2})",
        "Object(Symbol('a'))",
        "console.log('%j', {a: 1})",
        // Calls V8 prints in ways the engine does not know.
        "function f() { return 1; } [...(0, f)()]",
        "[...(() => 1)()]",
        "function f() { return 1; } const [a] = (f());",
        "function f() { return () => 1; } const [a] = f()();",
    ] {
        let result = three_ways(script);
        assert!(
            result.starts_with("error\tUnsupported\t") || result.contains("\nerror\tUnsupported\t"),
            "{script}: {result}"
        );
    }
}
