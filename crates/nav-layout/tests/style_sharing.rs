// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::sync::Arc;

use nav_css::{StyleSheet, StyleTree};
use nav_dom::{Attribute, Document, NodeId};
use nav_layout::LayoutTree;

fn element(document: &mut Document, parent: NodeId, name: &str, class: &str) -> NodeId {
    let node = document.create_element(name, [Attribute::new("class", class)]);
    document.append_child(parent, node).expect("append element");
    node
}

#[test]
fn boxes_share_styles_instead_of_copying_them() {
    let mut document = Document::new();
    let root = document.root();
    let body = element(&mut document, root, "body", "");
    let first = element(&mut document, body, "div", "card");
    let second = element(&mut document, body, "div", "card");
    let different = element(&mut document, body, "div", "other");
    let styles = StyleTree::compute(
        &document,
        &[StyleSheet::parse(
            "div { color: red; } .other { color: blue; }",
        )],
    );
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let style = |node| {
        layout
            .boxes()
            .iter()
            .find(|layout_box| layout_box.node() == Some(node))
            .map(|layout_box| layout_box.style_arc())
            .expect("box")
    };
    assert!(Arc::ptr_eq(&style(first), &style(second)));
    assert!(!Arc::ptr_eq(&style(first), &style(different)));
}
