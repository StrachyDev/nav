// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Serialization of HTML form submissions.
//!
//! A GET submission is a normal navigation whose URL carries the form's
//! successful controls as a query; a POST submission carries them in a
//! request body. Everything here reads the DOM directly so the engine does
//! not need a scripting realm for the common case.

use nav_dom::{Document, Element, NodeData, NodeId};
use nav_net::{Method, Url};

/// A form submission ready for a browser to perform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormSubmission {
    /// The final navigation target, with the query for GET submissions.
    pub url: Url,
    /// GET or POST.
    pub method: Method,
    /// The body's media type, when there is a body.
    pub content_type: Option<String>,
    /// Encoded successful controls, empty for GET.
    pub body: Vec<u8>,
}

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

/// Whether `node` is a checkbox or radio button.
pub(super) fn is_checkable_control(document: &Document, node: NodeId) -> bool {
    let Some(element) = element(document, node) else {
        return false;
    };
    element.name().eq_ignore_ascii_case("input")
        && matches!(input_type(element).as_str(), "checkbox" | "radio")
}

/// Toggles a checkbox or radio button in place. Radio buttons clear other
/// buttons with the same name in the same form (or document when ownerless).
pub(super) fn toggle_checkable(document: &mut Document, node: NodeId) -> bool {
    let Some(element) = element_ref(document, node) else {
        return false;
    };
    if !element.name().eq_ignore_ascii_case("input") || element.attribute("disabled").is_some() {
        return false;
    }
    if is_disabled_by_fieldset(document, node) {
        return false;
    }
    let kind = input_type(element);
    match kind.as_str() {
        "checkbox" => {
            let checked = element.attribute("checked").is_some();
            if checked {
                let _ = document.remove_attribute(node, "checked");
            } else {
                let _ = document.set_attribute(node, "checked", "");
            }
            true
        }
        "radio" => {
            if element.attribute("checked").is_some() {
                return true;
            }
            let name = element.attribute("name").unwrap_or("").to_owned();
            let owner = owner(document, node);
            let group: Vec<NodeId> = radio_group(document, document.root(), owner, &name);
            for other in group {
                let _ = document.remove_attribute(other, "checked");
            }
            let _ = document.set_attribute(node, "checked", "");
            true
        }
        _ => false,
    }
}

fn is_disabled_by_fieldset(document: &Document, node: NodeId) -> bool {
    let mut current = document.node(node).and_then(|node| node.parent());
    while let Some(id) = current {
        if let Some(element) = element_ref(document, id) {
            if element.name().eq_ignore_ascii_case("fieldset")
                && element.attribute("disabled").is_some()
            {
                return true;
            }
            if element.name().eq_ignore_ascii_case("form") {
                break;
            }
        }
        current = document.node(id).and_then(|node| node.parent());
    }
    false
}

fn radio_group(
    document: &Document,
    parent: NodeId,
    owner_form: Option<NodeId>,
    name: &str,
) -> Vec<NodeId> {
    let mut out = Vec::new();
    collect_radio_group(document, parent, owner_form, name, &mut out);
    out
}

fn collect_radio_group(
    document: &Document,
    parent: NodeId,
    owner_form: Option<NodeId>,
    name: &str,
    out: &mut Vec<NodeId>,
) {
    for child in document.children(parent) {
        let Some(element) = element_ref(document, child) else {
            continue;
        };
        if element.name().eq_ignore_ascii_case("input")
            && input_type(element) == "radio"
            && element.attribute("disabled").is_none()
            && !is_disabled_by_fieldset(document, child)
            && element.attribute("name").unwrap_or("") == name
            && owner(document, child) == owner_form
        {
            out.push(child);
        }
        collect_radio_group(document, child, owner_form, name, out);
    }
}

fn element_ref(document: &Document, node: NodeId) -> Option<&Element> {
    match document.node(node).map(|node| node.data()) {
        Some(NodeData::Element(element)) => Some(element),
        _ => None,
    }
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

/// Builds the submission for `form`, including `submitter` when it is one of
/// the form's successful submit controls.
pub(super) fn submission(
    document: &Document,
    base_url: &Url,
    form: NodeId,
    submitter: Option<NodeId>,
) -> Option<FormSubmission> {
    let form_element = element(document, form)?;
    if !form_element.name().eq_ignore_ascii_case("form") {
        return None;
    }

    // A submit control may override the form's method, encoding and action.
    let overrides = submitter
        .filter(|node| owner(document, *node) == Some(form))
        .and_then(|node| element(document, node));
    let method = match form_attribute(overrides, form_element, "formmethod", "method")
        .to_ascii_lowercase()
        .as_str()
    {
        "post" => Method::Post,
        _ => Method::Get,
    };
    let enctype = form_attribute(overrides, form_element, "formenctype", "enctype")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    let mut url = base_url
        .join(form_attribute(
            overrides,
            form_element,
            "formaction",
            "action",
        ))
        .ok()?;
    let mut pairs: Vec<(String, String)> = Vec::new();
    collect_controls(document, form, submitter, &mut pairs);

    let (body, content_type) = match method {
        Method::Get => {
            if pairs.is_empty() {
                url.set_query(None);
            } else {
                url.query_pairs_mut().clear().extend_pairs(
                    pairs
                        .iter()
                        .map(|(name, value)| (name.as_str(), value.as_str())),
                );
            }
            (Vec::new(), None)
        }
        Method::Post => match enctype.as_str() {
            "text/plain" => (plain_body(&pairs), Some("text/plain".to_owned())),
            "multipart/form-data" => (
                multipart_body(&pairs),
                Some(format!(
                    "multipart/form-data; boundary={MULTIPART_BOUNDARY}"
                )),
            ),
            _ => (
                urlencoded_body(&pairs).into_bytes(),
                Some("application/x-www-form-urlencoded".to_owned()),
            ),
        },
    };

    Some(FormSubmission {
        url,
        method,
        content_type,
        body,
    })
}

/// Reads a form attribute, preferring the submit control's override.
fn form_attribute<'a>(
    overrides: Option<&'a Element>,
    form: &'a Element,
    override_name: &str,
    name: &str,
) -> &'a str {
    overrides
        .and_then(|control| control.attribute(override_name))
        .or_else(|| form.attribute(name))
        .unwrap_or("")
        .trim()
}

const MULTIPART_BOUNDARY: &str = "----NavFormBoundary7MA4YWxk";

fn urlencoded_body(pairs: &[(String, String)]) -> String {
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    serializer.extend_pairs(
        pairs
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str())),
    );
    serializer.finish()
}

/// `text/plain` keeps names and values verbatim, separated by CRLF.
fn plain_body(pairs: &[(String, String)]) -> Vec<u8> {
    let mut body = String::new();
    for (name, value) in pairs {
        body.push_str(name);
        body.push('=');
        body.push_str(value);
        body.push_str("\r\n");
    }
    body.into_bytes()
}

fn multipart_body(pairs: &[(String, String)]) -> Vec<u8> {
    let mut body = String::new();
    for (name, value) in pairs {
        body.push_str("--");
        body.push_str(MULTIPART_BOUNDARY);
        body.push_str("\r\nContent-Disposition: form-data; name=\"");
        body.push_str(&name.replace('\\', "\\\\").replace('"', "\\\""));
        body.push_str("\"\r\n\r\n");
        body.push_str(value);
        body.push_str("\r\n");
    }
    body.push_str("--");
    body.push_str(MULTIPART_BOUNDARY);
    body.push_str("--\r\n");
    body.into_bytes()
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
