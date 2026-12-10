// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use nav_css::{ComputedStyle, StyleSheet, StyleSource, StyleTree, style_sources_from_document};
use nav_dom::{Document, NodeData, NodeId};
use nav_html::{ParsedDocument, QuirksMode, parse};
use nav_layout::{ImageData, LayoutTree, ScrollableArea};
use nav_paint::{
    Canvas, build_display_list_with_scroll, paint_horizontal_scrollbar, paint_vertical_scrollbar,
    render_to_canvas_scrolled,
};
use nav_text::TextEngine;

use crate::{Source, SourceError};

/// A local page that has been read, parsed and styled.
#[derive(Debug)]
pub struct Page {
    source: Source,
    parsed: ParsedDocument,
    stylesheets: Vec<StyleSheet>,
    styles: StyleTree,
    images: HashMap<NodeId, Arc<ImageData>>,
    text: Arc<TextEngine>,
}

impl Page {
    /// Loads a local UTF-8 file, parses it as HTML5 and computes styles.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, SourceError> {
        let source = Source::load(path)?;
        let parsed = parse(source.text());
        let stylesheets = authored_stylesheets(parsed.document(), source.path());
        let styles = StyleTree::compute(parsed.document(), &stylesheets);
        let images = load_images(parsed.document(), source.path());

        Ok(Self {
            source,
            parsed,
            stylesheets,
            styles,
            images,
            text: Arc::new(TextEngine::embedded()),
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

    /// Returns the decoded images loaded for this page, keyed by node.
    pub fn images(&self) -> &HashMap<NodeId, Arc<ImageData>> {
        &self.images
    }

    /// Returns the text engine shared by layout and paint.
    pub fn text_engine(&self) -> &TextEngine {
        &self.text
    }

    /// Returns the computed style of `node`, if the node belongs to this page.
    pub fn style(&self, node: NodeId) -> Option<&ComputedStyle> {
        self.styles.get(node)
    }

    /// Builds a layout tree for the current page using `viewport_width`.
    pub fn layout(&self, viewport_width: f32) -> LayoutTree {
        self.layout_with_viewport(viewport_width, 600.0)
    }

    /// Builds a layout tree using both viewport dimensions.
    pub fn layout_with_viewport(&self, viewport_width: f32, viewport_height: f32) -> LayoutTree {
        LayoutTree::build_with_viewport_and_images_and_text(
            self.document(),
            &self.styles,
            viewport_width,
            viewport_height,
            &self.images,
            Arc::clone(&self.text),
        )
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
        self.render_with_scroll_offsets(viewport_width, viewport_height, scroll_y, &HashMap::new())
    }

    /// Renders the page with vertical document scrolling and horizontal
    /// offsets for scroll containers, keyed by their element node IDs.
    pub fn render_with_scroll_offsets(
        &self,
        viewport_width: u32,
        viewport_height: u32,
        scroll_y: f32,
        scroll_x: &HashMap<NodeId, f32>,
    ) -> Canvas {
        let layout = self.layout_with_viewport(viewport_width as f32, viewport_height as f32);
        self.render_layout_with_scroll_offsets(
            &layout,
            viewport_width,
            viewport_height,
            scroll_y,
            scroll_x,
        )
    }

    /// Renders a previously built layout with vertical document scrolling and
    /// horizontal offsets for scroll containers.
    ///
    /// The viewer uses this to avoid rebuilding the layout on every scroll.
    pub fn render_layout_with_scroll_offsets(
        &self,
        layout: &LayoutTree,
        viewport_width: u32,
        viewport_height: u32,
        scroll_y: f32,
        scroll_x: &HashMap<NodeId, f32>,
    ) -> Canvas {
        self.render_layout_with_background(
            layout,
            viewport_width,
            viewport_height,
            scroll_y,
            scroll_x,
            canvas_background(self.document(), &self.styles),
        )
    }

    /// Renders a previously built layout with an explicit canvas background.
    ///
    /// This is useful when the caller computed styles for a non-default
    /// viewport and needs the root/body background to match that viewport.
    pub fn render_layout_with_background(
        &self,
        layout: &LayoutTree,
        viewport_width: u32,
        viewport_height: u32,
        scroll_y: f32,
        scroll_x: &HashMap<NodeId, f32>,
        background: nav_css::Color,
    ) -> Canvas {
        let list = build_display_list_with_scroll(layout, scroll_x);
        let mut canvas =
            render_to_canvas_scrolled(&list, viewport_width, viewport_height, background, scroll_y);
        // Scrollbars are an overlay so they never change the laid-out content
        // width, matching the overlay scrollbars Firefox uses.
        paint_vertical_scrollbar(
            &mut canvas,
            viewport_height as f32,
            layout.content_height(),
            scroll_y,
        );
        for area in layout.scrollable_areas() {
            let offset = scroll_x.get(&area.node).copied().unwrap_or(0.0);
            let rect = nav_layout::Rect {
                y: area.rect.y - scroll_y,
                ..area.rect
            };
            paint_horizontal_scrollbar(&mut canvas, rect, area.max_scroll_x, offset);
        }
        canvas
    }

    /// Returns horizontal scroll containers for this viewport.
    pub fn scrollable_areas(
        &self,
        viewport_width: f32,
        viewport_height: f32,
    ) -> Vec<ScrollableArea> {
        self.layout_with_viewport(viewport_width, viewport_height)
            .scrollable_areas()
    }

    /// Returns the laid-out content height for a viewport width.
    pub fn content_height(&self, viewport_width: f32) -> f32 {
        self.layout(viewport_width).content_height()
    }
}

/// Selects the page canvas color. CSS normally propagates the root element's
/// background to the canvas; HTML documents also propagate body background
/// when the root background is transparent.
fn canvas_background(document: &Document, styles: &StyleTree) -> nav_css::Color {
    let root = document.children(document.root()).find(|&node| {
        matches!(
            document.node(node).map(|node| node.data()),
            Some(NodeData::Element(_))
        )
    });
    let Some(root) = root else {
        return nav_css::Color::WHITE;
    };

    let root_background = styles
        .get(root)
        .map(|style| style.background_color)
        .unwrap_or(nav_css::Color::TRANSPARENT);
    if root_background.alpha != 0 {
        return root_background;
    }

    let body = document.children(root).find(|&node| {
        document
            .node(node)
            .is_some_and(|node| matches!(node.data(), NodeData::Element(element) if element.name().eq_ignore_ascii_case("body")))
    });
    body.and_then(|node| styles.get(node))
        .map(|style| style.background_color)
        .filter(|color| color.alpha != 0)
        .unwrap_or(nav_css::Color::WHITE)
}

fn authored_stylesheets(document: &Document, source_path: &Path) -> Vec<StyleSheet> {
    let base = source_path.parent();
    let mut sheets = Vec::new();
    for source in style_sources_from_document(document) {
        match source {
            StyleSource::Inline { css } => sheets.push(StyleSheet::parse(&css)),
            StyleSource::External { href } => {
                let Some(css) = load_local_stylesheet(base, &href) else {
                    continue;
                };
                sheets.push(StyleSheet::parse(&css));
            }
        }
    }
    sheets
}

fn load_local_stylesheet(base: Option<&Path>, href: &str) -> Option<String> {
    let href = href.split(['?', '#']).next().unwrap_or_default();
    if href.is_empty() || href.starts_with("//") || has_url_scheme(href) {
        return None;
    }
    let path = Path::new(href);
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        base?.join(path)
    };
    fs::read_to_string(path).ok()
}

fn has_url_scheme(href: &str) -> bool {
    match href.find(':') {
        Some(index) => !href[..index].contains('/'),
        None => false,
    }
}

fn load_images(document: &Document, source_path: &Path) -> HashMap<NodeId, Arc<ImageData>> {
    let base = source_path.parent();
    let mut images = HashMap::new();
    collect_images(document, document.root(), base, &mut images);
    images
}

fn collect_images(
    document: &Document,
    parent: NodeId,
    base: Option<&Path>,
    images: &mut HashMap<NodeId, Arc<ImageData>>,
) {
    for child in document.children(parent) {
        let Some(data) = document.node(child).map(|node| node.data()) else {
            continue;
        };
        if let NodeData::Element(element) = data
            && element.name().eq_ignore_ascii_case("img")
        {
            let src = element.attribute("src").unwrap_or_default();
            if let Some(image) = load_local_image(base, src) {
                images.insert(child, Arc::new(image));
            }
        }
        collect_images(document, child, base, images);
    }
}

fn load_local_image(base: Option<&Path>, src: &str) -> Option<ImageData> {
    let src = src.split(['?', '#']).next().unwrap_or_default();
    if src.is_empty() || src.starts_with("//") || has_url_scheme(src) {
        return None;
    }
    let path = Path::new(src);
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        base?.join(path)
    };
    let decoded = image::open(path).ok()?.to_rgba8();
    let (width, height) = decoded.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    Some(ImageData {
        width,
        height,
        pixels: decoded.into_raw().into(),
    })
}
