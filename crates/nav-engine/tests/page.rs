// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use nav_engine::{Color, Display, Document, NodeData, NodeId, Page, QuirksMode, SourceError};

fn test_dir(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::create_dir_all(&path).expect("create test directory");
    path
}

fn find_element(document: &Document, parent: NodeId, name: &str) -> Option<NodeId> {
    for child in document.children(parent) {
        if let Some(NodeData::Element(element)) = document.node(child).map(|node| node.data())
            && element.name() == name
        {
            return Some(child);
        }
        if let Some(found) = find_element(document, child, name) {
            return Some(found);
        }
    }
    None
}

fn text_content(document: &Document, node: NodeId) -> String {
    let mut text = String::new();
    collect_text(document, node, &mut text);
    text
}

fn collect_text(document: &Document, node: NodeId, text: &mut String) {
    match document.node(node).expect("node").data() {
        NodeData::Text(value) => text.push_str(value),
        _ => {
            for child in document.children(node) {
                collect_text(document, child, text);
            }
        }
    }
}

#[test]
fn loads_and_parses_a_page() {
    let directory = test_dir("page-loads");
    let path = directory.join("page.html");
    let contents = "<!doctype html><html><head><title>Nav</title></head>\
                    <body><p>Hello</p></body></html>";
    fs::write(&path, contents).expect("write fixture");

    let page = Page::load(&path).expect("load page");

    assert_eq!(page.source().path(), Some(path.as_path()));
    assert_eq!(page.quirks_mode(), QuirksMode::NoQuirks);
    assert!(page.parse_errors().is_empty());

    let document = page.document();
    let html = find_element(document, document.root(), "html").expect("html");
    let paragraph = find_element(document, html, "p").expect("p");
    assert_eq!(text_content(document, paragraph), "Hello");
}

#[test]
fn keeps_recoverable_parse_errors() {
    let directory = test_dir("page-parse-errors");
    let path = directory.join("broken.html");
    fs::write(&path, "<div><span></div>").expect("write fixture");

    let page = Page::load(&path).expect("load page");

    assert!(!page.parse_errors().is_empty());
    assert!(find_element(page.document(), page.document().root(), "div").is_some());
}

#[test]
fn reports_a_missing_file() {
    let directory = test_dir("page-missing-file");
    let path = directory.join("missing.html");

    let error = Page::load(&path).expect_err("loading a missing file must fail");

    assert!(matches!(error, SourceError::Read { .. }));
}

#[test]
fn computes_styles_from_the_document() {
    let directory = test_dir("page-styles");
    let path = directory.join("styled.html");
    let contents = "<!doctype html><html><head><style>p { color: red; }</style></head>\
                    <body><p>Hello</p></body></html>";
    fs::write(&path, contents).expect("write fixture");

    let page = Page::load(&path).expect("load page");
    let document = page.document();
    let html = find_element(document, document.root(), "html").expect("html");
    let paragraph = find_element(document, html, "p").expect("p");

    assert_eq!(page.stylesheet_count(), 1);
    assert_eq!(page.style(paragraph).expect("style").color, Color::RED);
    assert_eq!(
        page.style(paragraph).expect("style").display,
        Display::Block
    );
}

#[test]
fn propagates_body_background_to_canvas() {
    let directory = test_dir("page-body-canvas-background");
    let path = directory.join("dark.html");
    fs::write(
        &path,
        "<!doctype html><html><body style=\"margin:0;background:#0f0f0f\"></body></html>",
    )
    .expect("write fixture");

    let page = Page::load(&path).expect("load page");
    let canvas = page.render(2, 2);

    assert_eq!(&canvas.pixels()[..4], &[15, 15, 15, 255]);
}

#[test]
fn applies_user_agent_defaults_without_author_css() {
    let directory = test_dir("page-default-styles");
    let path = directory.join("plain.html");
    fs::write(&path, "<!doctype html><div><span>text</span></div>").expect("write fixture");

    let page = Page::load(&path).expect("load page");
    let document = page.document();
    let div = find_element(document, document.root(), "div").expect("div");
    let span = find_element(document, div, "span").expect("span");

    assert_eq!(page.stylesheet_count(), 0);
    assert_eq!(page.style(div).expect("style").display, Display::Block);
    assert_eq!(page.style(span).expect("style").display, Display::Inline);
}

#[test]
fn builds_a_layout_tree() {
    let directory = test_dir("page-layout");
    let path = directory.join("layout.html");
    fs::write(
        &path,
        "<!doctype html><body style=\"margin:0\"><div>Hello</div></body>",
    )
    .expect("write fixture");

    let page = Page::load(&path).expect("load page");
    let layout = page.layout(300.0);
    let document = page.document();
    let div = find_element(document, document.root(), "div").expect("div");
    let div_box = layout
        .boxes()
        .iter()
        .find(|b| b.node() == Some(div))
        .expect("div box");

    assert_eq!(div_box.content().width, 300.0);
    assert!(div_box.content().height > 0.0);
}

#[test]
fn loads_linked_stylesheets_relative_to_the_page() {
    let directory = test_dir("page-external-styles");
    let styles = directory.join("styles");
    fs::create_dir_all(&styles).expect("create styles directory");
    fs::write(styles.join("theme.css"), "p { color: rgb(1, 2, 3); }").expect("write stylesheet");

    let path = directory.join("linked.html");
    fs::write(
        &path,
        "<!doctype html><html><head>\
         <link rel=\"stylesheet\" href=\"styles/theme.css\"></head>\
         <body><p>Hello</p></body></html>",
    )
    .expect("write fixture");

    let page = Page::load(&path).expect("load page");
    let document = page.document();
    let html = find_element(document, document.root(), "html").expect("html");
    let paragraph = find_element(document, html, "p").expect("p");

    assert_eq!(page.stylesheet_count(), 1);
    assert_eq!(
        page.style(paragraph).expect("style").color,
        Color::rgb(1, 2, 3)
    );
}

#[test]
fn keeps_author_stylesheet_order_between_style_and_link() {
    let directory = test_dir("page-external-style-order");
    fs::write(directory.join("theme.css"), "p { color: green; }").expect("write stylesheet");

    let path = directory.join("ordered.html");
    fs::write(
        &path,
        "<!doctype html><html><head>\
         <style>p { color: red; }</style>\
         <link rel=\"stylesheet\" href=\"theme.css\">\
         <style>p { color: blue; }</style>\
         </head><body><p>Hello</p></body></html>",
    )
    .expect("write fixture");

    let page = Page::load(&path).expect("load page");
    let document = page.document();
    let html = find_element(document, document.root(), "html").expect("html");
    let paragraph = find_element(document, html, "p").expect("p");

    assert_eq!(page.stylesheet_count(), 3);
    assert_eq!(page.style(paragraph).expect("style").color, Color::BLUE);
}

#[test]
fn restyles_for_another_viewport() {
    let directory = test_dir("page-restyle-viewport");
    let path = directory.join("media.html");
    fs::write(
        &path,
        "<!doctype html><html><head>\
         <style>@media (min-width: 600px) { p { color: rgb(1, 2, 3); } }</style>\
         </head><body><p>Hello</p></body></html>",
    )
    .expect("write fixture");

    let page = Page::load(&path).expect("load page");
    let document = page.document();
    let html = find_element(document, document.root(), "html").expect("html");
    let paragraph = find_element(document, html, "p").expect("p");

    // `Page::load` computes the default viewport, where the media query matches.
    assert_eq!(
        page.style(paragraph).expect("default style").color,
        Color::rgb(1, 2, 3)
    );

    // The page keeps the compiled program, not the parser AST, so the restyle
    // re-evaluates the media conditions instead of reparsing the CSS.
    let narrow = page.styles_for_viewport(400.0);
    assert_eq!(
        narrow.get(paragraph).expect("narrow style").color,
        Color::BLACK
    );
}

#[test]
fn skips_missing_and_remote_stylesheets() {
    let directory = test_dir("page-external-styles-skipped");
    let path = directory.join("skipped.html");
    fs::write(
        &path,
        "<!doctype html><html><head>\
         <link rel=\"stylesheet\" href=\"missing.css\">\
         <link rel=\"stylesheet\" href=\"https://example.com/remote.css\">\
         <style>p { color: red; }</style>\
         </head><body><p>Hello</p></body></html>",
    )
    .expect("write fixture");

    let page = Page::load(&path).expect("load page");
    let document = page.document();
    let html = find_element(document, document.root(), "html").expect("html");
    let paragraph = find_element(document, html, "p").expect("p");

    assert_eq!(page.stylesheet_count(), 1);
    assert_eq!(page.style(paragraph).expect("style").color, Color::RED);
}

#[test]
fn decodes_local_images_for_layout() {
    let directory = test_dir("page-images");
    let image_path = directory.join("pixel.png");
    let image =
        image::RgbaImage::from_raw(3, 2, [255u8, 0, 0, 255].repeat(6)).expect("build image");
    image.save(&image_path).expect("write image");
    let page_path = directory.join("image.html");
    fs::write(
        &page_path,
        "<!doctype html><html><body><img src=\"pixel.png\" \
         style=\"display:block;margin:0\"></body></html>",
    )
    .expect("write page");

    let page = Page::load(&page_path).expect("load page");
    assert_eq!(page.images().len(), 1);

    let layout = page.layout(100.0);
    let image_box = layout
        .boxes()
        .iter()
        .find(|layout_box| layout_box.image().is_some())
        .expect("image box");
    assert_eq!(image_box.content().width, 3.0);
    assert_eq!(image_box.content().height, 2.0);
}

#[test]
fn renders_a_cached_layout_with_scroll_offsets() {
    let directory = test_dir("page-cached-layout");
    let path = directory.join("cached.html");
    fs::write(
        &path,
        "<!doctype html><body style=\"margin:0;background:#123456\"><div style=\"height:20px\"></div></body>",
    )
    .expect("write fixture");

    let page = Page::load(&path).expect("load page");
    let layout = page.layout_with_viewport(4.0, 4.0);
    let cached = page.render_layout_with_scroll_offsets(&layout, 4, 4, 0.0, &HashMap::new());
    let expected = page.render(4, 4);

    assert_eq!(cached.pixels(), expected.pixels());
}

#[test]
fn loads_and_restyles_at_the_actual_viewport_width() {
    let directory = test_dir("page-real-viewport");
    let path = directory.join("media.html");
    fs::write(
        &path,
        "<!doctype html><html><head>\
         <style>@media (min-width: 600px) { p { color: rgb(1, 2, 3); } }</style>\
         </head><body><p>Hello</p></body></html>",
    )
    .expect("write fixture");

    let narrow = Page::load_with_viewport(&path, 400.0).expect("load narrow page");
    let document = narrow.document();
    let html = find_element(document, document.root(), "html").expect("html");
    let paragraph = find_element(document, html, "p").expect("p");
    assert_eq!(narrow.viewport_width(), 400.0);
    assert_eq!(
        narrow.style(paragraph).expect("narrow style").color,
        Color::BLACK
    );

    let wide = Page::load_with_viewport(&path, 900.0).expect("load wide page");
    let document = wide.document();
    let html = find_element(document, document.root(), "html").expect("html");
    let paragraph = find_element(document, html, "p").expect("p");
    assert_eq!(
        wide.style(paragraph).expect("wide style").color,
        Color::rgb(1, 2, 3)
    );

    let mut page = Page::load(&path).expect("load default page");
    let document = page.document();
    let html = find_element(document, document.root(), "html").expect("html");
    let paragraph = find_element(document, html, "p").expect("p");
    assert!(page.set_viewport_width(400.0));
    assert_eq!(page.style(paragraph).expect("restyled").color, Color::BLACK);
    assert!(!page.set_viewport_width(400.0));
}

#[test]
fn layout_reevaluates_media_queries_for_its_viewport() {
    let directory = test_dir("page-layout-real-viewport");
    let path = directory.join("media-width.html");
    fs::write(
        &path,
        "<!doctype html><html><head>\
         <style>@media (min-width: 600px) { p { width: 120px; } }</style>\
         </head><body><p>Hello</p></body></html>",
    )
    .expect("write fixture");

    let page = Page::load(&path).expect("load page");
    let document = page.document();
    let html = find_element(document, document.root(), "html").expect("html");
    let paragraph = find_element(document, html, "p").expect("p");

    let narrow = page.layout(400.0);
    let narrow_box = narrow
        .boxes()
        .iter()
        .find(|candidate| candidate.node() == Some(paragraph) && !candidate.children().is_empty())
        .expect("narrow paragraph box");
    assert!(narrow_box.content().width > 300.0);

    let wide = page.layout(900.0);
    let wide_box = wide
        .boxes()
        .iter()
        .find(|candidate| candidate.node() == Some(paragraph) && !candidate.children().is_empty())
        .expect("wide paragraph box");
    assert_eq!(wide_box.content().width, 120.0);
}

#[test]
fn loads_images_generated_by_pseudo_element_content() {
    let directory = test_dir("page-generated-images");
    let image_path = directory.join("badge.png");
    let image =
        image::RgbaImage::from_raw(7, 5, [0u8, 128, 255, 255].repeat(35)).expect("build image");
    image.save(&image_path).expect("write image");
    let page_path = directory.join("generated.html");
    fs::write(
        &page_path,
        "<!doctype html><html><head><style>\
         p::before { content: url(badge.png); }\
         </style></head><body><p>Hello</p></body></html>",
    )
    .expect("write page");

    let page = Page::load(&page_path).expect("load page");
    assert_eq!(page.generated_images().len(), 1);
    assert!(page.generated_images().contains_key("badge.png"));

    let layout = page.layout(200.0);
    let image_box = layout
        .boxes()
        .iter()
        .find(|layout_box| layout_box.image().is_some())
        .expect("generated image box");
    assert_eq!(image_box.content().width, 7.0);
    assert_eq!(image_box.content().height, 5.0);
}
