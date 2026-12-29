import { gitArguments } from "../gate/git-arguments/main.ts";
import { appendFileSync, mkdirSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { join, resolve } from "node:path";
import { assertLandingEnvironment } from "../gate/canonical-environment.ts";
import { rankedScopeArgs } from "../gate/scopes/bound-slice.ts";
import { hostObservations } from "../gate/host-observations.ts";
import { gateEnvironmentError } from "../gate/environment.ts";
import { adoptServiceEnvironment } from "../gate/service-environment.ts";
import { changedPaths, mergeBase, revParse, sharedCheckout } from "./git.ts";
import { LANDING_HOME, Queue, submit, withdrawChange, type Result } from "./queue.ts";
import {landingStatus,reportLandingStatus} from "./status.ts";
import {Pool,POOL_HOME,isPoolTree} from "./pool.ts";
import { ruleSelect } from "./rules.ts";
import { describeSelection } from "./selection.ts";
import { drain, landingBudget, machineConfig } from "./service.ts";
import { registerCommandCloser } from "../differential/command-entry/main.ts";
import { GateResource } from '../gate/gate-resource.ts';
import { rerunIn } from './rerun.ts';
import { foreignArguments, parseCheckArguments } from "./check-arguments.ts";

/** The budget the selection fits: ten minutes on this machine's slots. */
const BUDGET = landingBudget();

const say = (line: string) => console.log(`landing: ${line}`);
const toplevel = (cwd = process.cwd()) => spawnSync("git",gitArguments( ["rev-parse", "--show-toplevel"]), { cwd, encoding: "utf8" }).stdout.trim();
const currentBranch = (tree: string) => spawnSync("git",gitArguments( ["branch", "--show-current"]), { cwd: tree, encoding: "utf8" }).stdout.trim() || null;
const exitFor = (state: Result["state"]) => state === "landed" ? 0 : state === "held" ? 3 : 1;
/**
 * Run `work` in the caller's pool tree under its resource lock, cancelled
 * and drained when the rerun is stopped.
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

/** Run a rerun in a scope bound to its caller, at the agent's CPU rank. */
async function rankRerun(): Promise<number | undefined> {
  let scope: string[] | null;
  try { scope = rankedScopeArgs("agent"); }
  catch (error) { say((error as Error).message); return 2; }
  if (scope === null) return undefined;
  const command = [process.execPath, ...process.execArgv, ...process.argv.slice(1)];
  const execve = process.execve?.bind(process);
  if (execve === undefined) { say(`node ${process.version} cannot become another program (process.execve)`); return 2; }
  const systemdRun = spawnSync("sh", ["-c", "command -v systemd-run"], { encoding: "utf8" }).stdout.trim();
  if (!systemdRun) { say("rerun runs in a scope at an agent's rank, and systemd-run is not on PATH"); return 2; }
  execve(systemdRun, ["systemd-run", ...scope, ...command], process.env);
  return 2;
}

/**
 * `rerun <id> --step <name>`: one step of a refused or held landing, run again
 * in this pool tree at its HEAD, as the landing ran it (rerun.ts). It answers
 * the caller only: nothing is queued, answered or landed.
 */
async function rerun(root: string, id: string, step: string): Promise<number> {
  const tree = toplevel();
  if (!tree || !isPoolTree(tree)) { say(`rerun runs in a task's pool tree; ${tree || process.cwd()} is not one`); return 2; }
  const ranked = await rankRerun();
  if (ranked !== undefined) return ranked;
  return inOwnTree(tree, "rerun", signal => rerunIn(root, tree, id, step, signal));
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
    const after = found?.where === "waiting" && queue.turn(found.entry) === "waits" ? found.entry.after!.id : undefined;
    const waiting = found?.where === "checking" ? `${s.state}: ${s.message ?? ""}` : position ? `waiting, ${position} in the queue${after ? `; it lands after ${after}${queue.result(after)?.state === "held" ? ", which is held" : ""}` : ""}`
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
  // Whatever started this process, main's code decides its variables here.
  try { adoptServiceEnvironment(LANDING_HOME, process.env); }
  catch (error) {
    const reason = error instanceof Error ? error.message : String(error);
    log(`refused to start: ${reason}`);
    new Queue(LANDING_HOME).serviceRefused(reason);
    return 2;
  }
  const drained = await drain(machineConfig(root, ruleSelect(root, join(LANDING_HOME, "costs.json"), BUDGET), log));
  if (drained.state === "busy") { log("another service is draining the queue"); return 0; }
  if(drained.state==='held'){log('service held: a required service watch or observation failed; restart nts-landing-check');return 3;}
  // The code that just landed runs from here on: a fresh process loads it.
  if (drained.state === "restart") return spawnSync(process.execPath, [process.argv[1]!, "serve"], { cwd: root, stdio: "inherit" }).status ?? 1;
  return 0;
}

/** `<commit> --dry-run`: the steps landing it would run and their estimate, from the table alone. Nothing runs. */
function dryRun(root: string, sha: string): number {
  const git = { root }, main = revParse(git, "refs/heads/main");
  const from = mergeBase(git, main, sha), paths = changedPaths(git, from, sha);
  const { selection, tooling } = ruleSelect(root, join(LANDING_HOME, "costs.json"), BUDGET)(from, sha, paths);
  say(`${sha.slice(0, 12)} changes ${paths.length} path(s) since ${from.slice(0, 12)}`);
  console.log(describeSelection(selection, tooling));
  return 0;
}

const USAGE = "usage: check.ts <commit> [--dry-run | --no-wait] [--alone] [--after <commit>] [--branch <name>] [--issue <N>] | rerun <id> --step <name> | status [--json] | withdraw <id|commit> | retry <id> | serve | wake-release --pid <pid> --what <job>";

export async function main(argv: string[]): Promise<number> {
  const parsed = parseCheckArguments(argv), [first, second] = parsed.positionals;
  const flag = (name: string) => parsed.flags.has(name), option = (name: string) => parsed.options.get(name);
  if (parsed.missing.length) { say(`${parsed.missing.join(", ")} needs a value`); return 2; }
  // Before the subcommand acts: a mode or option it does not take is a mistake, never ignored.
  const foreign = foreignArguments(parsed);
  if (foreign.length) { say(`${parsed.subcommand ?? "a commit"} does not take ${foreign.join(", ")}`); console.error(USAGE); return 2; }
  let root: string;
  try { root = sharedCheckout(); } catch (error) { say((error as Error).message); return 2; }
  if (first === "status") return reportLandingStatus(landingStatus(root,LANDING_HOME,hostObservations().wallNow()),flag("--json")?{json:true}:{pool:new Pool(POOL_HOME,{root})});
  if (first === "serve") return serve(root);
  if (first === "wake-release") {
    // The machine's line saw the landing protected with no landing checking (release-wake.ts).
    const wake = new Queue(LANDING_HOME).wakeToRelease({ pid: Number(option("--pid") ?? process.pid), what: option("--what") ?? "a line" }, root);
    if (wake?.state === "failed") { say(wake.message); return 3; }
    return 0;
  }
  if (first === "withdraw" && second) return withdrawChange(new Queue(LANDING_HOME), second, say);
  if (first === "retry" && second) {
    const queue = new Queue(LANDING_HOME), entry = queue.retry(second), service = queue.reconcileService(root);
    say(`${entry.id} queued again, first${service ? `; ${service.message}` : ""}`);
    return 0;
  }
  if (first === "rerun" && second && option("--step")) {
    try { assertLandingEnvironment(); } catch (error) { say((error as Error).message); return 2; }
    return rerun(root, second, option("--step")!);
  }
  if (flag("--here")) { say("--here is gone: queue the change (`check.ts <commit>`), and diagnose a refused one with `check.ts rerun <id> --step <name>`"); return 2; }
  if (!first || parsed.subcommand !== null) { console.error(USAGE); return 2; }
  const issue = option("--issue");
  if (issue !== undefined && !/^[1-9][0-9]{0,8}$/.test(issue)) { say(`--issue takes an issue's number, not ${issue}`); return 2; }
  try { assertLandingEnvironment(); } catch (error) { say((error as Error).message); return 2; }
  const tree = toplevel() || null;
  let sha: string, after: string | undefined;
  try {
    sha = revParse({ root: tree ?? root }, first);
    if (option("--after")) after = revParse({ root: tree ?? root }, option("--after")!);
  } catch (error) { say((error as Error).message); return 2; }
  if (flag("--dry-run")) return dryRun(root, sha);
  // The steps every change with Rust in reach owes need the JVM and the SDK: say so before queueing.
  const missing = gateEnvironmentError(root, ["tests", "tooling"], null);
  if (missing) { say(missing); return 2; }
  const branch = option("--branch") ?? (tree && revParse({ root: tree }, "HEAD") === sha ? currentBranch(tree) : null);
  let submission: ReturnType<typeof submit>;
  try { submission = submit(sha, { branch, tree, by: "agent", note: option("--note"), ...(issue === undefined ? {} : { issue: Number(issue) }), ...(flag("--alone") ? { alone: "its submitter asked" } : {}), after, root }); }
  catch (error) { say((error as Error).message); return 2; }
  const { entry, service } = submission;
  say(`queued ${entry.id}${branch ? ` (task ${branch})` : ""}: \`check.ts status\` shows the queue; \`check.ts withdraw ${entry.id}\` takes it out`);
  if (service?.state === "failed") say(service.message);
  return flag("--no-wait") ? 0 : wait(root, entry.id);
}
