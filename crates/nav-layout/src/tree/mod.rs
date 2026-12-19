// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use nav_css::{
    AlignItems, AlignSelf, BackgroundImage, BoxSizing, Clear, ComputedStyle, Dimension, Display,
    FlexDirection, FlexWrap, FloatSide, FontStyle, FontWeight, GridAutoFlow, GridPlacement,
    JustifyContent, LineHeight, MaxHeight, MinHeight, Overflow, Position, PseudoElement,
    ScrollSnapAlign, ScrollSnapType, StyleTree, TextAlign, TextTransform, TrackBreadth, TrackSize,
    VerticalAlign, WhiteSpace,
};
use nav_dom::{Document, HTML_NAMESPACE, NodeData, NodeId};
use nav_text::{FontFace, TextEngine, TextStyle};

use crate::geometry::{Edges, Rect};

/// Identifies a layout box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BoxId(u32);

impl BoxId {
    fn index(self) -> usize {
        self.0 as usize
    }
}

/// Visual form-control state needed at paint time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormControl {
    Checkbox { checked: bool },
    Radio { checked: bool },
}

/// A laid-out box.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutBox {
    node: Option<NodeId>,
    kind: BoxKind,
    /// Shared with every box that uses the same computed style.
    style: Arc<ComputedStyle>,
    content: Rect,
    padding: Edges,
    border: Edges,
    margin: Edges,
    children: Vec<BoxId>,
    /// The used line height, resolved once so layout and paint agree.
    line_height: f32,
    /// Decoded `background-image: url(...)`, resolved at build time from the
    /// CSS image map; `None` for gradients, text boxes and missing images.
    background_image_data: Option<Arc<ImageData>>,
    /// Decoded `mask-image: url(...)`, resolved at build time from the CSS
    /// image map.
    mask_image_data: Option<Arc<ImageData>>,
    /// Table placement spans from `colspan`/`rowspan` (1 outside tables).
    col_span: u16,
    row_span: u16,
    /// Native control kind, when this box represents a form control.
    form_control: Option<FormControl>,
}

#[derive(Clone, Debug, PartialEq)]
enum BoxKind {
    Block,
    AnonymousBlock,
    Inline,
    /// An inline-level block container (`display: inline-block`).
    InlineBlock,
    /// A block-level flex container.
    Flex,
    /// A block-level grid container.
    Grid,
    /// A table container (`display: table`/`inline-table`).
    Table,
    /// A table row.
    TableRow,
    /// A row group (`tbody`/`thead`/`tfoot`).
    TableRowGroup,
    /// A table cell.
    TableCell,
    Text(String),
    /// An explicit line break, from `<br>`.
    LineBreak,
    /// A replaced image element.
    Image(std::sync::Arc<ImageData>),
}

/// Decoded RGBA image data used by replaced image boxes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageData {
    pub width: u32,
    pub height: u32,
    pub pixels: std::sync::Arc<[u8]>,
}

impl LayoutBox {
    pub fn node(&self) -> Option<NodeId> {
        self.node
    }

    pub fn content(&self) -> Rect {
        self.content
    }

    /// Returns a copy whose boxes are shifted vertically by `dy`.
    ///
    /// Used to apply `position: sticky` at paint/hit-test time: the cached
    /// layout keeps the normal-flow position, and only the painted and
    /// hit-tested rectangles move. Edges are derived from `content`, so
    /// shifting it moves the padding, border and margin boxes too.
    pub fn translated_by(&self, dy: f32) -> Self {
        if dy == 0.0 {
            return self.clone();
        }
        let mut translated = self.clone();
        translated.content.y += dy;
        translated
    }

    pub fn padding(&self) -> Edges {
        self.padding
    }

    pub fn border(&self) -> Edges {
        self.border
    }

    pub fn border_colors(&self) -> nav_css::BorderColors {
        self.style.border_color
    }

    pub fn overflow(&self) -> nav_css::Overflow {
        self.style.overflow
    }

    pub fn overflow_x(&self) -> nav_css::Overflow {
        self.style.overflow_x
    }

    pub fn overflow_y(&self) -> nav_css::Overflow {
        self.style.overflow_y
    }

    pub fn margin(&self) -> Edges {
        self.margin
    }

    pub fn children(&self) -> &[BoxId] {
        &self.children
    }

    pub fn is_block(&self) -> bool {
        matches!(
            self.kind,
            BoxKind::Block
                | BoxKind::AnonymousBlock
                | BoxKind::Flex
                | BoxKind::Grid
                | BoxKind::Table
                | BoxKind::TableRowGroup
                | BoxKind::TableRow
                | BoxKind::TableCell
        )
    }

    /// Returns whether the box is a table container.
    pub fn is_table(&self) -> bool {
        matches!(self.kind, BoxKind::Table)
    }

    /// Returns whether the box is a table row group.
    pub fn is_table_row_group(&self) -> bool {
        matches!(self.kind, BoxKind::TableRowGroup)
    }

    /// Returns whether the box is a table cell.
    pub fn is_table_cell(&self) -> bool {
        matches!(self.kind, BoxKind::TableCell)
    }

    /// Returns whether the box is a block-level flex container.
    pub fn is_flex(&self) -> bool {
        matches!(self.kind, BoxKind::Flex)
    }

    /// Returns whether the box is a block-level grid container.
    pub fn is_grid(&self) -> bool {
        matches!(self.kind, BoxKind::Grid)
    }

    /// Returns whether the box is an atomic inline-level block container.
    pub fn is_inline_block(&self) -> bool {
        matches!(self.kind, BoxKind::InlineBlock)
    }

    /// Returns whether this box is an inline-level container laid out atomically.
    pub fn is_inline_level_container(&self) -> bool {
        matches!(
            self.style.display,
            nav_css::Display::InlineBlock
                | nav_css::Display::InlineFlex
                | nav_css::Display::InlineGrid
        )
    }

    pub fn is_text(&self) -> bool {
        matches!(self.kind, BoxKind::Text(_))
    }

    pub fn text(&self) -> Option<&str> {
        match &self.kind {
            BoxKind::Text(text) => Some(text),
            _ => None,
        }
    }

    /// Returns decoded image data for replaced image boxes.
    pub fn image(&self) -> Option<&ImageData> {
        match &self.kind {
            BoxKind::Image(image) => Some(image),
            _ => None,
        }
    }

    pub fn background_color(&self) -> nav_css::Color {
        self.style.background_color
    }

    /// Returns the linear-gradient background layer, if any.
    pub fn background_gradient(&self) -> Option<&nav_css::LinearGradient> {
        match &self.style.background_image {
            Some(nav_css::BackgroundImage::Gradient(gradient)) => Some(gradient),
            _ => None,
        }
    }

    /// Returns the decoded `background-image: url(...)`, if it was loaded.
    pub fn background_image_data(&self) -> Option<&ImageData> {
        self.background_image_data.as_deref()
    }

    /// Returns the decoded `mask-image: url(...)`, if it was loaded.
    pub fn mask_image_data(&self) -> Option<&ImageData> {
        self.mask_image_data.as_deref()
    }

    pub fn border_radius(&self) -> nav_css::BorderRadius {
        self.style.border_radius
    }

    pub fn color(&self) -> nav_css::Color {
        self.style.color
    }

    pub fn style(&self) -> &ComputedStyle {
        &self.style
    }

    /// Returns the shared computed style handle.
    pub fn style_arc(&self) -> Arc<ComputedStyle> {
        Arc::clone(&self.style)
    }

    /// The `z-index` value; `None` is `auto`.
    pub fn z_index(&self) -> Option<i32> {
        self.style.z_index
    }

    /// Returns the form-control kind, if this box is a painted control.
    pub fn form_control(&self) -> Option<FormControl> {
        self.form_control
    }

    pub fn font_size(&self) -> f32 {
        self.style.font_size
    }

    /// The used line height for this box.
    pub fn line_height(&self) -> f32 {
        self.line_height
    }

    /// Extra spacing after each character, in pixels.
    pub fn letter_spacing(&self) -> f32 {
        self.style.letter_spacing
    }

    /// The bundled face used to measure and paint this box's text.
    pub fn text_face(&self) -> FontFace {
        font_face(&self.style)
    }

    /// The generic family used to measure and paint this box's text.
    pub fn text_family(&self) -> nav_text::FontFamily {
        font_family(&self.style)
    }

    /// The named CSS families to try when measuring and painting this box's
    /// text, in source order.
    pub fn text_family_names(&self) -> &[Box<str>] {
        self.style.font_family.named_families()
    }

    /// Decoration lines declared on this box.
    pub fn text_decoration(&self) -> nav_css::TextDecoration {
        self.style.text_decoration
    }

    /// Returns the painted outline width, or zero when no outline is drawn.
    pub fn outline_width(&self) -> f32 {
        if self.style.outline_style == nav_css::BorderStyle::Solid {
            self.style.outline_width
        } else {
            0.0
        }
    }

    pub fn outline_color(&self) -> nav_css::Color {
        self.style.outline_color
    }

    pub fn outline_offset(&self) -> f32 {
        self.style.outline_offset
    }

    /// The border box rectangle (content + padding + borders).
    pub fn border_box(&self) -> Rect {
        Rect {
            x: self.content.x - self.padding.left - self.border.left,
            y: self.content.y - self.padding.top - self.border.top,
            width: self.content.width + self.padding.horizontal() + self.border.horizontal(),
            height: self.content.height + self.padding.vertical() + self.border.vertical(),
        }
    }

    /// The padding box rectangle (content + padding), used as the overflow clip.
    pub fn padding_box(&self) -> Rect {
        let border = self.border_box();
        Rect {
            x: border.x + self.border.left,
            y: border.y + self.border.top,
            width: (border.width - self.border.horizontal()).max(0.0),
            height: (border.height - self.border.vertical()).max(0.0),
        }
    }

    /// The margin box rectangle.
    pub fn margin_box(&self) -> Rect {
        let border = self.border_box();
        Rect {
            x: border.x - self.margin.left,
            y: border.y - self.margin.top,
            width: border.width + self.margin.horizontal(),
            height: border.height + self.margin.vertical(),
        }
    }
}

/// Applies `min-width` and `max-width` to a content-box width.
///
/// Percentages resolve against the containing block width and the result is
/// clamped after `box-sizing` has converted the specified length to content
/// terms. As in CSS, `min-width` wins when both constraints conflict.
fn clamp_width(style: &ComputedStyle, width: f32, containing_width: f32, extra: f32) -> f32 {
    let to_content = |dimension: Dimension| {
        dimension.resolve(containing_width).map(|value| {
            let value = value.max(0.0);
            if style.box_sizing == BoxSizing::BorderBox {
                (value - extra).max(0.0)
            } else {
                value
            }
        })
    };

    let mut width = width;
    if let Some(max) = to_content(style.max_width) {
        width = width.min(max);
    }
    if let Some(min) = to_content(style.min_width) {
        width = width.max(min);
    }
    width
}

/// The text measurement style derived from a computed style.
fn text_style(style: &ComputedStyle) -> TextStyle {
    TextStyle::new(style.font_size)
        .with_letter_spacing(style.letter_spacing)
        .with_face(font_face(style))
        .with_family(font_family(style))
        .with_family_names(style.font_family.named_families())
}

fn font_family(style: &ComputedStyle) -> nav_text::FontFamily {
    match style.font_family.generic() {
        nav_css::GenericFontFamily::SansSerif => nav_text::FontFamily::SansSerif,
        nav_css::GenericFontFamily::Serif => nav_text::FontFamily::Serif,
        nav_css::GenericFontFamily::Monospace => nav_text::FontFamily::Monospace,
    }
}

/// Resolves a `background-image: url(...)` against the CSS image map, keyed
/// by the URL as written in the stylesheet (like `content: url()`).
fn resolve_background_image(
    style: &ComputedStyle,
    generated_images: &HashMap<String, Arc<ImageData>>,
) -> Option<Arc<ImageData>> {
    match &style.background_image {
        Some(BackgroundImage::Url(url)) => generated_images.get(url).cloned(),
        _ => None,
    }
}

/// Resolves a `mask-image: url(...)` against the CSS image map.
fn resolve_mask_image(
    style: &ComputedStyle,
    generated_images: &HashMap<String, Arc<ImageData>>,
) -> Option<Arc<ImageData>> {
    match &style.mask_image {
        Some(BackgroundImage::Url(url)) => generated_images.get(url).cloned(),
        _ => None,
    }
}

/// The used line height, with `normal` resolved from the font's own metrics.
///
/// CSS leaves `normal` to the user agent. Using the font's ascent, descent and
/// line gap (instead of a fixed `1.2em`) makes the line box match the family
/// that is actually measured and painted.
fn used_line_height(engine: &TextEngine, style: &ComputedStyle) -> f32 {
    if engine.is_bitmap() {
        // The deterministic bitmap backend has no real vertical metrics and
        // historically used `1.2em`; keep its snapshots stable.
        return style.line_height.used(style.font_size);
    }
    match style.line_height {
        LineHeight::Normal => {
            let metrics = engine.line_metrics(text_style(style));
            // Match the integer font metrics browsers derive from FreeType:
            // ascent and descent are rounded up independently, so their sum
            // can be up to one pixel larger than the unrounded total.
            metrics.ascent.ceil() + metrics.descent.ceil() + metrics.line_gap
        }
        line_height => line_height.used(style.font_size),
    }
}

/// Maps CSS weight and style onto one of the bundled faces.
fn font_face(style: &ComputedStyle) -> FontFace {
    match (style.font_weight, style.font_style) {
        (FontWeight::Bold, FontStyle::Italic) => FontFace::BoldItalic,
        (FontWeight::Bold, FontStyle::Normal) => FontFace::Bold,
        (FontWeight::Normal, FontStyle::Italic) => FontFace::Italic,
        (FontWeight::Normal, FontStyle::Normal) => FontFace::Regular,
    }
}

/// The used padding, border and margin of a box.
#[derive(Clone, Copy, Debug, Default)]
struct UsedEdges {
    padding: Edges,
    border: Edges,
    margin: Edges,
}

impl UsedEdges {
    /// Resolves the used padding, border and margin of a box.
    ///
    /// `containing_width` is the reference used by percentage padding, which
    /// resolves against the containing block width on every axis.
    fn from_style(style: &ComputedStyle, containing_width: f32) -> Self {
        Self {
            padding: style.padding.resolve(containing_width).into(),
            border: style.border_edges().into(),
            margin: style.margin.px().into(),
        }
    }

    /// Border and padding, excluding margins.
    fn horizontal_extra(self) -> f32 {
        self.padding.horizontal() + self.border.horizontal()
    }

    fn vertical_extra(self) -> f32 {
        self.padding.vertical() + self.border.vertical()
    }

    fn horizontal(self) -> f32 {
        self.horizontal_extra() + self.margin.horizontal()
    }

    fn vertical(self) -> f32 {
        self.vertical_extra() + self.margin.vertical()
    }
}

/// A tree of laid-out boxes.
#[derive(Debug)]
pub struct LayoutTree {
    boxes: Vec<LayoutBox>,
    root: Option<BoxId>,
    body_node: Option<NodeId>,
    viewport_width: f32,
    viewport_height: f32,
    text: Arc<TextEngine>,
    /// Parent of each box, used to find the containing block of positioned
    /// boxes.
    parents: Vec<Option<BoxId>>,
    /// Positioned boxes waiting to be laid out once the normal flow is known.
    pending: Vec<PendingPositioned>,
    float_exclusions: Vec<FloatExclusion>,
}

/// A horizontally scrollable box and its current scroll range.
#[derive(Clone, Debug, PartialEq)]
pub struct ScrollableArea {
    pub node: NodeId,
    pub rect: Rect,
    pub max_scroll_x: f32,
    pub snap_type: ScrollSnapType,
    pub snap_points: Vec<f32>,
}

/// A positioned box collected during normal flow.
#[derive(Clone, Copy, Debug)]
pub(super) struct PendingPositioned {
    pub(super) id: BoxId,
    /// Static position where the outline would have been in flow.
    pub(super) static_x: f32,
    pub(super) static_y: f32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct FloatExclusion {
    pub(super) rect: Rect,
    pub(super) side: FloatSide,
}

impl LayoutTree {
    /// Builds and lays out a tree for `document`.
    pub fn build(document: &Document, styles: &StyleTree, viewport_width: f32) -> Self {
        Self::build_with_images(document, styles, viewport_width, &HashMap::new())
    }

    /// Builds and lays out a tree, using `images` for replaced `<img>` elements.
    ///
    /// This convenience constructor uses the deterministic bitmap text
    /// backend. Callers that want a real font should use
    /// [`LayoutTree::build_with_images_and_text`].
    pub fn build_with_images(
        document: &Document,
        styles: &StyleTree,
        viewport_width: f32,
        images: &HashMap<NodeId, std::sync::Arc<ImageData>>,
    ) -> Self {
        Self::build_with_images_and_text(
            document,
            styles,
            viewport_width,
            images,
            Arc::new(TextEngine::bitmap()),
        )
    }

    /// Builds and lays out a tree with an explicit text engine.
    ///
    /// The same engine is exposed by [`LayoutTree::text_engine`] so paint can
    /// use the exact metrics and glyphs that layout measured.
    pub fn build_with_images_and_text(
        document: &Document,
        styles: &StyleTree,
        viewport_width: f32,
        images: &HashMap<NodeId, std::sync::Arc<ImageData>>,
        text: Arc<TextEngine>,
    ) -> Self {
        Self::build_with_viewport_and_images_and_text(
            document,
            styles,
            viewport_width,
            600.0,
            images,
            text,
        )
    }

    /// Builds and lays out a tree with explicit viewport dimensions.
    pub fn build_with_viewport_and_images_and_text(
        document: &Document,
        styles: &StyleTree,
        viewport_width: f32,
        viewport_height: f32,
        images: &HashMap<NodeId, std::sync::Arc<ImageData>>,
        text: Arc<TextEngine>,
    ) -> Self {
        Self::build_with_viewport_and_generated_images(
            document,
            styles,
            viewport_width,
            viewport_height,
            images,
            &HashMap::new(),
            text,
        )
    }

    /// Builds and lays out a tree, adding images generated by CSS `url(...)`
    /// (`content: url()` and `background-image: url()`).
    ///
    /// `generated_images` is keyed by the URL as written in the stylesheet;
    /// callers that resolve stylesheet URLs should pass those decoded images.
    pub fn build_with_viewport_and_generated_images(
        document: &Document,
        styles: &StyleTree,
        viewport_width: f32,
        viewport_height: f32,
        images: &HashMap<NodeId, std::sync::Arc<ImageData>>,
        generated_images: &HashMap<String, std::sync::Arc<ImageData>>,
        text: Arc<TextEngine>,
    ) -> Self {
        let mut tree = Self {
            boxes: Vec::new(),
            root: None,
            body_node: find_body_element(document, document.root()),
            viewport_width,
            viewport_height,
            text,
            parents: Vec::new(),
            pending: Vec::new(),
            float_exclusions: Vec::new(),
        };

        let Some(root_node) = document_root_element(document) else {
            return tree;
        };
        let Some(root_style) = styles.shared(root_node) else {
            return tree;
        };
        if root_style.display == Display::None {
            return tree;
        }

        let root_id = tree.build_box(
            document,
            styles,
            root_node,
            root_style,
            images,
            generated_images,
        );
        tree.root = Some(root_id);
        tree.build_parent_map();
        tree.layout_root(viewport_width);
        tree.flush_positioned();
        tree.apply_relative_offsets();
        tree
    }

    pub fn root(&self) -> Option<BoxId> {
        self.root
    }

    /// Returns whether `node` is the HTML body whose overflow propagates to
    /// the viewport instead of clipping its descendants as an ordinary box.
    pub fn is_body_node(&self, node: Option<NodeId>) -> bool {
        node.is_some() && node == self.body_node
    }

    /// Returns the text engine used for measurement.
    pub fn text_engine(&self) -> &Arc<TextEngine> {
        &self.text
    }

    pub fn get(&self, id: BoxId) -> Option<&LayoutBox> {
        self.boxes.get(id.index())
    }

    /// Returns the box id for a DOM node, if it was laid out.
    pub fn box_id_for_node(&self, node: NodeId) -> Option<BoxId> {
        self.boxes
            .iter()
            .position(|b| b.node == Some(node))
            .map(|index| BoxId(index as u32))
    }

    pub fn boxes(&self) -> &[LayoutBox] {
        &self.boxes
    }

    /// Returns the root margin-box height, if any.
    pub fn content_height(&self) -> f32 {
        self.root
            .and_then(|root| self.boxes.get(root.index()))
            .map(|root| {
                let rect = root.margin_box();
                (rect.y + rect.height).max(0.0)
            })
            .unwrap_or(0.0)
    }

    /// Returns boxes whose horizontal overflow can be scrolled, with their
    /// viewport rectangles and maximum horizontal offsets.
    pub fn scrollable_areas(&self) -> Vec<ScrollableArea> {
        fn subtree_right(tree: &LayoutTree, id: BoxId) -> f32 {
            let Some(box_) = tree.get(id) else {
                return 0.0;
            };
            box_.children().iter().fold(
                box_.border_box().x + box_.border_box().width,
                |right, child| right.max(subtree_right(tree, *child)),
            )
        }

        fn snap_points(tree: &LayoutTree, container: &LayoutBox, rect: Rect) -> Vec<f32> {
            let mut points = Vec::new();
            let snap_type = container.style.scroll_snap_type;
            if !matches!(
                snap_type,
                ScrollSnapType::XMandatory | ScrollSnapType::XProximity
            ) {
                return points;
            }
            for &child in container.children() {
                let Some(child_box) = tree.get(child) else {
                    continue;
                };
                let align = child_box.style.scroll_snap_align;
                if align == ScrollSnapAlign::None {
                    continue;
                }
                let snapport_x = rect.x;
                let child_rect = child_box.border_box();
                let target = match align {
                    ScrollSnapAlign::None => continue,
                    ScrollSnapAlign::Start => child_rect.x - snapport_x,
                    ScrollSnapAlign::Center => {
                        child_rect.x + child_rect.width / 2.0 - (snapport_x + rect.width / 2.0)
                    }
                    ScrollSnapAlign::End => {
                        child_rect.x + child_rect.width - (snapport_x + rect.width)
                    }
                };
                points.push(target.max(0.0));
            }
            points
        }

        self.boxes
            .iter()
            .filter_map(|box_| {
                let scrollable = match box_.overflow_x() {
                    nav_css::Overflow::Auto | nav_css::Overflow::Scroll => true,
                    // Hidden clips overflow but is not exposed to wheel input.
                    // It still carries snap points when explicitly configured.
                    nav_css::Overflow::Hidden => {
                        box_.style.scroll_snap_type != ScrollSnapType::None
                    }
                    nav_css::Overflow::Visible => false,
                };
                if !scrollable {
                    return None;
                }
                let node = box_.node()?;
                let rect = box_.padding_box();
                let right = box_
                    .children()
                    .iter()
                    .fold(rect.x + rect.width, |r, child| {
                        r.max(subtree_right(self, *child))
                    });
                Some(ScrollableArea {
                    node,
                    rect,
                    max_scroll_x: (right - rect.x - rect.width).max(0.0),
                    snap_type: box_.style.scroll_snap_type,
                    snap_points: snap_points(self, box_, rect),
                })
            })
            .collect()
    }

    /// Returns the vertical shift of a `position: sticky` box at scroll
    /// offset `scroll_y` inside a scrollport `viewport_height` tall.
    ///
    /// The box stays at its normal-flow position until scrolling would carry
    /// it past its `top`/`bottom` inset, then it is held there, but never
    /// beyond the end of its containing block. Returns zero for every other
    /// box. The layout tree keeps the unshifted position; paint and
    /// hit-testing add this offset for the current scroll position.
    pub fn sticky_dy(&self, id: BoxId, scroll_y: f32, viewport_height: f32) -> f32 {
        let Some(b) = self.boxes.get(id.index()) else {
            return 0.0;
        };
        if b.style.position != Position::Sticky {
            return 0.0;
        }
        let margin = b.margin_box();
        let natural_y = margin.y;
        let mut y = natural_y;
        if let Some(top) = b.style.top.resolve(viewport_height) {
            y = y.max(scroll_y + top);
        }
        if let Some(bottom) = b.style.bottom.resolve(viewport_height) {
            y = y.min(scroll_y + viewport_height - bottom - margin.height);
        }
        // The shift is confined to the containing block: the nearest block
        // ancestor's content box, falling back to the initial block.
        let mut ancestor = self.parents[id.index()];
        let containing = loop {
            match ancestor {
                Some(parent) if self.boxes[parent.index()].is_block() => {
                    break self.boxes[parent.index()].content;
                }
                Some(parent) => ancestor = self.parents[parent.index()],
                None => {
                    break Rect {
                        x: 0.0,
                        y: 0.0,
                        width: self.viewport_width,
                        height: 1.0e9,
                    };
                }
            }
        };
        y = y.max(containing.y);
        y = y.min(containing.y + containing.height - margin.height);
        y - natural_y
    }

    /// Returns the DOM node of the box painted topmost at `(x, y)`.
    ///
    /// The point is in document coordinates (add the page scroll offset to a
    /// viewport point). Horizontal offsets of scroll containers, keyed by
    /// their element node, and overflow clipping are applied exactly as the
    /// display list applies them, so the hit matches what is on screen. Text
    /// fragments report their text node; callers walk up the DOM to find the
    /// element they are interested in, such as a link.
    pub fn hit_test(&self, x: f32, y: f32, scroll_x: &HashMap<NodeId, f32>) -> Option<NodeId> {
        self.hit_test_at_scroll(x, y, scroll_x, None)
    }

    /// Like [`Self::hit_test`], but also applies `position: sticky` offsets
    /// for the current document scroll and scrollport height (both in CSS
    /// pixels). Use this when the caller knows the scroll position.
    pub fn hit_test_at_scroll(
        &self,
        x: f32,
        y: f32,
        scroll_x: &HashMap<NodeId, f32>,
        scroll: Option<(f32, f32)>,
    ) -> Option<NodeId> {
        let mut hit = None;
        if let Some(root) = self.root {
            self.hit_test_box(root, (x, y), None, 0.0, 0.0, scroll_x, scroll, &mut hit);
        }
        hit
    }

    #[allow(clippy::too_many_arguments)]
    fn hit_test_box(
        &self,
        id: BoxId,
        point: (f32, f32),
        clip: Option<Rect>,
        x_offset: f32,
        y_offset: f32,
        scroll_x: &HashMap<NodeId, f32>,
        scroll: Option<(f32, f32)>,
        hit: &mut Option<NodeId>,
    ) {
        let Some(layout_box) = self.boxes.get(id.index()) else {
            return;
        };
        let (scroll_dy, fixed) = scroll.map_or((0.0, false), |(scroll_y, height)| {
            if layout_box.style().position == nav_css::Position::Fixed {
                (scroll_y, true)
            } else {
                (self.sticky_dy(id, scroll_y, height), false)
            }
        });
        let total_dy = if fixed {
            scroll_dy
        } else {
            y_offset + scroll_dy
        };
        let border = layout_box.border_box();
        let shifted = Rect {
            x: border.x + x_offset,
            y: border.y + total_dy,
            ..border
        };
        let visible = clip.is_none_or(|clip| clip.contains(point.0, point.1));
        let pointer_target = !matches!(
            layout_box.style.pointer_events,
            nav_css::PointerEvents::None
        );
        if visible
            && pointer_target
            && shifted.contains(point.0, point.1)
            && let Some(node) = layout_box.node
        {
            *hit = Some(node);
        }

        // Same clipping rules as painting: text never clips, and the body
        // propagates its overflow to the viewport.
        let clips = !layout_box.is_text() && !self.is_body_node(layout_box.node);
        let clip_x = clips && layout_box.overflow_x() != Overflow::Visible;
        let clip_y = clips && layout_box.overflow_y() != Overflow::Visible;
        let child_clip = if clip_x || clip_y {
            let padding = layout_box.padding_box();
            let mut rect = Rect {
                x: padding.x + x_offset,
                y: padding.y + total_dy,
                ..padding
            };
            if !clip_x {
                rect.x = f32::MIN / 4.0;
                rect.width = f32::MAX / 2.0;
            }
            if !clip_y {
                rect.y = f32::MIN / 4.0;
                rect.height = f32::MAX / 2.0;
            }
            Some(clip.map_or(rect, |clip| clip.intersect(rect)))
        } else {
            clip
        };
        if child_clip.is_some_and(|clip| !clip.contains(point.0, point.1)) {
            return;
        }

        let child_offset = x_offset
            - layout_box
                .node
                .and_then(|node| scroll_x.get(&node))
                .copied()
                .unwrap_or(0.0);
        for &child in &layout_box.children {
            self.hit_test_box(
                child,
                point,
                child_clip,
                child_offset,
                total_dy,
                scroll_x,
                scroll,
                hit,
            );
        }
    }

    fn push(&mut self, layout_box: LayoutBox) -> BoxId {
        let id = BoxId(self.boxes.len() as u32);
        self.boxes.push(layout_box);
        id
    }

    fn build_box(
        &mut self,
        document: &Document,
        styles: &StyleTree,
        node: NodeId,
        style: Arc<ComputedStyle>,
        images: &HashMap<NodeId, std::sync::Arc<ImageData>>,
        generated_images: &HashMap<String, std::sync::Arc<ImageData>>,
    ) -> BoxId {
        if let Some(image) = images.get(&node) {
            let line_height = used_line_height(&self.text, &style);
            let background_image_data = resolve_background_image(&style, generated_images);
            let mask_image_data = resolve_mask_image(&style, generated_images);
            return self.push(LayoutBox {
                node: Some(node),
                kind: BoxKind::Image(image.clone()),
                style,
                content: Rect::ZERO,
                padding: Edges::ZERO,
                margin: Edges::ZERO,
                border: Edges::ZERO,
                children: Vec::new(),
                line_height,
                background_image_data,
                mask_image_data,
                col_span: 1,
                row_span: 1,
                form_control: None,
            });
        }

        let mut kind = match style.display {
            Display::Block | Display::ListItem => BoxKind::Block,
            Display::InlineBlock => BoxKind::InlineBlock,
            Display::Flex => BoxKind::Flex,
            Display::Grid => BoxKind::Grid,
            Display::InlineFlex => BoxKind::Flex,
            Display::InlineGrid => BoxKind::Grid,
            Display::Table | Display::InlineTable => BoxKind::Table,
            Display::TableRow => BoxKind::TableRow,
            Display::TableRowGroup | Display::TableHeaderGroup | Display::TableFooterGroup => {
                BoxKind::TableRowGroup
            }
            Display::TableCell => BoxKind::TableCell,
            // Column boxes carry no content in this layout; an empty block
            // is harmless and keeps any specified width out of the way.
            Display::TableColumn | Display::TableColumnGroup => BoxKind::Block,
            // `display: contents` elements are normally flattened into their
            // parent by `collect_children`. The only box that can still reach
            // this match is the root element, which has no parent box to be
            // flattened into; CSS treats it as a block.
            Display::Contents => BoxKind::Block,
            Display::Inline | Display::None => {
                if is_line_break(document, node) {
                    BoxKind::LineBreak
                } else {
                    BoxKind::Inline
                }
            }
        };
        // Out-of-flow boxes are blockified, as in CSS.
        if style.position.is_out_of_flow()
            && matches!(
                kind,
                BoxKind::Inline | BoxKind::InlineBlock | BoxKind::Flex | BoxKind::Grid
            )
            && matches!(
                style.display,
                Display::Inline | Display::InlineBlock | Display::InlineFlex | Display::InlineGrid
            )
        {
            kind = BoxKind::Block;
        }
        // Generated content is laid out as a child of its originating
        // element: `::before` first, `::after` last.
        let mut children = Vec::new();
        self.push_pseudo_box(
            styles,
            node,
            PseudoElement::Before,
            generated_images,
            &mut children,
        );
        self.collect_children(
            document,
            styles,
            node,
            &mut children,
            images,
            generated_images,
        );
        self.push_pseudo_box(
            styles,
            node,
            PseudoElement::After,
            generated_images,
            &mut children,
        );
        if children.is_empty()
            && let Some(synthetic) = self.synthetic_form_control_text(document, node, &style)
        {
            children.push(synthetic);
        }
        let children = self.wrap_inline_children_if_needed(&kind, children);
        let line_height = used_line_height(&self.text, &style);
        let background_image_data = resolve_background_image(&style, generated_images);
        let mask_image_data = resolve_mask_image(&style, generated_images);
        let form_control = form_control_for(document, node);
        let (col_span, row_span) = {
            let span_of = |attribute: &str| -> u16 {
                let Some(NodeData::Element(element)) = document.node(node).map(|node| node.data())
                else {
                    return 1;
                };
                element
                    .attribute(attribute)
                    .and_then(|value| value.trim().parse::<u32>().ok())
                    .map_or(1, |value| value.clamp(1, 1000) as u16)
            };
            (span_of("colspan"), span_of("rowspan"))
        };

        self.push(LayoutBox {
            node: Some(node),
            kind,
            style,
            content: Rect::ZERO,
            padding: Edges::ZERO,
            margin: Edges::ZERO,
            border: Edges::ZERO,
            children,
            line_height,
            background_image_data,
            mask_image_data,
            col_span,
            row_span,
            form_control,
        })
    }

    /// Adds the generated box for one pseudo-element, if any.
    ///
    /// Pseudo-elements are not DOM nodes, so they reuse the element's node id
    /// for hit testing and paint, but carry their own computed style.
    fn push_pseudo_box(
        &mut self,
        styles: &StyleTree,
        node: NodeId,
        pseudo: PseudoElement,
        generated_images: &HashMap<String, std::sync::Arc<ImageData>>,
        out: &mut Vec<BoxId>,
    ) {
        let Some(style) = styles.shared_pseudo(node, pseudo) else {
            return;
        };
        if style.display == Display::None {
            return;
        }
        if let Some(url) = style.content_image.as_deref() {
            if let Some(image) = generated_images.get(url) {
                let line_height = used_line_height(&self.text, &style);
                let background_image_data = resolve_background_image(&style, generated_images);
                let mask_image_data = resolve_mask_image(&style, generated_images);
                let id = self.push(LayoutBox {
                    node: Some(node),
                    kind: BoxKind::Image(image.clone()),
                    style,
                    content: Rect::ZERO,
                    padding: Edges::ZERO,
                    margin: Edges::ZERO,
                    border: Edges::ZERO,
                    children: Vec::new(),
                    line_height,
                    background_image_data,
                    mask_image_data,
                    col_span: 1,
                    row_span: 1,
                    form_control: None,
                });
                out.push(id);
            }
            return;
        }
        let Some(content) = style.content.as_deref() else {
            return;
        };
        let normalized = normalize_text(content, style.white_space);
        if normalized.is_empty() {
            return;
        }
        let transformed = transform_text(&normalized, style.text_transform);
        let line_height = used_line_height(&self.text, &style);
        let background_image_data = resolve_background_image(&style, generated_images);
        let mask_image_data = resolve_mask_image(&style, generated_images);
        let id = self.push(LayoutBox {
            node: Some(node),
            kind: BoxKind::Text(transformed),
            style,
            content: Rect::ZERO,
            padding: Edges::ZERO,
            margin: Edges::ZERO,
            border: Edges::ZERO,
            children: Vec::new(),
            line_height,
            background_image_data,
            mask_image_data,
            col_span: 1,
            row_span: 1,
            form_control: None,
        });
        out.push(id);
    }

    /// Synthesizes a visible text box for form controls that carry their
    /// value as an attribute rather than as DOM children.
    fn synthetic_form_control_text(
        &mut self,
        document: &Document,
        node: NodeId,
        style: &Arc<ComputedStyle>,
    ) -> Option<BoxId> {
        let NodeData::Element(element) = document.node(node)?.data() else {
            return None;
        };
        let name = element.name().to_ascii_lowercase();
        let mut text = if name == "input" {
            let kind = element
                .attribute("type")
                .unwrap_or("text")
                .trim()
                .to_ascii_lowercase();
            match kind.as_str() {
                "hidden" | "checkbox" | "radio" | "file" | "image" | "range" | "color" => {
                    return None;
                }
                "submit" | "button" | "reset" => element
                    .attribute("value")
                    .unwrap_or(match kind.as_str() {
                        "submit" => "Submit",
                        "reset" => "Reset",
                        _ => "Button",
                    })
                    .to_owned(),
                _ => element
                    .attribute("value")
                    .or_else(|| element.attribute("placeholder"))
                    .unwrap_or("")
                    .to_owned(),
            }
        } else if name == "textarea" {
            // textarea value is reflected as text content in DOM in most cases,
            // but if a value attribute is present prefer it.
            element.attribute("value").unwrap_or("").to_owned()
        } else if name == "button" {
            return None;
        } else if name == "select" {
            // Pick selected option text/value when no children were laid out.
            return None;
        } else {
            return None;
        };

        if text.is_empty() {
            // Keep an empty box height by rendering a non-breaking space for
            // text-entry controls, so the field remains clickable/visible.
            if name == "input" || name == "textarea" {
                text = "\u{00A0}".to_owned();
            } else {
                return None;
            }
        }

        let normalized = normalize_text(&text, style.white_space);
        if normalized.is_empty() {
            return None;
        }
        let transformed = transform_text(&normalized, style.text_transform);
        let line_height = used_line_height(&self.text, style);
        Some(self.push(LayoutBox {
            node: Some(node),
            kind: BoxKind::Text(transformed),
            style: Arc::clone(style),
            content: Rect::ZERO,
            padding: Edges::ZERO,
            margin: Edges::ZERO,
            border: Edges::ZERO,
            children: Vec::new(),
            line_height,
            background_image_data: None,
            mask_image_data: None,
            col_span: 1,
            row_span: 1,
            form_control: None,
        }))
    }

    fn collect_children(
        &mut self,
        document: &Document,
        styles: &StyleTree,
        parent: NodeId,
        out: &mut Vec<BoxId>,
        images: &HashMap<NodeId, std::sync::Arc<ImageData>>,
        generated_images: &HashMap<String, std::sync::Arc<ImageData>>,
    ) {
        for child in document.children(parent) {
            let Some(data) = document.node(child).map(|node| node.data()) else {
                continue;
            };
            match data {
                NodeData::Element(_) => {
                    let Some(style) = styles.shared(child) else {
                        continue;
                    };
                    if style.display == Display::None {
                        continue;
                    }
                    if style.display == Display::Contents {
                        self.collect_children(
                            document,
                            styles,
                            child,
                            out,
                            images,
                            generated_images,
                        );
                        continue;
                    }
                    let id =
                        self.build_box(document, styles, child, style, images, generated_images);
                    out.push(id);
                }
                NodeData::Text(text) => {
                    let Some(style) = styles.shared(child) else {
                        continue;
                    };
                    let normalized = normalize_text(text, style.white_space);
                    if normalized.is_empty() {
                        continue;
                    };
                    let transformed = transform_text(&normalized, style.text_transform);
                    let line_height = used_line_height(&self.text, &style);
                    let id = self.push(LayoutBox {
                        node: Some(child),
                        kind: BoxKind::Text(transformed),
                        style,
                        content: Rect::ZERO,
                        padding: Edges::ZERO,
                        margin: Edges::ZERO,
                        border: Edges::ZERO,
                        children: Vec::new(),
                        line_height,
                        background_image_data: None,
                        mask_image_data: None,
                        col_span: 1,
                        row_span: 1,
                        form_control: None,
                    });
                    out.push(id);
                }
                NodeData::Document | NodeData::Doctype(_) | NodeData::Comment(_) => {}
            }
        }
    }

    fn wrap_inline_children_if_needed(
        &mut self,
        kind: &BoxKind,
        children: Vec<BoxId>,
    ) -> Vec<BoxId> {
        if !matches!(kind, BoxKind::Block) {
            return children;
        }
        let has_block = children.iter().any(|id| self.boxes[id.index()].is_block());
        let has_inline = children.iter().any(|id| !self.boxes[id.index()].is_block());
        if !(has_block && has_inline) {
            return children;
        }

        let mut wrapped = Vec::new();
        let mut inline_run: Vec<BoxId> = Vec::new();
        for child in children {
            if self.boxes[child.index()].is_block() {
                self.trim_collapsible_edges(&mut inline_run);
                if !inline_run.is_empty() {
                    wrapped.push(self.make_anonymous_block(std::mem::take(&mut inline_run)));
                }
                wrapped.push(child);
            } else {
                inline_run.push(child);
            }
        }
        self.trim_collapsible_edges(&mut inline_run);
        if !inline_run.is_empty() {
            wrapped.push(self.make_anonymous_block(inline_run));
        }
        wrapped
    }

    /// Drops collapsible spaces at the edges of an inline run.
    fn trim_collapsible_edges(&self, run: &mut Vec<BoxId>) {
        let start = run
            .iter()
            .position(|id| !self.is_collapsible_space(*id))
            .unwrap_or(run.len());
        run.drain(..start);
        while run.last().is_some_and(|id| self.is_collapsible_space(*id)) {
            run.pop();
        }
    }

    fn is_collapsible_space(&self, id: BoxId) -> bool {
        self.boxes[id.index()]
            .text()
            .is_some_and(|text| text.chars().all(is_collapsible_space))
    }

    fn make_anonymous_block(&mut self, children: Vec<BoxId>) -> BoxId {
        // Inherit a neutral style; real inheritance would need parent style.
        let style = Arc::new(ComputedStyle::initial());
        let line_height = used_line_height(&self.text, &style);
        self.push(LayoutBox {
            node: None,
            kind: BoxKind::AnonymousBlock,
            style,
            content: Rect::ZERO,
            padding: Edges::ZERO,
            margin: Edges::ZERO,
            border: Edges::ZERO,
            children,
            line_height,
            background_image_data: None,
            mask_image_data: None,
            col_span: 1,
            row_span: 1,
            form_control: None,
        })
    }

    fn layout_root(&mut self, viewport_width: f32) {
        let Some(root) = self.root else {
            return;
        };
        let containing = Rect {
            x: 0.0,
            y: 0.0,
            width: viewport_width,
            height: 0.0,
        };
        self.layout_block(root, containing, 0.0);
    }

    fn layout_block(&mut self, box_id: BoxId, containing: Rect, y: f32) {
        let top_margin = self.boxes[box_id.index()].style.margin.top.px();
        self.layout_block_with_margin(box_id, containing, y, top_margin);
    }

    /// Lays out a block-level box using an explicit used top margin, so that
    /// margins collapsed with a parent can be positioned outside of it.
    fn layout_block_with_margin(
        &mut self,
        box_id: BoxId,
        containing: Rect,
        y: f32,
        top_margin: f32,
    ) {
        if matches!(self.boxes[box_id.index()].kind, BoxKind::Image(_)) {
            self.layout_replaced(box_id, containing, y, false);
            return;
        }
        self.layout_block_box(box_id, containing, y, top_margin);
    }

    /// Lays out a block-level box in normal flow.
    fn layout_block_box(&mut self, box_id: BoxId, containing: Rect, y: f32, top_margin: f32) {
        self.calculate_block_width(box_id, containing);
        self.calculate_block_position(box_id, containing, y, top_margin);
        if self.boxes[box_id.index()].is_flex() {
            self.layout_flex_children(box_id);
        } else if self.boxes[box_id.index()].is_grid() {
            self.layout_grid_children(box_id);
        } else {
            self.layout_block_children(box_id);
        }
    }

    fn calculate_block_width(&mut self, box_id: BoxId, containing: Rect) {
        let style = self.boxes[box_id.index()].style.clone();
        let edges = UsedEdges::from_style(&style, containing.width);
        let mut margin = edges.margin;
        let extra = edges.horizontal_extra();

        let available = (containing.width - margin.horizontal() - extra).max(0.0);
        // An out-of-flow box with an automatic width and at least one
        // automatic inline inset uses shrink-to-fit sizing: its max-content
        // width capped by the available width.
        let shrink_to_fit = style.position.is_out_of_flow()
            && style.width == Dimension::Auto
            && (style.left.resolve(containing.width).is_none()
                || style.right.resolve(containing.width).is_none());
        let intrinsic = matches!(style.width, Dimension::MinContent | Dimension::MaxContent);
        let is_table = self.boxes[box_id.index()].is_table();
        let auto_width = if shrink_to_fit
            || (style.float != FloatSide::None && style.width == Dimension::Auto)
            || (is_table && style.width == Dimension::Auto)
            || intrinsic
        {
            let preferred = match style.width {
                Dimension::MinContent => {
                    let children = self.boxes[box_id.index()].children.clone();
                    self.min_content_width(&children)
                }
                _ => self.preferred_content_width(box_id),
            };
            preferred.min(available)
        } else {
            available
        };
        let mut width = if intrinsic {
            clamp_width(&style, auto_width, containing.width, extra)
        } else {
            resolve_content_width(&style, containing.width, available, auto_width)
        };
        if matches!(
            style.max_width,
            Dimension::MinContent | Dimension::MaxContent
        ) {
            let children = self.boxes[box_id.index()].children.clone();
            let v = match style.max_width {
                Dimension::MinContent => self.min_content_width(&children),
                _ => self.max_content_width(&children),
            };
            let v = if style.box_sizing == BoxSizing::BorderBox {
                (v - extra).max(0.0)
            } else {
                v.max(0.0)
            };
            width = width.min(v.max(0.0));
        }
        if matches!(
            style.min_width,
            Dimension::MinContent | Dimension::MaxContent
        ) {
            let children = self.boxes[box_id.index()].children.clone();
            let v = match style.min_width {
                Dimension::MinContent => self.min_content_width(&children),
                _ => self.max_content_width(&children),
            };
            let v = if style.box_sizing == BoxSizing::BorderBox {
                (v - extra).max(0.0)
            } else {
                v.max(0.0)
            };
            width = width.max(v.max(0.0));
        }

        // Automatic horizontal margins absorb the free space left in the
        // containing block. If both are automatic they share it equally, which
        // centers a box with a definite width (or a width capped by
        // `max-width`). Vertical automatic margins resolve to zero in normal
        // flow, as in CSS.
        let free = (containing.width - margin.horizontal() - extra - width).max(0.0);
        match (style.margin.left.is_auto(), style.margin.right.is_auto()) {
            (true, true) => {
                margin.left = free / 2.0;
                margin.right = free / 2.0;
            }
            (true, false) => margin.left = free,
            (false, true) => margin.right = free,
            (false, false) => {}
        }

        let b = &mut self.boxes[box_id.index()];
        b.content.width = width;
        b.padding = edges.padding;
        b.border = edges.border;
        b.margin = margin;
    }

    fn calculate_block_position(
        &mut self,
        box_id: BoxId,
        containing: Rect,
        y: f32,
        top_margin: f32,
    ) {
        let b = &mut self.boxes[box_id.index()];
        b.content.x = containing.x + b.margin.left + b.border.left + b.padding.left;
        // Use the collapsed margin for positioning while keeping `b.margin`
        // as the box's own computed margins, so the margin box keeps its
        // usual meaning for positioned and replaced boxes.
        b.content.y = y + top_margin + b.border.top + b.padding.top;
    }

    fn layout_block_children(&mut self, box_id: BoxId) {
        if self.boxes[box_id.index()].is_table() {
            self.layout_table_children(box_id);
            return;
        }
        let children = self.boxes[box_id.index()].children.clone();
        // Floats are scoped to this block formatting context. Keep exclusions
        // from ancestor contexts visible; local floats are discarded at the
        // end only when this box establishes a new BFC (see below).
        let inherited_float_count = self.float_exclusions.len();
        let content_x = self.boxes[box_id.index()].content.x;
        let content_y = self.boxes[box_id.index()].content.y;
        let content_width = self.boxes[box_id.index()].content.width;
        let text_align = self.boxes[box_id.index()].style.text_align;
        let text_indent = self.boxes[box_id.index()]
            .style
            .text_indent
            .resolve(content_width)
            .unwrap_or(0.0);
        let mut cursor_y = self.boxes[box_id.index()].content.y;

        let (in_flow, out_of_flow): (Vec<BoxId>, Vec<BoxId>) = children
            .into_iter()
            .partition(|child| !self.is_out_of_flow(*child));

        let has_block = in_flow.iter().any(|id| self.boxes[id.index()].is_block());
        // `-webkit-line-clamp` only truncates a container whose contents all
        // participate in one inline formatting context.
        let max_lines = if has_block {
            None
        } else {
            self.boxes[box_id.index()]
                .style
                .line_clamp
                .map(|lines| lines as usize)
        };
        let suppress_first_top = self.collapses_top_with_first_child(box_id);
        let collapse_bottom = self.collapses_bottom_with_last_child(box_id);
        let laid_out = if has_block {
            let mut laid_out = Vec::new();
            let mut inline_run = Vec::new();
            // Collapsed margin accumulated since the last positioned border
            // edge. Adjacent block-level margins (and the margins of empty
            // blocks they pass through) collapse into this value.
            let mut pending_margin = 0.0;
            // Whether the next block still touches the parent's content top.
            let mut at_top = true;
            for child in in_flow {
                if !self.boxes[child.index()].is_block() {
                    inline_run.push(child);
                    at_top = false;
                    continue;
                }
                if !inline_run.is_empty() {
                    let (fragments, end_y) = self.layout_inline_children(
                        std::mem::take(&mut inline_run),
                        content_x,
                        cursor_y,
                        content_width,
                        text_align,
                        None,
                        if laid_out.is_empty() {
                            text_indent
                        } else {
                            0.0
                        },
                    );
                    laid_out.extend(fragments);
                    cursor_y = end_y;
                    // A line box separates the margins on either side.
                    pending_margin = 0.0;
                }
                let style = self.boxes[child.index()].style.clone();
                if style.float != FloatSide::None {
                    let float_y = cursor_y + self.effective_top_margin(child);
                    let containing = Rect {
                        x: content_x,
                        y: float_y,
                        width: content_width,
                        height: 0.0,
                    };
                    self.layout_block(child, containing, float_y);
                    let margin_box = self.boxes[child.index()].margin_box();
                    let target_x = match style.float {
                        FloatSide::Left => self
                            .float_exclusions
                            .iter()
                            .filter(|float| {
                                float.side == FloatSide::Left
                                    && float.rect.y < float_y + margin_box.height
                                    && float.rect.y + float.rect.height > float_y
                            })
                            .fold(content_x, |x, float| x.max(float.rect.x + float.rect.width)),
                        FloatSide::Right => self
                            .float_exclusions
                            .iter()
                            .filter(|float| {
                                float.side == FloatSide::Right
                                    && float.rect.y < float_y + margin_box.height
                                    && float.rect.y + float.rect.height > float_y
                            })
                            .fold(content_x + content_width - margin_box.width, |x, float| {
                                x.min(float.rect.x - margin_box.width)
                            }),
                        FloatSide::None => margin_box.x,
                    };
                    self.translate_subtree_by(child, target_x - margin_box.x, 0.0);
                    self.float_exclusions.push(FloatExclusion {
                        rect: self.boxes[child.index()].margin_box(),
                        side: style.float,
                    });
                    laid_out.push(child);
                    continue;
                }
                // When the parent's top margin already collapsed with its
                // first child, that child starts flush with the content top.
                let cleared_y = self.clearance_y(style.clear, cursor_y);
                if cleared_y > cursor_y {
                    cursor_y = cleared_y;
                    pending_margin = 0.0;
                }
                let top_margin = if at_top && suppress_first_top {
                    0.0
                } else {
                    self.effective_top_margin(child)
                };
                at_top = false;
                pending_margin = collapse_margins(pending_margin, top_margin);
                // `layout_block_with_margin` expects the top of the margin box
                // and adds `top_margin` itself, so shift by the difference
                // between the collapsed gap and the box's used top margin.
                let child_y = cursor_y + pending_margin - top_margin;
                let child_containing = Rect {
                    x: content_x,
                    y: child_y,
                    width: content_width,
                    height: 0.0,
                };
                self.layout_block_with_margin(child, child_containing, child_y, top_margin);
                let bottom_margin = self.effective_bottom_margin(child);
                if self.collapses_through_margins(child) {
                    // The box has no height and no border or padding, so its
                    // bottom margin joins the pending margin instead of
                    // advancing the cursor.
                    pending_margin = collapse_margins(pending_margin, bottom_margin);
                } else {
                    let border = self.boxes[child.index()].border_box();
                    cursor_y = border.y + border.height;
                    pending_margin = bottom_margin;
                }
                laid_out.push(child);
            }
            // Floats affect following content in the same block formatting
            // context, including content after this box when it does not
            // establish a new one; a BFC boundary discards local floats.
            if self.establishes_bfc(box_id) {
                self.float_exclusions.truncate(inherited_float_count);
            }
            if !inline_run.is_empty() {
                let (fragments, end_y) = self.layout_inline_children(
                    inline_run,
                    content_x,
                    cursor_y,
                    content_width,
                    text_align,
                    None,
                    0.0,
                );
                laid_out.extend(fragments);
                cursor_y = end_y;
                pending_margin = 0.0;
            }
            // When the parent can collapse its bottom margin with its last
            // child's, that margin lives below the parent and is not part of
            // its content height.
            if !collapse_bottom {
                cursor_y += pending_margin;
            }
            laid_out
        } else {
            let (new_children, end_y) = self.layout_inline_children(
                in_flow,
                content_x,
                cursor_y,
                content_width,
                text_align,
                max_lines,
                text_indent,
            );
            cursor_y = end_y;
            new_children
        };

        let b = &mut self.boxes[box_id.index()];
        let mut auto_height = (cursor_y - b.content.y).max(0.0);
        // A line clamp caps the box at N used line heights even when its
        // children are blockified (as `display:-webkit-box` does).
        let clamped = b.style.line_clamp.is_some();
        if let Some(lines) = b.style.line_clamp {
            let line_height = used_line_height(&self.text, &b.style);
            auto_height = auto_height.min(lines as f32 * line_height);
        }
        // With an automatic height, a preferred aspect ratio derives the
        // height from the (already resolved) width instead of the content.
        // A specified height still wins inside `resolve_block_height`.
        if !clamped
            && let Some((ratio_w, ratio_h)) =
                b.style.aspect_ratio.filter(|(w, h)| *w > 0.0 && *h > 0.0)
        {
            let extra_h = b.padding.horizontal() + b.border.horizontal();
            let extra_v = b.padding.vertical() + b.border.vertical();
            auto_height = match b.style.box_sizing {
                BoxSizing::ContentBox => b.content.width * ratio_h / ratio_w,
                BoxSizing::BorderBox => (b.content.width + extra_h) * ratio_h / ratio_w - extra_v,
            }
            .max(0.0);
        }
        let unclamped = resolve_block_height(&b.style, auto_height);
        let height = apply_height_limits(&b.style, unclamped, self.viewport_height);
        b.content.height = height;
        // When max-height constrains the box below its content height and
        // overflow is visible, clip the overflowing content. This avoids
        // real-page bleed when overflow rules are missing/misapplied while
        // still leaving unconstrained boxes unaffected.
        if height < unclamped && b.style.overflow_y == Overflow::Visible {
            std::sync::Arc::make_mut(&mut b.style).overflow_y = Overflow::Auto;
        }
        b.children = laid_out;
        let static_x = b.content.x;
        let static_y = content_y;
        self.defer_out_of_flow_children(box_id, out_of_flow, static_x, static_y);
    }

    /// Returns whether the box establishes a block formatting context, so
    /// floats inside it do not affect content outside it. This is the
    /// common subset: clipping overflow, floats, out-of-flow position, and
    /// atomic container kinds (inline-block, flex/grid containers, cells).
    fn establishes_bfc(&self, box_id: BoxId) -> bool {
        let b = &self.boxes[box_id.index()];
        let style = &b.style;
        style.overflow != nav_css::Overflow::Visible
            || style.overflow_x != nav_css::Overflow::Visible
            || style.overflow_y != nav_css::Overflow::Visible
            || style.float != FloatSide::None
            || style.position.is_out_of_flow()
            || matches!(
                b.kind,
                BoxKind::InlineBlock | BoxKind::Flex | BoxKind::Grid | BoxKind::TableCell
            )
    }

    fn clearance_y(&self, clear: Clear, y: f32) -> f32 {
        self.float_exclusions
            .iter()
            .filter(|float| match clear {
                Clear::None => false,
                Clear::Left => float.side == FloatSide::Left,
                Clear::Right => float.side == FloatSide::Right,
                Clear::Both => true,
            })
            .fold(y, |bottom, float| {
                bottom.max(float.rect.y + float.rect.height)
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn layout_inline_children(
        &mut self,
        children: Vec<BoxId>,
        start_x: f32,
        start_y: f32,
        max_width: f32,
        text_align: TextAlign,
        max_lines: Option<usize>,
        first_line_indent: f32,
    ) -> (Vec<BoxId>, f32) {
        let mut inline = InlineLayout::new(
            start_x,
            start_y,
            max_width,
            max_lines,
            self.float_exclusions.clone(),
            first_line_indent,
        );
        let mut out = Vec::new();

        for child in children {
            // A float can cover the whole line width; move below it before
            // placing anything, instead of overflowing on an infinite line.
            if inline.max_width <= 0.0 {
                if !inline.can_wrap() {
                    break;
                }
                inline.wrap();
            }
            self.layout_inline_child(child, &mut inline, &mut out);
        }

        let end_y = if out.is_empty() {
            start_y
        } else {
            inline.end_y()
        };
        self.align_inline_run(&out, start_x, max_width, text_align);
        self.apply_vertical_alignment(&out);
        (out, end_y)
    }

    /// Applies `vertical-align` to the inline-level boxes of each line.
    ///
    /// The line metrics are computed before any shift so every box on a line
    /// is aligned against the same line box. Descendants that do not set
    /// `vertical-align` move with their parent box.
    fn apply_vertical_alignment(&mut self, roots: &[BoxId]) {
        let line_key = |y: f32| (y * 100.0).round() as i64;
        let mut lines: HashMap<i64, (f32, f32)> = HashMap::new();
        for &root in roots {
            let b = &self.boxes[root.index()];
            if b.is_block() {
                continue;
            }
            let margin = b.margin_box();
            let line = lines
                .entry(line_key(b.content.y))
                .or_insert((margin.y, margin.y + margin.height));
            line.0 = line.0.min(margin.y);
            line.1 = line.1.max(margin.y + margin.height);
        }

        for &root in roots {
            let b = &self.boxes[root.index()];
            if b.is_block() {
                continue;
            }
            if let Some(&(top, bottom)) = lines.get(&line_key(b.content.y)) {
                self.align_box_vertically(root, top, bottom);
            }
        }
    }

    fn align_box_vertically(&mut self, id: BoxId, line_top: f32, line_bottom: f32) {
        let b = &self.boxes[id.index()];
        if b.is_block() {
            return;
        }
        let atomic = b.is_inline_block();
        let margin_top = b.content.y - b.padding.top - b.border.top - b.margin.top;
        let margin_bottom =
            b.content.y + b.content.height + b.padding.bottom + b.border.bottom + b.margin.bottom;
        let delta = match b.style.vertical_align {
            VerticalAlign::Baseline => 0.0,
            VerticalAlign::Middle => {
                (line_top + line_bottom) / 2.0 - (margin_top + margin_bottom) / 2.0
            }
            VerticalAlign::Top => line_top - margin_top,
            VerticalAlign::Bottom => line_bottom - margin_bottom,
            VerticalAlign::Sub => b.style.font_size * 0.25,
            VerticalAlign::Super => -b.style.font_size * 0.4,
            VerticalAlign::Length(value) => -value,
        };
        let children = b.children.clone();
        if delta != 0.0 {
            self.translate_subtree(id, delta);
        }
        // An inline-block is atomic on the line: its own lines were already
        // aligned while laying out its contents.
        if atomic {
            return;
        }
        for child in children {
            self.align_box_vertically(child, line_top, line_bottom);
        }
    }

    fn translate_subtree(&mut self, id: BoxId, delta: f32) {
        let children = {
            let b = &mut self.boxes[id.index()];
            b.content.y += delta;
            b.children.clone()
        };
        for child in children {
            self.translate_subtree(child, delta);
        }
    }

    fn translate_subtree_by(&mut self, id: BoxId, dx: f32, dy: f32) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        let children = {
            let b = &mut self.boxes[id.index()];
            b.content.x += dx;
            b.content.y += dy;
            b.children.clone()
        };
        for child in children {
            self.translate_subtree_by(child, dx, dy);
        }
    }

    /// Lays out a block-level grid container.
    ///
    /// Explicit `grid-template-columns` and `grid-template-rows` tracks are

    /// Lays out a block-level flex container.
    ///
    /// Items start from their intrinsic main size. `flex-grow` distributes the
    /// free space of each line and `flex-shrink` reduces overflowing items
    /// before placement. `flex-wrap` partitions items into lines when the main
    /// size is definite, `gap` spaces items and lines, `order` reorders items,
    /// `justify-content` distributes the remaining space in each line, and
    /// `align-items` or `align-self` positions items on the cross axis. Both the
    /// row and column directions are supported.
    /// Flex lines are stretched to fill the container's cross size,
    /// approximating `align-content: stretch`.
    fn layout_flex_children(&mut self, box_id: BoxId) {
        self.layout_flex_children_with_height(box_id, None);
    }

    /// Lays out flex children, optionally with a content height imposed by a
    /// parent row's `align-items: stretch`.
    ///
    /// Stretching happens after a flex item's own children were measured, so a
    /// nested column container must be laid out again with its final height for
    /// `justify-content` to center its content.
    fn layout_flex_children_with_height(&mut self, box_id: BoxId, forced_height: Option<f32>) {
        let (style, mut children, content) = {
            let b = &self.boxes[box_id.index()];
            (b.style.clone(), b.children.clone(), b.content)
        };
        // White-space-only anonymous flex items are not rendered.
        children.retain(|child| !self.is_collapsible_space(*child));
        // Positioned children are laid out after the flex lines so they do not
        // contribute to the container's size or the line packing.
        let (children, out_of_flow): (Vec<BoxId>, Vec<BoxId>) = children
            .into_iter()
            .partition(|child| !self.is_out_of_flow(*child));
        let container_width = content.width;
        let is_row = matches!(
            style.flex_direction,
            FlexDirection::Row | FlexDirection::RowReverse
        );
        let reverse = matches!(
            style.flex_direction,
            FlexDirection::RowReverse | FlexDirection::ColumnReverse
        );
        let wrap_reverse = style.flex_wrap == FlexWrap::WrapReverse;
        let main_gap = if is_row {
            style.column_gap
        } else {
            style.row_gap
        };
        let cross_gap = if is_row {
            style.row_gap
        } else {
            style.column_gap
        };

        let mut items = Vec::with_capacity(children.len());
        for &child in &children {
            let (align, basis) = {
                let style = &self.boxes[child.index()].style;
                (
                    style.align_self.resolve(style.align_items),
                    self.initial_flex_basis(child, style, content, is_row),
                )
            };
            let stretch = !is_row && align == AlignItems::Stretch;
            items.push(self.layout_flex_item(child, content, stretch, basis, None, is_row));
        }
        // `order` reorders flex items; the sort is stable so items with the
        // same order keep their document order.
        items.sort_by_key(|item| item.order);

        let total_main: f32 = if is_row {
            items.iter().map(|item| item.outer_width).sum()
        } else {
            items.iter().map(|item| item.outer_height).sum()
        };
        let container_height = if is_row {
            // For rows the cross size is the container height; it is only known
            // after the flex lines have been measured below.
            0.0
        } else if let Some(height) = forced_height {
            height
        } else {
            let gaps = main_gap * items.len().saturating_sub(1) as f32;
            flex_container_height(&style, total_main + gaps, container_width)
        };
        let main_size = if is_row {
            container_width
        } else {
            container_height
        };
        let main_size_definite = is_row || matches!(style.height, Dimension::Px(_));

        let lines = partition_flex_lines(
            &items,
            style.flex_wrap,
            is_row,
            main_size,
            main_size_definite,
            main_gap,
        );
        self.apply_flex_main_sizes(box_id, &mut items, &lines, main_size, is_row);

        let mut line_cross: Vec<f32> = lines
            .iter()
            .map(|line| {
                line.iter()
                    .map(|&index| {
                        if is_row {
                            items[index].outer_height
                        } else {
                            items[index].outer_width
                        }
                    })
                    .fold(0.0, f32::max)
            })
            .collect();
        let container_height = if is_row {
            forced_height.unwrap_or_else(|| {
                let gaps = cross_gap * lines.len().saturating_sub(1) as f32;
                flex_container_height(
                    &style,
                    line_cross.iter().sum::<f32>() + gaps,
                    container_width,
                )
            })
        } else {
            container_height
        };

        // `align-content: stretch` is the initial behaviour: grow every flex
        // line to share the free cross-axis space of the container. A single
        // line therefore fills the container exactly, as it did before wrapping
        // was supported.
        let cross_available = if is_row {
            container_height
        } else {
            container_width
        };
        let total_cross: f32 =
            line_cross.iter().sum::<f32>() + cross_gap * line_cross.len().saturating_sub(1) as f32;
        let extra_cross = (cross_available - total_cross).max(0.0);
        if extra_cross > 0.0 && !line_cross.is_empty() {
            let share = extra_cross / line_cross.len() as f32;
            for cross in &mut line_cross {
                *cross += share;
            }
        }

        // `stretch` grows row items with an automatic height to their line's
        // cross size. Replaced boxes and text keep their own height. Column
        // items are stretched horizontally while they are laid out.
        if is_row {
            for (line, &cross_size) in lines.iter().zip(&line_cross) {
                for &index in line {
                    let item = &items[index];
                    if !item.has_auto_height
                        || item.replaced
                        || item.text
                        || item.align_self.resolve(style.align_items) != AlignItems::Stretch
                    {
                        continue;
                    }
                    let b = &mut self.boxes[item.id.index()];
                    let extra = b.padding.vertical() + b.border.vertical() + b.margin.vertical();
                    let height = b.content.height.max((cross_size - extra).max(0.0));
                    let is_flex = matches!(b.kind, BoxKind::Flex);
                    b.content.height = height;
                    if is_flex {
                        self.layout_flex_children_with_height(item.id, Some(height));
                    }
                }
            }
            for item in &mut items {
                item.outer_height = self.boxes[item.id.index()].margin_box().height;
            }
        }

        let mut cross_cursor = if wrap_reverse {
            if is_row {
                content.y + container_height
            } else {
                content.x + container_width
            }
        } else if is_row {
            content.y
        } else {
            content.x
        };
        for line_index in 0..lines.len() {
            let cross_size = line_cross[line_index];
            if line_index > 0 {
                if wrap_reverse {
                    cross_cursor -= cross_gap;
                } else {
                    cross_cursor += cross_gap;
                }
            }
            if wrap_reverse {
                cross_cursor -= cross_size;
            }
            let cross_start = cross_cursor;
            let line = &lines[line_index];
            let line_main: f32 = line
                .iter()
                .map(|&index| {
                    if is_row {
                        items[index].outer_width
                    } else {
                        items[index].outer_height
                    }
                })
                .sum::<f32>()
                + main_gap * line.len().saturating_sub(1) as f32;
            let free = (main_size - line_main).max(0.0);
            // Automatic main-axis margins absorb any positive free space
            // before `justify-content` is applied. This is what makes
            // `margin-left: auto` push an item to the far end of a flex line.
            let auto_margins: usize = line
                .iter()
                .map(|&index| {
                    let style = &self.boxes[items[index].id.index()].style;
                    if is_row {
                        usize::from(style.margin.left.is_auto())
                            + usize::from(style.margin.right.is_auto())
                    } else {
                        usize::from(style.margin.top.is_auto())
                            + usize::from(style.margin.bottom.is_auto())
                    }
                })
                .sum();
            let auto_share = if auto_margins > 0 {
                free / auto_margins as f32
            } else {
                0.0
            };
            if auto_share > 0.0 {
                for &index in line {
                    let id = items[index].id;
                    let (start_auto, end_auto) = {
                        let style = &self.boxes[id.index()].style;
                        if is_row {
                            (style.margin.left.is_auto(), style.margin.right.is_auto())
                        } else {
                            (style.margin.top.is_auto(), style.margin.bottom.is_auto())
                        }
                    };
                    let mut added = 0.0;
                    {
                        let b = &mut self.boxes[id.index()];
                        if start_auto {
                            if is_row {
                                b.margin.left += auto_share;
                            } else {
                                b.margin.top += auto_share;
                            }
                            added += auto_share;
                        }
                        if end_auto {
                            if is_row {
                                b.margin.right += auto_share;
                            } else {
                                b.margin.bottom += auto_share;
                            }
                            added += auto_share;
                        }
                    }
                    if is_row {
                        items[index].outer_width += added;
                    } else {
                        items[index].outer_height += added;
                    }
                }
            }
            let free = (free - auto_share * auto_margins as f32).max(0.0);
            let (start, spacing) = justify_offsets(style.justify_content, free, line.len());

            if is_row {
                let mut cursor = content.x + start;
                let mut reverse_cursor = content.x + main_size - start;
                for &index in line {
                    let item = &items[index];
                    let margin_box = self.boxes[item.id.index()].margin_box();
                    let align = item.align_self.resolve(style.align_items);
                    let cross_offset = match align {
                        AlignItems::FlexStart | AlignItems::Stretch => 0.0,
                        AlignItems::FlexEnd => cross_size - margin_box.height,
                        AlignItems::Center => (cross_size - margin_box.height) / 2.0,
                    };
                    let main_x = if reverse {
                        reverse_cursor - item.outer_width
                    } else {
                        cursor
                    };
                    let dx = main_x - margin_box.x;
                    let dy = cross_start + cross_offset - margin_box.y;
                    self.translate_subtree_by(item.id, dx, dy);
                    if reverse {
                        reverse_cursor -= item.outer_width + main_gap + spacing;
                    } else {
                        cursor += item.outer_width + main_gap + spacing;
                    }
                }
            } else {
                let mut cursor = content.y + start;
                let mut reverse_cursor = content.y + main_size - start;
                for &index in line {
                    let item = &items[index];
                    let margin_box = self.boxes[item.id.index()].margin_box();
                    let align = item.align_self.resolve(style.align_items);
                    let cross_offset = match align {
                        AlignItems::FlexStart | AlignItems::Stretch => 0.0,
                        AlignItems::FlexEnd => cross_size - margin_box.width,
                        AlignItems::Center => (cross_size - margin_box.width) / 2.0,
                    };
                    let main_y = if reverse {
                        reverse_cursor - item.outer_height
                    } else {
                        cursor
                    };
                    let dx = cross_start + cross_offset - margin_box.x;
                    let dy = main_y - margin_box.y;
                    self.translate_subtree_by(item.id, dx, dy);
                    if reverse {
                        reverse_cursor -= item.outer_height + main_gap + spacing;
                    } else {
                        cursor += item.outer_height + main_gap + spacing;
                    }
                }
            }

            if !wrap_reverse {
                cross_cursor += cross_size;
            }
        }

        self.boxes[box_id.index()].content.height = container_height;
        self.boxes[box_id.index()].children = children;
        self.defer_out_of_flow_children(box_id, out_of_flow, content.x, content.y);
    }

    /// Grows or shrinks the items of each flex line along the main axis.
    ///
    /// Free space is distributed according to `flex-grow`; overflow is removed
    /// according to `flex-shrink` weighted by the base main size. Items are
    /// laid out again with their target main size so their contents reflow.
    fn apply_flex_main_sizes(
        &mut self,
        box_id: BoxId,
        items: &mut [FlexItem],
        lines: &[Vec<usize>],
        main_size: f32,
        is_row: bool,
    ) {
        let (style, container) = {
            let b = &self.boxes[box_id.index()];
            (b.style.clone(), b.content)
        };
        let main_gap = if is_row {
            style.column_gap
        } else {
            style.row_gap
        };
        let main_of = |item: &FlexItem| {
            if is_row {
                item.outer_width
            } else {
                item.outer_height
            }
        };
        for line in lines {
            let base_total: f32 = line
                .iter()
                .map(|&index| main_of(&items[index]))
                .sum::<f32>()
                + main_gap * line.len().saturating_sub(1) as f32;
            let free = main_size - base_total;
            if free.abs() <= 0.01 {
                continue;
            }
            let weights: Vec<f32> = line
                .iter()
                .map(|&index| {
                    let item = &items[index];
                    if free > 0.0 {
                        item.grow
                    } else {
                        main_of(item) * item.shrink
                    }
                })
                .collect();
            let total_weight: f32 = weights.iter().sum();
            if total_weight <= 0.0 {
                continue;
            }
            let targets: Vec<(usize, f32)> = line
                .iter()
                .zip(&weights)
                .filter_map(|(&index, &weight)| {
                    let base = main_of(&items[index]);
                    let target = (base + free * weight / total_weight).max(0.0);
                    ((target - base).abs() > 0.01).then_some((index, target))
                })
                .collect();
            for (index, target) in targets {
                let stretch = !is_row
                    && items[index].align_self.resolve(style.align_items) == AlignItems::Stretch;
                items[index] = self.layout_flex_item(
                    items[index].id,
                    container,
                    stretch,
                    None,
                    Some(target),
                    is_row,
                );
            }
        }
    }

    /// Returns the outer main size prescribed by `flex-basis`, if definite.
    ///
    /// Percentage bases only resolve against a definite main size, which is the
    /// container width for rows. Columns usually have an automatic height, so
    /// their percentage basis falls back to the item's content size.
    fn initial_flex_basis(
        &self,
        box_id: BoxId,
        style: &ComputedStyle,
        container: Rect,
        is_row: bool,
    ) -> Option<f32> {
        let edges = UsedEdges::from_style(style, container.width);
        let extra = if is_row {
            edges.horizontal()
        } else {
            edges.vertical()
        };
        let basis = match style.flex_basis {
            Dimension::Px(value) => value.max(0.0),
            Dimension::Percent(percent) => {
                if !is_row {
                    return None;
                }
                (container.width * percent / 100.0).max(0.0)
            }
            Dimension::Calc(value) => {
                if value.percent.abs() > f32::EPSILON && !is_row {
                    return None;
                }
                value.resolve(container.width).max(0.0)
            }
            Dimension::Math { .. } => {
                if !is_row && style.flex_basis.percentage_dependent() {
                    return None;
                }
                style.flex_basis.resolve(container.width)?.max(0.0)
            }
            Dimension::MinContent | Dimension::MaxContent => {
                if !is_row {
                    return None;
                }
                let children = &self.boxes[box_id.index()].children;
                match style.flex_basis {
                    Dimension::MinContent => self.min_content_width(children),
                    _ => self.max_content_width(children),
                }
            }
            Dimension::Auto => return None,
        };
        let content = if style.box_sizing == BoxSizing::BorderBox {
            (basis - extra).max(0.0)
        } else {
            basis
        };
        Some(content + extra)
    }

    fn layout_flex_item(
        &mut self,
        box_id: BoxId,
        container: Rect,
        stretch_width: bool,
        initial_main: Option<f32>,
        forced_main: Option<f32>,
        is_row: bool,
    ) -> FlexItem {
        let (style, kind) = {
            let b = &self.boxes[box_id.index()];
            (b.style.clone(), b.kind.clone())
        };
        let edges = UsedEdges::from_style(&style, container.width);
        let text = matches!(kind, BoxKind::Text(_));
        let replaced = matches!(kind, BoxKind::Image(_));
        let main_override = forced_main.or(initial_main);
        let forced_content = main_override.map(|outer| {
            let extra = if is_row {
                edges.horizontal()
            } else {
                edges.vertical()
            };
            (outer - extra).max(0.0)
        });

        if replaced {
            self.layout_replaced(box_id, container, container.y, false);
            if let Some(main) = forced_content {
                let b = &mut self.boxes[box_id.index()];
                let (intrinsic_w, intrinsic_h) = match &b.kind {
                    BoxKind::Image(image) => (image.width as f32, image.height as f32),
                    _ => (1.0, 1.0),
                };
                let (ratio_w, ratio_h) = style.aspect_ratio.unwrap_or((intrinsic_w, intrinsic_h));
                if is_row {
                    let width =
                        clamp_width(&style, main, container.width, edges.horizontal_extra());
                    let height = if style.height == Dimension::Auto {
                        ratio_h * width / ratio_w
                    } else {
                        b.content.height
                    };
                    b.content.width = width;
                    b.content.height = height.max(0.0);
                } else {
                    let height = main.max(0.0);
                    let width = if style.width == Dimension::Auto {
                        ratio_w * height / ratio_h
                    } else {
                        b.content.width
                    };
                    b.content.width = width.max(0.0);
                    b.content.height = height;
                }
            }
        } else if text {
            let preferred = self.preferred_content_width(box_id);
            let available = (container.width - edges.horizontal()).max(0.0);
            let width = if is_row {
                forced_content.map_or_else(
                    || resolve_content_width(&style, container.width, available, preferred),
                    |main| clamp_width(&style, main, container.width, edges.horizontal_extra()),
                )
            } else {
                resolve_content_width(&style, container.width, available, preferred)
            };
            let line_height = used_line_height(&self.text, &style);
            let height = if is_row {
                line_height
            } else {
                forced_content.unwrap_or(line_height)
            };
            let b = &mut self.boxes[box_id.index()];
            b.content = Rect {
                x: container.x + edges.margin.left + edges.border.left + edges.padding.left,
                y: container.y + edges.margin.top + edges.border.top + edges.padding.top,
                width,
                height,
            };
            b.padding = edges.padding;
            b.border = edges.border;
            b.margin = edges.margin;
        } else {
            let preferred = self.preferred_content_width(box_id);
            let available = (container.width - edges.horizontal()).max(0.0);
            let width = if let Some(main) = forced_content {
                clamp_width(&style, main, container.width, edges.horizontal_extra())
            } else {
                let auto_width = if stretch_width { available } else { preferred };
                resolve_content_width(&style, container.width, available, auto_width)
            };
            {
                let b = &mut self.boxes[box_id.index()];
                b.content.x =
                    container.x + edges.margin.left + edges.border.left + edges.padding.left;
                b.content.y = container.y + edges.margin.top + edges.border.top + edges.padding.top;
                b.content.width = width;
                b.padding = edges.padding;
                b.border = edges.border;
                b.margin = edges.margin;
            }
            if matches!(kind, BoxKind::Flex) {
                self.layout_flex_children(box_id);
            } else {
                self.layout_block_children(box_id);
            }
            if !is_row && let Some(main) = forced_content {
                self.boxes[box_id.index()].content.height = main;
            }
        }

        let margin_box = self.boxes[box_id.index()].margin_box();
        FlexItem {
            id: box_id,
            outer_width: margin_box.width,
            outer_height: margin_box.height,
            has_auto_height: style.height == Dimension::Auto,
            replaced,
            text,
            grow: style.flex_grow,
            shrink: style.flex_shrink,
            align_self: style.align_self,
            order: style.order,
        }
    }

    /// Returns the preferred content width of a box used as a flex item.
    fn preferred_content_width(&self, id: BoxId) -> f32 {
        let b = &self.boxes[id.index()];
        let intrinsic = match &b.kind {
            BoxKind::Text(text) => self.text.text_width(text, text_style(&b.style)),
            BoxKind::Image(image) => image.width as f32,
            BoxKind::Flex => self.flex_max_content_width(&b.style, &b.children),
            BoxKind::Table => self.table_preferred_width(id),
            _ => self.max_content_width(&b.children),
        };
        match b.style.width {
            Dimension::Px(value) => {
                let extra = if b.style.box_sizing == BoxSizing::BorderBox {
                    UsedEdges::from_style(&b.style, b.content.width).horizontal()
                } else {
                    0.0
                };
                (value - extra).max(0.0)
            }
            _ => intrinsic,
        }
    }

    /// Returns the max-content width of a flex container's children.
    ///
    /// A row container sums its items and the gaps between them; a column
    /// container is as wide as its widest item. This is the natural width used
    /// when the container itself is sized as a flex item.
    fn flex_max_content_width(&self, style: &ComputedStyle, children: &[BoxId]) -> f32 {
        let is_row = matches!(
            style.flex_direction,
            FlexDirection::Row | FlexDirection::RowReverse
        );
        let mut total = 0.0;
        let mut widest = 0.0_f32;
        let mut count = 0;
        for &child in children {
            if self.is_collapsible_space(child) {
                continue;
            }
            let child_box = &self.boxes[child.index()];
            let child_extras = UsedEdges::from_style(&child_box.style, 0.0).horizontal();
            let child_style = &child_box.style;
            let child_width = if child_style.flex_basis == Dimension::Percent(0.0)
                && child_style.flex_grow > 0.0
            {
                child_extras
            } else {
                self.preferred_content_width(child) + child_extras
            };
            if is_row {
                if count > 0 {
                    total += style.column_gap;
                }
                total += child_width;
            } else {
                widest = widest.max(child_width);
            }
            count += 1;
        }
        if is_row { total } else { widest }
    }
}

mod grid;
mod grid_layout;
mod inline_layout;
mod positioned;
use inline_layout::{InlineLayout, TextFragment};
mod table_layout;
pub(super) use grid::*;

mod text;
pub(super) use text::*;

mod sizing;
pub(super) use sizing::*;
