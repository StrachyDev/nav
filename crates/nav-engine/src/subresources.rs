// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Fetching and decoding of the stylesheets and images a document uses.
//!
//! Requests are I/O-bound, so they run on a few scoped worker threads; this
//! is the only place the engine uses threads. Results keep the request order,
//! so the outcome does not depend on scheduling.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use nav_css::StyleSheet;
use nav_layout::ImageData;
use nav_net::{Fetcher, Resource, Url, decode_text};

/// Most requests in flight at once.
const MAX_WORKERS: usize = 2;

/// A stylesheet or image to load.
pub(crate) struct SubresourceRequest {
    url: Url,
    stylesheet: bool,
}

impl SubresourceRequest {
    pub(crate) fn stylesheet(url: Url) -> Self {
        Self {
            url,
            stylesheet: true,
        }
    }

    pub(crate) fn image(url: Url) -> Self {
        Self {
            url,
            stylesheet: false,
        }
    }
}

/// The outcome of one request.
pub(crate) enum Loaded {
    Stylesheet(StyleSheet),
    Image(Arc<ImageData>),
    Failed,
}

impl Loaded {
    /// Takes the stylesheet out, leaving `Failed`; a stylesheet linked twice
    /// is applied once, as it is fetched once.
    pub(crate) fn take_stylesheet(&mut self) -> Option<StyleSheet> {
        match std::mem::replace(self, Self::Failed) {
            Self::Stylesheet(sheet) => Some(sheet),
            other => {
                *self = other;
                None
            }
        }
    }

    /// Returns the image, shared by every `<img>` that uses it.
    pub(crate) fn image(&self) -> Option<Arc<ImageData>> {
        match self {
            Self::Image(image) => Some(Arc::clone(image)),
            _ => None,
        }
    }
}

/// Fetches and decodes every request, returning results in request order.
pub(crate) fn fetch_subresources(
    fetcher: &Fetcher,
    requests: &[SubresourceRequest],
) -> Vec<Loaded> {
    if requests.len() <= 1 {
        return requests
            .iter()
            .map(|request| load(fetcher, request))
            .collect();
    }

    let next = AtomicUsize::new(0);
    let workers = requests.len().min(MAX_WORKERS);
    let mut results: Vec<(usize, Loaded)> = thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(request) = requests.get(index) else {
                            break;
                        };
                        done.push((index, load(fetcher, request)));
                    }
                    done
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().unwrap_or_default())
            .collect()
    });
    results.sort_by_key(|(index, _)| *index);

    // A worker that panicked loses its results; keep the indices aligned.
    let mut ordered: Vec<Loaded> = (0..requests.len()).map(|_| Loaded::Failed).collect();
    for (index, loaded) in results {
        ordered[index] = loaded;
    }
    ordered
}

fn load(fetcher: &Fetcher, request: &SubresourceRequest) -> Loaded {
    let resource = match fetch_resource(fetcher, &request.url) {
        Some(resource) => resource,
        None => return Loaded::Failed,
    };
    if request.stylesheet {
        load_stylesheet(&resource)
    } else {
        load_image(&resource)
    }
}

fn fetch_resource(fetcher: &Fetcher, url: &Url) -> Option<nav_net::Resource> {
    for attempt in 0..2 {
        let Ok(resource) = fetcher.fetch(url) else {
            if attempt == 0 {
                std::thread::sleep(std::time::Duration::from_millis(150));
                continue;
            }
            return None;
        };
        // Error pages are HTML, not the resource that was asked for.
        if resource.is_success() {
            return Some(resource);
        }
        let status = resource.status();
        let retryable = status == 429 || status == 503;
        if attempt == 0 && retryable {
            std::thread::sleep(std::time::Duration::from_millis(400));
            continue;
        }
        return None;
    }
    None
}

fn load_stylesheet(resource: &Resource) -> Loaded {
    if resource.mime_type().as_deref() == Some("text/html") {
        return Loaded::Failed;
    }
    let css = decode_text(resource.body(), resource.charset());
    Loaded::Stylesheet(StyleSheet::parse_owned(css))
}

fn load_image(resource: &Resource) -> Loaded {
    let mime = resource.mime_type();
    let bytes = resource.body();
    let is_svg = mime.as_deref() == Some("image/svg+xml")
        || bytes.starts_with(b"<?xml")
        || bytes.starts_with(b"<svg")
        || bytes.starts_with(b"<!DOCTYPE svg");
    if is_svg {
        return load_svg(bytes);
    }
    let Ok(decoded) = image::load_from_memory(bytes) else {
        return Loaded::Failed;
    };
    let decoded = decoded.to_rgba8();
    let (width, height) = decoded.dimensions();
    if width == 0 || height == 0 {
        return Loaded::Failed;
    }
    Loaded::Image(Arc::new(ImageData {
        width,
        height,
        pixels: decoded.into_raw().into(),
    }))
}

fn load_svg(bytes: &[u8]) -> Loaded {
    let options = resvg::usvg::Options::default();
    let Ok(tree) = resvg::usvg::Tree::from_data(bytes, &options) else {
        return Loaded::Failed;
    };
    let size = tree.size().to_int_size();
    let mut width = size.width();
    let mut height = size.height();
    // Icons sometimes lack an intrinsic size; give them a sane fallback.
    if width == 0 || height == 0 {
        width = 64;
        height = 64;
    }
    let Some(mut pixmap) = resvg::tiny_skia::Pixmap::new(width, height) else {
        return Loaded::Failed;
    };
    let transform = resvg::tiny_skia::Transform::from_scale(
        width as f32 / size.width().max(1) as f32,
        height as f32 / size.height().max(1) as f32,
    );
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Loaded::Image(Arc::new(ImageData {
        width,
        height,
        pixels: pixmap.take().into(),
    }))
}
