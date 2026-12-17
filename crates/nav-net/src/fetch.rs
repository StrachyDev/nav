// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fmt;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ureq::ResponseExt;
use ureq::tls::{TlsConfig, TlsProvider};
use url::Url;

use crate::data::decode_data_url;

/// The `User-Agent` sent with every HTTP request.
const USER_AGENT: &str = concat!(
    "Mozilla/5.0 (compatible; Nav/",
    env!("CARGO_PKG_VERSION"),
    ")"
);

/// What the engine can display, in order of preference.
const ACCEPT: &str =
    "text/html,application/xhtml+xml,text/css,image/png,image/jpeg,image/gif,image/webp,*/*;q=0.5";

/// Largest body read into memory for one resource.
const DEFAULT_BODY_LIMIT: u64 = 32 * 1024 * 1024;

/// The method of a resource request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

/// A resource request: an URL with the method, headers and body to send.
///
/// Only `http:` and `https:` use the method and body; other schemes are read
/// the same way as with [`Fetcher::fetch`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub url: Url,
    pub method: Method,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    /// Creates a GET request for `url`.
    pub fn get(url: Url) -> Self {
        Self {
            url,
            method: Method::Get,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    /// Creates a POST request carrying `body` with `content_type`.
    pub fn post(url: Url, content_type: impl Into<String>, body: impl Into<Vec<u8>>) -> Self {
        Self {
            url,
            method: Method::Post,
            headers: vec![("Content-Type".to_owned(), content_type.into())],
            body: body.into(),
        }
    }
}

/// Loads resources by URL.
///
/// An online fetcher shares one connection pool between clones, so it is
/// cheap to clone into worker threads.
#[derive(Clone)]
pub struct Fetcher {
    agent: Option<ureq::Agent>,
    body_limit: u64,
}

impl Fetcher {
    /// Creates a fetcher that can reach the network.
    pub fn new() -> Self {
        // `ring` builds with the platform C compiler alone, unlike `aws-lc-rs`
        // which also needs CMake/NASM on Windows. rustls deprecates it only
        // because it lacks post-quantum key exchange; X25519 and the P-curves
        // remain the classical TLS 1.2/1.3 baseline.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let tls = TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .unversioned_rustls_crypto_provider(Arc::new(provider))
            .build();
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .user_agent(USER_AGENT)
            // Error pages are still pages: let the caller decide.
            .http_status_as_error(false)
            .max_redirects(10)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(30)))
            .build()
            .into();
        Self {
            agent: Some(agent),
            body_limit: DEFAULT_BODY_LIMIT,
        }
    }

    /// Creates a fetcher that only reads `file:`, `data:` and `about:blank`.
    ///
    /// Network URLs fail with [`FetchError::Offline`]; tests and headless
    /// tools use it to stay deterministic.
    pub fn offline() -> Self {
        Self {
            agent: None,
            body_limit: DEFAULT_BODY_LIMIT,
        }
    }

    /// Returns whether this fetcher may open network connections.
    pub fn is_online(&self) -> bool {
        self.agent.is_some()
    }

    /// Fetches `url` and returns its bytes with their metadata.
    ///
    /// HTTP error statuses (404, 500, ...) are not errors: their body is
    /// returned so the page the server sent can be displayed.
    pub fn fetch(&self, url: &Url) -> Result<Resource, FetchError> {
        self.fetch_request(&Request::get(url.clone()))
    }

    /// Fetches `request`, returning its bytes with their metadata.
    ///
    /// Like [`Self::fetch`], HTTP error statuses are returned as resources so
    /// the page a server sent can be displayed.
    pub fn fetch_request(&self, request: &Request) -> Result<Resource, FetchError> {
        let url = &request.url;
        match url.scheme() {
            "file" => self.fetch_file(url),
            "data" => decode_data_url(url).ok_or_else(|| FetchError::InvalidDataUrl(url.clone())),
            "about" if url.path() == "blank" => Ok(Resource {
                url: url.clone(),
                status: 200,
                content_type: Some("text/html; charset=utf-8".to_owned()),
                body: Vec::new(),
            }),
            "http" | "https" => self.fetch_http(request),
            scheme => Err(FetchError::UnsupportedScheme(scheme.to_owned())),
        }
    }

    fn fetch_file(&self, url: &Url) -> Result<Resource, FetchError> {
        let path = url
            .to_file_path()
            .map_err(|()| FetchError::InvalidFileUrl(url.clone()))?;
        let io_error = |error| FetchError::Io {
            url: url.clone(),
            error,
        };
        let metadata = fs::metadata(&path).map_err(io_error)?;
        if metadata.is_dir() {
            return directory_listing(url, &path).map_err(io_error);
        }
        if metadata.len() > self.body_limit {
            return Err(FetchError::TooLarge {
                url: url.clone(),
                limit: self.body_limit,
            });
        }
        let body = fs::read(&path).map_err(io_error)?;
        Ok(Resource {
            url: url.clone(),
            status: 200,
            content_type: content_type_for_path(&path).map(str::to_owned),
            body,
        })
    }

    fn fetch_http(&self, request: &Request) -> Result<Resource, FetchError> {
        let url = &request.url;
        let Some(agent) = &self.agent else {
            return Err(FetchError::Offline(url.clone()));
        };
        // Fragments never travel over the wire.
        let mut request_url = url.clone();
        request_url.set_fragment(None);
        let mut response = match request.method {
            Method::Get => {
                let mut builder = agent.get(request_url.as_str()).header("Accept", ACCEPT);
                for (name, value) in &request.headers {
                    builder = builder.header(name, value);
                }
                builder
                    .call()
                    .map_err(|error| network_error(url, self.body_limit, error))?
            }
            Method::Post => {
                let mut builder = agent.post(request_url.as_str()).header("Accept", ACCEPT);
                for (name, value) in &request.headers {
                    builder = builder.header(name, value);
                }
                builder
                    .send(&request.body)
                    .map_err(|error| network_error(url, self.body_limit, error))?
            }
        };

        let status = response.status().as_u16();
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let mut final_url =
            Url::parse(&response.get_uri().to_string()).unwrap_or_else(|_| request_url.clone());
        if final_url.fragment().is_none() {
            final_url.set_fragment(url.fragment());
        }
        let body = response
            .body_mut()
            .with_config()
            .limit(self.body_limit)
            .read_to_vec()
            .map_err(|error| network_error(url, self.body_limit, error))?;

        Ok(Resource {
            url: final_url,
            status,
            content_type,
            body,
        })
    }
}

impl Default for Fetcher {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for Fetcher {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Fetcher")
            .field("online", &self.is_online())
            .field("body_limit", &self.body_limit)
            .finish()
    }
}

/// A fetched resource.
#[derive(Clone, PartialEq, Eq)]
pub struct Resource {
    pub(crate) url: Url,
    pub(crate) status: u16,
    pub(crate) content_type: Option<String>,
    pub(crate) body: Vec<u8>,
}

impl Resource {
    /// Creates a resource from its parts, for synthetic documents and tests.
    pub fn new(url: Url, status: u16, content_type: Option<String>, body: Vec<u8>) -> Self {
        Self {
            url,
            status,
            content_type,
            body,
        }
    }

    /// Returns the final URL, after redirects.
    pub fn url(&self) -> &Url {
        &self.url
    }

    /// Returns the HTTP status, or 200 for local resources.
    pub fn status(&self) -> u16 {
        self.status
    }

    /// Returns whether the status is in the 2xx range.
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// Returns the raw `Content-Type` value, if known.
    pub fn content_type(&self) -> Option<&str> {
        self.content_type.as_deref()
    }

    /// Returns the lowercase MIME essence (`text/html`), without parameters.
    pub fn mime_type(&self) -> Option<String> {
        let essence = self.content_type.as_deref()?.split(';').next()?.trim();
        (!essence.is_empty()).then(|| essence.to_ascii_lowercase())
    }

    /// Returns the `charset` parameter of the content type, if any.
    pub fn charset(&self) -> Option<&str> {
        self.content_type
            .as_deref()?
            .split(';')
            .skip(1)
            .find_map(|parameter| {
                let (name, value) = parameter.split_once('=')?;
                name.trim()
                    .eq_ignore_ascii_case("charset")
                    .then(|| value.trim().trim_matches(['"', '\'']))
            })
    }

    /// Returns the body bytes.
    pub fn body(&self) -> &[u8] {
        &self.body
    }

    /// Consumes the resource and returns its body.
    pub fn into_body(self) -> Vec<u8> {
        self.body
    }
}

impl fmt::Debug for Resource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Resource")
            .field("url", &self.url.as_str())
            .field("status", &self.status)
            .field("content_type", &self.content_type)
            .field("bytes", &self.body.len())
            .finish()
    }
}

/// Errors produced while fetching a resource.
#[derive(Debug)]
pub enum FetchError {
    /// The URL scheme is not supported (`ftp:`, `javascript:`, ...).
    UnsupportedScheme(String),
    /// A network URL was requested from an offline fetcher.
    Offline(Url),
    /// A `file:` URL does not name a local path.
    InvalidFileUrl(Url),
    /// A `data:` URL is malformed.
    InvalidDataUrl(Url),
    /// A local file could not be read.
    Io { url: Url, error: io::Error },
    /// The connection, TLS handshake or HTTP exchange failed.
    Network { url: Url, message: String },
    /// The body is larger than the fetcher accepts.
    TooLarge { url: Url, limit: u64 },
}

impl fmt::Display for FetchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedScheme(scheme) => {
                write!(formatter, "unsupported URL scheme `{scheme}:`")
            }
            Self::Offline(url) => write!(formatter, "network access is disabled for `{url}`"),
            Self::InvalidFileUrl(url) => write!(formatter, "`{url}` is not a local file path"),
            Self::InvalidDataUrl(url) => {
                let shown: String = url.as_str().chars().take(64).collect();
                write!(formatter, "malformed data URL `{shown}`")
            }
            Self::Io { url, error } => write!(formatter, "failed to read `{url}`: {error}"),
            Self::Network { url, message } => {
                write!(formatter, "failed to load `{url}`: {message}")
            }
            Self::TooLarge { url, limit } => {
                write!(formatter, "`{url}` is larger than {limit} bytes")
            }
        }
    }
}

impl std::error::Error for FetchError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { error, .. } => Some(error),
            _ => None,
        }
    }
}

/// Maps a transport failure to the error the caller sees.
fn network_error(url: &Url, limit: u64, error: ureq::Error) -> FetchError {
    match error {
        ureq::Error::BodyExceedsLimit(_) => FetchError::TooLarge {
            url: url.clone(),
            limit,
        },
        error => FetchError::Network {
            url: url.clone(),
            message: error.to_string(),
        },
    }
}

/// Guesses a content type from a file extension.
fn content_type_for_path(path: &Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "html" | "htm" => "text/html",
        "xhtml" => "application/xhtml+xml",
        "css" => "text/css",
        "txt" | "md" | "rs" | "toml" | "json" | "log" => "text/plain",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        _ => return None,
    })
}

/// Builds an HTML listing of a local directory, like other browsers do for
/// `file:` URLs, so local folders can be browsed with links.
fn directory_listing(url: &Url, path: &Path) -> io::Result<Resource> {
    let mut entries: Vec<(bool, String)> = fs::read_dir(path)?
        .filter_map(Result::ok)
        .map(|entry| {
            let is_dir = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
            (is_dir, entry.file_name().to_string_lossy().into_owned())
        })
        .collect();
    entries.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
    });

    // Relative links need the directory URL to end with a slash.
    let mut base = url.clone();
    if !base.path().ends_with('/') {
        let path = format!("{}/", base.path());
        base.set_path(&path);
    }
    let title = escape_html(&path.display().to_string());
    let mut html = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{title}</title>\
         <style>body{{font-family:sans-serif;margin:24px 32px;color:#1f2328}}\
         h1{{font-size:20px;font-weight:600;margin:0 0 16px}}\
         a{{color:#0b57d0;text-decoration:none}}\
         li{{list-style:none;padding:3px 0}}ul{{padding:0;margin:0}}\
         .dir{{font-weight:600}}</style></head><body><h1>Index de {title}</h1><ul>"
    );
    if path.parent().is_some() {
        html.push_str("<li class=\"dir\"><a href=\"../\">../</a></li>");
    }
    for (is_dir, name) in entries {
        let mut target = base.clone();
        let mut segments = name.clone();
        if is_dir {
            segments.push('/');
        }
        if let Ok(mut path_segments) = target.path_segments_mut() {
            path_segments.pop_if_empty().push(&name);
            if is_dir {
                path_segments.push("");
            }
        }
        let class = if is_dir { " class=\"dir\"" } else { "" };
        html.push_str(&format!(
            "<li{class}><a href=\"{}\">{}</a></li>",
            escape_html(target.as_str()),
            escape_html(&segments)
        ));
    }
    html.push_str("</ul></body></html>");
    Ok(Resource {
        url: base,
        status: 200,
        content_type: Some("text/html; charset=utf-8".to_owned()),
        body: html.into_bytes(),
    })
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
