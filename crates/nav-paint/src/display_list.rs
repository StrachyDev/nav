// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;
use std::sync::Arc;

use nav_css::{Color, TextDecoration};
use nav_layout::{LayoutBox, LayoutTree, Rect};
use nav_text::{FontFace, TextEngine};

/// A display item to paint.
#[derive(Clone, Debug, PartialEq)]
pub enum DisplayItem {
    /// Fill a rectangle with a solid color.
    FillRect {
        rect: Rect,
        color: Color,
        radius: nav_css::BorderRadius,
        clip: Option<Rect>,
    },
    /// Fill a rectangle with a linear gradient, painted over the background
    /// color.
    LinearGradient {
        rect: Rect,
        gradient: nav_css::LinearGradient,
        radius: nav_css::BorderRadius,
        clip: Option<Rect>,
    },
    /// Draw text at a position.
    Text {
        x: f32,
        y: f32,
        text: String,
        color: Color,
        font_size: f32,
        line_height: f32,
        letter_spacing: f32,
        face: FontFace,
        family: nav_text::FontFamily,
        /// Named `font-family` candidates, in order, used to select a loaded
        /// `@font-face`.
        family_names: Box<[Box<str>]>,
        clip: Option<Rect>,
    },
    /// Draw a decoded image scaled into a rectangle.
    Image {
        rect: Rect,
        /// Region of the source image (in source pixels) shown in `rect`;
        /// the full image unless `object-fit` crops it. Not scaled by
        /// [`DisplayList::scaled`], which only magnifies the destination.
        src_rect: Rect,
        image: nav_layout::ImageData,
        radius: nav_css::BorderRadius,
        clip: Option<Rect>,
    },
    /// Draw a `box-shadow` layer for the border box `rect`.
    BoxShadow {
        rect: Rect,
        offset_x: f32,
        offset_y: f32,
        blur: f32,
        spread: f32,
        color: Color,
        inset: bool,
        radius: nav_css::BorderRadius,
        clip: Option<Rect>,
    },
    /// Draw a rounded outline ring inside `rect`, with the given stroke width.
    Outline {
        rect: Rect,
        radius: nav_css::BorderRadius,
        width: f32,
        color: Color,
        clip: Option<Rect>,
    },
}

/// A list of display items in paint order.
#[derive(Clone, Debug)]
pub struct DisplayList {
    items: Vec<DisplayItem>,
    text: Arc<TextEngine>,
}

impl Default for DisplayList {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            text: Arc::new(TextEngine::bitmap()),
        }
    }
}

impl PartialEq for DisplayList {
    fn eq(&self, other: &Self) -> bool {
        self.items == other.items
    }
}

impl DisplayList {
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an empty list that paints with `text`.
    pub fn with_text_engine(text: Arc<TextEngine>) -> Self {
        Self {
            items: Vec::new(),
            text,
        }
    }

    pub fn push(&mut self, item: DisplayItem) {
        self.items.push(item);
    }

    pub fn items(&self) -> &[DisplayItem] {
        &self.items
    }

    /// Returns the text engine used by this list.
    pub fn text_engine(&self) -> &TextEngine {
        &self.text
    }

    /// Returns a copy of the list magnified by `factor`, for page zoom and
    /// high-DPI screens.
    ///
    /// Geometry, clips, radii, stroke widths and text metrics are all
    /// multiplied, and glyphs are rasterized again at the larger size, so
    /// text stays sharp instead of being stretched as a bitmap would be.
    pub fn scaled(&self, factor: f32) -> DisplayList {
        let scale_rect = |rect: Rect| Rect {
            x: rect.x * factor,
            y: rect.y * factor,
            width: rect.width * factor,
            height: rect.height * factor,
        };
        let scale_clip = |clip: Option<Rect>| clip.map(scale_rect);
        let scale_radius = |radius: nav_css::BorderRadius| nav_css::BorderRadius {
            top_left: radius.top_left * factor,
            top_right: radius.top_right * factor,
            bottom_right: radius.bottom_right * factor,
            bottom_left: radius.bottom_left * factor,
        };
        let items = self
            .items
            .iter()
            .map(|item| match item {
                DisplayItem::FillRect {
                    rect,
                    color,
                    radius,
                    clip,
                } => DisplayItem::FillRect {
                    rect: scale_rect(*rect),
                    color: *color,
                    radius: scale_radius(*radius),
                    clip: scale_clip(*clip),
                },
                DisplayItem::LinearGradient {
                    rect,
                    gradient,
                    radius,
                    clip,
                } => DisplayItem::LinearGradient {
                    rect: scale_rect(*rect),
                    gradient: gradient.clone(),
                    radius: scale_radius(*radius),
                    clip: scale_clip(*clip),
                },
                DisplayItem::Text {
                    x,
                    y,
                    text,
                    color,
                    font_size,
                    line_height,
                    letter_spacing,
                    face,
                    family,
                    family_names,
                    clip,
                } => DisplayItem::Text {
                    x: x * factor,
                    y: y * factor,
                    text: text.clone(),
                    color: *color,
                    font_size: font_size * factor,
                    line_height: line_height * factor,
                    letter_spacing: letter_spacing * factor,
                    face: *face,
                    family: *family,
                    family_names: family_names.clone(),
                    clip: scale_clip(*clip),
                },
                DisplayItem::Image {
                    rect,
                    src_rect,
                    image,
                    radius,
                    clip,
                } => DisplayItem::Image {
                    rect: scale_rect(*rect),
                    // Source pixels do not change when the destination is magnified.
                    src_rect: *src_rect,
                    image: image.clone(),
                    radius: scale_radius(*radius),
                    clip: scale_clip(*clip),
                },
                DisplayItem::BoxShadow {
                    rect,
                    offset_x,
                    offset_y,
                    blur,
                    spread,
                    color,
                    inset,
                    radius,
                    clip,
                } => DisplayItem::BoxShadow {
                    rect: scale_rect(*rect),
                    offset_x: offset_x * factor,
                    offset_y: offset_y * factor,
                    blur: blur * factor,
                    spread: spread * factor,
                    color: *color,
                    inset: *inset,
                    radius: scale_radius(*radius),
                    clip: scale_clip(*clip),
                },
                DisplayItem::Outline {
                    rect,
                    radius,
                    width,
                    color,
                    clip,
                } => DisplayItem::Outline {
                    rect: scale_rect(*rect),
                    radius: scale_radius(*radius),
                    width: width * factor,
                    color: *color,
                    clip: scale_clip(*clip),
                },
            })
            .collect();
        DisplayList {
            items,
            text: Arc::clone(&self.text),
        }
    }
}

/// Builds a display list from a laid-out tree.
pub fn build_display_list(layout: &LayoutTree) -> DisplayList {
    build_display_list_at_scroll(layout, &HashMap::new(), None)
}

/// Builds a display list with horizontal scroll offsets keyed by element node.
pub fn build_display_list_with_scroll(
    layout: &LayoutTree,
    scroll_x: &HashMap<nav_dom::NodeId, f32>,
) -> DisplayList {
    build_display_list_at_scroll(layout, scroll_x, None)
}

/// Builds a display list with horizontal scroll offsets and with `position:
/// sticky` / `fixed` boxes shifted for the current vertical scroll.
pub fn build_display_list_sticky(
    layout: &LayoutTree,
    scroll_x: &HashMap<nav_dom::NodeId, f32>,
    scroll_y: f32,
    viewport_height: f32,
) -> DisplayList {
    build_display_list_at_scroll(layout, scroll_x, Some((scroll_y, viewport_height)))
}

fn build_display_list_at_scroll(
    layout: &LayoutTree,
    scroll_x: &HashMap<nav_dom::NodeId, f32>,
    scroll: Option<(f32, f32)>,
) -> DisplayList {
    let mut list = DisplayList::with_text_engine(Arc::clone(layout.text_engine()));
    if let Some(root) = layout.root() {
        paint_box(
            layout,
            root,
            &mut list,
            PaintContext {
                clip: None,
                x_offset: 0.0,
                y_offset: 0.0,
                scroll_x,
                scroll,
                decoration: TextDecoration::NONE,
                decoration_color: Color::BLACK,
                opacity: 1.0,
            },
        );
    }
    list
}

#[derive(Clone, Copy)]
struct PaintContext<'a> {
    clip: Option<Rect>,
    x_offset: f32,
    /// Accumulated `position: sticky` shift inherited from ancestors.
    y_offset: f32,
    scroll_x: &'a HashMap<nav_dom::NodeId, f32>,
    /// Current document scroll and scrollport height for sticky boxes.
    scroll: Option<(f32, f32)>,
    /// Decoration propagated from the nearest ancestor that declares one.
    decoration: TextDecoration,
    decoration_color: Color,
    /// Effective opacity multiplied down the tree.
    opacity: f32,
}

fn apply_opacity(color: Color, opacity: f32) -> Color {
    if opacity >= 1.0 {
        return color;
    }
    if opacity <= 0.0 {
        return Color::TRANSPARENT;
    }
    Color {
        red: color.red,
        green: color.green,
        blue: color.blue,
        alpha: ((color.alpha as f32) * opacity).round().clamp(0.0, 255.0) as u8,
    }
}

/// Returns a box's children in stacking order: negative `z-index` first,
/// then normal flow, then positioned boxes with `z-index: auto` or `0`,
/// then positive `z-index` ascending, each group in tree order.
///
/// This is a simplification of the CSS painting order: each child's subtree
/// is painted atomically, so a positioned descendant cannot escape its
/// parent's layer the way it could in a full stacking-context walk. A
/// `z-index` value only counts on positioned boxes and on flex/grid items,
/// and is ignored otherwise. `z-index` does not affect layout.
fn stacking_order(layout: &LayoutTree, parent: &LayoutBox) -> Vec<nav_layout::BoxId> {
    let items_are_flex_or_grid = parent.is_flex() || parent.is_grid();
    let mut keyed: Vec<(u8, i32, nav_layout::BoxId)> = parent
        .children()
        .iter()
        .map(|&child_id| {
            let Some(child) = layout.get(child_id) else {
                return (1, 0, child_id);
            };
            let positioned = child.style().position.is_positioned();
            let z_index = child.z_index();
            let participates = z_index.is_some() && (positioned || items_are_flex_or_grid);
            let (layer, z) = match (participates, z_index) {
                (true, Some(z)) if z < 0 => (0, z),
                (true, Some(z)) if z > 0 => (3, z),
                (true, _) => (2, 0),
                (false, _) if positioned => (2, 0),
                (false, _) => (1, 0),
            };
            (layer, z, child_id)
        })
        .collect();
    // Stable sort: tree order breaks ties within each layer.
    keyed.sort_by_key(|&(layer, z, _)| (layer, z));
    keyed.into_iter().map(|(_, _, child_id)| child_id).collect()
}

fn paint_box(
    layout: &LayoutTree,
    id: nav_layout::BoxId,
    list: &mut DisplayList,
    context: PaintContext<'_>,
) {
    let Some(box_ref) = layout.get(id) else {
        return;
    };
    // Sticky and fixed boxes keep their viewport-independent layout position;
    // shift a copy here so painted rectangles (and overflow clips) follow the
    // current scroll. Fixed boxes are anchored to the viewport, so they ignore
    // any inherited scroll offset. Descendants inherit the resolved shift.
    let (scroll_dy, fixed) = context.scroll.map_or((0.0, false), |(scroll_y, height)| {
        if box_ref.style().position == nav_css::Position::Fixed {
            (scroll_y, true)
        } else {
            (layout.sticky_dy(id, scroll_y, height), false)
        }
    });
    let total_dy = if fixed {
        scroll_dy
    } else {
        context.y_offset + scroll_dy
    };
    let shifted = box_ref.translated_by(total_dy);
    let layout_box = &shifted;

    let visible = !matches!(layout_box.style().visibility, nav_css::Visibility::Hidden);
    let opacity = (context.opacity * layout_box.style().opacity).clamp(0.0, 1.0);

    let mut decoration = context.decoration;
    let mut decoration_color = context.decoration_color;
    if !layout_box.is_text() && layout_box.text_decoration().any() {
        decoration = layout_box.text_decoration();
        decoration_color = layout_box.color();
    }

    // The HTML body propagates overflow to the viewport. The canvas already
    // provides the viewport clip, so applying the body's own (often tiny)
    // layout box here would hide fixed and out-of-flow page content.
    let body_overflow = layout.is_body_node(layout_box.node());
    let clip_x = !layout_box.is_text()
        && !body_overflow
        && layout_box.overflow_x() != nav_css::Overflow::Visible;
    let clip_y = !layout_box.is_text()
        && !body_overflow
        && layout_box.overflow_y() != nav_css::Overflow::Visible;
    let content_clip = if clip_x || clip_y {
        intersect_overflow_clip(
            context.clip,
            translate_x(layout_box.padding_box(), context.x_offset),
            clip_x,
            clip_y,
        )
    } else {
        context.clip
    };

    if visible && opacity > 0.0 {
        paint_background(layout_box, list, context.clip, context.x_offset, opacity);
        paint_border(layout_box, list, context.clip, context.x_offset, opacity);
        paint_outline(layout_box, list, context.clip, context.x_offset, opacity);
        paint_text(
            layout_box,
            list,
            content_clip,
            context.x_offset,
            decoration,
            apply_opacity(decoration_color, opacity),
            opacity,
        );
        paint_image(layout_box, list, content_clip, context.x_offset, opacity);
        paint_form_control(layout_box, list, context.clip, context.x_offset, opacity);
    }

    let child_offset = context.x_offset
        - layout_box
            .node()
            .and_then(|node| context.scroll_x.get(&node))
            .map_or(0.0, |offset| *offset);

    let child_context = PaintContext {
        clip: content_clip,
        x_offset: child_offset,
        y_offset: total_dy,
        scroll_x: context.scroll_x,
        scroll: context.scroll,
        decoration,
        decoration_color,
        opacity,
    };
    for child in stacking_order(layout, layout_box) {
        paint_box(layout, child, list, child_context);
    }
}

fn translate_x(rect: Rect, offset: f32) -> Rect {
    Rect {
        x: rect.x + offset,
        ..rect
    }
}

fn intersect_overflow_clip(
    parent: Option<Rect>,
    mut rect: Rect,
    clip_x: bool,
    clip_y: bool,
) -> Option<Rect> {
    if !clip_x {
        rect.x = -1_000_000.0;
        rect.width = 2_000_000.0;
    }
    if !clip_y {
        rect.y = -1_000_000.0;
        rect.height = 2_000_000.0;
    }
    intersect_clip(parent, rect)
}

fn intersect_clip(parent: Option<Rect>, rect: Rect) -> Option<Rect> {
    let Some(parent) = parent else {
        return Some(rect);
    };
    let x = parent.x.max(rect.x);
    let y = parent.y.max(rect.y);
    let right = (parent.x + parent.width).min(rect.x + rect.width);
    let bottom = (parent.y + parent.height).min(rect.y + rect.height);
    Some(Rect {
        x,
        y,
        width: (right - x).max(0.0),
        height: (bottom - y).max(0.0),
    })
}

fn paint_background(
    layout_box: &LayoutBox,
    list: &mut DisplayList,
    clip: Option<Rect>,
    x_offset: f32,
    opacity: f32,
) {
    // Paint background over the border box (content + padding + borders).
    let rect = translate_x(layout_box.border_box(), x_offset);
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    // Outer shadows paint behind the box background, last-listed first so
    // the first shadow in the list ends up on top.
    for shadow in layout_box
        .style()
        .box_shadow
        .iter()
        .rev()
        .filter(|shadow| !shadow.inset)
    {
        push_box_shadow(list, layout_box, rect, clip, opacity, shadow);
    }
    if layout_box.mask_image_data().is_some() {
        // Simple mask support: mask the solid background color (covers the
        // common icon pattern: background-color + mask-image).
        paint_masked_background_color(layout_box, list, rect, clip, x_offset, opacity);
    } else {
        let color = apply_opacity(layout_box_background(layout_box), opacity);
        if color.alpha != 0 {
            list.push(DisplayItem::FillRect {
                rect,
                color,
                radius: layout_box.border_radius(),
                clip,
            });
        }
        if let Some(gradient) = layout_box.background_gradient() {
            let mut gradient = gradient.clone();
            if opacity < 1.0 {
                for stop in &mut gradient.stops {
                    stop.color = apply_opacity(stop.color, opacity);
                }
            }
            list.push(DisplayItem::LinearGradient {
                rect,
                gradient,
                radius: layout_box.border_radius(),
                clip,
            });
        }
        paint_background_image(layout_box, list, rect, clip, x_offset, opacity);
    }
    // Inset shadows paint over the background (borders and content follow).
    for shadow in layout_box
        .style()
        .box_shadow
        .iter()
        .rev()
        .filter(|shadow| shadow.inset)
    {
        push_box_shadow(list, layout_box, rect, clip, opacity, shadow);
    }
}

fn push_box_shadow(
    list: &mut DisplayList,
    layout_box: &LayoutBox,
    rect: Rect,
    clip: Option<Rect>,
    opacity: f32,
    shadow: &nav_css::BoxShadow,
) {
    let color = apply_opacity(shadow.color.unwrap_or_else(|| layout_box.color()), opacity);
    if color.alpha == 0 {
        return;
    }
    list.push(DisplayItem::BoxShadow {
        rect,
        offset_x: shadow.offset_x,
        offset_y: shadow.offset_y,
        blur: shadow.blur,
        spread: shadow.spread,
        color,
        inset: shadow.inset,
        radius: layout_box.border_radius(),
        clip,
    });
}

/// Returns a copy of `image` with its alpha scaled by `opacity`.
fn faded_image(image: &nav_layout::ImageData, opacity: f32) -> nav_layout::ImageData {
    if opacity >= 1.0 {
        return image.clone();
    }
    let mut image = image.clone();
    let mut pixels = image.pixels.to_vec();
    for chunk in pixels.as_chunks_mut::<4>().0 {
        chunk[3] = ((chunk[3] as f32) * opacity).round().clamp(0.0, 255.0) as u8;
    }
    image.pixels = Arc::from(pixels);
    image
}

/// Returns a solid-color image shaped by a mask's alpha channel.
fn tinted_mask_image(
    mask: &nav_layout::ImageData,
    color: Color,
    opacity: f32,
) -> nav_layout::ImageData {
    let mut pixels = mask.pixels.to_vec();
    for chunk in pixels.as_chunks_mut::<4>().0 {
        let a = (chunk[3] as f32 / 255.0) * (color.alpha as f32 / 255.0) * opacity;
        chunk[0] = color.red;
        chunk[1] = color.green;
        chunk[2] = color.blue;
        chunk[3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    nav_layout::ImageData {
        pixels: Arc::from(pixels),
        width: mask.width,
        height: mask.height,
    }
}

/// The painted size of one image tile for a background/mask size.
fn tile_size(
    size: nav_css::BackgroundSize,
    image: &nav_layout::ImageData,
    area: Rect,
) -> (f32, f32) {
    let natural_width = image.width as f32;
    let natural_height = image.height as f32;
    if natural_width <= 0.0 || natural_height <= 0.0 {
        return (0.0, 0.0);
    }
    match size {
        nav_css::BackgroundSize::Auto => (natural_width, natural_height),
        nav_css::BackgroundSize::Cover => {
            let scale = (area.width / natural_width).max(area.height / natural_height);
            (natural_width * scale, natural_height * scale)
        }
        nav_css::BackgroundSize::Contain => {
            let scale = (area.width / natural_width).min(area.height / natural_height);
            (natural_width * scale, natural_height * scale)
        }
        nav_css::BackgroundSize::Explicit(width, height) => {
            match (width.resolve(area.width), height.resolve(area.height)) {
                (Some(width), Some(height)) => (width, height),
                (Some(width), None) => (width, width * natural_height / natural_width),
                (None, Some(height)) => (height * natural_width / natural_height, height),
                (None, None) => (natural_width, natural_height),
            }
        }
    }
}

/// The painted size of one background tile for `background-size`.
fn background_tile_size(
    layout_box: &LayoutBox,
    image: &nav_layout::ImageData,
    area: Rect,
) -> (f32, f32) {
    tile_size(layout_box.style().background_size, image, area)
}

/// Tile origins along one axis, starting from the positioned origin and
/// stepping back/forward until the whole area is covered when tiling.
fn background_axis_starts(
    start: f32,
    length: f32,
    tile: f32,
    offset: f32,
    tiles: bool,
) -> Vec<f32> {
    if tile <= 0.0 {
        return Vec::new();
    }
    if !tiles {
        return vec![start + offset];
    }
    let mut origin = start + offset;
    while origin > start {
        origin -= tile;
    }
    while origin + tile <= start {
        origin += tile;
    }
    let mut starts = Vec::new();
    while origin < start + length && starts.len() < 256 {
        starts.push(origin);
        origin += tile;
    }
    starts
}

/// Paints a solid background color masked by `mask-image`.
///
/// This supports the common icon pattern (`background-color` + `mask-image`).
/// Only the background color is masked; full element masking is not yet
/// implemented.
#[allow(clippy::too_many_arguments)]
fn paint_masked_background_color(
    layout_box: &LayoutBox,
    list: &mut DisplayList,
    border_rect: Rect,
    clip: Option<Rect>,
    x_offset: f32,
    opacity: f32,
) {
    let Some(mask) = layout_box.mask_image_data() else {
        return;
    };
    if mask.width == 0 || mask.height == 0 {
        return;
    }
    let color = apply_opacity(layout_box_background(layout_box), opacity);
    if color.alpha == 0 {
        return;
    }
    let mut area = translate_x(layout_box.padding_box(), x_offset);
    if area.width <= 0.0 || area.height <= 0.0 {
        area = border_rect;
    }
    let style = layout_box.style();
    let (tile_width, tile_height) = tile_size(style.mask_size, mask, area);
    if tile_width <= 0.0 || tile_height <= 0.0 {
        return;
    }
    let offset_x = style
        .mask_position
        .x
        .resolve(area.width - tile_width)
        .unwrap_or(0.0);
    let offset_y = style
        .mask_position
        .y
        .resolve(area.height - tile_height)
        .unwrap_or(0.0);
    let repeat = style.mask_repeat;
    let xs = background_axis_starts(
        area.x,
        area.width,
        tile_width,
        offset_x,
        matches!(
            repeat,
            nav_css::BackgroundRepeat::Repeat | nav_css::BackgroundRepeat::RepeatX
        ),
    );
    let ys = background_axis_starts(
        area.y,
        area.height,
        tile_height,
        offset_y,
        matches!(
            repeat,
            nav_css::BackgroundRepeat::Repeat | nav_css::BackgroundRepeat::RepeatY
        ),
    );
    let merged_clip = intersect_clip(clip, border_rect);
    let single_tile = xs.len() == 1 && ys.len() == 1;
    let radius = if single_tile {
        layout_box.border_radius()
    } else {
        nav_css::BorderRadius::default()
    };
    let image = tinted_mask_image(mask, color, 1.0);
    let mut painted = 0usize;
    for &y in &ys {
        for &x in &xs {
            if painted >= 4096 {
                return;
            }
            painted += 1;
            list.push(DisplayItem::Image {
                rect: Rect {
                    x,
                    y,
                    width: tile_width,
                    height: tile_height,
                },
                src_rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: image.width as f32,
                    height: image.height as f32,
                },
                image: image.clone(),
                radius,
                clip: merged_clip,
            });
        }
    }
}

/// Paints a `background-image: url(...)` layer: sized and positioned inside
/// the padding box, tiled per `background-repeat`, and clipped to the
/// border box (the rasterizer applies the border radius for a single tile).
#[allow(clippy::too_many_arguments)]
fn paint_background_image(
    layout_box: &LayoutBox,
    list: &mut DisplayList,
    border_rect: Rect,
    clip: Option<Rect>,
    x_offset: f32,
    opacity: f32,
) {
    let Some(image) = layout_box.background_image_data() else {
        return;
    };
    if image.width == 0 || image.height == 0 {
        return;
    }
    let mut area = translate_x(layout_box.padding_box(), x_offset);
    if area.width <= 0.0 || area.height <= 0.0 {
        area = border_rect;
    }
    let (tile_width, tile_height) = background_tile_size(layout_box, image, area);
    if tile_width <= 0.0 || tile_height <= 0.0 {
        return;
    }
    let style = layout_box.style();
    let offset_x = style
        .background_position
        .x
        .resolve(area.width - tile_width)
        .unwrap_or(0.0);
    let offset_y = style
        .background_position
        .y
        .resolve(area.height - tile_height)
        .unwrap_or(0.0);
    let repeat = style.background_repeat;
    let xs = background_axis_starts(
        area.x,
        area.width,
        tile_width,
        offset_x,
        matches!(
            repeat,
            nav_css::BackgroundRepeat::Repeat | nav_css::BackgroundRepeat::RepeatX
        ),
    );
    let ys = background_axis_starts(
        area.y,
        area.height,
        tile_height,
        offset_y,
        matches!(
            repeat,
            nav_css::BackgroundRepeat::Repeat | nav_css::BackgroundRepeat::RepeatY
        ),
    );
    let merged_clip = intersect_clip(clip, border_rect);
    let single_tile = xs.len() == 1 && ys.len() == 1;
    let radius = if single_tile {
        layout_box.border_radius()
    } else {
        nav_css::BorderRadius::default()
    };
    let image = faded_image(image, opacity);
    let mut painted = 0usize;
    for &y in &ys {
        for &x in &xs {
            if painted >= 4096 {
                return;
            }
            painted += 1;
            list.push(DisplayItem::Image {
                rect: Rect {
                    x,
                    y,
                    width: tile_width,
                    height: tile_height,
                },
                src_rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: image.width as f32,
                    height: image.height as f32,
                },
                image: image.clone(),
                radius,
                clip: merged_clip,
            });
        }
    }
}

fn layout_box_background(layout_box: &LayoutBox) -> Color {
    // We don't have direct access to style background; LayoutBox stores style privately.
    // Use a helper exposed by layout box.
    layout_box.background_color()
}

fn paint_border(
    layout_box: &LayoutBox,
    list: &mut DisplayList,
    clip: Option<Rect>,
    x_offset: f32,
    opacity: f32,
) {
    let border = layout_box.border();
    if border.top <= 0.0 && border.right <= 0.0 && border.bottom <= 0.0 && border.left <= 0.0 {
        return;
    }
    let mut colors = layout_box.border_colors();
    if opacity < 1.0 {
        colors.top = apply_opacity(colors.top, opacity);
        colors.right = apply_opacity(colors.right, opacity);
        colors.bottom = apply_opacity(colors.bottom, opacity);
        colors.left = apply_opacity(colors.left, opacity);
    }
    let rect = translate_x(layout_box.border_box(), x_offset);
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }

    let styles = layout_box.style().border_style;
    let middle_height = (rect.height - border.top - border.bottom).max(0.0);
    let middle_y = rect.y + border.top;
    if border.top > 0.0 && colors.top.alpha != 0 {
        push_border_side(
            list, rect.x, rect.y, rect.width, border.top, true, styles.top, colors.top, clip,
        );
    }
    if border.bottom > 0.0 && colors.bottom.alpha != 0 {
        push_border_side(
            list,
            rect.x,
            rect.y + rect.height - border.bottom,
            rect.width,
            border.bottom,
            true,
            styles.bottom,
            colors.bottom,
            clip,
        );
    }
    if border.left > 0.0 && colors.left.alpha != 0 {
        push_border_side(
            list,
            rect.x,
            middle_y,
            border.left,
            middle_height,
            false,
            styles.left,
            colors.left,
            clip,
        );
    }
    if border.right > 0.0 && colors.right.alpha != 0 {
        push_border_side(
            list,
            rect.x + rect.width - border.right,
            middle_y,
            border.right,
            middle_height,
            false,
            styles.right,
            colors.right,
            clip,
        );
    }
}

/// Paints one border side, segmenting dashed/dotted styles along its length.
/// Dash and gap lengths are multiples of the border thickness, as in the
/// usual UA rendering.
#[allow(clippy::too_many_arguments)]
fn push_border_side(
    list: &mut DisplayList,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    horizontal: bool,
    style: nav_css::BorderStyle,
    color: Color,
    clip: Option<Rect>,
) {
    let (dash, gap) = match style {
        nav_css::BorderStyle::Dashed => (3.0, 2.0),
        nav_css::BorderStyle::Dotted => (1.0, 1.0),
        _ => {
            push_rect(list, x, y, width, height, color, clip);
            return;
        }
    };
    let thickness = if horizontal { height } else { width };
    let length = if horizontal { width } else { height };
    if thickness <= 0.0 || length <= 0.0 {
        return;
    }
    let dash_length = dash * thickness;
    let mut pos = 0.0;
    while pos < length {
        let segment = dash_length.min(length - pos);
        if horizontal {
            push_rect(list, x + pos, y, segment, thickness, color, clip);
        } else {
            push_rect(list, x, y + pos, thickness, segment, color, clip);
        }
        pos += dash_length + gap * thickness;
    }
}

fn paint_outline(
    layout_box: &LayoutBox,
    list: &mut DisplayList,
    clip: Option<Rect>,
    x_offset: f32,
    opacity: f32,
) {
    let width = layout_box.outline_width();
    if width <= 0.0 || layout_box.is_text() {
        return;
    }
    let color = apply_opacity(layout_box.outline_color(), opacity);
    if color.alpha == 0 {
        return;
    }
    let offset = layout_box.outline_offset();
    let border = layout_box.border_box();
    let delta = offset + width;
    let rect = Rect {
        x: border.x - delta + x_offset,
        y: border.y - delta,
        width: border.width + 2.0 * delta,
        height: border.height + 2.0 * delta,
    };
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    let radius = expand_radius(layout_box.border_radius(), delta);
    list.push(DisplayItem::Outline {
        rect,
        radius,
        width,
        color,
        clip,
    });
}

/// Expands pixel radii by `delta`; percentage radii stay proportional.
fn expand_radius(radius: nav_css::BorderRadius, delta: f32) -> nav_css::BorderRadius {
    let expand = |value: f32| {
        if value < 0.0 {
            value
        } else {
            (value + delta).max(0.0)
        }
    };
    nav_css::BorderRadius {
        top_left: expand(radius.top_left),
        top_right: expand(radius.top_right),
        bottom_right: expand(radius.bottom_right),
        bottom_left: expand(radius.bottom_left),
    }
}

fn push_rect(
    list: &mut DisplayList,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    color: Color,
    clip: Option<Rect>,
) {
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    list.push(DisplayItem::FillRect {
        rect: Rect {
            x,
            y,
            width,
            height,
        },
        color,
        radius: nav_css::BorderRadius::default(),
        clip,
    });
}

/// Computes the visible destination rectangle and the matching source
/// rectangle for `object-fit`/`object-position` inside the content box.
/// The concrete (pre-crop) image is sized per the fit, anchored by the
/// position (percentages of the free space), then intersected with the box.
fn object_fit_rects(
    layout_box: &LayoutBox,
    image: &nav_layout::ImageData,
    rect: Rect,
) -> Option<(Rect, Rect)> {
    let intrinsic_w = image.width as f32;
    let intrinsic_h = image.height as f32;
    let (concrete_w, concrete_h) = match layout_box.style().object_fit {
        nav_css::ObjectFit::Fill => (rect.width, rect.height),
        nav_css::ObjectFit::Contain => {
            let scale = (rect.width / intrinsic_w).min(rect.height / intrinsic_h);
            (intrinsic_w * scale, intrinsic_h * scale)
        }
        nav_css::ObjectFit::Cover => {
            let scale = (rect.width / intrinsic_w).max(rect.height / intrinsic_h);
            (intrinsic_w * scale, intrinsic_h * scale)
        }
        nav_css::ObjectFit::None => (intrinsic_w, intrinsic_h),
        nav_css::ObjectFit::ScaleDown => {
            let scale = (rect.width / intrinsic_w)
                .min(rect.height / intrinsic_h)
                .min(1.0);
            (intrinsic_w * scale, intrinsic_h * scale)
        }
    };
    if concrete_w <= 0.0 || concrete_h <= 0.0 {
        return None;
    }
    let position = layout_box.style().object_position;
    let origin_x = rect.x + position.x.resolve(rect.width - concrete_w).unwrap_or(0.0);
    let origin_y = rect.y + position.y.resolve(rect.height - concrete_h).unwrap_or(0.0);
    let visible_x = rect.x.max(origin_x);
    let visible_y = rect.y.max(origin_y);
    let visible_w = (rect.x + rect.width).min(origin_x + concrete_w) - visible_x;
    let visible_h = (rect.y + rect.height).min(origin_y + concrete_h) - visible_y;
    if visible_w <= 0.0 || visible_h <= 0.0 {
        return None;
    }
    let scale_x = concrete_w / intrinsic_w;
    let scale_y = concrete_h / intrinsic_h;
    let src_x = ((visible_x - origin_x) / scale_x).clamp(0.0, intrinsic_w);
    let src_y = ((visible_y - origin_y) / scale_y).clamp(0.0, intrinsic_h);
    let src_w = (visible_w / scale_x).min(intrinsic_w - src_x).max(0.0);
    let src_h = (visible_h / scale_y).min(intrinsic_h - src_y).max(0.0);
    Some((
        Rect {
            x: visible_x,
            y: visible_y,
            width: visible_w,
            height: visible_h,
        },
        Rect {
            x: src_x,
            y: src_y,
            width: src_w,
            height: src_h,
        },
    ))
}

fn paint_form_control(
    layout_box: &LayoutBox,
    list: &mut DisplayList,
    clip: Option<Rect>,
    x_offset: f32,
    opacity: f32,
) {
    let Some(control) = layout_box.form_control() else {
        return;
    };
    let rect = translate_x(layout_box.border_box(), x_offset);
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    let color = apply_opacity(layout_box.color(), opacity);
    match control {
        nav_layout::FormControl::Checkbox { checked } => {
            if !checked {
                return;
            }
            // A filled inner box is unambiguous at small sizes.
            let inset = (rect.width.min(rect.height) * 0.22).max(2.0);
            let mark = Rect {
                x: rect.x + inset,
                y: rect.y + inset,
                width: (rect.width - inset * 2.0).max(0.0),
                height: (rect.height - inset * 2.0).max(0.0),
            };
            if mark.width > 0.0 && mark.height > 0.0 {
                list.push(DisplayItem::FillRect {
                    rect: mark,
                    color,
                    radius: nav_css::BorderRadius::default(),
                    clip,
                });
            }
        }
        nav_layout::FormControl::Radio { checked } => {
            if !checked {
                return;
            }
            let inset = (rect.width.min(rect.height) * 0.28).max(2.0);
            let dot = Rect {
                x: rect.x + inset,
                y: rect.y + inset,
                width: (rect.width - inset * 2.0).max(0.0),
                height: (rect.height - inset * 2.0).max(0.0),
            };
            if dot.width <= 0.0 || dot.height <= 0.0 {
                return;
            }
            let r = dot.width.min(dot.height) / 2.0;
            let radius = nav_css::BorderRadius {
                top_left: r,
                top_right: r,
                bottom_right: r,
                bottom_left: r,
            };
            list.push(DisplayItem::FillRect {
                rect: dot,
                color,
                radius,
                clip,
            });
        }
    }
}

fn paint_image(
    layout_box: &LayoutBox,
    list: &mut DisplayList,
    clip: Option<Rect>,
    x_offset: f32,
    opacity: f32,
) {
    let Some(image) = layout_box.image() else {
        return;
    };
    let rect = translate_x(layout_box.content(), x_offset);
    if rect.width <= 0.0 || rect.height <= 0.0 || image.width == 0 || image.height == 0 {
        return;
    }
    let Some((visible, src_rect)) = object_fit_rects(layout_box, image, rect) else {
        return;
    };
    // The border radius describes the content box; only a tile that fills
    // it exactly can reuse it (a cropped or letterboxed tile cannot).
    let fills_box = visible.x == rect.x
        && visible.y == rect.y
        && visible.width == rect.width
        && visible.height == rect.height;
    list.push(DisplayItem::Image {
        rect: visible,
        src_rect,
        image: faded_image(image, opacity),
        radius: if fills_box {
            layout_box.border_radius()
        } else {
            nav_css::BorderRadius::default()
        },
        clip,
    });
}

fn paint_text(
    layout_box: &LayoutBox,
    list: &mut DisplayList,
    clip: Option<Rect>,
    x_offset: f32,
    decoration: TextDecoration,
    decoration_color: Color,
    _opacity: f32,
) {
    let Some(text) = layout_box.text() else {
        return;
    };
    let color = apply_opacity(layout_box.color(), _opacity);
    let rect = layout_box.content();
    let font_size = layout_box.font_size();
    let line_height = layout_box.line_height();
    let face = layout_box.text_face();
    let family = layout_box.text_family();
    let family_names: Box<[Box<str>]> = layout_box.text_family_names().into();
    list.push(DisplayItem::Text {
        x: rect.x + x_offset,
        y: rect.y,
        text: text.to_owned(),
        color,
        font_size,
        line_height,
        letter_spacing: layout_box.letter_spacing(),
        face,
        family,
        family_names: family_names.clone(),
        clip,
    });

    if decoration.any() && rect.width > 0.0 {
        let style = nav_text::TextStyle::new(font_size)
            .with_line_height(line_height)
            .with_letter_spacing(layout_box.letter_spacing())
            .with_face(face)
            .with_family(family)
            .with_family_names(&family_names);
        let metrics = list.text_engine().line_metrics(style);
        let natural_height = metrics.ascent + metrics.descent;
        let half_leading = ((line_height - natural_height) / 2.0).max(0.0);
        let baseline = rect.y + half_leading + metrics.ascent;
        let thickness = (font_size / 14.0).round().max(1.0);
        let x = rect.x + x_offset;
        let mut push_line = |y: f32| {
            push_rect(list, x, y, rect.width, thickness, decoration_color, clip);
        };
        if decoration.overline {
            push_line(baseline - metrics.ascent);
        }
        if decoration.line_through {
            push_line(baseline - font_size * 0.3);
        }
        if decoration.underline {
            push_line(baseline + font_size * 0.1);
        }
    }
}
