// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fs;
use std::path::{Path, PathBuf};

use nav_dom::{Attribute, Document, Node, NodeData, NodeId};
use nav_html::{ParseOptions, parse_with_options};

#[derive(Clone, Debug)]
struct TreeTest {
    data: String,
    document: String,
    script_mode: ScriptMode,
    document_fragment: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScriptMode {
    Both,
    ScriptOn,
    ScriptOff,
}

/// Returns whether `line` is one of the section markers defined by the format.
///
/// Test data and expected trees may start with `#`, so only exact marker lines
/// separate sections.
fn is_marker(line: &str) -> bool {
    matches!(
        line,
        "#data"
            | "#errors"
            | "#new-errors"
            | "#document-fragment"
            | "#document"
            | "#script-on"
            | "#script-off"
    )
}

fn parse_dat(input: &str) -> Vec<TreeTest> {
    let mut tests = Vec::new();
    let lines: Vec<&str> = input.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        while i < lines.len() && lines[i].trim().is_empty() {
            i += 1;
        }
        if i >= lines.len() {
            break;
        }
        if lines[i] != "#data" {
            i += 1;
            continue;
        }
        i += 1;

        let mut data_lines = Vec::new();
        while i < lines.len() && !is_marker(lines[i]) {
            data_lines.push(lines[i]);
            i += 1;
        }
        // Joining the lines drops the final newline, which the format excludes
        // from the input. Inner newlines are preserved.
        let data = data_lines.join("\n");

        let mut document = String::new();
        let mut script_mode = ScriptMode::Both;
        let mut document_fragment = None;

        while i < lines.len() && lines[i] != "#data" {
            let section = lines[i];
            i += 1;
            match section {
                "#errors" | "#new-errors" => {
                    // Error lists are not checked; skip them up to the next marker.
                    while i < lines.len() && !is_marker(lines[i]) && !lines[i].is_empty() {
                        i += 1;
                    }
                }
                "#document" => {
                    let mut doc_lines = Vec::new();
                    while i < lines.len() && !is_marker(lines[i]) {
                        doc_lines.push(lines[i]);
                        i += 1;
                    }
                    // The blank line before the next test is a separator, not
                    // part of the expected tree.
                    while doc_lines.last().is_some_and(|line| line.is_empty()) {
                        doc_lines.pop();
                    }
                    if !doc_lines.is_empty() {
                        document = doc_lines.join("\n");
                        document.push('\n');
                    }
                }
                "#document-fragment" => {
                    if i < lines.len() && !is_marker(lines[i]) {
                        document_fragment = Some(lines[i].to_string());
                        i += 1;
                    }
                }
                "#script-on" => script_mode = ScriptMode::ScriptOn,
                "#script-off" => script_mode = ScriptMode::ScriptOff,
                _ => {}
            }
        }

        tests.push(TreeTest {
            data,
            document,
            script_mode,
            document_fragment,
        });
    }
    tests
}

fn attribute_name(attribute: &Attribute) -> String {
    let prefix = match attribute.namespace() {
        "http://www.w3.org/1999/xlink" => "xlink ",
        "http://www.w3.org/XML/1998/namespace" => "xml ",
        "http://www.w3.org/2000/xmlns/" => "xmlns ",
        _ => "",
    };
    format!("{prefix}{}", attribute.name())
}

fn dump_document(document: &Document) -> String {
    let mut out = String::new();
    for child in document.children(document.root()) {
        dump_node(document, child, 0, &mut out);
    }
    out
}

fn dump_node(document: &Document, node: NodeId, depth: usize, out: &mut String) {
    let Some(node_data) = document.node(node).map(Node::data) else {
        return;
    };
    let indent = "| ".to_string() + &"  ".repeat(depth);
    match node_data {
        NodeData::Document => {
            for child in document.children(node) {
                dump_node(document, child, depth, out);
            }
        }
        NodeData::Doctype(doctype) => {
            out.push_str(&indent);
            out.push_str("<!DOCTYPE ");
            out.push_str(doctype.name());
            let public = doctype.public_id();
            let system = doctype.system_id();
            if !public.is_empty() || !system.is_empty() {
                out.push_str(&format!(" \"{}\" \"{}\"", public, system));
            }
            out.push_str(">\n");
        }
        NodeData::Element(element) => {
            out.push_str(&indent);
            out.push('<');
            match element.namespace() {
                "http://www.w3.org/1998/Math/MathML" => {
                    out.push_str("math ");
                    out.push_str(element.name());
                }
                "http://www.w3.org/2000/svg" => {
                    out.push_str("svg ");
                    out.push_str(element.name());
                }
                _ => out.push_str(element.name()),
            }
            out.push_str(">\n");

            let mut attrs: Vec<_> = element
                .attributes()
                .iter()
                .map(|a| (attribute_name(a), a.value().to_string()))
                .collect();
            attrs.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
            for (name, value) in attrs {
                out.push_str(&indent);
                out.push_str("  ");
                out.push_str(&name);
                out.push_str("=\"");
                out.push_str(&value);
                out.push_str("\"\n");
            }

            if element.name() == "template" && element.namespace() == nav_dom::HTML_NAMESPACE {
                out.push_str(&indent);
                out.push_str("  content\n");
                for child in document.children(node) {
                    dump_node(document, child, depth + 2, out);
                }
            } else {
                for child in document.children(node) {
                    dump_node(document, child, depth + 1, out);
                }
            }
        }
        NodeData::Text(text) => {
            out.push_str(&indent);
            out.push('"');
            out.push_str(text);
            out.push_str("\"\n");
        }
        NodeData::Comment(text) => {
            out.push_str(&indent);
            out.push_str("<!-- ");
            out.push_str(text);
            out.push_str(" -->\n");
        }
    }
}

fn run_dat_file(path: &Path) -> (usize, usize, Vec<String>) {
    let input = fs::read_to_string(path).expect("read .dat file");
    let tests = parse_dat(&input);
    let mut passed = 0;
    let mut skipped = 0;
    let mut failures = Vec::new();

    for (index, test) in tests.iter().enumerate() {
        if test.document_fragment.is_some() {
            skipped += 1;
            continue;
        }

        let modes: &[bool] = match test.script_mode {
            ScriptMode::Both => &[false, true],
            ScriptMode::ScriptOff => &[false],
            ScriptMode::ScriptOn => &[true],
        };

        for &scripting_enabled in modes {
            let parsed = parse_with_options(&test.data, ParseOptions { scripting_enabled });
            let actual = dump_document(parsed.document());
            if actual == test.document {
                passed += 1;
            } else {
                failures.push(format!(
                    "{} case {index} (scripting: {scripting_enabled})\nINPUT:\n{:?}\nEXPECTED repr:\n{:?}\nACTUAL repr:\n{:?}\nEXPECTED:\n{}ACTUAL:\n{}",
                    path.display(),
                    test.data,
                    test.document,
                    actual,
                    test.document,
                    actual
                ));
            }
        }
    }

    (passed, skipped, failures)
}

fn vendored_data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/tree-construction")
}

#[test]
fn tree_construction_vendored_corpus() {
    let dir = vendored_data_dir();
    assert!(
        dir.exists(),
        "vendored tree-construction corpus is missing: {}",
        dir.display()
    );
    let mut files: Vec<_> = fs::read_dir(&dir)
        .expect("read vendored data dir")
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|ext| ext == "dat"))
        .collect();
    files.sort();

    let mut total_passed = 0;
    let mut total_skipped = 0;
    let mut failures = Vec::new();
    for file in files {
        let (passed, skipped, mut file_failures) = run_dat_file(&file);
        total_passed += passed;
        total_skipped += skipped;
        failures.append(&mut file_failures);
    }

    eprintln!(
        "tree-construction vendored: passed={total_passed} skipped={total_skipped} failures={}",
        failures.len()
    );
    if !failures.is_empty() {
        panic!("{} failures:\n\n{}", failures.len(), failures.join("\n"));
    }
}

#[test]
fn tree_construction_external_corpus() {
    let Some(dir) = std::env::var_os("HTML5LIB_TREE_CONSTRUCTION_DIR") else {
        eprintln!("HTML5LIB_TREE_CONSTRUCTION_DIR not set; skipping external corpus");
        return;
    };
    let dir = PathBuf::from(dir);
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|ext| ext == "dat"))
        .collect();
    files.sort();

    let mut total_passed = 0;
    let mut total_skipped = 0;
    let mut failures = Vec::new();
    for file in files {
        let (passed, skipped, mut file_failures) = run_dat_file(&file);
        eprintln!(
            "{}: passed={passed} skipped={skipped} failures={}",
            file.display(),
            file_failures.len()
        );
        total_passed += passed;
        total_skipped += skipped;
        failures.append(&mut file_failures);
    }

    eprintln!(
        "tree-construction external: passed={total_passed} skipped={total_skipped} failures={}",
        failures.len()
    );
    if !failures.is_empty() {
        // Print a summary; full corpus can be large.
        let preview = failures
            .iter()
            .take(100)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        panic!(
            "{} failures (showing up to 100):\n\n{}",
            failures.len(),
            preview
        );
    }
}
