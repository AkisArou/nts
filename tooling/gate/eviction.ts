// The machine line's eviction: when memory runs short, one agent's job is
// stopped and waits its turn again. It is what lets a start count only the
// growth of jobs younger than a few minutes (live-admission.ts's young rule):
// a job that grows later is answered here rather than forecast at every start.
//
// **Who may be evicted.** Only a job admit.ts started at the full check's or
// an agent's rank, and only while it carries admit.ts's retry contract: its
// started entry names the scope its command runs in (`StartedJob.evictable`).
// A landing's work, a measurement under the CPU lock, a nested job (which
// runs inside its parent's measure and is never an entry of its own), a gate
// or full-check run (no retry contract) and a job already evicted
// EVICTIONS_MAX times are never named, so they are never chosen.
//
// **When.** One watcher at a time samples the machine every WATCH_POLL_MS:
// the holder of the flock on `<line>/watch.lock`. Every admit.ts that waits in
// the line or runs a command tries to take it, so the watcher lives exactly
// while an evictable job's own admit.ts does, and outlives any one of them.
// Available memory below EVICT_MARK_BYTES for EVICT_SUSTAIN_MS, or memory
// pressure (PSI full avg10) at or above the line's PRESSURE_FULL_MAX, makes an
// eviction due (`evictionDue`).
//
// **Whom.** Under the line's lock, the newest started evictable job of the
// lowest rank (the full check's before agents', the kernel's order;
// `chooseVictim`). The watcher writes `<line>/evicted/<id>.json` and then
// kills that job's scope by its unit name (`systemctl --user kill`), never a
// process by its pid. One victim at a time: the next eviction waits until
// EVICT_SETTLE_MS have passed, so the machine shows what the first freed.
//
// **What it costs the job.** admit.ts finds the marker beside a run that
// ended by SIGKILL, records nothing as a failure, and waits its turn again in
// its first place, as after an OOM kill (admit.ts). A job evicted
// EVICTIONS_MAX times waits for a strict start (`Waiter.strict`), which needs
// room for its own whole forecast, and is not evicted again until it ends,
// so nothing starves. A due eviction that finds no evictable job is logged
// once (`evict-skipped`), and the kernel's own order stands.
//
// Chosen by replaying 2026-12-26 to 12-29's line log
// (docs/records/notebooks/admission-own-run-20261229.md).
import { existsSync, mkdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import { fileLockDeadline, lockFileSync, type FileLock } from "../differential/file-lock.ts";
import { HostObservationError, type HostObservations } from "./host-observations.ts";
import { alive, appendLog, gib, lockLine, PRESSURE_FULL_MAX, readStarted, type StartedJob } from "./live-admission.ts";
import { durableRecord } from "./durable-record.ts";
import { userManager, userManagerFailure } from "./user-manager.ts";
import type { Priority } from "./ranks.ts";

/** Available memory below which, held EVICT_SUSTAIN_MS, a job is evicted. */
export const EVICT_MARK_BYTES = 3 * 2 ** 30;
export const EVICT_SUSTAIN_MS = 3_000;
/** How long after an eviction the watcher waits before it may evict again. */
export const EVICT_SETTLE_MS = 15_000;
/** Evictions a job takes before it waits for a strict start and is never evicted again. */
export const EVICTIONS_MAX = 2;
/** The ranks whose admit.ts jobs may be evicted, the first evicted first. */
export const EVICTABLE_RANKS: readonly Priority[] = ["full-check", "agent"];
export const WATCH_POLL_MS = 1_000;
/** How often an admit.ts that is not the watcher tries to become it. */
export const WATCH_TAKE_MS = 5_000;
export const EVICTED_DIR = "evicted";
const WATCH_LOCK = "watch.lock";

/** What the watcher reads at each poll. */
export type EvictionReading = { now: number; availableBytes: number; memoryFullAvg10: number };
/** The watcher's memory between polls: since when memory has been below the mark, and until when it waits after an eviction. */
export type EvictionWatch = { lowSince: number | null; settledAt: number };
export const watchStart = (): EvictionWatch => ({ lowSince: null, settledAt: -Infinity });

/** Whether an eviction is due at `reading`, and the watch to carry to the next poll. A pure function. */
export function evictionDue(watch: EvictionWatch, reading: EvictionReading): { watch: EvictionWatch; why: string | null } {
  const low = reading.availableBytes < EVICT_MARK_BYTES;
  const lowSince = low ? watch.lowSince ?? reading.now : null;
  const next = { ...watch, lowSince };
  if (reading.now < watch.settledAt) return { watch: next, why: null };
  if (reading.memoryFullAvg10 >= PRESSURE_FULL_MAX) return { watch: next, why: `memory pressure (full avg10 ${reading.memoryFullAvg10}%) is at or above ${PRESSURE_FULL_MAX}%` };
  if (lowSince !== null && reading.now - lowSince >= EVICT_SUSTAIN_MS)
    return { watch: next, why: `${gib(reading.availableBytes)} available, below the ${gib(EVICT_MARK_BYTES)} mark for ${Math.round((reading.now - lowSince) / 1000)} s` };
  return { watch: next, why: null };
}

/** The job an eviction stops among `jobs`: the newest evictable one of the lowest evictable rank; null when none is. */
export function chooseVictim(jobs: readonly StartedJob[]): StartedJob | null {
  const order = (rank: Priority) => EVICTABLE_RANKS.indexOf(rank);
  const candidates = jobs.filter(job => job.evictable !== undefined && order(job.rank) >= 0);
  candidates.sort((a, b) => order(a.rank) - order(b.rank) || b.since.localeCompare(a.since) || (a.id < b.id ? 1 : -1));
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

/** Stops a scope by its unit name; the production kill. */
export function killScope(scope: string): string | null {
  try {
    const result = userManager("systemctl", ["kill", "--signal=SIGKILL", "--kill-whom=all", scope], { phase: "tooling-cleanup", timeoutMs: 30_000 });
    return result.status === 0 ? null : userManagerFailure(result);
  } catch (error) { return String(error); }
}

/** The `evictable` field admit.ts writes into a job's started entry, or nothing: only an evictable rank's job outside the measurement lock, evicted fewer than EVICTIONS_MAX times. */
export function evictableEntry(rank: Priority, measured: boolean, evictions: number, scope: string): Pick<StartedJob, "evictable"> {
  return EVICTABLE_RANKS.includes(rank) && !measured && evictions < EVICTIONS_MAX ? { evictable: { scope, evictions } } : {};
}

export type EvictOptions = { dir: string; why: string; reading: EvictionReading; kill?: (scope: string) => string | null; report?: (line: string) => void; wallNow: () => number };

/**
 * Evicts one job under the line's lock: chooses it, marks it and kills its
 * scope. Returns the evicted job; "none" when nothing is evictable; null
 * when the lock was busy or the kill failed.
 */
export function evictOne(options: EvictOptions): StartedJob | "none" | null {
  const { dir, why, reading } = options, report = options.report ?? console.error, kill = options.kill ?? killScope;
  const lock = lockLine(dir);
  if (lock === null) return null;
  try {
    // A job whose admit.ts has gone has no one to run it again: never chosen.
    const victim = chooseVictim(readStarted(dir).filter(job => alive(job.owner)));
    if (victim === null) return "none";
    mkdirSync(join(dir, EVICTED_DIR), { recursive: true });
    durableRecord(markerFile(dir, victim.id), { id: victim.id, at: new Date(options.wallNow()).toISOString(), why });
    const failed = kill(victim.evictable!.scope);
    const ranS = Math.max(0, (options.wallNow() - Date.parse(victim.since)) / 1000);
    appendLog(dir, { kind: "evicted", id: victim.id, key: victim.key, what: victim.what, rank: victim.rank, scope: victim.evictable!.scope,
      evictions: victim.evictable!.evictions, ran_s: ranS, why, available_bytes: reading.availableBytes, memory_full_avg10: reading.memoryFullAvg10,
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
export function watchEvictions(dir: string, host: Pick<HostObservations, "memory" | "machinePressure" | "now" | "wallNow">,
  report: (line: string) => void = console.error, kill?: (scope: string) => string | null): { stop(): void } {
  let held: FileLock | null = null, watch = watchStart(), timer: NodeJS.Timeout | undefined, stopped = false, unread: string | undefined, skipped = false;
  const schedule = (ms: number) => { if (!stopped) { timer = setTimeout(tick, ms); timer.unref(); } };
  const tick = () => {
    if (held === null) {
      try { mkdirSync(dir, { recursive: true }); held = lockFileSync(join(dir, WATCH_LOCK), `the eviction watch in ${dir}`, fileLockDeadline()); }
      catch (error) { report(`memory: cannot take the eviction watch: ${String(error)}`); }
      if (held === null) { schedule(WATCH_TAKE_MS); return; }
    }
    try {
      const reading = { now: host.now(), availableBytes: host.memory().availableBytes, memoryFullAvg10: host.machinePressure().resources.memory.full.avg10 };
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
        watch = { lowSince: null, settledAt: reading.now + EVICT_SETTLE_MS };
      }
      if (due.why === null && watch.lowSince === null) skipped = false;
    } catch (error) {
      // An unread machine evicts nothing, and the watch never ends the command it runs beside: said once until it reads again.
      const message = error instanceof HostObservationError ? `cannot read the machine: ${error.message}` : String(error);
      if (unread !== message) report(`memory: the eviction watch ${message}`);
      unread = message;
    }
    schedule(WATCH_POLL_MS);
  };
  schedule(0);
  return { stop() { stopped = true; if (timer) clearTimeout(timer); held?.release(); held = null; } };
}

