// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Serialization of `application/x-www-form-urlencoded` GET submissions.
//!
//! A form submission is a normal navigation whose URL carries the form's
//! successful controls as a query. Everything here reads the DOM directly so
//! the engine does not need a scripting realm for the common case.

use nav_dom::{Document, Element, NodeData, NodeId};
use nav_net::Url;

/// Returns the form containing `node`, if any.
pub(super) fn owner(document: &Document, node: NodeId) -> Option<NodeId> {
    let mut current = Some(node);
    while let Some(id) = current {
        if element(document, id).is_some_and(|element| element.name().eq_ignore_ascii_case("form"))
        {
            return Some(id);
        }
        current = document.node(id).and_then(|node| node.parent());
    }
    None
}

/// Whether `node` is a control that accepts typed text.
pub(super) fn is_text_control(document: &Document, node: NodeId) -> bool {
    let Some(element) = element(document, node) else {
        return false;
    };
    if element.name().eq_ignore_ascii_case("textarea") {
        return true;
    }
    if !element.name().eq_ignore_ascii_case("input") {
        return false;
    }
    matches!(
        input_type(element).as_str(),
        "text" | "search" | "tel" | "url" | "email" | "password" | "number"
    )
}

/// Whether `node` submits its form when clicked.
pub(super) fn is_submit_control(document: &Document, node: NodeId) -> bool {
    let Some(element) = element(document, node) else {
        return false;
    };
    let kind = input_type(element);
    if element.name().eq_ignore_ascii_case("button") {
        kind.is_empty() || kind == "submit"
    } else {
        element.name().eq_ignore_ascii_case("input") && (kind == "submit" || kind == "image")
    }
}

/// The control's current value, from `value` or from its text content.
pub(super) fn control_value(document: &Document, node: NodeId) -> String {
    if let Some(value) = element(document, node).and_then(|element| element.attribute("value")) {
        return value.to_owned();
    }
    let mut text = String::new();
    text_content(document, node, &mut text);
    text
}

/// Builds the GET navigation for `form`, including `submitter` when it is a
/// successful submit control of that form.
pub(super) fn submission_url(
    document: &Document,
    base_url: &Url,
    form: NodeId,
    submitter: Option<NodeId>,
) -> Option<Url> {
    let form_element = element(document, form)?;
    if !form_element.name().eq_ignore_ascii_case("form") {
        return None;
    }
    let method = form_element
        .attribute("method")
        .unwrap_or("get")
        .trim()
        .to_ascii_lowercase();
    if method != "get" {
        return None;
    }

    let action = form_element.attribute("action").unwrap_or("").trim();
    let mut url = base_url.join(action).ok()?;
    let mut pairs: Vec<(String, String)> = Vec::new();
    collect_controls(document, form, submitter, &mut pairs);
    if pairs.is_empty() {
        url.set_query(None);
    } else {
        url.query_pairs_mut().clear().extend_pairs(
            pairs
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str())),
        );
    }
    Some(url)
}

fn element(document: &Document, node: NodeId) -> Option<&Element> {
    match document.node(node).map(|node| node.data()) {
        Some(NodeData::Element(element)) => Some(element),
        _ => None,
    }
}

/// Lowercased `type` of an input or button; the HTML default is empty for a
/// button and `text` for an input.
fn input_type(element: &Element) -> String {
    let default = if element.name().eq_ignore_ascii_case("input") {
        "text"
    } else {
        ""
    };
    element
        .attribute("type")
        .unwrap_or(default)
        .trim()
        .to_ascii_lowercase()
}

fn collect_controls(
    document: &Document,
    parent: NodeId,
    submitter: Option<NodeId>,
    pairs: &mut Vec<(String, String)>,
) {
    for child in document.children(parent) {
        let Some(element) = element(document, child) else {
            continue;
        };
        // Nested forms belong to themselves, and a disabled fieldset
        // disables every control it contains.
        if element.name().eq_ignore_ascii_case("form")
            || (element.name().eq_ignore_ascii_case("fieldset")
                && element.attribute("disabled").is_some())
        {
            continue;
        }
        if element.attribute("disabled").is_none()
            && let Some((name, values)) = control_values(document, child, element, submitter)
        {
            for value in values {
                pairs.push((name.clone(), value));
            }
        }
        collect_controls(document, child, submitter, pairs);
    }
}

/// The name and values contributed by one successful control.
fn control_values(
    document: &Document,
    node: NodeId,
    element: &Element,
    submitter: Option<NodeId>,
) -> Option<(String, Vec<String>)> {
    let name = element.attribute("name").filter(|name| !name.is_empty())?;
    let values = if element.name().eq_ignore_ascii_case("input") {
        let kind = input_type(element);
        if kind == "submit" || kind == "image" {
            if submitter != Some(node) {
                return None;
            }
            vec![element.attribute("value").unwrap_or("").to_owned()]
        } else if kind == "checkbox" || kind == "radio" {
            element.attribute("checked")?;
            vec![element.attribute("value").unwrap_or("on").to_owned()]
        } else if kind == "button" || kind == "reset" {
            if submitter != Some(node) {
                return None;
            }
            vec![element.attribute("value").unwrap_or("").to_owned()]
        } else {
            // Text-like inputs, hidden inputs and unknown types keep their
            // value; file inputs are never serialized without a selected file.
            if kind == "file" {
                return None;
            }
            vec![element.attribute("value").unwrap_or("").to_owned()]
        }
    } else if element.name().eq_ignore_ascii_case("button") {
        let kind = input_type(element);
        if kind.is_empty() || kind == "submit" {
            if submitter != Some(node) {
                return None;
            }
            vec![element.attribute("value").unwrap_or("").to_owned()]
        } else {
            return None;
        }
    } else if element.name().eq_ignore_ascii_case("textarea") {
        vec![control_value(document, node)]
    } else if element.name().eq_ignore_ascii_case("select") {
        select_values(document, node)
    } else {
        return None;
    };
    Some((name.to_owned(), values))
}

/// Returns the values of the selected options. When none is marked `selected`,
/// a single-line select submits its first option.
fn select_values(document: &Document, select: NodeId) -> Vec<String> {
    let mut options = Vec::new();
    collect_options(document, select, &mut options);
    let selected: Vec<NodeId> = options
        .iter()
        .copied()
        .filter(|option| {
            element(document, *option).is_some_and(|element| {
                element.attribute("disabled").is_none() && element.attribute("selected").is_some()
            })
        })
        .collect();
    let chosen = if selected.is_empty() {
        options.first().into_iter().copied().collect::<Vec<_>>()
    } else {
        selected
    };
    chosen
        .into_iter()
        .map(|option| {
            let Some(element) = element(document, option) else {
                return String::new();
            };
            if let Some(value) = element.attribute("value") {
                return value.to_owned();
            }
            let mut text = String::new();
            text_content(document, option, &mut text);
            text
        })
        .collect()
}

fn collect_options(document: &Document, parent: NodeId, options: &mut Vec<NodeId>) {
    for child in document.children(parent) {
        if let Some(element) = element(document, child) {
            if element.name().eq_ignore_ascii_case("option") {
                options.push(child);
            } else if !element.name().eq_ignore_ascii_case("select") {
                collect_options(document, child, options);
            }
        }
    }
}

fn text_content(document: &Document, node: NodeId, text: &mut String) {
    for child in document.children(node) {
        match document.node(child).map(|node| node.data()) {
            Some(NodeData::Text(value)) => text.push_str(value),
            Some(NodeData::Element(_)) => text_content(document, child, text),
            _ => {}
        }
    }
}
