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
    /// Whether this box's used height is definite for percentage-height
    /// resolution of descendants (CSS2.2 §10.5).
    height_definite: bool,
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

    pub fn is_inline(&self) -> bool {
        matches!(self.kind, BoxKind::Inline)
    }

    pub fn is_line_break(&self) -> bool {
        matches!(self.kind, BoxKind::LineBreak)
    }

    /// Inline-level box in normal flow (participates in inline formatting).
    pub fn is_inline_level(&self) -> bool {
        self.is_inline()
            || self.is_text()
            || self.is_line_break()
            || self.is_inline_block()
            || self.is_inline_level_container()
    }

    /// Returns whether this box establishes a block formatting context.
    ///
    /// This is the single source of truth for BFC establishment used by
    /// layout (float containment/avoidance) and paint (float/block paint
    /// ordering). Keep this exhaustive and spec-driven (CSS2.2/CSS Display).
    pub fn establishes_block_formatting_context(&self) -> bool {
        let style = &self.style;
        style.overflow != nav_css::Overflow::Visible
            || style.overflow_x != nav_css::Overflow::Visible
            || style.overflow_y != nav_css::Overflow::Visible
            || style.float != nav_css::FloatSide::None
            || style.position.is_out_of_flow()
            || style.display == nav_css::Display::FlowRoot
            || matches!(
                self.kind,
                BoxKind::InlineBlock | BoxKind::Flex | BoxKind::Grid | BoxKind::TableCell
            )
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
            margin: style.margin.resolve(containing_width).into(),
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

/// Containing block for layout resolution.
#[derive(Clone, Copy, Debug)]
pub(super) struct ContainingBlock {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub height_definite: bool,
}

impl ContainingBlock {
    pub fn new(x: f32, y: f32, width: f32, height: f32, height_definite: bool) -> Self {
        Self {
            x,
            y,
            width,
            height,
            height_definite,
        }
    }

    pub fn from_viewport(width: f32, height: f32) -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width,
            height,
            height_definite: true,
        }
    }

    pub fn from_rect(rect: Rect, height_definite: bool) -> Self {
        Self {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
            height_definite,
        }
    }

    pub fn rect(self) -> Rect {
        Rect {
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
        }
    }
}

impl From<ContainingBlock> for Rect {
    fn from(value: ContainingBlock) -> Self {
        value.rect()
    }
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
    #[allow(clippy::too_many_arguments)]
    fn preferred_content_width(&self, id: BoxId) -> f32 {
        let b = &self.boxes[id.index()];
        let intrinsic = match &b.kind {
            BoxKind::Text(text) => self.text.text_width(text, text_style(&b.style)),
            BoxKind::Image(image) => self.replaced_intrinsic_content_width(&b.style, image),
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

mod block;
mod build;
mod flex_layout;
mod grid;
mod grid_layout;
mod inline_flow;
mod inline_layout;
mod positioned;
mod replaced;
use inline_layout::{InlineLayout, TextFragment};
mod table_layout;
pub(super) use grid::*;

mod text;
pub(super) use text::*;

mod sizing;
pub(super) use sizing::*;
