// The hourly upkeep (docs/workflow.md, "After landing: the full check"). What
// frees disk never waits for memory: the survey starts one pass over Node's
// compile cache, the folders that have aged out (cleanup.ts) and the worktree
// pool, in a unit of its own outside the machine line. The full count waits in
// that line, as the admitted maintenance. Each owner runs in a unit of its own
// with its own bound, cheap bounded owners first, so one owner's hang or
// failure never starves the others and the journal names the owner a bound
// stopped. A unit's bound stops its whole cgroup, children included.
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { look, newJob, readOutcome, start, type Units } from "./background.ts";
import type { Cleanup } from "./cleanup.ts";
import type { NodeCacheRetention } from "./node-cache-retention.ts";

export const UPKEEP_OWNERS = ["node-cache", "cleanup", "pool"] as const;
export type UpkeepOwner = (typeof UPKEEP_OWNERS)[number];
/** What the maintenance runs once the machine line admits it. */
export const MAINTENANCE_OWNERS = ["count"] as const;
export type MaintenanceOwner = UpkeepOwner | "count";
const COUNT_BOUND_S = 30 * 60;
/** Each owner's bound, in seconds. It stops a hang, not a slow pass: at the
 * lowest priority on a full machine an owner takes ten times its idle time. */
export const UPKEEP_BOUNDS_S: Readonly<Record<UpkeepOwner, number>> = { "node-cache": 600, cleanup: 1500, pool: 1500 };
export const UPKEEP_UNIT_PREFIX = "nts-full-check-upkeep";

export const ALL_OWNERS: readonly MaintenanceOwner[] = [...UPKEEP_OWNERS, ...MAINTENANCE_OWNERS];
export const isUpkeepOwner = (value: string): value is MaintenanceOwner => (ALL_OWNERS as readonly string[]).includes(value);

export type UpkeepEffects = {
  log: (line: string) => void;
  /** The pool's upkeep (pool.ts's prune), and the lines that say what it removed. */
  prunePool: () => string[];
  /** Recomputable cache upkeep, report-only. */
  pruneNodeCache: (log: (line: string) => void) => NodeCacheRetention;
  /** Removes the folders that have aged out (cleanup.ts). */
  cleanup: () => Cleanup;
};

const message = (error: unknown) => error instanceof Error ? error.message : String(error);

/** One owner's upkeep, in its unit's process: true when it completed without warnings. */
export function upkeepOwner(owner: UpkeepOwner, fx: UpkeepEffects): boolean {
  try {
    if (owner === "pool") for (const line of fx.prunePool()) fx.log(line);
    else if (owner === "cleanup") {
      const { lines, complete } = fx.cleanup();
      for (const line of lines) fx.log(`cleanup: ${line}`);
      return complete;
    }
    else {
      const cache = fx.pruneNodeCache(line => fx.log(`Node compile cache: ${line}`));
      fx.log(`Node compile cache: ${cache.state}, removed ${cache.removed} entries / ${cache.removedBytes} bytes, kept ${cache.keptBytes} bytes${cache.state === "partial" ? "; its time was up, and the next pass goes on with the oldest" : ""}`);
      for (const error of cache.errors) fx.log(`Node compile cache warning: ${error}`);
      return cache.state !== "warning";
    }
    return true;
  } catch (error) {
    fx.log(owner === "node-cache" ? `Node compile cache warning: ${message(error)}` : `${owner}: upkeep failed: ${message(error)}`);
    return false;
  }
}

/** How an owner's bounded run ended. */
export type OwnerRun = { state: "PASS" } | { state: "INSTRUMENT"; why: string };

/** Run every owner, each bounded on its own, in order; one's failure or
 * timeout never stops the next. Throws naming each owner that did not pass. */
export async function runUpkeepOwners(run: (owner: MaintenanceOwner, boundS: number) => Promise<OwnerRun>, log: (line: string) => void,
  clock: () => number, owners: readonly MaintenanceOwner[] = UPKEEP_OWNERS): Promise<void> {
  const failed: string[] = [];
  for (const owner of owners) {
    const bound = owner === "count" ? COUNT_BOUND_S : UPKEEP_BOUNDS_S[owner], started = clock();
    log(`upkeep ${owner}: starts, bound ${bound} s`);
    let outcome: OwnerRun;
    try { outcome = await run(owner, bound); } catch (error) { outcome = { state: "INSTRUMENT", why: message(error) }; }
    const took = `${((clock() - started) / 1000).toFixed(1)} s`;
    if (outcome.state === "PASS") log(`upkeep ${owner}: PASS in ${took}`);
    else {
      log(`upkeep ${owner}: INSTRUMENT -- ${outcome.why}, after ${took}`);
      failed.push(`${owner} ${outcome.why}`);
    }
  }
  if (failed.length) throw Error(failed.join("; "));
}

export type UpkeepUnitOptions = {
  units: Units;
  /** The owner's command; `--outcome=<file>` is added, and the work writes it as its last act. */
  command: readonly string[]; cwd: string;
  /** Where each owner's log and outcome go: one log per owner, rewritten each hour. */
  dir: string;
  /** The unit name's prefix; a test gives its own. */
  prefix?: string;
  /** The owner's lines, once its unit is gone: the hourly journal's copy. */
  print?: (text: string) => void;
  wait?: () => Promise<void>;
  /** A monotonic clock in milliseconds (HostObservations' now). */
  clock: () => number;
};

/**
 * Run one owner in a unit of its own (background.ts) and wait until it is
 * gone. Its RuntimeMaxSec stops the unit's whole cgroup, children included,
 * and a unit gone without the outcome its work writes last was stopped.
 * One name per owner: a second cannot start while the first runs.
 */
export async function upkeepUnit(owner: MaintenanceOwner, boundS: number, options: UpkeepUnitOptions): Promise<OwnerRun> {
  const { units, dir, clock } = options;
  const wait = options.wait ?? (() => new Promise<void>(resolve => setTimeout(resolve, 1_000)));
  const name = `${options.prefix ?? UPKEEP_UNIT_PREFIX}-${owner}`, log = join(dir, `${owner}.log`), outcome = join(dir, `${owner}.outcome.json`);
  mkdirSync(dir, { recursive: true });
  writeFileSync(log, "");
  const job = newJob(name, outcome, new Date()), started = clock();
  const refused = start(units, { name, cwd: options.cwd, command: [...options.command, `--outcome=${outcome}`], log,
    properties: [`RuntimeMaxSec=${boundS}s`, "IOSchedulingClass=idle", "TimeoutStopSec=10s"] }, job, () => {});
  if (refused !== null) return { state: "INSTRUMENT", why: `its unit did not start: ${refused}` };
  while (units.running(name)) await wait();
  const elapsedS = (clock() - started) / 1000;
  (options.print ?? (text => process.stdout.write(text)))(readFileSync(log, "utf8"));
  const seen = look(job, units, new Date());
  if (seen.state === "ended") return seen.outcome.status === 0 ? { state: "PASS" } : { state: "INSTRUMENT", why: `exited ${seen.outcome.status}` };
  if (seen.state === "running") return { state: "INSTRUMENT", why: `${name} still runs` };
  return { state: "INSTRUMENT", why: elapsedS >= boundS ? `timed out after ${boundS} s, its unit stopped` : `its unit ended without an outcome after ${elapsedS.toFixed(1)} s` };
}

/** The unit of one pass over UPKEEP_OWNERS: its name lets only one run. */
export const UPKEEP_PASS_UNIT = UPKEEP_UNIT_PREFIX;
export type UpkeepPassOptions = Pick<UpkeepUnitOptions, "units" | "command" | "cwd" | "dir"> & { print: (text: string) => void; now: Date };
/**
 * Start a pass over UPKEEP_OWNERS and leave it running, unless the last one
 * still runs. Its owners take their own locks and bounds. The last pass's
 * lines go to `print`; the answer is what it leaves to report, red when it
 * failed, ended without an outcome, or this one could not start.
 */
export function startUpkeepPass({ units, command, cwd, dir, print, now }: UpkeepPassOptions): { red?: string; notice?: string } {
  let running: boolean;
  try { running = units.running(UPKEEP_PASS_UNIT); } catch (error) { return { red: `no pass started: ${message(error)}` }; }
  if (running) return { notice: "the last pass still runs" };
  const log = join(dir, "pass.log"), outcome = join(dir, "pass.outcome.json");
  mkdirSync(dir, { recursive: true });
  const ran = existsSync(log), last = readOutcome<{ why?: string }>(outcome);
  if (ran) print(readFileSync(log, "utf8"));
  writeFileSync(log, "");
  const refused = start(units, { name: UPKEEP_PASS_UNIT, cwd, command: [...command, `--outcome=${outcome}`], log,
    properties: ["IOSchedulingClass=idle"] }, newJob(UPKEEP_PASS_UNIT, outcome, now), () => {});
  const red = [
    ...ran && !last ? ["the last pass ended without an outcome"] : [],
    ...last && last.status !== 0 ? [last.why ?? `the last pass exited ${last.status}`] : [],
    ...refused === null ? [] : [`this hour's pass did not start: ${refused}`],
  ];
  return red.length ? { red: red.join("; ") } : {};
}
