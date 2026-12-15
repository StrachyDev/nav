// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use nav_css::{
    ComputedStyle, DEFAULT_VIEWPORT_WIDTH, StyleProgram, StyleSheet, StyleSource, StyleTree,
    style_sources_from_document,
};
use nav_dom::{Document, NodeData, NodeId};
use nav_html::{ParseOptions, ParsedDocument, QuirksMode, parse_with_options};
use nav_layout::{ImageData, LayoutTree, ScrollableArea};
use nav_net::{Fetcher, Url};
use nav_paint::{
    Canvas, build_display_list_with_scroll, paint_horizontal_scrollbar, paint_vertical_scrollbar,
    render_to_canvas_scrolled,
};
use nav_text::TextEngine;

use crate::subresources::{SubresourceRequest, fetch_subresources};
use crate::{Source, SourceError};

/// A page that has been read, parsed and styled, with its compiled stylesheet
/// program and images loaded.
#[derive(Debug)]
pub struct Page {
    source: Source,
    base_url: Url,
    parsed: ParsedDocument,
    program: StyleProgram,
    styles: StyleTree,
    /// Width the stored styles were computed for, so `@media` matches the
    /// viewport used by layout and paint.
    viewport_width: f32,
    images: HashMap<NodeId, Arc<ImageData>>,
    text: Arc<TextEngine>,
}

impl Page {
    /// Loads a local UTF-8 file, parses it as HTML5 and computes styles.
    ///
    /// Stylesheets and images are read from local files only; network
    /// references are ignored, which keeps this entry point deterministic.
    /// Use [`crate::PageLoader`] to load pages and resources by URL.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, SourceError> {
        Self::load_with_viewport(path, DEFAULT_VIEWPORT_WIDTH)
    }

    /// Loads a local UTF-8 file and computes styles for `viewport_width`.
    pub fn load_with_viewport(
        path: impl AsRef<Path>,
        viewport_width: f32,
    ) -> Result<Self, SourceError> {
        let source = Source::load(path)?;
        Ok(Self::from_source_with_viewport(
            source,
            &Fetcher::offline(),
            Arc::new(TextEngine::embedded()),
            viewport_width,
        ))
    }

    /// Parses `source`, loads its stylesheets and images with `fetcher`, and
    /// computes styles.
    ///
    /// Subresources that fail to load are skipped, as browsers do: a missing
    /// stylesheet or image never fails the page.
    pub fn from_source(source: Source, fetcher: &Fetcher, text: Arc<TextEngine>) -> Self {
        Self::from_source_with_viewport(source, fetcher, text, DEFAULT_VIEWPORT_WIDTH)
    }

    /// Parses `source` and computes styles for `viewport_width`.
    pub fn from_source_with_viewport(
        source: Source,
        fetcher: &Fetcher,
        text: Arc<TextEngine>,
        viewport_width: f32,
    ) -> Self {
        Self::from_source_with_options_with_viewport(
            source,
            fetcher,
            text,
            ParseOptions::default(),
            viewport_width,
        )
    }

    /// Parses `source` with explicit HTML parser options, loads its
    /// stylesheets and images with `fetcher`, and computes styles.
    pub fn from_source_with_options(
        source: Source,
        fetcher: &Fetcher,
        text: Arc<TextEngine>,
        options: ParseOptions,
    ) -> Self {
        Self::from_source_with_options_with_viewport(
            source,
            fetcher,
            text,
            options,
            DEFAULT_VIEWPORT_WIDTH,
        )
    }

    /// Parses `source` with explicit HTML parser options and computes styles
    /// for `viewport_width`.
    pub fn from_source_with_options_with_viewport(
        source: Source,
        fetcher: &Fetcher,
        text: Arc<TextEngine>,
        options: ParseOptions,
        viewport_width: f32,
    ) -> Self {
        let parsed = parse_with_options(source.text(), options);
        Self::from_parsed_with_viewport(source, parsed, fetcher, text, viewport_width)
    }

    /// Builds a page from a document that was already parsed, and possibly
    /// changed by scripts, rather than parsing the source again.
    ///
    /// This is the entry point of a host that runs scripts before the first
    /// cascade: the document it passes may already contain the nodes the
    /// scripts added. Stylesheets and images are loaded from the document as
    /// it is now, so a `<base>` or a `<link>` added by a script counts.
    pub fn from_parsed(
        source: Source,
        parsed: ParsedDocument,
        fetcher: &Fetcher,
        text: Arc<TextEngine>,
    ) -> Self {
        Self::from_parsed_with_viewport(source, parsed, fetcher, text, DEFAULT_VIEWPORT_WIDTH)
    }

    /// Builds a page from an already parsed document, computing styles for
    /// `viewport_width`.
    pub fn from_parsed_with_viewport(
        source: Source,
        parsed: ParsedDocument,
        fetcher: &Fetcher,
        text: Arc<TextEngine>,
        viewport_width: f32,
    ) -> Self {
        let base_url = document_base_url(parsed.document(), source.url());
        let (stylesheets, images) =
            load_subresources(parsed.document(), &base_url, source.url(), fetcher);
        // Compiling moves the parsed rules into flat arenas, so the author AST
        // does not survive the initial cascade.
        let program = StyleProgram::from_stylesheets(stylesheets);
        let styles = StyleTree::compute_with_program(parsed.document(), &program, viewport_width);

        Self {
            source,
            base_url,
            parsed,
            program,
            styles,
            viewport_width,
            images,
            text,
        }
    }

    /// Returns the URL of the document, after redirects.
    pub fn url(&self) -> &Url {
        self.source.url()
    }

    /// Returns the URL relative references resolve against: the document
    /// URL, or the first `<base href>`.
    pub fn base_url(&self) -> &Url {
        &self.base_url
    }

    /// Resolves a reference found in the document, such as an `href`.
    pub fn resolve_url(&self, reference: &str) -> Option<Url> {
        // URL attributes are trimmed of ASCII whitespace before parsing.
        let reference = reference.trim_matches(|ch: char| ch.is_ascii_whitespace());
        self.base_url.join(reference).ok()
    }

    /// Returns the text of the first `<title>` element, with collapsed
    /// whitespace, if it is not empty.
    pub fn title(&self) -> Option<String> {
        let document = self.document();
        let title = find_element(document, document.root(), &|element| {
            element.name().eq_ignore_ascii_case("title")
        })?;
        let mut text = String::new();
        collect_text(document, title, &mut text);
        let title = text.split_whitespace().collect::<Vec<_>>().join(" ");
        (!title.is_empty()).then_some(title)
    }

    /// Returns the target of the link under `(x, y)`, in document
    /// coordinates, for a layout built from this page.
    ///
    /// The topmost box under the point is found with
    /// [`LayoutTree::hit_test`], then the DOM is walked up to the nearest
    /// `<a href>` or `<area href>`.
    pub fn link_at(
        &self,
        layout: &LayoutTree,
        x: f32,
        y: f32,
        scroll_x: &HashMap<NodeId, f32>,
    ) -> Option<Url> {
        let document = self.document();
        let mut current = layout.hit_test(x, y, scroll_x);
        while let Some(node_id) = current {
            let node = document.node(node_id)?;
            if let NodeData::Element(element) = node.data()
                && (element.name().eq_ignore_ascii_case("a")
                    || element.name().eq_ignore_ascii_case("area"))
                && let Some(href) = element.attribute("href")
            {
                return self.resolve_url(href);
            }
            current = node.parent();
        }
        None
    }

    /// Returns the document `y` coordinate to scroll to for a URL fragment:
    /// the top of the element whose `id` (or, for `<a>`, `name`) matches it.
    /// An empty fragment and `top` scroll to the top of the document.
    pub fn fragment_offset(&self, layout: &LayoutTree, fragment: &str) -> Option<f32> {
        let fragment = percent_decode(fragment);
        if fragment.is_empty() || fragment.eq_ignore_ascii_case("top") {
            return Some(0.0);
        }
        let document = self.document();
        let target = find_element(document, document.root(), &|element| {
            element.attribute("id") == Some(fragment.as_str())
        })
        .or_else(|| {
            find_element(document, document.root(), &|element| {
                element.name().eq_ignore_ascii_case("a")
                    && element.attribute("name") == Some(fragment.as_str())
            })
        })?;

        // The element may not generate a box itself (`display: contents`),
        // so its descendants' boxes count too. Empty boxes are only used
        // when nothing visible is found.
        let mut visible: Option<f32> = None;
        let mut any: Option<f32> = None;
        for layout_box in layout.boxes() {
            let Some(node) = layout_box.node() else {
                continue;
            };
            if !is_inclusive_descendant(document, node, target) {
                continue;
            }
            let rect = layout_box.border_box();
            any = Some(any.map_or(rect.y, |y| y.min(rect.y)));
            if rect.width > 0.0 || rect.height > 0.0 {
                visible = Some(visible.map_or(rect.y, |y| y.min(rect.y)));
            }
        }
        visible.or(any).map(|y| y.max(0.0))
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

    /// Returns the number of author stylesheets compiled into the page.
    pub fn stylesheet_count(&self) -> usize {
        self.program.source_count()
    }

    /// Computes styles for another viewport width.
    ///
    /// The initial cascade is done by [`Page::load`] or
    /// [`Page::from_source`] for the default viewport. The compiled program is
    /// reused here; only its media conditions are evaluated again, so the CSS
    /// is not parsed a second time.
    pub fn styles_for_viewport(&self, viewport_width: f32) -> StyleTree {
        StyleTree::compute_with_program(self.document(), &self.program, viewport_width)
    }

    /// Returns the CSS pixel width the stored styles were computed for.
    pub fn viewport_width(&self) -> f32 {
        self.viewport_width
    }

    /// Re-evaluates `@media` for `viewport_width` and stores the result.
    ///
    /// The compiled program is reused, so no CSS is parsed again. Returns
    /// whether the width changed; hosts should rebuild their layout when it
    /// did, since `@media` can change any declared property.
    pub fn set_viewport_width(&mut self, viewport_width: f32) -> bool {
        if self.viewport_width == viewport_width {
            return false;
        }
        // Compute into a local first: the program and document are borrowed
        // from `self` while the old styles are still in place.
        let styles =
            StyleTree::compute_with_program(self.document(), &self.program, viewport_width);
        self.styles = styles;
        self.viewport_width = viewport_width;
        true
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
    ///
    /// When the requested width differs from the stored cascade, `@media` is
    /// re-evaluated into a temporary style tree so layout and paint agree on
    /// the viewport even for callers that did not call `set_viewport_width`.
    pub fn layout_with_viewport(&self, viewport_width: f32, viewport_height: f32) -> LayoutTree {
        self.build_layout_for_viewport(viewport_width, viewport_height)
            .0
    }

    /// Builds layout and the canvas background from one cascade.
    fn build_layout_for_viewport(
        &self,
        viewport_width: f32,
        viewport_height: f32,
    ) -> (LayoutTree, nav_css::Color) {
        let viewport_styles;
        let styles = if self.viewport_width == viewport_width {
            &self.styles
        } else {
            viewport_styles = self.styles_for_viewport(viewport_width);
            &viewport_styles
        };
        let layout = LayoutTree::build_with_viewport_and_images_and_text(
            self.document(),
            styles,
            viewport_width,
            viewport_height,
            &self.images,
            Arc::clone(&self.text),
        );
        let background = canvas_background(self.document(), styles);
        (layout, background)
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
        let (layout, background) =
            self.build_layout_for_viewport(viewport_width as f32, viewport_height as f32);
        self.render_layout_with_background(
            &layout,
            viewport_width,
            viewport_height,
            scroll_y,
            scroll_x,
            background,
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
        render_layout(
            layout,
            (viewport_width, viewport_height),
            scroll_y,
            scroll_x,
            background,
            1.0,
        )
    }

    /// Renders a previously built layout magnified by `zoom`.
    ///
    /// `layout` must have been built for a viewport of `viewport_width /
    /// zoom` by `viewport_height / zoom` CSS pixels. Scroll offsets are in
    /// CSS pixels; the canvas is `viewport_width` by `viewport_height` device
    /// pixels. With a zoom of 1 the result equals
    /// [`Page::render_layout_with_scroll_offsets`].
    pub fn render_layout_zoomed(
        &self,
        layout: &LayoutTree,
        viewport_width: u32,
        viewport_height: u32,
        scroll_y: f32,
        scroll_x: &HashMap<NodeId, f32>,
        zoom: f32,
    ) -> Canvas {
        render_layout(
            layout,
            (viewport_width, viewport_height),
            scroll_y,
            scroll_x,
            canvas_background(self.document(), &self.styles),
            zoom,
        )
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

/// Paints `layout` and the overlay scrollbars into a device-pixel canvas.
fn render_layout(
    layout: &LayoutTree,
    (width, height): (u32, u32),
    scroll_y: f32,
    scroll_x: &HashMap<NodeId, f32>,
    background: nav_css::Color,
    zoom: f32,
) -> Canvas {
    let mut list = build_display_list_with_scroll(layout, scroll_x);
    if zoom != 1.0 {
        list = list.scaled(zoom);
    }
    let mut canvas = render_to_canvas_scrolled(&list, width, height, background, scroll_y * zoom);
    // Scrollbars are an overlay so they never change the laid-out content
    // width, matching the overlay scrollbars Firefox uses.
    paint_vertical_scrollbar(
        &mut canvas,
        height as f32,
        layout.content_height() * zoom,
        scroll_y * zoom,
    );
    for area in layout.scrollable_areas() {
        let offset = scroll_x.get(&area.node).copied().unwrap_or(0.0);
        let rect = nav_layout::Rect {
            x: area.rect.x * zoom,
            y: (area.rect.y - scroll_y) * zoom,
            width: area.rect.width * zoom,
            height: area.rect.height * zoom,
        };
        paint_horizontal_scrollbar(&mut canvas, rect, area.max_scroll_x * zoom, offset * zoom);
    }
    canvas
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

/// Returns the document base URL: the first `<base href>` resolved against
/// the document URL, or the document URL itself.
fn document_base_url(document: &Document, document_url: &Url) -> Url {
    find_element(document, document.root(), &|element| {
        element.name().eq_ignore_ascii_case("base") && element.attribute("href").is_some()
    })
    .and_then(|base| match document.node(base).map(|node| node.data()) {
        Some(NodeData::Element(element)) => element.attribute("href"),
        _ => None,
    })
    .and_then(|href| document_url.join(href.trim()).ok())
    .unwrap_or_else(|| document_url.clone())
}

/// Where a stylesheet comes from, in document order.
enum SheetSlot {
    Inline(String),
    External(usize),
}

/// Most images fetched for one page, to bound the work done for huge pages.
const MAX_IMAGES: usize = 300;

/// Loads the author stylesheets, in document order, and the `<img>` images.
///
/// Only `file:` documents may load `file:` resources: a web page must not
/// read the disk, as in other browsers.
fn load_subresources(
    document: &Document,
    base_url: &Url,
    document_url: &Url,
    fetcher: &Fetcher,
) -> (Vec<StyleSheet>, HashMap<NodeId, Arc<ImageData>>) {
    let local_allowed = document_url.scheme() == "file";
    let allowed = |url: &Url| local_allowed || url.scheme() != "file";
    let mut requests: Vec<SubresourceRequest> = Vec::new();
    let mut known: HashMap<(Url, bool), usize> = HashMap::new();
    let mut request = |url: Url, stylesheet: bool| -> usize {
        *known.entry((url.clone(), stylesheet)).or_insert_with(|| {
            requests.push(if stylesheet {
                SubresourceRequest::stylesheet(url)
            } else {
                SubresourceRequest::image(url)
            });
            requests.len() - 1
        })
    };

    let mut slots = Vec::new();
    for source in style_sources_from_document(document) {
        match source {
            StyleSource::Inline { css } => slots.push(SheetSlot::Inline(css)),
            StyleSource::External { href } => {
                if let Ok(url) = base_url.join(href.trim())
                    && allowed(&url)
                {
                    slots.push(SheetSlot::External(request(url, true)));
                }
            }
        }
    }

    let mut image_nodes = Vec::new();
    collect_image_sources(document, document.root(), &mut |node, src| {
        if image_nodes.len() >= MAX_IMAGES {
            return;
        }
        if let Ok(url) = base_url.join(src)
            && allowed(&url)
        {
            image_nodes.push((node, request(url, false)));
        }
    });

    let mut loaded = fetch_subresources(fetcher, &requests);

    let mut stylesheets = Vec::new();
    for slot in slots {
        match slot {
            SheetSlot::Inline(css) => stylesheets.push(StyleSheet::parse_owned(css)),
            SheetSlot::External(index) => {
                if let Some(sheet) = loaded[index].take_stylesheet() {
                    stylesheets.push(sheet);
                }
            }
        }
    }
    let images = image_nodes
        .into_iter()
        .filter_map(|(node, index)| loaded[index].image().map(|image| (node, image)))
        .collect();
    (stylesheets, images)
}

/// Calls `found` with every `<img>` and the URL it displays: `src`, or the
/// first `srcset` candidate when `src` is missing.
fn collect_image_sources(
    document: &Document,
    parent: NodeId,
    found: &mut impl FnMut(NodeId, &str),
) {
    for child in document.children(parent) {
        let Some(data) = document.node(child).map(|node| node.data()) else {
            continue;
        };
        if let NodeData::Element(element) = data
            && element.name().eq_ignore_ascii_case("img")
        {
            let src = element
                .attribute("src")
                .map(str::trim)
                .filter(|src| !src.is_empty())
                .or_else(|| {
                    element
                        .attribute("srcset")
                        .and_then(|srcset| srcset.split(',').next())
                        .and_then(|candidate| candidate.split_whitespace().next())
                });
            if let Some(src) = src {
                found(child, src);
            }
        }
        collect_image_sources(document, child, found);
    }
}

/// Returns the first element, in tree order, for which `predicate` holds.
fn find_element(
    document: &Document,
    parent: NodeId,
    predicate: &dyn Fn(&nav_dom::Element) -> bool,
) -> Option<NodeId> {
    for child in document.children(parent) {
        if let Some(NodeData::Element(element)) = document.node(child).map(|node| node.data())
            && predicate(element)
        {
            return Some(child);
        }
        if let Some(found) = find_element(document, child, predicate) {
            return Some(found);
        }
    }
    None
}

fn collect_text(document: &Document, node: NodeId, text: &mut String) {
    for child in document.children(node) {
        match document.node(child).map(|node| node.data()) {
            Some(NodeData::Text(value)) => text.push_str(value),
            Some(NodeData::Element(_)) => collect_text(document, child, text),
            _ => {}
        }
    }
}

fn is_inclusive_descendant(document: &Document, node: NodeId, ancestor: NodeId) -> bool {
    let mut current = Some(node);
    while let Some(id) = current {
        if id == ancestor {
            return true;
        }
        current = document.node(id).and_then(|node| node.parent());
    }
    false
}

/// Decodes `%XX` escapes in a URL fragment.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let Some(hex) = text.get(index + 1..index + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            decoded.push(byte);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}
