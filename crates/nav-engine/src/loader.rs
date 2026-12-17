// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fmt;
use std::sync::Arc;

use nav_html::ParsedDocument;
use nav_net::{FetchError, Fetcher, Request, Resource, Url, decode_html, decode_text};
use nav_text::TextEngine;

use crate::{DEFAULT_VIEWPORT_WIDTH, Page, Source};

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
        }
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
        self.load_request(&Request::get(url.clone()))
    }

    /// Fetches `request` and builds a page from it.
    ///
    /// A form submission uses this instead of [`Self::load`] so its method,
    /// headers and body reach the network.
    pub fn load_request(&self, request: &Request) -> Result<Page, LoadError> {
        self.load_request_with_viewport(request, DEFAULT_VIEWPORT_WIDTH)
    }

    /// Fetches `url` and computes styles for `viewport_width`.
    pub fn load_with_viewport(&self, url: &Url, viewport_width: f32) -> Result<Page, LoadError> {
        self.load_request_with_viewport(&Request::get(url.clone()), viewport_width)
    }

    /// Fetches `request` and computes styles for `viewport_width`.
    pub fn load_request_with_viewport(
        &self,
        request: &Request,
        viewport_width: f32,
    ) -> Result<Page, LoadError> {
        let resource = self.fetcher.fetch_request(request)?;
        let html = document_html(&resource)?;
        Ok(self.load_html_with_viewport(resource.url().clone(), html, viewport_width))
    }

    /// Builds a page from HTML that is already in memory, such as an error
    /// page, resolving its subresources against `url`.
    pub fn load_html(&self, url: Url, html: impl Into<String>) -> Page {
        self.load_html_with_viewport(url, html, DEFAULT_VIEWPORT_WIDTH)
    }

    /// Builds a page from in-memory HTML and computes styles for
    /// `viewport_width`.
    pub fn load_html_with_viewport(
        &self,
        url: Url,
        html: impl Into<String>,
        viewport_width: f32,
    ) -> Page {
        Page::from_source_with_viewport(
            Source::from_text(url, html),
            &self.fetcher,
            Arc::clone(&self.text),
            viewport_width,
        )
    }

    /// Fetches `url` and returns its decoded source, without parsing it.
    ///
    /// This lets a host parse the document once and run its scripts before
    /// handing the same tree to [`Page::from_parsed`].
    pub fn fetch_source(&self, url: &Url) -> Result<Source, LoadError> {
        self.fetch_source_request(&Request::get(url.clone()))
    }

    /// Fetches `request` and returns its decoded source, without parsing it.
    pub fn fetch_source_request(&self, request: &Request) -> Result<Source, LoadError> {
        let resource = self.fetcher.fetch_request(request)?;
        let html = document_html(&resource)?;
        Ok(Source::from_text(resource.url().clone(), html))
    }

    /// Builds a page from a document already parsed, and possibly changed by
    /// scripts, sharing this loader's fetcher and fonts.
    pub fn load_parsed(&self, source: Source, parsed: ParsedDocument) -> Page {
        self.load_parsed_with_viewport(source, parsed, DEFAULT_VIEWPORT_WIDTH)
    }

    /// Builds a page from an already parsed document and computes styles for
    /// `viewport_width`.
    pub fn load_parsed_with_viewport(
        &self,
        source: Source,
        parsed: ParsedDocument,
        viewport_width: f32,
    ) -> Page {
        Page::from_parsed_with_viewport(
            source,
            parsed,
            &self.fetcher,
            Arc::clone(&self.text),
            viewport_width,
        )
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
