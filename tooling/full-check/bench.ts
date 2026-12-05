// The nightly benchmarks (docs/workflow.md, Benchmarks): after the nightly
// wide steps, nts-bench measures `verified`, on CPU 4 with its sibling idle,
// through the shared measurement lock. The session queues at full-check
// priority and takes memory and the CPU mutex together. The session's
// observation budget bounds that wait. Other EX_TEMPFAIL refusals leave the
// benchmarks due and retain their log and reason.
//
// The run is background work (background.ts): the benchmarks unit measures in
// the bench tree, a tree of its own at verified, on that tree's own code --
// which nothing changes while it measures. The controller builds nts-bench and nts in
// that tree's exclusive release target at verified and copies both binaries
// and their Cargo dep-info into the run's folder. nts-bench keeps every run
// itself: it writes one immutable record under results/benchmarks/runs/,
// renders full.md and commits the two as a results-only commit on the tree's
// HEAD, verified. That commit does not land: main's renderer and results move
// on while a run measures, and a commit on verified is refused once they have.
// The unit keeps the run's record in its run's folder (measureJob), and the
// controller publishes it on the newest main with main's own renderer
// (run-record.ts publish, publishAt), submits that results-only commit, and
// follows it as it follows records.
import { spawnSync } from "node:child_process";
import { closeSync, existsSync, openSync, readFileSync, rmSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { nodePin } from "../bootstrap/node.ts";
import type { HOST_OBSERVATION_ENVIRONMENT } from "../gate/host-observations.ts";
import { nodeToolchain } from "../gate/toolchain.ts";
import { candidateCommand } from "../landing/candidate-environment.ts";
import { launcherEnvironment } from "../landing/run.ts";
import { parseRun, results, strippedResults } from "../bench/run-record.ts";
import { durableBytes } from "../gate/durable-record.ts";
import { writeOutcome } from "./background.ts";
import { assertMeasurementDrained, BENCH_BUDGET_WAITING, observedStatus, readMeasurementExit, readMeasurementUnit, recoverSession, recoveryJournal, SESSION_JOURNAL, SESSION_OUTCOME } from "./bench-session.ts";
import { Git } from "./git.ts";
import { OWN_BEST_REGRESSION } from '../bench/own-best-marker.ts';

const SESSION = fileURLToPath(new URL("./bench-session.ts", import.meta.url));

/**
 * with-lock.sh's exit for a run it does not start (EX_TEMPFAIL), and
 * nts-bench's when the reserved core is busy as it starts: nothing ran.
 */
export const NOT_ADMITTED_EXIT = 75;

/** One attempt at the benchmarks: not admitted, and why; or admitted, with the run's exit status. */
export type SessionBudget = { milliseconds: number; unreached: string[] };
export type BenchAttempt = { admitted: false; reason: string; budget?: SessionBudget }
  | { admitted: true; status: number | null; wrapperStatus?: number; oom?: boolean; budget?: SessionBudget; record?: string };
/** Measure in `tree`, keeping the output in `run`. */
export type Bench = (tree: string, run: string) => BenchAttempt;

export const RESULTS_SUBJECT = "results: retain benchmark run ";
/** The page nts-bench renders from the newest complete run. */
export const FULL_MD = "results/benchmarks/full.md";
/** Where a tree keeps its run records. */
export const RUNS = "results/benchmarks/runs";

/**
 * The production benchmark, in a tree with that tree's own tools: the
 * session's memory, reserved in the ledger at the full check's priority by
 * what earlier sessions held, in the scheduling history `history`, together
 * with the reserved core. The session supervisor owns the measurement unit,
 * the observation budget and recovery of a durable partial record.
 */
type LaunchBenchmark = (args: string[], cwd: string, output: number) => number;
const launchBenchmark: LaunchBenchmark = (args, cwd, out) => {
  const stopped = spawnSync(process.execPath, args, { cwd, stdio: ["ignore", out, out] });
  if (stopped.error) throw stopped.error;
  return observedStatus(stopped.status, stopped.signal);
};
export function benchWithLock(binary: string, history: string, ownerUnit: string, launch = launchBenchmark): Bench {
  return (tree, run) => {
    const log = join(run, "bench.log");
    const outcome = join(run, SESSION_OUTCOME), journal = join(run, SESSION_JOURNAL);
    if (existsSync(journal)) throw new Error("recover the previous benchmark journal before starting another attempt");
    rmSync(outcome, { force: true });
    const out = openSync(log, "a");
    let wrapperStatus: number;
    try {
      wrapperStatus = launch([SESSION, tree, run, binary, history, ownerUnit], tree, out);
    } finally { closeSync(out); }
    const attempt = readSessionOutcome(run);
    if (attempt?.admitted && attempt.wrapperStatus !== undefined) return { ...attempt, wrapperStatus };
    assertMeasurementDrained(run);
    const recovered = recoverLostBenchmark(tree, run);
    const budget = recovered?.budget ?? attempt?.budget;
    if (!recovered?.admitted && (wrapperStatus === NOT_ADMITTED_EXIT || budget)) {
      const reason = recovered?.reason ?? admission(readFileSync(log, "utf8"));
      return { admitted: false, reason, ...(budget ? { budget } : {}) };
    }
    const exit = recovered ? undefined : readMeasurementExit(journal);
    return { admitted: true, status: recovered?.status ?? exit?.status ?? null, wrapperStatus,
      ...(recovered?.oom || exit?.oom ? { oom: true } : {}), ...(budget ? { budget } : {}),
      ...(recovered?.record ? { record: recovered.record } : {}) };
  };
}

function readSessionOutcome(run: string): BenchAttempt | undefined {
  const outcome = join(run, SESSION_OUTCOME);
  if (!existsSync(outcome)) return;
  try { return JSON.parse(readFileSync(outcome, "utf8")) as BenchAttempt; }
  catch (error) {
    console.error(`benchmark session outcome ${outcome} could not be read:`, error);
    return undefined;
  }
}

/** Called after both units have drained, while the measurement checkout
 * still contains any ordinary JSON the producer sealed before it stopped. */
export function recoverLostBenchmark(tree: string, run: string, observed?: BenchmarkResult): BenchmarkResult | null {
  let journal: string;
  try { journal = recoveryJournal(run); }
  catch (error) { return { admitted: true, status: observed?.status ?? null, none: `benchmark journal could not be identified: ${error}` }; }
  const previous = readSessionOutcome(run);
  const measurement = readMeasurementUnit(run);
  const priorBudget = observed?.budget ?? previous?.budget;
  const budgetMs = priorBudget?.milliseconds ?? (measurement?.budgetExpired ? measurement.budgetMs : undefined);
  const budget = budgetMs === undefined ? undefined : { milliseconds: budgetMs, unreached: priorBudget?.unreached ?? [] };
  const exit = readMeasurementExit(journal);
  const status = exit?.status ?? observed?.status ?? (previous?.admitted && previous.wrapperStatus !== undefined ? previous.status : null);
  const oom = observed?.oom || (previous?.admitted && previous.oom) || exit?.oom ? { oom: true } : {};
  if (!existsSync(journal)) return budget
    ? { admitted: false, status, ...oom, reason: BENCH_BUDGET_WAITING, budget }
    : null;
  try {
    const retainUnreached = observed?.admitted === true && !observed.record && journal !== join(run, SESSION_JOURNAL);
    const { record, unreached } = recoverSession(tree, journal, { status, ...oom, ...(budgetMs === undefined ? {} : { budgetMs }) }, retainUnreached);
    return { admitted: true, status, ...oom, budget: budget && { ...budget, unreached },
      ...(record ? { record } : { none: observed?.none ?? "the journal has no completed rows" }) };
  } catch (error) {
    return { admitted: true, status, ...oom, budget, none: `benchmark prefix could not be retained: ${error}` };
  }
}

/** Why a run was not admitted, from its log: the last line with-lock.sh or nts-bench gave for it. */
export function admission(log: string): string {
  return log.split("\n").filter(line => /^(with-lock|not admitted): /.test(line)).at(-1) ?? `exit ${NOT_ADMITTED_EXIT}, and the log says no more`;
}

/**
 * The results-only commit on `base` at the tree's HEAD -- nts-bench's on
 * verified, or run-record.ts publish's on main -- or why there is none.
 * Anything but run records and full.md is refused.
 */
export function resultsCommit(tree: Git, base: string): { commit: string } | { none: string } {
  const head = tree.run(["rev-parse", "HEAD"]);
  if (head === base) return { none: "nts-bench committed no run record" };
  if (tree.commit(`${head}^`) !== base || !tree.subject(head).startsWith(RESULTS_SUBJECT)) {
    return { none: `the tree's HEAD ${head.slice(0, 12)} is not a results commit on ${base.slice(0, 12)}` };
  }
  const paths = tree.run(["diff", "--name-only", base, head]).split("\n").filter(Boolean);
  const stray = paths.filter(path => path !== FULL_MD && !(path.startsWith(`${RUNS}/`) && /^[^/]+\.json$/.test(path.slice(RUNS.length + 1))));
  return stray.length ? { none: `the results commit also changes ${stray.join(", ")}` } : { commit: head };
}

/** Cases where a backend regresses against every established comparator. */
export function slowerRows(fullMd: string): string[] {
  return fullMd.split("\n").filter(line => line.startsWith("|") && line.includes(OWN_BEST_REGRESSION))
    .map(line => line.split("|")[1]!.trim()).filter(Boolean);
}

/** Assess the named nightly record using the exact history its publisher used. */
export function benchmarkVerdict(tree: Git, commit: string, record: string) {
  const named = `${RUNS}/${basename(record)}`;
  const read = (path: string) => {
    const run = parseRun(JSON.parse(tree.output(["show", `${commit}:${path}`])));
    if (run.purpose || basename(path) !== run.id + ".json") throw new Error(`benchmark record identity disagrees with ${path}`);
    return run;
  };
  const current = read(named);
  const history = tree.output(["ls-tree", "-r", "--name-only", "-z", commit, "--", RUNS]).split("\0")
    .filter(path => path.endsWith(".json") && path !== named).map(read);
  const model = results(history, current)!;
  const stripped = strippedResults(history, current);
  const slower = [...new Set([...model.rows, ...(stripped?.rows ?? [])]
    .filter(row => Object.values(row.backends).some(backend => backend.slowerThanBest))
    .map(row => row.row.name))];
  return { coverage: model.coverage, slower };
}

/** The benchmarks unit's work, as its command line gives it (service.ts's parseOptions, --benchmarks). */
export type MeasureJob = {
  /** The commit it measures: verified, where its tree is. */
  commit: string;
  /** Its run's folder: its logs, its nts-bench, the run's record and its outcome. */
  run: string;
  /** nts-bench, built at that commit. */
  bench: string;
  /** The scheduling history the session's memory is reserved by, and its peak added to. */
  history: string;
  outcome: string;
};

/** The measurement outcome alongside the containing wrapper's status. */
export type MeasureOutcome = { admitted: boolean; reason?: string; record?: string; none?: string; oom?: boolean; budget?: SessionBudget;
  /** The observed payload exit, null if unavailable and absent on older job outcomes. */
  payloadStatus?: number | null };
export type BenchmarkResult = MeasureOutcome & { status: number | null };

/**
 * The benchmarks unit's work, in its own tree at the commit it measures: the
 * attempt (`bench`), and then, as its last act, its outcome. An interrupted
 * session keeps its sealed prefix directly in the run's folder. An ordinary run that kept
 * a record leaves a copy of it, the bytes nts-bench committed, in the run's
 * folder, which the controller publishes from once the tree is at main.
 */
export function measureJob(tree: string, job: MeasureJob, bench: Bench): void {
  const attempt = bench(tree, job.run);
  if (!attempt.admitted) { writeOutcome<MeasureOutcome>(job.outcome, { status: NOT_ADMITTED_EXIT, admitted: false, reason: attempt.reason, ...(attempt.budget ? { budget: attempt.budget } : {}) }); return; }
  const budget = attempt.budget ? { budget: attempt.budget } : {};
  const status = attempt.wrapperStatus ?? attempt.status;
  if (status === null) throw new Error("benchmark unit has no supervisor exit to record");
  const end = { status, payloadStatus: attempt.status, admitted: true, ...budget, ...(attempt.oom ? { oom: true } : {}) };
  if (attempt.record) {
    const record = join(job.run, basename(attempt.record));
    if (record !== attempt.record) durableBytes(record, readFileSync(attempt.record));
    writeOutcome<MeasureOutcome>(job.outcome, { ...end, record });
    return;
  }
  const git = new Git(tree), found = resultsCommit(git, job.commit);
  if ("none" in found) { writeOutcome<MeasureOutcome>(job.outcome, { ...end, none: found.none }); return; }
  const records = git.run(["diff", "--name-only", job.commit, found.commit, "--", RUNS]).split("\n").filter(Boolean);
  if (records.length !== 1) {
    writeOutcome<MeasureOutcome>(job.outcome, { ...end, none: `the results commit ${found.commit.slice(0, 12)} holds ${records.length} run records, not one` });
    return;
  }
  const record = join(job.run, basename(records[0]!));
  durableBytes(record, git.output(["show", `${found.commit}:${records[0]}`]));
  writeOutcome<MeasureOutcome>(job.outcome, { ...end, record });
}

/** main's own run-record.ts publish of `record` in `tree`, which is at main; its output goes to `log`. */
export type Publisher = (tree: string, record: string, log: string) => { status: number; output: string };

/**
 * main's own tooling/bench/run-record.ts publish <tree> <record> commit, in
 * the gate's canonical environment with main's own Node, as main's own
 * record-pending.ts --apply runs (records.ts's applyRecords): it renders
 * full.md with main's renderer from main's runs and this one, and commits the
 * two on main. Its output goes to `log`, whose folder also holds its run's
 * temporary folder while it runs.
 */
export function publishRecord(tree: string, record: string, log: string, options: {
  nodeInstallations?: string;
  env?: NodeJS.ProcessEnv;
  owned?: Readonly<Record<(typeof HOST_OBSERVATION_ENVIRONMENT)[number], string>>;
} = {}): { status: number; output: string } {
  const script = join(tree, "tooling/bench/run-record.ts");
  if (!existsSync(script)) return { status: 2, output: "no tooling/bench/run-record.ts at main" };
  const selected = nodeToolchain(nodePin(tree), launcherEnvironment(options.env ?? process.env), options.nodeInstallations);
  const out = openSync(log, "w");
  let r: ReturnType<typeof candidateCommand>;
  try {
    r = candidateCommand(selected.node, {
      tree, run: join(dirname(log), "publish"), owned: options.owned ?? {}, command: [selected.node, script, "publish", tree, record, "commit"], discardTemporary: true,
    }, selected.env, { output: out });
  } finally { closeSync(out); }
  const output = readFileSync(log, "utf8");
  return { status: r.status ?? 1, output: r.error ? `${output}\n${r.error.message}\n` : output };
}

export type Published =
  | { kind: "committed"; commit: string }
  | { kind: "none" }
  | { kind: "failed"; why: string };

/**
 * A run's record published on `main`, the newest: `git`'s tree set up there
 * by `checkout`, `publish` run in it, and what it committed held to a
 * results-only commit on main. `none` when it committed nothing: main has the
 * record and its page already.
 */
export function publishAt(git: Git, main: string, checkout: (commit: string) => void, publish: (tree: string) => { status: number; output: string }): Published {
  checkout(main);
  const head = git.run(["rev-parse", "HEAD"]);
  if (head !== main) throw new Error(`the bench tree is at ${head.slice(0, 12)}, not main's ${main.slice(0, 12)}`);
  const { status } = publish(git.cwd);
  if (status !== 0) return { kind: "failed", why: `exited ${status}` };
  if (git.run(["rev-parse", "HEAD"]) === main) return { kind: "none" };
  const found = resultsCommit(git, main);
  return "none" in found ? { kind: "failed", why: found.none } : { kind: "committed", commit: found.commit };
}
