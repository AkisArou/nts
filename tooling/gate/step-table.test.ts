import { spawnTestUnit } from "./test-unit.ts";
// The step table's dependencies: every one names a step, and none waits for
// itself, so the runner never waits for ever on a prerequisite.
//
//   node --test tooling/gate/step-table.test.ts
import assert from "node:assert/strict";
import {existsSync, mkdirSync, renameSync, symlinkSync, writeFileSync, rmSync} from "node:fs";
import {join} from "node:path";
import {randomUUID} from "node:crypto";

import {test} from "node:test";
import {fileURLToPath} from "node:url";
import {gateEnvironment} from './canonical-environment.ts';
import {hostEnvironment} from './host-environment.ts';
import {STEPS, stepTableProblem} from "./step-table.mjs";
import {copyModuleClosure} from "./module-closure-fixture.ts";
import {removable} from "./run-temporary.ts";
import {spawnTest} from "./test-wait.ts";
import {newTestScratch} from "./test-scratch.ts";
import {ownMemory} from "./test-memory.ts";
import {toolingSliceArgs} from "./tooling-slice.ts";

test('the shell and runner catalogues contain exactly the same complete step set',()=>{
  const listed=spawnTest('sh',[fileURLToPath(new URL('./all.sh',import.meta.url)),'--list'],{encoding:'utf8'});
  assert.equal(listed.status,0,listed.stderr);
  const names=listed.stdout.trim().split('\n');
  assert.equal(new Set(names).size,names.length,'the shell cannot define a step twice');
  assert.deepEqual(names.sort(),STEPS.map(row=>row.name).sort());
});

test("the table's dependencies all name steps, and none waits for itself", () => {
  assert.equal(stepTableProblem(STEPS), null);
  assert.equal(stepTableProblem([{ name: "a", needs: ["gone"] }]), "a depends on gone, which is not a step");
  assert.equal(stepTableProblem([{ name: "a", needs: ["a"] }]), "steps wait for one another: a -> a");
  assert.equal(stepTableProblem([{ name: "a", needs: ["b"] }, { name: "b", after: ["c"] }, { name: "c", needs: ["a"] }]),
    "steps wait for one another: a -> b -> c -> a");
  assert.equal(stepTableProblem([{ name: "a", after: ["b"] }, { name: "b", needs: ["c"] }, { name: "c" }]), null, "a chain is not a cycle");
});

test("a step's own temporary is declared true, on a fixed step", () => {
  assert.equal(stepTableProblem([{ name: "a", slots: 1, doc: "", ownTemporary: true }]), null);
  assert.equal(stepTableProblem([{ name: "a", slots: 1, doc: "", ownTemporary: (2 ** 30) as never }]), "a declares ownTemporary as 1073741824; it is true or absent");
  assert.equal(stepTableProblem([{ name: "a", slots: 1, doc: "", ownTemporary: true, elastic: true }]), "a declares a temporary of its own, which only a fixed step's runner can admit before its start");
});

test("a step's build target is declared \"target\", on a fixed step, and every step that takes Cargo's lock or Clippy's declares it", () => {
  assert.equal(stepTableProblem([{ name: "a", slots: 1, doc: "", buildsIn: "target" }]), null);
  assert.equal(stepTableProblem([{ name: "a", slots: 1, doc: "", buildsIn: "release" as never }]), 'a declares buildsIn as "release"; it is "target" or absent');
  assert.equal(stepTableProblem([{ name: "a", slots: 1, doc: "", buildsIn: "target", elastic: true }]), "a declares the target it builds in, whose disk only a fixed step's runner can admit before its start");
  const rows = STEPS as readonly { name: string; lock?: string; buildsIn?: string }[];
  assert.deepEqual(rows.filter(row => row.lock === "cargo" || row.lock === "clippy").filter(row => row.buildsIn !== "target").map(row => row.name), []);
});

test("the runner refuses a table whose steps wait for one another, before any step starts", t => {
  const own = newTestScratch("step-table-run");t.after(() => {removable(own);rmSync(own, {recursive:true,force:true});});
  const root = join(own, "repo"), gate = join(root, "tooling/gate"), run = join(own, "home/.cache/gate-run"), started = join(own, "started");
  const source = fileURLToPath(new URL("./", import.meta.url));
  mkdirSync(gate, { recursive: true });
  copyModuleClosure(["tooling/gate/run.mjs"],root);
  const table = join(gate, "step-table.mjs");
  renameSync(table, join(gate, "step-table-base.mjs"));
  // Keep every production field while adding the two edges of the cycle.
  writeFileSync(table, `import {STEPS as rows, stepTableProblem} from "./step-table-base.mjs";
export {stepTableProblem};
export const STEPS = rows.map(row => {
  if (row.name === "clippy") return {...row, needs:[...(row.needs ?? []), "tests"]};
  if (row.name === "tests") return {...row, after:[...(row.after ?? []), "clippy"]};
  return row;
});
`);
  symlinkSync(join(source, "times.tsv"), join(gate, "times.tsv"));
  const listed = spawnTest("sh", [join(source, "all.sh"), "--list"], { encoding: "utf8" });
  assert.equal(listed.status, 0, listed.stderr);
  writeFileSync(join(gate, "all.sh"), `#!/bin/sh\nif [ "$1" = --list ]; then\ncat <<'NAMES'\n${listed.stdout.trim()}\nNAMES\nelse\n  : > ${JSON.stringify(started)}\nfi\n`);
  // An ample memory reading and a ledger of its own, as every test that starts a real runner gives it.
  const planned = gateEnvironment({ ...hostEnvironment(process.env), HOME: join(own, "home") }, { run, owned: { NTS_GATE_STEPS: "clippy tests", CARGO_TARGET_DIR: join(own, "target"), ...ownMemory(join(own, "memory")) } });
  const unit = `nts-test-step-table-${randomUUID()}`;
  const refused = spawnTestUnit([...toolingSliceArgs(process.env, "agent"), `--unit=${unit}`,
    "--collect", "--wait", "--pipe", "--quiet", "-p", "LimitCORE=0", 
    `--working-directory=${root}`, ...Object.entries(planned.env).filter(([,value]) => value !== undefined).map(([name,value]) => `--setenv=${name}=${value}`),
    process.execPath, join(gate, "run.mjs")]);
  assert.equal(refused.status, 2, refused.stdout + refused.stderr);
  assert.match(refused.stderr, /run\.mjs: steps wait for one another: (clippy -> tests -> clippy|tests -> clippy -> tests)/);
  assert.equal(existsSync(started), false, "no step started");
});
