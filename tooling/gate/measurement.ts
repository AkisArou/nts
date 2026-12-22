import {runAsCommand} from "../differential/command-entry/main.ts";
// Admission to a timed run depends on the reserved physical core, not on
// load average or other cores. The measurement mutex is owned by with-lock.sh.
import { readFileSync } from "node:fs";

import { MEASUREMENT_CPUS } from "./affinity.ts";

type Ticks = Map<number, { total: number; idle: number; program: number }>;

export function coreTicks(stat: string): Ticks {
  const result: Ticks = new Map();
  for (const line of stat.split("\n")) {
    const [, cpu, counters] = /^cpu(\d+)\s+(.+)$/.exec(line) ?? [];
    if (cpu === undefined || counters === undefined || !MEASUREMENT_CPUS.includes(Number(cpu))) continue;
    const ticks = counters.trim().split(/\s+/).map(Number);
    const [user, nice, , idle, iowait] = ticks;
    if (ticks.length < 8 || ticks.some((n) => !Number.isFinite(n) || n < 0)) throw new Error("invalid /proc/stat CPU counters");
    result.set(Number(cpu), {
      total: ticks.slice(0, 8).reduce((a, b) => a + b, 0),
      idle: idle! + iowait!,
      // `user` and `nice`: time a program ran there. The rest of the busy
      // time -- system, irq, softirq -- is the kernel's.
      program: user! + nice!,
    });
  }
  if (result.size !== MEASUREMENT_CPUS.length) throw new Error("/proc/stat does not name reserved CPUs 4-5");
  return result;
}

/**
 * More than this share of one second is a program running on the pair, which
 * restarts the window. A program a timed run competes with runs flat out; a
 * shell's prompt daemon waking for a few milliseconds does not.
 */
const PROGRAM_SHARE = 0.25;
/** At most this share of the whole window may be a program's, summed over its wake-ups. */
const PROGRAM_SHARE_ON_AVERAGE = 0.01;
/** At most this share of the whole window may be busy at all. */
const BUSY_SHARE = 0.1;

/** Rolling observations reusable while admission waits for memory, without holding the CPU mutex. */
export class QuietWindow {
  private window: { at: number; ticks: Ticks }[] = [];
  sample(at: number, ticks: Ticks, quietMs = 45000): boolean {
    const last = this.window.at(-1);
    if (!last || programRan(last.ticks, ticks)) this.window = [{ at, ticks }];
    else this.window.push({ at, ticks });
    while (this.window.length > 2 && at - this.window[1]!.at >= quietMs) this.window.shift();
    const first = this.window[0]!;
    return at - first.at >= quietMs && coreIsQuiet(first.ticks, ticks);
  }
}

/**
 * Whether a program ran on either sibling between two samples. A missing or
 * reset counter counts as one: what cannot be read is not known to be quiet.
 */
export function programRan(before: Ticks, after: Ticks): boolean {
  return MEASUREMENT_CPUS.some((cpu) => {
    const a = before.get(cpu)!;
    const b = after.get(cpu)!;
    const total = b.total - a.total;
    const program = b.program - a.program;
    return !(total > 0 && program >= 0 && program <= total) || program / total > PROGRAM_SHARE;
  });
}

/**
 * Whether both siblings were at most 10% busy, and at most 1% a program's,
 * averaged from one sample to another.
 */
export function coreIsQuiet(before: Ticks, after: Ticks): boolean {
  return MEASUREMENT_CPUS.every((cpu) => {
    const a = before.get(cpu)!;
    const b = after.get(cpu)!;
    const total = b.total - a.total;
    const idle = b.idle - a.idle;
    const program = b.program - a.program;
    return (
      total > 0 &&
      idle >= 0 &&
      idle <= total &&
      program >= 0 &&
      1 - idle / total <= BUSY_SHARE &&
      program / total <= PROGRAM_SHARE_ON_AVERAGE
    );
  });
}

/**
 * Wait until the reserved pair has run no other program, and been at most 10%
 * busy on average, for `quietMs`.
 *
 * **A program is what a timed run must not share the core with**, so one
 * running in any second (over 25% of it) restarts the window, and programs'
 * wake-ups may sum to at most 1% of it: the user's shells and their prompt's
 * `gitstatusd`, unpinned, wake on the pair for milliseconds, and a rule of no
 * program ever refused on those. The kernel's own time is judged over the
 * window as well: with every session pinned off the pair, what is left on it
 * is reclaim and compaction (`kswapd0`, `kcompactd0`), the journal and an NVMe
 * queue's interrupts, in bursts. A test that asked every second to be 90% idle
 * let one such second restart 45 of them, and while gates kept memory under
 * pressure the wait timed out, three times in a row with nothing but the
 * kernel there. Averaged, those bursts were 4-6%.
 */
export async function waitForQuiet(options: {
  read: () => Ticks;
  now: () => number;
  sleep: (ms: number) => Promise<void>;
  quietMs?: number;
  timeoutMs?: number;
  sampleMs?: number;
}): Promise<boolean> {
  const { read, now, sleep, quietMs = 45000, timeoutMs = 180000, sampleMs = 1000 } = options;
  const started = now();
  const window = new QuietWindow();
  window.sample(started, read(), quietMs);
  while (now() - started < timeoutMs) {
    await sleep(Math.min(sampleMs, timeoutMs - (now() - started)));
    const current = { at: now(), ticks: read() };
    if (window.sample(current.at, current.ticks, quietMs)) return true;
  }
  return false;
}

runAsCommand(import.meta.url,async()=>{
  if (process.platform !== "linux") {
    console.error("with-lock: reserved-core quiet admission applies on Linux; use the host's measurement affinity");
  } else {
    try {
      console.error("with-lock: waiting for CPUs 4-5 to run no other program and stay at least 90% idle on average for 45 s (limit 180 s)");
      const quiet = await waitForQuiet({
        read: () => coreTicks(readFileSync("/proc/stat", "utf8")),
        now: () => performance.now(),
        sleep: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
      });
      if (!quiet) {
        console.error("with-lock: CPUs 4-5 did not become quiet; releasing the measurement lock without starting a run");
        process.exitCode = 75;
      }
    } catch (error) {
      console.error(`with-lock: cannot establish reserved-core quiet: ${error instanceof Error ? error.message : error}`);
      process.exitCode = 75;
    }
  }
});
