// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The first slice of the browser integration: a page's scripts run before
//! its styles and layout, and its realm stays alive afterwards.
//!
//! [`Browser`] parses a document once with the HTML scripting flag enabled,
//! runs its classic `<script>` elements in document order in a `nav-js`
//! realm whose document is that same tree, then hands a snapshot of the
//! mutated tree to [`nav_engine`] for styling, layout and rendering. The
//! realm keeps the live tree, so timers and events can still change it: a
//! host calls [`ScriptedPage::advance`], [`ScriptedPage::click_node`] or
//! [`ScriptedPage::dispatch_document`] and gets a refreshed page back.
//! Styles are recomputed from the document wholesale after each change;
//! there is no incremental invalidation yet.
//!
//! The slice is deliberately small and explicit about what it does not do:
//!
//! - only classic scripts run; `type="module"` is reported as unsupported;
//! - every script sees the fully parsed document, since execution starts
//!   after parsing instead of during it;
//! - `defer` and `async` are ignored, as is `document.write`;
//! - timers only fire when the host advances the realm's clock, and clicks
//!   carry no coordinates or modifier state;
//! - a script that fails does not stop the later ones, as in a browser.
//!
//! Invariant 7 of `docs/compilation.md` allows this only as an option, off
//! by default: the engine core does not depend on `nav-js`.

mod scripts;

use std::fmt;
use std::path::Path;

use nav_dom::NodeId;
use nav_engine::{
    DEFAULT_VIEWPORT_WIDTH, LoadError, Page, PageLoader, Request, Source, SourceError,
};
use nav_html::{ParseOptions, ParsedDocument, QuirksMode, parse_with_options};
use nav_js::Limits;
use nav_net::Url;

pub use scripts::ScriptError;

/// A page whose scripts ran, with the realm still able to run timers and
/// events, ready for styling and rendering.
pub struct ScriptedPage {
    /// The live realm, `None` when the document had no script.
    realm: Option<nav_dom_js::Page>,
    loader: PageLoader,
    source: Source,
    parse_errors: Vec<String>,
    quirks_mode: QuirksMode,
    page: Page,
    /// Width the host last asked for, kept across page rebuilds.
    viewport_width: f32,
    script_count: usize,
    console: Vec<String>,
    errors: Vec<ScriptError>,
    runtime_errors: Vec<String>,
}

impl ScriptedPage {
    /// Returns the engine page, built from the document the scripts left.
    pub fn page(&self) -> &Page {
        &self.page
    }

    /// Returns the engine page for host edits that do not come from scripts,
    /// such as a value typed into a form field.
    pub fn page_mut(&mut self) -> &mut Page {
        &mut self.page
    }

    /// Returns the CSS pixel width used for the current styles.
    pub fn viewport_width(&self) -> f32 {
        self.viewport_width
    }

    /// Re-evaluates `@media` for `viewport_width`, keeping it for later
    /// rebuilds after script mutations.
    pub fn set_viewport_width(&mut self, viewport_width: f32) -> bool {
        self.viewport_width = viewport_width;
        self.page.set_viewport_width(viewport_width)
    }

    /// Consumes this value and returns the engine page, ending its realm.
    pub fn into_page(self) -> Page {
        self.page
    }

    /// Returns how many `<script>` elements the document had.
    pub fn script_count(&self) -> usize {
        self.script_count
    }

    /// Returns whether the document has a live realm, that is, at least one
    /// script that could run.
    pub fn has_scripts(&self) -> bool {
        self.realm.is_some()
    }

    /// Returns the lines the scripts printed with `console.log` and friends,
    /// in order.
    pub fn console(&self) -> &[String] {
        &self.console
    }

    /// Returns what failed to load or run, in document order.
    pub fn errors(&self) -> &[ScriptError] {
        &self.errors
    }

    /// Returns what a timer or an event listener threw, in order. They have
    /// no `<script>` element to point at, unlike [`Self::errors`].
    pub fn runtime_errors(&self) -> &[String] {
        &self.runtime_errors
    }

    /// Returns how many milliseconds separate the page's clock from its next
    /// timer, or `None` if no timer waits.
    pub fn next_timeout(&mut self) -> Option<f64> {
        self.realm.as_mut()?.next_timeout()
    }

    /// Moves the page's clock on by `ms` milliseconds, running the timers due
    /// by then. Returns whether the engine page changed and was rebuilt.
    pub fn advance(&mut self, ms: f64) -> bool {
        let tasks = match self.realm.as_mut() {
            Some(realm) => realm.advance(ms),
            None => return false,
        };
        if tasks.is_empty() {
            return false;
        }
        for (result, printed) in tasks {
            self.console.extend(printed);
            if let Err(error) = result {
                self.runtime_errors.push(error.to_string());
            }
        }
        self.refresh_after_mutation()
    }

    /// Clicks one node of the document, as a user would: a trusted `click`
    /// event, then the microtasks its listeners queued. Returns whether the
    /// engine page changed and was rebuilt.
    pub fn click_node(&mut self, node: NodeId) -> bool {
        let Some(realm) = self.realm.as_mut() else {
            return false;
        };
        let (result, printed) = realm.click_node(node);
        self.console.extend(printed);
        match result {
            Ok(true) => self.refresh_after_mutation(),
            Ok(false) => false,
            Err(error) => {
                self.runtime_errors.push(error.to_string());
                false
            }
        }
    }

    /// Dispatches a trusted event of `kind` at the document, as a browser
    /// does for `DOMContentLoaded` and `load`. Returns whether the engine
    /// page changed and was rebuilt.
    pub fn dispatch_document(&mut self, kind: &str) -> bool {
        let Some(realm) = self.realm.as_mut() else {
            return false;
        };
        let (result, printed) = realm.dispatch_document(kind);
        self.console.extend(printed);
        if let Err(error) = result {
            self.runtime_errors.push(error.to_string());
        }
        self.refresh_after_mutation()
    }

    /// Copies the realm's document again and computes styles and layout data
    /// for it, as every mutation can change anything.
    pub fn refresh(&mut self) -> Result<(), BrowserError> {
        self.refresh_if_changed().map(|_| ())
    }

    /// Refreshes the page when the realm's tree differs from the one the
    /// engine holds, so a timer that only prints does not refetch every
    /// stylesheet and image. Returns whether the page was rebuilt.
    fn refresh_if_changed(&mut self) -> Result<bool, BrowserError> {
        let Some(realm) = self.realm.as_mut() else {
            return Ok(false);
        };
        let document = realm.copy_document()?;
        if document == *self.page.document() {
            return Ok(false);
        }
        let parsed =
            ParsedDocument::from_parts(document, self.parse_errors.clone(), self.quirks_mode);
        self.page =
            self.loader
                .load_parsed_with_viewport(self.source.clone(), parsed, self.viewport_width);
        Ok(true)
    }

    /// Refreshes the page, reporting a failure that must not escape an event
    /// handler or a timer callback.
    fn refresh_after_mutation(&mut self) -> bool {
        match self.refresh_if_changed() {
            Ok(changed) => changed,
            Err(error) => {
                self.runtime_errors.push(error.to_string());
                false
            }
        }
    }
}

/// Loads pages and runs their scripts.
///
/// It owns the same fetcher and fonts as a [`PageLoader`], so scripts and
/// subresources resolve against the same network access. [`Browser::new`]
/// reaches the network; [`Browser::offline`] only reads `file:`, `data:` and
/// `about:blank`.
#[derive(Debug, Clone)]
pub struct Browser {
    loader: PageLoader,
    limits: Limits,
    reference: bool,
    scripting: bool,
}

impl Browser {
    /// Creates a browser that can reach the network.
    pub fn new() -> Self {
        Self::with_loader(PageLoader::new())
    }

    /// Creates a browser that only reads `file:`, `data:` and `about:blank`.
    pub fn offline() -> Self {
        Self::with_loader(PageLoader::offline())
    }

    /// Creates a browser around `loader`, sharing its fetcher and fonts.
    pub fn with_loader(loader: PageLoader) -> Self {
        Self {
            loader,
            limits: Limits::default(),
            reference: false,
            scripting: true,
        }
    }

    /// Sets the limits applied to each page's scripts.
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Runs the scripts in the reference interpreter instead of the typed
    /// one, as `nav-js`'s own tests do.
    pub fn reference(mut self, reference: bool) -> Self {
        self.reference = reference;
        self
    }

    /// Enables or disables script execution. With `false`, pages are parsed
    /// as a browser without scripting parses them (`<noscript>` shows its
    /// content) and [`ScriptedPage::has_scripts`] stays false.
    pub fn scripting(mut self, scripting: bool) -> Self {
        self.scripting = scripting;
        self
    }

    /// Returns the loader used for documents, scripts and subresources.
    pub fn loader(&self) -> &PageLoader {
        &self.loader
    }

    /// Fetches `url`, parses it, runs its scripts, and builds the page.
    pub fn load(&self, url: &Url) -> Result<ScriptedPage, BrowserError> {
        self.load_request(&Request::get(url.clone()))
    }

    /// Fetches `request`, parses it, runs its scripts, and builds the page.
    ///
    /// A submitted form reaches the browser this way so a POST body and its
    /// content type are sent with the document request.
    pub fn load_request(&self, request: &Request) -> Result<ScriptedPage, BrowserError> {
        let source = self.loader.fetch_source_request(request)?;
        self.load_source(source)
    }

    /// Reads a local UTF-8 file, runs its scripts, and builds the page.
    pub fn load_file(&self, path: impl AsRef<Path>) -> Result<ScriptedPage, BrowserError> {
        let source = Source::load(path)?;
        self.load_source(source)
    }

    /// Runs the scripts of HTML already in memory, resolving its resources
    /// against `url`.
    pub fn load_html(
        &self,
        url: Url,
        html: impl Into<String>,
    ) -> Result<ScriptedPage, BrowserError> {
        self.load_source(Source::from_text(url, html))
    }

    /// Parses `source`, runs its scripts, and builds the page.
    pub fn load_source(&self, source: Source) -> Result<ScriptedPage, BrowserError> {
        // The parser must know whether scripts will run: with the flag on, it
        // treats `<noscript>` as text, as a browser with scripting does.
        let options = ParseOptions::default().scripting_enabled(self.scripting);
        let parsed = parse_with_options(source.text(), options);
        let parse_errors = parsed.errors().to_vec();
        let quirks_mode = parsed.quirks_mode();

        if !self.scripting {
            let document = parsed.into_document();
            let page = self.loader.load_parsed(
                source.clone(),
                ParsedDocument::from_parts(document, parse_errors.clone(), quirks_mode),
            );
            return Ok(ScriptedPage {
                realm: None,
                loader: self.loader.clone(),
                source,
                parse_errors,
                quirks_mode,
                page,
                viewport_width: DEFAULT_VIEWPORT_WIDTH,
                script_count: 0,
                console: Vec::new(),
                errors: Vec::new(),
                runtime_errors: Vec::new(),
            });
        }

        let document = parsed.into_document();
        let output = scripts::run(
            document,
            source.url(),
            self.loader.fetcher(),
            self.limits,
            self.reference,
        )?;

        let parsed = ParsedDocument::from_parts(output.document, parse_errors.clone(), quirks_mode);
        let page = self.loader.load_parsed(source.clone(), parsed);
        let mut scripted = ScriptedPage {
            realm: output.realm,
            loader: self.loader.clone(),
            source,
            parse_errors,
            quirks_mode,
            page,
            viewport_width: DEFAULT_VIEWPORT_WIDTH,
            script_count: output.count,
            console: output.console,
            errors: output.errors,
            runtime_errors: Vec::new(),
        };

        // Parsing is over as far as the scripts can tell, so a browser fires
        // these before the first frame. Listeners added by the scripts see
        // the document they changed.
        if scripted.has_scripts() {
            scripted.dispatch_document("DOMContentLoaded");
            scripted.dispatch_document("load");
        }
        Ok(scripted)
    }
}

impl Default for Browser {
    fn default() -> Self {
        Self::new()
    }
}

/// Errors produced while loading a page or starting its realm.
#[derive(Debug)]
pub enum BrowserError {
    /// The document could not be fetched or has an unsupported type.
    Load(LoadError),
    /// A local file could not be read.
    Source(SourceError),
    /// The realm that runs the scripts could not be started or stopped.
    Script(nav_js::Error),
}

impl fmt::Display for BrowserError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Load(error) => error.fmt(formatter),
            Self::Source(error) => error.fmt(formatter),
            Self::Script(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for BrowserError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Load(error) => Some(error),
            Self::Source(error) => Some(error),
            Self::Script(error) => Some(error),
        }
    }
}

impl From<LoadError> for BrowserError {
    fn from(error: LoadError) -> Self {
        Self::Load(error)
    }
}

impl From<SourceError> for BrowserError {
    fn from(error: SourceError) -> Self {
        Self::Source(error)
    }
}

impl From<nav_js::Error> for BrowserError {
    fn from(error: nav_js::Error) -> Self {
        Self::Script(error)
    }
}
