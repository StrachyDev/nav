// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_css::Color;
use nav_layout::{LayoutBox, Rect};

use super::DisplayItem;
use super::build::{apply_opacity, translate_x};
use super::items::DisplayList;

pub(super) fn paint_border(
    layout_box: &LayoutBox,
    list: &mut DisplayList,
    clip: Option<Rect>,
    x_offset: f32,
    opacity: f32,
) {
    let border = layout_box.border();
    if border.top <= 0.0 && border.right <= 0.0 && border.bottom <= 0.0 && border.left <= 0.0 {
        return;
    }
    let mut colors = layout_box.border_colors();
    if opacity < 1.0 {
        colors.top = apply_opacity(colors.top, opacity);
        colors.right = apply_opacity(colors.right, opacity);
        colors.bottom = apply_opacity(colors.bottom, opacity);
        colors.left = apply_opacity(colors.left, opacity);
    }
    let rect = translate_x(layout_box.border_box(), x_offset);
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }

    let styles = layout_box.style().border_style;
    let middle_height = (rect.height - border.top - border.bottom).max(0.0);
    let middle_y = rect.y + border.top;
    if border.top > 0.0 && colors.top.alpha != 0 {
        push_border_side(
            list, rect.x, rect.y, rect.width, border.top, true, styles.top, colors.top, clip,
        );
    }
    if border.bottom > 0.0 && colors.bottom.alpha != 0 {
        push_border_side(
            list,
            rect.x,
            rect.y + rect.height - border.bottom,
            rect.width,
            border.bottom,
            true,
            styles.bottom,
            colors.bottom,
            clip,
        );
    }
    if border.left > 0.0 && colors.left.alpha != 0 {
        push_border_side(
            list,
            rect.x,
            middle_y,
            border.left,
            middle_height,
            false,
            styles.left,
            colors.left,
            clip,
        );
    }
    if border.right > 0.0 && colors.right.alpha != 0 {
        push_border_side(
            list,
            rect.x + rect.width - border.right,
            middle_y,
            border.right,
            middle_height,
            false,
            styles.right,
            colors.right,
            clip,
        );
    }
}

/// Paints one border side, segmenting dashed/dotted styles along its length.
/// Dash and gap lengths are multiples of the border thickness, as in the
/// usual UA rendering.
#[allow(clippy::too_many_arguments)]
fn push_border_side(
    list: &mut DisplayList,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    horizontal: bool,
    style: nav_css::BorderStyle,
    color: Color,
    clip: Option<Rect>,
) {
    let (dash, gap) = match style {
        nav_css::BorderStyle::Dashed => (3.0, 2.0),
        nav_css::BorderStyle::Dotted => (1.0, 1.0),
        _ => {
            push_rect(list, x, y, width, height, color, clip);
            return;
        }
    };
    let thickness = if horizontal { height } else { width };
    let length = if horizontal { width } else { height };
    if thickness <= 0.0 || length <= 0.0 {
        return;
    }
    let dash_length = dash * thickness;
    let mut pos = 0.0;
    while pos < length {
        let segment = dash_length.min(length - pos);
        if horizontal {
            push_rect(list, x + pos, y, segment, thickness, color, clip);
        } else {
            push_rect(list, x, y + pos, thickness, segment, color, clip);
        }
        pos += dash_length + gap * thickness;
    }
}

pub(super) fn paint_outline(
    layout_box: &LayoutBox,
    list: &mut DisplayList,
    clip: Option<Rect>,
    x_offset: f32,
    opacity: f32,
) {
    let width = layout_box.outline_width();
    if width <= 0.0 || layout_box.is_text() {
        return;
    }
    let color = apply_opacity(layout_box.outline_color(), opacity);
    if color.alpha == 0 {
        return;
    }
    let offset = layout_box.outline_offset();
    let border = layout_box.border_box();
    let delta = offset + width;
    let rect = Rect {
        x: border.x - delta + x_offset,
        y: border.y - delta,
        width: border.width + 2.0 * delta,
        height: border.height + 2.0 * delta,
    };
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    let radius = expand_radius(layout_box.border_radius(), delta);
    list.push(DisplayItem::Outline {
        rect,
        radius,
        width,
        color,
        clip,
    });
}

/// Expands pixel radii by `delta`; percentage radii stay proportional.
fn expand_radius(radius: nav_css::BorderRadius, delta: f32) -> nav_css::BorderRadius {
    let expand = |value: f32| {
        if value < 0.0 {
            value
        } else {
            (value + delta).max(0.0)
        }
    };
    nav_css::BorderRadius {
        top_left: expand(radius.top_left),
        top_right: expand(radius.top_right),
        bottom_right: expand(radius.bottom_right),
        bottom_left: expand(radius.bottom_left),
    }
}

pub(super) fn push_rect(
    list: &mut DisplayList,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    color: Color,
    clip: Option<Rect>,
) {
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    list.push(DisplayItem::FillRect {
        rect: Rect {
            x,
            y,
            width,
            height,
        },
        color,
        radius: nav_css::BorderRadius::default(),
        clip,
    });
}
