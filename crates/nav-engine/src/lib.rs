// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Headless core of the Nav browser engine.
//!
//! A [`Page`] reads a local UTF-8 file and parses it into a [`nav_dom`]
//! document. Styling, layout and rendering are intentionally out of scope.

mod page;
mod source;

pub use nav_dom::{Document, NodeData, NodeId};
pub use nav_html::QuirksMode;
pub use page::Page;
pub use source::{Source, SourceError};
