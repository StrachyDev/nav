// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

use nav_net::{FetchError, Fetcher, Request, Url, file_url};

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

/// One request received by [`serve_capture`].
#[derive(Debug, PartialEq, Eq)]
struct Captured {
    method: String,
    path: String,
    content_type: Option<String>,
    body: String,
}

/// Serves a canned response while recording what the client sent.
fn serve_capture(requests: usize) -> (Url, Arc<Mutex<Vec<Captured>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let address = listener.local_addr().expect("local address");
    let captured = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&captured);
    thread::spawn(move || {
        for stream in listener.incoming().take(requests) {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
            let mut request_line = String::new();
            if reader.read_line(&mut request_line).is_err() {
                continue;
            }
            let mut words = request_line.split_whitespace();
            let method = words.next().unwrap_or("").to_owned();
            let path = words.next().unwrap_or("/").to_owned();
            let mut content_length = 0usize;
            let mut content_type = None;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() || line.trim_end().is_empty() {
                    break;
                }
                let Some((name, value)) = line.trim_end().split_once(':') else {
                    continue;
                };
                match name.trim().to_ascii_lowercase().as_str() {
                    "content-length" => content_length = value.trim().parse().unwrap_or(0),
                    "content-type" => content_type = Some(value.trim().to_owned()),
                    _ => {}
                }
            }
            let mut body = vec![0u8; content_length];
            let _ = reader.read_exact(&mut body);
            sink.lock().expect("capture lock").push(Captured {
                method,
                path,
                content_type,
                body: String::from_utf8_lossy(&body).into_owned(),
            });
            let response = ok("text/html", "<p>ok</p>");
            let _ = stream.write_all(response.as_bytes());
        }
    });
    (
        Url::parse(&format!("http://{address}/")).expect("server URL"),
        captured,
    )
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
fn posts_a_body_with_its_content_type() {
    let (url, captured) = serve_capture(1);
    let request = Request::post(url, "application/x-www-form-urlencoded", "name=Nav&lang=fr");
    let resource = Fetcher::new().fetch_request(&request).expect("POST");
    assert_eq!(resource.body(), b"<p>ok</p>");

    let log = captured.lock().expect("capture lock");
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].method, "POST");
    assert_eq!(log[0].path, "/");
    assert_eq!(
        log[0].content_type.as_deref(),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(log[0].body, "name=Nav&lang=fr");
}

#[test]
fn offline_fetchers_refuse_post_requests() {
    let url = Url::parse("https://example.com/submit").expect("URL");
    let error = Fetcher::offline()
        .fetch_request(&Request::post(url, "text/plain", "hello"))
        .expect_err("offline");
    assert!(matches!(error, FetchError::Offline(_)));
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
