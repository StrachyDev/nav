// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use nav_engine::{
    Color, DisplayItem, Document, LoadError, NodeData, NodeId, PageLoader, TextFontFamily,
    TextStyle, Url, build_display_list, file_url,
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

fn data_url(html: &str) -> Url {
    let mut encoded = String::from("data:text/html;charset=utf-8,");
    for byte in html.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~ <>=\"':;/".contains(&byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    Url::parse(&encoded).expect("data URL")
}

#[test]
fn loads_a_file_url_with_its_stylesheets_and_images() {
    let directory = test_dir("loader-file-url");
    fs::create_dir_all(directory.join("assets")).expect("assets dir");
    fs::write(directory.join("assets/site.css"), "p { color: #ff0000 }").expect("css");
    image::RgbaImage::from_raw(2, 2, [0u8, 0, 255, 255].repeat(4))
        .expect("image")
        .save(directory.join("assets/dot.png"))
        .expect("save image");
    let page_path = directory.join("index.html");
    fs::write(
        &page_path,
        "<!doctype html><link rel=stylesheet href=\"assets/site.css\">\
         <p>Hi</p><img src=\"assets/dot.png\"><img src=\"./assets/dot.png?v=2\">",
    )
    .expect("page");

    let page = PageLoader::offline()
        .load(&file_url(&page_path).expect("file URL"))
        .expect("load page");

    assert_eq!(page.stylesheet_count(), 1);
    assert_eq!(page.images().len(), 2);
    let paragraph = find_element(page.document(), page.document().root(), "p").expect("p");
    assert_eq!(page.style(paragraph).expect("style").color, Color::RED);
}

#[test]
fn base_href_changes_how_references_resolve() {
    let page = PageLoader::offline().load_html(
        Url::parse("https://example.com/a/b.html").expect("URL"),
        "<base href=\"https://cdn.example.org/root/\"><a href=\"page.html\">x</a>",
    );
    assert_eq!(page.base_url().as_str(), "https://cdn.example.org/root/");
    assert_eq!(
        page.resolve_url("  page.html ").expect("resolved").as_str(),
        "https://cdn.example.org/root/page.html"
    );
}

#[test]
fn reports_the_document_title() {
    let page =
        PageLoader::offline().load(&data_url("<title>  Nav \n  navigateur </title><p>body</p>"));
    assert_eq!(
        page.expect("page").title().as_deref(),
        Some("Nav navigateur")
    );

    let untitled = PageLoader::offline()
        .load(&data_url("<p>body</p>"))
        .expect("page");
    assert_eq!(untitled.title(), None);
}

#[test]
fn finds_the_link_under_a_point() {
    let page = PageLoader::offline().load_html(
        Url::parse("https://example.com/docs/index.html").expect("URL"),
        "<body style=\"margin:0\">\
         <div style=\"height:50px\">plain</div>\
         <a href=\"../about.html#team\" style=\"display:block;height:40px\">\
         <span>about</span></a>\
         <a href=\"https://other.example/\" style=\"display:block;height:40px\">\
         <img alt=\"\" style=\"width:20px;height:20px\"></a>\
         </body>",
    );
    let layout = page.layout_with_viewport(400.0, 300.0);
    let none = HashMap::new();

    assert_eq!(page.link_at(&layout, 10.0, 10.0, &none), None);
    assert_eq!(
        page.link_at(&layout, 300.0, 60.0, &none)
            .expect("block link")
            .as_str(),
        "https://example.com/about.html#team"
    );
    assert_eq!(
        page.link_at(&layout, 5.0, 100.0, &none)
            .expect("second link")
            .as_str(),
        "https://other.example/"
    );
    assert_eq!(page.link_at(&layout, 10.0, 200.0, &none), None);
}

#[test]
fn link_hit_testing_follows_horizontal_scroll_and_clipping() {
    let page = PageLoader::offline().load_html(
        Url::parse("https://example.com/").expect("URL"),
        "<body style=\"margin:0\">\
         <div id=strip style=\"width:100px;height:30px;overflow-x:auto;display:flex\">\
         <a href=\"/one\" style=\"display:block;flex:none;width:100px;height:30px\"></a>\
         <a href=\"/two\" style=\"display:block;flex:none;width:100px;height:30px\"></a>\
         </div></body>",
    );
    let layout = page.layout_with_viewport(400.0, 300.0);
    let strip = layout
        .scrollable_areas()
        .first()
        .expect("scroll container")
        .node;

    let mut scroll = HashMap::new();
    assert_eq!(
        page.link_at(&layout, 50.0, 10.0, &scroll)
            .expect("first")
            .path(),
        "/one"
    );
    // The second link overflows the container and is clipped away.
    assert_eq!(page.link_at(&layout, 150.0, 10.0, &scroll), None);

    scroll.insert(strip, 100.0);
    assert_eq!(
        page.link_at(&layout, 50.0, 10.0, &scroll)
            .expect("scrolled")
            .path(),
        "/two"
    );
}

#[test]
fn finds_fragment_targets() {
    let page = PageLoader::offline().load_html(
        Url::parse("https://example.com/").expect("URL"),
        "<body style=\"margin:0\">\
         <div style=\"height:120px\"></div>\
         <h2 id=\"caf%C3%A9\" style=\"margin:0\">escaped</h2>\
         <div style=\"height:80px\"></div>\
         <section id=\"suite\" style=\"display:contents\"><p style=\"margin:0\">x</p></section>\
         <a name=\"old\"></a><p id=\"café\" style=\"margin:0\">unicode</p>\
         </body>",
    );
    let layout = page.layout_with_viewport(400.0, 300.0);

    assert_eq!(page.fragment_offset(&layout, ""), Some(0.0));
    assert_eq!(page.fragment_offset(&layout, "top"), Some(0.0));
    let suite = page
        .fragment_offset(&layout, "suite")
        .expect("contents target");
    assert!(suite > 120.0, "{suite}");
    let unicode = page
        .fragment_offset(&layout, "caf%C3%A9")
        .expect("decoded id");
    assert!(unicode > suite, "{unicode} > {suite}");
    assert!(page.fragment_offset(&layout, "old").is_some());
    assert_eq!(page.fragment_offset(&layout, "missing"), None);
}

#[test]
fn wraps_images_and_text_in_generated_documents() {
    let loader = PageLoader::offline();

    let text = loader
        .load(&Url::parse("data:text/plain,line%20one%0A%20%20indented%20%3Cb%3E").expect("URL"))
        .expect("text page");
    assert!(text.source().text().contains("line one<br>"));
    assert!(
        text.source()
            .text()
            .contains("\u{a0}\u{a0}indented &lt;b&gt;<br>")
    );

    let pixel =
        "data:image/gif;base64,R0lGODlhAQABAIAAAP///wAAACH5BAEAAAAALAAAAAABAAEAAAICRAEAOw==";
    let image = loader
        .load(&Url::parse(pixel).expect("URL"))
        .expect("image page");
    assert_eq!(image.images().len(), 1);
}

#[test]
fn rejects_types_it_cannot_display() {
    let error = PageLoader::offline()
        .load(&Url::parse("data:application/pdf;base64,JVBERi0=").expect("URL"))
        .expect_err("pdf");
    assert!(matches!(error, LoadError::UnsupportedType { mime, .. } if mime == "application/pdf"));
}

#[test]
fn offline_loaders_skip_network_subresources() {
    let page = PageLoader::offline().load_html(
        Url::parse("https://example.com/").expect("URL"),
        "<link rel=stylesheet href=\"/site.css\"><img src=\"/a.png\"><p>still here</p>",
    );
    assert_eq!(page.stylesheet_count(), 0);
    assert!(page.images().is_empty());
}

#[test]
fn zoomed_rendering_magnifies_the_page() {
    let page = PageLoader::offline().load_html(
        Url::parse("https://example.com/").expect("URL"),
        "<body style=\"margin:0;background:#ffffff\">\
         <div style=\"width:10px;height:10px;background:#ff0000\"></div></body>",
    );
    let none = HashMap::new();
    let pixel = |canvas: &nav_engine::Canvas, x: u32, y: u32| {
        let index = ((y * canvas.width() + x) * 4) as usize;
        canvas.pixels()[index..index + 3].to_vec()
    };

    // At zoom 1 the zoomed path matches the regular one exactly.
    let layout = page.layout_with_viewport(40.0, 40.0);
    let plain = page.render_layout_with_scroll_offsets(&layout, 40, 40, 0.0, &none);
    let unzoomed = page.render_layout_zoomed(&layout, 40, 40, 0.0, &none, 1.0);
    assert_eq!(plain.pixels(), unzoomed.pixels());

    // At zoom 2 the layout uses a 20 CSS px viewport and the box covers
    // 20 device pixels.
    let layout = page.layout_with_viewport(20.0, 20.0);
    let zoomed = page.render_layout_zoomed(&layout, 40, 40, 0.0, &none, 2.0);
    assert_eq!(pixel(&zoomed, 19, 19), vec![255, 0, 0]);
    assert_eq!(pixel(&zoomed, 21, 5), vec![255, 255, 255]);
    assert_eq!(pixel(&zoomed, 5, 21), vec![255, 255, 255]);
}

#[test]
fn sticky_header_stays_visible_when_scrolled() {
    let page = PageLoader::offline().load_html(
        Url::parse("https://example.com/").expect("URL"),
        "<body style=\"margin:0;background:#ffffff\">\
         <div style=\"height:40px\"></div>\
         <div id=\"s\" style=\"position:sticky;top:5px;height:20px;background:#ff0000\"></div>\
         <div style=\"height:400px\"></div></body>",
    );
    let none = HashMap::new();
    let layout = page.layout_with_viewport(100.0, 100.0);
    let pixel = |canvas: &nav_engine::Canvas, x: u32, y: u32| {
        let index = ((y * canvas.width() + x) * 4) as usize;
        canvas.pixels()[index..index + 3].to_vec()
    };

    // At the top the header sits at its normal-flow spot (y=40).
    let top = page.render_layout_with_scroll_offsets(&layout, 100, 100, 0.0, &none);
    assert_eq!(pixel(&top, 5, 45), vec![255, 0, 0]);

    // After scrolling past it, the sticky shift keeps its top 5px below the
    // viewport top, while its normal-flow spot no longer shows it.
    let scrolled = page.render_layout_with_scroll_offsets(&layout, 100, 100, 60.0, &none);
    assert_eq!(pixel(&scrolled, 5, 5), vec![255, 0, 0]);
    assert_ne!(pixel(&scrolled, 5, 45), vec![255, 0, 0]);
}

#[test]
fn fixed_bar_stays_at_viewport_position_when_scrolled() {
    let page = PageLoader::offline().load_html(
        Url::parse("https://example.com/").expect("URL"),
        "<body style=\"margin:0;background:#ffffff\">\
         <div style=\"position:fixed;top:0;left:0;width:100px;height:20px;background:#ff0000\"></div>\
         <div style=\"height:400px\"></div></body>",
    );
    let none = HashMap::new();
    let layout = page.layout_with_viewport(100.0, 100.0);
    let pixel = |canvas: &nav_engine::Canvas, x: u32, y: u32| {
        let index = ((y * canvas.width() + x) * 4) as usize;
        canvas.pixels()[index..index + 3].to_vec()
    };

    let top = page.render_layout_with_scroll_offsets(&layout, 100, 100, 0.0, &none);
    assert_eq!(pixel(&top, 5, 5), vec![255, 0, 0]);

    let scrolled = page.render_layout_with_scroll_offsets(&layout, 100, 100, 60.0, &none);
    assert_eq!(pixel(&scrolled, 5, 5), vec![255, 0, 0]);
    assert_eq!(pixel(&scrolled, 5, 25), vec![255, 255, 255]);
}

#[test]
fn local_page_uses_a_custom_font_in_layout_and_paint() {
    let font_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../nav-text/assets/NotoSansMono-Regular.ttf");
    let font_url = file_url(&font_path).expect("font URL");
    let html = format!(
        "<!doctype html><style>@font-face {{ font-family: 'NavCustom'; src: url('{font_url}'); }}\
         p {{ font-family: 'NavCustom'; font-size: 20px; }}</style><p>WWWW</p>"
    );
    let page = PageLoader::offline().load_html(
        file_url(test_dir("loader-font").join("page.html")).expect("page URL"),
        html,
    );

    let text = page.text_engine().text_width(
        "WWWW",
        TextStyle::new(20.0).with_family_name(Some("NavCustom")),
    );
    let generic = page.text_engine().text_width("WWWW", TextStyle::new(20.0));
    assert!(
        (text - generic).abs() > 0.1,
        "custom font should change metrics"
    );

    let layout = page.layout(200.0);
    let list = build_display_list(&layout);
    let family_names: Vec<&str> = list
        .items()
        .iter()
        .find_map(|item| match item {
            DisplayItem::Text { family_names, .. } => Some(
                family_names
                    .iter()
                    .map(|name| name.as_ref())
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .unwrap_or_default();
    assert_eq!(family_names, vec!["NavCustom"]);

    // The named family stays distinct from the generic fallback in paint.
    let normal = page.text_engine().text_width(
        "WWWW",
        TextStyle::new(20.0).with_family(TextFontFamily::SansSerif),
    );
    assert!((text - normal).abs() > 0.1);

    let generic_html =
        "<!doctype html><style>p { font-family: sans-serif; font-size: 20px; }</style><p>WWWW</p>";
    let generic_page = PageLoader::offline().load_html(
        file_url(test_dir("loader-font").join("generic.html")).expect("page URL"),
        generic_html,
    );
    assert_ne!(
        page.render(200, 60).pixels(),
        generic_page.render(200, 60).pixels(),
        "custom font should change rasterized text"
    );
}

#[test]
fn font_family_stack_reaches_a_downloaded_web_font() {
    let font_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../nav-text/assets/NotoSansMono-Regular.ttf");
    let font_url = file_url(&font_path).expect("font URL");
    let url = file_url(test_dir("loader-font-stack").join("page.html")).expect("page URL");

    // Google Fonts serves rules like this: extra descriptors are common, and
    // sites put a local font ahead of the family they downloaded.
    let page = PageLoader::offline().load_html(
        url.clone(),
        format!(
            "<!doctype html><style>\
             @font-face {{ font-family: 'Quicksand'; font-style: normal; font-weight: 400; \
             font-display: swap; src: url('{font_url}') format('truetype'); }}\
             :root {{ --font-body: 'Caviar Dreams', 'Quicksand', ui-rounded, sans-serif; }}\
             body {{ font-family: var(--font-body); font-size: 20px; }}\
             </style><p>WWWW</p>"
        ),
    );

    let stack: Vec<Box<str>> = ["Caviar Dreams", "Quicksand", "ui-rounded"]
        .into_iter()
        .map(Into::into)
        .collect();
    let layout = page.layout(200.0);
    let list = build_display_list(&layout);
    let painted_candidates: Vec<&str> = list
        .items()
        .iter()
        .find_map(|item| match item {
            DisplayItem::Text { family_names, .. } => Some(
                family_names
                    .iter()
                    .map(|name| name.as_ref())
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .unwrap_or_default();
    assert_eq!(
        painted_candidates,
        stack.iter().map(AsRef::as_ref).collect::<Vec<_>>()
    );

    let generic = page.text_engine().text_width("WWWW", TextStyle::new(20.0));
    let custom = page
        .text_engine()
        .text_width("WWWW", TextStyle::new(20.0).with_family_names(&stack));
    assert!(
        (custom - generic).abs() > 0.1,
        "the second family in the stack should be used"
    );

    let without_web_font = PageLoader::offline().load_html(
        url,
        "<!doctype html><style>body { font-family: 'Caviar Dreams', sans-serif; \
         font-size: 20px; }</style><p>WWWW</p>",
    );
    assert_ne!(
        page.render(200, 60).pixels(),
        without_web_font.render(200, 60).pixels(),
        "the downloaded family should change painted glyphs"
    );
}

#[test]
fn toggles_prefers_color_scheme_without_reloading() {
    let mut page = PageLoader::offline().load_html(
        Url::parse("https://example.test/theme.html").expect("URL"),
        "<!doctype html><style>body { background: white; color: black; } \
         @media (prefers-color-scheme: dark) { \
           body { background: black; color: white; } \
         }</style><p>theme</p>",
    );
    let body = find_element(page.document(), page.document().root(), "body").expect("body");
    assert_eq!(page.style(body).expect("style").color, Color::BLACK);
    assert_eq!(
        page.style(body).expect("style").background_color,
        Color::WHITE
    );
    let light = page.render(120, 40);

    assert!(page.set_prefers_dark(true));
    assert!(page.prefers_dark());
    assert!(!page.set_prefers_dark(true));
    assert_eq!(page.style(body).expect("style").color, Color::WHITE);
    assert_eq!(
        page.style(body).expect("style").background_color,
        Color::BLACK
    );
    // A render at a different viewport restyles from the compiled program; the
    // color scheme preference must survive that recomputation too.
    let dark = page.render(120, 40);
    assert!(
        light.pixels() != dark.pixels(),
        "dark media rules should change painted pixels"
    );

    assert!(page.set_prefers_dark(false));
    assert_eq!(page.style(body).expect("style").color, Color::BLACK);
}

#[test]
fn web_pages_cannot_load_local_files() {
    let directory = test_dir("loader-file-isolation");
    let image_path = directory.join("secret.png");
    image::RgbaImage::from_raw(1, 1, vec![0, 0, 0, 255])
        .expect("image")
        .save(&image_path)
        .expect("save image");
    let image_url = file_url(&image_path).expect("file URL");
    let html = format!("<img src=\"{image_url}\"><link rel=stylesheet href=\"{image_url}\">");

    let remote = PageLoader::offline().load_html(
        Url::parse("https://example.com/").expect("URL"),
        html.clone(),
    );
    assert!(remote.images().is_empty());

    let local = PageLoader::offline().load_html(
        file_url(directory.join("page.html")).expect("file URL"),
        html,
    );
    assert_eq!(local.images().len(), 1);
}
