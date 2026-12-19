// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::ffi::OsString;

use nav_viewer::{DEFAULT_HEIGHT, DEFAULT_WIDTH, Options, parse_args};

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
