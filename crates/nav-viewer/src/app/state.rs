// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::time::Instant;

use nav_browser::ScriptedPage;
use nav_engine::{FormSubmission, Method, NodeId, Url};

/// Messages sent to the event loop by loading threads.
pub enum UserEvent {
    Loaded {
        id: u64,
        request: Request,
        outcome: Result<ScriptedPage, String>,
    },
}

/// What a navigation loads: an URL, or the result of a form submission.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Url(Url),
    Form(FormSubmission),
}

impl Target {
    /// The document URL shown in the address bar and used for history.
    pub(super) fn url(&self) -> &Url {
        match self {
            Self::Url(url) => url,
            Self::Form(submission) => &submission.url,
        }
    }

    /// The request a loading thread sends to the browser.
    pub(super) fn into_request(self) -> nav_engine::Request {
        match self {
            Self::Url(url) => nav_engine::Request::get(url),
            Self::Form(submission) if submission.method == Method::Get => {
                nav_engine::Request::get(submission.url)
            }
            Self::Form(submission) => nav_engine::Request::post(
                submission.url,
                submission.content_type.unwrap_or_default(),
                submission.body,
            ),
        }
    }
}

/// A navigation in progress.
#[derive(Clone, Debug)]
pub struct Request {
    pub(super) target: Target,
    pub(super) kind: NavigationKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NavigationKind {
    /// A new history entry (typed address, link).
    Push,
    /// The current entry again, keeping the scroll position.
    Reload,
    /// An existing history entry (back, forward).
    Traverse(usize),
}

pub(super) struct Loading {
    pub(super) id: u64,
    pub(super) started: Instant,
}

/// The scrollbar currently being dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ScrollTarget {
    Page,
    Area(NodeId),
}

/// A scrollbar drag, in device pixels of the page canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ScrollDrag {
    pub(super) target: ScrollTarget,
    pub(super) start: (f32, f32),
    pub(super) start_scroll: f32,
    pub(super) max_scroll: f32,
    pub(super) track_length: f32,
    pub(super) thumb_length: f32,
}

/// Maps mouse movement along a scrollbar track to a new scroll offset.
pub fn drag_scroll(
    origin: f32,
    delta: f32,
    max_scroll: f32,
    track_length: f32,
    thumb_length: f32,
) -> f32 {
    let usable = (track_length - thumb_length).max(1.0);
    (origin + delta * max_scroll / usable).clamp(0.0, max_scroll)
}

/// Everything that decides how the page canvas looks; the canvas is reused
/// while it does not change, so typing in the address bar or hovering the
/// toolbar does not repaint the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PaintKey {
    pub(super) generation: u64,
    pub(super) size: (u32, u32),
    pub(super) zoom: f32,
    pub(super) scroll_y: f32,
    pub(super) scroll_x_version: u64,
}
