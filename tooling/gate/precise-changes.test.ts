import {testEnvironment} from "./test-environment.ts";
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { gateRunSteps, gateSteps, owed, TREE_CHECKS } from "./owed.mjs";
import { preciseChange } from "./precise-changes.ts";

const change = (path: string, before: string, after: string) => ({ path, before, after, sameMode: true });
const steps = (path: string, before: string, after: string) => gateSteps(owed([change(path, before, after)]));

test("documentation and notebook records owe only declared tree checks", () => {
  const listed = spawnSync(process.execPath, ["tooling/gate/run.mjs", "--tree-only"], {env:testEnvironment(), encoding: "utf8" });
  assert.equal(listed.status, 0);
  // New documentation below the top level, and an edit of any page that
  // keeps its mode (a type change at the top level changes the root's listing).
  for (const row of [{ path: "docs/architecture-new.md", added: true }, { path: "docs/records/notebooks/new.md", added: true },
    ...["docs/architecture.md", "AGENTS.md", "CLAUDE.md", "README.md"].map(path => ({ path, added: false, sameMode: true }))]) {
    const got = gateSteps(owed([row]));
    assert.deepEqual(got, TREE_CHECKS, row.path);
    for (const name of got) assert.ok(listed.stdout.split(/\s+/).includes(name), name);
  }
  // A new top-level entry changes the repository root's listing, which the
  // build crate's tests read: it owes them whatever it holds. The bench
  // tests' comparators run from a workspace of their own and never list it.
  const topLevel = owed([{ path: "NOTICE.md", added: true }]);
  assert.ok(topLevel.some(row => row.name === "directory membership read by build/tests/integration.rs" && (row.steps as readonly string[]).includes("tests")));
  assert.ok(!topLevel.some(row => row.name === "directory membership read by tooling/bench/tests/integration.rs"));
});

test("classification prose owes audit without record replay, class/match edits owe records", () => {
  for (const path of ["tooling/census/features.json", "tooling/census/test262-exclusions.json"]) {
    const text = readFileSync(path, "utf8"), old = JSON.parse(text), updated = structuredClone(old);
    if (old.features) updated.features["AggregateError"].authority = "docs/language/boundaries.md";
    else updated.exclusions[0].reason += " Revised explanation.";
    const got = steps(path, text, JSON.stringify(updated));
    assert.deepEqual(got, [...TREE_CHECKS,"jvm-members"]);
    assert.ok(!got.includes("build"));
    if (old.features) updated.features["AggregateError"].class = "supported";
    else updated.exclusions[0].match = "other.js";
    const meaning = steps(path, text, JSON.stringify(updated));
    for (const name of ["audit", "test262", "test262-cases", "test262-builtins-cases", "test262-rest-cases", "test262-jvm", "test262-llvm", "typescript-c", "typescript-llvm", "typescript-jvm"]) assert.ok(meaning.includes(name), name);
  }
});

test("unknown classification fields, invalid JSON and modes retain existing obligations", () => {
  const path = "tooling/census/features.json", text = readFileSync(path, "utf8");
  const updated = JSON.parse(text);
  updated.features.AggregateError.new_selector = "meaning";
  assert.equal(preciseChange(change(path, text, JSON.stringify(updated))), null);
  assert.equal(preciseChange(change(path, text, "{")), null);
  assert.equal(preciseChange({ ...change("tooling/config/x.ts", "// old\nlet x;", "// new\nlet x;"), sameMode: false }), null);
});

test("Rust prose owes its doctests and the Cargo checks of its source digest readers", () => {
  const rules = owed([change("compiler/core/src/hir/escape.rs", "/// old\nfn f() {}", "/// new\nfn f() {}")]);
  const got = new Set(gateSteps(rules));
  // #1379 requires the runtime structure check for every Rust source change.
  assert.ok(got.has("rust-runtime-structure"), "rust-runtime-structure");
  // #1243 retains emitted watches, including the CLI and bench digests.
  // Only the changed bytes are observed here, so no backend suites run.
  assert.deepEqual(got, new Set([...TREE_CHECKS, "rust-runtime-structure", "jvm-members", "doctests", "build", "clippy", "rustfmt", "tests"]));
  assert.deepEqual(rules.flatMap((r: {doctests?: string[]}) => r.doctests ?? []), ["nts-core"]);
  assert.ok(steps("compiler/core/src/hir/escape.rs", "fn f() { a(); }", "fn f() { b(); }").includes("memory"));
});

test("ordinary C/TypeScript comments retain byte audits; fixtures and unknown syntax stay guarded", () => {
  for (const path of ["tooling/example.c", "tooling/example.ts"]) {
    assert.deepEqual(steps(path, "// old\n", "// new\n"), [...TREE_CHECKS,"jvm-members"]);
  }
  assert.deepEqual(steps("standalone/example.ts","// old\n","// new\n"),TREE_CHECKS,"comments outside declared byte populations retain their precise checks");
  const fixture = steps("tests/programs/arith/src/main.ts", "// old\n", "// new\n");
  assert.ok(fixture.includes("examples"));
  const cli = steps("tooling/cli/unsupported.ts", "let r=/a/; // old", "let r=/a/; // new");
  assert.ok(!cli.includes("build"));
  assert.deepEqual(gateRunSteps(cli), ["build", ...cli]);
  const mixed = gateSteps(owed([{ path: "docs/new.md", added: true }, { path: "compiler/core/src/hir/escape.rs" }]));
  for (const name of ["memory", "rc", "llvm-rc", "tests"]) assert.ok(mixed.includes(name), name);
});

test("fixture front matter still owes TypeScript records and backend markers owe outcomes", () => {
  const frontMatter = steps("tests/typescript/enums/main.ts", "/*--- features: [ts-enum] ---*/\n", "/*--- features: [ts-namespace] ---*/\n");
  for (const step of ["typescript-c", "typescript-llvm", "typescript-jvm"]) assert.ok(frontMatter.includes(step), step);
  assert.ok(steps("tests/outcomes/example/main.ts", "// backend: c\n", "// backend: llvm\n").includes("outcomes"));
  assert.ok(steps("tooling/example.ts", "// backend: c\n", "// backend: llvm\n").includes("build"));
});
