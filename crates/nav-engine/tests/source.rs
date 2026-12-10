// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fs;
use std::path::{Path, PathBuf};

use nav_engine::{Source, SourceError};

fn test_dir(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::create_dir_all(&path).expect("create test directory");
    path
}

#[test]
fn loads_a_utf8_source() {
    let directory = test_dir("source-loads-utf8");
    let path = directory.join("page.html");
    let contents = "<!doctype html><title>Nav</title>";
    fs::write(&path, contents).expect("write fixture");

    let source = Source::load(&path).expect("load source");

    assert_eq!(source.path(), Some(path.as_path()));
    assert_eq!(source.url().scheme(), "file");
    assert_eq!(source.text(), contents);
}

#[test]
fn reports_a_missing_file() {
    let directory = test_dir("source-missing-file");
    let path = directory.join("missing.html");

    let error = Source::load(&path).expect_err("loading a missing file must fail");

    assert!(matches!(error, SourceError::Read { .. }));
    assert!(error.to_string().contains("failed to read"));
    assert!(std::error::Error::source(&error).is_some());
}

#[test]
fn rejects_non_utf8_contents() {
    let directory = test_dir("source-invalid-utf8");
    let path = directory.join("page.html");
    fs::write(&path, [0xff, 0xfe]).expect("write fixture");

    let error = Source::load(&path).expect_err("invalid UTF-8 must fail");

    assert!(matches!(error, SourceError::InvalidUtf8 { .. }));
    assert!(error.to_string().contains("not valid UTF-8"));
    assert!(std::error::Error::source(&error).is_some());
}
