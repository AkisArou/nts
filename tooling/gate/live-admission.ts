// Live memory admission: whether a job may start now, from what the machine
// holds now and what the jobs already started are still expected to take, and
// in what order waiting jobs start. It is the machine's one admission for
// heavy work, whoever runs it -- the landing check, an agent's build, the
// full check. Nothing reserves memory: a start holds nothing for its job's
// life, and the kernel enforces what admission cannot.
//
// **A job starts when it is first in line and the machine has room**
// (`decideStart`):
//
//   room = MemAvailable - landing headroom - growth still to come
//   start when room >= START_FLOOR_BYTES and memory PSI full avg10 < PRESSURE_FULL_MAX
//
// The floor is the same for every job, and nothing here charges the starting
// job's own size. The kernel enforces the rest: the landing's slice is
// protected (MemoryLow, set by rank-slices.ts from the landing service), so
// under pressure the lower ranks' slices are reclaimed first; the OOM scores
// (ranks.ts) order kills; each step and case has its runaway MemoryMax. A job
// the kernel kills when no limit was reached is the machine's failure, and
// runs again once (admit.ts; a gate step through its memory-pressure result).
//
// **The landing headroom** is what a landing is expected to take that it does
// not hold yet: the landing's protection less what the landing's slice holds
// now. The protection is the larger of two readings of one figure, never their
// sum. The kernel's is the landing slice's memory.low, which only the landing
// service writes (rank-slices.ts): the landing p90 while a landing is checking,
// zero otherwise. A raise in any of its layers with no landing checking is
// stale (tooling from before that rule raised it, on 2026-12-13 a historical
// benchmark count): the machine's line wakes the service to release it
// (release-wake.ts, landing-protection.ts) and counts the kernel's until then.
// Every line reads it, whatever its nesting: a full-check candidate admits its
// steps in a line of its own, whose log holds no landing peak and whose waiters
// are never a landing's (the global OOMs of 21:19Z 12-03). The line's own is
// the p90 of the whole landings' measured peaks in its log (`run-peak` records
// written by the landing owner), counted while the line sees a landing (its
// slice holds a process, or a landing waits), so a failed raise never takes the
// headroom away. With fewer than LANDING_MIN_SAMPLES peaks the p90 is the
// largest so far, and zero before the first. The peak and what is held are one
// basis (RUN_PEAK_BASIS): memory.stat's anon + kernel + shmem, page cache left
// out, which the kernel can drop for anyone. A peak recorded on any other basis
// is not a landing peak and is never counted. Until there are enough whole
// samples for a p90, the unmarked history supplies a transition floor.
//
// **The growth still to come** is, for each started job (the register below),
// what it is still expected to take beyond what it holds: the peak its key
// last measured (step-scheduling.ts's `measuredPeak`) less its charge now, or
// for a job whose key no history on the machine has measured UNMEASURED_GROWTH
// of its charge; a gate run publishes its own figure from its running steps
// (`toCome`). A key its own tree never measured takes the largest peak another
// history on the machine holds for it (step-scheduling.ts's `admissionPeaks`),
// and its entry names that history (`borrowed`). A job that has
// held more than its key's peak (its sampler's figure, or its charge now) has
// refuted that peak and counts as never measured, and never less than what it
// has already shown it holds: the larger of its most held less its charge and
// UNMEASURED_GROWTH of its charge (`jobGrowth`). A gate step past its own peak
// counts the same way. A start counts
// the growth of started jobs at its own rank or higher; lower ranks are
// reclaimed and killed first. Other ranks account for the landing through
// its headroom. A landing start bounds the landing's summed growth by the
// same figure, its measured envelope less what its slice holds
// (`landingForecast`): each step's own peak, summed over steps that never
// peak together, is no forecast of the landing's joint peak. A landing past
// its envelope takes memory from lower ranks first, which is what their
// rank is for. The term is bounded by what is running: a
// job's part is zero once it holds its peak, and goes with the job. Two
// individually eligible heavy jobs therefore cannot both start into the same
// memory (the global OOM of 07:26Z 11-29).
//
// **The line.** One file per waiting job under `<line>/waiters/`, naming its
// rank, its arrival and its process (pid, boot, start time). Waiters are
// ordered by rank (ranks.ts), then by arrival. A reader drops a waiter whose
// process has gone. A waiter starts only at the head of the line: everyone
// behind the head is of its rank or lower, so counts at least the growth the
// head counts against the same floor; a head that cannot start means nobody
// behind it could.
//
// **The register.** One file per started job under `<line>/started/`: its
// rank, what it is, its owner process, what measures it (its cgroup, or its
// owner's process tree), its measured peak and, for a gate run, the growth it
// publishes. A bound slice remains visible until it drains. A live handoff
// (JOB_ENV) lets nested work attach its growth to that entry without a
// waiter. Readers count the larger of the job's remaining growth and the
// sum of its children's remaining growth.
//
// **A disk wait pauses its job.** Disk is admitted inside a started job
// (disk-capacity.ts), so a job can start and then wait for disk, not memory.
// While it does, and the wait is all the job does (every process its measure
// holds is the waiting one or an ancestor of it: `otherWork`), the waiting
// process pauses the outermost started entry that measures it, following
// lines that name the entry they run inside (`outermostJob`): a pause file
// beside the entry, written under the line's lock, that expires with the
// waiting process. A paused job's growth counts nothing (`startedGrowth`).
// Only the process that paused a job resumes it, through the line that holds
// the entry (`resumeAfterDisk`): a waiter enters at the job's rank and its
// start's place (`LinePlace`) while the pause stays, so a queued resume
// charges no start ahead of it and nothing behind it starts first. Its start
// is decided as any other, and the pause goes in that start, under the
// line's lock, so the next start counts the job's growth again. The disk is
// read again after that start: what the wait saw free was never held for it.
//
// **One start at a time.** The decision that starts a job is made again under
// the flock on `<line>/lock`, and its registration (or a gate run's new
// figure) is written under the same lock before its waiter leaves the line:
// each start counts every start before it, so two starts in one burst never
// both miss each other. The lock is held for milliseconds and never across a
// wait.
//
// **The log** is `<line>/live/<UTC day>.jsonl`, one JSON line per event: each
// `start` (its wait, the room, growth and pressure it saw), each `run-peak`
// (the landing headroom's input), a landing run's `landing-pressure` at its
// start and end, each `oom-retry`, `evicted`, `evict-skipped` and `job-run` (admit.ts, eviction.ts). It is evidence and the
// landing's peaks; a failed write is said once and changes no decision.
import { appendFileSync, existsSync, mkdirSync, readdirSync, readFileSync, realpathSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { createHash, randomUUID } from "node:crypto";
import { homedir } from "node:os";
import { join } from "node:path";
import { setTimeout as pause } from "node:timers/promises";
import { HostObservationError, parseUnreclaimed, scopeMayHold, type HostObservations, type PressureReading } from "./host-observations.ts";
import { PRIORITIES, RANK_SLICE, RANK_SLICES, type Priority } from "./ranks.ts";
import { readProcessStat, readProcessStats } from "../differential/process-stat/main.ts";
import { fileLockDeadline, lockFileSync, type FileLock } from "../differential/file-lock.ts";
import { releaseWaker } from "../landing/release-wake.ts";
import { processCgroup as readProcessCgroup } from "../landing/tree-users.ts";
import { landingProtectionLayers, type ProtectedGroups } from "./landing-protection.ts";
import { durableRecord } from "./durable-record.ts";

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
/** What a never-measured job is expected still to take, as a share of what it holds now. */
export const UNMEASURED_GROWTH = 0.25;
/**
 * How long a job runs before its own run, not its key's history, bounds its
 * growth: from then it counts at most the most it has held in this run, plus
 * OWN_RUN_MARGIN of that, less what it holds now (`jobGrowth`). Chosen by
 * replaying 2026-12-22 to 12-29's line log (docs/records/notebooks/
 * admission-own-run-20261229.md): at 60 minutes and half again, the own-run
 * figure fell short of what a job went on to take at 2 of 457 readings, by
 * 2.4 GiB at most, inside the start floor; at 20 or 30 minutes, or a quarter
 * more, it fell short at 2 to 12% of readings and by up to 10.5 GiB.
 */
export const OWN_RUN_AGE_MS = 60 * 60_000;
export const OWN_RUN_MARGIN = 0.5;
/**
 * The line's rule for the growth a start counts. `young`: a started job of
 * any rank but a landing's counts its growth (its key's peak less what it
 * holds, or its published figure) only while it is younger than YOUNG_MS,
 * since memory a job will take shows in what is available within minutes of
 * its start; after that the eviction watch (eviction.ts) answers a machine
 * that runs short. `forecast`: every started job counts its forecast for as
 * long as it runs (`jobGrowth`). The landing's envelope and headroom are the
 * same under both. Chosen by replaying 2026-12-26 to 12-29's line log
 * (docs/records/notebooks/admission-own-run-20261229.md): with the watch,
 * agents' waiting fell 21% and no moment ran out of memory.
 */
export const ADMISSION_RULE: "young" | "forecast" = "young";
export const YOUNG_MS = 3 * 60_000;
const WAIT_REPORT_MS = 300_000;
const LOCK_RETRY_MS = 20;
export const WAITERS_DIR = "waiters";
export const STARTED_DIR = "started";
export const LOG_DIR = "live";
export const LOG_VERSION = 1;
/** The one basis of a landing peak and of what the landing's slice holds (host-observations.ts's parseUnreclaimed). */
export const RUN_PEAK_BASIS = "anon+kernel+shmem";

/** The machine's line. The directory keeps the name it had under the admission trial, so a tree from before this code still shares its waiters. */
export const LINE_DIR = join(homedir(), ".cache/nts-gate/admission-trial");
/**
 * Another line directory, a test's or a measured run's own. The variable keeps
 * its older name: a commit the full check measures reads the same variable,
 * so its run folder stays its own whatever code it runs.
 */
export const LINE_ENV = "NTS_MEMORY_LEDGER";
/** The started job a process runs inside: its admissions start at once and register nothing. */
export const JOB_ENV = "NTS_MACHINE_JOB";
export const lineDir = (env: NodeJS.ProcessEnv = process.env) => env[LINE_ENV] || LINE_DIR;

const lineIdentity = (dir: string) => {
  mkdirSync(dir, { recursive: true });
  return createHash("sha256").update(realpathSync(dir)).digest("hex").slice(0, 24);
};
/** A start, bound to its line. Membership in its measure is still required. */
export const newJobId = (dir: string): string => `${randomUUID()}.${lineIdentity(dir)}`;

/**
 * A job in the line. `arrived` is wall-clock milliseconds; `id` makes two
 * waiters of one process distinct. A waiter that `resumes` names the started
 * job it resumes after its disk wait (`resumeAfterDisk`); that job stays
 * paused, counting nothing, until the waiter's start.
 *
 * Such a waiter keeps the place of that job's start (`LinePlace`) in the
 * fields every reader of the line orders by, older ones included: `arrived`
 * and `id` are its start's. Its own `pid`, `boot` and `start` say whether it
 * still runs, as every reader judges it, so its start's pid travels in
 * `placed`, which only readers that know it order by: on an exact tie of
 * arrival an older reader orders it by the resuming process's pid.
 * `entered` is when it entered the line itself, where it keeps an earlier
 * arrival (a resume, admit.ts's OOM retry): its wait counts from there.
 */
export type Waiter = { id: string; rank: Priority; arrived: number; pid: number; boot: string; start: string; what: string; resumes?: string;
  placed?: { pid: number }; entered?: number;
  /**
   * A job evicted EVICTIONS_MAX times (eviction.ts) starts only when the room
   * left holds its own forecast peak (`peakBytes`; the start floor when never
   * measured), or at the start floor once no other agent's or full check's
   * job runs, and is not evicted again.
   */
  strict?: { peakBytes: number | null } };

/** A start's place in its line: its arrival, then the pid and id that order equal arrivals (`waiterOrder`). */
export type LinePlace = { arrived: number; pid: number; id: string };

/** The place `waiter` holds in its line: its own, or the one it keeps. */
export const placeOf = (waiter: Waiter): LinePlace => ({ arrived: waiter.arrived, pid: waiter.placed?.pid ?? waiter.pid, id: waiter.id });

/** When `waiter` entered the line: what its wait counts from. */
export const enteredAt = (waiter: Waiter): number => waiter.entered ?? waiter.arrived;

/**
 * One started job's growth still to come: what it is expected to take beyond
 * what it holds now, at its rank. A gate run's names its largest step's part
 * of it (`part`), and a nested run's which figure decided it (`decided`), so
 * a wait says what it waits behind (`describeGrowth`).
 */
export type AdmittedGrowth = { id: string; what: string; rank: Priority; bytes: number; borrowed?: StartedJob["borrowed"]; part?: GrowthPart; decided?: NestedDecision;
  /** What it holds now and the most it has held in this run, as its growth read them: the log keeps both, so a replay reads the charges a rule decides on. */
  chargeBytes?: number; mostBytes?: number;
  /** Its disk pause, while one holds its growth back: `bytes` is then zero and `heldBytes` what it would count. */
  diskPause?: HeldForDisk };

/** A paused job's disk wait as the line names it, and the growth it holds back. */
export type HeldForDisk = { what: string; since: string; heldBytes: number };

/** One step's part of a gate run's growth still to come. */
export type GrowthPart = { name: string; bytes: number };

/**
 * The landing peaks in a line's log, as the protection reads them: the whole
 * landings' and the legacy (unmarked) rows', each with its own estimate (its
 * p90, or its largest below LANDING_MIN_SAMPLES; zero with none). With
 * LANDING_MIN_SAMPLES whole peaks the whole estimate is the protection; with
 * fewer, the larger of the two estimates is, and the legacy rows join the
 * peaks that make an envelope eligible (`eligiblePeaks`).
 */
export type LandingPeaks = { whole: number; legacy: number; wholeBytes: number; legacyBytes: number };

/** The peaks a landing envelope needs at least LANDING_MIN_SAMPLES of: the whole landings', with the legacy rows while those are short. */
export const eligiblePeaks = (peaks: LandingPeaks) => peaks.whole >= LANDING_MIN_SAMPLES ? peaks.whole : peaks.whole + peaks.legacy;

/** What a decision reads of the machine. */
export type AdmissionObservation = {
  availableBytes: number;
  /** Memory PSI `full` avg10 of the whole machine, in percent. */
  memoryFullAvg10: number;
  /** What the landing's slice holds (RUN_PEAK_BASIS) while it holds any process; null while it holds none. */
  landingChargeBytes: number | null;
  landingP90Bytes: number;
  /** The two populations that p90 is taken from, and each one's estimate (`landingEnvelope`). */
  landingPeaks: LandingPeaks;
  /** The landing slice's memory.low: the landing p90 while a landing is checking, zero otherwise (rank-slices.ts). */
  landingProtectionBytes: number;
  /** Why the landing's slice could not be read, when it could not: it then counts as holding nothing, as no landing would. */
  landingUnread?: string;
  /** Every started job's growth still to come; other ranks account for landings through headroom. */
  growth: readonly AdmittedGrowth[];
};

export type StartDecision = {
  start: boolean;
  /** Why it waits; null when it starts. */
  reason: string | null;
  roomBytes: number; headroomBytes: number;
  /** The room this start needs: the start floor, or a strict start's own forecast (`Waiter.strict`). */
  floorBytes: number;
  /** The started jobs' growth still to come this decision counted, and the largest of them. */
  growthBytes: number; largestGrowth: AdmittedGrowth | null;
  /** Live waiters ahead of it, and the first of them. */
  ahead: number; head: Waiter | null;
  /** A landing start's forecast of the landing (`landingForecast`), which `growthBytes` counts; null for any other rank. */
  landing: LandingForecast | null;
};

/**
 * The landing's growth still to come, as a landing start counts it: the sum
 * of its started jobs' forecasts (a gate run's running steps, each at its own
 * measured peak), bounded by its measured envelope less what its slice holds.
 * The envelope is the landing's protection, the one figure every other rank
 * keeps for it (`landingHeadroom`). A sum of each step's largest peak is not
 * the joint peak of steps that never peak together; the envelope is that joint
 * peak, measured. Without enough landing peaks behind the protection, without
 * any protection, or once the slice holds more than the envelope (refuted, as `jobGrowth`
 * counts a job past its peak), the sum counts alone.
 */
export type LandingForecast = {
  /** The landing-rank started jobs' growth still to come, summed. */
  sumBytes: number;
  /** The envelope the sum is bounded by, or null when there is none, and why. */
  envelopeBytes: number | null; noEnvelope: string | null;
  /** Its two readings: the landing slice's memory.low and the line's log p90; the larger is the envelope, and `source` names it. */
  kernelBytes: number; logBytes: number; source: "kernel" | "log";
  /** What the landing's slice holds now. */
  chargeBytes: number;
  /** The growth counted: the sum, or the envelope less the charge where that is smaller. */
  countedBytes: number;
  /** Which figure decided `countedBytes`. */
  decided: "sum" | "envelope";
  /** The log's two populations behind its reading, and how many of them count toward the envelope's minimum. */
  peaks: LandingPeaks; eligiblePeaks: number;
};

const rankIndex = (rank: Priority) => PRIORITIES.indexOf(rank);

/** The line's order: rank, then arrival, then process and id, so every reader agrees. */
export function waiterOrder(a: Waiter, b: Waiter): number {
  const p = placeOf(a), q = placeOf(b);
  return rankIndex(a.rank) - rankIndex(b.rank) || p.arrived - q.arrived || p.pid - q.pid || (p.id < q.id ? -1 : p.id > q.id ? 1 : 0) || a.pid - b.pid;
}

/**
 * What a running or waiting landing is still expected to take: its protection
 * less what its slice holds. The protection is the larger of the kernel's
 * (memory.low, raised while a landing is checking) and the line's own p90
 * while the line sees a landing; one figure read twice, never summed.
 */
export function landingHeadroom(observation: AdmissionObservation, waiters: readonly Waiter[]): number {
  const seen = observation.landingChargeBytes !== null || waiters.some(waiter => waiter.rank === "landing");
  const protection = Math.max(observation.landingProtectionBytes, seen ? observation.landingP90Bytes : 0);
  return Math.max(0, protection - (observation.landingChargeBytes ?? 0));
}

/** A size as people read one: 8.0 GiB, 512.0 MiB. */
export const gib = (bytes: number) => bytes >= 2 ** 30 || bytes <= -(2 ** 30) ? `${(bytes / 2 ** 30).toFixed(1)} GiB` : `${(bytes / 2 ** 20).toFixed(1)} MiB`;

const SIZE_UNITS: Readonly<Record<string, number>> = { "": 1, k: 2 ** 10, m: 2 ** 20, g: 2 ** 30, t: 2 ** 40 };

/** A size as people write one: a count of bytes, or 512M, 8G, 1.5GiB. The units are binary. */
export function parseBytes(text: string): number {
  const match = /^(\d+(?:\.\d+)?)(?:([kmgt])(?:i?b)?|b)?$/i.exec(text.trim());
  const bytes = match ? Math.round(Number(match[1]) * SIZE_UNITS[(match[2] ?? "").toLowerCase()]!) : NaN;
  if (!Number.isSafeInteger(bytes) || bytes <= 0) throw new RangeError(`not a size: ${JSON.stringify(text)} (say 8G, 512M or 1048576)`);
  return bytes;
}

/**
 * The started jobs' growth a start at `rank` counts: theirs at its rank or
 * higher, with the largest first. A landing start counts live landing jobs,
 * whose sum its envelope bounds (`landingForecast`).
 * Other ranks account for landings through headroom.
 */
export function countedGrowth(rank: Priority, growth: readonly AdmittedGrowth[]): AdmittedGrowth[] {
  return growth.filter(job => job.bytes > 0 && rankIndex(job.rank) <= rankIndex(rank) && (job.rank !== "landing" || rank === "landing"))
    .sort((a, b) => b.bytes - a.bytes || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
}

/** The landing's growth still to come as a landing start counts it (see `LandingForecast`). */
export function landingForecast(observation: AdmissionObservation): LandingForecast {
  const sumBytes = countedGrowth("landing", observation.growth).filter(job => job.rank === "landing").reduce((sum, job) => sum + job.bytes, 0);
  const chargeBytes = observation.landingChargeBytes ?? 0, peaks = observation.landingPeaks, eligible = eligiblePeaks(peaks);
  // A landing start is a landing the line sees: the log's p90 counts beside the kernel's.
  const kernelBytes = observation.landingProtectionBytes, logBytes = observation.landingP90Bytes;
  const envelope = Math.max(kernelBytes, logBytes), source = kernelBytes > logBytes ? "kernel" as const : "log" as const;
  const readings = { kernelBytes, logBytes, source, peaks, eligiblePeaks: eligible };
  const noEnvelope = eligible < LANDING_MIN_SAMPLES
    ? `${eligible} landing peak${eligible === 1 ? "" : "s"} in the log (${peaks.whole} whole, ${peaks.legacy} legacy), fewer than the ${LANDING_MIN_SAMPLES} an envelope needs`
    : envelope <= 0 ? "no landing protection"
    : chargeBytes > envelope ? `the landing holds ${gib(chargeBytes)}, past its ${gib(envelope)} envelope`
    : null;
  if (noEnvelope !== null) return { sumBytes, envelopeBytes: null, noEnvelope, chargeBytes, countedBytes: sumBytes, decided: "sum", ...readings };
  const remaining = Math.max(0, envelope - chargeBytes);
  return { sumBytes, envelopeBytes: envelope, noEnvelope: null, chargeBytes, countedBytes: Math.min(sumBytes, remaining),
    decided: remaining < sumBytes ? "envelope" : "sum", ...readings };
}

/** Which of the log's estimates its reading is, of how many peaks, and the other population's where it has one. */
function describeLogEstimate(peaks: LandingPeaks): string {
  const of = (count: number, kind: string) => `${count < LANDING_MIN_SAMPLES ? "largest" : "p90"} of ${count} ${kind} peak${count === 1 ? "" : "s"}`;
  const whole = of(peaks.whole, "whole-landing");
  if (peaks.whole >= LANDING_MIN_SAMPLES || peaks.legacy === 0) return whole;
  const legacy = of(peaks.legacy, "legacy");
  // An empty population has no estimate: its zero is no reading to set beside the other.
  if (peaks.whole === 0) return `${legacy}; ${peaks.legacy} peaks in all make it eligible`;
  const [chosen, other, otherBytes] = peaks.wholeBytes >= peaks.legacyBytes ? [whole, legacy, peaks.legacyBytes] : [legacy, whole, peaks.wholeBytes];
  return `${chosen}, above the ${other} at ${gib(otherBytes)}; ${peaks.whole + peaks.legacy} peaks in all make it eligible`;
}

/** A landing envelope as people read it: its size, which reading it is, and the other reading where it differs. */
function describeEnvelope(forecast: LandingForecast): string {
  if (forecast.envelopeBytes === null) return `no envelope (${forecast.noEnvelope})`;
  const log = `the log's ${describeLogEstimate(forecast.peaks)}`;
  const which = forecast.kernelBytes === forecast.logBytes ? `${log} and the landing slice's memory.low`
    : forecast.source === "kernel" ? `the landing slice's memory.low; ${log} is ${gib(forecast.logBytes)}`
    : `${log}${forecast.kernelBytes > 0 ? `; the landing slice's memory.low is ${gib(forecast.kernelBytes)}` : ""}`;
  return `its envelope ${gib(forecast.envelopeBytes)} (${which}) less the ${gib(forecast.chargeBytes)} it holds`;
}

/** A landing forecast as people read it. */
export function describeLandingForecast(forecast: LandingForecast): string {
  return forecast.decided === "envelope"
    ? `${gib(forecast.countedBytes)} to come by ${describeEnvelope(forecast)}, below the ${gib(forecast.sumBytes)} its started jobs' forecasts sum to`
    : `${gib(forecast.countedBytes)} to come by the sum of its started jobs' forecasts; ${describeEnvelope(forecast)}`;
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
  // A landing start counts only landing jobs, whose sum its envelope bounds.
  const landing = self.rank === "landing" ? landingForecast(observation) : null;
  const growthBytes = landing?.countedBytes ?? counted.reduce((sum, job) => sum + job.bytes, 0), largestGrowth = counted[0] ?? null;
  const roomBytes = observation.availableBytes - headroomBytes - growthBytes;
  // A strict start needs room for its own forecast, unless no other agent's or full check's job runs:
  // then the room it sees is all this machine will offer, and waiting longer would hold its rank forever.
  const alone = !observation.growth.some(job => job.id !== self.id && (job.rank === "agent" || job.rank === "full-check"));
  const floorBytes = Math.max(START_FLOOR_BYTES, self.strict && !alone ? self.strict.peakBytes ?? 0 : 0);
  const head = before[0] ?? null;
  const common = { roomBytes, headroomBytes, floorBytes, growthBytes, largestGrowth, ahead: before.length, head, landing };
  if (head !== null) return { start: false, reason: `${before.length} ahead of it, first ${head.what} (${head.rank})`, ...common };
  if (roomBytes < floorBytes) {
    const jobs = `${counted.length} started job${counted.length === 1 ? "" : "s"}`;
    const growing = largestGrowth === null ? ""
      : landing?.decided === "envelope" ? `, ${gib(growthBytes)} still to come for the landing by ${describeEnvelope(landing)}, below the ${gib(landing.sumBytes)} its ${jobs} forecast, most for ${describeGrowth(largestGrowth)}`
      : `, ${gib(growthBytes)} still to come for ${jobs}, most for ${describeGrowth(largestGrowth)}${landing === null ? "" : landing.envelopeBytes === null ? `; no landing envelope (${landing.noEnvelope})` : `; within the landing's ${describeEnvelope(landing).replace(/^its /, "")}`}`;
    return { start: false, reason: `${gib(roomBytes)} of room (${gib(observation.availableBytes)} available${headroomBytes ? `, ${gib(headroomBytes)} kept for the landing` : ""}${growing}) is below ${floorBytes > START_FLOOR_BYTES ? `its own ${gib(floorBytes)} forecast, which a start after its evictions needs` : `the ${gib(START_FLOOR_BYTES)} start floor`}`, ...common };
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
// Processes.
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

/** `root` and every live process under it, by the parent each one names now. */
export function processTree(root: number): Set<number> {
  const children = new Map<number, number[]>();
  for (const [pid, stat] of readProcessStats(readdirSync("/proc").filter(name => /^\d+$/.test(name)).map(Number))) {
    if (!stat.live) continue;
    const siblings = children.get(stat.parent);
    if (siblings) siblings.push(pid); else children.set(stat.parent, [pid]);
  }
  const tree = new Set<number>();
  for (let next = [root], pid = next.pop(); pid !== undefined; pid = next.pop()) {
    if (tree.has(pid)) continue;
    tree.add(pid);
    next.push(...(children.get(pid) ?? []));
  }
  return tree;
}

// ---------------------------------------------------------------------------
// The line's files.
// ---------------------------------------------------------------------------

/** A waiter's process, by the boot it runs in, its pid and its start time. */
export type WaiterProcess = Pick<Waiter, "pid" | "boot" | "start">;

const waiterFile = (waiter: Waiter) => `${rankIndex(waiter.rank)}-${String(waiter.arrived).padStart(15, "0")}-${waiter.pid}-${waiter.id}.json`;

function validWaiter(value: unknown): value is Waiter {
  const w = value as Waiter;
  return typeof w === "object" && w !== null && typeof w.id === "string" && (PRIORITIES as readonly string[]).includes(w.rank)
    && Number.isSafeInteger(w.arrived) && Number.isSafeInteger(w.pid) && w.pid > 0 && typeof w.boot === "string" && typeof w.start === "string" && typeof w.what === "string"
    && (w.resumes === undefined || typeof w.resumes === "string") && (w.placed === undefined || validPlace({ arrived: w.arrived, id: w.id, pid: w.placed.pid }))
    && (w.entered === undefined || Number.isSafeInteger(w.entered))
    && (w.strict === undefined || (typeof w.strict === "object" && w.strict !== null && (w.strict.peakBytes === null || Number.isSafeInteger(w.strict.peakBytes))));
}

const validPlace = (place: unknown): place is LinePlace => {
  const p = place as LinePlace;
  return typeof p === "object" && p !== null && Number.isSafeInteger(p.arrived) && Number.isSafeInteger(p.pid) && p.pid > 0 && typeof p.id === "string";
};

/** Writes `value` whole into `dir/name`, renamed into place. */
function writeWhole(dir: string, name: string, value: unknown): string {
  const path = join(dir, name), temporary = join(dir, `.tmp-${name}`);
  mkdirSync(dir, { recursive: true });
  writeFileSync(temporary, JSON.stringify(value) + "\n");
  renameSync(temporary, path);
  return path;
}

/** Joins the line in `dir`; returns the file to leave it by. */
export function enterLine(dir: string, waiter: Waiter): string {
  return writeWhole(join(dir, WAITERS_DIR), waiterFile(waiter), waiter);
}

export function leaveLine(path: string): void {
  rmSync(path, { force: true });
}

/** The JSON files of `dir/sub`, each parsed, skipping a foreign or torn one (writers rename whole files into place). */
function readEntries(dir: string, sub: string): { path: string; value: unknown }[] {
  const folder = join(dir, sub);
  let names: string[];
  try { names = readdirSync(folder); }
  catch (error) { if ((error as NodeJS.ErrnoException).code === "ENOENT") return []; throw error; }
  const entries: { path: string; value: unknown }[] = [];
  for (const name of names) {
    if (!name.endsWith(".json") || name.startsWith(".tmp-")) continue;
    const path = join(folder, name);
    try { entries.push({ path, value: JSON.parse(readFileSync(path, "utf8")) }); }
    catch { /* gone since the listing, or not ours */ }
  }
  return entries;
}

/**
 * The live waiters in `dir`'s line. A waiter whose process has gone is
 * dropped, its file removed.
 */
export function readLine(dir: string, isAlive: (waiter: WaiterProcess) => boolean): Waiter[] {
  const waiters: Waiter[] = [];
  for (const { path, value } of readEntries(dir, WAITERS_DIR)) {
    if (!validWaiter(value)) continue;
    if (isAlive(value)) waiters.push(value);
    else rmSync(path, { force: true });
  }
  return waiters.sort(waiterOrder);
}

// ---------------------------------------------------------------------------
// The register of started jobs.
// ---------------------------------------------------------------------------

/** What measures a started job: the cgroup it alone runs in, or its owner's process tree. */
export type JobMeasure = { cgroup: string } | { tree: number };

export const STARTED_VERSION = 1;
export type StartedJob = {
  version: typeof STARTED_VERSION; id: string; rank: Priority; what: string;
  /** Its name in the scheduling history, where its peak goes; null for a gate run, whose steps have their own. */
  key: string | null;
  owner: ProcessIdentity; measure: JobMeasure;
  /** A bound slice can still hold work while its supervisor exits. */
  drain?: true;
  /** The most its key last held, on RUN_PEAK_BASIS; null when never measured. */
  peakBytes: number | null;
  /** The growth its holder publishes (a gate run's, from its running steps), in place of peak less charge. */
  toCome: number | null;
  /**
   * A gate run's: what the step whose start waits in its line now is forecast
   * to hold, zero while none waits, null while that step was never measured;
   * absent from a runner that predates it. No decision in the run's own line
   * counts it (the waiting step is the one deciding); a controller counting
   * the run in another line does (`nestedRunForecast`).
   */
  waiting?: number | null;
  /**
   * A gate run's: its growth still to come by step, each running step's (and
   * the one its start commits) that is above zero, summing to at most
   * `toCome`; absent from a runner that predates it. Only what a wait says
   * reads it (`describeGrowth`); no decision counts it.
   */
  parts?: Readonly<Record<string, number>>;
  /** A nested run's (a full-check run's controller entry): which figure decided its `toCome` (`nestedRunForecast`). */
  decided?: NestedDecision;
  since: string;
  /**
   * Its start's place in the line (`LinePlace`), as its commit says it
   * (`admitLive`); absent from a holder that predates it or registers without
   * waiting, whose `since`, stamped before it joins, and its owner and id
   * stand for it. A resume after a disk wait keeps this place
   * (`resumeAfterDisk`).
   */
  place?: LinePlace;
  /**
   * The most it has held so far, as its own sampler publishes it beside the
   * entry (`writeSampledPeak`, under this start's id), merged in when read and
   * never written in the entry. `admit.ts --status` shows it, and a decision
   * counts it once it passes the key's peak (`jobGrowth`).
   */
  sampledPeak?: number;
  /**
   * The keys (a job's key, a gate run's running steps) whose peak came from
   * another tree's history, by the histories it came from
   * (step-scheduling.ts's `admissionPeaks`); absent when every peak is its own.
   */
  borrowed?: Readonly<Record<string, readonly string[]>>;
  /**
   * An admit.ts job the eviction watch may stop (eviction.ts): the systemd
   * scope its command's run is in, which the watch kills by name, and how
   * many times this job was evicted before. Only admit.ts writes it
   * (`evictableEntry`).
   */
  evictable?: { scope: string; evictions: number };
};

const startedFile = (id: string) => `${id}.json`;
const START_ID = /^[\w-]+(?:\.[a-f0-9]{24})?$/;
/** Beside a started entry, the most its sampler has seen: written by the sampler's thread, which its holder may be blocked behind. */
const sampledFile = (id: string) => `${id}.peak`;

/** Why `value` is no started entry, by its first wrong field; null for a valid one. */
export function startedProblem(value: unknown): string | null {
  const job = value as StartedJob;
  if (typeof job !== "object" || job === null) return "not an object";
  if (job.version !== STARTED_VERSION) return `version ${JSON.stringify(job.version)} is not ${STARTED_VERSION}`;
  if (typeof job.id !== "string" || !START_ID.test(job.id) || typeof job.what !== "string") return "invalid id or missing what";
  if (!(PRIORITIES as readonly string[]).includes(job.rank) || typeof job.since !== "string") return "no rank or since";
  if (job.key !== null && typeof job.key !== "string") return "a key that is neither null nor a string";
  const owner = job.owner, measure = job.measure as Record<string, unknown>;
  if (typeof owner !== "object" || owner === null || !Number.isSafeInteger(owner.pid) || typeof owner.boot !== "string" || typeof owner.start !== "string") return "no owner";
  if (typeof measure !== "object" || measure === null || !(typeof measure.cgroup === "string" || Number.isSafeInteger(measure.tree))) return "no measure";
  if (job.drain !== undefined && (job.drain !== true || typeof measure.cgroup !== "string")) return "invalid drain boundary";
  const bytes = (n: unknown) => n === null || (Number.isSafeInteger(n) && (n as number) >= 0);
  const borrowed = job.borrowed as unknown;
  const sources = borrowed === undefined || (typeof borrowed === "object" && borrowed !== null && !Array.isArray(borrowed)
    && Object.values(borrowed).every(files => Array.isArray(files) && files.every(file => typeof file === "string")));
  for (const field of ["peakBytes", "toCome"] as const) if (!bytes(job[field])) return `${field}: ${JSON.stringify(job[field])} is not a byte count`;
  if (job.place !== undefined && !validPlace(job.place)) return `place: ${JSON.stringify(job.place)} is not an arrival, pid and id`;
  if (job.sampledPeak !== undefined && !bytes(job.sampledPeak)) return `sampledPeak: ${JSON.stringify(job.sampledPeak)} is not a byte count`;
  if (job.waiting !== undefined && !bytes(job.waiting)) return `waiting: ${JSON.stringify(job.waiting)} is not a byte count`;
  const parts = partsProblem(job.parts, job.toCome);
  if (parts !== null) return `parts: ${parts}`;
  if (job.decided !== undefined && !(NESTED_DECISIONS as readonly unknown[]).includes(job.decided)) return `decided: ${JSON.stringify(job.decided)} is none of ${NESTED_DECISIONS.join(", ")}`;
  if (job.decided !== undefined && (job.decided === "key") !== (job.toCome === null)) return `decided: ${job.decided} with toCome ${JSON.stringify(job.toCome)}`;
  if (job.evictable !== undefined && !(typeof job.evictable === "object" && job.evictable !== null && /^nts-job-[\w-]+\.scope$/.test(job.evictable.scope)
    && Number.isSafeInteger(job.evictable.evictions) && job.evictable.evictions >= 0 && "cgroup" in job.measure)) return `evictable: ${JSON.stringify(job.evictable)} names no job scope and eviction count`;
  return sources ? null : "borrowed names no histories";
}

/** A gate step's name, as `all.sh --list` gives it. */
export const STEP_NAME = /^[a-z0-9]+(?:-[a-z0-9]+)*$/;

/** Why `parts` are no gate run's growth by step within `toCome`; null when absent or valid. */
function partsProblem(parts: unknown, toCome: number | null): string | null {
  if (parts === undefined) return null;
  if (typeof parts !== "object" || parts === null || Array.isArray(parts)) return "not an object";
  let sum = 0;
  for (const [name, bytes] of Object.entries(parts)) {
    if (!STEP_NAME.test(name)) return `${JSON.stringify(name)} is not a step name`;
    if (!Number.isSafeInteger(bytes) || (bytes as number) < 0) return `${name}: ${JSON.stringify(bytes)} is not a byte count`;
    sum += bytes as number;
  }
  if (toCome === null || sum > toCome) return `they sum to ${sum}, above the entry's toCome ${JSON.stringify(toCome)}`;
  return null;
}

/** The largest part above zero of a gate run's growth by step (ties by name), or undefined. */
export function largestPart(parts: StartedJob["parts"]): GrowthPart | undefined {
  let largest: GrowthPart | undefined;
  for (const [name, bytes] of Object.entries(parts ?? {})) {
    if (bytes > 0 && (largest === undefined || bytes > largest.bytes || (bytes === largest.bytes && name < largest.name))) largest = { name, bytes };
  }
  return largest;
}

/**
 * A started job's growth as a wait names it: its size, and for a gate run
 * its largest step's part, or for a nested run bounded by its envelope that
 * the figure is its key's peak less what it holds.
 */
export function describeGrowth(job: Pick<AdmittedGrowth, "what" | "bytes" | "part" | "decided">): string {
  return `${job.what} (${gib(job.bytes)}${growthDetail(job)})`;
}

/** What `describeGrowth` adds to a job's size: its largest step, or what its envelope is; empty for any other job. */
export function growthDetail(job: Pick<AdmittedGrowth, "part" | "decided">): string {
  return job.part ? `; its largest step: ${job.part.name}, ${gib(job.part.bytes)}`
    : job.decided === "envelope" ? ": its key's peak less what it holds" : "";
}

const validStarted = (value: unknown): value is StartedJob => startedProblem(value) === null;

/** Started jobs stay visible while the owner runs or its bound slice drains. */
export function readStarted(dir: string, isAlive: (owner: ProcessIdentity) => boolean = alive): StartedJob[] {
  const jobs: StartedJob[] = [];
  for (const { value } of readEntries(dir, STARTED_DIR)) {
    if (!validStarted(value)) continue;
    if (!isAlive(value.owner) && !(value.drain && "cgroup" in value.measure && scopeMayHold(value.measure.cgroup))) {
      leaveStarted(dir, value.id);
      continue;
    }
    const sampled = readSampledPeak(dir, value.id);
    jobs.push(sampled === undefined ? value : { ...value, sampledPeak: sampled });
  }
  sweepSampledPeaks(dir);
  return jobs.sort((a, b) => a.since.localeCompare(b.since) || a.id.localeCompare(b.id));
}

const beneath = (group: string, ancestor: string) => group === ancestor || group.startsWith(ancestor === "/" ? "/" : `${ancestor}/`);

function measuresProcess(measure: JobMeasure, pid: number): boolean {
  if ("tree" in measure) {
    for (let current = pid; current > 0;) {
      if (current === measure.tree) return true;
      const stat = readProcessStat(current);
      if (!stat?.live || stat.parent === current) return false;
      current = stat.parent;
    }
    return false;
  }
  const group = processCgroup(pid);
  return group !== null && beneath(group, measure.cgroup);
}

function readStart(dir: string, id: string): StartedJob | undefined {
  try {
    const raw: unknown = JSON.parse(readFileSync(join(dir, STARTED_DIR, startedFile(id)), "utf8"));
    if (validStarted(raw) && raw.id === id) {
      const sampledPeak = readSampledPeak(dir, id);
      return sampledPeak === undefined ? raw : { ...raw, sampledPeak };
    }
  } catch (error) {
    if (!(error instanceof SyntaxError) && (error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
  }
  return undefined;
}

/** A rejected handoff confers no admission. The caller reports it and uses its own line. */
export function parentClaim(dir: string, id: string | undefined, pid = process.pid):
  { job: StartedJob; reason?: never } | { job?: never; reason: string } {
  const reason = (why: string) => ({ reason: `${JOB_ENV} ${id ?? "(unset)"}: ${why}` });
  if (!id) return reason("missing parent identity");
  if (!START_ID.test(id)) return reason("malformed parent identity");
  const tag = id.split(".")[1];
  if (tag !== undefined && tag !== lineIdentity(dir)) return reason("foreign line");
  const job = readStart(dir, id);
  if (!job) return reason("stale or unknown start in this line");
  if (!alive(job.owner)) return reason("dead parent");
  if (!measuresProcess(job.measure, pid)) return reason("parent measure is not an ancestor of this process");
  return { job };
}

/** A handoff is live only while its started job still measures this process. */
export function startedJobCoversProcess(dir: string, id: string, pid: number): boolean {
  return parentClaim(dir, id, pid).job !== undefined;
}

/** The line's live waiters and started jobs in `dir`, as a reader sees them now. */
export function lineView(dir: string): { waiting: Waiter[]; started: StartedJob[] } {
  return { waiting: readLine(dir, alive), started: readStarted(dir) };
}

/** Writes a started job's entry; only its holder ever does. */
export function writeStarted(dir: string, job: StartedJob): void {
  writeWhole(join(dir, STARTED_DIR), startedFile(job.id), job);
}

/**
 * Writes a gate run's sampled entry `job` (`gateRunEntry`) over the one it
 * last `published`, when that changes what the line reads, and returns what
 * it wrote (null when nothing). Samples batch small changes of its growth;
 * a drained step's growth leaves the register immediately. A change of its
 * largest step within a batch is written at once with the published figure
 * kept, its parts the sampled split of that figure (`apportion`): the wait
 * names the step that holds it now, and no decision counts a figure the
 * batching would not have published. The step it names is compared as it
 * would be written, so a sample that names the published step writes nothing.
 */
export function publishRunGrowth(dir: string, job: StartedJob, published: Pick<StartedJob, "toCome" | "parts">, drained: boolean): StartedJob | null {
  const toCome = job.toCome ?? 0, previous = published.toCome ?? 0;
  if (toCome !== previous && (drained || Math.abs(toCome - previous) >= 64 * 2 ** 20)) { writeStarted(dir, job); return job; }
  const parts = apportion(job.parts ?? {}, previous);
  if (largestPart(parts)?.name === largestPart(published.parts)?.name) return null;
  const { parts: _parts, ...rest } = job;
  const held: StartedJob = { ...rest, toCome: published.toCome, ...(Object.keys(parts).length ? { parts } : {}) };
  writeStarted(dir, held);
  return held;
}

/**
 * `parts` as a split of `total` that keeps their largest (`largestPart`):
 * unchanged when they sum to no more; else each scaled down in proportion
 * and rounded down, with what rounding left given to the largest, so they
 * sum to `total` and the largest stays the largest. Rounding leaves at
 * least a byte whenever it would tie the largest with a smaller part. A part
 * scaled to nothing is dropped.
 */
export function apportion(parts: Readonly<Record<string, number>>, total: number): Record<string, number> {
  const sum = Object.values(parts).reduce((all, bytes) => all + bytes, 0), largest = largestPart(parts);
  if (sum <= total || largest === undefined) return { ...parts };
  const split: Record<string, number> = {};
  let left = total;
  for (const [name, bytes] of Object.entries(parts)) {
    const share = Number(BigInt(bytes) * BigInt(total) / BigInt(sum));
    split[name] = share;
    left -= share;
  }
  split[largest.name]! += left;
  for (const [name, bytes] of Object.entries(split)) if (bytes === 0) delete split[name];
  return split;
}

/** Removes started job `id` from `dir`'s register. */
export function leaveStarted(dir: string, id: string): void {
  rmSync(join(dir, STARTED_DIR, startedFile(id)), { force: true });
  rmSync(join(dir, STARTED_DIR, sampledFile(id)), { force: true });
  if (START_ID.test(id)) {
    rmSync(nestedDirectory(dir, id), { force: true, recursive: true });
    rmSync(pauseDirectory(dir, id), { force: true, recursive: true });
  }
}

/**
 * Says beside started job `id`'s entry the most it has held so far. Only its
 * sampler writes it; a write that lands after the job left (the sampler is
 * stopped as the job ends) leaves a file no entry names, which readers skip.
 */
export function writeSampledPeak(dir: string, id: string, bytes: number): void {
  writeWhole(join(dir, STARTED_DIR), sampledFile(id), bytes);
}

/** Removes what a sampler wrote after its job left: a sidecar whose entry is gone now. */
function sweepSampledPeaks(dir: string): void {
  const folder = join(dir, STARTED_DIR);
  let names: string[];
  try { names = readdirSync(folder); } catch { return; }
  for (const name of names) {
    if (!name.endsWith(".peak") || name.startsWith(".tmp-")) continue;
    if (!existsSync(join(folder, startedFile(name.slice(0, -".peak".length))))) rmSync(join(folder, name), { force: true });
  }
}

function readSampledPeak(dir: string, id: string): number | undefined {
  try {
    const value: unknown = JSON.parse(readFileSync(join(dir, STARTED_DIR, sampledFile(id)), "utf8"));
    return Number.isSafeInteger(value) && (value as number) >= 0 ? value as number : undefined;
  } catch { return undefined; }
}

/**
 * What a started job holds now, on the scheduling history's basis: its
 * cgroup's charge without the page cache the kernel gives back first (the
 * basis a step's peak is measured on), or the anonymous and shared memory its
 * owner's process tree maps. A cgroup that cannot be read throws; its callers
 * decide what that counts as.
 */
export function jobCharge(measure: JobMeasure, host: Pick<HostObservations, "cgroupCharge" | "processCharge">): number {
  if ("cgroup" in measure) return host.cgroupCharge(measure.cgroup);
  let sum = 0;
  for (const pid of processTree(measure.tree)) {
    try { sum += host.processCharge(pid); } catch { /* gone since the listing */ }
  }
  return sum;
}

/**
 * One started job's growth still to come, with what it holds now and how
 * long it has run. A job whose most held (its sampler's figure, or its
 * charge) passed its key's peak has refuted that peak: it counts as never
 * measured, and never less than what it has already shown it holds. Below
 * its key's peak, a job that has run OWN_RUN_AGE_MS counts at most the most
 * it has held, plus OWN_RUN_MARGIN of that, less its charge: a key's peak is
 * the largest of its runs, and a long run that has stayed far below it is
 * evidence of its own (bench-session counted 5.9 GiB to come on 12-29 after
 * holding 1.4 GiB at most in 3.5 hours). A gate run publishes its own figure.
 */
export function jobGrowth(job: Pick<StartedJob, "peakBytes" | "toCome" | "sampledPeak">, charge: number, ageMs = 0): number {
  if (job.toCome !== null) return job.toCome;
  const held = Math.max(charge, job.sampledPeak ?? 0);
  if (job.peakBytes !== null && held <= job.peakBytes) {
    const byKey = Math.max(0, job.peakBytes - charge);
    return ageMs < OWN_RUN_AGE_MS ? byKey : Math.min(byKey, Math.max(0, Math.ceil((1 + OWN_RUN_MARGIN) * held) - charge));
  }
  return Math.max(held - charge, Math.ceil(UNMEASURED_GROWTH * charge));
}

/** How long a started job has run at `now` (wall milliseconds), from its registration. */
export const jobAge = (job: Pick<StartedJob, "since">, now: number) => Math.max(0, now - Date.parse(job.since));

const nestedDirectory = (dir: string, parent: string) => join(dir, STARTED_DIR, `${parent}.children`);
/**
 * A nested claim: a run's published growth (`toCome`), or a measure and its
 * forecast peak: a job's, with its key, or a gate step's, whose peak is a
 * step's and names no job key. A job of its parent's key is the parent's own
 * work (`sameJob`): its record keeps its key and measure and claims nothing.
 */
type NestedNeed = { what: string; key?: string; toCome: number; measure?: JobMeasure } | { what: string; key?: string; measure: JobMeasure; peakBytes: number | null };
type NestedChild = NestedNeed & { version: 1; owner: ProcessIdentity };
const nestedBytes = (value: unknown): value is number => Number.isSafeInteger(value) && (value as number) >= 0;

function isNestedChild(value: unknown): value is NestedChild {
  const child = value as NestedChild;
  return Boolean(child && child.version === 1 && typeof child.what === "string" && (child.key === undefined || typeof child.key === "string") &&
    child.owner && Number.isSafeInteger(child.owner.pid) && typeof child.owner.start === "string" && typeof child.owner.boot === "string" &&
    (child.measure === undefined || child.measure && typeof child.measure === "object" &&
      ("cgroup" in child.measure ? typeof child.measure.cgroup === "string" : Number.isSafeInteger(child.measure.tree))) &&
    ("toCome" in child ? nestedBytes(child.toCome) : child.measure && (child.peakBytes === null || nestedBytes(child.peakBytes))));
}

function nestedChildren(dir: string, job: StartedJob, prune = false): NestedChild[] {
  const orphaned = job.drain && !alive(job.owner);
  return readEntries(dir, join(STARTED_DIR, `${job.id}.children`)).flatMap(({ path, value }) => {
    if (!isNestedChild(value)) return [];
    if (alive(value.owner) || orphaned || (value.measure && "cgroup" in value.measure && scopeMayHold(value.measure.cgroup))) return [value];
    if (prune && alive(job.owner)) rmSync(path, { force: true });
    return [];
  });
}

function measuredCharge(measure: JobMeasure, host: Pick<HostObservations, "cgroupCharge" | "processCharge">): number {
  try { return jobCharge(measure, host); } catch { return 0; }
}

function containsMeasure(outer: JobMeasure, inner: JobMeasure): boolean {
  if ("tree" in inner) return measuresProcess(outer, inner.tree);
  return "cgroup" in outer && beneath(inner.cgroup, outer.cgroup);
}

/** Identical meters describe the same work. Disjoint meters add their
 * remaining growth at the closest containing meter, or at the root. */
function nestedRemaining(children: readonly NestedChild[], host: Pick<HostObservations, "cgroupCharge" | "processCharge">): number {
  type Meter = { measure: JobMeasure; charge?: number; own: number; children: Meter[] };
  const meters = new Map<string, Meter>();
  let separate = 0;
  for (const child of children) {
    const measure = child.measure;
    if (!measure) {
      if ("toCome" in child) separate += child.toCome;
      continue;
    }
    const key = "cgroup" in measure ? measure.cgroup : String(measure.tree);
    let meter = meters.get(key);
    if (!meter) {
      meter = { measure, own: 0, children: [] };
      meters.set(key, meter);
    }
    const remaining = "toCome" in child ? child.toCome :
      jobGrowth({ peakBytes: child.peakBytes, toCome: null }, meter.charge ??= measuredCharge(measure, host));
    meter.own = Math.max(meter.own, remaining);
  }
  const roots: Meter[] = [];
  for (const meter of meters.values()) {
    let parent: Meter | undefined;
    for (const candidate of meters.values()) {
      if (candidate === meter || !containsMeasure(candidate.measure, meter.measure)) continue;
      if (parent === undefined || containsMeasure(parent.measure, candidate.measure)) parent = candidate;
    }
    (parent?.children ?? roots).push(meter);
  }
  const total = (siblings: readonly Meter[]): number =>
    siblings.reduce((sum, meter) => sum + Math.max(meter.own, total(meter.children)), 0);
  return separate + total(roots);
}

/** Children spend a single pool of unused growth. Only the excess is new growth. */
export function effectiveJobGrowth(dir: string, job: StartedJob, host: Pick<HostObservations, "cgroupCharge" | "processCharge" | "wallNow">,
  charge: number): { bytes: number; excess: number } {
  const own = jobGrowth(job, charge, jobAge(job, host.wallNow()));
  const children = nestedRemaining(nestedChildren(dir, job), host);
  return { bytes: Math.max(own, children), excess: Math.max(0, children - own) };
}

const nestedMissFile = "forecast.peak";
/**
 * Highest demand the nested claims exposed beyond this start's forecast: the
 * high-water mark of its `nested-forecast-miss` log records, so each new high
 * is logged once. It is a forecast, never a measured peak: only what a job's
 * sampler measured joins its key's history.
 */
function nestedForecastPeak(dir: string, id: string): number {
  try {
    const bytes = Number(readFileSync(join(nestedDirectory(dir, id), nestedMissFile), "utf8"));
    return nestedBytes(bytes) ? bytes : 0;
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
    return 0;
  }
}

export class ParentClaimError extends Error {}

/**
 * A second concurrent job of a started job's own key inside it. A key's
 * recorded peak describes one job of that key, so one job of the parent's key
 * inside it is the parent's own work (an oracle entry executing itself again,
 * a sequential wrapper's one case at a time, or such a job's own re-entry
 * inside it), and claims nothing beyond the parent's forecast. Two beside each
 * other make the parent a sum of jobs of its key: its whole peak would become
 * each one's forecast, and their summed forecasts its growth. On 12-25 a corpus
 * HIR comparison wrapped in `admit.ts --key hir-compare` forecast 82.9 GiB
 * per project this way. It is refused, never waited out in its own line.
 */
export class SameKeyNesting extends Error {
  constructor(what: string, key: string, parent: Pick<StartedJob, "id" | "what">, sibling: string) {
    super(`${what}: --key ${key} would be a second concurrent job of key ${key} inside started job ${parent.id} (${parent.what}), beside ${sibling}; `
      + "a key's peak describes one job of it: give the outer job a key of its own");
    this.name = "SameKeyNesting";
  }
}

/**
 * Refuses a claim of the parent's own key (`key`, measured by `measure`) that
 * would be a second concurrent job of that key (`SameKeyNesting`). It is
 * decided among the outermost live children of that key, those inside no
 * other one's measure: a claim inside or around one of them is that job going
 * deeper (a re-entry inside a re-entry); one beside it is a sibling.
 */
function sameJob(job: StartedJob, children: readonly NestedChild[], need: { what: string; key: string; measure: JobMeasure }): void {
  const sameKey = children.filter((child): child is NestedChild & { measure: JobMeasure } => child.key === need.key && child.measure !== undefined);
  const outermost = sameKey.filter(child => !sameKey.some(other => other !== child && containsMeasure(other.measure, child.measure)
    && !containsMeasure(child.measure, other.measure)));
  for (const child of outermost) {
    if (containsMeasure(child.measure, need.measure) || containsMeasure(need.measure, child.measure)) continue;
    throw new SameKeyNesting(need.what, need.key, job, child.what);
  }
}
type NestedGrowthClaim = {
  release(): Promise<void>;
};

async function changeNested<T>(dir: string, change: () => T, signal?: AbortSignal): Promise<T> {
  for (;;) {
    signal?.throwIfAborted();
    const lock = lockLine(dir);
    if (lock) {
      try { return change(); } finally { lock.release(); }
    }
    await pause(LOCK_RETRY_MS, undefined, { signal });
  }
}

/**
 * Attach growth to a live parent, without a waiter or a second started job.
 * The line lock covers both a child's publication and the sum used to
 * remember a forecast miss. A standalone gate already publishes its step
 * forecasts on its own started entry.
 */
export async function claimNestedGrowth(dir: string, parent: string, host: HostObservations,
  need: NestedNeed, signal?: AbortSignal): Promise<NestedGrowthClaim | null> {
  const owner = processIdentity(process.pid);
  if (!owner) throw new Error("this process has no identity in /proc");
  let child: NestedChild = { ...need, owner, version: 1 };
  const name = `${randomUUID()}.json`, folder = nestedDirectory(dir, parent);
  const readParent = () => {
    const claim = parentClaim(dir, parent);
    if (!claim.job) throw new ParentClaimError(claim.reason);
    return claim.job;
  };
  const publish = (job: StartedJob) => {
    writeWhole(folder, name, child);
    if (job.key === null) return;
    const charge = measuredCharge(job.measure, host);
    const { bytes, excess } = effectiveJobGrowth(dir, job, host, charge);
    const needed = charge + bytes;
    if (excess > 0 && needed > Math.max(job.peakBytes ?? 0, nestedForecastPeak(dir, parent))) {
      writeWhole(folder, nestedMissFile, needed);
      appendLog(dir, { kind: "nested-forecast-miss", id: parent, key: job.key, what: job.what, excess_bytes: excess, peak_bytes: needed });
    }
  };
  const attached = await changeNested(dir, () => {
    const job = readParent();
    if (need.measure && !containsMeasure(job.measure, need.measure))
      throw new ParentClaimError(`${JOB_ENV} ${parent}: nested measure ${JSON.stringify(need.measure)} is outside the parent measure`);
    if (job.key === null && job.toCome !== null) return false;
    const children = nestedChildren(dir, job, true);
    if (need.key !== undefined && need.key === job.key && need.measure) {
      sameJob(job, children, { what: need.what, key: need.key, measure: need.measure });
      child = { what: need.what, key: need.key, measure: need.measure, toCome: 0, owner, version: 1 };
    }
    publish(job);
    return true;
  }, signal);
  if (!attached) return null;
  return {
    release: () => changeNested(dir, () => {
      rmSync(join(folder, name), { force: true });
    }),
  };
}

/** Which figure decides a nested run's growth still to come (`nestedRunForecast`). */
export const NESTED_DECISIONS = ["key", "sum", "envelope"] as const;
export type NestedDecision = typeof NESTED_DECISIONS[number];

/**
 * What a job counted in one line as a whole (a full-check run, registered by
 * its controller under its key) is still expected to take, from what the
 * line its own run waits in counts (`inner`: each started job there, its
 * growth still to come, and a gate run's `waiting`): the same min(sum,
 * envelope) as a landing's (`landingForecast`). The sum is the inner jobs'
 * growth and the step a gate run waits to start; the envelope is the job's
 * key peak less what it holds (`charge`), and is refuted once it has held
 * more at any sample (`mostHeld`, its sampler's high-water mark): a run that
 * overran its key and then fell back below it is not capped by it again.
 * The key's figure stands alone (`toCome` null: `jobGrowth` counts it) while
 * no gate run is registered there, or one is from a runner that publishes no
 * `waiting`, or waits to start a step never measured: a step waiting unseen
 * would otherwise let lower ranks start into the memory it waits for.
 */
export type NestedForecast = { toCome: number | null; sumBytes: number | null; envelopeBytes: number | null; decided: NestedDecision; why: string };
export function nestedRunForecast(inner: readonly { growth: number; run: boolean; waiting: number | null | undefined }[],
  peakBytes: number | null, charge: number, mostHeld: number = charge): NestedForecast {
  const runs = inner.filter(job => job.run);
  const envelopeBytes = peakBytes !== null && Math.max(charge, mostHeld) <= peakBytes ? peakBytes - charge : null;
  const key = (why: string): NestedForecast => ({ toCome: null, sumBytes: null, envelopeBytes, decided: "key", why });
  if (runs.length === 0) return key("no gate run is registered in its own line");
  if (runs.some(job => job.waiting === undefined)) return key("its gate run publishes no waiting step (it still prepares, or predates it)");
  if (runs.some(job => job.waiting === null)) return key("its gate run waits to start a step never measured");
  const sumBytes = inner.reduce((sum, job) => sum + job.growth + (job.run ? job.waiting! : 0), 0);
  if (envelopeBytes === null) return { toCome: sumBytes, sumBytes, envelopeBytes, decided: "sum", why: peakBytes === null ? "its key was never measured" : "it has held more than its key's peak" };
  return envelopeBytes < sumBytes ? { toCome: envelopeBytes, sumBytes, envelopeBytes, decided: "envelope", why: "its key's peak less what it holds is the smaller" }
    : { toCome: sumBytes, sumBytes, envelopeBytes, decided: "sum", why: "what its own line counts is the smaller" };
}

/**
 * What a gate run's entry says waits to start in its own line
 * (`StartedJob.waiting`). Nothing while the run still prepares: its oracle
 * capture and other setup can wait in that line before any step, unseen by
 * the step forecast, so its key's figure must stand. Then zero while no step
 * waits, or the waiting step's forecast, null when it was never measured.
 */
export function gateRunWaiting(preparing: boolean, waitingStep: { readonly forecast: number | undefined } | null): number | null | undefined {
  if (preparing) return undefined;
  return waitingStep === null ? 0 : waitingStep.forecast ?? null;
}

/**
 * A gate run's entry as its runner publishes it: its registration with its
 * growth still to come and that growth by step (`parts`), what waits to start
 * in its line (`gateRunWaiting`; absent while it prepares), and the steps
 * whose forecast was borrowed from another tree's history.
 */
export function gateRunEntry(entry: StartedJob, growth: { readonly toCome: number; readonly parts: Readonly<Record<string, number>> },
  waiting: number | null | undefined, borrowed: Readonly<Record<string, readonly string[]>>): StartedJob {
  const { waiting: _waiting, parts: _parts, borrowed: _borrowed, ...base } = entry;
  return { ...base, toCome: growth.toCome, ...(Object.keys(growth.parts).length ? { parts: growth.parts } : {}),
    ...(waiting === undefined ? {} : { waiting }), ...(Object.keys(borrowed).length ? { borrowed } : {}) };
}

/**
 * A controller's `nestedRunForecast` across its samples: the key's peak stays
 * refuted by the most the run has been seen to hold, by the controller's own
 * charge readings and by its sampler's high-water mark alike. The two sample
 * independently, so either may be the only one to see an overrun.
 */
export function nestedRunForecaster(peakBytes: number | null): (inner: Parameters<typeof nestedRunForecast>[0], charge: number, sampled: number) => NestedForecast {
  let most = 0;
  return (inner, charge, sampled) => { most = Math.max(most, charge, sampled); return nestedRunForecast(inner, peakBytes, charge, most); };
}

/**
 * Every live started job's growth still to come in `dir`. A job whose charge
 * cannot be read counts its whole peak; a job its disk pause holds back
 * counts none (`pauseForDisk`); under the young rule (ADMISSION_RULE), a job
 * other than a landing's that has run YOUNG_MS counts none.
 */
export function startedGrowth(dir: string, host: Pick<HostObservations, "cgroupCharge" | "processCharge" | "wallNow">,
  isAlive: (owner: ProcessIdentity) => boolean = alive): AdmittedGrowth[] {
  return readStarted(dir, isAlive).map(job => {
    const charge = measuredCharge(job.measure, host);
    const part = largestPart(job.parts);
    // The young rule: a job past YOUNG_MS counts nothing more; a landing's keeps its envelope's figure.
    const counts = ADMISSION_RULE === "forecast" || job.rank === "landing" || jobAge(job, host.wallNow()) < YOUNG_MS;
    const bytes = counts ? effectiveJobGrowth(dir, job, host, charge).bytes : 0, pause = readDiskPauses(dir, job.id, isAlive)[0];
    return { id: job.id, what: job.what, rank: job.rank, bytes: pause ? 0 : bytes, chargeBytes: charge, mostBytes: Math.max(charge, job.sampledPeak ?? 0), ...(job.borrowed ? { borrowed: job.borrowed } : {}),
      ...(part ? { part } : {}), ...(job.decided ? { decided: job.decided } : {}),
      ...(pause ? { diskPause: { what: pause.what, since: pause.since, heldBytes: bytes } } : {}) };
  });
}

const heldLineLocks = new Map<string, FileLock>();

/** Joint resources may publish readiness state only while this process holds the line. */
export function assertLineLocked(dir: string): void {
  if (!heldLineLocks.has(dir)) throw new Error(`this process does not hold the machine's line in ${dir}`);
}

/** The flock every start decision's commit holds (see "One start at a time"); null when it is busy. */
export function lockLine(dir: string): FileLock | null {
  mkdirSync(dir, { recursive: true });
  const lock = lockFileSync(join(dir, "lock"), `the machine's line in ${dir}`, fileLockDeadline());
  if (lock === null) return null;
  heldLineLocks.set(dir, lock);
  return { release() {
    if (heldLineLocks.get(dir) !== lock) return;
    heldLineLocks.delete(dir);
    lock.release();
  } };
}

// ---------------------------------------------------------------------------
// The log.
// ---------------------------------------------------------------------------

export type LogRecord = { version: typeof LOG_VERSION; kind: "start" | "run-peak" | "landing-pressure" | "oom-retry" | "evicted" | "evict-skipped" | "job-run" | "rust-test-forecast-miss" | "nested-forecast-miss"; at: string } & Record<string, unknown>;

const unwritable = new Set<string>();

/** Appends one record to `dir`'s log; never throws. */
export function appendLog(dir: string, record: Omit<LogRecord, "version" | "at"> & { at?: string }, report: (line: string) => void = console.error): void {
  const log = join(dir, LOG_DIR);
  try {
    const at = record.at ?? new Date().toISOString();
    mkdirSync(log, { recursive: true });
    appendFileSync(join(log, `${at.slice(0, 10)}.jsonl`), JSON.stringify({ version: LOG_VERSION, ...record, at }) + "\n");
  } catch (error) {
    if (unwritable.has(dir)) return;
    unwritable.add(dir);
    report(`memory: cannot write the line's log in ${log}; admission is unchanged: ${error instanceof Error ? error.message : String(error)}`);
  }
}

/** The newest records of `kind` in `dir`'s log, newest first, read day by day until `enough` says stop. */
function newestRecords(dir: string, kind: LogRecord["kind"], take: (record: LogRecord) => boolean, sinceDay = ""): void {
  const log = join(dir, LOG_DIR);
  let days: string[];
  try { days = readdirSync(log).filter(name => /^\d{4}-\d{2}-\d{2}\.jsonl$/.test(name)).sort().reverse(); }
  catch (error) { if ((error as NodeJS.ErrnoException).code === "ENOENT") return; throw error; }
  for (const day of days) {
    if (day < sinceDay) break;
    for (const line of readFileSync(join(log, day), "utf8").split("\n").reverse()) {
      if (!line.includes(`"${kind}"`)) continue;
      let record: LogRecord;
      try { record = JSON.parse(line) as LogRecord; } catch { continue; /* a torn line from a crashed writer */ }
      if (record.kind === kind && !take(record)) return;
    }
  }
}

function landingPeakHistory(dir: string): { whole: number[]; legacy: number[] } {
  const whole: number[] = [], legacy: number[] = [];
  newestRecords(dir, "run-peak", record => {
    const peak = record.peak_bytes;
    if (record.rank !== "landing" || record.basis !== RUN_PEAK_BASIS || typeof peak !== "number" || !Number.isSafeInteger(peak) || peak <= 0) return true;
    if (record.whole_landing === true) whole.push(peak);
    else if (record.whole_landing === undefined && whole.length < LANDING_MIN_SAMPLES && legacy.length < LANDING_PEAK_SAMPLES) legacy.push(peak);
    return whole.length < LANDING_PEAK_SAMPLES;
  });
  return { whole: whole.reverse(), legacy: legacy.reverse() };
}

/** The newest whole-landing peaks on RUN_PEAK_BASIS, oldest first, however old. */
export function landingPeaks(dir: string): number[] {
  return landingPeakHistory(dir).whole;
}

/** What the landing's slice is protected for, and the headroom's p90: whole landings' p90, with the legacy floor until there are enough. */
export function landingProtection(dir: string): number {
  return landingEnvelope(dir).bytes;
}

/**
 * The landing's protection, and the two populations of the log's peaks it is
 * read from (`LandingPeaks`): the whole landings' estimate, or while there are
 * fewer than LANDING_MIN_SAMPLES of them, the larger of theirs and the legacy
 * rows' transition floor.
 */
export function landingEnvelope(dir: string): { bytes: number; peaks: LandingPeaks } {
  const { whole, legacy } = landingPeakHistory(dir), p90 = landingP90(whole), legacyBytes = landingP90(legacy);
  const peaks = { whole: whole.length, legacy: legacy.length, wholeBytes: p90, legacyBytes };
  // Switch when the whole sample set first meets the existing p90 minimum.
  return { bytes: whole.length < LANDING_MIN_SAMPLES ? Math.max(p90, legacyBytes) : p90, peaks };
}

/** The OOM retries in `dir`'s log since `sinceMs` (wall clock), newest first: `admit.ts --status` shows them. */
export function recentOomRetries(dir: string, sinceMs: number): LogRecord[] {
  return recentRecords(dir, "oom-retry", sinceMs);
}

export function recentRustTestForecastMisses(dir: string, sinceMs: number): number {
  return recentRecords(dir, "rust-test-forecast-miss", sinceMs).length;
}

function recentRecords(dir: string, kind: LogRecord["kind"], sinceMs: number): LogRecord[] {
  const found: LogRecord[] = [];
  newestRecords(dir, kind, record => {
    if (Date.parse(record.at) >= sinceMs) found.push(record);
    return true;
  }, new Date(sinceMs).toISOString().slice(0, 10));
  return found;
}

/**
 * Records a run's peak at its end on RUN_PEAK_BASIS, and its cgroup's
 * memory.peak (cache included) beside it as evidence. Only the landing owner
 * can mark the peak as covering a whole landing.
 */
export function recordRunPeak(dir: string, rank: Priority, what: string, peakBytes: number, cgroupPeakBytes: number | null, report?: (line: string) => void, wholeLanding = false): void {
  appendLog(dir, { kind: "run-peak", rank, what, basis: RUN_PEAK_BASIS, peak_bytes: peakBytes, cgroup_peak_bytes: cgroupPeakBytes, whole_landing: wholeLanding }, report);
}

/**
 * A gate run's own sampler of what it holds, on RUN_PEAK_BASIS, run on the
 * runner's memory clock. A landing run samples the landing's rank slice, the
 * slice whose holding the headroom subtracts, so the p90 and what is
 * subtracted from it are one measure; any other run samples its own group.
 * A landing run also keeps the most memory stall (`full` avg10) its slice
 * showed, and writes `landing-pressure` at its start and end. Evidence and
 * the headroom's input only: a reading that fails is skipped, never the run's failure.
 */
export class RunPeakSampler {
  readonly group: string;
  private readonly host: HostObservations;
  private readonly landing: boolean;
  private peak: number | null = null;
  private held: number | null = null;
  private sinceMark: number | null = null;
  private fullAvg10Max: number | null = null;
  constructor(host: HostObservations, rank: Priority, runGroup: string) {
    this.host = host; this.landing = rank === "landing";
    this.group = this.landing ? rankGroup(host, "landing") : runGroup;
  }
  sample(): void {
    try {
      const held = parseUnreclaimed(this.host.cgroupText(this.group, "memory.stat"));
      this.held = held; this.peak = Math.max(this.peak ?? 0, held); this.sinceMark = Math.max(this.sinceMark ?? 0, held);
    }
    catch { /* the last reading stands */ }
    if (!this.landing) return;
    try { const full = this.host.cgroupPressure(this.group).resources.memory.full.avg10; this.fullAvg10Max = Math.max(this.fullAvg10Max ?? 0, full); }
    catch { /* the last reading stands */ }
  }
  /** The most it held, or null before any reading. */
  peakBytes(): number | null { return this.peak; }
  /** What it held at its last reading, or null before any. */
  heldBytes(): number | null { return this.held; }
  /** The most it held since the last mark (or its first reading), or null with no reading since; the next mark counts from now. */
  markPeak(): number | null { const peak = this.sinceMark; this.sinceMark = this.held; return peak; }
  /** A landing run's `landing-pressure` record for `phase`, in `dir`'s log; none for any other run. */
  pressure(dir: string, id: string, phase: "start" | "end", report?: (line: string) => void): void {
    if (!this.landing) return;
    const quiet = <T>(read: () => T): T | null => { try { return read(); } catch { return null; } };
    const reading = (read: () => PressureReading) => quiet(() => {
      const { some, full } = read().resources.memory;
      return { some_avg10: some.avg10, full_avg10: full.avg10, some_total_usec: some.totalUsec, full_total_usec: full.totalUsec };
    });
    appendLog(dir, { kind: "landing-pressure", id, phase, cgroup: this.group, slice: reading(() => this.host.cgroupPressure(this.group)),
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

/** The cgroups of the slices whose protection is the landing's (landing-protection.ts). */
export const protectedGroups = (host: Pick<HostObservations, "ownCgroup">): ProtectedGroups =>
  ({ [RANK_SLICE]: rankParentGroup(host), [RANK_SLICES.landing]: rankGroup(host, "landing") });

/** The landing slice's memory.low through `host`; zero without the slice. */
export function landingKernelProtection(host: Pick<HostObservations, "ownCgroup" | "cgroupChildren" | "cgroupMemoryLow">): number {
  const landing = rankGroup(host, "landing");
  if (!host.cgroupChildren(rankParentGroup(host)).includes(landing)) return 0;
  return host.cgroupMemoryLow(landing);
}

/** What a decision reads, through `host`; the landing peaks from `dir`'s log; the started jobs' growth from its register. */
export function liveObservation(host: HostObservations, dir: string, growth: () => readonly AdmittedGrowth[] = () => startedGrowth(dir, host)): AdmissionObservation {
  const { availableBytes } = host.memory();
  const memoryFullAvg10 = host.machinePressure().resources.memory.full.avg10;
  let landingChargeBytes: number | null = null, landingProtectionBytes = 0;
  const unread: string[] = [];
  const reportUnread = (error: unknown) => {
    if (!(error instanceof HostObservationError)) throw error;
    unread.push(error.message);
  };
  try { landingChargeBytes = host.landingCharge(rankGroup(host, "landing")); }
  catch (error) { reportUnread(error); }
  try { landingProtectionBytes = landingKernelProtection(host); }
  catch (error) { reportUnread(error); }
  const envelope = landingEnvelope(dir);
  return { availableBytes, memoryFullAvg10, landingChargeBytes, landingP90Bytes: envelope.bytes, landingPeaks: envelope.peaks, landingProtectionBytes,
    ...(unread.length ? { landingUnread: unread.join("; ") } : {}), growth: growth() };
}

// ---------------------------------------------------------------------------
// Waiting in line.
// ---------------------------------------------------------------------------

/**
 * A second resource a start takes with it under the line's lock: the
 * measurement CPUs (measurement-admission.ts). `ready` samples whether its
 * turn has come. The same lock protects that sample and `acquire`, which takes
 * it in the start's commit. Both calls return without waiting for the resource.
 */
export type JointAdmission = { ready(): boolean; acquire(): boolean };

export type LiveAdmissionOptions = {
  rank: Priority; what: string;
  /** The line directory it waits in, whose register it reads and whose log it writes. */
  dir: string;
  host: HostObservations;
  key?: string;
  signal?: AbortSignal;
  report?: (line: string) => void;
  everyMs?: number;
  /** Await the next observation during an admission replay. */
  wait?: () => Promise<void>;
  /** The decision's observation; production reads the machine through `host` and the growth from the register. */
  observe?: () => AdmissionObservation;
  /** This process, as its waiter names it, and whether a waiter's process still runs. */
  self?: WaiterProcess;
  alive?: (waiter: WaiterProcess) => boolean;
  /** Taken with the start under the line's lock (the measurement CPUs). */
  joint?: JointAdmission;
  /**
   * Run under the line's lock once the start is decided again there, before
   * its waiter leaves the line: what makes the start count for the next one
   * (a new job's registration, a gate run's new growth figure). It is told
   * the start's place, which a registration keeps (`StartedJob.place`).
   */
  commit?: (place: LinePlace) => void;
  /** The started job this start resumes after its disk wait (`resumeAfterDisk`), which the line shows, and the place of that job's start, which it keeps. */
  resumes?: { id: string; place: LinePlace };
  /** The start's id: the started entry its commit writes. A fresh one when absent. */
  id?: string;
  /** The arrival of an earlier place in line, kept by a job that waits again (admit.ts's OOM retry and eviction). */
  arrived?: number;
  /** A strict start (`Waiter.strict`): a job evicted EVICTIONS_MAX times. */
  strict?: { peakBytes: number | null };
  /** What the starting job is forecast to hold at most, and the other trees' histories that forecast came from: its start record says both. */
  forecast?: StartForecast;
  /**
   * Called outside the line's lock after each decision, with this job, the
   * monotonic clock and a reading of whether any layer of the landing's
   * protection is raised (landing-protection.ts). The machine's line wakes
   * the protection's one writer, the landing service, when one is raised
   * with no landing checking (release-wake.ts's releaseWaker); another line
   * has none of its own. It runs as the job goes to wait and once its start
   * is recorded, never under the line's lock, and the reading is files
   * alone: the drop-ins and the cgroups' memory.low, never a manager call.
   */
  protectionCheck?: (what: string, now: number, raised: () => boolean) => void;
  /** The environment naming the control drop-ins' directories; process.env by default. */
  controlEnv?: NodeJS.ProcessEnv;
};

/** The machine line's wake for a stale landing protection, one per process. */
const machineProtectionCheck = releaseWaker();

/** A start's forecast peak (null when no history has its key) and the other trees' histories it was borrowed from. */
export type StartForecast = { peakBytes: number | null; borrowed: readonly string[] };

export type LiveStart = { id: string; arrived: number; waitedMs: number; decision: StartDecision; observation: AdmissionObservation };

/**
 * Waits in `dir`'s line at `rank` until `decideStart` lets this process
 * start, decides once more under the line's lock, takes its joint resource
 * and runs its commit there, then leaves the line and records the start. It
 * leaves the line on abort or failure. A missing observation is named, and
 * the job waits for it rather than starting blind.
 */
export async function admitLive(options: LiveAdmissionOptions): Promise<LiveStart> {
  const { rank, what, dir, host, joint } = options;
  const report = options.report ?? console.error;
  const self = options.self ?? processIdentity(process.pid);
  if (self === null) throw new Error("this process has no identity in /proc");
  const isAlive = options.alive ?? alive;
  // A kept place is written where every reader orders by it (`Waiter`); this process stays the waiter's liveness.
  const kept = options.resumes?.place, now = host.wallNow();
  const waiter: Waiter = { id: kept?.id ?? options.id ?? randomUUID(), rank, arrived: kept?.arrived ?? options.arrived ?? now, pid: self.pid, boot: self.boot, start: self.start, what,
    ...(options.resumes === undefined ? {} : { resumes: options.resumes.id, placed: { pid: kept!.pid } }),
    ...(kept !== undefined || options.arrived !== undefined ? { entered: now } : {}), ...(options.strict ? { strict: options.strict } : {}) };
  const observe = options.observe ?? (() => liveObservation(host, dir));
  const protectionCheck = options.protectionCheck ?? (dir === LINE_DIR ? machineProtectionCheck : undefined);
  // The landing's protection has one writer; a line only tells it what it read.
  const tellProtection = () => {
    if (!protectionCheck) return;
    const raised = () => {
      const layers = landingProtectionLayers(host, options.controlEnv ?? process.env, protectedGroups(host));
      if (layers.unread.length) report(`memory: landing protection layers unread: ${layers.unread.join("; ")}`);
      return layers.raised.length > 0;
    };
    try { protectionCheck(what, host.now(), raised); }
    catch (error) { report(`memory: could not wake the landing service to release a stale protection: ${error instanceof Error ? error.message : String(error)}`); }
  };
  const wait = options.wait ?? (() => pause(options.everyMs ?? ADMISSION_POLL_MS, undefined, { signal: options.signal }));
  const retryLock = options.wait ?? (() => pause(LOCK_RETRY_MS, undefined, { signal: options.signal }));
  const from = host.now();
  let file: string | undefined, reportedAt: number | undefined, heldBy: string | undefined;
  const say = (holds: string, reason: string) => {
    const now = host.now();
    // Said when it starts waiting, when what holds it changes, and every WAIT_REPORT_MS while it lasts.
    if (reportedAt === undefined || now - reportedAt >= WAIT_REPORT_MS || holds !== heldBy) {
      report(`memory: ${what} ${reportedAt === undefined ? "waits" : `still waits after ${Math.round((now - from) / 1000)} s`} (${rank}): ${reason}`);
      reportedAt = now; heldBy = holds;
    }
  };
  // The line first, then the machine: a job that has left the line was
  // counted before it left, so one that is not seen ahead is counted.
  const decide = (): { decision: StartDecision; observation: AdmissionObservation } | string => {
    try {
      const line = readLine(dir, isAlive), observation = observe();
      return { decision: decideStart(waiter, line, observation), observation };
    } catch (error) {
      if (!(error instanceof HostObservationError)) throw error;
      return `admission cannot read the machine: ${error.message}`;
    }
  };
  const reportWait = (attempt: ReturnType<typeof decide>) => {
    if (typeof attempt === "string") say("unread", attempt);
    else if (!attempt.decision.start) {
      const { head, roomBytes, reason } = attempt.decision;
      // A new head is said at once: a resume after a disk wait can enter ahead of a waiter already held behind another.
      say(head !== null ? `ahead ${head.id}` : roomBytes < attempt.decision.floorBytes ? "room" : "pressure", reason!);
    }
  };
  try {
    for (;;) {
      options.signal?.throwIfAborted();
      if (!joint) {
        file ??= enterLine(dir, waiter);
        const first = decide();
        if (typeof first === "string" || !first.decision.start) {
          reportWait(first);
          tellProtection();
          await wait();
          continue;
        }
      }
      const lock = lockLine(dir);
      if (lock === null) { await retryLock(); continue; }
      let attempt: ReturnType<typeof decide> | undefined;
      let started: { decision: StartDecision; observation: AdmissionObservation } | undefined;
      try {
        // A joint waiter leaves only after observing that its resource is
        // unavailable. No other ticket can take the turn between this check
        // and acquisition.
        if (joint?.ready() === false) {
          if (file !== undefined) { leaveLine(file); file = undefined; }
        } else {
          file ??= enterLine(dir, waiter);
          attempt = decide();
          if (typeof attempt !== "string" && attempt.decision.start && (!joint || joint.acquire())) {
            options.commit?.(placeOf(waiter));
            started = attempt;
            leaveLine(file);
            file = undefined;
          }
        }
      } finally { lock.release(); }
      if (started === undefined) {
        if (joint && attempt !== undefined) reportWait(attempt);
        tellProtection();
        await wait();
        continue;
      }
      const waitedMs = host.now() - from, { decision, observation } = started;
      if (reportedAt !== undefined) report(`memory: ${what} starts after ${Math.round(waitedMs / 1000)} s (${rank}): ${gib(decision.roomBytes)} of room`);
      appendLog(dir, { kind: "start", id: waiter.id, rank, what, ...(options.key ? { key: options.key } : {}),
        waited_s: waitedMs / 1000, room_bytes: decision.roomBytes, headroom_bytes: decision.headroomBytes,
        growth_bytes: decision.growthBytes, ...(decision.landing ? { landing_forecast: { sum_bytes: decision.landing.sumBytes, envelope_bytes: decision.landing.envelopeBytes,
          no_envelope: decision.landing.noEnvelope, charge_bytes: decision.landing.chargeBytes, counted_bytes: decision.landing.countedBytes, decided: decision.landing.decided,
          kernel_bytes: decision.landing.kernelBytes, log_bytes: decision.landing.logBytes, source: decision.landing.source,
          log_peaks: { whole: decision.landing.peaks.whole, legacy: decision.landing.peaks.legacy, whole_bytes: decision.landing.peaks.wholeBytes, legacy_bytes: decision.landing.peaks.legacyBytes },
          eligible_peaks: decision.landing.eligiblePeaks } } : {}),
        growth: countedGrowth(rank, observation.growth).map(job => ({ id: job.id, what: job.what, rank: job.rank, bytes: job.bytes, ...(job.borrowed ? { borrowed: job.borrowed } : {}),
          ...(job.chargeBytes === undefined ? {} : { charge_bytes: job.chargeBytes }), ...(job.mostBytes === undefined ? {} : { most_bytes: job.mostBytes }),
          ...(job.part ? { part: job.part } : {}), ...(job.decided ? { decided: job.decided } : {}) })),
        available_bytes: observation.availableBytes, memory_full_avg10: observation.memoryFullAvg10, landing_charge_bytes: observation.landingChargeBytes,
        landing_p90_bytes: observation.landingP90Bytes, landing_protection_bytes: observation.landingProtectionBytes, ...(observation.landingUnread ? { landing_unread: observation.landingUnread } : {}),
        ...(options.forecast ? { forecast: { peak_bytes: options.forecast.peakBytes, borrowed: options.forecast.borrowed } } : {}) }, report);
      // A line with room starts every job at once, so a stale raise is read at
      // starts too: once recorded, outside the lock, from files alone.
      tellProtection();
      return { id: waiter.id, arrived: waiter.arrived, waitedMs, decision, observation };
    }
  } catch (error) {
    // Withdrawn: the caller's own reason, not the timer's.
    throw options.signal?.aborted ? options.signal.reason : error;
  } finally {
    if (file !== undefined) leaveLine(file);
  }
}

/**
 * The wait in `dir`'s line of a process running in cgroup `group` (a measured
 * run's runner waiting for a step's start), or null: the full check's run
 * bound excuses it. `cgroupOf` reads a waiter's cgroup, and `isAlive` whether
 * its process still runs; a waiter that has gone names nothing.
 */
export type LineWait = { id: string; what: string; rank: Priority; since: string };
function processCgroup(pid: number): string | null {
  try { return /^0::(\/.*)$/m.exec(readProcessCgroup(pid))?.[1] ?? null; }
  catch { return null; }
}

export function lineWait(dir: string, group: string, cgroupOf = processCgroup, isAlive: (waiter: WaiterProcess) => boolean = alive): LineWait | null {
  for (const waiter of readLine(dir, isAlive)) {
    const where = cgroupOf(waiter.pid);
    if (where !== null && (where === group || where.startsWith(`${group}/`))) return { id: waiter.id, what: waiter.what, rank: waiter.rank, since: new Date(enteredAt(waiter)).toISOString() };
  }
  return null;
}

// ---------------------------------------------------------------------------
// Disk pauses.
// ---------------------------------------------------------------------------

/**
 * What a line says it runs inside: the started entry `id` in the line `line`
 * (`<line>/parent.json`). The full-check controller names its run's entry in
 * the machine's line for the run's own line, so a disk wait in the run's own
 * code finds the entry the machine counts (`outermostJob`).
 */
export type LineParent = { version: 1; line: string; id: string };
export const LINE_PARENT_FILE = "parent.json";

/** Says that line `dir` runs inside entry `id` of line `line`: written whole and durably, by the entry's holder alone. */
export function writeLineParent(dir: string, parent: { line: string; id: string }): void {
  mkdirSync(dir, { recursive: true });
  durableRecord(join(dir, LINE_PARENT_FILE), { version: 1, line: parent.line, id: parent.id } satisfies LineParent);
}

/** Removes what `writeLineParent` wrote, as its holder ends. A file a crash left names an entry that no longer claims, which stops the walk. */
export function removeLineParent(dir: string): void {
  rmSync(join(dir, LINE_PARENT_FILE), { force: true });
}

/** The entry line `dir` runs inside, or null when it names none or names it in no form this reads. */
export function readLineParent(dir: string): LineParent | null {
  let value: unknown;
  try { value = JSON.parse(readFileSync(join(dir, LINE_PARENT_FILE), "utf8")); }
  catch { return null; }
  const parent = value as LineParent;
  return typeof parent === "object" && parent !== null && parent.version === 1 && typeof parent.line === "string" && parent.line.startsWith("/")
    && typeof parent.id === "string" ? parent : null;
}

/** A started entry and the line that holds it. */
export type LineJob = { dir: string; job: StartedJob };

/**
 * The outermost started entry that measures process `pid`: the one its
 * environment hands it (JOB_ENV in its line), then, while that line names
 * the entry it runs inside (`readLineParent`), that entry, each one claimed
 * as a handoff is (`parentClaim`: live, in its own line, measuring `pid`). A
 * link that does not claim (a crash's stale file, an entry replaced by a new
 * run) stops the walk at the last entry that did. Null without a claim.
 */
export function outermostJob(env: NodeJS.ProcessEnv, pid = process.pid): LineJob | null {
  const dir = lineDir(env), first = parentClaim(dir, env[JOB_ENV], pid).job;
  if (!first) return null;
  let found: LineJob = { dir, job: first };
  for (const seen = new Set([realDir(dir)]);;) {
    const parent = readLineParent(found.dir);
    if (!parent || seen.has(realDir(parent.line))) return found;
    const outer = parentClaim(parent.line, parent.id, pid).job;
    if (!outer) return found;
    seen.add(realDir(parent.line));
    found = { dir: parent.line, job: outer };
  }
}

const realDir = (dir: string) => { try { return realpathSync(dir); } catch { return dir; } };

/** One disk wait's pause of a started job, beside its entry under `<id>.disk/`; it expires with its owner, the waiting process. */
export type DiskPause = { version: 1; owner: ProcessIdentity; what: string; since: string };
const pauseDirectory = (dir: string, job: string) => join(dir, STARTED_DIR, `${job}.disk`);

function validPause(value: unknown): value is DiskPause {
  const pause = value as DiskPause;
  return typeof pause === "object" && pause !== null && pause.version === 1 && typeof pause.what === "string" && typeof pause.since === "string"
    && typeof pause.owner === "object" && pause.owner !== null && Number.isSafeInteger(pause.owner.pid) && typeof pause.owner.boot === "string" && typeof pause.owner.start === "string";
}

/** Started job `job`'s live disk pauses in `dir`, oldest first; a pause whose owner has gone is removed. */
export function readDiskPauses(dir: string, job: string, isAlive: (owner: ProcessIdentity) => boolean = alive): DiskPause[] {
  if (!START_ID.test(job)) return [];
  return readEntries(dir, join(STARTED_DIR, `${job}.disk`)).flatMap(({ path, value }) => {
    if (!validPause(value)) return [];
    if (isAlive(value.owner)) return [value];
    rmSync(path, { force: true });
    return [];
  }).sort((a, b) => a.since.localeCompare(b.since));
}

/**
 * The first process `measure` holds that is neither `pid` nor one of its
 * ancestors, or null when it holds only them: a wait in `pid` is then all
 * the job does, since every ancestor waits on it.
 */
export function otherWork(measure: JobMeasure, host: Pick<HostObservations, "cgroupMembers">, pid = process.pid): number | null {
  const chain = new Set<number>();
  for (let current = pid; current > 0 && !chain.has(current);) {
    chain.add(current);
    const stat = readProcessStat(current);
    if (!stat?.live || stat.parent === current) break;
    current = stat.parent;
  }
  const members = "cgroup" in measure ? host.cgroupMembers(measure.cgroup) : [...processTree(measure.tree)];
  return members.find(member => !chain.has(member)) ?? null;
}

/**
 * A disk wait's hold on the line, for the one disk waiting loop
 * (disk-capacity.ts's `DiskCapacity.admit`). Null when the waiting process
 * runs in no started job.
 */
export type DiskPauseHook = {
  /**
   * At each refused reading: pauses the outermost started job that measures
   * this process (`outermostJob`) while this wait is all that job does
   * (`otherWork`), and withdraws the pause as soon as other work runs in it.
   */
  refused(wait: { what: string; since: string }, signal?: AbortSignal): Promise<void>;
  /**
   * Once the disk admits: a paused job's resume through the line that holds
   * it (`resumeAfterDisk`). True when it paused, and the disk is then to be
   * read again, since nothing held it while the job waited for memory.
   */
  admitted(signal?: AbortSignal): Promise<boolean>;
  /** On any exit: withdraws a pause still published. */
  end(): Promise<void>;
};

/** The hook for a disk wait in a process with environment `env`, or null when no started job hands it its place. */
export function diskPauseHook(env: NodeJS.ProcessEnv, host: HostObservations, report: (line: string) => void, options: { everyMs?: number } = {}): DiskPauseHook | null {
  if (env[JOB_ENV] === undefined) return null;
  let target: LineJob | null | undefined, paused: (LineJob & { path: string; what: string }) | null = null, said: string | undefined;
  const say = (line: string) => { if (line !== said) report(line); said = line; };
  const withdraw = async () => {
    const held = paused;
    if (!held) return;
    paused = null;
    await changeNested(held.dir, () => rmSync(held.path, { force: true }));
  };
  return {
    async refused(wait, signal) {
      target ??= outermostJob(env);
      if (!target) return;
      const { dir, job } = target;
      // A gate run counts its growth by step, and a step's wait is never all the run does.
      if (job.key === null) {
        say(`memory: ${job.what} keeps its growth counted while ${wait.what} waits for disk: a gate run's growth is its steps'`);
        return;
      }
      let other: number | null;
      try { other = otherWork(job.measure, host); }
      catch (error) {
        if (!(error instanceof HostObservationError)) throw error;
        say(`memory: ${job.what} keeps its growth counted while ${wait.what} waits for disk: its processes cannot be read (${error.message})`);
        await withdraw();
        return;
      }
      if (other !== null) {
        say(`memory: ${job.what} keeps its growth counted while ${wait.what} waits for disk: process ${other} runs in it beside the wait`);
        await withdraw();
        return;
      }
      if (paused) return;
      const owner = processIdentity(process.pid);
      if (!owner) throw new Error("this process has no identity in /proc");
      const pause: DiskPause = { version: 1, owner, what: wait.what, since: wait.since };
      const name = `${randomUUID()}.json`;
      const written = await changeNested(dir, () => readStart(dir, job.id) ? writeWhole(pauseDirectory(dir, job.id), name, pause) : null, signal);
      if (written === null) return;
      paused = { dir, job, path: written, what: wait.what };
      say(`memory: ${job.what} holds back its growth in the line while ${wait.what} waits for disk`);
    },
    async admitted(signal) {
      const held = paused;
      if (!held) return false;
      // Still paused while the resume waits: a withdrawn resume leaves it to `end`.
      await resumeAfterDisk(held, held.path, { what: held.what, host, report, ...(signal ? { signal } : {}), ...(options.everyMs === undefined ? {} : { everyMs: Math.min(options.everyMs, ADMISSION_POLL_MS) }) });
      paused = null;
      return true;
    },
    end: withdraw,
  };
}

/**
 * Resumes started job `held` after its disk wait: a waiter enters its line at
 * the job's rank and the place of its start (`StartedJob.place`, else its
 * `since`, owner and id), so only a start ahead of it in the line goes first;
 * this process's own identity says only whether the waiter still runs. The pause at
 * `pausePath` stays while it waits, so it charges no start ahead of it, and
 * goes in its start (`admitLive`'s commit), under the line's lock: the next
 * start counts the job's growth again. A job that has ended has nothing to
 * resume.
 */
export async function resumeAfterDisk(held: LineJob, pausePath: string,
  options: { what: string; host: HostObservations; report: (line: string) => void; signal?: AbortSignal; everyMs?: number }): Promise<void> {
  const { dir, job } = held;
  if (!readStart(dir, job.id)) { rmSync(pausePath, { force: true }); return; }
  const place = job.place ?? { arrived: Date.parse(job.since), pid: job.owner.pid, id: job.id };
  await admitLive({ rank: job.rank, what: `${options.what}, resuming ${job.what}`, dir, host: options.host, resumes: { id: job.id, place },
    commit: () => rmSync(pausePath, { force: true }),
    report: options.report, ...(options.signal ? { signal: options.signal } : {}), ...(options.everyMs === undefined ? {} : { everyMs: options.everyMs }) });
}
