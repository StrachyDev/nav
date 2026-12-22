// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::{HashMap, HashSet};

use nav_css::{BoxSizing, Dimension, Display, Overflow, Position, TextAlign};

use crate::geometry::{Edges, Rect};

use super::{
    BoxId, BoxKind, LayoutTree, UsedEdges, apply_height_limits, resolve_block_height,
    resolve_content_width,
};

impl LayoutTree {
    /// The cells of every row in a table, expanding row groups in order.
    /// A cell directly under the table (or a group) forms its own row.
    pub(super) fn table_grid_rows(&self, table_id: BoxId) -> Vec<Vec<BoxId>> {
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
    pub(super) fn table_placements(
        &self,
        rows: &[Vec<BoxId>],
    ) -> (Vec<Vec<(BoxId, usize)>>, usize) {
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

    pub(super) fn table_cell_outer_width(
        &self,
        cell: BoxId,
        intrinsic: f32,
        available: f32,
    ) -> f32 {
        let cell_box = &self.boxes[cell.index()];
        let extra = UsedEdges::from_style(&cell_box.style, available.max(0.0)).horizontal_extra();
        let specified = match cell_box.style.width {
            Dimension::Px(value) => {
                let w = if cell_box.style.box_sizing == BoxSizing::BorderBox {
                    value.max(0.0)
                } else {
                    (value + extra).max(0.0)
                };
                Some(w)
            }
            Dimension::Percent(pct) if available.is_finite() && available > 0.0 => {
                let value = available * (pct / 100.0);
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
    pub(super) fn table_column_limits(
        &self,
        _rows: &[Vec<BoxId>],
        placements: &[Vec<(BoxId, usize)>],
        columns: usize,
        available: f32,
    ) -> (Vec<f32>, Vec<f32>) {
        let mut min = vec![0.0f32; columns];
        let mut max = vec![0.0f32; columns];
        for placed in placements {
            for &(cell, column) in placed {
                let cell_box = &self.boxes[cell.index()];
                let min_outer = self.table_cell_outer_width(
                    cell,
                    self.min_content_width(&cell_box.children),
                    available,
                );
                let max_outer = self.table_cell_outer_width(
                    cell,
                    self.preferred_content_width(cell),
                    available,
                );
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
    pub(super) fn table_preferred_width(&self, table_id: BoxId) -> f32 {
        let rows = self.table_grid_rows(table_id);
        let (placements, columns) = self.table_placements(&rows);
        let (_, max) = self.table_column_limits(&rows, &placements, columns, 0.0);
        max.iter().sum()
    }

    /// Column widths for a definite table content width. When there is extra
    /// space, grow columns proportionally to their max-content widths. When
    /// space is short, shrink columns toward their min-content floors
    /// proportionally to the shrink room, so narrow columns don't get squeezed
    /// below unbreakable content.
    pub(super) fn table_column_widths(
        &self,
        rows: &[Vec<BoxId>],
        placements: &[Vec<(BoxId, usize)>],
        columns: usize,
        available: f32,
    ) -> Vec<f32> {
        if columns == 0 {
            return Vec::new();
        }
        let (min, max) = self.table_column_limits(rows, placements, columns, available);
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
    pub(super) fn layout_table_cell(
        &mut self,
        cell: BoxId,
        outer_x: f32,
        outer_w: f32,
        y: f32,
    ) -> f32 {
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
        self.layout_block_children(
            cell,
            super::ContainingBlock {
                x: outer_x,
                y,
                width: outer_w,
                height: 0.0,
                height_definite: false,
            },
        );
        let b = &self.boxes[cell.index()];
        b.content.height + edges.vertical_extra()
    }

    /// Lays out a table row at `y`; returns its height. Cells with a row
    /// span are recorded in `spans` for height adjustment after all rows.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn layout_table_row(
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
    pub(super) fn layout_table_children(
        &mut self,
        table_id: BoxId,
        containing: super::ContainingBlock,
    ) {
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
        let (own_height_definite, own_content_height_for_children) = {
            let b = &self.boxes[table_id.index()];
            let extra_v = b.padding.vertical() + b.border.vertical();
            match b.style.height {
                nav_css::Dimension::Px(v) => {
                    let h = match b.style.box_sizing {
                        nav_css::BoxSizing::ContentBox => v,
                        nav_css::BoxSizing::BorderBox => (v - extra_v).max(0.0),
                    };
                    (true, h.max(0.0))
                }
                nav_css::Dimension::Percent(pct) if containing.height_definite => {
                    let v = containing.height * pct / 100.0;
                    let h = match b.style.box_sizing {
                        nav_css::BoxSizing::ContentBox => v,
                        nav_css::BoxSizing::BorderBox => (v - extra_v).max(0.0),
                    };
                    (true, h.max(0.0))
                }
                _ => (false, 0.0),
            }
        };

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
                    let child_containing = super::ContainingBlock::new(
                        content_x,
                        cursor_y,
                        content_width,
                        own_content_height_for_children,
                        own_height_definite,
                    );
                    self.layout_block_with_margin(child, child_containing, cursor_y, top_margin);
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
        let extra_v = b.padding.vertical() + b.border.vertical();
        let unclamped = resolve_block_height(
            &b.style,
            auto_height,
            containing.height,
            containing.height_definite,
            extra_v,
        );
        let height = apply_height_limits(&b.style, unclamped, self.viewport_height);
        b.content.height = height;
        b.height_definite = super::is_definite_height(&b.style, containing.height_definite);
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
    pub(super) fn layout_stray_cell(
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

    pub(super) fn align_inline_run(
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
}
