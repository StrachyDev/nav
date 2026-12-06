// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::string::FromUtf8Error;

/// A local source document whose contents are valid UTF-8.
///
/// Non-UTF-8 HTML encodings are not supported yet. Encoding detection will be
/// introduced with the HTML parser.
pub struct Source {
    path: PathBuf,
    text: String,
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

        Ok(Self { path, text })
    }

    /// Returns the path the source was loaded from.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns the decoded UTF-8 contents.
    pub fn text(&self) -> &str {
        &self.text
    }
}

impl fmt::Debug for Source {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Source")
            .field("path", &self.path)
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
