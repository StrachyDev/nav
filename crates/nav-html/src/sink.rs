// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use html5ever::interface::{
    Attribute as HtmlAttribute, ElemName, ElementFlags, NodeOrText, QualName, TreeSink,
};
use html5ever::tendril::StrTendril;
use html5ever::{LocalName, Namespace};
use nav_dom::{Attribute, Document, Node, NodeData, NodeId};

use crate::{ParsedDocument, QuirksMode};

/// Adapter that builds a [`nav_dom::Document`] from `html5ever` callbacks.
///
/// `TreeSink` gives the parser `&self` access, so the document and the parser
/// side tables use `RefCell`. The resulting document is moved out in
/// [`TreeSink::finish`].
pub(crate) struct DomSink {
    document: RefCell<Document>,
    element_names: RefCell<HashMap<NodeId, QualName>>,
    errors: RefCell<Vec<String>>,
    quirks_mode: Cell<QuirksMode>,
}

impl DomSink {
    pub(crate) fn new() -> Self {
        Self {
            document: RefCell::new(Document::new()),
            element_names: RefCell::new(HashMap::new()),
            errors: RefCell::new(Vec::new()),
            quirks_mode: Cell::new(QuirksMode::NoQuirks),
        }
    }

    fn append_text(&self, parent: NodeId, text: &str) {
        let mut document = self.document.borrow_mut();
        let last_child = document.node(parent).and_then(Node::last_child);

        if let Some(last_child) = last_child {
            let is_text = document
                .node(last_child)
                .is_some_and(|node| matches!(node.data(), NodeData::Text(_)));
            if is_text {
                document
                    .append_text(last_child, text)
                    .expect("last child is a text node");
                return;
            }
        }

        let text_node = document.create_text(text);
        document
            .append_child(parent, text_node)
            .expect("a fresh text node can be appended");
    }

    fn insert_text_before(&self, reference: NodeId, text: &str) {
        let mut document = self.document.borrow_mut();
        let previous = document.node(reference).and_then(Node::previous_sibling);

        if let Some(previous) = previous {
            let is_text = document
                .node(previous)
                .is_some_and(|node| matches!(node.data(), NodeData::Text(_)));
            if is_text {
                document
                    .append_text(previous, text)
                    .expect("previous sibling is a text node");
                return;
            }
        }

        let text_node = document.create_text(text);
        document
            .insert_before(reference, text_node)
            .expect("a fresh text node can be inserted");
    }
}

impl TreeSink for DomSink {
    type Handle = NodeId;
    type Output = ParsedDocument;
    type ElemName<'a>
        = ElementName
    where
        Self: 'a;

    fn finish(self) -> Self::Output {
        ParsedDocument {
            document: self.document.into_inner(),
            errors: self.errors.into_inner(),
            quirks_mode: self.quirks_mode.get(),
        }
    }

    fn parse_error(&self, message: Cow<'static, str>) {
        self.errors.borrow_mut().push(message.into_owned());
    }

    fn get_document(&self) -> Self::Handle {
        self.document.borrow().root()
    }

    fn elem_name<'a>(&'a self, target: &'a Self::Handle) -> Self::ElemName<'a> {
        let name = self
            .element_names
            .borrow()
            .get(target)
            .cloned()
            .expect("elem_name is only called on elements");
        ElementName { name }
    }

    fn create_element(
        &self,
        name: QualName,
        attributes: Vec<HtmlAttribute>,
        _flags: ElementFlags,
    ) -> Self::Handle {
        let element = self.document.borrow_mut().create_element_in_namespace(
            &*name.ns,
            &*name.local,
            attributes.into_iter().map(convert_attribute),
        );
        self.element_names.borrow_mut().insert(element, name);
        element
    }

    fn create_comment(&self, text: StrTendril) -> Self::Handle {
        self.document.borrow_mut().create_comment(&*text)
    }

    fn create_pi(&self, target: StrTendril, data: StrTendril) -> Self::Handle {
        // HTML does not produce processing instructions; this representation
        // only exists to satisfy the TreeSink contract.
        self.document
            .borrow_mut()
            .create_comment(format!("?{target} {data}"))
    }

    fn append(&self, parent: &Self::Handle, child: NodeOrText<Self::Handle>) {
        match child {
            NodeOrText::AppendNode(node) => {
                self.document
                    .borrow_mut()
                    .append_child(*parent, node)
                    .expect("parser appends valid nodes");
            }
            NodeOrText::AppendText(text) => self.append_text(*parent, &text),
        }
    }

    fn append_based_on_parent_node(
        &self,
        element: &Self::Handle,
        previous_element: &Self::Handle,
        child: NodeOrText<Self::Handle>,
    ) {
        let has_parent = self
            .document
            .borrow()
            .node(*element)
            .and_then(Node::parent)
            .is_some();

        if has_parent {
            self.append_before_sibling(element, child);
        } else {
            self.append(previous_element, child);
        }
    }

    fn append_doctype_to_document(
        &self,
        name: StrTendril,
        public_id: StrTendril,
        system_id: StrTendril,
    ) {
        let mut document = self.document.borrow_mut();
        let doctype = document.create_doctype(&*name, &*public_id, &*system_id);
        let root = document.root();
        document
            .append_child(root, doctype)
            .expect("doctype can be appended to the root");
    }

    fn get_template_contents(&self, target: &Self::Handle) -> Self::Handle {
        // Template contents are stored as ordinary children for now. This
        // keeps the minimal DOM usable; a dedicated fragment node can be
        // introduced when templates are styled or rendered.
        *target
    }

    fn same_node(&self, left: &Self::Handle, right: &Self::Handle) -> bool {
        left == right
    }

    fn set_quirks_mode(&self, mode: html5ever::interface::QuirksMode) {
        self.quirks_mode.set(mode.into());
    }

    fn append_before_sibling(&self, sibling: &Self::Handle, new_node: NodeOrText<Self::Handle>) {
        match new_node {
            NodeOrText::AppendNode(node) => {
                self.document
                    .borrow_mut()
                    .insert_before(*sibling, node)
                    .expect("parser inserts valid nodes");
            }
            NodeOrText::AppendText(text) => self.insert_text_before(*sibling, &text),
        }
    }

    fn add_attrs_if_missing(&self, target: &Self::Handle, attributes: Vec<HtmlAttribute>) {
        self.document
            .borrow_mut()
            .add_attributes_if_missing(*target, attributes.into_iter().map(convert_attribute))
            .expect("parser adds attributes to elements");
    }

    fn remove_from_parent(&self, target: &Self::Handle) {
        self.document
            .borrow_mut()
            .detach(*target)
            .expect("parser detaches valid nodes");
    }

    fn reparent_children(&self, node: &Self::Handle, new_parent: &Self::Handle) {
        let mut document = self.document.borrow_mut();
        let children: Vec<_> = document.children(*node).collect();
        for child in children {
            document
                .append_child(*new_parent, child)
                .expect("parser moves valid nodes");
        }
    }
}

fn convert_attribute(attribute: HtmlAttribute) -> Attribute {
    Attribute::new(&*attribute.name.local, &*attribute.value)
}

/// Element name returned to `html5ever` from the parser side table.
#[derive(Debug)]
pub(crate) struct ElementName {
    name: QualName,
}

impl ElemName for ElementName {
    fn ns(&self) -> &Namespace {
        &self.name.ns
    }

    fn local_name(&self) -> &LocalName {
        &self.name.local
    }
}
