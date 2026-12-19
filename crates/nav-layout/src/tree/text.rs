// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_css::{TextTransform, WhiteSpace};
use nav_dom::{Document, Element, HTML_NAMESPACE, NodeData, NodeId};

use super::FormControl;

pub(super) fn is_collapsible_space(ch: char) -> bool {
    ch.is_whitespace() && ch != '\u{a0}' && ch != '\u{202f}'
}

/// Normalizes text for layout according to white-space mode.
pub(super) fn normalize_text(text: &str, white_space: WhiteSpace) -> String {
    let preserve_newlines = matches!(
        white_space,
        WhiteSpace::Pre | WhiteSpace::PreWrap | WhiteSpace::PreLine
    );
    let preserve_spaces = matches!(white_space, WhiteSpace::Pre | WhiteSpace::PreWrap);
    let mut normalized = String::new();
    let mut in_space = false;
    for ch in text.chars() {
        if preserve_newlines && ch == '\n' {
            // Trim a collapsible space immediately before a preserved newline in pre-line.
            if !preserve_spaces && in_space && normalized.ends_with(' ') {
                normalized.pop();
            }
            in_space = false;
            normalized.push('\n');
            continue;
        }
        let collapsible = is_collapsible_space(ch);
        if collapsible && !preserve_spaces {
            if !in_space {
                normalized.push(' ');
                in_space = true;
            }
        } else {
            normalized.push(if preserve_spaces && ch == '\t' {
                ' '
            } else {
                ch
            });
            in_space = false;
        }
    }
    normalized
}

/// Applies the CSS `text-transform` value to a text run.
pub(super) fn transform_text(text: &str, transform: TextTransform) -> String {
    match transform {
        TextTransform::None => text.to_owned(),
        TextTransform::Uppercase => text.to_uppercase(),
        TextTransform::Lowercase => text.to_lowercase(),
        TextTransform::Capitalize => {
            let mut transformed = String::with_capacity(text.len());
            let mut at_word_start = true;
            for ch in text.chars() {
                if at_word_start {
                    transformed.extend(ch.to_uppercase());
                    at_word_start = false;
                } else {
                    transformed.push(ch);
                }
                if is_collapsible_space(ch) {
                    at_word_start = true;
                }
            }
            transformed
        }
    }
}

pub(super) fn tokenize_text(
    text: &str,
    preserve_spaces: bool,
    preserve_newlines: bool,
) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut current_kind: Option<u8> = None; // 0=space,1=word,2=newline
    for ch in text.chars() {
        let kind = if preserve_newlines && ch == '\n' {
            2
        } else if is_collapsible_space(ch) {
            0
        } else {
            1
        };
        if preserve_newlines && kind == 2 {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            tokens.push("\n".to_owned());
            current_kind = None;
            continue;
        }
        let same = match current_kind {
            Some(k) if k == kind => true,
            Some(_) => false,
            None => false,
        };
        if same {
            current.push(ch);
        } else {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            current.push(ch);
            current_kind = Some(kind);
        }
        let _ = preserve_spaces;
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// Returns whether `node` is an HTML `<br>` element.
pub(super) fn form_control_for(document: &Document, node: NodeId) -> Option<FormControl> {
    let Some(NodeData::Element(element)) = document.node(node).map(|node| node.data()) else {
        return None;
    };
    if !element.name().eq_ignore_ascii_case("input") {
        return None;
    }
    let kind = element
        .attribute("type")
        .unwrap_or("text")
        .trim()
        .to_ascii_lowercase();
    match kind.as_str() {
        "checkbox" => Some(FormControl::Checkbox {
            checked: element.attribute("checked").is_some(),
        }),
        "radio" => Some(FormControl::Radio {
            checked: element.attribute("checked").is_some(),
        }),
        _ => None,
    }
}

pub(super) fn is_line_break(document: &Document, node: NodeId) -> bool {
    matches!(
        document.node(node).map(|node| node.data()),
        Some(NodeData::Element(element))
            if element.namespace() == HTML_NAMESPACE && element.name().eq_ignore_ascii_case("br")
    )
}

pub(super) fn document_root_element(document: &Document) -> Option<NodeId> {
    for child in document.children(document.root()) {
        if matches!(
            document.node(child).map(|node| node.data()),
            Some(NodeData::Element(_))
        ) {
            return Some(child);
        }
    }
    None
}

pub(super) fn find_body_element(document: &Document, parent: NodeId) -> Option<NodeId> {
    for child in document.children(parent) {
        let Some(node) = document.node(child) else {
            continue;
        };
        if matches!(node.data(), NodeData::Element(element) if element.name() == "body") {
            return Some(child);
        }
        if let Some(body) = find_body_element(document, child) {
            return Some(body);
        }
    }
    None
}
