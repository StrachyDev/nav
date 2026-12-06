// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use nav_engine::Source;

const USAGE: &str = "usage: nav <file.html>\n\nLoads a local UTF-8 HTML file and reports its size.";

fn main() -> ExitCode {
    let mut arguments = env::args_os().skip(1);
    let path = match arguments.next() {
        Some(path) => PathBuf::from(path),
        None => return usage_error("missing file path"),
    };

    if arguments.next().is_some() {
        return usage_error("expected exactly one file path");
    }

    match Source::load(&path) {
        Ok(source) => {
            println!(
                "loaded {} bytes from {}",
                source.text().len(),
                source.path().display()
            );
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
