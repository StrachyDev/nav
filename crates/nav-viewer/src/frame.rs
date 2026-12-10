// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Composition of the window frame: canvases are copied into the `0RGB`
//! buffer that `softbuffer` presents, and icons are stroked on top.

use nav_engine::{Canvas, Color};

/// A mutable view of the window buffer.
pub struct Frame<'a> {
    pixels: &'a mut [u32],
    width: u32,
    height: u32,
}

/// A line segment with round caps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    from: (f32, f32),
    to: (f32, f32),
}

impl Stroke {
    pub fn new(from: (f32, f32), to: (f32, f32)) -> Self {
        Self { from, to }
    }

    /// Distance from `point` to the segment.
    fn distance(&self, point: (f32, f32)) -> f32 {
        let (ax, ay) = self.from;
        let (bx, by) = self.to;
        let (dx, dy) = (bx - ax, by - ay);
        let length = dx * dx + dy * dy;
        let t = if length > 0.0 {
            (((point.0 - ax) * dx + (point.1 - ay) * dy) / length).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (cx, cy) = (ax + t * dx, ay + t * dy);
        ((point.0 - cx).powi(2) + (point.1 - cy).powi(2)).sqrt()
    }
}

impl<'a> Frame<'a> {
    pub fn new(pixels: &'a mut [u32], width: u32, height: u32) -> Self {
        Self {
            pixels,
            width,
            height,
        }
    }

    /// Copies `canvas` with its top-left corner at `(x, y)`, blending pixels
    /// that are not fully opaque.
    pub fn blit(&mut self, canvas: &Canvas, x: i32, y: i32) {
        let source_width = canvas.width() as i32;
        // Visible columns of the canvas once clipped to the frame.
        let first_col = (-x).max(0);
        let last_col = (self.width as i32 - x).min(source_width);
        if first_col >= last_col {
            return;
        }
        let row_bytes = source_width as usize * 4;
        for (row, line) in canvas.pixels().chunks_exact(row_bytes).enumerate() {
            let target_y = y + row as i32;
            if target_y < 0 {
                continue;
            }
            if target_y >= self.height as i32 {
                break;
            }
            let start = (target_y as u32 * self.width) as usize + (x + first_col) as usize;
            let count = (last_col - first_col) as usize;
            let Some(targets) = self.pixels.get_mut(start..start + count) else {
                continue;
            };
            let (sources, _) = line[first_col as usize * 4..last_col as usize * 4].as_chunks::<4>();
            for (pixel, &[r, g, b, a]) in targets.iter_mut().zip(sources) {
                *pixel = match a {
                    255 => pack(r, g, b),
                    0 => *pixel,
                    _ => blend(*pixel, Color::rgb(r, g, b), f32::from(a) / 255.0),
                };
            }
        }
    }

    /// Strokes segments with round caps and anti-aliased edges. Overlapping
    /// segments are merged before blending, so joints are not darker.
    pub fn draw_strokes(&mut self, strokes: &[Stroke], width: f32, color: Color) {
        if strokes.is_empty() || width <= 0.0 {
            return;
        }
        let half = width / 2.0;
        let pad = half + 1.0;
        let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for stroke in strokes {
            for (x, y) in [stroke.from, stroke.to] {
                left = left.min(x - pad);
                top = top.min(y - pad);
                right = right.max(x + pad);
                bottom = bottom.max(y + pad);
            }
        }
        let x0 = left.floor().max(0.0) as u32;
        let y0 = top.floor().max(0.0) as u32;
        let x1 = (right.ceil().max(0.0) as u32).min(self.width);
        let y1 = (bottom.ceil().max(0.0) as u32).min(self.height);
        for y in y0..y1 {
            for x in x0..x1 {
                let center = (x as f32 + 0.5, y as f32 + 0.5);
                let distance = strokes
                    .iter()
                    .map(|stroke| stroke.distance(center))
                    .fold(f32::MAX, f32::min);
                let coverage = (half + 0.5 - distance).clamp(0.0, 1.0);
                if coverage <= 0.0 {
                    continue;
                }
                let index = (y * self.width + x) as usize;
                if let Some(pixel) = self.pixels.get_mut(index) {
                    *pixel = blend(*pixel, color, coverage);
                }
            }
        }
    }
}

fn pack(r: u8, g: u8, b: u8) -> u32 {
    (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
}

fn blend(destination: u32, color: Color, coverage: f32) -> u32 {
    let mix = |shift: u32, value: u8| {
        let below = ((destination >> shift) & 0xff) as f32;
        (below + (f32::from(value) - below) * coverage).round() as u8
    };
    pack(mix(16, color.red), mix(8, color.green), mix(0, color.blue))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blit_copies_opaque_pixels_and_clips() {
        let mut pixels = vec![0u32; 4 * 3];
        let canvas = Canvas::new(2, 2, Color::rgb(255, 0, 0));
        let mut frame = Frame::new(&mut pixels, 4, 3);
        frame.blit(&canvas, 3, 2);
        assert_eq!(pixels[2 * 4 + 3], 0x00ff_0000);
        assert_eq!(pixels.iter().filter(|&&pixel| pixel != 0).count(), 1);
    }

    #[test]
    fn strokes_cover_their_line_and_fade_at_the_edges() {
        let mut pixels = vec![0x00ff_ffffu32; 10 * 10];
        let mut frame = Frame::new(&mut pixels, 10, 10);
        frame.draw_strokes(&[Stroke::new((1.0, 5.0), (9.0, 5.0))], 2.0, Color::BLACK);
        // Pixel rows 4 and 5 straddle y = 5 and are fully covered.
        assert_eq!(pixels[4 * 10 + 5], 0);
        assert_eq!(pixels[5 * 10 + 5], 0);
        // Far rows are untouched.
        assert_eq!(pixels[5], 0x00ff_ffff);
        assert_eq!(pixels[9 * 10 + 5], 0x00ff_ffff);
    }

    #[test]
    fn segment_distance_uses_the_closest_point() {
        let stroke = Stroke::new((0.0, 0.0), (10.0, 0.0));
        assert_eq!(stroke.distance((5.0, 3.0)), 3.0);
        assert_eq!(stroke.distance((13.0, 4.0)), 5.0);
    }
}
