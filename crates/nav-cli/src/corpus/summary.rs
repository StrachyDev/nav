// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The summary of a run of the corpus, in Markdown, in French like the
//! project's documents: the totals, the causes of refusal ranked by the
//! sites they block, the uncaught exceptions, what did not run, and the
//! sites that may not have served their real page. `corpus/README.md`
//! says how to read it.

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
    let title = page.title.to_lowercase();
    const WORDS: &[&str] = &[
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
    if let Some(word) = WORDS.iter().find(|word| title.contains(*word)) {
        clues.push(format!("titre « {word} »"));
    }
    if page.bytes < 2048 {
        clues.push(format!("HTML de {} octets", page.bytes));
    }
    clues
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

    // Every record, with its category and whether an earlier record of
    // its page had failed.
    let mut counts: HashMap<Category, Counts> = HashMap::new();
    let mut refusals: HashMap<String, Tally> = HashMap::new();
    let mut exceptions: HashMap<String, Tally> = HashMap::new();
    let mut others: HashMap<String, Tally> = HashMap::new();
    let mut fetches: HashMap<String, Tally> = HashMap::new();
    let mut data_blocks: HashMap<String, Tally> = HashMap::new();
    let mut after_scripts: HashSet<usize> = HashSet::new();
    struct PerSite {
        counted: usize,
        ran: usize,
        after_errors: usize,
        first_blocker: Option<String>,
    }
    let mut per_site = Vec::new();
    for (index, site) in sites.iter().enumerate() {
        let mut summary = PerSite {
            counted: 0,
            ran: 0,
            after_errors: 0,
            first_blocker: None,
        };
        let Some(report) = &site.report else {
            per_site.push(summary);
            continue;
        };
        let measured = matches!(results[index], SiteResult::Measured);
        let mut records: Vec<&Record> = report.records.iter().collect();
        if !report.ended
            && let Some(unfinished) = &report.unfinished
        {
            records.push(unfinished);
        }
        let mut troubled = false;
        for record in records {
            let category = Category::of(record);
            if record.outcome == Outcome::Reported {
                summary.after_errors += 1;
                if measured {
                    after_scripts.insert(index);
                }
                let first = !troubled;
                troubled = true;
                exceptions
                    .entry(normalize("Uncaught", &record.message))
                    .or_default()
                    .add(index, record, first, false);
                continue;
            }
            if record.what == What::Script {
                let entry = counts.entry(category).or_default();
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
                    after_scripts.insert(index);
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
                summary.first_blocker = Some(if normalized.is_empty() {
                    format!("{}{what}", category.short())
                } else {
                    format!("{}{what} : {}", category.short(), truncate(&normalized, 80))
                });
            }
            let first = !troubled;
            troubled = true;
            let table = match category {
                Category::Refused | Category::Masked => &mut refusals,
                Category::Uncaught => &mut exceptions,
                Category::Limit
                | Category::Syntax
                | Category::Internal
                | Category::RealmStopped => &mut others,
                Category::Fetch => &mut fetches,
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
                data_blocks
                    .entry(kind)
                    .or_default()
                    .add(index, record, false, true);
            }
        }
        per_site.push(summary);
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

    // Sites.
    let measured = results
        .iter()
        .filter(|result| matches!(result, SiteResult::Measured))
        .count();
    let count = |f: fn(&SiteResult) -> bool| results.iter().filter(|result| f(result)).count();
    let _ = writeln!(out, "## Totaux\n");
    let _ = writeln!(out, "| Sites | Nombre |\n| --- | ---: |");
    let _ = writeln!(out, "| listés | {} |", sites.len());
    let _ = writeln!(out, "| mesurés (rapport complet) | {measured} |");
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

    let measured_sites: Vec<usize> = (0..sites.len())
        .filter(|&index| matches!(results[index], SiteResult::Measured))
        .collect();
    let with_scripts: Vec<usize> = measured_sites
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
        "Sites mesurés dont tous les scripts vont au bout : **{} sur {}** ({}) ; sans erreur non \
         plus hors des scripts (exception d'un écouteur ou d'une minuterie, `DOMContentLoaded`, \
         `load`, mise en place) : {} ({}). Sites mesurés sans aucun script compté : {}. Sites \
         mesurés avec une erreur hors des scripts : {}.\n",
        all_ran.len(),
        with_scripts.len(),
        percent(all_ran.len() as u64, with_scripts.len() as u64),
        all_clean,
        percent(all_clean as u64, with_scripts.len() as u64),
        measured_sites.len() - with_scripts.len(),
        after_scripts.len(),
    );

    // Scripts.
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
        "| Scripts (tous les sites, partiels compris) | Scripts | Part | Octets | Part des octets | Sites |\n\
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
    let _ = writeln!(
        out,
        "\nLes octets sont ceux du texte des scripts que Nav a eus (en ligne, ou chargés) : un \
         script qu'il n'a pas chargé (module externe, chargement en échec) n'a pas de taille \
         connue et compte pour 0 dans les parts en octets.\n"
    );

    // Refusals.
    let refusals = Tally::ranked(refusals);
    let _ = writeln!(out, "## Causes de refus, par nombre de sites bloqués\n");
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

    // Exceptions.
    let exceptions = Tally::ranked(exceptions);
    let _ = writeln!(out, "\n## Exceptions non rattrapées\n");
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
        "\n## Autres erreurs : limites, syntaxe, erreurs internes\n"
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
    let _ = writeln!(out, "\n## Scripts non exécutés\n");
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
         liste.\n"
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

    // Every site.
    let _ = writeln!(out, "\n## Détail par site\n");
    let _ = writeln!(
        out,
        "Scripts comptés et allés au bout ; premier blocage dans l'ordre d'exécution ; durée \
         de `nav` (chargement, scripts, styles et mise en page).\n"
    );
    let _ = writeln!(
        out,
        "| # | Site | Résultat | Statut | HTML | Au bout | Premier blocage | Durée (s) |\n\
         | ---: | --- | --- | ---: | ---: | ---: | --- | ---: |"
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
            "| {} | {} | {} | {} | {} | {} / {} | {} | {} |",
            index + 1,
            cell(&site.run.url),
            cell(&result.label()),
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
        assert!(summary.contains("| 4 | https://d.example/ | temps limite |"));
    }
}
