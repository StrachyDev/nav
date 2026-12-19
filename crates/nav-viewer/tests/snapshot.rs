// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Headless composition of a whole browser frame (toolbar, page, status
//! bubble) through the same `compose_frame` the window uses, checked pixel
//! by pixel. Set `NAV_SNAPSHOT_DIR` to also write the
//! frames as PNG files for a visual review.

use std::collections::HashMap;
use std::sync::Arc;

use nav_engine::{PageLoader, Url};

use nav_viewer::address_bar::AddressBar;
use nav_viewer::chrome::{
    Chrome, ChromeLayout, ChromeState, ChromeTarget, FrameParts, compose_frame, render_status,
};
use nav_viewer::pages::{START_URL, start_page};

struct Snapshot {
    pixels: Vec<u32>,
    width: u32,
    height: u32,
}

impl Snapshot {
    fn pixel(&self, x: u32, y: u32) -> u32 {
        self.pixels[(y * self.width + x) as usize]
    }

    fn save(&self, name: &str) {
        let Some(dir) = std::env::var_os("NAV_SNAPSHOT_DIR") else {
            return;
        };
        let rgb: Vec<u8> = self
            .pixels
            .iter()
            .flat_map(|pixel| [(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8])
            .collect();
        image::save_buffer(
            std::path::Path::new(&dir).join(name),
            &rgb,
            self.width,
            self.height,
            image::ExtendedColorType::Rgb8,
        )
        .expect("write snapshot");
    }
}

/// Composes a frame the way `ViewerApp::render` does.
fn compose(
    width: u32,
    height: u32,
    scale: f32,
    state: &ChromeState<'_>,
    status: Option<&str>,
) -> Snapshot {
    let loader = PageLoader::offline();
    let mut page = loader.load_html(Url::parse(START_URL).expect("URL"), start_page());
    let text = Arc::new(page.text_engine().clone());
    let chrome_layout = ChromeLayout::new(width, scale);
    let viewport = (width, height - chrome_layout.height);
    let css_width = viewport.0 as f32 / scale;
    page.set_viewport_width(css_width);
    let layout = page.layout_with_viewport(css_width, viewport.1 as f32 / scale);
    let page_canvas =
        page.render_layout_zoomed(&layout, viewport.0, viewport.1, 0.0, &HashMap::new(), scale);

    let mut chrome = Chrome::new(Arc::clone(&text));
    let chrome_canvas = chrome.render(&chrome_layout, state);

    let bubble = status.map(|message| render_status(&text, message, width / 2, scale));
    let mut pixels = vec![0; (width * height) as usize];
    compose_frame(
        &mut pixels,
        width,
        height,
        &FrameParts {
            layout: &chrome_layout,
            state,
            chrome: &chrome_canvas,
            page: Some(&page_canvas),
            status: bubble.as_ref(),
        },
    );
    Snapshot {
        pixels,
        width,
        height,
    }
}

#[test]
fn composes_a_focused_toolbar_over_the_start_page() {
    let mut address = AddressBar::default();
    address.set_text("https://fr.wikipedia.org/wiki/Rust");
    address.focus_and_select_all();
    address.move_end(false);
    address.move_left(true, true);
    let state = ChromeState {
        address: &address,
        can_go_back: true,
        can_go_forward: false,
        loading: false,
        progress: 0.0,
        hover: Some(ChromeTarget::Back),
        pressed: None,
    };
    let snapshot = compose(900, 600, 1.0, &state, Some("https://example.com/"));
    snapshot.save("viewer-focused.png");

    let layout = ChromeLayout::new(900, 1.0);
    // Toolbar background and separator.
    assert_eq!(snapshot.pixel(890, 2), 0x00ff_ffff);
    assert_eq!(snapshot.pixel(890, layout.height - 1), 0x00da_dce0);
    // The focused field has an accent ring on its left edge.
    let ring_y = (layout.field.y + layout.field.height / 2.0) as u32;
    assert_eq!(snapshot.pixel(layout.field.x as u32, ring_y), 0x001a_73e8);
    // The hovered back button has a grey disc behind its arrow.
    assert_eq!(
        snapshot.pixel(layout.back.x as u32 + 4, layout.back.y as u32 + 16),
        0x00e8_eaed
    );
    // The start page background shows below the toolbar.
    assert_eq!(snapshot.pixel(20, layout.height + 20), 0x00f8_f9fa);
    // The status bubble sits in the bottom-left corner.
    assert_eq!(snapshot.pixel(2, 590), 0x00f1_f3f4);
}

#[test]
fn composes_a_scaled_toolbar_while_loading() {
    let mut address = AddressBar::default();
    address.set_text("https://example.com/");
    let state = ChromeState {
        address: &address,
        can_go_back: false,
        can_go_forward: true,
        loading: true,
        progress: 0.5,
        hover: None,
        pressed: None,
    };
    let snapshot = compose(1200, 800, 1.5, &state, None);
    snapshot.save("viewer-loading-150.png");

    let layout = ChromeLayout::new(1200, 1.5);
    assert_eq!(layout.height, 66);
    // The progress bar runs along the bottom of the toolbar.
    assert_eq!(snapshot.pixel(600, layout.height - 1), 0x001a_73e8);
    // The unfocused field is grey.
    assert_eq!(
        snapshot.pixel(layout.field.x as u32 + 40, layout.field.y as u32 + 3),
        0x00f1_f3f4
    );
}
