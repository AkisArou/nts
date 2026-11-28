// The rank slices' kernel properties (ranks.ts's RANK_SLICES): one owner, so
// no launcher sets a slice it does not own. Each rank's slice carries its
// rank's CPU weight, so ranks share a contended CPU by weight. The landing's
// slice is protected from reclaim up to its measured p90 (MemoryLow), and
// `nts.slice` carries the same protection: the kernel caps a child's effective
// protection at its parent's (mm/memcontrol.c's effective_protection). The
// ancestors above `nts.slice` belong to the system manager; their MemoryLow is
// the owner's drop-in. Each lower rank's slice is reclaimed into swap before
// it may take the room a landing needs (MemoryHigh = MemTotal - p90 - floor).
//
// The properties are set with `systemctl --user set-property --runtime`, a
// drop-in the user manager keeps until reboot, whether the slice is running
// or not; the slices are not transient, so the hourly count never stops one.
// A slice is written only when its properties differ from what the manager
// holds, so each admission costs one read.
import { spawnSync } from "node:child_process";
import { CPU_WEIGHT, PRIORITIES, RANK_SLICE, RANK_SLICES } from "./ranks.ts";
import { START_FLOOR_BYTES } from "./live-admission.ts";

export type SliceProperties = { CPUWeight?: string; MemoryLow: string; MemoryHigh: string };

const MiB = 2 ** 20;
const mib = (bytes: number) => String(Math.ceil(Math.max(0, bytes) / MiB) * MiB);

/** What each rank slice, and `nts.slice`, should carry for a landing p90 of `landingP90Bytes` on a machine of `totalBytes`. */
export function rankSliceProperties(landingP90Bytes: number, totalBytes: number): Record<string, SliceProperties> {
  const low = mib(landingP90Bytes);
  const high = mib(Math.max(START_FLOOR_BYTES, totalBytes - landingP90Bytes - START_FLOOR_BYTES));
  const properties: Record<string, SliceProperties> = { [RANK_SLICE]: { MemoryLow: low, MemoryHigh: "infinity" } };
  for (const rank of PRIORITIES) properties[RANK_SLICES[rank]] = rank === "landing"
    ? { CPUWeight: String(CPU_WEIGHT[rank]), MemoryLow: low, MemoryHigh: "infinity" }
    : { CPUWeight: String(CPU_WEIGHT[rank]), MemoryLow: "0", MemoryHigh: high };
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
 * Sets the rank slices' properties for a landing p90 of `landingP90Bytes`.
 * Returns the units it changed. A failure is named and thrown: the caller
 * reports it and admits on, since the slices still hold their last values.
 */
export function ensureRankSlices(landingP90Bytes: number, totalBytes: number, run: Run = systemctl): string[] {
  const wanted = rankSliceProperties(landingP90Bytes, totalBytes), units = Object.keys(wanted);
  const shown = run(["show", "--property=Id,CPUWeight,MemoryLow,MemoryHigh", ...units]);
  if (shown.status !== 0) throw new Error(`systemctl show of the rank slices failed: ${shown.stderr.trim()}`);
  const changes = sliceChanges(wanted, parseShown(shown.stdout, units));
  for (const [unit, assignments] of changes) {
    const set = run(["set-property", "--runtime", unit, ...assignments]);
    if (set.status !== 0) throw new Error(`systemctl set-property ${unit} ${assignments.join(" ")} failed: ${set.stderr.trim()}`);
  }
  return [...changes.keys()];
}

/** How long a process trusts the rank slices to keep what it last set, before it reads them again. */
export const RANK_SLICES_KEPT_MS = 10 * 60_000;
let kept: { landingP90Bytes: number; totalBytes: number; at: number } | undefined;

/**
 * `ensureRankSlices`, once per process for the same landing p90 and machine
 * until RANK_SLICES_KEPT_MS have passed on the caller's monotonic clock (`now`, HostObservations): a gate run admits each step start,
 * and must not wait on the user manager each time. Null when it trusted
 * what it set before; else the units it changed.
 */
export function keepRankSlices(landingP90Bytes: number, totalBytes: number, now: number,
  ensure: (landingP90Bytes: number, totalBytes: number) => string[] = ensureRankSlices): string[] | null {
  if (kept && kept.landingP90Bytes === landingP90Bytes && kept.totalBytes === totalBytes && now - kept.at < RANK_SLICES_KEPT_MS) return null;
  const changed = ensure(landingP90Bytes, totalBytes);
  kept = { landingP90Bytes, totalBytes, at: now };
  return changed;
}
