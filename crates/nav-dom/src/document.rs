// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fmt;

use crate::HTML_NAMESPACE;
use crate::node::{Attribute, Doctype, Element, Node, NodeData, NodeId};

/// An arena-backed document tree.
///
/// A document owns every node it creates. Mutations preserve the parent,
/// child and sibling links so that the tree can be traversed in either
/// direction.
///
/// Cloning a document copies every node, so it is meant for snapshots: a
/// host that runs scripts keeps the live tree in its realm and gives the
/// rendering engine a copy to lay out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    nodes: Vec<Node>,
    root: NodeId,
}

impl Document {
    /// Creates an empty document with a single root node.
    pub fn new() -> Self {
        let mut document = Self {
            nodes: Vec::new(),
            root: NodeId::from_index(0),
        };
        document.nodes.push(Node::new(NodeData::Document));
        document
    }

    /// Returns the document root.
    pub fn root(&self) -> NodeId {
        self.root
    }

    /// Returns the node identified by `id`, if it belongs to this document.
    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(id.index())
    }

    /// Returns the number of nodes in the arena, including detached nodes.
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Creates an HTML element with the given name and attributes.
    pub fn create_element(
        &mut self,
        name: impl Into<Box<str>>,
        attributes: impl IntoIterator<Item = Attribute>,
    ) -> NodeId {
        self.create_element_in_namespace(HTML_NAMESPACE, name, attributes)
    }

    /// Creates an element in the given namespace.
    pub fn create_element_in_namespace(
        &mut self,
        namespace: impl Into<Box<str>>,
        name: impl Into<Box<str>>,
        attributes: impl IntoIterator<Item = Attribute>,
    ) -> NodeId {
        self.push(NodeData::Element(Element {
            namespace: namespace.into(),
            name: name.into(),
            attributes: attributes.into_iter().collect(),
        }))
    }

    /// Creates a text node.
    pub fn create_text(&mut self, text: impl Into<Box<str>>) -> NodeId {
        self.push(NodeData::Text(text.into()))
    }

    /// Creates a comment node.
    pub fn create_comment(&mut self, text: impl Into<Box<str>>) -> NodeId {
        self.push(NodeData::Comment(text.into()))
    }

    /// Creates a doctype node.
    pub fn create_doctype(
        &mut self,
        name: impl Into<Box<str>>,
        public_id: impl Into<Box<str>>,
        system_id: impl Into<Box<str>>,
    ) -> NodeId {
        self.push(NodeData::Doctype(Doctype {
            name: name.into(),
            public_id: public_id.into(),
            system_id: system_id.into(),
        }))
    }

    /// Returns an iterator over the direct children of `parent`.
    ///
    /// The iterator is empty when `parent` does not belong to this document.
    pub fn children(&self, parent: NodeId) -> Children<'_> {
        Children {
            document: self,
            next: self.node(parent).and_then(Node::first_child),
        }
    }

    /// Appends `child` as the last child of `parent`.
    ///
    /// If `child` already has a parent, it is detached first. The document
    /// root cannot be moved, and an operation that would create a cycle is
    /// rejected.
    pub fn append_child(&mut self, parent: NodeId, child: NodeId) -> Result<(), TreeError> {
        self.require(parent)?;
        self.require(child)?;

        if child == self.root {
            return Err(TreeError::CannotMoveRoot);
        }
        if self.is_ancestor_of(child, parent) {
            return Err(TreeError::WouldCreateCycle);
        }

        self.detach(child)?;

        let previous = self.nodes[parent.index()].last_child;
        let child_node = &mut self.nodes[child.index()];
        child_node.parent = Some(parent);
        child_node.previous_sibling = previous;

        match previous {
            Some(previous) => self.nodes[previous.index()].next_sibling = Some(child),
            None => self.nodes[parent.index()].first_child = Some(child),
        }
        self.nodes[parent.index()].last_child = Some(child);

        Ok(())
    }

    /// Inserts `child` immediately before `reference`.
    ///
    /// If `child` already has a parent, it is detached first. The document
    /// root cannot be moved, and an operation that would create a cycle is
    /// rejected.
    pub fn insert_before(&mut self, reference: NodeId, child: NodeId) -> Result<(), TreeError> {
        self.require(reference)?;
        self.require(child)?;

        if reference == child {
            return Ok(());
        }
        if child == self.root {
            return Err(TreeError::CannotMoveRoot);
        }

        let parent = self.nodes[reference.index()]
            .parent
            .ok_or(TreeError::CannotInsertBeforeRoot)?;
        if self.is_ancestor_of(child, parent) {
            return Err(TreeError::WouldCreateCycle);
        }

        self.detach(child)?;

        let previous = self.nodes[reference.index()].previous_sibling;
        let child_node = &mut self.nodes[child.index()];
        child_node.parent = Some(parent);
        child_node.previous_sibling = previous;
        child_node.next_sibling = Some(reference);
        self.nodes[reference.index()].previous_sibling = Some(child);

        match previous {
            Some(previous) => self.nodes[previous.index()].next_sibling = Some(child),
            None => self.nodes[parent.index()].first_child = Some(child),
        }

        Ok(())
    }

    /// Detaches `node` from its parent and siblings.
    ///
    /// Detaching a node that is already detached, including the document
    /// root, is a no-op.
    pub fn detach(&mut self, node: NodeId) -> Result<(), TreeError> {
        self.require(node)?;

        let parent = self.nodes[node.index()].parent;
        let previous = self.nodes[node.index()].previous_sibling;
        let next = self.nodes[node.index()].next_sibling;

        if let Some(parent) = parent {
            if self.nodes[parent.index()].first_child == Some(node) {
                self.nodes[parent.index()].first_child = next;
            }
            if self.nodes[parent.index()].last_child == Some(node) {
                self.nodes[parent.index()].last_child = previous;
            }
        }
        if let Some(previous) = previous {
            self.nodes[previous.index()].next_sibling = next;
        }
        if let Some(next) = next {
            self.nodes[next.index()].previous_sibling = previous;
        }

        let node = &mut self.nodes[node.index()];
        node.parent = None;
        node.previous_sibling = None;
        node.next_sibling = None;

        Ok(())
    }

    /// Appends `text` to an existing text node.
    ///
    /// This is used when a parser would otherwise create adjacent text nodes.
    pub fn append_text(&mut self, node: NodeId, text: &str) -> Result<(), TreeError> {
        let node = self
            .nodes
            .get_mut(node.index())
            .ok_or(TreeError::UnknownNode)?;
        let NodeData::Text(existing) = &mut node.data else {
            return Err(TreeError::NotTextNode);
        };

        let mut combined = String::with_capacity(existing.len() + text.len());
        combined.push_str(existing);
        combined.push_str(text);
        *existing = combined.into_boxed_str();

        Ok(())
    }

    /// Copies `node` of `from`, with its descendants, into this document;
    /// returns the copy, detached.
    pub fn import(&mut self, from: &Document, node: NodeId) -> Result<NodeId, TreeError> {
        let data = from
            .node(node)
            .ok_or(TreeError::UnknownNode)?
            .data()
            .clone();
        let copy = self.push(data);
        let mut pending = vec![(node, copy)];
        while let Some((original, parent)) = pending.pop() {
            for child in from.children(original) {
                let data = from
                    .node(child)
                    .ok_or(TreeError::UnknownNode)?
                    .data()
                    .clone();
                let copied = self.push(data);
                self.append_child(parent, copied)?;
                pending.push((child, copied));
            }
        }
        Ok(copy)
    }

    /// Replaces the data of a text or comment node.
    pub fn set_character_data(&mut self, node: NodeId, data: &str) -> Result<(), TreeError> {
        let node = self
            .nodes
            .get_mut(node.index())
            .ok_or(TreeError::UnknownNode)?;
        match &mut node.data {
            NodeData::Text(existing) | NodeData::Comment(existing) => {
                *existing = Box::from(data);
                Ok(())
            }
            _ => Err(TreeError::NotCharacterData),
        }
    }

    /// Sets the attribute named `name` in no namespace: its value changes
    /// in place, or it is added after the others.
    pub fn set_attribute(
        &mut self,
        node: NodeId,
        name: &str,
        value: &str,
    ) -> Result<(), TreeError> {
        let element = self.element_mut(node)?;
        if let Some(attribute) = element
            .attributes
            .iter_mut()
            .find(|attribute| attribute.namespace.is_empty() && &*attribute.name == name)
        {
            attribute.value = Box::from(value);
            return Ok(());
        }
        let mut attributes = std::mem::take(&mut element.attributes).into_vec();
        attributes.push(Attribute::new(name, value));
        element.attributes = attributes.into_boxed_slice();
        Ok(())
    }

    /// Removes the attribute named `name` in no namespace; returns whether
    /// there was one.
    pub fn remove_attribute(&mut self, node: NodeId, name: &str) -> Result<bool, TreeError> {
        let element = self.element_mut(node)?;
        let Some(place) = element
            .attributes
            .iter()
            .position(|attribute| attribute.namespace.is_empty() && &*attribute.name == name)
        else {
            return Ok(false);
        };
        let mut attributes = std::mem::take(&mut element.attributes).into_vec();
        attributes.remove(place);
        element.attributes = attributes.into_boxed_slice();
        Ok(true)
    }

    fn element_mut(&mut self, node: NodeId) -> Result<&mut Element, TreeError> {
        let node = self
            .nodes
            .get_mut(node.index())
            .ok_or(TreeError::UnknownNode)?;
        match &mut node.data {
            NodeData::Element(element) => Ok(element),
            _ => Err(TreeError::NotElement),
        }
    }

    /// Adds attributes whose names are not already present on an element.
    pub fn add_attributes_if_missing(
        &mut self,
        node: NodeId,
        attributes: impl IntoIterator<Item = Attribute>,
    ) -> Result<(), TreeError> {
        let node = self
            .nodes
            .get_mut(node.index())
            .ok_or(TreeError::UnknownNode)?;
        let NodeData::Element(element) = &mut node.data else {
            return Err(TreeError::NotElement);
        };

        let mut added = Vec::new();
        for attribute in attributes {
            if !element.attributes.iter().any(|existing| {
                existing.namespace == attribute.namespace && existing.name == attribute.name
            }) {
                added.push(attribute);
            }
        }

        if !added.is_empty() {
            let mut combined = element.attributes.to_vec();
            combined.extend(added);
            element.attributes = combined.into_boxed_slice();
        }

        Ok(())
    }

    fn push(&mut self, data: NodeData) -> NodeId {
        let id = NodeId::from_index(self.nodes.len());
        self.nodes.push(Node::new(data));
        id
    }

    fn require(&self, id: NodeId) -> Result<(), TreeError> {
        if self.node(id).is_some() {
            Ok(())
        } else {
            Err(TreeError::UnknownNode)
        }
    }

    fn is_ancestor_of(&self, ancestor: NodeId, mut descendant: NodeId) -> bool {
        loop {
            if descendant == ancestor {
                return true;
            }
            match self.nodes[descendant.index()].parent {
                Some(parent) => descendant = parent,
                None => return false,
            }
        }
    }
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

/// An iterator over the direct children of a node.
#[derive(Debug)]
pub struct Children<'a> {
    document: &'a Document,
    next: Option<NodeId>,
}

impl Iterator for Children<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<Self::Item> {
        let current = self.next?;
        self.next = self.document.node(current).and_then(Node::next_sibling);
        Some(current)
    }
}

/// Errors produced by tree mutations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeError {
    /// The node does not belong to this document.
    UnknownNode,
    /// The document root cannot become a child or a sibling.
    CannotMoveRoot,
    /// The reference node is the document root and has no siblings.
    CannotInsertBeforeRoot,
    /// The requested move would make a node its own ancestor.
    WouldCreateCycle,
    /// The target node is not a text node.
    NotTextNode,
    /// The target node is not an element.
    NotElement,
    /// The target node is neither a text node nor a comment.
    NotCharacterData,
}

impl fmt::Display for TreeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::UnknownNode => "node does not belong to this document",
            Self::CannotMoveRoot => "the document root cannot be moved",
            Self::CannotInsertBeforeRoot => "the document root has no siblings",
            Self::WouldCreateCycle => "moving this node would create a cycle",
            Self::NotTextNode => "the target node is not a text node",
            Self::NotElement => "the target node is not an element",
            Self::NotCharacterData => "the target node is neither a text node nor a comment",
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for TreeError {}
