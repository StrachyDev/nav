// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;
use std::sync::Arc;

use nav_css::{Color, StyleTree};
use nav_dom::{Attribute, Document, NodeId};
use nav_layout::{ImageData, LayoutTree};
use nav_paint::{
    DisplayItem, build_display_list, build_display_list_sticky, build_display_list_with_scroll,
    render_to_canvas,
};
use nav_text::TextEngine;

fn fill_index(items: &[DisplayItem], color: Color) -> Option<usize> {
    items.iter().position(|item| {
        matches!(item, DisplayItem::FillRect { color: c, .. } if *c == color)
    })
}

fn text_index(items: &[DisplayItem]) -> Option<usize> {
    items.iter().position(|item| matches!(item, DisplayItem::Text { .. }))
}

fn assert_before(items: &[DisplayItem], first: Option<usize>, second: Option<usize>, msg: &str) {
    let first = first.unwrap_or_else(|| panic!("missing first item: {msg}"));
    let second = second.unwrap_or_else(|| panic!("missing second item: {msg}"));
    assert!(first < second, "{msg}: first={first} second={second}");
}

fn element(document: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let node = document.create_element(
        name,
        attrs
            .iter()
            .map(|(name, value)| Attribute::new(*name, *value)),
    );
    document.append_child(parent, node).expect("append");
    node
}

fn text(document: &mut Document, parent: NodeId, value: &str) -> NodeId {
    let node = document.create_text(value);
    document.append_child(parent, node).expect("append");
    node
}

#[test]
fn sticky_box_is_painted_at_the_scrolled_position() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let container = element(
        &mut document,
        body,
        "div",
        &[("style", "height:400px;margin:0")],
    );
    element(
        &mut document,
        container,
        "div",
        &[("style", "height:30px;margin:0")],
    );
    element(
        &mut document,
        container,
        "div",
        &[(
            "style",
            "position:sticky;top:10px;height:20px;margin:0;background-color:#ff0000",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);

    let plain = build_display_list(&layout);
    let plain_y = plain
        .items()
        .iter()
        .find_map(|item| match item {
            DisplayItem::FillRect { rect, color, .. } if *color == Color::rgb(255, 0, 0) => {
                Some(rect.y)
            }
            _ => None,
        })
        .expect("sticky background");

    let scrolled = build_display_list_sticky(&layout, &HashMap::new(), 50.0, 600.0);
    let scrolled_y = scrolled
        .items()
        .iter()
        .find_map(|item| match item {
            DisplayItem::FillRect { rect, color, .. } if *color == Color::rgb(255, 0, 0) => {
                Some(rect.y)
            }
            _ => None,
        })
        .expect("sticky background");

    assert_eq!(scrolled_y - plain_y, 30.0);
}

#[test]
fn builds_display_list_with_background_and_text() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let p = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;background-color:#ff0000;color:#00ff00")],
    );
    text(&mut document, p, "Hi");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 100.0);
    let list = build_display_list(&layout);

    assert!(list.items().iter().any(|item| matches!(
        item,
        DisplayItem::FillRect { color, .. } if *color == Color::rgb(255, 0, 0)
    )));
    assert!(list.items().iter().any(|item| matches!(
        item,
        DisplayItem::Text { text, color, .. } if text == "Hi" && *color == Color::rgb(0, 255, 0)
    )));
}

#[test]
fn display_contents_paints_children_without_its_own_box() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let contents = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "display:contents;background-color:#ff0000;border:5px solid #00ff00",
        )],
    );
    element(
        &mut document,
        contents,
        "span",
        &[(
            "style",
            "display:block;width:10px;height:10px;background-color:#0000ff",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 100.0);
    let list = build_display_list(&layout);

    assert!(list.items().iter().any(|item| matches!(
        item,
        DisplayItem::FillRect { color, .. } if *color == Color::rgb(0, 0, 255)
    )));
    assert!(!list.items().iter().any(|item| matches!(
        item,
        DisplayItem::FillRect { color, .. }
            if *color == Color::rgb(255, 0, 0) || *color == Color::rgb(0, 255, 0)
    )));
}

#[test]
fn renders_linear_gradient_backgrounds() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "width:40px;height:10px;background-image:linear-gradient(to right,#ff0000,#0000ff)",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 40.0);
    let list = build_display_list(&layout);
    let canvas = render_to_canvas(&list, 40, 10, Color::WHITE);
    let pixels = canvas.pixels();
    let pixel = |x: usize, y: usize| {
        let index = (y * 40 + x) * 4;
        (pixels[index], pixels[index + 1], pixels[index + 2])
    };

    let (red, _, blue) = pixel(1, 5);
    assert!(
        red > 200 && blue < 40,
        "left side should be red: {red}/{blue}"
    );
    let (red, _, blue) = pixel(38, 5);
    assert!(
        blue > 200 && red < 40,
        "right side should be blue: {red}/{blue}"
    );
}

#[test]
fn renders_background_image_with_cover_sizing() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "width:40px;height:20px;background-image:url(hero.png);\
             background-size:cover;background-position:center;background-repeat:no-repeat",
        )],
    );

    // 20x20 source: left half red, right half blue. Cover scales it ×2 to
    // 40x40 and centers it, cropping 10px top and bottom.
    let mut pixels = vec![0u8; 20 * 20 * 4];
    for y in 0..20 {
        for x in 0..20 {
            let index = (y * 20 + x) * 4;
            let (red, blue) = if x < 10 { (255, 0) } else { (0, 255) };
            pixels[index] = red;
            pixels[index + 2] = blue;
            pixels[index + 3] = 255;
        }
    }
    let image = Arc::new(ImageData {
        width: 20,
        height: 20,
        pixels: Arc::from(pixels),
    });
    let generated = HashMap::from([("hero.png".to_owned(), image)]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build_with_viewport_and_generated_images(
        &document,
        &styles,
        40.0,
        20.0,
        &HashMap::new(),
        &generated,
        Arc::new(TextEngine::bitmap()),
    );
    let list = build_display_list(&layout);

    let rects: Vec<_> = list
        .items()
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Image { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect();
    assert_eq!(rects.len(), 1, "one background tile: {rects:?}");
    assert_eq!((rects[0].width, rects[0].height), (40.0, 40.0));
    assert_eq!(rects[0].y, -10.0, "centered cover crop");

    let canvas = render_to_canvas(&list, 40, 20, Color::WHITE);
    let pixels = canvas.pixels();
    let pixel = |x: usize, y: usize| {
        let index = (y * 40 + x) * 4;
        (pixels[index], pixels[index + 2])
    };
    assert_eq!(pixel(1, 10), (255, 0), "left edge is the red half");
    assert_eq!(pixel(38, 10), (0, 255), "right edge is the blue half");
}

#[test]
fn paints_children_in_z_index_stacking_order() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let wrapper = element(
        &mut document,
        body,
        "div",
        &[("style", "position:relative;background-color:#000000")],
    );
    let child = |document: &mut Document, style: &str| {
        element(
            document,
            wrapper,
            "div",
            &[("style", &format!("height:10px;{style}"))],
        )
    };
    // Document order is deliberately not painting order.
    child(
        &mut document,
        "position:relative;z-index:2;background-color:#ff0000",
    );
    child(&mut document, "background-color:#00ff00");
    child(
        &mut document,
        "position:absolute;width:10px;z-index:-1;background-color:#0000ff",
    );
    child(&mut document, "position:relative;background-color:#ff00ff");
    child(
        &mut document,
        "position:relative;z-index:1;background-color:#ffff00",
    );
    // z-index on a static box does not participate, so this stays in flow order.
    child(&mut document, "z-index:99;background-color:#00ffff");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 100.0);
    let list = build_display_list(&layout);

    let colors: Vec<Color> = list
        .items()
        .iter()
        .filter_map(|item| match item {
            DisplayItem::FillRect { color, .. } => Some(*color),
            _ => None,
        })
        .collect();
    assert_eq!(
        colors,
        [
            Color::rgb(0, 0, 0),     // wrapper background
            Color::rgb(0, 0, 255),   // z-index: -1
            Color::rgb(0, 255, 0),   // normal flow
            Color::rgb(0, 255, 255), // normal flow (static z-index ignored)
            Color::rgb(255, 0, 255), // positioned, z-index: auto
            Color::rgb(255, 255, 0), // z-index: 1
            Color::rgb(255, 0, 0),   // z-index: 2
        ]
    );
}

#[test]
fn renders_box_shadow_behind_the_box() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "width:20px;height:20px;background-color:#ff0000;box-shadow:10px 10px 0 #000000",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 100.0);
    let list = build_display_list(&layout);

    let shadow_at = list
        .items()
        .iter()
        .position(|item| matches!(item, DisplayItem::BoxShadow { .. }));
    let background_at = list.items().iter().position(
        |item| matches!(item, DisplayItem::FillRect { color, .. } if *color == Color::RED),
    );
    assert!(
        shadow_at < background_at,
        "outer shadow paints before the box background: {shadow_at:?} !< {background_at:?}"
    );

    let canvas = render_to_canvas(&list, 40, 40, Color::WHITE);
    let pixel = |x: usize, y: usize| {
        let i = (y * 40 + x) * 4;
        let p = canvas.pixels();
        Color::rgb(p[i], p[i + 1], p[i + 2])
    };
    assert_eq!(pixel(5, 5), Color::RED, "box background covers the shadow");
    assert_eq!(pixel(25, 25), Color::BLACK, "shadow shows outside the box");
    assert_eq!(pixel(5, 25), Color::WHITE, "no shadow left of the shape");
    assert_eq!(pixel(25, 5), Color::WHITE, "no shadow above the shape");
}

#[test]
fn renders_inset_box_shadow_inside_the_box() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "width:20px;height:20px;background-color:#00ff00;box-shadow:inset 5px 0 0 #000000",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 100.0);
    let list = build_display_list(&layout);
    let canvas = render_to_canvas(&list, 20, 20, Color::WHITE);
    let pixel = |x: usize, y: usize| {
        let i = (y * 20 + x) * 4;
        let p = canvas.pixels();
        Color::rgb(p[i], p[i + 1], p[i + 2])
    };
    assert_eq!(
        pixel(2, 10),
        Color::BLACK,
        "inset strip along the left edge"
    );
    assert_eq!(
        pixel(10, 10),
        Color::rgb(0, 255, 0),
        "background shows past the strip"
    );
}

#[test]
fn paints_dashed_borders_with_gaps() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "width:40px;height:20px;margin:0;border:4px dashed #ff0000",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 100.0);
    let list = build_display_list(&layout);
    let canvas = render_to_canvas(&list, 48, 28, Color::WHITE);
    let pixel = |x: usize, y: usize| {
        let i = (y * 48 + x) * 4;
        let p = canvas.pixels();
        Color::rgb(p[i], p[i + 1], p[i + 2])
    };
    // Dashes are 3x and gaps 2x the 4px border thickness along each side.
    assert_eq!(pixel(2, 2), Color::RED, "top dash");
    assert_eq!(pixel(16, 2), Color::WHITE, "top gap");
    assert_eq!(pixel(2, 10), Color::RED, "left dash");
    assert_eq!(pixel(2, 20), Color::WHITE, "left gap");
}

#[test]
fn renders_table_cells_side_by_side() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let table = element(
        &mut document,
        body,
        "table",
        &[("style", "width:100px;margin:0")],
    );
    let row = element(&mut document, table, "tr", &[]);
    let left = element(
        &mut document,
        row,
        "td",
        &[("style", "background-color:#ff0000")],
    );
    text(&mut document, left, "x");
    let right = element(
        &mut document,
        row,
        "td",
        &[("style", "background-color:#0000ff")],
    );
    text(&mut document, right, "x");
    let row2 = element(&mut document, table, "tr", &[]);
    let wide = element(
        &mut document,
        row2,
        "td",
        &[("style", "background-color:#00ff00"), ("colspan", "2")],
    );
    text(&mut document, wide, "x");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 100.0);
    let list = build_display_list(&layout);
    let canvas = render_to_canvas(&list, 100, 60, Color::WHITE);
    let pixel = |x: usize, y: usize| {
        let i = (y * 100 + x) * 4;
        let p = canvas.pixels();
        Color::rgb(p[i], p[i + 1], p[i + 2])
    };
    assert_eq!(pixel(5, 5), Color::RED, "first column cell background");
    assert_eq!(pixel(95, 5), Color::BLUE, "second column cell background");
    assert_eq!(
        pixel(50, 30),
        Color::rgb(0, 255, 0),
        "colspan cell background"
    );
}

#[test]
fn renders_text_pixels() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let p = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;color:#000000;font-size:7px")],
    );
    text(&mut document, p, "H");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 50.0);
    let list = build_display_list(&layout);
    let canvas = render_to_canvas(&list, 20, 10, Color::WHITE);

    // 'H' should paint some black pixels near the origin.
    let mut black_pixels = 0;
    let (chunks, _) = canvas.pixels().as_chunks::<4>();
    for [r, g, b, _a] in chunks {
        if *r == 0 && *g == 0 && *b == 0 {
            black_pixels += 1;
        }
    }
    assert!(black_pixels > 5, "expected text pixels, got {black_pixels}");
}

#[test]
fn renders_background_rect() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let _div = element(
        &mut document,
        body,
        "div",
        &[("style", "width:0;background-color:#0000ff;padding:2px")],
    );
    // A zero content width leaves only the padding in the border box.

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 20.0);
    let list = build_display_list(&layout);
    let canvas = render_to_canvas(&list, 10, 10, Color::WHITE);

    let px = &canvas.pixels()[0..4];
    // Body margin is 0 and div has padding 2px so border box starts at 0,0.
    assert_eq!(px[0], 0);
    assert_eq!(px[1], 0);
    assert_eq!(px[2], 255);
}

#[test]
fn renders_solid_border_edges() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let _div = element(
        &mut document,
        body,
        "div",
        &[("style", "width:10px;height:10px;border:2px solid #ff0000")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 50.0);
    let list = build_display_list(&layout);
    let canvas = render_to_canvas(&list, 30, 30, Color::WHITE);

    let pixel = |x: usize, y: usize| {
        let offset = (y * canvas.width() as usize + x) * 4;
        &canvas.pixels()[offset..offset + 4]
    };

    assert_eq!(pixel(0, 0), [255, 0, 0, 255]);
    assert_eq!(pixel(13, 6), [255, 0, 0, 255]);
    assert_eq!(pixel(6, 13), [255, 0, 0, 255]);
    assert_eq!(pixel(13, 13), [255, 0, 0, 255]);
    assert_eq!(pixel(7, 7), [255, 255, 255, 255]);
    assert_eq!(pixel(14, 7), [255, 255, 255, 255]);
}

#[test]
fn clips_children_with_overflow_hidden() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let clip = element(
        &mut document,
        body,
        "div",
        &[("style", "height:20px;overflow:hidden")],
    );
    let _child = element(
        &mut document,
        clip,
        "div",
        &[("style", "height:100px;background-color:#ff0000")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 50.0);
    let list = build_display_list(&layout);
    let canvas = render_to_canvas(&list, 50, 50, Color::WHITE);

    let pixel = |x: usize, y: usize| {
        let offset = (y * canvas.width() as usize + x) * 4;
        &canvas.pixels()[offset..offset + 4]
    };

    assert_eq!(pixel(5, 10), [255, 0, 0, 255]);
    assert_eq!(pixel(5, 30), [255, 255, 255, 255]);
}

#[test]
fn clips_only_the_requested_overflow_axis() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let clip = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "width:20px;height:20px;overflow-x:hidden;overflow-y:visible",
        )],
    );
    element(
        &mut document,
        clip,
        "div",
        &[("style", "width:100px;height:100px;background-color:#ff0000")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 120.0);
    let list = build_display_list(&layout);
    let canvas = render_to_canvas(&list, 120, 120, Color::WHITE);
    let pixel = |x: usize, y: usize| {
        let offset = (y * canvas.width() as usize + x) * 4;
        &canvas.pixels()[offset..offset + 4]
    };

    assert_eq!(pixel(10, 10), [255, 0, 0, 255]);
    assert_eq!(pixel(25, 10), [255, 255, 255, 255]);
    assert_eq!(pixel(10, 25), [255, 0, 0, 255]);
}

#[test]
fn body_overflow_propagates_to_viewport_for_fixed_content() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(
        &mut document,
        html,
        "body",
        &[("style", "margin:0;height:12px;overflow-y:scroll")],
    );
    element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "position:fixed;top:20px;left:0;width:20px;height:20px;background-color:#ff0000",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 40.0);
    let list = build_display_list(&layout);
    let canvas = render_to_canvas(&list, 40, 40, Color::WHITE);
    let offset = (25 * canvas.width() as usize + 5) * 4;
    assert_eq!(&canvas.pixels()[offset..offset + 4], &[255, 0, 0, 255]);
}

#[test]
fn horizontal_scroll_offset_reveals_overflowing_children() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let scroller = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "width:20px;height:20px;overflow-x:auto;white-space:nowrap;color:#ff0000",
        )],
    );
    text(&mut document, scroller, "xxxxxxxxxxxxxxxxxxxxxxxxxxxx");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 100.0);
    let area = layout
        .scrollable_areas()
        .into_iter()
        .find(|area| area.node == scroller)
        .expect("scroll area");

    assert!(area.max_scroll_x > 0.0);
    let offsets = HashMap::from([(scroller, area.max_scroll_x)]);
    let list = build_display_list_with_scroll(&layout, &offsets);
    let canvas = render_to_canvas(&list, 100, 30, Color::WHITE);
    assert!(
        canvas
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| *pixel != [255, 255, 255, 255])
    );
}

#[test]
fn clips_background_to_the_viewport() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let _div = element(
        &mut document,
        body,
        "div",
        &[("style", "height:100px;background-color:#ff0000")],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 100.0);
    let list = build_display_list(&layout);
    let canvas = render_to_canvas(&list, 10, 10, Color::WHITE);

    let (chunks, _) = canvas.pixels().as_chunks::<4>();
    assert!(
        chunks
            .iter()
            .all(|[r, g, b, a]| *r == 255 && *g == 0 && *b == 0 && *a == 255),
        "the whole viewport should be clipped to the oversized background"
    );
}

#[test]
fn ppm_has_header() {
    let canvas = nav_paint::Canvas::new(2, 1, Color::rgb(10, 20, 30));
    let ppm = canvas.to_ppm();
    assert!(ppm.starts_with(b"P6\n2 1\n255\n"));
    assert_eq!(&ppm[ppm.len() - 6..], &[10, 20, 30, 10, 20, 30]);
}

#[test]
fn paints_scaled_images() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let img = element(
        &mut document,
        body,
        "img",
        &[("style", "display:block;width:4px;height:4px;margin:0")],
    );
    let pixels = vec![
        255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
    ];
    let images = HashMap::from([(
        img,
        Arc::new(ImageData {
            width: 2,
            height: 2,
            pixels: pixels.into(),
        }),
    )]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build_with_images(&document, &styles, 20.0, &images);
    let list = build_display_list(&layout);

    assert!(list.items().iter().any(|item| matches!(
        item,
        DisplayItem::Image { image, .. } if image.width == 2 && image.height == 2
    )));

    let canvas = render_to_canvas(&list, 4, 4, Color::WHITE);
    let pixel = |x: usize, y: usize| {
        let i = (y * 4 + x) * 4;
        let p = canvas.pixels();
        Color::rgb(p[i], p[i + 1], p[i + 2])
    };
    assert_eq!(pixel(0, 0), Color::RED);
    assert_eq!(pixel(3, 0), Color::rgb(0, 255, 0));
    assert_eq!(pixel(0, 3), Color::rgb(0, 0, 255));
    assert_eq!(pixel(3, 3), Color::WHITE);
}

#[test]
fn paints_object_fit_cover_and_contain() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let cover_wrap = element(&mut document, body, "div", &[]);
    let covered = element(
        &mut document,
        cover_wrap,
        "img",
        &[(
            "style",
            "display:block;width:40px;height:20px;margin:0;object-fit:cover",
        )],
    );
    let contain_wrap = element(&mut document, body, "div", &[]);
    let contained = element(
        &mut document,
        contain_wrap,
        "img",
        &[(
            "style",
            "display:block;width:40px;height:40px;margin:0;object-fit:contain",
        )],
    );
    // Sources are half red (left), half blue (right): 20x20 for cover,
    // 20x10 (wide) for contain so it letterboxes in the 40x40 box.
    let source = |width: u32, height: u32| {
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        for y in 0..height {
            for x in 0..width {
                let index = ((y * width + x) * 4) as usize;
                if x < width / 2 {
                    pixels[index] = 255;
                } else {
                    pixels[index + 2] = 255;
                }
                pixels[index + 3] = 255;
            }
        }
        Arc::new(ImageData {
            width,
            height,
            pixels: Arc::from(pixels),
        })
    };
    let images = HashMap::from([(covered, source(20, 20)), (contained, source(20, 10))]);

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build_with_images(&document, &styles, 40.0, &images);
    let list = build_display_list(&layout);

    let images: Vec<(&nav_layout::Rect, &nav_layout::Rect)> = list
        .items()
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Image { rect, src_rect, .. } => Some((rect, src_rect)),
            _ => None,
        })
        .collect();
    assert_eq!(images.len(), 2, "one item per image: {images:?}");
    // Cover: 40x40 concrete centered on the 40x20 box crops the middle
    // horizontal band of the source (y 5..15).
    assert_eq!(
        (images[0].0.width, images[0].0.height),
        (40.0, 20.0),
        "cover fills the box"
    );
    assert_eq!(
        (
            images[0].1.x,
            images[0].1.y,
            images[0].1.width,
            images[0].1.height
        ),
        (0.0, 5.0, 20.0, 10.0),
        "cover source crop"
    );
    // Contain: 40x20 image letterboxed in the 40x40 box shows everything.
    assert_eq!(
        (
            images[1].0.y - images[0].0.height,
            images[1].0.width,
            images[1].0.height
        ),
        (10.0, 40.0, 20.0),
        "contain destination is centered"
    );
    assert_eq!(
        (images[1].1.width, images[1].1.height),
        (20.0, 10.0),
        "contain source is whole"
    );

    let canvas = render_to_canvas(&list, 40, 60, Color::WHITE);
    let pixel = |x: usize, y: usize| {
        let i = (y * 40 + x) * 4;
        let p = canvas.pixels();
        Color::rgb(p[i], p[i + 1], p[i + 2])
    };
    assert_eq!(pixel(1, 10), Color::RED, "cover shows the red half");
    assert_eq!(pixel(38, 10), Color::BLUE, "cover shows the blue half");
    assert_eq!(pixel(1, 21), Color::WHITE, "letterbox band stays empty");
    assert_eq!(pixel(38, 49), Color::BLUE, "contain shows the blue half");
}

#[test]
fn paints_text_with_the_layout_engine() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let p = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;color:#000000;font-size:16px")],
    );
    text(&mut document, p, "Nav");

    let styles = StyleTree::compute(&document, &[]);
    let engine = Arc::new(TextEngine::embedded());
    let layout = LayoutTree::build_with_images_and_text(
        &document,
        &styles,
        100.0,
        &HashMap::new(),
        Arc::clone(&engine),
    );
    let list = build_display_list(&layout);
    assert!(!list.text_engine().is_bitmap());

    let canvas = render_to_canvas(&list, 60, 30, Color::WHITE);
    let (chunks, _) = canvas.pixels().as_chunks::<4>();
    let dark_pixels = chunks
        .iter()
        .filter(|[r, g, b, _a]| *r < 128 && *g < 128 && *b < 128)
        .count();
    assert!(dark_pixels > 5, "expected text pixels, got {dark_pixels}");
}

#[test]
fn paints_transformed_text_with_decorations() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let paragraph = element(
        &mut document,
        body,
        "p",
        &[(
            "style",
            "margin:0;color:#123456;text-decoration:underline;text-transform:uppercase",
        )],
    );
    text(&mut document, paragraph, "hi");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    let list = build_display_list(&layout);
    let text_item = list
        .items()
        .iter()
        .find_map(|item| match item {
            DisplayItem::Text { x, y, text, .. } if text == "HI" => Some((*x, *y)),
            _ => None,
        })
        .expect("uppercased text item");
    let underline = list.items().iter().any(|item| {
        matches!(
            item,
            DisplayItem::FillRect { rect, color, .. }
                if *color == Color::rgb(0x12, 0x34, 0x56)
                    && rect.width > 0.0
                    && rect.y >= text_item.1
        )
    });

    assert!(underline, "underline should be painted below the text");
}

#[test]
fn paints_an_outline_outside_the_border_box() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let outlined = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "width:10px;height:10px;background-color:#000000;outline:2px solid #ff0000;outline-offset:3px",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 100.0);
    let border = layout
        .boxes()
        .iter()
        .find(|layout_box| layout_box.node() == Some(outlined))
        .expect("outlined box")
        .border_box();
    let list = build_display_list(&layout);
    let outlines: Vec<_> = list
        .items()
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Outline {
                rect, width, color, ..
            } if *color == Color::rgb(255, 0, 0) => Some((*rect, *width)),
            _ => None,
        })
        .collect();

    assert_eq!(outlines.len(), 1);
    let (rect, width) = outlines[0];
    assert_eq!(width, 2.0);
    // The outline's inner edge is `outline-offset` outside the border box and
    // its stroke grows outwards from there.
    assert_eq!(rect.x, border.x - 5.0);
    assert_eq!(rect.y, border.y - 5.0);
    assert_eq!(rect.width, border.width + 10.0);
    assert_eq!(rect.height, border.height + 10.0);
}

#[test]
fn paints_rounded_outlines_without_square_corners() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "width:40px;height:40px;margin:20px;background-color:#000000;border-radius:16px;outline:2px solid #ff0000;outline-offset:2px",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 100.0);
    let list = build_display_list(&layout);
    let canvas = render_to_canvas(&list, 100, 100, Color::WHITE);
    let pixel = |x: usize, y: usize| {
        let i = (y * 100 + x) * 4;
        let p = canvas.pixels();
        Color::rgb(p[i], p[i + 1], p[i + 2])
    };

    assert_eq!(pixel(19, 19), Color::WHITE, "corner stays rounded");
    assert_eq!(
        pixel(40, 17),
        Color::rgb(255, 0, 0),
        "outline is painted outside the box"
    );
    assert_eq!(pixel(40, 19), Color::WHITE, "outline-offset leaves a gap");
    assert_eq!(pixel(40, 40), Color::BLACK, "the border box stays intact");
}

#[test]
fn text_items_carry_the_requested_face() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let paragraph = element(
        &mut document,
        body,
        "p",
        &[("style", "margin:0;font-weight:bold;font-style:italic")],
    );
    text(&mut document, paragraph, "face");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 200.0);
    let list = build_display_list(&layout);
    let face = list
        .items()
        .iter()
        .find_map(|item| match item {
            DisplayItem::Text { face, .. } => Some(*face),
            _ => None,
        })
        .expect("text item");

    assert_eq!(face, nav_text::FontFace::BoldItalic);
}

#[test]
fn scrollbar_thumb_scales_with_the_scrolled_range() {
    assert_eq!(nav_paint::scrollbar_thumb(100.0, 100.0, 0.0), None);
    let top = nav_paint::scrollbar_thumb(100.0, 400.0, 0.0).expect("thumb");
    assert_eq!(top.offset, 0.0);
    assert_eq!(top.length, 25.0);
    let bottom = nav_paint::scrollbar_thumb(100.0, 400.0, 300.0).expect("thumb");
    assert_eq!(bottom.offset, 75.0);
    assert_eq!(bottom.length, 25.0);
    // Long content keeps a minimum grab size and cannot overshoot the track.
    let long = nav_paint::scrollbar_thumb(100.0, 100_000.0, 0.0).expect("thumb");
    assert_eq!(long.length, 24.0);
}

#[test]
fn paints_vertical_and_horizontal_scrollbars() {
    let mut canvas = nav_paint::Canvas::new(50, 50, Color::WHITE);
    nav_paint::paint_vertical_scrollbar(&mut canvas, 50.0, 150.0, 0.0);
    // The vertical thumb sits on the right edge and covers a third of the
    // track.
    assert_ne!(
        canvas.pixels()[(5 * 50 + 45) * 4..(5 * 50 + 45) * 4 + 3],
        [255, 255, 255]
    );
    assert_eq!(
        canvas.pixels()[(40 * 50 + 45) * 4..(40 * 50 + 45) * 4 + 3],
        [255, 255, 255],
        "the thumb stops after a third of the viewport"
    );

    let rect = nav_layout::Rect {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 40.0,
    };
    let mut canvas = nav_paint::Canvas::new(100, 40, Color::WHITE);
    nav_paint::paint_horizontal_scrollbar(&mut canvas, rect, 100.0, 100.0);
    assert_eq!(
        canvas.pixels()[(30 * 100 + 5) * 4..(30 * 100 + 5) * 4 + 3],
        [255, 255, 255],
        "the thumb is pushed to the right when fully scrolled"
    );
    assert_ne!(
        canvas.pixels()[(30 * 100 + 80) * 4..(30 * 100 + 80) * 4 + 3],
        [255, 255, 255]
    );
}

#[test]
fn downscaled_images_are_box_filtered() {
    let image = nav_layout::ImageData {
        width: 2,
        height: 1,
        pixels: vec![255, 0, 0, 255, 0, 0, 255, 255].into(),
    };
    let mut canvas = nav_paint::Canvas::new(1, 1, Color::WHITE);
    canvas.draw_image(
        nav_layout::Rect {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        },
        &image,
        nav_css::BorderRadius::default(),
        None,
    );
    assert_eq!(
        canvas.pixels(),
        [128, 0, 128, 255],
        "reducing two source pixels to one averages them instead of picking a neighbour"
    );
}

#[test]
fn enlarged_images_are_interpolated() {
    let image = nav_layout::ImageData {
        width: 2,
        height: 1,
        pixels: vec![255, 0, 0, 255, 0, 0, 255, 255].into(),
    };
    let mut canvas = nav_paint::Canvas::new(4, 1, Color::WHITE);
    canvas.draw_image(
        nav_layout::Rect {
            x: 0.0,
            y: 0.0,
            width: 4.0,
            height: 1.0,
        },
        &image,
        nav_css::BorderRadius::default(),
        None,
    );
    let middle = &canvas.pixels()[4..8];
    assert!(
        middle[0] > 0 && middle[0] < 255 && middle[2] > 0 && middle[2] < 255,
        "the pixel between the two sources blends them: {middle:?}"
    );
}

#[test]
fn paints_per_side_borders_with_their_own_color() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let _div = element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "width:10px;height:10px;border-top:2px solid #ff0000;\
             border-left:1px solid #00ff00",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 50.0);
    let list = build_display_list(&layout);
    let canvas = render_to_canvas(&list, 30, 30, Color::WHITE);

    let pixel = |x: usize, y: usize| {
        let offset = (y * canvas.width() as usize + x) * 4;
        &canvas.pixels()[offset..offset + 4]
    };

    assert_eq!(pixel(0, 0), [255, 0, 0, 255], "top border is red");
    assert_eq!(pixel(10, 0), [255, 0, 0, 255]);
    assert_eq!(pixel(0, 5), [0, 255, 0, 255], "left border is green");
    assert_eq!(pixel(1, 5), [255, 255, 255, 255]);
    assert_eq!(pixel(5, 11), [255, 255, 255, 255], "no bottom border");
    assert_eq!(pixel(10, 5), [255, 255, 255, 255], "no right border");
}

#[test]
fn in_flow_block_border_paints_before_float_background() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "float:left;width:100px;height:100px;background-color:rgb(255,0,0)",
        )],
    );
    element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "height:50px;border-top:10px solid rgb(0,0,255);background-color:rgb(0,255,0)",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let list = build_display_list(&layout);
    let items = list.items();

    let float_bg = fill_index(items, Color::rgb(255, 0, 0));
    let block_bg = fill_index(items, Color::rgb(0, 255, 0));
    let block_border = fill_index(items, Color::rgb(0, 0, 255));
    assert_before(items, block_bg, float_bg, "block background before float");
    assert_before(items, block_border, float_bg, "block border before float");
}

#[test]
fn float_paints_before_inline_text_in_following_block() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0;font-size:16px")]);
    element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "float:left;width:100px;height:100px;background-color:rgb(255,0,0)",
        )],
    );
    let block = element(&mut document, body, "div", &[("style", "height:50px")]);
    text(&mut document, block, "Hello");

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let list = build_display_list(&layout);
    let items = list.items();

    assert_before(
        items,
        fill_index(items, Color::rgb(255, 0, 0)),
        text_index(items),
        "float before inline text in following in-flow block",
    );
}

#[test]
fn float_inside_nested_container_paints_over_sibling_block_border() {
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let outer = element(&mut document, body, "div", &[("style", "margin:0")]);
    let inner = element(&mut document, outer, "div", &[("style", "margin:0")]);
    element(
        &mut document,
        inner,
        "div",
        &[(
            "style",
            "float:left;width:100px;height:100px;background-color:rgb(255,0,0)",
        )],
    );
    element(
        &mut document,
        inner,
        "div",
        &[(
            "style",
            "height:50px;border-top:10px solid rgb(0,0,255);background-color:rgb(0,255,0)",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 800.0);
    let list = build_display_list(&layout);
    let items = list.items();

    assert_before(
        items,
        fill_index(items, Color::rgb(0, 0, 255)),
        fill_index(items, Color::rgb(255, 0, 0)),
        "nested block border before float",
    );
}

#[test]
fn in_flow_block_border_paints_behind_float() {
    // Non-BFC block (overflow:visible) has a full-width border box that extends
    // under a float. Its border must paint before the float so the float covers it.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "float:right;width:100px;height:100px;background-color:#ff0000",
        )],
    );
    element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "margin:0;height:20px;border-bottom:10px solid #0000ff;overflow:visible",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);
    let list = build_display_list(&layout);

    let border = fill_index(list.items(), Color::rgb(0, 0, 255));
    let float_bg = fill_index(list.items(), Color::rgb(255, 0, 0));
    assert_before(list.items(), border, float_bg, "block border should paint before float");
}

#[test]
fn nested_in_flow_block_border_paints_behind_float() {
    // Like Wikipedia: float is sibling of a section, heading border is inside section.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    element(
        &mut document,
        body,
        "div",
        &[(
            "style",
            "float:right;width:100px;height:100px;background-color:#ff0000",
        )],
    );
    let section = element(&mut document, body, "section", &[("style", "margin:0")]);
    element(
        &mut document,
        section,
        "div",
        &[(
            "style",
            "margin:0;height:20px;border-bottom:10px solid #0000ff;overflow:visible",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);
    let list = build_display_list(&layout);

    let border = fill_index(list.items(), Color::rgb(0, 0, 255));
    let float_bg = fill_index(list.items(), Color::rgb(255, 0, 0));
    assert_before(list.items(), border, float_bg, "nested block border should paint before float");
}

#[test]
fn border_paints_behind_float_nested_in_sibling_block() {
    // Wikipedia real structure: float is inside an earlier sibling section,
    // heading border is inside a later sibling section.
    let mut document = Document::new();
    let root = document.root();
    let html = element(&mut document, root, "html", &[("style", "margin:0")]);
    let body = element(&mut document, html, "body", &[("style", "margin:0")]);
    let section_a = element(&mut document, body, "section", &[("style", "margin:0")]);
    element(
        &mut document,
        section_a,
        "div",
        &[(
            "style",
            "float:right;width:100px;height:100px;background-color:#ff0000",
        )],
    );
    let section_b = element(&mut document, body, "section", &[("style", "margin:0")]);
    element(
        &mut document,
        section_b,
        "div",
        &[(
            "style",
            "margin:0;height:20px;border-bottom:10px solid #0000ff;overflow:visible",
        )],
    );

    let styles = StyleTree::compute(&document, &[]);
    let layout = LayoutTree::build(&document, &styles, 400.0);
    let list = build_display_list(&layout);

    let border = fill_index(list.items(), Color::rgb(0, 0, 255));
    let float_bg = fill_index(list.items(), Color::rgb(255, 0, 0));
    assert_before(list.items(), border, float_bg, "border should paint before float nested in sibling");
}
