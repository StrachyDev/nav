// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;

use nav_css::{BoxSizing, Dimension, Display, FloatSide, Overflow, Position};

use crate::geometry::{Edges, Rect};

use super::{BoxId, BoxKind, LayoutTree, PendingPositioned, UsedEdges, resolve_block_height};

impl LayoutTree {
    pub(super) fn is_out_of_flow(&self, box_id: BoxId) -> bool {
        self.boxes[box_id.index()].style.position.is_out_of_flow()
    }

    /// Returns the first in-flow child, skipping absolutely positioned ones.
    pub(super) fn first_in_flow_child(&self, box_id: BoxId) -> Option<BoxId> {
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
    pub(super) fn last_in_flow_child(&self, box_id: BoxId) -> Option<BoxId> {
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
    pub(super) fn establishes_formatting_context(&self, box_id: BoxId) -> bool {
        let b = &self.boxes[box_id.index()];
        b.style.position.is_out_of_flow()
            || !matches!(b.kind, BoxKind::Block | BoxKind::AnonymousBlock)
            || b.style.overflow != Overflow::Visible
            || b.style.overflow_x != Overflow::Visible
            || b.style.overflow_y != Overflow::Visible
    }

    /// Returns whether the box's top margin collapses with its first child's.
    pub(super) fn collapses_top_with_first_child(&self, box_id: BoxId) -> bool {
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
    pub(super) fn collapses_bottom_with_last_child(&self, box_id: BoxId) -> bool {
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
    pub(super) fn effective_top_margin(&self, box_id: BoxId) -> f32 {
        let own = self.boxes[box_id.index()].style.margin.top.px();
        if !self.collapses_top_with_first_child(box_id) {
            return own;
        }
        match self.first_in_flow_child(box_id) {
            Some(child) => super::collapse_margins(own, self.effective_top_margin(child)),
            None => own,
        }
    }

    /// The margin actually applied below a box, including margins collapsed
    /// from its last-child chain.
    pub(super) fn effective_bottom_margin(&self, box_id: BoxId) -> f32 {
        let own = self.boxes[box_id.index()].style.margin.bottom.px();
        if !self.collapses_bottom_with_last_child(box_id) {
            return own;
        }
        match self.last_in_flow_child(box_id) {
            Some(child) => super::collapse_margins(own, self.effective_bottom_margin(child)),
            None => own,
        }
    }

    /// Returns whether a block's top and bottom margins collapse through it.
    ///
    /// This mirrors the CSS condition for a self-collapsing box: no border or
    /// padding, an auto (or zero) height and no content height.
    pub(super) fn collapses_through_margins(&self, box_id: BoxId) -> bool {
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
    pub(super) fn build_parent_map(&mut self) {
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
    pub(super) fn containing_block_for(&self, box_id: BoxId) -> Rect {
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
    pub(super) fn defer_out_of_flow_children(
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
    pub(super) fn flush_positioned(&mut self) {
        let mut index = 0;
        while index < self.pending.len() {
            let pending = self.pending[index];
            index += 1;
            let containing = self.containing_block_for(pending.id);
            self.layout_out_of_flow_box(pending.id, containing, pending.static_x, pending.static_y);
        }
    }

    pub(super) fn layout_out_of_flow_box(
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
    pub(super) fn apply_relative_offsets(&mut self) {
        if let Some(root) = self.root {
            self.apply_relative_offsets_recursive(root);
        }
    }

    pub(super) fn apply_relative_offsets_recursive(&mut self, box_id: BoxId) {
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
}
