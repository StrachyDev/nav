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
mod interfaces;

use std::sync::mpsc;

use nav_js::{Error, ErrorKind, Limits, Realm, Value};

/// The viewport of a page, as its embedder shows it: what the window gives
/// scripts as `innerWidth`, `innerHeight`, `scrollX`, `scrollY` and
/// `devicePixelRatio`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    /// The width of the viewport in CSS pixels, a scrollbar that takes room
    /// included, as `innerWidth` counts it.
    pub width: f64,
    /// Its height in CSS pixels, as `innerHeight` counts it.
    pub height: f64,
    /// How far the document is scrolled, in CSS pixels.
    pub scroll_x: f64,
    pub scroll_y: f64,
    /// Device pixels per CSS pixel, when the embedder knows the value
    /// Chromium would give; `devicePixelRatio` is refused without it.
    pub device_pixel_ratio: Option<f64>,
}

/// Whether the page is shown, as its embedder decides it: what the
/// document gives scripts as `visibilityState` and `hidden`. It is fixed
/// for the page's life: Nav fires no `visibilitychange`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Visible,
    Hidden,
}

/// What the embedder says of the browser, for `navigator`: each value from
/// the part of the browser that makes it true.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Navigator {
    /// The `User-Agent` header the browser sends, which `userAgent` gives,
    /// and `appVersion` without its `Mozilla/` prefix.
    pub user_agent: String,
    /// Whether following a link or fetching may reach the network, as
    /// `onLine` gives it.
    pub online: bool,
    /// Whether a cookie set would be kept, as `cookieEnabled` gives it.
    pub cookies: bool,
    /// The browser's name and full version, which
    /// `navigator.userAgentData` gives as its brand; refused without.
    pub brand: Option<Brand>,
}

/// The name of a browser and its full version (`0.1.0`), as the
/// User-Agent Client Hints give them: the brand's significant version is
/// the full version up to its first dot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Brand {
    pub name: String,
    pub version: String,
}

/// What the embedder knows of the response the document came in. A page
/// given none has no response: no header restricts it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Response {
    /// The document's URL, after redirects, as a URL parser serializes it
    /// (scheme and host in lowercase, the default port left out): what
    /// says whether the page is a secure context. Without it, what depends
    /// on it is refused.
    pub url: Option<String>,
    /// The values of its `Content-Security-Policy` headers and of its
    /// `Content-Security-Policy-Report-Only` headers, as the server sent
    /// them. Nav enforces none of them; what they would change in what
    /// scripts see is refused (docs/compilation.md, M6aj).
    pub security_policies: Vec<String>,
}

/// A document and the realm whose scripts change it.
pub struct Page {
    realm: Realm,
}

impl std::fmt::Debug for Page {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Page { .. }")
    }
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

    /// Runs `source` as the page's next script, then its microtasks; see
    /// [`Realm::run_script`].
    pub fn run_script(&mut self, source: &str) -> (Result<Value, Error>, Vec<String>) {
        let (result, output) = self.realm.run_script(source);
        (self.checked(result), output)
    }

    /// Moves the page's clock on; see [`Realm::advance`].
    pub fn advance(&mut self, ms: f64) -> Vec<(Result<Value, Error>, Vec<String>)> {
        let tasks = self.realm.advance(ms);
        tasks
            .into_iter()
            .map(|(result, output)| (self.checked(result), output))
            .collect()
    }

    /// An exception or a rejection nobody handled, refused when the
    /// window's `error` or `unhandledrejection` listeners would hear it:
    /// the engine does not fire those events yet.
    fn checked<T>(&mut self, result: Result<T, Error>) -> Result<T, Error> {
        match result {
            Err(error) if error.kind() == ErrorKind::Uncaught => {
                let (sender, receiver) = mpsc::channel();
                let _ = self.realm.run_host(move |_| {
                    let _ = sender.send(dom::listens_for_errors());
                    Ok(())
                });
                if receiver.recv().unwrap_or(false) {
                    Err(nav_js::unsupported(
                        "an exception with `error` or `unhandledrejection` listeners on the window is not supported yet",
                    ))
                } else {
                    Err(error)
                }
            }
            other => other,
        }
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
        let result = self.checked(result);
        (result.map(|_| receiver.recv().unwrap_or(false)), output)
    }

    /// Clicks the element at arena index `index` of the document, as a user
    /// would. Returns whether it is an element, and the lines printed.
    pub fn click_node(&mut self, index: usize) -> (Result<bool, Error>, Vec<String>) {
        let (sender, receiver) = mpsc::channel();
        let (result, output) = self.realm.run_host(move |cx| {
            let found = dom::click_index(cx, index)?;
            let _ = sender.send(found);
            Ok(())
        });
        let result = self.checked(result);
        (result.map(|_| receiver.recv().unwrap_or(false)), output)
    }

    /// Fires a trusted event `kind` at the document, as a browser fires
    /// `DOMContentLoaded`; returns the lines printed and what it threw.
    /// The first `DOMContentLoaded` ends the document's parsing, for
    /// `performance.timing`.
    pub fn fire_at_document(
        &mut self,
        kind: &str,
        bubbles: bool,
        cancelable: bool,
    ) -> (Result<Value, Error>, Vec<String>) {
        let life = dom::LifeEvent::of(kind, false);
        let kind = kind.to_owned();
        let (result, output) = self
            .realm
            .run_host(move |cx| dom::fire_at_document(cx, &kind, bubbles, cancelable));
        self.end_life_event(life);
        (self.checked(result), output)
    }

    /// Notes the end of `DOMContentLoaded` or `load`, once its listeners
    /// and their microtasks ran, for `performance.timing`.
    fn end_life_event(&mut self, life: Option<dom::LifeEvent>) {
        if let Some(life) = life {
            let _ = self.realm.run_host(move |cx| {
                dom::end_life_event(cx, life);
                Ok(())
            });
        }
    }

    /// Fires a trusted event `kind` at the window, as a browser fires
    /// `load`; returns the lines printed and what it threw. The first
    /// `load` completes the document, for `performance.timing`.
    pub fn fire_at_window(&mut self, kind: &str) -> (Result<Value, Error>, Vec<String>) {
        let life = dom::LifeEvent::of(kind, true);
        let kind = kind.to_owned();
        let (result, output) = self
            .realm
            .run_host(move |cx| dom::fire_at_window(cx, &kind));
        self.end_life_event(life);
        (self.checked(result), output)
    }

    /// Gives the page its viewport, before its scripts run and whenever it
    /// changes. Until then, the window refuses what depends on it. A change
    /// of size fires `resize` at the window, as a browser does when it
    /// next updates the rendering, then the microtasks its listeners
    /// queued; returns whether the window listens for `resize`, in which
    /// case the document may have changed, and the lines printed.
    pub fn set_viewport(&mut self, viewport: Viewport) -> (Result<bool, Error>, Vec<String>) {
        let (sender, receiver) = mpsc::channel();
        let (result, output) = self.realm.run_host(move |cx| {
            let listened = dom::set_viewport(cx, viewport)?;
            let _ = sender.send(listened);
            Ok(())
        });
        let result = self.checked(result);
        (result.map(|_| receiver.recv().unwrap_or(false)), output)
    }

    /// Gives the page its visibility, before its scripts run; until then,
    /// the document refuses `visibilityState` and `hidden`. Nav fires no
    /// `visibilitychange`: giving another visibility later is refused.
    pub fn set_visibility(&mut self, visibility: Visibility) -> Result<(), Error> {
        let (sender, receiver) = mpsc::channel();
        let (result, _) = self.realm.run_host(move |_| {
            let _ = sender.send(dom::set_visibility(visibility));
            Ok(())
        });
        result?;
        receiver.recv().unwrap_or(Ok(()))
    }

    /// Tells the page what the browser is, before its scripts run; until
    /// then, `navigator` refuses what depends on it.
    pub fn set_navigator(&mut self, navigator: Navigator) -> Result<(), Error> {
        let (result, _) = self.realm.run_host(move |_| {
            dom::set_navigator(navigator);
            Ok(())
        });
        result.map(|_| ())
    }

    /// Tells the page what the response its document came in said, before
    /// its scripts run.
    pub fn set_response(&mut self, response: Response) -> Result<(), Error> {
        let (result, _) = self
            .realm
            .run_host(move |cx| dom::set_response(cx, &response));
        result.map(|_| ())
    }

    /// A copy of the document as the scripts left it; node indices are
    /// those of the page.
    pub fn document(&mut self) -> Option<nav_dom::Document> {
        let (sender, receiver) = mpsc::channel();
        let _ = self.realm.run_host(move |_| {
            let _ = sender.send(dom::snapshot());
            Ok(())
        });
        receiver.recv().ok().flatten()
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

    /// Ends the page and frees everything its scripts made.
    pub fn close(self) -> Result<nav_js::MemoryStats, Error> {
        self.realm.close()
    }
}
