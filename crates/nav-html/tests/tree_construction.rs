// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fs;
use std::path::{Path, PathBuf};

use nav_dom::{Document, Node, NodeData, NodeId};
use nav_html::parse;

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
        while i < lines.len() && !lines[i].starts_with('#') {
            data_lines.push(lines[i]);
            i += 1;
        }
        // html5lib-tests: data is lines joined by \n; the trailing newline before #errors is part of format.
        let data = data_lines.join("\n");
        // The format includes one newline between data and the next marker line in representation.
        // Most cases expect the input without an extra trailing newline except when present.
        // Keep as-is; we'll trim one trailing newline that belongs to the file format if original ended with one.
        if !data.is_empty() {
            // keep as parsed
        }

        let mut errors = Vec::new();
        let mut document = String::new();
        let mut script_mode = ScriptMode::Both;
        let mut document_fragment = None;

        while i < lines.len() && lines[i] != "#data" {
            let section = lines[i];
            i += 1;
            match section {
                "#errors" | "#new-errors" => {
                    while i < lines.len() && !lines[i].starts_with('#') {
                        // blank line separates tests
                        if lines[i].is_empty() {
                            // peek ahead: if next is #data or EOF, consume separator
                        }
                        if lines[i].is_empty()
                            && (i + 1 >= lines.len() || lines[i + 1].starts_with('#'))
                        {
                            i += 1;
                            break;
                        }
                        errors.push(lines[i].to_string());
                        i += 1;
                    }
                }
                "#document" => {
                    let mut doc_lines = Vec::new();
                    while i < lines.len() && !lines[i].starts_with('#') {
                        if lines[i].is_empty()
                            && (i + 1 >= lines.len()
                                || lines[i + 1].starts_with('#')
                                || lines[i + 1].is_empty())
                        {
                            i += 1;
                            break;
                        }
                        // Also break on a single blank line followed by #data (common separator)
                        if lines[i].is_empty() {
                            i += 1;
                            break;
                        }
                        doc_lines.push(lines[i]);
                        i += 1;
                    }
                    if !doc_lines.is_empty() {
                        document = doc_lines.join("\n");
                        document.push('\n');
                    }
                }
                "#document-fragment" => {
                    if i < lines.len() && !lines[i].starts_with('#') {
                        document_fragment = Some(lines[i].to_string());
                        i += 1;
                    }
                }
                "#script-on" => script_mode = ScriptMode::ScriptOn,
                "#script-off" => script_mode = ScriptMode::ScriptOff,
                _ => {
                    while i < lines.len() && !lines[i].starts_with('#') {
                        if lines[i].is_empty() {
                            i += 1;
                            break;
                        }
                        i += 1;
                    }
                }
            }
        }

        // In html5lib-tests, the data section's final newline is a separator, not input,
        // except when data is empty? For common cases, strip exactly one trailing newline
        // that was introduced by joining lines up to the marker boundary.
        if data.ends_with('\n') {
            // no-op: keep; actual tests vary. Better keep raw join.
        }

        let _ = errors;
        tests.push(TreeTest {
            data,
            document,
            script_mode,
            document_fragment,
        });
    }
    tests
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
                .map(|a| (a.name().to_string(), a.value().to_string()))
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
        if matches!(test.script_mode, ScriptMode::ScriptOn) {
            skipped += 1;
            continue;
        }

        let parsed = parse(&test.data);
        let actual = dump_document(parsed.document());
        if actual == test.document {
            passed += 1;
        } else {
            failures.push(format!(
                "{} case {index}\nINPUT:\n{:?}\nEXPECTED repr:\n{:?}\nACTUAL repr:\n{:?}\nEXPECTED:\n{}ACTUAL:\n{}",
                path.display(),
                test.data,
                test.document,
                actual,
                test.document,
                actual
            ));
        }
    }

    (passed, skipped, failures)
}

fn vendored_data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/tree-construction")
}

#[test]
fn tree_construction_vendored_smoke() {
    let dir = vendored_data_dir();
    if !dir.exists() {
        // No vendored fixtures; nothing to do.
        return;
    }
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
            .take(20)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        panic!(
            "{} failures (showing up to 20):\n\n{}",
            failures.len(),
            preview
        );
    }
}
