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
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import { fileURLToPath } from "node:url";
import { generatedJavaScript } from "./generated-javascript.ts";
import { killCause } from "./scopes/step-scope.ts";
import { describeProtection, landingProtectionStatus, MACHINE_KILL_RUNS, parseLineStatus, retriesMachineKill, runKill } from "./admit.ts";
import { LOG_DIR, rankGroup } from "./live-admission.ts";
import { HostObservationError, type HostObservations } from "./host-observations.ts";
import { fixtureEnvironment } from "./test-environment.ts";
import { ownMemory, withoutHanded } from "./test-memory.ts";
import { testScratch } from "./test-scratch.ts";
import { spawnTestUnit, testUserManager } from "./test-unit.ts";
import { toolingSliceArgs } from "./tooling-slice.ts";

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
    { message: "admit status JSON version 1 is unsupported (expected 3)" });
  assert.throws(() => parseLineStatus(JSON.stringify({ version: 2, kind: "memory" })),
    { message: "admit status JSON version 2 is unsupported (expected 3)" });
});

test("--status names a landing protection raised while the landing service checks nothing", t => {
  const home = testScratch(t, "admit-stale-protection"), own = "/user.slice/user-1000.slice/user@1000.service/app.slice/x.scope";
  const state: { low: string | null } = { low: String(16 * 2 ** 30) };
  const host = { ownCgroup: () => own, cgroupChildren: () => [rankGroup({ ownCgroup: () => own }, "landing")],
    cgroupMemoryLow: () => {
      if (state.low === null) throw new HostObservationError("host observation protection is missing");
      return Number(state.low);
    } } as unknown as HostObservations;
  const stale = landingProtectionStatus(host, home);
  assert.deepEqual(stale, { bytes: 16 * 2 ** 30, checking: false, stale: true, unread: null });
  assert.match(describeProtection(stale), /16\.0 GiB raised with no landing running/);
  writeFileSync(join(home, "checking.json"), "{}");
  const checking = landingProtectionStatus(host, home);
  assert.deepEqual([checking.checking, checking.stale], [true, false], "a checking landing holds its protection");
  assert.match(describeProtection(checking), /16\.0 GiB, a landing is checking/);
  state.low = "0";
  assert.match(describeProtection(landingProtectionStatus(host, home)), /none \(a landing is checking unprotected\)/);
  const other = landingProtectionStatus(host, null);
  assert.deepEqual([other.checking, other.stale], [null, false], "a line other than the machine's reads no landing service's state");
  state.low = null;
  const unread = landingProtectionStatus(host, home);
  assert.deepEqual([unread.bytes, unread.stale], [null, false]);
  assert.match(describeProtection(unread), /unread: host observation protection is missing/);
});

test("only a kill with no limit reached is the machine's, and it runs again once", () => {
  const none = { max: 0, oom: 0, oom_kill: 0, own_oom: 0 };
  assert.equal(runKill(none, { ...none, oom_kill: 1 }, [0, 0], [0, 0]), "machine");
  assert.equal(runKill(none, { ...none, oom_kill: 1, oom: 1, own_oom: 1 }, [0, 0], [0, 0]), "own", "the job's own --memory-max");
  assert.equal(runKill(none, { ...none, oom_kill: 1 }, [0, 0], [0, 1]), "ancestor", "an enclosing limit reached meanwhile");
  assert.equal(runKill({ ...none, oom_kill: 3 }, { ...none, oom_kill: 3 }, [0], [0]), null, "an earlier run's kills are not this run's");
  assert.equal(killCause({ oom: 0, oom_kill: 1, own_oom: 0 }, [0], [0]), "machine");
  assert.equal(MACHINE_KILL_RUNS, 2);
  assert.equal(retriesMachineKill("machine", 1, false), true);
  assert.equal(retriesMachineKill("machine", 2, false), false, "a second machine kill is never run again");
  assert.equal(retriesMachineKill("machine", 1, true), false, "a command being stopped is not run again");
  for (const cause of ["own", "inside", "ancestor", null] as const) assert.equal(retriesMachineKill(cause, 1, false), false, String(cause));
});

/**
 * The command admit.ts runs: it counts its runs in `runs`, and on each run
 * listed in `kills` injects its kill -- the slice's memory events raised in
 * the owned observations, at its own limit when `own` -- and SIGKILLs itself.
 */
function command(dir: string, kills: readonly number[], own = false) {
  const runs = join(dir, "runs"), script = join(dir, "command.mjs");
  writeFileSync(script, generatedJavaScript(`import {appendFileSync,readFileSync} from 'node:fs';
import {durableRecord} from ${JSON.stringify(new URL("./durable-record.ts", import.meta.url).href)};
const runs=${JSON.stringify(runs)},kills=${JSON.stringify(kills)},own=${own};
appendFileSync(runs,'run\\n');
const run=readFileSync(runs,'utf8').trim().split('\\n').length;
if(kills.includes(run)){
  const file=process.env.NTS_HOST_OBSERVATIONS,packet=JSON.parse(readFileSync(file,'utf8'));
  const files=packet.resident.defaultFiles,count=name=>Number(new RegExp('^'+name+' (\\\\d+)$','m').exec(files['memory.events'])[1]);
  files['memory.events']=${JSON.stringify(events(0))}.replace('oom_kill 0','oom_kill '+(count('oom_kill')+1)).replace(/^oom 0$/m,'oom '+(count('oom')+(own?1:0)));
  if(own)files['memory.events.local']=files['memory.events.local'].replace(/^oom \\d+$/m,'oom '+run);
  durableRecord(file,packet);
  process.kill(process.pid,'SIGKILL');
}
`));
  return { script, runs: () => existsSync(runs) ? readFileSync(runs, "utf8").trim().split("\n").length : 0 };
}

/** admit.ts in a private unit, with the test's own line and observations; its status, stdout and stderr. */
function admitInUnit(t: TestContext, root: string, kills: readonly number[], own = false) {
  const memory = ownMemory(join(root, "memory"), { resident: { kind: "fixed", defaultBytes: 0, defaultFiles: { ...quiet } } });
  const env = withoutHanded(fixtureEnvironment(t, memory));
  const job = command(root, kills, own), unit = `nts-1147-admit-oom-${randomUUID().slice(0, 8)}`;
  t.after(() => { testUserManager("systemctl", ["stop", `${unit}.service`], { env }); });
  const result = spawnTestUnit([...toolingSliceArgs(env, "agent"), `--unit=${unit}`, "--collect", "--wait", "--pipe", "--quiet",
    "-p", "Nice=19", "-p", "LimitCORE=0", "-p", "CPUAffinity=0-3 6-31", 
    ...Object.entries(env).filter((row): row is [string, string] => row[1] !== undefined).map(([name, value]) => `--setenv=${name}=${value}`),
    process.execPath, ADMIT, "--key", "oom-probe", "--what", "an OOM probe", "--", process.execPath, job.script], { env });
  const log = join(memory.NTS_MEMORY_LEDGER, LOG_DIR);
  const records = existsSync(log) ? readdirSync(log).flatMap(day => readFileSync(join(log, day), "utf8").trim().split("\n").map(line => JSON.parse(line))) : [];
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
  assert.equal(shown.version, 3, "admit status JSON version");
  assert.deepEqual(Object.keys(shown).sort(), [
    "at", "holders", "kind", "landing_protection", "line", "line_dir", "machine", "oom_retries", "rust_test_forecast_misses", "started", "version",
  ], "admit status JSON version 3 fields");
  assert.deepEqual(shown.oom_retries.map(row => [row.key, row.retried]), [["oom-probe", true]], "the retry is visible in --status");
  assert.deepEqual([shown.started, shown.line], [[], []], "nothing of the job is left in the line or the register");
});

test("a second machine kill ends with the command's status, named as infrastructure, and is never run again", t => {
  const root = testScratch(t, "admit-oom-twice");
  const ran = admitInUnit(t, root, [1, 2]);
  assert.equal(ran.result.status, 137, ran.output);
  assert.equal(ran.runs, 2, "one retry, no more");
  assert.match(ran.output, /killed by the machine's OOM killer again with no memory limit reached \(infrastructure\); not retried again/);
  assert.deepEqual(ran.retries.map(row => [row.run, row.retried]), [[1, true], [2, false]]);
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
    "-p", "Nice=19", "-p", "LimitCORE=0", "-p", "CPUAffinity=0-3 6-31", 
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
