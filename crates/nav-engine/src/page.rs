// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::path::Path;

use nav_css::{ComputedStyle, StyleSheet, StyleTree, stylesheets_from_document};
use nav_dom::{Document, NodeId};
use nav_html::{ParsedDocument, QuirksMode, parse};
use nav_layout::LayoutTree;
use nav_paint::{Canvas, build_display_list, render_to_canvas_scrolled};

use crate::{Source, SourceError};

/// A local page that has been read, parsed and styled.
#[derive(Debug)]
pub struct Page {
    source: Source,
    parsed: ParsedDocument,
    stylesheets: Vec<StyleSheet>,
    styles: StyleTree,
}

impl Page {
    /// Loads a local UTF-8 file, parses it as HTML5 and computes styles.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, SourceError> {
        let source = Source::load(path)?;
        let parsed = parse(source.text());
        let stylesheets = stylesheets_from_document(parsed.document());
        let styles = StyleTree::compute(parsed.document(), &stylesheets);

        Ok(Self {
            source,
            parsed,
            stylesheets,
            styles,
        })
    }

    /// Returns the source the page was loaded from.
    pub fn source(&self) -> &Source {
        &self.source
    }

    /// Returns the parsed document.
    pub fn document(&self) -> &Document {
        self.parsed.document()
    }

    /// Returns the document quirks mode.
    pub fn quirks_mode(&self) -> QuirksMode {
        self.parsed.quirks_mode()
    }

    /// Returns the recoverable HTML parse errors.
    pub fn parse_errors(&self) -> &[String] {
        self.parsed.errors()
    }

    /// Returns the author stylesheets collected from the document.
    pub fn stylesheets(&self) -> &[StyleSheet] {
        &self.stylesheets
    }

    /// Returns the styles computed for every node of the document.
    pub fn styles(&self) -> &StyleTree {
        &self.styles
    }

    /// Returns the computed style of `node`, if the node belongs to this page.
    pub fn style(&self, node: NodeId) -> Option<&ComputedStyle> {
        self.styles.get(node)
    }

    /// Builds a layout tree for the current page using `viewport_width`.
    pub fn layout(&self, viewport_width: f32) -> LayoutTree {
        LayoutTree::build(self.document(), &self.styles, viewport_width)
    }

    /// Renders the page to an RGBA canvas.
    pub fn render(&self, viewport_width: u32, viewport_height: u32) -> Canvas {
        self.render_scrolled(viewport_width, viewport_height, 0.0)
    }

    /// Renders the page to an RGBA canvas with a vertical scroll offset.
    pub fn render_scrolled(
        &self,
        viewport_width: u32,
        viewport_height: u32,
        scroll_y: f32,
    ) -> Canvas {
        let layout = self.layout(viewport_width as f32);
        let list = build_display_list(&layout);
        render_to_canvas_scrolled(
            &list,
            viewport_width,
            viewport_height,
            nav_css::Color::WHITE,
            scroll_y,
        )
    }

    /// Returns the laid-out content height for a viewport width.
    pub fn content_height(&self, viewport_width: f32) -> f32 {
        self.layout(viewport_width).content_height()
    }
}
