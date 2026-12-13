// The entry can be invoked from an old pool tree. Only accepted main supplies
// admission, selection and the runner. Gate steps run from the replayed candidate.
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmdirSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join, relative, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { rebuildIndexArguments } from "../gate/worktree-index.ts";
import { reportAbsent } from "../gate/candidate-workspace.ts";
import type { ProofMode } from "./dry-run.ts";
import { runWorkerProof } from "./worker-proof-archive.ts";
import { parseCheckArguments } from "./check-arguments.ts";

const say = (line: string) => console.log(`landing: ${line}`);
const short = (sha: string) => sha.slice(0, 12);
const option = (args: string[], name: string) => parseCheckArguments(args).options.get(name);
const proofCaller = { "--dry-run": "dry-run", "--owed-tests": "owed-tests" } as const;
const notRun = (mode: ProofMode, reason: string) => {
  say(`${mode === "--dry-run" ? "tree checks" : "owed tooling tests"} NOT RUN: ${reason}`);
  return 3;
};

function observeGit(cwd: string, args: string[]): string {
  try { return gitOutput(cwd, args); }
  catch (error) { throw Error(`git ${args.join(" ")}: ${String(error)}`); }
}

function gitOutput(cwd: string, args: string[]): string {
  return execFileSync("git", gitArguments(args), { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
}

const sourceRoot = fileURLToPath(new URL("../..", import.meta.url));
async function acceptedModules(root: string) {
  const load = <T>(source: URL): Promise<T> => import(pathToFileURL(join(root, relative(sourceRoot, fileURLToPath(source)))).href) as Promise<T>;
  const [git, proof, rules, selectionMemory, selection, inventories, service, runner, layout, pool, command,
    canonical, resources, scopes, rust, runLock, selector, linker, dependencies, branches] = await Promise.all([
    load<typeof import("./git.ts")>(new URL("./git.ts", import.meta.url)),
    load<typeof import("./dry-run.ts")>(new URL("./dry-run.ts", import.meta.url)),
    load<typeof import("./rules.ts")>(new URL("./rules.ts", import.meta.url)),
    load<typeof import("./selection-memory.ts")>(new URL("./selection-memory.ts", import.meta.url)),
    load<typeof import("./selection.ts")>(new URL("./selection.ts", import.meta.url)),
    load<typeof import("./inventories.ts")>(new URL("./inventories.ts", import.meta.url)),
    load<typeof import("./service.ts")>(new URL("./service.ts", import.meta.url)),
    load<typeof import("./run.ts")>(new URL("./run.ts", import.meta.url)),
    load<typeof import("./layout.ts")>(new URL("./layout.ts", import.meta.url)),
    load<typeof import("./pool.ts")>(new URL("./pool.ts", import.meta.url)),
    load<typeof import("../differential/command-entry/main.ts")>(new URL("../differential/command-entry/main.ts", import.meta.url)),
    load<typeof import("../gate/canonical-environment.ts")>(new URL("../gate/canonical-environment.ts", import.meta.url)),
    load<typeof import("../gate/gate-resource.ts")>(new URL("../gate/gate-resource.ts", import.meta.url)),
    load<typeof import("../gate/scopes/bound-slice.ts")>(new URL("../gate/scopes/bound-slice.ts", import.meta.url)),
    load<typeof import("../gate/rust-selector-decision.ts")>(new URL("../gate/rust-selector-decision.ts", import.meta.url)),
    load<typeof import("../gate/tree-run-lock.ts")>(new URL("../gate/tree-run-lock.ts", import.meta.url)),
    load<typeof import("../gate/owed-range.ts")>(new URL("../gate/owed-range.ts", import.meta.url)),
    load<typeof import("../inputs/linker.ts")>(new URL("../inputs/linker.ts", import.meta.url)),
    load<typeof import("../inputs/dependency-inputs.ts")>(new URL("../inputs/dependency-inputs.ts", import.meta.url)),
    load<typeof import("../tasks/branch.ts")>(new URL("../tasks/branch.ts", import.meta.url)),
  ]);
  return { git, proof, rules, selectionMemory, selection, inventories, service, runner, layout, pool, command,
    canonical, resources, scopes, rust, runLock, selector, linker, dependencies, branches };
}

type Accepted = Awaited<ReturnType<typeof acceptedModules>>;
type ProofRepository = { root: string; common: string; main: string };
type Submission = ProofRepository & { tree: string; sha: string; mode: ProofMode; args: string[] };

export async function startWorkerProof(entry: string, args: string[], { root, common, main }: ProofRepository): Promise<void> {
  const parsed = parseCheckArguments(args), [first, second] = parsed.positionals, flag = (name: string) => parsed.flags.has(name);
  const mode = flag("--owed-tests") ? "--owed-tests" : "--dry-run";
  if (!first || second || parsed.subcommand !== null || parsed.missing.length ||
    (mode === "--owed-tests" && (flag("--dry-run") || flag("--no-wait")))) {
    say(`usage: check.ts <commit> ${mode}`);
    process.exitCode = 2;
    return;
  }
  if (flag("--trace-rust-inputs")) {
    say("--trace-rust-inputs is an observation of rerun, never a queued verdict policy");
    process.exitCode = 2;
    return;
  }
  if (flag("--here")) {
    say("--here is gone: queue the change (`check.ts <commit>`), and diagnose a refused one with `check.ts rerun <id> --step <name>`");
    process.exitCode = 2;
    return;
  }
  let submission: Submission, accepted: Accepted;
  let named = first;
  try {
    const tree = observeGit(process.cwd(), ["rev-parse", "--show-toplevel"]);
    let sha: string;
    try { sha = observeGit(tree, ["rev-parse", "--verify", "--end-of-options", `${first}^{commit}`]); }
    catch (error) { say((error as Error).message); process.exitCode = 2; return; }
    named = sha;
    // Retain a diagnostic for a proof of main itself with no predecessor.
    if (sha === main) observeGit(root, ["rev-parse", "--verify", "--end-of-options", `${sha}^^{commit}`]);
    submission = { root, common, tree, sha, main, mode, args };
    accepted = await acceptedModules(root);
  } catch (error) {
    process.exitCode = notRun(mode, `proof of ${short(named)} could not run: ${(error as Error).message}`);
    return;
  }
  const { command, proof, scopes } = accepted;
  command.runAsCommand(entry, async () => {
    const scoped = parsed.flags.has(proof.SCOPED_PROOF_RESULT);
    if (scoped && !scopes.underRankSlice()) { say("the scope result pipe belongs to a ranked worker proof"); return 2; }
    let status: number;
    try { status = await prove(submission, accepted); }
    catch (error) {
      if (command.isCommandExit(error)) throw error;
      status = notRun(mode, `proof of ${short(submission.sha)} could not run: ${(error as Error).message}`);
    }
    if (scoped) proof.reportScopedProofResult(status);
    return status;
  });
}

async function prove({ root, common, tree, sha, main, mode, args }: Submission, accepted: Accepted): Promise<number> {
  const { git, proof, rules, selectionMemory, selection, inventories, service, runner, layout, pool, command,
    canonical, resources, scopes, rust, runLock, selector, linker, dependencies, branches } = accepted;
  if (mode === "--owed-tests") {
    try { canonical.assertLandingEnvironment(); }
    catch (error) { say((error as Error).message); return 2; }
  }
  const caller = proofCaller[mode];
  let scope: string[] | null;
  try { scope = scopes.rankedScopeArgs(selectionMemory.SELECTION_RANK[caller]); }
  catch (error) { return notRun(mode, (error as Error).message); }
  if (scope !== null) {
    // The marker goes right after the entry, ahead of the caller's arguments:
    // after a `--` separator it would be one more commit.
    const [script, ...given] = process.argv.slice(1);
    return proof.runScopedProof(mode, [...scope.slice(1), process.execPath, ...process.execArgv, script!, proof.SCOPED_PROOF_RESULT, ...given]);
  }
  const repo = { root };
  const mainChange = () => {
    let current: string;
    try { current = git.revParse(repo, "refs/heads/main"); }
    catch (error) {
      return { observed: null, reason: `cannot verify main is still ${short(main)}: ${(error as Error).message}` };
    }
    if (current !== main) {
      return { observed: current, reason: `main moved from ${short(main)} to ${short(current)} during the proof; run the proof again` };
    }
    return undefined;
  };
  const requireSameMain = () => {
    const change = mainChange();
    if (change) throw new selector.SelectionInfrastructureError(change.reason);
  };
  requireSameMain();
  const onMain = sha === main;
  const branch = option(args, "--branch") ?? gitOutput(tree, ["branch", "--show-current"]);
  const base = onMain ? git.revParse(repo, `${sha}^`) : main;
  let tip = sha;
  if (!onMain) {
    const landed = git.landingReplay(repo, main, sha, branch || null, say);
    requireSameMain();
    if (landed.state === "refused" || landed.state === "withdrawn") { say(landed.message); return 1; }
    if (landed.state !== "check") return notRun(mode, `${landed.message}; the landing has no candidate to check`);
    tip = landed.tip;
  }
  // Landing may add an issue trailer even when the submitted tree is exact.
  const direct = git.treeOf(repo, sha) === git.treeOf(repo, tip);
  const replayed = !onMain && (!direct || !git.isAncestor(repo, main, sha));
  const note = replayed ? `replay of ${short(sha)} onto main ${short(main)} as ${short(tip)}`
    : onMain ? `${short(sha)}, on main already (its own change)` : `${short(sha)} on current base ${short(main)}`;
  const paths = git.changedPaths(repo, base, tip);
  if (!pool.registeredRunTrees(pool.POOL_HOME, [{ path: tree }]).length) return notRun(mode, `they run in a task's pool tree; ${tree} is not one`);
  const resource = resources.GateResource.tryAcquire(`${tree}.lock`);
  if (!resource) return notRun(mode, `cannot acquire the tree resource lock for ${tree}`);
  const abort = new AbortController();
  let finish!: () => void;
  const finished = new Promise<void>(resolve => { finish = resolve; });
  const unregister = command.registerCommandCloser("worker proof tree", { cancel: reason => abort.abort(reason), close: () => finished });
  const target = join(tree, "target");
  try {
    const costs = option(args, "--costs");
    const selected = await proof.selectProof(mode,
      () => selectionMemory.holdSelection(caller, tip, target, { signal: abort.signal, report: say }),
      () => {
        requireSameMain();
        try {
          return rules.ruleSelect(root, costs ? resolve(costs) : join(layout.LANDING_HOME, "costs.json"), service.landingBudget(),
            join(layout.landingLayout().target, "gate-costs", "tests.json"))(base, tip, paths);
        } finally { requireSameMain(); }
      });
    if (selected === 3) return selected;
    requireSameMain();
    if (typeof selected === "number") return selected;
    const planning = mode === "--dry-run";
    const plan = (runs: ReadonlySet<string>) => {
      rust.reportRustRecordDecisions(selected.rustRecords, say);
      reportAbsent(selected.absent, say);
      say(`${note}: ${paths.length} path(s); ${selected.kind === "rust" ? "recompiles Rust" : "recompiles no Rust"}`);
      console.log(selection.describeSelection(selected.selection, runs));
      if (selected.rust) say(`tests: ${selected.rust.length} Rust test target(s): ${selected.rust.join(" ")}`);
      if (paths.some(p => p.startsWith("tooling/landing/") || p === "tooling/gate/owed.mjs" || p === "tooling/gate/step-table.mjs")) {
        console.log("note: this change edits the landing check itself; main's landing check checks it, and its own table applies once it lands");
      }
      if (selected.selection.landing.some(row => row.step === "tooling")) {
        const launcher = replayed ? `'${join(root, "tooling/landing/check.ts").replaceAll("'", "'\\''")}'` : "tooling/landing/check.ts";
        say(`run the owed tooling tests with node ${launcher} ${sha} --owed-tests`);
      }
    };
    const steps = proof.treeCheckSteps(selected.selection);
    const runIn = (candidate: string, commit: string) => {
      requireSameMain();
      // Both views use the pool's one compiler target, including replayed tooling tests.
      const options = { acceptedBase: base, runSteps: (options: import("./run.ts").RunOptions) => {
        requireSameMain();
        return runWorkerProof({ ...options, target }, runner.runLanding, main, mainChange);
      } };
      if (!planning) {
        say(`selected owed tooling tests for ${note} at agent rank`);
        return proof.runOwedTests(root, candidate, commit, selected, abort.signal, options);
      }
      return proof.runTreeChecks(root, candidate, commit, steps, selected.selection.estimate.seconds, abort.signal,
        { ...options, plan, inventoryPolicy: inventories.landingInventoryPolicy(repo, base) });
    };
    if (direct || (planning && !steps.length)) return await runIn(tree, sha);
    const refuse = (reason: string) => { if (planning) plan(new Set()); return notRun(mode, reason); };
    const dirty = gitOutput(tree, ["status", "--porcelain", "--untracked-files=normal"]);
    if (dirty) return refuse(`the proof checks a commit, and this tree has uncommitted changes:\n${dirty}`);
    const head = git.revParse({ root: tree }, "HEAD");
    if (head !== sha) return refuse(`the proof checks this tree at its HEAD, and HEAD ${short(head)} is not ${short(sha)}`);
    const lock = runLock.treeRunLockPath(tree), owner = runLock.liveTreeRunLock(lock);
    if (owner) return refuse(`the gate runner (pid ${owner.pid}, logs ${owner.run}) owns ${lock}`);
    const issue = branches.issueOfBranch(branch);
    if (issue === null) return refuse("a replay needs the task's numbered branch (or --branch) for its scratch directory");
    const scratch = join(homedir(), ".cache", "nts-scratch", String(issue), "dry-run", short(sha));
    abort.signal.throwIfAborted();
    mkdirSync(scratch, { recursive: true });
    const candidate = mkdtempSync(join(scratch, "candidate-"));
    let receipts: string[] = [];
    try {
      const privateGit = join(candidate, ".git");
      mkdirSync(privateGit);
      // Keep HEAD and the index private without registering a worktree. The
      // fresh replay object is protected by Git's ordinary prune grace period.
      writeFileSync(join(privateGit, "HEAD"), `${tip}\n`);
      writeFileSync(join(privateGit, "commondir"), `${common}\n`);
      gitOutput(candidate, rebuildIndexArguments(tip));
      if (gitOutput(candidate, ["ls-files", "--", "pnpm-lock.yaml"])) {
        receipts = [dependencies.installationIdentityPath(root, candidate), dependencies.installationCatalogPath(root, candidate)];
      }
      linker.linkTree(candidate, "gate", root);
      return await runIn(candidate, tip);
    } finally {
      try { for (const receipt of receipts) rmSync(receipt, { force: true }); }
      finally {
        rmSync(candidate, { recursive: true, force: true });
        // A concurrent proof can still own another candidate in this directory.
        try { rmdirSync(scratch); } catch (error) { if ((error as NodeJS.ErrnoException).code !== "ENOTEMPTY") throw error; }
      }
    }
  } finally {
    try { resource.close(); } finally { finish(); unregister(); }
  }
}
