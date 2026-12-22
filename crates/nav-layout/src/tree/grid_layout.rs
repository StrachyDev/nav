// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;

use nav_css::{
    AlignItems, AlignSelf, BoxSizing, Dimension, Display, GridAutoFlow, GridPlacement,
    JustifyContent, Position, TrackSize,
};
use nav_dom::NodeId;

use crate::geometry::Rect;

use super::{
    BoxId, BoxKind, GridItem, GridItemPlacement, LayoutTree, MAX_GENERATED_GRID_TRACKS, UsedEdges,
    collapse_margins, ensure_grid_rows, expand_auto_repeat, first_free_grid_cell, grid_cells_free,
    grid_column_distribution, occupy_grid_cells, place_grid_items, resolve_content_width,
    resolve_grid_area, resolve_grid_axis, resolve_grid_columns, row_base_and_fr, track_offsets,
    used_line_height,
};

impl LayoutTree {
    pub(super) fn layout_grid_children(&mut self, box_id: BoxId) {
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

        // Preliminary row heights for definite tracks (% height resolution).
        let mut preliminary_row_heights = vec![0.0f32; row_count];
        let mut prelim_fr_weights = vec![0.0f32; row_count];
        let mut prelim_total_fr = 0.0f32;
        let mut prelim_fixed = 0.0f32;
        for (index, track) in row_tracks.iter().enumerate().take(row_count) {
            let (base, weight) = row_base_and_fr(track, row_available);
            preliminary_row_heights[index] = base;
            if weight > 0.0 {
                prelim_fr_weights[index] = weight;
                prelim_total_fr += weight;
            } else {
                prelim_fixed += base;
            }
        }
        if prelim_total_fr > 0.0 {
            if let Some(avail) = definite_height {
                let free = (avail - prelim_fixed).max(0.0);
                for i in 0..row_count {
                    if prelim_fr_weights[i] > 0.0 {
                        preliminary_row_heights[i] = free * prelim_fr_weights[i] / prelim_total_fr;
                    }
                }
            }
        }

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
            let row_definite_height = if row_span == 1 {
                match row_tracks.get(row) {
                    Some(TrackSize::Px(_)) => Some(preliminary_row_heights[row]),
                    Some(TrackSize::Fr(_)) if definite_height.is_some() => {
                        Some(preliminary_row_heights[row])
                    }
                    _ => None,
                }
            } else {
                None
            };
            let cell = Rect {
                x: content.x + column_offsets[column],
                y: content.y,
                width: cell_width,
                height: row_definite_height.unwrap_or(0.0),
            };
            let outer_height = self.layout_grid_item(id, cell, row_definite_height.is_some());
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
                    let extra = required - current;
                    let fr_total: f32 = fr_weights[item.row..item.row + span].iter().sum();
                    if fr_total > 0.0 {
                        for i in item.row..item.row + span {
                            if fr_weights[i] > 0.0 {
                                row_heights[i] += extra * fr_weights[i] / fr_total;
                            }
                        }
                    } else {
                        let share = extra / span as f32;
                        for height in &mut row_heights[item.row..item.row + span] {
                            *height += share;
                        }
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
    pub(super) fn layout_grid_item(&mut self, id: BoxId, cell: Rect, height_definite: bool) -> f32 {
        let kind = self.boxes[id.index()].kind.clone();
        match kind {
            BoxKind::Text(_) => self.layout_grid_text(id, cell),
            BoxKind::Image(_) => self.layout_replaced(
                id,
                super::ContainingBlock::from_rect(cell, height_definite),
                cell.y,
                false,
            ),
            _ => {
                let top_margin = self.boxes[id.index()].style.margin.top.px();
                self.layout_block_box(
                    id,
                    super::ContainingBlock::from_rect(cell, height_definite),
                    cell.y,
                    top_margin,
                );
            }
        }
        self.boxes[id.index()].margin_box().height
    }

    pub(super) fn layout_grid_text(&mut self, id: BoxId, cell: Rect) {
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
}
