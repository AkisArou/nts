// The check command's own behaviour: status, withdraw, retry, rerun, the dry
// run's tree checks, and the refusals it makes before doing anything.
//
//   node --test tooling/landing/check.test.ts
//
// Each command runs in a child with its own HOME (so the landing home and the
// pool are the test's) and only the variables a command needs. The test holds
// the service's lock or supplies its own user manager when submitting.
import { test, type TestContext } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, readdirSync, readlinkSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { acquire } from "./lock.ts";
import { Queue } from "./queue.ts";
import { scratchRepo } from "./scratch-repo.ts";
import {landingStatus,reportLandingStatus} from './status.ts';
import {describePool,Pool,PoolRetry,type PoolOptions} from './pool.ts';
import {TreeOwnershipUnavailable} from './tree-users.ts';
import {hostObservations} from '../gate/host-observations.ts';
import {ownMemory} from '../gate/test-memory.ts';
import { SelectionInfrastructureError } from '../gate/owed-range.ts';
import { COST_HISTORY_NAME } from '../gate/step-scheduling.ts';
import { fixture } from './run-fixture.ts';
import { runLanding, type RunOptions } from './run.ts';
import { recordedHost, rerunIn } from './rerun.ts';
import { gitArguments } from '../gate/git-arguments/main.ts';
import { oracleWorkspaceEnvironment } from '../differential/oracle-workspace-fixture.ts';
import { FIXTURE_DEPENDENCY_CACHE } from '../gate/cache-capabilities.ts';
import { copyModuleClosure } from '../gate/module-closure-fixture.ts';
import { directoryMembership, fileInput } from '../gate/reader-inputs/main.ts';
import { STEPS } from '../gate/step-table.mjs';
import { REVIEWED_TEST_TIMING } from '../gate/test-timing-reviewed.ts';
import { HOST_READ_OWNERS, KERNEL_WIRING_TESTS } from '../gate/test-host-owners.ts';
import { runOwedTests, runTreeChecks, selectProof, treeCheckSteps } from './dry-run.ts';
import { holdSelection } from './selection-memory.ts';
import { landingSelection, machineBudget, type StepRow } from './selection.ts';
import { ruleSelect } from './rules.ts';
import { fileLockDeadline, lockFileSync } from "../differential/file-lock.ts";
import { spawnTest, waitFor } from "../gate/test-wait.ts";
import { pruneRawCosts } from "../full-check/cost-retention.ts";

const CHECK = fileURLToPath(new URL("./check.ts", import.meta.url));

function cli(t: TestContext) {
  const s = scratchRepo(t, "landing-cli");
  const home = join(s.dir, "home"), landing = join(home, ".cache/nts-landing");
  mkdirSync(landing, { recursive: true });
  const env = { PATH: process.env.PATH!, HOME: home, GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_NOSYSTEM: "1",
    GIT_AUTHOR_NAME: "a", GIT_AUTHOR_EMAIL: "a@a", GIT_COMMITTER_NAME: "a", GIT_COMMITTER_EMAIL: "a@a" };
  const run = (args: string[], cwd = s.root, extra: Record<string, string> = {}, entry = CHECK) => {
    const r = spawnSync(process.execPath, [entry, ...args], { cwd, env: { ...env, ...extra }, encoding: "utf8" });
    return { status: r.status, out: `${r.stdout}${r.stderr}` };
  };
  return { s, home, landing, env, queue: new Queue(landing), run };
}

function cliWithManager(t: TestContext, failFirst: boolean) {
  const c = cli(t), bin = join(c.s.dir, "manager");
  mkdirSync(bin);
  mkdirSync(join(c.s.root, "tooling/gate"), { recursive: true });
  writeFileSync(join(c.s.root, "tooling/gate/run.mjs"), 'process.stdout.write(JSON.stringify({tests:[],tooling:[]}));\n');
  const launches = join(bin, "launches"), barrier = join(bin, "continue");
  const active = join(bin, "active");
  writeFileSync(launches, "");
  writeFileSync(active, "inactive\n");
  writeFileSync(join(bin, "systemctl"), '#!/bin/sh\ncat "$(dirname "$0")/active"\n', { mode: 0o755 });
  writeFileSync(join(bin, "systemd-run"), `#!/bin/sh
[ "$1" != "--version" ] || exit 0
[ "$1" = "--user" ] && [ "$2" = "--unit=nts-landing-check" ] || exit 2
cd "$(dirname "$0")" || exit 2
printf 'start\\n' >> launches
case "$(wc -l < launches)" in
  1) ${failFirst ? "printf 'Failed to start transient service unit: Connection reset by peer\\n' >&2; exit 1" : "printf 'activating\\n' > active"} ;;
  2) flock continue sh -c 'printf "activating\\n" > active' ;;
  *) exit 2 ;;
esac
`, { mode: 0o755 });
  const env = { ...c.env, PATH: `${bin}:${c.env.PATH}` };
  const attempts = () => readFileSync(launches, "utf8").trim().split("\n").filter(Boolean).length;
  const observeFullCheck = (now?: string) => {
    const adapter = new URL("../full-check/queue.ts", import.meta.url).href;
    const queue = new URL("./queue.ts", import.meta.url).href;
    const script = `import {landingQueue} from ${JSON.stringify(adapter)};
import {liveQueueEffects} from ${JSON.stringify(queue)};
if (process.argv[1]) liveQueueEffects.now = () => process.argv[1];
console.log(landingQueue({root:process.cwd()}).busy());`;
    const result = spawnTest(process.execPath, ["--input-type=module", "-e", script, ...(now ? [now] : [])], { cwd: c.s.root, env, encoding: "utf8" });
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stdout, /landing .* is queued/);
  };
  return { c, barrier, env, attempts, observeFullCheck };
}

for (const failFirst of [true, false]) test(`a no-wait submit exits before the full check polls (${failFirst ? "failed" : "healthy"} first start)`, t => {
  const { c, env, attempts, observeFullCheck } = cliWithManager(t, failFirst);
  const submitted = c.run(["HEAD", "--no-wait"], c.s.root, env);
  assert.equal(submitted.status, 0, submitted.out);
  const [entry] = c.queue.waiting();
  assert.ok(entry);
  assert.match(submitted.out, new RegExp(`queued ${entry.id}`));
  assert.equal(attempts(), 1);
  const listed = JSON.parse(c.run(["status", "--json"]).out);
  assert.equal(listed.waiting[0].id, entry.id);

  observeFullCheck(new Date(Date.parse(listed.at) + 60_000).toISOString());
  assert.equal(attempts(), failFirst ? 2 : 1, "the full check wakes the idle queue after the CLI has exited");
  if (failFirst) {
    assert.match(submitted.out, /could not start nts-landing-check: .*Connection reset by peer/);
    assert.match(listed.startFailure?.message ?? "", /Connection reset by peer/);
  } else {
    assert.doesNotMatch(submitted.out, /could not start/);
    assert.equal(listed.startFailure, undefined);
  }
  assert.equal(JSON.parse(c.run(["status", "--json"]).out).startFailure, undefined);
  assert.equal(c.queue.take()?.id, entry.id);
  c.queue.answer(entry, { state: "landed", message: "LANDED" });
  assert.equal(c.queue.result(entry.id)?.state, "landed");
});

test("the CLI names a failed start and its waiter and the full check start the same entry once", async t => {
  const { c, barrier, env, attempts, observeFullCheck } = cliWithManager(t, true);
  const launch = lockFileSync(barrier, "fixture service startup", fileLockDeadline())!;
  const child = spawn(process.execPath, [CHECK, "HEAD"], { cwd: c.s.root, env, stdio: ["ignore", "pipe", "pipe"] });
  let output = "", closed: number | null | undefined;
  child.stdout.setEncoding("utf8").on("data", data => { output += data; });
  child.stderr.setEncoding("utf8").on("data", data => { output += data; });
  const done = new Promise<number | null>((resolve, reject) => {
    child.once("error", reject);
    child.once("close", code => { closed = code; resolve(code); });
  });
  const stopped = () => closed === undefined ? undefined : `check.ts exited ${closed}: ${output}`;
  try {
    await waitFor("the CLI to report the failed start", () => output.includes("Connection reset by peer"), { stopped });
    const [entry] = c.queue.waiting();
    assert.ok(entry);
    assert.match(c.run(["status"]).out, /could not start nts-landing-check: .*Connection reset by peer/);
    const failed = JSON.parse(c.run(["status", "--json"]).out);
    assert.match(failed.startFailure.message, /Connection reset by peer/);
    assert.equal(failed.waiting[0].id, entry.id);
    const fullStatus = fileURLToPath(new URL("../full-check/service.ts", import.meta.url));
    const full = spawnTest(process.execPath, [fullStatus, "--status", "--json"], { env, encoding: "utf8" });
    assert.equal(full.status, 0, full.stderr);
    assert.deepEqual(JSON.parse(full.stdout).landingStartFailure, failed.startFailure);
    const fullText = spawnTest(process.execPath, [fullStatus, "--status"], { env, encoding: "utf8" });
    assert.equal(fullText.status, 0, fullText.stderr);
    assert.match(fullText.stdout, /landing queue: could not start nts-landing-check: .*Connection reset by peer/);

    await waitFor("the CLI waiter to enter the second start", () => attempts() === 2, { stopped });
    observeFullCheck();
    assert.equal(attempts(), 2, "the concurrent full check leaves the in-flight start to the CLI");
    launch.release();
    await waitFor("the successful start to clear the receipt", () => c.queue.startFailure() === null, { stopped });
    observeFullCheck();
    assert.equal(attempts(), 2, "the named unit is activating before it owns serve.lock");
    assert.equal(JSON.parse(c.run(["status", "--json"]).out).startFailure, undefined);
    assert.equal(c.queue.take()?.id, entry.id);
    c.queue.answer(entry, { state: "landed", message: "LANDED after retry" });
    await waitFor("the CLI waiter to finish", () => closed !== undefined);
    assert.equal(await done, 0, output);
    assert.match(output, /LANDED after retry/);
  } finally {
    launch.release();
    // Let a CLI still waiting after a failed assertion observe a terminal answer.
    const checking = c.queue.checking();
    if (checking) c.queue.answer(checking, { state: "withdrawn", message: "fixture finished" });
    for (const waiting of c.queue.waiting()) c.queue.withdraw(waiting.id);
    await waitFor("the fixture CLI to exit", () => closed !== undefined);
    await done;
  }
});

test("status shows the service, the queue, held changes, recent answers and the pool", t => {
  const c = cli(t);
  const empty = c.run(["status"]);
  assert.equal(empty.status, 0, empty.out);
  assert.match(empty.out, /^service: not running; idle/m);
  assert.match(empty.out, /^waiting \(0\): none$/m);
  const sha = c.s.git(["rev-parse", "HEAD"]);
  const a = c.queue.submit(sha, { branch: "fix/a" }), b = c.queue.submit(sha, { branch: "fix/b", first: true, by: "full-check", note: "revert" });
  c.queue.answer(c.queue.take()!, { state: "held", message: "held: tests INSTRUMENT" });
  const listed = c.run(["status"]);
  assert.match(listed.out, new RegExp(`^ {2}1\\. ${a.id} fix/a by agent$`, "m"));
  assert.match(listed.out, new RegExp(`^ {2}${b.id} fix/b: held: tests INSTRUMENT$`, "m"));
  assert.match(listed.out, /^recent \(1\):/m);
});

test("withdraw answers a waiting change; retry queues a held one first", t => {
  const c = cli(t);
  const sha = c.s.git(["rev-parse", "HEAD"]);
  const a = c.queue.submit(sha), b = c.queue.submit(sha);
  // A mode the subcommand does not take refuses with usage before it acts.
  const moded = c.run(["withdraw", a.id, "--dry-run"]);
  assert.equal(moded.status, 2, moded.out);
  assert.match(moded.out, /withdraw does not take --dry-run[\s\S]*usage: check\.ts/);
  assert.deepEqual(c.queue.waiting().map(e => e.id), [a.id, b.id], "the waiting change was not withdrawn");
  const out = c.run(["withdraw", a.id]);
  assert.equal(out.status, 0, out.out);
  assert.equal(c.queue.result(a.id)?.state, "withdrawn");
  assert.equal(c.run(["withdraw", "nothing-here"]).status, 1);
  c.queue.answer(c.queue.take()!, { state: "held", message: "held" });
  const lock = acquire(join(c.landing, "serve.lock"))!; // a service "is draining"
  t.after(() => lock.release());
  const moded2 = c.run(["retry", b.id, "--owed-tests"]);
  assert.equal(moded2.status, 2, moded2.out);
  assert.match(moded2.out, /retry does not take --owed-tests[\s\S]*usage: check\.ts/);
  assert.deepEqual([c.queue.waiting(), c.queue.result(b.id)?.state], [[], "held"], "the held change was not queued again");
  const retried = c.run(["retry", b.id]);
  assert.equal(retried.status, 0, retried.out);
  assert.match(retried.out, /queued again, first; running/);
  assert.deepEqual(c.queue.waiting().map(e => e.id), [b.id]);
});

test("the command refuses before it acts: usage, policy variables, the removed --here, a rerun outside a pool tree, serve elsewhere", t => {
  const c = cli(t);
  assert.equal(c.run([]).status, 2);
  assert.equal(c.run(["no-such-commit"]).status, 2);
  for(const args of [["HEAD","--trace-rust-inputs"],["HEAD","--dry-run","--trace-rust-inputs"],["status","--trace-rust-inputs"]]){
    const observed=c.run(args);assert.equal(observed.status,2,observed.out);
    assert.match(observed.out,/trace-rust-inputs is an observation of rerun/);
  }
  const policy = c.run(["rerun", "some-id", "--step", "outcomes"], c.s.root, { NTS_GATE_SLOTS: "4" });
  assert.equal(policy.status, 2);
  assert.match(policy.out, /verdict-policy overrides are not allowed.*NTS_GATE_SLOTS/);
  const cacheGrant = { [FIXTURE_DEPENDENCY_CACHE]: c.s.root };
  const shellCache = c.run(["rerun", "some-id", "--step", "outcomes"], c.s.root, cacheGrant);
  assert.equal(shellCache.status, 2, shellCache.out);
  assert.match(shellCache.out, /verdict-policy overrides are not allowed.*NTS_FIXTURE_DEPENDENCY_CACHE/);
  // --here is gone, and says so rather than queueing the commit it names.
  const gone = c.run(["HEAD", "--here"]);
  assert.equal(gone.status, 2, gone.out);
  assert.match(gone.out, /--here is gone: .*check\.ts rerun <id> --step <name>/);
  assert.deepEqual(c.queue.waiting(), []);
  assert.equal(c.run(["rerun", "some-id"]).status, 2, "rerun names its step");
  const outside = c.run(["rerun", "some-id", "--step", "outcomes"]);
  assert.equal(outside.status, 2, outside.out);
  assert.match(outside.out, /rerun runs in a task's pool tree; .* is not one/);
  const elsewhere = join(c.s.dir, "elsewhere");
  c.s.git(["worktree", "add", "-q", "--detach", elsewhere]);
  const serve = c.run(["serve"], elsewhere);
  assert.equal(serve.status, 2);
  assert.match(serve.out, /the service runs from the shared checkout/);
});

test("an answer recorded before refresh requests were counted apart still reads, with none", t => {
  const c = cli(t);
  const sha = c.s.git(["rev-parse", "HEAD"]);
  const old = c.queue.submit(sha, { branch: "42-a-task" });
  c.queue.answer(c.queue.take()!, { state: "landed", message: "LANDED", base: sha, tip: sha, wall_s: 125, estimate_s: 100, landing: ["build"], deferred: [], pending: ["one"] });
  const stored = c.queue.result(old.id)!;
  assert.equal(stored.version, 1);
  assert.equal("refresh" in stored, false, "the answer has the shape written before refresh was kept");
  const out = c.run(["status", "--json"]);
  assert.equal(out.status, 0, out.out);
  const [r] = JSON.parse(out.out).recent;
  assert.deepEqual([r.id, r.pending, r.refresh], [old.id, 1, 0]);
});

test("status --json is the same state, versioned, with numbers as numbers and each answer's task and issue", t => {
  const c = cli(t);
  const sha = c.s.git(["rev-parse", "HEAD"]);
  const landed = c.queue.submit(sha, { branch: "42-a-task" });
  c.queue.answer(c.queue.take()!, { state: "landed", message: "LANDED", base: sha, tip: sha, wall_s: 125, estimate_s: 100, landing: ["build", "tests"], deferred: ["integrity"], pending: ["one"], refresh: ["two", "three"] });
  c.queue.submit(sha, { branch: "fix/b", note: "after it" });
  const out = c.run(["status", "--json"]);
  assert.equal(out.status, 0, out.out);
  const s = JSON.parse(out.out);
  assert.equal(s.version, 2);
  assert.equal(s.kind, "landing");
  assert.deepEqual(s.service, { running: false, pid: null, unit: "nts-landing-check", state: "idle", since: s.service.since, message: null,run:null });
  assert.equal(s.checking, null);
  assert.deepEqual(s.waiting.map((w: { branch: string; issue: number | null; note: string }) => [w.branch, w.issue, w.note]), [["fix/b", null, "after it"]]);
  const [r] = s.recent;
  assert.equal(r.id, landed.id);
  assert.deepEqual([r.state, r.branch, r.issue, r.wall_s, r.estimate_s, r.pending, r.refresh], ["landed", "42-a-task", 42, 125, 100, 1, 2], "numbers as numbers, and the task's issue");
  assert.deepEqual(r.landing, ["build", "tests"]);
  assert.deepEqual(s.day, { landed: 1, refused: 0, held: 0, withdrawn: 0, median_wall_s: 125, max_wall_s: 125 });
  assert.equal(s.main.commit, sha);
  assert.equal("pool" in s, false, "the pool's trees are pool.ts status's to report");
  assert.match(c.run(["status"]).out, /^last day: 1 landed \(median 2\.1 min, longest 2\.1 min\), 0 refused, 0 held, 0 withdrawn$/m, "the text is rendered from the same model");
});

/** A pool with one tree held by a task, under the CLI's HOME, as the commands find it. */
function heldTree(c:ReturnType<typeof cli>,branch:string,users:PoolOptions['users']=()=>[]){
  c.s.commit({'Cargo.toml':'[workspace]\n[profile.nts-dev]\ndebug=0\n','.gitignore':'target/\n'},'fixture build policy');
  const home=join(c.home,'.cache/nts-pool');
  const host=hostObservations(ownMemory(join(c.s.dir,'observations'),{disk:{freeBytes:1000*2**30,freeInodes:2**30}}));
  const pool=new Pool(home,{root:c.s.root,env:c.s.env},undefined,{host,remote:null,reclamation:{services:[],ownership:()=>{}},users});
  pool.init(1);return {pool,tree:pool.take(branch)};
}

/** Every git process a command starts, by its working directory and arguments: a shim ahead of git on PATH logs each one. */
function gitLog(c:ReturnType<typeof cli>){
  const real=process.env.PATH!.split(':').map(dir=>join(dir,'git')).find(path=>existsSync(path));assert.ok(real,'git on PATH');
  const bin=join(c.s.dir,'git-shim'),log=join(c.s.dir,'git.log');mkdirSync(bin,{recursive:true});
  writeFileSync(join(bin,'git'),`#!/bin/sh\nprintf '%s\\t%s\\n' "$(pwd -P)" "$*" >> '${log}'\nexec '${real}' "$@"\n`,{mode:0o755});
  return {run:(args:string[])=>{writeFileSync(log,'');const out=c.run(args,c.s.root,{PATH:`${bin}:${process.env.PATH!}`});
    return {...out,calls:readFileSync(log,'utf8').split('\n').filter(Boolean).map(line=>{const [cwd,argv]=line.split('\t');return {cwd:cwd!,argv:argv!};})};}};
}

test('status --json reads the queue and main alone: no git process in any pool tree; the text form still reads and shows the trees',t=>{
  const c=cli(t);const {pool,tree}=heldTree(c,'819-status');
  const path=realpathSync(tree.path),inTree=(call:{cwd:string;argv:string})=>call.cwd.startsWith(path)||call.argv.includes(tree.path)||call.argv.includes(path);
  const shim=gitLog(c);
  const json=shim.run(['status','--json']);assert.equal(json.status,0,json.out);
  const model=JSON.parse(json.out);assert.equal(model.version,2);assert.equal('pool' in model,false);
  assert.deepEqual(json.calls.filter(inTree),[],'no per-tree git');
  assert.ok(json.calls.length<=4,`a fixed handful of git processes, not one set per tree: ${JSON.stringify(json.calls)}`);
  // Control: the same shim sees the text form's per-tree reads, so it would see the JSON form's.
  const text=shim.run(['status']);assert.equal(text.status,0,text.out);
  assert.ok(text.calls.some(inTree),`the text form reads the tree: ${JSON.stringify(text.calls)}`);
  assert.ok(text.out.includes(`pool ${pool.dir}:\n${describePool(pool.statusTrees())}\n`),text.out);
  assert.match(text.out,new RegExp(`^ {2} 1  ${tree.path}  task 819-status, idle [^,]+$`,'m'),'the tree line as before');
});

test('landing status reports an ownership failure on its tree line and returns success',t=>{
  const c=cli(t),failure=new TreeOwnershipUnavailable([Error('EACCES: supplied unreadable tool process')]);let unreadable=false;
  const {pool,tree}=heldTree(c,'787-status',()=>{if(unreadable)throw failure;return [{pid:42,command:'worker',where:'its working directory'}];});
  const tip=c.s.git(['rev-parse','HEAD'],tree.path);
  assert.equal(pool.release('787-status',tip).state,'kept');unreadable=true;
  const model=landingStatus(c.s.root,c.landing,0);
  const output:string[]=[];t.mock.method(console,'log',(...values:unknown[])=>output.push(values.map(String).join(' ')));
  assert.equal(reportLandingStatus(model,{pool}),0);
  const text=output.pop()!;assert.ok(text.includes(tree.path));assert.ok(text.includes(failure.message));
  assert.equal(reportLandingStatus(model,{json:true}),0);
  const json=output.pop()!;assert.ok(!json.includes(tree.path),'the JSON form holds no trees');
  assert.equal(pool.trees().find(row=>row.path===tree.path)!.state,'landed','Git state never reads tree users');
  assert.throws(()=>pool.give('787-status'),error=>error instanceof PoolRetry&&error.cause===failure,'status diagnostics cannot certify ownership for reset');
});



/**
 * A refused landing recorded in a run fixture's tree, as the service records
 * one: the runner's own run, with an ANDROID_HOME the caller's shell lacks,
 * and the queue's answer naming that run.
 */
async function refusedLanding(t: TestContext) {
  const f = fixture(t);
  const git = (...args: string[]) => execFileSync("git", gitArguments(args), { cwd: f.tree, env: { ...f.options([]).env, GIT_CONFIG_GLOBAL: "/dev/null" }, encoding: "utf8" }).trim();
  // A pool tree ignores its build output, which the landing's runner writes there.
  writeFileSync(join(f.tree, ".gitignore"), "target/\n");
  git("add", ".");
  git("-c", "user.name=rerun control", "-c", "user.email=rerun@example.invalid", "commit", "-qm", "private rerun inputs");
  const commit = git("rev-parse", "HEAD"), android = join(f.own, "android-sdk");
  mkdirSync(android);
  f.control("outcomes", "fail");
  const landed = await runLanding(f.options(["build", "examples", "outcomes"], { commit, env: { ...f.options([]).env, ANDROID_HOME: android } }));
  assert.equal(landed.state, "red", landed.message);
  const home = join(f.own, "landing"), queue = new Queue(home);
  queue.submit(commit);
  const refused = queue.answer(queue.take()!, { state: "refused", message: `red: ${landed.message}`, base: commit, tip: commit, run: landed.run,
    landing: ["build", "examples", "outcomes"], deferred: [], estimate_s: 60 });
  return { f, commit, android, home, queue, id: refused.id, caller: oracleWorkspaceEnvironment(t, f.cache) };
}

/** `rerunIn` with the fixture's build and owned controls, its printed lines and every runner request it made. */
async function rerunFixture(t: TestContext, r: Awaited<ReturnType<typeof refusedLanding>>, id: string, step: string) {
  const lines: string[] = [], requests: RunOptions[] = [];
  const log = t.mock.method(console, "log", (line: unknown) => { lines.push(String(line)); });
  try {
    const status = await rerunIn(r.f.tree, r.f.tree, id, step, false, new AbortController().signal, {
      home: r.home, owned: r.f.options([]).owned, caller: r.caller,
      // The fixture's build writes its own target; a pool tree's is its tree's.
      runSteps: (options: RunOptions) => { requests.push(options); return runLanding({ ...options, target: r.f.target, build: r.f.options([]).build }); },
    });
    return { status, out: lines.join("\n"), requests };
  } finally { log.mock.restore(); }
}

test("rerun runs one step of a refused landing in the caller's tree, as the landing ran it, and lands nothing", async t => {
  const r = await refusedLanding(t);
  assert.equal(process.env.ANDROID_HOME === r.android, false, "the caller's shell lacks the recorded ANDROID_HOME");
  const before = r.f.calls().filter(line => line.startsWith("outcomes ")).length;
  const answers = r.queue.results().length;
  const ran = await rerunFixture(t, r, r.id, "outcomes");
  assert.equal(ran.status, 1, ran.out);
  assert.match(ran.out, new RegExp(`rerun outcomes of ${r.id} \\(refused\\): reproduces ${r.id}'s tip ${r.commit.slice(0, 12)}`));
  assert.match(ran.out, /FAIL\s+outcomes/);
  assert.match(ran.out, /red in .* s: outcomes FAIL; log \S*outcomes\.log; .*nothing was queued or landed/);
  const [request] = ran.requests;
  assert.deepEqual(request!.steps, ["build", "outcomes"], "the step, after the build the landing ran");
  assert.equal(request!.commit, r.commit);
  assert.equal(request!.target, join(r.f.tree, "target"));
  assert.equal(request!.priority, "agent");
  assert.equal(request!.env!.ANDROID_HOME, r.android, "the landing's recorded host capability, not the caller's shell");
  assert.ok(request!.run.includes(`rerun-${r.id}-outcomes-`));
  const summary = JSON.parse(readFileSync(join(request!.run, "summary.json"), "utf8"));
  assert.equal(summary.environment.canonical, true);
  assert.equal(summary.environment.host.ANDROID_HOME, r.android);
  assert.deepEqual([...summary.requested].filter((name: string) => name !== "program-oracles"), ["outcomes"]);
  assert.equal(r.f.calls().filter(line => line.startsWith("outcomes ")).length, before + 1);
  assert.equal(r.queue.results().length, answers, "rerun answers nothing in the queue");
  assert.deepEqual(r.queue.waiting(), []);
});

test("rerun refuses what it cannot reproduce, by name, before running anything", async t => {
  const r = await refusedLanding(t);
  const refused = async (id: string, step: string, pattern: RegExp) => {
    const ran = await rerunFixture(t, r, id, step);
    assert.equal(ran.status, 2, ran.out);
    assert.match(ran.out, pattern);
    assert.deepEqual(ran.requests, []);
  };
  await refused("no-such-landing", "outcomes", /no landing answer is no-such-landing/);
  await refused(r.id, "doctests", new RegExp(`doctests was not one of ${r.id}'s steps: build examples outcomes`));
  r.queue.submit(r.commit);
  const landed = r.queue.answer(r.queue.take()!, { state: "landed", message: "LANDED" });
  await refused(landed.id, "outcomes", new RegExp(`rerun diagnoses a refused or held landing; ${landed.id} is landed`));
  // A recorded toolchain path that is gone refuses by name; the caller's shell never stands in for it.
  rmSync(r.android, { recursive: true });
  await refused(r.id, "outcomes", new RegExp(`${r.id}: its recorded ANDROID_HOME ${r.android} no longer exists`));
  mkdirSync(r.android);
  const catalog = r.f.cache.catalog, current = readFileSync(catalog);
  writeFileSync(catalog, "{}");
  try {
    await refused(r.id, "outcomes", /rerun cannot read this tree's installation catalog: invalid installation catalog schema/);
  } finally {
    writeFileSync(catalog, current);
  }
  writeFileSync(join(r.f.tree, "README.md"), "edited\n");
  await refused(r.id, "outcomes", /rerun checks a commit, and this tree has uncommitted changes/);
});

test("a recorded environment gives only host capabilities: another name refuses by name", () => {
  const home = fileURLToPath(new URL("../..", import.meta.url));
  assert.deepEqual(recordedHost({ environment: { host: { HOME: home, JAVA_HOME: null, NTS_ORACLE_TYPESCRIPT: "/derived", SSH_AUTH_SOCK: "/gone/agent.sock" } } }),
    { HOME: home, SSH_AUTH_SOCK: "/gone/agent.sock" });
  assert.throws(() => recordedHost({ environment: { host: { HOME: home, NTS_GATE_SLOTS: "4" } } }), /names NTS_GATE_SLOTS, which is not a host capability/);
  assert.throws(() => recordedHost({ environment: { host: { JAVA_HOME: "/no/such/jdk" } } }), /recorded JAVA_HOME \/no\/such\/jdk no longer exists/);
  assert.throws(() => recordedHost({}), /records no host environment/);
});

test("a dry run runs exactly the owed landing steps the step table marks treeOnly", () => {
  const landing = (...steps: string[]) => ({ landing: steps.map(step => ({ step, form: "as-is" as const, seconds: 1, cost: { cpu: 1, measured: false, source: "default" } })) });
  assert.deepEqual(treeCheckSteps(landing("build", "tests", "tooling", "test-host", "test-timing", "tooling-types", "old-paths", "services-smoke")),
    ["test-host", "test-timing", "tooling-types", "old-paths"], "the build, tests, tooling and the live-state smoke stay estimates");
  assert.deepEqual(treeCheckSteps(landing("build", "tests")), []);
  // The step table's own property chooses them: a row that loses it is no tree check.
  assert.deepEqual(treeCheckSteps(landing("test-host", "tooling"), [{ name: "test-host" }, { name: "tooling", treeOnly: true }]), ["tooling"]);
  const rows = new Map((STEPS as readonly StepRow[]).map(row => [row.name, row]));
  for (const step of ["test-host", "test-timing", "tooling-types", "old-paths"]) assert.equal(rows.get(step)?.treeOnly, true, step);
});

function stageProofLauncher(s: ReturnType<typeof scratchRepo>): void {
  const linker = join(s.root, "tooling/inputs/link.sh");
  const privateLinker = readFileSync(linker);
  rmSync(linker);
  // The capability reader observes the interop directory's membership and
  // opens selected project modules. Stage its observed ordinary files too.
  const interop = directoryMembership(new URL("../../tests/interop/", import.meta.url));
  const members = readdirSync(interop, { withFileTypes: true });
  for (const entry of members.filter(entry => entry.isDirectory())) {
    mkdirSync(join(s.root, "tests/interop", entry.name), { recursive: true });
  }
  const files = members.filter(entry => entry.isFile());
  copyModuleClosure(["tooling/landing/check.ts", ...files.map(entry => ({
    kind: "file" as const, url: fileInput(new URL(entry.name, interop)),
  }))], s.root);
  writeFileSync(linker, privateLinker);
  // The stub gate exercises the replay and launcher without installing a package graph.
  for (const manifest of ["pnpm-lock.yaml", "package.json"]) rmSync(join(s.root, manifest), { force: true });
}

test("--owed-tests refuses mixed modes and shell tooling scopes before acting", t => {
  const c = cli(t);
  assert.match(c.run(["HEAD", "--dry-run", "--owed-tests"]).out, /usage: check\.ts <commit> --owed-tests/);
  stageProofLauncher(c.s);
  c.s.git(["add", "-A"]);
  c.s.git(["commit", "-qm", "accepted proof modules"]);
  for (const variable of ["NTS_TOOLING_FILES", "NTS_TOOLING_DEFERRED"]) {
    const ran = c.run(["HEAD", "--owed-tests"], c.s.root, { [variable]: "tooling/a.test.ts" });
    assert.equal(ran.status, 2, ran.out);
    assert.match(ran.out, new RegExp(`verdict-policy overrides are not allowed.*${variable}`));
  }
  assert.deepEqual(c.queue.waiting(), []);
});

test("a proof of the root commit names its missing parent and exits 3 before selection", t => {
  const c = cli(t), root = c.s.git(["rev-parse", "HEAD"]);
  for (const [mode, label] of [["--owed-tests", "owed tooling tests"], ["--dry-run", "tree checks"]] as const) {
    const ran = c.run([root, mode]);
    assert.equal(ran.status, 3, ran.out);
    assert.ok(ran.out.includes(`${label} NOT RUN: proof of ${root.slice(0, 12)} could not run: git rev-parse`), ran.out);
    assert.ok(ran.out.includes(`${root}^^{commit}`), ran.out);
    assert.doesNotMatch(ran.out, /selecting owed tooling tests|runs now|runs tooling/);
  }
  assert.deepEqual(c.queue.waiting(), []);
});

test("a scope launch failure holds the proof while a scoped FAIL keeps exit 1", t => {
  const { s } = cli(t), bin = join(s.dir, "bin"), launcher = join(bin, "systemd-run");
  mkdirSync(bin);
  const env = { ...s.env, PATH: `${bin}:${s.env.PATH}` };
  const proof = JSON.stringify(new URL("./dry-run.ts", import.meta.url).href);
  const child = `import {reportScopedProofResult} from ${proof}; reportScopedProofResult(1); process.exitCode = 1;`;
  const source = `import {runScopedProof} from ${proof};
process.exitCode = await runScopedProof("--owed-tests", [process.execPath, "--input-type=module", "-e", ${JSON.stringify(child)}]);`;
  const run = (body: string) => {
    writeFileSync(launcher, "#!/bin/sh\n" + body, { mode: 0o755 });
    return spawnTest(process.execPath, ["--input-type=module", "-e", source], { env, encoding: "utf8" });
  };
  const refused = run("echo 'Failed to connect to user scope bus via local transport: No such file or directory' >&2\nexit 1\n");
  assert.equal(refused.status, 3, refused.stdout + refused.stderr);
  assert.match(refused.stderr, /Failed to connect to user scope bus via local transport: No such file or directory/);
  assert.match(refused.stdout, /owed tooling tests NOT RUN: scope launcher returned no proof result \(exit 1\)/);
  const failed = run('shift\nexec "$@"\n');
  assert.equal(failed.status, 1, failed.stdout + failed.stderr);
  assert.doesNotMatch(failed.stdout + failed.stderr, /NOT RUN/);
  const invalid = spawnTest(process.execPath, ["--input-type=module", "-e", `import {runScopedProof} from ${proof};
process.exitCode = await runScopedProof("--owed-tests", [${JSON.stringify("invalid\0argument")}]);`], { env, encoding: "utf8" });
  assert.equal(invalid.status, 3, invalid.stdout + invalid.stderr);
  assert.match(invalid.stdout, /NOT RUN: scope launcher could not start: .*null bytes/);
});

test("selection admission and instrument failures hold the proof but a rule refusal stays a refusal", async t => {
  const { s } = cli(t), target = join(s.dir, "target"), costs = join(target, "gate-costs");
  mkdirSync(costs, { recursive: true });
  const history = join(costs, COST_HISTORY_NAME);
  writeFileSync(history, "{");
  const lines: string[] = [];
  t.mock.method(console, "log", (line: string) => { lines.push(line); });
  const admission = await selectProof("--owed-tests",
    () => holdSelection("owed-tests", "a".repeat(40), target, { env: { NTS_GATE_COSTS_DIR: costs } }),
    () => assert.fail("admission failed before selection"));
  assert.equal(admission, 3);
  assert.equal(lines.pop(), `landing: owed tooling tests NOT RUN: selection admission failed: invalid scheduling history in ${history}`);

  let releases = 0;
  const acquire = async () => ({ id: "fixture", inherited: false, env: {}, release: () => { releases++; }, closed: Promise.resolve() });
  const select = (error: Error) => selectProof("--owed-tests", acquire, () => { throw error; });
  assert.equal(await select(new SelectionInfrastructureError("worktree add exited 75: resource unavailable")), 3);
  assert.match(lines.pop()!, /NOT RUN: selection infrastructure failed: worktree add exited 75: resource unavailable/);
  assert.equal(await select(Error("broken rule self-test")), 2);
  assert.match(lines.pop()!, /selection refused: broken rule self-test/);
  assert.equal(releases, 2);
});

function midFileToolingFailure(file: string): string {
  const shell = readFileSync(new URL("../gate/all.sh", import.meta.url), "utf8");
  const wrapper = /^tooling_tests\(\) \{\n[\s\S]*?^\}/m.exec(shell)?.[0];
  assert.ok(wrapper, "the test uses the gate's actual tooling log filter");
  // The passing-assertion-then-exit arm produces no failing-assertions heading.
  return `node() {
  cat <<'REPORT'
✔ completed before death
ℹ tests 1
tooling file FAIL: ${file}; process terminated mid-file (status 7); 1 completed assertion(s), 0 failure(s) retained
tooling file  1.0 s from  0.1 s  ${file} (failed)
REPORT
  return 1
}
${wrapper}
tooling_tests
`;
}

test("the owed-test proof passes the landing selector's exact files and slow deferrals to the runner at agent rank", async t => {
  const { s, landing, queue } = cli(t);
  const input = "tooling/subject.ts", failed = "tooling/subject.test.ts";
  const compiler = "tooling/gate/artifact-reuse.test.ts", slow = "tooling/slow.test.ts";
  const base = s.commit({
    "tooling/gate/owed.mjs": `
      export const allSteps = () => ["tooling", "build"];
      export const selfTest = () => null;
      export const owed = () => [{name: "subject", paths: [], arms: [], steps: ["tooling"]}];
      export const gateSteps = () => ["tooling"];
      export const toolingOwed = () => ${JSON.stringify([slow, failed, compiler])};
    `,
    "tooling/gate/run.mjs": 'process.stdout.write(JSON.stringify({tooling:[]}));\n',
    "tooling/gate/tooling-slow.json": JSON.stringify({ version: 1, files: [{ path: slow, seconds: 100 }] }),
    [input]: "export const subject = 0;\n",
    [failed]: "", [compiler]: "", [slow]: "",
  }, "tooling proof base");
  const tip = s.commit({ [input]: "export const subject = 1;\n" }, "change with owed tests");
  const selected = ruleSelect(s.root, join(landing, "costs.json"), machineBudget(32))(base, tip, [input]);
  assert.deepEqual(selected.tooling, { files: [compiler, failed], deferred: [slow] });
  const requests: RunOptions[] = [], lines: string[] = [];
  t.mock.method(console, "log", (line: string) => { lines.push(line); });
  const run = (commit: string, selection = selected) => runOwedTests(s.root, s.root, commit, selection, new AbortController().signal, {
    home: landing, caller: s.env,
    runSteps: async request => {
      requests.push(request);
      mkdirSync(request.run, { recursive: true });
      const failureLog = join(request.run, "tooling.log");
      const wrapped = spawnTest("sh", ["-c", midFileToolingFailure(failed)], {
        cwd: s.root, encoding: "utf8", env: { ...s.env, NTS_GATE_RUN_DIR: request.run },
      });
      assert.equal(wrapped.status, 1, wrapped.stderr);
      assert.match(wrapped.stdout, /ℹ tests 1/);
      assert.ok(!wrapped.stdout.includes(failed), "the filtered log drops the file verdict without an assertion failure");
      writeFileSync(failureLog, wrapped.stdout);
      return { state: "red", message: "tooling FAIL", run: request.run, wall_s: 1,
        steps: [{ name: "tooling", verdict: "FAIL", log: failureLog }], pending: [], refresh: [] };
    },
  });
  assert.equal(await run(tip), 1, lines.join("\n"));
  const [request] = requests;
  assert.equal(request!.commit, tip);
  assert.equal(request!.priority, "agent");
  assert.deepEqual(request!.steps, ["build", "tooling"]);
  assert.equal(JSON.stringify(request!.tooling), JSON.stringify(selected.tooling));
  assert.match(request!.run, /\/owed-tests-/);
  assert.match(lines.join("\n"), /worker proof only\. The landing runs its own tooling step\./);
  assert.match(lines.join("\n"), /tooling file .*tooling\/subject\.test\.ts \(failed\)/);
  assert.match(lines.join("\n"), /tooling file FAIL: tooling\/subject\.test\.ts; process terminated mid-file/);
  assert.equal(await run(base), 3);
  assert.match(lines.at(-1)!, /HEAD .* is not/);
  assert.equal(await run(tip, { ...selected, selection: { ...selected.selection, landing: [] } }), 0);
  writeFileSync(join(s.root, "README.md"), "uncommitted source\n");
  assert.equal(await run(tip), 3);
  assert.match(lines.at(-1)!, /uncommitted changes/);
  assert.equal(requests.length, 1, "an inexact tree or empty scope starts no runner");
  assert.deepEqual(queue.waiting(), []);
  assert.deepEqual(queue.results(), []);
});

test("a tooling retry names the file that failed in the final attempt", async t => {
  const f = fixture(t), caller = oracleWorkspaceEnvironment(t, f.cache), home = join(f.own, "landing");
  const failed = "tooling/retry.test.ts", prior = "tooling/first-attempt.test.ts";
  writeFileSync(join(f.tree, ".gitignore"), "target/\n");
  const git = (...args: string[]) => execFileSync("git", gitArguments(args), {
    cwd: f.tree, env: { ...f.options([]).env, GIT_CONFIG_GLOBAL: "/dev/null" }, encoding: "utf8",
  }).trim();
  git("add", ".");
  git("-c", "user.name=retry control", "-c", "user.email=retry@example.invalid", "commit", "-qm", "tooling retry inputs");
  const tip = git("rev-parse", "HEAD");
  const script = join(f.own, "tooling-retry.sh");
  writeFileSync(script, `
if [ "$(basename "$NTS_GATE_RUN_DIR")" != attempt-2 ]; then
  printf '%s\\n' 'tooling file  1.0 s from  0.1 s  ${prior} (failed)' >"$NTS_GATE_RUN_DIR/tooling-tests.raw.log"
  printf '{"version":1,"verdict":"INSTRUMENT","kind":"memory-pressure","step":"tooling","attempt":"%s","reason":"retry control"}\\n' "$NTS_GATE_STEP_ATTEMPT" >"$NTS_GATE_STEP_RESULT"
  exit 75
fi
${midFileToolingFailure(failed)}`);
  f.control("tooling", `exec sh ${JSON.stringify(script)}`);
  const tooling = { files: [failed], deferred: [] };
  const selection = landingSelection({
    owed: { steps: ["tooling"] }, paths: [failed], catalogue: ["tooling"], table: { tooling: { form: "as-is" } },
    inCorpus: () => false, rows: new Map(), cost: () => ({ cpu: 1, measured: false, source: "fixture" }), budget: machineBudget(32), tooling,
  });
  const lines: string[] = [];
  t.mock.method(console, "log", (line: string) => { lines.push(line); });
  const status = await runOwedTests(f.tree, f.tree, tip, { selection, tooling }, new AbortController().signal, {
    home, caller, owned: f.options([]).owned,
    runSteps: options => runLanding({ ...options, target: f.target }),
  });
  const out = lines.join("\n");
  assert.equal(status, 1, out);
  assert.match(out, /memory pressure kept tooling from measuring/);
  assert.match(out, /attempt-2\/tooling\.log/);
  assert.match(out, /tooling file FAIL: tooling\/retry\.test\.ts; process terminated mid-file/);
  assert.ok(!out.includes(prior), out);
});

/**
 * A run fixture's tree holding the real test-host and test-timing audits as
 * those steps' commands, committed clean, with `source` as one test file.
 * The timing lint's reviewed list and the host audit's kernel-wiring opt-ins
 * are the real ones, less the files this tree does not hold, whose entries
 * would otherwise be missing sites or stale opt-ins.
 */
function auditTree(t: TestContext) {
  const f = fixture(t);
  const git = (...args: string[]) => execFileSync("git", gitArguments(args), { cwd: f.tree, env: { ...f.options([]).env, GIT_CONFIG_GLOBAL: "/dev/null" }, encoding: "utf8" }).trim();
  copyModuleClosure(["tooling/gate/test-host-audit.ts", "tooling/gate/test-timing.ts"], f.tree);
  writeFileSync(join(f.tree, "tooling/gate/test-timing-reviewed.ts"), `export type ReviewedTiming = {file:string;source:string;kind:string;reason:string;count:number};
export const REVIEWED_TEST_TIMING: readonly ReviewedTiming[] = ${JSON.stringify(REVIEWED_TEST_TIMING.filter(row => existsSync(join(f.tree, row.file))))};\n`);
  const wiring = Object.fromEntries(Object.entries(KERNEL_WIRING_TESTS).filter(([file]) => existsSync(join(f.tree, file))));
  writeFileSync(join(f.tree, "tooling/gate/test-host-owners.ts"), `import type {HostReadKind,LiveFormKind} from './test-host-audit.ts';
export const HOST_READ_OWNERS: Readonly<Record<string,{reason:string;kinds:readonly HostReadKind[];generatedKinds?:readonly HostReadKind[]}>> = ${JSON.stringify(HOST_READ_OWNERS)};
export const KERNEL_WIRING_TESTS: Readonly<Record<string,{reason:string;kinds:readonly Exclude<LiveFormKind,'date'>[]}>> = ${JSON.stringify(wiring)};\n`);
  for (const dir of ["compiler", "runtime", "tooling/dry-run-case"]) mkdirSync(join(f.tree, dir), { recursive: true });
  writeFileSync(join(f.tree, ".gitignore"), "target/\n");
  f.control("test-host", `exec node ${JSON.stringify(join(f.tree, "tooling/gate/test-host-audit.ts"))}`);
  f.control("test-timing", `exec node ${JSON.stringify(join(f.tree, "tooling/gate/test-timing.ts"))}`);
  const commit = (source: string) => {
    writeFileSync(join(f.tree, "tooling/dry-run-case/wait.test.ts"), source);
    git("add", "-A");
    git("-c", "user.name=dry run control", "-c", "user.email=dry-run@example.invalid", "commit", "-qm", "dry-run case");
    return git("rev-parse", "HEAD");
  };
  const caller = oracleWorkspaceEnvironment(t, f.cache), home = join(f.own, "landing");
  /** The dry run's tree checks on `sha`, with the fixture's build and owned controls: status, printed lines and runner requests. */
  const dryRun = async (sha: string, steps = ["test-host", "test-timing"], env: NodeJS.ProcessEnv = caller) => {
    const lines: string[] = [], requests: RunOptions[] = [], plans: string[][] = [];
    const log = t.mock.method(console, "log", (line: unknown) => { lines.push(String(line)); });
    try {
      const status = await runTreeChecks(f.tree, f.tree, sha, steps, 30, new AbortController().signal, {
        home, owned: f.options([]).owned, caller: env, plan: runs => plans.push([...runs]),
        runSteps: (options: RunOptions) => { requests.push(options); return runLanding({ ...options, target: f.target, build: f.options([]).build }); },
      });
      return { status, out: lines.join("\n"), requests, plans };
    } finally { log.mock.restore(); }
  };
  return { f, commit, dryRun };
}

// The audits read this file too: its case's clock and timer are spelled apart.
const CLOCK = ["Date", "now()"].join("."), SLEEP = ["set", "Timeout"].join("");
const UNOWNED = `import { test } from "node:test";
test("waits for its worker", async () => {
  const started = ${CLOCK};
  await new Promise(resolve => ${SLEEP}(resolve, 50));
  if (started < 0) throw Error("unreachable");
});
`;
const OWNED = `import { test } from "node:test";
import { EventEmitter, once } from "node:events";
test("waits for its worker", async () => {
  const worker = new EventEmitter();
  queueMicrotask(() => worker.emit("ready"));
  await once(worker, "ready");
});
`;

test("a dry run's tree checks refuse an unowned clock read and an unreviewed timer by their lines, and pass the commit that waits on the event", async t => {
  const a = auditTree(t);
  const red = await a.dryRun(a.commit(UNOWNED));
  assert.equal(red.status, 1, red.out);
  assert.deepEqual(red.plans, [["test-host", "test-timing"]], "the step list marks the steps that run");
  const [request] = red.requests;
  assert.deepEqual(request!.steps, ["test-host", "test-timing"]);
  assert.equal(request!.failFast, false, "a dry run's first FAIL cancels nothing");
  assert.equal(request!.priority, "agent");
  assert.ok(request!.run.includes("dry-run-"), request!.run);
  assert.match(red.out, /FAIL\s+test-host /);
  assert.match(red.out, /FAIL\s+test-timing /, "the other red audit ran to its own verdict");
  assert.match(red.out, /^ {4}tooling\/dry-run-case\/wait\.test\.ts:3: clock read outside its owner: Date\.now\(\)$/m);
  assert.match(red.out, /^ {4}tooling\/dry-run-case\/wait\.test\.ts:4: unreviewed test timing: await new Promise\(resolve => set[T]imeout\(resolve, 50\)\);/m);
  assert.match(red.out, /tree checks red in \d+\.\d s, the dry run's added wall time/);
  // The control: the same test, waiting on the real event.
  const green = await a.dryRun(a.commit(OWNED));
  assert.equal(green.status, 0, green.out);
  assert.match(green.out, /PASS\s+test-host /);
  assert.match(green.out, /PASS\s+test-timing /);
  assert.doesNotMatch(green.out, /outside its owner|unreviewed test timing/);
  assert.match(green.out, /tree checks green in \d+\.\d s, the dry run's added wall time$/m);
});

test("a dry run runs no tree check where the tree cannot stand for the commit, and says why", async t => {
  const a = auditTree(t);
  const first = a.commit(OWNED), second = a.commit(UNOWNED);
  const refused = async (sha: string, status: number, pattern: RegExp, steps?: string[], env?: NodeJS.ProcessEnv) => {
    const ran = await a.dryRun(sha, steps, env);
    assert.equal(ran.status, status, ran.out);
    assert.match(ran.out, pattern);
    assert.deepEqual(ran.requests, [], "nothing ran");
    assert.deepEqual(ran.plans, [[]], "and the step list marks none as running now");
  };
  await refused(first, 3, new RegExp(`tree checks NOT RUN: .*HEAD ${second.slice(0, 12)} is not ${first.slice(0, 12)}`));
  const lock = join(a.f.tree, "target/.gate-run.lock");
  mkdirSync(join(a.f.tree, "target"), { recursive: true });
  writeFileSync(lock, `${process.pid} ${join(a.f.own, "runs/live")}\n`);
  await refused(second, 3, /tree checks NOT RUN: the gate runner \(pid \d+, .*\) owns /);
  rmSync(lock);
  // A step whose declared capability the caller lacks is refused by name before it starts.
  const { ANDROID_HOME: _android, ...noAndroid } = oracleWorkspaceEnvironment(t, a.f.cache);
  await refused(second, 3, /tree checks NOT RUN: ANDROID_HOME is missing; required by step dex/, ["dex"], noAndroid);
  writeFileSync(join(a.f.tree, "tooling/dry-run-case/wait.test.ts"), OWNED);
  await refused(second, 3, /tree checks NOT RUN: the dry run checks a commit, and this tree has uncommitted changes/);
  // Control: with nothing owed, nothing runs and nothing is refused.
  const none = await a.dryRun(second, []);
  assert.equal(none.status, 0, none.out);
  assert.match(none.out, /tree checks: the change owes none/);
});


test("worker proofs use accepted orchestration and admission, and check the replayed candidate's gate", t => {
  const c = cli(t), { s } = c;
  const tree = join(c.home, ".cache", "nts-pool", "1");
  const launch = "tooling/landing/check.ts", subject = "tooling/subject.test.ts";
  const orchestration = "tooling/landing/worker-proof.ts", diagnostics = "results/tooling-types/diagnostics.json";
  const acceptedDiagnostics = '{"version":2,"projects":{}}\n';
  const advance = join(s.dir, "advance-proof-main.json");
  const runs = join(c.landing, "runs"), latest = join(runs, "latest");
  const scope = "tooling/gate/scopes/bound-slice.ts", memory = "tooling/landing/selection-memory.ts";
  stageProofLauncher(s);
  const originalScope = readFileSync(join(s.root, scope), "utf8");
  const originalMemory = readFileSync(join(s.root, memory), "utf8");
  const originalProof = readFileSync(join(s.root, orchestration), "utf8");
  s.git(["add", "-A"]);
  s.git(["commit", "-qm", "proof launcher and dependencies"]);
  const old = s.commit({
    [orchestration]: 'throw Error("old proof orchestration was imported");\n',
    [scope]: 'throw Error("old scope module was imported");\n',
    [memory]: 'throw Error("old selection admission was imported");\n',
    [subject]: 'console.log("original tooling test");\n',
    "tooling/gate/run.mjs": 'console.log(JSON.stringify({"rust-runtime-structure":[],format:[],tooling:[]}));\n',
    "tooling/gate/rust-runtime-structure.ts": 'console.log("old audit passed");\n',
  }, "old accepted base");
  s.git(["worktree", "add", "-qb", "1501", tree, old]);
  const fixture = (path: string, from: string, to: string, implementation: string) => {
    const source = readFileSync(join(s.root, path), "utf8");
    assert.ok(source.includes(from), `${path} must own ${from}`);
    return source.replace(from, to) + "\n" + implementation;
  };
  const main = s.commit({
    [diagnostics]: acceptedDiagnostics,
    "tooling/landing/advance-proof-fixture.ts": `import { existsSync, readFileSync, readlinkSync } from "node:fs";
import { advanceMain } from "./git.ts";
export function advanceProofMain(phase) {
  const trigger = ${JSON.stringify(advance)};
  if (!existsSync(trigger)) return;
  const { base, next, at, previousLatest } = JSON.parse(readFileSync(trigger, "utf8"));
  if (phase !== at) return;
  if (phase === "runner" && readlinkSync(${JSON.stringify(latest)}) !== previousLatest) {
    throw Error("the runner updated the shared latest link before the proof was validated");
  }
  const result = advanceMain({ root: ${JSON.stringify(s.root)} }, base, next);
  if (!result.ok) throw Error(JSON.stringify(result));
  console.log("advanced main at " + phase);
}
`,
    [orchestration]: originalProof.replace("export async function startWorkerProof(", "async function acceptedWorkerProof(") + `
export async function startWorkerProof(...args: Parameters<typeof acceptedWorkerProof>) {
  console.log("accepted orchestration");
  await acceptedWorkerProof(...args);
}
`,
    // A ranked proof only where the test asks for one (FIXTURE_RANKED); the
    // fixture's systemd-run (ranked below) runs the command after its `--`
    // with FIXTURE_IN_SCOPE set, as a scope under the rank slice would.
    [scope]: originalScope.replace("export function rankedScopeArgs(", "function unusedScope(")
      .replace("export function underRankSlice(", "function unusedUnderRankSlice(") +
      '\nexport function rankedScopeArgs(){ return process.env.FIXTURE_RANKED && !process.env.FIXTURE_IN_SCOPE ? ["--user", "--scope", "--"] : null; }\n' +
      'export function underRankSlice(){ return process.env.FIXTURE_IN_SCOPE === "1"; }\n',
    [memory]: originalMemory.replace("export function holdSelection(", "function unusedHold(") +
      `\nimport { advanceProofMain } from "./advance-proof-fixture.ts";
export async function holdSelection() {
  console.log("accepted admission");
  advanceProofMain("admission");
  return { release(){ console.log("released admission"); }, closed:Promise.resolve() };
}\n`,
    "tooling/landing/rules.ts": `import { advanceProofMain } from "./advance-proof-fixture.ts";
import { landingSelection, machineBudget } from "./selection.ts";
export const ruleSelect = () => (base,tip,paths) => {
  console.log("selected fixture candidate");
  advanceProofMain("selection");
  if (paths.length !== 1 || paths[0] !== ${JSON.stringify(subject)}) throw Error("wrong replay range: " + paths.join(","));
  const landing = ["rust-runtime-structure","format","tooling"], table = {"rust-runtime-structure":{form:"tree"},format:{form:"tree"},tooling:{form:"as-is"}};
  const tooling = {files:[${JSON.stringify(subject)}],deferred:[]};
  return { kind:"other", tooling, selection:landingSelection({owed:{steps:landing},paths,catalogue:landing,table,
    inCorpus:()=>false,rows:new Map(),cost:()=>({cpu:1,measured:false,source:"fixture"}),budget:machineBudget(32),tooling}) };
};\n`,
    "tooling/landing/run.ts": fixture("tooling/landing/run.ts", "export async function runLanding(", "async function runLandingInFixture(", `
import { spawnSync } from "node:child_process";
import { renameSync, symlinkSync } from "node:fs";
import { advanceProofMain } from "./advance-proof-fixture.ts";
export async function runLanding(options) {
  const { tree,target,run,commit,acceptedBase } = options;
  const runnerStart = Date.parse("2026-12-01T12:00:00Z");
  let now = runnerStart;
  console.log("candidate " + tree + " target " + target + " commit " + commit + " base " + acceptedBase);
  const measured = await runLandingInFixture(options, {
    ...liveLandingRunEffects,
    host: () => ({ wallNow: () => now }),
    toolchain: (_tree, env) => ({ node: process.execPath, env }),
    environment: () => null,
    command: () => ({ command: process.execPath, args: [] }),
    candidate: async (_node, request) => {
      const response = { status: 1, signal: null, stdout: "", stderr: "" };
      if (!request.owned.NTS_GATE_STEPS) return response;
      const dir = request.run;
      const retry = readFileSync(join(tree, ${JSON.stringify(subject)}), "utf8").includes("retry memory pressure");
      const retryStep = options.tooling ? "tooling" : "rust-runtime-structure";
      const start = runnerStart + (dir === run ? 150_000 : 240_000);
      now = start + 60_000;
      const rows = request.owned.NTS_GATE_STEPS.split(" ").map(name => {
        const source = name === "tooling" ? options.tooling.files[0] : "tooling/gate/rust-runtime-structure.ts";
        const command = name === "format" ? ["-e", ""] : [join(tree, source)];
        const outcome = spawnSync(process.execPath, command, { cwd: tree, encoding: "utf8" });
        const log = join(dir, name + ".log");
        writeFileSync(log, outcome.stdout + outcome.stderr);
        if (retry && name === retryStep && dir === run) return { name, log, verdict: "INSTRUMENT", instrument: { kind: "memory-pressure" } };
        return { name, log, verdict: outcome.status === 0 ? "PASS" : "FAIL" };
      });
      const red = rows.some(row => row.verdict !== "PASS");
      writeFileSync(join(dir, "summary.json"), JSON.stringify({
        schema: 1, verdict: red ? "red" : "green", identities: { commit, dirty: 0 }, environment: { canonical: true },
        started: new Date(start).toISOString(), wall_s: 60, interrupted: null, scope_execution: true, scope_cleanup: { state: "complete" },
        steps: rows, case_costs: { version: 1, status: "complete", error_count: 0, errors: [],
          steps: Object.fromEntries(rows.map(row => [row.name, { source: dir }])) },
      }));
      if (retry && options.tooling) {
        mkdirSync(join(dir, "costs"));
        writeFileSync(join(dir, "costs", "events.jsonl"), '{}\\n');
        writeFileSync(join(dir, "run-lifecycle.json"), JSON.stringify({ version: 1, events: 0, running: [] }));
      }
      writeFileSync(join(dir, "summary.tsv"), "step\\tverdict\\n" + rows.map(row => row.name + "\\t" + row.verdict).join("\\n"));
      const last = join(dirname(dir), "latest");
      symlinkSync(dir, last + ".fixture");
      renameSync(last + ".fixture", last);
      return { ...response, status: red ? 1 : 0 };
    },
  });
  if (JSON.parse(readFileSync(join(run, "landing.json"), "utf8")).state !== measured.state) {
    throw Error("the runner had not archived its measured verdict");
  }
  advanceProofMain("runner");
  return measured;
}`),
    "tooling/gate/rust-runtime-structure.ts": `import { readFileSync } from "node:fs";
if (readFileSync(${JSON.stringify(diagnostics)}, "utf8") !== ${JSON.stringify(acceptedDiagnostics)}) throw Error("checked discarded inventory");
if (readFileSync(${JSON.stringify(subject)},"utf8").includes("missing declaration")) { console.error("missing reader declaration"); process.exitCode = 1; }\n`,
  }, "accepted proof policy and reader audit");
  const red = s.commit({ [subject]: 'throw Error("candidate tooling: missing declaration");\n' }, "old-base red candidate", tree);
  const green = s.commit({ [subject]: 'console.log("candidate tooling passed");\n' }, "old-base green candidate", tree);
  const proofRuns = (mode: string, commit: string) => readdirSync(runs)
    .filter(name => name.startsWith(`${mode.slice(2)}-${commit.slice(0, 12)}-`)).map(name => join(runs, name));
  const report = (path: string) => JSON.parse(readFileSync(path, "utf8"));
  const gitState = () => [["worktree", "list", "--porcelain"], ["for-each-ref"], ["stash", "list"]].map(args =>
    execFileSync("git", gitArguments(args), { cwd: s.root, env: s.env, encoding: "utf8" }));
  const verify = (commit: string, mode: string, status: number) => {
    const before = gitState();
    const ran = c.run([commit, mode], tree, {}, join(tree, launch));
    assert.equal(ran.status, status, ran.out);
    assert.match(ran.out, /accepted orchestration/);
    assert.match(ran.out, /accepted admission/);
    assert.match(ran.out, new RegExp(`replay of ${commit.slice(0, 12)} onto main ${main.slice(0, 12)}`));
    assert.ok(ran.out.includes(`target ${join(tree, "target")}`), ran.out);
    assert.deepEqual(gitState(), before);
    assert.equal(existsSync(join(c.home,".cache","nts-scratch","1501","dry-run",commit.slice(0,12))), false);
    return ran.out;
  };
  assert.match(verify(green, "--dry-run", 0), /PASS\s+rust-runtime-structure/);
  // The ranked handoff keeps a `--` separator: the scoped child gets its
  // result marker ahead of the caller's arguments, so it still reads one
  // commit and reports its verdict on the scope's pipe.
  const ranked = join(s.dir, "ranked"), launches = join(s.dir, "ranked-launches");
  mkdirSync(ranked);
  writeFileSync(join(ranked, "systemd-run"), `#!/bin/sh
printf '%s\\n' "$*" >> ${JSON.stringify(launches)}
while [ "$1" != "--" ]; do shift; done; shift
FIXTURE_IN_SCOPE=1 exec "$@"
`, { mode: 0o755 });
  for (const mode of ["--dry-run", "--owed-tests"]) {
    rmSync(launches, { force: true });
    const separated = c.run([mode, "--", green], tree, { PATH: `${ranked}:${process.env.PATH!}`, FIXTURE_RANKED: "1" }, join(tree, launch));
    assert.equal(separated.status, 0, separated.out);
    assert.match(separated.out, mode === "--dry-run" ? /PASS\s+rust-runtime-structure/ : /PASS\s+tooling/);
    const [launched, ...again] = readFileSync(launches, "utf8").trim().split("\n");
    assert.deepEqual(again, [], "one ranked launch, and the child ran in it");
    assert.ok(launched!.endsWith(` ${join(tree, launch)} --report-scoped-proof-result ${mode} -- ${green}`), launched!);
  }
  const goTo = (commit: string) => s.git(["reset", "--hard", commit], tree);
  goTo(red);
  assert.match(verify(red, "--dry-run", 1), /FAIL\s+rust-runtime-structure[\s\S]*missing reader declaration/);
  assert.match(verify(red, "--owed-tests", 1), /candidate tooling: missing declaration/);
  goTo(main);
  const current = s.commit({ [subject]: 'console.log("current-base tooling passed");\n' }, "current-base candidate", tree);
  const unchanged = c.run([current,"--dry-run"], tree);
  assert.equal(unchanged.status, 0, unchanged.out);
  assert.ok(unchanged.out.includes(`on current base ${main.slice(0, 12)}`), unchanged.out);
  assert.ok(unchanged.out.includes(`candidate ${tree} target ${join(tree,"target")}`), unchanged.out);
  assert.match(unchanged.out, /PASS\s+rust-runtime-structure/);
  const [currentRun] = proofRuns("--dry-run", current);
  assert.equal(report(join(currentRun!, "landing.json")).state, "green");
  assert.equal(report(join(currentRun!, "summary.json")).verdict, "green");
  assert.equal(readlinkSync(latest), currentRun);

  goTo(main);
  const retried = s.commit({ [subject]: 'console.log("retry memory pressure");\n' }, "current-base tooling with a retry", tree);
  for (const [mode, step] of [["--dry-run", "rust-runtime-structure"], ["--owed-tests", "tooling"]] as const) {
    const ran = c.run([retried, mode], tree);
    assert.equal(ran.status, 0, ran.out);
    assert.match(ran.out, /memory pressure kept .* from measuring/);
    const [run] = proofRuns(mode, retried);
    const summary = report(join(run!, "summary.json"));
    const receipt = report(join(run!, "landing.json"));
    const gate = join(run!, "measurements", "gate");
    assert.equal(summary.verdict, "green");
    assert.equal(receipt.state, "green");
    assert.equal(report(join(gate, "summary.json")).verdict, "red");
    assert.equal(summary.steps.find((row: { name: string }) => row.name === step).attempt, 2);
    assert.deepEqual(summary.steps, receipt.steps);
    assert.equal(summary.case_costs.steps[step].source, join(gate, "attempt-2"));
    assert.deepEqual(summary.attempts.map((row: { summary: string }) => row.summary),
      [join(gate, "summary.json"), join(gate, "attempt-2", "summary.json")]);
    assert.match(readFileSync(join(run!, "summary.tsv"), "utf8"), new RegExp(`^${step}\\tPASS\\t`, "m"));
    assert.deepEqual(report(join(latest, "summary.json")), summary);
  }
  const [owedArchive] = proofRuns("--owed-tests", retried);
  const gate = join(owedArchive!, "measurements", "gate");
  const retrySummary = report(join(gate, "attempt-2", "summary.json"));
  const laterRuns = [330, 360, 390].map(seconds => {
    const later = join(runs, `later-${seconds}`);
    mkdirSync(join(later, "costs"), { recursive: true });
    writeFileSync(join(later, "costs", "events.jsonl"), "{}\n");
    writeFileSync(join(later, "summary.json"), JSON.stringify({ ...retrySummary, started: "2026-12-01T12:00:00Z", wall_s: seconds }));
    writeFileSync(join(later, "run-lifecycle.json"), JSON.stringify({ version: 1, events: 0, running: [] }));
    return later;
  });
  const host = { ...hostObservations(ownMemory(join(s.dir, "retention-host"))), allocatedBytes: () => 4096 };
  const upkeep = pruneRawCosts({ roots: [runs], host, ownership: () => {} });
  for (const later of laterRuns) assert.ok(existsSync(join(later, "costs", "events.jsonl")), `newest three lost raw costs: ${JSON.stringify(upkeep.removed)}`);
  assert.deepEqual(upkeep.removed.map(row => row.run), [owedArchive]);
  const summary = report(join(owedArchive!, "summary.json"));
  assert.equal(report(join(owedArchive!, "landing.json")).wall_s, 300);
  assert.equal(summary.started, "2026-12-01T12:02:30.000Z");
  assert.equal(summary.wall_s, 150);

  goTo(main);
  const inventoryOnly = s.commit({ [diagnostics]: acceptedDiagnostics + "\n" }, "hand-edited inventory", tree);
  for (const mode of ["--dry-run", "--owed-tests"]) {
    const withdrawn = c.run([inventoryOnly, mode], tree);
    assert.equal(withdrawn.status, 1, withdrawn.out);
    assert.match(withdrawn.out, /withdrawn: nothing left after replay; submitted inventory edits were discarded/);
    assert.doesNotMatch(withdrawn.out, /accepted admission|runs now/);
  }
  const mixed = s.commit({ [subject]: 'console.log("current-base source with inventory edit");\n' }, "current-base source change", tree);
  assert.match(verify(mixed, "--dry-run", 0), /PASS\s+rust-runtime-structure/);
  assert.equal(readFileSync(join(tree, diagnostics), "utf8"), acceptedDiagnostics + "\n");

  s.commit({ [subject]: 'console.log("main changed the same line");\n' }, "conflicting main update");
  goTo(red);
  const before = gitState();
  const conflict = c.run([red, "--dry-run"], tree);
  assert.equal(conflict.status, 1, conflict.out);
  assert.match(conflict.out, /conflicts with main .* in tooling\/subject\.test\.ts .*rebase it onto main/);
  assert.doesNotMatch(conflict.out, /accepted admission/);
  assert.deepEqual(gitState(), before);

  for (const mode of ["--dry-run", "--owed-tests"]) {
    for (const phase of ["admission", "selection", "runner"]) {
      const base = s.git(["rev-parse", "HEAD"]);
      goTo(base);
      const submission = s.commit({ [subject]: 'console.log("candidate before main advances");\n' }, "current-base proof", tree);
      s.git(["switch", "-q", "-c", `advance-${phase}${mode}`]);
      const next = s.commit({ "README.md": `New accepted revision at ${phase} in ${mode}\n` }, "advance main during proof");
      s.git(["switch", "-q", "main"]);
      const previousLatest = readlinkSync(latest);
      writeFileSync(advance, JSON.stringify({ base, next, at: phase, previousLatest }));
      const held = c.run([submission, mode], tree);
      assert.equal(held.status, 3, held.out);
      assert.match(held.out, new RegExp(`advanced main at ${phase}`));
      assert.match(held.out, new RegExp(`(?:NOT RUN:|held in).*main moved from ${base.slice(0, 12)} to ${next.slice(0, 12)}`));
      assert.match(held.out, /released admission/);
      assert.doesNotMatch(held.out, /^  (PASS|FAIL)\s|(?:tree checks|owed tooling tests) (?:green|red) in/m);
      if (phase === "admission") assert.doesNotMatch(held.out, /selected fixture candidate/);
      if (phase !== "runner") assert.doesNotMatch(held.out, /^candidate /m);
      assert.equal(s.git(["rev-parse", "HEAD"]), next);
      assert.equal(s.git(["rev-parse", "HEAD"], tree), submission);
      assert.equal(readlinkSync(latest), previousLatest);
      const archives = proofRuns(mode, submission);
      if (phase === "runner") {
        assert.equal(archives.length, 1);
        const [run] = archives;
        const verdict = report(join(run!, "landing.json"));
        assert.equal(verdict.state, "held");
        assert.equal(verdict.run, run);
        assert.deepEqual(verdict.proofMain, { accepted: base, observed: next });
        assert.deepEqual(verdict.steps, []);
        for (const name of ["summary.json", "summary.tsv"]) assert.equal(existsSync(join(run!, name)), false);
        const measurement = join(run!, "measurements", "gate");
        assert.equal(report(join(measurement, "measured-landing.json")).state, "green");
        assert.equal(report(join(measurement, "measured-summary.json")).verdict, "green");
        for (const name of ["landing.json", "summary.json", "summary.tsv"]) assert.equal(existsSync(join(measurement, name)), false);
        assert.equal(existsSync(join(run!, "measurements", "latest")), false);
      } else {
        assert.deepEqual(archives, []);
      }
    }
  }
});
