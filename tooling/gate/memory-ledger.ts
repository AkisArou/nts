import {assertStateVersion,assertWritableState} from './state-version.ts';
import {registerCommandCloser} from '../differential/command-entry/main.ts';
// The machine's memory ledger: one admission for every heavy job, whoever runs
// it -- the landing check, an agent's build, the full check -- so that no two
// jobs count on the same free memory. `reserve` waits until a job may start;
// `node tooling/gate/admit.ts` runs any command through it.
//
// **A job reserves what it will hold at its peak, and starts when that fits.**
// MemAvailable already counts what running jobs hold now. What it cannot see
// is what they will still take, so an admitted job counts as pending by what
// it has not used yet:
//
//   pending = the sum, over live reservations, of max(0, reserved - used)
//   admitted when MemAvailable - pending >= its bytes + SYSTEM_FLOOR_BYTES
//
// An unmeasured job has no forecast. It asks only for the margin on its live
// use (MemAvailable already excludes that use), and promises live use plus
// that margin at every decision. Its watcher records its peak for next time.
//
// **"Used" is counted in MemAvailable's own currency**: what the job holds
// that nobody else can have. MemAvailable already counts a job's file cache
// and reclaimable slab as available; counting them as used as well would
// count that memory twice, and admit over it. So:
//
//   - a job alone in its cgroup (everything in it is the owner or under it)
//     is that cgroup's memory.current less its file pages and reclaimable
//     slab, which also counts its kernel memory, its tmpfs pages and any
//     orphaned descendants;
//   - its processes outside that cgroup (a gate's steps run in scopes of their
//     own), and every process of a job whose cgroup it shares with others,
//     count the anonymous and shared memory they map (RssAnon + RssShmem).
//
// **The queue.** Requests wait in arrival order within a priority: the
// landing check first, then the full check's culprit-search probes, then
// agents' work, then the full check's other runs (ranks.ts). The longest
// prefix of the queue that fits together is admitted. A non-fitting head
// blocks new admissions and ordinary growth. Fitting draining growth of an
// admitted equal- or lower-priority owner may backfill: it completes already-started work whose
// release makes room for the head. The caller forbids new work while yielding.
//
// **A request the machine cannot give now holds nobody.** One that could not
// fit even were every admitted job to end -- MemAvailable is low with memory
// that nobody reserved -- waits without holding the requests behind it, says
// so, and holds them again once it could fit, so smaller ones do not starve
// it. It is not refused: a machine briefly full of memory nobody reserved
// delays a job rather than failing it. Only a request larger than the
// machine could ever give, MemTotal less the floor, is refused (`neverFits`).
//
// **A reservation yields to a request that outranks it.** For a waiting
// request's decision, each admitted reservation of lower priority counts as
// promising only what its job uses and a margin -- what a measured unit
// would reserve for that use (step-scheduling.ts's `peakReservation`) --
// never its whole ordinary size. Outstanding drained bytes retain their full
// promise until shrink returns them, and cannot be lent to a fresh borrower.
// So a lower-priority job that reserved more than it
// uses (a fixed `admit.ts --bytes` job, a census pool that has stopped
// starting cases, a gate run) never holds a request that outranks it for the
// rest of its run, whatever code it runs: nothing is rewritten, nothing is
// stopped, and its whole promise counts again once nothing outranks it. The
// ledger stays accounting only: such a job can still grow back to its whole
// reservation after the request was admitted on its smaller figure, and no
// kernel limit holds a job to its grant (anonymous memory held at MemoryHigh
// without swap stops rather than slows): a gate step's slice bounds only a
// runaway, and if the machine itself runs out, its OOM killer takes the
// lowest priority's work first (OOM_SCORE). Only a waiting request that could
// fit were every admitted job to end makes a job yield (`outranked`): a yield
// frees nothing another one could use.
//
// **A request can take over a reservation** (`replaces`): admitting it ends
// that one under the same lock, so nothing is admitted between the two, and
// its decision counts nothing promised to the one it takes over. Only a
// reservation that counts the request's memory can be taken over -- its
// owner's, as a child's is counted inside its parent's -- so the memory moves
// between two reservations of one job and never leaves another job
// unreserved. The landing check holds its build's reservation until its gate
// run's first request takes it over.
//
// **A reservation can grow and shrink**, for a job whose need moves while it
// runs (a gate run, as its steps start and end). `grow` asks for more exactly
// as a new request would: at the reservation's priority and admitted order, before later requests
// that arrived before it. Once admitted, the bytes join the reservation's own
// entry, so a job is one entry and one measure however its size moves.
// `shrink` gives bytes back at once. A growth whose reservation has ended is
// dropped by the next decision.
//
// **Owners.** A reservation lasts as long as its owner, a process named by
// boot, pid and start time; a waiting request also lasts only as long as the
// process waiting for it. When either is gone, the next decision drops its
// entry, so a crashed holder or waiter never blocks anyone. Nothing here ever
// sends a signal to any process.
//
// **Nesting.** A reservation's `env` names it to child processes. A child
// that calls `reserve` with that environment (a gate step's oracle preparation
// inside the step's reservation) runs inside it and asks for nothing. That is
// sound only where the parent's measure counts the child's memory, so a
// child outside the owner's process tree and cgroup is refused.
//
// **A reservation made inside another job's draws on it first.** A request
// that holds a reservation of its own from inside another job's -- the one it
// names (`drawsOn`: a gate run's, of the admit.ts job or the gate step it was
// started in), else its nearest ancestor process's -- takes what that one
// has unused first, and asks the queue only for the rest. One the other
// covers whole asks the queue nothing and waits behind nobody, so a holder
// whose child needs memory never waits for itself. While the child holds
// it, what it drew is lent: the other promises that much less, and its
// measure leaves out what the child measures itself, so nothing is counted
// twice. A growth draws on the other as its reservation does; a shrink gives
// back the child's own part first.
//
// **The files**, under LEDGER_DIR or NTS_MEMORY_LEDGER: `waiting/<id>.json`
// and `admitted/<id>.json`, one entry per request, written whole and renamed
// into place; `lock`, held for every decision, so decisions are made one at a
// time and two waiters never both admit themselves on the same free memory.
// Every write holds the lock too: a growth joining its reservation and a
// shrink rewrite an entry, and only the reservation's own holder ever does.
// Releasing a reservation or withdrawing a request checks its file's version
// and removes it under the same lock.
//
// **The lock is flock(2) on `lock`,** taken by flock(1) on a descriptor this
// process holds open (as `ownerLock` in tooling/differential/oracle-emit.ts
// does). The kernel releases it when that descriptor closes, however the
// process ends. A lock directory or an O_EXCL file stays behind when its
// holder crashes, and could only be taken back by checking that its writer is
// dead and then removing it. Two waiters can both make that check, and the
// second then removes the lock the first has just taken again.
//
// **A wait leaves a history** (ledger-history-record.ts): the waiting process
// appends a record of its decision when its wait starts, at each holders
// census, and when it is admitted, after the decision and outside the lock.
// Admission never reads it, and a failed write changes nothing but the record.
//
// **What a job reserves is what it was measured to hold** (`reserveJob`,
// `admit.ts --key`): a job names a key, and its reservation comes from the
// peaks its earlier runs left in the scheduling history of the tree it runs
// in (step-scheduling.ts). A watcher (memory-watch.ts), started once the job
// is admitted, samples what the reservation's measure holds every second, and
// the peak goes to that history when the reservation ends. An entry says
// which of its keys were sized without a measurement of their own
// (`unmeasured`), and which have held more than they reserved (`over`).
import {hostObservations,hostObservationEnvironment,HostObservationError,cgroupOwnershipPopulation,cgroupOwnershipAccounted,retainedCgroupCharge,retainedCgroupPopulation,parseMemory,parseProcessCharge,parseCgroupCharge,type HostObservations} from "./host-observations.ts";
import { spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, unlinkSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as pause } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { Worker } from "node:worker_threads";
import {workerLifecycle,workerDrainClock,newWorkerTerminal} from "./worker-lifecycle.ts";
import {hostInfrastructure} from "./host-infrastructure.ts";
import {peakWatcherScope} from "./memory-watch-scope.ts";
import {toolingSliceArgs,toolingSlice} from "./tooling-slice.ts";
import {ToolingInstrumentError} from "./step-result.ts";
import {readProcessStat,readProcessStats} from "../differential/process-stat/main.ts";
import {CPU_WEIGHT,OOM_SCORE,PRIORITIES,PRIORITY_ENV,priorityOf,type Priority} from "./ranks.ts";
import { historyFile, KEY, TOOLING_ROOT, peakReservation, RESERVATION_PER_PEAK, bindJobBasis, jobReservation, writeCostHistory, CASE_KEYS, caseKeyRefusal, dropCaseKeyJobRow, caseHistoryFile, caseMemoryKey, caseReservation, readCaseHistory, writeCaseHistory, type JobBasis, type MemorySizing } from "./step-scheduling.ts";
import {caseIdentity} from "./case-memory.ts";
import {describeHolders,memoryHolders,type HeldPart,type MemoryHolders} from "./memory-holders.ts";
import {appendLedgerHistory,LEDGER_HISTORY_VERSION,type LedgerHistoryKind,type LedgerHistoryRecord} from "./ledger-history-record.ts";
import {appendTrial,holdLive,readLine,trialSample,TrialFollow,type AdmissionObservation,type AdmittedGrowth,type HeldLiveStart} from "./live-admission.ts";
import {keepRankSlices} from "./rank-slices.ts";
import {fileLockDeadline,lockFileSync,waitForFileLock,type FileLock} from "../differential/file-lock.ts";
export type {HeldPart} from "./memory-holders.ts";

/** Kept free beyond every reservation, for the rest of the system. */
export const SYSTEM_FLOOR_BYTES = 2 * 2 ** 30;
/**
 * The machine's ledger, in the admission trial of #1144: it records what it
 * would have reserved and admits at once, while the live line
 * (live-admission.ts) decides who starts. Its own directory, so a tree whose
 * code predates the trial, which still waits in PRE_TRIAL_LEDGER_DIR, never
 * reads an entry this code writes, nor this code one of its.
 */
export const LEDGER_DIR = join(homedir(), ".cache/nts-gate/admission-trial");
/** The ledger older code still admits by; its history is the trial's measured baseline (ledger-history.ts). */
export const PRE_TRIAL_LEDGER_DIR = join(homedir(), ".cache/nts-gate/admission");
/** The reservation a child process runs inside; `Reservation.env` sets it. */
export const RESERVATION_ENV = "NTS_MEMORY_RESERVATION";
/** Another ledger directory, for tests; `Reservation.env` passes it on. */
export const LEDGER_ENV = "NTS_MEMORY_LEDGER";
// The ranks themselves, and what each gets from the kernel, are ranks.ts's.
export {CPU_WEIGHT,OOM_SCORE,PRIORITIES,PRIORITY_ENV,priorityOf,type Priority};

/**
 * Raises this process's OOM score adjustment, which its children inherit, to
 * its priority's; never lowers it, which an unprivileged process cannot. It
 * says why it could not, and the work runs all the same.
 */
export function rankForOom(priority: Priority, report: (line: string) => void = () => {}): void {
  adjustOom(priority, "raise", report);
}

/**
 * Sets this process's OOM score adjustment, which its children inherit, to
 * `priority`'s, lowering it where needed, for a launcher whose code places
 * the work it starts at a rank of its own: the full check's measurement
 * places a culprit-search probe, started inside the full check's unit at its
 * 500, at the probe's 200. The kernel lets an unprivileged process lower its
 * score only as far as its manager's floor (the user manager's 100); below
 * that it says why, and the work runs at the score it has, which the OOM
 * killer reaches sooner, never later.
 */
export function placeForOom(priority: Priority, report: (line: string) => void = () => {},score?:{read:()=>string;write:(score:string)=>void}): void {
  adjustOom(priority, "place", report,score);
}

/** The one owner of this process's OOM score: `raise` only ever raises it; `place` sets it exactly. */
function adjustOom(priority: Priority, how: "raise" | "place", report: (line: string) => void,score?:{read:()=>string;write:(score:string)=>void}): void {
  const path = "/proc/self/oom_score_adj", wanted = OOM_SCORE[priority];
  try {
    const now = Number(score?score.read():readFileSync(path, "utf8"));
    if (how === "raise" ? now < wanted : now !== wanted) {
      if(score)score.write(String(wanted));else writeFileSync(path, String(wanted));
    }
  } catch (error) {
    report(`memory: cannot ${how === "raise" ? "raise this process's OOM score to" : "place this process's OOM score at"} its ${priority} priority's ${wanted}: ${(error as Error).message}`);
  }
}

const POLL_MS = 1000;
const LOCK_RETRY_MS = 20;
const ID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

const UNITS: Readonly<Record<string, number>> = { "": 1, k: 2 ** 10, m: 2 ** 20, g: 2 ** 30, t: 2 ** 40 };

/** A size as people write one: a count of bytes, or 512M, 8G, 1.5GiB. The units are binary. */
export function parseBytes(text: string): number {
  const match = /^(\d+(?:\.\d+)?)(?:([kmgt])(?:i?b)?|b)?$/i.exec(text.trim());
  const bytes = match ? Math.round(Number(match[1]) * UNITS[(match[2] ?? "").toLowerCase()]!) : NaN;
  if (!Number.isSafeInteger(bytes) || bytes <= 0) throw new RangeError(`not a size: ${JSON.stringify(text)} (say 8G, 512M or 1048576)`);
  return bytes;
}

/** A size as the ledger reports one: 8.0 GiB, 512.0 MiB. */
export const gib = (bytes: number) => bytes >= 2 ** 30 || bytes <= -(2 ** 30) ? `${(bytes / 2 ** 30).toFixed(1)} GiB` : `${(bytes / 2 ** 20).toFixed(1)} MiB`;

// ---------------------------------------------------------------------------
// What the host says, parsed.
// ---------------------------------------------------------------------------

export type Meminfo = { availableBytes: number; totalBytes: number };

/** MemAvailable and MemTotal from /proc/meminfo's format, or null without both. */
export const parseMeminfo = parseMemory;

/** The complete resource view this run owns, or the live adapter. */
export function machineMemory(env:NodeJS.ProcessEnv=process.env):Meminfo {
  return hostObservations(env).memory();
}

/**
 * Why a reservation of `bytes` can never be admitted on a machine of
 * `totalBytes`, in the words a refused request gets; null when it can.
 * `asks` names the request: "<what> asks 8.0 GiB".
 */
export function neverFits(bytes: number, totalBytes: number, asks: string): string | null {
  if (bytes + SYSTEM_FLOOR_BYTES <= totalBytes) return null;
  return `memory: ${asks}, which can never fit: the machine has ${gib(totalBytes)}, and ${gib(SYSTEM_FLOOR_BYTES)} of it is kept for the system`;
}

/** What a process maps that no other job can have: its anonymous and shared memory, from /proc/<pid>/status. */
export const processCharge = parseProcessCharge;
export const cgroupCharge = parseCgroupCharge;

const gone = (error: unknown) => ["ENOENT", "ESRCH"].includes((error as NodeJS.ErrnoException).code ?? "");

// ---------------------------------------------------------------------------
// Processes and cgroups.
// ---------------------------------------------------------------------------

/** A process, by the boot it runs in, its pid and its start time: a pid the kernel reuses names another process. */
export type ProcessIdentity = { boot: string; pid: number; start: string };

let boot: string | undefined;
const bootId = () => boot ??= readFileSync("/proc/sys/kernel/random/boot_id", "utf8").trim();

/** A running process's identity; null once it has exited, which a zombie has. */
export function processIdentity(pid: number): ProcessIdentity | null {
  const stat = readProcessStat(pid);
  return stat === undefined || !stat.live ? null : { boot: bootId(), pid, start: String(stat.started) };
}

/** Whether `who` still runs: its pid names the same process of this boot. */
export const alive = (who: ProcessIdentity) => who.boot === bootId() && processIdentity(who.pid)?.start === who.start;

type Table = ReadonlyMap<number, { ppid: number }>;

function processTable(): Map<number, { ppid: number }> {
  const table = new Map<number, { ppid: number }>();
  for (const [pid, stat] of readProcessStats(readdirSync("/proc").filter((name) => /^\d+$/.test(name)).map(Number)))
    if (stat.live) table.set(pid, { ppid: stat.parent });
  return table;
}

/** `root` and every process under it, by the parent each one names now. */
export function processTree(root: number, table: Table): Set<number> {
  const children = new Map<number, number[]>();
  for (const [pid, { ppid }] of table) {
    const siblings = children.get(ppid);
    if (siblings) siblings.push(pid);
    else children.set(ppid, [pid]);
  }
  const tree = new Set<number>();
  const next = table.has(root) ? [root] : [];
  for (let pid = next.pop(); pid !== undefined; pid = next.pop()) {
    if (tree.has(pid)) continue;
    tree.add(pid);
    next.push(...(children.get(pid) ?? []));
  }
  return tree;
}

/**
 * Whether a cgroup listing `members` holds only `owner` and processes under
 * it, so that its charge is the owner's job. A member gone since the listing
 * is passed over: it holds no process memory now.
 */
export function ownedBy(owner: number, members: readonly number[], table: Table): boolean {
  const tree = processTree(owner, table);
  return members.every(pid => !table.has(pid) || tree.has(pid));
}

function cgroupOf(pid: number): string | null {
  try { return readFileSync(`/proc/${pid}/cgroup`, "utf8").split("\n").find(line => line.startsWith("0::"))?.slice(3) ?? null; }
  catch (error) { if (gone(error)) return null; throw error; }
}

const accounted = cgroupOwnershipAccounted;
const within = (path: string, group: string) => path === group || path.startsWith(`${group}/`);

/** The owner's cgroup when it is the owner's own and has memory accounting. */
function ownCgroup(pid: number, host:HostObservations): CgroupRef | null {
  const path = cgroupOf(pid);
  if (path === null || path === "/" || !accounted(path)) return null;
  // Listed before the table, so a process started in between is one the
  // members started: a process enters a cgroup by being forked in it.
  const population = cgroupOwnershipPopulation(path);
  // An unnamed member cannot certify exclusive ownership. Keep the existing
  // process-tree measure rather than attributing an unknown process.
  return !population.unnamed && ownedBy(pid, population.pids, processTable()) ? host.acquireCgroup(path) : null;
}

function readProcessCharge(pid: number, host:HostObservations): number {
  try { return host.processCharge(pid); }
  catch (error) { if (gone(error)) return 0; throw error; }
}

const NONE: ReadonlySet<number> = new Set();

/**
 * What an admitted job uses now. `table` is read once per decision, when a
 * tree is measured. `exclude`, processes in the measure that are not the
 * job's to count -- the watcher of its peak, in the job's cgroup; what a
 * reservation drawn on this one measures itself -- are not counted.
 */
function measured(entry: LedgerEntry, table: () => Table, exclude: ReadonlySet<number> = NONE, host:HostObservations=hostObservations()): number {
  return usedOf(measuredParts(entry, table, exclude, host, false));
}

/**
 * The same measure as parts, each in the cgroup that holds it: the cgroup's
 * charge, and each tree process outside it. `where` names a tree process's own
 * cgroup (for the holders census); a decision only sums, so it reads none.
 * A process inside the measured cgroup is already in its charge: a tree
 * process is counted only outside it.
 */
function measuredParts(entry: LedgerEntry, table: () => Table, exclude: ReadonlySet<number>, host:HostObservations, where: boolean): HeldPart[] {
  const { tree, cgroup } = entry.measure;
  const parts: HeldPart[] = [];
  let inside: ReadonlySet<number> = NONE;
  if (cgroup !== null) {
    let bytes = retainedCgroupCharge(host,cgroup);
    const members = tree || exclude.size ? retainedCgroupPopulation(host,cgroup).pids : [];
    if (tree) inside = new Set(members);
    for (const pid of members) if (exclude.has(pid)) bytes -= readProcessCharge(pid, host);
    parts.push({ group: cgroup.path, bytes: Math.max(0, bytes) });
  }
  if (tree) for (const pid of processTree(entry.owner.pid, table())) {
    if (inside.has(pid) || exclude.has(pid)) continue;
    const bytes = readProcessCharge(pid, host);
    if (bytes > 0) parts.push({ group: where ? cgroupOf(pid) : null, bytes });
  }
  return parts;
}

const usedOf = (parts: readonly HeldPart[]) => Math.max(0, parts.reduce((sum, part) => sum + part.bytes, 0));

/** What a test's `used` reading says, as one part in the entry's own measured cgroup. */
const suppliedParts = (entry: LedgerEntry, bytes: number): HeldPart[] => [{ group: entry.measure.cgroup?.path ?? null, bytes }];

/** Whether `pid`'s memory is in what `entry` measures: its owner's tree, or its cgroup. */
function counts(entry: LedgerEntry, pid: number): boolean {
  if (entry.measure.tree) {
    for (let at: number | undefined = pid, hops = 0; at !== undefined && at > 0 && hops < 65536; hops++) {
      if (at === entry.owner.pid) return true;
      at = readProcessStat(at)?.parent;
    }
  }
  const group = entry.measure.cgroup, own = group === null ? null : cgroupOf(pid);
  return group !== null && own !== null && within(own, group.path);
}

// ---------------------------------------------------------------------------
// The queue.
// ---------------------------------------------------------------------------

export type Queued = { id: string; bytes: number; priority: Priority; seq: number;
  /** An admitted job's order, inherited by its growth and borrowers. New jobs use seq. */
  order?: number;
  /** Only an admitted owner's already-started work may drain past a blocked head. */
  grows?: string | null; draining?: boolean;
};

const rank = (priority: Priority) => PRIORITIES.indexOf(priority);

/** Priority first; admitted work keeps its place, then requests retain arrival order. */
export function queueOrder(a: Pick<Queued, "priority" | "seq" | "order">, b: Pick<Queued, "priority" | "seq" | "order">): number {
  return rank(a.priority) - rank(b.priority) || (a.order ?? a.seq) - (b.order ?? b.seq) || a.seq - b.seq;
}

/**
 * The requests that may start now, with `room` bytes free beyond what is
 * pending and the floor: the longest prefix of the queue whose requests fit
 * together. Behind its first nonfit, only fitting draining growth of an
 * admitted equal- or lower-priority owner may finish. Fresh admissions and ordinary
 * growth never bypass that head, which retains its priority and place.
 */
function queuePlan(room: number, queue: readonly Queued[]): {admitted:Set<string>;backfilled:Set<string>} {
  const admitted = new Set<string>(), backfilled = new Set<string>();
  let left = room;
  let blocked: Queued | undefined;
  for (const request of [...queue].sort(queueOrder)) {
    if (blocked !== undefined && !(request.draining === true && typeof request.grows === 'string'
      && rank(request.priority) >= rank(blocked.priority))) continue;
    if (request.bytes > left) { blocked ??= request; continue; }
    left -= request.bytes;
    admitted.add(request.id);
    if(blocked!==undefined)backfilled.add(request.id);
  }
  return {admitted,backfilled};
}
export function admissible(room: number, queue: readonly Queued[]): Set<string> { return queuePlan(room,queue).admitted; }

// ---------------------------------------------------------------------------
// The files.
// ---------------------------------------------------------------------------

export type CgroupRef = { path: string; inode: string };
/** What counts as the job's memory: its owner's process tree, a cgroup, or both (the cgroup, and the tree's processes outside it). */
export type Measure = { tree: boolean; cgroup: CgroupRef | null };
export type LedgerEntry = {
  version: 2 | 3 | 4; id: string; seq: number; bytes: number; what: string; priority: Priority;
  owner: ProcessIdentity; waiter: ProcessIdentity; measure: Measure; since: string;
  /** For a waiting request to grow an admitted reservation, that reservation's id; null for one of its own. */
  grows: string | null;
  /** Growth only: completes the owner's finite cohort of already-started work. */
  draining?: boolean;
  /** Admitted only: grant bytes still protected for that cohort; shrink returns them first. */
  drained?: number;
  /** The steps or jobs this reservation sized without a measurement of their own in their history. */
  unmeasured?: string[];
  /** An unmeasured job promises its live use and margin, rather than a forecast. */
  liveUse?: boolean;
  /**
   * Its bytes are a size its caller stated (`admit.ts --bytes`), not a
   * forecast from measured peaks: the live line counts only its live use's
   * margin as its growth still to come (`ledgerGrowth`).
   */
  declared?: boolean;
  /**
   * The growth still to come its holder computes from its parts' own
   * measures (a gate run, over its running steps: run.mjs), which the live
   * line counts in place of the ledger's own reading (`ledgerGrowth`). A
   * growth admitted into the entry adds its measured peak until the holder
   * publishes again (`Reservation.toCome`).
   */
  toCome?: number;
  /** Largest live sample observed by this job's peak watcher. */
  sampledPeak?: number;
  /** The steps or jobs of this reservation that held more than they reserved. */
  over?: string[];
  /** For a request of its own, the admitted reservation it takes over: admitting it ends that one. */
  replaces?: string;
  /**
   * The admitted reservation of an ancestor process this one draws on: it
   * takes what that one has unused first, and asks the ledger only for the
   * rest. A growth draws on it as its reservation does.
   */
  drawsOn?: string;
  /** Of an admitted reservation that draws on another, the bytes of it that came from that one. */
  drawn?: number;
  /** Of a waiting request, whether its last decision found it could fit were every admitted job to end. */
  fits?: boolean;
};
type State = "waiting" | "admitted";
const LEDGER_READER_VERSION=4;
/** What an older reader's operator does on meeting a newer entry. */
const LEDGER_REMEDY="this tree's ledger reader predates the protocol that wrote it; rebase onto main";
/**
 * The version an entry is written at: the oldest whose readers understand it.
 * A version tells an older reader that an entry's meaning is beyond it, so it
 * fails closed by name rather than deciding wrongly. Version 4 (#924) carries
 * the culprit-search rank, which a version-3 reader cannot order; version 3
 * carries protected drained bytes; version 2 everything else.
 */
const wireVersion = (entry: Pick<LedgerEntry, "priority" | "drained">): 2 | 3 | 4 =>
  entry.priority === "culprit-search" ? 4 : (entry.drained ?? 0) > 0 ? 3 : 2;

const entryPath = (dir: string, state: State, id: string) => join(dir, state, `${id}.json`);

function identity(value: unknown): value is ProcessIdentity {
  const who = value as ProcessIdentity;
  return typeof who === "object" && who !== null && typeof who.boot === "string" && Number.isSafeInteger(who.pid) && who.pid > 0 && typeof who.start === "string";
}

const keyList = (value: unknown) => value === undefined || (Array.isArray(value) && value.every(key => typeof key === "string" && KEY.test(key)));

function parseEntry(text: string, file: string): LedgerEntry {
  const parsed = JSON.parse(text) as Omit<LedgerEntry, "version" | "grows"> & { version: 1 | 2 | 3 | 4; grows?: string | null };
  assertStateVersion(parsed,LEDGER_READER_VERSION,file,LEDGER_REMEDY);
  // Version 1 has the same fields and no growth: an admit.ts from before
  // reservations could grow may still write one, so it reads as a request of
  // its own rather than one that stops every decision.
  const entry = (parsed?.version === 1 && !("grows" in parsed) ? { ...parsed, version: 2, grows: null } : parsed) as LedgerEntry;
  const measure = entry?.measure, cgroup = measure?.cgroup;
  if ((entry?.version !== 2 && entry?.version !== 3 && entry?.version !== 4)
      || typeof entry.id !== "string" || !ID.test(entry.id) || !Number.isSafeInteger(entry.seq)
      || !Number.isSafeInteger(entry.bytes) || entry.bytes <= 0 || typeof entry.what !== "string" || !PRIORITIES.includes(entry.priority)
      || entry.version !== wireVersion(entry)
      || !identity(entry.owner) || !identity(entry.waiter) || typeof entry.since !== "string" || typeof measure?.tree !== "boolean"
      || (cgroup !== null && (typeof cgroup?.path !== "string" || typeof cgroup.inode !== "string"))
      || (entry.grows !== null && (typeof entry.grows !== "string" || !ID.test(entry.grows)))
      || (entry.draining !== undefined && (typeof entry.draining !== 'boolean' || entry.grows === null))
      || (entry.drained !== undefined && (entry.grows !== null || !Number.isSafeInteger(entry.drained) || entry.drained <= 0 || entry.drained > entry.bytes))
      || !keyList(entry.unmeasured) || !keyList(entry.over)
      || (entry.liveUse !== undefined && typeof entry.liveUse !== "boolean")
      || (entry.declared !== undefined && typeof entry.declared !== "boolean")
      || (entry.toCome !== undefined && (!Number.isSafeInteger(entry.toCome) || entry.toCome < 0))
      || (entry.sampledPeak !== undefined && (!Number.isSafeInteger(entry.sampledPeak) || entry.sampledPeak <= 0))
      || (entry.replaces !== undefined && (typeof entry.replaces !== "string" || !ID.test(entry.replaces)))
      || (entry.drawsOn !== undefined && (typeof entry.drawsOn !== "string" || !ID.test(entry.drawsOn)))
      || (entry.drawn !== undefined && (!Number.isSafeInteger(entry.drawn) || entry.drawn < 0 || entry.drawn > entry.bytes))
      || (entry.fits !== undefined && typeof entry.fits !== "boolean")) {
    throw new Error(`${file} is not a memory ledger entry`);
  }
  return entry;
}

function readEntries(dir: string, state: State): LedgerEntry[] {
  let names: string[];
  try { names = readdirSync(join(dir, state)); }
  catch (error) { if (gone(error)) return []; throw error; }
  const entries: LedgerEntry[] = [];
  for (const name of names.filter(name => name.endsWith(".json"))) {
    const file = join(dir, state, name);
    let text: string;
    try { text = readFileSync(file, "utf8"); }
    catch (error) { if (gone(error)) continue; throw error; } // released since the listing
    entries.push(parseEntry(text, file));
  }
  return entries;
}

function writeEntry(dir: string, state: State, entry: LedgerEntry): void {
  const temporary = join(dir, `.tmp-${entry.id}`);
  assertWritableState(entryPath(dir,state,entry.id),LEDGER_READER_VERSION,LEDGER_REMEDY);
  assertWritableState(temporary,LEDGER_READER_VERSION,LEDGER_REMEDY);
  // The protected promise, and the culprit-search rank, change admission
  // meaning. Old readers must fail closed while either exists, and may read
  // the compatible state once it is gone.
  const wire={...entry,version:wireVersion(entry)};
  writeFileSync(temporary, `${JSON.stringify(wire)}\n`, { mode: 0o600 });
  renameSync(temporary, entryPath(dir, state, entry.id));
}

function removeQuietly(path: string): void {
  assertWritableState(path,LEDGER_READER_VERSION,LEDGER_REMEDY);
  try { unlinkSync(path); }
  catch (error) { if (!gone(error)) throw error; }
}

export type LedgerView = { waiting: (LedgerEntry & { live: boolean })[]; admitted: (LedgerEntry & { live: boolean })[] };

/** The ledger as its files stand, each entry with whether the processes it lasts for are alive. */
export function readLedger(dir: string = process.env[LEDGER_ENV] ?? LEDGER_DIR): LedgerView {
  return {
    waiting: readEntries(dir, "waiting").sort(queueOrder).map(entry => ({ ...entry, live: alive(entry.waiter) && alive(entry.owner) })),
    admitted: readEntries(dir, "admitted").sort((a, b) => a.since.localeCompare(b.since) || a.id.localeCompare(b.id)).map(entry => ({ ...entry, live: alive(entry.owner) })),
  };
}

// ---------------------------------------------------------------------------
// The lock.
// ---------------------------------------------------------------------------

export type LedgerLock = FileLock;

/** The ledger's lock, held until `release`; null while another holder has it. */
export function lockLedger(dir: string): LedgerLock | null {
  return tryLedgerLock(dir, fileLockDeadline());
}

function tryLedgerLock(dir: string, deadline: number): LedgerLock | null {
  mkdirSync(dir, { recursive: true });
  return lockFileSync(join(dir, "lock"), `the memory ledger in ${dir}`, deadline);
}

function waitLedgerLock(dir: string, deadline: number): Promise<LedgerLock | null> {
  mkdirSync(dir, { recursive: true });
  return waitForFileLock(join(dir, "lock"), `the memory ledger in ${dir}`, deadline);
}

// Cleanup must serialize with a newer writer too. A failed lock acquisition
// leaves the entry for dead-owner reclamation; it never authorizes an unlink.
// A normal decision holds this lock for milliseconds. An unavailable lock
// after the existing history-write allowance defers cleanup to reclamation.
export function releaseLedgerEntries(dir:string,ids:readonly {id:string;state:State}[],what:string,report:(line:string)=>void=console.error,
  acquire?:()=>LedgerLock|null):Promise<void>{
  const failed=(error:unknown)=>report(`memory: ${what} release cleanup failed; remaining entries left for dead-owner reclamation: ${error instanceof Error?error.message:String(error)}`);
  const remove=(lock:LedgerLock|null)=>{
    try{
      if(!lock){report(`memory: ${what} release could not lock ${dir} within its cleanup bound; entries left for dead-owner reclamation`);return;}
      const paths=ids.map(entry=>entryPath(dir,entry.state,entry.id));
      for(const path of paths)assertWritableState(path,LEDGER_READER_VERSION,LEDGER_REMEDY);
      for(const path of paths)removeQuietly(path);
    }catch(error){failed(error);}finally{lock?.release();}
  };
  try{
    if(!existsSync(dir))return Promise.resolve(); // a closed fixture/run stays gone
    const deadline=fileLockDeadline();
    const lock=acquire?acquire():tryLedgerLock(dir,deadline);
    if(lock||acquire){remove(lock);return Promise.resolve();}
    return waitLedgerLock(dir,deadline).then(remove,failed);
  }catch(error){failed(error);return Promise.resolve();}
}

// ---------------------------------------------------------------------------
// Reserving.
// ---------------------------------------------------------------------------

export type OwnerSpec = {
  /** The process the reservation lasts as long as; this one unless given. */
  pid?: number;
  /**
   * Given, the cgroup (a path under /sys/fs/cgroup) that holds the job and
   * nothing else, read alone: a gate run's slice, which holds the slice of
   * every step it starts. Absent, the owner's process tree, read through its
   * own cgroup when it has one (see the top of this file).
   */
  cgroup?: string;
  /**
   * With `cgroup`: the owner's process tree counts too, each of its
   * processes outside that cgroup by what it maps -- a gate run's runner,
   * which starts its steps in the run's slice but runs outside it. A tree
   * process inside the cgroup is already in its charge and is not counted
   * again. Without `cgroup` the measure is always the tree.
   */
  tree?: boolean;
};

export type ReserveRequest = {
  bytes: number; what: string; priority?: Priority; owner?: OwnerSpec;
  /** The steps or jobs these bytes were sized for without a measurement of their own: the entry says so. */
  unmeasured?: readonly string[];
  /** No forecast exists: admit its live margin and charge live use until its peak is known. */
  liveUse?: boolean;
  /** `bytes` is a size the caller states rather than a forecast from measured peaks (LedgerEntry.declared). */
  declared?: boolean;
  /** The holder computes its growth still to come from its parts and publishes it (LedgerEntry.toCome); this is its first figure. */
  toCome?: number;
  /** An admitted reservation this one takes over: the decision that admits it ends that one, under the same lock. */
  replaces?: string;
  /**
   * The reservation this one runs inside, though it holds one of its own (a
   * gate run started inside an admit.ts job): it draws on that one's unused
   * part first. Named, it must count this one's memory, as a parent's does
   * (`inside`); unnamed, or not counting it, it is the nearest ancestor
   * process's reservation, if one holds any.
   */
  drawsOn?: string;
};

/** One decision on one request: what it saw and what it decided. */
export type Decision = {
  id: string; what: string; admitted: boolean;
  /** This grant bypassed a non-fitting head, rather than using the ordinary prefix. */
  backfilled: boolean;
  /** For a growth, the reservation it would grow; null for a request of its own. */
  grows: string | null;
  availableBytes: number; pendingBytes: number;
  /** Free beyond pending and the floor, for the queue. */
  roomBytes: number;
  /** Requests ahead of this one in the queue. */
  ahead: number;
  /** Whether it could fit were every admitted job to end: one that could not holds nobody behind it. */
  fits: boolean;
  /** Maximum whole reservation for this decision, including the bytes it can draw from an ancestor. */
  capacityBytes: number;
  /** What it draws on the unused part of the reservation it draws on (`drawsOn`): the queue is asked only for the rest. */
  drawnBytes: number;
};


/** A second resource acquired in the same decision as memory, never while waiting for memory. */
export type JointAdmission = {
  /** Called under the ledger lock. False withdraws the memory request without losing the resource's queue position. */
  ready(): boolean;
  /** Nonblocking, under the same lock, only after memory fits. False leaves neither resource held. */
  acquire(): boolean;
};

export type ReserveOptions = {
  /** Read for RESERVATION_ENV, LEDGER_ENV and NTS_HOST_OBSERVATIONS; process.env unless given. */
  env?: NodeJS.ProcessEnv;
  /** The ledger's directory; else LEDGER_ENV, else LEDGER_DIR. */
  dir?: string;
  /**
   * Told one line when the request, or a growth of its reservation, starts
   * waiting, one when it is admitted after a wait, and one for each entry a
   * decision drops.
   */
  report?: (line: string) => void;
  /** Told every decision made on this request and on its reservation's growths. */
  observe?: (decision: Decision) => void;
  /** Withdraws the request while it waits. */
  signal?: AbortSignal;
  everyMs?: number;
  /**
   * What an admitted job uses now, in place of reading the host: for tests.
   * A number is one part in the entry's measured cgroup; parts place each
   * byte in the cgroup that holds it, as the holders census reads them.
   */
  used?: (entry: LedgerEntry) => number | readonly HeldPart[];
  joint?: JointAdmission;
  /**
   * `live`: a request of its own and each ordinary growth wait in the live
   * line (live-admission.ts); the ledger then admits at once and records what
   * it would have decided. `ledger`: the ledger's own queue decides. The
   * machine's ledger (LEDGER_DIR) is live during the trial; any other
   * directory, a test's own, keeps the ledger's queue unless told.
   */
  admission?: "live" | "ledger";
  /**
   * A follower outside this request's process writes its start's `settled`
   * and `end` records in the trial log (live-admission.ts's TrialFollow): a
   * job whose peak a watcher samples (`reserveJob`, `admit.ts --key`).
   */
  followed?: boolean;
};

export type Reservation = {
  id: string;
  /** The ledger's directory. */
  ledger: string;
  /** Inside a parent's reservation: nothing was asked, and `release` leaves the parent's. */
  inherited: boolean;
  /** Whether this reservation still has a live admitted entry. Read without the lock. */
  active(): boolean;
  /** What a child process needs to run inside this reservation. */
  env: Readonly<Record<string, string>>;
  /** Its fixed forecast, or an unmeasured job's live use and margin. */
  readonly bytes: number;
  /** Outstanding grant protected for already-started work, returned first by shrink. */
  readonly drained: number;
  /** A new observation of the enforcing ledger's whole-reservation ceiling, after an unfittable growth. */
  growthCapacity?(): number;
  /** Whether the higher head is blocked by this owner's live charge or other work. */
  higherPriorityWait?(): { id:string; shortfallBytes:number; waitsForCharge:boolean } | null;
  /**
   * Waits until `bytes` more may start, ordinarily as a new request of `bytes`
   * at this reservation's priority and admission order would, then holds them in this
   * reservation's own entry. One growth at a time; `signal` withdraws it while
   * it waits, and so does `release`. Inside a parent's reservation it asks
   * for nothing, as `reserve` does there. A live job follows its use and
   * asks nothing for explicit growth or shrink. `draining` declares only
   * already-started finite work, never the next step: it may backfill a
   * non-fitting higher head, with its promise protected until shrink/release.
   */
  grow(bytes: number, options?: { signal?: AbortSignal; draining?: boolean }): Promise<void>;
  /**
   * Gives `bytes` back without waiting in the queue: `bytes` drops when it is
   * called, and the entry once the ledger's lock is free. A reservation keeps
   * at least one byte; `release` ends it.
   */
  shrink(bytes: number): Promise<void>;
  /**
   * Whether a live request of higher priority than this reservation's waits
   * now, one that could fit were every admitted job to end; inside a
   * parent's reservation, than the parent's. Its holder should
   * then start nothing new and give back what it does not use, so that the
   * request ahead of it waits only for work already running to end: nothing
   * running is ever stopped for it. Read without the lock.
   */
  outranked(): boolean;
  /**
   * Says in the entry that `key`, a step or job of this reservation, held
   * more than it reserved. Inside a parent's reservation it says nothing:
   * the parent measures what runs inside it.
   */
  noteOver(key: string): Promise<void>;
  /**
   * Publishes the growth still to come its holder computes from its parts
   * (LedgerEntry.toCome), for the live line, as computed while it held
   * `forBytes`. It is written only if the entry still holds exactly that
   * (true), so a figure from before a growth or shrink never overwrites what
   * that change wrote; false says nothing was written, and the holder
   * computes again. Inside a parent's reservation it says nothing: the
   * parent's own measure counts what runs inside it.
   */
  toCome(bytes: number, forBytes: number): Promise<boolean>;
  /** Ends the reservation, withdrawing a growth that waits; a second call does nothing. */
  release(): void;
  /** Release has finished its locked deletion, and any sampler has exited. */
  readonly closed: Promise<void>;
};

function label(what: string): string {
  const text = String(what ?? "").replace(/\s+/g, " ").trim();
  if (!text) throw new TypeError("a reservation names what it is for");
  return text.length > 160 ? `${text.slice(0, 159)}…` : text;
}

function amount(bytes: number, what: string, verb: string): void {
  if (!Number.isSafeInteger(bytes) || bytes <= 0) throw new RangeError(`memory: ${what} ${verb} a positive whole number of bytes, not ${bytes}`);
}

const reservationEnv = (id: string, dir: string, priority: Priority): Record<string, string> => ({ [RESERVATION_ENV]: id, [PRIORITY_ENV]: priority, ...(dir === LEDGER_DIR ? {} : { [LEDGER_ENV]: dir }) });

/** The one scheduling owner of admitted work: its oldest live reserving ancestor.
 * Growth belongs to the admitted job; a new independent request owns its ticket. */
function reservationOrder(entry: LedgerEntry, admitted: ReadonlyMap<string, LedgerEntry>): {priority: Priority; order: number} {
  let owner = entry.grows === null ? entry : admitted.get(entry.grows) ?? entry;
  const seen = new Set<string>();
  for (;;) {
    if (seen.has(owner.id)) throw new Error(`memory: reservation ancestry contains a cycle at ${owner.id}`);
    seen.add(owner.id);
    const parent = owner.drawsOn === undefined ? undefined : admitted.get(owner.drawsOn);
    if (parent === undefined) return {priority: owner.priority, order: owner.seq};
    owner = parent;
  }
}
function liveReservations(dir: string): Map<string, LedgerEntry> {
  return new Map(readEntries(dir, "admitted").filter(entry => alive(entry.owner)).map(entry => [entry.id, entry]));
}

/** Resolve a launcher's rank before it sets irreversible kernel OOM scores.
 * The same scheduling owner feeds admission, growth, yield, status and handoffs. */
export function reservationPriority(priority: Priority, env: NodeJS.ProcessEnv = process.env, named = env[RESERVATION_ENV]): Priority {
  const dir = resolve(env[LEDGER_ENV] ?? LEDGER_DIR);
  const on = (named === undefined ? undefined : counting(dir, named, process.pid, undefined, "job priority"))
    ?? ancestorReservation(dir, process.pid, undefined);
  const admitted = liveReservations(dir), owner = on === undefined ? undefined : admitted.get(on);
  return owner === undefined ? priority : reservationOrder(owner, admitted).priority;
}

/**
 * Whether a request of higher priority than `priority` waits in `dir`, among
 * those whose waiter and owner are alive and that could fit were every
 * admitted job to end: one that could not is not helped by what a yield frees.
 */
function outrankedIn(dir: string, self: LedgerEntry): boolean {
  const admitted = liveReservations(dir), {priority} = reservationOrder(self, admitted);
  return readEntries(dir, "waiting").some(entry => outranks(entry, admitted, priority));
}

/** A live waiting request a job of `priority` yields to: one of higher priority that could fit were every admitted job to end. */
function outranks(entry: LedgerEntry, admitted: ReadonlyMap<string, LedgerEntry>, priority: Priority): boolean {
  return rank(reservationOrder(entry, admitted).priority) < rank(priority) && entry.fits !== false && alive(entry.waiter) && alive(entry.owner);
}

/** What a group of work waits for in the ledger: a request of its own, with what is queued ahead of it, or one it yields to. */
export type LedgerWait = { kind: "memory" | "priority"; id: string; what: string; priority: Priority; since: string;
  /** Of its own request, the first live request queued ahead of it that holds it back (one that could never fit holds nobody), or null when it waits only for room. */
  behind: { id: string; what: string; priority: Priority } | null };

/**
 * What the work in cgroup `group`, at `priority`, waits for in the ledger, as
 * an observer outside that work reads it (the full check's run bound,
 * full-check/measure-command.ts), or null. A request is the group's own when
 * its waiter or owner runs in the group, its measure lies in it, or it grows
 * a reservation that does.
 *
 * `memory`: a request of its own waits, one that could fit were every
 * admitted job to end; one that could not waits for memory nobody reserved,
 * which nothing bounds, and excuses nothing. It excuses the group whatever it
 * waits behind: a runner posts its own growth only for work it has started,
 * which its steps' bounds end, and while it yields only draining growth.
 * `priority`: it yields to the requests that outrank it (`outranks`), and the
 * decision (`admissionPlan`) would admit none of them even were the group's
 * reservations and requests to end: they wait on other work's memory, which
 * has its own bound. While one of them waits on the group's own memory, the
 * group is no more excused than a hung holder would be. Only an outranked
 * group pays for that plan: it measures every admitted job.
 */
export function ledgerWait(dir: string, group: string, priority: Priority, env: NodeJS.ProcessEnv = process.env): LedgerWait | null {
  const admitted = liveReservations(dir);
  const waiting = readEntries(dir, "waiting").filter(entry => alive(entry.waiter) && alive(entry.owner));
  const inGroup = (entry: LedgerEntry) => (entry.measure.cgroup !== null && within(entry.measure.cgroup.path, group))
    || [entry.waiter.pid, entry.owner.pid].some(pid => { const own = cgroupOf(pid); return own !== null && within(own, group); });
  return observedLedgerWait(admitted,waiting,priority,inGroup,(queued,yields)=>{
    // Were the group's reservations and requests to end, would the decision of
    // any request it yields to admit it? Then that request waits on the group.
    const host = hostObservations(env), { availableBytes } = host.memory();
    let table: Table | undefined;
    const read = () => table ??= processTable();
    const accounts = accountsOf(admitted, (entry, exclude) => measuredParts(entry, read, exclude, host, false), read, host);
    const others = new Map(admitted);
    // Move the departing group's charge from the admitted accounts to available memory.
    let freed = 0;
    for (const [id, entry] of admitted) {
      if (!inGroup(entry)) continue;
      freed += accounts.get(id)!.used;
      accounts.delete(id);
      others.delete(id);
    }
    return yields.some(self=>admissionPlan({ admitted: others, waiting: queued.filter(entry => entry.id !== self.id), self: { ...self },
      accounts, availableBytes: availableBytes + freed, liveUse: entry => usedOf(measuredParts(entry, read, NONE, host, false)) }).memoryFits);
  });
}

/** Receipts of live waiters and admitted jobs, with the admission counterfactual. */
export function observedLedgerWait(
  admitted:ReadonlyMap<string,LedgerEntry>,requests:readonly LedgerEntry[],priority:Priority,inGroup:(entry:LedgerEntry)=>boolean,
  withoutGroup:(queued:readonly LedgerEntry[],yielding:readonly LedgerEntry[])=>boolean,
):LedgerWait|null{
  const waiting = requests
    .map(entry => ({ entry, order: reservationOrder(entry, admitted) }))
    .sort((a, b) => queueOrder({ priority: a.order.priority, seq: a.entry.seq, order: a.order.order }, { priority: b.order.priority, seq: b.entry.seq, order: b.order.order }));
  const ours = (entry: LedgerEntry) => inGroup(entry) || (entry.grows !== null && admitted.has(entry.grows) && inGroup(admitted.get(entry.grows)!));
  const at = waiting.findIndex(({ entry }) => ours(entry) && entry.fits !== false);
  if (at >= 0) {
    const { entry, order } = waiting[at]!, ahead = waiting.slice(0, at).find(({ entry }) => !ours(entry) && entry.fits !== false);
    return { kind: "memory", id: entry.id, what: entry.what, priority: order.priority, since: entry.since,
      behind: ahead ? { id: ahead.entry.id, what: ahead.entry.what, priority: ahead.order.priority } : null };
  }
  const yields = waiting.filter(({ entry,order }) => !ours(entry) && rank(order.priority)<rank(priority) && entry.fits!==false);
  if (!yields.length) return null;
  const queued = waiting.map(({ entry }) => entry).filter(entry => !ours(entry));
  if (withoutGroup(queued,yields.map(({entry})=>entry))) return null;
  const { entry, order } = yields[0]!;
  return { kind: "priority", id: entry.id, what: entry.what, priority: order.priority, since: entry.since, behind: null };
}

/**
 * Checks that the request of `what`, owned by `pid`, may take over reservation
 * `id`: one whose measure counts `pid`'s memory, as a child's is counted
 * inside its parent's (`inside`), so the memory moves between two
 * reservations of one job and never leaves another job unreserved. One that
 * has ended leaves nothing to take over.
 */
function taking(dir: string, id: string, pid: number, what: string): void {
  if (!ID.test(id)) throw new TypeError(`memory: ${what} would take over ${JSON.stringify(id)}, which is not a reservation id`);
  const entry = admittedEntry(dir, id);
  if (entry !== null && !counts(entry, pid)) {
    throw new Error(`memory: ${what} (pid ${pid}) would take over ${entry.what}'s reservation, which does not count its memory: `
      + `it is outside that reservation's process tree${entry.measure.cgroup ? " and cgroup" : ""}`);
  }
}

/** `id` when it names a live admitted reservation, other than `except`, that counts `pid`'s memory. */
function counting(dir: string, id: string, pid: number, except: string | undefined, what: string): string | undefined {
  if (!ID.test(id)) throw new TypeError(`memory: ${what} would draw on ${JSON.stringify(id)}, which is not a reservation id`);
  if (id === except) return undefined;
  const entry = admittedEntry(dir, id);
  return entry !== null && counts(entry, pid) ? id : undefined;
}

/**
 * The admitted reservation of the nearest ancestor of `pid` that holds one --
 * its parent's, else its grandparent's, and so on -- other than `except` (one
 * it takes over): what a request for `pid` draws on first. Of an ancestor
 * that holds more than one, the latest. Read without the lock: the decision
 * draws on it only while it is still admitted.
 */
function ancestorReservation(dir: string, pid: number, except: string | undefined): string | undefined {
  const held = new Map<number, LedgerEntry>();
  for (const entry of readEntries(dir, "admitted")) {
    if (entry.id === except || !alive(entry.owner)) continue;
    const other = held.get(entry.owner.pid);
    if (other === undefined || other.since < entry.since) held.set(entry.owner.pid, entry);
  }
  if (!held.size) return undefined;
  for (let at = readProcessStat(pid)?.parent, hops = 0; at !== undefined && at > 1 && hops < 65536; at = readProcessStat(at)?.parent, hops++) {
    const entry = held.get(at);
    if (entry !== undefined) return entry.id;
  }
  return undefined;
}

/** The parent's reservation when `parent` names a live one that counts `pid`'s memory. */
function inside(parent: string | undefined, dir: string, pid: number, what: string, bytes: number, report: (line: string) => void): Reservation | null {
  if (!parent) return null;
  if (!ID.test(parent)) throw new Error(`${RESERVATION_ENV}=${parent} is not a reservation id`);
  const entry = admittedEntry(dir, parent);
  if (entry === null) {
    report(`memory: ${what} was started inside reservation ${parent}, which has ended; it asks for its own`);
    return null;
  }
  if (!counts(entry, pid)) {
    throw new Error(`memory: ${what} (pid ${pid}) was started inside ${entry.what}'s reservation, which does not count its memory: `
      + `it is outside that reservation's process tree${entry.measure.cgroup ? " and cgroup" : ""}`);
  }
  // The parent sized its reservation for what runs inside it, so a growth
  // asks for nothing more than the request did.
  let held = bytes;
  const {priority} = reservationOrder(entry, liveReservations(dir));
  return {
    id: entry.id, ledger: dir, inherited: true, closed:Promise.resolve(), env: reservationEnv(entry.id, dir, priority),
    active: () => admittedEntry(dir, entry.id) !== null,
    get bytes() { return held; },
    get drained() { return Math.min(held, admittedEntry(dir, entry.id)?.drained ?? 0); },
    grow: async more => { amount(more, what, "grows by"); held += more; },
    shrink: async less => {
      amount(less, what, "gives back");
      if (less >= held) throw new RangeError(`memory: ${what} holds ${gib(held)}, so it cannot give back ${gib(less)}; release it instead`);
      held -= less;
    },
    outranked: () => outrankedIn(dir, entry),
    noteOver: async () => {},
    toCome: async () => true,
    release: () => {},
  };
}

/**
 * Rewrites the admitted entry `id` in `dir` under the lock, as `change`
 * makes it from the entry as it stands (null: leave it); an entry that is
 * gone (released, or dropped once its owner exited) stays gone.
 */
async function rewriteEntry(dir: string, id: string, change: (entry: LedgerEntry) => LedgerEntry | null, every = POLL_MS): Promise<boolean> {
  for (let retry = LOCK_RETRY_MS; ; retry = Math.min(2 * retry, Math.max(every, LOCK_RETRY_MS))) {
    const lock = lockLedger(dir);
    if (lock === null) { await pause(retry); continue; }
    try {
      const file = entryPath(dir, "admitted", id);
      let entry: LedgerEntry;
      try { entry = parseEntry(readFileSync(file, "utf8"), file); }
      catch (error) { if (gone(error)) return false; throw error; }
      const next = change(entry);
      if (next !== null) writeEntry(dir, "admitted", next);
      return next !== null;
    } finally { lock.release(); }
  }
}

/**
 * Says in admitted entry `id` that `key` held more than it reserved: its
 * holder does, and so does the watcher of a job's peak (memory-watch.ts),
 * which writes nothing else.
 */
export async function noteOver(dir: string, id: string, key: string): Promise<void> {
  if (!KEY.test(key)) throw new TypeError(`memory: ${JSON.stringify(key)} is not a step or job key`);
  await rewriteEntry(dir, id, entry => entry.over?.includes(key) ? null : { ...entry, over: [...entry.over ?? [], key] });
}

/** Publishes a live job's observed peak before its watcher waits again. */
export async function noteSampledPeak(dir: string, id: string, bytes: number): Promise<void> {
  await rewriteEntry(dir, id, entry => !entry.liveUse || bytes <= (entry.sampledPeak ?? 0) ? null : { ...entry, sampledPeak: bytes });
}

function measureFor(host:HostObservations, owner: ProcessIdentity, cgroup: string | undefined, tree = false): Measure {
  if (cgroup === undefined) return { tree: true, cgroup: ownCgroup(owner.pid,host) };
  if (typeof tree !== "boolean") throw new TypeError("memory: an owner's tree option must be boolean");
  if (!cgroup.startsWith("/") || cgroup === "/" || cgroup.endsWith("/") || cgroup.split("/").some(part => part === "." || part === "..")) {
    throw new Error(`not a cgroup path: ${cgroup}`);
  }
  if (!accounted(cgroup)) throw new Error(`cgroup ${cgroup} does not exist or has no memory accounting`);
  return { tree, cgroup: host.acquireCgroup(cgroup) };
}

type Context = {
  dir: string; host: HostObservations; every: number;
  /** The live line decides; the ledger admits at once and records what it would have decided (ReserveOptions.admission). */
  live: boolean;
  /** The machine's own ledger: its admissions set the rank slices and sample the machine for the trial's log. */
  machine: boolean;
  report: (line: string) => void; observe: (decision: Decision) => void;
  /** An entry's measured use as parts; `where` also names each tree process's cgroup, for the holders census. */
  measure: (entry: LedgerEntry, table: () => Table, exclude: ReadonlySet<number>, where: boolean) => HeldPart[];
};

const slicesFailed = new Set<string>();

/**
 * Waits in the live line at `priority` (live-admission.ts). On the machine's
 * own ledger it first sets the rank slices' properties for the landing
 * headroom it reads (rank-slices.ts; a failure is said once, and the slices
 * keep their last values), and samples the machine for the trial's log.
 * It returns still in the line (live-admission.ts's `HeldLiveStart`): the
 * caller admits its entry, then calls `started`.
 */
async function waitInLine(context: Context, priority: Priority, what: string, askedBytes: number, signal: AbortSignal | undefined, id: string, settle: boolean,
  place: { arrived?: number; from?: number } = {}): Promise<HeldLiveStart> {
  const { dir, host, report } = context;
  const prepare = (observation: AdmissionObservation) => {
    try { keepRankSlices(observation.landingP90Bytes, host.now()); }
    catch (error) {
      if (slicesFailed.has(dir)) return;
      slicesFailed.add(dir);
      report(`memory: the rank slices' properties could not be set; they keep their last values: ${error instanceof Error ? error.message : String(error)}`);
    }
  };
  const self = processIdentity(process.pid);
  if (self === null) throw new Error("this process has no identity in /proc");
  const growth = () => growthOf(dir, host, context.measure);
  return holdLive({ rank: priority, what, dir, host, askedBytes, report, everyMs: context.every, self, alive, id, settle, growth, ...place, ...(signal ? { signal } : {}),
    ...(context.machine ? { prepare, sample: () => trialSample(host) } : {}) });
}

/**
 * A request's live admission: the line decides, and its waiter keeps its
 * place until the ledger has admitted its entry, which it does only once the
 * line, asked again under the ledger's lock, still lets it start; otherwise it
 * decides again in the line, in the same place. A request that also takes the measurement CPUs (`joint`) waits
 * for them outside the line, so a CPU wait never holds anyone behind it; it
 * enters the line once they are ready, and if they are taken again before
 * its admission it leaves and waits for them again, in the same place.
 */
async function admitInLine(context: Context, self: LedgerEntry, line: { priority: Priority; what: string; askedBytes: number; settle: boolean },
  signal: AbortSignal | undefined, admit: (recheck: () => boolean) => Promise<WaitOutcome | null>, joint?: JointAdmission): Promise<WaitOutcome> {
  const place: { arrived?: number; from?: number } = {};
  for (;;) {
    if (joint !== undefined) await jointReady(context, joint, signal);
    const held = await waitInLine(context, line.priority, line.what, line.askedBytes, signal, self.id, line.settle, place);
    place.arrived = held.arrived; place.from = held.from;
    let outcome: WaitOutcome | null;
    try { outcome = await admit(() => held.recheck().start); }
    catch (error) { held.leave(); throw error; }
    if (outcome !== null) { held.started(); return outcome; }
    held.leave();
    // Not admitted (its CPUs taken, or the line refused it under the lock): decide again after a poll.
    await pause(context.every, undefined, { signal });
  }
}

/** Waits, outside the line, until `joint` is ready: its ticket at the head of its queue and its CPUs quiet. Asked under the ledger's lock, as `wait` asks it. */
async function jointReady(context: Context, joint: JointAdmission, signal: AbortSignal | undefined): Promise<void> {
  for (;;) {
    signal?.throwIfAborted();
    const lock = lockLedger(context.dir);
    if (lock !== null) {
      let ready: boolean;
      try { ready = joint.ready(); } finally { lock.release(); }
      if (ready) return;
    }
    await pause(lock === null ? LOCK_RETRY_MS : context.every, undefined, { signal });
  }
}

/** Repeats the holders census while a request still waits, by the run's monotonic clock. */
const HOLDERS_EVERY_MS = 300_000;

const requestFor = (entry: LedgerEntry) => entry.grows === null ? `request for ${gib(entry.bytes)}` : `request to grow by ${gib(entry.bytes)}`;

/**
 * What admitted jobs may still take, as the decision on request `deciding`
 * counts them: each what it reserved and has not used yet; one of lower
 * priority than `deciding`, only its ordinary use and a margin, what a measured unit
 * reserves for that use (step-scheduling.ts's `peakReservation`); the one
 * `deciding` takes over, nothing (see the top of this file). With no request
 * deciding, each its whole promise. Drained bytes remain a full promise;
 * observed use still subtracts them once they are physically consumed.
 */
type PendingInput = { entry: Pick<LedgerEntry, "id" | "bytes" | "priority" | "liveUse" | "drained">; used: number; lent: number };
function pendingFor(admitted: Iterable<PendingInput>, deciding: Pick<LedgerEntry, "priority" | "replaces"> | null): number {
  let pending = 0;
  for (const holder of admitted) pending += promisedBy(holder, deciding);
  return pending;
}

/** A test's supplied use (ReserveOptions.used) as an entry's measured parts. */
const suppliedMeasure = (used: NonNullable<ReserveOptions["used"]>): Context["measure"] =>
  entry => { const supplied = used(entry); return typeof supplied === "number" ? suppliedParts(entry, supplied) : [...supplied]; };

/** One admitted reservation's part of `pendingFor`: what it may still take, as the decision on `deciding` counts it. */
function promisedBy({ entry, used, lent }: PendingInput, deciding: Pick<LedgerEntry, "priority" | "replaces"> | null): number {
  if (entry.id === deciding?.replaces) return 0;
  // What it has lent the reservations that draw on it is theirs to promise.
  const own = Math.max(0, entry.bytes - lent);
  const yields = deciding !== null && rank(deciding.priority) < rank(entry.priority);
  const live = peakReservation([Math.max(1, used)]);
  const drained = Math.min(own, entry.drained ?? 0);
  return Math.max(0, (entry.liveUse ? live : yields ? Math.min(own - drained, live) + drained : own) - used);
}

/** What an admitted reservation uses now, and what it has lent the reservations that draw on it. */
type Account = { used: number; lent: number; drawn: number; parts: HeldPart[] };

function availableAfterJobs(availableBytes: number, accounts: ReadonlyMap<string, Account>): number {
  return availableBytes + [...accounts.values()].reduce((sum, account) => sum + account.used, 0) - SYSTEM_FLOOR_BYTES;
}

/**
 * Each admitted reservation's account. One that draws on another (`drawsOn`)
 * counts what its own measure holds, and the other's measure leaves those
 * processes out, so nothing is counted twice; what it drew (`drawn`) the
 * other has lent it, and promises that much less while it holds it.
 */
function accountsOf(admitted: ReadonlyMap<string, LedgerEntry>, use: (entry: LedgerEntry, exclude: ReadonlySet<number>) => HeldPart[],
  table: () => Table, host:HostObservations): Map<string, Account> {
  const drawers = new Map<string, LedgerEntry[]>();
  for (const entry of admitted.values()) {
    if (entry.drawsOn === undefined || !admitted.has(entry.drawsOn)) continue;
    drawers.set(entry.drawsOn, [...drawers.get(entry.drawsOn) ?? [], entry]);
  }
  const accounts = new Map<string, Account>();
  for (const entry of admitted.values()) {
    const children = drawers.get(entry.id) ?? [];
    const theirs = new Set<number>();
    for (const child of children) {
      if (child.measure.tree) for (const pid of processTree(child.owner.pid, table())) theirs.add(pid);
      if (child.measure.cgroup !== null) for (const pid of retainedCgroupPopulation(host,child.measure.cgroup).pids) theirs.add(pid);
    }
    const parts = use(entry, theirs);
    accounts.set(entry.id, { used: usedOf(parts), lent: 0, drawn: entry.drawn ?? 0, parts });
  }
  for (const entry of admitted.values()) {
    const account = accounts.get(entry.id)!, children = drawers.get(entry.id) ?? [];
    account.lent = children.filter(child => !child.liveUse).reduce((sum, child) => sum + (child.drawn ?? 0), 0);
    let unused = entry.liveUse ? 0 : Math.max(0, entry.bytes - (entry.drained ?? 0) - account.used - account.lent);
    // A live child's share follows its current charge, so its growth and
    // shrink neither duplicate nor strand the ancestor's unused forecast.
    for (const child of children.filter(child => child.liveUse).map(child => ({...child, ...reservationOrder(child, admitted)})).sort(queueOrder)) {
      const theirs = accounts.get(child.id)!;
      theirs.drawn = Math.min(unused, peakReservation([Math.max(1, theirs.used)]));
      unused -= theirs.drawn; account.lent += theirs.drawn;
    }
  }
  return accounts;
}

/** The live admitted reservation a request draws on: its own ancestor's, or for a growth, its reservation's. */
function drawnOn(entry: LedgerEntry, admitted: ReadonlyMap<string, LedgerEntry>): string | undefined {
  const on = entry.grows === null ? entry.drawsOn : admitted.get(entry.grows)?.drawsOn;
  return on !== undefined && admitted.has(on) ? on : undefined;
}

/**
 * Each live admitted job's growth still to come in `dir`, for the live line
 * (live-admission.ts's `AdmittedGrowth`), over the same accounts a decision
 * builds (`accountsOf`), so a job drawing on another's reservation is counted
 * once: of its own forecast (less what it lent), the measured peak that
 * forecast was sized from (step-scheduling.ts's `peakReservation` divided by
 * RESERVATION_PER_PEAK; a gate run's grows and shrinks with its steps), less
 * its charge now, and zero once it holds that peak. The reservation's margin
 * is left out: the live line's start floor is the one margin every start
 * shares. A job with no history (`liveUse`) and one whose size was declared
 * count only their live use's margin. A holder that knows its parts (a gate
 * run, whose steps are sized measured or by a share) publishes its own figure
 * (LedgerEntry.toCome), which is counted instead. Sizing the growth by each
 * key's own measured forecast error, rather than the forecast's peak, is
 * #1202. Read without the lock, as a status reader reads the ledger; nothing
 * is held.
 */
export function ledgerGrowth(dir: string, host: HostObservations, used?: ReserveOptions["used"]): AdmittedGrowth[] {
  return growthOf(dir, host, used ? suppliedMeasure(used) : (entry, table, exclude, where) => measuredParts(entry, table, exclude, host, where));
}

/** The most an entry is expected to hold: its forecast's measured peak, or for no forecast its live use and margin. */
const expectedPeak = (entry: Pick<LedgerEntry, "bytes" | "liveUse" | "declared">, used: number, lent = 0) =>
  entry.liveUse || entry.declared ? peakReservation([Math.max(1, used)]) : Math.floor(Math.max(0, entry.bytes - lent) / RESERVATION_PER_PEAK);

function growthOf(dir: string, host: HostObservations, measure: Context["measure"]): AdmittedGrowth[] {
  const live = liveReservations(dir);
  let table: Table | undefined;
  const read = () => table ??= processTable();
  const accounts = accountsOf(live, (entry, exclude) => measure(entry, read, exclude, false), read, host);
  return [...live.values()].map(entry => {
    const rank = reservationOrder(entry, live).priority;
    if (entry.toCome !== undefined) return { id: entry.id, what: entry.what, rank, bytes: entry.toCome };
    const { used, lent } = accounts.get(entry.id)!;
    return { id: entry.id, what: entry.what, rank, bytes: Math.max(0, expectedPeak(entry, used, lent) - used) };
  });
}

/** One decision, holding the lock: drop what is dead, then admit `self` or queue it. */
/**
 * The decision's plan for request `self`, among the other live `waiting`
 * requests: what admitted jobs still promise it, the room that leaves, what
 * each request draws on the reservation it draws on, and whether the queue
 * admits `self` now (`memoryFits`). `decide` acts on it; `ledgerWait` asks it
 * what would be admitted were a group's reservations to end. A live-use
 * request's charge is set on `self` from `liveUse`, as the decision writes it.
 */
function admissionPlan(input: { admitted: ReadonlyMap<string, LedgerEntry>; waiting: readonly LedgerEntry[]; self: LedgerEntry;
  accounts: ReadonlyMap<string, Account>; availableBytes: number; liveUse: (entry: LedgerEntry) => number }) {
  const { admitted, waiting, self, accounts, availableBytes } = input;
  // MemAvailable already excludes these waiting processes' live use. They
  // ask only for the additional margin, not for memory they hold already.
  const liveMargins = new Map<string, number>();
  for (const entry of [...waiting, self]) if (entry.liveUse) {
    const used = input.liveUse(entry);
    const charged = peakReservation([Math.max(1, used)]);
    if (entry.id === self.id) self.bytes = charged;
    liveMargins.set(entry.id, Math.max(0, charged - used));
  }
  const holders = [...admitted.values()].map(entry => ({ entry: {...entry, ...reservationOrder(entry, admitted)}, ...accounts.get(entry.id)! }));
  const pendingBytes = pendingFor(holders, self);
  // Each holder's part of it, as the history records it.
  const promised = new Map(holders.map(holder => [holder.entry.id, promisedBy(holder, self)]));
  const roomBytes = availableBytes - pendingBytes - SYSTEM_FLOOR_BYTES;
  // What the queue could be given were every admitted job to end.
  const freeBytes = availableAfterJobs(availableBytes, accounts);
  const everyone = [...waiting, self].map(entry => ({...entry, ...reservationOrder(entry, admitted)})).sort(queueOrder);
  // What each request draws on the unused part of the reservation it draws
  // on, in the queue's order: it asks the queue only for the rest.
  const left = new Map<string, number>(), draws = new Map<string, number>();
  for (const entry of everyone) {
    const on = drawnOn(entry, admitted);
    if (on === undefined) continue;
    const account = accounts.get(on)!;
    const owner = admitted.get(on)!;
    const unused = left.get(on) ?? (owner.liveUse ? 0 : Math.max(0, owner.bytes - (owner.drained ?? 0) - account.lent - account.used));
    const take = Math.min(entry.bytes, unused);
    left.set(on, unused - take);
    draws.set(entry.id, take);
  }
  const ask = (entry: LedgerEntry) => Math.max(0, (liveMargins.get(entry.id) ?? entry.bytes) - (draws.get(entry.id) ?? 0));
  // What a request would hold beyond what it draws: a growth with its reservation's own part.
  const whole = (entry: LedgerEntry) => {
    const into = entry.grows === null ? undefined : admitted.get(entry.grows);
    return ask(entry) + (into === undefined ? 0 : into.bytes - (into.drawn ?? 0));
  };
  const fits = whole(self) <= freeBytes;
  // A request that could not fit now holds nobody behind it. One the
  // reservation it draws on covers asks the queue nothing, so it waits behind
  // nobody: a holder whose child needs memory never waits for itself.
  const queue = everyone.filter(entry => ask(entry) > 0 && whole(entry) <= freeBytes).map(entry => ({ ...entry, bytes: ask(entry) }));
  const plan = queuePlan(roomBytes,queue);
  const askedBytes = ask(self);
  return { askedBytes, pendingBytes, promised, roomBytes, freeBytes, everyone, draws, fits, plan,
    memoryFits: fits && (askedBytes === 0 || plan.admitted.has(self.id)) };
}

/** What a history record says of one decision, apart from its kind, time and wait (ledger-history-record.ts). */
type DecisionState = Omit<LedgerHistoryRecord, "version" | "kind" | "at" | "waited_s">;

function decide(context: Context, self: LedgerEntry, registered: boolean, joint?: JointAdmission, recheck?: () => boolean): { decision: Decision; registered: boolean; state: () => DecisionState; counterfactual: boolean } {
  const { dir, report } = context;
  for (const state of ["waiting", "admitted"] as const) mkdirSync(join(dir, state), { recursive: true });
  // What a writer left between its write and its rename: none writes without the lock.
  for (const name of readdirSync(dir)) if (name.startsWith(".tmp-")) removeQuietly(join(dir, name));
  const admitted = new Map<string, LedgerEntry>();
  for (const entry of readEntries(dir, "admitted")) {
    if (alive(entry.owner)) { admitted.set(entry.id, entry); continue; }
    removeQuietly(entryPath(dir, "admitted", entry.id));
    report(`memory: dropped ${entry.what}'s reservation of ${gib(entry.bytes)}: its owner, pid ${entry.owner.pid}, has exited`);
  }
  const waiting: LedgerEntry[] = [];
  let listed = false;
  for (const entry of readEntries(dir, "waiting")) {
    if (entry.id === self.id) { listed = true; continue; }
    const lost = !alive(entry.waiter) ? entry.waiter : !alive(entry.owner) ? entry.owner : null;
    if (lost !== null) {
      removeQuietly(entryPath(dir, "waiting", entry.id));
      report(`memory: dropped ${entry.what}'s ${requestFor(entry)}: pid ${lost.pid}, which ${lost === entry.waiter ? "waited for it" : "owns it"}, has exited`);
    } else if (entry.grows !== null && !admitted.has(entry.grows)) {
      removeQuietly(entryPath(dir, "waiting", entry.id));
      report(`memory: dropped ${entry.what}'s ${requestFor(entry)}: its reservation has ended`);
    } else waiting.push(entry);
  }
  const refuse: (message: string) => never = message => {
    if (listed) removeQuietly(entryPath(dir, "waiting", self.id));
    throw new Error(message);
  };
  if (!alive(self.owner)) refuse(`memory: ${self.what}'s owner, pid ${self.owner.pid}, exited while it waited`);
  const grown = self.grows === null ? undefined : admitted.get(self.grows);
  if (self.grows !== null && grown === undefined) refuse(`memory: ${self.what}'s reservation has ended, so its ${requestFor(self)} is dropped`);
  if (registered && !listed) report(`memory: ${self.what}'s ${requestFor(self)} left the ledger while it waited; it asks again, at the back of the queue`);
  if (!listed) self.seq = 1 + Math.max(0, ...waiting.map(entry => entry.seq), ...[...admitted.values()].map(entry => entry.seq));
  const policy = reservationOrder(self, admitted);
  self.priority = policy.priority;

  const { availableBytes } = context.host.memory();
  let table: Table | undefined;
  const read = () => table ??= processTable();
  const accounts = accountsOf(admitted, (entry, exclude) => context.measure(entry, read, exclude, false), read, context.host);
  const { pendingBytes, promised, roomBytes, freeBytes, everyone, draws, fits, plan, memoryFits } = admissionPlan({ admitted, waiting, self, accounts, availableBytes,
    liveUse: entry => usedOf(context.measure(entry, read, NONE, false)) });
  const drawnBytes = draws.get(self.id) ?? 0;
  // Live, the line has already let it start: the ledger admits it, and what
  // it would have decided instead is the trial's counterfactual.
  // Live, the line decides again under this lock (live-admission.ts's
  // HeldLiveStart.recheck): one admitted since it last decided is counted now.
  const lineRefused = context.live && recheck !== undefined && !recheck();
  const admits = (memoryFits || context.live) && !lineRefused;
  const resourceBusy = admits && joint !== undefined && !joint.acquire();
  const go = admits && !resourceBusy;
  const backfilled = go && plan.backfilled.has(self.id);
  if (go && grown !== undefined) {
    // The growth joins its reservation: one entry, and one measure, per job.
    writeEntry(dir, "admitted", { ...grown, bytes: grown.bytes + self.bytes,
      // Its holder's growth figure counts the growth's own peak until the holder publishes again.
      ...(grown.toCome === undefined ? {} : { toCome: grown.toCome + Math.floor(self.bytes / RESERVATION_PER_PEAK) }),
      ...((grown.drained ?? 0) || backfilled ? {drained: (grown.drained ?? 0) + (backfilled ? self.bytes : 0)} : {}),
      ...(drawnBytes ? { drawn: (grown.drawn ?? 0) + drawnBytes } : {}) });
    if (listed) removeQuietly(entryPath(dir, "waiting", self.id));
  } else if (go) {
    // Admitted, it says what it drew on the reservation it draws on.
    const on = drawnOn(self, admitted);
    const entry: LedgerEntry = { ...self, fits: undefined, drawsOn: on, ...(on === undefined ? {} : { drawn: drawnBytes }) };
    if (listed) {
      writeEntry(dir, "waiting", entry);
      renameSync(entryPath(dir, "waiting", self.id), entryPath(dir, "admitted", self.id));
    } else writeEntry(dir, "admitted", entry);
    if (on !== undefined && drawnBytes) report(`memory: ${self.what} drew ${gib(drawnBytes)} of its ${gib(self.bytes)} on ${admitted.get(on)!.what}'s unused reservation`);
  } else if (resourceBusy || lineRefused) {
    if (listed) removeQuietly(entryPath(dir, "waiting", self.id));
  } else if (!listed || self.fits !== fits) {
    // Waiting, it says whether it could fit, which `outranked` reads.
    self.fits = fits;
    writeEntry(dir, "waiting", self);
  }
  // The reservation it takes over ends with the decision that admits it.
  const replaced = self.replaces === undefined ? undefined : admitted.get(self.replaces);
  if (go && replaced !== undefined) {
    removeQuietly(entryPath(dir, "admitted", replaced.id));
    report(`memory: ${self.what} took over ${replaced.what}'s reservation of ${gib(replaced.bytes)}`);
  }
  const ahead = everyone.findIndex(entry => entry.id === self.id), first = ahead > 0 ? everyone[0] : undefined;
  // Built only when a record is written: the queue and holders as this decision counted them.
  const state = (): DecisionState => ({
    request: { id: self.id, what: self.what, priority: self.priority, since: self.since, bytes: self.bytes, grows: self.grows, drawn_bytes: drawnBytes, fits },
    machine: { available_bytes: availableBytes, pending_bytes: pendingBytes, room_bytes: roomBytes, floor_bytes: SYSTEM_FLOOR_BYTES },
    resource_busy: resourceBusy,
    ahead: Math.max(0, ahead),
    head: first === undefined ? null : { id: first.id, what: first.what, priority: first.priority, bytes: first.bytes, grows: first.grows, fits: first.fits !== false },
    admitted: [...admitted.values()].map(entry => {
      const account = accounts.get(entry.id)!;
      return { id: entry.id, what: entry.what, priority: reservationOrder(entry, admitted).priority, since: entry.since, bytes: entry.bytes,
        used_bytes: account.used, promised_bytes: promised.get(entry.id)!, lent_bytes: account.lent, drawn_bytes: account.drawn,
        draws_on: entry.drawsOn ?? null, live_use: entry.liveUse === true };
    }),
  });
  return {
    decision: { id: self.id, what: self.what, admitted: go, backfilled, grows: self.grows, availableBytes, pendingBytes, roomBytes, ahead, fits, drawnBytes,
      capacityBytes: freeBytes + (grown?.drawn ?? 0) + drawnBytes },
    registered: !go && !resourceBusy && !lineRefused, state, counterfactual: go && context.live && !memoryFits,
  };
}

/**
 * Who holds the machine's memory now (memory-holders.ts), with each live
 * admitted job's measured parts in the cgroups that hold them. Read without
 * the lock, as a status reader reads the ledger.
 */
function holdersNow(dir: string, host: HostObservations, measure: Context["measure"]): MemoryHolders {
  const live = liveReservations(dir);
  let table: Table | undefined;
  const read = () => table ??= processTable();
  const accounts = accountsOf(live, (entry, exclude) => measure(entry, read, exclude, true), read, host);
  return memoryHolders(host, [...live.values()].map(entry => ({
    id: entry.id, what: entry.what, priority: reservationOrder(entry, live).priority, parts: accounts.get(entry.id)!.parts,
  })));
}

/** The census as one line; an observation the census lacks is named, and the wait goes on. */
function holdersLine(context: Context): string {
  try { return describeHolders(holdersNow(context.dir, context.host, context.measure)); }
  catch (error) {
    if (error instanceof HostObservationError) return `memory: holders unavailable: ${error.message}`;
    throw error;
  }
}

/**
 * Decides on `self` now, and again every `every` while it does not fit,
 * until it is admitted or withdrawn (by `signal`, or by its owner's exit).
 * `admitted` runs with the decision that admits it, before this process runs
 * anything else. Returns that decision, and how long the request waited
 * (null when it did not).
 */
/** The ledger's own wait for `self`'s admission (`waitOrYield` without its yield). */
async function wait(context: Context, self: LedgerEntry, signal: AbortSignal | undefined, waits: () => string, admitted: (decision:Decision) => void = () => {}, joint?: JointAdmission): Promise<WaitOutcome> {
  const outcome = await waitOrYield(context, self, signal, waits, admitted, joint, false);
  if (outcome === null) throw new Error(`memory: ${self.what}'s wait returned without an admission`);
  return outcome;
}

type WaitOutcome = { decision: Decision; waitedMs: number | null };

/**
 * The ledger's own wait for `self`'s admission. `once`: a live request whose
 * line has already let it start, and whose joint resource was not ready or
 * was taken, or whose line `recheck` under the lock no longer lets it start,
 * gets null back rather than waiting here, so it decides again in the line
 * (`admitInLine`).
 */
async function waitOrYield(context: Context, self: LedgerEntry, signal: AbortSignal | undefined, waits: () => string, admitted: (decision:Decision) => void, joint: JointAdmission | undefined, once: boolean,
  recheck?: () => boolean): Promise<WaitOutcome | null> {
  let registered = false;
  let waitedFrom: number | undefined, censusAt: number | undefined;
  // A decision holds the lock for milliseconds, so a busy lock is tried again
  // soon; while it stays busy, the tries back off to one every `every`.
  let retry = LOCK_RETRY_MS;
  try {
    for (;;) {
      signal?.throwIfAborted();
      const lock = lockLedger(context.dir);
      if (lock === null) {
        await pause(retry, undefined, { signal });
        retry = Math.min(2 * retry, Math.max(context.every, LOCK_RETRY_MS));
        continue;
      }
      retry = LOCK_RETRY_MS;
      let outcome: ReturnType<typeof decide> | undefined;
      try {
        if (joint !== undefined && !joint.ready()) {
          if (registered) removeQuietly(entryPath(context.dir, "waiting", self.id));
          registered = false;
        } else outcome = decide(context, self, registered, joint, recheck);
      }
      finally { lock.release(); }
      if (outcome === undefined) { if (once) return null; await pause(context.every, undefined, { signal }); continue; }
      registered = outcome.registered;
      const { decision, state: decided } = outcome;
      if (outcome.counterfactual) appendTrial(context.dir, { kind: "counterfactual", ledger: "would wait", ...decided() }, context.report);
      const record = (kind: LedgerHistoryKind) => appendLedgerHistory(context.dir, () => ({ version: LEDGER_HISTORY_VERSION, kind, at: new Date().toISOString(),
        waited_s: waitedFrom === undefined ? 0 : Math.round((context.host.now() - waitedFrom) / 1000), ...decided() }), context.report);
      if (decision.admitted) {
        admitted(outcome.decision);
        if (waitedFrom !== undefined) record("admitted");
        return { decision, waitedMs: waitedFrom === undefined ? null : context.host.now() - waitedFrom };
      }
      if (once && !registered) return null;
      context.observe(decision);
      const state = () => `(${self.priority}): ${gib(decision.availableBytes)} available, `
        + `${gib(decision.pendingBytes)} of it promised to running jobs, ${gib(SYSTEM_FLOOR_BYTES)} kept for the system`
        + (decision.ahead ? `; ${decision.ahead} ahead of it in the queue` : "")
        + (decision.drawnBytes ? `; ${gib(decision.drawnBytes)} of it comes from the unused reservation it draws on` : "")
        + (decision.fits ? "" : "; it could not fit even were every admitted job to end, so it holds nobody behind it until memory nobody reserved frees");
      // Who holds the shortfall, read after the lock is released, and again
      // while the wait lasts: holders change as their work ends.
      if (waitedFrom === undefined) {
        waitedFrom = censusAt = context.host.now();
        record("wait");
        context.report(`memory: ${self.what} ${waits()} ${state()}`);
        context.report(holdersLine(context));
      } else if (context.host.now() - censusAt! >= HOLDERS_EVERY_MS) {
        censusAt = context.host.now();
        record("census");
        context.report(`memory: ${self.what} still ${waits()} after ${Math.round((censusAt - waitedFrom) / 1000)} s ${state()}`);
        context.report(holdersLine(context));
      }
      await pause(context.every, undefined, { signal });
    }
  } catch (error) {
    // Nobody waits for it any more.
    if (registered) await releaseLedgerEntries(context.dir,[{id:self.id,state:"waiting"}],self.what,context.report);
    throw error;
  }
}

/** An admitted reservation's handle: what it holds, and its growth, shrink and release through `context`'s ledger. */
function holding(self: LedgerEntry, context: Context): Reservation {
  const { dir } = context;
  let bytes = self.bytes;
  let drained = self.drained ?? 0;
  let released = false;
  let closed=Promise.resolve();
  let growing: { id: string; withdraw: AbortController } | null = null;
  // Writes the entry with what the handle holds now. A shrink gives back its
  // own part first, then what it drew on another reservation.
  const rewrite = () => rewriteEntry(dir, self.id, entry => {
    if(released)return null;
    return { ...entry, bytes, drained: drained || undefined,
      ...(entry.drawn === undefined ? {} : { drawn: Math.min(entry.drawn, bytes) }) };
  }, context.every);
  return {
    id: self.id, ledger: dir, inherited: false, get closed(){return closed;}, env: reservationEnv(self.id, dir, reservationOrder(self, liveReservations(dir)).priority),
    active: () => !released && admittedEntry(dir, self.id) !== null,
    get bytes() { return self.liveUse ? peakReservation([Math.max(1, usedOf(context.measure(self, processTable, NONE, false)))]) : bytes; },
    get drained() { return drained; },
    ...(context.live ? {} : { growthCapacity() {
      const { availableBytes } = context.host.memory();
      const admitted = liveReservations(dir);
      let table: Table | undefined;
      const read = () => table ??= processTable();
      const accounts = accountsOf(admitted, (entry, exclude) => context.measure(entry, read, exclude, false), read, context.host);
      const on = drawnOn(self, admitted);
      const ancestor = on === undefined ? undefined : admitted.get(on);
      const account = on === undefined ? undefined : accounts.get(on);
      const drawable = ancestor && account && !ancestor.liveUse
        ? Math.max(0, ancestor.bytes - (ancestor.drained ?? 0) - account.used - account.lent) : 0;
      return availableAfterJobs(availableBytes, accounts) + (admitted.get(self.id)?.drawn ?? 0) + drawable;
    } }),
    higherPriorityWait() {
      const lock = lockLedger(dir);
      if (lock === null) return null;
      try {
        const admitted = liveReservations(dir), {priority} = reservationOrder(self, admitted);
        const waiting = readEntries(dir, "waiting")
          .filter(entry => outranks(entry, admitted, priority))
          .map(entry => ({ ...entry, ...reservationOrder(entry, admitted) }))
          .sort(queueOrder);
        const head = waiting.shift();
        if (head === undefined) return null;
        const { availableBytes } = context.host.memory();
        let table: Table | undefined;
        const read = () => table ??= processTable();
        const accounts = accountsOf(admitted, (entry, exclude) => context.measure(entry, read, exclude, false), read, context.host);
        const freed = accounts.get(self.id)?.used ?? 0;
        admitted.delete(self.id);
        accounts.delete(self.id);
        const liveUse = (entry: LedgerEntry) => usedOf(context.measure(entry, read, NONE, false));
        const withoutRun = admissionPlan({ admitted, waiting, self: {...head}, accounts, availableBytes: availableBytes + freed, liveUse });
        const shortfallBytes = withoutRun.askedBytes === 0 ? 0 : Math.max(0, withoutRun.askedBytes - withoutRun.roomBytes);
        if (!withoutRun.memoryFits || freed === 0) return {id:head.id,shortfallBytes,waitsForCharge:false};

        // Give the head every unrelated holder's charge and promise, and
        // return this run's entire unused promise. Keep its live charge and
        // the reservations the head needs for its growth or handoff.
        const required = new Map<string, LedgerEntry>();
        const requiredAccounts = new Map<string, Account>();
        for (let id = head.grows ?? drawnOn(head, admitted); id !== undefined;) {
          const entry = admitted.get(id);
          if (!entry) break;
          required.set(id, entry);
          requiredAccounts.set(id, {...accounts.get(id)!, lent:0});
          id = drawnOn(entry, admitted);
        }
        for (const [id, entry] of required) {
          const parent = entry.drawsOn === undefined ? undefined : requiredAccounts.get(entry.drawsOn);
          if (parent) parent.lent += requiredAccounts.get(id)!.drawn;
        }
        const returned = [...accounts].reduce((sum, [id, account]) => sum + (required.has(id) ? 0 : account.used), 0);
        const withCharge = admissionPlan({admitted:required,waiting:[],self:{...head},accounts:requiredAccounts,
          availableBytes:availableBytes+returned,liveUse});
        return {id:head.id,shortfallBytes,waitsForCharge:!withCharge.memoryFits};
      } finally { lock.release(); }
    },
    async grow(more, { signal, draining = false }: { signal?: AbortSignal; draining?: boolean } = {}) {
      amount(more, self.what, "grows by");
      if (typeof draining !== 'boolean') throw new TypeError(`memory: ${self.what}'s draining growth option must be boolean`);
      if (released) throw new Error(`memory: ${self.what}'s reservation has been released, so it cannot grow`);
      if (self.liveUse) return; // No forecast: live accounting follows its use instead.
      if (growing !== null) throw new Error(`memory: ${self.what} already waits to grow; it grows by one request at a time`);
      const never = neverFits(bytes + more, context.host.memory().totalBytes, `${self.what} asks to grow by ${gib(more)} to ${gib(bytes + more)}`);
      if (never !== null) throw new RangeError(never);
      const waiter = processIdentity(process.pid);
      if (waiter === null) throw new Error("this process has no identity in /proc");
      // A request of its own in the queue, owned as the reservation is: it
      // lasts no longer than the reservation's owner.
      const request: LedgerEntry = { ...self, id: randomUUID(), seq: 0, bytes: more, waiter, since: new Date().toISOString(), grows: self.id,
        draining, drained: undefined, replaces: undefined, drawsOn: undefined, drawn: undefined };
      const withdraw = new AbortController();
      growing = { id: request.id, withdraw };
      const withdrawn = signal ? AbortSignal.any([signal, withdraw.signal]) : withdraw.signal;
      let outcome: Awaited<ReturnType<typeof wait>>;
      try {
        // Live, an ordinary growth starts new work and waits in the line; a
        // draining one completes work already started. A release while it
        // waits there withdraws it, as it withdraws one waiting in the queue.
        const waits = () => `waits to grow by ${gib(more)} to ${gib(bytes + more)}`;
        // With the entry's own write, so no shrink in between can write the
        // entry without these bytes.
        const joined = (decision: Decision) => { bytes += more; if(decision.backfilled)drained += more; };
        // It keeps its place in the line until the growth has joined its entry.
        outcome = context.live && !draining
          ? await admitInLine(context, request, { priority: reservationOrder(self, liveReservations(dir)).priority, what: `${self.what} (growth)`, askedBytes: more, settle: true },
            withdrawn, recheck => waitOrYield(context, request, withdrawn, waits, joined, undefined, true, recheck))
          : await wait(context, request, withdrawn, waits, joined);
      } catch (error) {
        throw withdraw.signal.aborted ? withdraw.signal.reason : error;
      } finally { growing = null; }
      context.observe(outcome.decision);
      if (outcome.waitedMs !== null) context.report(`memory: ${self.what} grew by ${gib(more)} to ${gib(bytes)} after ${Math.round(outcome.waitedMs / 1000)} s`);
    },
    outranked: () => !released && outrankedIn(dir, self),
    noteOver: async key => { if (!released) await noteOver(dir, self.id, key); },
    async toCome(more, forBytes) {
      if (!Number.isSafeInteger(more) || more < 0) throw new RangeError(`memory: ${self.what}'s growth still to come is a whole number of bytes, not ${more}`);
      if (released) return false;
      // Against the bytes it was computed from, under the lock: a growth
      // admitted meanwhile has already added its peak, which this must keep.
      return rewriteEntry(dir, self.id, entry => released || entry.bytes !== forBytes ? null : { ...entry, toCome: more }, context.every);
    },
    async shrink(less) {
      amount(less, self.what, "gives back");
      if (released) return;
      if (self.liveUse) return;
      if (less >= bytes) throw new RangeError(`memory: ${self.what} holds ${gib(bytes)}, so it cannot give back ${gib(less)}; release it instead`);
      const returned = Math.min(drained, less);
      bytes -= less; drained -= returned;
      try { await rewrite(); }
      catch (error) { bytes += less; drained += returned; throw error; }
    },
    release() {
      if (released) return;
      released = true;
      if (growing !== null) {
        growing.withdraw.abort(new Error(`memory: ${self.what}'s reservation was released while it waited to grow`));
      }
      closed=releaseLedgerEntries(dir,[...(growing?[{id:growing.id,state:"waiting" as const}]:[]),{id:self.id,state:"admitted"}],self.what,context.report);
    },
  };
}

/**
 * Waits until `request.bytes` may start, then holds them until the returned
 * reservation is released or its owner exits. Inside a parent's reservation
 * (RESERVATION_ENV) it returns at once and asks for nothing.
 */
export async function reserve(request: ReserveRequest, options: ReserveOptions = {}): Promise<Reservation> {
  const env = options.env ?? process.env;
  const dir = resolve(options.dir ?? env[LEDGER_ENV] ?? LEDGER_DIR);
  const report = options.report ?? console.error;
  const what = label(request.what);
  const { priority = "agent" } = request;
  if (request.liveUse && request.bytes !== 0) throw new TypeError("a live job has no byte forecast; pass zero bytes");
  const bytes = request.liveUse ? peakReservation([1]) : request.bytes;
  amount(bytes, what, "reserves");
  if (!PRIORITIES.includes(priority)) throw new RangeError(`memory: no priority ${String(priority)}; one of ${PRIORITIES.join(", ")}`);
  const nested = inside(env[RESERVATION_ENV], dir, request.owner?.pid ?? process.pid, what, bytes, report);
  if (nested !== null) {
    if (options.joint !== undefined) {
      // A caller may measure inside an ancestor's job, but must not pre-reserve
      // the measurement itself: that would keep memory while its CPUs wait.
      const entry = readEntries(dir, "admitted").find(entry => entry.id === nested.id);
      if (entry?.owner.pid === process.pid) throw new Error("a measurement must enter through with-lock.sh --key, without an outer admit.ts reservation");
      for (;;) {
        options.signal?.throwIfAborted();
        const lock = lockLedger(dir);
        let go = false;
        try { if (lock !== null) go = options.joint.ready() && options.joint.acquire(); }
        finally { lock?.release(); }
        if (go) break;
        await pause(options.everyMs ?? POLL_MS, undefined, { signal: options.signal });
      }
    }
    return nested;
  }

  const waiter = processIdentity(process.pid);
  if (waiter === null) throw new Error("this process has no identity in /proc");
  const pid = request.owner?.pid ?? process.pid;
  const owner = pid === process.pid ? waiter : processIdentity(pid);
  if (owner === null) throw new Error(`memory: ${what}'s owner, pid ${pid}, is not running`);
  const host = hostObservations(env);
  const never = neverFits(bytes, host.memory().totalBytes, `${what} asks ${gib(bytes)}`);
  if (never !== null) throw new RangeError(never);
  const unmeasured = [...new Set(request.unmeasured ?? [])];
  if (!keyList(unmeasured)) throw new TypeError(`memory: ${what}'s unmeasured keys are not step or job keys: ${unmeasured.join(", ")}`);
  if (request.replaces !== undefined) taking(dir, request.replaces, owner.pid, what);
  // Inside another job's reservation -- the one it names, else its nearest
  // ancestor process's -- it draws on that one first.
  const drawsOn = (request.drawsOn === undefined ? undefined : counting(dir, request.drawsOn, owner.pid, request.replaces, what))
    ?? ancestorReservation(dir, owner.pid, request.replaces);
  const self: LedgerEntry = {
    version: 2, id: randomUUID(), seq: 0, bytes, what, priority, owner, waiter,
    measure: measureFor(host, owner, request.owner?.cgroup, request.owner?.tree), since: new Date().toISOString(), grows: null,
    ...(unmeasured.length ? { unmeasured } : {}),
    ...(request.liveUse ? { liveUse: true } : {}),
    ...(request.declared ? { declared: true } : {}),
    ...(request.toCome !== undefined ? { toCome: request.toCome } : {}),
    ...(request.replaces !== undefined ? { replaces: request.replaces } : {}),
    ...(drawsOn !== undefined ? { drawsOn } : {}),
  };
  const used = options.used;
  const machine = dir === resolve(LEDGER_DIR);
  const context: Context = {
    dir, host, report, every: options.everyMs ?? POLL_MS, observe: options.observe ?? (() => {}),
    live: (options.admission ?? (machine ? "live" : "ledger")) === "live", machine,
    measure: used ? suppliedMeasure(used) : (entry, table, exclude, where) => measuredParts(entry, table, exclude, host, where),
  };
  // A job of its own waits in the live line, and keeps its place there until
  // its entry is admitted. One drawing on another job's reservation runs
  // inside that job, and one taking a reservation over continues its job:
  // neither starts anything new.
  const waits = () => `waits for ${gib(bytes)}`;
  const { decision, waitedMs } = context.live && drawsOn === undefined && request.replaces === undefined
    ? await admitInLine(context, self, { priority, what, askedBytes: bytes, settle: options.followed !== true }, options.signal,
      recheck => waitOrYield(context, self, options.signal, waits, () => {}, options.joint, true, recheck), options.joint)
    : await wait(context, self, options.signal, waits, undefined, options.joint);
  const reservation = holding(self, context);
  try { context.observe(decision); }
  catch (error) { reservation.release(); throw error; }
  if (waitedMs !== null) report(`memory: ${what} admitted with ${gib(bytes)} after ${Math.round(waitedMs / 1000)} s`);
  return reservation;
}

// ---------------------------------------------------------------------------
// A job's memory, and the ledger's state.
// ---------------------------------------------------------------------------

/** A job that reserves memory outside any step. */
export type JobRequest = {
  /** Its name in the scheduling history, where its earlier runs left their peaks. */
  key: string;
  what: string;
  /** Present: a worker basis at this measured width. Absent: a whole-job basis. */
  units?: number;
  /** The most it can ever hold, its own kernel cap where it has one: it never reserves more. */
  atMostBytes?: number;
  /** An admitted reservation of the same job this one takes over (`ReserveRequest.replaces`): nothing is admitted between the two. */
  replaces?: string;
  /**
   * The one case this admission runs, for a case-sized key (CASE_KEYS): a
   * path inside the tree these tools are in, absolute or relative to it. It reserves that
   * case's own peaks, and its peak goes to the case history.
   */
  case?: string;
};

/** What a job reserves, why, and the history its peak goes to. */
export type JobSizing = { bytes: number; basis: MemorySizing["basis"]; history: string; units: number; sampleBasis:JobBasis|"case";
  /** A case-sized key's case: its history file and its key there. */
  case?: { readonly path: string; readonly history: string; readonly key: string } };

/** Adds a job's observed peak to the history its sizing names; a warning when it could not. */
export function recordJobPeak(sizing: Pick<JobSizing, "history" | "units" | "sampleBasis"> & { case?: { readonly history: string; readonly key: string } }, key: string, peak: number): string | undefined {
  if (sizing.sampleBasis === "case") {
    if (!sizing.case) throw new Error(`memory: ${key}'s case peak has no case`);
    return writeCaseHistory(sizing.case.history, [{ key: sizing.case.key, peak }]);
  }
  return writeCostHistory(sizing.history, { jobs: [{ key, peak, basis: sizing.sampleBasis, width: sizing.units }] });
}

/**
 * What a job reserves in the environment `env`: per worker, what its own
 * peaks in the history of the target it runs against say (step-scheduling.ts's
 * `historyFile`). A job without peaks returns zero and basis `live`: no
 * forecast, with admission and accounting following live use and its margin.
 * Measured forecasts stay capped at the machine and the job's own kernel cap.
 */
export function jobSizing(request: Omit<JobRequest, "what">, env: NodeJS.ProcessEnv = process.env): JobSizing {
  const units = request.units ?? 1;
  if (!KEY.test(request.key)) throw new TypeError(`memory: a job's key is lower-case words joined by hyphens, not ${JSON.stringify(request.key)}`);
  if (!Number.isSafeInteger(units) || units < 1) throw new RangeError(`memory: ${request.key} runs a positive whole number of workers, not ${units}`);
  if (request.atMostBytes !== undefined) amount(request.atMostBytes, request.key, "holds at most");
  const history = historyFile(env);
  if (CASE_KEYS.has(request.key)) return caseSizing(request, history, env);
  if (request.case !== undefined) throw new TypeError(`memory: job key ${request.key} is not sized per case; --case applies to ${[...CASE_KEYS.keys()].join(", ")}`);
  const sampleBasis:JobBasis=request.units===undefined?"job":"worker";
  const owned=bindJobBasis(history,request.key,sampleBasis);
  const { totalBytes } = machineMemory(env);
  const capacity = totalBytes - SYSTEM_FLOOR_BYTES;
  const unit = jobReservation(owned,request.key,sampleBasis);
  if (unit.basis === "live") return { bytes: 0, basis: "live", history, units, sampleBasis };
  const bytes = Math.max(1, Math.min(unit.bytes * units, capacity, request.atMostBytes ?? Infinity));
  return { bytes, basis: unit.basis, history, units, sampleBasis };
}

/** A case-sized key's admission: that case's own peaks, else live use and margin. */
function caseSizing(request: Omit<JobRequest, "what">, history: string, env: NodeJS.ProcessEnv): JobSizing {
  if (request.case === undefined) throw new TypeError(caseKeyRefusal(request.key, "--case is required"));
  if (request.units !== undefined) throw new TypeError(caseKeyRefusal(request.key, "--workers does not apply"));
  const identity = caseIdentity(request.key, { project: request.case }, TOOLING_ROOT);
  dropCaseKeyJobRow(history, request.key);
  const file = caseHistoryFile(request.key, env), key = caseMemoryKey(identity);
  const own = { path: identity.path, history: file, key };
  const forecast = caseReservation(readCaseHistory(file), key);
  if (forecast === undefined) return { bytes: 0, basis: "live", history, units: 1, sampleBasis: "case", case: own };
  const { totalBytes } = machineMemory(env);
  const bytes = Math.max(1, Math.min(forecast, totalBytes - SYSTEM_FLOOR_BYTES, request.atMostBytes ?? Infinity));
  return { bytes, basis: "measured", history, units: 1, sampleBasis: "case", case: own };
}

const WATCHER = new URL("./memory-watch.ts", import.meta.url);

/**
 * The cgroup a trial follow reads (live-admission.ts's TrialFollow): the one
 * its owner runs in now (an admit.ts job moves into a scope of its own after
 * admission), else the one its measure names. Evidence only: a read that
 * fails is null, and never the job's failure.
 */
export function entryGroup(entry: LedgerEntry): string | null {
  try { return cgroupOf(entry.owner.pid) ?? entry.measure.cgroup?.path ?? null; }
  catch { return entry.measure.cgroup?.path ?? null; }
}
const heldGroup = (held: Pick<Reservation, "ledger" | "id">) => {
  try { const entry = admittedEntry(held.ledger, held.id); return entry === null ? null : entryGroup(entry); }
  catch { return null; }
};

/** The trial's follow of reservation `id` in `ledger`: the machine's ledger's jobs only, as only they started through the live line. None when its observations cannot be had: the follow is evidence only. */
export function trialFollow(ledger: string, id: string, env: NodeJS.ProcessEnv, options: { settle?: boolean; report?: (line: string) => void } = {}): TrialFollow | undefined {
  if (resolve(ledger) !== resolve(LEDGER_DIR)) return undefined;
  try { return new TrialFollow(ledger, id, hostObservations(env), options); }
  catch (error) { (options.report ?? console.error)(`memory: the admission trial cannot follow ${id}: ${String(error)}`); return undefined; }
}
/** How often the watcher of a job's peak samples what its reservation's measure holds. */
export const WATCH_MS = POLL_MS;

/**
 * Watches the peak of a job that `admit.ts` is about to become, from a
 * process of its own (memory-watch.ts): it samples what the reservation's
 * measure holds every WATCH_MS, says in the entry when that passes what the
 * job reserved, and adds the most it saw, per worker, to the history under
 * the job's key once the reservation has ended. It runs under `setsid -f`:
 * in a session of its own, and orphaned at once, so it is in neither the
 * job's process tree nor its process group -- the job's measure does not
 * count it, and a signal to the job's group does not end it before it has
 * written the peak. It holds the job's standard output and error open, so a
 * caller that reads the job's output to its end has the peak written by
 * then. Its collected scope is a sibling of the command's service under the
 * run's tooling slice: stopping the command cannot reach the final history
 * write. After the command ends, only its flush has a bounded lifetime.
 * A scope that cannot start refuses before the command executes.
 */
export function watchPeak(reservation: Pick<Reservation, "id" | "ledger" | "env">, job: Pick<JobSizing, "history" | "units" | "sampleBasis"> & { key: string; case?: { readonly history: string; readonly key: string } },
  env:NodeJS.ProcessEnv=process.env): void {
  const scope=peakWatcherScope(reservation.id),slice=toolingSlice(env);
  const started = spawnSync("systemd-run", ["--user","--scope","--quiet","--collect",`--unit=${scope}`,
    ...toolingSliceArgs(env, priorityOf(reservation.env)),`--description=memory peak watcher for ${job.key}`,"--","setsid","-f",process.execPath,
    fileURLToPath(WATCHER), reservation.ledger, reservation.id, job.case?.history ?? job.history, job.key, job.sampleBasis, String(job.units),scope,
    ...(job.case ? [job.case.key] : [])],
    { stdio: ["ignore", "inherit", "inherit"], cwd: "/", env: { PATH: env.PATH ?? "/usr/bin:/bin",...hostInfrastructure(env),...hostObservationEnvironment(env),...(slice?{NTS_TOOLING_SLICE:slice}:{}) } });
  if (started.error||started.status !== 0) throw new ToolingInstrumentError('tooling-setup',
    `memory: ${job.key}'s peak watcher scope ${scope} could not start: ${started.error?.message??`systemd-run ended ${started.status??started.signal}`}`);
}

/**
 * Samples a job's peak on a thread of its own process (memory-watch.ts),
 * every WATCH_MS while its reservation is held: a job that blocks in a child
 * process is sampled all the same. `stop` ends it, and returns the most the
 * reservation's measure held, its own last sample included.
 */
function samplePeak(reservation: Pick<Reservation, "id" | "ledger">, key: string, env:NodeJS.ProcessEnv,report:(line:string)=>void): { stop(): number;closed:Promise<void> } {
  const shared = new SharedArrayBuffer(8), cell = new BigInt64Array(shared);
  const terminal=newWorkerTerminal();
  let worker: Worker | null = null, fixtureFailure:Error|undefined;
  let lifecycle:ReturnType<typeof workerLifecycle>|undefined;
  try {
    // The file-backed sampler owns its flags. Eval modes and parent preloads
    // describe the caller, and cannot be applied to this Worker entry.
    worker = new Worker(WATCHER, { execArgv: [], workerData: { ledger: reservation.ledger, id: reservation.id, key, peak: shared, terminal:terminal.buffer, observations:hostObservationEnvironment(env) } });
    lifecycle=workerLifecycle(worker,`memory: ${key} sampler`,report,workerDrainClock(env),terminal);
    worker.postMessage({kind:"start"});
    // A sampler that fails leaves the job less measured, never stopped.
    worker.on("error", error => {if(error instanceof Error && error.name==="HostObservationError")fixtureFailure=error;});
  } catch(error) { if(error instanceof HostObservationError)throw error;report(`memory: ${key} sampler did not start: ${String(error)}`);worker = null; }
  return {
    closed:lifecycle?.closed??Promise.resolve(),
    stop() {
      let last = 0;
      try {
        const entry = admittedEntry(reservation.ledger, reservation.id);
        if (entry !== null) last = entryUsage(entry,{env});
        if(fixtureFailure)throw fixtureFailure;
        return Math.max(last, Number(Atomics.load(cell, 0)));
      } catch(error) { if(error instanceof HostObservationError || (error as Error).name==="HostObservationError")throw error;return Number(Atomics.load(cell,0)); }
      finally {lifecycle?.stop();worker=null;}
    },
  };
}

/**
 * The memory a job holds while it runs, reserved once at its start. Inside a
 * reservation already -- a gate step's, or one this process reserved before,
 * named by RESERVATION_ENV in the job's environment -- it is that one, and
 * nothing is asked or measured: the job keeps sizing itself by its step's
 * budget, and its memory is the step's. Otherwise it reserves what
 * `jobSizing` says, at the priority PRIORITY_ENV names (an agent's by
 * default), and names the reservation in the job's environment, so that the
 * job's later calls and the processes it starts run inside it; it ends when
 * the handle is released or the process exits, and then the most it held,
 * sampled while it ran, goes to the job's history (`samplePeak`). A job that
 * starts a gate run holds none across it: the run reserves its own.
 *
 * The job's environment is `options.env`, this process's by default: where
 * the ledger, the reading, the history and a reservation already held are
 * found.
 */
export async function reserveJob(request: JobRequest,
  options: { env?: NodeJS.ProcessEnv; signal?: AbortSignal; report?: (line: string) => void } = {}): Promise<Reservation> {
  const env = options.env ?? process.env;
  const report = options.report ?? (line => process.stderr.write(`${line}\n`));
  const sizing = jobSizing(request, env);
  const held = await reserve({ bytes: sizing.bytes, what: request.what, priority: priorityOf(env), liveUse: sizing.basis === "live", unmeasured: sizing.basis === "measured" ? [] : [request.key],
    ...(request.replaces === undefined ? {} : { replaces: request.replaces }) },
    { env, signal: options.signal, report, followed: true });
  if (held.inherited) return held;
  let sampler:ReturnType<typeof samplePeak>;
  try{sampler=samplePeak(held,request.key,env,report);}catch(error){held.release();throw error;}
  // The trial's end record: this process's release outlives the job's work
  // (its sampler thread takes the settled sample, live-admission.ts).
  const follow = trialFollow(held.ledger, held.id, env, { settle: false, report });
  follow?.observe(heldGroup(held));
  // What the environment named before, so that the release leaves it so: a
  // ledger the job was already given stays its ledger.
  const before = new Map(Object.keys(held.env).map(name => [name, env[name]]));
  Object.assign(env, held.env);
  let released = false;
  let releaseComplete!:()=>void;
  const afterRelease=new Promise<void>(resolve=>{releaseComplete=resolve;});
  const release = () => {
    // A second call does nothing: the peak goes to the history once.
    if (released) return;
    released = true;
    let peak:number,sampled:number|null=null;
    try{peak=sampler.stop();sampled=peak;}
    finally {
      // The trial's end: evidence only, so nothing it reads or writes can change the release.
      try{follow?.observe(heldGroup(held));follow?.end(sampled);}catch{/* the trial log says less */}
      try {
        held.release();
        for (const [name, value] of Object.entries(held.env)) {
          if (env[name] !== value) continue;
          const was = before.get(name);
          if (was === undefined) delete env[name];
          else env[name] = was;
        }
      } finally {releaseComplete();}
    }
    if (peak <= 0) return;
    const warning = recordJobPeak(sizing, request.key, peak);
    if (warning) report(`memory: ${request.key}'s peak is not in its history: ${warning}`);
  };
  // held.closed is assigned by release(). A failed sampler must neither
  // bypass that locked cleanup nor read its initially resolved promise.
  const closed=Promise.allSettled([sampler.closed,afterRelease.then(()=>held.closed)]).then(results=>{
    const errors=results.filter(result=>result.status==='rejected').map(result=>result.reason);
    if(errors.length===1)throw errors[0];
    if(errors.length>1)throw new AggregateError(errors,`memory: ${request.key} close failed: ${errors.map(String).join('; ')}`);
  });
  // Process-lifetime owners report sampler failure through its lifecycle.
  // Scoped owners still receive the rejection when they await this boundary.
  void closed.catch(()=>{});
  const unregister=registerCommandCloser(`memory reservation ${request.key}`,{close:release,closed:()=>closed});
  void closed.then(unregister,unregister);
  return {
    closed,
    id: held.id, ledger: held.ledger, inherited: false, env: held.env,
    active: () => held.active(),
    get bytes() { return held.bytes; },
    get drained() { return held.drained; },
    grow: (bytes, growOptions) => held.grow(bytes, growOptions),
    shrink: bytes => held.shrink(bytes),
    outranked: () => held.outranked(),
    noteOver: key => held.noteOver(key),
    toCome: (bytes, forBytes) => held.toCome(bytes, forBytes),
    release,
  };
}

/** A quiescent job returns only its own idle forecast. Its existing sampler
 * keeps the whole job's peak, and normal growth restores capacity before work.
 * An inherited handle never rewrites its parent's reservation. */
export async function yieldJobMemory(reservation:Reservation,env:NodeJS.ProcessEnv,signal?:AbortSignal):Promise<{returned:number;resume:()=>Promise<void>}>{
  signal?.throwIfAborted();
  const idle={returned:0,resume:async()=>{signal?.throwIfAborted();}};
  if(reservation.inherited)return idle;
  const entry=admittedEntry(reservation.ledger,reservation.id);
  if(!entry||!reservation.active())throw Error('memory: cannot yield an ended job reservation: '+reservation.id);
  const identity=processIdentity(process.pid);
  if(!identity||entry.owner.pid!==identity.pid||entry.owner.start!==identity.start||entry.owner.boot!==identity.boot)
    throw Error('memory: idle yield requires the job reservation owner: '+reservation.id);
  if(entry.liveUse)return idle;
  const forecast=reservation.bytes,retained=Math.min(forecast,peakReservation([Math.max(1,entryUsage(entry,{env}))]));
  const returned=forecast-retained;
  if(returned>0)await reservation.shrink(returned);
  let restoring:Promise<void>|undefined;
  return {returned,resume:()=>restoring??=Promise.resolve().then(async()=>{
    signal?.throwIfAborted();
    if(!reservation.active())throw Error('memory: cannot resume an ended job reservation: '+reservation.id);
    const missing=forecast-reservation.bytes;
    if(missing>0)await reservation.grow(missing,{signal,draining:false});
  })};
}

/** The admitted entry `id` in `dir` while its owner lives; null once it is released, or dropped, or its owner has exited. */
export function admittedEntry(dir: string, id: string): LedgerEntry | null {
  const file = entryPath(dir, "admitted", id);
  let entry: LedgerEntry;
  try { entry = parseEntry(readFileSync(file, "utf8"), file); }
  catch (error) { if (gone(error)) return null; throw error; }
  return alive(entry.owner) ? entry : null;
}

/**
 * What an admitted entry's measure holds now; `exclude`, a process in it that
 * is not the job's, is not counted. A reservation drawn on this one counts
 * here too: this is what the job held, as its history learns it.
 */
export function entryUsage(entry: LedgerEntry, options: { exclude?: number; env?:NodeJS.ProcessEnv; host?:HostObservations } = {}): number {
  return measured(entry, processTable, options.exclude === undefined ? NONE : new Set([options.exclude]), options.host??hostObservations(options.env));
}

/** The same measure as parts, each in the cgroup that holds it, as the holders census attributes it. */
export function entryParts(entry: LedgerEntry, options: { env?: NodeJS.ProcessEnv } = {}): HeldPart[] {
  return measuredParts(entry, processTable, NONE, hostObservations(options.env), true);
}

/** The ledger as a status reader prints it: kind "memory", in `check.ts status --json`'s envelope. */
export type LedgerStatus = {
  version: 1; kind: "memory"; at: string; ledger: string;
  machine: { total_bytes: number; available_bytes: number; floor_bytes: number };
  /**
   * What the live admitted jobs have still to take, and the room that leaves
   * the queue, as the decision on its head counts them: a reservation of
   * lower priority than the head promises it only its use and a margin.
   * A live job promises only its current margin at every priority. With
   * nothing waiting, a measured forecast promises all it has not used.
   */
  pending_bytes: number; room_bytes: number;
  /**
   * `unmeasured`: the steps or jobs a reservation sized without a measurement
   * of their own in their history; `over`: those that held more than they
   * reserved. `draws_on`: the reservation of an ancestor process this one
   * draws on, of which `drawn_bytes` are its bytes; `lent_bytes`: what this
   * one has lent those that draw on it, which it does not promise.
   * `used_bytes` leaves out what a reservation that draws on this one
   * measures itself.
   */
  admitted: { id: string; what: string; priority: Priority; bytes: number; used_bytes: number; owner_pid: number; since: string; live: boolean;
    unmeasured: string[]; over: string[]; draws_on: string | null; drawn_bytes: number; lent_bytes: number; drained_bytes: number; liveUse?: boolean }[];
  /** In the queue's order. */
  waiting: { id: string; what: string; priority: Priority; bytes: number; grows: string | null; draining: boolean; owner_pid: number; waiter_pid: number; since: string; waited_s: number; live: boolean }[];
  /** Who holds the machine's memory, by cgroup, ledgered and not (memory-holders.ts); the missing observation by name when the census cannot be read. */
  holders: MemoryHolders | { unavailable: string };
  /**
   * `live`: the ledger only records, and the live line (live-admission.ts)
   * decides; `line` is that line, in its order, each with how long it has
   * waited. `ledger`: the queue above decides, and `line` is empty.
   */
  admission: "live" | "ledger";
  line: { id: string; what: string; rank: Priority; pid: number; arrived: string; waited_s: number }[];
};

/** The ledger's state, read without the lock: each admitted job with what it uses now, the queue in order, and the room between them. */
export function ledgerStatus(options: { dir?: string; env?: NodeJS.ProcessEnv } = {}): LedgerStatus {
  const env = options.env ?? process.env;
  const dir = resolve(options.dir ?? env[LEDGER_ENV] ?? LEDGER_DIR);
  const view = readLedger(dir);
  const { availableBytes, totalBytes } = machineMemory(env);
  let table: Table | undefined;
  const read = () => table ??= processTable();
  const now = Date.now();
  const admission = dir === resolve(LEDGER_DIR) ? "live" as const : "ledger" as const;
  const line = readLine(dir, alive).map(waiter => ({ id: waiter.id, what: waiter.what, rank: waiter.rank, pid: waiter.pid,
    arrived: new Date(waiter.arrived).toISOString(), waited_s: Math.max(0, (now - waiter.arrived) / 1000) }));
  // A dead entry is dropped by the next decision, so it uses and promises nothing.
  const live = new Map(view.admitted.filter(entry => entry.live).map(entry => [entry.id, entry]));
  const host = hostObservations(env);
  const accounts = accountsOf(live, (entry, exclude) => measuredParts(entry, read, exclude, host, true), read, host);
  let holders: LedgerStatus["holders"];
  try {
    holders = memoryHolders(host, [...live.values()].map(entry => ({ id: entry.id, what: entry.what, priority: reservationOrder(entry, live).priority, parts: accounts.get(entry.id)!.parts })));
  } catch (error) {
    if (!(error instanceof HostObservationError)) throw error;
    holders = { unavailable: error.message };
  }
  const admitted = view.admitted.map(entry => {
    const account = accounts.get(entry.id) ?? { used: 0, lent: 0, drawn: 0 };
    const on = entry.live ? drawnOn(entry, live) : undefined;
    return {
      id: entry.id, what: entry.what, priority: reservationOrder(entry, live).priority, bytes: entry.liveUse ? peakReservation([Math.max(1, account.used)]) : entry.bytes,
      ...(entry.liveUse ? { liveUse: true } : {}),
      used_bytes: account.used, owner_pid: entry.owner.pid, since: entry.since, live: entry.live,
      unmeasured: entry.unmeasured ?? [], over: entry.over ?? [],
      draws_on: on ?? null, drawn_bytes: on === undefined ? 0 : account.drawn, lent_bytes: account.lent, drained_bytes: entry.drained ?? 0,
    };
  });
  const waiting = view.waiting.map(entry => ({...entry, ...reservationOrder(entry, live)})).sort(queueOrder);
  const head = waiting.find(entry => entry.live) ?? null;
  const pending = pendingFor(admitted.filter(entry => entry.live).map(entry => ({ entry: {...entry,drained:entry.drained_bytes}, used: entry.used_bytes, lent: entry.lent_bytes })), head);
  return {
    version: 1, kind: "memory", at: new Date(now).toISOString(), ledger: dir, admission, line,
    machine: { total_bytes: totalBytes, available_bytes: availableBytes, floor_bytes: SYSTEM_FLOOR_BYTES },
    pending_bytes: pending, room_bytes: availableBytes - pending - SYSTEM_FLOOR_BYTES,
    admitted,
    waiting: waiting.map(entry => ({
      id: entry.id, what: entry.what, priority: entry.priority, bytes: entry.bytes, grows: entry.grows, draining: entry.draining ?? false,
      owner_pid: entry.owner.pid, waiter_pid: entry.waiter.pid, since: entry.since,
      waited_s: Math.max(0, (now - Date.parse(entry.since)) / 1000), live: entry.live,
    })),
    holders,
  };
}
