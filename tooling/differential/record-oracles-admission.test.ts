import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, rmdirSync, rmSync, unlinkSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { test } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseLineStatus } from "../gate/admit.ts";
import { gateEnvironment } from "../gate/canonical-environment.ts";
import { durableRecord } from "../gate/durable-record.ts";
import { generatedJavaScript } from "../gate/generated-javascript.ts";
import { hostEnvironment } from "../gate/host-environment.ts";
import type { HostObservationFixture } from "../gate/host-observations.ts";
import { admitJob } from "../gate/job-admission.ts";
import { lineView, lockLine } from "../gate/live-admission.ts";
import { measurementQueue } from "../gate/measurement-admission.ts";
import { copyModuleClosure } from "../gate/module-closure-fixture.ts";
import { fixtureInput } from "../gate/reader-inputs/main.ts";
import { discardRunTemporary, removable } from "../gate/run-temporary.ts";
import { historyFile, jobPeak, readCostHistory, shareHistory, writeCostHistory } from "../gate/step-scheduling.ts";
import { fixedMembersUnitCommand } from "../gate/test-cgroup-members.ts";
import { fixtureEnvironment } from "../gate/test-environment.ts";
import { ownMemory } from "../gate/test-memory.ts";
import { newTestScratch } from "../gate/test-scratch.ts";
import { startTestUnit, testUserManager } from "../gate/test-unit.ts";
import { hangDeadline, spawnTest, TEST_HANG_MS, waitFor } from "../gate/test-wait.ts";
import { toolingSliceArgs } from "../gate/tooling-slice.ts";
import { GENERATOR } from "./oracle-record-paths.ts";
import { oracleWorkspaceFixture } from "./oracle-workspace-fixture.ts";

const RECORDER = fixtureInput(new URL("./record-oracles.ts", import.meta.url), { dataNamespaces: {} });
const WRAPPER = fixtureInput(new URL("../gate/with-lock.sh", import.meta.url), { dataNamespaces: {} });
const ADMIT = fixtureInput(new URL("../gate/admit.ts", import.meta.url), { dataNamespaces: {} });
const REPO = fileURLToPath(new URL("../../", import.meta.url));
const FIXTURE = "tests/programs/hold-measurement";
const GiB_KIB = 2 ** 20;
const RECORDER_PEAK = 3_196_223_488;
const PLANNER_SAMPLE = 256 * 2 ** 20;

test("a named recording releases planning before the CPU wait and borrows its measurement forecast", async t => {
  if (process.platform !== "linux") { t.skip("Linux measurement admission"); return; }
  const root = newTestScratch("record-oracles-admission");
  const source = fixtureEnvironment(t), home = join(root, "home"), lock = join(root, "lock.d"), tree = join(root, "tree");
  const memoryDir = join(root, "memory"), planner = join(root, "planner.mjs");
  const observed = join(root, "planning"), plan = join(root, "plan");
  const measure = join(root, "measure.mjs"), measuring = join(root, "measuring"), finish = join(root, "finish");
  mkdirSync(home);
  mkdirSync(lock);
  writeFileSync(join(lock, "pid"), String(process.pid));
  const machine = 32 * GiB_KIB * 1024;
  const observeMemory = (availableGiB: number, resident?: HostObservationFixture["resident"]) => ownMemory(memoryDir, {
    availableKiB: availableGiB * GiB_KIB, totalKiB: machine / 1024,
    ...(resident ? { resident } : {}),
  });
  const memory = observeMemory(20), ledger = memory.NTS_MEMORY_LEDGER;
  const { resident } = JSON.parse(readFileSync(memory.NTS_HOST_OBSERVATIONS, "utf8")) as HostObservationFixture;
  assert.equal(resident.kind, "fixed");
  const borrowed = historyFile({ ...memory, NTS_GATE_COSTS_DIR: join(root, "peer-costs") });
  assert.equal(writeCostHistory(borrowed, { jobs: [{ key: "record-oracles", peak: RECORDER_PEAK }] }), undefined);
  assert.equal(shareHistory(ledger, borrowed), undefined);
  const units: { unit: string; running: ReturnType<typeof startTestUnit> }[] = [];
  let environment: ReturnType<typeof gateEnvironment> | undefined;
  t.after(async () => {
    try {
      for (const { unit, running } of units.reverse()) {
        testUserManager("systemctl", ["stop", unit], { env: source });
        await running.ended;
      }
    } finally {
      if (environment) discardRunTemporary(environment.temporary, home, environment.observations);
      removable(root);
      rmSync(root, { force: true, recursive: true });
    }
  });
  const { cache } = oracleWorkspaceFixture(t, tree, { mode: "private", coldInstall: true });
  copyModuleClosure([RECORDER, WRAPPER, ADMIT], tree);
  const recorder = join(tree, relative(REPO, fileURLToPath(RECORDER.url)));
  const wrapper = join(tree, relative(REPO, fileURLToPath(WRAPPER.url)));
  // Use the real joint lock and recorder entry. The private fixture skips
  // quiet-core sampling and gives recordAll a whole-program answer on this CPU.
  const wrapperScript = readFileSync(wrapper, "utf8");
  assert.match(wrapperScript, /^    quiet_arg=$/m);
  writeFileSync(wrapper, wrapperScript.replace(/^    quiet_arg=$/m, "    quiet_arg=--measurement-no-quiet"));
  const recorderScript = readFileSync(recorder, "utf8");
  const measureCall = "await recordAll(resolve(first), resolve(second))";
  assert.ok(recorderScript.includes(measureCall));
  writeFileSync(recorder, recorderScript.replace(measureCall,
    `await recordAll(resolve(first), resolve(second), async () => { throw Error("expected a whole program"); }, (await import(${JSON.stringify(pathToFileURL(measure).href)})).measureWhole)`));
  mkdirSync(join(tree, FIXTURE, "src"), { recursive: true });
  mkdirSync(join(tree, "benchmarks/cases"), { recursive: true });
  mkdirSync(dirname(join(tree, GENERATOR)), { recursive: true });
  durableRecord(join(tree, GENERATOR), { version: 1, generator_version: 1, generator_digest: "0".repeat(32), seed: null });
  writeFileSync(join(tree, FIXTURE, "tsconfig.json"), '{"files":["src/main.ts"]}\n');
  writeFileSync(join(tree, FIXTURE, "src/main.ts"), 'console.log("fixture");\n');
  environment = gateEnvironment({ ...hostEnvironment(source), HOME: home }, { run: join(home, ".cache/run"), standalone: true, oracleRoot: tree,
    owned: { ...memory, ...cache.owned, NTS_MEASUREMENT_LOCK: lock, NTS_ORACLE_PLAN_BIN: planner } });
  const env = environment.env;
  // The fake planner waits on a file so the test observes the registration
  // while planning is active in the recorder's sealed environment.
  writeFileSync(planner, `#!${process.execPath}\n` + generatedJavaScript(`
import {existsSync} from "node:fs";
import {resolve} from "node:path";
import {durableRecord} from ${JSON.stringify(new URL("../gate/durable-record.ts", import.meta.url).href)};
import {waitFor} from ${JSON.stringify(new URL("../gate/test-wait.ts", import.meta.url).href)};
const source=${JSON.stringify(`${FIXTURE}/src/main.ts`)}, entry=resolve(source), backend=process.env.NTS_BACKEND;
if(backend==="c"&&process.env.NTS_RC==="0")durableRecord(${JSON.stringify(observed)},{job:process.env.NTS_MACHINE_JOB});
await waitFor("release the planner",()=>existsSync(${JSON.stringify(plan)}));
process.stdout.write(JSON.stringify({entry,source})+"\\n"+JSON.stringify({version:1,backend,source,entry,
  source_digest:"a".repeat(32),seed:null,generator_version:1,generator_digest:"0".repeat(32),
  case_key:"b".repeat(32),case_count:0,cases:[],signature:[],driver:""}));
`), { mode: 0o700 });
  writeFileSync(measure, generatedJavaScript(`
import {existsSync} from "node:fs";
import {durableRecord} from ${JSON.stringify(new URL("../gate/durable-record.ts", import.meta.url).href)};
import {waitFor} from ${JSON.stringify(new URL("../gate/test-wait.ts", import.meta.url).href)};
export async function measureWhole() {
  durableRecord(${JSON.stringify(measuring)}, {job:process.env.NTS_MACHINE_JOB});
  await waitFor("finish the measurement", () => existsSync(${JSON.stringify(finish)}));
  return {cpu:[0,0],answer:{stdout_sha256:"0".repeat(64),stdout_bytes:0,exit_code:0}};
}
`));
  const setenv = Object.entries(env).filter((entry): entry is [string, string] => entry[1] !== undefined)
    .map(([key, value]) => `--setenv=${key}=${value}`);
  const launch = (label: string, command: string[]) => {
    const unit = `nts-record-oracles-${label}-${randomUUID()}`;
    const running = startTestUnit([`--unit=${unit}`, "--collect", "--wait", "--pipe", "--quiet", "-p", "LimitCORE=0",
      "-p", "CPUAffinity=0-3 6-31", `--working-directory=${tree}`, ...toolingSliceArgs(source, "agent"), ...setenv,
      ...fixedMembersUnitCommand(command)], { env: source });
    units.push({ unit, running });
    return { unit, running };
  };
  const { running } = launch("admission", [process.execPath, recorder, FIXTURE]);
  const options = { deadline: hangDeadline(TEST_HANG_MS), stopped: running.stopped };
  const status = (json: boolean) => {
    const result = spawnTest(process.execPath, [fileURLToPath(ADMIT.url), "--status", ...(json ? ["--json"] : [])], { env, encoding: "utf8" });
    assert.equal(result.status, 0, result.stderr);
    return result.stdout;
  };
  await waitFor("named planner", () => existsSync(observed), options);
  const planning = parseLineStatus(status(true));
  const observedJob = JSON.parse(readFileSync(observed, "utf8")).job;
  assert.equal(planning.started.length, 1, "one admission during planning");
  assert.equal(planning.started[0]!.id, observedJob, "the sealed planner inherits that job");
  observeMemory(20, { ...resident, processes: { [planning.started[0]!.owner_pid]: PLANNER_SAMPLE } });
  writeFileSync(plan, "");

  const tickets = measurementQueue(lock, ledger);
  await waitFor("the recorder's live CPU ticket", () => existsSync(tickets) && parseLineStatus(status(true)).measurement_waiting.length === 1, options);
  const waiting = parseLineStatus(status(true));
  assert.match(waiting.measurement_waiting[0]!.what, /^measurement record-oracles:/);
  assert.deepEqual(waiting.started, [], "the CPU waiter has no started entry or growth");
  assert.deepEqual(waiting.line, [], "the CPU ticket does not order memory starts");
  assert.match(status(false), /waiting for measurement CPUs \(1\):\n.*measurement record-oracles:/);
  assert.deepEqual(planning.measurement_waiting, []);

  observeMemory(0);
  const ordinaryEnv = { ...env };
  const landingEnv = { ...env, NTS_MEMORY_PRIORITY: "landing" };
  const cancel = new AbortController();
  const started: string[] = [];
  const ordinary = admitJob({ key: "ordinary", what: "ordinary beside recorder" }, { env: ordinaryEnv, signal: cancel.signal })
    .then(job => { started.push("ordinary"); return job; });
  const landing = admitJob({ key: "landing-control", what: "landing beside recorder" }, { env: landingEnv, signal: cancel.signal })
    .then(job => { started.push("landing"); return job; });
  const completed = Promise.allSettled([ordinary, landing]);
  try {
    await waitFor("landing and ordinary memory waiters", () => lineView(ledger).waiting.length === 2, options);
    assert.deepEqual(parseLineStatus(status(true)).line.map(job => job.rank), ["landing", "agent"]);
    observeMemory(5);
    await waitFor("landing and ordinary starts", () => started.length === 2, options);
    const jobs = await completed;
    for (const result of jobs) if (result.status === "rejected") throw result.reason;
    assert.deepEqual(started, ["landing", "ordinary"]);
    assert.equal(parseLineStatus(status(true)).measurement_waiting[0]!.id, waiting.measurement_waiting[0]!.id);
  } finally {
    cancel.abort();
    for (const result of await completed) if (result.status === "fulfilled") {
      try { result.value.release(); } finally { await result.value.closed; }
    }
  }

  const probe = launch("liveness", ["sh", wrapper, "--wait", "--key", "record-oracles-liveness", "true"]);
  await waitFor("second CPU waiter", () => parseLineStatus(status(true)).measurement_waiting.length === 2, { ...options, stopped: probe.running.stopped });
  const doomed = parseLineStatus(status(true)).measurement_waiting.find(job => job.what.startsWith("measurement record-oracles-liveness:"));
  assert.ok(doomed);
  // Keep the live recorder's next poll from pruning the dead ticket before
  // status reads it. This lock belongs to the test's memory line.
  const held = { line: lockLine(ledger) };
  await waitFor("the fixture line lock", () => (held.line ??= lockLine(ledger)) !== null, options);
  assert.ok(held.line);
  try {
    testUserManager("systemctl", ["kill", "--signal=SIGKILL", "--kill-whom=all", probe.unit], { env: source });
    assert.notEqual((await probe.running.ended).status, 0);
    assert.ok(existsSync(join(tickets, `${doomed.id}.json`)), "abrupt death leaves ticket bytes for the liveness check");
    const dead = parseLineStatus(status(true));
    assert.deepEqual(dead.measurement_waiting.map(job => job.id), [waiting.measurement_waiting[0]!.id], "the dead waiter vanishes from status");
    assert.deepEqual(dead.started, []);
  } finally { held.line.release(); }

  unlinkSync(join(lock, "pid"));
  rmdirSync(lock);
  await waitFor("the recorder takes the CPU lock and enters measurement", () => existsSync(measuring), options);
  const active = parseLineStatus(status(true));
  assert.equal(active.started.length, 1, "one admission during measurement");
  const [job] = active.started;
  assert.ok(job);
  assert.equal(job.id, JSON.parse(readFileSync(measuring, "utf8")).job, "the recorder inherits the joint admission");
  assert.equal(job.key, "record-oracles");
  assert.equal(job.peak_bytes, RECORDER_PEAK, "planning must not shadow the borrowed recording forecast");
  assert.equal(job.to_come_bytes, RECORDER_PEAK);
  assert.deepEqual(job.borrowed, { "record-oracles": [borrowed] });
  assert.deepEqual(active.measurement_waiting, []);
  assert.equal(planning.started[0]!.key, "record-oracles-plan");
  const local = readCostHistory(historyFile(memory));
  assert.deepEqual([...local.jobs.keys()], ["record-oracles-plan"], "the planner writes only to its own history key");
  assert.equal(jobPeak(local, "record-oracles-plan", machine), PLANNER_SAMPLE);
  assert.equal(jobPeak(readCostHistory(borrowed), "record-oracles", machine), RECORDER_PEAK);

  writeFileSync(finish, "");
  const result = await running.ended;
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.equal(existsSync(lock), false, "measurement releases its mutex");
  assert.deepEqual(lineView(ledger), { waiting: [], started: [] });
});
