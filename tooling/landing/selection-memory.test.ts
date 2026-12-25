import { startTestUnit, testUserManager } from "../gate/test-unit.ts";
// The memory a landing selection takes (selection-memory.ts): its key and
// rank per caller, its place in the machine's line among every rank's work,
// and, in a unit of its own, its measured peak charged to its started entry
// and written under its key.
//
//   node --test tooling/landing/selection-memory.test.ts
import { test, type TestContext } from "node:test";
import assert from "node:assert/strict";
import { spawn, type ChildProcess } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { closeSelection, holdSelection, SELECTION_KEY, SELECTION_RANK, selectionJob } from "./selection-memory.ts";
import { lineStatus } from "../gate/admit.ts";
import { gateEnvironment } from "../gate/canonical-environment.ts";
import { JOB_ENV, LOG_DIR, lineView } from "../gate/live-admission.ts";
import { admitJob } from "../gate/job-admission.ts";
import { PRIORITIES, PRIORITY_ENV } from "../gate/ranks.ts";
import { historyFile, jobPeak, readCostHistory, writeCostHistory } from "../gate/step-scheduling.ts";
import { removable } from "../gate/run-temporary.ts";
import { hostObservations } from "../gate/host-observations.ts";
import { declareOwnMembers, fixedMembersUnitCommand } from "../gate/test-cgroup-members.ts";
import { assignTestValues, fixtureEnvironment, testEnvironment } from "../gate/test-environment.ts";
import { ownMemory, withoutHanded } from "../gate/test-memory.ts";
import { newTestScratch, testScratch } from "../gate/test-scratch.ts";
import { waitFor } from "../gate/test-wait.ts";
import { toolingSliceArgs, stopToolingSlice } from "../gate/tooling-slice.ts";
import { GateScopes } from "../gate/scopes/step-scope.ts";

const GiB = 2 ** 30, MiB = 2 ** 20;
const SELECTION = new URL("./selection-memory.ts", import.meta.url).href;
const JOBS = new URL("../gate/job-admission.ts", import.meta.url).href;
const rankOf = (priority: string) => (PRIORITIES as readonly string[]).indexOf(priority);

test("each caller's selection reserves under one key, at the rank its code names, against the history of the tree it selects for", () => {
  const shell = { CARGO_TARGET_DIR: "/elsewhere", [PRIORITY_ENV]: "full-check", KEPT: "yes" };
  const service = selectionJob("service", "a".repeat(40), "/landing/target", shell);
  const dry = selectionJob("dry-run", "c".repeat(40), "/tree/target", shell);
  const owed = selectionJob("owed-tests", "c".repeat(40), "/tree/target", shell);
  assert.deepEqual([service.request, dry.request, owed.request], [
    { key: SELECTION_KEY, what: `landing selection of ${"a".repeat(12)}` },
    { key: SELECTION_KEY, what: `landing selection of ${"c".repeat(12)} (--dry-run)` },
    { key: SELECTION_KEY, what: `landing selection of ${"c".repeat(12)} (--owed-tests)` },
  ]);
  assert.deepEqual([service.env[PRIORITY_ENV], dry.env[PRIORITY_ENV], owed.env[PRIORITY_ENV]], ["landing", "agent", "agent"],
    "the shell's rank never reaches it");
  assert.deepEqual([service.env.CARGO_TARGET_DIR, dry.env.CARGO_TARGET_DIR, owed.env.CARGO_TARGET_DIR], ["/landing/target", "/tree/target", "/tree/target"]);
  assert.equal(service.env.KEPT, "yes");
  assert.equal(shell[PRIORITY_ENV], "full-check", "the caller's environment is not changed");
  assert.ok(rankOf(SELECTION_RANK.service) < rankOf("culprit-search") && rankOf("culprit-search") < rankOf(SELECTION_RANK["dry-run"]),
    "a landing's selection outranks a culprit search's probe, which outranks an agent's selection");
});

/** A child process that holds a selection (or, given a key, a plain job at its environment's rank) until its stdin ends. */
const HOLD = `const [selection, jobs, kind, a, b, c] = process.argv.slice(1);
const { once } = await import("node:events");
let held;
if (kind === "selection") { const { holdSelection } = await import(selection); held = await holdSelection(a, b, c, { report: line => process.stdout.write(line + "\\n") }); }
else { const { admitJob } = await import(jobs); held = await admitJob({ key: a, what: b }, { report: line => process.stdout.write(line + "\\n") }); }
process.stdout.write("admitted\\n");
process.stdin.resume(); await once(process.stdin, "end");
held.release(); await held.closed;`;

function queueFixture(t: TestContext) {
  const root = testScratch(t, "selection-memory");
  // 3 GiB available: below the start floor, so every job waits.
  const memory = ownMemory(join(root, "memory"), { availableKiB: 3 * 2 ** 20 });
  const env = { ...withoutHanded({ ...testEnvironment(), ...memory }) };
  declareOwnMembers(env, [process.pid]);
  mkdirSync(memory.NTS_GATE_COSTS_DIR, { recursive: true });
  // Its earlier runs held 8 GiB: a started selection still takes about that.
  assert.equal(writeCostHistory(historyFile(env), { jobs: [{ key: SELECTION_KEY, peak: 8 * GiB }] }), undefined);
  const children: ChildProcess[] = [];
  t.after(async () => { for (const child of children) if (child.exitCode === null && child.signalCode === null) { const ended = once(child, "exit"); child.kill("SIGKILL"); await ended; } });
  const start = (args: string[], rank?: string) => {
    const child = spawn(process.execPath, ["--input-type=module", "-e", HOLD, SELECTION, JOBS, ...args],
      { env: rank ? { ...env, [PRIORITY_ENV]: rank } : env, stdio: ["pipe", "pipe", "pipe"] });
    children.push(child);
    let out = "", err = "";
    child.stdout!.setEncoding("utf8").on("data", data => { out += data; });
    child.stderr!.setEncoding("utf8").on("data", data => { err += data; });
    const ended = once(child, "exit");
    return { get out() { return out; }, stopped: () => child.exitCode !== null ? `exited ${child.exitCode}: ${err}` : undefined,
      end: async () => { child.stdin!.end(); const [code] = await ended; assert.equal(code, 0, err); } };
  };
  const line = memory.NTS_MEMORY_LEDGER;
  return { root, env, memory, line, start, reading: (availableGiB: number) => ownMemory(join(root, "memory"), { availableKiB: availableGiB * 2 ** 20 }) };
}

test("a landing's selection starts ahead of a waiting culprit-search probe and an agent's dry run, which says it waits as it starts waiting", async t => {
  const f = queueFixture(t);
  const dry = f.start(["selection", "dry-run", "d".repeat(40), join(f.root, "tree/target")]);
  await waitFor("the dry run to wait", () => lineView(f.line).waiting.length === 1, { stopped: dry.stopped });
  const probe = f.start(["job", "culprit-probe", "culprit-search probe"], "culprit-search");
  await waitFor("the probe to wait", () => lineView(f.line).waiting.length === 2, { stopped: probe.stopped });
  const service = f.start(["selection", "service", "e".repeat(40), join(f.root, "landing/target")]);
  await waitFor("the service's selection to wait", () => lineView(f.line).waiting.length === 3, { stopped: service.stopped });
  await waitFor("the dry run to say what it waits for", () => /memory: landing selection of d{12} \(--dry-run\) waits \(agent\)/.test(dry.out), { stopped: dry.stopped });
  assert.deepEqual(lineView(f.line).waiting.map(entry => [entry.what, entry.rank]), [
    [`landing selection of ${"e".repeat(12)}`, "landing"],
    ["culprit-search probe", "culprit-search"],
    [`landing selection of ${"d".repeat(12)} (--dry-run)`, "agent"],
  ], "the line is in rank order, whatever the arrival order");
  // Room for every one of them: they start one at a time under the line's
  // lock, each only once those ahead of it have left the line.
  f.reading(20);
  await waitFor("all three to start", () => service.out.includes("admitted") && probe.out.includes("admitted") && dry.out.includes("admitted"),
    { stopped: () => service.stopped() ?? probe.stopped() ?? dry.stopped() });
  const starts = readdirSync(join(f.line, LOG_DIR)).flatMap(day => readFileSync(join(f.line, LOG_DIR, day), "utf8").trim().split("\n").map(line => JSON.parse(line)))
    .filter(row => row.kind === "start").map(row => [row.what, row.rank]);
  assert.deepEqual(starts, [
    [`landing selection of ${"e".repeat(12)}`, "landing"],
    ["culprit-search probe", "culprit-search"],
    [`landing selection of ${"d".repeat(12)} (--dry-run)`, "agent"],
  ], "they start in rank order, whatever the arrival order");
  assert.deepEqual(lineView(f.line).started.find(entry => entry.rank === "landing")?.peakBytes, 8 * GiB, "its key's measured peak is in its entry");
  await service.end();
  await probe.end(); await dry.end();
  assert.deepEqual(lineView(f.line), { waiting: [], started: [] });
});

test("a selection closed twice, or inside another job, leaves nothing behind", async t => {
  const f = queueFixture(t);
  f.reading(20);
  const env = { ...f.env };
  const held = await holdSelection("dry-run", "f".repeat(40), join(f.root, "tree/target"), { env, report: () => {} });
  assert.deepEqual(lineView(f.line).started.map(entry => [entry.what, entry.rank, entry.peakBytes]),
    [[`landing selection of ${"f".repeat(12)} (--dry-run)`, "agent", 8 * GiB]]);
  await closeSelection(held);
  await closeSelection(held);
  await closeSelection(undefined);
  assert.deepEqual(lineView(f.line), { waiting: [], started: [] });
  assert.equal(env[JOB_ENV], undefined, "the caller's environment never names it");
  const outer = await admitJob({ key: "outer", what: "outer selection job" }, { env, report: () => {} });
  try {
    const inside = await holdSelection("dry-run", "f".repeat(40), join(f.root, "tree/target"), { env, report: () => {} });
    try {
      assert.equal(inside.inherited, true, "inside a job it is that job");
      assert.deepEqual(lineView(f.line).started.map(entry => entry.id), [outer.id]);
      assert.deepEqual(lineView(f.line).waiting, []);
    } finally { await closeSelection(inside); }
  } finally { await closeSelection(outer); }
  assert.deepEqual(lineView(f.line), { waiting: [], started: [] });
});

/**
 * The kernel control: a real selection in a unit of its own, live resident
 * sampling, a selector child that holds 256 MiB. Its started entry is charged
 * for that child while it runs, and the peak goes to the key's history.
 */
test("a selection's peak is charged to its started entry while it runs and written under its key", async t => {
  const expectedPeak = 192 * MiB;
  // The sidecar publishes in steps of 64 MiB. Even if it published just
  // below the expected peak during allocation, the held charge clears its next step.
  const childBytes = expectedPeak + 64 * MiB;
  const root = newTestScratch("selection-memory-live"), units: string[] = [];
  const memory = ownMemory(join(root, "memory"), { availableKiB: 8 * 2 ** 20, totalKiB: 32 * 2 ** 20, resident: { kind: "live" } });
  const env = gateEnvironment(fixtureEnvironment(t, { [JOB_ENV]: undefined }), { run: join(root, "canonical"), standalone: true, owned: memory }).env;
  const scopes = new GateScopes(env, { rank: SELECTION_RANK["dry-run"] }); assignTestValues(env, { NTS_TOOLING_SLICE: scopes.slice });
  t.after(() => {
    for (const unit of units) testUserManager("systemctl", ["stop", unit], { env: fixtureEnvironment(t) });
    stopToolingSlice(scopes.slice);
    removable(root); rmSync(root, { recursive: true, force: true });
  });
  const ready = join(root, "ready"), release = join(root, "release");
  writeFileSync(release, "");
  // The selection blocks in a synchronous child as the real one does; its
  // sampler measures it on a separate thread. The child installs its release
  // watcher before announcing readiness.
  const body = `const {holdSelection,closeSelection}=await import(${JSON.stringify(SELECTION)});
const {spawnSync}=await import('node:child_process');
const hold=await holdSelection('dry-run','${"a".repeat(40)}',${JSON.stringify(join(root, "tree/target"))},{report:line=>process.stderr.write(line+'\\n')});
const child=spawnSync(process.execPath,['-e',"const fs=require('node:fs'),held=Buffer.alloc(${childBytes},1);const w=fs.watch(process.argv[2],()=>{w.close();process.stdout.write(String(held.length));});fs.writeFileSync(process.argv[1],'ready');",${JSON.stringify(ready)},${JSON.stringify(release)}],{encoding:'utf8'});
await closeSelection(hold);
process.stdout.write(JSON.stringify({held:Number(child.stdout),status:child.status}));`;
  const unit = `nts-test-selection-memory-${randomUUID()}`; units.push(unit);
  const setenv = Object.entries(env).filter((pair): pair is [string, string] => pair[1] !== undefined).map(([key, value]) => `--setenv=${key}=${value}`);
  const {ended,stopped} = startTestUnit([...toolingSliceArgs(env, SELECTION_RANK["dry-run"]), `--unit=${unit}`, "--collect", "--quiet", "--wait", "--pipe",
    "--property=LimitCORE=0", "--property=CPUAffinity=0-3 6-31", "--property=TimeoutStopSec=5s",
    ...setenv, ...fixedMembersUnitCommand([process.execPath, "--input-type=module", "-e", body])], { env: fixtureEnvironment(t) });
  await waitFor("the selector child to hold its memory", () => existsSync(ready), { stopped });
  // While it runs, the line's status charges the selection's started entry for it, at an agent's rank.
  let charged: ReturnType<typeof lineStatus>["started"][number] | undefined;
  await waitFor("the selection's started entry to be charged for its child", () => {
    charged = lineStatus(env).started.find(entry => entry.what === `landing selection of ${"a".repeat(12)} (--dry-run)`);
    return (charged?.charge_bytes ?? 0) >= childBytes;
  }, { stopped });
  assert.deepEqual([charged?.rank, charged?.key, charged?.peak_bytes], ["agent", SELECTION_KEY, null], "an agent's, never measured before");
  // Wait for the sampler's publication for that same start before releasing the child.
  await waitFor("the selection's sampler to see its child", () =>
    (lineStatus(env).started.find(entry => entry.id === charged!.id)?.sampled_peak_bytes ?? 0) >= expectedPeak, { stopped });
  writeFileSync(release, "go");
  const {status:code,stdout:out,stderr:err} = await ended;
  assert.equal(code, 0, err);
  const result = JSON.parse(out);
  assert.deepEqual([result.held, result.status], [childBytes, 0], err);
  const history = readCostHistory(historyFile(memory));
  const kept = history.jobs.get(SELECTION_KEY);
  assert.ok(kept, `the peak went to ${SELECTION_KEY}'s history: ${err}`);
  assert.ok(kept.observations.at(-1)!.peak >= expectedPeak, `its peak counts its selector child: ${kept.observations.at(-1)!.peak}`);
  assert.ok((jobPeak(history, SELECTION_KEY, hostObservations(memory).memory().totalBytes) ?? 0) >= expectedPeak, "and is its next run's measured peak");
  assert.deepEqual(lineView(memory.NTS_MEMORY_LEDGER), { waiting: [], started: [] });
  assert.equal(readFileSync(release, "utf8"), "go");
});
