// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Iterator objects: `keys()`, `values()` and `entries()` of maps, sets
//! and arrays, `String.prototype.matchAll`, their `next`, the state they
//! share with `for...of`, spread and destructuring, the collection
//! changing under them, their prototypes and `console.log`. Every program
//! runs three ways, which must agree. Expected results come from Node.js:
//! `tests/data/gen-iterators.js` and `tests/data/gen-iterator-programs.js`
//! generate the tables.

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
fn iterators_match_javascript() {
    check_table(include_str!("data/iterators.tsv"), 250);
}

/// Random programs stepping, walking, spreading and destructuring the
/// iterators of a map, a set and an array while the collections change and
/// compact, and `matchAll` over random strings.
#[test]
fn random_iterator_programs_match_javascript() {
    check_table(include_str!("data/iterator-programs.tsv"), 300);
}

/// What would make stepping an iterator directly differ from its protocol,
/// what the engine does not have (the iterator helpers, `Iterator`), and
/// objects iterated as array-likes, are refused rather than approximated.
#[test]
fn refusals() {
    for source in [
        // An own `next` or `return`, which the protocol would call.
        "let it = [1].values(); it.next = () => ({done: true}); [...it]",
        "let it = new Map().keys(); it.return = () => ({});",
        "Object.defineProperty(new Set().values(), 'next', {value: 1})",
        "Object.assign(new Map().entries(), {return: 1})",
        // Also as a class field on an iterator a parent constructor gives.
        "function A() { return [1, 2].values(); } class B extends A { next = () => ({done: true}); } [...new B()]",
        "function A() { return new Map([[1, 1]]).keys(); } class B extends A { return = () => ({}); } for (const x of new B()) break;",
        // Another prototype, or an object inheriting from an iterator.
        "Object.setPrototypeOf(new Map().keys(), {})",
        "let it = new Set().values(); it.__proto__ = null;",
        "Object.create(new Set().values())",
        "Object.create(Object.getPrototypeOf([].keys()))",
        "({__proto__: Object.getPrototypeOf(new Map().keys())})",
        "function F() {} F.prototype = new Map().keys(); new F()",
        "class A {} A.prototype.__proto__ = Object.getPrototypeOf([].keys());",
        // The iterator helpers and `Iterator`.
        "new Map().keys().constructor",
        "let it = new Map().keys(); it.constructor = 1;",
        "new Map().keys().map",
        "[1].values().toArray()",
        "'some' in [].keys()",
        "Object.getPrototypeOf(Object.getPrototypeOf([].keys())).hasOwnProperty('take')",
        // Like the members of other built-in objects the engine lacks.
        "Object.prototype.hasOwnProperty.call(Math, 'f16round')",
        "Iterator",
        "typeof Iterator",
        "for (const x of Object.getPrototypeOf(Object.getPrototypeOf([].keys()))) {}",
        // Objects iterated as array-likes, or `Array.prototype.values` of
        // something other than an array.
        "[...Object.create([1, 2])]",
        "for (const x of Object.create([1])) {}",
        "const [a] = Object.create(['x']);",
        "new Set(Array.prototype)",
        "Promise.all(Object.create(['a']))",
        "Object.fromEntries(Object.create([['a', 1]]))",
        "Array.prototype.keys.call({length: 1})",
        "Array.prototype.values.call('ab')",
        // `%s`, `%o` and `%j` of an iterator.
        "console.log('%s', new Map([[1, 2]]).keys())",
        "console.log('%o', [1].values())",
        "console.log('%j', new Set().entries())",
    ] {
        let result = three_ways(source);
        assert!(
            result.starts_with("error\tUnsupported\t"),
            "{source}: {result}"
        );
    }
}
