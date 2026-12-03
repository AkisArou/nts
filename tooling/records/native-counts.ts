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
import { basename, join } from "node:path";
import { durableBytes, durableRecord } from "../gate/durable-record.ts";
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
    assert.match(path, /^benchmarks\/cases\/[A-Za-z0-9][A-Za-z0-9_.-]*$/, `native counts: invalid benchmark case path ${path}`);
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
export interface CountComparison {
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
export function compareCounts({ backend, base, revision, identities, observations, repeats = new Map(), streaks = {}, known = new Map(), band }: {
  backend: CountBackend; base: CountSnapshot | null; revision: string;
  identities: ReadonlyMap<string, CountIdentity>;
  observations: ReadonlyMap<string, CountObservation>; repeats?: ReadonlyMap<string, CountObservation>;
  streaks?: Readonly<Record<string, number>>; known?: ReadonlyMap<string, KnownUnsteady>; band: number;
}): CountComparison {
  hex(revision, 40, "the measured revision");
  assert.ok(Number.isSafeInteger(band) && band >= 0, `native counts: band ${band} is not a whole number of basis points`);
  if (base) assert.equal(base.metadata.backend, backend, `native counts: a ${base.metadata.backend} base for ${backend}`);
  const result: CountComparison = { backend, rose: [], lost: [], held: [], dropped: [], pending: [], invalidated: [], gone: [], unmeasured: [], unsteady: [], stuck: [], streaks: {}, kept: 0,
    snapshot: { metadata: { version: 1, backend, revision }, rows: [] } };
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
      if (direction > 0) result.rose.push({ path, text: `${text}; its repeat agrees (${perOp(repeats.get(path) as { instructions: number; reps: number })} per op)` });
      else if (direction < 0) { result.dropped.push({ path, text }); result.snapshot.rows.push({ path, value: fresh(observed) }); }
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
  backends: Omit<CountComparison, "snapshot">[];
  /** Each row's count run wall time, seconds: the next run starts the longest first. */
  walls: Record<string, number>;
};
export function verdictOf(comparisons: readonly CountComparison[]): CountVerdict["verdict"] {
  return comparisons.some(one => one.rose.length || one.lost.length || one.stuck.length) ? "fail" : comparisons.some(one => one.held.length) ? "held" : "pass";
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
