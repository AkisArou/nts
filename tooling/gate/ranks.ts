import { readFileSync, writeFileSync } from "node:fs";
// The machine's four ranks of work, highest first: the landing check, the
// full check's culprit probes and core runs advancing stale verified, an
// agent's own work, the full check's other runs. One table says what each rank
// gets from the kernel: the machine's line admits by this order (live-admission.ts), the
// OOM killer takes the lowest rank's work first, and the CPU scheduler shares
// contended time by the rank's weight.
//
// A rank travels in NTS_MEMORY_PRIORITY. The cgroup an nts job runs in is
// placed under `nts.slice` with its rank's CPUWeight (tooling-slice.ts's
// `toolingSliceArgs`, scopes/bound-slice.ts's `startBoundSlice` and
// `rankedScopeArgs`); a unit that only controls such work carries the same
// weight (the landing service and the full check's units).
// Weight shares a contended CPU; it never limits a run on an idle machine.
//
// A culprit search exists to restore `verified`, which every record,
// benchmark and later bisection waits on, so its probes outrank agents' work
// and stay below a landing. The full check's controller gives that rank to
// each probe run and to core runs that can advance verified when the oldest
// outstanding first-parent change has been unverified on main for over two
// hours since its landing: the rank ends with
// the run (full-check/service.ts). Within that bound, core runs keep the full
// check's rank, as do wide runs, records and benchmarks.

/** The rank a launcher's code gives the job it starts (`priorityOf`). */
export const PRIORITY_ENV = "NTS_MEMORY_PRIORITY";
/** Highest first. */
export const PRIORITIES = ["landing", "culprit-search", "agent", "full-check"] as const;
export type Priority = (typeof PRIORITIES)[number];

/** The rank `env` names (PRIORITY_ENV), else an agent's. */
export function priorityOf(env: NodeJS.ProcessEnv = process.env): Priority {
  const named = env[PRIORITY_ENV];
  if (named === undefined || named === "") return "agent";
  if (!(PRIORITIES as readonly string[]).includes(named)) throw new RangeError(`${PRIORITY_ENV}=${named} is not a priority; one of ${PRIORITIES.join(", ")}`);
  return named as Priority;
}

/**
 * Every holder of the machine's memory the kernel's OOM killer chooses
 * among, first killed first: the full check's ordinary work, agents' work, a
 * culprit search's or stale-verified core's, the full check's controller,
 * the interactive sessions (tmux, shells, Signalbox, agent harnesses), and a
 * landing's work last. The controller ranks above the work it starts, since
 * killing it ends every run it supervises (#1351: a global OOM took it as the
 * largest holder at the full check's score). A user unit cannot go below the
 * user manager's own 100 (it asks 0 and is given 100), so the landing check's
 * unit asks 100. A session the user manager starts in app.slice gets the
 * manager's DefaultOOMScoreAdjust, 200, and one started outside app.slice
 * sits at 0 and outlasts even a landing; nts sets no session's score. Since an
 * agent's shell may sit at 0, agents' work raises itself (`rankForOom`). A culprit-search run starts inside the full check's unit and
 * is placed at its own score by the controller's measurement (`placeForOom`),
 * which may lower a score as far as the manager's 100.
 */
export const OOM_HOLDERS = ["full-check", "agent", "culprit-search", "controller", "session", "landing"] as const;
export type OomHolder = (typeof OOM_HOLDERS)[number];
/** Each holder's `oom_score_adj`; one table, ordered by OOM_HOLDERS (ranks.test.ts checks the order). */
export const OOM_SCORES: Readonly<Record<OomHolder, number>> = {
  "full-check": 700, agent: 500, "culprit-search": 350, controller: 250, session: 200, landing: 100,
};
/** Each rank's work's score, from OOM_SCORES. */
export const OOM_SCORE: Readonly<Record<Priority, number>> =
  Object.fromEntries(PRIORITIES.map(rank => [rank, OOM_SCORES[rank]])) as Record<Priority, number>;

const oomScoreFile = (pid: number | "self" = "self"): string => `/proc/${pid}/oom_score_adj`;

/** The kernel adjustment of this process or a process identified by its unit's owner. */
export function readOomScore(pid?: number): number {
  return Number(readFileSync(oomScoreFile(pid), "utf8"));
}

export function oomScoreProperty(holder: OomHolder): string {
  return `OOMScoreAdjust=${OOM_SCORES[holder]}`;
}

/** Give a service's existing properties the OOM score of its actual placement. */
export function withOomScore(properties: readonly string[], rank: Priority): string[] {
  return [...properties.filter(property => !property.startsWith("OOMScoreAdjust=")), oomScoreProperty(rank)];
}

/**
 * The cgroup v2 `cpu.weight` of each rank's work. Siblings under `nts.slice`
 * share a saturated machine in proportion: a landing beside two agents' runs
 * gets 1000/1200 of it, an agent beside the full check 100/110. An agent's is
 * the kernel's default, so a cgroup that carries no rank (one made by older
 * code) ties with agents, never with a landing.
 */
export const CPU_WEIGHT: Readonly<Record<Priority, number>> = { landing: 1000, "culprit-search": 300, agent: 100, "full-check": 10 };

/** The parent under which every rank's work competes. */
export const RANK_SLICE = "nts.slice";

/**
 * Each rank's own slice under `nts.slice`, where every unit and run of that
 * rank is placed (tooling-slice.ts's `newToolingSlice` and `toolingSliceArgs`,
 * the landing service and the full check's units). Its
 * properties -- the rank's CPU weight, and the landing's MemoryLow -- are set
 * by one owner (rank-slices.ts). The rank's
 * weight therefore shares a contended CPU between ranks, not between runs.
 *
 * Each name is one slice component of the form every slice grammar since
 * #633 accepts (`[rtc]` and eight more), so a commit from before the rank
 * slices, measured by the full check, can name its run inside one
 * (full-check/measure.ts passes the rank's slice as its parent).
 */
export const RANK_SLICES: Readonly<Record<Priority, string>> = {
  landing: "nts-rlandings.slice", "culprit-search": "nts-rculprits.slice", agent: "nts-ragentjob.slice", "full-check": "nts-rbackgrnd.slice",
};

/** `nts.slice` and the rank slices: no run's, they last as long
 * as the user manager. */
export function rankHierarchySlice(slice:string):boolean{
  return slice===RANK_SLICE||Object.values(RANK_SLICES).includes(slice);
}

/** The rank whose slice holds `slice` (a slice unit name), or undefined outside every rank's slice. */
export function rankOfSlice(slice: string): Priority | undefined {
  return PRIORITIES.find(rank => slice === RANK_SLICES[rank] || slice.startsWith(RANK_SLICES[rank].slice(0, -6) + "-"));
}

const reportOom = (line: string): void => { process.stderr.write(line + "\n"); };

/**
 * Inside a ranked run the physical placement owns the OOM score. A fixture
 * can choose a different role for its private admission line, but that role
 * does not place its processes among the machine's jobs.
 */
export function oomRank(requested: Priority, report: (line: string) => void = reportOom, cgroup?: string): Priority {
  if (cgroup === undefined) {
    if (process.platform !== "linux") return requested;
    try { cgroup = readFileSync("/proc/self/cgroup", "utf8"); }
    catch (error) {
      report(`memory: cannot read the enclosing OOM rank: ${(error as Error).message}`);
      return requested;
    }
  }
  const hierarchy = cgroup.split("\n").find(line => line.startsWith("0::"));
  const components = hierarchy?.split("/") ?? [];
  const root = components.indexOf(RANK_SLICE);
  if (root < 0) return requested;
  const slices = components.slice(root + 1).filter(part => part.endsWith(".slice"));
  for (const slice of slices.toReversed()) {
    const rank = rankOfSlice(slice);
    if (rank !== undefined) return rank;
  }
  const outer = slices[0];
  if (outer?.startsWith("nts-r")) report(`memory: unrecognised OOM rank slice ${outer}; using requested rank ${requested}`);
  return requested;
}

/**
 * Raises this process's OOM score adjustment, which its children inherit,
 * to the enclosing run's rank or the rank of the new job. It says why it
 * could not, and the work runs all the same.
 */
export function rankForOom(priority: Priority, report: (line: string) => void = reportOom): Priority {
  const rank = oomRank(priority, report);
  adjustOom(rank, "raise", report);
  return rank;
}

type OomAdjustment = { read: () => string; write: (score: string) => void };
const ownOomAdjustment: OomAdjustment = {
  read: () => readFileSync(oomScoreFile(), "utf8"),
  write: value => writeFileSync(oomScoreFile(), value),
};

/** Place this process after it enters a different rank's scope. Only the
 * process's own adjustment changes. Rank slice protections belong to the landing service. */
export function placeScopedOom(caller: Priority, destination: Priority, score = ownOomAdjustment): void {
  const wanted = String(OOM_SCORE[destination]);
  const failures: string[] = [];
  let actual = "unavailable";
  try { score.write(wanted); }
  catch (error) { failures.push(`write refused: ${String(error)}`); }
  try { actual = score.read().trim(); }
  catch (error) { failures.push(`readback failed: ${String(error)}`); }
  if (failures.length > 0 || actual !== wanted) {
    const detail = failures.length > 0 ? `: ${failures.join(", ")}` : "";
    throw new Error(`cannot place scope OOM score from ${caller} to ${destination}: wanted ${wanted}, actual ${actual}${detail}`);
  }
}

/**
 * Sets this process's OOM score adjustment, which its children inherit, to
 * `priority`'s, lowering it where needed, for a launcher whose code places
 * the work it starts at a rank of its own: the full check's measurement
 * places a culprit-search probe, started inside the full check's units, at
 * the probe's own score. The kernel lets an unprivileged process lower its
 * score only as far as its manager's floor (the user manager's 100); below
 * that it says why, and the work runs at the score it has, which the OOM
 * killer reaches sooner, never later.
 */
export function placeForOom(priority: Priority, report: (line: string) => void = () => {}, score?: OomAdjustment): void {
  adjustOom(priority, "place", report, score);
}

/** The one owner of this process's OOM score: `raise` only ever raises it; `place` sets it exactly. */
function adjustOom(priority: Priority, how: "raise" | "place", report: (line: string) => void, score?: OomAdjustment): void {
  const wanted = OOM_SCORE[priority];
  try {
    const now = score ? Number(score.read()) : readOomScore();
    if (how === "raise" ? now < wanted : now !== wanted) {
      if (score) score.write(String(wanted)); else writeFileSync(oomScoreFile(), String(wanted));
    }
  } catch (error) {
    report(`memory: cannot ${how === "raise" ? "raise this process's OOM score to" : "place this process's OOM score at"} its ${priority} priority's ${wanted}: ${(error as Error).message}`);
  }
}
