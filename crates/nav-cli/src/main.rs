// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use nav_engine::{
    Canvas, Color, LayoutTree, NodeData, NodeId, Page, PageLoader, ScrollSnapType, Url,
};

mod layout;
mod styles;
mod tree;

const USAGE: &str = "usage: nav <file.html|url> [--out image.ppm|image.png] [--width pixels] [--height pixels] [--dark] [--scroll-x selector=pixels] [--scroll-y pixels] [--timings] [--scripts] [--scripts-reference]\n\nLoads a local UTF-8 HTML file, or a page by URL (http, https, file, data, about), parses it, computes styles and prints the document tree, computed styles and layout. --width and --height set the viewport dimensions. --dark evaluates @media (prefers-color-scheme: dark). --scroll-x applies a horizontal offset to an element selected by tag, #id, or .class; --scroll-y sets the document's vertical offset. With --out, renders the page to a PPM image, or PNG when the file name ends in .png. With --timings, prints the duration of the load, layout and render phases. With --scripts, runs the page's classic scripts before styling, as a browser does; --scripts-reference runs them in the reference interpreter.";

fn main() -> ExitCode {
    let mut arguments = env::args_os().skip(1);
    let Some(target) = arguments.next() else {
        return usage_error("missing file path");
    };
    let target = Target::parse(target);

    let mut out_path: Option<PathBuf> = None;
    let mut timings = false;
    let mut prefers_dark = false;
    let mut scripts = false;
    let mut scripts_reference = false;
    let mut viewport_width = 800.0_f32;
    let mut viewport_height = 600.0_f32;
    let mut scroll_x_selector: Option<String> = None;
    let mut scroll_x_offset = 0.0_f32;
    let mut scroll_y = 0.0_f32;
    while let Some(arg) = arguments.next() {
        match arg.to_string_lossy().as_ref() {
            "--out" => {
                let Some(value) = arguments.next() else {
                    return usage_error("--out expects a file path");
                };
                out_path = Some(PathBuf::from(value));
            }
            "--width" => {
                let Some(value) = arguments.next() else {
                    return usage_error("--width expects a positive number of pixels");
                };
                match value.to_string_lossy().parse::<f32>() {
                    Ok(width) if width.is_finite() && width > 0.0 => viewport_width = width,
                    _ => return usage_error("--width expects a positive number of pixels"),
                }
            }
            "--height" => {
                let Some(value) = arguments.next() else {
                    return usage_error("--height expects a positive number of pixels");
                };
                match value.to_string_lossy().parse::<f32>() {
                    Ok(height) if height.is_finite() && height > 0.0 => viewport_height = height,
                    _ => return usage_error("--height expects a positive number of pixels"),
                }
            }
            "--scroll-x" => {
                let Some(value) = arguments.next() else {
                    return usage_error("--scroll-x expects selector=pixels");
                };
                let value = value.to_string_lossy();
                let Some((selector, offset)) = value.split_once('=') else {
                    return usage_error("--scroll-x expects selector=pixels");
                };
                if selector.is_empty() {
                    return usage_error("--scroll-x expects selector=pixels");
                }
                match offset.parse::<f32>() {
                    Ok(offset) if offset.is_finite() && offset >= 0.0 => {
                        scroll_x_selector = Some(selector.to_owned());
                        scroll_x_offset = offset;
                    }
                    _ => return usage_error("--scroll-x expects a non-negative pixel offset"),
                }
            }
            "--scroll-y" => {
                let Some(value) = arguments.next() else {
                    return usage_error("--scroll-y expects a non-negative number of pixels");
                };
                match value.to_string_lossy().parse::<f32>() {
                    Ok(value) if value.is_finite() && value >= 0.0 => scroll_y = value,
                    _ => return usage_error("--scroll-y expects a non-negative number of pixels"),
                }
            }
            "--timings" => timings = true,
            "--dark" => prefers_dark = true,
            "--scripts" => scripts = true,
            "--scripts-reference" => {
                scripts = true;
                scripts_reference = true;
            }
            _ => return usage_error("unexpected argument"),
        }
    }

    let load_start = Instant::now();
    let loaded = if scripts {
        target
            .load_scripted(scripts_reference, viewport_width)
            .map(|scripted| {
                let info = ScriptInfo {
                    count: scripted.script_count(),
                    console: scripted.console().to_vec(),
                    errors: scripted.errors().to_vec(),
                };
                (scripted.into_page(), Some(info))
            })
    } else {
        target.load(viewport_width).map(|page| (page, None))
    };
    let load_time = load_start.elapsed();
    match loaded {
        Ok((mut page, script_info)) => {
            if prefers_dark {
                page.set_prefers_dark(true);
            }
            let origin = match page.source().path() {
                Some(path) => path.display().to_string(),
                None => page.url().to_string(),
            };
            println!("loaded {} bytes from {origin}", page.source().text().len());
            println!("quirks: {}", page.quirks_mode());
            println!("parse errors: {}", page.parse_errors().len());
            println!("stylesheets: {}", page.stylesheet_count());
            if let Some(info) = &script_info {
                println!("scripts: {} ({} failed)", info.count, info.errors.len());
                for line in &info.console {
                    println!("{line}");
                }
                for error in &info.errors {
                    match &error.url {
                        Some(url) => eprintln!(
                            "nav: script #{} (`{url}`) failed: {}",
                            error.index, error.message
                        ),
                        None => eprintln!("nav: script #{} failed: {}", error.index, error.message),
                    }
                }
            }
            print!("{}", tree::dump(page.document()));
            print!("{}", styles::dump(page.document(), page.styles()));

            let layout_start = Instant::now();
            // The page was loaded with `--width`, so its styles already
            // reflect any `@media` conditions for this viewport.
            let styles = page.styles();
            let layout = LayoutTree::build_with_viewport_and_generated_images(
                page.document(),
                styles,
                viewport_width,
                viewport_height,
                page.images(),
                page.generated_images(),
                page.text_engine().clone().into(),
            );
            let layout_time = layout_start.elapsed();
            print!("{}", layout::dump(page.document(), &layout));

            let mut scroll_x = HashMap::new();
            if let Some(selector) = scroll_x_selector {
                match find_element(page.document(), selector.as_str()) {
                    Some(node)
                        if layout
                            .scrollable_areas()
                            .iter()
                            .any(|area| area.node == node) =>
                    {
                        let area = layout
                            .scrollable_areas()
                            .into_iter()
                            .find(|area| area.node == node)
                            .expect("scrollable area was matched");
                        let requested = scroll_x_offset.min(area.max_scroll_x);
                        let offset = match area.snap_type {
                            ScrollSnapType::XMandatory => area
                                .snap_points
                                .iter()
                                .copied()
                                .min_by(|a, b| {
                                    (a - requested).abs().total_cmp(&(b - requested).abs())
                                })
                                .unwrap_or(requested),
                            ScrollSnapType::XProximity => area
                                .snap_points
                                .iter()
                                .copied()
                                .min_by(|a, b| {
                                    (a - requested).abs().total_cmp(&(b - requested).abs())
                                })
                                .filter(|snap| (snap - requested).abs() <= 24.0)
                                .unwrap_or(requested),
                            _ => requested,
                        };
                        scroll_x.insert(node, offset);
                    }
                    Some(_) => {
                        return usage_error("--scroll-x target is not horizontally scrollable");
                    }
                    None => return usage_error("--scroll-x selector did not match an element"),
                }
            }

            let mut render_time = None;
            if let Some(out_path) = out_path {
                let render_start = Instant::now();
                let root = page
                    .document()
                    .children(page.document().root())
                    .find(|&node| {
                        matches!(
                            page.document().node(node).map(|node| node.data()),
                            Some(NodeData::Element(_))
                        )
                    });
                let root_background = root
                    .and_then(|node| styles.get(node).map(|style| style.background_color))
                    .unwrap_or(Color::TRANSPARENT);
                let body_background = root.and_then(|html| {
                    page.document().children(html).find_map(|node| {
                        matches!(page.document().node(node).map(|node| node.data()), Some(NodeData::Element(element)) if element.name().eq_ignore_ascii_case("body"))
                            .then(|| styles.get(node).map(|style| style.background_color))?
                    })
                });
                let background = if root_background.alpha != 0 {
                    root_background
                } else {
                    body_background
                        .filter(|color| color.alpha != 0)
                        .unwrap_or(Color::WHITE)
                };
                let canvas = page.render_layout_with_background(
                    &layout,
                    viewport_width as u32,
                    viewport_height as u32,
                    scroll_y,
                    &scroll_x,
                    background,
                );
                render_time = Some(render_start.elapsed());
                if let Err(error) = write_image(&out_path, &canvas) {
                    eprintln!("nav: failed to write {}: {error}", out_path.display());
                    return ExitCode::FAILURE;
                }
                println!(
                    "rendered {}x{} to {}",
                    viewport_width as u32,
                    viewport_height as u32,
                    out_path.display()
                );
            }

            if timings {
                print!(
                    "timings: load {:.3} ms, layout {:.3} ms",
                    millis(load_time),
                    millis(layout_time)
                );
                if let Some(render_time) = render_time {
                    print!(", render {:.3} ms", millis(render_time));
                }
                println!();
            }

            for error in page.parse_errors() {
                eprintln!("nav: parse error: {error}");
            }

            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("nav: {error}");
            ExitCode::FAILURE
        }
    }
}

fn find_element(document: &nav_engine::Document, selector: &str) -> Option<NodeId> {
    let mut stack = vec![document.root()];
    while let Some(node) = stack.pop() {
        if let Some(NodeData::Element(element)) = document.node(node).map(|node| node.data()) {
            let matches = if let Some(id) = selector.strip_prefix('#') {
                element.attribute("id") == Some(id)
            } else if let Some(class) = selector.strip_prefix('.') {
                element.attribute("class").is_some_and(|classes| {
                    classes.split_ascii_whitespace().any(|value| value == class)
                })
            } else {
                element.name().eq_ignore_ascii_case(selector)
            };
            if matches {
                return Some(node);
            }
        }
        stack.extend(document.children(node));
    }
    None
}

/// What the page's scripts printed or failed to do, for the CLI report.
struct ScriptInfo {
    count: usize,
    console: Vec<String>,
    errors: Vec<nav_browser::ScriptError>,
}

/// What to load: a local file (strict UTF-8, local resources only) or a URL
/// (fetched with the network-enabled loader).
enum Target {
    Path(PathBuf),
    Url(Url),
}

impl Target {
    fn parse(argument: std::ffi::OsString) -> Self {
        let text = argument.to_string_lossy();
        let is_url =
            text.contains("://") || text.starts_with("about:") || text.starts_with("data:");
        match Url::parse(&text) {
            Ok(url) if is_url => Self::Url(url),
            _ => Self::Path(PathBuf::from(argument)),
        }
    }

    fn load(&self, viewport_width: f32) -> Result<Page, Box<dyn std::error::Error>> {
        match self {
            Self::Path(path) => Ok(Page::load_with_viewport(path, viewport_width)?),
            Self::Url(url) => Ok(PageLoader::new().load_with_viewport(url, viewport_width)?),
        }
    }

    fn load_scripted(
        &self,
        reference: bool,
        viewport_width: f32,
    ) -> Result<nav_browser::ScriptedPage, Box<dyn std::error::Error>> {
        let mut scripted = match self {
            Self::Path(path) => nav_browser::Browser::offline()
                .reference(reference)
                .load_file(path)?,
            Self::Url(url) => nav_browser::Browser::new().reference(reference).load(url)?,
        };
        scripted.set_viewport_width(viewport_width);
        Ok(scripted)
    }
}

/// Writes a PNG when the extension asks for it, a PPM otherwise.
fn write_image(path: &std::path::Path, canvas: &Canvas) -> Result<(), String> {
    let png = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("png"));
    if png {
        image::save_buffer(
            path,
            canvas.pixels(),
            canvas.width(),
            canvas.height(),
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|error| error.to_string())
    } else {
        fs::write(path, canvas.to_ppm()).map_err(|error| error.to_string())
    }
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("nav: {message}");
    eprintln!("{USAGE}");
    ExitCode::from(2)
}
