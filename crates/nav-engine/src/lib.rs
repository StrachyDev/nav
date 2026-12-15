// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Headless core of the Nav browser engine.
//!
//! A [`Page`] is built from a document (a local file with [`Page::load`], or
//! any URL with a [`PageLoader`]), parsed into a [`nav_dom`] document, styled
//! into a [`StyleTree`], laid out into a [`LayoutTree`], and can produce a
//! headless raster image. Pages also answer the questions a browser shell
//! asks: which link is under the pointer, where a `#fragment` is, what the
//! title is.

mod loader;
mod page;
#[cfg(feature = "scripts")]
mod scripts;
mod source;
mod subresources;

pub use loader::{LoadError, PageLoader};
pub use nav_css::{
    BorderRadius, BorderStyle, Color, ComputedStyle, DEFAULT_VIEWPORT_WIDTH, Dimension, Display,
    Edges, FontStyle, FontWeight, LineHeight, MarginValue, Margins, Padding, ScrollSnapAlign,
    ScrollSnapType, StyleSheet, StyleTree, TextDecoration, TextTransform,
};
pub use nav_css::{Clear, FloatSide};
pub use nav_dom::{Document, NodeData, NodeId};
/// The viewport a page's scripts see, with the `scripts` feature.
#[cfg(feature = "scripts")]
pub use nav_dom_js::Viewport;
/// Whether a page is shown, as its scripts see it, with the `scripts`
/// feature.
#[cfg(feature = "scripts")]
pub use nav_dom_js::Visibility;
pub use nav_html::QuirksMode;
/// The errors that stop a page's scripts, and their kinds, with the
/// `scripts` feature.
#[cfg(feature = "scripts")]
pub use nav_js::{Error as ScriptError, ErrorKind as ScriptErrorKind};
pub use nav_layout::{BoxId, ImageData, LayoutBox, LayoutTree, Rect, ScrollableArea};
pub use nav_net::{AddressError, FetchError, Fetcher, Url, file_url, parse_address, search_url};
pub use nav_paint::{
    Canvas, DisplayItem, DisplayList, Scrollbar, build_display_list, horizontal_scrollbar,
    render_to_canvas, vertical_scrollbar,
};
pub use nav_text::{FontFace, GlyphBitmap, LineMetrics, TextEngine, TextStyle};
pub use page::Page;
/// What becomes of a page's scripts, with the `scripts` feature.
#[cfg(feature = "scripts")]
pub use scripts::{NotRun, ScriptObserver, ScriptOutcome, ScriptRecord, ScriptTask};
pub use source::{Source, SourceError};
