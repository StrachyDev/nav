// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The standard library: `Math`, strings, arrays, `Object`, numbers, `JSON`
//! and `console`. Every program runs three ways (reference interpreter,
//! verified typed interpreter, and with machine code where possible), which
//! must agree on the result and on what they print. Expected results come
//! from Node.js; `tests/data/gen-library.js` generates the table.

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

/// Runs every program of a table and lists those that differ.
fn check_table(table: &str, minimum: usize) {
    let mut failures = Vec::new();
    let mut count = 0;
    for line in table.lines().filter(|line| !line.is_empty()) {
        let (source, expected) = line.split_once('\t').expect("two columns");
        let source = json_string(source);
        let expected = json_string(expected);
        let actual = three_ways(&source);
        if actual != expected {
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
fn library_matches_javascript() {
    check_table(include_str!("data/library.tsv"), 250);
}

/// Sorting follows V8's algorithm, so that inconsistent comparisons and the
/// number of comparisons match too.
#[test]
fn sorting_matches_javascript_step_for_step() {
    check_table(include_str!("data/sort.tsv"), 45);
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, bound: usize) -> usize {
        usize::try_from(self.next() % bound as u64).unwrap_or(0)
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

const DATA: &[&str] = &[
    "[3, 1, 4, 1, 5, 9, 2, 6]",
    "[10, -2, 7.5, 0, 33]",
    "[\"b\", \"a\", \"c\", \"ab\"]",
    "[1, \"2\", null, true, [3]]",
    "[]",
];
const LEAF: &[&str] = &[
    "0",
    "1",
    "2",
    "-1",
    "0.5",
    "\"x\"",
    "\"\"",
    "null",
    "true",
    "acc",
    "data.length",
];
const MAP: &[&str] = &[
    "x * 2",
    "x + i",
    "String(x) + i",
    "x % 3",
    "typeof x",
    "x > 2",
    "[x]",
];
const PRED: &[&str] = &["x", "!x", "i % 2 === 0", "typeof x === 'number'", "x > 1"];
const WORD: &[&str] = &[
    "toUpperCase()",
    "slice(1)",
    "charAt(0)",
    "padEnd(6, '.')",
    "repeat(2)",
    "length",
    "at(-1)",
];

/// The grammar of `tests/data/gen-library-programs.js`, reduced.
fn statement(rng: &mut Rng) -> String {
    let leaf = |rng: &mut Rng| rng.pick(LEAF).to_owned();
    match rng.below(12) {
        0 => format!(
            "acc = data.map((x, i) => {}).filter((x, i) => {}).length;",
            rng.pick(MAP),
            rng.pick(PRED)
        ),
        1 => format!(
            "acc = data.reduce((a, x, i) => a + ({}), {});",
            rng.pick(MAP),
            leaf(rng)
        ),
        2 => format!("acc = words.map((w) => w.{}).join('-');", rng.pick(WORD)),
        3 => rng
            .pick(&[
                "data.sort();",
                "data.sort((a, b) => a - b);",
                "data.reverse();",
            ])
            .to_owned(),
        4 => format!("data.push({}); acc = data.length;", leaf(rng)),
        5 => "acc = data.pop();".to_owned(),
        6 => format!(
            "acc = data.splice({}, {}, {}).length;",
            rng.below(3),
            rng.below(3),
            leaf(rng)
        ),
        7 => format!(
            "acc = JSON.stringify({{k: data.slice(0, {}), acc: acc}});",
            rng.below(4)
        ),
        8 => "console.log(acc, data.slice(0, 3));".to_owned(),
        9 => format!(
            "acc = data.indexOf({}) + data.includes({});",
            leaf(rng),
            leaf(rng)
        ),
        10 => "acc = typeof acc === \"number\" ? acc.toFixed(2) : acc;".to_owned(),
        _ => format!(
            "acc = data.some((x, i) => {}) + data.every((x, i) => {});",
            rng.pick(PRED),
            rng.pick(PRED)
        ),
    }
}

#[test]
fn random_library_programs_agree_three_ways() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    for _ in 0..300 {
        let mut source = format!(
            "const data = {};\nconst words = \"the quick brown fox\".split(\" \");\nlet acc = 0;\n",
            rng.pick(DATA)
        );
        for _ in 0..6 {
            source.push_str(&statement(&mut rng));
            source.push('\n');
        }
        source.push_str("JSON.stringify([acc, data, words]);");
        let result = three_ways(&source);
        let last = result.lines().last().unwrap_or_default();
        assert!(
            last.starts_with("ok\t") || last.starts_with("error\tUncaught\t"),
            "{result}\n{source}"
        );
    }
}

fn three_ways_with(source: &str, limits: Limits) -> String {
    let (reference, output) = evaluate_with_output(source, limits);
    let reference = describe(&reference, &output);
    let program = compile(source).expect("compiles");
    let (native, output) = program.run_with_output(limits);
    assert_eq!(describe(&native, &output), reference, "native\n{source}");
    assert_eq!(
        describe(&program.interpret(limits), &output),
        reference,
        "typed\n{source}"
    );
    reference
}

/// `JSON.stringify` recurses, and `toJSON` re-enters it: the recursion
/// shares the interpreter's depth budget, so it stops with a limit instead
/// of exhausting the stack, even in a debug build.
#[test]
fn recursion_inside_built_ins_is_bounded() {
    let limits = Limits {
        max_call_depth: 1_000,
        ..Limits::default()
    };
    let source = "let chain = {};\n\
                  for (let i = 0; i < 999; i++) chain = {a: chain};\n\
                  const r = (n) => ({toJSON() { return n === 0 ? 0 : JSON.parse(JSON.stringify({x: chain, y: r(n - 1)})).y; }});\n\
                  JSON.stringify(r(400));";
    let result = three_ways_with(source, limits);
    assert!(result.starts_with("error\tLimit\t"), "{result}");
    let reviver = "let text = '[]';\n\
                   for (let i = 0; i < 900; i++) text = '[' + text + ']';\n\
                   const again = (k, v) => k === '0' && Array.isArray(v) && v.length === 1 ? JSON.parse(text, again).length : v;\n\
                   JSON.parse(text, again);";
    let result = three_ways_with(reviver, limits);
    assert!(result.starts_with("error\tLimit\t"), "{result}");
}

/// Built-ins count their work against the step limit, and searching is
/// linear, so one call cannot run for hours.
#[test]
fn work_inside_built_ins_counts_against_the_step_limit() {
    let limits = Limits {
        max_steps: 1_000,
        ..Limits::default()
    };
    let result = three_ways_with("\"ab\".repeat(1048576).length;", limits);
    assert_eq!(result, "error\tLimit\tthe script ran for too many steps");
    let result = three_ways_with(
        "const a = []; for (let i = 0; i < 200; i++) a.push(i % 7); a.sort().length;",
        limits,
    );
    assert_eq!(result, "ok\t200");
    // Quadratic for a naive search: 2^23 positions times 2^22 units.
    let search = "\"a\".repeat(8388608).indexOf(\"a\".repeat(4194304) + \"b\");";
    assert_eq!(three_ways_with(search, Limits::default()), "ok\t-1");
    let split = "\"a\".repeat(8388608).split(\"\").length;";
    assert_eq!(
        three_ways_with(split, Limits::default()),
        "error\tLimit\tan array grew too long"
    );
}

/// The holes of an array are not keys, and their places are not tracked.
#[test]
fn keys_of_arrays_with_holes_are_unsupported() {
    for source in [
        "Object.keys(Array(3)).length;",
        "Array(3).hasOwnProperty(0);",
        "Object.assign({}, Array(2));",
        "let a = []; a[2] = 1; Object.entries(a);",
        "let a = []; a[2] = 1; a.forEach((x) => x);",
        "console.log(Array(2));",
    ] {
        let result = three_ways(source);
        assert!(
            result.starts_with("error\tUnsupported\t"),
            "{source}: {result}"
        );
    }
    assert_eq!(
        three_ways("JSON.stringify(Array(2));"),
        "ok\t\"[null,null]\""
    );
    assert_eq!(three_ways("Array.from(Array(2)).length;"), "ok\t2");
}
