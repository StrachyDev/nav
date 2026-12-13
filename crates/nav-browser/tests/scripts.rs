// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Scripts that change a document before the engine styles it, run through
//! the whole slice: HTML parser, `nav-js` realm, `nav-dom`, `nav-engine`.

use std::fs;
use std::path::PathBuf;

use nav_browser::{Browser, ScriptedPage};
use nav_dom::{Document, NodeData, NodeId};
use nav_engine::{DEFAULT_VIEWPORT_WIDTH, Url};

fn page_url() -> Url {
    Url::parse("file:///tmp/nav-browser-test/page.html").expect("a valid URL")
}

fn load(html: &str, reference: bool) -> ScriptedPage {
    Browser::offline()
        .reference(reference)
        .load_html(page_url(), html)
        .expect("the page loads")
}

/// The text of `node` and its descendants, as `textContent` reads it.
fn text(document: &Document, node: NodeId) -> String {
    match document.node(node).map(|node| node.data()) {
        Some(NodeData::Text(text) | NodeData::Comment(text)) => text.to_string(),
        Some(NodeData::Element(_)) => {
            let mut text = String::new();
            let mut stack: Vec<NodeId> = document.children(node).collect();
            stack.reverse();
            while let Some(child) = stack.pop() {
                match document.node(child).map(|node| node.data()) {
                    Some(NodeData::Text(value)) => text.push_str(value),
                    Some(NodeData::Element(_)) => {
                        let mut children: Vec<NodeId> = document.children(child).collect();
                        children.reverse();
                        stack.extend(children);
                    }
                    _ => {}
                }
            }
            text
        }
        _ => String::new(),
    }
}

fn element_by_id(document: &Document, id: &str) -> Option<NodeId> {
    let mut stack = vec![document.root()];
    while let Some(node) = stack.pop() {
        if let Some(NodeData::Element(element)) = document.node(node).map(|node| node.data())
            && element.attribute("id") == Some(id)
        {
            return Some(node);
        }
        stack.extend(document.children(node));
    }
    None
}

fn element_by_name(document: &Document, name: &str) -> Option<NodeId> {
    let mut stack = vec![document.root()];
    while let Some(node) = stack.pop() {
        if let Some(NodeData::Element(element)) = document.node(node).map(|node| node.data())
            && element.name().eq_ignore_ascii_case(name)
        {
            return Some(node);
        }
        stack.extend(document.children(node));
    }
    None
}

fn one_paragraph() -> &'static str {
    r#"<!doctype html><html><body>
        <p id="message">before</p>
        <script>
            console.log("loaded");
            document.getElementById("message").textContent = "after";
            var added = document.createElement("p");
            added.id = "added";
            added.textContent = "added by script";
            document.body.appendChild(added);
        </script>
    </body></html>"#
}

#[test]
fn a_script_changes_the_document_the_engine_styles() {
    for reference in [false, true] {
        let scripted = load(one_paragraph(), reference);
        assert_eq!(scripted.script_count(), 1);
        assert!(scripted.errors().is_empty(), "{:?}", scripted.errors());
        assert_eq!(scripted.console(), ["loaded"]);

        let page = scripted.page();
        let document = page.document();
        let message = element_by_id(document, "message").expect("the first paragraph");
        assert_eq!(text(document, message), "after");
        let added = element_by_id(document, "added").expect("the paragraph the script added");
        assert_eq!(text(document, added), "added by script");

        // The styles and layout are computed from the document the scripts
        // left, not from the source HTML.
        let layout = page.layout(DEFAULT_VIEWPORT_WIDTH);
        let has_added = layout.boxes().iter().any(|layout_box| {
            layout_box.node().is_some_and(|node| {
                matches!(
                    document.node(node).map(|node| node.data()),
                    Some(NodeData::Element(element))
                        if element.attribute("id") == Some("added")
                )
            })
        });
        assert!(has_added);
        scripted.into_page();
    }
}

#[test]
fn an_external_script_loads_and_shares_globals() {
    let html = r#"<!doctype html><html><body>
        <p id="message">before</p>
        <script src="data:text/javascript;base64,Y29uc29sZS5sb2coImV4dGVybmFsIik7CmRvY3VtZW50LmdldEVsZW1lbnRCeUlkKCJtZXNzYWdlIikudGV4dENvbnRlbnQgPSAiZnJvbSBleHRlcm5hbCI7"></script>
    </body></html>"#;
    for reference in [false, true] {
        let scripted = load(html, reference);
        assert_eq!(scripted.script_count(), 1);
        assert!(scripted.errors().is_empty(), "{:?}", scripted.errors());
        assert_eq!(scripted.console(), ["external"]);
        let document = scripted.page().document();
        let message = element_by_id(document, "message").expect("the paragraph");
        assert_eq!(text(document, message), "from external");
    }
}

#[test]
fn a_script_file_next_to_the_page_loads() {
    let directory = temp_directory("relative-script");
    fs::create_dir_all(&directory).expect("the temporary directory");
    fs::write(
        directory.join("page.html"),
        r#"<!doctype html><html><body>
            <p id="message">before</p>
            <script src="script.js"></script>
        </body></html>"#,
    )
    .expect("the page");
    fs::write(
        directory.join("script.js"),
        r#"document.getElementById("message").textContent = "from a file";"#,
    )
    .expect("the script");

    let scripted = Browser::offline()
        .load_file(directory.join("page.html"))
        .expect("the page loads");
    assert_eq!(scripted.errors(), []);
    let document = scripted.page().document();
    let message = element_by_id(document, "message").expect("the paragraph");
    assert_eq!(text(document, message), "from a file");

    fs::remove_dir_all(&directory).expect("the temporary directory is removed");
}

#[test]
fn a_failing_script_does_not_stop_the_next_one() {
    let html = r#"<!doctype html><html><body>
        <script>missingFunction();</script>
        <script>document.body.setAttribute("data-later", "ran");</script>
    </body></html>"#;
    let scripted = load(html, false);
    assert_eq!(scripted.script_count(), 2);
    assert_eq!(scripted.errors().len(), 1);
    assert_eq!(scripted.errors()[0].index, 0);
    assert!(
        scripted.errors()[0]
            .message
            .contains("missingFunction is not defined"),
        "{}",
        scripted.errors()[0].message
    );
    let document = scripted.page().document();
    let body = element_by_name(document, "body").expect("the body");
    let body = document.node(body).expect("the body node");
    let NodeData::Element(body) = body.data() else {
        panic!("the body is an element");
    };
    assert_eq!(body.attribute("data-later"), Some("ran"));
}

#[test]
fn scripts_a_browser_would_not_run_are_skipped_or_reported() {
    let html = r#"<!doctype html><html><body>
        <script type="application/json">{"not": "javascript"}</script>
        <script type="module">import "./x.js";</script>
        <script>document.body.setAttribute("data-classic", "ran");</script>
    </body></html>"#;
    let scripted = load(html, false);
    assert_eq!(scripted.script_count(), 3);
    assert_eq!(scripted.errors().len(), 1);
    assert_eq!(scripted.errors()[0].index, 1);
    assert!(
        scripted.errors()[0]
            .message
            .contains("module scripts are not supported"),
        "{}",
        scripted.errors()[0].message
    );
}

#[test]
fn a_dom_content_loaded_listener_runs_before_the_first_layout() {
    let html = r#"<!doctype html><html><body>
        <p id="message">before</p>
        <script>
            document.addEventListener("DOMContentLoaded", function () {
                document.getElementById("message").textContent = "ready";
            });
        </script>
    </body></html>"#;
    for reference in [false, true] {
        let scripted = load(html, reference);
        assert!(scripted.errors().is_empty(), "{:?}", scripted.errors());
        let document = scripted.page().document();
        let message = element_by_id(document, "message").expect("the paragraph");
        assert_eq!(text(document, message), "ready");
    }
}

#[test]
fn a_timer_changes_the_document_when_the_host_advances_time() {
    let html = r#"<!doctype html><html><body>
        <p id="message">before</p>
        <script>
            setTimeout(function () {
                console.log("tick");
                document.getElementById("message").textContent = "later";
            }, 10);
        </script>
    </body></html>"#;
    for reference in [false, true] {
        let mut scripted = load(html, reference);
        let document = scripted.page().document();
        let message = element_by_id(document, "message").expect("the paragraph");
        assert_eq!(text(document, message), "before");
        assert_eq!(scripted.next_timeout(), Some(10.0));

        assert!(!scripted.advance(5.0));
        assert_eq!(scripted.next_timeout(), Some(5.0));
        assert!(scripted.advance(5.0));

        let document = scripted.page().document();
        let message = element_by_id(document, "message").expect("the paragraph");
        assert_eq!(text(document, message), "later");
        assert_eq!(scripted.console(), ["tick"]);
        assert_eq!(scripted.next_timeout(), None);
    }
}

#[test]
fn a_click_listener_changes_the_document() {
    let html = r#"<!doctype html><html><body>
        <p id="message">before</p>
        <button id="go">Go</button>
        <script>
            document.getElementById("go").addEventListener("click", function () {
                document.getElementById("message").textContent = "clicked";
            });
        </script>
    </body></html>"#;
    for reference in [false, true] {
        let mut scripted = load(html, reference);
        assert!(scripted.errors().is_empty(), "{:?}", scripted.errors());
        let button = element_by_id(scripted.page().document(), "go").expect("the button");

        assert!(scripted.click_node(button));

        let document = scripted.page().document();
        let message = element_by_id(document, "message").expect("the paragraph");
        assert_eq!(text(document, message), "clicked");
    }
}

#[test]
fn a_click_on_text_reaches_its_element() {
    let html = r#"<!doctype html><html><body>
        <p id="message">before</p>
        <button id="go">Go</button>
        <script>
            document.getElementById("go").addEventListener("click", function () {
                document.getElementById("message").textContent = "clicked";
            });
        </script>
    </body></html>"#;
    for reference in [false, true] {
        let mut scripted = load(html, reference);
        let button = element_by_id(scripted.page().document(), "go").expect("the button");
        let label = scripted
            .page()
            .document()
            .children(button)
            .next()
            .expect("the button's text");
        assert!(
            scripted
                .page()
                .document()
                .node(label)
                .is_some_and(|node| matches!(node.data(), NodeData::Text(_)))
        );

        assert!(scripted.click_node(label));

        let document = scripted.page().document();
        let message = element_by_id(document, "message").expect("the paragraph");
        assert_eq!(text(document, message), "clicked");
    }
}

#[test]
fn scripting_can_be_turned_off() {
    let html = r#"<!doctype html><html><body>
        <noscript><p id="fallback">no script</p></noscript>
        <script>document.body.setAttribute("data-ran", "yes");</script>
    </body></html>"#;
    let scripted = Browser::offline()
        .scripting(false)
        .load_html(page_url(), html)
        .expect("the page loads");
    assert_eq!(scripted.script_count(), 0);
    assert!(!scripted.has_scripts());
    assert!(scripted.console().is_empty());

    let document = scripted.page().document();
    // With scripting off, `<noscript>` content is markup, as in a browser.
    assert!(element_by_id(document, "fallback").is_some());
    let body = element_by_name(document, "body").expect("the body");
    let body = document.node(body).expect("the body node");
    let NodeData::Element(body) = body.data() else {
        panic!("the body is an element");
    };
    assert_eq!(body.attribute("data-ran"), None);
}

#[test]
fn a_scripted_page_can_leave_its_loading_thread() {
    fn is_send<T: Send>() {}
    is_send::<ScriptedPage>();
}

#[test]
fn the_interactive_example_works_end_to_end() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/counter.html");
    for reference in [false, true] {
        let mut scripted = Browser::offline()
            .reference(reference)
            .load_file(&path)
            .expect("the example loads");
        assert!(scripted.errors().is_empty(), "{:?}", scripted.errors());
        assert_eq!(scripted.next_timeout(), Some(800.0));

        let document = scripted.page().document();
        let status = element_by_id(document, "status").expect("the status paragraph");
        assert_eq!(text(document, status), "DOMContentLoaded a été reçu.");
        let later = element_by_id(document, "later").expect("the delayed paragraph");
        assert_eq!(text(document, later), "La minuterie n'a pas encore tourné.");

        assert!(scripted.advance(800.0));
        let document = scripted.page().document();
        let later = element_by_id(document, "later").expect("the delayed paragraph");
        assert_eq!(
            text(document, later),
            "Cette ligne vient d'une minuterie de 800 ms."
        );

        let button = element_by_id(scripted.page().document(), "increment").expect("the button");
        assert!(scripted.click_node(button));
        let document = scripted.page().document();
        let count = element_by_id(document, "count").expect("the count paragraph");
        assert_eq!(text(document, count), "1 clic");

        assert!(scripted.click_node(button));
        let document = scripted.page().document();
        let count = element_by_id(document, "count").expect("the count paragraph");
        assert_eq!(text(document, count), "2 clics");
    }
}

#[test]
fn scripts_reach_the_document_through_the_global_object() {
    let html = r#"<!doctype html><html><body>
        <p id="message">before</p>
        <script>
            window.document.getElementById("message").textContent = "window";
            this.document.getElementById("message").textContent += " + this";
            globalThis.seen = "yes";
            var viaVar = globalThis.seen;
            document.getElementById("message").textContent += " + " + viaVar;
        </script>
    </body></html>"#;
    for reference in [false, true] {
        let scripted = load(html, reference);
        assert!(scripted.errors().is_empty(), "{:?}", scripted.errors());
        let document = scripted.page().document();
        let message = element_by_id(document, "message").expect("the paragraph");
        assert_eq!(text(document, message), "window + this + yes");
        scripted.into_page();
    }
}

fn temp_directory(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("nav-browser-{name}-{}", std::process::id()))
}
