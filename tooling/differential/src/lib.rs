//! Differential execution: the same TypeScript, compiled and interpreted, compared.
//!
//! # Why this is the foundation and not a nicety
//!
//! Every other test in this workspace asserts something *we* decided. The
//! end-to-end tests compare against expected values a person typed, which means
//! they test what that person thought to test. There is no oracle for "is this
//! what TypeScript means", and there is exactly one available: run the same
//! source on a JavaScript engine and see.
//!
//! That also turns every external corpus into a correctness suite. TypeScript's
//! own test cases check types, not answers; test262 assumes a runtime we do not
//! have. Neither is an oracle by itself. With this, both become one.
//!
//! # Comparing floating point
//!
//! By bit pattern, always. `printf("%.17g")` against `Number.prototype.toString`
//! disagrees about spelling, not value, and a comparison that has to know the
//! difference will eventually get it wrong. Bits also make the two cases that
//! matter most exact rather than approximate: `NaN` compares equal to `NaN`, and
//! `-0` does not compare equal to `0` — which is the whole reason the interval
//! domain tracks the sign of zero.
//!
//! Integer and boolean returns are widened to a double first. Both are exact
//! there, and one comparison rule beats three.
//!
//! # What it can time out on
//!
//! A pool value that lands in a loop bound. `fib(2147483648)` does not return,
//! and no analysis available here can tell which parameter is a bound. Reviewed
//! exclusions remove specific impossible tuples. The Node oracle must finish
//! its explicitly recorded full population under a CPU budget; a guard kill
//! or a missing row is not measured, never a smaller passing comparison.

use std::fmt::Write as _;
use std::ops::ControlFlow;

use anyhow::{Context, Result, bail};
use camino::{Utf8Path, Utf8PathBuf};
use check_report::{FailureKind, annotate, with_failure};
use nts_codegen_common::Backend;
use nts_core::hir::facts::Facts;
use nts_core::hir::{self, HirType};
use nts_frontend_ts::Frontend;

mod artifact_shadow;
mod call_activity;
pub mod case_costs;
pub mod check_report;
mod domains;
mod native_teardown;
mod objects;
mod oracle_coverage;
mod oracle_emit;
mod oracle_exclusions;
#[cfg(test)]
mod oracle_protocol_tests;
mod oracle_records;
mod oracle_run;
mod output;
mod source_contracts;
mod whole_program;

/// Inputs chosen to hit the places TypeScript and C disagree.
///
/// Zero with both signs, the `int32` and `uint32` boundaries either side, the
/// largest exact integer, a value that is whole but not small, fractions that
/// round in both directions, and `NaN`. Infinities are left out: they are
/// interesting and they are also how a counted loop becomes a hang.
const POOL: &[f64] = &[
    0.0,
    -0.0,
    1.0,
    -1.0,
    2.0,
    3.0,
    0.5,
    -0.5,
    1.5,
    -1.5,
    3.7,
    -3.7,
    7.0,
    27.0,
    100.0,
    255.0,
    256.0,
    1_000.0,
    4_096.0,
    65_535.0,
    2_147_483_647.0,
    -2_147_483_648.0,
    2_147_483_648.0,
    4_294_967_295.0,
    9_007_199_254_740_991.0,
    -9_007_199_254_740_991.0,
    1e-8,
    12_345.0,
    f64::NAN,
];

/// What the other parameters hold while one of them sweeps the pool.
///
/// Small, whole and positive, because a parameter that is not the one under test
/// is most often a loop bound and this is the value least likely to hang.
const QUIET: f64 = 3.0;

/// Reviewed per-arm CPU calibration, regenerated from complete verified calls.
const CALL_BUDGETS: &str =
    include_str!("../../../results/differential-call-costs/calibration.json");

fn call_limits(backend: Backend) -> Result<call_activity::Limits> {
    let profile: serde_json::Value = serde_json::from_str(CALL_BUDGETS)?;
    let arm = if backend != Backend::Jvm && address_sanitized() {
        "sanitized"
    } else {
        backend.name()
    };
    let cpu_seconds = profile["arms"][arm]["allowance_seconds"]
        .as_f64()
        .context("missing calibrated compiled-call CPU allowance")?;
    let idle = profile["idle_seconds"]
        .as_u64()
        .context("missing compiled-call inactivity allowance")?;
    Ok(call_activity::Limits {
        cpu_seconds,
        idle: std::time::Duration::from_secs(idle),
    })
}

/// How much address space either side may claim, in bytes.
///
/// The pool above is deliberately hostile and no analysis here can tell which
/// parameter is a loop bound -- that is already said of *time*, and memory is
/// the same hazard through a different door: `selfCycle(9007199254740991)`
/// allocates once per iteration, so it exhausts a machine long before twenty
/// seconds are up.
///
/// Bounding it is not a nicety. Unbounded, the outcome depends on how much RAM
/// the machine has: where `malloc` fails early the runtime declines the case
/// and the run continues, and where it succeeds the kernel's OOM killer picks a
/// victim -- which on a large machine was the *harness*, and on occasion the
/// terminal that started it. The same suite passed on a 16GB laptop and took
/// down a 32GB desktop.
///
/// Two gigabytes is far more than any example needs and far less than a
/// runaway wants, so it separates the two without tuning.
const MEMORY_MB: u64 = 2048;

/// What a compiled program maps of [`MEMORY_MB`] before it asks for anything:
/// its image, the C library, its stack and the runtime's first blocks -- 7 to
/// 24 MB measured (`VmSize`, three bench programs, 2026-10-22), with room.
///
/// Under `--as` the largest allocation a program can make is the bound less
/// these, so `new ArrayBuffer(4, { maxByteLength: 2 ** 31 - 1 })` fails there
/// and in node alike. The sanitized run cannot bound address space (see
/// [`bounded_native`]) and bounds each allocation instead, at the size `--as`
/// leaves one.
const PROGRAM_MAPS_MB: u64 = 32;

/// A compiled arm's child, bounded in both dimensions.
///
/// The oracle has its own CPU budget and generous wall hang guard: its promised
/// coverage must not shrink when the machine is loaded. These compiled arms
/// retain their existing timeout/refusal accounting. `prlimit` and `timeout`
/// apply the bounds to the child and its descendants.
///
/// **And no core file.** A case the compiled program declines ends it by
/// `abort` -- that is the program answering, not crashing -- and each one had
/// `systemd-coredump` capture, compress and store a core: 52,596 in one day of
/// checks, most of them `nts check` binaries under `outcomes` and `agree`, on
/// the measurement CPUs as readily as anywhere else. With the limit at 0 it
/// still records the crash and stores nothing; the signal is unchanged.
fn bounded(program: &str) -> std::process::Command {
    let mut command = std::process::Command::new("prlimit");
    command
        .arg(format!("--as={}", MEMORY_MB << 20))
        .arg("--core=0")
        .arg(program);
    command
}

/// Whether the compiled program is built under `AddressSanitizer`:
/// `NTS_SANITIZE=address`, which `outcomes/` asks for with `// sanitizer:
/// address`.
///
/// It is what turns a reference released once too often into a report rather
/// than a value read back by luck. Under counting the runtime recycles a freed
/// block (`NTS_RECYCLES` in `nts_runtime.c`), so a read through a dangling
/// pointer usually finds what was there, and nothing disagrees. Under the
/// sanitizer every block comes from `malloc` and goes back to it, so the read
/// is caught: a thrown object released once too many after `nts_raise` read as
/// itself here until the sanitizer said `heap-use-after-free`. Build mode had
/// this already. A check reaches what build mode cannot, a raising copy among
/// them, so it needs it too.
fn address_sanitized() -> bool {
    std::env::var("NTS_SANITIZE").is_ok_and(|value| value == "address")
}

/// The compiled program, bounded as [`bounded`] bounds it, except in address
/// space under the sanitizer: `AddressSanitizer` reserves terabytes of shadow
/// memory up front, which a two-gigabyte `--as` refuses before `main` runs.
/// Its resident memory is bounded instead, time still bounds it, and its own
/// leak report is off -- what a counted
/// program still holds is this harness's question (`growth`), asked the same
/// way with or without the sanitizer.
fn bounded_native(program: &str) -> std::process::Command {
    if !address_sanitized() {
        return bounded(program);
    }
    let mut command = std::process::Command::new("prlimit");
    // The bound in the dimension the sanitizer leaves usable: its own limit on
    // resident memory, at the size `--as` gives an unsanitized run. Without it
    // a runaway was unbounded here alone -- one `check` reached 6.2 GB and the
    // OOM killer ended the whole run, which printed no verdict (2026-10-22).
    //
    // And an allocation it cannot satisfy answers NULL, as `malloc` does: the
    // runtime turns that into the RangeError a program can catch, where the
    // sanitizer's own default ends the process. `typed-array-aliasing` asks
    // for an impossible buffer on purpose, and was a wrong answer here alone.
    //
    // "Cannot satisfy" at the size `--as` would refuse, too. Resident memory
    // alone let an untouched `calloc(2 ** 31 - 1)` succeed here, which `--as`
    // refuses unsanitized and node refuses beside it: `trackingFollowsAResize`
    // answered 302 where node threw (CompilerHelper, 2026-10-22).
    command.arg("--core=0").arg(program).env(
        "ASAN_OPTIONS",
        format!(
            "detect_leaks=0:allocator_may_return_null=1:hard_rss_limit_mb={MEMORY_MB}:\
                 max_allocation_size_mb={}",
            MEMORY_MB - PROGRAM_MAPS_MB
        ),
    );
    command
}

/// A working directory that removes itself.
///
/// # Why this is a guard rather than a call at the end
///
/// Every run of this harness writes a program, a runtime, a driver and a linked
/// binary into a fresh directory, and `check` has a dozen early returns -- a
/// program that does not typecheck, a backend that declines a function, clang
/// rejecting a module. A `remove_dir_all` at the bottom is reached by none of
/// them.
///
/// Left uncleaned, these accumulated to **twelve gigabytes** on a machine where
/// `/tmp` is a 16G tmpfs. That is not disk: it is RAM taken away from whatever
/// else is running, including a benchmark run's working set, and it varies over
/// the run as directories come and go. `javac` failing with
/// `Disk quota exceeded` is how it was found, which is a long way from the
/// cause.
///
/// `NTS_KEEP_TEMP=1` keeps it, because the emitted program and the linked
/// binary are exactly what somebody debugging a disagreement wants to look at.
struct Scratch {
    path: Utf8PathBuf,
}

impl Scratch {
    fn holding(path: Utf8PathBuf) -> Self {
        Self { path }
    }

    fn for_check() -> Result<Self> {
        static CHECKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = Utf8PathBuf::from_path_buf(std::env::temp_dir())
            .map_err(|path| anyhow::anyhow!("temp dir is not utf-8: {}", path.display()))?
            .join(format!(
                "nts-check-{}-{}",
                std::process::id(),
                CHECKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
        std::fs::create_dir_all(&path).with_context(|| format!("creating {path}"))?;
        Ok(Self::holding(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if std::env::var_os("NTS_KEEP_TEMP").is_some() {
            eprintln!("  kept {} (NTS_KEEP_TEMP)", self.path);
            return;
        }
        let _ = remove_snapshot(&self.path);
    }
}

// Published mirror directories are read-only while children execute. Cleanup
// owns this root, makes only its directories writable, and never follows links.
fn remove_snapshot(path: &Utf8Path) -> Result<()> {
    fn writable(path: &Utf8Path) -> Result<()> {
        if !std::fs::symlink_metadata(path)?.is_dir() {
            return Ok(());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mut permissions = std::fs::metadata(path)?.permissions();
            permissions.set_mode(permissions.mode() | 0o700);
            std::fs::set_permissions(path, permissions)?;
        }
        for entry in std::fs::read_dir(path)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                let child = Utf8PathBuf::from_path_buf(entry.path()).map_err(|path| {
                    anyhow::anyhow!("snapshot cleanup path is not utf-8: {}", path.display())
                })?;
                writable(&child)?;
            }
        }
        Ok(())
    }
    if !path.exists() {
        return Ok(());
    }
    writable(path)?;
    std::fs::remove_dir_all(path)?;
    Ok(())
}

/// A function this can drive, and the shape of its signature.
///
/// The types are kept rather than assumed. Declaring everything as
/// `double f(double)` and letting the linker sort it out reads a `bool` return
/// as whatever eight bytes happen to be in the return register, which produced a
/// page of disagreements that were entirely this harness's fault.
#[derive(Clone)]
struct Testable {
    name: String,
    /// The published source name and the emitted ABI symbol can differ.
    binding: Option<String>,
    returns: HirType,
    /// What a null result stands for (`Func::result_absent`): the driver prints
    /// `null` for a `string | null` export's null pointer, and `undefined`
    /// otherwise, where it printed `undefined` for both.
    result_absent: nts_core::hir::Absent,
    params: Vec<(HirType, Facts)>,
    input_pools: Option<Vec<Vec<f64>>>,
    excluded_tuples: Vec<Vec<u64>>,
}

impl Testable {
    fn binding(&self) -> &str {
        self.binding.as_deref().unwrap_or(&self.name)
    }

    fn tuples(&self) -> Vec<Vec<f64>> {
        self.input_pools.as_ref().map_or_else(
            || tuples(&self.params),
            |pools| tuples_from_pools(pools, &self.params),
        )
    }
}

/// The numeric representation's bounds, independently of source declarations.
/// A literal or enum annotation is admission metadata, never a value proof.
fn input_representation(ty: &HirType) -> Option<Facts> {
    match ty {
        // Both float representations include infinities. The exact round trip
        // below excludes finite f64 values a float32 cannot preserve.
        HirType::Float { bits: 32 | 64 } => Some(Facts::TOP),
        HirType::Int { bits, signed } if (1..=64).contains(bits) => {
            let power = i32::from(*bits) - i32::from(*signed);
            let limit = 2.0_f64.powi(power);
            // Above 2^53, limit - 1 rounds back to the excluded limit.
            let high = if power > 53 {
                limit.next_down()
            } else {
                limit - 1.0
            };
            Some(Facts::new(
                if *signed { -limit } else { 0.0 },
                high,
                true,
                false,
                false,
            ))
        }
        _ => None,
    }
}

/// Every generated argument must survive its ABI without changing value.
#[allow(clippy::cast_possible_truncation)]
fn input_fits(ty: &HirType, value: f64) -> bool {
    input_representation(ty).is_some_and(|facts| facts.contains(value))
        && (!matches!(ty, HirType::Float { bits: 32 })
            || value.is_nan()
            || f64::from(value as f32).to_bits() == value.to_bits())
}

/// Sweep the representation, including values outside literal/enum claims.
/// Keep declaration endpoints as extra samples, never as a filter. Only an
/// explicit workload-domain sidecar may narrow generated TypeScript inputs.
fn inputs(ty: &HirType, known: Facts) -> Vec<f64> {
    if is_string(ty) {
        // An index into `STRINGS`, carried as a double so that one tuple type
        // serves both kinds of parameter. Which pool a slot draws from is
        // decided by its type, at every point that reads it.
        return (0..STRINGS.len())
            .map(|at| f64::from(u32::try_from(at).unwrap_or(0)))
            .collect();
    }
    if matches!(ty, HirType::Bool) {
        return vec![0.0, 1.0];
    }
    let mut values: Vec<f64> = POOL
        .iter()
        .copied()
        .filter(|value| input_fits(ty, *value))
        .collect();
    for edge in [known.lo, known.hi] {
        if edge.is_finite()
            && input_fits(ty, edge)
            && !values.iter().any(|value| value.to_bits() == edge.to_bits())
        {
            values.push(edge);
        }
    }
    values
}

/// How a type is spelled in C.
/// The C spelling of a type, for the harness's own declarations.
///
/// Exhaustive, with no catch-all. It ended in `_ => "double"`, and when
/// `Promise` arrived that quietly declared an `async` function as returning a
/// number -- a pointer marshalled as a double, which clang accepted at the
/// declaration and rejected only where the two met. A default that is right for
/// its neighbours is wrong for the newcomer, and the newcomer is exactly what
/// nobody is looking at.
fn c_type(ty: &HirType) -> String {
    match ty {
        HirType::PossiblyUndefined(payload) => {
            nts_core::hir::possibly_undefined::Payload::new((**payload).clone())
                .expect("verified optional payload")
                .native_name()
        }
        HirType::NativePointer(name) => return name.pointer_type(),
        HirType::Managed(nts_core::hir::ManagedType::String) => "NtsString *",
        // Same as the map below: the harness generates calls from scalar
        // signatures and cannot make a symbol, so this is here to be right
        // rather than to be reached.
        HirType::Managed(nts_core::hir::ManagedType::Symbol) => "NtsSymbol *",
        HirType::Managed(nts_core::hir::ManagedType::Date) => "NtsDate *",
        HirType::Managed(nts_core::hir::ManagedType::RegExp) => "NtsRegExp *",
        HirType::Managed(nts_core::hir::ManagedType::Region) => "NtsHeader *",
        // `emit.rs`'s spelling; never a scalar signature's, so here to be right.
        HirType::Managed(nts_core::hir::ManagedType::BoxedBigInt) => "NtsBigIntBox *",
        HirType::Managed(nts_core::hir::ManagedType::Buffer) => "NtsBuffer *",
        HirType::Managed(
            nts_core::hir::ManagedType::View(_) | nts_core::hir::ManagedType::AnyView,
        ) => "NtsView *",
        HirType::Managed(nts_core::hir::ManagedType::DataView) => "NtsDataView *",
        // As with the promise below: the harness never drives one, because it
        // generates calls from scalar signatures, so this is here to be right
        // rather than to be reached.
        HirType::Managed(
            nts_core::hir::ManagedType::Map(_, _)
            | nts_core::hir::ManagedType::Table(_, _)
            | nts_core::hir::ManagedType::Set(_),
        ) => "NtsMap *",
        HirType::Bool => "bool",
        // The runtime's struct. The differential never drives one directly --
        // it generates calls from scalar signatures -- so this appears only
        // where an erased value is somewhere else in a compiled program.
        HirType::Erased => "NtsValue",
        // The harness drives scalar signatures and a `bigint` is not one it can
        // generate a value for, so this is here to be right rather than to be
        // reached.
        HirType::BigInt => "__int128",
        HirType::Int { bits: 8, signed } => {
            if *signed {
                "int8_t"
            } else {
                "uint8_t"
            }
        }
        HirType::Int { bits: 16, signed } => {
            if *signed {
                "int16_t"
            } else {
                "uint16_t"
            }
        }
        HirType::Int { bits: 64, signed } => {
            if *signed {
                "int64_t"
            } else {
                "uint64_t"
            }
        }
        HirType::Int { signed, .. } => {
            if *signed {
                "int32_t"
            } else {
                "uint32_t"
            }
        }
        HirType::Float { bits: 32 } => "float",
        HirType::Float { .. } => "double",
        // An `async` function hands back the fixed runtime type whatever it
        // settles with; `nts_check_show_settled` reads the payload out.
        //
        // **Every name this harness puts in scope carries `nts_check_`.**
        // They were `show`, `show_string`, `show_settled` and a local
        // `held`, and the harness `#include`s `program.h` -- so a program
        // exporting a function called `held` could not be checked at all.
        // `tests/programs/promise-with-resolvers` had one, and clang answered
        // `called object type 'NtsPromise *' is not a function`, which is
        // a sentence about the harness pointed at the program. It fails
        // loudly rather than answering wrongly, so this is about the
        // message rather than the result -- but the message named the
        // wrong file.
        HirType::Managed(nts_core::hir::ManagedType::Promise(_)) => "NtsPromise *",
        // Neither is drivable -- `drivable` gates what reaches here -- but a
        // wrong *spelling* would be a wrong C declaration rather than a
        // refusal, so they are named rather than defaulted.
        HirType::Managed(
            nts_core::hir::ManagedType::Array(_) | nts_core::hir::ManagedType::Template,
        ) => "NtsArray *",
        HirType::Managed(nts_core::hir::ManagedType::Object(_)) => "void *",
        HirType::Void | HirType::Never => "void",
    }
    .to_owned()
}

/// What a check measures.
enum Population {
    /// The recorded per-call population.
    Calls(oracle_coverage::Coverage),
    /// A population of cases no oracle row names yet: the compiled program
    /// runs and reports what it decides alone, and nothing is compared with
    /// node until the full check records it ([`compiled_alone`]).
    Pending(check_report::Pending),
    /// No case to call: the source is compared as a whole program.
    Program(oracle_coverage::ProgramCoverage),
}

/// The recorded oracle population a check measures, or the report of one that
/// measures nothing: a source whose `no-oracle` row is its exception. A source
/// with cases whose fixture has no oracle record yet is pending: it is not
/// compared with node at landing, but its compiled run still reports what the
/// program decides alone ([`Population::Pending`]); the full check records its
/// population, and compares it from then on. A pending whole program is a
/// [`Population::Program`]: `whole_program::check` applies its compile-time
/// declines before it answers pending.
fn population(
    entry: &Utf8Path,
    backend: Backend,
    testable: &[Testable],
    refusals: &[check_report::Refusal],
) -> Result<ControlFlow<Report, Population>> {
    let resolution = oracle_coverage::resolve(entry, backend, testable).map_err(|error| {
        with_failure(
            error,
            FailureKind::OracleCoverage,
            refusals.to_vec(),
            oracle_coverage::root_and_source(entry).map(|(_, source)| source),
        )
    })?;
    let nothing = Report {
        refusals: refusals.to_vec(),
        ..Report::default()
    };
    Ok(match resolution {
        oracle_coverage::Resolution::Pending(pending) => {
            ControlFlow::Continue(Population::Pending(pending))
        }
        oracle_coverage::Resolution::Recorded(_) if testable.is_empty() => {
            ControlFlow::Break(nothing)
        }
        oracle_coverage::Resolution::Recorded(coverage) => {
            ControlFlow::Continue(Population::Calls(coverage))
        }
        oracle_coverage::Resolution::Program(program) => {
            ControlFlow::Continue(Population::Program(program))
        }
    })
}

/// Compile a program, run it, run the same source on node, and compare.
///
/// The caller supplies the project's configured frontend, including its
/// generated bindings and source transforms.
///
/// # Errors
///
/// If the program does not typecheck, does not lower, does not compile, or the
/// two sides disagree.
pub fn check(tsconfig: &Utf8Path, source: &mut Frontend) -> Result<Report> {
    check_with_oracle(tsconfig, source, None)
}

/// Check using the batch owner's completed oracle, or prepare a singleton.
///
/// # Errors
///
/// Returns an instrument error if the supplied manifest is incomplete, stale,
/// or does not match this binary's embedded oracle and current project.
pub fn check_with_oracle(
    tsconfig: &Utf8Path,
    source: &mut Frontend,
    oracle_manifest: Option<&Utf8Path>,
) -> Result<Report> {
    let _trace_session = case_costs::session(tsconfig);
    let backend = Backend::from_environment()?;
    let check = prepare_check(tsconfig, source, backend)?;
    let testable = &check.testable;
    let refusals: Vec<check_report::Refusal> =
        check.prepared.diagnostics.iter().map(Into::into).collect();
    let coverage = match population(&check.entry, backend, testable, &refusals)? {
        ControlFlow::Continue(Population::Calls(coverage)) => coverage,
        ControlFlow::Continue(Population::Pending(pending)) => {
            return compiled_alone(
                &check,
                backend,
                pending,
                oracle_manifest,
                tsconfig,
                refusals,
            );
        }
        ControlFlow::Continue(Population::Program(program)) => {
            return whole_program::check(
                &check,
                backend,
                tsconfig,
                &program,
                oracle_manifest,
                refusals,
            );
        }
        ControlFlow::Break(report) => {
            return compared_nothing(report, oracle_manifest, &check.entry, tsconfig);
        }
    };

    let dir = Scratch::for_check()?;
    let dir = &dir.path;

    let compiled = source_contracts::compiled(testable, &check.prepared.program);
    let supplied_oracle = oracle_manifest
        .map(|manifest| oracle_emit::read_prepared(manifest, &check.entry, tsconfig))
        .transpose()
        .map_err(|error| annotate(error, FailureKind::OracleExecution))?;
    let oracle =
        output::Oracle::prepare(&check, dir, tsconfig, &compiled, &coverage, supplied_oracle)
            .map_err(|error| annotate(error, FailureKind::OracleExecution))?;
    let provisional = (|| -> Result<Report> {
        let Compiled {
            native,
            refused,
            unavailable,
            aborts,
            timeouts,
        } = run_compiled(dir, &check, backend, &compiled)?;
        let engine = case_costs::measure("oracle.total", || oracle.run(testable))
            .map_err(|error| annotate(error, FailureKind::OracleExecution))?;
        let approximate = nts_core::hir::builtin::approximating(&check.prepared.program);
        let output_comparison = oracle
            .compare(&native, &engine, &aborts)
            .map_err(|error| annotate(error, FailureKind::OracleExecution))?;
        let mut report = report(&native, &engine, testable, &refused, &approximate, false);
        report.disagreements.extend(output_comparison.disagreements);
        report.refused -= output_comparison.rejected_declines;
        report.checked += output_comparison.rejected_declines;
        report.unavailable = unavailable;
        report.node_received = engine.results.len();
        report.refusals = refusals;
        report.aborts = aborts;
        report.timeouts = timeouts;
        report.incomplete.clone_from(&native.incomplete);
        // A timed-out case still has to leave a gap on this side so the node side
        // trims to match by index -- so it goes into `refused` for *alignment* and
        // comes back out of the count, which is a different question. Reporting it
        // as both is how it read before: one line saying the program declined and
        // one saying it ran out of time, about the same case.
        report.refused = report.refused.saturating_sub(timeouts);
        Ok(report)
    })();
    // An execution error does not bypass the complete original-fact replay.
    // A changed snapshot takes precedence over any provisional program result.
    oracle
        .finish()
        .map_err(|error| annotate(error, FailureKind::OracleExecution))?;
    let report = provisional?;
    oracle_coverage::improvement(&check.entry, &coverage)?;
    case_costs::event(
        serde_json::json!({"event":"report", "functions":report.functions, "checked":report.checked, "expected":report.expected, "refused":report.refused, "timeouts":report.timeouts, "aborts":report.aborts.len(), "disagreements":report.disagreements.len()}),
    );
    Ok(report)
}

/// What the compiled side of a check decided alone, before any comparison:
/// the cases with no compiled binding, those the program declined at run time,
/// aborted on or did not finish, and what it answered. None of it depends on
/// node or on an oracle record, so a pending source reports it too.
struct Compiled {
    native: Run,
    /// Source-plan indices of the cases the compiled side did not answer: no
    /// binding, a runtime decline, or a timeout, which stays here for
    /// alignment and is counted on its own in `timeouts`.
    refused: Vec<usize>,
    /// Cases with no compiled binding, included in `refused`.
    unavailable: usize,
    aborts: Vec<String>,
    /// Cases the program did not finish in time. Counted rather than filed as
    /// declines, because those are different facts; see `stopped_with`.
    timeouts: usize,
}

/// Build and run the compiled cases, and place what they declined on the
/// source plan's indices.
fn run_compiled(
    dir: &Utf8Path,
    check: &PreparedCheck,
    backend: Backend,
    compiled: &[Testable],
) -> Result<Compiled> {
    let (execution_indices, mut refused) = source_contracts::alignment(&check.testable, compiled)?;
    let unavailable = refused.len();
    let mut runtime_refused = Vec::new();
    let mut aborts = Vec::new();
    let mut timeouts = 0usize;
    // Which lane runs. The JVM is a sibling rather than a third arm of
    // `render`, because a JVM program is a directory of classes driven by
    // `java` -- a different artifact *and* a different runner, where C and
    // LLVM differ only in what they hand the same linker.
    let mut native = if compiled.is_empty() {
        Run {
            results: Vec::new(),
            output: output::Printed::default(),
            segments: Vec::new(),
            thrown: Vec::new(),
            declined: 0,
            incomplete: Vec::new(),
        }
    } else {
        let execute = match backend {
            Backend::Jvm => run_jvm,
            Backend::C | Backend::Llvm => run_native,
        };
        execute(
            dir,
            check.program(),
            compiled,
            &mut runtime_refused,
            &mut aborts,
            &mut timeouts,
        )
        .map_err(|error| annotate(error, FailureKind::Execution))?
    };
    refused.extend(
        runtime_refused
            .into_iter()
            .map(|index| execution_indices[index]),
    );
    for (index, _) in &mut native.thrown {
        *index = execution_indices[*index];
    }
    refused.sort_unstable();
    Ok(Compiled {
        native,
        refused,
        unavailable,
        aborts,
        timeouts,
    })
}

/// A source with cases to call that no oracle row names yet.
///
/// Node does not run and nothing is compared until the full check records the
/// population, so the report promises no count. But a runtime decline, a call
/// with no compiled binding, an abort and a timeout are decided by the
/// compiled program alone, whatever node answers: the report carries them, so
/// the landing that adds the source judges them, as it will once recorded,
/// rather than the records commit after it. A compiled throw node answers
/// becomes a disagreement once recorded; either way that case cannot agree.
fn compiled_alone(
    check: &PreparedCheck,
    backend: Backend,
    pending: check_report::Pending,
    oracle_manifest: Option<&Utf8Path>,
    tsconfig: &Utf8Path,
    refusals: Vec<check_report::Refusal>,
) -> Result<Report> {
    let report = Report {
        refusals,
        pending: Some(pending),
        ..Report::default()
    };
    let report = compared_nothing(report, oracle_manifest, &check.entry, tsconfig)?;
    let scratch = Scratch::for_check()?;
    let compiled = source_contracts::compiled(&check.testable, &check.prepared.program);
    let run = run_compiled(&scratch.path, check, backend, &compiled)?;
    Ok(Report {
        functions: check.testable.len(),
        expected: results(&check.testable).len(),
        // The declines alone: `run.refused` also holds the alignment gaps
        // after an abort or a timeout, which are not declines.
        refused: run.unavailable + run.native.declined,
        unavailable: run.unavailable,
        aborts: run.aborts,
        timeouts: run.timeouts,
        incomplete: run.native.incomplete,
        ..report
    })
}

/// A report that compared nothing, once a supplied oracle image's original
/// facts have been replayed: an unused image still proves it was not stale.
fn compared_nothing(
    report: Report,
    oracle_manifest: Option<&Utf8Path>,
    entry: &Utf8Path,
    tsconfig: &Utf8Path,
) -> Result<Report> {
    if let Some(manifest) = oracle_manifest {
        let prepared = oracle_emit::read_prepared(manifest, entry, tsconfig)
            .map_err(|error| annotate(error, FailureKind::OracleExecution))?;
        oracle_emit::finish_snapshot(&prepared)
            .map_err(|error| annotate(error, FailureKind::OracleExecution))?;
    }
    Ok(report)
}

struct PreparedCheck {
    snapshot: nts_semantic_schema::SemanticSnapshot,
    prepared: hir::Prepared,
    entry: Utf8PathBuf,
    testable: Vec<Testable>,
    teardown: Option<String>,
}

struct CheckProgram<'a> {
    program: &'a hir::Program,
    sources: &'a [nts_diagnostics::SourceFile],
    teardown: Option<&'a str>,
}

impl PreparedCheck {
    fn program(&self) -> CheckProgram<'_> {
        CheckProgram {
            program: &self.prepared.program,
            sources: &self.snapshot.sources,
            teardown: self.teardown.as_deref(),
        }
    }
}

struct CasePopulation {
    entry: Utf8PathBuf,
    testable: Vec<Testable>,
    exclusions: oracle_exclusions::Policy,
    input_domain: Option<domains::RecordedDomain>,
    source_exports: Vec<String>,
}

fn prepare_check(
    tsconfig: &Utf8Path,
    source: &mut Frontend,
    backend: Backend,
) -> Result<PreparedCheck> {
    let provider = match backend {
        Backend::Jvm => nts_codegen_common::provider::host_gc("jvm", counting())
            .map_err(anyhow::Error::msg)
            .map_err(|error| annotate(error, FailureKind::Preparation))?,
        Backend::C | Backend::Llvm => {
            if counting() {
                hir::Memory::ReferenceCounting
            } else {
                hir::Memory::NoGc
            }
        }
    };
    let snapshot = capture(tsconfig, source)?;
    let population =
        case_population(&snapshot).map_err(|error| annotate(error, FailureKind::SourcePlan))?;
    // Reference counting compiles the program *and* the runtime for it. Both
    // halves matter and they have to agree: the provider decides what the
    // compiler emits, not only what the runtime does with it, so selecting one
    // without the other compares a program that never releases against an
    // allocator that expects it to. Hence [`counting`], asked here and at the
    // runtime's defines, and nowhere else.
    let options = pool_options(backend, provider);
    let raw = case_costs::measure("lower", || {
        hir::RawProgram::lower(&snapshot, options.entry_files, options.foreign)
    });
    let mut prepared = match case_costs::measure("prepare", || {
        raw.into_prepared(&hir::PreparationOptions::from(&options))
    }) {
        Ok(prepared) => prepared,
        Err(unprepared) => {
            return Err(annotate(
                anyhow::anyhow!(unprepared.render(&snapshot.sources)),
                FailureKind::Preparation,
            ));
        }
    };
    let mismatches =
        nts_codegen_common::provider::host_gc_diagnostics(&prepared.program, backend.name());
    if !mismatches.is_empty() {
        for diagnostic in &mismatches {
            eprintln!(
                "{}",
                nts_diagnostics::diagnostic_line(&snapshot.sources, diagnostic)
            );
        }
        return Err(check_report::declined(
            format!(
                "{} HostGc preparation declined counting markers",
                backend.name()
            ),
            &mismatches,
        ));
    }
    for diagnostic in &prepared.diagnostics {
        eprintln!(
            "  refused: {}",
            nts_diagnostics::diagnostic_line(&snapshot.sources, diagnostic)
        );
    }

    let CasePopulation {
        entry,
        testable,
        exclusions,
        ..
    } = population;
    let excluded = testable
        .iter()
        .map(|one| {
            one.tuples()
                .iter()
                .filter(|tuple| oracle_exclusions::matches(tuple, &one.excluded_tuples))
                .count()
        })
        .sum::<usize>();
    if excluded > 0 {
        eprintln!(
            "excluded {excluded} workload tuple(s); see tooling/differential/oracle-exclusions.json"
        );
        case_costs::event(
            serde_json::json!({"event":"oracle.exclusions", "fixture":exclusions.fixture, "excluded":excluded, "policy_version":1}),
        );
    }

    case_costs::event(serde_json::json!({"event":"population", "functions":testable.len()}));
    let teardown = if provider == hir::Memory::ReferenceCounting {
        native_teardown::install(&mut prepared.program)
    } else {
        None
    };
    Ok(PreparedCheck {
        snapshot,
        prepared,
        entry,
        testable,
        teardown,
    })
}

fn capture(
    tsconfig: &Utf8Path,
    source: &mut Frontend,
) -> Result<nts_semantic_schema::SemanticSnapshot> {
    let snapshot = case_costs::measure("capture", || source.snapshot_for_compilation(tsconfig))
        .map_err(|error| annotate(error.into(), FailureKind::Capture))?;
    if snapshot.has_errors() {
        for diagnostic in &snapshot.diagnostics {
            eprintln!(
                "{}",
                nts_diagnostics::diagnostic_line(&snapshot.sources, diagnostic)
            );
        }
        return Err(with_failure(
            anyhow::anyhow!("the program does not typecheck"),
            FailureKind::Typecheck,
            snapshot
                .diagnostics
                .iter()
                .map(|diagnostic| {
                    check_report::Refusal::at(diagnostic, check_report::RefusalStage::Typecheck)
                })
                .collect(),
            None,
        ));
    }

    Ok(snapshot)
}

/// Capture the source population and its Node driver without lowering bodies.
/// The checker signatures, selection and case generation are shared with
/// [`check`]; backend refusals cannot change which Node calls are measured.
///
/// # Errors
///
/// Returns capture and source-contract errors, independently of body refusals.
pub fn oracle_plan(
    tsconfig: &Utf8Path,
    source: &mut Frontend,
    backend: Backend,
) -> Result<serde_json::Value> {
    oracle_plan_naming(tsconfig, source, backend, |_| Ok(()))
}

/// The entry module a plan is for, as the capture found it.
#[derive(Debug, serde::Serialize)]
pub struct PlanEntry {
    /// The entry module, absolute.
    pub entry: Utf8PathBuf,
    /// The source a record names it by, when it is a fixture's.
    pub source: Option<String>,
}

/// [`oracle_plan`], telling `named` its entry as soon as the capture finds it,
/// before the population is planned: a planner stopped at its CPU bound has
/// still named the entry its budget is for.
///
/// # Errors
///
/// As [`oracle_plan`], and whatever `named` returns.
pub fn oracle_plan_naming(
    tsconfig: &Utf8Path,
    source: &mut Frontend,
    backend: Backend,
    named: impl FnOnce(&PlanEntry) -> Result<()>,
) -> Result<serde_json::Value> {
    let snapshot = capture(tsconfig, source)?;
    let entry = entry_module(&snapshot)?.canonicalize_utf8()?;
    named(&PlanEntry {
        source: corpus_source(&entry),
        entry,
    })?;
    let checked = case_population(&snapshot)?;
    let (cases, signature) = oracle_population(&checked.testable);
    let key = oracle_case_key(backend, &cases, &signature)?;
    let absolute = checked.entry.canonicalize_utf8()?;
    let mut plan = serde_json::json!({"version":2,"backend":backend.name(),
        "source":corpus_source(&absolute),"source_digest":oracle_coverage::source_digest(&absolute)?,
        "entry":absolute,"tsconfig":tsconfig.canonicalize_utf8()?,"seed":null,
        "generator_version":1,"generator_digest":oracle_generator_digest(),
        "case_key":key,"case_count":cases.len(),"cases":cases,"signature":signature,
        "source_exports":checked.source_exports,
        "driver":driver(&format!("file://{absolute}"), &checked.testable, Engine::Node)});
    if let Some(domain) = checked.input_domain {
        plan["input_domain"] = serde_json::to_value(domain)?;
    }
    Ok(plan)
}

fn oracle_population(testable: &[Testable]) -> (Vec<String>, Vec<serde_json::Value>) {
    let cases = interleaved(testable)
        .into_iter()
        .map(|(one, at, tuple)| format!("{} {at} {tuple:?}", one.name))
        .collect::<Vec<_>>();
    let signature = testable
        .iter()
        .map(|one| {
            serde_json::json!({"name":one.name, "returns":format!("{:?}",one.returns),
            "absent":format!("{:?}",one.result_absent),
            "params":one.params.iter().map(|(ty,_)|format!("{ty:?}")).collect::<Vec<_>>()})
        })
        .collect::<Vec<_>>();
    (cases, signature)
}

fn oracle_generator_digest() -> String {
    // Hash the pool policy, not unrelated checker implementation. The ordered
    // actual population and signature are also in every key, so a changed
    // generator result always needs an explicit new record.
    let policy = serde_json::json!({"version":1,"pool_bits":POOL.iter().map(|n|n.to_bits()).collect::<Vec<_>>(),
        "quiet_bits":QUIET.to_bits(),"strings":STRINGS,
        "exclusions":include_str!("../oracle-exclusions.json")});
    format!(
        "{:032x}",
        xxhash_rust::xxh3::xxh3_128(policy.to_string().as_bytes())
    )
}

fn oracle_case_key(
    backend: Backend,
    cases: &[String],
    signature: &[serde_json::Value],
) -> Result<String> {
    let bytes = serde_json::to_vec(&serde_json::json!({"backend":backend.name(),
        "generator":oracle_generator_digest(),"cases":cases,"signature":signature}))?;
    Ok(format!("{:032x}", xxhash_rust::xxh3::xxh3_128(&bytes)))
}

fn corpus_source(entry: &Utf8Path) -> Option<String> {
    oracle_coverage::root_and_source(entry).map(|(_, source)| source)
}

fn pool_options(backend: Backend, provider: hir::Memory) -> hir::Options<'static> {
    hir::Options {
        provider,
        // What the backend provides, for a `typeof` of an intrinsic
        // (`hir::features`): C's and LLVM's runtime header, each other
        // backend's own table.
        provided: hir::features::Provided::By(match backend {
            Backend::C | Backend::Llvm => nts_codegen_llvm::provides,
            Backend::Jvm => nts_codegen_jvm::provides,
        }),
        ..hir::Options::new(backend, nts_core::hir::EntryUnwind::Terminal)
    }
}

fn case_population(snapshot: &nts_semantic_schema::SemanticSnapshot) -> Result<CasePopulation> {
    let entry = entry_module(snapshot)?;
    let importable = exports_of(snapshot, &entry);
    // A module that exports `then` *is a thenable*. `await import(m)` sees the
    // property, decides the namespace object is a promise, and calls it with a
    // resolve function that the export -- being an ordinary function -- never
    // invokes. The import never settles, and node reports it as an unsettled
    // top-level await pointing at the driver rather than at the cause.
    //
    // Nothing to do with this compiler: a hand-written module exporting `then`
    // behaves the same. But the differential cannot check one, and saying so
    // beats letting the run hang and blaming the harness.
    if importable.contains("then") {
        bail!(
            "the entry module exports `then`, which makes its namespace object a \
             thenable -- `await import()` on it never resolves, so no differential \
             can run against node"
        );
    }
    let exclusions = oracle_exclusions::for_entry(&entry)?;
    let domains = domains::Domains::load(&entry, snapshot)?;
    let mut testable = Vec::new();
    let mut expected = std::collections::BTreeSet::new();
    for contract in source_contracts::exported(snapshot, &entry)? {
        if let Some(case) = source_contracts::cases(snapshot, &contract, &domains, &exclusions)? {
            expected.insert(contract.name);
            testable.push(case);
        }
    }
    source_contracts::validate(&expected, &testable)?;

    Ok(CasePopulation {
        entry,
        testable,
        exclusions,
        input_domain: domains.recorded(),
        source_exports: expected.into_iter().collect(),
    })
}

/// How far apart two doubles may be and still be the same answer.
///
/// Only for a function the specification leaves approximate -- see
/// [`nts_core::hir::builtin::APPROXIMATED`]. Four rather than the two that
/// glibc and V8 were measured to differ by, because the bound being tested is
/// "two conforming implementations of the same function", not "this libm
/// build". A real defect -- the wrong helper, the arguments the wrong way
/// round, a missing conversion -- is off by millions of ULP, not by four.
pub const TOLERANCE: u64 = 4;

/// Whether this run counts references: `NTS_RC=1` in the environment, or `--rc`
/// on the command line.
///
/// **One function, because it is one decision with two halves** -- the provider
/// the program is lowered for and the define the runtime is built with. They are
/// asked in two places several hundred lines apart, and a run that answered them
/// differently would compare a program that never releases against an allocator
/// that expects it to.
///
/// **And one function because `--rc` used to be accepted and ignored.** It is
/// documented as `build`'s flag and read by `emit-c` and `hir`; `check` read only
/// the variable, and an unrecognised `--flag` is skipped rather than refused. So
/// `nts check --rc` compiled with the *no-GC* provider and printed `agreed on
/// every case`, which is a green answer to a question that was never asked --
/// and it hid a helper returning a borrowed reference where the counting
/// convention wanted an owned one (`nts_map_extend`), a double release that
/// `NTS_RC=1` finds in one run.
#[must_use]
pub fn counting() -> bool {
    std::env::var("NTS_RC").is_ok_and(|value| value != "0")
        || std::env::args().any(|argument| argument == "--rc")
}

/// The distance between two doubles, counted in representable values.
///
/// Ordering the bit patterns as signed magnitudes makes adjacent doubles differ
/// by one, and makes `-0.0` and `0.0` adjacent rather than a hemisphere apart.
/// Infinities and NaN are not near anything: comparing those is exact, because
/// the specification pins every special case even where it leaves the rest
/// approximate.
fn ulps_apart(a: f64, b: f64) -> Option<u64> {
    if !a.is_finite() || !b.is_finite() {
        return None;
    }
    let ordered = |x: f64| {
        let bits = x.to_bits().cast_signed();
        if bits < 0 { i64::MIN - bits } else { bits }
    };
    Some(ordered(a).abs_diff(ordered(b)))
}

/// Whether two result lines say the same thing, given how exact this function
/// has to be.
///
/// A line is `name at bits`, or `name at nan`, or a string's code units. Only
/// the `bits` form can be near-miss compared; everything else is exact, and a
/// function that is not approximate is exact in every form.
fn agrees(native: &str, engine: &str, approximate: bool) -> bool {
    if native == engine {
        return true;
    }
    if !approximate {
        return false;
    }
    let (Some((left, left_at, x)), Some((right, right_at, y))) =
        (numeric_result(native), numeric_result(engine))
    else {
        return false;
    };
    left == right
        && left_at == right_at
        && ulps_apart(x, y).is_some_and(|distance| distance <= TOLERANCE)
}

/// A result line that carries a finite double, split into what it says.
fn numeric_result(line: &str) -> Option<(&str, &str, f64)> {
    let mut parts = line.split(' ');
    let name = parts.next()?;
    let at = parts.next()?;
    let bits = u64::from_str_radix(parts.next()?, 16).ok()?;
    parts
        .next()
        .is_none()
        .then_some((name, at, f64::from_bits(bits)))
}

/// Whether a type is something this can pass and compare.
fn scalar(ty: &HirType) -> bool {
    matches!(
        ty,
        HirType::Bool | HirType::Int { .. } | HirType::Float { .. }
    )
}

/// Whether a type is a string, which this passes and compares differently.
fn is_string(ty: &HirType) -> bool {
    matches!(ty, HirType::Managed(nts_core::hir::ManagedType::String))
}

/// What a promise-returning function settles with, if that is what this is.
///
/// An `async` function's HIR return type is the promise rather than the value,
/// so driving one means calling it, running the loop until nothing is left,
/// and reading what it settled with. That is an *ordering* observation made of
/// return values, which is why it needs no new language surface: node's side of
/// it is an `await`.
fn settles_with(ty: &HirType) -> Option<&HirType> {
    match ty {
        HirType::Managed(nts_core::hir::ManagedType::Promise(payload)) => Some(payload),
        _ => None,
    }
}

/// Whether this can drive a function at all.
fn drivable(ty: &HirType) -> bool {
    if let Some(payload) = settles_with(ty) {
        // `Promise<void>` is drivable: settling with nothing is an answer, and
        // it is the one `await` on node prints as `undefined`.
        return matches!(payload, HirType::Void) || scalar(payload) || is_string(payload);
    }
    scalar(ty) || is_string(ty)
}

/// Strings chosen to reach the places a UTF-16 implementation goes wrong.
///
/// Empty, ASCII, a repeated substring so `indexOf` and `lastIndexOf` differ, a
/// character above the byte boundary so the narrow and wide representations both
/// appear, and one outside the basic plane so a surrogate pair is in play --
/// where `length` counts two and a code point is one.
const STRINGS: &[&str] = &["", "hello world", "abcabc", "héllo wörld", "a\u{1F600}b"];

/// The file to hand to node: the program's own root, never a module it only
/// imports. The functions compared have to be *importable*, and node imports
/// one module. Over the root files the tsconfig names, declaration files
/// aside, as the capture recorded them:
///
/// 1. a single root is the entry -- a benchmark's `case.ts`;
/// 2. among several, the one named `main.ts` or `main.tsx` -- a test
///    program's `src/main.ts`;
/// 3. otherwise the first root no other module imports, and when every root
///    is imported (roots that import each other), the first root.
///
/// **Roots, not every module.** The rule used to take the first module named
/// `main.ts` anywhere in the program, and jetstream-lebab-wtb vendors two
/// (`vendor/ast-types/lib/main.ts`, `vendor/recast/main.ts`): its `case.ts`
/// was never planned, and the vendored module's exports were. A module the
/// program reaches by an import is never a root, so it is never the entry.
/// And roots, not the order modules were decoded in: a program's first module
/// is whatever its root imports first, so every Are We Fast Yet case's base
/// class was once its entry, and `bench-agree` compared none of them.
fn entry_module(snapshot: &nts_semantic_schema::SemanticSnapshot) -> Result<Utf8PathBuf> {
    let root = |source: &nts_diagnostics::SourceFile| {
        source.root && !source.display_path.as_str().ends_with(".d.ts")
    };
    let roots: Vec<_> = snapshot
        .sources
        .iter()
        .filter(|source| root(source))
        .collect();
    match roots.as_slice() {
        [] => bail!("the program names no root file"),
        [only] => return Ok(only.display_path.clone()),
        _ => {}
    }
    if let Some(main) = roots.iter().find(|source| {
        source
            .display_path
            .file_name()
            .is_some_and(|name| name == "main.ts" || name == "main.tsx")
    }) {
        return Ok(main.display_path.clone());
    }
    let imported: std::collections::HashSet<nts_semantic_schema::ModuleId> = snapshot
        .modules
        .iter()
        .flat_map(|module| module.imports.iter().copied())
        .collect();
    let unimported = snapshot
        .modules
        .iter()
        .enumerate()
        .find_map(|(index, module)| {
            let id = nts_semantic_schema::ModuleId(u32::try_from(index).ok()?);
            let source = snapshot.sources.get(module.file.0 as usize)?;
            (root(source) && !imported.contains(&id)).then(|| source.display_path.clone())
        });
    Ok(unimported.unwrap_or_else(|| roots[0].display_path.clone()))
}

#[cfg(test)]
mod entry_tests {
    #![allow(clippy::unwrap_used)]
    use camino::{Utf8Path, Utf8PathBuf};
    use nts_frontend_ts::Frontend;
    use serde_json::json;

    /// A scratch project of `files` whose tsconfig names its roots by `roots`.
    fn project(
        label: &str,
        roots: serde_json::Value,
        files: &[(&str, &str)],
    ) -> (crate::scratch::ScratchDir, Utf8PathBuf, Frontend) {
        let path = crate::scratch::ScratchDir::path_in_target(&format!("nts-entry-{label}"));
        for (name, text) in files {
            let file = path.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        let repository = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize_utf8()
            .unwrap();
        let mut config = json!({"extends":repository.join("tsconfig.fixtures.json")});
        let serde_json::Value::Object(roots) = roots else {
            panic!("a tsconfig's roots are an object: {roots}")
        };
        config.as_object_mut().unwrap().extend(roots);
        let tsconfig = path.join("tsconfig.json");
        std::fs::write(&tsconfig, config.to_string()).unwrap();
        let frontend = Frontend::new(&path).with_checkers(std::num::NonZeroU16::MIN);
        (path, tsconfig, frontend)
    }

    /// The entry and the exports of `case.ts`'s project, with its helper at `helper`.
    fn planned(label: &str, helper: &str) -> (String, serde_json::Value) {
        let case = format!(
            "import {{ twice }} from './{helper}';\nexport function run(n: number): number {{ return twice(n) + 1; }}\n"
        );
        let (_scratch, config, mut frontend) = project(
            label,
            json!({"files":["case.ts"]}),
            &[
                ("case.ts", case.as_str()),
                (
                    helper,
                    "export function twice(n: number): number { return n * 2; }\n",
                ),
            ],
        );
        let plan = super::oracle_plan(&config, &mut frontend, super::Backend::C).unwrap();
        (
            plan["entry"].as_str().unwrap().to_owned(),
            plan["source_exports"].clone(),
        )
    }

    #[test]
    fn a_vendored_main_the_root_imports_is_never_the_entry() {
        let (entry, exports) = planned("vendored-main", "vendor/lib/main.ts");
        assert!(entry.ends_with("/case.ts"), "{entry}");
        assert_eq!(exports, json!(["run"]));
    }

    #[test]
    fn a_root_importing_a_vendored_index_is_the_entry() {
        // The control: the same program with the vendored file not named main.
        let (entry, exports) = planned("vendored-index", "vendor/lib/index.ts");
        assert!(entry.ends_with("/case.ts"), "{entry}");
        assert_eq!(exports, json!(["run"]));
    }

    #[test]
    fn a_main_among_roots_that_import_each_other_is_the_entry() {
        // tests/refusals/entry-named-in-a-cycle's shape: both roots are imported.
        let (_scratch, config, mut frontend) = project(
            "cycle",
            json!({"include":["src"]}),
            &[
                (
                    "src/main.ts",
                    "import { helper } from './back.ts';\nexport function alpha(n: number): number { return n + 1; }\nexport function beta(n: number): number { return helper(n); }\n",
                ),
                (
                    "src/back.ts",
                    "import { alpha } from './main.ts';\nexport function helper(n: number): number { return alpha(n) * 2; }\n",
                ),
            ],
        );
        let plan = super::oracle_plan(&config, &mut frontend, super::Backend::C).unwrap();
        assert!(
            plan["entry"].as_str().unwrap().ends_with("/src/main.ts"),
            "{plan}"
        );
    }
}

/// The names the entry module exports.
///
/// Empty when the entry has no module record, which leaves nothing testable and
/// reports "nothing to check" -- the honest answer, and better than driving
/// functions node cannot see.
fn exports_of(
    snapshot: &nts_semantic_schema::SemanticSnapshot,
    entry: &Utf8Path,
) -> std::collections::HashSet<String> {
    snapshot
        .modules
        .iter()
        .find(|module| {
            snapshot
                .sources
                .get(module.file.0 as usize)
                .is_some_and(|source| source.display_path == entry)
        })
        .map(|module| {
            module
                .exports
                .iter()
                .map(|(name, _)| name.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// Every case, one per function in turn rather than one function at a time.
///
/// Both sides run under a timeout, and a function whose loop bound picks up a
/// pool value like 2^31 will not finish. Emitting a function's cases together
/// means such a function starves every function after it -- `arrays` checked six
/// cases of two hundred and thirty-six, and the seven methods added to it were
/// never reached at all. Interleaving makes a timeout truncate everything
/// equally, so what is checked is a sample of the whole program rather than a
/// prefix of it.
/// The start of each case's result line, `name at `, in the order the cases
/// are run: what both runners print before the value.
fn results(testable: &[Testable]) -> Vec<String> {
    interleaved(testable)
        .into_iter()
        .map(|(one, at, _)| format!("{} {at} ", one.name))
        .collect()
}

type DriverCase<'a> = (&'a Testable, usize, Vec<f64>);

fn interleaved(testable: &[Testable]) -> Vec<DriverCase<'_>> {
    let per: Vec<Vec<Vec<f64>>> = testable.iter().map(Testable::tuples).collect();
    let deepest = per.iter().map(Vec::len).max().unwrap_or(0);

    let mut out = Vec::new();
    for at in 0..deepest {
        for (one, cases) in testable.iter().zip(&per) {
            if let Some(tuple) = cases.get(at)
                && !oracle_exclusions::matches(tuple, &one.excluded_tuples)
            {
                out.push((one, at, tuple.clone()));
            }
        }
    }
    out
}

#[cfg(test)]
mod workload_exclusion_guards {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn removing_a_poison_tuple_keeps_later_cases_and_other_functions() {
        let policy =
            oracle_exclusions::for_entry(Utf8Path::new("/checkout/benchmarks/cases/fib/case.ts"))
                .unwrap();
        let cases: Vec<Testable> = ["fib", "other"]
            .into_iter()
            .map(|name| Testable {
                name: name.to_owned(),
                binding: None,
                returns: HirType::NUMBER,
                result_absent: nts_core::hir::Absent::Impossible,
                params: vec![(HirType::NUMBER, Facts::TOP)],
                input_pools: None,
                excluded_tuples: policy.tuples_for(name),
            })
            .collect();
        let scheduled = interleaved(&cases);
        assert!(
            !scheduled
                .iter()
                .any(|(one, at, _)| one.name == "fib" && *at == 14)
        );
        assert!(
            scheduled
                .iter()
                .any(|(one, at, _)| one.name == "other" && *at == 14)
        );
        assert!(
            scheduled
                .iter()
                .any(|(one, at, _)| one.name == "fib" && *at == 25)
        );
        assert!(
            scheduled
                .iter()
                .any(|(one, at, _)| one.name == "fib" && *at == 28)
        );
        let node = driver("file:///fixture.ts", &cases, Engine::Node);
        assert!(!node.contains("m.fib(100.0)"));
        assert!(node.contains("m.other(100.0)"));
        assert!(node.contains("m.fib(NaN)"));
    }
}

/// The argument tuples one function is called with.
///
/// One parameter sweeps the pool while the rest stay quiet, which is linear in
/// the arity rather than exponential — and finds more, because a disagreement
/// almost always turns on one argument's value rather than on a combination.
fn tuples(params: &[(HirType, Facts)]) -> Vec<Vec<f64>> {
    let pools: Vec<Vec<f64>> = params
        .iter()
        .map(|(ty, known)| inputs(ty, *known))
        .collect();
    tuples_from_pools(&pools, params)
}

fn tuples_from_pools(pools: &[Vec<f64>], params: &[(HirType, Facts)]) -> Vec<Vec<f64>> {
    if pools.is_empty() {
        return vec![Vec::new()];
    }
    // What a parameter holds while a different one is under test: the quiet
    // value if available, and otherwise something from the middle of its
    // declaration's samples. Keep that anchor when widening the sweep so
    // existing calls of the other parameters remain in the population. The
    // declaration chooses only this anchor; it never filters a swept value.
    // Not the first -- for a string that is the empty one, and every
    // sweep of the *other* parameters would then be asking what happens at an
    // index into nothing.
    let resting: Vec<f64> = pools
        .iter()
        .zip(params)
        .map(|(pool, (ty, known))| {
            let declared: Vec<f64> = pool
                .iter()
                .copied()
                .filter(|value| input_representation(ty).is_none() || known.contains(*value))
                .collect();
            let anchor = if declared.is_empty() { pool } else { &declared };
            anchor
                .iter()
                .copied()
                .find(|value| *value == QUIET)
                .unwrap_or_else(|| anchor[anchor.len() / 2])
        })
        .collect();

    let mut out = Vec::new();
    for slot in 0..pools.len() {
        for value in &pools[slot] {
            let mut tuple = resting.clone();
            tuple[slot] = *value;
            out.push(tuple);
        }
    }
    out
}

/// The string a tuple slot names.
///
/// A string parameter's "value" in a tuple is an index into [`STRINGS`], carried
/// as a double so that one tuple type serves both kinds of parameter.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is an index this module put there, and the guard covers the rest"
)]
fn string_at(index: f64) -> &'static str {
    let at = if index >= 0.0 { index as u32 } else { 0 };
    STRINGS.get(at as usize).copied().unwrap_or("")
}

/// A string as a C expression building it.
///
/// The bytes are written as hex escapes and the length is passed explicitly, so
/// nothing depends on C's escaping rules agreeing with anyone else's and an
/// embedded zero would survive.
fn c_string(text: &str) -> String {
    let mut escaped = String::new();
    for byte in text.as_bytes() {
        let _ = write!(escaped, "\\x{byte:02x}");
    }
    format!("nts_string_from_utf8(\"{escaped}\", {})", text.len())
}

/// The same string as a JavaScript expression.
///
/// `String.fromCharCode` of the UTF-16 units, for the same reason: it is exactly
/// what the C side built, with no escaping rules in between.
fn js_string(text: &str) -> String {
    let units: Vec<String> = text.encode_utf16().map(|unit| unit.to_string()).collect();
    format!("String.fromCharCode({})", units.join(", "))
}

/// A double as C would print it and as JavaScript would print it: its bits.
fn literal(value: f64) -> String {
    if value.is_nan() {
        return "NAN".to_owned();
    }
    // Enough digits to round-trip, and a decimal point so C reads it as a
    // double rather than an int.
    let text = format!("{value:?}");
    if text.contains(['.', 'e', 'E']) {
        text
    } else {
        format!("{text}.0")
    }
}

/// The most UTF-16 units a string result is written with in full. A longer one
/// is written as its length and the SHA-256 of its code units, little-endian,
/// by every writer alike -- the node driver, this C harness (C and LLVM) and
/// the JVM's `nts.rt.Check` -- so no result row passes about 24 KiB and the
/// two sides still compare as text. jetstream-threejs's two results were 71.7
/// MiB rows each, past what a program oracle's supervisor hands over.
macro_rules! string_row_units {
    () => {
        4096
    };
}
pub(crate) const STRING_ROW_UNITS: u32 = string_row_units!();

/// The C harness: one declaration per function, then one call per case.
///
/// Separate from the building and running because it is the part worth
/// reading when a case does not compile, and because the two have nothing
/// to say to each other beyond this string.
/// Everything the generated driver needs before the first case.
///
/// A constant rather than an inline literal because it is most of
/// `native_harness` by line count and none of it varies with the program.
const HARNESS_PRELUDE: &str = concat!(
    // Deliberately *not* `<stdlib.h>`. The generated program includes
    // `nts_runtime.h` and nothing else, so a TypeScript function called
    // `div` or `abs` keeps its name -- and a harness that pulled in more
    // headers than the program does would collide on names the program was
    // entitled to use. `<string.h>` is here for `memcpy` and declares
    // nothing a program is likely to want.
    "#include <math.h>\n#include <stdbool.h>\n#include <stdint.h>\n#include <stdio.h>\n#include <string.h>\n\
         long strtol(const char *, char **, int);\n\
         char *getenv(const char *);\n\
         /* Where the results go: a file named by NTS_DIFF_RESULTS, not stdout.\n\
          * stdout is the program's own -- it can print on purpose -- and a\n\
          * result told from its output by shape could be spoofed by a program\n\
          * that logs `name 7 ...`. A channel of its own makes every line a\n\
          * result by construction. */\n\
         static FILE *nts_check_out;\n\
         #include \"nts_runtime.h\"\n\
         #include \"nts_test_host.h\"\n\n\
         /* SHA-256 (FIPS 180-4), for a string result past the row limit: its\n\
          * code units, little-endian, as the node driver hashes them. */\n\
         typedef struct { uint32_t h[8]; uint8_t block[64]; uint32_t used; uint64_t bytes; } nts_check_sha256;\n\
         static const uint32_t nts_check_sha256_k[64] = {\n\
         \x20   0x428a2f98u, 0x71374491u, 0xb5c0fbcfu, 0xe9b5dba5u, 0x3956c25bu, 0x59f111f1u, 0x923f82a4u, 0xab1c5ed5u,\n\
         \x20   0xd807aa98u, 0x12835b01u, 0x243185beu, 0x550c7dc3u, 0x72be5d74u, 0x80deb1feu, 0x9bdc06a7u, 0xc19bf174u,\n\
         \x20   0xe49b69c1u, 0xefbe4786u, 0x0fc19dc6u, 0x240ca1ccu, 0x2de92c6fu, 0x4a7484aau, 0x5cb0a9dcu, 0x76f988dau,\n\
         \x20   0x983e5152u, 0xa831c66du, 0xb00327c8u, 0xbf597fc7u, 0xc6e00bf3u, 0xd5a79147u, 0x06ca6351u, 0x14292967u,\n\
         \x20   0x27b70a85u, 0x2e1b2138u, 0x4d2c6dfcu, 0x53380d13u, 0x650a7354u, 0x766a0abbu, 0x81c2c92eu, 0x92722c85u,\n\
         \x20   0xa2bfe8a1u, 0xa81a664bu, 0xc24b8b70u, 0xc76c51a3u, 0xd192e819u, 0xd6990624u, 0xf40e3585u, 0x106aa070u,\n\
         \x20   0x19a4c116u, 0x1e376c08u, 0x2748774cu, 0x34b0bcb5u, 0x391c0cb3u, 0x4ed8aa4au, 0x5b9cca4fu, 0x682e6ff3u,\n\
         \x20   0x748f82eeu, 0x78a5636fu, 0x84c87814u, 0x8cc70208u, 0x90befffau, 0xa4506cebu, 0xbef9a3f7u, 0xc67178f2u};\n\
         static uint32_t nts_check_rotr(uint32_t x, unsigned n) { return (x >> n) | (x << (32u - n)); }\n\
         static void nts_check_sha256_block(nts_check_sha256 *d) {\n\
         \x20   uint32_t w[64], v[8];\n\
         \x20   for (unsigned i = 0; i < 16; i++) {\n\
         \x20       w[i] = (uint32_t)d->block[4 * i] << 24 | (uint32_t)d->block[4 * i + 1] << 16 | (uint32_t)d->block[4 * i + 2] << 8 | d->block[4 * i + 3];\n\
         \x20   }\n\
         \x20   for (unsigned i = 16; i < 64; i++) {\n\
         \x20       uint32_t s0 = nts_check_rotr(w[i - 15], 7) ^ nts_check_rotr(w[i - 15], 18) ^ (w[i - 15] >> 3);\n\
         \x20       uint32_t s1 = nts_check_rotr(w[i - 2], 17) ^ nts_check_rotr(w[i - 2], 19) ^ (w[i - 2] >> 10);\n\
         \x20       w[i] = w[i - 16] + s0 + w[i - 7] + s1;\n\
         \x20   }\n\
         \x20   memcpy(v, d->h, sizeof v);\n\
         \x20   for (unsigned i = 0; i < 64; i++) {\n\
         \x20       uint32_t big1 = nts_check_rotr(v[4], 6) ^ nts_check_rotr(v[4], 11) ^ nts_check_rotr(v[4], 25);\n\
         \x20       uint32_t choose = (v[4] & v[5]) ^ (~v[4] & v[6]);\n\
         \x20       uint32_t t1 = v[7] + big1 + choose + nts_check_sha256_k[i] + w[i];\n\
         \x20       uint32_t big0 = nts_check_rotr(v[0], 2) ^ nts_check_rotr(v[0], 13) ^ nts_check_rotr(v[0], 22);\n\
         \x20       uint32_t majority = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);\n\
         \x20       v[7] = v[6]; v[6] = v[5]; v[5] = v[4]; v[4] = v[3] + t1;\n\
         \x20       v[3] = v[2]; v[2] = v[1]; v[1] = v[0]; v[0] = t1 + big0 + majority;\n\
         \x20   }\n\
         \x20   for (unsigned i = 0; i < 8; i++) { d->h[i] += v[i]; }\n\
         }\n\
         static void nts_check_sha256_init(nts_check_sha256 *d) {\n\
         \x20   static const uint32_t start[8] = {0x6a09e667u, 0xbb67ae85u, 0x3c6ef372u, 0xa54ff53au,\n\
         \x20                                      0x510e527fu, 0x9b05688cu, 0x1f83d9abu, 0x5be0cd19u};\n\
         \x20   memcpy(d->h, start, sizeof start);\n\
         \x20   d->used = 0;\n\
         \x20   d->bytes = 0;\n\
         }\n\
         static void nts_check_sha256_put(nts_check_sha256 *d, uint8_t byte) {\n\
         \x20   d->block[d->used++] = byte;\n\
         \x20   if (d->used == 64) { nts_check_sha256_block(d); d->used = 0; }\n\
         }\n\
         static void nts_check_sha256_hex(nts_check_sha256 *d, uint64_t bytes, char out[65]) {\n\
         \x20   uint64_t bits = bytes * 8;\n\
         \x20   nts_check_sha256_put(d, 0x80);\n\
         \x20   while (d->used != 56) { nts_check_sha256_put(d, 0); }\n\
         \x20   for (int shift = 56; shift >= 0; shift -= 8) { nts_check_sha256_put(d, (uint8_t)(bits >> shift)); }\n\
         \x20   for (unsigned i = 0; i < 32; i++) {\n\
         \x20       unsigned byte = (d->h[i / 4] >> (24 - 8 * (i % 4))) & 0xffu;\n\
         \x20       out[2 * i] = \"0123456789abcdef\"[byte >> 4];\n\
         \x20       out[2 * i + 1] = \"0123456789abcdef\"[byte & 15u];\n\
         \x20   }\n\
         \x20   out[64] = '\\0';\n\
         }\n\n\
         /* A string is compared by its code units, which is what a JavaScript\n\
          * string is. Printing them beats printing the text: it needs no\n\
          * escaping rules, and a surrogate pair shows up as the two units\n\
          * `length` counts rather than as one character. Past the row limit it\n\
          * is its length and the SHA-256 of those units. */\n\
         static void nts_check_show_string(const char *name, int at, const NtsString *s,\n\
         \x20                                 int null_is_null) {\n\
         \x20   /* An absent string is the null pointer, which a `string | undefined`\n\
         \x20    * return and a `string | null` one both produce: which absence it\n\
         \x20    * is, the export says (`Func::result_absent`), and node prints the\n\
         \x20    * two differently. Reading `s->length` there segfaulted the whole\n\
         \x20    * run once -- a crash is the one outcome that reports nothing about\n\
         \x20    * the case it happened on. */\n\
         \x20   if (s == NULL) {\n\
         \x20       fprintf(nts_check_out, null_is_null ? \"%s %d null\\n\" : \"%s %d undefined\\n\",\n\
         \x20               name, at);\n\
         \x20       fflush(nts_check_out);\n\
         \x20       return;\n\
         \x20   }\n\
         \x20   if (s->length > ",
    string_row_units!(),
    "u) {\n\
         \x20       nts_check_sha256 digest;\n\
         \x20       char hex[65];\n\
         \x20       nts_check_sha256_init(&digest);\n\
         \x20       for (uint32_t i = 0; i < s->length; i++) {\n\
         \x20           unsigned unit = (unsigned)nts_str_char_code_at(s, (double)i);\n\
         \x20           nts_check_sha256_put(&digest, (uint8_t)(unit & 0xffu));\n\
         \x20           nts_check_sha256_put(&digest, (uint8_t)(unit >> 8));\n\
         \x20       }\n\
         \x20       nts_check_sha256_hex(&digest, (uint64_t)s->length * 2, hex);\n\
         \x20       fprintf(nts_check_out, \"%s %d str %u sha256 %s\\n\", name, at, s->length, hex);\n\
         \x20       fflush(nts_check_out);\n\
         \x20       return;\n\
         \x20   }\n\
         \x20   fprintf(nts_check_out, \"%s %d str %u\", name, at, s->length);\n\
         \x20   for (uint32_t i = 0; i < s->length; i++) {\n\
         \x20       fprintf(nts_check_out, \",%u\", (unsigned)nts_str_char_code_at(s, (double)i));\n\
         \x20   }\n\
         \x20   fprintf(nts_check_out, \"\\n\");\n\
         \x20   fflush(nts_check_out);\n\
         }\n\n\
         static void nts_check_show(const char *name, int at, double value) {\n\
         \x20   uint64_t bits;\n\
         \x20   /* Every NaN is the same NaN as far as JavaScript can tell: there\n\
         \x20    * is no way to observe the sign or payload from the language, so\n\
         \x20    * comparing them bit for bit would fail on a difference nobody\n\
         \x20    * can see. */\n\
         \x20   if (value != value) {\n\
         \x20       fprintf(nts_check_out, \"%s %d nan\\n\", name, at);\n\
         \x20       fflush(nts_check_out);\n\
         \x20       return;\n\
         \x20   }\n\
         \x20   memcpy(&bits, &value, sizeof bits);\n\
         \x20   fprintf(nts_check_out, \"%s %d %016llx\\n\", name, at, (unsigned long long)bits);\n\
         \x20   fflush(nts_check_out);\n\
         }\n\n\
         /* An `async` function hands back a promise, so its answer is what it\n\
          * settles with once the loop has nothing left to run. The budget is a\n\
          * bound rather than a guess: a program that starves the loop fails\n\
          * here instead of hanging the run. */\n\
         static void nts_check_show_settled(const char *name, int at, NtsPromise *p) {\n\
         \x20   /* **This harness is the handler.** It inspects the outcome below,\n\
         \x20    * which is what handling a rejection means -- and it does so by\n\
         \x20    * polling rather than by subscribing, so nothing else says it.\n\
         \x20    * Without this an exported `async` function that rejects ends the\n\
         \x20    * process at the next checkpoint, since an unhandled rejection is\n\
         \x20    * node`s status 1: `promise-constructor` went from 174 cases to 162\n\
         \x20    * and `async` from 986 to 148 the hour that landed. The node side\n\
         \x20    * of the comparison awaits the same promise, so marking it here is\n\
         \x20    * what makes the two sides ask one question. */\n\
         \x20   p->handled = true;\n\
         \x20   /* Until it settles, not until the loop falls quiet. `await` on\n\
         \x20    * node returns when its promise does, and the two differ as\n\
         \x20    * soon as timers exist: a program that left another timer\n\
         \x20    * pending would have it fire on this side and not on node's. */\n\
         \x20   uint32_t budget = 1000000;\n\
         \x20   while (p->state == NTS_PROMISE_PENDING && budget > 0) {\n\
         \x20       if (!nts_test_host_step()) { break; }\n\
         \x20       budget--;\n\
         \x20   }\n\
         \x20   if (budget == 0) {\n\
         \x20       fprintf(nts_check_out, \"%s %d starved\\n\", name, at);\n\
         \x20       fflush(nts_check_out);\n\
         \x20       return;\n\
         \x20   }\n\
         \x20   if (p->state == NTS_PROMISE_FULFILLED\n\
         \x20       && nts_value_tag(p->value) == NTS_TAG_NUMBER) {\n\
         \x20       nts_check_show(name, at, nts_value_number(p->value));\n\
         \x20       return;\n\
         \x20   }\n\
         \x20   if (p->state == NTS_PROMISE_FULFILLED\n\
         \x20       && NTS_TAG_IS_MANAGED(nts_value_tag(p->value))) {\n\
         \x20       nts_check_show_string(name, at,\n\
         \x20                   (const NtsString *)nts_value_reference(p->value), 0);\n\
         \x20       return;\n\
         \x20   }\n\
         \x20   if (p->state == NTS_PROMISE_FULFILLED && nts_value_tag(p->value) == NTS_TAG_NULL) {\n\
         \x20       fprintf(nts_check_out, \"%s %d null\\n\", name, at);\n\
         \x20   } else if (p->state == NTS_PROMISE_PENDING) {\n\
         \x20       fprintf(nts_check_out, \"%s %d pending\\n\", name, at);\n\
         \x20   } else if (p->state == NTS_PROMISE_REJECTED) {\n\
         \x20       fprintf(nts_check_out, \"%s %d rejected\\n\", name, at);\n\
         \x20   } else {\n\
         \x20       fprintf(nts_check_out, \"%s %d undefined\\n\", name, at);\n\
         \x20   }\n\
         \x20   fflush(nts_check_out);\n\
         }\n\n"
);

fn native_harness(testable: &[Testable], initializes: bool, teardown: Option<&str>) -> String {
    let mut main = String::from(HARNESS_PRELUDE);
    main.push_str(call_activity::NATIVE);
    for one in testable {
        let params: Vec<String> = one
            .params
            .iter()
            .enumerate()
            .map(|(at, (ty, _))| format!("{} a{at}", c_type(ty)))
            .collect();
        let _ = writeln!(
            main,
            "{} {}({});",
            c_type(&one.returns),
            // The emitter mangles a name that a header already declares, so a
            // TypeScript function called `round` is `round_` in the object file.
            // Declaring it here by its TypeScript name would either not link or,
            // worse, link against `<math.h>`.
            nts_codegen_c::c_identifier(one.binding()),
            if params.is_empty() {
                "void".to_owned()
            } else {
                params.join(", ")
            }
        );
    }
    // `argv[1]` is the case to start from. A case can end the process -- an
    // out-of-range index traps, which is the program keeping the promise its `!`
    // made -- and the runner restarts past it rather than losing every case
    // after. Node returns `undefined` for the same input, so the two never had
    // anything to compare there.
    main.push_str(
        "int main(int argc, char **argv) {\n\
         \x20   long from = argc > 1 ? strtol(argv[1], 0, 10) : 0;\n\
         \x20   long at_case = -1;\n\
         \x20   const char *nts_check_path = getenv(\"NTS_DIFF_RESULTS\");\n\
         \x20   /* No fallback to stdout: that would quietly restore the shared\n\
         \x20    * channel this exists to remove. */\n\
         \x20   if (nts_check_path == NULL) { fprintf(stderr, \"nts-check: NTS_DIFF_RESULTS is not set\\n\"); return 2; }\n\
         \x20   nts_check_out = fopen(nts_check_path, \"a\");\n\
         \x20   if (nts_check_out == NULL) { fprintf(stderr, \"nts-check: cannot open %s\\n\", nts_check_path); return 2; }\n\
         \x20   /* Deterministic: virtual time, one thread, no I/O. Ordering is\n\
         \x20    * reproducible here in a way it is not against a real loop. */\n\
         \x20   if (!nts_check_activity_mark(\"ready\", from)) return 2;\n\
         \x20   /* The program's own command line is its name alone: the case\n\
         \x20    * to start from is this driver's, and node's driver is given\n\
         \x20    * no arguments either. */\n\
         \x20   nts_command_line_capture(1, argv);\n\
         \x20   nts_test_host_install();\n",
    );
    if initializes {
        // Before any case, and before the first checkpoint: module evaluation
        // is itself a job, so what it queues is drained after it rather than
        // interleaved with it. Node's `await import()` does the same thing on
        // the other side, which is what makes the two comparable.
        main.push_str(
            "    void module__init(void);\n\
             \x20   module__init();\n\
             \x20   /* Module evaluation is itself a job, so what it queued is\n\
             \x20    * drained here rather than interleaved with the first\n\
             \x20    * case. */\n\
             \x20   nts_enter();\n\
             \x20   nts_leave();\n",
        );
    }
    // A whole program (`whole_program`): no case follows, and the program
    // ends as the shipped `main` ends it, once nothing is runnable and no
    // timer is pending. Virtual time reaches each deadline in order; the
    // compiled-call allowance bounds a loop that never falls quiet.
    if testable.is_empty() {
        main.push_str("    nts_test_host_run(UINT32_MAX);\n");
    }
    for (one, at, tuple) in interleaved(testable) {
        {
            // A string argument is *made* here, so it is this driver's to give
            // back. Built into named temporaries rather than inline so there is
            // something to release: the liveness check at the end measures what
            // the program holds, and a driver that kept every argument it built
            // would report its own hoard as the program's leak. It did.
            let (built, args, given_back) = arguments(one, &tuple);
            let call = format!(
                "{}({})",
                nts_codegen_c::c_identifier(one.binding()),
                args.join(", ")
            );
            // A returned reference is the caller's, and this driver is the
            // caller. Releasing it is not tidiness: the liveness check at the
            // end measures what the *program* still holds, and a harness that
            // kept every string it printed would report its own hoard as the
            // program's leak. It did, until this line existed.
            let show = if settles_with(&one.returns).is_some() {
                format!(
                    "{{ NtsPromise *nts_check_held = {call}; \
                     nts_check_show_settled(\"{}\", {at}, nts_check_held); \
                     nts_release((NtsHeader *)nts_check_held); }}",
                    one.name
                )
            } else if is_string(&one.returns) {
                format!(
                    "{{ NtsString *nts_check_held = {call}; \
                     nts_check_show_string(\"{}\", {at}, nts_check_held, {}); \
                     nts_release((NtsHeader *)nts_check_held); }}",
                    one.name,
                    i32::from(one.result_absent == nts_core::hir::Absent::Null)
                )
            } else {
                format!("nts_check_show(\"{}\", {at}, (double){call});", one.name)
            };
            let _ = writeln!(
                main,
                "    if (++at_case >= from) {{ if (!nts_check_activity_mark(\"begin\", at_case)) return 2; {built}{show}{given_back} if (!nts_check_activity_mark(\"end\", at_case)) return 2; }}"
            );
        }
    }
    // **The jobs the cases queued run first**, as they do on node's side: its
    // driver is a module calling each synchronous case in turn, so a reaction
    // one of them queued runs at the next `await` or when evaluation ends, and
    // never not at all. Here nothing ran them after the last synchronous case,
    // so `f().catch(() => {})` left its promise, its reaction and the closure
    // queued, and the count below took them for a leak: five or six objects a
    // case (`parameters-bound-where-the-call-answers`, whose controls leaked
    // as much as its arms). An asynchronous case already drives the loop, and
    // runs what was queued before it, as node's `await` does.
    main.push_str("    nts_checkpoint();\n#ifdef NTS_PROVIDER_RC\n\x20   nts_test_host_drain();\n");
    if let Some(teardown) = teardown {
        let _ = writeln!(main, "    void {teardown}(void);\n    {teardown}();");
    }
    // The end count is the number of nonpermanent objects still live after
    // the host has dropped its work, every module root has been released and
    // the cycle collector has run. A surviving object still has an ownership
    // count that nobody gave back, even if it was leaked before the first case.
    main.push_str(
        "    nts_collect_cycles();\n         \x20   fprintf(nts_check_out, \"meta nts-live-end %zu\\n\", nts_live_count() - nts_permanent_count());\n         #endif\n         \x20   /* The terminal marker: a run that stopped after three cases leaves\n         \x20    * three good lines and nothing else, which reads exactly like a\n         \x20    * short clean run unless the end is written down. */\n         \x20   fprintf(nts_check_out, \"done %ld\\n\", at_case + 1 - from);\n         \x20   fclose(nts_check_out);\n         \x20   if (!nts_check_activity_mark(\"done\", at_case + 1)) return 2;\n         \x20   return 0;\n}\n",
    );
    main
}

/// The deterministic host, compiled beside the runtime for every check.
const TEST_HOST_HEADER: &str = include_str!("../../../runtime/c/nts_test_host.h");
const TEST_HOST_SOURCE: &str = include_str!("../../../runtime/c/nts_test_host.c");

/// Whether the C backend's output for a program is well-formed C.
///
/// The corpus harness checks `hir::prepare` and stops there, so a lowering that
/// emits *invalid C* reads as a clean run over every file. That is how `"" + n`
/// survived: it emitted `(NtsString *)v0`, a cast from a `double` to a pointer,
/// while the compiler reported "1 function, nothing refused" and clang reported
/// an error nobody was listening for.
///
/// `-fsyntax-only` checks the emitted C under the benchmark's warning policy
/// without spending the time to generate machine code for the whole corpus.
///
/// # Errors
///
/// The backend's own refusal, or clang's first line.
/// Why the backend did not produce C that compiles.
///
/// Two outcomes, and they are not the same failure. The backend *declining* is
/// a refusal like any other -- it named a construct and emitted nothing -- and
/// belongs in the refusal bucket. clang rejecting what we wrote means the
/// output is malformed, which is the row that must reach zero.
///
/// They were one `Err(String)`, so a named backend refusal was counted as
/// `uncompilable C`. That is the same category error as the `rc` list carrying
/// two fixtures that must fail: a number is only worth ratcheting if everything
/// in it is the thing the number is named after.
#[derive(Debug)]
pub enum NotC {
    Refused(String),
    Rejected(String),
    /// The verifier did not finish; no generated-class verdict was observed.
    Incomplete(check_report::Incomplete),
}

impl std::fmt::Display for NotC {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(what) | Self::Rejected(what) => f.write_str(what),
            Self::Incomplete(stopped) => f.write_str(&stopped.reason),
        }
    }
}

/// The native harness's C flags before its warning settings: the program
/// unit adds `compile_flags::warnings`, the runtime, host and driver `-w`.
const NATIVE_C_FLAGS: &[&str] = &["-std=c11", "-O1"];

pub fn compiles(program: &hir::Program, dir: &Utf8Path) -> Result<(), NotC> {
    let emitted = nts_codegen_c::emit(program, nts_core::hir::native::NativeAbi::LP64);
    if !emitted.diagnostics.is_empty() {
        return Err(NotC::Refused(
            emitted
                .diagnostics
                .iter()
                .map(|diagnostic| diagnostic.message.clone())
                .collect::<Vec<_>>()
                .join("; "),
        ));
    }
    let generated = dir.join("program.c");
    std::fs::write(&generated, emitted.writer.text())
        .map_err(|error| NotC::Rejected(error.to_string()))?;
    std::fs::write(
        dir.join(nts_codegen_c::RUNTIME_HEADER_NAME),
        nts_codegen_c::RUNTIME_HEADER,
    )
    .map_err(|error| NotC::Rejected(error.to_string()))?;
    std::fs::write(
        dir.join(nts_codegen_c::STRING_VIEW_HEADER_NAME),
        nts_codegen_c::STRING_VIEW_HEADER,
    )
    .map_err(|error| NotC::Rejected(error.to_string()))?;
    let build = std::process::Command::new("clang")
        .args(["-std=c11", "-fsyntax-only"])
        .args(nts_codegen_common::compile_flags::warnings())
        .arg("-I")
        .arg(dir)
        .arg(&generated)
        .output()
        .map_err(|error| NotC::Rejected(error.to_string()))?;
    if build.status.success() {
        return Ok(());
    }
    Err(NotC::Rejected(
        String::from_utf8_lossy(&build.stderr)
            .lines()
            .find(|line| line.contains("error"))
            .unwrap_or("clang rejected the generated C")
            .trim()
            .to_owned(),
    ))
}

/// Whether every class the JVM backend emitted survives the JVM's verifier.
///
/// The same split as [`compiles`], for the same reason: a backend that declines
/// is a refusal like any other, and a class the verifier rejects is malformed
/// output. Only the second is the row that must reach zero.
///
/// This matters more here than its C counterpart does there. A verifier
/// rejection is the *characteristic* failure of a bytecode emitter -- the bytes
/// are well formed enough to write, the constant pool resolves, and the class
/// is refused at load because an abstract interpretation of the code says the
/// stack or a local has the wrong type on some path. Nothing short of the
/// verifier answers that question, and a program only ever loads the classes it
/// actually reaches, so running one is not the same as checking one.
///
/// Two of today's bugs were exactly this shape and both were found by running
/// an AWFY case rather than by any check: `boolean[]` allocated as `int[]`, and
/// an array length widened to `double` and stored into a `long` slot. Neither
/// was visible in the emitted text and both were a `VerifyError` at load.
pub fn verifies(program: &hir::Program, dir: &Utf8Path) -> Result<(), NotC> {
    let emitted = nts_codegen_jvm::emit(program);
    if !emitted.diagnostics.is_empty() {
        return Err(NotC::Refused(
            emitted
                .diagnostics
                .iter()
                .map(|diagnostic| diagnostic.message.clone())
                .collect::<Vec<_>>()
                .join("; "),
        ));
    }
    if emitted.classes.is_empty() {
        return Ok(());
    }
    let mut names = Vec::with_capacity(emitted.classes.len());
    for class in &emitted.classes {
        let path = dir.join(class.path());
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| verification_instrument(e.to_string()))?;
        }
        std::fs::write(&path, &class.bytes).map_err(|e| verification_instrument(e.to_string()))?;
        names.push(class.binary_name.replace('/', "."));
    }
    let jar = dir.join(nts_codegen_jvm::RUNTIME_JAR_NAME);
    std::fs::write(&jar, nts_codegen_jvm::program_runtime(&emitted).jar)
        .map_err(|e| verification_instrument(e.to_string()))?;

    let java = std::env::var("JAVA_HOME")
        .map_or_else(|_| "java".to_owned(), |home| format!("{home}/bin/java"));
    let mut command = nts_codegen_jvm::toolchain::command(java);
    command
        // The verifier loads exactly the classes the program's child then
        // runs, so it is a JVM child of this harness like that one, under
        // the same bound: a lower one could refuse to verify a program the
        // lane would run, and a higher one would bound nothing.
        .arg(jvm_heap_flag())
        .arg("-cp")
        .arg(format!("{dir}:{jar}"))
        .arg("nts.rt.Verify")
        .args(&names);
    verifier_completion(call_activity::command(
        command,
        call_limits(Backend::Jvm).map_err(|error| verification_instrument(error.to_string()))?,
    ))
}

fn verification_instrument(reason: String) -> NotC {
    NotC::Incomplete(check_report::Incomplete {
        kind: check_report::IncompleteKind::ToolingSetup,
        reason,
        case_index: None,
    })
}

fn verifier_completion(finished: Result<call_activity::Finished>) -> Result<(), NotC> {
    let finished = finished.map_err(|error| verification_instrument(error.to_string()))?;
    if let Some(stopped) = finished.incomplete {
        return Err(NotC::Incomplete(stopped));
    }
    let output = finished.output;
    let text = String::from_utf8_lossy(&output.stdout);
    let rejected = text.lines().find(|line| line.starts_with("UNVERIFIABLE"));
    match (output.status.success(), rejected) {
        (true, None) => Ok(()),
        (false, Some(reason)) => Err(NotC::Rejected(reason.trim().to_owned())),
        _ => Err(verification_instrument(format!(
            "JVM verifier did not produce a consistent disposition: {}; {} {}",
            output.status,
            text,
            String::from_utf8_lossy(&output.stderr)
        ))),
    }
}

#[cfg(test)]
mod verifier_observations {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn an_incomplete_verifier_never_reports_a_generated_class_rejection() {
        let mut child = std::process::Command::new("node");
        child.args([
            "-e",
            "console.log('UNVERIFIABLE partial prefix');setInterval(()=>{},1000)",
        ]);
        let observed = call_activity::command(
            child,
            call_activity::Limits {
                cpu_seconds: 5.0,
                idle: std::time::Duration::from_millis(200),
            },
        );
        assert!(matches!(
            verifier_completion(observed),
            Err(NotC::Incomplete(check_report::Incomplete {
                kind: check_report::IncompleteKind::Hung,
                ..
            }))
        ));
        assert!(matches!(
            verifier_completion(Err(anyhow::anyhow!("broken observer"))),
            Err(NotC::Incomplete(check_report::Incomplete {
                kind: check_report::IncompleteKind::ToolingSetup,
                ..
            }))
        ));
    }
}

/// How the runtime says "the program correctly declined", as opposed to
/// "something here is broken".
///
/// A refusal is the program stopping on input the language does not permit --
/// an index outside an array, a string longer than a string can be. JavaScript
/// throws there and a compiled program without exceptions stops, so neither
/// side produces a value and the case is skipped. Anything else that aborts is
/// a defect and fails the run.
///
/// The distinction matters because a decline does not fail a run. Putting an
/// async frame back on the C stack -- a use-after-free -- showed up as
/// seventeen declines and a report that said "agreed on every case", which is
/// the hole this closes.
///
/// Matching a *prefix the runtime chooses*, not the text of one message. The
/// first version matched `"is outside ["`, and the first full run over the
/// examples reported `String.repeat` overflowing as a defect -- a refusal as
/// legitimate as the index one, and one of three rather than one of one.
const REFUSED: &str = "nts: refused: ";

/// And what it prints when the *program* throws and nothing catches it.
///
/// Neither a defect nor a refusal by this compiler: the program did what the
/// language says, and node's driver reports the same event as `threw`. Both
/// sides then have no answer at that index and the case is skipped, which is
/// the pairing the two deserve.
///
/// It was missing because until `try`/`catch` existed every throw ended the
/// program by construction, so an uncaught one was indistinguishable from a
/// crash. `"x".repeat(-1)` is the first thing that throws where node also
/// throws and both are right.
const UNCAUGHT: &str = "nts: uncaught ";

/// And what it prints when it runs out of the memory this harness allowed it.
///
/// Neither a defect nor a refusal. The pool asks for a loop bound of
/// 9,007,199,254,740,991 and a program that allocates once per iteration does
/// exactly what that asks; the answer is that the case cannot be run, not that
/// the compiler is wrong. It is the hostile input pool's hazard through a different door
/// and is counted the same way -- the case is not reached, the run continues,
/// and the total says how many were.
const EXHAUSTED: &str = "nts: out of memory";

/// Why a run stopped before its last case.
///
/// Two outcomes, and conflating them is what let a segfault be reported as
/// agreement. A *decline* is the program correctly refusing its input, and it
/// says so on stderr before it stops. A *defect* is anything else.
#[derive(Debug, PartialEq, Eq)]
enum Stopped {
    Declined,
    /// A completed runtime diagnostic or unexpected process signal.
    Defect(String),
}

/// The signal that killed a child, if one did.
fn signal_of(status: std::process::ExitStatus) -> Option<i32> {
    std::os::unix::process::ExitStatusExt::signal(&status)
}

/// Classify a run that ended early, from how it died and what it said.
///
/// The rule that was missing: **a program killed by a signal that printed no
/// refusal at all is a defect**, not a decline. Both of this week's worst bugs
/// hid exactly there. `tests/programs/map-and-set` segfaulted on every case under
/// reference counting and the gate counted it as passing; `tests/programs/async`
/// reached 263 of 928 cases for the same reason, and the cycle collector's
/// blind spot sat behind it. In both, stdout was buffered and lost with the
/// crash, so there was nothing to compare and nothing to complain about.
///
/// so a case that takes too long stays what it was: not reached, and not a
/// verdict. An `abort()` *after* a refusal keeps its refusal line and stays a
/// decline, which is what every bounds check does.
/// Classify a stopped program's diagnostic and signal. Its numeric exit code
/// carries no supervision meaning; only the owner can report a guard stop.
fn stopped_with(_code: Option<i32>, signal: Option<i32>, complaint: &str) -> Stopped {
    // A sanitizer's report, which is never the program declining its input:
    // the memory it names was used wrongly, whatever the program printed or
    // was about to. Named by kind (`heap-use-after-free`), as a build-mode
    // outcome names it, because the address beside it differs on every run.
    if let Some(kind) = complaint.lines().find_map(|line| {
        line.split_once("ERROR: AddressSanitizer: ")
            .and_then(|(_, rest)| rest.split_whitespace().next())
    }) {
        return Stopped::Defect(format!("AddressSanitizer: {kind}"));
    }
    if let Some(line) = complaint.lines().find(|line| {
        line.starts_with("nts:")
            && !line.starts_with(REFUSED)
            && !line.starts_with(EXHAUSTED)
            && !line.starts_with(UNCAUGHT)
    }) {
        return Stopped::Defect(line.trim().to_owned());
    }
    // A class file the JVM will not load or link is the characteristic failure
    // of a bytecode emitter, and it must never read as a declined case.
    //
    // `Check.java` already says so -- its catch-all prints a stack trace with
    // the comment "the runner must count it as one rather than as a declined
    // case" -- but saying so was the whole of the enforcement, and this
    // function's fallthrough is `Declined`. A `VerifyError` in
    // `tests/programs/fluent-this` was reported as "17 case(s) the compiled program
    // declined -- an index its `!` promised was in range and was not", about a
    // file containing no subscript at all. The lane was refusing loudly and
    // being believed about the wrong thing.
    //
    // These are the errors that mean *the class is wrong*, as opposed to the
    // program computing something wrong, and there is no input for which any
    // of them is a legitimate answer.
    if let Some(line) = complaint.lines().find(|line| {
        [
            "VerifyError",
            "ClassFormatError",
            "UnsupportedClassVersionError",
            "NoClassDefFoundError",
            "NoSuchMethodError",
            "NoSuchFieldError",
            "AbstractMethodError",
            "IllegalAccessError",
            "IncompatibleClassChangeError",
        ]
        .iter()
        .any(|bad| line.contains(bad))
    }) {
        return Stopped::Defect(line.trim().to_owned());
    }
    // An uncaught `Throwable` prints a stack trace, and `Check.java` prints one
    // only for that: a refusal is an `NtsRefusal` and goes out as a `nts:`
    // line. So a stack frame is a defect, whatever threw it.
    //
    // The list above catches the errors that mean *the class is wrong*. It
    // cannot catch the ones that mean the *code* is wrong, because those are
    // ordinary runtime exceptions with no fixed name -- and a `java` process
    // that throws exits with a status rather than a signal, so the
    // signal-based rule below never sees them either. Both gaps meet at
    // `Declined`.
    //
    // Measured, on a generated `<init>` that left an optional reference field
    // as `null` where `undefined` was meant: the same program reported
    // **"checked 4 of 174 cases"** followed by **"agreed on every case"**,
    // because a hundred and seventy `NullPointerException`s were each counted
    // as the program declining its input. With this rule it is one defect and
    // a red run.
    if let Some(line) = complaint
        .lines()
        .find(|line| line.trim_start().starts_with("at ") && line.contains('('))
    {
        // Two throwables are not defects, and both were found by this rule
        // being wrong about them first.
        //
        // `NtsRefusal` is the program keeping the promise its `!` made. It has
        // its own arm in `Check.java` -- and that arm is **dead** when the entry
        // point is called reflectively, because reflection wraps it in an
        // `InvocationTargetException` and only the `Throwable` catch-all sees
        // it. So a real refusal arrives here with a stack trace attached, and
        // the old fallthrough filed it correctly for the wrong reason.
        //
        // `OutOfMemoryError` is this lane's `nts: out of memory`: the pool asks
        // for a loop bound of nine quadrillion and the program does exactly
        // what that asks. Not reached, not a verdict -- the same as `EXHAUSTED`
        // above, which the C lane recognises by its own message.
        //
        // `StackOverflowError` is the same event one resource over, and node
        // has it too: `RangeError: Maximum call stack size exceeded`. A
        // recursion the pool drives past its base case -- `count(n, acc = n)`
        // terminating on `n <= 0`, given a NaN, since `NaN <= 0` is false and
        // `NaN - 1` is NaN -- exhausts the stack in *both* lanes, so neither
        // produced an answer and there is nothing to compare.
        //
        // This is the narrowest of the three and the one to be most careful
        // about, because a genuine infinite recursion in this backend would
        // look identical. What separates them is that the other lane fails as
        // well; the case is only skipped, never asserted correct, and a
        // codegen bug that recursed where node did not would still show up as a
        // disagreement on every other case of the same function.
        let thrown_is_expected = complaint.lines().any(|line| {
            line.contains("NtsRefusal")
                || line.contains("OutOfMemoryError")
                || line.contains("StackOverflowError")
        });
        if thrown_is_expected {
            return Stopped::Declined;
        }
        // The *last* `Caused by:` where there is one. `Check.java` calls the
        // generated entry point reflectively, so the outermost throwable is
        // always `InvocationTargetException` and says nothing -- the cause is
        // the `NullPointerException` or the `ClassCastException` that names
        // what actually went wrong.
        let thrown = complaint
            .lines()
            .rfind(|line| line.trim_start().starts_with("Caused by: "))
            .map(|line| line.trim().trim_start_matches("Caused by: "))
            .or_else(|| complaint.lines().next())
            .unwrap_or(line)
            .trim();
        return Stopped::Defect(format!("the program threw rather than refusing: {thrown}"));
    }
    let said_something = complaint.lines().any(|line| {
        line.starts_with(REFUSED) || line.starts_with(EXHAUSTED) || line.starts_with(UNCAUGHT)
    });
    match signal {
        Some(number) if !said_something => Stopped::Defect(format!(
            "the program was killed by signal {number} without refusing \
             anything -- a crash, not a declined case"
        )),
        _ => Stopped::Declined,
    }
}

/// Write the program as a C translation unit or an assembled LLVM object.
///
/// The C path writes a translation unit; the LLVM path writes a module and
/// assembles it here, so that a rejected module is reported as one rather than
/// as a C error about a file clang was not expecting.
fn render(
    dir: &Utf8Path,
    program: &hir::Program,
    backend: Backend,
    emitted: &nts_codegen_c::Emitted,
    sources: &[nts_diagnostics::SourceFile],
) -> Result<Utf8PathBuf> {
    if backend == Backend::Jvm {
        // Not a native object and not linked with clang: a JVM program is a
        // directory of classes run by `java`, which is a different runner
        // rather than a different arm of this one.
        bail!("the JVM backend produces class files, which this driver cannot link");
    }
    Ok(if backend == Backend::Llvm {
        let rendered = case_costs::measure("llvm.emit", || {
            nts_codegen_llvm::emit(program, nts_codegen_llvm::Platform::SYSV_X86_64)
        });
        if !rendered.diagnostics.is_empty() {
            for diagnostic in rendered.diagnostics.iter().take(3) {
                eprintln!(
                    "  not rendered: {}",
                    nts_diagnostics::diagnostic_line(sources, diagnostic)
                );
            }
            return Err(check_report::declined(
                format!(
                    "the LLVM backend declined {} function(s)",
                    rendered.diagnostics.len()
                ),
                &rendered.diagnostics,
            ));
        }
        let path = dir.join("program.ll");
        std::fs::write(&path, &rendered.text)?;
        // Assembled here rather than handed to the final link, so that a
        // rejected module is reported as one rather than as a C error about a
        // file clang was not expecting.
        let object = dir.join("program.o");
        let assembled = case_costs::child("llvm.assemble", || {
            std::process::Command::new("clang")
                .args(["-x", "ir", "-c", "-w", "-O1"])
                .arg(&path)
                .arg("-o")
                .arg(&object)
                .output()
                .context("assembling the emitted LLVM IR")
        })?;
        if !assembled.status.success() {
            bail!(
                "clang rejected the emitted LLVM IR: {}",
                String::from_utf8_lossy(&assembled.stderr)
                    .lines()
                    .find(|line| line.contains("error"))
                    .unwrap_or("no message")
            );
        }
        object
    } else {
        let path = dir.join("program.c");
        std::fs::write(&path, emitted.writer.text())?;
        path
    })
}

fn require_emitted(
    diagnostics: &[nts_diagnostics::Diagnostic],
    sources: &[nts_diagnostics::SourceFile],
) -> Result<()> {
    for diagnostic in diagnostics {
        eprintln!(
            "  not emitted: {}",
            nts_diagnostics::diagnostic_line(sources, diagnostic)
        );
    }
    if diagnostics.is_empty() {
        return Ok(());
    }
    Err(check_report::declined(
        format!(
            "the backend declined {} function(s), listed above; nothing can be checked until they are removed or supported",
            diagnostics.len()
        ),
        diagnostics,
    ))
}

fn run_native(
    dir: &Utf8Path,
    program: CheckProgram<'_>,
    testable: &[Testable],
    refused: &mut Vec<usize>,
    aborts: &mut Vec<String>,
    timeouts: &mut usize,
) -> Result<Run> {
    let backend = Backend::from_environment()?;
    let binary = build_native(dir, program, testable)?;
    // Restarted past whatever ends it. A case can trap -- an out-of-range index
    // is the program keeping the promise its `!` made -- and without this, one
    // such case costs every case after it. Node answers `undefined` for the same
    // input, so the two had nothing to compare there anyway; what matters is
    // that the *rest* of the program still gets checked.
    let _execution = case_costs::span("program.total");
    let cases = results(testable);
    collect_restarting(dir, &cases, refused, aborts, timeouts, |from, path| {
        case_costs::measure("program.attempt", || {
            let mut command = bounded_native(binary.as_str());
            command
                .env("NTS_DIFF_RESULTS", path.as_str())
                .arg(from.to_string());
            call_activity::run(command, path, from, cases.len(), call_limits(backend)?)
        })
    })
}

/// The native harness binary for `testable`, linked in `dir`: the program,
/// its runtime, the deterministic host and a `main` that evaluates the module
/// and then calls each case. With no cases it evaluates the module alone,
/// which is how a whole program runs (`whole_program`).
fn build_native(
    dir: &Utf8Path,
    CheckProgram {
        program,
        sources,
        teardown,
    }: CheckProgram<'_>,
    testable: &[Testable],
) -> Result<Utf8PathBuf> {
    // Which backend renders the program.
    //
    // `NTS_BACKEND` runs the whole differential -- every example, every case,
    // the same hostile pool, the same comparison against node -- through the
    // named backend instead of the C one. That is a far stronger net than
    // comparing the two backends against each other on a handful of fixtures:
    // node is the oracle either way, and if both backends agree with node they
    // agree with each other.
    //
    // A function the LLVM backend has not learned to render yet is *absent*,
    // and the driver would fail to link, so an example is either wholly
    // rendered or reported as declined. That makes "how many examples does the
    // second backend carry" a number, which is the shape worth ratcheting.
    // An unrecognised name is an error rather than a fallback to C. It used to
    // be `is_ok_and(|which| which == "llvm")`, so `NTS_BACKEND=llvmm` ran the C
    // backend and the gate's llvm floor reported green having measured the
    // wrong lane -- a quiet trap with two backends and a certainty with three,
    // since `llvm` and `jvm` differ by one character.
    let backend = Backend::from_environment()?;
    let emitted = case_costs::measure("c.emit", || {
        nts_codegen_c::emit(program, nts_core::hir::native::NativeAbi::LP64)
    });
    // The backend's own refusals, which used to be dropped on the floor here.
    // A function the emitter cannot write is *absent* from the C, and the
    // driver below still calls it -- so the run died at the linker with an
    // undefined reference and no hint of which construct was behind it. The
    // lowering's refusals were printed all along; these were not.
    require_emitted(&emitted.diagnostics, sources)?;
    let generated = render(dir, program, backend, &emitted, sources)?;
    // The runtime, plus the Unicode tables when this program converts case.
    // Every `.c` among them goes on the command line below, so a helper that
    // arrives with a new translation unit needs no change here.
    let mut sources = Vec::new();
    for file in emitted.support_files() {
        let path = file.write(dir.as_std_path())?;
        if file.compiled {
            sources.push(Utf8PathBuf::from_path_buf(path).unwrap_or_default());
        }
    }
    // The deterministic host, so a compiled `async` function has a loop to be
    // driven to quiescence on. Virtual time and one thread: the differential
    // must not depend on a wall clock.
    let host_header = dir.join("nts_test_host.h");
    std::fs::write(&host_header, TEST_HOST_HEADER)?;
    let host = dir.join("nts_test_host.c");
    std::fs::write(&host, TEST_HOST_SOURCE)?;

    // Module evaluation, which node does at `import` and this side has to be
    // told to do. Only when the program has one: a program with no top-level
    // statements emits no such function, and calling it would be a link error.
    let initializes = program
        .funcs
        .iter()
        .any(|func| func.name == hir::lower::MODULE_INIT);
    let main = native_harness(testable, initializes, teardown);
    let main_path = dir.join("check_main.c");
    std::fs::write(&main_path, main)?;

    let binary = dir.join("check");
    // `NTS_POISON=1` fills every uninitialized allocation with a non-zero
    // pattern. The compiler emits one only where it believes the lowering
    // writes every slot; running the suite under this is what turns that
    // belief into a checked claim, since an unwritten slot then reads as a
    // conspicuous value rather than as whatever the allocator left.
    let poison = std::env::var("NTS_POISON").is_ok_and(|value| value != "0");
    // Counting builds against the reference-counting provider instead of the
    // bump allocator.
    //
    // The retains and releases in the emitted C are the compiler's own work,
    // and under the default provider nothing is ever freed -- so a release too
    // few leaks where nobody looks and a release too many is never observed.
    // Both become visible here: too many frees an object something still holds,
    // and with `NTS_POISON` the next read of it is a conspicuous pattern rather
    // than whatever the allocator left.
    let counted = counting();
    let mut defines: Vec<&str> = Vec::new();
    if poison {
        defines.push("-DNTS_POISON=1");
    }
    if counted {
        defines.push("-DNTS_PROVIDER_RC");
    }
    // See `address_sanitized`. The runtime's objects are cached under their
    // flags, so a sanitized check never links an unsanitized runtime.
    if address_sanitized() {
        defines.extend(["-fsanitize=address", "-fno-omit-frame-pointer", "-g"]);
    }
    // The emitted translation unit is built alone, under the warning policy
    // the benchmark build holds it to (`compile_flags::warnings`), so a
    // warning there fails here as the emitter defect it is. The driver, the
    // runtime and the host keep `-w`, and the runtime objects their cache keys.
    let program_object = if backend == Backend::C {
        compile_program_unit(dir, &generated, &defines)?
    } else {
        generated
    };
    // The runtime and the host are the same bytes in nearly every check, and
    // compiling them was nearly all of one: see `objects`. The driver is
    // compiled at link time for each check.
    let flags: Vec<&str> = NATIVE_C_FLAGS
        .iter()
        .copied()
        .chain(["-w"])
        .chain(defines.iter().copied())
        .collect();
    let objects = sources
        .iter()
        .chain(std::iter::once(&host))
        .map(|source| {
            case_costs::measure("native.runtime_objects", || {
                objects::object(source, &flags, &[dir], dir)
            })
        })
        .collect::<Result<Vec<_>>>()?;
    run_clang_build(
        "native.link",
        None,
        std::process::Command::new("clang")
            .args(&flags)
            .arg("-I")
            .arg(dir)
            .arg("-o")
            .arg(&binary)
            .arg(&main_path)
            .arg(&program_object)
            .args(&objects)
            .arg("-lm"),
    )?;
    Ok(binary)
}

/// The emitted translation unit `generated`, compiled alone in `dir` under the
/// harness's flags and `compile_flags::warnings`: its object, or an
/// [`FailureKind::Emitter`] failure naming clang's first error in it.
fn compile_program_unit(
    dir: &Utf8Path,
    generated: &Utf8Path,
    defines: &[&str],
) -> Result<Utf8PathBuf> {
    let object = dir.join("program.o");
    run_clang_build(
        "native.program_object",
        Some(generated),
        std::process::Command::new("clang")
            .args(NATIVE_C_FLAGS)
            .args(nts_codegen_common::compile_flags::warnings())
            .args(defines)
            .arg("-fno-color-diagnostics")
            .arg("-I")
            .arg(dir)
            .arg("-c")
            .arg(generated)
            .arg("-o")
            .arg(&object),
    )?;
    Ok(object)
}

fn run_clang_build(
    phase: &'static str,
    emitted_c: Option<&Utf8Path>,
    command: &mut std::process::Command,
) -> Result<()> {
    let build = case_costs::child(phase, || command.output().context("running clang"))?;
    if !build.status.success() {
        let stderr = String::from_utf8_lossy(&build.stderr);
        if let Some(diagnostic) = emitted_c.and_then(|source| emitted_c_error(&stderr, source)) {
            return Err(annotate(
                anyhow::anyhow!("clang rejected program.c: {diagnostic}"),
                FailureKind::Emitter,
            ));
        }
        return Err(annotate(
            anyhow::anyhow!("clang: {stderr}"),
            FailureKind::NativeBuild,
        ));
    }
    Ok(())
}

/// The first error clang located in the emitted translation unit itself.
///
/// Only a diagnostic whose own location is `source` is the emitter's: the
/// C the backend wrote. One located in a runtime header that the program
/// includes names that header (the program's line appears only in an
/// `In file included from` note), and is a native-build failure, as is a
/// driver failure with no location at all, such as a full output disk.
fn emitted_c_error<'a>(stderr: &'a str, source: &Utf8Path) -> Option<&'a str> {
    stderr.lines().find_map(|line| {
        let (line_number, rest) = line
            .strip_prefix(source.as_str())?
            .strip_prefix(':')?
            .split_once(':')?;
        let (column, rest) = rest.split_once(':')?;
        let numeric = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        (numeric(line_number) && numeric(column))
            .then(|| rest.strip_prefix(" error: "))
            .flatten()
    })
}

/// The `n` of a results file's `done <n>` line, if it has one.
fn run_done(path: &Utf8Path) -> Option<usize> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines()
        .last()?
        .strip_prefix("done ")?
        .trim()
        .parse()
        .ok()
}

/// What one side of the comparison produced: the cases' result lines, from the
/// results file, and the program's own output, from its stdout. Two streams,
/// compared separately, because a program may now print on purpose and a
/// result told from its output by shape could be spoofed by it.
struct Run {
    results: Vec<String>,
    output: output::Printed,
    segments: Vec<output::Segment>,
    /// The cases the compiled program stopped on by *throwing* -- an uncaught
    /// exception, `nts: uncaught ...` -- with the line it printed. Only these
    /// among the declines are paired with node's answer in [`report`]: a
    /// refusal is two languages answering differently, but a throw where node
    /// answered is one answer, and the compiled program got it wrong.
    thrown: Vec<(usize, String)>,
    /// The cases the compiled program declined: a run that stopped on its
    /// case without a supervisor stop and without a defect recorded for that
    /// run. `refused` also holds the case after a defect or a timeout, so the
    /// two sides stay aligned; this counts only the declines.
    declined: usize,
    incomplete: Vec<check_report::Incomplete>,
}

struct Replies {
    values: Vec<String>,
    held: Option<usize>,
    finished: bool,
}

fn replies(path: &Utf8Path) -> Replies {
    let mut values = std::fs::read(path)
        .map(|bytes| lines(&bytes))
        .unwrap_or_default();
    let mut held = None;
    values.retain(|line| {
        if let Some(value) = line.strip_prefix("meta nts-live-end ")
            && let Ok(count) = value.parse()
        {
            held = Some(count);
            false
        } else {
            true
        }
    });
    let finished = values.last().is_some_and(|last| last.starts_with("done "));
    if finished {
        values.pop();
    }
    Replies {
        values,
        held,
        finished,
    }
}

/// What one run of a case set left, for [`run_defects`].
struct RunEvidence<'a> {
    path: &'a Utf8Path,
    held: Option<usize>,
    /// Result lines read, and how many of them answered the cases asked.
    read: usize,
    reached: usize,
    asked: usize,
    finished: bool,
    status: std::process::ExitStatus,
    supervised: bool,
    complaint: &'a str,
}

/// The defects one run recorded about itself, whatever case it stopped on: a
/// leak, a `done` marker that disagrees with the lines read, a results file
/// truncated by a clean exit, a supervised stop whose complaint names one, or
/// an unsupervised run that answered every case and then failed or ended
/// without its `done` line.
fn run_defects(run: &RunEvidence<'_>) -> Vec<String> {
    let mut defects = Vec::new();
    if let Some(leak) = leak(run.held) {
        defects.push(leak);
    }
    // The marker agreeing with the reader: `done <n>` is the cases this run
    // answered, and the collector counts the lines it read. A harness that
    // miscounts is reported rather than trusted.
    if let Some(said) = run_done(run.path).filter(|said| *said != run.read) {
        defects.push(format!(
            "the harness wrote `done {said}` after {} result line(s)",
            run.read
        ));
    }
    if !run.finished && run.status.success() && run.reached < run.asked {
        defects.push(format!(
            "exited 0 after {} of {} case(s) without its `done` line: the results file is truncated",
            run.reached, run.asked
        ));
    }
    if run.supervised
        && let Stopped::Defect(what) = stopped_with(None, None, run.complaint)
    {
        defects.push(what);
    }
    if run.reached == run.asked && !run.supervised {
        if !run.status.success() {
            defects.push(format!(
                "the program exited {} after answering every case: {}",
                run.status, run.complaint
            ));
        }
        if !run.finished {
            defects.push(format!(
                "answered every case and ended without its `done` line: {}",
                run.complaint.lines().next().unwrap_or("no message")
            ));
        }
    }
    defects
}

/// Run a case set, restarting past whatever ends it.
///
/// A case can end the process -- an out-of-range index is the program keeping
/// the promise its `!` made -- and without restarting, one such case costs
/// every case after it. Node answers `undefined` for the same input, so the two
/// had nothing to compare there anyway; what matters is that the *rest* of the
/// program still gets checked.
///
/// Shared by both runners rather than written twice. The two lanes produce
/// different artifacts and start them differently, but "what does a run that
/// stopped early mean" is one question, and two answers to it would be two
/// different accountings of the same refusal.
fn collect_restarting<T: Into<call_activity::Finished>>(
    dir: &Utf8Path,
    results: &[String],
    refused: &mut Vec<usize>,
    aborts: &mut Vec<String>,
    timeouts: &mut usize,
    run_from: impl Fn(usize, &Utf8Path) -> Result<T>,
) -> Result<Run> {
    let total = results.len();
    let mut collected: Vec<String> = Vec::new();
    let mut output = output::Printed::default();
    let mut segments = Vec::new();
    let mut thrown: Vec<(usize, String)> = Vec::new();
    let mut declined = 0;
    let mut incomplete = Vec::new();
    let (mut from, mut restarts) = (0, 0);
    // Every restart advances `from` by at least one. The finite case list
    // bounds the work; a fixed restart cap would silently abandon its tail.
    while from < total {
        // One file per spawn, in this run's own directory: two lanes run at
        // once, and two writers appending to one file interleave into a
        // plausible-looking result set. **The spawner truncates, the harness
        // appends**: a file left by an earlier spawn goes here, before the
        // program starts, where the run boundary is known.
        let path = dir.join(format!("results-{restarts}.txt"));
        let _ = std::fs::remove_file(&path);
        let finished: call_activity::Finished = run_from(from, &path)?.into();
        let supervised = finished.incomplete.is_some();
        incomplete.extend(finished.incomplete);
        let run = finished.output;
        case_costs::child_result("program.attempt", &run);
        let Replies {
            values: produced,
            held,
            finished,
        } = replies(&path);
        let read = produced.len();
        // The cases answered: result lines, in the order they were asked for.
        //
        // **They arrive on a channel of their own**, the file named by
        // `NTS_DIFF_RESULTS`, not on stdout. Until 2026-09-26 the subject and the
        // instrument shared stdout, and once a compiled program could write it
        // on purpose, a result was told from output by its shape (`name at `) --
        // so `console.log("twice 7 ...")` could spoof, duplicate or hide a
        // case. Now every line of the file is a result by construction, and
        // the program's stdout is its output, compared as its own stream.
        // Every line of the file is a result; matching each against the case
        // expected next is now a check on the harness, not a way to tell
        // results from output.
        let reached = produced.iter().fold(0, |answered, line| {
            if results
                .get(from + answered)
                .is_some_and(|result| line.starts_with(result.as_str()))
            {
                answered + 1
            } else {
                answered
            }
        });
        collected.extend(produced);
        let complaint = String::from_utf8_lossy(&run.stderr);
        let stopped_case = reached < total - from;
        let stop = stopped_with(run.status.code(), signal_of(run.status), &complaint);
        let stopped_normally = stopped_case && !supervised && matches!(&stop, Stopped::Declined);
        let source_throw = output.record(
            &mut segments,
            from..from + reached + usize::from(stopped_case),
            &run,
            stopped_normally,
        );
        let defects = run_defects(&RunEvidence {
            path: &path,
            held,
            read,
            reached,
            asked: total - from,
            finished,
            status: run.status,
            supervised,
            complaint: &complaint,
        });
        // A run that recorded a defect did not decline the case it stopped on.
        let defected = !defects.is_empty();
        aborts.extend(defects);
        if reached == total - from {
            break;
        }
        if supervised {
            *timeouts += 1;
        } else {
            match stop {
                Stopped::Declined => {
                    if let Some(line) = source_throw {
                        thrown.push((from + reached, line));
                    }
                    if !defected {
                        declined += 1;
                    }
                }
                Stopped::Defect(what) => aborts.push(what),
            }
        }
        // The case after the last one that printed. A refusal leaves a gap on
        // this side, and the node side is trimmed to match by index below.
        refused.push(from + reached);
        from += reached + 1;
        restarts += 1;
    }
    Ok(Run {
        results: collected,
        output,
        segments,
        thrown,
        declined,
        incomplete,
    })
}

/// Write the already-validated JVM classes and runtime in their existing order.
fn write_jvm_artifacts(dir: &Utf8Path, emitted: &nts_codegen_jvm::Emitted) -> Result<Utf8PathBuf> {
    for class in &emitted.classes {
        let path = dir.join(class.path());
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, &class.bytes)?;
    }
    let jar = dir.join(nts_codegen_jvm::RUNTIME_JAR_NAME);
    std::fs::write(&jar, nts_codegen_jvm::program_runtime(emitted).jar)?;
    Ok(jar)
}

/// The JVM lane: classes, a jar, and `java`.
///
/// Everything upstream of this is shared -- the same HIR, the same testable
/// set, the same hostile pool, the same comparison against node. What differs
/// is that the artifact is a directory of class files rather than a linked
/// binary, so there is nothing for `render` to hand a linker and this is a
/// sibling of `run_native` rather than a third arm of it.
fn run_jvm(
    dir: &Utf8Path,
    CheckProgram {
        program, sources, ..
    }: CheckProgram<'_>,
    testable: &[Testable],
    refused: &mut Vec<usize>,
    aborts: &mut Vec<String>,
    timeouts: &mut usize,
) -> Result<Run> {
    let built = build_jvm(dir, program, sources, testable)?;
    // The shadow observes this per-call run; a whole program has no such run.
    let shadow = artifact_shadow::jvm(dir, &built.emitted, &built.jar, &built.cases);
    let execution = case_costs::span("program.total");
    let expected = results(testable);
    let total = expected.len();
    let run = collect_restarting(dir, &expected, refused, aborts, timeouts, |from, path| {
        case_costs::measure("program.attempt", || {
            call_activity::run(
                built.command(path, from),
                path,
                from,
                total,
                call_limits(Backend::Jvm)?,
            )
        })
    });
    drop(execution);
    artifact_shadow::finish_jvm(shadow, &run, refused, aborts, *timeouts);
    run
}

/// A JVM harness: the program's classes, the runtime jar, and the cases file
/// `nts.rt.Check` reads. A whole program (`whole_program`) runs the same
/// classes through `nts.rt.NtsMain` instead.
struct JvmBuild {
    classpath: String,
    cases: Utf8PathBuf,
    emitted: nts_codegen_jvm::Emitted,
    jar: Utf8PathBuf,
}

impl JvmBuild {
    /// The bounded `java` that runs the cases from `from`, its results to `path`.
    fn command(&self, path: &Utf8Path, from: usize) -> std::process::Command {
        let mut command = bounded_jvm();
        command
            .env("NTS_DIFF_RESULTS", path.as_str())
            .arg("-cp")
            .arg(&self.classpath)
            .arg("nts.rt.Check")
            .arg(self.cases.as_str())
            .arg(from.to_string());
        command
    }

    /// The bounded `java` that runs the program as a whole, through the
    /// shipped entry `nts build` launches (`nts.rt.NtsMain`).
    fn program(&self) -> std::process::Command {
        let mut command = bounded_jvm();
        command
            .arg("-cp")
            .arg(&self.classpath)
            .arg("nts.rt.NtsMain")
            .arg(nts_codegen_jvm::body::PROGRAM.replace('/', "."));
        command
    }
}

fn build_jvm(
    dir: &Utf8Path,
    program: &hir::Program,
    sources: &[nts_diagnostics::SourceFile],
    testable: &[Testable],
) -> Result<JvmBuild> {
    let emitted = case_costs::measure("jvm.emit", || nts_codegen_jvm::emit(program));
    require_emitted(&emitted.diagnostics, sources)?;
    let jar = case_costs::measure("jvm.toolchain", || write_jvm_artifacts(dir, &emitted))?;

    // The cases, as data. Generating and compiling a driver per case set would
    // put `javac` in this loop -- some 300ms against nine hundred cases -- to
    // build something thrown away immediately. `nts/rt/Check` is compiled once
    // into the jar and reflects; it is slow, and a correctness harness is the
    // one place that does not matter.
    let mut cases = String::new();
    // The backend's own facts, once: a split face is spelled as its interface.
    let facts = nts_codegen_jvm::JvmProgram::new(program);
    for (one, at, tuple) in interleaved(testable) {
        let Some(returns) = nts_codegen_jvm::types::entry_descriptor(
            nts_codegen_jvm::types::Shape::of(&facts),
            &one.returns,
        ) else {
            bail!(
                "`{}` returns a type the JVM backend rendered but this harness cannot",
                one.name
            );
        };
        let mut parameters = Vec::with_capacity(one.params.len());
        for (ty, _) in &one.params {
            let Some(descriptor) = nts_codegen_jvm::types::entry_descriptor(
                nts_codegen_jvm::types::Shape::of(&facts),
                ty,
            ) else {
                bail!(
                    "`{}` takes a type the JVM backend rendered but this harness cannot",
                    one.name
                );
            };
            parameters.push(descriptor);
        }
        // Comma-separated, because a descriptor is not one character. Packing
        // them as a string and indexing it per parameter was correct until the
        // first `Ljava/lang/String;` and then reported "the pool offered 0.5 to
        // a parameter the compiler proved is `j`" -- the `j` being the middle of
        // the descriptor. Found by `representable`, which is a check about
        // something else entirely refusing to believe a type it had never seen.
        //
        // After the return descriptor, what a null result stands for, which the
        // descriptor cannot say: `Ljava/lang/String;` is both `string | null`
        // and `string | undefined`, and node prints the two differently. C's
        // harness is told the same at `nts_check_show_string`.
        // Reflection needs the emitted name; comparison needs the source
        // identity from results(testable). Sharing one name made escaped JVM
        // names report zero reached cases despite executing the right methods.
        // The v2 marker also makes an older Check reject this header rather
        // than interpret the added identity as a parameter.
        let _ = write!(
            cases,
            "nts-check v2 {} {} {at} {returns} {} {}",
            nts_codegen_jvm::body::method_name(one.binding()),
            one.name,
            if one.result_absent == nts_core::hir::Absent::Null {
                "null"
            } else {
                "-"
            },
            if parameters.is_empty() {
                "-".to_owned()
            } else {
                parameters.join(",")
            }
        );
        for (slot, value) in tuple.iter().enumerate() {
            let descriptor = parameters.get(slot).map_or("D", String::as_str);
            if descriptor == nts_codegen_jvm::types::STRING_DESCRIPTOR {
                // The pool carries an *index* into `STRINGS` for a string slot,
                // so the harness has to build the string. Sent as its code
                // units rather than its text: no escaping rules, and a
                // surrogate pair arrives as the two units `length` counts.
                let text = string_at(*value);
                let units: Vec<String> = text
                    .encode_utf16()
                    .map(|unit| format!("{unit:x}"))
                    .collect();
                let _ = write!(cases, " s:{}", units.join(","));
                continue;
            }
            representable(*value, descriptor.as_bytes()[0])
                .with_context(|| format!("parameter {slot} of `{}`", one.name))?;
            let _ = write!(cases, " {:016x}", value.to_bits());
        }
        cases.push('\n');
    }
    let cases_path = dir.join("cases.txt");
    std::fs::write(&cases_path, cases)?;

    Ok(JvmBuild {
        classpath: format!("{dir}:{jar}"),
        cases: cases_path,
        emitted,
        jar,
    })
}

/// Whether a pool value is one the parameter's proved type can hold.
///
/// # Why this refuses rather than casts
///
/// The pool is doubles whatever the parameter is, so both harnesses have to
/// narrow. The C driver writes the narrowing as a literal cast in generated
/// source, where out of range is undefined and clang picks; this side would
/// narrow at run time, where the JVM saturates. The instinct is to make one
/// match the other.
///
/// That is the wrong goal, and asking which of them matches *node* shows why:
/// neither, because in the source there is no `int32` parameter at all. It is
/// `number`, and `I` exists only because the compiler **proved** the value is an
/// int32. So a pool value outside that range means one of two things -- the
/// proof is wrong, or [`inputs`] ignored it -- and both are findings.
///
/// Two harnesses quietly agreeing on a value the source cannot produce is
/// strictly worse than two that disagree, because the disagreement is at least
/// visible. So the narrowing is a checked claim rather than a conversion, and
/// if it never fires an assumption has become a checked one for nothing.
#[allow(
    clippy::cast_possible_truncation,
    reason = "the narrowing is the question: the round trip is what answers it"
)]
#[allow(
    clippy::float_cmp,
    reason = "exactness is the question. A tolerance here would accept a value \
              the parameter's proved type cannot hold, which is the thing being \
              checked -- and `-0.0 == 0.0` is wanted, since a boolean parameter \
              given the negative zero the pool carries is `false` on both sides"
)]
fn representable(value: f64, descriptor: u8) -> Result<()> {
    let whole = value.fract() == 0.0 && value.is_finite();
    let ok = match descriptor {
        b'D' => true,
        b'F' => f64::from(value as f32) == value,
        b'Z' => value == 0.0 || value == 1.0,
        b'J' => whole && value >= -(2f64.powi(63)) && value < 2f64.powi(63),
        _ => whole && value >= f64::from(i32::MIN) && value <= f64::from(i32::MAX),
    };
    if ok {
        return Ok(());
    }
    bail!(
        "the pool offered {value} to a parameter the compiler proved is `{}` -- \
         either that proof is wrong or the pool filter ignored it, and casting \
         here would hide whichever it is",
        descriptor as char
    );
}

/// A JVM child, bounded -- but not the way a native one is.
///
/// `bounded` caps *address space* at two gigabytes, which is right for a native
/// program and fatal for this one: `HotSpot` reserves far more virtual address
/// space than it commits -- heap, code cache, metaspace, GC structures -- and a
/// two-gigabyte `--as` stops it before `main`. The equivalent bound here is on
/// the heap, which is what a runaway actually consumes, so it is `-Xmx` and the
/// same timeout rather than `prlimit`.
///
/// `-XX:TieredStopAtLevel=1` and `-Xshare:auto` are not tuning: a correctness
/// harness runs each case once, so time spent in C2 is time spent compiling
/// code that runs a handful of times.
fn bounded_jvm() -> std::process::Command {
    let java = std::env::var("JAVA_HOME")
        .map_or_else(|_| "java".to_owned(), |home| format!("{home}/bin/java"));
    let mut command = std::process::Command::new(java);
    command.args(bounded_jvm_flags());
    command
}

/// The heap a JVM child may use: [`MEMORY_MB`], the bound a native child has.
///
/// One bound for every lane, because a program's legitimate working set does
/// not depend on its backend. The JVM's was a quarter of the native one, and
/// `tests/programs/overlong-string-results-raise` ran out of it building
/// strings still inside the language's limit, beside the shared 256 MiB
/// operand: node holds those as ropes and C builds them inside its two
/// gigabytes, so the JVM lane declined seven cases the others compared.
fn jvm_heap_flag() -> String {
    format!("-Xmx{MEMORY_MB}m")
}

/// [`bounded_jvm`]'s flags, which the artifact shadow records as they are.
pub(crate) fn bounded_jvm_flags() -> Vec<String> {
    [
        jvm_heap_flag(),
        "-XX:MaxMetaspaceSize=128m".to_owned(),
        "-XX:TieredStopAtLevel=1".to_owned(),
    ]
    .into_iter()
    .chain(nts_codegen_jvm::toolchain::vm_flags().map(str::to_owned))
    .collect()
}

/// One case's arguments: what to build, what to pass, what to give back.
///
/// A string argument is *made* here, so it is this driver's to release. Built
/// into named temporaries rather than passed inline because there has to be
/// something to release -- the liveness check measures what the *program*
/// holds, and a driver that kept every string it built reported its own hoard
/// as the program's leak. It did, on three examples.
fn arguments(one: &Testable, tuple: &[f64]) -> (String, Vec<String>, String) {
    let mut built = String::new();
    let mut given_back = String::new();
    let mut args = Vec::new();
    for (slot, (value, (ty, _))) in tuple.iter().zip(&one.params).enumerate() {
        if is_string(ty) {
            let _ = write!(
                built,
                "NtsString *arg{slot} = {}; ",
                c_string(string_at(*value))
            );
            let _ = write!(given_back, " nts_release((NtsHeader *)arg{slot});");
            args.push(format!("arg{slot}"));
        } else {
            args.push(format!("({}){}", c_type(ty), literal(*value)));
        }
    }
    (built, args, given_back)
}

/// Only counted native harnesses write a held count to the result channel.
fn leak(held: Option<usize>) -> Option<String> {
    held.filter(|&count| count != 0)
        .map(|count| format!("{count} object(s) still live after native teardown"))
}

/// The Node oracle driver imports the source and writes one result per case
/// into `NTS_DIFF_RESULTS`, in exactly the order of the compiled arm.
/// A source throw or rejection is recorded separately from a returned value.
/// The node driver for a population: its cases, or, for a population of no
/// cases, the whole program (`whole_program::driver`).
fn driver(import: &str, testable: &[Testable], engine: Engine) -> String {
    if testable.is_empty() {
        return whole_program::driver(import);
    }
    driver_cases(import, &interleaved(testable), engine)
}

/// The driver's fixed part: its imports, its results channel and the
/// encoders every case's answer goes through, before the module loads.
fn driver_prelude(load: &str) -> String {
    format!(
        "import {{ openSync, writeSync, closeSync }} from \"node:fs\";\n\
         import {{ createHash }} from \"node:crypto\";\n\
         import {{ setImmediate as completeTurn }} from \"node:timers\";\n\
         // Results to their own file, as on the compiled side: stdout is the\n\
         // program's, and its `console.log` is compared as output, never\n\
         // mistaken for a case.\n\
         const resultsFd = openSync(process.env.NTS_DIFF_RESULTS, \"a\");\n\
         function emit(line) {{ writeSync(resultsFd, line); }}\n\
         {load}\
         const view = new DataView(new ArrayBuffer(8));\n\
         function showString(name, at, s) {{\n\
         \x20 // The compiled side answers `undefined` for an absent string, and\n\
         \x20 // reading `.length` here threw where it segfaulted there. `null`\n\
         \x20 // is printed as itself rather than folded in with `undefined`:\n\
         \x20 // the compiler represents both as the null pointer, so folding\n\
         \x20 // them would make a `string | null` export *agree* about a\n\
         \x20 // difference it cannot represent.\n\
         \x20 if (s === undefined) {{ emit(`${{name}} ${{at}} undefined\\n`); return; }}\n\
         \x20 if (s === null) {{ emit(`${{name}} ${{at}} null\\n`); return; }}\n\
         \x20 // Past the row limit, its length and the SHA-256 of its code units,\n\
         \x20 // little-endian, hashed a slice at a time: no row passes a few\n\
         \x20 // tens of KiB, and the compiled side writes the same. Within it, its\n\
         \x20 // units joined once, never one string per character.\n\
         \x20 if (s.length > {STRING_ROW_UNITS}) {{\n\
         \x20   const digest = createHash(\"sha256\");\n\
         \x20   for (let i = 0; i < s.length; i += 32768) digest.update(Buffer.from(s.slice(i, i + 32768), \"utf16le\"));\n\
         \x20   emit(`${{name}} ${{at}} str ${{s.length}} sha256 ${{digest.digest(\"hex\")}}\\n`);\n\
         \x20   return;\n\
         \x20 }}\n\
         \x20 const units = new Array(s.length);\n\
         \x20 for (let i = 0; i < s.length; i++) units[i] = s.charCodeAt(i);\n\
         \x20 emit(`${{name}} ${{at}} str ${{s.length}}${{s.length ? \",\" + units.join(\",\") : \"\"}}\\n`);\n\
         }}\n\
         function show(name, at, value) {{\n\
         \x20 const n = Number(value);\n\
         \x20 if (Number.isNaN(n)) {{ emit(`${{name}} ${{at}} nan\\n`); return; }}\n\
         \x20 view.setFloat64(0, n);\n\
         \x20 const bits = view.getBigUint64(0).toString(16).padStart(16, \"0\");\n\
         \x20 emit(`${{name}} ${{at}} ${{bits}}\\n`);\n\
         }}\n"
    )
}

fn driver_cases(import: &str, cases: &[DriverCase<'_>], engine: Engine) -> String {
    let load = engine.load_module(import);
    let mut driver = driver_prelude(&load);
    driver.push_str(engine.stop_handler());
    let count = cases.len();
    for (one, at, tuple) in cases {
        // A method lowers to `Class#method`, which is not an export.
        let exported = one.name.replace('#', "__");
        {
            let args: Vec<String> = tuple
                .iter()
                .zip(&one.params)
                .map(|(value, (ty, _))| {
                    if is_string(ty) {
                        return js_string(string_at(*value));
                    }
                    if matches!(ty, HirType::Bool) {
                        return if *value == 0.0 { "false" } else { "true" }.to_owned();
                    }
                    if value.is_nan() {
                        "NaN".to_owned()
                    } else if *value == 0.0 && value.is_sign_negative() {
                        "-0".to_owned()
                    } else {
                        format!("{value:?}")
                    }
                })
                .collect();
            let payload = settles_with(&one.returns);
            let show = if is_string(payload.unwrap_or(&one.returns)) {
                "showString"
            } else {
                "show"
            };
            // `await` is the node side of running the loop to quiescence. It is
            // also why the driver is a module rather than a script: top-level
            // await needs one.
            //
            // A settled `Promise<void>` is `undefined`, which `show` would
            // print as NaN -- so it takes the same spelling the native side
            // gives it, and the two compare.
            let call = format!("m.{exported}({})", args.join(", "));
            // A rejected promise makes `await` throw, and an uncaught throw
            // ends the driver -- so one rejecting case cost every case after
            // it. Caught, "rejected" is an answer, and it is the same answer
            // the native side prints, so the two compare.
            let _ = match payload {
                Some(HirType::Void) => writeln!(
                    driver,
                    "try {{ await {call}; emit(`{} {at} undefined\n`); }} \
                     catch (error) {{ stopped({:?}, {at}, error, \"rejected\"); }}",
                    one.name, one.name
                ),
                Some(_) => writeln!(
                    driver,
                    "try {{ {show}({:?}, {at}, await {call}); }} \
                     catch (error) {{ stopped({:?}, {at}, error, \"rejected\"); }}",
                    one.name, one.name
                ),
                // The same guard the two arms above have, for the same
                // reason, arrived late. An uncaught throw ends the module --
                // "one rejecting case cost every case after it" is written up
                // there about promises, and a *synchronous* throw does exactly
                // the same thing and had no catch at all.
                //
                // `benchmarks/cases/fib` is where it showed: the pool hands it
                // 2147483647 and node raises `RangeError: Maximum call stack
                // size exceeded`, so the driver died at case 20 and the
                // fourteen after it were never asked. The compiled program
                // exhausted its stack on precisely the same five values, so
                // both sides had nothing -- but only one of them said so, and
                // the other silently stopped.
                //
                // `threw` rather than `rejected`, which is a settled promise
                // and a different fact. Where the compiled side also refused,
                // the line is dropped with the rest at that index and the case
                // is skipped; where the compiled side *answered*, `threw`
                // against a number is a disagreement, which is what a
                // divergence between the two is supposed to look like.
                None => writeln!(
                    driver,
                    "try {{ {show}({:?}, {at}, {call}); }} \
                     catch (error) {{ stopped({:?}, {at}, error, \"threw\"); }}",
                    one.name, one.name
                ),
            };
        }
    }
    // The terminal marker follows both the cases and their printed output.
    let _ = writeln!(
        driver,
        "await new Promise(resolve => completeTurn(resolve)); \
         await Promise.all([process.stdout, process.stderr].map(stream => \
           new Promise(resolve => stream.write(\"\", resolve)))); \
         emit(\"done {count}\\n\"); closeSync(resultsFd); process.exit(0);"
    );
    driver
}

/// Which engine a driver's import is run on.
#[derive(Clone, Copy)]
enum Engine {
    Node,
}

impl Engine {
    fn stop_handler(self) -> &'static str {
        match self {
            Self::Node => {
                "function stopped(name, at, error, word) { emit(`${name} ${at} ${word}\\n`); }\n"
            }
        }
    }

    fn load_module(self, import: &str) -> String {
        match self {
            Self::Node => format!("const m = await import({import:?});\n"),
        }
    }
}

fn run_node_cases(
    dir: &Utf8Path,
    entry: &Utf8Path,
    cases: &[DriverCase<'_>],
    sources: &[nts_diagnostics::SourceFile],
    coverage: &oracle_coverage::Coverage,
    emitted: &oracle_emit::Prepared,
) -> Result<Run> {
    let absolute = entry
        .canonicalize_utf8()
        .with_context(|| format!("locating {entry}"))?;
    execute_node_driver(
        dir,
        entry,
        &driver_cases(&format!("file://{absolute}"), cases, Engine::Node),
        Some(sources),
        coverage,
        emitted,
    )
    .map(|(run, _)| run)
}

/// A driver ready to run under the sealed oracle image: its file, its own
/// results channel, and the loader state that proves the image served it.
struct NodeLaunch {
    command: std::process::Command,
    results: Utf8PathBuf,
    loader: oracle_emit::ExecutionState,
}

impl NodeLaunch {
    fn new(dir: &Utf8Path, driver_text: &str, emitted: &oracle_emit::Prepared) -> Result<Self> {
        let path = dir.join("check_driver.mjs");
        std::fs::write(&path, driver_text)?;
        let results = dir.join("results-node.txt");
        let _ = std::fs::remove_file(&results);
        // This path is never reused; nested children append to the same execution.
        let loader = oracle_emit::execution_state(emitted)?;
        oracle_emit::capture_execution_driver(emitted, &loader.path, &path)?;
        let mut command = oracle_emit::node_command();
        command
            .args(&emitted.args)
            .arg("--no-warnings")
            .arg(&path)
            .env("NTS_DIFF_RESULTS", &results)
            .env("NTS_ORACLE_EMIT_STATUS", &loader.path)
            .env("NTS_ORACLE_EMIT_MANIFEST", &emitted.manifest)
            .env(
                "NTS_ORACLE_SNAPSHOT",
                serde_json::to_string(&emitted.snapshot)?,
            );
        Ok(Self {
            command: without_colour(command),
            results,
            loader,
        })
    }

    /// Run it under the oracle's supervisor, and prove the image loaded it.
    fn run(mut self, entry: &Utf8Path) -> Result<oracle_run::Finished> {
        let mut held = None;
        let output = case_costs::child("oracle.execute", || {
            let finished = oracle_run::execute(&self.command, entry)?;
            held = Some((finished.status, finished.resident_peak_bytes));
            Ok::<_, anyhow::Error>(finished.output)
        })?;
        oracle_emit::ensure_loaded(&mut self.loader)?;
        let (status, resident_peak_bytes) = held.context("oracle execution left no status")?;
        Ok(oracle_run::Finished {
            output,
            status,
            resident_peak_bytes,
        })
    }
}

/// The run, and the most the oracle's own resident scope held: a
/// measurement beside the answer, never part of it or of its status.
fn execute_node_driver(
    dir: &Utf8Path,
    entry: &Utf8Path,
    driver_text: &str,
    sources: Option<&[nts_diagnostics::SourceFile]>,
    coverage: &oracle_coverage::Coverage,
    emitted: &oracle_emit::Prepared,
) -> Result<(Run, Option<u64>)> {
    // The shadow reads the driver the launch writes.
    let launch = NodeLaunch::new(dir, driver_text, emitted)?;
    let shadow = sources.and_then(|sources| artifact_shadow::oracle(dir, sources, emitted));
    let results_path = launch.results.clone();
    let mut status = serde_json::Value::Null;
    let mut completion = serde_json::Value::Null;
    let mut resident_peak_bytes = None;
    let result = launch
        .run(entry)
        .map(|finished| {
            status = finished.status;
            resident_peak_bytes = finished.resident_peak_bytes;
            finished.output
        })
    .and_then(|output| {
        let mut rows = std::fs::read(&results_path)
            .map(|bytes| lines(&bytes))
            .unwrap_or_default();
        let done = rows.last()
            .and_then(|line| line.strip_prefix("done "))
            .and_then(|n| n.parse::<usize>().ok());
        if done.is_some() {
            rows.pop();
        }
        let delivered = rows.len();
        if !status["budget"].is_null() {
            return Err(oracle_coverage::BudgetExceeded { budget: status["budget"].clone(), recorded: coverage.budget.is_some() }.into());
        }
        let measured = oracle_coverage::measured_rows(rows, done, &status, coverage);
        completion = serde_json::json!({"required":coverage.count,"delivered":delivered,
            "done":done,"case_key":coverage.key,"measured":measured.is_ok()});
        if measured.is_err() {
            completion["raw_results"] = std::fs::read_to_string(&results_path).ok().into();
            completion["stderr"] = String::from_utf8_lossy(&output.stderr).into_owned().into();
            completion["stdout"] = String::from_utf8_lossy(&output.stdout).into_owned().into();
        }
        case_costs::event(serde_json::json!({"event":"oracle.result","required":coverage.count,
            "delivered":delivered,"done":done,"case_key":coverage.key,"status":status,"provisional":true,"snapshot_finalization":"pending","measured":false,"rows_complete":measured.is_ok()}));
        Ok(Run {
            results: measured?,
            output: output::Printed { stdout: output.stdout, stderr: output.stderr },
            segments: Vec::new(),
            thrown: Vec::new(),
            declined: 0,
            incomplete: Vec::new(),
        })
    });
    artifact_shadow::finish_oracle(shadow, &result, &status, &completion);
    result.map(|run| (run, resident_peak_bytes))
}

/// Execute a captured plan with the same supervisor and completion reader as
/// `check`. The owning producer must finalize the snapshot before publishing
/// this provisional result. Consumers never need an SDK.
///
/// # Errors
/// Returns an instrument error for a changed plan, prepared image, incomplete
/// population, or any unmeasured Node execution.
pub fn execute_oracle_plan(
    plan_file: &Utf8Path,
    expected_sha256: &str,
    manifest: &Utf8Path,
    directory: &Utf8Path,
) -> Result<serde_json::Value> {
    let bytes = std::fs::read(plan_file)?;
    if oracle_emit::digest(&bytes) != expected_sha256 {
        bail!("oracle execution plan changed");
    }
    let plan: serde_json::Value = serde_json::from_slice(&bytes)?;
    let text = |key: &str| -> Result<&str> {
        plan[key]
            .as_str()
            .with_context(|| format!("oracle execution plan has no {key}"))
    };
    let entry = Utf8Path::new(text("entry")?);
    let project = Utf8Path::new(text("tsconfig")?);
    let count = plan["case_count"]
        .as_u64()
        .and_then(|count| usize::try_from(count).ok())
        .context("oracle execution plan has no case count")?;
    if plan["version"] != 2
        || !entry.is_absolute()
        || !project.is_absolute()
        || plan["cases"].as_array().map(Vec::len) != Some(count)
    {
        bail!("oracle execution plan identity is invalid");
    }
    let prepared = oracle_emit::read_prepared(manifest, entry, project)?;
    std::fs::create_dir_all(directory)?;
    // A population of no cases is a whole program: its answer is what it
    // printed and how it ended, not rows.
    if count == 0 {
        return match whole_program::execute(directory, entry, text("driver")?, &prepared) {
            Ok((answer, resident_peak_bytes)) => {
                Ok(serde_json::json!({"version":1,"provisional":true,
                "program":{"stdout":answer.stdout,"exitCode":answer.exit_code},
                "residentPeakBytes":resident_peak_bytes}))
            }
            Err(error) => match error.downcast_ref::<oracle_coverage::BudgetExceeded>() {
                Some(budget) => Ok(serde_json::json!({"version":1,"provisional":true,
                    "budget":budget.budget,"recorded":budget.recorded})),
                None => Err(error),
            },
        };
    }
    let coverage = oracle_coverage::Coverage {
        count,
        key: text("case_key")?.to_owned(),
        budget: oracle_coverage::recorded_budget(entry, text("backend")?, text("case_key")?)?,
    };
    let (run, resident_peak_bytes) = match execute_node_driver(
        directory,
        entry,
        text("driver")?,
        None,
        &coverage,
        &prepared,
    ) {
        Ok(done) => done,
        Err(error) => {
            if let Some(budget) = error.downcast_ref::<oracle_coverage::BudgetExceeded>() {
                return Ok(
                    serde_json::json!({"version":1,"provisional":true,"budget":budget.budget,"recorded":budget.recorded}),
                );
            }
            return Err(error);
        }
    };
    // The producer owns finalization and only then publishes the improvement
    // hint. The oracle's resident peak sizes its case's next token.
    Ok(
        serde_json::json!({"version":1,"provisional":true,"rows":run.results,
        "stdout":run.output.stdout,"stderr":run.output.stderr,
        "residentPeakBytes":resident_peak_bytes}),
    )
}

/// The node oracle, uncoloured whatever shell launched it.
///
/// **The oracle's output is decided by the oracle, not by the shell that
/// launched it.** `console.log` colourises through `util.inspect` when the
/// stream says colour is wanted, and `FORCE_COLOR` says so even into a pipe: a
/// developer shell exporting it turned `tests/programs/console` into 74
/// disagreements that were entirely escape codes, on one machine and not
/// another. Removed, and `NO_COLOR` set so the intent is stated rather than
/// implied by the absence of two variables.
fn without_colour(mut command: std::process::Command) -> std::process::Command {
    command
        .env_remove("FORCE_COLOR")
        .env_remove("CLICOLOR_FORCE")
        .env("NO_COLOR", "1");
    command
}

fn lines(bytes: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(str::to_owned)
        .collect()
}

/// What a run compared, and what it found.
#[derive(Debug, Default)]
pub struct Report {
    /// Exported functions with scalar arguments and a scalar result.
    pub functions: usize,
    /// Whole programs compared: 1 for a source with no case to call, which
    /// runs once on each side and is compared whole (`whole_program`), else 0.
    pub programs: usize,
    /// Cases both sides reached.
    pub checked: usize,
    /// Cases the pool asked for. Larger than `checked` when a side ran out of
    /// time, which a pool value in a loop bound will do.
    pub expected: usize,
    /// Cases the compiled program declined to answer -- an index its `!`
    /// promised was in range and was not, most often.
    pub refused: usize,
    /// Cases with no available compiled binding, included in `refused`.
    pub unavailable: usize,
    /// Delivered Node result rows from the complete shared source population.
    pub node_received: usize,
    /// Compiler refusals with stable identifiers, separate from rendered prose.
    pub refusals: Vec<check_report::Refusal>,
    /// Cases that differed in the last bits of a result the specification
    /// leaves approximate, and were accepted for that reason. Reported rather
    /// than swallowed: a tolerance nobody can see is a tolerance nobody can
    /// tell has grown.
    pub approximated: usize,
    /// Every disagreement, as the two lines that differ.
    pub disagreements: Vec<(String, String)>,
    /// Aborts the compiled program ended a case on that were *not* the one a
    /// program is allowed to make. See [`EXPECTED_ABORT`].
    pub aborts: Vec<String>,
    /// Cases the compiled program did not finish inside the harness's time.
    ///
    /// Its own field because it is its own fact. Reported and not fatal -- a
    /// pool value in a loop bound asks for two billion iterations and the
    /// program does exactly what that asks -- but never again spelled as
    /// "declined", which is what a program keeping the promise its `!` made
    /// does. A refused construct and an unmeasurable one must not look alike.
    pub timeouts: usize,
    /// The supervisor's liveness observations, retained even after every answer.
    pub incomplete: Vec<check_report::Incomplete>,
    /// A source the oracle records have no row for yet: nothing was compared
    /// with node, and the full check records it after landing. A pending
    /// source with cases still ran its compiled side, so `functions`,
    /// `expected`, `refused`, `unavailable`, `aborts`, `timeouts` and
    /// `incomplete` say what that run decided alone; `checked` and
    /// `node_received` stay zero.
    pub pending: Option<check_report::Pending>,
}

impl Report {
    /// Whether the two sides agreed on everything they both reached.
    ///
    /// A run that reached *nothing* agreed on nothing, and this used not to
    /// say so. Every case declining is how a program that stops on all input
    /// looks from here, and the report printed `checked 0 of 29 cases` and
    /// `agreed on every case` one line apart -- over a module whose global was
    /// never initialized, because the initializer had been refused and the
    /// functions reading it were emitted anyway.
    ///
    /// The declines themselves are legitimate and stay tolerated: `xs.at(i)!`
    /// out of range is the program's own assertion failing, and node answers
    /// `undefined` where the compiled program stops, so there is nothing to
    /// compare. What is not legitimate is calling a run agreed when it is
    /// *all* of them.
    #[must_use]
    pub fn agreed(&self) -> bool {
        self.checked > 0
            && self.disagreements.is_empty()
            && self.aborts.is_empty()
            && self.incomplete.is_empty()
    }
}

fn output_disagreements(ours: &[String], theirs: &[String]) -> Vec<(String, String)> {
    let mut disagreements = Vec::new();
    for at in 0..ours.len().max(theirs.len()) {
        let mine = ours.get(at).map_or("(no line)", String::as_str);
        let node = theirs.get(at).map_or("(no line)", String::as_str);
        if mine != node {
            disagreements.push((
                format!("output {at}: {mine}"),
                format!("output {at}: {node}"),
            ));
        }
    }
    disagreements
}

fn report(
    native_run: &Run,
    engine_run: &Run,
    testable: &[Testable],
    refused: &[usize],
    approximate: &std::collections::HashSet<String>,
    compare_output: bool,
) -> Report {
    // The native side skipped the cases it refused, so the node side's lines
    // are dropped at the same indices to line the two up again. Dropping rather
    // than comparing is the right thing: node answered `undefined` where the
    // compiled program declined to answer at all, and that is a difference
    // between the two languages rather than between the two compilers.
    //
    // A case's *result* line is dropped, found by counting result lines in
    // the order the cases ran. What a program prints itself (`console.log`)
    // is no longer among them: results arrive on their own file, and the
    // program's stdout is compared as a separate stream below.
    //
    // **Except a throw where node answered.** `nts: uncaught` was a decline
    // on the claim that node's driver "reports the same event as `threw`",
    // and nothing checked it: on 2026-09-30 an example read "agreed on every
    // case" while 17 of its cases ended in an uncaught `TypeError` where node
    // answered 4. So an uncaught stop is skipped only when node threw at that
    // case too; otherwise it is a disagreement, the compiled throw against
    // node's answer. A refusal (`nts: refused:`) keeps the skip.
    let native = &native_run.results;
    let results = results(testable);
    let mut case = 0;
    let mut threw_against = Vec::new();
    let mut engine: Vec<&String> = Vec::new();
    for line in &engine_run.results {
        let Some(result) = results
            .get(case)
            .filter(|result| line.starts_with(result.as_str()))
        else {
            engine.push(line);
            continue;
        };
        case += 1;
        if !refused.contains(&(case - 1)) {
            engine.push(line);
            continue;
        }
        if let Some((_, said)) = native_run.thrown.iter().find(|(at, _)| *at == case - 1)
            && *line != format!("{result}threw")
        {
            threw_against.push((format!("{result}{said}"), line.clone()));
        }
    }

    let compared = native.len().min(engine.len());
    // Cases, not lines, for the same reason: a result line is `name at value`.
    let keys: std::collections::HashSet<&str> = results.iter().map(String::as_str).collect();
    let checked = native[..compared]
        .iter()
        .filter(|line| {
            let mut spaces = line.match_indices(' ').map(|(at, _)| at);
            spaces
                .nth(1)
                .is_some_and(|second| keys.contains(&line[..=second]))
        })
        .count();
    let mut disagreements = Vec::new();
    let answered_where_we_threw = threw_against.len();
    disagreements.append(&mut threw_against);
    let mut approximated = 0;
    for at in 0..compared {
        let name = native[at].split(' ').next().unwrap_or_default();
        let loose = approximate.contains(name);
        if native[at] == *engine[at] {
            continue;
        }
        if agrees(&native[at], engine[at], loose) {
            approximated += 1;
            continue;
        }
        disagreements.push((native[at].clone(), engine[at].clone()));
    }
    // The program's own output, compared on its own now that results have a
    // channel of theirs: line for line, and a line one side printed and the
    // other did not is a disagreement, not a trailing detail.
    if compare_output {
        disagreements.extend(output_disagreements(
            &lines(&native_run.output.stdout),
            &lines(&engine_run.output.stdout),
        ));
    }
    Report {
        functions: testable.len(),
        programs: 0,
        checked: checked + answered_where_we_threw,
        expected: results.len(),
        refused: refused.len() - answered_where_we_threw,
        unavailable: 0,
        node_received: engine_run.results.len(),
        refusals: Vec::new(),
        approximated,
        disagreements,
        aborts: Vec::new(),
        timeouts: 0,
        incomplete: Vec::new(),
        pending: None,
    }
}

#[cfg(test)]
mod structural_cast_array_stop {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    const TEST: &str = "structural_cast_array_stop::a_cast_stop_uses_cores_reason_on_every_backend";
    const EXPECTED: &str = "nts: refused at run time: the field `stack` read through structural cast `{ stack?: string }` at nts-workspace:///src/main.ts:11:25 on an object whose layout supplies no accessor for it";

    #[test]
    fn a_cast_stop_uses_cores_reason_on_every_backend() {
        if std::env::var_os("NTS_CAST_STOP_ARM").is_none() {
            // Each runner reads its backend from the environment. Child test
            // processes keep that choice isolated from concurrent tests.
            for backend in ["c", "llvm", "jvm"] {
                let output = crate::self_test::run(TEST, |command| {
                    command
                        .env("NTS_CAST_STOP_ARM", backend)
                        .env("NTS_BACKEND", backend);
                });
                assert!(
                    output.status.success(),
                    "{backend}: {}{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            return;
        }
        let fixture = include_str!(
            "../../../tests/outcomes/a-structural-cast-of-an-erased-array-needs-a-field-reader/src/main.ts"
        );
        let helpers = fixture.split_once("export function array").unwrap().0;
        // Each ordinary receiver differs from the stopped arm only in kind.
        check_case(
            "missing",
            &format!(
                "{helpers}export function aControl(n: number): string {{ return kindOf(new Missing()); }}\nfunction zStopped(n: number): string {{ return kindOf([n]); }}\n"
            ),
            EXPECTED,
        );
        // A mismatch must use the same core reason for the face's own shape.
        check_case(
            "own-shape",
            "function kindOf(value: unknown): string {\n  const held = value as { stack?: string };\n  return typeof held.stack;\n}\nexport function aControl(n: number): string {\n  const own: { stack?: string } = { stack: String(n) };\n  return kindOf(own);\n}\nfunction zStopped(n: number): string { return kindOf([n]); }\n",
            &EXPECTED.replace(":11:25", ":2:25"),
        );
        // An assertion supplies no proof that `in` has an object operand.
        // JavaScript throws here; until that TypeError is catchable, core's
        // named stop must survive every backend. The guard changes one thing.
        check_case(
            "non-object-in",
            "function contains(value: unknown): boolean {\n  const held = value as { side: number };\n  return \"side\" in held;\n}\nexport function aControl(n: number): boolean {\n  const value: unknown = n === 27 ? n : { side: n };\n  return typeof value === \"object\" && value !== null && contains(value);\n}\nfunction zStopped(n: number): boolean {\n  const value: unknown = n === 27 ? n : { side: n };\n  return contains(value);\n}\n",
            "nts: refused at run time: property membership for `side` through structural cast `{ side: number }` at nts-workspace:///src/main.ts:2:25 on a non-object, whose TypeError this compiler does not yet lower",
        );
    }

    fn check_case(label: &str, source: &str, expected: &str) {
        let path = crate::scratch::ScratchDir::path_in_target(&format!("nts-cast-stop-{label}"));
        std::fs::create_dir_all(path.join("src")).unwrap();
        let scratch = path;
        let main = scratch.join("src/main.ts");
        std::fs::write(&main, source).unwrap();
        let config = scratch.join("tsconfig.json");
        let base = Utf8Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tsconfig.fixtures.json");
        std::fs::write(
            &config,
            serde_json::json!({"extends": base, "include": ["src/main.ts"]}).to_string(),
        )
        .unwrap();
        let mut frontend = Frontend::new(&scratch).with_checkers(std::num::NonZeroU16::MIN);
        let control = check(&config, &mut frontend).unwrap();
        assert_eq!((control.functions, control.checked), (1, 29));
        assert!(control.agreed(), "{control:?}");
        std::fs::write(
            &main,
            source.replace("function zStopped", "export function zStopped"),
        )
        .unwrap();
        let report = check(&config, &mut frontend).unwrap();
        assert_eq!(report.functions, 2);
        assert_eq!(report.disagreements, Vec::<(String, String)>::new());
        assert!(
            !report.aborts.is_empty(),
            "{label}: the unsupported arm must stop: {report:?}"
        );
        assert!(
            report.aborts.iter().all(|reason| reason == expected),
            "{:?}",
            report.aborts
        );
        assert!(!report.agreed(), "a named compiler stop is not agreement");
    }
}

#[cfg(test)]
mod classification {
    use super::{Stopped, stopped_with};

    /// The text `java` actually prints, kept verbatim rather than paraphrased:
    /// the classifier reads stderr, so a test that invented its own wording
    /// would agree with itself about a format nothing produces.
    const VERIFY_ERROR: &str = "Exception in thread \"main\" java.lang.VerifyError: Bad type on operand stack\nException Details:\n  Location:\n    nts/gen/Program.subclassChain(D)D @19: invokestatic\n  Reason:\n    Type 'nts/gen/Counter' (current frame, stack[0]) is not assignable to 'nts/gen/Labelled'\n";

    #[test]
    fn a_class_that_will_not_verify_is_a_defect() {
        assert!(
            matches!(stopped_with(None, None, VERIFY_ERROR), Stopped::Defect(_)),
            "a VerifyError read as a declined case, which is how              `tests/programs/fluent-this` reported seventeen bounds failures about a              file with no subscript in it"
        );
    }

    #[test]
    fn every_linkage_failure_is_a_defect() {
        // Each of these means the class is wrong rather than the program
        // computing something wrong, and there is no input for which any of
        // them is a legitimate answer.
        for name in [
            "NoSuchMethodError",
            "AbstractMethodError",
            "ClassFormatError",
            "IllegalAccessError",
            "IncompatibleClassChangeError",
            "NoClassDefFoundError",
            "NoSuchFieldError",
            "UnsupportedClassVersionError",
        ] {
            let complaint =
                format!("Exception in thread \"main\" java.lang.{name}: nts/gen/Program\n");
            assert!(
                matches!(stopped_with(None, None, &complaint), Stopped::Defect(_)),
                "{name} read as a declined case"
            );
        }
    }

    #[test]
    fn a_refusal_is_still_a_declined_case() {
        // The other half, and the reason this is not simply "non-empty stderr
        // is a defect": a program that declines an input says so on stderr and
        // exits non-zero, and that is the normal, expected outcome for a pool
        // value outside a parameter's proved type.
        assert!(matches!(
            stopped_with(None, None, "nts: refused: index 5 is outside [0, 3)\n"),
            Stopped::Declined
        ));
        assert!(matches!(
            stopped_with(None, None, "nts: out of memory\n"),
            Stopped::Declined
        ));
    }
}

#[cfg(test)]
mod ingress_pools {
    use super::{Facts, HirType, POOL, STRINGS, input_fits, inputs, tuples};

    fn bits(values: &[f64]) -> Vec<u64> {
        values.iter().map(|value| value.to_bits()).collect()
    }

    #[test]
    fn literal_and_enum_declarations_add_edges_without_removing_other_arrivals() {
        let literal = inputs(&HirType::NUMBER, Facts::constant(64.0));
        assert_eq!(bits(&literal[..POOL.len()]), bits(POOL));
        assert_eq!(
            literal.last().map(|value| value.to_bits()),
            Some(64.0_f64.to_bits())
        );
        let enumeration = inputs(&HirType::NUMBER, Facts::new(0.0, 3.0, true, false, false));
        assert_eq!(bits(&enumeration), bits(POOL));
        for value in [-1.0_f64, 0.5, f64::NAN] {
            assert!(bits(&enumeration).contains(&value.to_bits()));
        }
    }

    #[test]
    fn unconstrained_numeric_and_string_populations_keep_their_order_and_bits() {
        assert_eq!(bits(&inputs(&HirType::NUMBER, Facts::TOP)), bits(POOL));
        let string = HirType::Managed(nts_core::hir::ManagedType::String);
        let strings = inputs(&string, Facts::BOTTOM);
        assert_eq!(strings.len(), STRINGS.len());
        assert_eq!(strings, vec![0.0, 1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn widening_a_parameter_keeps_the_other_parameters_existing_calls() {
        let calls = tuples(&[
            (HirType::NUMBER, Facts::TOP),
            (HirType::NUMBER, Facts::constant(1000.0)),
        ]);
        for &value in POOL {
            assert!(
                calls
                    .iter()
                    .any(|call| bits(call) == bits(&[value, 1000.0]))
            );
            assert!(
                calls
                    .iter()
                    .any(|call| bits(call) == bits(&[super::QUIET, value]))
            );
        }
        assert_eq!(calls.len(), 2 * POOL.len());
    }

    #[test]
    fn integer_and_float_abis_never_change_a_generated_argument() {
        let byte = HirType::Int {
            bits: 8,
            signed: false,
        };
        let values = inputs(&byte, Facts::constant(64.0));
        assert!(values.contains(&64.0) && values.contains(&255.0));
        for invalid in [-1.0_f64, -0.0, 0.5, 256.0, f64::NAN] {
            assert!(!input_fits(&byte, invalid));
        }
        let float = HirType::Float { bits: 32 };
        assert!(input_fits(&float, 0.5) && input_fits(&float, -0.0));
        assert!(!input_fits(&float, 3.7));
        for edge in [f64::NEG_INFINITY, f64::INFINITY, -0.0, f64::NAN] {
            assert!(input_fits(&float, edge), "float32 can preserve {edge:?}");
        }
        for overflow in [f64::MIN, f64::MAX] {
            assert!(!input_fits(&float, overflow));
            assert!(input_fits(&HirType::NUMBER, overflow));
        }
        let default = inputs(&float, Facts::constant(f64::MAX));
        assert!(bits(&default).contains(&(-0.0_f64).to_bits()));
        assert!(bits(&default).contains(&f64::NAN.to_bits()));
        assert!(!bits(&default).contains(&f64::MAX.to_bits()));
        let int64 = HirType::Int {
            bits: 64,
            signed: true,
        };
        assert!(input_fits(&int64, -2.0_f64.powi(63)));
        assert!(input_fits(&int64, 2.0_f64.powi(63).next_down()));
        assert!(!input_fits(&int64, 2.0_f64.powi(63)));
    }
}

#[cfg(test)]
mod tests {
    use super::{Stopped, stopped_with};

    /// The distinction the whole check rests on, asked of each case that has
    /// actually occurred.
    ///
    /// Written because the classification it replaces had no test and was
    /// wrong in the one direction that matters: a program that said nothing at
    /// all was filed as a declined case, which is how a segfault on every case
    /// came to be reported as agreement.
    #[test]
    fn a_silent_death_is_a_defect_and_a_refusal_is_not() {
        // A bounds check: it refuses, prints, then aborts. SIGABRT with a
        // refusal line is the program keeping the promise its `!` made.
        assert_eq!(
            stopped_with(None, Some(6), "nts: refused: index 9 is outside [0, 3)\n"),
            Stopped::Declined,
        );
        // Out of the memory this harness allowed: not reached, not a verdict.
        assert_eq!(
            stopped_with(None, Some(9), "nts: out of memory\n"),
            Stopped::Declined,
        );
        // A timeout. `timeout` exits of its own accord, so there is no signal
        // on the child and nothing was printed.
        assert_eq!(stopped_with(None, None, ""), Stopped::Declined);
        // The same empty complaint, with `timeout`'s exit code in front of it.
        // These two lines are the whole bug: a run that said nothing because it
        // refused and a run that said nothing because it was killed were one
        // verdict, and the second is not a verdict at all.
        // A segfault that printed nothing. This is the case that was missing.
        assert!(matches!(
            stopped_with(None, Some(11), ""),
            Stopped::Defect(_)
        ));
        // And one that named itself is a defect however it died.
        assert!(matches!(
            stopped_with(None, None, "nts: `x` was read before its declaration ran\n"),
            Stopped::Defect(_)
        ));
    }

    /// A sanitizer's report is a defect, named by its kind and not by the
    /// address, which differs on every run -- and it wins over a refusal line
    /// printed before it, because the memory was used wrongly whatever the
    /// program said first.
    #[test]
    fn an_address_sanitizer_report_is_a_defect_by_its_kind() {
        let report = "nts: refused: index 9 is outside [0, 3)\n\
             ==3978772==ERROR: AddressSanitizer: heap-use-after-free on address \
             0x7bd702de0060 at pc 0x563a768bd5ba\n\
             READ of size 8 at 0x7bd702de0060 thread T0\n";
        assert_eq!(
            stopped_with(Some(1), None, report),
            Stopped::Defect("AddressSanitizer: heap-use-after-free".to_owned()),
        );
    }

    /// A program that *threw* is a defect, and this is the gap it closes.
    ///
    /// `Check.java` runs the generated entry point reflectively and catches
    /// `Throwable`, printing a stack trace and exiting 1. Exiting is not a
    /// signal, and an ordinary runtime exception has no fixed name the list of
    /// link-time errors could hold — so both rules above missed it and the
    /// fallthrough filed it as the program declining its input.
    ///
    /// Measured, on a generated `<init>` leaving an optional reference field
    /// `null` where `undefined` was meant: **"checked 4 of 174 cases"**
    /// followed by **"agreed on every case"**, with a hundred and seventy
    /// `NullPointerException`s counted as declines. The example that would
    /// have caught the defect could not, because the harness turned its
    /// failures into skips.
    #[test]
    fn a_thrown_exception_is_a_defect_and_names_its_cause() {
        let trace = [
            "java.lang.reflect.InvocationTargetException",
            "\tat java.base/jdk.internal.reflect.DirectMethodHandleAccessor.invoke(X.java:118)",
            "Caused by: java.lang.NullPointerException: Cannot read field \"tag\" because \"<local3>\" is null",
            "\tat nts.gen.Program.unassignedRef(Program.java)",
        ]
        .join("\n");
        let Stopped::Defect(said) = stopped_with(None, None, &trace) else {
            panic!("a thrown exception is not a declined case");
        };
        // The *cause*, not the reflective wrapper. `InvocationTargetException`
        // is what `Check.java`'s reflection always reports and says nothing
        // about which field of which method was wrong.
        assert!(
            said.contains("NullPointerException") && said.contains("tag"),
            "the cause should be named, not the wrapper: {said}",
        );
        assert!(
            !said.contains("InvocationTargetException"),
            "the wrapper should not be what is reported: {said}",
        );
    }

    /// A refusal that arrives *as* a throwable is still a refusal.
    ///
    /// `Check.java` has a `catch (NtsRefusal)` arm, and it is **dead**: the
    /// entry point is called reflectively, so reflection wraps the refusal in
    /// an `InvocationTargetException` and only the `Throwable` catch-all sees
    /// it. A real bounds refusal therefore arrives with a stack trace attached.
    ///
    /// Found by the gate: the first version of the stack-frame rule turned nine
    /// passing examples into failures, and `tests/programs/arrays` was refusing
    /// `index -0.5 is outside [0, 3)` exactly as it should.
    #[test]
    fn a_refusal_wrapped_by_reflection_is_still_a_refusal() {
        let trace = [
            "java.lang.reflect.InvocationTargetException",
            "\tat java.base/jdk.internal.reflect.DirectMethodHandleAccessor.invoke(X.java:118)",
            "Caused by: nts.rt.NtsRefusal: nts: refused: index -0.500000 is outside [0, 3)",
            "\tat nts.rt.Check.bounds(Check.java:64)",
        ]
        .join("\n");
        assert_eq!(stopped_with(None, None, &trace), Stopped::Declined);
    }

    /// And running out of heap is not reached, not a verdict.
    ///
    /// The pool asks for a loop bound of nine quadrillion and a program that
    /// allocates per iteration does what that asks. The C lane recognises its
    /// own `nts: out of memory`; this is the same fact in the JVM's words, and
    /// it arrives as a throwable with a trace like any other.
    #[test]
    fn running_out_of_heap_is_not_a_defect() {
        let trace = [
            "java.lang.OutOfMemoryError: Java heap space",
            "\tat nts.gen.Program.build(Program.java)",
        ]
        .join("\n");
        assert_eq!(stopped_with(None, None, &trace), Stopped::Declined);
    }

    /// And a refusal that happens to mention a frame is still a refusal.
    ///
    /// The half a naive rule breaks: searching for the word `at` anywhere, or
    /// for `Exception`, would file a bounds check that printed a path
    /// containing `at ` as a defect. The rule is a *stack frame* — a line whose
    /// first token is `at` and which carries a parenthesised location — and a
    /// refusal is recognised before it is reached.
    #[test]
    fn a_refusal_is_not_a_stack_trace() {
        assert_eq!(
            stopped_with(
                None,
                Some(6),
                "nts: refused: index 9 is outside [0, 3) at /var/cat(1)/x
"
            ),
            Stopped::Declined,
        );
    }
}

#[cfg(test)]
mod result_channel {
    use super::collect_restarting;
    use std::os::unix::process::ExitStatusExt;

    fn scratch(name: &str) -> crate::scratch::ScratchDir {
        let dir = crate::scratch::ScratchDir::path_in_target(&format!("nts-result-channel-{name}"));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn exited(stdout: &str) -> std::process::Output {
        std::process::Output {
            status: std::process::ExitStatus::from_raw(0),
            stdout: stdout.as_bytes().to_vec(),
            stderr: Vec::new(),
        }
    }

    #[test]
    fn every_case_after_many_legitimate_declines_is_still_executed() {
        for declines in [16, 24] {
            let dir = scratch(&format!("many-declines-{declines}"));
            let expected = (0..=declines)
                .map(|at| format!("f {at} "))
                .collect::<Vec<_>>();
            let (mut refused, mut aborts, mut timeouts) = (Vec::new(), Vec::new(), 0);
            let starts = std::cell::RefCell::new(Vec::new());
            let run = collect_restarting(
                &dir,
                &expected,
                &mut refused,
                &mut aborts,
                &mut timeouts,
                |from, path| {
                    starts.borrow_mut().push(from);
                    let mut output = exited("");
                    if from < declines {
                        std::fs::write(path, "").expect("empty declined result");
                        output.status = std::process::ExitStatus::from_raw(6);
                        output.stderr = b"nts: refused: control assertion\n".to_vec();
                    } else {
                        std::fs::write(path, format!("f {from} 7\ndone 1\n"))
                            .expect("final result");
                    }
                    Ok(output)
                },
            )
            .expect("collect all cases");
            assert_eq!(*starts.borrow(), (0..=declines).collect::<Vec<_>>());
            assert_eq!(refused, (0..declines).collect::<Vec<_>>());
            assert_eq!(run.results, [format!("f {declines} 7")]);
            assert!(aborts.is_empty(), "{aborts:?}");
            assert_eq!(timeouts, 0);
        }
    }

    const RESULTS: [&str; 2] = ["f 0 ", "f 1 "];

    fn expected() -> Vec<String> {
        RESULTS.iter().map(|r| (*r).to_owned()).collect()
    }

    #[test]
    fn answering_every_case_does_not_hide_a_cleanup_hold_or_program_exit() {
        for supervised in [true, false] {
            let dir = scratch(if supervised {
                "cleanup-hold"
            } else {
                "own-124"
            });
            let (mut refused, mut aborts, mut timeouts) = (Vec::new(), Vec::new(), 0);
            let run = collect_restarting(
                &dir,
                &expected(),
                &mut refused,
                &mut aborts,
                &mut timeouts,
                |_, path| {
                    std::fs::write(path, "f 0 7\nf 1 8\ndone 2\n").expect("complete answers");
                    let mut output = exited("");
                    output.status =
                        std::process::ExitStatus::from_raw(if supervised { 9 } else { 124 << 8 });
                    Ok(super::call_activity::Finished {
                        output,
                        incomplete: supervised.then(|| super::check_report::Incomplete {
                            kind: super::check_report::IncompleteKind::Hung,
                            reason: "cleanup made no progress".into(),
                            case_index: None,
                        }),
                    })
                },
            )
            .expect("collect completed evidence");
            assert_eq!(run.results.len(), 2);
            assert_eq!(run.incomplete.len(), usize::from(supervised));
            assert_eq!(aborts.is_empty(), supervised);
            assert_eq!(timeouts, 0);
        }
    }

    /// A run that answered every case and wrote no `done` line is reported --
    /// the shape of a program that died after its last case, which without a
    /// terminal marker reads exactly like a clean run.
    #[test]
    fn answering_every_case_without_done_is_reported() {
        let dir = scratch("no-done");
        let (mut refused, mut aborts, mut timeouts) = (Vec::new(), Vec::new(), 0);
        let run = collect_restarting(
            &dir,
            &expected(),
            &mut refused,
            &mut aborts,
            &mut timeouts,
            |_, path| {
                std::fs::write(path, "f 0 1\nf 1 2\n").expect("write results");
                Ok(exited(""))
            },
        )
        .expect("collect");
        assert_eq!(run.results.len(), 2);
        assert!(
            aborts.iter().any(|a| a.contains("without its `done` line")),
            "no report: {aborts:?}"
        );
    }

    /// The spawner truncates: a file left at the path by an earlier run must
    /// never be read as this run's results.
    #[test]
    fn a_stale_results_file_is_removed_before_the_spawn() {
        let dir = scratch("stale");
        std::fs::write(dir.join("results-0.txt"), "f 0 stale\nf 1 stale\ndone 2\n")
            .expect("stale file");
        let (mut refused, mut aborts, mut timeouts) = (Vec::new(), Vec::new(), 0);
        let run = collect_restarting(
            &dir,
            &expected(),
            &mut refused,
            &mut aborts,
            &mut timeouts,
            |_, path| {
                assert!(
                    !path.exists(),
                    "the stale file was still there when the program started"
                );
                std::fs::write(path, "f 0 fresh\nf 1 fresh\ndone 2\n").expect("write results");
                Ok(exited(""))
            },
        )
        .expect("collect");
        assert_eq!(
            run.results,
            vec!["f 0 fresh".to_owned(), "f 1 fresh".to_owned()]
        );
        assert!(aborts.is_empty(), "{aborts:?}");
    }

    /// Exit 0 part-way with no `done`: nothing legitimate produces it, so it
    /// is a defect -- a truncated file must never read as a short clean run.
    #[test]
    fn exit_zero_without_done_part_way_is_a_defect() {
        let dir = scratch("exit-zero");
        let (mut refused, mut aborts, mut timeouts) = (Vec::new(), Vec::new(), 0);
        let _ = collect_restarting(
            &dir,
            &expected(),
            &mut refused,
            &mut aborts,
            &mut timeouts,
            |_, path| {
                std::fs::write(path, "f 0 1\n").expect("write results");
                Ok(exited(""))
            },
        )
        .expect("collect");
        assert!(
            aborts.iter().any(|a| a.contains("exited 0 after 1 of 2")),
            "no report: {aborts:?}"
        );
    }

    /// A case ended by a defect leaves an alignment gap, never a decline: the
    /// first run answers one of three cases and exits 0 without `done`, and
    /// the restarted run answers the third. The control's one difference is
    /// that the first run stops by refusing, which is a decline.
    #[test]
    fn a_case_ended_by_a_defect_is_a_gap_but_not_a_decline() {
        let three = ["f 0 ", "f 1 ", "f 2 "].map(str::to_owned);
        for refuses in [false, true] {
            let dir = scratch(if refuses {
                "gap-declined"
            } else {
                "gap-defect"
            });
            let (mut refused, mut aborts, mut timeouts) = (Vec::new(), Vec::new(), 0);
            let run = collect_restarting(
                &dir,
                &three,
                &mut refused,
                &mut aborts,
                &mut timeouts,
                |from, path| {
                    let mut output = exited("");
                    if from == 0 {
                        std::fs::write(path, "f 0 1\n").expect("first answer");
                        if refuses {
                            output.status = std::process::ExitStatus::from_raw(6);
                            output.stderr = b"nts: refused: control assertion\n".to_vec();
                        }
                    } else {
                        std::fs::write(path, format!("f {from} 3\ndone 1\n"))
                            .expect("restarted answer");
                    }
                    Ok(output)
                },
            )
            .expect("collect");
            assert_eq!(refused, [1], "the case after the first answer is a gap");
            assert_eq!(aborts.len(), usize::from(!refuses), "{aborts:?}");
            assert_eq!(run.declined, usize::from(refuses));
            assert_eq!(timeouts, 0);
        }
    }

    /// The marker must agree with the reader: `done 3` after two lines is a
    /// harness that miscounts, and it is reported.
    #[test]
    fn a_done_count_that_disagrees_is_reported() {
        let dir = scratch("miscount");
        let (mut refused, mut aborts, mut timeouts) = (Vec::new(), Vec::new(), 0);
        let _ = collect_restarting(
            &dir,
            &expected(),
            &mut refused,
            &mut aborts,
            &mut timeouts,
            |_, path| {
                std::fs::write(path, "f 0 1\nf 1 2\ndone 3\n").expect("write results");
                Ok(exited(""))
            },
        )
        .expect("collect");
        assert!(
            aborts.iter().any(|a| a.contains("wrote `done 3` after 2")),
            "no report: {aborts:?}"
        );
    }

    #[test]
    fn live_counts_use_the_result_channel_and_source_stderr_cannot_spoof_them() {
        let dir = scratch("live-metadata");
        let (mut refused, mut aborts, mut timeouts) = (Vec::new(), Vec::new(), 0);
        let run = collect_restarting(
            &dir,
            &expected(),
            &mut refused,
            &mut aborts,
            &mut timeouts,
            |_, path| {
                std::fs::write(path, "f 0 1\nf 1 2\nmeta nts-live-end 1\ndone 2\n")
                    .expect("write protocol");
                let mut output = exited("");
                output.stderr = b"meta nts-live-end 0\n".to_vec();
                Ok(output)
            },
        )
        .expect("collect");
        assert_eq!(run.results, vec!["f 0 1", "f 1 2"]);
        assert_eq!(run.output.stderr, b"meta nts-live-end 0\n");
        assert_eq!(aborts, ["1 object(s) still live after native teardown"]);
        assert_eq!(refused, Vec::<usize>::new());
    }

    /// Program output shaped exactly like a result stays output: it cannot
    /// answer, duplicate or hide a case, because results have their own file.
    #[test]
    fn output_shaped_like_a_result_is_not_a_result() {
        let dir = scratch("spoof");
        let (mut refused, mut aborts, mut timeouts) = (Vec::new(), Vec::new(), 0);
        let run = collect_restarting(
            &dir,
            &expected(),
            &mut refused,
            &mut aborts,
            &mut timeouts,
            |_, path| {
                std::fs::write(path, "f 0 1\nf 1 2\ndone 2\n").expect("write results");
                Ok(exited("f 1 999 printed by the program\n"))
            },
        )
        .expect("collect");
        assert_eq!(run.results, vec!["f 0 1".to_owned(), "f 1 2".to_owned()]);
        assert_eq!(
            super::lines(&run.output.stdout),
            vec!["f 1 999 printed by the program".to_owned()]
        );
        assert!(refused.is_empty() && aborts.is_empty());
    }
}

#[cfg(test)]
mod pairing {
    use super::output;
    use super::{HirType, Run, Testable, report};
    use std::collections::HashSet;

    /// One function of no parameters: one case, `f 0 `.
    fn one() -> Vec<Testable> {
        vec![Testable {
            name: "f".to_owned(),
            binding: None,
            returns: HirType::Void,
            result_absent: nts_core::hir::Absent::Impossible,
            params: Vec::new(),
            input_pools: None,
            excluded_tuples: Vec::new(),
        }]
    }

    fn run(results: &[&str], thrown: &[(usize, &str)]) -> Run {
        Run {
            results: results.iter().map(|line| (*line).to_owned()).collect(),
            output: output::Printed::default(),
            segments: Vec::new(),
            thrown: thrown
                .iter()
                .map(|(at, line)| (*at, (*line).to_owned()))
                .collect(),
            declined: 0,
            incomplete: Vec::new(),
        }
    }

    #[test]
    fn expected_count_uses_the_shared_bounded_and_excluded_population() {
        let mut testable = one();
        testable[0].params = vec![(HirType::NUMBER, nts_core::hir::facts::Facts::TOP)];
        testable[0].input_pools = Some(vec![vec![0.0, -0.0, 2.0]]);
        testable[0].excluded_tuples = vec![vec![2.0_f64.to_bits()]];
        let got = report(
            &run(&[], &[]),
            &run(&[], &[]),
            &testable,
            &[],
            &HashSet::new(),
            true,
        );
        assert_eq!(got.expected, 2);
        assert_eq!(got.expected, super::oracle_population(&testable).0.len());
    }

    /// The hole this closes: the compiled program threw where node answered,
    /// and the case was skipped as a decline. It is a disagreement.
    #[test]
    fn a_throw_where_node_answered_is_a_disagreement() {
        let compiled = run(&[], &[(0, "nts: uncaught TypeError: x")]);
        let node = run(&["f 0 4"], &[]);
        let got = report(&compiled, &node, &one(), &[0], &HashSet::new(), true);
        assert_eq!(
            got.disagreements,
            vec![(
                "f 0 nts: uncaught TypeError: x".to_owned(),
                "f 0 4".to_owned()
            )]
        );
        assert_eq!((got.refused, got.checked), (0, 1));
        assert!(!got.agreed());
    }

    /// Both sides threw: nothing to compare, and the case is still skipped.
    #[test]
    fn a_throw_where_node_threw_is_still_skipped() {
        let compiled = run(&[], &[(0, "nts: uncaught RangeError: r")]);
        let node = run(&["f 0 threw"], &[]);
        let got = report(&compiled, &node, &one(), &[0], &HashSet::new(), true);
        assert_eq!(
            got.disagreements,
            [] as [(std::string::String, std::string::String); 0]
        );
        assert_eq!(got.refused, 1);
    }

    /// A refusal is two languages answering differently, and keeps the skip
    /// whatever node answered -- the sibling of `a_refusal_is_still_a_declined_case`.
    #[test]
    fn a_refusal_where_node_answered_is_still_skipped() {
        let compiled = run(&[], &[]);
        let node = run(&["f 0 undefined"], &[]);
        let got = report(&compiled, &node, &one(), &[0], &HashSet::new(), true);
        assert_eq!(
            got.disagreements,
            [] as [(std::string::String, std::string::String); 0]
        );
        assert_eq!(got.refused, 1);
    }
}

#[cfg(test)]
mod table_membership_tests;

#[cfg(test)]
mod program_unit_warnings {
    #![allow(clippy::unwrap_used)]
    use super::{compile_program_unit, emitted_c_error};
    use crate::check_report::{Failure, FailureKind};
    use camino::Utf8Path;

    fn kind_of(dir: &Utf8Path, program: &str, header: &str) -> Option<FailureKind> {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("support.h"), header).unwrap();
        let generated = dir.join("program.c");
        std::fs::write(&generated, program).unwrap();
        compile_program_unit(dir, &generated, &[])
            .err()
            .map(|error| error.downcast_ref::<Failure>().unwrap().kind)
    }

    /// #1418's shape: a `static` the program never calls. Under `-w` it
    /// compiled; under the benchmark's policy it is the emitter's error.
    #[test]
    fn an_unused_static_in_the_program_unit_is_an_emitter_failure() {
        let dir = crate::scratch::ScratchDir::path_in_target("nts-program-unit-warnings");
        let header = "static inline int support(int x) { return x + 1; }\n";
        let unused = "#include \"support.h\"\nstatic int adapter(int x) { return x; }\nint run(int x) { return support(x); }\n";
        assert_eq!(
            kind_of(&dir.join("unused"), unused, header),
            Some(FailureKind::Emitter)
        );
        // The control differs only in calling it.
        let used = unused.replace("return support(x);", "return support(adapter(x));");
        assert_eq!(kind_of(&dir.join("used"), &used, header), None);
        // A warning located in a header the program includes is not the
        // emitter's: the program's line is only an `In file included from` note.
        let in_header = "static inline int support(int x, int ignored) { return x; }\n";
        assert_eq!(
            kind_of(
                &dir.join("header"),
                "#include \"support.h\"\nint run(int x) { return support(x, 0); }\n",
                in_header
            ),
            Some(FailureKind::NativeBuild)
        );
    }

    #[test]
    fn only_an_error_located_in_the_unit_itself_is_the_emitter_s() {
        let source = Utf8Path::new("/w/program.c");
        let stderr = "In file included from /w/program.c:1:\n/w/nts_runtime.h:4:12: error: unused function 'f' [-Werror,-Wunused-function]\n";
        assert_eq!(emitted_c_error(stderr, source), None);
        let stderr = "/w/program.c:2:12: error: unused function 'g' [-Werror,-Wunused-function]\n";
        assert_eq!(
            emitted_c_error(stderr, source),
            Some("unused function 'g' [-Werror,-Wunused-function]")
        );
        assert_eq!(
            emitted_c_error("/w/program.c.h:2:1: error: x\n", source),
            None
        );
        assert_eq!(
            emitted_c_error("clang: error: unable to open output file\n", source),
            None
        );
    }
}

#[cfg(test)]
#[path = "../../../compiler/test-support/scratch.rs"]
mod scratch;

#[cfg(test)]
#[path = "../../../compiler/test-support/self_test.rs"]
mod self_test;
