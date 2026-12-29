import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { test } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseLineStatus } from "../gate/admit.ts";
import { gateEnvironment } from "../gate/canonical-environment.ts";
import { durableRecord } from "../gate/durable-record.ts";
import { generatedJavaScript } from "../gate/generated-javascript.ts";
import { hostEnvironment } from "../gate/host-environment.ts";
import type { HostObservationFixture } from "../gate/host-observations.ts";
import { lineView } from "../gate/live-admission.ts";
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
const ADMIT = fixtureInput(new URL("../gate/admit.ts", import.meta.url), { dataNamespaces: {} });
const REPO = fileURLToPath(new URL("../../", import.meta.url));
const FIXTURE = "tests/programs/hold-measurement";
const GiB_KIB = 2 ** 20;
const RECORDER_PEAK = 3_196_223_488;
const PLANNER_SAMPLE = 256 * 2 ** 20;

test("a named recording releases planning, then records through the machine's line with its borrowed forecast while another holds the measurement CPUs", async t => {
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
  copyModuleClosure([RECORDER, ADMIT], tree);
  const recorder = join(tree, relative(REPO, fileURLToPath(RECORDER.url)));
  // The real recorder entry and admit.ts; the private fixture gives recordAll
  // a whole-program answer. The measurement mutex stays held by this test
  // throughout: recording must not wait for it.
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

  await waitFor("the recorder enters recording beside a held measurement mutex", () => existsSync(measuring), options);
  const active = parseLineStatus(status(true));
  assert.equal(active.started.length, 1, "one admission during measurement");
  const [job] = active.started;
  assert.ok(job);
  assert.equal(job.id, JSON.parse(readFileSync(measuring, "utf8")).job, "the recorder inherits its line admission");
  assert.equal(job.key, "record-oracles");
  assert.equal(job.peak_bytes, RECORDER_PEAK, "planning must not shadow the borrowed recording forecast");
  assert.equal(job.to_come_bytes, RECORDER_PEAK);
  assert.deepEqual(job.borrowed, { "record-oracles": [borrowed] });
  assert.deepEqual(active.measurement_waiting, [], "recording holds no CPU ticket");
  assert.equal(planning.started[0]!.key, "record-oracles-plan");
  const local = readCostHistory(historyFile(memory));
  assert.deepEqual([...local.jobs.keys()], ["record-oracles-plan"], "the planner writes only to its own history key");
  assert.equal(jobPeak(local, "record-oracles-plan", machine), PLANNER_SAMPLE);
  assert.equal(jobPeak(readCostHistory(borrowed), "record-oracles", machine), RECORDER_PEAK);

  writeFileSync(finish, "");
  const result = await running.ended;
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.equal(readFileSync(join(lock, "pid"), "utf8"), String(process.pid), "recording never touched the measurement mutex");
  assert.deepEqual(lineView(ledger), { waiting: [], started: [] });
});
