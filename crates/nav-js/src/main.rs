// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `nav-js`: compile, run and benchmark scripts with the experimental
//! JavaScript compiler.

use std::process::ExitCode;
use std::time::Duration;

use nav_js::bench::{self, Measurement, Workload};
use nav_js::{Limits, Value, compile, evaluate_with_output};

const USAGE: &str = "usage:
  nav-js dump <file.js>                print the specialisations of a script
  nav-js run <file.js>                 compile a script, run it and print its result
  nav-js batch <file>                  run every script of a file, separated by lines
                                       `//---`, three ways, and print one result per line
                                       (`mismatch` when the three ways disagree)
  nav-js bench [--runs N] [file.js...] compare the compiled program with the reference
                                       interpreter (built-in workloads when no file is given)";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("dump") => single_file(&args[1..]).and_then(dump),
        Some("run") => single_file(&args[1..]).and_then(run),
        Some("batch") => single_file(&args[1..]).and_then(batch),
        Some("bench") => bench_command(&args[1..]),
        Some("-h" | "--help") => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(USAGE.to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("nav-js: {message}");
            ExitCode::FAILURE
        }
    }
}

fn single_file(args: &[String]) -> Result<Workload, String> {
    match args {
        [path] => read(path),
        _ => Err(USAGE.to_owned()),
    }
}

fn read(path: &str) -> Result<Workload, String> {
    let source = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    Ok(Workload {
        name: path.to_owned(),
        source,
    })
}

fn dump(workload: Workload) -> Result<(), String> {
    let program =
        compile(&workload.source).map_err(|error| format!("{}:{error}", workload.name))?;
    print!("{}", program.dump());
    let stats = program.stats();
    println!(
        "\n-- {} functions, {} specializations ({} reused), {} dynamic operations",
        stats.functions, stats.specializations, stats.reused, stats.dynamic_operations
    );
    Ok(())
}

fn run(workload: Workload) -> Result<(), String> {
    let program =
        compile(&workload.source).map_err(|error| format!("{}:{error}", workload.name))?;
    let (result, output) = program.run_with_output(Limits::default());
    for line in output {
        println!("{line}");
    }
    let value = result.map_err(|error| format!("{}: {error}", workload.name))?;
    println!("{value}");
    Ok(())
}

/// Runs many scripts in one process, for comparisons with another engine.
/// Every script runs three ways: compiled with machine code, compiled and
/// interpreted with every type checked, and with the reference interpreter.
/// Prints what they agree on, the lines the script logged as `log<TAB>line`
/// then `ok<TAB>value` or `error<TAB>kind<TAB>message`, or `mismatch` with
/// all three results.
fn batch(workload: Workload) -> Result<(), String> {
    let text = workload.source.replace("\r\n", "\n");
    for source in text.split("\n//---\n") {
        let limits = Limits::default();
        let (native, typed, output) = match compile(source) {
            Ok(program) => {
                let (native, output) = program.run_with_output(limits);
                (native, program.interpret(limits), output)
            }
            Err(error) => (Err(error.clone()), Err(error), Vec::new()),
        };
        let (reference, reference_output) = evaluate_with_output(source, limits);
        let native = describe(&native);
        let typed = describe(&typed);
        let reference = describe(&reference);
        if native == typed && typed == reference && output == reference_output {
            for line in output {
                println!("log\t{line}");
            }
            println!("{native}");
        } else {
            println!("mismatch\tnative {native}\ttyped {typed}\treference {reference}");
        }
    }
    Ok(())
}

fn describe(result: &Result<Value, nav_js::Error>) -> String {
    match result {
        Ok(value) => format!("ok\t{value}"),
        Err(error) => format!("error\t{:?}\t{}", error.kind(), error.message()),
    }
}

fn bench_command(args: &[String]) -> Result<(), String> {
    let mut runs = 5;
    let mut workloads = Vec::new();
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--runs" {
            runs = args
                .get(index + 1)
                .and_then(|value| value.parse().ok())
                .filter(|runs| *runs > 0)
                .ok_or_else(|| "--runs needs a positive number".to_owned())?;
            index += 2;
        } else {
            workloads.push(read(&args[index])?);
            index += 1;
        }
    }
    if workloads.is_empty() {
        workloads = bench::workloads();
    }

    if cfg!(debug_assertions) {
        println!(
            "note: debug build; run with `cargo run -p nav-js --release -- bench` for timings"
        );
    }
    println!("nav-js bench: median of {runs} runs per workload");
    println!(
        "speedups are against the reference interpreter; `+compile` adds both compile times\n"
    );
    println!(
        "{:<16} {:>9} {:>9} {:>10} {:>10} {:>10} {:>8} {:>8} {:>9} {:>7}",
        "workload",
        "compile",
        "codegen",
        "reference",
        "typed IR",
        "native",
        "typed",
        "native",
        "+compile",
        "native"
    );
    println!(
        "{:<16} {:>9} {:>9} {:>10} {:>10} {:>10} {:>8} {:>8} {:>9} {:>7}",
        "", "", "", "", "", "", "speedup", "speedup", "speedup", "specs"
    );

    let mut failures = 0;
    for workload in &workloads {
        match bench::measure(&workload.name, &workload.source, runs, Limits::default()) {
            Ok(measurement) => {
                print_row(&measurement);
                if !measurement.agrees {
                    failures += 1;
                }
            }
            Err(error) => {
                failures += 1;
                println!("{:<16} error: {error}", workload.name);
            }
        }
    }

    println!();
    if failures == 0 {
        println!("all results match the reference interpreter");
        Ok(())
    } else {
        Err(format!(
            "{failures} workload(s) failed or disagree with the reference interpreter"
        ))
    }
}

fn print_row(measurement: &Measurement) {
    println!(
        "{:<16} {:>9} {:>9} {:>10} {:>10} {:>10} {:>7.2}x {:>7.1}x {:>8.1}x {:>7}{}",
        measurement.name,
        duration(measurement.compile),
        duration(measurement.native_compile),
        duration(measurement.reference),
        duration(measurement.interpreted),
        duration(measurement.native),
        measurement.interpreted_speedup(),
        measurement.speedup(),
        measurement.speedup_with_compile(),
        format!(
            "{}/{}",
            measurement.native_specializations,
            measurement.specializations + 1
        ),
        if measurement.agrees { "" } else { "  MISMATCH" },
    );
    println!(
        "{:<16} dispatch {} -> {} ({:.0}% removed), {} dynamic sites; result: {}",
        "",
        count(measurement.reference_operations),
        count(measurement.dynamic_operations),
        measurement.dispatch_removed() * 100.0,
        measurement.dynamic_sites,
        short(&measurement.value)
    );
    let memory = measurement.memory;
    if memory.allocated > 0 {
        println!(
            "{:<16} objects: {} allocated, peak {}, {} freed by the cycle pass, {} leaked",
            "",
            count(memory.allocated),
            memory.peak,
            count(memory.collected),
            memory.live
        );
    }
}

fn duration(duration: Duration) -> String {
    let millis = duration.as_secs_f64() * 1000.0;
    if millis < 1.0 {
        format!("{:.0} us", millis * 1000.0)
    } else {
        format!("{millis:.1} ms")
    }
}

fn count(count: u64) -> String {
    if count >= 1_000_000 {
        format!("{:.1}M", count as f64 / 1e6)
    } else if count >= 1_000 {
        format!("{:.1}k", count as f64 / 1e3)
    } else {
        count.to_string()
    }
}

fn short(value: &Value) -> String {
    let text = value.to_string();
    if text.chars().count() > 60 {
        let head: String = text.chars().take(57).collect();
        format!("{head}...")
    } else {
        text
    }
}
