// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;
use std::sync::Arc;

use nav_css::{
    BoxSizing, Dimension, Display, FloatSide, MaxHeight, Position, TextTransform, WhiteSpace,
};
use nav_dom::{Document, Element, NodeData, NodeId};
use nav_text::TextEngine;

use crate::geometry::{Edges, Rect};

use super::{
    BoxId, BoxKind, FloatExclusion, FormControl, LayoutBox, LayoutTree, PendingPositioned,
    UsedEdges, clamp_width, font_face, font_family, is_collapsible_space, normalize_text,
    resolve_content_width, text_style, tokenize_text, transform_text, used_line_height,
};

impl LayoutTree {
    pub(super) fn collect_text_boxes(&self, id: BoxId, out: &mut Vec<BoxId>, is_root: bool) {
        let layout_box = &self.boxes[id.index()];
        if layout_box.is_text() {
            out.push(id);
            return;
        }
        if !is_root && (layout_box.is_block() || layout_box.is_inline_block()) {
            return;
        }
        for &child in &layout_box.children {
            self.collect_text_boxes(child, out, false);
        }
    }

    pub(super) fn align_inline_boxes(
        &mut self,
        id: BoxId,
        offsets: &HashMap<i64, f32>,
        line_key: &impl Fn(f32) -> i64,
    ) {
        match self.boxes[id.index()].kind {
            BoxKind::Inline => {}
            _ => return,
        }

        let children = self.boxes[id.index()].children.clone();
        for child in children {
            self.align_inline_boxes(child, offsets, line_key);
        }

        let Some(offset) = self.first_text_offset(id, offsets, line_key) else {
            return;
        };
        let (content_x, content_y, line_height, children) = {
            let b = &self.boxes[id.index()];
            (
                b.content.x + offset,
                b.content.y,
                b.line_height,
                b.children.clone(),
            )
        };
        let mut right = content_x;
        let mut bottom = content_y;
        for child in children {
            let child = &self.boxes[child.index()];
            right = right.max(child.content.x + child.content.width);
            bottom = bottom.max(child.content.y + child.content.height);
        }
        let b = &mut self.boxes[id.index()];
        b.content.x = content_x;
        b.content.width = (right - content_x).max(0.0);
        b.content.height = (bottom - content_y).max(line_height);
    }

    pub(super) fn first_text_offset(
        &self,
        id: BoxId,
        offsets: &HashMap<i64, f32>,
        line_key: &impl Fn(f32) -> i64,
    ) -> Option<f32> {
        let layout_box = &self.boxes[id.index()];
        if layout_box.is_text() {
            return offsets.get(&line_key(layout_box.content.y)).copied();
        }
        if layout_box.is_block() {
            return None;
        }
        for &child in &layout_box.children {
            if let Some(offset) = self.first_text_offset(child, offsets, line_key) {
                return Some(offset);
            }
        }
        None
    }

    /// Tolerance for line-breaking width comparisons.
    ///
    /// Advancing token by token accumulates f32 rounding, so a line whose
    /// advances sum to exactly a max-content width can exceed it by a few
    /// ULPs and wrap spuriously.
    const LINE_BREAK_EPSILON: f32 = 0.01;

    pub(super) fn layout_text_box(
        &mut self,
        box_id: BoxId,
        inline: &mut InlineLayout,
        out: &mut Vec<BoxId>,
    ) {
        let (text, style, node) = {
            let b = &self.boxes[box_id.index()];
            let text = match &b.kind {
                BoxKind::Text(text) => text.clone(),
                _ => return,
            };
            (text, b.style.clone(), b.node)
        };

        let text_engine = Arc::clone(&self.text);
        let text_style = text_style(&style);
        let space_advance = text_engine.advance(' ', text_style) + style.word_spacing;
        let word_spacing = style.word_spacing;
        let line_h = used_line_height(&text_engine, &style);
        inline.ensure_band_for(line_h);
        let wraps = !matches!(style.white_space, WhiteSpace::Nowrap | WhiteSpace::Pre);
        let break_all = wraps && matches!(style.overflow_wrap, nav_css::OverflowWrap::BreakAll);
        let preserve_newlines = matches!(
            style.white_space,
            WhiteSpace::Pre | WhiteSpace::PreWrap | WhiteSpace::PreLine
        );
        let preserve_spaces = matches!(style.white_space, WhiteSpace::Pre | WhiteSpace::PreWrap);
        let limit = if wraps { inline.limit() } else { f32::INFINITY };

        let mut current = String::new();
        let mut current_width = 0.0f32;
        let mut fragment_x = inline.x;
        let mut fragment_y = inline.y;
        let mut target = Some(box_id);

        macro_rules! flush {
            () => {
                if !current.is_empty() {
                    let target = target.take().unwrap_or_else(|| {
                        let line_height = used_line_height(&self.text, &style);
                        self.push(LayoutBox {
                            node,
                            kind: BoxKind::Text(String::new()),
                            style: style.clone(),
                            content: Rect::ZERO,
                            padding: Edges::ZERO,
                            margin: Edges::ZERO,
                            border: Edges::ZERO,
                            children: Vec::new(),
                            line_height,
                            background_image_data: None,
                            mask_image_data: None,
                            col_span: 1,
                            row_span: 1,
                            form_control: None,
                        })
                    });
                    self.write_text_fragment(
                        target,
                        TextFragment {
                            text: std::mem::take(&mut current),
                            rect: Rect {
                                x: fragment_x,
                                y: fragment_y,
                                width: current_width,
                                height: line_h,
                            },
                        },
                        out,
                    );
                    inline.line_height = inline.line_height.max(line_h);
                }
            };
        }

        for token in tokenize_text(&text, preserve_spaces, preserve_newlines) {
            if preserve_newlines && token == "\n" {
                flush!();
                inline.x = inline.start_x;
                inline.y += inline.line_height.max(line_h);
                inline.line_height = line_h;
                inline.pending_space = false;
                fragment_x = inline.x;
                fragment_y = inline.y;
                continue;
            }

            if token.chars().all(is_collapsible_space) {
                if preserve_spaces {
                    // Emit spaces literally.
                    for ch in token.chars() {
                        let ch = if ch == '\t' { ' ' } else { ch };
                        let mut adv = text_engine.advance(ch, text_style);
                        if is_collapsible_space(ch) {
                            adv += word_spacing;
                        }
                        if wraps
                            && inline.x > inline.start_x
                            && inline.x + adv > limit + Self::LINE_BREAK_EPSILON
                        {
                            flush!();
                            if !inline.can_wrap() {
                                return;
                            }
                            inline.wrap();
                            fragment_x = inline.x;
                            fragment_y = inline.y;
                        }
                        if current.is_empty() {
                            fragment_x = inline.x;
                            fragment_y = inline.y;
                            current_width = 0.0;
                        }
                        current.push(ch);
                        current_width += adv;
                        inline.x += adv;
                        inline.line_height = inline.line_height.max(line_h);
                    }
                } else {
                    inline.pending_space = true;
                }
                continue;
            }

            let token_width = text_engine.text_width(&token, text_style);
            let space_width =
                if !preserve_spaces && inline.pending_space && inline.x > inline.start_x {
                    space_advance
                } else {
                    0.0
                };

            if wraps
                && inline.x > inline.start_x
                && inline.x + space_width + token_width > limit + Self::LINE_BREAK_EPSILON
            {
                flush!();
                if !inline.can_wrap() {
                    return;
                }
                inline.wrap();
            } else if space_width > 0.0 {
                if current.is_empty() {
                    fragment_x = inline.x;
                    fragment_y = inline.y;
                    current_width = 0.0;
                }
                current.push(' ');
                current_width += space_width;
                inline.x += space_width;
                inline.line_height = inline.line_height.max(line_h);
            }
            inline.pending_space = false;

            if wraps
                && inline.x > inline.start_x
                && inline.x + token_width > limit + Self::LINE_BREAK_EPSILON
            {
                flush!();
                if !inline.can_wrap() {
                    return;
                }
                inline.wrap();
            }

            // A word joined by non-breaking spaces must never be split, even
            // when it is wider than its container. Let it overflow instead.
            // `word-break: break-all` also breaks tokens that do not fit the
            // current line once we've moved to the start of a line.
            let unbreakable = token.chars().any(|ch| ch == '\u{a0}' || ch == '\u{202f}');
            let emergency_break = matches!(
                style.overflow_wrap,
                nav_css::OverflowWrap::Anywhere | nav_css::OverflowWrap::BreakWord
            );
            if wraps
                && !unbreakable
                && inline.max_width > 0.0
                && inline.x <= inline.start_x
                && (token_width > inline.max_width
                    || ((break_all || emergency_break)
                        && token_width > limit + Self::LINE_BREAK_EPSILON))
            {
                for ch in token.chars() {
                    let advance = text_engine.advance(ch, text_style);
                    if inline.x > inline.start_x
                        && inline.x + advance > limit + Self::LINE_BREAK_EPSILON
                        && !current.is_empty()
                    {
                        flush!();
                        if !inline.can_wrap() {
                            return;
                        }
                        inline.wrap();
                    }
                    if current.is_empty() {
                        fragment_x = inline.x;
                        fragment_y = inline.y;
                        current_width = 0.0;
                    }
                    current.push(ch);
                    current_width += advance;
                    inline.x += advance;
                    inline.line_height = inline.line_height.max(line_h);
                }
                continue;
            }

            if current.is_empty() {
                fragment_x = inline.x;
                fragment_y = inline.y;
                current_width = 0.0;
            }
            current.push_str(&token);
            current_width += token_width;
            inline.x += token_width;
            inline.line_height = inline.line_height.max(line_h);
        }

        flush!();
    }

    pub(super) fn write_text_fragment(
        &mut self,
        target: BoxId,
        fragment: TextFragment,
        out: &mut Vec<BoxId>,
    ) {
        let b = &mut self.boxes[target.index()];
        b.kind = BoxKind::Text(fragment.text);
        b.content = fragment.rect;
        b.padding = Edges::ZERO;
        b.border = Edges::ZERO;
        b.margin = Edges::ZERO;
        b.children.clear();
        out.push(target);
    }

    pub(super) fn layout_inline_child(
        &mut self,
        box_id: BoxId,
        inline: &mut InlineLayout,
        out: &mut Vec<BoxId>,
    ) {
        match self.boxes[box_id.index()].kind.clone() {
            BoxKind::Text(_) => self.layout_text_box(box_id, inline, out),
            BoxKind::LineBreak => {
                let line_h = self.boxes[box_id.index()].line_height;
                if inline.line_height <= 0.0 {
                    inline.line_height = line_h;
                }
                inline.wrap();
                out.push(box_id);
            }
            BoxKind::Inline | BoxKind::AnonymousBlock => {
                self.layout_inline_box(box_id, inline, out);
            }
            BoxKind::InlineBlock => {
                self.layout_inline_block(box_id, inline, out);
            }
            // Table boxes in an inline context (inline-table, or stray
            // rows/cells) are laid out atomically like inline-blocks; the
            // table container itself redirects to table layout inside.
            BoxKind::Table | BoxKind::TableRow | BoxKind::TableRowGroup | BoxKind::TableCell => {
                self.layout_inline_block(box_id, inline, out);
            }
            BoxKind::Flex | BoxKind::Grid
                if self.boxes[box_id.index()].is_inline_level_container() =>
            {
                self.layout_inline_block(box_id, inline, out);
            }
            BoxKind::Image(_) => {
                let containing = Rect {
                    x: inline.start_x,
                    y: inline.y,
                    width: inline.max_width.max(0.0),
                    height: 0.0,
                };
                self.layout_replaced(box_id, containing, inline.y, true);
                let margin_box = self.boxes[box_id.index()].margin_box();
                if inline.x > inline.start_x && margin_box.x + margin_box.width > inline.limit() {
                    inline.wrap();
                    let containing = Rect {
                        x: inline.start_x,
                        y: inline.y,
                        width: inline.max_width.max(0.0),
                        height: 0.0,
                    };
                    self.layout_replaced(box_id, containing, inline.y, true);
                }
                let margin_box = self.boxes[box_id.index()].margin_box();
                // A replaced inline sits on the baseline with its bottom
                // margin edge, so the line also reserves the font's descent
                // below it. This is what gives a header logo its leading.
                let descent = self
                    .text
                    .line_metrics(text_style(&self.boxes[box_id.index()].style))
                    .descent
                    .ceil();
                // Place image at the current inline cursor.
                let dx = inline.x - margin_box.x;
                let dy = inline.y - margin_box.y;
                let b = &mut self.boxes[box_id.index()];
                b.content.x += dx;
                b.content.y += dy;
                let margin_box = b.margin_box();
                inline.x = margin_box.x + margin_box.width;
                inline.line_height = inline.line_height.max(margin_box.height + descent);
                inline.pending_space = false;
                out.push(box_id);
            }
            BoxKind::Block | BoxKind::Flex | BoxKind::Grid if self.is_out_of_flow(box_id) => {
                self.pending.push(PendingPositioned {
                    id: box_id,
                    static_x: inline.start_x,
                    static_y: inline.y,
                });
                out.push(box_id);
            }
            BoxKind::Block | BoxKind::Flex | BoxKind::Grid => {
                // A block inside an inline context starts on its own line and
                // uses the containing block's width, not the inline cursor.
                if inline.x > inline.start_x || inline.line_height > 0.0 {
                    inline.wrap();
                }
                let containing = Rect {
                    x: inline.start_x,
                    y: inline.y,
                    width: inline.max_width.max(0.0),
                    height: 0.0,
                };
                self.layout_block(box_id, containing, inline.y);
                let margin_box = self.boxes[box_id.index()].margin_box();
                inline.x = inline.start_x;
                inline.y = margin_box.y + margin_box.height;
                inline.line_height = 0.0;
                inline.pending_space = false;
                out.push(box_id);
            }
        }
    }

    pub(super) fn layout_inline_box(
        &mut self,
        box_id: BoxId,
        inline: &mut InlineLayout,
        out: &mut Vec<BoxId>,
    ) {
        let (style, children) = {
            let b = &self.boxes[box_id.index()];
            (b.style.clone(), b.children.clone())
        };
        let edges = UsedEdges::from_style(&style, inline.max_width);

        let left = edges.margin.left + edges.border.left + edges.padding.left;
        if inline.x > inline.start_x && inline.x + left > inline.limit() {
            inline.wrap();
        }
        inline.x += left;

        let content_x = inline.x;
        let content_y = inline.y;
        let mut laid_out = Vec::new();
        for child in children {
            self.layout_inline_child(child, inline, &mut laid_out);
        }

        let mut right = content_x;
        let mut bottom = content_y;
        for &child in &laid_out {
            let b = &self.boxes[child.index()];
            right = right.max(b.content.x + b.content.width);
            bottom = bottom.max(b.content.y + b.content.height);
        }
        // An empty inline with zero margins, padding and borders does not
        // generate a line box: it must not contribute its font metrics to the
        // line height. Empty custom elements and `<style>`-like hosts are
        // common in real pages and used to add a stray line above content.
        let has_extras = edges.padding != Edges::ZERO
            || edges.border != Edges::ZERO
            || edges.margin != Edges::ZERO;
        let min_height = used_line_height(&self.text, &style);
        if laid_out.is_empty() && has_extras {
            inline.line_height = inline.line_height.max(min_height);
        }
        let content_height = if laid_out.is_empty() && !has_extras {
            0.0
        } else {
            (bottom - content_y).max(min_height)
        };

        let b = &mut self.boxes[box_id.index()];
        b.children = laid_out;
        b.content = Rect {
            x: content_x,
            y: content_y,
            width: (right - content_x).max(0.0),
            height: content_height,
        };
        b.padding = edges.padding;
        b.border = edges.border;
        b.margin = edges.margin;

        inline.x += edges.padding.right + edges.border.right + edges.margin.right;
        out.push(box_id);
    }

    /// Lays out an inline-level block container (`display: inline-block`).
    ///
    /// The box participates in the surrounding inline formatting context but
    /// its children are laid out as a block container at the box's own width.
    /// An automatic width uses a shrink-to-fit approximation based on the
    /// max-content width of the contents, capped by the available width.
    pub(super) fn layout_inline_block(
        &mut self,
        box_id: BoxId,
        inline: &mut InlineLayout,
        out: &mut Vec<BoxId>,
    ) {
        let (style, children) = {
            let b = &self.boxes[box_id.index()];
            (b.style.clone(), b.children.clone())
        };
        let edges = UsedEdges::from_style(&style, inline.max_width.max(0.0));
        let containing_width = inline.max_width.max(0.0);
        let content_available = (containing_width - edges.horizontal_extra()).max(0.0);
        let preferred = match style.width {
            Dimension::MinContent => self.min_content_width(&children),
            _ => self.max_content_width(&children),
        };

        let width = match style.width {
            Dimension::MinContent | Dimension::MaxContent => clamp_width(
                &style,
                preferred.min(content_available).max(0.0),
                containing_width,
                edges.horizontal_extra(),
            ),
            _ => resolve_content_width(&style, containing_width, content_available, preferred),
        };

        let outer = width + edges.horizontal();
        if inline.x > inline.start_x && inline.x + outer > inline.limit() {
            inline.wrap();
        }

        {
            let b = &mut self.boxes[box_id.index()];
            b.content = Rect {
                x: inline.x + edges.margin.left + edges.border.left + edges.padding.left,
                y: inline.y + edges.margin.top + edges.border.top + edges.padding.top,
                width,
                height: 0.0,
            };
            b.padding = edges.padding;
            b.border = edges.border;
            b.margin = edges.margin;
            b.children = children;
        }

        self.layout_block_children(box_id);

        let margin_box = self.boxes[box_id.index()].margin_box();
        inline.x = margin_box.x + margin_box.width;
        inline.line_height = inline.line_height.max(margin_box.height);
        inline.pending_space = false;
        out.push(box_id);
    }

    /// Estimates the max-content width of a list of boxes without mutating the
    /// layout tree. Used by `inline-block` shrink-to-fit sizing.
    /// Estimates the min-content width of a list of boxes without mutating the
    /// layout tree. This is a conservative approximation: text is broken at
    /// collapsible whitespace boundaries, and atomic boxes keep their width.
    pub(super) fn min_content_width(&self, children: &[BoxId]) -> f32 {
        let first = children
            .iter()
            .position(|id| !self.is_collapsible_space(*id));
        let last = children
            .iter()
            .rposition(|id| !self.is_collapsible_space(*id));
        let (Some(first), Some(last)) = (first, last) else {
            return 0.0;
        };
        let mut max_width = 0.0f32;
        let mut line = 0.0f32;
        for &child in &children[first..=last] {
            let b = &self.boxes[child.index()];
            let extras = UsedEdges::from_style(&b.style, 0.0).horizontal();
            match &b.kind {
                BoxKind::Text(text) => {
                    let style = text_style(&b.style);
                    let mut token = String::new();
                    let flush = |token: &mut String, line: &mut f32, max_width: &mut f32| {
                        if token.is_empty() {
                            return;
                        }
                        *line += self.text.text_width(token, style);
                        *max_width = max_width.max(*line);
                        token.clear();
                    };
                    for ch in text.chars() {
                        if ch.is_whitespace() {
                            flush(&mut token, &mut line, &mut max_width);
                            // whitespace allows a break: start a new potential line
                            line = 0.0;
                        } else {
                            token.push(ch);
                        }
                    }
                    flush(&mut token, &mut line, &mut max_width);
                }
                BoxKind::LineBreak => {
                    max_width = max_width.max(line);
                    line = 0.0;
                }
                BoxKind::Image(image) => {
                    let width = self.replaced_intrinsic_content_width(&b.style, image);
                    line += width + extras;
                    max_width = max_width.max(line);
                }
                BoxKind::Block | BoxKind::Grid => {
                    let inner = match b.style.width {
                        Dimension::Px(value) => value,
                        Dimension::MinContent => self.min_content_width(&b.children),
                        Dimension::MaxContent => self.max_content_width(&b.children),
                        _ => self.min_content_width(&b.children),
                    };
                    max_width = max_width.max(inner + extras);
                    line = 0.0;
                }
                BoxKind::Table => {
                    let inner = self.table_preferred_width(child);
                    max_width = max_width.max(inner + extras);
                    line = 0.0;
                }
                BoxKind::Flex => {
                    let inner = self.flex_max_content_width(&b.style, &b.children);
                    max_width = max_width.max(inner + extras);
                    line = 0.0;
                }
                BoxKind::Inline | BoxKind::AnonymousBlock | BoxKind::InlineBlock => {
                    let inner = match b.style.width {
                        Dimension::Px(value) => value,
                        Dimension::MaxContent => self.max_content_width(&b.children),
                        Dimension::MinContent => self.min_content_width(&b.children),
                        _ => self.min_content_width(&b.children),
                    };
                    line += inner + extras;
                    max_width = max_width.max(line);
                }
                BoxKind::TableRow | BoxKind::TableRowGroup | BoxKind::TableCell => {
                    let inner = match b.style.width {
                        Dimension::Px(value) => value,
                        Dimension::MaxContent => self.max_content_width(&b.children),
                        Dimension::MinContent => self.min_content_width(&b.children),
                        _ => self.min_content_width(&b.children),
                    };
                    line += inner + extras;
                    max_width = max_width.max(line);
                }
            }
        }
        max_width.max(line)
    }

    pub(super) fn max_content_width(&self, children: &[BoxId]) -> f32 {
        // Collapsible whitespace at the edges of a line contributes no width.
        // Without this, an inline image followed by a newline in the markup
        // would reserve a trailing space and widen its container.
        let first = children
            .iter()
            .position(|id| !self.is_collapsible_space(*id));
        let last = children
            .iter()
            .rposition(|id| !self.is_collapsible_space(*id));
        let (Some(first), Some(last)) = (first, last) else {
            return 0.0;
        };
        let mut max_line = 0.0f32;
        let mut line = 0.0f32;
        for &child in &children[first..=last] {
            let b = &self.boxes[child.index()];
            let extras = UsedEdges::from_style(&b.style, 0.0).horizontal();
            match &b.kind {
                BoxKind::Text(text) => {
                    line += self.text.text_width(text, text_style(&b.style));
                }
                BoxKind::LineBreak => {
                    max_line = max_line.max(line);
                    line = 0.0;
                }
                BoxKind::Image(image) => {
                    let width = self.replaced_intrinsic_content_width(&b.style, image);
                    line += width + extras;
                }
                BoxKind::Block => {
                    let inner = match b.style.width {
                        Dimension::Px(value) => value,
                        Dimension::MinContent => self.min_content_width(&b.children),
                        _ => self.max_content_width(&b.children),
                    };
                    max_line = max_line.max(inner + extras);
                }
                BoxKind::Grid => {
                    let inner = match b.style.width {
                        Dimension::Px(value) => value,
                        Dimension::MinContent => self.min_content_width(&b.children),
                        _ => self.max_content_width(&b.children),
                    };
                    max_line = max_line.max(inner + extras);
                }
                BoxKind::Table => {
                    let inner = self.table_preferred_width(child);
                    max_line = max_line.max(inner + extras);
                }
                BoxKind::Flex => {
                    let inner = self.flex_max_content_width(&b.style, &b.children);
                    max_line = max_line.max(inner + extras);
                }
                BoxKind::Inline | BoxKind::AnonymousBlock | BoxKind::InlineBlock => {
                    let inner = match b.style.width {
                        Dimension::Px(value) => value,
                        Dimension::MinContent => self.min_content_width(&b.children),
                        _ => self.max_content_width(&b.children),
                    };
                    line += inner + extras;
                }
                BoxKind::TableRow | BoxKind::TableRowGroup | BoxKind::TableCell => {
                    let inner = match b.style.width {
                        Dimension::Px(value) => value,
                        Dimension::MinContent => self.min_content_width(&b.children),
                        _ => self.max_content_width(&b.children),
                    };
                    line += inner + extras;
                }
            }
        }
        max_line.max(line)
    }

    pub(super) fn replaced_intrinsic_content_width(
        &self,
        style: &nav_css::ComputedStyle,
        image: &super::ImageData,
    ) -> f32 {
        let intrinsic_w = (image.width as f32).max(1.0);
        let intrinsic_h = (image.height as f32).max(1.0);
        let edges = UsedEdges::from_style(style, 0.0);
        let extra_h = edges.horizontal_extra();
        let extra_v = edges.vertical_extra();
        let specified_w = match style.width {
            Dimension::Px(v) => Some(v),
            _ => None,
        };
        let specified_h = match style.height {
            Dimension::Px(v) => Some(v),
            _ => None,
        };
        let mut width = match specified_w {
            Some(value) => match style.box_sizing {
                BoxSizing::ContentBox => value.max(0.0),
                BoxSizing::BorderBox => (value - extra_h).max(0.0),
            },
            None => {
                if let Some(h) = specified_h {
                    let (ratio_w, ratio_h) = style.aspect_ratio.unwrap_or((intrinsic_w, intrinsic_h));
                    let content_h = match style.box_sizing {
                        BoxSizing::ContentBox => h.max(0.0),
                        BoxSizing::BorderBox => (h - extra_v).max(0.0),
                    };
                    ratio_w * (content_h / ratio_h.max(1.0))
                } else {
                    intrinsic_w
                }
            }
        };
        // Only clamp definite px constraints in intrinsic sizing.
        if let Dimension::Px(min) = style.min_width {
            let min = match style.box_sizing {
                BoxSizing::ContentBox => min,
                BoxSizing::BorderBox => (min - extra_h).max(0.0),
            };
            width = width.max(min.max(0.0));
        }
        if let Dimension::Px(max) = style.max_width {
            let max = match style.box_sizing {
                BoxSizing::ContentBox => max,
                BoxSizing::BorderBox => (max - extra_h).max(0.0),
            };
            width = width.min(max.max(0.0));
        }
        width.max(0.0)
    }

    fn replaced_content_size(
        &self,
        style: &nav_css::ComputedStyle,
        image: &super::ImageData,
        containing: Rect,
        inline: bool,
    ) -> (f32, f32) {
        let intrinsic_w = (image.width as f32).max(1.0);
        let intrinsic_h = (image.height as f32).max(1.0);
        let edges = UsedEdges::from_style(style, containing.width);
        let extra_h = edges.horizontal_extra();
        let extra_v = edges.vertical_extra();
        let available = (containing.width - edges.margin.horizontal()).max(0.0);
        let content_available = (available - extra_h).max(0.0);
        let specified_w = style.width.resolve(containing.width);
        let specified_h = match style.height {
            Dimension::Percent(_) | Dimension::Calc(_) | Dimension::Math { .. } => None,
            _ => style.height.resolve(containing.height),
        };
        let mut width = match specified_w {
            Some(value) => match style.box_sizing {
                BoxSizing::ContentBox => value.max(0.0),
                BoxSizing::BorderBox => (value - extra_h).max(0.0),
            },
            None => {
                if inline {
                    intrinsic_w
                } else {
                    intrinsic_w.min(content_available).max(0.0)
                }
            }
        };
        let (ratio_w, ratio_h) = style.aspect_ratio.unwrap_or((intrinsic_w, intrinsic_h));
        let mut height = match specified_h {
            Some(value) => match style.box_sizing {
                BoxSizing::ContentBox => value.max(0.0),
                BoxSizing::BorderBox => (value - extra_v).max(0.0),
            },
            None => ratio_h * (width / ratio_w.max(1.0)),
        };
        if specified_w.is_none() && specified_h.is_some() {
            width = ratio_w * (height / ratio_h.max(1.0));
            if !inline {
                width = width.min(content_available);
                height = ratio_h * (width / ratio_w.max(1.0));
            }
        }

        width = clamp_width(style, width, containing.width, extra_h);
        if specified_h.is_none() {
            height = ratio_h * (width / ratio_w.max(1.0));
        }
        let max_height = match style.max_height {
            MaxHeight::None => None,
            MaxHeight::Px(value) => Some(value),
            MaxHeight::Vh(percent) => Some(self.viewport_height * percent / 100.0),
        };
        if let Some(max_height) = max_height.filter(|limit| height > *limit && height > 0.0) {
            let scale = max_height / height;
            width *= scale;
            height = max_height;
        }
        (width.max(0.0), height.max(0.0))
    }

    pub(super) fn layout_replaced(
        &mut self,
        box_id: BoxId,
        containing: Rect,
        y: f32,
        inline: bool,
    ) {
        let (style, image) = {
            let b = &self.boxes[box_id.index()];
            let image = match &b.kind {
                BoxKind::Image(image) => image.clone(),
                _ => return,
            };
            (b.style.clone(), image)
        };
        let edges = UsedEdges::from_style(&style, containing.width);
        let (width, height) = self.replaced_content_size(&style, &image, containing, inline);

        let b = &mut self.boxes[box_id.index()];
        b.content.width = width;
        b.content.height = height;
        b.padding = edges.padding;
        b.border = edges.border;
        b.margin = edges.margin;
        b.content.x = containing.x + edges.margin.left + edges.border.left + edges.padding.left;
        b.content.y = y + edges.margin.top + edges.border.top + edges.padding.top;
    }
}

/// A run of text written into one layout box.
pub(super) struct TextFragment {
    pub(super) text: String,
    pub(super) rect: Rect,
}

/// Cursor shared by every box in one inline formatting context.
pub(super) struct InlineLayout {
    base_x: f32,
    base_width: f32,
    start_x: f32,
    pub(super) max_width: f32,
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) line_height: f32,
    /// Number of the line currently being filled (zero-based).
    line_index: usize,
    /// Maximum number of lines that may be laid out, from `line-clamp`.
    max_lines: Option<usize>,
    /// A collapsed space waiting for the next non-space token.
    pending_space: bool,
    exclusions: Vec<FloatExclusion>,
    /// Height assumed for the current line when testing float overlap;
    /// starts at 1 and grows to the tallest line seen so far.
    band_height: f32,
}

impl InlineLayout {
    pub(super) fn new(
        start_x: f32,
        start_y: f32,
        max_width: f32,
        max_lines: Option<usize>,
        exclusions: Vec<FloatExclusion>,
        first_line_indent: f32,
    ) -> Self {
        let mut inline = Self {
            base_x: start_x,
            base_width: max_width,
            start_x,
            max_width,
            x: start_x,
            y: start_y,
            line_height: 0.0,
            line_index: 0,
            max_lines,
            pending_space: false,
            exclusions,
            band_height: 1.0,
        };
        inline.update_band();
        if first_line_indent != 0.0 {
            let limit = inline.limit();
            inline.x = (inline.x + first_line_indent).clamp(inline.start_x, limit);
        }
        inline
    }

    /// Returns whether another line box may be started.
    pub(super) fn can_wrap(&self) -> bool {
        self.max_lines
            .is_none_or(|max| max > 0 && self.line_index + 1 < max)
    }

    pub(super) fn update_band(&mut self) {
        let mut left = self.base_x;
        let mut right = self.base_x + self.base_width;
        let band_height = self.band_height.max(self.line_height).max(1.0);
        for float in &self.exclusions {
            let float_bottom = float.rect.y + float.rect.height;
            if float.rect.y >= self.y + band_height || float_bottom <= self.y {
                continue;
            }
            // Any float overlapping the band narrows it, wherever its far
            // edge sits relative to the band edges (edge alignment is not
            // required, and rounding must not discard the float).
            match float.side {
                FloatSide::Left => {
                    let float_right = float.rect.x + float.rect.width;
                    if float_right > left && float.rect.x < right {
                        left = float_right.min(right);
                    }
                }
                FloatSide::Right if float.rect.x < right => {
                    right = float.rect.x.max(left);
                }
                _ => {}
            }
        }
        self.start_x = left;
        self.max_width = (right - left).max(0.0);
        self.x = self.x.max(self.start_x);
    }

    /// Widens the band estimate to `line_height` and recomputes the band,
    /// so a float starting below the previous estimate but within this
    /// line's height is honoured from the first box of the line on.
    pub(super) fn ensure_band_for(&mut self, line_height: f32) {
        if line_height > self.band_height {
            self.band_height = line_height;
            self.update_band();
        }
    }

    pub(super) fn limit(&self) -> f32 {
        if self.max_width <= 0.0 {
            f32::INFINITY
        } else {
            self.start_x + self.max_width
        }
    }

    pub(super) fn wrap(&mut self) {
        if !self.can_wrap() {
            return;
        }
        if self.line_height > 0.0 {
            self.y += self.line_height;
            // Keep the finished line's height as the next line's band
            // estimate, so floats are tested against a realistic height.
            self.band_height = self.line_height;
        }
        self.line_index += 1;
        self.line_height = 0.0;
        self.pending_space = false;
        self.update_band();
        while self.max_width <= 0.0 {
            let next_bottom = self
                .exclusions
                .iter()
                .map(|float| float.rect.y + float.rect.height)
                .filter(|bottom| *bottom > self.y)
                .min_by(f32::total_cmp);
            let Some(next_bottom) = next_bottom else {
                break;
            };
            self.y = next_bottom;
            self.update_band();
        }
        self.x = self.start_x;
    }

    pub(super) fn end_y(&self) -> f32 {
        self.y + self.line_height
    }
}
