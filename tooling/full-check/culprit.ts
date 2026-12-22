// The culprit search: the first red commit among those since a part's last
// green run, found by bisection over main's first parents, and proved before
// anything is reverted.
//
//   - Only the commits whose own change reaches a red step by the owed rules
//     are bisected (`Main.reach`, one question of the whole range); when
//     reach is unknown every commit is kept.
//   - Each candidate is measured on the clean line: with every known culprit
//     that reaches the red steps, found at or before it and not yet reverted
//     by it, reverted on top (in the object store), so one culprit cannot hide
//     another behind it. A culprit is known from a revert of it in the range
//     and from the service's record of the reverts it has submitted that have
//     not landed yet. A culprit whose revert could not be made is never on a
//     line: the service awaits its fix forward and searches none of its own
//     failures (`aim`).
//   - When a line cannot be built (a revert does not apply), the search stops
//     there ("blocked"); it never measures around a culprit it cannot take
//     out, which on 2026-11-26/27 named one innocent commit after another.
//   - A culprit stands only once proved: red at C and green at C's first
//     parent, each on its line, with the same steps, both measured fresh. A
//     parent that is red too with commits the reach filter dropped between it
//     and the last kept green commit sends the search through that full
//     first-parent range, and a culprit found there is reported as a commit
//     the owed rules missed (`dropped`). A parent red with nothing dropped is
//     the machine or the world, not a commit: the search holds.
//
// Observations guard the verdict, because a revert of a good commit costs more
// than a red that waits for the next run:
//   - pin main before the first probe and measure it as-is. A red result
//     selects the historical range and holds it through proof. A green
//     result ends the search at that pin. The next full core checks current
//     main; observations are retained per step within the search;
//   - the tip is measured again, on its line: green means the red is
//     explained (their reverts are on the way) or did not repeat (flaky), and
//     nothing is reverted;
//   - a candidate whose steps did not complete is skipped, as `git bisect
//     skip` does, and a culprit hidden among skipped candidates is reported as
//     a range. Skipped candidates between the bounds are taken as one block,
//     and the next probe is the middle of the larger open gap beside it
//     (`nextProbe`), so a run of unmeasurable commits costs a logarithmic
//     number of probes.

import { createHash } from "node:crypto";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { moduleClosure } from "../gate/module-closure.ts";
import { installationCatalogTrust } from "../inputs/dependency-inputs.ts";
import { sharedCheckout } from "../landing/git.ts";
import { NATIVE_COUNTS } from "./counts.ts";
import { RevertExecutionError, type Git } from "./git.ts";

/** Counts compare candidate artifacts using the controller's measurement code.
 * The other steps test the candidate's own rules, fixtures and tooling. */
export function probeInstruments(steps: readonly string[], controller: string | undefined) {
  const counts = controller !== undefined && steps.includes(NATIVE_COUNTS);
  return {
    candidate: counts ? steps.filter(step => step !== NATIVE_COUNTS) : steps,
    counts: counts ? [NATIVE_COUNTS] : [],
  };
}

export type CountInstrument = { files: [path: string, blob: string][]; buildRecipe: string };
export type CountProbeIdentity = { instrument: CountInstrument; snapshot: string; approvals?: string };

/** Read the declared closure on the controller's pinned source, then identify its committed bytes. */
export function countInstrumentAt(git: Git, controller: string, source: string): CountInstrument {
  if (git.run(["-C", source, "rev-parse", "HEAD"]) !== controller)
    throw Error(`count instrument source ${source} is not at ${controller}`);
  const dependencyCatalog = existsSync(join(source, "pnpm-lock.yaml"))
    ? installationCatalogTrust(sharedCheckout(source), source, git.env) : null;
  const files = moduleClosure(["tooling/bench/native-counts.ts", "tooling/bench/count-driver.ts"],
    { sourceRoot: source, dependencyCatalog, unavailableInputs: "refuse" });
  const tree = new Map<string, string>();
  for (const row of git.output(["ls-tree", "-r", "-z", controller]).split("\0")) {
    const match = /^\d+ blob ([0-9a-f]+)\t([\s\S]+)$/.exec(row);
    if (match) tree.set(match[2]!, match[1]!);
  }
  return {
    files: files.map(path => {
      const blob = tree.get(path);
      if (!blob) throw Error(`count instrument input ${path} has no blob at ${controller}`);
      return [path, blob];
    }),
    buildRecipe: createHash("sha256").update(git.output(["show", `${controller}:tooling/gate/build.ts`])).digest("hex"),
  };
}

/** Hash the pinned instrument's declared inputs in path order. */
export function countInstrumentKey({ files, buildRecipe }: CountInstrument): string {
  return JSON.stringify([createHash("sha256").update(JSON.stringify(files)).digest("hex"), buildRecipe]);
}

/** Native-count verdicts bind the instrument, base and any approval policy. */
export function countProbeKey(instrument: string, snapshot: string, approvals?: string): string {
  return JSON.stringify(approvals === undefined ? [instrument, snapshot] : [instrument, snapshot, approvals]);
}

export function changedCountInputs(before: CountProbeIdentity, after: CountProbeIdentity): string[] {
  const oldFiles = new Map(before.instrument.files), newFiles = new Map(after.instrument.files);
  const changed = [...new Set([...oldFiles.keys(), ...newFiles.keys()])].sort().find(path => oldFiles.get(path) !== newFiles.get(path));
  return [
    ...(changed ? [`count instrument input ${changed} changed`] : []),
    ...(before.instrument.buildRecipe !== after.instrument.buildRecipe ? ["count build recipe tooling/gate/build.ts changed"] : []),
    ...(before.snapshot !== after.snapshot ? ["verified count snapshot changed"] : []),
    ...(before.approvals !== after.approvals ? ["count approval policy changed"] : []),
  ];
}

/** `blocked`: the line could not be built, because `blockedBy`'s revert does not apply; nothing was run. */
export type ProbeVerdict = "red" | "green" | "skip" | "blocked" | "held";

/** One measurement: a base commit with culprits reverted on top, on some steps. */
export type Probe = {
  base: string;
  reverts: string[];
  steps: string[];
  verdict: ProbeVerdict;
  failed: string[];
  run: string;
  /** Source runs when this verdict was assembled from individual step observations. */
  stepRuns?: Record<string, string>;
  reason?: string;
  blockedBy?: string;
  /** The step-owned canonical regression detail; absence is unknown. */
  failures?: Record<string, string[]>;
  /**
   * Per step, the identity rows of subjects the run named and did not
   * measure (an interop project skipped for an unreachable machine), or a
   * kind-only row for unmeasured rust-inputs coverage paths.
   */
  unmeasuredSubjects?: Record<string, string[]>;
  /** Steps with no verdict in a probe that also failed another step. */
  unmeasured?: string[];
  /** Steps that completed PASS in this probe's own run (not reused), when it is red or skipped. */
  passed?: string[];
  /**
   * A skip's measurement contract: line, revert scope, steps, count key and
   * tooling files. A saved skip replays only under the same contract.
   */
  contract?: string;
  /** Passing steps in a completed green measurement, before judging search targets.
   * A narrowed tooling run lists the measured files under their names in the red run. */
  greenCoverage?: { steps: string[]; tooling?: string[] };
};

export function probeStepRun(probe: Pick<Probe, "run" | "stepRuns">, step: string): string {
  return probe.stepRuns?.[step] ?? probe.run;
}

type StepProbeRequest = [base: string, reverts: string[], steps: string[], fresh: boolean];
type ProbeRequest = [...StepProbeRequest, tooling?: readonly string[], blockers?: readonly string[]];
export type Measure = (...args: ProbeRequest) => Probe;
type ProbeFlow<T> = Generator<ProbeRequest, T, Probe>;

export type SearchInput = {
  /** The main tip pinned at search entry, for replay after handoff. */
  start?: string;
  /** The last commit the part was green at. */
  good: string;
  /** The first-parent commits after `good`, oldest first; the last is the red tip. */
  candidates: string[];
  /** The steps the tip's run failed. */
  steps: string[];
  /** The original red run's step-owned identities; absent detail cannot extend its range. */
  failures?: Record<string, string[]>;
  /** Every member of the service's pending reverts, selectable by its own reach. */
  pending: string[];
  /** Culprits the range itself reverts: culprit -> its first revert in the range. */
  reverted: Map<string, string>;
  /**
   * step -> the failure identities the search is aimed at (`aim`): a probe
   * whose failures of that step are all outside them is green for this
   * search, since they belong to a culprit whose fix forward is awaited.
   */
  targets?: Record<string, string[]>;
  /**
   * The other names the red tooling files had since the last green commit,
   * each followed through its own renames: a commit's owed files may name a
   * red file by the name it had then.
   */
  toolingNames?: string[];
  greenBoundaries?: GreenBoundary[];
};

export type MainProbe = { commit: string; through: string; run: string };
/** Coverage is a whole step (null) or the measured names in that step. */
export type GreenBoundary = { commit: string; run: string; coverage: Record<string, string[] | null> };

/**
 * What a commit's own change reaches by the owed rules: the steps reached, of
 * the catalogue its rules know, and the `tooling` step's test files where the
 * rules narrowed it (absent or null: the whole suite); null when unknown.
 */
export type Reach = { reached: string[]; catalogue: string[]; tooling?: string[] | null } | null;

/**
 * Whether a reach touches any of `steps`: an unknown reach does, and so does a
 * step its rules do not know. Given the red run's failed tooling test files,
 * a reach of `tooling` counts only where its owed files meet them, or where it
 * owes the whole suite.
 */
export function reachesAny(reach: Reach, steps: readonly string[], toolingFiles?: readonly string[]): boolean {
  if (!reach) return true;
  const tooling = (): boolean => !toolingFiles?.length || !reach.tooling || reach.tooling.some(file => toolingFiles.includes(file));
  return steps.some(step => !reach.catalogue.includes(step) || reach.reached.includes(step) && (step !== "tooling" || tooling()));
}
type HistoryResult =
  | { kind: "culprit"; commit: string; index: number; failed: string[]; flaky: string[]; probes: Probe[];
      /** The actual red and parent-green observations that proved this culprit. */
      proof: { red: Probe; green: Probe };
      /** The proof's red failures, aimed at the search's targets. */
      failures?: Record<string, string[]>;
      /** The culprit, when the owed rules said its change reaches none of the red steps: a selection defect. */
      dropped?: string[] }
  | { kind: "blocked"; culprit: string; at: string; reason: string; probes: Probe[] }
  | { kind: "ambiguous"; commits: string[]; failed: string[]; probes: Probe[] }
  | { kind: "explained"; probes: Probe[] }
  | { kind: "flaky"; steps: string[]; probes: Probe[] }
  | { kind: "held"; reason: string; probes: Probe[] };
export type SearchResult = (HistoryResult & { main?: MainProbe; range?: { tip: string; candidates: number }; note?: string; fixed?: string[] })
  | { kind: "fixed-forward"; commit: string; through: string; probes: Probe[]; main: MainProbe };

/** A search pins main at entry. */
export type Main = {
  commit(): string;
  /** The endpoint-union owed rules, including wide reach. Unknown reach throws. */
  reaches(base: string, tip: string, steps: string[]): boolean;
  /** The complete first-parent range and its reverted culprits at this immutable tip. */
  range(good: string, tip: string): Pick<SearchInput, "candidates" | "reverted">;
  /**
   * What each of `commits`, the first-parent range after `good` oldest
   * first, reaches by its own change, by the owed rules: one question of the
   * whole range, whatever steps are searched. Unknown reach throws.
   */
  reach(good: string, commits: string[]): Reach[];
};

/**
 * The first red index of `n` candidates, where index -1 (the last green run)
 * is green and index n-1 (the tip) is red. Under the usual assumption that a
 * part stays red from the commit that broke it, that is the commit that broke
 * it. Skipped candidates between the last green and the first red leave a
 * range.
 */
export function bisect(n: number, probe: (index: number) => "red" | "green" | "skip"): { culprit: number } | { range: [number, number] } {
  const flow = bisecting<number, BisectionVerdict>(n, function*(index) { return yield index; });
  let next = flow.next();
  while (!next.done) next = flow.next(probe(next.value));
  return next.value;
}

type BisectionVerdict = "red" | "green" | "skip";
function* bisecting<Request, Answer>(n: number, probe: (index: number) => Generator<Request, BisectionVerdict, Answer>):
  Generator<Request, { culprit: number } | { range: [number, number] }, Answer> {
  let green = -1, red = n - 1;
  const skipped = new Set<number>();
  for (;;) {
    const next = nextProbe(green, red, skipped);
    if (next === undefined) break;
    const verdict = yield* probe(next);
    if (verdict === "red") red = next;
    else if (verdict === "green") green = next;
    else skipped.add(next);
  }
  return red - green === 1 ? { culprit: red } : { range: [green + 1, red] };
}

/**
 * The next index to measure between the last green and the first red. With
 * nothing skipped between them, the middle. A step that cannot be measured
 * stays so over a run of commits (its instrument breaks at one commit and is
 * mended at a later one), so every unmeasured index between the bounds lies
 * inside the block from the lowest skipped index to the highest: every probe
 * between the bounds that gave a verdict moved a bound past it. The next
 * probe is the middle of the larger open gap beside that block, so each probe
 * moves a bound or halves a gap, and the block's measurable edges are found in
 * a logarithmic number of probes rather than one neighbour at a time.
 * Undefined when nothing is left to measure: what remains is a range.
 */
export function nextProbe(green: number, red: number, skipped: ReadonlySet<number>): number | undefined {
  const inside = [...skipped].filter(index => index > green && index < red);
  if (!inside.length) {
    if (red - green < 2) return undefined;
    // The lower of two equally central indices, as before skips were blocks.
    return Math.floor((green + red) / 2);
  }
  const low = Math.min(...inside), high = Math.max(...inside);
  const left = low - green - 1, right = red - high - 1;
  if (!left && !right) return undefined;
  const [from, to] = left >= right ? [green, low] : [high, red];
  return Math.floor((from + to) / 2);
}

/**
 * The revert members to take out of candidate `index` (-1: the last green
 * commit). Each member can select its inverse when it reaches the searched
 * steps, after it was introduced and until the revert itself lands.
 */
export function takenOut(input: SearchInput, index: number, reaching?: (culprit: string) => boolean): string[] {
  const at = new Map(input.candidates.map((sha, i) => [sha, i]));
  const known = [...new Set([...input.pending, ...input.reverted.keys()])];
  return known
    .filter(culprit => {
      const found = at.get(culprit);
      if (found === undefined || found > index) return false;
      if (reaching && !reaching(culprit)) return false;
      const revert = input.reverted.get(culprit);
      return revert === undefined || at.get(revert)! > index;
    })
    .sort((a, b) => at.get(a)! - at.get(b)!);
}

const RUST_INPUT_PATHS = JSON.stringify(["path"]);

export function subjectWasUnmeasured(p: Pick<Probe, "unmeasuredSubjects"> | undefined, step: string, row: string): boolean {
  const unmeasured = p?.unmeasuredSubjects?.[step];
  return unmeasured?.includes(row) === true ||
    (step === "rust-inputs" && row.startsWith('["path",') && unmeasured?.includes(RUST_INPUT_PATHS) === true);
}

/**
 * A probe judged on the search's targets: a failed step whose failures all
 * lie outside its targets is green here; one with no failure identity cannot
 * be judged and is unmeasured. So is a targeted step, red elsewhere or
 * green, whose run did not measure a target subject (`unmeasuredSubjects`):
 * a skipped project is no proof that it passes.
 */
export function aimedAt(p: Probe, targets: Record<string, string[]> | undefined): Probe {
  if (!targets || (p.verdict !== "red" && p.verdict !== "green")) return p;
  const failed: string[] = [], unknown: string[] = [], unrun: string[] = [];
  const missingTargets = (step: string) => targets[step]!.filter(row => subjectWasUnmeasured(p, step, row));
  const skipsTarget = (step: string) => missingTargets(step).length > 0;
  const missingReason = (step: string) => `${step} did not measure ${missingTargets(step).join(" ")}, which the search is aimed at`;
  for (const step of p.failed) {
    const target = targets[step];
    if (!target) { failed.push(step); continue; }
    const identity = p.failures?.[step];
    if (identity === undefined) unknown.push(step);
    else if (identity.some(row => target.includes(row))) failed.push(step);
    else if (skipsTarget(step)) unrun.push(step);
  }
  for (const step of p.steps) {
    if (targets[step] && !p.failed.includes(step) && !p.unmeasured?.includes(step) && skipsTarget(step)) unrun.push(step);
  }
  const partial = failed.includes("rust-inputs") && targets["rust-inputs"] && p.unmeasuredSubjects?.["rust-inputs"]?.includes(RUST_INPUT_PATHS)
    ? skipsTarget("rust-inputs") ? missingReason("rust-inputs") : "rust-inputs did not measure coverage paths"
    : undefined;
  if (unknown.length || unrun.length) {
    const reason = [
      ...(unknown.length ? [`no failure identity for ${unknown.join(", ")}, which the search is aimed at`] : []),
      ...unrun.map(missingReason),
      ...(partial ? [partial] : []),
    ].join("; ");
    const unmeasured = [...p.unmeasured ?? [], ...unknown, ...unrun];
    if (!failed.length) return { ...p, verdict: "skip", failed, reason };
    return { ...p, verdict: "red", failed, reason, unmeasured };
  }
  if (failed.length) return { ...p, verdict: "red", failed, ...(partial ? { reason: partial } : {}) };
  if (p.unmeasured?.length) return { ...p, verdict: "skip", failed: [], reason: `no verdict for ${p.unmeasured.join(", ")}` };
  return { ...p, verdict: "green", failed: [] };
}

export { blockerFailures } from "../conformance/blocker-evidence.ts";

/** A new failure outside the targets must still reach the newest-main identity check. */
function aimedAtMain(p: Probe, failures: Probe["failures"], targets: SearchInput["targets"]): Probe {
  const aimed = aimedAt(p, targets);
  if (p.verdict !== "red" || !targets) return aimed;
  const unknown = p.failed.filter(step => targets[step] && p.failures?.[step] === undefined);
  const failed = p.failed.filter(step => aimed.failed.includes(step) || unknown.includes(step) ||
    p.failures?.[step]?.some(row => !failures?.[step]?.includes(row)));
  // The missing identity belongs in the comparison. Until it is known, the
  // failure cannot establish that its target is red or green on main.
  return failed.length ? { ...aimed, verdict: "red", failed, ...(unknown.length ? { unmeasured: [...p.unmeasured ?? [], ...unknown] } : {}) } : aimed;
}

/** Judge the first probe against the red run's targets and original tip. */
function judgeInitialProbe(p: Probe, originalTip: string, failures: Probe["failures"], targets: SearchInput["targets"]): Probe {
  return p.base === originalTip ? aimedAt(p, targets) : aimedAtMain(p, failures, targets);
}

/** A newer red can extend a range only if the failed steps still report the same failures. */
function compareFailures(before: readonly string[], failures: Probe["failures"], after: Probe): { kind: "missing" | "changed"; reason: string } | undefined {
  const changed: string[] = [], missing: string[] = [], unavailable: string[] = [];
  for (const step of [...new Set(after.failed)].sort()) {
    if (!before.includes(step)) { changed.push(`newest main added a failed step ${step}`); continue; }
    const was = failures?.[step], now = after.failures?.[step];
    if (!was?.length || !now?.length) { missing.push(step); continue; }
    const unmeasured = step === "rust-inputs" ? was.filter(row => !now.includes(row) && subjectWasUnmeasured(after, step, row)) : [];
    const oldIdentity = JSON.stringify([...new Set(was.filter(row => !unmeasured.includes(row)))].sort());
    const currentIdentity = JSON.stringify([...new Set(now)].sort());
    if (oldIdentity !== currentIdentity) changed.push(`newest main changed the failure identity for ${step}: old ${oldIdentity}, current ${currentIdentity}`);
    else if (unmeasured.length) unavailable.push(`newest main did not measure ${step} subjects ${unmeasured.join(" ")}`);
  }
  if (changed.length) return { kind: "changed", reason: changed.join("; ") };
  if (missing.length) unavailable.push(`no failure identity for ${missing.join(", ")}`);
  if (unavailable.length) return { kind: "missing", reason: `${unavailable.join("; ")}: range not extended` };
  return undefined;
}

/** A culprit whose revert could not be made: its fix forward is awaited on its steps and failures. */
export type Standing = { commit: string; steps: string[]; failures?: Record<string, string[]> };

/**
 * Which red steps a search takes up, and what it is aimed at. A red step none
 * of the standing culprits broke is searched; where its identity rows are
 * stable subjects (`subjects`: measure.ts SUBJECT_IDENTITY_STEPS), the search
 * is aimed at the red run's own rows, so a probe red only on other subjects --
 * a failure since fixed, say -- is green for it. Without a known identity it
 * bisects on the step's verdict. A step a standing culprit broke is awaited,
 * with no probe: its culprit cannot be taken out of any line, and measuring
 * around it named one innocent commit after another on 2026-11-26/27. Unless
 * the red run's failures of that step go beyond the standing culprits' own:
 * then the search is aimed at the new failures only.
 */
export function aim(failed: readonly string[], failures: Record<string, string[]> | undefined, standing: readonly Standing[], subjects: ReadonlySet<string>):
  { steps: string[]; targets: Record<string, string[]>; awaiting: { step: string; culprit: string }[] } {
  const steps: string[] = [], targets: Record<string, string[]> = {}, awaiting: { step: string; culprit: string }[] = [];
  for (const step of failed) {
    const owners = standing.filter(culprit => culprit.steps.includes(step));
    const identity = failures?.[step];
    if (!owners.length) {
      steps.push(step);
      if (subjects.has(step) && identity?.length) targets[step] = [...new Set(identity)].sort();
      continue;
    }
    const theirs = owners.map(culprit => culprit.failures?.[step]);
    const known = theirs.every(rows => rows?.length) ? new Set(theirs.flat() as string[]) : undefined;
    const beyond = identity?.length && known ? [...new Set(identity)].filter(row => !known.has(row)).sort() : [];
    if (beyond.length) { steps.push(step); targets[step] = beyond; }
    else awaiting.push({ step, culprit: owners[0]!.commit });
  }
  return { steps, targets, awaiting };
}

/**
 * A standing culprit recorded without the failure identity of a subject step
 * is judged again once its evidence has one: `red`, the red run it was named
 * for, and `proof`, its own red probe at its commit. A step whose proof
 * shares no subject with the red was never proved for that red, and is
 * dropped; otherwise its failures become the shared rows. Anything unknown
 * stays as it was. Tooling is not judged here: a range may rename its files,
 * and only a search follows the renames. The result is undefined when nothing
 * changes; `steps` empty means the culprit is no culprit of that red.
 */
export function rejudge(culprit: Standing, red: Record<string, string[]>, proof: Record<string, string[]>, subjects: ReadonlySet<string>):
  { steps: string[]; failures: Record<string, string[]>; dropped: string[] } | undefined {
  const steps: string[] = [], failures: Record<string, string[]> = { ...culprit.failures }, dropped: string[] = [];
  let changed = false;
  for (const step of culprit.steps) {
    const recorded = culprit.failures?.[step], theirs = red[step], own = proof[step];
    if (recorded?.length || step === "tooling" || !subjects.has(step) || !theirs?.length || !own?.length) { steps.push(step); continue; }
    changed = true;
    const shared = [...new Set(own)].filter(row => theirs.includes(row)).sort();
    if (shared.length) { steps.push(step); failures[step] = shared; }
    else dropped.push(step);
  }
  return changed ? { steps, failures, dropped } : undefined;
}

export function search(input: SearchInput, measured: Measure, main: Main): SearchResult {
  const flow = searching(input, main);
  let next = flow.next();
  while (!next.done) next = flow.next(measured(...next.value));
  return next.value;
}

/** Wait for a measured probe without putting its entire search in the worker. */
export async function searchAsync(input: SearchInput, measured: (...args: ProbeRequest) => Promise<Probe>, main: Main): Promise<SearchResult> {
  const flow = searching(input, main);
  let next = flow.next();
  while (!next.done) next = flow.next(await measured(...next.value));
  return next.value;
}

function* searching(input: SearchInput, main: Main): ProbeFlow<SearchResult> {
  // One reach question per range, kept for the whole search: each step set
  // only filters its answer. An unknown reach keeps every commit.
  const asked = new Map<string, Reach[]>();
  // The red tooling files: the aimed ones, else the red run's, under their
  // names at both ends of the range.
  const red = input.targets?.tooling ?? input.failures?.tooling;
  const toolingFiles = red && [...new Set([...red, ...input.toolingNames ?? []])];
  const reach = (commits: string[], steps: string[]): boolean[] => {
    const key = JSON.stringify([input.good, commits.at(-1), commits.length]);
    let known = asked.get(key);
    if (!known) {
      try { known = main.reach(input.good, commits); }
      catch (error) {
        if (error instanceof RevertExecutionError) throw error;
        known = commits.map(() => null);
      }
      if (known.length !== commits.length) known = commits.map(() => null);
      asked.set(key, known);
    }
    return known.map(one => reachesAny(one, steps, toolingFiles));
  };
  const probes: Probe[] = [];
  if (!input.candidates.length) return { kind: "held", reason: "no commit since the last green run: the red is not a commit's", probes };
  const observations = new Map<string, Map<string, { verdict: "red" | "green"; fresh: boolean; run: string; failure?: string[]; unmeasured?: string[] }>>();
  const observationKey = (base: string, reverts: string[]) => JSON.stringify([base, [...reverts].sort()]);
  const stepKey = (step: string, tooling?: readonly string[]) => step === "tooling" && tooling ? JSON.stringify(tooling) : step;
  const remember = (p: Probe, fresh: boolean, tooling?: readonly string[]) => {
    const key = observationKey(p.base, p.reverts), entries = observations.get(key) ?? new Map();
    for (const step of p.steps) {
      if (p.unmeasured?.includes(step)) continue;
      // A red union may also contain held steps. Only an explicitly failed
      // step, or a wholly green probe, establishes an individual verdict.
      const unmeasured = p.unmeasuredSubjects?.[step];
      const run = probeStepRun(p, step);
      if (p.failed.includes(step)) entries.set(stepKey(step, tooling), { verdict: "red", fresh, run, failure: p.failures?.[step], unmeasured });
      else if (p.verdict === "green") entries.set(stepKey(step, tooling), { verdict: "green", fresh, run, unmeasured });
    }
    observations.set(key, entries);
  };
  const historical = function*(base: string, reverts: string[], steps: string[], fresh: boolean, targets: SearchInput["targets"]): ProbeFlow<Probe> {
    const files = targets?.tooling;
    const tooling = steps.includes("tooling") && files && files.length !== input.targets?.tooling?.length ? files : undefined;
    const known = steps.map(step => observations.get(observationKey(base, reverts))?.get(stepKey(step, tooling)));
    if (known.every(p => p && (!fresh || p.fresh))) {
      const failed = steps.filter((_, index) => known[index]!.verdict === "red");
      // This is an in-process decision. Each step retains its own source receipt.
      return aimedAt({ base, reverts, steps, verdict: failed.length ? "red" : "green", failed, run: "",
        stepRuns: Object.fromEntries(steps.map((step, index) => [step, known[index]!.run])),
        failures: Object.fromEntries(steps.flatMap((step, index) => known[index]?.failure ? [[step, known[index]!.failure!]] : [])),
        unmeasuredSubjects: Object.fromEntries(steps.flatMap((step, index) => known[index]?.unmeasured ? [[step, known[index]!.unmeasured!]] : [])),
      }, targets);
    }
    const blockers = !fresh && steps.includes("blockers") ? targets?.blockers : undefined;
    const observed = yield blockers ? [base, reverts, steps, fresh, tooling, blockers]
      : tooling ? [base, reverts, steps, fresh, tooling] : [base, reverts, steps, fresh];
    const p = aimedAt(observed, targets);
    // A line that could not be built ran nothing, and observes nothing.
    if (p.verdict !== "blocked") { probes.push(p); remember(observed, fresh, tooling); }
    return p;
  };
  const held = (reason: string): SearchResult => ({ kind: "held", reason, probes });
  const originalTip = input.candidates.at(-1)!;
  const start = input.start ?? main.commit();
  const measured = yield [start, [], input.steps, true];
  const current = judgeInitialProbe(measured, originalTip, input.failures, input.targets);
  probes.push(current); remember(measured, true);
  if (current.verdict === "held") return held(current.reason ?? "the probe is held");
  if (current.verdict === "skip") return held(`newest main ${start.slice(0, 12)} could not be measured: ${current.reason ?? "no verdict"}`);
  const initialChange = start === originalTip ? undefined : compareFailures(input.steps, input.failures, current);
  // The measured red steps are searched; one newest main left unmeasured waits (a changed identity confirms all).
  const unmeasured = initialChange?.kind === "changed" ? [] : current.unmeasured ?? [];
  const evidence = (p: Probe): MainProbe => ({ commit: p.base, through: p.base, run: p.run });
  if (current.verdict === "green") {
    // The full core checks the current main after this search ends.
    return start === originalTip ? { kind: "flaky", steps: current.steps, probes, main: evidence(current) }
      : { kind: "fixed-forward", commit: start, through: start, probes, main: evidence(current) };
  }

  const steps = input.steps.filter(step => current.failed.includes(step) && !unmeasured.includes(step));
  const unmeasuredReason = `newest main ${start.slice(0, 12)} could not be measured: ${current.reason ?? `no verdict for ${unmeasured.join(", ")}`}`;
  if (!steps.length) return held(unmeasured.length ? unmeasuredReason : `newest main ${start.slice(0, 12)} was red without naming a failed step`);
  const cleared = input.steps.filter(step => !steps.includes(step) && !current.unmeasured?.includes(step));
  let range = input;
  if (start !== originalTip && !initialChange) {
    try {
      const next = main.range(input.good, start);
      if (next.candidates.at(-1) !== start || next.candidates.length <= input.candidates.length ||
          !input.candidates.every((commit, index) => next.candidates[index] === commit)) {
        return held(`newest main ${start.slice(0, 12)} does not extend the first-parent candidate range`);
      }
      range = { ...input, ...next };
    } catch (error) { return held(`could not extend the first-parent candidate range: ${String(error)}`); }
  }
  // A different or unknown initial identity cannot move the historical tip.
  // Confirm that original tip freshly: a flake must stay a flake.
  const result = yield* searchHistory({ ...range, steps }, historical, current, reach, initialChange?.kind === "changed" ? initialChange.reason : undefined);
  const fixed = start === originalTip ? [] : cleared;
  if (initialChange?.kind === "changed" && result.kind === "held") return { ...result, probes, ...(fixed.length ? { main: evidence(current), fixed } : {}) };
  if (result.kind === "culprit" && start === originalTip) result.flaky = [...new Set([...result.flaky, ...cleared])];
  const proof = result.kind === "culprit" ? result.proof.red : undefined;
  const partial = proof?.failed.includes("rust-inputs") && proof.unmeasuredSubjects?.["rust-inputs"]?.includes(RUST_INPUT_PATHS)
    ? `${proof.base.slice(0, 12)}: ${proof.reason ?? "rust-inputs did not measure coverage paths"}` : undefined;
  const note = [initialChange?.kind === "missing" && initialChange.reason,
    unmeasured.length && `${unmeasuredReason}; ${unmeasured.join(", ")} waits for the next run`, partial].filter(Boolean).join("; ");
  return { ...result, probes, main: evidence(current),
    range: { tip: range.candidates.at(-1)!, candidates: range.candidates.length }, ...(note ? { note } : {}), ...(fixed.length ? { fixed } : {}) };
}

/** A line that cannot be built: the search stops at it. */
class Blocked extends Error {
  readonly culprit: string; readonly at: string; readonly why: string;
  constructor(culprit: string, at: string, why: string) { super(why); this.culprit = culprit; this.at = at; this.why = why; }
}

class HeldProbe extends Error {}

/**
 * Bisection over the commits that reach the red steps, on the clean line,
 * and the proof of what it finds. Only steps that still fail on main with
 * culprits left in are searched.
 */
function* searchHistory(input: SearchInput, measure: (...args: [...StepProbeRequest, SearchInput["targets"]]) => ProbeFlow<Probe>, current: Probe, reach: (commits: string[], steps: string[]) => boolean[], changedIdentity?: string): ProbeFlow<HistoryResult> {
  const probes: Probe[] = [];
  const n = input.candidates.length;
  const tip = input.candidates[n - 1];
  if (!tip) return { kind: "held", reason: "no commit since the last green run: the red is not a commit's", probes };
  const sha = (index: number) => index < 0 ? input.good : input.candidates[index]!;
  const position = new Map(input.candidates.map((commit, index) => [commit, index]));
  const boundaries = (input.greenBoundaries ?? []).flatMap(boundary => {
    const index = position.get(boundary.commit);
    return index === undefined ? [] : [{ index, coverage: boundary.coverage }];
  });
  // Each covered subject enters the historical search after its last green.
  // Uncovered subjects retain their usual range, even within the same step.
  const scopeAt = (index: number, steps: string[]) => {
    const covered = boundaries.filter(boundary => boundary.index >= index);
    if (!covered.length) return { steps, targets: input.targets };
    const targets: Record<string, string[]> = {};
    const active = steps.filter(step => {
      const scopes = covered.map(boundary => boundary.coverage[step]);
      if (scopes.includes(null)) return false;
      const rows = input.targets?.[step];
      if (!rows) return true;
      const remaining = rows.filter(row => !scopes.some(scope => scope?.includes(row)));
      if (!remaining.length) return false;
      targets[step] = remaining;
      return true;
    });
    return { steps: active, targets };
  };
  const reaches = (index: number, steps: string[]) => reach(input.candidates, steps)[index]!;
  // The line of candidate `index` takes out only culprits that reach the steps.
  const line = (index: number, steps: string[]) => takenOut(input, index, culprit => reaches(position.get(culprit)!, steps));
  // A measurement on a line that could be built; one that could not stops the search.
  const at = function*(index: number, steps: string[], fresh: boolean, targets = input.targets): ProbeFlow<Probe & { verdict: Exclude<ProbeVerdict, "blocked" | "held"> }> {
    const p = yield* measure(sha(index), line(index, steps), steps, fresh, targets);
    if (p.verdict === "blocked") {
      throw new Blocked(p.blockedBy ?? "", p.base, `the line at ${p.base.slice(0, 12)} cannot be built: ${p.reason ?? `the revert of ${(p.blockedBy ?? "a culprit").slice(0, 12)} does not apply`}`);
    }
    if (p.verdict === "held") throw new HeldProbe(p.reason ?? "the probe is held");
    const verdict = p.verdict;
    probes.push(p);
    return { ...p, verdict };
  };
  const bisectAt = function*(index: number, steps: string[]): ProbeFlow<BisectionVerdict> {
    const scope = scopeAt(index, steps);
    return scope.steps.length ? (yield* at(index, scope.steps, false, scope.targets)).verdict : "green";
  };
  try {
    const confirm = tip === current.base && !line(n - 1, input.steps).length ? current : yield* at(n - 1, input.steps, true);
    if (confirm === current) probes.push(current);
    if (confirm.verdict === "skip") return { kind: "held", reason: `the tip could not be measured again: ${confirm.reason ?? "no verdict"}`, probes };
    if (confirm.verdict === "green") return confirm.reverts.length ? { kind: "explained", probes } : { kind: "flaky", steps: confirm.steps, probes };
    if (changedIdentity) return { kind: "held", reason: changedIdentity, probes };
    const failed = input.steps.filter(step => confirm.failed.includes(step));
    const flaky = input.steps.filter(step => !confirm.failed.includes(step) && !confirm.unmeasured?.includes(step));
    // Attribution by reach: only commits whose own change reaches a red step.
    const kept = input.candidates.flatMap((_, index) => index === n - 1 || reaches(index, failed) ? [index] : []);
    const found = yield* bisecting(kept.length, function*(k) { return k === kept.length - 1 ? "red" : yield* bisectAt(kept[k]!, failed); });
    if ("range" in found) {
      return { kind: "ambiguous", commits: input.candidates.slice(found.range[0] === 0 ? 0 : kept[found.range[0] - 1]! + 1, kept[found.range[1]]! + 1), failed, probes };
    }
    const index = kept[found.culprit]!, lastGreen = found.culprit === 0 ? -1 : kept[found.culprit - 1]!;
    const proof = yield* prove(index, failed);
    if (proof.kind !== "parent-red") return proof.kind === "proved" ? { ...proof.result, flaky } : proof.result;
    if (index - 1 === lastGreen) {
      return { kind: "held", reason: lastGreen < 0
        ? `the last green commit ${input.good.slice(0, 12)} is red now too: not a commit's doing`
        : `${sha(lastGreen).slice(0, 12)} was green and is red when measured again: not ${sha(index).slice(0, 12)}'s doing`, probes };
    }
    // The reach filter dropped the commit that did it: search the full
    // first-parent range it dropped, between the last kept green and the
    // parent just measured red, and name what it finds as a selection defect.
    const steps = proof.failed, base = lastGreen + 1, width = index - base;
    const inner = yield* bisecting(width, function*(k) { return k === width - 1 ? "red" : yield* bisectAt(base + k, steps); });
    if ("range" in inner) return { kind: "ambiguous", commits: input.candidates.slice(base + inner.range[0], base + inner.range[1] + 1), failed: steps, probes };
    const hidden = base + inner.culprit, again = yield* prove(hidden, steps);
    if (again.kind === "parent-red") return { kind: "held", reason: `${sha(hidden - 1).slice(0, 12)}, the parent of ${sha(hidden).slice(0, 12)}, is red too: no commit is proved`, probes };
    if (again.kind !== "proved") return again.result;
    return { ...again.result, flaky, dropped: [sha(hidden)] };
  } catch (error) {
    if (error instanceof Blocked) return { kind: "blocked", culprit: error.culprit, at: error.at, reason: error.why, probes };
    if (error instanceof HeldProbe) return { kind: "held", reason: error.message, probes };
    throw error;
  }

  /** Red at the candidate and green at its first parent, each on its line, fresh, with the same steps. */
  function* prove(index: number, steps: string[]): ProbeFlow<
    { kind: "proved"; result: Extract<HistoryResult, { kind: "culprit" }> }
    | { kind: "parent-red"; failed: string[] }
    | { kind: "held"; result: HistoryResult }> {
    const scope = scopeAt(index, steps), commit = sha(index);
    if (!scope.steps.length) return { kind: "held", result: { kind: "held", reason: `the failed subjects were green through ${commit.slice(0, 12)}`, probes } };
    const red = yield* at(index, scope.steps, true, scope.targets);
    const failed = scope.steps.filter(step => red.failed.includes(step));
    if (red.verdict !== "red" || !failed.length) {
      return { kind: "held", result: { kind: "held", reason: `${commit.slice(0, 12)} was red once and ${red.verdict === "green" ? "green" : "unmeasurable"} when measured again`, probes } };
    }
    const failures = Object.fromEntries(failed.flatMap(step => {
      const rows = red.failures?.[step], target = scope.targets?.[step];
      const aimed = rows && target ? rows.filter(row => target.includes(row)) : rows;
      return aimed?.length ? [[step, aimed]] : [];
    }));
    const parentTargets = boundaries.length && scope.targets ? Object.fromEntries(Object.entries(scope.targets)
      .map(([step, rows]) => [step, failures[step] ?? rows])) : scope.targets;
    const parent = yield* at(index - 1, failed, true, parentTargets);
    if (parent.verdict === "skip") return { kind: "held", result: { kind: "held", reason: `${sha(index - 1).slice(0, 12)}, the parent of ${commit.slice(0, 12)}, could not be measured: ${parent.reason ?? "no verdict"}`, probes } };
    if (parent.verdict === "red") return { kind: "parent-red", failed };
    return { kind: "proved", result: { kind: "culprit", commit, index, failed, flaky: [], probes, proof: { red, green: parent },
      ...(Object.keys(failures).length ? { failures } : {}) } };
  }
}
