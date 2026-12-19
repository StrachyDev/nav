// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_css::Color;
use nav_paint::Canvas;
use nav_viewer::frame::{Frame, Stroke};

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
