// Where the landing's protection is raised, layer by layer. The landing
// service is its one writer (rank-slices.ts); this module only reads. Both
// the machine line's release wake (release-wake.ts, through live-admission.ts)
// and `admit.ts --status` name a protection raised with no landing running
// from this one reading, so they name the same layers.
//
// A raise lives in four places, and any one of them nonzero on `nts.slice`
// or the landing's slice is a raise:
//   - the persistent and the runtime control drop-in (rank-slice-drop-ins.ts);
//   - the kernel's memory.low of the slice's cgroup, where the cgroup exists;
//   - the manager's MemoryLow, what `systemctl show` reports.
// The kernel alone is not enough: before a landing's first run on a manager,
// a lower rank's scope activates `nts.slice` but not the landing's slice, and
// a raise then lands on the parent's cgroup and on the child's drop-in while
// the child's cgroup, which admission reads for its room, does not exist.
// Room accounting stays with the kernel (live-admission.ts).
//
// The first three are files, read in place. The manager is a bus call that
// can take the infrastructure bound to answer, so only `admit.ts --status`
// asks it; the machine line reads the files alone and never waits on the
// manager. A manager value with neither a drop-in nor an existing cgroup
// behind it protects nothing yet, and its cgroup's value is read once it does.
import { dirname } from "node:path";
import type { HostObservations } from "./host-observations.ts";
import { INFRASTRUCTURE_PROBE_BOUND_MS } from "./infrastructure-probe.ts";
import { rankMemoryLowDropIns } from "./rank-slice-drop-ins.ts";
import { RANK_SLICE, RANK_SLICES } from "./ranks.ts";
import { userManager, userManagerFailure } from "./user-manager.ts";

/** The slices whose protection is the landing's: the landing's own and its parent's. */
export const PROTECTED_SLICES: readonly string[] = [RANK_SLICE, RANK_SLICES.landing];

export type ProtectionLayer = {
  unit: string;
  layer: "manager" | "persistent" | "runtime" | "kernel";
  /** The drop-in's path or the kernel's cgroup; the unit for the manager. */
  where: string;
  value: string;
};
export type ProtectionLayers = { raised: ProtectionLayer[]; unread: string[] };

/** What the manager shows of `units`: unit -> property -> value. Throws when it cannot be read. */
export type ManagerShow = (units: readonly string[], properties: readonly string[]) => ReadonlyMap<string, ReadonlyMap<string, string>>;

/** `systemctl --user show` blocks, parsed: unit -> property -> value. */
export function parseManagerShow(text: string, units: readonly string[]): Map<string, Map<string, string>> {
  const shown = new Map<string, Map<string, string>>();
  for (const block of text.split(/\n\n+/)) {
    const properties = new Map(block.split("\n").filter(Boolean).map(line => {
      const at = line.indexOf("="); return [line.slice(0, at), line.slice(at + 1)] as [string, string];
    }));
    const id = properties.get("Id");
    if (id && units.includes(id)) shown.set(id, properties);
  }
  return shown;
}

/** The machine's user manager, read with the infrastructure bound. */
export const userManagerShow: ManagerShow = (units, properties) => {
  const reply = userManager("systemctl", ["show", `--property=${["Id", ...properties].join(",")}`, ...units],
    { phase: "tooling-setup", timeoutMs: INFRASTRUCTURE_PROBE_BOUND_MS });
  if (reply.status !== 0) throw new Error(`systemctl show ${units.join(" ")}: ${userManagerFailure(reply)}`);
  return parseManagerShow(reply.stdout, units);
};

const raisedValue = (value: string | undefined) => value !== undefined && value !== "" && value !== "0";

/** The cgroups of the protected slices, by unit, below the line's own manager (live-admission.ts's `protectedGroups`). */
export type ProtectedGroups = Readonly<Record<string, string>>;

/**
 * Every layer that holds a nonzero MemoryLow on the landing's slices, and what
 * could not be read. Drop-ins come from `env`'s control layers, the kernel
 * through `host` for each of `groups` that exists, and the manager from
 * `show` only when it is given.
 */
export function landingProtectionLayers(host: Pick<HostObservations, "cgroupChildren" | "cgroupMemoryLow">, env: NodeJS.ProcessEnv,
  groups: ProtectedGroups, show?: ManagerShow): ProtectionLayers {
  const raised: ProtectionLayer[] = [], unread: string[] = [];
  const reason = (error: unknown) => error instanceof Error ? error.message : String(error);
  let shown: ReadonlyMap<string, ReadonlyMap<string, string>> | null = null;
  if (show) {
    try { shown = show(PROTECTED_SLICES, ["MemoryLow"]); }
    catch (error) { unread.push(`manager: ${reason(error)}`); }
  }
  // A slice's cgroup below one that does not exist does not exist either.
  const absent = new Set<string>();
  for (const unit of PROTECTED_SLICES) {
    if (shown) {
      const low = shown.get(unit)?.get("MemoryLow");
      if (low === undefined) unread.push(`manager: ${unit} not shown`);
      else if (raisedValue(low)) raised.push({ unit, layer: "manager", where: unit, value: low });
    }
    try {
      for (const { layer, path, value } of rankMemoryLowDropIns(unit, env))
        if (raisedValue(value)) raised.push({ unit, layer, where: path, value });
    } catch (error) { unread.push(`${unit} drop-ins: ${reason(error)}`); }
    const group = groups[unit];
    if (group === undefined) { unread.push(`${unit}: no cgroup given`); continue; }
    if (absent.has(dirname(group))) { absent.add(group); continue; }
    try {
      if (!host.cgroupChildren(dirname(group)).includes(group)) { absent.add(group); continue; }
      const bytes = host.cgroupMemoryLow(group);
      if (bytes !== 0) raised.push({ unit, layer: "kernel", where: group, value: String(bytes) });
    } catch (error) { unread.push(`${group}/memory.low: ${reason(error)}`); }
  }
  return { raised, unread };
}

/** A layer as a person reads it. */
export const describeLayer = ({ unit, layer, where, value }: ProtectionLayer) =>
  layer === "manager" ? `manager ${unit} MemoryLow=${value}`
  : layer === "kernel" ? `kernel ${where}/memory.low=${value}`
  : `${layer} drop-in ${where} (MemoryLow=${value})`;
