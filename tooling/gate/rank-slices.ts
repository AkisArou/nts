// The rank slices' kernel properties (ranks.ts's RANK_SLICES), with exactly
// one writer: the landing service (landing/service.ts), which runs main's
// code. Admission in a worker tree only reads the kernel and the line: no
// other module may reach a slice's properties (the test-host audit's
// rank-slice writer rule). Each rank's slice carries its rank's CPU weight, so
// ranks share a contended CPU by weight.
//
// **The landing's protection exists only while a landing runs.** The service
// raises it, to the landing p90, before a landing's first job starts, and
// releases it to zero whenever nothing is checking: at the idle point, during a
// disk wait, and on any other way out of the drain (service.ts's protectLanding
// and releaseLanding). The landing's slice and
// `nts.slice` carry the same MemoryLow: the kernel caps a child's effective
// protection at its parent's (mm/memcontrol.c's effective_protection). The
// cgroup hierarchy is mounted with memory_recursiveprot, so `nts.slice`'s
// protection that the landing does not claim -- the p90 less what the landing
// holds -- is shared by the other ranks' slices in proportion to what they
// hold. Kept on with no landing running, that spread protected about 12 GiB
// of agents' and the full check's memory from reclaim, and on 2026-12-03 the
// kernel's OOM reports named exactly that ("low protection 12582912kB") at
// every global OOM (#1351). While a landing runs the spread remains, shrinking
// as the landing grows, and ends with it. The ancestors above `nts.slice`
// belong to the system manager; their MemoryLow is the owner's drop-in. No rank
// carries a MemoryHigh: under pressure the kernel already reclaims the lower
// ranks before the protected landing, while a fixed cap throttled every agent
// job and full-check run into swap with no landing running (2026-11-28: a
// 10.24 GiB cap stalled the machine and turned a core run red).
//
// The properties are set with `systemctl --user set-property`, a persistent
// drop-in the user manager keeps across a reboot, whether the slice is
// running or not; the slices are not transient, so the hourly count never
// stops one. A service that stops mid-landing therefore leaves the landing
// protected until a later drain finds nothing checking. Release also zeros
// any runtime MemoryLow left by an older admission process (tooling from
// before 2026-12-03, such as a historical benchmark count, raised it there)
// and verifies the manager, kernel and both control layers after the writes.
// A protection raised with no landing checking does not wait for the next
// landing: the machine's line wakes the service to release it
// (release-wake.ts).
import { spawnSync } from "node:child_process";
import { CgroupObservations, isCgroupDeparture, parseMemoryProtection } from "./host-observations.ts";
import { rankMemoryLowDropIns, type RankMemoryLowDropIn } from "./rank-slice-drop-ins.ts";
import { CPU_WEIGHT, PRIORITIES, RANK_SLICE, RANK_SLICES } from "./ranks.ts";

export type SliceProperties = { CPUWeight?: string; MemoryLow: string; MemoryHigh: string };

const MiB = 2 ** 20;
const mib = (bytes: number) => String(Math.ceil(Math.max(0, bytes) / MiB) * MiB);

/**
 * What each rank slice, and `nts.slice`, should carry when the landing is
 * protected for `landingProtectionBytes`: its p90 while a landing runs, zero
 * while none does.
 */
export function rankSliceProperties(landingProtectionBytes: number): Record<string, SliceProperties> {
  const low = mib(landingProtectionBytes);
  const properties: Record<string, SliceProperties> = { [RANK_SLICE]: { MemoryLow: low, MemoryHigh: "infinity" } };
  for (const rank of PRIORITIES) properties[RANK_SLICES[rank]] = rank === "landing"
    ? { CPUWeight: String(CPU_WEIGHT[rank]), MemoryLow: low, MemoryHigh: "infinity" }
    : { CPUWeight: String(CPU_WEIGHT[rank]), MemoryLow: "0", MemoryHigh: "infinity" };
  return properties;
}

/** `systemctl show` blocks for `units`, parsed: unit -> property -> value. */
export function parseShown(text: string, units: readonly string[]): Map<string, Map<string, string>> {
  const blocks = text.split(/\n\n+/).map(block => new Map(block.split("\n").filter(Boolean).map(line => {
    const at = line.indexOf("="); return [line.slice(0, at), line.slice(at + 1)] as [string, string];
  })));
  const shown = new Map<string, Map<string, string>>();
  for (const block of blocks) { const id = block.get("Id"); if (id && units.includes(id)) shown.set(id, block); }
  return shown;
}

/** The `set-property` assignments that make `shown` carry `wanted`; empty when it already does. */
export function sliceChanges(wanted: Record<string, SliceProperties>, shown: ReadonlyMap<string, ReadonlyMap<string, string>>): Map<string, string[]> {
  const changes = new Map<string, string[]>();
  for (const [unit, properties] of Object.entries(wanted)) {
    const now = shown.get(unit);
    const differ = Object.entries(properties).filter(([name, value]) => now?.get(name) !== value).map(([name, value]) => `${name}=${value}`);
    if (differ.length) changes.set(unit, differ);
  }
  return changes;
}

type Run = (args: string[]) => { status: number | null; stdout: string; stderr: string };
const systemctl: Run = args => {
  const result = spawnSync("systemctl", ["--user", ...args], { encoding: "utf8", timeout: 30_000 });
  return { status: result.error ? null : result.status, stdout: result.stdout ?? "", stderr: result.stderr || result.error?.message || "" };
};

/**
 * Sets the rank slices' properties for a landing protection of
 * `landingProtectionBytes` (rankSliceProperties). Returns the units it
 * changed. Attempt both control layers even if one write fails.
 */
export function reconcileRankSlices(landingProtectionBytes: number, run: Run, dropIns: (unit: string) => RankMemoryLowDropIn[],
  kernelLow: (group: string) => number): string[] {
  const wanted = rankSliceProperties(landingProtectionBytes), units = Object.keys(wanted);
  const changed = new Set<string>();
  const readSlices = () => {
    const reply = run(["show", "--property=Id,CPUWeight,MemoryLow,MemoryHigh,ControlGroup", ...units]);
    if (reply.status !== 0) throw new Error(`systemctl show of the rank slices failed: ${reply.stderr.trim()}`);
    return parseShown(reply.stdout, units);
  };
  const apply = (shown: ReturnType<typeof readSlices>) => {
    const changes = sliceChanges(wanted, shown), failures: string[] = [];
    const set = (unit: string, args: string[], runtime?: RankMemoryLowDropIn) => {
      const reply = run(args);
      if (reply.status === 0) changed.add(unit);
      else failures.push(`systemctl ${args.join(" ")}${runtime ? ` (${runtime.path})` : ""} failed: ${reply.stderr.trim()}`);
    };
    for (const [unit, properties] of Object.entries(wanted)) {
      const assignments = changes.get(unit) ?? [];
      let layers: RankMemoryLowDropIn[] = [];
      try { layers = dropIns(unit); }
      catch (error) { failures.push(`${unit}: ${error instanceof Error ? error.message : String(error)}`); }
      const persistent = layers.find(layer => layer.layer === "persistent");
      const runtime = layers.find(layer => layer.layer === "runtime");
      const memoryLow = `MemoryLow=${properties.MemoryLow}`;
      if ((persistent || runtime) && persistent?.value !== properties.MemoryLow && !assignments.includes(memoryLow)) assignments.push(memoryLow);
      if (assignments.length) set(unit, ["set-property", unit, ...assignments]);
      // The runtime layer is only ever released, to a literal zero: a raise
      // there is tooling's from before 2026-12-03 (rank-slice-writers.ts).
      if (landingProtectionBytes === 0 && runtime && runtime.value !== "0") set(unit, ["set-property", "--runtime", unit, "MemoryLow=0"], runtime);
    }
    if (failures.length) throw new Error(failures.join("; "));
  };
  const raised = (shown: ReturnType<typeof readSlices>) => {
    const problems: string[] = [];
    for (const unit of units) {
      const properties = shown.get(unit);
      const low = properties?.get("MemoryLow");
      if (low !== "0") problems.push(`${unit} manager MemoryLow=${low ?? "unread"}`);
      for (const { layer, path, value } of dropIns(unit)) {
        if (value !== "0") problems.push(`${layer} drop-in ${path} has MemoryLow=${value}`);
      }
      const group = properties?.get("ControlGroup");
      if (group) {
        const bytes = kernelLow(group);
        if (bytes !== 0) problems.push(`${group}/memory.low=${bytes}`);
      }
    }
    return problems;
  };

  apply(readSlices());
  if (landingProtectionBytes === 0) {
    const readback = readSlices();
    if (raised(readback).length) {
      // An older writer can finish during our setters. Reconcile once more
      // from fresh state and report any protection that still survives.
      apply(readback);
      const problems = raised(readSlices());
      if (problems.length) throw new Error(`rank slice release did not settle: ${problems.join("; ")}`);
    }
  }
  return [...changed];
}

/** The landing service's write capability. Fixtures use reconcileRankSlices with their own effects. */
export function ensureRankSlices(landingProtectionBytes: number): string[] {
  const cgroups = new CgroupObservations();
  return reconcileRankSlices(landingProtectionBytes, systemctl, rankMemoryLowDropIns, group => {
    cgroups.listed([group]);
    try { return parseMemoryProtection(cgroups.text(group, "memory.low")); }
    catch (error) { if (isCgroupDeparture(error, group)) return 0; throw error; }
  });
}
