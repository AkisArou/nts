import { coverageText, type OwnBestCoverage } from "../bench/own-best-coverage.ts";
import {runCleanup} from './cleanup.ts';
import {ALL_OWNERS,isUpkeepOwner,runUpkeepOwners,MAINTENANCE_OWNERS,startUpkeepPass,UPKEEP_OWNERS,upkeepOwner,upkeepUnit,type UpkeepEffects,type MaintenanceOwner,type UpkeepUnitOptions} from './upkeep.ts';
import {runCountMaintenance,runLightCount} from './hourly-count.ts';
import {hostObservations} from '../gate/host-observations.ts';
// The full-check controller owns scheduling and state. Its independent units
// can outlive it, so their command lines and outcomes are cross-version contracts.
// See docs/workflow.md, "After landing: the full check", for the schedule.
import { spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { isLandingEntryId } from "../landing/queue.ts";
import { withStateLock } from "../gate/state-file.ts";
import {ToolingInstrumentError} from '../gate/step-result.ts';
import {registerCommandCloser,runAsCommand} from '../differential/command-entry/main.ts';
import { appendFileSync, chmodSync, closeSync, copyFileSync, existsSync, fstatSync, mkdirSync, openSync, readdirSync, readFileSync, readSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, isAbsolute, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { stripVTControlCharacters } from "node:util";
import {candidateCommand} from '../landing/candidate-environment.ts';
import {launcherEnvironment} from '../landing/run.ts';
import {nodePin} from '../bootstrap/node.ts';
import { gateCpus, inheritedCpus } from "../gate/affinity.ts";
import { durableRecord } from "../gate/durable-record.ts";
import { admitJob, type JobAdmission } from "../gate/job-admission.ts";
import { alive, lineDir, readLine } from "../gate/live-admission.ts";
import type { Priority } from "../gate/ranks.ts";
import { hostTool, nodeToolchain } from '../gate/toolchain.ts';
import { adoptServiceEnvironment } from "../gate/service-environment.ts";
import { sharedCheckout } from "../landing/git.ts";
import { Pool, POOL_HOME, pruneLines } from "../landing/pool.ts";
import { prepareTree } from "../landing/service.ts";
import { boundBackground, look, newJob, pinnedModuleChanges, readOutcome, start, startAgain, systemdUnits, writeOutcome, type Job, type Outcome, type Seen, type Units, type UnitSpec, type WaitedUnitSpec } from "./background.ts";
import { admitController, CONTROLLER_FAILURES, countWithController, prepareMeasurementCode, readControllerSelection, runSupervisor, type ControllerSelection } from "./controller.ts";
import { pruneNodeCompileCache } from "./node-cache-retention.ts";
import { count as countMachine, countLines, countSurvey, gather, stopSlices as stopCountedSlices, type CountInput, type CountResult, type Stoppable } from "./count.ts";
import { aim, aimedAt, rejudge, changedCountInputs, countInstrumentAt, countInstrumentKey, countProbeKey, reachesAny, subjectWasUnmeasured, type CountInstrument, type CountProbeIdentity, type GreenBoundary, type Probe, type Reach, type SearchResult } from "./culprit.ts";
import { bisect } from "./bisect.ts";
import { changeSteps, readTree, type Tree } from '../gate/change-steps.ts';
import { STEPS } from '../gate/step-table.mjs';
import {isToolingTest} from "../gate/tooling-discovery.ts";
import { composeReverts, firstParents, Git, onFirstParent, recordedRevertSpan, RevertExecutionError, revertedBy, revertsIn, type RevertSpan } from "./git.ts";
import { partsOwed, partsReceipt } from "./landing-verdict.ts";
import { FULL_CHECK_RANK, MIXED_PROBE_CANDIDATE, interopUnmeasuredSubjects, measurementResult, measurementUnit, newMeasurement, pinnedGate, readBlockerFailures, readFailureIdentities, readSummary, readUnmeasuredSubjects, RUN_LIFECYCLE_FLOOR_S, SUBJECT_IDENTITY_STEPS, withBlockerSubjects,
  TOOLING_RAW_LOG, type Gate, type Measurement, type MeasurementRequest } from "./measure.ts";
import { MACHINE_DISK_RECLAIM, measuring, readMeasurementProgress, type MeasurementProgress } from "./measure-command.ts";
import { describeFullCheckDiskWait } from "./disk-wait.ts";
import { landedTimes, landingQueue, submitTo, type LandingAnswer, type LandingQueue } from "./queue.ts";
import { describeStartFailure, LANDING_HOME, Queue, readLandedSpan, type StartFailure } from "../landing/queue.ts";
import { applyAt, applyRecords, recordAt, recordsMessage, runPin, type Applier, type Recorder } from "./records.ts";
import { ACCEPTED_BASE } from "../gate/accepted-revision-data.ts";
import { appliedIn, countsText, DELTA_FILE, parseDelta } from "../records/delta.ts";
import { listedIn, type Listed } from "../records/pending.ts";
import { RECORDER_IDLE_SECONDS, RECORDS_CHECKPOINT_ENV } from "../records/recorder-command.ts";
import { RECORDING_SUPERSEDED } from "../records/recorder-core.ts";
import { newTest262Fails, newTest262FailsTask, writeNewFails } from "../records/test262-fails.ts";
import { ghIn, issueComment, landingSpanLabel, makeRevert, reopenIssue, revertIssueScope, scopedRevertPaths, selectRecordRevert, standDownComment, standDownLine, taskLine, type Finding, type StandDown } from "./revert.ts";
import { filterWithheldRecords, landedWithheldRecords, withheldRecordProof, withholdRecords } from "./withheld-records.ts";
import { issuesNamed } from "../tasks/links.ts";
import { benchmarkVerdict, benchWithLock, measureJob, publishAt, publishRecord, recoverLostBenchmark, type BenchmarkResult, type MeasureJob, type MeasureOutcome, type Publisher } from "./bench.ts";
import { BENCH_SESSION_STOP_MS, expireMeasurementBudget, readMeasurementUnit, stopBenchmarkMeasurement } from "./bench-session.ts";
import { coreGapWait, DEFAULT_SCHEDULE, dueNightly, lastNightly, nextNightly, nightlyMayStart, parseTimes, wideDecision, wideMemoryWaiter, WIDE_MIN_GAP_MS, WIDE_OFF, type Schedule } from "./schedule.ts";
import { layout as defaultLayout, PARTS, heldCulpritSearch, probeKey, readCount, readState, writeCount, writeState, answerTask, newTask, retainTaskHistory, type ActiveMeasurement, type ProbeMeasurement, type TaskAnswer, type BenchOutcome, type BenchPublication, type BenchRun, type CoreConfirmation, type CountRecord, type Culprit, type CulpritAction, type Doing, type Layout, type Measuring, type Part, type PartState, type RecordsRun, type RecordsRunOutcome, type RunRecord, type Searching, bisectDue, type BisectRequest, type Red, type ToolingCoverage, type SearchTip, type State, type WidePassEvidence, type WithheldRecord } from "./state.ts";
import { BENCH_UNIT, COUNT_DISPATCH_UNIT, COUNT_LOCK_FD, lowPriority, MEASUREMENT_UNIT, recordsUnitName } from "./unit.ts";
import { acceptCounts, countApprovalFault, NATIVE_COUNTS, nativeCountsStatus, nativeCountsText, snapshotOf, unusableBase, type NativeCountsStatus } from "./counts.ts";
import { COUNT_BACKENDS, absorbedCountApprovals, checkCountAcceptances, countApprovalKey, readCountAcceptancesAt, readSnapshots } from "../records/native-counts.ts";

const HOUR = 3_600_000, DAY = 24 * HOUR;
const HELD_RETRY_MS = HOUR / 2;
/** Oldest outstanding main change; measured core-cycle basis in docs/workflow.md. */

export type Effects = {
  layout: Layout;
  /** Git in a tree of the repository: refs are shared by every worktree. */
  git: Git;
  gate: Gate;
  /** Build both nightly binaries at verified in the bench tree's release target. */
  buildBench: (commit: string) => Measurement;
  /** The landing check's queue (queue.ts). */
  queue: LandingQueue;
  /** When each commit reached main, from the landing results; no Git-time proxy. */
  landedTimes: () => ReadonlyMap<string, string>;
  /** The suffix owned by one successful landing receipt. */
  landedSpan?: (culprit: string) => readonly string[] | undefined;
  /** A live higher-priority memory request, or null when none waits. */
  memoryWaiter: () => string | null;
  /** An authorized handoff requested by the supervisor. */
  restartTarget: () => string | null;
  /** Whether changes between these commits reach any of the failed steps. */
  reaches: (base: string, tip: string, steps: string[]) => boolean;
  /** What each of `commits` (first parents after `base`, up to `tip`) reaches by its own change (rangeReachEach). */
  reachEach: (base: string, tip: string, commits: string[]) => Reach[];
  /** The tooling test files the changes from `base` to `tip` reach by the landing's table (rangeToolingReach): none, some, or "all"; throws when git cannot answer. */
  toolingReach: (base: string, tip: string) => string[] | "all";
  /** The units the full check's independent work runs in. */
  units: Units;
  /** Request a stop by name for an owned benchmark measurement past its budget. */
  stopBenchmarkUnit?: (unit: string) => void;
  /** The production gate's independent worker. In-process gates supply their own results. */
  measurement?: { unit: string; code: () => string; source: (commit: string) => string; wait: () => Promise<void>;
    /** The capability its supervisor reclaims with while a candidate waits for disk (measurementUnit), or null for none. */
    diskReclaim: string | null };
  /** Approval evidence bytes, read from issue scratch by the record owner in production. */
  readCountEvidence?: (path: string) => Uint8Array;
  /** The Node a tree's own code runs on: the one its .tool-versions pins. */
  node: (tree: string) => string;
  /** One of the full check's trees at a commit, set up as pinned.sh sets a gate tree up: checked out, cleaned, its inputs linked. */
  checkout: (tree: string, commit: string) => void;
  /** main's own record-pending.ts --apply in a part's records tree at main (records.ts). */
  applier: Applier;
  /** Declared recorder module changed between the pinned tree and the application base. */
  recordsToolingChanged?: (tree: string, measured: string, main: string) => string | undefined;
  /** main's own run-record.ts publish of a night's run record, in the bench tree at main (bench.ts). */
  publisher: Publisher;
  /** Where pins live (pin.ts's PINS). */
  pins: string;
  /** Clock observed by the pin's exclusion and publication. */
  pinClock?: Parameters<typeof runPin>[5];
  /** Push a commit to the remote's `verified`. */
  push: (commit: string) => { ok: boolean; line: string };
  /** Comment on GitHub issue `n` and reopen it (revert.ts's reopenIssue). */
  issue: (n: number, comment: string) => { ok: boolean; line: string };
  now: () => Date;
  log: (line: string) => void;
  schedule: Schedule;
};

const short = (sha: string) => sha.slice(0, 12);
const culpritRef = (sha: string) => `refs/full-check/reverts/${short(sha)}`;
const message = (error: unknown) => error instanceof Error ? error.message : String(error);

function measurementDoing(active: ActiveMeasurement): Doing {
  return { doing: typeof active.owner === "string" ? active.owner : "probe", commit: active.request.commit, since: active.job.at };
}

function currentWork(state: State): Doing | undefined {
  return state.measurement ? measurementDoing(state.measurement) : state.now;
}

/** One cycle: the first due piece of work, or nothing. */
export async function cycle(fx: Effects): Promise<Part | "records" | "benchmarks" | "idle" | "restart"> {
  const state = readState(fx.layout.state);
  retainTaskHistory(state,fx.now());
  if (state.measurement) state.now = measurementDoing(state.measurement);
  writeState(fx.layout.state,state);
  try {
    await followCulpritAction(fx, state);
    tellWithheldRecords(fx, state);
    await followHeldCulpritAction(fx, state);
    await followRecomposeRequest(fx, state);
    if (state.measurement) {
      const active = state.measurement;
      const m = measurementResult(active, fx.units, fx.now());
      if (!m) {
        await followRecords(fx, state, true);
        if (typeof active.owner !== "string" && state.searching) await followBenchmarksDuringProbe(fx, state, state.searching.part);
        return "idle";
      }
      if (active.owner === "count-seed") {
        finishSeed(fx, state, active.request.commit, m);
        return "core";
      }
      if (typeof active.owner === "string") {
        await finishPart(fx, state, active.owner, active.request.steps, active.job.at, m, active.request.options.countBase);
        return active.owner;
      }
      const search = state.searching;
      if (active.request.label === "wide-probe") await refreshNightlyDuringWideProbe(fx, state);
      const observed = finishProbe(fx, state, active.owner, active.request.steps, active.request.options, m, true);
      if (observed.verdict === "held" && search && state.searching !== search) return search.part;
    }
    beforeRun(fx);
    await reconcileCulpritReverts(fx, state);
    return await scheduleCycle(fx, state);
  } catch (error) {
    if(error instanceof WideBenchmarkWait){
      state.wide.waiting=error.message;delete state.now;
      fx.log(error.message);writeState(fx.layout.state,state);return "idle";
    }
    if (error instanceof ControllerRestart) return "restart";
    if (error instanceof RevertExecutionError) {
      fx.log(`revert reconciliation held: ${error.message}`);
      return "idle";
    }
    if (error instanceof SearchYield) {
      // The next cycle runs the due work first (scheduleCycle), then the search resumes.
      delete state.now;
      fx.log(error.message);
      writeState(fx.layout.state, state);
      return "wide";
    }
    throw error;
  }
}

class ControllerRestart extends Error {}

function beforeRun(fx: Effects):void {
  const target = fx.restartTarget();
  if (target) throw new ControllerRestart(`controller handoff to ${target}`);
}

class WideBenchmarkWait extends Error{}
function beforeWideMeasurement(fx:Effects,state:State):void{
  const reason=benchmarkBusy(fx,state);if(reason)throw new WideBenchmarkWait(reason);
}
function benchmarkBusy(fx:Pick<Effects,'units'>,state:State):string|null{
  const running = (unit: string) => {
    try { return fx.units.running(unit); }
    catch (error) { throw new ToolingInstrumentError("tooling-setup", `cannot observe nightly benchmark unit ${unit}: ${message(error)}`, { cause: error }); }
  };
  const block = (unit: string) => `benchmark measurement: ${unit} blocks wide work`;
  if (running(BENCH_UNIT)) return block(BENCH_UNIT);
  if (state.benchmarks_due?.nestedDrain) return block(state.benchmarks_due.nestedDrain.unit);
  const retained = state.benchmarks_due?.measuring;
  if (!retained) return null;
  const unit = retained.job?.unit ?? BENCH_UNIT;
  // An existing wide search can continue beside an inactive benchmark job whose retry waits for the search.
  if (state.searching?.part === "wide" && (unit === BENCH_UNIT || !running(unit))) return null;
  return block(unit);
}

async function scheduleCycle(fx: Effects, state: State): Promise<Part | "records" | "benchmarks" | "idle"> {
  housekeeping(fx, state);
  if (await followRecords(fx, state)) return "records";
  if (await followBenchmarks(fx, state)) return "benchmarks";
  const { wideOff } = fx.schedule.cadence, search = state.searching;
  // While wide work is off, an open wide search stays as it is saved; a requested one runs.
  if (search && !(wideOff && search.part === "wide" && !search.request)) {
    const now = fx.now();
    const due = verifiedWorkDue(fx, state, now);
    if (due) {
      fx.log(`wide culprit search at ${short(search.commit)} waits, its probes kept: ${due.why}`);
      if (due.kind === "search") {
        holds(state, "the core culprit search goes first");
        await findCulprit(fx, state, "core", due.red);
      } else {
        holds(state, `the core on main ${short(due.main)} goes first`);
        await runPart(fx, state, "core", due.main, () => {
          if (search.part === "wide") search.probeNext = true;
        });
      }
      return "core";
    }
    if (search.part === "wide") {
      refreshNightly(fx, state, now);
      const bench = wideSearchBenchmark(fx, state, now);
      if (bench) {
        state.benchmarks_due!.wideSearch = search.commit;
        const started = startDueBenchmarks(fx, state, bench.verified, now, bench.reason);
        if (started === "started" || started === "done") return "benchmarks";
      }
    }
    if (search.request) {
      const request = state.bisects?.find(request => request.key === search.request && bisectDue(request));
      if (request) await runBisect(fx, state, request);
      else { delete state.searching; writeState(fx.layout.state, state); }
      return "wide";
    }
    const { part, commit, run } = search;
    const red = state[part].last_run;
    if (red?.commit !== commit || red.run !== run || red.verdict !== "red") throw Error("the unfinished culprit search has no matching red run");
    await findCulprit(fx, state, part, red);
    return part;
  }
  let now = fx.now();
  refreshNightly(fx, state, now);
  const verified = fx.git.commit("refs/heads/verified");
  let earlyBench;
  for (;;) {
    const priority = benchmarkStartPriority(state, now);
    const canTryEarly = priority && verified && !benchmarkBusy(fx, state);
    // Let a due core search submit its ranked probe before trying the benchmark build.
    if (canTryEarly && await retryCulprit(fx, state, "core", now)) return "core";
    earlyBench = canTryEarly ? startDueBenchmarks(fx, state, verified, now, priority.reason) : null;
    if (earlyBench === "started" || earlyBench === "done") return "benchmarks";
    if (earlyBench !== "waiting") break;
    // A held build can return after the next slot has already opened. Use the
    // same clock observation for the slot and the following wide decision.
    now = fx.now();
    if (!refreshNightly(fx, state, now)) break;
  }

  // With no previous wide result, only nights after scheduling began are
  // owed. Keep that origin across restarts and idle deferrals, as for benches.
  if (!state.wide.since) {
    state.wide.since = state.wide.last_run?.at ?? now.toISOString();
    writeState(fx.layout.state, state);
  }
  const benchmark=benchmarkBusy(fx,state);
  const busy = fx.queue.busy() ?? fx.memoryWaiter();
  const wideLast = state.wide.last_run;
  const wide = wideOff ? WIDE_OFF : wideDecision({ schedule: fx.schedule, last: recordsRestartOwed(fx.git, state.wide, verified) ? { ...wideLast!, commit: state.wide.records!.commit } : wideLast,
    verified, now, since: state.wide.since, busy, hardBusy:benchmark });
  if ((state.wide.waiting ?? null) !== wide.waiting) {
    if (wide.waiting) fx.log(`wide steps waiting: ${wide.waiting}`);
    state.wide.waiting = wide.waiting ?? undefined;
    writeState(fx.layout.state, state);
  }
  const newest = fx.git.commit("refs/heads/main");
  if (!newest) throw new Error("no main");
  const main = coreCommit(fx, state, newest, verified, now);
  const confirmation = coreConfirmationAt(fx, state, main);
  const postponed = state.wide.postponed_for_verified === verified;
  if (!postponed && (state.wide.postponed_for_verified || state.wide.postponed_by_confirmation)) {
    clearWidePostponement(state);
    writeState(fx.layout.state, state);
  }
  const wideReserved = wide.due !== null && postponed && state.wide.postponed_by_confirmation === true;
  const confirmationDue = confirmation !== undefined && !wideReserved;
  const coreDue = confirmationDue || coreOwed(fx, state, main, verified, now);
  const coreFirst = coreDue && verified && wide.due && !wide.waiting
    && (!postponed || confirmationDue) && coreRank(fx, main) === CULPRIT_SEARCH_RANK;
  if (wide.due && !wide.waiting && verified && !coreFirst) {
    if (wide.due === "nightly" && busy) fx.log(`nightly wide idle deadline passed (${busy}); entering admission at full-check priority`);
    fx.log(`wide steps due (${wide.due === "nightly" ? "the nightly run" : "verified advanced and the machine is idle"}) on verified ${short(verified)}`);
    if (!earlyBench) holds(state, `the wide steps on verified ${short(verified)} go first`);
    await runPart(fx, state, "wide", verified);
    return "wide";
  }
  if (coreDue) {
    // Publish the postponement in the same save as the core request or its held outcome.
    const postponeWide = verified && wide.due && (coreFirst || confirmation) ? () => {
      state.wide.postponed_for_verified = verified;
      if (confirmation) state.wide.postponed_by_confirmation = true;
      if (coreFirst) {
        if (confirmation) fx.log(`core first: confirming ${confirmation.reason} search at ${confirmation.commit}${main === confirmation.commit ? "" : `; checking newer main ${main}`}`);
        state.wide.waiting = `wide owed, waiting for core ${main} (stale-verified rank)`;
        fx.log(state.wide.waiting);
      }
    } : undefined;
    if (!earlyBench) holds(state, `the core on main ${short(main)} goes first`);
    await runPart(fx, state, "core", main, postponeWide);
    return "core";
  }
  // A search that could not finish is taken up again; what it measured is kept.
  for (const part of ["core", "wide"] as const) {
    if (part === "wide" && (benchmark || wideOff)) continue;
    if (await retryCulprit(fx, state, part, now)) return part;
  }
  const request = benchmark ? undefined : state.bisects?.find(bisectDue);
  if (request) {
    await runBisect(fx, state, request);
    return "wide";
  }
  // One night's run in flight at a time, as one delta of a part's rows is: a
  // night measures once the last run has landed or been given up.
  const due = state.benchmarks_due;
  if (benchmark || earlyBench) return "idle";
  if (wide.due === "nightly" && wide.waiting && due && !due.measuring) {
    holds(state, `the nightly wide run waits: ${wide.waiting}`);
    writeState(fx.layout.state, state);
    return "idle";
  }
  const bench = startDueBenchmarks(fx, state, verified, now);
  return bench === "started" || bench === "done" ? "benchmarks" : "idle";
}

async function retryCulprit(fx: Effects, state: State, part: Part, now: Date): Promise<boolean> {
  const red = culpritRetryDue(fx, state, part, now);
  if (!red) return false;
  holds(state, `the ${part} culprit search goes first`);
  await findCulprit(fx, state, part, red);
  writeState(fx.layout.state, state);
  return true;
}

/** A held culprit search is due when its approval inputs validate or half an hour has passed. */
function culpritRetryDue(fx: Effects, state: State, part: Part, now: Date) {
  const red = state[part].last_run;
  if (!heldCulpritSearch(red)) return undefined;
  const approvalSite = HELD_APPROVAL_SITE.exec(red.search.result)?.[1];
  if (approvalSite) {
    const inputs = probeCountInputs(fx, approvalSite);
    if ("reason" in inputs) {
      const result = `held: ${approvalHoldReason(approvalSite, inputs.reason)}`;
      if (result !== red.search.result) {
        red.search.result = result;
        writeState(fx.layout.state, state);
      }
      return undefined;
    }
  } else if (!(now.getTime() - Date.parse(red.search.at) >= HELD_RETRY_MS)) {
    return undefined;
  }
  return red;
}

/** The steps a part runs at a commit, from that commit's own all.sh and step table. */
export function partSteps(part: Part, lists: { all: string[]; wide: string[] }): string[] {
  const wide = new Set(lists.wide);
  return part === "core" ? lists.all.filter(step => !wide.has(step)) : lists.all.filter(step => wide.has(step));
}

/** The same eligibility orders the cycle and is observed afresh at launch. */
function coreRank(fx: Effects, commit: string, log: Effects["log"] = () => {}): Priority {
  const { rank, why } = coreRankReason(fx, commit);
  if (why) log(`core at ${short(commit)} ${rank === CULPRIT_SEARCH_RANK ? "takes" : "keeps"} ${rank} rank: ${why}`);
  return rank;
}

/** A core's rank at `commit` and, when its landing evidence decides it, why. */
function coreRankReason(fx: Effects, commit: string): { rank: Priority; why?: string } {
  const verified = fx.git.commit("refs/heads/verified");
  if (!verified || verified === commit || !fx.git.isAncestor(verified, commit)) return { rank: FULL_CHECK_RANK };
  const oldest = firstParents(fx.git, verified, commit)[0];
  if (!oldest) return { rank: FULL_CHECK_RANK };
  const landedAt = fx.landedTimes().get(oldest);
  const landed = landedAt === undefined ? NaN : Date.parse(landedAt);
  if (!Number.isFinite(landed)) {
    const why = landedAt === undefined ? "no landing record" : `invalid landing time ${JSON.stringify(landedAt)}`;
    return { rank: FULL_CHECK_RANK, why: `${why} for oldest unverified main commit ${oldest}` };
  }
  const age = fx.now().getTime() - landed, stale = fx.schedule.cadence.staleVerifiedMs;
  if (age <= stale) return { rank: FULL_CHECK_RANK };
  return { rank: CULPRIT_SEARCH_RANK, why: `verified ${short(verified)} leaves ${short(oldest)} unverified on main for ${Math.floor(age / 1000)} s since landing ${landedAt}, beyond ${stale / 1000} s` };
}

/**
 * The commit a core checks next: one measured in parts whose receipt can
 * still move verified (core-parts.ts), else the newest main. Held there, it
 * is taken up again after the same wait as any held core.
 */
function coreCommit(fx: Effects, state: State, main: string, verified: string | null, now: Date): string {
  const parts = partsOwed(fx.layout, fx.git, main, verified), last = state.core.last_run;
  return parts && (last?.commit !== parts || now.getTime() - Date.parse(last.at) >= HELD_RETRY_MS) ? parts : main;
}

/** The core owes a run at main, apart from a pending confirmation. */
function coreOwed(fx: Effects, state: State, main: string, verified: string | null, now: Date): boolean {
  // A core measured in parts has cost its time already: it does not wait for the cadence.
  const last = state.core.last_run, waits = existsSync(partsReceipt(fx.layout, main)) ? null : coreCadenceWait(fx, state, main, now);
  return (main !== last?.commit && !waits) || (last !== undefined && (recordsRestartOwed(fx.git, state.core, main) || (last.verdict === "held" && now.getTime() - Date.parse(last.at) >= HELD_RETRY_MS) ||
    (last.approval_evidence_retry === true && coreApprovalEvidenceReady(fx, main, verified))));
}

/**
 * When a core on a newer main waits for the cadence (schedule.ts), or null.
 * Only a green core's start delays the next: the core after a red one checks
 * the revert or the fix forward, and a held one measured nothing. Logged and
 * saved once per wait, and cleared when it ends.
 */
function coreCadenceWait(fx: Effects, state: State, main: string, now: Date): Date | null {
  const last = state.core.last_run?.verdict === "green" && state.core.last_run.commit !== main ? state.core.last_run : undefined;
  const until = last ? coreGapWait(fx.schedule, new Date(last.at), now) : null;
  const note = last && until ? `core on newer main waits for the cadence until ${until.toISOString()} (last core started ${last.at})` : undefined;
  if ((state.core.waiting ?? undefined) !== note) {
    if (note) { state.core.waiting = note; fx.log(note); } else delete state.core.waiting;
    writeState(fx.layout.state, state);
  }
  return until;
}

/** A reserved wide turn has priority when the probe can run beside the benchmark state. */
function verifiedWorkDue(fx: Effects, state: State, now: Date):
  { kind: "search"; red: RunRecord; why: string } | { kind: "core"; main: string; why: string } | undefined {
  const search = state.searching;
  if (search?.part !== "wide" || (search.probeNext && !benchmarkBusy(fx, state))) return undefined;
  const newest = fx.git.commit("refs/heads/main"), verified = fx.git.commit("refs/heads/verified");
  const main = newest && coreCommit(fx, state, newest, verified, now);
  if (main && (coreConfirmationAt(fx, state, main) || coreOwed(fx, state, main, verified, now))) {
    const { rank, why } = coreRankReason(fx, main);
    if (rank === CULPRIT_SEARCH_RANK) return { kind: "core", main, why: `core at ${short(main)} takes ${rank} rank: ${why}` };
    if (search.request) return { kind: "core", main, why: `a requested search waits for every core, here at ${short(main)}` };
  }
  // As in the ordinary schedule, run an owed core before a held search retry.
  const red = culpritRetryDue(fx, state, "core", now);
  if (red) {
    return { kind: "search", red, why: `the held core culprit search at ${short(red.commit)} is due for its retry (${red.search.result})` };
  }
  return undefined;
}

/** Thrown at a wide search's probe boundary; the search keeps its probes and resumes after the work. */
class SearchYield extends Error {}
function yieldAtProbeBoundary(fx: Effects, state: State): void {
  const search = state.searching;
  if (search?.part !== "wide") return;
  const now = fx.now();
  const due = verifiedWorkDue(fx, state, now);
  const bench = wideSearchBenchmark(fx, state, now);
  if (bench) state.benchmarks_due!.wideSearch = search.commit;
  const why = due?.why ?? (bench && `nightly benchmarks go first (${bench.reason})`);
  if (why) throw new SearchYield(`wide culprit search at ${short(search.commit)} yields at its probe boundary: ${why}`);
}

/**
 * Make `search` the open one. A core search displaces an open wide search,
 * which resumes with its probes when the core search ends (recordCulpritSearch).
 */
function openSearch(fx: Effects, state: State, search: Searching): Searching {
  const open = state.searching;
  if (open?.part === "wide" && search.part === "core") {
    fx.log(`core culprit search at ${short(search.commit)} displaces the wide culprit search at ${short(open.commit)}, which resumes after it`);
    open.probeNext = true;
    search.displaced = open;
  }
  return state.searching = search;
}

/** A full core at a newer main can take the place of the scheduled confirmation. */
function coreConfirmationAt(fx: Effects, state: State, commit: string): CoreConfirmation | undefined {
  const pending = state.core.confirmation;
  if (pending && (pending.commit === commit || fx.git.isAncestor(pending.commit, commit))) return pending;
  return undefined;
}

function finishCoreConfirmation(fx: Effects, state: State, part: Part, commit: string): void {
  if (part !== "core" || !coreConfirmationAt(fx, state, commit)) return;
  delete state.core.confirmation;
  state.core.confirmation_attempted = commit;
}

function clearWidePostponement(state: State): void {
  delete state.wide.postponed_for_verified;
  delete state.wide.postponed_by_confirmation;
}

async function runPart(fx: Effects, state: State, part: Part, commit: string, reserveWideTurn?: () => void): Promise<void> {
  if(part==="wide")beforeWideMeasurement(fx,state);
  const at = fx.now().toISOString();
  const hold = (reason: string) => {
    reserveWideTurn?.();
    held(fx, state, part, { commit, run: "", verdict: "held", at, failed: [], reason });
  };
  let lists: { all: string[]; wide: string[] };
  try { lists = fx.gate.steps(commit); }
  catch (error) {
    return hold(`no step list: ${error instanceof Error ? error.message : String(error)}`);
  }
  const steps = partSteps(part, lists);
  // NTS_GATE_STEPS empty is every step: never let an empty list ask for that.
  if (!steps.length) {
    return hold(`${commit.slice(0, 12)} lists no ${part} steps`);
  }
  const countBase = part === "core" && steps.includes(NATIVE_COUNTS) ? await countBaseFor(fx, state, at) : undefined;
  fx.log(`${part}: ${steps.length} step(s) at ${short(commit)} (${fx.git.subject(commit)})`);
  beforeRun(fx);
  if(part==="wide")beforeWideMeasurement(fx,state);
  const rank = part === "core" ? coreRank(fx, commit, fx.log) : FULL_CHECK_RANK;
  const tooling = part === "core" && steps.includes("tooling") ? coreToolingPlan(fx, state, commit) : undefined;
  const run = tooling?.files?.length === 0 ? steps.filter(step => step !== "tooling") : steps;
  if (tooling) fx.log(`core tooling: ${toolingCoverageText(tooling.coverage)}`);
  const m = await measureGate(fx, state, part, at, { commit, steps: run, label: part,
    lastGreen: state[part].last_green, options: { reuseLanding: part === "core", rank, ...(countBase ? { countBase } : {}),
      ...(tooling?.files?.length ? { tooling: tooling.files } : {}) } }, { reserveWideTurn });
  await finishPart(fx, state, part, run, at, m, countBase, tooling?.coverage);
}

/**
 * Which tooling test files a core runs. Every file on the first core after
 * the daily mark (the nightly slot), on a confirmation, after a tooling red
 * or while a core culprit awaits tooling, and whenever the reach is unknown:
 * no last green core, one that is not an ancestor, or a selection that fails
 * or names no files. Otherwise only the files the changes since the last
 * green core reach, by the landing's selection, the slow list included; none
 * leaves the step out. A file no rule reaches (#1852: a test that stages
 * modules by a plain path string) waits for the next complete run.
 */
function coreToolingPlan(fx: Effects, state: State, commit: string): { coverage: ToolingCoverage; files?: string[] } {
  const complete = (why: string) => ({ coverage: { mode: "complete" as const, why } });
  const every = state.core.tooling_complete, mark = lastNightly(fx.schedule, fx.now());
  if (!every) return complete("no green core has run every file since the reach choice began");
  if (Date.parse(every.at) < mark.getTime()) return complete(`the first core after the daily mark ${mark.toISOString()}`);
  if (coreConfirmationAt(fx, state, commit)) return complete("a confirmation runs every file");
  const last = state.core.last_run;
  if (last?.failed.includes("tooling")) return complete(`the core after the tooling red at ${short(last.commit)}`);
  if (state.culprits.some(c => c.part === "core" && !c.cleared && c.steps.includes("tooling"))) return complete("a core culprit awaits tooling");
  const base = state.core.last_green?.commit;
  if (!base || !fx.git.isAncestor(base, commit)) return complete(`the last green core ${base ? short(base) : "(none)"} is not an ancestor`);
  let reach: string[] | "all";
  try { reach = fx.toolingReach(base, commit); }
  catch (error) { return complete(`the reach selection since ${short(base)} failed: ${String(error)}`); }
  if (reach === "all") return complete(`the changes since ${short(base)} reach the whole suite`);
  const files = [...new Set(reach)].sort();
  return { files, coverage: { mode: "reached", base, ran: files.length, left_out: Math.max(0, toolingTestCount(fx.git, commit) - files.length), complete: every.commit } };
}

/** The tooling test files at `commit` (tooling-discovery.ts's isToolingTest). */
function toolingTestCount(git: Git, commit: string): number {
  return git.run(["ls-tree", "-r", "--name-only", commit, "--", "tooling"]).split("\n").filter(isToolingTest).length;
}

function toolingCoverageText(coverage: ToolingCoverage): string {
  return coverage.mode === "complete" ? `every file (${coverage.why})`
    : `${coverage.ran} file(s) reached since ${short(coverage.base)}, ${coverage.left_out} left out; every file last green at ${short(coverage.complete)}`;
}

async function measureGate(fx: Effects, state: State, owner: ActiveMeasurement["owner"], at: string,
  work: Omit<MeasurementRequest, "id" | "version" | "controller">,
  { probePart, reserveWideTurn }: { probePart?: Part; reserveWideTurn?: () => void } = {}): Promise<Measurement> {
  const what = typeof owner === "string" ? owner : "probe";
  const worker = fx.measurement;
  const saveWideTurn = () => {
    if (owner === "wide") clearWidePostponement(state);
    else reserveWideTurn?.();
    if (probePart === "wide") delete state.wide.waiting;
  };
  if (!worker) {
    saveWideTurn();
    const result = doing(fx, state, what, work.commit,
      () => fx.gate.run(work.commit, work.steps, work.label, work.lastGreen, work.options), at);
    if (probePart) await followBenchmarksDuringProbe(fx, state, probePart);
    return result;
  }
  if (state.measurement || fx.units.running(worker.unit)) throw Error(`measurement unit ${worker.unit} already owns the gate tree`);
  const active = { ...newMeasurement(worker.unit, fx.layout.runs, new Date(at), { ...work, controller: worker.code() }), owner };
  const source = worker.source(active.request.controller), node = fx.node(source);
  beforeRun(fx);
  const spec = measurementUnit(source, active, node, worker.diskReclaim);
  const error = start(fx.units, spec, active.job, () => {
    saveWideTurn();
    state.measurement = active;
    state.now = measurementDoing(active);
    writeState(fx.layout.state, state);
  });
  fx.log(error ? `measurement unit ${active.job.unit} did not start: ${error}; logs ${spec.log}`
    : `${work.label} at ${short(work.commit)} measures in ${active.job.unit}; logs ${spec.log}`);
  for (;;) {
    const result = measurementResult(active, fx.units, fx.now(), error ?? undefined);
    if (result) {
      if (probePart === "wide") await refreshNightlyDuringWideProbe(fx, state);
      return result;
    }
    beforeRun(fx);
    await followRecords(fx, state, true);
    if (probePart) await followBenchmarksDuringProbe(fx, state, probePart);
    await worker.wait();
  }
}

function consumeMeasurement(state: State): void {
  if (state.measurement) {
    delete state.measurement;
    delete state.now;
  }
}

/**
 * Finish a part's measurement. `countBase` is the snapshot its
 * `native-counts` step compared with (its request's): a green core's own
 * snapshot is accepted only when it had one.
 */
async function finishPart(fx: Effects, state: State, part: Part, steps: readonly string[], at: string, m: Measurement, countBase: string | undefined, tooling?: ToolingCoverage): Promise<void> {
  const { commit } = m;
  if (m.verdict !== "held") finishCoreConfirmation(fx, state, part, commit);
  if (m.verdict === "interrupted") {
    const reason = `interrupted: ${m.reason}`;
    if (part === "wide") rememberCompletedWide(state);
    state[part].last_run = { commit, run: m.run, verdict: "held", at, failed: [], interrupted: true, reason };
    consumeMeasurement(state);
    writeState(fx.layout.state, state);
    fx.log(`${part} at ${short(commit)} ${reason}; logs ${m.run}`);
    return;
  }
  const end = part === "wide" ? state.measurement?.job.ended ?? fx.now().toISOString() : undefined;
  const failed = steps.filter(step => m.steps[step] === "FAIL");
  const record: RunRecord = { commit, run: m.run, verdict: m.verdict, at, failed, ...(end?{ended_at:end}:{}), ...(tooling ? { tooling } : {}) };
  if (m.verdict === "held") {
    record.reason = m.reason ?? steps.filter(step => m.steps[step] === "HELD").map(step => `${step}: ${m.reasons[step]}`).join("; ");
    consumeMeasurement(state);
    held(fx, state, part, record);
    return;
  }
  state[part].last_run = record;
  noteReds(fx, state, part, record, steps);
  // A red or green core has used its parts' receipt up; the run's own landing-verdict.json keeps it.
  if (part === "core") rmSync(partsReceipt(fx.layout, commit), { force: true });
  const completed = part === "wide" ? completedWide(record) : undefined;
  if (completed) {
    state.wide.last_completed = completed;
    const standing = state.culprits.filter(c => c.part === "wide" && c.revert === null && !c.reservation && !c.cleared);
    for (const culprit of standing) await recoverWideCulprit(fx, state, culprit, completed);
  }
  if (m.verdict === "green") {
    // Read once: the status counts them, and the records are written from them.
    const listed = listedIn(m.run);
    record.listed = { pending: listed.pending.length, accepted: listed.accepted.length,...(listed.refresh.length?{refresh:listed.refresh.length}:{}) };
    if (completed && steps.includes("interop") && !completed.full_interop) {
      state.wide.search_base ??= state.wide.last_green?.commit;
      if (Object.keys(completed.coverage).length) rememberWideBoundary(fx, state, completed);
    } else {
      if (part === "wide") delete state.wide.search_base;
      const remaining = state[part].green_boundaries?.filter(boundary => !fx.git.isAncestor(boundary.commit, commit));
      if (remaining?.length) state[part].green_boundaries = remaining;
      else delete state[part].green_boundaries;
    }
    state[part].last_green = record;
    if (part === "core" && tooling?.mode === "complete") state.core.tooling_complete = record;
    fx.log(`${part} green at ${short(commit)}; logs ${m.run}`);
    await clearCulprits(fx, state, part, commit);
    if (part === "core") {
      const previous = fx.git.commit("refs/heads/verified");
      moveVerified(fx, state, commit);
      if (countBase) acceptVerifiedCounts(fx, commit, m.run, previous);
    }
    consumeMeasurement(state);
    writeState(fx.layout.state, state);
    await writeRecords(fx, state, part, commit, m.run, listed);
    return;
  }
  if (part === "core" && failed.length === 1 && failed[0] === NATIVE_COUNTS) {
    const fault = countApprovalFault(m.run, commit, countBase);
    if (fault?.kind === "evidence" && fault.onlyEvidence) {
      record.approval_evidence_retry = true;
      record.reason = `${NATIVE_COUNTS}: ${fault.reason}`;
    }
  }
  if (fx.measurement && !record.approval_evidence_retry) openSearch(fx, state, beginSearch(fx, part, record));
  consumeMeasurement(state);
  writeState(fx.layout.state, state);
  fx.log(`${part} RED at ${short(commit)}: ${failed.join(", ")}; logs ${m.run}`);
  if (record.approval_evidence_retry) {
    fx.log(`the core at ${short(commit)} will retry when approval evidence validates: ${record.reason}`);
    return;
  }
  if (part === "wide" && fx.schedule.cadence.wideOff) {
    fx.log(`the wide culprit search at ${short(commit)} is saved, and starts once the cadence lets wide work run`);
    return;
  }
  await findCulprit(fx, state, part, record);
  writeState(fx.layout.state, state);
}

/**
 * The snapshot the core's `native-counts` step compares with: verified's.
 * Before anything is verified, the first core seeds its own commit. A
 * verified with no usable snapshot (never accepted, lost or unreadable) is
 * measured again first, by itself and explicitly seeded, never compared with
 * a neighbour's; if that seeding is not green, the core's step holds on the
 * missing base and names it.
 */
async function countBaseFor(fx: Effects, state: State, at: string): Promise<string> {
  const verified = fx.git.commit("refs/heads/verified");
  if (!verified) return "seed";
  const unusable = unusableBase(fx.layout, verified);
  if (!unusable) return snapshotOf(fx.layout, verified);
  fx.log(`native counts: ${unusable}; measuring verified ${short(verified)} to seed it`);
  beforeRun(fx);
  const m = await measureGate(fx, state, "count-seed", at, { commit: verified, steps: [NATIVE_COUNTS], label: "count-seed",
    options: { rank: coreRank(fx, verified), countBase: "seed" } });
  finishSeed(fx, state, verified, m);
  return snapshotOf(fx.layout, verified);
}

/** A seeding's green snapshot becomes verified's; any other verdict leaves the core's step to hold on the missing base. */
function finishSeed(fx: Effects, state: State, verified: string, m: Measurement): void {
  if (m.verdict === "green") {
    try { fx.log(acceptCounts(fx.layout, verified, m.run, [])); }
    catch (error) { fx.log(`native counts not seeded at ${short(verified)}: ${message(error)}`); }
  } else fx.log(`native counts: seeding verified ${short(verified)} was ${m.verdict}: ${m.reason ?? m.reasons[NATIVE_COUNTS] ?? "no reason"}; logs ${m.run}`);
  consumeMeasurement(state);
  writeState(fx.layout.state, state);
}

/**
 * A green core's snapshot becomes its commit's, now verified. The store keeps
 * it and the verified before it: every core run and culprit probe compares
 * with verified's, and nothing else can name a base.
 */
function acceptVerifiedCounts(fx: Effects, commit: string, run: string, previous: string | null): void {
  if (fx.git.commit("refs/heads/verified") !== commit) return;
  try { fx.log(acceptCounts(fx.layout, commit, run, previous ? [previous] : [])); }
  catch (error) { fx.log(`native counts not accepted at ${short(commit)}: ${error instanceof Error ? error.message : String(error)}; the next core seeds verified again`); }
}

function held(fx: Effects, state: State, part: Part, record: RunRecord): void {
  if (part === "wide") {
    clearWidePostponement(state);
    rememberCompletedWide(state);
  }
  finishCoreConfirmation(fx, state, part, record.commit);
  state[part].last_run = record;
  writeState(fx.layout.state, state);
  fx.log(`${part} held at ${short(record.commit)}: ${record.reason}; nothing moves, and it runs again when main moves or in half an hour`);
}

function moveVerified(fx: Effects, state: State, commit: string): void {
  const old = fx.git.commit("refs/heads/verified");
  if (old !== commit) {
    if (old && !fx.git.isAncestor(old, commit)) {
      fx.log(`verified stays at ${short(old)}: ${short(commit)} does not descend from it`);
      return;
    }
    fx.git.run(["update-ref", "-m", "full check: the core is green", "refs/heads/verified", commit, old ?? "0".repeat(40)]);
    clearWidePostponement(state);
    fx.log(`verified -> ${short(commit)}`);
  }
  pushVerified(fx, state);
}

function pushVerified(fx: Effects, state: State): void {
  const verified = fx.git.commit("refs/heads/verified");
  if (!verified || state.pushed === verified) return;
  if (state.push_failed_at && fx.now().getTime() - Date.parse(state.push_failed_at) < 10 * 60_000) return;
  const pushed = fx.push(verified);
  fx.log(pushed.line);
  if (pushed.ok) { state.pushed = verified; delete state.push_failed_at; }
  else state.push_failed_at = fx.now().toISOString();
}

/**
 * `work`, with the state saying what the controller is doing while it runs,
 * so `--status` can tell. `since` names when the piece of work began, when
 * it began before this call.
 */
const activeOperations = new WeakSet<State>();
function doing<T>(fx: Effects, state: State, what: Doing["doing"], commit: string, work: () => T, since = fx.now().toISOString()): T {
  if (state.measurement) return work();
  const nested = activeOperations.has(state);
  const previous = nested ? state.now : undefined;
  activeOperations.add(state);
  state.now = { doing: what, commit, since };
  writeState(fx.layout.state, state);
  try { return work(); }
  finally {
    if (previous) state.now = previous;
    else delete state.now;
    if (!nested) activeOperations.delete(state);
    writeState(fx.layout.state, state);
  }
}

function task(fx: Effects, state: State, line: string): string {
  const report = newTask(state,fx.now().toISOString(),line);
  state.tasks.push(report);
  fx.log(`TASK for an issue: ${line}`);
  return report.id;
}

/**
 * Whether an open wide search owes main a look: main has moved past the
 * newest main it judged (its start, or its last tip check), and the wide
 * minimum gap has passed since that judgment, the cadence at which the wide
 * steps measure a new tip outside a search. A search judged at no recorded
 * time counts from its red run, which its start followed.
 */
function tipCheckDue(fx: Effects, state: State, main = fx.git.commit("refs/heads/main")): boolean {
  const search = state.searching, red = state.wide.last_run;
  if (search?.part !== "wide" || !search.start || search.decision || search.tip?.measuring) return false;
  if (red?.commit !== search.commit || red.run !== search.run || !main || main === (search.tip?.commit ?? search.start)) return false;
  return !(fx.now().getTime() - Date.parse(search.tip?.at ?? red.at) < WIDE_MIN_GAP_MS);
}

/**
 * Before a resumed wide search measures history, the red steps the landings
 * since its last look may reach are measured fresh at main, as it is. A step
 * that completed PASS in that run (never a reused, held or interrupted
 * result, and never with a target subject unmeasured) is fixed forward there
 * and leaves the search; the rest go on from the pinned range with every
 * receipt kept. Its result is a green boundary for later searches, not a
 * green wide run: the next wide run measures the step as always. The check
 * is saved before it measures, so a restart resumes that one probe.
 */
async function checkTip(fx: Effects, state: State, search: Searching, main: string, aimed: { steps: string[]; targets: Record<string, string[]> },
  measure: ReturnType<typeof probe>["measure"], reach: (base: string, commits: string[]) => Reach[]): Promise<SearchTip["fixed"] | { held: string }> {
  let tip = search.tip;
  if (!tip?.measuring) {
    if (!tipCheckDue(fx, state, main)) return [];
    const since = tip?.commit ?? search.start!;
    // A main that does not descend from the last look may reach every step.
    const between = fx.git.isAncestor(since, main) ? firstParents(fx.git, since, main) : [];
    const reached = between.length ? reach(since, between) : [];
    const steps = between.length ? aimed.steps.filter(step => reached.some(one => reachesAny(one, [step]))) : aimed.steps;
    search.tip = tip = { commit: main, at: fx.now().toISOString(), fixed: tip?.fixed ?? [], ...(steps.length ? { measuring: steps } : {}) };
    writeState(fx.layout.state, state);
    if (!steps.length) {
      fx.log(`tip check: what landed from ${short(since)} to main ${short(main)} reaches none of ${aimed.steps.join(", ")}; the search keeps its pin`);
      return [];
    }
    fx.log(`tip check: what landed from ${short(since)} to main ${short(main)} may reach ${steps.join(", ")}; measuring them there first`);
  }
  const { measuring, ...judged } = tip;
  const steps = measuring!.filter(step => aimed.steps.includes(step));
  const p = steps.length ? await measure(tip.commit, [], steps, true) : undefined;
  if (p?.verdict === "held") return { held: `the tip check at ${short(tip.commit)} is held: ${p.reason ?? "no reason"}` };
  const passed = new Set(!p?.run ? [] : p.verdict === "green" ? p.greenCoverage?.steps ?? [] : p.passed ?? []);
  const unrun = (step: string) => aimed.targets[step]?.some(row => subjectWasUnmeasured(p, step, row));
  const fixed = steps.filter(step => passed.has(step) && !unrun(step));
  if (p) fx.log(`tip check at ${short(tip.commit)} (probe ${p.run || "none"}): ${steps.map(step =>
    `${step} ${fixed.includes(step) ? "green" : p.failed.includes(step) ? "red" : `without a verdict${p.reason ? ` (${p.reason})` : ""}`}`).join(", ")}`);
  const rows = fixed.map(step => ({ step, commit: tip.commit, run: p!.run }));
  search.tip = { ...judged, fixed: [...judged.fixed, ...rows] };
  if (rows.length) rememberWideBoundary(fx, state, { commit: tip.commit, run: p!.run,
    coverage: Object.fromEntries(fixed.map(step => [step, aimed.targets[step] ?? null])) });
  writeState(fx.layout.state, state);
  return rows;
}

/** The red's culprit, its revert submitted first, and the task line. */
async function findCulprit(fx: Effects, state: State, part: Part, red: RunRecord): Promise<void> {
  await reconcileCulpritReverts(fx, state);
  const main = fx.git.commit("refs/heads/main") ?? red.commit;
  const open = state.searching;
  const search = open?.part === part && open.commit === red.commit && open.run === red.run ? open
    : open || fx.measurement ? openSearch(fx, state, { part, commit: red.commit, run: red.run, probes: {} }) : undefined;
  const outcome = await searchAndRevert(fx, state, part, red, main, search ? search.reach ??= {} : {}).catch(error => {
    if (!(error instanceof RevertExecutionError)) throw error;
    fx.log(`culprit search held: ${error.message}`);
    return { result: `held: ${error.message}`, confirmation: undefined, heldRuns: undefined };
  });
  const attempted = state.core.confirmation_attempted;
  // The confirmation's own search cannot displace wide again, even if it proves a newer main.
  if (outcome.confirmation && red.commit !== attempted && outcome.confirmation.commit !== attempted) {
    state.core.confirmation = outcome.confirmation;
  }
  recordCulpritSearch(fx, state, search, red, outcome.result, outcome.heldRuns);
  await followCulpritAction(fx, state);
  tellWithheldRecords(fx, state);
}

function recordCulpritSearch(fx: Effects, state: State, search: Searching | undefined, red: RunRecord, result: string, runs: string[] = []): void {
  // A held probe can settle this exact search (part, start and red run) before findCulprit returns.
  const current = state.searching === search ? search : undefined;
  const probeRuns = result.startsWith('held') ? [...new Set([
    ...(red.search?.probe_runs ?? []), ...[...Object.values(current?.probes ?? {}).map(probe => probe.run), ...runs].filter(Boolean),
  ])] : [];
  red.search = { result, at: fx.now().toISOString(), ...(probeRuns.length ? {probe_runs:probeRuns} : {}) };
  if (current) {
    const displaced = current.displaced;
    if (displaced) {
      state.searching = displaced;
      fx.log(`the wide culprit search at ${short(displaced.commit)} resumes with its ${Object.keys(displaced.probes).length} kept probe(s)`);
    } else delete state.searching;
  }
  writeState(fx.layout.state, state);
}

/**
 * The search bisect.ts asked for, as a wide search: it yields to due core
 * work at each probe boundary, a restart resumes it from its receipts, and
 * it always ends with a named result.
 */
async function runBisect(fx: Effects, state: State, request: BisectRequest): Promise<void> {
  beforeWideMeasurement(fx, state);
  await reconcileCulpritReverts(fx, state);
  const search = state.searching?.request === request.key ? state.searching : openSearch(fx, state,
    { part: "wide", request: request.key, commit: request.red, run: "", probes: {}, start: fx.git.commit("refs/heads/main") ?? request.red });
  writeState(fx.layout.state, state);
  const probes = probe(fx, state, "wide"), { green, red, steps } = request;
  const measure = (base: string, reverts: string[], steps: string[], fresh: boolean, tooling?: readonly string[], blockers?: readonly string[]) => {
    if (!readState(fx.layout.state).bisects?.some(asked => asked.key === request.key)) throw new SearchYield(`the search ${request.key} was withdrawn`);
    return probes.measure(base, reverts, steps, fresh, undefined, tooling, blockers);
  };
  if (!request.result) {
    let result: SearchResult;
    try {
      result = await bisect({ good: green, red, steps, pending: [], start: search.start! }, measure,
        { git: fx.git, reaches: fx.reaches, reach: (base, commits) => fx.reachEach(base, commits.at(-1)!, commits) });
    } catch (error) {
      if (error instanceof SearchYield || error instanceof ControllerRestart || error instanceof WideBenchmarkWait) throw error;
      result = { kind: "held", reason: message(error), probes: [] };
    }
    const greenFails = result.probes.some(p => p.base === green && !p.reverts.length && p.verdict === "red");
    request.result = result.kind === "culprit" ? `culprit ${result.commit}`
      : result.kind === "flaky" || result.kind === "explained" ? `not reproduced: ${short(red)} passes`
      : result.kind === "fixed-forward" ? `not reproduced: main ${short(result.commit)} passes`
      : greenFails ? `not reproduced: ${short(green)} fails` : `could not measure: ${"reason" in result ? result.reason
      : `one of ${result.commits.map(short).join(" ")}`}`;
    if (result.kind === "culprit" && result.main) request.finding = { part: "wide", culprit: result.commit, subject: fx.git.subject(result.commit),
      steps: result.failed, run: result.proof.red.run, tip: red, good: green, candidates: result.range?.candidates ?? 0,
      probes: result.probes.map(p => p.run).filter(Boolean), main: result.main };
  }
  const { finding } = request, main = fx.git.commit("refs/heads/main");
  if (request.revert && finding && request.reverted === undefined && main) {
    // Main measured red when the search started; a newer main is measured again, and a green one has fixed it.
    const fixed = main !== finding.main.commit && (await measure(main, [], finding.steps, true)).verdict === "green";
    const deferred = fixed ? { reason: `fixed at main ${short(main)}` } : prepareRevert(fx, state, finding);
    request.reverted = deferred ? `not reverted: ${deferred.reason}` : `reverted on main ${short(main)}`;
  }
  request.at = fx.now().toISOString();
  if (state.searching === search) delete state.searching;
  writeState(fx.layout.state, state);
  fx.log(`requested search ${request.key} (${steps.join(", ")} from ${short(green)} to ${short(red)}): ${request.result}${request.reverted ? `; ${request.reverted}` : ""}`);
  await followCulpritAction(fx, state);
}

/** The reds a person searches with bisect.ts: each red step of a wide run, and the core's count step. */
export function noteReds(fx: Pick<Effects, "layout" | "now">, state: State, part: Part, record: RunRecord, steps: readonly string[]): void {
  const watched = part === "wide" ? steps : steps.filter(step => step === NATIVE_COUNTS);
  const counted = (run: string) => nativeCountsStatus(fx.layout, null, run).last?.red ?? [];
  const names = (run: string, step: string) => step === NATIVE_COUNTS ? counted(run).map(line => line.path) : readFailureIdentities(run, [step])[step] ?? [];
  const reds = (state.reds ?? []).filter(red => !watched.includes(red.step) || record.failed.includes(red.step));
  for (const step of record.failed.filter(step => watched.includes(step))) {
    const failing = names(record.run, step), red = reds.find(one => one.step === step);
    const seen = new Set(red?.seen), green = red?.green ?? state[part].last_green?.commit ?? null;
    const entry: Red = { step, at: record.commit, run: record.run, green, failing: failing.slice(0, 10), count: failing.length,
      ...(step === NATIVE_COUNTS ? { rows: counted(record.run).slice(0, 10).map(line => `${line.path} ${line.text}`) } : {}),
      seen: [...new Set([...seen, ...failing])].sort(),
      news: red && failing.every(name => seen.has(name)) ? red.news : fx.now().toISOString(),
      command: green ? `node tooling/full-check/bisect.ts --step ${step} --green ${green} --red ${record.commit}` : "no green run to search from" };
    if (red) Object.assign(red, entry); else reds.push(entry);
  }
  state.reds = reds;
}

function beginSearch(fx: Effects, part: Part, red: RunRecord): Searching {
  return {part, commit: red.commit, run: red.run, probes: {}, start: fx.git.commit("refs/heads/main") ?? red.commit};
}

/**
 * The search and what follows it; returns what it made of the red. `asked`:
 * the range reaches this red run's searches have selected, kept across its
 * stand-downs.
 */
async function searchAndRevert(fx: Effects, state: State, part: Part, red: RunRecord, main: string, asked: Record<string, Reach[]>):
  Promise<{ result: string; heldRuns?: string[]; confirmation?: CoreConfirmation }> {
  // A reached-only core leaves files out: a tooling red is searched from the last green core that ran every file.
  const good = (part === "wide" ? state.wide.search_base : undefined)
    ?? (part === "core" && red.failed.includes("tooling") ? state.core.tooling_complete?.commit : undefined)
    ?? state[part].last_green?.commit;
  if (!good) {
    task(fx, state, `- The full check's ${part} run is red at ${short(red.commit)} in ${red.failed.join(", ")} (${red.run}), and it has no green run to search from: fix it on main.`);
    return { result: "no green run" };
  }
  if (!fx.git.isAncestor(good, red.commit)) {
    fx.log(`no culprit search: the last green ${part} commit ${short(good)} is not an ancestor of ${short(red.commit)}`);
    return { result: "no search: the last green run is not an ancestor" };
  }
  const forward = fixedForward(fx, state, part, red.commit);
  const releaseLinked = () => {
    if (forward.size) state.culprits = state.culprits.filter(culprit => !forward.has(culprit));
  };
  const failures = readFailureIdentities(red.run, red.failed);
  const boundaries = state[part].green_boundaries?.filter(boundary => fx.git.isAncestor(boundary.commit, red.commit)) ?? [];
  await rejudgeStanding(fx, state, part, red.commit);
  const standing = state.culprits.filter(c => c.part === part && c.revert === null && !c.reservation && !c.cleared &&
    !forward.has(c) && fx.git.isAncestor(c.commit, red.commit));
  const blockerBoundary = boundaries.some(boundary => boundary.coverage.blockers != null);
  const blockerWait = part === "core" && (forward.size > 0 || standing.some(c => c.steps.includes("blockers")));
  const knownBlockers = red.failed.includes("blockers") && (blockerWait || blockerBoundary) ? readBlockerFailures(red.run) : undefined;
  if (knownBlockers) failures.blockers = knownBlockers.failed;
  const subjectSteps = knownBlockers || blockerBoundary ? new Set([...SUBJECT_IDENTITY_STEPS, "blockers"]) : SUBJECT_IDENTITY_STEPS;
  const rememberBlockers = (commit: string, run: string, cases: string[]) => {
    const boundary = { commit, run, coverage: { blockers: cases } };
    boundaries.push(boundary);
    (state[part].green_boundaries ??= []).push(boundary);
  };
  if (part === "core" && knownBlockers) for (const culprit of standing) {
    if (!culprit.steps.includes("blockers")) continue;
    const proof = state.probes.findLast(p => p.key === probeKey(culprit.commit, []) && p.step === "blockers" && p.verdict === "red");
    const cases = culprit.failures?.blockers ?? readBlockerFailures(proof?.run)?.failed;
    if (!cases?.length) continue;
    culprit.failures = { ...culprit.failures, blockers: cases };
    if (cases.some(name => knownBlockers.failed.includes(name) || knownBlockers.unmeasured.includes(name))) continue;
    // A legacy fix may have no commit link. The current run can prove the
    // awaited cases recovered even when different cases still fail.
    rememberBlockers(red.commit, red.run, cases);
    culprit.steps = culprit.steps.filter(step => step !== "blockers");
    delete culprit.failures.blockers;
    if (!culprit.steps.length) state.culprits = state.culprits.filter(c => c !== culprit);
    fx.log(`${short(culprit.commit)} no longer awaits blockers: ${cases.join(" ")} passed at ${short(red.commit)} (${red.run})`);
  }
  const failed = knownBlockers && !knownBlockers.failed.length ? red.failed.filter(step => step !== "blockers") : red.failed;
  const aimed = aim(failed, failures, standing.map(c => ({ commit: c.commit, steps: c.steps, ...(c.failures ? { failures: c.failures } : {}) })), subjectSteps);
  if (!failed.length) return { result: "held: blockers named no measured failure" };
  if (aimed.awaiting.length) fx.log(`awaiting the fix forward of ${aimed.awaiting.map(a => `${short(a.culprit)} on ${a.step}`).join(", ")}: not searched`);
  if (!aimed.steps.length) return { result: `awaiting the fix forward of ${[...new Set(aimed.awaiting.map(a => short(a.culprit)))].join(" ")}` };
  if (part === "wide" && aimed.steps.includes("interop") && !aimed.targets.interop) {
    const lastGreen = state.wide.last_green?.commit;
    const acrossPartial = (commit: string) => commit !== good && fx.git.isAncestor(good, commit) &&
      !boundaries.some(boundary => boundary.coverage.interop === null && fx.git.isAncestor(commit, boundary.commit));
    const partialGreen = lastGreen && fx.git.isAncestor(lastGreen, red.commit) && acrossPartial(lastGreen);
    const partialBoundary = boundaries.some(boundary =>
      Array.isArray(boundary.coverage.interop) && acrossPartial(boundary.commit));
    if (partialGreen || partialBoundary) {
      const reason = "interop has no failure identity across a wide run with only project-level interop evidence";
      fx.log(`culprit search held for interop: ${reason}`);
      aimed.steps = aimed.steps.filter(step => step !== "interop");
      if (!aimed.steps.length) return { result: `held: ${reason}` };
    }
  }
  // The reverts already on the searched line, as bisect reads them.
  const landedReverts = new Map<string, string>();
  const pendingOwners = state.culprits.filter(c => foreignRevert(fx, c) ||
    (c.revertCommit && c.revert && fx.queue.answer(c.revert) === "waiting"));
  const pendingReverts = savedPendingReverts(fx.git, pendingOwners);
  const probes = probe(fx, state, part, Boolean(aimed.targets.blockers), landedReverts, pendingReverts);
  const search = state.searching;
  const reach = (base: string, commits: string[]): Reach[] => {
    // One selection per range for this red run, its stand-down searches included.
    const tip = commits.at(-1)!;
    const key = JSON.stringify([base, tip, commits.length]);
    const known = asked[key];
    if (known) return known;
    const started = fx.now().getTime();
    let reached: Reach[];
    try {
      reached = fx.reachEach(base, tip, commits);
      if (reached.length !== commits.length) throw Error("incomplete range selection");
      fx.log(`reach of ${commits.length} commit(s) since ${short(base)}: ${reached.filter(one => one === null).length} unknown (${Math.round((fx.now().getTime() - started) / 1000)} s)`);
    } catch (error) {
      if (error instanceof RevertExecutionError) throw error;
      fx.log(`reach unknown, every commit is searched: ${String(error)}`);
      reached = commits.map(() => null);
    }
    asked[key] = reached;
    if (state.searching) writeState(fx.layout.state, state);
    return reached;
  };
  const fixed: string[] = [];
  const fixedForwardAt = (steps: string[], commit: string, run: string) => {
    if (!steps.length) return;
    const decision = `${steps.join(", ")} fixed forward at ${short(commit)}${run ? ` (probe ${run})` : ""}`;
    fixed.push(decision);
    fx.log(`${decision}. The next core checks main again`);
  };
  const outcome = (result: string, heldRuns?: string[]) => ({ result: [result, ...fixed].filter(Boolean).join("; "), heldRuns });
  // The steps a completed PASS at a newer tip fixed forward have left the search.
  const tipSearch = part === "wide" && search?.part === "wide" && search.commit === red.commit && search.run === red.run ? search : undefined;
  const leaveFixed = () => {
    const gone = new Set(tipSearch?.tip?.fixed.map(row => row.step));
    aimed.steps = aimed.steps.filter(step => !gone.has(step));
    for (const step of gone) delete aimed.targets[step];
  };
  for (const row of tipSearch?.tip?.fixed ?? []) fixed.push(`${row.step} fixed forward at ${short(row.commit)} (probe ${row.run})`);
  leaveFixed();
  if (tipSearch?.tip?.fixed.length && !aimed.steps.length) return outcome("");
  let start = main;
  let replay: ReturnType<typeof probes.initialReceipt>;
  if (search?.start && search.start !== main) {
    // An adopted starting probe decides the search as its live finish would:
    // only a start that measured nothing is measured again, at current main.
    replay = probes.initialReceipt(search.start, aimed.steps);
    if (replay) start = search.start;
  }
  if (search && search.start !== start) {
    search.start = start;
    delete search.decision;
    // A newly pinned start is the search's newest measurement of main.
    if (tipSearch) tipSearch.tip = { commit: start, at: fx.now().toISOString(), fixed: tipSearch.tip?.fixed ?? [] };
    writeState(fx.layout.state, state);
  }
  if (tipSearch && replay && !tipSearch.decision) {
    const decided = await checkTip(fx, state, tipSearch, main, aimed, probes.measure, reach);
    if ("held" in decided) return outcome(`held: ${decided.held}`);
    for (const row of decided) {
      fixedForwardAt([row.step], row.commit, row.run);
    }
    if (decided.length) {
      leaveFixed();
      if (!aimed.steps.length) return outcome("");
      replay = probes.initialReceipt(start, aimed.steps);
    }
  }
  for (const [step, rows] of Object.entries(aimed.targets)) {
    fx.log(standing.some(c => c.steps.includes(step)) ? `${step}: searching only the ${rows.length} failure(s) beyond the standing culprits' own`
      : `${step}: searching only the ${rows.length} failure(s) the red run names: ${rows.join(" ")}`);
  }
  const candidates = firstParents(fx.git, good, red.commit);
  const pending = [...new Set([...pendingOwners.map(c => c.commit), ...pendingReverts.keys()])];
  const linkedFixes = new Set(forward.values());
  const fix = candidates.findLast(commit => commit !== red.commit && linkedFixes.has(commit));
  const blockerTargets = aimed.targets.blockers;
  if (part === "core" && fix && blockerTargets?.length && !pending.length) {
    const checked = await probes.measure(fix, [], ["blockers"], false, undefined, undefined, blockerTargets);
    const observed = checked.failures?.blockers;
    if (checked.run && observed && !checked.unmeasured?.includes("blockers")) {
      const green = blockerTargets.filter(name => !observed.includes(name) && !checked.unmeasuredSubjects?.blockers?.includes(name));
      if (green.length) {
        const run = checked.stepRuns?.blockers ?? checked.run;
        rememberBlockers(fix, run, green);
        fx.log(`blockers: ${green.join(" ")} passed at fix forward ${short(fix)} (${run})`);
      }
    }
  }
  fx.log(`culprit search over ${candidates.length} commit(s) since ${short(good)} for ${aimed.steps.join(", ")}${pending.length ? `, taking out the pending reverts of ${pending.map(short).join(", ")}` : ""}`);
  const toolingFiles = aimed.steps.includes("tooling") ? aimed.targets.tooling ?? failures.tooling : undefined;
  if (aimed.steps.includes("tooling")) {
    fx.log(toolingFiles ? `tooling: the probes run only ${toolingFiles.length} test file(s): ${toolingFiles.join(" ")}`
      : `tooling: the red run (${red.run}) names no failed test file in ${TOOLING_RAW_LOG}; the probes run the whole step`);
  }
  // A red file's own history: each probe runs it under its name on the
  // probed line, and a commit owes it under any name it had since good.
  const histories = new Map<string, ToolingChain[]>();
  const toolingAt = toolingFiles && ((base: string) => {
    const tip = fx.git.isAncestor(red.commit, base) ? base : red.commit;
    const through = fx.git.isAncestor(tip, start) ? start : tip;
    let chains = histories.get(through);
    if (!chains) histories.set(through, chains = toolingChains(fx.git, good, red.commit, through, toolingFiles));
    return chains;
  });
  const chains = toolingAt?.(start);
  const greenBoundaries = boundaries.map(boundary => {
    const files = boundary.coverage.tooling;
    if (!files || !chains) return boundary;
    const { named } = toolingNamesOn(fx.git, chains, boundary.commit);
    const tooling = [...named].flatMap(([file, there]) => files.includes(there) ? [file] : []);
    return { ...boundary, coverage: { ...boundary.coverage, tooling } };
  });
  const moved = [...new Set(chains?.flatMap(toolingNamesSince) ?? [])].sort();
  if (moved.length) fx.log(`tooling: the red files had other names since ${short(good)}: ${moved.join(" ")}`);
  const result = await bisect({ good, red: red.commit, steps: aimed.steps, failures, pending, ...(Object.keys(aimed.targets).length ? { targets: aimed.targets } : {}),
    ...(moved.length ? { toolingNames: moved } : {}), start, greenBoundaries },
    async (base, reverts, steps, fresh, toolingScope, blockers) => {
      if (replay) {
        const first = replay;
        replay = undefined;
        return first.consume();
      }
      return probes.measure(base, reverts, steps, fresh, toolingAt, toolingScope, blockers);
    }, { git: fx.git, reaches: fx.reaches, reach, reverted: (culprit, revert) => landedReverts.set(culprit, revert) });
  if (result.kind === "flaky" || result.kind === "fixed-forward" || result.kind === "explained" || result.kind === "ambiguous") releaseLinked();
  if ("note" in result && result.note) fx.log(`culprit search: ${result.note}`);
  const evidence = result.main;
  if (evidence) fx.log(`fix-forward decision: main ${short(evidence.commit)}, valid through ${short(evidence.through)}; probe ${evidence.run}`);
  let confirmation: CoreConfirmation | undefined;
  if (part === "core" && (result.kind === "flaky" || result.kind === "fixed-forward") && evidence &&
      evidence.commit === fx.git.commit("refs/heads/main") && evidence.commit !== fx.git.commit("refs/heads/verified")) {
    const initial = result.probes[0];
    const coverage = initial?.greenCoverage;
    const tooling = coverage?.tooling;
    if (initial?.base === evidence.commit && !initial.reverts.length && coverage &&
        red.failed.every(step => coverage.steps.includes(step)) &&
        (!tooling || (failures.tooling?.length && failures.tooling.every(file => tooling.includes(file))))) {
      confirmation = { commit: evidence.commit, reason: result.kind };
    }
  }
  const runs = result.probes.map(p => p.run).filter(Boolean);
  if ("fixed" in result && result.fixed && evidence) fixedForwardAt(result.fixed, evidence.commit, evidence.run);
  switch (result.kind) {
    case "fixed-forward": {
      fixedForwardAt(aimed.steps, result.commit, result.main.run);
      return { ...outcome(""), confirmation };
    }
    case "flaky":
      task(fx, state, `- ${result.steps.join(", ")} went red once in the full check's ${part} run at ${short(red.commit)} (${red.run}) and green when measured again: a flaky step.`);
      return { ...outcome("flaky"), confirmation };
    case "explained":
      fx.log(`the red at ${short(red.commit)} is explained: it is green with the pending reverts taken out`);
      return outcome("explained by pending reverts");
    case "held":
      fx.log(`culprit search held: ${result.reason}${result.reason.startsWith(APPROVAL_HOLD) ? "; it resumes when approval inputs validate" : "; it is taken up again in half an hour"}`);
      return outcome(`held: ${result.reason}`, runs);
    case "blocked": {
      fx.log(`culprit search stopped: ${result.reason}; nothing is measured around ${short(result.culprit)}`);
      // A pending revert that no longer applies on main can never land: its
      // culprit is fixed forward instead, and the search runs again with it
      // standing, so the steps it broke are awaited and the rest searched.
      const main = fx.git.commit("refs/heads/main");
      const owner = pendingReverts.get(result.culprit)?.owner ?? result.culprit;
      const blocker = state.culprits.find(c => c.commit === owner && c.revertCommit && c.revert && !foreignRevert(fx, c) && fx.queue.answer(c.revert) === "waiting");
      if (blocker && main) {
        const prior = readRevertMessage(fx.git, blocker.revertCommit!);
        const onMain = composeReverts(fx.git, main, [blocker.commit], culprit => `full check: does the revert of ${short(culprit)} apply on main\n`,
          () => scopedRevertPaths(prior), revertSpans(blocker.commit, prior));
        if ("conflict" in onMain) {
          if (!await standDown(fx, state, blocker, main, onMain.conflict)) return outcome(`blocked: ${result.reason}`);
          const next = await searchAndRevert(fx, state, part, red, start, asked);
          if (next.result.startsWith("held:")) return next;
          return { ...next, result: `${short(blocker.commit)} fixed forward: ${onMain.conflict}; then ${next.result}` };
        }
      }
      // Blocked only at an older commit: nothing the search can decide. A
      // person is told once, and the steps wait for a green run or a person.
      fx.log(`blocked in the search from ${red.run}`);
      taskOnce(fx, state, `- The full check's ${part} culprit search for ${aimed.steps.join(", ")} cannot take ${short(result.culprit)} out at ${short(result.at)}: ${result.reason}. Find the culprit by hand, or fix ${short(result.culprit)} forward; the full check's log names each red run it stopped in.`);
      return outcome(`blocked: ${result.reason}`);
    }
    case "ambiguous": {
      // A range is a finding for a person: nothing is reverted or reopened.
      const within = new Set(result.commits);
      const skipped = result.probes.filter(p => p.verdict === "skip" && within.has(p.base));
      const reasons = [...new Set(skipped.map(p => p.reason ?? "no verdict"))];
      const unmeasured = skipped.length ? `, ${skipped.length} of them could not be measured (${reasons.join("; ")})` : "";
      task(fx, state, `- One of ${result.commits.map(short).join(", ")} turned ${result.failed.join(", ")} red in the full check's ${part} run (${red.run}); the search could not measure between them${unmeasured}: find and revert it by hand.`);
      return outcome(`ambiguous: ${result.commits.map(short).join(" ")}${skipped.length ? `; unmeasured: ${reasons.join("; ")}` : ""}`);
    }
    case "culprit": {
      if (!evidence) return outcome("held: the culprit has no newest-main probe", runs);
      const finding: Finding = {
        part, culprit: result.commit, subject: fx.git.subject(result.commit), steps: result.failed,
        run: result.range && result.range.tip !== red.commit ? evidence.run : red.run,
        tip: result.range?.tip ?? red.commit, good, candidates: result.range?.candidates ?? candidates.length,
        probes: runs, main: evidence, ...(result.note ? { note: result.note } : {}),
        ...(result.failures ? { failures: result.failures } : {}),
      };
      if (result.flaky.length) fx.log(`also red at ${short(red.commit)} once, green when measured again: ${result.flaky.join(", ")}`);
      if (result.dropped) {
        reportSelectionMiss(fx, state, finding, red.run);
      }
      const tip = fx.git.commit("refs/heads/main");
      if (tip && tip !== evidence.through &&
          !state.culprits.some(c => c.commit === finding.culprit && !forward.has(c)) && culpritOnMain(fx.git, finding.culprit, tip) === "present") {
        // A proved culprit survives an advance of main: what landed since the
        // pin is judged per failed step, and a step it may reach is checked
        // once more at the captured tip. Every other step keeps its proof.
        const check = search?.decision ?? tip;
        const files = result.failed.includes("tooling") ? result.failures?.tooling ?? toolingFiles : undefined;
        const atCheck = files && toolingChains(fx.git, good, red.commit, check, files);
        const names = atCheck?.flatMap(chain => [chain.file, ...toolingNamesSince(chain)]);
        const descends = fx.git.isAncestor(evidence.through, check);
        const between = descends ? firstParents(fx.git, evidence.through, check) : [];
        const blockers = result.failed.includes("blockers") ? result.failures?.blockers ??
          readBlockerFailures(result.probes.findLast(p => p.base === result.commit && p.failed.includes("blockers"))?.run)?.failed : undefined;
        const reaches = between.length ? reach(evidence.through, between) : [];
        const reachedBy = between.map((commit, index) => result.failed.filter(step => reachesAny(reaches[index]!, [step], names) ||
          (step === "blockers" && Boolean(blockers?.length) && fx.git.output(["diff", "--name-only", "--no-renames", "-z", `${commit}^`, commit,
            "--", ...blockers!.map(name => `tests/refusals/${name}/`)]).length > 0)));
        const reached = descends ? result.failed.filter(step => reachedBy.some(steps => steps.includes(step))) : result.failed;
        // A recheck chosen before a restart is resumed whole.
        const recheck = search?.decision && !reached.length ? result.failed : reached;
        let decided: { run: string; outcome: string } | undefined;
        if (recheck.length) {
          if (search && !search.decision) {
            search.decision = check;
            writeState(fx.layout.state, state);
          }
          const next = await probes.measure(check, [], recheck, true, atCheck && (() => atCheck));
          const targets = Object.fromEntries(Object.entries(result.failures ?? {}).filter(([step]) => recheck.includes(step) && SUBJECT_IDENTITY_STEPS.has(step)));
          if (files?.length && recheck.includes("tooling")) targets.tooling = files;
          if (blockers?.length && recheck.includes("blockers")) targets.blockers = blockers;
          const judged = aimedAt(blockers?.length && recheck.includes("blockers") ? withBlockerSubjects(next) : next, targets);
          if (next.run) runs.push(next.run);
          const measured = judged.verdict === "green" || judged.verdict === "red";
          const stillRed = measured ? recheck.filter(step => judged.failed.includes(step)) : [];
          const fixed = measured ? recheck.filter(step => !stillRed.includes(step) && !judged.unmeasured?.includes(step)) : [];
          const unknown = recheck.filter(step => !stillRed.includes(step) && !fixed.includes(step));
          decided = { run: next.run, outcome: [
            ...stillRed.map(step => `${step} red`), ...fixed.map(step => `${step} green`),
            ...unknown.map(step => `${step} without a verdict${judged.reason ? ` (${judged.reason})` : ""}, so the historical proof stands`),
          ].join(", ") };
          if (fixed.length) {
            if (next.run) {
              const coverage: Record<string, string[] | null> = Object.fromEntries(fixed.map(step => [step, targets[step] ?? null]));
              if (atCheck && fixed.includes("tooling")) coverage.tooling = [...toolingNamesOn(fx.git, atCheck, check).named.values()];
              if (part === "wide") rememberWideBoundary(fx, state, { commit: check, run: next.run, coverage });
              else (state.core.green_boundaries ??= []).push({ commit: check, run: next.run, coverage });
            }
            fixedForwardAt(fixed, check, next.run);
            if (fixed.length === result.failed.length) {
              releaseLinked();
              return outcome("");
            }
            finding.steps = result.failed.filter(step => !fixed.includes(step));
            if (finding.failures) finding.failures = Object.fromEntries(Object.entries(finding.failures).filter(([step]) => !fixed.includes(step)));
          }
          if (stillRed.length) finding.checked = { commit: check, run: next.run };
          if (unknown.length) fx.log(`fix-forward check for ${short(result.commit)} at ${short(check)} was inconclusive on ${unknown.join(", ")} (${judged.reason ?? judged.verdict}); using the historical proof`);
        }
        const parent = fx.git.firstParent(result.commit) ?? good;
        const receipt = (commit: string, verdict: "red" | "green") =>
          ({ commit, run: result.probes.findLast(p => p.base === commit && p.verdict === verdict && p.run)?.run ?? "" });
        finding.moved = {
          pin: evidence.through, check, pair: { red: receipt(result.commit, "red"), green: receipt(parent, "green") },
          ...(decided ? { recheck: { steps: recheck, ...decided } } : {}),
          steps: result.failed,
          ...(descends ? { commits: between.map((commit, index) => ({ commit, reached: reachedBy[index]!, owed: reaches[index]?.reached ?? null })) } : {}),
        };
      }
      const records = selectRecordRevert(fx.git, finding, result.proof);
      if (records) finding.records = records;
      releaseLinked();
      const deferred = prepareRevert(fx, state, finding);
      if (deferred) {
        const result = `${deferred.kind}: ${deferred.reason}`;
        fx.log(`culprit search ${result}`);
        return outcome(result, runs);
      }
      return outcome(`culprit ${short(result.commit)}`);
    }
  }
}

/** An open selector task keeps its first receipt and identity across later proofs. */
function reportSelectionMiss(fx: Effects, state: State, { culprit, part, steps }: Finding, run: string): void {
  const intro = "- Selection missed a reach: the step table says ";
  const affected = " reaches none of ";
  const proof = `, and the full check's ${part} culprit search proved it turned them red (`;
  const sortedSteps = [...steps].sort().join(", ");
  const line = `${intro}${culprit}${affected}${sortedSteps}${proof}${run}). Widen its row in tooling/gate/change-steps.ts.`;
  const open = state.tasks.some(t => {
    if (t.answer || !t.line.startsWith(intro)) return false;
    const [sha, rest] = t.line.slice(intro.length).split(affected, 2);
    if (!rest) return false;
    const end = rest.indexOf(proof);
    if (end < 0 || rest.slice(0, end).split(", ").sort().join(", ") !== sortedSteps) return false;
    // Older task lines abbreviated the culprit.
    return sha === culprit || (sha === short(culprit) && fx.git.commit(sha) === culprit);
  });
  if (open) fx.log(`already told: ${line}`);
  else task(fx, state, line);
}

/** Compose the revert on current main, for either part: the proof stays valid past its pin. */
function prepareRevert(fx: Effects, state: State, finding: Finding): { kind: "held" | "settled"; reason: string } | undefined {
  if (state.culprits.some(c => c.commit === finding.culprit)) {
    fx.log(`${short(finding.culprit)} was already found`);
    return undefined;
  }
  for (;;) {
    const base = fx.git.commit("refs/heads/main");
    if (!base) return { kind: "held", reason: "current main is unavailable" };
    const onMain = culpritOnMain(fx.git, finding.culprit, base);
    if (onMain !== "present") return { kind: "settled", reason: `${short(finding.culprit)} is ${onMain === "reverted" ? "already reverted" : "absent"} on main ${short(base)}` };
    const made = makeRevert(fx.git, base, finding, fx.landedSpan);
    let withheld: WithheldRecord[] = [];
    if ("commit" in made && finding.records && "rows" in finding.records) {
      try { withheld = withholdRecords(fx.git, finding.culprit, base, fx.now().toISOString(), finding.records.rows); }
      catch (error) { return { kind: "held", reason: `records revert: ${message(error)} (proof ${finding.run})` }; }
    }
    const revert = "commit" in made ? made.commit : null, why = "conflict" in made ? made.conflict : undefined;
    const culprit: Culprit = { commit: finding.culprit, part: finding.part, steps: finding.steps, run: finding.run,
      found_at: fx.now().toISOString(), revert: null, ...(why === undefined ? {} : { reason: why, found_on: base }),
      ...(finding.failures ? { failures: finding.failures } : {}) };
    const saved = revert ? readRevertMessage(fx.git, revert) : undefined;
    const notice = culpritNotice(fx.git, finding.culprit, saved, commits => ({
      comment: issueComment(finding, revert, why, base, commits),
      task: taskLine(finding, revert, why, commits),
    }));
    if (revert) {
      if (withheld.length) {
        rememberWithheldRecords(fx, state, withheld);
        notice.issues = [];
        notice.needsTask = false;
      }
      reserveCulpritRevert(culprit, revert, notice);
      state.culprits.push(culprit);
      return undefined;
    }
    // Keep the state-then-queue lock order used when enqueuing a reservation.
    const published = withStateLock(fx.layout.state, () => publishCulpritDecision(fx, culprit, base, () => {
      state.culprits.push(culprit);
      state.culpritAction = { culprit: finding.culprit, notice };
      writeState(fx.layout.state, state);
    }));
    if (published) return undefined;
  }
}

function rememberWithheldRecords(fx: Effects, state: State, rows: WithheldRecord[]): void {
  const held = state.withheld_records ??= [];
  for (const row of rows) {
    const previous = held.findIndex(one => one.shard === row.shard);
    if (previous >= 0 && held[previous]!.sources === row.sources) continue;
    const shard = `withheld oracle row for ${row.fixture} (${row.shard})`;
    const line = row.issue === undefined ? `Assign an owner to the ${shard}` : `Track the ${shard} under owner issue #${row.issue}`;
    row.task = task(fx, state, `- ${line}. ${withheldRecordProof(row)}.`);
    if (previous >= 0) held[previous] = row;
    else held.push(row);
  }
}

/** Use the culprit notice's at-most-once rule when a controller dies in GitHub. */
function tellWithheldRecords(fx: Effects, state: State): void {
  for (const row of state.withheld_records ?? []) {
    if (row.issue === undefined || row.notice === "sent" || row.notice === "failed") continue;
    if (row.notice === "claimed") {
      taskOnce(fx, state, `- Check whether issue #${row.issue} was told and reopened for the withheld ${row.shard}. Its notification was interrupted. ${withheldRecordProof(row)}.`);
      row.notice = "failed";
    } else {
      row.notice = "claimed";
      writeState(fx.layout.state, state);
      const outcome = fx.issue(row.issue, `The full check withheld ${row.shard}, owned by ${row.fixture}.\n\n${withheldRecordProof(row)}.\n\nA newer accepted fix naming this issue allows another recording.`);
      row.notice = outcome.ok ? "sent" : "failed";
      fx.log(outcome.line);
      if (!outcome.ok) taskOnce(fx, state, `- Tell and reopen issue #${row.issue} for the withheld ${row.shard}. ${outcome.line}. ${withheldRecordProof(row)}.`);
    }
    writeState(fx.layout.state, state);
  }
}

function culpritNotice(git: Git, culprit: string, saved: string | undefined,
  describe: (commits: readonly string[]) => Pick<CulpritAction["notice"], "comment" | "task">): CulpritAction["notice"] {
  const { commits, issues } = revertIssueScope(git, culprit, saved);
  return { ...describe(commits), issues, needsTask: issues.length === 0 };
}

function reserveCulpritRevert(culprit: Culprit, commit: string, notice: CulpritAction["notice"]): void {
  culprit.revert = null;
  culprit.reservation = { id: `${short(commit)}-${randomUUID().replaceAll("-", "")}`, commit, notice };
  delete culprit.reason;
}

function readRevertMessage(git: Git, revert: string): string {
  try { return git.run(["log", "-1", "--format=%B", revert]); }
  catch (error) {
    throw new RevertExecutionError(`cannot read saved revert ${short(revert)}: ${message(error)}`, { cause: error });
  }
}

function composeReplacement(fx: Effects, main: string, culprit: Culprit, revert: string, prior: string) {
  const paths = scopedRevertPaths(prior);
  const result = composeReverts(fx.git, main, [culprit.commit],
    () => `${prior.replace(REPLACES_REVERT, "").trimEnd()}\nFull-check-replaces-revert: ${revert}\n`,
    () => paths, revertSpans(culprit.commit, prior));
  return paths && "conflict" in result ? {conflict: `${result.conflict} (proof ${culprit.run})`} : result;
}

function revertSpans(culprit: string, message: string): Map<string, RevertSpan> | undefined {
  const span = recordedRevertSpan(message);
  return span ? new Map([[culprit, span]]) : undefined;
}

type SavedRevert = { owner: string; span?: RevertSpan; paths?: string[] };

function readSavedRevert(git: Git, sha: string, owner: string): SavedRevert {
  const message = readRevertMessage(git, sha);
  return { owner, span: recordedRevertSpan(message), paths: scopedRevertPaths(message) };
}

/** Every member can select the pending inverse, and a span owns its aliases. */
function savedPendingReverts(git: Git, culprits: readonly Culprit[]): Map<string, SavedRevert> {
  const byMember = new Map<string, SavedRevert>();
  for (const culprit of culprits) {
    const sha = culprit.revertCommit ?? culprit.reservation?.commit;
    if (!sha) continue;
    const saved = readSavedRevert(git, sha, culprit.commit);
    for (const member of saved.span?.commits ?? [culprit.commit]) {
      const previous = byMember.get(member);
      if ((saved.span?.commits.length ?? 1) > (previous?.span?.commits.length ?? (previous ? 1 : 0)))
        byMember.set(member, saved);
    }
  }
  return byMember;
}

const REPLACES_REVERT = /^Full-check-replaces-revert: [0-9a-f]{40,64}$/m;

function culpritOnMain(git: Git, commit: string, main: string): "absent" | "reverted" | "present" {
  if (!git.isAncestor(commit, main)) return "absent";
  const messages = git.run(["log", "--first-parent", "--format=%B", "--fixed-strings",
    "--grep", `This reverts commit ${commit}.`, `${commit}..${main}`]);
  return revertedBy(messages).includes(commit) ? "reverted" : "present";
}

function landedCulpritRevert(git: Git, culprit: string, at: string, submitted: string | undefined,
  onLine: ReturnType<typeof culpritOnMain>, landed: readonly string[]): string | undefined {
  if (submitted && git.isAncestor(submitted, at)) return submitted;
  if (onLine === "reverted") {
    const commits = git.run(["rev-list", "--first-parent", "--reverse", "--fixed-strings",
      "--grep", `This reverts commit ${culprit}.`, `${culprit}..${at}`]).split("\n").filter(Boolean);
    return revertsIn(git, [culprit, ...commits]).get(culprit);
  }
  return landed.find(sha => sha === submitted || revertedBy(readRevertMessage(git, sha)).includes(culprit));
}

function foreignRevert(fx: Effects, culprit: Culprit): boolean {
  const original = culprit.revertCommit ?? (culprit.reservation ? undefined : culprit.revert);
  const replacement = culprit.reservation?.commit;
  const excluding = culprit.reservation?.id ?? (culprit.revertCommit ? culprit.revert : undefined);
  const live = (sha?: string | null) => !!sha &&
    fx.queue.answer(sha, { liveOnly: true, wake: false, ...(excluding ? { excluding } : {}) }) !== null;
  return live(original) || (replacement !== original && live(replacement));
}

function publishCulpritDecision(fx: Effects, culprit: Culprit, main: string, write: () => void): boolean {
  const settle = () => {
    if (foreignRevert(fx, culprit) || fx.git.commit("refs/heads/main") !== main) return false;
    write();
    return true;
  };
  return fx.queue.withPublicationLock ? fx.queue.withPublicationLock(settle) : settle();
}

async function reconcileCulpritReverts(fx: Effects, state: State): Promise<void> {
  if (state.heldCulpritAction) return;
  for (const culprit of state.culprits) {
    const main = fx.git.commit("refs/heads/main");
    if (!main) return;
    const { commit, revert, revertCommit } = culprit;
    if (culprit.reservation) continue;
    const answer = revert ? fx.queue.answer(revert, { wake: !!revertCommit }) : null;
    const onMain = culpritOnMain(fx.git, commit, main);
    if (clearLandedCulprit(fx, state, culprit, main, answer, onMain)) continue;
    if (culprit.cleared) {
      // A too-late withdrawal keeps its exact entry until the landing answers.
      if (!revert || (answer && answer !== "waiting")) {
        await clearCulprit(fx, state, culprit, main, culprit.reason ?? `${short(commit)} was cleared by a green ${culprit.part} run`);
      }
      continue;
    }
    if (onMain === "absent") {
      await clearCulprit(fx, state, culprit, main, `${short(commit)} is no longer on main`);
      continue;
    }
    if (!revert || foreignRevert(fx, culprit)) continue;
    const label = `revert ${revertCommit ?? revert}`;
    const receipt = answer === "waiting" ? `${label} is waiting` : answer
      ? `${label} was ${answer.state} at ${answer.at} (${answer.message})` : `${label} is absent from the landing queue`;
    if (!revertCommit) {
      await standDown(fx, state, culprit, main, `${receipt}. The legacy record has no owned landing entry`, "terminal");
      continue;
    }
    if (answer === "waiting") continue;
    if (answer?.state !== "held") {
      await standDown(fx, state, culprit, main, receipt, "terminal");
      continue;
    }
    const prior = readRevertMessage(fx.git, revertCommit);
    if (!answer.hold || (REPLACES_REVERT.test(prior) && fx.git.firstParent(revertCommit) === main &&
        fx.now().getTime() - Date.parse(answer.at) < HELD_RETRY_MS)) {
      if (culprit.reason !== receipt) {
        culprit.reason = receipt;
        writeState(fx.layout.state, state);
      }
      continue;
    }
    const next = composeReplacement(fx, main, culprit, revertCommit, prior);
    if (fx.git.commit("refs/heads/main") !== main) return;
    state.heldCulpritAction = { culprit: commit, main, hold: answer.hold, receipt, next };
    writeState(fx.layout.state, state);
    await followHeldCulpritAction(fx, state);
    if (state.heldCulpritAction) return;
  }
}

/** Only this entry's owned withdrawal receipt authorizes a replacement. */
async function followHeldCulpritAction(fx: Effects, state: State): Promise<void> {
  const action = state.heldCulpritAction;
  if (!action) return;
  const { main, hold } = action;
  const culprit = state.culprits.find(c => c.commit === action.culprit && c.revert === hold.id);
  const tip = fx.git.commit("refs/heads/main");
  if (!tip) return;
  const current = culprit && culpritOnMain(fx.git, culprit.commit, tip) === "present";
  const owned = (answer: ReturnType<LandingQueue["answer"]>) =>
    answer && answer !== "waiting" && answer.state === "withdrawn" && answer.withdrawnHold === hold.answerNonce;
  if (owned(fx.queue.answer(hold.id)) || (current && tip === main))
    fx.queue.withdraw(hold.id, { held: hold, mayWithdraw: () => fx.git.commit("refs/heads/main") === main });
  if (culprit?.revertCommit && current && owned(fx.queue.answer(hold.id))) {
    if (foreignRevert(fx, culprit)) return;
    const revert = culprit.revertCommit;
    const next = tip === main ? action.next : composeReplacement(fx, tip, culprit, revert, readRevertMessage(fx.git, revert));
    if (fx.git.commit("refs/heads/main") !== tip) return;
    if ("conflict" in next) {
      await standDown(fx, state, culprit, tip, next.conflict, "withdrawn");
      return;
    }
    const notice = culpritNotice(fx.git, culprit.commit, readRevertMessage(fx.git, next.commit), commits => {
      const retry = `The full check queued revert ${next.commit} of ${landingSpanLabel(commits) ?? culprit.commit} on main ${short(tip)} after ${action.receipt}.`;
      return { comment: retry, task: `- ${retry}` };
    });
    if (publishCulpritDecision(fx, culprit, tip, () => {
      reserveCulpritRevert(culprit, next.commit, notice);
      delete state.heldCulpritAction;
      writeState(fx.layout.state, state);
    })) await followCulpritAction(fx, state);
    return;
  }
  delete state.heldCulpritAction;
  writeState(fx.layout.state, state);
}

/** Await a fix forward after a conflict or a terminal queue answer. */
async function standDown(fx: Effects, state: State, culprit: Culprit, main: string, why: string, disposition: "withdraw" | "withdrawn" | "terminal" = "withdraw"): Promise<boolean> {
  if (culprit.part === "wide") {
    const completed = rememberCompletedWide(state);
    if (completed && await recoverWideCulprit(fx, state, culprit, completed)) return true;
  }
  const entry = culprit.revert!, revert = culprit.revertCommit ?? entry;
  const saved = culprit.revertCommit ? readRevertMessage(fx.git, culprit.revertCommit) : undefined;
  if (saved && scopedRevertPaths(saved) && !why.includes(culprit.run)) why += ` (proof ${culprit.run})`;
  const told: StandDown = { part: culprit.part, culprit: culprit.commit, subject: fx.git.subject(culprit.commit), steps: culprit.steps, revert, main, why };
  const notice = culpritNotice(fx.git, culprit.commit, saved, commits => {
    const span = landingSpanLabel(commits);
    if (disposition !== "terminal") return { comment: standDownComment(told, span), task: standDownLine(told, span) };
    const forward = `Fix ${culprit.commit} forward because its ${why}.${span ? ` The queued revert would have covered ${span}.` : ""} The full check awaits a fix for ${culprit.steps.join(", ")}.`;
    return { comment: forward, task: `- ${forward}` };
  });
  const publish = () => {
    if (disposition === "withdrawn") delete state.heldCulpritAction;
    state.culpritAction = { culprit: culprit.commit, notice,
      ...(disposition === "withdraw" ? { queue: { kind: "withdraw", revert: entry, commit: revert } } : {}) };
    culprit.revert = null;
    delete culprit.revertCommit;
    culprit.reason = why;
    culprit.found_on = main;
    writeState(fx.layout.state, state);
  };
  if (!publishCulpritDecision(fx, culprit, main, publish)) return false;
  await settleCulpritAction(fx, state);
  return true;
}

/** Replay a submission by its reserved ID, then claim the notice. */
async function followCulpritAction(fx: Effects, state: State): Promise<void> {
  await settleCulpritAction(fx, state);
  for (const reserved of state.culprits) {
    if (!reserved.reservation) continue;
    const { id, commit: sha, notice } = reserved.reservation;
    if (!fx.queue.answer(id)) {
      const main = fx.git.commit("refs/heads/main");
      if (!main) throw Error("cannot submit a culprit revert without current main");
      const onMain = culpritOnMain(fx.git, reserved.commit, main);
      if (onMain !== "present") {
        if (!clearLandedCulprit(fx, state, reserved, main, null, onMain))
          await clearCulprit(fx, state, reserved, main, `${short(reserved.commit)} is no longer on main`);
        continue;
      }
      if (foreignRevert(fx, reserved)) continue;
      const ref = culpritRef(reserved.commit);
      if (fx.git.commit(ref) !== sha) fx.git.run(["update-ref", ref, sha]);
      // Take the controller-state lock before synchronous enqueue. The callback
      // reuses it and performs only the durable write under the queue lock.
      const submitted = await submitTo(fx.queue, sha, {
        first: true, once: true, id, unlessLive: reserved.revertCommit ?? sha,
        withEnqueue: enqueue => withStateLock(fx.layout.state, enqueue),
        beforeEnqueue: () => {
          reserved.revert = id;
          writeState(fx.layout.state, state);
        },
      });
      if (!submitted.submitted) {
        if (foreignRevert(fx, reserved)) continue;
        throw Error(submitted.line);
      }
      fx.log(`revert ${short(sha)} of ${short(reserved.commit)}: ${submitted.line}`);
    }
    reserved.revert = id;
    reserved.revertCommit = sha;
    delete reserved.reservation;
    state.culpritAction = { culprit: reserved.commit, notice };
    writeState(fx.layout.state, state);
    await settleCulpritAction(fx, state);
  }
}

async function settleCulpritAction(fx: Effects, state: State): Promise<void> {
  const action = state.culpritAction;
  if (!action) return;
  const culprit = state.culprits.find(c => c.commit === action.culprit);
  if (!culprit) throw Error(`pending action has no culprit ${action.culprit}`);
  if (action.queue) {
    const { kind, revert: entry, commit } = action.queue;
    // Remove this reader once verified contains the exact-ID controller.
    if (kind === "submit") {
      reserveCulpritRevert(culprit, entry, action.notice);
      delete state.culpritAction;
      writeState(fx.layout.state, state);
      return;
    }
    // A legacy SHA-only withdrawal has no owned entry to mutate.
    if (!isLandingEntryId(entry)) {
      delete state.culpritAction;
      writeState(fx.layout.state, state);
      return;
    }
    const answer = fx.queue.answer(entry, { wake: false });
    const main = fx.git.commit("refs/heads/main");
    if (main && clearLandedCulprit(fx, state, culprit, main, answer)) return;
    const withdrawn = fx.queue.withdraw(entry, { once: true });
    if (withdrawn === "too-late") {
      culprit.revert = entry;
      if (commit) culprit.revertCommit = commit;
      delete culprit.reason;
      delete state.culpritAction;
      writeState(fx.layout.state, state);
      return;
    }
    dropCulpritRef(fx.git, action.culprit, commit);
    fx.log(culprit.cleared
      ? `${action.notice.comment}${withdrawn === "unknown" ? "" :
        `; its revert ${short(entry)} is ${withdrawn === "withdrawn" ? "withdrawn" : "withdrawn when its check ends"}`}`
      : `the revert ${short(entry)} of ${short(culprit.commit)} no longer applies on main ${short(culprit.found_on!)}: ${culprit.reason}; withdrawal ${withdrawn}, and ${short(culprit.commit)} awaits a fix forward`);
    delete action.queue;
    writeState(fx.layout.state, state);
  }
  const notice = action.notice;
  if (notice.inFlight !== undefined) {
    // GitHub may have accepted the comment before the controller died.
    // Keep the uncertainty actionable locally, without another public post.
    taskOnce(fx, state, `${notice.task} Check whether issue #${notice.inFlight} was told and reopened. Its notification was interrupted.`);
    delete notice.inFlight;
  }
  while (notice.issues.length) {
    const n = notice.issues.shift()!;
    notice.inFlight = n;
    writeState(fx.layout.state, state);
    const outcome = fx.issue(n, notice.comment);
    if (!outcome.ok) notice.needsTask = true;
    delete notice.inFlight;
    writeState(fx.layout.state, state);
    fx.log(outcome.line);
  }
  if (notice.needsTask) task(fx, state, notice.task);
  if (culprit.cleared) state.culprits = state.culprits.filter(c => c !== culprit);
  delete state.culpritAction;
  writeState(fx.layout.state, state);
}

/**
 * A standing culprit (its revert could not be made) recorded without the
 * failure identity of a step is judged again against its red run and its own
 * red probe, read with today's identity readers (culprit.ts `rejudge`). It
 * only completes or clears the record: no revert is queued, withdrawn or made.
 */
async function rejudgeStanding(fx: Effects, state: State, part: Part, red: string): Promise<void> {
  for (const culprit of [...state.culprits]) {
    if (culprit.part !== part || culprit.revert !== null || culprit.reservation || culprit.cleared) continue;
    const open = culprit.steps.filter(step => SUBJECT_IDENTITY_STEPS.has(step) && !culprit.failures?.[step]?.length);
    if (!open.length) continue;
    const key = probeKey(culprit.commit, []);
    const proof: Record<string, string[]> = {};
    for (const step of open) {
      const cached = state.probes.findLast(p => p.key === key && p.step === step && p.verdict === "red" && p.run);
      if (cached) Object.assign(proof, readFailureIdentities(cached.run, [step]));
    }
    if (!Object.keys(proof).length) continue;
    const judged = rejudge({ commit: culprit.commit, steps: culprit.steps, ...(culprit.failures ? { failures: culprit.failures } : {}) },
      readFailureIdentities(culprit.run, open), proof, SUBJECT_IDENTITY_STEPS);
    if (!judged) continue;
    const why = judged.dropped.map(step => `its ${step} failures ${(proof[step] ?? []).join(" ")} are not the red run's`).join("; ");
    if (!judged.steps.length) {
      // The task line joins the clearance's own state write: a controller
      // stopped after it keeps both, or neither.
      const issues = issuesNamed(fx.git.run(["log", "-1", "--format=%B", culprit.commit]));
      const reason = `${short(culprit.commit)} is no culprit of the ${part} red it was named for (${culprit.run}): ${why}`;
      task(fx, state, `- ${reason}. Its standing record is withdrawn${issues.length ? `; #${issues.join(", #")} was reopened when it was found: close it again if its work is done` : ""}.`);
      await clearCulprit(fx, state, culprit, red, reason);
      continue;
    }
    Object.assign(culprit, { steps: judged.steps, failures: judged.failures });
    writeState(fx.layout.state, state);
    fx.log(`${short(culprit.commit)} judged again on its own red probe: it stands on ${judged.steps.join(", ")}` +
      (judged.dropped.length ? `; ${why}` : ""));
  }
}

/** A task line, unless the same line is already open. */
function taskOnce(fx: Effects, state: State, line: string): void {
  if (state.tasks.some(t => t.line === line && !t.answer)) { fx.log(`already told: ${line}`); return; }
  task(fx, state, line);
}

/**
 * A landed fix releases the wait. Its trailer links an essential fix to the
 * culprit even when the fix has its own issue. The next search measures red
 * again and may still find the original culprit.
 */
function fixedForward(fx: Effects, state: State, part: Part, tip: string): Map<Culprit, string> {
  const blockers = new Map<Culprit, string>();
  state.culprits = state.culprits.filter(culprit => {
    if (culprit.part !== part || culprit.revert !== null || culprit.reservation || culprit.cleared ||
        !culprit.found_on) return true;
    const fix = fixForward(fx.git, culprit.commit, culprit.found_on, tip);
    if (!fix) return true;
    // Keep the link discoverable if the controller restarts during the
    // case-targeted search. This owner does not participate in aim.
    if (part === "core" && culprit.steps.includes("blockers")) blockers.set(culprit, fix.sha);
    fx.log(`${short(culprit.commit)} is fixed forward by ${short(fix.sha)}${fix.linked ? " (Fix-forward-of)" : `, which names #${fix.named.join(", #")}`}`);
    return blockers.has(culprit);
  });
  return blockers;
}

/** The first commit after `from` up to `tip` that fixes `culprit` forward: a Fix-forward-of trailer, or a body naming its issue. */
function fixForward(git: Git, culprit: string, from: string, tip: string): { sha: string; linked: boolean; named: number[] } | undefined {
  if (!git.isAncestor(from, tip)) return undefined;
  const issues = issuesNamed(git.run(["log", "-1", "--format=%B", culprit]));
  for (const sha of firstParents(git, from, tip)) {
    const [body = "", trailers = ""] = git.output(["log", "-1", "--format=%B%x00%(trailers:key=Fix-forward-of,valueonly,unfold=true)", sha]).split("\0");
    const linked = trailers.trim().split("\n").includes(culprit);
    const named = issuesNamed(body).filter(n => issues.includes(n));
    if (linked || named.length) return { sha, linked, named };
  }
  return undefined;
}

/**
 * An operator's request to recompose a culprit revert the landing check
 * refused, or that was withdrawn, on newest main (`--recompose-revert`). The
 * command line checks it and saves it; the controller, the only writer of
 * culprit decisions, takes it at its next cycle, checks it again, and saves
 * the new revert as a decision before submitting it, as for a held revert.
 */
export type RecomposeRequest = { revert: string; at: string };
type RecomposeTarget = { culprit: Culprit; prior: string; answer: LandingAnswer; main: string };

/** Why `revert` cannot be recomposed now, or what recomposing it replaces. */
function recomposeTarget(git: Git, queue: LandingQueue, state: State, revert: string): RecomposeTarget | { refused: string } {
  const prior = git.commit(revert);
  if (!prior) return { refused: `${revert} names no commit` };
  const message = readRevertMessage(git, prior);
  const named = revertedBy(message)[0];
  if (!/^Full-check-run: \S/m.test(message) || !/^Full-check-step: \S/m.test(message) || !named)
    return { refused: `${short(prior)} is not a full-check culprit revert` };
  const culprit = state.culprits.find(c => c.commit === named);
  if (!culprit) return { refused: `the full check holds no culprit ${short(named)}, which ${short(prior)} reverts` };
  if (culprit.cleared) return { refused: `culprit ${short(named)} was cleared: ${culprit.reason ?? "green"}` };
  if (culprit.reservation) return { refused: `culprit ${short(named)} already has revert ${short(culprit.reservation.commit)} to submit` };
  if (culprit.revertCommit && culprit.revertCommit !== prior)
    return { refused: `culprit ${short(named)}'s revert is ${short(culprit.revertCommit)}, not ${short(prior)}` };
  const answer = queue.answer(culprit.revertCommit === prior && culprit.revert ? culprit.revert : prior, { wake: false });
  if (answer === "waiting") return { refused: `revert ${short(prior)} is still queued` };
  if (!answer) return { refused: `the landing queue has no answer for revert ${short(prior)}` };
  if (answer.state === "landed") return { refused: `revert ${short(prior)} landed` };
  if (answer.state === "held") return { refused: `revert ${short(prior)} is held, and the controller recomposes a held revert itself` };
  const main = git.commit("refs/heads/main");
  if (!main) return { refused: "current main is unavailable" };
  const onMain = culpritOnMain(git, named, main);
  if (onMain !== "present") return { refused: `culprit ${short(named)} is ${onMain === "reverted" ? "already reverted" : "absent"} on main ${short(main)}` };
  const from = culprit.found_on ?? git.firstParent(prior);
  const fix = from ? fixForward(git, named, from, main) : undefined;
  if (fix) return { refused: `culprit ${short(named)} is fixed forward by ${short(fix.sha)}` };
  return { culprit, prior, answer, main };
}

/** The command line's half: check the request against the state and queue, then save it for the controller. */
export function requestRecompose(layout: Layout, git: Git, queue: LandingQueue, revert: string, now: Date): string {
  // The state's lock orders this writer with the controller's publications and other requests.
  return withStateLock(layout.state, () => {
    const target = recomposeTarget(git, queue, readState(layout.state), revert);
    if ("refused" in target) throw Error(`cannot recompose revert ${revert}: ${target.refused}`);
    const saved = readRecomposeRequest(layout.recompose);
    if (saved !== null) {
      if (saved === "malformed" || saved.revert !== target.prior) throw Error(`another recompose request waits for the controller: ${layout.recompose}`);
      return `the recompose of revert ${target.prior} already waits for the controller`;
    }
    const request: RecomposeRequest = { revert: target.prior, at: now.toISOString() };
    writeFileSync(layout.recompose, JSON.stringify(request) + "\n");
    return `requested: the controller recomposes revert ${target.prior} of ${target.culprit.commit} (landing answer ${target.answer.state}) on newest main at its next cycle; --status shows its new revert`;
  });
}

function readRecomposeRequest(file: string): RecomposeRequest | null | "malformed" {
  let text: string;
  try { text = readFileSync(file, "utf8"); }
  catch (error) { if ((error as NodeJS.ErrnoException).code === "ENOENT") return null; throw error; }
  try {
    const value = JSON.parse(text) as Partial<RecomposeRequest>;
    if (typeof value.revert === "string" && /^(?:[0-9a-f]{40}|[0-9a-f]{64})$/.test(value.revert) && typeof value.at === "string") return { revert: value.revert, at: value.at };
  } catch { /* malformed below */ }
  return "malformed";
}

/** The controller's half: recompose and save the decision, then submit it with the culprit's other reservations. */
async function followRecomposeRequest(fx: Effects, state: State): Promise<void> {
  const request = readRecomposeRequest(fx.layout.recompose);
  if (!request) return;
  const settle = (line?: string) => {
    if (line) taskOnce(fx, state, `- ${line}`);
    writeState(fx.layout.state, state);
    rmSync(fx.layout.recompose, { force: true });
  };
  if (request === "malformed") return settle(`The recompose request ${fx.layout.recompose} is malformed and was dropped.`);
  // A controller stopped after saving its decision has already replaced it.
  const replaces = `Full-check-replaces-revert: ${request.revert}`;
  if (state.culprits.some(c => [c.reservation?.commit, c.revertCommit].some(sha => sha && readRevertMessage(fx.git, sha).split("\n").includes(replaces))))
    return settle();
  const target = recomposeTarget(fx.git, fx.queue, state, request.revert);
  if ("refused" in target) return settle(`The requested recompose of revert ${request.revert} was refused: ${target.refused}.`);
  const { culprit, prior, answer, main } = target;
  const next = composeReplacement(fx, main, culprit, prior, readRevertMessage(fx.git, prior));
  if ("conflict" in next) return settle(`The requested recompose of revert ${prior} does not apply on main ${short(main)}: ${next.conflict}.`);
  const notice = culpritNotice(fx.git, culprit.commit, readRevertMessage(fx.git, next.commit), commits => {
    const line = `The full check recomposed revert ${prior} of ${landingSpanLabel(commits) ?? culprit.commit}, ${answer.state} by the landing check, as ${next.commit} on main ${short(main)}, as an operator asked.`;
    return { comment: line, task: `- ${line}` };
  });
  if (!publishCulpritDecision(fx, culprit, main, () => {
    reserveCulpritRevert(culprit, next.commit, notice);
    writeState(fx.layout.state, state);
  })) return; // Main moved or a revert of it went live: the next cycle checks the request again.
  rmSync(fx.layout.recompose, { force: true });
  fx.log(`recomposed revert ${short(prior)} of ${short(culprit.commit)} as ${short(next.commit)} on main ${short(main)}`);
  await followCulpritAction(fx, state);
}

/** Probes and core runs advancing stale verified share this rank; chosen per run. */
export const CULPRIT_SEARCH_RANK: Priority = "culprit-search";

/**
 * A red tooling test file's names along main's first-parent line from the
 * last green commit to newest main, the red run's tip in between.
 * `events`, newest first, are the commits that renamed it (`name`), deleted
 * it (`name` null) or added it (`added`), each judged against its own first
 * parent; `before` is its name at the last green commit, null when the range
 * added it. A move followed by edits in later commits is still a rename.
 *
 * Limit: a commit that moves a red test and rewrites most of it at once is a
 * deletion and an unrelated addition to any rename detection, so the lines
 * before it see the file added after them, green, and the proof names the
 * move. Renamed census cases are not followed either.
 */
export type ToolingChain = { file: string; before: string | null; events: { commit: string; name: string | null; added?: true }[] };

type PathChange = { status: string; path: string; from?: string };

/**
 * Every red file's chain from one path-limited walk of the line from `good`
 * to `newest` (`git log --first-parent -M --diff-filter=ADR -- tooling`):
 * back from its red name at `red` to the last green commit, and on past the
 * red run to newest main.
 */
export function toolingChains(git: Git, good: string, red: string, newest: string, files: readonly string[]): ToolingChain[] {
  const out = git.output(["log", "--first-parent", "-M", "--diff-filter=ADR", "--name-status", "-z", "--format=%x01%H", `${good}..${newest}`, "--", "tooling"]);
  const walked: { commit: string; changes: PathChange[] }[] = [];
  for (const record of out.split("\x01").filter(Boolean)) {
    const fields = record.split("\0").map(field => field.replace(/^\n/, ""));
    const changes: PathChange[] = [];
    for (let k = 1; k < fields.length && fields[k];) {
      const status = fields[k]!;
      if (status.startsWith("R")) { changes.push({ status: "R", from: fields[k + 1]!, path: fields[k + 2]! }); k += 3; }
      else { changes.push({ status: status[0]!, path: fields[k + 1]! }); k += 2; }
    }
    if (fields[0]) walked.push({ commit: fields[0], changes });
  }
  const upToRed = new Set(firstParents(git, good, red));
  const before = walked.filter(one => upToRed.has(one.commit)), after = walked.filter(one => !upToRed.has(one.commit)).reverse();
  return files.map(file => {
    const events: ToolingChain["events"] = [];
    let name = file, added = false;
    back: for (const { commit, changes } of before) {
      for (const change of changes) {
        if (change.status === "R" && change.path === name) { events.push({ commit, name }); name = change.from!; break; }
        if (change.status === "A" && change.path === name) { events.push({ commit, name, added: true }); added = true; break back; }
      }
    }
    const later: ToolingChain["events"] = [];
    let current: string | null = file;
    for (const { commit, changes } of after) {
      const change = changes.find(one => (one.status === "R" ? one.from : one.path) === current && one.status !== "A");
      if (!change) continue;
      current = change.status === "R" ? change.path : null;
      later.push({ commit, name: current });
      if (current === null) break;
    }
    return { file, before: added ? null : name, events: [...later.reverse(), ...events] };
  });
}

/**
 * Each red file's name on `line` (a commit, or one with reverts composed on
 * top): the name its newest event at or before the line gave it, else its
 * name at the last green commit. A file the range added after the line has
 * none there and is not red there (`added`). A line whose reverts undid a
 * rename has another of the chain's names, and one whose `reverts` take out
 * the commit that added the file has none, as if added after it. A file that
 * existed on the line but has none of its names there for any other reason
 * (moved or deleted where the walk did not see) cannot be measured:
 * `unmeasured`, never green.
 */
export function toolingNamesOn(git: Git, chains: readonly ToolingChain[], line: string, reverts: readonly string[] = []): { named: Map<string, string>; added: string[]; unmeasured: string[] } {
  const ancestry = new Map<string, boolean>();
  const reaches = (commit: string) => { let known = ancestry.get(commit); if (known === undefined) ancestry.set(commit, known = git.isAncestor(commit, line)); return known; };
  const all = (chain: ToolingChain) => [...new Set([chain.file, ...chain.before ? [chain.before] : [], ...chain.events.flatMap(one => one.name ? [one.name] : [])])];
  const asked = [...new Set(chains.flatMap(all))];
  const present = new Set(asked.length ? git.output(["ls-tree", "-r", "-z", "--name-only", line, "--", ...asked]).split("\0").filter(Boolean) : []);
  const named = new Map<string, string>(), added: string[] = [], unmeasured: string[] = [];
  for (const chain of chains) {
    const event = chain.events.find(one => reaches(one.commit));
    if (!event && chain.before === null) { added.push(chain.file); continue; }
    const name = event ? event.name : chain.before;
    const there = name && present.has(name) ? name : all(chain).find(other => present.has(other));
    if (there) named.set(chain.file, there);
    // The line's own reverts take out the commit that added it: not red there.
    else if (chain.events.some(one => one.added && reverts.includes(one.commit))) added.push(chain.file);
    else unmeasured.push(`${chain.file} has none of its names (${all(chain).join(", ")}) at ${short(line)}`);
  }
  return { named, added, unmeasured };
}

/** Every other name a red file had on the line since the last green commit. */
export function toolingNamesSince(chain: ToolingChain): string[] {
  return [...new Set([...chain.before ? [chain.before] : [], ...chain.events.flatMap(one => one.name ? [one.name] : [])])].filter(name => name !== chain.file).sort();
}

const APPROVAL_HOLD = "native-counts approval policy at ";
const HELD_APPROVAL_SITE = new RegExp(`^held: ${APPROVAL_HOLD}([0-9a-f]{40}): `);
const approvalHoldReason = (commit: string, reason: string) => `${APPROVAL_HOLD}${commit}: ${reason}`;
type CountProbeInputs = Pick<MeasurementRequest["options"], "countBase" | "countController" | "countSnapshot" | "countApprovals">;
type PinnedCountProbeInputs = CountProbeInputs & { countController: string; countSnapshot: string };
type ProbeOwner = ProbeMeasurement & { count?: { key: string; identity: CountProbeIdentity }; scopeKey?: string; contract?: string };
type CountProbeRequest = { options: CountProbeInputs; count?: ProbeOwner["count"] } | { verdict: "skip" | "held"; reason: string };
const COUNT_PROBE_IDENTITY = "count-probe-inputs.json";

/** Recheck the approvals of the revision that owns the count policy. */
function countApprovalPolicy(fx: Effects, policy: string, candidate: string, snapshot: ReturnType<typeof readSnapshots> | null):
  { key: string | undefined } | { reason: string } {
  try {
    const acceptances = readCountAcceptancesAt(policy, args => fx.git.output(args));
    if (!acceptances.length) return { key: undefined };
    const files = [...new Set(acceptances.map(entry => `${entry.path}/case.ts`))];
    const present = (commit: string) => new Set(fx.git.output(["ls-tree", "-z", "--name-only", commit, "--", ...files])
      .split("\0").filter(Boolean).map(file => dirname(file)));
    const ownerCases = present(policy), cases = candidate === policy ? ownerCases : present(candidate);
    const dropped = COUNT_BACKENDS.flatMap(backend => checkCountAcceptances(backend, acceptances,
      absorbedCountApprovals(backend, snapshot), undefined, fx.readCountEvidence, { ownerCases, cases }).verdict.droppedAcceptances
      .map(({ path, text }) => `${backend} ${path}: ${text}`));
    if (dropped.length) return { reason: dropped.join("; ") };
    return { key: countApprovalKey(acceptances) };
  } catch (error) { return { reason: message(error) }; }
}

/** The full core uses the candidate's policy, even when the controller is pinned elsewhere. */
function coreApprovalEvidenceReady(fx: Effects, commit: string, verified: string | null): boolean {
  let snapshot: ReturnType<typeof readSnapshots> | null = null;
  if (verified) {
    try { snapshot = readSnapshots(snapshotOf(fx.layout, verified)); }
    catch { /* The full core seeds an unavailable base. No receipt can be read from it. */ }
  }
  return "key" in countApprovalPolicy(fx, commit, commit, snapshot);
}

/** Recheck pinned policy data without preparing or running a candidate. */
function probeCountInputs(fx: Effects, candidate: string): { options: PinnedCountProbeInputs } | { verdict: "skip" | "held"; reason: string } {
  const verified = fx.git.commit("refs/heads/verified");
  const countBase = verified ? snapshotOf(fx.layout, verified) : undefined;
  const countController = fx.measurement?.code() ?? fx.git.commit("HEAD");
  if (!countBase || !countController) return { verdict: "skip", reason: "no verified snapshot or pinned controller for the probe" };
  let snapshot: ReturnType<typeof readSnapshots>;
  try { snapshot = readSnapshots(countBase); }
  catch (error) { return { verdict: "skip", reason: `comparison base ${countBase} cannot be read: ${message(error)}` }; }
  const policy = countApprovalPolicy(fx, countController, candidate, snapshot);
  if ("reason" in policy) return { verdict: "held", reason: policy.reason };
  return { options: { countBase, countController, countSnapshot: snapshot.fingerprint, ...(policy.key ? { countApprovals: policy.key } : {}) } };
}

/**
 * The search's probes and their receipts. `toolingAt`, the chains of the
 * red run's failed tooling test files,
 * narrows the tooling step to those files as named on the probed line
 * (toolingNamesOn); its failures are read back under the red run's names, and
 * its cached verdicts are keyed by the list that ran.
 */
export function probe(fx: Effects, state: State, part: Part, blockerSubjects = false, landedReverts: ReadonlyMap<string, string> = new Map(),
  pendingReverts = savedPendingReverts(fx.git, state.culprits)) {
  const occurrences = new Map<string, number>();
  const subjects = (p: Probe, blockerRun = p.run) => blockerSubjects && p.steps.includes("blockers") ? withBlockerSubjects(p, blockerRun) : p;
  let instrument: { controller: string; inputs: CountInstrument; key: string } | undefined;
  function countRequest(commit: string): CountProbeRequest {
    const inputs = probeCountInputs(fx, commit);
    if ("reason" in inputs) return { verdict: inputs.verdict,
      reason: inputs.verdict === "held" ? approvalHoldReason(commit, inputs.reason) : `native-counts: ${inputs.reason}` };
    const { countController: controller, countSnapshot: snapshot, countApprovals: approvals } = inputs.options;
    if (!instrument || instrument.controller !== controller) {
      try {
        const source = fx.git.commit("HEAD") === controller ? fx.git.cwd : fx.measurement?.source(controller) ?? fx.git.cwd;
        const inputs = countInstrumentAt(fx.git, controller, source);
        instrument = { controller, inputs, key: countInstrumentKey(inputs) };
      } catch (error) {
        if (error instanceof RevertExecutionError) throw error;
        return { verdict: "skip", reason: `native-counts: cannot identify the pinned count instrument: ${message(error)}` };
      }
    }
    return { options: inputs.options, count: { key: countProbeKey(instrument.key, snapshot, approvals),
      identity: { instrument: instrument.inputs, snapshot, ...(approvals !== undefined ? { approvals } : {}) } } };
  }

  const requestKey = (base: string, reverts: string[], steps: string[], fresh: boolean, count?: ProbeOwner["count"],
    toolingScope?: readonly string[], blockers?: readonly string[], scopeKey?: string) =>
    JSON.stringify([base, reverts, steps, fresh, count?.key ?? null, ...(toolingScope ? [[...toolingScope].sort()] : []),
      ...(blockers?.length ? [{ blockers: [...blockers].sort() }] : []), ...(scopeKey ? [{ scopeKey }] : [])]);
  function savedProbe(slot: string, decision = false): Probe | undefined {
    const saved = state.searching?.probes[slot];
    if (saved?.verdict !== "red" && saved?.verdict !== "green") return decision ? saved : undefined;
    // A receipt saved before its step's identity reader existed names none:
    // read it from the saved run now, as a fresh measurement of that run
    // would. Tooling's names are mapped by the probe that ran it.
    // Likewise the subjects it did not measure, which receipts saved before that reader lack.
    if (!saved.run) return saved;
    const unread = saved.failed.filter(step => step !== "tooling" && !saved.failures?.[step]?.length);
    const read = unread.length ? readFailureIdentities(saved.run, unread) : {};
    const unrun = saved.unmeasuredSubjects ? {} : readUnmeasuredSubjects(saved.run, saved.steps.filter(step =>
      SUBJECT_IDENTITY_STEPS.has(step) && !saved.unmeasured?.includes(step)));
    if (!Object.keys(read).length && !Object.keys(unrun).length) return subjects(saved);
    return subjects({ ...saved, ...(Object.keys(read).length ? { failures: { ...saved.failures, ...read } } : {}),
      ...(Object.keys(unrun).length ? { unmeasuredSubjects: unrun } : {}) });
  }
  function initialReceipt(base: string, steps: string[]) {
    if (!state.searching || !Object.keys(state.searching.probes).length) return undefined;
    const request: CountProbeRequest = steps.includes(NATIVE_COUNTS) ? countRequest(base) : { options: {} };
    if ("reason" in request) return undefined;
    const key = requestKey(base, [], steps, true, request.count);
    const saved = savedProbe(`${key}:1`) ?? widerStartReceipt(base, steps, request.count?.key ?? null);
    if (!saved) return undefined;
    return { consume() {
      if (part === "wide") beforeWideMeasurement(fx, state);
      // The replay fills the first request. A later fresh request still measures.
      occurrences.set(key, 1);
      return saved;
    } };
  }

  /**
   * The start's receipt for more steps than the search now asks of it (a
   * step fixed forward at a newer tip has left the search), narrowed to the
   * steps it asks: those steps were measured in that run all the same.
   */
  function widerStartReceipt(base: string, steps: readonly string[], countKey: string | null): Probe | undefined {
    for (const slot of Object.keys(state.searching?.probes ?? {})) {
      if (!slot.endsWith(":1")) continue;
      let request: unknown;
      try { request = JSON.parse(slot.slice(0, -2)); } catch { continue; }
      if (!Array.isArray(request) || request.length !== 5) continue;
      const [at, reverts, saved, fresh, count] = request as [unknown, unknown, unknown, unknown, unknown];
      if (at !== base || !Array.isArray(reverts) || reverts.length || fresh !== true || !Array.isArray(saved)) continue;
      if (!steps.every(step => saved.includes(step)) || (steps.includes(NATIVE_COUNTS) && count !== countKey)) continue;
      const receipt = savedProbe(slot);
      if (receipt) return narrowedProbe(receipt, steps);
    }
    return undefined;
  }

  const measure = async (base: string, reverts: string[], steps: string[], fresh: boolean,
    toolingAt?: (base: string) => readonly ToolingChain[], toolingScope?: readonly string[], blockers?: readonly string[]): Promise<Probe> => {
    if(part==="wide")beforeWideMeasurement(fx,state);
    const result = (verdict: Probe["verdict"], run: string, failed: string[] = [], reason?: string): Probe =>
      ({ base, reverts, steps, verdict, failed, run, ...(reason ? { reason } : {}) });
    const scopes = new Map<string, string[]>(), spans = new Map<string, RevertSpan>();
    for (const commit of reverts) {
      const landed = landedReverts.get(commit);
      const { paths, span } = (landed ? readSavedRevert(fx.git, landed, commit) : pendingReverts.get(commit)) ?? {};
      if (paths) scopes.set(commit, paths);
      if (span) {
        const through = span.commits.findLastIndex(member => onFirstParent(fx.git, member, base));
        const prefix = span.commits.slice(0, through + 1);
        if (prefix.length > 1) spans.set(commit, { parent: span.parent, tip: prefix.at(-1)!, commits: prefix });
      }
    }
    const scopeKey = reverts.length ? JSON.stringify({ inventories: "current", scopes: [...scopes], spans: [...spans] }) : undefined;
    // Count evidence is scoped to the clean composition, including cases restored or removed by a revert.
    const compose = () => reverts.length
      ? composeReverts(fx.git, base, reverts, (culprit, commits) =>
        `full check: ${short(base)} without ${short(culprit)}\n\n${commits.map(commit => `This reverts commit ${commit}.\n`).join("")}`,
        culprit => scopes.get(culprit), spans)
      : { commit: base, inverses: [] };
    const countLine = steps.includes(NATIVE_COUNTS) ? compose() : undefined;
    if (countLine && "conflict" in countLine) return { ...result("blocked", "", [], countLine.conflict), blockedBy: countLine.culprit };
    const request: CountProbeRequest = countLine ? countRequest(countLine.commit) : { options: {} };
    if ("reason" in request) return result(request.verdict, "", [], request.reason);
    const { count, options: countProbe } = request;
    // A fresh proof is reusable only at the same call in this interrupted
    // search. A later fresh measurement on the same line still runs again.
    const key = requestKey(base, reverts, steps, fresh, count, toolingScope, blockers, scopeKey);
    const occurrence = (occurrences.get(key) ?? 0) + 1;
    occurrences.set(key, occurrence);
    const slot = `${key}:${occurrence}`;
    const search = state.searching;
    const resumed = savedProbe(slot, search?.decision === base);
    if (resumed) return resumed;
    // The clean line: every culprit the search takes out, reverted on top.
    // One whose revert does not apply blocks it, and nothing is measured:
    // measuring with that culprit left in named one innocent commit after
    // another on 2026-11-26/27.
    const composed = countLine ?? compose();
    if ("conflict" in composed) return { ...result("blocked", "", [], composed.conflict), blockedBy: composed.culprit };
    const commit = composed.commit;
    const tooling = steps.includes("tooling") ? toolingAt?.(base)?.filter(chain => !toolingScope || toolingScope.includes(chain.file)) : undefined;
    const on = tooling ? toolingNamesOn(fx.git, tooling, commit, reverts.flatMap(culprit => spans.get(culprit)?.commits ?? [culprit])) : undefined;
    if (on?.unmeasured.length) return result("skip", "", [], `tooling: ${on.unmeasured.join("; ")}`);
    const named = on?.named;
    const files = named ? [...new Set(named.values())].sort() : undefined;
    // What a skip was measured under. A saved skip in this slot replays only
    // under the same contract, as `git bisect skip` keeps its skips: any
    // other contract (the line, the revert scope, the steps, the count
    // instrument or the tooling files the controller runs) is measured again.
    const contract = JSON.stringify([base, reverts, scopeKey ?? null, steps, count?.key ?? null, files ?? null]);
    const skipped = search?.probes[slot];
    if (skipped?.verdict === "skip" && skipped.run && skipped.contract === contract) return skipped;
    const owner: ProbeOwner = { slot, base, reverts, steps, ...(named ? { names: [...named] } : {}), ...(count ? { count } : {}),
      ...(scopeKey ? { scopeKey } : {}), contract };
    if (!fresh) {
      const cached = steps.map(step => step === "tooling" && files && !files.length ? { verdict: "green" as const, run: "", step }
        : state.probes.find(p => p.key === probeCacheKey(base, reverts, step, files, count?.key, scopeKey) && p.step === step));
      if (cached.every(Boolean)) {
        const failed = steps.filter((_, k) => cached[k]!.verdict === "red");
        const unrun: Record<string, string[]> = Object.assign({}, ...cached.filter(p => p!.run && SUBJECT_IDENTITY_STEPS.has(p!.step))
          .map(p => readUnmeasuredSubjects(p!.run, [p!.step])));
        return subjects({ base, reverts, steps, verdict: failed.length ? "red" : "green", failed, run: cached.find(p => p!.run)?.run ?? "",
          stepRuns: Object.fromEntries(cached.map(p => [p!.step, p!.run])),
          failures: probeFailures(owner, Object.assign({}, ...cached.filter(p => p!.run).map(p => readFailureIdentities(p!.run, [p!.step])))),
          ...(Object.keys(unrun).length ? { unmeasuredSubjects: unrun } : {}) }, cached.find(p => p!.step === "blockers")?.run ?? "");
      }
    }
    let all: string[];
    try { all = fx.gate.steps(commit).all; }
    catch (error) {
      if (error instanceof RevertExecutionError) throw error;
      return result("skip", "", [], message(error));
    }
    // A step the commit does not have is not red there: a step added red is
    // found at the commit that added it. So is a red tooling file the line
    // has under no name, which a later commit added.
    const present = steps.filter(step => (all.includes(step) || step === NATIVE_COUNTS) && !(step === "tooling" && files && !files.length));
    if (!present.length) return result("green", "", []);
    if (count) logChangedCountInputs(fx, state, base, reverts, count);
    // A probe outranks agents' work, below a landing (ranks.ts): the search
    // exists to restore verified, which records, benchmarks and every later
    // search wait on. The rank is this run's alone and ends with it.
    beforeRun(fx);
    if (part === "wide") {
      beforeWideMeasurement(fx, state);
      yieldAtProbeBoundary(fx, state);
      if (tipCheckDue(fx, state)) throw new SearchYield(`wide culprit search at ${short(state.searching!.commit)} yields at its probe boundary: main has moved past its last tip check, which comes first`);
    }
    const options = { reuseLanding: part === "core" && !fresh, rank: CULPRIT_SEARCH_RANK,
      ...(files?.length ? { tooling: files } : {}), ...(blockers?.length ? { blockers } : {}), ...countProbe };
    const m = await measureGate(fx, state, owner, fx.now().toISOString(), { commit, steps: present, label: `${part}-probe`,
      lastGreen: state[part].last_green, options }, { probePart: part });
    return subjects(finishProbe(fx, state, owner, present, options, m));
  };
  return { initialReceipt, measure };
}

/** A red or green probe as it bears on `steps` alone, each step keeping its own verdict and evidence. */
export function narrowedProbe(p: Probe, steps: readonly string[]): Probe {
  const keep = (step: string) => steps.includes(step);
  const pick = <T>(rows: Record<string, T> | undefined) => {
    const kept = rows && Object.entries(rows).filter(([step]) => keep(step));
    return kept?.length ? Object.fromEntries(kept) : undefined;
  };
  const { unmeasured: wasUnmeasured, failures, unmeasuredSubjects, greenCoverage, passed, stepRuns, reason, ...rest } = p;
  const failed = p.failed.filter(keep), unmeasured = wasUnmeasured?.filter(keep) ?? [];
  const verdict = failed.length ? "red" : unmeasured.length ? "skip" : "green";
  const measured = greenCoverage?.steps ?? p.steps.filter(step => !p.failed.includes(step) && !wasUnmeasured?.includes(step));
  const narrowed = { failures: pick(failures), unmeasuredSubjects: pick(unmeasuredSubjects), stepRuns: pick(stepRuns) };
  return { ...rest, steps: [...steps], verdict, failed,
    ...Object.fromEntries(Object.entries(narrowed).filter(([, rows]) => rows)),
    ...(failed.length && unmeasured.length ? { unmeasured } : {}),
    ...(verdict === "skip" ? { reason: `no verdict for ${unmeasured.join(", ")}` } : reason && failed.length ? { reason } : {}),
    ...(verdict === "red" && passed?.some(keep) ? { passed: passed.filter(keep) } : {}),
    ...(verdict === "green" ? { greenCoverage: { steps: measured.filter(keep), ...(greenCoverage?.tooling ? { tooling: greenCoverage.tooling } : {}) } } : {}) };
}

/** A cached probe verdict's key: a count's also binds its verified snapshot and approval policy. */
function probeCacheKey(base: string, reverts: string[], step: string, files?: readonly string[], countKey?: string, scopeKey?: string): string {
  const composition = probeKey(base, reverts) + (scopeKey ? ` scope:${scopeKey}` : "");
  return step === "tooling" && files ? `${composition} tooling:${files.join(",")}`
    : step === NATIVE_COUNTS ? `${composition} counts:${countKey}` : composition;
}

function logChangedCountInputs(fx: Effects, state: State, base: string, reverts: string[], count: NonNullable<ProbeOwner["count"]>): void {
  const prefix = `${probeKey(base, reverts)} counts:`;
  const previous = state.probes.findLast(p => p.step === NATIVE_COUNTS && p.key.startsWith(prefix));
  if (!previous || previous.key === prefix + count.key) return;
  let reasons: string[];
  try {
    const identity = JSON.parse(readFileSync(join(previous.run, COUNT_PROBE_IDENTITY), "utf8")) as CountProbeIdentity;
    reasons = changedCountInputs(identity, count.identity);
  } catch {
    reasons = ["previous count instrument identity is unavailable"];
  }
  if (reasons.length) fx.log(`native-counts at ${short(base)}: remeasuring because ${reasons.join(", ")}`);
}

function probeFailures(owner: ProbeMeasurement, failures: Probe["failures"]): Probe["failures"] {
  if (!failures?.tooling || !owner.names) return failures;
  // Restore the red run's file names before comparing failure identities.
  const redNames = new Map(owner.names.map(([red, there]) => [there, red]));
  return { ...failures, tooling: [...new Set(failures.tooling.map(file => redNames.get(file) ?? file))].sort() };
}

function finishProbe(fx: Effects, state: State, owner: ProbeOwner, present: readonly string[], options: MeasurementRequest["options"], m: Measurement, adopted = false): Probe {
  const { base, reverts, steps, slot, count, scopeKey, contract } = owner;
  const at = fx.now().toISOString();
  const runHold = m.verdict === "held" ? m.reason : undefined;
  const approvalFault = !runHold && options.countApprovals && m.steps[NATIVE_COUNTS] === "FAIL"
    ? countApprovalFault(m.run, m.commit, options.countBase) : undefined;
  for (const step of runHold ? [] : present) {
    if (step === NATIVE_COUNTS && (approvalFault || !count)) continue;
    const key = probeCacheKey(base, reverts, step, options.tooling, count?.key, scopeKey);
    // Imported observations are revalidated against the candidate's contract
    // on the next search, so they cannot become unqualified cached probes.
    const reused = m.reused?.includes(step);
    const verdict = m.steps[step] === "PASS" ? "green" : m.steps[step] === "FAIL" ? "red" : null;
    if (!verdict && !reused) continue;
    state.probes = state.probes.filter(p => !(p.key === key && p.step === step));
    if (verdict && !reused) {
      if (step === NATIVE_COUNTS && count) durableRecord(join(m.run, COUNT_PROBE_IDENTITY), count.identity, { compact: true });
      state.probes.push({ key, step, verdict, run: m.run, at });
    }
  }
  const failed = present.filter(step => m.steps[step] === "FAIL");
  const unmeasured = present.filter(step => m.steps[step] === "HELD");
  const unrun = runHold ? {} : readUnmeasuredSubjects(m.run, present.filter(step => SUBJECT_IDENTITY_STEPS.has(step) && (m.steps[step] === "PASS" || m.steps[step] === "FAIL")));
  // The steps this run itself measured PASS: the only evidence a step is green at that commit.
  const passed = runHold || m.verdict === "interrupted" ? [] : present.filter(step => m.steps[step] === "PASS" && !m.reused?.includes(step));
  const probe = { base, reverts, steps, failed, run: m.run, ...(failed.length && unmeasured.length ? { unmeasured } : {}),
    ...(Object.keys(unrun).length ? { unmeasuredSubjects: unrun } : {}) };
  const result: Probe = runHold ? { ...probe, failed: [], verdict: "held", reason: runHold }
    : approvalFault ? { ...probe, failed: [], verdict: "held", reason: approvalFault.kind === "evidence"
    ? approvalHoldReason(m.commit, approvalFault.reason) : `native-counts probe at ${short(base)}: ${approvalFault.reason}` }
    : failed.length ? { ...probe, verdict: "red", failures: probeFailures(owner, m.failures), ...(passed.length ? { passed } : {}) }
    : m.verdict === "green" ? { ...probe, verdict: "green", greenCoverage: {
      steps: present.filter(step => m.steps[step] === "PASS" && !m.reused?.includes(step)),
      ...(options.tooling ? { tooling: owner.names?.map(([file]) => file) ?? [] } : {}),
    } }
    : m.verdict === "interrupted" ? { ...probe, verdict: "skip", reason: `interrupted: ${m.reason}` }
    : { ...probe, verdict: "skip", reason: present.filter(step => m.steps[step] === "HELD").map(step => `${step}: ${m.reasons[step]}`).join("; "),
      ...(passed.length ? { passed } : {}), ...(contract ? { contract } : {}) };
  if (m.verdict === "interrupted") fx.log(`probe at ${short(base)} interrupted: ${m.reason}; logs ${m.run}`);
  else if (result.reason) fx.log(`probe at ${short(base)} held: ${result.reason}`);
  consumeMeasurement(state);
  const search = state.searching;
  // The turn lasts for one measured probe. A hold or interruption leaves
  // no conclusive receipt and the next attempt checks priority afresh.
  if (search?.part === "wide") {
    delete search.probeNext;
    const due = state.benchmarks_due;
    if (due?.wideSearch === search.commit && due.waiting === benchmarkWaitsForWideProbe(search.commit, due.until)) delete due.waiting;
  }
  const main = result.verdict === "held" && search && adopted ? fx.git.commit("refs/heads/main") : null;
  const decision = search?.decision === base;
  if (result.verdict === "held" && search && !search.request && !decision && (!main || main === (search.start ?? search.commit))) {
    const red = state[search.part].last_run;
    if (red?.commit !== search.commit || red.run !== search.run || red.verdict !== "red") throw Error("the held culprit probe has no matching red run");
    // The run's retention reference replaces the measurement reference in one save.
    recordCulpritSearch(fx, state, search, red, `held: ${result.reason}`, [result.run]);
  } else {
    // Keep an inconclusive recheck alongside the completed proof. For a held
    // historical probe during a handoff, keep its receipt for the resumed search.
    if (search) {
      const previous = search.probes[slot];
      // Older version-3 readers retain runs by enumerating this map. The run
      // key keeps the replaced receipt visible without occupying a replay slot.
      if (previous?.run && previous.run !== result.run) search.probes[`run:${previous.run}`] = previous;
      search.probes[slot] = result;
    }
    writeState(fx.layout.state, state);
  }
  return result;
}

/** How many times one run's delta is applied on main and submitted: the first time, and again after refusals. */
export const RECORDS_ATTEMPTS = 3;
/** The records unit's outcome, in the run's folder beside the recorder's log (recordJob). */
export const RECORDS_OUTCOME = "record-pending.outcome.json";
/** Beside a records run: every test262 fail row it added, record, case and what it threw. */
export const TEST262_NEW_FAILS = "test262-new-fails.tsv";
/** The records unit's own output, in the run's folder: what its command said, a crash's stack included. */
export const RECORDS_UNIT_LOG = "record-pending.unit.log";
// The recorder entry is resolved in the pinned recording tree, which can run different code from this controller.
const RECORDER_ENTRY = "tooling/records/record-pending.ts";
const RECORDS_DISPOSITION = "record-pending.disposition.json";
const RECORDS_WALL_HEADROOM_HOURS = 1;
// The retained 6h38m transaction on Dec 5 published a terminal summary and
// 301 rows despite recorder errors. Keep its duration as history rotates.
const RECORDS_WALL_REFERENCE_MS = 6 * HOUR + 38 * 60_000;
// Extending the ceiling requires a new calibration decision. A run close to
// its limit cannot extend the limit for the next run.
const RECORDS_WALL_CEILING_HOURS = 8;
/** One command inactivity window plus the same allowance for admission. */
export const RECORDS_SILENCE_MS = 2 * RECORDER_IDLE_SECONDS * 1000;

/** What a records unit's outcome says beside the recorder's exit status: what it wrote under the record roots, and elsewhere. */
export type RecordsOutcome = { files: string[]; refused: string[]; startedAt?: string };

/** Use completed transactions, including those that reported a family error.
 * A nonzero receipt alone can come from an interruption before the summary. */
export function recordsWallGuard(runs: string, inFlight: ReadonlySet<string> = new Set()): { hours: number; fallback: boolean } {
  let longest = 0;
  if (existsSync(runs)) for (const entry of readdirSync(runs, { withFileTypes: true })) {
    if (!entry.isDirectory()) continue;
    const run = join(runs, entry.name);
    if (inFlight.has(run) || existsSync(join(run, RECORDS_DISPOSITION))) continue;
    try {
      const outcome = readOutcome<RecordsOutcome>(join(run, RECORDS_OUTCOME));
      if (!outcome || outcome.refused?.length !== 0) continue;
      if (outcome.status !== 0 && (outcome.status !== 1 ||
        !/^record-pending: \d+ row\(s\) recorded, \d+ problem\(s\); nothing is committed$/m.test(tail(join(run, RECORDER_LOG))))) continue;
      const start = outcome.startedAt === undefined
        ? statSync(join(run, RECORDER_LOG), { throwIfNoEntry: false })?.birthtimeMs ?? 0 : Date.parse(outcome.startedAt);
      const duration = Date.parse(outcome.at) - start;
      if (start > 0 && duration > 0 && Number.isFinite(duration)) longest = Math.max(longest, duration);
    } catch { /* An unreadable or concurrently retired receipt supplies no duration. */ }
  }
  const measuredHours = Math.max(longest, RECORDS_WALL_REFERENCE_MS) / HOUR;
  const budgetHours = Math.ceil(measuredHours + RECORDS_WALL_HEADROOM_HOURS);
  return { hours: Math.min(RECORDS_WALL_CEILING_HOURS, budgetHours), fallback: longest === 0 };
}

/** Whether a part's records unit records them now: started, and its outcome not read yet. */
const recording = (records: RecordsRun | undefined): records is RecordsRun & { job: NonNullable<RecordsRun["job"]>; run: string } =>
  !!records?.job && !!records.run && !records.job.ended && !records.settled;

/** A receipt for an attempt we still own has not passed the expiry check. */
function recordsGuardFor(runs: string, state: State): NonNullable<Job["guard"]> {
  const inFlight = new Set(PARTS.flatMap(part => {
    const records = state[part].records;
    return recording(records) ? [records.run] : [];
  }));
  return recordsWallGuard(runs, inFlight);
}
/** Whether the full check still follows a part's records: their delta was applied on main, and nothing has settled them. */
const following = (records: RecordsRun | undefined): records is RecordsRun & { delta: string } => !!records?.delta && !records.settled;

/** A newer green can finish while the stale unit still owns the part. Ask for a
 * new green proof in that case, since its original compiler was not kept. */
function recordsRestartOwed(git: Git, part: PartState, tip: string | null): boolean {
  const { records, last_run: last } = part;
  return !!tip && records?.outcome === "stale" && !!records.restartAt && last?.commit === tip && last.verdict === "green" &&
    !!last.listed && !!(last.listed.pending || last.listed.accepted || last.listed.refresh) && git.isAncestor(records.restartAt, tip);
}

/**
 * After a part's green run that listed rows to record: the run's compiler kept
 * as a pin now, before the next core run builds over it, and the part's
 * records unit started at the run's commit (startRecords). The controller goes
 * on with the core while it records, and follows it each cycle
 * (followRecording).
 */
async function writeRecords(fx: Effects, state: State, part: Part, commit: string, run: string, listed: Listed): Promise<void> {
  const previous = state[part].records;
  if (previous?.commit === commit) return;
  if (previous?.outcome === "stale" && previous.restartAt && !fx.git.isAncestor(previous.restartAt, commit)) return;
  if (!listed.pending.length && !listed.accepted.length && !listed.refresh.length) return;
  // The gate can run for hours after the cycle first followed this landing.
  // Refresh through the same owner before deciding whether its rows still wait.
  if (following(previous)) await followRecordsLanding(fx, state, part, previous);
  // One delta of a part's rows in flight at a time: recorded again now, the
  // rows still being recorded or waiting to land would be measured twice,
  // hours each, and the two records commits would race for the same cases.
  if (recording(previous)) {
    fx.log(`records: the ${part} rows at ${short(previous.commit)} are still being recorded in ${previous.job.unit}; the ${part} run at ${short(commit)} records nothing until they are`);
    return;
  }
  if (following(previous)) {
    fx.log(`records: the ${part} rows recorded at ${short(previous.commit)} still wait for the landing check (${previous.result}); the ${part} run at ${short(commit)} records nothing until they land or are given up`);
    return;
  }
  fx.log(`records: ${listed.pending.length} pending case(s) and ${listed.accepted.length} accepted change(s)${listed.refresh.length?` and ${listed.refresh.length} native refresh request(s)`:""} listed by the ${part} run at ${short(commit)}`);
  const at = fx.now().toISOString();
  const records: RecordsRun & { run: string } = { commit, at, run, submitted: null, result: "starting its records unit", outcome: "recording" };
  state[part].records = records;
  try {
    doing(fx, state, "records", commit, () => {
      records.pin = runPin(fx.pins, commit, fx.git.subject(commit), join(fx.layout.target, "release/nts"), run, fx.pinClock);
      startRecords(fx, state, part, records);
    }, at);
  } catch (error) {
    records.settled = fx.now().toISOString();
    records.result = `failed: ${message(error)}`;
    records.outcome = "failed";
    fx.log(`records: ${records.result}`);
  } finally {
    writeState(fx.layout.state, state);
  }
}

/**
 * A part's records unit: service.ts --record in the part's records tree, at
 * the run's commit, on that tree's own code and Node, which nothing else
 * changes while it records. It records with the run's pin and leaves its log,
 * delta and outcome in the run's folder.
 */
export function recordsUnit(layout: Layout, part: Part, records: { commit: string; run: string; pin: string }, node: string, wallHours: number): UnitSpec {
  const tree = layout.records[part];
  return {
    name: recordsUnitName(part), cwd: tree, log: join(records.run, RECORDS_UNIT_LOG), properties: [`RuntimeMaxSec=${wallHours}h`],
    command: [node, join(tree, "tooling/full-check/service.ts"), `--record=${part}`, `--commit=${records.commit}`, `--run=${records.run}`,
      `--pin=${records.pin}`, `--outcome=${join(records.run, RECORDS_OUTCOME)}`],
  };
}

/**
 * The part's records unit started at the run's commit, its tree set up there
 * afresh: what an earlier start that stopped wrote is gone, its delta too. The
 * job is in the state before the unit exists (background.ts's start). A start
 * that fails is a start all the same: the next cycle finds the unit gone with
 * no outcome, and starts it once more or gives it up (followRecording).
 */
function startRecords(fx: Effects, state: State, part: Part, records: RecordsRun & { run: string }, again = false): void {
  const tree = fx.layout.records[part], save = () => writeState(fx.layout.state, state);
  // The wide probe boundary settles publication and gives ranked core its turn.
  if (state.searching?.part !== "wide") {
    const now = fx.now();
    refreshNightly(fx, state, now);
    const priority = state.benchmarks_overdue ? benchmarkStartPriority(state, now) : null;
    if (priority && !benchmarkBusy(fx, state)) startDueBenchmarks(fx, state, fx.git.commit("refs/heads/verified"), now, priority.reason);
  }
  const guard = recordsGuardFor(fx.layout.runs, state);
  let spec: UnitSpec | null = null, error: string | null = null;
  try {
    if (!records.pin) throw new Error("the records have no pin to record with");
    fx.checkout(tree, records.commit);
    rmSync(join(records.run, DELTA_FILE), { force: true });
    spec = recordsUnit(fx.layout, part, { commit: records.commit, run: records.run, pin: records.pin }, fx.node(tree), guard.hours);
  } catch (cause) { error = `its tree could not be set up: ${message(cause)}`; }
  const now = fx.now();
  if (!again || !records.job) records.job = newJob(recordsUnitName(part), join(records.run, RECORDS_OUTCOME), now);
  else if (!spec) Object.assign(records.job, { starts: records.job.starts + 1, at: now.toISOString() });
  records.job.guard = guard;
  if (spec) error = again ? startAgain(fx.units, spec, records.job, now, save) : start(fx.units, spec, records.job, save);
  records.result = error ? `${records.job.unit} did not start: ${error}` : `recording in ${records.job.unit} since ${records.job.at}${again ? ", started again" : ""}`;
  // A start that failed is still the controller's to start once more or give up.
  records.outcome = "recording";
  fx.log(`records of the ${part} rows at ${short(records.commit)}: ${records.result}; logs ${records.run}`);
  save();
}

type Recording = RecordsRun & { job: NonNullable<RecordsRun["job"]>; run: string };

/** Persist the stop decision before requesting it. Keep the records tree and pin
 * owned until systemd reports that the unit is gone. */
function holdRecording(fx: Effects, state: State, part: Part, records: Recording, seen: Seen<RecordsOutcome>, now: Date): boolean {
  const { job, run } = records;
  const previousGuard = job.guard;
  const guard = job.guard ??= recordsGuardFor(fx.layout.runs, state);
  const started = Date.parse(job.at), log = join(run, RECORDER_LOG);
  const previous = guard.progress, previousLoss = guard.lost;
  if (seen.state === "lost") guard.lost ??= { ...seen, at: +now };
  if (!guard.stopped) {
    const observed = seen.state === "ended" ? Date.parse(seen.outcome.at) : guard.lost?.at ?? +now;
    if (!Number.isFinite(observed)) {
      guard.stopped = "records outcome has no valid completion time";
    } else if (observed - started >= guard.hours * HOUR) {
      guard.stopped = `wall bound of ${guard.hours} h reached${guard.fallback ? " (fallback with no retained completed records durations)" : ""}`;
    } else if (seen.state === "running") {
      // The recorder opens this log with truncation, then only appends output.
      // An earlier attempt's log and an empty log cannot renew its deadline.
      const progress = statSync(log, { throwIfNoEntry: false });
      if (progress && progress.mtimeMs >= started && progress.size !== (previous?.bytes ?? 0)) {
        const last = previous?.at ?? started;
        guard.progress = { bytes: progress.size, at: progress.size > (previous?.bytes ?? 0) ? Math.max(last, Math.min(+now, progress.mtimeMs)) : last };
      }
      if (+now - (guard.progress?.at ?? started) >= RECORDS_SILENCE_MS) guard.stopped = `no growth in ${RECORDER_LOG} for ${RECORDS_SILENCE_MS / 60_000} min`;
    }
    if (guard.stopped || guard !== previousGuard || guard.progress !== previous || guard.lost !== previousLoss) writeState(fx.layout.state, state);
  }
  if (!guard.stopped) return false;
  if (seen.state === "running") {
    try {
      if (!fx.units.stop) throw new Error("no records unit stop capability");
      fx.units.stop(job.unit);
    } catch (error) { fx.log(`records: stop of ${job.unit} failed (${message(error)}); asked again next cycle`); }
    return true;
  }
  settleRecordsHeld(fx, state, part, records, guard.stopped, now);
  return true;
}

function settleRecordsHeld(fx: Effects, state: State, part: Part, records: Recording, reason: string, now: Date): void {
  records.settled = records.job.ended = now.toISOString();
  records.result = `${records.job.unit} held: ${reason}; see ${join(records.run, RECORDER_LOG)}`;
  records.outcome = "held";
  durableRecord(join(records.run, RECORDS_DISPOSITION), { outcome: records.outcome, at: records.settled, reason });
  task(fx, state, `- The full check's ${part} records at ${short(records.commit)} were held: ${records.result}. Their rows stay pending for the next records run.`);
  writeState(fx.layout.state, state);
}

/**
 * A part's records unit as it is now. Running, the cycle goes on beside it.
 * Ended, what it recorded is applied on the newest main and submitted
 * (recorded). Gone without an outcome, it is started once more, and then the
 * run is given up as a task, its rows pending for the next records run.
 * Returns whether it applied a delta.
 */
async function followRecording(fx: Effects, state: State, part: Part, records: Recording, monitorOnly: boolean): Promise<boolean> {
  let seen: Seen<RecordsOutcome>;
  // The job is only marked ended when this cycle is free to consume its outcome.
  try { seen = records.job.guard?.lost ?? look<RecordsOutcome>({ ...records.job }, fx.units, fx.now()); }
  catch (error) {
    fx.log(`records: whether ${records.job.unit} runs cannot be told (${message(error)}); asked again next cycle`);
    return false;
  }
  // The synchronous manager query can span the wall deadline. Judge a vanished
  // attempt at the time its absence was observed.
  const now = fx.now();
  if (holdRecording(fx, state, part, records, seen, now) || seen.state === "running" || monitorOnly) return false;
  if (seen.state === "lost") {
    if (seen.again) {
      fx.log(`records of the ${part} rows at ${short(records.commit)}: ${seen.why}; it is started once more`);
      startRecords(fx, state, part, records, true);
      return false;
    }
    records.settled = fx.now().toISOString();
    records.result = `${seen.why}, started ${records.job.starts} time(s); see ${join(records.run, RECORDS_UNIT_LOG)}`;
    records.outcome = "given-up";
    task(fx, state, `- The full check's ${part} records at ${short(records.commit)} did not finish: ${records.result}. Their rows stay pending for the next records run.`);
    writeState(fx.layout.state, state);
    return false;
  }
  records.job.ended = now.toISOString();
  const main = fx.git.run(["rev-parse", "refs/heads/main"]);
  let stale = seen.outcome.status === RECORDING_SUPERSEDED ? "recorder tooling changed on main at a family boundary" : undefined;
  if (!stale && existsSync(join(records.run, DELTA_FILE))) {
    try {
      const path = fx.recordsToolingChanged?.(fx.layout.records[part], records.commit, main);
      if (path) stale = `recorder input ${path} changed on main before the delta could be applied`;
    } catch (error) {
      settleRecordsHeld(fx, state, part, records, `could not check recorder tooling on main (${message(error)})`, now);
      return false;
    }
  }
  if (stale) {
    records.settled = records.job.ended;
    records.outcome = "stale";
    records.restartAt = main;
    records.result = `${stale}; resuming after a green run at ${short(main)} or newer; see ${join(records.run, RECORDER_LOG)}`;
    durableRecord(join(records.run, RECORDS_DISPOSITION), { outcome: records.outcome, at: records.settled, reason: stale });
    fx.log(`records of the ${part} rows at ${short(records.commit)}: ${records.result}`);
    writeState(fx.layout.state, state);
    return false;
  }
  writeState(fx.layout.state, state);
  return recorded(fx, state, part, records, seen.outcome, main);
}

/**
 * What the records unit recorded: its delta, which is applied on the newest
 * main and submitted; or nothing to apply, and why, and the task a recorder
 * that went wrong leaves. Returns whether it applied a delta.
 */
async function recorded(fx: Effects, state: State, part: Part, records: RecordsRun & { run: string }, outcome: Outcome & RecordsOutcome, main: string): Promise<boolean> {
  const { commit, run } = records;
  try {
    if (outcome.status !== 0) fx.log(`record-pending exited ${outcome.status}; see ${join(run, RECORDER_LOG)}`);
    if (outcome.refused.length) task(fx, state, `- record-pending.ts at ${short(commit)} wrote outside the records (${outcome.refused.join(", ")}); see ${run}.`);
    // What the recorder recorded is its delta; the record files it left in the tree go when the tree is set up at main.
    const delta = join(run, DELTA_FILE), parsed = existsSync(delta) ? parseDelta(readFileSync(delta, "utf8")) : null, rows = parsed ? parsed.rows.length : null;
    // A test262 case that runs now and fails is recorded, and never silently:
    // its rows are named, with their full list beside the run, for issues.
    const fails = parsed ? newTest262Fails(parsed) : [];
    if (fails.length) {
      const list = join(run, TEST262_NEW_FAILS);
      writeNewFails(fails, list);
      task(fx, state, newTest262FailsTask(fails, commit, list)!);
    }
    if (!rows) {
      records.result = rows === null && outcome.files.length ? `wrote ${outcome.files.length} record file(s) and no delta` : "recorded nothing";
      // Records with no delta can never land, and a recorder that exited non-zero went wrong, whatever it kept.
      records.outcome = (rows === null && outcome.files.length) || outcome.status !== 0 ? "failed" : "nothing";
      fx.log(`records: ${records.result}`);
      if (rows === null && outcome.files.length) task(fx, state, `- record-pending.ts at ${short(commit)} wrote records and no delta (${delta}), so none of them can land; see ${run}.`);
      else if (outcome.status !== 0) task(fx, state, `- record-pending.ts at ${short(commit)} exited ${outcome.status}; see ${run}.`);
      return false;
    }
    fx.log(`records: ${rows} row(s) recorded at ${short(commit)}, in ${delta}`);
    await applyAndSubmit(fx, state, part, Object.assign(records, { delta }), main);
    return true;
  } catch (error) {
    records.result = `failed: ${message(error)}`;
    records.outcome = "failed";
    fx.log(`records: ${records.result}`);
    return false;
  } finally {
    writeState(fx.layout.state, state);
  }
}

/** The records unit's work, as its command line gives it (parseOptions's --record). */
export type RecordJob = { part: Part; commit: string; run: string; pin: string; outcome: string };

/**
 * The records unit's work, in its own tree at the run's commit: the recorder
 * (record-pending.ts --after, recordPending) with the run's pin, and then, as
 * its last act, its outcome: the recorder's exit status and what it wrote,
 * under the record roots and elsewhere. Nothing is committed: the controller
 * applies the delta on main.
 */
export function recordJob(tree: string, job: RecordJob, recorder: Recorder, now = () => new Date()): void {
  const startedAt = now().toISOString();
  const recorded = recordAt(new Git(tree), job.commit, dir => recorder(dir, job.pin, job.run, job.part, job.commit));
  writeOutcome<RecordsOutcome>(job.outcome, { status: recorded.status, files: recorded.files, refused: recorded.refused, startedAt }, now());
}

/**
 * A part's delta applied on `main`, the newest, by main's own
 * record-pending.ts --apply in the part's records tree, and what applied
 * committed there and submitted. Each call is an attempt, whatever comes of
 * it; one that commits nothing because nothing is left to apply settles the
 * records.
 */
async function applyAndSubmit(fx: Effects, state: State, part: Part, records: RecordsRun & { delta: string }, main: string): Promise<void> {
  const attempt = (records.attempts ?? 0) + 1, run = dirname(records.delta), log = join(run, `record-pending.apply-${attempt}.log`);
  Object.assign(records, { attempts: attempt, base: main, submitted: null });
  delete records.answer;
  try {
    const dir = fx.layout.records[part], tree = new Git(dir, fx.git.env);
    const filter = part === "core" && state.withheld_records?.length
      ? filterWithheldRecords(fx.git, main, records.commit, parseDelta(readFileSync(records.delta, "utf8")), state.withheld_records)
      : undefined;
    let delta = records.delta;
    const withheld = filter?.withheld.map(row => `Withheld ${row.fixture} (${row.shard}), ${recordOwner(row)}. ${withheldRecordProof(row)}.`) ?? [];
    if (withheld.length) {
      delta = join(run, `record-pending.apply-${attempt}.delta.json`);
      durableRecord(delta, filter!.delta);
    }
    const applied = doing(fx, state, "records", records.commit, () => applyAt(tree, main, commit => fx.checkout(dir, commit), at => {
      const result = fx.applier(at, delta, log);
      if (!withheld.length) return result;
      const report = `\n${withheld.join("\n")}\n`;
      appendFileSync(log, report);
      return {...result, output: result.output + report};
    }, (output, files) => {
      const ownerFixes = filter?.eligible.flatMap(({hold, ownerFix}) => ownerFix && files.includes(hold.shard) ? [ownerFix] : []);
      return recordsMessage({ commit: records.commit, part, run, pin: records.pin, main, attempt, output, ownerFixes });
    }));
    if (applied.refused.length) task(fx, state, `- record-pending.ts --apply on main ${short(main)} wrote outside the records (${applied.refused.join(", ")}); see ${log}.`);
    const counts = appliedIn(applied.output), said = (counts ? countsText(counts) : `see ${log}`) +
      (withheld.length ? `, ${withheld.length} withheld (see ${log})` : "");
    if (applied.kind === "failed") {
      records.result = `record-pending.ts --apply exited ${applied.status} on main ${short(main)} (attempt ${attempt}); see ${log}`;
      records.outcome = "failed";
    } else if (applied.kind === "none") {
      records.settled = fx.now().toISOString();
      records.result = `nothing left to commit on main ${short(main)}: ${said}`;
      records.outcome = "nothing";
    } else {
      // Reachable until it lands: the queue holds a commit, not a branch.
      fx.git.run(["update-ref", `refs/full-check/records/${short(records.commit)}`, applied.commit]);
      const submitted = await submitTo(fx.queue, applied.commit, { first: false });
      records.submitted = submitted.submitted ? applied.commit : null;
      records.result = `${said} on main ${short(main)} (attempt ${attempt}): ${submitted.line}`;
      records.outcome = submitted.submitted ? "submitted" : "failed";
    }
    fx.log(`records of the ${part} rows at ${short(records.commit)}: ${records.result}`);
  } catch (error) {
    records.result = `failed on main ${short(main)} (attempt ${attempt}): ${message(error)}`;
    records.outcome = "failed";
    fx.log(`records: ${records.result}`);
  } finally {
    writeState(fx.layout.state, state);
  }
}

/** A commit the full check made on main and submitted -- a part's records, a night's benchmark run -- and what came of it. */
type Landing = { submitted: string | null; result: string; attempts?: number; base?: string; answer?: LandingAnswer; settled?: string; outcome?: RecordsRunOutcome | BenchOutcome };

/** How one kind of landing is followed: what names it in a line, what it is made again from, how, and the task once it is given up. */
type Follow = {
  named: (submitted: string | null) => string;
  /** The file it is made again from, kept in its run's folder. */
  source: string;
  /** What making it again on `main` does, as a line says it. */
  again: (main: string) => string;
  /** What a result says it is not, once given up ("not applied again"), and what it says when its source is gone. */
  not: string;
  gone: string;
  given: (result: string) => string;
  remake: (main: string) => Promise<void>;
  landed?: (answer: LandingAnswer) => void;
  /** Benchmark retries journal the withdrawal before replacing a held entry. */
  bench?: BenchPublication;
};

/**
 * A submitted commit as the landing check answers it. Landed or withdrawn
 * settles it. Refused, held, unknown to the queue, or never submitted, it is
 * made again on the newest main and submitted, RECORDS_ATTEMPTS times in all,
 * and then it is a task. A refusal, or an attempt that failed, waits for main
 * to move first: the same commit on the same main comes to the same end. A
 * held one, which could not be checked, and one the queue lost are taken up at
 * once; a held one is withdrawn before it is replaced, so it never lands
 * behind its replacement. Returns whether it made it again.
 */
async function followLanding(fx: Effects, state: State, landing: Landing, follow: Follow, mode: "all" | "settle-only" = "all"): Promise<boolean> {
  const bench = follow.bench, replacement = bench?.replacement;
  if (bench?.prepared) {
    if (mode === "settle-only") return false;
    await publishBenchmark(fx, state, bench);
    return true;
  }
  let answer: LandingAnswer | "waiting" | null;
  try { answer = landing.submitted ? fx.queue.answer(landing.submitted) : null; }
  catch (error) {
    if (mode === "settle-only") return false;
    throw error;
  }
  if (bench && replacement?.submitted === landing.submitted && (answer === "waiting" || answer?.state !== "landed")) {
    if (mode === "settle-only") return false;
    return resumeBenchmarkReplacement(fx, state, bench, fx.git.commit("refs/heads/main")!);
  }
  if (answer === "waiting") return false;
  if (answer?.state === "landed" || answer?.state === "withdrawn") {
    if (bench) delete bench.replacement;
    if (answer.state === "landed") follow.landed?.(answer);
    landing.answer = answer;
    landing.settled = fx.now().toISOString();
    landing.result = answer.state === "landed" ? `landed as ${short(answer.tip ?? landing.submitted!)}` : `withdrawn: ${answer.message}`;
    landing.outcome = answer.state;
    fx.log(`${follow.named(landing.submitted)}: ${landing.result}`);
    writeState(fx.layout.state, state);
    if (bench) releaseBenchmarkRef(fx, bench);
    return false;
  }
  if (mode === "settle-only") return false;
  if (answer) landing.answer = answer;
  const why = !landing.submitted ? `nothing was submitted (${landing.result})` : answer ? `${answer.state}: ${answer.message}` : "the landing queue has no record of it";
  const attempts = landing.attempts ?? 1, kept = existsSync(follow.source), main = fx.git.commit("refs/heads/main")!;
  if (attempts >= RECORDS_ATTEMPTS || !kept) {
    if (answer?.state === "held") fx.queue.withdraw(landing.submitted!);
    landing.settled = fx.now().toISOString();
    landing.result = `${why}; ${follow.not}: ${kept ? `${attempts} attempt(s) made` : follow.gone}`;
    landing.outcome = "given-up";
    task(fx, state, follow.given(landing.result));
    writeState(fx.layout.state, state);
    if (bench) releaseBenchmarkRef(fx, bench);
    return false;
  }
  if (answer?.state === "held" && bench && landing.submitted) {
    landing.outcome = "failed";
    bench.replacement = { submitted: landing.submitted, attempt: attempts + 1 };
    writeState(fx.layout.state, state);
    return resumeBenchmarkReplacement(fx, state, bench, main);
  }
  // Refused, held or lost, it is no longer in the queue: the attempt failed, and is made again.
  if (landing.outcome !== "failed") { landing.outcome = "failed"; writeState(fx.layout.state, state); }
  const atOnce = answer?.state === "held" || (landing.submitted !== null && answer === null);
  if (!atOnce && main === landing.base) return false;
  if (answer?.state === "held") fx.queue.withdraw(landing.submitted!);
  fx.log(`${follow.named(landing.submitted)}: ${why}; ${follow.again(main)}`);
  await follow.remake(main);
  return true;
}

/**
 * Each part's records unit while it records (followRecording), and each
 * part's records commit as the landing check answers it (followLanding): its
 * delta applied again on the newest main after a refusal. Returns whether it
 * applied a delta.
 */
async function followRecords(fx: Effects, state: State, monitorOnly = false): Promise<boolean> {
  let again = false;
  for (const part of PARTS) {
    const records = state[part].records;
    if (!monitorOnly && records?.outcome === "recording" && records.run && !records.job) {
      startRecords(fx, state, part, Object.assign(records, { run: records.run }));
      continue;
    }
    if (recording(records)) {
      if (await followRecording(fx, state, part, records, monitorOnly)) again = true;
      continue;
    }
    if (monitorOnly || !following(records)) continue;
    if (await followRecordsLanding(fx, state, part, records)) again = true;
  }
  return again;
}

/** One part's records landing, followed both at cycle entry and after a run. */
function followRecordsLanding(fx: Effects, state: State, part: Part, records: RecordsRun & { delta: string }): Promise<boolean> {
  return followLanding(fx, state, records, {
    named: submitted => `records ${submitted ? short(submitted) : "(none submitted)"} of the ${part} rows at ${short(records.commit)}`,
    source: records.delta,
    again: main => `their delta is applied again on main ${short(main)}`,
    not: "not applied again",
    gone: `its delta ${records.delta} is gone`,
    given: result => `- The full check's ${part} records of ${short(records.commit)} did not land: ${result}. Their rows stay pending for the next records run; see ${dirname(records.delta)}.`,
    remake: main => applyAndSubmit(fx, state, part, records, main),
    ...(part === "core" && {landed: answer => settleWithheldRecords(fx, state, records, answer)}),
  });
}

function settleWithheldRecords(fx: Effects, state: State, records: RecordsRun & {delta: string}, answer: LandingAnswer): void {
  const held = state.withheld_records, {tip, commits} = answer;
  if (!held?.length || !records.submitted || !tip || !commits?.length) return;
  try {
    const main = fx.git.commit("refs/heads/main");
    if (!main) return;
    const delta = parseDelta(readFileSync(records.delta, "utf8"));
    const landed = landedWithheldRecords(fx.git, main, records.commit, delta, held, records.submitted, tip, commits);
    if (!landed.length) return;
    state.withheld_records = held.filter(row => !landed.includes(row));
    for (const row of landed) fx.log(`records: released ${row.shard} at landing ${short(tip)}`);
  } catch (error) {
    fx.log(`records: could not settle withheld shards for ${short(tip)} (${message(error)}); their holds stand`);
  }
}

/**
 * How long an attempt that did not start waits to be asked again: the lock
 * may be another measurement's for an hour, and each attempt builds first.
 */
export const BENCH_ASK_AGAIN_MS = 10 * 60_000;
const BENCH_FALLBACK_DURATION_MS = 3 * HOUR;
// Allow an in-flight controller cycle to finish and give admission, build
// variation and publication room beyond the last measured duration.
const BENCH_DEADLINE_MARGIN_MS = 90 * 60_000;
/**
 * The benchmarks unit's guard against a runaway: a day of waiting for the
 * machine, then the session's own budget (BENCH_SESSION_BUDGET_MS) and its
 * finalization. Past it the unit is stopped, gone with no outcome.
 */
export const BENCH_HANG_GUARD = "32h";
/** The benchmarks unit's outcome, and its own output, in its run's folder (measureJob). */
export const BENCH_OUTCOME = "bench.outcome.json";
export const BENCH_UNIT_LOG = "bench.unit.log";

/**
 * The benchmarks unit: service.ts --benchmarks in the bench tree, at the
 * commit it measures, on that tree's own code and Node, with the run's own
 * copy of nts-bench. The session's memory is reserved by the scheduling
 * history of the full check's core target, where earlier sessions' peaks
 * are kept.
 */
export function benchmarksUnit(layout: Layout, measuring: { commit: string; run: string }, node: string): UnitSpec {
  const tree = layout.bench;
  return {
    name: BENCH_UNIT, cwd: tree, log: join(measuring.run, BENCH_UNIT_LOG), properties: [`RuntimeMaxSec=${BENCH_HANG_GUARD}`],
    command: [node, join(tree, "tooling/full-check/service.ts"), "--benchmarks", `--commit=${measuring.commit}`, `--run=${measuring.run}`,
      `--bench=${join(measuring.run, "nts-bench")}`, `--history=${join(layout.target, "gate-costs")}`, `--outcome=${join(measuring.run, BENCH_OUTCOME)}`],
  };
}

/**
 * The nightly slot, answered: the benchmarks are due on the newest verified
 * until the next nightly slot, unless nts-bench already measured it. A due
 * night can cross one slot while waiting for a wide probe. A slot that comes
 * while a night's run measures is answered when it ends (cycle).
 */
function refreshNightly(fx: Effects, state: State, now = fx.now()): boolean {
  if (!state.nightly) { state.nightly = now.toISOString(); writeState(fx.layout.state, state); }
  const night = dueNightly(fx.schedule, new Date(state.nightly), now);
  const due = state.benchmarks_due;
  if (due?.measuring || (!night && !due)) return false;
  if (!nightlyMayStart(fx.schedule, now)) return passNight(fx, state, now);
  const probe = state.measurement?.request.label === "wide-probe" ? state.searching : undefined;
  const verified = fx.git.commit("refs/heads/verified");
  const carry = due && verified && !benchmarkStartHold(state, now)
    && (due.wideSearch ?? (probe?.part === "wide" && benchmarkStartPriority(state, now)?.nearDeadline ? probe.commit : undefined));
  // Give the probe one slot to finish. A second rollover replaces the carried
  // night and gives the newest due night the same boundary, without a queue.
  if (due && carry && (!night || night < nextNightly(fx.schedule, new Date(due.until)))) {
    if (probe && due.wideSearch !== carry) {
      const claim = wideProbeClaim(carry, due.until);
      Object.assign(due, claim);
      fx.log(claim.waiting);
      writeState(fx.layout.state, state);
    }
    return false;
  }
  if (!night) return false;
  answerNightly(fx, state, night, verified, now, probe && carry ? carry : undefined);
  return true;
}

/** The hours a benchmark may start in are over: this night is answered as not run, and the next slot measures first thing. */
function passNight(fx: Effects, state: State, now: Date): false {
  const due = state.benchmarks_due, slot = lastNightly(fx.schedule, now), next = nextNightly(fx.schedule, slot).toISOString();
  state.nightly = now.toISOString();
  if (due) setNightResult(fx, state, { commit: fx.git.commit("refs/heads/verified") ?? "", at: state.nightly, run: "", outcome: "not-run",
    result: `not run: ${due.waiting ?? "no cycle reached them"}; the hours they may start in after ${slot.toISOString()} are over, and the slot at ${next} measures` });
  else fx.log(`benchmarks: the night of ${slot.toISOString()} is not made up in the daytime; the slot at ${next} measures`);
  state.benchmarks_overdue = true;
  writeState(fx.layout.state, state);
  return false;
}

/** Use the outcome time rather than the time the controller collected or published it. */
function benchmarkDuration(bench: BenchRun | undefined, now: Date): { milliseconds: number; source: string } {
  const fallback = (reason: string) => ({ milliseconds: BENCH_FALLBACK_DURATION_MS, source: `three-hour fallback: ${reason}` });
  if (!bench?.measured || !bench.run) return fallback("no retained measured benchmark run");
  const file = join(bench.run, BENCH_OUTCOME);
  let outcome: Outcome | null;
  try { outcome = readOutcome(file); }
  catch { return fallback(`unreadable benchmark outcome ${file}`); }
  if (!outcome) return fallback(`missing benchmark outcome ${file}`);
  const end = Date.parse(outcome.at), milliseconds = end - Date.parse(bench.at);
  if (!(milliseconds > 0) || end > now.getTime()) return fallback(`invalid build start or outcome timestamp in measured run ${file}`);
  return { milliseconds, source: `measured run at ${short(bench.commit)} (${file})` };
}

/** This changes controller start order. The unit retains full-check admission rank. */
function benchmarkStartPriority(state: State, now: Date): { nearDeadline: boolean; reason: string } | null {
  const due = state.benchmarks_due;
  if (!due || due.measuring) return null;
  const duration = benchmarkDuration(state.bench_publication ?? state.bench, now);
  const nearDeadline = Date.parse(due.until) - now.getTime() <= duration.milliseconds + BENCH_DEADLINE_MARGIN_MS;
  if (!state.benchmarks_overdue && !nearDeadline) return null;
  const why = state.benchmarks_overdue ? "the previous night has no measured record" : "remaining time is within the expected duration plus the 90 min margin";
  return { nearDeadline, reason: `${why}, deadline ${due.until}, expected duration ${(duration.milliseconds / 60_000).toFixed(1)} min (${duration.source})` };
}

const benchmarkWaitsForWideProbe = (commit: string, deadline: string) =>
  `nightly benchmarks due until ${deadline} wait for the probe boundary of the wide culprit search at ${short(commit)}`;

const wideProbeClaim = (commit: string, deadline: string) => ({
  wideSearch: commit, waiting: benchmarkWaitsForWideProbe(commit, deadline),
});

const wideSearchWaitsForBenchmark = (commit: string, deadline: string) =>
  `wide culprit search at ${short(commit)} yielded at its probe boundary and waits for nightly benchmarks due until ${deadline}; its probes are kept`;

/** A runnable deadline benchmark can take a wide search's next probe boundary. */
function wideSearchBenchmark(fx: Effects, state: State, now: Date): { verified: string; reason: string } | undefined {
  const priority = benchmarkStartPriority(state, now);
  if (!priority || (!priority.nearDeadline && !state.benchmarks_due?.wideSearch) || benchmarkStartHold(state, now) || benchmarkBusy(fx, state)) return undefined;
  const verified = fx.git.commit("refs/heads/verified");
  return verified ? { verified, reason: priority.reason } : undefined;
}

/** A core probe has its own ranked unit before the controller builds the benchmark beside it. */
async function followBenchmarksDuringProbe(fx: Effects, state: State, part: Part): Promise<void> {
  if (part === "wide") return refreshNightlyDuringWideProbe(fx, state);
  // Settle terminal publications here. Leave retries to the main schedule.
  await followBenchmarks(fx, state, "settle-only");
  refreshNightly(fx, state);
  const now = fx.now(), priority = benchmarkStartPriority(state, now);
  if (priority && !benchmarkBusy(fx, state)) {
    beforeRun(fx);
    startDueBenchmarks(fx, state, fx.git.commit("refs/heads/verified"), now, priority.reason);
  }
}

/** A publication that landed during a wide probe can free the night before rollover. */
async function refreshNightlyDuringWideProbe(fx: Effects, state: State): Promise<void> {
  await followBenchmarkPublication(fx, state, "settle-only");
  refreshNightly(fx, state);
}

function benchmarkStartHold(state: State, now: Date): string | undefined {
  const publication = state.bench_publication;
  if (publication && !publication.settled) return publication.replacement?.failed_on ? publication.result
    : `the run at ${short(publication.commit)} still waits to land (${publication.result})`;
  const due = state.benchmarks_due;
  if (due?.asked && now.getTime() - Date.parse(due.asked) < BENCH_ASK_AGAIN_MS) return due.waiting ?? "the benchmark retry is in cooldown";
  return undefined;
}

/** One night's run in flight at a time, including publication. */
function startDueBenchmarks(fx: Effects, state: State, verified: string | null, now: Date, priority?: string): "waiting" | "done" | "started" | null {
  const due = state.benchmarks_due;
  if (!due || due.measuring || !verified || state.measurement?.request.label === "wide-probe") return null;
  const waiting = benchmarkStartHold(state, now);
  if (waiting) {
    if (due.waiting !== waiting) { due.waiting = waiting; writeState(fx.layout.state, state); }
    return "waiting";
  }
  // One attempt serves both the carried night and the slot crossed while
  // waiting for its probe. A failed attempt can give the search its turn back.
  if (due.wideSearch && now >= new Date(due.until)) state.nightly = now.toISOString();
  delete due.waiting;
  if (due.wideSearch && state.searching?.commit === due.wideSearch) fx.log(wideSearchWaitsForBenchmark(due.wideSearch, due.until));
  if (priority) fx.log(`benchmarks at ${short(verified)} go first: ${priority}`);
  return startBenchmarks(fx, state, verified);
}

function answerNightly(fx: Effects, state: State, night: Date, verified: string | null, observedAt: Date, wideSearch?: string): void {
  const now = observedAt.toISOString(), left = state.benchmarks_due;
  const previousSlotEnd = nextNightly(fx.schedule, lastNightly(fx.schedule, new Date(state.nightly!)));
  if (left || (state.bench && !state.bench.measured) || night.getTime() > previousSlotEnd.getTime()) state.benchmarks_overdue = true;
  state.nightly = now;
  if (left) {
    const search = left.wideSearch ?? wideSearch;
    const waiting = search ? benchmarkWaitsForWideProbe(search, left.until) : left.waiting ?? "no cycle reached them";
    setNightResult(fx, state, { commit: verified ?? "", at: now, run: "", outcome: "not-run",
      result: `not run: ${waiting}; the nightly slot at ${night.toISOString()} replaced the night` });
  }
  if (verified && state.bench?.measured && state.bench.commit === verified) fx.log(`benchmarks: nts-bench already measured verified ${short(verified)}`);
  else {
    const until = nextNightly(fx.schedule, night).toISOString();
    // The slot and its claim on the current probe boundary survive together.
    const claim = wideSearch ? wideProbeClaim(wideSearch, until) : undefined;
    state.benchmarks_due = { since: now, until, ...claim };
    fx.log(`benchmarks due until ${until}: nts-bench measures the newest verified ${state.benchmarks_overdue ? "at the next available start (the previous night has no measured record)" : "once the core has nothing to do or the deadline requires a start"}, once the measurement lock admits it`);
    if (claim) fx.log(claim.waiting);
  }
  writeState(fx.layout.state, state);
}

/**
 * What holds the due benchmarks now, for the status (`benchmarks.due.waiting`);
 * the run that follows writes it down. Nothing holds a night's run that
 * measures: wide starts wait for that owned measurement while core continues.
 */
function holds(state: State, what: string): void {
  if (state.benchmarks_due && !state.benchmarks_due.measuring) state.benchmarks_due.waiting = what;
}

/** The night has its answer: the benchmarks are no longer due, and the status says how they ended. */
const budgetText = (budget: MeasureOutcome["budget"]) => budget ? `; session time budget exhausted; unreached: ${budget.unreached.join(", ") || "(none)"}` : "";
const benchmarkExitText = (status: number | null, oom?: boolean) =>
  `${oom ? "OOM kill, " : ""}${status === null ? "unknown nts-bench exit status" : `nts-bench exited ${status}`}`;
const benchmarkEndStatus = (bench: Partial<Pick<BenchRun, "exitStatus" | "oom" | "measured">>) =>
  bench.measured && bench.exitStatus !== undefined && (bench.exitStatus !== 0 || bench.oom)
    ? `; ${benchmarkExitText(bench.exitStatus, bench.oom)}` : "";

type NightResult = Pick<BenchRun, "commit" | "at" | "run" | "result" | "outcome"> & Partial<BenchRun>;

/** Prepare the result for a save that also carries any next slot, task or publication. */
function setNightResult(fx: Effects, state: State, bench: NightResult): void {
  state.bench = { submitted: null, measured: false, ...bench };
  delete state.benchmarks_due;
  if (bench.measured) delete state.benchmarks_overdue;
  fx.log(`benchmarks at ${bench.commit ? short(bench.commit) : "nothing verified"}: ${bench.result}${benchmarkEndStatus(bench)}${budgetText(bench.budget)}`);
}

function endNight(fx: Effects, state: State, bench: NightResult): "done" {
  setNightResult(fx, state, bench);
  writeState(fx.layout.state, state);
  return "done";
}

/** The benchmarks stay due, asked again BENCH_ASK_AGAIN_MS later, and the status says what held this attempt. */
function askLater(fx: Effects, state: State, commit: string, why: string): "waiting" {
  const due = state.benchmarks_due!;
  delete due.wideSearch;
  Object.assign(due, { waiting: why, asked: fx.now().toISOString() });
  fx.log(`benchmarks at ${short(commit)}: ${why}; still due, and asked again in ${BENCH_ASK_AGAIN_MS / 60_000} min`);
  writeState(fx.layout.state, state);
  return "waiting";
}

/**
 * nts-bench on `verified`, built by pinned.sh in the bench tree so Cargo's
 * dep-info names the session's workspace. The session keeps the build tree
 * at that commit while the core runs in its own tree. The unit runs from a
 * per-run copy of the binaries and their dep-info. `waiting` keeps the
 * benchmarks due after a held build. `done` gives the night its answer after
 * a red build or missing binaries. `started` hands the run to the unit.
 */
function startBenchmarks(fx: Effects, state: State, verified: string): "waiting" | "done" | "started" {
  const due = state.benchmarks_due!, at = fx.now().toISOString();
  const built = doing(fx, state, "benchmarks", verified, () => fx.buildBench(verified), at);
  if (built.verdict === "interrupted") return askLater(fx, state, verified, `build at verified interrupted: ${built.reason}; see ${built.run}`);
  if (built.verdict === "held") return askLater(fx, state, verified, `the build at verified was held (${built.reason ?? built.reasons.build ?? "no reason given"}); see ${built.run}`);
  if (built.verdict !== "green") return endNight(fx, state, { commit: verified, at, run: built.run, result: `not run: the build at verified is ${built.verdict}`, outcome: "not-run" });
  const run = join(fx.layout.runs, `bench-${short(verified)}-${Date.parse(at)}`);
  const release = join(fx.layout.benchTarget, "release");
  mkdirSync(run, { recursive: true });
  try {
    // Keep the nts for the launch rows beside nts-bench, with both Cargo sidecars.
    for (const binary of ["nts-bench", "nts"]) {
      const copy = join(run, binary);
      copyFileSync(join(release, binary), copy);
      chmodSync(copy, 0o755);
      copyFileSync(join(release, binary + ".d"), copy + ".d");
    }
  } catch (error) {
    return endNight(fx, state, { commit: verified, at, run, result: `not run: the build at verified left no nts-bench and nts to measure with (${message(error)})`, outcome: "not-run" });
  }
  due.measuring = { commit: verified, at, run };
  startMeasuring(fx, state, due.measuring);
  return "started";
}

/**
 * The benchmarks unit starts in the tree the build prepared. A retry clears
 * the earlier attempt's changes after followBenchmarks checks for its journal. The
 * job is in the state before the unit exists (background.ts's start). A start
 * that fails is a start all the same: the next cycle finds the unit gone with
 * no outcome, and starts it once more or gives the night up (followBenchmarks).
 */
function startMeasuring(fx: Effects, state: State, measuring: Measuring, again = false): void {
  const tree = fx.layout.bench, now = fx.now(), save = () => writeState(fx.layout.state, state);
  let spec: UnitSpec | null = null, error: string | null = null;
  try {
    if (again) fx.checkout(tree, measuring.commit);
    const head = new Git(tree, fx.git.env).run(["rev-parse", "HEAD"]);
    if (head !== measuring.commit) throw new Error(`the bench tree is at ${short(head)}, expected ${short(measuring.commit)}`);
    spec = benchmarksUnit(fx.layout, measuring, fx.node(tree));
  } catch (cause) { error = `its tree could not be set up: ${message(cause)}`; }
  if (!again || !measuring.job) measuring.job = newJob(BENCH_UNIT, join(measuring.run, BENCH_OUTCOME), now);
  else if (!spec) Object.assign(measuring.job, { starts: measuring.job.starts + 1, at: now.toISOString() });
  if (spec) error = again ? startAgain(fx.units, spec, measuring.job, now, save) : start(fx.units, spec, measuring.job, save);
  fx.log(`benchmarks at ${short(measuring.commit)}: ${error ? `${measuring.job.unit} did not start: ${error}`
    : `nts-bench measures in ${measuring.job.unit}${again ? ", started again" : ""}, once the measurement lock admits it`}; logs ${measuring.run}`);
  save();
}

/** A containing unit's departure only requests the dependent's stop. The
 * benchmark checkout remains owned until the manager also reports the
 * measurement service gone. */
function benchmarkDrainPending(fx: Effects, state: State, measuring: Measuring, containingGone: boolean): boolean {
  const due = state.benchmarks_due!, now = fx.now();
  function defer(unit: string, reason: string, expired = false, measurement?: ReturnType<typeof readMeasurementUnit>): true {
    const previous = due.nestedDrain?.unit === unit ? due.nestedDrain : undefined;
    const drain = due.nestedDrain = { ...(previous ?? { unit, since: now.toISOString() }) };
    const overdue = expired || +now - Date.parse(drain.since) >= BENCH_SESSION_STOP_MS;
    if (overdue && !drain.reported) {
      task(fx, state, `- Nightly benchmark measurement ${unit} exceeded its drain or session bound. ${reason}. Logs in ${measuring.run}.`);
      drain.reported = true;
    }
    let waiting = reason;
    if (measurement && !drain.stopRequested) {
      try {
        if (!fx.stopBenchmarkUnit) throw new Error("no benchmark measurement stop capability");
        expireMeasurementBudget(measuring.run, measurement);
        fx.stopBenchmarkUnit(unit);
        drain.stopRequested = true;
      } catch (error) { waiting += `; stop request failed (${message(error)})`; }
    }
    if (drain.stopRequested) waiting += "; stop requested after the session budget";
    if (due.waiting !== waiting) fx.log(`benchmarks at ${short(measuring.commit)}: ${waiting}`);
    if (!previous || due.waiting !== waiting || drain.reported !== previous.reported || drain.stopRequested !== previous.stopRequested) {
      due.waiting = waiting;
      writeState(fx.layout.state, state);
    }
    return true;
  }
  let measurement: ReturnType<typeof readMeasurementUnit>;
  let units: string[];
  try {
    measurement = readMeasurementUnit(measuring.run);
    units = measurement ? [measurement.unit] : [];
  }
  catch (error) { return defer(due.nestedDrain?.unit ?? "nested measurement", `cannot read the nested benchmark measurement identity (${message(error)})`); }
  for (const unit of units) {
    // Let the session supervisor's ordinary budget stop use its stop grace.
    const expired = measurement?.budgetUntil !== undefined && +now >= measurement.budgetUntil + BENCH_SESSION_STOP_MS;
    if (containingGone || expired) {
      let active: boolean;
      try { active = fx.units.running(unit); }
      catch (error) { return defer(unit, `cannot observe benchmark measurement ${unit} (${message(error)})`, expired); }
      if (active) return defer(unit, `waiting for benchmark measurement ${unit} to drain`, expired, expired ? measurement : undefined);
    }
  }
  if (due.nestedDrain) {
    if (!measurement?.budgetExpired) {
      delete due.nestedDrain;
      delete due.waiting;
      writeState(fx.layout.state, state);
    } else if (!containingGone) {
      const waiting = `benchmark measurement ${measurement.unit} drained after its budget expired; waiting for ${measuring.job!.unit} to finish`;
      if (due.waiting !== waiting) {
        due.waiting = waiting;
        writeState(fx.layout.state, state);
      }
    }
  }
  return false;
}

/**
 * The benchmarks unit as it is now, and the last run's publication. Running,
 * the cycle goes on beside it. Ended, the night has its answer (measured).
 * Gone without an outcome, it is started once more, and then the night is
 * given up as a task. A run that kept a record is followed until it lands
 * (followLanding), published again on the newest main after a refusal.
 * Returns whether it did work the cycle counts: a night answered, or a record
 * published.
 */
async function followBenchmarks(fx: Effects, state: State, publication: "all" | "settle-only" = "all"): Promise<boolean> {
  const due = state.benchmarks_due, measuring = due?.measuring;
  if (due && measuring && !measuring.job) {
    // An attempt from before the benchmarks ran in a unit of their own, which a stopped controller cut short.
    delete due.measuring;
    due.waiting = `the attempt from ${measuring.at} was cut short by a stopped controller, and is tried again`;
    fx.log(`benchmarks at ${short(measuring.commit)}: ${due.waiting}`);
    writeState(fx.layout.state, state);
    return false;
  }
  if (due && measuring?.job) {
    let seen: Seen<MeasureOutcome>;
    try { seen = look<MeasureOutcome>(measuring.job, fx.units, fx.now()); }
    catch (error) {
      fx.log(`benchmarks: whether ${measuring.job.unit} runs cannot be told (${message(error)}); asked again next cycle`);
      return false;
    }
    if (benchmarkDrainPending(fx, state, measuring, seen.state !== "running") || seen.state === "running") return false;
    const ended = seen.state === "ended"
      ? { ...seen.outcome, status: seen.outcome.payloadStatus ?? null }
      : undefined;
    const recordlessAdmission = ended?.admitted && !ended.record;
    const outcome = ended && !recordlessAdmission && (ended.budget || !readMeasurementUnit(measuring.run)?.budgetExpired)
      ? ended
      : recoverLostBenchmark(fx.layout.bench, measuring.run, ended) ?? ended;
    if (!outcome && seen.state === "lost" && seen.again && nightlyMayStart(fx.schedule, fx.now())) {
      if (state.searching?.part === "wide" && !fx.schedule.cadence.wideOff) {
        const waiting = `${seen.why}. Retry waits for the wide culprit search at ${short(state.searching.commit)}`;
        if (due.waiting !== waiting) {
          due.waiting = waiting;
          fx.log(`benchmarks at ${short(measuring.commit)}: ${waiting}`);
          writeState(fx.layout.state, state);
        }
        return false;
      }
      fx.log(`benchmarks at ${short(measuring.commit)}: ${seen.why}; it is started once more`);
      startMeasuring(fx, state, measuring, true);
      return false;
    }
    // The run's copies of nts-bench and nts serve no unit now; its logs, outcome and record stay.
    rmSync(join(measuring.run, "nts-bench"), { force: true });
    rmSync(join(measuring.run, "nts"), { force: true });
    for (const binary of ["nts-bench", "nts"]) rmSync(join(measuring.run, `${binary}.d`), { force: true });
    if (!outcome && seen.state === "lost") {
      setNightResult(fx, state, { commit: measuring.commit, at: measuring.at, run: measuring.run, outcome: "interrupted",
        result: `${seen.why}, started ${measuring.job.starts} time(s); see ${join(measuring.run, BENCH_UNIT_LOG)}` });
      task(fx, state, `- The nightly benchmarks at ${short(measuring.commit)} did not finish: ${state.bench!.result}. The next nightly slot measures again.`);
      writeState(fx.layout.state, state);
      return true;
    }
    return measured(fx, state, measuring, outcome!);
  }
  return followBenchmarkPublication(fx, state, publication);
}

async function followBenchmarkPublication(fx: Effects, state: State, mode: "all" | "settle-only"): Promise<boolean> {
  const bench = state.bench_publication;
  if (!bench || bench.settled) return false;
  return followLanding(fx, state, bench, {
    bench,
    named: submitted => `benchmark run ${submitted ? short(submitted) : "(none submitted)"} at ${short(bench.commit)}`,
    source: bench.record,
    again: main => `its record is published again on main ${short(main)}`,
    not: "not published again",
    gone: `its record ${bench.record} is gone`,
    given: result => benchmarkPublicationTask(bench, result),
    remake: main => publishBenchmark(fx, state, bench, main),
  }, mode);
}

/**
 * One night at `commit`, by hand, while the controller is stopped
 * (`--nightly <commit>`): the controller's own steps, each kept in its state,
 * so a controller that starts after this command stops carries on from there.
 * A night left over is answered and published first. False when `commit` kept
 * no record. Asked for by hand, it measures at any hour.
 */
export async function nightlyAt(controller: Effects, commit: string, wait: () => Promise<void>): Promise<boolean> {
  const { nightlyStartMs: _, ...cadence } = controller.schedule.cadence;
  const fx: Effects = { ...controller, schedule: { ...controller.schedule, cadence } };
  const settle = async (): Promise<State> => {
    for (;;) {
      const state = readState(fx.layout.state);
      await followBenchmarks(fx, state);
      if (!state.benchmarks_due?.measuring && (!state.bench_publication || state.bench_publication.settled)) return state;
      await wait();
    }
  };
  const state = await settle(), now = fx.now();
  state.benchmarks_due = { since: now.toISOString(), until: nextNightly(fx.schedule, now).toISOString() };
  if (startBenchmarks(fx, state, commit) !== "started") return false;
  const { run } = state.benchmarks_due.measuring!;
  const { bench } = await settle();
  return bench?.run === run && bench.measured;
}

/** Replay the withdrawal before rendering the reserved attempt on main. */
async function resumeBenchmarkReplacement(fx: Effects, state: State, bench: BenchPublication, main: string): Promise<boolean> {
  const replacement = bench.replacement!;
  if (replacement.failed_on === main) return false;
  const withdrawn = fx.queue.withdraw(replacement.submitted, { once: true });
  if (withdrawn === "requested" || withdrawn === "too-late") return false;
  fx.log(`benchmark run ${short(replacement.submitted)} at ${short(bench.commit)}: its held record is published again on main ${short(main)}`);
  await publishBenchmark(fx, state, bench, main);
  return true;
}

/**
 * The night's answer from its unit's outcome. Not admitted, it started
 * nothing: its logs stay, and the benchmarks stay due, asked again later.
 * A run that kept no record ends the night as a task. One that kept a record
 * is measured, and its record is published on the newest main and submitted.
 */
async function measured(fx: Effects, state: State, measuring: Measuring, outcome: BenchmarkResult): Promise<boolean> {
  const { commit, at, run } = measuring;
  const budget = budgetText(outcome.budget);
  const end = benchmarkExitText(outcome.status, outcome.oom);
  const observation = { exitStatus: outcome.status, ...(outcome.oom ? { oom: true } : {}) };
  if (!outcome.admitted) {
    const why = `not admitted: ${outcome.reason ?? "no reason given"}; see ${run}`;
    if (outcome.budget) {
      endNight(fx, state, { commit, at, run, ...observation, result: why, outcome: "not-run", budget: outcome.budget });
      return true;
    }
    delete state.benchmarks_due!.measuring;
    askLater(fx, state, commit, why);
    return false;
  }
  if (!outcome.record) {
    setNightResult(fx, state, { commit, at, run, ...observation, result: `${end}: ${outcome.none}`, outcome: "no-record", budget: outcome.budget });
    task(fx, state, `- The nightly benchmark run at ${short(commit)} kept no run record (${end}: ${outcome.none}${budget}); see ${run}.`);
    writeState(fx.layout.state, state);
    return true;
  }
  const night: BenchRun = { commit, at, run, ...observation, outcome: "record", measured: true, submitted: null, budget: outcome.budget,
    result: `run record ${basename(outcome.record, ".json")}, to publish on the newest main` };
  const publication = state.bench_publication = { ...night, record: outcome.record };
  endNight(fx, state, night);
  await publishBenchmark(fx, state, publication);
  return true;
}

/** Render and durably retain the next attempt's queue identity. */
function prepareBenchmark(fx: Effects, state: State, bench: BenchPublication, main: string): BenchPublication["prepared"] {
  const replacement = bench.replacement?.submitted === bench.submitted ? bench.replacement : undefined;
  const attempt = replacement?.attempt ?? (bench.attempts ?? 0) + 1, log = join(bench.run, `publish-${attempt}.log`);
  const dir = fx.layout.bench, tree = new Git(dir, fx.git.env);
  let published: ReturnType<typeof publishAt>;
  try {
    published = doing(fx, state, "benchmarks", bench.commit, () => publishAt(tree, main, revision => fx.checkout(dir, revision), at => fx.publisher(at, bench.record, log)));
  } catch (error) {
    finishBenchmarkAttempt(fx, state, bench, main, attempt, "failed", `failed on main ${short(main)} (attempt ${attempt}): ${message(error)}`, null);
    return undefined;
  }
  if (published.kind === "failed") {
    finishBenchmarkAttempt(fx, state, bench, main, attempt, "failed", `run-record.ts publish ${published.why} on main ${short(main)} (attempt ${attempt}); see ${log}`, null);
    return undefined;
  }
  if (published.kind === "none") {
    finishBenchmarkAttempt(fx, state, bench, main, attempt, "nothing",
      `nothing left to publish on main ${short(main)}: main has its record and page already`, null);
    return undefined;
  }
  let commit: string;
  try {
    // Distinguish attempts even when the renderer produces the same tree on the same base.
    commit = tree.run(["commit-tree", `${published.commit}^{tree}`, "-p", main, "-F", "-"],
      `${tree.run(["log", "-1", "--format=%B", published.commit])}\n\nBenchmark-Publication-Attempt: ${attempt}\n`);
    fx.git.run(["update-ref", benchmarkRef(bench), commit]);
  } catch (error) {
    finishBenchmarkAttempt(fx, state, bench, main, attempt, "failed", `failed on main ${short(main)} (attempt ${attempt}): ${message(error)}`, null);
    return undefined;
  }
  const prepared = bench.prepared = { commit, base: main, attempt };
  writeState(fx.layout.state, state);
  return prepared;
}

/** Submit or recover any attempt through the same queue path, which also wakes the landing service. */
async function publishBenchmark(fx: Effects, state: State, bench: BenchPublication, main?: string): Promise<void> {
  const prepared = bench.prepared ?? prepareBenchmark(fx, state, bench, main ?? fx.git.commit("refs/heads/main")!);
  if (!prepared) return;
  const { commit, base, attempt } = prepared;
  const options = { first: false, once: true };
  let submission = await submitTo(fx.queue, commit, options);
  // A failure can arrive after enqueue. Recheck once through the same queue transaction and service startup.
  if (!submission.submitted) submission = await submitTo(fx.queue, commit, options);

  if (bench.coverage === undefined || !bench.slower) {
    let verdict: ReturnType<typeof benchmarkVerdict> | undefined, unreadable: string | undefined;
    try { verdict = benchmarkVerdict(fx.git, commit, bench.record); }
    catch (error) { unreadable = message(error); }
    if (bench.coverage === undefined) {
      bench.coverage = verdict?.coverage ?? null;
      if (!bench.coverage || Object.values(bench.coverage).some(c => c.verdict !== "green"))
        task(fx, state, `- RED benchmark own-best coverage at ${short(bench.commit)}: ${bench.coverage ? coverageText(bench.coverage) : `unavailable (unreadable run record: ${unreadable})`}; minimum 80%; regression checks lack history (${bench.record}).`);
    }
    if (!bench.slower && verdict) {
      bench.slower = verdict.slower;
      if (bench.slower.length) task(fx, state, `- ${bench.slower.length} benchmark row(s) slower than their own best in the nightly run at ${short(bench.commit)}: ${bench.slower.join(", ")} (${bench.record}); measure each before calling it a regression.`);
    }
  }
  finishBenchmarkAttempt(fx, state, bench, base, attempt, submission.submitted ? "submitted" : "failed",
    `run record ${basename(bench.record, ".json")} published on main ${short(base)} (attempt ${attempt}): ${submission.line}`, submission.submitted ? commit : null);
}

const benchmarkRef = (bench: BenchPublication) => `refs/full-check/benchmarks/${short(bench.commit)}`;

function releaseBenchmarkRef(fx: Effects, bench: BenchPublication): void {
  const ref = benchmarkRef(bench), commit = fx.git.commit(ref);
  if (commit) fx.git.run(["update-ref", "-d", ref, commit]);
}

function benchmarkPublicationTask(bench: BenchPublication, result: string): string {
  return `- The nightly benchmark run at ${short(bench.commit)} did not land: ${result}. Its record ${bench.record} is kept with its run's logs; publish it on main with tooling/bench/run-record.ts publish.`;
}

function finishBenchmarkAttempt(fx: Effects, state: State, bench: BenchPublication, base: string, attempt: number,
  outcome: "submitted" | "failed" | "nothing", result: string, submitted: string | null): void {
  const replacement = bench.replacement?.submitted === bench.submitted ? bench.replacement : undefined;
  Object.assign(bench, { attempts: attempt, base, outcome, result });
  delete bench.prepared;
  if (replacement && outcome === "failed" && attempt < RECORDS_ATTEMPTS) {
    bench.replacement = { submitted: replacement.submitted, attempt: attempt + 1, failed_on: base };
    bench.result += `. Waiting for main to move before retrying attempt ${attempt + 1}`;
  } else {
    bench.submitted = submitted;
    delete bench.answer;
    delete bench.replacement;
    if (outcome === "nothing" || (replacement && outcome === "failed")) bench.settled = fx.now().toISOString();
    if (replacement && outcome === "failed") {
      bench.outcome = "given-up";
      bench.result += `; not published again: ${attempt} attempt(s) made`;
      task(fx, state, benchmarkPublicationTask(bench, bench.result));
    }
  }
  fx.log(`benchmarks at ${short(bench.commit)}: ${bench.result}`);
  writeState(fx.layout.state, state);
  if (bench.settled) releaseBenchmarkRef(fx, bench);
}

export type CountEffects = {
  /** The machine counted (count.ts). */
  count: () => CountResult;
  /** Stop the slices the count found stoppable (count.ts's stopSlices), by name, a line each. */
  stopSlices: (stoppable: readonly Stoppable[]) => string[];
  /** The count's own file (the layout's `count`). */
  file: string;
  now: () => Date;
  log: (line: string) => void;
};

/** The maintenance count: it stops the empty slices it found, and counts again if it stopped any. */
export function countOnce(fx: CountEffects): { record: CountRecord; completed: boolean } {
  let result: CountResult;
  let completed = false;
  try {
    result = fx.count();
    if (result.stoppable.length) {
      for (const line of fx.stopSlices(result.stoppable)) fx.log(line);
      result = fx.count();
    }
    completed = true;
  }
  catch (error) { result = { verdict: "INSTRUMENT", red: [], notes: [`not counted: ${message(error)}`], stoppable: [] }; }
  const counted = { at: fx.now().toISOString(), verdict: result.verdict, lines: [...result.red, ...result.notes] };
  for (const line of countLines(result)) fx.log(line);
  writeCount(fx.file, counted);
  return { record: counted, completed };
}

/** Compatibility for the installed unit until its unit files are refreshed. */
export async function runHourlyCount(fx: CountEffects, upkeep: () => void | Promise<void>,
  admit: () => Promise<Pick<JobAdmission, "release" | "closed">>): Promise<CountRecord> {
  try {
    await upkeep();
    fx.log("upkeep: PASS");
  } catch (error) {
    fx.log(`upkeep: INSTRUMENT -- ${message(error)}`);
  }
  try {
    const job = await admit();
    try { return countOnce(fx).record; }
    finally { try { job.release(); } finally { await job.closed; } }
  } catch (error) {
    fx.log(`count: INSTRUMENT -- ${message(error)}`);
    throw error;
  }
}


/**
 * The refs that keep a submitted revert or records commit reachable go once
 * main holds it -- the landing check rebases a commit, so it is found by its
 * subject after its parent -- or after a week, when the queue let it go.
 */
function dropLandedRefs(fx: Effects, main: string, now: number, retained: ReadonlySet<string>): void {
  const refs = fx.git.run(["for-each-ref", "--format=%(refname) %(objectname) %(committerdate:unix)", "refs/full-check/"]).split("\n").filter(Boolean);
  for (const line of refs) {
    const [ref, sha, when] = line.split(" ") as [string, string, string];
    if (retained.has(ref)) continue;
    const parent = fx.git.commit(`${sha}^`);
    const landed = !!parent && fx.git.isAncestor(parent, main)
      && fx.git.run(["log", "--first-parent", "--format=%s", `${parent}..${main}`]).split("\n").includes(fx.git.subject(sha));
    const stale = now - Number(when) * 1000 > 7 * DAY;
    if (!landed && !stale) continue;
    fx.git.run(["update-ref", "-d", ref, sha]);
    fx.log(`${ref} ${landed ? "landed" : "did not land in a week"}; its ref is gone`);
  }
}

function revertedCulpritLine({ culprit, revert }: NonNullable<PartState["last_reverted"]>): string {
  return `${short(culprit)} reverted by ${short(revert)}`;
}

function dropCulpritRef(git: Git, culprit: string, commit?: string): void {
  const ref = culpritRef(culprit);
  if (commit && git.commit(ref) === commit) git.run(["update-ref", "-d", ref, commit]);
}

function clearLandedCulprit(fx: Effects, state: State, culprit: Culprit, main: string, answer: ReturnType<LandingQueue["answer"]>,
  onLine = culpritOnMain(fx.git, culprit.commit, main)): boolean {
  const receipt = answer && answer !== "waiting" && answer.state === "landed" ? answer : null;
  const journal = state.culpritAction?.culprit === culprit.commit ? state.culpritAction : undefined;
  const submitted = culprit.revertCommit ?? journal?.queue?.commit ??
    (culprit.revert && !isLandingEntryId(culprit.revert) ? culprit.revert : undefined);
  const already = receipt?.commits?.length === 0;
  const revert = already ? undefined : landedCulpritRevert(fx.git, culprit.commit, main, submitted, onLine, receipt?.commits ?? []);
  if (!revert && !receipt) return false;
  const decision = revert ? { culprit: culprit.commit, revert } : undefined;
  if (decision) state[culprit.part].last_reverted = decision;
  state.culprits = state.culprits.filter(c => c !== culprit);
  if (journal) delete state.culpritAction;
  writeState(fx.layout.state, state);
  dropCulpritRef(fx.git, culprit.commit, submitted);
  fx.log(decision ? revertedCulpritLine(decision) : `${short(culprit.commit)} ${already ? "already fixed on main, no revert commit" : "landed without an identified revert commit"}`);
  return true;
}

/** Keep a non-pending culprit until a v3-compatible withdrawal finishes. */
async function clearCulprit(fx: Effects, state: State, culprit: Culprit, at: string, reason: string): Promise<void> {
  const { revert, revertCommit } = culprit;
  if (!revert || !revertCommit) {
    state.culprits = state.culprits.filter(c => c !== culprit);
    writeState(fx.layout.state, state);
    fx.log(reason);
    return;
  }
  Object.assign(culprit, { cleared: true, steps: [], revert: null, found_on: at, reason });
  delete culprit.reservation;
  state.culpritAction = { culprit: culprit.commit, queue: { kind: "withdraw", revert, commit: revertCommit },
    notice: { issues: [], comment: reason, task: "", needsTask: false } };
  writeState(fx.layout.state, state);
  await settleCulpritAction(fx, state);
}

/** Use the wide run's explicit PASS rows and the projects interop observed passing. */
function completedWide(run: RunRecord): WidePassEvidence {
  const { commit } = run;
  const evidence: WidePassEvidence = { commit, run: run.run, coverage: {} };
  try {
    const summary = JSON.parse(readFileSync(join(run.run, "summary.json"), "utf8")) as {
      steps?: { name: string; verdict: string; origin?: unknown; coverage?: string }[];
    };
    const explicit = (summary.steps ?? []).filter(row => row?.verdict === "PASS" && row.origin === undefined &&
      (row.coverage === undefined || row.coverage === "full")).map(row => row.name);
    const measured = readSummary(run.run, commit, explicit);
    if (!measured.reason) {
      for (const step of explicit) if (measured.steps[step] === "PASS" && step !== "interop") evidence.coverage[step] = null;
      if (explicit.includes("interop") && measured.steps.interop === "PASS") {
        const log = stripVTControlCharacters(readFileSync(join(run.run, "interop.log"), "utf8"));
        const skipped = new Set(interopUnmeasuredSubjects(log));
        const projects = [...log.matchAll(/^  (\S+) +ok\r?$/gm)]
          .map(row => JSON.stringify(["failed", row[1]]));
        const passed = [...new Set(projects)].filter(row => !skipped.has(row));
        if (passed.length) evidence.coverage.interop = passed;
        const counts = [...log.matchAll(/^  ([1-9][0-9]*) built and ran, 0 skipped\r?$/gm)];
        if (counts.length === 1 && Number(counts[0]![1]) === passed.length && passed.length === projects.length && !skipped.size) {
          evidence.full_interop = true;
        }
      }
    }
  } catch { /* Missing or unreadable evidence cannot clear a step. */ }
  return evidence;
}

/** Old state can supply evidence from its last run until a hold replaces it. */
function rememberCompletedWide(state: State): State["wide"]["last_completed"] {
  const wide = state.wide, run = wide.last_run;
  if (run && run.verdict !== "held" && (wide.last_completed?.run !== run.run || wide.last_completed.commit !== run.commit)) {
    wide.last_completed = completedWide(run);
  }
  return wide.last_completed;
}

/** Keep the newest proof for each covered step or named subject on this line. */
function rememberWideBoundary(fx: Effects, state: State, { commit, run, coverage }: GreenBoundary): void {
  const boundaries = state.wide.green_boundaries ?? [];
  for (const boundary of boundaries) {
    if (!fx.git.isAncestor(boundary.commit, commit)) continue;
    for (const [step, subjects] of Object.entries(coverage)) {
      if (subjects === null) { delete boundary.coverage[step]; continue; }
      const prior = boundary.coverage[step];
      if (!prior) continue;
      const remaining = prior.filter(row => !subjects.includes(row));
      if (remaining.length) boundary.coverage[step] = remaining;
      else delete boundary.coverage[step];
    }
  }
  state.wide.green_boundaries = [...boundaries.filter(boundary => Object.keys(boundary.coverage).length), { commit, run, coverage: { ...coverage } }];
}

/** Returns true when every step has recovered and the culprit was cleared. */
async function recoverWideCulprit(fx: Effects, state: State, culprit: Culprit, run: WidePassEvidence): Promise<boolean> {
  if (!fx.git.isAncestor(culprit.commit, run.commit)) return false;
  const coverage: GreenBoundary["coverage"] = {}, remaining: string[] = [];
  const failuresByStep = culprit.failures;
  for (const step of culprit.steps) {
    const passed = run.coverage[step];
    if (passed === undefined) { remaining.push(step); continue; }
    const failures = failuresByStep?.[step];
    // A red without a project identity requires proof from the entire interop step.
    if (passed === null || (step === "interop" && run.full_interop && !failures?.length)) coverage[step] = null;
    else {
      if (!failuresByStep || !failures?.length) { remaining.push(step); continue; }
      const recovered = failures.filter(row => passed.includes(row));
      if (!recovered.length) { remaining.push(step); continue; }
      coverage[step] = recovered;
      const unmeasured = failures.filter(row => !passed.includes(row));
      if (unmeasured.length) {
        remaining.push(step);
        failuresByStep[step] = unmeasured;
        continue;
      }
    }
    if (failuresByStep) delete failuresByStep[step];
  }
  if (!Object.keys(coverage).length) return false;
  const evidence = `the wide run at ${short(run.commit)} (${run.run})`;
  const searchCoverage = run.full_interop && coverage.interop ? { ...coverage, interop: null } : coverage;
  rememberWideBoundary(fx, state, { ...run, coverage: searchCoverage });
  if (remaining.length) {
    culprit.steps = remaining;
    writeState(fx.layout.state, state);
  } else {
    if (state.heldCulpritAction?.culprit === culprit.commit) delete state.heldCulpritAction;
    await clearCulprit(fx, state, culprit, run.commit, `${short(culprit.commit)} cleared: all its remaining steps passed in ${evidence}`);
  }
  for (const [step, subjects] of Object.entries(coverage)) {
    const passed = subjects ? `${step} on ${subjects.join(", ")}` : step;
    fx.log(`${short(culprit.commit)} no longer awaits ${passed}: it passed in ${evidence}`);
  }
  return remaining.length === 0;
}

async function clearCulprits(fx: Effects, state: State, part: Part, green: string): Promise<void> {
  for (const culprit of state.culprits) {
    if (culprit.part !== part || !fx.git.isAncestor(culprit.commit, green)) continue;
    // Standing wide culprits recover at result intake and legacy ones at stand-down.
    if (part === "wide" && (!culprit.revert || !culprit.revertCommit)) continue;
    const answer = culprit.revert ? fx.queue.answer(culprit.revert, { wake: false }) : null;
    const main = fx.git.commit("refs/heads/main");
    if (!main || clearLandedCulprit(fx, state, culprit, main, answer) || (culprit.cleared && culprit.revert)) continue;
    if (part === "wide") {
      const completed = state.wide.last_completed;
      if (completed) await recoverWideCulprit(fx, state, culprit, completed);
    } else await clearCulprit(fx, state, culprit, green, `${short(culprit.commit)} is no culprit: ${part} was green after it at ${short(green)}`);
  }
}

/** Retain the probe cache, drop landed refs and push verified. The hourly cleanup owns the run folders. */
function housekeeping(fx: Effects, state: State): void {
  const now = fx.now().getTime();
  if(!state.searching && !PARTS.some(part=>heldCulpritSearch(state[part].last_run))){
    state.probes = state.probes.filter(p => now - Date.parse(p.at) <= 7 * DAY);
  }
  const main = fx.git.commit("refs/heads/main");
  const bench = state.bench_publication;
  if (bench?.settled) releaseBenchmarkRef(fx, bench);
  if (main) {
    const retained = new Set(state.culprits.filter(c => c.revert).map(c => culpritRef(c.commit)));
    if (bench && !bench.settled) retained.add(benchmarkRef(bench));
    dropLandedRefs(fx, main, now, retained);
  }
  pushVerified(fx, state);
  writeState(fx.layout.state, state);
}

// ---------------------------------------------------------------------------
// The production effects, the loop and the command line.
// ---------------------------------------------------------------------------
const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");

function stamp(line: string): void {
  process.stdout.write(`${new Date().toISOString()} ${line}\n`);
}

/** The last `bytes` of a file, without reading the rest. */
function tail(file: string, bytes = 1 << 16): string {
  const fd = openSync(file, "r");
  try {
    const size = fstatSync(fd).size, length = Math.min(size, bytes), buffer = Buffer.alloc(length);
    readSync(fd, buffer, 0, length, size - length);
    return buffer.toString("utf8");
  } finally { closeSync(fd); }
}

/**
 * The recorder's log in a run's folder. Not `records.log`: that is the core
 * run's own `records` step's log, which the recorder would overwrite.
 */
export const RECORDER_LOG = "record-pending.log";

/**
 * record-pending.ts in the tree at the run's commit, with the run's pin, in the
 * gate's canonical environment, as every step of the full check runs: the
 * recorders prepare and run oracles, which need its dependency capability
 * (NTS_ORACLE_DEPENDENCIES) and a temporary folder the run owns. Outside it the
 * outcomes recorder refused at 7cb136996c17 ("capability ... is missing").
 * Its output goes to the run's RECORDER_LOG as it comes. It used to be captured
 * whole and written after: at 2df45c6ebdb5 the recorders printed 1.7 million
 * lines, past the 256 MiB buffer, and spawnSync killed record-pending (ENOBUFS)
 * before its later kinds ran. The result's output is the log's tail.
 */
export function recordPending(tree: string, pin: string, run: string, part: Part, commit: string, options: { nodeInstallations?: string; env?: NodeJS.ProcessEnv;owned?:Record<string,string> } = {}) {
  const script = join(tree, RECORDER_ENTRY);
  if (!existsSync(script)) return { status: 2, output: `no tooling/records/record-pending.ts at this commit` };
  const log = join(run, RECORDER_LOG);
  const selected = nodeToolchain(nodePin(tree), launcherEnvironment(options.env ?? process.env), options.nodeInstallations);
  const out = openSync(log, "w");
  let r: ReturnType<typeof spawnSync>;
  try {
    r = candidateCommand(selected.node, {
      // Its jobs reserve their memory in the machine's ledger at the full
      // check's priority, below a landing check's and an agent's.
      tree, run: join(run, 'records'), owned: { ...options.owned,NTS_BIN: pin, NTS_CHECKERS: '1', NTS_MEMORY_PRIORITY: 'full-check', [ACCEPTED_BASE]: commit, [RECORDS_CHECKPOINT_ENV]: '1' },
      command: [selected.node, script, "--after", part, run], discardTemporary: true,
    }, selected.env, { output: out });
  } finally { closeSync(out); }
  if (r.error) appendFileSync(log, `\n${r.error.message}\n`);
  return { status: r.status ?? 1, output: tail(log) };
}

const changed = (git: Git, base: string, tip: string) => git.output(["diff", "--name-only", "--no-renames", "-z", base, tip]).split("\0").filter(Boolean);

/** What a change to `paths` can affect, by the landing's table (change-steps.ts). */
export function pathsReach(paths: readonly string[], tree: Tree): NonNullable<Reach> {
  const { reach, tooling } = changeSteps(paths, tree), none = tooling?.length === 0;
  const reached = reach.filter(step => step !== "tooling" || !none).sort();
  return { reached, catalogue: STEPS.map(step => step.name), ...(reached.includes("tooling") ? { tooling } : {}) };
}

/** The tooling test files a range reaches: none when it reaches no `tooling`, "all" when it is the whole suite. */
export function rangeToolingReach(git: Git, base: string, tip: string): string[] | "all" {
  const reach = pathsReach(changed(git, base, tip), readTree(git.cwd, tip));
  return !reach.reached.includes("tooling") ? [] : reach.tooling ?? "all";
}

/** Whether a range can affect any of `steps`, which governs a probe's reuse; a range that is not forward can. */
export function rangeReaches(git: Git, base: string, tip: string, steps: string[]): boolean {
  if (!git.isAncestor(base, tip)) return true;
  return reachesAny(pathsReach(changed(git, base, tip), readTree(git.cwd, tip)), steps);
}

/** Each commit's own reach over a range, with the imports of the range's tip. */
export function rangeReachEach(git: Git, tip: string, commits: string[]): Reach[] {
  const tree = readTree(git.cwd, tip);
  return commits.map(commit => {
    const parent = git.firstParent(commit);
    return parent ? pathsReach(changed(git, parent, commit), tree) : null;
  });
}

/** Both gate checkouts own their targets. The benchmark build uses the session's checkout.
 * Each supervisor reclaims with `diskReclaim` while its candidate waits for disk (measure.ts's pinnedGate). */
export function controllerGates(layout: Layout, controller: string, log: Effects["log"], diskReclaim: string | null,
  create: typeof pinnedGate = pinnedGate): Pick<Effects, "gate" | "buildBench"> {
  const gate = create(layout, controller, log, { diskReclaim });
  const bench = create({ ...layout, tree: layout.bench, target: layout.benchTarget }, controller, log, { diskReclaim });
  return { gate, buildBench: commit => bench.run(commit, ["build"], "bench-build") };
}

function production(options: { schedule: Schedule }, code: string, handoff: AbortSignal): Effects {
  const layout = defaultLayout();
  mkdirSync(layout.runs, { recursive: true });
  const git = new Git(ROOT);
  let measurementCode: string | undefined;
  return {
    layout, git,
    ...controllerGates(layout, ROOT, stamp, MACHINE_DISK_RECLAIM),
    queue: landingQueue(),
    landedTimes,
    landedSpan: readLandedSpan,
    memoryWaiter: () => wideMemoryWaiter(readLine(lineDir(), alive)),
    restartTarget: () => handoff.aborted ? String(handoff.reason) : null,
    reaches: (base, tip, steps) => rangeReaches(git, base, tip, steps),
    reachEach: (_base, tip, commits) => rangeReachEach(git, tip, commits),
    toolingReach: (base, tip) => rangeToolingReach(git, base, tip),
    // The measurement worker gets its own rank. All units exclude the measurement pair.
    units: systemdUnits(rank => lowPriority(gateCpus(inheritedCpus()), rank)),
    stopBenchmarkUnit: stopBenchmarkMeasurement,
    measurement: {
      unit: MEASUREMENT_UNIT,
      code: () => code,
      source: commit => {
        const tree = layout.measurementCode;
        if (commit !== measurementCode) {
          prepareMeasurementCode(sharedCheckout(ROOT), tree, commit);
          measurementCode = commit;
        }
        return tree;
      },
      wait: () => waitForControllerCycle(5_000, undefined, handoff),
      // The production controller names the machine's pool: main's code reclaims there while a candidate waits for disk.
      diskReclaim: MACHINE_DISK_RECLAIM,
    },
    node: tree => nodeToolchain(nodePin(tree), launcherEnvironment(process.env)).node,
    checkout: (tree, commit) => prepareTree(sharedCheckout(ROOT), tree, commit),
    applier: (tree, delta, log) => applyRecords(tree, delta, log),
    recordsToolingChanged: (tree, measured, main) => pinnedModuleChanges(new Git(tree, git.env), measured, RECORDER_ENTRY)(main)?.path,
    publisher: (tree, record, log) => publishRecord(tree, record, log),
    pins: process.env.NTS_PINS ?? join(homedir(), ".cache/nts-pins"),
    push: commit => {
      const r = git.try(["push", "--quiet", "origin", `${commit}:refs/heads/verified`]);
      return r.status === 0 ? { ok: true, line: `pushed verified ${short(commit)} to origin` } : { ok: false, line: `could not push verified ${short(commit)}: ${r.stderr.trim()}; trying again next cycle` };
    },
    issue: (n, comment) => reopenIssue(ghIn(ROOT), n, comment),
    now: () => new Date(),
    log: stamp,
    schedule: options.schedule,
  };
}

/** The full report and the observations it reads. */
function countEffects(layout: Layout): CountEffects {
  return {
    count: () => countMachine(gather(ROOT)),
    stopSlices: stoppable => stopCountedSlices(stoppable),
    file: layout.count,
    now: () => new Date(),
    log: stamp,
  };
}

function upkeepEffects(): UpkeepEffects {
  return {
    prunePool: () => {
      const host = hostObservations();
      return pruneLines(new Pool(POOL_HOME, { root: sharedCheckout(ROOT) }).prune({ log: stamp,
        phase: name => { stamp(`pool: ${name} starts`); const started = host.now();
          return () => stamp(`pool: ${name} took ${((host.now() - started) / 1000).toFixed(1)} s`); },
      }));
    },
    pruneNodeCache: log => pruneNodeCompileCache({ log }),
    cleanup: () => runCleanup(ROOT, false, hostObservations().wallNow()),
    log: stamp,
  };
}

/** The installed flock still owns the tree while each owner's unit runs from
 * it. Each owner's own bound stops its unit, so a wedged owner leaves time
 * for the others and for the count. */
function runBoundedUpkeep(fx: CountCommandEffects, owners: readonly MaintenanceOwner[]): Promise<void> {
  const { clock } = fx.owners;
  return runUpkeepOwners((owner, boundS) => upkeepUnit(owner, boundS, { ...fx.owners, dir: fx.layout.upkeep, cwd: fx.root,
    command: [process.execPath, join(fx.root, "tooling/full-check/service.ts"), "--count-upkeep", owner] }), fx.log, clock, owners);
}

/** The old installed unit used this key for the survey and sweep. */
export function admitHourlyCount(env: NodeJS.ProcessEnv, report: (line: string) => void, admit = admitJob): Promise<JobAdmission> {
  return admit({ key: "full-check-count", what: "hourly full-check count" }, {
    env: { ...env, NTS_MEMORY_PRIORITY: "full-check" }, report,
  });
}

/** Bootstrap code was loaded under the installed unit's lock. Only the
 * admitted command needs to hold it again, at the then-current revision. */
async function waitForCountMaintenance(fx: CountCommandEffects): Promise<void> {
  const { layout } = fx;
  fx.releaseBootstrapLock();
  const env = { ...fx.env, NTS_MEMORY_PRIORITY: "full-check" };
  const signal = new AbortController();
  const unregister = registerCommandCloser("count maintenance admission", { cancel: () => signal.abort(), close: () => {} });
  try {
    const scope = fx.scope(env);
    try {
      await runCountMaintenance(layout.countMaintenance, fx.now, fx.log,
        report => fx.admit({ key: "full-check-upkeep", what: "hourly count maintenance" },
          { env, report, signal: signal.signal, measure: { cgroup: scope.cgroup } }),
        async () => {
          const error = await scope.run({ name: COUNT_DISPATCH_UNIT, cwd: layout.controller,
            command: [fx.flock(env), "--shared", "--wait", "60", layout.controllerLock,
              process.execPath, join(layout.controller, "tooling/full-check/service.ts"), "--count-maintenance"],
          });
          if (error !== null) throw Error(`admitted count maintenance: ${error}`);
        });
    } finally { scope.close(); }
  } finally {
    unregister();
  }
}

export type CountCommandEffects = {
  layout: Layout;
  root: string;
  env: NodeJS.ProcessEnv;
  now: () => Date;
  log: (line: string) => void;
  surveyInput: (now: number) => CountInput;
  full: () => CountEffects;
  upkeep: () => UpkeepEffects;
  owners: Pick<UpkeepUnitOptions, "units" | "clock" | "wait" | "print">;
  followController: (argv: readonly string[]) => number | null;
  releaseBootstrapLock: () => void;
  admit: typeof admitJob;
  scope: (env: NodeJS.ProcessEnv) => {
    cgroup: string;
    run: (spec: WaitedUnitSpec) => string | null | Promise<string | null>;
    close(): void;
  };
  flock: (env: NodeJS.ProcessEnv) => string;
};

function productionCountCommand(layout: Layout): CountCommandEffects {
  const low = (rank: Priority) => lowPriority(gateCpus(inheritedCpus()), rank);
  return {
    layout, root: ROOT, env: { ...launcherEnvironment(), CARGO_TARGET_DIR: layout.target },
    now: () => new Date(), log: stamp,
    surveyInput: now => gather(ROOT, undefined, now),
    full: () => countEffects(layout),
    upkeep: upkeepEffects,
    owners: { units: systemdUnits(low), clock: hostObservations().now },
    followController: argv => countWithController(layout, argv),
    releaseBootstrapLock: () => {
      const held = fstatSync(COUNT_LOCK_FD), lock = statSync(layout.controllerLock);
      if (held.dev !== lock.dev || held.ino !== lock.ino) throw Error("count maintenance did not inherit the controller-tree lock");
      closeSync(COUNT_LOCK_FD);
    },
    admit: admitJob,
    scope: env => boundBackground("full-check", env, low),
    flock: env => hostTool("flock", env),
  };
}

/** Dispatch the installed survey, maintenance launcher and each admitted command. */
export async function dispatchCountCommand(argv: readonly string[], fx: CountCommandEffects, options = parseOptions(argv)): Promise<number> {
  const { layout } = fx;
  if (fx.root !== layout.controller && fx.root !== layout.controllerRun)
    throw Error("the hourly count runs only in its installed controller trees");
  if (options.count === "wait") {
    await waitForCountMaintenance(fx);
    return 0;
  }
  if (options.upkeep && options.upkeep.owner !== "all") {
    const { owner, outcome } = options.upkeep;
    const completed = owner === "count" ? countOnce(fx.full()).completed : upkeepOwner(owner, fx.upkeep());
    const status = completed ? 0 : 1;
    // The outcome is the owner's last act: its unit gone without one was stopped.
    if (outcome) writeOutcome(outcome, { status }, fx.now());
    return status;
  }
  if (fx.root === layout.controller) {
    const selected = fx.followController(argv);
    if (selected !== null) return selected;
  }
  if (options.count === "survey") {
    // The pass holds the controller tree itself: it outlives this survey.
    const pass = startUpkeepPass({ units: fx.owners.units, dir: layout.upkeep, cwd: layout.controller, now: fx.now(),
      command: [fx.flock(fx.env), "--shared", "--wait", "60", layout.controllerLock,
        process.execPath, join(layout.controller, "tooling/full-check/service.ts"), "--count-upkeep", "all"],
      print: text => { for (const line of text.split("\n").filter(Boolean)) fx.log(`last upkeep pass: ${line}`); } });
    runLightCount(layout, fx.now, at => {
      const input = fx.surveyInput(+at);
      const measurement = liveMeasurement(layout.runs, currentWork(readState(layout.state))?.commit);
      const wait = measurement?.progress.disk;
      const result = countSurvey({ ...input, diskWait: measurement && wait ? { run: measurement.run, wait } : undefined });
      if (pass.notice) (result.notices ??= []).push(`upkeep: ${pass.notice}`);
      if (pass.red) {
        result.red.push(`upkeep: ${pass.red}`);
        result.verdict = "FAIL";
      }
      return result;
    }, fx.log);
  }
  else if (options.upkeep) {
    const { outcome } = options.upkeep;
    const why = await runBoundedUpkeep(fx, UPKEEP_OWNERS).then(() => null, (error: unknown) => (error as Error).message);
    if (outcome) writeOutcome(outcome, why === null ? { status: 0 } : { status: 1, why }, fx.now());
    return why === null ? 0 : 1;
  }
  else if (options.count === "maintenance") await runBoundedUpkeep(fx, MAINTENANCE_OWNERS);
  else if (options.count === "legacy")
    await runHourlyCount(fx.full(), () => runBoundedUpkeep(fx, UPKEEP_OWNERS), () => admitHourlyCount(fx.env, fx.log, fx.admit));
  else throw Error("no hourly count command was supplied");
  return 0;
}

/** The process the service's lock names, and whether it still runs; null when the lock names none. */
export function lockHolder(lock: string): { pid: number; alive: boolean } | null {
  let pid = 0;
  try { pid = Number(readFileSync(join(lock, "pid"), "utf8")); } catch { return null; }
  if (!Number.isSafeInteger(pid) || pid <= 0) return null;
  // Signal 0 is never delivered: it only asks whether the process exists.
  try { process.kill(pid, 0); return { pid, alive: true }; }
  catch (error) { return { pid, alive: (error as NodeJS.ErrnoException).code === "EPERM" }; }
}

/** One service at a time: a lock directory naming its holder, taken over from a dead one. */
function takeLock(lock: string): void {
  for (let attempt = 0; attempt < 2; attempt++) {
    try {
      mkdirSync(lock);
      writeFileSync(join(lock, "pid"), String(process.pid));
      registerCommandCloser(`full-check controller lock ${lock}`,{close:()=>{
        try{if(readFileSync(join(lock,"pid"),"utf8")===String(process.pid))rmSync(lock,{recursive:true,force:true});}
        catch(error){if((error as NodeJS.ErrnoException).code!=='ENOENT')throw error;}
      }});
      return;
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "EEXIST") throw error;
      const holder = lockHolder(lock);
      if (holder?.alive) throw new Error(`the full check is already running (pid ${holder.pid}, ${lock})`);
      rmSync(lock, { recursive: true, force: true });
    }
  }
  throw new Error(`could not take ${lock}`);
}

/** A part's runs as the status gives them, and its records: what its last green run listed, and the last records commit. */
type PartStatus = { last_run: RunRecord | null; last_green: RunRecord | null; last_reverted?: PartState["last_reverted"];
  records: { listed: RunRecord["listed"] | null; last: RecordsRun | null } };

/**
 * The full check as `--status --json` prints it, version 2: whether its
 * controller runs and what it is doing, main and verified and how far
 * verified is behind, each part's runs and records, the culprits, the
 * benchmarks, the hourly count and the task lines. Times are ISO strings;
 * durations are seconds, as numbers. The text `--status` prints is rendered
 * from this.
 *
 * Other tools read it (signalbox's Full check tab), so within a version
 * fields are only added; one removed, renamed or reshaped bumps `version`.
 * Version 2 moved the records into each part (`core.records`,
 * `wide.records`) and counts accepted changes, not only improvements; a
 * records run's `run`, `job` (its unit) and typed `outcome` were added to it
 * since, and a night's `outcome` goes on from `record` as its results commit
 * stands, in the same words.
 */
export type FullCheckStatus = {
  version: 2; kind: "full-check"; at: string;
  controller: { pid: number | null; running: boolean; selection: ControllerSelection | null };
  landingStartFailure?: StartFailure;
  now: (Doing & { seconds: number }) | null;
  /**
   * The measurement running now, as its run bound measures it
   * (measure-command.ts): its run folder, what it has run, lost and stalled,
   * its bounds, and its ledger wait -- its own request with the request queued
   * ahead of it, or the request it yields to -- and for how long; null with
   * none running.
   */
  measurement: (MeasurementProgress & { run: string; waited_now_s: number | null }) | null;
  main: string | null;
  verified: { commit: string | null; pushed: string | null };
  /** The commits on main that verified has not reached, and how long the oldest has waited since it landed; null with nothing verified. */
  behind: { commits: number; oldest_landed_at: string | null; delay_s: number | null } | null;
  core: PartStatus & { confirmation: CoreConfirmation | null; waiting?: string };
  wide: PartStatus & { waiting: string | null };
  culprits: Culprit[];
  withheld_records: (WithheldRecord & { age_s: number })[];
  /** The last attempt or night and how it ended, its slower rows, the night still due and what holds it, and when the nightly slot was last answered. */
  benchmarks: { last: State["bench"] | null; slower: string[]; coverage: OwnBestCoverage | null; due: State["benchmarks_due"] | null; slot: string | null; publication: BenchPublication | null };
  /** What the hourly count last found, from the count's own file. */
  light_count: (CountRecord & { age_s: number }) | null;
  /** The last full count from the admitted maintenance pass. */
  count: (CountRecord & { age_s: number }) | null;
  /** The native counts: verified's accepted snapshot, and what the last core run's step found (counts.ts); null when unread. */
  native_counts: NativeCountsStatus | null;
  tasks: State["tasks"];
};

export type StatusInputs = {
  main: string | null; verified: string | null;
  /** main's commits that verified does not have, oldest first; null with nothing verified. */
  unverified: readonly string[] | null;
  /** When a commit landed, as an ISO time. */
  landedAt: (commit: string) => string;
  controller: { pid: number; alive: boolean } | null;
  landingStartFailure?: StartFailure | null;
  selection?: ControllerSelection | null;
  /** The count's own file, as the last count wrote it. */
  count: CountRecord | null;
  lightCount?: CountRecord | null;
  /** The native counts' snapshot store, read for verified and the last core run. */
  nativeCounts?: NativeCountsStatus | null;
  /** The live measurement's progress receipt and its run folder. */
  measurement?: { run: string; progress: MeasurementProgress } | null;
  now: Date;
};

export function fullCheckStatus(state: State, inputs: StatusInputs): FullCheckStatus {
  const now = inputs.now.getTime(), running = inputs.controller?.alive === true, work = currentWork(state);
  const withAge = (count: CountRecord | null | undefined) => count
    ? { ...count, age_s: Math.max(0, Math.floor((now - Date.parse(count.at)) / 1000)) } : null;
  const publication = state.bench_publication;
  const lastBench = publication && state.bench?.run === publication.run ? publication : state.bench;
  const part = (p: PartState): PartStatus => ({
    last_run: p.last_run ?? null, last_green: p.last_green ?? null, records: { listed: p.last_green?.listed ?? null, last: p.records ?? null },
    ...(p.last_reverted && { last_reverted: p.last_reverted }),
  });
  const oldest = inputs.unverified?.length ? inputs.unverified.map(inputs.landedAt).sort()[0]! : null;
  const due = state.benchmarks_due;
  const search = state.searching;
  const yielded = due && search?.part === "wide" && search.commit === due.wideSearch && state.measurement?.request.label !== "wide-probe"
    ? wideSearchWaitsForBenchmark(search.commit, due.until) : null;
  return {
    version: 2, kind: "full-check", at: inputs.now.toISOString(),
    controller: { pid: inputs.controller?.pid ?? null, running, selection: inputs.selection ?? null },
    ...(inputs.landingStartFailure && { landingStartFailure: inputs.landingStartFailure }),
    // What a controller that stopped was doing is not being done.
    now: running && work ? { ...work, seconds: Math.round((now - Date.parse(work.since)) / 1000) } : null,
    measurement: inputs.measurement ? { ...inputs.measurement.progress, run: inputs.measurement.run,
      waited_now_s: inputs.measurement.progress.waiting ? Math.round((now - Date.parse(inputs.measurement.progress.waiting.observed_since)) / 1000) : null } : null,
    main: inputs.main,
    verified: { commit: inputs.verified, pushed: state.pushed ?? null },
    behind: inputs.unverified === null ? null
      : { commits: inputs.unverified.length, oldest_landed_at: oldest, delay_s: oldest === null ? null : Math.round((now - Date.parse(oldest)) / 1000) },
    core: { ...part(state.core), confirmation: state.core.confirmation ?? null, ...(state.core.waiting && { waiting: state.core.waiting }) },
    wide: { ...part(state.wide), waiting: yielded ?? state.wide.waiting ?? null },
    culprits: state.culprits,
    withheld_records: (state.withheld_records ?? []).map(row => ({...row, age_s: Math.max(0, Math.floor((now - Date.parse(row.at)) / 1000))})),
    benchmarks: { last: lastBench ?? null, slower: lastBench?.slower ?? [], coverage: lastBench?.coverage ?? null,
      due: state.benchmarks_due ?? null, slot: state.nightly ?? null, publication: publication ?? null },
    count: withAge(inputs.count),
    light_count: withAge(inputs.lightCount),
    native_counts: inputs.nativeCounts ?? null,
    tasks: state.tasks.filter(task => !task.answer),
  };
}

const minutes = (seconds: number) => `${Math.round(seconds / 60)} min`;

const recordOwner = (row: WithheldRecord) => row.issue === undefined ? `owner issue awaiting assignment (task ${row.task})` : `owner issue #${row.issue}`;

/** The live measurement in a line: its progress against its bounds, what of it waits in its own line, and why it waits. */
export function measurementText(m: NonNullable<FullCheckStatus["measurement"]>): string {
  const waits = Object.entries(m.waited_s).filter(([, value]) => value > 0).map(([kind, value]) => `${kind} ${Math.round(value)} s`);
  return `${m.run}${m.rank === undefined ? "" : ` (${m.rank} rank)`}: ran ${m.cpu_s.toFixed(0)}${m.bounds.cpu_s === null ? "" : ` of ${m.bounds.cpu_s}`} cpu-s in ${Math.round(m.wall_s)} s, `
    + `stalled ${Math.round(m.stalled_s)} of ${m.bounds.stall_s} s${m.bounds.lifecycle_s === null ? "" : `, outside steps ${Math.round(m.outside_s)} of ${m.bounds.lifecycle_s} s`}`
    + `, lost ${Math.round(m.cpu_lost_s)} s to higher-ranked CPU work${waits.length ? `, waited ${waits.join(", ")}` : ""}`
    + `${!m.waiting ? "" : `; its ${m.waiting.what} (${m.waiting.id}) waits in its memory line`}`
    + `${m.waiting ? ` since ${m.waiting.observed_since}${m.waited_now_s === null ? "" : `, ${minutes(m.waited_now_s)}`}` : ""}`
    + `${m.waiting?.reason ? `: ${m.waiting.reason}` : ""}`
    + `${m.disk ? `; ${describeFullCheckDiskWait(m.disk)}` : ""}`;
}

/**
 * The measurement running now: the newest progress receipt, among the run
 * folders of the commit the controller is measuring, whose writer still runs.
 */
export function liveMeasurement(runs: string, commit: string | undefined, active = measuring): { run: string; progress: MeasurementProgress } | null {
  if (!commit) return null;
  let names: string[];
  try { names = readdirSync(runs); } catch { return null; }
  let found: { run: string; progress: MeasurementProgress } | null = null;
  for (const name of names.filter(name => name.includes(`-${commit.slice(0, 12)}-`))) {
    const root = join(runs, name);
    for (const run of [root, join(root, MIXED_PROBE_CANDIDATE)]) {
      const progress = readMeasurementProgress(run);
      if (progress && active(progress) && (!found || progress.updated_at > found.progress.updated_at)) found = { run, progress };
    }
  }
  return found;
}

/** The status as `--status` prints it, from the same model `--json` prints. */
export function statusText(s: FullCheckStatus): string {
  const count = (name: string, report: FullCheckStatus["count"]) => report
    ? [`${name}: ${report.verdict} at ${report.at}, ${report.lines.length} line(s), ${minutes(report.age_s)} ago`, ...report.lines.map(line => `  ${line}`)]
    : [`${name}: never`];
  const run = (r: RunRecord | null) => {
    if (!r) return "none";
    if (r.verdict === "held" && r.interrupted) return `${r.reason ?? "interrupted"}; ${short(r.commit)} (${r.at}); ${r.run}`;
    return `${r.verdict} at ${short(r.commit)} (${r.at})${r.failed.length ? `: ${r.failed.join(", ")}` : ""}${r.reason ? `: ${r.reason}` : ""}; ${r.run}`;
  };
  const search = (r: RunRecord | null) => r?.search ? [`      culprit search ${r.search.result}`] : [];
  const records = (r: PartStatus["records"]) => `${r.listed ? `${r.listed.pending} pending and ${r.listed.accepted} accepted${r.listed.refresh?` and ${r.listed.refresh} refresh requests`:""} listed` : "none listed"}`
    + `; last ${r.last ? `${short(r.last.commit)} ${r.last.outcome ? `${r.last.outcome}: ` : ""}${r.last.result}` : "none"}`;
  const doing = s.now ? `${s.now.doing} at ${short(s.now.commit)} for ${minutes(s.now.seconds)}` : "between cycles";
  const selection = s.controller.selection;
  const bounds = s.measurement?.bounds;
  const handoffBound = bounds?.lifecycle_s ?? bounds?.stall_s ?? RUN_LIFECYCLE_FLOOR_S;
  const code = !selection ? "" : selection.failures >= CONTROLLER_FAILURES
    ? `; verified fallback ${selection.rescue ?? "unavailable"} after ${selection.failures} failures at main ${selection.main} (${selection.reason})`
    : `; ${selection.ready ? "following" : "starting"} main ${selection.main}`;
  return [
    `controller: ${s.controller.running ? `running (pid ${s.controller.pid}); ${doing}` : "not running"}${code}`,
    ...(s.landingStartFailure ? [`landing queue: ${describeStartFailure(s.landingStartFailure)}`] : []),
    ...(selection?.handoff ? [`handoff to ${selection.handoff.target} pending since ${selection.handoff.since}${
      Date.parse(s.at) - Date.parse(selection.handoff.since) >= handoffBound * 1000
        ? `; controller handoff exceeds the ${bounds ? "measurement inactivity bound" : "measurement lifecycle floor"} (${handoffBound} s)` : ""}`] : []),
    ...(s.measurement ? [`measuring: ${measurementText(s.measurement)}`] : []),
    `core: last ${run(s.core.last_run)}`, `      green ${run(s.core.last_green)}`,
    ...(s.core.last_run?.tooling ? [`      tooling: ${toolingCoverageText(s.core.last_run.tooling)}`] : []),
    ...search(s.core.last_run),
    ...(s.core.last_reverted ? [`      ${revertedCulpritLine(s.core.last_reverted)}`] : []),
    ...(s.core.confirmation ? [`      confirmation pending after ${s.core.confirmation.reason} search at ${s.core.confirmation.commit}`] : []),
    ...(s.core.waiting ? [`      waiting: ${s.core.waiting}`] : []),
    `wide: last ${run(s.wide.last_run)}`, `      green ${run(s.wide.last_green)}`,
    ...search(s.wide.last_run),
    ...(s.wide.last_reverted ? [`      ${revertedCulpritLine(s.wide.last_reverted)}`] : []),
    ...(s.wide.waiting ? [`      waiting: ${s.wide.waiting}`] : []),
    s.verified.commit && s.behind
      ? `verified ${short(s.verified.commit)}: ${s.behind.commits} commit(s) behind main${s.behind.delay_s === null ? "" : `, the oldest landed ${minutes(s.behind.delay_s)} ago`}`
      : "verified: none yet",
    `verified pushed: ${s.verified.pushed ? short(s.verified.pushed) : "never"}`,
    `culprits: ${s.culprits.map(c => `${short(c.commit)} (${c.steps.join(", ")}) revert ${c.revertCommit || c.revert ? short(c.revertCommit ?? c.revert!) : "none"}${c.reason ? ` -- ${c.reason}` : ""}`).join("; ") || "none"}`,
    `records: core ${records(s.core.records)}`,
    `         wide ${records(s.wide.records)}`,
    ...s.withheld_records.map(row => `         withheld ${row.fixture} (${row.shard}), ${recordOwner(row)}, ${minutes(row.age_s)} ago. ${withheldRecordProof(row)}`),
    `benchmarks: ${s.benchmarks.last ? `${short(s.benchmarks.last.commit)} at ${s.benchmarks.last.at}: ${s.benchmarks.last.outcome ? `${s.benchmarks.last.outcome}: ` : ""}${s.benchmarks.last.result}${benchmarkEndStatus(s.benchmarks.last)}${budgetText(s.benchmarks.last.budget)}; ${s.benchmarks.last.run}` : "none"}`
      + `${s.benchmarks.slower.length ? `; ${s.benchmarks.slower.length} row(s) slower than their own best` : ""}${s.benchmarks.due ? `; due until ${s.benchmarks.due.until}${
        s.benchmarks.due.measuring ? `, measuring from ${s.benchmarks.due.measuring.at}${s.benchmarks.due.measuring.job ? ` in ${s.benchmarks.due.measuring.job.unit}` : ""}` : ""}${
        s.benchmarks.due.waiting && (!s.benchmarks.due.measuring || s.benchmarks.due.nestedDrain) ? `, waiting: ${s.benchmarks.due.waiting}` : ""}${
        s.benchmarks.due.nestedDrain ? ` (for ${Math.max(0, Math.floor((Date.parse(s.at) - Date.parse(s.benchmarks.due.nestedDrain.since)) / 1000))} s)` : ""}` : ""}`,
    ...(s.benchmarks.publication && s.benchmarks.publication.run !== s.benchmarks.last?.run
      ? [`benchmark publication: ${short(s.benchmarks.publication.commit)} (${s.benchmarks.publication.result})`] : []),
    `own-best coverage (minimum 80%): ${s.benchmarks.coverage ? coverageText(s.benchmarks.coverage)
      : s.benchmarks.last && s.benchmarks.last.coverage === undefined ? "not recorded for the last night" : "unavailable"}`,
    ...(s.native_counts ? nativeCountsText(s.native_counts) : []),
    ...count("hourly count", s.light_count),
    ...count("count", s.count),
    "tasks for an issue:", ...s.tasks.map(t => `  ${t.id} ${t.at} ${t.line}`),
  ].join("\n");
}

/** The status on this machine: the full check's state, its lock, the count's file, the repository and the landing check's answers. */
export function machineStatus(layout: Layout, now = new Date()): FullCheckStatus {
  const git = new Git(ROOT);
  const main = git.commit("refs/heads/main"), verified = git.commit("refs/heads/verified");
  const landed = landedTimes();
  // A commit the landing check has no answer for counts from when it was committed.
  const landedAt = (commit: string) => landed.get(commit) ?? new Date(git.run(["log", "-1", "--format=%cI", commit])).toISOString();
  const state = readState(layout.state);
  return fullCheckStatus(state, {
    main, verified, unverified: main && verified ? firstParents(git, verified, main) : null, landedAt, controller: lockHolder(layout.lock),
    count: readCount(layout.count), lightCount: readCount(layout.lightCount),
    landingStartFailure: new Queue(LANDING_HOME).startFailure(),
    selection: readControllerSelection(layout.controllerReceipt),
    nativeCounts: nativeCountsStatus(layout, verified, state.core.last_run?.run || null),
    measurement: liveMeasurement(layout.runs, currentWork(state)?.commit), now,
  });
}

export type Options = {
  once: boolean; status: boolean; json: boolean; count: "legacy" | "survey" | "wait" | "maintenance" | "upkeep" | null;
  /** The one upkeep owner `--count-upkeep <owner>` runs; `all` is a pass over UPKEEP_OWNERS. */
  upkeep: { owner: MaintenanceOwner | "all"; outcome?: string } | null;
  answer: { id: string; answer: TaskAnswer } | null;
  /** `--recompose-revert <sha>`: a refused culprit revert the controller recomposes on newest main. */
  recompose: string | null;
  /** `--nightly <commit>`: that commit's benchmark night, run by hand while the controller is stopped. */
  nightly: string | null;
  /** A records unit's work (--record), or the benchmarks unit's (--benchmarks). */
  record: RecordJob | null; benchmarks: MeasureJob | null;
  schedule: Schedule; ignored: string[];
};

/** The values a unit's work is given on its command line. */
const JOB_VALUES = ["commit", "run", "pin", "bench", "history", "outcome"] as const;
const COUNT_COMMANDS = new Map<string, NonNullable<Options["count"]>>([
  ["--count", "legacy"], ["--count-survey", "survey"], ["--count-wait", "wait"],
  ["--count-maintenance", "maintenance"], ["--count-upkeep", "upkeep"],
]);
type JobValue = (typeof JOB_VALUES)[number];

export function parseOptions(argv: readonly string[]): Options {
  const schedule = { ...DEFAULT_SCHEDULE };
  let once = false, status = false, json = false, benchmarks = false, part: Part | undefined;
  let count: Options["count"] = null, upkeep: Options["upkeep"] = null, recompose: string | null = null, nightly: string | null = null;
  const ignored: string[] = [], values: Partial<Record<JobValue, string>> = {};
  const response: Partial<Record<'answer'|'issue'|'reason',string>> = {};
  const value = (arg: string, name: JobValue) => {
    const given = arg.slice(name.length + 3);
    if (name === "commit" ? !/^[0-9a-f]{40}$/.test(given) : !isAbsolute(given)) throw new Error(`--${name} takes ${name === "commit" ? "a full commit name" : "an absolute path"}, not ${JSON.stringify(given)}`);
    values[name] = given;
  };
  /** The work's values, every one of `needs` and no other. */
  function job<T>(what: string, needs: readonly JobValue[]): T {
    const missing = needs.filter(name => !values[name]), other = JOB_VALUES.filter(name => values[name] && !needs.includes(name));
    if (missing.length) throw new Error(`${what} takes ${needs.map(name => `--${name}`).join(", ").replace(/, ([^,]*)$/, " and $1")}, all of them`);
    if (other.length) throw new Error(`${other.map(name => `--${name}`).join(", ")} is not ${what}'s`);
    return Object.fromEntries(needs.map(name => [name, values[name]])) as T;
  }
  for (let index = 0; index < argv.length; index++) {
    const arg = argv[index]!;
    const responseName = /^--(answer|issue|reason)(?:=|$)/.exec(arg)?.[1] as keyof typeof response | undefined;
    if (responseName) {
      const given = arg.includes('=') ? arg.slice(arg.indexOf('=')+1) : argv[++index];
      if (!given || given.startsWith('--')) throw Error(`--${responseName} needs a value`);
      if (response[responseName] !== undefined) throw Error(`--${responseName} was given twice`);
      response[responseName] = given;
      continue;
    }
    if (arg === "--once") once = true;
    else if (arg === "--status") status = true;
    else if (arg === "--json") json = true;
    else if (COUNT_COMMANDS.has(arg)) {
      if (count) throw Error("--count and --count-upkeep are each a command of its own");
      count = COUNT_COMMANDS.get(arg)!;
      if (count === "upkeep") {
        const owner = argv[++index];
        if (!owner || owner !== "all" && !isUpkeepOwner(owner)) throw Error(`--count-upkeep takes one owner: ${ALL_OWNERS.join(", ")}, or all`);
        upkeep = { owner };
      }
    }
    else if (arg === "--recompose-revert") {
      const revert = argv[++index];
      if (!revert || !/^(?:[0-9a-f]{40}|[0-9a-f]{64})$/.test(revert)) throw Error("--recompose-revert takes the full name of a refused culprit revert");
      if (recompose) throw Error("--recompose-revert was given twice");
      recompose = revert;
    }
    else if (arg === "--nightly") {
      const commit = argv[++index];
      if (!commit || !/^[0-9a-f]{40}$/.test(commit)) throw Error("--nightly takes a full commit name");
      if (nightly) throw Error("--nightly was given twice");
      nightly = commit;
    }
    else if (/^--record=(?:core|wide)$/.test(arg)) part = arg.slice(9) as Part;
    else if (arg === "--benchmarks") benchmarks = true;
    else if (new RegExp(`^--(?:${JOB_VALUES.join("|")})=`).test(arg)) value(arg, arg.slice(2, arg.indexOf("=")) as JobValue);
    // A unit written before the benchmarks stayed due until the next nightly
    // slot still passes the wait that bounded them; it starts, and says so.
    else if (/^--bench-wait=\d+$/.test(arg)) ignored.push(arg);
    else if (arg.startsWith("--wide-at=")) { parseTimes(arg.slice(10)); ignored.push(arg); }
    else if (arg.startsWith("--nightly-at=")) {
      const [nightly, ...rest] = parseTimes(arg.slice(13));
      if (!nightly || rest.length) throw new Error("--nightly-at takes one time of day");
      schedule.nightly = nightly;
    } else throw new Error(`unknown argument ${arg}; usage: service.ts [--once | --status [--json] | --count | --count-upkeep <owner> | --record=<part> --commit=<sha> --run=<dir> --pin=<nts> --outcome=<file>`
      + ` | --benchmarks --commit=<sha> --run=<dir> --bench=<nts-bench> --history=<dir> --outcome=<file> | --answer <id> (--issue <N> | --reason <text>) | --recompose-revert <sha> | --nightly <sha>] [--nightly-at=HH:MM]`);
  }
  let answer: Options['answer'] = null;
  if (Object.keys(response).length) {
    if (!response.answer || !/^[0-9a-f]{16}$/.test(response.answer)) throw Error('--answer takes a task id from --status');
    if ((response.issue !== undefined) === (response.reason !== undefined)) throw Error('--answer takes exactly one of --issue or --reason');
    if (response.issue !== undefined) {
      if (!/^[1-9][0-9]*$/.test(response.issue) || !Number.isSafeInteger(Number(response.issue))) throw Error('--issue takes a positive issue number');
      answer = {id:response.answer,answer:{issue:Number(response.issue)}};
    } else {
      if (!response.reason?.trim()) throw Error('--reason needs nonempty text');
      answer = {id:response.answer,answer:{reason:response.reason}};
    }
  }
  if (json && !status) throw new Error("--json is for --status");
  if (part && benchmarks) throw new Error("--record and --benchmarks are each a command of its own");
  const record = part ? { part, ...job<Omit<RecordJob, "part">>("--record", ["commit", "run", "pin", "outcome"]) } : null;
  const measure = benchmarks ? job<MeasureJob>("--benchmarks", ["commit", "run", "bench", "history", "outcome"]) : null;
  if (upkeep && values.outcome) {
    upkeep.outcome = values.outcome;
    delete values.outcome;
  }
  if (!record && !measure && Object.keys(values).length) throw new Error(`${Object.keys(values).map(name => `--${name}`).join(", ")} are for --record or --benchmarks`);
  if ([once, status, count, !!record || !!measure, !!answer, !!recompose, !!nightly].filter(Boolean).length > 1) throw new Error("--once, --status, --count, --count-upkeep, --record, --benchmarks, --answer, --recompose-revert and --nightly are each a command of its own");
  return { once, status, json, count, upkeep, answer, recompose, nightly, record, benchmarks: measure, schedule, ignored };
}

/** The command owner clears a pending nap during shutdown. Leaving the body
 * unsettled then prevents another cycle from starting while it drains. */
export function waitForControllerCycle(milliseconds:number,fx={
  wait:(callback:()=>void,ms:number)=>{const timer=setTimeout(callback,ms);return ()=>clearTimeout(timer);},
  register:registerCommandCloser,
}, signal?: AbortSignal):Promise<void>{
  if (signal?.aborted) return Promise.resolve();
  return new Promise(resolve=>{
    const cancel=fx.wait(complete,milliseconds);
    const clear = () => { cancel(); signal?.removeEventListener("abort", complete); };
    const unregister=fx.register('full-check next-cycle wait',{close:clear});
    function complete() { clear(); unregister(); resolve(); }
    signal?.addEventListener("abort", complete, {once: true});
  });
}

async function main(argv: readonly string[]): Promise<number> {
  const options = parseOptions(argv);
  const layout = defaultLayout();
  if (options.answer) {
    const task = answerTask(layout.state,options.answer.id,options.answer.answer,new Date());
    console.log(`answered ${task.id}: ${task.answer!.issue !== undefined ? `issue #${task.answer!.issue}` : task.answer!.reason}`);
    return 0;
  }
  if (options.recompose) {
    console.log(requestRecompose(layout, new Git(ROOT), landingQueue(), options.recompose, new Date()));
    return 0;
  }
  if (options.status) {
    const status = machineStatus(layout);
    console.log(options.json ? JSON.stringify(status, null, 2) : statusText(status));
    return 0;
  }
  // A records unit's work: this code is its records tree's, at the run's commit (recordsUnit).
  if (options.record) {
    recordJob(ROOT, options.record, recordPending);
    return 0;
  }
  // The benchmarks unit's work: this code is the bench tree's, at verified (benchmarksUnit).
  if (options.benchmarks) {
    measureJob(ROOT, options.benchmarks, benchWithLock(options.benchmarks.bench, options.benchmarks.history, BENCH_UNIT));
    return 0;
  }
  if (options.count) return dispatchCountCommand(argv, productionCountCommand(layout), options);
  if (options.nightly) {
    const git = new Git(ROOT), commit = git.commit(options.nightly), main = git.commit("refs/heads/main");
    if (!commit || !main) throw Error(`no commit ${options.nightly} in ${ROOT}`);
    adoptServiceEnvironment(LANDING_HOME, process.env);
    mkdirSync(layout.home, { recursive: true });
    takeLock(layout.lock);
    const fx = production(options, main, new AbortController().signal);
    return await nightlyAt(fx, commit, () => waitForControllerCycle(60_000)) ? 0 : 1;
  }
  if (ROOT === layout.controller && !options.once) {
    // The controller it starts, and that one's gates, inherit these.
    adoptServiceEnvironment(LANDING_HOME, process.env);
    await runSupervisor(layout, ROOT, argv, stamp);
    return 0;
  }
  const selection = admitController(layout, ROOT, new Git(ROOT), process.connected === true);
  mkdirSync(layout.home, { recursive: true });
  takeLock(layout.lock);
  const left = readState(layout.state);
  const handoff = new AbortController();
  const onHandoff = (message: {handoff?: unknown}) => {
    if (typeof message?.handoff === "string") handoff.abort(message.handoff);
  };
  process.on("message", onHandoff);
  registerCommandCloser("full-check handoff channel", {close: () => {
    process.off("message", onHandoff);
    if (process.connected) process.disconnect?.();
  }});
  const fx = production(options, selection.commit, handoff.signal);
  // The independent gate unit's receipt owns status across controller restarts.
  if (left.now || left.measurement) {
    if (left.measurement) left.now = measurementDoing(left.measurement);
    else delete left.now;
    writeState(layout.state, left);
  }
  process.send!("ready");
  stamp(`controller code ${selection.commit} from ${selection.commit === selection.main ? "main" : "verified fallback"}`);
  stamp(`full check: core on main${options.schedule.cadence.coreMinGapMs > 0 ? ` at least ${options.schedule.cadence.coreMinGapMs / HOUR} h after the last core started` : ""} (stale-verified rank after ${options.schedule.cadence.staleVerifiedMs / HOUR} h), ${options.schedule.cadence.wideOff ? "wide steps are off" : `wide steps follow verified when idle with a ${WIDE_MIN_GAP_MS / HOUR} h minimum gap, and ${options.schedule.nightly} nightly before benchmarks`}, benchmarks from ${options.schedule.nightly} (${options.schedule.cadence.nightlyStartMs === undefined ? "due until the next nightly slot" : `started within ${options.schedule.cadence.nightlyStartMs / HOUR} h of it, else at the next slot`}, measured on CPU 4 with its sibling idle); tree ${layout.tree}`);
  if (options.ignored.length) stamp(`ignored obsolete options ${options.ignored.join(" ")}: wide follows verified when idle; benchmarks stay due until the next nightly slot; the current unit definition omits these options`);
  for (;;) {
    if (fx.restartTarget()) return 0;
    let did: Awaited<ReturnType<typeof cycle>>;
    try { did = await cycle(fx); }
    catch (error) {
      // A cycle that cannot run says why and waits, rather than restarting in a loop.
      stamp(`cycle failed: ${error instanceof Error ? error.stack ?? error.message : String(error)}`);
      if (options.once) return 1;
      await waitForControllerCycle(5 * 60_000, undefined, handoff.signal);
      continue;
    }
    if (options.once || did === "restart") return 0;
    if (did === "idle") await waitForControllerCycle(60_000, undefined, handoff.signal);
  }
}

runAsCommand(import.meta.url,async()=>{
  try{return await main(process.argv.slice(2));}catch(error){
    stamp(`full check stopped: ${error instanceof Error ? error.stack ?? error.message : String(error)}`);
    return 1;
  }
});
