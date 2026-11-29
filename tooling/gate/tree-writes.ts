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
// It runs on a thread of its own, which keeps the previous listing and sends
// back only what changed (tree-walker.ts), so the runner keeps starting
// steps, timing bounds and sampling memory while it walks. A directory's
// entry is the stat that brackets the read of its members. A directory's
// own mtime is part of its entry, so a file created and
// removed between two listings still shows as its directory's membership
// change. A directory the walk cannot enter is a change of its own, dated by
// its ctime (a mode change moves ctime, not mtime), and the walk goes on
// around it; what it hides is not reported again as removed.
//
// **Every write fails a step, and a change is pinned on one step only when its
// timestamp proves it.** Its time (the entry's mtime; for a removal, its
// nearest surviving ancestor's) must fall after the previous listing began and
// before this one ended, and inside exactly one step's window. That step fails
// with the write. Anything else -- windows that overlap at that moment, or a
// time outside the interval, as `cp -a` or `tar` preserve it -- fails every
// step that ran in the interval, each naming the others as the other possible
// writers: a landing stops at the first, and a culprit search sees a red
// step. A write no step can have made (after the last step drained) and an
// audit that cannot list the tree at all (its root, the tracked files, or an
// entry unreadable before the first step) prove nothing about the change: the
// runner holds the run's passing steps by name instead (run.mjs).
//
// **Known writers wait on their own fixes, and the list only shrinks.**
// `KNOWN_WRITERS` names each writer the audit found when it was introduced:
// its paths, its steps and its open issue. A write it covers is still
// reported, with that issue, and changes no verdict; any other write is red.
// Each writer's fix deletes its entry in the same commit.

import { lstatSync, readdirSync, readlinkSync, type BigIntStats } from "node:fs";
import { join, relative, isAbsolute, sep } from "node:path";

/** An entry's identity; `unreadable` says why the walk could not enter or read it. */
/** `birthNs` tells a re-created entry from the one before it when the file system hands back the same inode (statx; 0 where it is unknown). */
export type TreeEntry = { kind: "file" | "directory" | "link" | "other"; size: number; mtimeNs: bigint; ctimeNs: bigint; ino: bigint; birthNs: bigint; link?: string; unreadable?: string };
export type TreeListing = Map<string, TreeEntry>;
/** `replaced`: a modified entry that is another file, as `rm -rf d && mkdir d` leaves it (a new inode, or the same one born again), which changed its parent's membership too. */
export type TreeChange = { path: string; change: "created" | "modified" | "removed" | "unreadable"; kind: TreeEntry["kind"]; atMs: number | null; reason?: string; replaced?: true };
export type SharedWrite = TreeChange & { candidates: string[] };
export type KnownWrite = TreeChange & { candidates: string[]; issue: number; tracked: boolean };

/**
 * A writer inside the tree whose fix is its own open issue. `paths` are
 * tree-relative patterns: `*` is any part of one segment, `**` any number of
 * whole segments (none included), so `a/**` is `a` and everything below it.
 */
export type KnownWriter = { issue: number; steps: readonly string[]; paths: readonly string[] };

export const KNOWN_WRITERS: readonly KnownWriter[] = [
  // Each interop project is built in place: its cache, published packages and build output.
  { issue: 1184, steps: ["interop"], paths: [
    "tests/interop/**/.nts/**",
    "tests/interop/**/node_modules/@nts/**",
    "tests/interop/android-shape/target/**",
    "tests/interop/java-from-ts/target/**",
    "tests/interop/ts-from-java/target/**",
    "tests/interop/macos-spm/.build/**",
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

type Placed = { path: string; change: TreeChange["change"]; kind: TreeEntry["kind"]; replaced?: true; candidates: readonly string[] };

/**
 * The writes a known writer covers, each with its issue. A write is covered
 * when its path matches one of the writer's patterns and one of the writer's
 * steps could have made it. A directory that changed is covered when at least
 * one entry directly in it changed in the same listing and every such entry
 * is covered; a directory that stayed but changed its membership needs one of
 * them to be a covered creation, removal or replacement, which is what moves
 * its mtime. A
 * directory that only gained a known writer's output is that writer's, and
 * one whose change shows no entry proves nothing. What stays hidden: another
 * step creating and removing an entry in that same directory within the same
 * interval, which leaves no entry of its own. An entry the walk cannot read
 * is never covered: it hides what is below it.
 */
export function coveredWrites(changes: readonly Placed[], writers: readonly KnownWriter[]): Map<string, number> {
  const matchers = writers.map(writer => ({ writer, patterns: writer.paths.map(knownPathPattern) }));
  const children = new Map<string, Placed[]>();
  for (const change of changes) {
    if (change.path === ".") continue;
    const parent = parentOf(change.path);
    children.set(parent, [...children.get(parent) ?? [], change]);
  }
  const depth = (path: string) => path === "." ? 0 : path.split("/").length;
  const covered = new Map<string, number>();
  for (const change of [...changes].sort((a, b) => depth(b.path) - depth(a.path))) {
    if (change.change === "unreadable") continue;
    const match = matchers.find(({ writer, patterns }) =>
      patterns.some(p => p.test(change.path)) && writer.steps.some(step => change.candidates.includes(step)));
    if (match) { covered.set(change.path, match.writer.issue); continue; }
    if (change.kind !== "directory") continue;
    const inside = children.get(change.path) ?? [];
    const explained = change.change !== "modified" || inside.some(child => child.change === "created" || child.change === "removed" || child.replaced);
    if (inside.length > 0 && explained && inside.every(child => covered.has(child.path))) covered.set(change.path, covered.get(inside[0]!.path)!);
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

const code = (error: unknown) => (error as NodeJS.ErrnoException).code;
const gone = (error: unknown) => code(error) === "ENOENT" || code(error) === "ENOTDIR";
/** Only a permission refusal is the tree's state; any other error is the walk's own. */
const refused = (error: unknown) => code(error) === "EACCES" || code(error) === "EPERM";
const why = (error: unknown) => (error as Error).message;
/** How often a directory is read again while its membership keeps moving under the walk. */
const STABLE_READS = 5;

/**
 * Every entry under `root` but the excluded relative paths, without following
 * a link. A directory the walk may not enter, or whose entries it may not
 * stat, is listed with `unreadable` and nothing below it. Any other error
 * (EMFILE, EIO, ENOMEM, ...) fails the listing: it says nothing about what a
 * step did. Synchronous: the runner calls it on a thread of its own
 * (tree-walker.ts).
 *
 * A directory's entry is the stat that brackets the read of its members.
 * If a listed member disappears during the walk, bracket a fresh read and
 * keep the subtrees of names still present. Under sustained churn, keep
 * the observed survivors and the last bracket's after-stat.
 */
/** The file system calls a walk makes; a test supplies its own. */
export type TreeWalkIo = { lstat: (path: string) => BigIntStats; readdir: (path: string) => string[]; readlink: (path: string) => string };
const liveIo: TreeWalkIo = { lstat: path => lstatSync(path, { bigint: true }), readdir: path => readdirSync(path), readlink: path => readlinkSync(path) };

export function listTree(root: string, excluded: readonly string[], io: TreeWalkIo = liveIo): TreeListing {
  const skip = new Set(excluded);
  const listing: TreeListing = new Map();
  const directoryNames = new Map<string, string[]>();
  const childPath = (rel: string, name: string) => rel === "" ? name : `${rel}/${name}`;
  const forget = (path: string): void => {
    if (!listing.delete(path)) return;
    const names = directoryNames.get(path);
    if (names === undefined) return;
    directoryNames.delete(path);
    for (const name of names) forget(childPath(path, name));
  };
  const entryOf = (stat: BigIntStats): TreeEntry => {
    const kind = stat.isDirectory() ? "directory" : stat.isFile() ? "file" : stat.isSymbolicLink() ? "link" : "other";
    return { kind, size: kind === "directory" ? 0 : Number(stat.size), mtimeNs: stat.mtimeNs, ctimeNs: stat.ctimeNs, ino: stat.ino, birthNs: stat.birthtimeNs };
  };
  const failed = (path: string, error: unknown) => new TreeAuditError(`the tree audit cannot read ${path || "the tree " + root}: ${why(error)}`);
  /** The directory's members, and the stat its read is consistent with; null once it is gone. */
  const members = (dir: string, rel: string, before: BigIntStats): { names: string[]; stat: BigIntStats } | null | "unreadable" => {
    for (let read = 1; ; read++) {
      let names: string[], after: BigIntStats;
      try { names = io.readdir(dir); after = io.lstat(dir); }
      catch (error) {
        if (gone(error) && rel !== "") return null;
        if (refused(error) && rel !== "") { listing.get(rel)!.unreadable ??= why(error); return "unreadable"; }
        throw failed(rel, error);
      }
      if (after.mtimeNs === before.mtimeNs && after.ino === before.ino || read === STABLE_READS) return { names, stat: after };
      before = after;
    }
  };
  const visitChildren = (dir: string, rel: string, names: string[]): boolean => {
    let vanished = false;
    for (const name of names) {
      const path = childPath(rel, name);
      if (skip.has(path)) continue;
      const full = join(dir, name);
      let child: BigIntStats;
      try { child = io.lstat(full); }
      catch (error) {
        if (gone(error)) { vanished = true; continue; }
        // An entry that may not be stat'ed is the directory's: it lost search permission.
        if (refused(error) && rel !== "") { listing.get(rel)!.unreadable ??= why(error); return vanished; }
        throw failed(path, error);
      }
      const entry = entryOf(child);
      if (entry.kind === "link") {
        try { entry.link = io.readlink(full); }
        catch (error) {
          if (gone(error)) { vanished = true; continue; }
          if (refused(error)) entry.unreadable = why(error);
          else throw failed(path, error);
        }
      }
      listing.set(path, entry);
      if (entry.kind === "directory" && !visit(full, path, child)) vanished = true;
    }
    return vanished;
  };
  const visit = (dir: string, rel: string, stat: BigIntStats): boolean => {
    const key = rel || ".";
    let previousNames: string[] | undefined;
    for (let attempt = 1; ; attempt++) {
      const read = members(dir, rel, stat);
      if (read === null) { forget(key); return false; }
      if (read === "unreadable") return true;
      const own = entryOf(read.stat);
      const unreadable = listing.get(key)?.unreadable;
      listing.set(key, unreadable ? { ...own, unreadable } : own);
      if (previousNames !== undefined) {
        const current = new Set(read.names);
        const replaced = read.stat.dev !== stat.dev || read.stat.ino !== stat.ino || read.stat.birthtimeNs !== stat.birthtimeNs;
        for (const name of previousNames) if (replaced || !current.has(name)) forget(childPath(rel, name));
      }
      directoryNames.set(key, read.names);
      // The last bracket refreshes the stat and prunes departures even when retries are spent.
      if (unreadable || attempt > STABLE_READS) return true;
      const pending = previousNames === undefined ? read.names : read.names.filter(name => !listing.has(childPath(rel, name)));
      if (!visitChildren(dir, rel, pending)) return true;
      previousNames = read.names;
      stat = read.stat;
    }
  };
  let top: BigIntStats;
  try { top = io.lstat(root); }
  catch (error) { throw failed("", error); }
  listing.set(".", entryOf(top));
  visit(root, "", top);
  // What an unreadable directory holds is unknown, not listed.
  const hidden = [...listing].filter(([, entry]) => entry.unreadable && entry.kind === "directory").map(([path]) => `${path}/`);
  if (hidden.length) for (const path of [...listing.keys()]) if (hidden.some(prefix => path.startsWith(prefix))) listing.delete(path);
  return listing;
}

const same = (a: TreeEntry, b: TreeEntry) =>
  a.kind === b.kind && a.size === b.size && a.mtimeNs === b.mtimeNs && a.ino === b.ino && a.birthNs === b.birthNs && a.link === b.link && a.unreadable === b.unreadable;
const ms = (ns: bigint) => Number(ns / 1_000_000n);
const parentOf = (path: string) => path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : ".";

/** What differs between two listings, each change with the time its entry says it happened. */
export function diffListings(before: TreeListing, after: TreeListing): TreeChange[] {
  const changes: TreeChange[] = [];
  // An entry below a directory now unreadable is hidden, not removed.
  const hiddenBy = (path: string) => {
    for (let parent = parentOf(path); ; parent = parentOf(parent)) {
      if (after.get(parent)?.unreadable) return true;
      if (parent === ".") return false;
    }
  };
  for (const [path, entry] of after) {
    const was = before.get(path);
    if (entry.unreadable && !was?.unreadable) changes.push({ path, change: "unreadable", kind: entry.kind, atMs: ms(entry.ctimeNs), reason: entry.unreadable });
    else if (!was) changes.push({ path, change: "created", kind: entry.kind, atMs: ms(entry.mtimeNs) });
    else if (!same(was, entry)) changes.push({ path, change: "modified", kind: entry.kind, atMs: ms(was.unreadable ? entry.ctimeNs : entry.mtimeNs),
      ...(was.ino !== entry.ino || was.birthNs !== entry.birthNs || was.kind !== entry.kind ? { replaced: true as const } : {}) });
  }
  for (const [path, was] of before) {
    if (after.has(path) || hiddenBy(path)) continue;
    // A removed directory's entries went with it: date them all by what survived.
    let parent = parentOf(path);
    while (!after.has(parent) && parent !== ".") parent = parentOf(parent);
    const survivor = after.get(parent);
    changes.push({ path, change: "removed", kind: was.kind, atMs: survivor ? ms(survivor.mtimeNs) : null });
  }
  // What a reader notices first: entries that appeared or went, then content,
  // then a directory whose membership moved (often only the parent of those).
  const rank = (c: TreeChange) => c.change !== "modified" ? 0 : c.kind !== "directory" ? 1 : 2;
  return changes.sort((a, b) => rank(a) - rank(b) || (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
}

type Window = { start: number; end: number | null };

/** One listing, as the audit sees it: what changed since the lister's previous one (none for the first), and what it could not read. */
export type TreeListed = { changes: TreeChange[]; unreadable: { path: string; reason: string }[] };
/** Lists the tree and compares it with its own previous listing, which it keeps: only the comparison crosses to the audit. */
export type TreeLister = (root: string, excluded: readonly string[]) => Promise<TreeListed>;

/** A lister over whole listings, comparing on the caller's thread: the tests' supplied listings, or `listTree` itself. */
export function comparingLister(list: (root: string, excluded: readonly string[]) => TreeListing | Promise<TreeListing> = listTree): TreeLister {
  let previous: TreeListing | undefined;
  return async (root, excluded) => {
    const listing = await list(root, excluded);
    const changes = previous ? diffListings(previous, listing) : [];
    previous = listing;
    return { changes, unreadable: [...listing].filter(([, entry]) => entry.unreadable).map(([path, entry]) => ({ path, reason: entry.unreadable! })) };
  };
}

export type TreeWriteAuditOptions = {
  excluded: readonly string[];
  clock?: () => number;
  /** Whole listings the audit compares itself (tests); `lister` takes precedence. */
  list?: (root: string, excluded: readonly string[]) => TreeListing | Promise<TreeListing>;
  /** A lister that keeps its own previous listing (tree-walker.ts). */
  lister?: TreeLister;
  known?: readonly KnownWriter[];
  /** The tree's tracked files (`git ls-files`), or why they could not be listed. */
  tracked?: ReadonlySet<string> | { error: string };
};

/** What the audit holds against one step: writes proved its own, and writes it is one possible writer of. */
export type StepWrites = { sole: TreeChange[]; shared: SharedWrite[] };

/** The run's tree listings, and the writes they pinned on steps. */
export class TreeWriteAudit {
  readonly root: string;
  readonly excluded: readonly string[];
  readonly #clock: () => number;
  readonly #lister: TreeLister;
  #baselined = false;
  #listedFrom = 0;
  readonly #windows = new Map<string, Window>();
  readonly #held = new Map<string, StepWrites>();
  /** Writes no single step is proved to have made: each fails every candidate. */
  readonly shared: SharedWrite[] = [];
  /** Writes a known writer covers: reported with its issue, no verdict changed. */
  readonly known: KnownWrite[] = [];
  readonly #writers: readonly KnownWriter[];
  readonly #tracked: ReadonlySet<string> | { error: string };
  /** Why the audit could not list the tree: the run proves nothing about it. */
  failure: string | undefined;
  /** Each listing's duration, for the run's summary. */
  readonly walksMs: number[] = [];
  /** When each listing began and ended (the audit's clock), for the run's summary. */
  readonly walks: { from: number; to: number }[] = [];
  /** The listing in progress, and the one queued behind it that every later request joins. */
  #walking: Promise<void> = Promise.resolve();
  #queued: Promise<void> | undefined;

  constructor(root: string, options: TreeWriteAuditOptions) {
    this.root = root;
    this.excluded = options.excluded;
    this.#clock = options.clock ?? Date.now;
    this.#lister = options.lister ?? comparingLister(options.list);
    this.#writers = options.known ?? KNOWN_WRITERS;
    this.#tracked = options.tracked ?? new Set();
  }

  /** The baseline: whatever the tree holds before the first step starts is not a step's write. */
  async begin(): Promise<void> {
    // An excused write to a tracked file is named as one; unknown tracking would hide it.
    if ("error" in this.#tracked) { this.failure ??= `the tree audit cannot list the tracked files: ${this.#tracked.error}`; return; }
    const from = this.#clock();
    let listed: TreeListed;
    try { listed = await this.#lister(this.root, this.excluded); }
    catch (error) { this.#fail(error); return; }
    const to = this.#clock();
    this.walksMs.push(to - from);
    this.walks.push({ from, to });
    // Unreadable before any step ran: what it hides cannot be compared later.
    if (listed.unreadable.length) {
      this.failure ??= `the tree audit cannot read ${listed.unreadable.map(({ path, reason }) => `${path} (${reason})`).join(", ")} before the first step`;
      return;
    }
    this.#baselined = true;
    this.#listedFrom = from;
  }

  /** Call before the step's process is started. */
  started(step: string): void { this.#windows.set(step, { start: this.#clock(), end: null }); }

  /** Call once the step's scope drained: nothing of it can write any more. */
  ended(step: string): void {
    const window = this.#windows.get(step);
    if (window && window.end === null) window.end = this.#clock();
  }

  /**
   * A listing that starts after this call, compared with the one before. One
   * listing at a time: requests made while one runs share the next. It never
   * rejects; a listing that fails is the audit's `failure`.
   */
  scan(): Promise<void> {
    if (this.#queued) return this.#queued;
    const queued = this.#walking.then(() => {
      this.#queued = undefined;
      this.#walking = this.#scanOnce().catch(error => { this.failure ??= `the tree audit failed: ${why(error)}`; });
      return this.#walking;
    });
    this.#queued = queued;
    return queued;
  }

  async #scanOnce(): Promise<void> {
    if (!this.#baselined || this.failure) return;
    const from = this.#clock();
    let listed: TreeListed;
    try { listed = await this.#lister(this.root, this.excluded); }
    catch (error) { this.#fail(error); return; }
    const to = this.#clock();
    this.walksMs.push(to - from);
    this.walks.push({ from, to });
    const since = this.#listedFrom;
    // The steps that ran at some moment of the interval this listing covers.
    const active = [...this.#windows].filter(([, w]) => w.start <= to && (w.end === null || w.end >= since)).map(([name]) => name);
    const placed = listed.changes.map(change => {
      const at = change.atMs;
      const holders = at === null || at < since || at > to ? [] :
        active.filter(name => { const w = this.#windows.get(name)!; return w.start <= at && (w.end === null || at <= w.end); });
      return { change, holders, candidates: holders.length === 1 ? holders : [...active].sort() };
    });
    const covered = coveredWrites(placed.map(({ change, candidates }) => ({ path: change.path, change: change.change, kind: change.kind, replaced: change.replaced, candidates })), this.#writers);
    for (const { change, holders, candidates } of placed) {
      const issue = covered.get(change.path);
      if (issue !== undefined) this.known.push({ ...change, candidates, issue, tracked: this.#isTracked(change.path) });
      else if (holders.length === 1) this.#hold(holders[0]!).sole.push(change);
      else {
        const write = { ...change, candidates };
        this.shared.push(write);
        for (const step of candidates) this.#hold(step).shared.push(write);
      }
    }
    this.#listedFrom = from;
  }

  #hold(step: string): StepWrites {
    let held = this.#held.get(step);
    if (!held) this.#held.set(step, held = { sole: [], shared: [] });
    return held;
  }

  /** The writes held against `step`, handed over once. */
  takeWrites(step: string): StepWrites {
    const writes = this.#held.get(step) ?? { sole: [], shared: [] };
    this.#held.delete(step);
    return writes;
  }

  /** Steps still holding writes no `takeWrites` consumed: a later listing named a step that had already ended. */
  unclaimed(): string[] { return [...this.#held.keys()].sort(); }

  /** Writes made when no step ran: something outside the run wrote the tree. */
  get unattributed(): SharedWrite[] { return this.shared.filter(write => write.candidates.length === 0); }

  /** Whether the audit says nothing against the run as a whole. */
  get clean(): boolean { return this.failure === undefined && this.shared.length === 0; }

  #isTracked(path: string): boolean { return !("error" in this.#tracked) && this.#tracked.has(path); }

  #fail(error: unknown): void {
    if (!(error instanceof TreeAuditError)) throw error;
    this.failure ??= error.message;
  }
}

const when = (atMs: number | null) => atMs === null ? "at an unknown time" : `at ${new Date(atMs).toISOString()}`;
const what = (change: TreeChange) =>
  change.change === "unreadable" ? `made ${change.path} unreadable (${change.reason})`
    : change.replaced ? `replaced ${change.path}`
    : change.change === "modified" && change.kind === "directory" ? `changed the membership of ${change.path}/` : `${change.change} ${change.path}`;

/** One line per write, for a step's log and the run's summary. */
export function describeWrite(change: TreeChange): string {
  return `${what(change)} inside the checked tree ${when(change.atMs)}`;
}

/**
 * The reason a step fails for what the audit holds against it: its own
 * writes first, then the writes it may have made, with the other steps that
 * may have made them.
 */
export function stepWriteReason(step: string, writes: StepWrites): string {
  const all = [...writes.sole, ...writes.shared];
  const first = all[0]!;
  const more = all.length > 1 ? ` and ${all.length - 1} more` : "";
  if (writes.sole.length) return `wrote inside the checked tree: ${what(first)}${more}`;
  const others = [...new Set(writes.shared.flatMap(write => write.candidates))].filter(name => name !== step).sort();
  return `wrote inside the checked tree, or one of ${others.join(", ")} did: ${what(first)}${more}`;
}

/** A step log's lines for what the audit holds against it. */
export function stepWriteLines(writes: StepWrites): string[] {
  return [
    ...writes.sole.map(write => `tree write: ${describeWrite(write)}`),
    ...writes.shared.map(write => `tree write: ${describeWrite(write)}; written by one of: ${write.candidates.join(", ")}`),
  ];
}

/** The run-level lines for writes no single step is proved to have made, and for the audit's own failure. */
export function sharedWriteLines(audit: TreeWriteAudit): string[] {
  const lines = audit.shared.map(write =>
    `tree write: ${describeWrite(write)}; written by one of: ${write.candidates.join(", ") || "no step (after the last step drained): the run's passing steps are held"}`);
  if (audit.failure) lines.push(`tree audit: ${audit.failure}; the run's passing steps are held`);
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
