// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The built-in benchmark: measures what the compiler brings over the
//! reference interpreter on the same script.
//!
//! For each workload it reports:
//!
//! - the time to build the typed representation, and the time to generate
//!   machine code;
//! - the median run time of the reference interpreter, of the typed
//!   interpreter alone, and of the program with machine code;
//! - how many specialisations got machine code;
//! - how many executed operations still had to look at the type of a value,
//!   which does not depend on the machine;
//! - the objects allocated, the most alive at once, those freed by the cycle
//!   pass, and those still alive at the end, which must be none.
//!
//! Before timing, the typed interpreter (with type verification) and the
//! program with machine code must both give the result of the reference
//! interpreter.

use std::time::{Duration, Instant};

use crate::{Error, Limits, MemoryStats, Options, Value, build_typed, exec, reference, with_stack};

/// A script to measure.
#[derive(Clone, Debug)]
pub struct Workload {
    pub name: String,
    pub source: String,
}

/// What [`measure`] found for one workload.
#[derive(Clone, Debug)]
pub struct Measurement {
    pub name: String,
    /// Median time to parse, infer, lower and optimise the script.
    pub compile: Duration,
    /// Median time to generate machine code.
    pub native_compile: Duration,
    /// Median run time of the reference interpreter.
    pub reference: Duration,
    /// Median run time of the typed interpreter alone, without verification.
    pub interpreted: Duration,
    /// Median run time with machine code, without verification.
    pub native: Duration,
    pub specializations: usize,
    /// Specialisations with machine code, the script included.
    pub native_specializations: usize,
    pub reused: usize,
    /// Operations in the compiled program that still dispatch on a type.
    pub dynamic_sites: usize,
    /// Operations the reference interpreter executed; every one dispatches.
    pub reference_operations: u64,
    /// Typed operations the compiled program executed.
    pub typed_operations: u64,
    /// Operations the compiled program executed that still dispatched.
    pub dynamic_operations: u64,
    /// The result of the program with machine code.
    pub value: Value,
    /// Memory use of the program with machine code.
    pub memory: MemoryStats,
    /// Whether the typed interpreter, with type verification, and the
    /// program with machine code both produced the reference result.
    pub agrees: bool,
}

fn ratio(slow: Duration, fast: Duration) -> f64 {
    slow.as_secs_f64() / fast.as_secs_f64().max(f64::MIN_POSITIVE)
}

impl Measurement {
    /// How many times faster the typed interpreter ran than the reference.
    pub fn interpreted_speedup(&self) -> f64 {
        ratio(self.reference, self.interpreted)
    }

    /// How many times faster the program with machine code ran.
    pub fn speedup(&self) -> f64 {
        ratio(self.reference, self.native)
    }

    /// The same, counting every compile step: what a page that loads the
    /// script once and runs it once would see.
    pub fn speedup_with_compile(&self) -> f64 {
        ratio(
            self.reference,
            self.compile + self.native_compile + self.native,
        )
    }

    /// The share of dynamic dispatch the compiler removed, from 0 to 1.
    pub fn dispatch_removed(&self) -> f64 {
        if self.reference_operations == 0 {
            return 0.0;
        }
        1.0 - self.dynamic_operations as f64 / self.reference_operations as f64
    }
}

/// The scripts `nav-js bench` runs when no file is given.
pub fn workloads() -> Vec<Workload> {
    [
        (
            "fib",
            "function fib(n) { if (n < 2) return n; return fib(n - 1) + fib(n - 2); }\n\
             fib(24);",
        ),
        (
            "numeric-loop",
            "let sum = 0;\n\
             for (let i = 0; i < 300000; i++) { sum = (sum + i * i) % 1000003; }\n\
             sum;",
        ),
        (
            "collatz",
            "function steps(n) {\n\
               let count = 0;\n\
               while (n !== 1) { if (n % 2 === 0) n = n / 2; else n = 3 * n + 1; count++; }\n\
               return count;\n\
             }\n\
             let total = 0;\n\
             for (let n = 1; n < 3000; n++) total += steps(n);\n\
             total;",
        ),
        (
            "dream-add",
            "function add(a, b) { return a + b; }\n\
             let total = 0;\n\
             let last = \"\";\n\
             for (let i = 0; i < 30000; i++) {\n\
               total = add(total, i);\n\
               let label = add(\"n=\", i);\n\
               last = add(label, \"!\");\n\
             }\n\
             add(last, total);",
        ),
        (
            "string-build",
            "let out = \"\";\n\
             for (let i = 0; i < 3000; i++) { out = out + (i % 10); }\n\
             out > \"0123\";",
        ),
        (
            "typeof-dispatch",
            "function twice(v) { return typeof v === \"number\" ? v * 2 : 0; }\n\
             let sum = 0;\n\
             for (let i = 0; i < 50000; i++) { sum += twice(i) + twice(\"s\") + twice(null); }\n\
             sum;",
        ),
        (
            "objects",
            "let points = [];\n\
             for (let i = 0; i < 20000; i++) { points[i] = {x: i, y: i * 2}; }\n\
             let sum = 0;\n\
             for (let i = 0; i < points.length; i++) { sum += points[i].x + points[i].y; }\n\
             sum;",
        ),
        (
            "cycles",
            "let total = 0;\n\
             for (let i = 0; i < 20000; i++) {\n\
               let a = {i: i};\n\
               let b = {a: a};\n\
               a.b = b;\n\
               total += b.a.i;\n\
             }\n\
             total;",
        ),
        (
            "closures",
            "function counter() { let n = 0; return { inc: () => ++n, get: () => n }; }\n\
             const c = counter();\n\
             const add = (a) => (b) => a + b;\n\
             let total = 0;\n\
             for (let i = 0; i < 20000; i++) { c.inc(); total += add(i)(c.get()); }\n\
             total;",
        ),
        (
            "library",
            "const data = [];\n\
             for (let i = 0; i < 5000; i++) data.push((i * 7919) % 1000);\n\
             const sorted = data.slice().sort((a, b) => a - b);\n\
             const total = data.map((x) => x * 2).filter((x) => x % 3 === 0).reduce((a, b) => a + b, 0);\n\
             const text = JSON.stringify(sorted.slice(0, 100));\n\
             total + JSON.parse(text).length + sorted[2500];",
        ),
        (
            "union-loop",
            "let acc = 0;\n\
             let hits = 0;\n\
             for (let i = 0; i < 100000; i++) {\n\
               if (i % 3 === 0) acc = \"x\"; else acc = acc + 1;\n\
               if (acc === \"x11\") hits++;\n\
             }\n\
             hits;",
        ),
        (
            // The jobs run after the top-level code, whose value is the
            // result: the last job checks the sum and would fail the run.
            "promises",
            "let p = Promise.resolve(0);\n\
             for (let i = 0; i < 10000; i++) { p = p.then((v) => v + 1); }\n\
             const all = [];\n\
             for (let i = 0; i < 5000; i++) { all.push(new Promise((r) => r(i)).then((v) => v * 2)); }\n\
             Promise.all([p, Promise.all(all)]).then((pair) => {\n\
               if (pair[0] + pair[1].length !== 15000) throw new Error(\"wrong\");\n\
             });\n\
             all.length;",
        ),
        (
            "collections",
            "const m = new Map();\n\
             for (let i = 0; i < 20000; i++) m.set(\"k\" + (i % 5000), i);\n\
             let total = 0;\n\
             for (let i = 0; i < 20000; i++) {\n\
               if (m.has(\"k\" + i)) total += m.get(\"k\" + i);\n\
               m.delete(\"k\" + (i % 7));\n\
             }\n\
             const s = new Set();\n\
             m.forEach((v, k) => { s.add(v % 100); });\n\
             total + m.size + s.size;",
        ),
    ]
    .into_iter()
    .map(|(name, source)| Workload {
        name: name.to_owned(),
        source: source.to_owned(),
    })
    .collect()
}

/// Compiles and runs `source` `runs` times on each side, after one warm-up
/// run, and returns the medians.
///
/// Everything runs on one thread, so the times do not include starting it.
pub fn measure(
    name: &str,
    source: &str,
    runs: usize,
    limits: Limits,
) -> Result<Measurement, Error> {
    let runs = runs.max(1);
    with_stack(|| measure_here(name, source, runs, limits))?
}

fn measure_here(
    name: &str,
    source: &str,
    runs: usize,
    limits: Limits,
) -> Result<Measurement, Error> {
    let mut compile_times = Vec::with_capacity(runs);
    let mut native_times = Vec::with_capacity(runs);
    let mut program = None;
    for _ in 0..runs {
        let start = Instant::now();
        let mut built = build_typed(source, Options::default())?;
        compile_times.push(start.elapsed());
        let start = Instant::now();
        built.compile_native()?;
        native_times.push(start.elapsed());
        program = Some(built);
    }
    let Some(program) = program else {
        return Err(Error::new(
            crate::ErrorKind::Internal,
            "nothing was compiled",
        ));
    };
    let native = program.native.as_ref();
    let script = crate::parse(source)?;

    // Correctness first: the verified typed interpreter and the program with
    // machine code must both agree with the reference.
    let expected = reference::run(&script, limits)?;
    let typed = exec::run(&program.specs, None, limits, true);
    let with_native = exec::run(&program.specs, native, limits, true);
    let agrees = matches!(&typed, Ok(outcome) if outcome.value.same_value(&expected.value))
        && matches!(&with_native, Ok(outcome) if outcome.value.same_value(&expected.value));
    let memory = with_native
        .map(|outcome| outcome.memory)
        .unwrap_or_default();

    let mut reference_times = Vec::with_capacity(runs);
    let mut interpreted_times = Vec::with_capacity(runs);
    let mut run_times = Vec::with_capacity(runs);
    let interpreted = exec::run(&program.specs, None, limits, false)?;
    let mut result = exec::run(&program.specs, native, limits, false)?;
    for _ in 0..runs {
        let start = Instant::now();
        reference::run(&script, limits)?;
        reference_times.push(start.elapsed());

        let start = Instant::now();
        exec::run(&program.specs, None, limits, false)?;
        interpreted_times.push(start.elapsed());

        let start = Instant::now();
        result = exec::run(&program.specs, native, limits, false)?;
        run_times.push(start.elapsed());
    }

    let stats = program.stats;
    Ok(Measurement {
        name: name.to_owned(),
        compile: median(compile_times),
        native_compile: median(native_times),
        reference: median(reference_times),
        interpreted: median(interpreted_times),
        native: median(run_times),
        specializations: stats.specializations,
        native_specializations: stats.native_specializations,
        reused: stats.reused,
        dynamic_sites: stats.dynamic_operations,
        reference_operations: expected.counters.dynamic + expected.counters.typed,
        typed_operations: interpreted.counters.typed,
        dynamic_operations: interpreted.counters.dynamic,
        value: result.value,
        memory,
        agrees,
    })
}

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort_unstable();
    times.get(times.len() / 2).copied().unwrap_or_default()
}
