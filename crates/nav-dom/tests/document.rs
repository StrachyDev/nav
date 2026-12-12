// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_dom::{Attribute, Document, NodeData, TreeError};

fn children(document: &Document, parent: nav_dom::NodeId) -> Vec<nav_dom::NodeId> {
    document.children(parent).collect()
}

#[test]
fn new_document_has_a_single_root() {
    let document = Document::new();
    let root = document.root();
    let node = document.node(root).expect("root exists");

    assert!(matches!(node.data(), NodeData::Document));
    assert_eq!(node.parent(), None);
    assert_eq!(node.first_child(), None);
    assert_eq!(node.last_child(), None);
    assert!(children(&document, root).is_empty());
}

#[test]
fn creates_structural_nodes() {
    let mut document = Document::new();
    let element = document.create_element(
        "section",
        [
            Attribute::new("class", "hero"),
            Attribute::new("id", "main"),
        ],
    );
    let text = document.create_text("hello");
    let comment = document.create_comment("note");
    let doctype = document.create_doctype("html", "", "");

    let NodeData::Element(data) = document.node(element).expect("element").data() else {
        panic!("expected an element");
    };
    assert_eq!(data.namespace(), nav_dom::HTML_NAMESPACE);
    assert_eq!(data.name(), "section");
    assert_eq!(data.attributes().len(), 2);
    assert_eq!(data.attribute("class"), Some("hero"));
    assert_eq!(data.attribute("id"), Some("main"));
    assert_eq!(data.attribute("missing"), None);

    assert_eq!(
        document.node(text).expect("text").data(),
        &NodeData::Text("hello".into())
    );
    assert_eq!(
        document.node(comment).expect("comment").data(),
        &NodeData::Comment("note".into())
    );

    let NodeData::Doctype(data) = document.node(doctype).expect("doctype").data() else {
        panic!("expected a doctype");
    };
    assert_eq!(data.name(), "html");
    assert_eq!(data.public_id(), "");
    assert_eq!(data.system_id(), "");
}

#[test]
fn creates_an_element_in_another_namespace() {
    let mut document = Document::new();
    let element = document.create_element_in_namespace(
        "http://www.w3.org/2000/svg",
        "circle",
        [Attribute::new("r", "10")],
    );

    let NodeData::Element(data) = document.node(element).expect("element").data() else {
        panic!("expected an element");
    };
    assert_eq!(data.namespace(), "http://www.w3.org/2000/svg");
    assert_eq!(data.name(), "circle");
}

#[test]
fn appends_text_to_an_existing_text_node() {
    let mut document = Document::new();
    let text = document.create_text("Hello");

    document.append_text(text, " world").expect("append text");

    assert_eq!(
        document.node(text).expect("text").data(),
        &NodeData::Text("Hello world".into())
    );
}

#[test]
fn append_text_rejects_non_text_nodes() {
    let mut document = Document::new();
    let element = document.create_element("p", []);

    assert_eq!(
        document.append_text(element, "text"),
        Err(TreeError::NotTextNode)
    );
}

#[test]
fn adds_only_missing_attributes() {
    let mut document = Document::new();
    let element = document.create_element("div", [Attribute::new("class", "first")]);

    document
        .add_attributes_if_missing(
            element,
            [
                Attribute::new("class", "ignored"),
                Attribute::new("id", "main"),
            ],
        )
        .expect("add attributes");

    let NodeData::Element(data) = document.node(element).expect("element").data() else {
        panic!("expected an element");
    };
    assert_eq!(data.attribute("class"), Some("first"));
    assert_eq!(data.attribute("id"), Some("main"));
    assert_eq!(data.attributes().len(), 2);
}

#[test]
fn keeps_attributes_whose_names_only_differ_by_namespace() {
    let mut document = Document::new();
    let element = document.create_element(
        "use",
        [Attribute::new_in_namespace(
            "http://www.w3.org/1999/xlink",
            "href",
            "#icon",
        )],
    );

    document
        .add_attributes_if_missing(
            element,
            [
                Attribute::new("href", "plain"),
                Attribute::new_in_namespace("http://www.w3.org/1999/xlink", "href", "ignored"),
            ],
        )
        .expect("add attributes");

    let NodeData::Element(data) = document.node(element).expect("element").data() else {
        panic!("expected an element");
    };
    assert_eq!(data.attribute("href"), Some("plain"));
    assert_eq!(data.attributes().len(), 2);
    let xlink = data
        .attributes()
        .iter()
        .find(|attribute| attribute.namespace() == "http://www.w3.org/1999/xlink")
        .expect("xlink href");
    assert_eq!(xlink.name(), "href");
    assert_eq!(xlink.value(), "#icon");
}

#[test]
fn add_attributes_rejects_non_elements() {
    let mut document = Document::new();
    let text = document.create_text("text");

    assert_eq!(
        document.add_attributes_if_missing(text, [Attribute::new("id", "main")]),
        Err(TreeError::NotElement)
    );
}

#[test]
fn appends_children_and_links_them() {
    let mut document = Document::new();
    let root = document.root();
    let first = document.create_text("first");
    let second = document.create_element("p", []);

    document.append_child(root, first).expect("append first");
    document.append_child(root, second).expect("append second");

    let root_node = document.node(root).expect("root");
    assert_eq!(root_node.first_child(), Some(first));
    assert_eq!(root_node.last_child(), Some(second));

    let first_node = document.node(first).expect("first");
    assert_eq!(first_node.parent(), Some(root));
    assert_eq!(first_node.previous_sibling(), None);
    assert_eq!(first_node.next_sibling(), Some(second));

    let second_node = document.node(second).expect("second");
    assert_eq!(second_node.parent(), Some(root));
    assert_eq!(second_node.previous_sibling(), Some(first));
    assert_eq!(second_node.next_sibling(), None);

    assert_eq!(children(&document, root), vec![first, second]);
}

#[test]
fn inserts_before_a_middle_child() {
    let mut document = Document::new();
    let root = document.root();
    let first = document.create_text("first");
    let middle = document.create_text("middle");
    let last = document.create_text("last");

    document.append_child(root, first).expect("append first");
    document.append_child(root, last).expect("append last");
    document.insert_before(last, middle).expect("insert middle");

    assert_eq!(children(&document, root), vec![first, middle, last]);
    assert_eq!(
        document.node(first).expect("first").next_sibling(),
        Some(middle)
    );
    assert_eq!(
        document.node(middle).expect("middle").previous_sibling(),
        Some(first)
    );
    assert_eq!(
        document.node(middle).expect("middle").next_sibling(),
        Some(last)
    );
    assert_eq!(
        document.node(last).expect("last").previous_sibling(),
        Some(middle)
    );
}

#[test]
fn inserts_before_the_first_child() {
    let mut document = Document::new();
    let root = document.root();
    let first = document.create_text("first");
    let inserted = document.create_text("inserted");

    document.append_child(root, first).expect("append first");
    document
        .insert_before(first, inserted)
        .expect("insert first");

    assert_eq!(children(&document, root), vec![inserted, first]);
    let root_node = document.node(root).expect("root");
    assert_eq!(root_node.first_child(), Some(inserted));
    assert_eq!(root_node.last_child(), Some(first));
    assert_eq!(
        document.node(inserted).expect("inserted").parent(),
        Some(root)
    );
    assert_eq!(
        document
            .node(inserted)
            .expect("inserted")
            .previous_sibling(),
        None
    );
    assert_eq!(
        document.node(inserted).expect("inserted").next_sibling(),
        Some(first)
    );
    assert_eq!(
        document.node(first).expect("first").previous_sibling(),
        Some(inserted)
    );
}

#[test]
fn inserting_a_node_before_itself_is_a_no_op() {
    let mut document = Document::new();
    let root = document.root();
    let node = document.create_text("node");

    document.append_child(root, node).expect("append");

    document
        .insert_before(node, node)
        .expect("self insertion is a no-op");

    assert_eq!(children(&document, root), vec![node]);
}

#[test]
fn appending_a_node_moves_it() {
    let mut document = Document::new();
    let root = document.root();
    let first_parent = document.create_element("div", []);
    let second_parent = document.create_element("section", []);
    let moved = document.create_text("moved");
    let remaining = document.create_text("remaining");

    document
        .append_child(root, first_parent)
        .expect("append first parent");
    document
        .append_child(root, second_parent)
        .expect("append second parent");
    document
        .append_child(first_parent, moved)
        .expect("append moved");
    document
        .append_child(first_parent, remaining)
        .expect("append remaining");

    document
        .append_child(second_parent, moved)
        .expect("move node");

    assert_eq!(children(&document, first_parent), vec![remaining]);
    assert_eq!(children(&document, second_parent), vec![moved]);

    let moved_node = document.node(moved).expect("moved");
    assert_eq!(moved_node.parent(), Some(second_parent));
    assert_eq!(moved_node.previous_sibling(), None);
    assert_eq!(moved_node.next_sibling(), None);

    let remaining_node = document.node(remaining).expect("remaining");
    assert_eq!(remaining_node.previous_sibling(), None);
    assert_eq!(remaining_node.next_sibling(), None);
}

#[test]
fn detaching_a_middle_child_repairs_links() {
    let mut document = Document::new();
    let root = document.root();
    let first = document.create_text("first");
    let middle = document.create_text("middle");
    let last = document.create_text("last");

    for node in [first, middle, last] {
        document.append_child(root, node).expect("append");
    }

    document.detach(middle).expect("detach middle");

    assert_eq!(children(&document, root), vec![first, last]);
    assert_eq!(
        document.node(first).expect("first").next_sibling(),
        Some(last)
    );
    assert_eq!(
        document.node(last).expect("last").previous_sibling(),
        Some(first)
    );

    let middle_node = document.node(middle).expect("middle");
    assert_eq!(middle_node.parent(), None);
    assert_eq!(middle_node.previous_sibling(), None);
    assert_eq!(middle_node.next_sibling(), None);
}

#[test]
fn detaching_covers_boundaries_and_the_root() {
    let mut document = Document::new();
    let root = document.root();
    let first = document.create_text("first");
    let last = document.create_text("last");

    document.append_child(root, first).expect("append first");
    document.append_child(root, last).expect("append last");

    document.detach(last).expect("detach last");
    assert_eq!(document.node(root).expect("root").last_child(), Some(first));

    document.detach(first).expect("detach first");
    let root_node = document.node(root).expect("root");
    assert_eq!(root_node.first_child(), None);
    assert_eq!(root_node.last_child(), None);

    document
        .detach(root)
        .expect("detaching the root is a no-op");
    assert_eq!(document.node(root).expect("root").parent(), None);
}

#[test]
fn rejects_nodes_from_another_document() {
    let mut source = Document::new();
    let foreign = source.create_text("foreign");
    let mut document = Document::new();

    assert_eq!(
        document.append_child(document.root(), foreign),
        Err(TreeError::UnknownNode)
    );
    assert_eq!(document.detach(foreign), Err(TreeError::UnknownNode));
    assert!(children(&document, foreign).is_empty());
}

#[test]
fn rejects_moving_the_root() {
    let mut document = Document::new();
    let root = document.root();
    let child = document.create_text("child");
    document.append_child(root, child).expect("append");

    assert_eq!(
        document.append_child(child, root),
        Err(TreeError::CannotMoveRoot)
    );
    assert_eq!(
        document.insert_before(child, root),
        Err(TreeError::CannotMoveRoot)
    );
}

#[test]
fn rejects_inserting_before_the_root() {
    let mut document = Document::new();
    let child = document.create_text("child");

    assert_eq!(
        document.insert_before(document.root(), child),
        Err(TreeError::CannotInsertBeforeRoot)
    );
}

#[test]
fn rejects_cycles() {
    let mut document = Document::new();
    let root = document.root();
    let parent = document.create_element("div", []);
    let child = document.create_element("span", []);

    document.append_child(root, parent).expect("append parent");
    document.append_child(parent, child).expect("append child");

    assert_eq!(
        document.append_child(child, parent),
        Err(TreeError::WouldCreateCycle)
    );
    assert_eq!(
        document.append_child(parent, parent),
        Err(TreeError::WouldCreateCycle)
    );

    assert_eq!(children(&document, root), vec![parent]);
    assert_eq!(children(&document, parent), vec![child]);
}

#[test]
fn tree_errors_can_be_displayed() {
    assert_eq!(
        TreeError::UnknownNode.to_string(),
        "node does not belong to this document"
    );
    assert_eq!(
        TreeError::CannotMoveRoot.to_string(),
        "the document root cannot be moved"
    );
    assert_eq!(
        TreeError::CannotInsertBeforeRoot.to_string(),
        "the document root has no siblings"
    );
    assert_eq!(
        TreeError::WouldCreateCycle.to_string(),
        "moving this node would create a cycle"
    );
    assert_eq!(
        TreeError::NotTextNode.to_string(),
        "the target node is not a text node"
    );
    assert_eq!(
        TreeError::NotElement.to_string(),
        "the target node is not an element"
    );
}

#[test]
fn sets_and_removes_attributes() {
    let mut document = Document::new();
    let element = document.create_element("div", [Attribute::new("id", "a")]);
    document.set_attribute(element, "id", "b").expect("set");
    document
        .set_attribute(element, "class", "c")
        .expect("added");
    let NodeData::Element(data) = document.node(element).expect("node").data() else {
        panic!("an element");
    };
    let names: Vec<_> = data
        .attributes()
        .iter()
        .map(|attribute| (attribute.name(), attribute.value()))
        .collect();
    assert_eq!(names, [("id", "b"), ("class", "c")]);
    assert_eq!(document.remove_attribute(element, "id"), Ok(true));
    assert_eq!(document.remove_attribute(element, "id"), Ok(false));
    let text = document.create_text("t");
    assert_eq!(
        document.set_attribute(text, "id", "x"),
        Err(TreeError::NotElement)
    );
}

#[test]
fn changes_character_data() {
    let mut document = Document::new();
    let text = document.create_text("old");
    let comment = document.create_comment("old");
    document.set_character_data(text, "new").expect("text");
    document
        .set_character_data(comment, "new")
        .expect("comment");
    assert_eq!(
        document.node(text).expect("node").data(),
        &NodeData::Text("new".into())
    );
    let element = document.create_element("p", []);
    assert_eq!(
        document.set_character_data(element, "x"),
        Err(TreeError::NotCharacterData)
    );
}

#[test]
fn serializes_children_as_html() {
    let mut document = Document::new();
    let root = document.root();
    let div = document.create_element("div", [Attribute::new("title", "a\"b<c>&\u{a0}")]);
    document.append_child(root, div).expect("append");
    let text = document.create_text("1 < 2 & 3 > 0\u{a0}");
    document.append_child(div, text).expect("append");
    let br = document.create_element("br", []);
    document.append_child(div, br).expect("append");
    let script = document.create_element("script", []);
    document.append_child(div, script).expect("append");
    let code = document.create_text("if (a < b && c) {}");
    document.append_child(script, code).expect("append");
    let comment = document.create_comment(" note ");
    document.append_child(div, comment).expect("append");
    assert_eq!(
        nav_dom::serialize_children(&document, root),
        "<div title=\"a&quot;b&lt;c&gt;&amp;&nbsp;\">1 &lt; 2 &amp; 3 &gt; 0&nbsp;<br><script>if (a < b && c) {}</script><!-- note --></div>"
    );
}

#[test]
fn imports_a_subtree_from_another_document() {
    let mut source = Document::new();
    let div = source.create_element("div", [Attribute::new("id", "a")]);
    let text = source.create_text("t");
    let em = source.create_element("em", []);
    let inner = source.create_text("e");
    source.append_child(div, text).expect("append");
    source.append_child(div, em).expect("append");
    source.append_child(em, inner).expect("append");
    let mut target = Document::new();
    let copy = target.import(&source, div).expect("imports");
    let root = target.root();
    target.append_child(root, copy).expect("append");
    assert_eq!(
        nav_dom::serialize_children(&target, root),
        "<div id=\"a\">t<em>e</em></div>"
    );
    assert_eq!(nav_dom::serialize_children(&source, div), "t<em>e</em>");
}
