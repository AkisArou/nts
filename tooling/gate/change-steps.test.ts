import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { changeSteps, readTree, ROWS, SelectionUnavailable, type Tree } from "./change-steps.ts";
import { gitArguments } from "./git-arguments/main.ts";
import { STEPS } from "./step-table.mjs";
import { testScratch } from "./test-scratch.ts";
import { COMPILER_TOOLING_TESTS } from "./tooling-discovery.ts";

const COMPILER = [...COMPILER_TOOLING_TESTS].sort();
const tree: Tree = {
  tests: [...COMPILER, "tooling/bench/groups.test.ts", "tooling/gate/lines.test.ts", "tooling/landing/queue.test.ts", "tooling/records/pending.test.ts", "tooling/tasks/audit.test.ts"].sort(),
  crates: ["tooling/bench/"],
  importers: new Map([
    ["tooling/tasks/links.ts", new Set(["tooling/landing/git.ts"])],
    ["tooling/landing/git.ts", new Set(["tooling/landing/queue.test.ts"])],
    ["tooling/census/names.ts", new Set(["tooling/gate/tests.mjs"])],
    ["compiler/core/tests/contract.json", new Set(["tooling/records/pending.test.ts"])],
  ]),
  rustNamed: new Set(["tooling/differential/oracle-emit.ts"]),
};
const of = (...paths: string[]) => changeSteps(paths, tree);
const RUST = ["build", "clippy", "tests"];
const owes = (steps: readonly string[], wanted: readonly string[]) => wanted.filter(step => !steps.includes(step));

test("a path no row matches runs every step the table names and every tooling test", () => {
  const all = of("a-new-folder/file.txt");
  assert.deepEqual(all.unmapped, ["a-new-folder/file.txt"]);
  assert.deepEqual(owes(all.steps, ROWS.flatMap(row => row.steps ?? [])), []);
  assert.deepEqual(owes(all.steps, [...RUST, "memory", "example-refusals", "tooling"]), []);
  assert.equal(all.tooling, null);
  assert.equal(all.reach.length, STEPS.length);
  // It stays so beside paths that owe little.
  assert.equal(of("docs/plan.md", "a-new-folder/file.txt").tooling, null);
});

test("any code change runs the Rust tests whole, and the tooling tests that run the compiler", () => {
  for (const path of ["compiler/core/src/lib.rs", "runtime/c/nts_runtime.h", "runtime/react/src/index.ts", "tests/refusals/x/src/main.ts", "benchmarks/harness.ts", "build/build.rs",
    "third_party/tsrs/Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "tooling/bench/src/main.rs", "tooling/bench/run-session.ts", "tooling/memory/harness.c", "tooling/differential/oracle-emit.ts",
    "results/oracle-counts/tests/programs/x.json"]) {
    const { steps, reach } = of(path);
    assert.deepEqual(owes(steps, [...RUST, "test262"]), [], path);
    assert.equal(reach.length, STEPS.length, `${path}: the full check runs every step for it`);
  }
  assert.deepEqual(of("compiler/core/src/lib.rs").tooling, COMPILER);
});

test("a docs change runs the tree checks alone, before landing and after", () => {
  for (const path of ["docs/workflow.md", "docs/records/1.md", "AGENTS.md", "licenses/x/LICENSE"]) {
    const { steps, reach, tooling } = of(path);
    assert.deepEqual([steps, tooling], [reach, []], path);
    assert.ok(steps.includes("records") && steps.includes("format"), path);
    assert.ok(steps.every(step => STEPS.find(row => row.name === step)?.treeOnly), `${path}: ${steps.join(" ")}`);
  }
});

test("a fixture runs its own step before it lands", () => {
  assert.deepEqual(owes(of("tests/programs/x/src/main.ts").steps, ["expect-ir", "example-refusals"]), []);
  assert.deepEqual(owes(of("tests/memory/x/src/main.ts").steps, ["memory"]), []);
  assert.deepEqual(owes(of("tests/outcomes/x/src/main.ts").steps, ["jvm-verifies"]), []);
  assert.ok(!of("compiler/core/src/lib.rs").steps.includes("memory"));
});

test("a tooling change runs its folder's tests, and the tests its importers reach", () => {
  const links = of("tooling/tasks/links.ts");
  assert.deepEqual(links.tooling, ["tooling/landing/queue.test.ts", "tooling/tasks/audit.test.ts"]);
  assert.ok(links.steps.includes("services-smoke") && !links.steps.includes("tests"));
  assert.ok(of("tooling/census/names.ts").steps.includes("tests"), "the tests step's own script imports it");
  assert.ok(of("compiler/core/tests/contract.json").tooling!.includes("tooling/records/pending.test.ts"), "a test outside the compiler reads this file");
});

test("gate and landing code runs every tooling test; a test file runs its folder's", () => {
  for (const path of ["tooling/gate/change-steps.ts", "tooling/gate/lines.ts", "tooling/landing/queue.ts", "tooling/gate/token.sh"]) assert.equal(of(path).tooling, null, path);
  assert.deepEqual(of("tooling/landing/queue.test.ts").tooling, ["tooling/landing/queue.test.ts"]);
  assert.deepEqual(of("tooling/conformance/integrity.known").tooling, [], "an expectation owes the tests that read it");
});

test("the runner and the linked inputs run the Rust tests and every tooling test", () => {
  for (const path of ["tooling/gate/run.mjs", "tooling/gate/step-table.mjs", "tooling/inputs/link.ts", "tooling/differential/command-entry/main.ts"]) {
    assert.deepEqual(owes(of(path).steps, RUST), [], path);
    assert.equal(of(path).tooling, null, path);
  }
});

test("several paths owe the union of what each owes", () => {
  const paths = ["docs/workflow.md", "tests/memory/x/src/main.ts", "tooling/tasks/links.ts"], together = of(...paths);
  const steps = new Set(paths.flatMap(path => of(path).steps)), files = new Set(paths.flatMap(path => of(path).tooling!));
  assert.deepEqual(together.steps, STEPS.map(step => step.name).filter(step => steps.has(step)));
  assert.deepEqual(together.tooling, [...files].sort());
});

test("a step brings the steps it needs", () => {
  assert.ok(of("tooling/gate/lines.test.ts").steps.includes("tooling"));
  const reads = { ...tree, importers: new Map([["tooling/census/a.ts", new Set([COMPILER[0]!])]]) };
  assert.ok(changeSteps(["tooling/census/a.ts"], reads).steps.includes("build"), "a tooling test that runs the compiler needs it built");
});

test("the tree's imports, crates and Rust-named files are read from the commit", t => {
  const root = testScratch(t, "change-steps");
  const git = (...args: string[]) => {
    const run = spawnSync("git", gitArguments(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", ...args]), { cwd: root, encoding: "utf8" });
    assert.equal(run.status, 0, run.stderr);
    return run.stdout.trim();
  };
  const write = (path: string, text: string) => { mkdirSync(dirname(join(root, path)), { recursive: true }); writeFileSync(join(root, path), text); };
  write("tooling/a/one.ts", "export const one = 1;\n");
  write("tooling/a/two.ts", "import { one } from './one.ts';\nconst data = new URL(\"../../compiler/data.json?raw\", import.meta.url);\n");
  write("tooling/a/two.test.ts", 'await import("./two.ts");\n');
  write("tooling/crate/Cargo.toml", "");
  write("compiler/src/lib.rs", 'const RUN: &str = "tooling/a/run.sh";\nconst TEXT: &str = include_str!("../../tooling/a/text.txt");\n');
  git("init", "-q"); git("add", "-A"); git("commit", "-qm", "one");
  write("tooling/a/two.test.ts", "\n");
  const seen = readTree(root, git("rev-parse", "HEAD"));
  assert.deepEqual(seen.tests, ["tooling/a/two.test.ts"]);
  assert.deepEqual(seen.crates, ["tooling/crate/"]);
  assert.deepEqual([...seen.rustNamed].sort(), ["tooling/a/run.sh", "tooling/a/text.txt"]);
  assert.deepEqual(changeSteps(["tooling/b/x.ts", "tooling/a/one.ts"], seen).tooling, ["tooling/a/two.test.ts"]);
  assert.deepEqual([...seen.importers.get("compiler/data.json")!], ["tooling/a/two.ts"]);
  assert.throws(() => readTree(root, "0".repeat(40)), error => error instanceof SelectionUnavailable && /git ls-tree/.test(error.message), "a git failure holds the change; it never refuses it");
});
