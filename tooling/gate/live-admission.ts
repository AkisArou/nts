// Live memory admission: whether a job may start now, from what the machine
// holds now and what the jobs already started are still expected to take, and
// in what order waiting jobs start. It replaces the memory ledger's
// reservations (memory-ledger.ts) for the trial of #1144; the ledger still
// decides beside it, and its decision is only recorded (`counterfactual`
// records below), so the trial can say what it would have held.
//
// **A job starts when it is first in line and the machine has room**
// (`decideStart`):
//
//   room = MemAvailable - landing headroom - growth still to come
//   start when room >= START_FLOOR_BYTES and memory PSI full avg10 < PRESSURE_FULL_MAX
//
// The floor is the same for every job, and nothing here charges the starting
// job's own size. The kernel enforces what admission cannot: the landing's
// slice is protected (MemoryLow, set by rank-slices.ts), so under pressure the
// lower ranks' slices are reclaimed first; the OOM scores (ranks.ts) order kills.
//
// **The landing headroom** is what a landing is expected to take that it does
// not hold yet: the p90 of its whole landings' measured peaks (`run-peak`
// records written by the landing owner), less what the landing's
// slice holds now while it holds any process, or the whole p90 while a landing
// only waits. With fewer than LANDING_MIN_SAMPLES peaks it is the largest so
// far, and zero before the first. The peak and what is held are one basis
// (RUN_PEAK_BASIS): memory.stat's anon + kernel + shmem, page cache left out,
// which the kernel can drop for anyone. A peak recorded on any other basis
// (the first trial records were cgroup memory.peak, cache included) is not a
// landing peak and is never counted.
// Until there are enough whole samples for a p90, the unmarked trial history
// supplies a transition floor. Known partial peaks never size protection.
//
// **The growth still to come** is, for each job the ledger has admitted, what
// it is still expected to take beyond what it holds (`AdmittedGrowth`, read by
// memory-ledger.ts's `ledgerGrowth`): the measured peak its forecast was
// sized from in the scheduling history (the forecast without the reservation's
// margin, since the start floor is the one margin), less its charge now; for a
// job with no history or a size its caller declared, only its live use's margin. A start counts the
// growth of admitted jobs at its own rank or higher; lower ranks are reclaimed
// and killed first. A landing's is its headroom, so a landing's admitted
// entry is never counted again here. The term is bounded by what is running:
// a job's part is zero once it holds that peak, shrinks as its steps end,
// and goes with the job. Two individually eligible heavy jobs therefore cannot
// both start into the same memory (the global OOM of the trial, 07:26Z 11-29).
// The full check's measured runs reserve in a ledger in their own run folder,
// which the machine's line does not read: their growth is not counted.
//
// **The line.** One file per waiting job under `<ledger>/waiters/`, naming its
// rank, its arrival and its process (pid, boot, start time). Waiters are
// ordered by rank (ranks.ts), then by arrival. A reader drops a waiter whose
// process has gone. A waiter starts only at the head of the line: everyone
// behind the head is of its rank or lower, so counts at least the growth the
// head counts against the same floor; a head that cannot start means nobody
// behind it could. A started job the ledger counts keeps its place until its
// entry is admitted (`holdLive`), and the ledger admits it only after
// deciding again under its lock, in the same step (`HeldLiveStart.recheck`):
// admissions are one after the other, and each counts the growth of every
// entry admitted before it, so two starts in one burst never both miss each
// other.
//
// **The trial log** is `<ledger>/live/<UTC day>.jsonl`, one JSON line per
// event: each `start` (its wait, the room, growth and pressure it saw, the landing
// slice's protection and events, the rank slices' memory stall counters),
// each ledger `counterfactual`, each `run-peak`, and a landing run's
// `landing-pressure` at its start and end (the landing slice's own memory
// stall, for whether MemoryLow alone keeps a landing out of reclaim). A started job is
// followed by a process that outlives its start (`TrialFollow`): a `settled`
// sample sixty seconds after it, and an `end` with its peak, its memory stall
// and the kernel's kills in its cgroup. A start's id is the id of the ledger
// entry it admits, so its follow names the same id. It is evidence for the
// trial's report and the landing headroom; a failed write is said once and
// changes no decision.
import { appendFileSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { randomUUID } from "node:crypto";
import { join } from "node:path";
import { setTimeout as pause } from "node:timers/promises";
import { HostObservationError, parseUnreclaimed, type HostObservations, type PressureReading } from "./host-observations.ts";
import { PRIORITIES, RANK_SLICE, RANK_SLICES, type Priority } from "./ranks.ts";

/** Room every job needs to start: the 2 GiB the system keeps, and 2 GiB to begin in. */
export const START_FLOOR_BYTES = 4 * 2 ** 30;
/**
 * Memory PSI `full` avg10 (percent) at or above which nothing starts. Across
 * 43,756 samples of 30 landing runs since 2026-11-27, its p99 was 0.74 and its
 * largest 5.73: only a machine thrashing reaches it.
 */
export const PRESSURE_FULL_MAX = 5;
/** The landing peaks the headroom's p90 is taken over, and how many it needs before it is a p90. */
export const LANDING_PEAK_SAMPLES = 20;
export const LANDING_MIN_SAMPLES = 5;
export const ADMISSION_POLL_MS = 1000;
/** How long after a start its `settled` sample is taken. */
export const SETTLE_MS = 60_000;
const WAIT_REPORT_MS = 300_000;
export const WAITERS_DIR = "waiters";
export const TRIAL_LOG_DIR = "live";
export const TRIAL_LOG_VERSION = 1;
/** The one basis of a landing peak and of what the landing's slice holds (host-observations.ts's parseUnreclaimed). */
export const RUN_PEAK_BASIS = "anon+kernel+shmem";

/** A job in the line. `arrived` is wall-clock milliseconds; `id` makes two waiters of one process distinct. */
export type Waiter = { id: string; rank: Priority; arrived: number; pid: number; boot: string; start: string; what: string };

/**
 * One admitted job's growth still to come: what it is expected to take beyond
 * what it holds now (memory-ledger.ts's `ledgerGrowth`), at its rank.
 */
export type AdmittedGrowth = { id: string; what: string; rank: Priority; bytes: number };

/** What a decision reads of the machine. */
export type AdmissionObservation = {
  availableBytes: number;
  /** Memory PSI `full` avg10 of the whole machine, in percent. */
  memoryFullAvg10: number;
  /** What the landing's slice holds (RUN_PEAK_BASIS) while it holds any process; null while it holds none. */
  landingChargeBytes: number | null;
  landingP90Bytes: number;
  /** Why the landing's slice could not be read, when it could not: it then counts as holding nothing, as no landing would. */
  landingUnread?: string;
  /** Every admitted job's growth still to come; a decision counts those at its rank or higher, landings aside. */
  growth: readonly AdmittedGrowth[];
};

export type StartDecision = {
  start: boolean;
  /** Why it waits; null when it starts. */
  reason: string | null;
  roomBytes: number; headroomBytes: number;
  /** The admitted jobs' growth still to come this decision counted, and the largest of them. */
  growthBytes: number; largestGrowth: AdmittedGrowth | null;
  /** Live waiters ahead of it, and the first of them. */
  ahead: number; head: Waiter | null;
};

const rankIndex = (rank: Priority) => PRIORITIES.indexOf(rank);

/** The line's order: rank, then arrival, then process and id, so every reader agrees. */
export function waiterOrder(a: Waiter, b: Waiter): number {
  return rankIndex(a.rank) - rankIndex(b.rank) || a.arrived - b.arrived || a.pid - b.pid || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
}

/** What a running or waiting landing is still expected to take: its p90 less what its slice holds. */
export function landingHeadroom(observation: AdmissionObservation, waiters: readonly Waiter[]): number {
  if (observation.landingChargeBytes !== null) return Math.max(0, observation.landingP90Bytes - observation.landingChargeBytes);
  return waiters.some(waiter => waiter.rank === "landing") ? observation.landingP90Bytes : 0;
}

const gib = (bytes: number) => `${(bytes / 2 ** 30).toFixed(1)} GiB`;

/**
 * The admitted jobs' growth a start at `rank` counts: theirs at its rank or
 * higher, with the largest first. A landing's is its headroom, never counted
 * here; a lower rank's is reclaimed and killed first.
 */
export function countedGrowth(rank: Priority, growth: readonly AdmittedGrowth[]): AdmittedGrowth[] {
  return growth.filter(job => job.rank !== "landing" && job.bytes > 0 && rankIndex(job.rank) <= rankIndex(rank))
    .sort((a, b) => b.bytes - a.bytes || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
}

/**
 * Whether `self` starts now, among the live `waiters` (which may include
 * `self`), on `observation`. A pure function of its arguments.
 */
export function decideStart(self: Waiter, waiters: readonly Waiter[], observation: AdmissionObservation): StartDecision {
  const line = waiters.filter(waiter => waiter.id !== self.id).sort(waiterOrder);
  const before = line.filter(waiter => waiterOrder(waiter, self) < 0);
  const headroomBytes = self.rank === "landing" ? 0 : landingHeadroom(observation, line);
  const counted = countedGrowth(self.rank, observation.growth);
  const growthBytes = counted.reduce((sum, job) => sum + job.bytes, 0), largestGrowth = counted[0] ?? null;
  const roomBytes = observation.availableBytes - headroomBytes - growthBytes;
  const head = before[0] ?? null;
  const common = { roomBytes, headroomBytes, growthBytes, largestGrowth, ahead: before.length, head };
  if (head !== null) return { start: false, reason: `${before.length} ahead of it, first ${head.what} (${head.rank})`, ...common };
  if (roomBytes < START_FLOOR_BYTES) {
    const growing = largestGrowth === null ? "" : `, ${gib(growthBytes)} still to come for ${counted.length} started job${counted.length === 1 ? "" : "s"}, most for ${largestGrowth.what} (${gib(largestGrowth.bytes)})`;
    return { start: false, reason: `${gib(roomBytes)} of room (${gib(observation.availableBytes)} available${headroomBytes ? `, ${gib(headroomBytes)} kept for the landing` : ""}${growing}) is below the ${gib(START_FLOOR_BYTES)} start floor`, ...common };
  }
  if (observation.memoryFullAvg10 >= PRESSURE_FULL_MAX) {
    return { start: false, reason: `memory pressure (full avg10 ${observation.memoryFullAvg10}%) is at or above ${PRESSURE_FULL_MAX}%`, ...common };
  }
  return { start: true, reason: null, ...common };
}

/** p90 of the newest LANDING_PEAK_SAMPLES landing peaks, nearest rank; the largest below LANDING_MIN_SAMPLES; zero with none. */
export function landingP90(peaks: readonly number[]): number {
  const recent = peaks.slice(-LANDING_PEAK_SAMPLES);
  if (recent.length === 0) return 0;
  const sorted = [...recent].sort((a, b) => a - b);
  if (sorted.length < LANDING_MIN_SAMPLES) return sorted.at(-1)!;
  return sorted[Math.ceil(0.9 * sorted.length) - 1]!;
}

// ---------------------------------------------------------------------------
// The line's files.
// ---------------------------------------------------------------------------

/** A waiter's process, by the boot it runs in, its pid and its start time (memory-ledger.ts's ProcessIdentity). */
export type WaiterProcess = Pick<Waiter, "pid" | "boot" | "start">;

const waiterFile = (waiter: Waiter) => `${rankIndex(waiter.rank)}-${String(waiter.arrived).padStart(15, "0")}-${waiter.pid}-${waiter.id}.json`;

function validWaiter(value: unknown): value is Waiter {
  const w = value as Waiter;
  return typeof w === "object" && w !== null && typeof w.id === "string" && (PRIORITIES as readonly string[]).includes(w.rank)
    && Number.isSafeInteger(w.arrived) && Number.isSafeInteger(w.pid) && w.pid > 0 && typeof w.boot === "string" && typeof w.start === "string" && typeof w.what === "string";
}

/** Joins the line in `dir` (a ledger directory); returns the file to leave it by. */
export function enterLine(dir: string, waiter: Waiter): string {
  const line = join(dir, WAITERS_DIR), name = waiterFile(waiter), path = join(line, name), temporary = join(line, `.tmp-${name}`);
  mkdirSync(line, { recursive: true });
  writeFileSync(temporary, JSON.stringify(waiter) + "\n");
  renameSync(temporary, path);
  return path;
}

export function leaveLine(path: string): void {
  rmSync(path, { force: true });
}

/**
 * The live waiters in `dir`'s line. A waiter whose process has gone is
 * dropped, its file removed; an unreadable file is skipped (a writer renames
 * a whole file into place, so only a foreign file is unreadable).
 */
export function readLine(dir: string, alive: (waiter: WaiterProcess) => boolean): Waiter[] {
  const line = join(dir, WAITERS_DIR);
  let names: string[];
  try { names = readdirSync(line); }
  catch (error) { if ((error as NodeJS.ErrnoException).code === "ENOENT") return []; throw error; }
  const waiters: Waiter[] = [];
  for (const name of names) {
    if (!name.endsWith(".json") || name.startsWith(".tmp-")) continue;
    let value: unknown;
    try { value = JSON.parse(readFileSync(join(line, name), "utf8")); }
    catch { continue; }
    if (!validWaiter(value)) continue;
    if (alive(value)) waiters.push(value);
    else rmSync(join(line, name), { force: true });
  }
  return waiters.sort(waiterOrder);
}

// ---------------------------------------------------------------------------
// The trial log.
// ---------------------------------------------------------------------------

export type TrialRecord = { version: typeof TRIAL_LOG_VERSION; kind: "start" | "settled" | "end" | "counterfactual" | "run-peak" | "landing-pressure"; at: string } & Record<string, unknown>;

const unwritable = new Set<string>();

/** Appends one record to `dir`'s trial log; never throws. */
export function appendTrial(dir: string, record: Omit<TrialRecord, "version" | "at"> & { at?: string }, report: (line: string) => void = console.error): void {
  const log = join(dir, TRIAL_LOG_DIR);
  try {
    const at = record.at ?? new Date().toISOString();
    mkdirSync(log, { recursive: true });
    appendFileSync(join(log, `${at.slice(0, 10)}.jsonl`), JSON.stringify({ version: TRIAL_LOG_VERSION, ...record, at }) + "\n");
  } catch (error) {
    if (unwritable.has(dir)) return;
    unwritable.add(dir);
    report(`memory: cannot write the admission trial's log in ${log}; admission is unchanged: ${error instanceof Error ? error.message : String(error)}`);
  }
}

function landingPeakHistory(dir: string): { whole: number[]; legacy: number[] } {
  const whole: number[] = [], legacy: number[] = [];
  const log = join(dir, TRIAL_LOG_DIR);
  let days: string[];
  try { days = readdirSync(log).filter(name => /^\d{4}-\d{2}-\d{2}\.jsonl$/.test(name)).sort().reverse(); }
  catch (error) { if ((error as NodeJS.ErrnoException).code === "ENOENT") return { whole, legacy }; throw error; }
  for (const day of days) {
    for (const line of readFileSync(join(log, day), "utf8").split("\n").reverse()) {
      if (!line.includes('"run-peak"')) continue;
      try {
        const record = JSON.parse(line) as TrialRecord;
        const peak = record.peak_bytes;
        if (record.kind !== "run-peak" || record.rank !== "landing" || record.basis !== RUN_PEAK_BASIS ||
            typeof peak !== "number" || !Number.isSafeInteger(peak) || peak <= 0) continue;
        if (record.whole_landing === true) whole.push(peak);
        else if (record.whole_landing === undefined && whole.length < LANDING_MIN_SAMPLES && legacy.length < LANDING_PEAK_SAMPLES) legacy.push(peak);
      } catch { /* a torn line from a crashed writer */ }
      if (whole.length === LANDING_PEAK_SAMPLES) break;
    }
    if (whole.length === LANDING_PEAK_SAMPLES) break;
  }
  return { whole: whole.reverse(), legacy: legacy.reverse() };
}

/** The newest whole-landing peaks on RUN_PEAK_BASIS, oldest first, however old. */
export function landingPeaks(dir: string): number[] {
  return landingPeakHistory(dir).whole;
}

function landingProtection(dir: string): number {
  const { whole, legacy } = landingPeakHistory(dir), p90 = landingP90(whole);
  // Switch when the whole sample set first meets the existing p90 minimum.
  return whole.length < LANDING_MIN_SAMPLES ? Math.max(p90, landingP90(legacy)) : p90;
}

/**
 * Records a run's peak at its end on RUN_PEAK_BASIS, and its cgroup's
 * memory.peak (cache included) beside it as evidence. Only the landing owner
 * can mark the peak as covering a whole landing.
 */
export function recordRunPeak(dir: string, rank: Priority, what: string, peakBytes: number, cgroupPeakBytes: number | null, report?: (line: string) => void, wholeLanding = false): void {
  appendTrial(dir, { kind: "run-peak", rank, what, basis: RUN_PEAK_BASIS, peak_bytes: peakBytes, cgroup_peak_bytes: cgroupPeakBytes, whole_landing: wholeLanding }, report);
}

/**
 * A gate run's own sampler of what it holds, on RUN_PEAK_BASIS, run on the
 * runner's memory clock. A landing run samples the landing's rank slice, the
 * slice whose holding the headroom subtracts, so the p90 and what is
 * subtracted from it are one measure; any other run samples its own group.
 * A landing run also keeps the most memory stall (`full` avg10) its slice
 * showed, and writes `landing-pressure` at its start and end. Evidence and
 * sizing only: a reading that fails is skipped, never the run's failure.
 */
export class RunPeakSampler {
  readonly group: string;
  private readonly host: HostObservations;
  private readonly landing: boolean;
  private peak: number | null = null;
  private fullAvg10Max: number | null = null;
  constructor(host: HostObservations, rank: Priority, runGroup: string) {
    this.host = host; this.landing = rank === "landing";
    this.group = this.landing ? rankGroup(host, "landing") : runGroup;
  }
  sample(): void {
    try { const held = parseUnreclaimed(this.host.cgroupText(this.group, "memory.stat")); this.peak = Math.max(this.peak ?? 0, held); }
    catch { /* the last reading stands */ }
    if (!this.landing) return;
    try { const full = this.host.cgroupPressure(this.group).resources.memory.full.avg10; this.fullAvg10Max = Math.max(this.fullAvg10Max ?? 0, full); }
    catch { /* the last reading stands */ }
  }
  /** The most it held, or null before any reading. */
  peakBytes(): number | null { return this.peak; }
  /** A landing run's `landing-pressure` record for `phase`, in `dir`'s trial log; none for any other run. */
  pressure(dir: string, id: string, phase: "start" | "end", report?: (line: string) => void): void {
    if (!this.landing) return;
    const quiet = <T>(read: () => T): T | null => { try { return read(); } catch { return null; } };
    const reading = (read: () => PressureReading) => quiet(() => {
      const { some, full } = read().resources.memory;
      return { some_avg10: some.avg10, full_avg10: full.avg10, some_total_usec: some.totalUsec, full_total_usec: full.totalUsec };
    });
    appendTrial(dir, { kind: "landing-pressure", id, phase, cgroup: this.group, slice: reading(() => this.host.cgroupPressure(this.group)),
      machine: reading(() => this.host.machinePressure()), ...(phase === "end" ? { slice_full_avg10_max: this.fullAvg10Max } : {}) }, report);
  }
}

// ---------------------------------------------------------------------------
// The machine as admission reads it.
// ---------------------------------------------------------------------------

const MANAGER = /^(\/user\.slice\/user-\d+\.slice\/user@\d+\.service)(?:\/|$)/;

/** The cgroup of `nts.slice`, under the user manager this process runs beneath. */
export function rankParentGroup(host: Pick<HostObservations, "ownCgroup">): string {
  const own = host.ownCgroup(), manager = MANAGER.exec(own)?.[1];
  const uid = process.getuid?.() ?? 1000;
  return `${manager ?? `/user.slice/user-${uid}.slice/user@${uid}.service`}/${RANK_SLICE}`;
}

/** The cgroup of a rank's slice. */
export const rankGroup = (host: Pick<HostObservations, "ownCgroup">, rank: Priority) => `${rankParentGroup(host)}/${RANK_SLICES[rank]}`;

/**
 * What a decision reads, through `host`; the landing peaks from `dir`'s trial
 * log; the admitted jobs' growth from `growth` (memory-ledger.ts's
 * `ledgerGrowth` over the same ledger).
 */
export function liveObservation(host: HostObservations, dir: string, growth: () => readonly AdmittedGrowth[]): AdmissionObservation {
  const { availableBytes } = host.memory();
  const memoryFullAvg10 = host.machinePressure().resources.memory.full.avg10;
  const landing = rankGroup(host, "landing");
  let landingChargeBytes: number | null = null, landingUnread: string | undefined;
  // No `nts.slice` or landing slice yet is no landing. The machine's memory
  // and pressure above decide, and fail by name when they cannot be read.
  try {
    if (host.cgroupChildren(rankParentGroup(host)).includes(landing)) {
      const population = host.cgroupPopulation(landing);
      if (population.pids.length + population.unnamed > 0) landingChargeBytes = parseUnreclaimed(host.cgroupText(landing, "memory.stat"));
    }
  } catch (error) {
    if (!(error instanceof HostObservationError)) throw error;
    landingUnread = error.message;
  }
  return { availableBytes, memoryFullAvg10, landingChargeBytes, landingP90Bytes: landingProtection(dir), ...(landingUnread ? { landingUnread } : {}), growth: growth() };
}

/**
 * What a start record keeps beyond its decision, for the trial's report: the
 * landing slice's protection as the kernel holds it (`memory.low`) and its
 * low/high events; each rank slice's memory stall (memory.pressure `some`
 * total) and high events. Read only for the record: a reading that fails is
 * recorded as null. The machine's OOM kills are the kernel journal's.
 */
export function trialSample(host: HostObservations): Record<string, unknown> {
  const quiet = <T>(read: () => T): T | null => { try { return read(); } catch { return null; } };
  const events = (group: string) => quiet(() => Object.fromEntries(host.cgroupText(group, "memory.events").trim().split("\n").map(line => {
    const [name, value] = line.split(" "); return [name, Number(value)];
  })));
  const ranks = Object.fromEntries(PRIORITIES.map(rank => {
    const group = rankGroup(host, rank);
    return [rank, {
      memory_low: quiet(() => host.cgroupText(group, "memory.low").trim()),
      memory_high: quiet(() => host.cgroupText(group, "memory.high").trim()),
      events: events(group),
      stall_some_usec: quiet(() => host.cgroupPressure(group).resources.memory.some.totalUsec),
      stall_full_usec: quiet(() => host.cgroupPressure(group).resources.memory.full.totalUsec),
    }];
  }));
  return { ranks, nts_memory_low: quiet(() => host.cgroupText(rankParentGroup(host), "memory.low").trim()) };
}

// ---------------------------------------------------------------------------
// Waiting in line.
// ---------------------------------------------------------------------------

export type LiveAdmissionOptions = {
  rank: Priority; what: string;
  /** The ledger directory whose line it waits in and whose trial log it writes. */
  dir: string;
  host: HostObservations;
  /** What the ledger would have reserved for it, for the trial's size classes. */
  askedBytes?: number;
  key?: string;
  signal?: AbortSignal;
  report?: (line: string) => void;
  everyMs?: number;
  /** Await the next observation during an admission replay. */
  wait?: () => Promise<void>;
  /** The admitted jobs' growth still to come, in `dir`'s ledger (memory-ledger.ts's `ledgerGrowth`). */
  growth: () => readonly AdmittedGrowth[];
  /** The decision's observation; production reads the machine through `host` and the growth through `growth`. */
  observe?: () => AdmissionObservation;
  /** This process, as its waiter names it, and whether a waiter's process still runs (memory-ledger.ts's processIdentity). */
  self: WaiterProcess;
  alive: (waiter: WaiterProcess) => boolean;
  /** Before deciding: sets the rank slices' kernel properties (rank-slices.ts). Absent, nothing is set. */
  prepare?: (observation: AdmissionObservation) => void;
  /** The trial sample a start records; production reads the machine (`trialSample`). Absent, none is kept. */
  sample?: () => Record<string, unknown>;
  /** The start's id: the ledger entry it admits, which its follow names too. A fresh one when absent. */
  id?: string;
  /**
   * Whether this process takes the start's `settled` sample itself. False
   * when another process or thread follows the job (`TrialFollow`): a
   * process that becomes its command (admit.ts) never reaches its timer.
   */
  settle?: boolean;
};

export type LiveStart = { id: string; waitedMs: number; decision: StartDecision; observation: AdmissionObservation };

/**
 * A start the line has decided whose job is not counted yet: its waiter
 * stays in the line, so the head rule holds everyone of its rank or lower
 * behind it, until its holder has made it count (its ledger entry is
 * admitted) and calls `started`, which leaves the line and records the start.
 * `leave` leaves the line without a start (the admission failed, or must be
 * decided again). `arrived` and `from` re-enter the line in the same place.
 */
export type HeldLiveStart = LiveStart & { arrived: number; from: number; started(): void; leave(): void;
  /**
   * Decides again, from the line and the machine as they are now: its holder
   * asks under the ledger's lock, in the step that admits its entry, so two
   * admissions are one after the other and the later counts the earlier.
   */
  recheck(): StartDecision };

/**
 * Waits in `dir`'s line at `rank` until `decideStart` lets this process
 * start; leaves the line on start, abort or failure. Records the start.
 * For a job whose memory nothing counts but its own slice (the full check's
 * measured runs, #1201); a job the ledger counts holds its place (`holdLive`).
 */
export async function admitLive(options: LiveAdmissionOptions): Promise<LiveStart> {
  const held = await holdLive(options);
  held.started();
  return held;
}

/**
 * Waits in `dir`'s line at `rank` until `decideStart` lets this process
 * start, and returns still in the line (`HeldLiveStart`); leaves it on abort
 * or failure. Each decision reads the line before the growth. The decision
 * that counts is its holder's `recheck` under the ledger's lock: a job ordered
 * behind a newer arrival of its own rank (the same millisecond) would not be
 * seen ahead by it, so only a locked recheck that sees every admitted entry
 * makes two starts in one burst count each other.
 */
export async function holdLive(options: LiveAdmissionOptions & { arrived?: number; from?: number }): Promise<HeldLiveStart> {
  const { rank, what, dir, host } = options;
  const report = options.report ?? console.error;
  const { pid, boot, start } = options.self;
  const waiter: Waiter = { id: options.id ?? randomUUID(), rank, arrived: options.arrived ?? host.wallNow(), pid, boot, start, what };
  const observe = options.observe ?? (() => liveObservation(host, dir, options.growth));
  const wait = options.wait ?? (()=>pause(options.everyMs ?? ADMISSION_POLL_MS,undefined,{signal:options.signal}));
  const from = options.from ?? host.now();
  let file: string | undefined, reportedAt: number | undefined, prepared = false, heldBy: string | undefined;
  try {
    file = enterLine(dir, waiter);
    // The line first, then the machine: a job that has left the line was
    // counted before it left, so one that is not seen ahead is counted.
    const decideNow = () => {
      const line = readLine(dir, options.alive);
      return { line, observation: observe() };
    };
    for (;;) {
      options.signal?.throwIfAborted();
      let line: Waiter[];
      let observation: AdmissionObservation;
      try { ({ line, observation } = decideNow()); }
      catch (error) {
        if (!(error instanceof HostObservationError)) throw error;
        // A missing observation is named; the job waits for it rather than starting blind.
        if (reportedAt === undefined) { reportedAt = host.now(); report(`memory: ${what} waits: admission cannot read the machine: ${error.message}`); }
        await wait();
        continue;
      }
      if (!prepared && options.prepare) { options.prepare(observation); prepared = true; }
      const decision = decideStart(waiter, line, observation);
      if (decision.start) {
        const inLine = file;
        file = undefined;
        let done = false;
        const leave = () => { if (!done) { done = true; leaveLine(inLine); } };
        const started = () => {
          if (done) return;
          leave();
          const waitedMs = host.now() - from;
          if (reportedAt !== undefined) report(`memory: ${what} starts after ${Math.round(waitedMs / 1000)} s (${rank}): ${gib(decision.roomBytes)} of room`);
          appendTrial(dir, { kind: "start", id: waiter.id, rank, what, ...(options.key ? { key: options.key } : {}),
            asked_bytes: options.askedBytes ?? null, waited_s: waitedMs / 1000, room_bytes: decision.roomBytes, headroom_bytes: decision.headroomBytes,
            growth_bytes: decision.growthBytes, growth: countedGrowth(rank, observation.growth).map(job => ({ id: job.id, what: job.what, rank: job.rank, bytes: job.bytes })),
            available_bytes: observation.availableBytes, memory_full_avg10: observation.memoryFullAvg10, landing_charge_bytes: observation.landingChargeBytes,
            landing_p90_bytes: observation.landingP90Bytes, ...(observation.landingUnread ? { landing_unread: observation.landingUnread } : {}), ...(options.sample ? { sample: options.sample() } : {}) }, report);
          if (options.sample && options.settle !== false) settle(dir, waiter.id, host, report);
        };
        const recheck = (): StartDecision => {
          try { const now = decideNow(); return decideStart(waiter, now.line, now.observation); }
          catch (error) {
            if (!(error instanceof HostObservationError)) throw error;
            return { ...decision, start: false, reason: `admission cannot read the machine: ${error.message}` };
          }
        };
        return { id: waiter.id, waitedMs: host.now() - from, decision, observation, arrived: waiter.arrived, from, started, leave, recheck };
      }
      const now = host.now();
      // Said when it starts waiting, when what holds it changes (a job ahead,
      // the room, the pressure), and every WAIT_REPORT_MS while it lasts.
      const holds = decision.head !== null ? "ahead" : decision.roomBytes < START_FLOOR_BYTES ? "room" : "pressure";
      if (reportedAt === undefined || now - reportedAt >= WAIT_REPORT_MS || holds !== heldBy) {
        report(`memory: ${what} ${reportedAt === undefined ? "waits" : `still waits after ${Math.round((now - from) / 1000)} s`} (${rank}): ${decision.reason}`);
        reportedAt = now; heldBy = holds;
      }
      await wait();
    }
  } catch (error) {
    // Withdrawn: the caller's own reason, not the timer's.
    throw options.signal?.aborted ? options.signal.reason : error;
  } finally {
    if (file !== undefined) leaveLine(file);
  }
}

/** The machine now, as a `settled` record keeps it: the trial's measure of starts in a burst. */
function settledRecord(dir: string, id: string, host: HostObservations, report: (line: string) => void): void {
  try {
    appendTrial(dir, { kind: "settled", id, available_bytes: host.memory().availableBytes, memory_full_avg10: host.machinePressure().resources.memory.full.avg10 }, report);
  } catch { /* the sample is evidence only */ }
}

/** The machine a minute after a start, if this process still runs then and its event loop is free. */
function settle(dir: string, id: string, host: HostObservations, report: (line: string) => void): void {
  setTimeout(() => settledRecord(dir, id, host, report), SETTLE_MS).unref();
}

/** What a follow reads of a job's cgroup: its memory stall totals and the kernel's kills there. */
export type CgroupMemoryReading = { group: string; identity: string; stallSomeUsec: number; stallFullUsec: number; oomKill: number };

/** A cgroup's reading through `host`, or null when it cannot be read (gone, or never there). */
export function cgroupMemoryReading(host: Pick<HostObservations, "cgroupPressure" | "cgroupText">, group: string): CgroupMemoryReading | null {
  try {
    const pressure = host.cgroupPressure(group);
    const kills = Number(/^oom_kill (\d+)$/m.exec(host.cgroupText(group, "memory.events"))?.[1] ?? NaN);
    if (!Number.isSafeInteger(kills)) return null;
    return { group, identity: pressure.identity, stallSomeUsec: pressure.resources.memory.some.totalUsec, stallFullUsec: pressure.resources.memory.full.totalUsec, oomKill: kills };
  } catch { return null; }
}

/**
 * Follows one started job for the trial log, from a process or thread that
 * lives as long as the job does (memory-watch.ts, or the job's own release):
 * `tick` writes its `settled` sample once SETTLE_MS have passed since `from`;
 * `observe` reads its cgroup, keeping the first and the newest reading of the
 * cgroup it is in now (a job that moves into a scope of its own starts that
 * scope's counters afresh); `end` writes its `end` record once.
 */
export class TrialFollow {
  readonly id: string;
  private readonly dir: string;
  private readonly host: HostObservations;
  private readonly options: { from?: number; settle?: boolean; report?: (line: string) => void };
  private readonly from: number;
  private settled = false;
  private ended = false;
  private first: CgroupMemoryReading | null = null;
  private last: CgroupMemoryReading | null = null;
  constructor(dir: string, id: string, host: HostObservations, options: { from?: number; settle?: boolean; report?: (line: string) => void } = {}) {
    this.dir = dir; this.id = id; this.host = host; this.options = options;
    this.from = options.from ?? host.now();
  }
  tick(): void {
    if (this.settled || this.options.settle === false || this.host.now() - this.from < SETTLE_MS) return;
    this.settled = true;
    settledRecord(this.dir, this.id, this.host, this.options.report ?? console.error);
  }
  observe(group: string | null): void {
    // Evidence only: a reading that fails is skipped, never the job's failure.
    if (group === null) return;
    const reading = cgroupMemoryReading(this.host, group);
    if (reading === null) return;
    if (this.last === null || this.last.identity !== reading.identity) this.first = reading;
    this.last = reading;
  }
  /** Its end, with the most its cgroup held (null when that could not be read). */
  end(peakBytes: number | null): void {
    if (this.ended) return;
    this.ended = true;
    const { first, last } = this;
    appendTrial(this.dir, { kind: "end", id: this.id, peak_bytes: peakBytes, cgroup: last?.group ?? null,
      ...(first && last ? { stall_some_s: (last.stallSomeUsec - first.stallSomeUsec) / 1e6, stall_full_s: (last.stallFullUsec - first.stallFullUsec) / 1e6, oom_kill: last.oomKill - first.oomKill }
        : { unread: "the job's cgroup could not be read" }) }, this.options.report ?? console.error);
  }
}
