// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Scripts that read and change a document, against a browser, Chromium:
//! `tests/data/gen-dom.js` generates the table. Every case runs in a page
//! of each interpreter, which must agree.

use std::sync::Mutex;

use nav_dom_js::{Brand, Navigator, Page, Response, Viewport, Visibility};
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

/// Runs a case of a table in a page `setup` gives what an embedder would.
fn run_with(
    body: &str,
    scripts: &[String],
    wait: f64,
    reference: bool,
    setup: fn(&mut Page),
) -> String {
    let html = format!("<!doctype html><html><head></head><body>{body}</body></html>");
    let mut page = Page::new(&html, Limits::default(), reference).expect("a page");
    setup(&mut page);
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
    check_table_with(table, minimum, |_| {});
}

/// Like [`check_table`], each page given what `setup` gives.
fn check_table_with(table: &str, minimum: usize, setup: fn(&mut Page)) {
    let mut failures = Vec::new();
    let mut count = 0;
    for line in table.lines().filter(|line| !line.is_empty()) {
        let mut columns = line.splitn(4, '\t');
        let body = json_string(columns.next().expect("body"));
        let scripts = json_strings(columns.next().expect("scripts"));
        let wait: f64 = columns.next().expect("wait").parse().expect("a number");
        let expected = json_string(columns.next().expect("expected"));
        let typed = run_with(&body, &scripts, wait, false, setup);
        let reference = run_with(&body, &scripts, wait, true, setup);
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

/// The interface objects of the document's classes, and what the objects
/// Nav makes say of themselves; `tests/data/gen-interfaces.js` generates
/// the table.
#[test]
fn interfaces_are_as_in_a_browser() {
    let _turn = turn();
    check_table(include_str!("data/interfaces.tsv"), 37);
}

/// `new Image(width, height)` and the element it makes;
/// `tests/data/gen-image.js` generates the table.
#[test]
fn images_are_made_as_in_a_browser() {
    let _turn = turn();
    check_table(include_str!("data/image.tsv"), 5);
}

/// What an image would fetch and fire is refused: Nav fetches no image for
/// a script and fires no `load` or `error` at an `img`, so `src`, the
/// listeners of those events, and what they would report are refused.
#[test]
fn what_images_would_load_is_refused() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body><img id=i src=a.png></body></html>";
    for script in [
        "new Image().src = 'a.png'",
        "new Image().src",
        "new Image().onload = () => 1",
        "new Image().onerror = () => 1",
        "new Image().addEventListener('load', () => 1)",
        "new Image().addEventListener('error', () => 1, {once: true})",
        "document.getElementById('i').onload = () => 1",
        "document.getElementById('i').addEventListener('load', () => 1)",
        "document.createElement('img').addEventListener('error', () => 1)",
        "new Image().complete",
        "new Image().naturalWidth",
        "new Image().decode()",
        "new Image().width",
        "new Image(3).height",
        "new Image().currentSrc",
        "new Image().srcset = 'a.png 1x'",
        "class X extends Image {} new X()",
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
    // What does not wait for the image is given: other events, and
    // removing a listener.
    for reference in [false, true] {
        let mut page = Page::new(html, Limits::default(), reference).expect("a page");
        let (result, _) = page.run_script(
            "const i = new Image(); const f = () => 1; i.addEventListener('click', f); i.removeEventListener('load', f); i.onload = null; [i.onload, typeof i.onclick].join()",
        );
        assert_eq!(result.expect("listens").to_string(), "\",object\"");
        page.close().expect("the page closes");
    }
}

/// What the interface objects cannot do exactly is refused: constructors
/// the engine does not have, subclasses, `var` and functions declared over
/// them, the window's globals the engine lacks, and the well-known symbols
/// besides the tags.
#[test]
fn what_interfaces_cannot_do_is_refused() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body><p id=p>x</p></body></html>";
    for script in [
        "new EventTarget()",
        "new Document()",
        "new UIEvent('x')",
        "new MouseEvent('click')",
        "new PointerEvent('click')",
        "class X extends HTMLElement {} new X()",
        "class X extends Node {} new X()",
        "class X extends Event {} new X('x')",
        "class X extends Text {} new X()",
        "var Text;",
        "function Comment() {}",
        "var HTMLDivElement = 1;",
        "Node[Symbol.hasInstance]",
        "Document.parseHTMLUnsafe",
        "Document.parseHTML('')",
        "HTMLScriptElement.supports('module')",
        "typeof SpeechSynthesis",
        "window.SpeechSynthesis",
        "SpeechSynthesis = 1",
        "window.alert",
        "typeof requestResize",
        "performance.interactionCount",
        "performance.onresourcetimingbufferfull",
        "document.childNodes",
        "document.createElement('div').align",
        "document.createElement('a').href",
        "document.createElement('img').src",
        "document.createEvent('MouseEvents').detail",
        "document.body.onload",
        "Object.getOwnPropertySymbols(Node.prototype)",
        "Object.getPrototypeOf(Window.prototype)[Symbol.unscopables]",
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
        max_objects: 9_000,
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
        assert!(run("window.ResizeObserver").0.starts_with("!! "), "refused");
        assert_eq!(run("'Proxy' in window").0, "true");
        assert_eq!(run("typeof window.Symbol").0, "\"function\"");
        // The tags of the prototypes are given; what else the browser
        // keeps under well-known symbols is refused.
        assert_eq!(
            run("[document.body[Symbol.toStringTag], window[Symbol.toStringTag], Symbol.toStringTag in document].join()").0,
            "\"HTMLBodyElement,Window,true\""
        );
        for script in [
            "document[Symbol.unscopables]",
            "document.body[Symbol.iterator]",
            "Object.getOwnPropertySymbols(Object.getPrototypeOf(document.body))",
            "Object.defineProperty(document.body, Symbol.toStringTag, {value: 'x'})",
            "document.body[Symbol.toStringTag] = 'x'",
            "delete HTMLElement.prototype[Symbol.toStringTag]",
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

/// `document.createElementNS` and what it makes; `tests/data/gen-create-element-ns.js`
/// generates the table.
#[test]
fn elements_are_made_in_namespaces_as_in_a_browser() {
    let _turn = turn();
    check_table(include_str!("data/create-element-ns.tsv"), 20);
}

/// `document.createEvent`, `initEvent` and `dispatchEvent`;
/// `tests/data/gen-create-event.js` generates the table.
#[test]
fn scripts_make_and_dispatch_events_as_in_a_browser() {
    let _turn = turn();
    check_table(include_str!("data/create-event.tsv"), 24);
}

/// The members of the interfaces one class stood in for, as Chromium 156
/// lists them in `tests/data/members.tsv` (`tests/data/gen-members.js`):
/// each is on the object, and is refused, but for the event handlers,
/// which read `null`. The members of the interfaces below `SVGElement` are
/// on the prototype of the interface that has them, since each SVG element
/// has its own interface: `tests/data/interfaces.tsv` checks each list.
#[test]
fn svg_mathml_and_mouse_events_have_chromiums_members() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body></body></html>";
    let table = include_str!("data/members.tsv");
    let mut count = 0;
    for line in table.lines().filter(|line| !line.is_empty()) {
        let (interface, members) = line.split_once('\t').expect("a tab");
        let object = match interface {
            "SVGElement" => "document.createElementNS('http://www.w3.org/2000/svg', 'g')",
            "SVGElement subclasses" => {
                "Object.getOwnPropertyNames(window).filter((n) => /^SVG.*Element$/.test(n))"
            }
            "MathMLElement" => {
                "document.createElementNS('http://www.w3.org/1998/Math/MathML', 'mi')"
            }
            "MouseEvent" | "UIEvent" => "document.createEvent('MouseEvents')",
            other => panic!("an unknown line {other}"),
        };
        for reference in [false, true] {
            let mut page = Page::new(html, Limits::default(), reference).expect("a page");
            page.run_script(&format!("var o = {object};"))
                .0
                .expect("makes the object");
            for name in members.split(' ') {
                if interface == "SVGElement subclasses" {
                    let (result, _) = page.run_script(&format!(
                        "var p = window[o.find((n) => Object.prototype.hasOwnProperty.call(window[n].prototype, '{name}'))].prototype; var d = Object.getOwnPropertyDescriptor(p, '{name}'); typeof d.value"
                    ));
                    // A constant is given; anything else is refused.
                    if result.expect("found").to_string() == "\"number\"" {
                        count += 1;
                        continue;
                    }
                    let (result, _) = page.run_script("d.get.call(p)");
                    let error = result.expect_err(name);
                    assert_eq!(error.kind(), ErrorKind::Unsupported, "{interface} {name}");
                    count += 1;
                    continue;
                }
                let (result, _) = page.run_script(&format!("'{name}' in o"));
                assert_eq!(
                    result.expect("in").to_string(),
                    "true",
                    "{interface} {name}"
                );
                let (result, _) = page.run_script(&format!("o.{name}"));
                if name.starts_with("on") && !matches!(name, "onbegin" | "onend" | "onrepeat") {
                    assert_eq!(
                        result.expect(name).to_string(),
                        "null",
                        "{interface} {name}"
                    );
                } else {
                    let error = result.expect_err(name);
                    assert_eq!(error.kind(), ErrorKind::Unsupported, "{interface} {name}");
                }
                count += 1;
            }
            page.close().expect("the page closes");
        }
    }
    assert_eq!(count, 2 * (115 + 253 + 112 + 25 + 6));
}

/// What `createElementNS`, `createEvent` and `dispatchEvent` would answer
/// with a `DOMException`, make with an interface the engine does not have,
/// or take beyond the names checked in Chromium, is refused; so are
/// selectors matched near an element outside HTML, which the engine's
/// selectors never match.
#[test]
fn what_namespaces_and_created_events_cannot_answer_is_refused() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body><p id=p>x</p><div id=d><svg id=s><g id=g></g></svg><i id=i></i></div></body></html>";
    let svg = "'http://www.w3.org/2000/svg'";
    let ns = |rest: &str| format!("document.createElementNS({rest})");
    let mut scripts = vec![
        // InvalidCharacterError, NamespaceError.
        ns(&format!("{svg}, ''")),
        ns(&format!("{svg}, '1a'")),
        ns(&format!("{svg}, 'a b'")),
        ns(&format!("{svg}, '-a'")),
        ns(&format!("{svg}, ':a'")),
        ns(&format!("{svg}, 'a:'")),
        ns("null, 'p:a'"),
        ns("'urn:x', 'xml:a'"),
        ns("'urn:x', 'xmlns'"),
        ns("'http://www.w3.org/2000/xmlns/', 'a'"),
        ns("null, 5"),
        // Valid, but with a prefix, or beyond the names checked.
        ns(&format!("{svg}, 'svg:rect'")),
        ns(&format!("{svg}, 'a:b:c'")),
        ns("'http://www.w3.org/XML/1998/namespace', 'xml:a'"),
        ns("'http://www.w3.org/2000/xmlns/', 'xmlns'"),
        ns(&format!("{svg}, 'a<b'")),
        ns(&format!("{svg}, '\u{e9}'")),
        ns(&format!("{svg}, '_a'")),
        // An HTML local name with uppercase, which selectors and styles
        // would take for its lowercase.
        ns("'http://www.w3.org/1999/xhtml', 'DIV'"),
        // Names the rendering engine finds by name alone, outside HTML.
        ns("null, 'body'"),
        ns(&format!("{svg}, 'img'")),
        ns(&format!("{svg}, 'BASE'")),
        ns("'urn:x', 'Body'"),
        ns("'http://www.w3.org/1998/Math/MathML', 'img'"),
        // Options: custom elements.
        ns("'http://www.w3.org/1999/xhtml', 'div', {is: 'x-y'}"),
        ns(&format!("{svg}, 'g', {{}}")),
        ns(&format!("{svg}, 'g', null")),
        // The members of SVG and MathML elements the engine lacks.
        format!("document.createElementNS({svg}, 'svg').className"),
        format!("document.createElementNS({svg}, 'svg').style"),
        format!("document.createElementNS({svg}, 'svg').createSVGRect()"),
        format!("document.createElementNS({svg}, 'svg').viewBox"),
        "document.getElementById('s').getBBox()".to_owned(),
        "document.getElementById('s').className".to_owned(),
        "document.createElementNS('http://www.w3.org/1998/Math/MathML', 'mi').focus()".to_owned(),
        // Interfaces the engine does not have.
        "typeof DOMException".to_owned(),
        // Selectors near an element outside HTML.
        "document.querySelector('svg')".to_owned(),
        "document.querySelector('g')".to_owned(),
        "document.querySelector('svg + i')".to_owned(),
        "document.querySelector('i:first-of-type')".to_owned(),
        "document.getElementById('d').querySelector('*')".to_owned(),
        "document.getElementById('s').matches('svg')".to_owned(),
        "document.getElementById('i').matches('svg ~ i')".to_owned(),
        "document.getElementById('g').matches('g')".to_owned(),
        "document.querySelector('[id=s]')".to_owned(),
        "document.getElementById('g').closest('div')".to_owned(),
        "document.querySelector('body:has(p)')".to_owned(),
        "document.querySelector('p:last-child')".to_owned(),
        "document.querySelector('p:empty')".to_owned(),
        format!(
            "const d = document.createElement('div'); d.appendChild({}); d.querySelector('b')",
            ns(&format!("{svg}, 'svg'"))
        ),
    ];
    // `createEvent`: interfaces the engine does not have, and NotSupportedError.
    for name in [
        "UIEvent",
        "UIEvents",
        "KeyboardEvent",
        "FocusEvent",
        "CompositionEvent",
        "TextEvent",
        "MessageEvent",
        "StorageEvent",
        "HashChangeEvent",
        "DragEvent",
        "TransitionEvent",
        "BeforeUnloadEvent",
        "DeviceMotionEvent",
        "DeviceOrientationEvent",
        "TouchEvent",
        "KeyEvents",
        "PointerEvent",
        "WheelEvent",
        "ErrorEvent",
        "Foo",
        "",
        " Event",
    ] {
        scripts.push(format!("document.createEvent('{name}')"));
    }
    scripts.extend(
        [
            // InvalidStateError: uninitialized, or being dispatched.
            "document.body.dispatchEvent(document.createEvent('Event'))",
            "window.dispatchEvent(document.createEvent('HTMLEvents'))",
            "const e = document.createEvent('Event'); e.initEvent('x'); document.body.addEventListener('x', () => document.body.dispatchEvent(e)); document.body.dispatchEvent(e)",
            // The members of mouse events, and of events, not written.
            "const e = document.createEvent('MouseEvents'); e.initMouseEvent('click')",
            "document.createEvent('MouseEvents').clientX",
            "document.createEvent('Event').composedPath()",
            "document.createEvent('Event').returnValue",
            // `performance` is an `EventTarget`, not a node.
            "performance.addEventListener('x', () => 1)",
            "const e = document.createEvent('Event'); e.initEvent('x'); performance.dispatchEvent(e)",
        ]
        .map(str::to_owned),
    );
    for script in &scripts {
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

/// An event's `timeStamp` is when it was made, on the realm's clock, as
/// `performance.now()` reads it, for the events scripts make and those the
/// page fires.
#[test]
fn events_are_stamped_with_the_realms_clock() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body><button id=b>x</button></body></html>";
    for reference in [false, true] {
        let mut page = Page::new(html, Limits::default(), reference).expect("a page");
        page.run_script(
            "var made = document.createEvent('Event'); document.getElementById('b').addEventListener('click', (e) => console.log('click', e.timeStamp, performance.now()));",
        )
        .0
        .expect("sets up");
        page.advance(2.5);
        let (result, output) = page.run_script(
            "const later = document.createEvent('MouseEvents'); document.getElementById('b').click(); [made.timeStamp, later.timeStamp, performance.now()].join()",
        );
        assert_eq!(result.expect("reads").to_string(), "\"0,2.5,2.5\"");
        assert_eq!(output, ["click 2.5 2.5"]);
        page.advance(1.0);
        let (found, output) = page.click("#b");
        assert!(found.expect("clicks"));
        assert_eq!(output, ["click 3.5 3.5"]);
        page.close().expect("the page closes");
    }
}

/// The events scripts make go when the scripts let go of them, dispatched
/// or not, and keep their wrapper while they live.
#[test]
fn created_events_do_not_pile_up() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body><button id=b>x</button></body></html>";
    let limits = Limits {
        max_objects: 9_000,
        ..Limits::default()
    };
    for reference in [false, true] {
        let mut page = Page::new(html, limits, reference).expect("a page");
        let (result, _) = page.run_script(
            "const b = document.getElementById('b'); let n = 0; let same = true; b.addEventListener('ping', (e) => { n++; e.seen = true; }); for (let i = 0; i < 5000; i++) { const e = document.createEvent('Event'); if (i % 2) { e.initEvent('ping'); e.mine = i; b.dispatchEvent(e); same = same && e.seen && e.mine === i; } } var kept = document.createEvent('Event'); [n, same]",
        );
        assert_eq!(
            result.expect("makes events").to_string(),
            "[2500, true]",
            "reference: {reference}"
        );
        page.close().expect("the page closes");
        assert_eq!(nav_js::live_objects(), 0, "reference: {reference}");
    }
}

/// An event the page fired is trusted until a script initializes it again
/// or dispatches it, as Chromium 156 does with a frame's `load` event.
#[test]
fn scripts_make_trusted_events_untrusted() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body></body></html>";
    for reference in [false, true] {
        let mut page = Page::new(html, Limits::default(), reference).expect("a page");
        page.run_script("var saved = []; window.addEventListener('load', (e) => saved.push(e));")
            .0
            .expect("listens");
        page.fire_at_window("load").0.expect("load");
        page.fire_at_window("load").0.expect("load again");
        let (result, output) = page.run_script(
            "const [a, b] = saved; const before = [a.isTrusted, b.isTrusted].join(); document.body.addEventListener('load', (ev) => console.log('in listener', ev.isTrusted, ev === a)); const r = document.body.dispatchEvent(a); b.initEvent('ping', true, true); [before, r, a.isTrusted, b.isTrusted, b.type, b.bubbles].join()",
        );
        assert_eq!(
            result.expect("reads").to_string(),
            "\"true,true,true,false,false,ping,true\"",
            "reference: {reference}"
        );
        assert_eq!(output, ["in listener false true"]);
        page.close().expect("the page closes");
    }
}

/// A viewport of `WIDTHxHEIGHT` CSS pixels, scrolled to the top, without
/// `devicePixelRatio`.
fn viewport(size: &str) -> Viewport {
    let (width, height) = size.split_once('x').expect("a size");
    Viewport {
        width: width.parse().expect("a width"),
        height: height.parse().expect("a height"),
        scroll_x: 0.0,
        scroll_y: 0.0,
        device_pixel_ratio: None,
    }
}

/// Runs the scripts of a case of `tests/data/viewport.tsv` in a page whose
/// viewport is `size`, then gives it the viewport `resize`, if any.
fn run_in_viewport(size: &str, scripts: &[String], resize: &str, reference: bool) -> String {
    let html = "<!doctype html><html><head></head><body></body></html>";
    let mut page = Page::new(html, Limits::default(), reference).expect("a page");
    let mut lines = Vec::new();
    let (result, output) = page.set_viewport(viewport(size));
    assert!(!result.expect("the first viewport"), "no resize at first");
    assert!(output.is_empty());
    for script in scripts {
        let (result, output) = page.run_script(script);
        record(&mut lines, &result, &output);
    }
    if resize != "-" {
        let (result, output) = page.set_viewport(viewport(resize));
        record(&mut lines, &result.map(|_| Value::Undefined), &output);
    }
    for (result, output) in page.advance(300.0) {
        record(&mut lines, &result, &output);
    }
    page.close().expect("the page closes");
    lines.join("\n")
}

/// The viewport on the window, its `[Replaceable]` members and `resize`;
/// `tests/data/gen-viewport.js` generates the table, each case in a frame
/// of the size it gives.
#[test]
fn the_window_gives_the_viewport_as_a_browser_does() {
    let _turn = turn();
    let mut failures = Vec::new();
    let mut count = 0;
    for line in include_str!("data/viewport.tsv")
        .lines()
        .filter(|line| !line.is_empty())
    {
        let mut columns = line.splitn(4, '\t');
        let size = columns.next().expect("size");
        let scripts = json_strings(columns.next().expect("scripts"));
        let resize = columns.next().expect("resize");
        let expected = json_string(columns.next().expect("expected"));
        let typed = run_in_viewport(size, &scripts, resize, false);
        let reference = run_in_viewport(size, &scripts, resize, true);
        assert_eq!(typed, reference, "typed vs reference\n{scripts:?}");
        if typed != expected {
            failures.push(format!(
                "{size} {scripts:?} {resize}\n  expected: {expected:?}\n  actual:   {typed:?}"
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
    assert!(count >= 16, "only {count} cases");
}

/// What the embedder gives is what the window reads: a scroll position,
/// the ratio of device pixels, a viewport that changes without listeners;
/// `resize` listeners may change the document, and the page says so.
#[test]
fn the_window_reads_what_the_embedder_gives() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body></body></html>";
    for reference in [false, true] {
        let mut page = Page::new(html, Limits::default(), reference).expect("a page");
        let given = Viewport {
            width: 1280.0,
            height: 720.0,
            scroll_x: 0.0,
            scroll_y: 312.5,
            device_pixel_ratio: Some(1.25),
        };
        assert!(!page.set_viewport(given).0.expect("gives"));
        let (result, _) = page.run_script(
            "[innerWidth, innerHeight, scrollX, scrollY, pageXOffset, pageYOffset, devicePixelRatio].join()",
        );
        assert_eq!(
            result.expect("reads").to_string(),
            "\"1280,720,0,312.5,0,312.5,1.25\""
        );
        // Scrolling is no resize.
        let scrolled = Viewport {
            scroll_y: 0.0,
            ..given
        };
        assert!(!page.set_viewport(scrolled).0.expect("scrolls"));
        // A resize nobody listens for changes nothing else.
        let wider = Viewport {
            width: 1500.0,
            ..scrolled
        };
        let (listened, output) = page.set_viewport(wider);
        assert!(!listened.expect("resizes"));
        assert!(output.is_empty());
        page.run_script("addEventListener('resize', () => { document.body.textContent = innerWidth + 'x' + innerHeight; });")
            .0
            .expect("listens");
        let taller = Viewport {
            height: 800.0,
            ..wider
        };
        assert!(page.set_viewport(taller).0.expect("resizes"));
        assert_eq!(page.body_html(), "1500x800");
        page.close().expect("the page closes");
    }
}

/// Without a viewport from the embedder, a size that is not a whole number
/// of CSS pixels, a ratio the embedder did not give, the members of the
/// window Nav has no value for, and what would declare or fix a
/// `[Replaceable]` member in a way the engine does not follow, are
/// refused.
#[test]
fn what_the_window_does_not_know_of_its_viewport_is_refused() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body></body></html>";
    let fractional = Viewport {
        width: 640.5,
        height: 480.25,
        scroll_x: 0.0,
        scroll_y: 0.0,
        device_pixel_ratio: None,
    };
    let cases: &[(Option<Viewport>, &str)] = &[
        (None, "innerWidth"),
        (None, "window.innerHeight"),
        (None, "scrollX"),
        (None, "scrollY"),
        (None, "pageXOffset"),
        (None, "pageYOffset"),
        (None, "devicePixelRatio"),
        (Some(fractional), "innerWidth"),
        (Some(fractional), "innerHeight"),
        (Some(viewport("300x200")), "devicePixelRatio"),
        (Some(viewport("300x200")), "outerWidth"),
        (Some(viewport("300x200")), "outerHeight"),
        (Some(viewport("300x200")), "screenX"),
        (Some(viewport("300x200")), "screenY"),
        (Some(viewport("300x200")), "screenLeft"),
        (Some(viewport("300x200")), "screenTop"),
        (Some(viewport("300x200")), "screen"),
        (Some(viewport("300x200")), "visualViewport"),
        (Some(viewport("300x200")), "typeof screen"),
        (Some(viewport("300x200")), "outerWidth = 5"),
        (Some(viewport("300x200")), "window.screen = 1"),
        // `var` and functions over a member of the window: Chromium keeps
        // the property, or replaces it with the function.
        (Some(viewport("300x200")), "var innerWidth;"),
        (Some(viewport("300x200")), "var scrollY = 5;"),
        (Some(viewport("300x200")), "function innerHeight() {}"),
        (Some(viewport("300x200")), "let devicePixelRatio = 2;"),
        // Redefining a member of the window.
        (
            Some(viewport("300x200")),
            "Object.defineProperty(window, 'innerWidth', { configurable: false })",
        ),
        // Read once deleted: Chromium throws a `ReferenceError`.
        (
            Some(viewport("300x200")),
            "delete window.innerWidth; innerWidth",
        ),
    ];
    for (given, script) in cases {
        for reference in [false, true] {
            let mut page = Page::new(html, Limits::default(), reference).expect("a page");
            if let Some(given) = given {
                page.set_viewport(*given).0.expect("gives the viewport");
            }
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

/// Between the listeners of an event the embedder fires, what Chromium
/// was not seen to do is refused: an exception from a listener that
/// queued microtasks (reported before or after them?), and an exception
/// or an unhandled rejection in those microtasks; a rejection with no
/// microtask queued is reported at the end, as before. A listener that throws
/// without queuing any is reported, and the next one runs.
#[test]
fn what_the_microtasks_between_listeners_would_throw_is_refused() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body></body></html>";
    for (script, refused) in [
        (
            "addEventListener('resize', () => { Promise.resolve().then(() => console.log('micro')); throw new Error('first'); }); addEventListener('resize', () => console.log('second'));",
            true,
        ),
        (
            "addEventListener('resize', () => { queueMicrotask(() => { throw new Error('micro'); }); }); addEventListener('resize', () => console.log('second'));",
            true,
        ),
        (
            "addEventListener('resize', () => { throw new Error('first'); }); addEventListener('resize', () => console.log('second'));",
            false,
        ),
    ] {
        for reference in [false, true] {
            let mut page = Page::new(html, Limits::default(), reference).expect("a page");
            page.set_viewport(viewport("300x200")).0.expect("gives");
            page.run_script(script).0.expect(script);
            let (result, output) = page.set_viewport(viewport("200x100"));
            if refused {
                let error = result.expect_err(script);
                assert_eq!(error.kind(), ErrorKind::Unsupported, "{script}");
            } else {
                assert!(result.expect(script));
                assert_eq!(output, ["Uncaught Error: first", "second"]);
            }
            page.close().expect("the page closes");
        }
    }
    // A member the script made non-configurable is not replaced.
    let mut page = Page::new(html, Limits::default(), false).expect("a page");
    page.set_viewport(viewport("300x200")).0.expect("gives");
    let (result, _) = page.run_script(
        "const set = Object.getOwnPropertyDescriptor(window, 'innerWidth').set; delete window.innerWidth; Object.defineProperty(window, 'innerWidth', { value: 1, configurable: false }); set.call(window, 5)",
    );
    let error = result.expect_err("refused");
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert!(
        error.message().contains("made non-configurable"),
        "{}",
        error.message()
    );
    page.close().expect("the page closes");
}

/// What a test gives a page before its scripts run, as an embedder would.
type Setup = fn(&mut Page);

/// The user agent the tests give: the shape of `nav-net`'s, whose own
/// value `nav-engine` passes and its tests check.
const USER_AGENT: &str = "Mozilla/5.0 (compatible; Nav/0.1.0)";

/// The brand the tests give: the shape of `nav-net`'s, whose own value
/// `nav-engine` passes and its tests check.
fn brand() -> Brand {
    Brand {
        name: "Nav".to_owned(),
        version: "0.1.0".to_owned(),
    }
}

/// Gives `page` what an embedder gives: visible, online, no cookies kept.
fn as_shown(page: &mut Page) {
    page.set_visibility(Visibility::Visible)
        .expect("gives the visibility");
    page.set_navigator(Navigator {
        user_agent: USER_AGENT.to_owned(),
        online: true,
        cookies: false,
        brand: Some(brand()),
    })
    .expect("describes the browser");
}

/// The visibility of a visible page; `tests/data/gen-visibility.js`
/// generates the table.
#[test]
fn the_document_gives_its_visibility_as_a_browser_does() {
    let _turn = turn();
    check_table_with(include_str!("data/visibility.tsv"), 6, as_shown);
}

/// `navigator` and the `Navigator` interface, their shape and the strings
/// HTML fixes; `tests/data/gen-navigator.js` generates the table. A row
/// reads `typeof navigator.platform`, which Nav gives only under Windows.
#[test]
#[cfg_attr(
    not(windows),
    ignore = "`navigator.platform` is refused outside Windows"
)]
fn the_navigator_has_the_shape_of_a_browsers() {
    let _turn = turn();
    check_table_with(include_str!("data/navigator.tsv"), 6, as_shown);
}

/// What the embedder gives is what the page reads: the user agent, from
/// which `appVersion` comes, whether it is online, whether it keeps
/// cookies, and a hidden page.
#[test]
fn the_navigator_and_the_visibility_read_what_the_embedder_gives() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body></body></html>";
    for reference in [false, true] {
        let mut page = Page::new(html, Limits::default(), reference).expect("a page");
        page.set_visibility(Visibility::Hidden).expect("hidden");
        page.set_navigator(Navigator {
            user_agent: "Mozilla/5.0 (X; Test/2)".to_owned(),
            online: false,
            cookies: true,
            brand: None,
        })
        .expect("describes the browser");
        let (result, _) = page.run_script(
            "[document.visibilityState, document.hidden, document.webkitVisibilityState, document.webkitHidden, navigator.userAgent, navigator.appVersion, navigator.onLine, navigator.cookieEnabled, navigator.webdriver, navigator.pdfViewerEnabled, navigator.doNotTrack, navigator.javaEnabled()].join('|')",
        );
        assert_eq!(
            result.expect("reads").to_string(),
            "\"hidden|true|hidden|true|Mozilla/5.0 (X; Test/2)|5.0 (X; Test/2)|false|true|false|false||false\""
        );
        // The same visibility again changes nothing; another is refused.
        page.set_visibility(Visibility::Hidden).expect("the same");
        let error = page
            .set_visibility(Visibility::Visible)
            .expect_err("a change");
        assert_eq!(error.kind(), ErrorKind::Unsupported);
        page.close().expect("the page closes");
    }
    // `platform` is Chromium's on Windows, refused elsewhere.
    let mut page = Page::new(html, Limits::default(), false).expect("a page");
    let (result, _) = page.run_script("navigator.platform");
    if cfg!(windows) {
        assert_eq!(result.expect("reads").to_string(), "\"Win32\"");
    } else {
        assert_eq!(result.expect_err("refused").kind(), ErrorKind::Unsupported);
    }
    page.close().expect("the page closes");
}

/// Without a visibility or a description of the browser from the
/// embedder, what depends on them is refused, and so is every member of
/// `Navigator` Nav has no honest value for, by name.
#[test]
fn what_the_navigator_and_the_visibility_do_not_know_is_refused() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body></body></html>";
    let bare: fn(&mut Page) = |_| {};
    let other_agent: fn(&mut Page) = |page| {
        page.set_navigator(Navigator {
            user_agent: "Nav/0.1.0".to_owned(),
            online: true,
            cookies: false,
            brand: None,
        })
        .expect("describes the browser");
    };
    let cases: &[(Setup, &str)] = &[
        (bare, "document.visibilityState"),
        (bare, "document.hidden"),
        (bare, "document.webkitVisibilityState"),
        (bare, "document.webkitHidden"),
        (bare, "navigator.userAgent"),
        (bare, "navigator.appVersion"),
        (bare, "navigator.onLine"),
        (bare, "navigator.cookieEnabled"),
        (other_agent, "navigator.appVersion"),
        (as_shown, "navigator.vendor"),
        (as_shown, "navigator.language"),
        (as_shown, "navigator.languages"),
        (as_shown, "navigator.hardwareConcurrency"),
        (as_shown, "navigator.deviceMemory"),
        (as_shown, "navigator.maxTouchPoints"),
        (as_shown, "navigator.userAgentData"),
        (as_shown, "navigator.plugins"),
        (as_shown, "navigator.mimeTypes"),
        (as_shown, "navigator.serviceWorker"),
        (as_shown, "navigator.clipboard"),
        (as_shown, "navigator.mediaDevices"),
        (as_shown, "navigator.geolocation"),
        (as_shown, "navigator.storage"),
        (as_shown, "navigator.permissions"),
        (as_shown, "navigator.connection"),
        (as_shown, "navigator.sendBeacon('/x')"),
        (as_shown, "navigator.vibrate(1)"),
        (as_shown, "navigator.getGamepads()"),
        (as_shown, "navigator.userActivation"),
        (as_shown, "navigator.scheduling"),
        (as_shown, "'vendor' in navigator && navigator.vendor"),
        (as_shown, "clientInformation"),
        (as_shown, "document.prerendering"),
        (as_shown, "document.wasDiscarded"),
    ];
    expect_refusals(html, cases);
}

/// Runs each script in a page `setup` prepares, in both interpreters, and
/// checks that the engine refuses it.
fn expect_refusals(html: &str, cases: &[(Setup, &str)]) {
    for (setup, script) in cases {
        for reference in [false, true] {
            let mut page = Page::new(html, Limits::default(), reference).expect("a page");
            setup(&mut page);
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

/// `trustedTypes`, its policies, the values they make, and the sinks that
/// take them, in a page without a policy that requires them;
/// `tests/data/gen-trusted-types.js` generates the table.
#[test]
fn trusted_types_are_as_in_a_browser() {
    let _turn = turn();
    check_table(include_str!("data/trusted-types.tsv"), 17);
}

/// Gives `page` the response of a page whose policy requires Trusted
/// Types, as YouTube's does.
fn requiring_trusted_types(page: &mut Page) {
    page.set_response(Response {
        url: None,
        security_policies: vec![
            "base-uri 'self'".to_owned(),
            "require-trusted-types-for 'script'".to_owned(),
        ],
    })
    .expect("gives the response");
}

/// What works in a page whose policy requires Trusted Types;
/// `tests/data/gen-trusted-types-required.js` generates the table, the
/// policy in a `<meta>` of the head where Nav's pages have it from the
/// response.
#[test]
fn trusted_types_work_where_a_policy_requires_them() {
    let _turn = turn();
    check_table_with(
        include_str!("data/trusted-types-required.tsv"),
        4,
        requiring_trusted_types,
    );
}

/// What Trusted Types would answer from tables Nav does not have, the
/// error Chromium rewrites, and what a policy that requires them or lists
/// their names would change, are refused.
#[test]
fn what_trusted_types_cannot_answer_is_refused() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body><div id=d></div></body></html>";
    let bare: Setup = |_| {};
    let required: Setup = requiring_trusted_types;
    let names: Setup = |page| {
        page.set_response(Response {
            url: None,
            security_policies: vec!["trusted-types a b, script-src 'none'".to_owned()],
        })
        .expect("gives the response");
    };
    // Directive names are ASCII case-insensitive.
    let capitalized: Setup = |page| {
        page.set_response(Response {
            url: None,
            security_policies: vec!["Require-Trusted-Types-For 'script'".to_owned()],
        })
        .expect("gives the response");
    };
    let policy = "const p = trustedTypes.createPolicy('p', {createHTML: (s) => s, createScript: (s) => s, createScriptURL: (s) => s}); const d = document.getElementById('d');";
    let cases: Vec<(Setup, String)> = vec![
        (bare, "trustedTypes.getAttributeType('script', 'src')".to_owned()),
        (bare, "trustedTypes.getPropertyType('div', 'innerHTML')".to_owned()),
        (bare, "trustedTypes.getTypeMapping()".to_owned()),
        (
            bare,
            "trustedTypes.createPolicy('p', {createHTML: () => ({toString() { throw new Error('x'); }})}).createHTML('')".to_owned(),
        ),
        (
            bare,
            "try { trustedTypes.createPolicy('p', {createHTML: () => ({toString() { return {}; }})}).createHTML(''); } catch (e) {}".to_owned(),
        ),
        (required, format!("{policy} d.innerHTML = '<b>x</b>'")),
        (required, format!("{policy} d.innerHTML = null")),
        (required, format!("{policy} d.innerHTML = p.createScript('x')")),
        (
            required,
            format!("{policy} trustedTypes.createPolicy('default', {{createHTML: (s) => s}}); d.innerHTML = 'x'"),
        ),
        (required, format!("{policy} d.setAttribute('onclick', 'go()')")),
        (required, format!("{policy} d.setAttribute('onclick', p.createHTML('go()'))")),
        (required, format!("{policy} d.setAttribute('onx', 'go()')")),
        (
            required,
            format!("{policy} document.createElement('script').setAttribute('src', '/a.js')"),
        ),
        (
            required,
            format!("{policy} document.createElement('iframe').setAttribute('srcdoc', p.createScript('x'))"),
        ),
        (
            required,
            format!("{policy} document.createElement('embed').setAttribute('src', '/e')"),
        ),
        (
            required,
            format!("{policy} document.createElement('object').setAttribute('data', '/o')"),
        ),
        (capitalized, format!("{policy} d.innerHTML = 'x'")),
        (names, "trustedTypes.createPolicy('a', {})".to_owned()),
        // A policy in a `<meta>` child of the head, there before the
        // scripts or put there by one, and kept once seen.
        (
            bare,
            format!("{policy} const m = document.createElement('meta'); m.setAttribute('http-equiv', 'Content-Security-Policy'); m.setAttribute('content', \"require-trusted-types-for 'script'\"); document.head.appendChild(m); d.innerHTML = 'x'"),
        ),
        (
            bare,
            format!("{policy} const m = document.createElement('meta'); m.setAttribute('http-equiv', 'content-security-policy'); m.setAttribute('content', 'trusted-types a'); document.head.appendChild(m); d.innerHTML = 'x'; document.head.removeChild(m); trustedTypes.createPolicy('b', {{}})"),
        ),
    ];
    let cases: Vec<(Setup, &str)> = cases
        .iter()
        .map(|(setup, script)| (*setup, script.as_str()))
        .collect();
    expect_refusals(html, &cases);
    // A policy of the document's own head, from the parser.
    let head = "<!doctype html><html><head><meta http-equiv=Content-Security-Policy content=\"require-trusted-types-for 'script'\"></head><body><div id=d></div></body></html>";
    expect_refusals(
        head,
        &[(bare, "document.getElementById('d').innerHTML = 'x'")],
    );
}

/// Values no script holds any more are forgotten, and the policies' kept
/// callbacks go with the page.
#[test]
fn trusted_values_do_not_pile_up() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body></body></html>";
    let limits = Limits {
        max_objects: 9_000,
        ..Limits::default()
    };
    for reference in [false, true] {
        let mut page = Page::new(html, limits, reference).expect("a page");
        let (result, _) = page.run_script(
            "const p = trustedTypes.createPolicy('p', {createHTML: (s) => s}); p.self = p; let last; for (let i = 0; i < 5000; i++) last = p.createHTML('x' + i); String(last) + String(trustedTypes.emptyHTML)",
        );
        assert_eq!(
            result.expect("runs").to_string(),
            "\"x4999\"",
            "reference: {reference}"
        );
        page.close().expect("the page closes");
        assert_eq!(nav_js::live_objects(), 0, "reference: {reference}");
    }
}

/// `CustomEvent`, `detail`, `initCustomEvent` and their dispatch;
/// `tests/data/gen-custom-event.js` generates the table.
#[test]
fn custom_events_are_as_in_a_browser() {
    let _turn = turn();
    check_table(include_str!("data/custom-event.tsv"), 11);
}

/// What `dispatchEvent` would throw a `DOMException` for is refused for
/// custom events too.
#[test]
fn what_custom_events_cannot_do_is_refused() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body></body></html>";
    let bare: Setup = |_| {};
    expect_refusals(
        html,
        &[
            (
                bare,
                "document.body.dispatchEvent(document.createEvent('CustomEvent'))",
            ),
            (
                bare,
                "const e = new CustomEvent('x'); document.body.addEventListener('x', () => document.body.dispatchEvent(e)); document.body.dispatchEvent(e)",
            ),
            (bare, "class C extends CustomEvent {} new C('x')"),
        ],
    );
}

/// The `detail` of an event goes with the event, even when it holds the
/// event: what the wrapper holds, the heap sees.
#[test]
fn custom_events_and_their_details_do_not_pile_up() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body><button id=b>x</button></body></html>";
    let limits = Limits {
        max_objects: 9_000,
        ..Limits::default()
    };
    for reference in [false, true] {
        let mut page = Page::new(html, limits, reference).expect("a page");
        let (result, _) = page.run_script(
            "const b = document.getElementById('b'); let n = 0; b.addEventListener('ping', (e) => { n += e.detail.i; }); for (let i = 0; i < 3000; i++) { const detail = {i: 1}; const e = i % 2 ? new CustomEvent('ping', {detail}) : document.createEvent('CustomEvent'); if (!(i % 2)) e.initCustomEvent('ping', false, false, detail); detail.event = e; b.dispatchEvent(e); } n",
        );
        assert_eq!(
            result.expect("makes events").to_string(),
            "3000",
            "reference: {reference}"
        );
        page.close().expect("the page closes");
        assert_eq!(nav_js::live_objects(), 0, "reference: {reference}");
    }
}

/// Gives `page` what an embedder gives, at the URL of the page the table
/// was made in: a secure context, on the loopback.
fn in_secure_context(page: &mut Page) {
    as_shown(page);
    page.set_response(Response {
        url: Some("http://localhost:8765/oracle/blank.html".to_owned()),
        security_policies: Vec::new(),
    })
    .expect("gives the response");
}

/// `navigator.userAgentData` and `NavigatorUAData`, their shape, the keys
/// they give and when the promise settles; `tests/data/gen-ua-data.js`
/// generates the table. Its rows read `platform`, `bitness` and `wow64`,
/// which Nav gives only on Windows, in a 64-bit build.
#[test]
#[cfg_attr(
    not(all(windows, target_pointer_width = "64")),
    ignore = "`platform`, `bitness` and `wow64` are refused off Windows and in a 32-bit build"
)]
fn the_user_agent_data_has_the_shape_of_a_browsers() {
    let _turn = turn();
    check_table_with(include_str!("data/ua-data.tsv"), 12, in_secure_context);
}

/// What the page reads is what the embedder gave: the brand's name, its
/// significant and full versions; the system Nav runs on, Windows.
#[test]
#[cfg_attr(
    not(windows),
    ignore = "`platform` and `model` are refused off Windows"
)]
fn the_user_agent_data_reads_what_the_embedder_gives() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body></body></html>";
    for reference in [false, true] {
        let mut page = Page::new(html, Limits::default(), reference).expect("a page");
        in_secure_context(&mut page);
        page.set_navigator(Navigator {
            user_agent: USER_AGENT.to_owned(),
            online: true,
            cookies: false,
            brand: Some(Brand {
                name: "Test".to_owned(),
                version: "12.3.4".to_owned(),
            }),
        })
        .expect("describes the browser");
        let (result, _) = page.run_script(
            "navigator.userAgentData.getHighEntropyValues(['uaFullVersion', 'fullVersionList', 'model']).then((v) => console.log(JSON.stringify(v))); JSON.stringify(navigator.userAgentData)",
        );
        let expected_platform = "Windows";
        assert_eq!(
            result.expect("reads").to_string(),
            format!(
                "\"{{\\\"brands\\\":[{{\\\"brand\\\":\\\"Test\\\",\\\"version\\\":\\\"12\\\"}}],\\\"mobile\\\":false,\\\"platform\\\":\\\"{expected_platform}\\\"}}\""
            ),
            "reference: {reference}"
        );
        let output: Vec<String> = page
            .advance(0.0)
            .into_iter()
            .flat_map(|(result, lines)| {
                result.expect("settles");
                lines
            })
            .collect();
        assert_eq!(
            output,
            [format!(
                "{{\"brands\":[{{\"brand\":\"Test\",\"version\":\"12\"}}],\"fullVersionList\":[{{\"brand\":\"Test\",\"version\":\"12.3.4\"}}],\"mobile\":false,\"model\":\"\",\"platform\":\"{expected_platform}\",\"uaFullVersion\":\"12.3.4\"}}"
            )],
            "reference: {reference}"
        );
        page.close().expect("the page closes");
    }
}

/// A page that is not a secure context has no `userAgentData`, as
/// Chromium 156 shows `http://example.com/`: the page takes the member
/// away when it learns its URL, before its scripts run.
#[test]
fn pages_that_are_not_secure_contexts_have_no_user_agent_data() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body></body></html>";
    for reference in [false, true] {
        let mut page = Page::new(html, Limits::default(), reference).expect("a page");
        as_shown(&mut page);
        page.set_response(Response {
            url: Some("http://example.com/".to_owned()),
            security_policies: Vec::new(),
        })
        .expect("gives the response");
        let (result, _) = page.run_script(
            "[isSecureContext, 'userAgentData' in navigator, 'userAgentData' in Navigator.prototype, typeof navigator.userAgentData, typeof NavigatorUAData].join('|')",
        );
        assert_eq!(
            result.expect("reads").to_string(),
            "\"false|false|false|undefined|function\"",
            "reference: {reference}"
        );
        page.close().expect("the page closes");
    }
}

/// What Nav cannot answer honestly, or cannot do as Chromium does, is
/// refused: changes to `brands`, a frozen array; the hints of the system's
/// version, of the device's form and, for an x86 build, of the processor;
/// what needs the page's URL or the browser's brand without them.
#[test]
fn what_the_user_agent_data_cannot_answer_is_refused() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body></body></html>";
    let secure: Setup = in_secure_context;
    let no_url: Setup = as_shown;
    let file: Setup = |page| {
        as_shown(page);
        page.set_response(Response {
            url: Some("file:///C:/page.html".to_owned()),
            security_policies: Vec::new(),
        })
        .expect("gives the response");
    };
    let no_brand: Setup = |page| {
        in_secure_context(page);
        page.set_navigator(Navigator {
            user_agent: USER_AGENT.to_owned(),
            online: true,
            cookies: false,
            brand: None,
        })
        .expect("describes the browser");
    };
    let mut cases: Vec<(Setup, &str)> = vec![
        (secure, "navigator.userAgentData.brands.push({})"),
        (secure, "navigator.userAgentData.brands.pop()"),
        (secure, "navigator.userAgentData.brands.sort()"),
        (secure, "navigator.userAgentData.brands[0] = 1"),
        (
            secure,
            "'use strict'; navigator.userAgentData.brands[0] = 1",
        ),
        (secure, "navigator.userAgentData.brands.extra = 1"),
        (secure, "delete navigator.userAgentData.brands[0]"),
        (secure, "Object.assign(navigator.userAgentData.brands, [1])"),
        (
            secure,
            "Object.getOwnPropertyDescriptor(navigator.userAgentData.brands, 0)",
        ),
        (secure, "Object.isFrozen(navigator.userAgentData.brands)"),
        (no_brand, "navigator.userAgentData.brands"),
        (
            secure,
            "navigator.userAgentData.getHighEntropyValues(['platformVersion'])",
        ),
        (
            secure,
            "navigator.userAgentData.getHighEntropyValues(['model', 'formFactors'])",
        ),
        (no_url, "navigator.userAgentData"),
        (no_url, "isSecureContext"),
        (file, "navigator.userAgentData"),
        (file, "isSecureContext"),
        (no_brand, "navigator.userAgentData.toJSON()"),
        (no_brand, "navigator.userAgentData.getHighEntropyValues([])"),
        (no_brand, "JSON.stringify(navigator.userAgentData)"),
        (
            secure,
            "navigator.userAgentData.getHighEntropyValues(['architecture'])",
        ),
    ];
    if cfg!(not(windows)) {
        cases.push((secure, "navigator.userAgentData.platform"));
        cases.push((
            secure,
            "navigator.userAgentData.getHighEntropyValues(['model'])",
        ));
    }
    expect_refusals(html, &cases);
}

/// Promises the page has yet to settle go with the page.
#[test]
fn unsettled_user_agent_data_goes_with_the_page() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body></body></html>";
    for reference in [false, true] {
        let mut page = Page::new(html, Limits::default(), reference).expect("a page");
        in_secure_context(&mut page);
        page.run_script(
            "for (let i = 0; i < 100; i++) navigator.userAgentData.getHighEntropyValues(['model']).then((v) => { v.self = v; });",
        )
        .0
        .expect("asks");
        page.close().expect("the page closes");
        assert_eq!(nav_js::live_objects(), 0, "reference: {reference}");
    }
}

/// `IntersectionObserver` and `IntersectionObserverEntry` as feature
/// detection sees them, the constructor's checks, and an observer that
/// observes nothing; `tests/data/gen-intersection-observer.js` generates
/// the table.
#[test]
fn intersection_observers_are_made_as_in_a_browser() {
    let _turn = turn();
    check_table(include_str!("data/intersection-observer.tsv"), 12);
}

/// Observing an element needs the layout, which scripts do not have yet;
/// the margins Nav does not parse, the options that throw a
/// `DOMException`, and the members of entries are refused.
#[test]
fn what_intersection_observers_cannot_do_is_refused() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body><p id=p></p></body></html>";
    let bare: Setup = |_| {};
    let io = |options: &str| format!("new IntersectionObserver(() => 0, {options})");
    let mut cases: Vec<String> = vec![
        "new IntersectionObserver(() => 0).observe(document.getElementById('p'))".to_owned(),
        "new IntersectionObserver(() => 0).observe(document.createElement('div'))".to_owned(),
        io("{trackVisibility: true}"),
        io("{trackVisibility: true, delay: 99.9}"),
        io("{delay: 2 ** 60}"),
        io("{rootMargin: Symbol('s')}"),
        "Object.getOwnPropertyDescriptor(IntersectionObserverEntry.prototype, 'intersectionRatio').get.call({})".to_owned(),
        "Object.getOwnPropertyDescriptor(IntersectionObserverEntry.prototype, 'isIntersecting').get.call({})".to_owned(),
    ];
    for margin in [
        "1e2px",
        "0",
        "10 px",
        "10em",
        "auto",
        "1px 2px 3px 4px 5px",
        "1.234px",
        "65536.5px",
        "16777216px",
        "12.34567%",
        "0.00001%",
        "-0%",
        "calc(1px)",
        "10px,20px",
    ] {
        cases.push(io(&format!("{{rootMargin: '{margin}'}}")));
        cases.push(io(&format!("{{scrollMargin: '{margin}'}}")));
    }
    let cases: Vec<(Setup, &str)> = cases.iter().map(|script| (bare, script.as_str())).collect();
    expect_refusals(html, &cases);
}

/// Observers go when the scripts let go of them, their roots kept no
/// longer.
#[test]
fn intersection_observers_do_not_pile_up() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body><p id=p></p></body></html>";
    let limits = Limits {
        max_objects: 9_000,
        ..Limits::default()
    };
    for reference in [false, true] {
        let mut page = Page::new(html, limits, reference).expect("a page");
        let (result, _) = page.run_script(
            "const p = document.getElementById('p'); let n = 0; for (let i = 0; i < 3000; i++) { const io = new IntersectionObserver(() => io, {root: p, threshold: [0.5, 0]}); io.self = io; n += io.thresholds.length; } n",
        );
        assert_eq!(
            result.expect("makes observers").to_string(),
            "6000",
            "reference: {reference}"
        );
        page.close().expect("the page closes");
        assert_eq!(nav_js::live_objects(), 0, "reference: {reference}");
    }
}

/// `Blob` of strings and blobs, its options, `size`, `type`, `slice` and
/// `text()`; `tests/data/gen-blob.js` generates the table, under Windows,
/// whose line ending `endings: 'native'` gives.
#[test]
#[cfg_attr(not(windows), ignore = "`endings: 'native'` is refused off Windows")]
fn blobs_are_as_in_a_browser() {
    let _turn = turn();
    check_table(include_str!("data/blob.tsv"), 12);
}

/// The promise of `text()` settles in a task queued once the current task
/// ends: after the tasks it queued, timers of no delay included (Chromium
/// reads a blob in another process, which answers after them), whether
/// the current task is a script or a timer; a timer with a delay comes
/// after, the read taking no time on Nav's clock.
#[test]
fn blob_texts_settle_once_the_task_ends() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body></body></html>";
    for reference in [false, true] {
        let mut page = Page::new(html, Limits::default(), reference).expect("a page");
        let (result, _) = page.run_script(
            "var log = []; setTimeout(() => log.push('t0 before'), 0); new Blob(['a']).text().then((t) => log.push('text ' + t)); setTimeout(() => { log.push('t0 after'); new Blob(['b']).text().then((t) => log.push('text ' + t)); setTimeout(() => log.push('t0 nested'), 0); }, 0); setTimeout(() => log.push('t1'), 1); Promise.resolve().then(() => log.push('micro'));",
        );
        result.expect("runs");
        page.advance(10.0);
        let (result, _) = page.run_script("log.join(' | ')");
        assert_eq!(
            result.expect("reads").to_string(),
            "\"micro | t0 before | t0 after | text a | t0 nested | text b | t1\"",
            "reference: {reference}"
        );
        page.close().expect("the page closes");
    }
}

/// Parts that are buffers or typed arrays need them in nav-js, which has
/// none; the members that give bytes or streams are refused.
#[test]
fn what_blobs_cannot_do_is_refused() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body></body></html>";
    let bare: Setup = |_| {};
    expect_refusals(
        html,
        &[
            (bare, "new Blob([new Uint8Array([1, 2])])"),
            (bare, "new Blob([new ArrayBuffer(2)])"),
            (bare, "new Blob(['x']).arrayBuffer()"),
            (bare, "new Blob(['x']).bytes()"),
            (bare, "new Blob(['x']).stream()"),
            (bare, "new Blob(['x']).textStream()"),
            (bare, "new Blob(['x'], {endings: Symbol('s')})"),
            (bare, "new Blob(['x']).slice(Symbol('s'))"),
            (bare, "new Blob(['x']).slice(0, 1, Symbol('s'))"),
        ],
    );
}

/// Blobs go when the scripts let go of them, and their pending texts with
/// the page.
#[test]
fn blobs_do_not_pile_up() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body></body></html>";
    let limits = Limits {
        max_objects: 9_000,
        ..Limits::default()
    };
    for reference in [false, true] {
        let mut page = Page::new(html, limits, reference).expect("a page");
        let (result, _) = page.run_script(
            "let n = 0; let b = new Blob(['start']); for (let i = 0; i < 3000; i++) { b = new Blob([b.slice(1), 'x']); b.self = b; n += b.size; } b.text().then((t) => { b.t = t; }); n",
        );
        assert_eq!(
            result.expect("makes blobs").to_string(),
            "15000",
            "reference: {reference}"
        );
        page.close().expect("the page closes");
        assert_eq!(nav_js::live_objects(), 0, "reference: {reference}");
    }
}

/// Gives `page` the URL of the page the table was made in, whose origin
/// its messages carry.
fn at_the_oracles_url(page: &mut Page) {
    page.set_response(Response {
        url: Some("http://localhost:8765/oracle/blank.html".to_owned()),
        security_policies: Vec::new(),
    })
    .expect("gives the response");
}

/// `postMessage` to the same window, the `MessageEvent` it delivers, its
/// target origins and options, and its order among timers;
/// `tests/data/gen-post-message.js` generates the table.
#[test]
fn messages_are_posted_as_in_a_browser() {
    let _turn = turn();
    check_table_with(
        include_str!("data/post-message.tsv"),
        12,
        at_the_oracles_url,
    );
}

/// What the structured clone would copy with getters or reject with a
/// `DOMException`, the target origins that throw one or are opaque,
/// transfers and user activation, and a page that does not know its
/// origin, are refused.
#[test]
fn what_messages_cannot_carry_is_refused() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body></body></html>";
    let known: Setup = at_the_oracles_url;
    let bare: Setup = |_| {};
    let file: Setup = |page| {
        page.set_response(Response {
            url: Some("file:///C:/page.html".to_owned()),
            security_policies: Vec::new(),
        })
        .expect("gives the response");
    };
    expect_refusals(
        html,
        &[
            (known, "postMessage({a: 1}, '*')"),
            (known, "postMessage([1], '*')"),
            (known, "postMessage(() => 0, '*')"),
            (known, "postMessage(Symbol('s'), '*')"),
            (known, "postMessage(document.body, '*')"),
            (known, "postMessage(new Blob(['x']), '*')"),
            (known, "postMessage('x', 'bad')"),
            (known, "postMessage('x', '')"),
            (known, "postMessage('x', 5)"),
            (known, "postMessage('x', 'http://localhost:8765:80')"),
            (known, "postMessage('x', 'data:text/plain,a')"),
            (known, "postMessage('x', 'file://')"),
            (known, "postMessage('x', 'http://é.example')"),
            (known, "postMessage('x', '*', [{}])"),
            (known, "postMessage('x', {transfer: [{}]})"),
            (known, "postMessage('x', {transfer: [5]})"),
            (known, "postMessage('x', {includeUserActivation: true})"),
            (known, "new MessageEvent('message')"),
            (known, "document.createEvent('MessageEvent')"),
            (bare, "postMessage('x', '*')"),
            (file, "postMessage('x', '*')"),
        ],
    );
    // A refusal inside the task of a message comes with that task.
    let mut page = Page::new(html, Limits::default(), false).expect("a page");
    at_the_oracles_url(&mut page);
    page.run_script(
        "addEventListener('message', (e) => e.initMessageEvent('x')); postMessage('x', '*')",
    )
    .0
    .expect("posts");
    let tasks = page.advance(0.0);
    assert_eq!(tasks.len(), 1);
    assert_eq!(
        tasks[0].0.as_ref().expect_err("refused").kind(),
        ErrorKind::Unsupported
    );
    page.close().expect("the page closes");
}

/// A page whose messages post each other without end, at one instant of
/// its clock, does not keep the embedder waiting: past a bound, moving the
/// clock stops with a limit error, and the page stays usable.
#[test]
fn messages_without_end_are_bounded() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body></body></html>";
    let mut page = Page::new(html, Limits::default(), false).expect("a page");
    at_the_oracles_url(&mut page);
    page.run_script(
        "var n = 0; addEventListener('message', () => { n++; postMessage('', '*'); }); postMessage('', '*');",
    )
    .0
    .expect("posts");
    let tasks = page.advance(0.0);
    let (last, _) = tasks.last().expect("tasks ran");
    assert_eq!(last.as_ref().expect_err("bounded").kind(), ErrorKind::Limit);
    let (result, _) = page.run_script("n");
    assert_eq!(result.expect("reads").to_string(), "10000");
    page.close().expect("the page closes");
}

/// Messages and their events go with the page, and a message's data with
/// its event.
#[test]
fn messages_do_not_pile_up() {
    let _turn = turn();
    let html = "<!doctype html><html><head></head><body></body></html>";
    let limits = Limits {
        max_objects: 9_000,
        ..Limits::default()
    };
    for reference in [false, true] {
        let mut page = Page::new(html, limits, reference).expect("a page");
        at_the_oracles_url(&mut page);
        let (result, _) = page.run_script(
            "var n = 0; addEventListener('message', (e) => { n += e.data.length; e.self = e; e.ports.slice().e = e; if (n < 3000) postMessage('x', '*'); }); postMessage('x', '*'); for (let i = 0; i < 100; i++) postMessage('never read', 'http://other.example');",
        );
        result.expect("posts");
        page.advance(0.0);
        let (result, _) = page.run_script("n");
        assert_eq!(
            result.expect("reads").to_string(),
            "3000",
            "reference: {reference}"
        );
        page.run_script("postMessage('left in the queue', '*')")
            .0
            .expect("posts");
        page.close().expect("the page closes");
        assert_eq!(nav_js::live_objects(), 0, "reference: {reference}");
    }
}
