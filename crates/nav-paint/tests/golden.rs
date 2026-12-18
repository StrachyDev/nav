// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Golden snapshots of the display list.
//!
//! The fixture is laid out with the deterministic bitmap text backend, so the
//! snapshots only change when layout or display-list logic changes. Regenerate
//! them with `UPDATE_GOLDEN=1 cargo test -p nav-paint --test golden` and review
//! the diff before committing.

use std::fs;
use std::path::Path;

use nav_css::{Color, StyleTree, stylesheets_from_document};
use nav_html::parse;
use nav_layout::LayoutTree;
use nav_paint::{DisplayItem, DisplayList, build_display_list};

const FIXTURE: &str = include_str!("fixtures/display-list.html");

#[test]
fn display_list_matches_golden_snapshot() {
    let document = parse(FIXTURE).into_document();
    let styles = StyleTree::compute(&document, &stylesheets_from_document(&document));
    let layout = LayoutTree::build(&document, &styles, 320.0);
    let list = build_display_list(&layout);

    assert_golden("display-list.paint.txt", &dump(&list));
}

fn dump(list: &DisplayList) -> String {
    let mut output = String::new();
    for item in list.items() {
        match item {
            DisplayItem::FillRect {
                rect, color, clip, ..
            } => {
                output.push_str(&format!(
                    "fill rect={} color={} clip={}\n",
                    format_rect(*rect),
                    format_color(*color),
                    format_clip(*clip)
                ));
            }
            DisplayItem::LinearGradient { rect, .. } => {
                output.push_str(&format!("linear-gradient rect={}\n", format_rect(*rect)));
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
                family: _,
                family_names: _,
                clip,
            } => {
                output.push_str(&format!(
                    "text at=({}, {}) text={text:?} color={} font-size={} line-height={} letter-spacing={} face={} clip={}\n",
                    number(*x),
                    number(*y),
                    format_color(*color),
                    number(*font_size),
                    number(*line_height),
                    number(*letter_spacing),
                    format_face(*face),
                    format_clip(*clip)
                ));
            }
            DisplayItem::Image {
                rect, image, clip, ..
            } => {
                output.push_str(&format!(
                    "image rect={} intrinsic={}x{} clip={}\n",
                    format_rect(*rect),
                    image.width,
                    image.height,
                    format_clip(*clip)
                ));
            }
            DisplayItem::BoxShadow {
                rect,
                offset_x,
                offset_y,
                blur,
                spread,
                color,
                inset,
                clip,
                ..
            } => {
                output.push_str(&format!(
                    "box-shadow rect={} offset=({}, {}) blur={} spread={} color={} inset={} clip={}\n",
                    format_rect(*rect),
                    number(*offset_x),
                    number(*offset_y),
                    number(*blur),
                    number(*spread),
                    format_color(*color),
                    inset,
                    format_clip(*clip)
                ));
            }
            DisplayItem::Outline {
                rect,
                width,
                color,
                clip,
                ..
            } => {
                output.push_str(&format!(
                    "outline rect={} width={} color={} clip={}\n",
                    format_rect(*rect),
                    number(*width),
                    format_color(*color),
                    format_clip(*clip)
                ));
            }
        }
    }
    output
}

fn format_rect(rect: nav_layout::Rect) -> String {
    format!(
        "({}, {}, {}, {})",
        number(rect.x),
        number(rect.y),
        number(rect.width),
        number(rect.height)
    )
}

fn format_face(face: nav_text::FontFace) -> &'static str {
    match face {
        nav_text::FontFace::Regular => "regular",
        nav_text::FontFace::Bold => "bold",
        nav_text::FontFace::Italic => "italic",
        nav_text::FontFace::BoldItalic => "bold-italic",
    }
}

fn format_clip(clip: Option<nav_layout::Rect>) -> String {
    match clip {
        Some(rect) => format_rect(rect),
        None => "none".to_owned(),
    }
}

fn format_color(color: Color) -> String {
    if color.alpha == 255 {
        format!("#{:02x}{:02x}{:02x}", color.red, color.green, color.blue)
    } else {
        format!(
            "#{:02x}{:02x}{:02x}{:02x}",
            color.red, color.green, color.blue, color.alpha
        )
    }
}

fn number(value: f32) -> String {
    let value = if value.abs() < 0.005 { 0.0 } else { value };
    format!("{value:.2}")
}

fn assert_golden(name: &str, actual: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name);

    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create golden directory");
        }
        fs::write(&path, actual).expect("write golden file");
        return;
    }

    let expected = fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!(
            "missing golden file {} ({error}); run with UPDATE_GOLDEN=1",
            path.display()
        )
    });
    assert_eq!(
        actual,
        expected,
        "display-list golden mismatch for {}",
        path.display()
    );
}
