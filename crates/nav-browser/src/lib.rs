// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The first slice of the browser integration: a page's scripts run before
//! its styles and layout.
//!
//! [`Browser`] parses a document once with the HTML scripting flag enabled,
//! runs its classic `<script>` elements in document order in a `nav-js`
//! realm whose document is that same tree, then hands the mutated tree to
//! [`nav_engine`] for styling, layout and rendering. Styles are recomputed
//! from the document as it is after the scripts; there is no incremental
//! invalidation yet.
//!
//! The slice is deliberately small and explicit about what it does not do:
//!
//! - only classic scripts run; `type="module"` is reported as unsupported;
//! - every script sees the fully parsed document, since execution starts
//!   after parsing instead of during it;
//! - `defer` and `async` are ignored, as are `document.write` and the
//!   `DOMContentLoaded`/`load` events;
//! - timers are not advanced after the scripts, and nothing is wired to
//!   user input yet;
//! - a script that fails does not stop the later ones, as in a browser.
//!
//! Invariant 7 of `docs/compilation.md` allows this only as an option, off
//! by default: the engine core does not depend on `nav-js`.

mod scripts;

use std::fmt;
use std::path::Path;

use nav_engine::{LoadError, Page, PageLoader, Source, SourceError};
use nav_html::{ParseOptions, ParsedDocument, parse_with_options};
use nav_js::Limits;
use nav_net::Url;

pub use scripts::ScriptError;

/// A page whose scripts ran, ready for styling and rendering.
pub struct ScriptedPage {
    page: Page,
    script_count: usize,
    console: Vec<String>,
    errors: Vec<ScriptError>,
}

impl ScriptedPage {
    /// Returns the engine page, built from the document the scripts left.
    pub fn page(&self) -> &Page {
        &self.page
    }

    /// Consumes this value and returns the engine page.
    pub fn into_page(self) -> Page {
        self.page
    }

    /// Returns how many `<script>` elements the document had.
    pub fn script_count(&self) -> usize {
        self.script_count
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

    /// Returns the loader used for documents, scripts and subresources.
    pub fn loader(&self) -> &PageLoader {
        &self.loader
    }

    /// Fetches `url`, parses it, runs its scripts, and builds the page.
    pub fn load(&self, url: &Url) -> Result<ScriptedPage, BrowserError> {
        let source = self.loader.fetch_source(url)?;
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
        // The parser must know that scripts will run: with the flag on, it
        // treats `<noscript>` as text, as a browser with scripting does.
        let parsed = parse_with_options(
            source.text(),
            ParseOptions::default().scripting_enabled(true),
        );
        let parse_errors = parsed.errors().to_vec();
        let quirks_mode = parsed.quirks_mode();
        let document = parsed.into_document();

        let output = scripts::run(
            document,
            source.url(),
            self.loader.fetcher(),
            self.limits,
            self.reference,
        )?;

        let parsed = ParsedDocument::from_parts(output.document, parse_errors, quirks_mode);
        let page = self.loader.load_parsed(source, parsed);

        Ok(ScriptedPage {
            page,
            script_count: output.count,
            console: output.console,
            errors: output.errors,
        })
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
