import {readKeep,declaredTargets,type Keep,type DeclaredTarget} from './keep.ts';
export {readKeep,declaredTargets,KEEP_FILE,type Keep,type DeclaredTarget} from './keep.ts';
import {DISK_TRASH,ProfileMarkerError,targetLeftovers,targetProfiles,type TargetProfile} from '../gate/disk-reclamation.ts';
import {DiskCapacity,type DiskFilesystem} from '../gate/disk-capacity.ts';
import {describeFullCheckDiskWait,type ReportedDiskWait} from './disk-wait.ts';
import {buildGeneration} from '../gate/build-completion.ts';
import {binaryPinDiagnostics,type PinOwnerObservation} from '../gate/binary-pins.ts';
import {listedCgroupPopulated} from '../gate/host-observations.ts';
import {rankHierarchySlice} from '../gate/scopes/bound-slice.ts';
import {gitArguments} from "../gate/git-arguments/main.ts";
// The count step (docs/workflow.md, The machine: "the full check counts
// them"). Red when a branch is named by no open issue nor docs/plan.md, a worktree is
// outside the pool, ~/.cache holds an nts folder no row of keep.json
// names, a node test root a stopped runner left (n<pid in base 36>), or
// an empty nts slice is bound to no active unit. Each red line names the
// item and why. It stops such a slice by name, and removes nothing:
// cleanup.ts removes what has aged.
//
//   node tooling/full-check/count.ts          the lines, exit 0 green, 1 red, 2 not counted
//
// What counts as named, kept or in the pool:
//   - a branch, on the machine or on GitHub, is named when it is a task's,
//     `<N>` or `<N>-<slug>` with issue N open (tooling/tasks/branch.ts; only
//     which issues are open is read, never what they say), when docs/plan.md
//     (on main) has it in backticks, or a backticked `prefix/*` covering it, or
//     when it is the head or the base of an open pull request whose number
//     docs/plan.md names (#N, or a range "#A to #B"): undone work stays
//     visible, and deleting a base would close the pull request. `main` and
//     `verified` are exempt; refs/cited/* are not branches;
//   - a worktree is one of the pool's (tooling/gate/pool-folders.ts), or is the shared
//     checkout, the landing check's tree (~/.cache/nts-landing/), the full
//     check's own (~/.cache/nts-full-check/), pin.ts's build tree or
//     pinned.sh's (~/.cache/nts-gate/tree), or docs/plan.md names its path in
//     backticks: a task's tree from before the pool, kept with its task;
//   - an nts folder of ~/.cache has a row in keep.json, which says why it is
//     kept or when it ages out and, for a tool's folder, which file writes it.
import { spawnSync } from "node:child_process";
import { existsSync, lstatSync, readdirSync, readFileSync, realpathSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, isAbsolute, join, relative, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { OWNER_MARK } from "../conformance/node-environment.ts";
import { issueOfBranch } from "../tasks/branch.ts";
import {acceptedRevisionData,acceptedRevision} from "../gate/accepted-revision-data.ts";
import {workerPresence} from '../landing/pool-presence.ts';
import {poolAt,poolFolders,treeName} from '../gate/pool-folders.ts';
import {landingLayout} from '../landing/layout.ts';
import {MEASUREMENT_UNIT,layout as fullCheckLayout} from './layout.ts';
import {INCREMENTAL_BOUNDS,incrementalUsage,readRetentionState,retainedProfiles,type RetainedProfile,type RetentionOutcome} from '../gate/incremental-retention.ts';

const PLAN=acceptedRevisionData(new URL('../../docs/plan.md',import.meta.url));

type FolderStat = (path: string) => { isDirectory(): boolean; isSymbolicLink(): boolean; mtimeMs: number };

export type Pull = { number: number; headRefName: string; baseRefName?: string; isCrossRepository?: boolean };
export type Worktree = { path: string; head?: string; branch?: string; prunable?: boolean };
/** One loaded slice of the user manager, as the count judges it. */
export type Slice = {
  unit: string;
  /** ActiveState is active. */
  active: boolean;
  /** Its cgroup holds a process (its own or a descendant's), the kernel's `populated`. */
  populated: boolean;
  /** Its `BindsTo` units. */
  bindsTo: string[];
  /** How long it has been active, from its ActiveEnterTimestamp; null when unread. */
  ageMs: number | null;
};
export type Unavailable = { error: string };
const unavailable = (x: unknown): x is Unavailable => typeof x === "object" && x !== null && "error" in x;

export type CountInput = {
  plan: string;
  /** Local branch names, without refs/heads/. */
  local: string[];
  /** GitHub's branch names, or why they could not be read. */
  remote: string[] | Unavailable;
  /** GitHub's open pull requests, or why they could not be read. */
  pulls: Pull[] | Unavailable;
  /** The numbers of GitHub's open issues, or why they could not be read. */
  issues: number[] | Unavailable;
  worktrees: Worktree[];
  /** The shared checkout, ~/Projects/nts. */
  shared: string;
  /** ~/.cache. */
  cache: string;
  /** The user manager's loaded slices, or why they could not be read. */
  slices: Slice[] | Unavailable;
  /** The names of the user manager's units whose ActiveState is active. */
  activeUnits: string[];
  /** Whether the full check's measurement unit still owns its source slot. */
  measurementUnit?: boolean;
  now: number;
  /** Supplied filesystem observation for deterministic directory-walk controls. */
  folderStat?: FolderStat;
  /** Supplied incremental bounds for fixture controls; incremental-retention.ts's INCREMENTAL_BOUNDS otherwise. */
  incrementalBounds?: Readonly<Record<RetainedProfile, number>>;
  /** Complete supplied pin owner observation for deterministic upkeep controls. */
  pinOwnerObservation?:PinOwnerObservation;
  /** Read-only device observations. */
  disk?: () => readonly DiskFilesystem[];
  /** The live full-check measurement receipt, as observed by its supervisor. */
  diskWait?: {run:string;wait:ReportedDiskWait};
};

/** A slice the count found empty and bound to no active unit: stopSlices stops it by name. */
export type Stoppable = { unit: string; why: string };
export type CountResult = { verdict: "PASS" | "FAIL" | "INSTRUMENT"; red: string[]; notes: string[]; notices?: string[]; stoppable: Stoppable[] };

const EXEMPT = new Set(["main", "verified"]);
const DAY = 86_400_000;

/** What docs/plan.md names: branches and paths (`~/...` or `/...`) in backticks, `prefix/*` globs, and pull request numbers. */
export function planNames(plan: string): { names: Set<string>; prefixes: string[]; paths: Set<string>; pulls: Set<number> } {
  const names = new Set<string>(), prefixes: string[] = [], paths = new Set<string>(), pulls = new Set<number>();
  for (const [, raw] of plan.matchAll(/`([^`\n]+)`/g)) {
    const token = raw!.trim().replace(/^refs\/heads\//, "");
    if (/^(?:~\/|\/)\S+$/.test(token)) paths.add(token.replace(/\/+$/, ""));
    else if (/^[^\s*]+\/\*$/.test(token)) prefixes.push(token.slice(0, -1));
    else if (!/\s/.test(token)) names.add(token);
  }
  for (const [, from, to] of plan.matchAll(/#(\d+)\b(?:\s*(?:to|–)\s*#(\d+)\b)?/g)) {
    const a = Number(from), b = to === undefined ? a : Number(to);
    if (b < a || b - a > 500) { pulls.add(a); continue; }
    for (let n = a; n <= b; n++) pulls.add(n);
  }
  return { names, prefixes, paths, pulls };
}

function branchLines(input: CountInput, red: string[], notes: string[]): void {
  const plan = planNames(input.plan);
  // A task's branch names its issue (tooling/tasks/branch.ts): it is named while that issue is open.
  const openIssues = new Set(unavailable(input.issues) ? [] : input.issues);
  const issue = (branch: string) => { const n = issueOfBranch(branch); return n !== null && openIssues.has(n); };
  const named = (branch: string) => issue(branch) || plan.names.has(branch) || plan.prefixes.some(prefix => branch.startsWith(prefix));
  const pulls = unavailable(input.pulls) ? [] : input.pulls.filter(pull => !pull.isCrossRepository);
  const pullOf = (branch: string) => pulls.filter(pull => pull.headRefName === branch);
  // A branch an open pull request is based on is that pull request's: deleting
  // it would close the pull request (landing/git.ts keeps it the same way).
  const basedOn = (branch: string) => pulls.filter(pull => pull.baseRefName === branch);
  const judge = (branch: string, where: string) => {
    if (EXEMPT.has(branch) || named(branch)) return;
    const heads = pullOf(branch);
    if (heads.some(pull => plan.pulls.has(pull.number))) return;
    if (basedOn(branch).some(pull => plan.pulls.has(pull.number))) return;
    const open = heads.length ? `; the head of open pull request ${heads.map(p => `#${p.number}`).join(", ")}, which docs/plan.md does not name either` : "";
    red.push(`branch ${branch} (${where}): named by no open issue and not in docs/plan.md${open}`);
  };
  for (const branch of [...input.local].sort()) judge(branch, "on the machine");
  if (unavailable(input.remote)) notes.push(`not counted: GitHub's branches (${input.remote.error})`);
  else for (const branch of [...input.remote].sort()) judge(branch, "on GitHub");
  if (unavailable(input.pulls)) notes.push(`not counted: GitHub's open pull requests (${input.pulls.error}), so no branch is named by one`);
  if (unavailable(input.issues)) notes.push(`not counted: GitHub's open issues (${input.issues.error}), so no branch is named by one`);
}

const inside = (path: string, root: string) => {
  const r = relative(root, path);
  return r !== "" && !r.startsWith("..") && !isAbsolute(r);
};
const real = (path: string) => { try { return realpathSync(path); } catch { return resolve(path); } };

export function poolWorktree(path: string, cache: string): string | null {
  const p = real(path), c = real(cache);
  const pool = poolAt(join(c, "nts-pool")), folder = poolFolders(pool).find(folder => inside(p, folder));
  if (folder !== undefined) {
    if(treeName(pool,p)!==null)return 'the pool';
    const path=relative(folder,p);
    const [trash,id,payload,...rest]=path.split('/');
    if(trash===DISK_TRASH&&id&&/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(id)&&payload==='payload'&&!rest.length&&existsSync(join(p,'..','manifest.json')))return 'disk reclamation trash (pool.ts status)';
    return null;
  }
  if (inside(p, join(c, "nts-landing"))) return "the landing check's";
  const full = fullCheckLayout(c);
  if ([full.controller, full.controllerRun, full.measurementCode, full.tree, full.bench, full.recordsPublish, ...Object.values(full.records)].includes(p))
    return "the full check's";
  if (p === join(c, "nts-pins", "tree")) return "pin.ts's build tree";
  if (p === join(c, "nts-gate", "tree")) return "pinned.sh's tree";
  return null;
}

function worktreeLines(input: CountInput, red: string[], notices: string[]): void {
  const shared = real(input.shared), home = dirname(input.cache);
  const full = fullCheckLayout(real(input.cache));
  const named = new Set([...planNames(input.plan).paths].map(path => real(path.startsWith("~/") ? join(home, path.slice(2)) : path)));
  for (const tree of [...input.worktrees].sort((a, b) => a.path.localeCompare(b.path))) {
    const what = tree.branch ? tree.branch.replace(/^refs\/heads\//, "") : tree.head ? `detached at ${tree.head.slice(0, 12)}` : "no HEAD";
    if(poolWorktree(tree.path,input.cache)==='disk reclamation trash (pool.ts status)')continue;
    if (tree.prunable) { red.push(`worktree ${tree.path} (${what}): its folder is gone; \`git worktree prune\` forgets it`); continue; }
    if (real(tree.path) === full.measurementCode) {
      const owner = input.measurementUnit === undefined ? "unit ownership unavailable" : input.measurementUnit
        ? `held by ${MEASUREMENT_UNIT}` : "available for the next measurement to reuse";
      notices.push(`worktree ${tree.path} (${what}): full-check measurement code, ${owner}`);
    }
    if(tree.branch&&poolWorktree(tree.path,input.cache)==='the pool'){
      const presence=workerPresence(real(tree.path),tree.branch.replace(/^refs\/heads\//,''));
      if(presence.diagnostic)red.push(`worktree ${tree.path} (${what}): kept as attached; ${presence.diagnostic}`);
    }
    if (real(tree.path) === shared || poolWorktree(tree.path, input.cache) || named.has(real(tree.path))) continue;
    red.push(`worktree ${tree.path} (${what}): outside the pool (pool.ts status), and docs/plan.md does not name it`);
  }
}

type Entry = { name: string; path: string; mtimeMs: number };
/** The folders (and links) of a directory; files are not folders. */
function folders(dir: string, stat: FolderStat = lstatSync): Entry[] {
  let names: string[];
  try { names = readdirSync(dir); }
  catch (error) { if ((error as NodeJS.ErrnoException).code === "ENOENT") return []; throw error; }
  return names.sort().flatMap(name => {
    const path = join(dir, name);
    try {
      const st = stat(path);
      return st.isDirectory() || st.isSymbolicLink() ? [{ name, path, mtimeMs: st.mtimeMs }] : [];
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === "ENOENT") return [];
      throw error;
    }
  });
}

export type Context = { cache: string; now: number };
const days = (ms: number) => (ms / DAY).toFixed(1);
const display = (path: string, context: Context) => `~/.cache/${relative(context.cache, path)}`;
/** "3 folders, 1.5 to 9.0 days old (a, b, c)": a group of leftovers as one line, its first names shown. */
function aged(entries: Entry[], context: Context): string {
  const ages = entries.map(entry => context.now - entry.mtimeMs).sort((a, b) => a - b);
  const names = entries.slice(0, 3).map(entry => entry.name).join(", ") + (entries.length > 3 ? ", ..." : "");
  const span = ages.length === 1 ? `${days(ages[0]!)} days old` : `${days(ages[0]!)} to ${days(ages.at(-1)!)} days old`;
  return `${entries.length} folder(s), ${span} (${names})`;
}

/** Whether `writer` (repo-relative) still names the folder at `path` (relative to ~/.cache). */
export function writerNames(root: string, writer: string, path: string): boolean {
  const file = join(root, writer);
  if (!existsSync(file)) return false;
  const text = readFileSync(file, "utf8"), parts = path.split("/");
  const spellings = [path, parts.map(part => `"${part}"`).join(", "), parts.map(part => `"${part}"`).join(").join(")];
  return spellings.some(spelling => text.includes(spelling));
}

const ntsCacheName = (name: string) => /^nts(?:[-_.]|$)/.test(name);

/** The nts folders of ~/.cache, and of a `folders` row, that no row of keep.json names; the cleanup of "." names what it matches. */
function unnamedFolders(input: CountInput, keep: Record<string, Keep>): string[] {
  const loose = keep["."]?.kind === "aged" && keep["."].match ? new RegExp(keep["."].match) : null;
  const top = folders(input.cache, input.folderStat).filter(entry => ntsCacheName(entry.name) && !keep[entry.name] && !loose?.test(entry.name)).map(entry => entry.name);
  const inner = Object.entries(keep).filter(([, rule]) => rule.kind === "folders").flatMap(([name]) =>
    folders(join(input.cache, name), input.folderStat).map(entry => `${name}/${entry.name}`).filter(path => !keep[path]));
  return [...top, ...inner].map(path => `~/.cache/${path}: an nts folder no row of keep.json names`);
}

/** Pool folders that are no slot, and what each slot's target retains beside its profiles. */
function poolLines(input: CountInput, keep: Record<string, Keep>, context: Context, red: string[], notes: string[], notices: string[]): void {
  for (const [name, rule] of Object.entries(keep)) if (rule.kind === "pool") for (const child of poolFolders(poolAt(join(input.cache, name))).flatMap(folder => folders(folder, input.folderStat))) {
    if(child.name===DISK_TRASH){notices.push(`${display(child.path,context)}: disk reclamation trash; pool.ts status reports bytes, age and stuck drains`);continue;}
    if (!/^\d+$/.test(child.name)) red.push(`${display(child.path, context)}: not a pool tree (tooling/gate/pool-folders.ts)`);
    else try{
      for(const row of targetLeftovers(child.path))notices.push(`${display(row.root,context)}: retained target sibling; writer: ${row.writer}`);
    }catch(error){notes.push(`${display(child.path,context)}: target sibling inventory unavailable: ${error instanceof Error?error.message:String(error)}`);}
  }
}

/**
 * ~/.cache/n<pid in base 36>: the NODE_TEST_DIR roots of
 * tooling/conformance/node-environment.ts, short for node's socket names. One
 * holds only its mark and node's `.tmp.*` test folders, which is how one is
 * told from another tool's folder named n<letters> (nvim, node); a day after
 * its runner is gone it is a leftover.
 */
function nodeTestRoots(input: CountInput, context: Context): string[] {
  const owner = (dir: string) => { try { return Number(readFileSync(join(dir, OWNER_MARK), "utf8").trim().split(" ")[0]); } catch { return null; } };
  const running = (pid: number | null) => { if (!pid) return false; try { process.kill(pid, 0); return true; } catch (error) { return (error as NodeJS.ErrnoException).code === "EPERM"; } };
  const left = folders(input.cache, input.folderStat).filter(entry => {
    if (!/^n[0-9a-z]{2,7}$/.test(entry.name)) return false;
    try { if (!readdirSync(entry.path).every(name => name === OWNER_MARK || name.startsWith(".tmp."))) return false; }
    catch (error) {
      if ((error as NodeJS.ErrnoException).code === "ENOENT") return false;
      throw error;
    }
    return input.now - entry.mtimeMs > DAY && !running(owner(entry.path));
  });
  return left.length ? [`~/.cache/n<pid>: ${aged(left, context)}, NODE_TEST_DIR roots left by tooling/conformance/node-environment.ts; a runner removes its own`] : [];
}

/** One declared target as the count judges it: its profiles, or why they could not be judged. */
export type TargetInventory = DeclaredTarget & ({ profiles: TargetProfile[]; release: boolean } | { error: string; corrupt: boolean });
/**
 * The profiles of every declared target that exists, by the obsolete-profile
 * rule reclamation applies (disk-reclamation.ts's targetProfiles). Each is
 * judged against the generation its own tree builds now, from that tree's
 * Cargo.toml and rust-toolchain.toml: a task on an older branch, or a pinned
 * tree at an old commit, builds what its checkout says. A tree without a
 * Cargo.toml has an unknown generation, which protects its profiles. A
 * corrupt marker is named, never read as unknown.
 */
export function targetInventory(cache: string, keep: Record<string, Keep>, stat?: FolderStat): TargetInventory[] {
  return declaredTargets(cache, keep, stat).flatMap((declared): TargetInventory[] => {
    try {
      if (!lstatSync(declared.target).isDirectory()) return [{ ...declared, error: "not a folder", corrupt: false }];
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === "ENOENT") return [];
      return [{ ...declared, error: error instanceof Error ? error.message : String(error), corrupt: false }];
    }
    try {
      const manifest = existsSync(join(declared.tree, "Cargo.toml"));
      const profiles = [...targetProfiles(declared.target, name => manifest ? buildGeneration(declared.tree, name) : null)];
      return [{ ...declared, profiles, release: existsSync(join(declared.target, "release")) }];
    } catch (error) {
      return [{ ...declared, error: error instanceof Error ? error.message : String(error), corrupt: error instanceof ProfileMarkerError }];
    }
  });
}

/**
 * The count's lines for declared targets: an obsolete profile is red, by
 * kind; an unjudged target is a note. A target whose tree is on a task's
 * branch is that task's: only its worker can act on it, and reclamation never
 * offers its profiles as obsolete, so its obsolete profile is a notice.
 */
function targetLines(input: CountInput, keep: Record<string, Keep>, context: Context, red: string[], notes: string[], notices: string[]): void {
  const branches = new Map(input.worktrees.flatMap(tree => tree.branch ? [[real(tree.path), tree.branch.replace(/^refs\/heads\//, "")] as const] : []));
  for (const row of targetInventory(input.cache, keep, input.folderStat)) {
    if ("error" in row) {
      notes.push(`${display(row.target, context)}: ${row.corrupt ? "corrupt completion marker; its profiles are protected" : "target profile inventory unavailable"}: ${row.error}`);
      continue;
    }
    const task = branches.get(real(row.tree));
    for (const profile of row.profiles) {
      if (profile.state !== "obsolete") continue;
      const line = `${display(profile.root, context)}: obsolete-profile (${profile.reason})`;
      if (task === undefined) red.push(line);
      else notices.push(`${line}; held by task branch ${task}, whose worker alone acts on it`);
    }
  }
}

const gib = (bytes: number) => (bytes / 2 ** 30).toFixed(2);
function lastRetention(last: RetentionOutcome | undefined): string {
  if (!last) return "no retention recorded";
  const at = new Date(last.at).toISOString();
  if (last.state !== "retained") return `last retention ${at}: ${last.state}${last.reason ? ` (${last.reason})` : ""}`;
  return `last retention ${at}: kept ${last.keptDirs}, removed ${last.removedDirs} dirs and ${last.removedSessions} sessions (${gib(last.removedBytes)} GiB)`;
}
/**
 * The incremental state of the declared targets whose owners retain it (the
 * landing service's and the full check's, incremental-retention.ts): its size
 * against its bound, with the last retention outcome. Over the bound is red,
 * since it means retention stopped working.
 */
function incrementalLines(input: CountInput, keep: Record<string, Keep>, context: Context, red: string[], notes: string[]): void {
  const full = fullCheckLayout(input.cache);
  const retained = new Set([landingLayout(join(input.cache, "nts-landing")).target, full.target, full.benchTarget]);
  for (const declared of declaredTargets(input.cache, keep, input.folderStat)) {
    if (!retained.has(declared.target) || !existsSync(declared.target)) continue;
    for (const { name, profile } of retainedProfiles(declared.target)) {
      if (!existsSync(join(profile, "incremental"))) continue;
      try {
        const usage = incrementalUsage(profile), bound = (input.incrementalBounds ?? INCREMENTAL_BOUNDS)[name];
        const line = `${display(join(profile, "incremental"), context)}: ${name} incremental ${gib(usage.bytes)} GiB of its ${gib(bound)} GiB bound, ${usage.dirs} crate dirs; ${lastRetention(readRetentionState(profile).last)}`;
        (usage.bytes > bound ? red : notes).push(line);
      } catch (error) {
        notes.push(`${display(join(profile, "incremental"), context)}: incremental state unmeasured: ${error instanceof Error ? error.message : String(error)}`);
      }
    }
  }
}

function cacheLines(input: CountInput, keep: Record<string, Keep>, red: string[], notes: string[], notices: string[]): void {
  const context: Context = { cache: input.cache, now: input.now };
  red.push(...unnamedFolders(input, keep));
  poolLines(input, keep, context, red, notes, notices);
  targetLines(input, keep, context, red, notes, notices);
  incrementalLines(input, keep, context, red, notes);
  red.push(...nodeTestRoots(input, context));
  const pins=binaryPinDiagnostics(join(input.cache,"nts-gate","bin-v2"),input.pinOwnerObservation);
  red.push(...pins.warnings);notices.push(...pins.notices);
}

const DISK_WAIT_ALARM_MS=15*60_000;

/** The count's own interval: a slice younger than this may be a live run's, not a leftover. */
const HOUR_MS = 3_600_000;

/**
 * An empty nts slice bound to no active unit is a run's leftover (#633): a
 * slice a tool started (a gate step's, a census's), or one systemd created
 * implicitly as a missing ancestor of a unit started below it (#1369),
 * holding no process, whose binding -- the unit it stops with -- is gone or
 * never existed. A populated slice is a run's, a slice bound to an active
 * unit stops with it, and a lasting slice (`nts.slice`, a rank's) is the
 * machine's hierarchy, not a run's. Each leftover is named, and
 * stopSlices stops it by name.
 *
 * Only a slice active longer than the count's own interval (one hour) is
 * stopped: a run on code from before slices were bound (a pin, the full
 * check's verified tree) creates its slice unbound, and it is empty for a
 * moment before its first scope starts. A younger one -- or one whose age
 * is unread -- is a note, kept until a later count can prove it old. Age
 * never runs backwards, so stopSlices needs no second age reading: it
 * re-reads only what can change, populated and bound.
 */
function sliceLines(input: CountInput, red: string[], notes: string[], stoppable: Stoppable[]): void {
  if (unavailable(input.slices)) { notes.push(`not counted: the user manager's slices (${input.slices.error})`); return; }
  const active = new Set(input.activeUnits);
  for (const slice of [...input.slices].sort((a, b) => a.unit.localeCompare(b.unit))) {
    if (!slice.unit.startsWith("nts") || !slice.unit.endsWith(".slice") || rankHierarchySlice(slice.unit) || !slice.active || slice.populated) continue;
    if (slice.bindsTo.some(unit => active.has(unit))) continue;
    if (slice.ageMs === null || slice.ageMs <= HOUR_MS) {
      notes.push(slice.ageMs === null
        ? `slice ${slice.unit}: empty and bound to no active unit, its age unread; kept until a count can prove it old`
        : `slice ${slice.unit}: empty and bound to no active unit, but only ${Math.floor(slice.ageMs / 60_000)} min old; a run may still start in it`);
      continue;
    }
    red.push(`slice ${slice.unit}: empty and bound to no active unit; the run that started it is gone`);
    stoppable.push({ unit: slice.unit, why: "empty and bound to no active unit" });
  }
}

function survey(input: CountInput, addCacheLines: (red: string[], notes: string[], notices: string[]) => void): CountResult {
  const red: string[] = [], notes: string[] = [], notices: string[] = [], stoppable: Stoppable[] = [];
  branchLines(input, red, notes);
  worktreeLines(input, red, notices);
  addCacheLines(red, notes, notices);
  sliceLines(input, red, notes, stoppable);
  if(input.diskWait){
    const {run,wait}=input.diskWait,age=input.now-Date.parse(wait.since);
    if(age>=DISK_WAIT_ALARM_MS)
      red.push(`full-check-disk-wait: ${run}, ${Math.floor(age/60_000)} min; ${describeFullCheckDiskWait(wait)}`);
  }
  if (input.disk) {
    try {
      for (const row of input.disk()) notices.push(`disk ${row.mount} (${row.device}): ${gib(row.freeBytes)} GiB free, ${gib(row.floorBytes)} GiB floor, `+
        `${gib(row.lowBytes)}/${gib(row.highBytes)} GiB low/high watermarks, 0 promised`);
    } catch (error) { notes.push(`disk inventory unavailable: ${error instanceof Error ? error.message : String(error)}`); }
  }
  return { verdict: red.length ? "FAIL" : notes.length ? "INSTRUMENT" : "PASS", red, notes, ...(notices.length?{notices}:{}), stoppable };
}

export function count(input: CountInput, keep: Record<string, Keep> = readKeep()): CountResult {
  return survey(input, (red, notes, notices) => cacheLines(input, keep, red, notes, notices));
}

/** The hourly observations require no walk of a folder. */
export function countSurvey(input: CountInput, keep: Record<string, Keep> = readKeep()): CountResult {
  return survey(input, red => { red.push(...unnamedFolders(input, keep)); });
}

/** The group came from systemd's physical slice listing; the observation
 * owner interprets its departure before this safety read as not populated. */
export const populated=listedCgroupPopulated;

type Shown = { loaded: boolean; active: boolean; bindsTo: string[]; group: string; enteredMonotonicUs: number | null };
/** `systemctl show` for slices, by unit: one call, its blocks parsed. A unit the manager does not hold reads LoadState other than loaded. */
function showSlices(units: string[]): Map<string, Shown> {
  const shown = new Map<string, Shown>();
  if (!units.length) return shown;
  const result = spawnSync("systemctl", ["--user", "show", ...units, "--property=Id,LoadState,ActiveState,BindsTo,ControlGroup,ActiveEnterTimestampMonotonic"], { encoding: "utf8", maxBuffer: 1 << 26 });
  if (result.error || result.status !== 0) throw new Error(`systemctl show: ${result.error?.message ?? result.stderr.trim() ?? `exit ${result.status}`}`);
  for (const block of result.stdout.split("\n\n")) {
    const fields = new Map(block.split("\n").filter(Boolean).map(line => { const at = line.indexOf("="); return [line.slice(0, at), line.slice(at + 1)] as const; }));
    const id = fields.get("Id");
    if (!id) continue;
    const entered = Number(fields.get("ActiveEnterTimestampMonotonic"));
    shown.set(id, {
      loaded: fields.get("LoadState") === "loaded",
      active: fields.get("ActiveState") === "active",
      bindsTo: (fields.get("BindsTo") ?? "").split(" ").filter(Boolean),
      group: fields.get("ControlGroup") ?? "",
      enteredMonotonicUs: Number.isSafeInteger(entered) && entered > 0 ? entered : null,
    });
  }
  return shown;
}

const isActive = (unit: string) => spawnSync("systemctl", ["--user", "is-active", unit], { encoding: "utf8" }).stdout?.trim() === "active";

/**
 * Stop the slices the count found stoppable, by name and nothing else:
 * each is read again first -- a slice populated since the count, or bound
 * to a unit active now, is a live run's and is kept. Returns a line per
 * slice, stopped or kept with the reason.
 */
export function stopSlices(stoppable: readonly Stoppable[]): string[] {
  return stoppable.map(({ unit, why }) => {
    try {
      if (!/^nts[a-zA-Z0-9_.:@-]*\.slice$/.test(unit)) throw new Error("not an nts slice the count names");
      const shown = showSlices([unit]).get(unit);
      if (!shown?.loaded) return `stopped ${unit}: ${why}; already gone`;
      // A slice collected since the count reads loaded and inactive under
      // `show`, which loads it by name to answer.
      if (!shown.active) return `stopped ${unit}: ${why}; already inactive`;
      if (rankHierarchySlice(unit)) return `kept ${unit}: a lasting slice, not a run's`;
      if (populated(shown.group)) return `kept ${unit}: holds a process again`;
      const bound = shown.bindsTo.find(target => isActive(target));
      if (bound) return `kept ${unit}: bound to ${bound}, which is active`;
      const stopped = spawnSync("systemctl", ["--user", "stop", unit], { encoding: "utf8", timeout: 120_000 });
      if (stopped.error || stopped.status !== 0) throw new Error(`systemctl stop: ${stopped.error?.message ?? stopped.stderr.trim() ?? `exit ${stopped.status}`}`);
      return `stopped ${unit}: ${why}`;
    } catch (error) {
      return `kept ${unit}: ${error instanceof Error ? error.message : String(error)}`;
    }
  });
}

// ---------------------------------------------------------------------------
// What the machine holds, read without changing anything.
// ---------------------------------------------------------------------------
function read(command: string, args: string[], cwd: string): { ok: true; out: string } | { ok: false; error: string } {
  const r = spawnSync(command, args, { cwd, encoding: "utf8", maxBuffer: 1 << 26, env: { ...process.env, GIT_OPTIONAL_LOCKS: "0" } });
  if (r.error || r.status!==0) return { ok: false, error: (r.error?.message ?? r.stderr.trim()) || `exit ${r.status}` };
  return { ok: true, out: r.stdout };
}

export function parseWorktrees(porcelain: string): Worktree[] {
  return porcelain.split("\n\n").filter(block => block.trim()).map(block => {
    const tree: Worktree = { path: "" };
    for (const line of block.split("\n")) {
      if (line.startsWith("worktree ")) tree.path = line.slice(9);
      else if (line.startsWith("HEAD ")) tree.head = line.slice(5);
      else if (line.startsWith("branch ")) tree.branch = line.slice(7);
      else if (line.startsWith("prunable")) tree.prunable = true;
    }
    return tree;
  });
}

/** The user manager's slices and its active units' names, or why they could not be read. */
function readSlices(repo: string): { slices: Slice[]; activeUnits: string[]; measurementUnit: boolean } | Unavailable {
  try {
    const listed = read("systemctl", ["--user", "list-units", "--all", "--type=slice", "--output=json"], repo);
    if (!listed.ok) return { error: listed.error };
    const units = read("systemctl", ["--user", "list-units", "--all", "--output=json"], repo);
    if (!units.ok) return { error: units.error };
    const all = JSON.parse(units.out) as { unit: string; active: string }[];
    const activeUnits = all.filter(unit => unit.active === "active").map(unit => unit.unit);
    const measurementUnit = all.some(unit => unit.unit === `${MEASUREMENT_UNIT}.service` && !["inactive", "failed"].includes(unit.active));
    const candidates = (JSON.parse(listed.out) as { unit: string }[]).map(slice => slice.unit).filter(unit => unit.startsWith("nts"));
    const shown = showSlices(candidates);
    // systemd's monotonic timestamps are CLOCK_MONOTONIC microseconds;
    // /proc/uptime is the same clock, in seconds.
    const uptimeMs = Number(readFileSync("/proc/uptime", "utf8").split(" ")[0]) * 1000;
    const slices: Slice[] = candidates.flatMap(unit => {
      const slice = shown.get(unit);
      const ageMs = slice?.enteredMonotonicUs ? uptimeMs - slice.enteredMonotonicUs / 1000 : null;
      return slice?.loaded ? [{ unit, active: slice.active, populated: slice.group ? populated(slice.group) : false, bindsTo: slice.bindsTo, ageMs: ageMs !== null && Number.isFinite(ageMs) && ageMs >= 0 ? ageMs : null }] : [];
    });
    return { slices, activeUnits, measurementUnit };
  } catch (error) {
    return { error: error instanceof Error ? error.message : String(error) };
  }
}

export function gather(repo: string, cache = join(homedir(), ".cache"), now = Date.now()): CountInput {
  const git = (args: string[]) => {
    const r = read("git",gitArguments( args), repo);
    if (!r.ok) throw new Error(`git ${args.join(" ")}: ${r.error}`);
    return r.out;
  };
  const remote = read("git",gitArguments( ["ls-remote", "--heads", "origin"]), repo);
  const pulls = read("gh", ["pr", "list", "--state", "open", "--limit", "1000", "--json", "number,headRefName,baseRefName,isCrossRepository"], repo);
  const issues = read("gh", ["issue", "list", "--state", "open", "--limit", "5000", "--json", "number"], repo);
  const slices = readSlices(repo);
  const reader=acceptedRevision(repo);
  if('error' in reader)throw Error('accepted main plan: '+reader.error);
  const plan=reader.show(PLAN);
  if(typeof plan!=='string')throw Error('accepted main plan: '+plan.error);
  const capacity = new DiskCapacity({pool:null});
  return {
    plan,
    local: git(["for-each-ref", "--format=%(refname)", "refs/heads/"]).split("\n").filter(Boolean).map(ref => ref.slice("refs/heads/".length)),
    remote: remote.ok ? remote.out.split("\n").filter(Boolean).map(line => line.split("\t")[1]!.slice("refs/heads/".length)) : { error: remote.error },
    pulls: pulls.ok ? JSON.parse(pulls.out) as Pull[] : { error: pulls.error },
    issues: issues.ok ? (JSON.parse(issues.out) as { number: number }[]).map(issue => issue.number) : { error: issues.error },
    worktrees: parseWorktrees(git(["worktree", "list", "--porcelain"])),
    shared: dirname(git(["rev-parse", "--path-format=absolute", "--git-common-dir"]).trim()),
    cache,
    slices: unavailable(slices) ? slices : slices.slices,
    activeUnits: unavailable(slices) ? [] : slices.activeUnits,
    ...(unavailable(slices) ? {} : {measurementUnit: slices.measurementUnit}),
    now,
    disk: () => capacity.filesystems(),
  };
}

export function countLines(result: CountResult): string[] {
  return [
    `count: ${result.verdict} -- ${result.red.length} red line(s)`,
    ...result.red.map(line => `  red: ${line}`),
    ...result.notes.map(line => `  ${line}`),
    ...(result.notices??[]).map(line=>`  notice: ${line}`),
  ];
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  try {
    const result = count(gather(process.cwd()));
    console.log(countLines(result).join("\n"));
    process.exitCode = result.verdict === "PASS" ? 0 : result.verdict === "FAIL" ? 1 : 2;
  } catch (error) {
    console.log(`count: NOT COUNTED -- ${error instanceof Error ? error.message : String(error)}`);
    process.exitCode = 2;
  }
}
