// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Specialisation, the dream.md rewrite, rejected input and limits.
//! Expected results come from Node.js.

use nav_js::{ErrorKind, Limits, Options, Value, compile, compile_with, evaluate};

/// Runs `source` with machine code, with the verified typed interpreter and
/// with the reference interpreter, and checks the three results agree.
fn run(source: &str) -> Value {
    let program = compile(source).unwrap_or_else(|error| panic!("{error}\n{source}"));
    let compiled = program
        .run(Limits::default())
        .unwrap_or_else(|error| panic!("{error}\n{source}"));
    let typed = program
        .interpret(Limits::default())
        .unwrap_or_else(|error| panic!("typed: {error}\n{source}"));
    let reference = evaluate(source, Limits::default()).unwrap_or_else(|error| panic!("{error}"));
    assert!(
        compiled.same_value(&reference),
        "compiled {compiled} != reference {reference}\n{source}"
    );
    assert!(
        typed.same_value(&reference),
        "typed {typed} != reference {reference}\n{source}"
    );
    compiled
}

fn assert_string(value: &Value, expected: &str) {
    assert!(
        matches!(value, Value::String(text) if &**text == expected),
        "{value} != {expected:?}"
    );
}

fn assert_number(value: &Value, expected: f64) {
    assert!(
        value.same_value(&Value::Number(expected)),
        "{value} != {expected}"
    );
}

const DREAM: &str = "function add(a, b) {
    return a + b;
}
let x = add(1, 2);
let s = add(\"a\", \"b\");
let m = add(\"Hello! Here is a number: \", 354);
x + \"|\" + s + \"|\" + m;
";

#[test]
fn dream_add_reuses_the_string_specialization() {
    let program = compile(DREAM).expect("compiles");
    assert_eq!(
        program.dump(),
        "<script>
  let x: number, s: string, m: string
  x = add<number, number>(1, 2)
  s = add<string, string>(\"a\", \"b\")
  m = add<string, string>(\"Hello! Here is a number: \", \"354\")
  str.concat(str.concat(str.concat(str.concat(to_string<number>(x), \"|\"), s), \"|\"), m)

add<number, number>(a, b) -> number
  return num.add(a, b)

add<string, string>(a, b) -> string
  return str.concat(a, b)
"
    );
    let stats = program.stats();
    assert_eq!(stats.functions, 1);
    assert_eq!(stats.specializations, 2);
    assert_eq!(stats.reused, 1);
    assert_eq!(stats.dynamic_operations, 0);
    assert_string(&run(DREAM), "3|ab|Hello! Here is a number: 354");
}

#[test]
fn dream_add_without_reuse_keeps_three_specializations() {
    let program = compile_with(
        DREAM,
        Options {
            reuse_string_specializations: false,
            ..Options::default()
        },
    )
    .expect("compiles");
    assert_eq!(program.stats().specializations, 3);
    assert!(program.dump().contains(
        "add<string, number>(a, b) -> string\n  return str.concat(a, to_string<number>(b))"
    ));
    let value = program.run(Limits::default()).expect("runs");
    assert_string(&value, "3|ab|Hello! Here is a number: 354");
}

#[test]
fn reuse_needs_every_use_to_be_a_string_conversion() {
    // `b` is also returned, so `pick<string, number>` must stay.
    let source = "function pick(a, b) { if (a === \"\") return b; return a + b; }
pick(\"x\", \"y\");
pick(\"x\", 1);";
    let program = compile(source).expect("compiles");
    assert_eq!(program.stats().reused, 0);
    assert_eq!(program.stats().specializations, 2);
    assert_string(&run(source), "x1");
}

#[test]
fn recursion_infers_a_monomorphic_number_function() {
    let source = "function fib(n) { if (n < 2) return n; return fib(n - 1) + fib(n - 2); }
fib(20);";
    let program = compile(source).expect("compiles");
    assert!(program.dump().contains("fib<number>(n) -> number"));
    assert_eq!(program.stats().dynamic_operations, 0);
    assert_number(&run(source), 6765.0);
}

#[test]
fn a_variable_whose_type_changes_in_a_loop_becomes_a_union() {
    let source = "let s = 0;
for (let i = 0; i < 3; i++) { s = s + \"a\"; }
s;";
    let program = compile(source).expect("compiles");
    assert!(program.dump().contains("let s: number|string"));
    assert!(program.stats().dynamic_operations > 0);
    assert_string(&run(source), "0aaa");
}

#[test]
fn missing_arguments_are_undefined_and_partial_returns_add_undefined() {
    let source = "function pick(flag, x) { if (flag) return x; }
let r = pick(true, 5) + \"/\" + pick(false, 5) + \"/\" + pick(true);
r;";
    let program = compile(source).expect("compiles");
    let dump = program.dump();
    assert!(dump.contains("pick<boolean, number>(flag, x) -> undefined|number"));
    assert!(dump.contains("pick<boolean, undefined>(flag, x) -> undefined"));
    assert_string(&run(source), "5/undefined/undefined");
}

#[test]
fn typeof_is_typed_inside_a_specialization() {
    let source = "function pair(a, b) { return typeof a + typeof b; }
pair(1, \"x\");";
    let program = compile(source).expect("compiles");
    assert!(
        program
            .dump()
            .contains("  return str.concat(typeof<number>(a), typeof<string>(b))")
    );
    assert_eq!(program.stats().dynamic_operations, 0);
    assert_string(&run(source), "numberstring");
}

#[test]
fn reuse_keeps_a_parameter_whose_type_is_observed() {
    // `typeof b` tells `number` from `string`: redirecting the second call to
    // `f<string, string>` would print `string`. Node.js prints "x1number".
    let source = "function f(a, b) { return a + b + typeof b; }
f(\"x\", \"y\");
f(\"x\", 1);";
    let program = compile(source).expect("compiles");
    assert_eq!(program.stats().reused, 0);
    assert_eq!(program.stats().specializations, 2);
    assert_string(&run(source), "x1number");
}

#[test]
fn too_many_signatures_share_a_generic_specialization() {
    let source = "function pair(a, b) { return typeof a + typeof b; }
pair(1, 1); pair(1, \"a\"); pair(1, true); pair(1, null); pair(1, undefined);
pair(\"a\", 1); pair(\"a\", \"a\"); pair(\"a\", true); pair(\"a\", null); pair(\"a\", undefined);";
    let program = compile(source).expect("compiles");
    assert_eq!(program.stats().specializations, 9);
    assert!(program.dump().contains("pair<any, any>(a, b) -> string"));
    assert_string(&run(source), "stringundefined");
}

#[test]
fn programs_match_javascript() {
    let cases: [(&str, Value); 10] = [
        (
            "function fib(n) { if (n < 2) return n; return fib(n - 1) + fib(n - 2); } fib(20);",
            Value::Number(6765.0),
        ),
        (
            "let total = 0; for (let i = 0; i < 10; i++) { if (i % 2 === 0) continue; if (i > 7) break; total += i; } total;",
            Value::Number(16.0),
        ),
        (
            "function repeat(text, count) { let out = \"\"; while (count > 0) { out += text; count--; } return out; } repeat(\"ab\", 3) + repeat(1, 2);",
            Value::String("ababab11".into()),
        ),
        (
            "function greet(name) { return \"hi \" + (name || \"anonymous\"); } greet(\"ada\") + \", \" + greet(\"\") + \", \" + greet();",
            Value::String("hi ada, hi anonymous, hi anonymous".into()),
        ),
        (
            "let i = 5; let a = i++; let b = ++i; let c = i-- + --i; a + \",\" + b + \",\" + c + \",\" + i;",
            Value::String("5,7,12,5".into()),
        ),
        (
            "function max(x, y) { return x > y ? x : y; } max(3, 7) + max(\"apple\", \"banana\") + max(\"10\", \"9\");",
            Value::String("7banana9".into()),
        ),
        (
            "function describe(v) { return typeof v + (v === null ? \"!\" : \"\"); } describe(null) + describe(1) + describe(\"x\") + describe(undefined) + describe(false);",
            Value::String("object!numberstringundefinedboolean".into()),
        ),
        (
            "function collatz(n, steps) { if (n === 1) return steps; if (n % 2 === 0) return collatz(n / 2, steps + 1); return collatz(3 * n + 1, steps + 1); } collatz(27, 0);",
            Value::Number(111.0),
        ),
        ("let x = 1; x += (x = 5); x;", Value::Number(6.0)),
        (
            "let n = 0; // comment\nlet t = \"a\\\nb\" /* block */\nn = n + 1\nt + n",
            Value::String("ab1".into()),
        ),
    ];
    for (source, expected) in cases {
        let value = run(source);
        assert!(
            value.same_value(&expected),
            "{value} != {expected}\n{source}"
        );
    }
}

#[test]
fn outside_the_subset_is_unsupported() {
    let cases = [
        "let a = [1, , 2];",
        "class A { [1]() {} }",
        "let o = {[1]: class {}};",
        "var \\u0076ar = 1;",
        "let t = (x) => x; t`a`;",
        "new WeakMap();",
        "new.target;",
        "\"\\uD800\";",
        "let x = 5n;",
        "let x = 1_000;",
        "let x = 017;",
        "function f() {} function f() {}",
        "function* g() {}",
        "this;",
        "let f = () => this;",
        "if (true) { function f() {} }",
        "class A { #p = 1; }",
        "async function f() { try {} finally { await 1; } }",
        "async function* g() {}",
        "async function f() { for await (const x of []) {} }",
        "async function f() { do {} while (await 1); }",
        "async function f() { for (;; await 1) {} }",
        "async function f() { switch (1) { case await 1: } }",
        "async function f(o) { o?.m(await 1); }",
        "function f(a = g()) { function g() { return 1; } return a; }",
        "function f(a = b, b) { return a; }",
        "function f(a = a) { return a; }",
        "function f(a = 1) { var a; return a; }",
        "function f({a}) { var a = 2; return a; }",
        "let x = 1; for (let x of [x]) {}",
        "let x; x?.f(...[]);",
        "class A { static {} }",
        "class A { ['c']() {} }",
        "class A { constructor() { new.target; } }",
        "let o = { m() { return super.x; } };",
        "class A {} class B extends A { constructor() { (() => super())(); } }",
        "typeof window;",
        "new WeakMap();",
        "undeclared = 1;",
        "let x = 1; switch (x) { case 1: function f() {} }",
        "let o = {}; o.a.b ??= 1;",
    ];
    for source in cases {
        let error = compile(source).expect_err(source);
        assert_eq!(error.kind(), ErrorKind::Unsupported, "{source}: {error}");
    }
}

#[test]
fn invalid_javascript_is_a_syntax_error_with_a_position() {
    let cases = [
        "let = 1;",
        "1 +;",
        "\"unterminated",
        "return 1;",
        "break;",
        "let x = 1; let x = 2;",
        "let x = 1; 1 + x => x;",
        "let x = 1; x ?? 2 || 3;",
        "let x = 1; x || 2 ?? 3;",
        "-2 ** 2;",
        "break;",
        "while (true) { continue nowhere; }",
        "a: { continue a; }",
        "switch (1) { default: default: }",
        "'use strict'; let x = 1; delete x;",
        "`unterminated",
        "let a; a || () => 1;",
        "() => {}();",
        "let x = 1; if (x) let y = 1;",
        "const c;",
        "1 = 2;",
        "/* open",
    ];
    for source in cases {
        let error = compile(source).expect_err(source);
        assert_eq!(error.kind(), ErrorKind::Syntax, "{source}: {error}");
    }
    let error = compile("let a = 1;\nlet b = a +;").expect_err("syntax error");
    assert_eq!(error.position(), Some((2, 12)));
}

#[test]
fn limits_stop_hostile_scripts() {
    let limits = Limits {
        max_steps: 10_000,
        max_call_depth: 100,
        ..Limits::default()
    };
    for source in [
        "while (true) {}",
        "function f() { return f(); } f();",
        "function f(n) { return f(n + 1) + 1; } f(0);",
    ] {
        let error = compile(source)
            .expect("compiles")
            .run(limits)
            .expect_err(source);
        assert_eq!(error.kind(), ErrorKind::Limit, "{source}: {error}");
        let error = evaluate(source, limits).expect_err(source);
        assert_eq!(error.kind(), ErrorKind::Limit, "{source}: {error}");
    }
    let nested = format!("{}1{};", "(".repeat(500), ")".repeat(500));
    assert_eq!(
        compile(&nested).expect_err("too deep").kind(),
        ErrorKind::Limit
    );
}

#[test]
fn builtin_benchmark_workloads_compile() {
    for workload in nav_js::bench::workloads() {
        let program =
            compile(&workload.source).unwrap_or_else(|error| panic!("{}: {error}", workload.name));
        // One per function at most, the closures' generic versions
        // included, except in the workloads that call one function with
        // values of several kinds on purpose.
        let polymorphic = match workload.name.as_str() {
            "dream-add" => 1,
            "typeof-dispatch" => 2,
            _ => 0,
        };
        let stats = program.stats();
        assert!(
            stats.specializations <= stats.functions + polymorphic,
            "{}: {} specialisations for {} functions",
            workload.name,
            stats.specializations,
            stats.functions
        );
    }
}

#[test]
fn the_benchmark_checks_results_against_the_reference() {
    let measurement =
        nav_js::bench::measure("dream", DREAM, 1, Limits::default()).expect("measures");
    assert!(measurement.agrees);
    assert_eq!(measurement.specializations, 2);
    assert_eq!(measurement.dynamic_operations, 0);
    assert!(measurement.reference_operations > 0);
    assert!((measurement.dispatch_removed() - 1.0).abs() < f64::EPSILON);
    assert_string(&measurement.value, "3|ab|Hello! Here is a number: 354");
}

#[test]
fn deep_nesting_and_recursion_stop_without_crashing() {
    // A chain of operators nests one level per operator.
    let chain = format!("1{};", "+1".repeat(500_000));
    assert_eq!(
        compile(&chain).expect_err("too deep").kind(),
        ErrorKind::Limit
    );
    let chain = format!("1{};", "+1".repeat(900));
    assert!(run(&chain).same_value(&Value::Number(901.0)));

    // Expression depth multiplies with call depth: a string function stays
    // interpreted, and the interpreters bound their recursion.
    let nested = |depth: usize, calls: usize| {
        format!(
            "function f(n, s) {{ if (n < 1) return s; return {}f(n - 1, s + \"x\"){}; }}\nf({calls}, \"\").length;",
            "(\"\" + ".repeat(depth),
            ")".repeat(depth)
        )
    };
    let deep = nested(300, 195);
    let error = compile(&deep)
        .expect("compiles")
        .run(Limits::default())
        .expect_err("too deep");
    assert_eq!(error.kind(), ErrorKind::Limit);
    let error = evaluate(&deep, Limits::default()).expect_err("too deep");
    assert_eq!(error.kind(), ErrorKind::Limit);
    assert!(run(&nested(18, 190)).same_value(&Value::Number(190.0)));
}
