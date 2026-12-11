// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Random expressions, run by the compiled program and by the reference
//! interpreter. The compiled program verifies every type it relies on, so a
//! wrong inference fails here as an internal error, and a wrong typed
//! operation as a different result.

use nav_js::{Limits, Program, compile, evaluate};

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

const LITERALS: &[&str] = &[
    "0",
    "-0",
    "1",
    "1.5",
    "354",
    "NaN",
    "Infinity",
    "1e21",
    "\"\"",
    "\"0\"",
    "\"a\"",
    "\"12\"",
    "\" 7 \"",
    "\"0x10\"",
    "\"1e3\"",
    "true",
    "false",
    "null",
    "undefined",
];

const BINARY: &[&str] = &[
    "+", "-", "*", "/", "%", "<", ">", "<=", ">=", "===", "!==", "&&", "||",
];

const UNARY: &[&str] = &["-", "+", "!", "typeof "];

fn expression(rng: &mut Rng, depth: usize) -> String {
    if depth == 0 || rng.below(4) == 0 {
        return match rng.below(4) {
            0 => "a".to_owned(),
            1 => "b".to_owned(),
            _ => rng.pick(LITERALS).to_owned(),
        };
    }
    match rng.below(6) {
        0 => format!("{}({})", rng.pick(UNARY), expression(rng, depth - 1)),
        1 => format!(
            "({} ? {} : {})",
            expression(rng, depth - 1),
            expression(rng, depth - 1),
            expression(rng, depth - 1)
        ),
        _ => format!(
            "({} {} {})",
            expression(rng, depth - 1),
            rng.pick(BINARY),
            expression(rng, depth - 1)
        ),
    }
}

const ANY: &str = "function any(x) {\n\
    let v = x;\n\
    if (false) { v = 0; v = \"s\"; v = true; v = null; v = undefined; }\n\
    return v;\n\
}\n";

/// Runs `program` with machine code and with the verified typed
/// interpreter, and checks both agree with the reference interpreter.
fn agree(program: &Program, source: &str) {
    let compiled = program
        .run(Limits::default())
        .unwrap_or_else(|error| panic!("{error}\n{source}\n{}", program.dump()));
    let typed = program
        .interpret(Limits::default())
        .unwrap_or_else(|error| panic!("typed: {error}\n{source}\n{}", program.dump()));
    let reference = evaluate(source, Limits::default()).unwrap_or_else(|error| panic!("{error}"));
    assert!(
        compiled.same_value(&reference),
        "compiled {compiled} != reference {reference}\n{source}\n{}",
        program.dump()
    );
    assert!(
        typed.same_value(&reference),
        "typed {typed} != reference {reference}\n{source}\n{}",
        program.dump()
    );
}

#[test]
fn compiled_programs_agree_with_the_reference_interpreter() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..300 {
        let body = expression(&mut rng, 4);
        let a = rng.pick(LITERALS);
        let b = rng.pick(LITERALS);
        let function = format!("function f(a, b) {{ return {body}; }}\n");
        for source in [
            format!("{function}f({a}, {b});"),
            format!("{ANY}{function}f(any({a}), any({b}));"),
            format!("{function}let x = f({a}, {b}); let y = f({b}, {a}); f(x, y);"),
            // String specialisations exist, so the reuse pass has candidates.
            format!("{function}f(\"s\", \"t\"); f({a}, \"t\"); f(\"s\", {b}); f({a}, {b});"),
        ] {
            let program = compile(&source).unwrap_or_else(|error| panic!("{error}\n{source}"));
            agree(&program, &source);
        }
    }
}

/// Bodies where `b` is mostly concatenated to strings, so the dream.md
/// rewrite applies, and sometimes also observed in a way that must stop it.
#[test]
fn reused_string_specializations_agree_with_the_reference_interpreter() {
    let mut rng = Rng(0x5851_f42d_4c95_7f2d);
    let mut reused = 0;
    let mut kept = 0;
    for _ in 0..200 {
        let rest = expression(&mut rng, 2).replace('b', "a");
        let uses: Vec<&str> = (0..=rng.below(2))
            .map(|_| rng.pick(&["(\"\" + b)", "(b + \"!\")", "(\"<\" + b + \">\")"]))
            .collect();
        let spoiler = rng.pick(&[
            "",
            "",
            " + typeof b",
            " + (b === 1)",
            " + (b ? \"t\" : \"f\")",
        ]);
        let a = rng.pick(LITERALS);
        let b = rng.pick(LITERALS);
        let source = format!(
            "function f(a, b) {{ return {rest} + {}{spoiler}; }}\n\
             f(\"s\", \"t\"); f({a}, \"t\"); f(\"s\", {b}); f({a}, {b});",
            uses.join(" + ")
        );
        let program = compile(&source).unwrap_or_else(|error| panic!("{error}\n{source}"));
        if spoiler.is_empty() {
            reused += program.stats().reused;
        } else {
            kept += usize::from(program.stats().reused == 0);
        }
        agree(&program, &source);
    }
    assert!(reused > 30, "the reuse pass ran only {reused} times");
    assert!(
        kept > 30,
        "only {kept} spoiled programs kept their specialisations"
    );
}

#[test]
fn loops_with_changing_types_agree_with_the_reference_interpreter() {
    let mut rng = Rng(0x0123_4567_89ab_cdef);
    for _ in 0..100 {
        let start = rng.pick(LITERALS);
        let step = expression(&mut rng, 2).replace('b', "i");
        let source = format!(
            "let a = {start};\n\
             for (let i = 0; i < 4; i++) {{ a = {step}; }}\n\
             a;"
        );
        let program = compile(&source).unwrap_or_else(|error| panic!("{error}\n{source}"));
        agree(&program, &source);
    }
}
