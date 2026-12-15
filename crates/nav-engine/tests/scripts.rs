// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Pages that run their scripts, with the `scripts` feature.

#![cfg(feature = "scripts")]

use std::sync::{Arc, Mutex};

use nav_engine::{
    Display, Document, NodeData, NodeId, NotRun, Page, PageLoader, ScriptErrorKind, ScriptObserver,
    ScriptOutcome, ScriptRecord, ScriptTask, Url, Viewport, Visibility, file_url,
};

/// Serves `response`, raw, to one request on the loopback interface.
fn serve_once(response: String) -> Url {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let address = listener.local_addr().expect("local address");
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
        let mut line = String::new();
        while reader.read_line(&mut line).is_ok() && line.trim_end() != "" {
            line.clear();
        }
        let _ = stream.write_all(response.as_bytes());
    });
    Url::parse(&format!("http://{address}/page")).expect("server URL")
}

fn load(html: &str) -> Page {
    PageLoader::offline()
        .with_scripts(true)
        .load_html(Url::parse("about:blank").expect("a URL"), html)
}

/// The element whose `id` is `id`.
fn by_id(document: &Document, id: &str) -> NodeId {
    let mut stack = vec![document.root()];
    while let Some(node) = stack.pop() {
        if let Some(NodeData::Element(element)) = document.node(node).map(|node| node.data())
            && element.attribute("id") == Some(id)
        {
            return node;
        }
        stack.extend(document.children(node));
    }
    panic!("no element #{id}");
}

fn text(document: &Document, node: NodeId) -> String {
    let mut out = String::new();
    let mut stack = vec![node];
    while let Some(current) = stack.pop() {
        if let Some(NodeData::Text(data)) = document.node(current).map(|node| node.data()) {
            out.push_str(data);
        }
        let mut children: Vec<NodeId> = document.children(current).collect();
        children.reverse();
        stack.extend(children);
    }
    out
}

#[test]
fn scripts_change_the_document_before_it_is_styled() {
    let page = load(
        "<style>.hidden { display: none }</style><p id=p>old</p><p id=q>shown</p>\
         <script>document.getElementById('p').textContent = 'new'; document.getElementById('q').className = 'hidden'; console.log('ran');</script>",
    );
    let document = page.document();
    assert_eq!(text(document, by_id(document, "p")), "new");
    let q = by_id(document, "q");
    assert_eq!(page.style(q).expect("styled").display, Display::None);
    assert_eq!(page.script_output(), ["ran"]);
}

#[test]
fn scripts_run_in_order_with_their_sources() {
    let dir = std::env::temp_dir().join(format!("nav-engine-scripts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    std::fs::write(
        dir.join("app.js"),
        "log.push('external'); document.getElementById('out').textContent = log.join();",
    )
    .expect("written");
    let html = "<div id=out></div><script>const log = ['inline'];</script><script src=app.js></script>\
                <script type=module>log.push('module');</script><script nomodule>log.push('nomodule');</script>\
                <script type=text/template>log.push('template');</script>";
    std::fs::write(dir.join("page.html"), html).expect("written");
    let url = file_url(dir.join("page.html")).expect("a URL");
    let page = PageLoader::offline()
        .with_scripts(true)
        .load(&url)
        .expect("loads");
    let document = page.document();
    assert_eq!(text(document, by_id(document, "out")), "inline,external");
    assert_eq!(
        page.script_output(),
        ["nav-js: script skipped: module scripts are not supported yet"]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn content_loaded_timers_and_errors() {
    let page = load(
        "<p id=p></p>\
         <script>const p = document.getElementById('p'); document.addEventListener('DOMContentLoaded', () => { p.textContent += 'loaded;'; }); setTimeout(() => { p.textContent += 'timer;'; }, 0); setTimeout(() => { p.textContent += 'late;'; }, 1000);</script>\
         <script>throw new Error('broken');</script>\
         <script>p.textContent += 'after;';</script>",
    );
    let document = page.document();
    assert_eq!(text(document, by_id(document, "p")), "after;loaded;timer;");
    assert_eq!(page.script_output(), ["Uncaught Error: broken"]);
}

#[test]
fn clicks_run_listeners_and_restyle() {
    let mut page = load(
        "<style>.on { display: none }</style><button id=b>0</button><p id=p>shown</p>\
         <script>let n = 0; document.getElementById('b').addEventListener('click', (e) => { n++; e.target.textContent = n; document.getElementById('p').className = 'on'; console.log('click', e.isTrusted); });</script>",
    );
    let b = by_id(page.document(), "b");
    let p = by_id(page.document(), "p");
    assert_eq!(page.style(p).expect("styled").display, Display::Block);
    assert!(page.click(b));
    assert!(page.click(b));
    let document = page.document();
    assert_eq!(text(document, b), "2");
    assert_eq!(page.style(p).expect("styled").display, Display::None);
    assert_eq!(page.script_output(), ["click true", "click true"]);
}

#[test]
fn scripts_stay_off_by_default() {
    let page = PageLoader::offline().load_html(
        Url::parse("about:blank").expect("a URL"),
        "<p id=p>old</p><script>document.getElementById('p').textContent = 'new';</script>",
    );
    let document = page.document();
    assert_eq!(text(document, by_id(document, "p")), "old");
    assert!(page.script_output().is_empty());
}

#[test]
fn scripts_see_the_viewport_the_embedder_gives() {
    let viewport = Viewport {
        width: 800.0,
        height: 600.0,
        scroll_x: 0.0,
        scroll_y: 0.0,
        device_pixel_ratio: Some(1.0),
    };
    let html = "<style>.wide { display: none }</style><p id=p></p>\
         <script>const p = document.getElementById('p'); p.textContent = innerWidth + 'x' + innerHeight + '@' + devicePixelRatio; addEventListener('resize', () => { p.textContent = innerWidth + 'x' + innerHeight; p.className = innerWidth > 1000 ? 'wide' : ''; });</script>";
    let mut page = PageLoader::offline()
        .with_scripts(true)
        .with_viewport(viewport)
        .load_html(Url::parse("about:blank").expect("a URL"), html);
    let p = by_id(page.document(), "p");
    assert_eq!(text(page.document(), p), "800x600@1");
    assert!(page.script_output().is_empty());
    // Scrolling fires nothing.
    assert!(!page.set_viewport(Viewport {
        scroll_y: 40.0,
        ..viewport
    }));
    // A resize runs the listeners, and the page is styled again.
    assert!(page.set_viewport(Viewport {
        width: 1200.0,
        ..viewport
    }));
    assert_eq!(text(page.document(), p), "1200x600");
    assert_eq!(page.style(p).expect("styled").display, Display::None);
    // Without a viewport, the window refuses its size.
    let page = load("<script>innerWidth</script>");
    assert_eq!(
        page.script_output(),
        [
            "nav-js: Unsupported: `innerWidth` of `Window` is not supported yet: the embedder gave the page no viewport"
        ]
    );
}

#[test]
fn scripts_see_the_user_agent_sent_and_the_visibility_given() {
    let html = "<p id=p></p><script>document.getElementById('p').textContent = [navigator.userAgent, navigator.appVersion, navigator.onLine, navigator.cookieEnabled, document.visibilityState].join('|');</script>";
    let url = Url::parse("about:blank").expect("a URL");
    let page = PageLoader::offline()
        .with_scripts(true)
        .with_visibility(Visibility::Visible)
        .load_html(url.clone(), html);
    let agent = nav_net::USER_AGENT;
    let version = agent.strip_prefix("Mozilla/").expect("a Mozilla/ prefix");
    assert_eq!(
        text(page.document(), by_id(page.document(), "p")),
        format!("{agent}|{version}|false|false|visible")
    );
    assert!(page.script_output().is_empty());
    // An online loader is online; nothing is fetched here.
    let page = PageLoader::new().with_scripts(true).load_html(
        url,
        "<p id=p></p><script>document.getElementById('p').textContent = navigator.onLine;</script>",
    );
    assert_eq!(text(page.document(), by_id(page.document(), "p")), "true");
    // Without a visibility from the embedder, the document refuses it.
    let page = load("<script>document.hidden</script>");
    assert_eq!(
        page.script_output(),
        [
            "nav-js: Unsupported: `hidden` of `Document` is not supported yet: the embedder gave the page no visibility"
        ]
    );
}

/// The page hears the `Content-Security-Policy` its response came with:
/// Nav enforces none, so what one requiring Trusted Types would change is
/// refused, and nothing changes without one.
#[test]
fn scripts_see_the_security_policies_of_the_response() {
    let body = "<p id=p></p><script>document.getElementById('p').innerHTML = '<b>x</b>'; console.log('set');</script>";
    let response = |headers: &str| {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    };
    let loader = PageLoader::new().with_scripts(true);
    let page = loader
        .load(&serve_once(response(
            "Content-Security-Policy: base-uri 'self'\r\n",
        )))
        .expect("loads");
    assert_eq!(page.script_output(), ["set"]);
    for header in [
        "Content-Security-Policy: base-uri 'self'\r\nContent-Security-Policy: require-trusted-types-for 'script'\r\n",
        "Content-Security-Policy-Report-Only: require-trusted-types-for 'script'\r\n",
    ] {
        let page = loader.load(&serve_once(response(header))).expect("loads");
        assert_eq!(
            page.script_output(),
            [
                "nav-js: Unsupported: setting `innerHTML` with anything but a `TrustedHTML`, in a page whose Content-Security-Policy requires Trusted Types, is not supported yet"
            ],
            "{header}"
        );
    }
}

/// The page knows its URL, which makes a page of the loopback a secure
/// context, and `navigator.userAgentData` names the browser as the
/// `User-Agent` header does.
#[test]
fn scripts_see_their_url_and_the_brand() {
    let body = "<script>console.log(isSecureContext, JSON.stringify(navigator.userAgentData.toJSON().brands)); navigator.userAgentData.getHighEntropyValues(['uaFullVersion']).then((v) => console.log(v.uaFullVersion));</script>";
    let page = PageLoader::new()
        .with_scripts(true)
        .load(&serve_once(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )))
        .expect("loads");
    let major = nav_net::VERSION.split('.').next().expect("a version");
    assert_eq!(
        page.script_output(),
        [
            format!(
                "true [{{\"brand\":\"{}\",\"version\":\"{major}\"}}]",
                nav_net::BRAND
            ),
            nav_net::VERSION.to_owned()
        ]
    );
    // A page without an authority does not know whether it is secure.
    let page = load("<script>isSecureContext</script>");
    assert_eq!(
        page.script_output(),
        [
            "nav-js: Unsupported: `isSecureContext` of the window is not supported yet: the embedder gave no URL, or one whose answer is not checked"
        ]
    );
}

/// The page keeps what became of each `<script>` element, data blocks and
/// skipped scripts included, then of the events and timers after them;
/// an observer hears each start before its outcome.
#[test]
fn records_what_became_of_each_script() {
    let heard: Arc<Mutex<Vec<ScriptRecord>>> = Arc::default();
    let observer: ScriptObserver = {
        let heard = Arc::clone(&heard);
        Arc::new(move |record: &ScriptRecord| {
            heard.lock().expect("not poisoned").push(record.clone());
        })
    };
    let page = PageLoader::offline()
        .with_scripts(true)
        .with_script_observer(observer)
        .load_html(
            Url::parse("about:blank").expect("a URL"),
            "<script>var a = 1;</script><script>function* g() {}</script>\
             <script type=application/ld+json>{}</script><script nomodule>a = 2;</script>\
             <script type=module>a = 3;</script><script src='nowhere:x'></script>\
             <script>throw new Error('x');</script>\
             <script>addEventListener('load', () => { null.y; });</script>",
        );
    let element = |index: usize, src: Option<&str>, bytes: Option<usize>| ScriptTask::Element {
        index,
        src: src.map(str::to_owned),
        bytes,
    };
    let records = page.script_records();
    let failed = |record: &ScriptRecord| match &record.outcome {
        ScriptOutcome::Failed(error) => (error.kind(), error.message().to_owned()),
        outcome => panic!("not a failure: {outcome:?}"),
    };
    assert_eq!(records.len(), 12, "{records:#?}");
    assert_eq!(
        records[0],
        ScriptRecord {
            task: element(0, None, Some(10)),
            outcome: ScriptOutcome::Ran
        }
    );
    assert_eq!(records[1].task, element(1, None, Some(16)));
    assert_eq!(
        failed(&records[1]),
        (
            ScriptErrorKind::Unsupported,
            "generator functions are not supported".to_owned()
        )
    );
    assert_eq!(
        records[2].outcome,
        ScriptOutcome::NotRun(NotRun::DataBlock("application/ld+json".to_owned()))
    );
    assert_eq!(records[3].outcome, ScriptOutcome::NotRun(NotRun::NoModule));
    assert_eq!(records[4].outcome, ScriptOutcome::NotRun(NotRun::Module));
    assert_eq!(records[5].task, element(5, Some("nowhere:x"), None));
    assert!(matches!(
        records[5].outcome,
        ScriptOutcome::NotRun(NotRun::Fetch(_))
    ));
    assert_eq!(
        failed(&records[6]),
        (ScriptErrorKind::Uncaught, "Error: x".to_owned())
    );
    assert_eq!(records[7].outcome, ScriptOutcome::Ran);
    assert_eq!(
        records[8],
        ScriptRecord {
            task: ScriptTask::Event("DOMContentLoaded"),
            outcome: ScriptOutcome::Ran
        }
    );
    // The exception of a listener is reported, and `load` goes on.
    assert_eq!(
        records[9..11],
        [
            ScriptRecord {
                task: ScriptTask::Event("load"),
                outcome: ScriptOutcome::Reported(
                    "TypeError: Cannot read properties of null (reading 'y')".to_owned()
                )
            },
            ScriptRecord {
                task: ScriptTask::Event("load"),
                outcome: ScriptOutcome::Ran
            }
        ]
    );
    assert_eq!(
        records[11],
        ScriptRecord {
            task: ScriptTask::Timers,
            outcome: ScriptOutcome::Ran
        }
    );
    // The observer heard the same records, each task that ran announced
    // first: four scripts, two events and the timers.
    let heard = heard.lock().expect("not poisoned");
    let outcomes: Vec<&ScriptRecord> = heard
        .iter()
        .filter(|record| record.outcome != ScriptOutcome::Started)
        .collect();
    assert_eq!(outcomes, records.iter().collect::<Vec<_>>());
    assert_eq!(heard.len(), records.len() + 7);
    assert_eq!(
        heard[0],
        ScriptRecord {
            task: element(0, None, Some(10)),
            outcome: ScriptOutcome::Started
        }
    );
    // What the page printed is as before.
    assert_eq!(
        page.script_output(),
        [
            "nav-js: Unsupported: generator functions are not supported",
            "nav-js: script skipped: module scripts are not supported yet",
            "nav-js: script skipped: nowhere:x: unsupported URL scheme `nowhere:`",
            "Uncaught Error: x",
            "Uncaught TypeError: Cannot read properties of null (reading 'y')",
        ]
    );
}

/// A page keeps the status of the response it came in, error pages
/// included, and its scripts run.
#[test]
fn pages_keep_the_status_of_their_response() {
    let body = "<script>console.log('ran')</script>";
    let page = PageLoader::new()
        .with_scripts(true)
        .load(&serve_once(format!(
            "HTTP/1.1 404 Not Found\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )))
        .expect("loads");
    assert_eq!(page.source().status(), Some(404));
    assert_eq!(page.script_output(), ["ran"]);
    assert_eq!(load("<p>").source().status(), None);
}
