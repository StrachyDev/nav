// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use nav_viewer::pages::{error_page, start_page};

#[test]
fn error_pages_escape_their_inputs() {
    let html = error_page("https://example.com/<script>", "a \"b\" & c");
    assert!(html.contains("https://example.com/&lt;script&gt;"));
    assert!(html.contains("a &quot;b&quot; &amp; c"));
    assert!(!html.contains("<script>"));
}

#[test]
fn start_page_has_a_title() {
    assert!(start_page().contains("<title>Nouvel onglet</title>"));
}
