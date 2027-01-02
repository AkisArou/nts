//! Measures what the compiler is for.
//!
//! # What each column answers
//!
//! "Compiles TypeScript to native code" is only worth doing if the native code
//! is fast, and "fast" is a comparison. Each variant answers a different
//! question, and the interesting answers are the gaps between them:
//!
//! - **C++** is one hand-written reference per case, being what a C++
//!   programmer would actually write for that program. It is the ceiling, and
//!   the gap to it is a codegen defect.
//! - **nts f64** is this compiler's own output with number specialization
//!   turned off. The gap between it and `nts` is not a defect: it is the prize
//!   for proving a `number` is integral, and it prices that analysis --
//!   seventeen times on `accumulate`, nine on `checksum`.
//! - **Node** is the thing being replaced. The gap to it is the argument for
//!   the project existing. **Bun** is the same question asked of the other
//!   engine.
//!
//! This used to describe three references including a `C (int64)`, and said
//! that reaching it "means the *compiler* is done". There has been no such
//! column since the two C references became one, eighty lines below -- and a
//! goal was written against the sentence rather than the code, which is what a
//! stale comment costs.
//!
//! # Checksums
//!
//! Every variant returns a value and the runner compares them. A benchmark that
//! only measures time rewards a backend for computing the wrong answer quickly,
//! which is the easiest possible way to win.

use anyhow::{Context, Result, bail, ensure};
use camino::{Utf8Path, Utf8PathBuf};
use nts_bench_workload::{self as workload, capture_snapshot, is_launch_case};
use nts_codegen_common::compile_flags::{self, NativeCpu};
use nts_core::hir;
use serde::{Deserialize, Serialize};

mod build;
mod capture;
mod cli;
mod count_noise;
/// Counting mode: fixed-work `instructions:u` under perf's control FIFO.
mod execution;
mod harness_shape;
mod loop_host;
mod reference_link;
mod references;
mod reserved;
mod results;
#[cfg(test)]
#[path = "workload.rs"]
mod workload_tests;

/// One measurement.
#[derive(Serialize, Deserialize)]
struct Measured {
    ns_per_op: f64,
    checksum: String,
    /// Slowest pass over fastest, across `RUNS` processes.
    spread: f64,
    /// The JVM driver's warm-up reached its cap with the JIT still compiling,
    /// so this pass may have timed its first tier (`Bench.settle`).
    #[serde(default)]
    warm_capped: bool,
    /// User instructions inside the counted bracket, `--count` only.
    #[serde(default)]
    instructions: Option<u64>,
    /// The fixed repetitions that bracket counted.
    #[serde(default)]
    counted_reps: Option<u64>,
    /// The count driver's marks on a JIT count it did not confirm.
    #[serde(flatten)]
    marks: CountMarks,
}

/// The count driver's marks on a JIT count it accepted without confirming
/// it: at its reach short of the timed path's horizon (`reach_limited`), and
/// never settled there (`unsettled`). An unsettled count is never a
/// reference: the structured count line carries the mark so that no band
/// cohort, base or head takes it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct CountMarks {
    /// The warmest count within the count driver's cap, not a confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reach_limited: Option<ReachLimited>,
    /// Accepted at its reach because it could warm no further, its windows
    /// still apart: never settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unsettled: Option<Unsettled>,
}

/// count-driver.ts's mark on a count that never settled: its warmup and
/// reach, its two work windows an operation, their ratio and the ratio it was
/// held to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Unsettled {
    warmup: u64,
    reach: u64,
    work_1_per_op: f64,
    work_2_per_op: f64,
    ratio: f64,
    reference: f64,
}

impl CountMarks {
    /// The marks in a count's calibration: each one's warmup is the
    /// calibration's own.
    fn of(calibration: &serde_json::Value) -> Result<Self> {
        let marks: Self = serde_json::from_value(serde_json::json!({
            "reach_limited": calibration["reach_limited"], "unsettled": calibration["unsettled"]
        }))
        .context("invalid count mark")?;
        let warmup = calibration["warmup"].as_u64();
        for (name, marked) in [
            (
                "reach-limited",
                marks.reach_limited.as_ref().map(|mark| mark.warmup),
            ),
            (
                "unsettled",
                marks.unsettled.as_ref().map(|mark| mark.warmup),
            ),
        ] {
            if let Some(marked) = marked
                && warmup != Some(marked)
            {
                bail!(
                    "invalid {name} mark: its warmup {marked} is not its calibration's, {warmup:?}"
                );
            }
        }
        Ok(marks)
    }
}

/// count-driver.ts's mark on a count accepted at its reach below
/// `HORIZON_OPS`: the warmup it took, and the warmup its cap allows at the
/// operation it measured, which a count planned from a cheaper operation
/// may be past.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct ReachLimited {
    warmup: u64,
    reach: u64,
    per_operation_instructions: f64,
    cap_instructions: u64,
}

/// Which translation unit, if any, the compiler contributes to a variant.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Generated {
    /// Hand-written C++ only.
    None,
    /// Compiled by nts, number specialization on.
    Specialized,
    /// Compiled by nts with specialization disabled — the same program, every
    /// number an f64. The gap between this and `Specialized` is what the
    /// analysis is worth, measured rather than argued.
    Unspecialized,
    /// The same program through the second backend, as textual LLVM IR.
    ///
    /// A column rather than a mode, because the interesting comparison is
    /// *against the first backend on the same machine in the same run* -- and
    /// because both then have to produce the same checksum as C++, node and
    /// bun, which makes every bench run a cross-backend correctness check as
    /// well as a measurement.
    ///
    /// This is the one variant allowed to be missing. The second backend
    /// refuses what it has not learned, and a case it cannot render is a blank
    /// cell: the C backend's number is still worth having, and the gap is the
    /// point rather than an embarrassment to hide by failing the row.
    Llvm,
    /// Class files, run by `java`. Not a C++ file linked against a generated
    /// object: a different artifact *and* a different runner, which is the same
    /// split `run_native`/`run_jvm` already made in the differential.
    Jvm,
    /// Are We Fast Yet's **own** Java, run under the same harness.
    ///
    /// The reference every other column lacks: an implementation in the target
    /// language, so the ratio against it is about this compiler's codegen and
    /// not about the runtime underneath it. A C++ reference cannot say that --
    /// `nts (jvm)` against `C++` mixes a codegen difference with a
    /// HotSpot-versus-clang difference and cannot separate them.
    ///
    /// Theirs rather than one written here, deliberately. A reference the
    /// author of the thing being measured also wrote is not a reference. The
    /// cost of that choice is stated rather than hidden: AWFY's Java is
    /// constrained to the suite's cross-language core, so `benchmark()` returns
    /// `Object` and boxes its result once per call -- against a body that is
    /// hundreds of operations, which is why this is a footnote and not a
    /// correction.
    ///
    /// Only the `awfy-*` cases have one, and every other case leaves the cell
    /// blank on the same bargain the LLVM column keeps.
    JavaReference,
}

/// What a variant is called and how it is built.
struct Variant {
    label: &'static str,
    /// The C++ file supplying `bench_run`, relative to the case directory.
    source: &'static str,
    generated: Generated,
}

impl Variant {
    fn binary(&self, out: &Utf8Path, name: &str) -> Utf8PathBuf {
        out.join(format!(
            "{name}.{}",
            self.label.replace([' ', '(', ')'], "")
        ))
    }
    fn column(&self) -> &'static str {
        match self.generated {
            Generated::Specialized => "nts C",
            Generated::Unspecialized => "nts f64",
            Generated::Llvm => "nts LLVM",
            Generated::Jvm => "nts JVM",
            Generated::JavaReference => "Java",
            Generated::None => "C++",
        }
    }
}

/// One hand-written reference per case, and it is C++.
///
/// There used to be two, `C (double)` and `C (int)`, because it was not obvious
/// which was a fair ceiling -- and the README carried a footnote apologising for
/// that. The double one was really answering "what does the conservative
/// lowering cost", and `nts f64` answers that better: it measures the compiler's
/// actual output rather than a hand-written simulation of it. So the reference is
/// now singular and means one thing -- what a C++ programmer writes -- and each
/// `ref.cpp` says in a comment why that is what it is for that program.
const VARIANTS: &[Variant] = &[
    Variant {
        label: "nts",
        source: "case.ts",
        generated: Generated::Specialized,
    },
    Variant {
        label: "nts f64",
        source: "case.ts",
        generated: Generated::Unspecialized,
    },
    Variant {
        label: "C++",
        source: "ref.cpp",
        generated: Generated::None,
    },
    Variant {
        label: "nts (llvm)",
        source: "case.ts",
        generated: Generated::Llvm,
    },
    Variant {
        label: "nts (jvm)",
        source: "case.ts",
        generated: Generated::Jvm,
    },
    Variant {
        label: "Java",
        source: "ref.java",
        generated: Generated::JavaReference,
    },
];

/// Cases where the two hand-written references legitimately differ by more than
/// the guard below tolerates, each with the reason it is real.
///
/// The guard exists because a reference running the wrong iteration count is
/// invisible to the checksum, and it is right about numeric kernels: Java beats
/// C++ on rows here and cannot beat it by an order of magnitude. But a *language
/// level* difference in the cost of one operation is not a mistake, and refusing
/// to print it would make a real 150x gap look exactly like a broken reference
/// -- which is the thing this repository refuses to let happen to a refusal and
/// an absence, and the same argument applies here.
///
/// So the escape is per case and carries its reason in the table rather than in
/// a threshold. Adding a row is a claim that the gap was investigated.
const WIDE_REFERENCE_GAPS: &[(&str, &str)] = &[(
    "exceptions",
    "`new RuntimeException` calls `fillInStackTrace`, which walks the stack and \
     allocates a `StackTraceElement[]`, 12,500 times per operation. C++ pays \
     nothing to construct a thrown value. The two references do the same work \
     and the operation itself costs two orders of magnitude more in one of \
     them, which is what this row exists to report.",
)];

/// A run the reserved core did not admit, which measured nothing.
#[derive(Debug)]
struct NotAdmitted(String);

impl std::fmt::Display for NotAdmitted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "not admitted: {}", self.0)
    }
}

impl std::error::Error for NotAdmitted {}

/// The exit of a run that did not start: `with-lock.sh`'s own when it does
/// not admit one (`EX_TEMPFAIL`), so a caller that asks again later -- the full
/// check's nightly -- tells it from a run that failed.
const NOT_ADMITTED_EXIT: i32 = 75;

/// Refuse to begin, or note the row measured anyway, when another program is
/// on the reserved core.
///
/// A timed run wants CPU 4 to itself and its sibling 5 idle, and nothing more
/// (reserved.rs): gates and other sessions' compiles run on the other CPUs,
/// and each row records the machine's load and free memory beside it.
/// `with-lock.sh` admits a run once the pair has been quiet for 45 s; this
/// looks again, for a second, at the start and before every case, when
/// nothing of this run is on the pair -- its timed children run on CPU 4 only
/// while a case measures -- so a program found on either is another's.
///
/// It used to ask whether any `nts` ran anywhere on the machine, which on a
/// machine whose landing checks run all night kept the nightly run from ever
/// starting.
fn reserved_core_busy(when: &str) -> Option<String> {
    match glance() {
        Ok(None) => None,
        Ok(Some(cpu)) => Some(reserved_note(cpu, when)),
        Err(error) => Some(format!(
            "the reserved CPUs 4-5 could not be read {when} ({error:#}), and what cannot be read is not known to be quiet"
        )),
    }
}

/// The reserved CPU a program ran on during a one-second look, if any.
fn glance() -> Result<Option<u32>> {
    let before = reserved::read()?;
    std::thread::sleep(std::time::Duration::from_secs(1));
    Ok(reserved::program_on(
        &before,
        &reserved::read()?,
        &reserved::CPUS,
        reserved::RUNNING_PERCENT,
    ))
}

/// A program on the sibling while a case measured, from the counters read as
/// it began. Over the case itself only CPU 5 can be judged: CPU 4 runs the
/// case's own timed children.
fn sibling_busy(before: Option<[reserved::Ticks; 2]>) -> Option<String> {
    let before = before?;
    let after = reserved::read().ok()?;
    reserved::program_on(
        &before,
        &after,
        &[reserved::CPUS[1]],
        reserved::AVERAGE_PERCENT,
    )
    .map(|cpu| reserved_note(cpu, "while this case was measured"))
}

/// Say beside the row what disturbed it, if anything did.
fn disturbance_note(name: &str, disturbance: Option<&str>) {
    if let Some(warning) = disturbance {
        println!("note: {name:<16} {warning}");
    }
}

/// What a program found on reserved `cpu` means for the row.
fn reserved_note(cpu: u32, when: &str) -> String {
    let role = if cpu == reserved::CPUS[0] {
        "the CPU a timed run uses"
    } else {
        "the sibling a timed run keeps idle"
    };
    format!(
        "another program ran on CPU {cpu}, {role}, {when}; a timed run wants CPU 4 to itself and CPU 5 idle -- \
         `tooling/gate/with-lock.sh` admits a run once they are"
    )
}

/// The tree this run measures and publishes into.
///
/// `--root` when given, and otherwise the tree this binary was *compiled* in,
/// because `env!("CARGO_MANIFEST_DIR")` is baked in at build time. That default
/// is load-bearing and quietly so: it means a binary built in the main checkout
/// rewrites the main checkout's `results/benchmarks/` even when run from a worktree
/// pinned for the measurement, and the only reason a publish lands in the
/// pinned tree is that whoever ran it also built it there.
///
/// `nts-suite` does not share it: a gate step run from a sealed tree once edited
/// the live checkout's outcome table that way, so `nts-suite` takes `--root`
/// and `--report` and has no destination of its own.
///
/// Kept as the default rather than replaced, because building where you measure
/// is the right discipline and this makes it explicit rather than accidental.
fn repository_root(given: Option<&str>) -> Result<Utf8PathBuf> {
    if let Some(given) = given {
        return Utf8PathBuf::from(given)
            .canonicalize_utf8()
            .context("locating the repository root named by `--root`");
    }
    Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize_utf8()
        .context("locating the repository root")
}

fn main() -> Result<()> {
    let result = run();
    if let Err(error) = &result
        && error.is::<build::NotMeasured>()
    {
        eprintln!("{error:#}");
        std::process::exit(2);
    }
    if let Err(error) = &result
        && error.is::<NotAdmitted>()
    {
        eprintln!("{error:#}");
        std::process::exit(NOT_ADMITTED_EXIT);
    }
    result
}

fn run() -> Result<()> {
    let args = cli::parse(std::env::args().skip(1))?;
    if args.command == cli::Command::Help {
        println!("{}", cli::USAGE);
        return Ok(());
    }
    validate_lanes()?;
    let root = repository_root(args.root.as_deref())?;
    let sitting = args
        .sitting
        .as_deref()
        .map(|directory| results::command(&root, "sitting-directory", &[directory]))
        .transpose()?;
    if let Some(directory) = &sitting {
        println!("Benchmark sitting: {directory} (scratch evidence)");
    }
    let counting_run = matches!(args.command, cli::Command::Count(_));
    let requested = match args.command {
        cli::Command::Render(path) => {
            let path = path.map_or_else(|| run_file(&root), Utf8PathBuf::from);
            return render(&root, &path);
        }
        cli::Command::Measure(cases) | cli::Command::Count(cases) => match &args.group {
            Some(group) => results::group_cases(&root, group)?,
            None => cases,
        },
        cli::Command::Help => unreachable!("handled before setup"),
    };
    let cases = selected_cases(&root, &requested)?;
    // A counting run takes no measurement lock and never touches the
    // reserved cores: its counts are fixed work on any other CPU.
    if !counting_run && let Some(warning) = reserved_core_busy("before this run started") {
        return Err(NotAdmitted(warning).into());
    }

    let out = args
        .out
        .as_deref()
        .map_or_else(|| root.join("target/bench"), Utf8PathBuf::from);
    std::fs::create_dir_all(&out).context("creating the build directory")?;
    // Canonical from here on: every consumer (the host columns, the count
    // FIFOs, the comparators' outputs) runs some of its children from a
    // workspace of their own, where a relative path names something else.
    let out = out
        .canonicalize_utf8()
        .with_context(|| format!("locating the build directory {out}"))?;
    // Written once; every case compiles against them.
    //
    // Every support file rather than the runtime alone, and unconditionally:
    // one build directory is shared by every case, so writing only what the
    // *current* case needs would leave the next one without it. Which of them
    // reaches a binary is still per-case -- `nts_unicode.c` goes on a command
    // line only when that case's program calls into it.
    for file in nts_codegen_c::support_files(nts_codegen_c::UnicodeNeeds::ALL) {
        file.write(out.as_std_path())
            .with_context(|| format!("writing {}", file.name))?;
    }
    for (name, contents) in [
        (nts_codegen_c::JSON_SOURCE_NAME, nts_codegen_c::JSON_SOURCE),
        (
            nts_codegen_c::TABLE_PROTOTYPE_HEADER_NAME,
            nts_codegen_c::TABLE_PROTOTYPE_HEADER,
        ),
        (
            nts_codegen_c::TABLE_PROTOTYPE_SOURCE_NAME,
            nts_codegen_c::TABLE_PROTOTYPE_SOURCE,
        ),
    ] {
        std::fs::write(out.join(name), contents).with_context(|| format!("writing {name}"))?;
    }

    if counting_run {
        let counting = Counting {
            cpu: execution::count_cpu()?,
            out: out.clone(),
            root: root.clone(),
            reads: Vec::new(),
            counted_at: results::counted_at(&root)?,
            settling: Settling::Aot,
            driver: match args.count_driver.as_deref() {
                Some(path) => Utf8Path::new(path)
                    .canonicalize_utf8()
                    .with_context(|| format!("locating the count driver {path}"))?,
                None => root.join("tooling/bench/count-driver.ts"),
            },
        };
        let mut counts = CountsFile::create(args.counts.as_deref())?;
        // The sources this binary was built from: a reader holds them to the
        // commit it says the counts are of.
        counts.write(&serde_json::json!({
            "version": 1, "status": "header",
            "source_digest": env!("NTS_BENCH_SOURCE_DIGEST")
        }))?;
        return count_cases(&root, &out, &cases, &counting, &mut counts);
    }

    println!("{}", results::command(&root, "header", &[])?);

    let metadata = results::begin(&root)?;
    let lanes = wanted_lanes();
    let journal = args
        .journal
        .as_deref()
        .map(|path| {
            results::Journal::create(
                path,
                &serde_json::json!({
                    "version": 1, "metadata": metadata, "lanes": lanes, "requested": requested,
                    "cases": cases.iter().filter_map(|case| case.file_name()).collect::<Vec<_>>()
                }),
            )
        })
        .transpose()?;
    let (run, rows) = measure_cases(&root, &out, &cases, metadata, requested, lanes, journal)?;
    finish(&root, &run, &rows, &cases, sitting.as_deref())
}

/// Instructions per counted op, rounded to the nearest whole instruction.
fn per_op(instructions: u64, reps: u64) -> u64 {
    (instructions + reps / 2) / reps
}

/// The columns a counted row prints, in the table's order: index into a
/// case's variant results where the column is one, else its host cell.
fn count_cell(measured: &Measurements, at: Option<usize>, host: Option<&str>) -> String {
    let cell: Option<&Measured> = match (at, host) {
        (Some(at), _) => measured.results.get(at).and_then(Option::as_ref),
        (None, Some("node")) => measured.node.as_ref(),
        (None, Some("Bun JIT")) => measured.bun.as_ref(),
        _ => None,
    };
    if let Some(cell) = cell
        && let (Some(instructions), Some(reps)) = (cell.instructions, cell.counted_reps)
        && reps > 0
    {
        return per_op(instructions, reps).to_string();
    }
    if let Some(host) = host
        && at.is_none()
        && let Some(hosts) = &measured.hosts
    {
        let cell = &hosts["cells"][host];
        if cell["status"] == "OK"
            && let (Some(instructions), Some(reps)) =
                (cell["instructions"].as_u64(), cell["counted_reps"].as_u64())
            && reps > 0
        {
            return per_op(instructions, reps).to_string();
        }
    }
    "--".to_owned()
}

/// A counted column's marks: a generated column's from its measurement, a
/// host column's from its counted cell.
fn column_marks(
    measured: &Measurements,
    at: Option<usize>,
    host: Option<&str>,
) -> Result<CountMarks> {
    match (at, host) {
        (Some(at), _) => Ok(measured
            .results
            .get(at)
            .and_then(Option::as_ref)
            .map(|cell| cell.marks.clone())
            .unwrap_or_default()),
        (None, Some(host)) => match &measured.hosts {
            Some(hosts) if hosts["cells"][host]["status"] == "OK" => {
                CountMarks::of(&hosts["cells"][host]["details"]["calibration"])
            }
            _ => Ok(CountMarks::default()),
        },
        (None, None) => Ok(CountMarks::default()),
    }
}

/// Name each counted cell the count driver accepted without confirming it,
/// beside its row: one at its reach below the timed path's horizon, the
/// warmest count within the cap, and one that never settled there, whose
/// value is never a reference.
fn count_notes(measured: &Measurements, columns: &[CountColumn]) -> Result<Vec<String>> {
    let mut notes = Vec::new();
    for &(name, at, host, _) in columns {
        let marks = column_marks(measured, at, host)?;
        if let Some(mark) = marks.unsettled {
            notes.push(format!(
                "note: {:<16} {name} unsettled at warmup {}: work windows {:.1} and {:.1} instructions an operation, a ratio of {:.4} against its reference's {:.4}, at its reach of {} operations; accepted, never settled, never a reference",
                measured.shown, mark.warmup, mark.work_1_per_op, mark.work_2_per_op, mark.ratio, mark.reference, mark.reach
            ));
        }
        if let Some(mark) = marks.reach_limited {
            notes.push(format!(
                "note: {:<16} {name} reach-limited (cap-limited): accepted at warmup {}, at or past its reach of {} operations at {:.1} instructions an operation within {} instructions, the warmest count the instrument takes, not a confirmation",
                measured.shown, mark.warmup, mark.reach, mark.per_operation_instructions, mark.cap_instructions
            ));
        }
    }
    Ok(notes)
}

/// Report host counts lost to calibration, disagreement or a bound. Retain
/// timed-out cells beside the counts from the rest of the row.
fn note_uncounted_hosts(measured: &Measurements) -> serde_json::Map<String, serde_json::Value> {
    let mut timeouts = serde_json::Map::new();
    let Some(cells) = measured
        .hosts
        .as_ref()
        .and_then(|hosts| hosts["cells"].as_object())
    else {
        return timeouts;
    };
    for (column, cell) in cells {
        let reason = cell["reason"].as_str().unwrap_or("gave no count");
        if cell["status"] == "INVALID" {
            println!("note: {:<16} {column} {reason}", measured.shown);
        } else if cell["status"] == "TIMED_OUT" {
            println!("note: {:<16} {column} TIMED_OUT {reason}", measured.shown);
            timeouts.insert(
                column.clone(),
                serde_json::json!({"status": "TIMED_OUT", "absent": reason}),
            );
        }
    }
    timeouts
}

/// A counted table's column: its name, its index into a case's variant
/// results where it is one, else its host cell, and whether it is native
/// (repeatability-checked).
type CountColumn = (&'static str, Option<usize>, Option<&'static str>, bool);

const COUNT_COLUMNS: [CountColumn; 9] = [
    ("nts C", Some(0), None, true),
    ("nts LLVM", Some(3), None, true),
    ("nts JVM", Some(4), None, false),
    ("C++", Some(2), None, true),
    ("Java", Some(5), None, false),
    ("node", None, Some("node"), false),
    ("Bun JIT", None, Some("Bun JIT"), false),
    ("Bun AOT", None, Some("Bun AOT"), false),
    ("ScriptC", None, Some("ScriptC"), true),
];

/// The counted table's header: the instrument, the bands it is read
/// against and their cohort, from count-bands.json.
fn print_count_header(root: &Utf8Path, counting: &Counting) -> Result<()> {
    let columns = COUNT_COLUMNS;
    let noise = count_noise::read(root, &columns.map(|(name, _, _, _)| name))?;
    let bands = &noise.values;
    for (name, _, _, native) in columns {
        ensure!(
            !native || bands[name] < 100,
            "count bands: native {name} spread reaches 1%; investigate the cohort before recording it"
        );
    }
    println!(
        "net user instructions per op, counted on CPU {} (outside the measurement pair 4-5), no lock",
        counting.cpu
    );
    println!(
        "count instrument: instruction-calibrated-empty-subtracted-v1; repetitions from instructions; matching empty bracket subtracted"
    );
    println!(
        "noise bands (basis points): {}",
        serde_json::to_string(&bands)?
    );
    println!(
        "band cohort: {} runs of {} at {} (profile {}, CPU {})",
        noise.provenance["runs"],
        noise.provenance["case"].as_str().expect("validated case"),
        noise.provenance["source_commit"]
            .as_str()
            .expect("validated commit"),
        noise.provenance["profile"]
            .as_str()
            .expect("validated profile"),
        noise.provenance["counter_cpu"]
    );
    println!(
        "observed repeat ranges, rounded up: 1 basis point = 0.01%; JIT spread is informational, not a landing verdict"
    );
    println!(
        "native repeat checks: {}",
        columns
            .iter()
            .filter(|(_, _, _, native)| *native)
            .map(|(name, _, _, _)| *name)
            .collect::<Vec<_>>()
            .join(", ")
    );
    let record = root.join(SETTLE_RECORD);
    let recorded = match std::fs::read_to_string(&record) {
        Ok(text) => serde_json::from_str::<serde_json::Value>(&text)
            .with_context(|| format!("reading {record}"))?["rows"]
            .as_array()
            .with_context(|| format!("{record} has no rows"))?
            .len(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
        Err(error) => return Err(error).with_context(|| format!("reading {record}")),
    };
    println!(
        "settle warmups: {recorded} recorded in {SETTLE_RECORD}; this run's in {} (count-settle.ts)",
        settle_store(&counting.out)
    );
    Ok(())
}

/// The committed table of JIT cells' settle warmups (count-settle.ts).
const SETTLE_RECORD: &str = "results/benchmarks/count-settle-warmups.json";

/// Count every selected case and print its row: fixed work per column,
/// counted off the measurement CPUs with no lock and no run record. A
/// counted row keeps the timed row's validity bar — every column must
/// agree on the checksum before any count is printed.
fn count_cases(
    root: &Utf8Path,
    out: &Utf8Path,
    cases: &[Utf8PathBuf],
    counting: &Counting,
    counts: &mut CountsFile,
) -> Result<()> {
    let columns = COUNT_COLUMNS;
    print_count_header(root, counting)?;
    fresh_phases_directory(out)?;
    println!("phase records: {}", counted_phases_path(out, "<row>"));
    let lanes = wanted_lanes();
    if let Some(lanes) = &lanes {
        // A filtered count prints `--` for every column it did not count, and
        // node's `--` is not one of those: node ran, as the checksum oracle.
        println!(
            "lane filter {}: only this compiler's selected columns are counted; \
             node: checksum oracle, uncounted under a lane filter",
            lanes.join(",")
        );
    }
    println!("case\t{}", columns.map(|(name, _, _, _)| name).join("\t"));
    let mut failed: Vec<String> = Vec::new();
    let mut row_failures = std::collections::BTreeMap::new();
    let mut host_timeout_count = 0;
    let build_session = build::Session::new(root)?;
    for case in cases {
        let name = case.file_name().unwrap_or("?");
        if is_launch_case(case) {
            println!("{name}\tlaunch row: timed under the measurement lock, never counted");
            counts.write(&serde_json::json!({"version": 1, "row": name, "status": "launch"}))?;
            continue;
        }
        let mut recorder = build::Recorder::new(&build_session);
        let started = (
            std::time::Instant::now(),
            build::process_cpu()?,
            build::children_cpu()?,
        );
        let computed = run_case(root, case, out, Some(counting), None, &mut recorder);
        let complete = computed
            .as_ref()
            .is_ok_and(|measured| measured.absences.build_failures.is_empty());
        write_counted_phases(out, name, complete, started, recorder)?;
        if let Err(error) = &computed
            && !error.is::<build::NotMeasured>()
        {
            counts.failed(name, error)?;
        }
        let Some(measured) = accept_build(name, computed, &mut row_failures, &mut failed)? else {
            continue;
        };
        measured.note_build_failures(&mut failed);
        let timeouts = note_uncounted_hosts(&measured);
        host_timeout_count += timeouts.len();
        let verified = verify_counted(&measured, lanes.is_some());
        if let Err(error) = &verified {
            counts.failed(name, error)?;
        }
        if accept_result(&measured.shown, verified, &mut failed).is_none() {
            continue;
        }
        let cells = columns.map(|(_, variant, host, _)| count_cell(&measured, variant, host));
        println!("{}\t{}", measured.shown, cells.join("\t").as_str());
        for note in count_notes(&measured, &columns)? {
            println!("{note}");
        }
        counts.counted(name, &measured, timeouts)?;
    }
    if host_timeout_count > 0 {
        println!("host comparator timeouts: {host_timeout_count}");
    }
    require_valid_rows(&failed)?;
    if host_timeout_count > 0 {
        bail!("{host_timeout_count} host comparator count(s) timed out");
    }
    Ok(())
}

/// A counted row's failure in the count instrument itself: the count
/// driver could not run, or answered in a form it does not define, or the
/// uncounted checksum oracle failed. A row whose program refused, failed to
/// build, aborted or disagreed is the measured code's outcome instead.
#[derive(Debug)]
struct CountInstrument;

/// count-driver.ts's exit status when its instrument, not the counted
/// program, failed (`COUNT_INSTRUMENT_EXIT` there).
const COUNT_INSTRUMENT_EXIT: i32 = 3;

impl std::fmt::Display for CountInstrument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("count instrument failed")
    }
}

/// `--counts`: one JSON line per attempted row, written as each row ends,
/// so a reader sees exactly the rows this run reached. Without the option
/// it writes nothing.
struct CountsFile(Option<std::fs::File>);

impl CountsFile {
    fn create(path: Option<&str>) -> Result<Self> {
        path.map(|path| std::fs::File::create(path).with_context(|| format!("creating {path}")))
            .transpose()
            .map(Self)
    }

    fn write(&mut self, row: &serde_json::Value) -> Result<()> {
        use std::io::Write as _;
        if let Some(file) = &mut self.0 {
            let mut line = serde_json::to_vec(row)?;
            line.push(b'\n');
            file.write_all(&line)
                .and_then(|()| file.sync_data())
                .context("writing a structured count row")?;
        }
        Ok(())
    }

    /// A counted row: each column's count with its marks, or why it has none.
    fn counted(
        &mut self,
        row: &str,
        measured: &Measurements,
        host_timeouts: serde_json::Map<String, serde_json::Value>,
    ) -> Result<()> {
        let mut cells = serde_json::Map::new();
        for &(column, at, host, _) in &COUNT_COLUMNS {
            cells.insert(column.to_owned(), counted_cell(measured, at, host)?);
        }
        cells.extend(host_timeouts);
        self.write(&serde_json::json!({
            "version": 1, "row": row, "status": "counted", "cells": cells
        }))
    }

    /// A row that produced no counts, and whether the code or the instrument
    /// stopped it (`CountInstrument`).
    fn failed(&mut self, row: &str, error: &anyhow::Error) -> Result<()> {
        let stage = if error.downcast_ref::<CountInstrument>().is_some() {
            "instrument"
        } else {
            "row"
        };
        self.write(&serde_json::json!({
            "version": 1, "row": row, "status": "failed", "stage": stage,
            "reason": format!("{error:#}")
        }))
    }
}

/// A column's structured count: its net instructions, the repetitions they
/// bracket and the count driver's marks, or why it has none.
fn counted_cell(
    measured: &Measurements,
    at: Option<usize>,
    host: Option<&str>,
) -> Result<serde_json::Value> {
    let host_cell = host.and_then(|host| Some(&measured.hosts.as_ref()?["cells"][host]));
    let counted = match (at, host_cell) {
        (Some(at), _) => measured
            .results
            .get(at)
            .and_then(Option::as_ref)
            .and_then(|cell| cell.instructions.zip(cell.counted_reps)),
        (None, Some(cell)) if cell["status"] == "OK" => cell["instructions"]
            .as_u64()
            .zip(cell["counted_reps"].as_u64()),
        _ => None,
    };
    if let Some((instructions, reps)) = counted
        && reps > 0
    {
        let mut cell = serde_json::json!({"instructions": instructions, "reps": reps});
        if let (Some(cell), serde_json::Value::Object(marks)) = (
            cell.as_object_mut(),
            serde_json::to_value(column_marks(measured, at, host)?)?,
        ) {
            cell.extend(marks);
        }
        return Ok(cell);
    }
    let reason = match (at, host_cell) {
        (Some(at), _) => measured
            .build_failure(at)
            .map(|reason| format!("build failed: {reason}"))
            .or_else(|| {
                measured
                    .absences
                    .outcomes
                    .iter()
                    .find(|(column, _)| column.index() == at)
                    .map(|(_, outcome)| outcome.to_string())
            })
            .or_else(|| (!measured.lowers).then(|| "refused".to_owned())),
        (None, Some(cell)) => cell["status"].as_str().map(|status| {
            cell["reason"]
                .as_str()
                .map_or_else(|| status.to_owned(), |reason| format!("{status}: {reason}"))
        }),
        _ => None,
    }
    .unwrap_or_else(|| "not counted".to_owned());
    Ok(serde_json::json!({"absent": reason}))
}

/// What a counted row cost, by phase, beside its counts: the row's wall
/// clock, this process's CPU (capture, preparation and emission with their
/// checker threads), its waited children's CPU, the build stages and the
/// counted and host runs. Written to `phases/<row>.phases.json` in the build
/// directory, which the header's `phase records:` line names; the table's
/// rows are unchanged.
#[derive(serde::Serialize)]
struct CountedPhases<'a> {
    version: u8,
    row: &'a str,
    computed: bool,
    wall_s: f64,
    process_cpu_s: f64,
    process_basis: &'static str,
    children_cpu_s: f64,
    children_basis: &'static str,
    builds: build::Details,
    observed: Vec<build::Observed>,
}

/// Where a counted row's phase record goes; the header names it.
fn counted_phases_path(out: &Utf8Path, row: &str) -> Utf8PathBuf {
    out.join("phases").join(format!("{row}.phases.json"))
}

/// Each counting run starts its phase records afresh, so the folder holds
/// exactly the rows this run attempted and never an earlier run's.
fn fresh_phases_directory(out: &Utf8Path) -> Result<()> {
    let probe = counted_phases_path(out, "probe");
    let directory = probe.parent().expect("a phase record has a directory");
    match std::fs::remove_dir_all(directory) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(error).with_context(|| format!("clearing {directory}"))?;
        }
        _ => {}
    }
    std::fs::create_dir_all(directory).with_context(|| format!("creating {directory}"))
}

fn write_counted_phases(
    out: &Utf8Path,
    row: &str,
    computed: bool,
    (started, process_before, children_before): (std::time::Instant, f64, f64),
    recorder: build::Recorder<'_>,
) -> Result<()> {
    let wall_s = started.elapsed().as_secs_f64();
    let (process_cpu_s, children_cpu_s) = (
        build::process_cpu()? - process_before,
        build::children_cpu()? - children_before,
    );
    let (builds, observed) = recorder.finish_observed();
    let phases = CountedPhases {
        version: 1,
        row,
        computed,
        wall_s,
        process_cpu_s,
        process_basis: "getrusage-RUSAGE_SELF-delta-v1; every thread",
        children_cpu_s,
        children_basis: build::CHILDREN_BASIS,
        builds,
        observed,
    };
    let path = counted_phases_path(out, row);
    std::fs::write(&path, serde_json::to_vec_pretty(&phases)?)
        .with_context(|| format!("writing {path}"))
}

/// Complete cases in order; the journal retains each validated prefix while
/// the next case runs, including when that case never returns.
fn measure_cases(
    root: &Utf8Path,
    out: &Utf8Path,
    cases: &[Utf8PathBuf],
    metadata: serde_json::Value,
    requested: Vec<String>,
    lanes: Option<Vec<String>>,
    mut journal: Option<results::Journal>,
) -> Result<(Run, Vec<Row>)> {
    let mut rows = Vec::new();
    let mut measured = Vec::new();
    let mut spoiled = Vec::new();
    let mut failed = Vec::new();
    let mut conditions = std::collections::BTreeMap::new();
    let mut builds = std::collections::BTreeMap::new();
    let mut row_failures = std::collections::BTreeMap::new();
    let build_session = build::Session::new(root)?;
    for case in cases {
        let name = case.file_name().unwrap_or("?");
        let failed_before = failed.len();
        let measured_before = measured.len();
        // Before each case rather than once at the start: a program that comes
        // to the reserved core while the suite is halfway through spoils the
        // rows after it and none before, and a note on those rows is worth
        // more than a refusal that throws away forty minutes of correct
        // measurement.
        let early = reserved_core_busy("before this case was measured");
        disturbance_note(name, early.as_deref());
        // A row that fails its checks keeps its measurements: `--render` judges
        // them again, which is the point of saving them.
        let before = results::conditions(root)?;
        let sibling = reserved::read().ok();
        let mut recorder = build::Recorder::new(&build_session);
        let computed = run_case(
            root,
            case,
            out,
            None,
            metadata["sourceCommit"].as_str(),
            &mut recorder,
        );
        builds.insert(name.to_owned(), recorder.finish());
        let late = early.is_none().then(|| sibling_busy(sibling)).flatten();
        disturbance_note(name, late.as_deref());
        if early.is_some() || late.is_some() {
            spoiled.push(name.to_owned());
        }
        match accept_build(name, computed, &mut row_failures, &mut failed)? {
            // A launch row's checks are its cells' own (launch-cell.ts),
            // held when the row is printed and when the run is sealed.
            Some(measurements) if measurements.launch.is_some() => measured.push(measurements),
            Some(measurements) => {
                let assembled = assemble(&measurements, lanes.is_some());
                if let Err(error) = &assembled {
                    row_failures.insert(
                        name.to_owned(),
                        RowFailure {
                            kind: FailureKind::Invalid,
                            reason: format!("{error:#}"),
                        },
                    );
                }
                if let Some(row) = accept_result(&measurements.shown, assembled, &mut failed) {
                    rows.push(row);
                }
                measurements.note_build_failures(&mut failed);
                measured.push(measurements);
            }
            None => {}
        }
        let after = results::conditions(root)?;
        conditions.insert(
            name.to_owned(),
            serde_json::json!({"before":before,"after":after}),
        );
        let observation = measured.get(measured_before);
        if let Some(journal) = &mut journal {
            journal.append(&serde_json::json!({
                "name": name, "measured": observation, "failure": row_failures.get(name),
                "conditions": conditions.get(name), "builds": builds.get(name), "spoiled": early.is_some() || late.is_some(),
                "failed": &failed[failed_before..]
            }))?;
        }
        if let Some(observation) = observation {
            results::print_row(
                root,
                out,
                &metadata,
                observation,
                lanes.as_deref(),
                row_failures.get(name),
                &builds[name],
            )?;
        }
    }

    let run = Run {
        metadata: Some(metadata),
        builds,
        conditions,
        row_failures,
        lanes,
        requested,
        cases: cases
            .iter()
            .filter_map(|case| case.file_name().map(str::to_owned))
            .collect(),
        spoiled: spoiled.clone(),
        failed,
        measured,
    };
    Ok((run, rows))
}

/// Resolve the requested inventory before any compilation or measurement.
fn selected_cases(root: &Utf8Path, requested: &[String]) -> Result<Vec<Utf8PathBuf>> {
    let cases_dir = root.join("benchmarks/cases");

    let mut cases: Vec<Utf8PathBuf> = std::fs::read_dir(&cases_dir)
        .with_context(|| format!("reading {cases_dir}"))?
        .filter_map(|entry| Utf8PathBuf::from_path_buf(entry.ok()?.path()).ok())
        .filter(|path| path.is_dir())
        .collect();
    cases.sort();
    if !requested.is_empty() {
        cases.retain(|case| requested.iter().any(|want| case.file_name() == Some(want)));
    }

    for name in requested {
        if !cases
            .iter()
            .any(|case| case.file_name() == Some(name.as_str()))
        {
            bail!("unknown benchmark case `{name}`");
        }
    }
    Ok(cases)
}

/// Save every attempted row, then let the shared authority publish one immutable run.
fn finish(
    root: &Utf8Path,
    run: &Run,
    rows: &[Row],
    _cases: &[Utf8PathBuf],
    sitting: Option<&str>,
) -> Result<()> {
    let saved = run_file(root);
    std::fs::write(&saved, serde_json::to_string(run)?)
        .with_context(|| format!("writing {saved}"))?;
    if let Some(drift) = refusal_drift(rows, REFUSES_TODAY) {
        eprintln!("note: {drift}");
    }
    let mut args = vec![saved.as_str()];
    if let Some(directory) = sitting {
        args.push(directory);
    }
    println!("{}", results::command(root, "finish", &args)?);
    require_valid_rows(&run.failed)
}

/// The numeric observations needed by the existing cross-column workload checks.
struct Row {
    case: String,
    cpp: Option<f64>,
    outcomes: std::collections::BTreeMap<execution::Column, execution::Outcome>,
    nts: Option<f64>,
    node: f64,
    llvm: Option<f64>,
    jvm: Option<f64>,
    java: Option<f64>,
    bun: Option<f64>,
}

impl Row {
    /// Why node's column measures work nts does not do, where it does.
    fn asymmetry(&self) -> Option<&'static str> {
        let case = self.case.strip_suffix(" (rc)").unwrap_or(&self.case);
        KNOWN_ASYMMETRIC
            .iter()
            .find(|(name, _)| *name == case)
            .map(|(_, why)| *why)
    }
}

/// The prefix `jvm_case` bails with when the *backend* is the reason, which is
/// what tells it apart from every other way that function can fail.
const DECLINED: &str = "the JVM backend declined ";

/// Why the JVM column has no number for a row.
///
/// The distinction is the whole point of the column being honest. A construct
/// this backend refuses is a fact about this compiler; a program the harness
/// cannot *call* is a fact about the harness, and `elementwise` and
/// `optional-chain` compile to class files perfectly well -- their entry points
/// take an array, and the generated driver declares every argument a
/// `volatile double`, so `javac` rejects the driver rather than the program.
///
/// Reporting the second as `refused` was wrong for exactly one afternoon, and
/// it read as eight missing features where there are six deliberate refusals
/// and two harness gaps.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
enum JvmAbsence {
    RuntimeAbort,
    /// The backend declined a construct, by name, at emit time.
    Refused,
    /// Historical absence for promised workloads before the JVM join existed.
    NoDriver,
    /// `NTS_BENCH_LANES` left the lane out, so nothing was asked.
    ///
    /// It rendered as `refused` until 2026-09-29, because a filtered lane
    /// pushes no result and recorded no absence -- and a run with
    /// `NTS_BENCH_LANES=c` then reported six JVM refusals that were six lanes
    /// nobody ran, which a reader took for a row of the backend's gaps.
    NotRun,
}

/// Which memory provider a case runs under: reference counting, always.
///
/// It is what a shipped program uses -- `NoGC` never frees, and is for testing
/// only (the user, 2026-10-22: "I do not think anyone should ship like this")
/// -- and the table is a claim about what ships. Cases used to choose: a
/// `provider` file saying `rc` beside an allocating one, `NoGC` otherwise, with
/// `NTS_BENCH_RC=1` to count everywhere. The rows without it measured a
/// program nobody would run, and the answer for the one that builds a linked
/// list was 12x.
fn provider_for(_case: &Utf8Path) -> hir::Memory {
    hir::Memory::ReferenceCounting
}

/// The runtime translation units every variant of a case links.
///
/// The Unicode tables join them only for a case that converts case or
/// normalizes: linking them always takes `tests/programs/hello` from 81 KB to
/// 162 KB, and a benchmark binary has no more reason to carry them than any
/// other program.
fn runtime_sources(out: &Utf8Path, links: Links) -> Vec<Utf8PathBuf> {
    let mut sources = vec![out.join(nts_codegen_c::RUNTIME_SOURCE_NAME)];
    if links.unicode.case() {
        sources.push(out.join(nts_codegen_c::UNICODE_SOURCE_NAME));
    }
    if links.unicode.normalization() {
        sources.push(out.join(nts_codegen_c::NORMALIZE_SOURCE_NAME));
    }
    if links.json {
        sources.push(out.join(nts_codegen_c::JSON_SOURCE_NAME));
    }
    if links.table_prototype {
        sources.push(out.join(nts_codegen_c::TABLE_PROTOTYPE_SOURCE_NAME));
    }
    sources
}

/// The optional runtime translation units a case's program reaches, each
/// asked of the emitted text once.
#[derive(Clone, Copy, Default)]
struct Links {
    /// The Unicode tables a program's case conversion and normalization read.
    unicode: nts_codegen_c::UnicodeNeeds,
    /// The typed `JSON.parse` scan (`nts_codegen_c::reaches_json`).
    json: bool,
    /// A table inspected with its prototype identity.
    table_prototype: bool,
}

impl Links {
    fn of(text: &str) -> Self {
        Self {
            unicode: nts_codegen_c::UnicodeNeeds::of_text(text),
            json: nts_codegen_c::reaches_json(text),
            table_prototype: nts_codegen_c::reaches_table_prototype(text),
        }
    }
}

/// One case's measurements: a launch row's, or a throughput row's.
fn run_case(
    root: &Utf8Path,
    case: &Utf8Path,
    out: &Utf8Path,
    counting: Option<&Counting>,
    session_commit: Option<&str>,
    builds: &mut build::Recorder<'_>,
) -> Result<Measurements> {
    let name = case.file_name().context("a case needs a name")?;
    if is_launch_case(case) {
        ensure!(
            counting.is_none(),
            "{name} is a launch row: launch rows are timed under the measurement lock, never counted"
        );
        return run_launch_case(root, case, out, name, session_commit, builds);
    }
    run_workload_case(root, case, out, name, counting, builds)
}

fn run_workload_case(
    root: &Utf8Path,
    case: &Utf8Path,
    out: &Utf8Path,
    name: &str,
    counting: Option<&Counting>,
    builds: &mut build::Recorder<'_>,
) -> Result<Measurements> {
    let tsconfig = case_tsconfig(case, out, name)?;

    // A case that allocates per iteration has to say so. Under NoGC it would
    // never free, so a run calibrated to a hundred milliseconds would measure
    // page faults rather than the code -- and the provider is a property of the
    // workload, not of the compiler.
    let provider = provider_for(case);
    if provider == hir::Memory::HostGc {
        bail!("NTS2001: native C/LLVM benchmarks decline HostGc");
    }
    let defines = compile_flags::provider(provider);
    // Every case counts references now, so the row says its name and not
    // `name (rc)`: a suffix every row carried would distinguish nothing.
    let shown = name.to_owned();
    references::validate(case)?;

    let specialized = out.join(format!("{name}.specialized.c"));
    let plain = out.join(format!("{name}.plain.c"));
    let rendered = out.join(format!("{name}.specialized.ll"));
    let mode = counting.map_or(MeasurementMode::Timed, |_| MeasurementMode::Counted);
    let lanes = wanted_lanes();
    let count_scriptc = counting.is_some() && lanes.is_none();
    let selection = Selection::new(lanes, mode);
    let emitted = emit_row(root, case, &tsconfig, provider, selection.as_ref(), builds)?;
    let renderable = emitted.write(&specialized, &plain, &rendered)?;
    let runtime_lanes = RuntimeLanes::of(&emitted);
    let workload = emitted.workload;
    if let Ok(numeric) = workload.numeric() {
        println!("workload: {shown}: {}({})", numeric.callee, numeric.input());
    }
    if let Some(ref name) = emitted.refused {
        eprintln!("{}", refusal_note(&shown, name));
    }
    let lowers = emitted.refused.is_none();

    let emission = Emission {
        renderable,
        initializes: emitted.specialized.text.contains("void module__init(void)"),
        links: Links::of(&emitted.specialized.text),
        runtime_lanes,
        refused: emitted.refused.as_deref(),
    };
    let (results, absences, reference) = variants(
        root,
        case,
        out,
        name,
        defines,
        &specialized,
        &plain,
        &rendered,
        emission,
        emitted.jvm,
        &workload,
        counting,
        selection.as_ref(),
        builds,
    )?;
    let sources = comparator_sources(
        &emitted.source_capture,
        &tsconfig,
        root,
        out,
        name,
        count_scriptc,
    )?;
    let jit = counting.map(|counting| counting.jit(reference));
    let hosts = measure_hosts(
        root,
        case,
        out,
        name,
        &workload,
        &sources,
        jit.as_ref(),
        builds,
    )?;
    let node = results::host_measured(&hosts, "node")?;
    let bun = results::host_measured(&hosts, "Bun JIT")?;
    Ok(Measurements {
        workload: Some(workload),
        source_capture: Some(emitted.source_capture),
        hosts: Some(hosts),
        shown,
        results,
        absences,
        lowers,
        node,
        bun,
        launch: None,
    })
}

/// What this compiler made of one row, every column's program from one
/// capture.
struct Emissions {
    /// The one source-derived call every generated column receives.
    workload: workload::Workload,
    /// The sources the capture read, which identify the workload.
    source_capture: capture::Capture,
    /// The specialized C program. It is emitted for every row, whichever
    /// lanes run, because its text is the row's facts: the entry lowering
    /// refused, the runtime units it links, and whether `module__init` exists.
    specialized: NativeProgram,
    /// The entry point lowering refused, if it refused one.
    refused: Option<String>,
    /// The unspecialized control, when its column runs.
    plain: Option<NativeProgram>,
    /// The LLVM text, when its column runs and the backend rendered it.
    rendered: Option<NativeProgram>,
    /// The class files, or the decline that left the column empty, when the
    /// JVM column runs.
    jvm: Option<Result<JvmProgram>>,
}

struct NativeProgram {
    text: String,
    runtime: nts_codegen_c::Support<'static>,
}

impl Emissions {
    /// Write the native programs to the row's files, and say whether the LLVM
    /// column has a program to build. A column that was not emitted (not
    /// selected, or the row refused) leaves no file behind from an earlier
    /// run, so nothing in the build directory claims to be this run's output.
    fn write(&self, specialized: &Utf8Path, plain: &Utf8Path, rendered: &Utf8Path) -> Result<bool> {
        std::fs::write(specialized, &self.specialized.text)
            .with_context(|| format!("writing {specialized}"))?;
        written_or_absent(
            plain,
            self.plain.as_ref().map(|program| program.text.as_str()),
        )?;
        // The second backend is allowed to fail here and further down. Anything
        // it cannot render leaves its column empty rather than taking the row
        // with it.
        Ok(match &self.rendered {
            Some(program) => std::fs::write(rendered, &program.text).is_ok(),
            None => written_or_absent(rendered, None).map(|()| false)?,
        })
    }
}

/// The line a refused row prints: every column of ours is `--` for one reason.
fn refusal_note(shown: &str, name: &str) -> String {
    format!(
        "note: {shown:<16} this compiler refuses `{name}`, so its four columns \
         are `--`; the references and the engines still ran"
    )
}

/// What the JVM backend made of a row.
struct JvmProgram {
    emitted: nts_codegen_jvm::Emitted,
    /// The program has top-level code, which the driver's static initialiser
    /// runs before anything is timed.
    initializes: bool,
}

/// Capture a row's program once and emit, from that one snapshot, every
/// column the selection runs.
///
/// A prepared program is a function of the snapshot and its backend's
/// options, so each column is `prepare_snapshot` of the same snapshot; a
/// second capture would typecheck the same sources again to produce the same
/// snapshot. The snapshot lives only in this call: taken once for this row,
/// used for this row's preparations, never kept across rows or runs, never
/// keyed or looked up, and dropped on return -- before any child is built or
/// timed. It is the row's input, not a cache of the compiler's work.
fn emit_row(
    root: &Utf8Path,
    case: &Utf8Path,
    tsconfig: &Utf8Path,
    provider: hir::Memory,
    selection: Option<&Selection>,
    builds: &mut build::Recorder<'_>,
) -> Result<Emissions> {
    let (snapshot, workload, source_capture) =
        builds.thread(build::ROW_STAGE, "capture", || {
            let snapshot = capture_snapshot(tsconfig)?;
            let workload = workload::Workload::from_source(&snapshot, &case.join("case.ts"))?;
            let source_capture = capture::Capture::of(&snapshot, root, case)?;
            Ok((snapshot, workload, source_capture))
        })?;
    let entry = &workload.roots;
    let native = |specialize: bool, backend| {
        prepare_snapshot(&snapshot, entry, specialize, provider, backend).map(|program| {
            let text = emit_program(&program, backend == nts_codegen_common::Backend::Llvm);
            let runtime = nts_codegen_c::runtime_source(&program, &text);
            NativeProgram { text, runtime }
        })
    };
    let specialized = builds.thread("nts C", "prepare/emit", || {
        native(true, nts_codegen_common::Backend::C)
    })?;
    // Whether this compiler kept the function the driver calls. When it did not,
    // every lane of *ours* is absent for one reason -- the program was refused --
    // and the references and the engines still measure, so the row is a real row
    // with `--` in four cells rather than a case that vanished. Nothing more of
    // ours is emitted for it: every backend loses the same function.
    let refused = missing_entry(&specialized.text, &driver_entries(entry));
    let wants = |generated| refused.is_none() && runs(selection, variant(generated));
    let plain = wants(Generated::Unspecialized)
        .then(|| {
            builds.thread("nts f64", "prepare/emit", || {
                native(false, nts_codegen_common::Backend::C)
            })
        })
        .transpose()?;
    let rendered = wants(Generated::Llvm)
        .then(|| {
            builds.thread("nts LLVM", "prepare/emit", || {
                native(true, nts_codegen_common::Backend::Llvm)
            })
        })
        .and_then(Result::ok);
    let jvm = wants(Generated::Jvm).then(|| {
        builds.thread("nts JVM", "prepare/emit", || {
            jvm_program(&snapshot, entry, provider)
        })
    });
    drop(snapshot);
    Ok(Emissions {
        workload,
        source_capture,
        specialized,
        refused,
        plain,
        rendered,
        jvm,
    })
}

/// The JVM backend's program for a row, or the decline that empties its
/// column (`DECLINED`).
fn jvm_program(
    snapshot: &nts_semantic_schema::SemanticSnapshot,
    entry: &[String],
    provider: hir::Memory,
) -> Result<JvmProgram> {
    // A case declares `rc` because the *native* lane needs it: `NoGc` never
    // frees, so a run calibrated to a hundred milliseconds of work would
    // measure page faults rather than code. This lane has a tracing collector
    // underneath it and needs no such declaration -- and must not receive one,
    // because a `Retain` reaching a host-collected object would be a second
    // collector inside the platform's, which this backend refuses by name.
    //
    // Inheriting it meant six cases -- `map-and-set`, `pipeline`,
    // `case-convert`, `node-utf8`, `array-mutations`, `array-predicates` --
    // reported `refused` and were never timed here at all. That is not a
    // missing feature; it is the harness asking for a configuration this lane
    // is defined not to have, and then recording the refusal as the
    // compiler's. `NtsMap` had no timing on this backend for that reason.
    //
    // The workload's native allocation budget is independent of this target's
    // host-managed provider. Every native workload choice uses `HostGc` here.
    let provider = match provider {
        hir::Memory::ReferenceCounting | hir::Memory::NoGc | hir::Memory::HostGc => {
            hir::Memory::HostGc
        }
    };
    let program = prepare_snapshot(
        snapshot,
        entry,
        true,
        provider,
        nts_codegen_common::Backend::Jvm,
    )?;
    let mismatches = nts_codegen_common::provider::host_gc_diagnostics(&program, "jvm");
    if !mismatches.is_empty() {
        let messages = mismatches
            .iter()
            .map(|d| format!("{} {}", d.code, d.message))
            .collect::<Vec<_>>();
        bail!("{DECLINED}{}", messages.join("; "));
    }
    let emitted = nts_codegen_jvm::emit(&program);
    if !emitted.is_complete() {
        bail!("{DECLINED}{} function(s)", emitted.diagnostics.len());
    }
    let initializes = program
        .funcs
        .iter()
        .any(|func| func.name == hir::lower::MODULE_INIT);
    Ok(JvmProgram {
        emitted,
        initializes,
    })
}

/// Write a column's emitted program, or remove an earlier run's when this
/// run emitted none.
fn written_or_absent(path: &Utf8Path, text: Option<&str>) -> Result<()> {
    match text {
        Some(text) => std::fs::write(path, text).with_context(|| format!("writing {path}")),
        None => match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(error).with_context(|| format!("removing {path}"))
            }
            _ => Ok(()),
        },
    }
}

/// A launch row: the source capture that identifies its workload, then every
/// column built and timed by `host-columns.ts --launch`, with `nts build` from
/// the `nts` beside this executable making the nts columns.
fn run_launch_case(
    root: &Utf8Path,
    case: &Utf8Path,
    out: &Utf8Path,
    name: &str,
    session_commit: Option<&str>,
    builds: &mut build::Recorder<'_>,
) -> Result<Measurements> {
    let tsconfig = case_tsconfig(case, out, name)?;
    let source_capture = builds.thread("nts C", "capture", || {
        let snapshot = capture_snapshot(&tsconfig)?;
        capture::Capture::of(&snapshot, root, case)
    })?;
    let sources = comparator_sources(&source_capture, &tsconfig, root, out, name, false)?;
    let nts = std::env::current_exe()
        .context("benchmark executable path")?
        .with_file_name("nts");
    let output = std::process::Command::new("node")
        .arg(root.join("tooling/bench/host-columns.ts"))
        .arg("--launch")
        .args([root.as_str(), name, out.as_str()])
        .arg(&nts)
        .arg(
            session_commit
                .context("a launch row is measured in a session, which names its commit")?,
        )
        .arg(&sources.executed)
        .current_dir(root)
        .output()
        .context("running the launch row")?;
    if output.status.code() == Some(2) {
        return Err(
            build::NotMeasured(String::from_utf8_lossy(&output.stderr).into_owned()).into(),
        );
    }
    ensure!(
        output.status.success(),
        "launch instrument failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let launch = String::from_utf8(output.stdout).context("launch row frame is not UTF-8")?;
    serde_json::from_str::<serde_json::Value>(&launch).context("invalid launch row frame")?;
    Ok(Measurements {
        workload: Some(workload::Workload::whole_program()),
        source_capture: Some(source_capture),
        hosts: None,
        shown: name.to_owned(),
        results: std::iter::repeat_with(|| None)
            .take(VARIANTS.len())
            .collect(),
        absences: Absences::default(),
        lowers: true,
        node: None,
        bun: None,
        launch: Some(launch),
    })
}

/// What emitting the case established, before anything is built.
///
/// Threading these as loose arguments tripped `fn_params_excessive_bools`, and
/// the lint is right for a reason beyond counting: `true, false, true, true` at
/// a call site says nothing, and they are all one subject -- what this compiler
/// managed to produce for this case.
///
/// The fourth is the refused entry point **by name rather than as a `bool`**,
/// which `struct_excessive_bools` then asked for and which is the better field
/// anyway: "refused" is a question with an answer, and the answer is which
/// function lowering would not keep.
#[derive(Clone, Copy)]
struct Emission<'a> {
    /// The LLVM backend rendered it.
    renderable: bool,
    /// The program has top-level code, so `module__init` exists to call.
    initializes: bool,
    /// The optional runtime units the program reaches, linked only then.
    links: Links,
    runtime_lanes: RuntimeLanes,
    /// The entry point lowering refused, if it refused one. `Some` takes all
    /// four of this compiler's lanes rather than one: the refusal is in the
    /// middle end, above every backend.
    refused: Option<&'a str>,
}

/// Each native lane's runtime, selected beside its program.
#[derive(Clone, Copy)]
struct RuntimeLanes {
    specialized: nts_codegen_c::Support<'static>,
    plain: Option<nts_codegen_c::Support<'static>>,
    llvm: Option<nts_codegen_c::Support<'static>>,
}

impl RuntimeLanes {
    fn of(emitted: &Emissions) -> Self {
        Self {
            specialized: emitted.specialized.runtime,
            plain: emitted.plain.as_ref().map(|program| program.runtime),
            llvm: emitted.rendered.as_ref().map(|program| program.runtime),
        }
    }

    fn for_lane(self, generated: Generated) -> Option<nts_codegen_c::Support<'static>> {
        match generated {
            Generated::Specialized => Some(self.specialized),
            Generated::Unspecialized => self.plain,
            Generated::Llvm => self.llvm,
            _ => None,
        }
    }
}

/// The runtime sources of one lane, with the shared runtime file replaced
/// by the lane's specialization when it has one.
fn lane_runtime(
    out: &Utf8Path,
    emission: &Emission<'_>,
    generated: Generated,
) -> Result<Vec<Utf8PathBuf>> {
    let mut sources = runtime_sources(out, emission.links);
    if let Some(runtime) = emission.runtime_lanes.for_lane(generated)
        && runtime.name != nts_codegen_c::RUNTIME_SOURCE_NAME
    {
        runtime.write(out.as_std_path())?;
        sources[0] = out.join(runtime.name);
    }
    Ok(sources)
}

/// Every variant of one case, built and measured in the order `VARIANTS` gives.
#[allow(
    clippy::too_many_arguments,
    reason = "the paths a case builds from are computed once by its caller; \
              bundling them into a struct would name a thing that exists for \
              the length of one call"
)]
fn variants(
    root: &Utf8Path,
    case: &Utf8Path,
    out: &Utf8Path,
    name: &str,
    defines: &[&str],
    specialized: &Utf8Path,
    plain: &Utf8Path,
    rendered: &Utf8Path,
    emission: Emission<'_>,
    mut jvm: Option<Result<JvmProgram>>,
    workload: &workload::Workload,
    counting: Option<&Counting>,
    selection: Option<&Selection>,
    builds: &mut build::Recorder<'_>,
) -> Result<(Vec<Option<Measured>>, Absences, Option<Utf8PathBuf>)> {
    let mut results: Vec<Option<Measured>> = Vec::new();
    let mut absences = Absences::default();
    // The row's first counted AOT executable, in column order, which the JIT
    // columns after every AOT column settle against.
    let mut reference = None;
    let driver = native_driver(case, out, name, emission.initializes, workload)?;
    let promised = workload
        .numeric()
        .is_ok_and(|numeric| numeric.answer == workload::Answer::Promised);
    // Only the lanes asked for. `NTS_BENCH_LANES=jvm` compiles no C++, no C and
    // no LLVM, which is most of a run's wall clock: every other lane goes
    // through `clang -flto` per case and the JVM lane goes through `javac`.
    //
    // For iterating on one backend this is the difference between a filtered
    // run that answers in seconds and one that answers in minutes, and the
    // published table is the *unfiltered* run -- `wanted_lanes` returning
    // `None` is the default and changes nothing.
    for variant in VARIANTS {
        if !runs(selection, variant) {
            if matches!(variant.generated, Generated::Jvm) {
                absences.jvm = Some(JvmAbsence::NotRun);
            }
            results.push(None);
            continue;
        }
        // Nothing of ours to build when lowering refused the entry point, and
        // that is all four of our lanes rather than one: the refusal is in the
        // middle end, above every backend, so C, the unspecialised control, LLVM
        // and the JVM lose the same function. `C++` and `Java` are hand-written
        // and unaffected, which is what makes the row still worth having -- it
        // keeps saying what the references and the engines cost.
        if emission.refused.is_some() && variant.label.starts_with("nts") {
            results.push(None);
            continue;
        }
        let binary = variant.binary(out, name);
        // A case may have no hand-written reference. Real-world code taken from
        // somewhere else is the reason: transcribing a WHATWG decoder into C++
        // to have something to divide by is a second implementation to keep
        // correct, and the row is worth having against node and bun without it.
        // The ratio renders `--`, which is what every other absent column does.
        let source = case.join(variant.source);
        if !source.exists() {
            results.push(None);
            continue;
        }
        if absences.missing_corpus(case, variant, builds.awfy().is_some())? {
            results.push(None);
            continue;
        }
        let (libraries, unavailable) =
            reference_libraries(case, out, name, variant.generated, builds)?;
        if let Some(reason) = unavailable {
            absences.cpp = Some(reason);
            results.push(None);
            continue;
        }
        let front = if variant.generated == Generated::None {
            source
        } else {
            driver.clone()
        };
        let cpp = vec![front, root.join("benchmarks/common/main.cpp")];
        let mut c = lane_runtime(out, &emission, variant.generated)?;
        let jit = counting.map(|counting| counting.jit(reference.clone()));
        let jit = jit.as_ref();
        match variant.generated {
            // Not a C++ file linked against a generated object, so it leaves
            // this loop rather than joining the command line below. A refused
            // program has no classes, which empties the column and leaves the
            // row -- the same bargain the LLVM column keeps.
            Generated::Jvm => {
                let program = jvm
                    .take()
                    .context("the JVM column runs, so its program was emitted")?;
                let run = jvm_case(root, case, out, name, program, workload, jit, builds);
                let (measured, absence) = jvm_observed(run, &mut absences.outcomes)?;
                absences.jvm = absence;
                results.push(measured);
                continue;
            }
            Generated::JavaReference => {
                results.push(java_cell(root, case, out, name, jit, builds)?);
                continue;
            }
            Generated::Specialized => c.push(specialized.to_owned()),
            Generated::Unspecialized => c.push(plain.to_owned()),
            Generated::Llvm if emission.renderable => c.push(rendered.to_owned()),
            Generated::Llvm => {
                results.push(None);
                continue;
            }
            Generated::None => {}
        }
        // This compiler's columns of a promised workload run on the libuv
        // host; a reference is hand-written C++ with no loop of ours.
        let host = (promised && variant.generated != Generated::None)
            .then(|| loop_host::loop_host(root, out))
            .transpose()?;
        c.extend(host.iter().flat_map(|host| host.sources.iter().cloned()));
        let request = NativeBuild {
            cpp: &cpp,
            c: &c,
            binary: &binary,
            defines,
            libraries: &libraries,
            support: out,
            host,
            column: variant.column(),
        };
        results.push(native_variant(
            root,
            request,
            variant,
            name,
            counting,
            builds,
            &mut absences,
        )?);
        if let (Some(counting), None, Some(Some(_))) = (counting, &reference, results.last()) {
            reference = Some(counting.reference(name, &binary)?);
        }
    }
    Ok((results, absences, reference))
}

fn native_variant(
    root: &Utf8Path,
    request: NativeBuild<'_>,
    variant: &Variant,
    name: &str,
    counting: Option<&Counting>,
    builds: &mut build::Recorder<'_>,
    absences: &mut Absences,
) -> Result<Option<Measured>> {
    if !absences.built(variant, compile(root, request, builds))? {
        return Ok(None);
    }
    harness_shape::one_window_loop(request.binary)?;
    let run = measure_or_count(
        &mut std::process::Command::new(request.binary),
        counting,
        name,
        (request.column, variant.label),
        builds,
    );
    observe(run, variant.generated, &mut absences.outcomes)
}

/// The JVM column's measurement, and why it has none when it has none.
fn jvm_observed(
    run: Result<Measured>,
    outcomes: &mut std::collections::BTreeMap<execution::Column, execution::Outcome>,
) -> Result<(Option<Measured>, Option<JvmAbsence>)> {
    match observe(run, Generated::Jvm, outcomes) {
        Ok(None) => Ok((None, Some(JvmAbsence::RuntimeAbort))),
        Ok(measured) => Ok((measured, None)),
        Err(error) if error.to_string().starts_with(DECLINED) => {
            Ok((None, Some(JvmAbsence::Refused)))
        }
        Err(error) => Err(error),
    }
}

fn reference_libraries(
    case: &Utf8Path,
    out: &Utf8Path,
    name: &str,
    generated: Generated,
    builds: &mut build::Recorder<'_>,
) -> Result<(reference_link::Libraries, Option<String>)> {
    if generated != Generated::None {
        return Ok((reference_link::Libraries::default(), None));
    }
    let libraries = reference_link::Libraries::read(case)?;
    let unavailable = libraries.probe(&out.join(format!("{name}.reference-link")), builds)?;
    Ok((libraries, unavailable))
}

/// Keep program termination apart from a broken compiler, build or tool.
fn observe(
    result: Result<Measured>,
    generated: Generated,
    outcomes: &mut std::collections::BTreeMap<execution::Column, execution::Outcome>,
) -> Result<Option<Measured>> {
    match result {
        Ok(measured) => Ok(Some(measured)),
        Err(error) => {
            if let (Some(column), Some(outcome)) = (
                execution::Column::from_generated(generated),
                error.downcast_ref::<execution::Outcome>(),
            ) {
                outcomes.insert(column, outcome.clone());
                Ok(None)
            } else {
                Err(error)
            }
        }
    }
}

/// Why the columns that may be missing are, for one row.
#[derive(Default, Serialize, Deserialize)]
struct Absences {
    #[serde(default)]
    outcomes: std::collections::BTreeMap<execution::Column, execution::Outcome>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    build_failures: std::collections::BTreeMap<String, String>,
    jvm: Option<JvmAbsence>,
    #[serde(default)]
    cpp: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    java: Option<String>,
}

impl Absences {
    fn built(&mut self, variant: &Variant, result: Result<()>) -> Result<bool> {
        match result {
            Ok(()) => Ok(true),
            Err(error) if error.is::<build::NotMeasured>() => Err(error),
            Err(error) => {
                self.build_failures
                    .insert(variant.column().to_owned(), format!("{error:#}"));
                Ok(false)
            }
        }
    }
    fn missing_corpus(
        &mut self,
        case: &Utf8Path,
        variant: &Variant,
        available: bool,
    ) -> Result<bool> {
        if matches!(
            variant.generated,
            Generated::None | Generated::JavaReference
        ) && let Some(reason) = references::corpus_absence(case, variant.source, available)?
        {
            if variant.generated == Generated::None {
                self.cpp = Some(reason);
            } else {
                self.java = Some(reason);
            }
            return Ok(true);
        }
        Ok(false)
    }
}

/// The engines, the checksum agreement, and the printed row.
///
/// Split from [`variants`] because they answer different questions: one builds
/// this compiler's output, the other asks what everybody else got and whether
/// the answers match.
/// Every lane in a family compiles the same work, so none may be an order of
/// magnitude from another.
fn work_agrees(row: &Row) -> Result<()> {
    // A reference and a subject that disagree about how much work to do are not
    // comparable, and the checksum cannot say so: every AWFY case answers 1 or
    // 0, and `nbody`'s `verifyResult` returns *true* for one iteration as
    // happily as for 250,000. Before this guard existed that row reported
    // **59.5ns against 7.36ms** for the same work and passed every check.
    //
    // # Why it is per family and not against the row
    //
    // The obvious generalisation -- flag any lane far from the row's median --
    // is wrong, because a large gap between *families* is frequently the point.
    // `exceptions` has Java 153x C++ because `fillInStackTrace` walks the
    // stack; `optional-chain` has node 37x C++ because one is a JIT and the
    // other is a native binary. Those are the findings, not defects.
    //
    // What must agree is work, and work is identical only *within* a family:
    //
    //   references      `ref.cpp` and `ref.java` -- two people, one problem
    //   this compiler   C, LLVM and JVM -- one program, three backends
    //   engines         node and bun -- one file, two engines
    //
    // `nts f64` is deliberately excluded. It is the same program compiled with
    // specialization off, and being much slower is the entire reason the column
    // exists: `closures` is 26x there and that is the measurement.
    //
    // Twenty times is far outside any codegen difference. Java can beat C++ on
    // a row and does; it cannot beat it by an order of magnitude on a numeric
    // kernel, so a gap that size means one of them is doing different work.
    for (family, lanes) in [
        (
            "hand-written references",
            vec![("C++", row.cpp), ("Java", row.java)],
        ),
        (
            "this compiler's backends",
            vec![
                ("nts C", row.nts),
                ("nts LLVM", row.llvm),
                ("nts JVM", row.jvm),
            ],
        ),
        ("engines", vec![("node", Some(row.node)), ("bun", row.bun)]),
    ] {
        // `NaN` marks a lane a filter excluded, not a lane that ran fast.
        let ran: Vec<(&str, f64)> = lanes
            .into_iter()
            .filter_map(|(l, t)| t.filter(|t| t.is_finite()).map(|t| (l, t)))
            .collect();
        let Some((slow, slowest)) = ran.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1)) else {
            continue;
        };
        let Some((fast, fastest)) = ran.iter().copied().min_by(|a, b| a.1.total_cmp(&b.1)) else {
            continue;
        };
        if fastest * 20.0 >= slowest {
            continue;
        }
        if let Some((_, why)) = WIDE_REFERENCE_GAPS
            .iter()
            .find(|(which, _)| *which == row.case)
        {
            eprintln!(
                "note: {} -- {slow} {} against {fast} {} -- {}",
                row.case,
                human(slowest),
                human(fastest),
                why
            );
        } else {
            bail!(
                "on {}, {slow} ran in {} against {} for {} -- both are {family}, \
             so they compile the same work and cannot differ by that much. \
             One of them is doing a different amount of it: check the \
             problem size each states, in `case.ts`'s `seed`, `ref.cpp`'s \
             `volatile`, and `ref.java`'s.",
                row.case,
                human(slowest),
                human(fastest),
                fast
            );
        }
    }
    Ok(())
}

/// The variants a filtered run asks for: `NTS_BENCH_LANES`, read by the
/// measurement it filters. No selection is the unfiltered run, which runs
/// every variant.
///
/// One answer, asked before anything of a row is emitted, built or run, so
/// a lane left out costs nothing: no preparation, no emission, no build.
struct Selection {
    lanes: Vec<String>,
    mode: MeasurementMode,
}

impl Selection {
    fn new(lanes: Option<Vec<String>>, mode: MeasurementMode) -> Option<Self> {
        lanes.map(|lanes| Self { lanes, mode })
    }

    /// Whether this selection runs `variant`.
    ///
    /// A timed lane keeps its reference, because a timed row's ratio needs
    /// both halves (`lane_matches`). A counted lane is this compiler's column
    /// alone: a reference's count is fixed by its hand-written source, so it
    /// cannot move with any change a lane-filtered count is asked to judge,
    /// and building it would spend the run on an answer known in advance.
    fn runs(&self, variant: &Variant) -> bool {
        let reference = matches!(
            variant.generated,
            Generated::None | Generated::JavaReference
        );
        if reference && matches!(self.mode, MeasurementMode::Counted) {
            return false;
        }
        self.lanes
            .iter()
            .any(|want| lane_matches(want, variant.label))
    }
}

/// Whether a row runs `variant`: every variant when nothing is selected.
fn runs(selection: Option<&Selection>, variant: &Variant) -> bool {
    selection.is_none_or(|selection| selection.runs(variant))
}

/// The variant this compiler's emission of kind `generated` is built into.
fn variant(generated: Generated) -> &'static Variant {
    VARIANTS
        .iter()
        .find(|variant| variant.generated == generated)
        .expect("every generated kind is one variant")
}

/// Which lanes to run, from `NTS_BENCH_LANES`, or every one.
///
/// `NTS_BENCH_LANES=jvm` runs the JVM backend, the Java reference and node;
/// under `--count`, the JVM backend and node (`Selection::runs`).
/// Anything filtered out renders `--`, the same as a lane that refused, so a
/// filtered run is never mistaken for a published one -- and `publish`
/// refuses to write the full table from a filtered run for the same reason a
/// filtered *case* list does.
fn wanted_lanes() -> Option<Vec<String>> {
    let raw = std::env::var("NTS_BENCH_LANES").ok()?;
    let lanes: Vec<String> = raw
        .split(',')
        .map(|lane| lane.trim().to_lowercase())
        .filter(|lane| !lane.is_empty())
        .collect();
    (!lanes.is_empty()).then_some(lanes)
}

/// Whether a lane name from `NTS_BENCH_LANES` selects a variant.
///
/// `jvm` selects both `nts (jvm)` and `Java`, because a ratio needs both halves
/// and asking for one without the other is never what anybody means.
fn lane_matches(want: &str, label: &str) -> bool {
    let label = label.to_lowercase();
    match want {
        "jvm" => label.contains("jvm") || label == "java",
        "llvm" => label.contains("llvm"),
        "c" => label == "nts" || label == "c++",
        "f64" => label.contains("f64"),
        // **No fall-through.** `NTS_BENCH_LANES=native` is not a lane -- the C
        // selector is `c` -- and the arm that used to be here read
        // `label.contains(other)`, matched nothing, and produced a full table
        // with every nts column `--` and node's filled. A person read 78.75
        // against 79.42 ms off it and nearly took it as a result.
        //
        // A filter that matches nothing is the same failure as a discovery loop
        // that finds nothing and a comparison that compares nothing: the output
        // is shaped like an answer. `validate_lanes` refuses before any of it
        // runs, so this arm cannot be reached with an unknown name.
        _ => false,
    }
}

/// Every name `NTS_BENCH_LANES` accepts, so an unknown one is refused rather
/// than silently selecting nothing.
const LANES: &[&str] = &["jvm", "llvm", "c", "f64"];

/// Refuse an unknown lane name before a single case is compiled.
fn validate_lanes() -> Result<()> {
    let Some(wanted) = wanted_lanes() else {
        return Ok(());
    };
    let unknown: Vec<&str> = wanted
        .iter()
        .filter(|lane| !LANES.contains(&lane.as_str()))
        .map(String::as_str)
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    bail!(
        "NTS_BENCH_LANES names {} which is not a lane -- the lanes are {}. \
         A name that selects nothing would print a table with every nts column \
         `--` and node's filled, which reads as a result.",
        unknown.join(", "),
        LANES.join(", ")
    )
}

/// One case's measurements, before they become a row: what a run saves
/// (`Run`), so that the table can be rendered again from them without timing
/// anything (`nts-bench --render`).
#[derive(Serialize, Deserialize)]
struct Measurements {
    /// The one source-derived call all generated columns received.
    /// Absent only in saved runs predating this contract.
    #[serde(default)]
    workload: Option<workload::Workload>,
    #[serde(default)]
    source_capture: Option<capture::Capture>,
    #[serde(default)]
    hosts: Option<serde_json::Value>,
    shown: String,
    results: Vec<Option<Measured>>,
    absences: Absences,
    lowers: bool,
    node: Option<Measured>,
    bun: Option<Measured>,
    /// A launch case's whole row, every column timed by the one launch timer
    /// (`host-columns.ts --launch`). Its cells are the row; `results`, `node`
    /// and `bun` stay empty. Kept as the frame's own JSON text: the record
    /// authority derives each cell's spread again from its launches and
    /// compares exactly, and a parse here would round its floats.
    #[serde(default)]
    launch: Option<String>,
}

impl Measurements {
    fn build_failure(&self, at: usize) -> Option<&str> {
        let column = VARIANTS.get(at)?.column();
        self.absences.build_failures.get(column).map(String::as_str)
    }

    fn note_build_failures(&self, failed: &mut Vec<String>) {
        for (column, reason) in &self.absences.build_failures {
            let failure = format!("{}/{} failed to build: {reason}", self.shown, column);
            eprintln!("{failure}");
            failed.push(failure);
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum FailureKind {
    BuildFailed,
    Invalid,
}
#[derive(Serialize, Deserialize)]
struct RowFailure {
    kind: FailureKind,
    reason: String,
}

/// A run, as `target/bench/run.json` keeps it: what was asked, what was
/// measured, and what spoiled it. Rendering it again decides about the full table
/// exactly as the run did, from the same facts.
#[derive(Serialize, Deserialize)]
struct Run {
    #[serde(default)]
    builds: std::collections::BTreeMap<String, build::Details>,
    #[serde(default)]
    metadata: Option<serde_json::Value>,
    #[serde(default)]
    row_failures: std::collections::BTreeMap<String, RowFailure>,
    #[serde(default)]
    conditions: std::collections::BTreeMap<String, serde_json::Value>,
    lanes: Option<Vec<String>>,
    requested: Vec<String>,
    cases: Vec<String>,
    spoiled: Vec<String>,
    /// Build, checksum or work-comparability failures. Kept separately from
    /// measurements spoiled by load, which may still be useful observations.
    #[serde(default)]
    failed: Vec<String>,
    measured: Vec<Measurements>,
}

/// Build failures, including timeouts, stay in the saved row while the next case runs.
fn accept_build<T>(
    name: &str,
    result: Result<T>,
    failures: &mut std::collections::BTreeMap<String, RowFailure>,
    failed: &mut Vec<String>,
) -> Result<Option<T>> {
    let result = match result {
        Err(error) if error.is::<build::NotMeasured>() => return Err(error),
        other => other,
    };
    if let Err(error) = &result {
        failures.insert(
            name.to_owned(),
            RowFailure {
                kind: FailureKind::BuildFailed,
                reason: format!("{error:#}"),
            },
        );
    }
    Ok(accept_result(name, result, failed))
}

/// Keep the other rows and the rejected row's raw measurements, but never let
/// a printed `failed:` line become a successful run (including filtered runs).
fn accept_result<T>(name: &str, result: Result<T>, failed: &mut Vec<String>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            println!("{name:<16} failed: {error:#}");
            let failure = format!("{name}: {error:#}");
            if !failed.contains(&failure) {
                failed.push(failure);
            }
            None
        }
    }
}

fn require_valid_rows(failed: &[String]) -> Result<()> {
    if !failed.is_empty() {
        bail!(
            "{} benchmark case(s) failed: {}",
            failed.len(),
            failed.join("; ")
        );
    }
    Ok(())
}

/// Where a run is saved, beside what it built.
fn run_file(root: &Utf8Path) -> Utf8PathBuf {
    root.join("target/bench/run.json")
}

/// Render the full table from a saved run (`--render [path]`): the rows are
/// assembled again by today's code from the measurements as they were taken,
/// so a change to how a row is judged reaches the table without re-timing it.
fn render(root: &Utf8Path, path: &Utf8Path) -> Result<()> {
    println!("{}", results::command(root, "render", &[path.as_str()])?);
    Ok(())
}

/// The host columns, timed for a counted row's phase record.
#[allow(clippy::too_many_arguments)]
fn measure_hosts(
    root: &Utf8Path,
    case: &Utf8Path,
    out: &Utf8Path,
    name: &str,
    workload: &workload::Workload,
    sources: &ComparatorSources,
    counting: Option<&Counting>,
    builds: &mut build::Recorder<'_>,
) -> Result<serde_json::Value> {
    match counting {
        Some(_) => builds.observe("hosts", "count", || {
            host_columns(root, case, out, name, workload, sources, counting)
        }),
        None => host_columns(root, case, out, name, workload, sources, counting),
    }
}

/// Separate inventories let the counted `ScriptC` arm add its captured repository
/// declarations only when it runs, after Node and Bun used the executable set.
struct ComparatorSources {
    executed: Utf8PathBuf,
    scriptc_declarations: Option<Utf8PathBuf>,
}

/// Write the host staging manifests, as paths below `root`, beside the row's
/// other build files. The timed and filtered rows use the executable set.
fn comparator_sources(
    capture: &capture::Capture,
    tsconfig: &Utf8Path,
    root: &Utf8Path,
    out: &Utf8Path,
    name: &str,
    count_scriptc: bool,
) -> Result<ComparatorSources> {
    let project = tsconfig
        .parent()
        .context("a row's config sits in a directory")?;
    let write = |path: &Utf8Path, sources: Vec<Utf8PathBuf>| -> Result<()> {
        std::fs::write(path, serde_json::to_string(&sources)?)
            .with_context(|| format!("writing {path}"))
    };
    let executed = out.join(format!("{name}.sources.json"));
    write(&executed, capture.executed_sources(project, root)?)?;
    let scriptc_declarations = if count_scriptc {
        let declarations = capture.scriptc_declarations(project, root)?;
        let path = out.join(format!("{name}.scriptc-declarations.json"));
        write(&path, declarations)?;
        Some(path)
    } else {
        None
    };
    Ok(ComparatorSources {
        executed,
        scriptc_declarations,
    })
}

/// The standing engines use one typed loop, verified pins and one input protocol.
fn host_columns(
    root: &Utf8Path,
    case: &Utf8Path,
    out: &Utf8Path,
    name: &str,
    workload: &workload::Workload,
    sources: &ComparatorSources,
    counting: Option<&Counting>,
) -> Result<serde_json::Value> {
    let harness = node_harness(case, out, name, workload)?;
    let input: Vec<_> = workload
        .numeric()
        .ok()
        .map(workload::Numeric::input)
        .into_iter()
        .collect();
    let mut command = std::process::Command::new("node");
    command
        .arg(root.join("tooling/bench/host-columns.ts"))
        .args([
            root.as_str(),
            name,
            harness.as_str(),
            out.as_str(),
            sources.executed.as_str(),
        ]);
    if let Some(declarations) = &sources.scriptc_declarations {
        command.arg("--scriptc-declarations").arg(declarations);
    }
    command.args(input).current_dir(root);
    if let Some(counting) = counting {
        command
            .env("NTS_BENCH_COUNT", "1")
            .env("NTS_BENCH_COUNT_CPU", counting.cpu.to_string())
            .env("NTS_BENCH_COUNT_OUT", counting.out.as_str())
            .env(
                "NTS_BENCH_COUNT_SETTLE_STORE",
                settle_store(&counting.out).as_str(),
            )
            .env(
                "NTS_BENCH_COUNT_COUNTED_AT",
                counting.counted_at.to_string(),
            );
        if let Settling::Jit {
            reference: Some(path),
        } = &counting.settling
        {
            command.env("NTS_BENCH_COUNT_REFERENCE", path.as_str());
        }
    }
    let output = command
        .output()
        .context("running the standing comparators")?;
    if output.status.code() == Some(2) {
        return Err(
            build::NotMeasured(String::from_utf8_lossy(&output.stderr).into_owned()).into(),
        );
    }
    if !output.status.success() {
        let failed = anyhow::anyhow!(
            "host instrument failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        // Counted, node is the uncounted checksum oracle: part of the
        // instrument, never the measured program.
        return Err(match counting {
            Some(_) => failed.context(CountInstrument),
            None => failed,
        });
    }
    serde_json::from_slice(&output.stdout).context("invalid host observation frame")
}

/// A case's row, from its measurements: the checks a row must pass, and the
/// console line. Run after measuring, and again by `--render`. `filtered`
/// is whether `NTS_BENCH_LANES` chose the lanes.
/// Say which cells of a row are not a steady state, beside the row: a cell
/// whose passes disagree past `SPREAD_WORTH_SAYING`, and a JVM cell whose
/// warm-up reached its cap still compiling (`Bench.settle`).
fn note_unsteady_cells(shown: &str, results: &[Option<Measured>]) {
    // A row whose own passes disagree has no single number, and printing one of
    // them as though it were the answer is the failure this table exists to
    // avoid. Said out loud rather than smoothed over; see `SPREAD_WORTH_SAYING`.
    for (label, measured) in [
        ("nts (JVM)", results.get(4)),
        ("Java", results.get(5)),
        ("nts (C)", results.get(1)),
    ] {
        if let Some(Some(measured)) = measured
            && measured.spread >= SPREAD_WORTH_SAYING
        {
            eprintln!(
                "note: {} {} varied {:.2}x across {} runs of the same binary -- \
                 the figure here is the minimum, which may still be reproducible; \
                 take six invocations before reading this as unquotable",
                shown, label, measured.spread, RUNS
            );
        }
        if let Some(Some(measured)) = measured
            && measured.warm_capped
        {
            eprintln!(
                "note: {shown} {label} was still compiling when its warm-up reached the cap -- \
                 warm-capped: the figure may be the JIT's first tier rather than a steady state"
            );
        }
    }
}

#[derive(Clone, Copy)]
enum MeasurementMode {
    Timed,
    Counted,
}

/// A failed build or runtime abort cannot also return a timing.
fn validate_absences(measured: &Measurements) -> Result<()> {
    for (at, result) in measured.results.iter().enumerate() {
        ensure!(
            result.is_none() || measured.build_failure(at).is_none(),
            "{} has both a build failure and a timing",
            VARIANTS[at].column()
        );
    }
    for (column, outcome) in &measured.absences.outcomes {
        outcome.validate()?;
        if measured
            .results
            .get(column.index())
            .and_then(Option::as_ref)
            .is_some()
        {
            bail!("{} has both a runtime abort and a timing", column.key());
        }
    }
    Ok(())
}

/// A lane that must run: our column can be absent three ways, and only one
/// of them is a defect. `NTS_BENCH_LANES` excluded it deliberately, and its
/// cell renders `--`; this compiler refused the program, and `--` is what the
/// README's legend already calls that; or it should have run and did not,
/// which is the bug this `bail!` has always been for and which the other two
/// must not be allowed to look like, because every ratio in the table
/// divides by our column.
fn required(measured: &Measurements, filtered: bool, at: usize) -> Result<Option<f64>> {
    match measured.results.get(at).and_then(Option::as_ref) {
        Some(result) => Ok(Some(result.ns_per_op)),
        None if measured.build_failure(at).is_some() => Ok(None),
        None if filtered => Ok(Some(f64::NAN)),
        None if !measured.lowers
            || VARIANTS
                .get(at)
                .and_then(|variant| execution::Column::from_generated(variant.generated))
                .is_some_and(|column| measured.absences.outcomes.contains_key(&column)) =>
        {
            Ok(None)
        }
        None => bail!("a variant that must run did not"),
    }
}

/// Say why a column of the row is absent, beside it.
fn note_absences(shown: &str, absences: &Absences) {
    if let Some(reason) = &absences.cpp {
        println!("note: {shown:<16} {reason}");
    }
    if let Some(reason) = &absences.java {
        println!("note: {shown:<16} Java: {reason}");
    }
    for (column, outcome) in &absences.outcomes {
        println!("note: {shown:<16} {} {outcome}", column.key());
    }
}

/// A timed case's row: node's timed cell is both every ratio's denominator
/// and the oracle each column agrees with.
fn assemble(measured: &Measurements, filtered: bool) -> Result<Row> {
    let Measurements {
        shown,
        results,
        absences,
        node,
        bun,
        ..
    } = measured;
    let shown = shown.as_str();
    validate_absences(measured)?;
    let node = node
        .as_ref()
        .context("node oracle did not complete; observations retained without a timed verdict")?;
    agreed(results, bun.as_ref(), &node.checksum)?;
    // A column allowed to be missing, for its own reasons.
    let optional = |at: usize| {
        results
            .get(at)
            .and_then(Option::as_ref)
            .map(|it| it.ns_per_op)
    };
    required(measured, filtered, 1)?;
    let row = Row {
        case: shown.to_owned(),
        cpp: optional(2),
        outcomes: absences.outcomes.clone(),
        nts: required(measured, filtered, 0)?,
        node: node.ns_per_op,
        llvm: optional(3),
        jvm: optional(4),
        java: optional(5),
        bun: bun.as_ref().map(|result| result.ns_per_op),
    };
    note_absences(shown, absences);
    note_unsteady_cells(shown, results);
    work_agrees(&row)?;
    if let Some(note) = row.asymmetry() {
        eprintln!("note: {shown}: {note}");
    }
    Ok(row)
}

/// A counted case's checks: every column agrees with node's uncounted
/// oracle run, and the lanes that must run did. A host column's count is
/// informational: one the count driver could not take under load never
/// decides the row. One that counted a different answer from the oracle,
/// which ran the same entry on the same input, means two different programs
/// are being counted, and fails it. `host-columns.ts` has already turned
/// such a count into an INVALID cell, so the host cells are read here
/// directly rather than through the OK cells `host_measured` keeps.
/// Count mode proves equal work through checksums and the captured input
/// contract, so loaded wall times cannot invalidate an instruction count.
fn verify_counted(measured: &Measurements, filtered: bool) -> Result<()> {
    validate_absences(measured)?;
    let hosts = measured
        .hosts
        .as_ref()
        .context("node oracle did not complete: no host observations")?;
    let oracle = results::host_oracle(hosts)?;
    for (column, cell) in hosts["cells"].as_object().into_iter().flatten() {
        let counted = if cell["status"] == "OK" {
            cell["checksum"].as_str()
        } else {
            cell["details"]["counted"]["checksum"].as_str()
        };
        if let Some(counted) = counted
            && counted != oracle
        {
            bail!(
                "{column}'s count computed {counted} but node's uncounted oracle run computed \
                 {oracle} — the benchmark is measuring two different programs"
            );
        }
    }
    agreed(&measured.results, None, oracle)?;
    required(measured, filtered, 1)?;
    required(measured, filtered, 0)?;
    note_absences(&measured.shown, &measured.absences);
    Ok(())
}

/// Every variant must agree about the answer before any of them is allowed to
/// be fast.
///
/// Both backends are in here, so this is where a disagreement between them
/// surfaces -- and it did: the LLVM backend answered 1.3186118021857029e-314
/// where node answered 2668900000, which is that number's bit pattern read as a
/// double. A benchmark that did not compare answers would have reported it as a
/// speedup.
fn agreed(results: &[Option<Measured>], bun: Option<&Measured>, node: &str) -> Result<()> {
    for (label, checksum) in VARIANTS
        .iter()
        .map(|variant| variant.label)
        .zip(results.iter())
        .filter_map(|(label, result)| result.as_ref().map(|it| (label, it.checksum.as_str())))
        .chain(bun.map(|result| ("bun", result.checksum.as_str())))
    {
        if checksum != node {
            bail!(
                "{label} computed {checksum} but node computed {node} — the benchmark \
                 is measuring two different programs"
            );
        }
    }
    Ok(())
}

/// The compiler's own pipeline, not a shell out to the CLI — a benchmark that
/// measured a stale generated file would be worse than no benchmark.
/// Where bun is, if it is anywhere.
///
/// `NTS_BUN` first, then whatever is on `PATH`, then the directory bun's own
/// installer uses -- which is not on a non-interactive `PATH`, so looking only
/// at `PATH` reports "not installed" on a machine where it plainly is.
/// How to compile a case, which is the same answer for all of them.
///
/// A `tsconfig.json` beside a case is still honoured, so one that needs
/// something the shared fixture config does not give can say so. None does
/// today.
///
/// Three used to, for `noUncheckedIndexedAccess`, and the comment in them said
/// it could not move to the shared file without breaking the forty-six cases
/// that did not ask for it. That was asserted and never measured, and it was
/// wrong twice: **all fifty cases typecheck with the flag on**, and the three
/// that carried it typecheck *without* it and produce byte-identical prepared
/// IR. It was doing nothing. So the answer was neither "move it to the shared
/// file" nor "keep three special cases" -- it was that there was no fact there
/// to place.
fn case_tsconfig(case: &Utf8Path, out: &Utf8Path, name: &str) -> Result<Utf8PathBuf> {
    let supplied = case.join("tsconfig.json");
    if supplied.exists() {
        return Ok(supplied);
    }
    let root = case
        .parent()
        .and_then(Utf8Path::parent)
        .and_then(Utf8Path::parent)
        .context("a case sits three levels below the repository root")?;
    let path = out.join(format!("{name}.tsconfig.json"));
    let text = format!(
        "{{\n  \"//\": \"Generated by tooling/bench. The case keeps no config of its own.\",\n  \"extends\": \"{root}/tsconfig.fixtures.json\",\n  \"include\": [\"{case}\"]\n}}\n"
    );
    std::fs::write(&path, text).with_context(|| format!("writing {path}"))?;
    Ok(path)
}

/// The node and bun harness, generated from the same workload.
///
/// Node strips TypeScript types natively, so this imports the case's own
/// `.ts` rather than a hand-maintained JavaScript copy -- there is no second
/// version of the program to drift. Bun runs the identical file.
///
/// Written into `target/` and importing the case by absolute path, so the case
/// directory holds no generated file at all. Node resolves an absolute
/// specifier, which is what makes that possible -- a relative one would have to
/// resolve from where the importer sits.
fn node_harness(
    case: &Utf8Path,
    out: &Utf8Path,
    name: &str,
    workload: &workload::Workload,
) -> Result<Utf8PathBuf> {
    let supplied = case.join("driver.mjs");
    if supplied.exists() {
        return Ok(supplied);
    }
    let numeric = workload.numeric()?;
    let callee = &numeric.callee;
    // A promised workload is timed by the same loop with each call awaited.
    let (timer, wait) = match numeric.answer {
        workload::Answer::Returned => ("measure", ""),
        workload::Answer::Promised => ("measureAsync", "await "),
    };
    let common = case
        .parent()
        .and_then(Utf8Path::parent)
        .context("a case sits two levels below `benchmarks`")?
        .join("common/bench.mjs");
    let path = out.join(format!("{name}.bench.mjs"));
    // Parse the source-declared seed once, then reload its bits through the
    // shared opaque input on every measured call. A loop-invariant argv value
    // alone lets an AOT optimizer hoist a pure workload out of the timed loop.
    let text = format!(
        "// Generated from `case.ts`. Edit that, or add a `driver.mjs` beside it.\n\
         import {{ {timer}, opaqueInput }} from \"{common}\";\n\
         import {{ {callee} }} from \"{case}/case.ts\";\n\n\
         if (process.argv.length !== 3 || process.argv[2].trim() === \"\") {{\n\
             throw new Error(\"benchmark input missing: expected one numeric seed argument\");\n\
         }}\n\
         const seed = Number(process.argv[2]);\n\
         if (!Number.isFinite(seed)) throw new Error(\"benchmark input is not a finite number\");\n\
         {wait}{timer}(() => {callee}(opaqueInput(seed)));\n"
    );
    std::fs::write(&path, &text).with_context(|| format!("writing {path}"))?;
    Ok(path)
}

/// The Java column's cell: the hand-written Java's measurement, or none.
///
/// **`.ok().flatten()` used to be the whole of this**, and it made two
/// different facts print the same character. A case with no `ref.java` has no
/// Java column and should say `--`. A case *with* one that will not build has
/// no Java column either -- and that is a broken instrument, not a missing
/// reference.
///
/// A fresh worktree does not carry `third_party/are-we-fast-yet`, which the
/// eight `awfy-*` references construct their classes from, so a sweep taken in
/// one reports `--` for all eight and reads exactly like the nine `json-*`
/// cases that genuinely have no reference. It cost a whole sweep before I
/// looked.
///
/// So the reason is printed. Rule 6, in the harness that the rule is about: a
/// dash that means "not measured" has to say so.
fn java_cell(
    root: &Utf8Path,
    case: &Utf8Path,
    out: &Utf8Path,
    name: &str,
    counting: Option<&Counting>,
    builds: &mut build::Recorder<'_>,
) -> Result<Option<Measured>> {
    match java_reference(root, case, out, name, counting, builds) {
        Ok(measured) => Ok(measured),
        Err(error) if error.is::<build::Timeout>() || error.is::<build::NotMeasured>() => {
            Err(error)
        }
        Err(error) => {
            println!(
                "note: {:<16} has a ref.java that could not be measured, so its \
                 Java column is `--` for a reason that is not \"no reference\": {}",
                name,
                error.to_string().lines().next().unwrap_or("?"),
            );
            Ok(None)
        }
    }
}

/// The `bench_run` the native harness calls, generated from the workload.
///
/// A case used to write this by hand as `nts.cpp`, forty-nine times, and
/// forty-eight of them were the same eleven lines with a different name and
/// number in them. The one that was not -- `elementwise`, which passes an array
/// and has to build one -- writes a `driver.cpp` instead, which is the same
/// escape hatch `driver.java` already is on the other lane.
///
/// `volatile` is not decoration. A loop-invariant argument lets the optimiser
/// hoist the whole call out of the timed region, and the benchmark then reports
/// an impressive zero.
fn native_driver(
    case: &Utf8Path,
    out: &Utf8Path,
    name: &str,
    initializes: bool,
    workload: &workload::Workload,
) -> Result<Utf8PathBuf> {
    use std::fmt::Write as _;

    let supplied = case.join("driver.cpp");
    if supplied.exists() {
        return Ok(supplied);
    }
    let numeric = workload.numeric()?;
    let callee = &numeric.callee;
    let arguments = [numeric.input()];
    let promised = numeric.answer == workload::Answer::Promised;
    let mut text = String::from(
        "// Generated from `case.ts`. Edit that, or add a `driver.cpp` here.\n\
         #include \"harness.h\"\n\n\
         // The generated program is C, so its symbols are C.\n\
         extern \"C\" {\n",
    );
    let parameters = vec!["double"; arguments.len()].join(", ");
    if promised {
        // `benchmarks/common/settle.c`: the libuv host a standalone program
        // installs, and the join that waits for one call's promise.
        let _ = writeln!(text, "    struct NtsPromise;");
        let _ = writeln!(text, "    NtsPromise *{callee}({parameters});");
        let _ = writeln!(text, "    void nts_bench_host_start(void);");
        let _ = writeln!(text, "    void nts_bench_drain(void);");
        let _ = writeln!(text, "    double nts_bench_settle(NtsPromise *promise);");
    } else {
        let _ = writeln!(text, "    double {callee}({parameters});");
    }
    let _ = writeln!(text, "    void nts_process_start(void);");
    if initializes {
        let _ = writeln!(text, "    void module__init(void);");
    }
    let _ = writeln!(text, "}}\n\ndouble bench_run(void) {{");
    // Module-level state is initialised by `module__init`, and a benchmark that
    // never calls it runs against whatever the loader left in those globals --
    // which for a `const` at module scope is null.
    //
    // The differential has always called it. No benchmark ever did, and for
    // forty-nine cases that was invisible because none of them had module-level
    // state whose initialisation mattered. `symbol-keyed-map` is the first, and
    // it surfaced as a *wrong answer* rather than a crash: its five symbols were
    // all null, so five distinct keys collapsed to one and every lookup hit it.
    //
    // Once, not per call: this is module evaluation, and it is not the workload.
    // So is the process's allocator policy, which a standalone program's `main`
    // sets before anything else and a row has to measure the same way.
    //
    // A promised workload starts the way a standalone program's `main` does:
    // the libuv host before module evaluation, and what evaluation queued
    // drained after it.
    let _ = writeln!(text, "    static int ready = 0;");
    let host = if promised {
        " nts_bench_host_start();"
    } else {
        ""
    };
    let init = match (initializes, promised) {
        (true, true) => " module__init(); nts_bench_drain();",
        (true, false) => " module__init();",
        (false, _) => "",
    };
    let _ = writeln!(
        text,
        "    if (!ready) {{ ready = 1; nts_process_start();{host}{init} }}"
    );
    let mut passed = Vec::new();
    for (at, value) in arguments.iter().enumerate() {
        let _ = writeln!(text, "    volatile double in{at} = {value};");
        passed.push(format!("in{at}"));
    }
    let call = format!("{callee}({})", passed.join(", "));
    if promised {
        let _ = writeln!(text, "    return nts_bench_settle({call});\n}}");
    } else {
        let _ = writeln!(text, "    return {call};\n}}");
    }
    let path = out.join(format!("{name}.driver.cpp"));
    std::fs::write(&path, text).with_context(|| format!("writing {path}"))?;
    Ok(path)
}

/// One case through the JVM backend: classes, the runtime jar, a generated
/// driver, and `java`.
#[allow(
    clippy::too_many_arguments,
    reason = "the paths and choices one case builds from, like variants above"
)]
fn jvm_case(
    root: &Utf8Path,
    case: &Utf8Path,
    out: &Utf8Path,
    name: &str,
    program: Result<JvmProgram>,
    workload: &workload::Workload,
    counting: Option<&Counting>,
    builds: &mut build::Recorder<'_>,
) -> Result<Measured> {
    use std::fmt::Write as _;

    let supplied = case.join("driver.java");
    let numeric = if supplied.exists() {
        None
    } else {
        Some(workload.numeric()?)
    };
    let JvmProgram {
        emitted,
        initializes,
    } = program?;
    let dir = out.join(format!("{name}.jvm"));
    std::fs::create_dir_all(&dir)?;
    for class in &emitted.classes {
        let path = dir.join(class.path());
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, &class.bytes)?;
    }
    let jar = dir.join(nts_codegen_jvm::RUNTIME_JAR_NAME);
    std::fs::write(&jar, nts_codegen_jvm::program_runtime(&emitted).jar)?;

    // A case whose workload cannot be written as one call with one scalar
    // supplies its own driver instead.
    //
    // `workload` reads `export const seed`, which every case has but the ones
    // that pass an array: `elementwise` hands the same buffer to each call and
    // refills it, so
    // there is no expression to synthesise and the state has to be reset between
    // runs or the contents compound and the checksum depends on how many times
    // the harness happened to call it.
    //
    // Verbatim rather than templated. A driver is twenty lines of Java that
    // belongs next to the case it drives, and inventing a substitution language
    // for the two cases that need one would be the larger mistake.
    let Some(numeric) = numeric else {
        let text =
            std::fs::read_to_string(&supplied).with_context(|| format!("reading {supplied}"))?;
        let driver_path = dir.join("Case.java");
        std::fs::write(&driver_path, text)?;
        return run_driver(root, &dir, &jar, &[&driver_path], counting, name, builds);
    };
    // The driver, from the workload the C shim already declares. Every input is
    // a `volatile` field for the reason the C shim makes them `volatile`: a
    // loop-invariant argument lets the JIT hoist the whole call out of the timed
    // loop and report an impressive zero.
    let callee = &numeric.callee;
    let arguments = [numeric.input()];
    let promised = numeric.answer == workload::Answer::Promised;
    let mut driver = String::new();
    if promised {
        driver.push_str("import nts.rt.NtsEnv;\n\n");
    }
    driver.push_str("public final class Case {\n");
    // Top-level code, before anything is timed.
    //
    // The native driver has called `module__init` since the day the defect was
    // found; this one never did, and the two were written apart. A benchmark
    // whose module-level state is never initialised measures a program whose
    // globals are all null, and for most cases that is a *different program*
    // that happens to compute the same answer -- which is why it stood.
    //
    // `symbol-keyed-map` is where it stopped being invisible: five module-level
    // `Symbol()` bindings, all null, so every key compared equal, the map held
    // one entry, and both lookups returned the last value written. 4096 x 8
    // against node's 4096 x 2.5. The harness's cross-lane checksum caught it on
    // the first run where the answer moved.
    //
    // A static initialiser rather than the native lane's `if (!ready)`: class
    // initialisation runs once, before `main`, and outside the measured region
    // entirely.
    if initializes && !promised {
        let _ = writeln!(
            driver,
            "    static {{ nts.gen.Program.{}(); }}",
            nts_codegen_jvm::module_init_method()
        );
    }
    let mut passed = Vec::new();
    for (at, value) in arguments.iter().enumerate() {
        let _ = writeln!(
            driver,
            "    private static volatile double in{at} = {value};"
        );
        passed.push(format!("in{at}"));
    }
    let _ = writeln!(driver, "    public static void main(String[] argv) {{");
    let indent = if promised { "            " } else { "        " };
    if promised {
        // Module evaluation and its checkpoint run on the same lane as work,
        // before the harness takes its checksum or starts a measurement.
        driver.push_str(concat!(
            "        NtsEnv env = NtsEnv.create(NtsEnv.MONOTONIC);\n",
            "        NtsEnv previous = NtsEnv.enterEnv(env);\n",
            "        try {\n",
        ));
        if initializes {
            let _ = writeln!(driver, "{indent}NtsEnv.enter(env);");
            let _ = writeln!(
                driver,
                "{indent}nts.gen.Program.{}();",
                nts_codegen_jvm::module_init_method()
            );
            let _ = writeln!(driver, "{indent}NtsEnv.leave(env);");
        }
    }
    let call = format!(
        "nts.gen.Program.{}({})",
        nts_codegen_jvm::body::method_name(callee),
        passed.join(", ")
    );
    let answer = if promised {
        format!("BenchPromise.settle({call})")
    } else {
        call
    };
    let _ = writeln!(driver, "{indent}Bench.measure(new Bench.Work() {{");
    let _ = writeln!(driver, "{indent}    @Override public double run() {{");
    let _ = writeln!(driver, "{indent}        return {answer};");
    let _ = writeln!(driver, "{indent}    }}\n{indent}}});");
    if promised {
        let _ = writeln!(
            driver,
            "        }} finally {{\n{indent}NtsEnv.leaveEnv(env, previous);\n        }}"
        );
    }
    let _ = writeln!(driver, "    }}\n}}");
    let driver_path = dir.join("Case.java");
    std::fs::write(&driver_path, driver)?;
    let promise_adapter = root.join("benchmarks/common/BenchPromise.java");
    let mut sources: Vec<&Utf8Path> = vec![&driver_path];
    sources.extend(promised.then_some(promise_adapter.as_path()));
    run_driver(root, &dir, &jar, &sources, counting, name, builds)
}

/// Compile a driver against the emitted classes and time it.
///
/// Shared by the generated driver and a case's own, so the two cannot drift
/// apart on the flags -- which would make one row's number mean something
/// slightly different from the rest of the column.
fn run_driver(
    root: &Utf8Path,
    dir: &Utf8Path,
    jar: &Utf8Path,
    driver_sources: &[&Utf8Path],
    counting: Option<&Counting>,
    name: &str,
    builds: &mut build::Recorder<'_>,
) -> Result<Measured> {
    let javac = java_tool("javac");
    let built = builds
        .output(
            "nts JVM",
            "javac driver",
            nts_codegen_jvm::toolchain::command(javac)
                .arg("-cp")
                .arg(format!("{dir}:{jar}"))
                .arg("-d")
                .arg(dir)
                .arg(root.join("benchmarks/common/Bench.java"))
                .args(driver_sources),
        )
        .context("running javac")?;
    if !built.status.success() {
        bail!("javac: {}", String::from_utf8_lossy(&built.stderr));
    }

    let counting = counting
        .map(|counting| counting.on_java(&[("classes", dir)]))
        .transpose()?;
    let counting = counting.as_ref();
    let java = match counting {
        Some(_) => counted_java().context(CountInstrument)?,
        None => java_tool("java"),
    };
    measure_or_count(
        nts_codegen_jvm::toolchain::command(java)
            // Explicit rather than ergonomic: the default collector changes with
            // the host, and a column that changes meaning with the machine is
            // not an instrument. Equal bounds so no resizing happens mid-run.
            .args(["-XX:+UseG1GC", "-Xms512m", "-Xmx512m"])
            .arg("-cp")
            .arg(format!("{dir}:{jar}"))
            .arg("Case"),
        counting,
        name,
        ("nts JVM", "nts (jvm)"),
        builds,
    )
}

/// Are We Fast Yet's own Java, built and measured under the same harness.
///
/// `Ok(None)` for a case with no counterpart, which is every case that is not a
/// port of one of theirs -- a blank cell rather than a failed row.
///
/// The driver mirrors `benchmarks/cases/awfy-*/src/main.ts` exactly: construct the
/// benchmark, call `innerBenchmarkLoop`, return 1 or 0. That is their driver
/// unchanged, and it is what makes the checksum comparable across every column
/// -- a variant that were fast because it computed something else would fail
/// the runner's cross-variant check rather than win.
/// Measure a `ref.java` sitting beside the case.
///
/// The contract mirrors `ref.cpp`'s exactly: the file declares
/// `public final class Ref` with a `public static double benchRun()` that is
/// self-contained -- it declares its own inputs, `volatile` for the reason the
/// C++ one does, so a loop-invariant argument cannot let the JIT hoist the
/// whole call out of the timed loop.
///
/// Compiled with `-nowarn` and run under the same flags and the same warmup as
/// every other JVM column, because a reference measured differently from the
/// thing it is a reference for is not one.
fn handwritten_java(
    root: &Utf8Path,
    case: &Utf8Path,
    out: &Utf8Path,
    name: &str,
    counting: Option<&Counting>,
    builds: &mut build::Recorder<'_>,
) -> Result<Measured> {
    use std::fmt::Write as _;

    let dir = out.join(format!("{name}.javaref"));
    std::fs::create_dir_all(&dir)?;
    // `Ref` *is* the `Bench.Work`, rather than something a `Bench.Work` calls.
    //
    // The wrapper was not free. `awfy-sieve`'s reference measured 4.7us with
    // the workload inline in `run()` and **5.5us behind one extra static call**
    // -- 18%, on a row whose whole body is a sieve over 5000 flags. The call
    // itself is nothing; what it costs is inlining, because AWFY's benchmarks
    // are already three deep before the harness adds a fourth.
    //
    // An 18% tax on the *reference* lane makes this compiler look better, which
    // is the one direction a harness must never be wrong in.
    let mut driver = String::from("public final class Case {\n");
    let _ = writeln!(driver, "    public static void main(String[] argv) {{");
    let _ = writeln!(driver, "        Bench.measure(new Ref());");
    let _ = writeln!(driver, "    }}\n}}");
    let driver_path = dir.join("Case.java");
    std::fs::write(&driver_path, driver)?;

    // Are We Fast Yet's own classes, on the classpath, when the clone is there.
    //
    // This is what `ref.cpp` does with their headers: the eight `awfy-*` cases
    // have a `ref.java` that constructs one of their classes and calls
    // `innerBenchmarkLoop`, and the class stays theirs. It is unconditional
    // rather than per-case because a classpath entry that nothing imports costs
    // nothing, and the alternative is a list of which cases are allowed to see
    // it -- which is the table this replaced.
    let awfy = awfy_classes(out, builds)?;
    let mut classpath = dir.to_string();
    if let Some(ref classes) = awfy {
        classpath = format!("{classes}:{classpath}");
    }
    let mut javac = nts_codegen_jvm::toolchain::command(java_tool("javac"));
    javac.arg("-nowarn");
    if let Some(ref classes) = awfy {
        javac.arg("-cp").arg(classes.as_str());
    }
    let compiled = builds
        .output(
            "Java",
            "javac reference",
            javac
                .arg("-d")
                .arg(dir.as_str())
                .arg(case.join("ref.java").as_str())
                .arg(root.join("benchmarks/common/Bench.java").as_str())
                .arg(driver_path.as_str()),
        )
        .context("running javac over a hand-written Java reference")?;
    if !compiled.status.success() {
        bail!("javac: {}", String::from_utf8_lossy(&compiled.stderr));
    }

    let mut reads = vec![("classes", dir.as_path())];
    if let Some(ref classes) = awfy {
        reads.push(("awfy-classes", classes.as_path()));
    }
    let counting = counting
        .map(|counting| counting.on_java(&reads))
        .transpose()?;
    let counting = counting.as_ref();
    let java = match counting {
        Some(_) => counted_java().context(CountInstrument)?,
        None => java_tool("java"),
    };
    measure_or_count(
        nts_codegen_jvm::toolchain::command(java)
            .args(["-XX:+UseG1GC", "-Xms512m", "-Xmx512m"])
            .arg("-cp")
            .arg(&classpath)
            .arg("Case"),
        counting,
        name,
        ("Java", "Java"),
        builds,
    )
}

/// Are We Fast Yet's Java sources, compiled once and shared by every case.
///
/// `Ok(None)` where the suite is not cloned, which is the same bargain the C++
/// column keeps: the reference is absent and the cell renders `--`, rather than
/// the run failing.
fn awfy_classes(out: &Utf8Path, builds: &mut build::Recorder<'_>) -> Result<Option<Utf8PathBuf>> {
    let Some(corpus) = builds.awfy() else {
        return Ok(None);
    };
    let sources = corpus.join("benchmarks/Java/src");
    if !sources.exists() {
        return Ok(None);
    }
    // Keyed on a marker file rather than on the directory existing, so a build
    // that died halfway is rebuilt rather than reused.
    let built = out.join("awfy-java");
    if built.join(".complete").exists() {
        return Ok(Some(built));
    }
    std::fs::create_dir_all(&built)?;
    let mut listing = Vec::new();
    collect_java(&sources, &mut listing)?;
    let compiled = builds
        .output(
            "Java",
            "javac shared AWFY classes",
            nts_codegen_jvm::toolchain::command(java_tool("javac"))
                .arg("-nowarn")
                .arg("-d")
                .arg(built.as_str())
                .args(listing.iter().map(|path| path.as_str())),
        )
        .context("running javac over the Are We Fast Yet Java sources")?;
    if !compiled.status.success() {
        bail!("javac: {}", String::from_utf8_lossy(&compiled.stderr));
    }
    std::fs::write(built.join(".complete"), b"")?;
    Ok(Some(built))
}

/// The `Java` column for one case: its `ref.java`, or nothing.
///
/// There used to be a second path here. The eight `awfy-*` cases had no
/// `ref.java` and were served instead by a table mapping case name to one of
/// Are We Fast Yet's class names, plus a synthesised driver -- which was
/// `ref.cpp` written in Rust rather than by a person, and it made those eight
/// rows the only ones whose Java reference could not be read beside the case.
/// They have a `ref.java` now and the table is gone.
fn java_reference(
    root: &Utf8Path,
    case: &Utf8Path,
    out: &Utf8Path,
    name: &str,
    counting: Option<&Counting>,
    builds: &mut build::Recorder<'_>,
) -> Result<Option<Measured>> {
    if !case.join("ref.java").exists() {
        return Ok(None);
    }
    handwritten_java(root, case, out, name, counting, builds).map(Some)
}

fn collect_java(dir: &Utf8Path, into: &mut Vec<Utf8PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = Utf8PathBuf::from_path_buf(entry?.path())
            .map_err(|path| anyhow::anyhow!("{} is not utf-8", path.display()))?;
        if path.is_dir() {
            collect_java(&path, into)?;
        } else if path.extension() == Some("java") {
            into.push(path);
        }
    }
    Ok(())
}

/// `JAVA_HOME` if it has the tool, else the bare name for `PATH` to resolve.
///
/// Infallible: a JDK that is absent is reported by the `Command` that fails to
/// start, with the name in it, which is a better message than anything this
/// could construct.
fn java_tool(name: &str) -> Utf8PathBuf {
    if let Ok(home) = std::env::var("JAVA_HOME") {
        let path = Utf8PathBuf::from(home).join("bin").join(name);
        if path.exists() {
            return path;
        }
    }
    Utf8PathBuf::from(name)
}

/// The entry names the native driver actually calls.
///
/// `entry_points` appends `MODULE_INIT` as a *reachability* root -- "module
/// evaluation is a root in the same sense the entry point is" -- and it is
/// neither called by the driver unconditionally nor spelled the same way: the C
/// is `void module__init(void)`, with the `#` mangled to `__`.
///
/// **Handing it to `missing_entry` reported every case in the corpus as
/// refused**, blanking all four of this compiler's columns on a clean sweep,
/// because a definition of `module#init(` exists nowhere. Whether module
/// evaluation was emitted is already `initializes`, and the driver calls it
/// only when it was.
///
/// Caught by watching the first two rows of a full run rather than by any test,
/// which is the finding: the change had been verified on the case that *is*
/// refused and never on one that is not. A detector needs its negative control
/// more than its positive one -- the positive is the case you were thinking
/// about.
fn driver_entries(entry: &[String]) -> Vec<String> {
    entry
        .iter()
        .filter(|name| *name != hir::lower::MODULE_INIT)
        .cloned()
        .collect()
}

/// The entry point the driver calls, if lowering did not keep it.
///
/// **`emit-c` refuses and exits zero.** It renders what it can and reports the
/// rest as diagnostics, so a function lowering dropped leaves a C file that
/// compiles perfectly -- `clang -c` has no opinion about a translation unit with
/// no `work` in it -- and the break surfaces from the *linker*, as `undefined
/// reference to 'work'`, with nothing tying it to the `NTS1001` printed five
/// lines earlier.
///
/// That read as a mysterious build failure for one case and took the README
/// table down with it. Asked here instead, where the answer is "this compiler
/// refuses this program", which the table has a spelling for.
///
/// Looks for the *definition*, not the declaration: the generated C emits
/// `double work(double v0);` at the top of every file that calls it and
/// `double work(double v0) {` only where it has a body. `initializes` above
/// asks the same kind of question the same way.
fn missing_entry(text: &str, entry: &[String]) -> Option<String> {
    entry
        .iter()
        .find(|name| !text.lines().any(|line| defines(line, name)))
        .cloned()
}

/// Whether one line of generated C opens the body of `name`.
///
/// Unindented and ending in `{`, which together separate a definition from both
/// the prototype above it and any block inside another function.
///
/// The name has to be matched on a word boundary rather than after a space: a
/// `string`-returning entry is emitted `NtsString *work(...)`, with no space
/// before it, and a substring test alone would also accept `nts_work(`.
fn defines(line: &str, name: &str) -> bool {
    if !line.ends_with('{') || line.starts_with(char::is_whitespace) {
        return false;
    }
    let needle = format!("{name}(");
    let mut from = 0;
    while let Some(found) = line[from..].find(&needle) {
        let at = from + found;
        let before = line[..at].chars().next_back();
        if !matches!(before, Some(c) if c.is_alphanumeric() || c == '_') {
            return true;
        }
        from = at + 1;
    }
    false
}

fn emit_program(program: &hir::Program, llvm: bool) -> String {
    if llvm {
        let platform = nts_codegen_llvm::Platform::SYSV_X86_64
            .for_cpu(NativeCpu::for_target(std::env::consts::ARCH, false));
        let emitted = nts_codegen_llvm::emit(program, platform);
        // Silent by default: the second backend refuses whole categories of
        // program and says so once per function, and twenty cases' worth of
        // that would bury the table printed above it. `NTS_DECLINES=1` asks,
        // because a refusal nothing prints is how a *regression* looks exactly
        // like a feature that was never built.
        if std::env::var_os("NTS_DECLINES").is_some() {
            for diagnostic in &emitted.diagnostics {
                eprintln!("  declined: {} {}", diagnostic.code, diagnostic.message);
            }
        }
        return emitted.text;
    }
    let emitted = nts_codegen_c::emit(program, nts_core::hir::native::NativeAbi::LP64);
    for diagnostic in &emitted.diagnostics {
        eprintln!("  {} {}", diagnostic.code, diagnostic.message);
    }
    emitted.writer.text().to_owned()
}

/// The program one backend's column measures, prepared from the row's one
/// snapshot (`emit_row`) as that backend's driver prepares it: the provider,
/// and whether its tables answer a key's entry (`Backend::table_entries`),
/// since this links the compiler directly and a choice the CLI makes and this
/// did not would be measured as nobody's.
fn prepare_snapshot(
    snapshot: &nts_semantic_schema::SemanticSnapshot,
    entry: &[String],
    specialize: bool,
    provider: hir::Memory,
    backend: nts_codegen_common::Backend,
) -> Result<hir::Program> {
    // A benchmark is an *executable* whose entry point is `work`, and an
    // executable's exports are not roots: nothing outside the program can call
    // them, because there is no outside.
    //
    // The default is the library answer, which is right when the product is
    // unknown and wrong here in a way that matters. A class exported so that
    // `main.ts` can import it made every one of its methods a root, and a root
    // is a wall: its parameters are as wide as their declared types, because
    // the next caller is a linker away. `Sieve#sieve(flags, size)` had `size`
    // unbounded and every index in it a double, for a program whose only caller
    // passes 5000.
    //
    // It is the same information the other columns have. clang sees the whole
    // program under LTO with `bench_run` as its entry; V8 sees the module and
    // specializes on the types it observes.
    let prepared = match hir::prepare_with(
        snapshot,
        &hir::Options {
            backend,
            entry_unwind: hir::EntryUnwind::Terminal,
            specialize_numbers: specialize,
            provider,
            roots: hir::reachable::Roots::Entry(entry),
            // Empty, which is what a project with only `include` has and what
            // this harness synthesises for every case. It is also what this
            // call passed before the field existed, so the columns keep
            // measuring the program they measured yesterday.
            foreign: &hir::runtime::ForeignTable::default(),
            entry_files: &[],
            // A benchmark is a standalone program on libuv's loop, which no
            // callback returns to.
            callbacks_checkpoint: false,
            targets: nts_core::hir::native::Targets::only(hir::HOST),
            // The language's: a benchmark builds what a program builds.
            string_limit: hir::string_limit::StringLimit::default(),

            // What the backend provides, for a `typeof` of an intrinsic
            // (`hir::features`): C's and LLVM's runtime header, each other
            // backend's own table.
            provided: hir::features::Provided::By(match backend {
                nts_codegen_common::Backend::C | nts_codegen_common::Backend::Llvm => {
                    nts_codegen_llvm::provides
                }
                nts_codegen_common::Backend::Jvm => nts_codegen_jvm::provides,
            }),
        },
    ) {
        Ok(prepared) => prepared,
        Err(unprepared) => bail!("{}", unprepared.render(&snapshot.sources)),
    };
    for diagnostic in &prepared.diagnostics {
        eprintln!("  {} {}", diagnostic.code, diagnostic.message);
    }
    Ok(prepared.program)
}

/// Build one variant.
///
/// Two languages in one binary: the harness and the hand-written reference are
/// C++, the generated program and the runtime are C. They are compiled
/// separately rather than by letting one driver guess from file extensions,
/// because a `-std=` that applies to the wrong language is the kind of thing
/// that works until it silently does not.
///
/// Everything is built with `-flto`, for fairness rather than for speed. A
/// reference defines its workload and `bench_run` in one translation unit, so
/// without LTO clang inlines one into the other; the nts workload is necessarily
/// in a separate unit and could not be. That gap would show up as a codegen
/// defect that does not exist.
#[derive(Clone, Copy)]
struct NativeBuild<'a> {
    cpp: &'a [Utf8PathBuf],
    c: &'a [Utf8PathBuf],
    binary: &'a Utf8Path,
    defines: &'a [&'a str],
    libraries: &'a reference_link::Libraries,
    /// The run's build directory, where the generated support headers
    /// (`nts_runtime.h`, `nts_uv_host.h`) were written: a checkout source
    /// such as `benchmarks/common/settle.c` finds them only through this.
    support: &'a Utf8Path,
    /// The libuv host and its library, for a promised workload's columns.
    host: Option<&'a loop_host::LoopHost>,
    column: &'a str,
}

/// Every benchmark translation unit starts with the shipped optimization and
/// CPU flags, followed by the benchmark warning policy.
fn native_compile_command(driver: &str, cpu: NativeCpu) -> std::process::Command {
    let mut command = std::process::Command::new(driver);
    command
        .args(compile_flags::OPTIMIZE)
        .args(compile_flags::LTO)
        .args(cpu.isa)
        .args(cpu.compile_loops)
        .args(compile_flags::warnings());
    command
}

fn native_link_command(cpu: NativeCpu) -> std::process::Command {
    let mut command = native_compile_command("clang++", cpu);
    command.args(cpu.link_loops);
    command
}

fn compile(
    root: &Utf8Path,
    request: NativeBuild<'_>,
    builds: &mut build::Recorder<'_>,
) -> Result<()> {
    let NativeBuild {
        cpp,
        c,
        binary,
        defines,
        libraries,
        support,
        host,
        column,
    } = request;
    // What a shipped program is built with (`compile_flags::OPTIMIZE` and
    // `LTO`), for nts's code and the C++ reference alike: the same compiler and
    // the same flags on both sides of the ratio, and the same as `nts build`.
    // And the CPU a host build is for, as `nts build` takes it: on x86-64,
    // `X86_64_V3` and its loop alignment, `X86_64_LOOPS` (at the link,
    // `X86_64_LOOPS_AT_LINK`). And the warning policy the gate holds emitted
    // C to (`compile_flags::warnings`), on every unit.
    let cpu = NativeCpu::for_target(std::env::consts::ARCH, false);
    let mut includes = vec![
        "-I".to_owned(),
        root.join("benchmarks/common").to_string(),
        "-I".to_owned(),
        support.to_string(),
    ];
    // Are We Fast Yet's own C++ port, where it has been cloned. As a *system*
    // include: it is somebody else's source, so its warnings are not ours to
    // fix and `-Werror` should not stop on them.
    if let Some(corpus) = builds.awfy() {
        let awfy = corpus.join("benchmarks/C++/src");
        if awfy.is_dir() {
            includes.push("-isystem".to_owned());
            includes.push(awfy.to_string());
        }
    }
    if let Some(host) = host {
        includes.extend(host.include_flags.iter().cloned());
    }

    let mut objects = Vec::new();
    // Three languages now, not two. A `.ll` is handed to the same clang with
    // `-x ir`, because the file extension is not what clang reads: without it
    // the driver would take a textual module for C and fail on its first line.
    // `-w` because `-Werror` is for source we wrote by hand -- a module the
    // backend rendered has no warnings to fix, and clang emits one about the
    // target triple for every `-x ir` input.
    let (ll, c): (Vec<_>, Vec<_>) = c.iter().cloned().partition(|s| s.extension() == Some("ll"));
    for (driver, extra, sources) in [
        ("clang++", vec!["-std=c++20"], cpp.to_vec()),
        ("clang", vec!["-std=c11"], c),
        ("clang", vec!["-x", "ir", "-w"], ll),
    ] {
        for source in &sources {
            let object = binary.with_extension(format!(
                "{}.o",
                source.file_name().unwrap_or("unit").replace('.', "_")
            ));
            let output = builds
                .output(
                    column,
                    &format!("{driver} compile {}", source.file_name().unwrap_or("unit")),
                    native_compile_command(driver, cpu)
                        .args(&extra)
                        .args(references::warning_flags(source)?)
                        .args(defines)
                        .args(&includes)
                        .arg("-c")
                        .arg(source)
                        .arg("-o")
                        .arg(&object),
                )
                .with_context(|| format!("running {driver}"))?;
            if !output.status.success() {
                bail!("{driver}: {}", String::from_utf8_lossy(&output.stderr));
            }
            if !output.stderr.is_empty() {
                eprint!("{}", String::from_utf8_lossy(&output.stderr));
            }
            objects.push(object);
        }
    }

    let link = builds
        .link_output(
            column,
            "ThinLTO link",
            native_link_command(cpu)
                .args(&objects)
                .arg("-o")
                .arg(binary)
                .arg("-lm")
                .args(libraries.flags())
                .args(host.into_iter().flat_map(|host| host.link_flags.iter())),
        )
        .context("linking")?;
    if !link.status.success() {
        bail!("link: {}", String::from_utf8_lossy(&link.stderr));
    }
    Ok(())
}

/// How many processes each variant is run in, best taken.
///
/// A best-of-five *inside* one process is not enough for a JIT. Measured over
/// five processes, node spread 18% and bun 26% on the same case -- and a single
/// low outlier from bun was enough to make it look 18% faster than nts on a
/// benchmark where the two are level. Native code varies far less, but it is
/// measured the same way so that no column gets an advantage the others do not.
///
/// Nearly free: compiling a case costs seconds and running it costs
/// milliseconds, so the extra passes are lost in the build.
/// **Five, because the paragraph above measured five and the constant said
/// three.** The reason and the number had drifted apart, and the drift is
/// visible in the table: `dispatch` reported 1.06, 1.24, 0.72, 1.06 and 1.05 on
/// five consecutive locked runs of the same binary. It is bimodal -- a fast
/// shape the JIT reaches about one set in five -- and a best-of-three finds it
/// that seldom, so the published ratio was a coin flip between 0.72x and 1.24x.
///
/// `checksum` reported 1.00x five times out of five in the same window, so this
/// is not ambient noise on the machine; it is which shape the JIT settles into,
/// and a "best of" estimator answers that correctly only if it looks often
/// enough to see the good one.
const RUNS: usize = 5;

/// The CPUs a timed run is allowed on, or `None` to leave it to the scheduler.
///
/// # Two arms of one comparison, measured on different hardware
///
/// This machine is an i9-14900K: eight P-cores at 5700-6000MHz and sixteen
/// E-cores at 4400. Nothing here pinned, so every row was two processes the
/// scheduler could put on either kind, and `in-narrowing` measured **1362ns
/// free, 1340 pinned to P, and 2474 pinned to E** -- the same binary, 1.8x
/// apart, which is more than the 1.295 clock ratio because the IPC differs too.
///
/// A ratio survives that only when both arms happen to land the same way. When
/// they do not, the row is wrong by up to 1.8x in whichever direction it fell,
/// and `nts-bench` reports it with a variance note rather than a reason:
/// `dispatch` varied **1.93x across five runs of one binary**, `objects` 1.17x
/// and 1.22x, `awfy-bounce` 1.41x. Those rows have been unquotable and this is
/// why.
///
/// `perf stat` is what gave it away, by answering with a `cpu_core` line and a
/// `cpu_atom` line for every event.
///
/// # Why P-cores and not "the same core either way"
///
/// Pinning both arms to E-cores would also make the ratio meaningful, and would
/// measure a machine nobody ships on. The P-cores are what a benchmark is
/// about. The measurement wrapper explicitly selects CPU 4 with sibling 5
/// idle; a default used outside it must also respect its caller's affinity.
///
/// A default is intersected with the caller's allowed set: `taskset` can
/// otherwise widen back onto the physical core reserved from a gate.
/// `NTS_BENCH_CPUS` explicitly overrides the set; `off` disables pinning.
fn timed_cpus() -> Result<Option<String>> {
    match std::env::var("NTS_BENCH_CPUS") {
        Ok(value) if value == "off" => return Ok(None),
        Ok(value) if !value.is_empty() => return Ok(Some(value)),
        _ => {}
    }
    // A machine that is not hybrid needs no pinning: every core is the same
    // core, which is the assumption the rest of this harness was written under.
    performance_cpus()
        .map(|cpus| inherited_timed_cpus(&cpus))
        .transpose()
}

/// The performance cores as the kernel names them on a hybrid part. A machine
/// that is not hybrid has no such file.
fn performance_cpus() -> Option<String> {
    let cpus = std::fs::read_to_string("/sys/devices/cpu_core/cpus").ok()?;
    Some(cpus.trim().to_owned())
}

/// The CPUs this process inherited, as the kernel lists them.
fn inherited_cpus() -> Result<String> {
    let status =
        std::fs::read_to_string("/proc/self/status").context("reading the inherited CPU set")?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("Cpus_allowed_list:"))
        .map(|allowed| allowed.trim().to_owned())
        .context("/proc/self/status names no inherited CPU set")
}

/// A kernel CPU list (`0-3,6`) as its CPUs.
fn cpu_list(value: &str) -> Result<std::collections::BTreeSet<u32>> {
    let mut cpus = std::collections::BTreeSet::new();
    for part in value.split(',') {
        let (first, last) = part.split_once('-').unwrap_or((part, part));
        let first: u32 = first.parse().context("invalid CPU list")?;
        let last: u32 = last.parse().context("invalid CPU list")?;
        if last < first || last > 1_048_575 {
            bail!("invalid CPU range: {part}");
        }
        cpus.extend(first..=last);
    }
    Ok(cpus)
}

/// The preferred CPUs this process may use, by the mask it inherited.
fn inherited_timed_cpus(preferred: &str) -> Result<String> {
    default_timed_cpus(preferred, &inherited_cpus()?)
}

fn default_timed_cpus(preferred: &str, inherited: &str) -> Result<String> {
    let preferred_set = cpu_list(preferred)?;
    let inherited_set = cpu_list(inherited)?;
    let cpus: Vec<_> = preferred_set
        .intersection(&inherited_set)
        .map(u32::to_string)
        .collect();
    if cpus.is_empty() {
        bail!(
            "default CPUs {preferred} have no intersection with inherited CPUs {inherited}; use NTS_BENCH_CPUS for an explicit measurement affinity"
        );
    }
    Ok(cpus.join(","))
}

/// The same command, confined to `cpus`.
///
/// Rebuilt rather than mutated because `Command` has no way to prepend a
/// program. Everything the caller set has to be carried over by hand, and the
/// environment is the part that would fail silently -- `NTS_CHECKERS` and the
/// provider variables all arrive that way.
fn confine(command: &std::process::Command, cpus: &str) -> std::process::Command {
    let mut pinned = std::process::Command::new("taskset");
    pinned.arg("-c").arg(cpus).arg(command.get_program());
    pinned.args(command.get_args());
    for (key, value) in command.get_envs() {
        match value {
            Some(value) => {
                pinned.env(key, value);
            }
            None => {
                pinned.env_remove(key);
            }
        }
    }
    if let Some(dir) = command.get_current_dir() {
        pinned.current_dir(dir);
    }
    pinned
}

fn measure(command: &mut std::process::Command) -> Result<Measured> {
    let confined = timed_cpus()?.map(|cpus| confine(command, &cpus));
    let mut owned;
    let command: &mut std::process::Command = match confined {
        Some(pinned) => {
            owned = pinned;
            &mut owned
        }
        None => command,
    };
    let mut best: Option<Measured> = None;
    let mut worst = f64::MIN;
    for _ in 0..RUNS {
        let attempt = measure_once(command)?;
        worst = worst.max(attempt.ns_per_op);
        if best
            .as_ref()
            .is_none_or(|held| attempt.ns_per_op < held.ns_per_op)
        {
            best = Some(attempt);
        }
    }
    let mut best = best.context("a benchmark produced no measurement")?;
    best.spread = if best.ns_per_op > 0.0 {
        worst / best.ns_per_op
    } else {
        1.0
    };
    Ok(best)
}

/// How `--count` reaches a column: the CPU it pins to (never a measurement
/// CPU, and no measurement lock is taken) and where each counted run's
/// perf FIFOs and CSV live, under the bench build directory.
#[derive(Clone)]
struct Counting {
    cpu: u32,
    out: Utf8PathBuf,
    driver: Utf8PathBuf,
    settling: Settling,
    /// The checkout, abstracted from a JIT column's identity (count-settle.ts).
    root: Utf8PathBuf,
    /// What a JIT column's counted process reads beyond its program, by
    /// name: each is hashed into its identity (count-settle.ts, `SettleSpec`).
    reads: Vec<(String, Utf8PathBuf)>,
    /// The commit this count is of, or why it has none (results.rs
    /// `counted_at`): each settle point it confirms keeps it, and only a
    /// point with a commit is recorded (count-settle.ts `--record`).
    counted_at: serde_json::Value,
}

/// How the count driver accepts a column once its count resolves
/// (count-driver.ts `Settling`): an AOT column on resolution alone, a JIT
/// column once its two work windows drift as the row's AOT executable's do
/// at the same warmup and repetitions, which the driver counts from the
/// reference this names (`Counting::reference`).
#[derive(Clone, Debug, PartialEq)]
enum Settling {
    Aot,
    Jit { reference: Option<Utf8PathBuf> },
}

impl Settling {
    /// The driver's command-line word.
    fn word(&self) -> String {
        match self {
            Settling::Aot => "aot".to_owned(),
            Settling::Jit { reference: None } => "jit".to_owned(),
            Settling::Jit {
                reference: Some(path),
            } => format!("jit={path}"),
        }
    }
}

/// The folder of a counting run's settle points (count-settle.ts), under its
/// build directory, beside its count folders.
fn settle_store(out: &Utf8Path) -> Utf8PathBuf {
    out.join("count-settle")
}

/// The JDK a JVM column counts on: the `java.home` its `java` reports (a
/// `java` on PATH may be a version manager's shim). Asked once a run.
fn jdk_home() -> Result<Utf8PathBuf> {
    static HOME: std::sync::OnceLock<Result<Utf8PathBuf, String>> = std::sync::OnceLock::new();
    HOME.get_or_init(|| java_home().map_err(|error| format!("{error:#}")))
        .clone()
        .map_err(anyhow::Error::msg)
}

/// The launcher a counted JVM column runs: its JDK's own `bin/java`, the ELF
/// its identity hashes as its program, never a shim, whose bytes say nothing
/// of the JDK it chooses and which could choose another from the counted
/// process's directory.
fn counted_java() -> Result<Utf8PathBuf> {
    let launcher = jdk_home()?.join("bin").join("java");
    ensure!(launcher.is_file(), "the JDK has no launcher at {launcher}");
    Ok(launcher)
}

/// What a JVM column's counted process reads of its JDK beyond its launcher:
/// the build's release record and its whole `lib` directory, which holds the
/// VM, the class library image, the class-data archive and every native
/// library the VM loads.
fn jdk_reads() -> Result<Vec<(String, Utf8PathBuf)>> {
    let home = jdk_home()?;
    let release = home.join("release");
    ensure!(release.is_file(), "the JDK at {home} has no release record");
    let lib = home.join("lib");
    ensure!(lib.is_dir(), "the JDK at {home} has no lib directory");
    Ok(vec![
        ("jdk-release".to_owned(), release),
        ("jdk-lib".to_owned(), lib),
    ])
}

/// The variables the `java` launcher and the JVM read options from: a
/// `-Djava.home=` in any of them makes `java` report a JDK other than the
/// one it is (`java_home_of`).
const JVM_OPTION_VARIABLES: [&str; 3] = ["JDK_JAVA_OPTIONS", "JAVA_TOOL_OPTIONS", "_JAVA_OPTIONS"];

/// The `java.home` of the `java` a JVM column runs.
fn java_home() -> Result<Utf8PathBuf> {
    java_home_of(&java_tool("java"), std::env::vars_os())
}

/// The `java.home` `java` reports when launched from `environment` less its
/// JVM option variables, so that only `java` itself says which JDK it is.
fn java_home_of(
    java: &Utf8Path,
    environment: impl IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
) -> Result<Utf8PathBuf> {
    let output = nts_codegen_jvm::toolchain::command(java)
        .env_clear()
        .envs(environment.into_iter().filter(|(name, _)| {
            !JVM_OPTION_VARIABLES
                .iter()
                .any(|option| name.as_os_str() == *option)
        }))
        .args(["-XshowSettings:properties", "-version"])
        .output()
        .context("asking java for its java.home")?;
    ensure!(
        output.status.success(),
        "java -XshowSettings:properties failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8_lossy(&output.stderr);
    let home = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("java.home = "))
        .context("java reported no java.home")?;
    Ok(Utf8PathBuf::from(home.trim()))
}

impl Counting {
    /// The same counting for a JVM column whose counted process also reads
    /// `reads` (its class directories) and its JDK (`jdk_reads`).
    fn on_java(&self, reads: &[(&str, &Utf8Path)]) -> Result<Counting> {
        let mut counting = self.clone();
        counting.reads = jdk_reads().context(CountInstrument)?;
        counting.reads.extend(
            reads
                .iter()
                .map(|(name, path)| ((*name).to_owned(), path.to_path_buf())),
        );
        Ok(counting)
    }

    /// A JIT column's identity declaration for the count driver
    /// (count-settle.ts `SettleSpec`): its row and column, what it reads, and
    /// the checkout and build directory, which are abstracted.
    fn settle_spec(&self, row: &str, column: &str) -> serde_json::Value {
        let files: serde_json::Map<String, serde_json::Value> = self
            .reads
            .iter()
            .map(|(name, path)| (name.clone(), serde_json::Value::from(path.as_str())))
            .collect();
        serde_json::json!({
            "store": settle_store(&self.out),
            "row": row,
            "column": column,
            "files": files,
            "paths": {"root": self.root, "out": self.out},
            "counted_at": self.counted_at,
        })
    }

    /// The same counting for a JIT column, held to its row's AOT reference.
    fn jit(&self, reference: Option<Utf8PathBuf>) -> Counting {
        Counting {
            settling: Settling::Jit { reference },
            ..self.clone()
        }
    }

    /// Name a counted AOT executable as its row's reference: the program the
    /// driver runs at a JIT column's own warmup and repetitions, from where
    /// this count ran it, to learn how the row's work drifts between two
    /// windows there. Its folder also keeps each such count, once a size.
    fn reference(&self, name: &str, binary: &Utf8Path) -> Result<Utf8PathBuf> {
        let folder = self.out.join(format!("count/{name}-reference"));
        match std::fs::remove_dir_all(&folder) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(error).with_context(|| format!("removing {folder}"));
            }
            _ => {}
        }
        std::fs::create_dir_all(&folder).with_context(|| format!("creating {folder}"))?;
        let path = folder.join("reference.json");
        let reference = serde_json::json!({
            "program": binary.canonicalize_utf8()?,
            "args": [],
            "cwd": Utf8PathBuf::try_from(std::env::current_dir()?)?,
        });
        std::fs::write(&path, reference.to_string()).with_context(|| format!("writing {path}"))?;
        Ok(path)
    }
}

/// The one JSON line a driver in a counting mode prints.
fn driver_json(output: &std::process::Output) -> Result<serde_json::Value> {
    if !output.status.success() {
        return Err(execution::Outcome::of(output)?.into());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text
        .lines()
        .next_back()
        .context("no counting output on stdout")?;
    serde_json::from_str(line).context("counting output was not one JSON line")
}

/// The shared owner chooses work by instruction count and subtracts its empty
/// bracket. Native and host columns use exactly the same counting protocol.
fn count(
    command: &mut std::process::Command,
    counting: &Counting,
    name: &str,
    (column, label): (&str, &str),
) -> Result<Measured> {
    let label: String = label
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let mut owner = std::process::Command::new("node");
    owner
        .arg(&counting.driver)
        .arg(counting.cpu.to_string())
        .arg(counting.out.join(format!("count/{name}-{label}")))
        .arg(counting.settling.word())
        .arg("--")
        .arg(command.get_program())
        .args(command.get_args());
    for (key, value) in command.get_envs() {
        match value {
            Some(value) => {
                owner.env(key, value);
            }
            None => {
                owner.env_remove(key);
            }
        }
    }
    if let Some(directory) = command.get_current_dir() {
        owner.current_dir(directory);
    }
    // A JIT column declares its identity, so the driver can count it at its
    // recorded settle point (count-settle.ts).
    if let Settling::Jit { .. } = counting.settling {
        owner.env(
            "NTS_BENCH_COUNT_SETTLE",
            counting.settle_spec(name, column).to_string(),
        );
    }
    let output = owner
        .output()
        .context("running the shared count driver")
        .context(CountInstrument)?;
    // The driver's own termination is the column's outcome, as a timed run's
    // is, unless it says its instrument failed; anything else it answers
    // outside its contract is the instrument's too.
    if output.status.code() == Some(COUNT_INSTRUMENT_EXIT) {
        return Err(
            anyhow::anyhow!("{}", String::from_utf8_lossy(&output.stderr).trim())
                .context(CountInstrument),
        );
    }
    let value = match driver_json(&output) {
        Err(error) if error.downcast_ref::<execution::Outcome>().is_none() => {
            return Err(error.context(CountInstrument));
        }
        other => other?,
    };
    counted_measurement(&value).context(CountInstrument)
}

/// The driver's one JSON line, as a column's measurement.
fn counted_measurement(value: &serde_json::Value) -> Result<Measured> {
    ensure!(
        value["instrument"] == "instruction-calibrated-empty-subtracted-v1",
        "unsupported count instrument"
    );
    let counted = &value["counted"];
    Ok(Measured {
        ns_per_op: counted["nsPerOp"]
            .as_f64()
            .context("counted run named no nsPerOp")?,
        checksum: counted["checksum"]
            .as_str()
            .context("counted run named no checksum")?
            .to_owned(),
        spread: 1.0,
        warm_capped: false,
        instructions: Some(
            value["instructions"]
                .as_u64()
                .context("counted run named no net instructions")?,
        ),
        counted_reps: Some(
            counted["n"]
                .as_u64()
                .context("counted run named no repetitions")?,
        ),
        marks: CountMarks::of(&value["calibration"])?,
    })
}

/// Time a command, or count it when this run is a counting run.
/// `column` is the table's column, which names the run in the row's phase
/// record as its build stages do; `label` names its count folder.
fn measure_or_count(
    command: &mut std::process::Command,
    counting: Option<&Counting>,
    name: &str,
    (column, label): (&str, &str),
    builds: &mut build::Recorder<'_>,
) -> Result<Measured> {
    // A caller's hash key never reaches a timing; a count's driver sets its own
    // fixed key (count-driver.ts, `COUNT_HASH_KEY`).
    command.env_remove("NTS_HASH_KEY");
    match counting {
        // Timed for the row's phase record, outside the counted bracket.
        Some(counting) => builds.observe(column, "count", || {
            count(command, counting, name, (column, label))
        }),
        None => measure(command),
    }
}

/// A run whose passes disagree by more than this has something to say about
/// itself. **What it says is not "this row has no number".**
///
/// This threshold's message used to be that such a row "reports which shape the
/// JIT settled into, not how fast the program is", and that is true of
/// `dispatch` and was written from it. Generalised to every row that trips the
/// threshold it is wrong, and it cost five rows their status:
///
///     objects                0.99x six times out of six
///     case-convert           0.92x-1.01x, median 0.955
///     awfy-bounce            0.97x-1.03x, median 0.99
///     awfy-sieve             0.92x-1.02x, median 0.94
///     number-format-double   1.15x-1.17x, a spread of 1.7%
///
/// All five carried this note and four of them were at or under 1.00x while
/// being described as unquotable. `number-format-double` never varied at all --
/// its flag was raised on the *Java* side, so a note about the reference's
/// instability was suppressing our own stable number, and that number is 1.15x
/// rather than the 1.08x it had been listed at.
///
/// **What is measured here is the spread; what is reported is the minimum, and
/// those are different claims.** A minimum can be reproducible across
/// processes while the spread around it is wide -- that is what best-of-N is
/// for. The flag should send a reader to six invocations, not away from the
/// row, and it now says so.
///
/// `dispatch` reported 1.06, 1.24, 0.72, 1.06 and 1.05 on five consecutive
/// locked runs of one binary, and 1.04, 0.71, 0.70, 1.10 on four more after
/// `RUNS` went from three to five. It is **trimodal** -- about 18, 28 and 34 us
/// -- and a best-of-N converges on none of them; it converges on *how often you
/// looked*. `checksum` reported 1.00x nine times out of nine in the same window,
/// so the machine is quiet and this is the program.
///
/// It is not the JIT, which this comment used to say it was. The compilation
/// log of a fast run and a slow one is the same methods at the same tiers in
/// the same order, down to the OSR bci. The mode is chosen once per JVM and
/// held for its life -- twelve measurement passes inside one process agree to a
/// few percent while processes differ by 1.95x.
///
/// A row like that has no single number, and printing one of the two as though
/// it were the answer is the failure this table exists to avoid. So it is said
/// out loud instead.
///
/// **1.10 rather than the 1.25 this started at, and now measured rather than
/// guessed.** Twelve rows, six locked runs each, one binary:
///
///     absences 0.0%  user-iterable 0.0%  loop 0.1%  checksum 0.1%
///     module-closures 0.4%  array-predicates 0.5%  closures 0.7%
///     arrays 1.3%  fib 0.6%  map-and-set 2.1%
///     awfy-bounce 15.1%  dispatch 23.3%
///
/// The stable rows stop at 1.021 and the modal ones start at 1.151, so the gap
/// between them is an order of magnitude wide and 1.10 sits in the middle of
/// nothing. The old 1.25 was chosen before any of this existed and let
/// `awfy-bounce` through.
///
/// Record 0132 has the rest: the modes are chosen once per JVM and held, they
/// are not warmup, compilation, SMT placement, address randomisation or
/// allocation, and the hand-written Java reference for the same row on the same
/// JVM is stable to 7.4% -- so they belong to the code this backend emits.
const SPREAD_WORTH_SAYING: f64 = 1.10;

/// The cases this compiler is known to refuse, and why each one.
///
/// **A count rather than a condition, which is the negative arm for free.**
/// "some cases refuse" passes on 61 of 61 and on 1 of 61 alike; "exactly these
/// cases refuse" fails on both mistakes. `6047805a` is why: a refusal detector
/// that fired on *every* case in the corpus passed six unit tests, clippy and a
/// full `cargo test`, because every one of them asked whether it fires when it
/// should and none asked whether it stays quiet when it should.
///
/// So a new entry here is a regression to explain, a missing one is a fix to
/// celebrate and record, and either way the run says so rather than printing a
/// table with four quiet `--`s in it.
///
/// The list currently contains `utf8-encode` and `clbg-reverse-complement`.
/// `json-stringify-doc`, an earlier entry, was refused
/// from `c9f3d3a09` (2026-09-10): a structural-to-subclass pointer cast, from
/// `stringifyJsonValue(DOCUMENT, { gap: "" })` reading `options.replacer` off
/// an anonymous type. Every surviving pinned compiler from `f35a873b4`
/// (2026-09-27) on lowers `work` under `--rc`, so the fix is in
/// `c9f3d3a09..f35a873b4`; no pin in that range survives to narrow it, and the
/// README row that still showed it refused was carried over, not re-measured.
///
/// `utf8-encode` (2026-10-22) arrived refused, and that is the finding it was
/// written to make: `new TextEncoder()` in compiled user code is "a `new` of
/// unrepresentable type", because the global is not wired to
/// `runtime/web-platform`'s `TextEncoder` -- the same gap as `JSON.stringify`.
/// The case calls the global, as a program does, and comes off this list in
/// the commit that wires it.
///
/// `tests/refusals/spreading-byte-elements-into-from-char-code` pins the
/// remaining gap in `clbg-reverse-complement`.
/// `tests/programs/clbg-reverse-complement-controls` holds its control.
///
/// `event-loop-timers` and `event-loop-files` arrived refused with the
/// `event-loop` group; each case's `refusal.json` records the refusal and the
/// issue that owns it, and each comes off this list in the commit that
/// compiles it.
const REFUSES_TODAY: &[(&str, &str)] = &[
    ("event-loop-timers", "`setImmediate` (#939)"),
    (
        "event-loop-files",
        "`node:path`, `node:os` and `node:fs/promises` for native programs: \
         builtins stage 9",
    ),
    (
        "utf8-encode",
        "`new TextEncoder()`: the global is not wired to runtime/web-platform's class",
    ),
    (
        "clbg-reverse-complement",
        "a spread element in `ascii`: \
         tests/refusals/spreading-byte-elements-into-from-char-code; \
         control: tests/programs/clbg-reverse-complement-controls",
    ),
];

/// Whether the cases that refused are the cases expected to refuse.
///
/// Returns the sentence to print, or `None` when the set matches. New refusals
/// remain visible observations and never suppress the immutable run record.
fn refusal_drift(rows: &[Row], known: &[(&str, &str)]) -> Option<String> {
    use std::fmt::Write as _;
    let mut refused: Vec<&str> = rows
        .iter()
        .filter(|row| row.nts.is_none() && !row.outcomes.contains_key(&execution::Column::C))
        .map(|row| row.case.strip_suffix(" (rc)").unwrap_or(&row.case))
        .collect();
    refused.sort_unstable();
    let mut expected: Vec<&str> = known.iter().map(|(case, _)| *case).collect();
    expected.sort_unstable();
    if refused == expected {
        return None;
    }
    let new: Vec<&str> = refused
        .iter()
        .filter(|c| !expected.contains(c))
        .copied()
        .collect();
    let gone: Vec<&str> = expected
        .iter()
        .filter(|c| !refused.contains(c))
        .copied()
        .collect();
    let mut said = String::new();
    if !new.is_empty() {
        let _ = write!(
            said,
            "{} case(s) this compiler did not refuse before now do: {}. \
             A new refusal is a regression until something says otherwise. ",
            new.len(),
            new.join(", ")
        );
    }
    if !gone.is_empty() {
        let _ = write!(
            said,
            "{} case(s) listed as refused now compile: {}. \
             Take them out of `REFUSES_TODAY` in the commit that fixed them.",
            gone.len(),
            gone.join(", ")
        );
    }
    Some(said)
}

/// Cases whose node column measures work nts does not do at all, and what.
/// Their ratios against node are marked, and say nothing about generated code.
const KNOWN_ASYMMETRIC: &[(&str, &str)] = &[(
    "exceptions",
    "node and Java build a stack trace for every throw, which nts does not do, \
     so its ratios against them measure the trace",
)];

fn measure_once(command: &mut std::process::Command) -> Result<Measured> {
    let output = command.output().context("running a benchmark")?;
    if !output.status.success() {
        return Err(execution::Outcome::of(&output)?.into());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut fields = text.split_whitespace();
    let ns_per_op: f64 = fields
        .next()
        .context("no timing on stdout")?
        .parse()
        .context("timing was not a number")?;
    let checksum = fields.next().context("no checksum on stdout")?.to_owned();
    // A third field only the JVM driver writes, and only when its warm-up was
    // still compiling at the cap.
    let warm_capped = fields.next() == Some("warm-capped");
    Ok(Measured {
        ns_per_op,
        checksum,
        // Filled in by `measure`, which is the only thing that sees more
        // than one pass.
        spread: 1.0,
        warm_capped,
        instructions: None,
        counted_reps: None,
        marks: CountMarks::default(),
    })
}

/// A duration a person can compare at a glance.
fn human(ns: f64) -> String {
    // A lane a filter excluded reads `--`, the same as one that refused. Both
    // mean "this run does not have a number here", and a filtered run never
    // reaches the README.
    if ns.is_nan() {
        return "--".to_owned();
    }
    if ns < 1_000.0 {
        format!("{ns:.1} ns")
    } else if ns < 1_000_000.0 {
        format!("{:.2} us", ns / 1_000.0)
    } else {
        format!("{:.2} ms", ns / 1_000_000.0)
    }
}

#[cfg(test)]
mod native_command_tests {
    use super::{NativeCpu, native_compile_command, native_link_command};
    use std::process::Command;

    fn argv(command: &Command) -> Vec<String> {
        command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn every_unit_is_built_under_the_shipped_flags_and_the_warning_policy() {
        assert_eq!(
            argv(&native_compile_command(
                "clang",
                NativeCpu::for_target("x86_64", false),
            )),
            [
                "-O2",
                "-ffp-contract=off",
                "-fno-math-errno",
                "-flto=thin",
                "-march=x86-64-v3",
                "-falign-loops=32",
                "-Wall",
                "-Wextra",
                "-Werror",
            ]
        );
    }

    #[test]
    fn thinlto_link_and_compile_use_the_same_isa() {
        for (arch, baseline, expected_isa) in [
            ("x86_64", false, &["-march=x86-64-v3"][..]),
            ("x86_64", true, &[][..]),
            ("aarch64", false, &[][..]),
        ] {
            let cpu = NativeCpu::for_target(arch, baseline);
            let compile = argv(&native_compile_command("clang", cpu));
            let link = argv(&native_link_command(cpu));
            let isa = |args: &[String]| {
                args.iter()
                    .filter(|arg| arg.starts_with("-m"))
                    .cloned()
                    .collect::<Vec<_>>()
            };
            assert_eq!(isa(&compile), expected_isa, "{arch} baseline={baseline}");
            assert_eq!(isa(&link), isa(&compile), "{arch} baseline={baseline}");
            assert_eq!(&link[..compile.len()], compile);
            let expected_compile_alignment: &[_] = if arch == "x86_64" {
                &["-falign-loops=32"]
            } else {
                &[]
            };
            let compile_alignment: Vec<_> = compile
                .iter()
                .map(String::as_str)
                .filter(|arg| arg.contains("align-loops"))
                .collect();
            assert_eq!(compile_alignment, expected_compile_alignment);
            let expected_link_suffix: &[_] = if arch == "x86_64" {
                &["-Wl,-plugin-opt=-align-loops=32"]
            } else {
                &[]
            };
            assert_eq!(&link[compile.len()..], expected_link_suffix);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{REFUSES_TODAY, Row, driver_entries, missing_entry, refusal_drift};
    use anyhow::Context;

    /// A counted row as `run_case` leaves it: every column counted with
    /// checksum `same`, and a host frame whose oracle and node cell are given.
    fn counted_observation(
        oracle: &serde_json::Value,
        node: &serde_json::Value,
    ) -> super::Measurements {
        use super::{Absences, Measured, Measurements};
        let counted = |ns| Measured {
            ns_per_op: ns,
            checksum: "same".to_owned(),
            spread: 1.0,
            warm_capped: false,
            instructions: Some(1_000_000),
            counted_reps: Some(1),
            marks: super::CountMarks::default(),
        };
        let hosts = serde_json::json!({"oracle": oracle, "cells": {"node": node}});
        Measurements {
            workload: None,
            source_capture: None,
            node: super::results::host_measured(&hosts, "node").expect("a host cell"),
            hosts: Some(hosts),
            shown: "loaded-count-control".to_owned(),
            results: vec![
                Some(counted(17_600_000.0)),
                Some(counted(17_600_000.0)),
                Some(counted(1_000_000.0)),
                Some(counted(17_600_000.0)),
                Some(counted(626_620.0)),
                Some(counted(1_000_000.0)),
            ],
            absences: Absences::default(),
            lowers: true,
            bun: Some(counted(1_000_000.0)),
            launch: None,
        }
    }

    fn oracle_ok() -> serde_json::Value {
        serde_json::json!({"status": "OK", "checksum": "same", "reason": null})
    }

    fn node_counted() -> serde_json::Value {
        serde_json::json!({"status": "OK", "nanoseconds": 1_000_000.0, "checksum": "same",
            "spread": 1.0, "instructions": 1_000_000, "counted_reps": 1})
    }

    /// The cell node's count becomes when the count driver cannot take it
    /// (`countedCell`): under load its empty bracket outcounted its probe.
    fn node_count_failed() -> serde_json::Value {
        serde_json::json!({"status": "INVALID", "nanoseconds": null, "checksum": null,
            "reason": "count failed: count driver: invalid one-operation net instructions",
            "details": {"calibration": "failed", "build": null}})
    }

    #[test]
    fn a_host_timeout_keeps_the_rows_other_counts() -> anyhow::Result<()> {
        let mut measured = counted_observation(&oracle_ok(), &node_counted());
        measured.hosts.as_mut().expect("a host frame")["cells"]["ScriptC"] = serde_json::json!({
            "status": "TIMED_OUT",
            "reason": "timed out building: elapsed bound of 600 s reached"
        });
        let timeouts = super::note_uncounted_hosts(&measured);
        assert_eq!(timeouts.len(), 1);
        let scratch = super::scratch::ScratchDir::in_target("count-host-timeout");
        let path = scratch.join("counts.jsonl");
        let mut counts = super::CountsFile::create(Some(path.as_str()))?;
        counts.counted("case", &measured, timeouts)?;
        let row: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
        assert_eq!(row["cells"]["nts C"]["instructions"], 1_000_000);
        assert_eq!(row["cells"]["ScriptC"]["status"], "TIMED_OUT");
        assert_eq!(
            row["cells"]["ScriptC"]["absent"],
            "timed out building: elapsed bound of 600 s reached"
        );
        Ok(())
    }

    #[test]
    fn count_agreement_ignores_loaded_wall_times_but_keeps_checksums() {
        use super::{assemble, verify_counted};
        let mut observation = counted_observation(&oracle_ok(), &node_counted());
        assert!(assemble(&observation, false).is_err());
        assert!(verify_counted(&observation, false).is_ok());
        observation.results[0].as_mut().expect("counted C").checksum = "different".to_owned();
        assert!(verify_counted(&observation, false).is_err());
    }

    /// #1109: under load node's empty bracket outcounted its work, the node
    /// cell was lost, and with it the row's native counts. The oracle is
    /// node's uncounted run; node's count is informational.
    #[test]
    fn a_failed_node_count_keeps_the_rows_native_counts() {
        let observation = counted_observation(&oracle_ok(), &node_count_failed());
        assert!(observation.node.is_none());
        super::verify_counted(&observation, false).expect("the row stands on the oracle");
        super::verify_counted(&observation, true).expect("a filtered C row too");
        assert_eq!(super::count_cell(&observation, Some(0), None), "1000000");
        // No count, and so no ratio, is printed against a node count that failed.
        assert_eq!(super::count_cell(&observation, None, Some("node")), "--");
        let calibrated = counted_observation(&oracle_ok(), &node_counted());
        assert_eq!(
            super::count_cell(&calibrated, None, Some("node")),
            "1000000"
        );
    }

    /// #1703: a count accepted at its reach below the horizon is named
    /// beside its row, whether a variant column or a host cell carries it,
    /// and a count without the mark adds nothing.
    #[test]
    fn a_reach_limited_count_is_named_beside_its_row() -> anyhow::Result<()> {
        // awfy-deltablue's Bun JIT at 17dd53e2: planned at 14,070 operations,
        // it read 31.0M an operation there, whose reach is 12,888.
        let mark = super::ReachLimited {
            warmup: 14_070,
            reach: 12_888,
            per_operation_instructions: 31_034_949.2,
            cap_instructions: 400_000_000_000,
        };
        let marks = super::CountMarks {
            reach_limited: Some(mark.clone()),
            unsettled: None,
        };
        let mut bun = node_counted();
        bun["details"] =
            serde_json::json!({"calibration": {"warmup": 14_070, "reach_limited": mark}});
        let mut observation = counted_observation(&oracle_ok(), &node_counted());
        assert_eq!(
            super::count_notes(&observation, &super::COUNT_COLUMNS)?,
            Vec::<String>::new()
        );
        observation.results[5].as_mut().context("Java")?.marks = marks.clone();
        observation.hosts.as_mut().context("hosts")?["cells"]["Bun JIT"] = bun;
        let notes = super::count_notes(&observation, &super::COUNT_COLUMNS)?;
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(notes[0].contains(" Java reach-limited (cap-limited): accepted at warmup 14070, at or past its reach of 12888 operations at 31034949.2 instructions an operation within 400000000000 instructions, the warmest count the instrument takes"), "{}", notes[0]);
        assert!(
            notes[1].contains(" Bun JIT reach-limited (cap-limited)"),
            "{}",
            notes[1]
        );
        // The driver's calibration carries the mark into the column's measurement.
        let driven = super::counted_measurement(&serde_json::json!({
            "instrument": "instruction-calibrated-empty-subtracted-v1", "instructions": 15_901_158_281_u64,
            "counted": {"nsPerOp": 1.0, "checksum": "same", "n": 512},
            "calibration": {"warmup": 14_070, "reach_limited": mark}}))?;
        assert_eq!(driven.marks, marks);
        // A mark whose warmup is not its calibration's is refused.
        let error =
            super::CountMarks::of(&serde_json::json!({"warmup": 12_888, "reach_limited": mark}))
                .expect_err("a mark whose warmup disagrees");
        assert!(
            error.to_string().contains(
                "invalid reach-limited mark: its warmup 14070 is not its calibration's, Some(12888)"
            ),
            "{error}"
        );
        Ok(())
    }

    #[test]
    fn an_unsettled_count_is_named_and_carried_on_its_count_line() -> anyhow::Result<()> {
        // A Bun JIT cell the count driver accepted at its reach of 13,333
        // operations with its work windows 1.3 apart against 1, beside a
        // settled node cell: the note names its windows and the ratios, and
        // the structured count line carries the mark on its cell alone.
        let mark = super::Unsettled {
            warmup: 13_333,
            reach: 13_333,
            work_1_per_op: 30_000_000.0,
            work_2_per_op: 39_000_000.0,
            ratio: 1.3,
            reference: 1.0,
        };
        let mut bun = node_counted();
        bun["details"] = serde_json::json!({"calibration": {"warmup": 13_333, "unsettled": mark}});
        let mut observation = counted_observation(&oracle_ok(), &node_counted());
        observation.hosts.as_mut().context("hosts")?["cells"]["Bun JIT"] = bun;
        let notes = super::count_notes(&observation, &super::COUNT_COLUMNS)?;
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains(" Bun JIT unsettled at warmup 13333: work windows 30000000.0 and 39000000.0 instructions an operation, a ratio of 1.3000 against its reference's 1.0000, at its reach of 13333 operations; accepted, never settled, never a reference"), "{}", notes[0]);
        let scratch = super::scratch::ScratchDir::in_target("count-unsettled-line");
        let path = scratch.join("counts.jsonl");
        let mut counts = super::CountsFile::create(Some(path.as_str()))?;
        counts.counted("case", &observation, serde_json::Map::new())?;
        let row: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
        assert_eq!(
            row["cells"]["Bun JIT"],
            serde_json::json!({"instructions": 1_000_000, "reps": 1, "unsettled": mark})
        );
        assert_eq!(
            row["cells"]["node"],
            serde_json::json!({"instructions": 1_000_000, "reps": 1})
        );
        assert_eq!(row["cells"]["nts C"]["instructions"], 1_000_000);
        // A mark whose warmup is not its calibration's is refused.
        let error = super::CountMarks::of(&serde_json::json!({"warmup": 1, "unsettled": mark}))
            .expect_err("a mark whose warmup disagrees");
        assert!(
            error.to_string().contains(
                "invalid unsettled mark: its warmup 13333 is not its calibration's, Some(1)"
            ),
            "{error}"
        );
        Ok(())
    }

    #[test]
    fn a_column_that_disagrees_with_the_oracle_fails_its_row() {
        for node in [node_count_failed(), node_counted()] {
            let mut observation = counted_observation(&oracle_ok(), &node);
            observation.results[0].as_mut().expect("counted C").checksum = "different".to_owned();
            let error = super::verify_counted(&observation, true).expect_err("a disagreement");
            assert!(
                format!("{error:#}").contains("computed different but node computed same"),
                "{error:#}"
            );
        }
    }

    /// A host column's count is informational, but one that computed another
    /// answer than node's uncounted oracle run is two programs: the row
    /// fails, filtered or not. The cell is what `countedCell` makes of such
    /// a count, INVALID, so `host_measured` keeps no Bun observation of it.
    #[test]
    fn a_host_count_that_disagrees_with_the_oracle_fails_the_row() {
        let disagreeing = serde_json::json!({"status": "INVALID", "checksum": null,
            "reason": "Checksum disagreement; no count accepted",
            "details": {"expected": "same", "counted": {"checksum": "other", "n": 1}}});
        for column in ["node", "Bun JIT", "ScriptC"] {
            for filtered in [false, true] {
                let mut observation = counted_observation(&oracle_ok(), &node_counted());
                observation.hosts.as_mut().expect("a host frame")["cells"][column] =
                    disagreeing.clone();
                observation.bun = None;
                observation.node = super::results::host_measured(
                    observation.hosts.as_ref().expect("hosts"),
                    "node",
                )
                .expect("a host cell");
                let error =
                    super::verify_counted(&observation, filtered).expect_err("a disagreement");
                assert!(
                    format!("{error:#}").contains(&format!(
                        "{column}'s count computed other but node's uncounted oracle run computed same"
                    )),
                    "{error:#}"
                );
            }
        }
        // A host count the driver could not take is informational: no answer, no disagreement.
        let mut observation = counted_observation(&oracle_ok(), &node_count_failed());
        observation.hosts.as_mut().expect("a host frame")["cells"]["Bun AOT"] = node_count_failed();
        observation.bun = None;
        super::verify_counted(&observation, false).expect("informational host cells");
    }

    /// Node crashed: no oracle, and the row fails by name, even when every
    /// column, Bun included, agrees with node's own counted cell.
    #[test]
    fn a_missing_oracle_fails_the_row_by_name() {
        let aborted = serde_json::json!({"status": "ABORTED", "checksum": null, "reason": "Comparator terminated"});
        for (oracle, said) in [
            (
                aborted,
                "node oracle did not complete: Comparator terminated",
            ),
            (
                serde_json::json!({"status": "TIMED_OUT", "checksum": null, "reason": "Comparator terminated"}),
                "node oracle did not complete: Comparator terminated",
            ),
            (
                serde_json::json!({"status": "OVER_BUDGET", "checksum": null, "reason": null}),
                "node oracle did not complete: OVER_BUDGET",
            ),
            (
                serde_json::Value::Null,
                "node oracle did not complete: the host frame carries no oracle",
            ),
        ] {
            let observation = counted_observation(&oracle, &node_counted());
            assert!(observation.bun.is_some() && observation.node.is_some());
            let error = super::verify_counted(&observation, true).expect_err("no oracle");
            assert_eq!(format!("{error:#}"), said);
        }
        let mut observation = counted_observation(&oracle_ok(), &node_counted());
        observation.hosts = None;
        assert!(super::verify_counted(&observation, true).is_err());
    }

    #[test]
    fn a_launch_marker_routes_a_case_and_absence_means_a_throughput_case() {
        let root = camino::Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize_utf8()
            .expect("workspace");
        // The marker's content is launch-marker.ts's to check
        // (launch-marker.test.ts); here only its presence routes the case.
        for case in ["startup-empty", "startup-hello", "startup-builtins"] {
            assert!(super::is_launch_case(
                &root.join("benchmarks/cases").join(case)
            ));
        }
        assert!(!super::is_launch_case(
            &root.join("benchmarks/cases/objects")
        ));
        assert!(!super::is_launch_case(
            &root.join("benchmarks/cases/clbg-binary-trees")
        ));
    }

    /// The labels of the variants a selection runs, in the table's order.
    fn selected(lanes: Option<&str>, mode: super::MeasurementMode) -> Vec<&'static str> {
        let selection = super::Selection::new(
            lanes.map(|lanes| lanes.split(',').map(str::to_owned).collect()),
            mode,
        );
        super::VARIANTS
            .iter()
            .filter(|variant| super::runs(selection.as_ref(), variant))
            .map(|variant| variant.label)
            .collect()
    }

    #[test]
    fn a_counted_lane_runs_this_compilers_column_alone_and_a_timed_lane_keeps_its_reference() {
        use super::MeasurementMode::{Counted, Timed};
        let every = ["nts", "nts f64", "C++", "nts (llvm)", "nts (jvm)", "Java"];
        assert_eq!(selected(None, Timed), every, "an unfiltered timed run");
        assert_eq!(selected(None, Counted), every, "an unfiltered count");
        assert_eq!(selected(Some("c"), Timed), ["nts", "C++"]);
        assert_eq!(selected(Some("jvm"), Timed), ["nts (jvm)", "Java"]);
        assert_eq!(selected(Some("c"), Counted), ["nts"]);
        assert_eq!(selected(Some("llvm"), Counted), ["nts (llvm)"]);
        assert_eq!(selected(Some("f64"), Counted), ["nts f64"]);
        assert_eq!(selected(Some("jvm"), Counted), ["nts (jvm)"]);
        assert_eq!(selected(Some("c,llvm"), Counted), ["nts", "nts (llvm)"]);
    }

    #[test]
    fn a_jvm_decline_reaches_its_column_as_a_refusal() -> anyhow::Result<()> {
        use std::fmt::Write as _;
        let root = camino::Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize_utf8()?;
        let dir = super::scratch::ScratchDir::in_target("jvm-decline");
        std::fs::write(
            dir.join("tsconfig.json"),
            format!(r#"{{"extends":"{root}/tsconfig.fixtures.json","files":["main.ts"]}}"#),
        )?;
        // One method past the class file's 64 KiB code limit, which the JVM
        // backend declines rather than splits.
        let mut source = String::from("export function work(n:number):number {let x=n;\n");
        for at in 0..12_000 {
            let _ = writeln!(source, "x=(x*31+{at})%1000003;");
        }
        source.push_str("return x;}\n");
        std::fs::write(dir.join("main.ts"), source)?;
        let snapshot = super::capture_snapshot(&dir.join("tsconfig.json"))?;
        let declined = super::jvm_program(
            &snapshot,
            &["work".to_owned()],
            nts_core::hir::Memory::ReferenceCounting,
        )
        .err()
        .context("an over-long method is declined")?;
        assert!(
            declined.to_string().starts_with(super::DECLINED),
            "{declined:#}"
        );
        let (measured, absence) =
            super::jvm_observed(Err(declined), &mut std::collections::BTreeMap::new())?;
        assert!(measured.is_none());
        assert!(matches!(absence, Some(super::JvmAbsence::Refused)));
        Ok(())
    }

    /// A JVM column's JDK is the one its `java` is: a `-Djava.home=` in a JVM
    /// option variable of the launching environment never reaches the probe,
    /// and every other variable does.
    #[test]
    fn the_jdk_probe_drops_jvm_option_variables_and_keeps_the_rest() -> anyhow::Result<()> {
        let dir = super::scratch::ScratchDir::in_target("jdk-probe-options");
        let java = dir.join("java");
        super::scratch::write_executable(
            &java,
            "#!/bin/sh\necho \"    java.home = /jdk/$KEPT${JDK_JAVA_OPTIONS}${JAVA_TOOL_OPTIONS}${_JAVA_OPTIONS}\" >&2\n",
        )?;
        let elsewhere = "-Djava.home=/usr/lib/jvm/elsewhere";
        let environment = [("KEPT", "kept")]
            .into_iter()
            .chain(super::JVM_OPTION_VARIABLES.map(|name| (name, elsewhere)))
            .map(|(name, value)| (name.into(), value.into()));
        assert_eq!(super::java_home_of(&java, environment)?, "/jdk/kept");
        Ok(())
    }

    /// The count driver's exit decides whose failure a column's is: its
    /// instrument status (count-driver.ts `COUNT_INSTRUMENT_EXIT`) is the
    /// instrument's, which the full check holds; any other failure is the
    /// counted program's outcome, which a recorded count makes red.
    #[test]
    fn a_count_drivers_instrument_failure_is_held_and_a_program_abort_is_its_outcome()
    -> anyhow::Result<()> {
        let dir = super::scratch::ScratchDir::in_target("count-driver-exit");
        for (code, instrument) in [(super::COUNT_INSTRUMENT_EXIT, true), (1, false)] {
            let driver = dir.join(format!("driver-{code}.mjs"));
            std::fs::write(
                &driver,
                format!("process.stderr.write('stopped {code}\\n'); process.exit({code});\n"),
            )?;
            let counting = super::Counting {
                cpu: 0,
                out: dir.join(format!("out-{code}")),
                driver,
                settling: super::Settling::Aot,
                root: dir.to_path_buf(),
                reads: Vec::new(),
                counted_at: serde_json::json!({"commit": null, "why": "a test"}),
            };
            let Err(error) = super::count(
                &mut std::process::Command::new("true"),
                &counting,
                "row",
                ("nts C", "nts C"),
            ) else {
                panic!("a failed driver counts nothing");
            };
            assert_eq!(
                error.downcast_ref::<super::CountInstrument>().is_some(),
                instrument,
                "exit {code}: {error:#}"
            );
            assert_eq!(
                error.downcast_ref::<super::execution::Outcome>().is_some(),
                !instrument,
                "exit {code} is the program's outcome only when the instrument did not fail: {error:#}"
            );
            assert!(
                format!("{error:#}").contains(&format!("stopped {code}")),
                "{error:#}"
            );
        }
        Ok(())
    }

    /// A JIT column names its row's AOT reference to the driver, which an
    /// AOT column and a row with no counted AOT column do not; a reference
    /// is the executable's own path, arguments and directory.
    #[test]
    fn a_jit_column_settles_against_its_rows_aot_reference() -> anyhow::Result<()> {
        use super::Settling;
        assert_eq!(Settling::Aot.word(), "aot");
        assert_eq!(Settling::Jit { reference: None }.word(), "jit");
        let dir = super::scratch::ScratchDir::in_target("count-driver-settling");
        let driver = dir.join("driver.mjs");
        std::fs::write(
            &driver,
            format!(
                "process.stderr.write('settling ' + process.argv[4] + ' then ' + process.argv[5] + ' spec ' + (process.env.NTS_BENCH_COUNT_SETTLE ?? 'none')); process.exit({});\n",
                super::COUNT_INSTRUMENT_EXIT
            ),
        )?;
        let aot = super::Counting {
            cpu: 0,
            out: dir.join("out"),
            driver: driver.clone(),
            settling: Settling::Aot,
            root: dir.to_path_buf(),
            reads: Vec::new(),
            counted_at: serde_json::json!({"commit": "0123456789abcdef0123456789abcdef01234567"}),
        };
        let reference = aot.reference("row", &driver)?;
        assert_eq!(
            reference,
            dir.join("out/count/row-reference/reference.json")
        );
        let named: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&reference)?)?;
        assert_eq!(named["program"], driver.canonicalize_utf8()?.as_str());
        assert_eq!(named["args"], serde_json::json!([]));
        assert_eq!(
            named["cwd"],
            std::env::current_dir()?
                .to_str()
                .expect("a UTF-8 directory")
        );
        let word = format!("jit={reference}");
        for (counting, word) in [
            (aot.clone(), "aot"),
            (aot.jit(Some(reference.clone())), word.as_str()),
            (aot.jit(None), "jit"),
        ] {
            let Err(error) = super::count(
                &mut std::process::Command::new("true"),
                &counting,
                "row",
                ("node", "node"),
            ) else {
                panic!("the stand-in driver counts nothing");
            };
            let error = format!("{error:#}");
            assert!(
                error.contains(&format!("settling {word} then --")),
                "{error}"
            );
            // A JIT column declares its identity (count-settle.ts); an AOT
            // column has no settle point and declares none.
            let spec = error
                .split(" spec ")
                .nth(1)
                .expect("the stand-in names the spec");
            if counting.settling == Settling::Aot {
                assert_eq!(spec, "none");
            } else {
                let spec: serde_json::Value = serde_json::from_str(spec)?;
                assert_eq!(
                    spec,
                    serde_json::json!({
                        "store": dir.join("out/count-settle"), "row": "row", "column": "node",
                        "files": {}, "paths": {"root": dir.to_path_buf(), "out": dir.join("out")},
                        "counted_at": {"commit": "0123456789abcdef0123456789abcdef01234567"}
                    })
                );
            }
        }
        Ok(())
    }

    /// A refused row emits nothing of ours past the C program that shows the
    /// refusal: no f64 or LLVM file is written, a stale one is removed, and
    /// the refusal note still names the entry. The control differs only in
    /// the entry being lowerable, and writes both.
    #[test]
    fn a_refused_row_writes_no_f64_or_llvm_program_and_keeps_its_note() -> anyhow::Result<()> {
        let root = camino::Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize_utf8()?;
        let session = super::build::Session::new(&root)?;
        let mut builds = super::build::Recorder::new(&session);
        let dir = super::scratch::ScratchDir::in_target("refused-row");
        let mut row = |name: &str, before_return: &str| -> anyhow::Result<super::Emissions> {
            let case = dir.join(name);
            std::fs::create_dir(&case)?;
            std::fs::write(
                case.join("case.ts"),
                format!(
                    "export function work(n: number): number {{ {before_return}return n + 1; }}\nexport const seed = 3;\n"
                ),
            )?;
            let tsconfig = case.join("tsconfig.json");
            std::fs::write(
                &tsconfig,
                format!(r#"{{"extends":"{root}/tsconfig.fixtures.json","files":["case.ts"]}}"#),
            )?;
            super::emit_row(
                &root,
                &case,
                &tsconfig,
                nts_core::hir::Memory::NoGc,
                None,
                &mut builds,
            )
        };
        let files = |name: &str| {
            ["specialized.c", "plain.c", "specialized.ll"]
                .map(|kind| dir.join(format!("{name}.{kind}")))
        };
        let write = |emitted: &super::Emissions, name: &str| -> anyhow::Result<bool> {
            let [specialized, plain, rendered] = files(name);
            for stale in [&plain, &rendered] {
                std::fs::write(stale, "an earlier run's output")?;
            }
            emitted.write(&specialized, &plain, &rendered)
        };

        let refused = row("refused", "Object.setPrototypeOf(Array.prototype, null); ")?;
        assert_eq!(
            refused.refused.as_deref(),
            Some("work"),
            "{}",
            refused.specialized.text
        );
        assert!(refused.plain.is_none() && refused.rendered.is_none() && refused.jvm.is_none());
        assert!(
            !write(&refused, "refused")?,
            "a refused row has no LLVM program to build"
        );
        let [specialized, plain, rendered] = files("refused");
        assert!(specialized.exists(), "the C program shows the refusal");
        assert!(
            !plain.exists() && !rendered.exists(),
            "stale f64 and LLVM files are removed"
        );
        assert!(
            super::refusal_note("refused", "work")
                .contains("refuses `work`, so its four columns are `--`")
        );

        let control = row("control", "")?;
        assert_eq!(control.refused, None, "{}", control.specialized.text);
        assert!(
            write(&control, "control")?,
            "the control's LLVM program builds"
        );
        let [specialized, plain, rendered] = files("control");
        for file in [specialized, plain, rendered] {
            assert_ne!(
                std::fs::read_to_string(&file)?,
                "an earlier run's output",
                "{file}"
            );
        }
        assert!(control.jvm.is_some(), "the control emits its JVM program");
        Ok(())
    }

    #[test]
    fn published_entries_survive_private_symbol_names() {
        let root = camino::Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize_utf8()
            .expect("workspace");
        let dir = super::scratch::ScratchDir::in_target("private-symbols");
        std::fs::write(
            dir.join("tsconfig.json"),
            format!(r#"{{"extends":"{root}/tsconfig.fixtures.json","files":["main.ts"]}}"#),
        )
        .expect("config");
        std::fs::write(dir.join("main.ts"),
            "function helper(n:number):number {let x=n; for(let i=0;i<3;i++) x+=i; return x;} export function work(n:number):number {return helper(n);}").expect("source");
        let snapshot = super::capture_snapshot(&dir.join("tsconfig.json")).expect("capture");
        let program = super::prepare_snapshot(
            &snapshot,
            &["work".to_owned()],
            true,
            nts_core::hir::Memory::NoGc,
            nts_codegen_common::Backend::C,
        )
        .expect("benchmark preparation");
        let text = super::emit_program(&program, false);
        assert!(text.contains("__nts_fn_helper_"), "{text}");
        assert_eq!(missing_entry(&text, &["work".to_owned()]), None);
        let changed = text.replace(" work(", " renamed_work(");
        assert_ne!(
            text, changed,
            "entry mutation must change the actual definition"
        );
        assert_eq!(
            missing_entry(&changed, &["work".to_owned()]),
            Some("work".to_owned())
        );
    }

    #[test]
    fn default_measurement_cpus_never_widen_the_inherited_set() {
        assert_eq!(
            super::default_timed_cpus("0-15", "0-3,6-31").expect("intersection"),
            "0,1,2,3,6,7,8,9,10,11,12,13,14,15"
        );
        assert_eq!(
            super::default_timed_cpus("0-15", "8").expect("one CPU"),
            "8"
        );
        let error = super::default_timed_cpus("0-15", "16-31")
            .expect_err("an E-core caller needs an explicit measurement override");
        assert!(error.to_string().contains("no intersection"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_default_timed_child_keeps_the_gate_cpu_reservation() -> anyhow::Result<()> {
        // The caller's mask, less the pair the gate reserves for measurement.
        const CALLER: &str = "0-3,6-31";
        if std::env::var_os("NTS_BENCH_AFFINITY_CHILD").is_some() {
            // A layout of this test's own puts CPUs 4 and 5 among the preferred
            // cores, so the reservation decides the result whatever the host's
            // layout is. The kernel's layout, where it names one, goes the
            // whole way through the production default.
            let mut layouts = vec![("0-15".to_owned(), super::inherited_timed_cpus("0-15")?)];
            if let Some(cpus) = super::timed_cpus()? {
                let kernel = super::performance_cpus().context("no performance cores")?;
                layouts.push((kernel, cpus));
            }
            let online = std::fs::read_to_string("/sys/devices/system/cpu/online")?;
            for (preferred, cpus) in layouts {
                let mut command = std::process::Command::new("sh");
                command.args([
                    "-c",
                    "awk '/^Cpus_allowed_list:/ {print $2}' /proc/self/status",
                ]);
                let child = super::confine(&command, &cpus).output()?;
                assert!(child.status.success());
                let actual = String::from_utf8(child.stdout)?;
                let present = super::default_timed_cpus(&preferred, online.trim())?;
                let expected = super::default_timed_cpus(&present, CALLER)?;
                assert_eq!(
                    super::default_timed_cpus(online.trim(), actual.trim())?,
                    expected
                );
                assert!(
                    super::default_timed_cpus("4-5", actual.trim()).is_err(),
                    "a default child may run on the reserved pair: {actual}"
                );
            }
            // An explicit measurement request remains distinct from a default.
            // Check its spelling without occupying the reserved core in a test.
            crate::self_test::run("tests::an_explicit_measurement_cpu_is_kept", |command| {
                command.env("NTS_BENCH_CPUS", "4");
            });
            return Ok(());
        }
        let child = crate::self_test::run_through(
            "tests::a_default_timed_child_keeps_the_gate_cpu_reservation",
            |test| {
                let mut command = std::process::Command::new("taskset");
                command
                    .args(["-c", CALLER])
                    .arg(test.get_program())
                    .args(test.get_args())
                    .env_remove("NTS_BENCH_CPUS")
                    .env("NTS_BENCH_AFFINITY_CHILD", "1");
                command
            },
        );
        assert!(
            child.status.success(),
            "{}{}",
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr)
        );
        Ok(())
    }

    #[test]
    fn an_explicit_measurement_cpu_is_kept() {
        if std::env::var("NTS_BENCH_CPUS").as_deref() == Ok("4") {
            assert_eq!(
                super::timed_cpus().expect("explicit CPU"),
                Some("4".to_owned())
            );
        }
    }

    fn row(case: &str) -> Row {
        Row {
            case: case.to_owned(),
            cpp: None,
            outcomes: std::collections::BTreeMap::new(),
            nts: Some(1.0),
            node: 1.0,
            llvm: None,
            jvm: None,
            java: None,
            bun: None,
        }
    }

    fn refused_row(case: &str) -> Row {
        Row {
            nts: None,
            ..row(case)
        }
    }

    /// A refusal the tests list, so every arm below is exercised whether or not
    /// `REFUSES_TODAY` has an entry today.
    const KNOWN: &[(&str, &str)] = &[("json-stringify-doc", "for the tests")];

    #[test]
    fn exceptions_says_whose_trace_its_node_ratio_measures() {
        assert!(row("exceptions").asymmetry().is_some());
        assert!(row("fib").asymmetry().is_none());
    }

    fn measured(ns: f64) -> super::Measured {
        super::Measured {
            ns_per_op: ns,
            checksum: "3ff0000000000000".to_owned(),
            spread: 1.0,
            warm_capped: false,
            instructions: None,
            counted_reps: None,
            marks: super::CountMarks::default(),
        }
    }

    #[test]
    fn runtime_abort_keeps_independent_columns_and_cells() -> anyhow::Result<()> {
        use super::execution::{Column, Outcome, Termination};
        let abort = Outcome::RuntimeAbort {
            termination: Termination::Signal { signal: 6 },
            stderr: "nts: refused: index 7 is outside [0, 1)\n".to_owned(),
        };
        let mut observation = super::Measurements {
            workload: None,
            source_capture: None,
            hosts: None,
            shown: "runtime-abort-control".to_owned(),
            results: vec![None, None, Some(measured(10.0)), None, None, None],
            absences: super::Absences {
                jvm: Some(super::JvmAbsence::RuntimeAbort),
                outcomes: [Column::C, Column::F64, Column::Llvm, Column::Jvm]
                    .into_iter()
                    .map(|column| (column, abort.clone()))
                    .collect(),
                ..Default::default()
            },
            lowers: true,
            node: Some(measured(20.0)),
            bun: Some(measured(19.0)),
            launch: None,
        };
        // The saved run retains the typed observation and all independent work.
        let saved = serde_json::to_string(&observation)?;
        let reread: super::Measurements = serde_json::from_str(&saved)?;
        let row = super::assemble(&reread, false)?;
        assert_eq!(row.cpp, Some(10.0));
        assert_eq!(row.bun, Some(19.0));
        assert!(row.nts.is_none());
        assert_eq!(row.outcomes.get(&Column::C), Some(&abort));
        assert_eq!(
            super::refusal_drift(std::slice::from_ref(&row), &[]),
            None,
            "a runtime abort is distinct from a compile refusal"
        );
        // Missing timings cannot hide a disagreement between columns that ran.
        observation.results[2]
            .as_mut()
            .expect("C++ observation")
            .checksum = "different".to_owned();
        assert!(super::assemble(&observation, false).is_err());
        observation.results[0] = Some(measured(1.0));
        assert!(
            super::assemble(&observation, false)
                .err()
                .context("contradictory observation was accepted")?
                .to_string()
                .contains("both a runtime abort and a timing")
        );
        Ok(())
    }

    /// A saved run assembles the rows it assembled when it was measured: the
    /// measurements survive the round trip through `run.json`.
    #[test]
    fn a_saved_run_assembles_the_same_rows() {
        let measurements = super::Measurements {
            workload: None,
            source_capture: None,
            hosts: None,
            shown: "fib".to_owned(),
            results: vec![
                Some(measured(10.0)),
                Some(measured(12.0)),
                Some(measured(9.0)),
                Some(measured(10.5)),
            ],
            absences: super::Absences {
                jvm: Some(super::JvmAbsence::NotRun),
                ..Default::default()
            },
            lowers: true,
            node: Some(measured(30.0)),
            bun: None,
            launch: None,
        };
        let fresh = super::assemble(&measurements, false).expect("a row");
        let text = serde_json::to_string(&measurements).expect("saved");
        let saved: super::Measurements = serde_json::from_str(&text).expect("read back");
        let again = super::assemble(&saved, false).expect("the same row");
        assert_eq!(
            (fresh.nts, fresh.cpp, fresh.llvm, fresh.node),
            (again.nts, again.cpp, again.llvm, again.node)
        );
        assert_eq!(again.nts, Some(10.0));
        assert!(matches!(
            saved.absences.jvm,
            Some(super::JvmAbsence::NotRun)
        ));
    }

    #[test]
    fn missing_optional_cpp_library_keeps_a_valid_row_and_its_reason() {
        let absent = "optional C++ libraries unavailable: missing; C++ column is --";
        let measurements = super::Measurements {
            workload: None,
            source_capture: None,
            hosts: None,
            shown: "optional-link-control".to_owned(),
            results: vec![
                Some(measured(1.0)),
                Some(measured(1.0)),
                None,
                Some(measured(1.0)),
            ],
            absences: super::Absences {
                cpp: Some(absent.to_owned()),
                ..Default::default()
            },
            lowers: true,
            node: Some(measured(1.0)),
            bun: Some(measured(1.0)),
            launch: None,
        };
        let json = serde_json::to_string(&measurements).expect("valid missing-reference row");
        let restored: super::Measurements =
            serde_json::from_str(&json).expect("valid missing-reference row");
        let row = super::assemble(&restored, false).expect("valid missing-reference row");
        assert!(row.cpp.is_none());
        assert_eq!(restored.absences.cpp.as_deref(), Some(absent));
        assert_eq!(row.nts, Some(1.0));
        assert_eq!(row.node, 1.0);
        assert_eq!(row.bun, Some(1.0));
        super::work_agrees(&row).expect("valid missing-reference row");
    }

    #[test]
    fn an_unmeasured_build_failure_also_fails_the_run() {
        let mut failed = Vec::new();
        assert!(
            super::accept_result::<()>(
                "broken-build",
                Err(anyhow::anyhow!("compiler failed")),
                &mut failed,
            )
            .is_none()
        );
        let error = super::require_valid_rows(&failed).expect_err("no silent success");
        assert!(error.to_string().contains("broken-build"));
    }

    #[test]
    fn the_expected_refusals_are_not_drift() {
        let rows: Vec<Row> = KNOWN.iter().map(|(case, _)| refused_row(case)).collect();
        assert_eq!(refusal_drift(&rows, KNOWN), None);
        let mut today: Vec<Row> = REFUSES_TODAY
            .iter()
            .map(|(case, _)| refused_row(case))
            .collect();
        today.push(row("fib"));
        assert_eq!(refusal_drift(&today, REFUSES_TODAY), None);
    }

    /// A case that starts refusing is a regression, and is named.
    #[test]
    fn a_new_refusal_is_named_as_a_regression() {
        let mut rows: Vec<Row> = KNOWN.iter().map(|(case, _)| refused_row(case)).collect();
        rows.push(refused_row("awfy-bounce"));
        let said = refusal_drift(&rows, KNOWN).expect("a new refusal is drift");
        assert!(said.contains("awfy-bounce"), "{said}");
        assert!(said.contains("regression"), "{said}");
    }

    /// And one that stops refusing has to come off the list, so the list cannot
    /// quietly become a description of the past.
    #[test]
    fn a_case_that_now_compiles_is_named_too() {
        let said = refusal_drift(&[row("fib")], KNOWN).expect("an empty refusal set is drift");
        assert!(said.contains("json-stringify-doc"), "{said}");
        assert!(said.contains("now compile"), "{said}");
    }

    /// **The count is the point.** A detector that fires on everything passes
    /// "some cases refuse"; this is the assertion that catches it, and it is
    /// the shape `6047805a` shipped without.
    #[test]
    fn every_case_refusing_is_drift_not_success() {
        let rows: Vec<Row> = ["absences", "accumulate", "array-from", "json-stringify-doc"]
            .iter()
            .map(|case| refused_row(case))
            .collect();
        let said = refusal_drift(&rows, KNOWN).expect("61 of 61 refusing is not a pass");
        assert!(said.contains("absences"), "{said}");
        assert!(said.contains("accumulate"), "{said}");
    }

    #[test]
    fn a_declared_but_undefined_entry_is_a_refusal() {
        let entry = vec!["work".to_owned()];
        let defined = "#include <stdint.h>\ndouble work(double v0);\ndouble work(double v0) {\n  return v0;\n}\n";
        let declared_only = "#include <stdint.h>\ndouble work(double v0);\n";
        assert_eq!(
            missing_entry(defined, &entry),
            None,
            "a body is a definition"
        );
        assert_eq!(
            missing_entry(declared_only, &entry),
            Some("work".to_owned()),
            "a prototype alone is not"
        );
    }

    /// A body is a body wherever the entry list points, and an *indented* line
    /// ending in `{` is a block inside some other function, not a definition.
    #[test]
    fn a_nested_block_is_not_a_definition() {
        let entry = vec!["work".to_owned()];
        // The line has to be one the guard actually decides: indented, ending
        // in `{`, and naming `work`. The first version of this fixture had no
        // such line -- it passed with the indentation check removed, which is a
        // test whose answer did not depend on the thing it was testing.
        let nested = "double other(double v) {\n  if (work(v)) {\n    return 1;\n  }\n}\n";
        assert_eq!(
            missing_entry(nested, &entry),
            Some("work".to_owned()),
            "a call to `work` inside another function does not define it"
        );
    }

    /// The negative control this change shipped without, and the bug it hid.
    ///
    /// `entry_points` appends `MODULE_INIT`, whose C spelling is
    /// `module__init`, so asking `missing_entry` for a definition of
    /// `module#init(` finds none and calls every case in the corpus refused.
    /// A full sweep reported it on `absences`, `accumulate` and `array-from`
    /// before anyone looked.
    #[test]
    fn the_module_init_root_is_not_a_driver_entry() {
        let entry = vec![
            "work".to_owned(),
            nts_core::hir::lower::MODULE_INIT.to_owned(),
        ];
        assert_eq!(driver_entries(&entry), vec!["work".to_owned()]);

        // And the whole question, asked the way `run_case` asks it: a healthy
        // program is not refused.
        let healthy = "double work(double v0);\ndouble work(double v0) {\n  return v0;\n}\nvoid module__init(void) {\n}\n";
        assert_eq!(missing_entry(healthy, &driver_entries(&entry)), None);
        assert_eq!(
            missing_entry(healthy, &entry),
            Some(nts_core::hir::lower::MODULE_INIT.to_owned()),
            "unfiltered, the root itself reads as a refusal -- which is the bug"
        );
    }

    /// The two shapes a naive substring test gets wrong.
    #[test]
    fn a_pointer_return_defines_and_a_longer_name_does_not() {
        let entry = vec!["work".to_owned()];
        let pointer = "NtsString *work(double v0) {\n  return 0;\n}\n";
        assert_eq!(
            missing_entry(pointer, &entry),
            None,
            "no space before the name"
        );
        let lookalike = "double nts_work(double v0) {\n  return v0;\n}\n";
        assert_eq!(
            missing_entry(lookalike, &entry),
            Some("work".to_owned()),
            "`nts_work` is not `work`"
        );
    }
}

#[path = "../../../compiler/test-support/scratch.rs"]
mod scratch;

#[cfg(test)]
const REPO_INPUT_MANIFEST_DEPTH: usize = 2;
#[cfg(test)]
#[allow(dead_code, reason = "the benchmark harness declares file inputs only")]
#[path = "../../../compiler/test-support/repo_input.rs"]
mod repo_input;

#[cfg(test)]
#[path = "../../../compiler/test-support/self_test.rs"]
mod self_test;
