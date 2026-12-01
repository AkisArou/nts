import { test } from "node:test";
import assert from "node:assert/strict";
import { join } from "node:path";
import { ProgressBound, stepBound, stepBoundReason } from "../gate/step-bound.ts";
import { STEPS } from "../gate/step-table.mjs";
import { recordLines, type StepResult } from "./run.ts";
import { observedRun, testReservation } from "./run-observations-fixture.ts";

const buildKey = "landing-build";
/** A started job's handle that says whether it was released. */
function tracked(id: string) {
  const state = { released: false };
  return { state, job: testReservation(id, { release: () => { state.released = true; } }) };
}

test("the landing build logs its line wait, runs inside its own job, and ends it before the gate run starts", async () => {
  const f = observedRun(), build = tracked("build");
  f.effects.reserve = async (request, options) => {
    assert.deepEqual([request.key, options?.env?.NTS_MEMORY_PRIORITY], [buildKey, "landing"]);
    assert.match(request.what, /^landing build of [0-9a-f]{12}$/);
    // Admission policy is covered by live-admission.test.ts.
    options?.report?.(`memory: ${request.what} waits (landing): 3.0 GiB of room (3.0 GiB available) is below the 4.0 GiB start floor`);
    options?.report?.(`memory: ${request.what} starts after 1 s (landing): 5.0 GiB of room`);
    return build.job;
  };
  const originalRunner = f.candidate.runner;
  f.candidate.runner = request => {
    assert.equal(build.state.released, true, "the build's job ended before the gate run");
    assert.equal(request.owned.NTS_MACHINE_JOB, undefined, "the gate run registers itself");
    return originalRunner(request);
  };
  const ran = await f.execute(["build", "outcomes"]);
  assert.equal(ran.state, "green", ran.message);
  assert.equal(f.building[0]!.owned.NTS_MACHINE_JOB, "build", "the build runs inside its job");
  const log = f.files.readFileSync(join(f.run, "build.log"), "utf8");
  assert.match(log, /landing build of [0-9a-f]{12} waits \(landing\): .*below the 4\.0 GiB start floor/);
  assert.match(log, /starts after 1 s \(landing\)/);
});

test("reruns and service runs request their own rank and release their own job", async () => {
  const agent = observedRun("/agent"), service = observedRun("/service");
  const here = tracked("agent"), landing = tracked("landing");
  const agentStarted = Promise.withResolvers<void>(), releaseAgent = Promise.withResolvers<void>();
  const reserve = (rank: "agent" | "landing", held: ReturnType<typeof tracked>): typeof agent.effects.reserve => async (_request, options) => {
    assert.equal(options?.env?.NTS_MEMORY_PRIORITY, rank);
    return held.job;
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
    assert.equal(here.state.released, false);
    assert.equal((await service.execute(["build"])).state, "green");
    assert.equal(here.state.released, false, "service completion leaves the rerun's job running");
    assert.equal(landing.state.released, true);
  } finally { releaseAgent.resolve(); }
  assert.equal((await agentRun).state, "green");
  assert.equal(here.state.released, true);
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
