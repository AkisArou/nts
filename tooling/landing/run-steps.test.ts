import { test } from "node:test";
import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import { existsSync, readFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { dirname, join } from "node:path";
import { build } from "../gate/build.ts";
import { clippyTarget } from "../gate/build-targets.ts";
import { ENVIRONMENT_EXPERIMENT } from "../gate/canonical-environment.ts";
import { ENVIRONMENT_CONTEXT } from "../differential/oracle-seal/main.ts";
import { assertDoctestPreparation } from "../gate/doctest-preparation-receipt.ts";
import { prepareGateDoctests } from "../gate/doctest-preparation.ts";
import { FAIL_FAST_STOP } from "../gate/fail-fast.ts";
import { plannedGateSteps } from "../gate/program-oracle-consumers.ts";
import { STEPS } from "../gate/step-table.mjs";
import { GNU_CPU_MEASURE, STEP_CPU_MEASURE } from "../gate/step-time.ts";
import { COST_HISTORY_NAME, readCostHistory, writeCostHistory } from "../gate/step-scheduling.ts";
import { testScratch } from "../gate/test-scratch.ts";
import { assertTestArtifact, testInvocation } from "../gate/test-profile.ts";
import { fixtureContract } from "../gate/verdict-contract-fixture.ts";
import { newWorkerTerminal, workerLifecycle } from "../gate/worker-lifecycle.ts";
import { cancelReason, gateInterruption, launcherEnvironment, liveLandingRunEffects, PROFILE, runLanding, rustTestChargeReceipts, type StepResult } from "./run.ts";
import type { Result } from "./queue.ts";
import { WithdrawalRequested } from "./withdrawal-watch.ts";
import { runnerCanary } from "./run-fixture.ts";
import { missingCall, observedRun, testReservation } from "./run-observations-fixture.ts";
import { writeLandingVerdict, readLandingVerdict } from "./verdict.ts";
import { updateLandingCosts } from "./service.ts";
import { readLandingCosts, type Selection } from "./selection.ts";

const archivedRustTests = {
  name: "tests", verdict: "PASS", exit: 0, signal: null, slots: 2, scope: { populated: 0 },
  memory: { peak_bytes: 9_985_741_760 },
  test_units: {
    forecast: { width: 2, units: ["workspace", "src/b.rs", "src/a.rs", "native"].map(name => ({ name })) },
    observed: { width: { planned: 2, achieved: 2 } },
  },
} as const;
const archiveSummary = (commit: string) => ({
  schema: 1, verdict: "green", environment: { canonical: true }, identities: { commit, dirty: 0 },
  interrupted: null, scope_execution: true, scope_cleanup: { state: "complete" },
});
const archivedCharge = (run: string) =>
  ({ run, targets: ["src/a.rs", "src/b.rs"], width: 2, peak: 9_985_741_760, forecast: null, train: true });

test("the Rust charge bootstrap binds a complete canonical receipt to the exact checked SHA", () => {
  const checked = "a".repeat(40), published = "b".repeat(40);
  const root = "/fixture/runs", run = join(root, checked.slice(0, 12) + "-42");
  const answer: Result = { version: 1, id: "checked", state: "landed", message: "landed", at: "2026-12-01T22:43:00Z",
    sha: checked, tip: published, commits: [checked, published], landing: ["tests"], run };
  const row = archivedRustTests;
  const landing = { run, state: "green", steps: [row] };
  const summary = { ...archiveSummary(checked), steps: [row] };
  const receipts = (gate: unknown, receipt: unknown = landing, result = answer) =>
    rustTestChargeReceipts(root, [result], path => JSON.stringify(path === join(run, "summary.json") ? gate : receipt));
  assert.deepEqual(receipts(summary), [archivedCharge(run)]);
  assert.deepEqual(receipts({ ...summary, identities: { commit: checked.slice(0, 12) + "f".repeat(28), dirty: 0 } }), []);
  assert.deepEqual(receipts({ ...summary, identities: { commit: checked, dirty: 1 } }), []);
  assert.deepEqual(receipts({ ...summary, environment: { canonical: false } }), []);
  assert.deepEqual(receipts({ ...summary, interrupted: "signal SIGTERM" }), []);
  assert.deepEqual(receipts({ ...summary, steps: [{ ...row, verdict: "NOT RUN" }] }), []);
  assert.deepEqual(receipts(summary, { ...landing, steps: [{ ...row, memory: { peak_bytes: 1 } }] }), []);
  assert.deepEqual(receipts(summary, landing, { ...answer, state: "withdrawn" }), []);
});

for (const retried of ["tests", "tooling"] as const) {
  test(`the Rust charge bootstrap uses the accepted tests attempt after retrying ${retried}`, async t => {
    const f = observedRun(), runner = f.candidate.runner;
    const runs = join(f.root, "runs"), run = join(runs, f.commit.slice(0, 12) + "-42");
    const steps = ["tests", "tooling"];
    f.candidate.runner = request => {
      const first = request.run === run;
      const rows = request.owned.NTS_GATE_STEPS!.split(" ").map((name): StepResult => {
        if (first && name === retried) return { name, verdict: "INSTRUMENT", instrument: { kind: "memory-pressure" } };
        return name === "tests" ? archivedRustTests : { name, verdict: "PASS" };
      });
      return runner(request, rows, { ...archiveSummary(f.commit), verdict: first ? "red" : "green" }, { status: first ? 1 : 0 });
    };
    const accepted = await f.execute(steps, { run });
    assert.equal(accepted.state, "green");
    const testsAttempt = retried === "tests" ? 2 : undefined;
    assert.equal(accepted.steps.find(row => row.name === "tests")?.attempt, testsAttempt);
    const receipt = archivedCharge(testsAttempt ? join(run, "attempt-2") : run);
    const answer: Result = { version: 1, id: "checked", state: "landed", message: "landed", at: "2026-12-01T22:43:00Z",
      sha: f.commit, tip: f.commit, landing: steps, run };
    assert.deepEqual(rustTestChargeReceipts(runs, [answer], f.files.readFileSync), [receipt]);
    if (retried === "tests") {
      const directory = testScratch(t, "rust-archive-rollout");
      const file = join(directory, COST_HISTORY_NAME);
      const live = { ...archivedCharge(join(runs, "rollout")), forecast: 19_146_334_208 };
      assert.equal(writeCostHistory(file, { rustTestCharge: live }), undefined);
      f.candidate.runner = request => {
        const history = readCostHistory(file);
        assert.equal(history.rustTestArchiveSeeded, true, "archive imported before starting the first post-activation gate");
        assert.deepEqual(history.rustTestCharges, [receipt, live]);
        return runner(request);
      };
      const next = await f.execute(["tests"], { run: join(runs, "next"), rustTestReceipts: () => [answer],
        owned: { NTS_GATE_COSTS_DIR: directory } });
      assert.equal(next.state, "green");
    }
  });
}

test("the compiler builds first in nts-dev, and the steps drive it through the gate's own runner", async t => {
  const f = runnerCanary(t);
  f.control("clippy","target-dir");
  const ran = await runLanding(f.options(["build", "clippy"]), {
    ...liveLandingRunEffects,
    // This fixture supplies a shell payload for Clippy. Toolchain and
    // capability selection have their own observation controls below.
    toolchain: (_tree, env) => ({ node: process.execPath, env }),
    environment: () => null,
  });
  assert.equal(ran.state, "green", ran.message);
  assert.deepEqual(ran.steps.map(s => `${s.name} ${s.verdict}`), ["build PASS", "clippy PASS"]);
  assert.ok(ran.steps[0]!.wall !== undefined, "the build is timed");
  assert.equal(readFileSync(join(f.target, PROFILE, "nts"), "utf8"), "nts 1\n", "built incrementally");
  // Every step builds in nts-dev and drives the compiler built: the runner's
  // pin of it by content, kept in the fixture's own cache, not the machine's.
  for (const line of f.calls()) {
    const [, profile, bin, incremental] = line.split(" ");
    assert.equal(profile, "nts-dev");
    assert.equal(incremental, "1");
    assert.ok(bin!.startsWith(join(f.target, "..", "nts-gate/bin-v2/")), bin!);
    assert.equal(readFileSync(bin!, "utf8"), "nts 1\n");
  }
  const summary = JSON.parse(readFileSync(join(f.run, "summary.json"), "utf8"));
  assert.deepEqual(summary.requested, ["clippy"]);
  assert.equal(readFileSync(join(f.controls,"target-dir"),"utf8"),clippyTarget(f.target));
  assert.equal(existsSync(join(f.target,"debug")),false);
  const scripted=observedRun(), runner=scripted.candidate.runner;
  scripted.candidate.runner=request=>runner(request,undefined,{requested:plannedGateSteps(STEPS,request.owned.NTS_GATE_STEPS!.split(" "))});
  const measured=await scripted.execute(["build","examples","outcomes","rustfmt"]);
  assert.equal(measured.state,"green",measured.message);
  assert.deepEqual(measured.steps.map(row=>row.name+" "+row.verdict),["build PASS","examples PASS","outcomes PASS","rustfmt PASS"]);
  const planned=JSON.parse(scripted.files.readFileSync(join(scripted.run,"summary.json"),"utf8"));
  assert.deepEqual([...planned.requested].sort(), ["examples", "outcomes", "program-oracles", "rustfmt"], "the runner adds the required producer");
  assert.equal(summary.environment.canonical, true);
  assert.equal(summary.memory.priority, "landing", "the runner's reservation waits at the landing check's priority");
  assert.ok(existsSync(join(f.run, "landing.json")));
});

test("only a runner stopped by its own fail-fast is a verdict; any other interruption holds", () => {
  const failed = [{ name: "examples", verdict: "NOT RUN" as const }, { name: "outcomes", verdict: "FAIL" as const }];
  assert.deepEqual(gateInterruption({ steps: failed }), { state: "none" });
  assert.deepEqual(gateInterruption({ fail_fast: true, interrupted: FAIL_FAST_STOP, steps: failed }), { state: "fail-fast", first: "outcomes" });
  // A signal (a withdrawal delivers one) after a FAIL replaces fail-fast's reason: held, never red.
  assert.deepEqual(gateInterruption({ fail_fast: true, interrupted: "signal SIGTERM", steps: failed }), { state: "held", reason: "the run was interrupted: signal SIGTERM" });
  assert.equal(gateInterruption({ fail_fast: false, interrupted: FAIL_FAST_STOP, steps: failed }).state, "held");
  assert.equal(gateInterruption({ fail_fast: true, interrupted: FAIL_FAST_STOP, steps: [{ name: "examples", verdict: "INSTRUMENT" }] }).state, "held");
  const twoFailures = [...failed, { name: "build", verdict: "FAIL" }];
  assert.deepEqual(gateInterruption({ fail_fast: true, interrupted: FAIL_FAST_STOP, steps: twoFailures }), { state: "fail-fast" });
  assert.deepEqual(gateInterruption({ fail_fast: true, interrupted: FAIL_FAST_STOP, fail_fast_step: "build", steps: twoFailures }), { state: "fail-fast", first: "build" });
});

test("a cancel reason reads as words, never [object Object]", () => {
  assert.equal(cancelReason(new WithdrawalRequested("a1")), "withdrawal requested for a1");
  assert.equal(cancelReason({ kind: "signal", signal: "SIGTERM" }), "the landing process received SIGTERM");
  assert.equal(cancelReason({ kind: "failure", error: new Error("disk gone") }), "the landing process failed: disk gone");
  assert.equal(cancelReason({ kind: "failure" }), "the landing process failed");
  assert.equal(cancelReason(new Error("bound")), "bound");
  assert.equal(cancelReason({ other: 1 }), '{"other":1}');
});

test("pinned binary identities survive a step relinking the original target", async () => {
  const f = observedRun(), runner = f.candidate.runner;
  const binary = join(f.target, PROFILE, "nts");
  const digest = () => createHash("sha256").update(f.files.readFileSync(binary)).digest("hex");
  let pinned: string;
  f.candidate.runner = request => {
    pinned = digest();
    f.files.writeFileSync(binary, "changed");
    return runner(request, undefined, { identities: { commit: f.commit, nts: { sha256: pinned } } });
  };
  const ran = await f.execute(["build", "rustfmt"]);
  assert.equal(ran.state, "green", ran.message);
  assert.notEqual(pinned!, digest());
  assert.equal(ran.steps.find(step => step.name === "rustfmt")?.binaries?.nts, pinned!);
  assert.equal(ran.steps.find(step => step.name === "build")?.binaries?.nts, pinned!);
});

test("a step the rules narrowed runs narrowed: the touched crates' doc tests", async () => {
  const f = observedRun();
  const ran = await f.execute(["build", "doctests"], { doctests: "nts-core nts-cli" });
  assert.equal(ran.state, "green", ran.message);
  for (const call of [...f.building, ...f.runners]) assert.equal(call.owned.NTS_DOCTEST_CRATES, "nts-core nts-cli");
});

test("a doctests-only landing prepares before its execution, and retains preparation on retry", async () => {
  const f = observedRun(), runner = f.candidate.runner;
  const helper = join(f.tree, "tooling/gate/verdict-contract.ts"), contract = fixtureContract();
  f.files.mkdirSync(dirname(helper), { recursive: true });
  f.files.writeFileSync(helper, "");
  f.candidate.contract = request => {
    f.files.writeFileSync(request.command[2]!, JSON.stringify(contract));
    return { status: 0, signal: null, stdout: "", stderr: "" };
  };
  f.files.mkdirSync(join(f.target, PROFILE), { recursive: true });
  for (const name of ["nts", "nts-suite"]) f.files.writeFileSync(join(f.target, PROFILE, name), "stale compiler from an earlier commit\n");
  f.candidate.runner = request => {
    assert.equal(f.files.existsSync(join(f.run, "doctest-build.json")), true);
    const first = request.run === f.run;
    f.files.writeFileSync(join(request.run, "doctests.log"), first ? "not measured\n" : "pass\n");
    return runner(request, first
      ? [{ name: "doctests", verdict: "INSTRUMENT", instrument: { kind: "memory-pressure" } }]
      : [{ name: "doctests", verdict: "PASS", cpu: 8, cpu_measure: STEP_CPU_MEASURE, wall: 2 }]);
  };
  const ran = await f.execute(["doctests"], { doctests: "nts-core" });
  assert.equal(ran.state, "green", ran.message);
  assert.deepEqual(ran.steps.map(row => row.name), ["doctests"]);
  assert.deepEqual(ran.binaries, {});
  assert.equal(ran.steps[0]!.binaries, undefined);
  assert.equal(ran.steps[0]!.preparation?.verdict, "PASS");
  assert.match(ran.steps[0]!.preparation!.log!, /doctest-preparation\.log$/);
  for (const name of ["nts", "nts-suite"]) assert.equal(f.files.readFileSync(join(f.target, PROFILE, name), "utf8"), "stale compiler from an earlier commit\n");
  assert.equal(ran.steps[0]!.attempt, 2);
  assert.equal(f.building.length, 1);
  assert.ok(f.building[0]!.command.includes("--no-compiler"));
  assert.ok(f.runners.every(call => call.owned.NTS_DOCTEST_CRATES === "nts-core"));
  const selection: Selection = {
    deferred: [], landing: [{ step: "doctests", seconds: 1, cost: { cpu: 1, measured: true, source: "fixture" } }],
    budget: { slots: 24, frontends: 24, seconds: 600 }, fits: true, estimate: { seconds: 1, build: 0, work: 1, longest: 1, longestStep: "doctests" },
  };
  const store = {
    read: (path: string) => f.files.readFileSync(path, "utf8"),
    timestamp: () => "2026-01-01T00:00:00.000Z",
    record: (path: string, _version: number, value: unknown) => {
      f.files.mkdirSync(dirname(path), { recursive: true });
      f.files.writeFileSync(path, JSON.stringify(value));
    },
  };
  const receipt = writeLandingVerdict(f.root, {
    commit: f.commit, tree: f.commit, submission: f.commit, landing: "doctests-only", base: f.commit,
    selected: { selection, interop: null, doctests: "nts-core" }, ran,
  }, store)!;
  assert.deepEqual(receipt.steps.map(row => row.outcome.name), ["doctests"]);
  assert.deepEqual(receipt.binaries, {});
  assert.deepEqual(readLandingVerdict(f.root, f.commit, f.commit, ran.contract!, ["doctests"], store).receipt, receipt);
  const preparation = ran.steps[0]!.preparation!;
  assert.equal(preparation.cpu_measure, GNU_CPU_MEASURE);
  const file = join(f.root, "costs.json");
  store.record(file, 2, updateLandingCosts(new Map(), ran, "other"));
  const costs = readLandingCosts(file, assert.fail, store.read);
  assert.deepEqual([...costs], [
    ["doctest-preparation:other", { cpu: preparation.cpu, wall: preparation.wall }],
    ["doctests:other", { cpu: 8, wall: 2 }],
  ]);
});

test("failed doctest-only preparation reports the selected step and never reports a compiler build", async () => {
  const f = observedRun();
  f.candidate.build = () => ({ status: 101, signal: null, stdout: "error[E0308]: mismatched types", stderr: "" });
  const ran = await f.execute(["rustfmt", "doctests"], { doctests: "nts-core" });
  assert.equal(ran.state, "red", ran.message);
  assert.deepEqual(ran.steps.map(row => row.name + " " + row.verdict), ["doctests FAIL", "rustfmt NOT RUN"]);
  assert.match(ran.steps[0]!.log!, /doctest-preparation\.log$/);
  assert.deepEqual(f.runners, []);
});

test("a doctest-only preparation that cannot measure holds the change: doctests never run without it", async () => {
  const f = observedRun();
  f.effects.disk = () => ({ admit: async () => { throw new Error("statfs refused"); } });
  const ran = await f.execute(["rustfmt", "doctests"], { doctests: "nts-core" });
  assert.equal(ran.state, "held", ran.message);
  assert.deepEqual(ran.steps.map(row => row.name + " " + row.verdict), ["doctests INSTRUMENT", "rustfmt NOT RUN"]);
  assert.match(ran.message, /^doctests: .*statfs refused/);
  assert.deepEqual(f.building, []);
  assert.deepEqual(f.runners, []);
});

test("build and doctests both owed: one preparation builds the compiler and doctest libraries, then doctests run in the gate", async () => {
  const f = observedRun();
  const ran = await f.execute(["build", "doctests"], { doctests: "nts-core" });
  assert.equal(ran.state, "green", ran.message);
  assert.deepEqual(ran.steps.map(row => row.name + " " + row.verdict), ["build PASS", "doctests PASS"]);
  assert.equal(f.building.length, 1);
  assert.ok(!f.building[0]!.command.includes("--no-compiler"), "the selected build prepares the compiler too");
  assert.equal(f.building[0]!.owned.NTS_BUILD_DOCTESTS, "1");
  assert.deepEqual(f.runners.map(call => call.owned.NTS_GATE_STEPS), ["doctests"]);
  assert.ok(f.trace.indexOf(f.building[0]!) < f.trace.indexOf(f.runners[0]!), "preparation before the gate run");
  assert.equal(ran.steps.find(row => row.name === "doctests")!.preparation, undefined, "the build row carries the shared preparation");
  assert.deepEqual(Object.keys(updateLandingCosts(new Map(), ran, "rust").steps), ["build:rust"]);
});

test("build and doctests both owed: a failed build stops doctests by name, their libraries came from that preparation", async () => {
  const f = observedRun();
  f.candidate.build = () => ({ status: 101, signal: null, stdout: "error[E0308]: mismatched types", stderr: "" });
  const ran = await f.execute(["build", "doctests"], { doctests: "nts-core" });
  assert.equal(ran.state, "red", ran.message);
  assert.deepEqual(ran.steps.map(row => `${row.name} ${row.verdict} ${row.needs ?? ""}`.trim()), ["build FAIL", "doctests NOT RUN build"]);
  assert.deepEqual(f.runners, []);
});

test("a direct build and doctests selection compiles both profiles before step scopes", async () => {
  let released = false;
  const f = observedRun(), calls: string[] = [], hold = testReservation("preparation", { release: () => { released = true; } });
  const own = (env: NodeJS.ProcessEnv) => {
    assert.equal(env.NTS_GATE_STEP, undefined, "compilation entered a step scope");
    assert.equal(env.NTS_MACHINE_JOB, "preparation", "compilation runs inside the preparation's job");
    assert.equal(released, false);
  };
  const receipt = await prepareGateDoctests(["build", "doctests"], {}, f.run, f.target, f.tree, new AbortController().signal, {
    environment: (env, _run, owned) => ({ ...env, ...owned, ...hold.env }),
    exists: f.files.existsSync,
    reserve: async request => {
      assert.deepEqual([request.key, request.what], ["pinned-build", "gate doctest prerequisite preparation"]);
      return hold;
    },
    build: (args, env, cwd) => build(args, env, cwd, {
      remove: file => f.files.rmSync(file, { force: true }),
      async admit(target) { assert.equal(target, f.target); },
      verifySources(cwd) { assert.equal(cwd, f.tree); },
      async cargo(args, options) {
        own(options.env);
        assert.deepEqual(args, ["build", "--profile", "release", "--message-format=json-render-diagnostics"]);
        calls.push("release compiler");
        return { status: 0, signal: null, error: undefined, artifacts: [] };
      },
      async runTests(route, args, env, cwd, evidence) {
        own(env!);
        assert.equal(route, "doctests-build");
        const invocation = testInvocation(route, args, env, cwd);
        assert.deepEqual(invocation.args.slice(0, 3), ["test", "--profile", PROFILE]);
        const artifact = { reason: "compiler-artifact", filenames: [join(invocation.profileDirectory, "deps/private")], profile: { debuginfo: 0 } };
        assert.equal(assertTestArtifact(invocation, artifact), true);
        calls.push("doctest prerequisites");
        f.files.writeFileSync(evidence!.artifacts!, JSON.stringify({
          version: 2, status: 0, buildFinished: true, artifacts: [artifact], buildNamespace: invocation.targetDirectory,
          invocation: { cwd: invocation.cwd, profileDirectory: invocation.profileDirectory, args: invocation.args },
        }));
        return 0;
      },
    }),
    validate(env, cwd) {
      assert.equal(released, true, "release the preparation before execution");
      assertDoctestPreparation(env, cwd, { read: f.files.readFileSync, realpath: path => path });
    },
  });
  assert.equal(receipt, join(f.run, "doctest-build.json"));
  assert.deepEqual(calls, ["release compiler", "doctest prerequisites"]);
});

test("a failing build refuses the change, and nothing after it runs", async () => {
  const f = observedRun();
  f.candidate.build = () => ({ status: 101, signal: null, stdout: "error[E0308]: mismatched types", stderr: "" });
  const ran = await f.execute(["build", "examples"]);
  assert.equal(ran.state, "red");
  assert.match(ran.message, /^build FAIL; log .*build\.log$/);
  assert.deepEqual(ran.steps.map(s => `${s.name} ${s.verdict}`), ["build FAIL", "examples NOT RUN"]);
  assert.match(f.files.readFileSync(ran.steps[0]!.log!, "utf8"), /mismatched types/);
  assert.deepEqual(f.runners, []);
});

test("a failing step refuses the change and names itself and its log first", async () => {
  const f = observedRun(), runner = f.candidate.runner;
  f.candidate.runner = request => runner(request, [{ name: "examples", verdict: "PASS" }, { name: "outcomes", verdict: "FAIL" }]);
  const ran = await f.execute(["build", "examples", "outcomes"]);
  assert.equal(ran.state, "red");
  assert.match(ran.message, /^outcomes FAIL; log \S*outcomes\.log; /);
  assert.match(ran.message, /; logs \S+$/);
});

test("a refusal names where the failing step's first diagnostic is", async () => {
  const f = observedRun(), runner = f.candidate.runner;
  const reason = "exit 1; first at compiler/core/src/lower/calls.rs:120:5: error: this function has too many lines (102/100)";
  f.candidate.runner = request => runner(request, [{ name: "rustfmt", verdict: "PASS" }, { name: "clippy", verdict: "FAIL", reason }]);
  const ran = await f.execute(["build", "rustfmt", "clippy"]);
  assert.equal(ran.state, "red");
  assert.match(ran.message, /^clippy FAIL at compiler\/core\/src\/lower\/calls\.rs:120:5: error: this function has too many lines \(102\/100\); log \S*clippy\.log; /);
});

// scopes/stop.test.ts exercises the runner's actual cancellation and drain.
test("a fail-fast landing attributes stopped steps to the first failure and retains their logs", async () => {
  const f = observedRun(), runner = f.candidate.runner;
  f.candidate.runner = request => {
    assert.equal(request.owned.NTS_GATE_FAIL_FAST, "1");
    const log = join(request.run, "examples.log");
    f.files.writeFileSync(log, "examples: waits for ever\n");
    return runner(request, [
      { name: "examples", verdict: "NOT RUN", stopped: true, log },
      { name: "outcomes", verdict: "FAIL" },
    ], { interrupted: FAIL_FAST_STOP, fail_fast: true });
  };
  const ran = await f.execute(["build", "examples", "outcomes"]);
  assert.equal(ran.state, "red", ran.message);
  const examples = ran.steps.find(s => s.name === "examples")!;
  assert.equal(examples.verdict, "NOT RUN");
  assert.equal(examples.cancelledBy, "outcomes");
  assert.equal(examples.reason, "cancelled: outcomes FAIL");
  assert.match(f.files.readFileSync(examples.log!, "utf8"), /examples: waits for ever/);
  assert.match(ran.message, /^outcomes FAIL; log \S*outcomes\.log; cancelled 1 step\(s\): examples; logs /);
  const saved = f.files.readFileSync(join(f.run, "landing.json"), "utf8"), recorded = JSON.parse(saved);
  assert.equal(recorded.message, ran.message);
  assert.equal(recorded.steps.find((s: StepResult) => s.name === "examples").reason, "cancelled: outcomes FAIL");
  assert.doesNotMatch(saved, /\[object Object\]/);
});

test("a failed gate report holds a fail-fast landing and retains its step rows", async () => {
  const f = observedRun(), runner = f.candidate.runner;
  const reportFailure = "gate report: could not write summary.tsv: ENOSPC: no space left on device";
  f.candidate.runner = request => runner(request, [
    { name: "format", verdict: "FAIL", reason: "exit 1" },
    { name: "rustfmt", verdict: "FAIL", reason: "exit 1" },
    { name: "records", verdict: "NOT RUN", stopped: true },
  ], { interrupted: FAIL_FAST_STOP, fail_fast: true, fail_fast_step: "rustfmt", report_failure: reportFailure });
  const ran = await f.execute(["format", "rustfmt", "records"]);
  assert.equal(ran.state, "held");
  assert.equal(ran.message, reportFailure);
  assert.deepEqual(ran.steps.map(({ name, verdict, reason, cancelledBy }) => [name, verdict, reason, cancelledBy]), [
    ["format", "FAIL", "exit 1", undefined], ["rustfmt", "FAIL", "exit 1", undefined],
    ["records", "NOT RUN", "cancelled: rustfmt FAIL", "rustfmt"],
  ]);
  const saved = JSON.parse(f.files.readFileSync(join(f.run, "landing.json"), "utf8"));
  assert.deepEqual(saved.steps, ran.steps);
  assert.equal(saved.message, reportFailure);
});

test("fail-fast relabels only the steps it stopped: a step NOT RUN for its own cause keeps that cause", async () => {
  const f = observedRun(), runner = f.candidate.runner;
  f.candidate.runner = request => runner(request, [
    { name: "program-oracles", verdict: "INSTRUMENT" },
    { name: "outcomes", verdict: "NOT RUN", reason: "needs program-oracles, which is INSTRUMENT" },
    { name: "test-host", verdict: "FAIL" },
  ], { interrupted: FAIL_FAST_STOP, fail_fast: true });
  const ran = await f.execute(["outcomes", "test-host"]);
  assert.equal(ran.state, "red", ran.message);
  const outcomes = ran.steps.find(s => s.name === "outcomes")!;
  assert.equal(outcomes.verdict, "NOT RUN");
  assert.equal(outcomes.reason, "needs program-oracles, which is INSTRUMENT");
  assert.equal(outcomes.cancelledBy, undefined);
  assert.match(ran.message, /^test-host FAIL; log \S*test-host\.log; logs \S+$/);
  const recorded = JSON.parse(f.files.readFileSync(join(f.run, "landing.json"), "utf8"));
  assert.equal(recorded.steps.find((s: StepResult) => s.name === "outcomes").reason, "needs program-oracles, which is INSTRUMENT");
});

test("a landing run started inside another gate is a run of its own, not that gate's", async () => {
  const f = observedRun(), runner = f.candidate.runner;
  const outer = { [ENVIRONMENT_CONTEXT]: JSON.stringify({ owned: { NTS_GATE_FAIL_FAST: "1", NTS_GATE_STEPS: "tooling" } }) };
  assert.ok(outer[ENVIRONMENT_CONTEXT]);
  const launch = f.effects.candidate;
  f.effects.candidate = async (...args) => {
    assert.equal(args[2][ENVIRONMENT_CONTEXT], undefined);
    return launch(...args);
  };
  f.candidate.runner = request => runner(request, [{ name: "examples", verdict: "PASS" }, { name: "outcomes", verdict: "FAIL" }]);
  const ran = await f.execute(["build", "examples", "outcomes"], { env: outer });
  assert.equal(ran.state, "red");
  const summary = JSON.parse(f.files.readFileSync(join(f.run, "summary.json"), "utf8"));
  assert.deepEqual(summary.requested, ["examples", "outcomes"]);
  assert.deepEqual(launcherEnvironment({ A: "1", [ENVIRONMENT_CONTEXT]: "{}", [ENVIRONMENT_EXPERIMENT]: "today" }), { A: "1" });
});

test("a step memory pressure kept from measuring runs again, alone", async () => {
  const f = observedRun(), runner = f.candidate.runner, holds: string[] = [];
  f.candidate.runner = request => {
    const requested = plannedGateSteps(STEPS,request.owned.NTS_GATE_STEPS!.split(" "));
    const rows: StepResult[] = requested.map(name => name === "examples" && request.run === f.run
      ? { name, verdict: "INSTRUMENT", instrument: { kind: "memory-pressure" } } : { name, verdict: "PASS" });
    return runner(request, rows, { requested });
  };
  const ran = await f.execute(["build", "examples", "outcomes"], { hold: reason => holds.push(reason) });
  assert.equal(ran.state, "green", ran.message);
  assert.equal(ran.steps.find(s => s.name === "outcomes")?.verdict, "PASS");
  assert.equal(ran.steps.some(s => s.cancelledBy), false);
  assert.equal(ran.steps.find(s => s.name === "examples")?.attempt, 2);
  assert.ok(holds.some(h => /memory pressure kept examples from measuring/.test(h)), holds.join("\n"));
  assert.ok(f.files.existsSync(join(f.run, "attempt-2/summary.json")));
  const attempt = JSON.parse(f.files.readFileSync(join(f.run, "attempt-2/summary.json"), "utf8"));
  assert.deepEqual(attempt.requested, ["program-oracles", "examples"]);
  assert.equal(attempt.memory.priority, "landing");
});

test("a landing keeps its reporter alive until its sampler closes", async () => {
  const f = observedRun(), released = Promise.withResolvers<void>(), closed = Promise.withResolvers<void>();
  let report: ((line: string) => void) | undefined, returned = false;
  f.effects.reserve = async (_request, options) => {
    report = options?.report;
    return testReservation("reporter", { release: released.resolve, closed: closed.promise });
  };
  const pending = f.execute(["build"]);
  void pending.finally(() => { returned = true; });
  try {
    await released.promise;
    await Promise.resolve();
    assert.equal(returned, false, "landing returned before its owned sampler closed");
    report!("last sampler report");
  } finally { closed.resolve(); }
  const ran = await pending;
  assert.equal(ran.state, "green", ran.message);
  assert.match(f.files.readFileSync(join(f.run, "build.log"), "utf8"), /last sampler report/);
});

test("the build's job drains its sampler before the gate starts, so no attempt, retry or final publication comes before it", async () => {
  const f = observedRun(), runner = f.candidate.runner;
  let now = 0, closeObserved = false, returned = false, guard: (() => void) | undefined;
  const released = Promise.withResolvers<void>(), terminal = newWorkerTerminal(), diagnostics: string[] = [];
  const worker = Object.assign(new EventEmitter(), {
    postMessage() { released.resolve(); },
    unref() {},
    async terminate() { missingCall("sampler termination"); },
  });
  const life = workerLifecycle(worker, "retry control sampler", line => diagnostics.push(line), {
    wallNow: () => now, arm(callback) { guard = callback; return () => { guard = undefined; }; },
  }, terminal);
  void life.closed.then(() => { closeObserved = true; });
  f.effects.reserve = async () => testReservation("retry", { release: () => life.stop(), closed: life.closed });
  f.candidate.runner = request => {
    assert.equal(closeObserved, true, "a gate attempt started before the build's sampler exit was joined");
    if (request.run === f.run) return runner(request, [{ name: "rustfmt", verdict: "INSTRUMENT", instrument: { kind: "memory-pressure" } }]);
    now = 90_001; guard?.();
    return runner(request);
  };
  const pending = f.execute(["build", "rustfmt"]);
  void pending.finally(() => { returned = true; });
  try {
    await released.promise;
    await Promise.resolve();
    assert.equal(f.runners.length, 0, "the gate waits for the build's job to drain");
    assert.equal(returned, false);
    assert.equal(f.files.existsSync(join(f.run, "landing.json")), false, "verdict appeared before sampler drain");
  } finally {
    now = 19; worker.emit("message", { kind: "stopped", peak: 0 });
    Atomics.store(terminal, 0, 23n); now = 29; worker.emit("exit", 0);
  }
  const ran = await pending;
  assert.equal(ran.state, "green", ran.message);
  assert.equal(f.runners.length, 2);
  assert.equal(ran.steps.find(row => row.name === "rustfmt")!.attempt, 2);
  assert.equal(JSON.parse(f.files.readFileSync(join(f.run, "landing.json"), "utf8")).state, "green");
  assert.ok(diagnostics.some(line => line.includes('"workerTerminalHookAt":23') && line.includes('"exitObservedAt":29')));
});

test("a step the user manager did not answer for runs again once, with the same selection, after the manager answers", async () => {
  type Arm = "answers" | "twice" | "fails-after" | "never-answers";
  const attempt = async (arm: Arm) => {
    const f = observedRun(), runner = f.candidate.runner, holds: string[] = [], asked: string[] = [];
    f.effects.userManagerAnswers = async () => {
      asked.push("liveness");
      if (arm === "never-answers") throw new Error("systemd user manager did not answer a liveness call within 600 s (60 calls): Connection timed out");
    };
    f.candidate.runner = request => {
      const requested = plannedGateSteps(STEPS, request.owned.NTS_GATE_STEPS!.split(" ")), first = request.run === f.run;
      const rows: StepResult[] = requested.map(name => name !== "examples" ? { name, verdict: "PASS" }
        : first || arm === "twice" || arm === "never-answers" ? { name, verdict: "INSTRUMENT", reason: "the user manager did not answer:\nexamples: systemd user bus unreachable", instrument: { kind: "user-manager" } }
        : arm === "fails-after" ? { name, verdict: "FAIL", reason: "exit 1" } : { name, verdict: "PASS" });
      return runner(request, rows, { requested });
    };
    const ran = await f.execute(["build", "examples", "outcomes"], { hold: reason => holds.push(reason) });
    return { f, ran, holds, asked };
  };
  const answered = await attempt("answers");
  assert.equal(answered.ran.state, "green", answered.ran.message);
  assert.deepEqual(answered.ran.steps.map(s => `${s.name} ${s.verdict}`), ["build PASS", "examples PASS", "outcomes PASS"], "no step of the selection is dropped");
  assert.equal(answered.ran.steps.find(s => s.name === "examples")?.attempt, 2);
  assert.deepEqual(answered.asked, ["liveness"], "it runs again only after the manager answers");
  assert.ok(answered.holds.some(h => /the user manager did not answer for examples: they run again once, when it answers/.test(h)), answered.holds.join("\n"));
  // The retry is the same step under the same selection: only its run's own names differ.
  const [first, second] = answered.f.runners, own = new Set(["NTS_GATE_RUN_DIR", "NTS_GATE_STEPS"]);
  const selection = (owned: Record<string, string>) => Object.fromEntries(Object.entries(owned).filter(([key]) => !own.has(key)));
  assert.ok(first && second && answered.f.runners.length === 2, "one retry");
  assert.deepEqual(selection(second.owned), selection(first.owned));
  assert.deepEqual(JSON.parse(answered.f.files.readFileSync(join(answered.f.run, "attempt-2/summary.json"), "utf8")).requested, ["program-oracles", "examples"]);

  const twice = await attempt("twice");
  assert.equal(twice.ran.state, "held", twice.ran.message);
  assert.equal(twice.f.runners.length, 2, "retried once, never again");
  assert.match(twice.ran.message, /examples INSTRUMENT: the user manager did not answer twice: the user manager did not answer/);

  const red = await attempt("fails-after");
  assert.equal(red.ran.state, "red", "a completed failure on the retry is the change's");
  assert.match(red.ran.message, /^examples FAIL; log /);

  const silent = await attempt("never-answers");
  assert.equal(silent.ran.state, "held", silent.ran.message);
  assert.equal(silent.f.runners.length, 1, "a manager that never answers runs nothing again");
  assert.match(silent.ran.message, /examples INSTRUMENT: [^]*; before running again: systemd user manager did not answer a liveness call within 600 s/);
});
