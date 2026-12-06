// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_engine::{Document, NodeData, NodeId};

/// Renders a document tree as indented plain text for diagnostics.
pub(crate) fn dump(document: &Document) -> String {
    let mut output = String::new();
    write_node(document, document.root(), 0, &mut output);
    output
}

fn write_node(document: &Document, node: NodeId, depth: usize, output: &mut String) {
    let Some(data) = document.node(node).map(|node| node.data()) else {
        return;
    };

    for _ in 0..depth {
        output.push_str("  ");
    }

    match data {
        NodeData::Document => output.push_str("#document\n"),
        NodeData::Doctype(doctype) => {
            output.push_str("<!doctype ");
            output.push_str(doctype.name());
            output.push_str(">\n");
        }
        NodeData::Element(element) => {
            output.push('<');
            output.push_str(element.name());
            for attribute in element.attributes() {
                output.push_str(&format!(" {}={:?}", attribute.name(), attribute.value()));
            }
            output.push_str(">\n");
        }
        NodeData::Text(text) => {
            output.push_str(&format!("{text:?}"));
            output.push('\n');
        }
        NodeData::Comment(text) => {
            output.push_str("<!--");
            output.push_str(text);
            output.push_str("-->\n");
        }
    }

    for child in document.children(node) {
        write_node(document, child, depth + 1, output);
    }
}
