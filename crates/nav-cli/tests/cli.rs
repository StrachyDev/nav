// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn test_dir(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::create_dir_all(&path).expect("create test directory");
    path
}

fn run(arguments: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_nav"))
        .args(arguments)
        .output()
        .expect("run nav binary")
}

#[test]
fn loads_a_file() {
    let directory = test_dir("cli-loads-file");
    let path = directory.join("page.html");
    let contents = "<!doctype html><title>Nav</title>";
    fs::write(&path, contents).expect("write fixture");

    let output = run(&[path.as_os_str()]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("stdout is UTF-8");
    assert_eq!(
        stdout.trim(),
        format!("loaded {} bytes from {}", contents.len(), path.display())
    );
}

#[test]
fn missing_argument_is_a_usage_error() {
    let output = run(&[]);

    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8(output.stderr).expect("stderr is UTF-8");
    assert!(stderr.contains("usage: nav <file.html>"));
}

#[test]
fn extra_argument_is_a_usage_error() {
    let directory = test_dir("cli-extra-argument");
    let first = directory.join("first.html");
    let second = directory.join("second.html");

    let output = run(&[first.as_os_str(), second.as_os_str()]);

    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8(output.stderr).expect("stderr is UTF-8");
    assert!(stderr.contains("expected exactly one file path"));
}

#[test]
fn missing_file_is_a_runtime_error() {
    let directory = test_dir("cli-missing-file");
    let path = directory.join("missing.html");

    let output = run(&[path.as_os_str()]);

    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8(output.stderr).expect("stderr is UTF-8");
    assert!(stderr.contains("failed to read"));
}
