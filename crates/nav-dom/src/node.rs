// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::num::NonZeroU32;

/// Identifier of a node in a [`Document`](crate::Document).
///
/// A `NodeId` is only meaningful for the document that created it and is
/// deliberately not tied to a memory address.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct NodeId(NonZeroU32);

impl NodeId {
    pub(crate) fn from_index(index: usize) -> Self {
        let value = u32::try_from(index + 1).expect("document contains more than u32::MAX nodes");
        Self(NonZeroU32::new(value).expect("node index is non-zero"))
    }

    /// The node at arena index `index`, as [`NodeId::index`] gives it, for
    /// an embedder that names nodes by number; `None` past `u32::MAX`.
    /// Whether the document has such a node is for [`crate::Document::node`]
    /// to say.
    pub fn from_arena_index(index: usize) -> Option<Self> {
        let value = u32::try_from(index.checked_add(1)?).ok()?;
        NonZeroU32::new(value).map(Self)
    }

    /// Returns the arena index of this node.
    ///
    /// The index is only meaningful for the document that created the node.
    pub fn index(self) -> usize {
        (self.0.get() - 1) as usize
    }
}

/// A node in the document arena.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub(crate) parent: Option<NodeId>,
    pub(crate) first_child: Option<NodeId>,
    pub(crate) last_child: Option<NodeId>,
    pub(crate) previous_sibling: Option<NodeId>,
    pub(crate) next_sibling: Option<NodeId>,
    pub(crate) data: NodeData,
}

impl Node {
    pub(crate) fn new(data: NodeData) -> Self {
        Self {
            parent: None,
            first_child: None,
            last_child: None,
            previous_sibling: None,
            next_sibling: None,
            data,
        }
    }

    /// Returns the parent of this node, if any.
    pub fn parent(&self) -> Option<NodeId> {
        self.parent
    }

    /// Returns the first child of this node, if any.
    pub fn first_child(&self) -> Option<NodeId> {
        self.first_child
    }

    /// Returns the last child of this node, if any.
    pub fn last_child(&self) -> Option<NodeId> {
        self.last_child
    }

    /// Returns the previous sibling of this node, if any.
    pub fn previous_sibling(&self) -> Option<NodeId> {
        self.previous_sibling
    }

    /// Returns the next sibling of this node, if any.
    pub fn next_sibling(&self) -> Option<NodeId> {
        self.next_sibling
    }

    /// Returns the structural data carried by this node.
    pub fn data(&self) -> &NodeData {
        &self.data
    }
}

/// Structural data carried by a node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeData {
    /// The document root.
    Document,
    /// A doctype declaration.
    Doctype(Doctype),
    /// An element.
    Element(Element),
    /// A text node.
    Text(Box<str>),
    /// A comment node.
    Comment(Box<str>),
}

/// A doctype declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Doctype {
    pub(crate) name: Box<str>,
    pub(crate) public_id: Box<str>,
    pub(crate) system_id: Box<str>,
}

impl Doctype {
    /// Returns the doctype name, for example `html`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the public identifier, or an empty string.
    pub fn public_id(&self) -> &str {
        &self.public_id
    }

    /// Returns the system identifier, or an empty string.
    pub fn system_id(&self) -> &str {
        &self.system_id
    }
}

/// An element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Element {
    pub(crate) namespace: Box<str>,
    pub(crate) name: Box<str>,
    pub(crate) attributes: Box<[Attribute]>,
}

impl Element {
    /// Returns the element namespace.
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    /// Returns the element name, for example `div`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the element attributes in source order.
    pub fn attributes(&self) -> &[Attribute] {
        &self.attributes
    }

    /// Returns the value of the first attribute named `name` in no namespace.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| attribute.namespace.is_empty() && attribute.name.as_ref() == name)
            .map(|attribute| &*attribute.value)
    }
}

/// A name/value pair attached to an element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribute {
    pub(crate) namespace: Box<str>,
    pub(crate) name: Box<str>,
    pub(crate) value: Box<str>,
}

impl Attribute {
    /// Creates an attribute in no namespace.
    pub fn new(name: impl Into<Box<str>>, value: impl Into<Box<str>>) -> Self {
        Self {
            namespace: Box::default(),
            name: name.into(),
            value: value.into(),
        }
    }

    /// Creates an attribute in the given namespace.
    pub fn new_in_namespace(
        namespace: impl Into<Box<str>>,
        name: impl Into<Box<str>>,
        value: impl Into<Box<str>>,
    ) -> Self {
        Self {
            namespace: namespace.into(),
            name: name.into(),
            value: value.into(),
        }
    }

    /// Returns the attribute namespace, or an empty string.
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    /// Returns the attribute local name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the attribute value.
    pub fn value(&self) -> &str {
        &self.value
    }
}
