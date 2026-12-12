// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Regular expressions: `RegExp`, its prototype, the string methods that
//! take one, and how `console.log` shows them. Every program runs three
//! ways, which must agree. Expected results come from Node.js:
//! `tests/data/gen-regexp.js` and `tests/data/gen-regexp-programs.js`
//! generate the tables.

use nav_js::{ErrorKind, Limits, Value, compile, evaluate_with_output};

/// What `nav-js batch` prints for a run: the logged lines, then the result.
fn describe(result: &Result<Value, nav_js::Error>, output: &[String]) -> String {
    let mut lines: Vec<String> = output.iter().map(|line| format!("log\t{line}")).collect();
    lines.push(match result {
        Ok(value) => format!("ok\t{value}"),
        Err(error) => format!("error\t{:?}\t{}", error.kind(), error.message()),
    });
    lines.join("\n")
}

fn run_three_ways(source: &str, limits: Limits) -> String {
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
    run_three_ways(source, Limits::default())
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
/// error of the script matches by kind only: messages differ between
/// parsers. Those of regular expressions are `SyntaxError` exceptions, and
/// match in full.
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
fn regular_expressions_match_javascript() {
    check_table(include_str!("data/regexp.tsv"), 300);
}

/// Random patterns over a small alphabet, matched against random strings
/// by `exec`, `match`, `replace` and `split`.
#[test]
fn random_regular_expressions_match_javascript() {
    check_table(include_str!("data/regexp-programs.tsv"), 300);
}

fn kind_of(source: &str, limits: Limits) -> (ErrorKind, String) {
    let result = run_three_ways(source, limits);
    let mut parts = result.rsplit('\n').next().unwrap_or("").splitn(3, '\t');
    assert_eq!(parts.next(), Some("error"), "{source}: {result}");
    let kind = match parts.next() {
        Some("Unsupported") => ErrorKind::Unsupported,
        Some("Limit") => ErrorKind::Limit,
        Some("Uncaught") => ErrorKind::Uncaught,
        other => panic!("{source}: {other:?}"),
    };
    (kind, parts.next().unwrap_or("").to_owned())
}

/// What the engine refuses rather than answers wrongly.
#[test]
fn refusals() {
    for source in [
        // Unicode property escapes, the `v` flag.
        "/\\p{L}/u.test('a')",
        "/a/v",
        "new RegExp('\\\\p{L}', 'u')",
        "new RegExp('[\\\\P{L}]', 'u')",
        "new RegExp('\\\\p', 'u')",
        "new RegExp('a', 'v')",
        // `matchAll` with a constructor that has `Symbol.species`, and
        // the matches holding half of a surrogate pair.
        "let re = new RegExp('a', 'g'); re.constructor = Map; 'a'.matchAll(re)",
        "class R extends RegExp {} let re = new RegExp('a', 'g'); re.constructor = R; 'a'.matchAll(re)",
        "[...'😀'.matchAll(new RegExp('.', 'g'))]",
        "RegExp.$1",
        "RegExp.lastMatch",
        "new RegExp('a').compile('b')",
        // A result with half of a surrogate pair, which strings cannot hold.
        "new RegExp('.').exec('😀')",
        "'😀'.replace(new RegExp('\\\\udc00|\\\\ude00'), 'x')",
        "'😀'.split(new RegExp(''))",
        "'😀'.match(new RegExp('.', 'g'))",
        // Group names outside ASCII, like the identifiers of the engine.
        "new RegExp('(?<é>x)')",
        "new RegExp('(?<a\\\\u00e9>x)')",
        // Groups of the same name V8 accepts but the standard forbids.
        "new RegExp('(?<a>x)(?:(?<b>y)|(?<a>z))')",
        "new RegExp('(?<a>(?<a>x)|y)')",
        // Case equivalents V8 misses under `(?i:…)` in one-byte strings.
        "new RegExp('(?i:ſ)', 'u')",
        "new RegExp('(?i:\\u212a)', 'u')",
        "new RegExp('(?i:Ÿ)')",
        "new RegExp('(?i:[\\u0178])')",
        "new RegExp('(?i:[^Μ])')",
        // Conversions that would run a getter of the script.
        "let re = new RegExp('a'); Object.defineProperty(re, 'source', {get() { return 'x'; }}); String(re)",
        // `%o` of a regular expression with properties.
        "let re = new RegExp('a'); re.x = 1; console.log('%o', re)",
    ] {
        let (kind, message) = kind_of(source, Limits::default());
        assert_eq!(kind, ErrorKind::Unsupported, "{source}: {message}");
    }
    // A match whose text is whole is fine, even when the pattern is not.
    assert_eq!(three_ways("new RegExp('.').test('😀')"), "ok\ttrue");
    assert_eq!(three_ways("'😀'.search(new RegExp('\\\\ude00'))"), "ok\t1");
}

/// Patterns that backtrack exponentially end on the step limit, and deep
/// patterns or deep backtracking on a limit, without overflowing the stack
/// even in a debug build.
#[test]
fn limits() {
    let limits = Limits {
        max_steps: 200_000,
        ..Limits::default()
    };
    for source in [
        "new RegExp('(a+)+b').test('a'.repeat(40))",
        "new RegExp('^(\\\\w+\\\\s?)*$').test('a'.repeat(40) + '!')",
        "new RegExp('(a|a)*c').test('a'.repeat(40))",
        "new RegExp('(?:a*)*b').exec('a'.repeat(40))",
        "'a'.repeat(40).replace(new RegExp('(a*)*b', 'g'), 'x')",
        "'a'.repeat(30).split(new RegExp('(a+)+b'))",
        "new RegExp('(?=(a+)+b)').test('a'.repeat(40))",
        "new RegExp('(?<=b(a+)+)c').test('a'.repeat(40) + 'c')",
        "new RegExp('(a+)+\\\\1b').test('a'.repeat(40))",
    ] {
        let (kind, message) = kind_of(source, limits);
        assert_eq!(kind, ErrorKind::Limit, "{source}: {message}");
    }
    // Deep nesting is refused before it can overflow the stack.
    let deep = format!(
        "new RegExp('{}a{}').test('a')",
        "(".repeat(5_000),
        ")".repeat(5_000)
    );
    let (kind, _) = kind_of(&deep, Limits::default());
    assert_eq!(kind, ErrorKind::Limit);
    let nested = format!(
        "new RegExp('{}a{}').test('a')",
        "(?:".repeat(900),
        ")*".repeat(900)
    );
    assert_eq!(three_ways(&nested), "ok\ttrue");
    let lookarounds = format!(
        "new RegExp('{}a{}').test('a')",
        "(?=".repeat(900),
        ")".repeat(900)
    );
    assert_eq!(three_ways(&lookarounds), "ok\ttrue");
    // Long inputs: a greedy loop needs no frame per character, an
    // alternation one per character, which reaches the limit of frames.
    assert_eq!(
        three_ways("new RegExp('^a*$').test('a'.repeat(1000000))"),
        "ok\ttrue"
    );
    assert_eq!(
        three_ways("new RegExp('(?:a|b)*$').exec('ab'.repeat(100000))[0].length"),
        "ok\t200000"
    );
    let (kind, message) = kind_of(
        "new RegExp('(?:a|b)*c').test('ab'.repeat(1000000))",
        Limits::default(),
    );
    assert_eq!(kind, ErrorKind::Limit, "{message}");
}

/// Compiling counts a step per unit of the pattern, and takes time in
/// proportion to it: many classes under `i`, many groups of one name, many
/// references to them.
#[test]
fn compile_limits() {
    let limits = Limits {
        max_steps: 200_000,
        ..Limits::default()
    };
    let (kind, message) = kind_of("new RegExp('[a]'.repeat(100000), 'i')", limits);
    assert_eq!(kind, ErrorKind::Limit, "{message}");
    for source in [
        "new RegExp('[a]'.repeat(20000), 'i').test('A'.repeat(20000))",
        "new RegExp('(?<a>x)|'.repeat(5000) + '\\\\k<a>'.repeat(5000)).test('x')",
        "new RegExp('(?:'.repeat(500) + '(?<a>x)|'.repeat(5000) + 'y' + ')'.repeat(500)).test('y')",
        "new RegExp('(?<a>x)'.repeat(2) + '|z').source.length",
    ] {
        let result = run_three_ways(source, Limits::default());
        assert!(
            result.starts_with("ok\t") || result.starts_with("error\tUncaught\tSyntaxError"),
            "{source}: {result}"
        );
    }
}

/// Regular expression literals; `tests/data/gen-regexp-literals.js`
/// generates the table.
#[test]
fn literals_match_javascript() {
    check_table(include_str!("data/regexp-literals.tsv"), 100);
}
