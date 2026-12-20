// The admitted count maintenance (docs/workflow.md, "After landing: the
// full check"). The owners look after Node's compile cache, the raw cost
// events of completed runs, the worktree pool, and the leftovers. Each runs in a
// unit of its own with its own bound, cheap bounded owners first, so one
// owner's hang or failure never starves the others and the journal names the
// owner a bound stopped. A unit's bound stops its whole cgroup, children
// included.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { look, newJob, start, type Units } from "./background.ts";
import { RAW_COST_KEEP_DAYS, type CostRelease, type CostRetention } from "./cost-retention.ts";
import type { NodeCacheRetention } from "./node-cache-retention.ts";

export const UPKEEP_OWNERS = ["node-cache", "raw-costs", "pool"] as const;
export type UpkeepOwner = (typeof UPKEEP_OWNERS)[number];
export const MAINTENANCE_OWNERS = [...UPKEEP_OWNERS, "leftovers"] as const;
export type MaintenanceOwner = (typeof MAINTENANCE_OWNERS)[number];
const LEFTOVER_BOUND_S = 30 * 60;
/** Each owner's bound, in seconds. Together they are the hour's eight upkeep minutes. */
export const UPKEEP_BOUNDS_S: Readonly<Record<UpkeepOwner, number>> = { "node-cache": 120, "raw-costs": 120, pool: 240 };
/** Raw-cost retention stops reading summaries this long into its bound, so it
 * ends on its own and reports what it learned rather than being stopped. */
export const RAW_COST_DEADLINE_S = 100;
export const UPKEEP_UNIT_PREFIX = "nts-full-check-upkeep";

export const isUpkeepOwner = (value: string): value is MaintenanceOwner => (MAINTENANCE_OWNERS as readonly string[]).includes(value);

export type UpkeepEffects = {
  log: (line: string) => void;
  /** The pool's upkeep (pool.ts's prune), and the lines that say what it removed. */
  prunePool: () => string[];
  /** Recomputable cache upkeep, report-only. */
  pruneNodeCache: () => NodeCacheRetention;
  pruneCosts: () => CostRetention;
};

const message = (error: unknown) => error instanceof Error ? error.message : String(error);

/** One owner's upkeep, in its unit's process: true when it completed without warnings. */
export function upkeepOwner(owner: UpkeepOwner, fx: UpkeepEffects): boolean {
  try {
    if (owner === "pool") for (const line of fx.prunePool()) fx.log(line);
    else if (owner === "raw-costs") return costLines(fx.pruneCosts(), fx.log);
    else {
      const cache = fx.pruneNodeCache();
      fx.log(`Node compile cache: ${cache.state}, removed ${cache.removed} entries / ${cache.removedBytes} bytes, kept ${cache.keptBytes} bytes`);
      for (const error of cache.errors) fx.log(`Node compile cache warning: ${error}`);
      return cache.state !== "warning";
    }
    return true;
  } catch (error) {
    fx.log(owner === "pool" ? `pool: upkeep failed: ${message(error)}` : owner === "raw-costs"
      ? `raw costs upkeep warning: ${message(error)}` : `Node compile cache warning: ${message(error)}`);
    return false;
  }
}

function costLines(costs: CostRetention, log: (line: string) => void): boolean {
  const expired = (row: CostRelease) => row.expired.length ? ` (${row.expired.join(", ")} keep expired)` : "";
  for (const row of costs.removed) log(`raw costs: removed ${row.run}/costs, ${row.allocatedBytes} allocated bytes${expired(row)}`);
  for (const [verb, rows] of [["released", costs.removed], ["would release", costs.eligible]] as const) {
    if (!rows.length) continue;
    const bytes = rows.reduce((sum, row) => sum + row.allocatedBytes, 0);
    const byKeep = RAW_COST_KEEP_DAYS.map(({ reason }) => {
      const held = rows.filter(row => row.expired.includes(reason));
      return held.length ? [`${reason} ${held.length} runs, ${held.reduce((sum, row) => sum + row.allocatedBytes, 0)} bytes`] : [];
    }).flat();
    log(`raw costs: ${verb} ${bytes} allocated bytes from ${rows.length} run${rows.length === 1 ? "" : "s"}${byKeep.length ? `; expired keeps: ${byKeep.join("; ")}` : ""}`);
  }
  for (const row of costs.kept) if (!row.routine) log(`raw costs: kept ${row.run}: ${row.reason}`);
  for (const row of costs.inventory) {
    const said = [
      ...row.parsed ? [`read ${row.parsed} summar${row.parsed === 1 ? "y" : "ies"} in full, ${row.ledgered} decided from its ledger`] : [],
      ...row.unread ? [`${row.unread} unread at the deadline: its inventory continues next pass and it removes nothing until complete`] : [],
      ...row.deferredRemovals ? [`${row.deferredRemovals} removal${row.deferredRemovals === 1 ? "" : "s"} deferred to the next pass`] : [],
      ...row.rebuilt === undefined ? [] : [`its ledger was rebuilt: ${row.rebuilt}`],
    ];
    if (said.length) log(`raw costs: ${row.root}: ${said.join("; ")}`);
  }
  return true;
}

/** How an owner's bounded run ended. */
export type OwnerRun = { state: "PASS" } | { state: "INSTRUMENT"; why: string };

/** Run every owner, each bounded on its own, in order; one's failure or
 * timeout never stops the next. Throws naming each owner that did not pass. */
export async function runUpkeepOwners(run: (owner: MaintenanceOwner, boundS: number) => Promise<OwnerRun>, log: (line: string) => void,
  clock: () => number, owners: readonly MaintenanceOwner[] = UPKEEP_OWNERS): Promise<void> {
  const failed: string[] = [];
  for (const owner of owners) {
    const bound = owner === "leftovers" ? LEFTOVER_BOUND_S : UPKEEP_BOUNDS_S[owner], started = clock();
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
