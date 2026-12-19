// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_engine::{FormSubmission, Method, Url};
use nav_viewer::history::History;

fn url(path: &str) -> Url {
    Url::parse(&format!("https://example.com/{path}")).expect("URL")
}

#[test]
fn starts_empty() {
    let history = History::default();
    assert!(history.current().is_none());
    assert!(!history.can_go_back());
    assert!(!history.can_go_forward());
    assert_eq!(history.offset(-1), None);
}

#[test]
fn walks_back_and_forward() {
    let mut history = History::default();
    history.push(url("a"));
    history.push(url("b"));
    history.push(url("c"));
    assert!(history.can_go_back());
    assert!(!history.can_go_forward());

    let back = history.offset(-1).expect("back");
    history.go_to(back);
    assert_eq!(history.current().expect("current").url, url("b"));
    assert!(history.can_go_forward());
    assert_eq!(history.offset(1), Some(2));
    assert_eq!(history.offset(2), None);
}

#[test]
fn pushing_drops_forward_entries() {
    let mut history = History::default();
    history.push(url("a"));
    history.push(url("b"));
    history.go_to(0);
    history.push(url("c"));
    assert!(!history.can_go_forward());
    assert_eq!(history.get(1).expect("entry").url, url("c"));
    assert!(history.get(2).is_none());
}

#[test]
fn keeps_scroll_positions_per_entry() {
    let mut history = History::default();
    history.push(url("a"));
    history.save_scroll(240.0);
    history.push(url("b"));
    assert_eq!(history.current().expect("b").scroll_y, 0.0);
    history.go_to(0);
    assert_eq!(history.current().expect("a").scroll_y, 240.0);
}

#[test]
fn replays_a_submission_on_back_and_forward() {
    let mut history = History::default();
    history.push(url("a"));
    let submission = FormSubmission {
        url: url("result"),
        method: Method::Post,
        content_type: Some("application/x-www-form-urlencoded".to_owned()),
        body: b"name=Nav".to_vec(),
    };
    history.push_submission(submission.clone());

    let entry = history.current().expect("submitted entry");
    assert_eq!(entry.submission.as_ref(), Some(&submission));
    let back = history.offset(-1).expect("back");
    history.go_to(back);
    assert_eq!(history.current().expect("back entry").submission, None);
    history.go_to(1);
    assert_eq!(
        history.current().expect("forward entry").submission,
        Some(submission)
    );
}

#[test]
fn replaces_the_current_url() {
    let mut history = History::default();
    history.replace_url(url("first"));
    assert_eq!(history.current().expect("pushed").url, url("first"));
    history.replace_url(url("redirected"));
    assert_eq!(history.current().expect("replaced").url, url("redirected"));
    assert!(!history.can_go_back());
}
