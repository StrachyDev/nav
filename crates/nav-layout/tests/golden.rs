// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Golden snapshots of the layout tree.
//!
//! The fixtures are laid out with the deterministic bitmap text backend, so
//! the snapshots only change when layout logic changes. Regenerate them with
//! `UPDATE_GOLDEN=1 cargo test -p nav-layout --test golden` and review the
//! diff before committing.

use std::fs;
use std::path::Path;

use nav_css::{StyleSheet, StyleSource, StyleTree, style_sources_from_document};
use nav_dom::{Document, NodeData};
use nav_html::parse;
use nav_layout::{BoxId, LayoutBox, LayoutTree};

const FIXTURES: &[(&str, &str)] = &[
    ("blocks", include_str!("fixtures/blocks.html")),
    ("inline", include_str!("fixtures/inline.html")),
    ("box-model", include_str!("fixtures/box-model.html")),
    ("contents", include_str!("fixtures/contents.html")),
];

#[test]
fn layout_matches_golden_snapshots() {
    for (name, html) in FIXTURES {
        let document = parse(html).into_document();
        let styles = StyleTree::compute(&document, &author_sheets(&document));
        let layout = LayoutTree::build(&document, &styles, 640.0);
        let actual = dump(&document, &layout);
        assert_golden(&format!("{name}.layout.txt"), &actual);
    }
}

fn author_sheets(document: &Document) -> Vec<StyleSheet> {
    let mut sheets = Vec::new();
    for source in style_sources_from_document(document) {
        if let StyleSource::Inline { css } = source {
            sheets.push(StyleSheet::parse(&css));
        }
    }
    sheets
}

fn dump(document: &Document, layout: &LayoutTree) -> String {
    let mut output = String::new();
    if let Some(root) = layout.root() {
        write_box(document, layout, root, 0, &mut output);
    }
    output
}

fn write_box(
    document: &Document,
    layout: &LayoutTree,
    id: BoxId,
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
    output.push_str(" flow=");
    output.push_str(if layout_box.is_block() {
        "block"
    } else {
        "inline"
    });
    let rect = layout_box.content();
    output.push_str(&format!(
        " content=({}, {}, {}, {})",
        number(rect.x),
        number(rect.y),
        number(rect.width),
        number(rect.height)
    ));
    output.push('\n');

    for &child in layout_box.children() {
        write_box(document, layout, child, depth + 1, output);
    }
}

fn label(document: &Document, layout_box: &LayoutBox) -> String {
    if let Some(text) = layout_box.text() {
        return format!("text {text:?}");
    }
    if let Some(node) = layout_box.node() {
        return match document.node(node).map(|node| node.data()) {
            Some(NodeData::Element(element)) => format!("<{}>", element.name()),
            Some(NodeData::Text(text)) => format!("text {text:?}"),
            Some(NodeData::Document) => "#document".to_owned(),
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

fn number(value: f32) -> String {
    let value = if value.abs() < 0.005 { 0.0 } else { value };
    format!("{value:.2}")
}

fn assert_golden(name: &str, actual: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name);

    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create golden directory");
        }
        fs::write(&path, actual).expect("write golden file");
        return;
    }

    let expected = fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!(
            "missing golden file {} ({error}); run with UPDATE_GOLDEN=1",
            path.display()
        )
    });
    assert_eq!(
        actual,
        expected,
        "layout golden mismatch for {}",
        path.display()
    );
}
