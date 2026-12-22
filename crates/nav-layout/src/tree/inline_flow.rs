// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;

use nav_css::{BoxSizing, Display, TextAlign, VerticalAlign};

use crate::geometry::{Edges, Rect};

use super::{BoxId, InlineLayout, LayoutTree, UsedEdges, resolve_content_width};

impl LayoutTree {
    pub(super) fn layout_inline_children(
        &mut self,
        children: Vec<BoxId>,
        start_x: f32,
        start_y: f32,
        max_width: f32,
        text_align: TextAlign,
        max_lines: Option<usize>,
        first_line_indent: f32,
        cb_height: f32,
        cb_height_definite: bool,
    ) -> (Vec<BoxId>, f32) {
        let mut inline = InlineLayout::new(
            start_x,
            start_y,
            max_width,
            max_lines,
            self.float_exclusions.clone(),
            first_line_indent,
            cb_height,
            cb_height_definite,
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
    pub(super) fn apply_vertical_alignment(&mut self, roots: &[BoxId]) {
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

    pub(super) fn align_box_vertically(&mut self, id: BoxId, line_top: f32, line_bottom: f32) {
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

    pub(super) fn translate_subtree(&mut self, id: BoxId, delta: f32) {
        let children = {
            let b = &mut self.boxes[id.index()];
            b.content.y += delta;
            b.children.clone()
        };
        for child in children {
            self.translate_subtree(child, delta);
        }
    }

    pub(super) fn translate_subtree_by(&mut self, id: BoxId, dx: f32, dy: f32) {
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
}
