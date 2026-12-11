// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Conversions and operators, checked against values produced by Node.js
//! (V8). Each operator runs three ways: on literals, through a function
//! specialised for the literal types, and through values whose type is a
//! union, so the typed and the dynamic paths are both covered, in both
//! interpreters.

use nav_js::{Limits, Value, compile, evaluate, number_to_string, string_to_number};

fn same(a: f64, b: f64) -> bool {
    (a.is_nan() && b.is_nan()) || a.to_bits() == b.to_bits()
}

#[test]
fn numbers_format_like_javascript() {
    let cases = [
        (1e21, "1e+21"),
        (1e-7, "1e-7"),
        (-0.0, "0"),
        (0.1 + 0.2, "0.30000000000000004"),
        (0.000001, "0.000001"),
        (123e-20, "1.23e-18"),
        (100.0, "100"),
        (354.0, "354"),
        (-1.5, "-1.5"),
        (5e-324, "5e-324"),
        (f64::MAX, "1.7976931348623157e+308"),
        (1e20, "100000000000000000000"),
        (1.5e300, "1.5e+300"),
        (0.5, "0.5"),
        (123456789012345680000.0, "123456789012345680000"),
        (f64::NAN, "NaN"),
        (f64::INFINITY, "Infinity"),
        (f64::NEG_INFINITY, "-Infinity"),
        (1.0 / 3.0, "0.3333333333333333"),
        (9007199254740992.0, "9007199254740992"),
        (4.35, "4.35"),
        (1.2e-6, "0.0000012"),
        (25.0, "25"),
        (1e100, "1e+100"),
        (0.1, "0.1"),
        (-1e-7, "-1e-7"),
    ];
    for (value, expected) in cases {
        assert_eq!(number_to_string(value), expected, "{value:?}");
    }
}

#[test]
fn strings_convert_to_numbers_like_javascript() {
    let nan = f64::NAN;
    let infinity = f64::INFINITY;
    let cases = [
        ("", 0.0),
        ("  ", 0.0),
        ("0x10", 16.0),
        (" 12 ", 12.0),
        ("inf", nan),
        ("nan", nan),
        ("Infinity", infinity),
        ("-Infinity", -infinity),
        ("+12", 12.0),
        ("1e3", 1000.0),
        (".5", 0.5),
        ("5.", 5.0),
        ("0b101", 5.0),
        ("0o17", 15.0),
        ("-0x10", nan),
        ("1_000", nan),
        ("12px", nan),
        ("\t\n 42 \u{a0}", 42.0),
        ("0.0000001", 1e-7),
        ("1e", nan),
        ("e5", nan),
        ("+", nan),
        ("-", nan),
        ("Infinity1", nan),
        ("infinity", nan),
        ("0X1F", 31.0),
        ("\u{661}\u{662}", nan),
        ("\u{feff}7", 7.0),
        ("+.5e-1", 0.05),
        ("1e400", infinity),
        ("-0", -0.0),
        ("0x", nan),
        ("00012", 12.0),
        ("1.2.3", nan),
        ("\u{2028} 3 \u{2029}", 3.0),
        ("+Infinity", infinity),
        ("INFINITY", nan),
        ("0xG", nan),
        (" -12.5e+2 ", -1250.0),
        ("\u{85}1", nan),
        ("0x1fffffffffffff", 9007199254740991.0),
        ("0x20000000000001", 9007199254740992.0),
        (
            "0xffffffffffffffffffffffffffffffffffffffff",
            1.461501637330903e48,
        ),
        (
            "0b111111111111111111111111111111111111111111111111111111111111",
            1152921504606847000.0,
        ),
        ("0o777", 511.0),
    ];
    for (text, expected) in cases {
        let value = string_to_number(text);
        assert!(same(value, expected), "{text:?}: {value} != {expected}");
    }
}

fn num(value: f64) -> Value {
    Value::Number(value)
}

fn text(value: &str) -> Value {
    Value::String(value.into())
}

fn boolean(value: bool) -> Value {
    Value::Boolean(value)
}

/// Returns a value of the same JavaScript value but typed as any primitive.
const ANY: &str = "function any(x) {\n\
    let v = x;\n\
    if (false) { v = 0; v = \"s\"; v = true; v = null; v = undefined; }\n\
    return v;\n\
}\n";

fn check(variants: [String; 3], expected: &Value, label: &str) {
    for source in variants {
        let program = compile(&source).unwrap_or_else(|error| panic!("{label}: {error}\n{source}"));
        let compiled = program
            .run(Limits::default())
            .unwrap_or_else(|error| panic!("{label}: {error}\n{source}"));
        assert!(
            compiled.same_value(expected),
            "{label}: compiled {compiled} != {expected}\n{source}"
        );
        let typed = program
            .interpret(Limits::default())
            .unwrap_or_else(|error| panic!("{label}: typed: {error}\n{source}"));
        assert!(
            typed.same_value(expected),
            "{label}: typed {typed} != {expected}\n{source}"
        );
        let reference = evaluate(&source, Limits::default())
            .unwrap_or_else(|error| panic!("{label}: {error}\n{source}"));
        assert!(
            reference.same_value(expected),
            "{label}: reference {reference} != {expected}\n{source}"
        );
    }
}

#[test]
fn binary_operators_match_javascript() {
    let cases = [
        ("null", "+", "1", num(1.0)),
        ("undefined", "+", "1", num(f64::NAN)),
        ("\"a\"", "+", "null", text("anull")),
        ("\"a\"", "+", "undefined", text("aundefined")),
        ("-5", "%", "3", num(-2.0)),
        ("5", "%", "-3", num(2.0)),
        ("5.5", "%", "2", num(1.5)),
        ("NaN", "!==", "NaN", boolean(true)),
        ("0", "===", "-0", boolean(true)),
        ("true", "+", "true", num(2.0)),
        ("\"3\"", "*", "\"4\"", num(12.0)),
        ("\"3\"", "-", "1", num(2.0)),
        ("\"a\"", "-", "1", num(f64::NAN)),
        ("1", "/", "0", num(f64::INFINITY)),
        ("-1", "/", "0", num(f64::NEG_INFINITY)),
        ("0", "/", "0", num(f64::NAN)),
        ("\"\"", "||", "\"x\"", text("x")),
        ("0", "&&", "1", num(0.0)),
        ("\"5\"", "+", "3", text("53")),
        ("null", ">=", "0", boolean(true)),
        ("null", "<", "1", boolean(true)),
        ("undefined", "<", "1", boolean(false)),
        ("\"\"", "<", "1", boolean(true)),
        ("true", ">", "false", boolean(true)),
        ("\"\\uD83D\\uDE00\"", "<", "\"\\uFFFF\"", boolean(true)),
        ("\"a\"", "<", "\"b\"", boolean(true)),
        ("\"B\"", "<", "\"a\"", boolean(true)),
        ("\"10\"", "<", "\"9\"", boolean(true)),
        ("\"10\"", "<", "9", boolean(false)),
        ("\"abc\"", "<", "\"abcd\"", boolean(true)),
        ("null", "===", "null", boolean(true)),
        ("undefined", "===", "null", boolean(false)),
        ("\"1\"", "===", "1", boolean(false)),
        ("1", "-", "-1", num(2.0)),
        ("\"x\"", "+", "1.5", text("x1.5")),
        ("\"\"", "+", "-0", text("0")),
        ("\"\"", "+", "1e21", text("1e+21")),
        ("\"\"", "+", "true", text("true")),
        ("null", "+", "null", num(0.0)),
        ("true", "+", "\"1\"", text("true1")),
        ("false", "-", "true", num(-1.0)),
        ("\"7\"", "/", "\"2\"", num(3.5)),
        ("\"\"", "*", "5", num(0.0)),
        ("1", "<", "NaN", boolean(false)),
        ("NaN", ">=", "NaN", boolean(false)),
        ("\"b\"", ">", "\"a\"", boolean(true)),
        ("\"x\"", "&&", "\"y\"", text("y")),
        ("null", "||", "0", num(0.0)),
        ("undefined", "||", "null", Value::Null),
        ("1", "!==", "\"1\"", boolean(true)),
    ];
    for (left, op, right, expected) in cases {
        let label = format!("{left} {op} {right}");
        check(
            [
                format!("{left} {op} {right};"),
                format!("function f(a, b) {{ return a {op} b; }}\nf({left}, {right});"),
                format!(
                    "{ANY}function f(a, b) {{ return a {op} b; }}\nf(any({left}), any({right}));"
                ),
            ],
            &expected,
            &label,
        );
    }
}

#[test]
fn unary_operators_match_javascript() {
    let cases = [
        ("typeof", "null", text("object")),
        ("typeof", "undefined", text("undefined")),
        ("typeof", "1", text("number")),
        ("typeof", "\"s\"", text("string")),
        ("typeof", "true", text("boolean")),
        ("typeof", "-0", text("number")),
        ("!", "\"\"", boolean(true)),
        ("!", "\"0\"", boolean(false)),
        ("!", "0", boolean(true)),
        ("!", "NaN", boolean(true)),
        ("!", "undefined", boolean(true)),
        ("!", "null", boolean(true)),
        ("-", "\"5\"", num(-5.0)),
        ("+", "\"  7 \"", num(7.0)),
        ("+", "true", num(1.0)),
        ("-", "null", num(-0.0)),
        ("-", "undefined", num(f64::NAN)),
    ];
    for (op, operand, expected) in cases {
        let label = format!("{op} {operand}");
        check(
            [
                format!("{op} ({operand});"),
                format!("function f(a) {{ return {op} a; }}\nf({operand});"),
                format!("{ANY}function f(a) {{ return {op} a; }}\nf(any({operand}));"),
            ],
            &expected,
            &label,
        );
    }
}
