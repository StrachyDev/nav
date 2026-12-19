// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::sync::Arc;

use nav_css::Color;
use nav_layout::{LayoutBox, Rect};

use super::DisplayItem;
use super::build::{apply_opacity, intersect_clip, translate_x};
use super::items::DisplayList;

pub(super) fn paint_background(
    layout_box: &LayoutBox,
    list: &mut DisplayList,
    clip: Option<Rect>,
    x_offset: f32,
    opacity: f32,
) {
    // Paint background over the border box (content + padding + borders).
    let rect = translate_x(layout_box.border_box(), x_offset);
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    // Outer shadows paint behind the box background, last-listed first so
    // the first shadow in the list ends up on top.
    for shadow in layout_box
        .style()
        .box_shadow
        .iter()
        .rev()
        .filter(|shadow| !shadow.inset)
    {
        push_box_shadow(list, layout_box, rect, clip, opacity, shadow);
    }
    if layout_box.mask_image_data().is_some() {
        // Simple mask support: mask the solid background color (covers the
        // common icon pattern: background-color + mask-image).
        paint_masked_background_color(layout_box, list, rect, clip, x_offset, opacity);
    } else {
        let color = apply_opacity(layout_box_background(layout_box), opacity);
        if color.alpha != 0 {
            list.push(DisplayItem::FillRect {
                rect,
                color,
                radius: layout_box.border_radius(),
                clip,
            });
        }
        if let Some(gradient) = layout_box.background_gradient() {
            let mut gradient = gradient.clone();
            if opacity < 1.0 {
                for stop in &mut gradient.stops {
                    stop.color = apply_opacity(stop.color, opacity);
                }
            }
            list.push(DisplayItem::LinearGradient {
                rect,
                gradient,
                radius: layout_box.border_radius(),
                clip,
            });
        }
        paint_background_image(layout_box, list, rect, clip, x_offset, opacity);
    }
    // Inset shadows paint over the background (borders and content follow).
    for shadow in layout_box
        .style()
        .box_shadow
        .iter()
        .rev()
        .filter(|shadow| shadow.inset)
    {
        push_box_shadow(list, layout_box, rect, clip, opacity, shadow);
    }
}

fn push_box_shadow(
    list: &mut DisplayList,
    layout_box: &LayoutBox,
    rect: Rect,
    clip: Option<Rect>,
    opacity: f32,
    shadow: &nav_css::BoxShadow,
) {
    let color = apply_opacity(shadow.color.unwrap_or_else(|| layout_box.color()), opacity);
    if color.alpha == 0 {
        return;
    }
    list.push(DisplayItem::BoxShadow {
        rect,
        offset_x: shadow.offset_x,
        offset_y: shadow.offset_y,
        blur: shadow.blur,
        spread: shadow.spread,
        color,
        inset: shadow.inset,
        radius: layout_box.border_radius(),
        clip,
    });
}

/// Returns a copy of `image` with its alpha scaled by `opacity`.
pub(super) fn faded_image(image: &nav_layout::ImageData, opacity: f32) -> nav_layout::ImageData {
    if opacity >= 1.0 {
        return image.clone();
    }
    let mut image = image.clone();
    let mut pixels = image.pixels.to_vec();
    for chunk in pixels.as_chunks_mut::<4>().0 {
        chunk[3] = ((chunk[3] as f32) * opacity).round().clamp(0.0, 255.0) as u8;
    }
    image.pixels = Arc::from(pixels);
    image
}

/// Returns a solid-color image shaped by a mask's alpha channel.
fn tinted_mask_image(
    mask: &nav_layout::ImageData,
    color: Color,
    opacity: f32,
) -> nav_layout::ImageData {
    let mut pixels = mask.pixels.to_vec();
    for chunk in pixels.as_chunks_mut::<4>().0 {
        let a = (chunk[3] as f32 / 255.0) * (color.alpha as f32 / 255.0) * opacity;
        chunk[0] = color.red;
        chunk[1] = color.green;
        chunk[2] = color.blue;
        chunk[3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    nav_layout::ImageData {
        pixels: Arc::from(pixels),
        width: mask.width,
        height: mask.height,
    }
}

/// The painted size of one image tile for a background/mask size.
fn tile_size(
    size: nav_css::BackgroundSize,
    image: &nav_layout::ImageData,
    area: Rect,
) -> (f32, f32) {
    let natural_width = image.width as f32;
    let natural_height = image.height as f32;
    if natural_width <= 0.0 || natural_height <= 0.0 {
        return (0.0, 0.0);
    }
    match size {
        nav_css::BackgroundSize::Auto => (natural_width, natural_height),
        nav_css::BackgroundSize::Cover => {
            let scale = (area.width / natural_width).max(area.height / natural_height);
            (natural_width * scale, natural_height * scale)
        }
        nav_css::BackgroundSize::Contain => {
            let scale = (area.width / natural_width).min(area.height / natural_height);
            (natural_width * scale, natural_height * scale)
        }
        nav_css::BackgroundSize::Explicit(width, height) => {
            match (width.resolve(area.width), height.resolve(area.height)) {
                (Some(width), Some(height)) => (width, height),
                (Some(width), None) => (width, width * natural_height / natural_width),
                (None, Some(height)) => (height * natural_width / natural_height, height),
                (None, None) => (natural_width, natural_height),
            }
        }
    }
}

/// The painted size of one background tile for `background-size`.
fn background_tile_size(
    layout_box: &LayoutBox,
    image: &nav_layout::ImageData,
    area: Rect,
) -> (f32, f32) {
    tile_size(layout_box.style().background_size, image, area)
}

/// Tile origins along one axis, starting from the positioned origin and
/// stepping back/forward until the whole area is covered when tiling.
fn background_axis_starts(
    start: f32,
    length: f32,
    tile: f32,
    offset: f32,
    tiles: bool,
) -> Vec<f32> {
    if tile <= 0.0 {
        return Vec::new();
    }
    if !tiles {
        return vec![start + offset];
    }
    let mut origin = start + offset;
    while origin > start {
        origin -= tile;
    }
    while origin + tile <= start {
        origin += tile;
    }
    let mut starts = Vec::new();
    while origin < start + length && starts.len() < 256 {
        starts.push(origin);
        origin += tile;
    }
    starts
}

/// Paints a solid background color masked by `mask-image`.
///
/// This supports the common icon pattern (`background-color` + `mask-image`).
/// Only the background color is masked; full element masking is not yet
/// implemented.
#[allow(clippy::too_many_arguments)]
fn paint_masked_background_color(
    layout_box: &LayoutBox,
    list: &mut DisplayList,
    border_rect: Rect,
    clip: Option<Rect>,
    x_offset: f32,
    opacity: f32,
) {
    let Some(mask) = layout_box.mask_image_data() else {
        return;
    };
    if mask.width == 0 || mask.height == 0 {
        return;
    }
    let color = apply_opacity(layout_box_background(layout_box), opacity);
    if color.alpha == 0 {
        return;
    }
    let mut area = translate_x(layout_box.padding_box(), x_offset);
    if area.width <= 0.0 || area.height <= 0.0 {
        area = border_rect;
    }
    let style = layout_box.style();
    let (tile_width, tile_height) = tile_size(style.mask_size, mask, area);
    if tile_width <= 0.0 || tile_height <= 0.0 {
        return;
    }
    let offset_x = style
        .mask_position
        .x
        .resolve(area.width - tile_width)
        .unwrap_or(0.0);
    let offset_y = style
        .mask_position
        .y
        .resolve(area.height - tile_height)
        .unwrap_or(0.0);
    let repeat = style.mask_repeat;
    let xs = background_axis_starts(
        area.x,
        area.width,
        tile_width,
        offset_x,
        matches!(
            repeat,
            nav_css::BackgroundRepeat::Repeat | nav_css::BackgroundRepeat::RepeatX
        ),
    );
    let ys = background_axis_starts(
        area.y,
        area.height,
        tile_height,
        offset_y,
        matches!(
            repeat,
            nav_css::BackgroundRepeat::Repeat | nav_css::BackgroundRepeat::RepeatY
        ),
    );
    let merged_clip = intersect_clip(clip, border_rect);
    let single_tile = xs.len() == 1 && ys.len() == 1;
    let radius = if single_tile {
        layout_box.border_radius()
    } else {
        nav_css::BorderRadius::default()
    };
    let image = tinted_mask_image(mask, color, 1.0);
    let mut painted = 0usize;
    for &y in &ys {
        for &x in &xs {
            if painted >= 4096 {
                return;
            }
            painted += 1;
            list.push(DisplayItem::Image {
                rect: Rect {
                    x,
                    y,
                    width: tile_width,
                    height: tile_height,
                },
                src_rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: image.width as f32,
                    height: image.height as f32,
                },
                image: image.clone(),
                radius,
                clip: merged_clip,
            });
        }
    }
}

/// Paints a `background-image: url(...)` layer: sized and positioned inside
/// the padding box, tiled per `background-repeat`, and clipped to the
/// border box (the rasterizer applies the border radius for a single tile).
#[allow(clippy::too_many_arguments)]
fn paint_background_image(
    layout_box: &LayoutBox,
    list: &mut DisplayList,
    border_rect: Rect,
    clip: Option<Rect>,
    x_offset: f32,
    opacity: f32,
) {
    let Some(image) = layout_box.background_image_data() else {
        return;
    };
    if image.width == 0 || image.height == 0 {
        return;
    }
    let mut area = translate_x(layout_box.padding_box(), x_offset);
    if area.width <= 0.0 || area.height <= 0.0 {
        area = border_rect;
    }
    let (tile_width, tile_height) = background_tile_size(layout_box, image, area);
    if tile_width <= 0.0 || tile_height <= 0.0 {
        return;
    }
    let style = layout_box.style();
    let offset_x = style
        .background_position
        .x
        .resolve(area.width - tile_width)
        .unwrap_or(0.0);
    let offset_y = style
        .background_position
        .y
        .resolve(area.height - tile_height)
        .unwrap_or(0.0);
    let repeat = style.background_repeat;
    let xs = background_axis_starts(
        area.x,
        area.width,
        tile_width,
        offset_x,
        matches!(
            repeat,
            nav_css::BackgroundRepeat::Repeat | nav_css::BackgroundRepeat::RepeatX
        ),
    );
    let ys = background_axis_starts(
        area.y,
        area.height,
        tile_height,
        offset_y,
        matches!(
            repeat,
            nav_css::BackgroundRepeat::Repeat | nav_css::BackgroundRepeat::RepeatY
        ),
    );
    let merged_clip = intersect_clip(clip, border_rect);
    let single_tile = xs.len() == 1 && ys.len() == 1;
    let radius = if single_tile {
        layout_box.border_radius()
    } else {
        nav_css::BorderRadius::default()
    };
    let image = faded_image(image, opacity);
    let mut painted = 0usize;
    for &y in &ys {
        for &x in &xs {
            if painted >= 4096 {
                return;
            }
            painted += 1;
            list.push(DisplayItem::Image {
                rect: Rect {
                    x,
                    y,
                    width: tile_width,
                    height: tile_height,
                },
                src_rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: image.width as f32,
                    height: image.height as f32,
                },
                image: image.clone(),
                radius,
                clip: merged_clip,
            });
        }
    }
}

fn layout_box_background(layout_box: &LayoutBox) -> Color {
    // We don't have direct access to style background; LayoutBox stores style privately.
    // Use a helper exposed by layout box.
    layout_box.background_color()
}
