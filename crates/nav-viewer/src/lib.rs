// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `nav-viewer`: a browser window around the Nav engine.

pub mod address_bar;
pub mod app;
pub mod chrome;
pub mod frame;
pub mod history;
pub mod pages;

use std::env;
use std::ffi::{OsStr, OsString};

pub const DEFAULT_WIDTH: u32 = 1200;
pub const DEFAULT_HEIGHT: u32 = 800;
pub const USAGE: &str = "usage: nav-viewer [file.html|url] [--width pixels] [--height pixels] [--scripts] [--script-log]\n\nOpens a browser window on a local file, a URL (http, https, file, data, about) or, without argument, the start page. --width and --height set the initial window size in logical pixels. --scripts runs the page's JavaScript (or set NAV_SCRIPTS=1). --script-log prints the page's console lines and every script error (or set NAV_SCRIPT_LOG=1); without it, a summary follows the load.\n\nType an address, a path or a search in the address bar (Ctrl+L). Click links to follow them; Alt+Left and Alt+Right go back and forward; F5 or Ctrl+R reloads; Escape stops loading; Ctrl+plus, Ctrl+minus and Ctrl+0 zoom.";

#[derive(Debug, PartialEq, Eq)]
pub struct Options {
    pub target: Option<OsString>,
    pub width: u32,
    pub height: u32,
    pub scripts: bool,
    pub script_log: bool,
}

pub fn parse_args(arguments: impl IntoIterator<Item = OsString>) -> Result<Options, String> {
    let mut arguments = arguments.into_iter();
    let mut options = Options {
        target: None,
        width: DEFAULT_WIDTH,
        height: DEFAULT_HEIGHT,
        scripts: false,
        script_log: false,
    };
    while let Some(argument) = arguments.next() {
        match argument.to_string_lossy().as_ref() {
            "--width" => {
                let Some(value) = arguments.next() else {
                    return Err("--width expects a positive number of pixels".to_owned());
                };
                options.width = parse_size(&value, "--width")?;
            }
            "--height" => {
                let Some(value) = arguments.next() else {
                    return Err("--height expects a positive number of pixels".to_owned());
                };
                options.height = parse_size(&value, "--height")?;
            }
            "--scripts" => options.scripts = true,
            "--script-log" => options.script_log = true,
            flag if flag.starts_with("--") => return Err("unexpected argument".to_owned()),
            _ if options.target.is_none() => options.target = Some(argument),
            _ => return Err("unexpected argument".to_owned()),
        }
    }
    Ok(options)
}

fn parse_size(value: &OsStr, option: &str) -> Result<u32, String> {
    match value.to_string_lossy().parse::<u32>() {
        Ok(value) if value > 0 => Ok(value),
        _ => Err(format!("{option} expects a positive number of pixels")),
    }
}

/// `NAV_SCRIPTS` or `NAV_SCRIPT_LOG` set to anything but `0` or an empty
/// string opts in, so a shell alias or a desktop entry can turn them on.
pub fn flag_from_environment(name: &str) -> bool {
    match env::var_os(name) {
        Some(value) => {
            let value = value.to_string_lossy();
            !value.is_empty() && value != "0"
        }
        None => false,
    }
}
