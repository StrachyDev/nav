// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Functions as values: closures, methods, `this`, `call`, `apply` and
//! `bind`. Every program runs three ways (reference interpreter, verified
//! typed interpreter, and with machine code where possible), which must
//! agree. Expected results come from Node.js; `tests/data/gen-functions.js`
//! generates the table.

use nav_js::{ErrorKind, Limits, Value, compile, evaluate, evaluate_with_memory};

/// A result in the format of `nav-js batch`: `ok`, then the value; or
/// `error`, the kind and the message.
fn describe(result: &Result<Value, nav_js::Error>) -> String {
    match result {
        Ok(value) => format!("ok\t{value}"),
        Err(error) => format!("error\t{:?}\t{}", error.kind(), error.message()),
    }
}

/// Runs `source` three ways and returns the result they agree on.
fn three_ways_with(source: &str, limits: Limits) -> String {
    let reference = describe(&evaluate(source, limits));
    let program = match compile(source) {
        Ok(program) => program,
        Err(error) => {
            let compiled = describe(&Err(error));
            assert_eq!(compiled, reference, "compile vs reference\n{source}");
            return compiled;
        }
    };
    let native = describe(&program.run(limits));
    let typed = describe(&program.interpret(limits));
    assert_eq!(
        native,
        reference,
        "native vs reference\n{source}\n{}",
        program.dump()
    );
    assert_eq!(
        typed,
        reference,
        "typed vs reference\n{source}\n{}",
        program.dump()
    );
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

#[test]
fn functions_match_javascript() {
    let table = include_str!("data/functions.tsv");
    let mut count = 0;
    for line in table.lines().filter(|line| !line.is_empty()) {
        let (source, expected) = line.split_once('\t').expect("two columns");
        let source = json_string(source);
        assert_eq!(three_ways(&source), expected, "{source}");
        count += 1;
    }
    assert!(count >= 150, "only {count} cases");
}

#[test]
fn the_global_object_and_wrappers_are_unsupported() {
    let cases = [
        "let f = function () { return this; }; f();",
        "function f() { return this; } f();",
        "let f = function () { return this; }; f.call(5);",
        "let f = function () { return this; }; f.call(null);",
        "let o = {m() { return function () { return this; }; }}; o.m()();",
        "let f = function () { return this; }.bind(undefined); f();",
        "let o = {toString() { return 'x'; }}; '' + o;",
        "class A { toString() { return 'x'; } } String(new A());",
        "class A extends Array {} new A();",
        "class F extends Function {} new F();",
        "let o = {}; o.valueOf = () => 1; o + 1;",
        "let p = {toString: () => 'p'}; let o = Object.create(p); `${o}`;",
        "Object.prototype.x = 1;",
        "Array.prototype.last = function () { return 1; };",
    ];
    for source in cases {
        let result = three_ways(source);
        assert!(
            result.starts_with("error\tUnsupported\t"),
            "{source}: {result}"
        );
    }
}

#[test]
fn top_level_functions_stay_specialized_when_used_as_values() {
    let source = "function fib(n) { if (n < 2) return n; return fib(n - 1) + fib(n - 2); }\n\
                  const f = fib;\n\
                  f(10) + fib(20);";
    assert_eq!(three_ways(source), "ok\t6820");
    let program = compile(source).expect("compiles");
    let dump = program.dump();
    assert!(dump.contains("fib<number>(n) -> number"), "{dump}");
    assert!(dump.contains("fib<any>(n)"), "{dump}");
    assert!(program.stats().native_specializations >= 1, "{dump}");
}

#[test]
fn captured_variables_live_in_cells() {
    let source = "function counter() { let n = 0; return () => ++n; }\n\
                  const c = counter();\n\
                  c(); c(); c();";
    assert_eq!(three_ways(source), "ok\t3");
    let dump = compile(source).expect("compiles").dump();
    assert!(dump.contains("new cells n"), "{dump}");
    assert!(dump.contains("preinc(capture n#0)"), "{dump}");
}

#[test]
fn cycles_through_closures_are_reclaimed() {
    let source = "function make(i) { const o = {i: i}; o.self = () => o; o.again = o.self; return o.self().i; }\n\
                  let total = 0;\n\
                  for (let i = 0; i < 20000; i++) total += make(i);\n\
                  total;";
    let (value, memory) = evaluate_with_memory(source, Limits::default()).expect("runs");
    assert!(value.same_value(&Value::Number(199_990_000.0)), "{value}");
    assert_eq!(memory.live, 0, "{memory:?}");
    assert!(memory.collected >= 50_000, "{memory:?}");
    assert!(memory.peak < 20_000, "{memory:?}");
    let program = compile(source).expect("compiles");
    let (value, memory) = program.run_with_memory(Limits::default()).expect("runs");
    assert!(value.same_value(&Value::Number(199_990_000.0)), "{value}");
    assert_eq!(memory.live, 0, "{memory:?}");
    assert!(memory.collected >= 50_000, "{memory:?}");
}

#[test]
fn closures_without_cycles_are_freed_at_once() {
    let source = "let total = 0;\n\
                  for (let i = 0; i < 20000; i++) { let n = i; const f = () => n; total += f(); }\n\
                  total;";
    let program = compile(source).expect("compiles");
    let (value, memory) = program.run_with_memory(Limits::default()).expect("runs");
    assert!(value.same_value(&Value::Number(199_990_000.0)), "{value}");
    assert_eq!(memory.collected, 0, "{memory:?}");
    assert_eq!(memory.live, 0, "{memory:?}");
    assert!(memory.peak <= 8, "{memory:?}");
}

#[test]
fn deep_closure_chains_drop_without_recursion() {
    let source = "let f = () => 0;\n\
                  for (let i = 0; i < 300000; i++) { const g = f; f = () => g() + 1; }\n\
                  typeof f;";
    let program = compile(source).expect("compiles");
    let (value, memory) = program.run_with_memory(Limits::default()).expect("runs");
    assert!(
        value.same_value(&Value::String("function".into())),
        "{value}"
    );
    assert_eq!(memory.live, 0, "{memory:?}");
    let (value, memory) = evaluate_with_memory(source, Limits::default()).expect("runs");
    assert!(
        value.same_value(&Value::String("function".into())),
        "{value}"
    );
    assert_eq!(memory.live, 0, "{memory:?}");
}

#[test]
fn recursion_through_closures_stops_at_the_depth_limit() {
    let source = "const f = (n) => n === 0 ? 0 : 1 + f(n - 1); f(100000);";
    assert_eq!(three_ways(source), "error\tLimit\ttoo much recursion");
    // Deep calls of closures with deep expressions in each call stay within
    // the stack, even in a debug build.
    let limits = Limits {
        max_call_depth: 1_000,
        ..Limits::default()
    };
    let chain = "+ 1 ".repeat(400);
    let source = format!(
        "const f = (n) => n === 0 ? 0 : (f(n - 1) {chain}); \
         const g = function (n) {{ return n === 0 ? 0 : g.call(null, n - 1) + 1; }}; \
         f(900) + g(400);"
    );
    let result = three_ways_with(&source, limits);
    assert!(
        result == "error\tLimit\tthe script recursed too deeply to run"
            || result.starts_with("ok\t"),
        "{result}"
    );
    let bound = "let f = (n) => n; for (let i = 0; i < 100000; i++) { f = f.bind(null); } f(7);";
    assert_eq!(three_ways(bound), "ok\t7");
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
    "-1",
    "2.5",
    "\"a\"",
    "\"\"",
    "true",
    "null",
    "undefined",
    "[1]",
    "({})",
    "c",
    "k.get()",
    "o.v",
    "fs.length",
    "NaN",
];

const PRELUDE: &str = "let log = \"\";\n\
    function note(x) { log = log + \"|\" + x; return x; }\n\
    let c = 0;\n\
    function mk(start) { let n = start; return { inc: () => ++n, add: (k) => { n = n + k; return n; }, get: () => n, self() { return this; } }; }\n\
    const k = mk(LEAF1);\n\
    const fs = [];\n\
    for (let i = 0; i < 3; i++) { let j = note(i); fs[i] = (x) => i + j + x; }\n\
    const o = { v: LEAF2, m(a) { return this.v + a; }, n: function (b) { return this.m(b) + \"!\"; } };\n\
    const p = { v: LEAF3, m(a) { return \"p\" + this.v + a; } };\n";

/// The statements of `tests/data` closure programs; the same grammar runs
/// against Node.js in the procedure of `docs/compilation.md`.
fn statement(rng: &mut Rng, n: usize) -> String {
    let leaf = |rng: &mut Rng| rng.pick(LEAVES).to_owned();
    match rng.below(24) {
        0 => "note(k.inc());".to_owned(),
        1 => format!("note(k.add({}));", leaf(rng)),
        2 => format!(
            "note(fs[{}]({}));",
            if rng.below(7) == 0 { 3 } else { rng.below(3) },
            leaf(rng)
        ),
        3 => format!("note(o.m({}));", leaf(rng)),
        4 => format!("note(o.n.call(p, {}));", leaf(rng)),
        5 => format!("note(o.m.apply(p, [{}]));", leaf(rng)),
        6 => format!("note(o.m.bind(p, {})());", leaf(rng)),
        7 => format!(
            "c = {}; const g{n} = () => c; c = {}; note(g{n}());",
            leaf(rng),
            leaf(rng)
        ),
        8 => format!("note(typeof fs[{}]);", rng.below(4)),
        9 => format!("note((x => y => x + y)({})({}));", leaf(rng), leaf(rng)),
        10 => {
            if rng.below(4) == 0 {
                "note(o.v());".to_owned()
            } else {
                "note(o.m(o.v));".to_owned()
            }
        }
        11 => {
            if rng.below(4) == 0 {
                "note(o.missing(note(1)));".to_owned()
            } else {
                "note(p.m(note(3)));".to_owned()
            }
        }
        12 => format!("o.v = {};", leaf(rng)),
        13 => "note(k.self() === k);".to_owned(),
        14 => format!(
            "{{ let t = {}; const h = function fact(n) {{ return n <= 0 ? t : fact(n - 1) + 1; }}; note(h(2)); }}",
            leaf(rng)
        ),
        15 => "note(fs.length + fs[0].length + o.m.length);".to_owned(),
        16 => "note(k.get.name + k.inc.name + o.n.name + note.name);".to_owned(),
        17 => "note(\"\" + ((a) => a * 2));".to_owned(),
        18 => format!("note(mk({}).add({}));", leaf(rng), leaf(rng)),
        19 => format!("const q{n} = {{f: note}}; note(q{n}.f({}));", leaf(rng)),
        20 => "note(note(1) + note(2));".to_owned(),
        21 => format!("let u{n}; note(u{n} === undefined ? \"u\" : u{n}());"),
        22 => format!(
            "{{ const acc = []; for (let i = 0; i < 3; i++) {{ acc[i] = () => i * {}; }} note(acc[0]() + \",\" + acc[2]()); }}",
            leaf(rng)
        ),
        _ => format!(
            "{{ let x = {}; const f = () => {{ x = x + 1; return x; }}; f(); note(f() + x); }}",
            leaf(rng)
        ),
    }
}

#[test]
fn random_closure_programs_agree_three_ways() {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    for _ in 0..300 {
        let mut source = PRELUDE
            .replace("LEAF1", rng.pick(&["0", "1", "\"s\"", "null"]))
            .replace("LEAF2", rng.pick(&["1", "\"v\"", "[2]"]))
            .replace("LEAF3", rng.pick(&["10", "\"p\"", "true"]));
        for n in 0..6 {
            source.push_str(&statement(&mut rng, n));
            source.push('\n');
        }
        source.push_str("log + \"#\" + c + \"#\" + k.get() + \"#\" + o.v;");
        let result = three_ways(&source);
        assert!(
            result.starts_with("ok\t") || result.starts_with("error\tUncaught\t"),
            "{result}\n{source}"
        );
        assert_ne!(
            result.split('\t').nth(1),
            Some(&*format!("{:?}", ErrorKind::Internal)),
            "{source}"
        );
    }
}
