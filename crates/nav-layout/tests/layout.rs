// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;
use std::sync::Arc;

use nav_css::{Overflow, ScrollSnapType, StyleSheet, StyleTree};
use nav_dom::{Attribute, Document, NodeId};
use nav_layout::{Edges, ImageData, LayoutTree};
use nav_text::TextEngine;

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
fn display_contents_children_participate_in_parent_flex_layout() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let flex = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;flex-direction:column;width:200px")],
    );
    let contents = element(&mut document, flex, "div", &[("style", "display:contents")]);
    let child = element(&mut document, contents, "div", &[("style", "height:20px")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    let child_box = find_box_for_node(&layout, child).expect("flattened child box");

    assert_eq!(child_box.content().width, 200.0);
    assert!(find_box_for_node(&layout, contents).is_none());
}

#[test]
fn display_contents_promotes_block_children_into_parent_flow() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(&mut document, body, "div", &[("style", "width:200px")]);
    let contents = element(
        &mut document,
        container,
        "div",
        &[(
            "style",
            "display:contents;margin:30px;padding:40px;border:5px solid #000000;width:10px",
        )],
    );
    let first = element(&mut document, contents, "div", &[("style", "height:20px")]);
    let second = element(&mut document, contents, "div", &[("style", "height:30px")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    let container_box = find_box_for_node(&layout, container).expect("container box");
    let first_box = find_box_for_node(&layout, first).expect("first box");
    let second_box = find_box_for_node(&layout, second).expect("second box");

    assert!(find_box_for_node(&layout, contents).is_none());
    assert_eq!(container_box.children().len(), 2);
    assert_eq!(first_box.content().x, 0.0);
    assert_eq!(first_box.content().y, 0.0);
    assert_eq!(first_box.content().width, 200.0);
    assert_eq!(second_box.content().x, 0.0);
    assert_eq!(second_box.content().y, 20.0);
    assert_eq!(second_box.content().width, 200.0);
}

#[test]
fn display_contents_promotes_inline_children_into_parent_line() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let paragraph = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;width:200px;font-size:16px")],
    );
    let contents = element(
        &mut document,
        paragraph,
        "span",
        &[("style", "display:contents;color:#ff0000")],
    );
    let word = text(&mut document, contents, "hello");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    let word_box = find_box_for_node(&layout, word).expect("promoted text box");
    let paragraph_box = find_box_for_node(&layout, paragraph).expect("paragraph box");

    assert!(find_box_for_node(&layout, contents).is_none());
    assert_eq!(word_box.text(), Some("hello"));
    assert_eq!(word_box.content().x, paragraph_box.content().x);
    assert_eq!(word_box.content().y, paragraph_box.content().y);
}

#[test]
fn root_display_contents_is_treated_as_a_block() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(
        &mut document,
        root,
        "html",
        &[("style", "display:contents;margin:0")],
    );
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let child = element(&mut document, body, "div", &[("style", "height:20px")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    let root_box = layout
        .get(layout.root().expect("root box"))
        .expect("root layout box");
    let child_box = find_box_for_node(&layout, child).expect("child box");

    assert_eq!(root_box.node(), Some(html));
    assert!(root_box.is_block());
    assert_eq!(child_box.content().width, 200.0);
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
fn applies_border_to_block_metrics() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let div = element(
        &mut document,
        body,
        "div",
        &[("style", "margin:2px;border:5px solid #000000;padding:3px")],
    );
    text(&mut document, div, "x");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);

    let div_box = find_box_for_node(&layout, div).expect("div box");
    assert_eq!(div_box.content().x, 10.0);
    assert_eq!(div_box.content().y, 10.0);
    assert_eq!(div_box.content().width, 180.0);
    assert_eq!(div_box.border(), Edges::all(5.0));

    let border = div_box.border_box();
    assert_eq!(border.x, 2.0);
    assert_eq!(border.y, 2.0);
    assert_eq!(border.width, 196.0);

    let margin = div_box.margin_box();
    assert_eq!(margin.x, 0.0);
    assert_eq!(margin.y, 0.0);
    assert_eq!(margin.width, 200.0);
}

#[test]
fn exposes_overflow_and_padding_box() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let div = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "width:100px;height:50px;padding:5px;border:2px solid #000000;overflow:hidden",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);

    let div_box = find_box_for_node(&layout, div).expect("div box");
    assert_eq!(div_box.overflow(), Overflow::Hidden);
    assert_eq!(
        div_box.padding_box(),
        nav_layout::Rect {
            x: 2.0,
            y: 2.0,
            width: 110.0,
            height: 60.0,
        }
    );
}

fn text_box_x(tree: &LayoutTree, node: NodeId) -> f32 {
    tree.boxes()
        .iter()
        .find(|b| b.node() == Some(node) && b.is_text())
        .expect("text box")
        .content()
        .x
}

#[test]
fn centers_and_right_aligns_inline_text() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let centered = element(
        &mut document,
        body,
        "div",
        &[("style", "width:100px;text-align:center")],
    );
    let centered_text = text(&mut document, centered, "abc");
    let right = element(
        &mut document,
        body,
        "div",
        &[("style", "width:100px;text-align:right")],
    );
    let right_text = text(&mut document, right, "abc");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    // Each glyph advances font_size * 0.6 = 9.6 px, so "abc" is 28.8 px wide.
    let width = 28.8;
    assert!((text_box_x(&layout, centered_text) - (100.0 - width) / 2.0).abs() < 0.01);
    assert!((text_box_x(&layout, right_text) - (100.0 - width)).abs() < 0.01);
}

#[test]
fn centers_text_inside_an_offset_containing_block() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "margin-left:50px;width:100px;text-align:center")],
    );
    let contents = text(&mut document, container, "abc");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let width = 28.8;
    assert!((text_box_x(&layout, contents) - (50.0 + (100.0 - width) / 2.0)).abs() < 0.01);
}

#[test]
fn applies_box_sizing_to_width() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let content_box = element(
        &mut document,
        body,
        "div",
        &[("style", "width:100px;padding:10px;border:5px solid #000000")],
    );
    let border_box = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "width:100px;box-sizing:border-box;padding:10px;border:5px solid #000000",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let content = find_box_for_node(&layout, content_box).expect("content box");
    assert_eq!(content.content().width, 100.0);
    assert_eq!(content.border_box().width, 130.0);

    let border = find_box_for_node(&layout, border_box).expect("border box");
    assert_eq!(border.content().width, 70.0);
    assert_eq!(border.border_box().width, 100.0);
}

#[test]
fn nowrap_keeps_text_on_a_single_line() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let normal = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;width:60px")],
    );
    text(&mut document, normal, "Hello world this wraps");
    let nowrap = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;width:60px;white-space:nowrap")],
    );
    text(&mut document, nowrap, "Hello world this wraps");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);

    let normal_box = find_box_for_node(&layout, normal).expect("normal");
    let nowrap_box = find_box_for_node(&layout, nowrap).expect("nowrap");

    assert!(
        normal_box.content().height > nowrap_box.content().height,
        "nowrap must not wrap"
    );
    assert_eq!(nowrap_box.children().len(), 1);
    let single = layout.get(nowrap_box.children()[0]).expect("text");
    assert!(single.content().width > 60.0);
}

#[test]
fn pre_preserves_newlines() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let pre = element(
        &mut document,
        body,
        "pre",
        &[("style", "margin:0;font-size:16px;line-height:20px")],
    );
    text(&mut document, pre, "line1\nline2\nline3");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let pre_box = find_box_for_node(&layout, pre).expect("pre");
    assert!(
        pre_box.content().height >= 59.0,
        "pre should keep line breaks, got {}",
        pre_box.content().height
    );
}

#[test]
fn resolves_percentage_width_against_containing_block() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let div = element(&mut document, body, "div", &[("style", "width:25%")]);
    text(&mut document, div, "x");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);

    let div_box = find_box_for_node(&layout, div).expect("div box");
    assert_eq!(div_box.content().width, 50.0);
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
fn collapses_whitespace_between_inline_elements() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let p = element(&mut document, body, "p", &[("style", "margin:0")]);
    let first = element(&mut document, p, "span", &[]);
    text(&mut document, first, "Hello");
    text(&mut document, p, "   \n  ");
    let second = element(&mut document, p, "span", &[]);
    let second_text = text(&mut document, second, "world");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let second_text_box = find_box_for_node(&layout, second_text).expect("second text box");
    assert_eq!(second_text_box.text(), Some(" world"));
    // "Hello" is 5 * 16px * 0.6 = 48px wide.
    assert!((second_text_box.content().x - 48.0).abs() < 0.1);
    assert!((second_text_box.content().width - 6.0 * 9.6).abs() < 0.1);
}

#[test]
fn collapses_consecutive_whitespace_inside_text() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let p = element(&mut document, body, "p", &[("style", "margin:0")]);
    let t = text(&mut document, p, "Hello   \n\t world");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let text_box = find_box_for_node(&layout, t).expect("text box");
    assert_eq!(text_box.text(), Some("Hello world"));
    assert!((text_box.content().width - 11.0 * 9.6).abs() < 0.1);
}

#[test]
fn drops_leading_and_trailing_spaces_at_line_edges() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let p = element(&mut document, body, "p", &[("style", "margin:0")]);
    let t = text(&mut document, p, "  Hello  ");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let p_box = find_box_for_node(&layout, p).expect("p");
    assert_eq!(p_box.children().len(), 1);
    let text_box = find_box_for_node(&layout, t).expect("text box");
    assert_eq!(text_box.text(), Some("Hello"));
    assert_eq!(text_box.content().x, 0.0);
    assert!((text_box.content().width - 48.0).abs() < 0.1);
}

#[test]
fn block_inside_inline_starts_on_its_own_line() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let paragraph = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;width:200px")],
    );
    let prefix = text(&mut document, paragraph, "prefix");
    let span = element(&mut document, paragraph, "span", &[]);
    let inner = element(&mut document, span, "div", &[]);
    let inner_text = text(&mut document, inner, "inner");
    let suffix = text(&mut document, paragraph, "suffix");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let prefix_box = find_box_for_node(&layout, prefix).expect("prefix");
    let inner_box = find_box_for_node(&layout, inner).expect("inner");
    let inner_text_box = find_box_for_node(&layout, inner_text).expect("inner text");
    let suffix_box = find_box_for_node(&layout, suffix).expect("suffix");

    assert_eq!(inner_box.content().x, 0.0);
    assert_eq!(inner_box.content().width, 200.0);
    assert!(inner_box.content().y >= prefix_box.content().y + prefix_box.content().height);
    assert_eq!(inner_text_box.content().x, 0.0);
    assert!(suffix_box.content().y >= inner_box.content().y + inner_box.content().height);
    assert_eq!(suffix_box.content().x, 0.0);
}

#[test]
fn wraps_text_inside_a_nested_inline_element() {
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
    let span = element(&mut document, p, "span", &[]);
    text(&mut document, span, "Hello world again");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);

    let span_box = find_box_for_node(&layout, span).expect("span");
    assert!(span_box.children().len() >= 2, "expected wrapped fragments");

    let mut last_y = -1.0;
    let mut saw_wrap = false;
    for &child in span_box.children() {
        let b = layout.get(child).expect("child");
        if b.text().is_some() {
            if b.content().y > last_y && last_y >= 0.0 {
                saw_wrap = true;
            }
            assert!(b.content().x + b.content().width <= 60.1);
            last_y = b.content().y;
        }
    }
    assert!(saw_wrap, "expected nested inline text to wrap");
    assert!(span_box.content().height > 20.0);
}

#[test]
fn applies_inline_padding_and_margin() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let p = element(&mut document, body, "p", &[("style", "margin:0")]);
    let span = element(
        &mut document,
        p,
        "span",
        &[(
            "style",
            "padding-left:10px;padding-right:5px;margin-right:3px",
        )],
    );
    let span_text = text(&mut document, span, "x");
    let following = text(&mut document, p, "y");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let span_box = find_box_for_node(&layout, span).expect("span");
    assert_eq!(span_box.content().x, 10.0);
    assert_eq!(span_box.border_box().x, 0.0);
    assert!((span_box.border_box().width - (9.6 + 15.0)).abs() < 0.1);

    let span_text_box = find_box_for_node(&layout, span_text).expect("span text");
    assert_eq!(span_text_box.content().x, 10.0);
    let following_box = find_box_for_node(&layout, following).expect("following text");
    assert!((following_box.content().x - (9.6 + 15.0 + 3.0)).abs() < 0.1);
}

#[test]
fn drops_whitespace_only_inline_runs_between_blocks() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(&mut document, body, "div", &[]);
    text(&mut document, container, "   ");
    let inner = element(&mut document, container, "div", &[]);
    text(&mut document, container, "   ");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let container_box = find_box_for_node(&layout, container).expect("container");
    assert_eq!(container_box.children().len(), 1);
    let only_child = layout.get(container_box.children()[0]).expect("only child");
    assert_eq!(only_child.node(), Some(inner));
}

#[test]
fn line_break_starts_a_new_line() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let p = element(&mut document, body, "p", &[("style", "margin:0")]);
    let first = text(&mut document, p, "first");
    element(&mut document, p, "br", &[]);
    let second = text(&mut document, p, "second");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let first_box = find_box_for_node(&layout, first).expect("first text");
    let second_box = find_box_for_node(&layout, second).expect("second text");
    assert_eq!(first_box.content().x, 0.0);
    assert_eq!(second_box.content().x, 0.0);
    assert!(second_box.content().y > first_box.content().y);
    assert!((second_box.content().y - first_box.content().height).abs() < 0.1);

    let p_box = find_box_for_node(&layout, p).expect("p");
    assert!(
        (p_box.content().height - second_box.content().y - second_box.content().height).abs() < 0.1
    );
}

#[test]
fn consecutive_line_breaks_create_blank_lines() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let p = element(&mut document, body, "p", &[("style", "margin:0")]);
    text(&mut document, p, "first");
    element(&mut document, p, "br", &[]);
    element(&mut document, p, "br", &[]);
    let third = text(&mut document, p, "third");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let third_box = find_box_for_node(&layout, third).expect("third text");
    // Two line boxes of 16px * 1.2 each separate the two text runs.
    assert!((third_box.content().y - 38.4).abs() < 0.1);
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

#[test]
fn aligns_super_sub_and_length_vertically() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let p = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;font-size:20px")],
    );
    let base = text(&mut document, p, "base");
    let sup = element(&mut document, p, "sup", &[]);
    let up = text(&mut document, sup, "up");
    let sub = element(&mut document, p, "sub", &[]);
    let down = text(&mut document, sub, "down");
    let span = element(
        &mut document,
        p,
        "span",
        &[("style", "vertical-align: 5px")],
    );
    let raised = text(&mut document, span, "raised");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let y = |node| find_box_for_node(&layout, node).expect("box").content().y;

    assert!((y(base) - 0.0).abs() < 0.1);
    assert!((y(up) - (y(base) - 8.0)).abs() < 0.1);
    assert!((y(down) - (y(base) + 5.0)).abs() < 0.1);
    assert!((y(raised) - (y(base) - 5.0)).abs() < 0.1);
}

#[test]
fn middle_aligns_box_centers_with_the_line() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let p = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;font-size:40px")],
    );
    text(&mut document, p, "tall");
    let span = element(
        &mut document,
        p,
        "span",
        &[("style", "font-size:10px;vertical-align:middle")],
    );
    text(&mut document, span, "small");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let tall = layout
        .boxes()
        .iter()
        .find(|b| b.text() == Some("tall"))
        .expect("tall text");
    let small = find_box_for_node(&layout, span).expect("span box");

    let tall_center = tall.content().y + tall.content().height / 2.0;
    let small_center = small.content().y + small.content().height / 2.0;
    assert!((tall_center - small_center).abs() < 0.1);
}

#[test]
fn sizes_images_from_intrinsic_and_css_dimensions() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let intrinsic = element(
        &mut document,
        body,
        "img",
        &[("style", "display:block;margin:0")],
    );
    let scaled = element(
        &mut document,
        body,
        "img",
        &[("style", "display:block;margin:0;width:20px")],
    );
    let fixed = element(
        &mut document,
        body,
        "img",
        &[("style", "display:block;margin:0;width:20px;height:6px")],
    );
    let image = || {
        Arc::new(ImageData {
            width: 10,
            height: 5,
            pixels: Arc::from(vec![0u8; 10 * 5 * 4]),
        })
    };
    let images = HashMap::from([(intrinsic, image()), (scaled, image()), (fixed, image())]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build_with_images(&document, &styles, 100.0, &images);
    let size = |node| {
        let b = find_box_for_node(&layout, node).expect("image box");
        (b.content().width, b.content().height)
    };

    assert_eq!(size(intrinsic), (10.0, 5.0));
    assert_eq!(size(scaled), (20.0, 10.0));
    assert_eq!(size(fixed), (20.0, 6.0));
}

#[test]
fn flex_growing_images_shrink_into_narrow_rows() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let row = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:300px;gap:16px")],
    );
    let first = element(
        &mut document,
        row,
        "img",
        &[("style", "flex:1;max-width:100%")],
    );
    let second = element(
        &mut document,
        row,
        "img",
        &[("style", "flex:1;max-width:100%")],
    );
    let image = || {
        Arc::new(ImageData {
            width: 900,
            height: 1900,
            pixels: Arc::from(vec![0u8; 900 * 1900 * 4]),
        })
    };
    let images = HashMap::from([(first, image()), (second, image())]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build_with_images(&document, &styles, 300.0, &images);
    let first_box = find_box_for_node(&layout, first).expect("first image");
    let second_box = find_box_for_node(&layout, second).expect("second image");

    assert!((first_box.content().width - 142.0).abs() < 0.1);
    assert!((second_box.content().width - 142.0).abs() < 0.1);
    assert!(second_box.content().x + second_box.content().width <= 300.1);
    assert!((first_box.content().height - (142.0 * 1900.0 / 900.0)).abs() < 0.1);
}

#[test]
fn collects_horizontal_scroll_snap_points_from_aligned_children() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let track = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:flex;width:300px;overflow-x:auto;scroll-snap-type:x mandatory",
        )],
    );
    let first = element(
        &mut document,
        track,
        "section",
        &[(
            "style",
            "flex:0 0 100%;height:20px;scroll-snap-align:center",
        )],
    );
    let second = element(
        &mut document,
        track,
        "section",
        &[(
            "style",
            "flex:0 0 100%;height:20px;scroll-snap-align:center",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 300.0);
    let area = layout
        .scrollable_areas()
        .into_iter()
        .find(|area| area.node == track)
        .expect("scroll area");
    let first_box = find_box_for_node(&layout, first).expect("first slide");
    let second_box = find_box_for_node(&layout, second).expect("second slide");

    assert_eq!(area.snap_type, ScrollSnapType::XMandatory);
    assert_eq!(area.max_scroll_x, 300.0);
    assert_eq!(area.snap_points, vec![0.0, 300.0]);
    assert_eq!(first_box.content().width, 300.0);
    assert_eq!(second_box.content().x, 300.0);
}

#[test]
fn hidden_overflow_is_clipped_but_is_not_a_scroll_container() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let clipped = element(
        &mut document,
        body,
        "div",
        &[("style", "width:100px;height:20px;overflow-x:hidden")],
    );
    element(
        &mut document,
        clipped,
        "div",
        &[("style", "width:200px;height:20px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    assert!(
        !layout
            .scrollable_areas()
            .iter()
            .any(|area| area.node == clipped)
    );
}

#[test]
fn auto_and_scroll_overflow_are_scroll_containers() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let auto = element(
        &mut document,
        body,
        "div",
        &[("style", "width:100px;height:20px;overflow-x:auto")],
    );
    element(
        &mut document,
        auto,
        "div",
        &[("style", "width:200px;min-width:200px;height:20px")],
    );
    let scroll = element(
        &mut document,
        body,
        "div",
        &[("style", "width:100px;height:20px;overflow-x:scroll")],
    );
    element(
        &mut document,
        scroll,
        "div",
        &[("style", "width:200px;min-width:200px;height:20px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    let areas = layout.scrollable_areas();
    let auto_area = areas
        .iter()
        .find(|area| area.node == auto)
        .expect("auto scroll area");
    let scroll_area = areas
        .iter()
        .find(|area| area.node == scroll)
        .expect("scroll area");

    assert!(auto_area.max_scroll_x > 0.0);
    assert!(scroll_area.max_scroll_x > 0.0);
}

#[test]
fn images_participate_in_line_height() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let p = element(&mut document, body, "p", &[("style", "margin:0")]);
    text(&mut document, p, "x");
    let img = element(
        &mut document,
        p,
        "img",
        &[("style", "width:10px;height:30px")],
    );
    let image = Arc::new(ImageData {
        width: 10,
        height: 30,
        pixels: Arc::from(vec![0u8; 10 * 30 * 4]),
    });
    let images = HashMap::from([(img, image)]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build_with_images(&document, &styles, 100.0, &images);
    let p_box = find_box_for_node(&layout, p).expect("p box");

    assert!(p_box.content().height >= 30.0);
}

#[test]
fn max_height_vh_scales_replaced_images_to_the_viewport() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let image_node = element(&mut document, body, "img", &[]);
    let image = Arc::new(ImageData {
        width: 100,
        height: 800,
        pixels: Arc::from(vec![0u8; 100 * 800 * 4]),
    });
    let images = HashMap::from([(image_node, image)]);
    let sheets = [StyleSheet::parse("img { max-height: 75vh; }")];
    let styles = StyleTree::compute(&document, &sheets);
    let layout = LayoutTree::build_with_viewport_and_images_and_text(
        &document,
        &styles,
        500.0,
        400.0,
        &images,
        Arc::new(TextEngine::bitmap()),
    );

    let box_ = find_box_for_node(&layout, image_node).expect("image box");
    assert_eq!(box_.content().height, 300.0);
    assert_eq!(box_.content().width, 37.5);
}

#[test]
fn percent_sized_images_keep_their_intrinsic_ratio() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let p = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;width:100px")],
    );
    let img = element(
        &mut document,
        p,
        "img",
        &[("style", "display:block;width:100%;height:100%")],
    );
    let image = Arc::new(ImageData {
        width: 10,
        height: 5,
        pixels: Arc::from(vec![0u8; 10 * 5 * 4]),
    });
    let images = HashMap::from([(img, image)]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build_with_images(&document, &styles, 800.0, &images);
    let image_box = find_box_for_node(&layout, img).expect("image box");

    assert_eq!(image_box.content().width, 100.0);
    assert_eq!(image_box.content().height, 50.0);
}

#[test]
fn line_height_sets_used_line_metrics() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let p = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;line-height:30px")],
    );
    let first = text(&mut document, p, "first");
    element(&mut document, p, "br", &[]);
    let second = text(&mut document, p, "second");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let first_box = find_box_for_node(&layout, first).expect("first text");
    let second_box = find_box_for_node(&layout, second).expect("second text");
    let p_box = find_box_for_node(&layout, p).expect("p box");

    assert_eq!(first_box.content().height, 30.0);
    assert_eq!(second_box.content().y, 30.0);
    assert_eq!(second_box.content().height, 30.0);
    assert_eq!(p_box.content().height, 60.0);
}

#[test]
fn normal_line_height_keeps_default_metrics() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let p = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;font-size:10px")],
    );
    let contents = text(&mut document, p, "x");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let text_box = find_box_for_node(&layout, contents).expect("text box");
    let p_box = find_box_for_node(&layout, p).expect("p box");

    assert_eq!(text_box.content().height, 12.0);
    assert_eq!(p_box.content().height, 12.0);
}

#[test]
fn line_height_lengths_inherit_unchanged_across_font_size_changes() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(
        &mut document,
        html,
        "body",
        &[("style", "margin:0;font-size:10px;line-height:20px")],
    );
    let p = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;font-size:40px")],
    );
    let contents = text(&mut document, p, "x");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let text_box = find_box_for_node(&layout, contents).expect("text box");
    assert_eq!(text_box.content().height, 20.0);
}

#[test]
fn unitless_line_height_scales_with_each_font_size() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(
        &mut document,
        html,
        "body",
        &[("style", "margin:0;font-size:10px;line-height:2")],
    );
    let p = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;font-size:20px")],
    );
    let contents = text(&mut document, p, "x");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let text_box = find_box_for_node(&layout, contents).expect("text box");
    assert_eq!(text_box.content().height, 40.0);
}

#[test]
fn min_and_max_width_constrain_block_widths() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let raised = element(
        &mut document,
        body,
        "div",
        &[("style", "margin:0;width:50px;min-width:80px")],
    );
    let capped = element(
        &mut document,
        body,
        "div",
        &[("style", "margin:0;width:150px;max-width:100px")],
    );
    let percent_max = element(
        &mut document,
        body,
        "div",
        &[("style", "margin:0;width:150px;max-width:40%")],
    );
    let percent_min = element(
        &mut document,
        body,
        "div",
        &[("style", "margin:0;width:10px;min-width:25%")],
    );
    let auto_capped = element(
        &mut document,
        body,
        "div",
        &[("style", "margin:0;max-width:120px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    let width = |node| {
        find_box_for_node(&layout, node)
            .expect("box")
            .content()
            .width
    };

    assert_eq!(width(raised), 80.0);
    assert_eq!(width(capped), 100.0);
    assert_eq!(width(percent_max), 80.0);
    assert_eq!(width(percent_min), 50.0);
    assert_eq!(width(auto_capped), 120.0);
}

#[test]
fn min_and_max_width_respect_box_sizing() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let capped = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "margin:0;padding:10px;border:5px solid #000;box-sizing:border-box;\
             width:150px;max-width:120px",
        )],
    );
    let raised = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "margin:0;padding:10px;border:5px solid #000;box-sizing:border-box;\
             width:10px;min-width:100px",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 300.0);
    let boxes = |node| find_box_for_node(&layout, node).expect("box");

    assert_eq!(boxes(capped).content().width, 90.0);
    assert_eq!(boxes(capped).border_box().width, 120.0);
    assert_eq!(boxes(raised).content().width, 70.0);
    assert_eq!(boxes(raised).border_box().width, 100.0);
}

#[test]
fn min_and_max_width_constrain_inline_images() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let wide = element(&mut document, body, "div", &[("style", "margin:0")]);
    let capped = element(
        &mut document,
        wide,
        "img",
        &[("style", "margin:0;max-width:100%")],
    );
    let narrow = element(&mut document, body, "div", &[("style", "margin:0")]);
    let raised = element(
        &mut document,
        narrow,
        "img",
        &[("style", "margin:0;width:4px;min-width:20px")],
    );
    let image = || {
        Arc::new(ImageData {
            width: 200,
            height: 100,
            pixels: Arc::from(vec![0u8; 200 * 100 * 4]),
        })
    };
    let images = HashMap::from([(capped, image()), (raised, image())]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build_with_images(&document, &styles, 100.0, &images);
    let size = |node| {
        let b = find_box_for_node(&layout, node).expect("image box");
        (b.content().width, b.content().height)
    };

    assert_eq!(size(capped), (100.0, 50.0));
    assert_eq!(size(raised), (20.0, 10.0));
}

#[test]
fn measures_text_with_the_provided_engine() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let p = element(&mut document, body, "p", &[("style", "margin:0")]);
    let t = text(&mut document, p, "Hello");

    let styles = StyleTree::compute(&document, &[]);
    let engine = TextEngine::embedded();
    let expected = engine.text_width("Hello", nav_text::TextStyle::new(16.0));
    let layout = LayoutTree::build_with_images_and_text(
        &document,
        &styles,
        800.0,
        &HashMap::new(),
        Arc::new(engine),
    );

    let text_box = find_box_for_node(&layout, t).expect("text box");
    assert!((text_box.content().width - expected).abs() < 0.01);
    assert!(!layout.text_engine().is_bitmap());
}

#[test]
fn auto_margins_center_a_fixed_width_block() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let centered = element(
        &mut document,
        body,
        "div",
        &[("style", "margin:0 auto;width:100px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    let b = find_box_for_node(&layout, centered).expect("box");

    assert_eq!(b.content().x, 50.0);
    assert_eq!(b.content().width, 100.0);
    assert_eq!(b.margin().left, 50.0);
    assert_eq!(b.margin().right, 50.0);
}

#[test]
fn a_single_auto_margin_absorbs_the_free_space() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let right_aligned = element(
        &mut document,
        body,
        "div",
        &[("style", "margin-left:auto;margin-right:0;width:120px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    let b = find_box_for_node(&layout, right_aligned).expect("box");

    assert_eq!(b.margin().left, 80.0);
    assert_eq!(b.content().x, 80.0);
    assert_eq!(b.content().width, 120.0);
}

#[test]
fn auto_margins_center_a_max_width_limited_block() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let limited = element(
        &mut document,
        body,
        "div",
        &[("style", "margin:0 auto;max-width:120px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    let b = find_box_for_node(&layout, limited).expect("box");

    assert_eq!(b.content().width, 120.0);
    assert_eq!(b.margin().left, 40.0);
    assert_eq!(b.margin().right, 40.0);
    assert_eq!(b.content().x, 40.0);
}

#[test]
fn auto_margins_account_for_padding_and_border() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let padded = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "margin:0 auto;width:100px;padding:10px;border:5px solid #000",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    let b = find_box_for_node(&layout, padded).expect("box");

    // Border box is 130 px wide, so each auto margin takes 35 px.
    assert_eq!(b.margin().left, 35.0);
    assert_eq!(b.content().x, 50.0);
    assert_eq!(b.border_box().x, 35.0);
    assert_eq!(b.border_box().width, 130.0);
}

#[test]
fn vertical_auto_margins_resolve_to_zero() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let block = element(
        &mut document,
        body,
        "div",
        &[("style", "margin:auto;width:50px;height:20px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    let b = find_box_for_node(&layout, block).expect("box");

    assert_eq!(b.margin().top, 0.0);
    assert_eq!(b.margin().bottom, 0.0);
    assert_eq!(b.content().x, 75.0);
    assert_eq!(b.content().y, 0.0);
}

#[test]
fn inline_blocks_flow_inline_and_wrap() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let first = element(
        &mut document,
        body,
        "span",
        &[("style", "display:inline-block;width:40px;height:20px")],
    );
    let second = element(
        &mut document,
        body,
        "span",
        &[("style", "display:inline-block;width:40px;height:20px")],
    );
    let third = element(
        &mut document,
        body,
        "span",
        &[("style", "display:inline-block;width:40px;height:20px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 100.0);
    let rect = |node| {
        let b = find_box_for_node(&layout, node).expect("box");
        (
            b.content().x,
            b.content().y,
            b.content().width,
            b.content().height,
        )
    };

    assert_eq!(rect(first), (0.0, 0.0, 40.0, 20.0));
    assert_eq!(rect(second), (40.0, 0.0, 40.0, 20.0));
    // The third box does not fit on the first line.
    assert_eq!(rect(third), (0.0, 20.0, 40.0, 20.0));
}

#[test]
fn inline_block_auto_width_shrinks_to_fit_text() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let badge = element(
        &mut document,
        body,
        "span",
        &[("style", "display:inline-block;font-size:16px")],
    );
    text(&mut document, badge, "Hello");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    let expected = layout
        .text_engine()
        .text_width("Hello", nav_text::TextStyle::new(16.0));
    let b = find_box_for_node(&layout, badge).expect("box");

    assert!((b.content().width - expected).abs() < 0.01);
    assert!(b.content().height > 0.0);
}

#[test]
fn inline_block_advances_by_its_margin_box() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let padded = element(
        &mut document,
        body,
        "span",
        &[(
            "style",
            "display:inline-block;width:30px;height:20px;padding:5px;border:2px solid #000",
        )],
    );
    let next = element(
        &mut document,
        body,
        "span",
        &[("style", "display:inline-block;width:20px;height:20px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    let padded_box = find_box_for_node(&layout, padded).expect("box");
    let next_box = find_box_for_node(&layout, next).expect("box");

    assert_eq!(padded_box.border_box().width, 44.0);
    assert_eq!(padded_box.content().x, 7.0);
    assert_eq!(next_box.content().x, 44.0);
}

#[test]
fn inline_block_lays_out_block_children() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "span",
        &[("style", "display:inline-block;width:80px")],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "margin:0;height:10px")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "margin:0;height:12px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    let outer = find_box_for_node(&layout, container).expect("outer");
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(outer.content().width, 80.0);
    assert_eq!(outer.content().height, 22.0);
    assert_eq!(first_box.content().x, 0.0);
    assert_eq!(first_box.content().y, 0.0);
    assert_eq!(first_box.content().width, 80.0);
    assert_eq!(second_box.content().y, 10.0);
}

#[test]
fn percent_height_child_resolves_against_definite_grid_fr_row() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;width:400px;height:200px;grid-template-columns:200px;grid-template-rows:1fr",
        )],
    );
    let item = element(
        &mut document,
        grid,
        "div",
        &[("style", "width:200px;height:100%")],
    );
    let child = element(&mut document, item, "div", &[("style", "height:50%")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let item_box = find_box_for_node(&layout, item).expect("item");
    let child_box = find_box_for_node(&layout, child).expect("child");
    assert_eq!(item_box.content().height, 200.0);
    assert_eq!(child_box.content().height, 100.0);
}

#[test]
fn percent_height_child_resolves_against_definite_grid_row_height() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;width:400px;grid-template-columns:200px;grid-template-rows:200px",
        )],
    );
    let item = element(
        &mut document,
        grid,
        "div",
        &[("style", "width:200px;height:100%")],
    );
    let child = element(&mut document, item, "div", &[("style", "height:50%")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let item_box = find_box_for_node(&layout, item).expect("item");
    let child_box = find_box_for_node(&layout, child).expect("child");
    assert_eq!(item_box.content().height, 200.0);
    assert_eq!(child_box.content().height, 100.0);
}

#[test]
fn percent_height_resolves_through_definite_flex_container_and_item() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let flex = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:400px;height:200px")],
    );
    let item = element(
        &mut document,
        flex,
        "div",
        &[("style", "width:200px;height:50%")],
    );
    let child = element(&mut document, item, "div", &[("style", "height:50%")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let item_box = find_box_for_node(&layout, item).expect("item");
    let child_box = find_box_for_node(&layout, child).expect("child");
    assert_eq!(item_box.content().height, 100.0);
    assert_eq!(child_box.content().height, 50.0);
}

#[test]
fn percent_height_child_resolves_against_definite_flex_item_height() {
    // Spec: % height resolves against containing block height when definite.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let flex = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:400px")],
    );
    let item = element(
        &mut document,
        flex,
        "div",
        &[("style", "width:200px;height:200px")],
    );
    let child = element(&mut document, item, "div", &[("style", "height:50%")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let item_box = find_box_for_node(&layout, item).expect("item");
    let child_box = find_box_for_node(&layout, child).expect("child");
    assert_eq!(item_box.content().height, 200.0);
    assert_eq!(child_box.content().height, 100.0);
}

#[test]
fn percent_width_child_uses_flex_item_containing_block() {
    // Spec: containing block of a block child is the parent's content box.
    // A flex item is the containing block for its descendants.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let flex = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:400px")],
    );
    let item = element(&mut document, flex, "div", &[("style", "width:200px")]);
    let child = element(
        &mut document,
        item,
        "div",
        &[("style", "width:100%;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let item_box = find_box_for_node(&layout, item).expect("item");
    let child_box = find_box_for_node(&layout, child).expect("child");
    assert_eq!(item_box.content().width, 200.0);
    assert_eq!(child_box.content().width, 200.0);
}

#[test]
fn flex_row_justifies_items_with_space_between() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:flex;width:300px;justify-content:space-between",
        )],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px")],
    );
    let third = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let container_box = find_box_for_node(&layout, container).expect("container");
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");
    let third_box = find_box_for_node(&layout, third).expect("third");

    assert!(container_box.is_flex());
    assert_eq!(container_box.content().width, 300.0);
    assert_eq!(container_box.content().height, 10.0);
    assert_eq!(
        first_box.content(),
        nav_layout::Rect {
            x: 0.0,
            y: 0.0,
            width: 50.0,
            height: 10.0
        }
    );
    assert_eq!(
        second_box.content(),
        nav_layout::Rect {
            x: 125.0,
            y: 0.0,
            width: 50.0,
            height: 10.0
        }
    );
    assert_eq!(
        third_box.content(),
        nav_layout::Rect {
            x: 250.0,
            y: 0.0,
            width: 50.0,
            height: 10.0
        }
    );
}

#[test]
fn flex_row_aligns_items_on_the_cross_axis() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:flex;width:150px;height:60px;align-items:center",
        )],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "width:20px;height:20px")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "width:20px;height:40px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(first_box.content().y, 20.0);
    assert_eq!(second_box.content().y, 10.0);
    assert_eq!(first_box.content().x, 0.0);
    assert_eq!(second_box.content().x, 20.0);
}

#[test]
fn flex_row_stretches_items_with_auto_height() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:100px;height:60px")],
    );
    let child = element(&mut document, container, "div", &[("style", "width:20px")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let child_box = find_box_for_node(&layout, child).expect("child");

    assert_eq!(child_box.content().width, 20.0);
    assert_eq!(child_box.content().height, 60.0);
}

#[test]
fn flex_row_reverse_starts_at_the_right_edge() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:flex;flex-direction:row-reverse;width:300px",
        )],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(first_box.content().x, 250.0);
    assert_eq!(second_box.content().x, 200.0);
}

#[test]
fn absolute_boxes_are_removed_from_flow() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "position:relative;width:200px")],
    );
    let first = element(&mut document, container, "div", &[("style", "height:10px")]);
    let absolute = element(
        &mut document,
        container,
        "div",
        &[(
            "style",
            "position:absolute;top:5px;left:30px;width:20px;height:20px",
        )],
    );
    let second = element(&mut document, container, "div", &[("style", "height:10px")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let container_box = find_box_for_node(&layout, container).expect("container");
    let first_box = find_box_for_node(&layout, first).expect("first");
    let absolute_box = find_box_for_node(&layout, absolute).expect("absolute");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(container_box.content().height, 20.0);
    assert_eq!(first_box.content().y, 0.0);
    assert_eq!(second_box.content().y, 10.0);
    assert_eq!(absolute_box.content().x, 30.0);
    assert_eq!(absolute_box.content().y, 5.0);
}

#[test]
fn fixed_boxes_use_the_viewport_for_insets() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let outer = element(&mut document, body, "div", &[("style", "margin-left:20px")]);
    let fixed = element(
        &mut document,
        outer,
        "div",
        &[(
            "style",
            "position:fixed;top:5px;left:10px;width:20px;height:20px",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let fixed_box = find_box_for_node(&layout, fixed).expect("fixed");

    assert_eq!(fixed_box.content().x, 10.0);
    assert_eq!(fixed_box.content().y, 5.0);
}

#[test]
fn absolute_flex_items_do_not_participate_in_line_packing() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:100px")],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "width:30px;height:10px")],
    );
    let absolute = element(
        &mut document,
        container,
        "div",
        &[(
            "style",
            "position:absolute;top:0;left:0;width:50px;height:20px",
        )],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "width:30px;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let container_box = find_box_for_node(&layout, container).expect("container");
    let first_box = find_box_for_node(&layout, first).expect("first");
    let absolute_box = find_box_for_node(&layout, absolute).expect("absolute");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(container_box.content().height, 10.0);
    assert_eq!(first_box.content().x, 0.0);
    assert_eq!(second_box.content().x, 30.0);
    assert_eq!(absolute_box.content().x, 0.0);
    assert_eq!(absolute_box.content().y, 0.0);
}

#[test]
fn flex_row_wraps_items_onto_multiple_lines() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;flex-wrap:wrap;width:100px")],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "width:40px;height:10px")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "width:40px;height:10px")],
    );
    let third = element(
        &mut document,
        container,
        "div",
        &[("style", "width:40px;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let container_box = find_box_for_node(&layout, container).expect("container");
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");
    let third_box = find_box_for_node(&layout, third).expect("third");

    assert_eq!(container_box.content().height, 20.0);
    assert_eq!(first_box.content().x, 0.0);
    assert_eq!(first_box.content().y, 0.0);
    assert_eq!(second_box.content().x, 40.0);
    assert_eq!(second_box.content().y, 0.0);
    assert_eq!(third_box.content().x, 0.0);
    assert_eq!(third_box.content().y, 10.0);
}

#[test]
fn flex_column_wraps_into_new_columns() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:flex;flex-direction:column;flex-wrap:wrap;width:100px;height:25px",
        )],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "width:40px;height:10px")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "width:40px;height:10px")],
    );
    let third = element(
        &mut document,
        container,
        "div",
        &[("style", "width:40px;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let container_box = find_box_for_node(&layout, container).expect("container");
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");
    let third_box = find_box_for_node(&layout, third).expect("third");

    assert_eq!(container_box.content().height, 25.0);
    assert_eq!(first_box.content().x, 0.0);
    assert_eq!(first_box.content().y, 0.0);
    assert_eq!(second_box.content().x, 0.0);
    assert_eq!(second_box.content().y, 10.0);
    assert_eq!(third_box.content().x, 50.0);
    assert_eq!(third_box.content().y, 0.0);
}

#[test]
fn flex_row_wrap_reverse_stacks_lines_from_the_bottom() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:flex;flex-wrap:wrap-reverse;width:100px;height:50px",
        )],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "width:40px;height:10px")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "width:40px;height:10px")],
    );
    let third = element(
        &mut document,
        container,
        "div",
        &[("style", "width:40px;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");
    let third_box = find_box_for_node(&layout, third).expect("third");

    // The first line is placed at the cross-end (bottom), the next one above.
    assert_eq!(first_box.content().y, 25.0);
    assert_eq!(second_box.content().y, 25.0);
    assert_eq!(third_box.content().y, 0.0);
}

#[test]
fn flex_row_uses_content_width_for_auto_items() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:300px;justify-content:center")],
    );
    let first = element(&mut document, container, "div", &[]);
    text(&mut document, first, "hi");
    let second = element(&mut document, container, "div", &[]);
    text(&mut document, second, "there");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert!(first_box.content().width > 0.0);
    assert!(second_box.content().width > first_box.content().width);
    let total = first_box.margin_box().width + second_box.margin_box().width;
    assert_eq!(first_box.margin_box().x, (300.0 - total) / 2.0);
    assert_eq!(
        second_box.margin_box().x,
        first_box.margin_box().x + first_box.margin_box().width
    );
}

#[test]
fn flex_column_stacks_and_centers_items() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:flex;flex-direction:column;width:200px;height:100px;\
             justify-content:center;align-items:center",
        )],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "width:40px;height:10px")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "width:60px;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let container_box = find_box_for_node(&layout, container).expect("container");
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(container_box.content().height, 100.0);
    assert_eq!(first_box.content().x, 80.0);
    assert_eq!(first_box.content().y, 40.0);
    assert_eq!(second_box.content().x, 70.0);
    assert_eq!(second_box.content().y, 50.0);
}

#[test]
fn flex_column_stretches_auto_width_items() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;flex-direction:column;width:120px")],
    );
    let first = element(&mut document, container, "div", &[("style", "height:10px")]);
    let second = element(&mut document, container, "div", &[("style", "height:20px")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let container_box = find_box_for_node(&layout, container).expect("container");
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(container_box.content().height, 30.0);
    assert_eq!(first_box.content().width, 120.0);
    assert_eq!(second_box.content().width, 120.0);
    assert_eq!(first_box.content().y, 0.0);
    assert_eq!(second_box.content().y, 10.0);
}

#[test]
fn flex_column_reverse_starts_at_the_bottom() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:flex;flex-direction:column-reverse;width:100px;height:100px",
        )],
    );
    let first = element(&mut document, container, "div", &[("style", "height:20px")]);
    let second = element(&mut document, container, "div", &[("style", "height:20px")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(first_box.content().y, 80.0);
    assert_eq!(second_box.content().y, 60.0);
}

#[test]
fn column_flex_uses_its_widest_child_for_shrink_to_fit() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let inline = element(
        &mut document,
        body,
        "div",
        &[("style", "display:inline-block")],
    );
    let column = element(
        &mut document,
        inline,
        "div",
        &[(
            "style",
            "display:flex;flex-direction:column;align-items:flex-start",
        )],
    );
    let first = element(&mut document, column, "div", &[]);
    let second = element(&mut document, column, "div", &[]);
    text(&mut document, first, "abc");
    text(&mut document, second, "abcdefgh");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let inline_box = find_box_for_node(&layout, inline).expect("inline");

    // "abcdefgh" is 8 * 16 * 0.6 = 76.8 px; a row would sum both children.
    assert!((inline_box.content().width - 76.8).abs() < 0.01);
}

#[test]
fn flex_row_grows_items_from_free_space() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:300px")],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px;flex-grow:1")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let container_box = find_box_for_node(&layout, container).expect("container");
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(container_box.content().height, 10.0);
    assert_eq!(first_box.content().width, 250.0);
    assert_eq!(second_box.content().width, 50.0);
    assert_eq!(second_box.content().x, 250.0);
}

#[test]
fn flex_row_grows_items_proportionally() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:300px")],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px;flex-grow:1")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px;flex-grow:2")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert!((first_box.content().width - 116.666_67).abs() < 0.01);
    assert!((second_box.content().width - 183.333_33).abs() < 0.01);
    assert!((second_box.content().x - 116.666_67).abs() < 0.01);
}

#[test]
fn flex_row_shrinks_items_to_fit() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:100px")],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "width:80px;height:10px")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "width:80px;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(first_box.content().width, 50.0);
    assert_eq!(second_box.content().width, 50.0);
    assert_eq!(second_box.content().x, 50.0);
}

#[test]
fn flex_shrink_zero_keeps_the_item_size() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:100px")],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "width:80px;height:10px;flex-shrink:0")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "width:80px;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(first_box.content().width, 80.0);
    assert_eq!(second_box.content().width, 20.0);
    assert_eq!(second_box.content().x, 80.0);
}

#[test]
fn flex_column_grows_items_to_fill_the_height() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:flex;flex-direction:column;width:100px;height:100px",
        )],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "height:20px;flex-grow:1")],
    );
    let second = element(&mut document, container, "div", &[("style", "height:20px")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(first_box.content().height, 80.0);
    assert_eq!(second_box.content().height, 20.0);
    assert_eq!(second_box.content().y, 80.0);
}

#[test]
fn flex_column_does_not_grow_with_an_auto_height() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;flex-direction:column;width:100px")],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "height:20px;flex-grow:1")],
    );
    let second = element(&mut document, container, "div", &[("style", "height:20px")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let container_box = find_box_for_node(&layout, container).expect("container");
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(container_box.content().height, 40.0);
    assert_eq!(first_box.content().height, 20.0);
    assert_eq!(second_box.content().height, 20.0);
}

#[test]
fn flex_row_applies_a_column_gap() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:300px;gap:10px")],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(first_box.content().x, 0.0);
    assert_eq!(second_box.content().x, 60.0);
    assert_eq!(first_box.content().width, 50.0);
}

#[test]
fn flex_gap_leaves_free_space_for_justify_content() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:flex;width:300px;gap:20px;justify-content:space-between",
        )],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(first_box.content().x, 0.0);
    assert_eq!(second_box.content().x, 250.0);
}

#[test]
fn flex_grow_accounts_for_the_gap_in_the_free_space() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:300px;gap:10px")],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px;flex-grow:1")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(first_box.content().width, 240.0);
    assert_eq!(second_box.content().x, 250.0);
}

#[test]
fn flex_wrap_applies_the_cross_axis_gap_between_lines() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:flex;flex-wrap:wrap;width:100px;gap:10px 5px",
        )],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let container_box = find_box_for_node(&layout, container).expect("container");
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(first_box.content().y, 0.0);
    assert_eq!(second_box.content().y, 20.0);
    assert_eq!(container_box.content().height, 30.0);
}

#[test]
fn flex_column_applies_a_row_gap() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:flex;flex-direction:column;width:100px;gap:5px",
        )],
    );
    let first = element(&mut document, container, "div", &[("style", "height:10px")]);
    let second = element(&mut document, container, "div", &[("style", "height:10px")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(first_box.content().y, 0.0);
    assert_eq!(second_box.content().y, 15.0);
}

#[test]
fn flex_row_align_self_overrides_align_items() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:flex;width:150px;height:60px;align-items:flex-start",
        )],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "width:20px;height:20px;align-self:center")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "width:20px;height:40px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(first_box.content().y, 20.0);
    assert_eq!(second_box.content().y, 0.0);
}

#[test]
fn flex_row_align_self_stretch_overrides_align_items() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:flex;width:100px;height:60px;align-items:center",
        )],
    );
    let child = element(
        &mut document,
        container,
        "div",
        &[("style", "width:20px;align-self:stretch")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let child_box = find_box_for_node(&layout, child).expect("child");

    assert_eq!(child_box.content().height, 60.0);
}

#[test]
fn flex_column_align_self_stretch_overrides_align_items() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:flex;flex-direction:column;width:120px;align-items:flex-start",
        )],
    );
    let stretched = element(
        &mut document,
        container,
        "div",
        &[("style", "align-self:stretch")],
    );
    let kept = element(
        &mut document,
        container,
        "div",
        &[("style", "width:30px;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let stretched_box = find_box_for_node(&layout, stretched).expect("stretched");
    let kept_box = find_box_for_node(&layout, kept).expect("kept");

    assert_eq!(stretched_box.content().width, 120.0);
    assert_eq!(kept_box.content().width, 30.0);
}

#[test]
fn flex_column_align_self_end_avoids_stretching() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:flex;flex-direction:column;width:120px;align-items:stretch",
        )],
    );
    let child = element(
        &mut document,
        container,
        "div",
        &[("style", "width:40px;height:10px;align-self:flex-end")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let child_box = find_box_for_node(&layout, child).expect("child");

    assert_eq!(child_box.content().width, 40.0);
    assert_eq!(child_box.content().x, 80.0);
}

#[test]
fn flex_row_honors_order() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:300px")],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px;order:2")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px;order:0")],
    );
    let third = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px;order:1")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");
    let third_box = find_box_for_node(&layout, third).expect("third");

    assert_eq!(second_box.content().x, 0.0);
    assert_eq!(third_box.content().x, 50.0);
    assert_eq!(first_box.content().x, 100.0);
}

#[test]
fn flex_row_keeps_document_order_for_equal_order_values() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:300px")],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(first_box.content().x, 0.0);
    assert_eq!(second_box.content().x, 50.0);
}

#[test]
fn flex_row_negative_order_moves_the_item_first() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:300px")],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px;order:1")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "width:50px;height:10px;order:-1")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(second_box.content().x, 0.0);
    assert_eq!(first_box.content().x, 50.0);
}

#[test]
fn absolute_boxes_use_the_nearest_positioned_ancestor() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let outer = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "position:relative;width:200px;height:100px;margin-left:20px",
        )],
    );
    let inner = element(
        &mut document,
        outer,
        "div",
        &[("style", "width:100px;height:50px")],
    );
    let absolute = element(
        &mut document,
        inner,
        "div",
        &[(
            "style",
            "position:absolute;right:0;bottom:0;width:20px;height:20px",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let absolute_box = find_box_for_node(&layout, absolute).expect("absolute");

    assert_eq!(absolute_box.content().x, 200.0);
    assert_eq!(absolute_box.content().y, 80.0);
}

#[test]
fn absolute_boxes_fall_back_to_the_initial_containing_block() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(&mut document, body, "div", &[("style", "width:100px")]);
    let absolute = element(
        &mut document,
        container,
        "div",
        &[(
            "style",
            "position:absolute;right:10px;top:0;width:20px;height:20px",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let absolute_box = find_box_for_node(&layout, absolute).expect("absolute");

    assert_eq!(absolute_box.content().x, 770.0);
}

#[test]
fn relative_offsets_do_not_affect_the_flow() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(&mut document, body, "div", &[("style", "width:100px")]);
    let first = element(
        &mut document,
        container,
        "div",
        &[(
            "style",
            "position:relative;top:10px;left:15px;width:20px;height:10px",
        )],
    );
    let second = element(&mut document, container, "div", &[("style", "height:10px")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let container_box = find_box_for_node(&layout, container).expect("container");
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(container_box.content().height, 20.0);
    assert_eq!(first_box.content().x, 15.0);
    assert_eq!(first_box.content().y, 10.0);
    assert_eq!(second_box.content().y, 10.0);
}

#[test]
fn relative_offsets_accept_right_and_bottom() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(&mut document, body, "div", &[("style", "width:100px")]);
    let child = element(
        &mut document,
        container,
        "div",
        &[(
            "style",
            "position:relative;right:5px;bottom:3px;width:20px;height:10px",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let child_box = find_box_for_node(&layout, child).expect("child");

    assert_eq!(child_box.content().x, -5.0);
    assert_eq!(child_box.content().y, -3.0);
}

#[test]
fn absolute_boxes_shrink_to_fit_around_their_content() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(&mut document, body, "div", &[("style", "width:300px")]);
    let absolute = element(
        &mut document,
        container,
        "div",
        &[("style", "position:absolute;top:0;left:10px")],
    );
    let content = element(
        &mut document,
        absolute,
        "div",
        &[("style", "width:60px;height:20px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let absolute_box = find_box_for_node(&layout, absolute).expect("absolute");
    let content_box = find_box_for_node(&layout, content).expect("content");

    assert_eq!(absolute_box.content().x, 10.0);
    assert_eq!(absolute_box.content().width, 60.0);
    assert_eq!(content_box.content().width, 60.0);
}

#[test]
fn absolute_boxes_keep_an_explicit_width() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(&mut document, body, "div", &[("style", "width:300px")]);
    let absolute = element(
        &mut document,
        container,
        "div",
        &[(
            "style",
            "position:absolute;top:0;left:10px;width:40px;height:20px",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let absolute_box = find_box_for_node(&layout, absolute).expect("absolute");

    assert_eq!(absolute_box.content().width, 40.0);
}

#[test]
fn flex_basis_sets_the_item_main_size() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:300px")],
    );
    let item = element(
        &mut document,
        container,
        "div",
        &[("style", "flex-basis:120px;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let item_box = find_box_for_node(&layout, item).expect("item");

    assert_eq!(item_box.content().width, 120.0);
}

#[test]
fn flex_shorthand_uses_a_zero_basis_and_shares_the_free_space() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:300px")],
    );
    let first = element(
        &mut document,
        container,
        "div",
        &[("style", "flex:1;height:10px")],
    );
    let second = element(
        &mut document,
        container,
        "div",
        &[("style", "flex:1;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");

    assert_eq!(first_box.content().width, 150.0);
    assert_eq!(second_box.content().x, 150.0);
    assert_eq!(second_box.content().width, 150.0);
}

#[test]
fn flex_none_keeps_the_content_size() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:300px")],
    );
    let item = element(
        &mut document,
        container,
        "div",
        &[("style", "flex:none;width:40px;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let item_box = find_box_for_node(&layout, item).expect("item");

    assert_eq!(item_box.content().width, 40.0);
}

#[test]
fn flex_basis_percentage_resolves_against_the_container_width() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:300px")],
    );
    let item = element(
        &mut document,
        container,
        "div",
        &[("style", "flex:0 1 50%;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let item_box = find_box_for_node(&layout, item).expect("item");

    assert_eq!(item_box.content().width, 150.0);
}

#[test]
fn flex_basis_sets_the_main_size_in_a_column() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;flex-direction:column;width:300px")],
    );
    let item = element(
        &mut document,
        container,
        "div",
        &[("style", "flex-basis:40px;width:20px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let item_box = find_box_for_node(&layout, item).expect("item");

    assert_eq!(item_box.content().height, 40.0);
}

#[test]
fn resolves_calc_widths_against_the_containing_block() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(
        &mut document,
        html,
        "body",
        &[("style", "margin:0;width:200px")],
    );
    let child = element(
        &mut document,
        body,
        "div",
        &[("style", "width:calc(50% + 20px)")],
    );
    text(&mut document, child, "x");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let body_box = find_box_for_node(&layout, body).expect("body box");
    let child_box = find_box_for_node(&layout, child).expect("child box");

    assert_eq!(body_box.content().width, 200.0);
    assert_eq!(child_box.content().width, 120.0);
}

#[test]
fn resolves_calc_flex_basis_against_the_container_width() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:200px")],
    );
    let child = element(
        &mut document,
        container,
        "div",
        &[("style", "flex:0 0 calc(25% + 10px)")],
    );
    text(&mut document, child, "x");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let child_box = find_box_for_node(&layout, child).expect("child box");

    assert_eq!(child_box.content().width, 60.0);
}

#[test]
fn resolves_math_widths_and_min_max_against_the_containing_block() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(
        &mut document,
        html,
        "body",
        &[("style", "margin:0;width:400px")],
    );
    let capped = element(
        &mut document,
        body,
        "div",
        &[("style", "width:min(100%, 250px)")],
    );
    let clamped = element(
        &mut document,
        body,
        "div",
        &[("style", "width:clamp(100px, 20rem, 50%)")],
    );
    text(&mut document, capped, "x");
    text(&mut document, clamped, "x");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    assert_eq!(
        find_box_for_node(&layout, capped)
            .expect("capped box")
            .content()
            .width,
        250.0
    );
    assert_eq!(
        find_box_for_node(&layout, clamped)
            .expect("clamped box")
            .content()
            .width,
        200.0
    );
}

#[test]
fn resolves_math_flex_basis_against_the_container_width() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:400px")],
    );
    let child = element(
        &mut document,
        container,
        "div",
        &[("style", "flex:0 0 min(30%, 100px)")],
    );
    text(&mut document, child, "x");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    assert_eq!(
        find_box_for_node(&layout, child)
            .expect("child box")
            .content()
            .width,
        100.0
    );
}

#[test]
fn lays_out_grid_columns_gaps_and_auto_placement() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;width:320px;grid-template-columns:repeat(3, 1fr);column-gap:10px;row-gap:20px",
        )],
    );
    let mut cells = Vec::new();
    for value in ["a", "b", "c", "d", "e", "f"] {
        let cell = element(&mut document, grid, "div", &[]);
        text(&mut document, cell, value);
        cells.push(cell);
    }

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let boxes: Vec<_> = cells
        .iter()
        .map(|&cell| find_box_for_node(&layout, cell).expect("cell box"))
        .collect();
    assert_eq!(boxes[0].content().width, 100.0);
    assert_eq!(boxes[1].content().x, 110.0);
    assert_eq!(boxes[2].content().x, 220.0);
    assert_eq!(boxes[3].content().y, 39.2);
    assert_eq!(
        find_box_for_node(&layout, grid)
            .expect("grid box")
            .content()
            .height,
        58.4
    );
}

#[test]
fn lays_out_fixed_and_fractional_grid_columns() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;width:340px;grid-template-columns:100px 1fr 2fr;column-gap:10px",
        )],
    );
    let first = element(&mut document, grid, "div", &[]);
    let second = element(&mut document, grid, "div", &[]);
    let third = element(&mut document, grid, "div", &[]);
    for cell in [first, second, third] {
        text(&mut document, cell, "x");
    }

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let first_box = find_box_for_node(&layout, first).expect("first box");
    let second_box = find_box_for_node(&layout, second).expect("second box");
    let third_box = find_box_for_node(&layout, third).expect("third box");
    assert_eq!(first_box.content().width, 100.0);
    assert!((second_box.content().width - 220.0 / 3.0).abs() < 0.01);
    assert!((third_box.content().width - 440.0 / 3.0).abs() < 0.01);
    assert_eq!(third_box.content().x, 100.0 + 10.0 + 220.0 / 3.0 + 10.0);
}

#[test]
fn lays_out_grid_item_spans_and_stretches_auto_heights() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;width:200px;grid-template-columns:repeat(2, 100px);grid-template-rows:20px 20px",
        )],
    );
    let spanning = element(&mut document, grid, "div", &[("style", "grid-row:span 2")]);
    let beside = element(&mut document, grid, "div", &[]);
    let below = element(
        &mut document,
        grid,
        "div",
        &[("style", "grid-column:span 2")],
    );
    text(&mut document, spanning, "left");
    text(&mut document, beside, "right");
    text(&mut document, below, "wide");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let spanning_box = find_box_for_node(&layout, spanning).expect("spanning box");
    let beside_box = find_box_for_node(&layout, beside).expect("beside box");
    let below_box = find_box_for_node(&layout, below).expect("below box");
    assert_eq!(spanning_box.content().height, 40.0);
    assert_eq!(beside_box.content().x, 100.0);
    assert_eq!(below_box.content().y, 40.0);
    assert_eq!(below_box.content().width, 200.0);
}

#[test]
fn grid_spanning_item_does_not_inflate_min_content_sibling_rows() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;width:800px;grid-template-columns:600px 200px;grid-template-rows:min-content min-content min-content 1fr;grid-template-areas:'titlebar-cx .' 'titlebar columnEnd' 'toolbar columnEnd' 'content columnEnd'",
        )],
    );
    let title = element(&mut document, grid, "div", &[("style", "grid-area:titlebar;height:40px")]);
    let toolbar = element(&mut document, grid, "div", &[("style", "grid-area:toolbar")]);
    let toolbar_inner = element(&mut document, toolbar, "div", &[("style", "height:20px")]);
    let column_end = element(&mut document, grid, "div", &[("style", "grid-area:columnEnd;width:200px")]);
    let column_end_inner = element(&mut document, column_end, "div", &[("style", "height:400px")]);
    let content = element(&mut document, grid, "div", &[("style", "grid-area:content;height:100px")]);
    text(&mut document, title, "title");
    text(&mut document, toolbar_inner, "toolbar");
    text(&mut document, column_end_inner, "end");
    text(&mut document, content, "content");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 900.0);

    let title_box = find_box_for_node(&layout, title).expect("title box");
    let toolbar_box = find_box_for_node(&layout, toolbar).expect("toolbar box");
    let content_box = find_box_for_node(&layout, content).expect("content box");
    assert_eq!(title_box.content().y, 0.0);
    assert_eq!(title_box.content().height, 40.0);
    assert_eq!(toolbar_box.content().y, 40.0);
    assert_eq!(toolbar_box.content().height, 20.0);
    assert_eq!(content_box.content().y, 60.0);
}

#[test]
fn places_explicit_grid_items_and_skips_their_cells() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;width:300px;grid-template-columns:repeat(3, 100px);grid-template-rows:20px 20px",
        )],
    );
    let wide = element(
        &mut document,
        grid,
        "div",
        &[("style", "grid-row:1;grid-column:1 / 3")],
    );
    let right = element(
        &mut document,
        grid,
        "div",
        &[("style", "grid-row:1;grid-column:3 / 4")],
    );
    let next = element(&mut document, grid, "div", &[]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let wide_box = find_box_for_node(&layout, wide).expect("wide box");
    let right_box = find_box_for_node(&layout, right).expect("right box");
    let next_box = find_box_for_node(&layout, next).expect("next box");
    assert_eq!(wide_box.content().x, 0.0);
    assert_eq!(wide_box.content().width, 200.0);
    assert_eq!(right_box.content().x, 200.0);
    assert_eq!(right_box.content().width, 100.0);
    assert_eq!(next_box.content().x, 0.0);
    assert_eq!(next_box.content().y, 20.0);
}

#[test]
fn spans_the_whole_grid_with_negative_lines() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;width:300px;grid-template-columns:repeat(3, 100px)",
        )],
    );
    let full = element(
        &mut document,
        grid,
        "div",
        &[("style", "grid-column:1 / -1")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let full_box = find_box_for_node(&layout, full).expect("full box");
    assert_eq!(full_box.content().width, 300.0);
}

#[test]
fn fills_columns_with_auto_repeat() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;width:320px;grid-template-columns:repeat(auto-fill, minmax(100px, 1fr))",
        )],
    );
    let mut cells = Vec::new();
    for value in ["a", "b", "c"] {
        let cell = element(&mut document, grid, "div", &[]);
        text(&mut document, cell, value);
        cells.push(cell);
    }

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    // 320px fits three 100px columns; `1fr` stretches each to 106.67px.
    let boxes: Vec<_> = cells
        .iter()
        .map(|&cell| find_box_for_node(&layout, cell).expect("cell box"))
        .collect();
    assert!((boxes[0].content().width - 320.0 / 3.0).abs() < 0.01);
    assert!((boxes[1].content().x - 320.0 / 3.0).abs() < 0.01);
    assert!((boxes[2].content().x - 2.0 * 320.0 / 3.0).abs() < 0.01);
    assert_eq!(boxes[0].content().y, boxes[1].content().y);
}

#[test]
fn honors_minmax_column_minimum() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;width:400px;grid-template-columns:minmax(250px, 1fr) 1fr",
        )],
    );
    let first = element(&mut document, grid, "div", &[]);
    let second = element(&mut document, grid, "div", &[]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    // The 250px minimum is reserved, then leftover space splits by `fr`.
    let first_box = find_box_for_node(&layout, first).expect("first box");
    let second_box = find_box_for_node(&layout, second).expect("second box");
    assert!((first_box.content().width - 325.0).abs() < 0.01);
    assert!((second_box.content().width - 75.0).abs() < 0.01);
}

#[test]
fn resolves_math_lengths_in_grid_columns() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;width:300px;grid-template-columns:minmax(min(100%, 200px), 1fr) 1fr",
        )],
    );
    let first = element(&mut document, grid, "div", &[]);
    let second = element(&mut document, grid, "div", &[]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    // min(100%, 200px) resolves to 200px, then leftover space splits by `fr`.
    let first_box = find_box_for_node(&layout, first).expect("first box");
    let second_box = find_box_for_node(&layout, second).expect("second box");
    assert!((first_box.content().width - 250.0).abs() < 0.01);
    assert!((second_box.content().width - 50.0).abs() < 0.01);
}

#[test]
fn justifies_grid_items_horizontally_within_cells() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;width:300px;grid-template-columns:150px 150px",
        )],
    );
    let centered = element(
        &mut document,
        grid,
        "div",
        &[("style", "width:60px;justify-self:center")],
    );
    let ended = element(
        &mut document,
        grid,
        "div",
        &[("style", "width:60px;justify-self:end")],
    );
    let started = element(
        &mut document,
        grid,
        "div",
        &[("style", "width:60px;justify-self:start")],
    );
    let stretched = element(&mut document, grid, "div", &[]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    // Cell 0: free space (150 - 60) is split around the centered item.
    let centered_box = find_box_for_node(&layout, centered).expect("centered box");
    assert!((centered_box.content().x - 45.0).abs() < 0.01);
    // Cell 1 starts at x=150; `end` pushes the item to its right edge.
    let ended_box = find_box_for_node(&layout, ended).expect("ended box");
    assert!((ended_box.content().x - 240.0).abs() < 0.01);
    // Default `normal` alignment stretches the auto-width item across its cell.
    let started_box = find_box_for_node(&layout, started).expect("started box");
    assert_eq!(started_box.content().x, 0.0);
    let stretched_box = find_box_for_node(&layout, stretched).expect("stretched box");
    assert!((stretched_box.content().width - 150.0).abs() < 0.01);
}

#[test]
fn distributes_fixed_grid_columns_with_justify_content() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let centered = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;width:300px;justify-content:center;grid-template-columns:50px 50px",
        )],
    );
    let center_first = element(&mut document, centered, "div", &[]);
    let center_second = element(&mut document, centered, "div", &[]);
    let spaced = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;width:300px;justify-content:space-between;grid-template-columns:50px 50px",
        )],
    );
    let spaced_first = element(&mut document, spaced, "div", &[]);
    let spaced_second = element(&mut document, spaced, "div", &[]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    // 200px of free space split on both sides of the centered pair.
    let first = find_box_for_node(&layout, center_first).expect("center first");
    let second = find_box_for_node(&layout, center_second).expect("center second");
    assert!((first.content().x - 100.0).abs() < 0.01);
    assert!((second.content().x - 150.0).abs() < 0.01);
    assert!((first.content().width - 50.0).abs() < 0.01);

    // The pair spans the row and the free space becomes one large gap.
    let first = find_box_for_node(&layout, spaced_first).expect("spaced first");
    let second = find_box_for_node(&layout, spaced_second).expect("spaced second");
    assert!(first.content().x.abs() < 0.01);
    assert!((second.content().x - 250.0).abs() < 0.01);
}

#[test]
fn dense_grid_auto_flow_backfills_holes() {
    fn build(dense: bool) -> (LayoutTree, NodeId, NodeId, NodeId) {
        let mut document = Document::new();
        let root = document.root();
        let html = element(&mut document, root, "html", &[]);
        let body = element(&mut document, html, "body", &[("style", "margin:0")]);
        let flow = if dense { "row dense" } else { "row" };
        let grid = element(
            &mut document,
            body,
            "div",
            &[(
                "style",
                &format!(
                    "display:grid;width:150px;grid-auto-flow:{flow};grid-template-columns:50px 50px 50px"
                ),
            )],
        );
        let first = element(
            &mut document,
            grid,
            "div",
            &[("style", "height:10px;grid-column:span 2")],
        );
        let second = element(
            &mut document,
            grid,
            "div",
            &[("style", "height:10px;grid-column:span 2")],
        );
        let third = element(&mut document, grid, "div", &[("style", "height:10px")]);
        let styles = StyleTree::compute(&document, &[]);
        let layout = LayoutTree::build(&document, &styles, 800.0);
        (layout, first, second, third)
    }

    let (layout, _, _, third) = build(false);
    let third = find_box_for_node(&layout, third).expect("sparse third");
    // The sparse cursor leaves row 0, column 2 unused.
    assert!((third.content().y - 10.0).abs() < 0.01);
    assert!((third.content().x - 100.0).abs() < 0.01);

    let (layout, _, second, third) = build(true);
    let second = find_box_for_node(&layout, second).expect("dense second");
    let third = find_box_for_node(&layout, third).expect("dense third");
    // A two-column item cannot fit in the last cell, so it moves to row 1...
    assert!((second.content().y - 10.0).abs() < 0.01);
    assert_eq!(second.content().x, 0.0);
    // ...and the following one-column item fills the hole in row 0.
    assert_eq!(third.content().y, 0.0);
    assert!((third.content().x - 100.0).abs() < 0.01);
}

#[test]
fn places_items_in_named_grid_areas() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;width:300px;grid-template-columns:repeat(3, 100px);grid-template-rows:20px 20px 20px;grid-template-areas:\"header header header\" \"sidebar main main\"",
        )],
    );
    let header = element(&mut document, grid, "div", &[("style", "grid-area:header")]);
    let sidebar = element(
        &mut document,
        grid,
        "div",
        &[("style", "grid-area:sidebar")],
    );
    let main = element(&mut document, grid, "div", &[("style", "grid-area:main")]);
    let auto = element(&mut document, grid, "div", &[]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let header_box = find_box_for_node(&layout, header).expect("header box");
    assert_eq!(header_box.content().x, 0.0);
    assert_eq!(header_box.content().width, 300.0);
    assert_eq!(header_box.content().y, 0.0);

    let sidebar_box = find_box_for_node(&layout, sidebar).expect("sidebar box");
    assert_eq!(sidebar_box.content().x, 0.0);
    assert_eq!(sidebar_box.content().width, 100.0);
    assert_eq!(sidebar_box.content().y, 20.0);

    let main_box = find_box_for_node(&layout, main).expect("main box");
    assert_eq!(main_box.content().x, 100.0);
    assert_eq!(main_box.content().width, 200.0);
    assert_eq!(main_box.content().y, 20.0);

    // Auto-placement skips the cells occupied by named areas.
    let auto_box = find_box_for_node(&layout, auto).expect("auto box");
    assert_eq!(auto_box.content().x, 0.0);
    assert_eq!(auto_box.content().y, 40.0);
}

#[test]
fn distributes_fractional_grid_rows_in_a_definite_height() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;width:100px;height:120px;grid-template-rows:1fr 2fr",
        )],
    );
    let first = element(&mut document, grid, "div", &[]);
    let second = element(&mut document, grid, "div", &[]);
    text(&mut document, first, "a");
    text(&mut document, second, "b");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let first_box = find_box_for_node(&layout, first).expect("first box");
    let second_box = find_box_for_node(&layout, second).expect("second box");
    assert_eq!(first_box.content().height, 40.0);
    assert_eq!(second_box.content().y, 40.0);
    assert_eq!(second_box.content().height, 80.0);
    assert_eq!(
        find_box_for_node(&layout, grid)
            .expect("grid box")
            .content()
            .height,
        120.0
    );
}

#[test]
fn collapses_adjacent_sibling_margins() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let first = element(
        &mut document,
        body,
        "div",
        &[("style", "height:10px;margin-bottom:20px")],
    );
    let second = element(
        &mut document,
        body,
        "div",
        &[("style", "height:10px;margin-top:30px;margin-bottom:20px")],
    );
    let third = element(
        &mut document,
        body,
        "div",
        &[("style", "height:10px;margin-top:-4px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let first_box = find_box_for_node(&layout, first).expect("first box");
    let second_box = find_box_for_node(&layout, second).expect("second box");
    let third_box = find_box_for_node(&layout, third).expect("third box");
    // Adjacent margins collapse to the larger one, not their sum.
    assert_eq!(first_box.content().y, 0.0);
    assert_eq!(second_box.content().y, 40.0);
    // A negative margin reduces the collapsed gap: 20 + (-4) = 16.
    assert_eq!(third_box.content().y, 66.0);
}

#[test]
fn empties_collapse_their_own_margins_and_neighbours() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let first = element(
        &mut document,
        body,
        "div",
        &[("style", "height:10px;margin-bottom:5px")],
    );
    let empty = element(&mut document, body, "div", &[("style", "margin:20px 0")]);
    let second = element(
        &mut document,
        body,
        "div",
        &[("style", "height:10px;margin-top:5px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let first_box = find_box_for_node(&layout, first).expect("first box");
    let empty_box = find_box_for_node(&layout, empty).expect("empty box");
    let second_box = find_box_for_node(&layout, second).expect("second box");
    assert_eq!(empty_box.content().height, 0.0);
    // 5, 20, 20 and 5 collapse into a single 20px gap.
    assert_eq!(second_box.content().y, 30.0);
    // The empty box does not advance the flow.
    assert_eq!(second_box.content().y, first_box.content().height + 20.0);
}

#[test]
fn collapses_parent_top_margin_with_first_child() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let parent = element(&mut document, body, "div", &[("style", "margin-top:10px")]);
    let child = element(
        &mut document,
        parent,
        "div",
        &[("style", "height:10px;margin-top:20px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let parent_box = find_box_for_node(&layout, parent).expect("parent box");
    let child_box = find_box_for_node(&layout, child).expect("child box");
    // max(10, 20) applies above the parent and the child sits flush inside.
    assert_eq!(parent_box.content().y, 20.0);
    assert_eq!(child_box.content().y, 20.0);
}

#[test]
fn padding_prevents_parent_top_margin_collapsing() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let parent = element(
        &mut document,
        body,
        "div",
        &[("style", "margin-top:10px;padding-top:5px")],
    );
    let child = element(
        &mut document,
        parent,
        "div",
        &[("style", "height:10px;margin-top:20px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let parent_box = find_box_for_node(&layout, parent).expect("parent box");
    let child_box = find_box_for_node(&layout, child).expect("child box");
    assert_eq!(parent_box.content().y, 15.0);
    assert_eq!(child_box.content().y, 35.0);
}

#[test]
fn collapses_parent_bottom_margin_with_last_child() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let parent = element(&mut document, body, "div", &[]);
    let child = element(
        &mut document,
        parent,
        "div",
        &[("style", "height:10px;margin-bottom:20px")],
    );
    let sibling = element(&mut document, body, "div", &[("style", "height:10px")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let parent_box = find_box_for_node(&layout, parent).expect("parent box");
    let child_box = find_box_for_node(&layout, child).expect("child box");
    let sibling_box = find_box_for_node(&layout, sibling).expect("sibling box");
    // The child's bottom margin moves outside the auto-height parent.
    assert_eq!(parent_box.content().height, 10.0);
    assert_eq!(child_box.content().y, parent_box.content().y);
    assert_eq!(sibling_box.content().y, 30.0);
}

#[test]
fn definite_parent_height_keeps_last_child_bottom_margin_inside() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let parent = element(&mut document, body, "div", &[("style", "height:40px")]);
    element(
        &mut document,
        parent,
        "div",
        &[("style", "height:10px;margin-bottom:20px")],
    );
    let sibling = element(&mut document, body, "div", &[("style", "height:10px")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let parent_box = find_box_for_node(&layout, parent).expect("parent box");
    let sibling_box = find_box_for_node(&layout, sibling).expect("sibling box");
    assert_eq!(parent_box.content().height, 40.0);
    assert_eq!(sibling_box.content().y, 40.0);
}

#[test]
fn applies_min_and_max_height_to_block_boxes() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let minimum = element(&mut document, body, "div", &[("style", "min-height:40px")]);
    let maximum = element(
        &mut document,
        body,
        "div",
        &[("style", "height:200px;max-height:100px")],
    );
    let wins = element(
        &mut document,
        body,
        "div",
        &[("style", "height:40px;max-height:100px;min-height:80px")],
    );
    let viewport = element(&mut document, body, "div", &[("style", "min-height:50vh")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build_with_viewport_and_images_and_text(
        &document,
        &styles,
        800.0,
        400.0,
        &HashMap::new(),
        Arc::new(TextEngine::bitmap()),
    );

    assert_eq!(
        find_box_for_node(&layout, minimum)
            .expect("minimum box")
            .content()
            .height,
        40.0
    );
    assert_eq!(
        find_box_for_node(&layout, maximum)
            .expect("maximum box")
            .content()
            .height,
        100.0
    );
    // `min-height` wins over `max-height`.
    assert_eq!(
        find_box_for_node(&layout, wins)
            .expect("wins box")
            .content()
            .height,
        80.0
    );
    assert_eq!(
        find_box_for_node(&layout, viewport)
            .expect("viewport box")
            .content()
            .height,
        200.0
    );
}

#[test]
fn inline_text_flows_beside_a_left_float() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let float = element(
        &mut document,
        body,
        "div",
        &[("style", "float:left;width:60px;height:40px;margin:0")],
    );
    let paragraph = element(&mut document, body, "p", &[("style", "margin:0")]);
    let text_node = text(
        &mut document,
        paragraph,
        "This sentence should begin beside the floating box and continue on the next line.",
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);

    let float_box = find_box_for_node(&layout, float).expect("float box");
    let text_box = find_box_for_node(&layout, text_node).expect("text box");
    assert_eq!(float_box.content().x, 0.0);
    assert!(text_box.content().x >= 60.0);
}

#[test]
fn sticky_box_stays_in_view_until_its_container_ends() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "height:400px;margin:0")],
    );
    element(
        &mut document,
        container,
        "div",
        &[("style", "height:30px;margin:0")],
    );
    let sticky = element(
        &mut document,
        container,
        "div",
        &[("style", "position:sticky;top:10px;height:20px;margin:0")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let sticky_id = layout.box_id_for_node(sticky).expect("sticky box");
    assert_eq!(
        find_box_for_node(&layout, sticky)
            .expect("sticky layout box")
            .style()
            .position,
        nav_css::Position::Sticky
    );

    // Before scrolling far enough, the box stays at its normal-flow spot.
    assert_eq!(layout.sticky_dy(sticky_id, 0.0, 600.0), 0.0);
    // Once the top inset would be crossed, it is held 10px from the top.
    assert_eq!(layout.sticky_dy(sticky_id, 50.0, 600.0), 30.0);
    // It never leaves the 400px-tall container: the maximum shift places
    // the 20px box against the container's bottom.
    assert_eq!(layout.sticky_dy(sticky_id, 500.0, 600.0), 350.0);

    // Hit-testing at the shifted position finds the sticky box, while the
    // unshifted lookup does not.
    let sticky_content = layout
        .boxes()
        .iter()
        .find(|b| b.node() == Some(sticky))
        .expect("sticky layout box")
        .content();
    let x = sticky_content.x + 5.0;
    let y = sticky_content.y + 5.0;
    let none = HashMap::new();
    assert_eq!(layout.hit_test_at_scroll(x, y, &none, None), Some(sticky));
    // Once scrolled, the box's visual rectangle has moved down: the old spot
    // no longer hits it, and the shifted spot does.
    assert_ne!(
        layout.hit_test_at_scroll(x, y, &none, Some((50.0, 600.0))),
        Some(sticky)
    );
    assert_eq!(
        layout.hit_test_at_scroll(x, y + 30.0, &none, Some((50.0, 600.0))),
        Some(sticky)
    );
}

#[test]
fn right_float_shortens_later_wider_paragraph() {
    // The float sits in a narrower plain wrapper, and the paragraph after
    // the wrapper is wider than the float's container: the float's right
    // edge does not reach the paragraph's right edge, and the wrapper does
    // not establish a BFC, so the exclusion must survive and still narrow
    // the paragraph's lines beside the float (the Wikipedia infobox case).
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let outer = element(
        &mut document,
        body,
        "div",
        &[("style", "width:300px;margin:0")],
    );
    let inner = element(
        &mut document,
        outer,
        "div",
        &[("style", "width:200px;margin:0")],
    );
    element(
        &mut document,
        inner,
        "div",
        &[("style", "float:right;width:80px;height:40px;margin:0")],
    );
    let inner_text = element(&mut document, inner, "p", &[("style", "margin:0")]);
    text(&mut document, inner_text, "Beside.");
    let paragraph = element(&mut document, outer, "p", &[("style", "margin:0")]);
    let text_node = text(
        &mut document,
        paragraph,
        "This wider paragraph follows the wrapper and its first line must end \
         before the floated box that started inside the wrapper ends.",
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 300.0);

    let text_box = find_box_for_node(&layout, text_node).expect("text box");
    // The float occupies x=120..200 beside the paragraph's first lines.
    assert!(
        text_box.content().x + text_box.content().width <= 120.0,
        "first line runs into the float: {:?}",
        text_box.content()
    );
}

#[test]
fn text_moves_below_float_covering_the_whole_line() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "float:right;width:180px;height:40px;margin:0 0 0 30px",
        )],
    );
    let paragraph = element(&mut document, body, "p", &[("style", "margin:0")]);
    let text_node = text(
        &mut document,
        paragraph,
        "This paragraph cannot fit beside the float, so its first line \
         starts underneath it instead of running through it.",
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);

    let text_box = find_box_for_node(&layout, text_node).expect("text box");
    assert!(
        text_box.content().y >= 40.0,
        "text starts beside the float instead of below it: {:?}",
        text_box.content()
    );
    assert_eq!(text_box.content().x, 0.0);
}

#[test]
fn clear_both_places_block_below_preceding_float() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let float = element(
        &mut document,
        body,
        "div",
        &[("style", "float:left;width:60px;height:50px;margin:0")],
    );
    let cleared = element(
        &mut document,
        body,
        "div",
        &[("style", "clear:both;height:10px;margin:0")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);

    let float_box = find_box_for_node(&layout, float).expect("float box");
    let cleared_box = find_box_for_node(&layout, cleared).expect("cleared box");
    assert!(cleared_box.content().y >= float_box.content().y + float_box.content().height);
}

#[test]
fn right_float_anchors_to_the_containing_block_edge() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let float = element(
        &mut document,
        body,
        "div",
        &[("style", "float:right;width:60px;height:40px;margin:0")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);

    let float_box = find_box_for_node(&layout, float).expect("float box");
    assert_eq!(float_box.content().x, 140.0);
}

#[test]
fn auto_width_float_shrinks_to_its_content() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let float = element(
        &mut document,
        body,
        "div",
        &[("style", "float:left;margin:0")],
    );
    text(&mut document, float, "Short label");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);

    let float_box = find_box_for_node(&layout, float).expect("float box");
    assert!(float_box.content().width > 0.0);
    assert!(float_box.content().width < 200.0);
}

#[test]
fn adjacent_left_floats_use_the_remaining_inline_space() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let first = element(
        &mut document,
        body,
        "div",
        &[("style", "float:left;width:60px;height:40px;margin:0")],
    );
    let second = element(
        &mut document,
        body,
        "div",
        &[("style", "float:left;width:50px;height:40px;margin:0")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);

    let first_box = find_box_for_node(&layout, first).expect("first float");
    let second_box = find_box_for_node(&layout, second).expect("second float");
    assert_eq!(first_box.content().x, 0.0);
    assert_eq!(second_box.content().x, 60.0);
}

#[test]
fn letter_spacing_widens_measured_text_runs() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let paragraph = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;font-size:16px;letter-spacing:5px")],
    );
    let word = text(&mut document, paragraph, "ab");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    let word_box = find_box_for_node(&layout, word).expect("text box");
    let expected = layout.text_engine().text_width(
        "ab",
        nav_text::TextStyle::new(16.0).with_letter_spacing(5.0),
    );

    assert!((word_box.content().width - expected).abs() < 0.01);
    assert!(word_box.content().width > 19.2);
}

#[test]
fn text_transform_changes_measured_and_stored_text() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let paragraph = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;font-size:16px;text-transform:uppercase")],
    );
    let word = text(&mut document, paragraph, "hello");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    let word_box = find_box_for_node(&layout, word).expect("text box");
    let expected = layout
        .text_engine()
        .text_width("HELLO", nav_text::TextStyle::new(16.0));

    assert_eq!(word_box.text(), Some("HELLO"));
    assert!((word_box.content().width - expected).abs() < 0.01);
}

#[test]
fn outline_does_not_affect_layout() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let first = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "height:20px;outline:10px solid #ff0000;outline-offset:8px",
        )],
    );
    let second = element(&mut document, body, "div", &[("style", "height:20px")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    let first_box = find_box_for_node(&layout, first).expect("first box");
    let second_box = find_box_for_node(&layout, second).expect("second box");

    assert_eq!(first_box.content().height, 20.0);
    assert_eq!(second_box.content().y, first_box.content().y + 20.0);
}

#[test]
fn text_boxes_expose_the_requested_face() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let bold = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;font-weight:bold")],
    );
    let bold_word = text(&mut document, bold, "a");
    let italic = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;font-style:italic")],
    );
    let italic_word = text(&mut document, italic, "b");
    let both = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;font-weight:700;font-style:oblique")],
    );
    let both_word = text(&mut document, both, "c");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);

    assert_eq!(
        find_box_for_node(&layout, bold_word)
            .expect("bold text box")
            .text_face(),
        nav_text::FontFace::Bold
    );
    assert_eq!(
        find_box_for_node(&layout, italic_word)
            .expect("italic text box")
            .text_face(),
        nav_text::FontFace::Italic
    );
    assert_eq!(
        find_box_for_node(&layout, both_word)
            .expect("bold italic text box")
            .text_face(),
        nav_text::FontFace::BoldItalic
    );
}

#[test]
fn flex_item_width_includes_its_own_gap() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let row = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:500px")],
    );
    let nested = element(
        &mut document,
        row,
        "div",
        &[("style", "display:flex;gap:20px;margin:0")],
    );
    let first = element(
        &mut document,
        nested,
        "span",
        &[("style", "display:block;width:50px;height:10px")],
    );
    let second = element(
        &mut document,
        nested,
        "span",
        &[("style", "display:block;width:50px;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 500.0);

    let nested_box = find_box_for_node(&layout, nested).expect("nested flex box");
    assert_eq!(
        nested_box.content().width,
        120.0,
        "the nested flex container must reserve its own gap in its max-content width"
    );
    let first_box = find_box_for_node(&layout, first).expect("first item");
    let second_box = find_box_for_node(&layout, second).expect("second item");
    assert_eq!(second_box.content().x, first_box.content().x + 70.0);
    assert_eq!(first_box.content().y, second_box.content().y);
}

#[test]
fn flex_auto_margins_absorb_free_space() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let row = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:300px")],
    );
    let first = element(
        &mut document,
        row,
        "div",
        &[("style", "width:50px;height:10px")],
    );
    let second = element(
        &mut document,
        row,
        "div",
        &[("style", "width:50px;height:10px;margin-left:auto")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 300.0);

    let first_box = find_box_for_node(&layout, first).expect("first item");
    let second_box = find_box_for_node(&layout, second).expect("second item");
    assert_eq!(first_box.content().x, 0.0);
    assert_eq!(second_box.content().x, 250.0);
}

#[test]
fn stretched_column_flex_centers_its_children() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let row = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:300px;height:100px")],
    );
    let tall = element(
        &mut document,
        row,
        "div",
        &[("style", "width:50px;height:100px")],
    );
    let column = element(
        &mut document,
        row,
        "div",
        &[(
            "style",
            "display:flex;flex-direction:column;justify-content:center;width:50px",
        )],
    );
    let first = element(&mut document, column, "div", &[("style", "height:10px")]);
    let second = element(&mut document, column, "div", &[("style", "height:10px")]);
    let _ = tall;

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 300.0);

    let column_box = find_box_for_node(&layout, column).expect("column box");
    let first_box = find_box_for_node(&layout, first).expect("first child");
    let second_box = find_box_for_node(&layout, second).expect("second child");
    assert_eq!(column_box.content().height, 100.0);
    assert_eq!(first_box.content().y, column_box.content().y + 40.0);
    assert_eq!(second_box.content().y, column_box.content().y + 50.0);
}

#[test]
fn normal_line_height_follows_the_font_metrics() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let p = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;font-size:48px")],
    );
    let t = text(&mut document, p, "Nav");

    let styles = StyleTree::compute(&document, &[]);
    let engine = Arc::new(TextEngine::embedded());
    let metrics = engine.line_metrics(nav_text::TextStyle::new(48.0));
    let expected = metrics.ascent.ceil() + metrics.descent.ceil() + metrics.line_gap;
    let layout = LayoutTree::build_with_images_and_text(
        &document,
        &styles,
        800.0,
        &HashMap::new(),
        Arc::clone(&engine),
    );

    let text_box = find_box_for_node(&layout, t).expect("text box");
    assert!((text_box.line_height() - expected).abs() < 0.01);
    assert!((text_box.content().height - expected).abs() < 0.01);
    assert!(
        text_box.content().height != 57.6,
        "normal must not be hard-coded to 1.2em"
    );
}

#[test]
fn trailing_whitespace_does_not_widen_an_inline_box() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let row = element(
        &mut document,
        body,
        "header",
        &[("style", "display:flex;margin:0")],
    );
    let link = element(&mut document, row, "a", &[("style", "margin:0")]);
    let img = element(&mut document, link, "img", &[("style", "display:inline")]);
    text(&mut document, link, " ");

    let styles = StyleTree::compute(&document, &[]);
    let image = Arc::new(ImageData {
        width: 20,
        height: 10,
        pixels: Arc::from(vec![0u8; 20 * 10 * 4]),
    });
    let images = HashMap::from([(img, image)]);
    let layout = LayoutTree::build_with_images(&document, &styles, 300.0, &images);

    let link_box = find_box_for_node(&layout, link).expect("link box");
    assert_eq!(
        link_box.content().width,
        20.0,
        "a trailing newline inside the link must not add a space"
    );
}

#[test]
fn inline_images_reserve_the_font_descent_below_their_margin_box() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let row = element(
        &mut document,
        body,
        "header",
        &[("style", "display:flex;margin:0")],
    );
    let link = element(&mut document, row, "a", &[("style", "margin:0")]);
    let img = element(&mut document, link, "img", &[("style", "margin:8px 0")]);

    let styles = StyleTree::compute(&document, &[]);
    let image = Arc::new(ImageData {
        width: 20,
        height: 10,
        pixels: Arc::from(vec![0u8; 20 * 10 * 4]),
    });
    let images = HashMap::from([(img, image)]);
    let engine = Arc::new(TextEngine::embedded());
    let descent = engine
        .line_metrics(nav_text::TextStyle::new(16.0))
        .descent
        .ceil();
    let layout = LayoutTree::build_with_images_and_text(&document, &styles, 300.0, &images, engine);

    let link_box = find_box_for_node(&layout, link).expect("link box");
    assert_eq!(
        link_box.content().height,
        10.0 + 16.0 + descent,
        "the image margin box sits on the baseline and the line keeps its descent"
    );
}

#[test]
fn text_exactly_fitting_its_container_stays_on_one_line() {
    let content = "Conditions générales d'utilisation";
    let engine = Arc::new(TextEngine::embedded());
    let text_style = nav_text::TextStyle::new(14.0);
    let width = engine.text_width(content, text_style);

    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let div = element(
        &mut document,
        body,
        "div",
        &[("style", &format!("margin:0;width:{width}px;font-size:14px"))],
    );
    text(&mut document, div, content);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build_with_images_and_text(
        &document,
        &styles,
        800.0,
        &HashMap::new(),
        Arc::clone(&engine),
    );

    let metrics = engine.line_metrics(text_style);
    let line = metrics.ascent.ceil() + metrics.descent.ceil() + metrics.line_gap;
    let div_box = find_box_for_node(&layout, div).expect("div box");
    assert!(
        (div_box.content().height - line).abs() < 0.01,
        "a line whose advance equals the container width must not wrap"
    );
}

#[test]
fn generated_pseudo_content_surrounds_element_children() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    text(&mut document, paragraph, "middle");

    let sheets = [StyleSheet::parse(
        "p::before { content: \"[\"; } p::after { content: \"]\"; }",
    )];
    let styles = StyleTree::compute(&document, &sheets);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let paragraph_box = layout
        .boxes()
        .iter()
        .find(|candidate| candidate.node() == Some(paragraph) && !candidate.children().is_empty())
        .expect("paragraph box");
    let texts: Vec<&str> = paragraph_box
        .children()
        .iter()
        .filter_map(|id| layout.get(*id))
        .filter_map(|child| child.text())
        .collect();
    assert_eq!(texts, ["[", "middle", "]"]);
}

#[test]
fn generated_image_content_creates_a_replaced_box() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let paragraph = element(&mut document, body, "p", &[]);
    let image = Arc::new(ImageData {
        width: 40,
        height: 20,
        pixels: Arc::from(vec![255u8; 40 * 20 * 4]),
    });
    let generated = HashMap::from([("hero.png".to_owned(), image.clone())]);
    let sheets = [StyleSheet::parse("p::before { content: url(hero.png); }")];
    let styles = StyleTree::compute(&document, &sheets);
    let layout = LayoutTree::build_with_viewport_and_generated_images(
        &document,
        &styles,
        400.0,
        600.0,
        &HashMap::new(),
        &generated,
        Arc::new(TextEngine::bitmap()),
    );

    let paragraph_box = layout
        .boxes()
        .iter()
        .find(|candidate| candidate.node() == Some(paragraph) && !candidate.children().is_empty())
        .expect("paragraph box");
    assert_eq!(paragraph_box.children().len(), 1);
    let generated_box = layout
        .boxes()
        .iter()
        .find(|candidate| candidate.node() == Some(paragraph) && candidate.image().is_some())
        .expect("generated image box");
    assert_eq!(generated_box.image(), Some(image.as_ref()));
    assert_eq!(generated_box.content().width, 40.0);
    assert_eq!(generated_box.content().height, 20.0);
}

#[test]
fn background_image_url_resolves_onto_the_element_box() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let styled = element(&mut document, body, "div", &[("id", "styled")]);
    let missing = element(&mut document, body, "div", &[("id", "missing")]);
    let image = Arc::new(ImageData {
        width: 40,
        height: 20,
        pixels: Arc::from(vec![255u8; 40 * 20 * 4]),
    });
    let generated = HashMap::from([("hero.png".to_owned(), image.clone())]);
    let sheets = [StyleSheet::parse(
        "#styled { width: 40px; height: 20px; background-image: url(hero.png); } \
         #missing { width: 10px; height: 10px; background-image: url(absent.png); }",
    )];
    let styles = StyleTree::compute(&document, &sheets);
    let layout = LayoutTree::build_with_viewport_and_generated_images(
        &document,
        &styles,
        400.0,
        600.0,
        &HashMap::new(),
        &generated,
        Arc::new(TextEngine::bitmap()),
    );

    let styled_box = layout
        .boxes()
        .iter()
        .find(|candidate| candidate.node() == Some(styled))
        .expect("styled box");
    assert_eq!(styled_box.background_image_data(), Some(image.as_ref()));
    assert_eq!(styled_box.content().width, 40.0);
    assert_eq!(styled_box.content().height, 20.0);

    let missing_box = layout
        .boxes()
        .iter()
        .find(|candidate| candidate.node() == Some(missing))
        .expect("missing box");
    assert_eq!(missing_box.background_image_data(), None);
}

#[test]
fn aspect_ratio_drives_automatic_sizes() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let image = element(
        &mut document,
        body,
        "img",
        &[(
            "style",
            "display:block;margin:0;width:40px;aspect-ratio:1/1",
        )],
    );
    let video_placeholder = element(
        &mut document,
        body,
        "div",
        &[("style", "width:160px;aspect-ratio:16/9")],
    );
    let fixed_both = element(
        &mut document,
        body,
        "div",
        &[("style", "width:100px;height:10px;aspect-ratio:16/9")],
    );
    let source = Arc::new(ImageData {
        width: 40,
        height: 20,
        pixels: Arc::from(vec![0u8; 40 * 20 * 4]),
    });
    let images = HashMap::from([(image, source)]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build_with_images(&document, &styles, 400.0, &images);

    // The natural 2:1 ratio is overridden by the preferred 1:1.
    let image_box = find_box_for_node(&layout, image).expect("image box");
    assert_eq!(image_box.content().width, 40.0);
    assert_eq!(image_box.content().height, 40.0);

    let placeholder_box = find_box_for_node(&layout, video_placeholder).expect("placeholder box");
    assert_eq!(placeholder_box.content().width, 160.0);
    assert_eq!(placeholder_box.content().height, 90.0);

    // Both dimensions specified: the ratio does not apply.
    let fixed_box = find_box_for_node(&layout, fixed_both).expect("fixed box");
    assert_eq!(fixed_box.content().height, 10.0);
}

#[test]
fn lays_out_table_rows_columns_and_spans() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let table = element(
        &mut document,
        body,
        "table",
        &[("style", "width:100px;margin:0")],
    );
    let group = element(&mut document, table, "tbody", &[]);
    let row1 = element(&mut document, group, "tr", &[]);
    let spanned = element(
        &mut document,
        row1,
        "td",
        &[("style", "width:30px"), ("rowspan", "2")],
    );
    element(&mut document, spanned, "div", &[("style", "height:10px")]);
    let tall = element(&mut document, row1, "td", &[("style", "width:20px")]);
    element(&mut document, tall, "div", &[("style", "height:30px")]);
    let row2 = element(&mut document, group, "tr", &[]);
    let shifted = element(&mut document, row2, "td", &[]);
    element(&mut document, shifted, "div", &[("style", "height:10px")]);
    let row3 = element(&mut document, group, "tr", &[]);
    let wide = element(&mut document, row3, "td", &[("colspan", "2")]);
    text(&mut document, wide, "wide");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);
    let content = |node| {
        let b = find_box_for_node(&layout, node).expect("box");
        (
            b.content().x,
            b.content().y,
            b.content().width,
            b.content().height,
        )
    };

    // Preferred widths 30/20 grow proportionally to fill the 100px table;
    // the row-spanned cell stretches over both rows (30 + 10).
    assert_eq!(content(spanned), (0.0, 0.0, 60.0, 40.0));
    assert_eq!(content(tall), (60.0, 0.0, 40.0, 30.0));
    // The second row's first cell skips the slot occupied by the span.
    assert_eq!(content(shifted), (60.0, 30.0, 40.0, 10.0));
    // The colspan cell covers the full table width below the spanned rows.
    let (wide_x, wide_y, wide_w, _) = content(wide);
    assert_eq!((wide_x, wide_y, wide_w), (0.0, 40.0, 100.0));

    let table_box = find_box_for_node(&layout, table).expect("table box");
    assert_eq!(table_box.content().width, 100.0);
    assert!(table_box.content().height > 40.0);
}
#[test]
fn pointer_events_none_is_skipped_but_children_can_override() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let behind = element(
        &mut document,
        body,
        "a",
        &[
            ("href", "/x"),
            ("style", "display:block;width:100px;height:100px"),
        ],
    );
    let overlay = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "position:absolute;left:0;top:0;width:100px;height:100px;pointer-events:none",
        )],
    );
    let child = element(
        &mut document,
        overlay,
        "div",
        &[("style", "width:20px;height:20px;pointer-events:auto")],
    );
    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let none = HashMap::new();
    // Child overrides the inherited pointer-events:none.
    assert_eq!(layout.hit_test(5.0, 5.0, &none), Some(child));
    // Overlay is skipped, so the link behind it is hit.
    assert_eq!(layout.hit_test(50.0, 50.0, &none), Some(behind));
}
#[test]
fn text_indent_offsets_only_the_first_line() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let p = element(
        &mut document,
        body,
        "p",
        &[(
            "style",
            "margin:0;text-indent:20px;width:120px;font-size:16px;line-height:20px",
        )],
    );
    text(&mut document, p, "hello world again");
    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let mut lines: Vec<(String, nav_layout::Rect)> = layout
        .boxes()
        .iter()
        .filter_map(|b| b.text().map(|t| (t.to_owned(), b.content())))
        .collect();
    lines.sort_by(|a, b| a.1.y.total_cmp(&b.1.y).then(a.1.x.total_cmp(&b.1.x)));
    assert!(lines.len() >= 2, "expected wrapped lines: {lines:?}");
    assert!(
        (lines[0].1.x - 20.0).abs() < 0.1,
        "first line should be indented: {lines:?}"
    );
    assert!(
        lines[1].1.x.abs() < 0.1,
        "wrapped lines should not be indented: {lines:?}"
    );
}
#[test]
fn word_spacing_adds_space_between_words() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let a = element(
        &mut document,
        body,
        "p",
        &[(
            "style",
            "margin:0;width:400px;font-size:16px;line-height:20px",
        )],
    );
    text(&mut document, a, "hello world");
    let b = element(
        &mut document,
        body,
        "p",
        &[(
            "style",
            "margin:0;width:400px;font-size:16px;line-height:20px;word-spacing:20px",
        )],
    );
    text(&mut document, b, "hello world");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let widths: Vec<(f32, f32)> = layout
        .boxes()
        .iter()
        .filter_map(|b| b.text().map(|t| (t.to_owned(), b.content())))
        .filter(|(t, _)| t.contains("hello") && t.contains("world"))
        .map(|(_, r)| (r.y, r.width))
        .collect();
    assert_eq!(widths.len(), 2, "expected two lines: {widths:?}");
    let mut widths = widths;
    widths.sort_by(|a, b| a.0.total_cmp(&b.0));
    let normal = widths[0].1;
    let spaced = widths[1].1;
    assert!(
        spaced > normal + 10.0,
        "word spacing should widen text: normal={normal} spaced={spaced}"
    );
}
#[test]
fn max_content_width_shrinks_block_to_content() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let div = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "width:max-content;margin:0;font-size:16px;line-height:20px",
        )],
    );
    text(&mut document, div, "hello world");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let div_box = layout
        .boxes()
        .iter()
        .find(|b| b.node() == Some(div))
        .unwrap();
    // "hello world" is 11 chars * 8px = 88px in bitmap metrics; should be much less than 800.
    assert!(
        div_box.content().width < 200.0,
        "max-content should shrink: {:?}",
        div_box.content()
    );
    assert!(
        div_box.content().width > 40.0,
        "max-content should fit content: {:?}",
        div_box.content()
    );
}
#[test]
fn min_content_width_wraps_to_longest_word() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let div = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "width:min-content;margin:0;font-size:16px;line-height:20px",
        )],
    );
    text(&mut document, div, "hello world");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let div_box = layout
        .boxes()
        .iter()
        .find(|b| b.node() == Some(div))
        .unwrap();
    // min-content should be width of longest word ("hello"/"world" = 5*8=40px)
    assert!(
        div_box.content().width < 60.0,
        "min-content should wrap to words: {:?}",
        div_box.content()
    );
    assert!(
        div_box.content().width >= 32.0,
        "min-content should fit longest word: {:?}",
        div_box.content()
    );
}
#[test]
fn flex_basis_max_content_uses_intrinsic_width() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let flex = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;margin:0;width:400px")],
    );
    let item = element(
        &mut document,
        flex,
        "div",
        &[(
            "style",
            "flex:0 0 max-content;margin:0;font-size:16px;line-height:20px",
        )],
    );
    text(&mut document, item, "hello world");
    let other = element(
        &mut document,
        flex,
        "div",
        &[("style", "flex:1 0 0px;margin:0")],
    );
    let _ = other;

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let item_box = layout
        .boxes()
        .iter()
        .find(|b| b.node() == Some(item))
        .unwrap();
    assert!(
        item_box.border_box().width < 150.0,
        "max-content basis should shrink: {:?}",
        item_box.border_box()
    );
    assert!(item_box.border_box().width > 40.0);
}

#[test]
fn replaced_image_uses_html_dimension_attributes_and_respects_containing_width() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let container = element(&mut document, body, "div", &[]);
    let img = element(
        &mut document,
        container,
        "img",
        &[("src", "x.png"), ("width", "280"), ("height", "216")],
    );

    let sheet = StyleSheet::parse("body{margin:0} div{width:294px} img{display:block;}");
    let styles = StyleTree::compute(&document, &[sheet]);
    let mut images = HashMap::new();
    images.insert(
        img,
        Arc::new(ImageData {
            width: 330,
            height: 255,
            pixels: Arc::from(vec![0u8; 330 * 255 * 4].into_boxed_slice()),
        }),
    );
    let layout = LayoutTree::build_with_images(&document, &styles, 800.0, &images);

    let img_box = find_box_for_node(&layout, img).expect("img box");
    assert_eq!(img_box.content().width, 280.0);
    assert_eq!(img_box.content().height, 216.0);
}

#[test]
fn replaced_image_max_width_percent_constrains_preferred_width() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let container = element(&mut document, body, "div", &[("style", "float:left")]);
    let img = element(
        &mut document,
        container,
        "img",
        &[
            ("src", "x.png"),
            ("style", "display:block;max-width:100%;height:auto"),
        ],
    );

    let styles = StyleTree::compute(&document, &[]);
    let mut images = HashMap::new();
    images.insert(
        img,
        Arc::new(ImageData {
            width: 500,
            height: 250,
            pixels: Arc::from(vec![0u8; 500 * 250 * 4].into_boxed_slice()),
        }),
    );
    let layout = LayoutTree::build_with_images(&document, &styles, 200.0, &images);

    let img_box = find_box_for_node(&layout, img).expect("img box");
    // Body has 8px UA margin, so available content width is 184px.
    assert_eq!(img_box.content().width, 184.0);
    assert_eq!(img_box.content().height, 92.0);
}

#[test]
fn replaced_image_width_attribute_preserves_aspect_ratio_when_height_auto() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let img = element(
        &mut document,
        body,
        "img",
        &[("src", "x.png"), ("width", "280")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let mut images = HashMap::new();
    images.insert(
        img,
        Arc::new(ImageData {
            width: 560,
            height: 432,
            pixels: Arc::from(vec![0u8; 560 * 432 * 4].into_boxed_slice()),
        }),
    );
    let layout = LayoutTree::build_with_images(&document, &styles, 800.0, &images);

    let img_box = find_box_for_node(&layout, img).expect("img box");
    assert_eq!(img_box.content().width, 280.0);
    assert_eq!(img_box.content().height, 216.0);
}

#[test]
fn replaced_image_height_attribute_preserves_aspect_ratio_when_width_auto() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[]);
    let img = element(
        &mut document,
        body,
        "img",
        &[("src", "x.png"), ("height", "216")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let mut images = HashMap::new();
    images.insert(
        img,
        Arc::new(ImageData {
            width: 560,
            height: 432,
            pixels: Arc::from(vec![0u8; 560 * 432 * 4].into_boxed_slice()),
        }),
    );
    let layout = LayoutTree::build_with_images(&document, &styles, 800.0, &images);

    let img_box = find_box_for_node(&layout, img).expect("img box");
    assert_eq!(img_box.content().height, 216.0);
    assert_eq!(img_box.content().width, 280.0);
}

#[test]
fn replaced_image_percent_width_attribute_resolves_against_containing_block() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let img = element(
        &mut document,
        body,
        "img",
        &[("src", "x.png"), ("width", "50%"), ("height", "100")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let mut images = HashMap::new();
    images.insert(
        img,
        Arc::new(ImageData {
            width: 1000,
            height: 500,
            pixels: Arc::from(vec![0u8; 1000 * 500 * 4].into_boxed_slice()),
        }),
    );
    let layout = LayoutTree::build_with_images(&document, &styles, 400.0, &images);

    let img_box = find_box_for_node(&layout, img).expect("img box");
    assert_eq!(img_box.content().width, 200.0);
    assert_eq!(img_box.content().height, 100.0);
}

#[test]
fn float_reduces_line_box_width_for_inline_content() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    element(
        &mut document,
        body,
        "div",
        &[("style", "float:left;width:100px;height:100px")],
    );
    let p = element(&mut document, body, "p", &[("style", "margin:0")]);
    text(
        &mut document,
        p,
        "Hello world this should wrap next to float",
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let text_box = layout
        .boxes()
        .iter()
        .find(|b| b.is_text())
        .expect("text box");
    assert!(
        text_box.content().x >= 100.0,
        "text x was {}",
        text_box.content().x
    );
}

#[test]
fn clear_left_moves_box_below_float() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    element(
        &mut document,
        body,
        "div",
        &[("style", "float:left;width:100px;height:100px")],
    );
    let cleared = element(
        &mut document,
        body,
        "div",
        &[("style", "clear:left;height:20px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let cleared_box = find_box_for_node(&layout, cleared).expect("cleared box");
    assert!(
        cleared_box.content().y >= 100.0,
        "y was {}",
        cleared_box.content().y
    );
}

#[test]
fn overflow_hidden_establishes_bfc_containing_floats() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let bfc = element(&mut document, body, "div", &[("style", "overflow:hidden")]);
    element(
        &mut document,
        bfc,
        "div",
        &[("style", "float:left;width:50px;height:100px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let bfc_box = find_box_for_node(&layout, bfc).expect("bfc box");
    assert_eq!(bfc_box.content().height, 100.0);
}

#[test]
fn vertical_margins_collapse_between_sibling_blocks() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let first = element(
        &mut document,
        body,
        "div",
        &[("style", "height:10px;margin:0 0 20px 0")],
    );
    let second = element(
        &mut document,
        body,
        "div",
        &[("style", "height:10px;margin:30px 0 0 0")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let first_box = find_box_for_node(&layout, first).expect("first");
    let second_box = find_box_for_node(&layout, second).expect("second");
    assert_eq!(first_box.content().y, 0.0);
    assert_eq!(second_box.content().y, 40.0);
}

#[test]
fn first_child_margin_collapses_with_parent_top() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let parent = element(&mut document, body, "div", &[("style", "margin:0")]);
    let child = element(
        &mut document,
        parent,
        "div",
        &[("style", "height:10px;margin-top:30px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let parent_box = find_box_for_node(&layout, parent).expect("parent");
    let child_box = find_box_for_node(&layout, child).expect("child");
    // Collapsed margin ends up outside the parent; child starts at parent's content top.
    assert_eq!(parent_box.content().y, 30.0);
    assert_eq!(child_box.content().y, 30.0);
}

#[test]
fn first_child_margin_does_not_collapse_when_parent_has_padding() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let parent = element(
        &mut document,
        body,
        "div",
        &[("style", "margin:0;padding-top:1px")],
    );
    let child = element(
        &mut document,
        parent,
        "div",
        &[("style", "height:10px;margin-top:30px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let parent_box = find_box_for_node(&layout, parent).expect("parent");
    let child_box = find_box_for_node(&layout, child).expect("child");
    assert_eq!(parent_box.content().y, 1.0);
    assert_eq!(child_box.content().y, 31.0);
}

#[test]
fn overflow_auto_establishes_bfc_containing_floats() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let bfc = element(&mut document, body, "div", &[("style", "overflow:auto")]);
    element(
        &mut document,
        bfc,
        "div",
        &[("style", "float:left;width:50px;height:100px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let bfc_box = find_box_for_node(&layout, bfc).expect("bfc box");
    assert_eq!(bfc_box.content().height, 100.0);
}

#[test]
fn non_bfc_block_does_not_contain_float() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let parent = element(&mut document, body, "div", &[("style", "margin:0")]);
    element(
        &mut document,
        parent,
        "div",
        &[("style", "float:left;width:50px;height:100px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let parent_box = find_box_for_node(&layout, parent).expect("parent");
    assert_eq!(parent_box.content().height, 0.0);
}

#[test]
fn bfc_contains_float_below_padding() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let bfc = element(
        &mut document,
        body,
        "div",
        &[("style", "overflow:hidden;padding-top:10px")],
    );
    element(
        &mut document,
        bfc,
        "div",
        &[("style", "float:left;width:50px;height:100px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let bfc_box = find_box_for_node(&layout, bfc).expect("bfc");
    assert_eq!(bfc_box.content().y, 10.0);
    assert_eq!(bfc_box.content().height, 100.0);
}

#[test]
fn clear_both_moves_below_tallest_float() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    element(
        &mut document,
        body,
        "div",
        &[("style", "float:left;width:50px;height:100px")],
    );
    element(
        &mut document,
        body,
        "div",
        &[("style", "float:right;width:50px;height:60px")],
    );
    let cleared = element(
        &mut document,
        body,
        "div",
        &[("style", "clear:both;height:10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let cleared_box = find_box_for_node(&layout, cleared).expect("cleared");
    assert_eq!(cleared_box.content().y, 100.0);
}

#[test]
fn bfc_height_includes_tallest_of_float_and_in_flow_content() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let bfc = element(&mut document, body, "div", &[("style", "overflow:hidden")]);
    element(
        &mut document,
        bfc,
        "div",
        &[("style", "float:left;width:50px;height:100px")],
    );
    element(&mut document, bfc, "div", &[("style", "height:20px")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let bfc_box = find_box_for_node(&layout, bfc).expect("bfc");
    assert_eq!(bfc_box.content().height, 100.0);
}

#[test]
fn last_child_margin_collapses_with_parent_bottom() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let parent = element(&mut document, body, "div", &[("style", "margin:0")]);
    let child = element(
        &mut document,
        parent,
        "div",
        &[("style", "height:10px;margin-bottom:30px")],
    );
    let next = element(
        &mut document,
        body,
        "div",
        &[("style", "height:10px;margin:0")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let parent_box = find_box_for_node(&layout, parent).expect("parent");
    let child_box = find_box_for_node(&layout, child).expect("child");
    let next_box = find_box_for_node(&layout, next).expect("next");
    assert_eq!(parent_box.content().y, 0.0);
    assert_eq!(child_box.content().y, 0.0);
    assert_eq!(parent_box.content().height, 10.0);
    assert_eq!(next_box.content().y, 40.0);
}

#[test]
fn negative_margins_collapse_by_sum() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let first = element(
        &mut document,
        body,
        "div",
        &[("style", "height:10px;margin-bottom:30px")],
    );
    let second = element(
        &mut document,
        body,
        "div",
        &[("style", "height:10px;margin-top:-10px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let second_box = find_box_for_node(&layout, second).expect("second");
    // 10 (height) + (30 + (-10)) = 30
    assert_eq!(second_box.content().y, 30.0);
}

#[test]
fn margins_collapse_through_empty_block() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let first = element(
        &mut document,
        body,
        "div",
        &[("style", "height:10px;margin-bottom:20px")],
    );
    let _empty = element(
        &mut document,
        body,
        "div",
        &[("style", "margin-top:10px;margin-bottom:15px")],
    );
    let second = element(&mut document, body, "div", &[("style", "height:10px")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let second_box = find_box_for_node(&layout, second).expect("second");
    assert_eq!(second_box.content().y, 30.0);
}

#[test]
fn in_flow_block_starts_beside_float_while_lines_wrap() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    element(
        &mut document,
        body,
        "div",
        &[("style", "float:left;width:100px;height:100px")],
    );
    let block = element(
        &mut document,
        body,
        "div",
        &[("style", "margin:0;height:20px")],
    );
    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let block_box = find_box_for_node(&layout, block).expect("block");
    assert_eq!(block_box.content().y, 0.0);
    assert_eq!(block_box.content().x, 0.0);
    assert_eq!(block_box.content().width, 400.0);
}

#[test]
fn inline_text_wraps_below_float_when_float_ends() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(
        &mut document,
        html,
        "body",
        &[("style", "margin:0;font-size:16px;line-height:20px")],
    );
    element(
        &mut document,
        body,
        "div",
        &[("style", "float:left;width:100px;height:10px")],
    );
    let p = element(
        &mut document,
        body,
        "div",
        &[("style", "margin:0;width:200px")],
    );
    text(
        &mut document,
        p,
        "word word word word word word word word word word word word",
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let mut xs: Vec<f32> = layout
        .boxes()
        .iter()
        .filter(|b| b.is_text())
        .map(|b| b.content().x)
        .collect();
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    // At least one line beside float (x >= 100) and one below float (x == 0).
    assert!(xs.iter().any(|x| *x >= 100.0), "xs={xs:?}");
    assert!(xs.iter().any(|x| *x == 0.0), "xs={xs:?}");
}

#[test]
fn percent_max_width_on_replaced_element_resolves_against_containing_block() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let float_box = element(&mut document, body, "div", &[("style", "float:left")]);
    let img = element(
        &mut document,
        float_box,
        "img",
        &[
            ("src", "x.png"),
            ("style", "display:block;max-width:50%;height:auto"),
        ],
    );

    let styles = StyleTree::compute(&document, &[]);
    let mut images = HashMap::new();
    images.insert(
        img,
        Arc::new(ImageData {
            width: 500,
            height: 100,
            pixels: Arc::from(vec![0u8; 500 * 100 * 4].into_boxed_slice()),
        }),
    );
    let layout = LayoutTree::build_with_images(&document, &styles, 400.0, &images);

    let float_layout = find_box_for_node(&layout, float_box).expect("float");
    let img_layout = find_box_for_node(&layout, img).expect("img");
    // Percent max-width resolves against containing block (float width here is 400px available).
    assert_eq!(img_layout.content().width, 200.0);
    assert_eq!(img_layout.content().height, 40.0);
    assert_eq!(float_layout.content().width, 400.0);
}

#[test]
fn replaced_flex_item_respects_max_height_when_main_size_is_forced() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let flex = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flex;width:300px")],
    );
    let img = element(
        &mut document,
        flex,
        "img",
        &[
            ("src", "x.png"),
            (
                "style",
                "display:block;flex:0 0 200px;max-height:50px;height:auto",
            ),
        ],
    );

    let styles = StyleTree::compute(&document, &[]);
    let mut images = HashMap::new();
    images.insert(
        img,
        Arc::new(ImageData {
            width: 100,
            height: 50,
            pixels: Arc::from(vec![0u8; 100 * 50 * 4].into_boxed_slice()),
        }),
    );
    let layout = LayoutTree::build_with_images(&document, &styles, 400.0, &images);

    let flex_box = find_box_for_node(&layout, flex).expect("flex");
    let img_box = find_box_for_node(&layout, img).expect("img");
    // Firefox oracle: flex container 300x50, replaced flex item 200x50.
    // Width is definite from flex main size; max-height clamps height without
    // shrinking the definite width.
    assert_eq!(img_box.content().width, 200.0);
    assert_eq!(img_box.content().height, 50.0);
    assert_eq!(flex_box.content().width, 300.0);
    assert_eq!(flex_box.content().height, 50.0);
}

#[test]
fn replaced_grid_item_auto_width_respects_max_height() {
    // Firefox oracle (user-provided): grid 300x50, img 100x50.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;width:300px;grid-template-columns:200px",
        )],
    );
    let img = element(
        &mut document,
        grid,
        "img",
        &[
            ("src", "x.png"),
            ("style", "display:block;max-height:50px;height:auto"),
        ],
    );

    let styles = StyleTree::compute(&document, &[]);
    let mut images = HashMap::new();
    images.insert(
        img,
        Arc::new(ImageData {
            width: 100,
            height: 50,
            pixels: Arc::from(vec![0u8; 100 * 50 * 4].into_boxed_slice()),
        }),
    );
    let layout = LayoutTree::build_with_images(&document, &styles, 400.0, &images);

    let grid_box = find_box_for_node(&layout, grid).expect("grid");
    let img_box = find_box_for_node(&layout, img).expect("img");
    assert_eq!(img_box.content().width, 100.0);
    assert_eq!(img_box.content().height, 50.0);
    assert_eq!(grid_box.content().width, 300.0);
    assert_eq!(grid_box.content().height, 50.0);
}

#[test]
fn replaced_grid_item_percent_width_keeps_definite_width_when_max_height_clamps() {
    // Firefox oracle (user-provided): grid 300x50, img 200x50.
    // width:100% resolves against the 200px grid track/containing block,
    // making width definite; max-height clamps height only.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;width:300px;grid-template-columns:200px",
        )],
    );
    let img = element(
        &mut document,
        grid,
        "img",
        &[
            ("src", "x.png"),
            (
                "style",
                "display:block;width:100%;max-height:50px;height:auto",
            ),
        ],
    );

    let styles = StyleTree::compute(&document, &[]);
    let mut images = HashMap::new();
    images.insert(
        img,
        Arc::new(ImageData {
            width: 100,
            height: 50,
            pixels: Arc::from(vec![0u8; 100 * 50 * 4].into_boxed_slice()),
        }),
    );
    let layout = LayoutTree::build_with_images(&document, &styles, 400.0, &images);

    let grid_box = find_box_for_node(&layout, grid).expect("grid");
    let img_box = find_box_for_node(&layout, img).expect("img");
    assert_eq!(img_box.content().width, 200.0);
    assert_eq!(img_box.content().height, 50.0);
    assert_eq!(grid_box.content().width, 300.0);
    assert_eq!(grid_box.content().height, 50.0);
}

#[test]
fn replaced_grid_min_content_column_uses_intrinsic_image_size() {
    // Firefox oracle (user-provided): grid 300x50, img 100x50.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let grid = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:grid;width:300px;grid-template-columns:min-content",
        )],
    );
    let img = element(
        &mut document,
        grid,
        "img",
        &[("src", "x.png"), ("style", "display:block;height:auto")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let mut images = HashMap::new();
    images.insert(
        img,
        Arc::new(ImageData {
            width: 100,
            height: 50,
            pixels: Arc::from(vec![0u8; 100 * 50 * 4].into_boxed_slice()),
        }),
    );
    let layout = LayoutTree::build_with_images(&document, &styles, 400.0, &images);

    let grid_box = find_box_for_node(&layout, grid).expect("grid");
    let img_box = find_box_for_node(&layout, img).expect("img");
    assert_eq!(img_box.content().width, 100.0);
    assert_eq!(img_box.content().height, 50.0);
    assert_eq!(grid_box.content().width, 300.0);
    assert_eq!(grid_box.content().height, 50.0);
}

#[test]
fn replaced_absolute_auto_width_respects_max_height() {
    // Firefox oracle (user-provided): cb 300x120, img 100x50.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let cb = element(
        &mut document,
        body,
        "div",
        &[("style", "position:relative;width:300px;height:120px")],
    );
    let img = element(
        &mut document,
        cb,
        "img",
        &[
            ("src", "x.png"),
            (
                "style",
                "position:absolute;left:0;top:0;max-height:50px;height:auto",
            ),
        ],
    );

    let styles = StyleTree::compute(&document, &[]);
    let mut images = HashMap::new();
    images.insert(
        img,
        Arc::new(ImageData {
            width: 100,
            height: 50,
            pixels: Arc::from(vec![0u8; 100 * 50 * 4].into_boxed_slice()),
        }),
    );
    let layout = LayoutTree::build_with_images(&document, &styles, 400.0, &images);

    let cb_box = find_box_for_node(&layout, cb).expect("cb");
    let img_box = find_box_for_node(&layout, img).expect("img");
    assert_eq!(img_box.content().width, 100.0);
    assert_eq!(img_box.content().height, 50.0);
    assert_eq!(cb_box.content().width, 300.0);
    assert_eq!(cb_box.content().height, 120.0);
}

#[test]
fn replaced_absolute_width_definite_keeps_width_when_max_height_clamps() {
    // Firefox oracle (user-provided): cb 300x120, img 200x50.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let cb = element(
        &mut document,
        body,
        "div",
        &[("style", "position:relative;width:300px;height:120px")],
    );
    let img = element(
        &mut document,
        cb,
        "img",
        &[
            ("src", "x.png"),
            (
                "style",
                "position:absolute;left:0;top:0;width:200px;max-height:50px;height:auto",
            ),
        ],
    );

    let styles = StyleTree::compute(&document, &[]);
    let mut images = HashMap::new();
    images.insert(
        img,
        Arc::new(ImageData {
            width: 100,
            height: 50,
            pixels: Arc::from(vec![0u8; 100 * 50 * 4].into_boxed_slice()),
        }),
    );
    let layout = LayoutTree::build_with_images(&document, &styles, 400.0, &images);

    let cb_box = find_box_for_node(&layout, cb).expect("cb");
    let img_box = find_box_for_node(&layout, img).expect("img");
    assert_eq!(img_box.content().width, 200.0);
    assert_eq!(img_box.content().height, 50.0);
    assert_eq!(cb_box.content().width, 300.0);
    assert_eq!(cb_box.content().height, 120.0);
}

#[test]
fn replaced_min_width_overrides_max_width() {
    // Firefox oracle (user-provided): img 150x75, container 300x75.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(&mut document, body, "div", &[("style", "width:300px")]);
    let img = element(
        &mut document,
        container,
        "img",
        &[
            ("src", "x.png"),
            (
                "style",
                "display:block;width:200px;min-width:150px;max-width:100px;height:auto",
            ),
        ],
    );

    let styles = StyleTree::compute(&document, &[]);
    let mut images = HashMap::new();
    images.insert(
        img,
        Arc::new(ImageData {
            width: 100,
            height: 50,
            pixels: Arc::from(vec![0u8; 100 * 50 * 4].into_boxed_slice()),
        }),
    );
    let layout = LayoutTree::build_with_images(&document, &styles, 400.0, &images);

    let container_box = find_box_for_node(&layout, container).expect("container");
    let img_box = find_box_for_node(&layout, img).expect("img");
    assert_eq!(img_box.content().width, 150.0);
    assert_eq!(img_box.content().height, 75.0);
    assert_eq!(container_box.content().width, 300.0);
    assert_eq!(container_box.content().height, 75.0);
}

#[test]
fn replaced_percent_height_resolves_against_definite_containing_block_height() {
    // Firefox oracle (user-provided): img 200x100, container 300x200.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "width:300px;height:200px")],
    );
    let img = element(
        &mut document,
        container,
        "img",
        &[
            ("src", "x.png"),
            ("style", "display:block;height:50%;width:auto"),
        ],
    );

    let styles = StyleTree::compute(&document, &[]);
    let mut images = HashMap::new();
    images.insert(
        img,
        Arc::new(ImageData {
            width: 100,
            height: 50,
            pixels: Arc::from(vec![0u8; 100 * 50 * 4].into_boxed_slice()),
        }),
    );
    let layout = LayoutTree::build_with_images(&document, &styles, 400.0, &images);

    let container_box = find_box_for_node(&layout, container).expect("container");
    let img_box = find_box_for_node(&layout, img).expect("img");
    assert_eq!(img_box.content().width, 200.0);
    assert_eq!(img_box.content().height, 100.0);
    assert_eq!(container_box.content().width, 300.0);
    assert_eq!(container_box.content().height, 200.0);
}

#[test]
fn replaced_percent_height_is_auto_when_containing_block_height_is_indefinite() {
    // Firefox oracle (user-provided): img 100x50, container 300x50.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(&mut document, body, "div", &[("style", "width:300px")]);
    let img = element(
        &mut document,
        container,
        "img",
        &[
            ("src", "x.png"),
            ("style", "display:block;height:50%;width:auto"),
        ],
    );

    let styles = StyleTree::compute(&document, &[]);
    let mut images = HashMap::new();
    images.insert(
        img,
        Arc::new(ImageData {
            width: 100,
            height: 50,
            pixels: Arc::from(vec![0u8; 100 * 50 * 4].into_boxed_slice()),
        }),
    );
    let layout = LayoutTree::build_with_images(&document, &styles, 400.0, &images);

    let container_box = find_box_for_node(&layout, container).expect("container");
    let img_box = find_box_for_node(&layout, img).expect("img");
    assert_eq!(img_box.content().width, 100.0);
    assert_eq!(img_box.content().height, 50.0);
    assert_eq!(container_box.content().width, 300.0);
    assert_eq!(container_box.content().height, 50.0);
}

#[test]
fn replaced_max_width_and_max_height_both_constrain_by_ratio() {
    // Firefox oracle (user-provided): img 60x30, container 300x30.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(&mut document, body, "div", &[("style", "width:300px")]);
    let img = element(
        &mut document,
        container,
        "img",
        &[
            ("src", "x.png"),
            (
                "style",
                "display:block;max-width:50%;max-height:30px;width:auto;height:auto",
            ),
        ],
    );

    let styles = StyleTree::compute(&document, &[]);
    let mut images = HashMap::new();
    images.insert(
        img,
        Arc::new(ImageData {
            width: 100,
            height: 50,
            pixels: Arc::from(vec![0u8; 100 * 50 * 4].into_boxed_slice()),
        }),
    );
    let layout = LayoutTree::build_with_images(&document, &styles, 400.0, &images);

    let container_box = find_box_for_node(&layout, container).expect("container");
    let img_box = find_box_for_node(&layout, img).expect("img");
    assert!((img_box.content().width - 60.0).abs() < 0.01);
    assert!((img_box.content().height - 30.0).abs() < 0.01);
    assert_eq!(container_box.content().width, 300.0);
    assert_eq!(container_box.content().height, 30.0);
}

#[test]
fn percent_padding_resolves_against_containing_block_width() {
    // Firefox oracle (user-provided): padding 20/20/20/20, border-box 200x60.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(&mut document, body, "div", &[("style", "width:200px")]);
    let k = element(
        &mut document,
        container,
        "div",
        &[("style", "padding:10%;font-size:16px;line-height:20px")],
    );
    text(&mut document, k, "x");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let k_box = find_box_for_node(&layout, k).expect("k");
    assert_eq!(k_box.padding(), Edges::all(20.0));
    assert_eq!(k_box.border_box().width, 200.0);
    assert_eq!(k_box.border_box().height, 60.0);
}

#[test]
fn percent_margin_resolves_against_containing_block_width() {
    // Firefox oracle (user-provided): margin 20/20/20/20.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(&mut document, body, "div", &[("style", "width:200px")]);
    let m = element(&mut document, container, "div", &[("style", "margin:10%")]);
    text(&mut document, m, "x");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let m_box = find_box_for_node(&layout, m).expect("m");
    assert_eq!(m_box.margin(), Edges::all(20.0));
}

#[test]
fn auto_width_block_fills_containing_block_content_width() {
    // Firefox oracle (user-provided): #n content width 300, parent border-box 340.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "width:300px;padding:20px")],
    );
    let n = element(&mut document, container, "div", &[]);
    text(&mut document, n, "x");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let container_box = find_box_for_node(&layout, container).expect("container");
    let n_box = find_box_for_node(&layout, n).expect("n");
    assert_eq!(n_box.content().width, 300.0);
    assert_eq!(container_box.border_box().width, 340.0);
}

#[test]
fn absolute_percent_box_resolves_against_positioned_padding_box() {
    // Firefox oracle (user-provided): abs box x/y/w/h = 42/22/210/55 relative to parent.
    // Parent: width 400, height 200, padding 10, border 5, content-box.
    // Padding box size = 420x220. Percentages resolve against padding box.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let cb = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "position:relative;width:400px;height:200px;padding:10px;border:5px solid black;box-sizing:content-box",
        )],
    );
    let abs = element(
        &mut document,
        cb,
        "div",
        &[(
            "style",
            "position:absolute;left:10%;top:10%;width:50%;height:25%",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let cb_box = find_box_for_node(&layout, cb).expect("cb");
    let abs_box = find_box_for_node(&layout, abs).expect("abs");
    let cb_border = cb_box.border_box();
    // Padding box origin relative to border box = border (5,5).
    let padding_origin_x = cb_border.x + 5.0;
    let padding_origin_y = cb_border.y + 5.0;
    assert_eq!(abs_box.content().x - padding_origin_x, 42.0);
    assert_eq!(abs_box.content().y - padding_origin_y, 22.0);
    assert_eq!(abs_box.content().width, 210.0);
    assert_eq!(abs_box.content().height, 55.0);
}

#[test]
fn replaced_absolute_auto_size_does_not_stretch_to_opposite_insets_horizontal() {
    // Firefox oracle (user-provided): img 100x50, cb 300x120.
    // left/right are definite but width is auto; replaced element keeps
    // intrinsic size (no stretch-to-fit for abspos replaced with auto width).
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let cb = element(
        &mut document,
        body,
        "div",
        &[("style", "position:relative;width:300px;height:120px")],
    );
    let img = element(
        &mut document,
        cb,
        "img",
        &[
            ("src", "x.png"),
            (
                "style",
                "position:absolute;left:20px;right:20px;height:auto;width:auto;top:0",
            ),
        ],
    );

    let styles = StyleTree::compute(&document, &[]);
    let mut images = HashMap::new();
    images.insert(
        img,
        Arc::new(ImageData {
            width: 100,
            height: 50,
            pixels: Arc::from(vec![0u8; 100 * 50 * 4].into_boxed_slice()),
        }),
    );
    let layout = LayoutTree::build_with_images(&document, &styles, 400.0, &images);

    let img_box = find_box_for_node(&layout, img).expect("img");
    assert_eq!(img_box.content().width, 100.0);
    assert_eq!(img_box.content().height, 50.0);
}

#[test]
fn replaced_absolute_auto_size_does_not_stretch_to_opposite_insets_vertical() {
    // Firefox oracle (user-provided): img 100x50, cb 300x120.
    // top/bottom are definite but height/width auto; replaced element keeps
    // intrinsic size.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let cb = element(
        &mut document,
        body,
        "div",
        &[("style", "position:relative;width:300px;height:120px")],
    );
    let img = element(
        &mut document,
        cb,
        "img",
        &[
            ("src", "x.png"),
            (
                "style",
                "position:absolute;top:10px;bottom:10px;width:auto;height:auto;left:0",
            ),
        ],
    );

    let styles = StyleTree::compute(&document, &[]);
    let mut images = HashMap::new();
    images.insert(
        img,
        Arc::new(ImageData {
            width: 100,
            height: 50,
            pixels: Arc::from(vec![0u8; 100 * 50 * 4].into_boxed_slice()),
        }),
    );
    let layout = LayoutTree::build_with_images(&document, &styles, 400.0, &images);

    let img_box = find_box_for_node(&layout, img).expect("img");
    assert_eq!(img_box.content().width, 100.0);
    assert_eq!(img_box.content().height, 50.0);
}

#[test]
fn root_percent_height_resolves_against_viewport_height() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(
        &mut document,
        root,
        "html",
        &[("style", "height:100%;margin:0")],
    );
    let body = element(
        &mut document,
        html,
        "body",
        &[("style", "height:50%;margin:0")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build_with_viewport_and_images_and_text(
        &document,
        &styles,
        800.0,
        600.0,
        &HashMap::new(),
        Arc::new(nav_text::TextEngine::bitmap()),
    );

    let html_box = find_box_for_node(&layout, html).expect("html");
    let body_box = find_box_for_node(&layout, body).expect("body");
    assert_eq!(html_box.content().height, 600.0);
    assert_eq!(body_box.content().height, 300.0);
}

#[test]
fn content_height_includes_overflow_when_root_height_is_percent() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(
        &mut document,
        root,
        "html",
        &[("style", "height:100%;margin:0")],
    );
    let body = element(
        &mut document,
        html,
        "body",
        &[("style", "height:100%;margin:0")],
    );
    let _tall = element(&mut document, body, "div", &[("style", "height:2000px")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build_with_viewport_and_images_and_text(
        &document,
        &styles,
        800.0,
        600.0,
        &HashMap::new(),
        Arc::new(nav_text::TextEngine::bitmap()),
    );
    assert_eq!(layout.content_height(), 2000.0);
}

#[test]
fn percent_height_resolves_against_definite_containing_block_height() {
    // Firefox oracle (user-provided): #q height 100, container 300x200.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "width:300px;height:200px")],
    );
    let q = element(&mut document, container, "div", &[("style", "height:50%")]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let container_box = find_box_for_node(&layout, container).expect("container");
    let q_box = find_box_for_node(&layout, q).expect("q");
    assert_eq!(q_box.content().height, 100.0);
    assert_eq!(container_box.content().height, 200.0);
}

#[test]
fn percent_height_treated_as_auto_when_containing_block_height_indefinite() {
    // Firefox oracle (user-provided): #r height 22.5, container 300x22.5.
    // We use explicit line-height for deterministic test; key property is that
    // % height does NOT resolve (acts as auto) and container shrink-wraps content.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(
        &mut document,
        html,
        "body",
        &[("style", "margin:0;font-size:16px;line-height:20px")],
    );
    let container = element(&mut document, body, "div", &[("style", "width:300px")]);
    let r = element(&mut document, container, "div", &[("style", "height:50%")]);
    text(&mut document, r, "x");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let container_box = find_box_for_node(&layout, container).expect("container");
    let r_box = find_box_for_node(&layout, r).expect("r");
    assert_eq!(r_box.content().height, 20.0);
    assert_eq!(container_box.content().height, 20.0);
}

#[test]
fn absolute_percent_bottom_resolves_against_positioned_padding_box() {
    // Firefox oracle (user-provided): x/y/w/h = 328/178/50/20 relative to parent.
    // Reference: positioned ancestor padding box (420x220 content+padding).
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let cb = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "position:relative;width:400px;height:200px;padding:10px;border:5px solid black;box-sizing:content-box",
        )],
    );
    let abs = element(
        &mut document,
        cb,
        "div",
        &[(
            "style",
            "position:absolute;right:10%;bottom:10%;width:50px;height:20px",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let cb_box = find_box_for_node(&layout, cb).expect("cb");
    let abs_box = find_box_for_node(&layout, abs).expect("abs");
    let cb_border = cb_box.border_box();
    let padding_origin_x = cb_border.x + 5.0;
    let padding_origin_y = cb_border.y + 5.0;
    assert_eq!(abs_box.content().x - padding_origin_x, 328.0);
    assert_eq!(abs_box.content().y - padding_origin_y, 178.0);
    assert_eq!(abs_box.content().width, 50.0);
    assert_eq!(abs_box.content().height, 20.0);
}

#[test]
fn wikipedia_1126_float_heading_reduced_case() {
    // Reduced from Firefox measurements (viewport 1126.2, frwiki Rust page).
    // Container #mwgg: 944w. Previous #mwew: 944x52, mb16, y=138.4167.
    // Heading: x/y/w/h = 264/206.4167/635.6/49.85, mt6.
    // Float/infobox: x/y/w/h = 914/-419.583/294/889.283 (right float, starts much earlier).
    //
    // Key geometry: heading top = prev.bottom + collapsed(mb16, mt6) = 52 + 16 = 68
    // in local coords; heading overlaps float (float still extends below heading).
    // This reduced case models the local structure; if this passes but real page
    // fails, the missing piece is likely heading/float CSS (clear/BFC/overflow/etc.).
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "width:944px;margin:0")],
    );
    let infobox = element(
        &mut document,
        container,
        "div",
        &[("style", "float:right;width:294px;height:889px;margin:0")],
    );
    let mwew = element(
        &mut document,
        container,
        "div",
        &[("style", "height:52px;margin-bottom:16px;margin-top:0")],
    );
    let heading = element(
        &mut document,
        container,
        "h2",
        &[(
            "style",
            "margin:6px 0 0 0;height:33px;font-size:16px;line-height:20px",
        )],
    );
    text(&mut document, heading, "Histoire");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 1126.0);

    let container_box = find_box_for_node(&layout, container).expect("container");
    let infobox_box = find_box_for_node(&layout, infobox).expect("infobox");
    let mwew_box = find_box_for_node(&layout, mwew).expect("mwew");
    let heading_box = find_box_for_node(&layout, heading).expect("heading");

    assert_eq!(container_box.content().width, 944.0);
    assert_eq!(infobox_box.content().width, 294.0);
    assert_eq!(infobox_box.content().height, 889.0);
    assert_eq!(mwew_box.content().width, 944.0);
    assert_eq!(mwew_box.content().height, 52.0);
    // Margin collapse: max(16, 6) = 16.
    assert_eq!(
        heading_box.border_box().y,
        mwew_box.border_box().y + 52.0 + 16.0
    );
    // Heading should overlap the float area (not be pushed below float bottom).
    assert!(
        heading_box.border_box().y < infobox_box.border_box().y + infobox_box.border_box().height
    );
}
#[test]
fn wikipedia_1126_float_intrudes_into_normal_block_container() {
    // Faithful(er) to Wikipedia measurements (viewport 1126.2, frwiki Rust page).
    // The right infobox float starts before #mwgg and extends into it.
    // #mwgg (normal block, full width) contains #mwew then heading "Histoire".
    // Firefox: heading y = #mwgg.y + mwew.height + collapsed(mb16,mt6)
    // = 419.58331298828125 + 52 + 16 = 487.58331298828125. Float overlaps heading.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let outer = element(
        &mut document,
        body,
        "div",
        &[("style", "width:944px;margin:0")],
    );
    let infobox = element(
        &mut document,
        outer,
        "div",
        &[("style", "float:right;width:294px;height:889px;margin:0")],
    );
    let _lead = element(
        &mut document,
        outer,
        "div",
        &[("style", "height:419.58331298828125px;margin:0")],
    );
    let mwgg = element(&mut document, outer, "div", &[("style", "margin:0")]);
    let mwew = element(
        &mut document,
        mwgg,
        "div",
        &[("style", "height:52px;margin-bottom:16px;margin-top:0")],
    );
    let heading = element(
        &mut document,
        mwgg,
        "h2",
        &[(
            "style",
            "margin:6px 0 0 0;height:33px;font-size:16px;line-height:20px",
        )],
    );
    text(&mut document, heading, "Histoire");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 1126.0);

    let outer_box = find_box_for_node(&layout, outer).expect("outer");
    let infobox_box = find_box_for_node(&layout, infobox).expect("infobox");
    let mwgg_box = find_box_for_node(&layout, mwgg).expect("mwgg");
    let mwew_box = find_box_for_node(&layout, mwew).expect("mwew");
    let heading_box = find_box_for_node(&layout, heading).expect("heading");

    assert_eq!(outer_box.content().width, 944.0);
    assert!((infobox_box.border_box().x - (944.0 - 294.0)).abs() < 0.1);
    assert!((infobox_box.border_box().y - 0.0).abs() < 0.1);
    assert_eq!(mwgg_box.content().width, 944.0);
    assert!((mwgg_box.border_box().y - 419.58331298828125).abs() < 0.1);
    assert!((mwew_box.border_box().y - 419.58331298828125).abs() < 0.1);
    // Heading position relative to mwgg should be 52 + 16 = 68.
    assert!(
        (heading_box.border_box().y - (419.58331298828125 + 52.0 + 16.0)).abs() < 0.1,
        "heading y={} expected={}",
        heading_box.border_box().y,
        419.58331298828125 + 52.0 + 16.0
    );
    // Float still overlaps heading.
    assert!(heading_box.border_box().y < infobox_box.border_box().y + 889.0);
}

#[test]
fn flex_heading_bfc_avoids_intruding_right_float() {
    // BFC/flex container inside normal block must avoid intruding right float,
    // not be pushed below float bottom (Wikipedia-like structure).
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let outer = element(
        &mut document,
        body,
        "div",
        &[("style", "width:944px;margin:0")],
    );
    let _infobox = element(
        &mut document,
        outer,
        "div",
        &[("style", "float:right;width:294px;height:889px;margin:0")],
    );
    let _lead = element(
        &mut document,
        outer,
        "div",
        &[("style", "height:420px;margin:0")],
    );
    let mwgg = element(&mut document, outer, "div", &[("style", "margin:0")]);
    let _mwew = element(
        &mut document,
        mwgg,
        "div",
        &[("style", "height:52px;margin-bottom:16px;margin-top:0")],
    );
    let heading = element(
        &mut document,
        mwgg,
        "div",
        &[("style", "display:flex;margin:6px 0 0 0;height:33px")],
    );
    let h2 = element(
        &mut document,
        heading,
        "h2",
        &[("style", "margin:0;font-size:16px;line-height:20px")],
    );
    text(&mut document, h2, "Histoire");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 1126.0);

    let mwgg_box = find_box_for_node(&layout, mwgg).expect("mwgg");
    let heading_box = find_box_for_node(&layout, heading).expect("heading");
    assert_eq!(mwgg_box.content().width, 944.0);
    // Should sit beside float (same y as normal-flow position), not below it.
    assert!(
        (heading_box.border_box().y - (420.0 + 52.0 + 16.0)).abs() < 0.1,
        "heading y={} expected={}",
        heading_box.border_box().y,
        420.0 + 52.0 + 16.0
    );
    // BFC/flex container should shrink to available width beside float.
    assert!(
        heading_box.border_box().width <= 650.1,
        "width={}",
        heading_box.border_box().width
    );
    assert!(
        heading_box.border_box().width >= 1.0,
        "width={}",
        heading_box.border_box().width
    );
}

#[test]
fn br_forces_line_break() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(
        &mut document,
        html,
        "body",
        &[("style", "margin:0;font-size:16px;line-height:20px")],
    );
    let p = element(&mut document, body, "div", &[("style", "margin:0")]);
    text(&mut document, p, "hello");
    element(&mut document, p, "br", &[]);
    text(&mut document, p, "world");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let mut ys: Vec<f32> = layout
        .boxes()
        .iter()
        .filter(|b| b.is_text())
        .map(|b| b.content().y)
        .collect();
    ys.sort_by(|a, b| a.partial_cmp(b).unwrap());
    ys.dedup();
    assert!(ys.len() >= 2, "ys={ys:?}");
    assert!(ys[1] > ys[0], "ys={ys:?}");
}

#[test]
fn white_space_nowrap_keeps_text_on_one_line() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(
        &mut document,
        html,
        "body",
        &[("style", "margin:0;font-size:16px;line-height:20px")],
    );
    let p = element(
        &mut document,
        body,
        "div",
        &[("style", "margin:0;width:50px;white-space:nowrap")],
    );
    text(&mut document, p, "hello world this should not wrap");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let mut ys: Vec<f32> = layout
        .boxes()
        .iter()
        .filter(|b| b.is_text())
        .map(|b| b.content().y)
        .collect();
    ys.sort_by(|a, b| a.partial_cmp(b).unwrap());
    ys.dedup();
    assert_eq!(ys.len(), 1, "ys={ys:?}");
}

#[test]
fn bfc_block_avoids_left_float() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    element(
        &mut document,
        body,
        "div",
        &[("style", "float:left;width:100px;height:100px")],
    );
    let bfc = element(
        &mut document,
        body,
        "div",
        &[("style", "overflow:hidden;height:20px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let bfc_box = find_box_for_node(&layout, bfc).expect("bfc");
    assert_eq!(bfc_box.content().x, 100.0);
    assert_eq!(bfc_box.content().width, 300.0);
}

#[test]
fn bfc_heading_block_avoids_right_float_like_wikipedia() {
    // Wikipedia: .infobox_v2 is float:right; .mw-heading2 has overflow:hidden and border-bottom.
    // The heading's border box must not overlap the float margin box.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    element(
        &mut document,
        body,
        "div",
        &[("style", "float:right;width:294px;height:1000px")],
    );
    let heading = element(
        &mut document,
        body,
        "div",
        &[("style", "overflow:hidden;border-bottom:1px solid black")],
    );
    let h2 = element(
        &mut document,
        heading,
        "h2",
        &[("style", "display:inline;margin:0;border:0;padding:0")],
    );
    text(&mut document, h2, "Histoire");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 960.0);

    let heading_box = find_box_for_node(&layout, heading).expect("heading");
    // Border box must end before float starts (960 - 294 = 666).
    assert!(
        heading_box.border_box().x + heading_box.border_box().width <= 666.0 + 0.1,
        "border_right={} float_left=666.0",
        heading_box.border_box().x + heading_box.border_box().width
    );
    assert_eq!(heading_box.content().x, 0.0);
}

#[test]
fn table_cell_percent_width_is_respected() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let table = element(
        &mut document,
        body,
        "table",
        &[(
            "style",
            "width:400px;border-collapse:separate;border-spacing:0",
        )],
    );
    let row = element(&mut document, table, "tr", &[]);
    let cell1 = element(
        &mut document,
        row,
        "td",
        &[("style", "width:25%;padding:0;border:0")],
    );
    text(&mut document, cell1, "a");
    let cell2 = element(
        &mut document,
        row,
        "td",
        &[("style", "width:75%;padding:0;border:0")],
    );
    text(&mut document, cell2, "b");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let c1 = find_box_for_node(&layout, cell1).expect("c1");
    let c2 = find_box_for_node(&layout, cell2).expect("c2");
    assert_eq!(c1.border_box().width, 100.0);
    assert_eq!(c2.border_box().width, 300.0);
}

#[test]
fn flow_root_block_avoids_float() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    element(
        &mut document,
        body,
        "div",
        &[("style", "float:left;width:100px;height:100px")],
    );
    let bfc = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flow-root;height:20px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let bfc_box = find_box_for_node(&layout, bfc).expect("bfc");
    assert_eq!(bfc_box.content().x, 100.0);
    assert_eq!(bfc_box.content().width, 300.0);
}

#[test]
fn flow_root_prevents_margin_collapse_with_children() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let parent = element(
        &mut document,
        body,
        "div",
        &[("style", "display:flow-root;margin-top:10px")],
    );
    let child = element(
        &mut document,
        parent,
        "div",
        &[("style", "margin-top:30px;height:20px")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);

    let parent_box = find_box_for_node(&layout, parent).expect("parent");
    let child_box = find_box_for_node(&layout, child).expect("child");
    // BFC (flow-root) blocks margin collapse: child's margin stays inside parent.
    assert_eq!(parent_box.content().y, 10.0);
    assert_eq!(child_box.content().y, 40.0);
}
