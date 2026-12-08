// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Benchmarks for the headless pipeline.
//!
//! Run them with `cargo bench -p nav-engine`. The fixture is the bundled demo
//! page, so the numbers track the same content as the manual smoke test.

use std::collections::HashMap;
use std::hint::black_box;
use std::path::Path;
use std::sync::Arc;

use divan::Bencher;
use nav_css::{StyleTree, stylesheets_from_document};
use nav_engine::{
    Color, LayoutTree, Page, TextEngine, TextStyle, build_display_list, render_to_canvas,
};
use nav_html::parse;

const DEMO_HTML: &str = include_str!("../../../examples/demo.html");
const PARAGRAPH: &str =
    "Block layout, margins, padding, borders, colors, width, and simple inline text.";

fn main() {
    divan::main();
}

fn demo() -> (nav_dom::Document, StyleTree) {
    let document = parse(DEMO_HTML).into_document();
    let styles = StyleTree::compute(&document, &stylesheets_from_document(&document));
    (document, styles)
}

fn demo_layout() -> LayoutTree {
    let (document, styles) = demo();
    LayoutTree::build_with_images_and_text(
        &document,
        &styles,
        800.0,
        &HashMap::new(),
        Arc::new(TextEngine::embedded()),
    )
}

#[divan::bench]
fn parse_html(bencher: Bencher) {
    bencher.bench(|| parse(black_box(DEMO_HTML)));
}

#[divan::bench]
fn style_compute(bencher: Bencher) {
    let document = parse(DEMO_HTML).into_document();
    let stylesheets = stylesheets_from_document(&document);
    bencher.bench(|| StyleTree::compute(black_box(&document), &stylesheets));
}

#[divan::bench]
fn page_load(bencher: Bencher) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/demo.html");
    bencher.bench(|| Page::load(black_box(&path)).expect("load demo page"));
}

#[divan::bench]
fn text_width(bencher: Bencher) {
    let engine = TextEngine::embedded();
    let style = TextStyle::new(16.0);
    bencher.bench(|| engine.text_width(black_box(PARAGRAPH), style));
}

#[divan::bench]
fn rasterize_word(bencher: Bencher) {
    let engine = TextEngine::embedded();
    let style = TextStyle::new(16.0);
    bencher.bench(|| {
        let mut bytes = 0;
        for ch in black_box("Hello, Nav!").chars() {
            if let Some(glyph) = engine.rasterize(ch, style) {
                bytes += glyph.coverage.len();
            }
        }
        bytes
    });
}

#[divan::bench]
fn layout_bitmap(bencher: Bencher) {
    let (document, styles) = demo();
    let images = HashMap::new();
    bencher.bench(|| LayoutTree::build_with_images(black_box(&document), &styles, 800.0, &images));
}

#[divan::bench]
fn layout_embedded(bencher: Bencher) {
    let (document, styles) = demo();
    let images = HashMap::new();
    let text = Arc::new(TextEngine::embedded());
    bencher.bench(|| {
        LayoutTree::build_with_images_and_text(
            black_box(&document),
            &styles,
            800.0,
            &images,
            Arc::clone(&text),
        )
    });
}

#[divan::bench]
fn display_list(bencher: Bencher) {
    let layout = demo_layout();
    bencher.bench(|| build_display_list(black_box(&layout)));
}

#[divan::bench]
fn render_800x600(bencher: Bencher) {
    let layout = demo_layout();
    let list = build_display_list(&layout);
    bencher.bench(|| render_to_canvas(black_box(&list), 800, 600, Color::WHITE));
}

#[divan::bench]
fn page_render_800x600(bencher: Bencher) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/demo.html");
    let page = Page::load(&path).expect("load demo page");
    bencher.bench(|| page.render(800, 600));
}
