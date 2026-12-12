// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Arena-backed document object model for the Nav browser engine.
//!
//! Nodes live in a contiguous arena and are referenced by [`NodeId`] values.
//! The model contains structure only: styling, layout and rendering are
//! intentionally out of scope.

mod document;
mod node;
mod serialize;

pub use document::{Children, Document, TreeError};
pub use node::{Attribute, Doctype, Element, Node, NodeData, NodeId};
pub use serialize::serialize_children;

/// Namespace of HTML elements.
pub const HTML_NAMESPACE: &str = "http://www.w3.org/1999/xhtml";
