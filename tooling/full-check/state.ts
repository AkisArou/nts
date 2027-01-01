import { parseCoverage, type OwnBestCoverage } from "../bench/own-best-coverage.ts";
import {assertStateVersion} from '../gate/state-version.ts';
import {withStateWrite} from '../gate/state-file.ts';
import {durableRecord} from '../gate/durable-record.ts';
import {createHash} from 'node:crypto';
// Where the full check keeps its trees, target, runs and state, and the state
// itself: one JSON file, written whole and renamed into place, so a stopped
// service resumes from the last complete write and never from half of one.
// The controller owns progress; the answer command changes only task answers.
// Both use one state flock, and progress writes merge persisted answers. The
// hourly count keeps its own file.
import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import type { Job } from "./background.ts";
import { NATIVE_COUNTS } from "./counts.ts";
import type { GreenBoundary, Probe, ProbeVerdict, Reach } from "./culprit.ts";
import type { MeasurementJob } from "./measure.ts";
import type { Finding } from "./revert.ts";
import type { LandingAnswer } from "./queue.ts";
import type { HoldExpectation } from "../landing/queue.ts";
import { readSummaryStart, readSummaryStepFacts, summaryScalar } from "./summary-facts.ts";

export {layout,type Layout} from './layout.ts';

/** The core runs on the newest main; the wide steps on the newest verified. */
export type Part = "core" | "wide";
export const PARTS: readonly Part[] = ["core", "wide"];

export const measurementRunName = (label: string, commit: string, stamp: string): string =>
  `${label}-${commit.slice(0, 12)}-${stamp}`;

/** Full wide measurements only. The exact label excludes wide-probe and wide evidence. */
function wideRunCommit(name: string): string | undefined {
  const [, commit, stamp] = name.split("-");
  if (commit && /^[a-f0-9]{12}$/.test(commit) && stamp && /^\d{8}T\d{6}Z$/.test(stamp) &&
      name === measurementRunName("wide", commit, stamp)) return commit;
  return undefined;
}

type WideRunSource = { run: string; commit: string; at: string; verdict: "green" | "red" };

/** Order retained wide runs by the gate's recorded start. Only scan the full
 * summary for candidates as the caller requests them. */
export function* wideRunsPassing(
  stateFile: string, requested: readonly string[], hasReports: (run: string) => boolean,
): Generator<WideRunSource> {
  const runs = join(dirname(stateFile), "runs");
  let entries;
  try { entries = readdirSync(runs, { withFileTypes: true }); }
  catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return;
    throw error;
  }
  const candidates = entries.flatMap(entry => {
    const short = entry.isDirectory() ? wideRunCommit(entry.name) : undefined;
    if (!short) return [];
    const run = join(runs, entry.name);
    if (!hasReports(run)) return [];
    const file = join(run, "summary.json");
    let at;
    try { at = readSummaryStart(file); }
    catch { return []; } // A retired or unreadable summary supplies no evidence.
    const started = typeof at === "string" ? Date.parse(at) : NaN;
    return typeof at === "string" && Number.isFinite(started) ? [{ run, short, file, at, started }] : [];
  });
  const wanted = new Set(requested);
  candidate: for (const { run, short, file, at } of candidates.sort((a, b) => b.started - a.started || a.run.localeCompare(b.run))) {
    let summary;
    try { summary = readSummaryStepFacts(file); }
    catch { continue; }
    const commit = summaryScalar(summary, "identities.commit"), verdict = summaryScalar(summary, "verdict");
    if (summaryScalar(summary, "schema") !== 1 || summaryScalar(summary, "environment.canonical") !== true ||
        summaryScalar(summary, "started") !== at || typeof commit !== "string" || !/^[a-f0-9]{40}$/.test(commit) ||
        !commit.startsWith(short) || (verdict !== "green" && verdict !== "red")) continue;
    const pending = new Set(wanted);
    for (let index = 0; summary.facts.has(`steps.${index}`); index++) {
      const step = summaryScalar(summary, `steps.${index}.name`);
      if (typeof step !== "string" || !wanted.has(step)) continue;
      if (summaryScalar(summary, `steps.${index}.verdict`) !== "PASS" || !pending.delete(step)) continue candidate;
    }
    if (pending.size === 0) yield { run, commit, at, verdict };
  }
}

export type RunRecord = {
  commit: string;
  run: string;
  verdict: "green" | "red" | "held";
  at: string;
  /** A wide measurement's actual end; absent for legacy or interrupted work.
   * at remains its start and owns the minimum gap. */
  ended_at?: string;
  failed: string[];
  reason?: string;
  /** The run was interrupted. The v2 verdict stays held so older controllers retry it. */
  interrupted?: true;
  /** What the culprit search made of a red run, and when. Held searches keep their probe history until resumed and decided. */
  search?: { result: string; at: string; probe_runs?: string[] };
  /** This red core retries its revision when approval evidence validates. Absent means no evidence retry. */
  approval_evidence_retry?: true;
  /** A green run's pending cases, accepted changes and native refresh requests, as its checks listed them (tooling/records/pending.ts's listedIn). */
  listed?: { pending: number; accepted: number; refresh?:number };
  /** Which tooling test files a core ran (service.ts `coreToolingPlan`); absent on runs before the choice existed, which ran every file. */
  tooling?: ToolingCoverage;
};

/**
 * A core's tooling test files: every file, and why; or only those the changes
 * since the last green core (`base`) reach, `ran` of them with `left_out` of
 * the commit's test files not run, beside the last green core that ran every
 * file (`complete`). A file left out has no verdict in that run.
 */
export type ToolingCoverage = { mode: "complete"; why: string }
  | { mode: "reached"; base: string; ran: number; left_out: number; complete: string };

export const heldCulpritSearch = (run?: RunRecord): run is RunRecord & {search:NonNullable<RunRecord['search']>} =>
  run?.verdict==='red' && run.search?.result.startsWith('held')===true;

/** What the controller is doing now, written before it starts and removed when it ends. */
export type Doing = { doing: Part | "probe" | "count-seed" | "records" | "benchmarks" | "restarting"; commit: string; since: string };

/** A commit the culprit search found, and what the service did about it. */
export type Culprit = {
  commit: string;
  part: Part;
  steps: string[];
  /** The red run the search started from. */
  run: string;
  found_at: string;
  /**
   * The landing entry ID, or null while awaiting a fix forward. Older records
   * carried only the revert SHA, without an entry to own.
   */
  revert: string | null;
  revertCommit?: string;
  reservation?: { id: string; commit: string; notice: CulpritAction["notice"] };
  /** Green or redundant. Kept until a compatible withdrawal action drains. */
  cleared?: true;
  reason?: string;
  /** The failures the proof found red, per step (cases, or tooling test files). */
  failures?: Record<string, string[]>;
  /** Main's tip when it was found: a commit after it naming its issue is its fix forward. */
  found_on?: string;
};

export type RecordFailure = { step: string; backend: string; evidence: string; ceiling?: { observed: number; limit: number } };

/** A program oracle shard withheld after a proved records regression. */
export type WithheldRecord = {
  fixture: string;
  shard: string;
  sources: string;
  culprit: string;
  found_on: string;
  at: string;
  failures: RecordFailure[];
  issue?: number;
  task?: string;
  notice?: "claimed" | "sent" | "failed";
};

/** One step's verdict at one composition, kept so a later search does not measure it again. */
export type ProbeRecord = {
  key: string;
  step: string;
  verdict: ProbeVerdict;
  run: string;
  at: string;
};

/**
 * Where a commit the full check made on main and submitted stands -- a
 * part's records, a night's benchmark run (service.ts's followLanding):
 * `submitted`, in the landing queue; `failed`, its last attempt was refused,
 * held or lost, or could not be made, and it is made again on the newest main
 * a few times at most; `landed`; `withdrawn`; `nothing`, nothing was left to
 * land, main having it already; `given-up`, no longer followed, its attempts
 * spent or what it is made from gone. The state stores it at each transition,
 * beside the `result` that says the same in words.
 */
export type LandingOutcome = "submitted" | "failed" | "landed" | "nothing" | "given-up" | "withdrawn";

/**
 * Where a part's records run stands: `recording` while its unit records,
 * started or started once more; `recorded` when its families each own their
 * publication; or as its records commit stands (LandingOutcome).
 * It is `nothing` too when the recorder recorded nothing,
 * `failed` when the recorder or its start went wrong past saving, and
 * `given-up` when its unit ended without an outcome as often as it is started,
 * `held` when a watchdog stopped it. Older state may contain `stale` from
 * when a tooling change on main ended the run.
 */
export type RecordsRunOutcome = "recording" | "recorded" | "held" | "stale" | LandingOutcome;

/**
 * A part's last records run, and what came of it. It records in the part's
 * records unit (`job`), beside the core; its rows are then in its `delta`,
 * which is applied on main and submitted as a records commit; the full check
 * follows that commit until the landing check lands it, and applies the delta
 * again on the newest main after a refusal, a few times at most (service.ts's
 * followRecords). `settled` is when it stopped following it.
 */
export type RecordsRun = {
  /** The commit the rows were recorded at. */
  commit: string;
  at: string;
  /** The green run whose checks listed the rows: the recorder reads its logs, and leaves its log, delta and outcome beside them. */
  run?: string;
  /** The records unit that records them (background.ts), while it runs and after. */
  job?: Job;
  /** The record family for a publication made apart from its recorder. */
  family?: string;
  /** The records commit in the landing queue, or null while none is. */
  submitted: string | null;
  result: string;
  /** The recorder's delta (tooling/records/delta.ts), in the run's folder; absent when it recorded nothing. */
  delta?: string;
  /** The compiler the rows were measured with. */
  pin?: string;
  /** How many times the delta was applied on main, the first time included. */
  attempts?: number;
  /** The main the last attempt applied it on. */
  base?: string;
  /** The landing check's last answer to a submission. */
  answer?: LandingAnswer;
  /** When the full check stopped following it: landed, withdrawn, nothing to apply, or given up. */
  settled?: string;
  /** Where it stands, typed; `result` says the same in words. */
  outcome?: RecordsRunOutcome;
};

export type FamilyPublication = RecordsRun & { part: Part; family: string; run: string; delta: string };

/**
 * How a night's benchmarks ended: `record`, nts-bench kept a run record;
 * `no-record`, it ran and kept none; `interrupted`, its unit ended without an
 * outcome, stopped, killed or past its hang guard, as often as it is started;
 * `not-run`, the night ended before a run, its build red at verified or the
 * next nightly slot replacing it. A night that kept a record goes on from
 * `record` as its results commit stands (LandingOutcome); `measured` says it
 * kept one, whatever it is now.
 */
export type BenchOutcome = "record" | "no-record" | "interrupted" | "not-run" | LandingOutcome;

/**
 * The last night's run, or the night that ended without one, and what came
 * of it. A run that kept a record (`record`, in its run's folder) is
 * published on the newest main as a results-only commit and followed until
 * the landing check lands it, published again on the newest main after a
 * refusal, a few times at most, as records are (service.ts's followLanding);
 * `settled` is when it stopped following it.
 */
export type BenchRun = {
  commit: string; at: string; run: string; result: string; submitted: string | null; measured: boolean; slower?: string[]; coverage?: OwnBestCoverage | null;
  outcome?: BenchOutcome;
  /** Observed measurement exit, null if the containing unit left no receipt. */
  exitStatus?: number | null;
  /** The measurement cgroup observed an OOM kill. */
  oom?: boolean;
  /** The run's record, kept in its run's folder. */
  record?: string;
  /** A terminal observation budget, retained while its partial record lands. */
  budget?: { milliseconds: number; unreached: string[] };
  /** How many times the record was published on main, the first time included. */
  attempts?: number;
  /** The main the last attempt published it on. */
  base?: string;
  /** The landing check's last answer to a submission. */
  answer?: LandingAnswer;
  /** When the full check stopped following it: landed, withdrawn, already on main, or given up. */
  settled?: string;
};

/** Publication survives the slot's result and the next slot's deadline. */
export type BenchPublication = BenchRun & {
  record: string;
  /** A held queue entry the controller intends to withdraw and replace. */
  replacement?: { submitted: string; attempt: number; failed_on?: string };
  /** The reachable commit and attempt to enqueue or replay through the landing service. */
  prepared?: { commit: string; base: string; attempt: number };
};

/** The attempt in flight: its commit, when it began, its run's folder, and the benchmarks unit that measures (background.ts). */
export type Measuring = { commit: string; at: string; run: string; job?: Job };

/**
 * The nightly benchmarks from their slot until they run on the newest
 * `verified`, or a later nightly slot replaces them. `until` is the next
 * slot, which a due night can cross while waiting for a wide probe. `waiting`
 * is what holds them now, and `asked` when an attempt last did not start;
 * `measuring` is the attempt in flight, in its unit, which a controller that
 * restarts adopts by its name.
 */
export type BenchmarksDue = {
  since: string; until: string; waiting?: string; asked?: string;
  measuring?: Measuring;
  nestedDrain?: { unit: string; since: string; reported?: boolean; stopRequested?: boolean };
};

/**
 * A part's runs, and its records: each part records the kinds its own checks
 * hold, after its own green run. `waiting` names what holds a wide start.
 */
export type PartState = {
  last_run?: RunRecord; last_green?: RunRecord; records?: RecordsRun; waiting?: string; since?: string;
  last_reverted?: { culprit: string; revert: string };
};

/** A core search's green probe on main calls for one complete core verdict. */
export type CoreConfirmation = { commit: string; reason: "flaky" | "fixed-forward" };

/** One gate-tree user across controller restarts. The request owns the original commit and steps. */
/** `count-seed`: the explicit seeding of verified's native-count snapshot before a core run (service.ts `countBaseFor`). */
export type ActiveMeasurement = MeasurementJob & { owner: Part | "count-seed" | ProbeMeasurement };
export type ProbeMeasurement = {
  slot: string;
  base: string;
  reverts: string[];
  steps: string[];
  /** The red run's tooling file names and their names on the measured line. */
  names?: [string, string][];
};

/** Published with the corresponding culprit disposition, before external effects. */
export type CulpritAction = {
  culprit: string;
  queue?: { kind: "submit" | "withdraw"; revert: string; commit?: string };
  notice: {
    issues: number[];
    comment: string;
    task: string;
    inFlight?: number;
    needsTask: boolean;
  };
};

export type HeldCulpritAction = {
  culprit: string;
  main: string;
  hold: HoldExpectation;
  receipt: string;
  next: { commit: string } | { conflict: string };
};

const STATE_VERSION = 3;

/**
 * An open search: `start` pins its starting probe, whose adopted receipt
 * decides the search as a live finish would; `decision` is the tip at which
 * a proved culprit's reached steps are checked again after main moved past
 * the pin (either part), so a restart resumes that one recheck.
 */
type SearchProgress = { commit: string; run: string; probes: Record<string, Probe>;
  start?: string; decision?: string; reach?: Record<string, Reach[]> };

/**
 * A search bisect.ts asked for, under its request's key. Its probes run in
 * the wide lane, and it gets one measurement before it may yield again.
 */
type RequestedSearch = SearchProgress & { part: "wide"; request: string; probeNext?: true; displaced?: never };

/**
 * A culprit search bisect.ts asked for: the first commit after `green` on
 * main's first parents that turns `steps` red, through `red`. bisect.ts adds
 * and withdraws it; the controller answers it with `result` (a culprit, not
 * reproduced, or could not measure) and, with `revert`, reverts a proved
 * culprit (its `finding`) that is still on main, saying so in `reverted`.
 */
export type BisectRequest = { key: string; steps: string[]; green: string; red: string; revert?: true; asked: string;
  result?: string; at?: string; finding?: Finding; reverted?: string };

/** A request the controller still owes: its search, or the revert of the culprit it found. */
export const bisectDue = (request: BisectRequest): boolean =>
  !request.result || (request.revert === true && request.finding !== undefined && request.reverted === undefined);

/**
 * A step a wide run, or the core's count step, found red, while it stays
 * red: the newest red run, the last green commit to search from, its first
 * failing names (a count red's rows with their change), and the command
 * that follows it up: bisect.ts for a wide step, counting the rows at both
 * ends for the count step. `seen` holds every name its red runs have shown, and
 * `news` moves only when a name outside it appears: a watcher wakes on it alone.
 */
export type Red = { step: string; at: string; run: string; green: string | null; failing: string[]; count: number; rows?: string[];
  seen: string[]; news: string; command: string };

/** A core search can suspend a requested search and restore it with its receipts on completion. */
export type Searching = RequestedSearch | (SearchProgress & { part: "core"; displaced?: RequestedSearch; request?: never });

export type WidePassEvidence = GreenBoundary & { full_interop?: true };

export type State = {
  version: typeof STATE_VERSION;
  core: PartState & {
    confirmation?: CoreConfirmation;
    green_boundaries?: GreenBoundary[];
    /** A full core already answered the confirmation at this pin, whatever its verdict. */
    confirmation_attempted?: string;
    /** The last green core that ran every tooling test file: the daily mark and a tooling red's search start from it. */
    tooling_complete?: RunRecord;
    /** The newest core whose count step passed: a count red is counted by hand from it. */
    counts_passed?: string;
  };
  wide: PartState & {
    /** Step and subject PASS evidence from the latest completed wide run, retained across holds. */
    last_completed?: WidePassEvidence;
    /** Verified pin whose owed wide has the next eligible turn over an ordinary stale core. */
    postponed_for_verified?: string;
    /** A confirmation used the postponement, so the owed wide also precedes later confirmations. */
    postponed_by_confirmation?: true;
  };
  culprits: Culprit[];
  withheld_records?: WithheldRecord[];
  /** A completed family owns its landing even after its recording unit ends. */
  record_families?: Record<string, FamilyPublication>;
  bisects?: BisectRequest[];
  reds?: Red[];
  probes: ProbeRecord[];
  measurement?: ActiveMeasurement;
  /** An interrupted search can replay its exact probes, including fresh proof runs. */
  searching?: Searching;
  culpritAction?: CulpritAction;
  /** A verified fallback can preserve this intent without interpreting it. */
  heldCulpritAction?: HeldCulpritAction;
  /**
   * The last nightly benchmark attempt that ran, or the night that ended
   * without one, and what came of it: `measured` only when nts-bench kept a
   * run record of `commit`, and `slower` its rows slower than their own best
   * (bench.ts).
   */
  bench?: BenchRun;
  /** Latest measured record's publication, retained until a newer measurement has its own record. */
  bench_publication?: BenchPublication;
  /** The nightly benchmarks while they are due (service.ts's runBenchmarks). */
  benchmarks_due?: BenchmarksDue;
  /** A night missed its record: order benchmark starts first until a record is measured. */
  benchmarks_overdue?: boolean;
  /** When the benchmarks last answered the nightly slot (schedule.ts's dueNightly). */
  nightly?: string;
  /** The last commit `verified` was pushed at, and when a push last failed. */
  pushed?: string;
  push_failed_at?: string;
  /** Open tasks and retained answers, newest last. Only answered rows expire. */
  tasks: TaskRecord[];
  /** Published report sequence, retained even after its answered row expires. */
  task_sequence: number;
  /** Monotonic retention boundary; a stale writer cannot restore expired history. */
  task_history_since?: string;
  now?: Doing;
};

export function emptyState(): State {
  return { version: STATE_VERSION, core: {}, wide: {}, culprits: [], probes: [], tasks: [], task_sequence: 0 };
}

export function readState(file: string, required = false): State {
  // Import the v1 controller's last publication only before the current path exists.
  // Keep the v2 path for v3 so a v2 controller refuses the newer state by name.
  const legacy = basename(file) === 'state-v2.json' ? join(dirname(file), 'state.json') : file;
  let source = file, body: string;
  try { body = readFileSync(file, 'utf8'); }
  catch (error) {
    if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error;
    source = legacy;
    try { body = readFileSync(legacy, 'utf8'); }
    catch (error) {
      if (!required && (error as NodeJS.ErrnoException).code === 'ENOENT') return emptyState();
      throw error;
    }
  }
  const value = JSON.parse(body) as Omit<State,'version'|'tasks'|'task_sequence'> & { version: number; records?: RecordsRun; task_sequence?: number; tasks?: Array<TaskRecord | Omit<TaskRecord,'id'|'sequence'>> };
  assertStateVersion(value,STATE_VERSION,source);
  if (value.version !== 1 && value.version !== 2 && value.version !== STATE_VERSION) throw new Error(`${source}: unknown state version ${String(value.version)}`);
  // One records run for both parts, from before each part kept its own: it was the core's.
  const { records, ...rest } = value;
  if (records && !rest.core?.records) rest.core = { ...rest.core, records };
  // Fixed daytime slots no longer decide wide eligibility.
  if (rest.wide) delete (rest.wide as PartState & { slot?: string }).slot;
  // The count the cycle kept, from before the count had a timer and a file of its own.
  delete (rest as { count?: unknown }).count;
  // A wide search the controller started by itself, and its evidence, before wide reds were a person's to search.
  if (rest.searching?.part === "wide" && !rest.searching.request) delete rest.searching;
  if (rest.searching?.displaced && !rest.searching.displaced.request) delete rest.searching.displaced;
  if (rest.wide) for (const key of ["green_boundaries", "search_base"]) delete (rest.wide as Record<string, unknown>)[key];
  for (const bench of [rest.bench, rest.bench_publication]) if (bench?.coverage !== undefined && bench.coverage !== null) {
    try { bench.coverage = parseCoverage(bench.coverage); }
    catch (error) { throw new Error(`${source}: invalid benchmark own-best coverage`, { cause: error }); }
  }
  if (value.version < STATE_VERSION && rest.bench?.record) {
    const { commit, at, run, result, measured, budget, record } = rest.bench;
    rest.bench_publication = { ...rest.bench, record };
    rest.bench = { commit, at, run, result, measured, outcome: "record", submitted: null, ...(budget ? { budget } : {}) };
  }
  const migrated = emptyState(), tasks = migrated.tasks;
  for (const row of rest.tasks ?? []) {
    if (value.version === 1) tasks.push(newTask(migrated,row.at,row.line));
    else {
      tasks.push(row as TaskRecord);
    }
  }
  validateTasks(tasks,value.version === 1 ? migrated.task_sequence : rest.task_sequence!,source);
  // A due slot after an unmeasured night already owes the benchmark start,
  // including state written before this marker existed. Explicit choices stay.
  if (rest.benchmarks_overdue === undefined && rest.benchmarks_due && rest.bench && !rest.bench.measured) rest.benchmarks_overdue = true;
  return { ...emptyState(), ...rest, version: STATE_VERSION, tasks, task_sequence: value.version === 1 ? migrated.task_sequence : rest.task_sequence! };
}

export type TaskAnswer = { issue: number; reason?: never } | { reason: string; issue?: never };
export type TaskRecord = { id: string; sequence: number; at: string; line: string; answer?: TaskAnswer & { at: string } };
/** Human acknowledgement history; unanswered work has no age or count ceiling. */
export const ANSWER_RETENTION_MS = 30 * 24 * 60 * 60_000;

const taskId = (at: string, line: string, sequence: number) => createHash('sha256').update(JSON.stringify([at,line,sequence])).digest('hex').slice(0,16);
const validAnswer = (answer: TaskAnswer) => (answer.issue !== undefined) !== (answer.reason !== undefined)
  && (answer.issue !== undefined ? Number.isSafeInteger(answer.issue) && answer.issue > 0 : typeof answer.reason === 'string' && !!answer.reason.trim());
function validateTasks(tasks: readonly TaskRecord[], sequence: number, file: string): void {
  if (!Number.isSafeInteger(sequence) || sequence < 0) throw Error(`${file}: invalid task sequence`);
  const ids = new Set<string>(), sequences = new Set<number>();
  for (const task of tasks) {
    if (!task || typeof task.at !== 'string' || !Number.isFinite(Date.parse(task.at)) || typeof task.line !== 'string' || !task.line.trim()
      || !Number.isSafeInteger(task.sequence) || task.sequence <= 0 || task.sequence > sequence || task.id !== taskId(task.at,task.line,task.sequence)
      || ids.has(task.id) || sequences.has(task.sequence)) throw Error(`${file}: invalid task immutable identity`);
    if (task.answer !== undefined && (!task.answer || !validAnswer(task.answer) || typeof task.answer.at !== 'string' || !Number.isFinite(Date.parse(task.answer.at)))) throw Error(`${file}: invalid task answer`);
    ids.add(task.id); sequences.add(task.sequence);
  }
}

export function newTask(state: State, at: string, line: string): TaskRecord {
  if (!Number.isFinite(Date.parse(at)) || !line.trim()) throw Error('invalid task timestamp or text');
  const sequence = state.task_sequence + 1;
  if (!Number.isSafeInteger(sequence)) throw Error('task sequence is exhausted');
  const id = taskId(at,line,sequence);
  if (state.tasks.some(task => task.id === id)) throw Error('task identity collision');
  state.task_sequence = sequence;
  return { id, sequence, at, line };
}

/** Pure retention decision from the cycle's supplied wall clock. */
export function retainTaskHistory(state: State, now: Date): void {
  const since = new Date(now.getTime() - ANSWER_RETENTION_MS).toISOString();
  state.task_history_since = state.task_history_since && state.task_history_since > since ? state.task_history_since : since;
  state.tasks = state.tasks.filter(task => !task.answer || task.answer.at >= state.task_history_since!);
}

/** `ask`: bisect.ts's write, which adds and withdraws requests; the controller's only answers them. */
export function writeState(file: string, state: State, requests: "ask" | "answer" = "answer"): void {
  withStateWrite(file,STATE_VERSION,() => {
    assertStateVersion(state,STATE_VERSION,file);
    if (state.version !== STATE_VERSION) throw Error(`${file}: refusing controller publication with state version ${state.version}`);
    validateTasks(state.tasks,state.task_sequence,file);
    const current = existsSync(file) ? readState(file) : emptyState();
    for (const row of state.withheld_records ?? []) {
      const owner = current.withheld_records?.find(prior => prior.culprit === row.culprit && prior.shard === row.shard)?.issue;
      if (row.issue === undefined && owner !== undefined) row.issue = owner;
    }
    const persisted = new Map(current.tasks.map(task => [task.id, task]));
    const proposed = new Map(state.tasks.map(task => [task.id, task]));
    // Progress publication cannot delete reports. Only the supplied retention
    // boundary may remove an answered row, and unanswered rows always remain.
    for (const task of current.tasks) if (!proposed.has(task.id)) proposed.set(task.id,task);
    const retained: TaskRecord[] = [];
    for (const task of proposed.values()) {
      const previous = persisted.get(task.id);
      // Every published sequence at or below the high-water was already seen.
      // Missing now means its answered history expired, even if this snapshot
      // predates its answer. Only genuinely new reports can pass that boundary.
      if (!previous && task.sequence <= current.task_sequence) continue;
      if (previous && (previous.at !== task.at || previous.line !== task.line || previous.sequence !== task.sequence)) throw Error(`${file}: task ${task.id} changed its immutable identity`);
      if (previous?.answer) {
        if (task.answer && (task.answer.at !== previous.answer.at || task.answer.issue !== previous.answer.issue || task.answer.reason !== previous.answer.reason)) throw Error(`${file}: task ${task.id} has conflicting answers`);
        task.answer = previous.answer;
      }
      retained.push(task);
    }
    state.tasks = retained.sort((a,b)=>a.sequence-b.sequence);
    state.task_sequence = Math.max(state.task_sequence,current.task_sequence);
    if (current.task_history_since && (!state.task_history_since || current.task_history_since > state.task_history_since)) state.task_history_since = current.task_history_since;
    if (state.task_history_since) state.tasks = state.tasks.filter(task => !task.answer || task.answer.at >= state.task_history_since!);
    if (requests === "answer") {
      if (current.bisects) {
        const answers = new Map(state.bisects?.map(request => [request.key, request]));
        // An answered request goes with the task history of the same age.
        state.bisects = current.bisects.map(asked => answerBisect(asked, answers.get(asked.key)))
          .filter(request => !request.at || !state.task_history_since || request.at >= state.task_history_since);
      } else delete state.bisects;
    }
    durableRecord(file,state);
  });
}

/**
 * A request as the file holds it, with the controller's answer to it. The
 * asker owns the ask (steps, green, red, revert, asked) and the file's wins;
 * the controller owns the answer (result, at, finding, reverted), which
 * applies only to the same ask: a retry is a new ask, and an answer to the
 * older one is dropped. The controller's own object is updated in place, so
 * a search still running answers the request as it now stands.
 */
function answerBisect(asked: BisectRequest, mine: BisectRequest | undefined): BisectRequest {
  if (!mine) return asked;
  const same = mine.asked === asked.asked, { result, at, finding, reverted } = mine;
  for (const key of Object.keys(mine)) delete (mine as Record<string, unknown>)[key];
  const { result: _result, at: _at, finding: _finding, reverted: _reverted, ...ask } = asked;
  return Object.assign(mine, ask, same ? { ...(result !== undefined ? { result } : {}), ...(at !== undefined ? { at } : {}),
    ...(finding !== undefined ? { finding } : {}), ...(reverted !== undefined ? { reverted } : {}) } : {});
}

/**
 * bisect.ts's request: asking again for the same steps, green and red
 * returns the one already asked. Asking with --revert adds the revert to it,
 * and a search that could not measure is tried again. A count step is
 * refused with the command that counts its rows.
 */
export function askBisect(file: string, ask: Pick<BisectRequest, "steps" | "green" | "red" | "revert">, now: Date): BisectRequest {
  const steps = [...new Set(ask.steps)].sort();
  const key = createHash("sha256").update(JSON.stringify([steps, ask.green, ask.red])).digest("hex").slice(0, 12);
  return withStateWrite(file, STATE_VERSION, () => {
    const state = readState(file, true), known = state.bisects?.find(request => request.key === key);
    // A count is deterministic and takes no lock: its rows are counted by hand at both ends, never searched.
    if (steps.includes(NATIVE_COUNTS)) throw Error(`no search for ${NATIVE_COUNTS}: count its rows at both ends instead: ${
      state.reds?.find(red => red.step === NATIVE_COUNTS)?.command ?? "at <green> and at <red>: target/release/nts-bench --count <case>..."}`);
    if (known) {
      const retry = known.result?.startsWith("could not measure") === true, upgrade = ask.revert === true && !known.revert;
      if (retry) {
        delete known.result; delete known.at; delete known.finding; delete known.reverted;
        known.asked = now.toISOString();
      }
      if (upgrade) known.revert = true;
      if (retry || upgrade) writeState(file, state, "ask");
      return known;
    }
    const request: BisectRequest = { ...ask, key, steps, asked: now.toISOString() };
    (state.bisects ??= []).push(request);
    writeState(file, state, "ask");
    return request;
  });
}

export function withdrawBisect(file: string, key: string): boolean {
  return withStateWrite(file, STATE_VERSION, () => {
    const state = readState(file, true), left = state.bisects?.filter(request => request.key !== key) ?? [];
    if (left.length === (state.bisects?.length ?? 0)) return false;
    state.bisects = left;
    writeState(file, state, "ask");
    return true;
  });
}

/** A narrow writer shares the state flock, never the controller's lifetime lock. */
export function answerTask(file: string, id: string, answer: TaskAnswer, now: Date): TaskRecord {
  if (!/^[0-9a-f]{16}$/.test(id)) throw Error(`invalid task id ${JSON.stringify(id)}`);
  if (!validAnswer(answer)) throw Error('a task answer needs a positive issue or a nonempty reason');
  return withStateWrite(file,STATE_VERSION,() => {
    if (!existsSync(file) || (JSON.parse(readFileSync(file,'utf8')) as {version?:number}).version !== STATE_VERSION) throw Error(`task answers wait for the controller to adopt state version ${STATE_VERSION}`);
    const state = readState(file), task = state.tasks.find(task => task.id === id);
    if (!task) throw Error(`unknown task ${id}`);
    if (task.answer) {
      if (task.answer.issue !== answer.issue || task.answer.reason !== answer.reason) throw Error(`task ${id} was already answered`);
      return task;
    }
    task.answer = {...answer, at: now.toISOString()};
    if (answer.issue !== undefined) for (const row of state.withheld_records ?? []) {
      if (row.task === id && row.issue === undefined) row.issue = answer.issue;
    }
    retainTaskHistory(state,now);
    writeState(file,state);
    return task;
  });
}

/** What a count found, and when. The hourly survey also records its first observation. */
export type CountRecord = { at: string; first_at?: string; verdict: string; lines: string[] };

/** The count's own file, as the last count wrote it; null before the first. */
export function readCount(file: string): CountRecord | null {
  return existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) as CountRecord : null;
}

/** Written whole and renamed into place, as the state is. */
export function writeCount(file: string, count: CountRecord): void {
  mkdirSync(dirname(file), { recursive: true });
  const partial = `${file}.${process.pid}.partial`;
  writeFileSync(partial, JSON.stringify(count, null, 2) + "\n");
  renameSync(partial, file);
}

/** A composition's cache key: the base commit and the culprits taken out of it. */
export const probeKey = (base: string, reverts: readonly string[]): string => [base, ...reverts].join("-");
