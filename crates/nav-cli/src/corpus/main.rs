// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `nav-corpus`: measures how much of a fixed list of sites Nav runs.
//!
//! `run` loads each site's page in its own `nav` process, with
//! `--script-report`, a few at a time and each within a time limit, so
//! that a hang, a panic or a stack overflow on one site cannot take the
//! run down; then it writes the summary. `summarize` writes the summary
//! again from the reports of a run. `corpus/README.md` describes the
//! method.

use std::env;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

mod normalize;
mod parse;
mod summary;

use parse::{Exit, RunLine};

const USAGE: &str = "usage: nav-corpus run <sites.txt> <out-dir> [--jobs n] [--timeout seconds] [--nav path] [--label text]\n       nav-corpus summarize <out-dir>\n\n`run` loads the page of each site of the list (one URL per line; blank lines and lines starting with # are skipped) in its own `nav` process with --script-report, n at a time (6 by default), each stopped after the time limit (150 s by default), writes the reports in <out-dir>/reports, the list of runs in <out-dir>/runs.tsv and the summary in <out-dir>/summary.md. `nav` is the binary next to nav-corpus unless --nav says otherwise; it must be built with the `scripts` feature. --label is shown in the summary, such as the commit measured. `summarize` writes the summary again from what `run` left.";

/// The name of the list of runs in the output directory.
const RUNS: &str = "runs.tsv";

/// The name of the summary in the output directory.
const SUMMARY: &str = "summary.md";

fn main() -> ExitCode {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let result = match arguments.first().map(String::as_str) {
        Some("run") => run_command(&arguments[1..]),
        Some("summarize") => match &arguments[1..] {
            [out] => write_summary(Path::new(out)),
            _ => Err(Failure::Usage("summarize expects the output directory")),
        },
        _ => Err(Failure::Usage("expected `run` or `summarize`")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure::Usage(message)) => {
            eprintln!("nav-corpus: {message}");
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
        Err(Failure::Io(error)) => {
            eprintln!("nav-corpus: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Why `nav-corpus` stops.
enum Failure {
    Usage(&'static str),
    Io(io::Error),
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// What `run` was asked.
struct Settings {
    sites: PathBuf,
    out: PathBuf,
    jobs: usize,
    timeout: Duration,
    nav: PathBuf,
    label: String,
}

fn run_command(arguments: &[String]) -> Result<(), Failure> {
    let mut positional = Vec::new();
    let mut jobs = 6;
    let mut timeout = Duration::from_secs(150);
    let mut nav = None;
    let mut label = String::new();
    let mut arguments = arguments.iter();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--jobs" => {
                jobs = arguments
                    .next()
                    .and_then(|value| value.parse().ok())
                    .filter(|&jobs| jobs > 0)
                    .ok_or(Failure::Usage("--jobs expects a positive number"))?;
            }
            "--timeout" => {
                let seconds: f64 = arguments
                    .next()
                    .and_then(|value| value.parse().ok())
                    .filter(|&seconds: &f64| seconds.is_finite() && seconds > 0.0)
                    .ok_or(Failure::Usage(
                        "--timeout expects a positive number of seconds",
                    ))?;
                timeout = Duration::from_secs_f64(seconds);
            }
            "--nav" => {
                nav = Some(PathBuf::from(
                    arguments
                        .next()
                        .ok_or(Failure::Usage("--nav expects a path"))?,
                ));
            }
            "--label" => {
                label = arguments
                    .next()
                    .ok_or(Failure::Usage("--label expects a text"))?
                    .clone();
            }
            _ if argument.starts_with("--") => return Err(Failure::Usage("unexpected option")),
            _ => positional.push(PathBuf::from(argument)),
        }
    }
    let [sites, out] = <[PathBuf; 2]>::try_from(positional)
        .map_err(|_| Failure::Usage("run expects the list of sites and the output directory"))?;
    let nav = match nav {
        Some(nav) => nav,
        None => env::current_exe()?.with_file_name(format!("nav{}", env::consts::EXE_SUFFIX)),
    };
    run(&Settings {
        sites,
        out: out.clone(),
        jobs,
        timeout,
        nav,
        label,
    })?;
    write_summary(&out)
}

/// The URLs of a list of sites.
fn read_sites(path: &Path) -> io::Result<Vec<String>> {
    Ok(fs::read_to_string(path)?
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect())
}

/// The file of the report of the site at `index`, and of what `nav`
/// printed on its standard error.
fn report_paths(out: &Path, index: usize) -> (PathBuf, PathBuf) {
    let reports = out.join("reports");
    (
        reports.join(format!("{:03}.tsv", index + 1)),
        reports.join(format!("{:03}.stderr", index + 1)),
    )
}

/// Loads every site, and writes the list of runs.
fn run(settings: &Settings) -> io::Result<()> {
    let sites = read_sites(&settings.sites)?;
    fs::create_dir_all(settings.out.join("reports"))?;
    let started = Instant::now();
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let runs: Mutex<Vec<Option<RunLine>>> = Mutex::new(vec![None; sites.len()]);
    thread::scope(|scope| {
        for _ in 0..settings.jobs.min(sites.len().max(1)) {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::SeqCst);
                    let Some(url) = sites.get(index) else {
                        break;
                    };
                    let line = run_site(settings, index, url);
                    let finished = done.fetch_add(1, Ordering::SeqCst) + 1;
                    eprintln!(
                        "[{finished}/{}] {url}: {} in {:.1} s",
                        sites.len(),
                        match &line.exit {
                            Exit::Code(Some(code)) => format!("exit {code}"),
                            Exit::Code(None) => "killed".to_owned(),
                            Exit::Timeout => "time limit".to_owned(),
                            Exit::Spawn(error) => format!("not started: {error}"),
                        },
                        line.millis / 1000.0
                    );
                    if let Ok(mut runs) = runs.lock() {
                        runs[index] = Some(line);
                    }
                }
            });
        }
    });
    let wall = started.elapsed();
    let runs = runs.into_inner().unwrap_or_default();
    let mut text = String::new();
    for (key, value) in [
        ("date", today()),
        ("nav-version", env!("CARGO_PKG_VERSION").to_owned()),
        ("label", settings.label.clone()),
        ("jobs", settings.jobs.to_string()),
        ("timeout", format!("{}", settings.timeout.as_secs_f64())),
        ("wall", format!("{:.1}", wall.as_secs_f64() * 1000.0)),
    ] {
        text.push_str(&format!("# {key}={}\n", escape(&value)));
    }
    for (index, run) in runs.iter().enumerate() {
        let Some(run) = run else {
            continue;
        };
        let (result, detail) = match &run.exit {
            Exit::Code(code) => (
                "exit",
                code.map(|code| code.to_string()).unwrap_or_default(),
            ),
            Exit::Timeout => ("timeout", String::new()),
            Exit::Spawn(error) => ("spawn", error.clone()),
        };
        text.push_str(&format!(
            "{}\t{}\t{result}\t{}\t{:.1}\n",
            index + 1,
            escape(&run.url),
            escape(&detail),
            run.millis
        ));
    }
    fs::write(settings.out.join(RUNS), text)
}

/// Loads one site in its own `nav` process, within the time limit.
fn run_site(settings: &Settings, index: usize, url: &str) -> RunLine {
    let (report, stderr) = report_paths(&settings.out, index);
    let started = Instant::now();
    let line = |exit| RunLine {
        url: url.to_owned(),
        exit,
        millis: started.elapsed().as_secs_f64() * 1000.0,
    };
    let stderr = match File::create(&stderr) {
        Ok(file) => Stdio::from(file),
        Err(_) => Stdio::null(),
    };
    let child = Command::new(&settings.nav)
        .arg(url)
        .arg("--script-report")
        .arg(&report)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr)
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(error) => return line(Exit::Spawn(error.to_string())),
    };
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return line(Exit::Code(status.code())),
            Ok(None) if started.elapsed() >= settings.timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return line(Exit::Timeout);
            }
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return line(Exit::Spawn(error.to_string()));
            }
        }
    }
}

/// Writes the summary of the run in `out`.
fn write_summary(out: &Path) -> Result<(), Failure> {
    let (settings, runs) = parse::parse_runs(&fs::read_to_string(out.join(RUNS))?);
    let sites: Vec<summary::Site> = runs
        .into_iter()
        .enumerate()
        .map(|(index, run)| {
            let (report, _) = report_paths(out, index);
            let report = fs::read(&report)
                .ok()
                .map(|bytes| parse::parse_report(&String::from_utf8_lossy(&bytes)));
            summary::Site { run, report }
        })
        .collect();
    let text = summary::summarize(&settings, &sites);
    let path = out.join(SUMMARY);
    fs::write(&path, text)?;
    eprintln!("nav-corpus: wrote {}", path.display());
    Ok(())
}

/// Escapes a field of the list of runs as `nav` does its reports.
fn escape(field: &str) -> String {
    field
        .replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

/// Today's date, in UTC, as `YYYY-MM-DD`.
fn today() -> String {
    let days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() / 86_400);
    civil_date(i64::try_from(days).unwrap_or(0))
}

/// The date `days` after 1970-01-01, in the proleptic Gregorian calendar.
fn civil_date(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(civil_date(0), "1970-01-01");
        assert_eq!(civil_date(11_016), "2000-02-29");
        assert_eq!(civil_date(20_802), "2026-12-15");
    }
}
