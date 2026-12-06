import {gitArguments} from "../gate/git-arguments/main.ts";
// The landing check (docs/workflow.md, "Landing: the landing check").
//
//   node tooling/landing/check.ts <commit>             queue it, and wait for its answer
//   node tooling/landing/check.ts <commit> --no-wait   queue it and return
//   node tooling/landing/check.ts <commit> --dry-run   its landing steps, deferred steps and estimate,
//                                                      and its owed tree checks run in this pool tree
//                                                      (0 they ran green, 1 one is red, 3 not run or held)
//   node tooling/landing/check.ts <commit> --owed-tests  its landing's tooling tests run in this pool tree
//   node tooling/landing/check.ts rerun <id> --step <name> [--trace-rust-inputs]
//                                                      one step of a refused landing, again, in this tree
//   node tooling/landing/check.ts status [--json]      the service, the queue, recent answers, the pool
//   node tooling/landing/check.ts withdraw <id|commit> it never lands
//   node tooling/landing/check.ts retry <id>           check a held change again, first
//   node tooling/landing/check.ts serve                drain the queue (the service's unit runs this)
//
// A queued change is rebased onto the newest main, checked with the landing
// steps its paths owe, and, green, lands: main fast-forwards and is pushed,
// the task's branch is deleted here and on GitHub, and its pool tree is reset
// to the new main. `--branch <name>` names the task's branch when the tree's
// checked-out branch is not it. Exit status: 0 landed, 1 refused or
// withdrawn, 3 held, 2 a usage or environment error.
import { appendFileSync, mkdirSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { assertLandingEnvironment } from "../gate/canonical-environment.ts";
import { rankedScopeArgs, underRankSlice } from "../gate/scopes/bound-slice.ts";
import { gateEnvironmentError } from "../gate/environment.ts";
import { changedPaths, isAncestor, revParse, sharedCheckout } from "./git.ts";
import { LANDING_HOME, Queue, submit, withdrawChange, type Result } from "./queue.ts";
import {landingStatus,reportLandingStatus} from "./status.ts";
import {Pool,POOL_HOME,registeredRunTrees} from "./pool.ts";
import { ruleSelect } from "./rules.ts";
import { landingInventoryPolicy } from "./inventories.ts";
import { describeSelection } from "./selection.ts";
import { holdSelection, SELECTION_RANK } from "./selection-memory.ts";
import { drain, landingBudget, machineConfig } from "./service.ts";
import { landingLayout } from "./layout.ts";
import {reportRustRecordDecisions} from '../gate/rust-selector-decision.ts';
import { isCommandExit, registerCommandCloser } from '../differential/command-entry/main.ts';
import { GateResource } from '../gate/gate-resource.ts';
import { rerunIn } from './rerun.ts';
import { notRun, reportScopedProofResult, runOwedTests, runScopedProof, runTreeChecks, SCOPED_PROOF_RESULT, selectProof, treeCheckSteps, type ProofMode } from './dry-run.ts';

/** The landing tree's per-target tests record, which estimates a narrowed tests step. */
const TEST_COSTS = join(landingLayout().target, "gate-costs", "tests.json");

/** The budget the selection fits: ten minutes on this machine's slots. */
const BUDGET = landingBudget();

const say = (line: string) => console.log(`landing: ${line}`);
const short = (sha: string) => sha.slice(0, 12);
const option = (argv: string[], name: string) => { const at = argv.indexOf(name); return at >= 0 ? argv[at + 1] : undefined; };
const toplevel = (cwd = process.cwd()) => spawnSync("git",gitArguments( ["rev-parse", "--show-toplevel"]), { cwd, encoding: "utf8" }).stdout.trim();
const currentBranch = (tree: string) => spawnSync("git",gitArguments( ["branch", "--show-current"]), { cwd: tree, encoding: "utf8" }).stdout.trim() || null;
const exitFor = (state: Result["state"]) => state === "landed" ? 0 : state === "held" ? 3 : 1;
const SELECTION_CALLER = { "--dry-run": "dry-run", "--owed-tests": "owed-tests" } as const satisfies Record<ProofMode, string>;

/** The submitted range, or the commit's own change if it is on main. */
function rangeOf(root: string, sha: string): { base: string; note: string } {
  const main = revParse({ root }, "refs/heads/main");
  if (isAncestor({ root }, sha, main)) return { base: revParse({ root }, `${sha}^`), note: `${short(sha)}, on main already (its own change)` };
  const base = spawnSync("git",gitArguments( ["merge-base", main, sha]), { cwd: root, encoding: "utf8" }).stdout.trim();
  return { base, note: base === main ? `${short(sha)} on main ${short(main)}` : `${short(sha)} from merge base ${short(base)} (estimate before replay onto main ${short(main)})` };
}

async function prove(root: string, sha: string, argv: string[], mode: ProofMode): Promise<number> {
  const { base, note } = rangeOf(root, sha);
  const paths = changedPaths({ root }, base, sha);
  const ranked = await rankAgentWork(mode);
  if (ranked !== undefined) return ranked;
  const planning = mode === "--dry-run";
  if (!planning) say(`selecting owed tooling tests for ${short(sha)} at agent rank`);
  const costs = option(argv, "--costs") ? resolve(option(argv, "--costs")!) : join(LANDING_HOME, "costs.json");
  // A planning command is heavy work too: it waits its turn at an agent's
  // rank, says what it waits for as the wait starts, and yields to a landing.
  const tree = toplevel();
  const selected = await selectProof(mode,
    () => holdSelection(SELECTION_CALLER[mode], sha, join(tree || root, "target"), { report: say }),
    () => ruleSelect(root, costs, BUDGET, TEST_COSTS)(base, sha, paths));
  if (typeof selected === "number") return selected;
  // The step list, once it is known which of them run now: a refused tree marks none.
  const plan = (runs: ReadonlySet<string>) => {
    reportRustRecordDecisions(selected.rustRecords,say);
    say(`${note}: ${paths.length} path(s); ${selected.kind === "rust" ? "recompiles Rust" : "recompiles no Rust"}`);
    console.log(describeSelection(selected.selection, runs));
    if (selected.rust) say(`tests: ${selected.rust.length} Rust test target(s): ${selected.rust.join(" ")}`);
    if (paths.some(p => p.startsWith("tooling/landing/") || p === "tooling/gate/owed.mjs" || p === "tooling/gate/step-table.mjs")) {
      console.log("note: this change edits the landing check itself; main's landing check checks it, and its own table applies once it lands");
    }
    if (selected.selection.landing.some(row => row.step === "tooling")) {
      say(`run the owed tooling tests with node tooling/landing/check.ts ${sha} --owed-tests`);
    }
    say("the landing runs these again on the change rebased onto the newest main");
  };
  const refused = (reason: string) => {
    if (planning) plan(new Set());
    return notRun(reason, mode);
  };
  if (!tree || !registeredRunTrees(POOL_HOME, [{ path: tree }]).length) return refused(`they run in a task's pool tree; ${tree || process.cwd()} is not one`);
  if (!planning) return inOwnTree(tree, "owed tests", signal => runOwedTests(root, tree, sha, selected, signal, { acceptedBase: base }), refused);
  return inOwnTree(tree, "dry run", signal => runTreeChecks(root, tree, sha, treeCheckSteps(selected.selection), selected.selection.estimate.seconds, signal,
    { plan, acceptedBase: base, inventoryPolicy: landingInventoryPolicy({ root }, base) }), refused);
}

/**
 * Run `work` in the caller's pool tree under its resource lock, cancelled
 * and drained when the command is stopped: a rerun, or a dry run's tree checks.
 * `refused` answers a lock another run holds or a failure of `work` itself;
 * by default it says so and exits 3 and 2, as a rerun does.
 */
async function inOwnTree(tree: string, what: string, work: (signal: AbortSignal) => Promise<number>,
  refused: (reason: string, status: 2 | 3) => number = (reason, status) => { say(reason); return status; }): Promise<number> {
  const resource = GateResource.tryAcquire(`${tree}.lock`);
  if (!resource) return refused(`${what} cannot acquire the tree resource lock for ${tree}`, 3);
  const abort = new AbortController();
  let finished!: () => void;
  const closed = new Promise<void>(resolve => { finished = resolve; });
  const unregister = registerCommandCloser(what, { cancel: reason => abort.abort(reason), close: () => closed });
  try {
    return await work(abort.signal);
  } catch (error) {
    return refused(`${what}: ${(error as Error).message}`, 2);
  } finally {
    try { resource.close(); } finally { finished(); unregister(); }
  }
}

/**
 * Run this rerun or worker proof among every rank's work at an
 * agent's CPU rank (gate/ranks.ts): from an agent's shell or unit outside
 * `nts.slice`, run this same command in a scope there, bound to that unit
 * (scopes/bound-slice.ts's `rankedScopeArgs`). Its selection, build and
 * runner then share a contended machine at the weight a landing outranks,
 * not as one more equal in the user manager's `app.slice`. Returns only when
 * it already runs there, or with the status of a refusal.
 */
async function rankAgentWork(mode: "rerun" | ProofMode): Promise<number | undefined> {
  let scope: string[] | null;
  try { scope = rankedScopeArgs(mode === "rerun" ? "agent" : SELECTION_RANK[SELECTION_CALLER[mode]]); }
  catch (error) {
    const reason = (error as Error).message;
    if (mode !== "rerun") return notRun(reason, mode);
    say(reason);
    return 2;
  }
  if (scope === null) return undefined;
  const command = [process.execPath, ...process.execArgv, ...process.argv.slice(1)];
  if (mode !== "rerun") return runScopedProof(mode, [...scope.slice(1), ...command, SCOPED_PROOF_RESULT]);
  const execve = process.execve?.bind(process);
  if (execve === undefined) { say(`node ${process.version} cannot become another program (process.execve)`); return 2; }
  const systemdRun = spawnSync("sh", ["-c", "command -v systemd-run"], { encoding: "utf8" }).stdout.trim();
  if (!systemdRun) { say(`${mode} runs in a scope at an agent's rank, and systemd-run is not on PATH`); return 2; }
  execve(systemdRun, ["systemd-run", ...scope, ...command], process.env);
  return 2;
}

/**
 * `rerun <id> --step <name>`: one step of a refused or held landing, run again
 * in this pool tree at its HEAD, as the landing ran it (rerun.ts). It answers
 * the caller only: nothing is queued, answered or landed.
 */
async function rerun(root: string, id: string, step: string, traceRustInputs: boolean): Promise<number> {
  const tree = toplevel();
  if (!tree || !registeredRunTrees(POOL_HOME, [{ path: tree }]).length) { say(`rerun runs in a task's pool tree; ${tree || process.cwd()} is not one`); return 2; }
  const ranked = await rankAgentWork("rerun");
  if (ranked !== undefined) return ranked;
  return inOwnTree(tree, "rerun", signal => rerunIn(root, tree, id, step, traceRustInputs, signal));
}

async function wait(root: string, id: string): Promise<number> {
  const queue = new Queue(LANDING_HOME);
  let said = "";
  for (;;) {
    const result = queue.result(id);
    if (result&&!(result.state==='held'&&result.diskHold)) {
      say(`${result.state.toUpperCase()}: ${result.message}`);
      if (result.deferred?.length) say(`after landing, the full check runs: ${result.deferred.join(" ")}`);
      for (const line of [...result.pending ?? [], ...result.refresh ?? []]) say(line);
      return exitFor(result.state);
    }
    const found = queue.find(id);
    const position = found?.where === "waiting" ? queue.waiting().findIndex(e => e.id === id) + 1 : 0;
    const s = queue.status();
    const service = found && (found.where !== "held" || result?.diskHold) ? queue.reconcileService(root) : null;
    const waiting = found?.where === "checking" ? `${s.state}: ${s.message ?? ""}` : position ? `waiting, ${position} in the queue`
      :result?.diskHold?`held on disk: ${result.message}; automatically queued when capacity returns`:"waiting for the service";
    const now = service?.state === "failed" ? `${waiting}; ${service.message}` : waiting;
    if (now !== said) { say(now); said = now; }
    await new Promise(done => setTimeout(done, 2000));
  }
}

async function serve(root: string): Promise<number> {
  if (resolve(process.cwd()) !== resolve(root)) { say(`the service runs from the shared checkout ${root}, so it runs main's code`); return 2; }
  const logDir = join(LANDING_HOME, "runs");
  mkdirSync(logDir, { recursive: true });
  const log = (line: string) => {
    const stamped = `${new Date().toISOString()} ${line}`;
    console.log(stamped);
    try { appendFileSync(join(logDir, `service-${stamped.slice(0, 10)}.log`), `${stamped}\n`); } catch { /* the journal has it */ }
  };
  const drained = await drain(machineConfig(root, ruleSelect(root, join(LANDING_HOME, "costs.json"), BUDGET, TEST_COSTS), log));
  if (drained.state === "busy") { log("another service is draining the queue"); return 0; }
  if(drained.state==='held'){log('service held: a required service watch or observation failed; restart nts-landing-check');return 3;}
  // The code that just landed runs from here on: a fresh process loads it.
  if (drained.state === "restart") return spawnSync(process.execPath, [process.argv[1]!, "serve"], { cwd: root, stdio: "inherit" }).status ?? 1;
  return 0;
}

async function main(argv: string[]): Promise<number> {
  const [first, second] = argv.filter((arg, i) => !arg.startsWith("--") && !["--branch", "--note", "--costs", "--step"].includes(argv[i - 1] ?? ""));
  const owedTests = argv.includes("--owed-tests");
  if (owedTests && (!first || second || ["status", "serve", "withdraw", "retry", "rerun"].includes(first)
    || argv.includes("--dry-run") || argv.includes("--no-wait"))) {
    say("usage: check.ts <commit> --owed-tests");
    return 2;
  }
  if(argv.includes('--trace-rust-inputs')&&first!=='rerun'){
    say('--trace-rust-inputs is an observation of rerun, never a queued verdict policy');return 2;
  }
  let root: string;
  try { root = sharedCheckout(); } catch (error) { say((error as Error).message); return 2; }
  if (first === "status") return reportLandingStatus(landingStatus(root,LANDING_HOME,Date.now()),argv.includes("--json")?{json:true}:{pool:new Pool(POOL_HOME,{root})});
  if (first === "serve") return serve(root);
  if (first === "withdraw" && second) return withdrawChange(new Queue(LANDING_HOME), second, say);
  if (first === "retry" && second) {
    const queue = new Queue(LANDING_HOME), entry = queue.retry(second), service = queue.reconcileService(root);
    say(`${entry.id} queued again, first${service ? `; ${service.message}` : ""}`);
    return 0;
  }
  if (first === "rerun" && second && option(argv, "--step")) {
    try { assertLandingEnvironment(); } catch (error) { say((error as Error).message); return 2; }
    return rerun(root, second, option(argv, "--step")!, argv.includes("--trace-rust-inputs"));
  }
  if (argv.includes("--here")) { say("--here is gone: queue the change (`check.ts <commit>`), and diagnose a refused one with `check.ts rerun <id> --step <name>`"); return 2; }
  if (!first || ["withdraw", "retry", "rerun"].includes(first)) { console.error("usage: check.ts <commit> [--dry-run | --owed-tests | --no-wait] [--branch <name>] | rerun <id> --step <name> [--trace-rust-inputs] | status [--json] | withdraw <id|commit> | retry <id> | serve"); return 2; }
  const planning = argv.includes('--dry-run');
  try { if (!planning) assertLandingEnvironment(); } catch (error) { say((error as Error).message); return 2; }
  const tree = toplevel() || null;
  let sha: string;
  try {
    sha = revParse({ root: tree ?? root }, first);
  } catch (error) { say((error as Error).message); return 2; }
  if (planning || owedTests) {
    const mode = planning ? "--dry-run" : "--owed-tests";
    try { return await prove(root, sha, argv, mode); }
    catch (error) {
      if (isCommandExit(error)) throw error;
      return notRun(`proof of ${short(sha)} could not run: ${error instanceof Error ? error.message : String(error)}`, mode);
    }
  }
  // The steps every change with Rust in reach owes need the JVM and the SDK: say so before queueing.
  const missing = gateEnvironmentError(root, ["tests", "tooling"], null);
  if (missing) { say(missing); return 2; }
  const branch = option(argv, "--branch") ?? (tree && revParse({ root: tree }, "HEAD") === sha ? currentBranch(tree) : null);
  const { entry, service } = submit(sha, { branch, tree, by: "agent", note: option(argv, "--note"), root });
  say(`queued ${entry.id}${branch ? ` (task ${branch})` : ""}: \`check.ts status\` shows the queue; \`check.ts withdraw ${entry.id}\` takes it out`);
  if (service?.state === "failed") say(service.message);
  return argv.includes("--no-wait") ? 0 : wait(root, entry.id);
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const args = process.argv.slice(2), scoped = args.at(-1) === SCOPED_PROOF_RESULT;
  if (scoped) args.pop();
  if (scoped && (!underRankSlice() || !args.some(arg => arg === "--dry-run" || arg === "--owed-tests"))) {
    say("the scope result pipe belongs to a ranked worker proof");
    process.exitCode = 2;
  } else {
    const status = await main(args);
    if (scoped) reportScopedProofResult(status);
    process.exitCode = status;
  }
}
