// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_dom::{Document, Node, NodeData, NodeId};
use nav_html::parse;

fn dump_document(document: &Document) -> String {
    let mut out = String::new();
    for child in document.children(document.root()) {
        dump_node(document, child, 0, &mut out);
    }
    out
}

fn dump_node(document: &Document, node: NodeId, depth: usize, out: &mut String) {
    let Some(node_data) = document.node(node).map(Node::data) else {
        return;
    };
    let indent = "| ".to_string() + &"  ".repeat(depth);
    match node_data {
        NodeData::Document => {
            for child in document.children(node) {
                dump_node(document, child, depth, out);
            }
        }
        NodeData::Doctype(doctype) => {
            out.push_str(&indent);
            out.push_str("<!DOCTYPE ");
            out.push_str(doctype.name());
            let public = doctype.public_id();
            let system = doctype.system_id();
            if !public.is_empty() || !system.is_empty() {
                out.push_str(&format!(" \"{}\" \"{}\"", public, system));
            }
            out.push_str(">\n");
        }
        NodeData::Element(element) => {
            out.push_str(&indent);
            out.push('<');
            match element.namespace() {
                "http://www.w3.org/1998/Math/MathML" => {
                    out.push_str("math ");
                    out.push_str(element.name());
                }
                "http://www.w3.org/2000/svg" => {
                    out.push_str("svg ");
                    out.push_str(element.name());
                }
                _ => out.push_str(element.name()),
            }
            out.push_str(">\n");

            let mut attrs: Vec<_> = element
                .attributes()
                .iter()
                .map(|a| (a.name().to_string(), a.value().to_string()))
                .collect();
            attrs.sort_by(|a, b| a.0.cmp(&b.0));
            for (name, value) in attrs {
                out.push_str(&indent);
                out.push_str("  ");
                out.push_str(&name);
                out.push_str("=\"");
                out.push_str(&value);
                out.push_str("\"\n");
            }

            if element.name() == "template" && element.namespace() == nav_dom::HTML_NAMESPACE {
                out.push_str(&indent);
                out.push_str("  content\n");
                for child in document.children(node) {
                    dump_node(document, child, depth + 2, out);
                }
            } else {
                for child in document.children(node) {
                    dump_node(document, child, depth + 1, out);
                }
            }
        }
        NodeData::Text(text) => {
            out.push_str(&indent);
            out.push('"');
            out.push_str(text);
            out.push_str("\"\n");
        }
        NodeData::Comment(text) => {
            out.push_str(&indent);
            out.push_str("<!-- ");
            out.push_str(text);
            out.push_str(" -->\n");
        }
    }
}

fn assert_tree(input: &str, expected: &str) {
    let parsed = parse(input);
    let actual = dump_document(parsed.document());
    assert_eq!(actual, expected, "input:\n{input}");
}

#[test]
fn tree_construction_smoke_cases() {
    assert_tree(
        "<!doctype html><html><head><title>Nav</title></head><body><p>Hello</p></body></html>",
        concat!(
            "| <!DOCTYPE html>\n",
            "| <html>\n",
            "|   <head>\n",
            "|     <title>\n",
            "|       \"Nav\"\n",
            "|   <body>\n",
            "|     <p>\n",
            "|       \"Hello\"\n",
        ),
    );

    assert_tree(
        "<p>Hello",
        concat!(
            "| <html>\n",
            "|   <head>\n",
            "|   <body>\n",
            "|     <p>\n",
            "|       \"Hello\"\n",
        ),
    );

    assert_tree(
        "<p>Hello &amp; world</p>",
        concat!(
            "| <html>\n",
            "|   <head>\n",
            "|   <body>\n",
            "|     <p>\n",
            "|       \"Hello & world\"\n",
        ),
    );

    assert_tree(
        "<a href=\"/x\" class=\"link\">x</a>",
        concat!(
            "| <html>\n",
            "|   <head>\n",
            "|   <body>\n",
            "|     <a>\n",
            "|       class=\"link\"\n",
            "|       href=\"/x\"\n",
            "|       \"x\"\n",
        ),
    );

    assert_tree(
        "<html><body><!-- note --><p>x</p></body></html>",
        concat!(
            "| <html>\n",
            "|   <head>\n",
            "|   <body>\n",
            "|     <!--  note  -->\n",
            "|     <p>\n",
            "|       \"x\"\n",
        ),
    );

    assert_tree(
        "<html><body><svg><circle r=\"10\"></circle></svg></body></html>",
        concat!(
            "| <html>\n",
            "|   <head>\n",
            "|   <body>\n",
            "|     <svg svg>\n",
            "|       <svg circle>\n",
            "|         r=\"10\"\n",
        ),
    );

    assert_tree(
        "<html><body><template><p>inside</p></template></body></html>",
        concat!(
            "| <html>\n",
            "|   <head>\n",
            "|   <body>\n",
            "|     <template>\n",
            "|       content\n",
            "|         <p>\n",
            "|           \"inside\"\n",
        ),
    );

    assert_tree(
        "<div><span></div>",
        concat!(
            "| <html>\n",
            "|   <head>\n",
            "|   <body>\n",
            "|     <div>\n",
            "|       <span>\n",
        ),
    );
}
