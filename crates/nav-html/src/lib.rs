// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! HTML5 parsing for the Nav browser engine.
//!
//! Parsing is delegated to [`html5ever`](https://crates.io/crates/html5ever)
//! and the resulting nodes are stored in a [`nav_dom::Document`]. The parser
//! is total: malformed input still produces a tree, with recoverable messages
//! available through [`ParsedDocument::errors`].

mod sink;

use std::fmt;

use html5ever::tendril::TendrilSink;
use html5ever::{ParseOpts, parse_document};
use nav_dom::Document;

/// Document compatibility mode selected while parsing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuirksMode {
    /// Full quirks mode.
    Quirks,
    /// Almost standards mode.
    LimitedQuirks,
    /// Standards mode.
    NoQuirks,
}

impl QuirksMode {
    /// Returns the lowercase name used in diagnostics.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Quirks => "quirks",
            Self::LimitedQuirks => "limited-quirks",
            Self::NoQuirks => "no-quirks",
        }
    }
}

impl fmt::Display for QuirksMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl From<html5ever::interface::QuirksMode> for QuirksMode {
    fn from(mode: html5ever::interface::QuirksMode) -> Self {
        match mode {
            html5ever::interface::QuirksMode::Quirks => Self::Quirks,
            html5ever::interface::QuirksMode::LimitedQuirks => Self::LimitedQuirks,
            html5ever::interface::QuirksMode::NoQuirks => Self::NoQuirks,
        }
    }
}

/// A document produced by the HTML parser.
#[derive(Debug)]
pub struct ParsedDocument {
    pub(crate) document: Document,
    pub(crate) errors: Vec<String>,
    pub(crate) quirks_mode: QuirksMode,
}

impl ParsedDocument {
    /// Returns the parsed document.
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Returns the parsed document for in-place edits, such as a form field
    /// value typed by the host.
    pub fn document_mut(&mut self) -> &mut Document {
        &mut self.document
    }

    /// Consumes the result and returns the parsed document.
    pub fn into_document(self) -> Document {
        self.document
    }

    /// Rebuilds a parsed document around `document`, with the errors and
    /// quirks mode the parser reported for it.
    ///
    /// A host that runs scripts uses this to keep the document's metadata
    /// when it hands the mutated tree back to the engine.
    pub fn from_parts(
        document: Document,
        errors: Vec<String>,
        quirks_mode: QuirksMode,
    ) -> ParsedDocument {
        Self {
            document,
            errors,
            quirks_mode,
        }
    }

    /// Returns the recoverable parse errors reported by `html5ever`.
    pub fn errors(&self) -> &[String] {
        &self.errors
    }

    /// Returns the document quirks mode.
    pub fn quirks_mode(&self) -> QuirksMode {
        self.quirks_mode
    }
}

/// Options controlling HTML parsing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParseOptions {
    /// Whether the scripting flag is enabled.
    ///
    /// With scripting disabled, the contents of `<noscript>` are parsed as a
    /// normal subtree. Nav does not execute JavaScript yet, so this is the
    /// default.
    pub scripting_enabled: bool,
}

impl ParseOptions {
    /// Sets whether the scripting flag is enabled.
    pub fn scripting_enabled(mut self, enabled: bool) -> Self {
        self.scripting_enabled = enabled;
        self
    }
}

/// Parses an HTML document from UTF-8 text.
pub fn parse(text: &str) -> ParsedDocument {
    parse_with_options(text, ParseOptions::default())
}

/// Parses `text` as the HTML fragment parsing algorithm does for a context
/// element named `context` in the HTML namespace, as `innerHTML` does: the
/// nodes it makes are the children of the returned document's root
/// element.
pub fn parse_fragment(text: &str, context: &str, options: ParseOptions) -> ParsedDocument {
    let mut opts = ParseOpts::default();
    opts.tree_builder.scripting_enabled = options.scripting_enabled;
    let name = html5ever::QualName::new(
        None,
        html5ever::ns!(html),
        html5ever::LocalName::from(context),
    );
    html5ever::parse_fragment(
        sink::DomSink::new(),
        opts,
        name,
        Vec::new(),
        options.scripting_enabled,
    )
    .one(text)
}

/// Parses an HTML document from UTF-8 text with explicit options.
pub fn parse_with_options(text: &str, options: ParseOptions) -> ParsedDocument {
    let mut opts = ParseOpts::default();
    opts.tree_builder.scripting_enabled = options.scripting_enabled;
    parse_document(sink::DomSink::new(), opts).one(text)
}
