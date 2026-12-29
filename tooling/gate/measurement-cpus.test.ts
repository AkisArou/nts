import {copyModuleClosure} from './module-closure-fixture.ts';
import {testEnvironment,fixtureEnvironment} from "./test-environment.ts";
// The CPUs reserved for measurement (4-5): every gate and heavy job keeps off
// them, and a measurement waits for them to be quiet.
//
//   node --test tooling/gate/measurement-cpus.test.ts
import {gateEnvironment,launcherPolicyNames} from './canonical-environment.ts';
import {hostEnvironment} from './host-environment.ts';
import {ownMemory} from './test-memory.ts';
import {HOST_OBSERVATIONS} from './host-observations.ts';
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { countingCpus, cpuList, cpuSubset, defaultCpus, formatCpus, gateCommand, gateCpus, inheritedCpus, performanceCpus, scopeArgs, selectScope, verifyCeiling } from "./affinity.ts";
import { coreIsQuiet, coreTicks, waitForQuiet } from "./measurement.ts";
const PINNED = new URL("./pinned.sh", import.meta.url).pathname;
const stat = (at: number, busy: number[] = []) => [0, 4, 5, 16].map((cpu) => {
  const user = busy.includes(cpu) ? at : 0;
  return `cpu${cpu} ${user} 0 0 ${at - user} 0 0 0 0 0 0`;
}).join("\n");

test("gate CPU sets are intersections, and an empty intersection is refused", () => {
  assert.equal(gateCpus("0-31"), "0-3,6-31");
  assert.equal(gateCpus("16-31"), "16-31");
  assert.equal(gateCpus("3-6,20"), "3,6,20");
  assert.throws(() => gateCpus("4-5"), /no CPUs/);
  for (const invalid of ["", "4-x", "9-2", "-1", "1,,2"]) assert.throws(() => cpuList(invalid));
  assert.equal(formatCpus([4, 2, 3, 2, 7]), "2-4,7");
  assert.equal(defaultCpus("0-15", "0-3,6-31"), "0-3,6-15");
  assert.equal(defaultCpus("8-15", "8"), "8");
  assert.throws(() => defaultCpus("8-15", "16-31"), /no intersection/);
});

test("a count defaults to its caller's performance cores without the reserved pair, on any layout", () => {
  assert.equal(countingCpus("0-31", "0-15"), "0-3,6-15");
  assert.equal(countingCpus("0-7", "0-3"), "0-3");
  assert.equal(countingCpus("0-11", "4-11"), "6-11");
  assert.equal(countingCpus("8,20", "0-15"), "8");
  assert.throws(() => countingCpus("16-31", "0-15"), /no intersection/);
  assert.throws(() => countingCpus("4-5", "0-15"), /no CPUs/);
});

test("counted.sh's default perf child inherits the restriction, with an explicit override kept", { skip: process.platform !== "linux" }, () => {
  const dir = mkdtempSync(join(tmpdir(), "nts-counted-affinity-test-"));
  try {
    for (const path of ["tooling/bench", "tooling/gate", "runtime/jvm", "target/bench/probe.jvm/nts", "bin"]) mkdirSync(join(dir, path), { recursive: true });
    copyFileSync(new URL("../../runtime/jvm/test-vm-flags.txt", import.meta.url), join(dir, "runtime/jvm/test-vm-flags.txt"));
    const counted = join(dir, "tooling/bench/counted.sh");
    copyFileSync(new URL("../bench/counted.sh", import.meta.url), counted);
    copyModuleClosure(["tooling/gate/affinity/main.ts"],dir);
    writeFileSync(join(dir, "target/bench/probe.jvm/Case.java"), "return nts.gen.Program.work(in0);\nprivate static volatile double in0 = 1;\n");
    writeFileSync(join(dir, "bin/javac"), "#!/bin/sh\nexit 0\n");
    writeFileSync(join(dir, "bin/perf"), `#!/bin/sh
awk '/^Cpus_allowed_list:/ {print $2}' /proc/self/status >> "$TEST_MASK_LOG"
echo "100,,cpu_core/$4/" >&2
`);
    for (const binary of ["javac", "perf"]) chmodSync(join(dir, `bin/${binary}`), 0o755);
    const log = join(dir, "masks");
    const env = { ...testEnvironment(), PATH: `${dir}/bin:${process.env.PATH}`, TEST_MASK_LOG: log, NTS_COUNTED_N: "1", NTS_COUNTED_EVENTS: "instructions" };
    delete env.NTS_CORES;
    // The kernel's own layout, so the masks exist on the machine that runs this.
    const usable = cpuList(gateCpus(readFileSync("/sys/devices/system/cpu/online", "utf8")));
    const performance = cpuList(performanceCpus() ?? formatCpus(usable));
    const preferred = usable.filter((cpu) => performance.includes(cpu)), others = usable.filter((cpu) => !performance.includes(cpu));
    const single = String(preferred.at(-1)), outside = others.length ? formatCpus(others) : undefined;
    for (const [inherited, expected] of [[formatCpus(usable), formatCpus(preferred)], [single, single]] as const) {
      writeFileSync(log, "");
      const result = spawnSync("taskset", ["-c", inherited, "sh", counted, "probe", "1"], { env, encoding: "utf8" });
      assert.equal(result.status, 0, result.stderr);
      const masks = readFileSync(log, "utf8").trim().split("\n");
      assert.deepEqual(masks, Array(2).fill(expected));
    }
    writeFileSync(log, "");
    // Only a hybrid machine has cores outside the preferred ones.
    if (outside !== undefined) {
      const empty = spawnSync("taskset", ["-c", outside, "sh", counted, "probe", "1"], { env, encoding: "utf8" });
      assert.notEqual(empty.status, 0);
      assert.match(empty.stderr, /no intersection/);
      assert.equal(readFileSync(log, "utf8"), "", "an empty intersection must never start perf");
    }
    const explicit = spawnSync("taskset", ["-c", outside ?? formatCpus(usable), "sh", counted, "probe", "1"], { env: { ...env, NTS_CORES: single }, encoding: "utf8" });
    assert.equal(explicit.status, 0, explicit.stderr);
    assert.deepEqual(readFileSync(log, "utf8").trim().split("\n"), [single, single]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("quiet admission ignores other busy cores and rejects either busy sibling", async () => {
  for (const busy of [[0, 16], [4], [5]]) {
    let now = 0;
    const admitted = await waitForQuiet({
      read: () => coreTicks(stat(now, busy)),
      now: () => now,
      sleep: async (ms) => { now += ms; },
      quietMs: 30,
      timeoutMs: 90,
      sampleMs: 10,
    });
    assert.equal(admitted, busy[0] === 0);
    assert.equal(now, admitted ? 30 : 90);
  }
  assert.throws(() => coreTicks("cpu4 1 0 0 9 0 0 0 0"), /does not name/);
  const sample = coreTicks(stat(10));
  assert.equal(coreIsQuiet(sample, sample), false, "zero elapsed ticks are not proof of idle");
});

test("scope selection proves a ceiling before work and labels unavailable or failed probes best-effort", () => {
  let probes = 0;
  const good = () => { probes++; return { ok: true, reason: "widening probe stayed inside ceiling" }; };
  assert.equal(selectScope("0-3,6-31", "16-31", false, good).kind, "inherited-cpuset");
  assert.equal(probes, 0, "an existing kernel ceiling needs no new scope");
  assert.equal(selectScope("0-3,6-31", "0-31", false, good).kind, "best-effort");
  assert.equal(probes, 0, "do not widen even a probe when the controller is unavailable");
  assert.equal(selectScope("0-3,6-31", "0-31", true, good).kind, "scope");
  assert.equal(probes, 1);
  const failed = selectScope("0-3,6-31", undefined, true, () => ({ ok: false, reason: "grandchild escaped" }));
  assert.deepEqual(failed, { kind: "best-effort", reason: "grandchild escaped" });
});

test('a retained worker scope keeps its destination, owner and selected CPU ceiling',()=>{
  const placement={rank:'agent' as const,env:{NTS_TOOLING_SLICE:'nts-r12345678-w-c12345678.slice'}};
  const owner='nts-review.scope',cpus='0-3,6-31';
  const args=scopeArgs(cpus,placement,owner);
  const bestEffort=scopeArgs(undefined,placement,owner);
  assert.ok(args.includes('--slice=nts-r12345678-w-c12345678.slice'));
  assert.deepEqual(args.slice(-4),[`--property=AllowedCPUs=${cpus}`,`--property=BindsTo=${owner}`,`--property=After=${owner}`,'--']);
  const withoutUnit=(argv:string[])=>argv.filter(arg=>!arg.startsWith('--unit='));
  assert.deepEqual(withoutUnit(bestEffort),withoutUnit(args).filter(arg=>arg!==`--property=AllowedCPUs=${cpus}`));
});

test("the real host scope is verified, or the absence is reported before launching any work", { skip: process.platform !== "linux" }, (t) => {
  const cpus = gateCpus(inheritedCpus());
  const online = readFileSync("/sys/devices/system/cpu/online", "utf8").trim();
  const launch = gateCommand("taskset", ["-c", online, "sh", "-c", "awk '/^Cpus_allowed_list:/ {print $2}' /proc/self/status"], { rank: "agent", env: fixtureEnvironment(t) });
  if (launch.mechanism.startsWith("best-effort")) {
    assert.equal(launch.command, "taskset");
    assert.match(launch.mechanism, /best-effort; .+/);
    t.diagnostic(`real ceiling not measured: ${launch.mechanism}`);
    // A forged marker must not turn a taskset restriction into cpuset proof.
    // The launch sheds the fixture's policy, never its observations: its run
    // closes against its own units, never the machine's.
    const directory=mkdtempSync(join(tmpdir(),"nts-forged-ceiling-"));
    let result;
    try {
      const clean=Object.fromEntries(Object.entries(fixtureEnvironment(t)).filter(([name,value])=>!name.startsWith("NTS_") && !launcherPolicyNames({[name]:value}).length));
      result=spawnSync("sh",[PINNED],{env:{...clean,...ownMemory(join(directory,"machine")),NTS_GATE_RUN_DIR:join(directory,"run"),NTS_GATE_SCOPE_EXPECTED:cpus},encoding:"utf8"});
    } finally {rmSync(directory,{recursive:true,force:true});}
    assert.equal(result.status, 75, result.stderr);
    assert.match(result.stderr, /ceiling is absent/);
    assert.match(result.stderr, new RegExp(`NON-CANONICAL experiment; .*\\b${HOST_OBSERVATIONS}\\b`), "the run must hold the case's own observations");
    return;
  }
  const result = spawnSync(launch.command, launch.args, {env:fixtureEnvironment(t), encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(cpuSubset(result.stdout.trim(), cpus), true, "an explicit all-CPU child must stay inside the ceiling");
  if (launch.mechanism.startsWith("inherited-cpuset")) assert.equal(verifyCeiling(cpus), true);
});

test("a failed actual scope launch is returned once, never retried as a taskset gate", () => {
  const dir = mkdtempSync(join(tmpdir(), "nts-scope-failure-test-"));
  try {
    const calls = join(dir, "calls");
    const ran = join(dir, "ran");
    const fake = join(dir, "systemd-run");
    writeFileSync(fake, '#!/bin/sh\necho attempt >> "$TEST_SCOPE_CALLS"\nexit 19\n');
    chmodSync(fake, 0o755);
    const result = spawnSync(process.execPath, [new URL("./affinity/main.ts", import.meta.url).pathname, "--launch-scope", "0-3,6-31", "sh", "-c", 'echo ran > "$1"', "_", ran], {
      env: { ...testEnvironment(), PATH: `${dir}:${process.env.PATH}`, TEST_SCOPE_CALLS: calls }, encoding: "utf8",
    });
    assert.equal(result.status, 19, result.stderr);
    assert.equal(readFileSync(calls, "utf8"), "attempt\n");
    assert.equal(existsSync(ran), false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("quiet admission needs a full quiet window after activity", async () => {
  let now = 0;
  const result = await waitForQuiet({
    read: () => coreTicks(`cpu4 ${Math.min(now, 20)} 0 0 ${Math.max(0, now - 20)} 0 0 0 0\ncpu5 0 0 0 ${now} 0 0 0 0`),
    now: () => now,
    sleep: async (ms) => { now += ms; },
    quietMs: 30,
    timeoutMs: 90,
    sampleMs: 10,
  });
  assert.equal(result, true);
  assert.equal(now, 50);
});

test("pinned.sh restricts its own entry before invoking git or a build", { skip: process.platform !== "linux" }, () => {
  const dir = mkdtempSync(join(tmpdir(), "nts-pinned-affinity-test-"));
  try {
    const log = join(dir, "mask"), observed = join(dir, "observations");
    const quote = (path: string) => `'${path.replaceAll("'","'\\''")}'`;
    const git = join(dir, "git");
    writeFileSync(git, `#!/bin/sh\nawk '/^Cpus_allowed_list:/ {print $2}' /proc/self/status >> ${quote(log)}\nprintf '%s\\n' "$NTS_HOST_OBSERVATIONS" >> ${quote(observed)}\nexit 23\n`);
    chmodSync(git, 0o755);
    const inherited = inheritedCpus();
    // A caller confined to one CPU stays on it: the gate never broadens a mask.
    const single = String(cpuList(gateCpus(inherited)).at(-1));
    for (const mask of [inherited, single]) {
      writeFileSync(log, "");writeFileSync(observed, "");
      const run = join(dir, "run-" + mask);
      // The run's units and processes are this case's own observations, so
      // its close cannot read another test's unit beside it.
      const machine = ownMemory(join(dir, "machine-" + mask));
      // Resolve the fixture's input identity before installing its Git stub.
      const planned = gateEnvironment(hostEnvironment(testEnvironment()), { run, owned: machine });
      const env = gateEnvironment(planned.env, { run, owned: { PATH: `${dir}:${planned.env.PATH}` } }).env;
      const result = spawnSync("taskset", ["-c", mask, "sh", PINNED], {
        env, encoding: "utf8",
      });
      assert.equal(result.status, 23, "the git stub, not the gate environment, must end the run: " + result.stderr);
      const lines = readFileSync(log, "utf8").trim().split("\n");
      assert.ok(lines.length > 0);
      assert.ok(lines.every((line) => line === gateCpus(mask)), JSON.stringify({ lines, result }));
      assert.deepEqual(readFileSync(observed, "utf8").trim().split("\n"), lines.map(() => machine[HOST_OBSERVATIONS]), "the run must hold the case's own observations");
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('the affinity command retains CPU selection, scope reporting and ceiling exit codes', {skip:process.platform!=='linux'},t=>{
  const entry=new URL('./affinity/main.ts',import.meta.url).pathname,pid=process.pid,cpus=gateCpus(inheritedCpus(pid));
  const run=(args:string[])=>spawnSync(process.execPath,[entry,...args],{env:fixtureEnvironment(t),encoding:'utf8'});
  const missing=run(['--counting-cpus']);assert.equal(missing.status,1,missing.stderr);assert.equal(missing.stdout,'');assert.match(missing.stderr,/Error: affinity: missing argument 1[\s\S]*at /);
  const selected=run(['--gate-cpus',String(pid)]);assert.equal(selected.status,0,selected.stderr);assert.equal(selected.stdout,cpus+'\n');
  // A caller with no performance core of its own is refused, as counted.sh is.
  const counting=run(['--counting-cpus',String(pid)]),performance=cpuList(performanceCpus()??cpus);
  if(cpuList(cpus).some(cpu=>performance.includes(cpu))){assert.equal(counting.status,0,counting.stderr);assert.equal(counting.stdout,countingCpus(cpus)+'\n');}
  else{assert.equal(counting.status,1);assert.match(counting.stderr,/no intersection/);}
  const scope=run(['--scope-mechanism',cpus,String(pid)]);assert.equal(scope.status,0,scope.stderr);assert.match(scope.stdout,/^(scope|inherited-cpuset|best-effort):.+\n$/);
  const verified=run(['--verify-ceiling',cpus,String(pid)]);assert.equal(verified.status,verifyCeiling(cpus,pid)?0:75,verified.stderr);
  if(verified.status===75)assert.match(verified.stderr,/requested cpuset ceiling is absent/);else assert.equal(verified.stderr,'');
});
