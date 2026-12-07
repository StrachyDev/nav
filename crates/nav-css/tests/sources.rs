// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_css::{StyleSource, style_sources_from_document};
use nav_dom::{Attribute, Document, NodeId};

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

#[test]
fn collects_inline_and_external_stylesheets_in_document_order() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let head = element(&mut document, html, "head", &[]);
    let body = element(&mut document, html, "body", &[]);

    let style = element(&mut document, head, "style", &[]);
    text(&mut document, style, "p { color: red; }");
    element(
        &mut document,
        head,
        "link",
        &[("rel", "stylesheet"), ("href", "theme.css")],
    );
    element(
        &mut document,
        head,
        "link",
        &[("rel", "alternate stylesheet"), ("href", "alt.css")],
    );
    element(
        &mut document,
        head,
        "link",
        &[
            ("rel", "stylesheet"),
            ("href", "print.css"),
            ("media", "print"),
        ],
    );
    element(
        &mut document,
        head,
        "link",
        &[
            ("rel", "stylesheet"),
            ("href", "disabled.css"),
            ("disabled", ""),
        ],
    );
    element(
        &mut document,
        head,
        "link",
        &[("rel", "icon"), ("href", "icon.png")],
    );
    element(
        &mut document,
        body,
        "link",
        &[("rel", "stylesheet"), ("href", "body.css")],
    );

    let sources = style_sources_from_document(&document);

    assert_eq!(
        sources,
        vec![
            StyleSource::Inline {
                css: "p { color: red; }".to_owned()
            },
            StyleSource::External {
                href: "theme.css".to_owned()
            },
            StyleSource::External {
                href: "body.css".to_owned()
            },
        ]
    );
}
