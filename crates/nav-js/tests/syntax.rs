// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The syntax of step 4a: `==`, `**`, bitwise operators, `??`, `?.`, the
//! comma operator, `void`, template literals, `do ... while`, labels,
//! `switch`, `var`, undeclared names, `in` and `delete`, written over lines
//! with and without semicolons. Every program runs three ways, which must
//! agree. Expected results come from Node.js; `tests/data/gen-syntax.js`
//! generates the table.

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
fn syntax_matches_javascript() {
    check_table(include_str!("data/syntax.tsv"), 200);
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

const LEAVES: &[&str] = &[
    "0",
    "1",
    "(-1)",
    "2.5",
    "7",
    "\"\"",
    "\"a\"",
    "\"3\"",
    "null",
    "undefined",
    "true",
    "a",
    "b",
    "n",
    "o.p",
    "o?.q",
    "o.r?.s",
    "arr?.[1]",
    "arr.length",
    "[2]",
    "NaN",
];
const BINARY: &[&str] = &[
    "==", "!=", "===", "!==", "&", "|", "^", "<<", ">>", ">>>", "??", "+", "-", "*", "%", "<",
    ">=", "&&", "||",
];
const SEPARATORS: &[&str] = &[
    ";\n",
    "\n",
    "; ",
    ";\n// comment\n",
    " /* c */;\n",
    "\n\n  ",
];

/// The grammar of `tests/data/gen-syntax-programs.js`, without `**` (whose
/// unary-operand rule the generator would have to avoid).
fn expression(rng: &mut Rng, depth: usize) -> String {
    if depth == 0 || rng.below(3) == 0 {
        return rng.pick(LEAVES).to_owned();
    }
    match rng.below(7) {
        0 => format!(
            "{}({})",
            rng.pick(&["~", "!", "-", "typeof ", "void "]),
            expression(rng, depth - 1)
        ),
        1 => format!("`t${{{}}}|`", expression(rng, depth - 1)),
        2 => format!(
            "({}, {})",
            expression(rng, depth - 1),
            expression(rng, depth - 1)
        ),
        3 => format!(
            "({} ? {} : {})",
            expression(rng, depth - 1),
            expression(rng, depth - 1),
            expression(rng, depth - 1)
        ),
        _ => {
            let left = expression(rng, depth - 1);
            let op = rng.pick(BINARY);
            let right = expression(rng, depth - 1);
            format!("({left} {op} {right})")
        }
    }
}

fn statement(rng: &mut Rng, vars: &mut usize) -> String {
    let e = |rng: &mut Rng| expression(rng, 2);
    match rng.below(11) {
        0 => format!("a = {}", e(rng)),
        1 => {
            let op = rng.pick(&["??=", "||=", "&&="]);
            format!("b {op} {}", e(rng))
        }
        2 => {
            *vars += 1;
            format!("var v{} = {}", *vars, e(rng))
        }
        3 => format!(
            "switch ({}) {{ case {}: log += \"x\"; case {}: log += \"y\"; break; default: log += \"z\" }}",
            e(rng),
            rng.pick(LEAVES),
            rng.pick(LEAVES)
        ),
        4 => format!(
            "lbl: for (let i = 0; i < 3; i++) {{ if ({}) continue lbl; if ({}) break lbl; log += i }}",
            e(rng),
            e(rng)
        ),
        5 => format!("do {{ n++; log += n }} while (n < 3 && {})", e(rng)),
        6 => format!("o.p = {}", e(rng)),
        7 => format!("delete o.{}", rng.pick(&["p", "q", "r"])),
        8 => format!("log += `${{{}}}|`", e(rng)),
        9 => format!("blk: {{ if ({}) break blk; log += \"k\" }}", e(rng)),
        _ => format!("o.q ??= {}", e(rng)),
    }
}

#[test]
fn random_syntax_programs_agree_three_ways() {
    let mut rng = Rng(0x0bad_5eed_1234_5678);
    for _ in 0..300 {
        let mut vars = 0;
        let mut source = String::from(
            "let a = 1, b = null, n = 0, log = \"\"\nlet o = {p: 1, r: {s: 2}}\nlet arr = [3, 4]\n",
        );
        for _ in 0..7 {
            source.push_str(&statement(&mut rng, &mut vars));
            source.push_str(rng.pick(SEPARATORS));
        }
        source.push_str("log + \"#\" + a + \"#\" + b + \"#\" + n + \"#\" + o.p + \"#\" + o.q");
        let result = three_ways(&source);
        assert!(
            result.starts_with("ok\t") || result.starts_with("error\tUncaught\t"),
            "{result}\n{source}"
        );
    }
}

/// Getters, setters, prototype chains, `Object.create`, `__proto__`,
/// `Object.defineProperty` and computed keys (step 4c);
/// `tests/data/gen-prototypes.js` generates the table.
#[test]
fn prototypes_match_javascript() {
    check_table(include_str!("data/prototypes.tsv"), 110);
}

/// `throw`, `try`, the error constructors, `new` and `instanceof`;
/// `tests/data/gen-exceptions.js` generates the table.
/// Descriptors and prototypes the engine keeps implicitly are refused,
/// never answered differently.
#[test]
fn implicit_descriptors_and_prototypes_are_refused() {
    for script in [
        "Object.getOwnPropertyDescriptor(Math, 'PI')",
        "Object.getOwnPropertyDescriptor(parseInt, 'length')",
        "(function () { return Object.getOwnPropertyDescriptor(arguments, Symbol.iterator); })(1)",
        "Object.getOwnPropertyDescriptor([1, , 2], 0)",
        "Object.setPrototypeOf(parseInt, {})",
        "function f() {} Object.setPrototypeOf(f.bind(null), {})",
    ] {
        let result = three_ways(script);
        assert!(
            result.starts_with("error\tUnsupported\t"),
            "{script}: {result}"
        );
    }
}

#[test]
fn exceptions_match_javascript() {
    check_table(include_str!("data/exceptions.tsv"), 230);
}

/// Random programs that throw and catch, and leave `try` blocks by every
/// jump; `tests/data/gen-exception-programs.js` generates the table.
#[test]
fn random_exception_programs_match_javascript() {
    check_table(include_str!("data/exception-programs.tsv"), 250);
}

/// Classes, `extends`, `super`, fields, static members and rest
/// parameters; `tests/data/gen-classes.js` generates the table.
#[test]
fn classes_match_javascript() {
    check_table(include_str!("data/classes.tsv"), 190);
}

/// Random class hierarchies; `tests/data/gen-class-programs.js` generates
/// the table.
#[test]
fn random_class_programs_match_javascript() {
    check_table(include_str!("data/class-programs.tsv"), 200);
}

/// Destructuring, spread, rest, default parameters, `for...of` and
/// `for...in`; `tests/data/gen-destructuring.js` generates the table.
#[test]
fn destructuring_matches_javascript() {
    check_table(include_str!("data/destructuring.tsv"), 250);
}

/// Random destructuring, spread and loops over iterables;
/// `tests/data/gen-destructuring-programs.js` generates the table.
#[test]
fn random_destructuring_programs_match_javascript() {
    check_table(include_str!("data/destructuring-programs.tsv"), 200);
}

/// Objects converted through the script's own `toString` and `valueOf`;
/// `tests/data/gen-user-conversions.js` generates the table.
#[test]
fn user_conversions_match_javascript() {
    check_table(include_str!("data/user-conversions.tsv"), 80);
}
