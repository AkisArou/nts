import {registerCommandCloser,runAsCommand} from "../differential/command-entry/main.ts";
// The full check owns its run bound even when it measures an old runner.
//
// **The run is held when it stops progressing, never because it was slowed.**
// The bound (step-bound.ts's ProgressBound) samples the run's slice every
// second: its CPU (cpu.stat), the time its tasks were runnable while higher
// ranks had the CPUs (cpu.pressure), its waits in the machine's memory ledger
// (memory-ledger.ts's ledgerWait), and its runner's step lifecycle
// (run-lifecycle.ts). Its ledger waits and CPU lost to other work spend
// nothing. A wait is its own request, one that could fit were every admitted
// job to end, or a yield to higher-ranked requests the ledger's decision
// would not admit even were the run gone, which wait on other work's memory;
// a yield to one that waits on the run's own memory is no wait, nor is a
// request that waits for memory nobody reserved. The run is held when it has
// stalled -- neither run, been runnable nor waited -- for its stall bound;
// when no step has run, started or finished for its lifecycle bound, outside
// its waits and lost CPU, which catches a spinner no step bounds; or when it has used its
// CPU bound, the backstop a slowed run cannot reach. There is no wall bound:
// every wait it excuses ends when the admitted work it waits on ends, and
// that work has its own bound.
//
// **A disk wait is named, never excused.** A temporary request of the run's
// that waits for disk (admission.ts's TemporaryAdmission.acquire) is recorded
// in the disk capacity's waits; the bound reads the record whose owner runs in
// the run's slice, keeps it in the receipt, and a held reason says how much of
// the stall it took and who holds the disk. What holds it, a pool tree's build
// promise, may never end on its own, so the wait spends the stall bound.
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
// starts inside the full check's unit, at its score), and its ledger waits
// are read at that rank.
//
// **The controller admits the run** (live-admission.ts) before its slice
// exists: it waits in the machine's line at the run's rank, so a candidate
// whose own code predates live admission is admitted by this code, whatever
// its own does. The candidate's own ledger is its run folder's
// (`runLedger`, set by measure.ts as an owned value, which no candidate's
// canonical environment counts as an experiment): stale files of the
// machine's ledgers can never hold it, and its own waits there are read for
// the bound. A test's owned NTS_MEMORY_LEDGER stands for both. What it measured is kept
// in the run folder while it runs (MEASUREMENT_PROGRESS), for
// `service.ts --status`.
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { readFileSync, renameSync, writeFileSync } from "node:fs";
import { isAbsolute, join } from "node:path";
import type { Readable, Writable } from "node:stream";

import { requireOwnUnit, startBoundSlice } from "../gate/scopes/bound-slice.ts";
import { cgroupDrainBudget, populated, waitForEmptyCgroup } from "../gate/scopes/step-scope.ts";
import { settleToolingSliceDeparture, stopToolingSlice, toolingSlice, toolingSliceDeparture } from "../gate/tooling-slice.ts";
import { HOST_OBSERVATIONS, hostObservations } from "../gate/host-observations.ts";
import { FIXTURE_ENVIRONMENT } from "../gate/cache-environment.ts";
import { durableBytes } from "../gate/durable-record.ts";
import { candidateExitReceipt } from "../landing/candidate-environment.ts";
import { HostStateError } from "../gate/host-state.ts";
import { ToolingInstrumentError } from "../gate/step-result.ts";
import { alive, LEDGER_DIR, LEDGER_ENV, ledgerGrowth, ledgerWait, placeForOom, PRIORITIES, processIdentity, type LedgerWait, type Priority, type ProcessIdentity } from "../gate/memory-ledger.ts";
import { admitLive, trialSample, TrialFollow } from "../gate/live-admission.ts";
import { keepRankSlices } from "../gate/rank-slices.ts";
import { ProgressBound, progressSummary, type CpuSample, type ProgressState, type StepLifecycle } from "../gate/step-bound.ts";
import { readRunLifecycle } from "../gate/run-lifecycle.ts";
import { DiskCapacity, describeDiskWait, type TemporaryDiskWait } from "../gate/disk-capacity.ts";


export const MEASUREMENT_HOLD = "measurement-hold.txt";
export const MEASUREMENT_INTERRUPTION = "measurement-interruption.txt";
export const MEASUREMENT_INTERRUPTED_STATUS = 125;
export const MEASUREMENT_PROGRESS = "measurement-progress.json";
const SAMPLE_MS = 1000;
const RECEIPT_MS = 5000;
/** How long the user manager may take to start the run's scope once asked. */
export const MEASUREMENT_SETUP_HANG_MS = 30_000;
/** The scope's descriptor for its readiness byte, closed before the command runs. */
const READY_FD = 9;

/** The ledger a measured run's own code reserves in: one of its own, in its run folder. */
export const runLedger = (run: string) => join(run, "ledger");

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
  /** The run's ledger wait: its own request and what is queued ahead of it, or the request it yields to; and since when this observer has seen it. */
  waiting: (LedgerWait & { observed_since: string }) | null;
  /** The run's disk wait (disk-capacity.ts) and since when this observer has seen it, and the stall it has taken; absent from an older receipt. */
  disk?: (TemporaryDiskWait & { observed_since: string }) | null;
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
export function runBoundReason(state: ProgressState, bounds: RunBounds, disk?: { wait: TemporaryDiskWait; stalled_s: number }): string {
  const why = state.expired === "cpu_s" ? `used its CPU bound of ${bounds.cpu_s} cpu-s`
    : state.expired === "lifecycle_s" ? `made no step progress for its lifecycle bound of ${bounds.lifecycle_s} s: no step ran, started or finished for ${Math.round(state.outside_s)} s of its own time`
    : `made no progress outside waits for its stall bound of ${bounds.stall_s} s`;
  const named = disk && disk.stalled_s > 0 ? `; ${Math.round(disk.stalled_s)} s of its stall waiting for disk: ${describeDiskWait(disk.wait)}` : "";
  return `full check run ${why}: ${progressSummary(state)}${named}`;
}

const positive = (value: number) => Number.isFinite(value) && value > 0;
const validBounds = (bounds: RunBounds) => positive(bounds.stall_s) && [bounds.lifecycle_s, bounds.cpu_s].every(bound => bound === null || positive(bound));

type MeasurementSample = {
  now: number;
  wallNow: number;
  cpu: CpuSample;
  wait: LedgerWait | null;
  disk: TemporaryDiskWait | null;
  steps?: StepLifecycle;
};

/** Observe a ready scope. Time before the readiness byte belongs to setup. */
export class MeasurementBound {
  readonly #bounds: RunBounds;
  readonly #bound: ProgressBound;
  #state: ProgressState | undefined;
  #waiting: MeasurementProgress["waiting"] = null;
  #disk: NonNullable<MeasurementProgress["disk"]> | null = null;
  #lastDisk: TemporaryDiskWait | null = null;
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
    // Like a ledger wait, the interval belongs to the disk wait at its start.
    if (this.#disk) this.#diskStalled += this.#state.stalled_s - stalledBefore;
    const previousWait = this.#waiting;
    this.#waiting = wait === null ? null : previousWait?.kind === wait.kind && previousWait.id === wait.id
      && previousWait.behind?.id === wait.behind?.id ? previousWait : { ...wait, observed_since };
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

async function measure(bounds: RunBounds, run: string, slice: string, rank: Priority, command: string[]): Promise<number> {
  if (!toolingSlice({ NTS_TOOLING_SLICE: slice }) || !isAbsolute(run) || !validBounds(bounds) || !PRIORITIES.includes(rank) || !command.length) {
    throw new Error("a full-check measurement needs a run, its own slice, positive bounds and a rank");
  }
  const unit = `nts-full-check-measure-${randomUUID()}`;
  const env = process.env, host = hostObservations(env);
  // The line this controller admits the run in, and the ledger the run's own code reserves in.
  const ownedLedger = env[LEDGER_ENV];
  if ((env[FIXTURE_ENVIRONMENT] !== undefined || env[HOST_OBSERVATIONS] !== undefined) && !ownedLedger) {
    throw new Error(`fixture memory ledger capability missing: ${LEDGER_ENV}`);
  }
  const line = ownedLedger ?? LEDGER_DIR, ledger = ownedLedger ?? runLedger(run);
  const writer = processIdentity(process.pid)!;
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
  let ledgerFailure: string | undefined;
  // The wait named now holds until the next sample. A ledger that cannot be
  // read excuses nothing.
  const wait = (): LedgerWait | null => {
    try { const found = ledgerWait(ledger, group, rank, env); ledgerFailure = undefined; return found; }
    catch (error) {
      const failure = `full check run bound cannot read the memory ledger: ${String(error)}`;
      if (failure !== ledgerFailure) console.error(failure);
      ledgerFailure = failure;
      return null;
    }
  };
  let capacity: DiskCapacity | undefined, diskFailure: string | undefined;
  // The waiting disk request whose owner runs in the run's slice. Unreadable
  // waits name nothing, and excuse nothing either way.
  const diskWait = (): TemporaryDiskWait | null => {
    try {
      capacity ??= new DiskCapacity({ env, host });
      const found = capacity.diskWaits().find(row => row.cgroup === group || row.cgroup.startsWith(`${group}/`)) ?? null;
      diskFailure = undefined; return found;
    } catch (error) {
      const failure = `full check run bound cannot read the disk waits: ${String(error)}`;
      if (failure !== diskFailure) console.error(failure);
      diskFailure = failure;
      return null;
    }
  };
  // Before its runner publishes a lifecycle, no step has run: setup counts.
  const steps = (): StepLifecycle | undefined => {
    if (bounds.lifecycle_s === null) return undefined;
    const published = readRunLifecycle(run);
    return { events: published?.events ?? 0, running: published?.running.length ?? 0 };
  };
  const sample = () => {
    if (!bound) return;
    const now = host.now();
    const reason = bound.observe({ now, wait: wait(), cpu: cpu(), steps: steps(), disk: diskWait(), wallNow: host.wallNow() });
    // Each sample's cgroup reading and peak: a bound may stop the slice before the end is written.
    follow?.observe(group); followPeak();
    if (reason) expire(reason);
    if (expired || now - written >= RECEIPT_MS) { receipt(true); written = now; }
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
  // The trial's follow of the run's start, and the most its slice has held.
  let follow: TrialFollow | undefined, peak: number | null = null;
  const followPeak = () => {
    try { if (group) peak = Math.max(peak ?? 0, host.cgroupMemoryPeak(group)); } catch { /* evidence only: the last reading stands */ }
    return peak;
  };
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
    const machine = line === LEDGER_DIR;
    // Its start counts what the line's admitted jobs are still expected to
    // take; its own growth is in its run folder's ledger, which the line does not read (#1201).
    const started = await admitLive({ rank, what: `full check run ${run}`, dir: line, host, self: writer, alive, signal: cancelled.signal, growth: () => ledgerGrowth(line, host), report: message => console.error(message),
      ...(machine ? { prepare: observation => { try { keepRankSlices(observation.landingP90Bytes, host.now()); } catch (error) { console.error(`memory: the rank slices' properties could not be set: ${String(error)}`); } },
        sample: () => trialSample(host) } : {}) });
    // The measurement competes for CPU at its rank, and the scope's processes,
    // this one's children, are killed in that rank's turn (ranks.ts).
    stage = `starting its slice ${slice}`;
    group = startBoundSlice(slice,owner,{rank});acquired=true;
    // This process owns the run's slice for its whole life, so it writes the
    // start's end in the trial log: the candidate's own code reserves in a
    // ledger of its own, or in none it knows of (live-admission.ts's TrialFollow).
    follow = new TrialFollow(line, started.id, host, { settle: false, report: message => console.error(message) });
    follow.observe(group);
    stage = "placing its OOM score";
    placeForOom(rank, line => console.error(line));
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
      // Before the slice goes, failed or held runs included; a slice a bound
      // already stopped ends with what its samples last read.
      follow?.observe(group);
      follow?.end(followPeak());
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
  const [, , stall, lifecycle, cpu, run, slice, rank, ...command] = process.argv;
  const optional = (value: string | undefined) => value === "none" ? null : Number(value);
  try { process.exitCode = await measure({ stall_s: Number(stall), lifecycle_s: optional(lifecycle), cpu_s: optional(cpu) }, run!, slice!, rank as Priority, command); }
  catch (error) { console.error(error); process.exitCode = 1; }
});
