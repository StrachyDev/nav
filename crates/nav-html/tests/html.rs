// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_dom::{Document, HTML_NAMESPACE, Node, NodeData, NodeId};
use nav_html::{ParseOptions, QuirksMode, parse, parse_with_options};

fn child_element(document: &Document, parent: NodeId, name: &str) -> NodeId {
    document
        .children(parent)
        .find(|&child| {
            matches!(
                document.node(child).map(Node::data),
                Some(NodeData::Element(element)) if element.name() == name
            )
        })
        .unwrap_or_else(|| panic!("missing <{name}>"))
}

fn find_element(document: &Document, parent: NodeId, name: &str) -> Option<NodeId> {
    for child in document.children(parent) {
        if let Some(NodeData::Element(element)) = document.node(child).map(Node::data)
            && element.name() == name
        {
            return Some(child);
        }
        if let Some(found) = find_element(document, child, name) {
            return Some(found);
        }
    }
    None
}

fn element(document: &Document, node: NodeId) -> &nav_dom::Element {
    let NodeData::Element(element) = document.node(node).expect("node").data() else {
        panic!("expected an element");
    };
    element
}

fn text_content(document: &Document, node: NodeId) -> String {
    let mut text = String::new();
    collect_text(document, node, &mut text);
    text
}

fn collect_text(document: &Document, node: NodeId, text: &mut String) {
    match document.node(node).expect("node").data() {
        NodeData::Text(value) => text.push_str(value),
        _ => {
            for child in document.children(node) {
                collect_text(document, child, text);
            }
        }
    }
}

#[test]
fn parses_a_complete_document() {
    let parsed = parse(
        "<!doctype html><html><head><title>Nav</title></head>\
         <body><p>Hello</p></body></html>",
    );
    let document = parsed.document();
    let root = document.root();

    let mut root_children = document.children(root);
    let doctype = root_children.next().expect("doctype");
    let NodeData::Doctype(doctype) = document.node(doctype).expect("doctype").data() else {
        panic!("expected a doctype");
    };
    assert_eq!(doctype.name(), "html");

    let html = root_children.next().expect("html");
    assert_eq!(element(document, html).name(), "html");
    assert_eq!(element(document, html).namespace(), HTML_NAMESPACE);
    assert!(root_children.next().is_none());

    let head = child_element(document, html, "head");
    let body = child_element(document, html, "body");

    let title = child_element(document, head, "title");
    assert_eq!(text_content(document, title), "Nav");

    let paragraph = child_element(document, body, "p");
    assert_eq!(text_content(document, paragraph), "Hello");

    assert_eq!(parsed.quirks_mode(), QuirksMode::NoQuirks);
}

#[test]
fn creates_implied_html_head_and_body() {
    let parsed = parse("<p>Hello");
    let document = parsed.document();

    let html = child_element(document, document.root(), "html");
    let body = child_element(document, html, "body");
    let paragraph = child_element(document, body, "p");

    assert_eq!(text_content(document, paragraph), "Hello");
}

#[test]
fn merges_adjacent_text() {
    let parsed = parse("<p>Hello &amp; world</p>");
    let document = parsed.document();
    let paragraph = find_element(document, document.root(), "p").expect("p");
    let children: Vec<_> = document.children(paragraph).collect();

    assert_eq!(children.len(), 1);
    assert_eq!(
        document.node(children[0]).expect("text").data(),
        &NodeData::Text("Hello & world".into())
    );
}

#[test]
fn keeps_element_attributes() {
    let parsed = parse("<a href=\"/x\" class=\"link\">x</a>");
    let document = parsed.document();
    let link = find_element(document, document.root(), "a").expect("a");
    let link = element(document, link);

    assert_eq!(link.attribute("href"), Some("/x"));
    assert_eq!(link.attribute("class"), Some("link"));
}

#[test]
fn keeps_comments() {
    let parsed = parse("<html><body><!-- note --><p>x</p></body></html>");
    let document = parsed.document();
    let body = find_element(document, document.root(), "body").expect("body");
    let first = document.children(body).next().expect("comment");

    assert_eq!(
        document.node(first).expect("comment").data(),
        &NodeData::Comment(" note ".into())
    );
}

#[test]
fn parses_foreign_content_namespaces() {
    let parsed = parse("<html><body><svg><circle r=\"10\"></circle></svg></body></html>");
    let document = parsed.document();
    let svg = find_element(document, document.root(), "svg").expect("svg");
    let circle = find_element(document, svg, "circle").expect("circle");

    assert_eq!(
        element(document, svg).namespace(),
        "http://www.w3.org/2000/svg"
    );
    assert_eq!(
        element(document, circle).namespace(),
        "http://www.w3.org/2000/svg"
    );
    assert_eq!(element(document, circle).attribute("r"), Some("10"));
}

#[test]
fn keeps_attribute_namespaces() {
    let parsed = parse("<html><body><svg><use xlink:href=\"#icon\"></use></svg></body></html>");
    let document = parsed.document();
    let svg = find_element(document, document.root(), "svg").expect("svg");
    let use_element = find_element(document, svg, "use").expect("use");
    let use_element = element(document, use_element);

    assert_eq!(use_element.attribute("href"), None);
    let href = use_element
        .attributes()
        .iter()
        .find(|attribute| attribute.name() == "href")
        .expect("xlink:href");
    assert_eq!(href.namespace(), "http://www.w3.org/1999/xlink");
    assert_eq!(href.value(), "#icon");
}

#[test]
fn parses_noscript_according_to_the_scripting_flag() {
    let markup = "<head><noscript><!--note--></noscript>";

    let disabled = parse(markup);
    let noscript = find_element(disabled.document(), disabled.document().root(), "noscript")
        .expect("noscript");
    let child = disabled
        .document()
        .children(noscript)
        .next()
        .expect("comment child");
    assert!(matches!(
        disabled.document().node(child).expect("child").data(),
        NodeData::Comment(_)
    ));

    let enabled = parse_with_options(
        markup,
        ParseOptions {
            scripting_enabled: true,
        },
    );
    let noscript =
        find_element(enabled.document(), enabled.document().root(), "noscript").expect("noscript");
    let child = enabled
        .document()
        .children(noscript)
        .next()
        .expect("text child");
    assert!(matches!(
        enabled.document().node(child).expect("child").data(),
        NodeData::Text(_)
    ));
}

#[test]
fn populates_selectedcontent_for_an_implicitly_closed_option() {
    let parsed = parse("<select><button><selectedcontent></button><option>X");
    let document = parsed.document();
    let selectedcontent =
        find_element(document, document.root(), "selectedcontent").expect("selectedcontent");

    assert_eq!(text_content(document, selectedcontent), "X");
}

#[test]
fn keeps_template_contents_as_children() {
    let parsed = parse("<html><body><template><p>inside</p></template></body></html>");
    let document = parsed.document();
    let template = find_element(document, document.root(), "template").expect("template");
    let paragraph = child_element(document, template, "p");

    assert_eq!(text_content(document, paragraph), "inside");
}

#[test]
fn reports_recoverable_parse_errors() {
    let parsed = parse("<div><span></div>");

    assert!(!parsed.errors().is_empty());
    assert!(parsed.document().node(parsed.document().root()).is_some());
}

#[test]
fn can_take_ownership_of_the_document() {
    let document = parse("<p>x</p>").into_document();
    assert!(find_element(&document, document.root(), "p").is_some());
}
