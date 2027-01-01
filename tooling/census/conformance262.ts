import {oracleCommandOptions} from '../gate/oracle-entry-options.ts';
import {withPreparedOracle} from '../gate/canonical-environment.ts';
import {CARGO_OWNER} from '../gate/cargo.ts';
import {gitArguments} from "../gate/git-arguments/main.ts";
import {cacheLocation} from '../gate/cache-capabilities.ts';
// Every Test262 case under a directory, each given one of five outcomes, with
// every non-pass attributed to a named cause. A conformance run.
//
//   node tooling/census/conformance262.ts [--under test/language] [--jobs N]
//        [--rows <jsonl>] [--sites N] [--json <file>]
//        [--record <tsv>] [--check <tsv>] [--recorded <tsv>] [--resume]
//        [--backend c|llvm|jvm] [--paths-from <tsv> ...] [--fresh]
//        [--suite test262|typescript] [--record-pending <tsv>] [--case <path> ...] [--repeats N]
//        [--kept-answers]
//
// `--resume` continues a `--rows` file instead of truncating it. Long node runs
// die on this box -- a full run was killed twice at ~4,800 of 8,005, detached
// or not -- so the rows are the checkpoint. The file's first line names the
// compiler's fingerprint and the directory, and a resume against a different
// binary or directory refuses: rows from two compilers are not one run.
//
// `--recorded <tsv>` is the gate's mode: the population is the cases the record
// names -- the ones that ran -- and each is checked against what it did. Minutes
// rather than the full run's quarter hour, and it answers the question a floor
// asks: did anything that ran stop running, or change its answer? A full run
// re-records, and is what finds new passes.
//
// `--backend` runs the cases on another backend, and a record names the
// backend that wrote it: `--recorded` refuses another backend's. Off C, a
// parse or resolution negative is skipped, because the frontend decides it
// before any backend runs. `--paths-from <tsv>` selects the cases another
// record names without comparing against it, which is how a backend's first
// record is made from C's.
//
// `--suite typescript` runs the TypeScript conformance cases instead
// (`tests/typescript/<family>/<case>.ts`, selected by `suites/typescript.ts`):
// strict TypeScript with test262's front matter and harness. Its versioned
// record pins every case: pass, wrong, refused by diagnostic code and location,
// invalid HIR with generated numbers normalized, or runtime abort. Raw prose
// remains in the run's rows and rankings. The outcomes corpus's shared
// progress policy holds transitions; a timeout or tool failure cannot be a
// recorded result. Before --recorded selects a population, the record is
// checked against the complete source inventory: a case with no row yet is
// pending, listed and not run, and a row whose case is gone fails. An
// improvement passes and is listed. Rankings remain a display projection.
//
// `--kept-answers` is for checking a change by hand, on the TypeScript suite:
// node answers each case once per machine rather than once per backend and run.
// An answer is taken again only while its source, node, harness and input facts
// are unchanged (differential/kept-answers.ts). The gate's steps and every record writer
// measure node themselves, so both refuse it.
//
// `--record-pending <tsv>` is the full check's writer, after landing
// (tooling/records/record-pending.ts), from a clean pin. On the TypeScript
// suite it runs the whole selection, holds every recorded case to its row, and
// on a clean comparison writes the rows of the pending and the improved cases,
// every other line byte for byte. On test262 it measures exactly the cases a
// census listed (`--case <path>`, repeated), `--repeats` times from scratch,
// and writes a row only for a case every repeat agrees on: a case that runs
// now (pass, or fail with what it threw) or a recorded fail that passes. A
// case the repeats disagree on is unstable: said, and not written. A run on a
// degraded machine writes nothing.
//
// **A test262 check lists, and does not record.** Its record holds the cases
// that ran, so a whole run held to it (`--check`, the census steps) prints a
// pending line for each case that runs now and has no row, and an improved
// line for each recorded fail that passes, each naming the record; a recorded
// case that regressed, changed or went missing fails it. The full check
// records what it listed (tooling/records/record-pending.ts's test262 kind).
//
// # Why this exists beside `run262.ts`
//
// `run262.ts` builds and runs one file at a time over the slice it can run --
// positive, no `includes:`, strict lane -- and reports buckets over *that
// slice*. Two things it cannot do are what this file is for:
//
//   1. **The suite is the denominator.** A pass rate over files attempted is a
//      different number from a pass rate over files in the suite, and only the
//      second is conformance. Every selected case gets an outcome here,
//      including the ones nobody attempted, and says why it was not attempted.
//   2. **Every non-pass has a cause.** Not the bucket -- the cause, ranked three
//      ways (see "Three rankings").
//
// Both runners call `attempt262.ts`, so they cannot disagree about what one
// file did; they differ only in which files they ask about and what they say.
//
// # The five outcomes, all reported, every time
//
//   pass         ran, completed. `strict-pass` in `docs/conformance/test262.md`'s
//                words: one strict variant, never promoted to a file pass.
//   fail         ran and was wrong: an uncaught throw. **The serious one.**
//   refused      the compiler declined: a checker error or an `NTS` refusal.
//                Expected, and the useful signal -- it maps onto the refusal
//                families the compiler lane ranks.
//   unsupported  the *harness* cannot run it: a scope exclusion, a negative
//                test (not judged yet), an `includes:` file or a harness entry
//                the stand-in does not provide. A fact about this instrument.
//   no-verdict   crashed, timed out, did not link, or the instrument failed.
//
// **An instrument that scores a file it never ran as a pass** is the failure
// this project has paid for most often -- a census counting transport errors as
// clean, a zero measuring the harness's own blindness, a sweep that ran zero
// iterations and printed `failed=0`. Hence: five outcomes that must sum to the
// population, a reconciliation that fails the run when they do not, and the
// self-checks in `attempt262.ts` (a control, a sabotage and a refusal arm)
// before anything is counted.
//
// # Exclusions are a column, never a filter
//
// Excluded cases are still run. The headline divides by the population minus
// the exclusions and says how many that is; the raw rate over the whole
// population is printed beside it. Exclusions come from two places, and both
// carry a reason and an authority:
//
//   - `features.json`'s `inapplicable` class -- already the ledger of Test262
//     features that `docs/language/boundaries.md` puts out of scope. Read, not copied: two
//     lists of one fact disagree the day one is edited.
//   - `test262-exclusions.json`, for anything that is not a feature token.
//
// An exclusion naming a feature or path the suite no longer has is an error,
// and an exclusion with a *passing* case is news (FIXED): nothing goes red when
// a decline stops being necessary, so this says it out loud.
//
// # Three rankings
//
// A refused case may carry several causes, and the compiler reports one
// blocker at a time, so "how often is X the cause" has three honest answers:
//
//   first  X is the first root reported             -- where reduction starts
//   sole   X is the only root reported             -- the most fixing X could clear
//   any    X is among the roots                     -- reach
//
// `sole` is the work signal; `first` is what earlier censuses ranked. Roots
// exclude the two cascade codes (NTS1003 "because a refusal above", NTS1005
// "this statement is skipped"), which are consequences, not causes. A sole
// cause is sole *among what was reported*: a lowering refusal can stand in
// front of another the compiler has not reached yet.
//
// **A checker root is sole over nothing.** A program that does not typecheck
// is never lowered, so a `TS` sole root has every lowering refusal behind it
// unreported, not absent. Measured 2026-09-28: `TS2554 Expected 1 arguments,
// but got 0` (the stand-in's `Test262Error` arity) was the sole root of 483
// files; with it fixed, 7 of them passed, 1 answered wrongly, and 475 stopped
// at a lowering or backend refusal the checker had kept out of sight.
// `sole` is an upper bound for every root, and for a checker root a loose one.

import {hostObservations} from "../gate/host-observations.ts";
import {dataDirectory} from '../gate/reader-inputs/main.ts';
import {recordCensusPhaseFrame} from './phase-costs.ts';
import { checkerPin } from "./checker-pin.ts";
import { judgeEarlyNegative, judgeEarlyPositive } from "./early-errors.ts";
import { execFileSync, spawnSync } from "node:child_process";
import { appendFileSync, existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { BACKENDS, selfChecks } from "./attempt262.ts";
import { bodyOf, collectCaseRoots, environment, harnessHashOf, pinCompiler, populationOf } from "./project.ts";
import { mergeTypeScriptRecord, parseTypeScriptRecord, TYPESCRIPT_OBSERVATIONS_VERSION, TYPESCRIPT_RECORD_VERSION } from "./typescript-record.ts";
import {censusReconciliation,comparisonFailures,comparisonLines,comparisonProblem,compareTest262Run,compareTypeScriptRun,fullTypeScriptRecord,observeTypeScriptCases,oracleCaseVerdict,pendingRecordedLine,pendingRecordWrite,preparedOracleIdentity,
  pendingTypeScriptCases,recordingCommit,recordWriterProblem,resumeCheckpoint,typeScriptReport,
  CENSUS_VERDICT_POLICY,TypeScriptUnmeasuredCase,type CensusEvidence,type CensusHold,type CensusTimeout} from "./recorded-run.ts";
import { mergeTest262Record, parseTest262Record, serializeTest262Record } from "./test262-record.ts";
import { CENSUS_OUTCOMES, CENSUS_REPORT_VERSION, writeCensusReport } from "./census-report.ts";
import { selectTypescript, typescriptOracleIdentity } from "./suites/typescript.ts";
import { measureTypeScriptAnswers } from "./typescript-oracles.ts";
import { typeScriptOracleHandoff } from "./typescript-oracle-results.ts";
import { ownCensusScratch } from "./census-scratch.ts";
import { provenanceOf } from "../conformance/pin.ts";
import {ToolingInstrumentError} from "../gate/step-result.ts";
import {durableRecord} from "../gate/durable-record.ts";
import {measuredWriter} from "../records/measured.ts";
import { memoryRun, closeMemoryRun } from "./worker-memory.ts";
import { runMemoryWorkers } from "./worker-pool.ts";
import { acquireToken, withToken } from "../gate/tokens.mjs";
import { OUTPUT_PREFIX_VERSION } from "../conformance/output-prefix.ts";
import { exitCommand, isCommandExit, runAsCommand } from "../differential/command-entry/main.ts";
import {publishRun,reconcileRun,recordRunError,runEvidence,SelfCheckFailure} from "../conformance/terminal-verdict.ts";
import {ownTemporary} from '../gate/host-environment.ts';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, "../..");
const TYPESCRIPT_CASES=dataDirectory(new URL('../../tests/typescript/',import.meta.url));
const evidence:CensusEvidence=runEvidence();
let stepEvidenceFile:string|null=null;

runAsCommand(import.meta.url, async()=> {
try {
const argvEarly = process.argv.slice(2);
// Which suite: test262, upstream and unedited, or the TypeScript cases. The
// suite's root is what every path is relative to.
const SUITE_NAME = argvEarly.includes("--suite") ? argvEarly[argvEarly.indexOf("--suite") + 1] : "test262";
const TYPESCRIPT = SUITE_NAME === "typescript";
const SUITE = TYPESCRIPT ? ROOT : join(ROOT, "third_party/test262");
const LANGUAGE = TYPESCRIPT ? "ts" : "js";
const HARNESS_HASH = harnessHashOf(LANGUAGE);
const NTS = process.env.NTS_BIN ?? join(ROOT, "target/release/nts");
const CC = process.env.CC ?? "cc";
// Under `~/.cache`, not `/tmp`: `/tmp` is a tmpfs that runs out of inodes
// before bytes, and a full run makes a runtime build per case.
const {path:SCRATCH}=ownCensusScratch(closeMemoryRun);

const argv = process.argv.slice(2);
const flag = (name, fallback) => {
  const at = argv.indexOf(name);
  return at === -1 ? fallback : argv[at + 1];
};
const flagAll = (name) => argv.flatMap((arg, at) => (arg === name ? [argv[at + 1]] : []));
const under = flag("--under", TYPESCRIPT ? relative(ROOT,fileURLToPath(TYPESCRIPT_CASES)) : "test/language");
// Eight, not a fraction of the cores: memory, not CPU, is what ran out. The
// frontend is the large process, and eight of them at their ordinary ~100 MB
// leave room for one case that climbs to the cap.
const jobs = Number(flag("--jobs", String(Math.min(8, hostObservations().availableWidth()))));
const rowsFile = flag("--rows", null);
const resume = argv.includes("--resume");
// `--fresh` uses mutable worker scratch instead of immutable case roots,
// for isolating materialization differences. Native capture is fresh either way.
const FRESH = argv.includes("--fresh");
const jsonFile = flag("--json", null);
// The whole run's totals, for the full check to keep (census-report.ts).
const reportFile = flag("--report", null);
stepEvidenceFile = flag("--step-evidence", null);
const sites = Number(flag("--sites", "25"));
const recordFile = flag("--record", null);
const recordedFile = flag("--recorded", null);
const recordPendingFile = flag("--record-pending", null);
const checkFile = flag("--check", recordedFile ?? recordPendingFile);
// The cases other records name, run without comparing against them: how a
// backend's first record is made from C's, so the two cover the same cases and
// "passes on C and not here" is a row-for-row question. Repeatable, for the
// union: a backend re-recorded from C's record alone would drop the cases it
// passes and C refuses, so a re-record names its own previous record too.
const pathsFrom = flagAll("--paths-from");
const pathsFromFile = pathsFrom.length === 0 ? null : pathsFrom.join(" + ");
// The cases a census listed, named one by one: test262's writer's population.
const casesNamed = flagAll("--case");
// How many times test262's writer measures them: it writes a row only where every repeat agrees.
const repeats = Number(flag("--repeats", "1"));
const KEPT_ANSWERS = argv.includes("--kept-answers");

function cannotMeasure(why: string | ToolingInstrumentError): never {
  throw typeof why === "string" ? new ToolingInstrumentError("tooling-setup",why) : why;
}

if (!existsSync(NTS)) cannotMeasure(`no compiler at ${NTS}; set NTS_BIN`);
if (!["test262", "typescript"].includes(SUITE_NAME)) cannotMeasure(`--suite ${SUITE_NAME} is neither test262 nor typescript`);
if (!existsSync(SUITE)) cannotMeasure("no test262 checkout; tooling/bootstrap/bootstrap.sh clones it");
// **A record is a claim about a commit, so it is written from a pin of one.**
// A record's header names its commit only for a clean, unpatched pin (see
// recordCommit), and the gate's record-age line reads that name. On
// 2026-09-30 a record written from target/release/nts came out "written
// before records named their commit", undoing the age line by the shape of
// an invocation. So --record refuses anything else, before the run, not after it.
for (const [writer, file] of [["--record", recordFile], ["--record-pending", recordPendingFile]]) {
  if (!file) continue;
  const problem=recordWriterProblem(writer,NTS,provenanceOf(NTS));
  if(problem)cannotMeasure(problem);
}
// The TypeScript writer can fill selected gaps in a completed comparison.
// The test262 writer takes the cases its census listed. Both write against
// their own record.
if (recordPendingFile && (pathsFrom.length > 0 || recordFile || recordedFile || flag("--check", null) || (!TYPESCRIPT && casesNamed.length === 0))) {
  cannotMeasure(TYPESCRIPT
    ? "--record-pending runs TypeScript against its own record, with optional --case names and no other record flag"
    : "test262's --record-pending measures exactly the cases a census listed (--case <path>, repeated) against its own record, with no other selection or record flag");
}
// **A report is the whole directory's.** Its denominator is the selection, so
// a record's or a list's cases, or another record's paths would
// count a part as the whole.
if (reportFile && (TYPESCRIPT || recordedFile || recordPendingFile || pathsFrom.length > 0 || casesNamed.length > 0)) {
  cannotMeasure("--report counts a whole test262 directory: no --suite typescript, --recorded, --record-pending, --paths-from or --case");
}
if (KEPT_ANSWERS && (!TYPESCRIPT || recordFile || recordPendingFile || process.env.NTS_GATE_STEP)) {
  cannotMeasure("--kept-answers checks a change on the TypeScript suite: a gate step and a record writer measure node themselves");
}
if (casesNamed.length > 0 && !recordPendingFile) cannotMeasure("--case names the cases --record-pending measures, and nothing else");
if (!Number.isInteger(repeats) || repeats < 1 || (repeats > 1 && !(recordPendingFile && !TYPESCRIPT))) {
  cannotMeasure("--repeats takes a whole number of at least 1, and only test262's --record-pending repeats");
}

const { path: PINNED, fingerprint: FINGERPRINT } = pinCompiler(NTS, SCRATCH);
process.env.NTS_CHECKERS = "1";


ownTemporary(SCRATCH);
// Executed programs retain the address-space cap. Compiler processes use a
// resident worker cap under the aggregate run slice; no compiler RLIMIT_AS.
// Zero disables the program/individual cap, while the aggregate stays bounded.
const MEMORY_CAP_KB = Number(process.env.NTS_CENSUS_MEMORY_CAP_KB ?? 6_000_000);
// Runtime objects compiled once and kept across runs; `attempt262.ts`'s
// `withCachedObjects` says why this is the same program and how it is keyed.
const OBJECT_CACHE = cacheLocation('NTS_CENSUS_OBJECT_CACHE',process.env,()=>join(homedir(), ".cache/nts/c-objects"));
/**
 * What the machine was doing, from `/proc/meminfo` and the load average --
 * taken at the start and the end, and printed with the result.
 *
 * **A full-corpus number taken under swap is not the same measurement as one
 * taken idle**, and nothing in a record would say which it is: timeouts and
 * the memory cap fire more, the object cache races more, and a floor set from
 * a degraded run is one every other lane then has to clear. This file has
 * already been OOM-killed three times on this box. The state is part of the
 * claim, so it is in the output.
 *
 * The readings are the kernel's, unless the run was given its own
 * (NTS_HOST_OBSERVATIONS): a test gives its census an ample machine that
 * pages nothing (tooling/gate/test-memory.ts), so the host's paging never
 * decides whether its writer writes.
 */
function machineState() {
  const host=hostObservations(),memory=host.memory(),swap=host.swap(),paging=host.paging();
  const gb=(bytes:number)=>Number((bytes/2**30).toFixed(1));
  const [one,five]=host.load();
  return {
    at:Date.now(),pages_swapped:paging.inputPages+paging.outputPages,
    available_gb:gb(memory.availableBytes),swap_used_gb:gb(swap.totalBytes-swap.freeBytes),
    swap_total_gb:gb(swap.totalBytes),load:[Number(one.toFixed(1)),Number(five.toFixed(1))],cores:host.availableWidth(),
  };
}
const machineAtStart = machineState();
const machineStarted=hostObservations().now();

/** The least memory seen while the run was going, sampled at each progress mark. */
let lowestAvailableGb = machineAtStart.available_gb;
const describeMachine = (m) =>
  `${m.available_gb} GB available, swap ${m.swap_used_gb}/${m.swap_total_gb} GB, load ${m.load[0]}/${m.load[1]} (1m/5m), ${m.cores} cores`;

// Which backend compiles and runs each case (`attempt262.ts` `BACKENDS`): `c`,
// `llvm` or `jvm`. test262 runs on every backend; each records its own outcomes.
const BACKEND = flag("--backend", "c");
if (!(BACKEND in BACKENDS)) {
  cannotMeasure(`--backend ${BACKEND} is none of ${Object.keys(BACKENDS).join(", ")}`);
}
// Before anything runs: comparing against another backend's record would spend
// the whole run to report a mismatch nothing could act on.
for (const file of [recordedFile, checkFile]) {
  if (file && existsSync(file) && recordedBackendOf(file) !== BACKEND) {
    cannotMeasure(`${file} records the ${recordedBackendOf(file)} backend and this run is ${BACKEND}: a record answers for the backend that wrote it`);
  }
}
const TOOLS = { nts: PINNED, cc: CC, memoryCapKb: MEMORY_CAP_KB, objectCache: OBJECT_CACHE, backend: BACKEND, fresh: FRESH, deferLiveness: true };
// Census uses the source oracle even when nts itself is a pinned binary.
// Bind both its verified toolchain and the single-case roots/options contract.
// Resume and report compare this identity too, so they need the same prepared
// recipe as the run that wrote the checkpoint, even when no cases remain.
const SOURCE_ORACLE = TYPESCRIPT ? await preparedOracleIdentity(
  () => withPreparedOracle(()=>{}, {entry:import.meta.url,ambient:true,owned:oracleCommandOptions(process.env,{CC:'text',NTS_BIN:'text',NTS_CHECKERS:'positive',NTS_CENSUS_MEMORY_CAP_KB:'nonnegative',NTS_TEST262_PROTOCOL:'text',NTS_CENSUS_DIR:'text'})}),
  typescriptOracleIdentity,
) : undefined;

// --- the population --------------------------------------------------------

// `NTS_TEST262_PROTOCOL`, when set, is a built `nts-test262-protocol` (the gate
// passes the one its release build made, beside `nts`). `cargo run` here takes
// cargo's build-directory lock, so under a gate that runs steps at once it
// waited behind `cargo test` compiling, and it built a second, debug copy of a
// binary the release build already has. Same source, no feature gates it.
let records;
if (TYPESCRIPT) {
  records = selectTypescript(ROOT, under);
} else {
  try {
    const protocol = process.env.NTS_TEST262_PROTOCOL;
    records = execFileSync(
      protocol ?? process.execPath,
      protocol ? ["select", SUITE, under] : [CARGO_OWNER,
        "run", "-q", "-p", "nts-suite", "--no-default-features",
        "--bin", "nts-test262-protocol", "--", "select", SUITE, under,
      ],
      { cwd: ROOT, encoding: "utf8", maxBuffer: 256 * 1024 * 1024 },
    )
      .split("\n")
      .filter((line) => line !== "")
      .map((line) => JSON.parse(line));
  } catch (error) {
    cannotMeasure(`the selection could not be produced: ${String(error.message).split("\n")[0]}`);
  }
}
if (records.length === 0) cannotMeasure(`${under} selected no test`);

// A recorded-only population must not hide a newly added or deleted case.
// TypeScript records contain every outcome, so their inventory is the source's:
// a case with no row yet is pending, listed and left to the full check's
// writer; a row whose case is gone fails here.
let pendingPaths = [];
if (TYPESCRIPT && checkFile) {
  try {
    pendingPaths=pendingTypeScriptCases(readFileSync(checkFile,"utf8"),under,records.map(record=>record.path));
  } catch (error) { cannotMeasure(`${checkFile}: ${error.message}`); }
}

if (TYPESCRIPT) for (const file of pathsFrom) {
  try { parseTypeScriptRecord(readFileSync(file, "utf8")); }
  catch (error) { cannotMeasure(`${file}: ${error.message}`); }
}

const chosen = populationOf(records, {
  backend: BACKEND,
  named:
    recordedFile !== null
      ? { file: recordedFile, text: readFileSync(recordedFile, "utf8") }
      : pathsFromFile !== null
        ? { file: pathsFromFile, text: pathsFrom.map((file) => readFileSync(file, "utf8")).join("\n") }
        : casesNamed.length > 0
          ? { file: "--case", text: casesNamed.join("\n") }
          : null,
});
if ("refused" in chosen) cannotMeasure(chosen.refused);
const population = chosen.population;
const unmeasuredPending=new Set(TYPESCRIPT&&!recordFile&&!recordPendingFile?pendingPaths:[]);
const partial = recordedFile !== null || casesNamed.length > 0;

// --- exclusions ------------------------------------------------------------

const FEATURES = JSON.parse(readFileSync(new URL('./features.json',import.meta.url), "utf8"));
const EXTRA = JSON.parse(readFileSync(new URL('./test262-exclusions.json',import.meta.url), "utf8"));

/**
 * `{ id, kind, match, reason, authority }` -- one list, from two ledgers.
 * Both are test262's: a TypeScript case is in scope by being written, so its
 * suite excludes nothing.
 */
const exclusions = TYPESCRIPT ? [] : [
  ...Object.entries(FEATURES.features ?? FEATURES)
    .filter(([name, entry]) => !name.startsWith("//") && entry?.class === "inapplicable")
    .map(([name, entry]) => ({
      id: `feature:${name}`,
      kind: "feature",
      match: name,
      reason: entry.reason,
      authority: entry.authority,
      source: "features.json",
    })),
  ...EXTRA.exclusions.map((entry) => ({
    id: `${entry.kind}:${entry.match}`,
    ...entry,
    source: "test262-exclusions.json",
  })),
];

const excludedBy = (record) =>
  exclusions.filter((entry) =>
    entry.kind === "feature"
      ? record.features.includes(entry.match)
      : entry.kind === "path"
        ? record.path === entry.match || record.path.startsWith(entry.match.endsWith("/") ? entry.match : `${entry.match}/`)
        : entry.kind === "include"
          // A harness file the test declares in `includes:` -- for an include
          // that exists to test something a documented non-goal forbids.
          ? record.includes.includes(entry.match)
          : false,
  );

// The audit runs against the *whole* selection, not the measured cases: a run
// over a record's cases that misses a feature must not make its exclusion look stale.
const audit = { withoutReason: [], naming_nothing: [], unknownKind: [] };
for (const entry of exclusions) {
  if (!entry.reason || !entry.authority) audit.withoutReason.push(entry.id);
  if (entry.kind !== "feature" && entry.kind !== "path" && entry.kind !== "include") audit.unknownKind.push(entry.id);
  // An include exclusion names a harness file: stale when the pin no longer
  // ships it, whichever directory this run measures.
  else if (entry.kind === "include" && !existsSync(join(SUITE, "harness", entry.match))) audit.naming_nothing.push(entry.id);
  else if (!records.some((record) => excludedBy(record).includes(entry))) {
    // Only an error for exclusions that could name something under `under`:
    // a `built-ins` path is not stale because this run is `test/language`.
    const inScope = entry.kind !== "path" || entry.match.startsWith(under);
    if (inScope && entry.kind === "path") audit.naming_nothing.push(entry.id);
    if ((entry.kind === "feature" || entry.kind === "include") && inScope) entry.unseen = true;
  }
}

const exclusionFailures=Object.entries(audit).flatMap(([fault,ids])=>ids.map(id=>({
  kind:"exclusion-audit" as const,subject:`${under} ${id}`,reason:fault,
})));
evidence.failures.push(...exclusionFailures);

// --- the harness boundary ----------------------------------------------------
//
// A case the stand-in cannot express is `unsupported` *before* it is compiled,
// with the reason, so that a missing harness entry is never ranked as a
// compiler refusal. Without this, 7,074 of the 15,078 positive no-include cases
// under `test/language` -- 3,601 calling `assert.throws`, 3,835 async `$DONE`
// tests -- arrived as TypeScript errors ("Property 'X' does not exist on type
// 'X'") and would have topped the refusal ranking as the compiler's fault.


function harnessGap(record, source) {
  if (record.schedule !== "planned") return `scope:${record.reason ?? record.schedule}`;
  // Every negative is judged (see `judgeNegative`): parse and resolution by
  // the checker's evidence, runtime by what was thrown. Resolution is module
  // loading, in the lane with module tests since 2026-10-02.
  // An include is not a gap: `materialise` compiles it as test262 wrote it,
  // and one nts cannot compile refuses like any other source, ranked.
  // An `async` test is attempted: the stand-in has `$DONE`, and `attempt`
  // judges the case by the line it prints (harness-done.ts).
  const body = bodyOf(source);
  if (/\$262\b/.test(body)) return "harness:$262";
  return null;
}

/**
 * A checker error that names the stand-in rather than the test.
 *
 * `assert` was a class, not callable, so a test calling `assert(cond)` -- the
 * harness's base entry -- reports `typeof assert` is not callable; a member the
 * stand-in lacks reports it does not exist on `typeof assert`. Both are ours.
 */
const CASCADE = new Set(["NTS1003", "NTS1005"]);
const HARNESS_NAMES = new Set(["typeof assert", "Test262Error", "$DONE", "$262", "print"]);
// Roots only: a cascade (NTS1005 "this statement is skipped") has been seen
// located at the end of the harness when the skipped statement is the test's
// first -- its span starts at the leading trivia -- so its place says nothing.
//
// **Named, not placed.** A root *located* in the stand-in is still the
// compiler's: `assert.throws` must call a function value inside a `try`, and the
// refusal of that is a compiler gap any implementation of the harness would hit.
// It is ranked as refused, with `[in the harness]` on its cause key. Only a
// diagnostic that *names* a stand-in gap -- `assert` not callable, `$DONE`
// missing -- is ours alone, and `unsupported`.
const namesHarness = (diagnostic) =>
  !CASCADE.has(diagnostic.code) && diagnostic.named.some((name) => HARNESS_NAMES.has(name));

// --- attempts, in parallel workers -----------------------------------------

let poolInterrupted = false;
async function runAll(all: string[], recheck = false) {
  let results = new Map();
  let paths = all;
  if (paths.length === 0) return results;
  const checkpoint = recheck ? null : rowsFile;
  // The harness is part of what a row measured: a stand-in that gains an
  // overload changes which cases typecheck, so rows from two harnesses are two
  // runs even under one compiler.
  const header = { fingerprint: FINGERPRINT, under, harness: HARNESS_HASH, output_prefix: OUTPUT_PREFIX_VERSION,
    verdict_policy: CENSUS_VERDICT_POLICY,
    ...(TYPESCRIPT ? { observations: TYPESCRIPT_OBSERVATIONS_VERSION, oracleIdentity: SOURCE_ORACLE } : {}) };
  if (checkpoint && resume && existsSync(checkpoint)) {
    try{
      const saved=resumeCheckpoint(checkpoint,readFileSync(checkpoint,"utf8"),header,paths);
      results=saved.rows;
      if(saved.obsoleteTimeouts.size){
        process.stderr.write(`  resume discarded: ${rowsFile} has census verdict policy ${saved.previousPolicy??"missing"}; measuring ${saved.obsoleteTimeouts.size} legacy timeout row(s) again\n`);
        for(const path of saved.obsoleteTimeouts)process.stderr.write(`    ${path}\n`);
      }
    }catch(error){cannotMeasure(error.message);}
    writeFileSync(checkpoint, [JSON.stringify(header), ...[...results.values()].map((row) => JSON.stringify(row))].join("\n") + "\n");
    process.stderr.write(`  resumed: ${results.size} row(s) kept from ${rowsFile}\n`);
    paths = paths.filter((path) => !results.has(path));
  } else if (checkpoint) writeFileSync(checkpoint, `${JSON.stringify(header)}\n`);
  let done = 0;
  const started = Date.now();
  // The workers' memory is the run's reservation in the machine's memory
  // ledger, made only once saved rows have removed completed cases: a fully
  // resumed selection starts no workers and asks for nothing. A worker asks
  // for its next path when it has finished the last one, so while the
  // reservation is outranked the run gives way case by case
  // (`tooling/census/worker-pool.ts`).
  if (paths.length > 0) {
    const workers = Math.min(jobs, paths.length);
    const report = (message: string) => process.stderr.write(`  ${message}\n`);
    report(`census start: ${under}; ${paths.length} case(s); ${workers} worker(s)`);
    try {
      await withPreparedOracle(()=>{}, {entry:import.meta.url,ambient:true,owned:oracleCommandOptions(process.env,{CC:'text',NTS_BIN:'text',NTS_CHECKERS:'positive',NTS_CENSUS_MEMORY_CAP_KB:'nonnegative',NTS_TEST262_PROTOCOL:'text',NTS_CENSUS_DIR:'text'})});
      if (KEPT_ANSWERS) {
        const answers = await measureTypeScriptAnswers({ paths, jobs: workers, scratch: join(SCRATCH, "answers"), kept: true });
        process.env.NTS_TYPESCRIPT_ORACLE = JSON.stringify(typeScriptOracleHandoff(answers.directory));
        report(`node's answers: ${answers.count - answers.measured} kept, ${answers.measured} measured`);
      }
      await runMemoryWorkers({
        paths, jobs: workers, memory: memoryRun(), workerBytes: MEMORY_CAP_KB * 1024, key: `conformance262-${BACKEND}`, what: `conformance262 --backend ${BACKEND}: ${paths.length} case(s)`,
        // One gate token per in-flight case: an elastic step's share follows its work.
        token: (path, signal) => acquireToken({ project: path,backend:BACKEND }, signal),
        args: (index) => [fileURLToPath(new URL("./attempt262-worker.ts", import.meta.url)), join(SCRATCH, `w${index}`), PINNED, CC, SUITE, String(MEMORY_CAP_KB), OBJECT_CACHE, BACKEND, FRESH || recheck ? "fresh" : "roots", LANGUAGE],
        report,
        onRow: (row) => {
          results.set(row.path, row);
          done += 1;
          recordCensusPhaseFrame(row.phase_costs);
          if (checkpoint) appendFileSync(checkpoint, `${JSON.stringify(row)}\n`);
          if (done % 500 === 0) {
            const rate = done / ((Date.now() - started) / 1000);
            lowestAvailableGb = Math.min(lowestAvailableGb, machineState().available_gb);
            process.stderr.write(`  ${done}/${paths.length} attempted (${rate.toFixed(1)}/s)\n`);
          }
        },
      });
    } catch (error) {
      if(isCommandExit(error))throw error;
      poolInterrupted = true;
      recordRunError(evidence,`census ${under}, ${done} of ${paths.length} case(s) delivered`,error);
    }
    const missing = paths.filter(path => !results.has(path));
    if (missing.length) {
      poolInterrupted = true;
      const listed = missing.slice(0, sites);
      const rest = missing.length - listed.length;
      evidence.instruments.push({kind:"tooling-setup",reason:
        `${under}: ${missing.length} unmeasured case(s) without a worker row: ${listed.join(", ")}` +
        (rest > 0 ? ` (+${rest} more)` : "") +
        (rowsFile ? `; rerun with --resume to reuse rows saved in ${rowsFile}` : "")});
    }
    report(`census ${missing.length ? "partial" : "complete"}: ${under}; ${done}/${paths.length} attempted; ${workers} worker(s); ${((Date.now()-started)/1000).toFixed(1)} s elapsed`);
  }
  return results;
}

// --- classification ---------------------------------------------------------

const causeKey = (d) => `${d.code} ${d.message}${d.where === "harness" ? " [in the harness]" : ""}`;

function classify(row) {
  // Valid JavaScript never raises nts's own early errors (early-errors.ts).
  const early = judgeEarlyPositive(row);
  if (early) return early;
  switch (row.bucket) {
    case "strict-pass":
      return { outcome: "pass" };
    case "wrong-output":
      return { outcome: "fail", cause: "wrong output before a native decline",
        detail: `printed ${JSON.stringify(row.printed)}; Node ${JSON.stringify(row.nodeOutput)}` };
    case "threw":
      return {
        outcome: "fail",
        cause: `threw ${row.thrown}`,
        detail: row.message ?? `uncaught ${row.thrown}`,
      };
    case "unsupported": {
      if (row.why === "link") {
        // C the compiler wrote and `cc` would not take: no verdict, and a
        // compiler defect rather than a decline -- nothing refused it.
        return { outcome: "no-verdict", cause: `link: ${row.first ?? "?"}` };
      }
      if (row.why === "emit") {
        return {
          outcome: "no-verdict",
          cause: row.first ? `emit: ${row.first}` : "the emitter exited non-zero and printed nothing",
        };
      }
      const diagnostics = row.diagnostics ?? [];
      if (diagnostics.some(namesHarness)) {
        const which = diagnostics.find(namesHarness);
        return { outcome: "unsupported", cause: `harness:${which.code} ${which.message}` };
      }
      const roots = diagnostics.filter((d) => !CASCADE.has(d.code));
      if (roots.length === 0) {
        // Nothing parsed at all is a reading failure, not a cascade: 66 JVM
        // backend declines said exactly that while `parseDiagnostics`
        // skipped their `declined:` prefix.
        return {
          outcome: "refused",
          cause: diagnostics.length === 0 ? "(no diagnostic read)" : "(cascade only: no root reported)",
          roots: [],
        };
      }
      return { outcome: "refused", cause: causeKey(roots[0]), roots };
    }
    case "timeout":
      return { outcome: "no-verdict", cause: `timeout${row.why ? ` (${row.why})` : ""}` };
    // A TypeScript case node itself fails: the case is wrong, not the compiler.
    case "oracle-rejected":
    case "oracle":
      return oracleCaseVerdict(row.why);
    case "crash":
      return { outcome: "no-verdict", cause: `crash (${row.why})${row.first ? `: ${row.first}` : ""}`, ...(row.stopped ? { stopped: row.stopped } : {}) };
    case "memory-cap":
      return { outcome: "no-verdict", cause: row.residentWorkerBytes
        ? `resident memory cap (worker ${(row.residentWorkerBytes / 2 ** 30).toFixed(2)} GiB, run ${(row.residentRunBytes / 2 ** 30).toFixed(2)} GiB; ${row.why})`
        : `exceeded the ${MEMORY_CAP_KB / 1e6} GB address-space cap (${row.why})` };
    case "invalid-hir":
      return { outcome: "no-verdict", cause: `invalid HIR: ${row.first}` };
    default:
      return { outcome: "no-verdict", cause: `${row.bucket}${row.why ? `: ${row.why}` : ""}` };
  }
}

// --- negative tests, phase-exact ---------------------------------------------
//
// `docs/conformance/test262.md`: "a generic compiler refusal cannot satisfy an
// expected JavaScript exception; an expected SyntaxError cannot be satisfied by
// a runtime TypeError." So a negative test is never judged by *whether* the
// compiler said no, only by *how*.
//
// **parse** (4,122 planned under `test/language`, every one `SyntaxError`):
//
//   fail     the checker accepted the program -- no TS diagnostic at all. An
//            early SyntaxError went undetected; whether lowering then refused
//            or the program ran does not matter, the phase that had to reject
//            it did not. **The serious one**, as for positives.
//   pass     rejected by at least one *evidence code*: a TS code that no
//            attempted positive case -- valid JavaScript -- draws anywhere in
//            the corpus. A code valid JS can draw says nothing about syntax.
//   refused  rejected, but only by codes valid JS also draws (`TS2304`,
//            `TS7006`, ...): the compiler said no, for a reason that is not
//            evidence of the right one. Cause-keyed `negative:`.
//
// A pass is still weaker than test262's: TypeScript prints no location, so the
// evidence code is not shown to be *about* the construct under test -- only to
// be one that valid JavaScript never provokes. The evidence set is printed
// with every run and kept in `test262-evidence-codes.json`, so the rule is
// auditable and its drift is visible.
//
// **runtime** (23): pass only if the program ran and threw exactly
// `negative.error_type`; completing, or throwing anything else, is a fail.
//
// The set is derived from the positives *of this run* when the run is whole;
// a recorded run or a list's cases reads the committed file, because its positives
// are too few to say what valid JavaScript draws.

const EVIDENCE_FILE = fileURLToPath(new URL("./test262-evidence-codes.json",import.meta.url));

// Codes that are evidence although valid JavaScript draws them, each because of
// a named gap in the pinned native checker's parser -- the file's header has the rules.
const OVERRIDES_FILE = fileURLToPath(new URL("./test262-evidence-overrides.json",import.meta.url));
const OVERRIDES = existsSync(OVERRIDES_FILE) ? JSON.parse(readFileSync(OVERRIDES_FILE, "utf8")).overrides : [];
/** The complete native checker identity printed by the compiled binary. */
const CHECKER_PIN = checkerPin(execFileSync(PINNED, ["version"], { encoding: "utf8" }));
/** Codes whose override passed its audit this run; filled after the rows come back. */
const overrideCodes = new Set();
const overrideAudit = [];
let passedByOverride = 0;

function deriveValidJsCodes(rowsByPath) {
  const drawn = new Map();
  for (const c of cases) {
    if (c.record.negative || c.gap !== null) continue;
    const row = rowsByPath.get(c.record.path);
    for (const code of new Set((row?.diagnostics ?? []).map((d) => d.code).filter((k) => k.startsWith("TS")))) {
      drawn.set(code, (drawn.get(code) ?? 0) + 1);
    }
  }
  return drawn;
}

let validJsCodes = null;

function judgeNegative(row, negative) {
  if (["timeout", "memory-cap", "infrastructure-error", "crash"].includes(row.bucket)) {
    return classify(row);
  }
  if (negative.phase === "runtime") {
    if (row.bucket === "threw") {
      return row.thrown === negative.error_type
        ? { outcome: "pass" }
        : { outcome: "fail", cause: `negative:runtime threw ${row.thrown}, expected ${negative.error_type}`, detail: row.message ?? `uncaught ${row.thrown}` };
    }
    if (row.bucket === "strict-pass") {
      return { outcome: "fail", cause: `negative:runtime completed, expected ${negative.error_type}`, detail: "completed" };
    }
    return classify(row);
  }
  const early = judgeEarlyNegative(row, negative);
  if (early) return early;
  const checker = [...new Set((row.diagnostics ?? []).map((d) => d.code).filter((k) => k.startsWith("TS")))];
  if (checker.length === 0) {
    const how = row.bucket === "strict-pass" ? "ran to completion"
      : row.bucket === "threw" ? `ran and threw ${row.thrown}`
      : row.bucket === "invalid-hir" ? "reached invalid HIR"
      : `was refused later (${row.why ?? row.bucket})`;
    return {
      outcome: "fail",
      cause: `negative:${negative.phase} accepted -- ${how}`,
      detail: `accepted: ${how}`,
    };
  }
  const evidence = checker.filter((code) => !validJsCodes.has(code));
  if (evidence.length > 0) return { outcome: "pass", evidence };
  const overridden = checker.filter((code) => overrideCodes.has(code));
  if (overridden.length > 0) {
    passedByOverride += 1;
    return { outcome: "pass", evidence: overridden, byOverride: true };
  }
  const first = (row.diagnostics ?? []).find((d) => d.code.startsWith("TS"));
  return {
    outcome: "refused",
    cause: `negative: rejected only by codes valid JS also draws -- ${first.code} ${first.message}`,
    roots: [],
  };
}

// --- the run -----------------------------------------------------------------

// Roots no run has used in a week, before this one adds its own: what bounds
// their directory (`collectCaseRoots`). A root in use is never collected.
if (!FRESH) collectCaseRoots();
// The self-checks are this step's work too, one process at a time: one token.
const checks = await withToken(() => selfChecks(SCRATCH, TOOLS), { project: "self-checks",backend:BACKEND }).catch(error=>{
  recordRunError(evidence,error instanceof SelfCheckFailure?under:`${under} self-checks`,error);
  finishCensus(undefined,error);
});

const cases = population.map((record) => {
  const source = readFileSync(join(SUITE, record.path), "utf8");
  // The spec section a test names -- for a negative, the rule that makes it an
  // early error -- so an accepted negative can be ranked by the rule to build.
  const esid = /^\s*esid:\s*(\S+)/m.exec(source.split("---*/")[0])?.[1] ?? "(no esid)";
  return { record, gap: unmeasuredPending.has(record.path)?'pending':harnessGap(record, source), excluded: excludedBy(record), esid };
});
const toAttempt = cases.filter((c) => c.gap === null).map((c) => c.record.path);
const rows = await runAll(toAttempt);
const undelivered = new Set(toAttempt.filter(path => !rows.has(path)));
// test262's writer measures its listed cases again, from scratch, before it
// believes any of them: `repeats` runs in all.
const repeatRows = [];
for (let repeat = 1; repeat < repeats; repeat++) repeatRows.push(await runAll(toAttempt));
const heldByPath = new Map<string,CensusHold>();
const timeouts:CensusTimeout[]=[];
evidence.timeouts=timeouts;
for (const observed of [rows,...repeatRows]) {
  for (const [path,row] of observed) {
    if (row.hold && !heldByPath.has(path)) heldByPath.set(path,row.hold);
    if (row.timeoutDiagnostic) {
      timeouts.push({path,reason:row.why,detail:row.timeoutDiagnostic});
      console.log(`  TIMEOUT DIAGNOSTIC: ${path}: ${row.timeoutDiagnostic}`);
    }
  }
}
const holds = evidence.holds;
holds.push(...[...heldByPath].map(([path,hold]) => ({path,...hold})));

// **Derived from `test/language` only.** A built-ins run has its own positives,
// but the set means "what valid JavaScript draws from the *checker*", and the
// language directory is where the syntax lives; a built-ins run that rewrote it
// would move the judging of 4,122 language negatives as a side effect of
// measuring `Array.prototype`. Other directories read the committed set.
//
// **And from a whole run on C only.** The positives are what the checker draws
// from valid JavaScript, and off C a run skips the parse and resolution
// negatives and runs only what another record names (`--paths-from`), so its
// "whole" is not the whole: the JVM lane's first record run rewrote the set as
// `"validJsCodes": {}` with its own machine facts, which would have moved how
// C's negatives are judged at the gate as a side effect of recording the JVM.
//
// **And only when it writes the record.** A whole run held to a record (the
// census) judges negatives by the set that record was judged by, so its
// verdicts and the record's agree; a set derived mid-check would move them.
const derivesEvidence = !poolInterrupted && recordFile !== null && !partial && under === "test/language" && BACKEND === "c" && pathsFromFile === null;
let evidenceNote;
if (derivesEvidence) {
  validJsCodes = deriveValidJsCodes(rows);
  const was = existsSync(EVIDENCE_FILE) ? JSON.parse(readFileSync(EVIDENCE_FILE, "utf8")).validJsCodes : null;
  const added = was ? [...validJsCodes.keys()].filter((k) => !(k in was)) : [];
  const removed = was ? Object.keys(was).filter((k) => !validJsCodes.has(k)) : [];
  evidenceNote = `${validJsCodes.size} TS code(s) drawn by valid JavaScript, derived from this run` +
    (was ? `; against the committed set: +${added.length} [${added.join(" ")}], -${removed.length} [${removed.join(" ")}]` : "; no committed set to compare");
} else {
  if (!existsSync(EVIDENCE_FILE)) cannotMeasure("this run judges negatives against test262-evidence-codes.json, and there is none; run the whole of test/language with --record first");
  validJsCodes = new Map(Object.entries(JSON.parse(readFileSync(EVIDENCE_FILE, "utf8")).validJsCodes));
  evidenceNote = `${validJsCodes.size} TS code(s) drawn by valid JavaScript, read from test262-evidence-codes.json` +
    (partial ? "" : ` (a whole ${under} run, which never re-derives it)`);
}

// The override audit: each entry is applied only if it survives it.
for (const entry of OVERRIDES) {
  const faults = [];
  if (!entry.reason) faults.push("no reason");
  if (!entry.checker_pin) faults.push("no checker pin");
  else if (entry.checker_pin !== CHECKER_PIN) faults.push(`audited against checker ${entry.checker_pin}, the compiler is pinned to ${CHECKER_PIN} -- re-audit it`);
  const known = new Set(records.map((r) => r.path));
  const gone = (entry.positives ?? []).filter((p) => !known.has(p));
  if (under === "test/language" && gone.length > 0) faults.push(`names ${gone.length} positive(s) the suite does not have: ${gone.slice(0, 3).join(", ")}`);
  if (derivesEvidence) {
    const listed = new Set(entry.positives ?? []);
    const unlisted = cases
      .filter((c) => !c.record.negative && c.gap === null && !listed.has(c.record.path))
      .filter((c) => (rows.get(c.record.path)?.diagnostics ?? []).some((d) => d.code === entry.code))
      .map((c) => c.record.path);
    if (unlisted.length > 0) faults.push(`drawn by ${unlisted.length} positive(s) it does not list: ${unlisted.slice(0, 3).join(", ")}`);
  }
  if (faults.length === 0) overrideCodes.add(entry.code);
  overrideAudit.push({ code: entry.code, faults });
  if (faults.length) evidence.failures.push({kind:"evidence-override-audit",subject:`${under} ${entry.code}`,reason:`the evidence-override audit failed: ${faults.join("; ")}`});

}

for (const c of cases) {
  if (c.gap !== null) {
    Object.assign(c, { outcome: "unsupported", cause: c.gap });
    continue;
  }
  const hold = heldByPath.get(c.record.path);
  if (hold) {
    Object.assign(c, { outcome: "no-verdict", cause: hold.reason });
    continue;
  }
  const row = rows.get(c.record.path);
  if (!row) {
    Object.assign(c, { outcome: "no-verdict", cause: "no row came back for this case" });
    continue;
  }
  Object.assign(c, c.record.negative ? judgeNegative(row, c.record.negative) : classify(row));
  if (row.diagnostics) c.named = [...new Set(row.diagnostics.flatMap((d) => d.named))];
}
// **A gain is believed only when it reproduces.** A case whose repeats do not
// all come out as the first did is unstable: it is held to nothing and
// written nowhere, so a flaky pass never raises a record. Judging again must
// not count the evidence overrides again.
if (repeatRows.length > 0) {
  const counted = passedByOverride;
  const said = (judged) => `${judged.outcome}${judged.outcome === "fail" ? `: ${judged.detail}` : ""}`;
  for (const c of cases) {
    if (c.gap !== null || heldByPath.has(c.record.path) || undelivered.has(c.record.path)) continue;
    const again = repeatRows.flatMap((more) => {
      const row = more.get(c.record.path);
      return row ? [said(c.record.negative ? judgeNegative(row, c.record.negative) : classify(row))] : [];
    });
    if (again.some((verdict) => verdict !== said(c))) c.unstable = [said(c), ...again];
  }
  passedByOverride = counted;
}


// --- tallies -------------------------------------------------------------------

const OUTCOMES = CENSUS_OUTCOMES;
const objectTally = { hit: 0, miss: 0 };
for (const row of rows.values()) {
  objectTally.hit += row.objects?.hit ?? 0;
  objectTally.miss += row.objects?.miss ?? 0;
}
const count = (list, pick) => {
  const map = new Map();
  for (const item of list) for (const key of [pick(item)].flat()) map.set(key, (map.get(key) ?? 0) + 1);
  return [...map].sort((a, b) => b[1] - a[1] || String(a[0]).localeCompare(String(b[0])));
};
const tally = Object.fromEntries(OUTCOMES.map((o) => [o, cases.filter((c) => c.outcome === o).length]));
const summed = OUTCOMES.reduce((sum, o) => sum + tally[o], 0);
// Negative-parse tests the compiler accepted: programs the specification says
// must not parse, compiled. A count of its own because it is a ratchet of its
// own -- `all.sh` holds it to a ceiling -- and because a pass count cannot show
// it: these were once 1,600 *passes*, rejected by TypeScript type errors that
// happened to fire on them, until the census compiled JavaScript as JavaScript.
// A program that must not parse, or must not resolve, and compiled.
const acceptedNegative = (c) => c.outcome === "fail" && /^negative:(parse|resolution) accepted/.test(c.cause ?? "");
const negativesAccepted = cases.filter(acceptedNegative).length;
const excludedCases = cases.filter((c) => c.excluded.length > 0);
const inScope = cases.filter((c) => c.excluded.length === 0);
const inScopePass = inScope.filter((c) => c.outcome === "pass").length;

const refused = cases.filter((c) => c.outcome === "refused");
const rankFirst = count(refused, (c) => c.cause);
const rankAny = count(refused, (c) => [...new Set(c.roots.map(causeKey))]);
const rankSole = count(
  refused.filter((c) => new Set(c.roots.map(causeKey)).size === 1),
  (c) => c.cause,
);
/** Why an unsupported case was not attempted: its harness cause, with several missing includes as one. */
const unattemptedCause = (c) => c.cause.startsWith("include:") && c.cause.includes("+") ? "include:(several)" : c.cause;
const family = (c) => {
  if (c.cause.startsWith("negative:")) return "negative test, rejected by no evidence code";
  const code = c.roots[0]?.code ?? "";
  return code.startsWith("TS") ? "checker (TS)" : code.startsWith("NTS1") ? "lowering (NTS1xxx)" : code.startsWith("NTS2") ? "backend/verifier (NTS2xxx)" : "other";
};
const rankNamed = count(
  refused.filter((c) => c.roots.some((d) => d.code.startsWith("NTS"))),
  (c) => [...new Set(c.roots.filter((d) => d.code.startsWith("NTS")).flatMap((d) => d.named))],
);

const exclusionReport = exclusions.map((entry) => {
  const matched = cases.filter((c) => c.excluded.includes(entry));
  return {
    id: entry.id,
    reason: entry.reason,
    source: entry.source,
    cases: matched.length,
    passing: matched.filter((c) => c.outcome === "pass").length,
    unseen: entry.unseen === true,
  };
});

// --- recorded outcomes --------------------------------------------------------
//
// The cases that *ran* -- pass and fail -- are recorded one per line with what
// they did. A fail's record is its uncaught line, so the record fails when the
// answer changes in **either** direction: fixed, or wrong differently. Refused
// and unsupported cases are not recorded; they churn with every compiler
// change and the ranking above is where they are read. A case that leaves the
// ran-set is reported (it regressed into a refusal or worse); a case that
// enters it is news.

const ranRows = cases.filter((c) => c.outcome === "pass" || c.outcome === "fail");
if (recordFile && derivesEvidence && holds.length === 0) {
  writeFileSync(
    EVIDENCE_FILE,
    `${JSON.stringify({
      "//": "TS codes that valid JavaScript draws: the positive test/language cases of the last full conformance262 run. A negative-parse case rejected only by these is 'refused', not 'pass'. Written by --record; see judgeNegative.",
      compiler: FINGERPRINT,
      harness: HARNESS_HASH,
      machine: { start: machineAtStart, end: machineState(), jobs },
      validJsCodes: Object.fromEntries([...validJsCodes].sort((a, b) => a[0].localeCompare(b[0]))),
    }, null, 2)}\n`,
  );
}
/**
 * **The commit a record was written at, so its age can be counted.** A record
 * is re-checked by `--recorded`, whose population is the cases that already
 * ran, so it cannot contain a new pass. Passes a later commit gains stay out
 * of the record until someone needs a full run for another reason: on
 * 2026-09-30, 72 had accumulated unseen. The header names the commit when the
 * compiler is a clean pin, so the gate can say how far behind the record is;
 * this is that commit, or null when the compiler is not one.
 */
function recordCommit() {
  return recordingCommit(provenanceOf(NTS));
}

/**
 * The backend a record was written on. A test262 record written before
 * records named one is C's: every record was, until the runner took `--backend`.
 */
function recordedBackendOf(file) {
  try {
    const text = readFileSync(file, "utf8");
    return TYPESCRIPT ? parseTypeScriptRecord(text).metadata.backend : parseTest262Record(text).header.backend;
  } catch (error) { cannotMeasure(`${file}: ${error.message}`); }
}

/** The record's commit, from its header, or null for one written before records named it. */
function recordedCommitOf(file) {
  const text = readFileSync(file, "utf8");
  return TYPESCRIPT ? parseTypeScriptRecord(text).metadata.commit : parseTest262Record(text).header.commit;
}

const unmeasuredPaths = new Set([...heldByPath.keys(), ...undelivered]);
let typeScriptObserved = null;
let typeScriptIncomplete = false;
if (TYPESCRIPT) {
  typeScriptObserved=observeTypeScriptCases(cases.filter(c=>!unmeasuredPaths.has(c.record.path)),rows,unmeasuredPending,error=>{
    typeScriptIncomplete = true;
    if(error instanceof TypeScriptUnmeasuredCase) {
      evidence.failures.push({kind:"typescript-unmeasured",subject:error.path,reason:error.detail});
      console.log(`  INSTRUMENT FAILURE: ${error.message}`);
    } else recordRunError(evidence,under,error);
  });
}

const mayRecord = !poolInterrupted && !typeScriptIncomplete && holds.length === 0;
if (recordFile && mayRecord && TYPESCRIPT) {
  const record = {
    metadata: { version: TYPESCRIPT_RECORD_VERSION, backend: BACKEND, commit: provenanceOf(NTS)?.sha,
      compiler: FINGERPRINT, harness: HARNESS_HASH, under },
    cases: typeScriptObserved,
  };
  try {
    writeFileSync(recordFile,fullTypeScriptRecord(record,records.map(one=>one.path)));
  } catch (error) { cannotMeasure(`${recordFile}: not recorded: ${error.message}`); }
} else if (recordFile && mayRecord) {
  writeFileSync(recordFile, serializeTest262Record(
    { under, compiler: FINGERPRINT, commit: recordCommit(), backend: BACKEND, harness: HARNESS_HASH, machine: describeMachine(machineAtStart), jobs },
    ranRows.map((c) => ({ path: c.record.path, outcome: c.outcome, detail: c.detail })),
  ));
}
let comparison = null;
// What fails a comparison: REGRESSED, CHANGED and, for test262's partial
// records, a recorded case missing. A TypeScript case with no row is pending;
// FIXED, REFUSES NOW and LOUD NOW are improvements, and REFUSES DIFFERENTLY a
// refusal for other reasons: all pass, and are rewritten. A test262 case that
// runs now and has no row is pending, pass (NEW PASS) or fail (NEW FAIL), and
// a recorded fail that passes is FIXED: all pass, and the full check records
// them. An UNSTABLE case, whose repeats disagreed, is held to nothing.
const COMPARISON_FAILURES = TYPESCRIPT ? ["REGRESSED", "CHANGED"] : ["REGRESSED", "MISSING", "CHANGED"];
// test262's lines for the records, every one of them printed: the full check
// records exactly the cases they name.
const LISTED_WHOLE = TYPESCRIPT ? new Set() : new Set(["NEW PASS", "NEW FAIL", "FIXED"]);
// The rows --record-pending writes: the pending cases' and the accepted changes'.
let recordUpdates = new Map();
if (checkFile && TYPESCRIPT) {
  ({comparison,recordUpdates}=compareTypeScriptRun(checkFile,readFileSync(checkFile,"utf8"),typeScriptObserved,pendingPaths));
} else if (checkFile) {
  ({comparison,recordUpdates}=compareTest262Run(checkFile,readFileSync(checkFile,"utf8"),cases,unmeasuredPaths,!partial||recordedFile!==null));
}

if(comparison)evidence.failures.push(...comparisonFailures(checkFile,comparison,COMPARISON_FAILURES));

// --- the report ----------------------------------------------------------------

const pct = (n, d) => (d === 0 ? "n/a" : `${((100 * n) / d).toFixed(2)}%`);
const pin = execFileSync("git",gitArguments( ["-C", SUITE, "rev-parse", "HEAD"]), { encoding: "utf8" }).trim();
const out = [];
const say = (line = "") => out.push(line);

say(`  pin ${pin}`);
say(`  compiler ${NTS} (sha256:${FINGERPRINT}), harness sha256:${HARNESS_HASH}`);
const machineAtEnd = machineState();
say(`  machine at start: ${describeMachine(machineAtStart)}; ${jobs} worker(s)`);
say(`  machine at end:   ${describeMachine(machineAtEnd)}`);
// **Paging during the run, not swap occupied.** The first version flagged "more
// than half of swap in use", and on this box that is always true: two idle VMs
// sit paged out, 17 of 19 GB, while `vmstat` shows zero pages moving. That is a
// correct measurement of the wrong quantity. What degrades a run is swap
// *traffic* while it runs -- a worker waiting on a page-in times out, and the
// memory cap fires -- so the rate is `pswpin + pswpout` over the run, from
// /proc/vmstat. The threshold, 256 pages/s (1 MB/s at 4 KB) averaged over the
// whole run, is a judgement, printed beside the number it judges.
//
// **The threshold is a proxy, and the question has a direct test.** What it
// guards against is an *outcome* moved by the load -- a timeout, a cap -- and
// two runs of one compiler and harness under different loads either agree case
// for case or they do not. On 2026-09-28 two runs at 502 and 2,458 pages/s
// (a VM paging back in, 11.6 GB free throughout) agreed on all 30,179 rows. So
// the warning names the control, rather than leaving a busy box unrecordable.
const seconds = Math.max(1, (hostObservations().now() - machineStarted) / 1000);
const pagingRate = (machineAtEnd.pages_swapped - machineAtStart.pages_swapped) / seconds;
say(`  lowest available memory seen during the run: ${lowestAvailableGb} GB`);
say(`  paging during the run: ${pagingRate.toFixed(1)} pages/s swapped in or out, over ${Math.round(seconds)} s`);
const degraded = pagingRate > 256 || Math.min(machineAtStart.available_gb, machineAtEnd.available_gb, lowestAvailableGb) < 4;
if (degraded) {
  say("  DEGRADED MACHINE: over 256 pages/s of swap traffic, or under 4 GB available at one end of the run --");
  say("  do not move a floor or re-derive the evidence set from this run, unless a second run's --rows agree");
  say("  with its rows case for case: node tooling/census/rows.ts --diff <first> <second> -- 0 moved");
}
say(`  runtime objects: ${objectTally.hit} cached, ${objectTally.miss} compiled (${OBJECT_CACHE})`);
say(`  self-checks: control ${checks.control}, sabotage ${checks.sabotage}, refused ${checks.refused}, async ${checks.async}`);
say(
  `  ${under}: ${records.length} case(s) in the selection` +
    `; ${toAttempt.length} attempted, ${rows.size} came back, ${jobs} worker(s)`,
);
say();
say(`  outcome        cases   of ${population.length}`);
for (const o of OUTCOMES) say(`  ${o.padEnd(12)} ${String(tally[o]).padStart(7)}   ${pct(tally[o], population.length).padStart(7)}`);
say(`  ${"sum".padEnd(12)} ${String(summed).padStart(7)}`);
say();
// The TypeScript suite's index from concept to case: each `features:` tag
// with how its cases came out, on this backend. A case carries several tags,
// so the rows overlap and do not sum to the population.
if (TYPESCRIPT) {
  const byFeature = new Map();
  for (const c of cases) {
    for (const feature of c.record.features ?? []) {
      const counts = byFeature.get(feature) ?? Object.fromEntries(OUTCOMES.map((o) => [o, 0]));
      counts[c.outcome] += 1;
      byFeature.set(feature, counts);
    }
  }
  say(`  by feature                       ${OUTCOMES.map((o) => o.padStart(10)).join(" ")}`);
  for (const [feature, counts] of [...byFeature].sort(([a], [b]) => a.localeCompare(b))) {
    say(`    ${feature.padEnd(30)} ${OUTCOMES.map((o) => String(counts[o]).padStart(10)).join(" ")}`);
  }
  say();
}
if (partial) {
  // A headline over the recorded or listed cases is not conformance: the
  // denominator is not the suite. Printed as what it is, and nothing else.
  say(`  ${recordedFile ? "recorded cases" : "listed cases"}: ${tally.pass} of ${population.length} pass -- ` +
    "not a conformance rate; the denominator is not the suite");
if (recordedFile) {
  const at = recordedCommitOf(recordedFile);
  if (!at) say("  record age: unknown -- written before records named their commit; a full run re-records it with one");
  else {
    const since = spawnSync("git",gitArguments( ["rev-list", "--count", `${at}..HEAD`, "--", "compiler", "runtime"]), { cwd: ROOT, encoding: "utf8" });
    const count = since.status === 0 ? since.stdout.trim() : "?";
    say(`  record age: written at ${at.slice(0, 12)}; ${count} commit(s) since touch compiler/ or runtime/ -- a pass any of them gained is not in this record until a full run`);
  }
}
  say(`  pass-count: ${tally.pass}`);
  say(`  negatives-accepted: ${negativesAccepted}`);
} else say(
  `  headline: ${inScopePass} of ${inScope.length} in-scope cases pass (${pct(inScopePass, inScope.length)}), ` +
    `excluding ${excludedCases.length} case(s) under ${exclusions.length} exclusion(s); ` +
    `${tally.pass} of ${population.length} (${pct(tally.pass, population.length)}) with nothing excluded`,
);
say("  `pass` is strict-pass: one strict variant per file, never promoted to a file pass");
say(`  negatives: ${evidenceNote}`);
if (!partial) say(`  negatives accepted (a program that must not parse, compiled): ${negativesAccepted}`);
say(
  `  negatives passing only by an evidence override: ${passedByOverride} ` +
    `(${OVERRIDES.length} override(s) in test262-evidence-overrides.json, ${overrideCodes.size} applied, checker ${CHECKER_PIN})`,
);
for (const a of overrideAudit.filter((x) => x.faults.length > 0)) say(`    OVERRIDE AUDIT FAILURE: ${a.code} -- ${a.faults.join("; ")}`);
say();
say(`  not attempted, by harness cause (${tally.unsupported} case(s)):`);
for (const [cause, n] of count(cases.filter((c) => c.outcome === "unsupported"), unattemptedCause).slice(0, sites)) {
  say(`    ${String(n).padStart(6)}  ${cause}`);
}
say();
say(`  fail -- ran and was wrong (${tally.fail} case(s)), by what was thrown:`);
for (const [cause, n] of count(cases.filter((c) => c.outcome === "fail"), (c) => c.cause)) say(`    ${String(n).padStart(6)}  ${cause}`);
say();
say(`  no verdict (${tally["no-verdict"]} case(s)):`);
for (const [cause, n] of count(cases.filter((c) => c.outcome === "no-verdict"), (c) => c.cause).slice(0, sites)) say(`    ${String(n).padStart(6)}  ${cause}`);
// **A compiler that stopped is a defect to reproduce**, and its case's scratch
// goes when the run ends: what it printed as it stopped is kept here, in the
// run's log. On 2026-11-09 a landing's only red was test/harness/nans.js
// "crash (emit): exit 101", and nothing said what had panicked.
const stops = cases.filter((c) => c.stopped !== undefined);
if (stops.length > 0) say(`  the compiler stopped on ${stops.length} case(s); what it printed as it stopped:`);
for (const c of stops.slice(0, 50)) {
  say(`    ${c.record.path}`);
  for (const line of c.stopped.split("\n")) say(`      ${line}`);
}
if (stops.length > 50) say(`    ... ${stops.length - 50} more`);
say();
say(`  refused (${refused.length} case(s), ${rankAny.length} distinct root cause(s)), by family of the first root:`);
for (const [f, n] of count(refused, family)) say(`    ${String(n).padStart(6)}  ${f}`);
const table = (title, ranking) => {
  say();
  say(`  ${title}`);
  for (const [cause, n] of ranking.slice(0, sites)) say(`    ${String(n).padStart(6)}  ${cause}`);
  if (ranking.length > sites) say(`    ... ${ranking.length - sites} more`);
};
table("refused, ranked by SOLE root -- the most fixing that cause alone could clear (a TS root: lowering has not run):", rankSole);
table("refused, ranked by FIRST root -- where reduction starts:", rankFirst);
table("refused, ranked by ANY root -- reach:", rankAny);
table("names quoted by NTS roots (builtins, members), by cases:", rankNamed);
// The early-error pass's work list: which rule each accepted negative needed.
table(
  "negatives accepted, by the spec section that makes each an early error (esid) -- the rules nts does not yet check:",
  count(cases.filter(acceptedNegative), (c) => c.esid),
);
say();
say(`  exclusions: ${exclusions.length} entr(ies), ${audit.withoutReason.length} without a reason or authority, ` +
  `${audit.naming_nothing.length} naming a path the suite does not have, ${audit.unknownKind.length} of an unknown kind`);
for (const e of exclusionReport) {
  say(`    ${String(e.cases).padStart(6)}  ${e.id} -- ${e.reason} (${e.source})` +
    (e.passing > 0 ? `   FIXED? ${e.passing} passing` : "") + (e.unseen ? "   (no case under this directory declares it)" : ""));
}
for (const id of [...audit.withoutReason, ...audit.naming_nothing, ...audit.unknownKind]) say(`    AUDIT FAILURE: ${id}`);
if (comparison) {
  say();
  for(const line of comparisonLines(checkFile,comparison,LISTED_WHOLE))say(line);
}

const problems = [];
for (const reason of [
  summed !== population.length && `outcomes sum to ${summed}, not the ${population.length} cases selected`,
]) {
  if (!reason) continue;
  problems.push(reason);
  evidence.failures.push({kind:"census-reconciliation",subject:under,reason});
}
if (exclusionFailures.length) problems.push("the exclusion audit failed");
if (overrideAudit.some((a) => a.faults.length > 0)) problems.push("the evidence-override audit failed");
const recordedProblem=comparison&&comparisonProblem(comparison,COMPARISON_FAILURES);
if(recordedProblem)problems.push(recordedProblem);
say();
// The full check's writer: only from a reconciled run, so an improvement a
// red commit caused is never recorded ahead of that commit's revert.
const pendingWrite=recordPendingFile&&pendingRecordWrite(recordPendingFile,problems,!TYPESCRIPT&&degraded,recordUpdates.size,!mayRecord);
if(pendingWrite&&"refusal" in pendingWrite)say(pendingWrite.refusal);
else if(pendingWrite?.write) {
  try {
    const text = readFileSync(recordPendingFile, "utf8");
    writeFileSync(recordPendingFile, TYPESCRIPT ? mergeTypeScriptRecord(text, recordUpdates) : mergeTest262Record(text, recordUpdates));
  } catch (error) { cannotMeasure(`${recordPendingFile}: not recorded: ${error.message}`); }
  if (!TYPESCRIPT) for (const [path, row] of recordUpdates) say(`  recorded ${recordPendingFile}: ${path} ${row.outcome}${row.outcome === "fail" ? `: ${row.detail}` : ""}`);
  say(pendingRecordedLine(recordPendingFile,recordUpdates.size));
}
const keepRecord = measuredWriter();
if (keepRecord && checkFile && mayRecord && !undelivered.size &&
    !problems.length && !evidence.failures.length && !evidence.instruments.length && (TYPESCRIPT || !degraded)) {
  if (!TYPESCRIPT && recordUpdates.size) {
    // Two fresh observations confirm just the updates before they leave the
    // gate. A held recheck or a differing outcome leaves the old row in place.
    const counted = passedByOverride;
    for (let repeat = 0; repeat < 2 && recordUpdates.size && !poolInterrupted; repeat++) {
      const confirmed = await runAll([...recordUpdates.keys()], true);
      for (const { record: { path, negative } } of cases) {
        const expected = recordUpdates.get(path);
        if (!expected) continue;
        const row = confirmed.get(path);
        const judged = row && !row.hold && !row.timeoutDiagnostic && (negative ? judgeNegative(row, negative) : classify(row));
        if (judged && judged.outcome === expected.outcome &&
            (judged.outcome !== "fail" || judged.detail === expected.detail)) continue;
        say(`  unstable, record held: ${path}`);
        recordUpdates.delete(path);
      }
    }
    passedByOverride = counted;
  }
  const text = readFileSync(checkFile, "utf8");
  if (!poolInterrupted && !evidence.failures.length && !evidence.instruments.length) {
    const record = relative(ROOT, resolve(ROOT, checkFile));
    if (recordUpdates.size) keepRecord(record, TYPESCRIPT ? mergeTypeScriptRecord(text, recordUpdates) : mergeTest262Record(text, recordUpdates));
    keepRecord.complete(record);
  }
}
console.log(out.join("\n"));

if (jsonFile && !poolInterrupted && !typeScriptIncomplete) {
  writeFileSync(jsonFile, JSON.stringify({
    ...(TYPESCRIPT ? typeScriptReport(SOURCE_ORACLE,typeScriptObserved) : {}),
    pin, compiler: NTS, fingerprint: FINGERPRINT, under, machine: { start: machineAtStart, end: machineAtEnd, jobs }, selected: records.length, population: population.length,
    attempted: toAttempt.length, checks, tally, inScope: inScope.length, inScopePass, excluded: excludedCases.length,
    rankSole, rankFirst, rankAny, rankNamed, exclusions: exclusionReport, comparison, problems, holds, timeouts,
    // **The judged outcome of every case**, which a row alone does not carry:
    // a negative's pass is decided by `judgeNegative`, not by its bucket (a
    // runtime negative passes by *throwing*, a parse negative by being
    // *refused*). A tool comparing two runs reads this rather than re-deriving
    // a pass from buckets -- rerun.ts once called such a FIX "WORSE".
    outcomes: Object.fromEntries(cases.filter((c) => c.outcome).map((c) => [c.record.path, { outcome: c.outcome, cause: c.cause ?? null }])),
  }, null, 2));
}
if (reportFile && !poolInterrupted) {
  writeCensusReport(reportFile, {
    version: CENSUS_REPORT_VERSION, under, backend: BACKEND, pin, compiler: FINGERPRINT, commit: recordCommit(), harness: HARNESS_HASH, degraded,
    selected: records.length, cases: population.length, attempted: toAttempt.length,
    outcomes: Object.fromEntries(CENSUS_OUTCOMES.map((o) => [o, tally[o]])),
    inScope: { cases: inScope.length, pass: inScopePass }, excluded: excludedCases.length, negativesAccepted,
    notAttempted: Object.fromEntries(count(cases.filter((c) => c.outcome === "unsupported"), unattemptedCause)),
    refused: Object.fromEntries(count(refused, family)),
  });
}
finishCensus(typeScriptIncomplete ? 2 : undefined,undefined,!poolInterrupted&&!typeScriptIncomplete&&undelivered.size===0);
} catch(error) {
  if(isCommandExit(error))throw error;
  recordRunError(evidence,"census",error);
  finishCensus(undefined,error);
}
});

/** The run's reconciliation and its exit status are read here, from the
 * one evidence: a run that stopped before it measured every selected case
 * can never print `reconciled` (#1502). */
function finishCensus(unmeasuredStatus?:2,cause?:unknown,measuredAll=false):never {
  // A directory hands its observations to the step owner. Standalone routes
  // own their terminal receipt themselves.
  if(stepEvidenceFile)durableRecord(stepEvidenceFile,evidence);
  console.log(censusReconciliation(evidence,measuredAll).join("\n"));
  const terminal=stepEvidenceFile ? reconcileRun(evidence) : publishRun(evidence,environment(),cause);
  if(terminal.reason)console.log(terminal.reason);
  exitCommand(unmeasuredStatus??terminal.status);
}
