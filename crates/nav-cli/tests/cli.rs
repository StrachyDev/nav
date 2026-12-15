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

/// With the `scripts` feature, the page's scripts see the viewport of
/// `--width` and `--height`, one CSS pixel per pixel, at the top.
#[cfg(feature = "scripts")]
#[test]
fn scripts_see_the_requested_viewport() {
    let directory = test_dir("cli-viewport");
    let path = directory.join("page.html");
    fs::write(
        &path,
        "<!doctype html><script>console.log(innerWidth, innerHeight, devicePixelRatio, scrollX, scrollY)</script>",
    )
    .expect("write fixture");

    let output = run(&[
        path.as_os_str(),
        "--width".as_ref(),
        "640".as_ref(),
        "--height".as_ref(),
        "480".as_ref(),
    ]);

    assert!(output.status.success());
    let stderr = String::from_utf8(output.stderr).expect("stderr is UTF-8");
    assert_eq!(stderr, "640 480 1 0 0\n");
}

/// With the `scripts` feature, `--script-report` writes what became of
/// each script: one that runs, one the engine refuses, one that throws,
/// an external one, a module it skips; the default output is unchanged.
#[cfg(feature = "scripts")]
#[test]
fn reports_what_became_of_each_script() {
    let directory = test_dir("cli-script-report");
    let path = directory.join("page.html");
    let report = directory.join("report.tsv");
    fs::write(directory.join("app.js"), "var fromApp = 1;").expect("write script");
    let html = "<!doctype html><title>Report</title><script>var ok = 1;</script>\
                <script>new ArrayBuffer(8);</script><script>null.x;</script>\
                <script src=app.js></script><script type=module>1</script>";
    fs::write(&path, html).expect("write fixture");

    let output = run(&[
        path.as_os_str(),
        "--script-report".as_ref(),
        report.as_os_str(),
    ]);

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("stdout is UTF-8");
    assert!(stdout.contains("<title>"), "{stdout}");
    let stderr = String::from_utf8(output.stderr).expect("stderr is UTF-8");
    assert_eq!(
        stderr,
        "nav-js: Unsupported: the global `ArrayBuffer` is not supported yet\n\
         Uncaught TypeError: Cannot read properties of null (reading 'x')\n\
         nav-js: script skipped: module scripts are not supported yet\n"
    );
    let report = fs::read_to_string(&report).expect("a report");
    let lines: Vec<Vec<&str>> = report
        .lines()
        .map(|line| line.split('\t').collect())
        .collect();
    assert_eq!(lines[0], ["# nav script report 1"]);
    // Backslashes, in a Windows path, are escaped.
    let target = path.to_str().expect("a UTF-8 path").replace('\\', "\\\\");
    assert_eq!(lines[1], ["target", target.as_str()]);
    // Every record has nine fields; the milliseconds, the sixth, vary.
    let records: Vec<String> = lines
        .iter()
        .filter(|fields| matches!(fields[0], "script" | "event" | "timers" | "setup"))
        .map(|fields| {
            assert_eq!(fields.len(), 9, "{fields:?}");
            let name = fields[2].rsplit('/').next().unwrap_or_default();
            [
                fields[0], fields[1], name, fields[3], fields[4], fields[6], fields[8],
            ]
            .join("|")
        })
        .collect();
    assert_eq!(
        records,
        [
            "script|0||11|started||",
            "script|0||11|ran||",
            "script|1||19|started||",
            "script|1||19|failed|Unsupported|the global `ArrayBuffer` is not supported yet",
            "script|2||7|started||",
            "script|2||7|failed|Uncaught|TypeError: Cannot read properties of null (reading 'x')",
            "script|3|app.js|16|started||",
            "script|3|app.js|16|ran||",
            "script|4|||not-run|module|",
            "event||DOMContentLoaded||started||",
            "event||DOMContentLoaded||ran||",
            "event||load||started||",
            "event||load||ran||",
            "timers||||started||",
            "timers||||ran||",
        ]
    );
    let page = &lines[lines.len() - 2];
    assert_eq!(page[0], "page");
    assert!(page[1].starts_with("file://") && page[1].ends_with("/page.html"));
    assert_eq!(page[2..], ["200", &html.len().to_string(), "Report"]);
    assert_eq!(lines[lines.len() - 1][0], "end");
}

/// Without the `scripts` feature, nav cannot report on scripts.
#[cfg(not(feature = "scripts"))]
#[test]
fn script_report_needs_the_scripts_feature() {
    let output = run(&[
        std::ffi::OsStr::new("page.html"),
        "--script-report".as_ref(),
        "report.tsv".as_ref(),
    ]);
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8(output.stderr).expect("stderr is UTF-8");
    assert!(stderr.contains("--script-report needs nav built with the `scripts` feature"));
}

/// With the `scripts` feature, `nav-corpus` loads each site of a list in
/// its own `nav`, and sums up the reports.
#[cfg(feature = "scripts")]
#[test]
fn corpus_runs_each_site_and_sums_up() {
    let directory = test_dir("cli-corpus");
    let out = directory.join("out");
    let _ = fs::remove_dir_all(&out);
    let good = directory.join("good.html");
    let refused = directory.join("refused.html");
    fs::write(
        &good,
        "<!doctype html><title>Good</title><script>var a = 1;</script>",
    )
    .expect("write fixture");
    fs::write(
        &refused,
        "<!doctype html><title>Refused</title><script>new ArrayBuffer(8);</script>\
         <script>notDeclared();</script><script type=application/ld+json>{}</script>",
    )
    .expect("write fixture");
    let url = |path: &Path| {
        let path = path.to_str().expect("a UTF-8 path").replace('\\', "/");
        format!("file:///{}", path.trim_start_matches('/'))
    };
    let sites = directory.join("sites.txt");
    fs::write(
        &sites,
        format!("# a list\n{}\n\n{}\n", url(&good), url(&refused)),
    )
    .expect("write list");

    let output = Command::new(env!("CARGO_BIN_EXE_nav-corpus"))
        .arg("run")
        .arg(&sites)
        .arg(&out)
        .args(["--jobs", "2", "--timeout", "60", "--label", "test"])
        .arg("--nav")
        .arg(env!("CARGO_BIN_EXE_nav"))
        .output()
        .expect("run nav-corpus");

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let summary = fs::read_to_string(out.join("summary.md")).expect("a summary");
    assert!(
        summary.contains("| mesurés (rapport complet) | 2 |"),
        "{summary}"
    );
    assert!(
        summary.contains("tous les scripts vont au bout : **1 sur 2**"),
        "{summary}"
    );
    assert!(
        summary.contains("| 1 | the global `ArrayBuffer` is not supported yet | 1 | 1 | 0 |"),
        "{summary}"
    );
    assert!(
        summary.contains("| 1 | `ReferenceError: … is not defined` | 1 | 1 | 0 | 0 |"),
        "{summary}"
    );
    assert!(
        summary.contains("| `application/ld+json` | 1 | 1 |"),
        "{summary}"
    );
    assert!(out.join("reports").join("001.tsv").exists());
    // The summary can be written again from the reports.
    fs::remove_file(out.join("summary.md")).expect("remove the summary");
    let output = Command::new(env!("CARGO_BIN_EXE_nav-corpus"))
        .arg("summarize")
        .arg(&out)
        .output()
        .expect("run nav-corpus");
    assert!(output.status.success());
    assert_eq!(
        fs::read_to_string(out.join("summary.md")).expect("a summary"),
        summary
    );
}

/// With the `scripts` feature, the page is visible, and the browser is
/// what it says it is: a file is read offline.
#[cfg(feature = "scripts")]
#[test]
fn scripts_see_a_visible_page_and_the_browser() {
    let directory = test_dir("cli-navigator");
    let path = directory.join("page.html");
    fs::write(
        &path,
        "<!doctype html><script>console.log(document.visibilityState, document.hidden, navigator.userAgent.startsWith('Mozilla/5.0 (compatible; Nav/'), navigator.onLine, navigator.cookieEnabled)</script>",
    )
    .expect("write fixture");

    let output = run(&[path.as_os_str()]);

    assert!(output.status.success());
    let stderr = String::from_utf8(output.stderr).expect("stderr is UTF-8");
    assert_eq!(stderr, "visible false true false false\n");
}
