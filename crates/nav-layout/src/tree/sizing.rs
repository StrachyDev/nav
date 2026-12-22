// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_css::{
    AlignSelf, BoxSizing, ComputedStyle, Dimension, FlexWrap, JustifyContent, MaxHeight, MinHeight,
};

use super::{BoxId, UsedEdges, clamp_width};
use crate::geometry::Edges;

/// One laid-out flex item, in the coordinates used for main-axis placement.
pub(super) struct FlexItem {
    pub(super) id: BoxId,
    pub(super) outer_width: f32,
    pub(super) outer_height: f32,
    pub(super) has_auto_height: bool,
    pub(super) replaced: bool,
    pub(super) text: bool,
    pub(super) grow: f32,
    pub(super) shrink: f32,
    pub(super) align_self: AlignSelf,
    pub(super) order: i32,
}

/// Partitions flex items into lines along the main axis.
///
/// Wrapping only applies when the container has a definite main size, matching
/// CSS: a column container with an automatic height grows instead of wrapping.
pub(super) fn partition_flex_lines(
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
pub(super) fn flex_container_height(
    style: &ComputedStyle,
    auto_height: f32,
    containing_width: f32,
) -> f32 {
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
pub(super) fn justify_offsets(justify: JustifyContent, free: f32, count: usize) -> (f32, f32) {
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
pub(super) fn resolve_content_width(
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
pub(super) fn collapse_margins(first: f32, second: f32) -> f32 {
    first.max(second).max(0.0) + first.min(second).min(0.0)
}

/// Resolves the used content height once children have been laid out.
///
/// Percentage heights resolve only when the containing block height is definite
/// (CSS2.2 §10.5). `extra_v` is border+padding vertical for border-box.
pub(super) fn resolve_block_height(
    style: &ComputedStyle,
    auto_height: f32,
    containing_height: f32,
    containing_height_definite: bool,
    extra_v: f32,
) -> f32 {
    let resolve = |value: f32| -> f32 {
        match style.box_sizing {
            BoxSizing::ContentBox => value,
            BoxSizing::BorderBox => (value - extra_v).max(0.0),
        }
    };
    let height = match style.height {
        Dimension::Px(value) => resolve(value),
        Dimension::Percent(pct) if containing_height_definite => {
            resolve(containing_height * pct / 100.0)
        }
        Dimension::Percent(_)
        | Dimension::Calc(_)
        | Dimension::Math { .. }
        | Dimension::Auto
        | Dimension::MinContent
        | Dimension::MaxContent => auto_height,
    };
    height.max(0.0)
}

/// Returns whether a computed height is definite for percentage-height
/// resolution of descendants.
pub(super) fn is_definite_height(style: &ComputedStyle, containing_height_definite: bool) -> bool {
    match style.height {
        Dimension::Px(_) => true,
        Dimension::Percent(_) => containing_height_definite,
        _ => false,
    }
}

/// Applies `max-height` then `min-height`, as CSS resolves the minimum last.
pub(super) fn apply_height_limits(style: &ComputedStyle, height: f32, viewport_height: f32) -> f32 {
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
