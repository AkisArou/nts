// The landing's tooling scope: the test files a change reaches, less the
// slow list, which only the full check runs.
//
//   node tooling/gate/tooling-runner.ts tooling/landing/tooling-scope.test.ts
import { test } from "node:test";
import assert from "node:assert/strict";
import { assertLandingEnvironment } from "../gate/canonical-environment.ts";
import { unionChecks } from "../gate/checks.ts";
import { deferredSteps, describeSelection, landingSelection, machineBudget, readToolingSlow, toolingScope } from "./selection.ts";

const select = (tooling: ReturnType<typeof toolingScope>, toolingShare?: number) => landingSelection({
  steps: ["build", "tooling", "old-paths"], reach: ["build", "tooling", "old-paths"], rows: new Map(),
  cost: () => ({ cpu: 1000, wall: 100, measured: true, source: "landing" }), budget: machineBudget(32),
  tooling, ...(toolingShare === undefined ? {} : { toolingShare }),
});

test("a narrowed scope runs its files and defers the slow ones both lists name", () => {
  const scope = toolingScope(["tooling/a.test.ts", "tooling/slow.test.ts", "tooling/b.test.ts"], ["tooling/slow.test.ts", "tooling/other.test.ts"], ["tooling/slow.test.ts"]);
  assert.deepEqual(scope, { files: ["tooling/a.test.ts", "tooling/b.test.ts"], deferred: ["tooling/slow.test.ts"] });
  const selection = select(scope, 2 / 300);
  assert.ok(selection.landing.some(step => step.step === "tooling"));
  const slow = selection.deferred.find(row => row.why === "slow tests");
  assert.deepEqual(slow?.files, ["tooling/slow.test.ts"], "the deferral names the slow files the change reached");
  assert.ok(deferredSteps(selection).includes("tooling"), "the full check is told the landing left tooling files to it");
  assert.match(describeSelection(selection, new Set()), /slow tests left to the full check: tooling\/slow\.test\.ts/);
  assert.ok(selection.landing.find(step => step.step === "tooling")!.cost.cpu < 10, "the estimate scales with the share it runs");
});

test("a change cannot defer its own tests: only a file main and the change both list is deferred", () => {
  const added = toolingScope(["tooling/mine.test.ts"], [], ["tooling/mine.test.ts"]);
  assert.deepEqual(added, { files: ["tooling/mine.test.ts"], deferred: [] }, "listing itself in the change's slow list defers nothing");
  const removed = toolingScope(["tooling/rewritten.test.ts"], ["tooling/rewritten.test.ts"], []);
  assert.deepEqual(removed, { files: ["tooling/rewritten.test.ts"], deferred: [] }, "a rewrite that leaves the list runs at once");
});

test("the whole suite defers the slow list; a scope of slow files alone defers the step", () => {
  assert.deepEqual(toolingScope(null, ["tooling/slow.test.ts"], ["tooling/slow.test.ts"]), { files: null, deferred: ["tooling/slow.test.ts"] });
  const only = select(toolingScope(["tooling/slow.test.ts"], ["tooling/slow.test.ts"], ["tooling/slow.test.ts"]));
  assert.ok(!only.landing.some(step => step.step === "tooling"), "nothing left to run here");
  assert.deepEqual(only.deferred.filter(row => row.step === "tooling").map(row => [row.why, row.files]), [["slow tests", ["tooling/slow.test.ts"]]]);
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
