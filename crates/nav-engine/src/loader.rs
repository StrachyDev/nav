// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fmt;
use std::sync::Arc;

use nav_net::{FetchError, Fetcher, Resource, Url, decode_html, decode_text};
use nav_text::TextEngine;

use crate::{Page, Source};

/// Loads pages by URL.
///
/// A loader owns the [`Fetcher`] used for documents and their subresources
/// and the text engine shared by every page it creates, so the embedded
/// fonts are parsed once per process. It is `Send + Sync` and can be shared
/// with a loading thread.
#[derive(Debug, Clone)]
pub struct PageLoader {
    fetcher: Fetcher,
    text: Arc<TextEngine>,
    /// Whether pages run their scripts.
    #[cfg(feature = "scripts")]
    scripts: bool,
    /// The viewport the scripts of pages see, if the embedder gave one.
    #[cfg(feature = "scripts")]
    viewport: Option<crate::Viewport>,
    /// Whether the pages are shown, if the embedder said it.
    #[cfg(feature = "scripts")]
    visibility: Option<crate::Visibility>,
    /// Who hears what becomes of the scripts of the pages, if anyone.
    #[cfg(feature = "scripts")]
    observer: Option<crate::scripts::Observer>,
}

impl PageLoader {
    /// Creates a loader that can reach the network.
    pub fn new() -> Self {
        Self::with_fetcher(Fetcher::new())
    }

    /// Creates a loader that only reads `file:`, `data:` and `about:blank`.
    pub fn offline() -> Self {
        Self::with_fetcher(Fetcher::offline())
    }

    /// Creates a loader around `fetcher`.
    pub fn with_fetcher(fetcher: Fetcher) -> Self {
        Self {
            fetcher,
            text: Arc::new(TextEngine::embedded()),
            #[cfg(feature = "scripts")]
            scripts: false,
            #[cfg(feature = "scripts")]
            viewport: None,
            #[cfg(feature = "scripts")]
            visibility: None,
            #[cfg(feature = "scripts")]
            observer: None,
        }
    }

    /// Makes the pages this loader builds run their classic scripts, with
    /// the `scripts` feature; off by default (invariant 7 of
    /// `docs/compilation.md`).
    #[cfg(feature = "scripts")]
    pub fn with_scripts(mut self, scripts: bool) -> Self {
        self.scripts = scripts;
        self
    }

    /// Gives the scripts of the pages this loader builds the viewport they
    /// will be shown in, before they run; without it, the window refuses
    /// `innerWidth` and what else depends on it.
    #[cfg(feature = "scripts")]
    pub fn with_viewport(mut self, viewport: crate::Viewport) -> Self {
        self.viewport = Some(viewport);
        self
    }

    /// Tells the scripts of the pages this loader builds whether they are
    /// shown, for the page's life (Nav fires no `visibilitychange`);
    /// without it, the document refuses `visibilityState` and `hidden`.
    #[cfg(feature = "scripts")]
    pub fn with_visibility(mut self, visibility: crate::Visibility) -> Self {
        self.visibility = Some(visibility);
        self
    }

    /// Tells `observer` what becomes of each script of the pages this
    /// loader builds, as they run (see [`crate::ScriptRecord`]); the page
    /// keeps the same records, [`Page::script_records`]. An observer hears
    /// them even when the load never ends.
    #[cfg(feature = "scripts")]
    pub fn with_script_observer(mut self, observer: crate::ScriptObserver) -> Self {
        self.observer = Some(crate::scripts::Observer(observer));
        self
    }

    /// Returns the fetcher used for documents and subresources.
    pub fn fetcher(&self) -> &Fetcher {
        &self.fetcher
    }

    /// Fetches `url` and builds a page from it.
    ///
    /// HTML (and unlabelled) documents are decoded with their declared
    /// encoding. Images and plain text are wrapped in a small generated
    /// document, as other browsers do. Other types are reported as
    /// [`LoadError::UnsupportedType`].
    pub fn load(&self, url: &Url) -> Result<Page, LoadError> {
        let resource = self.fetcher.fetch(url)?;
        let html = document_html(&resource)?;
        let source = Source::from_text(resource.url().clone(), html)
            .with_security_policies(resource.security_policies().to_vec())
            .with_status(resource.status());
        Ok(self.load_source(source))
    }

    /// Builds a page from HTML that is already in memory, such as an error
    /// page, resolving its subresources against `url`.
    pub fn load_html(&self, url: Url, html: impl Into<String>) -> Page {
        self.load_source(Source::from_text(url, html))
    }

    /// Builds a page from `source`.
    fn load_source(&self, source: Source) -> Page {
        #[cfg(feature = "scripts")]
        if self.scripts {
            return Page::from_source_with_scripts(
                source,
                &self.fetcher,
                Arc::clone(&self.text),
                self.viewport,
                self.visibility,
                self.observer.as_ref().map(|observer| &observer.0),
            );
        }
        Page::from_source(source, &self.fetcher, Arc::clone(&self.text))
    }
}

impl Default for PageLoader {
    fn default() -> Self {
        Self::new()
    }
}

/// Errors produced while loading a page by URL.
#[derive(Debug)]
pub enum LoadError {
    /// The document could not be fetched.
    Fetch(FetchError),
    /// The document has a type the engine cannot display.
    UnsupportedType { url: Url, mime: String },
}

impl fmt::Display for LoadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fetch(error) => error.fmt(formatter),
            Self::UnsupportedType { url, mime } => {
                write!(
                    formatter,
                    "cannot display `{url}`: unsupported type `{mime}`"
                )
            }
        }
    }
}

impl std::error::Error for LoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Fetch(error) => Some(error),
            Self::UnsupportedType { .. } => None,
        }
    }
}

impl From<FetchError> for LoadError {
    fn from(error: FetchError) -> Self {
        Self::Fetch(error)
    }
}

/// Returns the HTML to parse for a fetched document.
fn document_html(resource: &Resource) -> Result<String, LoadError> {
    let mime = resource.mime_type();
    match mime.as_deref() {
        None | Some("text/html" | "application/xhtml+xml") => {
            Ok(decode_html(resource.body(), resource.charset()))
        }
        Some(mime) if mime.starts_with("image/") && mime != "image/svg+xml" => {
            Ok(image_document(resource.url()))
        }
        Some(mime)
            if mime.starts_with("text/")
                || matches!(
                    mime,
                    "application/json" | "application/javascript" | "application/xml"
                ) =>
        {
            Ok(text_document(
                resource.url(),
                &decode_text(resource.body(), resource.charset()),
            ))
        }
        Some(mime) => Err(LoadError::UnsupportedType {
            url: resource.url().clone(),
            mime: mime.to_owned(),
        }),
    }
}

fn file_name(url: &Url) -> String {
    url.path_segments()
        .and_then(|mut segments| segments.next_back().map(str::to_owned))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| url.to_string())
}

/// A document that shows an image centred on a dark background.
fn image_document(url: &Url) -> String {
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{title}</title></head>\
         <body style=\"margin:0;background:#202124;display:flex;justify-content:center;\
         align-items:center;min-height:100vh\"><img src=\"{src}\" style=\"max-width:100%\">\
         </body></html>",
        title = escape_html(&file_name(url)),
        src = escape_html(url.as_str()),
    )
}

/// A document that shows plain text line by line. Leading and repeated
/// spaces are kept with no-break spaces, since `white-space: pre` is not
/// supported yet.
fn text_document(url: &Url, text: &str) -> String {
    let mut body = String::with_capacity(text.len() + text.len() / 8);
    for line in text.lines() {
        let mut previous_space = true;
        for ch in line.chars() {
            match ch {
                ' ' if previous_space => body.push('\u{a0}'),
                '\t' => body.push_str("\u{a0}\u{a0}\u{a0}\u{a0}"),
                _ => {
                    let escaped = escape_html(ch.encode_utf8(&mut [0; 4]));
                    body.push_str(&escaped);
                }
            }
            previous_space = ch == ' ' || ch == '\t';
        }
        body.push_str("<br>");
    }
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{title}</title></head>\
         <body style=\"margin:16px;font-size:14px;line-height:1.5\">{body}</body></html>",
        title = escape_html(&file_name(url)),
    )
}

fn escape_html(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}
