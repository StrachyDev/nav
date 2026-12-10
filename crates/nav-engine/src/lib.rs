// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Headless core of the Nav browser engine.
//!
//! A [`Page`] reads a local UTF-8 file, parses it into a [`nav_dom`]
//! document, computes a [`StyleTree`], builds a [`LayoutTree`], and can
//! produce a headless raster image.

mod page;
mod source;

pub use nav_css::{
    BorderStyle, Color, ComputedStyle, Dimension, Display, Edges, FontStyle, FontWeight,
    LineHeight, MarginValue, Margins, Padding, ScrollSnapAlign, ScrollSnapType, StyleSheet,
    StyleTree, TextDecoration, TextTransform,
};
pub use nav_css::{Clear, FloatSide};
pub use nav_dom::{Document, NodeData, NodeId};
pub use nav_html::QuirksMode;
pub use nav_layout::{BoxId, ImageData, LayoutBox, LayoutTree, Rect, ScrollableArea};
pub use nav_paint::{
    Canvas, DisplayItem, DisplayList, Scrollbar, build_display_list, horizontal_scrollbar,
    render_to_canvas, vertical_scrollbar,
};
pub use nav_text::{GlyphBitmap, LineMetrics, TextEngine, TextStyle};
pub use page::Page;
pub use source::{Source, SourceError};
