// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The file of `--script-report`: what became of each script of the page,
//! one tab-separated line per record, written as the scripts run, so that
//! a load that never ends, or that takes the process down, still names
//! the script that was running. `nav-corpus` reads it; `corpus/README.md`
//! describes the method.
//!
//! The lines, after a first line starting with `#`:
//!
//! - `target`, what `nav` was asked to load;
//! - one line per record, nine fields: what (`script`, `event`, `timers`,
//!   `setup`), the rank of the `<script>` element, its `src` or the name
//!   of the event or setup step, the bytes of its text, the outcome
//!   (`started`; `reported`, an exception of a listener or a timer that
//!   the engine reported before going on; `ran`, `failed`, `not-run`), the
//!   milliseconds it ran, the kind (of error: `Syntax`, `Unsupported`,
//!   `Limit`, `Uncaught`, `Internal`; or why it did not run: `module`,
//!   `nomodule`, `data-block`, `status`, `fetch`, `bad-url`, `realm`), the
//!   line and column of the error, and its message (or the detail of why
//!   it did not run);
//! - once loaded, `page`: the document's URL after redirects, its status,
//!   the bytes of its HTML and its title; or `error` and why it did not
//!   load;
//! - `end` and the milliseconds the load took.
//!
//! An empty field is unknown or does not apply. In a field, `\` is
//! written `\\`, a tab `\t`, a line feed `\n` and a carriage return `\r`.

use std::fs::File;
use std::io::{self, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use nav_engine::{NotRun, Page, ScriptObserver, ScriptOutcome, ScriptRecord, ScriptTask};

use crate::millis;

/// The first line of a report, which says its format.
const HEADER: &str = "# nav script report 1";

/// A report being written.
pub(crate) struct Report {
    writer: Arc<Mutex<Writer>>,
}

/// The file, and when the task that started last did.
struct Writer {
    file: File,
    started: Option<Instant>,
}

impl Writer {
    /// Writes `fields` as one line, at once, so that the line is whole
    /// even if the process dies after it.
    fn line(&mut self, fields: &[&str]) {
        let mut line = String::new();
        for (index, field) in fields.iter().enumerate() {
            if index > 0 {
                line.push('\t');
            }
            escape(field, &mut line);
        }
        line.push('\n');
        // A report that cannot be written shows as unfinished.
        let _ = self.file.write_all(line.as_bytes());
        let _ = self.file.flush();
    }

    fn record(&mut self, record: &ScriptRecord) {
        let (what, index, name, bytes) = match &record.task {
            ScriptTask::Element { index, src, bytes } => (
                "script",
                index.to_string(),
                src.clone().unwrap_or_default(),
                bytes.map(|bytes| bytes.to_string()).unwrap_or_default(),
            ),
            ScriptTask::Event(name) => ("event", String::new(), (*name).to_owned(), String::new()),
            ScriptTask::Timers => ("timers", String::new(), String::new(), String::new()),
            ScriptTask::Setup(name) => ("setup", String::new(), (*name).to_owned(), String::new()),
        };
        let elapsed = || {
            self.started
                .map(|started| format!("{:.1}", millis(started.elapsed())))
                .unwrap_or_default()
        };
        let (outcome, ms, kind, position, message) = match &record.outcome {
            ScriptOutcome::Started => {
                self.started = Some(Instant::now());
                (
                    "started",
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                )
            }
            ScriptOutcome::Reported(message) => (
                "reported",
                String::new(),
                "Uncaught".to_owned(),
                String::new(),
                message.clone(),
            ),
            ScriptOutcome::Ran => (
                "ran",
                elapsed(),
                String::new(),
                String::new(),
                String::new(),
            ),
            ScriptOutcome::Failed(error) => (
                "failed",
                elapsed(),
                format!("{:?}", error.kind()),
                error
                    .position()
                    .map(|(line, column)| format!("{line}:{column}"))
                    .unwrap_or_default(),
                error.message().to_owned(),
            ),
            ScriptOutcome::NotRun(reason) => {
                let (kind, detail) = match reason {
                    NotRun::Module => ("module", String::new()),
                    NotRun::NoModule => ("nomodule", String::new()),
                    NotRun::DataBlock(kind) => ("data-block", kind.clone()),
                    NotRun::Status(status) => ("status", status.to_string()),
                    NotRun::Fetch(error) => ("fetch", error.clone()),
                    NotRun::BadUrl => ("bad-url", String::new()),
                    NotRun::Realm => ("realm", String::new()),
                };
                (
                    "not-run",
                    String::new(),
                    kind.to_owned(),
                    String::new(),
                    detail,
                )
            }
        };
        if !matches!(
            record.outcome,
            ScriptOutcome::Started | ScriptOutcome::Reported(_)
        ) {
            self.started = None;
        }
        self.line(&[
            what, &index, &name, &bytes, outcome, &ms, &kind, &position, &message,
        ]);
    }
}

impl Report {
    /// Creates the report at `path` for a load of `target`.
    pub(crate) fn create(path: &Path, target: &str) -> io::Result<Self> {
        let file = File::create(path)?;
        let mut writer = Writer {
            file,
            started: None,
        };
        writer.line(&[HEADER]);
        writer.line(&["target", target]);
        Ok(Self {
            writer: Arc::new(Mutex::new(writer)),
        })
    }

    /// The observer that writes the records of the page's scripts.
    pub(crate) fn observer(&self) -> ScriptObserver {
        let writer = Arc::clone(&self.writer);
        Arc::new(move |record: &ScriptRecord| {
            if let Ok(mut writer) = writer.lock() {
                writer.record(record);
            }
        })
    }

    /// Ends the report: the page `nav` loaded, or why it did not, and how
    /// long the load took.
    pub(crate) fn finish(
        &self,
        loaded: &Result<Page, Box<dyn std::error::Error>>,
        elapsed: Duration,
    ) {
        let Ok(mut writer) = self.writer.lock() else {
            return;
        };
        match loaded {
            Ok(page) => {
                let status = page
                    .source()
                    .status()
                    .map(|status| status.to_string())
                    .unwrap_or_default();
                writer.line(&[
                    "page",
                    page.url().as_str(),
                    &status,
                    &page.source().text().len().to_string(),
                    &page.title().unwrap_or_default(),
                ]);
            }
            Err(error) => writer.line(&["error", &error.to_string()]),
        }
        writer.line(&["end", &format!("{:.1}", millis(elapsed))]);
    }
}

/// Appends `field` to `line`, with its backslashes, tabs and line breaks
/// escaped.
fn escape(field: &str, line: &mut String) {
    for ch in field.chars() {
        match ch {
            '\\' => line.push_str("\\\\"),
            '\t' => line.push_str("\\t"),
            '\n' => line.push_str("\\n"),
            '\r' => line.push_str("\\r"),
            ch => line.push(ch),
        }
    }
}
