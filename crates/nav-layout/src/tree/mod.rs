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
    #[allow(clippy::too_many_arguments)]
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

mod block;
mod build;
mod grid;
mod grid_layout;
mod inline_flow;
mod inline_layout;
mod positioned;
use inline_layout::{InlineLayout, TextFragment};
mod table_layout;
pub(super) use grid::*;

mod text;
pub(super) use text::*;

mod sizing;
pub(super) use sizing::*;
