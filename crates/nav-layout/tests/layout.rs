// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_css::{StyleSheet, StyleTree};
use nav_dom::{Attribute, Document, NodeId};
use nav_layout::LayoutTree;

fn element(document: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let node = document.create_element(
        name,
        attrs
            .iter()
            .map(|(name, value)| Attribute::new(*name, *value)),
    );
    document.append_child(parent, node).expect("append");
    node
}

fn text(document: &mut Document, parent: NodeId, value: &str) -> NodeId {
    let node = document.create_text(value);
    document.append_child(parent, node).expect("append");
    node
}

fn find_box_for_node(tree: &LayoutTree, node: NodeId) -> Option<&nav_layout::LayoutBox> {
    tree.boxes().iter().find(|b| b.node() == Some(node))
}

#[test]
fn lays_out_block_boxes_vertically() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let div1 = element(&mut document, body, "div", &[]);
    let div2 = element(&mut document, body, "div", &[]);
    text(&mut document, div1, "hello");
    text(&mut document, div2, "world");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let body_box = find_box_for_node(&layout, body).expect("body box");
    let div1_box = find_box_for_node(&layout, div1).expect("div1 box");
    let div2_box = find_box_for_node(&layout, div2).expect("div2 box");

    assert_eq!(body_box.content().x, 8.0);
    assert_eq!(body_box.content().y, 8.0);
    assert_eq!(body_box.content().width, 784.0);

    assert_eq!(div1_box.content().x, 8.0);
    assert_eq!(div1_box.content().y, 8.0);
    assert_eq!(div1_box.content().width, 784.0);
    assert!(div1_box.content().height > 0.0);

    assert_eq!(div2_box.content().x, 8.0);
    assert_eq!(
        div2_box.content().y,
        div1_box.content().y + div1_box.content().height
    );
}

#[test]
fn applies_margin_padding_and_box_metrics() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let div = element(
        &mut document,
        body,
        "div",
        &[("style", "margin: 10px; padding: 5px")],
    );
    text(&mut document, div, "x");

    let sheets = [StyleSheet::parse("div { display: block; }")];
    let styles = StyleTree::compute(&document, &sheets);
    let layout = LayoutTree::build(&document, &styles, 200.0);

    let div_box = find_box_for_node(&layout, div).expect("div box");
    assert_eq!(div_box.content().x, 15.0);
    assert_eq!(div_box.content().y, 15.0);
    assert_eq!(div_box.content().width, 170.0);

    let border = div_box.border_box();
    assert_eq!(border.x, 10.0);
    assert_eq!(border.y, 10.0);
    assert_eq!(border.width, 180.0);

    let margin = div_box.margin_box();
    assert_eq!(margin.x, 0.0);
    assert_eq!(margin.y, 0.0);
    assert_eq!(margin.width, 200.0);
}

#[test]
fn skips_display_none() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let hidden = element(&mut document, body, "div", &[("style", "display:none")]);
    let visible = element(&mut document, body, "div", &[]);
    text(&mut document, hidden, "hidden");
    text(&mut document, visible, "visible");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);

    assert!(find_box_for_node(&layout, hidden).is_none());
    let visible_box = find_box_for_node(&layout, visible).expect("visible");
    assert_eq!(visible_box.content().y, 0.0);
}

#[test]
fn lays_out_inline_text() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let p = element(&mut document, body, "p", &[("style", "margin:0")]);
    let t = text(&mut document, p, "Hello");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let text_box = find_box_for_node(&layout, t).expect("text box");
    assert!(text_box.is_text());
    assert_eq!(text_box.text(), Some("Hello"));
    assert_eq!(text_box.content().x, 0.0);
    assert_eq!(text_box.content().y, 0.0);
    assert!((text_box.content().width - 48.0).abs() < 0.1);
    assert!((text_box.content().height - 19.2).abs() < 0.1);
}

#[test]
fn anonymous_block_wraps_inline_siblings_of_block() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(&mut document, body, "div", &[]);
    text(&mut document, container, "inline text");
    let inner = element(&mut document, container, "div", &[]);
    text(&mut document, inner, "block");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let container_box = find_box_for_node(&layout, container).expect("container");
    assert_eq!(container_box.children().len(), 2);
    let first = layout.get(container_box.children()[0]).unwrap();
    let second = layout.get(container_box.children()[1]).unwrap();
    assert!(first.is_block());
    assert!(second.is_block());
    assert!(find_box_for_node(&layout, inner).is_some());
}

#[test]
fn empty_document_produces_no_root() {
    let document = Document::new();
    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    assert!(layout.root().is_none());
}

#[test]
fn lays_out_foreign_element_as_inline_by_default() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let svg = document.create_element_in_namespace(
        "http://www.w3.org/2000/svg",
        "svg",
        std::iter::empty::<Attribute>(),
    );
    document.append_child(body, svg).expect("append");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    assert!(find_box_for_node(&layout, svg).is_some());
}

#[test]
fn respects_explicit_width_and_height() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let div = element(
        &mut document,
        body,
        "div",
        &[("style", "width:100px;height:30px;padding:5px;margin:0")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);
    let div_box = find_box_for_node(&layout, div).expect("div");

    assert_eq!(div_box.content().width, 100.0);
    assert_eq!(div_box.content().height, 30.0);
    assert_eq!(div_box.border_box().width, 110.0);
    assert_eq!(div_box.border_box().height, 40.0);
}

#[test]
fn wraps_long_inline_text() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let p = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;width:60px")],
    );
    let t = text(&mut document, p, "Hello world this wraps");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    let p_box = find_box_for_node(&layout, p).expect("p");
    assert!(p_box.children().len() >= 2, "expected wrapped fragments");

    let mut last_y = -1.0;
    let mut saw_wrap = false;
    for &child in p_box.children() {
        let b = layout.get(child).expect("child");
        if b.text().is_some() {
            if b.content().y > last_y && last_y >= 0.0 {
                saw_wrap = true;
            }
            assert!(b.content().x + b.content().width <= 60.1);
            last_y = b.content().y;
        }
    }
    assert!(saw_wrap, "expected text to wrap to a new line");
    assert!(p_box.content().height > 20.0);
    let _ = t;
}
