// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_css::{ComputedStyle, Display, StyleTree};
use nav_dom::{Document, NodeData, NodeId};

use crate::geometry::{Edges, Rect};

/// Identifies a layout box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BoxId(u32);

impl BoxId {
    fn index(self) -> usize {
        self.0 as usize
    }
}

/// A laid-out box.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutBox {
    node: Option<NodeId>,
    kind: BoxKind,
    style: ComputedStyle,
    content: Rect,
    padding: Edges,
    margin: Edges,
    children: Vec<BoxId>,
}

#[derive(Clone, Debug, PartialEq)]
enum BoxKind {
    Block,
    AnonymousBlock,
    Inline,
    Text(String),
}

impl LayoutBox {
    pub fn node(&self) -> Option<NodeId> {
        self.node
    }

    pub fn content(&self) -> Rect {
        self.content
    }

    pub fn padding(&self) -> Edges {
        self.padding
    }

    pub fn margin(&self) -> Edges {
        self.margin
    }

    pub fn children(&self) -> &[BoxId] {
        &self.children
    }

    pub fn is_block(&self) -> bool {
        matches!(self.kind, BoxKind::Block | BoxKind::AnonymousBlock)
    }

    pub fn is_text(&self) -> bool {
        matches!(self.kind, BoxKind::Text(_))
    }

    pub fn text(&self) -> Option<&str> {
        match &self.kind {
            BoxKind::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn background_color(&self) -> nav_css::Color {
        self.style.background_color
    }

    pub fn color(&self) -> nav_css::Color {
        self.style.color
    }

    pub fn font_size(&self) -> f32 {
        self.style.font_size
    }

    /// The border box rectangle (content + padding). Borders are not modeled yet.
    pub fn border_box(&self) -> Rect {
        Rect {
            x: self.content.x - self.padding.left,
            y: self.content.y - self.padding.top,
            width: self.content.width + self.padding.horizontal(),
            height: self.content.height + self.padding.vertical(),
        }
    }

    /// The margin box rectangle.
    pub fn margin_box(&self) -> Rect {
        let border = self.border_box();
        Rect {
            x: border.x - self.margin.left,
            y: border.y - self.margin.top,
            width: border.width + self.margin.horizontal(),
            height: border.height + self.margin.vertical(),
        }
    }
}

/// A tree of laid-out boxes.
#[derive(Debug)]
pub struct LayoutTree {
    boxes: Vec<LayoutBox>,
    root: Option<BoxId>,
}

impl LayoutTree {
    /// Builds and lays out a tree for `document`.
    pub fn build(document: &Document, styles: &StyleTree, viewport_width: f32) -> Self {
        let mut tree = Self {
            boxes: Vec::new(),
            root: None,
        };

        let Some(root_node) = document_root_element(document) else {
            return tree;
        };
        let Some(root_style) = styles.get(root_node) else {
            return tree;
        };
        if root_style.display == Display::None {
            return tree;
        }

        let root_id = tree.build_box(document, styles, root_node, root_style.clone());
        tree.root = Some(root_id);
        tree.layout_root(viewport_width);
        tree
    }

    pub fn root(&self) -> Option<BoxId> {
        self.root
    }

    pub fn get(&self, id: BoxId) -> Option<&LayoutBox> {
        self.boxes.get(id.index())
    }

    pub fn boxes(&self) -> &[LayoutBox] {
        &self.boxes
    }

    /// Returns the root margin-box height, if any.
    pub fn content_height(&self) -> f32 {
        self.root
            .and_then(|root| self.boxes.get(root.index()))
            .map(|root| {
                let rect = root.margin_box();
                (rect.y + rect.height).max(0.0)
            })
            .unwrap_or(0.0)
    }

    fn push(&mut self, layout_box: LayoutBox) -> BoxId {
        let id = BoxId(self.boxes.len() as u32);
        self.boxes.push(layout_box);
        id
    }

    fn build_box(
        &mut self,
        document: &Document,
        styles: &StyleTree,
        node: NodeId,
        style: ComputedStyle,
    ) -> BoxId {
        let kind = match style.display {
            Display::Block => BoxKind::Block,
            Display::Inline | Display::None => BoxKind::Inline,
        };
        let mut children = Vec::new();
        self.collect_children(document, styles, node, &mut children);
        let children = self.wrap_inline_children_if_needed(&kind, children);

        self.push(LayoutBox {
            node: Some(node),
            kind,
            style,
            content: Rect::ZERO,
            padding: Edges::ZERO,
            margin: Edges::ZERO,
            children,
        })
    }

    fn collect_children(
        &mut self,
        document: &Document,
        styles: &StyleTree,
        parent: NodeId,
        out: &mut Vec<BoxId>,
    ) {
        for child in document.children(parent) {
            let Some(data) = document.node(child).map(|node| node.data()) else {
                continue;
            };
            match data {
                NodeData::Element(_) => {
                    let Some(style) = styles.get(child) else {
                        continue;
                    };
                    if style.display == Display::None {
                        continue;
                    }
                    let id = self.build_box(document, styles, child, style.clone());
                    out.push(id);
                }
                NodeData::Text(text) => {
                    if text.trim().is_empty() {
                        continue;
                    }
                    let Some(style) = styles.get(child) else {
                        continue;
                    };
                    let id = self.push(LayoutBox {
                        node: Some(child),
                        kind: BoxKind::Text(text.to_string()),
                        style: style.clone(),
                        content: Rect::ZERO,
                        padding: Edges::ZERO,
                        margin: Edges::ZERO,
                        children: Vec::new(),
                    });
                    out.push(id);
                }
                NodeData::Document | NodeData::Doctype(_) | NodeData::Comment(_) => {}
            }
        }
    }

    fn wrap_inline_children_if_needed(
        &mut self,
        kind: &BoxKind,
        children: Vec<BoxId>,
    ) -> Vec<BoxId> {
        if !matches!(kind, BoxKind::Block) {
            return children;
        }
        let has_block = children.iter().any(|id| self.boxes[id.index()].is_block());
        let has_inline = children.iter().any(|id| !self.boxes[id.index()].is_block());
        if !(has_block && has_inline) {
            return children;
        }

        let mut wrapped = Vec::new();
        let mut inline_run: Vec<BoxId> = Vec::new();
        for child in children {
            if self.boxes[child.index()].is_block() {
                if !inline_run.is_empty() {
                    wrapped.push(self.make_anonymous_block(std::mem::take(&mut inline_run)));
                }
                wrapped.push(child);
            } else {
                inline_run.push(child);
            }
        }
        if !inline_run.is_empty() {
            wrapped.push(self.make_anonymous_block(inline_run));
        }
        wrapped
    }

    fn make_anonymous_block(&mut self, children: Vec<BoxId>) -> BoxId {
        // Inherit a neutral style; real inheritance would need parent style.
        let style = ComputedStyle::initial();
        self.push(LayoutBox {
            node: None,
            kind: BoxKind::AnonymousBlock,
            style,
            content: Rect::ZERO,
            padding: Edges::ZERO,
            margin: Edges::ZERO,
            children,
        })
    }

    fn layout_root(&mut self, viewport_width: f32) {
        let Some(root) = self.root else {
            return;
        };
        let containing = Rect {
            x: 0.0,
            y: 0.0,
            width: viewport_width,
            height: 0.0,
        };
        self.layout_block(root, containing, 0.0);
    }

    fn layout_block(&mut self, box_id: BoxId, containing: Rect, y: f32) {
        self.calculate_block_width(box_id, containing);
        self.calculate_block_position(box_id, containing, y);
        self.layout_block_children(box_id);
        self.calculate_block_height(box_id);
    }

    fn calculate_block_width(&mut self, box_id: BoxId, containing: Rect) {
        let style = self.boxes[box_id.index()].style.clone();
        let margin = Edges {
            top: style.margin.top,
            right: style.margin.right,
            bottom: style.margin.bottom,
            left: style.margin.left,
        };
        let padding = Edges {
            top: style.padding.top,
            right: style.padding.right,
            bottom: style.padding.bottom,
            left: style.padding.left,
        };

        let available = (containing.width - margin.horizontal() - padding.horizontal()).max(0.0);
        let width = match style.width.px() {
            Some(value) => value.max(0.0).min(available),
            None => available,
        };

        let b = &mut self.boxes[box_id.index()];
        b.content.width = width;
        b.padding = padding;
        b.margin = margin;
    }

    fn calculate_block_position(&mut self, box_id: BoxId, containing: Rect, y: f32) {
        let b = &mut self.boxes[box_id.index()];
        b.content.x = containing.x + b.margin.left + b.padding.left;
        b.content.y = y + b.margin.top + b.padding.top;
    }

    fn layout_block_children(&mut self, box_id: BoxId) {
        let children = self.boxes[box_id.index()].children.clone();
        let content_x = self.boxes[box_id.index()].content.x;
        let content_width = self.boxes[box_id.index()].content.width;
        let mut cursor_y = self.boxes[box_id.index()].content.y;

        let has_block = children.iter().any(|id| self.boxes[id.index()].is_block());
        if has_block {
            for child in children {
                if self.boxes[child.index()].is_block() {
                    let child_containing = Rect {
                        x: content_x,
                        y: cursor_y,
                        width: content_width,
                        height: 0.0,
                    };
                    self.layout_block(child, child_containing, cursor_y);
                    let margin_box = self.boxes[child.index()].margin_box();
                    cursor_y = margin_box.y + margin_box.height;
                } else {
                    self.layout_inline(child, content_x, cursor_y, content_width);
                    let margin_box = self.boxes[child.index()].margin_box();
                    cursor_y = margin_box.y + margin_box.height;
                }
            }
        } else {
            let (new_children, end_y) =
                self.layout_inline_children(children, content_x, cursor_y, content_width);
            let b = &mut self.boxes[box_id.index()];
            b.children = new_children;
            let auto_height = (end_y - b.content.y).max(0.0);
            b.content.height = b.style.height.px().unwrap_or(auto_height).max(0.0);
            return;
        }

        let b = &mut self.boxes[box_id.index()];
        let auto_height = (cursor_y - b.content.y).max(0.0);
        b.content.height = b.style.height.px().unwrap_or(auto_height).max(0.0);
    }

    fn layout_inline_children(
        &mut self,
        children: Vec<BoxId>,
        start_x: f32,
        start_y: f32,
        max_width: f32,
    ) -> (Vec<BoxId>, f32) {
        let mut out = Vec::new();
        let mut x = start_x;
        let mut y = start_y;
        let mut line_height: f32 = 0.0;

        for child in children {
            if self.boxes[child.index()].is_text() {
                let fragments = self.layout_text_box(
                    child,
                    start_x,
                    max_width,
                    &mut x,
                    &mut y,
                    &mut line_height,
                );
                out.extend(fragments);
                continue;
            }

            let (width, height) = self.measure_inline(child, max_width);
            if x > start_x && x + width > start_x + max_width {
                y += line_height;
                x = start_x;
                line_height = 0.0;
            }
            self.place_inline(child, x, y, width, height, max_width);
            x += width;
            line_height = line_height.max(height);
            out.push(child);
        }

        let end_y = if out.is_empty() {
            start_y
        } else {
            y + line_height
        };
        (out, end_y)
    }

    fn layout_text_box(
        &mut self,
        box_id: BoxId,
        start_x: f32,
        max_width: f32,
        x: &mut f32,
        y: &mut f32,
        line_height: &mut f32,
    ) -> Vec<BoxId> {
        let (text, style, node) = {
            let b = &self.boxes[box_id.index()];
            let text = match &b.kind {
                BoxKind::Text(text) => text.clone(),
                _ => return vec![box_id],
            };
            (text, b.style.clone(), b.node)
        };

        let font_size = style.font_size;
        let char_width = font_size * 0.6;
        let line_h = font_size * 1.2;
        let max_width = if max_width <= 0.0 {
            f32::INFINITY
        } else {
            max_width
        };

        let mut fragments = Vec::new();
        let mut current = String::new();
        let mut current_width = 0.0f32;
        let mut cur_box = box_id;
        let mut has_box = true;

        let flush = |this: &mut Self,
                     cur_box: BoxId,
                     node: Option<NodeId>,
                     style: &ComputedStyle,
                     current: &mut String,
                     current_width: &mut f32,
                     x: &mut f32,
                     y: f32,
                     line_h: f32,
                     line_height: &mut f32,
                     fragments: &mut Vec<BoxId>| {
            if current.is_empty() {
                return;
            }
            let width = *current_width;
            let start = *x - width;
            let b = &mut this.boxes[cur_box.index()];
            b.kind = BoxKind::Text(std::mem::take(current));
            b.node = node;
            b.style = style.clone();
            b.content = Rect {
                x: start,
                y,
                width,
                height: line_h,
            };
            b.padding = Edges::ZERO;
            b.margin = Edges::ZERO;
            b.children.clear();
            *line_height = (*line_height).max(line_h);
            *current_width = 0.0;
            fragments.push(cur_box);
        };

        for token in tokenize_text(&text) {
            let is_space = token.chars().all(char::is_whitespace);
            let token_width = token.chars().count() as f32 * char_width;

            if is_space && *x <= start_x && current.is_empty() {
                continue;
            }

            if *x > start_x && (*x + token_width) > start_x + max_width && !current.is_empty() {
                flush(
                    self,
                    cur_box,
                    node,
                    &style,
                    &mut current,
                    &mut current_width,
                    x,
                    *y,
                    line_h,
                    line_height,
                    &mut fragments,
                );
                *y += *line_height;
                *x = start_x;
                *line_height = 0.0;
                cur_box = self.push(LayoutBox {
                    node,
                    kind: BoxKind::Text(String::new()),
                    style: style.clone(),
                    content: Rect::ZERO,
                    padding: Edges::ZERO,
                    margin: Edges::ZERO,
                    children: Vec::new(),
                });
                has_box = true;
                if is_space {
                    continue;
                }
            }

            if *x <= start_x && current.is_empty() && token_width > max_width && !is_space {
                for ch in token.chars() {
                    let w = char_width;
                    if *x > start_x && (*x + w) > start_x + max_width && !current.is_empty() {
                        flush(
                            self,
                            cur_box,
                            node,
                            &style,
                            &mut current,
                            &mut current_width,
                            x,
                            *y,
                            line_h,
                            line_height,
                            &mut fragments,
                        );
                        *y += *line_height;
                        *x = start_x;
                        *line_height = 0.0;
                        cur_box = self.push(LayoutBox {
                            node,
                            kind: BoxKind::Text(String::new()),
                            style: style.clone(),
                            content: Rect::ZERO,
                            padding: Edges::ZERO,
                            margin: Edges::ZERO,
                            children: Vec::new(),
                        });
                        has_box = true;
                    }
                    current.push(ch);
                    current_width += w;
                    *x += w;
                    *line_height = (*line_height).max(line_h);
                }
                continue;
            }

            current.push_str(&token);
            current_width += token_width;
            *x += token_width;
            *line_height = (*line_height).max(line_h);
        }

        if !current.is_empty() {
            flush(
                self,
                cur_box,
                node,
                &style,
                &mut current,
                &mut current_width,
                x,
                *y,
                line_h,
                line_height,
                &mut fragments,
            );
        } else if !has_box {
            // nothing
        }

        fragments
    }

    fn measure_inline(&self, box_id: BoxId, _max_width: f32) -> (f32, f32) {
        let b = &self.boxes[box_id.index()];
        match &b.kind {
            BoxKind::Text(text) => {
                let font_size = b.style.font_size;
                let char_width = font_size * 0.6;
                let width = text.chars().count() as f32 * char_width;
                let height = font_size * 1.2;
                (width, height)
            }
            BoxKind::Inline | BoxKind::AnonymousBlock | BoxKind::Block => {
                let mut width = 0.0f32;
                let mut height = 0.0f32;
                for &child in &b.children {
                    let (w, h) = self.measure_inline(child, _max_width);
                    width += w;
                    height = height.max(h);
                }
                (width, height)
            }
        }
    }

    fn place_inline(
        &mut self,
        box_id: BoxId,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        max_width: f32,
    ) {
        let kind = self.boxes[box_id.index()].kind.clone();
        match kind {
            BoxKind::Text(_) => {
                let b = &mut self.boxes[box_id.index()];
                b.content.x = x;
                b.content.y = y;
                b.content.width = width;
                b.content.height = height;
            }
            BoxKind::Inline | BoxKind::AnonymousBlock => {
                let children = self.boxes[box_id.index()].children.clone();
                let mut cursor_x = x;
                let mut line_height: f32 = height;
                let mut cursor_y = y;
                // simple: lay out children sequentially
                for child in children {
                    let (w, h) = self.measure_inline(child, max_width);
                    if cursor_x > x && cursor_x + w > x + max_width {
                        cursor_y += line_height;
                        cursor_x = x;
                        line_height = 0.0;
                    }
                    self.place_inline(child, cursor_x, cursor_y, w, h, max_width);
                    cursor_x += w;
                    line_height = line_height.max(h);
                }
                let b = &mut self.boxes[box_id.index()];
                b.content.x = x;
                b.content.y = y;
                b.content.width = width;
                b.content.height = height;
            }
            BoxKind::Block => {
                // Shouldn't be placed as inline; layout as block.
                let containing = Rect {
                    x,
                    y,
                    width: max_width,
                    height: 0.0,
                };
                self.layout_block(box_id, containing, y);
            }
        }
    }

    fn layout_inline(&mut self, box_id: BoxId, x: f32, y: f32, max_width: f32) {
        let (width, height) = self.measure_inline(box_id, max_width);
        self.place_inline(box_id, x, y, width, height, max_width);
    }

    fn calculate_block_height(&mut self, box_id: BoxId) {
        // Height was already computed from children in layout_block_children.
        // If there were no children, height stays 0.
        let _ = box_id;
    }
}

fn tokenize_text(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut current_is_space: Option<bool> = None;
    for ch in text.chars() {
        let is_space = ch.is_whitespace();
        match current_is_space {
            Some(kind) if kind == is_space => current.push(ch),
            Some(_) => {
                tokens.push(std::mem::take(&mut current));
                current.push(ch);
                current_is_space = Some(is_space);
            }
            None => {
                current.push(ch);
                current_is_space = Some(is_space);
            }
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn document_root_element(document: &Document) -> Option<NodeId> {
    for child in document.children(document.root()) {
        if matches!(
            document.node(child).map(|node| node.data()),
            Some(NodeData::Element(_))
        ) {
            return Some(child);
        }
    }
    None
}
