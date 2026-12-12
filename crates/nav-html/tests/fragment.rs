// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_dom::NodeData;
use nav_html::{ParseOptions, parse_fragment};

/// The children of the fragment's root element, serialized.
fn fragment(text: &str, context: &str) -> String {
    let document = parse_fragment(text, context, ParseOptions::default()).into_document();
    let root = document
        .children(document.root())
        .find(|child| {
            matches!(
                document.node(*child).map(nav_dom::Node::data),
                Some(NodeData::Element(_))
            )
        })
        .expect("a root element");
    nav_dom::serialize_children(&document, root)
}

#[test]
fn parses_fragments_in_their_context() {
    assert_eq!(fragment("<p>one<p>two", "div"), "<p>one</p><p>two</p>");
    assert_eq!(
        fragment("<tr><td>1</td></tr>", "tbody"),
        "<tr><td>1</td></tr>"
    );
    // Raw text and escapable raw text keep markup as text.
    assert_eq!(fragment("<b>x</b>", "textarea"), "&lt;b&gt;x&lt;/b&gt;");
    // Under the fragment's root, outside a `style` element, the text
    // serializes escaped; it is one text node with the markup as written.
    assert_eq!(fragment("p > a {}", "style"), "p &gt; a {}");
    assert_eq!(fragment("<b>", "style"), "&lt;b&gt;");
}
