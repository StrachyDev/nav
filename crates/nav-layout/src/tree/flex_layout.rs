// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_css::{
    AlignItems, AlignSelf, BoxSizing, ComputedStyle, Dimension, Display, FlexDirection, FlexWrap,
    JustifyContent,
};

use crate::geometry::{Edges, Rect};

use super::{
    BoxId, BoxKind, FlexItem, LayoutTree, UsedEdges, clamp_width, collapse_margins,
    flex_container_height, justify_offsets, partition_flex_lines, resolve_content_width,
    used_line_height,
};

impl LayoutTree {
    pub(super) fn layout_flex_children(
        &mut self,
        box_id: BoxId,
        containing: super::ContainingBlock,
    ) {
        self.layout_flex_children_with_height(box_id, None, containing);
    }

    /// Lays out flex children, optionally with a content height imposed by a
    /// parent row's `align-items: stretch`.
    ///
    /// Stretching happens after a flex item's own children were measured, so a
    /// nested column container must be laid out again with its final height for
    /// `justify-content` to center its content.
    pub(super) fn layout_flex_children_with_height(
        &mut self,
        box_id: BoxId,
        forced_height: Option<f32>,
        containing: super::ContainingBlock,
    ) {
        let (style, mut children, content) = {
            let b = &self.boxes[box_id.index()];
            (b.style.clone(), b.children.clone(), b.content)
        };
        let (container_own_height_definite, container_own_height) = {
            let b = &self.boxes[box_id.index()];
            let extra_v = b.padding.vertical() + b.border.vertical();
            match b.style.height {
                Dimension::Px(v) => {
                    let h = match b.style.box_sizing {
                        BoxSizing::ContentBox => v,
                        BoxSizing::BorderBox => (v - extra_v).max(0.0),
                    };
                    (true, h.max(0.0))
                }
                Dimension::Percent(pct) if containing.height_definite => {
                    let v = containing.height * pct / 100.0;
                    let h = match b.style.box_sizing {
                        BoxSizing::ContentBox => v,
                        BoxSizing::BorderBox => (v - extra_v).max(0.0),
                    };
                    (true, h.max(0.0))
                }
                _ => (false, 0.0),
            }
        };
        let flex_container_cb = super::ContainingBlock::new(
            content.x,
            content.y,
            content.width,
            container_own_height,
            container_own_height_definite,
        );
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
            items.push(self.layout_flex_item(
                child,
                content,
                stretch,
                basis,
                None,
                is_row,
                flex_container_cb,
            ));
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
            let auto = total_main + gaps;
            match style.height {
                Dimension::Px(value) => {
                    let extra = if style.box_sizing == BoxSizing::BorderBox {
                        UsedEdges::from_style(&style, container_width).vertical_extra()
                    } else {
                        0.0
                    };
                    (value - extra).max(0.0)
                }
                Dimension::Percent(pct) if containing.height_definite => {
                    let extra = if style.box_sizing == BoxSizing::BorderBox {
                        UsedEdges::from_style(&style, container_width).vertical_extra()
                    } else {
                        0.0
                    };
                    (containing.height * pct / 100.0 - extra).max(0.0)
                }
                _ => auto,
            }
        };
        let main_size = if is_row {
            container_width
        } else {
            container_height
        };
        let main_size_definite = is_row
            || matches!(style.height, Dimension::Px(_))
            || (matches!(style.height, Dimension::Percent(_)) && containing.height_definite);

        let lines = partition_flex_lines(
            &items,
            style.flex_wrap,
            is_row,
            main_size,
            main_size_definite,
            main_gap,
        );
        self.apply_flex_main_sizes(
            box_id,
            &mut items,
            &lines,
            main_size,
            is_row,
            flex_container_cb,
        );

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
                        // Height is being made definite by stretch; pass through containing.
                        let item_cb = super::ContainingBlock::new(
                            self.boxes[item.id.index()].content.x,
                            self.boxes[item.id.index()].content.y,
                            self.boxes[item.id.index()].content.width,
                            height,
                            true,
                        );
                        self.layout_flex_children_with_height(item.id, Some(height), item_cb);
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
    pub(super) fn apply_flex_main_sizes(
        &mut self,
        box_id: BoxId,
        items: &mut [FlexItem],
        lines: &[Vec<usize>],
        main_size: f32,
        is_row: bool,
        container_cb: super::ContainingBlock,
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
                    container_cb,
                );
            }
        }
    }

    /// Returns the outer main size prescribed by `flex-basis`, if definite.
    ///
    /// Percentage bases only resolve against a definite main size, which is the
    /// container width for rows. Columns usually have an automatic height, so
    /// their percentage basis falls back to the item's content size.
    pub(super) fn initial_flex_basis(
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

    pub(super) fn layout_flex_item(
        &mut self,
        box_id: BoxId,
        container: Rect,
        stretch_width: bool,
        initial_main: Option<f32>,
        forced_main: Option<f32>,
        is_row: bool,
        container_cb: super::ContainingBlock,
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
            let (forced_w, forced_h) = if is_row {
                (forced_content, None)
            } else {
                (None, forced_content)
            };
            self.layout_replaced_with_forced_content_size(
                box_id,
                super::ContainingBlock::from_rect(container, false),
                container.y,
                false,
                forced_w,
                forced_h,
            );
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
                self.layout_flex_children(box_id, container_cb);
            } else {
                self.layout_block_children(box_id, container_cb);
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
}
