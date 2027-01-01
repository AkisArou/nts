import { startTestUnit, testUserManager, spawnTestUnit } from "./test-unit.ts";
import {declareOwnMembers,fixedMembersUnitCommand} from './test-cgroup-members.ts';
import {testEnvironmentHandoff,fixtureEnvironment} from "./test-environment.ts";
// Joint CPU and line admission (with-lock.sh): waiting for either holds
// neither, and the payload runs inside the one started job its start
// registered, with the mutex taken at the same start.
//
//   node --test tooling/gate/with-lock.test.ts
//
// Every run here has its own memory reading, line and history
// (test-memory.ts), and its own lock (NTS_MEASUREMENT_LOCK), so neither the
// machine's line nor a live measurement decides it. The commands skip the
// quiet-core wait (--no-quiet-wait): what is tested is the order of the
// start and the lock, not the CPUs' quiet.
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { existsSync, readdirSync, mkdirSync, writeFileSync, readFileSync, unlinkSync, rmdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import {historyFile,writeCostHistory} from "./step-scheduling.ts";
import { lineView, lockLine, WAITERS_DIR } from "./live-admission.ts";
import { admitJob } from "./job-admission.ts";
import { spawnTest, waitFor, TEST_HANG_MS } from "./test-wait.ts";
import { parseLineStatus } from "./admit.ts";
import { newTestScratch } from "./test-scratch.ts";
import { ownMemory } from "./test-memory.ts";
import {gateEnvironment} from './canonical-environment.ts';
import {hostEnvironment} from './host-environment.ts';
import { removable } from "./run-temporary.ts";
import { toolingSliceArgs } from "./tooling-slice.ts";
import { measurementQueue } from "./measurement-admission.ts";
import { contentCacheEnvironment, FIXTURE_ENVIRONMENT } from "./cache-environment.ts";

const WITH_LOCK = fileURLToPath(new URL("./with-lock.sh", import.meta.url));
const ADMIT = fileURLToPath(new URL("./admit.ts", import.meta.url));
const JOBS = pathToFileURL(fileURLToPath(new URL("./job-admission.ts", import.meta.url))).href;
const LINE = pathToFileURL(fileURLToPath(new URL("./live-admission.ts", import.meta.url))).href;
const GiB_KIB = 2 ** 20;

function fixture(t: TestContext, availableKiB = 20 * GiB_KIB) {
  const root = newTestScratch("with-lock"), units: string[] = [];
  const memory = ownMemory(join(root, "memory"), { availableKiB, totalKiB: 32 * GiB_KIB });
  declareOwnMembers(memory,[process.pid]);
  const lock = join(root, "lock.d");
  // A test inside a gate step runs inside the step's job: these runs have their own line.
  const source = fixtureEnvironment(t);
  const env = gateEnvironment(hostEnvironment(source), { run: join(root, "canonical"), standalone: true,
    owned: { ...contentCacheEnvironment(source), [FIXTURE_ENVIRONMENT]: "1", ...memory, NTS_MEASUREMENT_LOCK: lock } }).env;
  t.after(() => {
    for (const unit of units) testUserManager("systemctl", ["stop", unit], { env:fixtureEnvironment(t) });
    removable(root); rmSync(root, { recursive: true, force: true });
  });
  const unitArgs = (command: string[], extra: NodeJS.ProcessEnv = {}) => {
    const unit = `nts-test-with-lock-${randomUUID()}`;
    units.push(unit);
    const setenv = Object.entries({ ...env, ...extra }).filter((pair): pair is [string, string] => pair[1] !== undefined).map(([key, value]) => `--setenv=${key}=${value}`);
    return ["--user", ...toolingSliceArgs(process.env,"agent"), `--unit=${unit}`, "--collect", "--wait", "--pipe", "--quiet",
      "--property=LimitCORE=0", "--property=CPUAffinity=0-3 6-31", `--property=TimeoutStopSec=${TEST_HANG_MS}ms`, ...setenv, ...fixedMembersUnitCommand(command)];
  };
  const withLock = (args: string[], extra: NodeJS.ProcessEnv = {}) =>
    spawnTestUnit(unitArgs(["sh", WITH_LOCK, ...args], extra).slice(1), {}, `with-lock.sh ${args.join(" ")}`);
  return { root, memory, lock, env, withLock, unitArgs };
}

test("outside a started job, a measurement without a key is refused, naming the one way for nts-bench and for an ad-hoc command, and takes no lock", t => {
  const f = fixture(t), ran = join(f.root, "ran");
  const refused = f.withLock(["--wait", "--no-quiet-wait", "sh", "-c", `: > ${JSON.stringify(ran)}`]);
  assert.equal(refused.status, 2, refused.stderr);
  assert.match(refused.stderr, /with-lock: a measurement needs a key for joint memory and CPU admission/);
  assert.match(refused.stderr, /sh tooling\/gate\/with-lock\.sh --wait --key bench-session target\/release\/nts-bench/);
  assert.match(refused.stderr, /sh tooling\/gate\/with-lock\.sh --wait --key perf-<what> taskset -c 4 <command>/);
  assert.deepEqual([existsSync(ran), existsSync(f.lock)], [false, false], "nothing ran, and the lock was never taken");
  assert.deepEqual(lineView(f.memory.NTS_MEMORY_LEDGER),{waiting:[],started:[]}, "nor did anything wait in the line");
  const usage = f.withLock(["--wait", "--key", "perf-nothing"]);
  assert.equal(usage.status, 2);
  assert.match(usage.stderr, /usage: tooling\/gate\/with-lock\.sh \[--wait\] \[--no-quiet-wait\] --key <name> <command>/);
});

test("a fixture, including an empty marker, must name its lock before any admission or payload", t => {
  const f = fixture(t), ran = join(f.root, "ran");
  const before = readdirSync(f.root).sort();
  for (const marker of ["1", ""]) for (const lock of [undefined, ""]) {
    const refused = f.withLock(["--no-quiet-wait", "--key", "perf-private", "touch", ran],
      { [FIXTURE_ENVIRONMENT]: marker, NTS_MEASUREMENT_LOCK: lock });
    assert.equal(refused.status, 2, refused.stderr);
    assert.match(refused.stderr, /with-lock: fixture environment requires an owned NTS_MEASUREMENT_LOCK/);
    assert.equal(refused.stdout, "");
    assert.deepEqual(readdirSync(f.root).sort(), before, "the refusal creates nothing");
    assert.deepEqual([existsSync(ran), existsSync(f.lock), existsSync(f.memory.NTS_MEMORY_LEDGER)], [false, false, false]);
  }
});

test("a session waits in the line without holding the lock: another measurement takes the lock meanwhile, and the session takes it once it starts", async t => {
  // 2.5 GiB available: below the line's 4 GiB start floor.
  const f = fixture(t, 2.5 * GiB_KIB), order = join(f.root, "order");
  const ledger = f.memory.NTS_MEMORY_LEDGER;
  const line = () => lineView(ledger);
  const tickets = measurementQueue(f.lock, ledger);
  const ticketFiles = () => readdirSync(tickets).filter(name => name.endsWith(".json"));
  const args = f.unitArgs(["sh", WITH_LOCK, "--wait", "--no-quiet-wait", "--key", "perf-waiting",
    "sh", "-c", 'echo agent >> "$1"', "sh", order]);
  const session = startTestUnit(args.slice(1), { env: fixtureEnvironment(t) });
  let agentStderr = "";
  session.child.stderr.on("data", (chunk: string) => { agentStderr += chunk; });
  // The start diagnostic only appears after the agent has reported a wait.
  await waitFor("the agent measurement to report its memory wait", () =>
    /memory: measurement perf-waiting: .* waits \(agent\):/.test(agentStderr), { stopped: session.stopped });
  const [agentWaiter] = line().waiting;
  assert.ok(agentWaiter, "the agent has a waiter in the memory line");
  assert.match(agentWaiter.what, /^measurement perf-waiting: sh -c /);
  assert.equal(existsSync(f.lock), false, "the session holds no lock while it waits");
  const [agentTicket] = ticketFiles();
  assert.ok(agentTicket, "the agent has a CPU ticket");

  // Keep memory below the floor until the landing has joined and the agent has
  // yielded its memory waiter to wait behind the landing's CPU ticket.
  const landingArgs = f.unitArgs(["sh", WITH_LOCK, "--wait", "--no-quiet-wait", "--key", "perf-landing",
    "sh", "-c", 'echo landing >> "$1"', "sh", order], { NTS_MEMORY_PRIORITY: "landing" });
  const landing = startTestUnit(landingArgs.slice(1), { env: fixtureEnvironment(t) });
  const waiters = join(ledger, WAITERS_DIR);
  await waitFor("the landing measurement to be the sole memory waiter and the agent to yield to its CPU ticket", () => {
    if (!agentStderr.includes("with-lock: queued for CPUs 4-5 (agent), outside the machine's line")) return false;
    const { waiting } = line();
    const [head] = waiting;
    return waiting.length === 1 && head?.rank === "landing" && head.what.startsWith("measurement perf-landing: ") &&
      !readdirSync(waiters).some(name => name.endsWith(`-${agentWaiter.id}.json`));
  }, { stopped: () => session.stopped() ?? landing.stopped() });
  const queued = ticketFiles();
  assert.ok(queued.length === 2 && queued.includes(agentTicket), "both CPU tickets are still queued");
  ownMemory(join(f.root, "memory"), { availableKiB: 20 * GiB_KIB, totalKiB: 32 * GiB_KIB });

  const landingResult = await landing.ended;
  assert.equal(landingResult.status, 0, landingResult.stderr);
  const sessionResult = await session.ended;
  assert.equal(sessionResult.status, 0, sessionResult.stderr);
  assert.match(sessionResult.stderr, /memory: measurement perf-waiting: .* starts after \d+ s \(agent\)/);
  assert.equal(readFileSync(order, "utf8"), "landing\nagent\n");
  assert.equal(existsSync(f.lock), false, "both measurements released the lock");
  assert.deepEqual(line(), { waiting: [], started: [] });
});

// A benchmark's cases, as host-columns.ts and the layout tools admit: each
// asks admitJob for a start of its own, and says what it was given and what
// the line held while it ran.
const CASES = `const [jobs, line] = process.argv.slice(1);
const { admitJob } = await import(jobs), { lineView } = await import(line);
const cases = [];
for (const name of ["first case", "second case"]) {
  const job = await admitJob({ key: "bench-host-columns", what: name }, { report: () => {} });
  cases.push({ inherited: job.inherited, id: job.id });
  job.release();
  await job.closed;
}
const view = lineView(process.env.NTS_MEMORY_LEDGER);
process.stdout.write(JSON.stringify({ cases, session: process.env.NTS_MACHINE_JOB, cpus: process.env.NTS_BENCH_CPUS,
  started: view.started.map(entry => [entry.id, entry.what, entry.rank]), waiting: view.waiting.length }));`;

test("what a session starts runs inside its started job: its cases wait in the line for nothing", t => {
  const f = fixture(t);
  const ran = f.withLock(["--wait", "--no-quiet-wait", "--key", "bench-session", process.execPath, "--input-type=module", "-e", CASES, JOBS, LINE]);
  assert.equal(ran.status, 0, ran.stderr);
  const seen = JSON.parse(ran.stdout) as { cases: { inherited: boolean; id: string }[]; session: string; cpus: string; started: [string, string, string][]; waiting: number };
  assert.equal(seen.cpus, "4");
  assert.deepEqual(seen.cases, [{ inherited: true, id: seen.session }, { inherited: true, id: seen.session }], "each case ran inside the session's job");
  assert.deepEqual([seen.started.length, seen.started[0]?.[0], seen.waiting], [1, seen.session, 0], "one started job, the session's, and nobody waiting");
  assert.match(seen.started[0]![1], /^measurement bench-session: /);
  assert.equal(seen.started[0]![2], "agent", "a hand-run session waits at an agent's rank");
});

test("a CPU waiter is not in the line, so ordinary work starts beside it; cancellation withdraws its ticket", async t => {
  const f = fixture(t), ran = join(f.root, "ran");
  mkdirSync(f.lock); writeFileSync(join(f.lock, "pid"), String(process.pid));
  const args = f.unitArgs(["sh", WITH_LOCK, "--wait", "--no-quiet-wait", "--key", "perf-held", "touch", ran]);
  const {ended:done,stopped}=startTestUnit(args.slice(1),{env:fixtureEnvironment(t)});
  const tickets = measurementQueue(f.lock, f.memory.NTS_MEMORY_LEDGER);
  await waitFor("CPU ticket", () => existsSync(tickets) && readdirSync(tickets).some(name => name.endsWith(".json")),
    { stopped });
  assert.deepEqual(lineView(f.memory.NTS_MEMORY_LEDGER),{waiting:[],started:[]});
  const ordinary = await admitJob({ key: "ordinary", what: "ordinary work beside a CPU waiter" }, { env: { ...f.memory }, report: () => {} });
  assert.deepEqual(lineView(f.memory.NTS_MEMORY_LEDGER).started.map(entry => entry.what), ["ordinary work beside a CPU waiter"]);
  ordinary.release(); await ordinary.closed;
  assert.equal(existsSync(ran), false);
  testUserManager("systemctl", ["stop", args.find(arg => arg.startsWith("--unit="))!.slice(7)], { env:fixtureEnvironment(t) });
  await done;
  assert.deepEqual(lineView(f.memory.NTS_MEMORY_LEDGER),{waiting:[],started:[]});
  unlinkSync(join(f.lock, "pid")); rmdirSync(f.lock);
  const next = f.withLock(["--no-quiet-wait", "--key", "perf-next", "true"]);
  assert.equal(next.status, 0, next.stderr);
  assert.equal(readdirSync(tickets).filter(name => name.endsWith(".json")).length, 0);
});

test("an abruptly killed CPU waiter vanishes from --status while its ticket file is still there, and the live waiter stays", async t => {
  const f = fixture(t), ledger = f.memory.NTS_MEMORY_LEDGER;
  mkdirSync(f.lock); writeFileSync(join(f.lock, "pid"), String(process.pid));
  const tickets = measurementQueue(f.lock, ledger);
  const status = () => {
    const result = spawnTest(process.execPath, [ADMIT, "--status", "--json"], { env: f.env, encoding: "utf8" });
    assert.equal(result.status, 0, result.stderr);
    return parseLineStatus(result.stdout);
  };
  const waiter = (key: string) => {
    const args = f.unitArgs(["sh", WITH_LOCK, "--wait", "--no-quiet-wait", "--key", key, "true"]);
    return { unit: args.find(arg => arg.startsWith("--unit="))!.slice(7), ...startTestUnit(args.slice(1), { env: fixtureEnvironment(t) }) };
  };
  const live = waiter("perf-live");
  await waitFor("the live CPU waiter", () => status().measurement_waiting.length === 1, { stopped: live.stopped });
  const doomed = waiter("perf-doomed");
  await waitFor("the second CPU waiter", () => status().measurement_waiting.length === 2, { stopped: doomed.stopped });
  const waiting = status().measurement_waiting;
  const victim = waiting.find(job => job.what.startsWith("measurement perf-doomed:")), survivor = waiting.find(job => job.what.startsWith("measurement perf-live:"));
  assert.ok(victim && survivor);
  // Keep the live waiter's next poll from pruning the dead ticket before
  // status reads it. This lock belongs to the fixture's own line.
  const held = { line: lockLine(ledger) };
  await waitFor("the fixture line lock", () => (held.line ??= lockLine(ledger)) !== null, { stopped: live.stopped });
  assert.ok(held.line);
  try {
    testUserManager("systemctl", ["kill", "--signal=SIGKILL", "--kill-whom=all", doomed.unit], { env: fixtureEnvironment(t) });
    assert.notEqual((await doomed.ended).status, 0);
    assert.ok(existsSync(join(tickets, `${victim.id}.json`)), "abrupt death leaves ticket bytes for the liveness check");
    const after = status();
    assert.deepEqual(after.measurement_waiting.map(job => job.id), [survivor.id], "the dead waiter vanishes from status");
    assert.deepEqual(after.started, []);
  } finally { held.line.release(); }
  unlinkSync(join(f.lock, "pid")); rmdirSync(f.lock);
  assert.equal((await live.ended).status, 0);
});

test("CPU tickets retain arrival order within rank", async t => {
  const f = fixture(t), order = join(f.root, "order"), children: ReturnType<typeof startTestUnit>["ended"][] = [];
  mkdirSync(f.lock); writeFileSync(join(f.lock, "pid"), String(process.pid));
  const entries = [["agent-first", "agent"], ["nightly", "full-check"], ["agent-second", "agent"], ["landing", "landing"]];
  for (const [name, priority] of entries) {
    const args = f.unitArgs(["sh", WITH_LOCK, "--wait", "--no-quiet-wait", "--key", "perf-order", process.execPath, "-e",
      "require('node:fs').appendFileSync(process.argv[1],process.argv[2]+'\\n')", order, name], { NTS_MEMORY_PRIORITY: priority });
    const {ended,stopped}=startTestUnit(args.slice(1),{env:fixtureEnvironment(t)});children.push(ended);
    const tickets = measurementQueue(f.lock, f.memory.NTS_MEMORY_LEDGER);
    await waitFor(`ticket ${name}`, () => existsSync(tickets) && readdirSync(tickets).filter(name => name.endsWith(".json")).length === children.length,
      { stopped });
  }
  assert.deepEqual(lineView(f.memory.NTS_MEMORY_LEDGER),{waiting:[],started:[]});
  unlinkSync(join(f.lock, "pid")); rmdirSync(f.lock);
  for (const child of children) assert.equal((await child).status,0);
  assert.deepEqual(readFileSync(order, "utf8").trim().split("\n"), ["landing", "agent-first", "agent-second", "nightly"]);
});

test("a line held by an agent's growth leaves the CPU mutex to a landing, then starts the waiting measurement", async t => {
  const f = fixture(t), marker = join(f.root, "holder"), ran = join(f.root, "ran");
  // The holder was measured at 18 GiB and holds nothing yet: of 20 GiB, it
  // leaves 2 of room for an agent's start, below the floor; a landing counts
  // no agent's growth.
  mkdirSync(f.memory.NTS_GATE_COSTS_DIR, { recursive: true });
  assert.equal(writeCostHistory(historyFile(f.memory), { jobs: [{ key: "big-holder", peak: 18 * 2 ** 30 }] }), undefined);
  const holderArgs = f.unitArgs([process.execPath, ADMIT, "--key", "big-holder", "--", process.execPath, "-e",
    "const fs=require('node:fs');fs.writeFileSync(process.argv[1],'held');fs.watch(process.argv[1],()=>{});", marker]);
  const {ended:holderDone,stopped:holderStopped}=startTestUnit(holderArgs.slice(1),{env:fixtureEnvironment(t)});
  await waitFor("the started holder", () => existsSync(marker), { stopped:holderStopped });
  const args = f.unitArgs(["sh", WITH_LOCK, "--wait", "--no-quiet-wait", "--key", "perf-full", "touch", ran]);
  const {ended:done,stopped}=startTestUnit(args.slice(1),{env:fixtureEnvironment(t)});
  await waitFor("the measurement waiting behind the holder's growth", () => lineView(f.memory.NTS_MEMORY_LEDGER).waiting.length === 1,
    { stopped });
  assert.equal(existsSync(f.lock), false);
  const landing = f.withLock(["--no-quiet-wait", "--key", "perf-landing", "true"], { NTS_MEMORY_PRIORITY: "landing" });
  assert.equal(landing.status, 0, landing.stderr);
  assert.equal(existsSync(ran), false);
  assert.equal(existsSync(f.lock), false);
  testUserManager("systemctl", ["stop", holderArgs.find(arg => arg.startsWith("--unit="))!.slice(7)], { env:fixtureEnvironment(t) });
  await holderDone;
  assert.equal((await done).status,0);
  assert.equal(existsSync(ran), true);
});

test("a genuinely nested measurement uses its owned lock and runs inside its ancestor's job without a second entry", t => {
  const f = fixture(t);
  const body = `const {admitJob} = await import(process.argv[1]);
const {spawnSync} = await import('node:child_process');
const held = await admitJob({key:'parent-job',what:'parent job'},{report:()=>{}});
const run = spawnSync('sh',[process.argv[2],'--no-quiet-wait',process.execPath,'--input-type=module','-e',process.argv[3],process.argv[1],process.argv[5]], {env:{...${testEnvironmentHandoff()},...held.env,NTS_MEASUREMENT_LOCK:process.argv[4]},encoding:'utf8'});
held.release(); await held.closed; process.stdout.write(run.stdout);process.stderr.write(run.stderr);process.exit(run.status??1);`;
  const run = () => spawnTestUnit(f.unitArgs([process.execPath, "--input-type=module", "-e", body, JOBS, WITH_LOCK, CASES, f.lock, LINE]).slice(1));
  mkdirSync(f.lock); writeFileSync(join(f.lock, "pid"), String(process.pid));
  const busy = run();
  assert.equal(busy.status, 75, busy.stderr);
  assert.ok(busy.stderr.includes(`pid ${process.pid} is measuring`), busy.stderr);
  assert.equal(readFileSync(join(f.lock, "pid"), "utf8"), String(process.pid));
  assert.deepEqual(lineView(f.memory.NTS_MEMORY_LEDGER),{waiting:[],started:[]});
  unlinkSync(join(f.lock, "pid")); rmdirSync(f.lock);
  const ran = run();
  assert.equal(ran.status, 0, ran.stderr);
  const seen = JSON.parse(ran.stdout);
  assert.deepEqual(seen.started.map((entry: string[]) => entry[0]), [seen.session], "the parent's entry alone");
  assert.ok(seen.cases.every((entry: { inherited: boolean; id: string }) => entry.inherited && entry.id === seen.session));
});

test("a busy no-wait call preserves its holder and a dead holder is reclaimed before command failure", t => {
  const f = fixture(t);
  mkdirSync(f.lock); writeFileSync(join(f.lock, "pid"), String(process.pid));
  const busy = f.withLock(["--no-quiet-wait", "--key", "perf-busy", "true"]);
  assert.equal(busy.status, 75, busy.stderr);
  assert.equal(readFileSync(join(f.lock, "pid"), "utf8"), String(process.pid));
  assert.deepEqual(lineView(f.memory.NTS_MEMORY_LEDGER),{waiting:[],started:[]});
  writeFileSync(join(f.lock, "pid"), "2147483647");
  const stale = f.withLock(["--no-quiet-wait", "--key", "perf-stale", "sh", "-c", "exit 7"]);
  assert.equal(stale.status, 7, stale.stderr);
  assert.match(stale.stderr, /lock is stale/);
  assert.equal(existsSync(f.lock), false);
});
