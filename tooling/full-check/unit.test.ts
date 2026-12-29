// node --test tooling/full-check/unit.test.ts
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { test, type TestContext } from "node:test";
import { BENCH_UNIT, COUNT_MAINTENANCE_UNIT, COUNT_UNIT, DISK_CENSUS_UNIT, countMaintenanceServiceText, countServiceText, countTimerText, diskCensusServiceText, diskCensusTimerText, lowPriority, parseUnitOptions, recordsUnitName, UNIT, unitText } from "./unit.ts";
import { layout } from "./state.ts";
import { CPU_WEIGHT, OOM_SCORES } from "../gate/ranks.ts";
import { hostTool } from "../gate/toolchain.ts";
import { infrastructureProbes } from "../gate/infrastructure-probe.ts";
import { fixtureEnvironment } from "../gate/test-environment.ts";
import { testScratch } from "../gate/test-scratch.ts";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { CADENCE, STEADY_CADENCE } from "./schedule.ts";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { spawnTest } from "../gate/test-wait.ts";
import { spawnTestUnit, testUserManager } from "../gate/test-unit.ts";
import { generatedJavaScript } from "../gate/generated-javascript.ts";

const ENV = { PATH: "/usr/bin:/home/u/.cargo/bin", HOME: "/home/u", SSH_AUTH_SOCK: "/run/user/1000/ssh-%agent", NODE_OPTIONS: "--inspect", SECRET_TOKEN: "x" };

test("the unit runs the service from its controller at low priority, off the measurement CPUs, with the schedule on its command line", () => {
  const text = unitText({
    node: "/opt/node 24/bin/node",
    layout: layout("/home/u/.cache"),
    schedule: { nightly: "03:00", cadence: STEADY_CADENCE },
    env: ENV,
  });
  const line = (pattern: RegExp) => assert.match(text, pattern);
  line(/^ExecStart="\/opt\/node 24\/bin\/node" "\/home\/u\/\.cache\/nts-full-check\/controller\/tooling\/full-check\/service\.ts" "--nightly-at=03:00"$/m);
  line(/^WorkingDirectory=\/home\/u\/\.cache\/nts-full-check\/controller$/m);
  for (const setting of ["Restart=always", "Nice=19", "CPUWeight=10", "IOWeight=20", "CPUAffinity=0-3 6-31", `OOMScoreAdjust=${OOM_SCORES.controller}`, "LimitCORE=0", "KillMode=control-group"]) {
    assert.ok(text.split("\n").includes(setting), setting);
  }
  assert.doesNotMatch(text, /^MemoryHigh=/m, "the ledger and OOM ranking must not be preempted by a stalling soft limit");
  line(/^Environment="SSH_AUTH_SOCK=\/run\/user\/1000\/ssh-%%agent"$/m);
  line(/^Environment="TZ=UTC"$/m);
  assert.doesNotMatch(text, /NODE_OPTIONS|SECRET_TOKEN/, "only the gate's host capabilities pass");
});

test("the hourly count starts maintenance without waiting for it and reports a skipped activation", () => {
  const options = { flock: "/opt/host tools/bin/flock", node: "/opt/node/bin/node", layout: layout("/home/u/.cache"), env: ENV };
  const service = countServiceText(options);
  const lines = service.split("\n");
  assert.ok(lines.includes(`ExecStart="/opt/host tools/bin/flock" "--shared" "/home/u/.cache/nts-full-check/controller.lock" "/opt/node/bin/node" "/home/u/.cache/nts-full-check/controller/tooling/full-check/service.ts" "--count-survey"`), service);
  for (const setting of [`Wants=${COUNT_MAINTENANCE_UNIT}.service`, "StartLimitIntervalSec=0", "Type=oneshot", "WorkingDirectory=-/home/u/.cache/nts-full-check/controller", "TimeoutStartSec=10min", "KillMode=control-group", ...lowPriority()]) assert.ok(lines.includes(setting), setting);
  assert.doesNotMatch(service, /^(Before|After|Requires)=/m);
  assert.match(service, /^ExecStopPost=.*count: SKIP.*\$\$SERVICE_RESULT/m);
  assert.ok(lines.includes('Environment="TZ=UTC"'));
  assert.doesNotMatch(service, /NODE_OPTIONS|SECRET_TOKEN|Restart=|\[Install\]/, "the timer starts it, and only the gate's host capabilities pass");
  const timer = countTimerText().split("\n");
  for (const setting of ["OnCalendar=hourly", "Persistent=true", `Unit=${COUNT_UNIT}.service`, "WantedBy=timers.target"]) assert.ok(timer.includes(setting), setting);
  assert.equal(COUNT_UNIT, `${UNIT}-count`);
  const maintenance = countMaintenanceServiceText(options);
  assert.match(maintenance, /^ExecStart=.*"\/opt\/host tools\/bin\/flock".*"--count-wait"$/m);
  assert.match(maintenance, /^Type=exec$/m);
  assert.match(maintenance, /^TimeoutStartSec=infinity$/m);
  const properties = maintenance.split("\n").map(setting => setting.split("=")[0]);
  assert.ok(!properties.includes("RuntimeMaxSec"), "the service lifetime includes its admission wait");
});

function privateSurvey(t: TestContext, paths: ReturnType<typeof layout>, options: { limited?: boolean; mandatoryDirectory?: boolean } = {}) {
  const env = fixtureEnvironment(t);
  const unit = `nts-test-count-activation-${randomUUID().slice(0, 8)}.service`, log = join(paths.home, "survey.log");
  const ctl = (...args: string[]) => testUserManager("systemctl", args, { env, once: true });
  t.after(() => { ctl("stop", unit); ctl("reset-failed", unit); });

  const rendered = countServiceText({ flock: hostTool("flock", env), node: process.execPath, layout: paths, env }).split("\n");
  const exec = rendered.find(line => line.startsWith("ExecStart="))!;
  const command: string[] = JSON.parse(`[${exec.match(/"(?:\\.|[^"\\])*"/g)!.join(",")}]`);
  // The transient property already carries argv. Decode the unit file's
  // escaped percent specifiers before passing it to systemd-run.
  const reporter = rendered.find(line => line.startsWith("ExecStopPost="))!.replaceAll("%%", "%");
  // Keep the five-start window open throughout the control. Its outcome is
  // independent of how long the machine takes to schedule six manager jobs.
  const inherited = "StartLimitIntervalSec=infinity";
  const interval = options.limited ? inherited : rendered.find(line => line.startsWith("StartLimitIntervalSec=")) ?? inherited;
  const directory = rendered.find(line => line.startsWith("WorkingDirectory="))!.replaceAll("%%", "%");
  const workingDirectory = options.mandatoryDirectory ? directory.replace("WorkingDirectory=-", "WorkingDirectory=") : directory;
  const first = spawnTestUnit(["--wait", "--quiet", `--unit=${unit}`, "--property=Type=oneshot", "--property=StartLimitBurst=5",
    `--property=${interval}`, `--property=${reporter}`, `--property=StandardOutput=append:${log}`,
    `--property=StandardError=append:${log}`, `--property=${workingDirectory}`, "--", ...command], { env });
  assert.notEqual(first.status, 0);
  return {
    start: () => ctl("start", unit),
    output: () => existsSync(log) ? readFileSync(log, "utf8") : "",
    property: (name: string) => {
      const result = ctl("show", unit, "-p", name, "--value");
      assert.equal(result.status, 0, result.stderr);
      return result.stdout.trim();
    },
  };
}

for (const limited of [true, false]) test(limited
  ? "the manager's start limiter rejects a sixth failed survey before the skip reporter runs"
  : "the survey's unit policy preserves a named skip after five failed starts", t => {
  const root = testScratch(t, "count-start-limit");
  const paths = { ...layout(root), controllerLock: join(root, "unavailable", "controller.lock") };
  mkdirSync(paths.controller, { recursive: true });
  const survey = privateSurvey(t, paths, { limited });
  for (let attempt = 2; attempt <= 6; attempt++) assert.notEqual(survey.start().status, 0);

  const output = survey.output();
  const skips = output.split("\n").filter(line => /^count: SKIP -- hourly survey unit exit-code \(status \d+\)$/.test(line));
  assert.equal(skips.length, limited ? 5 : 6, output);
  assert.equal(survey.property("Result"), limited ? "start-limit-hit" : "exit-code");
});

for (const mandatoryDirectory of [true, false]) test(mandatoryDirectory
  ? "a mandatory controller directory prevents the skip reporter from starting"
  : "the generated survey reports a named skip with its controller directory missing", t => {
  const paths = layout(testScratch(t, "count-missing-controller"));
  mkdirSync(paths.home, { recursive: true });
  const survey = privateSurvey(t, paths, { mandatoryDirectory });
  assert.equal(survey.property("Result"), "exit-code");
  const output = survey.output();
  if (mandatoryDirectory) {
    assert.equal(survey.property("ExecMainStatus"), "200");
    assert.doesNotMatch(output, /count: SKIP/);
  } else {
    assert.match(output, /^count: SKIP -- hourly survey unit exit-code \(status 1\)$/m, output);
    assert.match(output, /Cannot find module .*controller\/tooling\/full-check\/service\.ts/, output);
  }
});

test("the disk census has its own nightly timer and runs outside the memory line with idle I/O, its own memory and run-time bounds", () => {
  const paths=layout('/home/u/.cache');
  const service=diskCensusServiceText({flock:'/usr/bin/flock',node:'/opt/node/bin/node',layout:paths,env:ENV}).split('\n');
  for(const setting of ['Type=exec','Slice=nts-rbackgrnd.slice','IOSchedulingClass=idle','IOAccounting=yes','MemoryMax=1G','RuntimeMaxSec=40min',
    'Nice=19','CPUAffinity=0-3 6-31',...lowPriority()])assert.ok(service.includes(setting),setting);
  // Outside the line, as the hourly survey: no rank for an admission, and no start timeout to starve into.
  assert.ok(!service.some(line=>line.startsWith('Environment=NTS_MEMORY_PRIORITY')),service.join('\n'));
  assert.ok(!service.some(line=>line.startsWith('TimeoutStartSec=')),service.join('\n'));
  assert.ok(service.includes(`ExecStart="/usr/bin/flock" "--shared" "${paths.controllerLock}" "/opt/node/bin/node" "${paths.controllerRun}/tooling/full-check/disk-census.ts" "${paths.diskCensus}"`));
  assert.ok(service.includes(`WorkingDirectory=${paths.controllerRun}`),service.join('\n'));
  const timer=diskCensusTimerText({nightly:'04:10'}).split('\n');
  for(const setting of ['OnCalendar=*-*-* 03:10:00 UTC',`Unit=${DISK_CENSUS_UNIT}.service`,'WantedBy=timers.target'])assert.ok(timer.includes(setting),setting);
  assert.match(diskCensusTimerText({nightly:'00:15'}),/^OnCalendar=\*-\*-\* 23:15:00 UTC$/m);
  assert.ok(!timer.includes('Persistent=true'),'a missed quiet hour does not start a walk during the day');
});

test("the installed census runs the controller's revision while a stalled verified holds the supervisor's checkout at an older census", t => {
  const root = testScratch(t, "census-split-revision"), paths = layout(root), env = fixtureEnvironment(t);
  // Two revisions of the census entry, each saying which tree ran it and where.
  const stub = (tree: string, revision: string) => {
    mkdirSync(join(tree, "tooling/full-check"), { recursive: true });
    writeFileSync(join(tree, "tooling/full-check/disk-census.ts"), generatedJavaScript(`
import { durableRecord } from ${JSON.stringify(new URL("../gate/durable-record.ts", import.meta.url).href)};
durableRecord(process.argv[2], { revision: ${JSON.stringify(revision)}, cwd: process.cwd() });
`));
  };
  stub(paths.controller, "supervisor checkout at the stalled verified");
  stub(paths.controllerRun, "controller run tree at main");
  const rendered = diskCensusServiceText({ flock: hostTool("flock", env), node: process.execPath, layout: paths, env }).split("\n");
  const exec = rendered.find(line => line.startsWith("ExecStart="))!;
  const command: string[] = JSON.parse(`[${exec.match(/"(?:\\.|[^"\\])*"/g)!.join(",")}]`);
  const directory = rendered.find(line => line.startsWith("WorkingDirectory="))!.replaceAll("%%", "%");
  const unit = `nts-test-census-revision-${randomUUID().slice(0, 8)}.service`;
  t.after(() => { testUserManager("systemctl", ["stop", unit], { env, once: true }); testUserManager("systemctl", ["reset-failed", unit], { env, once: true }); });
  const ran = spawnTestUnit(["--wait", "--quiet", `--unit=${unit}`, "--property=Type=exec", `--property=${directory}`, "--", ...command], { env });
  assert.equal(ran.status, 0, `${ran.stdout}${ran.stderr}`);
  assert.deepEqual(JSON.parse(readFileSync(paths.diskCensus, "utf8")), { revision: "controller run tree at main", cwd: paths.controllerRun });
});

test("unit generation refuses every relative executable, including node beneath flock", () => {
  const options = { node: "/opt/node/bin/node", flock: "/usr/bin/flock", layout: layout("/home/u/.cache"), schedule: { nightly: "03:00", cadence: STEADY_CADENCE }, env: ENV };
  for (const path of ["node", "./bin/node", ""]) {
    assert.throws(() => unitText({ ...options, node: path }), /unit executable node must be absolute/);
    assert.throws(() => countServiceText({ ...options, node: path }), /unit executable node must be absolute/);
  }
  for (const path of ["flock", "./bin/flock", ""]) {
    assert.throws(() => countServiceText({ ...options, flock: path }), /unit executable flock must be absolute/);
  }
});

test("the installer's host tool resolver retains an absolute PATH executable and refuses relative or missing answers", t => {
  const root = testScratch(t, "unit-tools"), bin = join(root, "host tools");
  mkdirSync(bin);
  writeFileSync(join(bin, "flock"), "#!/bin/sh\nexit 0\n", { mode: 0o755 });
  // Even a regressed install must never reach Git or the user's manager.
  const calls = join(root, 'forbidden-calls.jsonl');
  for (const command of Object.keys({ git: true, systemctl: true })) writeFileSync(join(bin, command), generatedJavaScript(`#!${process.execPath}
import {appendFileSync} from 'node:fs';
appendFileSync(${JSON.stringify(calls)},JSON.stringify({command:${JSON.stringify(command)},args:process.argv.slice(2)})+'\\n');
process.stderr.write('unexpected unit installer command: '+${JSON.stringify(command)}+'\\n');process.exitCode=1;
`), { mode: 0o755 });
  const env = fixtureEnvironment(t, { PATH: bin + ":/usr/bin", NTS_GATE_STEP_RESULT: undefined });
  assert.equal(hostTool("flock", env), join(bin, "flock"));
  const entry = fileURLToPath(new URL('./unit.ts', import.meta.url));
  const printed = spawnTest(process.execPath, [entry], { env, encoding: "utf8" });
  assert.equal(printed.status, 0, printed.stderr);
  assert.ok(printed.stdout.includes(`ExecStart="${join(bin, 'flock')}" "--shared"`), printed.stdout);
  // Supply a relative result and prove --install refuses before any Git call.
  writeFileSync(join(bin, "sh"), "#!/bin/sh\nprintf '%s\\n' 'flock'\n", { mode: 0o755 });
  const relative = spawnTest(process.execPath, [entry, "--install"], { env, encoding: "utf8" });
  assert.notEqual(relative.status, 0);
  assert.match(relative.stderr, /host tool flock must resolve to an absolute executable: "flock"/);
  assert.equal(existsSync(calls), false, 'no Git or systemctl invocation before refusing the relative executable');
  assert.equal(existsSync(join(env.HOME!, '.config/systemd/user')), false, 'no unit files written');
  // The remaining controls use the real shell supplied before this shim.
  const realEnv = { ...env, PATH: "/usr/bin" };
  for (const answer of ["flock", "./bin/flock", "", "/bin/flock\n/bin/other"]) {
    const probe = infrastructureProbes((command, args, options) => {
      assert.equal(command, "sh");
      assert.deepEqual(args, ["-c", 'command -v "$1"', "sh", "flock"]);
      assert.equal(options.env, env);
      return { pid: 0, output: [null, answer, ""], stdout: answer, stderr: "", status: 0, signal: null };
    });
    assert.throws(() => hostTool("flock", env, probe), /host tool flock must resolve to an absolute executable/);
  }
  assert.throws(() => hostTool("nts-missing-unit-tool", realEnv), /locate host tool nts-missing-unit-tool.*exited (?:1|127)/);
});

test("each part's records unit and the nightly benchmarks' unit have one name, so a second cannot start while one runs, and every unit runs at the controller's priority", () => {
  assert.deepEqual([recordsUnitName("core"), recordsUnitName("wide"), BENCH_UNIT], ["nts-full-check-records-core", "nts-full-check-records-wide", "nts-full-check-bench"]);
  assert.deepEqual(lowPriority("0-3,6-31"), ["Nice=19", `CPUWeight=${CPU_WEIGHT["full-check"]}`, "IOWeight=20", "CPUAffinity=0-3,6-31", `OOMScoreAdjust=${OOM_SCORES["full-check"]}`, "LimitCORE=0"]);
  assert.equal(CPU_WEIGHT["full-check"], 10, "the full check's units carry the lowest rank's CPU weight");
});

test("the unit's options", () => {
  assert.deepEqual(parseUnitOptions(["--install", "--nightly-at=04:00"]),
    { install: true, schedule: { nightly: "04:00", cadence: CADENCE } });
  assert.throws(() => parseUnitOptions(["--wide-at=12:00"]), /unknown argument/);
  assert.throws(() => parseUnitOptions(["--bench-wait=60"]), /unknown argument/, "the benchmarks stay due until the next nightly slot; no wait bounds them");
  assert.throws(() => parseUnitOptions(["--memory-high=lots"]), /unknown argument/);
  assert.throws(() => parseUnitOptions(["--memory-high=16G"]), /unknown argument/, "a caller cannot restore MemoryHigh");
});
