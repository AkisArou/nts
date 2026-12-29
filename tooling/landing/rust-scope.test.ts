// The landing's Rust test scope: the targets a change reaches, which only the
// landing's code hands to the tests step.
//
//   node tooling/gate/tooling-runner.ts tooling/landing/rust-scope.test.ts
import { test } from "node:test";
import assert from "node:assert/strict";
import { assertLandingEnvironment } from "../gate/canonical-environment.ts";
import { unionChecks } from "../gate/checks.ts";
import { landingCpuMeasure, readLandingCosts } from "./selection.ts";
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
