// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `Date`: its constructor, `Date.now`, `Date.parse`, `Date.UTC`, the
//! getters and setters, formatting, invalid dates, conversions, JSON,
//! `console.log` and errors. Every program runs three ways, which must
//! agree. Expected results come from Node.js run with `TZ=UTC`:
//! `tests/data/gen-dates.js` and `tests/data/gen-date-programs.js` generate
//! the tables. The clock is checked by relations, never by its value.

use nav_js::{ErrorKind, Limits, Realm, TimeZone, Value, compile, evaluate_with_output};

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
fn dates_match_javascript() {
    check_table(include_str!("data/dates.tsv"), 900);
}

/// Random programs of dates: constructions, setters with any arguments,
/// getters, formats, parsing of what the formats give back, arithmetic.
#[test]
fn random_date_programs_match_javascript() {
    check_table(include_str!("data/date-programs.tsv"), 300);
}

/// What V8 answers with its legacy date parser, with a locale, or with a
/// time zone database is refused rather than approximated, and so is what
/// the engine cannot show or convert exactly yet.
#[test]
fn what_needs_more_than_utc_and_the_iso_format_is_unsupported() {
    let scripts = [
        // The legacy parser.
        "Date.parse('2020-06-15 10:20')",
        "Date.parse('2020/06/15')",
        "Date.parse('2020-6-15')",
        "Date.parse(' 2020-06-15')",
        "Date.parse('2020-06-15 ')",
        "Date.parse('2020-06-15Z')",
        "Date.parse('-000000-06-15')",
        "Date.parse('+2020-06-15')",
        "Date.parse('20200615')",
        "Date.parse('June 15, 2020')",
        "Date.parse('15 Jun 2020')",
        "Date.parse('Thu Jan 1 1970')",
        "Date.parse('Thu Jan 01 1970 00:00:60 GMT+0000 (x)')",
        "Date.parse('Thu Jan 32 1970 00:00:00 GMT+0000 (x)')",
        "Date.parse('Thu Jan 01 1970 00:00:00 GMT+0000 (a (b) c)')",
        "Date.parse('Thursday Jan 01 1970')",
        "Date.parse('thu jan 01 1970')",
        "new Date('12/25/2020')",
        "new Date('5')",
        "new Date({toString() { return '7'; }})",
        "new Date(2020, 0).toString() === new Date('1/1/2020').toString()",
        // A locale.
        "new Date(0).toLocaleString()",
        "new Date(0).toLocaleDateString('en-US')",
        "new Date(0).toLocaleTimeString()",
        "typeof Date.prototype.toLocaleString",
        // Another prototype for a date, a class extending it.
        "Object.setPrototypeOf(new Date(0), null)",
        "let d = new Date(0); d.__proto__ = {}; d",
        "class D extends Date {} new D()",
        // Format directives that depend on the date's own properties.
        "let d = new Date(0); d.x = 1; console.log('%s', d)",
        "let d = new Date(0); d.toString = () => 'own'; console.log('%s', d)",
        "let d = new Date(0); d.x = 1; console.log('%j', d)",
        // Conversions outside the interpreter's own path.
        "'abc'.indexOf(new Date(0))",
        "parseInt(new Date(0))",
        "Intl.DateTimeFormat",
        // `Date.prototype[Symbol.toPrimitive]`, which the engine does not
        // provide as a property, and the symbol keys of a date shown.
        "Date.prototype[Symbol.toPrimitive]",
        "new Date(0)[Symbol.toPrimitive]",
        "Symbol.toPrimitive in new Date(0)",
        "Object.getOwnPropertySymbols(Date.prototype)",
        "let d = new Date(0); d[Symbol.toPrimitive] = () => 1; +d",
        "let d = new Date(5); d[Symbol('k')] = 1; console.log(d)",
        "let d = new Date(5); d[Symbol('k')] = 1; console.log('%s', d)",
    ];
    for source in scripts {
        let result = three_ways(source);
        assert!(
            result.starts_with("error\tUnsupported\t") || result.starts_with("error\tSyntax\t"),
            "{source}: {result}"
        );
    }
}

/// `Date.now()` and `new Date()` read the system's clock outside a realm:
/// later than the time this test was written, close to each other, never
/// going back within a run.
#[test]
fn the_clock_outside_realms_is_the_systems() {
    let source = "let a = Date.now(); let d = new Date(); let b = Date.now(); \
        [a > 1.7e12, Number.isInteger(a), d.getTime() >= a, b >= d.getTime(), b - a < 1000].join()";
    assert_eq!(three_ways(source), "ok\t\"true,true,true,true,true\"");
    let system = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970")
        .as_millis() as f64;
    match nav_js::evaluate("Date.now()", Limits::default()) {
        Ok(Value::Number(now)) => assert!((now - system).abs() < 60_000.0, "{now} vs {system}"),
        other => panic!("{other:?}"),
    }
}

/// In a realm, the clock is the system's time when the realm started plus
/// its virtual clock: advancing the realm by 50 ms moves `Date.now()` by 50
/// ms exactly, and a timer sees the time it was due at.
#[test]
fn the_clock_of_a_realm_moves_with_its_timers() {
    for reference in [false, true] {
        let limits = Limits::default();
        let mut realm = if reference {
            Realm::reference(limits)
        } else {
            Realm::new(limits)
        }
        .expect("a realm");
        realm.set_time_zone(TimeZone::Utc);
        let (result, _) = realm.run_script(
            "var start = Date.now(); var seen = []; \
             setTimeout(() => seen.push(Date.now() - start), 30); \
             setTimeout(() => seen.push(new Date().getTime() - start), 20); \
             Date.now() - start",
        );
        assert!(
            matches!(result, Ok(Value::Number(n)) if n == 0.0),
            "{result:?}"
        );
        assert!(realm.advance(50.0).iter().all(|(result, _)| result.is_ok()));
        let (result, _) = realm.run_script("[Date.now() - start, seen.join()].join(' ')");
        match result {
            Ok(Value::String(text)) => assert_eq!(&*text, "50 20,30"),
            other => panic!("{other:?}"),
        }
        let (result, _) =
            realm.run_script("Math.abs(start - (Date.now() - 50)) < 1 && start > 1.7e12");
        assert!(matches!(result, Ok(Value::Boolean(true))), "{result:?}");
        realm.close().expect("the realm closes");
    }
}

/// The time zone is UTC by default: local time is UTC time.
#[test]
fn local_time_is_utc_time() {
    let source = "let d = new Date(2020, 5, 15, 10, 20, 30, 40); \
        [d.getTime() === Date.UTC(2020, 5, 15, 10, 20, 30, 40), d.getTimezoneOffset(), \
         d.getHours() === d.getUTCHours(), d.toString()].join()";
    assert_eq!(
        three_ways(source),
        "ok\t\"true,0,true,Mon Jun 15 2020 10:20:30 GMT+0000 (Coordinated Universal Time)\""
    );
    assert_eq!(TimeZone::default(), TimeZone::Utc);
}

/// A date is unsupported in a conversion that does not run through the
/// interpreter, rather than converted with the wrong hint.
#[test]
fn errors_name_dates_like_v8() {
    assert_eq!(
        three_ways("new Date(NaN).toISOString()"),
        "error\tUncaught\tRangeError: Invalid time value"
    );
    let result = three_ways("Date.parse('2020-06-15 10:20')");
    assert!(result.starts_with("error\tUnsupported\t"), "{result}");
    assert_eq!(
        nav_js::evaluate("Date.parse('a b c')", Limits::default())
            .map(|value| value.to_string())
            .map_err(|error| error.kind()),
        Ok("NaN".to_owned())
    );
    assert_eq!(
        nav_js::evaluate("new Date(0).toLocaleString()", Limits::default())
            .map_err(|error| error.kind())
            .err(),
        Some(ErrorKind::Unsupported)
    );
}
