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

/// One laid-out flex item, in the coordinates used for main-axis placement.
struct FlexItem {
    id: BoxId,
    outer_width: f32,
    outer_height: f32,
    has_auto_height: bool,
    replaced: bool,
    text: bool,
    grow: f32,
    shrink: f32,
    align_self: AlignSelf,
    order: i32,
}

/// One laid-out grid item, with its auto-placement coordinates.
struct GridItem {
    id: BoxId,
    row: usize,
    row_span: usize,
    column: usize,
    column_span: usize,
    outer_height: f32,
    auto_height: bool,
    replaced: bool,
    text: bool,
    stretch: bool,
    justify: AlignItems,
}

/// The maximum number of tracks generated by `repeat(auto-fill/auto-fit, …)`.
const MAX_GENERATED_GRID_TRACKS: usize = 64;

/// A fixed-size contribution of one track, used to count `auto-fill`
/// repetitions. Flexible tracks (`fr`, `auto`) have no definite size.
fn breadth_extent(breadth: TrackBreadth, available: f32) -> Option<f32> {
    match breadth {
        TrackBreadth::Px(value) => Some(value.max(0.0)),
        TrackBreadth::Percent(percent) => Some((available * percent / 100.0).max(0.0)),
        TrackBreadth::Length(dimension) => dimension.resolve(available).map(|value| value.max(0.0)),
        TrackBreadth::Fr(_) | TrackBreadth::Auto => None,
    }
}

/// The size one repetition of a track list needs when counting `auto-fill`.
///
/// `minmax(250px, 1fr)` reports its `250px` minimum, which is how the common
/// `repeat(auto-fill, minmax(250px, 1fr))` pattern computes its column count.
fn repeat_extent(track: &TrackSize, available: f32) -> Option<f32> {
    match track {
        TrackSize::Px(value) => Some(value.max(0.0)),
        TrackSize::Percent(percent) => Some((available * percent / 100.0).max(0.0)),
        TrackSize::Length(dimension) => dimension.resolve(available).map(|value| value.max(0.0)),
        TrackSize::Fr(_) | TrackSize::Auto => None,
        TrackSize::MinMax { min, max } => {
            breadth_extent(*max, available).or_else(|| breadth_extent(*min, available))
        }
        TrackSize::Repeat { .. } => None,
    }
}

/// Expands `repeat(auto-fill|auto-fit, …)` tracks once the container size is
/// known. Other tracks pass through unchanged.
///
/// The repetition count only accounts for the repeated tracks themselves; a
/// mix of repeated and surrounding tracks is approximated. `auto-fit` does not
/// collapse empty tracks, so it behaves like `auto-fill`.
fn expand_auto_repeat(tracks: &[TrackSize], available: f32, gap: f32) -> Vec<TrackSize> {
    let mut expanded = Vec::new();
    for track in tracks {
        let TrackSize::Repeat {
            tracks: repeated, ..
        } = track
        else {
            if expanded.len() < MAX_GENERATED_GRID_TRACKS {
                expanded.push(track.clone());
            }
            continue;
        };
        let per_repetition: Option<f32> = repeated
            .iter()
            .map(|track| repeat_extent(track, available))
            .try_fold(0.0, |total, extent| extent.map(|extent| total + extent));
        let count = match per_repetition {
            Some(per) => {
                let inner_gaps = gap * repeated.len().saturating_sub(1) as f32;
                let step = per + inner_gaps + gap;
                if step > 0.0 && per > 0.0 {
                    let fits = ((available + gap) / step).floor();
                    (fits as usize).clamp(1, MAX_GENERATED_GRID_TRACKS)
                } else {
                    1
                }
            }
            None => 1,
        };
        for _ in 0..count {
            for track in repeated {
                if expanded.len() == MAX_GENERATED_GRID_TRACKS {
                    break;
                }
                expanded.push(track.clone());
            }
        }
    }
    if expanded.is_empty() {
        expanded.push(TrackSize::Auto);
    }
    expanded
}

/// Splits a column track into a fixed base size and a flexible weight.
///
/// A track occupies at least `base` and shares leftover space by `weight`. A
/// `weight` of zero marks a fixed track. `max_cap` is an optional hard max for
/// minmax tracks with a fixed maximum (e.g. `minmax(0, 59.25rem)`).
fn column_base_and_weight(track: &TrackSize, available: f32) -> (f32, f32, Option<f32>) {
    match track {
        TrackSize::Px(value) => (value.max(0.0), 0.0, None),
        TrackSize::Percent(percent) => ((available * percent / 100.0).max(0.0), 0.0, None),
        TrackSize::Length(dimension) => (
            dimension.resolve(available).unwrap_or(0.0).max(0.0),
            0.0,
            None,
        ),
        TrackSize::Fr(factor) => (0.0, factor.max(0.0), None),
        TrackSize::Auto => (0.0, 1.0, None),
        TrackSize::MinMax { min, max } => {
            let base = breadth_extent(*min, available).unwrap_or(0.0);
            match max {
                TrackBreadth::Px(value) => (base, 0.0, Some(base.max(value.max(0.0)))),
                TrackBreadth::Percent(percent) => (
                    base,
                    0.0,
                    Some(base.max((available * percent / 100.0).max(0.0))),
                ),
                TrackBreadth::Length(dimension) => (
                    base,
                    0.0,
                    Some(base.max(dimension.resolve(available).unwrap_or(0.0).max(0.0))),
                ),
                TrackBreadth::Fr(factor) => (base, factor.max(0.0), None),
                TrackBreadth::Auto => (base, 1.0, None),
            }
        }
        TrackSize::Repeat { .. } => (0.0, 0.0, None),
    }
}

/// Splits a row track into a base height and an `fr` weight.
///
/// Unlike columns, `auto` rows size to their content instead of sharing free
/// space, so they get no weight.
fn row_base_and_fr(track: &TrackSize, available: f32) -> (f32, f32) {
    match track {
        TrackSize::Px(value) => (value.max(0.0), 0.0),
        TrackSize::Percent(percent) => ((available * percent / 100.0).max(0.0), 0.0),
        TrackSize::Length(dimension) => (dimension.resolve(available).unwrap_or(0.0).max(0.0), 0.0),
        TrackSize::Fr(factor) => (0.0, factor.max(0.0)),
        TrackSize::Auto => (0.0, 0.0),
        TrackSize::MinMax { min, max } => {
            let base = breadth_extent(*min, available).unwrap_or(0.0);
            match max {
                TrackBreadth::Px(value) => (base.max(value.max(0.0)), 0.0),
                TrackBreadth::Percent(percent) => {
                    (base.max((available * percent / 100.0).max(0.0)), 0.0)
                }
                TrackBreadth::Length(dimension) => (
                    base.max(dimension.resolve(available).unwrap_or(0.0).max(0.0)),
                    0.0,
                ),
                TrackBreadth::Fr(factor) => (base, factor.max(0.0)),
                TrackBreadth::Auto => (base, 0.0),
            }
        }
        TrackSize::Repeat { .. } => (0.0, 0.0),
    }
}

/// Resolves grid columns against the container width.
///
/// Fixed and percentage tracks keep their size. `fr` and `auto` tracks share
/// the remaining space: `auto` counts as one share. Tracks have a minimum base
/// size, so `minmax(250px, 1fr)` never shrinks below 250px. A missing template
/// creates a single full-width column.
fn resolve_grid_columns(tracks: &[TrackSize], available: f32, gap: f32) -> Vec<f32> {
    if tracks.is_empty() {
        return vec![available.max(0.0)];
    }
    let mut sizes = vec![0.0; tracks.len()];
    let mut weights = vec![0.0; tracks.len()];
    let mut max_caps: Vec<Option<f32>> = vec![None; tracks.len()];
    let mut fixed = 0.0;
    let mut weighted_base = 0.0;
    for (index, track) in tracks.iter().enumerate() {
        let (base, weight, cap) = column_base_and_weight(track, available);
        sizes[index] = base;
        weights[index] = weight;
        max_caps[index] = cap;
        if weight > 0.0 {
            weighted_base += base;
        } else if cap.is_none() {
            fixed += base;
        }
    }
    let gaps = gap * tracks.len().saturating_sub(1) as f32;
    let mut remaining = (available - fixed - weighted_base - gaps).max(0.0);

    // Grow fixed-max minmax tracks (e.g. minmax(0, 59.25rem)) up to their max.
    let capped_indices: Vec<usize> = (0..tracks.len())
        .filter(|&i| max_caps[i].is_some() && weights[i] == 0.0)
        .collect();
    for &i in &capped_indices {
        let cap = max_caps[i].unwrap();
        let want = (cap - sizes[i]).max(0.0);
        let take = want.min(remaining);
        sizes[i] += take;
        remaining -= take;
    }

    let total_weight: f32 = weights.iter().sum();
    if total_weight > 0.0 {
        for (i, weight) in weights.iter().enumerate() {
            if *weight > 0.0 {
                let mut add = remaining * weight / total_weight;
                if let Some(cap) = max_caps[i] {
                    add = add.min((cap - sizes[i]).max(0.0));
                }
                sizes[i] += add;
            }
        }
    }

    // If still overflowing, shrink capped tracks down to their min.
    let total: f32 = sizes.iter().sum::<f32>() + gaps;
    if total > available {
        let mut deficit = total - available;
        for &i in capped_indices.iter().rev() {
            if deficit <= 0.0 {
                break;
            }
            let (base, _, _) = column_base_and_weight(&tracks[i], available);
            let can_give = (sizes[i] - base).max(0.0);
            let give = can_give.min(deficit);
            sizes[i] -= give;
            deficit -= give;
        }
    }
    sizes
}

/// One item's resolved placement along both axes.
#[derive(Clone, Copy)]
struct GridItemPlacement {
    /// Definite row start and span.
    row: Option<(usize, usize)>,
    /// Definite column start and span.
    column: Option<(usize, usize)>,
    /// Span used when one axis is auto-placed.
    row_span: usize,
    column_span: usize,
}

/// Converts a CSS placement to a definite start index and span.
///
/// Negative line numbers count backwards from the last line, so `-1` is the
/// line after the last track. `allow_growth` lets row placements create
/// implicit rows; columns stay within the explicit column count.
fn resolve_grid_axis(
    placement: &GridPlacement,
    track_count: usize,
    allow_growth: bool,
) -> Option<(usize, usize)> {
    let line_index = |line: i32| -> Option<usize> {
        if line > 0 {
            Some((line - 1) as usize)
        } else {
            let index = track_count as i64 + 1 + i64::from(line);
            (index >= 0).then_some(index as usize)
        }
    };
    let (start, span) = match (
        placement.start.and_then(line_index),
        placement.end.and_then(line_index),
    ) {
        (Some(start), Some(end)) if end > start => (start, end - start),
        (Some(start), _) => (start, usize::from(placement.span.max(1))),
        (None, Some(end)) => {
            let span = usize::from(placement.span.max(1));
            (end.checked_sub(span)?, span)
        }
        (None, None) => return None,
    };
    if !allow_growth && start >= track_count {
        return None;
    }
    let span = if allow_growth {
        span
    } else {
        span.min(track_count.saturating_sub(start))
    };
    (span > 0).then_some((start, span))
}

/// Locates a named area in `grid-template-areas`.
///
/// Returns `(row_start, row_span, column_start, column_span)` when the name
/// forms a rectangle. A non-rectangular area is ignored.
fn resolve_grid_area(areas: &[Vec<Box<str>>], name: &str) -> Option<(usize, usize, usize, usize)> {
    let mut min_row = usize::MAX;
    let mut max_row = 0usize;
    let mut min_column = usize::MAX;
    let mut max_column = 0usize;
    let mut count = 0usize;
    for (row, cells) in areas.iter().enumerate() {
        for (column, cell) in cells.iter().enumerate() {
            if cell.as_ref() == name {
                count += 1;
                min_row = min_row.min(row);
                max_row = max_row.max(row);
                min_column = min_column.min(column);
                max_column = max_column.max(column);
            }
        }
    }
    if count == 0 {
        return None;
    }
    let row_span = max_row - min_row + 1;
    let column_span = max_column - min_column + 1;
    (row_span * column_span == count).then_some((min_row, row_span, min_column, column_span))
}

fn ensure_grid_rows(occupied: &mut Vec<Vec<bool>>, columns: usize, rows: usize) {
    while occupied.len() < rows {
        occupied.push(vec![false; columns]);
    }
}

fn grid_cells_free(
    occupied: &[Vec<bool>],
    row: usize,
    column: usize,
    rows: usize,
    columns: usize,
) -> bool {
    (row..row + rows).all(|r| {
        occupied
            .get(r)
            .is_none_or(|cells| (column..column + columns).all(|c| !cells[c]))
    })
}

fn occupy_grid_cells(
    occupied: &mut Vec<Vec<bool>>,
    row: usize,
    column: usize,
    rows: usize,
    columns: usize,
    grid_columns: usize,
) {
    ensure_grid_rows(occupied, grid_columns, row + rows);
    for cells in &mut occupied[row..row + rows] {
        for cell in &mut cells[column..column + columns] {
            *cell = true;
        }
    }
}

/// Finds the first row-major cell where an item of the given span fits.
fn first_free_grid_cell(
    occupied: &[Vec<bool>],
    columns: usize,
    row_span: usize,
    column_span: usize,
) -> (usize, usize) {
    let mut row = 0;
    loop {
        for column in 0..=columns.saturating_sub(column_span) {
            if grid_cells_free(occupied, row, column, row_span, column_span) {
                return (row, column);
            }
        }
        row += 1;
    }
}

/// Places definite items first, then items with one definite axis, then
/// auto-places the rest.
///
/// Row flow advances a cursor through the grid. Dense row flow instead scans
/// from the start for every auto item, backfilling holes left by larger items.
fn place_grid_items(
    items: &[GridItemPlacement],
    columns: usize,
    dense: bool,
) -> Vec<(usize, usize)> {
    let columns = columns.max(1);
    let mut occupied: Vec<Vec<bool>> = Vec::new();
    let mut positions = vec![None; items.len()];

    // Both axes definite.
    for (index, item) in items.iter().enumerate() {
        let (Some((row, row_span)), Some((column, column_span))) = (item.row, item.column) else {
            continue;
        };
        let column_span = column_span.min(columns - column).max(1);
        let row_span = row_span.max(1);
        occupy_grid_cells(&mut occupied, row, column, row_span, column_span, columns);
        positions[index] = Some((row, column));
    }

    // Definite row, auto column.
    for (index, item) in items.iter().enumerate() {
        let Some((row, row_span)) = item.row else {
            continue;
        };
        if item.column.is_some() {
            continue;
        }
        let column_span = item.column_span.max(1).min(columns);
        let mut column = 0;
        while column + column_span <= columns
            && !grid_cells_free(&occupied, row, column, row_span, column_span)
        {
            column += 1;
        }
        if column + column_span > columns {
            column = 0;
        }
        occupy_grid_cells(&mut occupied, row, column, row_span, column_span, columns);
        positions[index] = Some((row, column));
    }

    // Definite column, auto row.
    for (index, item) in items.iter().enumerate() {
        let Some((column, column_span)) = item.column else {
            continue;
        };
        if item.row.is_some() {
            continue;
        }
        let column_span = column_span.min(columns - column).max(1);
        let row_span = item.row_span.max(1);
        let mut row = 0;
        while !grid_cells_free(&occupied, row, column, row_span, column_span) {
            row += 1;
        }
        occupy_grid_cells(&mut occupied, row, column, row_span, column_span, columns);
        positions[index] = Some((row, column));
    }

    // Auto-placement in row-major order.
    let mut row = 0usize;
    let mut column = 0usize;
    for (index, item) in items.iter().enumerate() {
        if positions[index].is_some() {
            continue;
        }
        let row_span = item.row_span.max(1);
        let column_span = item.column_span.max(1).min(columns);
        if dense {
            let (slot_row, slot_column) =
                first_free_grid_cell(&occupied, columns, row_span, column_span);
            occupy_grid_cells(
                &mut occupied,
                slot_row,
                slot_column,
                row_span,
                column_span,
                columns,
            );
            positions[index] = Some((slot_row, slot_column));
            continue;
        }
        loop {
            if column + column_span > columns {
                column = 0;
                row += 1;
                continue;
            }
            if grid_cells_free(&occupied, row, column, row_span, column_span) {
                break;
            }
            column += 1;
            if column + column_span > columns {
                column = 0;
                row += 1;
            }
        }
        occupy_grid_cells(&mut occupied, row, column, row_span, column_span, columns);
        positions[index] = Some((row, column));
        column += column_span;
        if column >= columns {
            column = 0;
            row += 1;
        }
    }

    positions
        .into_iter()
        .map(|position| position.unwrap_or((0, 0)))
        .collect()
}

fn track_offsets(tracks: &[f32], gap: f32) -> Vec<f32> {
    let mut offsets = Vec::with_capacity(tracks.len());
    let mut position = 0.0;
    for &size in tracks {
        offsets.push(position);
        position += size + gap;
    }
    offsets
}

/// Distributes leftover inline space between grid columns.
///
/// Returns the offset before the first column and the effective gap between
/// columns. `fr` and `auto` columns already consume the free space, so this is
/// a no-op for most grids with flexible tracks.
fn grid_column_distribution(
    tracks: &[f32],
    available: f32,
    gap: f32,
    justify: JustifyContent,
) -> (f32, f32) {
    let count = tracks.len();
    if count == 0 {
        return (0.0, gap);
    }
    let used = tracks.iter().sum::<f32>() + gap * count.saturating_sub(1) as f32;
    let free = (available - used).max(0.0);
    match justify {
        JustifyContent::FlexStart => (0.0, gap),
        JustifyContent::FlexEnd => (free, gap),
        JustifyContent::Center => (free / 2.0, gap),
        JustifyContent::SpaceBetween => {
            if count > 1 {
                (0.0, gap + free / (count - 1) as f32)
            } else {
                (0.0, gap)
            }
        }
        JustifyContent::SpaceAround => {
            let extra = free / count as f32;
            (extra / 2.0, gap + extra)
        }
        JustifyContent::SpaceEvenly => {
            let extra = free / (count + 1) as f32;
            (extra, gap + extra)
        }
    }
}

/// Partitions flex items into lines along the main axis.
///
/// Wrapping only applies when the container has a definite main size, matching
/// CSS: a column container with an automatic height grows instead of wrapping.
fn partition_flex_lines(
    items: &[FlexItem],
    wrap: FlexWrap,
    is_row: bool,
    main_size: f32,
    main_size_definite: bool,
    main_gap: f32,
) -> Vec<Vec<usize>> {
    if items.is_empty() {
        return Vec::new();
    }
    if wrap == FlexWrap::NoWrap || !main_size_definite {
        return vec![(0..items.len()).collect()];
    }

    let mut lines = Vec::new();
    let mut line = Vec::new();
    let mut used = 0.0;
    for (index, item) in items.iter().enumerate() {
        let main = if is_row {
            item.outer_width
        } else {
            item.outer_height
        };
        let gap = if line.is_empty() { 0.0 } else { main_gap };
        if !line.is_empty() && used + gap + main > main_size + 0.01 {
            lines.push(std::mem::take(&mut line));
            used = 0.0;
        }
        let gap = if line.is_empty() { 0.0 } else { main_gap };
        line.push(index);
        used += gap + main;
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// Resolves the content height of a flex container.
///
/// Only absolute heights are definite for now; percentages have no definite
/// containing height and fall back to the line's cross size.
fn flex_container_height(style: &ComputedStyle, auto_height: f32, containing_width: f32) -> f32 {
    match style.height {
        Dimension::Px(value) => {
            let extra = if style.box_sizing == BoxSizing::BorderBox {
                UsedEdges::from_style(style, containing_width).vertical_extra()
            } else {
                0.0
            };
            (value - extra).max(0.0)
        }
        Dimension::Percent(_)
        | Dimension::Calc(_)
        | Dimension::Math { .. }
        | Dimension::Auto
        | Dimension::MinContent
        | Dimension::MaxContent => auto_height,
    }
}

/// Returns the main-axis start offset and the gap between items.
fn justify_offsets(justify: JustifyContent, free: f32, count: usize) -> (f32, f32) {
    match justify {
        JustifyContent::FlexStart => (0.0, 0.0),
        JustifyContent::FlexEnd => (free, 0.0),
        JustifyContent::Center => (free / 2.0, 0.0),
        JustifyContent::SpaceBetween => {
            if count > 1 {
                (0.0, free / (count - 1) as f32)
            } else {
                (0.0, 0.0)
            }
        }
        JustifyContent::SpaceAround => {
            if count == 0 {
                (0.0, 0.0)
            } else {
                let gap = free / count as f32;
                (gap / 2.0, gap)
            }
        }
        JustifyContent::SpaceEvenly => {
            if count == 0 {
                (0.0, 0.0)
            } else {
                let gap = free / (count + 1) as f32;
                (gap, gap)
            }
        }
    }
}

/// Resolves the content-box width of a non-replaced box.
///
/// `containing_width` is the percentage reference and the width used by
/// `min-width`/`max-width`; `available_width` is the space left after margins,
/// borders and padding; `auto_width` is the preferred width for `width: auto`.
fn resolve_content_width(
    style: &ComputedStyle,
    containing_width: f32,
    available_width: f32,
    auto_width: f32,
) -> f32 {
    let extra = {
        let edges = UsedEdges::from_style(style, containing_width);
        edges.horizontal_extra()
    };
    let width = match style.width.resolve(containing_width) {
        Some(value) => {
            let content = match style.box_sizing {
                BoxSizing::ContentBox => value.max(0.0),
                BoxSizing::BorderBox => (value - extra).max(0.0),
            };
            content.min(available_width)
        }
        None => auto_width.min(available_width).max(0.0),
    };
    clamp_width(style, width, containing_width, extra)
}

/// Collapses two adjoining vertical margins as CSS does: the largest positive
/// margin plus the smallest negative margin.
fn collapse_margins(first: f32, second: f32) -> f32 {
    first.max(second).max(0.0) + first.min(second).min(0.0)
}

/// Resolves the used content height once children have been laid out.
fn resolve_block_height(style: &ComputedStyle, auto_height: f32) -> f32 {
    let height = match style.height {
        Dimension::Px(value) => value,
        Dimension::Percent(_)
        | Dimension::Calc(_)
        | Dimension::Math { .. }
        | Dimension::Auto
        | Dimension::MinContent
        | Dimension::MaxContent => auto_height,
    };
    height.max(0.0)
}

/// Applies `max-height` then `min-height`, as CSS resolves the minimum last.
fn apply_height_limits(style: &ComputedStyle, height: f32, viewport_height: f32) -> f32 {
    let mut height = height.max(0.0);
    match style.max_height {
        MaxHeight::None => {}
        MaxHeight::Px(limit) => height = height.min(limit),
        MaxHeight::Vh(percent) => height = height.min(viewport_height * percent / 100.0),
    }
    match style.min_height {
        MinHeight::Auto => {}
        MinHeight::Px(limit) => height = height.max(limit),
        MinHeight::Vh(percent) => height = height.max(viewport_height * percent / 100.0),
    }
    height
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
struct PendingPositioned {
    id: BoxId,
    /// Static position where the outline would have been in flow.
    static_x: f32,
    static_y: f32,
}

#[derive(Clone, Copy, Debug)]
struct FloatExclusion {
    rect: Rect,
    side: FloatSide,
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

    fn is_out_of_flow(&self, box_id: BoxId) -> bool {
        self.boxes[box_id.index()].style.position.is_out_of_flow()
    }

    /// Returns the first in-flow child, skipping absolutely positioned ones.
    fn first_in_flow_child(&self, box_id: BoxId) -> Option<BoxId> {
        self.boxes[box_id.index()]
            .children
            .iter()
            .copied()
            .find(|child| {
                !self.is_out_of_flow(*child)
                    && self.boxes[child.index()].style.float == FloatSide::None
            })
    }

    /// Returns the last in-flow child, skipping absolutely positioned ones.
    fn last_in_flow_child(&self, box_id: BoxId) -> Option<BoxId> {
        self.boxes[box_id.index()]
            .children
            .iter()
            .rev()
            .copied()
            .find(|child| {
                !self.is_out_of_flow(*child)
                    && self.boxes[child.index()].style.float == FloatSide::None
            })
    }

    /// Returns whether a box establishes a new block formatting context, which
    /// prevents its margins from collapsing with its children's.
    fn establishes_formatting_context(&self, box_id: BoxId) -> bool {
        let b = &self.boxes[box_id.index()];
        b.style.position.is_out_of_flow()
            || !matches!(b.kind, BoxKind::Block | BoxKind::AnonymousBlock)
            || b.style.overflow != Overflow::Visible
            || b.style.overflow_x != Overflow::Visible
            || b.style.overflow_y != Overflow::Visible
    }

    /// Returns whether the box's top margin collapses with its first child's.
    fn collapses_top_with_first_child(&self, box_id: BoxId) -> bool {
        if Some(box_id) == self.root || self.establishes_formatting_context(box_id) {
            return false;
        }
        let b = &self.boxes[box_id.index()];
        if b.padding.top != 0.0 || b.border.top != 0.0 {
            return false;
        }
        // `padding`/`border` are only known once the box has been laid out;
        // fall back to the style before that.
        let edges = UsedEdges::from_style(&b.style, b.content.width);
        if edges.padding.top != 0.0 || edges.border.top != 0.0 {
            return false;
        }
        self.first_in_flow_child(box_id)
            .is_some_and(|child| self.boxes[child.index()].is_block())
    }

    /// Returns whether the box's bottom margin collapses with its last child's.
    fn collapses_bottom_with_last_child(&self, box_id: BoxId) -> bool {
        if Some(box_id) == self.root || self.establishes_formatting_context(box_id) {
            return false;
        }
        let b = &self.boxes[box_id.index()];
        if b.style.height != Dimension::Auto {
            return false;
        }
        if b.padding.bottom != 0.0 || b.border.bottom != 0.0 {
            return false;
        }
        let edges = UsedEdges::from_style(&b.style, b.content.width);
        if edges.padding.bottom != 0.0 || edges.border.bottom != 0.0 {
            return false;
        }
        self.last_in_flow_child(box_id)
            .is_some_and(|child| self.boxes[child.index()].is_block())
    }

    /// The margin actually applied above a box, including margins collapsed
    /// from its first-child chain.
    fn effective_top_margin(&self, box_id: BoxId) -> f32 {
        let own = self.boxes[box_id.index()].style.margin.top.px();
        if !self.collapses_top_with_first_child(box_id) {
            return own;
        }
        match self.first_in_flow_child(box_id) {
            Some(child) => collapse_margins(own, self.effective_top_margin(child)),
            None => own,
        }
    }

    /// The margin actually applied below a box, including margins collapsed
    /// from its last-child chain.
    fn effective_bottom_margin(&self, box_id: BoxId) -> f32 {
        let own = self.boxes[box_id.index()].style.margin.bottom.px();
        if !self.collapses_bottom_with_last_child(box_id) {
            return own;
        }
        match self.last_in_flow_child(box_id) {
            Some(child) => collapse_margins(own, self.effective_bottom_margin(child)),
            None => own,
        }
    }

    /// Returns whether a block's top and bottom margins collapse through it.
    ///
    /// This mirrors the CSS condition for a self-collapsing box: no border or
    /// padding, an auto (or zero) height and no content height.
    fn collapses_through_margins(&self, box_id: BoxId) -> bool {
        let b = &self.boxes[box_id.index()];
        matches!(b.kind, BoxKind::Block | BoxKind::AnonymousBlock)
            && b.padding == Edges::ZERO
            && b.border == Edges::ZERO
            && b.content.height == 0.0
            && match b.style.height {
                Dimension::Auto => true,
                Dimension::Px(height) => height == 0.0,
                _ => false,
            }
    }

    /// Records the parents of every box so positioned boxes can find their
    /// containing block.
    fn build_parent_map(&mut self) {
        let mut parents = vec![None; self.boxes.len()];
        let Some(root) = self.root else {
            self.parents = parents;
            return;
        };
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            for &child in &self.boxes[id.index()].children {
                parents[child.index()] = Some(id);
                stack.push(child);
            }
        }
        self.parents = parents;
    }

    /// Returns the containing block of an out-of-flow box.
    ///
    /// Absolute boxes resolve against the padding box of the nearest positioned
    /// ancestor, falling back to the initial containing block (the viewport).
    /// Fixed boxes always use the viewport.
    fn containing_block_for(&self, box_id: BoxId) -> Rect {
        if self.boxes[box_id.index()].style.position == Position::Fixed {
            return Rect {
                x: 0.0,
                y: 0.0,
                width: self.viewport_width,
                height: 0.0,
            };
        }
        let mut ancestor = self.parents[box_id.index()];
        while let Some(id) = ancestor {
            let b = &self.boxes[id.index()];
            if b.style.position.is_positioned() {
                return b.padding_box();
            }
            ancestor = self.parents[id.index()];
        }
        Rect {
            x: 0.0,
            y: 0.0,
            width: self.viewport_width,
            height: 0.0,
        }
    }

    /// Keeps out-of-flow children in the tree and queues them for layout.
    ///
    /// Their containing block depends on the final size of positioned
    /// ancestors, so they are laid out once the normal flow is complete.
    fn defer_out_of_flow_children(
        &mut self,
        parent: BoxId,
        children: Vec<BoxId>,
        static_x: f32,
        static_y: f32,
    ) {
        for child in children {
            self.boxes[parent.index()].children.push(child);
            self.pending.push(PendingPositioned {
                id: child,
                static_x,
                static_y,
            });
        }
    }

    /// Lays out positioned boxes, including any positioned descendants they
    /// introduce.
    fn flush_positioned(&mut self) {
        let mut index = 0;
        while index < self.pending.len() {
            let pending = self.pending[index];
            index += 1;
            let containing = self.containing_block_for(pending.id);
            self.layout_out_of_flow_box(pending.id, containing, pending.static_x, pending.static_y);
        }
    }

    fn layout_out_of_flow_box(
        &mut self,
        box_id: BoxId,
        containing: Rect,
        static_x: f32,
        static_y: f32,
    ) {
        self.layout_block(box_id, containing, static_y);
        let margin_box = self.boxes[box_id.index()].margin_box();
        let style = self.boxes[box_id.index()].style.clone();
        let target_x = match style.left.resolve(containing.width) {
            Some(left) => containing.x + left,
            None => match style.right.resolve(containing.width) {
                Some(right) => containing.x + containing.width - right - margin_box.width,
                None => static_x,
            },
        };
        let target_y = match style.top.resolve(containing.height.max(0.0)) {
            Some(top) => containing.y + top,
            None => match style.bottom.resolve(containing.height.max(0.0)) {
                Some(bottom) => containing.y + containing.height - bottom - margin_box.height,
                None => static_y,
            },
        };
        self.translate_subtree_by(box_id, target_x - margin_box.x, target_y - margin_box.y);
    }

    /// Applies the visual offsets of `position: relative` boxes.
    ///
    /// Relative offsets do not affect normal flow, so they run after layout.
    /// Translating an ancestor also moves its descendants, which is why each
    /// box only adds its own offset.
    fn apply_relative_offsets(&mut self) {
        if let Some(root) = self.root {
            self.apply_relative_offsets_recursive(root);
        }
    }

    fn apply_relative_offsets_recursive(&mut self, box_id: BoxId) {
        let style = self.boxes[box_id.index()].style.clone();
        if style.position == Position::Relative {
            let (reference_width, reference_height) = self.parents[box_id.index()]
                .map(|parent| {
                    let content = self.boxes[parent.index()].content;
                    (content.width, content.height)
                })
                .unwrap_or((self.viewport_width, 0.0));
            let dx = match style.left.resolve(reference_width) {
                Some(left) => left,
                None => match style.right.resolve(reference_width) {
                    Some(right) => -right,
                    None => 0.0,
                },
            };
            let dy = match style.top.resolve(reference_height) {
                Some(top) => top,
                None => match style.bottom.resolve(reference_height) {
                    Some(bottom) => -bottom,
                    None => 0.0,
                },
            };
            self.translate_subtree_by(box_id, dx, dy);
        }
        let children = self.boxes[box_id.index()].children.clone();
        for child in children {
            self.apply_relative_offsets_recursive(child);
        }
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
    /// supported in pixels, percentages, `fr` and `auto`, as are `repeat(n, …)`
    /// and `minmax(0, …)`. Items auto-place in row-major order and may span
    /// columns or rows. `gap`, `row-gap` and `column-gap` space the tracks.
    fn layout_grid_children(&mut self, box_id: BoxId) {
        let (style, mut children, content) = {
            let b = &self.boxes[box_id.index()];
            (b.style.clone(), b.children.clone(), b.content)
        };
        children.retain(|child| !self.is_collapsible_space(*child));
        let (children, out_of_flow): (Vec<BoxId>, Vec<BoxId>) = children
            .into_iter()
            .partition(|child| !self.is_out_of_flow(*child));

        let definite_height = match style.height {
            Dimension::Px(value) => {
                let extra = if style.box_sizing == BoxSizing::BorderBox {
                    UsedEdges::from_style(&style, content.width).vertical_extra()
                } else {
                    0.0
                };
                Some((value - extra).max(0.0))
            }
            _ => None,
        };
        let row_available = definite_height.unwrap_or(0.0);

        let area_rows = style.grid_template_areas.len();
        let area_columns = style
            .grid_template_areas
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or(0)
            .min(MAX_GENERATED_GRID_TRACKS);

        let mut column_tracks = expand_auto_repeat(
            &style.grid_template_columns,
            content.width,
            style.column_gap,
        );
        while column_tracks.len() < area_columns {
            column_tracks.push(TrackSize::Auto);
        }
        let row_tracks =
            expand_auto_repeat(&style.grid_template_rows, row_available, style.row_gap);
        let columns = resolve_grid_columns(&column_tracks, content.width, style.column_gap);
        let column_count = columns.len();
        let (column_offset, column_gap) = grid_column_distribution(
            &columns,
            content.width,
            style.column_gap,
            style.justify_content,
        );
        let mut column_offsets = track_offsets(&columns, column_gap);
        for offset in &mut column_offsets {
            *offset += column_offset;
        }

        let mut ordered = children.clone();
        ordered.sort_by_key(|id| self.boxes[id.index()].style.order);
        let template_rows = row_tracks.len().max(area_rows);
        let grid_areas = style.grid_template_areas.as_slice();
        let placements: Vec<GridItemPlacement> = ordered
            .iter()
            .map(|id| {
                let style = &self.boxes[id.index()].style;
                if let Some((row, row_span, column, column_span)) = style
                    .grid_area_name
                    .as_deref()
                    .and_then(|name| resolve_grid_area(grid_areas, name))
                {
                    let column_span = column_span.min(column_count.saturating_sub(column)).max(1);
                    return GridItemPlacement {
                        row: Some((row, row_span)),
                        column: Some((column, column_span)),
                        row_span,
                        column_span,
                    };
                }
                let column = GridPlacement {
                    start: style.grid_column_start,
                    end: style.grid_column_end,
                    span: style.grid_column_span,
                };
                let row = GridPlacement {
                    start: style.grid_row_start,
                    end: style.grid_row_end,
                    span: style.grid_row_span,
                };
                GridItemPlacement {
                    row: resolve_grid_axis(&row, template_rows, true),
                    column: resolve_grid_axis(&column, column_count, false),
                    row_span: usize::from(style.grid_row_span.max(1)),
                    column_span: usize::from(style.grid_column_span.max(1)),
                }
            })
            .collect();
        let positions = place_grid_items(
            &placements,
            column_count,
            style.grid_auto_flow == GridAutoFlow::RowDense,
        );
        let row_count = positions
            .iter()
            .zip(&placements)
            .map(|((row, _), placement)| {
                let span = placement
                    .row
                    .map(|(_, span)| span)
                    .unwrap_or(placement.row_span);
                row + span.max(1)
            })
            .max()
            .unwrap_or(0)
            .max(template_rows)
            .max(1);

        let mut items = Vec::with_capacity(ordered.len());
        for (index, &(row, column)) in positions.iter().enumerate() {
            let id = ordered[index];
            let row_span = placements[index]
                .row
                .map(|(_, span)| span)
                .unwrap_or(placements[index].row_span);
            let column_span = placements[index]
                .column
                .map(|(_, span)| span)
                .unwrap_or(placements[index].column_span);
            let row_span = row_span.min(row_count - row).max(1);
            let column_span = column_span.min(column_count - column).max(1);
            let cell_width = columns[column..column + column_span].iter().sum::<f32>()
                + column_gap * column_span.saturating_sub(1) as f32;
            let cell = Rect {
                x: content.x + column_offsets[column],
                y: content.y,
                width: cell_width,
                height: 0.0,
            };
            let outer_height = self.layout_grid_item(id, cell);
            let (auto_height, replaced, text, align, justify) = {
                let b = &self.boxes[id.index()];
                (
                    b.style.height == Dimension::Auto,
                    matches!(b.kind, BoxKind::Image(_)),
                    matches!(b.kind, BoxKind::Text(_)),
                    b.style.align_self.resolve(style.align_items),
                    b.style.justify_self.resolve(style.justify_items),
                )
            };
            items.push(GridItem {
                id,
                row,
                row_span,
                column,
                column_span,
                outer_height,
                auto_height,
                replaced,
                text,
                stretch: align == AlignItems::Stretch,
                justify,
            });
        }

        let mut row_heights = vec![0.0; row_count];
        let mut fr_weights = vec![0.0; row_count];
        let mut fr_bases = vec![0.0; row_count];
        for (index, track) in row_tracks.iter().enumerate() {
            let (base, weight) = row_base_and_fr(track, row_available);
            row_heights[index] = base;
            if weight > 0.0 {
                fr_weights[index] = weight;
                fr_bases[index] = base;
            }
        }

        for item in &items {
            let span = item.row_span.min(row_count - item.row).max(1);
            if span == 1 {
                row_heights[item.row] = row_heights[item.row].max(item.outer_height);
            } else {
                let required =
                    (item.outer_height - style.row_gap * span.saturating_sub(1) as f32).max(0.0);
                let current: f32 = row_heights[item.row..item.row + span].iter().sum();
                if current < required {
                    let share = (required - current) / span as f32;
                    for height in &mut row_heights[item.row..item.row + span] {
                        *height += share;
                    }
                }
            }
        }

        let row_gaps = style.row_gap * row_count.saturating_sub(1) as f32;
        if let Some(height) = definite_height {
            let fr_total: f32 = fr_weights.iter().sum();
            if fr_total > 0.0 {
                let non_fr: f32 = row_heights
                    .iter()
                    .zip(&fr_weights)
                    .filter(|(_, weight)| **weight == 0.0)
                    .map(|(height, _)| *height)
                    .sum();
                let fr_base_total: f32 = fr_bases.iter().sum();
                let remaining = (height - row_gaps - non_fr - fr_base_total).max(0.0);
                for ((row_height, weight), base) in
                    row_heights.iter_mut().zip(&fr_weights).zip(&fr_bases)
                {
                    if *weight > 0.0 {
                        *row_height = base + remaining * weight / fr_total;
                    }
                }
            }
        }

        let content_height =
            definite_height.unwrap_or_else(|| row_heights.iter().sum::<f32>() + row_gaps);
        let row_offsets = track_offsets(&row_heights, style.row_gap);
        for item in &items {
            self.translate_subtree_by(item.id, 0.0, row_offsets[item.row]);
            if item.stretch && item.auto_height && !item.replaced && !item.text {
                let cell_height = row_heights[item.row..item.row + item.row_span]
                    .iter()
                    .sum::<f32>()
                    + style.row_gap * item.row_span.saturating_sub(1) as f32;
                let b = &mut self.boxes[item.id.index()];
                let extra = b.padding.vertical() + b.border.vertical() + b.margin.vertical();
                b.content.height = b.content.height.max((cell_height - extra).max(0.0));
            }
            if item.justify != AlignItems::Stretch {
                let cell_width = columns[item.column..item.column + item.column_span]
                    .iter()
                    .sum::<f32>()
                    + column_gap * item.column_span.saturating_sub(1) as f32;
                let outer_width = self.boxes[item.id.index()].margin_box().width;
                let free = (cell_width - outer_width).max(0.0);
                let dx = match item.justify {
                    AlignItems::FlexStart | AlignItems::Stretch => 0.0,
                    AlignItems::Center => free / 2.0,
                    AlignItems::FlexEnd => free,
                };
                self.translate_subtree_by(item.id, dx, 0.0);
            }
        }

        let b = &mut self.boxes[box_id.index()];
        b.content.height = content_height.max(0.0);
        b.children = children;
        let (static_x, static_y) = (b.content.x, b.content.y);
        self.defer_out_of_flow_children(box_id, out_of_flow, static_x, static_y);
    }

    /// Lays out one grid item in its cell, returning its outer height.
    fn layout_grid_item(&mut self, id: BoxId, cell: Rect) -> f32 {
        let kind = self.boxes[id.index()].kind.clone();
        match kind {
            BoxKind::Text(_) => self.layout_grid_text(id, cell),
            BoxKind::Image(_) => self.layout_replaced(id, cell, cell.y, false),
            _ => {
                let top_margin = self.boxes[id.index()].style.margin.top.px();
                self.layout_block_box(id, cell, cell.y, top_margin);
            }
        }
        self.boxes[id.index()].margin_box().height
    }

    fn layout_grid_text(&mut self, id: BoxId, cell: Rect) {
        let style = self.boxes[id.index()].style.clone();
        let edges = UsedEdges::from_style(&style, cell.width);
        let preferred = self.preferred_content_width(id);
        let available = (cell.width - edges.horizontal()).max(0.0);
        let width = resolve_content_width(&style, cell.width, available, preferred);
        let line_height = used_line_height(&self.text, &style);
        let b = &mut self.boxes[id.index()];
        b.content = Rect {
            x: cell.x + edges.margin.left + edges.border.left + edges.padding.left,
            y: cell.y + edges.margin.top + edges.border.top + edges.padding.top,
            width,
            height: line_height,
        };
        b.padding = edges.padding;
        b.border = edges.border;
        b.margin = edges.margin;
    }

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

    /// The cells of every row in a table, expanding row groups in order.
    /// A cell directly under the table (or a group) forms its own row.
    fn table_grid_rows(&self, table_id: BoxId) -> Vec<Vec<BoxId>> {
        let mut rows = Vec::new();
        let push_row = |rows: &mut Vec<Vec<BoxId>>, row_id: BoxId| {
            let cells = self.boxes[row_id.index()]
                .children
                .iter()
                .copied()
                .filter(|&child| self.boxes[child.index()].is_table_cell())
                .collect();
            rows.push(cells);
        };
        for &child in &self.boxes[table_id.index()].children {
            let child_box = &self.boxes[child.index()];
            match child_box.kind {
                BoxKind::TableRowGroup => {
                    for &row in &child_box.children {
                        if self.is_collapsible_space(row) {
                            continue;
                        }
                        if self.boxes[row.index()].is_table_cell() {
                            rows.push(vec![row]);
                        } else {
                            push_row(&mut rows, row);
                        }
                    }
                }
                BoxKind::TableRow => push_row(&mut rows, child),
                BoxKind::TableCell => rows.push(vec![child]),
                _ => {}
            }
        }
        rows
    }

    /// Places each row's cells into grid columns, skipping slots occupied
    /// by row spans from above. Returns placements and the column count.
    fn table_placements(&self, rows: &[Vec<BoxId>]) -> (Vec<Vec<(BoxId, usize)>>, usize) {
        let mut occupied: HashSet<(usize, usize)> = HashSet::new();
        let mut placements = Vec::with_capacity(rows.len());
        let mut columns = 0usize;
        for (row, cells) in rows.iter().enumerate() {
            let mut placed = Vec::with_capacity(cells.len());
            let mut column = 0usize;
            for &cell in cells {
                while occupied.contains(&(row, column)) {
                    column += 1;
                }
                placed.push((cell, column));
                let cell_box = &self.boxes[cell.index()];
                let col_span = cell_box.col_span.max(1) as usize;
                let row_span = cell_box.row_span.max(1) as usize;
                for r in row..row + row_span {
                    for c in column..column + col_span {
                        occupied.insert((r, c));
                    }
                }
                column += col_span;
                columns = columns.max(column);
            }
            placements.push(placed);
        }
        (placements, columns)
    }

    fn table_cell_outer_width(&self, cell: BoxId, intrinsic: f32) -> f32 {
        let cell_box = &self.boxes[cell.index()];
        let extra = UsedEdges::from_style(&cell_box.style, 0.0).horizontal_extra();
        let specified = match cell_box.style.width {
            Dimension::Px(value) => {
                let w = if cell_box.style.box_sizing == BoxSizing::BorderBox {
                    value.max(0.0)
                } else {
                    (value + extra).max(0.0)
                };
                Some(w)
            }
            _ => None,
        };
        specified.unwrap_or(intrinsic + extra)
    }

    /// Min/max-content outer widths per column. Min-content is the floor that
    /// keeps unbreakable words/images from overflowing; max-content is the
    /// preferred width. Spanned cells distribute any deficit evenly.
    fn table_column_limits(
        &self,
        _rows: &[Vec<BoxId>],
        placements: &[Vec<(BoxId, usize)>],
        columns: usize,
    ) -> (Vec<f32>, Vec<f32>) {
        let mut min = vec![0.0f32; columns];
        let mut max = vec![0.0f32; columns];
        for placed in placements {
            for &(cell, column) in placed {
                let cell_box = &self.boxes[cell.index()];
                let min_outer =
                    self.table_cell_outer_width(cell, self.min_content_width(&cell_box.children));
                let max_outer =
                    self.table_cell_outer_width(cell, self.preferred_content_width(cell));
                let span = cell_box.col_span.max(1) as usize;
                if span == 1 {
                    if column < columns {
                        min[column] = min[column].max(min_outer);
                        max[column] = max[column].max(max_outer.max(min_outer));
                    }
                } else if column + span <= columns {
                    let min_sum: f32 = min[column..column + span].iter().sum();
                    if min_outer > min_sum {
                        let share = (min_outer - min_sum) / span as f32;
                        for slot in &mut min[column..column + span] {
                            *slot += share;
                        }
                    }
                    let max_sum: f32 = max[column..column + span].iter().sum();
                    if max_outer > max_sum {
                        let share = (max_outer - max_sum) / span as f32;
                        for slot in &mut max[column..column + span] {
                            *slot += share;
                        }
                    }
                    for i in column..column + span {
                        if max[i] < min[i] {
                            max[i] = min[i];
                        }
                    }
                }
            }
        }
        (min, max)
    }

    /// The table's preferred content width: the sum of its column max-content
    /// widths.
    fn table_preferred_width(&self, table_id: BoxId) -> f32 {
        let rows = self.table_grid_rows(table_id);
        let (placements, columns) = self.table_placements(&rows);
        let (_, max) = self.table_column_limits(&rows, &placements, columns);
        max.iter().sum()
    }

    /// Column widths for a definite table content width. When there is extra
    /// space, grow columns proportionally to their max-content widths. When
    /// space is short, shrink columns toward their min-content floors
    /// proportionally to the shrink room, so narrow columns don't get squeezed
    /// below unbreakable content.
    fn table_column_widths(
        &self,
        rows: &[Vec<BoxId>],
        placements: &[Vec<(BoxId, usize)>],
        columns: usize,
        available: f32,
    ) -> Vec<f32> {
        if columns == 0 {
            return Vec::new();
        }
        let (min, max) = self.table_column_limits(rows, placements, columns);
        let max_total: f32 = max.iter().sum();
        if max_total <= 0.0 {
            return vec![available / columns as f32; columns];
        }
        if available >= max_total {
            let scale = available / max_total;
            return max.iter().map(|w| w * scale).collect();
        }
        let min_total: f32 = min.iter().sum();
        if available <= min_total {
            // Not enough room even for min-content: keep min-content widths
            // (the table will overflow rather than breaking words arbitrarily).
            return min;
        }
        let mut widths = max.clone();
        let deficit = max_total - available;
        let room: Vec<f32> = max
            .iter()
            .zip(min.iter())
            .map(|(mx, mn)| (mx - mn).max(0.0))
            .collect();
        let room_total: f32 = room.iter().sum();
        if room_total <= 0.0 {
            return max;
        }
        for i in 0..columns {
            let take = deficit * (room[i] / room_total);
            widths[i] = (widths[i] - take).max(min[i]);
        }
        // Fix rounding drift.
        let mut diff = available - widths.iter().sum::<f32>();
        for i in 0..columns {
            if diff.abs() < 0.01 {
                break;
            }
            let can = if diff > 0.0 {
                (max[i] - widths[i]).max(0.0)
            } else {
                (widths[i] - min[i]).max(0.0)
            };
            let delta = if diff > 0.0 {
                diff.min(can)
            } else {
                diff.max(-can)
            };
            widths[i] += delta;
            diff -= delta;
        }
        widths
    }

    /// Lays out one cell at a definite outer width; returns its border-box
    /// height. Cell margins do not apply in table layout.
    fn layout_table_cell(&mut self, cell: BoxId, outer_x: f32, outer_w: f32, y: f32) -> f32 {
        let style = self.boxes[cell.index()].style.clone();
        let edges = UsedEdges::from_style(&style, outer_w);
        let content_width = (outer_w - edges.horizontal_extra()).max(0.0);
        {
            let b = &mut self.boxes[cell.index()];
            b.margin = Edges::ZERO;
            b.padding = edges.padding;
            b.border = edges.border;
            b.content.width = content_width;
            b.content.x = outer_x + edges.border.left + edges.padding.left;
            b.content.y = y + edges.border.top + edges.padding.top;
        }
        self.layout_block_children(cell);
        let b = &self.boxes[cell.index()];
        b.content.height + edges.vertical_extra()
    }

    /// Lays out a table row at `y`; returns its height. Cells with a row
    /// span are recorded in `spans` for height adjustment after all rows.
    #[allow(clippy::too_many_arguments)]
    fn layout_table_row(
        &mut self,
        row_id: BoxId,
        y: f32,
        content_x: f32,
        x_widths: &[f32],
        placed: &[(BoxId, usize)],
        row_index: usize,
        spans: &mut Vec<(BoxId, usize, usize, f32)>,
    ) -> f32 {
        let mut cells: Vec<(BoxId, f32)> = Vec::new();
        let mut row_height = 0.0f32;
        for &(cell, column) in placed {
            let col_span = self.boxes[cell.index()].col_span.max(1) as usize;
            if column + col_span > x_widths.len() {
                continue;
            }
            let outer_w: f32 = x_widths[column..column + col_span].iter().sum();
            let outer_x = content_x + x_widths[..column].iter().sum::<f32>();
            let height = self.layout_table_cell(cell, outer_x, outer_w, y);
            row_height = row_height.max(height);
            cells.push((cell, height));
        }
        let mut valign_shifts: Vec<(BoxId, f32)> = Vec::new();
        for (cell, _) in cells {
            let b = &mut self.boxes[cell.index()];
            let vertical_extra = b.padding.vertical() + b.border.vertical();
            if b.row_span > 1 {
                spans.push((cell, row_index, b.row_span as usize, vertical_extra));
            } else {
                let new_h = (row_height - vertical_extra).max(0.0);
                let old_h = b.content.height;
                b.content.height = new_h;
                let delta = match b.style.vertical_align {
                    nav_css::VerticalAlign::Middle => ((new_h - old_h) / 2.0).max(0.0),
                    nav_css::VerticalAlign::Bottom => (new_h - old_h).max(0.0),
                    _ => 0.0,
                };
                if delta > 0.0 {
                    valign_shifts.push((cell, delta));
                }
            }
        }
        for (cell, delta) in valign_shifts {
            let children = self.boxes[cell.index()].children.clone();
            for child in children {
                self.translate_subtree_by(child, 0.0, delta);
            }
        }
        let row_box = &mut self.boxes[row_id.index()];
        row_box.content = Rect {
            x: content_x,
            y,
            width: x_widths.iter().sum(),
            height: row_height,
        };
        row_height
    }

    /// Lays out a `display: table` box whose content width and position are
    /// already resolved: captions and other block children stack full-width,
    /// rows are laid into the precomputed columns and stretched to the
    /// tallest cell, and row-spanned cells grow over their rows afterwards.
    fn layout_table_children(&mut self, table_id: BoxId) {
        let (content_x, content_y, content_width, children) = {
            let b = &self.boxes[table_id.index()];
            (
                b.content.x,
                b.content.y,
                b.content.width,
                b.children.clone(),
            )
        };
        let rows = self.table_grid_rows(table_id);
        let (placements, columns) = self.table_placements(&rows);
        let widths = self.table_column_widths(&rows, &placements, columns, content_width);

        let mut cursor_y = content_y;
        let mut row_index = 0usize;
        let mut row_heights: Vec<f32> = Vec::new();
        let mut spans: Vec<(BoxId, usize, usize, f32)> = Vec::new();

        for child in children {
            let kind = self.boxes[child.index()].kind.clone();
            match kind {
                BoxKind::TableRowGroup => {
                    let group_y = cursor_y;
                    for row in self.boxes[child.index()].children.clone() {
                        if self.is_collapsible_space(row) {
                            continue;
                        }
                        if self.boxes[row.index()].is_table_cell() {
                            let height = self.layout_stray_cell(
                                row,
                                cursor_y,
                                content_x,
                                &widths,
                                &placements,
                                row_index,
                                &mut spans,
                            );
                            row_heights.push(height);
                            cursor_y += height;
                            row_index += 1;
                        } else {
                            let height = self.layout_table_row(
                                row,
                                cursor_y,
                                content_x,
                                &widths,
                                placements.get(row_index).map_or(&[], Vec::as_slice),
                                row_index,
                                &mut spans,
                            );
                            row_heights.push(height);
                            cursor_y += height;
                            row_index += 1;
                        }
                    }
                    let group = &mut self.boxes[child.index()];
                    group.content = Rect {
                        x: content_x,
                        y: group_y,
                        width: content_width,
                        height: cursor_y - group_y,
                    };
                }
                BoxKind::TableRow => {
                    let height = self.layout_table_row(
                        child,
                        cursor_y,
                        content_x,
                        &widths,
                        placements.get(row_index).map_or(&[], Vec::as_slice),
                        row_index,
                        &mut spans,
                    );
                    row_heights.push(height);
                    cursor_y += height;
                    row_index += 1;
                }
                BoxKind::TableCell => {
                    let height = self.layout_stray_cell(
                        child,
                        cursor_y,
                        content_x,
                        &widths,
                        &placements,
                        row_index,
                        &mut spans,
                    );
                    row_heights.push(height);
                    cursor_y += height;
                    row_index += 1;
                }
                _ => {
                    // Captions and any other block-level children stack
                    // full-width, in document order. Ignore formatting
                    // whitespace between rows/groups; real anonymous table
                    // object generation is not implemented yet.
                    if self.is_collapsible_space(child) {
                        continue;
                    }
                    let top_margin = self.boxes[child.index()].style.margin.top.px();
                    let containing = Rect {
                        x: content_x,
                        y: cursor_y,
                        width: content_width,
                        height: 0.0,
                    };
                    self.layout_block_with_margin(child, containing, cursor_y, top_margin);
                    let margin_box = self.boxes[child.index()].margin_box();
                    cursor_y = margin_box.y + margin_box.height;
                }
            }
        }

        for (cell, start, row_span, vertical_extra) in spans {
            let target: f32 = row_heights.iter().skip(start).take(row_span).sum::<f32>();
            let (delta, children) = {
                let b = &mut self.boxes[cell.index()];
                let new_h = (target - vertical_extra).max(0.0);
                let old_h = b.content.height;
                b.content.height = new_h;
                let delta = match b.style.vertical_align {
                    nav_css::VerticalAlign::Middle => ((new_h - old_h) / 2.0).max(0.0),
                    nav_css::VerticalAlign::Bottom => (new_h - old_h).max(0.0),
                    _ => 0.0,
                };
                (delta, b.children.clone())
            };
            if delta > 0.0 {
                for child in children {
                    self.translate_subtree_by(child, 0.0, delta);
                }
            }
        }

        let b = &mut self.boxes[table_id.index()];
        let auto_height = (cursor_y - b.content.y).max(0.0);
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
    }

    /// Lays out a cell that appears outside a row, at its placed column.
    #[allow(clippy::too_many_arguments)]
    fn layout_stray_cell(
        &mut self,
        cell: BoxId,
        y: f32,
        content_x: f32,
        widths: &[f32],
        placements: &[Vec<(BoxId, usize)>],
        row_index: usize,
        spans: &mut Vec<(BoxId, usize, usize, f32)>,
    ) -> f32 {
        let column = placements
            .get(row_index)
            .and_then(|placed| placed.first())
            .map_or(0, |&(_, column)| column);
        let col_span = self.boxes[cell.index()].col_span.max(1) as usize;
        let (outer_x, outer_w) = if column + col_span <= widths.len() {
            (
                content_x + widths[..column].iter().sum::<f32>(),
                widths[column..column + col_span].iter().sum(),
            )
        } else {
            (content_x, widths.iter().sum())
        };
        let height = self.layout_table_cell(cell, outer_x, outer_w, y);
        let b = &self.boxes[cell.index()];
        if b.row_span > 1 {
            spans.push((
                cell,
                row_index,
                b.row_span as usize,
                b.padding.vertical() + b.border.vertical(),
            ));
        }
        height
    }

    fn align_inline_run(
        &mut self,
        roots: &[BoxId],
        start_x: f32,
        max_width: f32,
        text_align: TextAlign,
    ) {
        if text_align == TextAlign::Left || max_width <= 0.0 {
            return;
        }

        let mut texts = Vec::new();
        for &root in roots {
            self.collect_text_boxes(root, &mut texts, true);
        }

        let line_key = |y: f32| (y * 100.0).round() as i64;
        let mut lines: HashMap<i64, (f32, f32)> = HashMap::new();
        for &id in &texts {
            let rect = self.boxes[id.index()].content;
            let line = lines
                .entry(line_key(rect.y))
                .or_insert((rect.x, rect.x + rect.width));
            line.0 = line.0.min(rect.x);
            line.1 = line.1.max(rect.x + rect.width);
        }

        let mut offsets = HashMap::new();
        for (&line, &(left, right)) in &lines {
            let offset = match text_align {
                TextAlign::Left => 0.0,
                TextAlign::Center => (2.0 * start_x + max_width - left - right) / 2.0,
                TextAlign::Right => start_x + max_width - right,
            };
            offsets.insert(line, offset);
        }

        for &id in &texts {
            let y = self.boxes[id.index()].content.y;
            if let Some(offset) = offsets.get(&line_key(y)) {
                self.boxes[id.index()].content.x += *offset;
            }
        }

        for &root in roots {
            self.align_inline_boxes(root, &offsets, &line_key);
        }
    }

    fn collect_text_boxes(&self, id: BoxId, out: &mut Vec<BoxId>, is_root: bool) {
        let layout_box = &self.boxes[id.index()];
        if layout_box.is_text() {
            out.push(id);
            return;
        }
        if !is_root && (layout_box.is_block() || layout_box.is_inline_block()) {
            return;
        }
        for &child in &layout_box.children {
            self.collect_text_boxes(child, out, false);
        }
    }

    fn align_inline_boxes(
        &mut self,
        id: BoxId,
        offsets: &HashMap<i64, f32>,
        line_key: &impl Fn(f32) -> i64,
    ) {
        match self.boxes[id.index()].kind {
            BoxKind::Inline => {}
            _ => return,
        }

        let children = self.boxes[id.index()].children.clone();
        for child in children {
            self.align_inline_boxes(child, offsets, line_key);
        }

        let Some(offset) = self.first_text_offset(id, offsets, line_key) else {
            return;
        };
        let (content_x, content_y, line_height, children) = {
            let b = &self.boxes[id.index()];
            (
                b.content.x + offset,
                b.content.y,
                b.line_height,
                b.children.clone(),
            )
        };
        let mut right = content_x;
        let mut bottom = content_y;
        for child in children {
            let child = &self.boxes[child.index()];
            right = right.max(child.content.x + child.content.width);
            bottom = bottom.max(child.content.y + child.content.height);
        }
        let b = &mut self.boxes[id.index()];
        b.content.x = content_x;
        b.content.width = (right - content_x).max(0.0);
        b.content.height = (bottom - content_y).max(line_height);
    }

    fn first_text_offset(
        &self,
        id: BoxId,
        offsets: &HashMap<i64, f32>,
        line_key: &impl Fn(f32) -> i64,
    ) -> Option<f32> {
        let layout_box = &self.boxes[id.index()];
        if layout_box.is_text() {
            return offsets.get(&line_key(layout_box.content.y)).copied();
        }
        if layout_box.is_block() {
            return None;
        }
        for &child in &layout_box.children {
            if let Some(offset) = self.first_text_offset(child, offsets, line_key) {
                return Some(offset);
            }
        }
        None
    }

    /// Tolerance for line-breaking width comparisons.
    ///
    /// Advancing token by token accumulates f32 rounding, so a line whose
    /// advances sum to exactly a max-content width can exceed it by a few
    /// ULPs and wrap spuriously.
    const LINE_BREAK_EPSILON: f32 = 0.01;

    fn layout_text_box(&mut self, box_id: BoxId, inline: &mut InlineLayout, out: &mut Vec<BoxId>) {
        let (text, style, node) = {
            let b = &self.boxes[box_id.index()];
            let text = match &b.kind {
                BoxKind::Text(text) => text.clone(),
                _ => return,
            };
            (text, b.style.clone(), b.node)
        };

        let text_engine = Arc::clone(&self.text);
        let text_style = text_style(&style);
        let space_advance = text_engine.advance(' ', text_style) + style.word_spacing;
        let word_spacing = style.word_spacing;
        let line_h = used_line_height(&text_engine, &style);
        inline.ensure_band_for(line_h);
        let wraps = !matches!(style.white_space, WhiteSpace::Nowrap | WhiteSpace::Pre);
        let break_all = wraps && matches!(style.overflow_wrap, nav_css::OverflowWrap::BreakAll);
        let preserve_newlines = matches!(
            style.white_space,
            WhiteSpace::Pre | WhiteSpace::PreWrap | WhiteSpace::PreLine
        );
        let preserve_spaces = matches!(style.white_space, WhiteSpace::Pre | WhiteSpace::PreWrap);
        let limit = if wraps { inline.limit() } else { f32::INFINITY };

        let mut current = String::new();
        let mut current_width = 0.0f32;
        let mut fragment_x = inline.x;
        let mut fragment_y = inline.y;
        let mut target = Some(box_id);

        macro_rules! flush {
            () => {
                if !current.is_empty() {
                    let target = target.take().unwrap_or_else(|| {
                        let line_height = used_line_height(&self.text, &style);
                        self.push(LayoutBox {
                            node,
                            kind: BoxKind::Text(String::new()),
                            style: style.clone(),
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
                        })
                    });
                    self.write_text_fragment(
                        target,
                        TextFragment {
                            text: std::mem::take(&mut current),
                            rect: Rect {
                                x: fragment_x,
                                y: fragment_y,
                                width: current_width,
                                height: line_h,
                            },
                        },
                        out,
                    );
                    inline.line_height = inline.line_height.max(line_h);
                }
            };
        }

        for token in tokenize_text(&text, preserve_spaces, preserve_newlines) {
            if preserve_newlines && token == "\n" {
                flush!();
                inline.x = inline.start_x;
                inline.y += inline.line_height.max(line_h);
                inline.line_height = line_h;
                inline.pending_space = false;
                fragment_x = inline.x;
                fragment_y = inline.y;
                continue;
            }

            if token.chars().all(is_collapsible_space) {
                if preserve_spaces {
                    // Emit spaces literally.
                    for ch in token.chars() {
                        let ch = if ch == '\t' { ' ' } else { ch };
                        let mut adv = text_engine.advance(ch, text_style);
                        if is_collapsible_space(ch) {
                            adv += word_spacing;
                        }
                        if wraps
                            && inline.x > inline.start_x
                            && inline.x + adv > limit + Self::LINE_BREAK_EPSILON
                        {
                            flush!();
                            if !inline.can_wrap() {
                                return;
                            }
                            inline.wrap();
                            fragment_x = inline.x;
                            fragment_y = inline.y;
                        }
                        if current.is_empty() {
                            fragment_x = inline.x;
                            fragment_y = inline.y;
                            current_width = 0.0;
                        }
                        current.push(ch);
                        current_width += adv;
                        inline.x += adv;
                        inline.line_height = inline.line_height.max(line_h);
                    }
                } else {
                    inline.pending_space = true;
                }
                continue;
            }

            let token_width = text_engine.text_width(&token, text_style);
            let space_width =
                if !preserve_spaces && inline.pending_space && inline.x > inline.start_x {
                    space_advance
                } else {
                    0.0
                };

            if wraps
                && inline.x > inline.start_x
                && inline.x + space_width + token_width > limit + Self::LINE_BREAK_EPSILON
            {
                flush!();
                if !inline.can_wrap() {
                    return;
                }
                inline.wrap();
            } else if space_width > 0.0 {
                if current.is_empty() {
                    fragment_x = inline.x;
                    fragment_y = inline.y;
                    current_width = 0.0;
                }
                current.push(' ');
                current_width += space_width;
                inline.x += space_width;
                inline.line_height = inline.line_height.max(line_h);
            }
            inline.pending_space = false;

            if wraps
                && inline.x > inline.start_x
                && inline.x + token_width > limit + Self::LINE_BREAK_EPSILON
            {
                flush!();
                if !inline.can_wrap() {
                    return;
                }
                inline.wrap();
            }

            // A word joined by non-breaking spaces must never be split, even
            // when it is wider than its container. Let it overflow instead.
            // `word-break: break-all` also breaks tokens that do not fit the
            // current line once we've moved to the start of a line.
            let unbreakable = token.chars().any(|ch| ch == '\u{a0}' || ch == '\u{202f}');
            let emergency_break = matches!(
                style.overflow_wrap,
                nav_css::OverflowWrap::Anywhere | nav_css::OverflowWrap::BreakWord
            );
            if wraps
                && !unbreakable
                && inline.max_width > 0.0
                && inline.x <= inline.start_x
                && (token_width > inline.max_width
                    || ((break_all || emergency_break)
                        && token_width > limit + Self::LINE_BREAK_EPSILON))
            {
                for ch in token.chars() {
                    let advance = text_engine.advance(ch, text_style);
                    if inline.x > inline.start_x
                        && inline.x + advance > limit + Self::LINE_BREAK_EPSILON
                        && !current.is_empty()
                    {
                        flush!();
                        if !inline.can_wrap() {
                            return;
                        }
                        inline.wrap();
                    }
                    if current.is_empty() {
                        fragment_x = inline.x;
                        fragment_y = inline.y;
                        current_width = 0.0;
                    }
                    current.push(ch);
                    current_width += advance;
                    inline.x += advance;
                    inline.line_height = inline.line_height.max(line_h);
                }
                continue;
            }

            if current.is_empty() {
                fragment_x = inline.x;
                fragment_y = inline.y;
                current_width = 0.0;
            }
            current.push_str(&token);
            current_width += token_width;
            inline.x += token_width;
            inline.line_height = inline.line_height.max(line_h);
        }

        flush!();
    }

    fn write_text_fragment(&mut self, target: BoxId, fragment: TextFragment, out: &mut Vec<BoxId>) {
        let b = &mut self.boxes[target.index()];
        b.kind = BoxKind::Text(fragment.text);
        b.content = fragment.rect;
        b.padding = Edges::ZERO;
        b.border = Edges::ZERO;
        b.margin = Edges::ZERO;
        b.children.clear();
        out.push(target);
    }

    fn layout_inline_child(
        &mut self,
        box_id: BoxId,
        inline: &mut InlineLayout,
        out: &mut Vec<BoxId>,
    ) {
        match self.boxes[box_id.index()].kind.clone() {
            BoxKind::Text(_) => self.layout_text_box(box_id, inline, out),
            BoxKind::LineBreak => {
                let line_h = self.boxes[box_id.index()].line_height;
                if inline.line_height <= 0.0 {
                    inline.line_height = line_h;
                }
                inline.wrap();
                out.push(box_id);
            }
            BoxKind::Inline | BoxKind::AnonymousBlock => {
                self.layout_inline_box(box_id, inline, out);
            }
            BoxKind::InlineBlock => {
                self.layout_inline_block(box_id, inline, out);
            }
            // Table boxes in an inline context (inline-table, or stray
            // rows/cells) are laid out atomically like inline-blocks; the
            // table container itself redirects to table layout inside.
            BoxKind::Table | BoxKind::TableRow | BoxKind::TableRowGroup | BoxKind::TableCell => {
                self.layout_inline_block(box_id, inline, out);
            }
            BoxKind::Flex | BoxKind::Grid
                if self.boxes[box_id.index()].is_inline_level_container() =>
            {
                self.layout_inline_block(box_id, inline, out);
            }
            BoxKind::Image(_) => {
                let containing = Rect {
                    x: inline.start_x,
                    y: inline.y,
                    width: inline.max_width.max(0.0),
                    height: 0.0,
                };
                self.layout_replaced(box_id, containing, inline.y, true);
                let margin_box = self.boxes[box_id.index()].margin_box();
                if inline.x > inline.start_x && margin_box.x + margin_box.width > inline.limit() {
                    inline.wrap();
                    let containing = Rect {
                        x: inline.start_x,
                        y: inline.y,
                        width: inline.max_width.max(0.0),
                        height: 0.0,
                    };
                    self.layout_replaced(box_id, containing, inline.y, true);
                }
                let margin_box = self.boxes[box_id.index()].margin_box();
                // A replaced inline sits on the baseline with its bottom
                // margin edge, so the line also reserves the font's descent
                // below it. This is what gives a header logo its leading.
                let descent = self
                    .text
                    .line_metrics(text_style(&self.boxes[box_id.index()].style))
                    .descent
                    .ceil();
                // Place image at the current inline cursor.
                let dx = inline.x - margin_box.x;
                let dy = inline.y - margin_box.y;
                let b = &mut self.boxes[box_id.index()];
                b.content.x += dx;
                b.content.y += dy;
                let margin_box = b.margin_box();
                inline.x = margin_box.x + margin_box.width;
                inline.line_height = inline.line_height.max(margin_box.height + descent);
                inline.pending_space = false;
                out.push(box_id);
            }
            BoxKind::Block | BoxKind::Flex | BoxKind::Grid if self.is_out_of_flow(box_id) => {
                self.pending.push(PendingPositioned {
                    id: box_id,
                    static_x: inline.start_x,
                    static_y: inline.y,
                });
                out.push(box_id);
            }
            BoxKind::Block | BoxKind::Flex | BoxKind::Grid => {
                // A block inside an inline context starts on its own line and
                // uses the containing block's width, not the inline cursor.
                if inline.x > inline.start_x || inline.line_height > 0.0 {
                    inline.wrap();
                }
                let containing = Rect {
                    x: inline.start_x,
                    y: inline.y,
                    width: inline.max_width.max(0.0),
                    height: 0.0,
                };
                self.layout_block(box_id, containing, inline.y);
                let margin_box = self.boxes[box_id.index()].margin_box();
                inline.x = inline.start_x;
                inline.y = margin_box.y + margin_box.height;
                inline.line_height = 0.0;
                inline.pending_space = false;
                out.push(box_id);
            }
        }
    }

    fn layout_inline_box(
        &mut self,
        box_id: BoxId,
        inline: &mut InlineLayout,
        out: &mut Vec<BoxId>,
    ) {
        let (style, children) = {
            let b = &self.boxes[box_id.index()];
            (b.style.clone(), b.children.clone())
        };
        let edges = UsedEdges::from_style(&style, inline.max_width);

        let left = edges.margin.left + edges.border.left + edges.padding.left;
        if inline.x > inline.start_x && inline.x + left > inline.limit() {
            inline.wrap();
        }
        inline.x += left;

        let content_x = inline.x;
        let content_y = inline.y;
        let mut laid_out = Vec::new();
        for child in children {
            self.layout_inline_child(child, inline, &mut laid_out);
        }

        let mut right = content_x;
        let mut bottom = content_y;
        for &child in &laid_out {
            let b = &self.boxes[child.index()];
            right = right.max(b.content.x + b.content.width);
            bottom = bottom.max(b.content.y + b.content.height);
        }
        // An empty inline with zero margins, padding and borders does not
        // generate a line box: it must not contribute its font metrics to the
        // line height. Empty custom elements and `<style>`-like hosts are
        // common in real pages and used to add a stray line above content.
        let has_extras = edges.padding != Edges::ZERO
            || edges.border != Edges::ZERO
            || edges.margin != Edges::ZERO;
        let min_height = used_line_height(&self.text, &style);
        if laid_out.is_empty() && has_extras {
            inline.line_height = inline.line_height.max(min_height);
        }
        let content_height = if laid_out.is_empty() && !has_extras {
            0.0
        } else {
            (bottom - content_y).max(min_height)
        };

        let b = &mut self.boxes[box_id.index()];
        b.children = laid_out;
        b.content = Rect {
            x: content_x,
            y: content_y,
            width: (right - content_x).max(0.0),
            height: content_height,
        };
        b.padding = edges.padding;
        b.border = edges.border;
        b.margin = edges.margin;

        inline.x += edges.padding.right + edges.border.right + edges.margin.right;
        out.push(box_id);
    }

    /// Lays out an inline-level block container (`display: inline-block`).
    ///
    /// The box participates in the surrounding inline formatting context but
    /// its children are laid out as a block container at the box's own width.
    /// An automatic width uses a shrink-to-fit approximation based on the
    /// max-content width of the contents, capped by the available width.
    fn layout_inline_block(
        &mut self,
        box_id: BoxId,
        inline: &mut InlineLayout,
        out: &mut Vec<BoxId>,
    ) {
        let (style, children) = {
            let b = &self.boxes[box_id.index()];
            (b.style.clone(), b.children.clone())
        };
        let edges = UsedEdges::from_style(&style, inline.max_width.max(0.0));
        let containing_width = inline.max_width.max(0.0);
        let content_available = (containing_width - edges.horizontal_extra()).max(0.0);
        let preferred = match style.width {
            Dimension::MinContent => self.min_content_width(&children),
            _ => self.max_content_width(&children),
        };

        let width = match style.width {
            Dimension::MinContent | Dimension::MaxContent => clamp_width(
                &style,
                preferred.min(content_available).max(0.0),
                containing_width,
                edges.horizontal_extra(),
            ),
            _ => resolve_content_width(&style, containing_width, content_available, preferred),
        };

        let outer = width + edges.horizontal();
        if inline.x > inline.start_x && inline.x + outer > inline.limit() {
            inline.wrap();
        }

        {
            let b = &mut self.boxes[box_id.index()];
            b.content = Rect {
                x: inline.x + edges.margin.left + edges.border.left + edges.padding.left,
                y: inline.y + edges.margin.top + edges.border.top + edges.padding.top,
                width,
                height: 0.0,
            };
            b.padding = edges.padding;
            b.border = edges.border;
            b.margin = edges.margin;
            b.children = children;
        }

        self.layout_block_children(box_id);

        let margin_box = self.boxes[box_id.index()].margin_box();
        inline.x = margin_box.x + margin_box.width;
        inline.line_height = inline.line_height.max(margin_box.height);
        inline.pending_space = false;
        out.push(box_id);
    }

    /// Estimates the max-content width of a list of boxes without mutating the
    /// layout tree. Used by `inline-block` shrink-to-fit sizing.
    /// Estimates the min-content width of a list of boxes without mutating the
    /// layout tree. This is a conservative approximation: text is broken at
    /// collapsible whitespace boundaries, and atomic boxes keep their width.
    fn min_content_width(&self, children: &[BoxId]) -> f32 {
        let first = children
            .iter()
            .position(|id| !self.is_collapsible_space(*id));
        let last = children
            .iter()
            .rposition(|id| !self.is_collapsible_space(*id));
        let (Some(first), Some(last)) = (first, last) else {
            return 0.0;
        };
        let mut max_width = 0.0f32;
        let mut line = 0.0f32;
        for &child in &children[first..=last] {
            let b = &self.boxes[child.index()];
            let extras = UsedEdges::from_style(&b.style, 0.0).horizontal();
            match &b.kind {
                BoxKind::Text(text) => {
                    let style = text_style(&b.style);
                    let mut token = String::new();
                    let flush = |token: &mut String, line: &mut f32, max_width: &mut f32| {
                        if token.is_empty() {
                            return;
                        }
                        *line += self.text.text_width(token, style);
                        *max_width = max_width.max(*line);
                        token.clear();
                    };
                    for ch in text.chars() {
                        if ch.is_whitespace() {
                            flush(&mut token, &mut line, &mut max_width);
                            // whitespace allows a break: start a new potential line
                            line = 0.0;
                        } else {
                            token.push(ch);
                        }
                    }
                    flush(&mut token, &mut line, &mut max_width);
                }
                BoxKind::LineBreak => {
                    max_width = max_width.max(line);
                    line = 0.0;
                }
                BoxKind::Image(image) => {
                    let intrinsic = image.width as f32;
                    let width = match b.style.width {
                        Dimension::Px(value) => value,
                        _ => intrinsic,
                    };
                    line += width + extras;
                    max_width = max_width.max(line);
                }
                BoxKind::Block | BoxKind::Grid => {
                    let inner = match b.style.width {
                        Dimension::Px(value) => value,
                        Dimension::MinContent => self.min_content_width(&b.children),
                        Dimension::MaxContent => self.max_content_width(&b.children),
                        _ => self.min_content_width(&b.children),
                    };
                    max_width = max_width.max(inner + extras);
                    line = 0.0;
                }
                BoxKind::Table => {
                    let inner = self.table_preferred_width(child);
                    max_width = max_width.max(inner + extras);
                    line = 0.0;
                }
                BoxKind::Flex => {
                    let inner = self.flex_max_content_width(&b.style, &b.children);
                    max_width = max_width.max(inner + extras);
                    line = 0.0;
                }
                BoxKind::Inline | BoxKind::AnonymousBlock | BoxKind::InlineBlock => {
                    let inner = match b.style.width {
                        Dimension::Px(value) => value,
                        Dimension::MaxContent => self.max_content_width(&b.children),
                        Dimension::MinContent => self.min_content_width(&b.children),
                        _ => self.min_content_width(&b.children),
                    };
                    line += inner + extras;
                    max_width = max_width.max(line);
                }
                BoxKind::TableRow | BoxKind::TableRowGroup | BoxKind::TableCell => {
                    let inner = match b.style.width {
                        Dimension::Px(value) => value,
                        Dimension::MaxContent => self.max_content_width(&b.children),
                        Dimension::MinContent => self.min_content_width(&b.children),
                        _ => self.min_content_width(&b.children),
                    };
                    line += inner + extras;
                    max_width = max_width.max(line);
                }
            }
        }
        max_width.max(line)
    }

    fn max_content_width(&self, children: &[BoxId]) -> f32 {
        // Collapsible whitespace at the edges of a line contributes no width.
        // Without this, an inline image followed by a newline in the markup
        // would reserve a trailing space and widen its container.
        let first = children
            .iter()
            .position(|id| !self.is_collapsible_space(*id));
        let last = children
            .iter()
            .rposition(|id| !self.is_collapsible_space(*id));
        let (Some(first), Some(last)) = (first, last) else {
            return 0.0;
        };
        let mut max_line = 0.0f32;
        let mut line = 0.0f32;
        for &child in &children[first..=last] {
            let b = &self.boxes[child.index()];
            let extras = UsedEdges::from_style(&b.style, 0.0).horizontal();
            match &b.kind {
                BoxKind::Text(text) => {
                    line += self.text.text_width(text, text_style(&b.style));
                }
                BoxKind::LineBreak => {
                    max_line = max_line.max(line);
                    line = 0.0;
                }
                BoxKind::Image(image) => {
                    let intrinsic = image.width as f32;
                    let width = match b.style.width {
                        Dimension::Px(value) => value,
                        _ => intrinsic,
                    };
                    line += width + extras;
                }
                BoxKind::Block => {
                    let inner = match b.style.width {
                        Dimension::Px(value) => value,
                        Dimension::MinContent => self.min_content_width(&b.children),
                        _ => self.max_content_width(&b.children),
                    };
                    max_line = max_line.max(inner + extras);
                }
                BoxKind::Grid => {
                    let inner = match b.style.width {
                        Dimension::Px(value) => value,
                        Dimension::MinContent => self.min_content_width(&b.children),
                        _ => self.max_content_width(&b.children),
                    };
                    max_line = max_line.max(inner + extras);
                }
                BoxKind::Table => {
                    let inner = self.table_preferred_width(child);
                    max_line = max_line.max(inner + extras);
                }
                BoxKind::Flex => {
                    let inner = self.flex_max_content_width(&b.style, &b.children);
                    max_line = max_line.max(inner + extras);
                }
                BoxKind::Inline | BoxKind::AnonymousBlock | BoxKind::InlineBlock => {
                    let inner = match b.style.width {
                        Dimension::Px(value) => value,
                        Dimension::MinContent => self.min_content_width(&b.children),
                        _ => self.max_content_width(&b.children),
                    };
                    line += inner + extras;
                }
                BoxKind::TableRow | BoxKind::TableRowGroup | BoxKind::TableCell => {
                    let inner = match b.style.width {
                        Dimension::Px(value) => value,
                        Dimension::MinContent => self.min_content_width(&b.children),
                        _ => self.max_content_width(&b.children),
                    };
                    line += inner + extras;
                }
            }
        }
        max_line.max(line)
    }

    fn layout_replaced(&mut self, box_id: BoxId, containing: Rect, y: f32, inline: bool) {
        let (style, intrinsic_w, intrinsic_h) = {
            let b = &self.boxes[box_id.index()];
            let (w, h) = match &b.kind {
                BoxKind::Image(image) => (image.width as f32, image.height as f32),
                _ => (0.0, 0.0),
            };
            (b.style.clone(), w.max(1.0), h.max(1.0))
        };
        let edges = UsedEdges::from_style(&style, containing.width);
        let extra_h = edges.horizontal_extra();
        let extra_v = edges.vertical_extra();
        let available = (containing.width - edges.margin.horizontal()).max(0.0);
        let content_available = (available - extra_h).max(0.0);
        let specified_w = style.width.resolve(containing.width);
        // Percentage heights are resolved against an indefinite containing
        // height in the current layout, so replaced boxes treat them as auto
        // and keep their intrinsic ratio instead of collapsing to zero.
        let specified_h = match style.height {
            Dimension::Percent(_) | Dimension::Calc(_) | Dimension::Math { .. } => None,
            _ => style.height.resolve(containing.height),
        };
        let mut width = match specified_w {
            Some(value) => match style.box_sizing {
                BoxSizing::ContentBox => value.max(0.0),
                BoxSizing::BorderBox => (value - extra_h).max(0.0),
            },
            None => {
                if inline {
                    intrinsic_w
                } else {
                    intrinsic_w.min(content_available).max(0.0)
                }
            }
        };
        // The preferred ratio drives whichever size is automatic: an
        // explicit `aspect-ratio`, or the natural ratio by default.
        let (ratio_w, ratio_h) = style.aspect_ratio.unwrap_or((intrinsic_w, intrinsic_h));
        let mut height = match specified_h {
            Some(value) => match style.box_sizing {
                BoxSizing::ContentBox => value.max(0.0),
                BoxSizing::BorderBox => (value - extra_v).max(0.0),
            },
            None => ratio_h * (width / ratio_w),
        };
        if specified_w.is_none() && specified_h.is_some() {
            width = ratio_w * (height / ratio_h);
            if !inline {
                width = width.min(content_available);
                height = ratio_h * (width / ratio_w);
            }
        }

        width = clamp_width(&style, width, containing.width, extra_h);
        if specified_h.is_none() {
            height = ratio_h * (width / ratio_w);
        }
        let max_height = match style.max_height {
            MaxHeight::None => None,
            MaxHeight::Px(value) => Some(value),
            MaxHeight::Vh(percent) => Some(self.viewport_height * percent / 100.0),
        };
        if let Some(max_height) = max_height.filter(|limit| height > *limit && height > 0.0) {
            let scale = max_height / height;
            width *= scale;
            height = max_height;
        }

        let b = &mut self.boxes[box_id.index()];
        b.content.width = width.max(0.0);
        b.content.height = height.max(0.0);
        b.padding = edges.padding;
        b.border = edges.border;
        b.margin = edges.margin;
        b.content.x = containing.x + edges.margin.left + edges.border.left + edges.padding.left;
        b.content.y = y + edges.margin.top + edges.border.top + edges.padding.top;
    }
}

/// A run of text written into one layout box.
struct TextFragment {
    text: String,
    rect: Rect,
}

/// Cursor shared by every box in one inline formatting context.
struct InlineLayout {
    base_x: f32,
    base_width: f32,
    start_x: f32,
    max_width: f32,
    x: f32,
    y: f32,
    line_height: f32,
    /// Number of the line currently being filled (zero-based).
    line_index: usize,
    /// Maximum number of lines that may be laid out, from `line-clamp`.
    max_lines: Option<usize>,
    /// A collapsed space waiting for the next non-space token.
    pending_space: bool,
    exclusions: Vec<FloatExclusion>,
    /// Height assumed for the current line when testing float overlap;
    /// starts at 1 and grows to the tallest line seen so far.
    band_height: f32,
}

impl InlineLayout {
    fn new(
        start_x: f32,
        start_y: f32,
        max_width: f32,
        max_lines: Option<usize>,
        exclusions: Vec<FloatExclusion>,
        first_line_indent: f32,
    ) -> Self {
        let mut inline = Self {
            base_x: start_x,
            base_width: max_width,
            start_x,
            max_width,
            x: start_x,
            y: start_y,
            line_height: 0.0,
            line_index: 0,
            max_lines,
            pending_space: false,
            exclusions,
            band_height: 1.0,
        };
        inline.update_band();
        if first_line_indent != 0.0 {
            let limit = inline.limit();
            inline.x = (inline.x + first_line_indent).clamp(inline.start_x, limit);
        }
        inline
    }

    /// Returns whether another line box may be started.
    fn can_wrap(&self) -> bool {
        self.max_lines
            .is_none_or(|max| max > 0 && self.line_index + 1 < max)
    }

    fn update_band(&mut self) {
        let mut left = self.base_x;
        let mut right = self.base_x + self.base_width;
        let band_height = self.band_height.max(self.line_height).max(1.0);
        for float in &self.exclusions {
            let float_bottom = float.rect.y + float.rect.height;
            if float.rect.y >= self.y + band_height || float_bottom <= self.y {
                continue;
            }
            // Any float overlapping the band narrows it, wherever its far
            // edge sits relative to the band edges (edge alignment is not
            // required, and rounding must not discard the float).
            match float.side {
                FloatSide::Left => {
                    let float_right = float.rect.x + float.rect.width;
                    if float_right > left && float.rect.x < right {
                        left = float_right.min(right);
                    }
                }
                FloatSide::Right if float.rect.x < right => {
                    right = float.rect.x.max(left);
                }
                _ => {}
            }
        }
        self.start_x = left;
        self.max_width = (right - left).max(0.0);
        self.x = self.x.max(self.start_x);
    }

    /// Widens the band estimate to `line_height` and recomputes the band,
    /// so a float starting below the previous estimate but within this
    /// line's height is honoured from the first box of the line on.
    fn ensure_band_for(&mut self, line_height: f32) {
        if line_height > self.band_height {
            self.band_height = line_height;
            self.update_band();
        }
    }

    fn limit(&self) -> f32 {
        if self.max_width <= 0.0 {
            f32::INFINITY
        } else {
            self.start_x + self.max_width
        }
    }

    fn wrap(&mut self) {
        if !self.can_wrap() {
            return;
        }
        if self.line_height > 0.0 {
            self.y += self.line_height;
            // Keep the finished line's height as the next line's band
            // estimate, so floats are tested against a realistic height.
            self.band_height = self.line_height;
        }
        self.line_index += 1;
        self.line_height = 0.0;
        self.pending_space = false;
        self.update_band();
        while self.max_width <= 0.0 {
            let next_bottom = self
                .exclusions
                .iter()
                .map(|float| float.rect.y + float.rect.height)
                .filter(|bottom| *bottom > self.y)
                .min_by(f32::total_cmp);
            let Some(next_bottom) = next_bottom else {
                break;
            };
            self.y = next_bottom;
            self.update_band();
        }
        self.x = self.start_x;
    }

    fn end_y(&self) -> f32 {
        self.y + self.line_height
    }
}

/// Returns whether `ch` is collapsible CSS whitespace.
///
/// Non-breaking spaces (U+00A0) and narrow no-break spaces (U+202F) are
/// whitespace for Unicode, but CSS neither collapses them nor breaks lines on
/// them. Treating them as ordinary spaces used to split labels like
/// `15\u{a0}k\u{a0}vues` across lines.
fn is_collapsible_space(ch: char) -> bool {
    ch.is_whitespace() && ch != '\u{a0}' && ch != '\u{202f}'
}

/// Normalizes text for layout according to white-space mode.
fn normalize_text(text: &str, white_space: WhiteSpace) -> String {
    let preserve_newlines = matches!(
        white_space,
        WhiteSpace::Pre | WhiteSpace::PreWrap | WhiteSpace::PreLine
    );
    let preserve_spaces = matches!(white_space, WhiteSpace::Pre | WhiteSpace::PreWrap);
    let mut normalized = String::new();
    let mut in_space = false;
    for ch in text.chars() {
        if preserve_newlines && ch == '\n' {
            // Trim a collapsible space immediately before a preserved newline in pre-line.
            if !preserve_spaces && in_space && normalized.ends_with(' ') {
                normalized.pop();
            }
            in_space = false;
            normalized.push('\n');
            continue;
        }
        let collapsible = is_collapsible_space(ch);
        if collapsible && !preserve_spaces {
            if !in_space {
                normalized.push(' ');
                in_space = true;
            }
        } else {
            normalized.push(if preserve_spaces && ch == '\t' {
                ' '
            } else {
                ch
            });
            in_space = false;
        }
    }
    normalized
}

/// Applies the CSS `text-transform` value to a text run.
fn transform_text(text: &str, transform: TextTransform) -> String {
    match transform {
        TextTransform::None => text.to_owned(),
        TextTransform::Uppercase => text.to_uppercase(),
        TextTransform::Lowercase => text.to_lowercase(),
        TextTransform::Capitalize => {
            let mut transformed = String::with_capacity(text.len());
            let mut at_word_start = true;
            for ch in text.chars() {
                if at_word_start {
                    transformed.extend(ch.to_uppercase());
                    at_word_start = false;
                } else {
                    transformed.push(ch);
                }
                if is_collapsible_space(ch) {
                    at_word_start = true;
                }
            }
            transformed
        }
    }
}

fn tokenize_text(text: &str, preserve_spaces: bool, preserve_newlines: bool) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut current_kind: Option<u8> = None; // 0=space,1=word,2=newline
    for ch in text.chars() {
        let kind = if preserve_newlines && ch == '\n' {
            2
        } else if is_collapsible_space(ch) {
            0
        } else {
            1
        };
        if preserve_newlines && kind == 2 {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            tokens.push("\n".to_owned());
            current_kind = None;
            continue;
        }
        let same = match current_kind {
            Some(k) if k == kind => true,
            Some(_) => false,
            None => false,
        };
        if same {
            current.push(ch);
        } else {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            current.push(ch);
            current_kind = Some(kind);
        }
        let _ = preserve_spaces;
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// Returns whether `node` is an HTML `<br>` element.
fn form_control_for(document: &Document, node: NodeId) -> Option<FormControl> {
    let Some(NodeData::Element(element)) = document.node(node).map(|node| node.data()) else {
        return None;
    };
    if !element.name().eq_ignore_ascii_case("input") {
        return None;
    }
    let kind = element
        .attribute("type")
        .unwrap_or("text")
        .trim()
        .to_ascii_lowercase();
    match kind.as_str() {
        "checkbox" => Some(FormControl::Checkbox {
            checked: element.attribute("checked").is_some(),
        }),
        "radio" => Some(FormControl::Radio {
            checked: element.attribute("checked").is_some(),
        }),
        _ => None,
    }
}

fn is_line_break(document: &Document, node: NodeId) -> bool {
    matches!(
        document.node(node).map(|node| node.data()),
        Some(NodeData::Element(element))
            if element.namespace() == HTML_NAMESPACE && element.name().eq_ignore_ascii_case("br")
    )
}

fn document_root_element(document: &Document) -> Option<NodeId> {
    for child in document.children(document.root()) {
        if matches!(
            document.node(child).map(|node| node.data()),
            Some(NodeData::Element(_))
        ) {
            return Some(child);
        }
    }
    None
}

fn find_body_element(document: &Document, parent: NodeId) -> Option<NodeId> {
    for child in document.children(parent) {
        let Some(node) = document.node(child) else {
            continue;
        };
        if matches!(node.data(), NodeData::Element(element) if element.name() == "body") {
            return Some(child);
        }
        if let Some(body) = find_body_element(document, child) {
            return Some(body);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use nav_css::StyleSheet;
    use nav_dom::Attribute;

    fn element(document: &mut Document, parent: NodeId, name: &str, class: &str) -> NodeId {
        let node = document.create_element(name, [Attribute::new("class", class)]);
        document.append_child(parent, node).expect("append element");
        node
    }

    #[test]
    fn boxes_share_styles_instead_of_copying_them() {
        let mut document = Document::new();
        let root = document.root();
        let body = element(&mut document, root, "body", "");
        let first = element(&mut document, body, "div", "card");
        let second = element(&mut document, body, "div", "card");
        let different = element(&mut document, body, "div", "other");
        let styles = StyleTree::compute(
            &document,
            &[StyleSheet::parse(
                "div { color: red; } .other { color: blue; }",
            )],
        );
        let layout = LayoutTree::build(&document, &styles, 800.0);

        let style = |node| {
            layout
                .boxes
                .iter()
                .find(|layout_box| layout_box.node == Some(node))
                .map(|layout_box| Arc::clone(&layout_box.style))
                .expect("box")
        };
        assert!(Arc::ptr_eq(&style(first), &style(second)));
        assert!(!Arc::ptr_eq(&style(first), &style(different)));
    }
}
