// A heavy job's admission outside any gate step: an agent's census run by
// hand, a benchmark tool, the full check's hourly count. It waits its turn in
// the machine's line (live-admission.ts), registers as a started job so the
// starts after it count what it is still expected to take, and on its end
// adds the most it held to its key's history (step-scheduling.ts), which is
// how its next run's growth is known. Nothing is reserved or held for it.
//
// A job started inside another (JOB_ENV in its environment: a gate step's
// tools, an admit.ts command, what a landing's build job starts) starts at
// once. Its remaining growth belongs to the started job that measures it.
//
// It is measured as its owner's process tree: the anonymous and shared
// memory its processes map, workers in scopes of their own included, since a
// scope does not change a process's parent. A job that has a cgroup of its
// own (admit.ts's job slice) names it instead.
import { Worker } from "node:worker_threads";
import { CgroupDeparted, hostObservations, hostObservationEnvironment, HostObservationError, type HostObservations } from "./host-observations.ts";
import { admitLive, attachNested, gib, JOB_ENV, jobCharge, leaveStarted, lineDir, newJobId, ParentClaimError, processIdentity, STARTED_VERSION, writeStarted, type JobMeasure, type JointAdmission, type PendingStart, type StartForecast } from "./live-admission.ts";
import { historyFile, KEY, machinePeaks, possibleJobPeak, readCostHistory, shareHistory, writeCostHistory } from "./step-scheduling.ts";
import { priorityOf, rankForOom, type Priority } from "./ranks.ts";
import { newWorkerTerminal, workerDrainClock, workerLifecycle } from "./worker-lifecycle.ts";
import { registerCommandCloser } from "../differential/command-entry/main.ts";

/** A job admitted outside any step: its key in the scheduling history, and what it is, in words. */
export type JobRequest = { key: string; what: string };

/** A started job's handle. `release` ends it once; `closed` settles when its sampler has drained. */
export type JobAdmission = {
  id: string;
  /** True inside another job: its started entry holds this job's growth. */
  inherited: boolean;
  /** What its children inherit (JOB_ENV), already set in the environment it was given. */
  env: Record<string, string>;
  release(): void;
  closed: Promise<void>;
};

const SAMPLER = new URL("./memory-watch.ts", import.meta.url);

/**
 * Samples `measure` on a thread of this process (memory-watch.ts): a job that
 * blocks in a child process is sampled all the same. Given its started job
 * (`publish`), the thread says beside its entry the most it has held so far
 * as that grows (memory-watch.ts). `stop` ends it and returns the most it saw.
 */
export function samplePeak(measure: JobMeasure, key: string, env: NodeJS.ProcessEnv, report: (line: string) => void,
  publish?: { dir: string; id: string }): { current(): number; stop(): number; closed: Promise<void> } {
  const cell = new BigInt64Array(new SharedArrayBuffer(8));
  const terminal = newWorkerTerminal();
  let lifecycle: ReturnType<typeof workerLifecycle> | undefined, fixtureFailure: Error | undefined;
  try {
    // The file-backed sampler owns its flags. Eval modes and parent preloads
    // describe the caller, and cannot be applied to this Worker entry.
    const worker = new Worker(SAMPLER, { execArgv: [], workerData: { measure, peak: cell.buffer, terminal: terminal.buffer, observations: hostObservationEnvironment(env), ...(publish ? { publish } : {}) } });
    lifecycle = workerLifecycle(worker, `memory: ${key} sampler`, report, workerDrainClock(env), terminal);
    worker.postMessage({ kind: "start" });
    // A sampler that fails leaves the job less measured, never stopped.
    worker.on("error", error => { if (error instanceof Error && error.name === "HostObservationError") fixtureFailure = error; });
  } catch (error) { if (error instanceof HostObservationError) throw error; report(`memory: ${key} sampler did not start: ${String(error)}`); }
  return {
    closed: lifecycle?.closed ?? Promise.resolve(),
    /** The most the sampler has seen so far. */
    current: () => Number(Atomics.load(cell, 0)),
    stop() {
      try {
        if (fixtureFailure) throw fixtureFailure;
        // Its own last sample: a job shorter than the sampler's interval is measured by it.
        let last = 0;
        try { last = jobCharge(measure, hostObservations(env)); }
        catch (error) { if (error instanceof HostObservationError && !(error instanceof CgroupDeparted)) throw error; }
        return Math.max(last, Number(Atomics.load(cell, 0)));
      } finally { lifecycle?.stop(); }
    },
  };
}

const checkKey = (key: string): void => {
  if (!KEY.test(key)) throw new TypeError(`memory: a job's key is lower-case words joined by hyphens, not ${JSON.stringify(key)}`);
};

/**
 * What admission forecasts `key` to hold at most, from `env`'s history, else
 * from the largest peak a history its line names holds (step-scheduling.ts's
 * `admissionPeaks`), with the histories it was borrowed from; a null peak when
 * no history has measured the key. A peak above the memory of the machine the
 * job runs on (`host`, the caller's observations: a history's environment
 * names no machine) is no forecast (`possibleJobPeak`).
 */
export function keyForecast(key: string, env: NodeJS.ProcessEnv, host: Pick<HostObservations, "memory">): StartForecast {
  checkKey(key);
  const file = historyFile(env), history = readCostHistory(file, () => {});
  if (history.invalidHistory) throw Error(history.invalidHistory);
  const found = machinePeaks(file, history, lineDir(env)).job(key, host.memory().totalBytes);
  return { peakBytes: found?.peak ?? null, borrowed: found?.borrowed ?? [] };
}

/** The peak admission forecasts for `key` in `env` (`keyForecast`), or null when no history has measured it. */
export const keyPeak = (key: string, env: NodeJS.ProcessEnv, host: Pick<HostObservations, "memory">): number | null => keyForecast(key, env, host).peakBytes;

/**
 * Adds `peak` to `key`'s history in `env`, and names that history in `env`'s
 * line; a warning when either could not be done, or when the peak is above the
 * memory of the machine the job ran on (`host`, the observations its sampler
 * read), which no job can have held (`possibleJobPeak`).
 */
export function recordJobPeak(key: string, peak: number, env: NodeJS.ProcessEnv, host: Pick<HostObservations, "memory">): string | undefined {
  const machine = host.memory().totalBytes;
  if (!possibleJobPeak(peak, machine)) return `${gib(peak)} is above the machine's ${gib(machine)}: no job can have held it`;
  const file = historyFile(env);
  return writeCostHistory(file, { jobs: [{ key, peak }] }) ?? shareHistory(lineDir(env), file);
}

/**
 * The entry a job registers once its start is decided, with its forecast
 * (`keyForecast`), less what only the start knows: its commit adds the
 * `LineStart`, its place and the time it started.
 */
export function startedEntry(id: string, request: JobRequest, rank: Priority, measure: JobMeasure, forecast: StartForecast): PendingStart {
  const owner = processIdentity(process.pid);
  if (owner === null) throw new Error("this process has no identity in /proc");
  return { version: STARTED_VERSION, id, rank, what: request.what, key: request.key, owner, measure, peakBytes: forecast.peakBytes, toCome: null,
    ...(forecast.borrowed.length ? { borrowed: { [request.key]: forecast.borrowed } } : {}) };
}

/**
 * Waits for this job's turn in the line and registers it; the job runs once
 * this resolves. Its environment (`options.env`, this process's by default)
 * names the line, the history and the rank (PRIORITY_ENV), and gains JOB_ENV
 * until the job is released, so the processes it starts run inside it.
 */
export async function admitJob(request: JobRequest,
  options: { env?: NodeJS.ProcessEnv; signal?: AbortSignal; report?: (line: string) => void; measure?: JobMeasure; joint?: JointAdmission } = {}): Promise<JobAdmission> {
  const env = options.env ?? process.env;
  const report = options.report ?? (line => process.stderr.write(`${line}\n`));
  checkKey(request.key);
  const inside = env[JOB_ENV];
  const rank = priorityOf(env), dir = lineDir(env), host = hostObservations(env);
  const forecast = keyForecast(request.key, env, host);
  const measure = options.measure ?? { tree: process.pid };
  if (inside !== undefined) {
    try {
      const claim = await attachNested(dir, inside, { what: request.what, key: request.key, measure, peakBytes: forecast.peakBytes }, options.signal);
      if (!claim) return { id: inside, inherited: true, env: {}, release: () => {}, closed: Promise.resolve() };
      let finish!: () => void;
      const closed = new Promise<void>(resolve => { finish = resolve; });
      let released = false;
      const release = () => {
        if (released) return;
        released = true;
        void claim.release().catch(error => report(`memory: ${request.what}: ${String(error)}`)).finally(finish);
      };
      const unregister = registerCommandCloser("nested admission " + request.key, { close: release, closed: () => closed });
      void closed.then(unregister);
      return { id: inside, inherited: true, env: {}, release, closed };
    } catch (error) {
      if (!(error instanceof ParentClaimError)) throw error;
      report(`memory: ${request.what}: ${error.message}; waiting in its own line`);
      delete env[JOB_ENV];
    }
  }
  rankForOom(rank, report);
  const id = newJobId(dir), entry = startedEntry(id, request, rank, measure, forecast);
  await admitLive({ rank, what: request.what, dir, host, key: request.key, id, report, forecast, commit: start => writeStarted(dir, { ...entry, ...start }),
    ...(options.signal ? { signal: options.signal } : {}), ...(options.joint ? { joint: options.joint } : {}) });
  let sampler: ReturnType<typeof samplePeak>;
  try { sampler = samplePeak(measure, request.key, env, report, { dir, id }); }
  catch (error) { leaveStarted(dir, id); throw error; }
  const before = env[JOB_ENV];
  env[JOB_ENV] = id;
  let released = false;
  const release = () => {
    // A second call does nothing: the peak goes to the history once.
    if (released) return;
    released = true;
    let peak = 0;
    try { peak = sampler.stop(); }
    finally {
      leaveStarted(dir, id);
      if (env[JOB_ENV] === id) { if (before === undefined) delete env[JOB_ENV]; else env[JOB_ENV] = before; }
    }
    if (peak <= 0) return;
    const warning = recordJobPeak(request.key, peak, env, host);
    if (warning) report(`memory: ${request.key}'s peak is not in its history: ${warning}`);
  };
  const closed = sampler.closed;
  // Process-lifetime owners report sampler failure through its lifecycle.
  // Scoped owners still receive the rejection when they await this boundary.
  void closed.catch(() => {});
  const unregister = registerCommandCloser(`memory admission ${request.key}`, { close: release, closed: () => closed });
  void closed.then(unregister, unregister);
  return { id, inherited: false, env: { [JOB_ENV]: id }, release, closed };
}
