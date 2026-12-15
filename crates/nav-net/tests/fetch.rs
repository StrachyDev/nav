// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::thread;

use nav_net::{FetchError, Fetcher, Url, file_url};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nav-net-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

/// Serves canned HTTP/1.1 responses on the loopback interface. Each entry is
/// `(path, raw response)`; unknown paths get a 404 with a small body.
fn serve(routes: Vec<(&'static str, String)>, requests: usize) -> Url {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let address = listener.local_addr().expect("local address");
    thread::spawn(move || {
        for stream in listener.incoming().take(requests) {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
            let mut request_line = String::new();
            if reader.read_line(&mut request_line).is_err() {
                continue;
            }
            // Drain the request headers.
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok() && line.trim_end() != "" {
                line.clear();
            }
            let path = request_line.split_whitespace().nth(1).unwrap_or("/");
            let response = routes
                .iter()
                .find(|(route, _)| *route == path)
                .map(|(_, response)| response.clone())
                .unwrap_or_else(|| {
                    "HTTP/1.1 404 Not Found\r\nContent-Type: text/html\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found"
                        .to_owned()
                });
            let _ = stream.write_all(response.as_bytes());
        }
    });
    Url::parse(&format!("http://{address}/")).expect("server URL")
}

fn ok(content_type: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

#[test]
fn fetches_local_files_with_a_guessed_type() {
    let dir = temp_dir("file");
    let path = dir.join("page.html");
    fs::write(&path, "<p>bonjour</p>").expect("write page");

    let resource = Fetcher::offline()
        .fetch(&file_url(&path).expect("file URL"))
        .expect("fetch file");
    assert_eq!(resource.body(), b"<p>bonjour</p>");
    assert_eq!(resource.mime_type().as_deref(), Some("text/html"));
    assert!(resource.is_success());
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn missing_files_are_io_errors() {
    let dir = temp_dir("missing");
    let url = file_url(dir.join("absent.html")).expect("file URL");
    let error = Fetcher::offline().fetch(&url).expect_err("missing file");
    assert!(matches!(error, FetchError::Io { .. }));
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn directories_are_listed_as_html() {
    let dir = temp_dir("listing");
    fs::write(dir.join("b.html"), "").expect("write file");
    fs::create_dir(dir.join("a dir")).expect("create sub dir");

    let resource = Fetcher::offline()
        .fetch(&file_url(&dir).expect("dir URL"))
        .expect("list directory");
    let html = String::from_utf8(resource.body().to_vec()).expect("utf-8 listing");
    assert!(resource.url().path().ends_with('/'));
    assert!(html.contains("a%20dir/\">a dir/</a>"), "{html}");
    assert!(html.contains("b.html\">b.html</a>"), "{html}");
    // Directories are listed first.
    assert!(html.find("a dir/").expect("dir") < html.find("b.html\">").expect("file"));
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn about_blank_is_an_empty_document() {
    let resource = Fetcher::offline()
        .fetch(&Url::parse("about:blank").expect("URL"))
        .expect("about:blank");
    assert!(resource.body().is_empty());
    assert_eq!(resource.mime_type().as_deref(), Some("text/html"));
}

#[test]
fn offline_fetchers_refuse_the_network() {
    let fetcher = Fetcher::offline();
    assert!(!fetcher.is_online());
    let error = fetcher
        .fetch(&Url::parse("https://example.com/").expect("URL"))
        .expect_err("offline");
    assert!(matches!(error, FetchError::Offline(_)));
}

#[test]
fn unsupported_schemes_are_rejected() {
    let error = Fetcher::offline()
        .fetch(&Url::parse("ftp://example.com/").expect("URL"))
        .expect_err("ftp");
    assert!(matches!(error, FetchError::UnsupportedScheme(scheme) if scheme == "ftp"));
}

#[test]
fn fetches_http_with_metadata() {
    let base = serve(
        vec![("/page", ok("text/html; charset=ISO-8859-1", "<p>hi</p>"))],
        1,
    );
    let url = base.join("page#section").expect("page URL");
    let resource = Fetcher::new().fetch(&url).expect("fetch page");
    assert_eq!(resource.status(), 200);
    assert_eq!(resource.body(), b"<p>hi</p>");
    assert_eq!(resource.mime_type().as_deref(), Some("text/html"));
    assert_eq!(resource.charset(), Some("ISO-8859-1"));
    // The fragment is kept on the resource URL but never sent.
    assert_eq!(resource.url().fragment(), Some("section"));
    assert!(resource.security_policies().is_empty());
}

#[test]
fn keeps_the_content_security_policies() {
    let body = "<p>hi</p>";
    let base = serve(
        vec![(
            "/page",
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Security-Policy: base-uri 'self'\r\nContent-Security-Policy-Report-Only: trusted-types a\r\ncontent-security-policy: require-trusted-types-for 'script'\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            ),
        )],
        1,
    );
    let resource = Fetcher::new()
        .fetch(&base.join("page").expect("URL"))
        .expect("fetch page");
    assert_eq!(
        resource.security_policies(),
        [
            "base-uri 'self'",
            "require-trusted-types-for 'script'",
            "trusted-types a"
        ]
    );
}

#[test]
fn follows_redirects_and_reports_the_final_url() {
    let base = serve(
        vec![
            (
                "/old",
                "HTTP/1.1 301 Moved Permanently\r\nLocation: /new\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
            ),
            ("/new", ok("text/html", "moved")),
        ],
        2,
    );
    let resource = Fetcher::new()
        .fetch(&base.join("old").expect("URL"))
        .expect("follow redirect");
    assert_eq!(resource.url().path(), "/new");
    assert_eq!(resource.body(), b"moved");
}

#[test]
fn http_errors_still_return_their_body() {
    let base = serve(Vec::new(), 1);
    let resource = Fetcher::new()
        .fetch(&base.join("missing").expect("URL"))
        .expect("404 is not a fetch error");
    assert_eq!(resource.status(), 404);
    assert!(!resource.is_success());
    assert_eq!(resource.body(), b"not found");
}

#[test]
fn connection_failures_are_network_errors() {
    // Bind then drop a listener to get a port nobody listens on.
    let port = TcpListener::bind("127.0.0.1:0")
        .expect("bind")
        .local_addr()
        .expect("address")
        .port();
    let url = Url::parse(&format!("http://127.0.0.1:{port}/")).expect("URL");
    let error = Fetcher::new().fetch(&url).expect_err("refused");
    assert!(matches!(error, FetchError::Network { .. }), "{error}");
}

/// The headers of a request: what pages read of the browser as
/// `navigator.userAgent` must be the `User-Agent` sent, and no language
/// is asked for, so that `navigator.language` has no value to agree with.
#[test]
fn requests_say_the_user_agent_and_no_language() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let address = listener.local_addr().expect("local address");
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("a request");
        let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
        let mut headers = Vec::new();
        let mut line = String::new();
        while reader.read_line(&mut line).is_ok() && line.trim_end() != "" {
            headers.push(line.trim_end().to_owned());
            line.clear();
        }
        let _ = stream.write_all(ok("text/plain", "ok").as_bytes());
        headers
    });
    let url = Url::parse(&format!("http://{address}/")).expect("server URL");
    Fetcher::new().fetch(&url).expect("fetch");
    let headers = server.join().expect("the server");
    let value = |name: &str| {
        headers.iter().find_map(|header| {
            let (key, value) = header.split_once(':')?;
            key.eq_ignore_ascii_case(name)
                .then(|| value.trim().to_owned())
        })
    };
    assert_eq!(value("user-agent").as_deref(), Some(nav_net::USER_AGENT));
    assert!(nav_net::USER_AGENT.starts_with("Mozilla/5.0 ("));
    // The brand and version pages read as `navigator.userAgentData` are
    // those the header names.
    assert!(
        nav_net::USER_AGENT.contains(&format!("; {}/{})", nav_net::BRAND, nav_net::VERSION)),
        "{}",
        nav_net::USER_AGENT
    );
    assert_eq!(value("accept-language"), None);
    assert_eq!(value("dnt"), None);
    assert_eq!(value("cookie"), None);
}
