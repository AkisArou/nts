// One tooling run owns this hierarchy, including services outside its process group.
import { randomInt } from "node:crypto";
import { setImmediate as yieldToEvents } from "node:timers/promises";
import { ToolingInstrumentError } from "./step-result.ts";
import { CPU_WEIGHT, RANK_SLICES, priorityOf, type Priority } from "./ranks.ts";
import { userManager, userManagerFailure, type UserManagerSpawn } from "./user-manager.ts";

import {RESIDENT_WORKER_COMPONENT,isResidentWorkerComponent} from '../census/worker-identity.ts';

/** A new run slice: inside the enclosing tooling run's slice, else directly in `rank`'s slice (ranks.ts's RANK_SLICES). */
export function newToolingSlice(fixture = false, env: NodeJS.ProcessEnv = process.env, rank: Priority = priorityOf(env)): string {
  return childSlice(toolingSlice(env) ?? RANK_SLICES[rank], unitComponent(fixture ? "t" : "r"));
}

/** A random component needs uniqueness among the units sharing its parent. */
export function unitComponent(role: "r" | "t" | "c" | "s"): string {
  return role + randomInt(36 ** 8).toString(36).padStart(8, "0");
}

/** Refuse before asking the manager, so exhausted nesting is an instrument result. */
export function checkedUnitName(name: string): string {
  const bytes = Buffer.byteLength(name);
  if (bytes > 255) throw new ToolingInstrumentError("tooling-setup", `tooling unit-name budget exhausted: ${bytes} bytes exceeds systemd's 255-byte limit`);
  return name;
}

/** Slice names carry their physical ancestry, including enclosing memory caps. */
export function childSlice(parent: string | undefined, component: string): string {
  return checkedUnitName(`${parent ? parent.slice(0, -6) : "nts"}-${component}.slice`);
}

export function toolingSlice(env: NodeJS.ProcessEnv = process.env): string | undefined {
  const slice = env.NTS_TOOLING_SLICE;
  // Existing run receipts and an enclosing launcher may still use UUID components.
  const valid=new RegExp('^nts-(?:(?:test-)?tooling-[a-f0-9]{32}|[rtc][a-z0-9]{8})(?:-(?:test|run)[a-f0-9]{32}|-[rtc][a-z0-9]{8}|-(?:workers|w|'+RESIDENT_WORKER_COMPONENT+'))*\\.slice$');
  if (slice !== undefined && !valid.test(slice)) throw new Error("invalid tooling slice");
  if(slice!==undefined)for(const component of slice.slice(0,-6).split('-')){
    if(component.startsWith('w')&&component!=='w'&&component!=='workers'&&!isResidentWorkerComponent(component))throw new Error('invalid tooling slice');
  }
  return slice === undefined ? undefined : checkedUnitName(slice);
}

/**
 * Where a unit that systemd-run starts for nts work goes. Inside a tooling
 * run, that run's slice, which already carries the run's rank. Otherwise in
 * its rank's slice under `nts.slice` (ranks.ts's RANK_SLICES), with its rank's
 * CPU weight, never in the user manager's default `app.slice`, where it would
 * split the machine with all of `nts.slice` whatever its rank.
 */
export function toolingSliceArgs(env: NodeJS.ProcessEnv, priority: Priority): string[] {
  const slice = toolingSlice(env);
  return slice ? [`--slice=${slice}`] : [`--slice=${RANK_SLICES[priority]}`, `--property=CPUWeight=${CPU_WEIGHT[priority]}`];
}

/** Slice ancestry is encoded in names; preserve the resident run's own suffix. */
export function toolingSlicePrefix(prefix: string, env: NodeJS.ProcessEnv = process.env): string {
  const slice = toolingSlice(env);
  const name = slice ? `${slice.slice(0, -6)}-${prefix}` : prefix;
  return checkedUnitName(`${name}.service`).slice(0, -8);
}

const cleanup = { phase: "tooling-cleanup" } as const;
type OwnedSlice = { group: string; populated: () => 0 | 1; remaining?: () => number };
type SliceDeparture = "stopped" | "stopping" | "check-job" | "unavailable";

/** A missing answer never proves departure. systemd can load an implicit, inactive slice by name. */
export function toolingSliceDeparture(slice: string, spawn?: UserManagerSpawn, owned?: OwnedSlice): SliceDeparture | undefined {
  toolingSlice({ NTS_TOOLING_SLICE: slice });
  const manager = (command: "systemctl" | "busctl", args: string[]) => {
    const remaining = owned?.remaining ? Math.floor(owned.remaining()) : 30_000;
    if (remaining <= 0) return;
    const result = userManager(command, args, { ...cleanup, timeoutMs: remaining, ...(owned?.remaining ? { once: true } : {}) }, spawn);
    return !result.error && result.status === 0 ? result.stdout : undefined;
  };
  try {
    const state = manager("systemctl", ["show", slice, "-p", "LoadState", "-p", "ActiveState", "-p", "ControlGroup", ...(owned ? ["-p", "Job"] : [])]);
    if (!state) return "unavailable";
    const fields = state.trim().split("\n"), loaded = fields.includes("LoadState=loaded");
    if ((loaded || fields.includes("LoadState=not-found"))
        && fields.includes("ActiveState=inactive") && fields.includes("ControlGroup=")) return "stopped";
    if (!loaded || (owned && !fields.includes(`ControlGroup=${owned.group}`) && !fields.includes("ControlGroup="))) return;
    if (fields.includes("ActiveState=deactivating")) return "stopping";
    if (!owned || !fields.includes("ActiveState=active") || !fields.includes(`ControlGroup=${owned.group}`)) return;
    const id = Number(fields.find(field => field.startsWith("Job="))?.slice(4));
    if (!Number.isSafeInteger(id) || id <= 0) return;
    // The slice already reported a job. A lost lookup or a job that left the
    // queue requires a fresh unit snapshot to distinguish completion from cancellation.
    let job: unknown[] | undefined;
    try {
      const jobs = manager("busctl", ["--json=short", "call", "org.freedesktop.systemd1", "/org/freedesktop/systemd1",
        "org.freedesktop.systemd1.Manager", "ListJobs"]);
      if (!jobs) return "check-job";
      const reply = JSON.parse(jobs) as { type: unknown; data: unknown } | null;
      if (reply?.type !== "a(usssoo)" || !Array.isArray(reply.data) || !Array.isArray(reply.data[0])) return "check-job";
      job = reply.data[0].find(row => Array.isArray(row) && row[0] === id && row[1] === slice);
    } catch { return "check-job"; }
    if (!job) return "check-job";
    if (job[2] !== "stop") return;
    try { if (owned.populated() === 0) return "stopping"; }
    catch (error) { if ((error as NodeJS.ErrnoException).code === "ENOENT") return "stopping"; }
  } catch { return "unavailable"; }
  return undefined;
}

/** Follow another caller's stop without adding a job or waiting past the drain budget. */
export async function settleToolingSliceDeparture(slice: string, owned: OwnedSlice & { remaining: () => number }, spawn?: UserManagerSpawn): Promise<boolean> {
  let watching = false, stopping = false;
  while (owned.remaining() >= 1) {
    const state = toolingSliceDeparture(slice, spawn, owned);
    if (state === "stopped") return true;
    if (state === "stopping") stopping = true;
    if (state === "stopping" || state === "check-job") watching = true;
    // Once a job was seen, a missed answer cannot settle it.
    else if (state !== "unavailable" || !watching) return false;
    await yieldToEvents();
  }
  return stopping;
}

export function stopToolingSlice(slice: string, spawn?: UserManagerSpawn): void {
  toolingSlice({ NTS_TOOLING_SLICE: slice });
  let failure: string;
  try {
    const stopped = userManager("systemctl", ["stop", slice], cleanup, spawn);
    if (!stopped.error && stopped.status === 0) return;
    failure = userManagerFailure(stopped);
  } catch (error) {
    if (toolingSliceDeparture(slice, spawn) === "stopped") return;
    throw error;
  }
  if (toolingSliceDeparture(slice, spawn) === "stopped") return;
  throw new ToolingInstrumentError("tooling-cleanup", `tooling cleanup: could not stop ${slice}: ${failure}`);
}
