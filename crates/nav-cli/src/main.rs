// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use nav_engine::Page;

mod styles;
mod tree;

const USAGE: &str = "usage: nav <file.html>\n\nLoads a local UTF-8 HTML file, parses it, computes styles and prints the document tree and computed styles.";

fn main() -> ExitCode {
    let mut arguments = env::args_os().skip(1);
    let path = match arguments.next() {
        Some(path) => PathBuf::from(path),
        None => return usage_error("missing file path"),
    };

    if arguments.next().is_some() {
        return usage_error("expected exactly one file path");
    }

    match Page::load(&path) {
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

fn usage_error(message: &str) -> ExitCode {
    eprintln!("nav: {message}");
    eprintln!("{USAGE}");
    ExitCode::from(2)
}
