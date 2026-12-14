// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Scripts that read and change a document, against a browser, Chromium:
//! `tests/data/gen-dom.js` generates the table. Every case runs in a page
//! of each interpreter, which must agree.

use std::sync::Mutex;

use nav_dom_js::Page;
use nav_js::{ErrorKind, Limits, Value};

/// Tests of this file run one at a time: one of them counts live objects.
static TURN: Mutex<()> = Mutex::new(());

fn turn() -> std::sync::MutexGuard<'static, ()> {
    TURN.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn error_line(error: &nav_js::Error) -> String {
    match error.kind() {
        ErrorKind::Uncaught => format!("error\t{}", error.message()),
        ErrorKind::Syntax => format!("error\tSyntaxError: {}", error.message()),
        other => format!("error\t{other:?}: {}", error.message()),
    }
}

/// What a page printed, and what it threw: an exception a listener threw,
/// which the page reports and goes on, prints as `Uncaught` and the error,
/// as the browser's `error` event reports it.
fn record(lines: &mut Vec<String>, result: &Result<Value, nav_js::Error>, output: &[String]) {
    lines.extend(
        output
            .iter()
            .map(|line| match line.strip_prefix("Uncaught ") {
                Some(error) => format!("error\t{error}"),
                None => format!("log\t{line}"),
            }),
    );
    if let Err(error) = result {
        lines.push(error_line(error));
    }
}

fn run(body: &str, scripts: &[String], wait: f64, reference: bool) -> String {
    let html = format!("<!doctype html><html><head></head><body>{body}</body></html>");
    let mut page = Page::new(&html, Limits::default(), reference).expect("a page");
    let mut lines = Vec::new();
    for script in scripts {
        let (result, output) = page.run_script(script);
        record(&mut lines, &result, &output);
    }
    for (result, output) in page.advance(wait + 300.0) {
        record(&mut lines, &result, &output);
    }
    lines.push(format!("body\t{}", page.body_html()));
    page.close().expect("the page closes");
    lines.join("\n")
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
fn documents_change_as_in_a_browser() {
    let _turn = turn();
    check_table(include_str!("data/dom.tsv"), 40);
}

/// Listeners and the dispatch of events; `tests/data/gen-events.js`
/// generates the table.
#[test]
fn events_dispatch_as_in_a_browser() {
    let _turn = turn();
    check_table(include_str!("data/events.tsv"), 20);
}

fn check_table(table: &str, minimum: usize) {
    let mut failures = Vec::new();
    let mut count = 0;
    for line in table.lines().filter(|line| !line.is_empty()) {
        let mut columns = line.splitn(4, '\t');
        let body = json_string(columns.next().expect("body"));
        let scripts = json_strings(columns.next().expect("scripts"));
        let wait: f64 = columns.next().expect("wait").parse().expect("a number");
        let expected = json_string(columns.next().expect("expected"));
        let typed = run(&body, &scripts, wait, false);
        let reference = run(&body, &scripts, wait, true);
        assert_eq!(typed, reference, "typed vs reference\n{body}\n{scripts:?}");
        if typed != expected {
            failures.push(format!(
                "{body} {scripts:?}\n  expected: {expected:?}\n  actual:   {typed:?}"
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

/// What a browser answers with a `DOMException` is refused, not answered
/// differently, and so are selectors the engine does not match exactly.
#[test]
fn what_would_throw_a_dom_exception_is_refused() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body><div id=a><p id=b></p></div><svg id=g></svg></body></html>";
    for script in [
        "document.getElementById('b').appendChild(document.getElementById('a'))",
        "document.body.removeChild(document.getElementById('b'))",
        "document.body.insertBefore(document.createElement('i'), document.getElementById('b'))",
        "document.createTextNode('t').appendChild(document.createElement('i'))",
        "document.appendChild(document.createElement('i'))",
        "document.getElementById('a').setAttribute('a b', 'x')",
        "document.createElement('1x')",
        "document.querySelector('input:checked')",
        "document.querySelector('')",
        "document.body.outerHTML = 'x'",
        "document.getElementById('g').innerHTML = '<b>x</b>'",
        // Event handlers the engine does not run yet.
        "document.getElementById('b').onclick = {}",
        "document.body.onload = () => 1",
        "document.body.onerror",
        "document.getElementById('b').setAttribute('onclick', 'x()'); document.getElementById('b').click()",
        "document.getElementById('b').setAttribute('onclick', 'x()'); document.getElementById('b').onclick",
        "document.body.setAttribute('onload', 'x()'); window.onload",
        // Exceptions the window's listeners would hear.
        "window.addEventListener('error', () => {}); throw new Error('x')",
        "window.onerror = () => true; null.x",
        "onunhandledrejection = () => {}; Promise.reject(1)",
        "window.onerror = () => {}; const p = document.getElementById('b'); p.onclick = () => { throw 1; }; p.click()",
    ] {
        for reference in [false, true] {
            let mut page = Page::new(html, Limits::default(), reference).expect("a page");
            let (result, _) = page.run_script(script);
            let error = result.expect_err(script);
            assert_eq!(
                error.kind(),
                ErrorKind::Unsupported,
                "{script}: {}",
                error.message()
            );
            page.close().expect("the page closes");
        }
    }
}

#[test]
fn pages_free_everything_when_closed() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body><div id=a></div></body></html>";
    for reference in [false, true] {
        let mut page = Page::new(html, Limits::default(), reference).expect("a page");
        for script in [
            "const a = document.getElementById('a'); a.self = a; a.list = [a, document, document.body]; document.back = a;",
            "for (let i = 0; i < 50; i++) { const p = document.createElement('p'); p.textContent = i; p.owner = p; a.appendChild(p); }",
            "setTimeout(() => { a.later = a; }, 1e9);",
        ] {
            page.run_script(script).0.expect(script);
        }
        assert!(page.body_html().starts_with("<div id=\"a\"><p>0</p>"));
        page.close().expect("the page closes");
        assert_eq!(nav_js::live_objects(), 0, "reference: {reference}");
    }
}

/// A click from the embedder is trusted, and runs the listeners' microtasks.
#[test]
fn embedder_clicks_are_trusted() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body><button id=b>x</button></body></html>";
    for reference in [false, true] {
        let mut page = Page::new(html, Limits::default(), reference).expect("a page");
        page.run_script(
            "document.getElementById('b').addEventListener('click', (e) => { console.log('clicked', e.isTrusted, e.target.id); Promise.resolve().then(() => console.log('micro')); });",
        )
        .0
        .expect("adds");
        let (found, output) = page.click("#b");
        assert!(found.expect("dispatches"));
        assert_eq!(output, ["clicked true b", "micro"]);
        let (found, _) = page.click("#missing");
        assert!(!found.expect("looks"));
        page.close().expect("the page closes");
    }
}

/// Events are short-lived: their wrappers go when the scripts let go of
/// them, so that clicks do not pile up, and listeners go with the page.
#[test]
fn events_do_not_pile_up() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body><button id=b>x</button></body></html>";
    let limits = Limits {
        max_objects: 3_000,
        ..Limits::default()
    };
    for reference in [false, true] {
        let mut page = Page::new(html, limits, reference).expect("a page");
        let (result, _) = page.run_script(
            "const b = document.getElementById('b'); let n = 0; let last; b.addEventListener('click', (e) => { n++; last = e; b.self = b; }); for (let i = 0; i < 5000; i++) b.click(); [n, last.type]",
        );
        assert_eq!(
            result.expect("clicks").to_string(),
            "[5000, \"click\"]",
            "reference: {reference}"
        );
        page.close().expect("the page closes");
        assert_eq!(nav_js::live_objects(), 0, "reference: {reference}");
    }
}

/// The window is the global object: `window`, `self`, `globalThis` and
/// `this` at the top level, its members as globals, and the end of the
/// path of events.
#[test]
fn the_window_is_the_global_object() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body><button id=b>x</button></body></html>";
    for reference in [false, true] {
        let mut page = Page::new(html, Limits::default(), reference).expect("a page");
        let mut run = |script: &str| {
            let (result, output) = page.run_script(script);
            (
                result
                    .map(|value| value.to_string())
                    .unwrap_or_else(|error| format!("!! {}", error.message())),
                output,
            )
        };
        assert_eq!(
            run("[window === self, window === globalThis, window.window === window, window.document === document, this === window, window.top === window].join()").0,
            "\"true,true,true,true,true,true\""
        );
        assert_eq!(run("var gx = 1; window.gy = 2;").0, "2");
        assert_eq!(run("[window.gx, gy, typeof window.addEventListener, (function () { return this; })() === window].join()").0, "\"1,2,function,true\"");
        let (_, output) = run(
            "window.addEventListener('click', (e) => console.log('window', e.eventPhase, e.currentTarget === window, e.target.id)); document.getElementById('b').click();",
        );
        assert_eq!(output, ["window 3 true b"]);
        assert_eq!(run("[typeof performance.now(), performance.now() >= 0, window.performance === performance].join()").0, "\"number,true,true\"");
        assert!(run("performance.mark('x')").0.starts_with("!! "), "refused");
        assert!(run("window.location").0.starts_with("!! "), "refused");
        assert!(run("fetch").0.starts_with("!! "), "refused");
        // A global the engine lacks is refused on the window too, rather
        // than read as `undefined`.
        assert!(run("window.Proxy").0.starts_with("!! "), "refused");
        assert!(
            run("window.IntersectionObserver").0.starts_with("!! "),
            "refused"
        );
        assert_eq!(run("'Proxy' in window").0, "true");
        assert_eq!(run("typeof window.Symbol").0, "\"function\"");
        // What the browser keeps under well-known symbols is refused.
        for script in [
            "document.body[Symbol.toStringTag]",
            "window[Symbol.toStringTag]",
            "document[Symbol.unscopables]",
            "Symbol.toStringTag in document",
            "Object.getOwnPropertySymbols(Object.getPrototypeOf(document.body))",
        ] {
            assert!(run(script).0.starts_with("!! "), "{script} refused");
        }
        assert_eq!(run("document.body[Symbol('x')]").0, "undefined");
        page.close().expect("the page closes");
    }
}

/// The shape of `performance.timing`; `tests/data/gen-timing.js` generates
/// the table.
#[test]
fn performance_timing_has_the_shape_of_a_browsers() {
    let _turn = turn();
    check_table(include_str!("data/timing.tsv"), 11);
}

/// The values of `performance.timing` at each moment of the page's life,
/// on the realm's clock, which is virtual: the relations Chromium 156
/// keeps for an HTTP load, measured as `docs/compilation.md` (M6ac) tells.
#[test]
fn performance_timing_follows_the_life_of_the_page() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body><p>x</p></body></html>";
    // What a script reads: each moment of the page's life since the
    // navigation started, or 0; whether the fetch's phases are the
    // navigation's start and the unloading's 0; and whether `Date.now()`
    // is that start plus `performance.now()`, rounded down.
    let setup = "
        const names = ['domInteractive', 'domContentLoadedEventStart', 'domContentLoadedEventEnd', 'domComplete', 'loadEventStart', 'loadEventEnd'];
        const fetched = ['fetchStart', 'domainLookupStart', 'domainLookupEnd', 'connectStart', 'connectEnd', 'requestStart', 'responseStart', 'responseEnd', 'domLoading'];
        function snap(moment) {
            const t = performance.timing;
            const start = t.navigationStart;
            const life = names.map((n) => t[n] === 0 ? '0' : '+' + (t[n] - start)).join(' ');
            const fetch = fetched.every((n) => t[n] === start) && t.unloadEventStart === 0 && t.unloadEventEnd === 0;
            const clock = Date.now() === start + Math.floor(performance.now()) && Number.isInteger(start) && start > 1.7e12;
            console.log(moment, performance.now(), life, fetch, clock);
        }
        snap('parse');
        document.addEventListener('DOMContentLoaded', () => { snap('content'); Promise.resolve().then(() => snap('content microtask')); });
        window.addEventListener('load', () => { snap('load'); Promise.resolve().then(() => snap('load microtask')); setTimeout(() => snap('after load'), 0); });
        setTimeout(() => snap('timer'), 0);
    ";
    for reference in [false, true] {
        let mut page = Page::new(html, Limits::default(), reference).expect("a page");
        let mut lines = Vec::new();
        let (result, output) = page.run_script(setup);
        result.expect("the setup runs");
        lines.extend(output);
        let (result, output) = page.run_script("snap('second script')");
        result.expect("a script runs");
        lines.extend(output);
        for (result, output) in page.advance(2.5) {
            result.expect("the timer runs");
            lines.extend(output);
        }
        let (result, output) = page.fire_at_document("DOMContentLoaded", true, false);
        result.expect("DOMContentLoaded");
        lines.extend(output);
        page.advance(4.0);
        let (result, output) = page.fire_at_window("load");
        result.expect("load");
        lines.extend(output);
        for (result, output) in page.advance(1.0) {
            result.expect("the timer runs");
            lines.extend(output);
        }
        // Firing them again changes nothing.
        page.fire_at_document("DOMContentLoaded", true, false)
            .0
            .expect("DOMContentLoaded again");
        page.fire_at_window("load").0.expect("load again");
        let (result, output) = page.run_script("snap('later')");
        result.expect("a script runs");
        lines.extend(output);
        assert_eq!(
            lines,
            [
                "parse 0 0 0 0 0 0 0 true true",
                "second script 0 0 0 0 0 0 0 true true",
                "timer 0 0 0 0 0 0 0 true true",
                "content 2.5 +2 +2 0 0 0 0 true true",
                "content microtask 2.5 +2 +2 0 0 0 0 true true",
                "load 6.5 +2 +2 +2 +6 +6 0 true true",
                "load microtask 6.5 +2 +2 +2 +6 +6 0 true true",
                "after load 6.5 +2 +2 +2 +6 +6 +6 true true",
                "later 7.5 +2 +2 +2 +6 +6 +6 true true",
            ],
            "reference: {reference}"
        );
        page.close().expect("the page closes");
    }
    // Without `DOMContentLoaded`, `load` ends the parsing too.
    let mut page = Page::new(html, Limits::default(), false).expect("a page");
    page.advance(3.0);
    page.fire_at_window("load").0.expect("load");
    let (result, _) = page.run_script(
        "const t = performance.timing; ['domInteractive', 'domContentLoadedEventStart', 'domContentLoadedEventEnd', 'domComplete', 'loadEventStart', 'loadEventEnd'].map((n) => t[n] - t.navigationStart).join()",
    );
    assert_eq!(result.expect("reads").to_string(), "\"3,3,3,3,3,3\"");
    page.close().expect("the page closes");
}

/// What `performance.timing` cannot answer as Chromium would is refused:
/// the attributes whose value the page does not know, `toJSON`, which
/// reads them, the interface object, and its well-known symbols.
#[test]
fn performance_timing_refuses_what_the_page_does_not_know() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body></body></html>";
    for script in [
        "performance.timing.redirectStart",
        "performance.timing.redirectEnd",
        "performance.timing.secureConnectionStart",
        "performance.timing.toJSON()",
        "typeof performance.timing.toJSON",
        "JSON.stringify(performance.timing)",
        "const t = performance.timing; for (const k in t) t[k];",
        "typeof PerformanceTiming",
        "performance.timing instanceof PerformanceTiming",
        "performance.timing[Symbol.toStringTag]",
        "Object.getOwnPropertySymbols(Object.getPrototypeOf(performance.timing))",
        "performance.timeOrigin",
        "performance.navigation",
        "performance.getEntriesByType('navigation')",
    ] {
        for reference in [false, true] {
            let mut page = Page::new(html, Limits::default(), reference).expect("a page");
            let (result, _) = page.run_script(script);
            let error = result.expect_err(script);
            assert_eq!(
                error.kind(),
                ErrorKind::Unsupported,
                "{script}: {}",
                error.message()
            );
            page.close().expect("the page closes");
        }
    }
}
