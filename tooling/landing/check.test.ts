// The check command's own behaviour: status, withdraw, retry, rerun, the dry
// run, and the refusals it makes before doing anything.
//
//   node --test tooling/landing/check.test.ts
//
// Each command runs in a child with its own HOME (so the landing home and the
// pool are the test's) and only the variables a command needs. The test holds
// the service's lock or supplies its own user manager when submitting.
import { test, type TestContext } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { acquire } from "./lock.ts";
import { Queue } from "./queue.ts";
import { scratchRepo } from "./scratch-repo.ts";
import {landingStatus,reportLandingStatus} from './status.ts';
import {describePool,Pool,PoolRetry,type PoolOptions} from './pool.ts';
import {TreeOwnershipUnavailable} from './tree-users.ts';
import {hostObservations} from '../gate/host-observations.ts';
import { recordServiceEnvironment } from "../gate/service-environment.ts";
import {ownMemory} from '../gate/test-memory.ts';
import { fixture } from './run-fixture.ts';
import { runLanding, type RunOptions } from './run.ts';
import { recordedHost, rerunIn } from './rerun.ts';
import { gitArguments } from '../gate/git-arguments/main.ts';
import { oracleWorkspaceEnvironment } from '../differential/oracle-workspace-fixture.ts';
import { FIXTURE_DEPENDENCY_CACHE } from '../gate/cache-capabilities.ts';
import { fileLockDeadline, lockFileSync } from "../differential/file-lock.ts";
import { spawnTest, waitFor } from "../gate/test-wait.ts";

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
  const submitted = c.run(["HEAD", "--no-wait", ...(failFirst ? ["--alone"] : [])], c.s.root, env);
  assert.equal(submitted.status, 0, submitted.out);
  const [entry] = c.queue.waiting();
  assert.ok(entry);
  assert.equal(entry.alone, failFirst ? "its submitter asked" : undefined);
  assert.match(submitted.out, new RegExp(`queued ${entry.id}`));
  assert.equal(attempts(), 1);
  const listed = JSON.parse(c.run(["status", "--json"]).out);
  assert.equal(listed.waiting[0].id, entry.id);
  assert.equal(listed.waiting[0].alone, entry.alone, "the status says it lands alone, and nothing when it need not");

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

test("--issue says which issue a change is for; a value that is no issue's number queues nothing", t => {
  const { c, env } = cliWithManager(t, false);
  for (const value of ["#901", "0", "901-a", ""]) {
    const refused = c.run(["HEAD", "--no-wait", "--issue", value], c.s.root, env);
    assert.equal(refused.status, 2, refused.out);
    assert.match(refused.out, /--issue takes an issue's number/);
  }
  assert.deepEqual(c.queue.waiting(), []);
  const submitted = c.run(["HEAD", "--no-wait", "--branch", "900-a", "--issue", "901"], c.s.root, env);
  assert.equal(submitted.status, 0, submitted.out);
  assert.deepEqual(c.queue.waiting().map(entry => [entry.branch, entry.issue]), [["900-a", 901]]);
  const [listed] = JSON.parse(c.run(["status", "--json"]).out).waiting;
  assert.deepEqual([listed.branch, listed.issue], ["900-a", 901], "the status gives the issue it was submitted for");
});

test("--after orders a change behind another; one the queue does not know queues nothing, and a second submission adds nothing", t => {
  const { c, env } = cliWithManager(t, false);
  c.s.commit({ "src/first.txt": "first\n" }, "first");
  c.s.commit({ "src/second.txt": "second\n" }, "second");
  const unknown = c.run(["HEAD", "--no-wait", "--after", "HEAD^"], c.s.root, env);
  assert.equal(unknown.status, 2, unknown.out);
  assert.match(unknown.out, /[0-9a-f]{12} is neither queued nor landed/);
  assert.deepEqual(c.queue.waiting(), []);
  for (const args of [["HEAD^"], ["HEAD", "--after", "HEAD^"], ["HEAD", "--after", "HEAD^"], ["HEAD^"]]) {
    const submitted = c.run([...args, "--no-wait"], c.s.root, env);
    assert.equal(submitted.status, 0, submitted.out);
  }
  const [first, second, ...more] = c.queue.waiting();
  assert.deepEqual(more, []);
  assert.deepEqual(second!.after, { id: first!.id, sha: first!.sha });
  assert.equal(JSON.parse(c.run(["status", "--json"]).out).waiting[1].after, first!.id, "the status names it");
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
  // A mode a commit does not take refuses: it must not queue the change instead.
  for (const args of [["HEAD", "--owed-tests"], ["HEAD", "--dry-run", "--step", "tests"]]) {
    const unknown = c.run(args);
    assert.equal(unknown.status, 2, unknown.out);
    assert.match(unknown.out, /a commit does not take --(?:owed-tests|step)[\s\S]*usage: check\.ts/);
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

test("the service takes the recorded host variables itself, whatever its starter holds", t => {
  const c = cli(t), bin = join(c.s.dir, "recorded"), seen = join(bin, "seen");
  mkdirSync(bin);
  // An idle drain asks the user manager; only the recorded PATH reaches this one.
  writeFileSync(join(bin, "systemctl"), `#!/bin/sh\nenv > ${JSON.stringify(seen)}\n`, { mode: 0o755 });
  const variables = { JDK_HOME: "/recorded/jdk", ANDROID_SDK_ROOT: "/recorded/sdk", DEBUGINFOD_URLS: "https://recorded.invalid" };
  const refused = c.run(["serve"]);
  assert.equal(refused.status, 2, refused.out);
  assert.match(refused.out, /refused to start: \S*\/service-environment\.json cannot be read/);
  c.queue.submit(c.s.git(["rev-parse", "HEAD"]));
  assert.match(c.queue.startFailure()!.message, /service-environment\.json cannot be read/, "a waiting change is told why");
  c.queue.withdraw(c.queue.waiting()[0]!.id);
  recordServiceEnvironment(c.landing, { ...c.env, ...variables, PATH: `${bin}:${c.env.PATH}` });
  const starters: Record<string, string>[] = [{}, { JDK_HOME: "/agent/jdk", ANDROID_SDK_ROOT: "/agent/sdk", CC: "/agent/cc" }];
  for (const starter of starters) {
    rmSync(seen, { force: true });
    const served = c.run(["serve"], c.s.root, starter);
    assert.equal(served.status, 0, served.out);
    const held = new Map(readFileSync(seen, "utf8").split("\n").map(line => [line.slice(0, line.indexOf("=")), line.slice(line.indexOf("=") + 1)]));
    for (const [name, value] of Object.entries(variables)) assert.equal(held.get(name), value, served.out);
    assert.equal(held.has("CC"), false, "a host variable the record lacks is not the service's");
  }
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
    const status = await rerunIn(r.f.tree, r.f.tree, id, step, new AbortController().signal, {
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
  await refused(r.id, "dex", new RegExp(`dex was not one of ${r.id}'s steps: build examples outcomes`));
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

test("a dry run prints the steps and their estimate, and neither runs nor queues anything", t => {
  const c = cli(t);
  // The changed tree says which steps it still has, and both sides which tests are slow.
  c.s.commit({ "tooling/gate/step-table.mjs": readFileSync(new URL("../gate/step-table.mjs", import.meta.url), "utf8"),
    "tooling/gate/tooling-slow.json": JSON.stringify({ version: 1, files: [] }) }, "the gate's tables");
  c.s.git(["switch", "-qc", "note"]);
  const sha = c.s.commit({ "docs/note.md": "a note\n" }, "a note");
  const ran = c.run([sha, "--dry-run"]);
  assert.equal(ran.status, 0, ran.out);
  assert.match(ran.out, new RegExp(`${sha.slice(0, 12)} changes 1 path\\(s\\) since`));
  assert.match(ran.out, /old-paths/);
  assert.doesNotMatch(ran.out, /clippy|\btests\b/);
  assert.deepEqual(c.queue.waiting(), []);
});
