// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Objects and arrays. Every program runs three ways (reference
//! interpreter, verified typed interpreter, and with machine code where
//! possible), which must agree on the value or on the error. Expected values
//! come from Node.js; `tests/data/gen-object-operators.js` generates the
//! operator table.

use nav_js::{ErrorKind, Limits, Value, compile, evaluate, evaluate_with_memory};

/// The end of a run: a value, or an error kind with its message.
#[derive(Debug)]
enum Outcome {
    Value(Value),
    Error(ErrorKind, String),
}

fn outcome(result: Result<Value, nav_js::Error>) -> Outcome {
    match result {
        Ok(value) => Outcome::Value(value),
        Err(error) => Outcome::Error(error.kind(), error.message().to_owned()),
    }
}

fn same(a: &Outcome, b: &Outcome) -> bool {
    match (a, b) {
        (Outcome::Value(a), Outcome::Value(b)) => a.same_value(b),
        (Outcome::Error(kind, message), Outcome::Error(other_kind, other_message)) => {
            kind == other_kind && message == other_message
        }
        _ => false,
    }
}

/// Runs `source` three ways and returns the outcome they agree on.
fn three_ways(source: &str) -> Outcome {
    let reference = outcome(evaluate(source, Limits::default()));
    let program = match compile(source) {
        Ok(program) => program,
        Err(error) => {
            let compiled = Outcome::Error(error.kind(), error.message().to_owned());
            assert!(
                same(&compiled, &reference),
                "compile {compiled:?} != reference {reference:?}\n{source}"
            );
            return compiled;
        }
    };
    let native = outcome(program.run(Limits::default()));
    let typed = outcome(program.interpret(Limits::default()));
    assert!(
        same(&native, &reference),
        "native {native:?} != reference {reference:?}\n{source}\n{}",
        program.dump()
    );
    assert!(
        same(&typed, &reference),
        "typed {typed:?} != reference {reference:?}\n{source}\n{}",
        program.dump()
    );
    native
}

fn value(source: &str) -> Value {
    match three_ways(source) {
        Outcome::Value(value) => value,
        Outcome::Error(kind, message) => panic!("{kind:?}: {message}\n{source}"),
    }
}

fn error(source: &str) -> (ErrorKind, String) {
    match three_ways(source) {
        Outcome::Error(kind, message) => (kind, message),
        Outcome::Value(value) => panic!("expected an error, got {value}\n{source}"),
    }
}

/// Decodes an expected value of `tests/data/object_operators.tsv`.
fn expected(text: &str) -> Value {
    match text {
        "undefined" => Value::Undefined,
        "null" => Value::Null,
        "true" => Value::Boolean(true),
        "false" => Value::Boolean(false),
        _ => {
            if let Some(number) = text.strip_prefix("n:") {
                return Value::Number(match number {
                    "-0" => -0.0,
                    "NaN" => f64::NAN,
                    "Infinity" => f64::INFINITY,
                    "-Infinity" => f64::NEG_INFINITY,
                    other => other.parse().expect("a number"),
                });
            }
            if let Some(string) = text.strip_prefix("s:") {
                let inner = &string[1..string.len() - 1];
                return Value::String(inner.replace("\\\"", "\"").into());
            }
            if let Some(rendering) = text.strip_prefix("o:") {
                return Value::Object(rendering.into());
            }
            panic!("unknown expected value {text}")
        }
    }
}

/// Wraps a value so the compiler types it as any value at all.
const ANY: &str = "function any(x) {\n\
    let v = x;\n\
    if (false) { v = 0; v = \"s\"; v = true; v = null; v = undefined; v = {}; }\n\
    return v;\n\
}\n";

#[test]
fn operators_on_objects_match_javascript() {
    let table = include_str!("data/object_operators.tsv");
    let mut rows = 0;
    for line in table.lines() {
        let columns: Vec<&str> = line.split('\t').collect();
        let [left, op, right, result] = columns[..] else {
            panic!("malformed row {line}");
        };
        let expected = expected(result);
        let sources = if right.is_empty() {
            [
                format!("{op} ({left});"),
                format!("function f(a) {{ return {op} a; }}\nf({left});"),
                format!("{ANY}function f(a) {{ return {op} a; }}\nf(any({left}));"),
            ]
        } else {
            [
                format!("({left}) {op} ({right});"),
                format!("function f(a, b) {{ return a {op} b; }}\nf({left}, {right});"),
                format!(
                    "{ANY}function f(a, b) {{ return a {op} b; }}\nf(any({left}), any({right}));"
                ),
            ]
        };
        for source in sources {
            let result = value(&source);
            assert!(
                result.same_value(&expected),
                "{result} != {expected}\n{source}"
            );
        }
        rows += 1;
    }
    assert!(rows > 1000);
}

fn number(value: f64) -> Value {
    Value::Number(value)
}

fn text(value: &str) -> Value {
    Value::String(value.into())
}

#[test]
fn properties_and_keys_match_javascript() {
    let cases: Vec<(&str, Value)> = vec![
        ("let a = [10, 20]; a[\"1\"];", number(20.0)),
        ("let a = [10, 20]; a[\"01\"];", Value::Undefined),
        ("let a = [10, 20]; a[-0];", number(10.0)),
        ("let a = [10, 20]; a[1.5];", Value::Undefined),
        ("let o = {1e3: 0}; o[\"1000\"];", number(0.0)),
        ("let a = [1]; a[\"01\"] = 5; a.length;", number(1.0)),
        (
            "let a = [1]; a[3] = 4; a.length + \"|\" + a;",
            text("4|1,,,4"),
        ),
        (
            "let a = []; a[-1] = 2; a.length + \"|\" + a[-1];",
            text("0|2"),
        ),
        ("let o = {}; o[1] = \"x\"; o[\"1\"];", text("x")),
        (
            "let o = {a: 1, b: 2, a: 3}; o.a + \",\" + o.b;",
            text("3,2"),
        ),
        (
            "let o = {}; o[{}] = 7; o[\"[object Object]\"];",
            number(7.0),
        ),
        ("let a = [1, 2]; a[[1]];", number(2.0)),
        ("\"abc\".length;", number(3.0)),
        ("\"abc\"[1];", text("b")),
        ("\"abc\"[5];", Value::Undefined),
        ("\"\\uD83D\\uDE00\".length;", number(2.0)),
        ("\"abc\"[\"length\"];", number(3.0)),
        ("let s = \"abc\"; s.x = 1; s.x;", Value::Undefined),
        ("(5).x;", Value::Undefined),
        ("true.x;", Value::Undefined),
        ("let a = [1, 2, 3]; a.length;", number(3.0)),
        ("[].length;", number(0.0)),
        ("let o = {length: 7}; o.length;", number(7.0)),
        ("typeof [];", text("object")),
        ("typeof {};", text("object")),
        ("[] === [];", Value::Boolean(false)),
        ("let a = []; let b = a; a === b;", Value::Boolean(true)),
        ("let o = {x: {y: 2}}; o.x.y;", number(2.0)),
        ("let a = [[1, 2], [3]]; a[0][1] + a[1][0];", number(5.0)),
        ("let o = {}; o.x;", Value::Undefined),
        ("let o = {\"a b\": 1}; o[\"a b\"];", number(1.0)),
        ("let o = {if: 1, class: 2}; o.if + o.class;", number(3.0)),
        ("let o = {x: 1}; o.x += 2; o.x;", number(3.0)),
        (
            "let o = {x: 1}; let r = o.x++; r + \",\" + o.x;",
            text("1,2"),
        ),
        ("let a = [5]; ++a[0];", number(6.0)),
        ("let o = {}; o.x++; o.x;", number(f64::NAN)),
        ("let o = {n: \"5\"}; o.n++; o.n;", number(6.0)),
        ("let o = {}; o.y += 1; o.y;", number(f64::NAN)),
        ("let x = 3; let o = {x}; o.x;", number(3.0)),
        // A key converts after the right-hand side of `=`, and twice for
        // `+=`: once to read, once to write.
        (
            "let o = {}; let k = [1]; o[k] = (k[0] = 2); \"\" + o[\"1\"] + \"|\" + o[\"2\"];",
            text("undefined|2"),
        ),
        (
            "let o = {\"1\": 10}; let k = [1]; o[k] += (k[0] = 2); \"\" + o[\"1\"] + \"|\" + o[\"2\"];",
            text("10|12"),
        ),
        (
            "let o = {\"1\": 10}; let k = [1]; o[k]++; k[0] = 3; \"\" + o[\"1\"] + \"|\" + o[\"3\"];",
            text("11|undefined"),
        ),
        (
            "let a = [0, 0, 0]; let i = [0]; a[i] = (i[0] = 2); \"\" + a;",
            text("0,0,2"),
        ),
        ("let a = [1, [2, [3]]]; a + \"\";", text("1,2,3")),
        ("let a = [null, undefined, 1]; a + \"\";", text(",,1")),
        // The objects of a result are rendered, since they do not outlive
        // the run.
        (
            "let o = {a: [1, \"x\"], \"b c\": {}}; o;",
            Value::Object("{a: [1, \"x\"], \"b c\": {}}".into()),
        ),
        (
            "let a = [1]; a[1] = a; a;",
            Value::Object("[1, [Circular]]".into()),
        ),
    ];
    for (source, expected) in cases {
        let result = value(source);
        assert!(
            result.same_value(&expected),
            "{result} != {expected}\n{source}"
        );
    }
}

#[test]
fn errors_match_javascript() {
    let thrown = [
        (
            "let n = null; n.x;",
            "TypeError: Cannot read properties of null (reading 'x')",
        ),
        (
            "let n = null; n[0];",
            "TypeError: Cannot read properties of null (reading '0')",
        ),
        // The right-hand side runs first, so its error wins.
        (
            "let u; u.y = null.z;",
            "TypeError: Cannot read properties of null (reading 'z')",
        ),
        (
            "let n = null; n.x = 1;",
            "TypeError: Cannot set properties of null (setting 'x')",
        ),
        // Compound assignments and updates read the property first.
        (
            "let u; u.y += 1;",
            "TypeError: Cannot read properties of undefined (reading 'y')",
        ),
        (
            "let u; u.y++;",
            "TypeError: Cannot read properties of undefined (reading 'y')",
        ),
        (
            "let o = {}; o.missing.deeper;",
            "TypeError: Cannot read properties of undefined (reading 'deeper')",
        ),
    ];
    for (source, message) in thrown {
        let (kind, actual) = error(source);
        assert_eq!(kind, ErrorKind::Uncaught, "{source}");
        assert_eq!(actual, message, "{source}");
    }
    for source in [
        "let o = {}; o.toLocaleString;",
        "let o = {toString() { return 'a'; }}; [o].join();",
        "let a = []; a.keys;",
        "\"a\".localeCompare;",
        "(1).toPrecision;",
        "let o = {}; o.valueOf = () => 1; o * 2;",
        "let a = [1]; a.length = 0;",
        "\"\\uD83D\\uDE00\"[0];",
    ] {
        let (kind, message) = error(source);
        assert_eq!(kind, ErrorKind::Unsupported, "{source}: {message}");
    }
}

#[test]
fn limits_stop_huge_strings_arrays_and_object_counts() {
    // 40 doublings would need a terabyte; the length cap stops it.
    let (kind, _) = error("let s = \"x\"; for (let i = 0; i < 40; i++) s = s + s; s.length;");
    assert_eq!(kind, ErrorKind::Limit);
    let (kind, _) = error("let a = []; a[5000000] = 1;");
    assert_eq!(kind, ErrorKind::Limit);
    let (kind, _) = error("let a = []; for (let i = 0; i < 2000; i++) a = [a]; a + \"\";");
    assert_eq!(kind, ErrorKind::Limit);
    let limits = Limits {
        max_objects: 1_000,
        ..Limits::default()
    };
    let error = evaluate(
        "let a = []; for (let i = 0; i < 2000; i++) a[i] = {};",
        limits,
    )
    .expect_err("too many objects");
    assert_eq!(error.kind(), ErrorKind::Limit);
    // Dead cycles do not count against the limit: a pass frees them first.
    let cycles = "for (let i = 0; i < 20000; i++) { let a = {}; let b = {a: a}; a.b = b; } 1;";
    let (_, memory) = evaluate_with_memory(cycles, limits).expect("cycles are freed in time");
    assert_eq!(memory.allocated, 40_000);
    assert!(memory.peak <= 1_000);
}

#[test]
fn temporaries_are_freed_at_once() {
    let source = "let s = 0;\n\
                  for (let i = 0; i < 100000; i++) { let o = {v: i, w: [i]}; s += o.v + o.w[0]; }\n\
                  s;";
    let (result, memory) = evaluate_with_memory(source, Limits::default()).expect("runs");
    assert!(result.same_value(&Value::Number(9_999_900_000.0)));
    assert_eq!(memory.allocated, 200_000);
    assert!(memory.peak <= 4, "peak {}", memory.peak);
    assert_eq!(memory.collected, 0);
    assert_eq!(memory.live, 0);
    let program = compile(source).expect("compiles");
    let (_, memory) = program.run_with_memory(Limits::default()).expect("runs");
    assert!(memory.peak <= 4, "peak {}", memory.peak);
    assert_eq!(memory.live, 0);
}

#[test]
fn dropped_cycles_are_reclaimed() {
    let source = "for (let i = 0; i < 20000; i++) { let a = {}; let b = {a: a}; a.b = b; }\n\
                  let self = [];\n\
                  self[0] = self;\n\
                  1;";
    let (_, memory) = evaluate_with_memory(source, Limits::default()).expect("runs");
    assert_eq!(memory.allocated, 40_001);
    assert_eq!(memory.collected, 40_001);
    assert_eq!(memory.live, 0);
    // The cycle pass runs while the loop allocates: garbage never piles up.
    assert!(memory.peak < 20_000, "peak {}", memory.peak);
    let program = compile(source).expect("compiles");
    let (_, memory) = program.run_with_memory(Limits::default()).expect("runs");
    assert_eq!(memory.live, 0);
}

#[test]
fn deep_chains_and_nesting_do_not_recurse() {
    let chain = "let head = null;\n\
                 for (let i = 0; i < 1000000; i++) head = {next: head};\n\
                 1;";
    let (_, memory) = evaluate_with_memory(chain, Limits::default()).expect("runs");
    assert_eq!(memory.allocated, 1_000_000);
    assert_eq!(memory.live, 0);
    let nesting = "let a = [];\n\
                   for (let i = 0; i < 1000000; i++) a = [a];\n\
                   1;";
    let (_, memory) = evaluate_with_memory(nesting, Limits::default()).expect("runs");
    assert_eq!(memory.live, 0);
    let program = compile(chain).expect("compiles");
    let (_, memory) = program.run_with_memory(Limits::default()).expect("runs");
    assert_eq!(memory.live, 0);
}

#[test]
fn results_holding_objects_leave_nothing_alive() {
    let source = "let o = {a: [1, 2], b: {c: 3}}; o.self = o; o;";
    let program = compile(source).expect("compiles");
    let (result, memory) = program.run_with_memory(Limits::default()).expect("runs");
    assert!(matches!(result, Value::Object(_)));
    assert_eq!(memory.live, 0);
}

/// A small deterministic generator (xorshift64*).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

const LEAVES: &[&str] = &[
    "0",
    "1",
    "-0",
    "1.5",
    "NaN",
    "\"\"",
    "\"a\"",
    "\"5\"",
    "true",
    "null",
    "undefined",
    "[]",
    "[5]",
    "[1, 2]",
    "{}",
    "o.a",
    "o.b",
    "o.c",
    "o.b[0]",
    "o.b[1]",
    "o.b[2]",
    "o.b.length",
    "o.missing",
    "o[k]",
    "t",
];

const OPERATORS: &[&str] = &[
    "+", "-", "*", "/", "%", "<", ">", "<=", ">=", "===", "!==", "&&", "||",
];

fn expression(rng: &mut Rng, depth: usize) -> String {
    if depth == 0 || rng.below(3) == 0 {
        let leaf = rng.pick(LEAVES);
        // `{}` at the start of a statement would be a block.
        return if leaf == "{}" {
            "({})".to_owned()
        } else {
            leaf.to_owned()
        };
    }
    match rng.below(6) {
        0 => format!(
            "{}({})",
            rng.pick(&["-", "+", "!", "typeof "]),
            expression(rng, depth - 1)
        ),
        1 => format!(
            "({} ? {} : {})",
            expression(rng, depth - 1),
            expression(rng, depth - 1),
            expression(rng, depth - 1)
        ),
        _ => format!(
            "({} {} {})",
            expression(rng, depth - 1),
            rng.pick(OPERATORS),
            expression(rng, depth - 1)
        ),
    }
}

fn statement(rng: &mut Rng) -> String {
    let value = expression(rng, 2);
    match rng.below(9) {
        0 => format!("o.c = {value};"),
        1 => format!("o.b[{}] = {value};", rng.below(4)),
        2 => format!("o.a += {value};"),
        3 => "o.d = o.b;".to_owned(),
        4 => format!("o.b[{}]++;", rng.below(3)),
        5 => format!("o[k] = {value};"),
        6 => format!("t = {value};"),
        7 => format!("o.d = {{x: {value}, y: o}};"),
        _ => format!(
            "k = {};",
            rng.pick(&["\"a\"", "\"c\"", "\"d\"", "\"1\"", "0"])
        ),
    }
}

#[test]
fn random_object_programs_agree_three_ways() {
    let mut rng = Rng(0x1f2e_3d4c_5b6a_7988);
    let mut values = 0;
    for _ in 0..300 {
        let mut source = format!(
            "let o = {{a: {}, b: [{}, {}], c: {}}};\nlet k = \"a\";\nlet t = {};\n",
            rng.pick(LEAVES[..15].as_ref()),
            rng.pick(LEAVES[..15].as_ref()),
            rng.pick(LEAVES[..15].as_ref()),
            rng.pick(LEAVES[..15].as_ref()),
            rng.pick(LEAVES[..15].as_ref()),
        )
        // A literal `{}` value is wrapped so it is never read as a block.
        .replace("{}", "({})");
        for _ in 0..4 {
            source.push_str(&statement(&mut rng));
            source.push('\n');
        }
        source.push_str(
            "\"\" + o.a + \"|\" + o.b + \"|\" + o.c + \"|\" + typeof o.d + \"|\" + o.b.length + \"|\" + t;\n",
        );
        if matches!(three_ways(&source), Outcome::Value(_)) {
            values += 1;
        }
    }
    // Some programs throw, but most must produce a value.
    assert!(values > 150, "only {values} programs produced a value");
}
