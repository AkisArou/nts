//! The correctness suites: how much real TypeScript this compiler survives, and
//! what is stopping the rest.
//!
//! # Why a corpus and not more tests
//!
//! Every test in this workspace was written by whoever wrote the code under it,
//! which means the suite covers what that person thought of. A corpus of
//! TypeScript written by other people, for other reasons, answers two questions
//! nothing else can:
//!
//! - **Does the compiler survive it?** A panic or an SSA-verifier rejection on
//!   arbitrary input is a bug however well the hand-written tests do. This
//!   number must stay at zero, and it only means something measured against
//!   code nobody wrote for us.
//! - **What is actually stopping us?** A refusal histogram over real files is a
//!   work queue ordered by evidence rather than by intuition. The first run put
//!   union-typed parameters and module-scope names at the top, ahead of things
//!   that felt more urgent.
//!
//! It is deliberately *not* a correctness oracle. These files are checked for
//! types, not answers. `nts check` is the oracle, and pointing it at this corpus
//! is what turns the two into one.
//!
//! # The vendored corpus
//!
//! `third_party/typescript/tsc/testdata/tests/cases` is bootstrapped at the native checker's
//! TypeScript commit. The checked-in manifest keeps the old repository's 316 source
//! cases as the stable landing population. `--full` selects every source case
//! in the pinned upstream tree for the separate full-corpus survey.
//!
//! Multi-file cases are skipped. They use `// @filename:` directives that mean
//! something to the TypeScript test harness and nothing here, and treating one
//! as a single file compiles a concatenation nobody wrote.

use std::fmt::Write as _;

use anyhow::{Context, Result, bail};
use camino::{Utf8Path, Utf8PathBuf};
use nts_core::hir;
use nts_frontend_ts::Frontend;
use rustc_hash::FxHashMap;

mod corpus;
mod isolated;
mod rows;
mod test262;

/// What happened to one file.
#[derive(serde::Serialize, serde::Deserialize)]
enum Outcome {
    /// Lowered completely: every construct in it is supported.
    Lowered,
    /// Lowered in part. Carries what was refused.
    Refused(Vec<String>),
    /// The typechecker rejected it, which for a corpus of compiler tests is
    /// usually the point of the file rather than a failure.
    Rejected,
    /// Loading or snapshot capture failed, rather than rejecting the program's
    /// types. Counted apart from a typecheck rejection
    /// because the two look identical from here and mean opposite things --
    /// one is the corpus working as intended and the other is this compiler
    /// falling over. Folding them together hid a real regression once.
    Failed(String),
    /// Lowering produced HIR the verifier rejected. Always a bug.
    Invalid,
    /// The isolated compiler process died; never a checker rejection.
    Crashed(String),
}

struct Totals {
    lowered: usize,
    refused: usize,
    rejected: usize,
    failed: usize,
    invalid: usize,
    crashed: usize,
    incomplete: Vec<nts_differential::check_report::Incomplete>,
    /// Programs whose generated C does not compile.
    ///
    /// A second thing that must stay at zero, and a different failure from
    /// invalid HIR: the IR can be well formed and the C still not be. `"" + n`
    /// emitted a cast from a `double` to a pointer, and the corpus called it a
    /// clean run because it never asked clang.
    uncompilable: usize,
    /// Programs whose generated *class files* the JVM refuses to load.
    ///
    /// The third thing that must stay at zero, and it matters more here than
    /// `uncompilable C` does. A verifier rejection is the characteristic
    /// failure of a bytecode emitter: the bytes are well formed enough to
    /// write, the constant pool resolves, and the class is refused at load
    /// because an abstract interpretation of the code disagrees about a type on
    /// some path. Nothing short of the verifier answers that, and a program
    /// only loads the classes it reaches -- so *running* one is not checking
    /// one.
    ///
    /// Two bugs found on 2026-09-04 were exactly this and both surfaced by
    /// accident, from running a benchmark: `boolean[]` allocated as `int[]`,
    /// and an array length widened to `double` and stored into a `long` slot.
    /// Neither was visible in the emitted listing.
    unverifiable: usize,
    reasons: FxHashMap<String, usize>,
    /// Each refusing case, with the distinct refusals in it.
    ///
    /// The aggregate above ranks *messages*, and a message is not a case: the
    /// row a reader closes goes to zero while the count of refusing files does
    /// not move, because the files behind it had other blockers. Three rows
    /// closed that way before anyone could see why.
    ///
    /// So the cases are kept too, and the report prints the ones nearest to
    /// lowering. A file with one refusal left is a file one change away, and
    /// that is the only thing here that ranks *work* rather than symptoms.
    blocked: Vec<(String, Vec<String>)>,
}

/// Where a run reads and where it writes, both named by its caller.
///
/// `--root` is the tree the run *reads*: its vendored corpus and the scratch
/// under its `target/`. `--report` is the one file it *writes* outside that
/// scratch. Neither has a default. The destination used to be baked in by
/// `env!("CARGO_MANIFEST_DIR")`, so a binary rewrote the tracked
/// `results/suite/corpus.md` of the tree it was built in, or the tree the gate
/// checked, on every run: a write into the change under test that concurrent
/// steps read (#1182). A worker writes no report and needs only `--root`.
#[derive(Debug, PartialEq, Eq)]
struct Paths {
    root: Utf8PathBuf,
    report: Option<Utf8PathBuf>,
}

impl Paths {
    fn from_args(args: &[String]) -> Result<Self> {
        let named = |flag: &str| -> Result<Option<Utf8PathBuf>> {
            match args.iter().position(|arg| arg == flag) {
                None => Ok(None),
                Some(at) => args
                    .get(at + 1)
                    .map(|value| Some(Utf8PathBuf::from(value)))
                    .with_context(|| format!("`{flag}` needs a path after it")),
            }
        };
        let root = named("--root")?
            .context("`--root <tree>` is required: the tree whose corpus this run reads")?;
        let report = named("--report")?;
        let worker = args.iter().any(|arg| arg == "--corpus-worker");
        if report.is_none() && !worker {
            bail!("`--report <file>` is required: the one file this run writes its table to");
        }
        Ok(Self { root, report })
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let paths = Paths::from_args(&args)?;
    let root = paths
        .root
        .canonicalize_utf8()
        .with_context(|| format!("locating the tree named by `--root` ({})", paths.root))?;
    if let Some(worker) = std::env::args()
        .skip_while(|arg| arg != "--corpus-worker")
        .nth(1)
    {
        let worker = worker.parse().context("corpus worker index")?;
        return isolated::serve(&root, worker);
    }

    let limit = std::env::args()
        .skip_while(|arg| arg != "--limit")
        .nth(1)
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(usize::MAX);

    let page = paths
        .report
        .expect("from_args requires a report outside a worker");
    if std::env::args().any(|arg| arg == "test262") {
        return numeric(&root, &page);
    }

    let corpus = root.join("third_party/typescript/tsc/testdata/tests/cases");
    if !corpus.is_dir() {
        bail!("no corpus at {corpus}; run node tooling/bootstrap/typescript.ts first");
    }

    // A new upstream pin must not silently enlarge every landing gate.
    // The manifest keeps the old Go repository's source cases; --full is
    // the separate survey, with its named failure backlog.
    let full = std::env::args().any(|arg| arg == "--full");
    let mut files = if full {
        let mut files = Vec::new();
        collect(&corpus, &mut files)?;
        files
    } else {
        corpus::core(&corpus)?
    };
    files.sort();
    println!(
        "  TypeScript corpus: {} ({} source files before multi-file filtering)",
        if full {
            "full upstream"
        } else {
            "recorded core"
        },
        files.len()
    );

    let totals = if full {
        run_with(&root, &files, limit, true)?
    } else {
        run(&root, &files, limit)?
    };
    report(&totals);
    if !totals.incomplete.is_empty() {
        bail!(
            "{} corpus verification commands were not measured",
            totals.incomplete.len()
        );
    }
    let written = write_corpus_result(&page, &totals)?;
    println!("\nwrote {written}");
    if totals.crashed != 0 {
        bail!("{} corpus case(s) crashed", totals.crashed);
    }
    Ok(())
}

/// The numeric slice of test262, compared against node.
fn numeric(root: &Utf8Path, report: &Utf8Path) -> Result<()> {
    let corpus = root.join("third_party/test262/test");
    if !corpus.is_dir() {
        bail!("no test262 at {corpus}; see the clone command in .gitignore");
    }
    let findings = test262::run(root, &corpus)?;
    println!("\n{} files scanned", findings.files);
    println!("  expressions taken      {}", findings.extracted);
    println!("  expressions skipped    {}", findings.skipped);
    println!("  cases compared         {}", findings.checked);
    println!("  refused by lowering    {}", findings.refused);
    println!("  disagreements          {}", findings.disagreements.len());
    for (native, engine) in findings.disagreements.iter().take(30) {
        println!("    nts  {native}");
        println!("    node {engine}");
    }
    let written = write_test262_result(report, &findings)?;
    println!("\nwrote {written}");
    Ok(())
}

fn write_test262_result(report: &Utf8Path, findings: &test262::Findings) -> Result<Utf8PathBuf> {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Expressions taken from test262's `Math`, `Number` and operator tests, \
         compiled and compared against node. The expected values in those files \
         are deliberately *not* used: node is the oracle, which is a better one, \
         and it means the harness those files need is not needed here.\n"
    );
    out.push_str(
        "| | |
| --- | ---: |
",
    );
    let _ = writeln!(out, "| files scanned | {} |", findings.files);
    let _ = writeln!(out, "| expressions taken | {} |", findings.extracted);
    let _ = writeln!(
        out,
        "| expressions skipped (not yet expressible) | {} |",
        findings.skipped
    );
    let _ = writeln!(out, "| cases compared | **{}** |", findings.checked);
    let _ = writeln!(out, "| refused by lowering | {} |", findings.refused);
    let _ = writeln!(
        out,
        "| **disagreements with node** | **{}** |",
        findings.disagreements.len()
    );
    out.push_str(
        "\nMost of these are constant expressions, which means what runs on the \
         native side is a value this compiler folded at compile time. That makes \
         this a test of the abstract semantics in `hir::facts` against a real \
         engine — which is where `Math.round` near 2^53 turned out to be wrong \
         in the folder and the runtime both.\n",
    );

    write_result(report, "test262 expressions against node", &out)
}

/// One of this tool's tables, written whole to the file its caller named.
///
/// The gate names a file in its run directory; the committed
/// `results/suite/test262-expressions.md` is written by naming it by hand.
fn write_result(path: &Utf8Path, title: &str, body: &str) -> Result<Utf8PathBuf> {
    if let Some(dir) = path.parent().filter(|dir| !dir.as_str().is_empty()) {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {dir}"))?;
    }
    std::fs::write(path, format!("# {title}\n\n{body}"))
        .with_context(|| format!("writing {path}"))?;
    Ok(path.to_owned())
}

/// Every `.ts` and `.tsx` beneath a directory.
fn collect(dir: &Utf8Path, into: &mut Vec<Utf8PathBuf>) -> Result<()> {
    collect_with(dir, into, "ts")?;
    collect_with(dir, into, "tsx")
}

/// Every file with one extension beneath a directory.
pub fn collect_with(dir: &Utf8Path, into: &mut Vec<Utf8PathBuf>, extension: &str) -> Result<()> {
    for entry in std::fs::read_dir(dir).with_context(|| format!("reading {dir}"))? {
        let path = Utf8PathBuf::from_path_buf(entry?.path())
            .map_err(|path| anyhow::anyhow!("not utf-8: {}", path.display()))?;
        if path.is_dir() {
            collect_with(&path, into, extension)?;
        } else if path.extension() == Some(extension) {
            into.push(path);
        }
    }
    Ok(())
}

/// Where one worker does its work.
///
/// One per worker rather than one per case: a fresh directory per file would
/// spend more time in the filesystem than in the compiler, and a single shared
/// one is what kept this serial -- every case rewrites `src/main.ts`, so two at
/// once would compile each other's input.
struct Workspace {
    src: Utf8PathBuf,
    built: Utf8PathBuf,
    tsconfig: Utf8PathBuf,
}

impl Workspace {
    fn open(root: &Utf8Path, worker: usize) -> Result<Self> {
        let work = root.join(format!("target/suite/w{worker}"));
        let src = work.join("src");
        let built = work.join("c");
        std::fs::create_dir_all(&src)?;
        std::fs::create_dir_all(&built)?;
        let tsconfig = work.join("tsconfig.json");
        std::fs::write(
            &tsconfig,
            r#"{ "compilerOptions": { "target": "ESNext", "module": "ESNext", "moduleResolution": "bundler", "strict": true, "noEmit": true }, "include": ["src"] }"#,
        )?;
        Ok(Self {
            src,
            built,
            tsconfig,
        })
    }
}

/// What one file turned out to be, and anything worth saying about it.
///
/// The notes are carried rather than printed where they are found: the workers
/// finish in whatever order they finish, and a gate whose output depends on
/// scheduling is a gate nobody can diff. They are printed in file order below.
#[derive(serde::Serialize, serde::Deserialize)]
struct Examined {
    outcome: Outcome,
    notes: Vec<String>,
    uncompilable: bool,
    unverifiable: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    incomplete: Vec<nts_differential::check_report::Incomplete>,
}

/// Whether a JDK is here to answer with.
///
/// Cached, because `examine` runs once per corpus file and the answer cannot
/// change during a run.
fn has_a_jdk() -> bool {
    use std::sync::OnceLock;
    static PRESENT: OnceLock<bool> = OnceLock::new();
    *PRESENT.get_or_init(|| {
        if let Ok(home) = std::env::var("JAVA_HOME")
            && std::path::Path::new(&home).join("bin/java").exists()
        {
            return true;
        }
        std::process::Command::new("sh")
            .arg("-c")
            .arg("command -v java")
            .output()
            .is_ok_and(|found| found.status.success())
    })
}

/// One corpus file, start to finish.
fn examine(file: &Utf8Path, workspace: &Workspace) -> Examined {
    let target = workspace.src.join(if file.extension() == Some("tsx") {
        "main.tsx"
    } else {
        "main.ts"
    });
    // Only one of the two may exist, or the compilation has two entry points.
    let _ = std::fs::remove_file(workspace.src.join("main.ts"));
    let _ = std::fs::remove_file(workspace.src.join("main.tsx"));
    // Encoding is part of the case. UTF-16/BOM and invalid-UTF-8 tests
    // must reach the checker unchanged, rather than becoming empty programs.
    if let Err(error) = std::fs::copy(file, &target) {
        return Examined {
            outcome: Outcome::Failed(format!("could not copy case `{file}`: {error}")),
            notes: Vec::new(),
            uncompilable: false,
            unverifiable: false,
            incomplete: Vec::new(),
        };
    }

    let mut notes = Vec::new();
    let mut uncompilable = false;
    let mut unverifiable = false;
    let mut incomplete = Vec::new();

    // A fresh frontend per file. Sharing one would be faster and would also
    // share whatever state a pathological input leaves behind, and the point of
    // a corpus is that some of these inputs are pathological.
    let mut source = Frontend::new(
        workspace
            .tsconfig
            .parent()
            .expect("workspace config directory"),
    )
    .with_checkers(std::num::NonZeroU16::MIN);
    // The conservation law is enforced in the lowering rather than measured
    // here: `hir::lower` refuses every function neither walk reached, which is
    // why it shows up as an ordinary refusal in the histogram. Asking again at
    // *this* point would be wrong -- `prepare` has run dead-code elimination by
    // now, and a function that was lowered and then legitimately removed looks
    // exactly like one that vanished.
    let outcome = match source.snapshot(&workspace.tsconfig) {
        Err(error) => Outcome::Failed(error.to_string()),
        Ok(snapshot) if snapshot.has_errors() => Outcome::Rejected,
        Ok(snapshot) => match hir::prepare(
            &snapshot,
            nts_core::hir::backend::Backend::C,
            nts_core::hir::EntryUnwind::Terminal,
        ) {
            // A program breaking a scalar rule doesn't compile, as one that
            // doesn't typecheck doesn't.
            Err(hir::Unprepared::Rejected(_)) => Outcome::Rejected,
            Err(hir::Unprepared::Invalid(_)) => Outcome::Invalid,
            Ok(prepared) => {
                // Ask clang whether what the backend produced is C. The IR being
                // well formed does not make the output well formed, and nothing
                // else here would notice.
                // A backend *refusal* is not malformed output. It named a
                // construct and emitted nothing, which is what every other
                // refusal does; counting it here made `uncompilable C` a number
                // with two different things in it, and a number is only worth
                // ratcheting if everything in it is what the number is named
                // after.
                match nts_differential::compiles(&prepared.program, &workspace.built) {
                    Ok(()) => {}
                    Err(nts_differential::NotC::Refused(what)) => {
                        notes.push(format!("BACKEND REFUSED: {file}: {what}"));
                    }
                    Err(nts_differential::NotC::Incomplete(stopped)) => incomplete.push(stopped),
                    Err(nts_differential::NotC::Rejected(error)) => {
                        uncompilable = true;
                        notes.push(format!("UNCOMPILABLE C: {file}: {error}"));
                    }
                }
                // And ask the JVM whether what the other backend produced is a
                // class. Skipped without a JDK, like every other JVM step, and
                // a backend refusal here is a refusal rather than a rejection
                // for the same reason it is above.
                if has_a_jdk() {
                    match nts_differential::verifies(&prepared.program, &workspace.built) {
                        Ok(()) | Err(nts_differential::NotC::Refused(_)) => {}
                        Err(nts_differential::NotC::Incomplete(stopped)) => {
                            incomplete.push(stopped);
                        }
                        Err(nts_differential::NotC::Rejected(error)) => {
                            unverifiable = true;
                            notes.push(format!("UNVERIFIABLE CLASS: {file}: {error}"));
                        }
                    }
                }
                if prepared.diagnostics.is_empty() {
                    Outcome::Lowered
                } else {
                    // Causes only. `NTS1003` and `NTS1005` are *consequences*
                    // -- a caller of something refused above, and a module
                    // statement lost because its own cause is already in this
                    // list -- so counting them ranks a feature queue by how
                    // often something went wrong rather than by what is
                    // missing. The consequence codes put "this statement" at
                    // the top of the corpus with 37 of 184 files, which named
                    // nothing anybody could build.
                    Outcome::Refused(
                        prepared
                            .diagnostics
                            .iter()
                            .filter(|diagnostic| {
                                !matches!(diagnostic.code.as_str(), "NTS1003" | "NTS1005")
                            })
                            .map(|diagnostic| shorten(&diagnostic.message))
                            .collect(),
                    )
                }
            }
        },
    };

    Examined {
        outcome,
        notes,
        uncompilable,
        unverifiable,
        incomplete,
    }
}

/// How many files to examine at once.
///
/// Each case owns a native frontend and invokes backend toolchains. Bound
/// concurrent programs independently of the checker's per-process pool size.
/// `NTS_SUITE_JOBS` changes the process count; each process uses one checker.
const CROWDED: usize = 8;

fn workers(files: usize) -> usize {
    let cores = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    std::env::var("NTS_SUITE_JOBS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|jobs| *jobs > 0)
        .unwrap_or_else(|| cores.min(CROWDED))
        // Spawning thirty-two workers for eleven files is thirty-one frontends
        // started to do nothing.
        .min(files.max(1))
}

fn single_file(file: &Utf8Path) -> bool {
    // The directive is ASCII even when the source has invalid UTF-8.
    // Keep unreadable files here: examine reports the copy failure.
    std::fs::read(file).map_or(true, |bytes| {
        !bytes
            .windows(b"@filename".len())
            .any(|part| part == b"@filename")
    })
}

fn run(root: &Utf8Path, files: &[Utf8PathBuf], limit: usize) -> Result<Totals> {
    run_with(root, files, limit, false)
}

fn run_with(root: &Utf8Path, files: &[Utf8PathBuf], limit: usize, isolate: bool) -> Result<Totals> {
    let mut rows = rows::Writer::from_args()?;
    // A multi-file case, which this harness has one workspace per worker for
    // and therefore cannot express. Filtered before the limit is applied so
    // that `--limit 25` means twenty-five examined rather than twenty-five
    // considered.
    let files: Vec<&Utf8PathBuf> = files
        .iter()
        .filter(|file| single_file(file))
        .take(limit)
        .collect();

    let workers = workers(files.len());
    let done = std::sync::atomic::AtomicUsize::new(0);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: Vec<std::sync::Mutex<Option<Examined>>> = (0..files.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();

    std::thread::scope(|scope| -> Result<()> {
        let mut handles = Vec::new();
        for worker in 0..workers {
            let workspace = Workspace::open(root, worker)?;
            let (files, results, done, next) = (&files, &results, &done, &next);
            handles.push(
                std::thread::Builder::new()
                    .name(format!("corpus-{worker}"))
                    .stack_size(nts_core::COMPILER_STACK_BYTES)
                    .spawn_scoped(scope, move || {
                        let mut child = isolate.then(|| isolated::Worker::new(root, worker));
                        loop {
                            let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(file) = files.get(at) else {
                                return;
                            };
                            let examined = child.as_mut().map_or_else(
                                || examine(file, &workspace),
                                |child| child.examine(file),
                            );
                            *results[at]
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                                Some(examined);
                            let count = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                            if count % 25 == 0 {
                                println!("  {count} files...");
                            }
                        }
                    })
                    .context("starting a corpus worker")?,
            );
        }
        for handle in handles {
            handle
                .join()
                .map_err(|_| anyhow::anyhow!("a worker panicked"))?;
        }
        Ok(())
    })?;

    fold_results(&files, results, &mut rows)
}

fn fold_results(
    files: &[&Utf8PathBuf],
    results: Vec<std::sync::Mutex<Option<Examined>>>,
    rows: &mut rows::Writer,
) -> Result<Totals> {
    // Folded in file order, so the output of a run does not depend on which
    // worker got there first.
    let mut totals = Totals {
        lowered: 0,
        refused: 0,
        rejected: 0,
        failed: 0,
        invalid: 0,
        crashed: 0,
        incomplete: Vec::new(),
        uncompilable: 0,
        unverifiable: 0,
        reasons: FxHashMap::default(),
        blocked: Vec::new(),
    };
    for (at, slot) in results.into_iter().enumerate() {
        let Some(examined) = slot
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        else {
            continue;
        };
        rows.record(files[at], &examined)?;
        totals.incomplete.extend(examined.incomplete);
        for note in examined.notes {
            println!("{note}");
        }
        if examined.uncompilable {
            totals.uncompilable += 1;
        }
        if examined.unverifiable {
            totals.unverifiable += 1;
        }
        match examined.outcome {
            Outcome::Lowered => totals.lowered += 1,
            Outcome::Rejected => totals.rejected += 1,
            Outcome::Failed(error) => {
                totals.failed += 1;
                println!("FRONTEND FAILED: {}: {error}", files[at]);
            }
            Outcome::Invalid => {
                totals.invalid += 1;
                println!("INVALID HIR: {}", files[at]);
            }
            Outcome::Crashed(signal) => {
                totals.crashed += 1;
                println!("CRASHED: {}: {signal}", files[at]);
            }
            Outcome::Refused(reasons) => {
                totals.refused += 1;
                for reason in &reasons {
                    *totals.reasons.entry(reason.clone()).or_default() += 1;
                }
                let name = files[at]
                    .file_name()
                    .unwrap_or(files[at].as_str())
                    .to_owned();
                totals.blocked.push((name, reasons));
            }
        }
    }
    rows.finish()?;
    Ok(totals)
}

/// A refusal message with the boilerplate taken off.
fn shorten(message: &str) -> String {
    message
        .trim_end_matches(" is not supported by this lowering yet")
        .to_owned()
}

fn report(totals: &Totals) {
    let attempted = totals.lowered
        + totals.refused
        + totals.rejected
        + totals.failed
        + totals.invalid
        + totals.crashed;
    println!("\n{attempted} single-file cases");
    println!("  lowered completely      {}", totals.lowered);
    println!("  refused a construct     {}", totals.refused);
    println!("  rejected by typecheck   {}", totals.rejected);
    println!("  frontend failed         {}", totals.failed);
    println!("  invalid HIR             {}", totals.invalid);
    println!("  compiler crashed        {}", totals.crashed);
    // Counted since it was added and never printed, which is the same as not
    // counting it: the two rows that must stay at zero are only a gate if a
    // reader can see both.
    println!("  uncompilable C          {}", totals.uncompilable);
    println!("  unverifiable class      {}", totals.unverifiable);

    let mut reasons: Vec<(&String, &usize)> = totals.reasons.iter().collect();
    reasons.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    println!("\ntop refusals:");
    for (reason, count) in reasons.iter().take(60) {
        println!("  {count:4}  {reason}");
    }

    // What is actually near. A row going to zero moves no case unless the files
    // behind it had nothing else wrong, and the aggregate above cannot say
    // which do.
    let mut nearest: Vec<&(String, Vec<String>)> = totals.blocked.iter().collect();
    nearest.sort_by(|a, b| a.1.len().cmp(&b.1.len()).then(a.0.cmp(&b.0)));
    let alone = nearest.iter().filter(|(_, why)| why.len() == 1).count();
    println!(
        "\nnearest to lowering ({alone} of {} cases are one refusal away):",
        totals.blocked.len()
    );
    for (name, why) in nearest.iter().take(8) {
        println!("  {:2}  {name}", why.len());
        for reason in why.iter().take(3) {
            println!("        {reason}");
        }
        if why.len() > 3 {
            println!("        ... and {} more", why.len() - 3);
        }
    }

    // And the ranking that follows: what one refusal, closed, would finish a
    // file. The list above ranks messages by how often they appear, which
    // counts a message five times in one file that has four other blockers.
    // This counts only the files where it is the last thing standing.
    let mut alone_by_reason: FxHashMap<&str, usize> = FxHashMap::default();
    for (_, why) in totals.blocked.iter().filter(|(_, why)| why.len() == 1) {
        *alone_by_reason.entry(why[0].as_str()).or_default() += 1;
    }
    let mut ranked: Vec<(&&str, &usize)> = alone_by_reason.iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    println!("\ncases one refusal would finish:");
    for (reason, count) in ranked.iter().take(20) {
        println!("  {count:4}  {reason}");
    }
}

fn write_corpus_result(report: &Utf8Path, totals: &Totals) -> Result<Utf8PathBuf> {
    let attempted = totals.lowered
        + totals.refused
        + totals.rejected
        + totals.failed
        + totals.invalid
        + totals.crashed;
    let considered = totals.lowered + totals.refused;
    // Percentages of a few hundred files: integer arithmetic says it exactly and
    // says it without a cast anyone has to think about.
    let share = (totals.lowered * 100).checked_div(considered).unwrap_or(0);

    let mut out = String::new();
    let _ = writeln!(
        out,
        "<sub>Written by `nts-suite --root <tree> --report <file>`, which reads \
         the tree's vendored corpus and writes only the file it is given.</sub>\n"
    );
    let _ = writeln!(
        out,
        "{attempted} single-file cases from TypeScript's own test suite, compiled \
         as ordinary programs.\n"
    );
    out.push_str("| outcome | files |\n| --- | ---: |\n");
    let _ = writeln!(out, "| lowered completely | **{}** |", totals.lowered);
    let _ = writeln!(out, "| refused a construct | {} |", totals.refused);
    let _ = writeln!(out, "| rejected by the typechecker | {} |", totals.rejected);
    let _ = writeln!(
        out,
        "| **the frontend fell over** | **{}** |",
        totals.failed
    );
    let _ = writeln!(
        out,
        "| **invalid HIR or a panic** | **{}** |",
        totals.invalid
    );
    let _ = writeln!(
        out,
        "| **compiler process crashed** | **{}** |",
        totals.crashed
    );
    let _ = writeln!(
        out,
        "\nOf the {considered} that typecheck, **{share}%** lower completely. \
         The typechecker rejects the rest by design — a compiler's test suite is \
         largely programs that are supposed to fail.\n"
    );
    let _ = writeln!(
        out,
        "Frontend failures, invalid HIR, compiler crashes, uncompilable C and \
         unverifiable classes must stay at zero. The full corpus runs each \
         compilation in a child process: a signal is attributed to its source \
         file, the worker restarts, and the remaining cases still run.\n"
    );

    let mut reasons: Vec<(&String, &usize)> = totals.reasons.iter().collect();
    reasons.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    // The caveat belongs *in the generator*, not in the file: it is rewritten on
    // every corpus run, and a note added by hand survives until the next one.
    // It was, and it did not.
    out.push_str(
        "What is stopping the rest, in order — and **read this table as breadth \
         rather than as a work queue.** A refusal count and the lowered count are \
         different currencies and do not convert: a file refused for three reasons \
         does not lower when one of them is fixed. Default parameters cleared seven \
         files out of this table in one commit and moved *lowered completely* by \
         zero. The Node session watched the same thing at a larger scale — \
         twenty-five name collisions cleared, two functions gained, and thirty-five \
         *new* refusals, as functions that had stopped at the collision were walked \
         further and refused for their real reasons.\n\nSo a tall row means a \
         construct many files use, which is worth knowing. It does not mean that \
         fixing it moves the number above it.\n\n",
    );
    out.push_str("| refused | files |\n| --- | ---: |\n");
    for (reason, count) in reasons.iter().take(12) {
        let _ = writeln!(out, "| {reason} | {count} |");
    }
    out.push_str(
        "\nThis is a work queue ordered by evidence rather than intuition, which \
         is most of why it exists.\n",
    );

    write_result(report, "TypeScript's own tests, compiled as programs", &out)
}

#[cfg(test)]
mod paths_tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        std::iter::once("nts-suite")
            .chain(list.iter().copied())
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn a_run_without_a_named_tree_or_report_refuses_to_start() {
        let missing = |list: &[&str]| {
            Paths::from_args(&args(list))
                .expect_err("no default destination")
                .to_string()
        };
        assert!(missing(&[]).contains("`--root <tree>` is required"));
        assert!(missing(&["--report", "out.md"]).contains("`--root <tree>` is required"));
        assert!(missing(&["--root", "tree"]).contains("`--report <file>` is required"));
        assert!(missing(&["--root", "tree", "test262"]).contains("`--report <file>` is required"));
        assert!(missing(&["--root"]).contains("`--root` needs a path"));
        assert!(missing(&["--root", "tree", "--report"]).contains("`--report` needs a path"));
    }

    #[test]
    fn the_report_is_exactly_the_named_file() {
        assert_eq!(
            Paths::from_args(&args(&[
                "--root",
                "tree",
                "--rows",
                "r",
                "--report",
                "run/corpus.md"
            ]))
            .expect("named"),
            Paths {
                root: "tree".into(),
                report: Some("run/corpus.md".into()),
            }
        );
        // A worker reads the tree and reports through its parent only.
        assert_eq!(
            Paths::from_args(&args(&["--root", "tree", "--corpus-worker", "0"])).expect("worker"),
            Paths {
                root: "tree".into(),
                report: None,
            }
        );
    }

    #[test]
    fn a_table_is_written_only_where_it_is_named() {
        let scratch = corpus_input_tests::Scratch::open();
        let report = scratch.0.join("run/corpus.md");
        let written = write_result(&report, "title", "body\n").expect("report");
        assert_eq!(written, report);
        assert_eq!(
            std::fs::read_to_string(&report).expect("written"),
            "# title\n\nbody\n"
        );
        let mut entries: Vec<String> = std::fs::read_dir(&*scratch.0)
            .expect("scratch")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        entries.sort();
        assert_eq!(
            entries,
            ["run"],
            "nothing besides the named file's directory"
        );
    }
}

#[cfg(test)]
mod corpus_input_tests {
    use super::*;

    pub(super) struct Scratch(pub(super) crate::scratch::ScratchDir);

    impl Scratch {
        pub(super) fn open() -> Self {
            let root = crate::scratch::ScratchDir::path_in_target("nts-suite-input");
            std::fs::create_dir(&root).expect("private scratch");
            Self(root)
        }
    }

    #[test]
    fn encoded_cases_reach_the_worker_without_empty_substitution() {
        let scratch = Scratch::open();
        let file = scratch.0.join("encoded.ts");
        let workspace = Workspace::open(&scratch.0, 0).expect("worker");
        for bytes in [
            b"\xff\xfe\x61\0".as_slice(),
            b"\xfe\xff\0\x61",
            b"\xffconst x=1;",
        ] {
            std::fs::write(&file, bytes).expect("encoded input");
            assert!(single_file(&file));
            let _ = examine(&file, &workspace);
            assert_eq!(
                std::fs::read(workspace.src.join("main.ts")).expect("worker input"),
                bytes
            );
        }
        std::fs::write(&file, b"\xff// @filename: other.ts\n").expect("multi-file input");
        assert!(!single_file(&file));
    }

    #[test]
    fn an_unreadable_case_is_measured_as_a_named_failure() {
        let scratch = Scratch::open();
        let file = scratch.0.join("missing.ts");
        let workspace = Workspace::open(&scratch.0, 0).expect("worker");
        assert!(
            single_file(&file),
            "must reach examine rather than disappear"
        );
        let result = examine(&file, &workspace);
        let Outcome::Failed(message) = result.outcome else {
            panic!("an unreadable input must fail");
        };
        assert!(message.contains("could not copy case"), "{message}");
        assert!(message.contains(file.as_str()), "{message}");
        assert!(!workspace.src.join("main.ts").exists());
    }

    #[test]
    fn a_corpus_worker_can_compile_the_clis_deep_binary_chain() {
        let scratch = Scratch::open();
        let file = scratch.0.join("deep-chain.ts");
        // The same deep left-associated shape as the upstream binder stress
        // case: it passed the CLI but overflowed a default 2 MiB worker.
        let numeric = (0..1500)
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join(" + ");
        let strings = vec!["''"; 4950].join(" +\n");
        std::fs::write(&file, format!("{numeric};\nvar caps = {strings};\n"))
            .expect("deep-chain case");
        let totals = run(&scratch.0, &[file], 1).expect("corpus worker");
        assert_eq!(totals.lowered, 1);
        assert_eq!(totals.refused, 0);
        assert_eq!(totals.rejected, 0);
        assert_eq!(totals.failed, 0);
        assert_eq!(totals.invalid, 0);
        assert_eq!(totals.uncompilable, 0);
        assert_eq!(totals.unverifiable, 0);
    }
}

#[cfg(test)]
#[path = "../../../compiler/test-support/scratch.rs"]
mod scratch;
