// Wide runs follow verified during idle time, at most once per minimum gap.
// A completed run of the same verified ending after the nightly slot answers
// that night. All dates and observations come from the caller.
import type { Priority } from "../gate/ranks.ts";
import type { RunRecord } from "./state.ts";

export type Schedule = { nightly: string; cadence: Cadence };
/** What reads only the nightly slot. */
export type NightlySlot = Pick<Schedule, "nightly">;

/**
 * How often the core runs on main, and when an unverified main outranks
 * agents. `coreMinGapMs`: a core on a newer main starts at least this long
 * after the previous core started, covering every landing since. Culprit
 * probes, a red's confirmation, the cores after a red (its revert or fix
 * forward) and the core that serves the nightly benchmark are not delayed.
 * `staleVerifiedMs`: past this age of the oldest unverified main commit, the
 * core takes the culprit-search rank ahead of agents.
 * `coresOnly`: the controller starts no wide run, wide culprit search or
 * nightly benchmark. An open wide search and a due night stay saved, and go on
 * once the cadence no longer says so. `--nightly` by hand is not affected.
 */
export type Cadence = { coreMinGapMs: number; staleVerifiedMs: number; coresOnly?: true };
const HOUR_MS = 3_600_000;
/** A core on every new main, promoted after two hours unverified. */
export const STEADY_CADENCE: Cadence = { coreMinGapMs: 0, staleVerifiedMs: 2 * HOUR_MS };
/**
 * Sprint measure (owner, 2026-12-29; review about 2027-01-05): a core holds
 * 16-22 GiB for about an hour, and seven to ten a day kept agents' compile
 * jobs waiting over 100 minutes. About four cores a day, agents go first for
 * six hours, and the machine runs cores only. Ending the sprint is
 * `CADENCE = STEADY_CADENCE`.
 */
export const SPRINT_CADENCE: Cadence = { coreMinGapMs: 6 * HOUR_MS, staleVerifiedMs: 6 * HOUR_MS, coresOnly: true };
export const CADENCE: Cadence = SPRINT_CADENCE;
/** The nightly benchmark's core starts this long before the slot, whatever the gap, so verified can reach the day's main by then. */
export const NIGHTLY_CORE_LEAD_MS = 2 * HOUR_MS;

export const DEFAULT_SCHEDULE: Schedule = { nightly: "03:00", cadence: CADENCE };
export const WIDE_MIN_GAP_MS = 4 * 3_600_000;
export const NIGHTLY_IDLE_WAIT_MS = 2 * 3_600_000;

const CLOCK = /^([01]\d|2[0-3]):([0-5]\d)$/;

export function parseTimes(text: string): string[] {
  const times = text.split(",").map(t => t.trim()).filter(Boolean);
  for (const time of times) if (!CLOCK.test(time)) throw new Error(`not a time of day (HH:MM): ${time}`);
  return [...new Set(times)].sort();
}

/** The time `clock` (HH:MM) on the day of `day`, local time. */
function at(day: Date, clock: string): Date {
  const [, h, m] = CLOCK.exec(clock)!;
  return new Date(day.getFullYear(), day.getMonth(), day.getDate(), Number(h), Number(m));
}

export type WideDecision = { due: "nightly" | "advanced" | null; waiting: string | null };
/** The wide decision while the cadence runs cores only. */
export const WIDE_OFF: WideDecision = { due: null, waiting: "off while the cadence runs cores only" };

export function wideMemoryWaiter(waiting: readonly { rank: Priority; what: string }[]): string | null {
  const first = waiting.find(entry => entry.rank !== "full-check");
  return first ? `${first.rank} job waits in the machine's line: ${first.what}` : null;
}

/** Eligibility does not consume a start: only the actual run changes last. */
export function wideDecision(options: {
  schedule: NightlySlot; last?: Pick<RunRecord, "commit" | "at" | "ended_at"> & Partial<Pick<RunRecord, "verdict">>; verified: string | null;
  since: string; now: Date; busy: string | null; hardBusy?:string|null;
}): WideDecision {
  const { schedule, last, verified, now, busy } = options;
  if (!verified) return { due: null, waiting: "nothing is verified yet" };
  const start = last ? new Date(last.at) : undefined;
  const end=last?.ended_at?new Date(last.ended_at):undefined;
  const completed=end&&Number.isFinite(end.getTime())&&end.getTime()<=now.getTime()&&start&&end.getTime()>=start.getTime()
    &&(last?.verdict==='green'||last?.verdict==='red');
  // Completion can answer a slot crossed by this verified's run. All other
  // cases retain the start answer: a held straddling attempt leaves one rerun
  // due, whose post-slot start answers the night even if it is held again.
  const answer=last?.commit===verified&&completed?end:start??new Date(options.since);
  const nightly = dueNightly(schedule, answer, now);
  const due = nightly ? "nightly" : verified !== last?.commit ? "advanced" : null;
  if(options.hardBusy)return {due,waiting:options.hardBusy};
  if(due===null)return {due,waiting:null};
  if (busy && (!nightly || now.getTime() < nightly.getTime() + NIGHTLY_IDLE_WAIT_MS)) return { due, waiting: busy };
  if (!nightly && start && now.getTime() < start.getTime() + WIDE_MIN_GAP_MS) {
    return { due, waiting: `minimum wide gap until ${new Date(start.getTime() + WIDE_MIN_GAP_MS).toISOString()}` };
  }
  return { due, waiting: null };
}

/** The latest nightly slot at or before `now`: today's, or yesterday's before it. */
export function lastNightly(schedule: NightlySlot, now: Date): Date {
  const today = at(now, schedule.nightly);
  return today.getTime() <= now.getTime() ? today : at(new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1), schedule.nightly);
}

/** The nightly slot after `slot`, which replaces a night that has not run by then. */
export function nextNightly(schedule: NightlySlot, slot: Date): Date {
  return at(new Date(slot.getFullYear(), slot.getMonth(), slot.getDate() + 1), schedule.nightly);
}

/**
 * The nightly slot the benchmarks are due for, or null: due when the latest
 * nightly slot came after they last answered one, independently of daytime
 * wide runs.
 */
export function dueNightly(schedule: NightlySlot, lastAnswer: Date | undefined, now: Date): Date | null {
  const slot = lastNightly(schedule, now);
  return !lastAnswer || lastAnswer.getTime() < slot.getTime() ? slot : null;
}

/**
 * Whether a core on a newer main may start now under `cadence`: once the
 * minimum gap since the last core's start has passed, or when the last core
 * started before the window of `NIGHTLY_CORE_LEAD_MS` ahead of the next
 * nightly slot and `now` is inside it. A cadence of cores only has no nightly
 * benchmark, so no window. Null when it may; otherwise when.
 */
export function coreGapWait(schedule: Schedule, lastStart: Date | undefined, now: Date): Date | null {
  const gap = schedule.cadence.coreMinGapMs;
  if (gap <= 0 || !lastStart || !Number.isFinite(lastStart.getTime())) return null;
  const free = new Date(lastStart.getTime() + gap);
  if (now.getTime() >= free.getTime()) return null;
  if (schedule.cadence.coresOnly) return free;
  const slot = nextNightly(schedule, lastNightly(schedule, now));
  const window = new Date(slot.getTime() - NIGHTLY_CORE_LEAD_MS);
  if (now.getTime() >= window.getTime() && lastStart.getTime() < window.getTime()) return null;
  // The nightly window may open before the gap ends.
  return window.getTime() > now.getTime() && window.getTime() < free.getTime() ? window : free;
}
