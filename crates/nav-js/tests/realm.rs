// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Realms: several scripts run one after the other on one heap, sharing
//! their outermost declarations, each followed by its microtasks. Every
//! case runs in a realm of the typed interpreter and one of the reference
//! interpreter, which must agree. Expected results come from Node.js:
//! `tests/data/gen-realm.js` generates the table.

use nav_js::{Limits, Realm, Value};

/// A script's lines: what it logged, then its result.
fn describe(result: &Result<Value, nav_js::Error>, output: &[String]) -> Vec<String> {
    let mut lines: Vec<String> = output.iter().map(|line| format!("log\t{line}")).collect();
    lines.push(match result {
        Ok(value) => format!("ok\t{value}"),
        Err(error) => format!("error\t{:?}\t{}", error.kind(), error.message()),
    });
    lines
}

fn run(mut realm: Realm, scripts: &[String]) -> String {
    let mut lines = Vec::new();
    for script in scripts {
        let (result, output) = realm.run_script(script);
        lines.extend(describe(&result, &output));
    }
    realm.close().expect("the realm closes");
    lines.join("\n")
}

fn both_ways(scripts: &[String]) -> String {
    let typed = run(Realm::new(Limits::default()).expect("a realm"), scripts);
    let reference = run(
        Realm::reference(Limits::default()).expect("a realm"),
        scripts,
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

/// Lines equal, or both syntax errors: messages differ between parsers.
fn same(expected: &str, actual: &str) -> bool {
    let expected: Vec<&str> = expected.lines().collect();
    let actual: Vec<&str> = actual.lines().collect();
    expected.len() == actual.len()
        && expected.iter().zip(&actual).all(|(expected, actual)| {
            expected == actual
                || (expected.starts_with("error\tSyntax\t")
                    && actual.starts_with("error\tSyntax\t"))
        })
}

#[test]
fn realms_match_javascript() {
    let table = include_str!("data/realm.tsv");
    let mut failures = Vec::new();
    let mut count = 0;
    for line in table.lines().filter(|line| !line.is_empty()) {
        let (scripts, expected) = line.split_once('\t').expect("two columns");
        let scripts = json_strings(scripts);
        let expected = json_string(expected);
        let actual = both_ways(&scripts);
        if !same(&expected, &actual) {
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
    assert!(count >= 60, "only {count} cases");
}

/// A global of the standard the engine lacks is refused on the global
/// object too, rather than read as `undefined`.
#[test]
fn missing_globals_are_refused_as_properties() {
    let mut realm = Realm::new(Limits::default()).expect("a realm");
    for script in [
        "globalThis.Reflect",
        "globalThis.Proxy = 1",
        "typeof globalThis.WeakMap",
    ] {
        let (result, _) = realm.run_script(script);
        let error = result.expect_err(script);
        assert_eq!(error.kind(), nav_js::ErrorKind::Unsupported, "{script}");
    }
    let (result, _) = realm.run_script("'Proxy' in globalThis");
    assert_eq!(result.expect("answers").to_string(), "true");
    realm.close().expect("the realm closes");
}

/// Without a window, the viewport browsers give their scripts is refused,
/// not read as missing.
#[test]
fn the_viewport_of_browsers_is_refused_without_a_window() {
    for script in [
        "innerWidth",
        "typeof innerHeight",
        "scrollY",
        "devicePixelRatio",
        "visualViewport",
    ] {
        let mut realm = Realm::new(Limits::default()).expect("a realm");
        let (result, _) = realm.run_script(script);
        let error = result.expect_err(script);
        assert_eq!(error.kind(), nav_js::ErrorKind::Unsupported, "{script}");
        realm.close().expect("the realm closes");
    }
}
