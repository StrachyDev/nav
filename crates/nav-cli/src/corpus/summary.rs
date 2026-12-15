// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The summary of a run of the corpus, in Markdown, in French like the
//! project's documents: first over the sites that served their real page
//! (the totals, the first failure that stops each page, the causes of
//! refusal ranked by the sites they block), then over every site (the
//! same totals and causes, the uncaught exceptions, what did not run, the
//! sites that may not have served their real page, the detail of each
//! site). `corpus/README.md` says how to read it.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use crate::normalize::{normalize, replace_urls, truncate};
use crate::parse::{Exit, Outcome, Record, Report, RunLine, What};

/// One site of the run.
pub(crate) struct Site {
    pub(crate) run: RunLine,
    /// Its report, if `nav` wrote one.
    pub(crate) report: Option<Report>,
}

/// What became of a record, as the summary counts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Category {
    Ran,
    Refused,
    Masked,
    Uncaught,
    Limit,
    Syntax,
    Internal,
    RealmStopped,
    Module,
    Status,
    Fetch,
    RealmNotStarted,
    Unfinished,
    NoModule,
    DataBlock,
}

/// The categories in the order of the tables.
const CATEGORIES: [Category; 15] = [
    Category::Ran,
    Category::Refused,
    Category::Masked,
    Category::Uncaught,
    Category::Limit,
    Category::Syntax,
    Category::Internal,
    Category::RealmStopped,
    Category::Module,
    Category::Status,
    Category::Fetch,
    Category::RealmNotStarted,
    Category::Unfinished,
    Category::NoModule,
    Category::DataBlock,
];

/// The message of the refusal that stands for an exception the window's
/// `error` listeners would hear (`nav-dom-js`).
const MASKED: &str = "listeners on the window is not supported";

/// The message of a script run after the realm panicked (`nav-js`).
const REALM_STOPPED: &str = "the realm has stopped";

impl Category {
    fn of(record: &Record) -> Self {
        match record.outcome {
            Outcome::Started => Self::Unfinished,
            // Not an outcome: the exception of a listener or a timer, which
            // the task went past.
            Outcome::Reported => Self::Uncaught,
            Outcome::Ran => Self::Ran,
            Outcome::Failed => match record.kind.as_str() {
                "Unsupported" if record.message.contains(MASKED) => Self::Masked,
                "Unsupported" => Self::Refused,
                "Uncaught" => Self::Uncaught,
                "Limit" => Self::Limit,
                "Syntax" => Self::Syntax,
                _ if record.message == REALM_STOPPED => Self::RealmStopped,
                _ => Self::Internal,
            },
            Outcome::NotRun => match record.kind.as_str() {
                "module" => Self::Module,
                "nomodule" => Self::NoModule,
                "data-block" => Self::DataBlock,
                "status" => Self::Status,
                "realm" => Self::RealmNotStarted,
                _ => Self::Fetch,
            },
        }
    }

    /// Whether Chrome would run the script, so that it counts: not a data
    /// block, nor a `nomodule` script.
    fn counted(self) -> bool {
        !matches!(self, Self::NoModule | Self::DataBlock)
    }

    fn label(self) -> &'static str {
        match self {
            Self::Ran => "exécutés jusqu'au bout",
            Self::Refused => "refusés (`Unsupported`)",
            Self::Masked => "exception refusée faute d'événement `error` (`Unsupported`)",
            Self::Uncaught => "exception non rattrapée (`Uncaught`)",
            Self::Limit => "arrêtés par une limite (`Limit`)",
            Self::Syntax => "erreur de syntaxe pour Nav (`Syntax`)",
            Self::Internal => "erreur interne (`Internal`)",
            Self::RealmStopped => "non exécutés : royaume arrêté par une panique",
            Self::Module => "non exécutés : modules (`type=module`)",
            Self::Status => "non exécutés : `src` en erreur HTTP (Chrome non plus)",
            Self::Fetch => "non exécutés : `src` impossible à charger",
            Self::RealmNotStarted => "non exécutés : royaume non démarré",
            Self::Unfinished => "en cours au temps limite ou à l'arrêt de `nav`",
            Self::NoModule => "`nomodule` (Chrome les saute aussi)",
            Self::DataBlock => "blocs de données (`type` autre que JavaScript)",
        }
    }

    fn short(self) -> &'static str {
        match self {
            Self::Ran => "au bout",
            Self::Refused => "refus",
            Self::Masked => "exception refusée",
            Self::Uncaught => "exception",
            Self::Limit => "limite",
            Self::Syntax => "syntaxe",
            Self::Internal => "interne",
            Self::RealmStopped => "royaume arrêté",
            Self::Module => "module",
            Self::Status => "statut HTTP",
            Self::Fetch => "chargement",
            Self::RealmNotStarted => "royaume",
            Self::Unfinished => "en cours",
            Self::NoModule => "nomodule",
            Self::DataBlock => "données",
        }
    }
}

/// How the load of a site ended.
enum SiteResult {
    /// The report is whole.
    Measured,
    /// `nav` could not load the page: why.
    LoadFailed(String),
    /// Stopped at the time limit.
    Timeout,
    /// `nav` died: how.
    Crashed(String),
    /// No report: why.
    NoReport(String),
}

impl SiteResult {
    fn of(site: &Site) -> Self {
        if let Some(report) = &site.report
            && report.ended
        {
            return match &report.error {
                Some(error) => Self::LoadFailed(error.clone()),
                None => Self::Measured,
            };
        }
        match &site.run.exit {
            Exit::Timeout => Self::Timeout,
            Exit::Code(code) => Self::Crashed(describe_exit(*code)),
            Exit::Spawn(error) => Self::NoReport(error.clone()),
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Measured => "mesuré".to_owned(),
            Self::LoadFailed(_) => "page non chargée".to_owned(),
            Self::Timeout => "temps limite".to_owned(),
            Self::Crashed(how) => format!("arrêt de `nav` ({how})"),
            Self::NoReport(_) => "pas de rapport".to_owned(),
        }
    }
}

/// A process's exit code, as Windows and Rust name it.
fn describe_exit(code: Option<i32>) -> String {
    match code {
        None => "signal".to_owned(),
        Some(101) => "panique".to_owned(),
        // NTSTATUS codes, read as unsigned.
        Some(code) if code < 0 => match code.cast_unsigned() {
            0xC000_00FD => "débordement de pile".to_owned(),
            0xC000_0409 => "abandon".to_owned(),
            0xC000_0005 => "violation d'accès".to_owned(),
            code => format!("code {code:#010X}"),
        },
        Some(code) => format!("code {code}"),
    }
}

/// Counts for a group of records.
#[derive(Default)]
struct Tally {
    sites: HashSet<usize>,
    scripts: usize,
    /// Records of events, timers or setup steps.
    others: usize,
    /// Records that were the first failure of their page.
    first: usize,
    /// Raw messages, a few, different.
    examples: Vec<String>,
}

impl Tally {
    /// Counts `record` of the site at `site`: as a script it stopped when
    /// `script`, as an event, timer or setup step otherwise.
    fn add(&mut self, site: usize, record: &Record, first: bool, script: bool) {
        self.sites.insert(site);
        if script {
            self.scripts += 1;
        } else {
            self.others += 1;
        }
        if first {
            self.first += 1;
        }
        let example = truncate(&replace_urls(&record.message), 90);
        if self.examples.len() < 2 && !self.examples.contains(&example) {
            self.examples.push(example);
        }
    }

    /// Ranks `groups` by sites, then scripts, then their key.
    fn ranked(groups: HashMap<String, Tally>) -> Vec<(String, Tally)> {
        let mut groups: Vec<(String, Tally)> = groups.into_iter().collect();
        groups.sort_by(|(a, x), (b, y)| {
            y.sites
                .len()
                .cmp(&x.sites.len())
                .then(y.scripts.cmp(&x.scripts))
                .then(y.others.cmp(&x.others))
                .then(a.cmp(b))
        });
        groups
    }
}

/// The counts of a category of scripts.
#[derive(Default, Clone)]
struct Counts {
    scripts: usize,
    /// Bytes of the scripts whose size is known.
    bytes: u64,
    sites: HashSet<usize>,
}

/// A table cell: pipes escaped, on one line.
fn cell(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace(['\n', '\r', '\t'], " ")
}

/// A share, in French: `61,2 %`.
fn percent(part: u64, whole: u64) -> String {
    if whole == 0 {
        return "—".to_owned();
    }
    let share = part as f64 * 100.0 / whole as f64;
    format!("{share:.1} %").replace('.', ",")
}

/// A size in bytes, in French.
fn size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} Mo", bytes as f64 / (1024.0 * 1024.0)).replace('.', ",")
    } else {
        format!("{:.0} Ko", bytes as f64 / 1024.0)
    }
}

/// A duration in seconds, in French.
fn seconds(millis: f64) -> String {
    format!("{:.1}", millis / 1000.0).replace('.', ",")
}

/// The host of `url`, without `www.`.
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    host.strip_prefix("www.").unwrap_or(host)
}

/// Words of a title, in lower case, that show a challenge, a consent wall
/// or an error page rather than the site's page.
const HINTS: &[&str] = &[
    "just a moment",
    "un instant",
    "attention required",
    "access denied",
    "accès refusé",
    "captcha",
    "robot",
    "are you human",
    "verify",
    "vérif",
    "security check",
    "consent",
    "before you continue",
    "avant de continuer",
    "pardon our interruption",
    "blocked",
    "bloqué",
    "forbidden",
    "unavailable",
    "indisponible",
    "error",
    "erreur",
    "denied",
    "not found",
    "challenge",
];

/// The bytes of HTML under which a page is likely a wall, not the site's.
const SMALL_PAGE: u64 = 2048;

/// The word of `title` that shows a challenge, a consent wall or an error
/// page, if any.
fn title_hint(title: &str) -> Option<&'static str> {
    let title = title.to_lowercase();
    HINTS.iter().copied().find(|word| title.contains(word))
}

/// What a site's title or size says of a page that may not be the real
/// one, if anything.
fn suspicion(url: &str, report: &Report) -> Vec<String> {
    let mut clues = Vec::new();
    if let Some(error) = &report.error {
        clues.push(format!("page non chargée : {}", truncate(error, 100)));
        return clues;
    }
    let Some(page) = &report.page else {
        return clues;
    };
    if let Some(status) = page.status
        && !(200..300).contains(&status)
    {
        clues.push(format!("statut {status}"));
    }
    if host(&page.url) != host(url) {
        clues.push(format!("redirigé vers `{}`", host(&page.url)));
    }
    if let Some(word) = title_hint(&page.title) {
        clues.push(format!("titre « {word} »"));
    }
    if page.bytes < SMALL_PAGE {
        clues.push(format!("HTML de {} octets", page.bytes));
    }
    clues
}

/// Whether `report` shows that its site served its real page: a whole
/// report of a loaded page, with a 2xx status, a title without a hint of a
/// challenge, a consent wall or an error, and at least 2 KB of HTML. A
/// redirect to another host does not exclude it: `zoom.us` to `zoom.com`,
/// `yahoo.com` to `fr.yahoo.com` serve their site's page. A site stopped
/// at the time limit, or whose `nav` died, has no page line: it is not
/// counted.
fn real_page(report: &Report) -> bool {
    report.ended
        && report.error.is_none()
        && report.page.as_ref().is_some_and(|page| {
            page.status
                .is_some_and(|status| (200..300).contains(&status))
                && title_hint(&page.title).is_none()
                && page.bytes >= SMALL_PAGE
        })
}

/// What the summary keeps of one site.
#[derive(Default)]
struct PerSite {
    /// Scripts that count (Chrome would run them).
    counted: usize,
    /// Of those, the scripts that ran to the end.
    ran: usize,
    /// Failures outside the scripts: events, timers, setup steps, and the
    /// exceptions of listeners and timers.
    after_errors: usize,
    /// The first failure, in the order of execution, that stops something
    /// Chrome would run: its kind, where, and its cause (shortened).
    first_blocker: Option<String>,
    /// The same, whole and without where it happened: what the ranking of
    /// first failures groups.
    first_cause: Option<String>,
}

/// The counts of a set of sites.
#[derive(Default)]
struct Tables {
    counts: HashMap<Category, Counts>,
    refusals: HashMap<String, Tally>,
    exceptions: HashMap<String, Tally>,
    others: HashMap<String, Tally>,
    fetches: HashMap<String, Tally>,
    data_blocks: HashMap<String, Tally>,
    /// Measured sites with a failure outside the scripts.
    after_scripts: HashSet<usize>,
}

impl Tables {
    /// Counts the records of `site`, of rank `index`, whose report is whole
    /// when `measured`; returns what the summary keeps of the site.
    fn add(&mut self, index: usize, site: &Site, measured: bool) -> PerSite {
        let mut summary = PerSite::default();
        let Some(report) = &site.report else {
            return summary;
        };
        let mut records: Vec<&Record> = report.records.iter().collect();
        if !report.ended
            && let Some(unfinished) = &report.unfinished
        {
            records.push(unfinished);
        }
        // Whether an earlier record of the page had failed.
        let mut troubled = false;
        for record in records {
            let category = Category::of(record);
            if record.outcome == Outcome::Reported {
                summary.after_errors += 1;
                if measured {
                    self.after_scripts.insert(index);
                }
                let first = !troubled;
                troubled = true;
                self.exceptions
                    .entry(normalize("Uncaught", &record.message))
                    .or_default()
                    .add(index, record, first, false);
                continue;
            }
            if record.what == What::Script {
                let entry = self.counts.entry(category).or_default();
                entry.scripts += 1;
                entry.bytes += record.bytes.unwrap_or(0);
                entry.sites.insert(index);
                if category.counted() {
                    summary.counted += 1;
                    if category == Category::Ran {
                        summary.ran += 1;
                    }
                }
            } else if category != Category::Ran && category != Category::Unfinished {
                summary.after_errors += 1;
                if measured {
                    self.after_scripts.insert(index);
                }
            }
            // A `src` that answers an error status does not run in Chrome
            // either: it blocks nothing Chrome would run.
            if !category.counted() || matches!(category, Category::Ran | Category::Status) {
                continue;
            }
            let normalized = match category {
                Category::Module
                | Category::Status
                | Category::RealmNotStarted
                | Category::Unfinished => String::new(),
                Category::Fetch => normalize("fetch", &record.message),
                _ => normalize(&record.kind, &record.message),
            };
            if summary.first_blocker.is_none() {
                let what = match record.what {
                    What::Script => String::new(),
                    What::Event => format!(" (`{}`)", record.name),
                    What::Timers => " (minuteries)".to_owned(),
                    What::Setup => format!(" (mise en place, `{}`)", record.name),
                };
                let short = category.short();
                if normalized.is_empty() {
                    summary.first_blocker = Some(format!("{short}{what}"));
                    summary.first_cause = Some(short.to_owned());
                } else {
                    summary.first_blocker =
                        Some(format!("{short}{what} : {}", truncate(&normalized, 80)));
                    summary.first_cause = Some(format!("{short} : {normalized}"));
                }
            }
            let first = !troubled;
            troubled = true;
            let table = match category {
                Category::Refused | Category::Masked => &mut self.refusals,
                Category::Uncaught => &mut self.exceptions,
                Category::Limit
                | Category::Syntax
                | Category::Internal
                | Category::RealmStopped => &mut self.others,
                Category::Fetch => &mut self.fetches,
                _ => continue,
            };
            let key = match category {
                Category::Limit
                | Category::Syntax
                | Category::Internal
                | Category::RealmStopped => format!("`{}` : {normalized}", record.kind),
                _ => normalized,
            };
            table
                .entry(key)
                .or_default()
                .add(index, record, first, record.what == What::Script);
        }
        for record in &report.records {
            if Category::of(record) == Category::DataBlock {
                let kind = if record.message.is_empty() {
                    "(vide)".to_owned()
                } else {
                    record.message.clone()
                };
                self.data_blocks
                    .entry(kind)
                    .or_default()
                    .add(index, record, false, true);
            }
        }
        summary
    }
}

/// The sentence on the sites of `indices` (measured) whose scripts all
/// ran, `noun` naming them (« Sites mesurés », « Vraies pages »).
fn write_all_ran(
    out: &mut String,
    noun: &str,
    indices: &[usize],
    per_site: &[PerSite],
    tables: &Tables,
) {
    let with_scripts: Vec<usize> = indices
        .iter()
        .copied()
        .filter(|&index| per_site[index].counted > 0)
        .collect();
    let all_ran: Vec<usize> = with_scripts
        .iter()
        .copied()
        .filter(|&index| per_site[index].ran == per_site[index].counted)
        .collect();
    let all_clean = all_ran
        .iter()
        .filter(|&&index| per_site[index].after_errors == 0)
        .count();
    let _ = writeln!(
        out,
        "{noun} dont tous les scripts vont au bout : **{} sur {}** ({}) ; sans erreur non plus \
         hors des scripts (exception d'un écouteur ou d'une minuterie, `DOMContentLoaded`, \
         `load`, mise en place) : {} ({}). {noun} sans aucun script compté : {}. {noun} avec une \
         erreur hors des scripts : {}.\n",
        all_ran.len(),
        with_scripts.len(),
        percent(all_ran.len() as u64, with_scripts.len() as u64),
        all_clean,
        percent(all_clean as u64, with_scripts.len() as u64),
        indices.len() - with_scripts.len(),
        tables.after_scripts.len(),
    );
}

/// The table of what became of the scripts counted in `tables`, its first
/// header `heading`.
fn write_scripts(out: &mut String, heading: &str, tables: &Tables) {
    let counts = &tables.counts;
    let counted_scripts: usize = CATEGORIES
        .iter()
        .filter(|category| category.counted())
        .map(|category| counts.get(category).map_or(0, |counts| counts.scripts))
        .sum();
    let known_bytes: u64 = CATEGORIES
        .iter()
        .filter(|category| category.counted())
        .map(|category| counts.get(category).map_or(0, |counts| counts.bytes))
        .sum();
    let _ = writeln!(
        out,
        "| {heading} | Scripts | Part | Octets | Part des octets | Sites |\n\
         | --- | ---: | ---: | ---: | ---: | ---: |"
    );
    for category in CATEGORIES {
        let entry = counts.get(&category).cloned().unwrap_or_default();
        if category.counted() {
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} | {} |",
                category.label(),
                entry.scripts,
                percent(entry.scripts as u64, counted_scripts as u64),
                size(entry.bytes),
                percent(entry.bytes, known_bytes),
                entry.sites.len(),
            );
        }
    }
    let _ = writeln!(
        out,
        "| **comptés** | **{counted_scripts}** | 100 % | {} | 100 % | |",
        size(known_bytes)
    );
    for category in CATEGORIES {
        if !category.counted() {
            let entry = counts.get(&category).cloned().unwrap_or_default();
            let _ = writeln!(
                out,
                "| hors compte : {} | {} | | {} | | {} |",
                category.label(),
                entry.scripts,
                size(entry.bytes),
                entry.sites.len(),
            );
        }
    }
    let _ = writeln!(out);
}

/// The table of the causes of `refusals`, ranked.
fn write_refusals(out: &mut String, refusals: HashMap<String, Tally>) {
    let refusals = Tally::ranked(refusals);
    let _ = writeln!(
        out,
        "Tous les refus (`Unsupported`), scripts et écouteurs ou minuteries ; un site compte \
         une fois par cause. {} causes.\n",
        refusals.len()
    );
    let _ = writeln!(
        out,
        "| # | Cause | Sites | Scripts | Écouteurs, minuteries |\n| ---: | --- | ---: | ---: | ---: |"
    );
    for (rank, (cause, tally)) in refusals.iter().enumerate() {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} |",
            rank + 1,
            cell(cause),
            tally.sites.len(),
            tally.scripts,
            tally.others,
        );
    }
}

/// The table of the first failure that stops each site of `indices`,
/// grouped by cause and ranked by the sites it stops.
fn write_first_blockers(out: &mut String, indices: &[usize], sites: &[Site], per_site: &[PerSite]) {
    let mut causes: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut unblocked = Vec::new();
    let mut scriptless = Vec::new();
    for &index in indices {
        match &per_site[index].first_cause {
            Some(cause) => causes.entry(cause).or_default().push(index),
            None if per_site[index].counted == 0 => scriptless.push(index),
            None => unblocked.push(index),
        }
    }
    let mut causes: Vec<(&str, Vec<usize>)> = causes.into_iter().collect();
    causes.sort_by(|(a, x), (b, y)| y.len().cmp(&x.len()).then(a.cmp(b)));
    let hosts = |indices: &[usize]| {
        indices
            .iter()
            .map(|&index| host(&sites[index].run.url))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let _ = writeln!(
        out,
        "| # | Premier blocage | Pages | Sites |\n| ---: | --- | ---: | --- |"
    );
    for (rank, (cause, indices)) in causes.iter().enumerate() {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} |",
            rank + 1,
            cell(cause),
            indices.len(),
            cell(&hosts(indices)),
        );
    }
    for (label, indices) in [
        ("aucun blocage", &unblocked),
        ("aucun script compté", &scriptless),
    ] {
        if !indices.is_empty() {
            let _ = writeln!(
                out,
                "| | {label} | {} | {} |",
                indices.len(),
                cell(&hosts(indices)),
            );
        }
    }
}

/// The summary of the run whose `settings` and `sites` are given.
pub(crate) fn summarize(settings: &[(String, String)], sites: &[Site]) -> String {
    let setting = |key: &str| {
        settings
            .iter()
            .rev()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    };
    let results: Vec<SiteResult> = sites.iter().map(SiteResult::of).collect();
    let measured_sites: Vec<usize> = (0..sites.len())
        .filter(|&index| matches!(results[index], SiteResult::Measured))
        .collect();
    let real_sites: Vec<usize> = measured_sites
        .iter()
        .copied()
        .filter(|&index| sites[index].report.as_ref().is_some_and(real_page))
        .collect();

    // Every record, with its category and whether an earlier record of
    // its page had failed: over every site, and over the real pages.
    let mut all = Tables::default();
    let mut real = Tables::default();
    let mut per_site = Vec::new();
    for (index, site) in sites.iter().enumerate() {
        let measured = matches!(results[index], SiteResult::Measured);
        if real_sites.contains(&index) {
            real.add(index, site, measured);
        }
        per_site.push(all.add(index, site, measured));
    }

    let mut out = String::new();
    let date = setting("date").unwrap_or("?");
    let _ = writeln!(out, "# Mesure du corpus — {date}\n");
    let _ = writeln!(
        out,
        "Relevé par `nav-corpus` (`corpus/README.md` dit la méthode et ses limites) : {} sites \
         de `corpus/sites.txt`, page d'accueil seule, User-Agent de Nav, {} chargements à la \
         fois, {} s au plus par site ; Nav {}{}. Durée du relevé : {} s.\n",
        sites.len(),
        setting("jobs").unwrap_or("?"),
        setting("timeout").unwrap_or("?"),
        setting("nav-version").unwrap_or("?"),
        setting("label")
            .filter(|label| !label.is_empty())
            .map(|label| format!(", {label}"))
            .unwrap_or_default(),
        setting("wall")
            .and_then(|wall| wall.parse::<f64>().ok())
            .map_or("?".to_owned(), seconds),
    );

    // The real pages.
    let _ = writeln!(out, "## Vraies pages : totaux\n");
    let _ = writeln!(
        out,
        "Les trois premières parties ne portent que sur les sites qui ont servi leur vraie \
         page : rapport complet, statut 2xx, titre sans indice de défi, de consentement ou \
         d'erreur, HTML d'au moins 2 Ko. Une redirection vers un autre hôte n'exclut pas \
         (`zoom.us` vers `zoom.com`, `yahoo.com` vers `fr.yahoo.com` servent la page du site). \
         **{} sites sur {}** listés ({}) ; les autres sont dans « Sites qui n'ont peut-être pas \
         servi leur vraie page », et un site arrêté au temps limite ou par un arrêt de `nav`, \
         dont la page n'est pas connue, ne compte qu'avec tous les sites. L'heuristique peut \
         garder un défi servi en 2xx sous un titre ordinaire : la colonne « Vraie page » du \
         détail par site dit lesquels elle garde.\n",
        real_sites.len(),
        sites.len(),
        percent(real_sites.len() as u64, sites.len() as u64),
    );
    write_all_ran(&mut out, "Vraies pages", &real_sites, &per_site, &real);
    write_scripts(&mut out, "Scripts (vraies pages)", &real);
    let _ = writeln!(
        out,
        "Les octets, ici et plus bas, sont ceux du texte des scripts que Nav a eus (en ligne, \
         ou chargés) : un script qu'il n'a pas chargé (module externe, chargement en échec) n'a \
         pas de taille connue et compte pour 0 dans les parts en octets.\n"
    );

    let _ = writeln!(out, "## Vraies pages : premier blocage\n");
    let _ = writeln!(
        out,
        "Pour chaque vraie page, le premier échec, dans l'ordre d'exécution, qui arrête ce que \
         Chrome exécuterait : refus, exception, erreur, module ou `src` non exécutés, dans un \
         script, un écouteur, une minuterie ou la mise en place. Une page compte une fois. \
         Lever la cause du haut débloque le plus de pages, jusqu'à leur échec suivant.\n"
    );
    write_first_blockers(&mut out, &real_sites, sites, &per_site);

    let _ = writeln!(
        out,
        "\n## Vraies pages : causes de refus, par nombre de sites bloqués\n"
    );
    write_refusals(&mut out, real.refusals);

    // Every site.
    let count = |f: fn(&SiteResult) -> bool| results.iter().filter(|result| f(result)).count();
    let _ = writeln!(out, "\n## Tous les sites : totaux\n");
    let _ = writeln!(out, "| Sites | Nombre |\n| --- | ---: |");
    let _ = writeln!(out, "| listés | {} |", sites.len());
    let _ = writeln!(
        out,
        "| mesurés (rapport complet) | {} |",
        measured_sites.len()
    );
    let _ = writeln!(out, "| dont vraies pages | {} |", real_sites.len());
    let _ = writeln!(
        out,
        "| page non chargée par Nav | {} |",
        count(|result| matches!(result, SiteResult::LoadFailed(_)))
    );
    let _ = writeln!(
        out,
        "| temps limite atteint | {} |",
        count(|result| matches!(result, SiteResult::Timeout))
    );
    let _ = writeln!(
        out,
        "| arrêt de `nav` (panique, pile…) | {} |",
        count(|result| matches!(result, SiteResult::Crashed(_)))
    );
    let _ = writeln!(
        out,
        "| pas de rapport | {} |\n",
        count(|result| matches!(result, SiteResult::NoReport(_)))
    );

    write_all_ran(&mut out, "Sites mesurés", &measured_sites, &per_site, &all);
    write_scripts(&mut out, "Scripts (tous les sites, partiels compris)", &all);

    let Tables {
        counts,
        refusals,
        exceptions,
        others,
        fetches,
        data_blocks,
        ..
    } = all;
    let _ = writeln!(
        out,
        "## Tous les sites : causes de refus, par nombre de sites bloqués\n"
    );
    write_refusals(&mut out, refusals);

    // Exceptions.
    let exceptions = Tally::ranked(exceptions);
    let _ = writeln!(out, "\n## Tous les sites : exceptions non rattrapées\n");
    let _ = writeln!(
        out,
        "Sous l'exactitude stricte, une exception que Chrome ne lèverait pas est un bogue de \
         Nav. « Scripts » : scripts arrêtés par l'exception ; « Écouteurs, minuteries » : \
         exceptions d'un écouteur ou d'une minuterie, que Nav signale avant de continuer comme \
         Chrome, ou qui arrêtent `DOMContentLoaded`, `load` ou une minuterie. « Premier échec » : \
         rien n'avait échoué avant elle sur la page (script, écouteur, chargement, module) ; les \
         autres peuvent suivre d'un refus plus haut (une fonction jamais déclarée, par exemple). \
         Les noms et les chaînes du script sont remplacés par `…`.\n"
    );
    let _ = writeln!(
        out,
        "| # | Exception | Sites | Scripts | Écouteurs, minuteries | Premier échec | Exemples |\n\
         | ---: | --- | ---: | ---: | ---: | ---: | --- |"
    );
    for (rank, (message, tally)) in exceptions.iter().enumerate() {
        let examples = tally
            .examples
            .iter()
            .map(|example| format!("`{}`", example.replace('`', "'")))
            .collect::<Vec<_>>()
            .join(" ; ");
        let _ = writeln!(
            out,
            "| {} | `{}` | {} | {} | {} | {} | {} |",
            rank + 1,
            cell(&message.replace('`', "'")),
            tally.sites.len(),
            tally.scripts,
            tally.others,
            tally.first,
            cell(&examples),
        );
    }

    // Other errors.
    let others = Tally::ranked(others);
    let _ = writeln!(
        out,
        "\n## Tous les sites : autres erreurs (limites, syntaxe, erreurs internes)\n"
    );
    if others.is_empty() {
        let _ = writeln!(out, "Aucune.");
    } else {
        let _ = writeln!(
            out,
            "| Erreur | Sites | Scripts | Écouteurs, minuteries | Premier échec |\n\
             | --- | ---: | ---: | ---: | ---: |"
        );
        for (message, tally) in &others {
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} |",
                cell(message),
                tally.sites.len(),
                tally.scripts,
                tally.others,
                tally.first,
            );
        }
    }

    // Not run.
    let _ = writeln!(out, "\n## Tous les sites : scripts non exécutés\n");
    let _ = writeln!(out, "| Raison | Scripts | Sites |\n| --- | ---: | ---: |");
    for category in [
        Category::Module,
        Category::Status,
        Category::Fetch,
        Category::RealmNotStarted,
        Category::RealmStopped,
        Category::Unfinished,
        Category::NoModule,
        Category::DataBlock,
    ] {
        let entry = counts.get(&category).cloned().unwrap_or_default();
        let _ = writeln!(
            out,
            "| {} | {} | {} |",
            category.label(),
            entry.scripts,
            entry.sites.len()
        );
    }
    let fetches = Tally::ranked(fetches);
    if !fetches.is_empty() {
        let _ = writeln!(
            out,
            "\nChargements de `src` en échec, par message :\n\n\
             | Message | Sites | Scripts |\n| --- | ---: | ---: |"
        );
        for (message, tally) in &fetches {
            let _ = writeln!(
                out,
                "| {} | {} | {} |",
                cell(message),
                tally.sites.len(),
                tally.scripts
            );
        }
    }
    let data_blocks = Tally::ranked(data_blocks);
    if !data_blocks.is_empty() {
        let _ = writeln!(
            out,
            "\nBlocs de données, par `type` :\n\n| `type` | Sites | Éléments |\n| --- | ---: | ---: |"
        );
        for (kind, tally) in &data_blocks {
            let _ = writeln!(
                out,
                "| `{}` | {} | {} |",
                cell(kind),
                tally.sites.len(),
                tally.scripts
            );
        }
    }

    // Sites that may not have served their real page.
    let _ = writeln!(
        out,
        "\n## Sites qui n'ont peut-être pas servi leur vraie page\n"
    );
    let _ = writeln!(
        out,
        "Heuristique : statut hors 2xx, redirection vers un autre hôte, titre de défi, de \
         consentement ou d'erreur, HTML de moins de 2 Ko, ou page non chargée. À relire : un \
         site redirigé vers son domaine national sert sa vraie page, mais pas celle de la \
         liste. Une redirection seule ne retire pas un site des vraies pages.\n"
    );
    let _ = writeln!(
        out,
        "| Site | Indices | Statut | URL finale | HTML | Titre |\n| --- | --- | ---: | --- | ---: | --- |"
    );
    for site in sites {
        let Some(report) = &site.report else {
            continue;
        };
        let clues = suspicion(&site.run.url, report);
        if clues.is_empty() {
            continue;
        }
        let (status, url, bytes, title) = match &report.page {
            Some(page) => (
                page.status
                    .map(|status| status.to_string())
                    .unwrap_or_default(),
                page.url.clone(),
                size(page.bytes),
                page.title.clone(),
            ),
            None => Default::default(),
        };
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} |",
            cell(&site.run.url),
            cell(&clues.join(" ; ")),
            status,
            cell(&truncate(&url, 70)),
            bytes,
            cell(&truncate(&title, 60)),
        );
    }

    // The detail of each site.
    let _ = writeln!(out, "\n## Détail par site\n");
    let _ = writeln!(
        out,
        "Vraie page ou non (voir « Vraies pages : totaux ») ; scripts comptés et allés au \
         bout ; premier blocage dans l'ordre d'exécution ; durée de `nav` (chargement, scripts, \
         styles et mise en page).\n"
    );
    let _ = writeln!(
        out,
        "| # | Site | Résultat | Vraie page | Statut | HTML | Au bout | Premier blocage | Durée (s) |\n\
         | ---: | --- | --- | --- | ---: | ---: | ---: | --- | ---: |"
    );
    for (index, site) in sites.iter().enumerate() {
        let page = site.report.as_ref().and_then(|report| report.page.as_ref());
        let result = &results[index];
        let mut blocker = per_site[index].first_blocker.clone().unwrap_or_default();
        match result {
            SiteResult::LoadFailed(error) | SiteResult::NoReport(error) => {
                blocker = truncate(&replace_urls(error), 80);
            }
            _ => {}
        }
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} | {} / {} | {} | {} |",
            index + 1,
            cell(&site.run.url),
            cell(&result.label()),
            if real_sites.contains(&index) {
                "oui"
            } else {
                "non"
            },
            page.and_then(|page| page.status)
                .map(|status| status.to_string())
                .unwrap_or_default(),
            page.map(|page| size(page.bytes)).unwrap_or_default(),
            per_site[index].ran,
            per_site[index].counted,
            cell(&blocker),
            seconds(site.run.millis),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse_report;

    fn site(url: &str, exit: Exit, report: &str) -> Site {
        Site {
            run: RunLine {
                url: url.to_owned(),
                exit,
                millis: 1500.0,
            },
            report: Some(parse_report(report)),
        }
    }

    #[test]
    fn ranks_refusals_and_separates_first_failures() {
        let a = "target\ta\n\
            script\t0\t\t10\tran\t1\t\t\t\n\
            script\t1\t\t20\tfailed\t1\tUnsupported\t1:1\tthe global `X` is not supported yet\n\
            script\t2\t\t30\tfailed\t1\tUncaught\t\tReferenceError: f is not defined\n\
            script\t3\t\t\tnot-run\t\tnomodule\t\t\n\
            page\thttps://a.example/\t200\t5000\tA\n\
            end\t1\n";
        let b = "target\tb\n\
            script\t0\t\t40\tfailed\t1\tUncaught\t\tReferenceError: g is not defined\n\
            script\t1\t\t50\tfailed\t1\tUnsupported\t\tthe global `X` is not supported yet\n\
            event\t\tload\t\treported\t\tUncaught\t\tTypeError: Cannot read properties of null (reading 'y')\n\
            event\t\tload\t\tran\t1\t\t\t\n\
            page\thttps://b.example/\t200\t5000\tB\n\
            end\t1\n";
        let c = "target\tc\n\
            script\t0\t\t10\tran\t1\t\t\t\n\
            page\thttps://www.c.example/fr/\t403\t500\tJust a moment...\n\
            end\t1\n";
        let d = "target\td\n\
            script\t0\t\t10\tran\t1\t\t\t\n\
            script\t1\thttps://d.example/big.js\t900\tstarted\t\t\t\t\n";
        let sites = [
            site("https://a.example/", Exit::Code(Some(0)), a),
            site("https://b.example/", Exit::Code(Some(0)), b),
            site("https://c.example/", Exit::Code(Some(0)), c),
            site("https://d.example/", Exit::Timeout, d),
        ];
        let settings = [("date".to_owned(), "2026-12-15".to_owned())];
        let summary = summarize(&settings, &sites);
        assert!(summary.starts_with("# Mesure du corpus — 2026-12-15"));
        assert!(
            summary.contains("| 1 | the global `X` is not supported yet | 2 | 2 | 0 |"),
            "{summary}"
        );
        // One exception follows a refusal, the other is its page's first
        // failure.
        assert!(
            summary.contains("| 1 | `ReferenceError: … is not defined` | 2 | 2 | 0 | 1 |"),
            "{summary}"
        );
        // A listener's exception is counted apart from the scripts.
        assert!(
            summary.contains(
                "| 2 | `TypeError: Cannot read properties of null (reading '…')` | 1 | 0 | 1 | 0 |"
            ),
            "{summary}"
        );
        assert!(summary.contains("Sites mesurés avec une erreur hors des scripts : 1."));
        assert!(
            summary.contains("tous les scripts vont au bout : **1 sur 3**"),
            "{summary}"
        );
        assert!(summary.contains("| en cours au temps limite ou à l'arrêt de `nav` | 1 |"));
        assert!(summary.contains("statut 403 ; titre « just a moment » ; HTML de 500 octets"));
        assert!(summary.contains("| 4 | https://d.example/ | temps limite | non |"));
    }

    /// A report of one page whose scripts end as `scripts` (outcome, kind,
    /// message), served with `status`, `bytes` of HTML and `title` at
    /// `url`.
    fn page(url: &str, status: u16, bytes: u64, title: &str, scripts: &[&str]) -> String {
        let mut report = format!("target\t{url}\n");
        for (index, script) in scripts.iter().enumerate() {
            let _ = writeln!(report, "script\t{index}\t\t100\t{script}");
        }
        let _ = writeln!(report, "page\t{url}\t{status}\t{bytes}\t{title}");
        report.push_str("end\t1\n");
        report
    }

    #[test]
    fn counts_real_pages_apart_from_walls() {
        const RAN: &str = "ran\t1\t\t\t";
        const X: &str = "failed\t1\tUnsupported\t\tthe global `X` is not supported yet";
        const Y: &str = "failed\t1\tUnsupported\t\tthe global `Y` is not supported yet";
        let measured = Exit::Code(Some(0));
        let sites = [
            // Real pages: one blocked on `X` after a script that ran, one
            // redirected to another host of the site, one whose scripts
            // all ran.
            site(
                "https://a.example/",
                measured.clone(),
                &page("https://a.example/", 200, 5000, "A", &[RAN, X]),
            ),
            site(
                "https://b.example/",
                measured.clone(),
                &page("https://www.b.example.org/", 200, 5000, "B", &[X]),
            ),
            site(
                "https://f.example/",
                measured.clone(),
                &page("https://f.example/", 200, 5000, "F", &[RAN]),
            ),
            // Walls: an error status, a challenge's title, a tiny page,
            // each blocked on `Y`.
            site(
                "https://c.example/",
                measured.clone(),
                &page("https://c.example/", 403, 5000, "C", &[Y]),
            ),
            site(
                "https://d.example/",
                measured.clone(),
                &page("https://d.example/", 200, 5000, "Just a moment...", &[Y]),
            ),
            site(
                "https://e.example/",
                measured.clone(),
                &page("https://e.example/", 200, 1500, "E", &[Y]),
            ),
            // Stopped at the time limit: its page is not known.
            site(
                "https://g.example/",
                Exit::Timeout,
                "target\tg\nscript\t0\t\t10\tstarted\t\t\t\t\n",
            ),
        ];
        let summary = summarize(&[], &sites);
        let (real, all) = summary
            .split_once("## Tous les sites")
            .expect("the real pages come first");
        assert!(real.contains("**3 sites sur 7** listés (42,9 %)"), "{real}");
        assert!(
            real.contains("Vraies pages dont tous les scripts vont au bout : **1 sur 3**"),
            "{real}"
        );
        assert!(
            real.contains("| exécutés jusqu'au bout | 2 | 50,0 % |"),
            "{real}"
        );
        // The first failure of each real page, then those with none.
        assert!(
            real.contains(
                "| 1 | refus : the global `X` is not supported yet | 2 | a.example, b.example |"
            ),
            "{real}"
        );
        assert!(
            real.contains("| | aucun blocage | 1 | f.example |"),
            "{real}"
        );
        // The walls' cause is left out of the real pages, not of every site.
        assert!(
            real.contains("| 1 | the global `X` is not supported yet | 2 | 2 | 0 |"),
            "{real}"
        );
        assert!(!real.contains("`Y`"), "{real}");
        assert!(
            all.contains("| 1 | the global `Y` is not supported yet | 3 | 3 | 0 |"),
            "{all}"
        );
        assert!(
            all.contains("| 2 | the global `X` is not supported yet | 2 | 2 | 0 |"),
            "{all}"
        );
        assert!(all.contains("| dont vraies pages | 3 |"), "{all}");
        assert!(all.contains("| 2 | https://b.example/ | mesuré | oui | 200 |"));
        assert!(all.contains("| 4 | https://c.example/ | mesuré | non | 403 |"));
        assert!(all.contains("| 7 | https://g.example/ | temps limite | non |"));
    }
}
