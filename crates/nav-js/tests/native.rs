// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Machine code: every program runs three ways (reference interpreter,
//! verified typed interpreter, and with machine code), and the results must
//! be the same. Expected values come from Node.js.

use nav_js::{ErrorKind, Limits, Options, Value, compile, compile_with, evaluate};

/// Runs `source` the three ways and returns the result with machine code,
/// with the number of specialisations that got some.
fn three_ways(source: &str) -> (Value, usize) {
    let program = compile(source).unwrap_or_else(|error| panic!("{error}\n{source}"));
    let native = program
        .run(Limits::default())
        .unwrap_or_else(|error| panic!("native: {error}\n{source}\n{}", program.dump()));
    let typed = program
        .interpret(Limits::default())
        .unwrap_or_else(|error| panic!("typed: {error}\n{source}"));
    let reference = evaluate(source, Limits::default()).unwrap_or_else(|error| panic!("{error}"));
    assert!(
        native.same_value(&reference),
        "native {native} != reference {reference}\n{source}\n{}",
        program.dump()
    );
    assert!(
        typed.same_value(&reference),
        "typed {typed} != reference {reference}\n{source}"
    );
    (native, program.stats().native_specializations)
}

#[test]
fn numeric_programs_run_natively_and_match_javascript() {
    let cases: [(&str, Value, usize); 12] = [
        (
            "function fib(n) { if (n < 2) return n; return fib(n - 1) + fib(n - 2); } fib(20);",
            Value::Number(6765.0),
            2,
        ),
        (
            "let total = 0; for (let i = 0; i < 10; i++) { if (i % 2 === 0) continue; if (i > 7) break; total += i; } total;",
            Value::Number(16.0),
            1,
        ),
        (
            "function collatz(n, steps) { if (n === 1) return steps; if (n % 2 === 0) return collatz(n / 2, steps + 1); return collatz(3 * n + 1, steps + 1); } collatz(27, 0);",
            Value::Number(111.0),
            2,
        ),
        (
            "let i = 5; let a = i++; let b = ++i; let c = i-- + --i; a * 1000000 + b * 10000 + c * 100 + i;",
            Value::Number(5071205.0),
            1,
        ),
        ("let x = 1; x += (x = 5); x;", Value::Number(6.0), 1),
        ("-5 % 3;", Value::Number(-2.0), 1),
        ("5.5 % -2;", Value::Number(1.5), 1),
        ("let n = 0 / 0; n !== n;", Value::Boolean(true), 1),
        ("let z = -0; 1 / z;", Value::Number(f64::NEG_INFINITY), 1),
        (
            "function f(a, b) { return b === undefined; } f(1);",
            Value::Boolean(true),
            2,
        ),
        // `true && 4` is `boolean|number`, so the script stays interpreted.
        (
            "function f(x) { return x || 7; } f(0) + f(3) + (null || 2) + (true && 4);",
            Value::Number(16.0),
            1,
        ),
        (
            "function f(flag) { let n = flag ? 10 : 20; while (n > 3) { n = n - 4; } return !flag && n < 2; } f(false);",
            Value::Boolean(true),
            2,
        ),
    ];
    for (source, expected, native) in cases {
        let (value, compiled) = three_ways(source);
        assert!(
            value.same_value(&expected),
            "{value} != {expected}\n{source}"
        );
        assert_eq!(compiled, native, "native specialisations\n{source}");
    }
}

#[test]
fn strings_and_unions_stay_interpreted() {
    let (value, native) =
        three_ways("function add(a, b) { return a + b; } add(1, 2) + add(\"a\", \"b\");");
    assert!(value.same_value(&Value::String("3ab".into())));
    // `add<number, number>` has machine code; the script and the string
    // specialisation do not.
    assert_eq!(native, 1);
    let (_, native) = three_ways("let s = 0; for (let i = 0; i < 3; i++) { s = s + \"a\"; } s;");
    assert_eq!(native, 0);
}

#[test]
fn native_code_can_be_turned_off() {
    let source =
        "function fib(n) { if (n < 2) return n; return fib(n - 1) + fib(n - 2); } fib(15);";
    let program = compile_with(
        source,
        Options {
            native: false,
            ..Options::default()
        },
    )
    .expect("compiles");
    assert_eq!(program.stats().native_specializations, 0);
    let value = program.run(Limits::default()).expect("runs");
    assert!(value.same_value(&Value::Number(610.0)));
}

#[test]
fn limits_stop_native_code() {
    let limits = Limits {
        max_steps: 10_000,
        max_call_depth: 100,
        ..Limits::default()
    };
    for source in [
        // The script itself is native.
        "let i = 0; while (true) { i = i + 1; } i;",
        // A native function that loops forever, called from the script.
        "function spin() { let i = 0; while (true) { i = i + 1; } return i; } spin();",
        // Native recursion without end: the depth limit stops it.
        "function down(n) { if (n < 0) return 0; return down(n + 1); } down(0);",
    ] {
        let program = compile(source).expect("compiles");
        assert!(program.stats().native_specializations > 0, "{source}");
        let error = program.run(limits).expect_err(source);
        assert_eq!(error.kind(), ErrorKind::Limit, "{source}: {error}");
    }
    // An interpreted script (it concatenates a string) calling a native
    // function that never ends: the limit crosses back into the interpreter.
    let source =
        "function spin() { let i = 0; while (true) { i = i + 1; } return i; } \"x\" + spin();";
    let program = compile(source).expect("compiles");
    assert_eq!(program.stats().native_specializations, 1);
    let error = program.run(limits).expect_err(source);
    assert_eq!(error.kind(), ErrorKind::Limit, "{error}");
    // A huge depth limit is capped, so deep recursion cannot overflow the
    // stack.
    let error = compile("function down(n) { if (n < 0) return 0; return down(n + 1); } down(0);")
        .expect("compiles")
        .run(Limits {
            max_steps: u64::MAX,
            max_call_depth: u32::MAX,
            ..Limits::default()
        })
        .expect_err("capped");
    assert_eq!(error.kind(), ErrorKind::Limit);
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

const NUMBERS: &[&str] = &[
    "0",
    "-0",
    "1",
    "1.5",
    "-1",
    "7",
    "354",
    "NaN",
    "Infinity",
    "-Infinity",
    "0.1",
    "1e21",
];

const OPERATORS: &[&str] = &[
    "+", "-", "*", "/", "%", "<", ">", "<=", ">=", "===", "!==", "&&", "||",
];

/// A numeric expression over `a`, `b` and number literals.
fn numeric(rng: &mut Rng, depth: usize) -> String {
    if depth == 0 || rng.below(4) == 0 {
        return match rng.below(4) {
            0 => "a".to_owned(),
            1 => "b".to_owned(),
            _ => rng.pick(NUMBERS).to_owned(),
        };
    }
    match rng.below(8) {
        0 => format!("-({})", numeric(rng, depth - 1)),
        1 => format!(
            "(({}) ? {} : {})",
            numeric(rng, depth - 1),
            numeric(rng, depth - 1),
            numeric(rng, depth - 1)
        ),
        2 => format!("(+({}))", numeric(rng, depth - 1)),
        // `!` gives a boolean; `+` turns it back into a number.
        3 => format!("(+!({}))", numeric(rng, depth - 1)),
        _ => {
            let op = rng.pick(OPERATORS);
            let left = numeric(rng, depth - 1);
            let right = numeric(rng, depth - 1);
            // Comparisons give booleans; `+` turns them back into numbers.
            if matches!(op, "<" | ">" | "<=" | ">=" | "===" | "!==") {
                format!("(+({left} {op} {right}))")
            } else {
                format!("({left} {op} {right})")
            }
        }
    }
}

#[test]
fn random_numeric_programs_agree_three_ways() {
    let mut rng = Rng(0x7a3d_1c4b_9e5f_2086);
    let mut native_programs = 0;
    let total = 300;
    for _ in 0..total {
        let body = numeric(&mut rng, 4);
        let a = rng.pick(NUMBERS);
        let b = rng.pick(NUMBERS);
        let step = numeric(&mut rng, 2).replace('b', "i");
        let source = format!(
            "function f(a, b) {{ return {body}; }}\n\
             let a = {a};\n\
             for (let i = 0; i < 5; i++) {{ a = {step}; }}\n\
             f(a, {b}) + f({b}, {a});"
        );
        let (_, native) = three_ways(&source);
        if native > 0 {
            native_programs += 1;
        }
    }
    assert!(
        native_programs * 10 > total * 9,
        "only {native_programs} of {total} programs got machine code"
    );
}
