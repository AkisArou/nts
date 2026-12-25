import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { systemdEnvironment } from "../gate/environment.ts";
import { generatedJavaScript } from "../gate/generated-javascript.ts";
import { keyPeak } from "../gate/job-admission.ts";
import { hostObservations } from "../gate/host-observations.ts";
import { alive, decideStart, readLine, readStarted, type AdmissionObservation, type Waiter } from "../gate/live-admission.ts";
import { COMPILE_ARMS } from "../gate/compile-counter.ts";
import { fixtureEnvironment } from "../gate/test-environment.ts";
import { ownMemory, withoutHanded } from "../gate/test-memory.ts";
import { testScratch } from "../gate/test-scratch.ts";
import { startTestUnit, testUserManager } from "../gate/test-unit.ts";
import { hangDeadline, TEST_HANG_MS, waitFor } from "../gate/test-wait.ts";
import { stopToolingSlice, toolingSliceArgs } from "../gate/tooling-slice.ts";
import { startFixtureSlice } from "../gate/tooling-slice-fixture.ts";
import { RECORD_FAMILIES, recorderRuns } from "./record-pending.ts";
import { recorderCommand } from "./recorder-command.ts";

test("every recorder family declares who admits its commands", () => {
  const routes = {
    "oracle-counts": ["tooling/differential/record-oracles.ts", "command"],
    typescript: ["tooling/census/conformance262.ts", "command", "results/typescript/c/cases.tsv"],
    test262: ["tooling/census/conformance262.ts", "command", "results/test262/c/language.tsv"],
    benchmarks: ["tooling/bench/build-records.ts", "command"],
    "benchmark-runs": ["tooling/differential/check-consumers.ts", "records-benchmark-runs"],
    outcomes: ["tooling/conformance/outcomes-check.ts", "records-outcomes"],
    dex: ["tooling/android/dex-record.ts", "records-dex"],
    "compile-times": ["tooling/gate/compile-counter-calibrate.ts", "command", COMPILE_ARMS.nogc.table],
    "type-checks": ["tooling/gate/tooling-types.ts", "records-type-checks"],
    "rust-selector": ["tooling/gate/rust-selector-write.ts", "records-rust-selector"],
    "full-gate": [null, "no-command"],
    "memory-census": ["tooling/records/memory-census.ts", "command"],
  } as const satisfies Record<keyof typeof RECORD_FAMILIES, readonly [string | null, string, string?]>;
  assert.deepEqual(Object.keys(RECORD_FAMILIES), Object.keys(routes));
  for (const kind of Object.keys(routes) as (keyof typeof routes)[]) {
    const [script, owner, record = "pending"] = routes[kind];
    const runs = recorderRuns(kind, [{ kind, name: "test/one", record }]);
    const { admission } = RECORD_FAMILIES[kind];
    assert.deepEqual(admission, owner === "command" || owner === "no-command" ? owner : { key: owner }, kind);
    if (script === null) {
      assert.deepEqual(runs, [], kind);
      assert.throws(() => recorderCommand(kind, ["unexpected.ts"], admission), new RegExp(kind));
      continue;
    }
    assert.deepEqual(runs.map(args => args[0]), [script], kind);
    const [, argv] = recorderCommand(kind, runs[0]!, admission);
    if (owner === "command") assert.match(argv[0]!, /\/case-bound\.ts$/, kind);
    else {
      assert.match(argv[0]!, /\/admit\.ts$/, kind);
      assert.deepEqual(argv.slice(1, 3), ["--key", owner], kind);
      assert.match(argv[7]!, /\/case-bound\.ts$/, kind);
    }
  }
});

test("after the 02:19Z peers clear, the outer recorder forecast alone holds oracle preparation", () => {
  // Exact available bytes and forecasts from admit-status.json at 02:19:31.592Z.
  const growth: AdmissionObservation["growth"] = [
    { id: "recorder", rank: "full-check", what: "record-pending", bytes: 10_024_308_736 },
    { id: "events", rank: "agent", what: "hir-compare events", bytes: 416_091_560 },
    { id: "fs", rank: "agent", what: "hir-compare fs", bytes: 265_376_800 },
    { id: "web", rank: "agent", what: "hir-compare web-platform", bytes: 297_042_360 },
    { id: "wide", rank: "culprit-search", what: "wide probe", bytes: 9_147_108_352 },
    { id: "build", rank: "agent", what: "landing build", bytes: 3_426_746_368 },
  ];
  const snapshot: AdmissionObservation = {
    availableBytes: 15_097_913_344, memoryFullAvg10: 0, landingChargeBytes: null,
    landingP90Bytes: 0, landingPeaks: { whole: 0, legacy: 0, wholeBytes: 0, legacyBytes: 0 }, landingProtectionBytes: 0, growth,
  };
  const queue = [
    { id: "http", rank: "agent", what: "hir-compare http", arrived: 1, pid: 2695126 },
    { id: "net", rank: "agent", what: "hir-compare net", arrived: 2, pid: 2695396 },
    { id: "frontend", rank: "agent", what: "inner loop frontend", arrived: 3, pid: 3160289 },
    { id: "oracle", rank: "full-check", what: "oracle preparation", arrived: 0, pid: 2366106 },
    { id: "disk", rank: "full-check", what: "disk census", arrived: 1, pid: 2676481 },
    { id: "count", rank: "full-check", what: "hourly count", arrived: 2, pid: 2676696 },
  ] as const;
  const waiting: Waiter[] = queue.map(job => ({ ...job, start: "1", boot: "replay" }));
  const betweenUnits = (observed: AdmissionObservation): AdmissionObservation =>
    ({ ...observed, growth: observed.growth.filter(job => job.id !== "recorder") });
  const agent = decideStart(waiting[0]!, waiting, snapshot);
  assert.equal(agent.start, false);
  assert.equal(agent.roomBytes, 1_545_547_904);
  assert.deepEqual(decideStart(waiting[0]!, waiting, betweenUnits(snapshot)), agent);

  // Let the build and earlier waiters clear, holding availability and all other
  // forecasts fixed. The recorder is still between units in both arms.
  const head = waiting[3]!, remaining = waiting.slice(3);
  const later = { ...snapshot, growth: growth.filter(job => job.id !== "build") };
  const stale = decideStart(head, remaining, later);
  assert.equal(stale.start, false);
  assert.equal(stale.largestGrowth?.id, "recorder");
  assert.equal(decideStart(head, remaining, betweenUnits(later)).start, true);
});

for (const inherited of [false, true]) test(inherited
  ? "a recorder launched under admit.ts keeps its enclosing job and capped slice"
  : "a failed recorder command drains before the transaction admits later families", async t => {
  if (process.platform !== "linux") { t.skip("Linux machine line and oracle session"); return; }
  const unit = "nts-record-admission-" + randomUUID();
  const { slice, group } = startFixtureSlice();
  let running: ReturnType<typeof startTestUnit> | undefined;
  t.after(async () => {
    try {
      if (running) {
        testUserManager("systemctl", ["stop", unit], { env });
        await running.ended;
      }
    } finally { stopToolingSlice(slice); }
  });
  const root = testScratch(t, "record-admission");
  const memoryDir = join(root, "memory");
  const memory = ownMemory(memoryDir, { resident: { kind: "fixed", defaultBytes: 128 * 2 ** 20 } });
  const env = withoutHanded(fixtureEnvironment(t));
  const repo = fileURLToPath(new URL("../..", import.meta.url));
  const preload = join(root, "probe.mjs"), payload = join(root, "record-unit.mjs"), launcher = join(root, "candidate.mjs");
  const after = join(root, "green");
  mkdirSync(after);
  const outcomes = { kind: "outcomes", key: "records-outcomes", status: 9 };
  const units = inherited ? [outcomes] : [
    outcomes,
    { kind: "type-checks", key: "records-type-checks", status: 0 },
    { kind: "oracle-counts", key: "record-oracles", status: 0 },
  ];
  const waitModule = JSON.stringify(new URL("../gate/test-wait.ts", import.meta.url).href);
  const lineModule = JSON.stringify(new URL("../gate/live-admission.ts", import.meta.url).href);
  const records = JSON.stringify(new URL("../gate/durable-record.ts", import.meta.url).href);
  writeFileSync(payload, generatedJavaScript(`
import assert from "node:assert/strict";
import {existsSync} from "node:fs";
import {join} from "node:path";
import {durableRecord} from ${records};
import {admitJob} from ${JSON.stringify(new URL("../gate/job-admission.ts", import.meta.url).href)};
import {JOB_ENV} from ${lineModule};
import {fixtureCgroup} from ${JSON.stringify(new URL("../gate/test-cgroup-members.ts", import.meta.url).href)};
import {waitFor} from ${waitModule};
import {runAsCommand} from ${JSON.stringify(new URL("../differential/command-entry/main.ts", import.meta.url).href)};
runAsCommand(import.meta.url, async () => {
  const [root, key, status] = process.argv.slice(2);
  const lease = key === "record-oracles" ? await admitJob({key, what: "oracle fixture"}) : undefined;
  assert.ok(process.env[JOB_ENV], key + " must start with an admission");
  assert.notEqual(lease?.inherited, true, "the oracle fixture owns its admission");
  try {
    durableRecord(join(root, key + ".started"), {
      job: process.env[JOB_ENV], slice: process.env.NTS_TOOLING_SLICE, cgroup: fixtureCgroup(),
    });
    await waitFor(key + " release", () => existsSync(join(root, key + ".finish")));
    return Number(status);
  } finally { lease?.release(); await lease?.closed; }
});
`));
  writeFileSync(preload, generatedJavaScript(`
import {existsSync} from "node:fs";
import {join} from "node:path";
import {durableRecord} from ${records};
import {JOB_ENV} from ${lineModule};
import {outcomesFamily} from ${JSON.stringify(new URL("../conformance/outcomes-record-family.ts", import.meta.url).href)};
import {typeChecksFamily} from ${JSON.stringify(new URL("../gate/type-checks-record-family.ts", import.meta.url).href)};
import {oracleFamily} from ${JSON.stringify(new URL("../differential/oracle-record-family.ts", import.meta.url).href)};
import {waitFor} from ${waitModule};
const root = ${JSON.stringify(root)};
if (JSON.parse(process.env.NTS_ORACLE_DEPENDENCIES).seal) {
  const families = {outcomes: outcomesFamily, "type-checks": typeChecksFamily, "oracle-counts": oracleFamily};
  // Substitute pending rows and leaf commands in this fixture process. The
  // real CLI still selects families, dispatches them and judges their exits.
  for (const {kind,key,status} of ${JSON.stringify(units)}) {
    Object.assign(families[kind], {
      pending: () => [{name: key, record: "fixture-pending-" + key + ".json"}],
      files: () => [],
      refresh: undefined,
      afterRun: undefined,
      runs: () => [[${JSON.stringify(payload)}, root, key, String(status)]],
    });
  }
  durableRecord(join(root, "ready"), {
    job: process.env[JOB_ENV] ?? null, slice: process.env.NTS_TOOLING_SLICE ?? null,
  });
  await waitFor("recorder launch", () => existsSync(join(root, "launch")));
}
`));
  const command = [process.execPath, "--import", preload, fileURLToPath(new URL("./record-pending.ts", import.meta.url)),
    "--after", "core", after, ...units.map(unit => unit.kind)];
  const request = {
    tree: repo, run: join(root, "candidate"), discardTemporary: true,
    owned: { ...memory, NTS_BIN: "fixture-pin", NTS_TOOLING_SLICE: slice },
    command: inherited ? [process.execPath, fileURLToPath(new URL("../gate/admit.ts", import.meta.url)),
      "--key", "manual-records", "--memory-max", "8G", "--", ...command] : command,
  };
  writeFileSync(launcher, generatedJavaScript(`
import {candidateCommand} from ${JSON.stringify(new URL("../landing/candidate-environment.ts", import.meta.url).href)};
import {declareOwnMembers} from ${JSON.stringify(new URL("../gate/test-cgroup-members.ts", import.meta.url).href)};
const request = ${JSON.stringify(request)};
declareOwnMembers(request.owned, [process.pid]);
const result = candidateCommand(process.execPath, request, process.env);
process.stdout.write(result.stdout ?? "");
process.stderr.write(result.stderr ?? "");
if (result.error) throw result.error;
process.exitCode = result.status ?? 1;
`));
  running = startTestUnit([`--unit=${unit}`, "--collect", "--wait", "--pipe", "-p", "LimitCORE=0",
    ...toolingSliceArgs({ NTS_TOOLING_SLICE: slice }, "agent"),
    ...systemdEnvironment(env), "--", process.execPath, launcher], { env });
  const options = { deadline: hangDeadline(TEST_HANG_MS), stopped: running.stopped };
  const dir = memory.NTS_MEMORY_LEDGER;
  const ready = join(root, "ready");
  await waitFor("sealed recorder", () => existsSync(ready), options);
  const handoff = JSON.parse(readFileSync(ready, "utf8"));
  const [outer] = readStarted(dir, alive);
  if (inherited) {
    assert.equal(outer?.key, "manual-records");
    assert.ok(outer && "cgroup" in outer.measure);
    assert.ok(outer.measure.cgroup.startsWith(group + "/"), "the capped job belongs to the fixture slice");
    assert.deepEqual(handoff, { job: outer.id, slice: basename(outer.measure.cgroup) });
  } else {
    assert.deepEqual(handoff, { job: null, slice });
    assert.deepEqual(readStarted(dir, alive), []);
  }
  ownMemory(memoryDir, { availableKiB: 0 });
  writeFileSync(join(root, "launch"), "");
  for (const { key } of units) {
    const path = (phase: string) => join(root, key + "." + phase);
    if (!inherited) {
      await waitFor(key + " waiting in the line", () => readLine(dir, alive).length === 1, options);
      assert.equal(existsSync(path("started")), false);
      assert.deepEqual(readStarted(dir, alive), []);
      ownMemory(memoryDir);
    }
    const expectedKey = inherited ? "manual-records" : key;
    await waitFor(key + " sampled", () => existsSync(path("started")) &&
      readStarted(dir, alive).some(job => job.key === expectedKey && (job.sampledPeak ?? 0) > 0), options);
    const observed = JSON.parse(readFileSync(path("started"), "utf8"));
    assert.deepEqual(readStarted(dir, alive).map(job => [job.key, job.id]), [[expectedKey, observed.job]]);
    assert.ok(observed.cgroup.startsWith(group + "/"), "the leaf command belongs to the fixture slice");
    if (inherited) {
      assert.ok(outer && "cgroup" in outer.measure);
      assert.equal(observed.slice, handoff.slice);
      assert.ok(observed.cgroup.startsWith(outer.measure.cgroup + "/"), "leaf command is under the enclosing cap");
      assert.deepEqual(readLine(dir, alive), []);
    }
    // Close the floor again before the command exits. The next family must
    // wait in the line, with the previous entry already drained.
    ownMemory(memoryDir, { availableKiB: 0 });
    writeFileSync(path("finish"), "");
  }
  const result = await running.ended;
  assert.equal(result.status, 1, result.stdout + result.stderr);
  assert.match(result.stdout, /^  outcomes: the recorder exited 9$/m);
  assert.match(result.stdout, /^record-pending: 0 row\(s\) recorded, 1 problem\(s\); nothing is committed$/m);
  assert.deepEqual(readLine(dir, alive), []);
  assert.deepEqual(readStarted(dir, alive), []);
  if (inherited) {
    assert.ok((keyPeak("manual-records", memory, hostObservations(memory)) ?? 0) > 0);
    assert.equal(keyPeak("records-oracle-setup", memory, hostObservations(memory)), null);
    assert.equal(keyPeak("records-outcomes", memory, hostObservations(memory)), null);
  } else {
    for (const { key } of units) assert.ok((keyPeak(key, memory, hostObservations(memory)) ?? 0) > 0, key + " was measured");
  }
});
