import {gitArguments} from "../gate/git-arguments/main.ts";
// The git the full check needs: first-parent ranges of main, the reverts a
// range already holds, and a commit with culprits reverted, made in the object
// store (`merge-tree` and `commit-tree`), so composing one leaves the
// repository's worktree, index and refs alone.
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { inventories } from "../landing/git.ts";
import { revertedBy } from "../tasks/links.ts";
import { PENDING_WHEN_ABSENT_DIRECTORIES, pendingWhenAbsent } from "../records/pending-when-absent.ts";

export { revertedBy } from "../tasks/links.ts";

export type GitResult = { status: number | null; stdout: string; stderr: string; signal?: string | null };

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
    if (r.error) throw new RevertExecutionError(`git ${args.join(" ")}: ${r.error.message}`, { cause: r.error });
    return { status: r.status, stdout: r.stdout, stderr: r.stderr, signal: r.signal };
  }
  /** Its output as git wrote it, for a format whose columns matter; a non-zero status throws, naming the command. */
  output(args: string[], input?: string): string {
    const r = this.try(args, input);
    if (r.signal || r.status !== 0) throw executionError(args, r);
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
    const args = ["rev-parse", "--verify", "--quiet", `${rev}^{commit}`];
    const r = this.try(args);
    if (!r.signal && r.status === 0) return r.stdout.trim();
    // Quiet verification exits 1 without a diagnostic for an unresolved name.
    if (!r.signal && r.status === 1 && !r.stdout && !r.stderr) return null;
    throw executionError(args, r);
  }
  isAncestor(ancestor: string, descendant: string): boolean {
    const args = ["merge-base", "--is-ancestor", ancestor, descendant];
    const r = this.try(args);
    // merge-base documents 1 for a genuine negative ancestry answer.
    if (r.signal || (r.status !== 0 && r.status !== 1)) throw executionError(args, r);
    return r.status === 0;
  }
  /** Read a known commit, which may have no parent. */
  firstParent(commit: string): string | null {
    return this.run(["log", "-1", "--format=%P", commit]).split(" ")[0] || null;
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

const gitFailure = (result: GitResult) =>
  [result.signal ? `terminated by ${result.signal}` : `exit ${result.status ?? "unknown"}`, result.stderr.trim()].filter(Boolean).join(": ");

export class RevertExecutionError extends Error {}
const executionError = (args: readonly string[], result: GitResult) =>
  new RevertExecutionError(`git ${args.join(" ")}: ${gitFailure(result)}`);
export type RevertRange = { parent: string; tip: string };
export type RevertSpan = RevertRange & { commits: readonly string[] };
export type Composition = { commit: string; inverses: RevertRange[] } | { conflict: string; culprit: string; mergeConflict?: true };

export function onFirstParent(git: Git, ancestor: string, tip: string): boolean {
  if (ancestor === tip) return true;
  if (!git.isAncestor(ancestor, tip)) return false;
  const [oldest] = firstParents(git, ancestor, tip);
  return oldest !== undefined && git.firstParent(oldest) === ancestor;
}

/** Every member must be on the first-parent chain, with no gaps. */
export function isRevertSpan(git: Git, base: string, { parent, tip, commits }: RevertSpan): boolean {
  return commits.at(-1) === tip && git.firstParent(commits[0]!) === parent && onFirstParent(git, tip, base) &&
    firstParents(git, parent, tip).join(" ") === commits.join(" ");
}

export function matchesLandedRevertSpan(git: Git, base: string, span: RevertSpan, landed: readonly string[] | undefined): boolean {
  return landed?.join(" ") === span.commits.join(" ") && isRevertSpan(git, base, span);
}

export const LANDING_SPAN = "Full-check-landing-span: ";
const OID = /^(?:[0-9a-f]{40}|[0-9a-f]{64})$/;

/** The standard revert lines carry the members of a recorded span. */
export function recordedRevertSpan(message: string): RevertSpan | undefined {
  const line = message.split("\n").find(line => line.startsWith(LANDING_SPAN));
  if (!line) return;
  const [parent, tip, extra] = line.slice(LANDING_SPAN.length).split(" ");
  const commits = revertedBy(message);
  if (parent && tip && extra === undefined && OID.test(parent) && commits.length > 1 && commits.at(-1) === tip && commits.every(sha => OID.test(sha)))
    return { parent, tip, commits };
  return undefined;
}

/** Replace just the selected paths in a private index. */
function withPathsFrom(git: Git, base: string, source: string, paths: readonly string[]): string {
  const previous = git.output(["ls-tree", "--full-tree", "-z", source,
    "--", ...paths.map(path => `:(literal)${path}`)]);
  // index-info accepts ls-tree's rows and zero-mode entries for deletions.
  const absent = "0 " + "0".repeat(base.length);
  const removals = paths.map(path => `${absent}\t${path}\0`).join("");
  const scratch = mkdtempSync(join(git.env.TMPDIR ?? tmpdir(), "full-check-revert-"));
  try {
    const indexed = new Git(git.cwd, { ...git.env, GIT_INDEX_FILE: join(scratch, "index") });
    indexed.run(["read-tree", base]);
    indexed.run(["update-index", "-z", "--index-info"], removals + previous);
    return indexed.run(["write-tree"]);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

function mergeInverse(git: Git, base: string, current: string, inverse: string): { tree: string; conflict: boolean } {
  const merged = git.try(["merge-tree", "--write-tree", "--no-messages", `--merge-base=${base}`, current, inverse]);
  const tree = merged.stdout.split("\n")[0]!.trim();
  if (merged.signal || (merged.status !== 0 && merged.status !== 1) || !OID.test(tree) || tree.length !== base.length)
    throw new RevertExecutionError(`git merge-tree: ${gitFailure(merged)}${OID.test(tree) ? "" : "; missing tree object ID"}`);
  return { tree, conflict: merged.status === 1 };
}

/** The records the range deleted whose absence means pending (records/pending-when-absent.ts). */
function deletedPendingRecords(git: Git, { parent, tip }: RevertRange): string[] {
  const records = (commit: string) => git.output(["ls-tree", "-r", "-z", "--name-only", commit, "--", ...PENDING_WHEN_ABSENT_DIRECTORIES])
    .split("\0").filter(path => path && pendingWhenAbsent(path));
  const kept = new Set(records(tip));
  return records(parent).filter(path => !kept.has(path));
}

/**
 * The inverse of a range is its parent, with two kinds of path taken from its
 * tip so that the merge leaves them as current has them. Generated bytes
 * have no inverse delta. A record the range deleted, which made its case
 * pending, stays absent: restored, it would carry its source's identity from
 * before the range, which today's tree need not have. Scoped `paths` revert
 * those paths alone. Composition and the landing's verification both use this
 * tree, so a revert is verified exactly against it.
 */
export function revertTree(git: Git, current: string, range: RevertRange, paths?: readonly string[]): { tree: string; conflict: boolean } {
  const { parent, tip } = range;
  if (paths) return mergeInverse(git, tip, current, paths.length ? withPathsFrom(git, tip, parent, paths) : tip);
  const generated = git.run(["diff", "--name-only", parent, tip, "--no-renames", "--", ...inventories]) ? inventories : [];
  const fromTip = [...generated, ...deletedPendingRecords(git, range)];
  return mergeInverse(git, tip, current, fromTip.length ? withPathsFrom(git, parent, tip, fromTip) : parent);
}

/**
 * Revert newest first in the object store. A span is one inverse ordered by its
 * last commit. An operation already covered by a span needs no separate inverse.
 */
export function composeReverts(git: Git, base: string, culprits: readonly string[], message: (culprit: string, commits: readonly string[], range: RevertRange) => string,
  scopedPaths?: (culprit: string) => readonly string[] | undefined, spans?: ReadonlyMap<string, RevertSpan>): Composition {
  const targets = [...culprits].reverse().map(culprit => {
    const span = spans?.get(culprit);
    return { culprit, span, commits: span?.commits ?? [culprit], tip: span?.tip ?? culprit };
  });
  if (spans?.size) {
    const invalid = targets.find(({ culprit, span }) => span && (!span.commits.includes(culprit) || !isRevertSpan(git, base, span)));
    if (invalid) return { conflict: `the revert span of ${invalid.culprit.slice(0, 12)} is not contiguous on ${base.slice(0, 12)}`, culprit: invalid.culprit };
    targets.sort((a, b) => a.tip === b.tip ? b.commits.length - a.commits.length : git.isAncestor(a.tip, b.tip) ? 1 : -1);
  }
  const covered = new Set<string>();
  const inverses: RevertRange[] = [];
  let current = base;
  for (const { culprit, commits, tip, span } of targets) {
    if (commits.every(sha => covered.has(sha))) continue;
    if (commits.some(sha => covered.has(sha))) return { conflict: `the revert span of ${culprit.slice(0, 12)} overlaps another inverse`, culprit };
    const parent = span?.parent ?? git.firstParent(culprit);
    if (!parent) return { conflict: `${culprit.slice(0, 12)} has no parent to revert to`, culprit };
    const scoped = commits.length === 1 ? scopedPaths?.(culprit) : undefined;
    const paths = scoped?.filter(path => !inventories.some(inventory => inventory === path));
    if (paths?.length) {
      const changed = git.output(["--literal-pathspecs", "diff", "--name-only", "--no-renames", "-z", culprit, current, "--", ...paths]).split("\0").filter(Boolean);
      if (changed.length) return { conflict: `records revert held: main changed ${changed.join(", ")} since ${culprit.slice(0, 12)}`, culprit };
    }
    const range = { parent, tip };
    const merged = revertTree(git, current, range, paths);
    if (merged.conflict) {
      const description = commits.length > 1 ? `landing span ${commits[0]!.slice(0, 12)} through ${tip.slice(0, 12)}` : culprit.slice(0, 12);
      return { conflict: `the revert of ${description} does not apply to ${current.slice(0, 12)}`, culprit, mergeConflict: true };
    }
    current = git.run(["commit-tree", merged.tree, "-p", current, "-F", "-"], message(culprit, commits, range));
    inverses.push(range);
    for (const sha of commits) covered.add(sha);
  }
  return { commit: current, inverses };
}
