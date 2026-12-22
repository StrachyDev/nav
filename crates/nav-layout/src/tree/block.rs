// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_css::{BoxSizing, Clear, Dimension, Display, FloatSide, Overflow, Position};

use crate::geometry::{Edges, Rect};

use super::{
    BoxId, BoxKind, ContainingBlock, FloatExclusion, LayoutTree, PendingPositioned, UsedEdges,
    apply_height_limits, clamp_width, collapse_margins, is_definite_height, resolve_block_height,
    resolve_content_width, used_line_height,
};

impl LayoutTree {
    pub(super) fn layout_root(&mut self, viewport_width: f32) {
        let Some(root) = self.root else {
            return;
        };
        let containing = ContainingBlock::from_viewport(viewport_width, self.viewport_height);
        self.layout_block(root, containing, 0.0);
    }

    pub(super) fn layout_block(&mut self, box_id: BoxId, containing: ContainingBlock, y: f32) {
        let top_margin = self.boxes[box_id.index()].style.margin.top.px();
        self.layout_block_with_margin(box_id, containing, y, top_margin);
    }

    /// Lays out a block-level box using an explicit used top margin, so that
    /// margins collapsed with a parent can be positioned outside of it.
    pub(super) fn layout_block_with_margin(
        &mut self,
        box_id: BoxId,
        containing: ContainingBlock,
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
    pub(super) fn layout_block_box(
        &mut self,
        box_id: BoxId,
        containing: ContainingBlock,
        y: f32,
        top_margin: f32,
    ) {
        self.calculate_block_width(box_id, containing);
        self.calculate_block_position(box_id, containing, y, top_margin);
        self.place_bfc_away_from_floats(box_id, containing, y, top_margin);
        if self.boxes[box_id.index()].is_flex() {
            self.layout_flex_children(box_id, containing);
        } else if self.boxes[box_id.index()].is_grid() {
            self.layout_grid_children(box_id);
        } else {
            self.layout_block_children(box_id, containing);
        }
    }

    pub(super) fn calculate_block_width(&mut self, box_id: BoxId, containing: ContainingBlock) {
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

    pub(super) fn calculate_block_position(
        &mut self,
        box_id: BoxId,
        containing: ContainingBlock,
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

    pub(super) fn layout_block_children(&mut self, box_id: BoxId, containing: ContainingBlock) {
        if self.boxes[box_id.index()].is_table() {
            self.layout_table_children(box_id, containing);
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
        // Determine definite height for this box (used for % height children).
        let (own_height_definite, own_content_height_for_children) = {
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
                        own_content_height_for_children,
                        own_height_definite,
                    );
                    laid_out.extend(fragments);
                    cursor_y = end_y;
                    // A line box separates the margins on either side.
                    pending_margin = 0.0;
                }
                let style = self.boxes[child.index()].style.clone();
                if style.float != FloatSide::None {
                    let float_y = cursor_y + self.effective_top_margin(child);
                    let child_cb = ContainingBlock {
                        x: content_x,
                        y: float_y,
                        width: content_width,
                        height: own_content_height_for_children,
                        height_definite: own_height_definite,
                    };
                    self.layout_block(child, child_cb, float_y);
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
                let child_containing = ContainingBlock {
                    x: content_x,
                    y: child_y,
                    width: content_width,
                    height: own_content_height_for_children,
                    height_definite: own_height_definite,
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
            // A BFC also contains its floats for auto-height purposes.
            if self.establishes_bfc(box_id) {
                let content_y = self.boxes[box_id.index()].content.y;
                let float_bottom = self.float_exclusions[inherited_float_count..]
                    .iter()
                    .map(|f| (f.rect.y + f.rect.height - content_y).max(0.0))
                    .fold(0.0f32, f32::max);
                cursor_y = cursor_y.max(content_y + float_bottom);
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
                    own_content_height_for_children,
                    own_height_definite,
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
                own_content_height_for_children,
                own_height_definite,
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
        b.children = laid_out;
        let static_x = b.content.x;
        let static_y = content_y;
        self.defer_out_of_flow_children(box_id, out_of_flow, static_x, static_y);
    }

    /// Returns whether the box establishes a block formatting context.
    pub(super) fn establishes_bfc(&self, box_id: BoxId) -> bool {
        self.boxes[box_id.index()].establishes_block_formatting_context()
    }

    fn place_bfc_away_from_floats(
        &mut self,
        box_id: BoxId,
        containing: ContainingBlock,
        y: f32,
        top_margin: f32,
    ) {
        let b = &self.boxes[box_id.index()];
        let style = &b.style;
        if style.float != FloatSide::None || style.position.is_out_of_flow() {
            return;
        }
        // establishes_bfc() also includes floats/out-of-flow; we excluded those.
        if !self.establishes_bfc(box_id) {
            return;
        }

        let border_top = y + top_margin;
        let probe_h = 1.0f32;
        let mut left_bound = containing.x;
        let mut right_bound = containing.x + containing.width;
        for float in &self.float_exclusions {
            if float.rect.y >= border_top + probe_h
                || float.rect.y + float.rect.height <= border_top
            {
                continue;
            }
            match float.side {
                FloatSide::Left => left_bound = left_bound.max(float.rect.x + float.rect.width),
                FloatSide::Right => right_bound = right_bound.min(float.rect.x),
                FloatSide::None => {}
            }
        }
        if right_bound < left_bound {
            right_bound = left_bound;
        }

        let b = &mut self.boxes[box_id.index()];
        let border_left = containing.x + b.margin.left;
        let extra_h = b.padding.horizontal() + b.border.horizontal();
        let border_width = b.content.width + extra_h;
        let available = (right_bound - left_bound).max(0.0);

        // Shrink border box if it doesn't fit between floats.
        if border_width > available {
            b.content.width = (available - extra_h).max(0.0);
        }

        // Shift border box so it doesn't overlap floats.
        let new_border_left = if border_left < left_bound {
            left_bound
        } else {
            border_left
        };
        let new_border_width = b.content.width + extra_h;
        let new_border_left = if new_border_left + new_border_width > right_bound {
            (right_bound - new_border_width).max(left_bound)
        } else {
            new_border_left
        };

        let delta = new_border_left - border_left;
        if delta.abs() > 0.01 {
            b.content.x += delta;
        }
    }

    pub(super) fn clearance_y(&self, clear: Clear, y: f32) -> f32 {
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
}
