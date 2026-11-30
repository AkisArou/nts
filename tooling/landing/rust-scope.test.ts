// The landing's Rust test scope: the targets a change reaches, which only the
// landing's code hands to the tests step.
//
//   node tooling/gate/tooling-runner.ts tooling/landing/rust-scope.test.ts
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { assertLandingEnvironment } from "../gate/canonical-environment.ts";
import { unionChecks } from "../gate/checks.ts";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { fixtureEnvironment } from "../gate/test-environment.ts";
import { landingCpuMeasure, landingSelection, machineBudget, readLandingCosts, testsShare, type Table } from "./selection.ts";
import { ruleSelect } from "./rules.ts";
import { recordCosts } from "./service.ts";
import { dirname, join } from "node:path";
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

test("one landing selector updates its Rust cost bucket from committed compile readers", t => {
  const root = testScratch(t, "rust-cost-endpoints");
  const asset = "tooling/bench/build-records.ts", build = "tooling/deps/build.rs";
  const env = { ...fixtureEnvironment(t), GIT_AUTHOR_NAME: "t", GIT_AUTHOR_EMAIL: "t@t", GIT_COMMITTER_NAME: "t", GIT_COMMITTER_EMAIL: "t@t" };
  const git = (...args: string[]) => execFileSync("git", gitArguments(args), { cwd: root, env, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
  const write = (path: string, value: string) => {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), value);
  };
  const commit = (title: string) => {
    git("add", ".");
    git("commit", "-qm", title);
    return git("rev-parse", "HEAD");
  };
  write("tooling/gate/owed.mjs", `
    import {readFileSync} from "node:fs";
    export const allSteps = () => ["clippy", "tests"];
    export const selfTest = () => null;
    export const rustCompilePaths = changes => changes
      .filter(change => readFileSync(${JSON.stringify(build)}, "utf8").includes("rerun-if-changed=../bench/build-records.ts")
        && change.path === ${JSON.stringify(asset)}).map(change => change.path);
    export const owed = changes => [{name: "compile", paths: rustCompilePaths(changes),
      steps: rustCompilePaths(changes).length ? ["clippy", "tests"] : [], arms: []}];
    export const gateSteps = rules => rules.flatMap(rule => rule.steps);
  `);
  const noWatch = 'fn main() {}\n';
  write(build, noWatch);
  write(asset, "export const value = 1;\n");
  git("init", "-qb", "main");
  const original = commit("build without watch");
  const select = ruleSelect(root, join(root, "costs.json"), machineBudget(32));
  write(asset, "export const value = 2;\n");
  const ordinary = commit("first tooling edit");
  assert.equal(select(original, ordinary, [asset]).kind, "other");

  write(build, 'fn main() { println!("cargo:rerun-if-changed=../bench/build-records.ts"); }\n');
  const watched = commit("build watches the asset");
  write(asset, "export const value = 3;\n");
  const changed = commit("second tooling edit");
  write(build, noWatch);
  const selected = select(watched, changed, [asset]);
  assert.equal(selected.kind, "rust");
  assert.ok(selected.selection.landing.some(row => row.step === "clippy"));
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
