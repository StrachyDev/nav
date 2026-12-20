// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;
use std::sync::Arc;

use nav_css::{Color, TextDecoration};
use nav_layout::{LayoutBox, LayoutTree, Rect};

use super::background::paint_background;
use super::border::{paint_border, paint_outline};
use super::content::{paint_form_control, paint_image, paint_text};
use super::items::DisplayList;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PaintMode {
    /// Paint the box and its subtree atomically (used for floats/positioned/inline).
    Normal,
    /// Paint only block backgrounds/borders/outline of in-flow block-level boxes.
    BlockDecorations,
    /// Paint inline/replaced/text content of in-flow boxes (no block backgrounds/borders, no floats).
    InlineContent,
    /// Paint only floats (atomically) found inside in-flow block descendants.
    FloatsOnly,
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

pub(super) fn apply_opacity(color: Color, opacity: f32) -> Color {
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
/// in-flow block-level, non-positioned floats, in-flow inline-level,
/// positioned `z-index: auto`/0, then positive `z-index` ascending.
///
/// This is a pragmatic approximation of CSS 2.1 Appendix E. Each child subtree
/// is still painted atomically, so inline content nested inside an in-flow block
/// cannot be separated from that block's background/border. The layer split
/// still fixes the common case (a later in-flow block border painting over an
/// earlier float) while keeping inline-level siblings above floats.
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
            let floating = !positioned && child.style().float != nav_css::FloatSide::None;
            let inline_level = !positioned && !floating && child.is_inline_level();
            let z_index = child.z_index();
            let participates = z_index.is_some() && (positioned || items_are_flex_or_grid);
            let (layer, z) = match (participates, z_index) {
                (true, Some(z)) if z < 0 => (0, z),
                (true, Some(z)) if z > 0 => (5, z),
                (true, _) => (4, 0),
                (false, _) if positioned => (4, 0),
                (false, _) if floating => (2, 0),
                (false, _) if inline_level => (3, 0),
                (false, _) => (1, 0),
            };
            (layer, z, child_id)
        })
        .collect();
    // Stable sort: tree order breaks ties within each layer.
    keyed.sort_by_key(|&(layer, z, _)| (layer, z));
    keyed.into_iter().map(|(_, _, child_id)| child_id).collect()
}

fn establishes_bfc_for_paint(layout: &LayoutTree, id: nav_layout::BoxId) -> bool {
    let Some(b) = layout.get(id) else { return false; };
    let s = b.style();
    s.overflow != nav_css::Overflow::Visible
        || s.overflow_x != nav_css::Overflow::Visible
        || s.overflow_y != nav_css::Overflow::Visible
        || s.float != nav_css::FloatSide::None
        || s.position.is_out_of_flow()
        || b.is_flex()
        || b.is_grid()
        || b.is_table_cell()
        || matches!(s.display, nav_css::Display::InlineBlock | nav_css::Display::FlowRoot)
}

fn has_float_descendant(layout: &LayoutTree, id: nav_layout::BoxId) -> bool {
    let Some(b) = layout.get(id) else { return false; };
    for &child in b.children() {
        let Some(c) = layout.get(child) else { continue; };
        let positioned = c.style().position.is_positioned();
        let floating = !positioned && c.style().float != nav_css::FloatSide::None;
        if floating {
            return true;
        }
        if positioned || c.is_inline_level() {
            continue;
        }
        // Floats inside a BFC are contained by it.
        if establishes_bfc_for_paint(layout, child) {
            continue;
        }
        if has_float_descendant(layout, child) {
            return true;
        }
    }
    false
}

pub(super) fn paint_box(
    layout: &LayoutTree,
    id: nav_layout::BoxId,
    list: &mut DisplayList,
    context: PaintContext<'_>,
) {
    paint_box_mode(layout, id, list, context, PaintMode::Normal);
}

fn paint_box_mode(
    layout: &LayoutTree,
    id: nav_layout::BoxId,
    list: &mut DisplayList,
    context: PaintContext<'_>,
    mode: PaintMode,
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
        match mode {
            PaintMode::Normal | PaintMode::BlockDecorations => {
                paint_background(layout_box, list, context.clip, context.x_offset, opacity);
                paint_border(layout_box, list, context.clip, context.x_offset, opacity);
                paint_outline(layout_box, list, context.clip, context.x_offset, opacity);
            }
            PaintMode::InlineContent | PaintMode::FloatsOnly => {}
        }
        match mode {
            PaintMode::Normal | PaintMode::InlineContent => {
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
            PaintMode::BlockDecorations | PaintMode::FloatsOnly => {}
        }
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

    match mode {
        PaintMode::BlockDecorations => {
            // Only block-level in-flow descendants contribute block decorations.
            for &child in layout_box.children() {
                let Some(child_box) = layout.get(child) else { continue; };
                let positioned = child_box.style().position.is_positioned();
                let floating = !positioned && child_box.style().float != nav_css::FloatSide::None;
                if !positioned && !floating && !child_box.is_inline_level() {
                    paint_box_mode(layout, child, list, child_context, PaintMode::BlockDecorations);
                }
            }
        }
        PaintMode::InlineContent => {
            for child in stacking_order(layout, layout_box) {
                let Some(child_box) = layout.get(child) else { continue; };
                let positioned = child_box.style().position.is_positioned();
                let floating = !positioned && child_box.style().float != nav_css::FloatSide::None;
                if floating {
                    // Painted by FloatsOnly phase.
                    continue;
                } else if positioned || child_box.is_inline_level() {
                    paint_box_mode(layout, child, list, child_context, PaintMode::Normal);
                } else {
                    paint_box_mode(layout, child, list, child_context, PaintMode::InlineContent);
                }
            }
        }
        PaintMode::FloatsOnly => {
            for &child in layout_box.children() {
                let Some(child_box) = layout.get(child) else { continue; };
                let positioned = child_box.style().position.is_positioned();
                let floating = !positioned && child_box.style().float != nav_css::FloatSide::None;
                if floating {
                    paint_box_mode(layout, child, list, child_context, PaintMode::Normal);
                } else if !positioned && !child_box.is_inline_level() {
                    // Recurse into non-BFC in-flow blocks to find nested floats.
                    if !establishes_bfc_for_paint(layout, child) {
                        paint_box_mode(layout, child, list, child_context, PaintMode::FloatsOnly);
                    }
                }
            }
        }
        PaintMode::Normal => {
            // Appendix E-inspired phase split for in-flow children:
            // block decorations, then floats, then inline content, then positioned.
            // Enabled when a float is present (directly or nested in a non-BFC block),
            // because floats force the category ordering that Appendix E requires.
            let ordered = stacking_order(layout, layout_box);
            let has_float = ordered.iter().any(|&child| {
                layout.get(child).is_some_and(|c| {
                    let positioned = c.style().position.is_positioned();
                    let floating = !positioned && c.style().float != nav_css::FloatSide::None;
                    if floating {
                        return true;
                    }
                    !positioned && !c.is_inline_level() && has_float_descendant(layout, child)
                })
            });
            if !has_float {
                for child in ordered {
                    paint_box_mode(layout, child, list, child_context, PaintMode::Normal);
                }
                return;
            }

            let mut in_flow_blocks: Vec<nav_layout::BoxId> = Vec::new();
            for &child in &ordered {
                let Some(child_box) = layout.get(child) else { continue; };
                let positioned = child_box.style().position.is_positioned();
                let floating = !positioned && child_box.style().float != nav_css::FloatSide::None;
                let is_inline = child_box.is_inline_level();
                let z_index = child_box.z_index();
                let participates = z_index.is_some()
                    && (positioned || layout_box.is_flex() || layout_box.is_grid());
                let negative_z = matches!((participates, z_index), (true, Some(z)) if z < 0);
                let is_plain_in_flow_block =
                    !positioned && !floating && !is_inline && !participates;
                let bfc = is_plain_in_flow_block && establishes_bfc_for_paint(layout, child);
                if negative_z {
                    paint_box_mode(layout, child, list, child_context, PaintMode::Normal);
                } else if is_plain_in_flow_block && !bfc {
                    in_flow_blocks.push(child);
                }
                // BFC in-flow blocks are painted atomically in phase 2.
            }
            // 1) In-flow block backgrounds/borders (before floats).
            for &child in &in_flow_blocks {
                paint_box_mode(layout, child, list, child_context, PaintMode::BlockDecorations);
            }
            // 2) Floats (including nested) and inline-level in-flow content.
            for &child in &ordered {
                let Some(child_box) = layout.get(child) else { continue; };
                let positioned = child_box.style().position.is_positioned();
                let floating = !positioned && child_box.style().float != nav_css::FloatSide::None;
                let is_inline = child_box.is_inline_level();
                let z_index = child_box.z_index();
                let participates = z_index.is_some()
                    && (positioned || layout_box.is_flex() || layout_box.is_grid());
                let negative_z = matches!((participates, z_index), (true, Some(z)) if z < 0);
                let is_plain_in_flow_block =
                    !positioned && !floating && !is_inline && !participates;
                let bfc = is_plain_in_flow_block && establishes_bfc_for_paint(layout, child);
                if negative_z || positioned {
                    continue;
                }
                if floating || is_inline || participates || bfc {
                    paint_box_mode(layout, child, list, child_context, PaintMode::Normal);
                } else if is_plain_in_flow_block {
                    // Descend to paint floats nested inside this in-flow block.
                    paint_box_mode(layout, child, list, child_context, PaintMode::FloatsOnly);
                }
            }
            // 3) Inline/text content of in-flow blocks (floats already painted).
            for &child in &in_flow_blocks {
                paint_box_mode(layout, child, list, child_context, PaintMode::InlineContent);
            }
            // 4) Positioned descendants.
            for &child in &ordered {
                let Some(child_box) = layout.get(child) else { continue; };
                let positioned = child_box.style().position.is_positioned();
                let z_index = child_box.z_index();
                let participates = z_index.is_some()
                    && (positioned || layout_box.is_flex() || layout_box.is_grid());
                let negative_z = matches!((participates, z_index), (true, Some(z)) if z < 0);
                if positioned && !negative_z {
                    paint_box_mode(layout, child, list, child_context, PaintMode::Normal);
                }
            }
        }
    }
}

pub(super) fn translate_x(rect: Rect, offset: f32) -> Rect {
    Rect {
        x: rect.x + offset,
        ..rect
    }
}

pub(super) fn intersect_overflow_clip(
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

pub(super) fn intersect_clip(parent: Option<Rect>, rect: Rect) -> Option<Rect> {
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
