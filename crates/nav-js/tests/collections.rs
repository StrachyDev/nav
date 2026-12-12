// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `Map` and `Set`: their methods, `forEach` while the collection changes,
//! `Map.groupBy`, the set methods, conversions, errors and `console.log`.
//! Every program runs three ways, which must agree. Expected results come
//! from Node.js: `tests/data/gen-collections.js` and
//! `tests/data/gen-collection-programs.js` generate the tables.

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
fn collections_match_javascript() {
    check_table(include_str!("data/collections.tsv"), 400);
}

/// Random sequences of `set`, `delete`, `get`, `has`, `clear` and `forEach`
/// loops that change the collection, nested ones included, with enough
/// deletions to compact the entries while loops run.
#[test]
fn random_collection_programs_match_javascript() {
    check_table(include_str!("data/collection-programs.tsv"), 300);
}

/// What needs iterators, or an object inheriting from the prototypes of
/// `Map` and `Set`, is refused rather than approximated.
#[test]
fn what_needs_iterators_is_unsupported() {
    let scripts = [
        "new Map().keys()",
        "new Map([[1, 2]]).values()",
        "new Map().entries()",
        "new Set([1]).values()",
        "new Set().keys()",
        "new Set().entries()",
        "Array.from(Set.prototype)",
        "new Set([1]).union({size: 1, has() { return true; }, keys() { return {}; }})",
        "new Set([1]).isSubsetOf({size: 1, has: Set.prototype.has, keys: Set.prototype.keys})",
        "let s = new Set([1]); s.has = () => true; new Set([1]).intersection(s)",
        "Object.create(Map.prototype)",
        "Object.create(new Set())",
        "Object.setPrototypeOf({}, Map.prototype)",
        "Object.setPrototypeOf(new Map(), null)",
        "let m = new Map(); m.__proto__ = {}; m",
        "function F() {} F.prototype = Set.prototype; new F()",
        "({__proto__: Map.prototype})",
        "console.log('%s', new Map([[1, {a: 1}]]))",
        "console.log('%j', new Set())",
        "console.log('%o', new Map([[1, [1, 2]]]))",
        // Objects that inherit the iterator of an array or a string.
        "new Set(Array.prototype)",
        "new Set(Object.create([1, 2]))",
        "new Map(Object.create([[1, 2]]))",
        "new Set(String.prototype)",
        "Map.groupBy(Object.create(['a']), (x) => x)",
        "new WeakMap()",
        "typeof WeakSet",
        "WeakRef",
    ];
    for source in scripts {
        let result = three_ways(source);
        assert!(
            result.starts_with("error\tUnsupported\t") || result.starts_with("error\tSyntax\t"),
            "{source}: {result}"
        );
    }
}

/// Loops over maps and sets count against the step limit.
#[test]
fn collections_respect_the_step_limit() {
    let limits = Limits {
        max_steps: 20_000,
        ..Limits::default()
    };
    // A `forEach` that never ends: each step deletes and adds an entry.
    let endless = "let m = new Map([[0, 0]]); let i = 0; m.forEach((v, k) => { m.delete(k); m.set(++i, i); }); i";
    assert_eq!(
        three_ways_with(endless, limits),
        "error\tLimit\tthe script ran for too many steps"
    );
    // The same with `clear`, and with a set.
    let cleared = "let s = new Set([0]); let i = 0; s.forEach(() => { s.clear(); s.add(++i); }); i";
    assert_eq!(
        three_ways_with(cleared, limits),
        "error\tLimit\tthe script ran for too many steps"
    );
    // Copying a big set, grouping and set methods are charged by entry: the
    // set-up fits in the limit, the loop does not.
    for (setup, endless) in [
        (
            "let s = new Set(); for (let i = 0; i < 2000; i++) s.add(i); let n = 0;",
            "while (true) { n += new Set(s).size; }",
        ),
        (
            "let a = Array.from({length: 2000}, (_, i) => i); let n = 0;",
            "while (true) { n += Map.groupBy(a, (x) => x % 2).size; }",
        ),
        (
            "let s = new Set(); for (let i = 0; i < 2000; i++) s.add(i); let n = 0;",
            "while (true) { n += s.union(s).size; }",
        ),
    ] {
        assert_eq!(
            three_ways_with(&format!("{setup} 'ready'"), limits),
            "ok\t\"ready\"",
            "{setup}"
        );
        assert_eq!(
            three_ways_with(&format!("{setup} {endless}"), limits),
            "error\tLimit\tthe script ran for too many steps",
            "{endless}"
        );
    }
}

/// Showing a map goes through its tombstones, which `console.log` charges:
/// with a thousand tombstones before the entries, the step limit stops the
/// loop after far fewer lines than the steps of the loop alone allow.
#[test]
fn showing_a_map_is_charged() {
    let limits = Limits {
        max_steps: 20_000,
        ..Limits::default()
    };
    let source = "let m = new Map(); for (let i = 0; i < 600; i++) m.set(i, i); for (let i = 0; i < 300; i++) m.delete(i); while (true) { console.log(m); }";
    let result = three_ways_with(source, limits);
    assert!(
        result.ends_with("error\tLimit\tthe script ran for too many steps"),
        "{}",
        &result[result.len().saturating_sub(200)..]
    );
    let lines = result.matches("log\t").count();
    assert!((100..2_500).contains(&lines), "{lines} lines");
}

/// One map holds at most as many entries as an array has elements. Slow
/// in a debug build: run with `cargo test --release`.
#[test]
#[cfg_attr(debug_assertions, ignore = "slow in a debug build")]
fn collections_have_a_size_limit() {
    let huge = "let m = new Map(); for (let i = 0; i < 5000000; i++) m.set(i, i); m.size";
    assert_eq!(
        three_ways(huge),
        "error\tLimit\ta map or a set grew too large"
    );
}

/// Deleting and adding keeps lookups and iteration right through many
/// compactions, here checked against a plain array model in the script.
#[test]
fn compaction_keeps_order_and_lookups() {
    let source = "
        let m = new Map(); let model = [];
        let seed = 7;
        function next() { seed = (seed * 1103515245 + 12345) % 2147483648; return seed; }
        for (let step = 0; step < 4000; step++) {
          let k = next() % 50;
          if (next() % 3 === 0) {
            let at = model.indexOf(k);
            if (m.delete(k) !== (at >= 0)) throw 'delete ' + step;
            if (at >= 0) model.splice(at, 1);
          } else {
            if (model.indexOf(k) < 0) model.push(k);
            m.set(k, step);
          }
          if (m.size !== model.length) throw 'size ' + step;
        }
        let order = [];
        m.forEach((v, k) => order.push(k));
        order.join() === model.join() ? 'same' : order.join() + ' vs ' + model.join();
    ";
    assert_eq!(three_ways(source), "ok\t\"same\"");
}

/// `for...of`, spread, `Array.from` and destructuring over maps, sets,
/// arrays and strings; `tests/data/gen-iteration.js` generates the table.
#[test]
fn iteration_matches_javascript() {
    check_table(include_str!("data/iteration.tsv"), 50);
}
