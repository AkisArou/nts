import { spawn, spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { setTimeout as pause } from "node:timers/promises";
import { checkedUnitName, childSlice, newToolingSlice, unitComponent } from "../tooling-slice.ts";
import { gateCpus, gateScope, inheritedCpus } from "../affinity.ts";
import { readStepEntry, type StepEntry } from "./step-entry.ts";
import { requireOwnUnit, startBoundSlice, stepWorkersSlice } from "./bound-slice.ts";
import type { Priority } from "../ranks.ts";
import { claimRunOwner, reapRunOwner, type RunOwner, type RootIdentity } from "./run-owner.ts";

import {CgroupDeparted,HostObservationError,hostObservations,isCgroupDeparture,type HostObservations,type CgroupCpu,type PressureReading} from '../host-observations.ts';
import type {OwnedPressureEndpoint} from '../host-pressure.ts';
import {STEP_CPU_MEASURE} from '../step-time.ts';
import {readLimits} from './memory-limits.ts';
import {USER_MANAGER_PROBE_MS} from '../user-manager.ts';
import type {SliceState} from '../user-manager-peer.ts';

const CGROUP = "/sys/fs/cgroup";
const DRAIN_HANG_MS = USER_MANAGER_PROBE_MS;
/**
 * A step scope's drain proof. `populated: 0` is a live read of the acquired
 * cgroup, or the kernel's own answer once the cgroup is gone: cgroup v2
 * refuses to remove a cgroup holding a task or a child (EBUSY) and has no
 * rename, so the acquired cgroup's absence, with its slice inactive in the
 * manager, proves it was removed empty. A departed scope was stopped with its
 * run's root (`departed.root`, `stopped` or `stopping`), by either answer:
 * its cgroup gone, or read empty live before the stop took its `-s` and `-w`
 * boundaries and with them its final counters, which are null, never zero.
 */
export type ScopeDrain = { version: 1; slice: string; unit: string; group: string; device: string; inode: string; populated: 0; observed_at: string; cpu_measure:typeof STEP_CPU_MEASURE; cpu:CgroupCpu|null;
  departed?: { root: string; state: "stopped" | "stopping" } };
const checked = (command: string, args: string[]): string => {
  const result = spawnSync(command, args, { encoding: "utf8", timeout: DRAIN_HANG_MS });
  if (result.error || result.signal || result.status !== 0) throw new Error(`${command} ${args[0]}: ${result.stderr || result.error?.message || result.signal || result.status}`);
  return result.stdout.trim();
};
const control = (...args: string[]) => checked("systemctl", ["--user", ...args]);

/**
 * A step slice's memory limit: `max`, the runaway bound past which the kernel
 * kills. Nothing throttles a step below it (no MemoryHigh), and swap is never
 * used.
 */
export type StepLimits = { max: number };

export function populated(group: string): 0 | 1 {
  const value = /^populated ([01])$/m.exec(readFileSync(`${CGROUP}${group}/cgroup.events`, "utf8"))?.[1];
  if (value === undefined) throw new Error("step cgroup lacks a populated answer");
  return value === "0" ? 0 : 1;
}

/** Whether the kernel holds `group` to `limits`: its max finite, no more than asked and less than a page under it, no throttle below it, and no swap. */
function enforced(group: string, limits: StepLimits): boolean {
  const now = readLimits(group), page = 4096;
  return Number.isSafeInteger(now.max) && now.max <= limits.max && now.max > limits.max - page && now.high === Infinity && now.swap === 0;
}

/**
 * A cgroup's memory events, counted over it and everything under it: `max`,
 * times it reached memory.max; `oom_kill`, processes the kernel killed for
 * memory -- and `own_oom`, from memory.events.local, times its own memory.max
 * was the limit that ran out, so its kills were its own bound's, not a
 * worker's.
 */
export type MemoryEvents = { max: number; oom: number; oom_kill: number; own_oom: number };
export function memoryEvents(group: string): MemoryEvents {
  const read = (file: string) => {
    const text = readFileSync(`${CGROUP}${group}/${file}`, "utf8");
    return (name: string) => Number(new RegExp(`^${name} (\\d+)$`, "m").exec(text)?.[1] ?? NaN);
  };
  const all = read("memory.events"), local = read("memory.events.local");
  const events = { max: all("max"), oom: all("oom"), oom_kill: all("oom_kill"), own_oom: local("oom") };
  if (!Object.values(events).every(Number.isSafeInteger)) throw new Error(`${group}/memory.events lacks a memory event count`);
  return events;
}

/**
 * Why the kernel killed processes of a step, from its memory events (over its
 * whole subtree) and the times each cgroup above it reached its own
 * memory.max (`ancestorOoms`, read as the step started and as it ended):
 * `own` at the step's own runaway bound; `inside` at a limit within it (a
 * case's cap); `ancestor` when a cgroup above it reached its limit meanwhile,
 * or one could not be read either time; `machine` when no cgroup limit did,
 * so the machine itself ran out of memory. Null when nothing was killed. Only
 * `machine` is pressure the step did not make: it runs again (run.mjs), never
 * a verdict.
 */
export type KillCause = "own" | "inside" | "ancestor" | "machine";
export function killCause(events: Pick<MemoryEvents, "oom" | "oom_kill" | "own_oom">, before: readonly (number | null)[], after: readonly (number | null)[]): KillCause | null {
  if (!(events.oom_kill > 0)) return null;
  if (events.own_oom > 0) return "own";
  if (events.oom > 0) return "inside";
  if (before.length !== after.length) return "ancestor";
  return after.some((count, at) => count === null || before[at] === null || count > before[at]!) ? "ancestor" : "machine";
}

/** How many times each cgroup above `group` reached its own memory.max (memory.events.local `oom`), nearest first, below the root; null where it cannot be read. */
export function ancestorOoms(host: Pick<HostObservations, "cgroupText">, group: string): (number | null)[] {
  const parts = group.split("/").filter(Boolean), counts: (number | null)[] = [];
  for (let at = parts.length - 1; at >= 1; at--) {
    try {
      const count = Number(/^oom (\d+)$/m.exec(host.cgroupText(`/${parts.slice(0, at).join("/")}`, "memory.events.local"))?.[1] ?? NaN);
      counts.push(Number.isSafeInteger(count) ? count : null);
    } catch { counts.push(null); }
  }
  return counts;
}

/** The most the cgroup and everything under it has held, or null where the kernel does not say. */
function memoryPeak(group: string): number | null {
  try {
    const text = readFileSync(`${CGROUP}${group}/memory.peak`, "utf8").trim();
    return /^\d+$/.test(text) ? Number(text) : null;
  } catch { return null; }
}

function reapPreviousRoot(previous: RunOwner): void {
  const group = control("show", previous.slice, "--property=ControlGroup", "--value");
  if (!group) return;
  if (!group.startsWith("/") || !group.endsWith(`/${previous.slice}`) || group.split("/").includes("..")) throw new Error("prior gate root has a foreign cgroup");
  const identity = acquireCgroup(group);
  if (previous.scope) {
    if (group !== previous.scope.group || identity.device !== previous.scope.device || identity.inode !== previous.scope.inode) throw new Error("prior gate root identity changed");
  } else if (populated(group)) throw new Error("an unproved prior setup root acquired processes");
  if (populated(group)) control("kill", "--kill-whom=all", "--signal=SIGKILL", previous.slice);
  const deadline = performance.now() + DRAIN_HANG_MS, sleeper = new Int32Array(new SharedArrayBuffer(4));
  while (populated(group)) {
    if (performance.now() > deadline) throw new Error("prior gate root drain timed out");
    Atomics.wait(sleeper, 0, 0, 10);
  }
  const drained = acquireCgroup(group);
  if (drained.device !== identity.device || drained.inode !== identity.inode) throw new Error("prior gate root changed while draining");
  control("stop", previous.slice);
}

/** The runner owns the warm-tree lock here, before checkout or cache cleanup. */
export function reapGateRoot(ownerFile: string): void { reapRunOwner(ownerFile, reapPreviousRoot); }

export function cgroupDrainBudget(now: () => number): () => number {
  const deadline = now() + DRAIN_HANG_MS;
  return () => deadline - now();
}

/** The timeout is a failed cleanup instrument, never evidence of emptiness. */
export async function waitForEmptyCgroup(read: () => 0 | 1, effects = { now: () => performance.now(), wait: () => pause(10) },
  remaining = cgroupDrainBudget(effects.now)): Promise<void> {
  while (read()) {
    if (remaining() < 0) throw new Error("step cgroup drain timed out");
    await effects.wait();
  }
}

/** An accounting root retains separately bounded supervisor and worker
 * subtrees. Pressure inside a worker boundary cannot kill its supervisor.
 * Drain and memory accounting cover the complete retained root. */
export class StepScope {
  readonly unit: string;
  readonly slice: string;
  readonly group: string;
  readonly supervisorSlice: string;
  readonly supervisorGroup: string;
  readonly workerSlice: string;
  readonly workerGroup: string;
  private readonly identity: RootIdentity;
  private readonly root: { slice: string; group: string };
  private readonly manager: (slice:string)=>SliceState;
  private readonly managerCleanup: AbortSignal|undefined;
  private closed = false;
  private launched = false;
  private readonly nonce = randomUUID();
  private readonly entryPath: string;
  private peak: number | null = null;
  private cpu: CgroupCpu | null = null;
  private readonly host: HostObservations;
  /** Its run's rank, which the run's root slice carries. */
  private readonly rank: Priority;
  private events: MemoryEvents | null = null;
  private limiting: Promise<void> | null = null;
  private wanted: StepLimits;
  private held: StepLimits;
  private caseFloor=0;
  private workerMax:number;
  constructor(root: GateScopes, limits: StepLimits) {
    this.workerMax=limits.max;
    this.host=root.host;
    this.rank=root.rank;
    this.slice = newToolingSlice(false, { NTS_TOOLING_SLICE: root.slice });
    this.unit = checkedUnitName(`nts-${unitComponent("s")}.scope`);
    this.supervisorSlice = childSlice(this.slice, "s");
    this.workerSlice = stepWorkersSlice(this.slice);
    this.group = startBoundSlice(this.slice, root.slice);
    this.entryPath = join(root.directory, `step-entry-${this.nonce}.json`);
    try {
      this.supervisorGroup = startBoundSlice(this.supervisorSlice, this.slice, limits);
      this.workerGroup = startBoundSlice(this.workerSlice, this.slice, limits);
      if (!this.group.startsWith(`${root.group}/`) ||
          !this.supervisorGroup.startsWith(`${this.group}/`) || !this.workerGroup.startsWith(`${this.group}/`)) {
        throw new Error("step boundaries escaped their accounting subtree");
      }
      if (!enforced(this.supervisorGroup, limits) || !enforced(this.workerGroup, limits)) {
        throw new Error(`the kernel does not hold the step's sibling boundaries to MemoryMax=${limits.max} alone and no swap`);
      }
    } catch (error) {
      control("stop", this.slice);
      throw error;
    }
    this.wanted = this.held = limits;
    this.identity = acquireCgroup(this.group);
    this.root = { slice: root.slice, group: root.group };
    this.manager = root.manager;
    this.managerCleanup = root.managerCleanup;
  }
  /** The limits the kernel holds the slice to: the last ones it was seen to take. */
  get limits(): StepLimits { return this.held; }
  get workerLimit():number{return this.workerMax;}
  /** Only worker caps contribute here. A supervisor keeps its own runaway
   * bound, and forecasts never lower an admitted case's hard budget. */
  caseLimit(bytes:number):Promise<void>{
    if(!Number.isSafeInteger(bytes)||bytes<0)throw Error('invalid admitted case cap total');
    this.caseFloor=bytes;
    return this.limit(this.wanted);
  }
  /**
   * Moves the slice's runaway bound to `limits`, through the user manager,
   * without waiting the caller: one change at a time, the latest asked for
   * last. Read back from the kernel before it counts as held.
   */
  limit(limits: StepLimits): Promise<void> {
    this.wanted = limits;
    this.limiting ??= this.apply().finally(() => { this.limiting = null; });
    return this.limiting;
  }
  async joinLimits():Promise<void>{await this.limiting;}
  private async apply(): Promise<void> {
    while (!this.closed && !this.managerCleanup?.aborted &&
        (this.wanted.max !== this.held.max||Math.max(this.wanted.max,this.caseFloor)!==this.workerMax)) {
      const want = this.wanted;
      const workerMax=Math.max(want.max,this.caseFloor);
      for (const [slice,max] of [[this.supervisorSlice,want.max],[this.workerSlice,workerMax]] as const) {
        if(this.managerCleanup?.aborted)return;
        const previous=slice===this.supervisorSlice?this.held.max:this.workerMax;
        if(max===previous)continue;
        await new Promise<void>((resolve, reject) => {
          const child = spawn("systemctl", ["--user", "set-property", "--runtime", slice, `MemoryMax=${max}`], { stdio: ["ignore", "ignore", "pipe"] });
          let err = "";
          child.stderr.setEncoding("utf8").on("data", (data: string) => { err += data; });
          child.on("error", reject);
          child.on("close", code => code === 0 ? resolve() : reject(new Error(`systemctl set-property ${slice}: ${err.trim() || `exit ${code}`}`)));
        });
      }
      if (this.closed||this.managerCleanup?.aborted) return;
      if (!enforced(this.supervisorGroup, want) || !enforced(this.workerGroup, {max:workerMax})) {
        throw new Error(`the kernel does not hold the step's sibling boundaries to MemoryMax=${want.max}`);
      }
      this.held = want;
      this.workerMax=workerMax;
    }
  }
  /** The slice's memory events so far: read live while it runs, and once more as `drain` empties it. */
  private boundaryEvents(): MemoryEvents {
    const all = memoryEvents(this.group);
    return { ...all, own_oom: memoryEvents(this.supervisorGroup).own_oom + memoryEvents(this.workerGroup).own_oom };
  }
  memoryEvents(): MemoryEvents {
    if (this.events) return this.events;
    if (this.closed) throw new Error("step cgroup departed before its memory events were read");
    return this.boundaryEvents();
  }
  command(command: string, args: string[]): { command: string; args: string[] } {
    if (this.launched) throw new Error("step scope launched twice");
    this.launched = true;
    // The probe runs inside this step's own slice, at its run's rank.
    const cpus = gateCpus(inheritedCpus()), affinity = gateScope(cpus, { rank: this.rank, env: { NTS_TOOLING_SLICE: this.slice } });
    // Apply a delegated ceiling in this scope. A second systemd scope would
    // move the command outside the subtree whose drain we prove.
    return { command: "systemd-run", args: ["--user", "--scope", "--quiet", "--collect", `--unit=${this.unit}`, `--slice=${this.supervisorSlice}`,
      ...(affinity.kind === "scope" ? [`--property=AllowedCPUs=${cpus}`] : []), "--",
      "sh", "-c", 'ulimit -c 0; "$1" "$2" "$3" "$4" "$5" "$6" || exit $?; shift 6; exec "$@"', "_",
      process.execPath, fileURLToPath(new URL("./step-entry.ts", import.meta.url)), this.entryPath, this.nonce, this.unit, `${this.supervisorGroup}/${this.unit}`,
      "taskset", "-c", cpus, command, ...args] };
  }
  entry(): StepEntry { return readStepEntry(this.entryPath, { nonce: this.nonce, unit: this.unit, group: `${this.supervisorGroup}/${this.unit}` }); }
  /** A slice already gone with its run's stop has nothing left to kill: the observation proves it, never a refused kill alone. */
  kill(): void {
    if (this.closed||this.managerCleanup?.aborted) return;
    try { control("kill", "--kill-whom=all", "--signal=SIGKILL", this.slice); }
    catch (error) { if (!this.stopping()) throw error; }
  }
  /** Whether a stop has the step: its cgroup departed, or the manager
   * stopping its slice (the stop removes `-s` and `-w` before the slice). */
  private stopping(): boolean { return this.observe().state === "departed" || sliceStop(this.slice,this.manager) !== undefined; }
  /** The acquired step cgroup, read through the one owned-cgroup observation. */
  private observe(): OwnedCgroupObservation {
    return observeOwnedCgroup("step cgroup", this.identity, { identity: () => cgroupIdentity(this.group), populated: () => populated(this.group), manager: () => this.manager(this.slice) });
  }
  /** The step's measured peak: the slice's memory.peak, which `drain` reads once its last process has exited; null before, or unread. */
  get memoryPeakBytes(): number | null { return this.peak; }
  /** Live counters for explicit kernel controls, final counters after drain. */
  cpuCounters():CgroupCpu {
    if (this.cpu) return this.cpu;
    if (this.closed) throw new Error("step cgroup departed before its CPU counters were read");
    return this.host.cgroupCpu(this.group);
  }
  async drain(): Promise<ScopeDrain> {
    if (this.closed) throw new Error("step scope drained twice");
    this.managerCleanup?.throwIfAborted();
    let state = this.observe();
    if (state.state === "present" && state.populated) this.kill();
    await waitForEmptyCgroup(() => {
      this.managerCleanup?.throwIfAborted();
      state = this.observe(); return state.state === "present" ? state.populated : 0;
    });
    this.managerCleanup?.throwIfAborted();
    if (state.state === "departed") return this.departed();
    let cpu: CgroupCpu, peak: number | null, events: MemoryEvents, stopping = false;
    try {
      // Nothing of the step runs any more; its final counters are read before
      // the slice is stopped, and a stop from outside can still remove them.
      cpu = this.host.cgroupCpu(this.group);
      peak = memoryPeak(this.group);
      events = this.boundaryEvents();
      if (this.observe().state === "departed") return this.departed();
      stopping = true;
      control("stop", this.slice);
    } catch (error) {
      // Its run's root stopping explains a lost read or a refused stop. Without
      // that, a slice gone before this drain asked for its stop was stopped
      // from outside; anything else, its own stop included, fails as itself.
      if (sliceStop(this.root.slice,this.manager)) return this.departed();
      if (!stopping && this.stopping()) return this.departed();
      throw error;
    }
    this.cpu = cpu; this.peak = peak; this.events = events;
    this.closed = true;
    return this.proof(cpu);
  }
  private proof(cpu: CgroupCpu | null, departed?: ScopeDrain["departed"]): ScopeDrain {
    return { version: 1, slice: this.slice, unit: this.unit, group: this.group, device: this.identity.device, inode: this.identity.inode, populated: 0,
      observed_at: new Date().toISOString(), cpu_measure: STEP_CPU_MEASURE, cpu, ...(departed ? { departed } : {}) };
  }
  /**
   * The step cgroup is gone, removed empty (`ScopeDrain`). Only its run's own
   * root going too explains that: a step slice stopped while its root stays
   * live was stopped from outside the run, and fails by name.
   */
  private departed(): ScopeDrain {
    const state = sliceStop(this.root.slice,this.manager);
    if (!state) throw new Error(`step slice ${this.slice} was stopped from outside its run while its root ${this.root.slice} stays live`);
    this.closed = true;
    return this.proof(null, { root: this.root.slice, state });
  }
}

export class GateScopes {
  readonly host:HostObservations;
  readonly slice: string;
  readonly group: string;
  readonly directory: string;
  readonly manager: (slice:string)=>SliceState;
  readonly managerCleanup: AbortSignal|undefined;
  private readonly temporary: boolean;
  private readonly owner: ReturnType<typeof claimRunOwner> | undefined;
  private readonly identity:RootIdentity;
  private closed=false;
  /** The run's place among every rank's work (ranks.ts), which its root slice's CPU weight gives it. */
  readonly rank: Priority;
  /** `rank` is the run's own, named by its launcher's code: the gate runner's PRIORITY. */
  constructor(env: NodeJS.ProcessEnv, options: { rank: Priority; ownerFile?: string; manager?: (slice:string)=>SliceState; managerCleanup?:AbortSignal }) {
    const { rank, ownerFile, manager=sliceManager, managerCleanup } = options;
    this.rank = rank;
    this.manager = manager;
    this.managerCleanup = managerCleanup;
    this.host=hostObservations(env);
    for (const name of ["DBUS_SESSION_BUS_ADDRESS", "XDG_RUNTIME_DIR"]) if (!env[name]) throw new Error(`step scopes require host capability ${name}; launch with the canonical host environment`);
    this.temporary = !env.NTS_GATE_RUN_DIR;
    const parent = join(homedir(), ".cache/nts/gate-scope-entries");
    if (this.temporary) mkdirSync(parent, { recursive: true });
    this.directory = env.NTS_GATE_RUN_DIR ?? mkdtempSync(join(parent, "run-"));
    mkdirSync(this.directory, { recursive: true });
    this.slice = newToolingSlice(false, env, rank);
    this.owner = ownerFile ? claimRunOwner(ownerFile, this.slice, reapPreviousRoot) : undefined;
    const owner = requireOwnUnit();
    this.group = startBoundSlice(this.slice, owner, { rank, env });
    this.identity=acquireCgroup(this.group);
    this.owner?.complete(this.identity);
  }
  step(limits: StepLimits): StepScope { if(this.closed)throw Error('gate scopes are closed');return new StepScope(this, limits); }
  private observation():OwnedCgroupObservation{
    return observeOwnedCgroup('gate root',this.identity,{identity:()=>cgroupIdentity(this.group),populated:()=>populated(this.group),manager:()=>this.manager(this.slice)});
  }
  /** Only an acquired root whose manager and path both prove departure may
   * retire a diagnostic endpoint. Missing live roots remain failed reads. */
  departed=():boolean=>this.observation().state==='departed';
  pressureEndpoint():OwnedPressureEndpoint{
    if(this.closed)throw Error('gate scopes are closed');
    return Object.freeze({group:this.group,departed:this.departed,
      read:()=>readOwnedRootPressure(this.identity,()=>cgroupIdentity(this.group),()=>this.host.cgroupPressure(this.group))});
  }
  close(): void {
    if(this.closed)return;
    this.managerCleanup?.throwIfAborted();
    const observation=this.observation();
    if(observation.state==='present'){
      if(observation.populated)throw new Error("gate still owns populated step scopes");
      control("stop", this.slice);
    }
    this.owner?.close();
    if (this.temporary) rmSync(this.directory, { recursive: true, force: true });
    this.closed=true;
  }
}

/** The endpoint read itself, including the first one, must remain inside the
 * acquired lifetime. A read followed by removal is not a new terminal point. */
export function readOwnedRootPressure(acquired:RootIdentity,identity:()=>RootIdentity|undefined,read:()=>PressureReading):PressureReading{
  const verify=()=>{
    const observed=identity();
    if(!observed)throw new CgroupDeparted(acquired.group,Error('owned root absent around pressure read'));
    if(observed.group!==acquired.group||observed.device!==acquired.device||observed.inode!==acquired.inode)
      throw new HostObservationError('gate root identity changed during pressure read');
  };
  verify();const value=read();verify();return value;
}

/** The identity of a cgroup that exists now: the only way to acquire one, so
 * a path never seen present can never later read as departed. */
export function acquireCgroup(group:string):RootIdentity{
  const value = statSync(`${CGROUP}${group}`, { bigint: true });
  return {group,device:String(value.dev),inode:String(value.ino)};
}
/** The acquired cgroup's identity now, or undefined once its path is gone. */
export function cgroupIdentity(group:string):RootIdentity|undefined{
  try{return acquireCgroup(group);}
  catch(error){if(isCgroupDeparture(error,group))return;throw error;}
}
/**
 * Whether the manager is stopping a slice: inactive, deactivating, or
 * holding a queued stop job for it. Stopping an owner unit queues stop jobs
 * for every slice bound beneath it in one transaction, so a step slice the
 * stop has removed always finds its root's job, while the root's other steps
 * may still be emptying. Undefined while the slice stays live.
 */
export function sliceStop(slice:string,manager=sliceManager,jobs=(name:string)=>control('list-jobs','--plain','--no-legend',name)):'stopped'|'stopping'|undefined{
  const state=manager(slice);
  if(['loaded','not-found'].includes(state.loadState)&&state.activeState==='inactive')return 'stopped';
  if(state.activeState==='deactivating')return 'stopping';
  return jobs(slice).split('\n').some(row=>{const [,unit,type]=row.trim().split(/\s+/);return unit===slice&&type==='stop';})?'stopping':undefined;
}
/** A slice's state as its manager holds it. */
function sliceManager(slice:string):SliceState{
  const text=control('show',slice,'--property=LoadState','--property=ActiveState','--property=ControlGroup');
  const field=(name:string):string=>{const rows=text.split('\n').filter(row=>row.startsWith(name+'='));if(rows.length!==1)throw Error(`${slice} manager lacks ${name}`);return rows[0]!.slice(name.length+1);};
  return {loadState:field('LoadState'),activeState:field('ActiveState'),group:field('ControlGroup')};
}

export type OwnedCgroupObservation={state:'present';populated:0|1}|{state:'departed'};
type CgroupEffects={identity:()=>RootIdentity|undefined;populated:()=>0|1;manager:()=>SliceState};
/** Absence alone is not a departure proof. Preserve the acquired identity,
 * and require the manager's terminal state plus a second absent-path answer.
 * The kernel removes a cgroup v2 only when it holds no task and no child, and
 * never renames one, so a departed cgroup was empty when it went. `what`
 * names the owned cgroup (the gate root, a step cgroup) in every refusal. */
export function observeOwnedCgroup(what:string,acquired:RootIdentity,effects:CgroupEffects):OwnedCgroupObservation{
  const same=(value:RootIdentity)=>{
    if(value.group!==acquired.group||value.device!==acquired.device||value.inode!==acquired.inode)throw Error(`${what} identity changed`);
  };
  const departed=():OwnedCgroupObservation=>{
    const manager=effects.manager();
    if(manager.group&&manager.group!==acquired.group)throw Error(`${what} manager changed groups`);
    if(!['loaded','not-found'].includes(manager.loadState)||manager.activeState!=='inactive')throw Error(`${what} path is missing while its unit remains live or unknown`);
    const after=effects.identity();if(after){same(after);throw Error(`${what} reappeared while checking departure`);}
    return {state:'departed'};
  };
  const first=effects.identity();if(!first)return departed();same(first);
  let count:0|1;
  try{count=effects.populated();}
  catch(error){
    if(!isCgroupDeparture(error,acquired.group))throw error;
    const after=effects.identity();if(after){same(after);throw error;}
    return departed();
  }
  const after=effects.identity();if(!after)return departed();same(after);
  return {state:'present',populated:count};
}
