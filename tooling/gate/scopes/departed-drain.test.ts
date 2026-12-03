// A step slice removed by a stop from outside its run (#1328): either
// between the step's last sample and its drain's read, or under a running
// step the stop kills, before the runner's last sample of it. The drain's own
// proof of emptiness is then the kernel's removal of the acquired cgroup; who
// stopped it decides the run's state, never a cleanup failure or a host
// observation, and a departed step's unread counters add nothing to the
// scheduling history.
import assert from "node:assert/strict";
import {test} from "node:test";
import {existsSync,mkdirSync,readFileSync,readdirSync,rmSync,symlinkSync,writeFileSync} from "node:fs";
import {join} from "node:path";
import {fileURLToPath} from "node:url";
import {gateFixtureMemory,writeGateFixtureScript} from "../fixed-members-fixture.ts";
import {copyModuleClosure} from "../module-closure-fixture.ts";
import {gateEnvironment} from "../canonical-environment.ts";
import {historyFile,readCostHistory,writeCostHistory} from "../step-scheduling.ts";
import {STEP_CPU_MEASURE} from "../step-time.ts";
import {fixtureEnvironment} from "../test-environment.ts";
import {newTestScratch} from "../test-scratch.ts";
import {removable} from "../run-temporary.ts";
import {spawnTest} from "../test-wait.ts";

type Arm = "normal" | "root" | "step" | "running";
// Every cgroup reads as having used CPU and held memory, so a step's end has
// a measurement to add, and a departed one a sampled peak to withhold.
const QUIET = "low 0\nhigh 0\nmax 0\noom 0\noom_kill 0\noom_group_kill 0\n";
const MEASURED = { cpu: { kind: "fixed" as const, default: { usageUsec: 5_000_000, userUsec: 4_000_000, systemUsec: 1_000_000 } },
  resident: { kind: "fixed" as const, defaultBytes: 2 ** 30, defaultFiles: { "memory.events": QUIET, "memory.events.local": QUIET } } };
type Row = { name: string; verdict: string; reason?: string; stopped?: boolean; instrument?: { kind: string; reason: string }; memory?: { peak_bytes: number | null };
  scope?: { populated: number; cpu: unknown; departed?: { root: string; state: string } } };
type Summary = { verdict: string; interrupted: string | null; scope_cleanup: { state: string; reason?: string }; steps: Row[] };

// The real step scopes and drain. Only the fixture's seams change. For the
// root and step arms the drain seam stops the run's root slice (as an owner
// unit's stop does, through BindsTo) or the step's own slice, after the
// step's last sample, and lets the real drain read only once the step's
// cgroup is gone. For the running arm the launch seam puts a wrapper outside
// the step's scope: once the step runs, it stops the run's root without
// waiting, and reports the killed step's exit to the runner only once the
// manager has removed the step's cgroup and three of the runner's 500 ms bound
// ticks have sampled it, so those samples, and the runner's last one, read a
// departed cgroup.
function departureScope(gate: string, source: string, own: string, arm: Arm): void {
  const scopes = join(gate, "scopes"); mkdirSync(scopes, { recursive: true });
  for (const name of readdirSync(join(source, "scopes"))) if (name !== "step-scope.ts" && !existsSync(join(scopes, name))) symlinkSync(join(source, "scopes", name), join(scopes, name));
  const actual = new URL("./step-scope.ts", import.meta.url).href;
  writeFileSync(join(scopes, "step-scope.ts"), `
import assert from 'node:assert/strict';
import {testUserManager} from ${JSON.stringify(new URL("../test-unit.ts", import.meta.url).href)};
import {durableRecord} from ${JSON.stringify(new URL("../durable-record.ts", import.meta.url).href)};
import {GateScopes as ActualGateScopes} from ${JSON.stringify(actual)};
export * from ${JSON.stringify(actual)};
export class GateScopes extends ActualGateScopes {
  step(limits) {
    const scope=super.step(limits),drain=scope.drain.bind(scope),command=scope.command.bind(scope),arm=${JSON.stringify(arm)};
    if(arm==='running')scope.command=(name,args)=>{
      const inner=command(name,args);
      return {command:process.execPath,args:[${JSON.stringify(join(own, "outside.ts"))},this.slice,scope.slice,inner.command,...inner.args]};
    };
    scope.drain=()=>{
      if(arm==='root'||arm==='step'){
        const stopped=arm==='root'?this.slice:scope.slice;
        const result=testUserManager('systemctl',['stop',stopped]);
        assert.equal(result.status,0,result.stderr);
        // The stop's job has finished: the manager no longer holds the step's cgroup when the drain reads it.
        const shown=testUserManager('systemctl',['show',scope.slice,'--property=ActiveState','--property=ControlGroup']);
        assert.equal(shown.status,0,shown.stderr);
        assert.deepEqual(shown.stdout.trim().split('\\n').sort(),['ActiveState=inactive','ControlGroup=']);
        durableRecord(${JSON.stringify(join(own, "removed.json"))},{stopped,group:scope.group});
      }
      return drain();
    };
    return scope;
  }
}
`);
  writeFileSync(join(own, "outside.ts"), `
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {existsSync} from 'node:fs';
import {testUserManager} from ${JSON.stringify(new URL("../test-unit.ts", import.meta.url).href)};
import {durableRecord} from ${JSON.stringify(new URL("../durable-record.ts", import.meta.url).href)};
import {waitFor} from ${JSON.stringify(new URL("../test-wait.ts", import.meta.url).href)};
const [root,slice,command,...args]=process.argv.slice(2);
const child=spawn(command,args,{stdio:'inherit'});
let ended;child.on('exit',(code,signal)=>{ended={code,signal};});
await waitFor('the step to run',()=>existsSync(${JSON.stringify(join(own, "running"))}),{stopped:()=>ended?'the step ended before it ran':undefined});
const stop=testUserManager('systemctl',['stop','--no-block',root]);
assert.equal(stop.status,0,stop.stderr);
await waitFor('the root stop to end the step',()=>ended!==undefined);
await waitFor('the root stop to remove the step cgroup',()=>{
  const shown=testUserManager('systemctl',['show',slice,'--property=ActiveState','--property=ControlGroup']);
  return shown.status===0&&shown.stdout.trim().split('\\n').sort().join(' ')==='ActiveState=inactive ControlGroup=';
});
durableRecord(${JSON.stringify(join(own, "removed.json"))},{stopped:root,group:slice,...ended});
await new Promise(resolve => setTimeout(resolve, 1500)); // three of the runner's bound ticks on the departed cgroup
if(ended.signal)process.kill(process.pid,ended.signal);else process.exit(ended.code??1);
`);
}

function runFixture(t: { after: (fn: () => void | Promise<void>) => void }, arm: Arm) {
  const own = newTestScratch("departed-drain-" + arm);
  t.after(() => { removable(own); rmSync(own, { recursive: true, force: true }); });
  const home = join(own, "home"); mkdirSync(home);
  const root = join(own, "repo"), gate = join(root, "tooling/gate"), target = join(own, "target"), run = join(own, "gate-run");
  mkdirSync(gate, { recursive: true });
  const source = fileURLToPath(new URL("../", import.meta.url));
  copyModuleClosure(["tooling/gate/run.mjs"], root);
  departureScope(gate, source, own, arm);
  writeFileSync(join(gate, "times.tsv"), "format\t1000\t1000\t1\n");
  const listed = spawnTest("sh", [join(source, "all.sh"), "--list"], { encoding: "utf8" });
  assert.equal(listed.status, 0, listed.stderr);
  // The step ends by itself, passing, before the stop; or, running, is killed by it.
  writeGateFixtureScript(join(gate, "all.sh"), `#!/bin/sh
if [ "$1" = --list ]; then
cat <<'NAMES'
${listed.stdout.trim()}
NAMES
else
  ${arm === "running" ? `: > '${join(own, "running")}'; exec tail -f /dev/null` : "exit 0"}
fi
`);
  const launcher = { ...fixtureEnvironment(t), HOME: home };
  const planned = gateEnvironment(launcher, { run, owned: { NTS_GATE_STEPS: "format", NTS_GATE_SLOTS: "1",
    ...gateFixtureMemory(join(own, "memory"), root, arm === "running" ? { ...MEASURED, cpu: { kind: "live" as const } } : MEASURED), CARGO_TARGET_DIR: target } });
  // A history the step's own end would rewrite: a CPU and a peak no real run measures.
  const history = historyFile(planned.env, root);
  mkdirSync(join(history, ".."), { recursive: true });
  assert.equal(writeCostHistory(history, { steps: [{ name: "format", verdict: "PASS", cpu: 4321, cpu_measure: STEP_CPU_MEASURE, memory: { unit: "step", peak: 7 * 2 ** 30 } }] }), undefined);
  const before = readCostHistory(history, () => {}).steps.get("format");
  assert.ok(before?.cpu === 4321 && before.memory, JSON.stringify(before));
  const actual = spawnTest(process.execPath, [join(gate, "run.mjs")], { cwd: root, env: planned.env, encoding: "utf8" });
  const summary = JSON.parse(readFileSync(join(run, "summary.json"), "utf8")) as Summary;
  const after = readCostHistory(history, () => {}).steps.get("format");
  const removed = arm === "normal" ? undefined : JSON.parse(readFileSync(join(own, "removed.json"), "utf8")) as { stopped: string; group: string };
  return { actual, summary, before, after, removed, output: actual.stdout + actual.stderr };
}

test("a step drained in a run left alone adds its measurement to the scheduling history", t => {
  const { actual, summary, before, after, output } = runFixture(t, "normal");
  assert.equal(actual.status, 0, output);
  assert.equal(summary.verdict, "green");
  assert.equal(summary.scope_cleanup.state, "complete");
  const step = summary.steps.find(row => row.name === "format")!;
  assert.equal(step.verdict, "PASS", JSON.stringify(step));
  assert.equal(step.scope?.departed, undefined);
  assert.notDeepEqual(after, before, "the control's own end rewrites the history the departed arm must leave alone");
});

test("a step slice removed with its run's root before the drain reads is a stopped run, never a cleanup failure", t => {
  const { actual, summary, before, after, removed, output } = runFixture(t, "root");
  t.diagnostic(JSON.stringify({ interrupted: summary.interrupted, verdict: summary.verdict, scope_cleanup: summary.scope_cleanup,
    steps: summary.steps.map(row => ({ name: row.name, verdict: row.verdict, reason: row.reason, departed: row.scope?.departed })) }));
  assert.equal(actual.status, 1, output);
  assert.doesNotMatch(output, /ENOENT|cleanup failed/);
  const step = summary.steps.find(row => row.name === "format")!;
  // The step had ended by itself, passing: it keeps that verdict.
  assert.equal(step.verdict, "PASS", JSON.stringify(step));
  assert.equal(step.scope?.populated, 0);
  assert.equal(step.scope?.cpu, null, "the counters went with the cgroup: unread, never zero");
  assert.ok((step.memory?.peak_bytes ?? 0) > 0, "the step's sampled peak exists, and is withheld from the history");
  assert.equal(step.scope?.departed?.root, removed!.stopped);
  assert.match(step.scope?.departed?.state ?? "", /^(stopped|stopping)$/);
  // The run says it was stopped, and by what: never green, never evidence.
  assert.notEqual(summary.verdict, "green");
  assert.equal(summary.interrupted, `the run was stopped from outside: its root ${removed!.stopped} is ${step.scope!.departed!.state}`);
  assert.equal(summary.scope_cleanup.state, "complete", JSON.stringify(summary.scope_cleanup));
  assert.deepEqual(after, before, "a departed step adds nothing to its key's history");
});

test("a step slice stopped from outside while its run's root stays live fails by name", t => {
  const { actual, summary, before, after, removed, output } = runFixture(t, "step");
  assert.equal(actual.status, 1, output);
  const step = summary.steps.find(row => row.name === "format")!;
  assert.equal(step.verdict, "INSTRUMENT", JSON.stringify(step));
  assert.equal(step.reason, `step scope cleanup failed: step slice ${removed!.stopped} was stopped from outside its run while its root ${removed!.stopped.replace(/-[a-z0-9]+\.slice$/, ".slice")} stays live`);
  assert.equal(summary.scope_cleanup.state, "error");
  assert.notEqual(summary.verdict, "green");
  assert.deepEqual(after, before);
});

test("a running step killed by its run's root stop is NOT RUN, its last sample's departure left to the drain", t => {
  const { actual, summary, before, after, removed, output } = runFixture(t, "running");
  t.diagnostic(JSON.stringify({ interrupted: summary.interrupted, verdict: summary.verdict, scope_cleanup: summary.scope_cleanup,
    steps: summary.steps.map(row => ({ name: row.name, verdict: row.verdict, reason: row.reason, departed: row.scope?.departed })) }));
  assert.equal(actual.status, 1, output);
  assert.equal((removed as { signal?: string } | undefined)?.signal, "SIGTERM", "the root stop killed the running step");
  assert.doesNotMatch(output, /ENOENT|cleanup failed|host observation/);
  const step = summary.steps.find(row => row.name === "format")!;
  const reason = `the run was stopped from outside: its root ${removed!.stopped} is ${step.scope?.departed?.state}`;
  assert.equal(summary.interrupted, reason);
  assert.equal(step.verdict, "NOT RUN", JSON.stringify(step));
  assert.equal(step.reason, `stopped: ${reason}`);
  assert.equal(step.stopped, true);
  assert.equal(step.scope?.cpu, null);
  assert.equal(step.scope?.departed?.root, removed!.stopped);
  assert.notEqual(summary.verdict, "green");
  assert.equal(summary.scope_cleanup.state, "complete", JSON.stringify(summary.scope_cleanup));
  assert.deepEqual(after, before, "a departed step adds nothing to its key's history");
});
