// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use super::{BoxId, LayoutBox, LayoutTree};

/// One laid-out grid item, with its auto-placement coordinates.
pub(super) struct GridItem {
    pub(super) id: BoxId,
    pub(super) row: usize,
    pub(super) row_span: usize,
    pub(super) column: usize,
    pub(super) column_span: usize,
    pub(super) outer_height: f32,
    pub(super) auto_height: bool,
    pub(super) replaced: bool,
    pub(super) text: bool,
    pub(super) stretch: bool,
    pub(super) justify: AlignItems,
}

use crate::geometry::Rect;
use nav_css::{
    AlignItems, AlignSelf, GridAutoFlow, GridPlacement, JustifyContent, TrackBreadth, TrackSize,
};

pub(super) const MAX_GENERATED_GRID_TRACKS: usize = 64;

/// A fixed-size contribution of one track, used to count `auto-fill`
/// repetitions. Flexible tracks (`fr`, `auto`) have no definite size.
pub(super) fn breadth_extent(breadth: TrackBreadth, available: f32) -> Option<f32> {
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
pub(super) fn repeat_extent(track: &TrackSize, available: f32) -> Option<f32> {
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
pub(super) fn expand_auto_repeat(tracks: &[TrackSize], available: f32, gap: f32) -> Vec<TrackSize> {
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
pub(super) fn column_base_and_weight(track: &TrackSize, available: f32) -> (f32, f32, Option<f32>) {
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
pub(super) fn row_base_and_fr(track: &TrackSize, available: f32) -> (f32, f32) {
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
pub(super) fn resolve_grid_columns(tracks: &[TrackSize], available: f32, gap: f32) -> Vec<f32> {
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
pub(super) struct GridItemPlacement {
    /// Definite row start and span.
    pub(super) row: Option<(usize, usize)>,
    /// Definite column start and span.
    pub(super) column: Option<(usize, usize)>,
    /// Span used when one axis is auto-placed.
    pub(super) row_span: usize,
    pub(super) column_span: usize,
}

/// Converts a CSS placement to a definite start index and span.
///
/// Negative line numbers count backwards from the last line, so `-1` is the
/// line after the last track. `allow_growth` lets row placements create
/// implicit rows; columns stay within the explicit column count.
pub(super) fn resolve_grid_axis(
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
pub(super) fn resolve_grid_area(
    areas: &[Vec<Box<str>>],
    name: &str,
) -> Option<(usize, usize, usize, usize)> {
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

pub(super) fn ensure_grid_rows(occupied: &mut Vec<Vec<bool>>, columns: usize, rows: usize) {
    while occupied.len() < rows {
        occupied.push(vec![false; columns]);
    }
}

pub(super) fn grid_cells_free(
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

pub(super) fn occupy_grid_cells(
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
pub(super) fn first_free_grid_cell(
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
pub(super) fn place_grid_items(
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

pub(super) fn track_offsets(tracks: &[f32], gap: f32) -> Vec<f32> {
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
pub(super) fn grid_column_distribution(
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
