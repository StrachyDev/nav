// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Strings with lone surrogates (half of a surrogate pair without its other
//! half), and regular expressions over UTF-16 code units. Every program
//! runs three ways, which must agree; expected results come from Node.js:
//! `tests/data/gen-surrogates.js` generates the table.
//!
//! As in the generator, `@u` in a source below stands for `\u`.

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
fn surrogates_match_javascript() {
    check_table(include_str!("data/surrogates.tsv"), 300);
}

/// Random patterns over halves of pairs, written as escapes or as the code
/// units themselves, matched by `exec`, `replace`, `split`, `match` and
/// `search` against random strings with lone surrogates
/// (`tests/data/gen-surrogate-programs.js`).
#[test]
fn random_patterns_over_lone_surrogates_match_javascript() {
    check_table(include_str!("data/surrogate-programs.tsv"), 300);
}

/// What the engine does not provide yet for strings with lone surrogates is
/// refused, never run wrong.
#[test]
fn unprovided_uses_of_lone_surrogates_are_refused() {
    for script in [
        // Property keys.
        r#"({"@ud801": 1})"#,
        r#"const o = {}; o["@ud801"] = 1"#,
        r#"({})["@udc00"]"#,
        r#""@ud801" in {}"#,
        r#"JSON.parse('{"\@ud801": 1}')"#,
        r#"JSON.stringify({a: 1}, ["@ud801"])"#,
        r#"const k = "@ud801"; ({[k]: 1})"#,
        // Conversions that need UTF-8.
        r#""@ud801".toUpperCase()"#,
        r#""a@udc00".toLowerCase()"#,
        r#"parseInt("12@ud801")"#,
        r#"parseFloat("1.5@ud801")"#,
        r#"new Error("@ud801")"#,
        r#"new Date("@ud801")"#,
        r#"JSON.stringify({a: 1}, null, "@ud801")"#,
        r#"JSON.parse("@ud801")"#,
        r#"console.log("%s@ud801", 1)"#,
        // Regular expressions converted to strings, and their errors.
        r#"String(new RegExp("@ud801"))"#,
        r#""" + new RegExp("@udc00", "g")"#,
        r#"console.log(new RegExp("@ud801"))"#,
        r#"new RegExp("@ud801(")"#,
        r#"new RegExp("[@udc00-@ud800]")"#,
        r#"new RegExp("a", "@ud801")"#,
        // Messages that would show one.
        r#"throw "@ud801""#,
        r#""@ud801"()"#,
        r#""@ud801".foo()"#,
        r#"new "@ud801""#,
        r#""use strict"; "@ud801".x = 1"#,
        r#""a" in "@ud801""#,
        r#"class A extends "@ud801" {}"#,
        r#"function F() {} Object.defineProperty(F, "name", {value: "@ud801"}); class A extends new F() {}"#,
        r#"new Map("@ud801")"#,
        r#"Symbol.keyFor("@ud801")"#,
        r#"Object.defineProperty({}, "x", "@ud801")"#,
        r#"Object.create("@ud801")"#,
        r#"null["@ud801"]"#,
        r#"Promise.reject("@ud801")"#,
        r#"(async () => { throw "@ud801"; })()"#,
    ] {
        let script = script.replace("@u", "\\u");
        let result = three_ways(&script);
        assert!(
            result.starts_with("error\tUnsupported\t") || result.contains("\nerror\tUnsupported\t"),
            "{script}: {result}"
        );
    }
}
