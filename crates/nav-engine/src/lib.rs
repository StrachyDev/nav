// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Headless core of the Nav browser engine.
//!
//! The current foundation only exposes local UTF-8 source loading. HTML
//! parsing, styling, layout and rendering are intentionally out of scope.

mod source;

pub use source::{Source, SourceError};
