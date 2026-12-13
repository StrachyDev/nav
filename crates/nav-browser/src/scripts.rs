// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which scripts a document has, and running them in order.

use nav_dom::{Document, HTML_NAMESPACE, NodeData, NodeId};
use nav_js::{Error, Limits};
use nav_net::{Fetcher, Url, decode_text};

/// What failed for one script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptError {
    /// The script's place among the document's `<script>` elements, from 0.
    pub index: usize,
    /// The URL of an external script, when it had one.
    pub url: Option<String>,
    /// A fetch failure or a JavaScript error, with its position when the
    /// compiler knows one.
    pub message: String,
}

/// The document after its scripts ran, and what they printed or failed to do.
pub(crate) struct ScriptOutput {
    /// The live realm, kept so timers and events can still run; `None` when
    /// the document had no script to run.
    pub realm: Option<nav_dom_js::Page>,
    /// A snapshot of the document the scripts left, for styling.
    pub document: Document,
    pub count: usize,
    pub console: Vec<String>,
    pub errors: Vec<ScriptError>,
}

/// The source of one script, or why it cannot run.
enum ScriptSource {
    Inline(String),
    External(Url),
    /// A script the browser would run but this slice cannot, such as a
    /// module.
    Unsupported(String),
}

struct Script {
    /// Its place among the document's `<script>` elements.
    index: usize,
    source: ScriptSource,
}

/// Collects the document's scripts, runs them in document order on one
/// realm, and keeps that realm alive so timers and events can run later.
pub(crate) fn run(
    document: Document,
    document_url: &Url,
    fetcher: &Fetcher,
    limits: Limits,
    reference: bool,
) -> Result<ScriptOutput, Error> {
    let (scripts, count) = collect(&document, document_url);
    if scripts.is_empty() {
        return Ok(ScriptOutput {
            realm: None,
            document,
            count,
            console: Vec::new(),
            errors: Vec::new(),
        });
    }

    let mut page = nav_dom_js::Page::from_document(document, limits, reference)?;
    let mut console = Vec::new();
    let mut errors = Vec::new();
    for script in scripts {
        let (source, url) = match script.source {
            ScriptSource::Inline(source) => (source, None),
            ScriptSource::External(url) => match load(fetcher, &url) {
                Ok(source) => (source, Some(url.to_string())),
                Err(message) => {
                    errors.push(ScriptError {
                        index: script.index,
                        url: Some(url.to_string()),
                        message,
                    });
                    continue;
                }
            },
            ScriptSource::Unsupported(message) => {
                errors.push(ScriptError {
                    index: script.index,
                    url: None,
                    message,
                });
                continue;
            }
        };
        let (result, printed) = page.run_script(&source);
        console.extend(printed);
        if let Err(error) = result {
            errors.push(ScriptError {
                index: script.index,
                url,
                message: error.to_string(),
            });
        }
    }

    let document = page.copy_document()?;
    Ok(ScriptOutput {
        realm: Some(page),
        document,
        count,
        console,
        errors,
    })
}

/// Returns the scripts that can run, in document order, and the number of
/// `<script>` elements the document has.
fn collect(document: &Document, document_url: &Url) -> (Vec<Script>, usize) {
    let base = base_url(document, document_url);
    let mut scripts = Vec::new();
    let mut count = 0;
    let mut stack = vec![document.root()];
    while let Some(node) = stack.pop() {
        let element = match document.node(node).map(nav_dom::Node::data) {
            Some(NodeData::Element(element))
                if element.namespace() == HTML_NAMESPACE
                    && element.name().eq_ignore_ascii_case("script") =>
            {
                Some(element)
            }
            _ => None,
        };
        if let Some(element) = element {
            let index = count;
            count += 1;
            if let Some(source) = script_source(document, node, element, &base, document_url) {
                scripts.push(Script { index, source });
            }
        }
        let mut children: Vec<NodeId> = document.children(node).collect();
        children.reverse();
        stack.extend(children);
    }
    (scripts, count)
}

/// Decides how one `<script>` element runs, or that it does not.
fn script_source(
    document: &Document,
    node: NodeId,
    element: &nav_dom::Element,
    base: &Url,
    document_url: &Url,
) -> Option<ScriptSource> {
    // A modern browser with module support ignores `nomodule` scripts.
    if element.attribute("nomodule").is_some() {
        return None;
    }
    if let Some(kind) = element.attribute("type") {
        let kind = kind.trim();
        if !kind.is_empty() {
            let essence = kind
                .split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            if essence == "module" {
                return Some(ScriptSource::Unsupported(
                    "module scripts are not supported yet".to_owned(),
                ));
            }
            if !is_javascript_type(&essence) {
                return None;
            }
        }
    }

    if let Some(src) = element.attribute("src") {
        let src = src.trim();
        if src.is_empty() {
            return None;
        }
        return match base.join(src) {
            Ok(url) if local_access_allowed(document_url, &url) => {
                Some(ScriptSource::External(url))
            }
            Ok(url) => Some(ScriptSource::Unsupported(format!(
                "the script `{url}` would read the local disk from a non-file document, which is refused"
            ))),
            Err(_) => Some(ScriptSource::Unsupported(format!(
                "the URL of the script `{src}` is invalid"
            ))),
        };
    }

    let mut source = String::new();
    collect_text(document, node, &mut source);
    (!source.trim().is_empty()).then_some(ScriptSource::Inline(source))
}

/// MIME types a browser runs as classic JavaScript, without parameters.
fn is_javascript_type(essence: &str) -> bool {
    matches!(
        essence,
        "text/javascript"
            | "application/javascript"
            | "text/ecmascript"
            | "application/ecmascript"
            | "application/x-javascript"
            | "text/x-javascript"
            | "text/jscript"
            | "text/livescript"
    )
}

/// Only `file:` documents may load `file:` scripts: a web page must not read
/// the disk, as in other browsers.
fn local_access_allowed(document_url: &Url, url: &Url) -> bool {
    document_url.scheme() == "file" || url.scheme() != "file"
}

/// The document base URL: the first `<base href>` resolved against the
/// document URL, or the document URL itself.
fn base_url(document: &Document, document_url: &Url) -> Url {
    let mut stack = vec![document.root()];
    while let Some(node) = stack.pop() {
        if let Some(NodeData::Element(element)) = document.node(node).map(nav_dom::Node::data)
            && element.namespace() == HTML_NAMESPACE
            && element.name().eq_ignore_ascii_case("base")
            && let Some(href) = element.attribute("href")
            && let Ok(url) = document_url.join(href.trim())
        {
            return url;
        }
        let mut children: Vec<NodeId> = document.children(node).collect();
        children.reverse();
        stack.extend(children);
    }
    document_url.clone()
}

/// Appends the text of the descendants of `node` to `text`.
fn collect_text(document: &Document, node: NodeId, text: &mut String) {
    for child in document.children(node) {
        match document.node(child).map(nav_dom::Node::data) {
            Some(NodeData::Text(value)) => text.push_str(value),
            Some(NodeData::Element(_)) => collect_text(document, child, text),
            _ => {}
        }
    }
}

/// Fetches and decodes an external script.
fn load(fetcher: &Fetcher, url: &Url) -> Result<String, String> {
    let resource = fetcher
        .fetch(url)
        .map_err(|error| format!("failed to load `{url}`: {error}"))?;
    Ok(decode_text(resource.body(), resource.charset()))
}
