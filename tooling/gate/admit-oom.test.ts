// admit.ts's retry of a command the machine's OOM killer took: a kill with no
// memory limit reached runs the command once more, recorded in the line's log
// and shown by --status; a second such kill, or a kill at the command's own
// --memory-max, is never run again. The kills are injected through the test's
// owned observations: the command, on its run, raises the memory events its
// slice's memory.events shows (`resident.defaultFiles`) and then SIGKILLs
// itself, as the kernel's OOM killer would. admit.ts runs in a private unit of
// its own, as a job of an agent's shell does.
//
//   node --test tooling/gate/admit-oom.test.ts
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test, type TestContext } from "node:test";
import { fileURLToPath } from "node:url";
import { generatedJavaScript } from "./generated-javascript.ts";
import { killCause } from "./scopes/step-scope.ts";
import { describeProtection, killSaying, landingProtectionStatus, MACHINE_KILL_RUNS, parseLineStatus, retriesMachineKill, runKill } from "./admit.ts";
import { lineView, LOG_DIR, rankGroup, STARTED_DIR } from "./live-admission.ts";
import { keyPeak } from "./job-admission.ts";
import { hostObservations } from "./host-observations.ts";
import { fixtureEnvironment } from "./test-environment.ts";
import { ownMemory, withoutHanded } from "./test-memory.ts";
import { newTestScratch, testScratch } from "./test-scratch.ts";
import { spawnTestUnit, startTestUnit, testUserManager } from "./test-unit.ts";
import { waitFor } from "./test-wait.ts";
import { measurementQueue } from "./measurement-admission.ts";
import { toolingSliceArgs } from "./tooling-slice.ts";
import { observeTreeProcesses } from "../landing/tree-users.ts";
import { RANK_SLICE, RANK_SLICES } from "./ranks.ts";

const ADMIT = fileURLToPath(new URL("./admit.ts", import.meta.url));
const events = (oomKill: number, oom = 0) => `low 0\nhigh 0\nmax 0\noom ${oom}\noom_kill ${oomKill}\noom_group_kill 0\n`;
const quiet = { "memory.events": events(0), "memory.events.local": "low 0\nhigh 0\nmax 0\noom 0\noom_kill 0\n", "memory.stat": "anon 0\nkernel 0\nshmem 0\nfile 0\n" };

test("the admit status reader names unsupported versions before reading the payload", () => {
  const gibibyte = 2 ** 30;
  const ledger = {
    version: 1, kind: "memory", at: "2026-01-01T00:00:00.000Z",
    ledger: "/home/test/.cache/nts-gate/admission-trial", admission: "live", line: [],
    machine: { total_bytes: 8 * gibibyte, available_bytes: 6 * gibibyte, floor_bytes: 2 * gibibyte },
    pending_bytes: 0, room_bytes: 4 * gibibyte, admitted: [], waiting: [],
    holders: { unavailable: "memory holders: own cgroup / is under no user's systemd manager" },
  };
  assert.throws(() => parseLineStatus(JSON.stringify(ledger)),
    { message: "admit status JSON version 1 is unsupported (expected 15)" });
  assert.throws(() => parseLineStatus(JSON.stringify({ version: 3, kind: "memory" })),
    { message: "admit status JSON version 3 is unsupported (expected 15)" });
});

test("--status names every raised layer on both slices even when the landing kernel reading is zero", t => {
  const home = testScratch(t, "admit-stale-protection"), bytes = 17989369856;
  const landing = rankGroup({ ownCgroup: () => "/fixture-runner" }, "landing");
  const memory = ownMemory(home, {
    resident: { kind: "fixed", defaultBytes: 0, cgroups: { [landing]: 0 } },
  });
  const env = { XDG_RUNTIME_DIR: join(home, "runtime"), XDG_CONFIG_HOME: join(home, "config") };
  const writeDropIn = (unit: string, layer: "runtime" | "persistent", value: number) => {
    const root = layer === "runtime" ? env.XDG_RUNTIME_DIR : env.XDG_CONFIG_HOME;
    const path = join(root, "systemd/user.control", `${unit}.d/50-MemoryLow.conf`);
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, `[Slice]\nMemoryLow=${value}\n`);
    return { unit, layer, where: path, value: String(value) };
  };
  // Neither slice is active in the manager this status reads.
  const managerLow: Record<string, string> = { [RANK_SLICE]: "0", [RANK_SLICES.landing]: "0" };
  const show = (units: readonly string[]) => new Map(units.map(unit => [unit, new Map([["Id", unit], ["MemoryLow", managerLow[unit]!], ["ActiveState", "inactive"], ["ControlGroup", ""]])]));
  const parentRuntime = writeDropIn(RANK_SLICE, "runtime", bytes);
  writeDropIn(RANK_SLICE, "persistent", 0);
  writeDropIn(RANK_SLICES.landing, "runtime", 0);
  const host = hostObservations(memory), status = () => landingProtectionStatus(host, home, env, show);
  assert.deepEqual(status(), { bytes: 0, checking: false, stale: true, unread: null, raised: [parentRuntime] },
    "a raised drop-in with no landing running is stale whatever the landing's kernel reading");
  assert.ok(describeProtection(status()).includes(`runtime drop-in ${parentRuntime.where} (MemoryLow=${bytes})`));
  assert.match(describeProtection(status()), /^  landing protection: raised with no landing running/);

  const childPersistent = writeDropIn(RANK_SLICES.landing, "persistent", bytes);
  managerLow[RANK_SLICE] = String(bytes);
  ownMemory(home, { protection: { default: bytes } });
  const stale = status(), described = describeProtection(stale);
  const kernel = (unit: string, group: string) => ({ unit, layer: "kernel", where: group, value: String(bytes) });
  assert.deepEqual(stale.raised, [{ unit: RANK_SLICE, layer: "manager", where: RANK_SLICE, value: String(bytes) }, parentRuntime,
    kernel(RANK_SLICE, dirname(landing)), childPersistent, kernel(RANK_SLICES.landing, landing)]);
  assert.deepEqual([stale.bytes, stale.stale], [bytes, true]);
  assert.match(described, /16\.8 GiB raised with no landing running/);
  assert.ok(described.includes(`persistent drop-in ${childPersistent.where}`));
  assert.ok(described.includes(`manager ${RANK_SLICE} MemoryLow=${bytes}`));
  assert.match(described, /raised with no landing running, until the landing service, which the line wakes, releases it/);
  const wake = { version: 1, at: "2026-12-13T01:20:02.000Z", by: { pid: 4577, what: "an agent's build" }, outcome: "ready: started nts-landing-check" };
  writeFileSync(join(home, "release-wake.json"), JSON.stringify(wake));
  assert.deepEqual(status().last_wake, wake);
  assert.match(describeProtection(status()), /Last release wake 2026-12-13T01:20:02\.000Z by pid 4577 \(an agent's build\): ready: started nts-landing-check$/);
  rmSync(join(home, "release-wake.json"));
  const packet = memory.NTS_HOST_OBSERVATIONS;
  const saved = readFileSync(packet, "utf8");
  const { protection: _protection, ...withoutProtection } = JSON.parse(readFileSync(packet, "utf8"));
  writeFileSync(packet, JSON.stringify(withoutProtection));
  const unread = status();
  assert.deepEqual([unread.bytes, unread.stale], [null, true], "the layers still name the raise");
  assert.match(describeProtection(unread),
    /^  landing protection: raised with no landing running, until the landing service, which the line wakes, releases it\. Kernel unread: host observation protection is missing/,
    "a stale raise is named as such beside the kernel's read error");
  assert.deepEqual(unread.raised?.slice(1), [parentRuntime, childPersistent], "control files are read independently of the kernel");

  writeFileSync(packet, saved);
  writeFileSync(join(home, "checking.json"), "{}");
  assert.deepEqual(status(), { bytes, checking: true, stale: false, unread: null });
  assert.match(describeProtection(status()), /16\.8 GiB, a landing is checking/);
});

test("only a kill with no limit reached is the machine's, and it runs again once", () => {
  const none = { max: 0, oom: 0, oom_kill: 0, own_oom: 0 };
  assert.equal(runKill(none, { ...none, oom_kill: 1 }, [0, 0], [0, 0]), "machine");
  assert.equal(runKill(none, { ...none, oom_kill: 1, oom: 1, own_oom: 1 }, [0, 0], [0, 0]), "own", "the job's own --memory-max");
  assert.equal(runKill(none, { ...none, oom_kill: 1 }, [0, 0], [0, 1]), "ancestor", "an enclosing limit reached meanwhile");
  assert.equal(runKill({ ...none, oom_kill: 3 }, { ...none, oom_kill: 3 }, [0], [0]), null, "an earlier run's kills are not this run's");
  assert.equal(killCause({ oom: 0, oom_kill: 1, own_oom: 0 }, [0], [0]), "machine");
  assert.equal(MACHINE_KILL_RUNS, 2);
  assert.equal(retriesMachineKill("machine", 1, false, 137), true);
  assert.equal(retriesMachineKill("machine", 1, false, 101), true, "a build whose compiler the machine killed failed by a code");
  assert.equal(retriesMachineKill("machine", 1, false, 0), false, "a command that succeeded keeps its result");
  assert.equal(retriesMachineKill("machine", 2, false, 137), false, "a second machine kill is never run again");
  assert.equal(retriesMachineKill("machine", 1, true, 137), false, "a command being stopped is not run again");
  for (const cause of ["own", "inside", "ancestor", null] as const) assert.equal(retriesMachineKill(cause, 1, false, 137), false, String(cause));
});

test("only a command that ended by SIGKILL is said to be killed; one that ended by a code outlived a process killed inside it", () => {
  const killed = { code: null, signal: "SIGKILL" as const }, exited = (code: number) => ({ code, signal: null });
  assert.match(killSaying("x", "inside", killed, 1, "kept"), /^admit: x was killed by the OOM killer at a memory limit \(inside\); a limit's kill is the command's own/);
  const outlived = killSaying("x", "inside", exited(1), 1, "kept");
  assert.match(outlived, /^admit: x exited 1; a process inside it was killed by the OOM killer at a memory limit \(inside\), which the command outlived/);
  assert.doesNotMatch(outlived, /x was killed/);
  assert.match(killSaying("x", "machine", killed, 1, "again"), /^admit: x was killed by the machine's OOM killer with no memory limit reached \(infrastructure\); it waits its turn and runs once more$/);
  assert.match(killSaying("x", "machine", killed, 2, "last"), /^admit: x was killed by the machine's OOM killer again with no memory limit reached \(infrastructure\); not retried again$/);
  assert.match(killSaying("x", "machine", exited(101), 1, "again"), /^admit: x exited 101 after the machine's OOM killer killed a process inside it with no memory limit reached \(infrastructure\); it waits its turn and runs once more$/);
  assert.match(killSaying("x", "machine", exited(0), 1, "kept"), /^admit: x exited 0 after .*; it succeeded, so it is not run again$/);
});

/**
 * The command admit.ts runs: it counts its runs in `runs`, and on each run
 * listed in `kills` injects its kill -- the slice's memory events raised in
 * the owned observations, at its own limit when `own` -- and SIGKILLs itself.
 */
function command(dir: string, kills: readonly number[], own = false, measured?: { lock: string; pause: boolean }, outlived?: { inside: boolean; exit: number }) {
  const runs = join(dir, "runs"), script = join(dir, "command.mjs");
  writeFileSync(script, generatedJavaScript(`import {appendFileSync,readFileSync,readSync} from 'node:fs';
import {durableRecord} from ${JSON.stringify(new URL("./durable-record.ts", import.meta.url).href)};
const runs=${JSON.stringify(runs)},kills=${JSON.stringify(kills)},own=${own},inside=${outlived?.inside ?? false},exit=${outlived?.exit ?? null};
${measured ? `process.stdout.write('lock owner '+readFileSync(${JSON.stringify(join(measured.lock, "pid"))},'utf8'));` : ""}
appendFileSync(runs,'run\\n');
const run=readFileSync(runs,'utf8').trim().split('\\n').length;
${measured?.pause ? "if(run===1&&readSync(0,Buffer.alloc(1))!==1)throw Error('missing release for first run');" : ""}
if(kills.includes(run)){
  const file=process.env.NTS_HOST_OBSERVATIONS,packet=JSON.parse(readFileSync(file,'utf8'));
  const files=packet.resident.defaultFiles,count=name=>Number(new RegExp('^'+name+' (\\\\d+)$','m').exec(files['memory.events'])[1]);
  files['memory.events']=${JSON.stringify(events(0))}.replace('oom_kill 0','oom_kill '+(count('oom_kill')+1)).replace(/^oom 0$/m,'oom '+(count('oom')+(own||inside?1:0)));
  if(own)files['memory.events.local']=files['memory.events.local'].replace(/^oom \\d+$/m,'oom '+run);
  durableRecord(file,packet);
  if(exit!==null)process.exit(exit);
  process.kill(process.pid,'SIGKILL');
}
`));
  return { script, runs: () => existsSync(runs) ? readFileSync(runs, "utf8").trim().split("\n").length : 0 };
}

function unitArgs(unit: string, env: NodeJS.ProcessEnv, command: readonly string[]) {
  return [...toolingSliceArgs(env, "agent"), `--unit=${unit}`, "--collect", "--wait", "--pipe", "--quiet",
    "-p", "LimitCORE=0", "-p", "CPUAffinity=0-3 6-31",
    ...Object.entries(env).filter((row): row is [string, string] => row[1] !== undefined).map(([name, value]) => `--setenv=${name}=${value}`),
    ...command];
}

function lineRecords(ledger: string) {
  const log = join(ledger, LOG_DIR);
  return existsSync(log) ? readdirSync(log).flatMap(day => readFileSync(join(log, day), "utf8").trim().split("\n").filter(Boolean).map(line => JSON.parse(line))) : [];
}

/** admit.ts in a private unit, with the test's own line and observations; its status, stdout and stderr. */
function admitInUnit(t: TestContext, root: string, kills: readonly number[], own = false, lock?: string, outlived?: { inside: boolean; exit: number }) {
  const memory = ownMemory(join(root, "memory"), { resident: { kind: "fixed", defaultBytes: 0, defaultFiles: { ...quiet } } });
  const env = withoutHanded(fixtureEnvironment(t, memory));
  const job = command(root, kills, own, lock ? { lock, pause: false } : undefined, outlived), unit = `nts-1147-admit-oom-${randomUUID().slice(0, 8)}`;
  t.after(() => { testUserManager("systemctl", ["stop", `${unit}.service`], { env }); });
  const result = spawnTestUnit(unitArgs(unit, env, [process.execPath, ADMIT, "--key", "oom-probe", "--what", "an OOM probe",
    ...(lock ? ["--measurement-lock", lock, "--measurement-no-quiet"] : []), "--", process.execPath, job.script]), { env });
  const records = lineRecords(memory.NTS_MEMORY_LEDGER);
  return { result, output: result.stdout + result.stderr, runs: job.runs(), retries: records.filter(row => row.kind === "oom-retry"), env };
}

test("an injected machine OOM kill of a job's scope runs it once more, recorded, and --status shows it", t => {
  const root = testScratch(t, "admit-oom-retry");
  const ran = admitInUnit(t, root, [1]);
  assert.equal(ran.result.status, 0, ran.output);
  assert.equal(ran.runs, 2, "killed once, run again, and the second run completed");
  assert.match(ran.output, /killed by the machine's OOM killer with no memory limit reached \(infrastructure\); it waits its turn and runs once more/);
  assert.deepEqual(ran.retries.map(row => [row.kind, row.key, row.run, row.retried, row.status]), [["oom-retry", "oom-probe", 1, true, 137]]);
  const status = spawnTestUnit([...toolingSliceArgs(ran.env, "agent"), `--unit=nts-1147-admit-status-${randomUUID().slice(0, 8)}`, "--collect", "--wait", "--pipe", "--quiet",
    ...Object.entries(ran.env).filter((row): row is [string, string] => row[1] !== undefined).map(([name, value]) => `--setenv=${name}=${value}`),
    process.execPath, ADMIT, "--status", "--json"], { env: ran.env });
  assert.equal(status.status, 0, status.stdout + status.stderr);
  const shown = parseLineStatus(status.stdout);
  assert.equal(shown.version, 15, "admit status JSON version");
  assert.deepEqual(Object.keys(shown).sort(), [
    "at", "disk_waiting", "holders", "impossible_peaks", "kind", "landing_protection", "line", "line_dir", "machine", "measurement_waiting", "oom_retries", "started", "version",
  ], "admit status JSON version 12 fields");
  assert.deepEqual(shown.oom_retries.map(row => [row.key, row.retried]), [["oom-probe", true]], "the retry is visible in --status");
  assert.deepEqual([shown.started, shown.line], [[], []], "nothing of the job is left in the line or the register");
});

test("a machine kill inside a command that then succeeds is not run again, and none is recorded as a retry", t => {
  const root = testScratch(t, "admit-oom-outlived");
  const ran = admitInUnit(t, root, [1], false, undefined, { inside: false, exit: 0 });
  assert.equal(ran.result.status, 0, ran.output);
  assert.equal(ran.runs, 1, "the command's own success stands");
  assert.deepEqual(ran.retries, []);
  assert.match(ran.output, /exited 0 after the machine's OOM killer killed a process inside it with no memory limit reached \(infrastructure\); it succeeded, so it is not run again/);
});

test("a command that fails by a code after a test's capped fixture inside it was killed keeps its exit, and is not said to have been killed", t => {
  const root = testScratch(t, "admit-oom-inside");
  const ran = admitInUnit(t, root, [1], false, undefined, { inside: true, exit: 1 });
  assert.equal(ran.result.status, 1, ran.output);
  assert.equal(ran.runs, 1);
  assert.deepEqual(ran.retries, []);
  assert.match(ran.output, /an OOM probe exited 1; a process inside it was killed by the OOM killer at a memory limit \(inside\), which the command outlived/);
  assert.doesNotMatch(ran.output, /an OOM probe was killed/);
});

test("a second machine kill of a measurement keeps the command's status and releases its lock", t => {
  const root = testScratch(t, "admit-oom-twice");
  const lock = join(root, "lock.d"), ran = admitInUnit(t, root, [1, 2], false, lock);
  assert.equal(ran.result.status, 137, ran.output);
  assert.equal(ran.runs, 2, "one retry, no more");
  assert.equal(existsSync(lock), false);
  assert.match(ran.output, /killed by the machine's OOM killer again with no memory limit reached \(infrastructure\); not retried again/);
  assert.deepEqual(ran.retries.map(row => [row.run, row.retried]), [[1, true], [2, false]]);
});

const LATE_PEAK = 128 * 2 ** 20;

function measuredRetry(t: TestContext, holdSampler = false) {
  const root = newTestScratch("measured-oom-retry"), lock = join(root, "lock.d");
  const memoryDir = join(root, "memory"), stat = join(root, "cpu-stat"), sampled = join(root, "sampled");
  const samplerStopping = join(root, "sampler-stopping"), samplerRelease = join(root, "sampler-release");
  const samplerReceipt = join(root, "sampler-receipt");
  const room = (available: boolean, now = 0) => ownMemory(memoryDir, {
    availableKiB: available ? 20 * 2 ** 20 : 2 * 2 ** 20, wallClock: { kind: "fixed", now },
  });
  const memory = ownMemory(memoryDir, { availableKiB: 2 * 2 ** 20, resident: { kind: "fixed", defaultBytes: 0, defaultFiles: { ...quiet } } });
  const env = withoutHanded(fixtureEnvironment(t, memory)), units = new Map<string, ReturnType<typeof startTestUnit>>();
  writeFileSync(samplerRelease, "");
  const finishSample = () => writeFileSync(samplerRelease, "publish");
  t.after(async () => {
    try {
      finishSample();
      for (const [unit, child] of units) {
        testUserManager("systemctl", ["stop", `${unit}.service`], { env });
        await child.ended;
      }
    } finally { rmSync(root, { recursive: true, force: true }); }
  });
  const start = (key: string, flags: readonly string[], payload: readonly string[], node: readonly string[] = []) => {
    const unit = `nts-1378-${key}-${randomUUID().slice(0, 8)}`;
    const child = startTestUnit(unitArgs(unit, env, [process.execPath, ...node, ADMIT,
      "--key", key, "--what", key, ...flags, "--", ...payload]), { env, stdin: "pipe" });
    units.set(unit, child);
    return child;
  };
  // Keep the quiet admission in the real measurement route. Its counters
  // and readiness are fixture-owned, so the real reserved CPUs cannot decide it.
  const cpu = (userTicks: number | null) => {
    writeFileSync(`${stat}.next`, userTicks === null ? "" : `cpu4 ${userTicks} 0 0 100 0 0 0 0\ncpu5 0 0 0 100 0 0 0 0\n`);
    renameSync(`${stat}.next`, stat);
  };
  const preload = join(root, "quiet.mjs");
  writeFileSync(preload, generatedJavaScript(`import * as fs from 'node:fs';
import {registerHooks} from 'node:module';
import {mock} from 'node:test';
import {durableRecord} from ${JSON.stringify(new URL("./durable-record.ts", import.meta.url).href)};
import {QuietWindow} from ${JSON.stringify(new URL("./measurement.ts", import.meta.url).href)};
import {samplePeak as realSamplePeak} from ${JSON.stringify(new URL("./job-admission.ts", import.meta.url).href)};
import {readStarted,writeSampledPeak} from ${JSON.stringify(new URL("./live-admission.ts", import.meta.url).href)};
export * from 'node:fs';
export * from ${JSON.stringify(new URL("./job-admission.ts", import.meta.url).href)};
const sampled=${JSON.stringify(sampled)};
const observe=text=>{
  fs.writeFileSync(sampled+'.next',text);
  fs.renameSync(sampled+'.next',sampled);
};
export function readFileSync(file,...args){
  if(file===${JSON.stringify(join(lock, "pid"))}){
    const owner=fs.readFileSync(file,...args);
    observe('mutex owned by '+owner);
    return owner;
  }
  if(file.startsWith(${JSON.stringify(root + "/")}))return fs.readFileSync(file,...args);
  // The quiet sampler is this owner's only read outside its fixture line and lock.
  const counters=fs.readFileSync(${JSON.stringify(stat)},'utf8');
  observe(counters);
  return counters;
}
let first=${holdSampler};
export function samplePeak(measure,key,env,report,publish){
  const sampler=realSamplePeak(measure,key,env,report,publish);
  if(!first)return sampler;
  first=false;
  // Schedule one last sample after the parent asks to stop, before the drain completes.
  let peak=0,settle;
  const publication=new Promise(done=>{settle=done;});
  const release=${JSON.stringify(samplerRelease)};
  const receipt=${JSON.stringify(samplerReceipt)};
  return {
    current:()=>Math.max(peak,sampler.current()),
    closed:Promise.all([sampler.closed,publication]).then(()=>{}),
    stop(){
      const current=sampler.stop();
      const publishPeak=()=>{
        if(!fs.readFileSync(release,'utf8'))return;
        watcher.close();
        const registered=readStarted(publish.dir).some(row=>row.id===publish.id);
        const locked=fs.existsSync(${JSON.stringify(join(lock, "pid"))});
        peak=${LATE_PEAK};
        writeSampledPeak(publish.dir,publish.id,peak);
        durableRecord(receipt,{registered,locked});
        settle();
      };
      const watcher=fs.watch(release,publishPeak);
      publishPeak();
      fs.writeFileSync(${JSON.stringify(samplerStopping)},'stop requested');
      return current;
    },
  };
}
registerHooks({resolve(specifier,context,next){
  if(specifier==='node:fs'&&context.parentURL===${JSON.stringify(new URL("./measurement-admission.ts", import.meta.url).href)})
    return {url:import.meta.url,shortCircuit:true};
  if(specifier==='./job-admission.ts'&&context.parentURL===${JSON.stringify(new URL("./admit.ts", import.meta.url).href)})
    return {url:import.meta.url,shortCircuit:true};
  return next(specifier,context);
}});
mock.method(QuietWindow.prototype,'sample',(_at,ticks)=>ticks.get(4).program===0);
`));
  cpu(0);
  const job = command(root, [1], false, { lock, pause: true });
  const session = start("oom-measurement", ["--measurement-lock", lock, "--measurement-wait"], [process.execPath, job.script],
    ["--import", preload]);
  const ledger = memory.NTS_MEMORY_LEDGER, tickets = measurementQueue(lock, ledger);
  return { lock, sampled, room, cpu, job, session, start, ledger, tickets, env, samplerStopping, samplerReceipt, finishSample };
}

test("a measured OOM retry lets another measurement run and rejoins both queues", async t => {
  const f = measuredRetry(t, true), line = () => lineView(f.ledger);
  const { session, lock, tickets } = f;
  await waitFor("the original memory waiter", () => line().waiting.length === 1, { stopped: session.stopped });
  const [original] = line().waiting, [firstTicket] = readdirSync(tickets);
  assert.ok(original && firstTicket);
  f.room(true);
  await waitFor("the first command under the lock", () => f.job.runs() === 1, { stopped: session.stopped });
  assert.equal(readFileSync(join(lock, "pid"), "utf8").trim(), String(original.pid));
  assert.deepEqual(readdirSync(tickets), []);

  f.room(false, 1000);
  const later = f.start("later-job", [], ["/usr/bin/true"]);
  await waitFor("the later memory waiter", () => line().waiting.some(row => row.what === "later-job"), { stopped: later.stopped });
  assert.equal(line().waiting[0]?.arrived, 1000);
  // admitLive timestamps a retry before it checks the quiet gate.
  f.room(false, 2000);
  f.cpu(1);
  session.child.stdin!.end("kill");
  await waitFor("the first sampler's stop request", () => existsSync(f.samplerStopping), { stopped: session.stopped });
  f.finishSample();
  await waitFor("the killed command to leave the register", () => line().started.length === 0, { stopped: session.stopped });
  const observation = () => readFileSync(f.sampled, "utf8").trim();
  await waitFor("the retry's CPU admission observation", () => /^(cpu4 1 |mutex owned by )/.test(observation()), { stopped: session.stopped });
  const [retry] = lineRecords(f.ledger).filter(row => row.kind === "oom-retry");
  assert.deepEqual([retry?.retried, retry?.status], [true, 137]);
  assert.equal(f.job.runs(), 1);
  assert.equal(existsSync(lock), false, `the mutex must be free between commands (retry observed ${observation()})`);
  await waitFor("publication of the first sampler's final peak", () => existsSync(f.samplerReceipt), { stopped: session.stopped });
  assert.deepEqual(JSON.parse(readFileSync(f.samplerReceipt, "utf8")), { registered: true, locked: true },
    "the first sampler publishes its final peak before the started entry and mutex are released");
  assert.deepEqual(readdirSync(join(f.ledger, STARTED_DIR)), [], "retirement removes the final sample with the started entry");
  const { users, unreadable } = observeTreeProcesses([lock], { pids: [original.pid] });
  assert.deepEqual(unreadable, []);
  assert.deepEqual(users, [], "no lock fd remains open");
  assert.match(observation(), /^cpu4 1 /, "the retry has sampled the busy CPUs before running again");
  const [retryTicket] = readdirSync(tickets);
  assert.ok(retryTicket && retryTicket !== firstTicket, "the retry has a fresh CPU ticket");
  assert.deepEqual(line().waiting.map(row => row.what), ["later-job"], "the retry stays outside the memory line while the CPUs are busy");

  f.cpu(0);
  await waitFor("the retry to rejoin the memory line", () => line().waiting.length === 2, { stopped: session.stopped });
  assert.deepEqual(line().waiting.map(row => row.what), ["oom-measurement", "later-job"]);
  assert.equal(line().waiting[0]?.arrived, original.arrived, "the retry retains its first memory arrival");
  assert.equal(existsSync(lock), false, "the retry still waits for memory without the mutex");

  f.cpu(1);
  await waitFor("the retry to leave the memory line while CPUs are busy again", () => line().waiting.length === 1, { stopped: session.stopped });
  const next = f.start("other-measurement", ["--priority", "culprit-search", "--measurement-lock", lock, "--measurement-wait", "--measurement-no-quiet"],
    ["/usr/bin/test", "-f", join(lock, "pid")]);
  await waitFor("the other measurement's memory waiter", () => line().waiting.some(row => row.what === "other-measurement"), { stopped: next.stopped });
  f.room(true, 2000);
  const other = await next.ended;
  assert.equal(other.status, 0, other.stderr);
  assert.equal(f.job.runs(), 1, "the other command acquired the lock while the retry still awaited quiet");
  assert.equal(existsSync(lock), false);

  f.cpu(0);
  const done = await session.ended;
  assert.equal(done.status, 0, done.stderr);
  assert.equal((await later.ended).status, 0);
  assert.equal(f.job.runs(), 2);
  assert.deepEqual(done.stdout.trim().split("\n"), [`lock owner ${original.pid}`, `lock owner ${original.pid}`]);
  assert.equal(existsSync(lock), false);
  assert.deepEqual(readdirSync(tickets), []);
  assert.deepEqual(line(), { waiting: [], started: [] });
  assert.equal(keyPeak("oom-measurement", f.env, hostObservations(f.env)), LATE_PEAK, "the first sampler's final peak reaches history");
  assert.deepEqual(lineRecords(f.ledger).filter(row => row.kind === "start").map(row => row.key).sort(),
    ["later-job", "oom-measurement", "oom-measurement", "other-measurement"]);
});

test("a failed measurement re-admission names its failure and keeps the killed command's status", async t => {
  const f = measuredRetry(t);
  f.room(true);
  await waitFor("the first command", () => f.job.runs() === 1, { stopped: f.session.stopped });
  f.cpu(null);
  f.session.child.stdin!.end("kill");
  const done = await f.session.ended;
  assert.equal(done.status, 137, done.stderr);
  assert.match(done.stderr, /cannot re-admit after a machine OOM kill: Error: \/proc\/stat does not name reserved CPUs 4-5/);
  assert.equal(f.job.runs(), 1);
  assert.equal(existsSync(f.lock), false);
  assert.deepEqual(readdirSync(f.tickets), []);
  assert.deepEqual(lineView(f.ledger), { waiting: [], started: [] });
});

test("a kill at the job's own memory limit is its own failure: never run again, and no retry recorded", t => {
  const root = testScratch(t, "admit-oom-own");
  const ran = admitInUnit(t, root, [1], true);
  assert.equal(ran.result.status, 137, ran.output);
  assert.equal(ran.runs, 1);
  assert.deepEqual(ran.retries, []);
  assert.match(ran.output, /killed by the OOM killer at a memory limit \(own\)/);
  assert.doesNotMatch(ran.output, /runs once more/);
});

// The kernel control: no injected events. A command that outgrows its own
// --memory-max is killed by the kernel in admit.ts's real layout (the limit on
// the job's slice, the command in a scope inside it), and the slice's own
// memory.events and memory.events.local, read live, name the kill its own.
test("a real command killed at its own --memory-max is its own failure: never run again, and no retry recorded", t => {
  const root = testScratch(t, "admit-oom-kernel");
  const memory = ownMemory(join(root, "memory"), { resident: { kind: "live" } });
  const env = withoutHanded(fixtureEnvironment(t, memory)), unit = `nts-1147-admit-kernel-${randomUUID().slice(0, 8)}`;
  const runs = join(root, "runs"), script = join(root, "grow.mjs");
  // Each run says so, then touches 512 MiB in 16 MiB blocks it keeps.
  writeFileSync(script, generatedJavaScript(`import {appendFileSync} from 'node:fs';
appendFileSync(${JSON.stringify(runs)},'run\\n');
const kept=[];for(let i=0;i<32;i++)kept.push(Buffer.alloc(16*2**20,1));
process.stdout.write('grew past its limit: '+kept.length+'\\n');
`));
  t.after(() => { testUserManager("systemctl", ["stop", `${unit}.service`], { env }); });
  const result = spawnTestUnit([...toolingSliceArgs(env, "agent"), `--unit=${unit}`, "--collect", "--wait", "--pipe", "--quiet",
    "-p", "LimitCORE=0", "-p", "CPUAffinity=0-3 6-31",
    ...Object.entries(env).filter((row): row is [string, string] => row[1] !== undefined).map(([name, value]) => `--setenv=${name}=${value}`),
    process.execPath, ADMIT, "--key", "oom-probe", "--what", "a real OOM probe", "--memory-max", "128M", "--", process.execPath, script], { env });
  const output = result.stdout + result.stderr;
  const log = join(memory.NTS_MEMORY_LEDGER, LOG_DIR);
  const records = existsSync(log) ? readdirSync(log).flatMap(day => readFileSync(join(log, day), "utf8").trim().split("\n").map(line => JSON.parse(line))) : [];
  assert.equal(result.status, 137, output);
  assert.doesNotMatch(output, /grew past its limit/, "the kernel stopped it before it held what it asked for");
  assert.equal(readFileSync(runs, "utf8").trim().split("\n").length, 1, "run once");
  assert.deepEqual(records.filter(row => row.kind === "oom-retry"), [], "its own limit's kill is not the machine's");
  assert.match(output, /killed by the OOM killer at a memory limit \(own\); a limit's kill is the command's own/, "the slice's live events name the kill its own");
  assert.doesNotMatch(output, /runs once more|infrastructure/);
});

// The eviction control: the line's watch, in admit.ts's own process, sees the
// owned available memory fall below the mark, kills the running command's
// real scope by its unit name, and admit.ts runs the command again in its
// first place, recorded as evicted, never as an OOM retry or a failure.
test("an evicted command's scope is killed by name and the command runs again, recorded as evicted", async t => {
  const root = testScratch(t, "admit-evicted"), memoryDir = join(root, "memory"), runs = join(root, "runs"), script = join(root, "evicted.mjs");
  const resident = { kind: "fixed" as const, defaultBytes: 0, defaultFiles: { ...quiet } };
  const memory = ownMemory(memoryDir, { availableKiB: 20 * 2 ** 20, resident });
  const env = withoutHanded(fixtureEnvironment(t, memory)), unit = `nts-1864-admit-evict-${randomUUID().slice(0, 8)}`;
  // The first run holds until it is stopped; the second completes.
  // A watch on its own scratch keeps the first run live with no timer.
  writeFileSync(script, generatedJavaScript(`import {appendFileSync,readFileSync,watch} from 'node:fs';
appendFileSync(${JSON.stringify(runs)},'run\\n');
if(readFileSync(${JSON.stringify(runs)},'utf8').trim().split('\\n').length===1)watch(${JSON.stringify(root)},()=>{});
`));
  const ranTimes = () => existsSync(runs) ? readFileSync(runs, "utf8").trim().split("\n").length : 0;
  const session = startTestUnit(unitArgs(unit, env, [process.execPath, ADMIT, "--key", "evict-probe", "--what", "an eviction probe", "--", process.execPath, script]), { env });
  t.after(async () => { testUserManager("systemctl", ["stop", `${unit}.service`], { env }); await session.ended.catch(() => {}); });
  await waitFor("the first run", () => ranTimes() === 1, { stopped: session.stopped });
  ownMemory(memoryDir, { availableKiB: 2 ** 20, resident });
  await waitFor("its eviction", () => lineRecords(memory.NTS_MEMORY_LEDGER).some(row => row.kind === "evicted"), { stopped: session.stopped });
  ownMemory(memoryDir, { availableKiB: 20 * 2 ** 20, resident });
  const done = await session.ended;
  const output = done.stdout + done.stderr, records = lineRecords(memory.NTS_MEMORY_LEDGER);
  assert.equal(done.status, 0, output);
  assert.equal(ranTimes(), 2, "evicted once, run again, and the second run completed");
  assert.match(output, /was evicted to free memory \(1 of 2\); it waits its turn and runs again/);
  const evicted = records.filter(row => row.kind === "evicted");
  assert.deepEqual(evicted.map(row => [row.key, row.rank, row.evictions]), [["evict-probe", "agent", 0]]);
  assert.match(evicted[0].scope, /^nts-job-[\w-]+\.scope$/);
  assert.deepEqual(records.filter(row => row.kind === "oom-retry"), [], "an eviction is no OOM kill");
  const starts = records.filter(row => row.kind === "start");
  assert.equal(starts.length, 2);
  assert.deepEqual(lineView(memory.NTS_MEMORY_LEDGER), { waiting: [], started: [] });
});

// The same with a unit the command started beside its scope, in the job's
// slice, as a gate run's steps and workers are: the eviction kills the slice
// whole, the slice empties, and the command runs again. On 12-29 two jobs
// whose gate steps survived the kill of their scope were not run again.
test("an evicted command's slice is killed whole, a unit beside its scope with it, and the command runs again", async t => {
  const root = testScratch(t, "admit-evicted-slice"), memoryDir = join(root, "memory"), runs = join(root, "runs");
  const script = join(root, "evicted.mjs"), holder = join(root, "holder.mjs");
  const resident = { kind: "fixed" as const, defaultBytes: 0, defaultFiles: { ...quiet } };
  const memory = ownMemory(memoryDir, { availableKiB: 20 * 2 ** 20, resident });
  const env = withoutHanded(fixtureEnvironment(t, memory)), id = randomUUID().slice(0, 8), unit = `nts-1864-admit-evict-slice-${id}`;
  writeFileSync(script, generatedJavaScript(`import {appendFileSync,readFileSync,watch} from 'node:fs';
appendFileSync(${JSON.stringify(runs)},'run\\n');
if(readFileSync(${JSON.stringify(runs)},'utf8').trim().split('\\n').length===1)watch(${JSON.stringify(root)},()=>{});
`));
  // A step's unit: it holds until it is killed, with no timer.
  writeFileSync(holder, generatedJavaScript(`import {watch} from 'node:fs';
watch(${JSON.stringify(root)},()=>{});
`));
  const ranTimes = () => existsSync(runs) ? readFileSync(runs, "utf8").trim().split("\n").length : 0;
  const session = startTestUnit(unitArgs(unit, env, [process.execPath, ADMIT, "--key", "evict-probe", "--what", "an eviction probe", "--", process.execPath, script]), { env });
  t.after(async () => { testUserManager("systemctl", ["stop", `${unit}.service`], { env }); await session.ended.catch(() => {}); });
  await waitFor("the first run", () => ranTimes() === 1, { stopped: session.stopped });
  const slice = lineView(memory.NTS_MEMORY_LEDGER).started[0]?.evictable?.slice;
  assert.match(slice ?? "", /^nts-[a-z0-9-]+\.slice$/, "the job's entry names its slice");
  const step = startTestUnit([`--slice=${slice}`, `--unit=nts-1864-admit-evict-step-${id}`, "--collect", "--quiet", process.execPath, holder], { env });
  t.after(async () => { testUserManager("systemctl", ["stop", `nts-1864-admit-evict-step-${id}.service`], { env }); await step.ended.catch(() => {}); });
  ownMemory(memoryDir, { availableKiB: 2 ** 20, resident });
  await waitFor("its eviction", () => lineRecords(memory.NTS_MEMORY_LEDGER).some(row => row.kind === "evicted"), { stopped: session.stopped });
  ownMemory(memoryDir, { availableKiB: 20 * 2 ** 20, resident });
  const done = await session.ended;
  const output = done.stdout + done.stderr, records = lineRecords(memory.NTS_MEMORY_LEDGER);
  assert.equal(done.status, 0, output);
  assert.doesNotMatch(output, /did not empty/);
  assert.equal(ranTimes(), 2, "evicted once, its slice emptied, run again, and the second run completed");
  assert.deepEqual(records.filter(row => row.kind === "evicted").map(row => row.slice), [slice], "the slice was killed by its name");
  await step.ended.catch(() => {});
  assert.equal(testUserManager("systemctl", ["is-active", `nts-1864-admit-evict-step-${id}.service`], { env }).stdout.trim() === "active", false, "the unit beside the scope went with the slice");
});

// After EVICTIONS_MAX evictions the command is not evicted again until it
// ends: a third short spell finds nothing evictable, logs that once, and the
// third run completes.
test("a command evicted twice is not evicted a third time, and completes", async t => {
  const root = testScratch(t, "admit-evicted-twice"), memoryDir = join(root, "memory"), runs = join(root, "runs"), release = join(root, "release");
  const script = join(root, "evicted.mjs"), resident = { kind: "fixed" as const, defaultBytes: 0, defaultFiles: { ...quiet } };
  const memory = ownMemory(memoryDir, { availableKiB: 20 * 2 ** 20, resident });
  const env = withoutHanded(fixtureEnvironment(t, memory)), unit = `nts-1864-admit-evict2-${randomUUID().slice(0, 8)}`;
  // Every run holds until it is stopped or released: the release file's
  // creation in the watched scratch ends it.
  writeFileSync(script, generatedJavaScript(`import {appendFileSync,existsSync,watch} from 'node:fs';
appendFileSync(${JSON.stringify(runs)},'run\\n');
const released=()=>{if(existsSync(${JSON.stringify(release)}))process.exit(0);};
watch(${JSON.stringify(root)},released);released();
`));
  const ranTimes = () => existsSync(runs) ? readFileSync(runs, "utf8").trim().split("\n").length : 0;
  const recorded = (kind: string) => lineRecords(memory.NTS_MEMORY_LEDGER).filter(row => row.kind === kind).length;
  const session = startTestUnit(unitArgs(unit, env, [process.execPath, ADMIT, "--key", "evict-probe", "--what", "an eviction probe", "--", process.execPath, script]), { env });
  t.after(async () => { testUserManager("systemctl", ["stop", `${unit}.service`], { env }); await session.ended.catch(() => {}); });
  for (const run of [1, 2]) {
    await waitFor(`run ${run}`, () => ranTimes() === run, { stopped: session.stopped });
    ownMemory(memoryDir, { availableKiB: 2 ** 20, resident });
    await waitFor(`eviction ${run}`, () => recorded("evicted") === run, { stopped: session.stopped });
    ownMemory(memoryDir, { availableKiB: 20 * 2 ** 20, resident });
  }
  await waitFor("run 3", () => ranTimes() === 3, { stopped: session.stopped });
  ownMemory(memoryDir, { availableKiB: 2 ** 20, resident });
  await waitFor("a due eviction with nothing evictable", () => recorded("evict-skipped") === 1, { stopped: session.stopped });
  ownMemory(memoryDir, { availableKiB: 20 * 2 ** 20, resident });
  writeFileSync(release, "");
  const done = await session.ended;
  const output = done.stdout + done.stderr, records = lineRecords(memory.NTS_MEMORY_LEDGER);
  assert.equal(done.status, 0, output);
  assert.equal(ranTimes(), 3);
  assert.deepEqual(records.filter(row => row.kind === "evicted").map(row => row.evictions), [0, 1]);
  assert.match(output, /\(2 of 2\); it waits its turn and runs again, and is not evicted again/);
  assert.deepEqual(records.filter(row => row.kind === "job-run").map(row => row.end), ["evicted", "evicted", "exit"], "every run's time is logged");
  assert.ok(records.filter(row => row.kind === "job-run").every(row => typeof row.run_s === "number" && row.run_s >= 0));
});
