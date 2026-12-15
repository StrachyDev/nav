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
fn loads_and_prints_the_document_tree() {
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
    assert!(stdout.contains(&format!(
        "loaded {} bytes from {}",
        contents.len(),
        path.display()
    )));
    assert!(stdout.contains("quirks: no-quirks"));
    assert!(stdout.contains("parse errors: 0"));
    assert!(stdout.contains("stylesheets: 0"));
    assert!(stdout.contains("#document"));
    assert!(stdout.contains("<!doctype html>"));
    assert!(stdout.contains("<html>"));
    assert!(stdout.contains("<title>"));
    assert!(stdout.contains("\"Nav\""));
}

#[test]
fn prints_computed_styles() {
    let directory = test_dir("cli-styles");
    let path = directory.join("styled.html");
    let contents = "<!doctype html><style>p { color: red; }</style><p>Hello</p>";
    fs::write(&path, contents).expect("write fixture");

    let output = run(&[path.as_os_str()]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("stdout is UTF-8");
    assert!(stdout.contains("stylesheets: 1"));
    assert!(stdout.contains("<p> display: block; color: #ff0000"));
}

#[test]
fn prints_user_agent_styles_without_author_css() {
    let directory = test_dir("cli-default-styles");
    let path = directory.join("plain.html");
    fs::write(&path, "<!doctype html><div><span>text</span></div>").expect("write fixture");

    let output = run(&[path.as_os_str()]);

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("stdout is UTF-8");
    assert!(stdout.contains("stylesheets: 0"));
    assert!(stdout.contains("<div> display: block"));
    assert!(stdout.contains("<span> display: inline"));
}

#[test]
fn prints_layout_tree() {
    let directory = test_dir("cli-layout");
    let path = directory.join("layout.html");
    fs::write(
        &path,
        "<!doctype html><body style=\"margin:0\"><p style=\"margin:0\">Hi</p></body>",
    )
    .expect("write fixture");

    let output = run(&[path.as_os_str()]);

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("stdout is UTF-8");
    assert!(stdout.contains("<html> at (0, 0) size 800x"));
    assert!(stdout.contains("<body> at (0, 0) size 800x"));
    assert!(stdout.contains("<p> at (0, 0) size 800x"));
    assert!(stdout.contains("\"Hi\" at (0, 0) size"));
}

#[test]
fn reports_recoverable_parse_errors() {
    let directory = test_dir("cli-parse-errors");
    let path = directory.join("broken.html");
    fs::write(&path, "<div><span></div>").expect("write fixture");

    let output = run(&[path.as_os_str()]);

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("stdout is UTF-8");
    assert!(!stdout.contains("parse errors: 0"));
    let stderr = String::from_utf8(output.stderr).expect("stderr is UTF-8");
    assert!(stderr.contains("parse error:"));
}

#[test]
fn prints_phase_timings() {
    let directory = test_dir("cli-timings");
    let path = directory.join("page.html");
    let out = directory.join("page.ppm");
    fs::write(&path, "<!doctype html><body><p>Hi</p></body>").expect("write fixture");

    let output = run(&[
        path.as_os_str(),
        std::ffi::OsStr::new("--out"),
        out.as_os_str(),
        std::ffi::OsStr::new("--timings"),
    ]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("stdout is UTF-8");
    assert!(stdout.contains("timings: load "));
    assert!(stdout.contains(", layout "));
    assert!(stdout.contains(", render "));
}

#[test]
fn runs_scripts_before_styling() {
    let directory = test_dir("cli-scripts");
    let path = directory.join("page.html");
    fs::write(
        &path,
        r#"<!doctype html><body>
            <p id="message">before</p>
            <script>
                console.log("from script");
                document.getElementById("message").textContent = "after";
            </script>
        </body>"#,
    )
    .expect("write fixture");

    let output = run(&[path.as_os_str(), std::ffi::OsStr::new("--scripts")]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("stdout is UTF-8");
    assert!(stdout.contains("scripts: 1 (0 failed)"));
    assert!(stdout.contains("from script"));
    assert!(stdout.contains("\"after\""), "{stdout}");
    assert!(!stdout.contains("\"before\""), "{stdout}");
}

#[test]
fn missing_argument_is_a_usage_error() {
    let output = run(&[]);

    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8(output.stderr).expect("stderr is UTF-8");
    assert!(stderr.contains("usage: nav <file.html|url>"));
}

#[test]
fn extra_argument_is_a_usage_error() {
    let directory = test_dir("cli-extra-argument");
    let first = directory.join("first.html");
    let second = directory.join("second.html");

    let output = run(&[first.as_os_str(), second.as_os_str()]);

    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8(output.stderr).expect("stderr is UTF-8");
    assert!(stderr.contains("unexpected argument"));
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

#[test]
fn renders_to_ppm_output() {
    let directory = test_dir("cli-render-ppm");
    let path = directory.join("page.html");
    let out = directory.join("page.ppm");
    fs::write(
        &path,
        "<!doctype html><body style=\"margin:0\"><p style=\"margin:0;color:#000\">Hi</p></body>",
    )
    .expect("write fixture");

    let output = run(&[
        path.as_os_str(),
        std::ffi::OsStr::new("--out"),
        out.as_os_str(),
    ]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("stdout is UTF-8");
    assert!(stdout.contains("rendered 800x600 to"));
    let ppm = fs::read(&out).expect("ppm exists");
    assert!(ppm.starts_with(b"P6\n800 600\n255\n"));
}

#[test]
fn renders_to_png_output() {
    let directory = test_dir("cli-render-png");
    let path = directory.join("page.html");
    let out = directory.join("page.png");
    fs::write(
        &path,
        "<!doctype html><body style=\"margin:0;background:#00ff00\"></body>",
    )
    .expect("write fixture");

    let output = run(&[
        path.as_os_str(),
        std::ffi::OsStr::new("--out"),
        out.as_os_str(),
        std::ffi::OsStr::new("--width"),
        std::ffi::OsStr::new("4"),
        std::ffi::OsStr::new("--height"),
        std::ffi::OsStr::new("3"),
    ]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let png = image::open(&out).expect("png decodes").to_rgba8();
    assert_eq!(png.dimensions(), (4, 3));
    assert_eq!(png.get_pixel(1, 1).0, [0, 255, 0, 255]);
}

#[test]
fn loads_a_page_by_url() {
    // A data: URL keeps the test offline while exercising the URL loader.
    let output = run(&[std::ffi::OsStr::new(
        "data:text/html,<title>Nav</title><p id=hello>Bonjour</p>",
    )]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("stdout is UTF-8");
    assert!(
        stdout.contains("loaded 41 bytes from data:text/html,"),
        "{stdout}"
    );
    assert!(stdout.contains("<p id=\"hello\">"), "{stdout}");
    assert!(stdout.contains("\"Bonjour\""), "{stdout}");
}

#[test]
fn renders_a_horizontal_scroll_container_at_a_requested_offset() {
    let directory = test_dir("cli-horizontal-scroll");
    let path = directory.join("scroll.html");
    let output_path = directory.join("scroll.ppm");
    fs::write(
        &path,
        "<!doctype html><style>.track{display:flex;width:100%;overflow-x:auto}.slide{flex:0 0 100%;height:20px}</style><div class='track'><section class='slide'>one</section><section class='slide'>two</section></div>",
    )
    .expect("write fixture");

    let output = run(&[
        path.as_os_str(),
        std::ffi::OsStr::new("--width"),
        std::ffi::OsStr::new("360"),
        std::ffi::OsStr::new("--scroll-x"),
        std::ffi::OsStr::new(".track=360"),
        std::ffi::OsStr::new("--out"),
        output_path.as_os_str(),
    ]);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let ppm = fs::read(output_path).expect("rendered PPM");
    assert!(ppm.starts_with(b"P6\n360 600\n255\n"));
    let stdout = String::from_utf8(output.stdout).expect("stdout is UTF-8");
    assert!(stdout.contains("rendered 360x600"));
}

#[test]
fn media_queries_use_the_requested_viewport_width() {
    let directory = test_dir("cli-media-viewport");
    let path = directory.join("media.html");
    fs::write(
        &path,
        "<!doctype html><style>@media (min-width: 600px) { p { color: red; } }</style><p>Hello</p>",
    )
    .expect("write fixture");

    let narrow = run(&[
        path.as_os_str(),
        std::ffi::OsStr::new("--width"),
        std::ffi::OsStr::new("400"),
    ]);
    assert!(
        narrow.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&narrow.stderr)
    );
    let narrow_stdout = String::from_utf8(narrow.stdout).expect("stdout is UTF-8");
    assert!(narrow_stdout.contains("<p> display: block; color: #000000"));
    assert!(narrow_stdout.contains("<body> at (8, 16) size 384x"));

    let wide = run(&[
        path.as_os_str(),
        std::ffi::OsStr::new("--width"),
        std::ffi::OsStr::new("900"),
    ]);
    assert!(
        wide.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&wide.stderr)
    );
    let wide_stdout = String::from_utf8(wide.stdout).expect("stdout is UTF-8");
    assert!(wide_stdout.contains("<p> display: block; color: #ff0000"));
    assert!(wide_stdout.contains("<body> at (8, 16) size 884x"));
}

#[test]
fn generated_content_resolves_attributes_and_counters() {
    let directory = test_dir("cli-generated-content");
    let path = directory.join("counters.html");
    fs::write(
        &path,
        "<!doctype html><style>ol { counter-reset: item; } \
         li { counter-increment: item; } \
         li::before { content: counter(item) \". \" attr(data-label); }</style>\
         <ol><li data-label=\"first\">A</li><li data-label=\"second\">B</li></ol>",
    )
    .expect("write fixture");

    let output = run(&[path.as_os_str()]);
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("stdout is UTF-8");
    assert!(stdout.contains("\"1. first\""), "{stdout}");
    assert!(stdout.contains("\"2. second\""), "{stdout}");
}
