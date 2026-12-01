#!/usr/bin/env node
import {gitArguments} from "./git-arguments/main.ts";
import {CheckStream} from './check-stream.ts';
import {liveTreeRunLock,treeRunLockPath} from './tree-run-lock.ts';
import {exitCommand,isCommandExit,registerCommandCloser,runAsCommand} from '../differential/command-entry/main.ts';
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
// verdicts arrive in the first minutes. Memory comes from the machine's memory
// ledger: the run holds one reservation, which grows as its steps and tokens
// need it -- each by what its history measured -- and shrinks as they end (see
// "Memory").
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
//   NTS_MEMORY_HANDOVER   a reservation the run takes over as its own is
//                         admitted: the landing build's, given by the landing
//                         check's code, so nothing is admitted between them.
//                         The run consumes it: no step is handed it
//   NTS_MEMORY_RESERVATION the reservation the run was started inside (an
//                         admit.ts job's, an outer gate step's): the run holds
//                         its own, and draws on that one's unused part first
//
// Set by this file for each step (a step reads them; nobody sets them by hand):
//   NTS_GATE_JOBS         the workers it may run
//   NTS_GATE_TOKENS       127.0.0.1:<port> of the token pool (elastic steps)
//   NTS_GATE_TOKEN_HELD=1 a fixed step: its tools must not ask for tokens
//   NTS_GATE_STEP         the step's name, sent with each token request
//   NTS_MEMORY_RESERVATION the run's reservation: a tool in the step that
//                         reserves memory runs inside it and asks for nothing
//   NTS_GATE_STEP_MEMORY_BYTES what its tools size their workers by: its grant
//                         at its full width and the hard bound above it, never
//                         below one census worker's own cap; the step's slice
//                         holds it to its live grant
//   NTS_GATE_COSTS_DIR    the run's history and cost files (<target>/gate-costs,
//                         unless the launcher's code owns another, as a test does)

import {gateBinaryPinRoot, gateBinarySources, NATIVE_COUNTS_STEP, PREPARED_COMPILER,
  pinBinaries as leaseBinaries, verifyPreparedCompiler} from "./binary-pins.ts";
import {RunDiagnostics} from "./run-diagnostics.ts";
import {clippyTarget} from "./build-targets.ts";
import {HostObservationError,reportMemoryFailure,sampleCgroup} from "./host-observations.ts";
import {ToolingInstrumentError, completedStep, failedParentCapture, readStepInstrument} from "./step-result.ts";
import {acceptsLegacyNativeCountsSkip} from "./verdict-policy.ts";
import {GateScopes, ancestorOoms, killCause} from "./scopes/step-scope.ts";
import {recordRunPeak,RunPeakSampler} from "./live-admission.ts";
import {rustTestSelection,wholeSteps} from "./narrowed-steps.ts";
import {RESERVATION_PER_PEAK, partsToCome, peakReservation, historyFile, elasticHeldBytes, inheritedStepWork, machineShare, orderStepStarts, phaseReservation, readCostHistory, readPreviousStepCpu, rustTestForecast, stepCpu, unitReservation, unmeasuredLimit, usableWidth, writeCostHistory} from "./step-scheduling.ts";
import {readRustTestObservations,RUST_TEST_PEAK_MEASURE} from './rust-test-measurement.ts';
import {cargoRuntimeTargets} from './cargo-inputs.ts';
import {readWorkspaceTestPin, workspaceTestCompiler, workspaceTestStep} from './test-profile.ts';
import {collectorArguments, toolingNeedsCompiler} from './tooling-discovery.ts';
import {STEP_PHASE_CHANNEL, StepPhaseChannel} from "./step-phase.ts";
import {STEP_SUCCESSORS} from "./step-successors.ts";
import {RunLifecycleFeed} from "./run-lifecycle.ts";
import {ProgressBound, STEP_BOUND_FACTOR, progressSummary, stepBound, stepBoundReason, stepBoundWait, stepCpuBound, stepCpuBoundReason} from "./step-bound.ts";
import {DiskCapacity} from "./disk-capacity.ts";
import {TemporaryAdmission} from "./admission.ts";
import {spawn, spawnSync} from "node:child_process";
import {createHash} from "node:crypto";
import {
  appendFileSync, closeSync, existsSync, mkdirSync, openSync, readdirSync,
  readFileSync, rmSync, symlinkSync, writeFileSync,
} from "node:fs";
import {homedir} from "node:os";
import {dirname, join, resolve, relative, isAbsolute, sep} from "node:path";
import {fileURLToPath} from "node:url";
import {createTokenPool} from "./token-pool.ts";
import {CaseCosts} from "./case-costs.ts";
import {CaseMemoryBroker} from './case-memory-broker.ts';
import {ownerEmissionCalls} from "./owner-emission-calls.ts";
import {STEP_CPU_MEASURE,parseGnuTime,measuredStepTime,readStepBaseline,currentStepCpu} from './step-time.ts';
import {gib, machineMemory, priorityOf, reservationPriority, rankForOom, reserve, RESERVATION_ENV, SYSTEM_FLOOR_BYTES, trialFollow} from "./memory-ledger.ts";
import {observeWorkerStartups, workerCapBytes, WORKER_STARTUP_DIRECTORY} from "../census/worker-memory.ts";

import {defaultSlots, frontendBudget} from "./budget.ts";
import {fixedReservation} from "./reservation.ts";
import {STEPS, stepTableProblem} from "./step-table.mjs";
import {plannedGateSteps,programOracleConsumers} from "./program-oracle-consumers.ts";
import {adoptPreparedRunTemporary,ownRunTemporary} from "./run-temporary-lifetime.ts";
import {closeNodeResolutionSession} from "../differential/oracle-resolution.ts";
import {gateEnvironment,sealOracleRun,oracleStepEnvironment,reportEnvironment} from './canonical-environment.ts';
import {assignOwnedValues} from './environment-values.ts';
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
// The controller's seed runs its current build and pin recipe in the locked
// historical checkout. The measured tree still supplies the count step.
const seedCommit = args[0] === '--count-seed' ? args.splice(0,2)[1] ?? '' : undefined;
const ROOT = seedCommit === undefined ? resolve(HARNESS, "../..") : process.cwd();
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
// The reservation the run was started inside (an admit.ts job's -- which may
// have become this very process -- or an outer gate step's), as it was
// handed: the canonical environment below does not pass a launcher's on.
const LAUNCHER_RESERVATION = process.env[RESERVATION_ENV] || undefined;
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
let normalized = gateEnvironment(argSteps.length && !env[ENVIRONMENT_CONTEXT] ? {...env,NTS_GATE_STEPS:argSteps.join(" ")} : env, { run: RUN_DIR, standalone: !env[ENVIRONMENT_CONTEXT], oracleAdmissionContext: "gate", oracleRoot: ROOT });
env = normalized.env;
// In-process provisioning resolves tools through the run's canonical PATH too.
if (env.PATH === undefined) delete process.env.PATH;
else process.env.PATH = env.PATH;
// What the run's own process reserves before its steps -- the oracle
// dependency capture -- runs inside the reservation the run was started
// inside, which counts this process; the run's own reservation draws on it
// (reserveMemory), and each step runs inside the run's.
if (LAUNCHER_RESERVATION) env[RESERVATION_ENV] = LAUNCHER_RESERVATION;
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
// The run's place in the machine's memory queue: the launcher's code says
// (the landing check, the full check), and a shell's own value never reaches
// here (canonical-environment.ts).
const PRIORITY = (() => {
  try { return reservationPriority(priorityOf(env), env, LAUNCHER_RESERVATION); }
  catch (error) {if(isCommandExit(error))throw error; usage(error.message); }
})();
// Its steps inherit its OOM score: a machine that runs out kills the lowest
// priority's work first (memory-ledger.ts's OOM_SCORE).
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
  const listed = spawnSync("sh", [join(HERE, "all.sh"), "--list"], { encoding: "utf8" });
  if (listed.status !== 0) usage(`all.sh --list exited ${listed.status}:\n${listed.stderr}`);
  const names = listed.stdout.split("\n").filter(Boolean);
  const inShell = new Set(names);
  const missingRow = seedCommit === undefined ? names.filter((n) => !BY_NAME.has(n)) : [];
  const missingStep = (seedCommit === undefined ? STEPS.map((s) => s.name) : [NATIVE_COUNTS_STEP]).filter((n) => !inShell.has(n));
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
  if (seedCommit !== undefined) {
    if (!/^[0-9a-f]{40}$/.test(seedCommit) || raw !== NATIVE_COUNTS_STEP || env.NTS_COUNT_BASE !== 'seed')
      usage('--count-seed needs the measured commit and a native-counts seed request');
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
const HISTORY = readCostHistory(HISTORY_FILE);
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
let stopping = false;
const startupAbort = new AbortController();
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
/** @type {StepPhaseChannel | undefined} */
let phaseChannel;
/** @typedef {ReturnType<typeof sizingPhase> & {name:string, started:string, peak:number,
 * events:Pick<import('./scopes/step-scope.ts').MemoryEvents, 'own_oom' | 'oom_kill'>}} ActivePhase */
/** @typedef {ReturnType<typeof sizingPhase> & {name:string, growth:number, resolve:()=>void, reject:(error:unknown)=>void}} PendingPhase */
/** @typedef {{current:ActivePhase, finished:ReturnType<typeof phaseRecord>[], next?:PendingPhase, applying?:Promise<void>}} StepPhases */
let typeScriptOracleReference;
let programOracleReference;
/** @typedef {{path:string,sha256:string|null}} ExecutableIdentity */
/** @typedef {ExecutableIdentity & {pinned?:string,pin_lock?:import('./binary-pins.ts').PinTiming,
 * bundle?:{sha256:string,members:Record<string,string>}}} CompilerIdentity */
/** @type {{commit?:string|null,dirty?:number|null,node?:string,nts?:CompilerIdentity,nts_suite?:ExecutableIdentity,
 * count_seed?:{commit:string,harness:string,build_recipe_sha256:string}}} */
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

/** @param {string | undefined} startupDirectory
 * @param {string} [phaseHandoff] */
function stepEnv(step, slots, scope, startupDirectory, phaseHandoff) {
  // The step runs inside the run's slice and the run's memory reservation: a
  // tool in it that reserves memory joins this one instead of queueing again.
  const owned={NTS_TOOLING_SLICE:scope.slice,...reservation.env,[WORKER_STARTUP_DIRECTORY]:startupDirectory};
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
  if (step.name === "clippy") e.CARGO_TARGET_DIR = clippyTarget(target);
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
  if (phaseHandoff) e[STEP_PHASE_CHANNEL] = phaseHandoff;
  else delete e[STEP_PHASE_CHANNEL];
  delete e.NTS_GATE_STEP_DISK;
  const temporary = diskAdmissions.get(step.name);
  if (temporary?.lease) e.NTS_GATE_STEP_DISK = JSON.stringify({ path: temporary.path, id: temporary.lease.id });
  e.NTS_GATE_STEP_ATTEMPT = RUN_DIR;
  e.NTS_GATE_STEP_RESULT = join(RUN_DIR, `${step.name}.instrument.json`);
  // What its tools size their workers by. Separately capped supervisor and
  // worker subtrees share the step's retained accounting root.
  e.NTS_GATE_STEP_MEMORY_BYTES = String(stepBudget(step));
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
  const held = r.memory?.peak_bytes != null ? `, held ${gib(r.memory.peak_bytes)} of ${gib(r.memory.reserved_bytes)}` : "";
  if (r.wall !== undefined) block += `  ${Math.round(r.wall)}s${r.cpu !== undefined ? ` (cpu ${Math.round(r.cpu)}s, ${how}${held})` : ""}\n`;
  if (r.memory?.over) block += `${color(33, "  memory")}: ${name} held ${gib(r.memory.peak_bytes)}, past its ${gib(r.memory.reserved_bytes)} reservation; its next run reserves by what it held\n`;
  if (r.memory?.grown_bytes || r.memory?.killed) {
    block += `  memory: ${name} was counted for ${gib(r.memory.grant_bytes)} at its end, grown by ${gib(r.memory.grown_bytes)} while it ran; `
      + `${r.memory.killed ?? 0} process(es) killed at its runaway bound of ${gib(r.memory.bound_bytes)}\n`;
  }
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
// What the running steps hold: slots, frontends, and the bytes of the run's
// memory reservation they are counted for -- a fixed step its reservation, an
// elastic step its held tokens', each its own size or its step's unit (see
// "Memory").
function used(includeElastic = true) {
  let slots = 0, bytes = 0, fe = 0, riding = 0;
  const locks = new Set();
  let elastic = 0;
  for (const [name, r] of running) {
    const s = BY_NAME.get(name);
    if (s.lock) locks.add(s.lock);
    if (r.elastic) {
      if (!includeElastic) {
        // Returned tokens do not return the controller's standing grant.
        bytes += r.extra;
        continue;
      }
      // What it holds right now: a token is one process of its workers.
      const held = tokensOf(name, r);
      elastic += 1;
      slots += held;
      bytes += grantOf(name, r);
      if (s.fe) fe += held;
      continue;
    }
    if (r.rider) riding += r.slots;
    else slots += r.slots;
    bytes += grantOf(name, r);
    if (s.fe) fe += r.slots;
  }
  return { slots, bytes, fe, locks, riding, elastic };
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
  // can use, the same work estimate that weighs its claims on tokens.
  return orderStepStarts(names, (name) => workEstimate(name) / width(name));
}
const width = (name) => usableWidth(BY_NAME.get(name) ?? {}, { slots: SLOTS, frontends: FRONTENDS });
// A step that takes a minute or so rides free beside the budget (up to a
// quarter over it), at its minimum slots: the run's first verdicts arrive in
// its first minutes, and the long steps are not cut down to a sliver of the
// budget at t=0 by checks that would have finished almost at once.
const tiny = (step) => estimate(step.name) <= 90 && !BY_NAME.get(step.name).favoured;

// Width can change the forecast (Rust test replays and fixed-width pools).
/** @param {typeof STEPS[number]} step @param {number} slots @param {number} bytes */
function fittingWidth(step, slots, bytes) {
  while (slots > 0 && stepBytes(step, slots) > bytes) slots--;
  return slots;
}

/** @param {string} step @param {number} bytes @param {number} ceiling */
function memoryRefusal(step, bytes, ceiling, subject = "", standing = 0) {
  const footprint = standing ? ` (${gib(bytes - standing)} lease, ${gib(standing)} standing grant)` : "";
  return `memory: ${step}${subject ? ` ${subject}` : ""} needs ${gib(bytes)} (${bytes} bytes) at its narrowest${footprint}; only ${gib(ceiling)} (${ceiling} bytes) can ever fit above the system floor`;
}

/** @param {typeof STEPS[number]} step @param {number | undefined} request @param {number} standing */
const caseFootprint = (step, request, standing) => standing + (request ?? tokenBytes(step));

// What a step may start with now: `slots` (a rider's are counted apart), or
// none while it waits. `short` is what the reservation lacks for fitting
// growth, and `unledgeredTarget` is the whole minimum that needs more room first.
function admit(step, u) {
  const free = SLOTS - u.slots;
  const want = Math.min(step.slots, SLOTS);
  const least = Math.min(step.min ?? Math.max(1, Math.ceil(step.slots / 2)), want);
  if (step.lock && u.locks.has(step.lock)) return { slots: 0 };
  if (step.elastic && tokenAddr) {
    // Started with its whole pool of workers; they wait for tokens, so
    // starting it takes no slot, and no memory: each token is granted its
    // share. A cap on how many wait at once keeps the idle workers (a shell
    // or node each) to a few hundred megabytes.
    return { slots: u.elastic >= ELASTIC_CAP ? 0 : step.slots };
  }
  const minimum = stepBytes(step, 1);
  if (minimum > capacity) return { slots: 0, impossible: memoryRefusal(step.name, minimum, capacity) };
  let slots = 0, rider = false;
  if (running.size === 0) slots = want; // always make progress
  else {
    const feFree = step.fe ? FRONTENDS - u.fe : Infinity;
    if (free >= least && feFree >= least) slots = Math.min(want, free, feFree);
    // Riders: a step of a minute or so that finds the budget full starts anyway
    // at its minimum, on a quarter of the budget kept for them and counted
    // apart, so the run's first verdicts arrive in its first minutes and a long
    // step waiting for its slots is not squeezed out by them (integrity-runtime
    // waited 814 s behind riders counted in the budget).
    else if (tiny(step)) {
      const ride = Math.max(1, Math.min(step.min ?? 1, want));
      if (u.riding + ride <= Math.max(1, Math.ceil(SLOTS * 0.25))) { slots = ride; rider = true; }
    }
  }
  const occupied = u.bytes + (reservation?.drained ?? 0);
  const fitting = fittingWidth(step, slots, growthCeiling() - occupied);
  if (fitting === 0) {
    // Let active work return its grant first. With only standing grants left,
    // keep the exact minimum through shrink, even if the run holds it already.
    const unledgeredTarget = occupied + minimum;
    return slots > 0 && u.slots === 0 && u.riding === 0 && unledgeredTarget <= capacity
      ? { slots: 0, unledgeredTarget } : { slots: 0 };
  }
  // Memory is granted before slots are used, rider or not: the step's whole
  // reservation within the run's.
  const bytes = stepBytes(step, fitting), short = u.bytes + bytes - reservedForStarts();
  return short > 0 ? { slots: 0, short, bytes } : { slots: fitting, rider };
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
// by a long one; the favoured step's claim counts double. A token is granted
// only with its size in the run's reservation: the size its request names --
// what its case was measured to hold -- or else one token's reservation of
// its step (`tokenBytes`). A step's first request that fits goes first, so a
// small case is not held behind a large one of its step that waits for
// memory; requests of its unit are as before, its oldest first. A sized
// token's step has its limits raised to hold it before it is answered.
// Tokens, and the memory they would take, are kept back for the first fixed
// step that waits (`withhold`, `withholdBytes`).
// ---------------------------------------------------------------------------
const ELASTIC_CAP = Math.max(6, Math.ceil(SLOTS * 0.75));
let withhold = 0;

// A step's work in CPU seconds: its own last passing run, else its share of a
// predecessor's (step-successors.ts), else the committed baseline.
function workEstimate(name) {
  if(name==='tests'&&rustTests){
    const forecast=rustTestForecast(HISTORY,rustTests,width(name),0,0);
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

const caseMemory=new CaseMemoryBroker({root:ROOT,env,host,
  boundary:name=>{
    const owned=running.get(name);if(!owned)throw Error(`case memory: ${name} has no running step`);
    return {group:owned.scope.workerGroup,raise:bytes=>owned.scope.caseLimit(Math.max(bytes,Math.min(owned.scope.workerLimit,Math.ceil((owned.charge??0)*1.25))))};
  },report:message=>process.stderr.write(message+'\n')});

/** @param {number} occupied */
function tokenSlots(occupied, withheld = withhold, yielding = outrankedNow) {
  const available = SLOTS - occupied - withheld;
  // A higher rank gets the returns from active work before an elastic step
  // can refill them. With the slots empty, one case may help the cohort drain.
  return yielding ? Math.min(available, 1 - occupied) : available;
}

/** Memory available to a new case under both the grant and the enforcing ceiling. @param {number} held */
function tokenFreeBytes(held) {
  return Math.min(reserved(), growthCeiling()) - held - withholdBytes;
}

/** @param {number} held */
function tokenAdmission(held) {
  const ceiling = growthCeiling();
  if (!outrankedNow) return {ceiling};
  const wait = reservation?.higherPriorityWait?.();
  // Only the frozen steps may spend the single lease to release the live
  // charge that holds the higher head. Requests from newly started steps
  // cannot extend this cohort.
  if (wait?.waitsForCharge && yieldingCohort) return {ceiling, cohort:yieldingCohort};
  // Otherwise a case must leave the higher head waiting even without us.
  return {ceiling:Math.min(ceiling, held + Math.max(0, (wait?.shortfallBytes ?? 0) - 1))};
}

const tok = createTokenPool({
  width:SLOTS,
  beforeGrant: () => { if (!stopping) advancePhases(); },
  now:()=>host.now(),
  prepare:request=>{
    const step = BY_NAME.get(request.step);
    const base = step?.bootstrapCaseMemory ? sizing(step) : undefined;
    caseMemory.prepare(request, base?.basis === "measured" ? base.bytes : undefined);
    if(request.memory&&request.memory.bytes>capacity)throw Error(`case memory: ${request.memory.identity.path} asks for ${request.memory.bytes} bytes, which cannot fit the run's maximum reservation of ${capacity} bytes`);
  },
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
  // A token is a case starting, so it needs its size -- its request's, else its
  // step's token reservation -- in the run's reservation, beside what a waiting
  // fixed step has withheld; when it does not fit, the run may ask the ledger
  // for more.
  eligible: (step, bytes) => {
    // A yielding run starts no new step, but its already-started finite case
    // lists must finish before their reservation can drain.
    const active = running.get(step);
    if (outranked() && (!active || active.draining)) return false;
    const row = BY_NAME.get(step);
    if (!row) return true;
    const u = used();
    if (tokenSlots(u.slots) <= 0) return false;
    if (row.fe && u.fe >= FRONTENDS) return false;
    if (active?.admissionFailure) return false;
    const needed = bytes ?? tokenBytes(row);
    const target = u.bytes + withholdBytes + needed;
    if (target > growthCeiling()) { wantMemory(); return false; }
    const {ceiling, cohort} = tokenAdmission(u.bytes);
    if (target > ceiling || cohort && !cohort.has(step)) return false;
    if (needed <= tokenFreeBytes(u.bytes)) return true;
    wantMemory();
    return false;
  },
  // A sized token is answered once its step's slice can hold it: when its
  // grant, now with this token, takes the runaway bound past the slice's
  // MemoryMax, the bound is raised before its case starts.
  answering: (step) => {
    const r = running.get(step);
    if (!r?.elastic || r.draining) return null;
    const max = runawayBound(limitOf(step, r));
    if (max <= r.scope.limits.max) return null;
    return r.scope.limit({ max })
      .catch(error => process.stderr.write(`run.mjs: ${step}'s runaway bound stays at ${gib(r.scope.limits.max)}: ${error.message}\n`));
  },
  known: (step) => BY_NAME.has(step),
  observe: (event) => {
    caseCosts?.record({ ...event, compiler_sha: identities.nts?.sha256, memory: memoryState(),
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
const recordPoolState = () => caseCosts?.record({ event: "pool.state", memory: memoryState(),
  used: { slots: used().slots, fe: used().fe }, slots: SLOTS, frontends: FRONTENDS, withhold,
  held: Object.fromEntries(tok.held), ...(tok.sized.size ? { sized: Object.fromEntries(tok.sized) } : {}),
  waiting: tok.waiting.map(w => ({ request:w.id, step:w.step, pid:w.pid, bytes:w.bytes })),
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
// **The run holds one reservation in the machine's memory ledger**
// (memory-ledger.ts), at the priority its launcher gave it, and the ledger
// is the only thing that admits memory for it. Steps and tokens use its
// grant and the enforcing ledger's whole-reservation ceiling. The reservation is measured as the
// run's own slice cgroup, which holds every step's slice, so the ledger sees
// the whole run as one job. A running step is counted for its grant: a fixed
// step its reservation, an elastic step its held tokens' -- each its own size
// when its request named one, else one token's share -- each with what it
// grew by while it ran (`used()`).
//
// **A step's sibling boundaries bound runaways** (`runawayBound`). The
// supervisor and workers have separate MemoryMax limits under one accounting
// root, so worker pressure leaves the supervisor able to record it. Each is
// twice what the step was measured to hold, and never below its grant and
// a block or a quarter of it more, with no swap and no MemoryHigh: nothing
// throttles a step to its grant, since anonymous memory held at MemoryHigh
// without swap does not slow but stops, and a stopped step's wall clock runs
// on. A step killed at its bound is memory pressure -- held as an INSTRUMENT
// (a census requeues the case), never a FAIL. The grant is the ledger's
// accounting, and the machine's own OOM killer takes the lowest priority's
// work first (`OOM_SCORE`).
//
// **A step reserves what it was measured to hold** (step-scheduling.ts): per
// unit -- the step, or one token -- 1.25 times the largest of the peaks its
// last few runs left in this target's history; never measured here, the
// largest a unit of its kind reserves here, or with none its share of the
// machine, and either way no more than the widest step's share
// (`planMemory`). The run samples each running step's slice every
// SAMPLE_MS on the ledger's own basis (cgroupCharge), and its peak goes to the
// step's summary row -- `over` when it passed what the step was counted for,
// and the ledger's entry says so -- and to the history, for its next run.
// Unmeasured steps are named in the run's entry from the start.
//
// **A grant grows while its step runs** (`watchMemory`), for the ledger's
// accounting. A step whose charge nears its grant (within an eighth), or
// passed it, wants what it is over by and a quarter of its grant more, at
// least 64 MiB: the reservation's slack gives it at once, else the run's
// growth does, and its runaway bound rises with it. The charge leaves out
// page cache. Nothing waits for a growth: the step runs on while the run asks.
// An elastic step's bound follows its tokens, lowered only once its charge is
// clear of it.
//
// **It grows by what waits.** When a step that has its slots, or a token that
// has a free slot, does not fit beside what runs, the run asks the ledger for
// the shortfall, rounded up to a whole BLOCK, one growth at a time, and only
// when useful demand fits. When an enforcing ledger reports a shortfall even
// after its admitted jobs end, the runner uses that room to narrow widths and
// replace oversized tickets. An exact minimum that needs unledgered memory
// stays queued without blocking fitting work or excusing the run's stall.
//
// **It gives back what it does not use.** Whatever the reservation holds
// beyond two blocks above what runs and what a waiting step has claimed goes
// back to the ledger at once, as steps end and tokens return. That holds
// while a growth waits, too: a run that sat on memory it is not using while
// it waited for more could hold another job's request, which could hold this
// run's growth behind it for ever. The two blocks of slack keep a run whose
// steps start and end from asking and giving back around every one of them.
//
// **A fixed step that waits is not starved by tokens.** The first fixed step
// that waits, and could start once tokens return, has its slots withheld from
// token grants (`withhold`), and its memory too when the reservation already
// holds it beside the fixed steps running (`withholdBytes`): elastic workers,
// which ask again the moment a case ends, cannot take each byte as it comes
// back. A step the reservation cannot hold yet claims nothing: its memory
// comes from the growth, and tokens keep the reservation busy meanwhile.
//
// **It yields to a request that outranks it.** While a request of higher
// priority than the run's waits in the ledger (`outranked`, read on every
// scheduling and grant decision, at most once a second), the run starts no
// step, grants no token, grows by nothing, and gives back at once everything
// beyond what runs: the request ahead of it waits only for the cases running
// now to end, never for the rest of the run. Nothing running is stopped.
// Once no such request waits, the run goes on as before. Without it, a
// landing check could wait behind a full check's whole reservation until
// the full check had finished.
// ---------------------------------------------------------------------------
const GiB = 2 ** 30;
// One gibibyte: steps reserve a few hundred megabytes to a few gibibytes
// each, so a run grows from one block to its peak in a few dozen growths,
// each one ledger decision, and is never more than a block above what it
// asked for.
const BLOCK = GiB;
const SAMPLE_MS = 250;
/** @type {import('./memory-ledger.ts').Reservation|null} */
let reservation = null;
/** The admission trial's follow of this run's start (live-admission.ts's TrialFollow), on the machine's ledger. @type {import('./live-admission.ts').TrialFollow | undefined} */
let runFollow;
/** What the run holds on the landing p90's basis, sampled on the memory clock (live-admission.ts). @type {RunPeakSampler | undefined} */
let runPeaks;
// What the machine could ever give this run: MemTotal less the system floor.
// A candidate includes the standing grants it needs for its own lifetime.
let capacity = 0, totalBytes = 0;
// Momentary room sizes tickets and widths. The ledger may still wait for
// unledgered memory when an exact minimum exceeds this room.
/** @type {number | undefined} */
let observedGrowthCapacity;
let growthCapacityAt = -Infinity;
const growthCeiling = () => Math.max(0, Math.min(capacity, observedGrowthCapacity ?? capacity));

/** @param {import('./memory-ledger.ts').Decision} decision */
function observeGrowth(decision) {
  if (decision.grows === null || decision.admitted || decision.fits || !growth || growth.withdrawn) return;
  const previous = growthCeiling();
  observedGrowthCapacity = decision.capacityBytes;
  growthCapacityAt = host.now();
  if (previous !== growthCeiling()) setImmediate(schedule);
}
// What each step reserves per unit, and why: name -> { unit, bytes, basis }.
const MEMORY = new Map();
// What each step that ran to its own end held at most, per unit, for the history: name -> { unit, peak }.
const observations = new Map();
const phaseObservations = new Map();
// ---------------------------------------------------------------------------
// A step's own temporary (the step table's `ownTemporary`).
//
// **The runner admits a step's temporary before its slots and memory**, so
// neither is held while the step waits for the other. Once the step would be
// admitted, the runner tries its temporary (TemporaryAdmission.attempt, the
// one owner of a disk wait) at <run temporary>/<step>: statfs on the
// filesystem it writes, against that filesystem's floor (disk-floors.ts),
// paced so a refusal reclaims at most every RECLAIM_AGAIN_MS. Refused, the
// step stays pending, holding nothing, its wait recorded in the runner's own
// name for the full check's run bound to name, and the run reads statfs
// again every DISK_READ_MS. On every pass a refused step reads statfs again
// before slots and memory are weighed, so it never becomes the step the run
// withholds returned tokens or grows its reservation for; admitted, it starts at once with its temporary
// named to it as NTS_GATE_STEP_DISK. A step that is then short of slots or
// memory ends its wait, so the recorded wait and its "admitted after" count
// disk alone. Nothing is sized or claimed: a write that runs the
// filesystem out is ENOSPC, retried as infrastructure (disk-full). The
// temporary is removed once the step's scope has drained.
// ---------------------------------------------------------------------------
const DISK_READ_MS = 1000;
/** @typedef {{ path: string, lease: import("./disk-capacity.ts").TemporaryDiskLease | null, attempts: number, waitedMs: number, waitingSince: number | null, admission: TemporaryAdmission }} DiskAdmission */
/** @type {Map<string, DiskAdmission>} */
const diskAdmissions = new Map();
/** How each step's temporary was admitted, for its summary row. @type {Map<string, { attempts: number, waited_s: number }>} */
const diskSummaries = new Map();
/** @type {ReturnType<typeof setTimeout> | null} */
let diskRead = null;
/** @param {unknown} error */
const errorText = error => error instanceof Error ? error.message : String(error);
/**
 * True once the step's temporary is admitted, null while it waits for disk, false when it cannot be admitted (the step is finished).
 * Only a step about to start, its slots and memory granted, takes the
 * temporary (`take`); a step asked before them learns only whether statfs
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
    const reason = `its temporary cannot be admitted: ${errorText(error)}`;
    pending = pending.filter(pendingName => pendingName !== name);
    finish(name, "INSTRUMENT", reason, { instrument: { kind: "tooling-setup", verdict: "INSTRUMENT", reason } });
    report(name);
    return false;
  };
  try {
    if (!admission) {
      const temporary = JSON.parse(env[ENVIRONMENT_CONTEXT]).temporary, path = join(temporary.path, name);
      admission = { path, lease: null, attempts: 0, waitedMs: 0, waitingSince: null,
        admission: new TemporaryAdmission({ path, context: { kind: "gate", temporary }, host, env }) };
      diskAdmissions.set(name, admission);
    }
    if (admission.lease) return true;
    admission.attempts++;
    const admitted = admission.admission.attempt({ what: `${name}'s temporary`, report: line => process.stdout.write(`  ${line}\n`) });
    if (admitted) {
      endDiskWait(admission);
      if (take) admission.lease = admitted.lease; else admitted.lease.release();
      return true;
    }
  } catch (error) { if (isCommandExit(error)) throw error; return refuse(error); }
  admission.waitingSince ??= host.now();
  diskRead ??= setTimeout(() => { diskRead = null; schedule(); }, DISK_READ_MS);
  return null;
}
/** A step's disk wait ends: admitted, short of slots or memory instead, or finished. @param {DiskAdmission} admission */
function endDiskWait(admission) {
  admission.admission.endWait();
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
  diskSummaries.set(name, { attempts: admission.attempts, waited_s: admission.waitedMs / 1000 });
  diskAdmissions.delete(name);
  if (!admission.lease) return;
  try { rmSync(admission.path, { recursive: true, force: true }); }
  finally { admission.lease.release(); }
}
// A step's share of what the ledger can ever give the run: a run whose every
// slot is busy with unmeasured steps fits in it.
const shareOf = (step, units = width(step.name)) => machineShare(capacity, units, SLOTS);
const testForecast = (step,slots) => rustTestForecast(HISTORY,rustTests??[],slots,
  Math.min(unmeasuredLimit(capacity),shareOf(step,slots)),shareOf(step,1));
function sizing(step) {
  let sized = MEMORY.get(step.name);
  if (!sized) {
    const unit = step.elastic ? "token" : "step";
    const share=shareOf(step,step.elastic?1:width(step.name));
    const {bytes,basis}=step.name==='tests'?(rustTests?testForecast(step,width(step.name)):{bytes:share,basis:'share'})
      :unitReservation(HISTORY,{step:step.name},unit,share);
    // Unmeasured, the whole step reserves at most the widest step's share.
    const most = basis === "measured" ? Infinity : Math.floor(unmeasuredLimit(capacity) / (step.elastic ? width(step.name) : 1));
    sized = { unit, bytes: Math.max(1, Math.min(bytes, most)), basis };
    MEMORY.set(step.name, sized);
  }
  return sized;
}
/** @param {typeof STEPS[number]} step @param {string} [phase] */
function sizingPhase(step, phase) {
  const whole = sizing(step), sized = phaseReservation(HISTORY, step.name, phase, whole);
  return { ...sized, phaseSized: sized !== whole };
}
/** Every planned step's reservation, once the machine's size is known. */
const planMemory = () => { for (const name of plan) sizing(BY_NAME.get(name)); };
const tokenBytes = (step) => sizing(step).bytes;
// A fixed step's reservation; an elastic step's for `slots` tokens, as it is
// counted while it runs without a token server, and while it drains.
const stepBytes = (step, slots = width(step.name)) => step.name==='tests'&&rustTests
  ? testForecast(step,slots).bytes : step.elastic
  ? sizing(step).bytes * slots : sizingPhase(step, step.memoryPhases?.[0]).bytes;
// What a step's tools size their workers by (NTS_GATE_STEP_MEMORY_BYTES): its
// grant at its full width and a margin above it, never below one census
// worker's own cap.
const stepBudget = (step) => Math.max(withMargin(Math.min(capacity, stepBytes(step))), workerCapBytes(env));
const PAGE = 4096;
const pages = (bytes) => Math.ceil(bytes / PAGE) * PAGE;
// A grant and a block or a quarter of it more, whichever is more.
const withMargin = (grant) => pages(grant + Math.max(BLOCK, grant / 4));
// A step's MemoryMax: twice what it was measured to hold (a grant is
// RESERVATION_PER_PEAK times that), never below its grant and a margin, and
// never past what the machine could ever give the run. Only a runaway
// reaches it.
const runawayBound = (grant) => Math.min(pages(capacity), Math.max(withMargin(grant), pages(2 * grant / RESERVATION_PER_PEAK)));
// How near its grant a running step's charge comes before the run grows it:
// within an eighth of it.
const nearGrant = (grant) => grant / 8;
const MIB = 2 ** 20;
// What a step grows by beyond what it is over by: a quarter of its grant, at
// least 64 MiB -- a block for a 4 GiB step, never a block of the run's memory
// for one whose processes merely start near a small reservation.
const growthOf = (grant) => Math.max(grant / 4, 64 * MIB);
// The tokens an elastic step holds now; while it drains, its whole width.
const tokensOf = (name, r) => r.draining ? r.slots : tok.held.get(name) ?? 0;
// What an elastic step's tokens are counted for: each sized one at its size,
// each other at its step's unit; while it drains, its whole width of units.
const heldBytes = (name, r) => elasticHeldBytes(tokensOf(name, r), r.draining ? undefined : tok.sized.get(name), tokenBytes(BY_NAME.get(name)));
// What a running step is granted: a fixed step its reservation; an elastic
// step its held tokens'; each with what it grew by while it ran.
function grantOf(name, r) {
  const step = BY_NAME.get(name);
  return (r.elastic ? heldBytes(name, r) : r.phase?.current.bytes ?? stepBytes(step, r.slots)) + r.extra;
}
// What its runaway bound is reckoned from: its grant, and for an elastic step
// holding less than one token's share, one token's share all the same, for
// its idle workers, which the run does not count (starting it takes no
// memory, as above).
function limitOf(name, r) {
  const step = BY_NAME.get(name);
  return r.elastic ? Math.max(heldBytes(name, r), tokenBytes(step)) + r.extra : grantOf(name, r);
}
/** @type {{bytes:number, draining:boolean, controller:AbortController, withdrawn:boolean} | null} */
let growth = null;
/** @type {Promise<void> | null} */
let drainReturn = null;
// What the run must hold for the first step that waits only for memory to
// start beside what runs (schedule); 0 when none waits.
let memoryWanted = 0;
let withholdBytes = 0;
let memoryCheck = null;
let phaseReturnBytes = 0;
const memoryRecord = { peak_bytes: 0, waited_s: 0, growths: 0, withdrawn: 0, shrinks: 0, outranked: 0, outranked_s: 0,
  steps_grown: 0, steps_killed: 0 };
// The ledger's last answer to `outranked`, when it was read, and since when it has been yes.
let outrankedNow = false, outrankedRead = 0, outrankedSince = 0, outrankedLook = null;
/** @type {ReadonlySet<string> | null} */
let yieldingCohort = null;
const reserved = () => reservation?.bytes ?? 0;
// Draining grants belong to running work, even when an equal-rank waiter
// makes no priority-yield signal. New starts use only the ordinary promise.
const reservedForStarts = () => Math.max(0, reserved() - (reservation?.drained ?? 0));

// What could use a larger reservation beside what runs and what a waiting
// step has claimed. Ordinary growth considers the oldest fitting offer per
// step. One slot while yielding needs only the smallest attainable offer.
/** @param {ReturnType<typeof used>} u */
function tokenDemand(u, withheld = withholdBytes, withheldSlots = withhold) {
  if (!tokenAddr || tokenSlots(u.slots, withheldSlots) <= 0) return u.bytes;
  let target, admission, minimum, canWaitForRoom;
  const considered = new Set();
  for (const w of tok.offers()) {
    const {ceiling, cohort} = admission ??= tokenAdmission(u.bytes);
    if (considered.has(w.step) || cohort && !cohort.has(w.step)) continue;
    const active = running.get(w.step);
    if (!active || active.draining || active.admissionFailure) continue;
    const row = BY_NAME.get(w.step);
    if (!row || (row.fe && u.fe >= FRONTENDS)) continue;
    const bytes = caseFootprint(row, w.bytes, u.bytes + withheld);
    if (bytes > ceiling) {
      if (!outrankedNow && bytes <= capacity) {
        // A fixed handoff keeps its slots for admission. Only work occupying
        // slots beyond those handoffs can finish and make memory available.
        const occupied = u.slots + u.riding;
        canWaitForRoom ??= occupied === 0 ||
          occupied === waitingPhases().reduce((sum, {slots}) => sum + slots, 0);
        if (canWaitForRoom) minimum = Math.min(minimum ?? bytes, bytes);
      }
      continue;
    }
    if (!outrankedNow) considered.add(w.step);
    target = target === undefined ? bytes : outrankedNow ? Math.min(target, bytes) : Math.max(target, bytes);
  }
  return target ?? minimum ?? u.bytes;
}
/** @param {ReturnType<typeof used>} u */
const tokenShort = u => Math.max(0, tokenDemand(u) - reserved());

// The run's memory as the case costs record it: a token waits for memory
// while `token_short_bytes` is above zero.
const memoryState = () => {
  const u = used();
  return { reserved_bytes: reserved(), used_bytes: u.bytes, withheld_bytes: withholdBytes, wanted_bytes: memoryWanted,
    token_short_bytes: Math.max(0, tokenShort(u)), growing_bytes: growth?.bytes ?? 0 };
};

// A token the pool could not grant for memory: look again once the grant is
// over, outside the pool's own loop.
function wantMemory() {
  memoryCheck ??= setImmediate(() => {
    memoryCheck = null;
    const returned = rejectUnfittableCases();
    const cohortReturned = rejectBlockedControllers();
    if (returned || cohortReturned) schedule();
    else adjustMemory();
  });
}

/** @param {string} name @param {{admissionFailure?:string, draining:boolean, want:number, scope:{kill():void}}} r @param {string} reason */
function failAdmission(name, r, reason) {
  if (r.admissionFailure || r.draining || stopping) return;
  r.admissionFailure = reason;
  r.want = 0;
  process.stderr.write(`-- ${name}: ${reason}\n`);
  r.scope.kill();
}

function rejectUnfittableCases() {
  const ceiling = growthCeiling();
  let returned = false;
  for (const w of tok.offers()) {
    const r = running.get(w.step), row = BY_NAME.get(w.step);
    if (!r || !row || r.draining || r.admissionFailure) continue;
    if (caseFootprint(row, w.bytes, r.extra) <= ceiling) continue;
    // A case can only be terminally over budget once its own controller's
    // non-returnable charge is known. Active cases can still return memory.
    const idle = tokensOf(w.step, r) === 0;
    if (idle && r.extra > 0) sampleStep(r);
    const standing = idle ? standingGrant(r, returnIdleMargin()) : 0;
    const bytes = caseFootprint(row, w.bytes, standing);
    const path = w.memory?.identity.path;
    if (bytes > capacity) {
      failAdmission(w.step, r, memoryRefusal(w.step, bytes, capacity, path ? `case ${path}` : "case", standing));
    } else if (idle && standing < r.extra) {
      r.extra = standing;
      r.want = 0;
      returned = true;
    }
  }
  return returned;
}

function rejectBlockedControllers() {
  if (running.size < 2) return false;
  const waiting = Array.from(tok.offers()).flatMap(w => {
    const step = BY_NAME.get(w.step);
    return step && running.get(w.step)?.elastic ? [{w, step}] : [];
  });
  if (!waiting.length) return false;
  const names = new Set(waiting.map(({w}) => w.step));
  const phases = waitingPhases();
  const handingOff = new Set(phases.map(({step}) => step));
  if ([...running].some(([name, r]) => r.elastic
    ? r.draining || r.admissionFailure || tokensOf(name, r) !== 0 || !names.has(name)
    : !handingOff.has(name))) return false;
  const u = used();
  // Pending starts and higher ranks can stop withholding slots. Parked
  // handoffs keep theirs until they can advance or one of the steps ends.
  const slots = tokenSlots(u.slots, 0, false);
  /** @param {typeof STEPS[number]} step */
  const canTakeSlot = step => slots > 0 && (!step.fe || u.fe < FRONTENDS);
  /** @param {number} held @param {number} ceiling */
  const fits = (held, ceiling) => phases.some(({growth}) => held + growth <= ceiling) ||
    waiting.some(({w, step}) => canTakeSlot(step) && caseFootprint(step, w.bytes, held) <= ceiling);
  if (fits(u.bytes, growthCeiling())) return false;

  // Every running step waits at a handoff or at lease admission. Return
  // obsolete forecasts before deciding whether any of them can fit.
  const returned = returnIdleGrants(phases.length === 0 && returnIdleMargin());
  const standing = used().bytes;
  if (fits(standing, capacity)) return returned;

  // Remove one controller's footprint first. Reconsider the remaining
  // handoffs and leases after its scope closes.
  const {w, step} = waiting[0];
  const bytes = caseFootprint(step, w.bytes, standing);
  const path = w.memory?.identity.path;
  const subject = path ? `case ${path}` : "case";
  const cohort = phases.length ? phases.map(({step, name}) => `pending ${step} phase ${name}`).join(", ") : `${running.size} idle controllers`;
  const phase = phases[0];
  const reason = phase && !canTakeSlot(step)
    ? memoryRefusal(phase.step, standing + phase.growth, capacity, `phase ${phase.name} with ${w.step} ${subject}`) +
      `. ${w.step} ${subject} has no free ${slots <= 0 ? "execution" : "frontend"} slot`
    : memoryRefusal(w.step, bytes, capacity, `${subject} with ${cohort}`, standing);
  failAdmission(w.step, running.get(w.step), reason);
  return false;
}

// What a step's slice holds now, on the ledger's own basis.
function chargeOf(scope) {
  return sampleCgroup(scope.group,()=>host.cgroupCharge(scope.group),0);
}
function sampleStep(r) {
  try {
    r.charge = chargeOf(r.scope);
    r.peakCharge = Math.max(r.peakCharge ?? 0, r.charge);
    if (r.phase) r.phase.current.peak = Math.max(r.phase.current.peak, r.charge);
  }
  catch(error) {if(isCommandExit(error))throw error; if(error instanceof HostObservationError)throw error; /* the slice went as it was read */ }
}

/** @param {ActivePhase} phase @param {import('./scopes/step-scope.ts').MemoryEvents | null} events
 * @param {number} grant @param {number} bound */
function phaseRecord(phase, events, grant, bound) {
  const killed = events && events.own_oom > phase.events.own_oom ? events.oom_kill - phase.events.oom_kill : 0;
  return { name: phase.name, started_at: phase.started, ended_at: new Date().toISOString(),
    reserved_bytes: phase.bytes, basis: phase.basis, phase_sized: phase.phaseSized, peak_bytes: phase.peak, grant_bytes: grant,
    bound_bytes: bound, killed, over: killed > 0 || phase.peak > phase.bytes };
}

/** @param {typeof STEPS[number]} step @param {{phase?:StepPhases, draining:boolean, want:number}} r @param {string} name */
async function requestPhase(step, r, name) {
  const phases = r.phase;
  if (!phases || stopping || r.draining || phases.next || name !== step.memoryPhases?.[phases.finished.length + 1]) {
    throw Error(`${step.name}: unexpected memory phase ${name} after ${phases?.current.name ?? 'dispatch'}`);
  }
  /** @type {PromiseWithResolvers<void>} */
  const {promise, resolve, reject} = Promise.withResolvers();
  phases.next = {name, ...sizingPhase(step, name), growth:0, resolve, reject};
  r.want = 0;
  schedule();
  return promise;
}

function advancePhases() {
  for (const [name, r] of running) {
    /** @type {StepPhases | undefined} */
    const phases = r.phase;
    if (!phases?.next || phases.applying || r.draining || r.admissionFailure) continue;
    const next = phases.next;
    next.growth = 0;
    sampleStep(r);
    const grant = grantOf(name, r), oldBound = r.scope.workerLimit;
    // Old work can still be draining. Retain its promise until the lower
    // boundary can accommodate the charge, without forcing an OOM at handoff.
    const bytes = next.phaseSized ? next.bytes : Math.max(next.bytes, grant);
    if (bytes > grant && bytes > capacity) {
      failAdmission(name, r, memoryRefusal(name, bytes, capacity, `phase ${next.name}`));
      continue;
    }
    const max = runawayBound(bytes);
    if (max < oldBound && r.charge + nearGrant(max) > max) continue;
    const more = Math.max(0, bytes - grant);
    if (more > 0 && used().bytes + more > reserved()) {
      next.growth = more;
      continue;
    }
    r.extra += more;
    r.grown += more;
    // Keep the old promise during the kernel update, or the newly admitted
    // larger one if growth was needed. Neither watcher can move the cap here.
    phases.applying = (async () => {
      await r.scope.caseLimit(0);
      await r.scope.limit({max});
      if (r.draining || stopping) return;
      if (r.scope.limits.max !== max || r.scope.workerLimit !== max) throw Error(`${name}: memory phase ${next.name} bound was not applied`);
      sampleStep(r);
      const events = r.scope.memoryEvents();
      const finished = phaseRecord(phases.current, events, grant, oldBound);
      phases.finished.push(finished);
      phases.current = {name:next.name, bytes:next.bytes, basis:next.basis, phaseSized:next.phaseSized,
        peak:r.charge, started:finished.ended_at, events};
      phases.next = undefined;
      r.extra = bytes - next.bytes;
      phaseReturnBytes += Math.max(0, grant - bytes);
      process.stderr.write(`-- ${name}: memory phase ${next.name}, ${gib(grant)} to ${gib(bytes)} (${next.phaseSized ? next.basis : 'whole-step forecast'}; bound ${gib(max)})\n`);
      caseCosts?.record({event:'phase.memory', step:name, phase:next.name, previous:finished, memory:memoryState()});
      next.resolve();
      setImmediate(schedule);
    })().catch(error => {
      if (isCommandExit(error)) throw error;
      next.reject(error);
      if (!r.draining && !stopping) stop(`memory phase ${name}/${next.name}: ${String(error)}`);
    }).finally(() => { phases.applying = undefined; });
  }
}

function waitingPhases() {
  const phases = [];
  for (const [step, r] of running) {
    /** @type {PendingPhase | undefined} */
    const next = r.phase?.next;
    if (next?.growth && !r.draining && !r.admissionFailure) phases.push({step, name:next.name, growth:next.growth, slots:r.slots});
  }
  return phases;
}

function yieldIdleForHandoffs() {
  const u = used(), phases = waitingPhases(), ceiling = growthCeiling();
  if (!phases.length || phases.some(({growth}) => u.bytes + growth <= ceiling)) return false;
  const cases = tokenDemand(u, 0, 0);
  // Give back obsolete forecasts when no handoff or selectable case can use
  // the current footprint. The next admission pass sees both at the new size.
  return (cases === u.bytes || cases > ceiling) && returnIdleGrants();
}
// Every SAMPLE_MS: each running step's charge; a step whose charge nears its
// grant, or passed it, wants more -- a quarter of its grant, at least 64 MiB,
// beyond what it is over by -- which the reservation's slack gives at once,
// or else the run's growth; and each slice's runaway bound follows its grant.
// The charge leaves out file pages and reclaimable slab, as the ledger's
// does. Yielding keeps this already-started cohort able to finish; pending
// steps remain forbidden by schedule's start check.
// The same clock samples what the gate run holds on the landing p90's basis
// (live-admission.ts's RunPeakSampler), for the trial log.
const memoryClock = setInterval(() => { runPeaks?.sample(); watchMemory(); }, SAMPLE_MS);
memoryClock.unref();
/** @param {{extra:number,charge:number}} r */
const standingGrant = (r, returnMargin = false) => Math.min(r.extra, returnMargin ? r.charge : peakReservation([Math.max(1, r.charge)]));
const returnIdleMargin = () => outrankedNow && reservation?.higherPriorityWait?.()?.shortfallBytes === 0;
function returnIdleGrants(returnMargin = false) {
  let returned = false;
  for (const [name, r] of running) {
    if (!r.elastic || r.draining || r.admissionFailure || tokensOf(name, r) !== 0) continue;
    if (r.extra > 0) sampleStep(r);
    const retained = standingGrant(r, returnMargin);
    returned ||= retained < r.extra;
    r.extra = retained;
    r.want = 0;
  }
  return returned;
}
function watchMemory() {
  if (stopping || summaryWritten) return;
  if (reservation && !reservation.active()) {
    stop(`memory: gate run reservation ${reservation.id} ended while the run was active`);
    return;
  }
  account();
  if (reservation) outranked();
  let ceilingChanged = false;
  if (observedGrowthCapacity !== undefined && reservation?.growthCapacity && host.now() - growthCapacityAt >= 1000) {
    const previous = growthCeiling();
    observedGrowthCapacity = reservation.growthCapacity();
    growthCapacityAt = host.now();
    ceilingChanged = previous !== growthCeiling();
  }
  let idleReturned=false, returnMargin;
  for (const [name, r] of running) {
    if (r.draining || r.admissionFailure) continue;
    sampleStep(r);
    if (r.phase?.next) continue;
    // Idle pooled workers have no case promise while priority yields. Their
    // actual charge retains the same margin; historic extras may return only
    // as those resources drain. Active cases keep their complete grant.
    if((outrankedNow||observedGrowthCapacity!==undefined&&growthCeiling()<capacity)&&r.elastic&&tokensOf(name,r)===0){
      returnMargin ??= returnIdleMargin();
      const retained=standingGrant(r,returnMargin);
      idleReturned ||= retained<r.extra||r.want>0;r.extra=retained;r.want=0;
      continue;
    }
    const grant = limitOf(name, r);
    if (stopping) { r.want = 0; continue; }
    if (r.charge >= grant - nearGrant(grant)) r.want = Math.max(r.want, Math.ceil((Math.max(0, r.charge - grant) + growthOf(grant)) / MIB) * MIB);
  }
  feedSteps();
  publishToCome();
  for (const [name, r] of running) if (!r.draining && !r.admissionFailure && !r.phase?.next) applyBound(name, r);
  if (ceilingChanged || idleReturned || [...running.values()].some(r => r.phase?.next)) schedule();
  else if ([...running.values()].some(r => r.want > 0)) adjustMemory();
}
// The run's growth still to come, for the live line, from its running steps
// (step-scheduling.ts's partsToCome).
const stepsToCome = () => partsToCome([...running].map(([name, r]) => ({ grant: grantOf(name, r), charge: r.charge ?? 0,
  basis: r.phase?.current.basis ?? sizing(BY_NAME.get(name)).basis })), reserved());
// What it published last, and when. A rise is published at once, a fall of
// more than a few blocks at most once a second; one write at a time.
let toComePublished = Math.floor(BLOCK / RESERVATION_PER_PEAK), toComeAt = 0, toComeWriting = false;
const TO_COME_STEP = 64 * MIB;
function publishToCome() {
  if (!reservation || toComeWriting || stopping || summaryWritten) return;
  const now = stepsToCome(), at = host.now(), change = now - toComePublished;
  if (!(change >= TO_COME_STEP || (-change >= 4 * TO_COME_STEP && at - toComeAt >= 1000))) return;
  toComeWriting = true;
  // Written only against the bytes it was computed from: a growth or shrink
  // meanwhile skips it, and the next sample computes again.
  reservation.toCome(now, reserved()).then(written => { if (written) { toComePublished = now; toComeAt = at; } },
    error => process.stderr.write(`run.mjs: the memory ledger kept the run's last growth still to come: ${error.message}\n`))
    .finally(() => { toComeWriting = false; });
}
// What running steps want beyond their grants, from the reservation's slack.
function feedSteps() {
  for (const [name, r] of running) {
    if (r.draining || r.phase?.next || r.want <= 0) continue;
    const free = reserved() - used().bytes - withholdBytes;
    if (free <= 0) continue;
    const give = Math.min(r.want, free);
    r.extra += give;
    r.want -= give;
    r.grown += give;
    process.stderr.write(`-- ${name}: memory grown by ${gib(give)} to ${gib(limitOf(name, r))} (charge ${gib(r.charge)})\n`);
  }
}
// Moves a step's slice's MemoryMax to the runaway bound of its grant. Lowered
// -- an elastic step's tokens given back -- only once its charge is clear of
// the lower bound, so no running step is killed for what it already holds.
function applyBound(name, r) {
  const held = r.scope.limits.max;
  let max = runawayBound(limitOf(name, r));
  if (max < held && r.charge + nearGrant(max) > max) max = held;
  const cases=caseMemory.caps(name);
  // Retain a larger boundary until its charges drain, but only an admitted
  // case cap or grant can raise it. Live use cannot outrun its runaway bound.
  if(Math.max(max,cases)<r.scope.workerLimit)sampleStep(r);
  void r.scope.caseLimit(Math.max(cases,Math.min(r.scope.workerLimit,Math.ceil((r.charge??0)*1.25))))
    .catch(error=>stop(`case memory: ${name} worker cap failed: ${error.message}`));
  if (max === held) return;
  r.scope.limit({ max })
    .catch(error => process.stderr.write(`run.mjs: ${name}'s runaway bound stays at ${gib(r.scope.limits.max)}: ${error.message}\n`));
}

const noteSize = () => { memoryRecord.peak_bytes = Math.max(memoryRecord.peak_bytes, reserved()); };

// Whether a request of higher priority than the run's waits in the ledger (see "Memory").
function outranked() {
  if (!reservation) return false;
  const now = Date.now();
  if (now - outrankedRead < 1000) return outrankedNow;
  outrankedRead = now;
  let answer = false;
  try { answer = reservation.outranked(); }
  catch (error) {if(isCommandExit(error))throw error; process.stderr.write(`run.mjs: cannot read the memory ledger's queue: ${error.message}\n`); }
  if (answer && !outrankedNow) {
    outrankedSince = now;
    yieldingCohort = new Set(running.keys());
    memoryRecord.outranked++;
    process.stdout.write("  memory: a request of higher priority than the run's waits in the ledger: the run starts no new steps and gives back what it does not use\n");
  } else if (!answer && outrankedNow) {
    memoryRecord.outranked_s += (now - outrankedSince) / 1000;
    yieldingCohort = null;
    process.stdout.write(`  memory: no request of higher priority waits any more: the run goes on after ${Math.round((now - outrankedSince) / 1000)} s\n`);
  }
  outrankedNow = answer;
  // A token can discover the higher priority waiter before any case starts.
  // Then no case completion is available to schedule the run again.
  if (answer && !stopping && !summaryWritten) lookAgain();
  return answer;
}

// Outranked, the run may have nothing left that would schedule it again, so
// it looks at the ledger again every second until it goes on.
function lookAgain() {
  outrankedLook ??= setTimeout(() => { outrankedLook = null; schedule(); }, 1000);
}

function observeStepBounds() {
  const u = used(), now = host.now();
  for (const r of running.values()) r.observeBound?.(now, u);
}

/** The steps this run sizes without a measurement of their own in this target's history. */
const unmeasured = () => plan.filter(name => MEMORY.get(name)?.basis !== "measured");

/**
 * The run's reservation, before anything of it starts: one block, at its
 * priority, with each planned step's own sized from the history.
 */
async function reserveMemory() {
  ({ totalBytes } = machineMemory(env));
  capacity = totalBytes - SYSTEM_FLOOR_BYTES;
  planMemory();
  // The reservation the launcher hands over (the landing build's) ends as
  // this one is admitted. It is the run's to take once: nothing the run
  // starts carries it, and no re-entry of the gate's environment revives it
  // (canonical-environment.ts).
  const replaces = env.NTS_MEMORY_HANDOVER || undefined;
  delete env.NTS_MEMORY_HANDOVER;
  // A run always holds its own: its size moves with its steps, which only its
  // holder can do. One handed down by its launcher stays the launcher's, and
  // the run draws on what that one has unused first, so a launcher that
  // waits for its run never holds the run's memory from it.
  const own = { ...env };
  delete own[RESERVATION_ENV];
  const asked = Date.now();
  // Only the steps' slice can release its charge while the runner yields.
  // MemAvailable already reflects the runner outside that slice. A head that
  // needs that base charge lets the runner finish its remaining steps.
  reservation = await reserve({ bytes: BLOCK, what: `gate run ${RUN_DIR}`, priority: PRIORITY, owner: { cgroup: scopes.group }, unmeasured: unmeasured(), replaces,
    toCome: Math.floor(BLOCK / RESERVATION_PER_PEAK),
    drawsOn: LAUNCHER_RESERVATION },
    { env: own, signal: startupAbort.signal, observe: observeGrowth, report: (line) => process.stdout.write(`  ${line}\n`) });
  memoryRecord.waited_s += (Date.now() - asked) / 1000;
  // Its end, under the id its start was given: the reservation's (live-admission.ts).
  runFollow = trialFollow(reservation.ledger, reservation.id, env, { settle: false, report: (line) => process.stderr.write(`run.mjs: ${line}\n`) });
  runFollow?.observe(scopes ? scopes.group : null);
  if (scopes) {
    runPeaks = new RunPeakSampler(host, PRIORITY, scopes.group);
    runPeaks.sample();
    runPeaks.pressure(reservation.ledger, reservation.id, "start", (line) => process.stderr.write(`run.mjs: ${line}\n`));
  }
  noteSize();
}

// After every scheduling pass: grow by what waits, withdraw a growth nothing
// needs any more, give back slack beyond two blocks. Yielding retains only
// the already-started cohort's demand and may grow only to let it drain.
function adjustMemory() {
  if (stopping || summaryWritten || !reservation || drainReturn) return;
  // A step whose listing is out may still pass and start what needs it:
  // the run keeps its memory, and its place in the ledger, until it is back.
  const listing = auditPending.size > 0;
  if (!listing && running.size === 0 && reservation.drained > 0) {
    // Nothing in the finishing cohort remains. Return its protected grant
    // before a pending step can become new draining work; re-enter next turn.
    memoryRecord.shrinks++;
    const owner = reservation, bytes = owner.drained;
    // Publish the flight before shrink can change the local amount. Every
    // competing scheduler joins it until the locked rewrite and next turn.
    drainReturn = Promise.resolve().then(() => owner.shrink(bytes));
    drainReturn.then(() => setImmediate(() => { drainReturn = null; schedule(); }), error => {
      drainReturn = null; stop(`memory: cannot return drained grant: ${String(error)}`);
    });
    return;
  }
  const u = used(), yielding = outranked(), ceiling = growthCeiling();
  const wanted = [...running.values()].reduce((sum, r) => sum + (r.draining || r.phase?.next ? 0 : r.want), 0);
  const phases = waitingPhases().map(({growth}) => u.bytes + growth);
  const drainTarget = Math.max(Math.min(ceiling, u.bytes + wanted), tokenDemand(u, 0, 0), ...phases.filter(bytes => bytes <= ceiling));
  // Keep pending step wants until sampling feeds them into grants, and the
  // next step's known need until its growth ticket is published.
  // Releasing first lets a later neighbour decide inside the handoff gap,
  // before the ledger can give this admitted run's growth its existing place.
  const keep = Math.max(1, u.bytes, memoryWanted, Math.min(ceiling, Math.max(drainTarget + withholdBytes, u.bytes + withholdBytes + 2 * BLOCK)));
  const normalBack = yielding ? reserved() - Math.max(1, u.bytes, drainTarget) : Math.floor((reserved() - keep) / BLOCK) * BLOCK;
  // A verified phase change can return its obsolete promise even within the
  // ordinary slack window. Preserve any already claimed demand in this run.
  const phaseBack = Math.min(phaseReturnBytes,
    reserved() - Math.max(1, memoryWanted, drainTarget + withholdBytes));
  const back = Math.max(normalBack, phaseBack);
  phaseReturnBytes = 0;
  // A controller stopped for the combined footprint has yet to return its
  // live charge. Keep the grant for the smaller cohort until that scope closes.
  if (back > 0 && !listing && ![...running.values()].some(r => r.admissionFailure)) {
    memoryRecord.shrinks++;
    reservation.shrink(back).catch(error => process.stderr.write(`run.mjs: the memory ledger kept the ${gib(back)} the run gave back: ${error.message}\n`));
  }
  let ordinaryTarget = 0;
  if (!yielding) {
    const demand = [memoryWanted, tokenDemand(u), ...phases];
    // Take fitting work first. When every remaining demand needs unledgered
    // memory back, keep the smallest useful ticket without rounding it up.
    const fitting = Math.max(Math.min(ceiling, u.bytes + withholdBytes + wanted), ...demand.filter(bytes => bytes <= ceiling));
    const waiting = Math.min(...demand.filter(bytes => bytes > ceiling && bytes <= capacity));
    ordinaryTarget = fitting > reserved() || waiting === Infinity ? fitting : waiting;
  }
  const target = yielding ? drainTarget : ordinaryTarget;
  const gap = target - reserved();
  // A higher head can need the live charge of this cohort back. A block of
  // slack can keep its completion lease queued even when that lease fits now.
  const bytes = yielding || target > ceiling ? gap : Math.min(Math.ceil(gap / BLOCK) * BLOCK, ceiling - reserved());
  const draining = bytes > 0 && bytes <= Math.ceil(Math.max(0, drainTarget - reserved()) / BLOCK) * BLOCK;
  if (growth) {
    // Running work can drain while this ticket waits. Keep a useful partial
    // grant, but withdraw an excess before its stale size blocks a fitting job.
    // Its finally schedules the replacement only after cancellation settles.
    if ((bytes < growth.bytes || yielding && !growth.draining) && !growth.withdrawn) { growth.withdrawn = true; growth.controller.abort(); }
    return;
  }
  if (bytes <= 0 || yielding && !draining) return;
  const controller = new AbortController(), asked = Date.now();
  growth = { bytes, draining, controller, withdrawn: false };
  reservation.grow(bytes, { signal: controller.signal, draining }).then(() => {
    // Admission has just confirmed this much room. Use it at the next start
    // instead of waiting for the sampler to replace an older shortfall.
    if (reservation?.growthCapacity && observedGrowthCapacity !== undefined)
      observedGrowthCapacity = Math.max(observedGrowthCapacity, reserved());
    memoryRecord.growths++;
    noteSize();
  }, error => {
    if (controller.signal.aborted) { memoryRecord.withdrawn++; return; }
    // The ledger failed under the run: no step can be given memory now.
    reportMemoryFailure(error,line=>process.stderr.write(line+"\n"),stop);
  }).finally(() => {
    memoryRecord.waited_s += (Date.now() - asked) / 1000;
    growth = null;
    // A grant can settle immediately. Let sampling, feeding and child exits
    // run before the next adjustment instead of chaining fulfilled promises.
    setImmediate(schedule);
  });
}

function schedule() {
  // A priority recheck can fire while the oracle seal is being captured.
  // The empty queue during startup does not mean that every step has drained.
  if (preparing || stopping || summaryWritten || drainReturn) return;
  if (running.size === 0 && (reservation?.drained ?? 0) > 0) { adjustMemory(); return; }
  rejectUnfittableCases();
  const yielding = outranked();
  if ([...running.values()].some(r => r.phase?.next)) {
    advancePhases();
    if (yieldIdleForHandoffs()) advancePhases();
  }
  let progressed = true;
  while (progressed) {
    progressed = false;
    withhold = 0;
    withholdBytes = 0;
    memoryWanted = 0;
    let unledgeredWanted = 0;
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
      // anything else: while it waits for disk it withholds no slot, keeps
      // back no returned token and asks the ledger for no memory. Admitted
      // here, it takes nothing: its start below reads statfs once more.
      const waitingDisk = diskAdmissions.get(name);
      if (waitingDisk && !waitingDisk.lease) {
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
      if (yielding) continue;
      const u = used();
      const granted = admit(step, u);
      if (granted.impossible) {
        finish(name, "FAIL", granted.impossible);
        pending = pending.filter((n) => n !== name);
        process.stderr.write(`-- ${name}: ${granted.impossible}\n`);
        report(name);
        if (FAIL_FAST) { stop(FAIL_FAST_STOP); return; }
        progressed = true;
        break;
      }
      if (granted.slots === 0) {
        // Short of slots or memory, it no longer waits for disk.
        const refused = diskAdmissions.get(name);
        if (refused && !refused.lease) endDiskWait(refused);
        const short = granted.short ?? 0;
        if (short > 0 && !memoryWanted) memoryWanted = reserved() + short;
        unledgeredWanted ||= granted.unledgeredTarget ?? 0;
        // The first step in order that waits for slots or memory has tokens
        // kept for it as elastic workers give them back, or elastic steps --
        // which ask again the moment a case ends -- would take each one as it
        // frees and a fixed step would wait for a gap that never comes. Its
        // memory is kept too once the reservation holds it beside the fixed
        // steps; until then it comes from a growth (see "Memory").
        // Returning elastic grants cannot free resources held by fixed steps.
        // Reserve only if those returns could make the candidate fit.
        if (!step.elastic && !withhold && !(step.lock && u.locks.has(step.lock))) {
          const fixed = used(false), ceiling = growthCeiling() - (reservation?.drained ?? 0);
          const slots = fittingWidth(step, Math.min(width(name), SLOTS - fixed.slots, step.fe ? FRONTENDS - fixed.fe : Infinity), ceiling - fixed.bytes);
          if (slots > 0) {
            const bytes = stepBytes(step, slots);
            withhold = fixedReservation({ ...step, min: Math.min(slots, step.min ?? Math.max(1, Math.ceil(step.slots / 2))) }, bytes, fixed,
              { slots: SLOTS, bytes: ceiling, fe: FRONTENDS });
            withholdBytes = withhold && fixed.bytes + bytes <= reservedForStarts() ? bytes : 0;
          }
        }
        continue;
      }
      // Its temporary first: waiting for disk, it holds no slot and no memory.
      if (step?.ownTemporary) {
        const admitted = admitDisk(step.name);
        if (admitted === null) continue;
        if (admitted === false) { progressed = true; break; }
      }
      pending = pending.filter((n) => n !== name);
      start(step, granted.slots, granted.rider);
      progressed = true;
      break;
    }
    // A fixed step waiting on unledgered memory leaves fitting fixed demand
    // visible. It can ask for its exact minimum once that work has run.
    memoryWanted ||= unledgeredWanted;
  }
  grant();
  if (rejectBlockedControllers()) grant();
  adjustMemory();
  if (pending.length === 0 && running.size === 0 && auditPending.size === 0) done();
  else if (outrankedNow && !summaryWritten) lookAgain();
}

function start(step, slots, rider = false) {
  const bound = boundOf(step);
  const testUnits=step.name==='tests'&&rustTests?testForecast(step,slots):undefined;
  let scope;
  // Its slice bounds a runaway from the start (see "Memory").
  const elastic = Boolean(step.elastic && tokenAddr), grant = elastic ? tokenBytes(step) : stepBytes(step, slots);
  const startupDirectory = elastic ? join(normalized.temporary.path, "worker-startup", step.name) : undefined;
  try { scope = scopes.step({ max: runawayBound(grant) }); }
  catch (error) {if(isCommandExit(error))throw error;
    finish(step.name, "INSTRUMENT", `step scope setup failed: ${error.message}`, { instrument: { kind: "tooling-setup", verdict: "INSTRUMENT" } });
    report(step.name); stop(`step scope setup failed: ${error.message}`); return;
  }
  try{diagnostics?.beginStep(step.name);}catch(error){if(isCommandExit(error))throw error;diagnosticsFailure=String(error);stop(`host observation: ${error}`);return;}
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
  catch (error) {if(isCommandExit(error))throw error; stop(`host observation: ${step.name}'s CPU: ${error}`); return; }
  const firstPhase = step.memoryPhases?.[0];
  /** @type {StepPhases | undefined} */
  const phase = firstPhase === undefined ? undefined : {
    current: {name:firstPhase, ...sizingPhase(step, firstPhase), started:new Date().toISOString(), peak:0, events:{own_oom:0,oom_kill:0}},
    finished: [],
  };
  /** @type {ReturnType<StepPhaseChannel['dispatch']> | undefined} */
  const phaseDispatch = phase && phaseChannel?.dispatch(name => requestPhase(step, owned, name));
  const log = join(RUN_DIR, `${step.name}.log`);
  const timeFile = join(RUN_DIR, `${step.name}.gnu-time`);
  rmSync(join(RUN_DIR, `${step.name}.instrument.json`), { force: true });
  const fd = openSync(log, "w");
  let cmd = ["sh", join(HERE, "all.sh"), "--call", step.name];
  if (existsSync("/usr/bin/time")) cmd = ["/usr/bin/time", "-f", "%e %U %S %M", "-o", timeFile, ...cmd];
  if (!step.favoured && FAVOURED_PLANNED()) cmd = ["nice", "-n", "5", ...cmd];
  const launch = scope.command(cmd[0], cmd.slice(1));
  // Its window opens before its first process can write.
  treeAudit?.started(step.name);
  const child = spawn(launch.command, launch.args, {
    cwd: ROOT,
    env: stepEnv(step, slots, scope, startupDirectory, phaseDispatch?.handoff),
    stdio: ["ignore", fd, fd],
    detached: true,
  });
  closeSync(fd);
  const started = Date.now();
  // `extra`: what it grew by while it ran; `want`: what it waits to grow by;
  // `grown`: what it grew by in all.
  const owned = { child, slots, started, rider, elastic, scope, phase, draining: false, overBound: false, peakCharge: undefined,
    charge: 0, extra: 0, want: 0, grown: 0, admissionFailure: /** @type {string | undefined} */ (undefined) };
  running.set(step.name, owned);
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
    const held = tokensOf(step.name, owned);
    const waiting = stepBoundWait({ elastic, held, outranked: outrankedNow,
      requests: Iterator.from(tok.offers()).filter(request => request.step === step.name).map(request => request.bytes ?? tokenBytes(step)),
      freeSlots: SLOTS - u.slots - withhold, freeFrontends: step.fe ? FRONTENDS - u.fe : Infinity,
      freeBytes: tokenFreeBytes(u.bytes),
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
    outranked();
    let sample;
    try { sample = sampleCpu(); }
    catch (error) {if(isCommandExit(error))throw error; stop(`host observation: ${step.name}'s CPU: ${error}`); return; }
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
    // A last sample of its slice, whose processes have exited: it still exists until the drain.
    let last;
    try { last = sampleCpu(); }
    catch (error) {if(isCommandExit(error))throw error; stop(`host observation: ${step.name}'s CPU: ${error}`); }
    boundState = last ? boundClock.observe(last.atMs, undefined, last.cpu) : boundClock.observe(host.now());
    // A last sample, of whatever of the step still runs: a step shorter than
    // the sampling interval is measured by it.
    sampleStep(owned);
    owned.draining = true;
    phaseDispatch?.revoke();
    if (owned.phase?.next) {
      owned.phase.next.reject(Error(`${step.name}: step ended during the phase handoff`));
      await owned.phase.applying;
    }
    let drained, cleanupError, entered, entryError;
    try { entered = scope.entry(); } catch (error) {if(isCommandExit(error))throw error; entryError = `step scope entry was not proved: ${error.message}`; }
    try { drained = await scope.drain(); }
    catch (error) {if(isCommandExit(error))throw error;
      cleanupError = `step scope cleanup failed: ${error.message}`;
      scopeCleanup = { state: "error", reason: cleanupError };
      stop(cleanupError);
    }
    try{await checkStream?.reaped(step.name);}catch(error){if(isCommandExit(error))throw error;caseCosts?.errors.push(`check telemetry drain: ${String(error)}`);}
    // Nothing of the step can write its temporary now.
    try { if (drained) releaseDisk(step.name); }
    catch (error) {if(isCommandExit(error))throw error; cleanupError ??= `step temporary cleanup failed: ${errorText(error)}`; stop(cleanupError); }
    let stepDiagnostics;
    try{stepDiagnostics=diagnostics?.endStep(step.name);}catch(error){if(isCommandExit(error))throw error;diagnosticsFailure=String(error);cleanupError=`step host observation failed: ${error}`;stop(cleanupError);}
    running.delete(step.name);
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
    if(drained){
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
    // What the step held at most, sampled on the ledger's basis, against the
    // most the run counted it for: its reservation, or one token's for each
    // of the most tokens it held at once. `memory_peak_bytes`, the slice's own
    // memory.peak read once its last process had exited, is the exact bound,
    // page cache included.
    const units = step.elastic ? Math.max(1, elastic ? tok.peak.get(step.name) ?? 0 : slots) : 1;
    const sized = testUnits ?? sizing(step), peak = owned.peakCharge ?? null, reservedBytes = testUnits ? grant : sized.bytes * units;
    // What it was counted for at its end, what it grew by, its runaway
    // bound, and the processes the kernel killed there (`memory.events`, read
    // as its slice emptied).
    let events = null;
    try { events = scope.memoryEvents(); } catch(__ntsCommandExit) {if(isCommandExit(__ntsCommandExit))throw __ntsCommandExit; /* the slice was never read */ }
    const phases = owned.phase && [...owned.phase.finished,
      phaseRecord(owned.phase.current, events, limitOf(step.name, owned), scope.workerLimit)];
    const phaseKilled = phases?.findLast(row => row.killed > 0);
    const memory = { peak_bytes: peak, reserved_bytes: reservedBytes, over: (peak !== null && peak > reservedBytes) || (phases?.some(row => row.over) ?? false), basis: sized.basis,
      grant_bytes: limitOf(step.name, owned), grown_bytes: owned.grown, bound_bytes: scope.workerLimit,supervisor_bound_bytes:scope.limits.max,
      killed: events === null ? null : events.own_oom > 0 ? events.oom_kill : 0, ...(phases ? {phases} : {}),
      // Why the kernel killed any of its processes (step-scope.ts's killCause).
      kill_cause: events === null ? null : killCause(events, ancestorsAtStart, ancestorOoms(host, scope.group)) };
    if (owned.grown > 0) memoryRecord.steps_grown++;
    if (memory.killed > 0) memoryRecord.steps_killed++;
    const extra = { exit: code, signal, wall, cpu, user, sys, cpu_measure:measurement?.cpu_measure,gnu_time:gnuTime,maxrss_kb: maxrss, slots, log, started_at: new Date(started).toISOString(), scope: drained, scope_entry: entered,
      diagnostics:stepDiagnostics, memory, memory_peak_bytes: scope.memoryPeakBytes, ...(diskSummaries.has(step.name) ? { disk: diskSummaries.get(step.name) } : {}), bound_s: bound.seconds, bound_basis: bound.basis,
      bound_cpu_s: cpuBound,
      bound_clock: { execution_s: execution, startup_s: boundState.startup_s, admission_wait_s: boundState.waited_s, cpu_s: boundState.cpu_s, cpu_lost_s: boundState.cpu_lost_s,
        stalled_s: boundState.stalled_s, ...(STEP_CEILING === undefined ? {} : { wall_ceiling_s: STEP_CEILING }) } };
    caseMemory.flush(step.name);
    if (oracleCapture) extra.oracle_capture = oracleCapture;
    if (elastic) Object.assign(extra, { elastic: true, peak_tokens: tok.peak.get(step.name) ?? 0, token_s: Math.round(tok.used.get(step.name) ?? 0) });
    if(testUnits)Object.assign(extra,{test_units:{forecast:testUnits,cpu_basis:testUnits.missing.length?'safety-allowance':'measured',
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
    } else if (owned.admissionFailure) {
      finish(step.name, "FAIL", owned.admissionFailure, extra);
    } else if (owned.overBound) {
      const reason = boundFailure;
      finish(step.name, "INSTRUMENT", reason, { ...extra, instrument: { kind: "step-bound", verdict: "INSTRUMENT", reason } });
    } else if (stopping && !instrument && (signal || code !== 0)) {
      // A step stopped with the rest is not run, unless its own instrument
      // (a capture seal that changed, say) says more than the stop does.
      finish(step.name, "NOT RUN", interrupted ? `stopped: ${interrupted}` : "stopped by fail-fast", { ...extra, stopped: true });
    } else if (entryError) {
      finish(step.name, "INSTRUMENT", entryError, { ...extra, instrument: { kind: "tooling-setup", verdict: "INSTRUMENT", reason: entryError } });
    } else if (phaseKilled || memory.killed > 0 && (signal || code !== 0) && !instrument) {
      // Killed at its runaway bound: memory, never a verdict about the change.
      const result = phaseKilled ?? memory;
      const subject = phaseKilled ? `phase ${phaseKilled.name}` : 'the step';
      const reason = `memory: the kernel killed ${result.killed} process(es) of ${subject} at its runaway bound of ${gib(result.bound_bytes)} (counted for ${gib(result.grant_bytes)}); ${signal ? `killed by ${signal}` : `exit ${code}`}`;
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
    if (peak > 0 && !owned.overBound && !owned.admissionFailure && !cleanupError && !spawnError && results.get(step.name).verdict !== "NOT RUN") {
      observations.set(step.name, { unit: sized.unit, peak: Math.ceil(peak / units) });
    }
    if (phases && !cleanupError && !spawnError) {
      // Completed earlier phases still measure their full lifetimes. A
      // killed phase's sampled peak is a lower bound. Only use that sample
      // for learning if it actually observed the phase exceeding its grant.
      const completedPhases = phases.slice(0, owned.overBound || results.get(step.name).verdict === "NOT RUN" ? -1 : undefined);
      phaseObservations.set(step.name, completedPhases.filter(row => row.killed === 0 || row.peak_bytes > row.reserved_bytes)
        .map(row => ({name:row.name, peak:row.peak_bytes})));
    }
    if (memory.over) reservation?.noteOver(step.name).catch(error => process.stderr.write(`run.mjs: the memory ledger's entry does not say ${step.name} is over: ${error.message}\n`));
    report(step.name);
    if (step.name === "build" && results.get("build").verdict === "PASS") identify();
    if (results.get(step.name).verdict === "FAIL" && FAIL_FAST && !stopping) {
      stop(FAIL_FAST_STOP);
    }
    if (!stopping) schedule();
    else if (running.size === 0 && auditPending.size === 0) done();
  };
  child.on("exit", (code, signal) => { void complete(code, signal); });
  child.on("error", error => { void complete(null, null, error); });
}

function stop(why) {
  if (stopping) { if (why.startsWith("signal")) interrupted = why; return; }
  stopping = true;
  startupAbort.abort(new Error(why));
  // A growth that waits is withdrawn: nothing will start to use it.
  growth?.controller.abort();
  interrupted = why;
  for (const name of pending) finish(name, "NOT RUN", why, { stopped: true });
  pending = [];
  for (const [, r] of running) {
    try { r.scope.kill(); }
    catch (error) {if(isCommandExit(error))throw error; scopeCleanup = { state: "error", reason: `cannot cancel ${r.scope.slice}: ${error.message}` }; }
  }
  if (running.size === 0 && auditPending.size === 0 && !preparing) done();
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
    try { releaseDisk(name); } catch (error) { if (isCommandExit(error)) throw error; process.stderr.write(`${name}: its temporary was not removed: ${errorText(error)}\n`); }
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
  if (outrankedNow) memoryRecord.outranked_s += (Date.now() - outrankedSince) / 1000;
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
  const green = runIsGreen();
  const oracleSetup=terminalOracleSetup??null;
  const temporary = temporaryDisposition ?? {path:env.TMPDIR,state:"kept: temporary lifetime did not close"};
  process.stderr.write(`gate tmp: ${temporary.state}: ${temporary.path}\n`);
  const wall = (Date.now() - startedAt) / 1000;
  const costsSummary = await caseCosts?.summary(plan.map(name => ({ name, ...results.get(name) }))) ?? { version: 1, status: "unavailable" };
  if('steps' in costsSummary)for(const name of plan){
    const phases=costsSummary.steps[name]?.census_phases;
    if(phases)results.get(name).phases=phases;
  }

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
    if (r.memory?.over) lines.push(color(33, `  OVER     ${name.padEnd(24)} held ${gib(r.memory.peak_bytes)}, past its ${gib(r.memory.reserved_bytes)} reservation`));
  }
  for (const s of slow) {
    lines.push(color(31, `  SLOWER   ${s.name.padEnd(24)} ${s.kind} ${Math.round(s.now)}s, ${s.ratio.toFixed(1)}x its baseline of ${Math.round(s.was)}s (tooling/gate/times.tsv)`));
  }
  if (memoryRecord.steps_grown || memoryRecord.steps_killed) {
    lines.push(`  memory: ${memoryRecord.steps_grown} step(s) grown while they ran, ${memoryRecord.steps_killed} killed at their runaway bounds`);
  }
  lines.push(`  ${plan.length} requested: ${counts.PASS} PASS, ${counts.FAIL} FAIL, ${counts.INSTRUMENT} INSTRUMENT, ${counts.SKIPPED} SKIPPED, ${counts["NOT RUN"]} NOT RUN in ${Math.round(wall)}s  (slots ${SLOTS}, memory ${gib(memoryRecord.peak_bytes)} at most at ${PRIORITY} priority, ${Math.round(memoryRecord.waited_s)}s waited, frontends ${FRONTENDS})`);
  if (FAIL_FAST) lines.push(color(33, "  NTS_GATE_FAIL_FAST: the first FAIL stopped the rest; they are NOT RUN, not passed"));
  lines.push(`  logs: ${RUN_DIR}`);
  for (const name of red) {
    const r = results.get(name);
    if (r.verdict === "FAIL") lines.push(`${color(31, "FAILED")}: ${name}`);
    else lines.push(`${color(31, r.verdict)}: ${name} -- ${r.reason}`);
  }
  for (const line of treeAudit ? knownWriteLines(treeAudit) : []) lines.push(color(33, line));
  for (const line of treeAudit ? sharedWriteLines(treeAudit) : []) lines.push(color(31, line));
  lines.push(green ? `\n${color(32, "green")}` : `\n${color(31, "red")}`);
  process.stdout.write(lines.join("\n") + "\n");

  const summary = {
    schema: 1,
    diagnostics:diagnostics?.report()??{version:1,state:"incomplete",error:diagnosticsFailure??"host observations did not start"},
    cpu_measure:STEP_CPU_MEASURE,
    environment: normalized.report,
    temporary,
    oracle_setup: oracleSetup,
    verdict: green ? "green" : "red",
    fail_fast: FAIL_FAST,
    interrupted,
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
    // The run's reservation in the machine's memory ledger: its largest size,
    // and how long its requests waited in the ledger's queue, all told.
    // The steps it sized without a measurement of their own, and those that
    // held more than they reserved (each step's row says by how much).
    memory: { priority: PRIORITY, reservation: reservation?.id ?? null, capacity_bytes: capacity, ...memoryRecord,
      history: HISTORY_FILE, unmeasured: unmeasured(), over: plan.filter(name => results.get(name)?.memory?.over) },
    requested: plan,
    accept_skip: [...ACCEPT_SKIP],
    steps: plan.map((name) => ({ name, ...results.get(name) })),
    slower: slow,
    case_costs: costsSummary,
    oracle_calls: dependencyCalls(null, running.size === 0 && results.size === plan.length),
    oracle_owners: terminalOwnerCalls ?? ownerCalls(undefined, running.size === 0 && results.size === plan.length),
  };
  try {
    writeFileSync(join(RUN_DIR, "summary.json"), JSON.stringify(summary, null, 2) + "\n");
    writeFileSync(
      join(RUN_DIR, "summary.tsv"),
      ["step\tverdict\twall_s\tcpu_s\tslots\treason"]
        .concat(plan.map((n) => { const r = results.get(n); return [n, r.verdict, r.wall?.toFixed(1) ?? "", r.cpu?.toFixed(1) ?? "", r.slots ?? "", r.reason ?? ""].join("\t"); }))
        .join("\n") + "\n",
    );
    const latest = join(dirname(RUN_DIR), "latest");
    rmSync(latest, { force: true });
    symlinkSync(RUN_DIR, latest);
  } catch (e) {if(isCommandExit(e))throw e;
    process.stderr.write(`could not write the summary files: ${e.message}\n`);
  }
  if (RECORD_TIMES) recordTimes();
  if (normalized.report.canonical) {
    const rust=results.get('tests');
    const warning = writeCostHistory(HISTORY_FILE, { steps: wholeSteps(plan, env).filter(name=>name!=='tests').map(name => {
      const r = results.get(name);
      return { name, verdict: r.verdict, cpu: r.cpu, cpu_measure:r.cpu_measure,memory: observations.get(name), phases: phaseObservations.get(name) };
    }),rustTests:rust?.verdict==='PASS'||rust?.verdict==='FAIL'?rust.test_units?.observed:undefined }, CPU_HISTORY);
    if (warning) process.stderr.write(`scheduling history unavailable: ${warning}\n`);
  }
  process.exitCode = interrupted && interrupted.startsWith("signal") ? 130 : green ? 0 : 1;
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
  catch(error){if(isCommandExit(error))throw error;process.stderr.write('tests scheduling: target inventory unavailable; using the safety allowance and machine share: '+String(error)+'\n');}
}
takeTreeLock();
// Reports and the tree lock outlive the broker, all workers and the ledger.
registerCommandCloser('gate run report '+RUN_DIR,{
  close:async({failures})=>{
    if(failures.length)scopeCleanup={state:'error',reason:failures.join('; ')};
    try{await writeSummary();}finally{releaseTreeLock();}
  },
});
registerCommandCloser('gate run resources '+RUN_DIR,{
  cancel:reason=>{
    tok.cancel();
    stop(reason.kind==='signal'?`signal ${reason.signal}`:`runner crashed: ${reason.error instanceof Error?reason.error.message:String(reason.error??'command failed')}`);
  },
  close:async()=>{
    if(!summaryWritten)stop('command completed before the gate finished');
    await startupClosed;await runClosed;
    growth?.controller.abort();clearTimeout(outrankedLook);clearInterval(costClock);clearInterval(memoryClock);
    /** @type {unknown[]} */
    const failures=[];
    try{tok.close();}catch(error){if(isCommandExit(error))throw error;failures.push(error);}
    try{await tok.closed;}catch(error){if(isCommandExit(error))throw error;failures.push(error);}
    try{await phaseChannel?.close();}catch(error){if(isCommandExit(error))throw error;failures.push(error);}
    if(checkStream){
      try{await checkStream.close();}catch(error){if(isCommandExit(error))throw error;caseCosts?.errors.push(`check telemetry close: ${String(error)}`);}
      caseCosts?.errors.push(...checkStream.errors);
    }
    try{diagnostics?.close();}catch(error){if(isCommandExit(error))throw error;diagnosticsFailure=String(error);failures.push(error);}
    try{if(resolutionSession){await closeNodeResolutionSession(resolutionSession);await resolutionClosed;}}catch(error){if(isCommandExit(error))throw error;failures.push(error);}
    // The gate run's peak and its cache-inclusive cgroup memory.peak are
    // evidence for the trial log. The landing owner (landing/run.ts) writes
    // the whole-landing peak that can size landing headroom.
    if(scopes&&reservation){
      /** @type {number | null} */
      let peak=null;
      const trialReport=(/** @type {string} */ line)=>process.stderr.write(`run.mjs: ${line}\n`);
      try{peak=host.cgroupMemoryPeak(scopes.group);}
      catch(error){if(isCommandExit(error))throw error;}
      try{
        runPeaks?.sample();
        const held=runPeaks?.peakBytes()??null;
        if(held!==null)recordRunPeak(reservation.ledger,PRIORITY,`gate run ${RUN_DIR}`,held,peak,trialReport);
        runPeaks?.pressure(reservation.ledger,reservation.id,"end",trialReport);
      }catch(error){if(isCommandExit(error))throw error;}
      try{runFollow?.observe(scopes.group);runFollow?.end(peak);}
      catch(error){if(isCommandExit(error))throw error;}
    }
    try{scopes?.close();}catch(error){if(isCommandExit(error))throw error;failures.push(error);}
    try{reservation?.release();}catch(error){if(isCommandExit(error))throw error;failures.push(error);}
    try{await reservation?.closed;}catch(error){if(isCommandExit(error))throw error;failures.push(error);}
    try{binaryPin?.release();}catch(error){if(isCommandExit(error))throw error;failures.push(error);}
    const setupLog=join(RUN_DIR,"oracle-setup.log");
    try{if(!existsSync(setupLog))writeFileSync(setupLog,"");terminalOracleSetup=captureCost(null,setupLog);}
    catch(error){if(isCommandExit(error))throw error;terminalOracleSetup={ownerStep:null,instrument:{kind:"tooling-setup",reason:String(error)}};}
    terminalOwnerCalls=ownerCalls(undefined,running.size===0&&results.size===plan.length);
    try{if(temporaryLifetime)temporaryDisposition=temporaryLifetime.close(runIsGreen(failures));}catch(error){if(isCommandExit(error))throw error;failures.push(error);}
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
let seedSetupFailure;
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
if(seedCommit!==undefined){
  const harness = git('-C',resolve(HARNESS,'../..'),'rev-parse','HEAD');
  const recipe = sha256(BUILD);
  if(identities.commit!==seedCommit || identities.dirty!==0)
    seedSetupFailure=`native counts held: expected a clean checkout of ${seedCommit}, found ${identities.commit ?? 'no commit'} with ${identities.dirty ?? 'unknown'} tracked edits`;
  else if(!harness || !recipe)seedSetupFailure='native counts held: the controller build recipe has no identity';
  else identities.count_seed={commit:seedCommit,harness,build_recipe_sha256:recipe};
}
if(!preparedCompilerFailure&&plan.includes('doctests')){
  try{
    const receipt=await prepareGateDoctests(plan,env,RUN_DIR,target,ROOT,startupAbort.signal);
    assignOwnedValues(env,{NTS_DOCTEST_PREPARATION:receipt});
  }catch(error){if(isCommandExit(error))throw error;doctestSetupFailure=String(error);}
}
// The workspace test step pins its compiler after Cargo refreshes it.
if (!seedSetupFailure && !plan.includes("build") && !testCompiler && preparedCompiler === undefined) identify();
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
  // The reading the memory ledger decides by.
  let memory = "memory unread";
  try { const m = machineMemory(env); memory = `${(m.totalBytes / GiB).toFixed(1)}G total, ${(m.availableBytes / GiB).toFixed(1)}G available`; } catch(__ntsCommandExit) {if(isCommandExit(__ntsCommandExit))throw __ntsCommandExit;}
  return `  machine: ${cores} cores, ${memory}, load ${readFileSync("/proc/loadavg", "utf8").split(" ").slice(0, 3).join(" ")}\n` +
    cgroup + `  environment:\n${lines.join("\n")}\n`;
}
// The run's scopes and its memory come before anything of it runs: every
// step's slice is under the run's own, the run's reservation in the memory
// ledger is measured as that slice, and the capture below runs inside the
// reservation. Without either, no step can run.
let setupFailure=preparedCompilerFailure??seedSetupFailure??doctestSetupFailure, dependencySealFailure;
try { if(!setupFailure)scopes = new GateScopes(env, { rank: PRIORITY, ownerFile: join(ROOT, "target/gate-scope-owner.json") }); }
catch (error) {if(isCommandExit(error))throw error; setupFailure = `step scope setup failed: ${error.message}`; }
if(diagnosticsFailure)setupFailure=`host observation setup failed: ${diagnosticsFailure}`;
if(!setupFailure&&scopes){
  try{diagnostics?.attachWorkers(scopes.pressureEndpoint());}catch(error){if(isCommandExit(error))throw error;diagnosticsFailure=String(error);setupFailure=`host observation setup failed: ${error}`;}
}
if (!setupFailure) {
  try { await reserveMemory(); }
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
  if (plan.some(name => BY_NAME.get(name)?.memoryPhases)) {
    try { phaseChannel = new StepPhaseChannel(); await phaseChannel.ready; }
    catch (error) { if (isCommandExit(error)) throw error; setupFailure = `memory phase channel: ${String(error)}`; }
  }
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
process.stdout.write(
  `gate: ${plan.length} step(s), ${SLOTS} slots, memory from the ledger at ${PRIORITY} priority, ${FRONTENDS} frontends; logs in ${RUN_DIR}\n` +
    `  nts ${ntsBin}${pinned.nts ? ` (run as ${pinned.nts})` : ""}\n` + settings() +
    `  steps: ${plan.join(" ")}\n` +
    (oracleRun ? "" : "  oracle: not captured; every requested step is treeOnly\n") +
    `  memory sized by ${HISTORY_FILE}` + (MEMORY.size && unmeasured().length
      ? `; unmeasured there, sized by the largest of their kind or their share of the machine: ${unmeasured().join(" ")}\n` : "\n"),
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
