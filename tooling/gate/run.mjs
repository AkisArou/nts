#!/usr/bin/env node
import {gitArguments} from "./git-arguments/main.ts";
import {CheckStream} from './check-stream.ts';
import {liveTreeRunLock,treeRunLockPath} from './tree-run-lock.ts';
import {exitCommand,isCommandExit,registerCommandCloser,reportCommandFailure,runAsCommand} from '../differential/command-entry/main.ts';
import {FAIL_FAST_STOP} from './fail-fast.ts';
// The gate's runner: every requested step of tooling/gate/all.sh, at once where
// they can be, under one CPU, memory and frontend budget, with a verdict per
// step and a summary that is printed however the run ends.
// summary.json.case_costs records per-check phases and token waits; raw events
// live under this run's costs/ directory. Missing metrics never alter verdicts.
//
//   tooling/gate/all.sh                       (hands over to this file)
//   NTS_GATE_STEPS="clippy rc" tooling/gate/all.sh
//
// **Why it exists.** all.sh ran its steps through `step()`, which exited on the
// first failure: every later step, the concurrent group and `interop` never ran,
// and nothing said so. A log that ended at `FAILED: definitions` was read as
// "only definitions failed" on 2026-10-06, and `rc`, `llvm-rc` and fourteen
// other steps that had never run on that commit went red on main the next run.
// A misspelt step name was reported only after every other step had passed. A
// step that could not run (no checkout, no SDK) returned 0 and read as passed.
// And the box sat mostly idle: the steps before the group ran one after another
// although they share nothing but the binary.
//
// **What it guarantees.**
//
//   - Every requested name is checked against `all.sh --list` before anything
//     runs, and a name this file has no row for (or a row all.sh has no step
//     for) is an error, so the two lists cannot drift apart silently.
//   - Every requested step ends as exactly one of
//       PASS     it ran and exited 0
//       INSTRUMENT  the measuring command failed; no program verdict
//       FAIL     it ran and exited non-zero (other than 77)
//       SKIPPED  it exited 77: it could not run here (its last line says why)
//       NOT RUN  it never started: a step it needs failed, the run was
//                interrupted, or NTS_GATE_FAIL_FAST stopped it; a row the
//                run's stop ended says `stopped: true` (fail-fast.ts)
//   - A failing step never stops an unrelated one. Only a step that *needs*
//     another (every step that drives `nts` needs `build`, when `build` is
//     requested) is NOT RUN when that one fails.
//   - The summary is printed and `summary.json`/`summary.tsv` written on every
//     exit: green, red, Ctrl-C, SIGTERM, or this file throwing.
//   - `green` when every requested step PASSed or had an accepted SKIPPED
//     verdict. The summary keeps accepted skips visible, with their reason.
//
// **Scheduling.** Each step has a row below: the slots (workers) it can use,
// whether it starts frontends, and what it needs or must follow. The budget is
// a pool of NTS_GATE_SLOTS tokens (see "Tokens"). Most steps are *elastic*:
// started with their whole pool of workers, each of which takes a token
// around the process it runs, so a step's share of the machine follows its
// work while it runs. The rest -- cargo, nts-suite, the test binaries,
// parallel inside one process -- hold a fixed grant of slots from start to
// end. Steps start longest first: their CPU seconds over the slots they can
// use (`workEstimate`); short fixed steps ride beside the budget so the first
// verdicts arrive in the first minutes. Each step starts in the machine's line
// (live-admission.ts), and the run tells the line what its running steps are
// still expected to take (see "Memory").
//
// Environment:
//   NTS_GATE_STEPS        steps to run, space separated (default: all)
//   NTS_GATE_SLOTS        CPU slots for the run (default: NTS_JOBS, else 3/4 of
//                         the cores)
//   NTS_GATE_FRONTENDS    concurrent frontend-using workers (default CPU slots)
//   NTS_GATE_FAIL_FAST=1  stop at the first FAIL (a landing sets it; the full run never)
//   NTS_GATE_ACCEPT_SKIP  step names whose SKIPPED does not make the run red
//   NTS_GATE_RUN_DIR      where logs and the summary go
//                         (outside the source tree; default
//                          ~/.cache/nts-gate/runs/<time>-<pid>)
//   NTS_GATE_TIME_STRICT=1  a step much slower than its baseline is a FAIL
//   NTS_GATE_RECORD_TIMES=1 write this run's times to tooling/gate/times.tsv
//   NTS_GATE_STEP_CEILING_S the most any step may run (the landing check's
//                         ceiling; see step-bound.ts)
//   NTS_MEMORY_PRIORITY   the run's place in the machine's memory queue
//                         (ranks.ts; default agent), given
//                         by the launcher's code: a shell's is discarded
//   NTS_MACHINE_JOB       the started job the run runs inside (a landing's,
//                         an admit.ts job's, an outer gate step's): the run
//                         registers nothing of its own, and the job counts it
//
// Set by this file for each step (a step reads them; nobody sets them by hand):
//   NTS_GATE_JOBS         the workers it may run
//   NTS_GATE_TOKENS       127.0.0.1:<port> of the token pool (elastic steps)
//   NTS_GATE_TOKEN_HELD=1 a fixed step: its tools must not ask for tokens
//   NTS_GATE_STEP         the step's name, sent with each token request
//   NTS_MACHINE_JOB       the run's started job: a tool in the step that is
//                         admitted runs inside it and waits for nothing
//   NTS_GATE_STEP_MEMORY_BYTES what its tools size their workers by: the step's
//                         runaway bound, never below one census worker's own
//                         cap
//   NTS_GATE_STEP_FORECAST_BYTES the peak the line admitted the step with: the
//                         tree's own, else the machine's largest (unset when
//                         no history measured the step)
//   NTS_GATE_COSTS_DIR    the run's history and cost files (<target>/gate-costs,
//                         unless the launcher's code owns another, as a test does)

import {gateBinaryPinRoot, gateBinarySources, NATIVE_COUNTS_STEP, PREPARED_COMPILER,
  pinBinaries as leaseBinaries, verifyPreparedCompiler} from "./binary-pins.ts";
import {RunDiagnostics} from "./run-diagnostics.ts";
import {clippyTarget} from "./build-targets.ts";
import {CgroupDeparted,HostObservationError,sampleCgroup} from "./host-observations.ts";
import {ToolingInstrumentError, completedStep, failedParentCapture, readStepInstrument} from "./step-result.ts";
import {acceptsLegacyNativeCountsSkip} from "./verdict-policy.ts";
import {GateScopes, ancestorOoms, killCause} from "./scopes/step-scope.ts";
import {ownUserManagerPeer} from "./user-manager.ts";
import {admitLive,attachNested,gateRunEntry,gateRunWaiting,gib,JOB_ENV,leaveStarted,lineDir,newJobId,parentClaim,processIdentity,publishRunGrowth,recordRunPeak,RunPeakSampler,STARTED_VERSION,writeStarted} from "./live-admission.ts";
import {historyKey,narrowedSteps,rustTestSelection,wholeSteps} from "./narrowed-steps.ts";
import {stepsGrowth, historyFile, inheritedStepWork, machinePeaks, orderStepStarts, readCostHistory, readPreviousStepCpu, runawayBound as runawayLimit, rustTestAdmissionPeak, rustTestForecast, shareHistory, nextPeakSample, tokenPeakObservation, stepCpu, stepForecast, usableWidth, writeCostHistory} from "./step-scheduling.ts";
import {readRustTestObservations,RUST_TEST_PEAK_MEASURE} from './rust-test-measurement.ts';
import {cargoRuntimeTargets} from './cargo-inputs.ts';
import {readWorkspaceTestPin, workspaceTestCompiler, workspaceTestStep} from './test-profile.ts';
import {collectorArguments, toolingNeedsCompiler} from './tooling-discovery.ts';
import {STEP_SUCCESSORS} from "./step-successors.ts";
import {RunLifecycleFeed} from "./run-lifecycle.ts";
import {ProgressBound, STEP_BOUND_FACTOR, progressSummary, stepBound, stepBoundReason, stepBoundWait, stepCpuBound, stepCpuBoundReason} from "./step-bound.ts";
import {DiskCapacity} from "./disk-capacity.ts";
import {TemporaryAdmission} from "./admission.ts";
import {spawn, spawnSync} from "node:child_process";
import {createHash, randomUUID} from "node:crypto";
import {
  appendFileSync, closeSync, existsSync, mkdirSync, openSync, readdirSync,
  readFileSync, renameSync, rmSync, symlinkSync, writeFileSync,
} from "node:fs";
import {homedir} from "node:os";
import {dirname, join, resolve, relative, isAbsolute, sep} from "node:path";
import {fileURLToPath} from "node:url";
import {createTokenPool} from "./token-pool.ts";
import {CaseCosts} from "./case-costs.ts";
import {CaseMemoryBroker} from './case-memory-broker.ts';
import {ownerEmissionCalls} from "./owner-emission-calls.ts";
import {STEP_CPU_MEASURE,parseGnuTime,measuredStepTime,readStepBaseline,currentStepCpu} from './step-time.ts';
import {priorityOf, rankForOom} from "./ranks.ts";
import {observeWorkerStartups, workerCapBytes, WORKER_STARTUP_DIRECTORY} from "../census/worker-memory.ts";

import {defaultSlots, frontendBudget} from "./budget.ts";
import {fixedReservation} from "./reservation.ts";
import {STEPS, stepTableProblem} from "./step-table.mjs";
import {plannedGateSteps,programOracleConsumers} from "./program-oracle-consumers.ts";
import {adoptPreparedRunTemporary,ownRunTemporary} from "./run-temporary-lifetime.ts";
import {closeNodeResolutionSession} from "../differential/oracle-resolution.ts";
import {gateEnvironment,runParentHandoff,sealOracleRun,oracleStepEnvironment,reportEnvironment} from './canonical-environment.ts';
import {assignOwnedValues} from './environment-values.ts';
import {standaloneAcceptedBase} from './accepted-revision-data.ts';
import {ENVIRONMENT_CONTEXT} from '../differential/oracle-seal/main.ts';
import {typeScriptOracleDirectory} from '../census/typescript-oracle-capture.ts';
import {typeScriptOracleHandoff} from '../census/typescript-oracle-results.ts';
import {programOracleHandoff} from '../differential/oracle-results.ts';
import {programOracleDirectory} from '../differential/oracle-result-scope.ts';
import {outsideSource} from './source-containment.ts';
import {prepareGateDoctests} from './doctest-preparation.ts';
import {TreeAuditError,TreeWriteAudit,knownWriteLines,sanctionedOutputs,sharedWriteLines,stepWriteLines,stepWriteReason} from './tree-writes.ts';
import {startTreeWalker} from './tree-walker.ts';

const HARNESS = dirname(fileURLToPath(import.meta.url));
const BUILD = fileURLToPath(new URL('./build.ts',import.meta.url));
const args = process.argv.slice(2);
// The count-only routes run the controller's gate on a locked historical
// checkout. Culprit comparisons also use the controller's count step.
const countMode = args[0] === '--count-seed' || args[0] === '--count-probe' ? args.shift() : undefined;
const countCommand = countMode === '--count-probe' ? args.shift() : undefined;
const countSnapshot = countMode === '--count-probe' ? args.shift() : undefined;
const countCommit = countMode === undefined ? undefined : args.shift() ?? '';
const ROOT = countCommit === undefined ? resolve(HARNESS, "../..") : process.cwd();
const HERE = join(ROOT,'tooling/gate');
process.chdir(ROOT);

// ---------------------------------------------------------------------------
// The step table (step-table.mjs). One row per `step` line in all.sh;
// `checkTable` fails the run if the two disagree in either direction.
// ---------------------------------------------------------------------------
const BY_NAME = new Map(STEPS.map((s) => [s.name, s]));
// The steps whose row needs `program-oracles`: they get the producer's reference.
const PROGRAM_ORACLE_CONSUMERS = programOracleConsumers(STEPS);

// ---------------------------------------------------------------------------
// Environment and budgets.
// ---------------------------------------------------------------------------
let env = process.env;
// The started job the run runs inside (an admit.ts job's, an outer gate
// step's), handed with the slice that job measures: the run keeps both as
// owned values (runParentHandoff), so its step slices nest in that job.
let launcherJob = process.env[JOB_ENV];
const color = (code, text) => `\x1b[${code}m${text}\x1b[0m`;

// ---------------------------------------------------------------------------
// Arguments. `--help` used to start a full run: nothing here read argv, so any
// argument meant "the whole gate". Now a flag this file does not know is an
// error before anything runs, and a bare word is a step name.
// ---------------------------------------------------------------------------
const USAGE = `usage: tooling/gate/all.sh [step ...]        (or: node tooling/gate/run.mjs [step ...])
       tooling/gate/all.sh --help | --steps

Runs the named steps (default: NTS_GATE_STEPS, else every step) at once where
they can be, and prints PASS, FAIL, SKIPPED or NOT RUN for each. Exits 0 only
when every requested step passed.

  --help, -h   this text
  --steps      the step names, one per line, with what each checks
  --tree-only  the steps that read only the tree and take seconds, one per line
  --capabilities  JSON environment capabilities declared by each step

Environment (see the header of tooling/gate/run.mjs for the rest):
  NTS_GATE_STEPS        steps to run, space separated (not with step arguments)
  NTS_GATE_SLOTS        CPU slots for the run (default: NTS_JOBS, else 3/4 of the cores)
  NTS_GATE_FAIL_FAST=1  stop at the first FAIL
  NTS_GATE_ACCEPT_SKIP  step names whose SKIPPED does not make the run red
  NTS_GATE_TIME_STRICT=1  a step much slower than its baseline is a FAIL
  NTS_BIN, NTS_SUITE_BIN, NTS_CHECKERS, CARGO_TARGET_DIR   what is gated
`;
/** @type {string[]} */
const argSteps = [];
for (const a of args) {
  if (a === "--help" || a === "-h") {
    process.stdout.write(USAGE);
    exitCommand(0);
  } else if (a === "--steps") {
    for (const s of STEPS) process.stdout.write(`${s.name.padEnd(24)} ${s.doc ?? ""}\n`);
    exitCommand(0);
  } else if (a === "--capabilities") {
    process.stdout.write(JSON.stringify(Object.fromEntries(STEPS.map(s => [s.name, s.capabilities ?? []]))) + "\n");
    exitCommand(0);
  } else if (a === "--tree-only") {
    for (const s of STEPS.filter((s) => s.treeOnly)) process.stdout.write(`${s.name}\n`);
    exitCommand(0);
  } else if (a.startsWith("-")) {
    process.stderr.write(`run.mjs: unknown option ${a}; nothing ran\n\n${USAGE}`);
    exitCommand(2);
  } else {
    argSteps.push(a);
  }
}
if (argSteps.length && (env.NTS_GATE_STEPS ?? "").trim() !== "") {
  process.stderr.write(
    `run.mjs: steps given both as arguments (${argSteps.join(" ")}) and in NTS_GATE_STEPS; nothing ran\n` +
      (argSteps.some((a) => /^[0-9a-f]{7,40}$/.test(a))
        ? "  an argument looks like a commit: a pinned.sh from before 2026-10-07 passed its commit on to all.sh;\n" +
          "  update the checkout that pinned.sh runs from (`git pull`), or drop the argument\n"
        : ""),
  );
  exitCommand(2);
}
const target = resolve(env.CARGO_TARGET_DIR ?? join(ROOT, "target"));
const stamp = new Date().toISOString().replace(/[-:]/g, "").replace(/\..*/, "");
const RUN_DIR = resolve(env.NTS_GATE_RUN_DIR ?? join(homedir(), ".cache/nts-gate/runs", `${stamp}-${process.pid}`));
try {outsideSource(ROOT,RUN_DIR,"NTS_GATE_RUN_DIR");}
catch(error){if(isCommandExit(error))throw error;usage(error instanceof Error?error.message:String(error));}
const standalone = !env[ENVIRONMENT_CONTEXT];
// The launcher's job and its slice are owned values of the run. A job
// without its slice is refused before anything runs, as a tooling-setup
// instrument the command entry publishes (runParentHandoff).
let parentHandoff = runParentHandoff(env);
if (launcherJob !== undefined) {
  const claim = parentClaim(lineDir(env), launcherJob);
  if (!claim.job) {
    process.stderr.write(`memory: gate run ${RUN_DIR}: ${claim.reason}; waiting in its own line\n`);
    env = { ...env };
    delete env[JOB_ENV];
    delete env.NTS_TOOLING_SLICE;
    launcherJob = undefined;
    parentHandoff = {};
  }
}
let normalized = gateEnvironment(argSteps.length && standalone ? {...env,NTS_GATE_STEPS:argSteps.join(" ")} : env, { run: RUN_DIR, standalone, oracleAdmissionContext: "gate", oracleRoot: ROOT, owned: parentHandoff });
env = normalized.env;
// In-process provisioning resolves tools through the run's canonical PATH too.
if (env.PATH === undefined) delete process.env.PATH;
else process.env.PATH = env.PATH;
reportEnvironment(normalized.report);
/** @type {string} */
let ntsBin;
/** @type {string} */
let suiteBin;
/** @type {string|undefined} */
let testCompiler;
let toolingCompiler = false;
const host = normalized.observations;
// The temporary disk waits recorded now (admission.ts): a step whose own
// slice holds one spends no execution time on it (stepBoundWait). Unreadable
// waits name nothing and excuse nothing; the failure is said once.
/** @type {DiskCapacity | undefined} */
let diskCapacity;
/** @type {string | undefined} */
let diskWaitFailure;
/** @returns {import("./disk-capacity.ts").TemporaryDiskWait[]} */
const diskWaitsNow = () => {
  try { diskCapacity ??= new DiskCapacity({ env, host }); const waits = diskCapacity.diskWaits(); diskWaitFailure = undefined; return waits; }
  catch (error) {
    if (isCommandExit(error)) throw error;
    const failure = `step bounds cannot read the disk waits: ${String(error)}`;
    if (failure !== diskWaitFailure) process.stderr.write(failure + "\n");
    diskWaitFailure = failure; return [];
  }
};
const cores = host.machineWidth();
const intEnv = (name, fallback) => {
  const v = env[name];
  if (v === undefined || v === "") return fallback;
  const n = Number(v);
  if (!Number.isFinite(n) || n <= 0) usage(`${name}=${v} is not a positive number`);
  return n;
};
const SLOTS = Math.floor(intEnv("NTS_GATE_SLOTS", intEnv("NTS_JOBS", defaultSlots(cores))));
// The run's place in the machine's line: the launcher's code says (the
// landing check, the full check), and a shell's own value never reaches here
// (canonical-environment.ts).
const PRIORITY = (() => {
  try { return priorityOf(env); }
  catch (error) {if(isCommandExit(error))throw error; usage(error.message); }
})();
// Its steps inherit its OOM score: a machine that runs out kills the lowest
// rank's work first (ranks.ts's OOM_SCORE).
rankForOom(PRIORITY, (line) => process.stderr.write(`run.mjs: ${line}\n`));
const FRONTENDS = (() => {
  try { return frontendBudget(env, SLOTS); }
  catch (error) {if(isCommandExit(error))throw error; usage(error.message); }
})();
const FAIL_FAST = (env.NTS_GATE_FAIL_FAST ?? "") !== "" && env.NTS_GATE_FAIL_FAST !== "0";
const ACCEPT_SKIP = new Set((env.NTS_GATE_ACCEPT_SKIP ?? "").split(/\s+/).filter(Boolean));
/** @param {string} name @param {string} reason */
function skipPolicy(name, reason) {
  if (acceptsLegacyNativeCountsSkip(name, reason, env)) return "legacy count controller";
  if (ACCEPT_SKIP.has(name)) return "NTS_GATE_ACCEPT_SKIP";
  return undefined;
}
const TIME_STRICT = (env.NTS_GATE_TIME_STRICT ?? "") === "1";
const RECORD_TIMES = (env.NTS_GATE_RECORD_TIMES ?? "") === "1";
// The landing check's ceiling on every step's bound (step-bound.ts); unset in the full check.
const STEP_CEILING = intEnv("NTS_GATE_STEP_CEILING_S", undefined);
const TIMES_FILE = join(HARNESS, "times.tsv");

/** @param {string} message @returns {never} */
function usage(message) {
  process.stderr.write(`${color(31, "FAILED")}: ${message}\n`);
  exitCommand(2);
}

// ---------------------------------------------------------------------------
// The table against all.sh, and the request against the table, before any
// work: a name that matches nothing used to select nothing and print `green`.
// ---------------------------------------------------------------------------
function checkTable() {
  let names;
  if (countMode === '--count-probe') {
    // This runner launches the controller's count command directly.
    if (!BY_NAME.has(NATIVE_COUNTS_STEP)) usage("the controller has no native-counts step");
    names = [NATIVE_COUNTS_STEP];
  } else {
    const listed = spawnSync("sh", [join(HERE, "all.sh"), "--list"], { encoding: "utf8" });
    if (listed.status !== 0) usage(`all.sh --list exited ${listed.status}:\n${listed.stderr}`);
    names = listed.stdout.split("\n").filter(Boolean);
  }
  const inShell = new Set(names);
  const missingRow = countCommit === undefined ? names.filter((n) => !BY_NAME.has(n)) : [];
  const missingStep = (countCommit === undefined ? STEPS.map((s) => s.name) : [NATIVE_COUNTS_STEP]).filter((n) => !inShell.has(n));
  if (missingRow.length || missingStep.length) {
    usage(
      "all.sh and run.mjs disagree about the steps:\n" +
        (missingRow.length ? `  in all.sh, no row in run.mjs: ${missingRow.join(" ")}\n` : "") +
        (missingStep.length ? `  in run.mjs, no step in all.sh: ${missingStep.join(" ")}\n` : "") +
        "  add the row (or the step) so every step is scheduled and reported",
    );
  }
  // A dependency on no step, or steps that wait for one another, which would wait for ever.
  const problem = stepTableProblem(STEPS);
  if (problem) usage(`run.mjs: ${problem}`);
}

function requested() {
  const raw = argSteps.length ? argSteps.join(" ") : env.NTS_GATE_STEPS;
  if (countCommit !== undefined) {
    const seed = countMode === '--count-seed';
    const base = env.NTS_COUNT_BASE;
    if (!/^[0-9a-f]{40}$/.test(countCommit) || raw !== NATIVE_COUNTS_STEP || !base || (base === 'seed') !== seed)
      usage(`${countMode} needs the measured commit and a native-counts ${seed ? 'seed request' : 'comparison base'}`);
    if (!seed && countCommand !== resolve(HARNESS, "../bench/native-counts.ts")) usage('--count-probe requires the pinned controller count command');
    if (!seed && !/^[0-9a-f]{64}$/.test(countSnapshot ?? "")) usage('--count-probe requires the verified snapshot digest');
    return [NATIVE_COUNTS_STEP];
  }
  if (raw === undefined || raw.trim() === "") return STEPS.map((s) => s.name);
  const want = raw.split(/\s+/).filter(Boolean);
  const unknown = want.filter((n) => !BY_NAME.has(n));
  if (unknown.length) {
    usage(
      `${argSteps.length ? "the arguments name" : "NTS_GATE_STEPS names"} no such step: ${unknown.join(" ")}\n` +
        (argSteps.length && unknown.some((a) => /^[0-9a-f]{7,40}$/.test(a))
          ? "  that looks like a commit: a pinned.sh from before 2026-10-07 passed its commit on to all.sh; update its checkout\n"
          : "") +
        "  nothing ran; the steps are:\n" + STEPS.map((s) => `    ${s.name}`).join("\n"),
    );
  }
  return plannedGateSteps(STEPS,want);
}

// ---------------------------------------------------------------------------
// Baseline times: what each step cost on a healthy run, in CPU seconds (which
// does not move with the slots a step was given or the load around it, unlike
// wall time). A compiler that got 7x slower made five steps 7x slower and
// nothing noticed for two days; this is what notices.
// ---------------------------------------------------------------------------
function readTimes() {
  return existsSync(TIMES_FILE)?readStepBaseline(readFileSync(TIMES_FILE,'utf8')):new Map();
}
const BASE = readTimes();
const estimate = (name) => BASE.get(name)?.wall ?? 60;
// What each step cost in this target when it last ran (step-scheduling.ts):
// the CPU seconds its checks took when they last passed, separate from the
// committed timing-verdict baseline, and the peaks that size its memory.
const COSTS_DIR = resolve(env.NTS_GATE_COSTS_DIR ?? join(target, "gate-costs"));
const HISTORY_FILE = historyFile({NTS_GATE_COSTS_DIR:COSTS_DIR},ROOT);
// The steps this run narrowed, whose peaks are kept and forecast under their own key.
const NARROWED = narrowedSteps(env);
const HISTORY = readCostHistory(HISTORY_FILE);
if (HISTORY.invalidHistory) usage(HISTORY.invalidHistory);
const CPU_HISTORY = new Map([...readPreviousStepCpu(join(dirname(RUN_DIR), "latest", "summary.json")), ...stepCpu(HISTORY)]);
const INHERITED_WORK = inheritedStepWork(CPU_HISTORY, (name) => currentStepCpu(BASE.get(name)), STEP_SUCCESSORS);

// ---------------------------------------------------------------------------
// Identities, so a summary says which binary and which tree it is about.
// ---------------------------------------------------------------------------
function sha256(path) {
  try {
    return createHash("sha256").update(readFileSync(path)).digest("hex");
  } catch(__ntsCommandExit) {if(isCommandExit(__ntsCommandExit))throw __ntsCommandExit;
    return null;
  }
}
function git(...args) {
  const r = spawnSync("git",gitArguments( args), { encoding: "utf8" });
  return r.status === 0 ? r.stdout.trim() : null;
}

// ---------------------------------------------------------------------------
// State.
// ---------------------------------------------------------------------------
const startedAt = Date.now();
const results = new Map(); // name -> { verdict, reason, ... }
const running = new Map(); // name -> { child, slots, started, rider, elastic }
/** @type {string|null} */
let interrupted = null;
/** @type {string|undefined} */
let failFastStep;
let stopping = false;
const startupAbort = new AbortController();
const managerCleanup = new AbortController();
/** @type {ToolingInstrumentError|undefined} */
let fenceFailure;
let preparing = true; // the run's scopes, its memory and its capture, before any step
/** @type {GateScopes|undefined} */
let scopes;
/** @type {{state:"complete"}|{state:"error",reason:string}} */
let scopeCleanup = { state: "complete" };
let summaryWritten = false;
/** @type {()=>void} */
let finishRun;
/** @type {ReturnType<typeof ownRunTemporary> | undefined} */
let temporaryLifetime;
/** @type {import("./run-temporary-lifetime.ts").TemporaryDisposition | undefined} */
let temporaryDisposition;
let terminalOracleSetup;
/** @type {ReturnType<typeof ownerCalls> | undefined} */
let terminalOwnerCalls;
/** @type {import("../differential/oracle-runtime.ts").NodeResolutionSession | undefined} */
let resolutionSession;
/** @type {Promise<void> | undefined} */
let resolutionClosed;
/** @type {()=>void} */
let finishStartup;
const runClosed=new Promise(resolve=>{finishRun=()=>resolve(undefined);});
const startupClosed=new Promise(resolve=>{finishStartup=()=>resolve(undefined);});
let releaseTreeLock=()=>{};
/** @type {CaseCosts | null} */
let caseCosts = null;
/** @type {CheckStream|undefined} */
let checkStream;
let typeScriptOracleReference;
let programOracleReference;
/** @typedef {{path:string,sha256:string|null}} ExecutableIdentity */
/** @typedef {ExecutableIdentity & {pinned?:string,pin_lock?:import('./binary-pins.ts').PinTiming,
 * bundle?:{sha256:string,members:Record<string,string>}}} CompilerIdentity */
/** @type {{commit?:string|null,dirty?:number|null,node?:string,nts?:CompilerIdentity,nts_suite?:ExecutableIdentity,
 * count_seed?:{commit:string,harness:string,build_recipe_sha256:string},
 * count_probe?:{commit:string,harness:string,build_recipe_sha256:string}}} */
const identities = {};
/** @type {string[]} */
let plan = [];
/** @type {string[] | undefined} */
let rustTests;

/** @param {{name:string}} step */
function stepCompiler(step) {
  if (testCompiler && workspaceTestStep(step.name)) return undefined;
  return pinned.nts ?? ntsBin;
}

/** @param {string | undefined} startupDirectory */
function stepEnv(step, slots, scope, startupDirectory) {
  // The step runs inside the run's slice and the run's started job: a tool in
  // it that is admitted runs inside the run instead of waiting in the line again.
  const owned={NTS_TOOLING_SLICE:scope.slice,[JOB_ENV]:runJob?.id??launcherJob,[WORKER_STARTUP_DIRECTORY]:startupDirectory};
  if(['typescript-c','typescript-llvm','typescript-jvm'].includes(step.name)){
    // Only the successful prerequisite's run-owned root may issue this
    // handoff. A caller's shell variable is never a reference authority.
    if(results.get('typescript-oracles')?.verdict!=='PASS'||!typeScriptOracleReference)throw new ToolingInstrumentError('tooling-setup','TypeScript oracle reference prerequisite did not pass');
    owned.NTS_TYPESCRIPT_ORACLE=JSON.stringify(typeScriptOracleReference);
  }
  if(PROGRAM_ORACLE_CONSUMERS.includes(step.name)){
    if(results.get('program-oracles')?.verdict!=='PASS'||!programOracleReference)throw new ToolingInstrumentError('tooling-setup','program oracle reference prerequisite did not pass');
    owned.NTS_PROGRAM_ORACLE=JSON.stringify(programOracleReference);
  }
  const e = gateEnvironment(env, { run: RUN_DIR, owned }).env;
  const before={...e};
  // NTS_JOBS sets the run's budget here; inside a step all.sh would read it as
  // "every knob at once" and undo the slot split.
  delete e.NTS_JOBS;
  delete e.NTS_GATE_STEPS;
  const compiler = stepCompiler(step);
  if (compiler === undefined) delete e.NTS_BIN;
  else e.NTS_BIN = compiler;
  e.NTS_SUITE_BIN = pinned.suite ?? suiteBin;
  e.NTS_CHECKERS = "1";
  e.CARGO_TARGET_DIR = target;
  if(plan.includes('doctests'))e.NTS_DOCTEST_PREPARATION=env.NTS_DOCTEST_PREPARATION??join(RUN_DIR,'doctest-build.json');
  if(step.name==='build'){
    // Compilation belongs to admitted preparation, before step scopes.
    e.NTS_BUILD_DOCTESTS='0';
  }
  // clippy checks the same tree in a profile nothing else builds, so its
  // artefacts live apart and it runs beside the release build and `cargo test`
  // instead of queueing on their lock. What it lints is unchanged.
  if (step.name === "clippy") e.CARGO_TARGET_DIR = stepTarget(step);
  e.NTS_GATE_RUN_DIR = RUN_DIR;
  delete e.NTS_GATE_CASE_COSTS_DIR;
  if (caseCosts?.available) e.NTS_GATE_CASE_COSTS_DIR = caseCosts.root;
  if(checkStream)Object.assign(e,checkStream.environment(step.name,()=>host.cgroupMembers(scope.group)));
  if (caseCosts?.available && ["assembles", "jvm-verifies", "dex", "bench-agree", "examples", "rc", "llvm", "llvm-rc", "jvm"].includes(step.name)) {
    e.NTS_GATE_SHADOW_DIR ??= join(homedir(), ".cache/nts-gate/artifact-shadow/v1");
    e.NTS_GATE_SHADOW_HELPER = join(HERE, "artifact-shadow.ts");
  } else delete e.NTS_GATE_SHADOW_DIR;
  e.NTS_GATE_CASE_BINARY_SHA = identities.nts?.sha256;
  // An elastic step's workers ask for tokens; any other step already holds
  // its slots, so whatever token-aware tool it runs must not ask again.
  delete e.NTS_GATE_TOKENS;
  delete e.NTS_GATE_TOKEN_HELD;
  e.NTS_GATE_STEP = step.name;
  delete e.NTS_GATE_STEP_DISK;
  const temporary = diskAdmissions.get(step.name)?.needs.find(need => need.kind === "temporary");
  if (temporary?.lease) e.NTS_GATE_STEP_DISK = JSON.stringify({ path: temporary.path, id: temporary.lease.id });
  e.NTS_GATE_STEP_ATTEMPT = RUN_DIR;
  e.NTS_GATE_STEP_RESULT = join(RUN_DIR, `${step.name}.instrument.json`);
  // What its tools size their workers by. Separately capped supervisor and
  // worker subtrees share the step's retained accounting root.
  e.NTS_GATE_STEP_MEMORY_BYTES = String(stepBudget(step, slots));
  // The peak it is admitted with, the tree's own or borrowed: a tool that
  // grows within the step stays inside it (rust-input-coverage-pool.ts).
  const admitted = admissionForecast(step, slots).peak;
  if (admitted === undefined) delete e.NTS_GATE_STEP_FORECAST_BYTES;
  else e.NTS_GATE_STEP_FORECAST_BYTES = String(admitted);
  if (step.elastic && tokenAddr) e.NTS_GATE_TOKENS = tokenAddr;
  else e.NTS_GATE_TOKEN_HELD = "1";
  const s = String(slots);
  e.NTS_GATE_JOBS = s;
  e.CARGO_BUILD_JOBS = s;
  e.NTS_SUITE_JOBS = s;
  e.NTS_AGREE_JOBS = s;
  // One lowering of the runtime corpus for two steps: integrity-runtime keeps
  // its `hir --prepared` listings in this run's directory and definitions
  // reads them (both check the binary's sha256; see definitions.ts).
  const shared = join(RUN_DIR, "share", "hir-prepared");
  if (step.name === "integrity-runtime") e.NTS_INTEGRITY_KEEP = shared;
  if (step.name === "definitions" && plan.includes("integrity-runtime")) e.NTS_DEFINITIONS_FROM = shared;
  if (step.name === "compile-time" && plan.includes("integrity-runtime")) e.NTS_COMPILE_TIMES_FROM = shared;
  if (step.name === "addons" && plan.includes("profile")) e.NTS_ADDON_EMITTED = join(ROOT, "target", "gate-profile");
  if (step.name === "c-compiles" && plan.includes("profile")) e.NTS_ADDON_EMITTED = join(ROOT, "target", "gate-profile");
  e.NTS_GATE_COSTS_DIR = COSTS_DIR;
  // The release build's own test262 protocol binary, so the test262 steps do
  // not `cargo run` a debug copy and queue on cargo's lock behind `tests`.
  // Its `select` and `inventory` output is byte-identical to the debug
  // no-default-features build's over all five directories (checked 2026-10-07).
  const protocol = pinned.protocol ?? join(dirname(ntsBin), "nts-test262-protocol");
  if (existsSync(protocol)) e.NTS_TEST262_PROTOCOL = protocol;
  for (const knob of [
    "NTS_INTEGRITY_JOBS", "NTS_DEFINITIONS_JOBS",
    "NTS_ASSEMBLES_JOBS", "NTS_TYPES_CHECK_JOBS", "NTS_JVM_VERIFIES_JOBS",
  ]) e[knob] = s;
  // Bind this owner's changes and revocations after the step is complete.
  assignOwnedValues(e,Object.fromEntries([...new Set([...Object.keys(before),...Object.keys(e)])]
    .filter(name=>e[name]!==before[name]).map(name=>[name,e[name]])));
  // A treeOnly row declares that its step uses no oracle (step-table.mjs).
  return oracleStepEnvironment(e,step.name,!step.treeOnly);
}

/** @type {RunDiagnostics|undefined} */
let diagnostics;
/** The run's step lifecycle, published for the full check's run bound (run-lifecycle.ts). @type {RunLifecycleFeed|undefined} */
let lifecycle;
/** @type {string|undefined} */
let diagnosticsFailure;
/** What the steps wrote inside the checked tree (tree-writes.ts); listed before the first step starts. @type {TreeWriteAudit|undefined} */
let treeAudit;
/** The thread the audit's listings run on (tree-walker.ts). @type {import('./tree-walker.ts').TreeWalker|undefined} */
let treeWalker;
/**
 * Steps that ended and whose listing has not yet come back: their verdict
 * may still turn FAIL, so nothing that needs or follows them starts, and the
 * run does not end, until it has. @type {Set<string>}
 */
const auditPending = new Set();
function finish(name, verdict, reason, extra = {}) {
  results.set(name, { verdict, reason, ...extra });
}

/**
 * Writes the audit holds against `name` fail it, whatever it ended as: the
 * tree is the change under test, read by concurrent steps. A write pinned on
 * it alone, or one it is a possible writer of with the others named, so the
 * landing stops at the first and a culprit search sees a red step.
 * @param {string} name
 */
function failTreeWrites(name) {
  const writes = treeAudit?.takeWrites(name) ?? { sole: [], shared: [] };
  if (!writes.sole.length && !writes.shared.length) return;
  const r = results.get(name) ?? { verdict: "NOT RUN", reason: "never scheduled" };
  if (r.log) { try { appendFileSync(r.log, `\n${stepWriteLines(writes).join("\n")}\n`); } catch (error) { if (isCommandExit(error)) throw error; } }
  const also = r.verdict === "PASS" ? "" : `; it also ended ${r.verdict}${r.reason ? `: ${r.reason}` : ""}`;
  results.set(name, { ...r, verdict: "FAIL", reason: stepWriteReason(name, writes) + also, tree_writes: [...writes.sole, ...writes.shared] });
}

/**
 * An audit that could not list the tree, or a write after the last step
 * drained, proves nothing about the change: the run's passing steps are held
 * by name rather than passed. `tree-audit` is the runner's own instrument
 * kind, as `invalid-instrument` is, never one a step publishes: no policy
 * retries it (step-result.ts), so the landing holds it, and the full check
 * reads every INSTRUMENT row as held.
 */
function holdUnaudited() {
  if (!treeAudit) return;
  const outside = treeAudit.unattributed;
  const reason = treeAudit.failure ? `tree audit: ${treeAudit.failure}`
    : outside.length ? `tree audit: something outside the run wrote the checked tree after the last step drained: ${outside.map(write => write.path).slice(0, 3).join(", ")}${outside.length > 3 ? ` and ${outside.length - 3} more` : ""}` : undefined;
  if (!reason) return;
  // Every planned step has its row by now (writeSummary).
  for (const [name, r] of results) {
    if (r.verdict === "PASS") results.set(name, { ...r, verdict: "INSTRUMENT", reason, instrument: { kind: "tree-audit", verdict: "INSTRUMENT", reason } });
  }
}

function report(name) {
  const r = results.get(name);
  const log = r.log && existsSync(r.log) ? readFileSync(r.log, "utf8") : "";
  let block = `\n${color(1, name)}\n`;
  if (log) block += log.endsWith("\n") ? log : `${log}\n`;
  const how = r.elastic ? `up to ${r.peak_tokens} token${r.peak_tokens === 1 ? "" : "s"}` : `${r.slots} slot${r.slots === 1 ? "" : "s"}`;
  const held = r.memory?.peak_bytes != null ? `, held ${gib(r.memory.peak_bytes)}` : "";
  if (r.wall !== undefined) block += `  ${Math.round(r.wall)}s${r.cpu !== undefined ? ` (cpu ${Math.round(r.cpu)}s, ${how}${held})` : ""}\n`;
  if (r.memory?.killed) block += `  memory: ${r.memory.killed} process(es) of ${name} killed at its runaway bound of ${gib(r.memory.bound_bytes)}\n`;
  if (r.verdict === "FAIL") block += `${color(31, "FAILED")}: ${name}\n`;
  else if (r.verdict === "SKIPPED") block += `${color(33, "SKIPPED")}: ${name} -- ${r.reason}\n`;
  else if (r.verdict === "INSTRUMENT") block += `${color(33, "INSTRUMENT")}: ${name} -- ${r.reason}\n`;
  process.stdout.write(block);
}

// A test can capture its child's setup stderr on success. The recorded builder
// still belongs to exactly one step; publish its cost after that owner exits,
// without attributing the same build to later cached users.
function dependencyCalls(step = undefined, drained = false) {
  const capability = env.NTS_ORACLE_DEPENDENCIES && JSON.parse(env.NTS_ORACLE_DEPENDENCIES);
  const counts = { cold: 0, hits: 0, held: 0, wallMsSum: 0, pnpmSelectionCommands: 0, byNode: {} };
  if (capability?.admission?.kind !== "gate") return counts;
  const ledger = join(capability.admission.temporary.parent, "oracle-dependency-calls.jsonl");
  if (!existsSync(ledger)) return counts;
  const text = readFileSync(ledger, "utf8"), lines = text.split("\n");
  const trailing = lines.pop();
  // Other active steps may still be appending. The final drained read is strict.
  if (drained && trailing) throw new Error("incomplete oracle capture call record: " + ledger);
  for (const line of lines) {
    const row = JSON.parse(line), part = typeof row.directory === "string" ? relative(capability.admission.temporary.path, row.directory) : "..";
    if (row.version !== 1 || (row.step !== null && typeof row.step !== "string") ||
        typeof row.nodeVersion !== "string" || !/^\d+\.\d+\.\d+$/.test(row.nodeVersion) ||
        !["cold", "hit", "held"].includes(row.mode) || !Number.isFinite(row.wallMs) || row.wallMs < 0 || !Number.isSafeInteger(row.pnpmSelectionCommands) || row.pnpmSelectionCommands < 0 ||
        isAbsolute(part) || part === ".." || part.startsWith(".." + sep) || !row.directory.endsWith(sep + "node-" + row.nodeVersion))
      throw new Error("invalid oracle capture call record: " + ledger);
    if (step !== undefined && row.step !== step) continue;
    const key = row.mode === "hit" ? "hits" : row.mode;
    counts[key]++; counts.wallMsSum += row.wallMs; counts.pnpmSelectionCommands += row.pnpmSelectionCommands;
    const node = counts.byNode[row.nodeVersion] ??= { cold: 0, hits: 0, held: 0, wallMsSum: 0, pnpmSelectionCommands: 0 };
    node[key]++; node.wallMsSum += row.wallMs; node.pnpmSelectionCommands += row.pnpmSelectionCommands;
  }
  return counts;
}
function ownerCalls(step = undefined, drained = false) {
  try {
    const capability = env.NTS_ORACLE_DEPENDENCIES && JSON.parse(env.NTS_ORACLE_DEPENDENCIES);
    return ownerEmissionCalls(capability, { step, drained });
  } catch (error) {if(isCommandExit(error))throw error; return { status: "unreadable", reason: error.message }; }
}

function captureCost(name, log) {
  const capability = env.NTS_ORACLE_DEPENDENCIES && JSON.parse(env.NTS_ORACLE_DEPENDENCIES);
  if (capability?.admission?.kind !== "gate") return null;
  const images = [], calls = dependencyCalls(name), owners = ownerCalls(name), lines = [];
  for (const item of existsSync(capability.directory) ? readdirSync(capability.directory, {withFileTypes:true}) : []) {
    if (!item.isDirectory() || !/^node-\d+\.\d+\.\d+$/.test(item.name)) continue;
    const nodeVersion = item.name.slice(5), record = join(capability.directory, item.name, "ready.json");
    if (!existsSync(record)) continue;
    const bytes = readFileSync(record);
    if (capability.seal?.nodeVersion===nodeVersion && sha256(record)!==capability.seal.readySha256) throw new Error("oracle dependency seal changed: "+record);
    const image = JSON.parse(bytes.toString("utf8"));
    if (image.ownerStep !== name) continue;
    if (image.version !== 1 || image.sourceRevision !== capability.sourceRevision || image.lockfileSha256 !== capability.lockfileSha256 ||
        image.inputSet?.identity?.node !== nodeVersion || !Number.isFinite(image.cost?.wallMs) || image.cost.wallMs <= 0 ||
        !Number.isSafeInteger(image.cost?.peakBytes) || image.cost.peakBytes <= 0)
      throw new Error("invalid oracle dependency capture cost: " + record);
    images.push({record,nodeVersion,cost:image.cost});
    lines.push("oracle dependency capture: " + JSON.stringify({context:"gate",nodeVersion,...image.cost}));
  }
  if (!images.length && !calls.cold && !calls.hits && !calls.held) return null;
  lines.push("oracle dependency calls: " + JSON.stringify(calls));
  lines.push("oracle owner emissions: " + JSON.stringify({ status: owners.status, emits: owners.emits, hits: owners.hits, ownerCount: owners.owners?.length, ledger: owners.ledger }));
  let text = readFileSync(log, "utf8");
  for (const line of lines) if (!text.split("\n").includes(line)) {
    appendFileSync(log, (text && !text.endsWith("\n") ? "\n" : "") + line + "\n");
    text += "\n" + line + "\n";
  }
  return {ownerStep:name,images,calls,owners};
}

// ---------------------------------------------------------------------------
// Scheduling.
// ---------------------------------------------------------------------------
// What the running steps hold: slots, frontends and locks -- a fixed step
// its slots, an elastic step its held tokens -- with a step whose start waits
// in the machine's line counted as running.
function used(includeElastic = true) {
  let slots = 0, fe = 0, riding = 0;
  const locks = new Set();
  let elastic = 0;
  for (const [name, r] of [...running, ...(admitting && !running.has(admitting.step.name) ? [[admitting.step.name, admitting]] : [])]) {
    const s = BY_NAME.get(name);
    if (s.lock) locks.add(s.lock);
    if (r.elastic) {
      if (!includeElastic) continue;
      // What it holds right now: a token is one process of its workers.
      const held = tok.held.get(name) ?? 0;
      elastic += 1;
      slots += held;
      if (s.fe) fe += held;
      continue;
    }
    if (r.rider) riding += r.slots;
    else slots += r.slots;
    if (s.fe) fe += r.slots;
  }
  return { slots, fe, locks, riding, elastic };
}

function blockedBy(step) {
  // A dependency that is requested and failed makes this NOT RUN; one that is
  // requested and unfinished makes it wait.
  for (const d of step.needs ?? []) {
    if (!plan.includes(d)) continue;
    const r = results.get(d);
    if (r === undefined || auditPending.has(d)) return { wait: true };
    if (r.verdict !== "PASS") return { notRun: `needs ${d}, which is ${r.verdict}` };
  }
  for (const d of step.after ?? []) {
    if (plan.includes(d) && (!results.has(d) || auditPending.has(d))) return { wait: true };
  }
  if (usesCompiler(step) && plan.includes("build")) {
    const r = results.get("build");
    if (r === undefined || auditPending.has("build")) return { wait: true };
    if (r.verdict !== "PASS") return { notRun: `needs build, which is ${r.verdict}` };
  }
  return null;
}

/** @param {{name:string,nts?:boolean}} step */
function usesCompiler(step) {
  return step.nts === true || step.name === "tooling" && toolingCompiler;
}

function preflight(step) {
  if (!usesCompiler(step)) return null;
  const compiler = stepCompiler(step);
  if (step.name === NATIVE_COUNTS_STEP && !pinned.nts)
    return `native counts held: no compiler pin for ${compiler}`;
  if (compiler === undefined) return "no compiler selected";
  if (!existsSync(compiler)) return `no compiler at ${compiler}`;
  return null;
}

function order(names) {
  // Start the longest uncontended steps first: a step's work over the slots it
  // can use, the same work estimate that weighs its claims on tokens. A
  // fail-fast run (a landing) starts its steps of a minute or so first
  // (`tiny`): clippy, rustfmt and the tree checks give their verdicts in the
  // run's first minute, and one start waits in the machine's line at a time,
  // so behind the long steps' forecasts they waited up to 9 minutes (12-29).
  return orderStepStarts(names, (name) => workEstimate(name) / width(name),
    (name) => FAIL_FAST && tiny(BY_NAME.get(name)));
}
const width = (name) => usableWidth(BY_NAME.get(name) ?? {}, { slots: SLOTS, frontends: FRONTENDS });
// A step that takes a minute or so rides free beside the budget (up to a
// quarter over it), at its minimum slots: the run's first verdicts arrive in
// its first minutes, and the long steps are not cut down to a sliver of the
// budget at t=0 by checks that would have finished almost at once.
const tiny = (step) => estimate(step.name) <= 90 && !BY_NAME.get(step.name).favoured;

// What a step may start with now: `slots` (a rider's are counted apart), or
// none while it waits for them.
function admit(step, u) {
  const free = SLOTS - u.slots;
  const want = Math.min(step.slots, SLOTS);
  const least = Math.min(step.min ?? Math.max(1, Math.ceil(step.slots / 2)), want);
  if (step.lock && u.locks.has(step.lock)) return { slots: 0 };
  if (step.elastic && tokenAddr) {
    // Started with its whole pool of workers; they wait for tokens, so
    // starting it takes no slot. A cap on how many wait at once keeps the
    // idle workers (a shell or node each) to a few hundred megabytes.
    return { slots: u.elastic >= ELASTIC_CAP ? 0 : step.slots };
  }
  if (running.size === 0) return { slots: want, rider: false }; // always make progress
  const feFree = step.fe ? FRONTENDS - u.fe : Infinity;
  if (free >= least && feFree >= least) return { slots: Math.min(want, free, feFree), rider: false };
  // Riders: a step of a minute or so that finds the budget full starts anyway
  // at its minimum, on a quarter of the budget kept for them and counted
  // apart, so the run's first verdicts arrive in its first minutes and a long
  // step waiting for its slots is not squeezed out by them (integrity-runtime
  // waited 814 s behind riders counted in the budget).
  if (tiny(step)) {
    const ride = Math.max(1, Math.min(step.min ?? 1, want));
    if (u.riding + ride <= Math.max(1, Math.ceil(SLOTS * 0.25))) return { slots: ride, rider: true };
  }
  return { slots: 0 };
}

// ---------------------------------------------------------------------------
// Tokens.
//
// **The budget is a pool of SLOTS tokens, one per running process of work.**
// A fixed step (cargo, nts-suite, the test binaries: parallel inside one
// process) holds the slots it was started with until it ends. An elastic
// step's workers each take a token around the process they run -- token.sh in
// shell loops, tokens.mjs in node pools -- and give it back when it exits. So
// a step's share follows its work: `profile` ran its whole life on the two
// slots it was granted at second 125 while slots freed elsewhere stood idle,
// and a fixed grant cannot see that.
//
// A token is a TCP connection to this process: the client sends one line,
// `want <step> <pid>`, gets `go` when granted, and holds the token until the
// connection closes -- which the kernel does however the holder ends, so a
// token cannot leak. Waiting costs nothing: a worker blocks on a read.
//
// Who gets a freed token: the step with the most estimated work left per token
// it holds (`workEstimate` minus the token-seconds it has used), plus
// the seconds its oldest worker has waited, so a short step is never starved
// by a long one; the favoured step's claim counts double. A step's requests
// are granted oldest first. Tokens are kept back for the first fixed step
// that waits (`withhold`). A token holds no memory: its case runs under its
// worker scope's own kernel cap (case-memory-broker.ts).
// ---------------------------------------------------------------------------
const ELASTIC_CAP = Math.max(6, Math.ceil(SLOTS * 0.75));
let withhold = 0;

// A step's work in CPU seconds: its own last passing run, else its share of a
// predecessor's (step-successors.ts), else the committed baseline.
function workEstimate(name) {
  if(name==='tests'&&rustTests){
    const forecast=rustTestForecast(HISTORY,rustTests,width(name));
    if(!forecast.missing.length)return forecast.cpu;
    return Math.max(forecast.cpu,currentStepCpu(BASE.get(name))||estimate(name)*width(name));
  }
  const own = CPU_HISTORY.get(name) ?? INHERITED_WORK.get(name) ?? currentStepCpu(BASE.get(name));
  if (typeof own === "number" && own > 0) return own;
  return estimate(name) * width(name);
}

// How long a step may run before it is stopped and held (step-bound.ts): its
// row's stated bound, else three times its work and the run's over their slots,
// and never above a landing check's ceiling.
function boundOf(step) {
  return stepBound(step, workEstimate(step.name), width(step.name), { cost: plan.reduce((sum, name) => sum + workEstimate(name), 0), slots: SLOTS }, STEP_CEILING);
}

const caseMemory=new CaseMemoryBroker({root:ROOT,host,managerCleanup:managerCleanup.signal,
  boundary:name=>{
    const owned=running.get(name);if(!owned)throw Error(`case memory: ${name} has no running step`);
    return {group:owned.scope.workerGroup,raise:bytes=>owned.scope.caseLimit(Math.max(bytes,Math.min(owned.scope.workerLimit,Math.ceil((owned.charge??0)*1.25))))};
  },report:message=>process.stderr.write(message+'\n')});

/** @param {number} occupied */
function tokenSlots(occupied, withheld = withhold) {
  return SLOTS - occupied - withheld;
}

const tok = createTokenPool({
  now:()=>host.now(),
  prepare:request=>caseMemory.prepare(request),
  attach:(request,scope)=>caseMemory.attach(request,scope),
  retire:(request,group)=>caseMemory.retire(request,group),
  completed:request=>caseMemory.completed(request),
  failed:error=>stop(`case memory: final observation failed: ${String(error)}`),
  // `used()` counts the tokens held in an elastic step's share.
  free: () => stopping ? 0 : tokenSlots(used().slots),
  claim: (step, { held, used: spent, waitedS }) => {
    const left = Math.max(10, workEstimate(step) - spent);
    const c = left / (held + 1) + waitedS;
    return BY_NAME.get(step)?.favoured ? 2 * c : c;
  },
  // A token is a case starting: it needs a slot beside what a waiting fixed
  // step has withheld, and a frontend when its step starts frontends.
  eligible: (step) => {
    const row = BY_NAME.get(step);
    if (!row) return true;
    const active = running.get(step);
    if (active?.draining) return false;
    const u = used();
    if (tokenSlots(u.slots) <= 0) return false;
    return !(row.fe && u.fe >= FRONTENDS);
  },
  known: (step) => BY_NAME.has(step),
  observe: (event) => {
    caseCosts?.record({ ...event, compiler_sha: identities.nts?.sha256,
      used: { slots: used().slots, fe: used().fe }, slots: SLOTS, frontends: FRONTENDS, withhold });
    // Observe actual token transitions too: a case can start and finish
    // between clock polls, and all of its execution must spend the budget.
    if (event.event === "pool.change") observeStepBounds();
    // Cancellation is traced before its request leaves the waiting list.
    if (event.event === "token.cancel") queueMicrotask(observeStepBounds);
  },
  released: () => { if (!stopping) schedule(); },
});
let tokenAddr = null;
const grant = () => { if (tokenAddr) tok.grant(); };
const account = () => tok.account();
// Sampling never calls schedule(), grant(), or any other policy decision.
const recordPoolState = () => caseCosts?.record({ event: "pool.state",
  used: { slots: used().slots, fe: used().fe }, slots: SLOTS, frontends: FRONTENDS, withhold,
  held: Object.fromEntries(tok.held),
  waiting: tok.waiting.map(w => ({ request:w.id, step:w.step, pid:w.pid })),
  running: [...running.keys()],
  fixed_grants: Object.fromEntries([...running].filter(([,r]) => !r.elastic).map(([name,r]) => [name,{ slots:r.slots, rider:r.rider }])),
  runner_cpu: process.resourceUsage() });
const costClock = setInterval(recordPoolState, 500);
costClock.unref();

// Only lower the others when a favoured step is in this run at all.
const FAVOURED_PLANNED = () => plan.some((n) => BY_NAME.get(n).favoured);

/** @type {string[]} */
let pending = [];

// ---------------------------------------------------------------------------
// Memory.
//
// **Each step starts in the machine's line** (live-admission.ts), at the
// run's rank: a step that has its slots waits there until the machine has
// room above the start floor for it beside what the started jobs are still
// expected to take, and nobody of a higher rank waits ahead of it
// (`admitStart`). One step waits at a time; nothing is reserved or held for
// a step, and nothing waits for a case: an elastic step's cases are its
// tokens, which are CPU.
//
// **The run is one started job** in the line's register, measured as its own
// slice cgroup, which holds every step's slice, unless it runs inside
// another (a landing's, an admit.ts job's), which counts it. It publishes its
// growth still to come from its running steps (`publishToCome`): each
// step's measured peak less what its slice holds now, or for a step no
// history on the machine has measured a quarter of what it holds
// (step-scheduling.ts's `stepsGrowth`), and each step's part of it
// (`parts`), which a wait behind the run names. A step this tree never measured takes
// the largest peak another history the line names holds for it
// (`admissionForecast`; step-scheduling.ts's `admissionPeaks`). The run's
// entry names those histories by step (`borrowed`), and its history is named
// in the line once written. A step's start is committed with that figure, the
// new step included, under the line's lock, so the next start anywhere counts it.
//
// **A step's slice bounds a runaway** (`runawayBound`). The supervisor and
// workers have separate MemoryMax limits under one accounting root, so worker
// pressure leaves the supervisor able to record it. Each is twice what the
// step is forecast to hold (step-scheduling.ts's `stepForecast`: the largest
// of its last few peaks; for an elastic step at its full width, the largest
// whole peak of a run that held that width, else its per-token peak times
// the width), at least a block, and never past what the machine could ever
// give the run; a step never measured here is bounded at the widest step's
// share (`unmeasuredLimit`). No swap and no MemoryHigh: nothing throttles a step,
// since anonymous memory held at MemoryHigh without swap does not slow but
// stops, and a stopped step's wall clock runs on. A step killed at its bound
// is memory pressure -- held as an INSTRUMENT (a census requeues the case),
// never a FAIL; so is a step the machine's OOM killer took with no limit
// reached, which runs again. A case's worker scope has its own cap
// (case-memory-broker.ts), and the worker boundary follows the caps of the
// cases it holds.
//
// **A step's peak is measured** every SAMPLE_MS on its slice (cgroupCharge:
// what no other job can have, without the page cache the kernel gives back
// first); a step that ran to its own end adds it, per unit, to the history
// for its next run, an elastic step with the tokens it held at most.
//
// **The run's entry says what it is waiting to start** (`waiting`): the
// forecast of the step whose start waits in the line now, zero while none
// waits, null while that step was never measured, and absent while the run
// still prepares, when its oracle capture can wait in the line unseen
// (live-admission.ts's gateRunWaiting). Its own line's decisions
// count only `toCome`: the waiting step is the one deciding. A full-check
// controller, which counts this run in the machine's line from outside,
// reads both (measure-command.ts), so the step a run waits to start holds
// the lower ranks behind it there as it would in one line.
//
// **The run's joint charge is recorded at each step's start and end**
// (summary.memory.timeline): what the run held then, and the most it held
// since the event before. Joint peaks by run phase are measured from it.
// ---------------------------------------------------------------------------
const GiB = 2 ** 30;
const SAMPLE_MS = 250;
/** What the run holds on the landing p90's basis, sampled on the memory clock (live-admission.ts). @type {RunPeakSampler | undefined} */
let runPeaks;
// What the machine could ever give this run, the most any runaway bound is:
// MemTotal less the start floor's system part.
let capacity = 0;
/** The run's registration in the line, or null inside another job. @type {{ dir: string, id: string, entry: import('./live-admission.ts').StartedJob } | null} */
let runJob = null;
/** The step whose start waits in the line now, with what it starts with. @type {{ step: typeof STEPS[number], slots: number, rider: boolean, elastic: boolean, controller: AbortController } | null} */
let admitting = null;
/** @type {{ peak_bytes: number, waited_s: number, starts_waited: number, steps_killed: number, timeline: { at: string, step: string, event: "start" | "end", held_bytes: number | null, peak_since_bytes: number | null }[] }} */
const memoryRecord = { peak_bytes: 0, waited_s: 0, starts_waited: 0, steps_killed: 0, timeline: [] };
// The run's joint charge as `step` starts or ends (see "Memory"): sampled now,
// with the most it held since the event before.
/** @param {string} step @param {"start" | "end"} event */
function markTimeline(step, event) {
  runPeaks?.sample();
  memoryRecord.timeline.push({ at: new Date(host.wallNow()).toISOString(), step, event, held_bytes: runPeaks?.heldBytes() ?? null, peak_since_bytes: runPeaks?.markPeak() ?? null });
}
// What each step that ran to its own end held at most, per unit, for the history: name -> { unit, peak }.
const observations = new Map();
// ---------------------------------------------------------------------------
// A step's disk: its own temporary (the step table's `ownTemporary`) and the
// Cargo target it builds in (`buildsIn`).
//
// **The runner admits a step's disk before its slots and its start in the
// machine's line**, so nothing is held while the step waits for disk. Once the step would be
// admitted, the runner tries each disk it needs (TemporaryAdmission.attempt,
// the one owner of a disk wait): its temporary at <run temporary>/<step>, and
// the target it builds in (`stepTarget`), each by statfs on the filesystem it
// writes, against that filesystem's floor (disk-floors.ts),
// paced so a refusal reclaims at most every RECLAIM_AGAIN_MS. Refused, the
// step stays pending, holding nothing, its wait recorded in the runner's own
// name for the full check's run bound to name, and the run reads statfs
// again every DISK_READ_MS. On every pass a refused step reads statfs again
// before slots are weighed, so it never becomes the step the run withholds
// returned tokens for; admitted, it starts with its temporary named to it as
// NTS_GATE_STEP_DISK. A step that is then short of slots ends its wait, so the
// recorded wait and its "admitted after" count disk alone. Nothing is sized or claimed: a write that runs the
// filesystem out is ENOSPC, retried as infrastructure (disk-full). The
// temporary is removed once the step's scope has drained.
//
// **A step's target is read again once its start is committed** (`requeued`),
// before anything of it runs: its wait in the line can be long, and the disk
// it was admitted on is never held for it. Refused then, the step is
// requeued: it gives back its slots, its lock and its part of the run's
// growth as a step that ends does, the run's entry is rewritten at once, and
// it waits for its target again as "<step>'s build target (requeued)". It
// never started: no verdict, no budget spent, no log. Its own tools still
// admit their disk as they always do; a wait they meet later, inside the
// step, is theirs.
// ---------------------------------------------------------------------------
const DISK_READ_MS = 1000;
/** @typedef {{ kind: "temporary" | "target", path: string, lease: import("./disk-capacity.ts").TemporaryDiskLease | null, admission: TemporaryAdmission }} DiskNeed */
/** @typedef {{ needs: DiskNeed[], attempts: number, waitedMs: number, waitingSince: number | null, requeued: number }} DiskAdmission */
/** @type {Map<string, DiskAdmission>} */
const diskAdmissions = new Map();
/** How each step's disk was admitted, for its summary row. @type {Map<string, { attempts: number, waited_s: number, requeued?: number }>} */
const diskSummaries = new Map();
/** @type {ReturnType<typeof setTimeout> | null} */
let diskRead = null;
/** @param {unknown} error */
const errorText = error => error instanceof Error ? error.message : String(error);
/** The Cargo target a step builds in: clippy's own, every other step's the run's. @param {{ name: string }} step */
const stepTarget = step => step.name === "clippy" ? clippyTarget(target) : target;
/** @param {typeof STEPS[number]} step */
const needsDisk = step => Boolean(step.ownTemporary || step.buildsIn);
/** @param {DiskAdmission} admission */
const diskTaken = admission => admission.needs.every(need => need.lease !== null);
/** @param {string} name @param {DiskNeed} need @param {number} requeued */
const diskWhat = (name, need, requeued) => need.kind === "temporary" ? `${name}'s temporary` : `${name}'s build target${requeued ? " (requeued)" : ""}`;
/**
 * True once every disk the step needs is admitted, null while one waits for disk, false when one cannot be admitted (the step is finished).
 * Only a step about to start, its slots and memory granted, takes them
 * (`take`); a step asked before them learns only whether statfs
 * still refuses it, so every start rests on a reading taken as it starts.
 * @param {string} name
 * @param {boolean} [take]
 * @returns {boolean | null}
 */
function admitDisk(name, take = true) {
  let admission = diskAdmissions.get(name);
  /** @param {unknown} error */
  const refuse = error => {
    if (isCommandExit(error)) throw error;
    const reason = `its disk cannot be admitted: ${errorText(error)}`;
    pending = pending.filter(pendingName => pendingName !== name);
    finish(name, "INSTRUMENT", reason, { instrument: { kind: "tooling-setup", verdict: "INSTRUMENT", reason } });
    report(name);
    return false;
  };
  try {
    if (!admission) {
      const step = BY_NAME.get(name);
      /** @type {DiskNeed[]} */
      const needs = [];
      if (step?.ownTemporary) {
        const temporary = JSON.parse(env[ENVIRONMENT_CONTEXT]).temporary, path = join(temporary.path, name);
        needs.push({ kind: "temporary", path, lease: null, admission: new TemporaryAdmission({ path, context: { kind: "gate", temporary }, host, env }) });
      }
      if (step?.buildsIn) {
        const path = stepTarget(step);
        needs.push({ kind: "target", path, lease: null, admission: new TemporaryAdmission({ path, context: { kind: "standalone" }, host, env }) });
      }
      admission = { needs, attempts: 0, waitedMs: 0, waitingSince: null, requeued: 0 };
      diskAdmissions.set(name, admission);
    }
    if (diskTaken(admission)) return true;
    admission.attempts++;
    let refused = false;
    for (const need of admission.needs) {
      if (need.lease) continue;
      const admitted = need.admission.attempt({ what: diskWhat(name, need, admission.requeued), report: line => process.stdout.write(`  ${line}\n`) });
      if (!admitted) { refused = true; continue; }
      if (take) need.lease = admitted.lease; else admitted.lease.release();
    }
    if (!refused) { endDiskWait(admission); return true; }
    // Nothing is held while any of its disks waits.
    for (const need of admission.needs) { need.lease?.release(); need.lease = null; }
  } catch (error) { if (isCommandExit(error)) throw error; return refuse(error); }
  admission.waitingSince ??= host.now();
  diskRead ??= setTimeout(() => { diskRead = null; schedule(); }, DISK_READ_MS);
  return null;
}
/**
 * Once the step's start is committed and before it is spawned: its target
 * read again (see above). "requeued" when statfs refuses it there: its
 * target's wait is recorded, and nothing of it holds a disk; "failed" when
 * the reading itself fails, which finishes the step as an instrument as the
 * first reading's failure does (`admitDisk`); null when it is admitted.
 * @param {typeof STEPS[number]} step
 * @returns {"requeued" | "failed" | null}
 */
function requeued(step) {
  const admission = diskAdmissions.get(step.name), need = admission?.needs.find(need => need.kind === "target");
  if (!admission || !need) return null;
  let admitted;
  try { admitted = need.admission.attempt({ what: `${step.name}'s build target (requeued)`, report: line => process.stdout.write(`  ${line}\n`) }); }
  catch (error) {
    if (isCommandExit(error)) throw error;
    const reason = `its disk cannot be admitted: ${errorText(error)}`;
    finish(step.name, "INSTRUMENT", reason, { instrument: { kind: "tooling-setup", verdict: "INSTRUMENT", reason } });
    report(step.name);
    return "failed";
  }
  if (admitted) { admitted.lease.release(); return null; }
  admission.requeued++;
  for (const each of admission.needs) { each.lease?.release(); each.lease = null; }
  admission.waitingSince ??= host.now();
  diskRead ??= setTimeout(() => { diskRead = null; schedule(); }, DISK_READ_MS);
  return "requeued";
}
/** A step's disk wait ends: admitted, short of slots or memory instead, or finished. @param {DiskAdmission} admission */
function endDiskWait(admission) {
  for (const need of admission.needs) need.admission.endWait();
  if (admission.waitingSince !== null) { admission.waitedMs += host.now() - admission.waitingSince; admission.waitingSince = null; }
}
/**
 * After the step's scope drained: its temporary removed, its wait ended.
 * @param {string} name
 */
function releaseDisk(name) {
  const admission = diskAdmissions.get(name);
  if (!admission) return;
  endDiskWait(admission);
  diskSummaries.set(name, { attempts: admission.attempts, waited_s: admission.waitedMs / 1000,
    ...(admission.needs.some(need => need.kind === "target") ? { requeued: admission.requeued } : {}) });
  diskAdmissions.delete(name);
  for (const need of admission.needs) {
    if (!need.lease) continue;
    try { if (need.kind === "temporary" && !fenceFailure) rmSync(need.path, { recursive: true, force: true }); }
    finally { need.lease.release(); }
  }
}
// A step's measured peak at `slots`, whole: a fixed step's own, an elastic
// step's at the tokens it can hold (step-scheduling.ts's `stepForecast`), the
// Rust tests' from their units; undefined while it was never measured here.
/** @param {number} slots */
const testForecast = (slots) => rustTestForecast(HISTORY, rustTests ?? [], slots);
/** How a step is measured: whole, or per token at the tokens it can hold. @param {typeof STEPS[number]} step @returns {import('./step-scheduling.ts').StepShape} */
const shapeOf = (step) => step.elastic ? { unit: "token", width: width(step.name) } : { unit: "step" };
/** @param {typeof STEPS[number]} step @param {number} [slots] */
function forecast(step, slots = width(step.name)) {
  if (step.name === "tests" && rustTests) return testForecast(slots).peak;
  return stepForecast(HISTORY, historyKey(step.name, NARROWED), shapeOf(step));
}
// What the line's growth still to come is forecast from: this tree's peaks,
// else the largest any history the line names has measured (step-scheduling.ts's
// `admissionPeaks`). Only admission reads it; the runaway bound and the CPU
// estimate read this tree's own history.
/** @type {import('./step-scheduling.ts').AdmissionPeaks | undefined} */
let admissionView;
const admissionPeaksNow = () => admissionView ??= machinePeaks(HISTORY_FILE, HISTORY, lineDir(env));
/** @typedef {{ peak: number | undefined, borrowed: readonly string[] }} StepForecast */
/** @type {Map<number, StepForecast>} */
const testAdmissionPeaks = new Map();
// A step's whole forecast peak at `slots` for the line, with the other trees'
// histories it was borrowed from.
/** @param {typeof STEPS[number]} step @param {number} [slots] @returns {StepForecast} */
function admissionForecast(step, slots = width(step.name)) {
  const view = admissionPeaksNow();
  if (step.name === "tests" && rustTests) {
    const tests = rustTests;
    if (!testAdmissionPeaks.has(slots)) {
      const units = rustTestForecast(view.rustTests, tests, slots);
      testAdmissionPeaks.set(slots, { peak: rustTestAdmissionPeak(view.rustTests, tests, units), borrowed: units.peak === undefined ? [] : view.rustTestsBorrowed(tests) });
    }
    return /** @type {StepForecast} */ (testAdmissionPeaks.get(slots));
  }
  const found = view.step(historyKey(step.name, NARROWED), shapeOf(step));
  return found === undefined ? { peak: undefined, borrowed: [] } : { peak: found.peak, borrowed: found.borrowed };
}
// A step's MemoryMax (see "Memory"): only a runaway reaches it.
/** @param {typeof STEPS[number]} step @param {number} [slots] */
const runawayBound = (step, slots) => runawayLimit(forecast(step, slots), capacity);
// What a step's tools size their workers by (NTS_GATE_STEP_MEMORY_BYTES): its
// runaway bound, never below one census worker's own cap.
/** @param {typeof STEPS[number]} step @param {number} [slots] */
const stepBudget = (step, slots) => Math.max(runawayBound(step, slots), workerCapBytes(env));
/** The steps this run has no measured peak for in this target's history. */
const unmeasured = () => plan.filter(name => forecast(BY_NAME.get(name)) === undefined);

// What a step's slice holds now, on the history's basis.
function chargeOf(scope) {
  return sampleCgroup(scope.group,()=>host.cgroupCharge(scope.group),0);
}
// The step's high-water mark keeps the tokens it held at that sample
// (step-scheduling.ts's nextPeakSample); a step outside the token pool holds
// its fixed slots.
/** @param {string} name @param {any} r */
function sampleStep(name, r) {
  try {
    r.charge = chargeOf(r.scope);
    r.peak = nextPeakSample(r.peak, r.charge, r.elastic ? tok.held.get(name) ?? 0 : r.slots);
  }
  catch(error) {if(isCommandExit(error))throw error; if(error instanceof HostObservationError)throw error; /* the slice went as it was read */ }
}

// Every SAMPLE_MS: what the gate run holds on the landing p90's basis, each
// running step's charge, each worker boundary held to its cases' caps, and
// the run's growth still to come for the line.
const memoryClock = setInterval(() => { runPeaks?.sample(); watchMemory(); }, SAMPLE_MS);
memoryClock.unref();
function watchMemory() {
  if (stopping || summaryWritten) return;
  account();
  for (const [name, r] of running) {
    if (r.draining) continue;
    sampleStep(name, r);
    // A worker boundary follows the caps its cases registered, and is lowered
    // only once its charge is clear of the lower figure.
    void r.scope.caseLimit(Math.max(caseMemory.caps(name), Math.min(r.scope.workerLimit, Math.ceil((r.charge ?? 0) * 1.25))))
      .catch(error => stop(`case memory: ${name} worker cap failed: ${error.message}`));
  }
  memoryRecord.peak_bytes = Math.max(memoryRecord.peak_bytes, runPeaks?.peakBytes() ?? 0);
  publishToCome();
}
// The run's growth still to come from its running steps, and a step about to
// start, by step (step-scheduling.ts's stepsGrowth).
/** @param {typeof STEPS[number]} [starting] @param {number} [slots] */
const runGrowth = (starting, slots) => stepsGrowth([...[...running].map(([name, r]) => ({ name, peak: r.chargeForecast, charge: r.charge ?? 0 })),
  ...(starting ? [{ name: starting.name, peak: admissionForecast(starting, slots).peak, charge: 0 }] : [])]);
// The run's entry in the register (live-admission.ts's gateRunEntry): its
// growth still to come by step, the running steps (and one about to start)
// whose forecast was borrowed from another tree's history, and what the step
// whose start waits now is forecast to hold (`waiting`): none once it is
// `starting`, null while that step was never measured, absent while the run
// prepares.
/** @param {ReturnType<typeof runGrowth>} growth @param {typeof STEPS[number]} [starting] @param {number} [slots] */
function runEntry(growth, starting, slots) {
  if (!runJob) throw new Error("the run is not registered in the line");
  /** @type {Record<string, readonly string[]>} */
  const borrowed = {};
  for (const [name, r] of running) if (r.borrowed.length) borrowed[name] = r.borrowed;
  if (starting) { const own = admissionForecast(starting, slots).borrowed; if (own.length) borrowed[starting.name] = own; }
  const waiting = gateRunWaiting(preparing, starting || !admitting ? null : { forecast: admissionForecast(admitting.step, admitting.slots).peak });
  return gateRunEntry(runJob.entry, growth, waiting, borrowed);
}
// The run batches sampled changes of its growth. A step drain and a change
// of the step waiting to start update its entry at once; a change of its
// largest step updates the step it names at once, at the published figure.
/** @type {Pick<import('./live-admission.ts').StartedJob, "toCome" | "parts">} */
let published = { toCome: 0 };
/** @type {number | null | undefined} */
let waitingPublished;
function publishToCome(drained = false) {
  if (!runJob || stopping || summaryWritten) return;
  const entry = runEntry(runGrowth());
  try {
    if (entry.waiting !== waitingPublished) { writeStarted(runJob.dir, entry); published = entry; waitingPublished = entry.waiting; }
    else published = publishRunGrowth(runJob.dir, entry, published, drained) ?? published;
  }
  catch (error) { if (isCommandExit(error)) throw error; process.stderr.write(`run.mjs: the line keeps the run's last growth still to come: ${error.message}\n`); }
}

/**
 * Registers the run in the line, before anything of it starts, unless it
 * runs inside another job. The run itself does not wait: its steps do.
 */
function registerRun() {
  capacity = host.memory().totalBytes - 2 * GiB;
  if (launcherJob !== undefined || !scopes) return;
  const owner = processIdentity(process.pid);
  if (owner === null) throw new Error("this process has no identity in /proc");
  const dir = lineDir(env), id = newJobId(dir);
  /** @type {import('./live-admission.ts').StartedJob} */
  const entry = { version: STARTED_VERSION, id, rank: PRIORITY, what: `gate run ${RUN_DIR}`, key: null, owner, measure: { cgroup: scopes.group }, drain: true,
    peakBytes: null, toCome: 0, since: new Date().toISOString() };
  writeStarted(dir, entry);
  runJob = { dir, id, entry };
}

/**
 * Starts `step` once the machine's line lets it (see "Memory"): its slots
 * are counted from now, so no other step takes them, and the start commits
 * the run's growth with this step in it.
 */
function admitStart(step, slots, rider) {
  const controller = new AbortController();
  admitting = { step, slots, rider, elastic: Boolean(step.elastic && tokenAddr), controller };
  const asked = host.now();
  const commit = () => { if (runJob) { const growth = runGrowth(step, slots); const entry = runEntry(growth, step, slots); writeStarted(runJob.dir, entry); published = entry; waitingPublished = 0; } };
  // Its wait is published before it is decided: a controller outside the line holds lower ranks behind it.
  publishToCome();
  const { peak, borrowed } = admissionForecast(step, slots);
  const startAdmission = launcherJob !== undefined
    ? Promise.resolve({ waitedMs: 0 })
    : admitLive({ rank: PRIORITY, what: `${step.name} of gate run ${RUN_DIR}`, dir: runJob?.dir ?? lineDir(env), host, signal: controller.signal, commit,
    ...(runJob ? { run: runJob.id } : {}),
    forecast: { peakBytes: peak ?? null, borrowed },
    report: (line) => process.stdout.write(`  ${line}\n`) });
  startAdmission.then(async started => {
    if (started.waitedMs >= 1000) { memoryRecord.starts_waited++; memoryRecord.waited_s += (host.now() - asked) / 1000; }
    // Its target read again before anything of it runs: refused, it gives
    // back what its start took and waits for disk again (see "A step's disk").
    const second = stopping ? null : requeued(step);
    if (second !== null) {
      admitting = null;
      if (second === "requeued") {
        pending = [step.name, ...pending.filter(name => name !== step.name)];
        process.stderr.write(`-- ${step.name} requeued: its build target's disk was refused once its start was committed; it waits for disk, holding nothing\n`);
      }
      publishToCome(true);
      schedule();
      return;
    }
    if (!stopping) await start(step, slots, rider, controller.signal);
    admitting = null;
    if (!stopping) schedule();
    else {
      if (!running.has(step.name) && !results.has(step.name)) finish(step.name, "NOT RUN", interrupted ?? "stopped", { stopped: true });
      if (running.size === 0 && auditPending.size === 0) done();
    }
  }).catch(error => {
    admitting = null;
    publishToCome();
    if (controller.signal.aborted) {
      if (!results.has(step.name)) finish(step.name, "NOT RUN", interrupted ?? "stopped", { stopped: true });
      if (running.size === 0 && auditPending.size === 0) done();
      return;
    }
    const reason = `memory: the machine's line could not admit ${step.name}: ${errorText(error)}`;
    finish(step.name, "INSTRUMENT", reason, { instrument: { kind: "tooling-setup", verdict: "INSTRUMENT", reason } });
    report(step.name);
    stop(reason);
  });
}

function observeStepBounds() {
  const u = used(), now = host.now();
  for (const r of running.values()) r.observeBound?.(now, u);
}

function schedule() {
  // The empty queue during startup does not mean that every step has drained.
  if (preparing || stopping || summaryWritten) return;
  let progressed = !admitting;
  while (progressed) {
    progressed = false;
    withhold = 0;
    for (const name of pending) {
      const step = BY_NAME.get(name);
      if (!step) throw Error(`unknown gate step ${name}`);
      const b = blockedBy(step);
      if (b?.notRun) {
        finish(name, "NOT RUN", b.notRun);
        pending = pending.filter((n) => n !== name);
        process.stdout.write(`\n${color(1, name)}\n  ${color(33, "NOT RUN")}: ${b.notRun}\n`);
        progressed = true;
        break;
      }
      if (b?.wait) continue;
      // A step whose temporary statfs refused reads statfs again before
      // anything else: while it waits for disk it withholds no slot and keeps
      // back no returned token. Admitted here, it takes nothing: its start
      // below reads statfs once more.
      const waitingDisk = diskAdmissions.get(name);
      if (waitingDisk && !diskTaken(waitingDisk)) {
        const admitted = admitDisk(name, false);
        if (admitted === null) continue;
        if (admitted === false) { progressed = true; break; }
      }
      const pre = preflight(step);
      if (pre) {
        finish(name, "NOT RUN", pre);
        pending = pending.filter((n) => n !== name);
        process.stdout.write(`\n${color(1, name)}\n  ${color(33, "NOT RUN")}: ${pre}\n`);
        progressed = true;
        break;
      }
      const u = used();
      const granted = admit(step, u);
      if (granted.slots === 0) {
        // Short of slots, it no longer waits for disk.
        const refused = diskAdmissions.get(name);
        if (refused && !diskTaken(refused)) endDiskWait(refused);
        // The first step in order that waits for slots has tokens kept for it
        // as elastic workers give them back, or elastic steps -- which ask
        // again the moment a case ends -- would take each one as it frees and
        // a fixed step would wait for a gap that never comes. Returning
        // elastic grants cannot free slots held by fixed steps: keep them only
        // if those returns could make the candidate fit.
        if (!step.elastic && !withhold && !(step.lock && u.locks.has(step.lock))) {
          withhold = fixedReservation({ ...step, min: Math.min(width(name), step.min ?? Math.max(1, Math.ceil(step.slots / 2))) }, used(false),
            { slots: SLOTS, fe: FRONTENDS });
        }
        continue;
      }
      // Its disk first: waiting for disk, it holds no slot.
      if (needsDisk(step)) {
        const admitted = admitDisk(step.name);
        if (admitted === null) continue;
        if (admitted === false) { progressed = true; break; }
      }
      pending = pending.filter((n) => n !== name);
      // One start waits in the machine's line at a time; it schedules again once it starts.
      admitStart(step, granted.slots, granted.rider);
      break;
    }
  }
  grant();
  if (pending.length === 0 && running.size === 0 && !admitting && auditPending.size === 0) done();
}

/** @param {typeof STEPS[number]} step @param {number} slots @param {AbortSignal} signal */
async function start(step, slots, rider = false, signal) {
  const bound = boundOf(step);
  const testUnits=step.name==='tests'&&rustTests?testForecast(slots):undefined;
  let scope;
  // Its slice bounds a runaway from the start (see "Memory").
  const elastic = Boolean(step.elastic && tokenAddr);
  const startupDirectory = elastic ? join(normalized.temporary.path, "worker-startup", step.name) : undefined;
  try { scope = scopes.step({ max: runawayBound(step, slots) }); }
  catch (error) {if(isCommandExit(error))throw error;
    finish(step.name, "INSTRUMENT", `step scope setup failed: ${error.message}`, { instrument: { kind: "tooling-setup", verdict: "INSTRUMENT" } });
    report(step.name); stop(`step scope setup failed: ${error.message}`); return;
  }
  try{diagnostics?.beginStep(step.name);}catch(error){if(isCommandExit(error))throw error;diagnosticsFailure=String(error);await scope.drain();stop(`host observation: ${error}`);return;}
  // The limits above it as it starts: a kill it suffers with none of them reached is the machine's (killCause).
  const ancestorsAtStart = ancestorOoms(host, scope.group);
  // The bound samples the step's slice: what it ran, and how long it was
  // runnable while none of it ran (cpu.pressure `full`), which spends nothing
  // (step-bound.ts). A sample is one observation, the counters with the
  // moment they describe; one that cannot be read stops the run by name.
  const sampleCpu = () => {
    const { atMs, cpu, pressure } = host.cgroupCpuSample(scope.group);
    return { atMs, cpu: { usageUsec: cpu.usageUsec, waitingUsec: pressure.resources.cpu.full.totalUsec } };
  };
  let firstCpu;
  try { firstCpu = sampleCpu(); }
  catch (error) {if(isCommandExit(error))throw error; await scope.drain(); stop(`host observation: ${step.name}'s CPU: ${error}`); return; }
  const log = join(RUN_DIR, `${step.name}.log`);
  const timeFile = join(RUN_DIR, `${step.name}.gnu-time`);
  rmSync(join(RUN_DIR, `${step.name}.instrument.json`), { force: true });
  let cmd = countCommand !== undefined && step.name === NATIVE_COUNTS_STEP
    ? [process.execPath, countCommand, "--probe", countCommit ?? "", "--snapshot-digest", countSnapshot ?? ""]
    : ["sh", join(HERE, "all.sh"), "--call", step.name];
  if (existsSync("/usr/bin/time")) cmd = ["/usr/bin/time", "-f", "%e %U %S %M", "-o", timeFile, ...cmd];
  if (!step.favoured && FAVOURED_PLANNED()) cmd = ["nice", "-n", "5", ...cmd];
  const launch = scope.command(cmd[0], cmd.slice(1));
  const { peak: chargeForecast, borrowed } = admissionForecast(step, slots);
  /** @type {Awaited<ReturnType<typeof attachNested>>} */
  let claim = null;
  let child;
  try {
    if (launcherJob !== undefined) claim = await attachNested(lineDir(env), launcherJob,
      { what: step.name, measure: { cgroup: scope.group }, peakBytes: chargeForecast ?? null }, signal);
    signal.throwIfAborted();
    const fd = openSync(log, "w");
    try {
      // Its window opens before its first process can write.
      treeAudit?.started(step.name);
      child = spawn(launch.command, launch.args, {
        cwd: ROOT,
        env: stepEnv(step, slots, scope, startupDirectory),
        stdio: ["ignore", fd, fd],
        detached: true,
      });
    } finally { closeSync(fd); }
  } catch (error) {
    if (isCommandExit(error)) throw error;
    await scope.drain();
    await claim?.release();
    throw error;
  }
  const started = Date.now();
  const owned = { child, slots, started, rider, elastic, scope, draining: false, overBound: false, peak: undefined, charge: 0, chargeForecast, borrowed };
  running.set(step.name, owned);
  markTimeline(step.name, "start");
  lifecycle?.started(step.name);
  // **Past its bound the step is stopped through its own scope** and held: its
  // log stays, and it is neither a pass nor a red verdict about the change.
  // Killed again until it exits: a kill reaches only what its scope holds.
  // Its CPU is sampled on the bound's own tick and at its end; the
  // observations between (a token granted or returned) mark declared waits
  // and invalidate startup observations for departed or newly held tokens.
  // Its CPU bound is its bound at every slot it may hold.
  let boundTimer;
  const safetyCpu = stepCpuBound(bound, width(step.name));
  const cpuBound = testUnits && !testUnits.missing.length
    ? Math.max(1,Math.ceil(testUnits.cpu*STEP_BOUND_FACTOR)) : safetyCpu;
  const boundStarted = firstCpu.atMs, boundClock = new ProgressBound({ execution_s: bound.seconds, cpu_s: cpuBound, ...(STEP_CEILING === undefined ? {} : { wall_s: STEP_CEILING }) }, boundStarted);
  let boundState = boundClock.observe(boundStarted, undefined, firstCpu.cpu);
  /** @type {string | undefined} */
  let boundFailure;
  /** @type {Map<string, ReturnType<typeof observeWorkerStartups>>} */
  const startupByLease = new Map();
  /** @type {string | undefined} */
  let startupReadFailure;
  owned.observeBound = (now, u, /** @type {import("./step-bound.ts").CpuSample | undefined} */ cpu) => {
    const held = tok.held.get(step.name) ?? 0;
    const waiting = stepBoundWait({ elastic, held, requests: tok.waiting.some(request => request.step === step.name),
      freeSlots: SLOTS - u.slots - withhold, freeFrontends: step.fe ? FRONTENDS - u.fe : Infinity,
      disk: diskWaitsNow().some(wait => wait.cgroup === scope.group || wait.cgroup.startsWith(`${scope.group}/`)) });
    if (cpu) startupByLease.clear();
    let starting = 0;
    if (startupDirectory && held) {
      try {
        for (const request of tok.active) {
          if (request.step !== step.name || request.gone || !request.lease) continue;
          if (cpu) startupByLease.set(request.lease, observeWorkerStartups(startupDirectory, request.lease));
          const entry = startupByLease.get(request.lease);
          if (entry?.pending.length && !entry.entered) starting++;
        }
        startupReadFailure = undefined;
      } catch (error) {
        if (isCommandExit(error)) throw error;
        const failure = `${step.name}: cannot read worker startup: ${errorText(error)}`;
        if (failure !== startupReadFailure) process.stderr.write(failure + "\n");
        startupReadFailure = failure;
      }
    }
    boundState = boundClock.observe(now, waiting, cpu, undefined, held > 0 && starting === held);
  };
  const stopAtBound = () => {
    if (!stopping) owned.overBound = true;
    try { scope.kill(); }
    catch (error) {if(isCommandExit(error))throw error; stop(`cannot stop ${step.name} at its bound: ${error.message}`); return; }
    boundTimer = setTimeout(stopAtBound, 5000);
    boundTimer.unref();
  };
  const checkBound = () => {
    let sample;
    try { sample = sampleCpu(); }
    catch (error) {if(isCommandExit(error))throw error;
      // An emptied slice removed by a stop: its command's exit follows, and
      // the drain says who stopped it.
      if (error instanceof CgroupDeparted && error.group === scope.group) return;
      stop(`host observation: ${step.name}'s CPU: ${error}`); return; }
    owned.observeBound(sample.atMs, used(), sample.cpu);
    if (boundState.expired) {
      boundFailure = boundState.expired === "wall_s" ? `step exceeded the landing wall ceiling of ${STEP_CEILING} s`
        : boundState.expired === "cpu_s" ? stepCpuBoundReason(cpuBound) : stepBoundReason(bound.seconds);
      const pending = [...startupByLease.values()].flatMap(entry => entry.pending);
      if (pending.length) boundFailure += `; pending bounded worker startup: ${pending.join("; ")}`;
      stopAtBound();
    } else {
      boundTimer = setTimeout(checkBound, 500);
      boundTimer.unref();
    }
  };
  boundTimer = setTimeout(checkBound, Math.min(500, bound.seconds * 1000));
  boundTimer.unref();
  process.stderr.write(elastic
    ? `-- ${step.name} started (${slots} workers on tokens; ${running.size} running; execution bound ${bound.seconds} s; admission waits and CPU lost to other work excluded; CPU bound ${cpuBound} cpu-s${STEP_CEILING === undefined ? "" : `; wall ceiling ${STEP_CEILING} s`})\n`
    : `-- ${step.name} started (${slots} slot${slots === 1 ? "" : "s"}; ${running.size} running; bound ${bound.seconds} s, its disk waits and CPU lost to other work excluded; CPU bound ${cpuBound} cpu-s)\n`);
  let completed = false;
  const complete = async (code, signal, spawnError) => {
    if (completed) return;
    completed = true;
    clearTimeout(boundTimer);
    delete owned.observeBound;
    owned.draining = true;
    const relinquished=()=>{
      if(!fenceFailure)return false;
      const {kind,message:reason}=fenceFailure;
      finish(step.name,"INSTRUMENT",reason,{exit:code,signal,log,instrument:{kind,verdict:"INSTRUMENT",reason}});
      running.delete(step.name);
      markTimeline(step.name, "end");
      treeAudit?.ended(step.name);
      lifecycle?.finished(step.name);
      report(step.name);
      if(running.size===0&&!admitting&&auditPending.size===0)done();
      return true;
    };
    try { await scope.joinLimits(); }
    catch(error){if(isCommandExit(error))throw error;stop(`case memory: ${step.name} final worker cap failed: ${errorText(error)}`);}
    if(relinquished())return;
    // A last sample of its slice, whose processes have exited: it exists
    // until the drain, unless a stop from outside the run removed it, which
    // only the drain can prove (step-scope.ts); a failed sample waits for it.
    let last, lastFailure;
    try { last = sampleCpu(); }
    catch (error) {if(isCommandExit(error))throw error; lastFailure = `host observation: ${step.name}'s CPU: ${error}`; }
    boundState = last ? boundClock.observe(last.atMs, undefined, last.cpu) : boundClock.observe(host.now());
    // A last sample, of whatever of the step still runs: a step shorter than
    // the sampling interval is measured by it.
    sampleStep(step.name, owned);
    let drained, cleanupError, entered, entryError;
    try { entered = scope.entry(); } catch (error) {if(isCommandExit(error))throw error; entryError = `step scope entry was not proved: ${error.message}`; }
    try { drained = await scope.drain(); await claim?.release(); }
    catch (error) {if(isCommandExit(error))throw error;
      if(relinquished())return;
      cleanupError = `step scope cleanup failed: ${error.message}`;
      scopeCleanup = { state: "error", reason: cleanupError };
      stop(cleanupError);
    }
    if(relinquished())return;
    // Its run's root went with its slice: the run was stopped from outside,
    // never a step's verdict or a cleanup failure. Its final counters went too.
    if (drained?.departed) stop(`the run was stopped from outside: its root ${drained.departed.root} is ${drained.departed.state}`);
    else if (lastFailure) stop(lastFailure);
    try{await checkStream?.reaped(step.name);}catch(error){if(isCommandExit(error))throw error;caseCosts?.errors.push(`check telemetry drain: ${String(error)}`);}
    if(relinquished())return;
    // Nothing of the step can write its temporary now.
    try { if (drained) releaseDisk(step.name); }
    catch (error) {if(isCommandExit(error))throw error; cleanupError ??= `step temporary cleanup failed: ${errorText(error)}`; stop(cleanupError); }
    let stepDiagnostics;
    try{stepDiagnostics=diagnostics?.endStep(step.name);}catch(error){if(isCommandExit(error))throw error;diagnosticsFailure=String(error);cleanupError=`step host observation failed: ${error}`;stop(cleanupError);}
    running.delete(step.name);
    markTimeline(step.name, "end");
    publishToCome(true);
    // Drained: nothing of it can write the tree any more. The listing runs
    // while the rest of its end is recorded, and its verdict waits for it.
    // A step that exited cleanly gives its slot away at once: only the
    // listing can still turn it red, a step started meanwhile is one of that
    // interval's candidates, and fail-fast stops it if the verdict turns
    // FAIL. A step that failed by itself keeps its slot until its verdict, so
    // fail-fast stops pending work before any of it starts.
    treeAudit?.ended(step.name);
    const scanned = treeAudit?.scan();
    if (scanned) auditPending.add(step.name);
    lifecycle?.finished(step.name);
    const wall = (Date.now() - started) / 1000;
    if (scanned && !stopping && code === 0 && !signal && !spawnError) schedule();
    let gnuTime,measurement;
    try { gnuTime=parseGnuTime(readFileSync(timeFile,'utf8')); } catch(__ntsCommandExit) {if(isCommandExit(__ntsCommandExit))throw __ntsCommandExit;}
    if(drained?.cpu){
      try{
        measurement=measuredStepTime(drained.cpu,wall,gnuTime);
        writeFileSync(join(RUN_DIR,`${step.name}.time`),JSON.stringify(measurement)+'\n');
      }catch(error){if(isCommandExit(error))throw error;
        cleanupError=`step CPU record failed: ${String(error)}`;
        scopeCleanup={state:'error',reason:cleanupError};stop(cleanupError);
      }
    }
    const {cpu,user,sys,maxrss_kb:maxrss}=measurement??{};
    // After the drain, so no process of the step can still write over it.
    // Classify the child's output before the runner appends diagnostics.
    const text = existsSync(log) ? readFileSync(log, "utf8") : "";
    // A fixed step reports its budget once it waited (its own disk wait).
    const execution = Math.max(0, boundState.used_s - boundState.startup_s);
    const startupTime = boundState.startup_s > 0 ? `, ${boundState.startup_s.toFixed(3)} s worker startup` : "";
    if (elastic || Object.values(boundState.waited_s).some(value => value > 0)) writeFileSync(log, `\nstep budget: ${execution.toFixed(3)} s execution${startupTime}; admission waits ${JSON.stringify(boundState.waited_s)}; ${progressSummary(boundState)}\n`, { flag: "a" });
    if (owned.overBound) writeFileSync(log, `\n${boundFailure}: stopped through its scope\n`, { flag: "a" });
    let oracleCapture, captureProblem;
    try { oracleCapture = captureCost(step.name, log); } catch (error) {if(isCommandExit(error))throw error; captureProblem = error.message; }
    for(const line of text.split('\n'))if(line.startsWith('check telemetry:'))caseCosts?.errors.push(`${step.name}: ${line}`);
    account();
    // What the step held at most, sampled on the history's basis, per unit:
    // the step, or one token of those it held at that sample (`memory`'s
    // `peak_tokens`; the step's own `peak_tokens` is the most it held at any
    // time, telemetry). `memory_peak_bytes`,
    // the slice's own memory.peak read once its last process had exited, is
    // the exact figure, page cache included.
    const peak = owned.peak?.bytes ?? null, measuredPeak = forecast(step, slots);
    // Its measured peak, its runaway bound, and the processes the kernel
    // killed there (`memory.events`, read as its slice emptied).
    let events = null;
    try { events = scope.memoryEvents(); } catch(__ntsCommandExit) {if(isCommandExit(__ntsCommandExit))throw __ntsCommandExit; /* the slice was never read */ }
    const memory = { peak_bytes: peak, ...(step.elastic ? { peak_tokens: owned.peak?.tokens ?? null } : {}), measured_peak_bytes: measuredPeak ?? null, bound_bytes: scope.workerLimit, supervisor_bound_bytes: scope.limits.max,
      killed: events === null ? null : events.own_oom > 0 ? events.oom_kill : 0,
      // Why the kernel killed any of its processes (step-scope.ts's killCause).
      kill_cause: events === null ? null : killCause(events, ancestorsAtStart, ancestorOoms(host, scope.group)) };
    if (memory.killed > 0) memoryRecord.steps_killed++;
    const extra = { exit: code, signal, wall, cpu, user, sys, cpu_measure:measurement?.cpu_measure,gnu_time:gnuTime,maxrss_kb: maxrss, slots, log, started_at: new Date(started).toISOString(), scope: drained, scope_entry: entered,
      diagnostics:stepDiagnostics, memory, memory_peak_bytes: scope.memoryPeakBytes, ...(diskSummaries.has(step.name) ? { disk: diskSummaries.get(step.name) } : {}), bound_s: bound.seconds, bound_basis: bound.basis,
      bound_cpu_s: cpuBound,
      bound_clock: { execution_s: execution, startup_s: boundState.startup_s, admission_wait_s: boundState.waited_s, cpu_s: boundState.cpu_s, cpu_lost_s: boundState.cpu_lost_s,
        stalled_s: boundState.stalled_s, ...(STEP_CEILING === undefined ? {} : { wall_ceiling_s: STEP_CEILING }) } };
    if (oracleCapture) extra.oracle_capture = oracleCapture;
    if (elastic) Object.assign(extra, { elastic: true, peak_tokens: tok.peak.get(step.name) ?? 0, token_s: Math.round(tok.used.get(step.name) ?? 0) });
    if(testUnits)Object.assign(extra,{test_units:{forecast:testUnits,charge_forecast_bytes:owned.chargeForecast??null,
      cpu_basis:testUnits.missing.length?'safety-allowance':'measured',
      cpu_measure:STEP_CPU_MEASURE,peak_measure:RUST_TEST_PEAK_MEASURE,observed:readRustTestObservations(RUN_DIR)}});
    let instrument;
    try { instrument = readStepInstrument(join(RUN_DIR, `${step.name}.instrument.json`), step.name, RUN_DIR); }
    catch (error) {if(isCommandExit(error))throw error; instrument = { kind: "invalid-instrument", reason: error.message }; }
    if (!instrument && captureProblem) instrument = { kind: "tooling-setup", reason: captureProblem };
    if(!instrument&&step.name==='typescript-oracles'&&code===0&&!signal){
      try{
        typeScriptOracleReference=typeScriptOracleHandoff(join(typeScriptOracleDirectory(env),'results'));
        extra.oracle_reference=typeScriptOracleReference;
      }catch(error){if(isCommandExit(error))throw error;instrument={kind:'tooling-setup',reason:'TypeScript oracle reference publication failed: '+error.message};}
    }
    if(!instrument&&step.name==='program-oracles'&&code===0&&!signal){
      try{programOracleReference=programOracleHandoff(join(programOracleDirectory(env),'results'));extra.oracle_reference=programOracleReference;}
      catch(error){if(isCommandExit(error))throw error;instrument={kind:'tooling-setup',reason:'program oracle reference publication failed: '+error.message};}
    }
    if (cleanupError || spawnError) {
      const reason = cleanupError ?? `step scope launch failed: ${spawnError.message}`;
      finish(step.name, "INSTRUMENT", reason, { ...extra, instrument: { kind: "tooling-cleanup", verdict: "INSTRUMENT", reason } });
    } else if (owned.overBound) {
      const reason = boundFailure;
      finish(step.name, "INSTRUMENT", reason, { ...extra, instrument: { kind: "step-bound", verdict: "INSTRUMENT", reason } });
    } else if (stopping && !instrument && (signal || code !== 0)) {
      // A step stopped with the rest is not run, unless its own instrument
      // (a capture seal that changed, say) says more than the stop does.
      finish(step.name, "NOT RUN", interrupted ? `stopped: ${interrupted}` : "stopped by fail-fast", { ...extra, stopped: true });
    } else if (entryError) {
      finish(step.name, "INSTRUMENT", entryError, { ...extra, instrument: { kind: "tooling-setup", verdict: "INSTRUMENT", reason: entryError } });
    } else if (memory.killed > 0 && (signal || code !== 0) && !instrument) {
      // Killed at its runaway bound: memory, never a verdict about the change.
      const reason = `memory: the kernel killed ${memory.killed} process(es) of the step at its runaway bound of ${gib(memory.bound_bytes)} (measured peak ${measuredPeak === undefined ? "unmeasured" : gib(measuredPeak)}); ${signal ? `killed by ${signal}` : `exit ${code}`}`;
      finish(step.name, "INSTRUMENT", reason, { ...extra, instrument: { kind: "memory-pressure", verdict: "INSTRUMENT", reason } });
    } else if (memory.kill_cause === "machine" && (signal || code !== 0) && !instrument) {
      // Killed by the machine running out, under no cgroup limit: pressure
      // other work made, never a verdict about the change. It runs again.
      const reason = `memory: the kernel killed ${events?.oom_kill ?? 0} process(es) of the step with no cgroup limit reached: the machine ran out of memory; ${signal ? `killed by ${signal}` : `exit ${code}`}`;
      finish(step.name, "INSTRUMENT", reason, { ...extra, instrument: { kind: "memory-pressure", verdict: "INSTRUMENT", reason } });
    } else {
      const {verdict,reason,instrument:outcome}=completedStep(code,signal,text,instrument);
      finish(step.name,verdict,reason,outcome?{...extra,instrument:outcome}:extra);
    }
    await scanned;
    failTreeWrites(step.name);
    recordWorkspaceTestCompiler(step.name);
    auditPending.delete(step.name);
    // A step that ran to its own end, whatever its verdict, measured what it
    // holds; one stopped at its bound or with the run measured only a part.
    // A departed scope's peak is a part, its final counters unread: it adds nothing.
    if (peak > 0 && !owned.overBound && !cleanupError && !spawnError && !drained?.departed && results.get(step.name).verdict !== "NOT RUN") {
      observations.set(step.name, step.elastic ? tokenPeakObservation(owned.peak) : { unit: "step", peak });
    }
    report(step.name);
    if (step.name === "build" && results.get("build").verdict === "PASS") identify();
    if (results.get(step.name).verdict === "FAIL" && FAIL_FAST && !stopping) {
      failFastStep = step.name;
      stop(FAIL_FAST_STOP);
    }
    if (!stopping) schedule();
    else if (running.size === 0 && !admitting && auditPending.size === 0) done();
  };
  child.on("exit", (code, signal) => { void complete(code, signal); });
  child.on("error", error => { void complete(null, null, error); });
}

/** @param {string} why */
function stop(why) {
  if (stopping) { if (why.startsWith("signal")) interrupted = why; return; }
  stopping = true;
  startupAbort.abort(new Error(why));
  interrupted = why;
  // A start that waits in the line is withdrawn: its step is not run.
  admitting?.controller.abort();
  for (const name of pending) finish(name, "NOT RUN", why, { stopped: true });
  pending = [];
  for (const [, r] of fenceFailure ? [] : running) {
    try { r.scope.kill(); }
    catch (error) {if(isCommandExit(error))throw error; scopeCleanup = { state: "error", reason: `cannot cancel ${r.scope.slice}: ${errorText(error)}` }; }
  }
  if (running.size === 0 && !admitting && auditPending.size === 0 && !preparing) done();
}

// **The binaries every step runs are a copy named by their content**, made once
// the build has passed: `<cache>/nts-gate/bin-v2/<sha256>/`. A session relinking
// `target/release/nts` halfway through a run cannot change the compiler between
// two steps. Every step and later run of the same binary therefore uses the
// same immutable executable identity, even when a worktree rebuilds its output.
/** @type {{nts?:string,suite?:string,protocol?:string,planner?:string}} */
const pinned = {};
const PIN_ROOT = gateBinaryPinRoot(env);
/** @type {import('./binary-pins.ts').BinaryPin | undefined} */
let binaryPin;
/** @param {Record<string,string>} paths */
function bindPinnedPaths(paths) {
  pinned.nts=paths.nts;
  pinned.suite=paths['nts-suite'];
  pinned.protocol=paths['nts-test262-protocol'];
  pinned.planner=paths['oracle-plan'];
}
function pinBinaries() {
  const compiler = identities.nts;
  if (!compiler?.sha256 || binaryPin) return;
  // The lease is acquired before any step can receive these paths.
  binaryPin = leaseBinaries({root:PIN_ROOT,hash:compiler.sha256,run:RUN_DIR,binaries:gateBinarySources(ntsBin,suiteBin)});
  bindPinnedPaths(binaryPin.paths);
  compiler.pinned=pinned.nts;
  compiler.pin_lock=binaryPin.timing;
  compiler.bundle={sha256:binaryPin.bundleSha256,members:binaryPin.members};
}

function identify(acquirePin = true) {
  identities.nts = { path: ntsBin, sha256: sha256(ntsBin) };
  identities.nts_suite = { path: suiteBin, sha256: sha256(suiteBin) };
  if (acquirePin) pinBinaries();
}

/** @param {string} name */
function recordWorkspaceTestCompiler(name) {
  if (!testCompiler || !workspaceTestStep(name)) return;
  try {
    const identity = readWorkspaceTestPin(RUN_DIR, name, testCompiler);
    if (identities.nts && (identities.nts.sha256 !== identity.sha256 || identities.nts.bundle?.sha256 !== identity.bundle.sha256))
      throw Error(`${name}: workspace test compiler receipt disagrees with the run's replay pin`);
    identities.nts ??= identity;
  } catch (error) {
    if (isCommandExit(error)) throw error;
    const result = results.get(name);
    if (result?.verdict === "PASS") {
      const reason = errorText(error);
      results.set(name, { ...result, verdict: "INSTRUMENT", reason, instrument: { kind: "tooling-setup", verdict: "INSTRUMENT", reason } });
    }
  }
}

// ---------------------------------------------------------------------------
// The summary: printed on every exit, and written as JSON and TSV.
// ---------------------------------------------------------------------------
function slower() {
  const out = [];
  for (const name of plan) {
    const r = results.get(name);
    const b = BASE.get(name);
    if (!r || !b || r.verdict === "NOT RUN") continue;
    // CPU when both sides have it, wall otherwise. Twice the baseline and a
    // minute more is the warning; a step that took 3 s instead of 1 s is not.
    const kind = r.cpu_measure===b.cpu_measure && r.cpu !== undefined && b.cpu > 0 ? "cpu" : "wall";
    const now = kind === "cpu" ? r.cpu : r.wall;
    const was = kind === "cpu" ? b.cpu : b.wall;
    if (now >= 2 * was && now - was >= 60) out.push({ name, kind, now, was, ratio: now / was });
  }
  return out;
}

function done(){
  if (summaryWritten) return;
  summaryWritten=true;
  // Nothing runs: a step still waiting for disk stops waiting, and a
  // temporary no drained step removed (one whose start failed) is removed.
  if (diskRead) clearTimeout(diskRead);
  for (const name of [...diskAdmissions.keys()]) {
    try { releaseDisk(name); } catch (error) { if (isCommandExit(error)) throw error; process.stderr.write(`${name}: its disk was not released: ${errorText(error)}\n`); }
  }
  finishRun();
}

/** The same terminal verdict governs diagnostic retention and reporting.
 * @param {unknown[]} failures
 */
function runIsGreen(failures=[]) {
  return !failures.length&&!interrupted&&!diagnosticsFailure&&scopeCleanup.state==='complete'&&(treeAudit?.clean??true)&&
    (!TIME_STRICT||!slower().some(s=>results.get(s.name)?.verdict==='PASS'))&&
    plan.every(name=>{const row=results.get(name);return row?.verdict==='PASS'||row?.verdict==='SKIPPED'&&skipPolicy(name,row.reason)!==undefined;});
}

async function writeSummary() {
  if (!identities.nts) {
    if (testCompiler) identities.nts = { path: testCompiler, sha256: null };
    else identify(false);
  }
  identities.node = process.version;
  for (const name of plan) if (!results.has(name)) finish(name, "NOT RUN", interrupted ?? "never scheduled", interrupted ? { stopped: true } : {});
  await treeAudit?.scan();
  // The last listing is in: the walker's thread is done.
  if (treeWalker) {
    treeWalker.stop();
    try { await treeWalker.closed; } catch (error) { if (isCommandExit(error)) throw error; process.stderr.write(`tree audit: ${String(error)}\n`); }
  }
  for (const name of treeAudit?.unclaimed() ?? []) failTreeWrites(name);
  holdUnaudited();

  const slow = slower();
  if (TIME_STRICT) {
    for (const s of slow) {
      const r = results.get(s.name);
      if (r.verdict === "PASS") { r.verdict = "FAIL"; r.reason = `${s.ratio.toFixed(1)}x its baseline ${s.kind} time`; }
    }
  }
  const counts = { PASS: 0, FAIL: 0, INSTRUMENT: 0, SKIPPED: 0, "NOT RUN": 0 };
  const red = [];
  for (const name of plan) {
    const r = results.get(name);
    counts[r.verdict]++;
    if (r.verdict === "PASS") continue;
    if (r.verdict === "SKIPPED" && skipPolicy(name, r.reason)) { r.accepted = true; continue; }
    red.push(name);
  }
  const oracleSetup=terminalOracleSetup??null;
  const temporary = temporaryDisposition ?? {path:env.TMPDIR,state:fenceFailure
    ?"kept for the named run temporary backstop":"kept: temporary lifetime did not close"};
  process.stderr.write(`gate tmp: ${temporary.state}: ${temporary.path}\n`);
  const wall = (Date.now() - startedAt) / 1000;
  const costsSummary = await caseCosts?.summary(plan.map(name => ({ name, ...results.get(name) }))) ?? { version: 1, status: "unavailable" };
  if('steps' in costsSummary)for(const name of plan){
    const phases=costsSummary.steps[name]?.census_phases;
    if(phases)results.get(name).phases=phases;
  }

  /** @type {string|null} */
  let reportFailure = null;
  /**
   * Report a required write as a run failure. Keep the step verdicts they
   * earned, and write whatever evidence is still possible.
   * @param {string} operation
   * @param {()=>void} write
   */
  const writeReport = (operation, write) => {
    try { write(); return true; }
    catch (error) {
      if (isCommandExit(error)) throw error;
      const reason = `gate report: could not ${operation}: ${errorText(error)}`;
      reportFailure ??= reason;
      // Older summary readers use interrupted when there is no other stop.
      interrupted ??= reason;
      process.stderr.write(reason + "\n");
      return false;
    }
  };
  if (RECORD_TIMES) writeReport(`record times in ${TIMES_FILE}`, recordTimes);
  try { recordRunHistory(); }
  catch (error) {
    if (isCommandExit(error)) throw error;
    process.stderr.write(`scheduling history unavailable: ${errorText(error)}\n`);
  }
  writeReport("write summary.tsv", () => writeFileSync(
    join(RUN_DIR, "summary.tsv"),
    ["step\tverdict\twall_s\tcpu_s\tslots\treason"]
      .concat(plan.map((n) => { const r = results.get(n); return [n, r.verdict, r.wall?.toFixed(1) ?? "", r.cpu?.toFixed(1) ?? "", r.slots ?? "", r.reason ?? ""].join("\t"); }))
      .join("\n") + "\n",
  ));
  const summary = {
    schema: 1,
    diagnostics:diagnostics?.report()??{version:1,state:"incomplete",error:diagnosticsFailure??"host observations did not start"},
    cpu_measure:STEP_CPU_MEASURE,
    environment: normalized.report,
    temporary,
    oracle_setup: oracleSetup,
    fail_fast: FAIL_FAST,
    ...(failFastStep === undefined ? {} : { fail_fast_step: failFastStep }),
    scope_execution: true,
    scope_cleanup: scopeCleanup,
    scope_root: scopes ? { slice: scopes.slice, group: scopes.group } : null,
    started: new Date(startedAt).toISOString(),
    wall_s: wall,
    root: ROOT,
    // What the steps wrote inside the tree that no single step is proved to
    // have written, and how long each listing took (tree-writes.ts).
    tree_writes: treeAudit ? { excluded: treeAudit.excluded, shared: treeAudit.shared, known: treeAudit.known, failure: treeAudit.failure ?? null, walks_ms: treeAudit.walksMs, walks: treeAudit.walks } : null,
    identities,
    budget: { slots: SLOTS, frontends: FRONTENDS },
    // The run's memory: its rank, its registration in the machine's line,
    // the most it held, how long its step starts waited in the line, and the
    // steps with no measured peak in this target's history.
    memory: { priority: PRIORITY, job: runJob?.id ?? launcherJob ?? null, capacity_bytes: capacity, ...memoryRecord,
      history: HISTORY_FILE, unmeasured: unmeasured() },
    requested: plan,
    accept_skip: [...ACCEPT_SKIP],
    steps: plan.map((name) => ({ name, ...results.get(name) })),
    slower: slow,
    case_costs: costsSummary,
    oracle_calls: dependencyCalls(null, running.size === 0 && results.size === plan.length),
    oracle_owners: terminalOwnerCalls ?? ownerCalls(undefined, running.size === 0 && results.size === plan.length),
  };
  const publishSummary = () => writeReport("write summary.json", () => writeFileSync(
    join(RUN_DIR, "summary.json"), JSON.stringify({ ...summary, verdict: runIsGreen() ? "green" : "red", interrupted,
      ...(reportFailure === null ? {} : { report_failure: reportFailure }) }, null, 2) + "\n",
  ));
  if (publishSummary() && !writeReport("update the latest run link", () => {
    const latest = join(dirname(RUN_DIR), "latest");
    // Runs can share this parent. Replacing the link in one rename keeps
    // another publisher from turning a successful report into EEXIST.
    const pending = latest + "." + randomUUID();
    symlinkSync(RUN_DIR, pending);
    try { renameSync(pending, latest); }
    finally { rmSync(pending, { force: true }); }
  })) publishSummary();
  const green = runIsGreen();
  const lines = [];
  lines.push("");
  lines.push(color(1, "gate summary") + `  ${identities.commit ?? "?"}${identities.dirty ? ` +${identities.dirty} uncommitted` : ""}  nts ${identities.nts?.sha256?.slice(0, 12) ?? "missing"}`);
  for (const name of plan) {
    const r = results.get(name);
    const tag = { PASS: color(32, "PASS    "), FAIL: color(31, "FAIL    "), INSTRUMENT: color(33, "INSTRUMENT"), SKIPPED: color(33, "SKIPPED "), "NOT RUN": color(33, "NOT RUN ") }[r.verdict];
    const t = r.wall !== undefined ? `${String(Math.round(r.wall)).padStart(6)}s` : "       ";
    const c = r.cpu !== undefined ? ` cpu ${String(Math.round(r.cpu)).padStart(6)}s` : "";
    const host = r.verdict === "SKIPPED" && BY_NAME.get(name).host ? ` (needs ${BY_NAME.get(name).host})` : "";
    const how = r.verdict === "SKIPPED" ? (r.accepted ? `  [accepted: ${skipPolicy(name, r.reason)}]` : `  [red; NTS_GATE_ACCEPT_SKIP=${name} accepts it]`) : "";
    const why = r.verdict === "PASS" ? "" : `  ${r.reason}${host}${how}`;
    lines.push(`  ${tag} ${name.padEnd(24)}${t}${c}${why}`);
  }
  for (const s of slow) {
    lines.push(color(31, `  SLOWER   ${s.name.padEnd(24)} ${s.kind} ${Math.round(s.now)}s, ${s.ratio.toFixed(1)}x its baseline of ${Math.round(s.was)}s (tooling/gate/times.tsv)`));
  }
  if (memoryRecord.steps_killed) lines.push(`  memory: ${memoryRecord.steps_killed} step(s) killed at their runaway bounds`);
  lines.push(`  ${plan.length} requested: ${counts.PASS} PASS, ${counts.FAIL} FAIL, ${counts.INSTRUMENT} INSTRUMENT, ${counts.SKIPPED} SKIPPED, ${counts["NOT RUN"]} NOT RUN in ${Math.round(wall)}s  (slots ${SLOTS}, memory ${gib(memoryRecord.peak_bytes)} at most at ${PRIORITY} rank, ${Math.round(memoryRecord.waited_s)}s waited in the line, frontends ${FRONTENDS})`);
  if (FAIL_FAST) lines.push(color(33, "  NTS_GATE_FAIL_FAST: the first FAIL stopped the rest; they are NOT RUN, not passed"));
  lines.push(`  logs: ${RUN_DIR}`);
  for (const name of red) {
    const r = results.get(name);
    if (r.verdict === "FAIL") lines.push(`${color(31, "FAILED")}: ${name}`);
    else lines.push(`${color(31, r.verdict)}: ${name} -- ${r.reason}`);
  }
  for (const line of treeAudit ? knownWriteLines(treeAudit) : []) lines.push(color(33, line));
  for (const line of treeAudit ? sharedWriteLines(treeAudit) : []) lines.push(color(31, line));
  if (interrupted) lines.push(`  gate interrupted: ${interrupted}`);
  lines.push(green ? `\n${color(32, "green")}` : `\n${color(31, "red")}`);

  process.exitCode = interrupted && interrupted.startsWith("signal") ? 130 : green ? 0 : 1;
  return lines.join("\n") + "\n";
}

function recordRunHistory() {
  const rust = results.get("tests");
  // A tests step whose slice departed with the run was not measured to its end.
  const rustMeasured = !rust?.scope?.departed;
  const charge = rust?.memory?.peak_bytes;
  const test = rust?.test_units;
  let rustTestCharge;
  if (rustMeasured && test && rustTests && charge > 0 && (rust.verdict === "PASS" || rust.verdict === "FAIL") && rust.signal === null) {
    const forecast = test.charge_forecast_bytes;
    const miss = forecast !== null && charge > forecast;
    const train = rust.verdict === "PASS" && !interrupted && Boolean(identities.commit) &&
      identities.dirty === 0 && scopeCleanup.state === "complete";
    if (train || miss) rustTestCharge = { run: RUN_DIR, targets: rustTests, width: test.forecast.width, peak: charge, forecast, train };
    if (miss) {
      process.stderr.write(`memory: Rust test forecast miss: width ${test.forecast.width}, forecast ${forecast} B, actual ${charge} B, targets ${rustTests.join(" ")}\n`);
    }
  }
  if (normalized.report.canonical) {
    // A narrowed step's peaks go under its own key (`historyKey`).
    const warning = writeCostHistory(HISTORY_FILE, { steps: plan.filter(name=>name!=='tests').map(name => {
      const r = results.get(name);
      return { name: historyKey(name, NARROWED), verdict: r.verdict, cpu: r.cpu, cpu_measure:r.cpu_measure,memory: observations.get(name) };
    }),rustTests:rustMeasured&&(rust?.verdict==='PASS'||rust?.verdict==='FAIL')?rust.test_units?.observed:undefined, rustTestCharge }, CPU_HISTORY)
      ?? shareHistory(lineDir(env), HISTORY_FILE);
    if (warning) process.stderr.write(`scheduling history unavailable: ${warning}\n`);
  }
}

function recordTimes() {
  const merged = new Map(BASE);
  for (const name of wholeSteps(plan,env)) {
    const r = results.get(name);
    if (r.verdict !== "PASS" || r.wall === undefined) continue;
    merged.set(name, { wall: r.wall, cpu: r.cpu ?? 0, slots: r.slots,cpu_measure:r.cpu_measure });
  }
  const head = [
    "# Per-step cost on a healthy run: step, wall s, cpu s, slots, CPU measure.",
    "# CPU trends compare only matching measures. run.mjs orders steps by wall and warns when",
    "# a step's cpu is 2x this and a minute more. Rewrite with NTS_GATE_RECORD_TIMES=1",
    `# on a run you have checked is healthy. Last written at ${identities.commit ?? "?"}.`,
  ];
  const rows = STEPS.filter((s) => merged.has(s.name)).map((s) => {
    const t = merged.get(s.name);
    return [s.name, t.wall.toFixed(1), (t.cpu ?? 0).toFixed(1), t.slots ?? "",t.cpu_measure].join("\t");
  });
  writeFileSync(TIMES_FILE, head.concat(rows).join("\n") + "\n");
  process.stdout.write(`  times written to ${TIMES_FILE}\n`);
}

// **One gate per tree.** Steps write fixed paths under the tree's `target/`
// (`gate-profile`, `node`, `memory`, `sweep-jvm`, the interop outputs), so
// two runs in one tree overwrite each other's evidence --
// `addons` rebuilding `target/node/*.node` under another run's `divergence`.
// The lock names the run holding it; a lock whose process is gone is stale and
// taken over.
const LOCK = treeRunLockPath(ROOT);
function takeTreeLock() {
  mkdirSync(dirname(LOCK), { recursive: true });
  for (let attempt = 0; attempt < 2; attempt++) {
    try {
      writeFileSync(LOCK, `${process.pid} ${RUN_DIR}\n`, { flag: "wx" });
      releaseTreeLock=()=>{
        try { if (readFileSync(LOCK, "utf8").startsWith(`${process.pid} `)) rmSync(LOCK, { force: true }); } catch(__ntsCommandExit) {if(isCommandExit(__ntsCommandExit))throw __ntsCommandExit;}
      };
      return;
    } catch (e) {if(isCommandExit(e))throw e;
      if (e.code !== "EEXIST") throw e;
      const owner = liveTreeRunLock(LOCK);
      if (owner) usage(`another gate (pid ${owner.pid}, logs ${owner.run}) is running in this tree; its steps write the same target/ paths`);
      rmSync(LOCK, { force: true });
    }
  }
  usage(`could not take ${LOCK}`);
}

// ---------------------------------------------------------------------------
// Main.
// ---------------------------------------------------------------------------
runAsCommand(import.meta.url,async()=>{
try{
// **A run whose output nobody reads any more stops**, as SIGPIPE stops a
// pipeline's writer: whoever started it has gone. Its writes then fail
// (EPIPE), and an error left to the handler below would be reported to the
// same dead stderr, fail again, and be reported again: a run spinning on its
// own errors, holding a core for good and never reaching its SIGTERM handler.
// The run's own files, its logs and summary, are still written.
let outputGone = false;
for (const stream of [process.stdout, process.stderr]) {
  stream.on("error", (error) => {
    if (outputGone) return;
    outputGone = true;
    stop(error.code === "EPIPE" ? "its output has no reader" : `its output cannot be written: ${error.code ?? error.message}`);
  });
}
checkTable();
plan = requested();
if (standalone && (plan.includes("records") || plan.includes("test-host"))) {
  assignOwnedValues(env, standaloneAcceptedBase(ROOT, env));
}
if (plan.includes("tooling")) {
  const {listed,deferred} = collectorArguments([], env);
  toolingCompiler = toolingNeedsCompiler(listed.length ? listed : null, deferred);
}
const plannedRows = plan.map(name => ({ name, nts: usesCompiler({ name, nts: BY_NAME.get(name)?.nts }) }));
/** @type {string|undefined} */
const preparedCompiler = JSON.parse(env[ENVIRONMENT_CONTEXT] ?? 'null')?.owned[PREPARED_COMPILER];
if (preparedCompiler !== undefined) assignOwnedValues(env, {[PREPARED_COMPILER]: undefined});
testCompiler = preparedCompiler === undefined
  ? workspaceTestCompiler(plannedRows, env, ROOT, normalized.report.experiments, target)
  : undefined;
ntsBin = testCompiler ?? resolve(env.NTS_BIN ?? join(target, "release/nts"));
suiteBin = resolve(env.NTS_SUITE_BIN ?? join(dirname(ntsBin), "nts-suite"));
if(plan.includes('tests')){
  try{rustTests=rustTestSelection(env,()=>cargoRuntimeTargets(ROOT).filter(row=>row.unitTests).map(row=>row.source));}
  catch(error){if(isCommandExit(error))throw error;process.stderr.write('tests scheduling: target inventory unavailable; using the safety allowance and the unmeasured bound: '+String(error)+'\n');}
}
takeTreeLock();
// Reports and the tree lock outlive the broker, all workers and the run's line registration.
registerCommandCloser('gate run report '+RUN_DIR,{
  close:async({failures})=>{
    if(fenceFailure){
      const fault=reportCommandFailure(fenceFailure);
      scopeCleanup={state:'error',reason:[errorText(fenceFailure),...(fault===fenceFailure?[]:[errorText(fault)]),...failures].join('; ')};
    }else if(failures.length)scopeCleanup={state:'error',reason:failures.join('; ')};
    let report;
    try{report=await writeSummary();}finally{releaseTreeLock();}
    process.stdout.write(report);
  },
});
const manager = ownUserManagerPeer(env);
registerCommandCloser('gate user manager '+RUN_DIR,{close:async()=>{await manager.close();}});
registerCommandCloser('gate run resources '+RUN_DIR,{
  cancel:reason=>{
    const why=reason.kind==='signal'? `signal ${reason.signal}`:`runner crashed: ${reason.error instanceof Error?reason.error.message:String(reason.error??'command failed')}`;
    if(reason.kind==='signal'){
      // systemd signals the service's main process and sweeps its cgroup in
      // one manager operation. Its next reply comes after that sweep.
      try{manager.fence();}
      catch(error){
        if(isCommandExit(error))throw error;
        fenceFailure=error instanceof ToolingInstrumentError?error:new ToolingInstrumentError('tooling-cleanup',errorText(error),{cause:error});
        managerCleanup.abort(fenceFailure);
        scopeCleanup={state:'error',reason:errorText(fenceFailure)};
        tok.cancel();stop(why);
        diagnostics?.interrupt(fenceFailure);
        return;
      }
    }
    tok.cancel();
    stop(why);
  },
  close:async()=>{
    if(!summaryWritten)stop('command completed before the gate finished');
    await startupClosed;await runClosed;
    admitting?.controller.abort();clearInterval(costClock);clearInterval(memoryClock);
    /** @type {unknown[]} */
    const failures=[];
    try{tok.close();}catch(error){if(isCommandExit(error))throw error;failures.push(error);}
    try{await tok.closed;}catch(error){if(isCommandExit(error))throw error;failures.push(error);}
    await caseMemory.joinRegistrations();
    if(checkStream){
      try{await checkStream.close();}catch(error){if(isCommandExit(error))throw error;caseCosts?.errors.push(`check telemetry close: ${String(error)}`);}
      caseCosts?.errors.push(...checkStream.errors);
    }
    try{diagnostics?.close();}catch(error){if(isCommandExit(error))throw error;diagnosticsFailure=String(error);failures.push(error);}
    try{if(resolutionSession)await closeNodeResolutionSession(resolutionSession);}catch(error){if(isCommandExit(error))throw error;failures.push(error);}
    try{await resolutionClosed;}catch(error){if(isCommandExit(error))throw error;failures.push(error);}
    // The gate run's peak and its cache-inclusive cgroup memory.peak are
    // evidence in the line's log. The landing owner (landing/run.ts) writes
    // the whole-landing peak that sizes the landing slice's protection.
    if(scopes){
      /** @type {number | null} */
      let peak=null;
      const logReport=(/** @type {string} */ line)=>process.stderr.write(`run.mjs: ${line}\n`);
      const dir=runJob?.dir??lineDir(env);
      try{peak=host.cgroupMemoryPeak(scopes.group);}
      catch(error){if(isCommandExit(error))throw error;}
      try{
        runPeaks?.sample();
        const held=runPeaks?.peakBytes()??null;
        if(held!==null)recordRunPeak(dir,PRIORITY,`gate run ${RUN_DIR}`,held,peak,logReport);
        runPeaks?.pressure(dir,runJob?.id??RUN_DIR,"end",logReport);
      }catch(error){if(isCommandExit(error))throw error;}
    }
    try{if(runJob)leaveStarted(runJob.dir,runJob.id);}catch(error){if(isCommandExit(error))throw error;failures.push(error);}
    // The named unit and its backstop retain kernel cleanup authority when
    // the fence failed. The runner still joins each of its local owners.
    try{if(!fenceFailure)scopes?.close();}catch(error){if(isCommandExit(error))throw error;failures.push(error);}
    try{binaryPin?.release();}catch(error){if(isCommandExit(error))throw error;failures.push(error);}
    const setupLog=join(RUN_DIR,"oracle-setup.log");
    try{if(!existsSync(setupLog))writeFileSync(setupLog,"");terminalOracleSetup=captureCost(null,setupLog);}
    catch(error){if(isCommandExit(error))throw error;terminalOracleSetup={ownerStep:null,instrument:{kind:"tooling-setup",reason:String(error)}};}
    terminalOwnerCalls=ownerCalls(undefined,running.size===0&&results.size===plan.length);
    try{if(temporaryLifetime&&!fenceFailure)temporaryDisposition=temporaryLifetime.close(runIsGreen(failures));}catch(error){if(isCommandExit(error))throw error;failures.push(error);}
    if(failures.length===1)throw failures[0];
    if(failures.length)throw new AggregateError(failures,'gate run resources failed to close');
  },
});
mkdirSync(RUN_DIR, { recursive: true });
const temporaryHome=env.HOME,temporaryContext=env[ENVIRONMENT_CONTEXT];
if(!temporaryHome)throw Error('gate temporary handoff is missing HOME');
if(!temporaryContext)throw Error('gate temporary handoff is missing '+ENVIRONMENT_CONTEXT);
const adoptedTemporary=normalized.temporary.creation?undefined:adoptPreparedRunTemporary(normalized.temporary,RUN_DIR,temporaryHome);
if(adoptedTemporary){
  normalized.temporary=adoptedTemporary;
  // Creation authority is a launcher handoff, separate from oracle identity.
  // Every child must borrow this token instead of adopting the root again.
  env[ENVIRONMENT_CONTEXT]=JSON.stringify({...JSON.parse(temporaryContext),temporary:adoptedTemporary});
}
temporaryLifetime=ownRunTemporary(normalized.temporary,env,host);
if(adoptedTemporary){
  const line=`gate tmp: adopted pre-lifetime launcher temporary: run=${RUN_DIR} path=${adoptedTemporary.path} dev=${adoptedTemporary.dev} ino=${adoptedTemporary.ino} parent_dev=${adoptedTemporary.creation.parentDev} parent_ino=${adoptedTemporary.creation.parentIno}\n`;
  appendFileSync(join(RUN_DIR,'temporary.log'),line);process.stderr.write(line);
}
lifecycle = new RunLifecycleFeed(RUN_DIR);
try{
  diagnostics=new RunDiagnostics({host,sourceRun:RUN_DIR,startedAt:host.wallNow(),
    emit:row=>appendFileSync(join(RUN_DIR,'diagnostics.jsonl'),JSON.stringify(row)+'\n'),
    log:line=>process.stderr.write(line+'\n'),
    failed:error=>{diagnosticsFailure=String(error);stop(`host observation: ${error}`);}});
  diagnostics.start();
}catch(error){if(isCommandExit(error))throw error;diagnosticsFailure=String(error);}
caseCosts = new CaseCosts(RUN_DIR);
try{checkStream=new CheckStream(caseCosts.root,normalized.temporary.path);await checkStream.ready;}
catch(error){if(isCommandExit(error))throw error;caseCosts.errors.push(`check telemetry unavailable: ${String(error)}`);}
recordPoolState();
caseCosts.preparePhases(plan,env);
identities.commit = git("rev-parse", "HEAD");
const dirty = git("status", "--porcelain", "--untracked-files=no");
identities.dirty = dirty === null ? null : dirty.split("\n").filter(Boolean).length;
let doctestSetupFailure;
let countSetupFailure;
let preparedCompilerFailure;
if (preparedCompiler !== undefined) {
  try {
    if (plan.includes("build")) throw Error("the runner also selected build");
    const {paths,receipt} = verifyPreparedCompiler(preparedCompiler, PIN_ROOT);
    bindPinnedPaths(paths);
    identities.nts = {path: ntsBin, pinned: receipt.pinned, sha256: receipt.sha256, pin_lock: receipt.pin_lock, bundle: receipt.bundle};
    identities.nts_suite = {path: suiteBin, sha256: receipt.bundle.members["nts-suite"] ?? null};
  } catch (error) {
    if (isCommandExit(error)) throw error;
    preparedCompilerFailure = "prepared compiler handoff: " + errorText(error);
    identities.nts = {path: ntsBin, sha256: null};
    identities.nts_suite = {path: suiteBin, sha256: null};
  }
}
if(countCommit!==undefined){
  const harness = git('-C',resolve(HARNESS,'../..'),'rev-parse','HEAD');
  const recipe = sha256(BUILD);
  if(identities.commit!==countCommit || identities.dirty!==0)
    countSetupFailure=`native counts held: expected a clean checkout of ${countCommit}, found ${identities.commit ?? 'no commit'} with ${identities.dirty ?? 'unknown'} tracked edits`;
  else if(!harness || !recipe)countSetupFailure='native counts held: the controller build recipe has no identity';
  else identities[countMode === '--count-seed' ? 'count_seed' : 'count_probe']={commit:countCommit,harness,build_recipe_sha256:recipe};
}
if(!preparedCompilerFailure&&plan.includes('doctests')){
  try{
    const receipt=await prepareGateDoctests(plan,env,RUN_DIR,target,ROOT,startupAbort.signal);
    assignOwnedValues(env,{NTS_DOCTEST_PREPARATION:receipt});
  }catch(error){if(isCommandExit(error))throw error;doctestSetupFailure=String(error);}
}
// The workspace test step pins its compiler after Cargo refreshes it.
if (!countSetupFailure && !plan.includes("build") && !testCompiler && preparedCompiler === undefined) identify();
// **Every setting that changes how hard a step runs, at the top of the log.**
// On 2026-10-06 a wrapper exported NTS_JOBS=1-2 and RUST_TEST_THREADS=1-2 and
// the logs never said so: `tests` took 690 s instead of 450 and `test262-cases`
// 776 s instead of 363, and the difference read as the compiler.
function settings() {
  // Report only classified values, never arbitrary discarded launcher data.
  const packet=env[ENVIRONMENT_CONTEXT];
  if(!packet)throw new ToolingInstrumentError('tooling-setup','gate settings lost the canonical environment');
  const context = JSON.parse(packet);
  const values = {...normalized.report.host,...normalized.report.ambient,...context.owned};
  const lines = Object.keys(values).sort().map(k => `    ${k}=${values[k] ?? "<unset>"}`);
  let cgroup = "";
  try {
    const path = host.ownCgroup();
    const read = (f) => host.cgroupText(path, f).trim();
    cgroup = `  cgroup ${path}: memory.max ${read("memory.max")}, memory.high ${read("memory.high")}, cpu.max ${read("cpu.max")}\n`;
  } catch(__ntsCommandExit) {if(isCommandExit(__ntsCommandExit))throw __ntsCommandExit;}
  // The reading the machine's line decides by.
  let memory = "memory unread";
  try { const m = host.memory(); memory = `${(m.totalBytes / GiB).toFixed(1)}G total, ${(m.availableBytes / GiB).toFixed(1)}G available`; } catch(__ntsCommandExit) {if(isCommandExit(__ntsCommandExit))throw __ntsCommandExit;}
  return `  machine: ${cores} cores, ${memory}, load ${readFileSync("/proc/loadavg", "utf8").split(" ").slice(0, 3).join(" ")}\n` +
    cgroup + `  environment:\n${lines.join("\n")}\n`;
}
// The run's scopes and its registration come before anything of it runs:
// every step's slice is under the run's own, and the run's entry in the
// machine's line is measured as that slice. Without either, no step can run.
let setupFailure=preparedCompilerFailure??countSetupFailure??doctestSetupFailure, dependencySealFailure;
try { if(!setupFailure&&!stopping)scopes = new GateScopes(env, { rank: PRIORITY, ownerFile: join(ROOT, "target/gate-scope-owner.json"), manager:manager.slice, managerCleanup:managerCleanup.signal }); }
catch (error) {if(isCommandExit(error))throw error; setupFailure = `step scope setup failed: ${error.message}`; }
if(diagnosticsFailure)setupFailure=`host observation setup failed: ${diagnosticsFailure}`;
if(!setupFailure&&scopes){
  try{diagnostics?.attachWorkers(scopes.pressureEndpoint());}catch(error){if(isCommandExit(error))throw error;diagnosticsFailure=String(error);setupFailure=`host observation setup failed: ${error}`;}
}
if (!setupFailure) {
  try {
    registerRun();
    if (scopes) {
      runPeaks = new RunPeakSampler(host, PRIORITY, scopes.group);
      runPeaks.sample();
      runPeaks.pressure(runJob?.dir ?? lineDir(env), runJob?.id ?? RUN_DIR, "start", (line) => process.stderr.write(`run.mjs: ${line}\n`));
    }
  }
  catch (error) {if(isCommandExit(error))throw error; if (!stopping) setupFailure = error.message; }
}
// Only a run with a step that may use the oracle captures and seals its
// dependencies: a treeOnly row declares that its step uses none.
const oracleRun = plan.some(name => !BY_NAME.get(name)?.treeOnly);
if (!setupFailure && !stopping && oracleRun) {
  try { normalized = await sealOracleRun(normalized,startupAbort.signal,(session,closed)=>{resolutionSession=session;resolutionClosed=closed;}); env = normalized.env; }
  catch (error) {if(isCommandExit(error))throw error; dependencySealFailure = error; }
}
if (!stopping && !setupFailure && !dependencySealFailure) {
  tokenAddr = await tok.start();
  if (!tokenAddr) process.stderr.write("run.mjs: no token server; elastic steps run at fixed slot counts\n");
}
if (!stopping && !setupFailure && !dependencySealFailure) {
  pending = order(plan);
  // The tree's tracked files: an excused write to one is still named (tree-writes.ts).
  // A tree that is no checkout of its own tracks nothing; a checkout that cannot
  // list its files fails the audit. The baseline is listed while the run still
  // prepares, so no step can start before it.
  const tracked = existsSync(join(ROOT, ".git"))
    ? spawnSync("git", gitArguments(["-C", ROOT, "ls-files", "-z"]), { encoding: "utf8", maxBuffer: 256 * 1024 * 1024 }) : null;
  // A walker that cannot start leaves the audit unable to list: it holds the run.
  try { treeWalker = startTreeWalker(env, line => process.stderr.write(`${line}\n`)); }
  catch (error) { if (isCommandExit(error)) throw error; process.stderr.write(`tree audit: its walker did not start: ${String(error)}\n`); }
  const walker = treeWalker;
  treeAudit = new TreeWriteAudit(ROOT, { excluded: sanctionedOutputs(ROOT, target),
    lister: walker ? (root, excluded) => walker.list(root, excluded) : async () => { throw new TreeAuditError("the tree audit's walker did not start"); },
    tracked: tracked === null ? new Set() : tracked.status === 0 ? new Set(tracked.stdout.split("\0").filter(Boolean))
      : { error: `git ls-files ${tracked.error ? tracked.error.message : `exited ${tracked.status}: ${tracked.stderr.trim()}`}` } });
  await treeAudit.begin();
}
preparing = false;
// The run now says what waits to start in its line: its key's figure no longer stands for it.
publishToCome();
process.stdout.write(
  `gate: ${plan.length} step(s), ${SLOTS} slots, starts in the machine's line at ${PRIORITY} rank, ${FRONTENDS} frontends; logs in ${RUN_DIR}\n` +
    `  nts ${ntsBin}${pinned.nts ? ` (run as ${pinned.nts})` : ""}\n` + settings() +
    `  steps: ${plan.join(" ")}\n` +
    (oracleRun ? "" : "  oracle: not captured; every requested step is treeOnly\n") +
    `  memory measured in ${HISTORY_FILE}` + (unmeasured().length
      ? `; unmeasured there, bounded by the widest step's share of the machine: ${unmeasured().join(" ")}\n` : "\n"),
);
if (stopping) {
  done();
} else if (setupFailure) {
  for (const name of plan) finish(name, "INSTRUMENT", setupFailure, { instrument: { kind: "tooling-setup", verdict: "INSTRUMENT", reason: setupFailure } });
  done();
} else if (dependencySealFailure) {
  const {verdict,reason,instrument}=failedParentCapture(dependencySealFailure);
  for (const name of plan) finish(name,verdict,reason,{instrument});
  done();
} else {
  schedule();
}
await runClosed;
return Number(process.exitCode??0);
}finally{preparing=false;finishStartup();}
});
