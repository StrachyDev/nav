// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Session history: the back/forward list of one window.

use nav_engine::Url;

/// One visited document state.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub url: Url,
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
        if !self.entries.is_empty() {
            self.entries.truncate(self.index + 1);
        }
        self.entries.push(Entry { url, scroll_y: 0.0 });
        self.index = self.entries.len() - 1;
    }

    /// Replaces the URL of the current entry, for redirects and reloads.
    pub fn replace_url(&mut self, url: Url) {
        match self.entries.get_mut(self.index) {
            Some(entry) => entry.url = url,
            None => self.push(url),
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn replaces_the_current_url() {
        let mut history = History::default();
        history.replace_url(url("first"));
        assert_eq!(history.current().expect("pushed").url, url("first"));
        history.replace_url(url("redirected"));
        assert_eq!(history.current().expect("replaced").url, url("redirected"));
        assert!(!history.can_go_back());
    }
}
