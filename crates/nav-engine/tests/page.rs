// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use nav_engine::{
    Color, Display, Document, Method, NodeData, NodeId, Page, QuirksMode, SourceError,
};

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

#[test]
fn loads_background_images_from_stylesheets() {
    let directory = test_dir("page-background-images");
    let image_path = directory.join("bg.png");
    let image =
        image::RgbaImage::from_raw(7, 5, [0u8, 128, 255, 255].repeat(35)).expect("build image");
    image.save(&image_path).expect("write image");
    let page_path = directory.join("with-background.html");
    fs::write(
        &page_path,
        "<!doctype html><html><head><style>\
         div { width: 70px; height: 50px; background: url(bg.png) center/cover no-repeat; }\
         </style></head><body><div></div></body></html>",
    )
    .expect("write page");

    let page = Page::load(&page_path).expect("load page");
    assert_eq!(page.generated_images().len(), 1);
    assert!(page.generated_images().contains_key("bg.png"));

    let layout = page.layout(200.0);
    let background_box = layout
        .boxes()
        .iter()
        .find(|layout_box| layout_box.background_image_data().is_some())
        .expect("background image box");
    let data = background_box
        .background_image_data()
        .expect("decoded image");
    assert_eq!((data.width, data.height), (7, 5));
}

fn find_control(document: &Document, name: &str) -> Option<NodeId> {
    let root = document.root();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if let Some(NodeData::Element(element)) = document.node(node).map(|node| node.data())
            && element.attribute("name") == Some(name)
        {
            return Some(node);
        }
        stack.extend(document.children(node));
    }
    None
}

#[test]
fn serializes_get_form_controls_in_tree_order() {
    let directory = test_dir("page-get-form");
    let path = directory.join("form.html");
    fs::write(
        &path,
        "<!doctype html><html><body>\
         <form action=\"results.html\" method=\"GET\">\
         <input name=\"q\" value=\"rust &amp; web\">\
         <input type=\"hidden\" name=\"page\" value=\"1\">\
         <input type=\"checkbox\" name=\"safe\" checked>\
         <input type=\"checkbox\" name=\"off\">\
         <select name=\"lang\"><option value=\"en\">English</option>\
         <option value=\"fr\" selected>Français</option></select>\
         <textarea name=\"note\">hello world</textarea>\
         <button type=\"submit\" name=\"go\" value=\"yes\">Go</button>\
         <button type=\"button\" name=\"ignored\" value=\"no\">No</button>\
         </form></body></html>",
    )
    .expect("write fixture");

    let page = Page::load(&path).expect("load page");
    let submit = find_control(page.document(), "go").expect("submit button");
    let url = page.form_for_control(submit).expect("submission URL");

    let pairs: Vec<_> = url.query_pairs().into_owned().collect();
    assert_eq!(
        pairs,
        [
            ("q".to_owned(), "rust & web".to_owned()),
            ("page".to_owned(), "1".to_owned()),
            ("safe".to_owned(), "on".to_owned()),
            ("lang".to_owned(), "fr".to_owned()),
            ("note".to_owned(), "hello world".to_owned()),
            ("go".to_owned(), "yes".to_owned()),
        ]
    );
    assert!(url.as_str().contains("q=rust+%26+web"));
    assert!(url.as_str().contains("note=hello+world"));
    assert_eq!(
        url.path(),
        path.with_file_name("results.html").to_str().expect("path")
    );
}

#[test]
fn typed_field_value_is_used_by_form_submission() {
    let directory = test_dir("page-get-form-typing");
    let path = directory.join("search.html");
    fs::write(
        &path,
        "<!doctype html><html><body>\
         <form action=\"go.html\"><input name=\"q\"><input type=\"submit\" value=\"Go\"></form>\
         </body></html>",
    )
    .expect("write fixture");

    let mut page = Page::load(&path).expect("load page");
    let field = find_control(page.document(), "q").expect("query field");
    assert!(page.is_text_control(field));
    assert_eq!(page.control_value(field), "");
    assert!(page.set_control_value(field, "nav & rust"));
    assert_eq!(page.control_value(field), "nav & rust");
    assert!(!page.set_control_value(page.document().root(), "ignored"));

    // Pressing Enter in the field submits without a submit button's pair.
    let url = page.form_for_control(field).expect("submission URL");
    assert_eq!(url.query(), Some("q=nav+%26+rust"));
}

#[test]
fn serializes_post_forms_into_a_body() {
    let directory = test_dir("page-post-form");
    let path = directory.join("form.html");
    fs::write(
        &path,
        "<!doctype html><html><body>\
         <form action=\"submit.html?fixed=1\" method=\"POST\">\
         <input name=\"q\" value=\"rust &amp; web\">\
         <input type=\"hidden\" name=\"page\" value=\"1\">\
         <input type=\"checkbox\" name=\"safe\" checked>\
         <input type=\"checkbox\" name=\"off\">\
         <input name=\"disabled\" value=\"no\" disabled>\
         <textarea name=\"note\">hello world</textarea>\
         <button type=\"submit\" name=\"go\" value=\"yes\">Go</button>\
         </form></body></html>",
    )
    .expect("write fixture");

    let page = Page::load(&path).expect("load page");
    let submit = find_control(page.document(), "go").expect("submit button");
    let submission = page
        .form_submission_for_control(submit)
        .expect("POST submission");
    assert_eq!(submission.method, Method::Post);
    assert_eq!(
        submission.url.path(),
        path.with_file_name("submit.html").to_str().expect("path")
    );
    assert_eq!(submission.url.query(), Some("fixed=1"));
    assert_eq!(
        submission.content_type.as_deref(),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(
        String::from_utf8(submission.body).expect("utf-8 body"),
        "q=rust+%26+web&page=1&safe=on&note=hello+world&go=yes"
    );
    // The URL-only API stays GET-only.
    assert_eq!(page.form_for_control(submit), None);
}

#[test]
fn submit_control_overrides_the_form() {
    let directory = test_dir("page-post-form-override");
    let path = directory.join("form.html");
    fs::write(
        &path,
        "<!doctype html><html><body>\
         <form action=\"get.html\"><input name=\"q\" value=\"a b\">\
         <button formmethod=\"post\" formenctype=\"text/plain\" \
         formaction=\"plain.html\" name=\"go\" value=\"yes\">Go</button></form>\
         </body></html>",
    )
    .expect("write fixture");

    let page = Page::load(&path).expect("load page");
    let submit = find_control(page.document(), "go").expect("submit button");
    let submission = page
        .form_submission_for_control(submit)
        .expect("overridden submission");
    assert_eq!(submission.method, Method::Post);
    assert_eq!(submission.url.path().rsplit('/').next(), Some("plain.html"));
    assert_eq!(submission.content_type.as_deref(), Some("text/plain"));
    assert_eq!(
        String::from_utf8(submission.body).expect("utf-8 body"),
        "q=a b\r\ngo=yes\r\n"
    );
}

#[test]
fn serializes_multipart_post_forms() {
    let directory = test_dir("page-post-form-multipart");
    let path = directory.join("form.html");
    fs::write(
        &path,
        "<!doctype html><html><body>\
         <form action=\"upload.html\" method=\"post\" enctype=\"multipart/form-data\">\
         <input name=\"q\" value=\"a&amp;b\"></form></body></html>",
    )
    .expect("write fixture");

    let page = Page::load(&path).expect("load page");
    let field = find_control(page.document(), "q").expect("query field");
    let submission = page
        .form_submission_for_control(field)
        .expect("multipart submission");
    assert_eq!(submission.method, Method::Post);
    assert!(
        submission
            .content_type
            .as_deref()
            .is_some_and(|value| value.starts_with("multipart/form-data; boundary="))
    );
    let body = String::from_utf8(submission.body).expect("utf-8 body");
    assert!(body.contains("--"), "{body}");
    assert!(
        body.contains("Content-Disposition: form-data; name=\"q\""),
        "{body}"
    );
    assert!(body.contains("a&b\r\n"), "{body}");
}

#[test]
fn ignores_unsupported_forms_and_disabled_controls() {
    let directory = test_dir("page-get-form-limits");
    let path = directory.join("form.html");
    fs::write(
        &path,
        "<!doctype html><html><body>\
         <form action=\"post.html\" method=\"post\">\
         <input name=\"q\" value=\"ignored\"><button>Go</button></form>\
         <form action=\"ok.html\">\
         <input name=\"disabled\" value=\"no\" disabled>\
         <fieldset disabled><input name=\"grouped\" value=\"no\"></fieldset>\
         <input name=\"kept\" value=\"yes\"><button>Go</button></form>\
         <input name=\"outside\" value=\"no\">\
         </body></html>",
    )
    .expect("write fixture");

    let page = Page::load(&path).expect("load page");
    let buttons: Vec<_> = {
        let mut found = Vec::new();
        let mut stack = vec![page.document().root()];
        while let Some(node) = stack.pop() {
            if let Some(NodeData::Element(element)) = page.document().node(node).map(|n| n.data())
                && element.name().eq_ignore_ascii_case("button")
            {
                found.push(node);
            }
            stack.extend(page.document().children(node));
        }
        found
    };
    let submissions: Vec<_> = buttons
        .iter()
        .filter_map(|button| page.form_for_control(*button))
        .collect();
    assert_eq!(submissions.len(), 1, "the POST form must not submit");
    assert_eq!(submissions[0].query(), Some("kept=yes"));
    let outside = find_control(page.document(), "outside").expect("outside input");
    assert_eq!(page.form_for_control(outside), None);
}

#[test]
fn finds_get_submit_controls_by_hit_testing() {
    let directory = test_dir("page-get-form-hit-test");
    let path = directory.join("form.html");
    fs::write(
        &path,
        "<!doctype html><html><body style=\"margin:0\">\
         <form action=\"go.html\"><button style=\"display:block;width:100px;height:20px\">\
         Go</button></form></body></html>",
    )
    .expect("write fixture");

    let page = Page::load(&path).expect("load page");
    let layout = page.layout(300.0);
    let button_box = layout
        .boxes()
        .iter()
        .find(|candidate| {
            candidate.node().is_some_and(|node| {
                page.document()
                    .node(node)
                    .map(|node| node.data())
                    .is_some_and(|data| matches!(data, NodeData::Element(element) if element.name().eq_ignore_ascii_case("button")))
            }) && candidate.content().width > 0.0
        })
        .expect("button box");
    let rect = button_box.content();
    let border = button_box.border_box();
    let url = page
        .form_at(
            &layout,
            rect.x + rect.width / 2.0,
            rect.y + rect.height / 2.0,
            &HashMap::new(),
        )
        .expect("submission at the button");
    assert_eq!(url.path().rsplit('/').next(), Some("go.html"));
    assert_eq!(
        page.form_at(
            &layout,
            border.x - 5.0,
            rect.y + rect.height / 2.0,
            &HashMap::new()
        ),
        None
    );
}

#[test]
fn finds_post_submit_controls_by_hit_testing() {
    let directory = test_dir("page-post-form-hit-test");
    let path = directory.join("form.html");
    fs::write(
        &path,
        "<!doctype html><html><body style=\"margin:0\">\
         <form action=\"post.html\" method=\"post\"><button \
         style=\"display:block;width:100px;height:20px\">Go</button></form>\
         </body></html>",
    )
    .expect("write fixture");

    let page = Page::load(&path).expect("load page");
    let layout = page.layout(300.0);
    let button = layout
        .boxes()
        .iter()
        .find(|candidate| {
            candidate.node().is_some_and(|node| {
                page.document()
                    .node(node)
                    .map(|node| node.data())
                    .is_some_and(|data| {
                        matches!(data, NodeData::Element(element) if element.name().eq_ignore_ascii_case("button"))
                    })
            }) && candidate.content().width > 0.0
        })
        .expect("button box");
    let rect = button.content();
    let submission = page
        .form_submission_at(
            &layout,
            rect.x + rect.width / 2.0,
            rect.y + rect.height / 2.0,
            &HashMap::new(),
        )
        .expect("submission at the button");
    assert_eq!(submission.method, Method::Post);
    assert_eq!(submission.url.path().rsplit('/').next(), Some("post.html"));
}

#[test]
fn toggles_checkbox_and_radio_controls() {
    let directory = test_dir("page-toggle-checkable");
    let path = directory.join("form.html");
    fs::write(
        &path,
        "<!doctype html><html><body>\
         <form action=\"/go\">\
         <input type=\"checkbox\" name=\"c\" id=\"c\">\
         <input type=\"radio\" name=\"r\" value=\"a\" id=\"a\" checked>\
         <input type=\"radio\" name=\"r\" value=\"b\" id=\"b\">\
         <button>Go</button></form></body></html>",
    )
    .expect("write fixture");

    let mut page = Page::load(&path).expect("load page");
    let checkbox = find_by_id(page.document(), "c").expect("checkbox");
    let radio_b = find_by_id(page.document(), "b").expect("radio b");

    assert!(page.is_checkable_control(checkbox));
    assert!(page.toggle_checkable(checkbox));
    assert!(
        page.form_for_control(find_button(page.document()))
            .unwrap()
            .query()
            .unwrap()
            .contains("c=on")
    );
    assert!(page.toggle_checkable(checkbox));
    assert!(
        !page
            .form_for_control(find_button(page.document()))
            .unwrap()
            .query()
            .unwrap_or("")
            .contains("c=")
    );

    assert!(page.toggle_checkable(radio_b));
    let q = page
        .form_for_control(find_button(page.document()))
        .unwrap()
        .query()
        .unwrap()
        .to_owned();
    assert!(q.contains("r=b"));
    assert!(!q.contains("r=a"));
    // clicking selected radio keeps it selected
    assert!(page.toggle_checkable(radio_b));
    let q2 = page
        .form_for_control(find_button(page.document()))
        .unwrap()
        .query()
        .unwrap()
        .to_owned();
    assert!(q2.contains("r=b"));
}

fn find_by_id(document: &Document, id: &str) -> Option<NodeId> {
    let mut stack = vec![document.root()];
    while let Some(node) = stack.pop() {
        if let Some(NodeData::Element(element)) = document.node(node).map(|node| node.data())
            && element.attribute("id") == Some(id)
        {
            return Some(node);
        }
        stack.extend(document.children(node));
    }
    None
}

fn find_button(document: &Document) -> NodeId {
    let mut stack = vec![document.root()];
    while let Some(node) = stack.pop() {
        if let Some(NodeData::Element(element)) = document.node(node).map(|n| n.data())
            && element.name().eq_ignore_ascii_case("button")
        {
            return node;
        }
        stack.extend(document.children(node));
    }
    panic!("button");
}
