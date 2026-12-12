// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The HTML fragment serialization algorithm of the HTML standard, which
//! `innerHTML` reads.

use crate::HTML_NAMESPACE;
use crate::document::Document;
use crate::node::{NodeData, NodeId};

/// Elements that have no end tag and whose children are not serialized.
const VOID: &[&str] = &[
    "area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "img", "input",
    "keygen", "link", "meta", "param", "source", "track", "wbr",
];

/// Elements whose text children are written as they are.
const RAW_TEXT: &[&str] = &[
    "style",
    "script",
    "xmp",
    "iframe",
    "noembed",
    "noframes",
    "plaintext",
];

/// Serializes the children of `node` as HTML, as `innerHTML` returns them.
/// Template contents are children in this document, and are serialized as
/// such.
pub fn serialize_children(document: &Document, node: NodeId) -> String {
    let mut out = String::new();
    children(document, node, &mut out);
    out
}

fn children(document: &Document, parent: NodeId, out: &mut String) {
    let raw = match document.node(parent).map(|node| node.data()) {
        Some(NodeData::Element(element)) => {
            element.namespace() == HTML_NAMESPACE && RAW_TEXT.contains(&element.name())
        }
        _ => false,
    };
    for child in document.children(parent) {
        let Some(node) = document.node(child) else {
            continue;
        };
        match node.data() {
            NodeData::Element(element) => {
                out.push('<');
                out.push_str(element.name());
                for attribute in element.attributes() {
                    out.push(' ');
                    match attribute.namespace() {
                        "" => {}
                        "http://www.w3.org/XML/1998/namespace" => out.push_str("xml:"),
                        "http://www.w3.org/2000/xmlns/" if attribute.name() != "xmlns" => {
                            out.push_str("xmlns:");
                        }
                        "http://www.w3.org/1999/xlink" => out.push_str("xlink:"),
                        _ => {}
                    }
                    out.push_str(attribute.name());
                    out.push_str("=\"");
                    escape(attribute.value(), true, out);
                    out.push('"');
                }
                out.push('>');
                let void = element.namespace() == HTML_NAMESPACE && VOID.contains(&element.name());
                if !void {
                    children(document, child, out);
                    out.push_str("</");
                    out.push_str(element.name());
                    out.push('>');
                }
            }
            NodeData::Text(text) if raw => out.push_str(text),
            NodeData::Text(text) => escape(text, false, out),
            NodeData::Comment(text) => {
                out.push_str("<!--");
                out.push_str(text);
                out.push_str("-->");
            }
            NodeData::Doctype(doctype) => {
                out.push_str("<!DOCTYPE ");
                out.push_str(doctype.name());
                out.push('>');
            }
            NodeData::Document => {}
        }
    }
}

/// Escapes a string: `&`, no-break spaces, `<` and `>` always, `"` in an
/// attribute value.
fn escape(text: &str, attribute: bool, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
}
