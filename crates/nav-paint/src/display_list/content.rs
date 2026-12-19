// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_css::{Color, TextDecoration};
use nav_layout::{LayoutBox, Rect};

use super::DisplayItem;
use super::background::faded_image;
use super::border::push_rect;
use super::build::{apply_opacity, intersect_clip, translate_x};
use super::items::DisplayList;

/// Computes the visible destination rectangle and the matching source
/// rectangle for `object-fit`/`object-position` inside the content box.
/// The concrete (pre-crop) image is sized per the fit, anchored by the
/// position (percentages of the free space), then intersected with the box.
fn object_fit_rects(
    layout_box: &LayoutBox,
    image: &nav_layout::ImageData,
    rect: Rect,
) -> Option<(Rect, Rect)> {
    let intrinsic_w = image.width as f32;
    let intrinsic_h = image.height as f32;
    let (concrete_w, concrete_h) = match layout_box.style().object_fit {
        nav_css::ObjectFit::Fill => (rect.width, rect.height),
        nav_css::ObjectFit::Contain => {
            let scale = (rect.width / intrinsic_w).min(rect.height / intrinsic_h);
            (intrinsic_w * scale, intrinsic_h * scale)
        }
        nav_css::ObjectFit::Cover => {
            let scale = (rect.width / intrinsic_w).max(rect.height / intrinsic_h);
            (intrinsic_w * scale, intrinsic_h * scale)
        }
        nav_css::ObjectFit::None => (intrinsic_w, intrinsic_h),
        nav_css::ObjectFit::ScaleDown => {
            let scale = (rect.width / intrinsic_w)
                .min(rect.height / intrinsic_h)
                .min(1.0);
            (intrinsic_w * scale, intrinsic_h * scale)
        }
    };
    if concrete_w <= 0.0 || concrete_h <= 0.0 {
        return None;
    }
    let position = layout_box.style().object_position;
    let origin_x = rect.x + position.x.resolve(rect.width - concrete_w).unwrap_or(0.0);
    let origin_y = rect.y + position.y.resolve(rect.height - concrete_h).unwrap_or(0.0);
    let visible_x = rect.x.max(origin_x);
    let visible_y = rect.y.max(origin_y);
    let visible_w = (rect.x + rect.width).min(origin_x + concrete_w) - visible_x;
    let visible_h = (rect.y + rect.height).min(origin_y + concrete_h) - visible_y;
    if visible_w <= 0.0 || visible_h <= 0.0 {
        return None;
    }
    let scale_x = concrete_w / intrinsic_w;
    let scale_y = concrete_h / intrinsic_h;
    let src_x = ((visible_x - origin_x) / scale_x).clamp(0.0, intrinsic_w);
    let src_y = ((visible_y - origin_y) / scale_y).clamp(0.0, intrinsic_h);
    let src_w = (visible_w / scale_x).min(intrinsic_w - src_x).max(0.0);
    let src_h = (visible_h / scale_y).min(intrinsic_h - src_y).max(0.0);
    Some((
        Rect {
            x: visible_x,
            y: visible_y,
            width: visible_w,
            height: visible_h,
        },
        Rect {
            x: src_x,
            y: src_y,
            width: src_w,
            height: src_h,
        },
    ))
}

pub(super) fn paint_form_control(
    layout_box: &LayoutBox,
    list: &mut DisplayList,
    clip: Option<Rect>,
    x_offset: f32,
    opacity: f32,
) {
    let Some(control) = layout_box.form_control() else {
        return;
    };
    let rect = translate_x(layout_box.border_box(), x_offset);
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    let color = apply_opacity(layout_box.color(), opacity);
    match control {
        nav_layout::FormControl::Checkbox { checked } => {
            if !checked {
                return;
            }
            // A filled inner box is unambiguous at small sizes.
            let inset = (rect.width.min(rect.height) * 0.22).max(2.0);
            let mark = Rect {
                x: rect.x + inset,
                y: rect.y + inset,
                width: (rect.width - inset * 2.0).max(0.0),
                height: (rect.height - inset * 2.0).max(0.0),
            };
            if mark.width > 0.0 && mark.height > 0.0 {
                list.push(DisplayItem::FillRect {
                    rect: mark,
                    color,
                    radius: nav_css::BorderRadius::default(),
                    clip,
                });
            }
        }
        nav_layout::FormControl::Radio { checked } => {
            if !checked {
                return;
            }
            let inset = (rect.width.min(rect.height) * 0.28).max(2.0);
            let dot = Rect {
                x: rect.x + inset,
                y: rect.y + inset,
                width: (rect.width - inset * 2.0).max(0.0),
                height: (rect.height - inset * 2.0).max(0.0),
            };
            if dot.width <= 0.0 || dot.height <= 0.0 {
                return;
            }
            let r = dot.width.min(dot.height) / 2.0;
            let radius = nav_css::BorderRadius {
                top_left: r,
                top_right: r,
                bottom_right: r,
                bottom_left: r,
            };
            list.push(DisplayItem::FillRect {
                rect: dot,
                color,
                radius,
                clip,
            });
        }
    }
}

pub(super) fn paint_image(
    layout_box: &LayoutBox,
    list: &mut DisplayList,
    clip: Option<Rect>,
    x_offset: f32,
    opacity: f32,
) {
    let Some(image) = layout_box.image() else {
        return;
    };
    let rect = translate_x(layout_box.content(), x_offset);
    if rect.width <= 0.0 || rect.height <= 0.0 || image.width == 0 || image.height == 0 {
        return;
    }
    let Some((visible, src_rect)) = object_fit_rects(layout_box, image, rect) else {
        return;
    };
    // The border radius describes the content box; only a tile that fills
    // it exactly can reuse it (a cropped or letterboxed tile cannot).
    let fills_box = visible.x == rect.x
        && visible.y == rect.y
        && visible.width == rect.width
        && visible.height == rect.height;
    list.push(DisplayItem::Image {
        rect: visible,
        src_rect,
        image: faded_image(image, opacity),
        radius: if fills_box {
            layout_box.border_radius()
        } else {
            nav_css::BorderRadius::default()
        },
        clip,
    });
}

pub(super) fn paint_text(
    layout_box: &LayoutBox,
    list: &mut DisplayList,
    clip: Option<Rect>,
    x_offset: f32,
    decoration: TextDecoration,
    decoration_color: Color,
    _opacity: f32,
) {
    let Some(text) = layout_box.text() else {
        return;
    };
    let color = apply_opacity(layout_box.color(), _opacity);
    let rect = layout_box.content();
    let font_size = layout_box.font_size();
    let line_height = layout_box.line_height();
    let face = layout_box.text_face();
    let family = layout_box.text_family();
    let family_names: Box<[Box<str>]> = layout_box.text_family_names().into();
    list.push(DisplayItem::Text {
        x: rect.x + x_offset,
        y: rect.y,
        text: text.to_owned(),
        color,
        font_size,
        line_height,
        letter_spacing: layout_box.letter_spacing(),
        face,
        family,
        family_names: family_names.clone(),
        clip,
    });

    if decoration.any() && rect.width > 0.0 {
        let style = nav_text::TextStyle::new(font_size)
            .with_line_height(line_height)
            .with_letter_spacing(layout_box.letter_spacing())
            .with_face(face)
            .with_family(family)
            .with_family_names(&family_names);
        let metrics = list.text_engine().line_metrics(style);
        let natural_height = metrics.ascent + metrics.descent;
        let half_leading = ((line_height - natural_height) / 2.0).max(0.0);
        let baseline = rect.y + half_leading + metrics.ascent;
        let thickness = (font_size / 14.0).round().max(1.0);
        let x = rect.x + x_offset;
        let mut push_line = |y: f32| {
            push_rect(list, x, y, rect.width, thickness, decoration_color, clip);
        };
        if decoration.overline {
            push_line(baseline - metrics.ascent);
        }
        if decoration.line_through {
            push_line(baseline - font_size * 0.3);
        }
        if decoration.underline {
            push_line(baseline + font_size * 0.1);
        }
    }
}
