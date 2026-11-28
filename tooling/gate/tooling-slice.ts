// One tooling run owns this hierarchy, including services outside its process group.
import { spawnSync } from "node:child_process";
import { randomInt } from "node:crypto";
import { ToolingInstrumentError } from "./step-result.ts";
import { CPU_WEIGHT, RANK_SLICES, priorityOf, type Priority } from "./ranks.ts";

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

export function stopToolingSlice(slice: string): void {
  toolingSlice({ NTS_TOOLING_SLICE: slice });
  const stopped = spawnSync("systemctl", ["--user", "stop", slice], { encoding: "utf8" });
  if (stopped.status !== 0 && !stopped.stderr.includes(`Unit ${slice} not loaded.`)) {
    throw new ToolingInstrumentError("tooling-cleanup",`tooling cleanup: could not stop ${slice}: ${stopped.stderr || stopped.error?.message}`);
  }
}
