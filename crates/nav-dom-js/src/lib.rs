// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! DOM bindings of the Nav browser: a document as `nav-js` scripts see it.
//!
//! A [`Page`] parses an HTML document with `nav-html`, then runs scripts in
//! a `nav-js` realm whose host is the document: `document`, its nodes and
//! their interfaces, as Web IDL defines them and Chromium behaves, for the
//! members written so far. What a browser would answer with a
//! `DOMException`, and the members not written yet, are refused rather
//! than answered differently.
//!
//! The rendering engine does not depend on this crate yet: invariant 7 of
//! `docs/compilation.md` lets it run scripts only as an option, off by
//! default, until its static cache is done. The document lives on the
//! realm's thread; [`Page`] reads it there.

mod dom;

use std::sync::mpsc;

use nav_dom::{Document, NodeId};
use nav_js::{Error, Limits, Realm, Value};

/// A document and the realm whose scripts change it.
pub struct Page {
    realm: Realm,
}

impl Page {
    /// Parses `html`, as a browser's parser with scripting enabled would,
    /// and makes a realm for its scripts: in the typed interpreter, or with
    /// `reference`, in the reference interpreter.
    pub fn new(html: &str, limits: Limits, reference: bool) -> Result<Page, Error> {
        let html = html.to_owned();
        let realm = Realm::with_host(limits, reference, move || dom::Dom::install(&html))?;
        Ok(Page { realm })
    }

    /// Makes a realm for the scripts of a document a host already parsed,
    /// such as the browser engine's tree.
    ///
    /// The document must have been parsed with the scripting flag enabled,
    /// as a browser parses a page whose scripts it will run.
    pub fn from_document(
        document: Document,
        limits: Limits,
        reference: bool,
    ) -> Result<Page, Error> {
        let realm = Realm::with_host(limits, reference, move || {
            dom::Dom::install_document(document)
        })?;
        Ok(Page { realm })
    }

    /// Runs `source` as the page's next script, then its microtasks; see
    /// [`Realm::run_script`].
    pub fn run_script(&mut self, source: &str) -> (Result<Value, Error>, Vec<String>) {
        self.realm.run_script(source)
    }

    /// Moves the page's clock on; see [`Realm::advance`].
    pub fn advance(&mut self, ms: f64) -> Vec<(Result<Value, Error>, Vec<String>)> {
        self.realm.advance(ms)
    }

    /// Clicks the first element `selectors` matches, as a user would: a
    /// trusted `click` event, then the microtasks its listeners queued.
    /// Returns whether an element matched, and the lines printed.
    pub fn click(&mut self, selectors: &str) -> (Result<bool, Error>, Vec<String>) {
        let (sender, receiver) = mpsc::channel();
        let selectors = selectors.to_owned();
        let (result, output) = self.realm.run_host(move |cx| {
            let found = dom::click(cx, &selectors)?;
            let _ = sender.send(found);
            Ok(())
        });
        (result.map(|_| receiver.recv().unwrap_or(false)), output)
    }

    /// Clicks one node of the document, as a user would: a trusted `click`
    /// event, then the microtasks its listeners queued. Returns whether the
    /// node is an element, and the lines printed.
    ///
    /// A host that hit-tests the engine's layout uses this, since it knows
    /// the node under the pointer rather than a selector.
    pub fn click_node(&mut self, node: NodeId) -> (Result<bool, Error>, Vec<String>) {
        let (sender, receiver) = mpsc::channel();
        let (result, output) = self.realm.run_host(move |cx| {
            let found = dom::click_node(cx, node)?;
            let _ = sender.send(found);
            Ok(())
        });
        (result.map(|_| receiver.recv().unwrap_or(false)), output)
    }

    /// Dispatches a trusted event of `kind` at the document, as the browser
    /// does for `DOMContentLoaded` and `load`, then the microtasks its
    /// listeners queued. Returns whether the event was not canceled, and the
    /// lines printed.
    pub fn dispatch_document(&mut self, kind: &str) -> (Result<bool, Error>, Vec<String>) {
        let (sender, receiver) = mpsc::channel();
        let kind = kind.to_owned();
        let (result, output) = self.realm.run_host(move |cx| {
            let not_canceled = dom::dispatch_document(cx, &kind)?;
            let _ = sender.send(not_canceled);
            Ok(())
        });
        (result.map(|_| receiver.recv().unwrap_or(true)), output)
    }

    /// Returns how many milliseconds separate the page's clock from its next
    /// timer, or `None` if no timer waits.
    pub fn next_timeout(&mut self) -> Option<f64> {
        self.realm.next_timeout()
    }

    /// Copies the document out of the realm's thread, leaving the live tree
    /// in place, so that a host can style and render a snapshot of it.
    ///
    /// The copy keeps the node identifiers, so layout results and event
    /// targets still name the realm's nodes.
    pub fn copy_document(&mut self) -> Result<Document, Error> {
        let (sender, receiver) = mpsc::channel();
        let (result, _) = self.realm.run_host(move |_| {
            let document = dom::copy_document()
                .ok_or_else(|| Error::internal("the document is not installed"))?;
            let _ = sender.send(document);
            Ok(())
        });
        result?;
        receiver
            .recv()
            .map_err(|_| Error::internal("the realm stopped while copying the document"))
    }

    /// The HTML of the body's children, as `document.body.innerHTML` reads
    /// it; empty without a body.
    pub fn body_html(&mut self) -> String {
        let (sender, receiver) = mpsc::channel();
        let _ = self.realm.run_host(move |_| {
            let _ = sender.send(dom::body_html());
            Ok(())
        });
        receiver.recv().unwrap_or_default()
    }

    /// Moves the page's document out of the realm's thread, so that a host
    /// can style and render it after the scripts ran.
    ///
    /// The realm keeps an empty document afterwards: close it before
    /// running another script.
    pub fn take_document(&mut self) -> Result<Document, Error> {
        let (sender, receiver) = mpsc::channel();
        let (result, _) = self.realm.run_host(move |_| {
            let document = dom::take_document()
                .ok_or_else(|| Error::internal("the document is not installed"))?;
            let _ = sender.send(document);
            Ok(())
        });
        result?;
        receiver
            .recv()
            .map_err(|_| Error::internal("the realm stopped while taking the document"))
    }

    /// Ends the page and frees everything its scripts made.
    pub fn close(self) -> Result<nav_js::MemoryStats, Error> {
        self.realm.close()
    }
}
