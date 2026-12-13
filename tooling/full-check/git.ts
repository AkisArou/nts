import {gitArguments} from "../gate/git-arguments/main.ts";
// The git the full check needs: first-parent ranges of main, the reverts a
// range already holds, and a commit with culprits reverted, made in the object
// store (`merge-tree` and `commit-tree`), so composing one leaves the
// repository's worktree, index and refs alone.
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { revertedBy } from "../tasks/links.ts";

export { revertedBy } from "../tasks/links.ts";

export type GitResult = { status: number; stdout: string; stderr: string };

export class Git {
  readonly cwd: string;
  readonly env: NodeJS.ProcessEnv;
  constructor(cwd: string, env: NodeJS.ProcessEnv = process.env) {
    this.cwd = cwd;
    this.env = { ...env, GIT_OPTIONAL_LOCKS: "0" };
  }
  /** The command's whole result, whatever its status. */
  try(args: string[], input?: string): GitResult {
    const r = spawnSync("git",gitArguments( args), { cwd: this.cwd, env: this.env, encoding: "utf8", input, maxBuffer: 1 << 28 });
    if (r.error) throw r.error;
    return { status: r.status ?? 1, stdout: r.stdout, stderr: r.stderr };
  }
  /** Its output as git wrote it, for a format whose columns matter; a non-zero status throws, naming the command. */
  output(args: string[], input?: string): string {
    const r = this.try(args, input);
    if (r.status !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr.trim() || `exit ${r.status}`}`);
    return r.stdout;
  }
  /** Its trimmed output; a non-zero status throws, naming the command. */
  run(args: string[], input?: string): string {
    return this.output(args, input).trim();
  }
  ok(args: string[]): boolean {
    return this.try(args).status === 0;
  }
  /** The full object name of a commit, or null when `rev` names none. */
  commit(rev: string): string | null {
    const r = this.try(["rev-parse", "--verify", "--quiet", `${rev}^{commit}`]);
    return r.status === 0 ? r.stdout.trim() : null;
  }
  isAncestor(ancestor: string, descendant: string): boolean {
    return this.ok(["merge-base", "--is-ancestor", ancestor, descendant]);
  }
  subject(commit: string): string {
    return this.run(["log", "-1", "--format=%s", commit]);
  }
}

/** The commits after `from` up to `to` along first parents, oldest first. */
export function firstParents(git: Git, from: string, to: string): string[] {
  const out = git.run(["rev-list", "--first-parent", "--reverse", `${from}..${to}`]);
  return out ? out.split("\n") : [];
}

/**
 * For each commit of the range that a later commit of the range reverts, the
 * first such revert: culprit -> its revert. A revert of a revert brings the
 * first commit back, and a later failure of it is a new culprit, so only the
 * first revert of each commit closes its window.
 */
export function revertsIn(git: Git, commits: readonly string[]): Map<string, string> {
  const position = new Map(commits.map((sha, index) => [sha, index]));
  const found = new Map<string, string>();
  for (const sha of commits) {
    for (const reverted of revertedBy(git.run(["log", "-1", "--format=%B", sha]))) {
      const at = position.get(reverted);
      if (at !== undefined && at < position.get(sha)! && !found.has(reverted)) found.set(reverted, sha);
    }
  }
  return found;
}

export type Composition = { commit: string } | { conflict: string; culprit: string };

/** A synthetic parent differing from the culprit only in the selected paths. */
function scopedParent(git: Git, culprit: string, parent: string, paths: readonly string[]): string {
  const previous = git.output(["ls-tree", "--full-tree", "-z", parent,
    "--", ...paths.map(path => `:(literal)${path}`)]);
  // index-info accepts ls-tree's rows and zero-mode entries for deletions.
  const absent = "0 " + "0".repeat(culprit.length);
  const removals = paths.map(path => `${absent}\t${path}\0`).join("");
  const scratch = mkdtempSync(join(git.env.TMPDIR ?? tmpdir(), "full-check-revert-"));
  try {
    const indexed = new Git(git.cwd, { ...git.env, GIT_INDEX_FILE: join(scratch, "index") });
    indexed.run(["read-tree", culprit]);
    indexed.run(["update-index", "-z", "--index-info"], removals + previous);
    return git.run(["commit-tree", indexed.run(["write-tree"]), "-p", culprit, "-m", "Full check scoped inverse"]);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

/**
 * `base` with each culprit reverted on top, newest first, as a commit only the
 * object store holds. A revert that does not apply cleanly is a conflict, and
 * nothing is made: the caller treats that candidate as one it cannot measure.
 */
export function composeReverts(git: Git, base: string, culprits: readonly string[], message: (culprit: string) => string,
  scopedPaths?: (culprit: string) => readonly string[] | undefined): Composition {
  let current = base;
  for (const culprit of [...culprits].reverse()) {
    const parent = git.commit(`${culprit}^1`);
    if (!parent) return { conflict: `${culprit.slice(0, 12)} has no parent to revert to`, culprit };
    const paths = scopedPaths?.(culprit);
    if (paths?.length) {
      const changed = git.output(["--literal-pathspecs", "diff", "--name-only", "--no-renames", "-z", culprit, current, "--", ...paths]).split("\0").filter(Boolean);
      if (changed.length) return { conflict: `records revert held: main changed ${changed.join(", ")} since ${culprit.slice(0, 12)}`, culprit };
    }
    const inverse = paths?.length ? scopedParent(git, culprit, parent, paths) : parent;
    const merged = git.try(["merge-tree", "--write-tree", "--no-messages", `--merge-base=${culprit}`, current, inverse]);
    if (merged.status !== 0) return { conflict: `the revert of ${culprit.slice(0, 12)} does not apply to ${current.slice(0, 12)}`, culprit };
    const tree = merged.stdout.split("\n")[0]!.trim();
    current = git.run(["commit-tree", tree, "-p", current, "-F", "-"], message(culprit));
  }
  return { commit: current };
}
