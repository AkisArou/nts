// The landing's tooling scope: the test files a change reaches, less the
// slow list, which only the full check runs.
//
//   node tooling/gate/tooling-runner.ts tooling/landing/tooling-scope.test.ts
import { test } from "node:test";
import assert from "node:assert/strict";
import { assertLandingEnvironment } from "../gate/canonical-environment.ts";
import { unionChecks } from "../gate/checks.ts";
import { moduleClosure } from "../gate/module-closure.ts";
import { gateSteps, owed, toolingOwed } from "../gate/owed.mjs";
import { rustSelectorTrust } from "../gate/rust-selector-selection.ts";
import { deferredSteps, describeSelection, landingSelection, machineBudget, owedToolingScope, readToolingSlow, toolingScope, type Table } from "./selection.ts";

const budget = machineBudget(32);
const table: Table = { build: { form: "as-is" }, tooling: { form: "as-is" }, "old-paths": { form: "tree" } };
const select = (tooling: ReturnType<typeof toolingScope>, toolingShare?: number) => landingSelection({
  owed: { steps: ["build", "tooling", "old-paths"] }, paths: ["tooling/gate/x.ts"], catalogue: ["build", "tooling", "old-paths"], table,
  inCorpus: () => false, rows: new Map(), cost: () => ({ cpu: 1000, wall: 100, measured: true, source: "landing" }), budget,
  tooling, ...(toolingShare === undefined ? {} : { toolingShare }),
});

test("a narrowed scope runs its files and defers the slow ones both lists name", () => {
  const scope = toolingScope("tooling/a.test.ts\ntooling/slow.test.ts\ntooling/b.test.ts", ["tooling/slow.test.ts", "tooling/other.test.ts"], ["tooling/slow.test.ts"]);
  assert.deepEqual(scope, { files: ["tooling/a.test.ts", "tooling/b.test.ts"], deferred: ["tooling/slow.test.ts"] });
  const selection = select(scope, 2 / 300);
  assert.ok(selection.landing.some(step => step.step === "tooling"));
  const slow = selection.deferred.find(row => row.why === "slow tests");
  assert.deepEqual(slow?.files, ["tooling/slow.test.ts"], "the deferral names the slow files the change reached");
  assert.ok(deferredSteps(selection).includes("tooling"), "the full check is told the landing left tooling files to it");
  assert.match(describeSelection(selection), /slow tests: tooling\n {4}tooling\/slow\.test\.ts/);
  assert.ok(selection.landing.find(step => step.step === "tooling")!.cost.cpu < 10, "the estimate scales with the share it runs");
});

test("a change cannot defer its own tests: only a file main and the change both list is deferred", () => {
  const added = toolingScope("tooling/mine.test.ts", [], ["tooling/mine.test.ts"]);
  assert.deepEqual(added, { files: ["tooling/mine.test.ts"], deferred: [] }, "listing itself in the change's slow list defers nothing");
  const removed = toolingScope("tooling/rewritten.test.ts", ["tooling/rewritten.test.ts"], []);
  assert.deepEqual(removed, { files: ["tooling/rewritten.test.ts"], deferred: [] }, "a rewrite that leaves the list runs at once");
});

test("the whole suite defers the slow list; a scope of slow files alone defers the step", () => {
  assert.deepEqual(toolingScope(null, ["tooling/slow.test.ts"], ["tooling/slow.test.ts"]), { files: null, deferred: ["tooling/slow.test.ts"] });
  const only = select(toolingScope("tooling/slow.test.ts", ["tooling/slow.test.ts"], ["tooling/slow.test.ts"]));
  assert.ok(!only.landing.some(step => step.step === "tooling"), "nothing left to run here");
  assert.deepEqual(only.deferred.filter(row => row.step === "tooling").map(row => [row.why, row.files]), [["slow tests", ["tooling/slow.test.ts"]]]);
});

test("a change that owes no tooling step has no scope and defers no slow test", () => {
  const slow = ["tooling/slow.test.ts"];
  assert.equal(owedToolingScope(["old-paths", "records"], null, slow, slow), undefined, "a docs-only change names no deferred tests");
  assert.deepEqual(owedToolingScope(["tooling"], null, slow, slow), { files: null, deferred: slow });
  assert.deepEqual(owedToolingScope("all", null, slow, slow), { files: null, deferred: slow });
});

test("the slow list is read strictly, and an absent list defers nothing", () => {
  assert.deepEqual(readToolingSlow(null), []);
  assert.deepEqual(readToolingSlow(JSON.stringify({ version: 1, files: [{ path: "tooling/a.test.ts", seconds: 3 }] })), ["tooling/a.test.ts"]);
  for (const bad of [{ version: 2, files: [] }, { version: 1, files: [{ path: "tests/a.ts", seconds: 3 }] }, { version: 1, files: [{ path: "tooling/a b.test.ts", seconds: 3 }] }, { version: 1, files: [{ path: "tooling/a.test.ts" }] }])
    assert.throws(() => readToolingSlow(JSON.stringify(bad)), /invalid tooling slow list/);
});

test("the tooling scope reaches a landing only from its code: a shell that sets it is refused by name", () => {
  for (const name of ["NTS_TOOLING_FILES", "NTS_TOOLING_DEFERRED"])
    assert.throws(() => assertLandingEnvironment({ [name]: "tooling/a.test.ts" }), new RegExp(`verdict-policy overrides are not allowed for land: ${name}`));
  assert.doesNotThrow(() => assertLandingEnvironment({}));
});

test("endpoint scopes union by line, and either endpoint's whole suite is the whole suite", () => {
  const a = { steps: ["tooling"], interop: null, tooling: "tooling/new folder/a.test.ts\ntooling/b.test.ts" };
  const b = { steps: ["tooling"], interop: null, tooling: "tooling/c.test.ts\ntooling/b.test.ts" };
  assert.equal(unionChecks(a, b).tooling, "tooling/b.test.ts\ntooling/c.test.ts\ntooling/new folder/a.test.ts");
  assert.equal(unionChecks(a, { ...b, tooling: null }).tooling, null);
  assert.equal(unionChecks(a, { steps: ["old-paths"], interop: null }).tooling, a.tooling, "an endpoint that owes no tooling leaves the other's scope");
});

test("the historical checker and registry reach their readers without widening tooling leaves", () => {
  const checker = "tooling/gate/tooling-type-checker.ts";
  const registry = "tooling/gate/tsconfig.tooling-types.json";
  const inputs = moduleClosure([checker]);
  assert.ok(inputs.includes(registry));
  assert.ok(!inputs.includes("tooling/tsconfig.json"));

  const options = { ...rustSelectorTrust(process.cwd()), corpusProjects: "declared" as const };
  const selectPath = (path: string) => owed([{ path, added: false }], options);
  for (const path of [registry, checker]) {
    const rules = selectPath(path);
    assert.ok(gateSteps(rules).includes("tooling-types"), path);
    const files = toolingOwed(rules);
    assert.ok(Array.isArray(files) && files.includes("tooling/landing/inventories.test.ts"), path);
  }
  const leaf = "tooling/gate/rank-slice-writers.ts";
  const rules = selectPath(leaf);
  const steps = gateSteps(rules);
  assert.ok(steps.includes("tooling-types"), leaf);
  assert.ok(!steps.includes("services-smoke"), leaf);
  const files = toolingOwed(rules);
  assert.ok(Array.isArray(files) && files.includes("tooling/gate/rank-slice-writers.test.ts"), leaf);
  assert.ok(!files.includes("tooling/gate/state-version.test.ts"), leaf);
});
