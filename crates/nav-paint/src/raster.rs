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
        if color.alpha == 0 || width <= 0 || height <= 0 {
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
                self.blend_pixel(px, py, color);
            }
        }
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

    /// Draws a decoded RGBA image, scaled to `rect` with nearest-neighbour
    /// sampling, blending each source pixel onto the canvas.
    pub fn draw_image(
        &mut self,
        rect: nav_layout::Rect,
        image: &nav_layout::ImageData,
        radius: nav_css::BorderRadius,
        clip: Option<nav_layout::Rect>,
    ) {
        if image.width == 0 || image.height == 0 || rect.width <= 0.0 || rect.height <= 0.0 {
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
        let scale_x = image.width as f32 / rect.width;
        let scale_y = image.height as f32 / rect.height;
        for py in y0..y1 {
            let sy = (((py as f32 + 0.5 - rect.y) * scale_y) as u32).min(image.height - 1);
            for px in x0..x1 {
                let local_x = px as f32 + 0.5 - rect.x;
                let local_y = py as f32 + 0.5 - rect.y;
                if !inside_rounded_rect(local_x, local_y, rect.width, rect.height, radius) {
                    continue;
                }
                let sx = (((px as f32 + 0.5 - rect.x) * scale_x) as u32).min(image.width - 1);
                let idx = ((sy * image.width + sx) as usize) * 4;
                let color = Color {
                    red: image.pixels[idx],
                    green: image.pixels[idx + 1],
                    blue: image.pixels[idx + 2],
                    alpha: image.pixels[idx + 3],
                };
                self.blend_pixel(px, py, color);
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
            DisplayItem::Text {
                x,
                y,
                text,
                color,
                font_size,
                line_height,
                clip,
            } => {
                let clip = clip.map(|clip| shift_rect(clip, -scroll_y));
                let style = TextStyle::new(*font_size).with_line_height(*line_height);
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
                image,
                radius,
                clip,
            } => {
                let clip = clip.map(|clip| shift_rect(clip, -scroll_y));
                canvas.draw_image(
                    nav_layout::Rect {
                        y: rect.y - scroll_y as f32,
                        ..*rect
                    },
                    image,
                    *radius,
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
