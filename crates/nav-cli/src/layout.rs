// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_engine::{Document, LayoutBox, LayoutTree, NodeData};

/// Renders the layout tree as indented plain text for diagnostics.
pub(crate) fn dump(document: &Document, layout: &LayoutTree) -> String {
    let mut output = String::new();
    if let Some(root) = layout.root() {
        write_box(document, layout, root, 0, &mut output);
    }
    output
}

fn write_box(
    document: &Document,
    layout: &LayoutTree,
    id: nav_engine::BoxId,
    depth: usize,
    output: &mut String,
) {
    let Some(layout_box) = layout.get(id) else {
        return;
    };

    for _ in 0..depth {
        output.push_str("  ");
    }
    output.push_str(&label(document, layout_box));
    let rect = layout_box.content();
    output.push_str(&format!(
        " at ({}, {}) size {}x{}",
        rect.x, rect.y, rect.width, rect.height
    ));
    output.push('\n');

    for &child in layout_box.children() {
        write_box(document, layout, child, depth + 1, output);
    }
}

fn label(document: &Document, layout_box: &LayoutBox) -> String {
    if let Some(text) = layout_box.text() {
        return format!("{text:?}");
    }
    if let Some(node) = layout_box.node() {
        return match document.node(node).map(|node| node.data()) {
            Some(NodeData::Element(element)) => format!("<{}>", element.name()),
            Some(NodeData::Document) => "#document".to_owned(),
            Some(NodeData::Text(text)) => format!("{text:?}"),
            Some(NodeData::Comment(_)) => "#comment".to_owned(),
            Some(NodeData::Doctype(doctype)) => format!("<!doctype {}>", doctype.name()),
            None => "#unknown".to_owned(),
        };
    }
    if layout_box.is_block() {
        "anonymous-block".to_owned()
    } else {
        "anonymous-inline".to_owned()
    }
}
