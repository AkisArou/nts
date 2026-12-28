import {readKeep,declaredTargets,FULL_CHECK_RUN_NAME,issueScratchNumber,type Keep,type DeclaredTarget} from './keep.ts';
import {judgeIssueScratch,liveAnnouncements,liveIssueScratch,type IssueFolder,type IssueScratchObservations,type IssueScratchPrune,type IssueScratchRemoval,type PruneAnnouncements,type Publication} from './issue-scratch.ts';
import type {Output} from './build-output.ts';
import {once,readOpenIssueTexts,type OpenIssueText} from './open-issues.ts';
import {settled,UnreadableEntry} from './settled.ts';
import {liveRunRetention,newestRun,type RunCitations,type RunRetention} from './run-retention.ts';
export {readKeep,declaredTargets,KEEP_FILE,type Keep,type DeclaredTarget} from './keep.ts';
import {DISK_TRASH,ProfileMarkerError,targetLeftovers,targetProfiles,type TargetProfile} from '../gate/disk-reclamation.ts';
import {DiskCapacity,type DiskFilesystem} from '../gate/disk-capacity.ts';
import {durableRecord} from '../gate/durable-record.ts';
import {censusAge,describeFullCheckDiskWait,ntsCacheName,readDiskCensus,STALE_CENSUS_MS,type DiskCensus,type ReportedDiskWait} from './disk-census.ts';
import {buildGeneration} from '../gate/build-completion.ts';
import {binaryPinDiagnostics,type PinOwnerObservation} from '../gate/binary-pins.ts';
import {listedCgroupPopulated,type HostObservations} from '../gate/host-observations.ts';
import {rankHierarchySlice} from '../gate/scopes/bound-slice.ts';
import {gitArguments} from "../gate/git-arguments/main.ts";
import {classifyPin,judgeAgentPins,liveAgentPins,type AgentPin,type AgentPinObservations} from './agent-pins.ts';
// The count step (docs/workflow.md, The machine: "the full check counts
// them"). Red when a branch is named by no open issue nor docs/plan.md, a worktree is
// outside the pool, or ~/.cache holds an nts folder no entry of keep.json
// keeps, or a node test root a stopped runner left (n<pid in base 36>), or
// an empty nts slice is bound to no active unit. Each red line names the
// item and why. The full check removes aged scratch from stopped runs,
// its own unused compiler pins, workers' pins three days unused that nothing
// cites (agent-pins.ts), aged gate logs, full-check run folders past
// their declared age, and issue scratch three days after its issue closed
// when nothing cites it, or only its regenerable build output outside the
// cited paths when something does (issue-scratch.ts). It stops an empty nts slice
// bound to no active unit by name.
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
//   - a worktree is in the pool at ~/.cache/nts-pool/<n>, or is the shared
//     checkout, the landing check's tree (~/.cache/nts-landing/), the full
//     check's own (~/.cache/nts-full-check/), pin.ts's build tree or
//     pinned.sh's (~/.cache/nts-gate/tree), or docs/plan.md names its path in
//     backticks: a task's tree from before the pool, kept with its task;
//   - an nts folder of ~/.cache is kept by an entry of keep.json, which says
//     why and, for a tool's folder, which file writes it: an entry whose
//     writer no longer names its folder is red too, so the list cannot
//     outlive the tools it describes;
//   - a pin is used when it is main's or verified's, or a records unit of the
//     full check records with it now.
import { spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { existsSync, lstatSync, readdirSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, isAbsolute, join, relative, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { OWNER_MARK } from "../conformance/node-environment.ts";
import { removable as makeRemovable } from "../gate/run-temporary.ts";
import { issueOfBranch } from "../tasks/branch.ts";
import {acceptedRevisionData,acceptedRevision} from "../gate/accepted-revision-data.ts";
import {workerPresence} from '../landing/pool-presence.ts';
import {landingLayout} from '../landing/layout.ts';
import {DISK_CENSUS_UNIT,MEASUREMENT_UNIT,layout as fullCheckLayout} from './layout.ts';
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

type CountDisk = {
  filesystems: () => readonly DiskFilesystem[];
  census: () => DiskCensus | null;
};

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
  /** Reads the open issues' texts, body and comments (open-issues.ts); the
   * count reads it once for every kind, the sweep again before removing. */
  readOpenIssues?: () => readonly OpenIssueText[];
  /** What the issue-scratch kind reads (issue-scratch.ts); absent keeps every closed issue's folder. */
  issueScratch?: IssueScratchObservations;
  /** Where a count announces a cited folder's build output before a later count's sweep removes it. */
  pruneAnnouncements?: PruneAnnouncements;
  worktrees: Worktree[];
  /** The shared checkout, ~/Projects/nts. */
  shared: string;
  /** ~/.cache. */
  cache: string;
  /** The tree whose files the keep list's writers are read from. */
  root: string;
  /** The commits whose pins main uses. */
  main: string | null;
  verified: string | null;
  /** The pins the full check's records units record with now (service.ts's recordingPins), by folder name. */
  held?: string[] | Unavailable;
  /** What the agent-pin kind reads (agent-pins.ts); absent keeps every agent pin. */
  agentPins?: AgentPinObservations;
  fullCheckRuns?: RunRetention;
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
  /** Read-only device observations and sizes already measured by disk owners. */
  disk?: CountDisk;
  /** The live full-check measurement receipt, as observed by its supervisor. */
  diskWait?: {run:string;wait:ReportedDiskWait};
};

/** One sweep's reads, shared by every kind: `shared(read)` runs each read
 * function once per sweep() call, its failure included, so the open issues'
 * texts are walked once per sweep, not once per kind or folder. */
export type SweepShared = <T>(read: () => T) => T;
export type PrepareSweep = (shared: SweepShared) => (path: string) => void;
/** `prepareSweep` reads shared facts once per sweep and tests them for each path.
 * `recheck` reads live facts again just before removal. Either can refuse.
 * A `prune` keeps the folder and removes only the entries its recheck names. */
export type Removable = { path: string; why: string; prepareSweep?: PrepareSweep } & (
  | { prune?: undefined; recheck?: () => string | IssueScratchRemoval }
  | { prune: true; recheck: () => IssueScratchPrune });
/** A slice the count found empty and bound to no active unit: the sweep stops it by name. */
export type Stoppable = { unit: string; why: string };
export type CountResult = { verdict: "PASS" | "FAIL" | "INSTRUMENT"; red: string[]; notes: string[]; notices?: string[]; removable: Removable[]; stoppable: Stoppable[];
  /** Records the prune announcements this count's published report shows (issue-scratch.ts): call it only once the report is written, with its time and lines. */
  announce?: (published: Publication) => void };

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
  if (inside(p, join(c, "nts-pool"))) {
    const path=relative(join(c,'nts-pool'),p);
    if(/^\d+$/.test(path))return 'the pool';
    const [trash,id,payload,...rest]=path.split('/');
    if(trash===DISK_TRASH&&id&&/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(id)&&payload==='payload'&&!rest.length&&existsSync(join(p,'..','manifest.json')))return 'disk reclamation trash (pool.ts status)';
    return null;
  }
  if (inside(p, join(c, "nts-landing"))) return "the landing check's";
  const full = fullCheckLayout(c);
  if ([full.controller, full.controllerRun, full.measurementCode, full.tree, full.bench, ...Object.values(full.records)].includes(p))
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
    red.push(`worktree ${tree.path} (${what}): outside the pool (~/.cache/nts-pool/<n>), and docs/plan.md does not name it`);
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

/**
 * Why a folder of ~/.cache is kept (keep.json), and what is checked inside it:
 *   kept     nothing inside;
 *   pool     only pool slots, ~/.cache/nts-pool/<n>;
 *   runs     a service's folder: its runs/ is a folder of logs;
 *   logs     a folder of runs' logs no service prunes, each kept three days, then swept;
 *   pins     pin.ts's tree, target and lock, and the pins of main and verified;
 *   scratch  a tool's scratch root: what a run leaves for a day (or `days`) is a leftover;
 *   folders  each folder in it kept by a rule of its own.
 * `writer` is the file that writes the folder; a writer that no longer names
 * it makes its entry red, so the list cannot outlive the tools it describes.
 * `targets`, on a top-level rule only, declares the cargo targets inside its
 * folder: each target's path mapped to the tree whose builds write it, both
 * relative to the folder. An entry can carry {tree, lock:{path,owner}} to
 * declare the writer's existing mutex. A pool declares each slot's `<n>/target` by its
 * kind. The count judges every declared target's profiles (targetInventory).
 */

export type Context = { cache: string; main: string | null; verified: string | null; held: readonly string[] | Unavailable; now: number; root: string; plan: string; folderStat?: FolderStat;
  issues:CountInput['issues'];fullCheckRuns?:RunRetention;agentPins?:AgentPinObservations;
  /** This count's one read of the open issues' texts, and a fresh read for the sweep. */
  openIssues:()=>readonly OpenIssueText[];readOpenIssues:()=>readonly OpenIssueText[];
  /** The issue folders found, judged together once the walk ends. */
  issueFolders:IssueFolder[] };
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

/** The declared full-check policy is the only service-run folder policy of
 * this sweep. Size and age never override a positive or unknown guard. */
function fullCheckLogLines(logs: string, days: number, context: Context, removable: Removable[], notices: string[], notes: string[]): string[] {
  const before = context.now - days * DAY;
  const old = folders(logs,context.folderStat).filter(run=>run.name!=='latest' && run.mtimeMs<before);
  if(!old.length)return [];
  const retention = context.fullCheckRuns;
  const errorText = (error: unknown) => error instanceof Error ? error.message : String(error);
  const kept = (run: Entry, why: string) => `kept ${display(run.path,context)}: ${why}`;
  if(!retention){notes.push(...old.map(run=>kept(run,'full-check run observations unavailable')));return [];}
  const readReferences = () => ({references:retention.references(),latest:newestRun(logs)});
  let citations: RunCitations, references: ReturnType<typeof readReferences>;
  try{citations=retention.citations(context.openIssues);references=readReferences();}
  catch(error){notes.push(...old.map(run=>kept(run,errorText(error))));return [];}
  const referenced = (name: string, live: typeof references) => name===live.latest ? 'target of latest' : live.references.get(name);
  const cited = (name: string, {records,issues}: RunCitations) => {
    if(records.some(pattern=>pattern.test(name)))return 'cited by a committed record';
    const issue = issues.find(row=>row.paths.some(pattern=>pattern.test(name)));
    return issue ? `cited by open issue #${issue.number}` : undefined;
  };
  const prepareSweep: PrepareSweep = shared => {
    const current = retention.citations(() => shared(context.readOpenIssues));
    return (path: string) => {
      const reason = cited(basename(path),current);
      if(reason)throw Error(reason);
    };
  };
  const physicalRun = (run: Entry) => {
    const info=lstatSync(run.path);
    if(!info.isDirectory()||info.uid!==process.getuid?.()||realpathSync(run.path)!==resolve(run.path)||info.dev!==lstatSync(logs).dev)
      throw Error('not an owned physical run directory');
    return info;
  };
  const checkAge = (run: Entry, info: ReturnType<typeof physicalRun>) => {
    if(info.mtimeMs>=before||!settled(run.path,before,info.dev))throw Error(`run or an entry changed within ${days} days`);
  };
  const lines: string[] = [];
  for(const run of old){
    const reason = referenced(run.name,references) ?? cited(run.name,citations)
      ?? (FULL_CHECK_RUN_NAME.test(run.name) ? undefined : 'unrecognized run name');
    if(reason){notices.push(kept(run,reason));continue;}
    try{
      const identity=physicalRun(run);
      checkAge(run,identity);
      retention.assertUnused(run.path);
      const why=`full-check run logs past their declared ${days}-day age`;
      lines.push(`${display(run.path,context)}: ${why}`);
      removable.push({path:run.path,why,prepareSweep,recheck:()=>{
        const reason=referenced(run.name,readReferences());
        if(reason)throw Error(reason);
        retention.assertUnused(run.path);
        const current=physicalRun(run);
        if(current.dev!==identity.dev||current.ino!==identity.ino)throw Error('run directory changed since count');
        checkAge(run,current);
        return 'uncited, unreferenced, unused and settled';
      }});
    }catch(error){notices.push(kept(run,errorText(error)));}
  }
  return lines;
}

/**
 * Whether the sweep may remove an aged leftover: settled, its closed folders
 * (a test's mode-000 diagnostic) included, which the sweep's removable() walk
 * reopens. Returns those folders, or null when it is not removable. A closed
 * folder is a line naming it; an entry the sweep cannot make removable is a
 * line naming it, and the count goes on.
 */
function sweptSettled(path: string, since: number, context: Context, lines: string[]): string[] | null {
  const closed: string[] = [];
  try {
    if (!settled(path, since, undefined, closed)) return null;
  } catch (error) {
    if (!(error instanceof UnreadableEntry)) throw error;
    lines.push(`${display(path, context)}: not judged, the sweep cannot make it removable: ${error.message}`);
    return null;
  }
  if (closed.length) lines.push(`${display(path, context)}: ${closed.length} folder(s) closed to their owner (${closed.slice(0, 3).map(one => display(one, context)).join(", ")}${closed.length > 3 ? ", ..." : ""}); the sweep makes them removable`);
  return closed;
}
const reopened = (closed: readonly string[], context: Context) =>
  closed.length ? `; made removable: ${closed.map(one => display(one, context)).join(", ")}` : "";

/** A pin the full check built (records.ts's runPin), by its provenance. */
function fullCheckPin(path: string): boolean {
  try { return (JSON.parse(readFileSync(join(path, "provenance.json"), "utf8")) as { built_by?: string }).built_by === "full-check"; }
  catch { return false; }
}

function judgeFolder(entry: Entry, keep: Keep, context: Context, removable: Removable[],notes:string[],notices:string[]): string[] {
  const at = relative(context.cache, entry.path);
  const lines: string[] = [];
  if ("writer" in keep && keep.writer && !writerNames(context.root, keep.writer, at)) {
    lines.push(`${display(entry.path, context)}: keep.json keeps it for ${keep.writer}, which no longer writes it; take the entry out`);
  }
  const children = folders(entry.path, context.folderStat);
  switch (keep.kind) {
    case "kept": break;
    case "pool":
      for (const child of children) {
        if(child.name===DISK_TRASH){notices.push(`${display(child.path,context)}: disk reclamation trash; pool.ts status reports bytes, age and stuck drains`);continue;}
        if (!/^\d+$/.test(child.name)) lines.push(`${display(child.path, context)}: not a pool slot (~/.cache/nts-pool/<n>)`);
        else try{
          for(const row of targetLeftovers(child.path))notices.push(`${display(row.root,context)}: retained target sibling; writer: ${row.writer}`);
        }catch(error){notes.push(`${display(child.path,context)}: target sibling inventory unavailable: ${error instanceof Error?error.message:String(error)}`);}
      }
      break;
    case "runs":
    case "logs": {
      const logs = keep.kind === "runs" ? join(entry.path, "runs") : entry.path;
      if(keep.kind==='runs' && keep.runLogs && logs===fullCheckLayout(context.cache).runs){
        lines.push(...fullCheckLogLines(logs,keep.runLogs.days,context,removable,notices,notes));
        break;
      }
      const old = folders(logs, context.folderStat).filter(run => run.name !== "latest" && context.now - run.mtimeMs > 3 * DAY);
      if (old.length) lines.push(`${display(logs, context)}: ${aged(old, context)} of ${keep.who}; logs are kept three days`);
      // A service prunes its own runs. Logs no service prunes go once nothing
      // inside them changed for those three days: a run may still be writing.
      if (keep.kind === "logs") {
        for (const run of old) {
          const closed = sweptSettled(run.path, context.now - 3 * DAY, context, lines);
          if (closed) removable.push({ path: run.path, why: `logs of ${keep.who}, ${days(context.now - run.mtimeMs)} days old; logs are kept three days${reopened(closed, context)}` });
        }
      }
      break;
    }
    case "pins": {
      // A records unit records with its run's pin for hours, while main and
      // verified move past that run: the pin is in use until the unit ends.
      if(unavailable(context.held)){notes.push(`${display(entry.path,context)}: controller pin references unavailable (${context.held.error})`);break;}
      const used = new Set(["tree", "target", "build.lock", ...[context.main, context.verified].flatMap(sha => sha ? [sha.slice(0, 12)] : []), ...context.held]);
      const unused = (child: Entry) => `${display(child.path, context)}: a pin main does not use (it uses the pins of main${context.verified ? " and verified" : ""})`;
      const agents: AgentPin[] = [];
      for (const child of children) {
        if (used.has(child.name) || (child.name.includes(".partial-") && context.now - child.mtimeMs < DAY)) continue;
        // The full check's own, a day old, and named by no task.
        if (fullCheckPin(child.path)) {
          lines.push(unused(child));
          if (context.now - child.mtimeMs > DAY && !context.plan.includes(child.name))
            removable.push({ path: child.path, why: `the full check's pin of ${child.name}, neither main's nor verified's` });
          continue;
        }
        // An agent's pin is a peer's evidence: it goes only when nothing cites it (agent-pins.ts).
        const entry = classifyPin(child.path, child.name, child.mtimeMs);
        if (entry.kind === "agent") agents.push(entry.pin);
        else lines.push(entry.kind === "kept" ? `${unused(child)}; kept: ${entry.why}` : unused(child));
      }
      const judged = judgeAgentPins(agents, { now: context.now, display: path => display(path, context), open: context.issues,
        openIssues: context.openIssues, readOpenIssues: context.readOpenIssues, ...(context.agentPins ? { observe: context.agentPins } : {}) });
      notes.push(...judged.notes);
      for (const pin of agents) {
        const verdict = judged.verdicts.get(pin.path)!;
        lines.push(`${display(pin.path, context)}: an agent's pin main does not use; ${verdict.line}`);
        if (verdict.removable) removable.push({ path: pin.path, ...verdict.removable });
      }
      break;
    }
    case "scratch": {
      const age = (keep.days ?? 1) * DAY, left = children.filter(child => context.now - child.mtimeMs > age);
      if (left.length) lines.push(`${display(entry.path, context)}: ${aged(left, context)} left by ${keep.writer}; a run removes its own folder`);
      for (const child of left) {
        const closed = sweptSettled(child.path, context.now - age, context, lines);
        if (closed) removable.push({ path: child.path, why: `left by ${keep.writer} ${days(context.now - child.mtimeMs)} days ago${reopened(closed, context)}` });
      }
      break;
    }
    case "folders":
    case "issue-scratch":
      for (const child of children) {
        const issue=keep.kind==='issue-scratch'?issueScratchNumber(at+'/'+child.name):null;
        if(issue!==null){
          issueScratch(child,issue,context);continue;
        }
        const inner = keep.folders[child.name];
        if (!inner) lines.push(`${display(child.path, context)}: kept by no entry of keep.json under ${entry.name}/`);
        else lines.push(...judgeFolder(child, inner, context, removable,notes,notices));
      }
      break;
  }
  return lines;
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

/** An issue folder, judged with the others once the walk ends (issue-scratch.ts). */
function issueScratch(entry:Entry,issue:number,context:Context):void{
  context.issueFolders.push({path:entry.path,folder:relative(context.cache,entry.path),issue});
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

const cacheRoots = (input: CountInput) => folders(input.cache, input.folderStat).filter(entry => ntsCacheName(entry.name));

/** Returns the issue-scratch kind's announcements, recorded once the count is published. */
function cacheLines(input: CountInput, keep: Record<string, Keep>, red: string[], removable: Removable[],notes:string[],notices:string[]): ((published: Publication) => void) | undefined {
  const readOpenIssues=input.readOpenIssues??(()=>{throw Error('open issue citations unavailable (not observed)');});
  const context: Context = { cache: input.cache, main: input.main, verified: input.verified, held: input.held ?? [], now: input.now, root: input.root, plan: input.plan, folderStat: input.folderStat,
    issues:input.issues,fullCheckRuns:input.fullCheckRuns,...(input.agentPins?{agentPins:input.agentPins}:{}),openIssues:once(readOpenIssues),readOpenIssues,issueFolders:[] };
  for (const entry of cacheRoots(input)) {
    const legacy=issueScratchNumber(entry.name);
    if(legacy!==null){issueScratch(entry,legacy,context);continue;}
    const rule = keep[entry.name];
    if (!rule) red.push(`${display(entry.path, context)}: an nts folder no rule keeps`);
    else red.push(...judgeFolder(entry, rule, context, removable,notes,notices));
  }
  const issues=judgeIssueScratch(context.issueFolders,{now:input.now,display:path=>display(path,context),open:input.issues,
    openIssues:context.openIssues,readOpenIssues,...(input.issueScratch?{observe:input.issueScratch}:{}),...(input.pruneAnnouncements?{announcements:input.pruneAnnouncements}:{})});
  red.push(...issues.red);notes.push(...issues.notes);notices.push(...issues.notices);removable.push(...issues.removable,...issues.prunable);
  targetLines(input, keep, context, red, notes, notices);
  incrementalLines(input, keep, context, red, notes);
  red.push(...nodeTestRoots(input, context));
  const pins=binaryPinDiagnostics(join(input.cache,"nts-gate","bin-v2"),input.pinOwnerObservation);
  red.push(...pins.warnings);notices.push(...pins.notices);
  return issues.announce;
}

function censusTime(at:string,now:number):string {
  const date=new Date(at);
  return `as of ${date.toISOString().slice(0,16).replace('T',' ')} UTC (${censusAge(now-date.getTime())} old)`;
}

/** The hourly display is bounded. The census retains every entry for rotation and inspection. */
function holderLines(holders:DiskCensus['filesystems'][number]['holders'],censusFile:string,now:number,attemptLabel:string):string[]{
  const ranked=holders.flatMap(holder=>holder.size?[{...holder,size:holder.size}]:[]);
  ranked.sort((a,b)=>b.size.bytes-a.size.bytes||a.path.localeCompare(b.path));
  const largest=ranked.slice(0,5),shown=new Set(largest.map(holder=>holder.path));
  const lines=largest.map(({path,size,state})=>{
    const status=state==='incomplete'?` (${attemptLabel})`:state==='deferred'?' (deferred to next census)':'';
    return `  ${gib(size.bytes)} GiB ${path} (${censusTime(size.at,now)})${status}`;
  });
  const rest=holders.filter(holder=>!shown.has(holder.path));
  if(rest.length){
    const measured=rest.filter(holder=>holder.size!==null).length;
    const deferred=rest.filter(holder=>holder.state==='deferred').length;
    const incomplete=rest.filter(holder=>holder.state==='incomplete').length;
    lines.push(`  ${rest.length} other holder(s) (${measured} measured, ${rest.length-measured} unmeasured, `+
      `${deferred} deferred, ${incomplete} incomplete). See ${censusFile}`);
  }
  return lines;
}

/** The hourly count reads live free space and the daily census's published
 * observation. Holder sizes are historical; a census row is the filesystem of
 * its DISK_FLOORS anchor, whatever device number this boot gives it. */
function diskLines(disk: CountDisk, censusFile:string, cache:string, now:number, red:string[], notes: string[], notices: string[]): void {
  let census:DiskCensus|null=null;
  try {
    census=disk.census();
    if(!census)notes.push(`disk census missing: ${censusFile} (check ${DISK_CENSUS_UNIT}.timer)`);
  }
  catch (error) { notes.push(`disk census unavailable: ${error instanceof Error ? error.message : String(error)}`); }
  const observed=census&&censusTime(census.at,now);
  const attemptLabel=census?.at.slice(0,10)===new Date(now).toISOString().slice(0,10)?'incomplete today':'incomplete in latest census';
  if(census&&now-Date.parse(census.at)>STALE_CENSUS_MS)notes.push(`disk census stale: ${observed}; check ${DISK_CENSUS_UNIT}.service`);
  if(census?.notes.length)notes.push(`disk census has ${census.notes.length} observation note(s) (${observed}). See ${censusFile}`);
  if(census?.issueScratch)issueScratchBudget(census.issueScratch,census.at,cache,red,notes);
  for (const row of disk.filesystems()) {
    const measured=census?.filesystems.find(one=>one.mount===row.mount);
    notices.push(`disk ${row.mount} (${row.device}): ${gib(row.freeBytes)} GiB free, ${gib(row.floorBytes)} GiB floor, `+
      `${gib(row.lowBytes)}/${gib(row.highBytes)} GiB low/high watermarks, 0 promised`);
    if(measured&&measured.complete!==true)notices.push(`  holder census incomplete (${observed})`);
    if(measured?.holders.length)notices.push(...holderLines(measured.holders,censusFile,now,attemptLabel));
    else{
      if(measured?.complete===true)notices.push(`  no declared holders (${observed})`);
      else if(census&&!measured)notices.push(`  largest holders unmeasured (filesystem absent from census ${observed})`);
      else notices.push('  largest holders unmeasured');
    }
  }
}

const ISSUE_SCRATCH_BUDGET=40*2**30;

/** A budget total needs every path measured in this census's scratch pass.
 * Earlier sizes in the inventory are retained as evidence for rotation. */
function issueScratchBudget(inventory:NonNullable<DiskCensus['issueScratch']>,at:string,cache:string,red:string[],notes:string[]):void{
  for(const {mount,device,holders} of inventory.filesystems){
    const issues=new Map<number,{bytes:number;paths:string[];missing:string[]}>();
    for(const {path,size,state} of holders){
      const issue=issueScratchNumber(relative(cache,path));
      if(issue===null)continue;
      const usage=issues.get(issue)??{bytes:0,paths:[],missing:[]};
      if(state==='measured'&&size){
        usage.bytes+=size.bytes;
        usage.paths.push(`${path} (${gib(size.bytes)} GiB as of ${size.at})`);
      }else usage.missing.push(`${path} (${state})`);
      issues.set(issue,usage);
    }
    for(const [issue,{bytes,paths,missing}] of issues){
      if(missing.length){
        notes.push(`issue scratch budget: #${issue} incomplete on ${mount} (${device}), census ${at}; ${missing.join(', ')}`);
        continue;
      }
      if(bytes<=ISSUE_SCRATCH_BUDGET)continue;
      red.push(`issue scratch budget: #${issue} measured ${gib(bytes)} GiB against 40 GiB on ${mount} (${device}), census ${at}; ${paths.join(', ')}. Worker to release disposable build products.`);
    }
  }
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
 * machine's hierarchy, not a run's. Each leftover is named, and the sweep
 * stops it by name.
 *
 * Only a slice active longer than the count's own interval (one hour) is
 * stopped: a run on code from before slices were bound (a pin, the full
 * check's verified tree) creates its slice unbound, and it is empty for a
 * moment before its first scope starts. A younger one -- or one whose age
 * is unread -- is a note, kept until a later count can prove it old. Age
 * never runs backwards, so the sweep needs no second age reading: it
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

function survey(input: CountInput, addCacheLines: (red: string[], notes: string[], notices: string[], removable: Removable[]) => void): CountResult {
  const red: string[] = [], notes: string[] = [], notices: string[] = [], removable: Removable[] = [], stoppable: Stoppable[] = [];
  branchLines(input, red, notes);
  worktreeLines(input, red, notices);
  addCacheLines(red, notes, notices, removable);
  sliceLines(input, red, notes, stoppable);
  if(input.diskWait){
    const {run,wait}=input.diskWait,age=input.now-Date.parse(wait.since);
    if(age>=DISK_WAIT_ALARM_MS)
      red.push(`full-check-disk-wait: ${run}, ${Math.floor(age/60_000)} min; ${describeFullCheckDiskWait(wait)}`);
  }
  if (input.disk) {
    try { diskLines(input.disk, fullCheckLayout(input.cache).diskCensus, input.cache, input.now, red, notes, notices); }
    catch (error) { notes.push(`disk inventory unavailable: ${error instanceof Error ? error.message : String(error)}`); }
  }
  return { verdict: red.length ? "FAIL" : notes.length ? "INSTRUMENT" : "PASS", red, notes, ...(notices.length?{notices}:{}), removable, stoppable };
}

export function count(input: CountInput, keep: Record<string, Keep> = readKeep()): CountResult {
  let announce: ((published: Publication) => void) | undefined;
  const result = survey(input, (red, notes, notices, removable) => { announce = cacheLines(input, keep, red, removable, notes, notices); });
  return announce ? { ...result, announce } : result;
}

/** The hourly observations require no citation search, recursive walk or removal. */
export function countSurvey(input: CountInput, keep: Record<string, Keep> = readKeep()): CountResult {
  return survey(input, red => {
    for (const { name } of cacheRoots(input)) {
      if (!keep[name] && issueScratchNumber(name) === null) red.push(`~/.cache/${name}: an nts folder no rule keeps`);
    }
  });
}

/** Count allocated blocks without following symbolic links. */
function allocatedBytes(path: string): number {
  const info = lstatSync(path);
  let bytes = info.blocks * 512;
  if (info.isDirectory()) {
    for (const name of readdirSync(path)) bytes += allocatedBytes(join(path, name));
  }
  return bytes;
}

/** The owned wall clock a receipt's stamps are read from. */
type WallClock = Pick<HostObservations, "wallNow">;

/** Publish the authorization before touching the folder. A receipt with no
 * removal time records an attempt whose completion is unknown. */
function beginIssueScratchRemoval(cache: string, path: string, checked: IssueScratchRemoval, clock: WallClock, publishReceipt: typeof durableRecord): () => string {
  const file = join(fullCheckLayout(cache).issueScratchReceipts, `${randomUUID()}.json`);
  const { issue, state, citations, reason } = checked;
  const record = {
    version: 1,
    path,
    issue,
    state: { ...state, closedAt: new Date(state.closedAt).toISOString() },
    citations,
    reason,
    actor: { uid: process.getuid?.(), pid: process.pid },
    authorizedAt: new Date(clock.wallNow()).toISOString(),
    removedAt: null,
  };
  try { publishReceipt(file, record); }
  catch (error) { throw new Error(`could not write removal receipt ${file}: ${error instanceof Error ? error.message : String(error)}`, { cause: error }); }
  return () => {
    try { publishReceipt(file, { ...record, removedAt: new Date(clock.wallNow()).toISOString() }); }
    catch (error) { return `; could not complete removal receipt ${file}: ${error instanceof Error ? error.message : String(error)}`; }
    return `; receipt ${file}`;
  };
}

/** Publish the prune's whole list, each entry with its kind, size and time,
 * before any of it is removed; the completion names what was removed. */
function beginIssueScratchPrune(cache: string, path: string, checked: IssueScratchPrune, clock: WallClock, publishReceipt: typeof durableRecord): (removed: readonly string[], failure?: string) => string {
  const file = join(fullCheckLayout(cache).issueScratchReceipts, `${randomUUID()}.json`);
  const { issue, state, citations, reason, cited, kept, remove } = checked;
  const record = {
    version: 1,
    action: "prune-build-output",
    deletionKind: checked.deletionKind,
    path,
    issue,
    state: { ...state, closedAt: new Date(state.closedAt).toISOString() },
    citations,
    cited,
    // Every build output a citation keeps, and how: by name, through a link, or by its digest.
    kept: kept.map(output => ({ path: output.path, kind: output.kind, ...output.kept })),
    reason,
    entries: remove.map(output => ({ path: output.path, kind: output.kind, bytes: output.bytes, mtime: new Date(output.mtimeMs).toISOString() })),
    actor: { uid: process.getuid?.(), pid: process.pid },
    authorizedAt: new Date(clock.wallNow()).toISOString(),
    removedAt: null,
    removed: null,
  };
  try { publishReceipt(file, record); }
  catch (error) { throw new Error(`could not write removal receipt ${file}: ${error instanceof Error ? error.message : String(error)}`, { cause: error }); }
  return (removed, failure) => {
    try { publishReceipt(file, { ...record, removedAt: failure === undefined ? new Date(clock.wallNow()).toISOString() : null, removed, ...(failure === undefined ? {} : { failure }) }); }
    catch (error) { return `; could not complete removal receipt ${file}: ${error instanceof Error ? error.message : String(error)}`; }
    return `; receipt ${file}`;
  };
}

/** Remove a prune's entries one at a time, each checked unchanged just before (build-output.ts). */
function prune(path: string, shown: string, why: string, checked: IssueScratchPrune, cache: string, clock: WallClock, publishReceipt: typeof durableRecord): string {
  const finish = beginIssueScratchPrune(cache, path, checked, clock, publishReceipt);
  const removed: Output[] = [];
  const paths = () => removed.map(output => output.path);
  try {
    checked.assertFolder();
    checked.removeAll(removed);
  } catch (error) {
    const failure = error instanceof Error ? error.message : String(error);
    return `kept ${shown}: ${removed.length} of ${checked.remove.length} build outputs removed, then ${failure}${finish(paths(), failure)}`;
  }
  const bytes = removed.reduce((sum, output) => sum + output.bytes, 0);
  return `pruned ${shown} (${removed.length} build outputs, ${(bytes / 2 ** 20).toFixed(1)} MiB): ${why}; at removal: ${checked.reason}${finish(paths())}`;
}

/**
 * Remove what the count found removable, one folder at a time: a path must
 * sit inside `cache` and be a real folder, not a link; its folders are made
 * writable first (a run can leave read-only captured inputs), by the walk the
 * gate's own temporary folders are removed with. A folder with a recheck
 * reads its facts again first, and its line names its size and those facts.
 * Issue scratch publishes a durable receipt, then checks the folder again.
 * A prune removes only the build output its recheck lists, after its receipt.
 * A receipt's stamps come from `clock`, the owned wall clock, each read when
 * its step happens. Returns a line per folder, removed, pruned or kept with the reason.
 */
export function sweep(removable: readonly Removable[], cache: string, clock: WallClock, publishReceipt = durableRecord, reopen: (path: string) => void = makeRemovable): string[] {
  const guards = new Map<PrepareSweep, (path: string) => void>();
  const reads = new Map<() => unknown, () => unknown>();
  const shared: SweepShared = <T>(read: () => T): T => {
    let one = reads.get(read);
    if (!one) { one = once(read); reads.set(read, one); }
    return one() as T;
  };
  for(const {prepareSweep} of removable){
    if(!prepareSweep||guards.has(prepareSweep))continue;
    try{guards.set(prepareSweep,prepareSweep(shared));}
    catch(error){guards.set(prepareSweep,()=>{throw error;});}
  }
  return removable.map(row => {
    const { path, why, prepareSweep } = row;
    const shown = `~/.cache/${relative(cache, path)}`, part = relative(cache, path);
    try {
      if (!part || part.startsWith("..") || isAbsolute(part)) throw new Error("outside ~/.cache");
      const info = lstatSync(path);
      if (info.isSymbolicLink() || !info.isDirectory()) throw new Error("not a real folder");
      if(prepareSweep)guards.get(prepareSweep)!(path);
      if (row.prune) return prune(path, shown, why, row.recheck(), cache, clock, publishReceipt);
      const { recheck } = row;
      // Size before validating and authorizing the removal.
      const size = recheck === undefined ? "" : ` (${(allocatedBytes(path) / 2 ** 20).toFixed(1)} MiB)`;
      const observed = recheck?.();
      const issue = typeof observed === "object" ? observed : undefined;
      const finish = issue ? beginIssueScratchRemoval(cache, path, issue, clock, publishReceipt) : undefined;
      issue?.assertFolder();
      reopen(path);
      rmSync(path, { recursive: true });
      const reason = typeof observed === "string" ? observed : issue?.reason;
      return `swept ${shown}${size}: ${why}${reason === undefined ? "" : `; at removal: ${reason}`}${finish?.() ?? ""}`;
    } catch (error) {
      return `kept ${shown}: ${error instanceof Error ? error.message : String(error)}`;
    }
  });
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

/** `readHeld` reads the records runs' pins again before the sweep removes an agent's pin (service.ts's recordingPins). */
export function gather(repo: string, cache = join(homedir(), ".cache"), now = Date.now(),
  readHeld: () => readonly string[] = () => { throw Error("records runs' pins not observed"); }): CountInput {
  const git = (args: string[]) => {
    const r = read("git",gitArguments( args), repo);
    if (!r.ok) throw new Error(`git ${args.join(" ")}: ${r.error}`);
    return r.out;
  };
  const sha = (rev: string) => { const r = read("git",gitArguments( ["rev-parse", "--verify", "--quiet", `${rev}^{commit}`]), repo); return r.ok ? r.out.trim() : null; };
  const remote = read("git",gitArguments( ["ls-remote", "--heads", "origin"]), repo);
  const pulls = read("gh", ["pr", "list", "--state", "open", "--limit", "1000", "--json", "number,headRefName,baseRefName,isCrossRepository"], repo);
  const issues = read("gh", ["issue", "list", "--state", "open", "--limit", "5000", "--json", "number"], repo);
  const slices = readSlices(repo);
  const reader=acceptedRevision(repo);
  if('error' in reader)throw Error('accepted main plan: '+reader.error);
  const main=reader.revision,plan=reader.show(PLAN);
  if(typeof plan!=='string')throw Error('accepted main plan: '+plan.error);
  const capacity = new DiskCapacity({pool:null});
  return {
    plan,
    local: git(["for-each-ref", "--format=%(refname)", "refs/heads/"]).split("\n").filter(Boolean).map(ref => ref.slice("refs/heads/".length)),
    remote: remote.ok ? remote.out.split("\n").filter(Boolean).map(line => line.split("\t")[1]!.slice("refs/heads/".length)) : { error: remote.error },
    pulls: pulls.ok ? JSON.parse(pulls.out) as Pull[] : { error: pulls.error },
    issues: issues.ok ? (JSON.parse(issues.out) as { number: number }[]).map(issue => issue.number) : { error: issues.error },
    readOpenIssues:()=>readOpenIssueTexts(args=>{
      const result=read('gh',args,repo);
      if(!result.ok)throw Error(result.error);
      return result.out;
    }),
    issueScratch:liveIssueScratch(repo),
    pruneAnnouncements:liveAnnouncements(fullCheckLayout(cache).issueScratchAnnounced),
    fullCheckRuns:liveRunRetention(repo,fullCheckLayout(cache)),
    agentPins:liveAgentPins(repo,cache,readHeld),
    worktrees: parseWorktrees(git(["worktree", "list", "--porcelain"])),
    shared: dirname(git(["rev-parse", "--path-format=absolute", "--git-common-dir"]).trim()),
    cache,
    root: git(["rev-parse", "--show-toplevel"]).trim(),
    main,
    verified: sha("verified"),
    slices: unavailable(slices) ? slices : slices.slices,
    activeUnits: unavailable(slices) ? [] : slices.activeUnits,
    ...(unavailable(slices) ? {} : {measurementUnit: slices.measurementUnit}),
    now,
    disk: {filesystems: () => capacity.filesystems(), census: () => readDiskCensus(fullCheckLayout(cache).diskCensus)},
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
