// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::path::Path;

use nav_engine::{Url, file_url, parse_address};

use crate::pages::START_URL;

/// Returns whether two URLs name the same document, ignoring fragments.
pub fn same_document(a: &Url, b: &Url) -> bool {
    let mut a = a.clone();
    let mut b = b.clone();
    a.set_fragment(None);
    b.set_fragment(None);
    a == b
}

/// What the address bar shows for a URL. The start page shows the
/// placeholder instead of its internal address.
pub fn address_text(url: &Url) -> String {
    if url.as_str() == START_URL {
        String::new()
    } else {
        url.to_string()
    }
}

/// Resolves the command-line argument to the first URL to open. Existing
/// paths and names that look like files open locally; anything else is
/// read like address bar input.
pub fn start_url(target: Option<&str>, current_dir: Option<&Path>) -> Result<Url, String> {
    let Some(target) = target else {
        return Url::parse(START_URL).map_err(|error| error.to_string());
    };
    let path = Path::new(target);
    let file_like = [".html", ".htm", ".xhtml", ".txt"]
        .iter()
        .any(|extension| target.to_ascii_lowercase().ends_with(extension));
    let has_scheme =
        target.contains("://") || target.starts_with("about:") || target.starts_with("data:");
    if path.exists() || (file_like && !has_scheme) {
        let path = match current_dir {
            Some(dir) if path.is_relative() => dir.join(path),
            _ => path.to_path_buf(),
        };
        return file_url(&path).ok_or_else(|| format!("`{target}` is not a valid path"));
    }
    parse_address(target, current_dir).map_err(|error| error.to_string())
}
