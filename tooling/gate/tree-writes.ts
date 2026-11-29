// What the gate's steps wrote inside the checked tree, and which step wrote it.
//
// **A step writes only its own outputs: the tree's `target/`, the run's
// directory and its temporary.** Everything else in the checked tree is the
// change under test, read by concurrent steps: on 2026-11-27 a Rust test built
// the tree's own workspace fixture, `nts build` created `<root>/.nts/deps.lock`,
// and a tooling test deriving the tree's reader membership at the same moment
// failed with "reader batch membership changed" (#1108). Nothing named the
// writer; it took a day of timestamps to find it.
//
// The runner lists the tree before its first step and again as each step ends,
// after its scope drained, and compares each listing with the one before.
// The walk is `lstat` only: a link is recorded by its target text and never
// followed, so `third_party/*` links into the main checkout are one entry each.
// A directory's own mtime is part of its entry, so a file created and removed
// between two listings still shows as its directory's membership change.
//
// **A change is pinned on one step only when its timestamp proves it.** Its
// time (the entry's mtime; for a removal, its parent's) must fall after the
// previous listing began and before this one ended, and inside exactly one
// step's window. Anything else -- windows that overlap at that moment, or a
// time outside the interval, as `cp -a` or `tar` preserve it -- is named with
// every step that ran in the interval as a candidate, and makes the run red
// without failing any one of them. An entry the walk cannot read fails the
// audit by name; it is never skipped.
//
// **Known writers wait on their own fixes, and the list only shrinks.**
// `KNOWN_WRITERS` names each writer the audit found when it was introduced:
// its paths, its steps and its open issue. A write it covers is still
// reported, with that issue, and changes no verdict; any other write is red.
// Each writer's fix deletes its entry in the same commit.

import { lstatSync, readdirSync, readlinkSync } from "node:fs";
import { join, relative, isAbsolute, sep } from "node:path";

export type TreeEntry = { kind: "file" | "directory" | "link" | "other"; size: number; mtimeNs: bigint; ino: bigint; link?: string };
export type TreeListing = Map<string, TreeEntry>;
export type TreeChange = { path: string; change: "created" | "modified" | "removed"; kind: TreeEntry["kind"]; atMs: number | null };
export type SharedWrite = TreeChange & { candidates: string[] };
export type KnownWrite = TreeChange & { candidates: string[]; issue: number; tracked: boolean };

/**
 * A writer inside the tree whose fix is its own open issue. `paths` are
 * tree-relative patterns: `*` is any part of one segment, `**` any number of
 * whole segments (none included), so `a/**` is `a` and everything below it.
 */
export type KnownWriter = { issue: number; steps: readonly string[]; paths: readonly string[] };

export const KNOWN_WRITERS: readonly KnownWriter[] = [
  // nts-suite writes the corpus page of the tree it was built in.
  { issue: 1182, steps: ["corpus"], paths: ["results/suite/corpus.md"] },
  // Each refusal fixture is compiled in place, publishing its GI packages there.
  { issue: 1183, steps: ["blockers"], paths: ["tests/refusals/*/node_modules/@nts/**", "tests/refusals/*/.nts-publication-lock"] },
  // Each interop project is built in place: its cache, published packages and build output.
  { issue: 1184, steps: ["interop"], paths: [
    "tests/interop/**/.nts/**",
    "tests/interop/**/node_modules/@nts/**",
    "tests/interop/android-shape/target/**",
    "tests/interop/java-from-ts/target/**",
    "tests/interop/ts-from-java/target/**",
    "tests/interop/macos-spm/.build/**",
  ] },
  // check-refusals.sh probes each claim by rewriting the tracked source in place.
  { issue: 1185, steps: ["interop"], paths: [
    "tests/interop/android-shape/src/refused.ts",
    "tests/interop/android-shape/src/refused.ts.probing",
    "tests/interop/java-from-ts/src/refused.ts",
    "tests/interop/java-from-ts/src/refused.ts.probing",
  ] },
];

/** A `KnownWriter` path pattern as an anchored expression over tree-relative paths. */
export function knownPathPattern(pattern: string): RegExp {
  const segments = pattern.split("/");
  if (pattern === "" || pattern.startsWith("/") || segments.some(s => s === "" || s === "." || s === ".." || (s.includes("**") && s !== "**")))
    throw new Error(`not a tree path pattern: ${pattern}`);
  // `source` always ends where a segment may start (empty, or after a `/`).
  let source = "";
  segments.forEach((segment, i) => {
    const last = i === segments.length - 1;
    if (segment === "**") source = last ? (source === "" ? ".*" : `${source.slice(0, -1)}(?:/.*)?`) : `${source}(?:[^/]+/)*`;
    else source += segment.split("*").map(part => part.replace(/[.+?^${}()|[\]\\]/g, "\\$&")).join("[^/]*") + (last ? "" : "/");
  });
  return new RegExp(`^${source}$`);
}

type Placed = { path: string; kind: TreeEntry["kind"]; candidates: readonly string[] };

/**
 * The writes a known writer covers, each with its issue. A write is covered
 * when its path matches one of the writer's patterns and one of the writer's
 * steps could have made it. A directory that changed is covered when at least
 * one entry directly in it changed in the same listing and every such entry
 * is covered: a directory that only gained a known writer's output is that
 * writer's, and one whose change shows no entry proves nothing.
 */
export function coveredWrites(changes: readonly Placed[], writers: readonly KnownWriter[]): Map<string, number> {
  const matchers = writers.map(writer => ({ writer, patterns: writer.paths.map(knownPathPattern) }));
  const children = new Map<string, string[]>();
  for (const change of changes) {
    if (change.path === ".") continue;
    const parent = parentOf(change.path);
    children.set(parent, [...children.get(parent) ?? [], change.path]);
  }
  const depth = (path: string) => path === "." ? 0 : path.split("/").length;
  const covered = new Map<string, number>();
  for (const change of [...changes].sort((a, b) => depth(b.path) - depth(a.path))) {
    const match = matchers.find(({ writer, patterns }) =>
      patterns.some(p => p.test(change.path)) && writer.steps.some(step => change.candidates.includes(step)));
    if (match) { covered.set(change.path, match.writer.issue); continue; }
    if (change.kind !== "directory") continue;
    const inside = children.get(change.path) ?? [];
    if (inside.length > 0 && inside.every(path => covered.has(path))) covered.set(change.path, covered.get(inside[0]!)!);
  }
  return covered;
}

/** Entries below the tree that are not its content: git's own state, and the outputs steps own. */
export function sanctionedOutputs(root: string, target: string): string[] {
  const own = relative(root, target);
  const inside = own !== "" && !own.startsWith("..") && !isAbsolute(own);
  // `target/` is the tree's build output whatever CARGO_TARGET_DIR says: the
  // runner keeps its scope owner there (run.mjs).
  return [...new Set([".git", "target", ...(inside ? [own.split(sep).join("/")] : [])])];
}

export class TreeAuditError extends Error {}

/** Every entry under `root` but the excluded relative paths, without following a link. */
export function listTree(root: string, excluded: readonly string[]): TreeListing {
  const skip = new Set(excluded);
  const listing: TreeListing = new Map();
  const visit = (dir: string, rel: string) => {
    let names: string[];
    try { names = readdirSync(dir); }
    catch (error) {
      // Removed while it was walked: its parent's mtime carries the change.
      if ((error as NodeJS.ErrnoException).code === "ENOENT" && rel !== "") return;
      throw new TreeAuditError(`the tree audit cannot read ${rel || "."}: ${(error as Error).message}`);
    }
    for (const name of names) {
      const path = rel === "" ? name : `${rel}/${name}`;
      if (skip.has(path)) continue;
      const full = join(dir, name);
      let stat;
      try { stat = lstatSync(full, { bigint: true }); }
      catch (error) {
        if ((error as NodeJS.ErrnoException).code === "ENOENT") continue;
        throw new TreeAuditError(`the tree audit cannot read ${path}: ${(error as Error).message}`);
      }
      const kind = stat.isDirectory() ? "directory" : stat.isFile() ? "file" : stat.isSymbolicLink() ? "link" : "other";
      const entry: TreeEntry = { kind, size: kind === "directory" ? 0 : Number(stat.size), mtimeNs: stat.mtimeNs, ino: stat.ino };
      if (kind === "link") {
        try { entry.link = readlinkSync(full); }
        catch (error) { throw new TreeAuditError(`the tree audit cannot read link ${path}: ${(error as Error).message}`); }
      }
      listing.set(path, entry);
      if (kind === "directory") visit(full, path);
    }
  };
  // The root's own mtime: an entry created and removed directly in it.
  try {
    const stat = lstatSync(root, { bigint: true });
    listing.set(".", { kind: "directory", size: 0, mtimeNs: stat.mtimeNs, ino: stat.ino });
  } catch (error) { throw new TreeAuditError(`the tree audit cannot read the tree ${root}: ${(error as Error).message}`); }
  visit(root, "");
  return listing;
}

const same = (a: TreeEntry, b: TreeEntry) =>
  a.kind === b.kind && a.size === b.size && a.mtimeNs === b.mtimeNs && a.ino === b.ino && a.link === b.link;
const ms = (ns: bigint) => Number(ns / 1_000_000n);
const parentOf = (path: string) => path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : ".";

/** What differs between two listings, each change with the time its entry says it happened. */
export function diffListings(before: TreeListing, after: TreeListing): TreeChange[] {
  const changes: TreeChange[] = [];
  for (const [path, entry] of after) {
    const was = before.get(path);
    if (!was) changes.push({ path, change: "created", kind: entry.kind, atMs: ms(entry.mtimeNs) });
    else if (!same(was, entry)) changes.push({ path, change: "modified", kind: entry.kind, atMs: ms(entry.mtimeNs) });
  }
  for (const [path, was] of before) {
    if (after.has(path)) continue;
    const parent = after.get(parentOf(path));
    changes.push({ path, change: "removed", kind: was.kind, atMs: parent ? ms(parent.mtimeNs) : null });
  }
  // What a reader notices first: entries that appeared or went, then content,
  // then a directory whose membership moved (often only the parent of those).
  const rank = (c: TreeChange) => c.change !== "modified" ? 0 : c.kind !== "directory" ? 1 : 2;
  return changes.sort((a, b) => rank(a) - rank(b) || (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
}

type Window = { start: number; end: number | null };

export type TreeWriteAuditOptions = {
  excluded: readonly string[];
  clock?: () => number;
  list?: (root: string, excluded: readonly string[]) => TreeListing;
  known?: readonly KnownWriter[];
  /** The tree's tracked files (`git ls-files`), or why they could not be listed. */
  tracked?: ReadonlySet<string> | { error: string };
};

/** The run's tree listings, and the writes they pinned on steps. */
export class TreeWriteAudit {
  readonly root: string;
  readonly excluded: readonly string[];
  readonly #clock: () => number;
  readonly #list: (root: string, excluded: readonly string[]) => TreeListing;
  #listing: TreeListing | undefined;
  #listedFrom = 0;
  readonly #windows = new Map<string, Window>();
  readonly #sole = new Map<string, TreeChange[]>();
  readonly shared: SharedWrite[] = [];
  /** Writes a known writer covers: reported with its issue, no verdict changed. */
  readonly known: KnownWrite[] = [];
  readonly #writers: readonly KnownWriter[];
  readonly #tracked: ReadonlySet<string> | { error: string };
  /** The first listing that could not be read: the audit's own failure. */
  failure: string | undefined;
  /** Each listing's duration, for the run's summary. */
  readonly walksMs: number[] = [];

  constructor(root: string, options: TreeWriteAuditOptions) {
    this.root = root;
    this.excluded = options.excluded;
    this.#clock = options.clock ?? Date.now;
    this.#list = options.list ?? listTree;
    this.#writers = options.known ?? KNOWN_WRITERS;
    this.#tracked = options.tracked ?? new Set();
  }

  /** The baseline: whatever the tree holds before the first step starts is not a step's write. */
  begin(): void {
    // An excused write to a tracked file is named as one; unknown tracking would hide it.
    if ("error" in this.#tracked) { this.failure ??= `the tree audit cannot list the tracked files: ${this.#tracked.error}`; return; }
    const from = this.#clock();
    try { this.#listing = this.#list(this.root, this.excluded); }
    catch (error) { this.#fail(error); return; }
    this.walksMs.push(this.#clock() - from);
    this.#listedFrom = from;
  }

  /** Call before the step's process is started. */
  started(step: string): void { this.#windows.set(step, { start: this.#clock(), end: null }); }

  /** Call once the step's scope drained: nothing of it can write any more. */
  ended(step: string): void {
    const window = this.#windows.get(step);
    if (window && window.end === null) window.end = this.#clock();
  }

  /** List the tree again and pin what changed since the last listing. */
  scan(): void {
    if (!this.#listing || this.failure) return;
    const from = this.#clock();
    let now: TreeListing;
    try { now = this.#list(this.root, this.excluded); }
    catch (error) { this.#fail(error); return; }
    const to = this.#clock();
    this.walksMs.push(to - from);
    const since = this.#listedFrom;
    // The steps that ran at some moment of the interval this listing covers.
    const active = [...this.#windows].filter(([, w]) => w.start <= to && (w.end === null || w.end >= since)).map(([name]) => name);
    const placed = diffListings(this.#listing, now).map(change => {
      const at = change.atMs;
      const holders = at === null || at < since || at > to ? [] :
        active.filter(name => { const w = this.#windows.get(name)!; return w.start <= at && (w.end === null || at <= w.end); });
      return { change, holders, candidates: holders.length === 1 ? holders : [...active].sort() };
    });
    const covered = coveredWrites(placed.map(({ change, candidates }) => ({ path: change.path, kind: change.kind, candidates })), this.#writers);
    for (const { change, holders, candidates } of placed) {
      const issue = covered.get(change.path);
      if (issue !== undefined) this.known.push({ ...change, candidates, issue, tracked: this.#isTracked(change.path) });
      else if (holders.length === 1) {
        const step = holders[0]!;
        this.#sole.set(step, [...this.#sole.get(step) ?? [], change]);
      } else this.shared.push({ ...change, candidates });
    }
    this.#listing = now;
    this.#listedFrom = from;
  }

  /** The writes pinned on `step` alone, handed over once. */
  takeSole(step: string): TreeChange[] {
    const writes = this.#sole.get(step) ?? [];
    this.#sole.delete(step);
    return writes;
  }

  /** Steps still holding pinned writes no `takeSole` consumed (a run that stopped before they ended). */
  unclaimed(): string[] { return [...this.#sole.keys()].sort(); }

  /** Whether the audit says nothing against the run as a whole. */
  get clean(): boolean { return this.failure === undefined && this.shared.length === 0; }

  #isTracked(path: string): boolean { return !("error" in this.#tracked) && this.#tracked.has(path); }

  #fail(error: unknown): void {
    if (!(error instanceof TreeAuditError)) throw error;
    this.failure ??= error.message;
  }
}

const when = (atMs: number | null) => atMs === null ? "at an unknown time" : `at ${new Date(atMs).toISOString()}`;

/** One line per write, for a step's log and the run's summary. */
export function describeWrite(change: TreeChange): string {
  const what = change.change === "modified" && change.kind === "directory" ? `changed the membership of ${change.path}/` : `${change.change} ${change.path}`;
  return `${what} inside the checked tree ${when(change.atMs)}`;
}

/** The reason a step fails for its writes. */
export function soleWriteReason(writes: readonly TreeChange[]): string {
  const first = writes[0]!;
  const what = first.change === "modified" && first.kind === "directory" ? `changed the membership of ${first.path}/` : `${first.change} ${first.path}`;
  return `wrote inside the checked tree: ${what}${writes.length > 1 ? ` and ${writes.length - 1} more` : ""}`;
}

/** The run-level lines for writes no single step is proved to have made, and for the audit's own failure. */
export function sharedWriteLines(audit: TreeWriteAudit): string[] {
  const lines = audit.shared.map(write =>
    `tree write: ${describeWrite(write)}; written by one of: ${write.candidates.join(", ") || "no step (before the first step or after the last)"}`);
  if (audit.failure) lines.push(`tree audit: ${audit.failure}`);
  return lines;
}

/**
 * The lines for writes known writers covered: one per issue, and one per
 * tracked file each changed, which stays visible however it is excused.
 */
export function knownWriteLines(audit: TreeWriteAudit): string[] {
  const byIssue = new Map<number, KnownWrite[]>();
  for (const write of audit.known) byIssue.set(write.issue, [...byIssue.get(write.issue) ?? [], write]);
  const tracked = audit.known.filter(write => write.tracked).map(write =>
    `tracked file changed (excused by #${write.issue}): ${describeWrite(write)}; written by one of: ${write.candidates.join(", ")}`);
  return [...tracked, ...[...byIssue].sort(([a], [b]) => a - b).map(([issue, writes]) => {
    // Files say what was written; a directory is named only when nothing else changed.
    const files = writes.filter(w => w.kind !== "directory");
    const examples = (files.length ? files : writes).slice(0, 2).map(w => w.path);
    return `tree write, known (#${issue}): ${writes.length} write${writes.length === 1 ? "" : "s"} inside the checked tree${examples.length ? `, such as ${examples.join(", ")}` : ""}; written by one of: ${[...new Set(writes.flatMap(w => w.candidates))].sort().join(", ")}`;
  })];
}
