// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Reading the reports `nav --script-report` writes (their format is in
//! `src/report.rs`), and the list of runs `nav-corpus run` keeps.

/// What a record is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum What {
    Script,
    Event,
    Timers,
    Setup,
}

/// What became of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Started,
    /// An exception a listener or a timer threw, reported; the task went
    /// on.
    Reported,
    Ran,
    Failed,
    NotRun,
}

/// One record of a report.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Record {
    pub(crate) what: What,
    /// The rank of the `<script>` element.
    pub(crate) index: Option<usize>,
    /// Its `src`, or the name of the event or setup step.
    pub(crate) name: String,
    pub(crate) bytes: Option<u64>,
    pub(crate) outcome: Outcome,
    /// The kind of error, or why it did not run.
    pub(crate) kind: String,
    /// The error's message, or the detail of why it did not run.
    pub(crate) message: String,
}

/// The document `nav` loaded.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PageLine {
    /// Its URL after redirects.
    pub(crate) url: String,
    pub(crate) status: Option<u16>,
    /// The bytes of its HTML.
    pub(crate) bytes: u64,
    pub(crate) title: String,
}

/// A report: the records of a page's scripts, and how its load ended.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Report {
    /// The final records, in order.
    pub(crate) records: Vec<Record>,
    /// A task that started and never ended: the load was stopped, or the
    /// process died, while it ran.
    pub(crate) unfinished: Option<Record>,
    pub(crate) page: Option<PageLine>,
    /// Why the page did not load.
    pub(crate) error: Option<String>,
    /// Whether the report has its last line.
    pub(crate) ended: bool,
}

/// Undoes the escapes of a field.
pub(crate) fn unescape(field: &str) -> String {
    let mut text = String::with_capacity(field.len());
    let mut chars = field.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            text.push(ch);
            continue;
        }
        match chars.next() {
            Some('t') => text.push('\t'),
            Some('n') => text.push('\n'),
            Some('r') => text.push('\r'),
            Some(other) => text.push(other),
            None => text.push('\\'),
        }
    }
    text
}

/// Reads a report; lines it does not know are skipped, and a last line cut
/// short by the death of the process is dropped.
pub(crate) fn parse_report(text: &str) -> Report {
    let mut report = Report::default();
    let complete = text.ends_with('\n');
    let mut lines: Vec<&str> = text.lines().collect();
    if !complete {
        lines.pop();
    }
    for line in lines {
        if line.starts_with('#') {
            continue;
        }
        let fields: Vec<String> = line.split('\t').map(unescape).collect();
        let field = |index: usize| fields.get(index).cloned().unwrap_or_default();
        match fields.first().map(String::as_str) {
            Some("page") => {
                report.page = Some(PageLine {
                    url: field(1),
                    status: field(2).parse().ok(),
                    bytes: field(3).parse().unwrap_or(0),
                    title: field(4),
                });
            }
            Some("error") => report.error = Some(field(1)),
            Some("end") => report.ended = true,
            Some(what) => {
                let what = match what {
                    "script" => What::Script,
                    "event" => What::Event,
                    "timers" => What::Timers,
                    "setup" => What::Setup,
                    _ => continue,
                };
                let outcome = match field(4).as_str() {
                    "started" => Outcome::Started,
                    "reported" => Outcome::Reported,
                    "ran" => Outcome::Ran,
                    "failed" => Outcome::Failed,
                    "not-run" => Outcome::NotRun,
                    _ => continue,
                };
                let record = Record {
                    what,
                    index: field(1).parse().ok(),
                    name: field(2),
                    bytes: field(3).parse().ok(),
                    outcome,
                    kind: field(6),
                    message: field(8),
                };
                match outcome {
                    Outcome::Started => report.unfinished = Some(record),
                    // The task goes on.
                    Outcome::Reported => report.records.push(record),
                    _ => {
                        // The timers' failures follow one start.
                        report.unfinished = None;
                        report.records.push(record);
                    }
                }
            }
            None => {}
        }
    }
    report
}

/// How the run of `nav` for one site ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Exit {
    /// It exited with this code (`None`: killed by a signal).
    Code(Option<i32>),
    /// It was stopped at the time limit.
    Timeout,
    /// It could not be started: the error.
    Spawn(String),
}

/// One line of the list of runs.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RunLine {
    pub(crate) url: String,
    pub(crate) exit: Exit,
    pub(crate) millis: f64,
}

/// The list of runs: its settings (lines `# key=value`), then one line per
/// site, in the order of the list of sites.
pub(crate) fn parse_runs(text: &str) -> (Vec<(String, String)>, Vec<RunLine>) {
    let mut settings = Vec::new();
    let mut runs = Vec::new();
    for line in text.lines() {
        if let Some(header) = line.strip_prefix('#') {
            if let Some((key, value)) = header.trim().split_once('=') {
                settings.push((key.to_owned(), unescape(value)));
            }
            continue;
        }
        let fields: Vec<String> = line.split('\t').map(unescape).collect();
        let field = |index: usize| fields.get(index).cloned().unwrap_or_default();
        let exit = match field(2).as_str() {
            "timeout" => Exit::Timeout,
            "spawn" => Exit::Spawn(field(3)),
            _ => Exit::Code(field(3).parse().ok()),
        };
        runs.push(RunLine {
            url: field(1),
            exit,
            millis: field(4).parse().unwrap_or(0.0),
        });
    }
    (settings, runs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_report() {
        let text = "# nav script report 1\n\
            target\thttps://example.com/\n\
            script\t0\t\t12\tstarted\t\t\t\t\n\
            script\t0\t\t12\tran\t0.5\t\t\t\n\
            script\t1\thttps://example.com/a.js\t30\tstarted\t\t\t\t\n\
            script\t1\thttps://example.com/a.js\t30\tfailed\t1.0\tUnsupported\t2:3\tthe global `A` is not\\tsupported\n\
            script\t2\t\t\tnot-run\t\tdata-block\t\tapplication/ld+json\n\
            event\t\tload\t\tstarted\t\t\t\t\n\
            event\t\tload\t\tfailed\t0.1\tUncaught\t\tTypeError: x\n\
            timers\t\t\t\tstarted\t\t\t\t\n\
            timers\t\t\t\treported\t\tUncaught\t\tError: y\n\
            page\thttps://example.com/\t200\t1234\tExample\\\\Title\n\
            end\t99.0\n";
        let report = parse_report(text);
        assert!(report.ended);
        assert_eq!(report.records.len(), 5);
        assert_eq!(report.records[4].outcome, Outcome::Reported);
        assert_eq!(report.records[4].message, "Error: y");
        assert_eq!(report.records[1].kind, "Unsupported");
        assert_eq!(
            report.records[1].message,
            "the global `A` is not\tsupported"
        );
        assert_eq!(report.records[2].outcome, Outcome::NotRun);
        assert_eq!(report.records[2].message, "application/ld+json");
        assert_eq!(report.records[3].what, What::Event);
        assert_eq!(
            report.unfinished.as_ref().map(|record| record.what),
            Some(What::Timers)
        );
        let page = report.page.expect("a page line");
        assert_eq!(page.status, Some(200));
        assert_eq!(page.bytes, 1234);
        assert_eq!(page.title, "Example\\Title");
    }

    #[test]
    fn a_report_cut_short_names_the_script_that_ran() {
        let text = "target\tx\n\
            script\t0\t\t12\tstarted\t\t\t\t\n\
            script\t0\t\t12\tran\t0.5\t\t\t\n\
            script\t1\thttps://example.com/big.js\t9000\tstarted\t\t\t\t\n\
            script\t2\thttps://exa";
        let report = parse_report(text);
        assert!(!report.ended);
        assert_eq!(report.records.len(), 1);
        let unfinished = report.unfinished.expect("a script that started");
        assert_eq!(unfinished.name, "https://example.com/big.js");
        assert_eq!(unfinished.bytes, Some(9000));
    }

    #[test]
    fn reads_the_runs() {
        let text = "# jobs=6\n# timeout=150\n# label=abc def\\tghi\n\
            1\thttps://a.example/\texit\t0\t1200.5\n\
            2\thttps://b.example/\ttimeout\t\t150000.0\n\
            3\thttps://c.example/\tspawn\tnot found\t0.0\n";
        let (settings, runs) = parse_runs(text);
        assert_eq!(settings[2], ("label".to_owned(), "abc def\tghi".to_owned()));
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0].exit, Exit::Code(Some(0)));
        assert_eq!(runs[1].exit, Exit::Timeout);
        assert_eq!(runs[2].exit, Exit::Spawn("not found".to_owned()));
        assert!((runs[0].millis - 1200.5).abs() < 1e-9);
    }
}
