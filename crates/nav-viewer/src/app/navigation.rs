// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use nav_browser::ScriptedPage;
use nav_engine::{
    FormSubmission, LayoutTree, Page, ScrollableArea, TextEngine, Url, horizontal_scrollbar,
    vertical_scrollbar,
};

use crate::pages::{START_URL, error_page, start_page};

use super::ViewerApp;
use super::state::UserEvent;
use super::state::{Loading, NavigationKind, Request, Target};
use super::support::{address_text, same_document};

impl ViewerApp {
    pub(super) fn navigate(&mut self, url: Url, kind: NavigationKind) {
        self.navigate_target(Target::Url(url), kind);
    }

    /// Navigates to the result of a submitted form.
    pub(super) fn navigate_form(&mut self, submission: FormSubmission) {
        self.navigate_target(Target::Form(submission), NavigationKind::Push);
    }

    pub(super) fn navigate_target(&mut self, target: Target, kind: NavigationKind) {
        // Commit a field the person was typing before leaving the page.
        self.blur_form_field();
        let url = target.url();
        if !matches!(url.scheme(), "http" | "https" | "file" | "data" | "about") {
            self.show_status(format!("Liens « {}: » non pris en charge", url.scheme()));
            return;
        }

        // Fragment-only changes scroll within the current document. A form
        // always goes through the network, even when its action names this
        // same document.
        if matches!(target, Target::Url(_))
            && same_document(self.page().url(), url)
            && self.loading.is_none()
        {
            match kind {
                NavigationKind::Push if url.fragment().is_some() => {
                    self.history.save_scroll(self.scroll_y);
                    self.history.push(url.clone());
                    self.scroll_to_fragment(url.fragment().unwrap_or_default());
                    self.show_url(url);
                    return;
                }
                NavigationKind::Traverse(index) => {
                    self.history.save_scroll(self.scroll_y);
                    self.history.go_to(index);
                    if let Some(entry) = self.history.current().cloned() {
                        self.set_scroll_y(entry.scroll_y);
                        self.show_url(&entry.url);
                    }
                    return;
                }
                _ => {}
            }
        }

        let request = Request { target, kind };
        if request.target.url().as_str() == START_URL {
            let page = self
                .browser
                .load_html(request.target.url().clone(), start_page())
                .expect("the start page cannot fail to load");
            self.finish_load(request, Ok(page));
            return;
        }

        self.next_load_id += 1;
        let id = self.next_load_id;
        self.loading = Some(Loading {
            id,
            started: Instant::now(),
        });
        if !self.address.is_focused() {
            self.address.set_text(address_text(request.target.url()));
        }
        let browser = self.browser.clone();
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            let outcome = browser
                .load_request(&request.target.clone().into_request())
                .map_err(|error| error.to_string());
            // The window may be gone; nothing to do then.
            let _ = proxy.send_event(UserEvent::Loaded {
                id,
                request,
                outcome,
            });
        });
        self.request_redraw();
    }

    pub(super) fn finish_load(&mut self, request: Request, outcome: Result<ScriptedPage, String>) {
        self.loading = None;
        let page = outcome.unwrap_or_else(|reason| {
            eprintln!("nav-viewer: {reason}");
            let failed = request.target.url();
            self.browser
                .load_html(failed.clone(), error_page(failed.as_str(), &reason))
                .expect("an in-memory error page cannot fail to load")
        });
        let url = page.page().url().clone();

        // Keep the request's method and body, but the URL after redirects.
        let submission = match &request.target {
            Target::Form(form) => {
                let mut form = form.clone();
                form.url = url.clone();
                Some(form)
            }
            Target::Url(_) => None,
        };
        let same_page = self.history.current().is_some_and(|entry| entry.url == url);
        self.history.save_scroll(self.scroll_y);
        let restore = match request.kind {
            NavigationKind::Push => {
                // Following a link to the page already shown replaces it.
                match submission {
                    Some(form) if same_page => self.history.replace_submission(form),
                    Some(form) => self.history.push_submission(form),
                    None if same_page => self.history.replace_url(url.clone()),
                    None => self.history.push(url.clone()),
                }
                None
            }
            NavigationKind::Reload => {
                match submission {
                    Some(form) => self.history.replace_submission(form),
                    None => self.history.replace_url(url.clone()),
                }
                Some(self.scroll_y)
            }
            NavigationKind::Traverse(index) => {
                self.history.go_to(index);
                match submission {
                    Some(form) => self.history.replace_submission(form),
                    None => self.history.replace_url(url.clone()),
                }
                self.history.current().map(|entry| entry.scroll_y)
            }
        };

        self.page = page;
        self.script_clock = Instant::now();
        self.reported_console = 0;
        self.reported_errors = 0;
        self.reported_runtime_errors = 0;
        self.generation += 1;
        self.layout = None;
        self.page_canvas = None;
        self.scroll_y = 0.0;
        self.scroll_x.clear();
        self.scroll_x_version += 1;
        self.scroll_drag = None;
        self.hovered_link = None;
        self.pressed_link = None;
        self.focused_control = None;
        self.form_field.blur();
        self.hovered_node = None;
        self.active_node = None;
        self.pending_scroll = restore;
        self.pending_fragment = if restore.is_none() {
            url.fragment().map(str::to_owned)
        } else {
            None
        };
        self.show_url(&url);
        self.update_title();
        self.update_hover();
        self.report_scripts(true);
        self.request_redraw();
    }

    /// Prints what the scripts printed or failed to do since the last call,
    /// to the terminal when `script_log` is set, and summarizes it in the
    /// status bubble when `summarize` is set (on load).
    pub(super) fn report_scripts(&mut self, summarize: bool) {
        let console = self.page.console();
        if self.script_log {
            for line in &console[self.reported_console..] {
                eprintln!("nav-viewer: console: {line}");
            }
        }
        self.reported_console = console.len();

        let errors = self.page.errors();
        if self.script_log {
            for error in &errors[self.reported_errors..] {
                match &error.url {
                    Some(url) => eprintln!(
                        "nav-viewer: script {} ({url}): {}",
                        error.index, error.message
                    ),
                    None => eprintln!("nav-viewer: script {}: {}", error.index, error.message),
                }
            }
        }
        self.reported_errors = errors.len();

        let runtime = self.page.runtime_errors();
        if self.script_log {
            for error in &runtime[self.reported_runtime_errors..] {
                eprintln!("nav-viewer: script: {error}");
            }
        }
        self.reported_runtime_errors = runtime.len();

        if summarize && self.page.script_count() > 0 {
            let failed = errors.len() + runtime.len();
            let message = match (failed, self.script_log) {
                (0, _) => format!("{} script(s) exécuté(s)", self.page.script_count()),
                (failed, false) => format!(
                    "{} script(s), {failed} en erreur (--script-log)",
                    self.page.script_count()
                ),
                (failed, true) => {
                    format!("{} script(s), {failed} en erreur", self.page.script_count())
                }
            };
            self.show_status(message);
        }
    }
}
