// The landing selection: what a landing runs and leaves, and its estimate.
//
//   node --test tooling/landing/selection.test.ts
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { STEPS } from "../gate/step-table.mjs";
import { GNU_CPU_MEASURE, readStepBaseline, STEP_CPU_MEASURE } from "../gate/step-time.ts";
import { ruleSelect } from "./rules.ts";
import { scratchRepo } from "./scratch-repo.ts";
import {
  costKey, costLookup, deferredSteps, describeSelection, landingCpuMeasure, landingSelection, landingSteps, machineBudget, readBaseline,
  readLandingCosts, stepSeconds, type SelectionInput, type StepCost, type StepRow,
} from "./selection.ts";

const budget = machineBudget(32); // 24 slots, as the gate sizes itself on this machine
const rows = new Map<string, StepRow>((STEPS as readonly StepRow[]).map(row => [row.name, row]));
const measured = (cpu: number, wall?: number): StepCost => ({ cpu, ...(wall ? { wall } : {}), measured: true, source: "fixture" });
const fromHistory = (known: Record<string, StepCost>) => (step: string): StepCost => known[step] ?? { cpu: 60, measured: false, source: "default" };
const select = (steps: string[], after: string[], more: Partial<SelectionInput> = {}) =>
  landingSelection({ steps, reach: [...steps, ...after], rows, cost: fromHistory({}), budget, ...more });

test("a landing runs the steps the change owes, build first, and leaves the rest of its reach", () => {
  const s = select(["clippy", "build", "tests"], ["examples", "jvm"]);
  assert.deepEqual(landingSteps(s), ["build", "clippy", "tests"]);
  assert.deepEqual(deferredSteps(s), ["examples", "jvm"]);
  assert.match(describeSelection(s, new Set()), /left to the full check: examples jvm\n/);
  // An estimate over the ten minutes is said, and moves no step.
  const long = select(["build", "tests"], [], { cost: fromHistory({ tests: measured(9600) }) });
  assert.equal(long.fits, false);
  assert.deepEqual(landingSteps(long), ["build", "tests"]);
});

test("the change's table decides, over the steps its tree still has and the slow list both sides name", t => {
  const s = scratchRepo(t, "selection"), slow = "tooling/records/slow.test.ts", mine = "tooling/records/mine.test.ts", other = "tooling/tasks/other.test.ts";
  const steps = (...names: string[]) => names.map(name => `  { name: "${name}" },`).join("\n"), list = (...files: string[]) => JSON.stringify({ version: 1, files: files.map(path => ({ path, seconds: 100 })) });
  const base = s.commit({ "tooling/gate/step-table.mjs": steps("build", "clippy", "tests", "tooling", "format", "jvm"), "tooling/gate/tooling-slow.json": list(slow), [slow]: "", [mine]: "", [other]: "" }, "base");
  const ask = (tip: string, path: string) => ruleSelect(s.root, join(s.root, "no-costs.json"), budget)(base, tip, [path]);
  const tool = ask(s.commit({ "tooling/records/x.ts": "", "tooling/gate/tooling-slow.json": list(slow, mine) }, "a tool"), "tooling/records/x.ts");
  assert.deepEqual(tool.tooling, { files: [mine], deferred: [slow] }, "a change cannot defer its own tests");
  assert.deepEqual([landingSteps(tool.selection).sort(), tool.kind], [["format", "tooling"], "other"]);
  const code = ask(s.commit({ "compiler/a.rs": "", "tooling/gate/step-table.mjs": steps("build", "tests", "tooling", "format", "jvm") }, "code that removes a step"), "compiler/a.rs");
  assert.deepEqual([landingSteps(code.selection).sort(), code.kind], [["build", "format", "tests"], "rust"]);
  assert.deepEqual(deferredSteps(code.selection).sort(), ["jvm", "tooling"]);
});

test("a step's seconds are its CPU over its granted width, or its measured parallelism when more", () => {
  const tests = rows.get("tests")!; // eight slots; each test binary runs threads of its own
  assert.equal(stepSeconds(measured(4800), tests, budget), 600);
  assert.ok(Math.abs(stepSeconds(measured(4800, 300), tests, budget) - 300) < 1e-9, "sixteen cores reached on eight slots");
  assert.equal(stepSeconds(measured(4800, 2000), tests, budget), 600, "a contended run does not narrow the granted width");
  assert.equal(stepSeconds(measured(100, 1), tests, budget), 100 / 24, "never wider than the run");
  const frontends = { ...budget, frontends: 2 };
  assert.equal(stepSeconds(measured(800), rows.get("examples")!, frontends), 400, "the frontend cap narrows a frontend step");
});

test("measured by the landing check, a step's width is the parallelism it reached there", () => {
  // A warm compiler change on this machine: the incremental build reached 3.6 of its 8 slots.
  const build: StepCost = { cpu: 111, wall: 31, measured: true, source: "landing" };
  assert.equal(stepSeconds(build, rows.get("build")!, budget), 31);
  assert.equal(stepSeconds({ ...build, source: "baseline" }, rows.get("build")!, budget), 111 / 8, "a full gate's measurement keeps the granted width");
  assert.equal(stepSeconds({ cpu: 0, wall: 1, measured: true, source: "landing" }, rows.get("build")!, budget), 0);
});

test("the estimate is the build, then the work or the longest step, whichever is longer", () => {
  const s = select(["build", "clippy", "tests"], [], { cost: fromHistory({ build: measured(800), clippy: measured(600), tests: measured(4000) }) });
  assert.equal(s.estimate.build, 800 / 8);
  assert.equal(s.estimate.work, 4600 / 24);
  assert.equal(s.estimate.longest, 4000 / 8);
  assert.equal(s.estimate.seconds, 100 + 500);
});

test("recorded costs: the landing check's own by kind of change, then the baseline, then a minute at full width", () => {
  const file = "/observed/costs.json";
  const data = new Map([[file, JSON.stringify({ version: 2, steps: {
    "build:rust": { cpu: 700, wall: 120,cpu_measure:GNU_CPU_MEASURE }, "build:other": { cpu: 4,cpu_measure:GNU_CPU_MEASURE }, tooling: { cpu: 500, wall: 240,cpu_measure:STEP_CPU_MEASURE },legacy:{cpu:0.1,cpu_measure:GNU_CPU_MEASURE},
    "tests:nonsense": { cpu: 1 }, bogus: { cpu: -1 },
  } })]]);
  const read = (path: string) => {
    const text = data.get(path);
    if (text === undefined) throw Object.assign(Error("missing cost record"), { code: "ENOENT" });
    return text;
  };
  const costRecord = (path: string) => readLandingCosts(path, assert.fail, read);
  const own = costRecord(file);
  assert.deepEqual([...own.keys()].sort(), ["build:other", "build:rust", "tooling"]);
  const baseline = readBaseline(`# step\twall\tcpu\tslots\ntests\t219.1\t3253.8\t8\t${STEP_CPU_MEASURE}\nclippy\t0.3\t0.2\t6\t${STEP_CPU_MEASURE}\nbad\tx\ty\t1\n`);
  const rust = costLookup(own, baseline, "rust", rows, budget), other = costLookup(own, baseline, "other", rows, budget);
  assert.equal(rust("build").cpu, 700);
  assert.equal(other("build").cpu, 4);
  assert.equal(rust("tests").source, "baseline");
  assert.equal(rust("tests").cpu, 3253.8);
  assert.equal(rust("tooling").source, "landing");
  assert.deepEqual(rust("examples"), { cpu: 60 * 8, measured: false, source: "default" });
  assert.equal(costKey("tests", "rust"), "tests:rust");
  assert.equal(costKey("examples", "rust"), "examples");
  assert.deepEqual([...costRecord("/observed/missing.json")], []);
  data.set(file, "{not json");
  assert.deepEqual([...costRecord(file)], []);
  // The committed baseline parses.
  const committed=readFileSync(new URL("../gate/times.tsv",import.meta.url),'utf8');
  for(const [name,row] of readStepBaseline(committed))assert.equal(readBaseline(committed).has(name),row.cpu_measure===landingCpuMeasure(name));
  assert.equal(readBaseline('tests\t2\t0.1\t1\n').size,0,'a legacy CPU baseline cannot estimate cgroup work');
});
