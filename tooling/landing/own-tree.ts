// What a check run in the caller's own pool tree needs before it starts:
// `check.ts rerun` (one step of a refused landing) and `check.ts --dry-run`'s
// tree checks both run steps through the landing's runner (run.ts) at that
// tree's HEAD, and both refuse here, with the same words, when the tree
// cannot stand for the commit they check.
import { spawnSync } from "node:child_process";
import { gateEnvironmentError } from "../gate/environment.ts";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { HOST_CAPABILITIES } from "../gate/host-environment.ts";
import { liveTreeRunLock, treeRunLockPath } from "../gate/tree-run-lock.ts";
import { installationCatalogState } from "../inputs/dependency-inputs.ts";

/** Capabilities the canonical environment derives from the tree itself: never taken from a record or a shell. */
export const DERIVED = new Set(["NTS_ORACLE_TYPESCRIPT", "NTS_ORACLE_DEPENDENCIES"]);
const HOST = new Set<string>(HOST_CAPABILITIES);

/** The caller's host capabilities, and nothing else of its shell: a launcher environment for run.ts. */
export function callerHost(caller: NodeJS.ProcessEnv): Record<string, string> {
  return Object.fromEntries(Object.entries(caller).filter((entry): entry is [string, string] => HOST.has(entry[0]) && !DERIVED.has(entry[0]) && typeof entry[1] === "string"));
}

/** Why a run cannot start: 2 for a tree that cannot stand for the commit, 3 for one a live gate runner owns. */
export type OwnTreeRefusal = { status: 2 | 3; message: string };

/**
 * Why `what` cannot run its steps in `tree`, or null. The tree must be clean
 * (untracked files included), at `commit` when one is named, on an
 * installation catalog that matches its pins, and owned by no live gate
 * runner.
 */
export function ownTreeRefusal(what: string, root: string, tree: string, caller: NodeJS.ProcessEnv, commit?: string): OwnTreeRefusal | null {
  const dirty = spawnSync("git", gitArguments(["status", "--porcelain", "--untracked-files=normal"]), { cwd: tree, encoding: "utf8" }).stdout.trim();
  if (dirty) return { status: 2, message: `${what} checks a commit, and this tree has uncommitted changes:\n${dirty}` };
  if (commit !== undefined) {
    const head = spawnSync("git", gitArguments(["rev-parse", "HEAD"]), { cwd: tree, encoding: "utf8" }).stdout.trim();
    if (head !== commit) return { status: 2, message: `${what} checks this tree at its HEAD, and HEAD ${head.slice(0, 12) || "(none)"} is not ${commit.slice(0, 12)}` };
  }
  let state: ReturnType<typeof installationCatalogState>;
  try { state = installationCatalogState(root, tree, undefined, caller); }
  catch (error) { return { status: 2, message: `${what} cannot read this tree's installation catalog: ${(error as Error).message}` }; }
  if (state.state === "stale") return { status: 2, message: `${what} runs on this tree's installed packages, and ${state.message}` };
  const path = treeRunLockPath(tree), owner = liveTreeRunLock(path);
  if (owner) return { status: 3, message: `the gate runner (pid ${owner.pid}, logs ${owner.run}) owns ${path}` };
  return null;
}

/**
 * Why `steps` cannot run in `tree` with the launcher environment `env`, or
 * null: a capability a step declares (run.mjs --capabilities) that `env`
 * lacks, named before anything starts rather than as a late hold.
 */
export function environmentRefusal(tree: string, steps: readonly string[], interop: string | null, env: Record<string, string>): OwnTreeRefusal | null {
  const missing = gateEnvironmentError(tree, steps.filter(name => name !== "build"), interop, env);
  return missing ? { status: 2, message: missing } : null;
}
