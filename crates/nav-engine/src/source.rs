// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::string::FromUtf8Error;

use nav_net::{Url, file_url};

/// A decoded source document and the URL it was loaded from.
///
/// [`Source::load`] reads a local file that must be valid UTF-8, which keeps
/// the CLI and the tests strict. Documents fetched by [`crate::PageLoader`]
/// are decoded with the encoding rules of `nav-net` and built with
/// [`Source::from_text`].
pub struct Source {
    url: Url,
    path: Option<PathBuf>,
    text: String,
    /// The `Content-Security-Policy` values of the response it came in.
    security_policies: Vec<String>,
    /// The status of the response it came in, when it was fetched.
    status: Option<u16>,
}

impl Source {
    /// Loads `path` and verifies that its contents are valid UTF-8.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, SourceError> {
        let path = path.as_ref().to_path_buf();
        let bytes = fs::read(&path).map_err(|error| SourceError::Read {
            path: path.clone(),
            error,
        })?;
        let text = String::from_utf8(bytes).map_err(|error| SourceError::InvalidUtf8 {
            path: path.clone(),
            error,
        })?;
        let url = file_url(&path).ok_or_else(|| SourceError::Read {
            path: path.clone(),
            error: io::Error::new(io::ErrorKind::InvalidInput, "path has no file URL"),
        })?;

        Ok(Self {
            url,
            path: Some(path),
            text,
            security_policies: Vec::new(),
            status: None,
        })
    }

    /// Wraps already decoded text loaded from `url`.
    pub fn from_text(url: Url, text: impl Into<String>) -> Self {
        let path = if url.scheme() == "file" {
            url.to_file_path().ok()
        } else {
            None
        };
        Self {
            url,
            path,
            text: text.into(),
            security_policies: Vec::new(),
            status: None,
        }
    }

    /// The same source, from a response that came with these values of
    /// `Content-Security-Policy` headers (report-only ones included).
    pub fn with_security_policies(mut self, policies: Vec<String>) -> Self {
        self.security_policies = policies;
        self
    }

    /// The same source, from a response with this status: an HTTP status,
    /// or 200 for what `nav-net` read from a file or a `data:` URL.
    pub fn with_status(mut self, status: u16) -> Self {
        self.status = Some(status);
        self
    }

    /// Returns the status of the response the document came in, when a
    /// [`crate::PageLoader`] fetched it; `None` otherwise.
    pub fn status(&self) -> Option<u16> {
        self.status
    }

    /// Returns the `Content-Security-Policy` values of the response the
    /// document came in: none for a local file.
    pub fn security_policies(&self) -> &[String] {
        &self.security_policies
    }

    /// Returns the URL of the document.
    pub fn url(&self) -> &Url {
        &self.url
    }

    /// Returns the local path the source was read from, for `file:` sources.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Returns the decoded contents.
    pub fn text(&self) -> &str {
        &self.text
    }
}

impl fmt::Debug for Source {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Source")
            .field("url", &self.url.as_str())
            .field("bytes", &self.text.len())
            .finish()
    }
}

/// Errors produced while loading a source document.
#[derive(Debug)]
pub enum SourceError {
    /// The file could not be read.
    Read { path: PathBuf, error: io::Error },

    /// The file contents are not valid UTF-8.
    InvalidUtf8 { path: PathBuf, error: FromUtf8Error },
}

impl fmt::Display for SourceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { path, error } => {
                write!(formatter, "failed to read `{}`: {error}", path.display())
            }
            Self::InvalidUtf8 { path, error } => {
                write!(
                    formatter,
                    "`{}` is not valid UTF-8: {error}",
                    path.display()
                )
            }
        }
    }
}

impl std::error::Error for SourceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Read { error, .. } => Some(error),
            Self::InvalidUtf8 { error, .. } => Some(error),
        }
    }
}
