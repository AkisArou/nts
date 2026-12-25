import {registerCommandCloser,runAsCommand} from "../differential/command-entry/main.ts";
// The full check owns its run bound even when it measures an old runner.
//
// **The run is held when it stops progressing, never because it was slowed.**
// The bound (step-bound.ts's ProgressBound) samples the run's slice every
// second: its CPU (cpu.stat), the time its tasks were runnable while higher
// ranks had the CPUs (cpu.pressure), its runner's waits in its run's own line
// (live-admission.ts's lineWait: a step start waiting for room), and its
// runner's step lifecycle (run-lifecycle.ts). Its line waits and CPU lost to
// other work spend nothing. The run is held when it has
// stalled -- neither run, been runnable nor waited -- for its stall bound;
// when no step has run, started or finished for its lifecycle bound, outside
// its waits and lost CPU, which catches a spinner no step bounds; or when it has used its
// CPU bound, the backstop a slowed run cannot reach. There is no wall bound:
// every wait it excuses ends when the started work it waits on ends, and
// that work has its own bound.
//
// **A disk wait is named, never excused.** A temporary request of the run's
// that waits for disk (admission.ts's TemporaryAdmission.acquire) is recorded
// in the disk capacity's waits; the bound reads the record whose owner runs in
// the run's slice, keeps it in the receipt, and a held reason says how much of
// the stall it took and which holders the last disk census measured for the
// wait's filesystem, matched by its floor anchor. Meanwhile main's code here
// reclaims the approved kinds on that filesystem with the machine's pool, and
// the wait's report names what it removed and kept. The space may never
// return on its own, so the wait spends the stall bound.
//
// **The bound starts when the run's command is in its slice.** The run's
// scope says so with a byte on READY_FD, written just before it execs the
// command; the measurement's own setup (its slice, and the scope it asks the
// user manager for) is not the run's. That setup has its own hang bound
// (MEASUREMENT_SETUP_HANG_MS on the host's clock), and a setup that ends
// without the run holds it with the stage it reached.
//
// **The run competes at the rank its controller names** (ranks.ts): the full
// check's own, or a culprit search's for a probe. Its slice takes that rank's
// CPU weight, its processes that rank's OOM score (`placeForOom`: a probe
// starts inside the full check's unit, at its score), and its line waits
// are read at that rank.
//
// **The controller admits the run** (live-admission.ts) before its slice
// exists: it waits in the machine's line at the run's rank, so a candidate
// whose own code predates live admission is admitted by this code, whatever
// its own does. Its start registers the run in the machine's line as one
// started job under its kind's key (`full-check-<label>`), so the starts after
// it count its growth still to come: the key's measured peak less what the
// run holds, measured as the controller's process tree until the run's slice
// exists and as that slice after. Once the run's own line holds a gate run
// that says what it waits to start, the entry publishes the smaller of that
// and what the run's own line counts still to come with the step it waits to
// start (live-admission.ts's `nestedRunForecast`), so the line is not held
// behind the peak of steps that have ended (`publishNested`). The run's peak joins the key's history when
// it ends (job-admission.ts). The candidate's own line is its run folder's (`runLedger`,
// set by measure.ts as an owned value, which no candidate's canonical
// environment counts as an experiment): stale files of the machine's line can
// never hold it, its steps count only its own growth, and its waits there are
// read for the bound. A test's owned NTS_MEMORY_LEDGER stands for both.
// Once the run's slice exists, its own line names the run's entry as the one
// it runs inside (live-admission.ts's `writeLineParent`), so a disk wait of
// the run's own code holds back and resumes the run's growth in the machine's
// line; the file goes when the controller unregisters the run. What it measured is kept
// in the run folder while it runs (MEASUREMENT_PROGRESS), for
// `service.ts --status`.
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { readFileSync, renameSync, statSync, writeFileSync } from "node:fs";
import { isAbsolute, join } from "node:path";
import type { Readable, Writable } from "node:stream";

import { requireOwnUnit, startBoundSlice } from "../gate/scopes/bound-slice.ts";
import { cgroupDrainBudget, populated, waitForEmptyCgroup } from "../gate/scopes/step-scope.ts";
import { settleToolingSliceDeparture, stopToolingSlice, toolingSlice, toolingSliceDeparture } from "../gate/tooling-slice.ts";
import { HOST_OBSERVATIONS, HostObservationError, hostObservations } from "../gate/host-observations.ts";
import { FIXTURE_ENVIRONMENT } from "../gate/cache-environment.ts";
import { durableBytes } from "../gate/durable-record.ts";
import { candidateExitReceipt } from "../landing/candidate-environment.ts";
import { launcherEnvironment } from "../landing/run.ts";
import { HostStateError } from "../gate/host-state.ts";
import { ToolingInstrumentError } from "../gate/step-result.ts";
import { admitLive, alive, decideStart, enteredAt, gib, jobCharge, jobGrowth, leaveStarted, LINE_DIR, LINE_ENV, lineWait, liveObservation, nestedRunForecaster, processIdentity, readLine, readStarted, removeLineParent, writeLineParent, writeStarted, type AdmissionObservation, type LineWait, type NestedForecast, type ProcessIdentity } from "../gate/live-admission.ts";
import { keyForecast, recordJobPeak, samplePeak, startedEntry } from "../gate/job-admission.ts";
import { historyFile, KEY, shareHistory } from "../gate/step-scheduling.ts";
import { placeForOom, PRIORITIES, rankOfSlice, type Priority } from "../gate/ranks.ts";
import { ProgressBound, progressSummary, type CpuSample, type ProgressState, type StepLifecycle } from "../gate/step-bound.ts";
import { readRunLifecycle } from "../gate/run-lifecycle.ts";
import { DISK_CAPACITY, DiskCapacity, type TemporaryDiskWait } from "../gate/disk-capacity.ts";
import { describeFullCheckDiskWait, observedDiskWait, readDiskCensus, waitAnchor, waitReclaimer, type DiskCensus, type ReportedDiskWait } from "./disk-census.ts";


export const MEASUREMENT_HOLD = "measurement-hold.txt";
/** `--disk-reclaim=` value naming the machine's own pool; only the production controller passes it (service.ts). */
export const MACHINE_DISK_RECLAIM = "machine";

/** The machine's pool is reclaimed only by readings of the machine's own disks:
 * under a fixture marker or supplied host observations it is refused by name,
 * before the supervisor observes or removes anything. */
export function assertReclaimHost(reclaimCapability: string | undefined, env: NodeJS.ProcessEnv, key: string): void {
  if (reclaimCapability === MACHINE_DISK_RECLAIM && (env[FIXTURE_ENVIRONMENT] !== undefined || env[HOST_OBSERVATIONS] !== undefined)) {
    throw new Error(`full check ${key}: the machine's disk pool cannot be reclaimed under supplied host observations; name a capability`);
  }
}
export const MEASUREMENT_INTERRUPTION = "measurement-interruption.txt";
export const MEASUREMENT_INTERRUPTED_STATUS = 125;
export const MEASUREMENT_PROGRESS = "measurement-progress.json";
const SAMPLE_MS = 1000;
const RECEIPT_MS = 5000;
/** How long the user manager may take to start the run's scope once asked. */
export const MEASUREMENT_SETUP_HANG_MS = 30_000;
/** The scope's descriptor for its readiness byte, closed before the command runs. */
const READY_FD = 9;

/** The line a measured run's own code waits in: one of its own, in its run folder (an older candidate's ledger). */
export const runLedger = (run: string) => join(run, "ledger");

/**
 * A run's wait in its own line (a step start that waits for room), with the
 * reason that line's decision gives it now (`decideStart` on the waiting
 * step): the available memory, the landing's kept headroom and the started
 * jobs' growth it counts, naming the job counted most by its largest step.
 * Absent when the decision would start it at this reading.
 */
export type RunWait = LineWait & { kind: "memory"; reason?: string };

/**
 * The wait in the run's own line `own` of a process in its slice `group`,
 * and why it waits by `observe` (`RunWait`), or null. `cgroupOf` reads a
 * waiter's cgroup, and `isAlive` whether a waiter's process still runs.
 */
export function runLineWait(own: string, group: string, observe: () => AdmissionObservation,
  cgroupOf?: (pid: number) => string | null, isAlive: (who: ProcessIdentity) => boolean = alive): RunWait | null {
  const found = lineWait(own, group, cgroupOf, isAlive);
  if (!found) return null;
  const line = readLine(own, isAlive), self = line.find(waiter => waiter.id === found.id);
  let reason: string | null = null;
  if (self) {
    try { reason = decideStart(self, line, observe()).reason; }
    catch (error) {
      if (!(error instanceof HostObservationError)) throw error;
      reason = `admission cannot read the machine: ${error.message}`;
    }
  }
  return { ...found, kind: "memory", ...(reason ? { reason } : {}) };
}

/**
 * The resume in the machine's line `line` of the run's entry `id` after a
 * disk wait of its own code (live-admission.ts's `resumeAfterDisk`), and why
 * it waits by `observe`, as `runLineWait` names a wait in the run's own line;
 * null when none waits.
 */
export function runResumeWait(line: string, id: string, observe: () => AdmissionObservation, isAlive: (who: ProcessIdentity) => boolean = alive): RunWait | null {
  const waiters = readLine(line, isAlive), self = waiters.find(waiter => waiter.resumes === id);
  if (!self) return null;
  let reason: string | null;
  try { reason = decideStart(self, waiters, observe()).reason; }
  catch (error) {
    if (!(error instanceof HostObservationError)) throw error;
    reason = `admission cannot read the machine: ${error.message}`;
  }
  return { id: self.id, what: self.what, rank: self.rank, since: new Date(enteredAt(self)).toISOString(), kind: "memory", ...(reason ? { reason } : {}) };
}

/** A run's bounds: stalled seconds; seconds with no step progress, or null for
 * a runner that publishes no lifecycle; and CPU seconds, or null when no
 * measured run gives its CPU a basis. */
export type RunBounds = { stall_s: number; lifecycle_s: number | null; cpu_s: number | null };

/** What a measurement has measured, kept up to date while it runs. */
export type MeasurementProgress = Omit<ProgressState, "expired"> & {
  version: 1; writer: ProcessIdentity; live: boolean; updated_at: string; bounds: RunBounds;
  /** The rank the run competes at; absent from a receipt an older measurement wrote. */
  rank?: Priority;
  /** The run slice's cgroup. */
  group: string;
  /** The run's wait in its own line, and since when this observer has seen it. */
  waiting: (RunWait & { observed_since: string }) | null;
  /** The run's disk wait (disk-capacity.ts) and since when this observer has seen it, and the stall it has taken; absent from an older receipt. */
  disk?: (ReportedDiskWait & { observed_since: string }) | null;
  disk_stalled_s?: number;
  held: string | null;
};

const finite = (value: unknown) => typeof value === "number" && Number.isFinite(value) && value >= 0;

/** A run's progress receipt, or null when it has none or it is not one. */
export function readMeasurementProgress(run: string): MeasurementProgress | null {
  let value: MeasurementProgress;
  try { value = JSON.parse(readFileSync(join(run, MEASUREMENT_PROGRESS), "utf8")) as MeasurementProgress; }
  catch { return null; }
  const optional = (bound: unknown) => bound === null || finite(bound);
  return value?.version === 1 && typeof value.live === "boolean" && [value.wall_s, value.cpu_s, value.stalled_s, value.cpu_lost_s, value.used_s, value.outside_s].every(finite)
    && finite(value.bounds?.stall_s) && optional(value.bounds.lifecycle_s) && optional(value.bounds.cpu_s) && typeof value.writer?.pid === "number" ? value : null;
}

/** Whether the measurement that wrote `progress` is still running. */
export function measuring(progress: MeasurementProgress, identify = processIdentity): boolean {
  if (!progress.live) return false;
  const now = identify(progress.writer.pid);
  return now !== null && now.boot === progress.writer.boot && now.start === progress.writer.start;
}

/** The reason a run stopped at a bound records; with the disk wait that took `disk.stalled_s` of its stall, the holders that disk wait named. */
export function runBoundReason(state: ProgressState, bounds: RunBounds, disk?: { wait: ReportedDiskWait; stalled_s: number }): string {
  const why = state.expired === "cpu_s" ? `used its CPU bound of ${bounds.cpu_s} cpu-s`
    : state.expired === "lifecycle_s" ? `made no step progress for its lifecycle bound of ${bounds.lifecycle_s} s: no step ran, started or finished for ${Math.round(state.outside_s)} s of its own time`
    : `made no progress outside waits for its stall bound of ${bounds.stall_s} s`;
  const named = disk && disk.stalled_s > 0 ? `; ${Math.round(disk.stalled_s)} s of its stall waiting for disk: ${describeFullCheckDiskWait(disk.wait)}` : "";
  return `full check run ${why}: ${progressSummary(state)}${named}`;
}

const positive = (value: number) => Number.isFinite(value) && value > 0;
const validBounds = (bounds: RunBounds) => positive(bounds.stall_s) && [bounds.lifecycle_s, bounds.cpu_s].every(bound => bound === null || positive(bound));

type MeasurementSample = {
  now: number;
  wallNow: number;
  cpu: CpuSample;
  wait: RunWait | null;
  disk: ReportedDiskWait | null;
  steps?: StepLifecycle;
};

/** Observe a ready scope. Time before the readiness byte belongs to setup. */
export class MeasurementBound {
  readonly #bounds: RunBounds;
  readonly #bound: ProgressBound;
  #state: ProgressState | undefined;
  #waiting: MeasurementProgress["waiting"] = null;
  #disk: NonNullable<MeasurementProgress["disk"]> | null = null;
  #lastDisk: ReportedDiskWait | null = null;
  #diskStalled = 0;

  constructor(bounds: RunBounds, startedMs: number) {
    this.#bounds = bounds;
    this.#bound = new ProgressBound({
      stall_s: bounds.stall_s,
      ...(bounds.lifecycle_s === null ? {} : { lifecycle_s: bounds.lifecycle_s }),
      ...(bounds.cpu_s === null ? {} : { cpu_s: bounds.cpu_s }),
    }, startedMs);
  }

  observe(sample: MeasurementSample): string | null {
    const { now, cpu, wait, disk, steps } = sample, observed_since = new Date(sample.wallNow).toISOString();
    const stalledBefore = this.#state?.stalled_s ?? 0;
    this.#state = this.#bound.observe(now, wait?.kind, cpu, steps);
    // Like a line wait, the interval belongs to the disk wait at its start.
    if (this.#disk) this.#diskStalled += this.#state.stalled_s - stalledBefore;
    const previousWait = this.#waiting;
    // The same wait keeps when it was first seen; why it waits is read anew.
    this.#waiting = wait === null ? null : { ...wait, observed_since: previousWait?.id === wait.id ? previousWait.observed_since : observed_since };
    this.#disk = disk === null ? null : { ...disk, observed_since: this.#disk?.id === disk.id ? this.#disk.observed_since : observed_since };
    if (disk) this.#lastDisk = disk;
    return this.#state.expired
      ? runBoundReason(this.#state, this.#bounds, this.#lastDisk ? { wait: this.#lastDisk, stalled_s: this.#diskStalled } : undefined)
      : null;
  }

  progress(identity: Pick<MeasurementProgress, "writer" | "rank" | "group" | "live" | "updated_at" | "held">): MeasurementProgress | null {
    if (!this.#state) return null;
    const { expired: _, ...state } = this.#state;
    return { version: 1, ...identity, bounds: this.#bounds, ...state, waiting: this.#waiting, disk: this.#disk, disk_stalled_s: this.#diskStalled };
  }
}

type ScopeExit = { code: number | null; signal: NodeJS.Signals | null };

/** Ready is observed by the pipe, and the setup deadline belongs only to that pipe. */
export async function scopeStatus(child:{
  once(event:"error",listener:(error:Error)=>void):unknown;
  once(event:"close",listener:(code:number|null,signal:NodeJS.Signals|null)=>void):unknown;
  kill(signal:NodeJS.Signals):boolean;
},ready:Pick<Readable,"once"|"resume">,fx:{
  now:()=>number;asked:number;
  onReady:()=>void;
  sample:()=>void;
  expired:()=>boolean;
  watch:(sample:()=>void)=>()=>void;
}):Promise<ScopeExit>{
  let running=false,timedOut=false;
  let stop=()=>{};
  try {
    return await new Promise<ScopeExit>((resolve,reject)=>{
      ready.once("data",()=>{
        if(timedOut)return;
        running=true;
        fx.onReady();
        fx.sample();
      });
      ready.resume();
      stop=fx.watch(()=>{
        if(fx.expired())return;
        if(running){fx.sample();return;}
        if(fx.now()-fx.asked<MEASUREMENT_SETUP_HANG_MS)return;
        timedOut=true;
        stop();
        reject(new HostStateError("tooling-setup",`the run's command did not reach its slice within ${MEASUREMENT_SETUP_HANG_MS / 1000} s of asking the user manager for its scope`));
        child.kill("SIGKILL");
      });
      child.once("error",reject);
      child.once("close",(code,signal)=>running||signal?resolve({code,signal})
        :reject(new ToolingInstrumentError("tooling-setup",`systemd-run ended (exit ${code}) before the run's command reached its slice`)));
    });
  } finally { stop(); }
}

export const measurementFailure=(stage:string,error:unknown):string=>
  `full check measurement ${stage === "running" ? "scope" : `setup, ${stage}`}: ${String(error)}`;

/** The key a measured run's peak is kept under in the scheduling history: one per run kind (its label). */
export const runKey = (label: string): string => {
  const key = `full-check-${label}`;
  if (!KEY.test(key)) throw new Error(`a full-check run's label is lower-case words joined by hyphens, not ${JSON.stringify(label)}`);
  return key;
};

async function measure(bounds: RunBounds, run: string, slice: string, rank: Priority, key: string, history: string,
  observations: NodeJS.ProcessEnv, censusFile: string | undefined, reclaimCapability: string | undefined, command: string[]): Promise<number> {
  if (!toolingSlice({ NTS_TOOLING_SLICE: slice }) || !isAbsolute(run) || !validBounds(bounds) || !PRIORITIES.includes(rank) || !KEY.test(key) || !command.length) {
    throw new Error("a full-check measurement needs a run, its own slice, positive bounds, a rank and a key");
  }
  const unit = `nts-full-check-measure-${randomUUID()}`;
  const env = { ...launcherEnvironment(), ...observations }, host = hostObservations(env);
  // The line this controller admits the run in, and the line the run's own code waits in.
  const ownedLine = env[LINE_ENV];
  if ((env[FIXTURE_ENVIRONMENT] !== undefined || env[HOST_OBSERVATIONS] !== undefined) && !ownedLine) {
    throw new Error(`fixture line capability missing: ${LINE_ENV}`);
  }
  const line = ownedLine ?? LINE_DIR, own = ownedLine ?? runLedger(run);
  assertReclaimHost(reclaimCapability, env, key);
  // Keep the supervisor's grants out of the candidate's launcher environment.
  // The run's history is named in the line it is admitted in: the candidate's
  // own code waits in a line of its own, so what its steps measured reaches
  // the machine's admission only through this name (step-scheduling.ts's
  // `shareHistory`). It names no machine: whether a peak is possible is
  // decided by the run's own observations (`host`).
  const historyEnv = { NTS_GATE_COSTS_DIR: history, [LINE_ENV]: line };
  const shared = shareHistory(line, historyFile(historyEnv));
  if (shared) console.error(`memory: ${shared}`);
  const writer = processIdentity(process.pid)!;
  // The run as the machine's line counts it once started.
  const what = `full check run ${run}`, id = randomUUID();
  const forecast = keyForecast(key, historyEnv, host);
  // Every rewrite keeps the place its start committed: a disk wait's resume rejoins the line there (live-admission.ts's `resumeAfterDisk`).
  let entry = startedEntry(id, { key, what }, rank, { tree: process.pid }, forecast);
  let registered = false, parented = false, sampler: ReturnType<typeof samplePeak> | undefined;
  const unregister = () => {
    let peak = 0;
    try { peak = sampler?.stop() ?? 0; }
    catch (error) {
      // Its last sample failed (a held run's slice is already stopped): what its thread saw stands.
      peak = sampler?.current() ?? 0;
      console.error(`full check run ${key}'s last sample failed, its peak is what its sampler saw: ${String(error)}`);
    }
    sampler = undefined;
    if (parented) { parented = false; removeLineParent(own); }
    if (registered) { registered = false; leaveStarted(line, id); }
    if (peak <= 0) return;
    const warning = recordJobPeak(key, peak, historyEnv, host);
    if (warning) console.error(`memory: ${key}'s peak is not in its history: ${warning}`);
  };
  const publish = (file: string, reason: string): boolean => {
    try { durableBytes(join(run, file), reason + "\n"); return true; }
    catch (error) { console.error(`full check measurement receipt ${file}:`, error); return false; }
  };
  let expired = false, held: string | null = null, holdWritten = false;
  const hold = (reason: string) => {
    console.error(reason);
    held = reason;
    holdWritten = publish(MEASUREMENT_HOLD, reason) || holdWritten;
  };
  const expire = (reason: string) => {
    if (expired) return;
    expired = true;
    hold(reason);
    try { stopToolingSlice(slice); }
    catch (error) { console.error("full check run bound could not stop its slice:", error); }
  };
  let group = "", written = -Infinity;
  // Made when the run's command is in its slice: until then nothing of the run exists to measure.
  let bound: MeasurementBound | undefined;
  const receipt = (live: boolean) => {
    if (!bound) return;
    const progress = bound.progress({ writer, live, updated_at: new Date(host.wallNow()).toISOString(), rank, group, held });
    if (!progress) return;
    try {
      const file = join(run, MEASUREMENT_PROGRESS);
      writeFileSync(`${file}.next`, JSON.stringify(progress) + "\n");
      renameSync(`${file}.next`, file);
    } catch (error) { console.error("full check progress receipt:", error); }
  };
  const cpu = (): CpuSample => ({ usageUsec: host.cgroupCpu(group).usageUsec, waitingUsec: host.cgroupPressure(group).resources.cpu.some.totalUsec });
  let lineFailure: string | undefined;
  // The wait named now holds until the next sample: in the run's own line, or
  // the run's resume after a disk wait in the machine's line, which a disk
  // wait of its own code waits in once the disk admits. A line that cannot be
  // read excuses nothing.
  const wait = (): RunWait | null => {
    try {
      const found = runLineWait(own, group, () => liveObservation(host, own))
        ?? (own === line ? null : runResumeWait(line, id, () => liveObservation(host, line)));
      lineFailure = undefined;
      return found;
    }
    catch (error) {
      const failure = `full check run bound cannot read its run's line: ${String(error)}`;
      if (failure !== lineFailure) console.error(failure);
      lineFailure = failure;
      return null;
    }
  };
  let capacity: DiskCapacity | undefined, diskFailure: string | undefined;
  let reportedDisk: ReportedDiskWait | null = null;
  type WaitEvidence = Pick<ReportedDiskWait, "census" | "censusSeen" | "unplaced" | "reclamation" | "unreclaimed">;
  const holderEvidence = new Map<string, WaitEvidence>();
  // While its candidate waits for disk, main's code here reclaims the approved
  // kinds on that filesystem with the capability its caller named: the
  // production controller names the machine's pool (MACHINE_DISK_RECLAIM);
  // the candidate's own capability names none (measure.ts's
  // candidateDiskCapacity). With none named, nothing reclaims, and the wait
  // says so.
  let machineDisk: DiskCapacity | undefined;
  const reclaimer = reclaimCapability === undefined ? undefined : waitReclaimer(() => machineDisk ??= new DiskCapacity({ host,
    env: { ...env, [DISK_CAPACITY]: reclaimCapability === MACHINE_DISK_RECLAIM ? undefined : reclaimCapability } }), host, line => console.error(line));
  const reclaim = (wait: TemporaryDiskWait, filesystem: string) => reclaimer?.(wait, filesystem);
  // Log every owned wait when it first appears. The oldest one supplies the
  // status line and the bound's current disk wait.
  const diskWait = (): ReportedDiskWait | null => {
    let found: TemporaryDiskWait[];
    try {
      capacity ??= new DiskCapacity({ env, host });
      found = capacity.diskWaits().filter(row => row.cgroup === group || row.cgroup.startsWith(`${group}/`))
        .sort((a,b) => a.since.localeCompare(b.since) || a.id.localeCompare(b.id));
      diskFailure = undefined;
    } catch (error) {
      const failure = `full check run bound cannot read the disk waits: ${String(error)}`;
      if (failure !== diskFailure) console.error(failure);
      diskFailure = failure;
      return null;
    }
    let census: DiskCensus | null | undefined;
    let anchors: Map<string, string> | undefined;
    // This boot's device-to-anchor mapping places a wait whose writer
    // predates recorded anchors; an unreadable mapping places none.
    const anchorOf = (device: string) => {
      if (!anchors) {
        anchors = new Map();
        try { for (const row of capacity!.filesystems()) anchors.set(row.device, row.mount); }
        catch (error) { console.error(`full check disk wait cannot map devices to disk floors: ${String(error)}`); }
      }
      return anchors.get(device);
    };
    for (const wait of found) {
      const placed = waitAnchor(wait, anchorOf);
      const filesystem = "anchor" in placed ? placed.anchor : wait.device ?? wait.path;
      const seen = holderEvidence.get(wait.id);
      const reclamation = reclaim(wait, filesystem);
      if (seen) {
        if (reclamation) seen.reclamation = reclamation;
        continue;
      }
      if (census === undefined) {
        census = null;
        try { if (censusFile) census = readDiskCensus(censusFile); }
        catch (error) { console.error(`full check disk wait cannot read its holder census: ${String(error)}`); }
      }
      const { census: row, censusSeen, unplaced } = observedDiskWait(wait, census, { anchorOf, now: host.wallNow() });
      const evidence: WaitEvidence = { census: row, censusSeen, unplaced, reclamation,
        ...(reclaimCapability === undefined ? { unreclaimed: "no reclaim capability" as const } : {}) };
      holderEvidence.set(wait.id, evidence);
      console.error(`full check disk wait: ${describeFullCheckDiskWait({ ...wait, ...evidence })}`);
    }
    const oldest = found[0];
    return oldest ? { ...oldest, ...holderEvidence.get(oldest.id) } : null;
  };
  // Before its runner publishes a lifecycle, no step has run: setup counts.
  const steps = (): StepLifecycle | undefined => {
    if (bounds.lifecycle_s === null) return undefined;
    const published = readRunLifecycle(run);
    return { events: published?.events ?? 0, running: published?.running.length ?? 0 };
  };
  // What the machine's line counts the run still to take, from what its own
  // line counts (see the header): republished when it moves by 64 MiB, or
  // when the figure that decides it changes.
  let nested: NestedForecast | undefined;
  const forecastNested = nestedRunForecaster(entry.peakBytes);
  const publishNested = () => {
    if (!registered || own === line) return;
    let next: NestedForecast;
    try {
      const inner = readStarted(own).filter(job => job.id !== id).map(job => {
        let charge = 0;
        try { charge = jobCharge(job.measure, host); } catch { /* gone as it was read: its whole forecast counts */ }
        return { growth: jobGrowth(job, charge), run: job.key === null, waiting: job.waiting };
      });
      // Refuted by the most it has been seen to hold, by these readings or its sampler's, not only by what it holds now.
      next = forecastNested(inner, host.cgroupCharge(group), sampler?.current() ?? 0);
    } catch (error) { next = { toCome: null, sumBytes: null, envelopeBytes: null, decided: "key", why: `its own line or slice cannot be read: ${String(error)}` }; }
    const moved = nested === undefined || next.decided !== nested.decided || (next.toCome !== null && nested.toCome !== null && Math.abs(next.toCome - nested.toCome) >= 64 * 2 ** 20);
    if (!moved) return;
    if (nested === undefined || (next.decided === "key") !== (nested.decided === "key")) console.error(`memory: the machine's line counts ${what} by ${next.decided === "key" ? "its key's peak" : `${gib(next.toCome!)} still to come`} (${next.why})`);
    // A failed write keeps the last figure and is tried again at the next sample: admission is otherwise unchanged.
    try { writeStarted(line, { ...entry, toCome: next.toCome, decided: next.decided }); nested = next; }
    catch (error) { console.error(`memory: the machine's line keeps ${what}'s last figure: ${String(error)}`); }
  };
  const sample = () => {
    if (!bound) return;
    publishNested();
    const now = host.now();
    const disk = diskWait(), changed = disk?.id !== reportedDisk?.id;
    const reason = bound.observe({ now, wait: wait(), cpu: cpu(), steps: steps(), disk, wallNow: host.wallNow() });
    reportedDisk = disk;
    if (reason) expire(reason);
    if (changed || expired || now - written >= RECEIPT_MS) { receipt(true); written = now; }
  };
  let acquired=false;
  let status = 124;
  let failed = false;
  let interruption: string | undefined;
  let remaining: (() => number) | undefined;
  const owned = () => ({ group, populated: () => populated(group) });
  const noticeDeparture = () => {
    interruption ??= `measurement slice ${slice} stopped before the measurement finished`;
  };
  const settleDeparture = async () => {
    if (acquired && await settleToolingSliceDeparture(slice, { ...owned(), remaining: remaining ??= cgroupDrainBudget(host.now) })) noticeDeparture();
    return interruption !== undefined;
  };
  const observe = () => {
    if (interruption) return;
    try { sample(); }
    catch (error) {
      const state = acquired ? toolingSliceDeparture(slice, undefined, owned()) : undefined;
      if (state === "stopped") noticeDeparture();
      else if (!state || state === "unavailable") expire(`full check run bound cannot observe its slice: ${String(error)}`);
    }
  };
  // The setup stage reached, which a setup that ends without the run names.
  let stage = "finding its own unit";
  const stop = () => {
    try { if (acquired) stopToolingSlice(slice); }
    catch (error) {
      failed = true;
      if (!expired) hold(`full check measurement cleanup: ${String(error)}`);
    }
  };
  const cancelled = new AbortController();
  const closed = Promise.withResolvers<void>();
  registerCommandCloser("full check measurement", {
    cancel: reason => {
      if (reason.kind !== "signal") return;
      interruption ??= `measurement supervisor received signal ${reason.signal}`;
      cancelled.abort(reason.signal);
      stop();
    },
    close: async () => {
      await closed.promise;
      // Raw-cost retention can see progress turn terminal as soon as the
      // writer leaves. Publish any contrary evidence before that transition.
      let terminal = expired || failed ? holdWritten : true;
      if (!expired && !failed && interruption) {
        console.error(`full check measurement interrupted: ${interruption}`);
        terminal = publish(MEASUREMENT_INTERRUPTION, interruption);
      }
      if (terminal) receipt(false);
    },
  });
  try {
    const owner = requireOwnUnit();
    // The run starts when the machine's line lets it, before anything of it exists.
    stage = "waiting in the memory line";
    // Its start counts what the line's started jobs are still expected to
    // take, and registers the run, under the line's lock, as one of them.
    await admitLive({ rank, what, dir: line, host, key, id, self: writer, alive, signal: cancelled.signal, report: message => console.error(message), forecast,
      commit: place => { entry = { ...entry, place }; writeStarted(line, entry); registered = true; } });
    // The measurement competes for CPU at its rank, and the scope's processes,
    // this one's children, are killed in that rank's turn (ranks.ts).
    stage = `starting its slice ${slice}`;
    group = startBoundSlice(slice,owner,{rank});acquired=true;
    // From now on the run is its slice: its entry names it, and its sampler measures it.
    stage = "measuring its slice";
    entry = { ...entry, measure: { cgroup: group } };
    writeStarted(line, entry);
    // The run's own line runs inside this entry: a disk wait of the run's own
    // code pauses and resumes it here, in the machine's line (live-admission.ts's
    // `outermostJob`). A file a crash leaves names an entry that no longer claims.
    if (own !== line) { writeLineParent(own, { line, id }); parented = true; }
    sampler = samplePeak({ cgroup: group }, key, env, message => console.error(message), { dir: line, id });
    stage = "placing its OOM score";
    placeForOom(rankOfSlice(slice) ?? rank, line => console.error(line));
    stage = `starting the run's scope ${unit}`;
    // Observe and relay the candidate's receipt. Preserve its tree lock.
    const inherited: (number | "inherit" | "pipe" | null)[] = process.env.NTS_GATE_LOCK_FD === "8"
      ? ["inherit", "inherit", "inherit", "pipe", null, null, null, null, 8] : ["inherit", "inherit", "inherit"];
    const stdio: (number | "inherit" | "pipe" | null)[] = [...inherited, ...Array<null>(READY_FD - inherited.length).fill(null), "pipe"];
    // The scope's process says it is in the slice, then becomes the command,
    // whose exit status and signals are its own.
    // The setup bound counts from asking, the spawn itself included.
    const asked = host.now();
    const child = spawn("systemd-run", ["--user", "--scope", "--collect", "--quiet", "--expand-environment=no",
      `--unit=${unit}`, `--slice=${slice}`, "--property=TimeoutStopSec=5s",
      `--property=BindsTo=${owner}`, `--property=After=${owner}`,
      "--", "sh", "-c", `printf r >&${READY_FD}; exec ${READY_FD}>&-; exec "$@"`, "sh", ...command], { stdio });
    const ready = (child.stdio as readonly (Readable | Writable | null | undefined)[])[READY_FD] as Readable;
    let candidate = "";
    (child.stdio[3] as Readable | null | undefined)?.setEncoding("utf8").on("data", (text: string) => { candidate += text; });
    const exit = await scopeStatus(child,ready,{
      now:()=>host.now(),asked,expired:()=>expired,
      onReady:()=>{
        bound = new MeasurementBound(bounds, host.now()); stage = "running";
      },
      sample:observe,
      watch:tick=>{const timer=setInterval(tick,SAMPLE_MS);return ()=>clearInterval(timer);},
    });
    status = exit.code ?? 1;
    const signal = exit.signal ?? (candidate ? candidateExitReceipt(candidate).signal : null);
    if (signal) interruption ??= `measurement scope ${unit}.scope ended by signal ${signal}${bound ? "" : " before reporting readiness"}`;
    if (candidate) writeFileSync(3, candidate);
    remaining = cgroupDrainBudget(host.now);
    if (!expired && !interruption) {
      try { sample(); }
      catch (error) {
        if (!await settleDeparture()) expire(`full check run bound cannot observe its slice: ${String(error)}`);
      }
    }
    // The candidate process owns resolution services. Give them time to
    // observe its exit and publish their cleanup before removing the slice.
    if (!expired && !interruption) {
      await waitForEmptyCgroup(() => interruption ? 0 : populated(group), undefined, remaining);
      if (!interruption) await settleDeparture();
    }
  } catch (error) {
    if (!expired && !interruption && !await settleDeparture()) {
      failed = true;
      hold(measurementFailure(stage,error));
    }
  } finally {
    try {
      // Sampled before its slice is stopped: the slice's charge is the run's.
      unregister();
      stop();
    } finally {
      closed.resolve();
    }
  }
  // 124 is reserved for a held measurement if its receipt could not be written.
  if (expired || failed) return 124;
  if (interruption) return MEASUREMENT_INTERRUPTED_STATUS;
  return status === 124 || status === MEASUREMENT_INTERRUPTED_STATUS ? 1 : status;
}

runAsCommand(import.meta.url,async()=>{
  const [, , stall, lifecycle, cpu, run, slice, rank, key, historyArgument, ...command] = process.argv;
  const optional = (value: string | undefined) => value === "none" ? null : Number(value);
  try {
    const history = historyArgument?.startsWith("--history=") ? historyArgument.slice("--history=".length) : "";
    if (!isAbsolute(history)) throw new Error(`full check ${key}: missing or invalid --history=<absolute directory>`);
    if (!statSync(history, { throwIfNoEntry: false })?.isDirectory()) throw new Error(`full check ${key} scheduling history ${history}: directory unavailable`);
    const observations = command[0]?.startsWith("--observations=")
      ? JSON.parse(command.shift()!.slice("--observations=".length)) as NodeJS.ProcessEnv : {};
    const censusFile = command[0]?.startsWith("--disk-census=") ? command.shift()!.slice("--disk-census=".length) : undefined;
    if (censusFile !== undefined && !isAbsolute(censusFile)) throw Error(`full check ${key}: invalid disk census path`);
    const reclaimCapability = command[0]?.startsWith("--disk-reclaim=") ? command.shift()!.slice("--disk-reclaim=".length) : undefined;
    if (reclaimCapability !== undefined && reclaimCapability !== MACHINE_DISK_RECLAIM && !isAbsolute(reclaimCapability)) {
      throw Error(`full check ${key}: invalid disk reclaim capability`);
    }
    process.exitCode = await measure({ stall_s: Number(stall), lifecycle_s: optional(lifecycle), cpu_s: optional(cpu) },
      run!, slice!, rank as Priority, key!, history, observations, censusFile, reclaimCapability, command);
  }
  catch (error) { console.error(error); process.exitCode = 1; }
});
