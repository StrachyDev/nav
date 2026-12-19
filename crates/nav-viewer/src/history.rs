// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Session history: the back/forward list of one window.

use nav_engine::{FormSubmission, Url};

/// One visited document state.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub url: Url,
    /// The form submission that produced this entry, replayed on reload or
    /// back/forward. `None` for an ordinary URL navigation.
    pub submission: Option<FormSubmission>,
    /// Vertical scroll position to restore when coming back.
    pub scroll_y: f32,
}

/// A back/forward list with a current position.
#[derive(Debug, Default)]
pub struct History {
    entries: Vec<Entry>,
    index: usize,
}

impl History {
    /// Returns the current entry, if anything was visited.
    pub fn current(&self) -> Option<&Entry> {
        self.entries.get(self.index)
    }

    /// Remembers the scroll position of the current entry before leaving it.
    pub fn save_scroll(&mut self, scroll_y: f32) {
        if let Some(entry) = self.entries.get_mut(self.index) {
            entry.scroll_y = scroll_y;
        }
    }

    /// Adds `url` after the current entry, dropping the forward entries.
    pub fn push(&mut self, url: Url) {
        self.push_entry(Entry {
            url,
            submission: None,
            scroll_y: 0.0,
        });
    }

    /// Adds a submitted form after the current entry, keeping its body so a
    /// reload or a back/forward can replay it.
    pub fn push_submission(&mut self, submission: FormSubmission) {
        let url = submission.url.clone();
        self.push_entry(Entry {
            url,
            submission: Some(submission),
            scroll_y: 0.0,
        });
    }

    fn push_entry(&mut self, entry: Entry) {
        if !self.entries.is_empty() {
            self.entries.truncate(self.index + 1);
        }
        self.entries.push(entry);
        self.index = self.entries.len() - 1;
    }

    /// Replaces the URL of the current entry, for redirects and reloads.
    pub fn replace_url(&mut self, url: Url) {
        self.replace_entry(url, None);
    }

    /// Replaces the current entry with a form submission, for redirects.
    pub fn replace_submission(&mut self, submission: FormSubmission) {
        let url = submission.url.clone();
        self.replace_entry(url, Some(submission));
    }

    fn replace_entry(&mut self, url: Url, submission: Option<FormSubmission>) {
        match self.entries.get_mut(self.index) {
            Some(entry) => {
                entry.url = url;
                entry.submission = submission;
            }
            None => self.push_entry(Entry {
                url,
                submission,
                scroll_y: 0.0,
            }),
        }
    }

    pub fn can_go_back(&self) -> bool {
        !self.entries.is_empty() && self.index > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.index + 1 < self.entries.len()
    }

    /// Returns the index `delta` steps away, if it exists.
    pub fn offset(&self, delta: isize) -> Option<usize> {
        let target = self.index.checked_add_signed(delta)?;
        (target < self.entries.len()).then_some(target)
    }

    /// Returns the entry at `index`.
    pub fn get(&self, index: usize) -> Option<&Entry> {
        self.entries.get(index)
    }

    /// Moves to `index`, typically once its document has loaded.
    pub fn go_to(&mut self, index: usize) {
        if index < self.entries.len() {
            self.index = index;
        }
    }
}
