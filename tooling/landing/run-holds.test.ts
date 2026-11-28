import { test } from "node:test";
import assert from "node:assert/strict";
import { join } from "node:path";
import { decideStart, type Waiter } from "../gate/live-admission.ts";
import { gib } from "../gate/memory-ledger.ts";
import { ProgressBound, stepBound, stepBoundReason } from "../gate/step-bound.ts";
import { jobReservation, peakReservation, type CostHistory } from "../gate/step-scheduling.ts";
import { STEPS } from "../gate/step-table.mjs";
import { recordLines, type StepResult } from "./run.ts";
import { closeSelection } from "./selection-memory.ts";
import { observedRun, testReservation } from "./run-observations-fixture.ts";

const buildWidth = STEPS.find(row => row.name === "build")!.slots;
const buildKey = "landing-build";
const emptyHistory: CostHistory = { steps: new Map(), jobs: new Map() };
const waiter = (id: string, rank: Waiter["rank"], arrived: number): Waiter =>
  ({ id, rank, arrived, pid: arrived, boot: "boot", start: String(arrived), what: id });
const available = (availableGiB: number) =>
  ({ availableBytes: availableGiB * 2 ** 30, memoryFullAvg10: 0, landingChargeBytes: null, landingP90Bytes: 0 });

test("memory the run waits for is a hold, never a verdict: the build waits its turn in the ledger, at the landing check's priority, and its gate run takes its reservation over", async () => {
  const f = observedRun(), build = testReservation("build");
  const history: CostHistory = { ...emptyHistory, jobs: new Map([
    [buildKey, { basis: "worker", observations: [{ width: buildWidth, peak: Math.floor(8 * 2 ** 30 / 1.25) }] }],
  ]) };
  const sizing = jobReservation(history, buildKey, "worker");
  const bytes = sizing.bytes * buildWidth;
  assert.equal(sizing.basis, "measured");
  assert.equal(gib(bytes), "8.0 GiB");
  const trace: string[] = [];
  const holding = waiter("holder", "landing", 1), asking = waiter("build", "landing", 2);
  f.effects.reserve = async (request, options) => {
    assert.deepEqual([request.key, request.units, options?.env?.NTS_MEMORY_PRIORITY], [buildKey, buildWidth, "landing"]);
    assert.match(request.what, /^landing build of [0-9a-f]{12}$/);
    const before = decideStart(asking, [], available(3));
    assert.equal(before.start, false);
    options?.report?.(`memory: ${request.what} waits for ${gib(bytes)} (landing): ${before.reason}`);
    assert.equal(holding.rank, asking.rank);
    trace.push("holder ended after build asked");
    assert.equal(decideStart(asking, [], available(61)).start, true);
    options?.report?.(`memory: ${request.what} admitted with ${gib(bytes)} after 1 s`);
    trace.push("build admitted");
    return build;
  };
  const originalRunner = f.candidate.runner;
  f.candidate.runner = request => {
    assert.equal(request.owned.NTS_MEMORY_HANDOVER, build.id);
    assert.equal(build.active(), true);
    trace.push("runner took build");
    return originalRunner(request, undefined, {}, {
      stdout: `memory: gate run observed took over landing build of ${f.commit.slice(0, 12)}'s reservation of ${gib(bytes)}\n`,
    });
  };
  const ran = await f.execute(["build", "outcomes"]);
  assert.equal(ran.state, "green", ran.message);
  assert.match(f.files.readFileSync(join(f.run, "build.log"), "utf8"), /waits for 8\.0 GiB \(landing\): .*below the .* start floor/);
  assert.match(f.files.readFileSync(join(f.run, "build.log"), "utf8"), /admitted with 8\.0 GiB after 1 s/);
  const gate = f.files.readFileSync(join(f.run, "gate.log"), "utf8");
  assert.match(gate, /gate run observed took over landing build of [0-9a-f]{12}'s reservation of 8\.0 GiB/);
  assert.doesNotMatch(gate, /memory: .* drew /);
  assert.deepEqual(trace, ["holder ended after build asked", "build admitted", "runner took build"]);
  assert.equal(build.active(), false);
});

test("the selection hands its reservation on with no admission gap: the build takes it over, or, with nothing to build, the gate run", async () => {
  for (const steps of [["build", "outcomes"], ["rustfmt"]]) {
    const f = observedRun(), selection = testReservation("selection"), build = testReservation("build");
    const events: string[] = [];
    f.effects.reserve = async (request, options) => {
      assert.equal(request.replaces, selection.id);
      assert.equal(selection.active(), true, "selection remains held at takeover");
      assert.equal(options?.env?.NTS_MEMORY_PRIORITY, "landing");
      events.push("build took selection");
      options?.report?.(`memory: ${request.what} took over landing selection of ${f.commit.slice(0, 12)}'s reservation of 1 B`);
      return build;
    };
    const originalRunner = f.candidate.runner;
    f.candidate.runner = request => {
      const preparing = steps.includes("build");
      assert.equal(request.owned.NTS_MEMORY_HANDOVER, preparing ? build.id : selection.id);
      assert.equal((preparing ? build : selection).active(), true);
      events.push(preparing ? "runner took build" : "runner took selection");
      const what = preparing ? "build" : "selection";
      return originalRunner(request, undefined, {}, {
        stdout: `memory: gate run observed took over landing ${what} of ${f.commit.slice(0, 12)}'s reservation of 1 B\n`,
      });
    };
    try {
      const ran = await f.execute(steps, { handover: selection });
      assert.equal(ran.state, "green", ran.message);
      assert.equal(selection.active(), false);
      const gate = f.files.readFileSync(join(f.run, "gate.log"), "utf8");
      if (steps.includes("build")) {
        assert.match(f.files.readFileSync(join(f.run, "build.log"), "utf8"), /landing build of [0-9a-f]{12} took over landing selection of/);
        assert.match(gate, /gate run observed took over landing build of/);
        assert.deepEqual(events, ["build took selection", "runner took build"]);
        assert.equal(build.active(), false);
      } else {
        assert.match(gate, /gate run observed took over landing selection of/);
        assert.deepEqual(events, ["runner took selection"]);
      }
    } finally { await closeSelection(selection); }
  }
});

test("an agent-priority run (check.ts rerun) yields its unused reservation to a service run on one ledger", async () => {
  const agent = observedRun("/agent"), service = observedRun("/service");
  const here = testReservation("agent"), landing = testReservation("landing");
  const line: Waiter[] = [];
  const order: string[] = [];
  const agentStarted = Promise.withResolvers<void>(), releaseAgent = Promise.withResolvers<void>();
  const reserve = (id: string, held: typeof here): typeof agent.effects.reserve => async (_request, options) => {
    const rank = options?.env?.NTS_MEMORY_PRIORITY as Waiter["rank"];
    const waiting = waiter(id, rank, line.length + 1);
    line.push(waiting);
    assert.equal(decideStart(waiting, line, available(5)).start, true);
    line.splice(line.indexOf(waiting), 1);
    order.push(`admitted ${rank}`);
    return held;
  };
  agent.effects.reserve = reserve("agent", here);
  service.effects.reserve = reserve("landing", landing);
  const agentCandidate = agent.effects.candidate;
  agent.effects.candidate = async (...args) => {
    agentStarted.resolve();
    await releaseAgent.promise;
    return agentCandidate(...args);
  };
  const agentRun = agent.execute(["build"], { priority: "agent" });
  try {
    await agentStarted.promise;
    assert.equal(here.active(), true);
    assert.equal((await service.execute(["build"])).state, "green");
    assert.equal(here.active(), true, "the service was admitted while the rerun still held its grant");
    assert.deepEqual(order, ["admitted agent", "admitted landing"]);
    assert.equal(landing.active(), false);
  } finally { releaseAgent.resolve(); }
  assert.equal((await agentRun).state, "green");
  assert.equal(here.active(), false);
  assert.deepEqual(line, []);
});

test("a tree with no history admits its landing build by live use, without guessing a share per cargo job", async () => {
  const f = observedRun();
  const sized = jobReservation(emptyHistory, buildKey, "worker");
  assert.deepEqual(sized, { bytes: 0, basis: "live" });
  for (const jobs of [buildWidth, 24]) {
    const size = jobReservation(emptyHistory, buildKey, "worker");
    assert.deepEqual([size.bytes * jobs, size.basis], [sized.bytes, sized.basis]);
  }
  const held = testReservation("unmeasured", { bytes: peakReservation([1]) });
  f.effects.reserve = async request => {
    assert.deepEqual([request.key, request.units], [buildKey, buildWidth]);
    assert.equal(decideStart(waiter(buildKey, "landing", 1), [], available(10)).start, true);
    return held;
  };
  assert.equal((await f.execute(["build", "rustfmt"])).state, "green");
  assert.equal(f.building[0]!.owned.NTS_MEMORY_RESERVATION, held.id);
  assert.deepEqual([held.bytes, sized.basis, f.runners[0]!.owned.NTS_MEMORY_HANDOVER], [peakReservation([1]), "live", held.id]);
});

test("pressure that never clears, and a hung step, hold the change for a person", async () => {
  const f = observedRun(), runner = f.candidate.runner;
  f.candidate.runner = request => runner(request, [
    { name: "examples", verdict: "INSTRUMENT", instrument: { kind: "memory-pressure" } },
    { name: "outcomes", verdict: "PASS" },
  ]);
  const pressed = await f.execute(["build", "examples", "outcomes"], { attempts: 2 });
  assert.equal(pressed.state, "held");
  assert.match(pressed.message, /examples INSTRUMENT/);
  assert.equal(pressed.steps.find(s => s.name === "outcomes")?.verdict, "PASS");
  const g = observedRun(), other = g.candidate.runner;
  g.candidate.runner = request => other(request, [
    { name: "outcomes", verdict: "NOT RUN", reason: "no progress for 600 s" },
    { name: "examples", verdict: "PASS" },
  ]);
  const hung = await g.execute(["build", "examples", "outcomes"]);
  assert.equal(hung.state, "held");
  assert.match(hung.message, /outcomes NOT RUN: no progress for 600 s/);
  assert.equal(hung.steps.find(s => s.name === "examples")?.verdict, "PASS", "a hung step cancels nothing beside it");
});

test("the landing check's ceiling reaches the runner: a stuck step is stopped there and holds the change", async () => {
  for (const stuck of ["outcomes", "program-oracles", null]) {
    const f = observedRun(), runner = f.candidate.runner;
    const ceiling = stuck ? 2 : 60;
    f.candidate.runner = request => {
      assert.equal(Number(request.owned.NTS_GATE_STEP_CEILING_S), ceiling);
      const row = (name: string): StepResult & { bound_s: number; bound_basis: string } => {
        const descriptor = STEPS.find(step => step.name === name)!;
        const bound = stepBound(descriptor, 100, 1, { cost: 100, slots: 1 }, ceiling);
        const clock = new ProgressBound({ execution_s: bound.seconds, wall_s: ceiling }, f.advance(0));
        const expired = clock.observe(f.advance(name === stuck ? ceiling * 1000 : 1)).expired;
        return { name, bound_s: bound.seconds, bound_basis: bound.basis, ...(expired ? {
          verdict: "INSTRUMENT", reason: stepBoundReason(bound.seconds), instrument: { kind: "step-bound" },
        } : { verdict: "PASS" }) };
      };
      if (!stuck) return runner(request, [row("rustfmt")]);
      const producer = row("program-oracles");
      const consumer = producer.verdict === "PASS" ? row("outcomes")
        : { name: "outcomes", verdict: "NOT RUN" as const, reason: `needs ${producer.name}, which is ${producer.verdict}` };
      return runner(request, [producer, consumer]);
    };
    const steps = stuck === "program-oracles" ? ["build", "program-oracles", "outcomes"] : ["build", stuck ?? "rustfmt"];
    const ran = await f.execute(steps, { ceiling });
    if (stuck === "outcomes") {
      assert.equal(ran.state, "held", ran.message);
      assert.match(ran.message, /outcomes INSTRUMENT: step exceeded its bound of 2 s/);
      assert.deepEqual(ran.steps.map(s => `${s.name} ${s.verdict}`), ["build PASS", "outcomes INSTRUMENT"]);
    } else if (stuck) {
      assert.equal(ran.state, "held", ran.message);
      assert.match(ran.message, /program-oracles INSTRUMENT: step exceeded its bound of 2 s/);
      assert.match(ran.message, /outcomes NOT RUN: needs program-oracles, which is INSTRUMENT/);
    } else {
      assert.equal(ran.state, "green", ran.message);
      assert.deepEqual(ran.steps.map(s => `${s.name} ${s.verdict}`), ["build PASS", "rustfmt PASS"]);
      const completed = JSON.parse(f.files.readFileSync(join(f.run, "summary.json"), "utf8")).steps[0];
      assert.equal(completed.bound_s, 60);
      assert.equal(completed.bound_basis, "ceiling");
    }
  }
});

test("a tree whose gate cannot say what its steps need holds the change", async () => {
  const f = observedRun();
  f.effects.environment = () => { throw Error("infrastructure probe read gate capability declarations: a runner this change broke"); };
  const ran = await f.execute(["build", "outcomes"]);
  assert.equal(ran.state, "held");
  assert.match(ran.message, /could not say what its steps need: infrastructure probe read gate capability declarations/);
  assert.match(ran.message, /a runner this change broke/);
  assert.deepEqual(f.trace, []);
});

const pending = "pending: tests/x/a.ts is not recorded in results/x.tsv yet";

test("pending, improved and refresh lines are listed as information, and pass", async () => {
  const f = observedRun(), runner = f.candidate.runner;
  const improved = "improved, record pending: tests/x/b.ts refused -> pass";
  const refresh = "refresh requested: memory-census: x in results/memory-census/x.json";
  f.candidate.runner = request => {
    f.files.writeFileSync(join(request.run, "outcomes.log"), `  ${pending}\n  ${improved}\n  ${refresh}\n`);
    return runner(request);
  };
  const ran = await f.execute(["build", "outcomes"]);
  assert.equal(ran.state, "green", ran.message);
  assert.deepEqual(ran.pending, [pending, improved]);
  assert.deepEqual(ran.refresh, [refresh]);
  assert.deepEqual(recordLines(join(f.run, "nowhere"), f.files), { pending: [], refresh: [] });
});

test("a refresh request is counted apart from the pending rows", () => {
  const f = observedRun(), refresh = "refresh requested: memory-census: tree-teardown in results/memory-census/tree-teardown.json";
  f.files.writeFileSync(join(f.run, "records.log"), `  ${pending}\n  ${refresh}\n  memory-census: every row current\n`);
  const lines = recordLines(f.run, f.files);
  assert.equal(lines.pending.length, 1, "a refresh request is no pending row");
  assert.deepEqual(lines.pending, [pending]);
  assert.deepEqual(lines.refresh, [refresh]);
});
