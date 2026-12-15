// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The scripts of a page, with the `scripts` feature: invariant 7 of
//! `docs/compilation.md` lets the engine run them only as an option, off
//! by default, until its static cache is done.
//!
//! The classic `<script>` elements of the document, inline or fetched with
//! `src`, run in document order in a `nav-dom-js` page once the document
//! is parsed; then `DOMContentLoaded` fires at the document, `load` at
//! the window, and the timers due at once run. A browser runs a classic script as the parser
//! reaches it, so a script that reads the elements after it, or writes the
//! document, behaves differently here. Module scripts and data blocks are
//! skipped. The page keeps its realm: a click runs its listeners, and the
//! document they leave replaces the page's.

use nav_dom::{Document, HTML_NAMESPACE, NodeData, NodeId};
use nav_net::{Fetcher, Url, decode_text};

/// The realm of a page and what its scripts printed.
#[derive(Debug)]
pub(crate) struct Scripts {
    page: nav_dom_js::Page,
    output: Vec<String>,
}

/// A script to run: its text, or why it did not load.
enum Script {
    Text(String),
    Failed(String),
}

/// The MIME types of classic scripts, as the HTML standard lists them.
const JAVASCRIPT_TYPES: &[&str] = &[
    "application/ecmascript",
    "application/javascript",
    "application/x-ecmascript",
    "application/x-javascript",
    "text/ecmascript",
    "text/javascript",
    "text/javascript1.0",
    "text/javascript1.1",
    "text/javascript1.2",
    "text/javascript1.3",
    "text/javascript1.4",
    "text/javascript1.5",
    "text/jscript",
    "text/livescript",
    "text/x-ecmascript",
    "text/x-javascript",
];

/// The classic scripts of `document`, in tree order.
fn collect(document: &Document, base: &Url, fetcher: &Fetcher) -> Vec<Script> {
    let mut scripts = Vec::new();
    let mut stack = vec![document.root()];
    let mut order: Vec<NodeId> = Vec::new();
    while let Some(node) = stack.pop() {
        order.push(node);
        let mut children: Vec<NodeId> = document.children(node).collect();
        children.reverse();
        stack.extend(children);
    }
    for node in order {
        let Some(NodeData::Element(element)) = document.node(node).map(nav_dom::Node::data) else {
            continue;
        };
        if element.namespace() != HTML_NAMESPACE || element.name() != "script" {
            continue;
        }
        let kind = element
            .attribute("type")
            .map(|kind| kind.trim().to_ascii_lowercase());
        let classic = match kind.as_deref() {
            None | Some("") => true,
            Some(kind) => JAVASCRIPT_TYPES.contains(&kind),
        };
        if !classic {
            if kind.as_deref() == Some("module") {
                scripts.push(Script::Failed(
                    "module scripts are not supported yet".to_owned(),
                ));
            }
            continue;
        }
        if element.attribute("nomodule").is_some() {
            continue;
        }
        match element.attribute("src") {
            Some(src) => match base.join(src.trim_matches(|ch: char| ch.is_ascii_whitespace())) {
                Ok(url) => match fetcher.fetch(&url) {
                    Ok(resource) if resource.is_success() => scripts.push(Script::Text(
                        decode_text(resource.body(), resource.charset()),
                    )),
                    Ok(resource) => scripts.push(Script::Failed(format!(
                        "{url} answered {}",
                        resource.status()
                    ))),
                    Err(error) => scripts.push(Script::Failed(format!("{url}: {error}"))),
                },
                Err(_) => scripts.push(Script::Failed(format!("cannot resolve the script {src}"))),
            },
            None => {
                let mut text = String::new();
                for child in document.children(node) {
                    if let Some(NodeData::Text(data)) =
                        document.node(child).map(nav_dom::Node::data)
                    {
                        text.push_str(data);
                    }
                }
                scripts.push(Script::Text(text));
            }
        }
    }
    scripts
}

/// A line for an error: an exception as a browser's console shows it, and
/// what the engine refused.
fn error_line(error: &nav_js::Error) -> String {
    match error.kind() {
        nav_js::ErrorKind::Uncaught => format!("Uncaught {}", error.message()),
        kind => format!("nav-js: {kind:?}: {}", error.message()),
    }
}

impl Scripts {
    /// Runs the scripts of `source`, whose parse is `document`, in
    /// `viewport` and with `visibility` if the embedder gave them, and
    /// returns the realm with the document they left.
    pub(crate) fn run(
        source: &crate::Source,
        document: &Document,
        base: &Url,
        fetcher: &Fetcher,
        viewport: Option<nav_dom_js::Viewport>,
        visibility: Option<nav_dom_js::Visibility>,
    ) -> Option<(Self, Document)> {
        let scripts = collect(document, base, fetcher);
        let mut page =
            nav_dom_js::Page::new(source.text(), nav_js::Limits::default(), false).ok()?;
        let mut output = Vec::new();
        // What the response said: the document's URL, which says whether
        // the page is a secure context, and its policies, which Nav does
        // not enforce, so that the page refuses what they would change.
        let response = nav_dom_js::Response {
            url: Some(source.url().as_str().to_owned()),
            security_policies: source.security_policies().to_vec(),
        };
        if let Err(error) = page.set_response(response) {
            output.push(error_line(&error));
        }
        // What the browser is, from the fetcher that loads the page: the
        // `User-Agent` it sends, and the name and version that header
        // gives, whether it reaches the network; `nav-net` keeps no
        // cookies, so none set would be kept.
        let navigator = nav_dom_js::Navigator {
            user_agent: nav_net::USER_AGENT.to_owned(),
            online: fetcher.is_online(),
            cookies: false,
            brand: Some(nav_dom_js::Brand {
                name: nav_net::BRAND.to_owned(),
                version: nav_net::VERSION.to_owned(),
            }),
        };
        if let Err(error) = page.set_navigator(navigator) {
            output.push(error_line(&error));
        }
        if let Some(visibility) = visibility
            && let Err(error) = page.set_visibility(visibility)
        {
            output.push(error_line(&error));
        }
        if let Some(viewport) = viewport {
            // The first viewport fires nothing.
            let (result, lines) = page.set_viewport(viewport);
            output.extend(lines);
            if let Err(error) = result {
                output.push(error_line(&error));
            }
        }
        for script in scripts {
            match script {
                Script::Text(source) => {
                    let (result, lines) = page.run_script(&source);
                    output.extend(lines);
                    if let Err(error) = result {
                        output.push(error_line(&error));
                    }
                }
                Script::Failed(reason) => output.push(format!("nav-js: script skipped: {reason}")),
            }
        }
        let (result, lines) = page.fire_at_document("DOMContentLoaded", true, false);
        output.extend(lines);
        if let Err(error) = result {
            output.push(error_line(&error));
        }
        // The page's subresources are loaded with the document, after the
        // scripts: `load` comes at once.
        let (result, lines) = page.fire_at_window("load");
        output.extend(lines);
        if let Err(error) = result {
            output.push(error_line(&error));
        }
        let mut scripts = Self { page, output };
        scripts.advance(0.0);
        let document = scripts.page.document()?;
        Some((scripts, document))
    }

    /// Moves the page's clock on by `ms`, running the timers due.
    pub(crate) fn advance(&mut self, ms: f64) {
        for (result, lines) in self.page.advance(ms) {
            self.output.extend(lines);
            if let Err(error) = result {
                self.output.push(error_line(&error));
            }
        }
    }

    /// Clicks `node`, as a user would, then returns the document the
    /// listeners left; `None` when `node` is not an element.
    pub(crate) fn click(&mut self, node: NodeId) -> Option<Document> {
        let (result, lines) = self.page.click_node(node.index());
        self.output.extend(lines);
        match result {
            Ok(true) => {}
            Ok(false) => return None,
            Err(error) => self.output.push(error_line(&error)),
        }
        self.page.document()
    }

    /// Gives the page its viewport; returns the document the `resize`
    /// listeners left, if the window listens for it.
    pub(crate) fn set_viewport(&mut self, viewport: nav_dom_js::Viewport) -> Option<Document> {
        let (result, lines) = self.page.set_viewport(viewport);
        self.output.extend(lines);
        match result {
            Ok(true) => {}
            Ok(false) => return None,
            // A listener may have changed the document before the error.
            Err(error) => self.output.push(error_line(&error)),
        }
        self.page.document()
    }

    /// What the scripts printed and threw, in order.
    pub(crate) fn output(&self) -> &[String] {
        &self.output
    }
}
