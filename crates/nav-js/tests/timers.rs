// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Timers, tasks and microtasks in a realm, on its virtual clock. Every
//! case runs in a realm of the typed interpreter and one of the reference
//! interpreter, which must agree. Expected results come from a browser,
//! Chromium: `tests/data/gen-timers.js` generates the table.

use nav_js::{ErrorKind, Limits, Realm, Value};

/// A line for an error the page reports, as the browser's `error` event
/// gives it.
fn error_line(error: &nav_js::Error) -> String {
    match error.kind() {
        ErrorKind::Uncaught => format!("error\t{}", error.message()),
        ErrorKind::Syntax => format!("error\tSyntaxError: {}", error.message()),
        other => format!("error\t{other:?}: {}", error.message()),
    }
}

fn record(lines: &mut Vec<String>, result: &Result<Value, nav_js::Error>, output: &[String]) {
    lines.extend(output.iter().map(|line| format!("log\t{line}")));
    if let Err(error) = result {
        lines.push(error_line(error));
    }
}

fn run(mut realm: Realm, scripts: &[String], wait: f64) -> String {
    let mut lines = Vec::new();
    for script in scripts {
        let (result, output) = realm.run_script(script);
        record(&mut lines, &result, &output);
    }
    // The page waited 300 ms more than the case asks.
    for (result, output) in realm.advance(wait + 300.0) {
        record(&mut lines, &result, &output);
    }
    realm.close().expect("the realm closes");
    lines.join("\n")
}

fn both_ways(scripts: &[String], wait: f64) -> String {
    let typed = run(
        Realm::new(Limits::default()).expect("a realm"),
        scripts,
        wait,
    );
    let reference = run(
        Realm::reference(Limits::default()).expect("a realm"),
        scripts,
        wait,
    );
    assert_eq!(typed, reference, "typed vs reference\n{scripts:?}");
    typed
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

/// Decodes a JSON array of strings.
fn json_strings(text: &str) -> Vec<String> {
    let mut strings = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((start, ch)) = chars.next() {
        if ch != '"' {
            continue;
        }
        let mut end = start;
        while let Some((index, ch)) = chars.next() {
            match ch {
                '\\' => {
                    chars.next();
                }
                '"' => {
                    end = index;
                    break;
                }
                _ => {}
            }
        }
        strings.push(json_string(&text[start..=end]));
    }
    strings
}

#[test]
fn timers_match_a_browser() {
    let table = include_str!("data/timers.tsv");
    let mut failures = Vec::new();
    let mut count = 0;
    for line in table.lines().filter(|line| !line.is_empty()) {
        let mut columns = line.splitn(3, '\t');
        let scripts = json_strings(columns.next().expect("scripts"));
        let wait: f64 = columns.next().expect("wait").parse().expect("a number");
        let expected = json_string(columns.next().expect("expected"));
        let actual = both_ways(&scripts, wait);
        if actual != expected {
            failures.push(format!(
                "{scripts:?}\n  expected: {expected:?}\n  actual:   {actual:?}"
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
    assert!(count >= 30, "only {count} cases");
}

/// Outside a realm there is no clock: the timers are refused, as Node.js,
/// the reference there, has them in another form.
#[test]
fn timers_need_a_realm() {
    for source in ["setTimeout(() => {}, 0)", "clearInterval(1)"] {
        let error = nav_js::compile(source).expect_err("refused");
        assert_eq!(error.kind(), ErrorKind::Unsupported, "{source}");
    }
}

/// An interval that is never cleared runs as often as the clock allows,
/// each run a task within the step limit, and stops with the realm.
#[test]
fn endless_intervals_end_with_the_realm() {
    let mut realm = Realm::new(Limits::default()).expect("a realm");
    realm
        .run_script("let n = 0; setInterval(() => { n++; }, 0);")
        .0
        .expect("runs");
    let tasks = realm.advance(1000.0);
    // Six runs at 0 ms, then one every 4 ms once timers nest past 5.
    assert_eq!(tasks.len(), 6 + 250);
    assert!(tasks.iter().all(|(result, _)| result.is_ok()));
    let (result, _) = realm.run_script("n");
    assert_eq!(result.expect("reads").to_string(), "256");
    realm.close().expect("the realm closes");
}
