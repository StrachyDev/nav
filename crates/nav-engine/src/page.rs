// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::path::Path;

use nav_dom::Document;
use nav_html::{ParsedDocument, QuirksMode, parse};

use crate::{Source, SourceError};

/// A local page that has been read and parsed into a DOM.
#[derive(Debug)]
pub struct Page {
    source: Source,
    parsed: ParsedDocument,
}

impl Page {
    /// Loads a local UTF-8 file and parses it as HTML5.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, SourceError> {
        let source = Source::load(path)?;
        let parsed = parse(source.text());

        Ok(Self { source, parsed })
    }

    /// Returns the source the page was loaded from.
    pub fn source(&self) -> &Source {
        &self.source
    }

    /// Returns the parsed document.
    pub fn document(&self) -> &Document {
        self.parsed.document()
    }

    /// Returns the document quirks mode.
    pub fn quirks_mode(&self) -> QuirksMode {
        self.parsed.quirks_mode()
    }

    /// Returns the recoverable HTML parse errors.
    pub fn parse_errors(&self) -> &[String] {
        self.parsed.errors()
    }
}
