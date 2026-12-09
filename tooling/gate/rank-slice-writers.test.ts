import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { RANK_SLICE_CALLER, RANK_SLICE_WRITER, rankSliceWriterProblems } from "./rank-slice-writers.ts";

const ROOT = fileURLToPath(new URL("../..", import.meta.url));

test("a module other than the landing service that calls ensureRankSlices is refused, and the service is not", () => {
  const call = `import { ensureRankSlices } from "../gate/rank-slices.ts";\nensureRankSlices(1);\n`;
  assert.match(rankSliceWriterProblems("tooling/gate/admit.ts", call).join("\n"), /only tooling\/landing\/service\.ts sets the rank slices' properties/);
  assert.deepEqual(rankSliceWriterProblems(RANK_SLICE_CALLER, call), []);
});

test("a set-property call that names a rank slice outside the writer is refused; a step slice's cap is not", () => {
  const direct = `spawn("systemctl", ["--user", "set-property", RANK_SLICES.agent, "MemoryHigh=10G"]);\n`;
  const literal = `run(["set-property", "nts-ragentjob.slice", "CPUWeight=100"]);\n`;
  const parent = `run(["set-property", "nts.slice", "MemoryLow=1G"]);\n`;
  for (const source of [direct, literal, parent]) assert.equal(rankSliceWriterProblems("tooling/gate/live-admission.ts", source).length, 1, source);
  assert.deepEqual(rankSliceWriterProblems(RANK_SLICE_WRITER, direct), []);
  assert.deepEqual(rankSliceWriterProblems("tooling/gate/scopes/step-scope.ts", `spawn("systemctl", ["--user", "set-property", "--runtime", slice, \`MemoryMax=\${max}\`]);\n`), []);
});

test("the legacy admission writer and a runtime MemoryLow on a fixture-supplied unit are refused", () => {
  const legacy = `import { keepRankSlices as prepare } from "./rank-slices.ts";\nprepare(landingP90Bytes, now);\n`;
  assert.match(rankSliceWriterProblems("tooling/gate/memory-ledger.ts", legacy).join("\n"), /keepRankSlices/);
  const dynamic = `spawn("systemctl", ["--user", "set-property", "--runtime", fixture.unit, "MemoryLow=" + fixture.bytes]);\n`;
  for (const file of ["tooling/gate/admit.ts", "tooling/gate/memory-test-fixture.ts", "tooling/gate/memory.test.ts"]) {
    assert.match(rankSliceWriterProblems(file, dynamic).join("\n"), /MemoryLow beside set-property/);
  }
});

test("the tree's tooling has exactly one rank-slice writer and one caller", () => {
  const problems: string[] = [];
  const visit = (directory: string): void => {
    for (const entry of readdirSync(join(ROOT, directory), { withFileTypes: true })) {
      if (entry.name === "node_modules") continue;
      const file = `${directory}/${entry.name}`;
      if (entry.isDirectory()) visit(file);
      else if (/\.(?:[cm]?[jt]s|sh)$/.test(file)) problems.push(...rankSliceWriterProblems(file, readFileSync(join(ROOT, file), "utf8")));
    }
  };
  visit("tooling");
  assert.deepEqual(problems, []);
});
