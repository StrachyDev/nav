// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The scripts of a page, with the `scripts` feature: invariant 7 of
//! `docs/compilation.md` lets the engine run them only as an option, off
//! by default, until its static cache is done.
//!
//! The classic `<script>` elements of the document, inline or fetched with
//! `src`, run in document order in a `nav-dom-js` page once the document
//! is parsed; then `DOMContentLoaded` fires at the document, `load` at
//! the window, and the timers due at once run. A browser runs a classic script as the parser
//! reaches it, so a script that reads the elements after it, or writes the
//! document, behaves differently here. Module scripts and data blocks are
//! skipped. The page keeps its realm: a click runs its listeners, and the
//! document they leave replaces the page's.
//!
//! What becomes of each script, and of the setup, events and timers
//! around them, is kept as [`ScriptRecord`]s, and told to a
//! [`ScriptObserver`] as the scripts run: what measures how much of the
//! web Nav runs (`corpus/README.md`).

use std::fmt;
use std::sync::Arc;

use nav_dom::{Document, HTML_NAMESPACE, NodeData, NodeId};
use nav_net::{Fetcher, Url, decode_text};

/// The realm of a page and what its scripts printed.
#[derive(Debug)]
pub(crate) struct Scripts {
    page: nav_dom_js::Page,
    output: Vec<String>,
}

/// What became of one script of a page, or of a step around the scripts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptRecord {
    /// What ran, or should have.
    pub task: ScriptTask,
    /// What became of it.
    pub outcome: ScriptOutcome,
}

/// What a [`ScriptRecord`] is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptTask {
    /// A `<script>` element of the document.
    Element {
        /// Its rank among the HTML `<script>` elements of the document, in
        /// tree order, from 0: data blocks and skipped scripts count.
        index: usize,
        /// Its `src`, resolved against the document's base URL, or as
        /// written when it does not resolve; `None` for an inline script.
        src: Option<String>,
        /// The length of its text in bytes, once decoded to UTF-8, when the
        /// engine has it: not for a script it did not fetch.
        bytes: Option<usize>,
    },
    /// The listeners of an event the engine fires once the scripts have
    /// run: `DOMContentLoaded` at the document, then `load` at the window.
    Event(&'static str),
    /// The timers and tasks due at once, after `load`.
    Timers,
    /// A step of the page's setup, before its scripts: `realm` (starting
    /// the page's realm), `response`, `navigator`, `visibility`,
    /// `viewport`.
    Setup(&'static str),
}

/// What became of a [`ScriptTask`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptOutcome {
    /// It is about to run. Only a [`ScriptObserver`] hears it, before the
    /// task runs, so that a run that never ends, or that takes the process
    /// down, names what was running; the page keeps the outcome alone.
    Started,
    /// It threw an exception where the engine goes on, such as in an event
    /// listener or a timer, which the engine reported as a browser's
    /// console shows it, and it went on: this is the message, from a line
    /// of the page's output starting with `Uncaught ` (a line the script
    /// printed that starts the same way counts too). Comes before the
    /// task's outcome.
    Reported(String),
    /// It ran to its end; for [`ScriptTask::Timers`], every task due did.
    Ran,
    /// It stopped on an error, whose kind says why: the engine refused it
    /// ([`nav_js::ErrorKind::Unsupported`]), a limit stopped it, it threw an
    /// exception it did not catch, its text is not JavaScript Nav parses,
    /// or the engine failed. For [`ScriptTask::Timers`], one record for
    /// each task that failed.
    Failed(nav_js::Error),
    /// The engine did not run it.
    NotRun(NotRun),
}

/// Why the engine did not run a `<script>` element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotRun {
    /// A module script (`type="module"`), which Nav does not run yet.
    Module,
    /// A classic script with `nomodule`, which a browser that runs modules,
    /// Chrome included, skips too.
    NoModule,
    /// A `type` that is not JavaScript, lowercased and trimmed: a data
    /// block, which no browser runs (`application/ld+json`, `importmap`,
    /// `text/template`…).
    DataBlock(String),
    /// Its `src` answered this HTTP status, not a success: a browser does
    /// not run it either.
    Status(u16),
    /// Its `src` could not be fetched: the error.
    Fetch(String),
    /// Its `src` is not a URL.
    BadUrl,
    /// The page's realm did not start, so no script ran.
    Realm,
}

impl NotRun {
    /// The line `nav` and the viewer print for it, after `nav-js: script
    /// skipped: `, given the `src` of its [`ScriptTask::Element`]; `None`
    /// for what is skipped silently, as browsers do.
    fn skipped_line(&self, src: Option<&str>) -> Option<String> {
        let src = src.unwrap_or_default();
        match self {
            Self::Module => Some("module scripts are not supported yet".to_owned()),
            Self::Status(status) => Some(format!("{src} answered {status}")),
            Self::Fetch(error) => Some(format!("{src}: {error}")),
            Self::BadUrl => Some(format!("cannot resolve the script {src}")),
            Self::NoModule | Self::DataBlock(_) | Self::Realm => None,
        }
    }
}

/// Hears the [`ScriptRecord`]s of a page as its scripts run, each task's
/// [`ScriptOutcome::Started`] first: see
/// [`crate::PageLoader::with_script_observer`]. It is called on the thread
/// that loads the page.
pub type ScriptObserver = Arc<dyn Fn(&ScriptRecord) + Send + Sync>;

/// A [`ScriptObserver`] a [`crate::PageLoader`] holds.
#[derive(Clone)]
pub(crate) struct Observer(pub(crate) ScriptObserver);

impl fmt::Debug for Observer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ScriptObserver")
    }
}

/// Keeps the records of a page's scripts, and tells them to its observer.
struct Recorder<'a> {
    observer: Option<&'a ScriptObserver>,
    records: Vec<ScriptRecord>,
}

impl Recorder<'_> {
    /// Tells the observer that `task` is about to run.
    fn started(&self, task: &ScriptTask) {
        if let Some(observer) = self.observer {
            observer(&ScriptRecord {
                task: task.clone(),
                outcome: ScriptOutcome::Started,
            });
        }
    }

    /// Keeps what became of `task`, and tells the observer.
    fn record(&mut self, task: ScriptTask, outcome: ScriptOutcome) {
        let record = ScriptRecord { task, outcome };
        if let Some(observer) = self.observer {
            observer(&record);
        }
        self.records.push(record);
    }

    /// Keeps the exceptions reported while `task` ran, which `lines`, what
    /// it printed, show.
    fn reported(&mut self, task: &ScriptTask, lines: &[String]) {
        for line in lines {
            if let Some(message) = line.strip_prefix("Uncaught ") {
                self.record(task.clone(), ScriptOutcome::Reported(message.to_owned()));
            }
        }
    }

    /// Keeps the outcome of a setup step that ran when it failed: they
    /// fail rarely, so only failures are kept.
    fn setup(&mut self, step: &'static str, result: Result<(), nav_js::Error>) {
        if let Err(error) = result {
            self.record(ScriptTask::Setup(step), ScriptOutcome::Failed(error));
        }
    }
}

/// A `<script>` element of the document, with its text or why it will not
/// run.
struct Script {
    index: usize,
    src: Option<String>,
    body: Result<String, NotRun>,
}

impl Script {
    fn task(&self) -> ScriptTask {
        ScriptTask::Element {
            index: self.index,
            src: self.src.clone(),
            bytes: self.body.as_ref().ok().map(String::len),
        }
    }
}

/// The MIME types of classic scripts, as the HTML standard lists them.
const JAVASCRIPT_TYPES: &[&str] = &[
    "application/ecmascript",
    "application/javascript",
    "application/x-ecmascript",
    "application/x-javascript",
    "text/ecmascript",
    "text/javascript",
    "text/javascript1.0",
    "text/javascript1.1",
    "text/javascript1.2",
    "text/javascript1.3",
    "text/javascript1.4",
    "text/javascript1.5",
    "text/jscript",
    "text/livescript",
    "text/x-ecmascript",
    "text/x-javascript",
];

/// The `<script>` elements of `document`, in tree order, with the text of
/// the classic ones, fetched for those with `src`.
fn collect(document: &Document, base: &Url, fetcher: &Fetcher) -> Vec<Script> {
    let mut scripts = Vec::new();
    let mut stack = vec![document.root()];
    let mut order: Vec<NodeId> = Vec::new();
    while let Some(node) = stack.pop() {
        order.push(node);
        let mut children: Vec<NodeId> = document.children(node).collect();
        children.reverse();
        stack.extend(children);
    }
    for node in order {
        let Some(NodeData::Element(element)) = document.node(node).map(nav_dom::Node::data) else {
            continue;
        };
        if element.namespace() != HTML_NAMESPACE || element.name() != "script" {
            continue;
        }
        let index = scripts.len();
        let raw_src = element.attribute("src");
        let url =
            raw_src.map(|src| base.join(src.trim_matches(|ch: char| ch.is_ascii_whitespace())));
        let src = match (&url, raw_src) {
            (Some(Ok(url)), _) => Some(url.as_str().to_owned()),
            (_, src) => src.map(str::to_owned),
        };
        let kind = element
            .attribute("type")
            .map(|kind| kind.trim().to_ascii_lowercase());
        let classic = match kind.as_deref() {
            None | Some("") => true,
            Some(kind) => JAVASCRIPT_TYPES.contains(&kind),
        };
        let body = if !classic {
            match kind {
                Some(kind) if kind == "module" => Err(NotRun::Module),
                kind => Err(NotRun::DataBlock(kind.unwrap_or_default())),
            }
        } else if element.attribute("nomodule").is_some() {
            Err(NotRun::NoModule)
        } else {
            match url {
                Some(Ok(url)) => match fetcher.fetch(&url) {
                    Ok(resource) if resource.is_success() => {
                        Ok(decode_text(resource.body(), resource.charset()))
                    }
                    Ok(resource) => Err(NotRun::Status(resource.status())),
                    Err(error) => Err(NotRun::Fetch(error.to_string())),
                },
                Some(Err(_)) => Err(NotRun::BadUrl),
                None => {
                    let mut text = String::new();
                    for child in document.children(node) {
                        if let Some(NodeData::Text(data)) =
                            document.node(child).map(nav_dom::Node::data)
                        {
                            text.push_str(data);
                        }
                    }
                    Ok(text)
                }
            }
        };
        scripts.push(Script { index, src, body });
    }
    scripts
}

/// A line for an error: an exception as a browser's console shows it, and
/// what the engine refused.
fn error_line(error: &nav_js::Error) -> String {
    match error.kind() {
        nav_js::ErrorKind::Uncaught => format!("Uncaught {}", error.message()),
        kind => format!("nav-js: {kind:?}: {}", error.message()),
    }
}

/// Keeps what became of the event of `task`, and prints its error.
fn event_outcome(
    recorder: &mut Recorder<'_>,
    output: &mut Vec<String>,
    task: ScriptTask,
    result: Result<nav_js::Value, nav_js::Error>,
) {
    match result {
        Ok(_) => recorder.record(task, ScriptOutcome::Ran),
        Err(error) => {
            output.push(error_line(&error));
            recorder.record(task, ScriptOutcome::Failed(error));
        }
    }
}

/// What running the scripts of a page gave: the realm with the document
/// the scripts left, unless the realm failed, and the records.
pub(crate) struct Run {
    pub(crate) scripts: Option<(Scripts, Document)>,
    pub(crate) records: Vec<ScriptRecord>,
}

impl Scripts {
    /// Runs the scripts of `source`, whose parse is `document`, in
    /// `viewport` and with `visibility` if the embedder gave them, and
    /// returns the realm with the document they left, and what became of
    /// each script, told to `observer` as they run.
    pub(crate) fn run(
        source: &crate::Source,
        document: &Document,
        base: &Url,
        fetcher: &Fetcher,
        viewport: Option<nav_dom_js::Viewport>,
        visibility: Option<nav_dom_js::Visibility>,
        observer: Option<&ScriptObserver>,
    ) -> Run {
        let scripts = collect(document, base, fetcher);
        let mut recorder = Recorder {
            observer,
            records: Vec::new(),
        };
        let mut page = match nav_dom_js::Page::new(source.text(), nav_js::Limits::default(), false)
        {
            Ok(page) => page,
            Err(error) => {
                recorder.record(ScriptTask::Setup("realm"), ScriptOutcome::Failed(error));
                for script in scripts {
                    let reason = script.body.as_ref().err().cloned();
                    recorder.record(
                        script.task(),
                        ScriptOutcome::NotRun(reason.unwrap_or(NotRun::Realm)),
                    );
                }
                return Run {
                    scripts: None,
                    records: recorder.records,
                };
            }
        };
        let mut output = Vec::new();
        // What the response said: the document's URL, which says whether
        // the page is a secure context, and its policies, which Nav does
        // not enforce, so that the page refuses what they would change.
        let response = nav_dom_js::Response {
            url: Some(source.url().as_str().to_owned()),
            security_policies: source.security_policies().to_vec(),
        };
        let result = page.set_response(response);
        if let Err(error) = &result {
            output.push(error_line(error));
        }
        recorder.setup("response", result);
        // What the browser is, from the fetcher that loads the page: the
        // `User-Agent` it sends, and the name and version that header
        // gives, whether it reaches the network; `nav-net` keeps no
        // cookies, so none set would be kept.
        let navigator = nav_dom_js::Navigator {
            user_agent: nav_net::USER_AGENT.to_owned(),
            online: fetcher.is_online(),
            cookies: false,
            brand: Some(nav_dom_js::Brand {
                name: nav_net::BRAND.to_owned(),
                version: nav_net::VERSION.to_owned(),
            }),
        };
        let result = page.set_navigator(navigator);
        if let Err(error) = &result {
            output.push(error_line(error));
        }
        recorder.setup("navigator", result);
        if let Some(visibility) = visibility {
            let result = page.set_visibility(visibility);
            if let Err(error) = &result {
                output.push(error_line(error));
            }
            recorder.setup("visibility", result);
        }
        if let Some(viewport) = viewport {
            // The first viewport fires nothing.
            let (result, lines) = page.set_viewport(viewport);
            recorder.reported(&ScriptTask::Setup("viewport"), &lines);
            output.extend(lines);
            if let Err(error) = &result {
                output.push(error_line(error));
            }
            recorder.setup("viewport", result.map(|_| ()));
        }
        for script in scripts {
            let task = script.task();
            match script.body {
                Ok(source) => {
                    recorder.started(&task);
                    let (result, lines) = page.run_script(&source);
                    recorder.reported(&task, &lines);
                    output.extend(lines);
                    match result {
                        Ok(_) => recorder.record(task, ScriptOutcome::Ran),
                        Err(error) => {
                            output.push(error_line(&error));
                            recorder.record(task, ScriptOutcome::Failed(error));
                        }
                    }
                }
                Err(reason) => {
                    if let Some(line) = reason.skipped_line(script.src.as_deref()) {
                        output.push(format!("nav-js: script skipped: {line}"));
                    }
                    recorder.record(task, ScriptOutcome::NotRun(reason));
                }
            }
        }
        let task = ScriptTask::Event("DOMContentLoaded");
        recorder.started(&task);
        let (result, lines) = page.fire_at_document("DOMContentLoaded", true, false);
        recorder.reported(&task, &lines);
        output.extend(lines);
        event_outcome(&mut recorder, &mut output, task, result);
        // The page's subresources are loaded with the document, after the
        // scripts: `load` comes at once.
        let task = ScriptTask::Event("load");
        recorder.started(&task);
        let (result, lines) = page.fire_at_window("load");
        recorder.reported(&task, &lines);
        output.extend(lines);
        event_outcome(&mut recorder, &mut output, task, result);
        recorder.started(&ScriptTask::Timers);
        let mut failed = false;
        for (result, lines) in page.advance(0.0) {
            recorder.reported(&ScriptTask::Timers, &lines);
            output.extend(lines);
            if let Err(error) = result {
                output.push(error_line(&error));
                recorder.record(ScriptTask::Timers, ScriptOutcome::Failed(error));
                failed = true;
            }
        }
        if !failed {
            recorder.record(ScriptTask::Timers, ScriptOutcome::Ran);
        }
        let mut scripts = Self { page, output };
        let scripts = scripts.page.document().map(|document| (scripts, document));
        Run {
            scripts,
            records: recorder.records,
        }
    }

    /// Clicks `node`, as a user would, then returns the document the
    /// listeners left; `None` when `node` is not an element.
    pub(crate) fn click(&mut self, node: NodeId) -> Option<Document> {
        let (result, lines) = self.page.click_node(node.index());
        self.output.extend(lines);
        match result {
            Ok(true) => {}
            Ok(false) => return None,
            Err(error) => self.output.push(error_line(&error)),
        }
        self.page.document()
    }

    /// Gives the page its viewport; returns the document the `resize`
    /// listeners left, if the window listens for it.
    pub(crate) fn set_viewport(&mut self, viewport: nav_dom_js::Viewport) -> Option<Document> {
        let (result, lines) = self.page.set_viewport(viewport);
        self.output.extend(lines);
        match result {
            Ok(true) => {}
            Ok(false) => return None,
            // A listener may have changed the document before the error.
            Err(error) => self.output.push(error_line(&error)),
        }
        self.page.document()
    }

    /// What the scripts printed and threw, in order.
    pub(crate) fn output(&self) -> &[String] {
        &self.output
    }
}
