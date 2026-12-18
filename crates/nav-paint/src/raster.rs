// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_css::Color;
use nav_text::{TextEngine, TextStyle};

use crate::display_list::{DisplayItem, DisplayList};

fn inside_rounded_rect(
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: nav_css::BorderRadius,
) -> bool {
    if x < 0.0 || y < 0.0 || x >= width || y >= height {
        return false;
    }
    let resolve = |value: f32| {
        if value < 0.0 {
            -value * width.min(height)
        } else {
            value
        }
    };
    let corners = [
        (
            resolve(radius.top_left).min(width / 2.0).min(height / 2.0),
            x < width / 2.0 && y < height / 2.0,
            x,
            y,
        ),
        (
            resolve(radius.top_right).min(width / 2.0).min(height / 2.0),
            x >= width / 2.0 && y < height / 2.0,
            width - x,
            y,
        ),
        (
            resolve(radius.bottom_right)
                .min(width / 2.0)
                .min(height / 2.0),
            x >= width / 2.0 && y >= height / 2.0,
            width - x,
            height - y,
        ),
        (
            resolve(radius.bottom_left)
                .min(width / 2.0)
                .min(height / 2.0),
            x < width / 2.0 && y >= height / 2.0,
            x,
            height - y,
        ),
    ];
    for (r, in_corner, dx, dy) in corners {
        if in_corner && r > 0.0 && dx < r && dy < r {
            let ox = r - dx;
            let oy = r - dy;
            return ox * ox + oy * oy <= r * r;
        }
    }
    true
}

/// Signed distance to a rounded rectangle: negative inside, positive
/// outside, zero on the edge. `radii` are `(top_left, top_right,
/// bottom_right, bottom_left)`, already resolved and capped.
fn rounded_rect_sdf(x: f32, y: f32, rect: nav_layout::Rect, radii: (f32, f32, f32, f32)) -> f32 {
    let center_x = rect.x + rect.width / 2.0;
    let center_y = rect.y + rect.height / 2.0;
    let radius = if x < center_x && y < center_y {
        radii.0
    } else if x >= center_x && y < center_y {
        radii.1
    } else if x >= center_x && y >= center_y {
        radii.2
    } else {
        radii.3
    };
    let qx = (x - center_x).abs() - (rect.width / 2.0 - radius).max(0.0);
    let qy = (y - center_y).abs() - (rect.height / 2.0 - radius).max(0.0);
    let outside = qx.max(0.0).hypot(qy.max(0.0));
    let inside = qx.max(qy).min(0.0);
    outside + inside - radius
}

/// Averages the source pixels covered by one destination pixel's footprint.
///
/// `center_x`/`center_y` are in source-pixel coordinates. A footprint of at
/// least one pixel keeps the edges crisp while still interpolating enlarged
/// images; larger footprints average the whole source region for downscaling.
fn sample_image_area(
    image: &nav_layout::ImageData,
    center_x: f32,
    center_y: f32,
    footprint_x: f32,
    footprint_y: f32,
) -> Color {
    let width = image.width as f32;
    let height = image.height as f32;
    let x0 = (center_x - footprint_x / 2.0).clamp(0.0, width);
    let x1 = (center_x + footprint_x / 2.0).clamp(0.0, width);
    let y0 = (center_y - footprint_y / 2.0).clamp(0.0, height);
    let y1 = (center_y + footprint_y / 2.0).clamp(0.0, height);
    if x1 <= x0 || y1 <= y0 {
        return Color::TRANSPARENT;
    }

    let mut red = 0.0;
    let mut green = 0.0;
    let mut blue = 0.0;
    let mut alpha_sum = 0.0;
    let mut total = 0.0;
    let first_x = x0.floor() as u32;
    let first_y = y0.floor() as u32;
    let last_x = (x1.ceil() as u32).min(image.width);
    let last_y = (y1.ceil() as u32).min(image.height);
    for sy in first_y..last_y {
        let wy = (y1.min(sy as f32 + 1.0) - y0.max(sy as f32)).max(0.0);
        if wy == 0.0 {
            continue;
        }
        for sx in first_x..last_x {
            let wx = (x1.min(sx as f32 + 1.0) - x0.max(sx as f32)).max(0.0);
            if wx == 0.0 {
                continue;
            }
            let weight = wx * wy;
            let index = ((sy * image.width + sx) as usize) * 4;
            let alpha = image.pixels[index + 3] as f32 / 255.0;
            let premultiplied = weight * alpha;
            red += image.pixels[index] as f32 * premultiplied;
            green += image.pixels[index + 1] as f32 * premultiplied;
            blue += image.pixels[index + 2] as f32 * premultiplied;
            alpha_sum += premultiplied;
            total += weight;
        }
    }
    if total <= 0.0 || alpha_sum <= 0.0 {
        return Color::TRANSPARENT;
    }
    let coverage = alpha_sum / total;
    Color {
        red: (red / alpha_sum).round().clamp(0.0, 255.0) as u8,
        green: (green / alpha_sum).round().clamp(0.0, 255.0) as u8,
        blue: (blue / alpha_sum).round().clamp(0.0, 255.0) as u8,
        alpha: (coverage * 255.0).round().clamp(0.0, 255.0) as u8,
    }
}

/// An RGBA pixel buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Canvas {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Canvas {
    pub fn new(width: u32, height: u32, background: Color) -> Self {
        let pixels = vec![0; (width as usize) * (height as usize) * 4];
        let mut canvas = Self {
            width,
            height,
            pixels,
        };
        canvas.clear(background);
        canvas
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    pub fn clear(&mut self, color: Color) {
        let (chunks, _) = self.pixels.as_chunks_mut::<4>();
        for chunk in chunks {
            *chunk = [color.red, color.green, color.blue, color.alpha];
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, width: i32, height: i32, color: Color) {
        self.fill_rect_clipped(
            x,
            y,
            width,
            height,
            color,
            nav_css::BorderRadius::default(),
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn fill_rect_clipped(
        &mut self,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        color: Color,
        radius: nav_css::BorderRadius,
        clip: Option<nav_layout::Rect>,
    ) {
        if color.alpha == 0 {
            return;
        }
        self.fill_rect_shaded(x, y, width, height, radius, clip, |_, _| color);
    }

    /// Fills a rounded rectangle, choosing each pixel color from the pixel's
    /// coordinates relative to the top-left of the rectangle.
    #[allow(clippy::too_many_arguments)]
    fn fill_rect_shaded<F>(
        &mut self,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        radius: nav_css::BorderRadius,
        clip: Option<nav_layout::Rect>,
        mut shade: F,
    ) where
        F: FnMut(f32, f32) -> Color,
    {
        if width <= 0 || height <= 0 {
            return;
        }
        let mut x0 = x;
        let mut y0 = y;
        let mut x1 = x + width;
        let mut y1 = y + height;
        if let Some(clip) = clip {
            x0 = x0.max(clip.x.floor() as i32);
            y0 = y0.max(clip.y.floor() as i32);
            x1 = x1.min((clip.x + clip.width).ceil() as i32);
            y1 = y1.min((clip.y + clip.height).ceil() as i32);
        }
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let x0 = x0.max(0) as u32;
        let y0 = y0.max(0) as u32;
        let x1 = (x1.max(0) as u32).min(self.width);
        let y1 = (y1.max(0) as u32).min(self.height);
        for py in y0..y1 {
            for px in x0..x1 {
                let local_x = px as f32 + 0.5 - x as f32;
                let local_y = py as f32 + 0.5 - y as f32;
                if !inside_rounded_rect(local_x, local_y, width as f32, height as f32, radius) {
                    continue;
                }
                let color = shade(local_x, local_y);
                if color.alpha == 0 {
                    continue;
                }
                self.blend_pixel(px, py, color);
            }
        }
    }

    /// Fills a rounded rectangle with a linear gradient.
    pub fn fill_linear_gradient(
        &mut self,
        rect: nav_layout::Rect,
        gradient: &nav_css::LinearGradient,
        radius: nav_css::BorderRadius,
        clip: Option<nav_layout::Rect>,
    ) {
        let width = rect.width;
        let height = rect.height;
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let Some((dx, dy)) = gradient_direction(gradient.direction, width, height) else {
            return;
        };
        // The gradient line passes through the box centre; its length is the
        // box's extent projected on the direction vector.
        let length = width * dx.abs() + height * dy.abs();
        if length <= 0.0 {
            return;
        }
        let cx = width / 2.0;
        let cy = height / 2.0;
        let stops = &gradient.stops;
        self.fill_rect_shaded(
            rect.x.floor() as i32,
            rect.y.floor() as i32,
            rect.width.ceil() as i32,
            rect.height.ceil() as i32,
            radius,
            clip,
            |lx, ly| {
                let t = 0.5 + ((lx - cx) * dx + (ly - cy) * dy) / length;
                sample_gradient(stops, t)
            },
        );
    }

    pub fn draw_text(
        &mut self,
        origin: (i32, i32),
        text: &str,
        color: Color,
        style: TextStyle,
        engine: &TextEngine,
        clip: Option<nav_layout::Rect>,
    ) {
        if color.alpha == 0 || style.font_size <= 0.0 {
            return;
        }
        let metrics = engine.line_metrics(style);
        let line_box = style.used_line_height(metrics);
        let natural_height = metrics.ascent + metrics.descent;
        let half_leading = ((line_box - natural_height) / 2.0).max(0.0);
        let baseline = origin.1 as f32 + half_leading + metrics.ascent;
        let mut cursor_x = origin.0 as f32;
        for ch in text.chars() {
            if ch == '\n' {
                cursor_x = origin.0 as f32;
                continue;
            }
            if let Some(glyph) = engine.rasterize(ch, style) {
                let origin_x = (cursor_x + glyph.left as f32).round() as i32;
                let origin_y = (baseline - glyph.top as f32).round() as i32;
                for row in 0..glyph.height {
                    for col in 0..glyph.width {
                        let coverage = glyph.coverage[row * glyph.width + col];
                        if coverage == 0 {
                            continue;
                        }
                        let alpha = (u16::from(color.alpha) * u16::from(coverage) / 255) as u8;
                        if alpha == 0 {
                            continue;
                        }
                        self.fill_rect_clipped(
                            origin_x + col as i32,
                            origin_y + row as i32,
                            1,
                            1,
                            Color { alpha, ..color },
                            nav_css::BorderRadius::default(),
                            clip,
                        );
                    }
                }
            }
            cursor_x += engine.advance(ch, style);
        }
    }

    /// Draws a decoded RGBA image, scaled to `rect` and filtered by averaging
    /// the source pixels that fall under each destination pixel.
    ///
    /// The sampling footprint is at least one source pixel wide, so enlarged
    /// images are interpolated smoothly and reduced images are box-filtered
    /// instead of point-sampled.
    pub fn draw_image(
        &mut self,
        rect: nav_layout::Rect,
        image: &nav_layout::ImageData,
        radius: nav_css::BorderRadius,
        clip: Option<nav_layout::Rect>,
    ) {
        self.draw_image_cropped(
            rect,
            nav_layout::Rect {
                x: 0.0,
                y: 0.0,
                width: image.width as f32,
                height: image.height as f32,
            },
            image,
            radius,
            clip,
        );
    }

    /// Draws the `src_rect` region (in source pixels) of a decoded image,
    /// scaled into `rect`; see [`Canvas::draw_image`].
    #[allow(clippy::too_many_arguments)]
    pub fn draw_image_cropped(
        &mut self,
        rect: nav_layout::Rect,
        src_rect: nav_layout::Rect,
        image: &nav_layout::ImageData,
        radius: nav_css::BorderRadius,
        clip: Option<nav_layout::Rect>,
    ) {
        if image.width == 0
            || image.height == 0
            || rect.width <= 0.0
            || rect.height <= 0.0
            || src_rect.width <= 0.0
            || src_rect.height <= 0.0
        {
            return;
        }
        let mut x0 = rect.x.floor() as i32;
        let mut y0 = rect.y.floor() as i32;
        let mut x1 = (rect.x + rect.width).ceil() as i32;
        let mut y1 = (rect.y + rect.height).ceil() as i32;
        if let Some(clip) = clip {
            x0 = x0.max(clip.x.floor() as i32);
            y0 = y0.max(clip.y.floor() as i32);
            x1 = x1.min((clip.x + clip.width).ceil() as i32);
            y1 = y1.min((clip.y + clip.height).ceil() as i32);
        }
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let x0 = x0.max(0) as u32;
        let y0 = y0.max(0) as u32;
        let x1 = (x1.max(0) as u32).min(self.width);
        let y1 = (y1.max(0) as u32).min(self.height);
        let scale_x = src_rect.width / rect.width;
        let scale_y = src_rect.height / rect.height;
        let footprint_x = scale_x.max(1.0);
        let footprint_y = scale_y.max(1.0);
        for py in y0..y1 {
            for px in x0..x1 {
                let local_x = px as f32 + 0.5 - rect.x;
                let local_y = py as f32 + 0.5 - rect.y;
                if !inside_rounded_rect(local_x, local_y, rect.width, rect.height, radius) {
                    continue;
                }
                let color = sample_image_area(
                    image,
                    src_rect.x + local_x * scale_x,
                    src_rect.y + local_y * scale_y,
                    footprint_x,
                    footprint_y,
                );
                self.blend_pixel(px, py, color);
            }
        }
    }

    /// Draws one `box-shadow` layer for the border box `rect`.
    ///
    /// The shadow shape is the rounded border box, grown or shrunk by
    /// `spread` and translated by the offsets. Outside shadows show the
    /// shape blurred outward; inset shadows show its complement inside the
    /// box. Blur is a smooth falloff over the signed distance to the shape.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_box_shadow(
        &mut self,
        rect: nav_layout::Rect,
        offset_x: f32,
        offset_y: f32,
        blur: f32,
        spread: f32,
        color: Color,
        inset: bool,
        radius: nav_css::BorderRadius,
        clip: Option<nav_layout::Rect>,
    ) {
        if color.alpha == 0 || rect.width <= 0.0 || rect.height <= 0.0 {
            return;
        }
        let grow = if inset { -spread } else { spread };
        let shape = nav_layout::Rect {
            x: rect.x + offset_x - grow,
            y: rect.y + offset_y - grow,
            width: (rect.width + 2.0 * grow).max(0.0),
            height: (rect.height + 2.0 * grow).max(0.0),
        };
        let resolve = |value: f32| {
            let resolved = if value < 0.0 {
                -value * rect.width.min(rect.height)
            } else {
                value
            };
            (resolved + grow)
                .clamp(0.0, shape.width.min(shape.height) / 2.0)
                .max(0.0)
        };
        let radii = (
            resolve(radius.top_left),
            resolve(radius.top_right),
            resolve(radius.bottom_right),
            resolve(radius.bottom_left),
        );
        // Pixels that can receive shadow: the shape blurred outward, or the
        // box itself for inset shadows.
        let bounds = if inset {
            rect
        } else {
            nav_layout::Rect {
                x: shape.x - blur,
                y: shape.y - blur,
                width: shape.width + 2.0 * blur,
                height: shape.height + 2.0 * blur,
            }
        };
        let mut x0 = bounds.x.floor() as i32;
        let mut y0 = bounds.y.floor() as i32;
        let mut x1 = (bounds.x + bounds.width).ceil() as i32;
        let mut y1 = (bounds.y + bounds.height).ceil() as i32;
        if let Some(clip) = clip {
            x0 = x0.max(clip.x.floor() as i32);
            y0 = y0.max(clip.y.floor() as i32);
            x1 = x1.min((clip.x + clip.width).ceil() as i32);
            y1 = y1.min((clip.y + clip.height).ceil() as i32);
        }
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let x0 = x0.max(0) as u32;
        let y0 = y0.max(0) as u32;
        let x1 = (x1.max(0) as u32).min(self.width);
        let y1 = (y1.max(0) as u32).min(self.height);
        let falloff = |distance: f32| -> f32 {
            if blur <= 0.0 {
                return if distance <= 0.0 { 1.0 } else { 0.0 };
            }
            let t = (0.5 - distance / blur).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        for py in y0..y1 {
            for px in x0..x1 {
                let center_x = px as f32 + 0.5;
                let center_y = py as f32 + 0.5;
                let mut factor = falloff(rounded_rect_sdf(center_x, center_y, shape, radii));
                if inset {
                    factor = 1.0 - factor;
                }
                if factor <= 0.0 {
                    continue;
                }
                let alpha = ((color.alpha as f32) * factor).round().clamp(0.0, 255.0) as u8;
                if alpha == 0 {
                    continue;
                }
                self.blend_pixel(px, py, Color { alpha, ..color });
            }
        }
    }

    /// Draws a rounded outline ring. `rect` is the outer edge and `width` is
    /// the stroke thickness, so the ring covers `rect` minus its inset copy.
    pub fn draw_outline(
        &mut self,
        rect: nav_layout::Rect,
        radius: nav_css::BorderRadius,
        width: f32,
        color: Color,
        clip: Option<nav_layout::Rect>,
    ) {
        if width <= 0.0 || color.alpha == 0 || rect.width <= 0.0 || rect.height <= 0.0 {
            return;
        }
        let mut x0 = rect.x.floor() as i32;
        let mut y0 = rect.y.floor() as i32;
        let mut x1 = (rect.x + rect.width).ceil() as i32;
        let mut y1 = (rect.y + rect.height).ceil() as i32;
        if let Some(clip) = clip {
            x0 = x0.max(clip.x.floor() as i32);
            y0 = y0.max(clip.y.floor() as i32);
            x1 = x1.min((clip.x + clip.width).ceil() as i32);
            y1 = y1.min((clip.y + clip.height).ceil() as i32);
        }
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let x0 = x0.max(0) as u32;
        let y0 = y0.max(0) as u32;
        let x1 = (x1.max(0) as u32).min(self.width);
        let y1 = (y1.max(0) as u32).min(self.height);
        let inner_width = rect.width - width * 2.0;
        let inner_height = rect.height - width * 2.0;
        let inset = |value: f32| {
            if value < 0.0 {
                value
            } else {
                (value - width).max(0.0)
            }
        };
        let inner_radius = nav_css::BorderRadius {
            top_left: inset(radius.top_left),
            top_right: inset(radius.top_right),
            bottom_right: inset(radius.bottom_right),
            bottom_left: inset(radius.bottom_left),
        };
        for py in y0..y1 {
            for px in x0..x1 {
                let local_x = px as f32 + 0.5 - rect.x;
                let local_y = py as f32 + 0.5 - rect.y;
                if !inside_rounded_rect(local_x, local_y, rect.width, rect.height, radius) {
                    continue;
                }
                let in_hole = inner_width > 0.0
                    && inner_height > 0.0
                    && inside_rounded_rect(
                        local_x - width,
                        local_y - width,
                        inner_width,
                        inner_height,
                        inner_radius,
                    );
                if !in_hole {
                    self.blend_pixel(px, py, color);
                }
            }
        }
    }

    fn blend_pixel(&mut self, x: u32, y: u32, src: Color) {
        let idx = ((y * self.width + x) as usize) * 4;
        if src.alpha == 255 {
            self.pixels[idx] = src.red;
            self.pixels[idx + 1] = src.green;
            self.pixels[idx + 2] = src.blue;
            self.pixels[idx + 3] = 255;
            return;
        }
        let sa = src.alpha as f32 / 255.0;
        let da = self.pixels[idx + 3] as f32 / 255.0;
        let out_a = sa + da * (1.0 - sa);
        if out_a <= 0.0 {
            self.pixels[idx] = 0;
            self.pixels[idx + 1] = 0;
            self.pixels[idx + 2] = 0;
            self.pixels[idx + 3] = 0;
            return;
        }
        let blend = |s: u8, d: u8| -> u8 {
            let s = s as f32 / 255.0;
            let d = d as f32 / 255.0;
            (((s * sa + d * da * (1.0 - sa)) / out_a) * 255.0).round() as u8
        };
        self.pixels[idx] = blend(src.red, self.pixels[idx]);
        self.pixels[idx + 1] = blend(src.green, self.pixels[idx + 1]);
        self.pixels[idx + 2] = blend(src.blue, self.pixels[idx + 2]);
        self.pixels[idx + 3] = (out_a * 255.0).round() as u8;
    }

    /// Encodes the canvas as a PPM (P6) image.
    pub fn to_ppm(&self) -> Vec<u8> {
        let header = format!("P6\n{} {}\n255\n", self.width, self.height);
        let mut out =
            Vec::with_capacity(header.len() + (self.width as usize * self.height as usize * 3));
        out.extend_from_slice(header.as_bytes());
        let (chunks, _) = self.pixels.as_chunks::<4>();
        for [r, g, b, _a] in chunks {
            out.push(*r);
            out.push(*g);
            out.push(*b);
        }
        out
    }
}

/// Returns the unit direction vector of a gradient for a box of the given
/// size.
fn gradient_direction(
    direction: nav_css::GradientDirection,
    width: f32,
    height: f32,
) -> Option<(f32, f32)> {
    match direction {
        nav_css::GradientDirection::Angle(degrees) => {
            let radians = degrees.to_radians();
            Some((radians.sin(), -radians.cos()))
        }
        nav_css::GradientDirection::Corner { right, bottom } => {
            // `to top right` points along the box diagonal, so the direction
            // depends on the box size.
            let vx = if right { height } else { -height };
            let vy = if bottom { width } else { -width };
            let length = (vx * vx + vy * vy).sqrt();
            (length > 0.0).then(|| (vx / length, vy / length))
        }
    }
}

fn sample_gradient(stops: &[nav_css::GradientStop], t: f32) -> Color {
    let Some(first) = stops.first() else {
        return Color::TRANSPARENT;
    };
    if t <= first.position {
        return first.color;
    }
    let mut previous = first;
    for stop in &stops[1..] {
        if t < stop.position {
            let span = stop.position - previous.position;
            if span <= 0.0 {
                return stop.color;
            }
            let factor = ((t - previous.position) / span).clamp(0.0, 1.0);
            return mix_color(previous.color, stop.color, factor);
        }
        previous = stop;
    }
    previous.color
}

fn mix_color(from: Color, to: Color, factor: f32) -> Color {
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * factor).round() as u8;
    Color {
        red: mix(from.red, to.red),
        green: mix(from.green, to.green),
        blue: mix(from.blue, to.blue),
        alpha: mix(from.alpha, to.alpha),
    }
}

/// Thickness of the overlay scrollbars, in logical pixels.
const SCROLLBAR_THICKNESS: f32 = 10.0;
/// Gap between a scrollbar and the edge of its viewport or container.
const SCROLLBAR_MARGIN: f32 = 2.0;
/// Smallest thumb length so a long document still leaves something to grab.
const SCROLLBAR_MIN_THUMB: f32 = 24.0;
/// Overlay thumb color: light enough to stand out on the dark page while
/// letting the content show through.
const SCROLLBAR_COLOR: Color = Color {
    red: 200,
    green: 200,
    blue: 200,
    alpha: 153,
};

/// Placement of a scrollbar thumb along its track.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollbarThumb {
    /// Distance from the start of the track to the start of the thumb.
    pub offset: f32,
    /// Thumb length along the track.
    pub length: f32,
}

/// Computes a proportionally sized thumb for `content` scrolled inside a
/// `track`-long viewport.
///
/// Returns `None` when the content fits and no scrollbar is needed.
pub fn scrollbar_thumb(track: f32, content: f32, scroll: f32) -> Option<ScrollbarThumb> {
    if track <= 0.0 || content <= track {
        return None;
    }
    let length = (track * track / content)
        .max(SCROLLBAR_MIN_THUMB.min(track))
        .min(track);
    let max_scroll = content - track;
    let position = (scroll.clamp(0.0, max_scroll) / max_scroll) * (track - length);
    Some(ScrollbarThumb {
        offset: position,
        length,
    })
}

/// A scrollbar groove and its thumb, in canvas coordinates.
///
/// The viewer uses the same geometry for hit-testing and dragging that the
/// rasterizer uses for painting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scrollbar {
    /// The full draggable groove.
    pub track: nav_layout::Rect,
    /// The thumb inside the groove.
    pub thumb: nav_layout::Rect,
}

/// Computes the document scrollbar along the right edge of the viewport.
pub fn vertical_scrollbar(
    viewport_width: f32,
    viewport_height: f32,
    content_height: f32,
    scroll_y: f32,
) -> Option<Scrollbar> {
    let thumb = scrollbar_thumb(viewport_height, content_height, scroll_y)?;
    let x = viewport_width - SCROLLBAR_MARGIN - SCROLLBAR_THICKNESS;
    Some(Scrollbar {
        track: nav_layout::Rect {
            x,
            y: 0.0,
            width: SCROLLBAR_THICKNESS,
            height: viewport_height,
        },
        thumb: nav_layout::Rect {
            x,
            y: thumb.offset,
            width: SCROLLBAR_THICKNESS,
            height: thumb.length,
        },
    })
}

/// Computes a horizontal scrollbar along the bottom of a scroll container.
pub fn horizontal_scrollbar(
    rect: nav_layout::Rect,
    max_scroll_x: f32,
    scroll_x: f32,
) -> Option<Scrollbar> {
    let thumb = scrollbar_thumb(rect.width, rect.width + max_scroll_x, scroll_x)?;
    let y = rect.y + rect.height - SCROLLBAR_MARGIN - SCROLLBAR_THICKNESS;
    Some(Scrollbar {
        track: nav_layout::Rect {
            x: rect.x,
            y,
            width: rect.width,
            height: SCROLLBAR_THICKNESS,
        },
        thumb: nav_layout::Rect {
            x: rect.x + thumb.offset,
            y,
            width: thumb.length,
            height: SCROLLBAR_THICKNESS,
        },
    })
}

/// Paints a thumb into the canvas.
pub fn paint_scrollbar(canvas: &mut Canvas, scrollbar: Scrollbar) {
    let thumb = scrollbar.thumb;
    canvas.fill_rect(
        thumb.x.round() as i32,
        thumb.y.round() as i32,
        thumb.width.round() as i32,
        thumb.height.round() as i32,
        SCROLLBAR_COLOR,
    );
}

/// Paints the document scrollbar along the right edge of the viewport.
pub fn paint_vertical_scrollbar(
    canvas: &mut Canvas,
    viewport_height: f32,
    content_height: f32,
    scroll_y: f32,
) {
    let width = canvas.width() as f32;
    if let Some(scrollbar) = vertical_scrollbar(width, viewport_height, content_height, scroll_y) {
        paint_scrollbar(canvas, scrollbar);
    }
}

/// Paints a horizontal scrollbar along the bottom of a scroll container.
pub fn paint_horizontal_scrollbar(
    canvas: &mut Canvas,
    rect: nav_layout::Rect,
    max_scroll_x: f32,
    scroll_x: f32,
) {
    if let Some(scrollbar) = horizontal_scrollbar(rect, max_scroll_x, scroll_x) {
        paint_scrollbar(canvas, scrollbar);
    }
}

/// Renders a display list into a canvas.
pub fn render_to_canvas(list: &DisplayList, width: u32, height: u32, background: Color) -> Canvas {
    render_to_canvas_scrolled(list, width, height, background, 0.0)
}

/// Renders a display list into a canvas with a scroll offset.
pub fn render_to_canvas_scrolled(
    list: &DisplayList,
    width: u32,
    height: u32,
    background: Color,
    scroll_y: f32,
) -> Canvas {
    let mut canvas = Canvas::new(width, height, background);
    let scroll_y = scroll_y.round() as i32;
    for item in list.items() {
        match item {
            DisplayItem::FillRect {
                rect,
                color,
                radius,
                clip,
            } => {
                let clip = clip.map(|clip| shift_rect(clip, -scroll_y));
                canvas.fill_rect_clipped(
                    rect.x.floor() as i32,
                    rect.y.floor() as i32 - scroll_y,
                    rect.width.ceil() as i32,
                    rect.height.ceil() as i32,
                    *color,
                    *radius,
                    clip,
                );
            }
            DisplayItem::LinearGradient {
                rect,
                gradient,
                radius,
                clip,
            } => {
                let clip = clip.map(|clip| shift_rect(clip, -scroll_y));
                canvas.fill_linear_gradient(
                    nav_layout::Rect {
                        y: rect.y - scroll_y as f32,
                        ..*rect
                    },
                    gradient,
                    *radius,
                    clip,
                );
            }
            DisplayItem::Text {
                x,
                y,
                text,
                color,
                font_size,
                line_height,
                letter_spacing,
                face,
                family,
                family_name,
                clip,
            } => {
                let clip = clip.map(|clip| shift_rect(clip, -scroll_y));
                let style = TextStyle::new(*font_size)
                    .with_line_height(*line_height)
                    .with_letter_spacing(*letter_spacing)
                    .with_face(*face)
                    .with_family(*family)
                    .with_family_name(family_name.as_deref());
                canvas.draw_text(
                    (x.round() as i32, y.round() as i32 - scroll_y),
                    text,
                    *color,
                    style,
                    list.text_engine(),
                    clip,
                );
            }
            DisplayItem::Image {
                rect,
                src_rect,
                image,
                radius,
                clip,
            } => {
                let clip = clip.map(|clip| shift_rect(clip, -scroll_y));
                canvas.draw_image_cropped(
                    nav_layout::Rect {
                        y: rect.y - scroll_y as f32,
                        ..*rect
                    },
                    *src_rect,
                    image,
                    *radius,
                    clip,
                );
            }
            DisplayItem::BoxShadow {
                rect,
                offset_x,
                offset_y,
                blur,
                spread,
                color,
                inset,
                radius,
                clip,
            } => {
                let clip = clip.map(|clip| shift_rect(clip, -scroll_y));
                canvas.draw_box_shadow(
                    nav_layout::Rect {
                        y: rect.y - scroll_y as f32,
                        ..*rect
                    },
                    *offset_x,
                    *offset_y,
                    *blur,
                    *spread,
                    *color,
                    *inset,
                    *radius,
                    clip,
                );
            }
            DisplayItem::Outline {
                rect,
                radius,
                width,
                color,
                clip,
            } => {
                let clip = clip.map(|clip| shift_rect(clip, -scroll_y));
                canvas.draw_outline(
                    nav_layout::Rect {
                        y: rect.y - scroll_y as f32,
                        ..*rect
                    },
                    *radius,
                    *width,
                    *color,
                    clip,
                );
            }
        }
    }
    canvas
}

fn shift_rect(rect: nav_layout::Rect, dy: i32) -> nav_layout::Rect {
    nav_layout::Rect {
        y: rect.y + dy as f32,
        ..rect
    }
}
