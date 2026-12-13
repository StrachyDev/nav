// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `nav-viewer`: a browser window around the Nav engine.

mod address_bar;
mod app;
mod chrome;
mod frame;
mod history;
mod pages;
#[cfg(test)]
mod snapshot;

use std::env;
use std::ffi::{OsStr, OsString};
use std::process::ExitCode;

use winit::event_loop::EventLoop;

use crate::app::{UserEvent, ViewerApp, start_url};

const DEFAULT_WIDTH: u32 = 1200;
const DEFAULT_HEIGHT: u32 = 800;
const USAGE: &str = "usage: nav-viewer [file.html|url] [--width pixels] [--height pixels] [--scripts] [--script-log]\n\nOpens a browser window on a local file, a URL (http, https, file, data, about) or, without argument, the start page. --width and --height set the initial window size in logical pixels. --scripts runs the page's JavaScript (or set NAV_SCRIPTS=1). --script-log prints the page's console lines and every script error (or set NAV_SCRIPT_LOG=1); without it, a summary follows the load.\n\nType an address, a path or a search in the address bar (Ctrl+L). Click links to follow them; Alt+Left and Alt+Right go back and forward; F5 or Ctrl+R reloads; Escape stops loading; Ctrl+plus, Ctrl+minus and Ctrl+0 zoom.";

#[derive(Debug, PartialEq, Eq)]
struct Options {
    target: Option<OsString>,
    width: u32,
    height: u32,
    scripts: bool,
    script_log: bool,
}

fn parse_args(arguments: impl IntoIterator<Item = OsString>) -> Result<Options, String> {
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
fn flag_from_environment(name: &str) -> bool {
    match env::var_os(name) {
        Some(value) => {
            let value = value.to_string_lossy();
            !value.is_empty() && value != "0"
        }
        None => false,
    }
}

fn main() -> ExitCode {
    let options = match parse_args(env::args_os().skip(1)) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("nav-viewer: {error}");
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };

    let target = options
        .target
        .as_ref()
        .map(|target| target.to_string_lossy().into_owned());
    let current_dir = env::current_dir().ok();
    let url = match start_url(target.as_deref(), current_dir.as_deref()) {
        Ok(url) => url,
        Err(error) => {
            eprintln!("nav-viewer: {error}");
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };

    let event_loop = match EventLoop::<UserEvent>::with_user_event().build() {
        Ok(event_loop) => event_loop,
        Err(error) => {
            eprintln!("nav-viewer: failed to create event loop: {error}");
            return ExitCode::FAILURE;
        }
    };

    let mut app = ViewerApp::new(
        url,
        event_loop.create_proxy(),
        options.width,
        options.height,
        target.is_none(),
        options.scripts || flag_from_environment("NAV_SCRIPTS"),
        options.script_log || flag_from_environment("NAV_SCRIPT_LOG"),
    );
    if let Err(error) = event_loop.run_app(&mut app) {
        eprintln!("nav-viewer: {error}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Result<Options, String> {
        parse_args(values.iter().map(OsString::from))
    }

    #[test]
    fn parses_defaults() {
        let options = args(&["page.html"]).expect("parsed");
        assert_eq!(options.target, Some(OsString::from("page.html")));
        assert_eq!(
            (options.width, options.height),
            (DEFAULT_WIDTH, DEFAULT_HEIGHT)
        );
        assert!(!options.scripts);
        assert!(!options.script_log);
    }

    #[test]
    fn scripts_are_opt_in() {
        assert!(args(&["page.html", "--scripts"]).expect("parsed").scripts);
        assert!(!args(&["page.html"]).expect("parsed").scripts);
    }

    #[test]
    fn the_script_log_is_opt_in() {
        assert!(
            args(&["page.html", "--script-log"])
                .expect("parsed")
                .script_log
        );
        assert!(!args(&["page.html"]).expect("parsed").script_log);
    }

    #[test]
    fn the_target_is_optional() {
        let options = args(&[]).expect("parsed");
        assert_eq!(options.target, None);
        let options = args(&["--width", "640"]).expect("parsed");
        assert_eq!((options.target, options.width), (None, 640));
    }

    #[test]
    fn parses_viewport_options() {
        let options = args(&["page.html", "--width", "1280", "--height", "720"]).expect("parsed");
        assert_eq!(options.width, 1280);
        assert_eq!(options.height, 720);
    }

    #[test]
    fn rejects_invalid_viewport_options() {
        assert!(args(&["page.html", "--width", "0"]).is_err());
        assert!(args(&["page.html", "--height", "wide"]).is_err());
        assert!(args(&["page.html", "--width"]).is_err());
    }

    #[test]
    fn rejects_unknown_and_extra_arguments() {
        assert!(args(&["page.html", "--unknown"]).is_err());
        assert!(args(&["a.html", "b.html"]).is_err());
    }
}
