// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_css::Color;
use nav_layout::{LayoutBox, LayoutTree, Rect};

/// A display item to paint.
#[derive(Clone, Debug, PartialEq)]
pub enum DisplayItem {
    /// Fill a rectangle with a solid color.
    FillRect { rect: Rect, color: Color },
    /// Draw text at a position.
    Text {
        x: f32,
        y: f32,
        text: String,
        color: Color,
        font_size: f32,
    },
}

/// A list of display items in paint order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisplayList {
    items: Vec<DisplayItem>,
}

impl DisplayList {
    pub fn new() -> Self {
        Self { items: Vec::new() }
    }

    pub fn push(&mut self, item: DisplayItem) {
        self.items.push(item);
    }

    pub fn items(&self) -> &[DisplayItem] {
        &self.items
    }
}

/// Builds a display list from a laid-out tree.
pub fn build_display_list(layout: &LayoutTree) -> DisplayList {
    let mut list = DisplayList::new();
    if let Some(root) = layout.root() {
        paint_box(layout, root, &mut list);
    }
    list
}

fn paint_box(layout: &LayoutTree, id: nav_layout::BoxId, list: &mut DisplayList) {
    let Some(layout_box) = layout.get(id) else {
        return;
    };

    paint_background(layout_box, list);
    paint_text(layout_box, list);

    for &child in layout_box.children() {
        paint_box(layout, child, list);
    }
}

fn paint_background(layout_box: &LayoutBox, list: &mut DisplayList) {
    let color = layout_box_background(layout_box);
    if color.alpha == 0 {
        return;
    }
    // Paint background over the border box (content + padding).
    let rect = layout_box.border_box();
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    list.push(DisplayItem::FillRect { rect, color });
}

fn layout_box_background(layout_box: &LayoutBox) -> Color {
    // We don't have direct access to style background; LayoutBox stores style privately.
    // Use a helper exposed by layout box.
    layout_box.background_color()
}

fn paint_text(layout_box: &LayoutBox, list: &mut DisplayList) {
    let Some(text) = layout_box.text() else {
        return;
    };
    let color = layout_box.color();
    let rect = layout_box.content();
    list.push(DisplayItem::Text {
        x: rect.x,
        y: rect.y,
        text: text.to_owned(),
        color,
        font_size: layout_box.font_size(),
    });
}
