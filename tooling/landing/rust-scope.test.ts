// The landing's Rust test scope: the targets a change reaches, which only the
// landing's code hands to the tests step.
//
//   node tooling/gate/tooling-runner.ts tooling/landing/rust-scope.test.ts
import { test } from "node:test";
import assert from "node:assert/strict";
import { assertLandingEnvironment } from "../gate/canonical-environment.ts";
import { unionChecks } from "../gate/checks.ts";
import { landingCpuMeasure, landingSelection, machineBudget, readLandingCosts, testsShare, type Table } from "./selection.ts";
import { recordCosts } from "./service.ts";
import { join } from "node:path";
import { testScratch } from "../gate/test-scratch.ts";

test("the Rust test scope reaches a landing only from its code: a shell that sets it is refused by name", () => {
  assert.throws(() => assertLandingEnvironment({ NTS_RUST_TARGETS: "compiler/core/src/lib.rs" }), /verdict-policy overrides are not allowed for land: NTS_RUST_TARGETS/);
  assert.doesNotThrow(() => assertLandingEnvironment({}));
});

test("endpoint Rust scopes union by line, and either endpoint's every target is every target", () => {
  const a = { steps: ["tests"], interop: null, rust: "compiler/core/src/lib.rs\ntooling/cli/src/main.rs" };
  const b = { steps: ["tests"], interop: null, rust: "build/src/lib.rs\ntooling/cli/src/main.rs" };
  assert.equal(unionChecks(a, b).rust, "build/src/lib.rs\ncompiler/core/src/lib.rs\ntooling/cli/src/main.rs");
  assert.equal(unionChecks(a, { ...b, rust: null }).rust, null, "an endpoint that could not narrow owes every target");
  assert.equal(unionChecks(a, { steps: ["old-paths"], interop: null }).rust, a.rust, "an endpoint that owes no tests leaves the other's scope");
});

test("a narrowed tests step is estimated from its targets' binaries, and an unmeasured target keeps the whole step's cost", () => {
  const record = JSON.stringify({ "compiler/core/tests/integration_memory.rs": 3, "tooling/cli/tests/integration.rs": 220, "compiler/codegen/jvm/tests/integration.rs": 380, "tooling/cli integration-89eada2583eda5e9": 999 });
  assert.deepEqual(testsShare(record, ["compiler/core/tests/integration_memory.rs"]), { cpu: 3 / 603, wall: 3, longest: 380 }, "older keys that name no target are not the step's");
  assert.equal(testsShare(record, ["compiler/core/tests/integration_memory.rs", "tooling/new/tests/integration.rs"]), undefined);
  assert.equal(testsShare(null, ["compiler/core/tests/integration_memory.rs"]), undefined);
  const table: Table = { tests: { form: "as-is" } };
  const select = (share?: ReturnType<typeof testsShare>) => landingSelection({ owed: { steps: ["tests"] }, paths: ["compiler/core/tests/memory_analysis.rs"], catalogue: ["tests"], table,
    inCorpus: () => false, rows: new Map(), cost: () => ({ cpu: 5000, wall: 400, measured: true, source: "landing" }), budget: machineBudget(32), ...(share ? { testsShare: share } : {}) });
  const narrowed = select(testsShare(record, ["compiler/core/tests/integration_memory.rs"]))!.landing.find(step => step.step === "tests")!;
  // The whole run's fixed phases stay: 400 s less its 380 s longest binary, plus the owed 3 s one.
  assert.ok(narrowed.cost.cpu < 30 && narrowed.cost.wall === 23, JSON.stringify(narrowed.cost));
  assert.deepEqual(select().landing.find(step => step.step === "tests")!.cost.cpu, 5000);
});

test("a narrowed step's cost never stands in for the whole step's", t => {
  const home = testScratch(t, "rust-scope-costs");
  const step = (name: string) => ({ name, verdict: "PASS", cpu: 10, wall: 5, cpu_measure: landingCpuMeasure(name) });
  const ran = (scopes: object) => ({ state: "green", message: "", run: home, steps: [step("tests"), step("tooling"), step("old-paths")], pending: [], refresh: [], wall_s: 5, scopes }) as never;
  recordCosts(home, ran({ interop: null, doctests: null, rust: ["compiler/core/src/lib.rs"], tooling: { files: ["tooling/a.test.ts"], deferred: [] } }), "rust");
  const narrowed = readLandingCosts(join(home, "costs.json"));
  assert.ok(![...narrowed.keys()].some(key => key.startsWith("tests") || key.startsWith("tooling")), [...narrowed.keys()].join(" "));
  recordCosts(home, ran({ interop: null, doctests: null }), "rust");
  assert.ok([...readLandingCosts(join(home, "costs.json")).keys()].some(key => key.startsWith("tests")), "a whole run records its cost");
});
