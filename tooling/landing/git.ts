import {gitArguments} from "../gate/git-arguments/main.ts";
// The git half of landing a change: rebase it onto the newest main, move main
// to it, push main, and delete the change's branch where nothing on it is lost.
// Every operation names its repository and environment; none touches a
// working tree except the one that has main checked out, which `git merge
// --ff-only` keeps in step.
import { spawnSync } from "node:child_process";
import { dirname, join } from "node:path";
import {mkdirSync,mkdtempSync,rmSync} from 'node:fs';
import {homedir} from 'node:os';
import {oracleSourceDigests} from '../differential/oracle-source-digests.ts';
import {RECORDS,recordPath,scopedProgramRecordRevert} from '../differential/oracle-record-paths.ts';
import { oracleOwnerFixActive, oracleOwnerFixes } from "../records/oracle-owner-fix.ts";
import { issuesNamed, withFixes } from "../tasks/links.ts";
import { issueOfBranch } from '../tasks/branch.ts';
import { FULL_GATE_RECORD, retireFullGatePaths } from "../gate/full-gate-census.ts";
import { chooseJdk } from "../gate/jdk.ts";
import { TOOLING_DIAGNOSTICS } from "../gate/tooling-type-records.ts";
import { inventoryDigest } from "../gate/landing-inventory-output.ts";

export const INVENTORY_PATHS = { "gate-inputs": FULL_GATE_RECORD, "tooling-types": TOOLING_DIAGNOSTICS } as const;
export const inventories = Object.values(INVENTORY_PATHS);

export type GitResult = { status: number; stdout: string; stderr: string };
export type Git = { root: string; env?: NodeJS.ProcessEnv;
  observe?: (args: readonly string[], cwd: string, env: NodeJS.ProcessEnv, input?: string) => GitResult;
};
export class GitError extends Error {}

function run(git: Git, args: readonly string[], cwd = git.root, env = git.env ?? process.env, input?: string): GitResult {
  if (git.observe) return git.observe(args, cwd, env, input);
  const r = spawnSync("git",gitArguments( args), { cwd, env, encoding: "utf8", maxBuffer: 64 << 20, input });
  if (r.error) throw new GitError(`git ${args[0]}: ${r.error.message}`);
  if (r.status === null) throw new GitError(`git ${args[0]}: ${r.signal ? `terminated by ${r.signal}` : "no exit status"}`);
  return { status: r.status, stdout: r.stdout ?? "", stderr: (r.stderr ?? "").trim() };
}
function checkedOutput(git: Git, args: readonly string[], cwd = git.root, env?: NodeJS.ProcessEnv, input?: string): string {
  const r = run(git, args, cwd, env, input);
  if (r.status !== 0) throw new GitError(`git ${args.join(" ")}: ${r.stderr || `exit ${r.status}`}`);
  return r.stdout;
}
function checked(git: Git, args: readonly string[], cwd = git.root, env?: NodeJS.ProcessEnv, input?: string): string {
  return checkedOutput(git, args, cwd, env, input).trim();
}

/** The checkout every worktree shares: main lives there. */
export function sharedCheckout(cwd = process.cwd()): string {
  const r = spawnSync("git",gitArguments( ["rev-parse", "--path-format=absolute", "--git-common-dir"]), { cwd, encoding: "utf8" });
  if (r.status !== 0) throw new GitError(`not in a git repository: ${cwd}`);
  return dirname(r.stdout.trim());
}

export function revParse(git: Git, rev: string): string {
  return checked(git, ["rev-parse", "--verify", "--end-of-options", `${rev}^{commit}`]);
}
export function treeOf(git: Git, rev: string): string {
  return checked(git, ["rev-parse", "--verify", "--end-of-options", `${rev}^{tree}`]);
}
export function isAncestor(git: Git, ancestor: string, of: string): boolean {
  const r = run(git, ["merge-base", "--is-ancestor", ancestor, of]);
  if (r.status !== 0 && r.status !== 1) throw new GitError(`git merge-base --is-ancestor: ${r.stderr || `exit ${r.status}`}`);
  return r.status === 0;
}
export function hasCommit(git: Git, sha: string): boolean {
  return run(git, ["cat-file", "-e", `${sha}^{commit}`]).status === 0;
}

/** Every path a range touches, both sides of a rename. */
export function changedPaths(git: Git, base: string, tip: string): string[] {
  return checked(git, ["diff", "--name-only", "--no-renames", "-z", base, tip]).split("\0").filter(Boolean);
}

export function committedInventory(git: Git, commit: string, path: string): string {
  const item = checked(git, ["ls-tree", "--full-tree", commit, "--", path]);
  if (!item.startsWith("100644 blob ")) throw Error(`${commit}:${path}: expected a regular inventory blob`);
  return checkedOutput(git, ["show", `${commit}:${path}`]);
}

function privateIndex<T>(git: Git, prefix: string, work: (env: NodeJS.ProcessEnv) => T): T {
  const scratch = git.env?.TMPDIR ?? process.env.TMPDIR ?? join(homedir(), ".cache/nts-landing");
  mkdirSync(scratch, { recursive: true });
  const temporary = mkdtempSync(join(scratch, prefix));
  try { return work({ ...(git.env ?? process.env), GIT_INDEX_FILE: join(temporary, "index") }); }
  finally { rmSync(temporary, { recursive: true, force: true }); }
}

function copyCommit(git: Git, commit: string, tree: string, parent: string, message: string, env = git.env ?? process.env): string {
  const [name, email, date] = checked(git, ["log", "-1", "--format=%an%x00%ae%x00%ad", "--date=raw", commit]).split("\0");
  const author = { ...env, GIT_AUTHOR_NAME: name!, GIT_AUTHOR_EMAIL: email!, GIT_AUTHOR_DATE: date! };
  return checked(git, ["commit-tree", tree, "-p", parent, "-F", "-"], git.root, author, message);
}

export function inventoryCommit(git: Git, candidate: string, records: Readonly<Record<string, string>>, message: string): string {
  return privateIndex(git, "landing-inventory-", env => {
    checked(git, ["read-tree", candidate], git.root, env);
    for (const [path, bytes] of Object.entries(records)) {
      stageInventory(git, env, path, bytes);
    }
    const tree = checked(git, ["write-tree"], git.root, env);
    return tree === treeOf(git, candidate) ? candidate : checked(git, ["commit-tree", tree, "-p", candidate, "-F", "-"], git.root, {
      ...env, GIT_AUTHOR_NAME: "nts landing check", GIT_AUTHOR_EMAIL: "landing@nts",
      GIT_COMMITTER_NAME: "nts landing check", GIT_COMMITTER_EMAIL: "landing@nts",
    }, message);
  });
}

function stageInventory(git: Git, env: NodeJS.ProcessEnv, path: string, bytes: string): void {
  if (!inventories.includes(path)) throw Error(`unexpected landing inventory path: ${path}`);
  const blob = checked(git, ["hash-object", "-w", "--stdin"], git.root, env, bytes);
  checked(git, ["update-index", "--add", "--cacheinfo", "100644", blob, path], git.root, env);
}

export function hasInventoryWriters(git: Git, revision: string): boolean {
  const found = run(git, ["cat-file", "-t", `${revision}:tooling/gate/landing-inventory-output.ts`]);
  return found.status === 0 && found.stdout.trim() === "blob";
}

export function commitParents(git: Git, commit: string): string[] {
  return checked(git, ["log", "-1", "--format=%P", commit]).split(" ").filter(Boolean);
}

export function commitMessage(git: Git, commit: string): string {
  return checkedOutput(git, ["log", "-1", "--format=%B", commit]);
}

export function fullCheckOwns(git: Git, kind: "records" | "reverts", owner: string, submitted: string): boolean {
  if (!/^[a-f0-9]{40,64}$/.test(owner)) return false;
  const ref = run(git, ["rev-parse", "--verify", `refs/full-check/${kind}/${owner.slice(0, 12)}`]);
  return ref.status === 0 && ref.stdout.trim() === submitted;
}

export function inventorySourceKey(git: Git, commit: string): string {
  const entries = checkedOutput(git, ["ls-tree", "-r", "-z", commit]).split("\0");
  return inventoryDigest(entries.filter(entry => !inventories.includes(entry.slice(entry.indexOf("\t") + 1))).join("\0"));
}

export const CENSUS_RETIREMENTS_TRAILER = "Full-gate-retirements-only: yes";
export type Rebased = { tip: string; replayed: number; skipped: number; leftPending?:string[]; allOracleEditsDropped?:true; inventoriesDropped?:true;
  pendingTypeNomination?:true; censusNotes?:string[]; missingOwnerFixes?: Record<string,number> } | { conflict: string; files: string[]; reason?: string };

/** Read the measured revision from the full-check records trailer. */
function recordsMeasuredAt(git:Git,commit:string,trailers:string):string|null{
  const measured=[...trailers.matchAll(/^Records-measured-at: (.*)$/gm)];
  if(!measured.length)return null;
  if(measured.length!==1||! /^[0-9a-f]{40,64}$/.test(measured[0]![1]!))throw new GitError(`${commit}: invalid Records-measured-at trailer`);
  return revParse(git,measured[0]![1]!);
}

/** Remove generated inventories and stale oracle edits before replay.
 * The private index never becomes a checkout's index or changes its files. */
function filterSubmission(git:Git,commit:string,base:string,message:string):{commit:string|null;leftPending:string[];inventoriesDropped?:true;pendingTypeNomination?:true;censusNote?:string;missingOwnerFixes?:Record<string,number>}{
  const trailers=checked(git,['interpret-trailers','--parse'],git.root,undefined,message);
  const measured=recordsMeasuredAt(git,commit,trailers);
  const parent=revParse(git,`${commit}^`);
  const changed=changedPaths(git,parent,commit),generated=changed.filter(path=>inventories.includes(path));
  const owned=measured!==null&&fullCheckOwns(git,"records",measured,commit);
  const census=owned&&generated.includes(FULL_GATE_RECORD)?censusReplay(git,measured,base,commit,parent,changed):undefined;
  const discard=generated.filter(path=>path!==FULL_GATE_RECORD||!census?.keep);
  const paths=measured===null?[]:checked(git,['diff','--name-only','--no-renames','--diff-filter=AMT','-z',parent,commit,'--',RECORDS]).split('\0').filter(Boolean);
  const shards=paths.flatMap(path=>{
    const fixture=path.startsWith(`${RECORDS}/`)?path.slice(RECORDS.length+1,-'.json'.length):'';
    try{return recordPath(fixture)===path?[{path,fixture}]:[];}catch{return [];}
  });
  const stale=measured!==null&&shards.length?staleOracleEdits(git,shards,measured,base,trailers):[];
  if(!stale.length&&!discard.length&&census?.replacement===undefined)return {commit,leftPending:[]};
  return privateIndex(git,'landing-replay-',env=>{
    checked(git,['read-tree',commit],git.root,env);
    if(discard.length||stale.length)
      checked(git,['--literal-pathspecs','restore',`--source=${parent}`,'--staged','--',...discard,...stale.map(one=>one.path)],git.root,env);
    if(census?.replacement!==undefined)stageInventory(git,env,FULL_GATE_RECORD,census.replacement);
    const tree=checked(git,['write-tree'],git.root,env);
    const leftPending=stale.map(one=>one.fixture);
    const fixes=stale.flatMap(({fixture,issue})=>issue===undefined?[]:[[fixture,issue] as const]);
    const pending={leftPending,...(fixes.length?{missingOwnerFixes:Object.fromEntries(fixes)}:{})};
    if(tree===treeOf(git,parent)){
      if(owned&&discard.includes(TOOLING_DIAGNOSTICS))
        return {commit:null,...pending,pendingTypeNomination:true,censusNote:census?.note};
      return {commit:null,...pending,censusNote:census?.note,...(discard.length||census?.replacement!==undefined?{inventoriesDropped:true}:{})};
    }
    const notes=stale.map(({fixture,issue})=>{
      const reason=issue===undefined?`sources changed since ${measured!.slice(0,12)}`:`owner fix for #${issue} no longer qualifies`;
      return `Oracle-left-pending: ${fixture} (${reason} at landing base ${base.slice(0,12)})`;
    });
    if(census?.replacement!==undefined)notes.push(CENSUS_RETIREMENTS_TRAILER);
    const filtered=copyCommit(git,commit,tree,parent,notes.length?`${message}\n${notes.join('\n')}\n`:message+'\n',env);
    return {commit:filtered,...pending,censusNote:census?.note};
  });
}

function censusReplay(git: Git, measured: string, base: string, commit: string, parent: string, changed: readonly string[]) {
  const prior = committedInventory(git, measured, FULL_GATE_RECORD);
  const label = `full-gate inventory measured at ${measured.slice(0, 12)}`;
  if (!isAncestor(git, measured, base) || prior !== committedInventory(git, base, FULL_GATE_RECORD) ||
      prior !== committedInventory(git, parent, FULL_GATE_RECORD))
    return { keep: false, note: `${label}: accepted baseline changed; left pending` };
  // Coapplied records can change the census inputs, including the set of tracked paths.
  if (changed.every(path => inventories.includes(path)) && inventorySourceKey(git, measured) === inventorySourceKey(git, base))
    return { keep: true };
  const replacement = retireFullGatePaths(prior, committedInventory(git, commit, FULL_GATE_RECORD));
  return { keep: true, replacement, note: replacement === prior
    ? `${label}: source changed and no fallback retirements remain; refresh left pending`
    : `${label}: carrying fallback retirements; policy refresh left pending` };
}

function staleOracleEdits(git:Git,shards:{path:string;fixture:string}[],measured:string,base:string,trailers:string) {
  const names=shards.map(one=>one.fixture);
  const sourceOptions={blobDigests:new Map<string,string>(),...(git.env?{env:git.env}:{})};
  const was=oracleSourceDigests(git.root,names,{...sourceOptions,commit:measured});
  const now=oracleSourceDigests(git.root,names,{...sourceOptions,commit:base});
  const fixes=oracleOwnerFixes(trailers);
  const fixActive=oracleOwnerFixActive({isAncestor:(from,to)=>isAncestor(git,from,to),output:args=>checkedOutput(git,args)},measured,base);
  const stale: {path:string;fixture:string;issue?:number}[]=[];
  for (const shard of shards) {
    const fix=fixes.get(shard.path);
    if (fix && !fixActive(fix)) stale.push({...shard,issue:fix.issue});
    else if (was.get(shard.fixture)!==now.get(shard.fixture)) stale.push(shard);
  }
  return stale;
}

/**
 * `sha` replayed onto `onto`, without touching a working tree (`git replay`).
 * Only the commits whose change `onto` does not already have are replayed, as
 * `git rebase` skips them (`git cherry`): a fixture that landed on its own
 * ahead of its fix is not replayed again. A conflict names the commit and the
 * files it conflicts in.
 */
export function rebaseOnto(git: Git, onto: string, sha: string): Rebased {
  const onLine=isAncestor(git, onto, sha);
  const from = checked(git, ["merge-base", onto, sha]);
  // `git replay` does not replay merges, and a task's branch is a line of commits.
  const merge = checked(git, ["rev-list", "--merges", `${from}..${sha}`]).split("\n").filter(Boolean).at(-1);
  if (merge) return { conflict: merge, files: [], reason: "it is a merge: rebase the branch onto main by hand, as a line of commits" };
  const marks = onLine?checked(git,['rev-list','--reverse',`${from}..${sha}`]).split('\n').filter(Boolean).map(commit=>`+ ${commit}`):checked(git, ["cherry", onto, sha, from]).split("\n").filter(Boolean);
  const pending = marks.filter(line => line.startsWith("+ ")).map(line => line.slice(2));
  let tip = onto;
  const leftPending:string[]=[];
  const missingOwnerFixes:Record<string,number>={};
  const censusNotes:string[]=[];
  let dropped=0,inventoriesDropped=false,pendingTypeNomination=false;
  for (const commit of pending) {
    const message = commitMessage(git, commit).trimEnd();
    const scoped = scopedProgramRecordRevert(message);
    if (scoped && fullCheckOwns(git, "reverts", scoped.culprit, commit)) {
      const files = checkedOutput(git, ["--literal-pathspecs", "diff", "--name-only", "--no-renames", "-z", `${commit}^`, tip, "--", ...scoped.paths]).split("\0").filter(Boolean);
      if (files.length) return {conflict: commit, files, reason: `holds its records revert because main changed ${files.join(", ")}`};
    }
    const filtered=filterSubmission(git,commit,tip,message);
    leftPending.push(...filtered.leftPending);
    Object.assign(missingOwnerFixes,filtered.missingOwnerFixes);
    if(filtered.censusNote)censusNotes.push(filtered.censusNote);
    if(filtered.pendingTypeNomination)pendingTypeNomination=true;
    if(filtered.commit===null){dropped++;inventoriesDropped||=filtered.inventoriesDropped===true;continue;}
    if(revParse(git,`${filtered.commit}^`)===tip){tip=filtered.commit;continue;}
    const replay = run(git, ["replay", "--onto", tip, "--ref", "refs/landing/replayed", "--ref-action", "print", `${filtered.commit}^..${filtered.commit}`]);
    const update = /^update \S+ ([0-9a-f]{40,64}) /m.exec(replay.stdout);
    if (replay.status !== 0 || !update) {
      const { files, tree } = picked(git, filtered.commit, tip);
      const rebuilt = files.length === 1 && files[0] === RUNTIME_JAR ? rebuildRuntimeJar(git, filtered.commit, tip, tree) : undefined;
      if (rebuilt && "tip" in rebuilt) { tip = rebuilt.tip; continue; }
      return { conflict: commit, files, ...rebuilt };
    }
    tip = update[1]!;
  }
  return {
    tip, replayed: onLine?0:pending.length, skipped: marks.length - pending.length,
    ...(leftPending.length?{leftPending:[...new Set(leftPending)]}:{}),
    ...(Object.keys(missingOwnerFixes).length?{missingOwnerFixes}:{}),
    ...(leftPending.length&&dropped===marks.length&&!inventoriesDropped?{allOracleEditsDropped:true}:{}),
    ...(inventoriesDropped?{inventoriesDropped:true}:{}),
    ...(pendingTypeNomination?{pendingTypeNomination:true}:{}),
    ...(censusNotes.length?{censusNotes}:{}),
  };
}

/**
 * `tip` naming issue `n`, so that GitHub closes the issue when main reaches
 * it: "Fixes #n" added to the last commit's message. A change that names the
 * issue already, in any of its commits since `base` (as fixed, or as "Part of"
 * it when the task goes on), lands as it is. The new commit keeps the old
 * one's tree, parents and author; only its message and committer differ, as
 * a replayed commit's committer does.
 */
export function namingIssue(git: Git, base: string, tip: string, n: number): string {
  if (issuesNamed(checked(git, ["log", "--format=%B", `${base}..${tip}`])).includes(n)) return tip;
  const [tree, parents, name, email, date] = checked(git, ["log", "-1", "--format=%T%x00%P%x00%an%x00%ae%x00%ad", "--date=raw", tip]).split("\0");
  const message = withFixes(checked(git, ["log", "-1", "--format=%B", tip]), n);
  const env = { ...(git.env ?? process.env), GIT_AUTHOR_NAME: name!, GIT_AUTHOR_EMAIL: email!, GIT_AUTHOR_DATE: date! };
  const parentArgs = (parents ?? "").split(" ").filter(Boolean).flatMap(parent => ["-p", parent]);
  return checked(git, ["commit-tree", tree!, ...parentArgs, "-F", "-"], git.root, env, message);
}

type LandingReplay = { state: 'check'; tip: string } | { state: 'already' | 'refused' | 'withdrawn'; message: string };

/** Decide what a submission leaves on this main, before any checkout or steps run. */
export function landingReplay(git: Git, base: string, sha: string, branch: string | null, report: (line: string) => void,
  rebase: typeof rebaseOnto = rebaseOnto): LandingReplay {
  const short = (commit: string) => commit.slice(0, 12);
  const rebased = rebase(git, base, sha);
  if ('conflict' in rebased) {
    const message = rebased.reason
      ? `${short(sha)} does not rebase onto main ${short(base)}: ${short(rebased.conflict)} ${rebased.reason}`
      : `${short(sha)} conflicts with main ${short(base)} in ${rebased.files.join(', ') || 'files git did not name'} (at ${short(rebased.conflict)}): rebase it onto main and submit it again`;
    return { state: 'refused', message };
  }
  for (const fixture of rebased.leftPending ?? []) {
    const issue = rebased.missingOwnerFixes?.[fixture];
    const reason = issue === undefined ? "oracle sources changed" : `owner fix for #${issue} no longer qualifies`;
    report(`left pending: ${fixture}: ${reason} at landing base ${short(base)}; its recorded rows were dropped`);
  }
  for (const note of rebased.censusNotes ?? []) report(note);
  if (rebased.pendingTypeNomination && treeOf(git, rebased.tip) === treeOf(git, base)) return { state: 'check', tip: base };
  if (rebased.leftPending?.length && (rebased.tip === base || treeOf(git, rebased.tip) === treeOf(git, base))) {
    const reason = rebased.allOracleEditsDropped ? 'all records were dropped' : 'nothing left after replay';
    return { state: 'withdrawn', message: `withdrawn: ${reason}; left pending: ${rebased.leftPending.join(', ')}` };
  }
  if (rebased.inventoriesDropped && treeOf(git, rebased.tip) === treeOf(git, base))
    return { state: 'withdrawn', message: `withdrawn: nothing left after replay; ${rebased.censusNotes?.join('; ') || 'submitted inventory edits were discarded'}` };
  if (isAncestor(git, rebased.tip, base)) {
    return { state: 'already', message: `${short(sha)} is on main already` };
  }
  const issue = branch === null ? null : issueOfBranch(branch);
  return { state: 'check', tip: issue === null ? rebased.tip : namingIssue(git, base, rebased.tip, issue) };
}

/** The JVM runtime the compiler embeds, committed beside its sources; `runtime_jar.rs` holds it to them byte for byte. */
export const RUNTIME_JAR = "runtime/jvm/nts-runtime.jar";
/** What its `runtime/jvm/build.sh` reads. */
const RUNTIME_JAR_INPUTS = ["runtime/jvm", "compiler/unicode/data/LICENSE"];
const RUNTIME_JAR_BUILD_MS = 5 * 60_000;

/**
 * `commit` on `onto` when `merged`, their tree, conflicts only in the runtime
 * jar: two changes to the runtime never merge as bytes, though their sources do. The jar is
 * built again from the merged sources, in a directory of its own under the
 * JDK they declare. Undefined when a side removed the jar, which no build
 * decides; a reason when the merged sources do not build.
 */
function rebuildRuntimeJar(git: Git, commit: string, onto: string, merged: string): { tip: string } | { reason: string } | undefined {
  if (![commit, onto].every(side => run(git, ["cat-file", "-e", `${side}:${RUNTIME_JAR}`]).status === 0)) return undefined;
  return privateIndex(git, "landing-jar-", index => {
    const dir = dirname(index.GIT_INDEX_FILE!), sources = join(dir, "sources"), archive = join(dir, "sources.tar"), jar = join(dir, "runtime.jar");
    mkdirSync(sources);
    checked(git, ["archive", "--format=tar", `--output=${archive}`, merged, "--", ...RUNTIME_JAR_INPUTS]);
    const { GIT_INDEX_FILE: _index, ...host } = index;
    const env: NodeJS.ProcessEnv = { ...host, TMPDIR: dir };
    const failed = (r: { status: number | null; error?: Error; stderr: string | null }) =>
      ({ reason: `conflicts in ${RUNTIME_JAR}, which does not build from the merged sources: ${r.error?.message ?? (r.stderr?.trim() || `exit ${r.status}`)}` });
    const unpacked = spawnSync("tar", ["-xf", archive, "-C", sources], { env, encoding: "utf8" });
    if (unpacked.status !== 0) return failed(unpacked);
    chooseJdk(env, host, sources);
    const built = spawnSync("sh", [join(sources, "runtime/jvm/build.sh"), jar], { env, encoding: "utf8", timeout: RUNTIME_JAR_BUILD_MS });
    if (built.status !== 0) return failed(built);
    const blob = checked(git, ["hash-object", "-w", "--no-filters", "--", jar]);
    checked(git, ["read-tree", merged], git.root, index);
    checked(git, ["update-index", "--cacheinfo", "100644", blob, RUNTIME_JAR], git.root, index);
    return { tip: copyCommit(git, commit, checked(git, ["write-tree"], git.root, index), onto, `${commitMessage(git, commit).trimEnd()}\n`) };
  });
}

/** The files `commit` conflicts in when picked onto `onto`. */
export const conflictedFiles = (git: Git, commit: string, onto: string): string[] => picked(git, commit, onto).files;

/** `commit` picked onto `onto`: the tree git writes, and the files it could not merge there. */
function picked(git: Git, commit: string, onto: string): { tree: string; files: string[] } {
  const r = run(git, ["merge-tree", "--write-tree", "--name-only", "--no-messages", "--merge-base", `${commit}^`, onto, commit]);
  const lines = r.stdout.split("\n"), tree = lines[0]!;
  if (r.status !== 1) return { tree, files: [] };
  const files: string[] = [];
  for (const line of lines.slice(1)) { if (line === "") break; files.push(line); }
  return { tree, files: [...new Set(files)] };
}

export type Worktree = { path: string; head: string; branch: string | null };
export function worktrees(git: Git): Worktree[] {
  const out: Worktree[] = [];
  for (const record of checked(git, ["worktree", "list", "--porcelain", "-z"]).split("\0\0")) {
    const fields = record.split("\0").filter(Boolean);
    const path = fields.find(f => f.startsWith("worktree "))?.slice(9);
    if (!path || fields.includes("bare")) continue;
    const head = fields.find(f => f.startsWith('HEAD '))?.slice(5) ?? '';
    const branch = fields.find(f => f.startsWith('branch '))?.slice(7).replace(/^refs\/heads\//, '') ?? null;
    out.push({ path, head, branch });
  }
  return out;
}

export type Advanced = { ok: true; via: string } | { ok: false; moved: string } | { ok: false; blocked: string };
/**
 * Move main from `base` to `tip`, a fast-forward, only if main is still at
 * `base`. The tree that has main checked out moves with it (`merge
 * --ff-only`, which refuses rather than overwrite a local change there).
 */
export function advanceMain(git: Git, base: string, tip: string): Advanced {
  const current = revParse(git, "refs/heads/main");
  if (current !== base) return { ok: false, moved: current };
  if (!isAncestor(git, base, tip)) return { ok: false, blocked: `${tip.slice(0, 12)} is not a fast-forward of main` };
  const where = worktrees(git).find(t => t.branch === "main");
  if (where) {
    const r = run(git, ["merge", "--ff-only", "-q", tip], where.path);
    if (r.status !== 0) {
      const now = revParse(git, "refs/heads/main");
      return now !== base ? { ok: false, moved: now } : { ok: false, blocked: `main's checkout ${where.path} refused the fast-forward: ${r.stderr}` };
    }
    return { ok: true, via: where.path };
  }
  const r = run(git, ["update-ref", "-m", "landing: fast-forward", "refs/heads/main", tip, base]);
  if (r.status !== 0) return { ok: false, moved: revParse(git, "refs/heads/main") };
  return { ok: true, via: "refs/heads/main" };
}

export type Pushed = { ok: true } | { ok: false; reason: string };
/** `git push <remote> main`: never forced; a rejection is reported, not resolved. */
export function pushMain(git: Git, remote: string): Pushed {
  const r = run(git, ["push", "--porcelain", remote, "refs/heads/main:refs/heads/main"]);
  return r.status === 0 ? { ok: true } : { ok: false, reason: pushFailure(r) };
}

/** What a refused push says: its porcelain status line, else git's errors. */
function pushFailure(r: { status: number; stdout: string; stderr: string }): string {
  const status = r.stdout.split("\n").find(line => line.startsWith("!"))?.split("\t").slice(2).join(" ");
  const errors = r.stderr.split("\n").filter(line => /^(error|fatal):/.test(line)).join("; ");
  return status || errors || r.stderr.split("\n").filter(Boolean).at(-1) || `exit ${r.status}`;
}

/** Whether origin's main has everything local main has. */
export function pushedMain(git: Git, remote: string): boolean {
  const r = run(git, ["ls-remote", "--heads", remote, "refs/heads/main"]);
  const remoteMain = /^([0-9a-f]{40,64})\s/.exec(r.stdout)?.[1];
  return r.status === 0 && remoteMain === revParse(git, "refs/heads/main");
}

export type BranchOutcome = { where: "local" | "remote"; state: "deleted" | "absent" | "kept"; reason?: string };
/**
 * Delete `branch` here and on `remote` when everything on it is in
 * `submitted`: the commit that landed, or the tip a dropped task gave back
 * (pool.ts's `give --discard`). A branch an agent moved on since then keeps
 * its new work. A branch checked out in a tree is kept; the caller frees the
 * tree first. Each deletion is a compare-and-swap on the value checked.
 */
/**
 * The branches open pull requests on `remote` are based on, with their
 * numbers, or why they cannot be read. Deleting a branch on GitHub closes every
 * pull request based on it: on 11-07 deleting 46 landed port branches closed
 * seven unlanded ports stacked on one of them. A remote that is not on GitHub
 * has no pull requests.
 */
export type PullBases = { read: ReadonlyMap<string, readonly number[]> } | { unreadable: string };
export function openPullBases(git: Git, remote: string): PullBases {
  const url = run(git, ["remote", "get-url", remote]);
  if (url.status !== 0) return { unreadable: `no remote ${remote}: ${url.stderr.trim()}` };
  if (!/github\.com[:/]/.test(url.stdout)) return { read: new Map() };
  const r = spawnSync("gh", ["pr", "list", "--state", "open", "--limit", "1000", "--json", "number,baseRefName,isCrossRepository"], { cwd: git.root, env: git.env, encoding: "utf8" });
  if (r.error || r.status !== 0) return { unreadable: `cannot list open pull requests: ${(r.error?.message ?? r.stderr ?? "").trim()}` };
  const bases = new Map<string, number[]>();
  for (const pull of JSON.parse(r.stdout) as { number: number; baseRefName: string; isCrossRepository?: boolean }[]) {
    if (pull.isCrossRepository) continue;
    bases.set(pull.baseRefName, [...(bases.get(pull.baseRefName) ?? []), pull.number]);
  }
  return { read: bases };
}

export function deleteBranch(git: Git, branch: string, submitted: string, remote: string | null, bases?: PullBases,
  localCleanup?: (remove: (expectedTip?: string) => BranchOutcome) => BranchOutcome): BranchOutcome[] {
  if (!/^[A-Za-z0-9._/-]+$/.test(branch) || branch === "main" || branch.startsWith("-")) throw new GitError(`not a task branch: ${branch}`);
  const ref = `refs/heads/${branch}`;
  const removeLocal = (expectedTip?: string): BranchOutcome => {
    const observed = run(git, ["rev-parse", "--verify", "--quiet", ref]);
    const local = observed.stdout.trim();
    if (observed.status === 1 && !local && !observed.stderr) return { where: "local", state: "absent" };
    if (observed.status !== 0 || !local) {
      const reason = observed.stderr || (observed.status === 0 ? "missing object ID" : `exit ${observed.status}`);
      return { where: "local", state: "kept", reason: `cannot read ${ref}: ${reason}` };
    }
    if (expectedTip !== undefined && local !== expectedTip) return { where: "local", state: "kept", reason: `its tip changed to ${local.slice(0, 12)}` };
    if (!isAncestor(git, local, submitted)) return { where: "local", state: "kept", reason: `it is at ${local.slice(0, 12)}, with commits ${submitted.slice(0, 12)} does not have` };
    const holder = worktrees(git).find(t => t.branch === branch);
    if (holder) return { where: "local", state: "kept", reason: `checked out in ${holder.path}` };
    const r = run(git, ["update-ref", "-d", ref, local]);
    return r.status === 0 ? { where: "local", state: "deleted" } : { where: "local", state: "kept", reason: r.stderr };
  };
  const out = [localCleanup ? localCleanup(removeLocal) : removeLocal()];
  if (remote === null) return out;
  const listed = run(git, ["ls-remote", "--heads", remote, ref]);
  if (listed.status !== 0) { out.push({ where: "remote", state: "kept", reason: `cannot read ${remote}: ${listed.stderr}` }); return out; }
  const there = /^([0-9a-f]{40,64})\s/.exec(listed.stdout)?.[1];
  if (!there) { out.push({ where: "remote", state: "absent" }); return out; }
  if (!hasCommit(git, there)) run(git, ["fetch", "--quiet", "--no-tags", remote, ref]);
  if (!hasCommit(git, there) || !isAncestor(git, there, submitted)) {
    out.push({ where: "remote", state: "kept", reason: `${remote}/${branch} is at ${there.slice(0, 12)}, with commits ${submitted.slice(0, 12)} does not have` });
    return out;
  }
  // An open pull request based on the branch would close with it.
  const based = bases ?? openPullBases(git, remote);
  if ("unreadable" in based) { out.push({ where: "remote", state: "kept", reason: based.unreadable }); return out; }
  const dependents = based.read.get(branch);
  if (dependents?.length) {
    out.push({ where: "remote", state: "kept", reason: `open pull request ${dependents.map(n => `#${n}`).join(", ")} ${dependents.length === 1 ? "is" : "are"} based on it` });
    return out;
  }
  const r = run(git, ["push", "--porcelain", `--force-with-lease=${ref}:${there}`, remote, `:${ref}`]);
  out.push(r.status === 0 ? { where: "remote", state: "deleted" } : { where: "remote", state: "kept", reason: pushFailure(r) });
  return out;
}
