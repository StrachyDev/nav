// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use nav_engine::Page;

mod layout;
mod styles;
mod tree;

const USAGE: &str = "usage: nav <file.html> [--out image.ppm] [--timings]\n\nLoads a local UTF-8 HTML file, parses it, computes styles and prints the document tree, computed styles and layout. With --out, renders the page to a PPM image. With --timings, prints the duration of the load, layout and render phases.";

fn main() -> ExitCode {
    let mut arguments = env::args_os().skip(1);
    let Some(path) = arguments.next() else {
        return usage_error("missing file path");
    };
    let path = PathBuf::from(path);

    let mut out_path: Option<PathBuf> = None;
    let mut timings = false;
    while let Some(arg) = arguments.next() {
        match arg.to_string_lossy().as_ref() {
            "--out" => {
                let Some(value) = arguments.next() else {
                    return usage_error("--out expects a file path");
                };
                out_path = Some(PathBuf::from(value));
            }
            "--timings" => timings = true,
            _ => return usage_error("unexpected argument"),
        }
    }

    let load_start = Instant::now();
    let loaded = Page::load(&path);
    let load_time = load_start.elapsed();
    match loaded {
        Ok(page) => {
            println!(
                "loaded {} bytes from {}",
                page.source().text().len(),
                page.source().path().display()
            );
            println!("quirks: {}", page.quirks_mode());
            println!("parse errors: {}", page.parse_errors().len());
            println!("stylesheets: {}", page.stylesheets().len());
            print!("{}", tree::dump(page.document()));
            print!("{}", styles::dump(page.document(), page.styles()));

            let layout_start = Instant::now();
            let layout = page.layout(800.0);
            let layout_time = layout_start.elapsed();
            print!("{}", layout::dump(page.document(), &layout));

            let mut render_time = None;
            if let Some(out_path) = out_path {
                let render_start = Instant::now();
                let canvas =
                    page.render_layout_with_scroll_offsets(&layout, 800, 600, 0.0, &HashMap::new());
                render_time = Some(render_start.elapsed());
                if let Err(error) = fs::write(&out_path, canvas.to_ppm()) {
                    eprintln!("nav: failed to write {}: {error}", out_path.display());
                    return ExitCode::FAILURE;
                }
                println!("rendered 800x600 to {}", out_path.display());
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

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("nav: {message}");
    eprintln!("{USAGE}");
    ExitCode::from(2)
}
