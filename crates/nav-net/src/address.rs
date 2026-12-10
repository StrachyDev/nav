// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Interpretation of what a person types in an address bar.

use std::fmt;
use std::path::{Path, PathBuf};

use url::Url;

/// The search page used when the input is not an address. DuckDuckGo's HTML
/// endpoint works without JavaScript, which Nav does not run.
const SEARCH_ENDPOINT: &str = "https://html.duckduckgo.com/html/";

/// Schemes accepted as-is from the address bar.
const KNOWN_SCHEMES: &[&str] = &["http", "https", "file", "data", "about"];

/// Converts a local path to a `file:` URL, making it absolute first.
pub fn file_url(path: impl AsRef<Path>) -> Option<Url> {
    let absolute = std::path::absolute(path.as_ref()).ok()?;
    if absolute.is_dir() {
        Url::from_directory_path(&absolute).ok()
    } else {
        Url::from_file_path(&absolute).ok()
    }
}

/// Builds the search URL for a query.
pub fn search_url(query: &str) -> Url {
    let mut url = Url::parse(SEARCH_ENDPOINT).expect("the search endpoint is a valid URL");
    url.query_pairs_mut().append_pair("q", query);
    url
}

/// Interprets address bar input, relative to `current_dir` for local paths.
///
/// - URLs with a known scheme are used as typed (`https://…`, `file:///…`,
///   `about:blank`, `data:…`);
/// - local paths (`C:\pages\a.html`, `/tmp/a.html`, `./a.html`, or any
///   existing relative path) become `file:` URLs;
/// - `localhost`, IP addresses and `host:port` default to `http://`;
/// - anything else that looks like a host name (`example.com/path`) gets
///   `https://`;
/// - the rest is searched for.
pub fn parse_address(input: &str, current_dir: Option<&Path>) -> Result<Url, AddressError> {
    let input = input.trim();
    if input.is_empty() {
        return Err(AddressError::Empty);
    }

    if looks_like_local_path(input) {
        let path = PathBuf::from(input);
        let path = match current_dir {
            Some(dir) if path.is_relative() => dir.join(path),
            _ => path,
        };
        return file_url(&path).ok_or_else(|| AddressError::InvalidPath(input.to_owned()));
    }

    if let Some((scheme, _)) = input.split_once(':')
        && KNOWN_SCHEMES
            .iter()
            .any(|known| known.eq_ignore_ascii_case(scheme))
    {
        return Url::parse(input).map_err(|error| AddressError::InvalidUrl {
            input: input.to_owned(),
            message: error.to_string(),
        });
    }

    // An existing relative path, such as `examples/demo.html`.
    if let Some(dir) = current_dir {
        let candidate = dir.join(input);
        if !input.contains("://") && candidate.exists() {
            return file_url(&candidate).ok_or_else(|| AddressError::InvalidPath(input.to_owned()));
        }
    }

    if input.contains(char::is_whitespace) {
        return Ok(search_url(input));
    }

    let host = host_part(input);
    let scheme = if is_local_host(host) { "http" } else { "https" };
    if (is_local_host(host) || looks_like_domain(host))
        && let Ok(url) = Url::parse(&format!("{scheme}://{input}"))
    {
        return Ok(url);
    }
    Ok(search_url(input))
}

/// Errors produced while interpreting address bar input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddressError {
    /// Nothing was typed.
    Empty,
    /// A path could not be turned into a `file:` URL.
    InvalidPath(String),
    /// Input with a known scheme is not a valid URL.
    InvalidUrl { input: String, message: String },
}

impl fmt::Display for AddressError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => formatter.write_str("empty address"),
            Self::InvalidPath(path) => write!(formatter, "`{path}` is not a valid local path"),
            Self::InvalidUrl { input, message } => {
                write!(formatter, "`{input}` is not a valid URL: {message}")
            }
        }
    }
}

impl std::error::Error for AddressError {}

fn looks_like_local_path(input: &str) -> bool {
    let bytes = input.as_bytes();
    // `C:\…` or `C:/…`: must be checked before URL parsing, which would read
    // the drive letter as a scheme.
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    drive
        || input.starts_with('/')
        || input.starts_with("\\\\")
        || input.starts_with("./")
        || input.starts_with("../")
        || input.starts_with(".\\")
        || input.starts_with("..\\")
}

/// Returns the `host[:port]` part of schemeless input.
fn host_part(input: &str) -> &str {
    let end = input.find(['/', '?', '#']).unwrap_or(input.len());
    &input[..end]
}

fn is_local_host(host_and_port: &str) -> bool {
    let host = strip_port(host_and_port);
    host.eq_ignore_ascii_case("localhost")
        || host.ends_with(".localhost")
        || host.parse::<std::net::Ipv4Addr>().is_ok()
        || (host.starts_with('[') && host.ends_with(']'))
}

fn looks_like_domain(host_and_port: &str) -> bool {
    let host = strip_port(host_and_port);
    let Some((_, tld)) = host.rsplit_once('.') else {
        return false;
    };
    !tld.is_empty()
        && tld.chars().all(|ch| ch.is_alphabetic())
        && host
            .chars()
            .all(|ch| ch.is_alphanumeric() || ch == '-' || ch == '.')
        && !host.starts_with('.')
        && !host.contains("..")
}

fn strip_port(host_and_port: &str) -> &str {
    if host_and_port.starts_with('[') {
        return host_and_port
            .find(']')
            .map_or(host_and_port, |end| &host_and_port[..=end]);
    }
    match host_and_port.rsplit_once(':') {
        Some((host, port)) if port.chars().all(|ch| ch.is_ascii_digit()) => host,
        _ => host_and_port,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(input: &str) -> String {
        parse_address(input, None).expect("parsed").to_string()
    }

    #[test]
    fn keeps_full_urls() {
        assert_eq!(
            address("https://example.com/a?b#c"),
            "https://example.com/a?b#c"
        );
        assert_eq!(address("about:blank"), "about:blank");
        assert_eq!(address("HTTP://Example.COM"), "http://example.com/");
    }

    #[test]
    fn adds_https_to_domains() {
        assert_eq!(address("example.com"), "https://example.com/");
        assert_eq!(
            address("fr.wikipedia.org/wiki/Rust"),
            "https://fr.wikipedia.org/wiki/Rust"
        );
    }

    #[test]
    fn uses_http_for_local_hosts() {
        assert_eq!(
            address("localhost:8000/index.html"),
            "http://localhost:8000/index.html"
        );
        assert_eq!(address("127.0.0.1"), "http://127.0.0.1/");
    }

    #[test]
    fn searches_everything_else() {
        let url = address("moteur de rendu rust");
        assert!(url.starts_with(SEARCH_ENDPOINT));
        assert!(url.contains("q=moteur+de+rendu+rust"));
        assert!(address("nav").starts_with(SEARCH_ENDPOINT));
    }

    #[test]
    fn rejects_empty_input() {
        assert_eq!(parse_address("   ", None), Err(AddressError::Empty));
    }

    #[test]
    fn turns_local_paths_into_file_urls() {
        let dir = std::env::temp_dir();
        let url = parse_address("./page.html", Some(&dir)).expect("parsed");
        assert_eq!(url.scheme(), "file");
        assert!(url.path().ends_with("/page.html"));
        assert_eq!(
            url.to_file_path().expect("file path"),
            std::path::absolute(dir.join("page.html")).expect("absolute")
        );
    }

    #[cfg(windows)]
    #[test]
    fn turns_drive_paths_into_file_urls() {
        assert_eq!(address(r"C:\pages\a.html"), "file:///C:/pages/a.html");
    }

    #[cfg(not(windows))]
    #[test]
    fn turns_absolute_paths_into_file_urls() {
        assert_eq!(address("/tmp/a.html"), "file:///tmp/a.html");
    }

    #[test]
    fn finds_existing_relative_paths() {
        let dir = std::env::temp_dir().join(format!("nav-net-address-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create dir");
        std::fs::write(dir.join("doc.html"), "<p>hi").expect("write file");
        let url = parse_address("doc.html", Some(&dir)).expect("parsed");
        assert_eq!(url.scheme(), "file");
        std::fs::remove_dir_all(&dir).expect("remove dir");
    }
}
