// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the page's URL, as the embedder gives it, says of the page:
//! whether it is a secure context. The URL comes serialized by a URL
//! parser: scheme and host in ASCII lowercase, an IPv4 address in dotted
//! decimal, an IPv6 one in brackets, the default port left out.

/// The scheme of `url` and its host and port, the user's name and
/// password left out; `None` for a URL without an authority.
fn authority(url: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = url.split_once(':')?;
    let rest = rest.strip_prefix("//")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    Some((scheme, authority))
}

/// The host of an authority, without its port.
fn host(authority: &str) -> &str {
    if authority.starts_with('[') {
        return authority
            .find(']')
            .map_or(authority, |end| &authority[..=end]);
    }
    authority
        .split_once(':')
        .map_or(authority, |(host, _)| host)
}

/// Whether a page at `url` is a secure context, as Chromium decides it
/// for a top-level page: `https:` and `wss:`, and `http:` or `ws:` on the
/// loopback (`localhost` and its subdomains, `127.0.0.0/8`, `[::1]`).
/// `None` for the other schemes (`file:`, `data:`, `about:`...), whose
/// answer is not checked.
pub(super) fn is_secure(url: &str) -> Option<bool> {
    let (scheme, authority) = authority(url)?;
    match scheme {
        "https" | "wss" => Some(true),
        "http" | "ws" => {
            let host = host(authority);
            let loopback_v4 = {
                let parts: Vec<&str> = host.split('.').collect();
                parts.len() == 4
                    && parts[0] == "127"
                    && parts
                        .iter()
                        .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
            };
            Some(
                host == "localhost"
                    || host.ends_with(".localhost")
                    || host == "[::1]"
                    || loopback_v4,
            )
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::is_secure;

    #[test]
    fn secure_contexts() {
        for (url, secure) in [
            ("https://www.youtube.com/", Some(true)),
            ("http://example.com/a?b#c", Some(false)),
            ("http://localhost:8765/x", Some(true)),
            ("http://a.localhost/", Some(true)),
            ("http://127.0.0.1/", Some(true)),
            ("http://127.2.3.4:81/", Some(true)),
            ("http://[::1]:81/", Some(true)),
            ("http://128.0.0.1/", Some(false)),
            ("http://localhost.example/", Some(false)),
            ("http://user:pass@localhost/", Some(true)),
            ("http://localhost@example.com/", Some(false)),
            ("wss://h/", Some(true)),
            ("file:///C:/a.html", None),
            ("about:blank", None),
            ("data:text/html,x", None),
        ] {
            assert_eq!(is_secure(url), secure, "{url}");
        }
    }
}
