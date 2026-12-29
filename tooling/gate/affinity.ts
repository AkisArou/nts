import {toolingSlice,toolingSliceArgs,unitComponent} from "./tooling-slice.ts";
import {requireOwnUnit} from "./scopes/bound-slice.ts";
import {RANK_SLICES,type Priority} from "./ranks.ts";
import {temporaryScopeBinding} from "./run-temporary-receipt.ts";
// CPUs 4 and 5 are the two threads of the physical P-core reserved for
// measurement. Restrict a gate's inherited set; never broaden an E-core job.
import { readFileSync } from "node:fs";
import { dirname } from "node:path";

export const MEASUREMENT_CPUS = [4, 5];

export function cpuList(list: string): number[] {
  const result = new Set<number>();
  for (const part of list.trim().split(",")) {
    if (!/^\d+(?:-\d+)?$/.test(part)) throw new Error(`invalid CPU list: ${list}`);
    const [lower, upper] = part.split("-");
    if (lower === undefined) throw new Error(`invalid CPU range: ${part}`);
    const first = Number(lower), last = Number(upper ?? lower);
    if (last < first || last > 1048575) throw new Error(`invalid CPU range: ${part}`);
    for (let cpu = first; cpu <= last; cpu++) result.add(cpu);
  }
  return [...result].sort((a, b) => a - b);
}

export function formatCpus(cpus: number[]): string {
  const parts: string[] = [];
  const sorted = [...new Set(cpus)].sort((a, b) => a - b);
  for (let i = 0; i < sorted.length; i++) {
    const first = sorted[i];
    if (first === undefined) throw new Error("missing CPU in sorted affinity list");
    let last = first;
    while (sorted[i + 1] === last + 1) { i++; last++; }
    parts.push(first === last ? String(first) : `${first}-${last}`);
  }
  return parts.join(",");
}

export function gateCpus(inherited: string): string {
  const cpus = cpuList(inherited).filter((cpu) => !MEASUREMENT_CPUS.includes(cpu));
  if (cpus.length === 0) throw new Error("gate has no CPUs outside the reserved measurement core (4-5)");
  return formatCpus(cpus);
}

/** A tool's preferred default cannot escape the caller's restriction. */
export function defaultCpus(preferred: string, inherited: string): string {
  const allowed = new Set(cpuList(inherited));
  const cpus = cpuList(preferred).filter((cpu) => allowed.has(cpu));
  if (cpus.length === 0) throw new Error(`default CPUs ${preferred} have no intersection with inherited CPUs ${inherited}`);
  return formatCpus(cpus);
}

/** The performance cores the kernel names on a hybrid part. A machine whose
 * cores are all the same has no such file: undefined. */
export function performanceCpus(): string | undefined {
  try { return readFileSync("/sys/devices/cpu_core/cpus", "utf8").trim(); }
  catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined;
    throw error;
  }
}

/** Where a count runs by default: the performance cores its caller may use,
 * or any such core where all are the same, and never the reserved pair. */
export function countingCpus(inherited: string, performance = performanceCpus()): string {
  return defaultCpus(performance ?? inherited, gateCpus(inherited));
}

export function inheritedCpus(pid: number = process.pid): string {
  const status = readFileSync(`/proc/${pid}/status`, "utf8");
  const list = /^Cpus_allowed_list:\s*(.+)$/m.exec(status)?.[1];
  if (!list) throw new Error(`no allowed CPU list for process ${pid}`);
  return list.trim();
}

export function cpuSubset(actual: string, ceiling: string): boolean {
  const allowed = new Set(cpuList(ceiling));
  return cpuList(actual).every((cpu) => allowed.has(cpu));
}

function cgroupPath(pid: number): string {
  const path = /^0::(.*)$/m.exec(readFileSync(`/proc/${pid}/cgroup`, "utf8"))?.[1];
  if (!path?.startsWith("/")) throw new Error("no unified cgroup path");
  return path;
}

function effectiveGroupCeiling(group: string): string | undefined {
  let directory = "/sys/fs/cgroup" + group;
  // The controller may be enabled only at an ancestor. Its ceiling still
  // bounds this process; a sched_setaffinity mask does not.
  while (directory.startsWith("/sys/fs/cgroup")) {
    try {
      const cpus = readFileSync(directory + "/cpuset.cpus.effective", "utf8").trim();
      if (cpus) return cpus;
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
    }
    directory = dirname(directory);
  }
  return undefined;
}

export function effectiveCeiling(pid: number = process.pid): string | undefined {
  return effectiveGroupCeiling(cgroupPath(pid));
}

export function verifyCeiling(expected: string, pid: number = process.pid): boolean {
  const actual = effectiveCeiling(pid);
  return actual !== undefined && cpuSubset(actual, expected);
}

function cpusetDelegated(pid: number): boolean {
  const manager = /^(.*\/user@\d+\.service)(?:\/|$)/.exec(cgroupPath(pid))?.[1];
  if (!manager) return false;
  return readFileSync(`/sys/fs/cgroup${manager}/cgroup.controllers`, "utf8").trim().split(/\s+/).includes("cpuset");
}

/**
 * Where a gate command's scope goes, and at which rank (ranks.ts): inside
 * `env`'s tooling slice when it names one, else among every rank's work at
 * `rank`'s CPU weight. The launcher's code names both; nothing defaults.
 */
export type Placement = { rank: Priority; env: NodeJS.ProcessEnv; parentGroup?: string };

/** Scope entry retains the launcher's cwd, environment and descriptors.
 * Bind and order it to that unit before any of those reach a sibling cgroup. */
export function scopeArgs(cpus: string | undefined, placement: Placement, boundTo: string): string[] {
  const unit=`nts-${unitComponent('s')}.scope`;
  const binding=temporaryScopeBinding(unit,boundTo,{slice:toolingSlice(placement.env)??RANK_SLICES[placement.rank],env:placement.env});
  return ["--user", "--scope", ...toolingSliceArgs(placement.env, placement.rank), "--quiet", "--collect", "--no-ask-password", "--expand-environment=no",
    `--unit=${unit}`,
    ...(cpus ? [`--property=AllowedCPUs=${cpus}`] : []),
    ...binding, "--"];
}

import {infrastructureProbe,type InfrastructureProbe} from "./infrastructure-probe.ts";
import {ToolingInstrumentError} from "./step-result.ts";

type Scope = { kind: "scope" | "inherited-cpuset" | "best-effort"; reason: string };

/** Selection happens before work starts. A failed gate is never a probe. */
export function selectScope(cpus: string, ceiling: string | undefined, delegated: boolean, probe: () => { ok: boolean; reason: string }): Scope {
  if (ceiling && cpuSubset(ceiling, cpus)) return { kind: "inherited-cpuset", reason: `effective cpuset ${ceiling}` };
  if (!delegated) return { kind: "best-effort", reason: "cpuset is not delegated to this user manager" };
  const checked = probe();
  return { kind: checked.ok ? "scope" : "best-effort", reason: checked.reason };
}

export function gateScope(cpus: string, placement: Placement, pid: number = process.pid, probe:InfrastructureProbe=infrastructureProbe): Scope {
  try {
    // A scope entered under a sibling can inherit only that destination's ceiling.
    const ceiling = placement.parentGroup === undefined ? effectiveCeiling(pid) : effectiveGroupCeiling(placement.parentGroup);
    return selectScope(cpus, ceiling, cpusetDelegated(pid), () => {
      const online = readFileSync("/sys/devices/system/cpu/online", "utf8").trim();
      // Deliberately widen inside the proposed scope. Only a kernel ceiling
      // can keep this grandchild inside cpus. It runs no gate work.
      const owner=requireOwnUnit('0::'+cgroupPath(pid));
      const result = probe({purpose:"verify the cpuset ceiling by widening",command:"systemd-run",args:[...scopeArgs(cpus, placement, owner), "taskset", "-c", online, process.execPath, "-e",
        'process.stdout.write(require("node:fs").readFileSync("/proc/self/status","utf8").match(/^Cpus_allowed_list:\\s*(.+)$/m)[1])'],exits:'classify'});
      const mask = result.stdout?.trim();
      const ok = result.status === 0 && !!mask && cpuSubset(mask, cpus);
      const reason = ok ? `widening probe bounded to ${mask}` : `scope probe failed (${result.status}): ${result.stderr?.trim() || `allowed ${mask || "unknown"}`}`;
      return { ok, reason: reason.replace(/\s+/g, " ").slice(0, 400) };
    });
  } catch (error) {
    if(error instanceof ToolingInstrumentError)throw error;
    return { kind: "best-effort", reason: `cannot establish cpuset ceiling: ${error instanceof Error ? error.message : error}` };
  }
}

/** A gate command off CPUs 4-5: in a cpuset scope placed by `placement` where cpuset is delegated, else under taskset. */
export function gateCommand(command: string, args: string[], placement: Placement): { command: string; args: string[]; cpus: string | null; mechanism: string } {
  if (process.platform !== "linux") return { command, args, cpus: null, mechanism: "host affinity (not Linux)" };
  const cpus = gateCpus(inheritedCpus());
  const scope = gateScope(cpus, placement);
  const pinned = ["-c", cpus, command, ...args];
  return scope.kind === "scope"
    ? { command: "systemd-run", args: [...scopeArgs(cpus, placement, requireOwnUnit()), "taskset", ...pinned], cpus, mechanism: `cpuset scope; ${scope.reason}` }
    : { command: "taskset", args: pinned, cpus, mechanism: `${scope.kind}; ${scope.reason}` };
}

