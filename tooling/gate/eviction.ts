// The machine line's eviction: when memory runs short, one agent's job is
// stopped and waits its turn again. It is what lets a start count only the
// growth of jobs younger than a few minutes (live-admission.ts's young rule):
// a job that grows later is answered here rather than forecast at every start.
//
// **Who may be evicted.** Only a job admit.ts started at the full check's or
// an agent's rank, and only while it carries admit.ts's retry contract: its
// started entry names the scope its command runs in and the job's slice
// (`StartedJob.evictable`).
// A landing's work, a measurement under the CPU lock, a nested job (which
// runs inside its parent's measure and is never an entry of its own), a gate
// or full-check run (no retry contract) and a job already evicted
// EVICTIONS_MAX times are never named, so they are never chosen.
//
// **When.** One watcher at a time samples the machine every WATCH_POLL_MS:
// the holder of the flock on `<line>/watch.lock`. Every admit.ts that waits in
// the line or runs a command tries to take it, so the watcher lives exactly
// while an evictable job's own admit.ts does, and outlives any one of them.
// Each names itself and its rule (`LINE_RULE_VERSION`) in `<line>/watchers/`;
// a watcher that sees a live copy of a newer rule there gives up the lock and
// leaves it to that copy (`newerWatcher`), so an old tree's process never
// keeps the watch's choices.
// Available memory below EVICT_MARK_BYTES for EVICT_SUSTAIN_MS, memory
// pressure (PSI full avg10) at or above PRESSURE_FULL_MAX while available
// memory is below the start floor, or a landing's step first in line that has
// waited LANDING_WAIT_MS for room while available memory is below the start
// floor (`landingWait`) makes an eviction due (`evictionDue`). Pressure alone
// never does: with memory available it comes from reclaim and refaults spread
// over the machine's work, and on 12-29 it evicted 29 jobs with 3.8 to 13.5
// GiB available. A landing takes what it needs this way, without any memory
// kept free for it: its wait counts only while the line's own decision holds
// it for room, and the victims are never a landing's jobs or a measurement,
// so a landing short beside only those evicts nothing.
//
// **Whom.** Under the line's lock, the newest started evictable job of the
// lowest rank (the full check's before agents', the kernel's order;
// `chooseVictim`). The watcher writes `<line>/evicted/<id>.json` and then
// kills that job's slice by its unit name (`systemctl --user kill`), never a
// process by its pid: the slice holds the command's scope and every unit the
// command started beside it, such as a gate run's step scopes and worker
// slices, which killing the scope alone left running. On 12-29 two evicted
// jobs whose gate steps survived never emptied their slice, so they were not
// run again, and a rustc killed later left a broken build behind. One victim at a time: the next eviction waits until
// EVICT_SETTLE_MS have passed, so the machine shows what the first freed, and
// then follows at once if the machine is still short.
//
// **What it costs the job.** admit.ts finds the marker beside a run that
// ended by SIGKILL, records nothing as a failure, and waits its turn again in
// its first place, as after an OOM kill (admit.ts), and starts by the same
// rule as every job: none waits for its whole forecast, which held the line
// behind one job for over twenty minutes on 12-29. A job evicted
// EVICTIONS_MAX times is not evicted again until it ends, so nothing starves;
// the kernel's own kill of it is recorded as any other. A due eviction that finds no evictable job is logged
// once (`evict-skipped`), and the kernel's own order stands.
//
// Chosen by replaying 2026-12-26 to 12-29's line log
// (docs/records/notebooks/admission-own-run-20261229.md).
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { randomUUID } from "node:crypto";
import { join } from "node:path";
import { fileLockDeadline, lockFileSync, type FileLock } from "../differential/file-lock.ts";
import { HostObservationError, type HostObservations } from "./host-observations.ts";
import { alive, appendLog, decideStart, gib, LINE_RULE_VERSION, liveObservation, lockLine, processIdentity, readLine, readStarted, START_FLOOR_BYTES, waiterOrder,
  type AdmissionObservation, type ProcessIdentity, type StartedJob, type Waiter } from "./live-admission.ts";
import { durableRecord } from "./durable-record.ts";
import { userManager, userManagerFailure } from "./user-manager.ts";
import type { Priority } from "./ranks.ts";

/** Available memory below which, held EVICT_SUSTAIN_MS, a job is evicted. */
export const EVICT_MARK_BYTES = 3 * 2 ** 30;
export const EVICT_SUSTAIN_MS = 3_000;
/**
 * Memory PSI `full` avg10 (percent) at or above which, with available memory
 * below the start floor, a job is evicted at once. Across 43,756 samples of
 * 30 landing runs from 2026-11-27, its p99 was 0.74 and its largest 5.73.
 */
export const PRESSURE_FULL_MAX = 5;
/**
 * How long after an eviction the watcher waits before it may evict again.
 * Replayed over 12-26 to 12-29 from 3 to 8 s, the work thrown away moved by
 * under 1% and the one moment out of memory stayed, a burst of starts within
 * a second (docs/records/notebooks/admission-own-run-20261229.md).
 */
export const EVICT_SETTLE_MS = 5_000;
/** How long a landing's step first in line waits for room before the watch makes it. */
export const LANDING_WAIT_MS = 30_000;
/** Evictions a job takes before it is never evicted again. */
export const EVICTIONS_MAX = 2;
/** The ranks whose admit.ts jobs may be evicted, the first evicted first. */
export const EVICTABLE_RANKS: readonly Priority[] = ["full-check", "agent"];
export const WATCH_POLL_MS = 1_000;
/** How often an admit.ts that is not the watcher tries to become it. */
export const WATCH_TAKE_MS = 5_000;
export const EVICTED_DIR = "evicted";
const WATCH_LOCK = "watch.lock";
export const WATCHERS_DIR = "watchers";

/** A copy that takes part in the watch: its process and the rule it decides by. */
export type Watcher = { owner: ProcessIdentity; rule: number };

/**
 * A live watcher in `dir` whose rule is newer than `rule`, which a watcher of
 * `rule` leaves the watch to; null when none is. A gone owner's file is removed.
 */
export function newerWatcher(dir: string, rule: number, isAlive: (owner: ProcessIdentity) => boolean = alive): Watcher | null {
  const folder = join(dir, WATCHERS_DIR);
  let names: string[];
  try { names = readdirSync(folder); } catch { return null; }
  let newest: Watcher | null = null;
  for (const name of names) {
    if (!name.endsWith(".json") || name.startsWith(".")) continue;
    let value: Watcher;
    try { value = JSON.parse(readFileSync(join(folder, name), "utf8")) as Watcher; } catch { continue; }
    if (typeof value !== "object" || value === null || !Number.isSafeInteger(value.rule) || typeof value.owner !== "object" || value.owner === null) continue;
    if (!isAlive(value.owner)) { rmSync(join(folder, name), { force: true }); continue; }
    if (value.rule > rule && (newest === null || value.rule > newest.rule)) newest = value;
  }
  return newest;
}

/** A landing's step first in line that the line holds for room now (`landingWait`). */
export type LandingWait = { id: string; what: string };
/** What the watcher reads at each poll. */
export type EvictionReading = { now: number; availableBytes: number; memoryFullAvg10: number; landingWait?: LandingWait | null };
/**
 * The watcher's memory between polls: since when memory has been below the
 * mark, since when the landing step at the head has waited for room, and
 * until when it waits after an eviction.
 */
export type EvictionWatch = { lowSince: number | null; landingSince: { id: string; since: number } | null; settledAt: number };
export const watchStart = (): EvictionWatch => ({ lowSince: null, landingSince: null, settledAt: -Infinity });

/**
 * The landing's step at the head of `line` while the line's decision holds it
 * for room and memory is short now: available memory itself below the start
 * floor. Null when the head is no landing's, when it would start, or when
 * only its own young jobs' growth holds it, which ends by itself within
 * YOUNG_MS while the memory is there. A pure function.
 */
export function landingWait(line: readonly Waiter[], observation: AdmissionObservation): LandingWait | null {
  const head = [...line].sort(waiterOrder)[0];
  if (head === undefined || head.rank !== "landing") return null;
  const decision = decideStart(head, line, observation);
  const forRoom = !decision.start && decision.head === null && decision.roomBytes < decision.floorBytes
    && observation.availableBytes < START_FLOOR_BYTES;
  return forRoom ? { id: head.id, what: head.what } : null;
}

/** Whether an eviction is due at `reading`, and the watch to carry to the next poll. A pure function. */
export function evictionDue(watch: EvictionWatch, reading: EvictionReading): { watch: EvictionWatch; why: string | null } {
  const low = reading.availableBytes < EVICT_MARK_BYTES;
  const lowSince = low ? watch.lowSince ?? reading.now : null;
  const waiting = reading.landingWait ?? null;
  const landingSince = waiting === null ? null : watch.landingSince?.id === waiting.id ? watch.landingSince : { id: waiting.id, since: reading.now };
  const next = { ...watch, lowSince, landingSince };
  if (reading.now < watch.settledAt) return { watch: next, why: null };
  // A reading after an eviction sees the memory it freed: a pressure average
  // still high from before evicts again only if memory is still short.
  if (reading.memoryFullAvg10 >= PRESSURE_FULL_MAX && reading.availableBytes < START_FLOOR_BYTES)
    return { watch: next, why: `memory pressure (full avg10 ${reading.memoryFullAvg10}%) is at or above ${PRESSURE_FULL_MAX}% with ${gib(reading.availableBytes)} available, below the ${gib(START_FLOOR_BYTES)} start floor` };
  if (lowSince !== null && reading.now - lowSince >= EVICT_SUSTAIN_MS)
    return { watch: next, why: `${gib(reading.availableBytes)} available, below the ${gib(EVICT_MARK_BYTES)} mark for ${Math.round((reading.now - lowSince) / 1000)} s` };
  if (waiting !== null && landingSince !== null && reading.now - landingSince.since >= LANDING_WAIT_MS)
    return { watch: next, why: `the landing's ${waiting.what} has waited ${Math.round((reading.now - landingSince.since) / 1000)} s for room, first in line, with ${gib(reading.availableBytes)} available` };
  return { watch: next, why: null };
}

/**
 * The watch after an eviction at `now`: it settles for EVICT_SETTLE_MS and
 * keeps since when memory has been low and the landing has waited, so a
 * machine still short when it settles stops the next job at once.
 */
export const afterEviction = (watch: EvictionWatch, now: number): EvictionWatch => ({ ...watch, settledAt: now + EVICT_SETTLE_MS });

/**
 * The job an eviction stops among `jobs`: the newest evictable one of the
 * lowest evictable rank, the one that started last (`StartedJob.since`),
 * however long it waited before; null when none is.
 */
export function chooseVictim(jobs: readonly StartedJob[]): StartedJob | null {
  const order = (rank: Priority) => EVICTABLE_RANKS.indexOf(rank);
  const candidates = jobs.filter(job => job.evictable !== undefined && order(job.rank) >= 0);
  candidates.sort((a, b) => order(a.rank) - order(b.rank) || Date.parse(b.since) - Date.parse(a.since) || (a.id < b.id ? 1 : -1));
  return candidates[0] ?? null;
}

const markerFile = (dir: string, id: string) => join(dir, EVICTED_DIR, `${id}.json`);

/**
 * Whether start `id` was evicted: its marker is there and its run ended by
 * SIGKILL. The marker is removed either way, so a marker that met a run
 * already ending of itself changes nothing.
 */
export function takeEviction(dir: string, id: string, signal: NodeJS.Signals | null): boolean {
  const file = markerFile(dir, id);
  const marked = existsSync(file);
  rmSync(file, { force: true });
  return marked && signal === "SIGKILL";
}

/** SIGKILLs every process of a unit (a job's slice, or an older entry's scope) by its name; the production kill. */
export function killUnit(unit: string): string | null {
  try {
    const result = userManager("systemctl", ["kill", "--signal=SIGKILL", "--kill-whom=all", unit], { phase: "tooling-cleanup", timeoutMs: 30_000 });
    return result.status === 0 ? null : userManagerFailure(result);
  } catch (error) { return String(error); }
}

/** The `evictable` field admit.ts writes into a job's started entry, or nothing: only an evictable rank's job outside the measurement lock, evicted fewer than EVICTIONS_MAX times. */
export function evictableEntry(rank: Priority, measured: boolean, evictions: number, scope: string, slice: string): Pick<StartedJob, "evictable"> {
  return EVICTABLE_RANKS.includes(rank) && !measured && evictions < EVICTIONS_MAX ? { evictable: { scope, slice, evictions } } : {};
}

export type EvictOptions = { dir: string; why: string; reading: EvictionReading; kill?: (unit: string) => string | null; report?: (line: string) => void; wallNow: () => number };

/**
 * Evicts one job under the line's lock: chooses it, marks it and kills its
 * scope. Returns the evicted job; "none" when nothing is evictable; null
 * when the lock was busy or the kill failed.
 */
export function evictOne(options: EvictOptions): StartedJob | "none" | null {
  const { dir, why, reading } = options, report = options.report ?? console.error, kill = options.kill ?? killUnit;
  const lock = lockLine(dir);
  if (lock === null) return null;
  try {
    // A job whose admit.ts has gone has no one to run it again: never chosen.
    const victim = chooseVictim(readStarted(dir).filter(job => alive(job.owner)));
    if (victim === null) return "none";
    mkdirSync(join(dir, EVICTED_DIR), { recursive: true });
    durableRecord(markerFile(dir, victim.id), { id: victim.id, at: new Date(options.wallNow()).toISOString(), why });
    // The job's slice, with everything its command started; an older copy's entry names only its scope.
    const failed = kill(victim.evictable!.slice ?? victim.evictable!.scope);
    const ranS = Math.max(0, (options.wallNow() - Date.parse(victim.since)) / 1000);
    appendLog(dir, { kind: "evicted", id: victim.id, key: victim.key, what: victim.what, rank: victim.rank, scope: victim.evictable!.scope,
      ...(victim.evictable!.slice ? { slice: victim.evictable!.slice } : {}), evictions: victim.evictable!.evictions, ran_s: ranS, why, available_bytes: reading.availableBytes, memory_full_avg10: reading.memoryFullAvg10,
      ...(failed === null ? {} : { kill_failed: failed }) }, report);
    if (failed !== null) { rmSync(markerFile(dir, victim.id), { force: true }); report(`memory: could not evict ${victim.what}: ${failed}`); return null; }
    report(`memory: evicted ${victim.what} (${victim.rank}) after ${Math.round(ranS)} s: ${why}; it waits its turn again`);
    return victim;
  } finally { lock.release(); }
}

/**
 * Starts this process's part in the watch over `dir`: it tries to become the
 * watcher every WATCH_TAKE_MS and, once it is, polls every WATCH_POLL_MS
 * until stopped. The timers never keep the process alive.
 */
export function watchEvictions(dir: string, host: HostObservations,
  report: (line: string) => void = console.error, kill?: (unit: string) => string | null, rule = LINE_RULE_VERSION): { stop(): void } {
  let held: FileLock | null = null, watch = watchStart(), timer: NodeJS.Timeout | undefined, stopped = false, unread: string | undefined, skipped = false;
  let yielded: number | null = null, self: string | null = null;
  const owner = processIdentity(process.pid);
  if (owner !== null) {
    try { self = join(dir, WATCHERS_DIR, `${randomUUID()}.json`); mkdirSync(join(dir, WATCHERS_DIR), { recursive: true }); durableRecord(self, { owner, rule } satisfies Watcher, { compact: true }); }
    catch (error) { self = null; report(`memory: cannot name this copy among the eviction watchers: ${String(error)}`); }
  }
  const schedule = (ms: number) => { if (!stopped) { timer = setTimeout(tick, ms); timer.unref(); } };
  const tick = () => {
    const newer = newerWatcher(dir, rule);
    if (newer !== null) {
      if (held !== null || yielded !== newer.rule) report(`memory: this copy (rule ${rule}) leaves the eviction watch to pid ${newer.owner.pid}'s (rule ${newer.rule})`);
      held?.release(); held = null; yielded = newer.rule;
      schedule(WATCH_TAKE_MS);
      return;
    }
    yielded = null;
    if (held === null) {
      try { mkdirSync(dir, { recursive: true }); held = lockFileSync(join(dir, WATCH_LOCK), `the eviction watch in ${dir}`, fileLockDeadline()); }
      catch (error) { report(`memory: cannot take the eviction watch: ${String(error)}`); }
      if (held === null) { schedule(WATCH_TAKE_MS); return; }
    }
    try {
      const line = readLine(dir, alive);
      // The register is read only while a landing waits: the line's own decision says whether it waits for room.
      const head = line.some(waiter => waiter.rank === "landing") ? landingWait(line, liveObservation(host, dir)) : null;
      const reading = { now: host.now(), availableBytes: host.memory().availableBytes, memoryFullAvg10: host.machinePressure().resources.memory.full.avg10, landingWait: head };
      unread = undefined;
      const due = evictionDue(watch, reading);
      watch = due.watch;
      const outcome = due.why === null ? null : evictOne({ dir, why: due.why, reading, report, wallNow: () => host.wallNow(), ...(kill ? { kill } : {}) });
      if (outcome === "none") {
        // Once per short spell: the trial counts the moments nothing could be evicted.
        if (!skipped) appendLog(dir, { kind: "evict-skipped", why: due.why, available_bytes: reading.availableBytes, memory_full_avg10: reading.memoryFullAvg10 }, report);
        skipped = true;
      } else if (outcome !== null) {
        skipped = false;
        watch = afterEviction(watch, reading.now);
      }
      if (due.why === null && watch.lowSince === null && watch.landingSince === null) skipped = false;
    } catch (error) {
      // An unread machine evicts nothing, and the watch never ends the command it runs beside: said once until it reads again.
      const message = error instanceof HostObservationError ? `cannot read the machine: ${error.message}` : String(error);
      if (unread !== message) report(`memory: the eviction watch ${message}`);
      unread = message;
    }
    schedule(WATCH_POLL_MS);
  };
  schedule(0);
  return { stop() { stopped = true; if (timer) clearTimeout(timer); held?.release(); held = null; if (self !== null) rmSync(self, { force: true }); } };
}

