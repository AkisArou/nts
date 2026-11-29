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

import { lstatSync, readdirSync, readlinkSync } from "node:fs";
import { join, relative, isAbsolute, sep } from "node:path";

export type TreeEntry = { kind: "file" | "directory" | "link" | "other"; size: number; mtimeNs: bigint; ino: bigint; link?: string };
export type TreeListing = Map<string, TreeEntry>;
export type TreeChange = { path: string; change: "created" | "modified" | "removed"; kind: TreeEntry["kind"]; atMs: number | null };
export type SharedWrite = TreeChange & { candidates: string[] };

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
  /** The first listing that could not be read: the audit's own failure. */
  failure: string | undefined;
  /** Each listing's duration, for the run's summary. */
  readonly walksMs: number[] = [];

  constructor(root: string, options: TreeWriteAuditOptions) {
    this.root = root;
    this.excluded = options.excluded;
    this.#clock = options.clock ?? Date.now;
    this.#list = options.list ?? listTree;
  }

  /** The baseline: whatever the tree holds before the first step starts is not a step's write. */
  begin(): void {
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
    for (const change of diffListings(this.#listing, now)) {
      const at = change.atMs;
      const holders = at === null || at < since || at > to ? [] :
        active.filter(name => { const w = this.#windows.get(name)!; return w.start <= at && (w.end === null || at <= w.end); });
      if (holders.length === 1) {
        const step = holders[0]!;
        this.#sole.set(step, [...this.#sole.get(step) ?? [], change]);
      } else {
        this.shared.push({ ...change, candidates: [...active].sort() });
      }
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
