// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Resource loading for the Nav browser engine.
//!
//! This crate turns URLs into bytes and bytes into text:
//!
//! - [`Fetcher`] loads `file:`, `data:`, `about:blank` and, when it is online,
//!   `http:`/`https:` resources (HTTP/1.1 via `ureq`, TLS via `rustls`);
//! - [`decode_html`] and [`decode_text`] apply the byte-order mark, the
//!   transport charset and in-document declarations before decoding;
//! - [`parse_address`] interprets what a person types in an address bar.
//!
//! The engine stays testable offline: [`Fetcher::offline`] never opens a
//! socket and refuses network URLs with [`FetchError::Offline`].

mod address;
mod data;
mod decode;
mod fetch;

pub use address::{AddressError, file_url, parse_address, search_url};
pub use decode::{decode_html, decode_text};
pub use fetch::{BRAND, FetchError, Fetcher, Resource, USER_AGENT, VERSION};
pub use url::Url;
