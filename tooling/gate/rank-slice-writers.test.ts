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

// 2026-12-13: 927c10eec4d8's tooling, run by a historical benchmark count,
// raised the landing's runtime MemoryLow with no landing running. These are its
// writer's lines, verbatim.
test("the historical runtime raise is refused even in the writer's own module; its release to zero is not", () => {
  const historicalWriter = `export function ensureRankSlices(landingP90Bytes: number, run: Run = systemctl): string[] {
  const wanted = rankSliceProperties(landingP90Bytes), units = Object.keys(wanted);
  const changes = sliceChanges(wanted, parseShown(shown.stdout, units));
  for (const [unit, assignments] of changes) {
    const set = run(["set-property", "--runtime", unit, ...assignments]);
  }
}\n`;
  assert.match(rankSliceWriterProblems(RANK_SLICE_WRITER, historicalWriter).join("\n"), /writes the runtime control layer other than as \["set-property", "--runtime", <unit>, "MemoryLow=0"\]/);
  const historicalPrepare = `    try { keepRankSlices(observation.landingP90Bytes, host.now()); }\n`;
  assert.match(rankSliceWriterProblems("tooling/gate/memory-ledger.ts", historicalPrepare).join("\n"), /only tooling\/landing\/service\.ts sets the rank slices' properties \(keepRankSlices\)/);
  const raisedRuntime = `if (runtime) set(unit, ["set-property", "--runtime", unit, \`MemoryLow=\${properties.MemoryLow}\`], runtime);\n`;
  const flagged = `const args = ["set-property", ...(runtime ? ["--runtime"] : []), unit, ...assignments];\n`;
  for (const source of [raisedRuntime, flagged]) assert.equal(rankSliceWriterProblems(RANK_SLICE_WRITER, source).length, 1, source);
  const release = `set(unit, ["set-property", unit, ...assignments]);\nif (runtime) set(unit, ["set-property", "--runtime", unit, "MemoryLow=0"], runtime);\n`;
  assert.deepEqual(rankSliceWriterProblems(RANK_SLICE_WRITER, release), [], "the release and the persistent layer's writes");
});

test("both bus forms of set-property, the manager's and the unit object's, are refused outside the writer; a transient unit's start is not", () => {
  const bus = `userManager("busctl", ["call", "org.freedesktop.systemd1", "/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager", "SetUnitProperties", "sba(sv)", unit, "true", "1", "MemoryLow", "t", bytes]);\n`;
  assert.match(rankSliceWriterProblems("tooling/gate/admit.ts", bus).join("\n"), /SetUnitProperties, the bus form of set-property/);
  // The unit object's own setter, at the protected slice's path (`ba(sv)`, as the live user manager exposes it).
  const unit = `userManager("busctl", ["call", "org.freedesktop.systemd1", "/org/freedesktop/systemd1/unit/nts_2eslice", "org.freedesktop.systemd1.Unit", "SetProperties", "ba(sv)", "true", "1", "MemoryLow", "t", "16775118848"]);\n`;
  assert.match(rankSliceWriterProblems("tooling/gate/admit.ts", unit).join("\n"), /a unit's SetProperties, the bus form of set-property/);
  const gdbus = `run("gdbus", ["call", "--session", "--dest", "org.freedesktop.systemd1", "--object-path", path, "--method", "org.freedesktop.systemd1.Unit.SetProperties", "true", "[('MemoryLow', <uint64 16775118848>)]"]);\n`;
  assert.match(rankSliceWriterProblems("tooling/gate/admit.ts", gdbus).join("\n"), /a unit's SetProperties/);
  const transient = `checked("busctl", ["call", "org.freedesktop.systemd1", "/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager", "StartTransientUnit", "ssa(sv)a(sa(sv))", unit, "fail", "1", "MemoryMax", "t", max]);\n`;
  assert.deepEqual(rankSliceWriterProblems("tooling/gate/scopes/bound-slice.ts", transient), []);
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
