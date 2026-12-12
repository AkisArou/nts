// The native instruction-count record (docs/workflow.md, "After landing: the
// full check", native counts): per benchmark row and native backend, the net
// user instructions per operation the full check accepted at one main
// revision. One owner reads, writes and compares it; the full check keeps its
// snapshots in its own storage, one directory per accepted revision, never in
// a commit.
//
//   <store>/<revision>/c.tsv      nts C's rows, accepted at <revision>
//   <store>/<revision>/llvm.tsv   nts LLVM's rows
//   <store>/<revision>/verdict.json   what the accepting run said (CountVerdict)
//
// A row binds the benchmark case, its source identity (the resolved compile
// inputs and its workload population), the count driver's identity, the
// commit it was measured at, and its net instructions with the repetitions
// they bracket. A row a later revision keeps unchanged keeps its measured
// commit: the baseline moves only when a count drops past its band, so rises
// inside the band cannot accumulate across revisions.
import assert from "node:assert/strict";
import { createHash, randomUUID } from "node:crypto";
import { closeSync, existsSync, fsyncSync, mkdirSync, openSync, readFileSync, readdirSync, renameSync, rmSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { basename, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { durableBytes, durableRecord } from "../gate/durable-record.ts";
import { fileInput } from "../gate/reader-inputs/main.ts";
import { parseLineRecord, serializeLineRecord, type LineRecordFormat } from "../census/line-record.ts";

export const COUNT_BACKENDS = ["c", "llvm"] as const;
export type CountBackend = typeof COUNT_BACKENDS[number];
/** The count table's column each backend's row is. */
export const COUNT_COLUMNS: Readonly<Record<CountBackend, string>> = { c: "nts C", llvm: "nts LLVM" };

export interface CountMetadata { version: 1; backend: CountBackend; revision: string }
export interface CountIdentity { source: string; driver: string }
export interface CountRow extends CountIdentity { commit: string; instructions: number; reps: number }
export interface CountSnapshot { metadata: CountMetadata; rows: { path: string; value: CountRow }[] }

export const sameCountIdentity = (row: CountIdentity, current: CountIdentity | undefined): boolean =>
  row.source === current?.source && row.driver === current.driver;

const object = (value: unknown, what: string): Record<string, unknown> => {
  assert.ok(value !== null && typeof value === "object" && !Array.isArray(value), `native counts: ${what} is not an object`);
  return value as Record<string, unknown>;
};
const fields = (row: Record<string, unknown>, names: readonly string[], what: string) =>
  assert.deepEqual(Object.keys(row).sort(), [...names].sort(), `native counts: ${what} has fields ${Object.keys(row).sort().join(",")}`);
const hex = (value: unknown, length: number, what: string): string => {
  assert.ok(typeof value === "string" && new RegExp(`^[0-9a-f]{${length}}$`).test(value), `native counts: ${what} is not ${length} hex digits`);
  return value;
};
const positive = (value: unknown, what: string): number => {
  assert.ok(typeof value === "number" && Number.isSafeInteger(value) && value > 0, `native counts: ${what} is not a positive whole number`);
  return value;
};
const casePath = /^benchmarks\/cases\/[A-Za-z0-9][A-Za-z0-9_.-]*$/;
const ACCEPTANCES = fileInput(new URL("./native-count-acceptances.json", import.meta.url));

export interface CountAcceptance extends CountIdentity {
  path: string; backend: CountBackend; perOp: number; commit: string;
  evidence: string; sha256: string; decision: string; issue: number;
}

/** The running policy owns this input, including when it measures a historical candidate. */
export function readCountAcceptances(file: string | URL = ACCEPTANCES): CountAcceptance[] {
  return readAcceptanceRecord(String(file), () => readFileSync(file, "utf8"));
}

/** A historical controller predating approvals has no record. */
export function readCountAcceptancesAt(commit: string, git: (args: string[]) => string): CountAcceptance[] {
  const path = relative(fileURLToPath(new URL("../..", import.meta.url)), fileURLToPath(ACCEPTANCES));
  if (!git(["ls-tree", commit, "--", path]).trim()) return [];
  const blob = `${commit}:${path}`;
  return readAcceptanceRecord(blob, () => git(["show", blob]));
}

function readAcceptanceRecord(file: string, read: () => string): CountAcceptance[] {
  try {
    const record = object(JSON.parse(read()), "acceptance file");
    fields(record, ["version", "acceptances"], "acceptance file");
    assert.equal(record.version, 1, "unsupported acceptance version");
    assert.ok(Array.isArray(record.acceptances), "acceptances must be an array");
    const seen = new Set<string>();
    return record.acceptances.map((value: unknown, index: number) => {
      const label = `acceptance ${index + 1}`, row = object(value, label);
      fields(row, ["path", "backend", "perOp", "source", "driver", "commit", "evidence", "sha256", "decision", "issue"], label);
      assert.ok(typeof row.path === "string" && casePath.test(row.path), `${label}: invalid benchmark case path`);
      assert.ok(row.backend === "c" || row.backend === "llvm", `${label}: invalid backend`);
      const name = `${row.path} (${row.backend})`;
      assert.ok(!seen.has(name), `duplicate acceptance for ${name}`);
      seen.add(name);
      const issue = positive(row.issue, `${name}'s issue`);
      assert.ok(typeof row.evidence === "string" && row.evidence.startsWith(`~/.cache/nts-scratch/${issue}/`) &&
        /^(?:[A-Za-z0-9_-][A-Za-z0-9_.-]*\/)*[A-Za-z0-9_-][A-Za-z0-9_.-]*$/.test(row.evidence.slice(`~/.cache/nts-scratch/${issue}/`.length)),
      `${name}: expected an evidence file in issue #${issue}'s scratch`);
      assert.ok(typeof row.decision === "string" && row.decision.trim() !== "" && !/[\r\n]/.test(row.decision), `${name}: missing or invalid owner decision reference`);
      return { path: row.path, backend: row.backend, perOp: positive(row.perOp, `${name}'s approved count`),
        source: hex(row.source, 64, `${name}'s source`), driver: hex(row.driver, 64, `${name}'s driver`), commit: hex(row.commit, 40, `${name}'s measuring commit`),
        evidence: row.evidence, sha256: hex(row.sha256, 64, `${name}'s evidence SHA-256`), decision: row.decision, issue };
    });
  } catch (error) {
    throw new Error(`native counts: cannot read acceptances from ${file}: ${error instanceof Error ? error.message : String(error)}`, { cause: error });
  }
}

/**
 * The acceptances a count driver change from `before` to `after` leaves
 * behind: each names a driver the count no longer has, so the full check
 * drops it red. One at another identity is the full check's to judge
 * (absorbed and removable, or already dropped).
 */
export function staleDriverAcceptances(acceptances: readonly CountAcceptance[], before: string, after: string): CountAcceptance[] {
  return before === after ? [] : acceptances.filter(entry => entry.driver === before);
}

/** Verified's recorded driver, the estimate for an empty snapshot, or why it is unknown. */
export type VerifiedDriver = { revision: string; driver: string; fallback?: true } | { error: string };

/**
 * What an acceptance left at the old driver owes once the count driver is
 * `after`, decided by verified's snapshot driver, the base the full check
 * compares with. A row whose driver differs from its base row's is recorded
 * fresh. So when verified is at another driver every row is recorded fresh,
 * the fresh row holds the approved rise, and the acceptance is retired. An
 * approval moved to `after` would be inert only until verified reaches a
 * snapshot at `after`, and would then accept a later comparable rise up to
 * its count. When verified is already at `after` (a revert that restores
 * the driver from before a culprit verified never passed), rows are compared
 * again, and the acceptance is re-based to `after` with a fresh count there.
 */
function driverRemedy(after: string, verified: VerifiedDriver): string {
  if ("error" in verified)
    return `re-base it to ${after} with a fresh count at that driver if verified's snapshot is at it, and retire it otherwise (verified's count driver is unknown: ${verified.error})`;
  const { revision, driver, fallback } = verified;
  const remedy = driver === after ? `re-base it to ${after} with a fresh count at that driver` : "retire it";
  if (fallback) return `${remedy} (listing fallback: verified ${revision} has no snapshot rows; its driver listing under current host tools gives ${driver.slice(0, 12)})`;
  const base = `verified ${revision}'s snapshot records driver ${driver.slice(0, 12)}`;
  return driver === after
    ? `${remedy}: ${base}, so its rows are compared again`
    : `${remedy}: ${base}, so every row is recorded fresh and the fresh row holds its rise`;
}

/** Why an ordinary change may not leave `entry` at the driver it replaces, and what it owes. */
export function staleDriverProblem(entry: CountAcceptance, before: string, after: string, verified: VerifiedDriver): string {
  return `count acceptance ${entry.path} (${entry.backend}), ${acceptanceName(entry)}, names the count driver ${before.slice(0, 12)} this change replaces with ${after.slice(0, 12)}; ` +
    `in this change, ${driverRemedy(after, verified)}`;
}

/**
 * A full-check culprit revert cannot change the acceptances it strands: the
 * row stays at the reverted identity, the full check's native counts are red
 * on it, and the reopened culprit's task owes the same remedy an ordinary
 * change would.
 */
export function strandedDriverNote(entry: CountAcceptance, before: string, after: string, culprit: string, verified: VerifiedDriver): string {
  return `count acceptance ${entry.path} (${entry.backend}), ${acceptanceName(entry)}, stays at the count driver ${before.slice(0, 12)} this full-check revert of ${culprit.slice(0, 12)} replaces with ${after.slice(0, 12)}; ` +
    `native counts stay red on it until ${culprit.slice(0, 12)}'s reopened task does what it owes: ${driverRemedy(after, verified)}`;
}

const acceptanceDigest = (entry: CountAcceptance): string => createHash("sha256").update(JSON.stringify(entry)).digest("hex");
const acceptanceName = (entry: CountAcceptance): string => `approval #${entry.issue} (${entry.decision}), ${entry.perOp} per op measured at ${entry.commit}`;
const readAcceptanceEvidence = (path: string): Uint8Array => readFileSync(join(homedir(), path.slice(2)));

/** An empty policy keeps the original probe key. Entry order has no effect on comparison. */
export function countApprovalKey(entries: readonly CountAcceptance[]): string | undefined {
  if (entries.length) return createHash("sha256").update(JSON.stringify(entries.map(acceptanceDigest).sort())).digest("hex");
  return undefined;
}

function evidenceProblem(entry: CountAcceptance, read: (path: string) => Uint8Array): string | undefined {
  let actual: string;
  try { actual = createHash("sha256").update(read(entry.evidence)).digest("hex"); }
  catch (error) { return `cannot read evidence ${entry.evidence}: ${error instanceof Error ? error.message : String(error)}`; }
  if (actual !== entry.sha256) return `evidence ${entry.evidence} has SHA-256 ${actual}, expected ${entry.sha256}`;
  return undefined;
}

const FORMAT: LineRecordFormat<CountMetadata, CountRow> = {
  prefix: "# nts-native-counts ", label: "native count",
  allowEmpty: true,
  metadata(value) {
    const row = object(value, "the header"); fields(row, ["version", "backend", "revision"], "the header");
    assert.equal(row.version, 1, "native counts: unsupported record version");
    assert.ok(COUNT_BACKENDS.includes(row.backend as CountBackend), `native counts: unknown backend ${String(row.backend)}`);
    return { version: 1, backend: row.backend as CountBackend, revision: hex(row.revision, 40, "the revision") };
  },
  row(path, value) {
    assert.match(path, casePath, `native counts: invalid benchmark case path ${path}`);
    const row = object(value, path); fields(row, ["source", "driver", "commit", "instructions", "reps"], path);
    return { source: hex(row.source, 64, `${path}'s source`), driver: hex(row.driver, 64, `${path}'s driver`), commit: hex(row.commit, 40, `${path}'s commit`),
      instructions: positive(row.instructions, `${path}'s instructions`), reps: positive(row.reps, `${path}'s repetitions`) };
  },
  key: path => path,
};

export function parseCountSnapshot(contents: string): CountSnapshot { return parseLineRecord(contents, FORMAT); }
export function serializeCountSnapshot(snapshot: CountSnapshot): string { return serializeLineRecord(snapshot, FORMAT); }

/** Net instructions per operation, rounded as the count table prints it. */
export const perOp = (cell: { instructions: number; reps: number }): number => Math.floor((cell.instructions + Math.floor(cell.reps / 2)) / cell.reps);

/**
 * The change from `before` to `after` per operation, in basis points of
 * `before`, exactly: positive is a rise. Compared as integers, so a count
 * of a few instructions per operation keeps every one of its 1e8 counted.
 */
export function changeBasisPoints(before: { instructions: number; reps: number }, after: { instructions: number; reps: number }): { exceeds: (band: number) => -1 | 0 | 1; shown: number } {
  const a = BigInt(after.instructions) * BigInt(before.reps), b = BigInt(before.instructions) * BigInt(after.reps);
  const numerator = (a - b) * 10000n;
  return {
    exceeds: band => numerator > BigInt(band) * b ? 1 : -numerator > BigInt(band) * b ? -1 : 0,
    shown: Number((numerator * 100n) / b) / 100,
  };
}

/** What one row's count run said about one backend. */
export type CountObservation =
  | { kind: "counted"; instructions: number; reps: number }
  /** The row ran and this column produced no count: refused, failed to build, aborted. */
  | { kind: "absent"; reason: string }
  /** The row stopped: in its own code ("row"), or in the count instrument. */
  | { kind: "failed"; stage: "row" | "instrument"; reason: string }
  /** A launch row: timed by the nightly, never counted. */
  | { kind: "launch" }
  /** No answer at all for the row: the instrument's. */
  | { kind: "missing"; reason: string };

export interface CountLine { path: string; text: string }
type DroppedCountAcceptance = CountLine & { cause: "identity" | "evidence" | "count" };
interface CountApprovalVerdict {
  acceptedRises: CountLine[];
  droppedAcceptances: DroppedCountAcceptance[];
  absorbedAcceptances: CountLine[];
  inertAcceptances: CountLine[];
  /** Receipts carried by the accepted snapshot for approvals still in the policy. */
  absorbed: string[];
}
export interface CountApprovalScope {
  /** The measured checkout's entire case inventory, before selecting rows. */
  cases: ReadonlySet<string>;
  /** The checkout that owns the policy. Ordinary runs use the measured checkout. */
  ownerCases: ReadonlySet<string>;
}
/** Only verified's own green verdict can consume an approval. */
export function absorbedCountApprovals(backend: CountBackend, base: Pick<ReturnType<typeof readSnapshots>, "revision" | "verdict"> | null | undefined): readonly string[] {
  return base?.verdict?.verdict === "pass" && base.verdict.revision === base.revision
    ? base.verdict.backends.find(one => one.backend === backend)?.absorbed ?? [] : [];
}

/** Controller preflight checks scope and evidence before identities are measured. */
export function checkCountAcceptances(backend: CountBackend, acceptances: readonly CountAcceptance[], absorbed: readonly string[],
  identities?: ReadonlyMap<string, CountIdentity>, readEvidence = readAcceptanceEvidence, scope?: CountApprovalScope) {
  const matching = new Map<string, { entry: CountAcceptance; evidenceValid: boolean }>();
  const verdict: CountApprovalVerdict = { acceptedRises: [], droppedAcceptances: [], absorbedAcceptances: [], inertAcceptances: [], absorbed: [] };
  for (const entry of acceptances) {
    if (entry.backend !== backend) continue;
    const { path } = entry, name = acceptanceName(entry), digest = acceptanceDigest(entry);
    const consumed = absorbed.includes(digest);
    if (consumed) verdict.absorbed.push(digest);
    const identity = identities?.get(path);
    if (scope && !scope.ownerCases.has(path)) {
      verdict.inertAcceptances.push({ path, text: `${name}; case absent from the policy's tree; removable` });
      continue;
    }
    if ((scope && !scope.cases.has(path)) || (identities && !identity)) {
      const reason = scope?.cases.has(path) ? "case not selected" : "case absent from the measured tree";
      verdict.inertAcceptances.push({ path, text: `${name}; ${reason}` });
      continue;
    }
    if (consumed) {
      verdict.absorbedAcceptances.push({ path, text: `${name}; absorbed by verified's snapshot and removable` });
      continue;
    }
    const changed = identity
      ? [entry.source !== identity.source && "source", entry.driver !== identity.driver && "driver"].filter(Boolean).join(" and ") : "";
    const identityProblem = changed ? `${changed} identity changed` : undefined;
    const problem = identityProblem ?? evidenceProblem(entry, readEvidence);
    if (problem) verdict.droppedAcceptances.push({ path, text: `${name}; ${problem}`, cause: identityProblem ? "identity" : "evidence" });
    if (!identityProblem) matching.set(path, { entry, evidenceValid: !problem });
  }
  return { matching, verdict };
}

export interface CountComparison extends CountApprovalVerdict {
  backend: CountBackend;
  /** Red: a rise past the band, or a comparable count lost by the row's own run. */
  rose: CountLine[]; lost: CountLine[];
  /** A comparable count the instrument could not take: the comparison holds. */
  held: CountLine[];
  /** Written at acceptance: a drop past the band, a new row, a row whose identity changed. */
  dropped: CountLine[]; pending: CountLine[]; invalidated: CountLine[];
  /** Left out: a recorded case that no longer exists, a row with nothing to count. */
  gone: CountLine[]; unmeasured: CountLine[];
  /** A move past the band its own repeat did not reproduce: the base row stays, and the row is named. */
  unsteady: CountLine[];
  /** Red: a row unsteady on UNSTEADY_LIMIT consecutive accepted revisions, which the gate cannot stay blind on, unless it is declared with its issue. */
  stuck: CountLine[];
  /** Each unsteady row's consecutive accepted revisions unsteady, this one included: the snapshot carries it on. */
  streaks: Record<string, number>;
  kept: number;
  /** The snapshot this comparison accepts at the measured revision, when nothing is red or held. */
  snapshot: CountSnapshot;
}

export function emptyCountComparison(backend: CountBackend, revision: string): CountComparison {
  return { backend, rose: [], lost: [], held: [], dropped: [], pending: [], invalidated: [], gone: [], unmeasured: [], unsteady: [], stuck: [], streaks: {}, kept: 0,
    acceptedRises: [], droppedAcceptances: [], absorbedAcceptances: [], inertAcceptances: [], absorbed: [],
    snapshot: { metadata: { version: 1, backend, revision }, rows: [] } };
}

/** A row declared unsteady: its count is known not to be a function of the binary alone, until its open issue is fixed. */
export interface KnownUnsteady { issue: number; why: string }

/** The consecutive accepted revisions a row may be unsteady on before it is red (#1083's approval). */
export const UNSTEADY_LIMIT = 3;

/** The comparable base rows whose count moved past the band: each is counted again before it decides anything. */
export function movedRows({ base, identities, observations, band }: {
  base: CountSnapshot | null; identities: ReadonlyMap<string, CountIdentity>;
  observations: ReadonlyMap<string, CountObservation>; band: number;
}): string[] {
  return (base?.rows ?? []).filter(({ path, value }) => {
    const observed = observations.get(path);
    return sameCountIdentity(value, identities.get(path)) && observed?.kind === "counted" && observed.reps === value.reps
      && changeBasisPoints(value, observed).exceeds(band) !== 0;
  }).map(row => row.path);
}

/**
 * One backend's measured rows against its base snapshot, under the column's
 * band (count-bands.json, basis points). `base` null is an explicit seeding:
 * every count is new. `identities` names every benchmark case now, with its
 * source and driver identity; a base row whose identity differs is not
 * compared, and its new count is written as pending. Comparable rows must
 * use their base repetitions for both the candidate and any repeat.
 *
 * A move past the band decides only when it reproduces: `repeats` holds a
 * second count of each moved row (movedRows), which must agree with the
 * first inside the band. One that does not is unsteady: its count is not a
 * function of the binary alone, so the base row stays and the row is named.
 * A moved row with no repeat holds. `streaks` are the base's own (its
 * accepting run's): a row unsteady on UNSTEADY_LIMIT consecutive accepted
 * revisions, this one included, is red by name.
 *
 * An agreeing repeat proves nothing of a row known to take more than one
 * value: both counts can land in the same mode that is not the base's. So a
 * moved row that `known` declares (KNOWN_UNSTEADY, each with its open issue)
 * is unsteady on every move, never a decided rise or drop, is named in every
 * run with its issue, and is never red by streak: the issue already says
 * the gate is blind to it until fixed. An undeclared row's streak counts
 * only disagreeing pairs, so a row newly shown to take several values is
 * named and then red by name until it is declared or fixed; an agreeing
 * pair still decides its move, so one stray disagreement never stops a real
 * change from moving its base.
 */
export function compareCounts({ backend, base, revision, identities, observations, repeats = new Map(), streaks = {}, known = new Map(), band,
  acceptances = [], absorbed = [], readEvidence = readAcceptanceEvidence, approvalScope }: {
  backend: CountBackend; base: CountSnapshot | null; revision: string;
  identities: ReadonlyMap<string, CountIdentity>;
  observations: ReadonlyMap<string, CountObservation>; repeats?: ReadonlyMap<string, CountObservation>;
  streaks?: Readonly<Record<string, number>>; known?: ReadonlyMap<string, KnownUnsteady>; band: number;
  acceptances?: readonly CountAcceptance[]; absorbed?: readonly string[]; readEvidence?: (path: string) => Uint8Array; approvalScope?: CountApprovalScope;
}): CountComparison {
  hex(revision, 40, "the measured revision");
  assert.ok(Number.isSafeInteger(band) && band >= 0, `native counts: band ${band} is not a whole number of basis points`);
  if (base) assert.equal(base.metadata.backend, backend, `native counts: a ${base.metadata.backend} base for ${backend}`);
  const approval = checkCountAcceptances(backend, acceptances, absorbed, identities, readEvidence, approvalScope);
  const result = { ...emptyCountComparison(backend, revision), ...approval.verdict };
  const recorded = new Map((base?.rows ?? []).map(row => [row.path, row.value]));
  for (const [path, row] of recorded) if (!identities.has(path)) result.gone.push({ path, text: `no longer a benchmark case; its row at ${row.commit.slice(0, 12)} is dropped` });
  for (const [path, identity] of [...identities].sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0)) {
    const observed = observations.get(path) ?? { kind: "missing", reason: "the count run named no result for this row" };
    const before = recorded.get(path);
    const comparable = before !== undefined && sameCountIdentity(before, identity);
    const again = repeats.get(path);
    const wrongRepeat = comparable && again?.kind === "counted" && again.reps !== before.reps
      ? `repeat counted ${again.reps} repetitions; base requires ${before.reps}` : undefined;
    const fresh = (cell: { instructions: number; reps: number }): CountRow => ({ ...identity, commit: revision, instructions: cell.instructions, reps: cell.reps });
    if (observed.kind === "counted") {
      if (!comparable) {
        const changed = before === undefined ? undefined : [before.source !== identity.source && "source", before.driver !== identity.driver && "driver"].filter(Boolean).join(" and ");
        (changed ? result.invalidated : result.pending).push({ path, text: changed
          ? `${changed} identity changed since ${before!.commit.slice(0, 12)}; ${perOp(observed)} per op is recorded fresh`
          : `${perOp(observed)} per op, new` });
        result.snapshot.rows.push({ path, value: fresh(observed) });
        continue;
      }
      const wrongCandidate = observed.reps !== before.reps
        ? `candidate counted ${observed.reps} repetitions; base requires ${before.reps}` : undefined;
      const wrongWork = wrongCandidate ?? wrongRepeat;
      if (wrongWork) {
        result.held.push({ path, text: wrongWork });
        continue;
      }
      const change = changeBasisPoints(before, observed), direction = change.exceeds(band);
      const text = `${perOp(before)} -> ${perOp(observed)} per op (${change.shown >= 0 ? "+" : ""}${change.shown} bp, band ${band} bp; base measured at ${before.commit.slice(0, 12)})`;
      if (direction !== 0) {
        if (again?.kind !== "counted") {
          result.held.push({ path, text: `${text}; its repeat ${again ? `failed: ${again.kind === "launch" ? "a launch row" : again.reason}` : "was not taken"}` });
          continue;
        }
        const spread = changeBasisPoints(observed, again), declared = known.get(path);
        const disagrees = spread.exceeds(band) !== 0;
        if (disagrees || declared) {
          const streak = (streaks[path] ?? 0) + 1;
          const why = disagrees ? `but its repeat counted ${perOp(again)} per op (${spread.shown >= 0 ? "+" : ""}${spread.shown} bp from the first)`
            : `and its repeat agrees (${perOp(again)} per op), but the row is known unsteady (#${declared!.issue}: ${declared!.why}), so an agreeing pair proves nothing`;
          const line = `${text}, ${why}; the base row stays; unsteady for ${streak} accepted revision(s) running`;
          result.streaks[path] = streak;
          if (streak >= UNSTEADY_LIMIT && !declared) result.stuck.push({ path, text: `unsteady for ${streak} mains: ${line}` });
          else result.unsteady.push({ path, text: line });
          result.snapshot.rows.push({ path, value: before });
          continue;
        }
      }
      if (direction > 0 && again?.kind === "counted") {
        const matching = approval.matching.get(path);
        const line = `${text}; its repeat agrees (${perOp(again)} per op)`;
        if (matching && [observed, again].every(count =>
          changeBasisPoints({ instructions: matching.entry.perOp, reps: 1 }, count).exceeds(band) <= 0)) {
          // A rise within the approval is already red if its evidence failed.
          if (matching.evidenceValid) {
            const { entry } = matching;
            result.acceptedRises.push({ path, text: `${line}; ${acceptanceName(entry)}; evidence ${entry.evidence} (SHA-256 ${entry.sha256})` });
            result.absorbed.push(acceptanceDigest(entry));
            result.snapshot.rows.push({ path, value: fresh(observed) });
          }
        } else {
          if (matching) result.droppedAcceptances.push({ path, text: `${acceptanceName(matching.entry)}; a count exceeds the approved count by more than the ${band} bp band`, cause: "count" });
          result.rose.push({ path, text: line });
        }
      } else if (direction < 0) { result.dropped.push({ path, text }); result.snapshot.rows.push({ path, value: fresh(observed) }); }
      else { result.kept++; result.snapshot.rows.push({ path, value: before }); }
      continue;
    }
    const reason = observed.kind === "launch" ? "a launch row, never counted" : observed.reason;
    const why = wrongRepeat ? `${reason}. ${wrongRepeat}` : reason;
    if (!comparable) {
      result.unmeasured.push({ path, text: before ? `identity changed, and no count now: ${why}` : why });
      continue;
    }
    const was = `${perOp(before)} per op at ${before.commit.slice(0, 12)}`;
    if (observed.kind === "missing" || (observed.kind === "failed" && observed.stage === "instrument"))
      result.held.push({ path, text: `${was}; the count instrument failed: ${why}` });
    else result.lost.push({ path, text: `${was}; no count now: ${why}` });
  }
  return result;
}

/** The step's verdict over every backend: red over held over green. */
export type CountVerdict = {
  version: 1; revision: string; base: string | null;
  verdict: "pass" | "fail" | "held";
  /** Why it holds before any comparison (a refused base, a stale binary), when it does. */
  refused?: string;
  /** Snapshots written before owner approvals have no approval verdict fields. */
  backends: (Omit<CountComparison, "snapshot" | keyof CountApprovalVerdict> & Partial<CountApprovalVerdict>)[];
  /** Each row's count run wall time, seconds: the next run starts the longest first. */
  walls: Record<string, number>;
};
export function verdictOf(comparisons: readonly CountComparison[]): CountVerdict["verdict"] {
  return comparisons.some(one => one.rose.length || one.lost.length || one.stuck.length || one.droppedAcceptances.length) ? "fail" : comparisons.some(one => one.held.length) ? "held" : "pass";
}

/** Read and check an accepted snapshot directory: both backends, at the revision its name says. */
export function readSnapshots(directory: string) {
  const revision = hex(basename(directory), 40, `snapshot directory ${directory}'s name`);
  const before = statSync(directory, { bigint: true, throwIfNoEntry: false });
  const hash = (bytes: Uint8Array) => createHash("sha256").update(bytes).digest("hex");
  const contents: (string | null)[] = [];
  const snapshots = new Map<CountBackend, CountSnapshot>();
  for (const backend of COUNT_BACKENDS) {
    const file = join(directory, `${backend}.tsv`);
    assert.ok(existsSync(file), `native counts: ${file} is missing`);
    const bytes = readFileSync(file);
    contents.push(hash(bytes));
    const snapshot = parseCountSnapshot(bytes.toString("utf8"));
    assert.equal(snapshot.metadata.backend, backend, `native counts: ${file} holds ${snapshot.metadata.backend}'s rows`);
    assert.equal(snapshot.metadata.revision, revision, `native counts: ${file} was accepted at ${snapshot.metadata.revision.slice(0, 12)}, not ${revision.slice(0, 12)}`);
    snapshots.set(backend, snapshot);
  }
  const file = join(directory, "verdict.json");
  const bytes = existsSync(file) ? readFileSync(file) : null;
  contents.push(bytes === null ? null : hash(bytes));
  const after = statSync(directory, { bigint: true });
  assert.ok(before?.dev === after.dev && before.ino === after.ino, `native counts: snapshot ${directory} changed while being read`);
  const verdict = bytes === null ? null : JSON.parse(bytes.toString("utf8")) as CountVerdict;
  const fingerprint = hash(Buffer.from(JSON.stringify(contents)));
  return { revision, snapshots, verdict, fingerprint };
}

const syncDirectory = (path: string) => { const fd = openSync(path, "r"); try { fsyncSync(fd); } finally { closeSync(fd); } };

/** Write a revision's snapshots and verdict into `store` at once: a reader sees the old directory or the new, never a part. */
export function writeSnapshots(store: string, snapshots: readonly CountSnapshot[], verdict: CountVerdict): string {
  const revision = hex(verdict.revision, 40, "the accepted revision");
  assert.deepEqual(snapshots.map(one => one.metadata.backend).sort(), [...COUNT_BACKENDS].sort(), "native counts: a snapshot names every backend once");
  for (const one of snapshots) assert.equal(one.metadata.revision, revision, `native counts: a ${one.metadata.backend} snapshot of ${one.metadata.revision.slice(0, 12)} in ${revision.slice(0, 12)}'s`);
  mkdirSync(store, { recursive: true });
  const partial = join(store, `.${revision}.${randomUUID()}`), target = join(store, revision);
  try {
    mkdirSync(partial);
    for (const one of snapshots) durableBytes(join(partial, `${one.metadata.backend}.tsv`), serializeCountSnapshot(one));
    durableRecord(join(partial, "verdict.json"), verdict);
    if (existsSync(target)) {
      const old = join(store, `.${revision}.replaced.${randomUUID()}`);
      renameSync(target, old); renameSync(partial, target); rmSync(old, { recursive: true, force: true });
    } else renameSync(partial, target);
    syncDirectory(store);
  } finally { rmSync(partial, { recursive: true, force: true }); }
  return target;
}

/** The revisions `store` holds a snapshot of, leaving any partial write aside. */
export function storedRevisions(store: string): string[] {
  if (!existsSync(store)) return [];
  return readdirSync(store).filter(name => /^[0-9a-f]{40}$/.test(name)).sort();
}

/**
 * Remove every snapshot but those `keep` names, and any partial write a
 * stopped writer left. Returns what it removed.
 */
export function pruneSnapshots(store: string, keep: ReadonlySet<string>): string[] {
  if (!existsSync(store)) return [];
  const removed: string[] = [];
  for (const name of readdirSync(store)) {
    const partial = name.startsWith(".");
    if (!partial && (!/^[0-9a-f]{40}$/.test(name) || keep.has(name))) continue;
    rmSync(join(store, name), { recursive: true, force: true }); removed.push(name);
  }
  return removed;
}
