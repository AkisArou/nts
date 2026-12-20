import {assertStateVersion} from '../gate/state-version.ts';
import {versionedRecord,withStateWrite} from '../gate/state-file.ts';
// Work the full check starts in the background (docs/workflow.md, "After
// landing: the full check"): each piece runs in a systemd user unit of its own,
// named for its kind of work, so it outlives the controller that started it
// and the controller goes on with the core while it runs. A part's records run
// is one (service.ts), the nightly benchmark run another (bench.ts).
//
// The controller writes the job -- its unit's name and the file its outcome
// goes to -- into its state before the unit exists, and reads the outcome once
// the unit is gone. A controller that restarts finds the work by that name:
//
//   running                 it waits: a second unit of that name cannot start;
//   gone, with an outcome   the work ended, and the outcome says how;
//   gone, without one       the work stopped before it finished (stopped by
//                           hand, killed, the machine restarted): it is started
//                           once more (STARTS), and then it is given up.
//
// The work writes its outcome itself, whole, as its last act (writeOutcome),
// so an outcome is always all of one run's and never half of one. It runs the
// code of a tree reserved for it while it runs, so a controller handoff can
// join and update the controller without changing the background job's files. A
// unit past its hang guard (its RuntimeMaxSec) is stopped, and ends as any
// stopped unit does: gone, with no outcome, not measured.
//
// systemdUnits() starts each one with `systemd-run --user --unit=<name>
// --collect`: --collect unloads a unit when it ends, failed or not, so its
// name is free again and `running` says false. A unit is stopped by its name,
// `systemctl --user stop <name>`, never by a PID.
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, rmSync } from "node:fs";
import { systemdEnvironment } from "../gate/environment.ts";
import { newToolingSlice, stopToolingSlice, toolingSlice, toolingSliceArgs } from "../gate/tooling-slice.ts";
import { oomRank, rankOfSlice, RANK_SLICES, withOomScore, type Priority } from "../gate/ranks.ts";
import { ownUnit, rankHierarchySlice, requireOwnUnit, requirePlacement, startBoundSlice } from "../gate/scopes/bound-slice.ts";
import { temporaryScopeBinding } from "../gate/run-temporary-receipt.ts";
import { moduleGraph } from "../gate/module-closure.ts";
import { matchesModuleMember, selectionInput } from "../gate/reader-inputs/main.ts";
import { parseNameStatus } from "../gate/change-paths.ts";
import { changedProjectMember, type ProjectMatch } from "../gate/project-discovery.ts";
import { userManager, userManagerFailure } from "../gate/user-manager.ts";
import type { Git } from "./git.ts";

/** One unit: its name, the tree it works in and whose code it runs, its command, and the file its output goes to. */
export type UnitSpec = {
  /** The unit's name, without `.service`: one name for one kind of work, so a second cannot start while it runs. */
  name: string;
  cwd: string;
  command: readonly string[];
  /** Its standard output and error, appended. */
  log: string;
  /** Its own properties, beside those every unit has (a hang guard, RuntimeMaxSec=, say). */
  properties?: readonly string[];
  rank?: Priority;
};

export type WaitedUnitSpec = Omit<UnitSpec, "log">;

export type Units = {
  /** Start a unit of `spec`; null when it started, else why not (a unit of that name already loaded, say). */
  start(spec: UnitSpec): string | null;
  /** Whether a unit of that name is loaded: starting, running or stopping. Throws when that cannot be told. */
  running(name: string): boolean;
  /** Request a stop by name. The owner still waits for the unit to be gone. */
  stop?(name: string): void;
};

/** A background service's own units join one measured, owner-bound slice. */
export function boundBackground(rank: Priority, env: NodeJS.ProcessEnv, properties: (rank: Priority) => readonly string[]) {
  const slice = newToolingSlice(false, env, rank);
  const cgroup = startBoundSlice(slice, requireOwnUnit(), { rank, env });
  return {
    cgroup,
    run: (spec: WaitedUnitSpec) => systemdUnits(properties, { ...env, NTS_TOOLING_SLICE: slice }).run({ ...spec, rank }),
    close: () => stopToolingSlice(slice),
  };
}

type LostJob = { state: "lost"; why: string; again: boolean };

/** A piece of background work as the controller's state records it. */
export type Job = {
  unit: string;
  /** The file the work writes its outcome to, as its last act. */
  outcome: string;
  /** When it was last started. */
  at: string;
  /** How many times it was started, this time included. */
  starts: number;
  /** When its outcome was read. */
  ended?: string;
  /** This attempt's wall budget, log growth, first loss and saved decision to stop. */
  guard?: { hours: number; fallback: boolean; progress?: { bytes: number; at: number }; lost?: LostJob & { at: number }; stopped?: string };
};

/** How many times a job is started: once, and once more after a unit that was gone without an outcome. */
export const STARTS = 2;

/** What every outcome says: when the work ended, and its exit status. Each kind of work adds its own fields. */
export type Outcome = { version: 1; at: string; status: number };

/** Use the pinned entry's reader declarations. Compare committed paths so a
 * writer in that worktree cannot turn an output into a change to its code. */
export function pinnedModuleChanges(git: Git, measured: string, entry: string) {
  let checked = measured, reads: ((path: string) => boolean) | undefined;
  let projects: readonly ProjectMatch[] = [];
  return (main = git.run(["rev-parse", "refs/heads/main"])): { main: string; path: string } | undefined => {
    if (main === checked) return undefined;
    if (!reads) {
      if (git.run(["rev-parse", "HEAD"]) !== measured) throw Error(`records tooling tree is no longer at ${measured}`);
      const graph = moduleGraph({ sourceRoot: git.cwd, corpusProjects: "declared" });
      try {
        const { files, directories, optionalFiles, projectMatches } = graph.describe([entry]);
        projects = projectMatches;
        const exact = new Set(files);
        for (const row of optionalFiles) if (!row.inspectionOnly && selectionInput(row)) exact.add(row.path);
        // A recursive declaration selects new members as well as the paths
        // tracked in the pinned tree. Use the same matcher as module discovery.
        const populations = directories.filter(row => row.kind !== "inspection" && !row.fixture)
          .map(({ directory, member }) => ({ prefix: directory ? `${directory}/` : "", member }));
        reads = path => path !== "" && (exact.has(path) || populations.some(({ prefix, member }) =>
          path.startsWith(prefix) && (member === undefined || matchesModuleMember(path.slice(prefix.length), member))));
      }
      finally { graph.close(); }
    }
    const changes = parseNameStatus(git.output(["diff", "--name-status", "--no-renames", "-z", measured, main, "--"]));
    const declared = reads;
    const path = changes.find(change => declared(change.path))?.path ??
      changedProjectMember(git.cwd, projects, changes, file => git.output(["show", `${main}:${file}`]));
    if (path) return { main, path };
    checked = main;
    return undefined;
  };
}

/** The outcome, whole: written beside itself and renamed into place, so a reader finds all of it or nothing. */
export function writeOutcome<T extends object>(file: string, value: T & { status: number }, at = new Date()): void {
  versionedRecord(file,1,{version:1,at:at.toISOString(),...value});
}

/** The outcome a job wrote, or null when it wrote none. */
export function readOutcome<T extends object = object>(file: string): (Outcome & T) | null {
  if (!existsSync(file)) return null;
  const value = JSON.parse(readFileSync(file, "utf8")) as Outcome & T;
  assertStateVersion(value,1,file);
  if (value.version !== 1 || typeof value.status !== "number") throw new Error(`${file}: not an outcome of version 1`);
  return value;
}

/** The job of the unit named `unit`, started now for the first time; its outcome goes to `outcome`. */
export function newJob(unit: string, outcome: string, at: Date): Job {
  return { unit, outcome, at: at.toISOString(), starts: 1 };
}

/**
 * Start `job`'s unit. Its earlier outcome goes first, so the one read later is
 * this run's; then the job is saved where the controller keeps it (`save`),
 * before the unit exists, so a controller that stops in between finds the
 * unit by its name. Null when the unit started, else why not.
 */
export function start(units: Units, spec: UnitSpec, job: Job, save: () => void): string | null {
  if (spec.name !== job.unit) throw new Error(`the job is ${job.unit}'s, not ${spec.name}'s`);
  withStateWrite(job.outcome,1,()=>rmSync(job.outcome,{force:true}));
  save();
  try { return units.start(spec); }
  catch (error) { return error instanceof Error ? error.message : String(error); }
}

export type Seen<T extends object> =
  | { state: "running" }
  | { state: "ended"; outcome: Outcome & T }
  /** Gone without an outcome it can read, and why; `again` when it may be started once more (startAgain). */
  | LostJob;

/** What a job is now, by its unit's name. An ended job is marked so. */
export function look<T extends object = object>(job: Job, units: Units, now: Date): Seen<T> {
  if (units.running(job.unit)) return { state: "running" };
  let outcome: (Outcome & T) | null;
  // An outcome is written whole, so one that cannot be read was damaged after:
  // the work ended, and running it again would not tell how.
  try { outcome = readOutcome<T>(job.outcome); }
  catch (error) { return { state: "lost", why: `its outcome cannot be read: ${error instanceof Error ? error.message : String(error)}`, again: false }; }
  if (!outcome) return { state: "lost", why: `${job.unit} is gone and wrote no outcome`, again: job.starts < STARTS };
  job.ended = now.toISOString();
  return { state: "ended", outcome };
}

/** A lost job started once more (start), never more than STARTS times in all. */
export function startAgain(units: Units, spec: UnitSpec, job: Job, now: Date, save: () => void): string | null {
  if (job.starts >= STARTS) throw new Error(`${job.unit} was started ${job.starts} times already`);
  job.starts += 1;
  job.at = now.toISOString();
  return start(units, spec, job, save);
}

/** `systemctl show`'s KEY=value lines. */
function shown(text: string): Record<string, string> {
  return Object.fromEntries(text.split("\n").filter(line => line.includes("=")).map(line => [line.slice(0, line.indexOf("=")), line.slice(line.indexOf("=") + 1)]));
}

/**
 * The user manager's units. Each is started with `properties` (unit.ts's
 * lowPriority), the gate's host capabilities from `env` and its working
 * directory, as Type=exec, so a command that cannot start fails its start.
 * Inside a tooling run it joins that run's slice, which stops it with the run;
 * otherwise it competes among every rank's work at its named rank.
 */
export function systemdUnits(properties: (rank: Priority) => readonly string[], env: NodeJS.ProcessEnv = process.env): Units & {
  run(spec: WaitedUnitSpec): string | null;
} {
  const launch = (spec: UnitSpec | WaitedUnitSpec) => {
    const rank = spec.rank ?? "full-check";
    const slice = toolingSlice(env);
    const configured = [...properties(rank), ...spec.properties ?? []];
    const settings = slice === undefined ? configured : withOomScore(configured, rankOfSlice(slice) ?? oomRank(rank));
    // A replacement controller adopts the job in the enclosing slice.
    // The scratch handoff follows that slice, which outlives either controller.
    const owner=slice&&!rankHierarchySlice(slice)?slice:ownUnit();
    if(slice)requirePlacement(slice,'join');
    const binding=temporaryScopeBinding(spec.name+'.service',owner,{slice:slice??RANK_SLICES[rank],env,onlyWithTemporary:true});
    const streams = "log" in spec
      ? [`--property=StandardOutput=append:${spec.log}`, `--property=StandardError=append:${spec.log}`]
      : ["--wait", "--pipe"];
    const r = spawnSync("systemd-run", [
      "--user", `--unit=${spec.name}`, "--collect", "--quiet", "--expand-environment=no", ...toolingSliceArgs(env, rank),
      "--property=Type=exec", ...settings.map(property => `--property=${property}`), ...binding,
      ...streams,
      `--working-directory=${spec.cwd}`, ...systemdEnvironment(env),
      ...(spec.rank && slice ? [`--setenv=NTS_TOOLING_SLICE=${slice}`] : []), "--", ...spec.command,
    ], { encoding: "utf8", stdio: "log" in spec ? "pipe" : "inherit" });
    if (r.error) return `systemd-run: ${r.error.message}`;
    const detail = r.stderr?.trim();
    return r.status === 0 ? null : `systemd-run exited ${r.status ?? r.signal}${detail ? `: ${detail}` : ""}`;
  };
  return {
    start: launch,
    run: launch,
    running(name) {
      const r = spawnSync("systemctl", ["--user", "show", `${name}.service`, "--property=LoadState", "--property=ActiveState"], { encoding: "utf8" });
      if (r.error || r.status !== 0) throw new Error(`systemctl --user show ${name}.service: ${r.error?.message ?? r.stderr.trim()}`);
      const unit = shown(r.stdout);
      return unit.LoadState === "loaded" && unit.ActiveState !== "inactive" && unit.ActiveState !== "failed";
    },
    stop(name) {
      const result = userManager("systemctl", ["--no-block", "stop", `${name}.service`], { phase: "tooling-cleanup", timeoutMs: 5_000 });
      if (result.status !== 0) throw new Error(`cannot stop ${name}: ${userManagerFailure(result)}`);
    },
  };
}
